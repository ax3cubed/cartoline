//! AI-08: the key store and the redactor.
//!
//! A key is looked up in three places, in order: the environment (`CARTOLINE_AI_KEY`, which
//! defines the locked provider `env` together with `CARTOLINE_AI_BASE_URL`, G4, or a variable the
//! TOML names with `key_env`; ambient variables such as `ANTHROPIC_API_KEY` are never read on their
//! own), the OS keychain (service `cartoline`, account `ai:<provider-id>`), and on Linux with no
//! Secret Service a `credentials.toml` in the data folder, mode 0600 and refused when wider.
//!
//! A saved key is bound to the origin it was saved for: asking for it under another origin deletes
//! it and answers none (AI-09). Keys are `SecretString`s: zeroised on drop, no `Debug` that prints.
//! The browser learns `key_saved` and the source, never a suffix.
//!
//! The keychain sits behind [`Vault`]; tests use [`MemVault`] and never reach a real keychain.
//! `CARTOLINE_KEYSTORE=file` forces the file backend, for headless machines and for the
//! integration tests that run the binary.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use futures_util::StreamExt;
use regex::Regex;
use secrecy::{ExposeSecret, SecretString};

use super::client::{ModelClient, ModelError, ModelEvent, ModelRequest, ModelStream};
use super::registry::{Auth, Kind, Provider};

pub const SERVICE: &str = "cartoline";
pub const FILE: &str = "credentials.toml";
const MASK: &str = "[key hidden]";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("the key is set by the environment and can't be changed here")]
    Locked,
    #[error("{0} is readable by other users; run chmod 600 on it")]
    TooWide(PathBuf),
    #[error("the key store isn't available: {0}")]
    Unavailable(String),
    #[error("a key can't be empty or hold a line break")]
    Empty,
    #[error("this provider takes no key: it is an installed agent that uses its own sign-in")]
    NoKey,
}

/// Where a key comes from, as the browser and `ai providers` show it.
pub fn source_name(s: Option<Source>) -> &'static str {
    match s {
        Some(Source::Env) => "env",
        Some(Source::Keychain) => "keychain",
        Some(Source::File) => "file",
        None => "none",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Env,
    Keychain,
    File,
}

/// A place secrets live, keyed by account. Values are `origin\nkey`.
pub trait Vault: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, KeyError>;
    fn set(&self, account: &str, value: &str) -> Result<(), KeyError>;
    fn delete(&self, account: &str) -> Result<(), KeyError>;
}

/// In memory; for tests.
#[derive(Default)]
pub struct MemVault(Mutex<HashMap<String, String>>);

impl Vault for MemVault {
    fn get(&self, a: &str) -> Result<Option<String>, KeyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, v: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(a.into(), v.into());
        Ok(())
    }
    fn delete(&self, a: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

/// The OS keychain through keyring-core: macOS Keychain and Windows Credential Manager. Elsewhere
/// there is no keychain store and keys live in the file.
pub struct KeychainVault;

/// Whether this platform has a keychain store linked.
pub const HAS_KEYCHAIN: bool = cfg!(any(target_os = "macos", target_os = "windows"));

static STORE: std::sync::LazyLock<keyring_core::Result<()>> = std::sync::LazyLock::new(set_store);

#[cfg(target_os = "macos")]
fn set_store() -> keyring_core::Result<()> {
    keyring_core::set_default_store(apple_native_keyring_store::keychain::Store::new()?);
    Ok(())
}

#[cfg(target_os = "windows")]
fn set_store() -> keyring_core::Result<()> {
    keyring_core::set_default_store(windows_native_keyring_store::Store::new()?);
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn set_store() -> keyring_core::Result<()> {
    Err(keyring_core::Error::NoDefaultStore)
}

fn entry(a: &str) -> keyring_core::Result<keyring_core::Entry> {
    match &*STORE {
        Ok(()) => keyring_core::Entry::new(SERVICE, a),
        Err(_) => Err(keyring_core::Error::NoDefaultStore),
    }
}

fn unavailable(e: keyring_core::Error) -> KeyError {
    // The error text names the platform failure, never the secret.
    KeyError::Unavailable(e.to_string())
}

impl Vault for KeychainVault {
    fn get(&self, a: &str) -> Result<Option<String>, KeyError> {
        match entry(a).and_then(|e| e.get_password()) {
            Ok(v) => Ok(Some(v)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(unavailable(e)),
        }
    }
    fn set(&self, a: &str, v: &str) -> Result<(), KeyError> {
        entry(a)
            .and_then(|e| e.set_password(v))
            .map_err(unavailable)
    }
    fn delete(&self, a: &str) -> Result<(), KeyError> {
        match entry(a).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(unavailable(e)),
        }
    }
}

/// `credentials.toml`: a table of account to value, mode 0600.
pub struct FileVault(pub PathBuf);

impl FileVault {
    fn read(&self) -> Result<BTreeMap<String, String>, KeyError> {
        let text = match std::fs::read_to_string(&self.0) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(e) => return Err(KeyError::Unavailable(e.kind().to_string())),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&self.0)
                .map_err(|e| KeyError::Unavailable(e.kind().to_string()))?
                .permissions()
                .mode();
            if mode & 0o077 != 0 {
                return Err(KeyError::TooWide(self.0.clone()));
            }
        }
        toml::from_str(&text)
            .map_err(|_| KeyError::Unavailable("credentials.toml isn't valid TOML".into()))
    }
    fn write(&self, m: &BTreeMap<String, String>) -> Result<(), KeyError> {
        let text = toml::to_string(m).map_err(|_| KeyError::Unavailable("can't write".into()))?;
        cartoline_core::paths::write_private(&self.0, text.as_bytes())
            .map_err(|e| KeyError::Unavailable(e.kind().to_string()))
    }
}

