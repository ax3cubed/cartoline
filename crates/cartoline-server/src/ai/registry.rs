//! AI-07: the provider registry. Built-ins are compiled in and need no file; `providers.toml`
//! (`version = 1`, next to `registry.toml`, C4) adds custom entries and overrides a built-in's
//! non-address fields. A built-in's base URL is a constant the file cannot change, so a key saved
//! for `anthropic` can only ever go to `api.anthropic.com`.
//!
//! Auth kinds are `api_key`, `none` and `cli`. There is no OAuth kind and no code path that opens a
//! login page (G1). `cli` is an installed agent (`claude`, `codex`) that the user signed in to in a
//! terminal; Cartoline runs it as a text-only model (`ai::cli`) and never reads its credentials.
//! Those two are built in only: a file can rename them or list their models, nothing else, so no
//! setting anywhere names a program to run.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The file's name inside the data folder.
pub const FILE: &str = "providers.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Anthropic,
    Openai,
    Google,
    Ollama,
    /// Any server that speaks the OpenAI chat API (LM Studio, vLLM, xAI, a team endpoint).
    OpenaiCompatible,
    /// The user's installed `claude` command, run as a text-only model. Built in only.
    ClaudeCli,
    /// The user's installed `codex` command, run as a text-only model. Built in only.
    CodexCli,
    /// Scripted answers for tests. Accepted only in test builds.
    #[cfg(test)]
    Fake,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    ApiKey,
    None,
    /// The installed agent's own sign-in. Built in only; no key is stored or sent by Cartoline.
    Cli,
}

/// One `[[provider]]` table of the file.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    /// Up to 40 lowercase letters, digits and `-`. A built-in's id (anthropic, openai, google, xai,
    /// ollama, claude-cli, codex-cli) changes that provider; any other adds one. The installed
    /// agents claude-cli and codex-cli take only `name` and `models`.
    pub id: String,
    /// The API it speaks. Custom entries only, and required for them; `claude_cli` and `codex_cli`
    /// are built in only.
    pub kind: Option<Kind>,
    /// The name shown in the app [default: the id].
    pub name: Option<String>,
    /// Custom entries only, and required for them; a built-in's address is fixed.
    pub base_url: Option<String>,
    /// Custom entries only [default: api_key]; `cli` is built in only.
    pub auth: Option<Auth>,
    /// The environment variable that holds this provider's key. Ambient variables are never read
    /// unless named here.
    pub key_env: Option<String>,
    /// `http://` to a non-loopback host is refused unless this is set (AI-09). Custom entries only.
    #[serde(default)]
    pub allow_http: bool,
    /// The model's context window, in tokens.
    pub context_window: Option<u32>,
    /// US dollars per million input tokens (AI-14). Prices are shown only when `input_per_mtok` and
    /// `output_per_mtok` are both set; they are never fetched.
    pub input_per_mtok: Option<f64>,
    /// US dollars per million output tokens.
    pub output_per_mtok: Option<f64>,
    /// US dollars per million cached input tokens.
    pub cached_per_mtok: Option<f64>,
    /// Model ids to offer; on a built-in, replaces its list.
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    title = "providers.toml",
    description = "AI providers, in the data folder beside registry.toml. The built-in providers need no file; this one adds custom entries and changes a built-in's fields other than its address. Keys are never stored here: they go to the OS keychain, or come from the variable key_env names."
)]
pub struct File {
    /// The file format: 1.
    pub version: u32,
    /// One `[[provider]]` table per provider.
    #[serde(default, rename = "provider")]
    pub providers: Vec<FileEntry>,
}

/// A provider as the loop and the lists see it.
#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub base_url: String,
    pub auth: Auth,
    pub key_env: Option<String>,
    pub allow_http: bool,
    pub context_window: Option<u32>,
    pub input_per_mtok: Option<f64>,
    pub output_per_mtok: Option<f64>,
    pub cached_per_mtok: Option<f64>,
    pub models: Vec<String>,
    /// `builtin`, `override` (a built-in with file fields) or `custom`.
    pub origin: &'static str,
}

impl Provider {
    /// No key and no remote: shown as "local" instead of money.
    pub fn is_local(&self) -> bool {
        self.auth == Auth::None
    }

    /// An installed agent (`claude`, `codex`) rather than an HTTP API.
    pub fn is_cli(&self) -> bool {
        self.auth == Auth::Cli
    }

    pub fn prices(&self) -> Option<crate::ask::budget::Prices> {
        crate::ask::budget::Prices::new(
            self.input_per_mtok,
            self.output_per_mtok,
            self.cached_per_mtok,
        )
    }
}

