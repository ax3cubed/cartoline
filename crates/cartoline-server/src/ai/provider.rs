//! AI-01: the real `ModelClient`, over hyper's HTTP/1 client and, for `https`, tokio-rustls on the
//! ring provider with the operating system's trust store. Three protocols (`wire`): the Anthropic
//! Messages API, OpenAI chat completions with everything that copies it, and the Gemini API's own
//! `streamGenerateContent`.
//!
//! What a call does, in order, and what it never does:
//! 1. the outbound policy (AI-09) judges the base URL, with `local_only` read fresh from disk; a
//!    refusal ends the call before DNS or a socket is touched;
//! 2. the name is resolved and every answer validated; the socket connects to that pinned address
//!    and nowhere else, within the connect timeout; TLS then names the host from the URL;
//! 3. one POST. A 3xx is an error and its `location` is never read; a non-2xx is an error whose
//!    body is redacted and cut; every wait (headers, each chunk) has an idle timeout, and the
//!    body is read only up to a cap;
//! 4. dropping the stream aborts the task that owns the socket, which closes it: Stop is a drop.
//!
//! The key is held as a `SecretString`, written only into the request's header (marked sensitive)
//! and never into an error, a log line or a `Debug`. Keys come from the `KeyStore` and nowhere else.

mod sse;
mod wire;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cartoline_api::types::{CliState, Selection};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::header::{HeaderName, HeaderValue};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use rustls_platform_verifier::BuilderVerifierExt;
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;

use self::sse::Sse;
use self::wire::Protocol;
use super::cli::proc::EnvPolicy;
use super::client::{ModelClient, ModelError, ModelEvent, ModelRequest, ModelStream};
use super::keys::{KeyStore, RedactingClient, Redactor};
use super::policy::{
    self, CONNECT_TIMEOUT, Host, IDLE_TIMEOUT, OutboundPolicy, Pinned, Refusal, Resolver,
    SystemResolver, cap_error_body,
};
use super::registry::{Auth, Kind, Provider};
use crate::ask::agent::{DEFAULT_INPUT_CEILING, Model};
use crate::ask::budget;

/// A stream's body is read up to this many bytes; a long answer is a few hundred KiB.
pub const MAX_BODY: usize = 16 * 1024 * 1024;
/// An error body is read up to this many bytes, then redacted and cut to a few hundred characters.
const ERROR_READ: usize = 16 * 1024;

#[derive(Clone, Copy)]
pub struct Limits {
    pub connect: Duration,
    pub idle: Duration,
    pub max_body: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: CONNECT_TIMEOUT,
            idle: IDLE_TIMEOUT,
            max_body: MAX_BODY,
        }
    }
}

type PolicyFn = Arc<dyn Fn() -> OutboundPolicy + Send + Sync>;

struct Inner {
    protocol: Protocol,
    base_url: String,
    allow_http: bool,
    key: Option<SecretString>,
    policy: PolicyFn,
    dns: Arc<dyn Resolver>,
    redactor: Arc<Redactor>,
    limits: Limits,
}

pub struct HttpClient(Arc<Inner>);