impl Vault for FileVault {
    fn get(&self, a: &str) -> Result<Option<String>, KeyError> {
        Ok(self.read()?.remove(a))
    }
    fn set(&self, a: &str, v: &str) -> Result<(), KeyError> {
        let mut m = self.read()?;
        m.insert(a.into(), v.into());
        self.write(&m)
    }
    fn delete(&self, a: &str) -> Result<(), KeyError> {
        let mut m = self.read()?;
        if m.remove(a).is_some() {
            self.write(&m)?;
        }
        Ok(())
    }
}

// ---- redaction -------------------------------------------------------------------------------

/// Holds the live key values and the shapes of provider keys, and masks both.
pub struct Redactor {
    live: RwLock<Vec<SecretString>>,
    shapes: Regex,
}

/// The longest a held-back tail may be while a stream waits for a token to end.
const TAIL_MAX: usize = 4096;
/// What a forced flush keeps back: longer than any key.
const KEEP: usize = 512;

impl Default for Redactor {
    fn default() -> Self {
        Self {
            live: RwLock::default(),
            // sk-…, AIza…, xai-…, and anything after `Bearer`.
            shapes: Regex::new(r"(?i:Bearer\s+[A-Za-z0-9._~+/=-]+)|sk-[A-Za-z0-9_-]{8,}|AIza[0-9A-Za-z_-]{20,}|xai-[A-Za-z0-9]{8,}")
                .expect("the redaction pattern compiles"),
        }
    }
}

impl Redactor {
    pub fn add(&self, key: &SecretString) {
        let k = key.expose_secret();
        if k.is_empty() {
            return;
        }
        let mut l = self.live.write().unwrap_or_else(|p| p.into_inner());
        if !l.iter().any(|x| x.expose_secret() == k) {
            l.push(SecretString::from(k.to_owned()));
        }
    }

    pub fn redact(&self, s: &str) -> String {
        let mut out = s.to_owned();
        let live = self.live.read().unwrap_or_else(|p| p.into_inner());
        // Longest first, so a key that contains another is masked whole.
        let mut keys: Vec<&str> = live.iter().map(|k| k.expose_secret()).collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        for k in keys {
            out = out.replace(k, MASK);
        }
        self.shapes.replace_all(&out, MASK).into_owned()
    }

    pub fn stream(self: &Arc<Self>) -> ChunkRedactor {
        ChunkRedactor {
            r: self.clone(),
            tail: String::new(),
        }
    }
}

/// Redacts a stream of chunks: a token ends at whitespace, a quote or a bracket, so everything
/// after the last such character is held back until more text arrives, and a key cut by a chunk
/// boundary is still seen whole.
pub struct ChunkRedactor {
    r: Arc<Redactor>,
    tail: String,
}