struct Builtin {
    id: &'static str,
    name: &'static str,
    kind: Kind,
    url: &'static str,
    auth: Auth,
}

const fn b(
    id: &'static str,
    name: &'static str,
    kind: Kind,
    url: &'static str,
    auth: Auth,
) -> Builtin {
    Builtin {
        id,
        name,
        kind,
        url,
        auth,
    }
}

const BUILTINS: [Builtin; 7] = [
    b(
        "anthropic",
        "Claude",
        Kind::Anthropic,
        "https://api.anthropic.com",
        Auth::ApiKey,
    ),
    b(
        "openai",
        "OpenAI",
        Kind::Openai,
        "https://api.openai.com",
        Auth::ApiKey,
    ),
    b(
        "google",
        "Gemini",
        Kind::Google,
        "https://generativelanguage.googleapis.com",
        Auth::ApiKey,
    ),
    b(
        "xai",
        "Grok",
        Kind::OpenaiCompatible,
        "https://api.x.ai",
        Auth::ApiKey,
    ),
    b(
        "ollama",
        "Ollama",
        Kind::Ollama,
        "http://127.0.0.1:11434",
        Auth::None,
    ),
    // The base URL of an installed agent is never dialled by Cartoline. It names where the agent
    // itself connects, so `local_only` refuses it and the host notice names the real destination.
    b(
        "claude-cli",
        "Installed agent: claude",
        Kind::ClaudeCli,
        "https://api.anthropic.com",
        Auth::Cli,
    ),
    b(
        "codex-cli",
        "Installed agent: codex",
        Kind::CodexCli,
        "https://chatgpt.com",
        Auth::Cli,
    ),
];

/// The model id that sends no `--model`, so the agent uses its own default.
pub const CLI_DEFAULT_CLAUDE: &str = "claude-default";
pub const CLI_DEFAULT_CODEX: &str = "codex-default";

fn builtin_models(kind: Kind) -> Vec<String> {
    let v: &[&str] = match kind {
        Kind::ClaudeCli => &[CLI_DEFAULT_CLAUDE, "sonnet", "opus", "haiku"],
        Kind::CodexCli => &[CLI_DEFAULT_CODEX],
        _ => &[],
    };
    v.iter().map(|m| (*m).to_owned()).collect()
}

/// A file that could not be used: where, and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}{}", self.at(), .message)]
pub struct RegistryError {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub message: String,
}

impl RegistryError {
    fn at(&self) -> String {
        match (self.line, self.column) {
            (Some(l), Some(c)) => format!("{}:{l}:{c}: ", self.path.display()),
            _ => format!("{}: ", self.path.display()),
        }
    }
}

pub fn file_path(data: &Path) -> PathBuf {
    data.join(FILE)
}

/// The JSON Schema of `providers.toml` (B3).
pub fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(File)).unwrap_or_default()
}

fn builtins() -> Vec<Provider> {
    BUILTINS
        .iter()
        .map(|b| Provider {
            id: b.id.into(),
            name: b.name.into(),
            kind: b.kind,
            base_url: b.url.into(),
            auth: b.auth,
            key_env: None,
            allow_http: false,
            context_window: None,
            input_per_mtok: None,
            output_per_mtok: None,
            cached_per_mtok: None,
            models: builtin_models(b.kind),
            origin: "builtin",
        })
        .collect()
}

