use super::super::runs::{Run, start};
use super::*;
use crate::ai::client::fake::Fake;
use crate::routes::App;
use cartoline_api::types::RunRequest;
use serde_json::json;
use std::time::Instant;

const WS: &str = "northwind";
const Q: &str = "What breaks if I change schema.ts?";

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
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    (d, Arc::new(App::new(data, None, &info)), rt)
}

fn start_run(
    rt: &tokio::runtime::Runtime,
    app: &Arc<App>,
    client: Arc<dyn ModelClient>,
    ceiling: u32,
) -> Arc<Run> {
    start_asking(rt, app, client, ceiling, Q)
}

fn start_asking(
    rt: &tokio::runtime::Runtime,
    app: &Arc<App>,
    client: Arc<dyn ModelClient>,
    ceiling: u32,
    question: &str,
) -> Arc<Run> {
    app.ask.set_model(Some(Model {
        client,
        name: "fake-1".into(),
        tier: 1,
        input_ceiling: ceiling,
        window: None,
        ultra: false,
        factor: budget::BASE_FACTOR,
        prices: None,
        local: false,
        base_url: "http://127.0.0.1:11434".into(),
        allow_http: false,
        cli: false,
    }));
    let req = RunRequest {
        question: question.into(),
        at: None,
        thread_id: None,
        mentions: vec![],
        ultra: false,
    };
    rt.block_on(async { start(app, WS, req) }).unwrap()
}