fn ends_token(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | ',' | '{' | '}' | '[' | ']' | '<' | '>' | '(' | ')'
        )
}

impl ChunkRedactor {
    /// The text that is safe to send now.
    pub fn push(&mut self, chunk: &str) -> String {
        self.tail.push_str(chunk);
        let cut = match self.tail.char_indices().rev().find(|(_, c)| ends_token(*c)) {
            Some((i, c)) => i + c.len_utf8(),
            None => 0,
        };
        // A token that never ends (no whitespace in a megabyte) is flushed but for its last bytes.
        let cut = if cut == 0 && self.tail.len() > TAIL_MAX {
            let mut i = self.tail.len() - KEEP;
            while !self.tail.is_char_boundary(i) {
                i -= 1;
            }
            i
        } else {
            cut
        };
        let rest = self.tail.split_off(cut);
        let head = std::mem::replace(&mut self.tail, rest);
        self.r.redact(&head)
    }

    pub fn finish(&mut self) -> String {
        let t = std::mem::take(&mut self.tail);
        self.r.redact(&t)
    }
}

/// Wraps a client so everything it says passes the redactor: text deltas (chunk-safe) and errors.
pub struct RedactingClient<C> {
    pub inner: C,
    pub redactor: Arc<Redactor>,
}

impl<C: ModelClient> ModelClient for RedactingClient<C> {
    fn stream(&self, req: ModelRequest) -> ModelStream {
        let r = self.redactor.clone();
        let mut chunks = r.stream();
        let inner = self.inner.stream(req);
        Box::pin(inner.flat_map(move |item| {
            let out: Vec<Result<ModelEvent, ModelError>> = match item {
                Ok(ModelEvent::Text(t)) => {
                    let s = chunks.push(&t);
                    if s.is_empty() {
                        vec![]
                    } else {
                        vec![Ok(ModelEvent::Text(s))]
                    }
                }
                Ok(ModelEvent::Done) => {
                    let s = chunks.finish();
                    let mut v = Vec::new();
                    if !s.is_empty() {
                        v.push(Ok(ModelEvent::Text(s)));
                    }
                    v.push(Ok(ModelEvent::Done));
                    v
                }
                Ok(other) => vec![Ok(other)],
                Err(e) => vec![Err(ModelError(super::policy::cap_error_body(
                    &r.redact(&e.0),
                )))],
            };
            futures_util::stream::iter(out)
        }))
    }
}

// ---- the store -------------------------------------------------------------------------------

/// A saved value as read: the origin it is bound to, the key, and where it was found.
type Saved = Option<(String, SecretString, Source)>;

type EnvFn = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct KeyStore {
    env: EnvFn,
    keychain: Option<Box<dyn Vault>>,
    file: Box<dyn Vault>,
    /// One keychain read per provider per process.
    cache: Mutex<HashMap<String, Saved>>,
    pub redactor: Arc<Redactor>,
}

/// `CARTOLINE_AI_KEY`, or the older `CARTOLINE_AI_API_KEY` that route.ts used (accepted for one
/// release, with a warning that names no value).
fn env_key(env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    env("CARTOLINE_AI_KEY").or_else(|| {
        let k = env("CARTOLINE_AI_API_KEY");
        if k.is_some() {
            tracing::warn!("CARTOLINE_AI_API_KEY is deprecated; set CARTOLINE_AI_KEY");
        }
        k
    })
}

/// The locked provider `env`: `CARTOLINE_AI_KEY` with `CARTOLINE_AI_BASE_URL` (G4).
pub fn env_provider(env: &dyn Fn(&str) -> Option<String>) -> Option<Provider> {
    let url = env("CARTOLINE_AI_BASE_URL").filter(|u| !u.is_empty())?;
    env_key(env)?;
    Some(Provider {
        id: "env".into(),
        name: "Set by the environment".into(),
        kind: Kind::OpenaiCompatible,
        base_url: url,
        auth: Auth::ApiKey,
        key_env: None,
        allow_http: false,
        context_window: None,
        input_per_mtok: None,
        output_per_mtok: None,
        cached_per_mtok: None,
        models: Vec::new(),
        origin: "env",
    })
}

impl KeyStore {
    pub fn new(env: EnvFn, keychain: Option<Box<dyn Vault>>, file: Box<dyn Vault>) -> Self {
        Self {
            env,
            keychain,
            file,
            cache: Mutex::default(),
            redactor: Arc::default(),
        }
    }

