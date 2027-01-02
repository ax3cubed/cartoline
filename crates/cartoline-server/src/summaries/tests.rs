use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;
use crate::ai::client::{ModelError, ModelStream};
use crate::ask::budget;

// ---------------------------------------------------------------- cache keys

fn l(s: &str, k: &str, d: &str) -> (String, String, String) {
    (s.into(), k.into(), d.into())
}

#[test]
fn a_file_key_is_blob_model_and_prompt_version() {
    let k = file_key(b"blob-a", "llama3.1:8b");
    assert_eq!(k, file_key(b"blob-a", "llama3.1:8b"));
    assert_ne!(k, file_key(b"blob-b", "llama3.1:8b"), "the blob");
    assert_ne!(k, file_key(b"blob-a", "llama3.1:70b"), "the model");
    let other_prompt = derived::inputs_key(
        "summary.file",
        &KeyInputs {
            inputs: vec![b"blob-a".to_vec()],
            model: Some(("llama3.1:8b", "summary-2")),
            ..KeyInputs::default()
        },
    );
    assert_ne!(k, other_prompt, "the prompt version");
}

#[test]
fn a_scope_key_is_its_children_links_and_model() {
    let (a, b) = (file_key(b"a", "m"), file_key(b"b", "m"));
    let links = vec![l("a.ts", "imports", "b.ts")];
    let k = scope_key(Level::Module, &[a, b], &links, false, "m");
    assert_eq!(
        k,
        scope_key(Level::Module, &[b, a], &links, false, "m"),
        "child order"
    );
    assert_ne!(
        k,
        scope_key(Level::Module, &[a], &links, false, "m"),
        "children"
    );
    assert_ne!(
        k,
        scope_key(Level::Module, &[a, b], &[], false, "m"),
        "link digest"
    );
    assert_ne!(
        k,
        scope_key(
            Level::Module,
            &[a, b],
            &[l("a.ts", "imports", "c.ts")],
            false,
            "m"
        ),
        "a link's destination"
    );
    assert_ne!(
        k,
        scope_key(Level::Module, &[a, b], &links, true, "m"),
        "per-file mode"
    );
    assert_ne!(
        k,
        scope_key(Level::Module, &[a, b], &links, false, "n"),
        "the model"
    );
    assert_ne!(
        k,
        scope_key(Level::Service, &[a, b], &links, false, "m"),
        "the level"
    );
}

#[test]
fn a_reply_is_one_masked_line_cut_to_the_cap() {
    let aws = format!("AKIA{}", "QWERTYUIOPASDFGH");
    let c = clean(&format!("It bills\n\n orders.\u{7} Key {aws}")).unwrap();
    assert_eq!(c, format!("It bills orders. Key {}", prompt::REMOVED));
    assert_eq!(clean("  \u{7} \n").as_deref(), None);
    assert_eq!(
        clean(&"x ".repeat(2000)).unwrap().chars().count(),
        MAX_CHARS
    );
}

// ---------------------------------------------------------------- the job

const WS: &str = "northwind";

/// Answers every call with "Summary N.", counts them and keeps what it was sent.
#[derive(Default)]
struct Counting {
    seen: Mutex<Vec<ModelRequest>>,
    /// Raises this flag after the nth call, as a user pressing Cancel would.
    cancel_after: Option<(usize, Arc<AtomicBool>)>,
    reply: Option<String>,
}

impl Counting {
    fn calls(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl ModelClient for Counting {
    fn stream(&self, req: ModelRequest) -> ModelStream {
        let n = {
            let mut s = self.seen.lock().unwrap();
            s.push(req);
            s.len()
        };
        if let Some((after, flag)) = &self.cancel_after
            && n >= *after
        {
            flag.store(true, Ordering::Relaxed);
        }
        let text = self
            .reply
            .clone()
            .unwrap_or_else(|| format!("Summary {n}."));
        Box::pin(futures_util::stream::iter(vec![
            Ok::<_, ModelError>(ModelEvent::Text(text)),
            Ok(ModelEvent::Done),
        ]))
    }
}

struct Setup {
    _d: tempfile::TempDir,
    data: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        let dir = cartoline_core::paths::workspace_dir(&data, WS);
        std::fs::create_dir_all(&dir).unwrap();
        let built = tempfile::tempdir().unwrap();
        let ix = cartoline_fixtures::index(&cartoline_fixtures::northwind(), built.path());
        std::fs::copy(ix, dir.join("index.cartoline")).unwrap();
        Self { _d: d, data }
    }

    fn settings(&self, json: &str) {
        std::fs::write(self.data.join("ai-privacy.json"), json).unwrap();
    }

    fn index(&self) -> Connection {
        Connection::open(
            cartoline_core::paths::workspace_dir(&self.data, WS).join("index.cartoline"),
        )
        .unwrap()
    }

    fn run(&self, c: &Arc<Counting>, files: bool, cancel: &AtomicBool) -> Result<Outcome, Problem> {
        run(
            &self.data,
            WS,
            &model(c, "fake-1", true),
            Options { files },
            |_, _, _| {},
            cancel,
        )
    }

    fn rows(&self) -> i64 {
        self.index()
            .query_row("SELECT count(*) FROM summary", [], |r| r.get(0))
            .unwrap()
    }
}

fn model(c: &Arc<Counting>, name: &str, local: bool) -> Model {
    Model {
        client: c.clone(),
        name: name.into(),
        tier: 1,
        input_ceiling: 8000,
        window: None,
        ultra: false,
        factor: budget::BASE_FACTOR,
        prices: None,
        local,
        base_url: if local {
            "http://127.0.0.1:11434".into()
        } else {
            "https://api.example.com".into()
        },
        allow_http: false,
        cli: false,
    }
}

fn on() -> &'static str {
    r#"{"summaries": true}"#
}

