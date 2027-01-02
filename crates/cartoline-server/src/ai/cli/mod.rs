//! Ask on an installed agent: the user's own `claude` or `codex`, signed in by the user in a
//! terminal, run as a text-only model so its plan pays for the words and no API key is needed.
//!
//! Cartoline keeps driving its own loop (`ask::agent`): the agent gets no tools and no MCP servers
//! of its own, in an empty private folder, and asks for Cartoline's five read-only tools in text
//! (`wire`), which go through the same allow list, schemas, limits and citation checker as every
//! other provider. One process per round trip; nothing is kept between rounds or runs.
//!
//! What it can't do, by construction and checked at run time:
//! - run a command, edit a file or browse: Claude gets `--tools ""`, `--restricted`, `--safe-mode`,
//!   `--strict-mcp-config` and a deny list; Codex gets a read-only sandbox and every tool feature
//!   turned off. An agent that reports a tool anyway is killed ([`wire::Mapper`]).
//! - see an API key: the environment is an allow list without them ([`proc::EnvPolicy`]).
//! - take a path or a program from settings: the binary is found on `PATH` and never configured.
//! - outlive its round: Stop, a timeout and a dropped stream kill its process group.
//!
//! What Cartoline can't control: where the agent itself connects, and the organisation policy its
//! own settings apply. `local_only` refuses these providers for that reason.

pub mod detect;
pub mod proc;
pub mod wire;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use self::proc::{EnvPolicy, LINE_CAP, ReadErr, RunDir, TOTAL_CAP};
use self::wire::{CallSplitter, Mapper, Out};
use super::client::{ModelClient, ModelError, ModelEvent, ModelRequest, ModelStream};
use super::keys::Redactor;
use super::policy::{IDLE_TIMEOUT, cap_error_body};
use super::registry::{CLI_DEFAULT_CLAUDE, CLI_DEFAULT_CODEX, Kind};

/// Which installed agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Flavor {
    Claude,
    Codex,
}

/// Claude Code's own tools, denied by name on top of `--tools ""`.
const CLAUDE_DENY: &str = "Bash,Edit,Write,Read,Glob,Grep,NotebookEdit,WebFetch,WebSearch,Task";
/// Codex features that can run code, touch files, browse or reach apps: all off.
const CODEX_OFF: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "code_mode_host",
    "apps",
    "plugins",
    "hooks",
    "browser_use",
    "browser_use_external",
    "in_app_browser",
    "computer_use",
    "image_generation",
    "view_image",
];