fn wait(run: &Run) {
    let end = Instant::now() + Duration::from_secs(20);
    while !run.is_done() {
        assert!(Instant::now() < end, "the run didn't finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The run's events with everything that varies (ids, timings) fixed, one per line.
fn transcript(run: &Run) -> String {
    run.events(0)
        .into_iter()
        .map(|(name, data)| {
            let mut v: Value = serde_json::from_str(&data).unwrap();
            scrub(&mut v);
            format!("{name} {v}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn scrub(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match k.as_str() {
                    "ms" => *x = json!(0),
                    "run_id" | "thread_id" | "turn_id" => *x = json!("-"),
                    // The table is the engine's and has its own tests.
                    "stats" => {
                        if let Some(o) = x.as_object_mut() {
                            o.remove("handles");
                        }
                        scrub(x);
                    }
                    _ => scrub(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(scrub),
        _ => {}
    }
}

fn events(run: &Run, name: &str) -> Vec<Value> {
    run.events(0)
        .into_iter()
        .filter(|e| e.0 == name)
        .map(|e| serde_json::from_str(&e.1).unwrap())
        .collect()
}

fn text(t: &str) -> ModelEvent {
    ModelEvent::Text(t.into())
}

fn usage(prompt: u32, completion: u32) -> ModelEvent {
    ModelEvent::Usage {
        prompt,
        completion,
        cached: 0,
        cache_write: 0,
    }
}

fn call(id: &str, name: &str, args: Value) -> ModelEvent {
    ModelEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        args,
        signature: None,
    }
}

fn status(run: &Run) -> String {
    events(run, "done")[0]["status"].as_str().unwrap().into()
}

fn notice(run: &Run) -> String {
    events(run, "notice")[0]["text"].as_str().unwrap().into()
}

/// A model that never answers.
struct Pending;

impl ModelClient for Pending {
    fn stream(&self, _: ModelRequest) -> crate::ai::client::ModelStream {
        Box::pin(futures_util::stream::pending())
    }
}

fn run_with(rounds: Vec<Vec<ModelEvent>>, ceiling: u32) -> (Arc<Run>, Arc<Fake>) {
    let (_d, app, rt) = app();
    let fake = Arc::new(Fake::new(rounds));
    let run = start_run(&rt, &app, fake.clone(), ceiling);
    wait(&run);
    (run, fake)
}

fn neighbors() -> ModelEvent {
    call("t1", "neighbors", json!({"node": "n23", "depth": 1}))
}

const GOOD: &str = "bus.ts imports schema.ts [e1][e2][e13].";
const BAD: &str = "Everything breaks [e90]. Nothing works [e91]. All is lost [e92].";

#[test]
fn the_model_calls_neighbors_then_answers_with_checked_sentences_and_usage() {
    let (run, fake) = run_with(
        vec![
            vec![neighbors(), usage(100, 10), ModelEvent::Done],
            vec![text(GOOD), usage(150, 20), ModelEvent::Done],
        ],
        DEFAULT_INPUT_CEILING,
    );
    insta::assert_snapshot!("tool_use", transcript(&run));
    let calls: Vec<Value> = events(&run, "tool.call")
        .into_iter()
        .filter(|c| c["by"] == "model")
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["tool"], "neighbors");
    let s = events(&run, "sentence");
    assert_eq!(s.len(), 1);
    assert!(
        s[0].get("supported").is_none(),
        "the flag is gone: a sentence on the wire is supported"
    );
    assert_eq!(events(&run, "done")[0]["stats"]["removed"], 0);
    assert_eq!(events(&run, "usage")[0]["prompt_tokens"], 250);
    assert_eq!(status(&run), "done");
    // The second round carries the first round's call and its result, as data.
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].steps[0].calls[0].name, "neighbors");
    assert!(seen[1].steps[0].results[0].1.starts_with("<data-"));
    // Five names, sorted, and no others.
    let t: Vec<&str> = seen[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(t, ["describe", "find", "impact", "neighbors", "path"]);
}

#[test]
fn bad_citations_trigger_exactly_one_repair() {
    let (run, fake) = run_with(
        vec![
            vec![text(BAD), usage(100, 10), ModelEvent::Done],
            vec![text(GOOD), usage(120, 10), ModelEvent::Done],
        ],
        DEFAULT_INPUT_CEILING,
    );
    insta::assert_snapshot!("repair", transcript(&run));
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "one answer, one repair");
    assert!(seen[1].tools.is_empty());
    assert!(
        seen[1].steps[0]
            .then
            .as_deref()
            .unwrap()
            .contains("Rewrite")
    );
    assert_eq!(events(&run, "answer.replace").len(), 1);
    assert_eq!(status(&run), "done");
}

#[test]
fn a_repair_that_fails_too_leaves_the_engine_answer() {
    let (run, fake) = run_with(
        vec![
            vec![text(BAD), ModelEvent::Done],
            vec![text(BAD), ModelEvent::Done],
        ],
        DEFAULT_INPUT_CEILING,
    );
    insta::assert_snapshot!("repair_fails", transcript(&run));
    assert_eq!(fake.seen.lock().unwrap().len(), 2, "never a second repair");
    assert_eq!(status(&run), "fallback");
    // No unsupported sentence was ever sent, so the engine's answer is still the one on screen.
    assert!(events(&run, "sentence").is_empty());
    assert!(events(&run, "answer.replace").is_empty());
}

#[test]
fn an_unsupported_sentence_is_removed_and_counted_not_flagged() {
    // One in four is under the 30% line: no repair, the three that stand are sent, one is removed.
    let said =
        format!("{GOOD} It is used a lot [e1]. It is used some [e1]. Everything breaks [e90].");
    let (run, fake) = run_with(
        vec![vec![text(&said), usage(100, 10), ModelEvent::Done]],
        DEFAULT_INPUT_CEILING,
    );
    assert_eq!(fake.seen.lock().unwrap().len(), 1, "no repair under 30%");
    let sent: Vec<String> = events(&run, "sentence")
        .iter()
        .map(|s| s["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(!sent.iter().any(|s| s.contains("Everything breaks")));
    assert!(
        !run.events(0)
            .iter()
            .any(|e| e.0 != "tail" && e.1.contains("Everything breaks"))
    );
    let stats = &events(&run, "done")[0]["stats"];
    assert_eq!(stats["removed"], 1);
    // Board G13's step row, "3 of 4 kept", and the notice's citation with why it fell.
    assert_eq!(stats["kept"], 3);
    assert_eq!(stats["uncited"], 0);
    assert_eq!(
        stats["dropped"],
        json!([{"handle": "e90", "why": "that citation is not in this turn's results"}])
    );
    assert_eq!(status(&run), "done");
}

#[test]
fn a_provider_failure_gives_the_engine_answer_and_a_notice() {
    let (_d, app, rt) = app();
    let run = start_run(
        &rt,
        &app,
        Arc::new(Fake::failing("503 upstream")),
        DEFAULT_INPUT_CEILING,
    );
    wait(&run);
    insta::assert_snapshot!("provider_error", transcript(&run));
    assert!(notice(&run).starts_with("model call failed"));
    assert_eq!(status(&run), "fallback");
    assert!(events(&run, "sentence").is_empty());
}

#[test]
fn a_400_naming_the_effort_is_retried_once_without_it() {
    let (_d, app, rt) = app();
    let fake = Arc::new(Fake::scripted(vec![
        vec![Err(ModelError("400 invalid reasoning effort".into()))],
        vec![Ok(text(GOOD)), Ok(ModelEvent::Done)],
    ]));
    let run = start_run(&rt, &app, fake.clone(), DEFAULT_INPUT_CEILING);
    wait(&run);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].effort.as_deref(), Some("medium"));
    assert_eq!(seen[1].effort, None);
    assert_eq!(status(&run), "done");
}

#[test]
fn stop_ends_a_run_waiting_on_the_model_within_a_second() {
    let (_d, app, rt) = app();
    let run = start_run(&rt, &app, Arc::new(Pending), DEFAULT_INPUT_CEILING);
    let end = Instant::now() + Duration::from_secs(20);
    while events(&run, "answer").is_empty() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    let at = Instant::now();
    run.stop();
    wait(&run);
    assert!(at.elapsed() < Duration::from_secs(1));
    insta::assert_snapshot!("stopped", transcript(&run));
    assert_eq!(status(&run), "stopped");
}

#[test]
fn the_input_ceiling_stops_the_run_with_a_notice() {
    let (run, fake) = run_with(
        vec![
            vec![neighbors(), usage(150, 10), ModelEvent::Done],
            vec![text(GOOD), ModelEvent::Done],
        ],
        100,
    );
    insta::assert_snapshot!("ceiling", transcript(&run));
    assert_eq!(
        fake.seen.lock().unwrap().len(),
        1,
        "no round after the ceiling"
    );
    assert!(notice(&run).contains("input token limit"));
    assert_eq!(status(&run), "fallback");
}

#[test]
fn unknown_tools_and_calls_past_the_limit_return_errors_and_count() {
    let mut calls = vec![call("u", "sync", json!({}))];
    calls.extend((0..12).map(|i| call(&format!("f{i}"), "find", json!({"query": "schema"}))));
    calls.push(ModelEvent::Done);
    let (run, fake) = run_with(
        vec![calls, vec![text(GOOD), ModelEvent::Done]],
        DEFAULT_INPUT_CEILING,
    );
    let seen = fake.seen.lock().unwrap();
    let results: Vec<String> = seen[1].steps[0]
        .results
        .iter()
        .map(|r| r.1.replace(prompt::DATAMARK, " "))
        .collect();
    assert!(results[0].contains("no such tool"));
    assert!(results.last().unwrap().contains("too many tool calls"));
    // The engine made 1 call and the refused name counted 1: 10 of the model's 12 finds ran.
    let model_calls = events(&run, "tool.call")
        .into_iter()
        .filter(|c| c["by"] == "model")
        .count();
    assert_eq!(model_calls, 10);
    assert!(
        !events(&run, "tool.call")
            .iter()
            .any(|c| c["tool"] == "sync")
    );
}

/// AI-20: with `local_only` on, a run against a remote provider never reaches the client (the
/// fake counts the requests it got, which is every connection it would have opened), and a run
/// against Ollama still goes through.
#[test]
fn local_only_stops_a_remote_provider_before_any_connection() {
    for (url, reaches) in [
        ("https://api.anthropic.com", false),
        ("http://localhost:11434", true),
    ] {
        let (_d, app, rt) = app();
        let put = rt.block_on(crate::ai::routes::put_privacy(
            axum::extract::State(app.clone()),
            axum::body::Bytes::from_static(br#"{"local_only":true,"summaries":false}"#),
        ));
        assert_eq!(put.status(), 200);
        let fake = Arc::new(Fake::new(vec![vec![
            text("Nothing to add."),
            ModelEvent::Done,
        ]]));
        app.ask.set_model(Some(Model {
            client: fake.clone(),
            name: "m".into(),
            tier: 1,
            input_ceiling: 100_000,
            window: None,
            ultra: false,
            factor: budget::BASE_FACTOR,
            prices: None,
            local: false,
            base_url: url.into(),
            allow_http: false,
            cli: false,
        }));
        let req = RunRequest {
            question: Q.into(),
            at: None,
            thread_id: None,
            mentions: vec![],
            ultra: false,
        };
        let run = rt.block_on(async { start(&app, WS, req) }).unwrap();
        wait(&run);
        let calls = fake.seen.lock().unwrap().len();
        assert_eq!(calls > 0, reaches, "{url}: {}", transcript(&run));
        if !reaches {
            assert_eq!(status(&run), "fallback");
            assert!(
                notice(&run).contains("local_only is on"),
                "{}",
                notice(&run)
            );
        }
    }
}

/// The privacy notice gates the connection: a remote host nobody acknowledged is never reached
/// and the run falls back with the reason; an acknowledged host and a loopback one go through, and
/// a changed host needs its own acknowledgement.
#[test]
fn an_unacknowledged_remote_host_falls_back_and_an_acknowledged_one_runs() {
    let ack =
        r#"{"local_only":false,"summaries":false,"acknowledge":"https://api.anthropic.com:443"}"#;
    for (url, acknowledge, reaches) in [
        ("https://api.anthropic.com", false, false),
        ("https://api.anthropic.com", true, true),
        ("https://models.example.com", true, false),
        ("http://localhost:11434", false, true),
    ] {
        let (_d, app, rt) = app();
        if acknowledge {
            let put = rt.block_on(crate::ai::routes::put_privacy(
                axum::extract::State(app.clone()),
                axum::body::Bytes::from(ack),
            ));
            assert_eq!(put.status(), 200);
        }
        let fake = Arc::new(Fake::new(vec![vec![
            text("Nothing to add."),
            ModelEvent::Done,
        ]]));
        app.ask.set_model(Some(Model {
            client: fake.clone(),
            name: "m".into(),
            tier: 1,
            input_ceiling: 100_000,
            window: None,
            ultra: false,
            factor: budget::BASE_FACTOR,
            prices: None,
            local: false,
            base_url: url.into(),
            allow_http: false,
            cli: false,
        }));
        let req = RunRequest {
            question: Q.into(),
            at: None,
            thread_id: None,
            mentions: vec![],
            ultra: false,
        };
        let run = rt.block_on(async { start(&app, WS, req) }).unwrap();
        wait(&run);
        let calls = fake.seen.lock().unwrap().len();
        assert_eq!(calls > 0, reaches, "{url}: {}", transcript(&run));
        if !reaches {
            assert_eq!(status(&run), "fallback");
            assert!(notice(&run).contains("acknowledged"), "{}", notice(&run));
        }
    }
}

/// AI-19: a canary key pasted into the question (as a docstring's text would arrive) is in no
/// request the model gets, in any round.
#[test]
fn a_canary_secret_is_in_no_prompt_the_model_sees() {
    // Assembled at run time so the source holds no key-shaped literal.
    let canary = format!("AKIA{}", "QWERTYUIOPASDFGH");
    let q = format!("{Q} The docstring says key={canary}");
    let (_d, app, rt) = app();
    let fake = Arc::new(Fake::new(vec![
        vec![neighbors(), usage(100, 10), ModelEvent::Done],
        vec![text(GOOD), usage(150, 20), ModelEvent::Done],
    ]));
    let run = start_asking(&rt, &app, fake.clone(), DEFAULT_INPUT_CEILING, &q);
    wait(&run);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for r in seen.iter() {
        let all = format!("{r:?}");
        assert!(!all.contains(&canary), "the canary reached the model");
    }
    assert!(
        format!("{:?}", seen[0].messages).contains("removed"),
        "{:?}",
        seen[0].messages
    );
}
