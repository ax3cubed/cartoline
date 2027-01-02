//! None of these touch the OS keychain: the keychain slot is a `MemVault`, the file is in a temp
//! folder, and the environment is a table.

use futures_util::StreamExt;
use proptest::prelude::*;

use super::super::client::fake::Fake;
use super::super::client::{Message, Role};
use super::super::registry;
use super::*;

const CANARY: &str = "sk-cartoline-canary-7f3a9c1e5b";

fn store(env: &[(&str, &str)], dir: &Path) -> KeyStore {
    let env: HashMap<String, String> = env
        .iter()
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect();
    KeyStore::new(
        Box::new(move |k| env.get(k).cloned()),
        Some(Box::new(MemVault::default())),
        Box::new(FileVault(dir.join(FILE))),
    )
}

fn provider(id: &str) -> Provider {
    registry::load(Path::new("/nonexistent-cartoline-test"))
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap()
}

#[test]
fn a_saved_key_is_resolved_for_its_origin_and_reported_without_a_suffix() {
    let d = tempfile::tempdir().unwrap();
    let ks = store(&[], d.path());
    let p = provider("anthropic");
    assert_eq!(ks.state(&p), (false, "none"));
    ks.set(&p, "https://api.anthropic.com:443", CANARY).unwrap();
    assert_eq!(ks.state(&p), (true, "keychain"));
    let (k, s) = ks.resolve(&p, "https://api.anthropic.com:443").unwrap();
    assert_eq!((k.expose_secret(), s), (CANARY, Source::Keychain));
    assert!(
        !format!("{k:?}").contains("canary"),
        "Debug must not print a key"
    );
    ks.remove(&p).unwrap();
    assert_eq!(ks.state(&p), (false, "none"));
}

#[test]
fn a_key_bound_to_another_origin_is_cleared() {
    let d = tempfile::tempdir().unwrap();
    let ks = store(&[], d.path());
    let p = provider("openai");
    ks.set(&p, "https://api.openai.com:443", CANARY).unwrap();
    assert!(ks.resolve(&p, "https://evil.example:443").is_none());
    // Gone for good, not just hidden: the right origin finds nothing now.
    assert!(ks.resolve(&p, "https://api.openai.com:443").is_none());
}

#[test]
fn ambient_provider_variables_are_never_read_but_a_named_key_env_is() {
    let d = tempfile::tempdir().unwrap();
    let ks = store(
        &[("ANTHROPIC_API_KEY", CANARY), ("OPENAI_API_KEY", CANARY)],
        d.path(),
    );
    assert!(
        ks.resolve(&provider("anthropic"), "https://api.anthropic.com:443")
            .is_none()
    );
    let mut o = provider("openai");
    o.key_env = Some("OPENAI_API_KEY".into());
    let (k, s) = ks.resolve(&o, "https://api.openai.com:443").unwrap();
    assert_eq!((k.expose_secret(), s), (CANARY, Source::Env));
    // Locked: the UI can't edit it.
    assert_eq!(
        ks.set(&o, "https://api.openai.com:443", "x"),
        Err(KeyError::Locked)
    );
}

#[test]
fn the_env_provider_needs_both_variables_and_is_locked() {
    let d = tempfile::tempdir().unwrap();
    assert!(
        store(&[("CARTOLINE_AI_KEY", "k")], d.path())
            .env_provider()
            .is_none()
    );
    let ks = store(
        &[
            ("CARTOLINE_AI_KEY", CANARY),
            ("CARTOLINE_AI_BASE_URL", "http://127.0.0.1:1234"),
        ],
        d.path(),
    );
    let p = ks.env_provider().unwrap();
    assert_eq!(ks.state(&p), (true, "env"));
    assert_eq!(ks.set(&p, "x", "y"), Err(KeyError::Locked));
    // The older name is accepted too.
    let old = store(
        &[
            ("CARTOLINE_AI_API_KEY", CANARY),
            ("CARTOLINE_AI_BASE_URL", "http://127.0.0.1:1"),
        ],
        d.path(),
    );
    assert!(old.env_provider().is_some());
}

#[test]
fn a_key_can_not_be_empty_or_span_lines() {
    let d = tempfile::tempdir().unwrap();
    let ks = store(&[], d.path());
    for bad in ["", "a\nb", "a\r"] {
        assert_eq!(ks.set(&provider("openai"), "o", bad), Err(KeyError::Empty));
    }
}

#[test]
fn an_installed_agent_takes_no_key_and_resolves_none() {
    let d = tempfile::tempdir().unwrap();
    // Even with the vendor variable set, nothing is read for it.
    let ks = store(&[("ANTHROPIC_API_KEY", "sk-ant-x")], d.path());
    let p = provider("claude-cli");
    assert_eq!(
        ks.set(&p, "https://api.anthropic.com:443", "k"),
        Err(KeyError::NoKey)
    );
    assert!(ks.resolve(&p, "https://api.anthropic.com:443").is_none());
}