impl HttpClient {
    /// `data` is the data folder, where `ai-privacy.json` (`local_only`) is read on every call.
    pub fn new(
        protocol: Protocol,
        base_url: &str,
        allow_http: bool,
        key: Option<SecretString>,
        data: &Path,
        redactor: Arc<Redactor>,
    ) -> Self {
        let data = data.to_owned();
        Self::with(
            protocol,
            base_url,
            allow_http,
            key,
            Arc::new(move || super::routes::outbound_policy(&data, None)),
            Arc::new(SystemResolver),
            redactor,
            Limits::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with(
        protocol: Protocol,
        base_url: &str,
        allow_http: bool,
        key: Option<SecretString>,
        policy: PolicyFn,
        dns: Arc<dyn Resolver>,
        redactor: Arc<Redactor>,
        limits: Limits,
    ) -> Self {
        if let Some(k) = &key {
            redactor.add(k);
        }
        Self(Arc::new(Inner {
            protocol,
            base_url: base_url.to_owned(),
            allow_http,
            key,
            policy,
            dns,
            redactor,
            limits,
        }))
    }
}

/// Aborts the task on drop. The task owns the socket and the connection driver, so the socket is
/// closed when the consumer stops listening.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl ModelClient for HttpClient {
    fn stream(&self, req: ModelRequest) -> ModelStream {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            let e = ModelError("no async runtime to run the model call on".into());
            return Box::pin(futures_util::stream::iter([Err(e)]));
        };
        let (tx, rx) = mpsc::channel(32);
        let inner = self.0.clone();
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

type Tx = mpsc::Sender<Result<ModelEvent, ModelError>>;

fn refused(r: Refusal) -> ModelError {
    ModelError(r.to_string())
}

fn host_header(p: &Pinned) -> String {
    let h = match &p.url.host {
        Host::Name(n) => n.clone(),
        Host::Ip(std::net::IpAddr::V6(a)) => format!("[{a}]"),
        Host::Ip(a) => a.to_string(),
    };
    let default = if p.url.https { 443 } else { 80 };
    if p.url.port == default {
        h
    } else {
        format!("{h}:{}", p.url.port)
    }
}

fn tls_config() -> Result<Arc<ClientConfig>, ModelError> {
    // rustls 0.23.48 deprecates the ring provider for lacking post-quantum key exchange. We keep
    // ring on purpose: aws-lc-rs needs cmake and a C toolchain (see the workspace Cargo.toml).
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut c = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(BuilderVerifierExt::with_platform_verifier)
        .map(|b| b.with_no_client_auth())
        .map_err(|_| ModelError("the system's certificate store couldn't be used".into()))?;
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(c))
}

impl Inner {
    /// One round trip, from the policy check to the last event.
    async fn call(&self, req: ModelRequest, tx: &Tx) -> Result<(), ModelError> {
        // The policy first, and again here for every call: `local_only` may have changed. A
        // refusal needs no network, so nothing has been opened yet.
        let policy = (self.policy)();
        policy
            .check_url(&self.base_url, self.allow_http)
            .map_err(refused)?;
        let (base, allow_http, dns) = (self.base_url.clone(), self.allow_http, self.dns.clone());
        let pinned = tokio::task::spawn_blocking(move || policy.pin(&base, allow_http, &*dns))
            .await
            .map_err(|_| ModelError("the address lookup stopped".into()))?
            .map_err(refused)?;
        let tcp = policy::connect(&pinned).await.map_err(refused)?;
        if pinned.url.https {
            let name = match &pinned.url.host {
                Host::Name(n) => ServerName::try_from(n.clone()),
                Host::Ip(ip) => Ok(ServerName::IpAddress((*ip).into())),
            }
            .map_err(|_| ModelError("the host name isn't valid for TLS".into()))?;
            let tls = tokio::time::timeout(
                self.limits.connect,
                TlsConnector::from(tls_config()?).connect(name, tcp),
            )
            .await
            .map_err(|_| ModelError("the TLS handshake timed out".into()))?
            .map_err(|e| ModelError(format!("the TLS handshake failed: {}", e.kind())))?;
            self.exchange(tls, &pinned, req, tx).await
        } else {
            self.exchange(tcp, &pinned, req, tx).await
        }
    }

    fn scrub(&self, s: &str) -> String {
        let s = match &self.key {
            Some(k) if !k.expose_secret().is_empty() => s.replace(k.expose_secret(), "[redacted]"),
            _ => s.to_owned(),
        };
        self.redactor.redact(&s)
    }