impl Flavor {
    pub fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::ClaudeCli => Some(Self::Claude),
            Kind::CodexCli => Some(Self::Codex),
            _ => None,
        }
    }

    pub fn bin(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    fn default_model(self) -> &'static str {
        match self {
            Self::Claude => CLI_DEFAULT_CLAUDE,
            Self::Codex => CLI_DEFAULT_CODEX,
        }
    }

    pub(crate) fn help_args(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["--help"],
            Self::Codex => &["exec", "--help"],
        }
    }

    /// Every flag [`Self::args`] passes, as `--help` must list it.
    pub(crate) fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &[
                "--print",
                "--output-format",
                "--include-partial-messages",
                "--verbose",
                "--no-session-persistence",
                "--safe-mode",
                "--restricted",
                "--tools",
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--no-chrome",
                "--permission-mode",
                "dontAsk",
                "--permission-prompts",
                "--disallowedTools",
                "--system-prompt",
                "--model",
                "--effort",
            ],
            Self::Codex => &[
                "--json",
                "--ephemeral",
                "--skip-git-repo-check",
                "--ignore-user-config",
                "--ignore-rules",
                "--sandbox",
                "read-only",
                "--web-search",
                "--no-subagents",
                "--no-read-memories",
                "--color",
                "--cd",
                "--disable",
                "--model",
                "--effort",
            ],
        }
    }

    /// Features `codex features list` must name, because [`Self::args`] turns them off.
    pub(crate) fn features(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &[],
            Self::Codex => CODEX_OFF,
        }
    }

    pub fn login_hint(self) -> &'static str {
        match self {
            Self::Claude => {
                "run `claude auth login` in a terminal. Cartoline doesn't pass ANTHROPIC_API_KEY \
                 on, so a claude that uses only that key shows as not signed in"
            }
            Self::Codex => "run `codex login` in a terminal",
        }
    }

    pub fn install_hint(self) -> &'static str {
        match self {
            Self::Claude => "install Claude Code so `claude` is on your PATH",
            Self::Codex => "install the Codex CLI so `codex` is on your PATH",
        }
    }

    /// The argument vector for one round. No shell sees it; the prompt is not in it.
    pub fn args(
        self,
        model: Option<&str>,
        effort: Option<&str>,
        system: &str,
        dir: &Path,
    ) -> Vec<OsString> {
        let mut a: Vec<OsString> = Vec::new();
        let mut push = |s: &str| a.push(s.into());
        match self {
            Self::Claude => {
                for s in [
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
                    // `""` is how `--help` says "no tools"; the next argument is a flag, so the
                    // list ends here.
                    "--tools",
                    "",
                ] {
                    push(s);
                }
                push(&format!("--disallowedTools={CLAUDE_DENY}"));
                push(&format!("--system-prompt={system}"));
                if let Some(m) = model {
                    push(&format!("--model={m}"));
                }
                if let Some(e) = effort {
                    push(&format!("--effort={e}"));
                }
            }
            Self::Codex => {
                for s in [
                    "exec",
                    "--json",
                    "--ephemeral",
                    "--skip-git-repo-check",
                    "--ignore-user-config",
                    "--ignore-rules",
                    "--sandbox",
                    "read-only",
                    "--web-search",
                    "disabled",
                    "--no-subagents",
                    "--no-read-memories",
                    "--color",
                    "never",
                ] {
                    push(s);
                }
                for f in CODEX_OFF {
                    push("--disable");
                    push(f);
                }
                if let Some(m) = model {
                    push(&format!("--model={m}"));
                }
                if let Some(e) = effort {
                    push(&format!("--effort={e}"));
                }
                a.push("--cd".into());
                a.push(dir.as_os_str().to_owned());
                // The prompt is read from stdin.
                a.push("-".into());
            }
        }
        a
    }

    /// The environment for one round: `env` plus the round's output token cap where the agent
    /// reads one (Claude Code's `CLAUDE_CODE_MAX_OUTPUT_TOKENS`, as HTTP sends `max_tokens`).
    fn output_env(self, env: &EnvPolicy, max_output_tokens: u32) -> EnvPolicy {
        match self {
            Self::Claude => env.with(
                "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
                &max_output_tokens.to_string(),
            ),
            Self::Codex => env.clone(),
        }
    }

    /// The reasoning setting the agent takes for an Ask tier, if any.
    fn effort(self, e: Option<&str>) -> Option<String> {
        let e = e?;
        let ok = match self {
            Self::Claude => matches!(e, "low" | "medium" | "high" | "xhigh" | "max"),
            Self::Codex => matches!(e, "low" | "medium" | "high"),
        };
        ok.then(|| e.to_owned())
    }

    /// The model to pass, or `None` for the agent's default. A name that could read as a flag or
    /// holds anything but a model id's characters is dropped.
    pub fn model(self, m: &str) -> Option<String> {
        let ok = !m.is_empty()
            && m.len() <= 100
            && m.starts_with(|c: char| c.is_ascii_alphanumeric())
            && m.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']')
            });
        (ok && m != self.default_model()).then(|| m.to_owned())
    }
}

/// Waits for one round. The round can never outlast the run: `wall` counts from when the client
/// was built, which is when the run chose its model.
#[derive(Clone, Copy, Debug)]
pub struct CliLimits {
    pub first: Duration,
    pub idle: Duration,
    pub wall: Duration,
    pub line_cap: usize,
    pub total_cap: usize,
}

impl Default for CliLimits {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(20),
            idle: IDLE_TIMEOUT,
            wall: crate::ask::runs::WALL_CLOCK,
            line_cap: LINE_CAP,
            total_cap: TOTAL_CAP,
        }
    }
}

struct Inner {
    flavor: Flavor,
    bin: PathBuf,
    env: EnvPolicy,
    data: PathBuf,
    redactor: Arc<Redactor>,
    limits: CliLimits,
    born: Instant,
}

