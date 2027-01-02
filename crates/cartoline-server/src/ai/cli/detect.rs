//! Finding an installed agent and whether it can be used: on `PATH`, runs, has every flag and
//! feature Cartoline relies on to keep it tool-less, and is signed in.
//!
//! The agent's own files (`~/.claude`, `~/.codex`, the keychain) are never opened: sign-in is
//! asked of the agent itself (`claude auth status --json`, of which only `loggedIn` is read;
//! `codex login status`, of which only the exit code is read), and what it printed is dropped.
//!
//! Each kind costs 3 or 4 short probes (10 to 80 ms each, 3 s and 64 KiB at most). The answer is
//! cached per binary and kept while the file's size and modification time stay the same. Only a
//! Ready answer is trusted for long: fresh for [`TTL`], then served stale while one background
//! thread refreshes it, so a warm run spawns no probe at all. Signing in or out doesn't change the
//! binary, so any other answer is asked again once it is [`RECHECK`] old, synchronously (callers
//! are on blocking threads): a Not signed in answer re-runs only the sign-in probe, since the
//! binary's version and flags are unchanged. A run that fails for sign-in drops the entry
//! ([`forget`]).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use cartoline_api::types::{CliState, CliStatus};

use super::Flavor;
use super::proc::{EnvPolicy, probe};

/// How long a Ready answer is fresh.
pub const TTL: Duration = Duration::from_secs(30);
/// How long any other answer is kept before it is asked again: long enough that one page load's
/// requests share it, short enough that signing in shows on the next reload.
pub const RECHECK: Duration = Duration::from_secs(2);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_CAP: usize = 64 * 1024;

/// What detection found: the program to run (when there is one) and its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub bin: Option<PathBuf>,
    pub status: CliStatus,
}

impl Detected {
    pub fn ready(&self) -> bool {
        self.status.state == CliState::Ready
    }
}

fn status(state: CliState, version: Option<String>, hint: Option<String>) -> CliStatus {
    CliStatus {
        state,
        version,
        hint,
    }
}

/// The first executable `name` in `path`'s absolute entries. A relative or empty entry (`.`,
/// `node_modules/.bin`) is skipped, so a repo can't plant a `claude` of its own.
pub fn find(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| is_exec(p))
}

#[cfg(unix)]
fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_exec(p: &Path) -> bool {
    p.is_file()
}

/// The version from a `--version` line: the first word that starts with a digit.
pub fn version(out: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(out);
    text.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .map(|w| {
            w.chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
                .take(32)
                .collect()
        })
}

#[derive(serde::Deserialize)]
struct AuthStatus {
    #[serde(rename = "loggedIn")]
    logged_in: bool,
}

/// Probes `bin` now, without the cache.
pub fn probe_now(flavor: Flavor, bin: &Path, env: &EnvPolicy) -> CliStatus {
    if cfg!(not(unix)) {
        return status(
            CliState::NeedsUpdate,
            None,
            Some("installed agents aren't supported on Windows yet".into()),
        );
    }
    let cwd = std::env::temp_dir();
    let run = |args: &[&str]| probe(bin, args, env, &cwd, PROBE_TIMEOUT, PROBE_CAP).ok();
    let Some(v) = run(&["--version"]).filter(|p| p.code == Some(0)) else {
        return status(
            CliState::NeedsUpdate,
            None,
            Some(format!("`{} --version` didn't run", flavor.bin())),
        );
    };
    let ver = version(&v.stdout);
    let help = run(flavor.help_args())
        .map(|p| String::from_utf8_lossy(&p.stdout).into_owned())
        .unwrap_or_default();
    if let Some(missing) = flavor.flags().iter().find(|f| !help.contains(*f)) {
        return status(
            CliState::NeedsUpdate,
            ver,
            Some(format!(
                "this {} has no `{missing}`, which Cartoline needs to run it without tools; update it",
                flavor.bin()
            )),
        );
    }
    if !flavor.features().is_empty() {
        let list = run(&["features", "list"])
            .map(|p| String::from_utf8_lossy(&p.stdout).into_owned())
            .unwrap_or_default();
        let known: Vec<&str> = list
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        if let Some(missing) = flavor.features().iter().find(|f| !known.contains(f)) {
            return status(
                CliState::NeedsUpdate,
                ver,
                Some(format!(
                    "this {} doesn't list the feature `{missing}`, which Cartoline turns off; update it",
                    flavor.bin()
                )),
            );
        }
    }
    signed_in_status(flavor, bin, env, ver)
}

