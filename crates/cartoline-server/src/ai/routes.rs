//! AI-08's routes: `GET /api/v1/ai/providers` (a key is never in it, only `key_saved` and
//! `key_source`), and the write-only `PUT` and `DELETE …/providers/{id}/key`. Writes sit behind
//! the session token like every other write (A3), so a web page can't save or clear a key.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use cartoline_api::types::{
    ApiError, Envelope, ErrorCode, KeySource, KeyWrite, MigrateKeys, Migrated, Privacy,
    PrivacyStatus, Provider as Api, ProviderKind, Selection,
};
use cartoline_core::paths;

use super::cli::proc::EnvPolicy;
use super::cli::{Flavor, detect};
use super::keys::{KeyError, KeyStore, Source};
use super::policy;
use super::registry::{self, Kind, Provider};
use crate::routes::{App, body, error, json};

fn kind(k: Kind) -> ProviderKind {
    match k {
        Kind::Anthropic => ProviderKind::Anthropic,
        Kind::Openai => ProviderKind::Openai,
        Kind::Google => ProviderKind::Gemini,
        Kind::Ollama => ProviderKind::Ollama,
        Kind::OpenaiCompatible => ProviderKind::OpenaiCompatible,
        Kind::ClaudeCli => ProviderKind::ClaudeCli,
        Kind::CodexCli => ProviderKind::CodexCli,
        #[cfg(test)]
        Kind::Fake => ProviderKind::OpenaiCompatible,
    }
}

/// The registry plus the environment's locked provider, if both variables are set.
fn all(app: &App) -> Result<Vec<Provider>, registry::RegistryError> {
    providers(&app.data_dir, &app.keys)
}

pub(crate) fn providers(
    data: &std::path::Path,
    keys: &KeyStore,
) -> Result<Vec<Provider>, registry::RegistryError> {
    let mut v = registry::load(data)?;
    v.extend(keys.env_provider());
    Ok(v)
}

pub(crate) fn origin(p: &Provider) -> String {
    policy::parse(&p.base_url)
        .map(|u| u.origin())
        .unwrap_or_default()
}

/// The provider's base URL is on this machine: a loopback address or `localhost`.
pub(crate) fn is_local(p: &Provider) -> bool {
    policy::parse(&p.base_url).is_ok_and(|u| match u.host {
        policy::Host::Ip(ip) => ip.is_loopback(),
        policy::Host::Name(n) => n == "localhost",
    })
}

/// The environment an installed agent would get: every `key_env` of the registry is left out.
pub(crate) fn cli_env(ps: &[Provider]) -> EnvPolicy {
    let deny: Vec<String> = ps.iter().filter_map(|p| p.key_env.clone()).collect();
    EnvPolicy::process(&deny)
}

/// An installed agent's state, from the detection cache.
pub(crate) fn cli_state(p: &Provider, env: &EnvPolicy) -> Option<detect::Detected> {
    Flavor::of(p.kind).map(|f| detect::detect(f, env))
}

fn api(keys: &KeyStore, p: &Provider, cli: Option<&detect::Detected>) -> Api {
    if p.is_cli() {
        return Api {
            id: p.id.clone(),
            name: p.name.clone(),
            kind: kind(p.kind),
            base_url: Some(p.base_url.clone()),
            key_saved: false,
            locked: false,
            key_source: KeySource::Cli,
            models: p.models.clone(),
            local: false,
            cli: cli.map(|d| d.status.clone()),
        };
    }
    let origin = origin(p);
    let src = keys.resolve(p, &origin).map(|(_, s)| s);
    let local = is_local(p);
    Api {
        id: p.id.clone(),
        name: p.name.clone(),
        kind: kind(p.kind),
        base_url: Some(p.base_url.clone()),
        key_saved: src.is_some(),
        locked: src == Some(Source::Env),
        key_source: match src {
            Some(Source::Env) => KeySource::Env,
            Some(Source::Keychain) => KeySource::Keychain,
            Some(Source::File) => KeySource::File,
            None => KeySource::None,
        },
        models: p.models.clone(),
        local,
        cli: None,
    }
}

fn bad_file(e: &registry::RegistryError) -> Response {
    error(&ApiError::new(
        ErrorCode::Unprocessable,
        "providers.toml can't be used",
        &e.to_string(),
        "fix the line it names, or delete the file to use the built-in providers",
    ))
}

fn no_provider() -> Response {
    error(&ApiError::new(
        ErrorCode::NotFound,
        "no such provider",
        "no built-in or providers.toml entry has that id",
        "pick one from GET /api/v1/ai/providers",
    ))
}

fn key_failed(e: &KeyError) -> Response {
    // The messages are fixed strings or platform errors; none can hold a key.
    let code = if *e == KeyError::Locked {
        ErrorCode::Conflict
    } else {
        ErrorCode::Unprocessable
    };
    error(&ApiError::new(
        code,
        "the key wasn't saved",
        &e.to_string(),
        "for a locked key, unset CARTOLINE_AI_KEY; otherwise run cartoline doctor",
    ))
}

