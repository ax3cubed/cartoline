//! AI-07 and AI-08 through the binary: `cartoline ai providers`, the provider file's errors and
//! the absence of any login flow. Every run has its own CARTOLINE_HOME and HOME.

use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_cartoline");

fn run(data: &std::path::Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .env("CARTOLINE_HOME", data)
        .env("HOME", data)
        .env("CARTOLINE_KEYSTORE", "file")
        // No installed agent is found, so no real claude or codex is ever started here.
        .env("PATH", "")
        .env_remove("CARTOLINE_AI_KEY")
        .env_remove("CARTOLINE_AI_BASE_URL")
        .output()
        .unwrap()
}

#[test]
fn providers_lists_built_ins_and_custom_entries_with_key_state() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("providers.toml"),
        "version = 1\n[[provider]]\nid = \"lmstudio\"\nkind = \"openai_compatible\"\n\
         base_url = \"http://127.0.0.1:1234\"\nauth = \"none\"\n",
    )
    .unwrap();
    let o = run(d.path(), &["ai", "providers", "--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows = v["providers"].as_array().unwrap();
    let ids: Vec<_> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "anthropic",
            "openai",
            "google",
            "xai",
            "ollama",
            "claude-cli",
            "codex-cli",
            "lmstudio"
        ]
    );
    assert!(
        rows.iter()
            .all(|r| r["key_saved"].is_boolean() && r["source"].is_string())
    );
    assert_eq!(rows[7]["origin"], "custom");
    // An installed agent has no key, and its row says what detection found.
    assert_eq!(rows[5]["source"], "cli");
    assert_eq!(rows[5]["cli"]["state"], "not_installed");
}

#[test]
fn a_bad_providers_file_names_its_line_and_column() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("providers.toml"),
        "version = 1\n[[provider]]\nid = \n",
    )
    .unwrap();
    let o = run(d.path(), &["ai", "providers"]);
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("providers.toml:3:"), "{err}");
}

/// G1: no OAuth kind, no login page. The built binary carries neither word.
#[test]
fn the_binary_has_no_oauth_or_claude_ai_login_flow() {
    let bytes = std::fs::read(BIN).unwrap();
    // The binary's string table runs identifiers together ("Info" then "auth"), so a hit counts
    // only at the start of a word, as "OAuth" or "oauth_token" would be.
    let has = |needle: &[u8]| {
        bytes
            .windows(needle.len() + 1)
            .any(|w| !w[0].is_ascii_alphabetic() && w[1..].eq_ignore_ascii_case(needle))
    };
    assert!(!has(b"claude.ai"), "the binary names claude.ai");
    assert!(!has(b"oauth"), "the binary names oauth");
}

#[test]
fn a_key_set_from_stdin_is_listed_as_saved_and_never_printed() {
    use std::io::Write;
    use std::process::Stdio;
    const KEY: &str = "sk-cartoline-cli-canary-91c0";
    let d = tempfile::tempdir().unwrap();
    let mut c = Command::new(BIN)
        .args(["ai", "key", "set", "openai"])
        .env("CARTOLINE_HOME", d.path())
        .env("HOME", d.path())
        .env("CARTOLINE_KEYSTORE", "file")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(format!("{KEY}\n").as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let list = run(d.path(), &["ai", "providers", "--json"]);
    let text = String::from_utf8_lossy(&list.stdout).into_owned();
    assert!(!text.contains(KEY) && !String::from_utf8_lossy(&o.stdout).contains(KEY));
    let v: Value = serde_json::from_str(&text).unwrap();
    let openai = &v["providers"][1];
    assert_eq!(
        (openai["key_saved"].as_bool(), openai["source"].as_str()),
        (Some(true), Some("file"))
    );
    let t = run(d.path(), &["ai", "test", "openai", "--json"]);
    assert!(t.status.success());
    assert_eq!(
        run(d.path(), &["ai", "key", "rm", "openai"]).status.code(),
        Some(0)
    );
    let again: Value =
        serde_json::from_slice(&run(d.path(), &["ai", "providers", "--json"]).stdout).unwrap();
    assert_eq!(again["providers"][1]["key_saved"], false);
    // A key is never an argument: there is no flag for it.
    assert_ne!(
        run(d.path(), &["ai", "key", "set", "openai", KEY])
            .status
            .code(),
        Some(0)
    );
}