/// A `ModelClient` over an installed agent. Stateless between rounds: each `stream` is one new
/// process with the whole request on stdin. The model comes from each request, as for HTTP, so a
/// `--model` override set on the run reaches the agent.
pub struct CliClient(Arc<Inner>);

impl CliClient {
    pub fn new(
        flavor: Flavor,
        bin: PathBuf,
        env: EnvPolicy,
        data: &Path,
        redactor: Arc<Redactor>,
        limits: CliLimits,
    ) -> Self {
        Self(Arc::new(Inner {
            flavor,
            bin,
            env,
            data: data.to_owned(),
            redactor,
            limits,
            born: Instant::now(),
        }))
    }
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

type Tx = mpsc::Sender<Result<ModelEvent, ModelError>>;

impl ModelClient for CliClient {
    fn stream(&self, req: ModelRequest) -> ModelStream {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            let e = ModelError("no async runtime to run the agent on".into());
            return Box::pin(futures_util::stream::iter([Err(e)]));
        };
        let (tx, rx) = mpsc::channel(32);
        let inner = self.0.clone();
        // The task owns the process; dropping the stream aborts the task, which kills the group.
        let task = rt.spawn(async move {
            if let Err(e) = inner.call(req, &tx).await {
                let _ = tx.send(Err(e)).await;
            }
        });
        Box::pin(futures_util::stream::unfold(
            (rx, AbortOnDrop(task)),
            |(mut rx, guard)| async move { rx.recv().await.map(|item| (item, (rx, guard))) },
        ))
    }
}

fn ms(d: Duration) -> u32 {
    u32::try_from(d.as_millis()).unwrap_or(u32::MAX)
}

/// Characters of answer text per output token allowed before a round is cut. Claude gets the
/// token cap itself ([`Flavor::output_env`]); Codex has no such setting, so this is the bound
/// there, and the backstop for both. Generous, so a cap the agent honours is never hit first.
pub const CHARS_PER_TOKEN: usize = 6;

/// The most answer text a round may stream: `max_output_tokens` × [`CHARS_PER_TOKEN`].
pub fn text_cap(max_output_tokens: u32) -> usize {
    usize::try_from(max_output_tokens)
        .unwrap_or(usize::MAX)
        .saturating_mul(CHARS_PER_TOKEN)
}