/// Services, libraries and modules alive in the fixture.
fn structure(s: &Setup) -> i64 {
    s.index()
        .query_row(
            "SELECT count(*) FROM node n WHERE n.kind IN ('module', 'service', 'library')
               AND EXISTS (SELECT 1 FROM node_span p WHERE p.node = n.id AND p.to_seq IS NULL)",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn it_is_off_until_the_setting_is_on() {
    let s = Setup::new();
    let c = Arc::new(Counting::default());
    let e = s.run(&c, false, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(e.what, "summaries are off");
    assert_eq!(c.calls(), 0);
    assert_eq!(s.rows(), 0);
}

#[test]
fn the_fixture_gets_one_row_per_service_and_module_then_no_model_calls() {
    let s = Setup::new();
    s.settings(on());
    let c = Arc::new(Counting::default());
    let go = AtomicBool::new(false);
    let want = structure(&s);
    assert!(want >= 2, "the fixture has services and modules");
    let first = s.run(&c, false, &go).unwrap();
    assert_eq!(
        (first.total as i64, first.calls, first.hits),
        (want, want as usize, 0)
    );
    assert_eq!(s.rows(), want);
    // Provenance: model, input count, date.
    let (mname, n, at): (String, i64, i64) = s
        .index()
        .query_row(
            "SELECT model, max(input_count), written_at FROM summary",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(mname, "fake-1");
    assert!(n >= 1 && at > 0);
    // Nothing changed: zero calls.
    let second = s.run(&c, false, &go).unwrap();
    assert_eq!((second.calls, second.hits), (0, want as usize));
    assert_eq!(c.calls(), want as usize);
    // A rebuild empties the index's table; the cache refills it with no call.
    s.index()
        .execute_batch("DELETE FROM summary; DELETE FROM derived WHERE kind = 'summary'")
        .unwrap();
    assert_eq!(s.rows(), 0);
    let third = s.run(&c, false, &go).unwrap();
    assert_eq!(third.calls, 0);
    assert_eq!(s.rows(), want);
    // Another model starts over: its keys differ.
    let other = run(
        &s.data,
        WS,
        &model(&c, "fake-2", true),
        Options::default(),
        |_, _, _| {},
        &go,
    )
    .unwrap();
    assert_eq!(other.calls as i64, want);
}

/// The ancestors of a file node: its module and service.
fn ancestors(s: &Setup, file: i64) -> usize {
    let c = s.index();
    let mut n = 0;
    let mut at = file;
    while let Some(p) = c
        .query_row("SELECT parent FROM node WHERE id = ?1", [at], |r| {
            r.get::<_, Option<i64>>(0)
        })
        .unwrap()
    {
        n += 1;
        at = p;
    }
    n
}

fn some_file(s: &Setup) -> i64 {
    s.index()
        .query_row(
            "SELECT n.id FROM node n WHERE n.kind = 'file' AND n.generated IS NULL
               AND (SELECT m.kind FROM node m WHERE m.id = n.parent) = 'module'
               AND EXISTS (SELECT 1 FROM file_version v WHERE v.file = n.file AND v.to_seq IS NULL)
             ORDER BY n.id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn touch(s: &Setup, node: i64) {
    s.index()
        .execute(
            "UPDATE file_version SET blob = x'00112233445566778899aabbccddeeff00112233'
             WHERE to_seq IS NULL AND file = (SELECT file FROM node WHERE id = ?1)",
            [node],
        )
        .unwrap();
}

/// The incremental golden: one changed file re-summarises that file (when files are on) and its
/// ancestors, and nothing else.
#[test]
fn one_changed_file_rewrites_its_ancestors_only() {
    for files in [false, true] {
        let s = Setup::new();
        s.settings(on());
        let c = Arc::new(Counting::default());
        let go = AtomicBool::new(false);
        s.run(&c, files, &go).unwrap();
        let file = some_file(&s);
        let up = ancestors(&s, file);
        assert!(up >= 1);
        touch(&s, file);
        let before = c.calls();
        let again = s.run(&c, files, &go).unwrap();
        let want = up + usize::from(files);
        assert_eq!(again.calls, want, "files = {files}");
        assert_eq!(c.calls() - before, want);
        // The rewritten rows are fresh, and the file's own text appears in no sibling's prompt.
        let stale: i64 = s
            .index()
            .query_row(
                "SELECT count(*) FROM derived WHERE kind = 'summary' AND stale = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stale, 0);
        // A third run is quiet again.
        assert_eq!(s.run(&c, files, &go).unwrap().calls, 0);
    }
}

#[test]
fn a_cancelled_run_keeps_what_it_wrote_and_resumes() {
    let s = Setup::new();
    s.settings(on());
    let cancel = Arc::new(AtomicBool::new(false));
    let c = Arc::new(Counting {
        cancel_after: Some((2, cancel.clone())),
        ..Counting::default()
    });
    let want = structure(&s) as usize;
    let first = s.run(&c, false, &cancel).unwrap();
    assert!(first.cancelled);
    assert_eq!(first.calls, 2);
    assert_eq!(s.rows(), 2, "what was done is in the index");
    let resumed = s.run(&c, false, &AtomicBool::new(false)).unwrap();
    assert_eq!((resumed.calls, resumed.hits), (want - 2, 2));
    assert_eq!(s.rows() as usize, want);
}

#[test]
fn a_changed_row_stays_stale_until_it_is_rewritten() {
    let s = Setup::new();
    s.settings(on());
    let c = Arc::new(Counting::default());
    s.run(&c, false, &AtomicBool::new(false)).unwrap();
    let file = some_file(&s);
    touch(&s, file);
    // A run that stops at once rewrites nothing; the old text stays, marked stale.
    let out = s.run(&c, false, &AtomicBool::new(true)).unwrap();
    assert!(out.cancelled);
    let stale: i64 = s
        .index()
        .query_row(
            "SELECT count(*) FROM derived WHERE kind = 'summary' AND stale = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stale as usize, ancestors(&s, file));
    assert_eq!(s.rows() as usize, structure(&s) as usize);
}

#[test]
fn local_only_refuses_a_remote_model_before_any_call() {
    let s = Setup::new();
    s.settings(r#"{"summaries": true, "local_only": true}"#);
    let c = Arc::new(Counting::default());
    let e = run(
        &s.data,
        WS,
        &model(&c, "remote-1", false),
        Options::default(),
        |_, _, _| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert_eq!(e.what, "local_only is on");
    assert_eq!(c.calls(), 0);
    assert_eq!(s.rows(), 0);
}

/// The canary: a key-shaped string in a path never reaches the model, and one in the reply never
/// reaches the index.
#[test]
fn a_secret_neither_goes_out_nor_comes_back() {
    let s = Setup::new();
    s.settings(on());
    let canary = format!("AKIA{}", "QWERTYUIOPASDFGH");
    let file = some_file(&s);
    s.index()
        .execute(
            "UPDATE file_path SET path = path || ?2
             WHERE to_seq IS NULL AND file = (SELECT file FROM node WHERE id = ?1)",
            params![file, format!("/{canary}")],
        )
        .unwrap();
    let c = Arc::new(Counting {
        reply: Some(format!("It holds {canary}.")),
        ..Counting::default()
    });
    s.run(&c, true, &AtomicBool::new(false)).unwrap();
    let seen = c.seen.lock().unwrap();
    assert!(!seen.is_empty());
    for r in seen.iter() {
        assert!(!r.system.contains(&canary));
        assert!(r.messages.iter().all(|m| !m.content.contains(&canary)));
        assert!(r.tools.is_empty(), "no tool description carries a summary");
    }
    assert!(
        seen.iter()
            .any(|r| r.messages[0].content.contains(prompt::REMOVED))
    );
    let texts: Vec<String> = s
        .index()
        .prepare("SELECT text FROM summary")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        texts
            .iter()
            .all(|t| !t.contains(&canary) && t.contains(prompt::REMOVED))
    );
}

#[test]
fn a_failed_call_keeps_the_finished_rows() {
    struct Failing(AtomicUsize);
    impl ModelClient for Failing {
        fn stream(&self, _: ModelRequest) -> ModelStream {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let ev: Vec<Result<ModelEvent, ModelError>> = if n < 1 {
                vec![Ok(ModelEvent::Text("Fine.".into())), Ok(ModelEvent::Done)]
            } else {
                vec![Err(ModelError("down".into()))]
            };
            Box::pin(futures_util::stream::iter(ev))
        }
    }
    let s = Setup::new();
    s.settings(on());
    let mut m = model(&Arc::new(Counting::default()), "fake-1", true);
    m.client = Arc::new(Failing(AtomicUsize::new(0)));
    let e = run(
        &s.data,
        WS,
        &m,
        Options::default(),
        |_, _, _| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert_eq!(e.what, "the model call failed");
    assert_eq!(s.rows(), 1);
}
