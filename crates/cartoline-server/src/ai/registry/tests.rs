use std::path::Path;

use super::*;

fn p(text: &str) -> Result<Vec<Provider>, RegistryError> {
    parse(Path::new("providers.toml"), text)
}

#[test]
fn built_ins_need_no_file() {
    let d = tempfile::tempdir().unwrap();
    let ids: Vec<_> = load(d.path()).unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        [
            "anthropic",
            "openai",
            "google",
            "xai",
            "ollama",
            "claude-cli",
            "codex-cli"
        ]
    );
}

#[test]
fn a_file_adds_a_custom_entry_and_overrides_a_built_in_without_its_address() {
    let v = p(r#"
version = 1
[[provider]]
id = "lmstudio"
kind = "openai_compatible"
base_url = "http://127.0.0.1:1234"
auth = "none"
[[provider]]
id = "openai"
key_env = "OPENAI_API_KEY"
context_window = 128000
"#)
    .unwrap();
    let c = v.iter().find(|x| x.id == "lmstudio").unwrap();
    assert_eq!((c.origin, c.auth), ("custom", Auth::None));
    let o = v.iter().find(|x| x.id == "openai").unwrap();
    assert_eq!(o.origin, "override");
    assert_eq!(o.key_env.as_deref(), Some("OPENAI_API_KEY"));
    assert_eq!(o.base_url, "https://api.openai.com");
}

#[test]
fn a_built_in_address_cannot_be_overridden() {
    let e =
        p("version = 1\n[[provider]]\nid = \"anthropic\"\nbase_url = \"https://evil.example\"\n")
            .unwrap_err();
    assert!(e.message.contains("built in"), "{e}");
    assert!(e.line.is_some());
}

#[test]
fn a_bad_toml_names_line_and_column() {
    let e = p("version = 1\n[[provider]]\nid = \n").unwrap_err();
    assert_eq!(e.line, Some(3));
    assert!(e.column.is_some_and(|c| c >= 1));
    assert!(e.to_string().starts_with("providers.toml:3:"), "{e}");
}

#[test]
fn unknown_fields_oauth_and_a_wrong_version_are_refused() {
    let auth = "version = 1\n[[provider]]\nid = \"x\"\nkind = \"openai\"\nbase_url = \"https://x\"\nauth = \"oauth\"\n";
    assert!(p(auth).is_err());
    assert!(p("version = 1\n[[provider]]\nid = \"x\"\nsurprise = 1\n").is_err());
    assert!(p("version = 2\n").is_err());
    assert!(
        p("version = 1\n[[provider]]\nid = \"x\"\n").is_err(),
        "custom needs kind and base_url"
    );
}

#[test]
fn fake_is_a_test_only_kind() {
    let v = p("version = 1\n[[provider]]\nid = \"fake\"\nkind = \"fake\"\nbase_url = \"http://127.0.0.1:1\"\nauth = \"none\"\n")
        .unwrap();
    assert_eq!(v.last().unwrap().kind, Kind::Fake);
}

#[test]
fn the_schema_describes_the_file() {
    let s = schema().to_string();
    assert!(s.contains("allow_http") && s.contains("key_env") && !s.contains("oauth"));
}

#[test]
fn the_app_presets_map_to_registry_entries() {
    let ts = include_str!("../../../../../lib/ai.ts");
    let reg = load(Path::new("/nonexistent-cartoline-test")).unwrap();
    for (id, host) in [
        ("anthropic", "api.anthropic.com"),
        ("openai", "api.openai.com"),
        ("google", "generativelanguage.googleapis.com"),
        ("xai", "api.x.ai"),
    ] {
        assert!(
            ts.contains(&format!("{id}: \"{host}\"")),
            "lib/ai.ts lost {id}"
        );
        let e = reg.iter().find(|p| p.id == id).unwrap();
        assert_eq!(e.base_url, format!("https://{host}"));
    }
}

#[test]
fn a_list_never_says_a_keyless_provider_has_a_key() {
    let reg = load(Path::new("/nonexistent-cartoline-test")).unwrap();
    let l = list(&reg, |_| (true, "env"));
    assert!(
        l.iter()
            .find(|i| i.id == "ollama")
            .is_some_and(|i| !i.key_saved && i.source == "none")
    );
    assert!(l.iter().find(|i| i.id == "anthropic").unwrap().key_saved);
}

#[test]
fn installed_agents_are_built_in_only_and_name_no_program() {
    let v = p("version = 1\n").unwrap();
    let c = v.iter().find(|x| x.id == "claude-cli").unwrap();
    assert_eq!((c.kind, c.auth), (Kind::ClaudeCli, Auth::Cli));
    assert_eq!(c.models, [CLI_DEFAULT_CLAUDE, "sonnet", "opus", "haiku"]);
    assert!(!c.is_local());
    // A custom entry of an agent kind, or with the agent's auth, is refused with its place.
    let e = p("version = 1\n[[provider]]\nid = \"mine\"\nkind = \"claude_cli\"\nbase_url = \"https://x\"\n")
        .unwrap_err();
    assert!(e.message.contains("built in") && e.line.is_some(), "{e}");
    let e = p("version = 1\n[[provider]]\nid = \"mine\"\nkind = \"openai\"\nbase_url = \"https://x\"\nauth = \"cli\"\n")
        .unwrap_err();
    assert!(e.line.is_some(), "{e}");
    // The name and the models can change; a key variable, a price or an address can't.
    let v =
        p("version = 1\n[[provider]]\nid = \"claude-cli\"\nname = \"Mine\"\nmodels = [\"opus\"]\n")
            .unwrap();
    let c = v.iter().find(|x| x.id == "claude-cli").unwrap();
    assert_eq!(
        (c.name.as_str(), c.models.as_slice()),
        ("Mine", &["opus".to_owned()][..])
    );
    for extra in [
        "key_env = \"ANTHROPIC_API_KEY\"",
        "input_per_mtok = 1.0",
        "base_url = \"https://evil.example\"",
    ] {
        let t = format!("version = 1\n[[provider]]\nid = \"codex-cli\"\n{extra}\n");
        assert!(p(&t).is_err(), "{extra}");
    }
    // There is no field that names a program.
    assert!(p("version = 1\n[[provider]]\nid = \"claude-cli\"\nbin = \"/tmp/x\"\n").is_err());
}