pub async fn get_providers(State(app): State<Arc<App>>) -> Response {
    let a = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        all(&a).map(|ps| {
            // Both agents are looked at together, from the cache; a cold cache probes them in
            // parallel, a stale one answers at once and refreshes in the background.
            let (claude, codex) = detect::detect_both(&cli_env(&ps));
            ps.iter()
                .map(|p| {
                    let d = match p.kind {
                        Kind::ClaudeCli => Some(&claude),
                        Kind::CodexCli => Some(&codex),
                        _ => None,
                    };
                    api(&a.keys, p, d)
                })
                .collect::<Vec<_>>()
        })
    })
    .await;
    match done {
        Ok(Ok(rows)) => json(StatusCode::OK, &Envelope::new(0, rows)),
        Ok(Err(e)) => bad_file(&e),
        Err(_) => key_failed(&KeyError::Unavailable("the key store stopped".into())),
    }
}

pub async fn put_key(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let w: KeyWrite = match body(&bytes) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let a = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let ps = all(&a).map_err(|e| bad_file(&e))?;
        let p = ps.iter().find(|p| p.id == id).ok_or_else(no_provider)?;
        a.keys
            .set(p, &origin(p), &w.key)
            .map_err(|e| key_failed(&e))
    })
    .await;
    match done {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(r)) => r,
        Err(_) => key_failed(&KeyError::Unavailable("the key store stopped".into())),
    }
}

pub async fn delete_key(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    if !bytes.is_empty() {
        return error(&ApiError::new(
            ErrorCode::BadRequest,
            "this request takes no body",
            "DELETE …/key deletes the saved key and accepts no fields",
            "send it with an empty body",
        ));
    }
    let a = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let ps = all(&a).map_err(|e| bad_file(&e))?;
        let p = ps.iter().find(|p| p.id == id).ok_or_else(no_provider)?;
        a.keys.remove(p).map_err(|e| key_failed(&e))
    })
    .await;
    match done {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(r)) => r,
        Err(_) => key_failed(&KeyError::Unavailable("the key store stopped".into())),
    }
}

const SELECTION: &str = "ai-selection.json";
const TIERS: u8 = 5;
const PICKER_MAX: usize = 6;

fn default_selection() -> Selection {
    Selection {
        provider: "anthropic".into(),
        model: "claude-sonnet-5-5".into(),
        tier: 1,
        ultra: false,
        models: Vec::new(),
    }
}

/// `GET /api/v1/ai/selection`: the saved choice, or the default.
pub async fn get_selection(State(app): State<Arc<App>>) -> Response {
    let saved = std::fs::read(app.data_dir.join(SELECTION))
        .ok()
        .and_then(|b| serde_json::from_slice::<Selection>(&b).ok());
    json(
        StatusCode::OK,
        &Envelope::new(0, saved.unwrap_or_else(default_selection)),
    )
}

/// `PUT /api/v1/ai/selection`: replaces it. It names a provider and models, never a URL or a key.
pub async fn put_selection(State(app): State<Arc<App>>, bytes: Bytes) -> Response {
    let sel: Selection = match body(&bytes) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let short = |s: &String| !s.is_empty() && s.len() <= 200 && !s.chars().any(char::is_control);
    if sel.tier >= TIERS
        || sel.models.len() > PICKER_MAX
        || !short(&sel.provider)
        || !short(&sel.model)
        || !sel.models.iter().all(short)
    {
        return error(&ApiError::new(
            ErrorCode::Unprocessable,
            "this choice can't be saved",
            "tier is 0 to 4, the picker holds at most 6 models, and ids are 1 to 200 characters",
            "reset the setting that changed and try again",
        ));
    }
    let bytes = serde_json::to_vec_pretty(&sel).expect("plain data");
    let wrote = paths::create_private_dir(&app.data_dir)
        .and_then(|()| paths::write_private(&app.data_dir.join(SELECTION), &bytes));
    if let Err(e) = wrote {
        tracing::error!(error = %e, "can't write ai-selection.json");
        return error(&ApiError::new(
            ErrorCode::Internal,
            "can't save the choice",
            "the data folder isn't writable",
            "check the data folder's permissions and free space",
        ));
    }
    json(StatusCode::OK, &Envelope::new(0, sel))
}

/// `POST /api/v1/ai/migrate`: keys from the browser's old `localStorage` go to the key store, and
/// the answer names the providers it saved and the ones it left (unknown id, a locked key, a bad
/// value). A key is never in the answer or an error. The app deletes its copies for the saved ones.
pub async fn migrate(State(app): State<Arc<App>>, bytes: Bytes) -> Response {
    let m: MigrateKeys = match body(&bytes) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if m.keys.len() > 32 {
        return error(&ApiError::new(
            ErrorCode::Unprocessable,
            "too many keys",
            "a migration carries at most 32 keys",
            "send the keys in smaller groups",
        ));
    }
    let a = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let ps = all(&a).map_err(|e| bad_file(&e))?;
        let mut out = Migrated {
            saved: Vec::new(),
            skipped: Vec::new(),
        };
        for k in &m.keys {
            let ok = ps
                .iter()
                .find(|p| p.id == k.provider)
                .is_some_and(|p| a.keys.set(p, &origin(p), &k.key).is_ok());
            if ok { &mut out.saved } else { &mut out.skipped }.push(k.provider.clone());
        }
        Ok::<_, Response>(out)
    })
    .await;
    match done {
        Ok(Ok(out)) => json(StatusCode::OK, &Envelope::new(0, out)),
        Ok(Err(r)) => r,
        Err(_) => key_failed(&KeyError::Unavailable("the key store stopped".into())),
    }
}