fn line_col(text: &str, at: usize) -> (usize, usize) {
    let head = &text[..at.min(text.len())];
    let line = head.matches('\n').count() + 1;
    let col = head.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Parses the file's text. `path` only labels errors.
pub fn parse(path: &Path, text: &str) -> Result<Vec<Provider>, RegistryError> {
    let bad = |at: Option<usize>, message: String| {
        let (line, column) = at.map_or((None, None), |a| {
            let (l, c) = line_col(text, a);
            (Some(l), Some(c))
        });
        RegistryError {
            path: path.to_owned(),
            line,
            column,
            message,
        }
    };
    let file: File =
        toml::from_str(text).map_err(|e| bad(e.span().map(|s| s.start), e.message().to_owned()))?;
    if file.version != 1 {
        let at = text.find("version");
        return Err(bad(
            at,
            format!("`version` is {}, this build reads version 1", file.version),
        ));
    }
    let mut out = builtins();
    for e in file.providers {
        // Where the entry starts in the text, for errors about it.
        let at = text.find(&format!("\"{}\"", e.id));
        if !valid_id(&e.id) {
            return Err(bad(
                at,
                format!(
                    "provider id `{}` must be lowercase letters, digits and `-`",
                    e.id
                ),
            ));
        }
        if let Some(v) = &e.key_env
            && !v
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(bad(
                at,
                format!(
                    "`key_env` of `{}` must be an environment variable name",
                    e.id
                ),
            ));
        }
        if let Some(p) = out.iter_mut().find(|p| p.id == e.id) {
            if p.origin == "custom" {
                return Err(bad(at, format!("provider `{}` is defined twice", e.id)));
            }
            if p.auth == Auth::Cli
                && (e.key_env.is_some()
                    || e.context_window.is_some()
                    || e.input_per_mtok.is_some()
                    || e.output_per_mtok.is_some()
                    || e.cached_per_mtok.is_some())
            {
                return Err(bad(
                    at,
                    format!(
                        "`{}` is an installed agent: only its `name` and `models` can be changed",
                        e.id
                    ),
                ));
            }
            if e.base_url.is_some() || e.kind.is_some() || e.auth.is_some() || e.allow_http {
                return Err(bad(
                    at,
                    format!(
                        "`{}` is built in: its kind, auth and base_url are fixed, so a key saved for it can only reach its own host",
                        e.id
                    ),
                ));
            }
            p.origin = "override";
            p.key_env = e.key_env.or(p.key_env.take());
            p.context_window = e.context_window.or(p.context_window);
            p.input_per_mtok = e.input_per_mtok.or(p.input_per_mtok);
            p.output_per_mtok = e.output_per_mtok.or(p.output_per_mtok);
            p.cached_per_mtok = e.cached_per_mtok.or(p.cached_per_mtok);
            if !e.models.is_empty() {
                p.models = e.models;
            }
            if let Some(n) = e.name {
                p.name = n;
            }
            continue;
        }
        if matches!(e.kind, Some(Kind::ClaudeCli | Kind::CodexCli)) || e.auth == Some(Auth::Cli) {
            return Err(bad(
                at,
                format!(
                    "`{}`: installed agents are built in (claude-cli, codex-cli) and can't be added",
                    e.id
                ),
            ));
        }
        let (Some(kind), Some(base_url)) = (e.kind, e.base_url) else {
            return Err(bad(
                at,
                format!("custom provider `{}` needs `kind` and `base_url`", e.id),
            ));
        };
        out.push(Provider {
            name: e.name.unwrap_or_else(|| e.id.clone()),
            id: e.id,
            kind,
            base_url,
            auth: e.auth.unwrap_or(Auth::ApiKey),
            key_env: e.key_env,
            allow_http: e.allow_http,
            context_window: e.context_window,
            input_per_mtok: e.input_per_mtok,
            output_per_mtok: e.output_per_mtok,
            cached_per_mtok: e.cached_per_mtok,
            models: e.models,
            origin: "custom",
        });
    }
    Ok(out)
}

/// The built-ins plus the data folder's `providers.toml`; a missing file is just the built-ins.
pub fn load(data: &Path) -> Result<Vec<Provider>, RegistryError> {
    let path = file_path(data);
    match std::fs::read_to_string(&path) {
        Ok(t) => parse(&path, &t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(builtins()),
        Err(e) => Err(RegistryError {
            path,
            line: None,
            column: None,
            message: e.to_string(),
        }),
    }
}

/// One row of `cartoline ai providers` and `GET /api/v1/ai/providers`. Never holds a key, not
/// even its last four characters: only whether one is saved and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub base_url: String,
    pub auth: Auth,
    pub origin: &'static str,
    pub key_saved: bool,
    /// `env`, `keychain`, `file`, `none` or `cli` (the installed agent's own sign-in).
    pub source: &'static str,
    pub context_window: Option<u32>,
    pub models: Vec<String>,
    /// An installed agent's state; set by the caller that detected it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli: Option<cartoline_api::types::CliStatus>,
}

/// The providers with their key state; `key_state` says `(saved, source)` for one.
pub fn list(
    providers: &[Provider],
    key_state: impl Fn(&Provider) -> (bool, &'static str),
) -> Vec<Info> {
    providers
        .iter()
        .map(|p| {
            let (key_saved, source) = match p.auth {
                Auth::None => (false, "none"),
                Auth::Cli => (false, "cli"),
                Auth::ApiKey => key_state(p),
            };
            Info {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: p.kind,
                base_url: p.base_url.clone(),
                auth: p.auth,
                origin: p.origin,
                key_saved,
                source,
                context_window: p.context_window,
                models: p.models.clone(),
                cli: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
