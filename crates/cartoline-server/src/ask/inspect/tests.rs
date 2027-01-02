use super::super::agent::{DEFAULT_INPUT_CEILING, Model};
use super::super::budget;
use super::super::history;
use super::super::runs::{Run, start};
use super::*;
use crate::ai::client::fake::Fake;
use crate::ai::client::{ModelClient, ModelEvent};
use cartoline_api::types::{DroppedCitation, RemovedSentence, RunRequest};
use serde_json::Value;
use std::time::{Duration, Instant};

const WS: &str = "northwind";
const Q: &str = "What breaks if I change schema.ts?";
const GOOD: &str = "bus.ts imports schema.ts [e1][e2][e13].";
const KEY: &str = "AKIAIOSFODNN7EXAMPLE";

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

fn ask(
    rt: &tokio::runtime::Runtime,
    app: &Arc<App>,
    client: Option<Arc<dyn ModelClient>>,
    question: &str,
    ultra: bool,
) -> Arc<Run> {
    app.ask.set_model(client.map(|client| Model {
        client,
        name: "fake-1".into(),
        tier: 1,
        input_ceiling: DEFAULT_INPUT_CEILING,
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
        ultra,
    };
    let run = rt.block_on(async { start(app, WS, req) }).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !run.is_done() {
        assert!(Instant::now() < end, "the run didn't finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The turn row and its context are written before `done`, but give a slow disk a moment.
    std::thread::sleep(Duration::from_millis(50));
    run
}

fn turn_id(run: &Run) -> String {
    let (_, data) = run
        .events(0)
        .into_iter()
        .find(|e| e.0 == "run.started")
        .unwrap();
    serde_json::from_str::<Value>(&data).unwrap()["turn_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn model_fake() -> Arc<Fake> {
    Arc::new(Fake::new(vec![vec![
        ModelEvent::Text(GOOD.into()),
        ModelEvent::Usage {
            prompt: 150,
            completion: 20,
            cached: 0,
            cache_write: 0,
        },
        ModelEvent::Done,
    ]]))
}

/// The nonce the thread used, as the model's request declared it.
fn nonce_of(fake: &Fake) -> String {
    let seen = fake.seen.lock().unwrap();
    let c = &seen[0].messages.last().unwrap().content;
    c.split("Data tag nonce: ")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned()
}

#[test]
fn a_turn_with_a_model_reads_back_as_it_ran() {
    let (_d, app, rt) = app();
    let fake = model_fake();
    let run = ask(&rt, &app, Some(fake.clone()), &format!("{Q} {KEY}"), false);
    let id = turn_id(&run);
    let c = load(&app.data_dir, WS, &id).unwrap().expect("stored");
    let nonce = nonce_of(&fake);
    assert_eq!(nonce.len(), 32);

    // Nothing stored or served names the nonce; the tags say NONCE instead.
    let body = serde_json::to_string(&c).unwrap();
    assert!(!body.contains(&nonce));
    assert!(body.contains("<data-NONCE>"));
    assert!(c.messages[0].content.contains("Data tag nonce: NONCE"));
    let conn = crate::activity::open_existing(&app.data_dir, WS)
        .unwrap()
        .unwrap();
    let raw: Vec<u8> = conn
        .query_row("SELECT body FROM ask_context", [], |r| r.get(0))
        .unwrap();
    let json = String::from_utf8({
        let mut v = Vec::new();
        std::io::Read::read_to_end(
            &mut brotli_decompressor::Decompressor::new(&raw[..], 4096),
            &mut v,
        )
        .unwrap();
        v
    })
    .unwrap();
    assert!(!json.contains(&nonce), "the nonce is never written");
    assert!(
        raw.len() < json.len(),
        "stored compressed: {} < {}",
        raw.len(),
        json.len()
    );
    // The secrets gate's output is what is served: no key in the blocks.
    assert!(!body.contains(KEY));

    // The system prompt is shown, with the five tools the model had.
    assert_eq!(c.system, super::super::prompt::system());
    let names: Vec<&str> = c.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["describe", "find", "impact", "neighbors", "path"]);
    assert!(c.usage.as_ref().is_some_and(|u| u.prompt_tokens == 150));
    assert_eq!(c.tokens.reported, Some(150));

    // The cited handles are marked, and the rest are context.
    let cited: Vec<&str> = c
        .handles
        .iter()
        .filter(|h| h.outcome == HandleOutcome::Cited)
        .map(|h| h.handle.as_str())
        .collect();
    assert_eq!(cited, ["e1", "e2", "e13"]);
    assert!(
        c.handles
            .iter()
            .any(|h| h.outcome == HandleOutcome::Context)
    );
    assert!(c.handles.iter().all(|h| h.reached_by.is_some()));

    // Read again, from the file, it is the same.
    let again = load(&app.data_dir, WS, &id).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&c).unwrap(),
        serde_json::to_value(&again).unwrap()
    );
    // the prompt carries today's date; pin it so the golden doesn't change at midnight
    let json = serde_json::to_string_pretty(&c).unwrap();
    let json = match json.split_once("Date: ") {
        Some((head, tail)) => format!("{head}Date: DATE{}", &tail[tail.find("\\n").unwrap()..]),
        None => json,
    };
    insta::assert_snapshot!("with_a_model", json);
}

#[test]
fn a_turn_with_no_model_has_handles_and_outcomes_but_no_prompt() {
    let (_d, app, rt) = app();
    let run = ask(&rt, &app, None, Q, false);
    let c = load(&app.data_dir, WS, &turn_id(&run)).unwrap().unwrap();
    assert!(c.system.is_empty() && c.blocks.is_empty() && c.messages.is_empty());
    assert_eq!(c.budget, 0);
    assert!(!c.handles.is_empty());
    assert!(c.handles.iter().any(|h| h.outcome == HandleOutcome::Cited));
    insta::assert_snapshot!("engine_only", serde_json::to_string_pretty(&c).unwrap());
}

#[test]
fn an_ultra_run_records_the_packers_scores_and_what_it_seeded_from() {
    let (_d, app, rt) = app();
    let run = ask(&rt, &app, Some(model_fake()), Q, true);
    // `ask` set ultra on the request, not the model; the run copies it across.
    let c = load(&app.data_dir, WS, &turn_id(&run)).unwrap().unwrap();
    assert!(c.ultra);
    assert!(!c.seeds.is_empty());
    let packed: Vec<_> = c
        .handles
        .iter()
        .filter(|h| h.reached_by.as_deref() == Some("pagerank"))
        .collect();
    assert!(!packed.is_empty(), "ultra added rows");
    assert!(packed.iter().all(|h| h.score.is_some()));
    assert!(
        c.handles
            .iter()
            .filter(|h| h.reached_by.as_deref() != Some("pagerank"))
            .all(|h| h.score.is_none())
    );
}

#[test]
fn a_dropped_row_is_marked_and_a_forgotten_thread_takes_its_context() {
    let (_d, app, _rt) = app();
    let table: Vec<Handle> = (1..=3)
        .map(|i| Handle {
            handle: format!("e{i}"),
            kind: HandleKind::Node,
            id: format!("n{i}"),
            label: if i == 3 {
                "x".repeat(prompt_cap() + 5)
            } else {
                format!("file{i}.ts")
            },
            from: 0,
            to: None,
            ends: None,
            reached_by: None,
        })
        .collect();
    let cap = Captured {
        system: "s".into(),
        tools: vec![],
        date: "1/1/2026".into(),
        blocks: vec![],
        dropped: vec!["e2".into()],
        seeds: vec![],
        scores: vec![],
        ultra: false,
        budget: 10,
        estimated: 9,
        left_out: 1,
        reported: None,
        usage: None,
    };
    let cited: HashSet<&str> = ["e1"].into();
    history::begin(&app.data_dir, WS, "th", "t1", "q", None).unwrap();
    let removed = [RemovedSentence {
        text: "It also calls nothing.".into(),
        why: "no citation stands".into(),
        cites: vec![DroppedCitation {
            handle: "e9".into(),
            why: "that citation is not in this turn's results".into(),
        }],
    }];
    save(
        &app.data_dir,
        WS,
        "t1",
        Some(&cap),
        &table,
        &[],
        &cited,
        1,
        &removed,
    )
    .unwrap();
    let c = load(&app.data_dir, WS, "t1").unwrap().unwrap();
    assert_eq!(
        c.removed, removed,
        "the removed sentences are kept for debugging"
    );
    let out: Vec<_> = c.handles.iter().map(|h| h.outcome).collect();
    assert_eq!(
        out,
        [
            HandleOutcome::Cited,
            HandleOutcome::Dropped,
            HandleOutcome::Cut
        ]
    );
    assert!(load(&app.data_dir, WS, "other").unwrap().is_none());
    assert!(history::delete(&app.data_dir, WS, "th").unwrap());
    assert!(load(&app.data_dir, WS, "t1").unwrap().is_none());
    save(&app.data_dir, WS, "t2", None, &[], &[], &cited, 0, &[]).unwrap();
    history::forget(&app.data_dir, WS).unwrap();
    assert!(load(&app.data_dir, WS, "t2").unwrap().is_none());
}

fn prompt_cap() -> usize {
    prompt::NAME_CAP
}

#[test]
fn a_400_kb_context_round_trips_small() {
    let (_d, app, _rt) = app();
    let text = "<data-NONCE>src/payments/checkout.ts</data-NONCE> imports a thing\n".repeat(6_000);
    assert!(text.len() > 390_000);
    let cap = Captured {
        system: "s".into(),
        tools: vec![],
        date: "1/1/2026".into(),
        blocks: vec![
            ContextBlock {
                handle: Some("e1".into()),
                label: "a".into(),
                text,
                tokens: 100_000,
            },
            ContextBlock {
                handle: None,
                label: "question".into(),
                text: "q".into(),
                tokens: 1,
            },
        ],
        dropped: vec![],
        seeds: vec![],
        scores: vec![],
        ultra: true,
        budget: 100_000,
        estimated: 100_000,
        left_out: 0,
        reported: None,
        usage: None,
    };
    let at = Instant::now();
    save(
        &app.data_dir,
        WS,
        "big",
        Some(&cap),
        &[],
        &[],
        &HashSet::new(),
        0,
        &[],
    )
    .unwrap();
    let c = load(&app.data_dir, WS, "big").unwrap().unwrap();
    assert_eq!(c.blocks[0].text.len(), cap.blocks[0].text.len());
    assert!(at.elapsed() < Duration::from_secs(2));
    let conn = crate::activity::open_existing(&app.data_dir, WS)
        .unwrap()
        .unwrap();
    let n: i64 = conn
        .query_row("SELECT length(body) FROM ask_context", [], |r| r.get(0))
        .unwrap();
    assert!(
        n < 40_000,
        "400 KB of repeated findings stored in {n} bytes"
    );
}

#[test]
fn the_nonce_is_redacted_by_value_and_by_shape() {
    let n = "0123456789abcdef0123456789abcdef";
    let t = format!("<data-{n}>x</data-{n}> Data tag nonce: {n} and {n}");
    assert_eq!(
        prompt::redact_nonce(&t, n),
        "<data-NONCE>x</data-NONCE> Data tag nonce: NONCE and NONCE"
    );
    // A nonce the caller doesn't have is still caught where it sits in a tag or the declaration.
    let other = "fedcba9876543210fedcba9876543210";
    let t = format!("<data-{other}>é</data-{other}>\nData tag nonce: {other}");
    assert_eq!(
        prompt::redact_nonce(&t, ""),
        "<data-NONCE>é</data-NONCE>\nData tag nonce: NONCE"
    );
    // Ordinary text and short ids are left alone.
    let t = "data-id and nonce: abc, data-0123";
    assert_eq!(prompt::redact_nonce(t, ""), t);
    // Removal can't assemble one.
    assert_eq!(prompt::redact_nonce("abab", "ab"), "NONCENONCE".to_owned());
}