    fn request(&self, p: &Pinned, req: &ModelRequest) -> Result<Request<Full<Bytes>>, ModelError> {
        let bad = || ModelError("the request couldn't be built".into());
        let path = self
            .protocol
            .path(p.url.path.trim_end_matches('/'), &req.model)?;
        let body = serde_json::to_vec(&self.protocol.body(req)).map_err(|_| bad())?;
        let mut b = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("host", host_header(p))
            .header("content-type", "application/json")
            .header("accept", "text/event-stream")
            .header("user-agent", "cartoline")
            .header("accept-encoding", "identity");
        let key = self.key.as_ref().map(ExposeSecret::expose_secret);
        for (name, value) in self.protocol.auth(key) {
            let mut v = HeaderValue::from_str(&value)
                .map_err(|_| ModelError("the saved key can't be sent as a header".into()))?;
            v.set_sensitive(true);
            b = b.header(HeaderName::from_static(name), v);
        }
        b.body(Full::new(Bytes::from(body))).map_err(|_| bad())
    }

    async fn exchange<I>(
        &self,
        io: I,
        p: &Pinned,
        req: ModelRequest,
        tx: &Tx,
    ) -> Result<(), ModelError>
    where
        I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let lim = self.limits;
        let http = self.request(p, &req)?;
        let (mut sender, conn) = http1::handshake(TokioIo::new(io))
            .await
            .map_err(|_| ModelError("the connection failed".into()))?;
        // The driver lives exactly as long as this call; dropping the call closes the socket.
        let _driver = AbortOnDrop(tokio::spawn(async move {
            let _ = conn.await;
        }));
        let resp = tokio::time::timeout(lim.idle, sender.send_request(http))
            .await
            .map_err(|_| ModelError("the provider didn't answer in time".into()))?
            .map_err(|_| ModelError("the connection dropped before an answer".into()))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(refused(Refusal::Redirect));
        }
        let mut body = resp.into_body();
        if !status.is_success() {
            let mut raw = Vec::new();
            while raw.len() < ERROR_READ {
                match tokio::time::timeout(lim.idle, body.frame()).await {
                    Ok(Some(Ok(f))) => {
                        if let Ok(d) = f.into_data() {
                            raw.extend_from_slice(&d);
                        }
                    }
                    _ => break,
                }
            }
            raw.truncate(ERROR_READ);
            let text = self.scrub(&String::from_utf8_lossy(&raw));
            return Err(ModelError(format!(
                "the provider answered {}: {}",
                status.as_u16(),
                cap_error_body(text.trim())
            )));
        }
        let (mut sse, mut dec, mut seen) = (Sse::default(), self.protocol.decoder(), 0usize);
        let send = |evs: Vec<ModelEvent>| async {
            for e in evs {
                tx.send(Ok(e)).await.map_err(|_| ())?;
            }
            Ok::<(), ()>(())
        };
        loop {
            let frame = match tokio::time::timeout(lim.idle, body.frame()).await {
                Err(_) => return Err(ModelError("the provider went quiet".into())),
                Ok(None) => break,
                Ok(Some(Err(_))) => {
                    return Err(ModelError("the connection dropped mid-answer".into()));
                }
                Ok(Some(Ok(f))) => f,
            };
            let Ok(data) = frame.into_data() else {
                continue;
            };
            seen += data.len();
            if seen > lim.max_body {
                return Err(ModelError(format!(
                    "the answer is larger than {} bytes, which is more than Ask reads",
                    lim.max_body
                )));
            }
            for ev in sse.push(&data).map_err(|e| ModelError(e.into()))? {
                if send(dec.feed(&ev)?).await.is_err() {
                    return Ok(());
                }
            }
            if dec.finished {
                break;
            }
        }
        if !dec.finished
            && let Some(ev) = sse.finish()
        {
            let evs = dec.feed(&ev)?;
            if send(evs).await.is_err() {
                return Ok(());
            }
        }
        let _ = send(dec.finish()?).await;
        Ok(())
    }
}

// ---- one GET, for `cartoline update --check` (SRV-30) ----------------------------------------

