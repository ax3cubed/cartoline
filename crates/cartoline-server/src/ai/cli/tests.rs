//! The installed-agent client against fake `claude` and `codex` scripts (tests/fixtures/fake-cli):
//! no real agent and no model is ever called. Each test copies the scripts into a folder of its
//! own and puts only that folder on the injected PATH, so tests run in parallel.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cartoline_api::types::{CliState, RunRequest};
use futures_util::StreamExt;
use serde_json::{Value, json};

use super::detect::{self, Detected};
use super::proc::EnvPolicy;
use super::wire::{self, CallSplitter, OWN_TOOLS};
use super::*;
use crate::ai::client::{Message, Role, Step, ToolSpec, ToolUse};
use crate::ask::agent::Model;
use crate::ask::budget;
use crate::ask::runs::{Run, start};
use crate::routes::App;

struct Fake {
    dir: tempfile::TempDir,
    data: tempfile::TempDir,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-cli")
}

impl Fake {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for b in ["claude", "codex"] {
            std::fs::copy(fixtures().join(b), dir.path().join(b)).unwrap();
        }
        std::fs::write(dir.path().join("mode"), mode).unwrap();
        Self {
            dir,
            data: tempfile::tempdir().unwrap(),
        }
    }

    fn bin(&self) -> &Path {
        self.dir.path()
    }

    /// An environment as a user's might be: keys and Cartoline's own variables set, and a
    /// providers.toml `key_env` (here `LC_ALL`, which the allow list would otherwise pass).
    fn env(&self) -> EnvPolicy {
        let path = format!("{}:/usr/bin:/bin", self.bin().display());
        let pairs: Vec<(OsString, OsString)> = [
            ("PATH", path.as_str()),
            ("HOME", self.data.path().to_str().unwrap()),
            ("LANG", "C"),
            ("LC_ALL", "C"),
            ("ANTHROPIC_API_KEY", "sk-ant-never"),
            ("ANTHROPIC_AUTH_TOKEN", "tok-never"),
            ("OPENAI_API_KEY", "sk-never"),
            ("CARTOLINE_AI_KEY", "ck-never"),
            ("CARTOLINE_AI_BASE_URL", "https://never.example"),
            ("SOMETHING_ELSE", "x"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        EnvPolicy::from_pairs(pairs, &["LC_ALL".to_owned()])
    }

    fn client(&self, flavor: Flavor, limits: CliLimits) -> CliClient {
        CliClient::new(
            flavor,
            self.bin().join(flavor.bin()),
            self.env(),
            self.data.path(),
            Arc::default(),
            limits,
        )
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.bin().join(name)).unwrap_or_default()
    }

    fn pid(&self, name: &str) -> i32 {
        self.read(name).trim().parse().unwrap()
    }

    fn runs(&self) -> usize {
        self.read("runs").trim().parse().unwrap_or(0)
    }
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn req(tools: bool) -> ModelRequest {
    ModelRequest {
        model: "sonnet".into(),
        system: "SYSTEM TEXT".into(),
        messages: vec![Message {
            role: Role::User,
            content: "What breaks?".into(),
        }],
        tools: if tools {
            vec![ToolSpec {
                name: "find".into(),
                description: "finds a node".into(),
                schema: json!({"type": "object"}),
            }]
        } else {
            Vec::new()
        },
        effort: Some("high".into()),
        max_output_tokens: 2000,
        steps: Vec::new(),
    }
}

type Item = Result<ModelEvent, ModelError>;

/// Every event of one round, with the time each arrived.
fn collect(c: &CliClient, r: ModelRequest) -> Vec<(Instant, Item)> {
    rt().block_on(async {
        let s = c.stream(r);
        tokio::time::timeout(
            Duration::from_secs(30),
            s.map(|i| (Instant::now(), i)).collect::<Vec<_>>(),
        )
        .await
        .expect("the round ended")
    })
}

fn texts(v: &[(Instant, Item)]) -> Vec<String> {
    v.iter()
        .filter_map(|(_, i)| match i {
            Ok(ModelEvent::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn error(v: &[(Instant, Item)]) -> String {
    v.iter()
        .find_map(|(_, i)| i.as_ref().err().map(|e| e.0.clone()))
        .unwrap_or_default()
}

fn fast() -> CliLimits {
    CliLimits {
        first: Duration::from_secs(10),
        idle: Duration::from_secs(10),
        ..CliLimits::default()
    }
}

/// Gone, or a zombie waiting to be reaped: either way it runs nothing.
fn dead(pid: i32) -> bool {
    let Some(p) = rustix::process::Pid::from_raw(pid) else {
        return true;
    };
    if rustix::process::test_kill_process(p).is_err() {
        return true;
    }
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let st = String::from_utf8_lossy(&out.stdout);
    st.trim().is_empty() || st.trim().starts_with('Z')
}

fn wait_dead(pid: i32, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if dead(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    dead(pid)
}

// ---- streaming ---------------------------------------------------------------------------------

#[test]
fn claude_streams_deltas_in_order_with_usage_and_timing() {
    let f = Fake::new("stream");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    assert_eq!(texts(&evs), ["one ", "two ", "three."]);
    // The first text came out while the agent was still writing (deltas are 50 ms apart).
    let first = evs
        .iter()
        .find(|(_, i)| matches!(i, Ok(ModelEvent::Text(_))))
        .unwrap()
        .0;
    let done = evs.last().unwrap().0;
    assert!(done - first >= Duration::from_millis(80), "not streamed");
    let kinds: Vec<String> = evs
        .iter()
        .map(|(_, i)| match i {
            Ok(ModelEvent::Spawned { .. }) => "spawned".into(),
            Ok(ModelEvent::FirstToken { .. }) => "first".into(),
            Ok(ModelEvent::Text(_)) => "text".into(),
            Ok(ModelEvent::Usage { .. }) => "usage".into(),
            Ok(ModelEvent::Done) => "done".into(),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["spawned", "first", "text", "text", "text", "usage", "done"]
    );
    assert!(evs.iter().any(|(_, i)| *i
        == Ok(ModelEvent::Usage {
            prompt: 135,
            completion: 20,
            cached: 30,
            cache_write: 5,
        })));
}

#[test]
fn codex_maps_the_agent_message_and_usage_and_reads_the_prompt_from_stdin() {
    let f = Fake::new("ok");
    let evs = collect(&f.client(Flavor::Codex, fast()), req(true));
    assert_eq!(texts(&evs), ["bus.ts imports schema.ts [e1][e2][e13]."]);
    assert!(evs.iter().any(|(_, i)| *i
        == Ok(ModelEvent::Usage {
            prompt: 120,
            completion: 15,
            cached: 40,
            cache_write: 0,
        })));
    assert_eq!(evs.last().unwrap().1, Ok(ModelEvent::Done));
    let argv: Vec<String> = f.read("argv.1").split('\0').map(str::to_owned).collect();
    assert_eq!(argv[0], "exec");
    assert!(
        argv.windows(2)
            .any(|w| w == ["--disable", "code_mode_host"])
    );
    assert!(argv.windows(2).any(|w| w == ["--sandbox", "read-only"]));
    assert!(argv.contains(&"--effort=high".to_owned()));
    assert_eq!(argv.iter().rev().find(|a| !a.is_empty()).unwrap(), "-");
    assert!(f.read("stdin.1").starts_with("# Instructions\nSYSTEM TEXT"));
}

#[test]
fn a_whole_assistant_message_is_used_when_no_deltas_came() {
    let f = Fake::new("whole");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    assert_eq!(texts(&evs), ["bus.ts imports schema.ts [e1][e2][e13]."]);
}

// ---- what the agent is given ---------------------------------------------------------------------

#[test]
fn the_question_goes_in_on_stdin_never_argv_and_no_key_reaches_the_agent() {
    let f = Fake::new("ok");
    let marker = f.data.path().join("pwned");
    let evil = format!(
        "$(touch {m}) `touch {m}` \"; touch {m}; ' \n--dangerously-skip-permissions",
        m = marker.display()
    );
    let mut r = req(true);
    r.messages[0].content = evil.clone();
    let evs = collect(&f.client(Flavor::Claude, fast()), r);
    assert_eq!(error(&evs), "");
    assert!(!marker.exists(), "nothing in the question ran");
    assert!(f.read("stdin.1").contains(&evil), "verbatim on stdin");
    let argv: Vec<String> = f
        .read("argv.1")
        .split('\0')
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect();
    let want: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--no-session-persistence",
        "--safe-mode",
        "--restricted",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--no-chrome",
        "--permission-mode",
        "dontAsk",
        "--permission-prompts",
        "none",
        "--tools",
        // (the empty "" the fake can't show between NULs)
        "--disallowedTools=Bash,Edit,Write,Read,Glob,Grep,NotebookEdit,WebFetch,WebSearch,Task",
        "--system-prompt=SYSTEM TEXT",
        "--model=sonnet",
        "--effort=high",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    assert_eq!(argv, want);
    assert!(f.read("argv.1").contains("--tools\0\0--disallowedTools"));
    let env = f.read("env.1");
    for k in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "OPENAI_API_KEY",
        "CARTOLINE_AI_KEY",
        "CARTOLINE_AI_BASE_URL",
        "SOMETHING_ELSE",
        "LC_ALL",
    ] {
        assert!(!env.contains(&format!("{k}=")), "{k} reached the agent");
    }
    assert!(env.contains("NO_COLOR=1") && env.contains("LANG=C"));
    // The folder it ran in was its own, under the data folder, and is gone now.
    let cwd = PathBuf::from(f.read("cwd.1").trim());
    assert!(
        cwd.starts_with(
            std::fs::canonicalize(f.data.path())
                .unwrap()
                .join("cli-runs")
        )
    );
    assert!(!cwd.exists());
}

#[test]
fn a_model_that_reads_as_a_flag_is_dropped_and_the_default_sends_none() {
    assert_eq!(Flavor::Claude.model("--dangerously-skip-permissions"), None);
    assert_eq!(Flavor::Claude.model("sonnet; rm -rf /"), None);
    assert_eq!(Flavor::Claude.model("claude-default"), None);
    assert_eq!(Flavor::Codex.model("codex-default"), None);
    assert_eq!(Flavor::Claude.model("opus").as_deref(), Some("opus"));
    assert_eq!(Flavor::Codex.effort(Some("max")), None);
    assert_eq!(Flavor::Claude.effort(Some("max")).as_deref(), Some("max"));
}

#[test]
fn run_folders_left_by_a_crash_are_swept_only_when_old() {
    let d = tempfile::tempdir().unwrap();
    let fresh = proc::runs_root(d.path()).join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    proc::sweep(d.path());
    assert!(fresh.exists(), "a folder in use is kept");
}

// ---- stopping it -------------------------------------------------------------------------------

#[test]
fn dropping_the_stream_kills_the_agent_and_its_children() {
    let f = Fake::new("cancel");
    let c = f.client(Flavor::Claude, fast());
    let rt = rt();
    rt.block_on(async {
        let mut s = c.stream(req(true));
        while let Some(i) = s.next().await {
            if matches!(i, Ok(ModelEvent::Text(_))) {
                break;
            }
        }
        drop(s);
    });
    let (leader, child) = (f.pid("leader.pid"), f.pid("child.pid"));
    assert!(wait_dead(leader, Duration::from_secs(2)), "leader lives");
    assert!(wait_dead(child, Duration::from_secs(2)), "grandchild lives");
}

#[test]
fn a_silent_agent_times_out_and_is_killed() {
    let f = Fake::new("silent");
    let lim = CliLimits {
        first: Duration::from_millis(300),
        ..fast()
    };
    let evs = collect(&f.client(Flavor::Claude, lim), req(true));
    assert!(error(&evs).contains("didn't start answering"), "{evs:?}");
    assert!(wait_dead(f.pid("leader.pid"), Duration::from_secs(3)));
}

#[test]
fn an_agent_that_goes_quiet_after_a_delta_times_out() {
    let f = Fake::new("idle");
    let lim = CliLimits {
        idle: Duration::from_millis(300),
        ..fast()
    };
    let evs = collect(&f.client(Flavor::Claude, lim), req(true));
    assert_eq!(texts(&evs), ["one "]);
    assert!(error(&evs).contains("went quiet"), "{evs:?}");
    assert!(wait_dead(f.pid("leader.pid"), Duration::from_secs(3)));
}

#[test]
fn a_round_never_outlasts_the_run() {
    let f = Fake::new("idle");
    let lim = CliLimits {
        wall: Duration::from_millis(400),
        ..fast()
    };
    let t = Instant::now();
    let evs = collect(&f.client(Flavor::Claude, lim), req(true));
    assert!(error(&evs).contains("time limit"), "{evs:?}");
    assert!(t.elapsed() < Duration::from_secs(4));
}

// ---- output caps ------------------------------------------------------------------------------

#[test]
fn a_line_over_the_cap_kills_the_agent() {
    let f = Fake::new("bigline");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    assert!(error(&evs).contains("too large"), "{evs:?}");
    assert!(wait_dead(f.pid("leader.pid"), Duration::from_secs(3)));
}

#[test]
fn output_over_the_total_cap_kills_the_agent() {
    let f = Fake::new("flood");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    assert!(error(&evs).contains("too large"), "{evs:?}");
    assert!(wait_dead(f.pid("leader.pid"), Duration::from_secs(3)));
}

#[test]
fn a_stderr_flood_neither_blocks_nor_grows() {
    let f = Fake::new("stderr");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    assert_eq!(error(&evs), "");
    assert_eq!(texts(&evs), ["bus.ts imports schema.ts [e1][e2][e13]."]);
}

#[test]
fn a_crash_says_how_it_exited_and_what_it_printed() {
    let f = Fake::new("crash");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    let e = error(&evs);
    assert!(e.contains("exit 3") && e.contains("boom"), "{e}");
}

// ---- fail closed -------------------------------------------------------------------------------

#[test]
fn an_agent_that_reports_any_tool_of_its_own_is_stopped() {
    for (flavor, mode) in [
        (Flavor::Claude, "tools"),
        (Flavor::Claude, "mcp"),
        (Flavor::Claude, "tool_use"),
        (Flavor::Codex, "exec_item"),
    ] {
        let f = Fake::new(mode);
        let evs = collect(&f.client(flavor, fast()), req(true));
        assert_eq!(error(&evs), OWN_TOOLS, "{mode}");
        assert!(texts(&evs).is_empty(), "{mode}");
        assert!(
            wait_dead(f.pid("leader.pid"), Duration::from_secs(3)),
            "{mode}"
        );
    }
}

#[test]
fn a_sign_in_error_at_run_time_says_how_to_sign_in() {
    let f = Fake::new("auth_error");
    let evs = collect(&f.client(Flavor::Claude, fast()), req(true));
    assert!(error(&evs).contains("claude auth login"), "{evs:?}");
    // The agent's own words follow the hint.
    assert!(error(&evs).contains("Please run /login"), "{evs:?}");
    let f = Fake::new("failed");
    let evs = collect(&f.client(Flavor::Codex, fast()), req(true));
    assert!(error(&evs).contains("overloaded"), "{evs:?}");
}

#[test]
fn a_500_or_a_crash_with_401_in_it_is_not_a_sign_in_error() {
    let f = Fake::new("api500");
    let e = error(&collect(&f.client(Flavor::Claude, fast()), req(true)));
    assert!(
        e.contains("API Error: 500") && !e.contains("signed in"),
        "{e}"
    );
    let f = Fake::new("crash_trace");
    let e = error(&collect(&f.client(Flavor::Claude, fast()), req(true)));
    assert!(e.contains("cli.js:4012") && !e.contains("signed in"), "{e}");
    for yes in [
        "Not logged in · Please run /login",
        "API Error: 401 {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\"}}",
        "unexpected status 401 Unauthorized",
        "Invalid API key · Fix external API key",
        "OAuth token has expired. Please obtain a new token",
    ] {
        assert!(wire::about_sign_in(yes), "{yes}");
    }
    for no in [
        "request_id req_011CV4013 status 500",
        "at run (cli.js:4012:33)",
        "the login page is slow",
        "status 4010",
        "Authenticating the request body failed",
    ] {
        assert!(!wire::about_sign_in(no), "{no}");
    }
}

#[test]
fn the_requests_model_reaches_the_agent() {
    let f = Fake::new("ok");
    let c = f.client(Flavor::Claude, fast());
    let mut r = req(true);
    r.model = "opus".into();
    collect(&c, r);
    assert!(f.read("argv.1").contains("--model=opus\0"));
    let mut r = req(true);
    r.model = "claude-default".into();
    collect(&c, r);
    assert!(!f.read("argv.2").contains("--model"));
}

#[test]
fn claudes_output_cap_is_passed_and_a_long_answer_is_cut_at_the_cap() {
    let f = Fake::new("long");
    let mut r = req(true);
    r.max_output_tokens = 500;
    let t = Instant::now();
    let evs = collect(&f.client(Flavor::Claude, fast()), r);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    assert!(
        f.read("env.1")
            .contains("CLAUDE_CODE_MAX_OUTPUT_TOKENS=500\n")
    );
    assert_eq!(error(&evs), "", "a cut round ends cleanly");
    assert!(matches!(
        evs.last().map(|e| &e.1),
        Some(Ok(ModelEvent::Done))
    ));
    let n: usize = texts(&evs).iter().map(|t| t.chars().count()).sum();
    let cap = text_cap(500);
    assert!(n > cap && n < cap + 200, "{n} chars against a cap of {cap}");
    assert!(wait_dead(f.pid("leader.pid"), Duration::from_secs(3)));
    // Codex gets no such variable.
    let f = Fake::new("ok");
    collect(&f.client(Flavor::Codex, fast()), req(true));
    assert!(!f.read("env.1").contains("CLAUDE_CODE_MAX_OUTPUT_TOKENS"));
}

#[test]
fn codex_reasoning_in_silence_past_the_idle_wait_still_answers() {
    let f = Fake::new("slow");
    let limits = CliLimits {
        first: Duration::from_secs(10),
        idle: Duration::from_secs(1),
        ..CliLimits::default()
    };
    let evs = collect(&f.client(Flavor::Codex, limits), req(true));
    assert_eq!(error(&evs), "", "{evs:?}");
    assert_eq!(
        texts(&evs).concat(),
        "bus.ts imports schema.ts [e1][e2][e13]."
    );
    // Claude, whose deltas flow all the time, still times out on the same gap.
    let f = Fake::new("idle");
    let evs = collect(&f.client(Flavor::Claude, limits), req(true));
    assert!(error(&evs).contains("went quiet"), "{evs:?}");
}

#[test]
fn codex_plan_updates_are_inert_and_message_updates_stream() {
    let f = Fake::new("todo");
    let evs = collect(&f.client(Flavor::Codex, fast()), req(true));
    assert_eq!(error(&evs), "", "{evs:?}");
    assert_eq!(
        texts(&evs).concat(),
        "bus.ts imports schema.ts [e1][e2][e13]."
    );
    let f = Fake::new("updates");
    let evs = collect(&f.client(Flavor::Codex, fast()), req(true));
    assert_eq!(error(&evs), "", "{evs:?}");
    assert_eq!(texts(&evs).concat(), "bus.ts imports schema.ts.\n\nSecond.");
    assert!(texts(&evs).len() >= 3, "sent as it grew: {evs:?}");
}

// ---- detection ---------------------------------------------------------------------------------

fn detected(f: &Fake, flavor: Flavor) -> Detected {
    detect::detect(flavor, &f.env())
}

#[test]
fn a_ready_agent_shows_its_version() {
    let f = Fake::new("ok");
    let c = detected(&f, Flavor::Claude);
    assert_eq!(c.status.state, CliState::Ready);
    assert_eq!(c.status.version.as_deref(), Some("2.1.358"));
    let x = detected(&f, Flavor::Codex);
    assert_eq!(x.status.state, CliState::Ready);
    assert_eq!(x.status.version.as_deref(), Some("0.180.0"));
}

#[test]
fn a_missing_binary_is_not_installed_and_a_relative_path_entry_is_ignored() {
    let f = Fake::new("ok");
    let empty = tempfile::tempdir().unwrap();
    let env = EnvPolicy::from_pairs(
        [(
            OsString::from("PATH"),
            OsString::from(empty.path().as_os_str()),
        )],
        &[],
    );
    assert_eq!(
        detect::detect(Flavor::Claude, &env).status.state,
        CliState::NotInstalled
    );
    // A relative entry that does hold a `claude` (tests run in the crate folder): never used.
    assert!(Path::new("tests/fixtures/fake-cli/claude").is_file());
    let rel = OsString::from("tests/fixtures/fake-cli");
    assert_eq!(detect::find("claude", Some(rel.as_os_str())), None);
    assert_eq!(
        detect::find("claude", Some(OsString::new().as_os_str())),
        None
    );
    drop(f);
}

#[test]
fn not_signed_in_is_reported_without_any_account_detail() {
    let f = Fake::new("logged_out");
    let c = detected(&f, Flavor::Claude);
    assert_eq!(c.status.state, CliState::NotLoggedIn);
    assert!(
        c.status
            .hint
            .as_deref()
            .unwrap()
            .contains("claude auth login")
    );
    let body = serde_json::to_string(&c.status).unwrap();
    assert!(!body.contains("email") && !body.contains("x@y"), "{body}");
    assert_eq!(
        detected(&f, Flavor::Codex).status.state,
        CliState::NotLoggedIn
    );
}

#[test]
fn an_agent_missing_a_flag_or_feature_needs_an_update() {
    let f = Fake::new("old");
    let c = detected(&f, Flavor::Claude);
    assert_eq!(c.status.state, CliState::NeedsUpdate);
    assert!(
        c.status
            .hint
            .unwrap()
            .contains("--include-partial-messages")
    );
    let x = detected(&f, Flavor::Codex);
    assert_eq!(x.status.state, CliState::NeedsUpdate);
    assert!(x.status.hint.unwrap().contains("code_mode_host"));
}

#[test]
fn signing_in_shows_on_the_next_look_after_the_recheck_and_asks_only_the_sign_in() {
    let f = Fake::new("logged_out");
    let calls = |f: &Fake| f.read("calls").lines().count();
    assert_eq!(
        detected(&f, Flavor::Claude).status.state,
        CliState::NotLoggedIn
    );
    let once = calls(&f);
    // Within the recheck the answer is shared.
    detected(&f, Flavor::Claude);
    assert_eq!(calls(&f), once);
    std::fs::write(f.bin().join("mode"), "ok").unwrap();
    std::thread::sleep(detect::RECHECK + Duration::from_millis(100));
    assert_eq!(detected(&f, Flavor::Claude).status.state, CliState::Ready);
    assert_eq!(calls(&f), once + 1, "only `auth status` ran again");
    assert_eq!(f.read("calls").lines().last(), Some("auth"));
}

#[test]
fn a_run_that_fails_for_sign_in_drops_the_cached_ready() {
    let f = Fake::new("ok");
    assert!(detected(&f, Flavor::Codex).ready());
    let calls = |f: &Fake| f.read("calls").lines().count();
    let once = calls(&f);
    std::fs::write(f.bin().join("mode"), "logged_out").unwrap();
    // The run's own failure says so, and the next look asks again at once.
    let e = wire::Mapper::new(Flavor::Codex).failure("unexpected status 401 Unauthorized");
    assert!(e.0.contains("codex login"), "{}", e.0);
    assert_eq!(
        detected(&f, Flavor::Codex).status.state,
        CliState::NotLoggedIn
    );
    assert!(calls(&f) > once);
}

#[test]
fn detection_is_cached_until_the_binary_changes() {
    let f = Fake::new("ok");
    let calls = |f: &Fake| f.read("calls").lines().count();
    detected(&f, Flavor::Claude);
    let once = calls(&f);
    assert_eq!(once, 3, "version, help, auth");
    detected(&f, Flavor::Claude);
    assert_eq!(calls(&f), once, "a warm detect starts nothing");
    // A new binary (another size) is probed again.
    let mut s = std::fs::read_to_string(f.bin().join("claude")).unwrap();
    s.push_str("# updated\n");
    std::fs::write(f.bin().join("claude"), s).unwrap();
    detected(&f, Flavor::Claude);
    assert_eq!(calls(&f), once * 2);
}

// ---- the calls block ---------------------------------------------------------------------------

#[test]
fn the_splitter_streams_text_and_turns_the_block_into_calls() {
    let mut s = CallSplitter::new(2);
    let mut out = String::new();
    for piece in [
        "Let me ",
        "look.\n``",
        "`cartoline-calls\n[{\"name\": \"find\", \"args\": {\"query\": \"x\"}},",
        " {\"name\": \"path\"}]\n```\nafter",
    ] {
        out.push_str(&s.push(piece).unwrap());
    }
    // "Let me " went out before its line ended.
    let (rest, calls) = s.finish();
    out.push_str(&rest);
    assert_eq!(out, "Let me look.\nafter");
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0],
        ModelEvent::ToolCall {
            id: "c2-1".into(),
            name: "find".into(),
            args: json!({"query": "x"}),
            signature: None,
        }
    );
    assert!(
        matches!(&calls[1], ModelEvent::ToolCall { name, args, .. } if name == "path" && *args == json!({}))
    );
}

#[test]
fn the_splitter_passes_text_at_once_and_keeps_a_bad_block_as_text() {
    let mut s = CallSplitter::new(1);
    assert_eq!(s.push("Hello").unwrap(), "Hello");
    assert_eq!(s.push(" ```python\n").unwrap(), " ```python\n");
    let mut out = s.push("```cartoline-calls\nnot json\n```\n").unwrap();
    let (rest, calls) = s.finish();
    out.push_str(&rest);
    assert!(calls.is_empty());
    assert!(out.contains("not json"), "{out}");
}

#[test]
fn the_splitter_caps_the_block_and_the_calls() {
    let mut s = CallSplitter::new(1);
    s.push("```cartoline-calls\n").unwrap();
    let big = "x".repeat(wire::BLOCK_CAP + 1);
    assert!(s.push(&big).is_err());
    let mut s = CallSplitter::new(1);
    let many: Vec<Value> = (0..40)
        .map(|_| json!({"name": "find", "args": {}}))
        .collect();
    s.push(&format!("```cartoline-calls\n{}\n```\n", Value::from(many)))
        .unwrap();
    assert_eq!(s.finish().1.len(), crate::ask::tools::MAX_CALLS);
    // An unclosed block at the very end still counts.
    let mut s = CallSplitter::new(1);
    s.push("```cartoline-calls\n[{\"name\": \"find\"}]")
        .unwrap();
    assert_eq!(s.finish().1.len(), 1);
}

#[test]
fn the_prompt_carries_steps_and_says_when_tools_are_off() {
    let mut r = req(true);
    r.steps.push(Step {
        text: "Let me look.".into(),
        calls: vec![ToolUse {
            id: "c1-1".into(),
            name: "find".into(),
            args: json!({"query": "x"}),
            signature: None,
        }],
        results: vec![("c1-1".into(), "<data-n>row</data-n>".into())],
        then: None,
    });
    let p = wire::render(&r, Flavor::Claude);
    assert!(!p.contains("SYSTEM TEXT"), "claude takes it as a flag");
    assert!(p.contains(wire::RESULTS_HEADING) && p.contains("<data-n>row</data-n>"));
    assert!(p.contains("- find: finds a node"));
    r.tools.clear();
    assert!(wire::render(&r, Flavor::Claude).contains("Tools are not available"));
}

// ---- through the Ask loop ----------------------------------------------------------------------

const WS: &str = "northwind";

fn app() -> (tempfile::TempDir, Arc<App>, tokio::runtime::Runtime) {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("data");
    let dir = cartoline_core::paths::workspace_dir(&data, WS);
    std::fs::create_dir_all(&dir).unwrap();
    let built = tempfile::tempdir().unwrap();
    let ix = cartoline_fixtures::index(&cartoline_fixtures::northwind(), built.path());
    std::fs::copy(ix, dir.join("index.cartoline")).unwrap();
    let info = crate::ServerInfo {
        pid: 1,
        host: std::net::Ipv4Addr::LOCALHOST.into(),
        port: 1,
        token: "t".into(),
        version: "t".into(),
    };
    (d, Arc::new(App::new(data, None, &info)), rt())
}

fn model(c: CliClient) -> Model {
    Model {
        client: Arc::new(c),
        name: "sonnet".into(),
        tier: 1,
        input_ceiling: crate::ask::agent::DEFAULT_INPUT_CEILING,
        window: None,
        ultra: false,
        factor: budget::BASE_FACTOR,
        prices: None,
        local: false,
        base_url: "https://api.anthropic.com".into(),
        allow_http: false,
        cli: true,
    }
}

fn ask(f: &Fake, app: &Arc<App>, rt: &tokio::runtime::Runtime) -> Arc<Run> {
    app.ask
        .set_model(Some(model(f.client(Flavor::Claude, fast()))));
    let req = RunRequest {
        question: "What breaks if I change schema.ts?".into(),
        at: None,
        thread_id: None,
        mentions: vec![],
        ultra: false,
    };
    rt.block_on(async { start(app, WS, req) }).unwrap()
}

fn wait(run: &Run, secs: u64) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !run.is_done() {
        assert!(Instant::now() < end, "the run didn't finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn events(run: &Run, name: &str) -> Vec<Value> {
    run.events(0)
        .into_iter()
        .filter(|e| e.0 == name)
        .map(|e| serde_json::from_str(&e.1).unwrap())
        .collect()
}

fn acknowledge(app: &App) {
    std::fs::create_dir_all(&app.data_dir).unwrap();
    std::fs::write(
        app.data_dir.join("ai-privacy.json"),
        r#"{"acknowledged": ["https://api.anthropic.com:443"]}"#,
    )
    .unwrap();
}

#[test]
fn an_ask_run_calls_cartolines_tools_through_the_text_block_and_checks_the_answer() {
    let f = Fake::new("e2e");
    let (_d, app, rt) = app();
    acknowledge(&app);
    let run = ask(&f, &app, &rt);
    wait(&run, 30);
    let calls: Vec<Value> = events(&run, "tool.call")
        .into_iter()
        .filter(|c| c["by"] == "model")
        .collect();
    assert_eq!(calls.len(), 1, "{:?}", run.events(0));
    assert_eq!(calls[0]["tool"], "neighbors");
    let tail: String = events(&run, "tail")
        .iter()
        .map(|t| t["text"].as_str().unwrap().to_owned())
        .collect();
    assert!(!tail.contains("cartoline-calls"), "{tail}");
    // Round two got round one's result, as data.
    let second = f.read("stdin.2");
    assert!(second.contains(wire::RESULTS_HEADING) && second.contains("<data-"));
    let done = &events(&run, "done")[0];
    assert_eq!(done["status"], "done");
    assert_eq!(done["stats"]["removed"], 1, "the made-up [e99] is removed");
    assert!(done["stats"]["agent"]["spawn_ms"].is_u64());
    assert!(done["stats"]["agent"]["first_token_ms"].is_u64());
    assert_eq!(
        done["stats"]["agent"]["timing"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn an_ask_repair_runs_without_tools() {
    let f = Fake::new("repair");
    let (_d, app, rt) = app();
    acknowledge(&app);
    let run = ask(&f, &app, &rt);
    wait(&run, 30);
    assert_eq!(events(&run, "answer.replace").len(), 1);
    assert!(f.read("stdin.2").contains("Tools are not available"));
    assert_eq!(events(&run, "done")[0]["status"], "done");
}

#[test]
fn stop_ends_an_ask_run_and_kills_the_agent() {
    let f = Fake::new("cancel");
    let (_d, app, rt) = app();
    acknowledge(&app);
    let run = ask(&f, &app, &rt);
    let end = Instant::now() + Duration::from_secs(20);
    while f.read("child.pid").trim().is_empty() {
        assert!(Instant::now() < end, "the agent didn't start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let t = Instant::now();
    run.stop();
    wait(&run, 5);
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert_eq!(events(&run, "done")[0]["status"], "stopped");
    assert!(wait_dead(f.pid("leader.pid"), Duration::from_secs(2)));
    assert!(wait_dead(f.pid("child.pid"), Duration::from_secs(2)));
}

#[test]
fn local_only_refuses_an_installed_agent_before_it_starts() {
    let f = Fake::new("ok");
    let (_d, app, rt) = app();
    std::fs::create_dir_all(&app.data_dir).unwrap();
    std::fs::write(
        app.data_dir.join("ai-privacy.json"),
        r#"{"local_only": true}"#,
    )
    .unwrap();
    let run = ask(&f, &app, &rt);
    wait(&run, 30);
    assert_eq!(f.runs(), 0, "never started");
    assert_eq!(events(&run, "done")[0]["status"], "fallback");
    // Unacknowledged host: refused too.
    std::fs::write(app.data_dir.join("ai-privacy.json"), "{}").unwrap();
    let run = ask(&f, &app, &rt);
    wait(&run, 30);
    assert_eq!(f.runs(), 0);
}

#[test]
fn summaries_never_run_on_an_installed_agent() {
    let f = Fake::new("ok");
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("ai-privacy.json"), r#"{"summaries": true}"#).unwrap();
    let m = model(f.client(Flavor::Claude, fast()));
    let p = crate::summaries::refusal(d.path(), Some(&m)).expect("refused");
    assert!(p.what.contains("installed agent"), "{}", p.what);
    assert_eq!(f.runs(), 0);
}

/// Codex's `item.updated` copies are cumulative, so each is compared against what went out:
/// O(message) per event. At the round's output cap (2,000 tokens, 12,000 characters) streamed as
/// one copy per 4 characters, that is 3,000 events; it must stay far below a model's own pace.
#[test]
fn cumulative_codex_updates_at_the_output_cap_are_cheap() {
    let cap = text_cap(2000);
    let full: String = "abcd".repeat(cap / 4);
    let mut m = wire::Mapper::new(Flavor::Codex);
    let t = Instant::now();
    let mut n = 0usize;
    for end in (4..=full.len()).step_by(4) {
        let v = json!({"type": "item.updated", "item": {"id": "i", "type": "agent_message",
            "text": &full[..end]}});
        for o in m.feed(&v).unwrap() {
            if let wire::Out::Text(t) = o {
                n += t.len();
            }
        }
    }
    let took = t.elapsed();
    eprintln!(
        "{} cumulative codex updates of up to {cap} chars mapped in {took:?}",
        cap / 4
    );
    assert_eq!(n, full.len());
    assert!(took < Duration::from_millis(500), "{took:?}");
}

// ---- the selected provider -------------------------------------------------------------------

/// A data folder whose selection is `provider`, with a providers.toml that names `MY_KEY` as a
/// key variable, and the fake's environment with `MY_KEY` set.
fn selected(f: &Fake, provider: &str, model: &str) -> (PathBuf, impl Fn(&[String]) -> EnvPolicy) {
    let data = f.data.path().join("sel");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("ai-selection.json"),
        json!({"provider": provider, "model": model, "tier": 1, "ultra": false, "models": []})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        data.join(crate::ai::registry::FILE),
        "version = 1\n[[provider]]\nid = \"openai\"\nkey_env = \"MY_KEY\"\n",
    )
    .unwrap();
    let path = format!("{}:/usr/bin:/bin", f.bin().display());
    let env = move |deny: &[String]| {
        EnvPolicy::from_pairs(
            [
                ("PATH", path.as_str()),
                ("LANG", "C"),
                ("MY_KEY", "sk-mine"),
            ]
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
            deny,
        )
    };
    (data, env)
}

#[test]
fn the_selected_installed_agent_is_a_cli_model_without_key_variables_and_takes_the_override() {
    let f = Fake::new("e2e");
    let (data, env) = selected(&f, "claude-cli", "sonnet");
    let keys = crate::ai::keys::KeyStore::open(&data);
    let mut m = crate::ai::provider::selected_model_in(&data, &keys, &env).expect("a model");
    assert!(m.cli, "summaries must see an installed agent");
    assert_eq!(m.name, "sonnet");
    // `cartoline ask --model opus` sets the name after the client is built, as local_model does.
    m.name = "opus".into();
    let (_d, app, rt) = app();
    acknowledge(&app);
    app.ask.set_model(Some(m));
    let req = RunRequest {
        question: "What breaks if I change schema.ts?".into(),
        at: None,
        thread_id: None,
        mentions: vec![],
        ultra: false,
    };
    let run = rt.block_on(async { start(&app, WS, req) }).unwrap();
    wait(&run, 30);
    assert_eq!(
        events(&run, "done")[0]["status"],
        "done",
        "{:?}",
        run.events(0)
    );
    for n in 1..=f.runs() {
        assert!(
            f.read(&format!("argv.{n}")).contains("--model=opus\0"),
            "round {n}"
        );
        let env = f.read(&format!("env.{n}"));
        assert!(!env.contains("MY_KEY") && !env.contains("sk-mine"), "{env}");
    }
    assert!(f.runs() >= 1);
}

#[test]
fn a_selected_agent_that_isnt_ready_has_no_model_and_says_why() {
    let f = Fake::new("logged_out");
    let (data, env) = selected(&f, "codex-cli", "codex-default");
    let keys = crate::ai::keys::KeyStore::open(&data);
    assert!(crate::ai::provider::selected_model_in(&data, &keys, &env).is_none());
    let why = crate::ai::provider::unready_agent(&data, &keys, &env).expect("a reason");
    assert!(
        why.contains("codex isn't signed in") && why.contains("codex login"),
        "{why}"
    );
    assert!(!why.contains('`'), "{why}");
    let f = Fake::new("ok");
    let (data, env) = selected(&f, "codex-cli", "codex-default");
    assert_eq!(crate::ai::provider::unready_agent(&data, &keys, &env), None);
}

#[test]
fn the_providers_list_carries_both_agents_states() {
    use http_body_util::BodyExt;
    let (_d, app, rt) = app();
    let body = rt.block_on(async {
        let r = crate::ai::routes::get_providers(axum::extract::State(app.clone())).await;
        assert_eq!(r.status(), 200);
        r.into_body().collect().await.unwrap().to_bytes()
    });
    let v: Value = serde_json::from_slice(&body).unwrap();
    let list = v["data"].as_array().expect("a list");
    for id in ["claude-cli", "codex-cli"] {
        let p = list.iter().find(|p| p["id"] == id).expect(id);
        assert_eq!(p["key_source"], "cli", "{p}");
        assert!(p["cli"]["state"].is_string(), "{p}");
    }
    for p in list
        .iter()
        .filter(|p| !p["id"].as_str().unwrap().ends_with("-cli"))
    {
        assert!(p["cli"].is_null(), "{p}");
    }
}

// ---- overhead ----------------------------------------------------------------------------------

/// Cartoline's own cost per round (start, pipes, parse) against a fake that answers at once.
/// Reported in the test output; the bound is loose so a busy machine doesn't fail it.
#[test]
fn per_round_overhead_is_small() {
    let f = Fake::new("ok");
    let c = f.client(Flavor::Claude, fast());
    let rt = rt();
    let mut ms: Vec<u128> = (0..20)
        .map(|_| {
            let t = Instant::now();
            let n = rt.block_on(async { c.stream(req(true)).collect::<Vec<_>>().await.len() });
            assert!(n > 0);
            t.elapsed().as_millis()
        })
        .collect();
    ms.sort_unstable();
    let p50 = ms[ms.len() / 2];
    eprintln!(
        "installed agent round overhead against a fake: p50 {p50} ms, max {} ms",
        ms[ms.len() - 1]
    );
    assert!(p50 < 500, "p50 {p50} ms");
}