/// The sign-in probe alone, for a binary whose version and flags already passed.
fn signed_in_status(flavor: Flavor, bin: &Path, env: &EnvPolicy, ver: Option<String>) -> CliStatus {
    let cwd = std::env::temp_dir();
    let run = |args: &[&str]| probe(bin, args, env, &cwd, PROBE_TIMEOUT, PROBE_CAP).ok();
    let signed_in = match flavor {
        Flavor::Claude => run(&["auth", "status", "--json"]).is_some_and(|p| {
            // Only `loggedIn` is read; the rest (an email, an organisation) is dropped unread.
            serde_json::from_slice::<AuthStatus>(&p.stdout).is_ok_and(|a| a.logged_in)
        }),
        Flavor::Codex => run(&["login", "status"]).is_some_and(|p| p.code == Some(0)),
    };
    if !signed_in {
        return status(CliState::NotLoggedIn, ver, Some(flavor.login_hint().into()));
    }
    status(CliState::Ready, ver, None)
}

struct Entry {
    mtime: Option<SystemTime>,
    size: u64,
    at: Instant,
    status: CliStatus,
    refreshing: bool,
}

type Cache = Mutex<HashMap<(Flavor, PathBuf), Entry>>;

fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Cache::default)
}

fn identity(bin: &Path) -> Option<(Option<SystemTime>, u64)> {
    std::fs::metadata(bin)
        .ok()
        .map(|m| (m.modified().ok(), m.len()))
}

/// The agent's state, from the cache when the binary is unchanged. A stale Ready answer is
/// returned at once and refreshed on a background thread; any other answer older than
/// [`RECHECK`] is asked again now (the sign-in probe only, when that was all that failed); a cold
/// or changed binary is probed now.
pub fn detect(flavor: Flavor, env: &EnvPolicy) -> Detected {
    let Some(bin) = find(flavor.bin(), env.get("PATH")) else {
        return Detected {
            bin: None,
            status: status(
                CliState::NotInstalled,
                None,
                Some(flavor.install_hint().into()),
            ),
        };
    };
    let Some((mtime, size)) = identity(&bin) else {
        return Detected {
            bin: None,
            status: status(CliState::NotInstalled, None, None),
        };
    };
    let key = (flavor, bin.clone());
    let mut auth_only = None;
    {
        let mut c = cache().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = c.get_mut(&key)
            && e.mtime == mtime
            && e.size == size
        {
            let ready = e.status.state == CliState::Ready;
            if !ready && e.at.elapsed() >= RECHECK {
                // Not trusted for long: ask again below, without the lock.
                if e.status.state == CliState::NotLoggedIn {
                    auth_only = Some(e.status.version.clone());
                }
            } else {
                let out = Detected {
                    bin: Some(bin.clone()),
                    status: e.status.clone(),
                };
                if ready && e.at.elapsed() >= TTL && !e.refreshing {
                    e.refreshing = true;
                    let (env, bin) = (env.clone(), bin.clone());
                    std::thread::spawn(move || {
                        let s = probe_now(flavor, &bin, &env);
                        store(flavor, &bin, s);
                    });
                }
                return out;
            }
        }
    }
    let s = match auth_only {
        Some(ver) if cfg!(unix) => signed_in_status(flavor, &bin, env, ver),
        _ => probe_now(flavor, &bin, env),
    };
    store(flavor, &bin, s.clone());
    Detected {
        bin: Some(bin),
        status: s,
    }
}

/// Drops every cached answer for `flavor`, so the next look probes again: a run just failed for
/// sign-in, so a cached Ready is wrong.
pub fn forget(flavor: Flavor) {
    cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .retain(|(f, _), _| *f != flavor);
}

fn store(flavor: Flavor, bin: &Path, s: CliStatus) {
    let Some((mtime, size)) = identity(bin) else {
        return;
    };
    cache().lock().unwrap_or_else(|p| p.into_inner()).insert(
        (flavor, bin.to_owned()),
        Entry {
            mtime,
            size,
            at: Instant::now(),
            status: s,
            refreshing: false,
        },
    );
}

/// Both kinds at once, in parallel; for the providers list.
pub fn detect_both(env: &EnvPolicy) -> (Detected, Detected) {
    std::thread::scope(|s| {
        let c = s.spawn(|| detect(Flavor::Claude, env));
        let x = detect(Flavor::Codex, env);
        (
            c.join().unwrap_or_else(|_| Detected {
                bin: None,
                status: status(CliState::NotInstalled, None, None),
            }),
            x,
        )
    })
}