/// One `GET` of `url` on the same stack as the model calls (the outbound policy, a pinned address,
/// hyper's HTTP/1 client, TLS on rustls with the system trust store), for a command the user runs.
/// Returns the status and at most `cap` body bytes. A redirect is an error and its `location` is
/// never read. Blocking: it runs its own small runtime, so the caller needs none.
pub fn get_blocking(url: &str, cap: usize) -> Result<(u16, Vec<u8>), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "no async runtime to make the request on".to_string())?;
    rt.block_on(get(url, cap)).map_err(|e| e.0)
}

async fn get(url: &str, cap: usize) -> Result<(u16, Vec<u8>), ModelError> {
    let policy = OutboundPolicy::default();
    policy.check_url(url, false).map_err(refused)?;
    let (u, dns) = (url.to_owned(), SystemResolver);
    let pinned = tokio::task::spawn_blocking(move || policy.pin(&u, false, &dns))
        .await
        .map_err(|_| ModelError("the address lookup stopped".into()))?
        .map_err(refused)?;
    let tcp = policy::connect(&pinned).await.map_err(refused)?;
    if pinned.url.https {
        let name = match &pinned.url.host {
            Host::Name(n) => ServerName::try_from(n.clone()),
            Host::Ip(ip) => Ok(ServerName::IpAddress((*ip).into())),
        }
        .map_err(|_| ModelError("the host name isn't valid for TLS".into()))?;
        let tls = tokio::time::timeout(
            CONNECT_TIMEOUT,
            TlsConnector::from(tls_config()?).connect(name, tcp),
        )
        .await
        .map_err(|_| ModelError("the TLS handshake timed out".into()))?
        .map_err(|e| ModelError(format!("the TLS handshake failed: {}", e.kind())))?;
        get_over(tls, &pinned, cap).await
    } else {
        get_over(tcp, &pinned, cap).await
    }
}

async fn get_over<I>(io: I, p: &Pinned, cap: usize) -> Result<(u16, Vec<u8>), ModelError>
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let path = if p.url.path.is_empty() {
        "/"
    } else {
        &p.url.path
    };
    let req = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("host", host_header(p))
        .header("accept", "application/json")
        .header("user-agent", "cartoline")
        .header("accept-encoding", "identity")
        .body(Full::new(Bytes::new()))
        .map_err(|_| ModelError("the request couldn't be built".into()))?;
    let (mut sender, conn) = http1::handshake(TokioIo::new(io))
        .await
        .map_err(|_| ModelError("the connection failed".into()))?;
    let _driver = AbortOnDrop(tokio::spawn(async move {
        let _ = conn.await;
    }));
    let resp = tokio::time::timeout(IDLE_TIMEOUT, sender.send_request(req))
        .await
        .map_err(|_| ModelError("the server didn't answer in time".into()))?
        .map_err(|_| ModelError("the connection dropped before an answer".into()))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err(refused(Refusal::Redirect));
    }
    let mut body = resp.into_body();
    let mut raw = Vec::new();
    while raw.len() < cap {
        match tokio::time::timeout(IDLE_TIMEOUT, body.frame()).await {
            Err(_) => return Err(ModelError("the server went quiet".into())),
            Ok(None) => break,
            Ok(Some(Err(_))) => {
                return Err(ModelError("the connection dropped mid-answer".into()));
            }
            Ok(Some(Ok(f))) => {
                if let Ok(d) = f.into_data() {
                    raw.extend_from_slice(&d);
                }
            }
        }
    }
    raw.truncate(cap);
    Ok((status.as_u16(), raw))
}

// ---- from the settings to a Model ------------------------------------------------------------

fn protocol(kind: Kind) -> Option<Protocol> {
    match kind {
        Kind::Anthropic => Some(Protocol::Anthropic),
        Kind::Openai => Some(Protocol::OpenAi { native: true }),
        Kind::Ollama | Kind::OpenaiCompatible => Some(Protocol::OpenAi { native: false }),
        Kind::Google => Some(Protocol::Google),
        // Installed agents are run by `ai::cli`, not spoken to over HTTP.
        Kind::ClaudeCli | Kind::CodexCli => None,
        #[cfg(test)]
        Kind::Fake => None,
    }
}