#[cfg(unix)]
#[test]
fn the_fallback_file_is_0600_and_refused_when_wider() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let f = FileVault(d.path().join(FILE));
    f.set("ai:openai", "o\nk").unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&d.path().join(FILE)), 0o600);
    assert_eq!(f.get("ai:openai").unwrap().as_deref(), Some("o\nk"));
    std::fs::set_permissions(d.path().join(FILE), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(f.get("ai:openai"), Err(KeyError::TooWide(_))));
    // And the store treats a refused file as no key rather than reading it.
    let ks = KeyStore::new(
        Box::new(|_| None),
        None,
        Box::new(FileVault(d.path().join(FILE))),
    );
    assert!(ks.resolve(&provider("openai"), "o").is_none());
}

#[test]
fn a_file_only_store_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let ks = KeyStore::new(
        Box::new(|_| None),
        None,
        Box::new(FileVault(d.path().join(FILE))),
    );
    let p = provider("xai");
    ks.set(&p, "https://api.x.ai:443", CANARY).unwrap();
    assert_eq!(ks.state(&p), (true, "file"));
}

#[test]
fn the_redactor_masks_live_keys_and_provider_key_shapes() {
    let r = Redactor::default();
    r.add(&SecretString::from("plain-secret-value".to_owned()));
    let out = r.redact("bad key plain-secret-value, also sk-abcdef123456 and AIzaSyA1234567890123456789 and xai-abcdefgh12 and Bearer abc.def-123");
    for leak in [
        "plain-secret-value",
        "sk-abcdef",
        "AIzaSy",
        "xai-abcd",
        "abc.def",
    ] {
        assert!(!out.contains(leak), "{out}");
    }
    assert!(out.contains(MASK));
    assert_eq!(r.redact("nothing to hide"), "nothing to hide");
}

#[test]
fn a_401_that_echoes_the_key_reaches_the_caller_masked() {
    let d = tempfile::tempdir().unwrap();
    let ks = store(&[], d.path());
    ks.set(&provider("anthropic"), "o", CANARY).unwrap();
    ks.resolve(&provider("anthropic"), "o");
    let echo = format!("401 invalid x-api-key: {CANARY}");
    let client = RedactingClient {
        inner: Fake::failing(&echo),
        redactor: ks.redactor.clone(),
    };
    let req = super::super::client::ModelRequest {
        model: "m".into(),
        system: String::new(),
        messages: vec![Message {
            role: Role::User,
            content: "q".into(),
        }],
        tools: vec![],
        effort: None,
        max_output_tokens: 1,
        steps: vec![],
    };
    let got: Vec<_> = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(client.stream(req).collect());
    let text = format!("{got:?}");
    assert!(!text.contains(CANARY) && text.contains("401"), "{text}");
}

#[test]
fn a_key_split_across_stream_events_is_still_masked() {
    let r = Arc::new(Redactor::default());
    r.add(&SecretString::from(CANARY.to_owned()));
    let client = RedactingClient {
        inner: Fake::new(vec![vec![
            ModelEvent::Text("the key is sk-cartoline".into()),
            ModelEvent::Text("-canary-7f3a".into()),
            ModelEvent::Text("9c1e5b, ok".into()),
            ModelEvent::Done,
        ]]),
        redactor: r,
    };
    let req = super::super::client::ModelRequest {
        model: "m".into(),
        system: String::new(),
        messages: vec![],
        tools: vec![],
        effort: None,
        max_output_tokens: 1,
        steps: vec![],
    };
    let all: String = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(client.stream(req).collect::<Vec<_>>())
        .into_iter()
        .filter_map(|e| match e {
            Ok(ModelEvent::Text(t)) => Some(t),
            _ => None,
        })
        .collect();
    assert!(!all.contains("canary") && all.contains(", ok"), "{all}");
}

proptest! {
    /// Fuzz: a key placed in text and cut into chunks anywhere never survives, and the chunked
    /// result equals redacting the whole text at once.
    #[test]
    fn chunked_redaction_never_leaks_a_key(
        before in "[a-z ]{0,40}",
        after in "[a-z ,]{0,40}",
        cuts in proptest::collection::vec(1usize..8, 1..30),
        use_shape in any::<bool>(),
    ) {
        let key = if use_shape { "sk-ProptestKey123456" } else { "zz-live-key-value" };
        let r = Arc::new(Redactor::default());
        r.add(&SecretString::from(key.to_owned()));
        let text = format!("{before} {key} {after}");
        let mut c = r.stream();
        let (mut out, mut i, mut k) = (String::new(), 0, 0);
        while i < text.len() {
            let n = cuts[k % cuts.len()].min(text.len() - i);
            k += 1;
            out.push_str(&c.push(&text[i..i + n]));
            i += n;
        }
        out.push_str(&c.finish());
        prop_assert!(!out.contains(key), "{out}");
        prop_assert_eq!(out, r.redact(&text));
    }
}