impl Inner {
    async fn call(&self, req: ModelRequest, tx: &Tx) -> Result<(), ModelError> {
        let t0 = Instant::now();
        let deadline = self.born + self.limits.wall;
        let round = req.steps.len() + 1;
        let input = wire::render(&req, self.flavor).into_bytes();
        let dir = RunDir::new(&self.data)
            .map_err(|_| ModelError("the agent's working folder couldn't be made".into()))?;
        let effort = self.flavor.effort(req.effort.as_deref());
        let model = self.flavor.model(&req.model);
        let args = self
            .flavor
            .args(model.as_deref(), effort.as_deref(), &req.system, dir.path());
        let env = self.flavor.output_env(&self.env, req.max_output_tokens);
        let cap = text_cap(req.max_output_tokens);
        let mut p = proc::spawn(
            &self.bin,
            &args,
            &env,
            dir,
            input,
            self.limits.line_cap,
            self.limits.total_cap,
        )
        .map_err(|e| ModelError(format!("the agent couldn't start: {}", e.kind())))?;
        let send = |e: ModelEvent| async { tx.send(Ok(e)).await.is_ok() };
        if !send(ModelEvent::Spawned {
            ms: ms(t0.elapsed()),
        })
        .await
        {
            return Ok(());
        }
        let (mut map, mut split) = (Mapper::new(self.flavor), CallSplitter::new(round));
        let (mut first_line, mut first_text, mut done) = (true, true, false);
        let mut usage = None;
        // Characters of answer text so far, against `cap`.
        let mut said = 0usize;
        while !done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                p.terminate().await;
                return Err(ModelError("the agent ran past the run's time limit".into()));
            }
            // Codex streams nothing while it reasons (no deltas, only whole items), so once it
            // has started, silence is normal and only the run's wall clock bounds the round.
            // Claude's partial messages flow all the time, so a gap there means it is stuck.
            let wait = if first_line {
                self.limits.first
            } else if self.flavor == Flavor::Codex {
                left
            } else {
                self.limits.idle
            }
            .min(left);
            let line = match p.line(wait).await {
                Ok(Some(l)) => l,
                Ok(None) => break,
                Err(ReadErr::Timeout) => {
                    p.terminate().await;
                    return Err(ModelError(if Instant::now() >= deadline {
                        "the agent ran past the run's time limit".into()
                    } else if first_line {
                        format!(
                            "the agent didn't start answering within {} s",
                            wait.as_secs()
                        )
                    } else {
                        "the agent went quiet".into()
                    }));
                }
                Err(ReadErr::TooLarge) => {
                    return Err(ModelError(
                        "the agent's output was too large, so Cartoline stopped it".into(),
                    ));
                }
                Err(ReadErr::Io) => {
                    return Err(ModelError("the agent's output couldn't be read".into()));
                }
            };
            first_line = false;
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) else {
                continue;
            };
            for out in map.feed(&v)? {
                match out {
                    Out::Text(t) => {
                        said = said.saturating_add(t.chars().count());
                        let text = split.push(&t)?;
                        if text.is_empty() {
                            continue;
                        }
                        if first_text {
                            first_text = false;
                            let first = ModelEvent::FirstToken {
                                ms: ms(t0.elapsed()),
                            };
                            if !send(first).await {
                                return Ok(());
                            }
                        }
                        if !send(ModelEvent::Text(text)).await {
                            return Ok(());
                        }
                    }
                    Out::Usage {
                        prompt,
                        completion,
                        cached,
                        cache_write,
                    } => {
                        usage = Some(ModelEvent::Usage {
                            prompt,
                            completion,
                            cached,
                            cache_write,
                        });
                    }
                    Out::Done => done = true,
                }
            }
            if !done && said > cap {
                // Past the round's output cap: stop the agent and end the round with what came.
                p.terminate().await;
                tracing::info!(chars = said, cap, "installed agent passed the output cap");
                done = true;
            }
        }
        if !done {
            let code = p.finish(Duration::from_secs(2)).await;
            let tail = self
                .redactor
                .redact(&p.stderr_tail(Duration::from_secs(1)).await);
            // Only a failed exit is read for sign-in: a clean exit's stderr is noise.
            if code.is_some_and(|c| c != 0) && wire::about_sign_in(&tail) {
                return Err(map.failure(&tail));
            }
            let code = code.map_or_else(|| "no exit code".into(), |c| format!("exit {c}"));
            let tail = cap_error_body(tail.trim());
            return Err(ModelError(if tail.is_empty() {
                format!("the agent stopped without an answer ({code})")
            } else {
                format!("the agent stopped without an answer ({code}): {tail}")
            }));
        }
        let (rest, calls) = split.finish();
        if !rest.is_empty() {
            if first_text {
                let first = ModelEvent::FirstToken {
                    ms: ms(t0.elapsed()),
                };
                if !send(first).await {
                    return Ok(());
                }
            }
            if !send(ModelEvent::Text(rest)).await {
                return Ok(());
            }
        }
        for c in calls.into_iter().chain(usage).chain([ModelEvent::Done]) {
            if !send(c).await {
                return Ok(());
            }
        }
        // Reap the leader and anything it left in its group.
        p.finish(Duration::from_secs(2)).await;
        Ok(())
    }
}

/// The client for a provider of kind `kind`, when its agent is ready; `None` otherwise, which
/// leaves the map's own answer. Reads the detection cache; a cold cache probes now (off the
/// async threads: the caller is `App::model` or the CLI).
pub fn client(
    kind: Kind,
    env: EnvPolicy,
    data: &Path,
    redactor: Arc<Redactor>,
) -> Option<CliClient> {
    let flavor = Flavor::of(kind)?;
    let d = detect::detect(flavor, &env);
    if !d.ready() {
        return None;
    }
    Some(CliClient::new(
        flavor,
        d.bin?,
        env,
        data,
        redactor,
        CliLimits::default(),
    ))
}

#[cfg(all(test, unix))]
mod tests;