/// The model the saved selection names, built on the real client: the provider from the registry
/// (or the locked `env` one), its key from `keys` (none needed for `auth = "none"`), and the
/// protocol from the provider's `kind`. `None` when there is nothing usable: no such provider, a
/// key that isn't saved, an installed agent that isn't ready, or a `kind` with no client (the
/// test-only fake). An installed agent (`auth = "cli"`) runs on `ai::cli` instead of HTTP.
pub fn selected_model(data: &Path, keys: &KeyStore) -> Option<Model> {
    selected_model_in(data, keys, &EnvPolicy::process)
}

/// [`selected_model`] with the environment an installed agent would get built by `env` from the
/// names to hold back, so tests can give it a `PATH` of their own.
pub(crate) fn selected_model_in(
    data: &Path,
    keys: &KeyStore,
    env: &dyn Fn(&[String]) -> EnvPolicy,
) -> Option<Model> {
    let sel: Selection = super::routes::read_selection(data);
    let all = super::routes::providers(data, keys).ok()?;
    let p: Provider = all.iter().find(|p| p.id == sel.provider)?.clone();
    let client: Arc<dyn ModelClient> = if p.auth == Auth::Cli {
        // Every variable providers.toml names as a key is kept from the agent too.
        let cli = super::cli::client(p.kind, env(&deny_list(&all)), data, keys.redactor.clone())?;
        Arc::new(RedactingClient {
            inner: cli,
            redactor: keys.redactor.clone(),
        })
    } else {
        let protocol = protocol(p.kind)?;
        let key = match p.auth {
            Auth::ApiKey => Some(keys.resolve(&p, &super::routes::origin(&p))?.0),
            Auth::None | Auth::Cli => None,
        };
        let http = HttpClient::new(
            protocol,
            &p.base_url,
            p.allow_http,
            key,
            data,
            keys.redactor.clone(),
        );
        Arc::new(RedactingClient {
            inner: http,
            redactor: keys.redactor.clone(),
        })
    };
    Some(Model {
        client,
        cli: p.is_cli(),
        name: sel.model,
        tier: usize::from(sel.tier),
        input_ceiling: DEFAULT_INPUT_CEILING,
        window: p.context_window,
        ultra: false,
        factor: budget::BASE_FACTOR,
        prices: p.prices(),
        local: super::routes::is_local(&p),
        base_url: p.base_url,
        allow_http: p.allow_http,
    })
}

/// Every `key_env` the registry names: never passed to an installed agent.
fn deny_list(all: &[Provider]) -> Vec<String> {
    all.iter().filter_map(|p| p.key_env.clone()).collect()
}

/// Why the selected installed agent can't run, when the selection is one and it isn't ready:
/// the text for the run's notice, so Ask doesn't fall back to the map's answer unexplained.
/// Reads the detection cache, as [`selected_model`] just did.
pub(crate) fn unready_agent(
    data: &Path,
    keys: &KeyStore,
    env: &dyn Fn(&[String]) -> EnvPolicy,
) -> Option<String> {
    let sel: Selection = super::routes::read_selection(data);
    let all = super::routes::providers(data, keys).ok()?;
    let p = all.iter().find(|p| p.id == sel.provider)?;
    let flavor = super::cli::Flavor::of(p.kind)?;
    let d = super::cli::detect::detect(flavor, &env(&deny_list(&all)));
    if d.ready() {
        return None;
    }
    let what = match d.status.state {
        CliState::NotInstalled => "isn't installed",
        CliState::NotLoggedIn => "isn't signed in",
        _ => "can't be used",
    };
    let hint = d.status.hint.unwrap_or_default().replace('`', "");
    Some(if hint.is_empty() {
        format!("the installed {} {what}", flavor.bin())
    } else {
        format!("the installed {} {what}: {hint}", flavor.bin())
    })
}

#[cfg(test)]
mod tests;