const PRIVACY: &str = "ai-privacy.json";

/// AI-20's settings, next to the selection: `local_only` (default off), `summaries`, and the hosts
/// whose one-time notice the user has seen.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct PrivacyFile {
    local_only: bool,
    summaries: bool,
    acknowledged: Vec<String>,
}

fn read_privacy(dir: &std::path::Path) -> PrivacyFile {
    std::fs::read(dir.join(PRIVACY))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// AI-21: whether the summaries setting is on (off by default).
pub fn summaries_enabled(dir: &std::path::Path) -> bool {
    read_privacy(dir).summaries
}

/// What the outbound policy runs with.
pub fn outbound_policy(dir: &std::path::Path, own_port: Option<u16>) -> policy::OutboundPolicy {
    let f = read_privacy(dir);
    policy::OutboundPolicy {
        own_port,
        local_only: f.local_only,
        acknowledged: Some(f.acknowledged),
    }
}

/// The saved choice, or the default.
pub(crate) fn read_selection(dir: &std::path::Path) -> Selection {
    std::fs::read(dir.join(SELECTION))
        .ok()
        .and_then(|b| serde_json::from_slice::<Selection>(&b).ok())
        .unwrap_or_else(default_selection)
}

fn selected(app: &App) -> Option<(Provider, bool)> {
    let sel = read_selection(&app.data_dir);
    let ps = all(app).ok()?;
    let p = ps.iter().find(|p| p.id == sel.provider)?.clone();
    // An installed agent is usable when it is ready; it sends text to its own service.
    let key = if p.is_cli() {
        cli_state(&p, &cli_env(&ps)).is_some_and(|d| d.ready())
    } else {
        app.keys.resolve(&p, &origin(&p)).is_some()
    };
    Some((p, key))
}

fn status(app: &App, f: &PrivacyFile) -> PrivacyStatus {
    // Text leaves only when the chosen provider is remote and usable (it has a key).
    let remote = selected(app).filter(|(p, key)| *key && !is_local(p));
    let host = remote.and_then(|(p, _)| policy::parse(&p.base_url).ok().map(|u| u.origin()));
    PrivacyStatus {
        local_only: f.local_only,
        summaries: f.summaries,
        index_loopback_only: true,
        ask_leaves_machine: host.is_some() && !f.local_only,
        needs_notice: host.as_ref().is_some_and(|h| !f.acknowledged.contains(h)),
        host,
    }
}

/// `GET /api/v1/ai/privacy`.
pub async fn get_privacy(State(app): State<Arc<App>>) -> Response {
    let a = app.clone();
    let st = tokio::task::spawn_blocking(move || status(&a, &read_privacy(&a.data_dir))).await;
    match st {
        Ok(st) => json(StatusCode::OK, &Envelope::new(0, st)),
        Err(_) => key_failed(&KeyError::Unavailable("the key store stopped".into())),
    }
}

/// `PUT /api/v1/ai/privacy`: the settings, and optionally a host whose notice was seen.
pub async fn put_privacy(State(app): State<Arc<App>>, bytes: Bytes) -> Response {
    let w: Privacy = match body(&bytes) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let a = app.clone();
    let done = tokio::task::spawn_blocking(move || {
        let mut f = read_privacy(&a.data_dir);
        f.local_only = w.local_only;
        f.summaries = w.summaries;
        if let Some(h) = w.acknowledge.filter(|h| !f.acknowledged.contains(h)) {
            if h.is_empty() || h.len() > 300 || h.chars().any(char::is_control) {
                return Err(error(&ApiError::new(
                    ErrorCode::Unprocessable,
                    "this host can't be saved",
                    "a host is 1 to 300 characters",
                    "acknowledge the host the notice named",
                )));
            }
            f.acknowledged.push(h);
        }
        let bytes = serde_json::to_vec_pretty(&f).expect("plain data");
        paths::create_private_dir(&a.data_dir)
            .and_then(|()| paths::write_private(&a.data_dir.join(PRIVACY), &bytes))
            .map_err(|e| {
                tracing::error!(error = %e, "can't write ai-privacy.json");
                error(&ApiError::new(
                    ErrorCode::Internal,
                    "can't save the setting",
                    "the data folder isn't writable",
                    "check the data folder's permissions and free space",
                ))
            })?;
        Ok(status(&a, &f))
    })
    .await;
    match done {
        Ok(Ok(st)) => json(StatusCode::OK, &Envelope::new(0, st)),
        Ok(Err(r)) => r,
        Err(_) => key_failed(&KeyError::Unavailable("the key store stopped".into())),
    }
}