    /// The real store for a data folder: process environment, the OS keychain, the file.
    pub fn open(data: &Path) -> Self {
        let force_file = std::env::var("CARTOLINE_KEYSTORE").is_ok_and(|v| v == "file");
        Self::new(
            Box::new(|k| std::env::var(k).ok().filter(|v| !v.is_empty())),
            (!force_file && HAS_KEYCHAIN).then(|| Box::new(KeychainVault) as Box<dyn Vault>),
            Box::new(FileVault(data.join(FILE))),
        )
    }

    pub fn env_provider(&self) -> Option<Provider> {
        env_provider(&*self.env)
    }

    fn account(p: &Provider) -> String {
        format!("ai:{}", p.id)
    }

    fn env_secret(&self, p: &Provider) -> Option<SecretString> {
        let v = if p.id == "env" {
            env_key(&*self.env)
        } else {
            p.key_env.as_deref().and_then(|n| (self.env)(n))
        };
        v.map(SecretString::from)
    }

    /// The key for `p` to be sent to `origin`, and where it came from. A saved key bound to a
    /// different origin is deleted and not returned.
    pub fn resolve(&self, p: &Provider, origin: &str) -> Option<(SecretString, Source)> {
        if p.auth != Auth::ApiKey {
            return None;
        }
        if let Some(k) = self.env_secret(p) {
            self.redactor.add(&k);
            return Some((k, Source::Env));
        }
        let account = Self::account(p);
        let entry = {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            let slot = cache.entry(account.clone()).or_insert_with(|| {
                let found = self
                    .keychain
                    .as_deref()
                    .and_then(|v| {
                        v.get(&account)
                            .ok()
                            .flatten()
                            .map(|s| (s, Source::Keychain))
                    })
                    .or_else(|| {
                        self.file
                            .get(&account)
                            .ok()
                            .flatten()
                            .map(|s| (s, Source::File))
                    });
                found.and_then(|(v, s)| {
                    v.split_once('\n')
                        .map(|(o, k)| (o.to_owned(), SecretString::from(k.to_owned()), s))
                })
            });
            slot.as_ref().map(|(o, k, s)| {
                (
                    o.clone(),
                    SecretString::from(k.expose_secret().to_owned()),
                    *s,
                )
            })
        };
        let (saved, k, s) = entry?;
        if saved == origin {
            self.redactor.add(&k);
            return Some((k, s));
        }
        // The endpoint's host changed: the key is cleared and asked for again.
        let _ = self.remove(p);
        None
    }

    /// `(saved, source)` for the lists; never the key.
    pub fn state(&self, p: &Provider) -> (bool, &'static str) {
        let origin = super::policy::parse(&p.base_url)
            .map(|u| u.origin())
            .unwrap_or_default();
        let s = self.resolve(p, &origin).map(|(_, s)| s);
        (s.is_some(), source_name(s))
    }

    /// Saves a key for `p`, bound to `origin`. Keychain first; on Linux with no Secret Service the
    /// file. An environment-set key is locked.
    pub fn set(&self, p: &Provider, origin: &str, key: &str) -> Result<(), KeyError> {
        if p.auth == Auth::Cli {
            return Err(KeyError::NoKey);
        }
        if key.is_empty() || key.contains(['\n', '\r']) {
            return Err(KeyError::Empty);
        }
        if self.env_secret(p).is_some() {
            return Err(KeyError::Locked);
        }
        let account = Self::account(p);
        let value = format!("{origin}\n{key}");
        match &self.keychain {
            Some(v) => match v.set(&account, &value) {
                Ok(()) => {}
                Err(KeyError::Unavailable(_)) if cfg!(target_os = "linux") => {
                    self.file.set(&account, &value)?
                }
                Err(e) => return Err(e),
            },
            None => self.file.set(&account, &value)?,
        }
        let secret = SecretString::from(key.to_owned());
        self.redactor.add(&secret);
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&account);
        Ok(())
    }

    pub fn remove(&self, p: &Provider) -> Result<(), KeyError> {
        let account = Self::account(p);
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&account);
        if let Some(v) = &self.keychain {
            let _ = v.delete(&account);
        }
        self.file.delete(&account)
    }
}

#[cfg(test)]
mod tests;
