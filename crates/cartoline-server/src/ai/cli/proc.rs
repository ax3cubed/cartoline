//! Running an installed agent: one process group per round, in an empty private folder, with a
//! scrubbed environment, capped output and a kill that reaches the whole group.
//!
//! - The program is an absolute path found on `PATH` (`detect`), started with an argument vector
//!   and no shell, so nothing in a question is ever parsed as a command line.
//! - The prompt goes in on stdin, written by its own task, so a child that fills stdout before
//!   reading stdin can't deadlock the two.
//! - stdout is read a line at a time with a per-line cap and a total cap; over either, the group
//!   is killed. stderr is drained all the time and only its last [`STDERR_KEEP`] bytes are kept.
//! - Dropping a [`Proc`] kills the group with SIGKILL; the timeout path sends SIGTERM first.
//!
//! Memory per round: the 64 KiB read buffer, one line of at most [`LINE_CAP`] bytes and the
//! stderr ring, whatever the agent prints.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::task::JoinHandle;

/// One stdout line, in bytes. A stream-json event is a few KiB; the final `result` event repeats
/// the answer, which is bounded by the output token cap.
pub const LINE_CAP: usize = 1024 * 1024;
/// All of stdout, in bytes, as for an HTTP answer.
pub const TOTAL_CAP: usize = crate::ai::provider::MAX_BODY;
/// The tail of stderr kept for an error message.
pub const STDERR_KEEP: usize = 16 * 1024;
/// How long SIGTERM has before SIGKILL on the timeout path.
const TERM_GRACE: Duration = Duration::from_millis(1500);

/// Variables an installed agent may see; everything else is dropped. Values are copied as opaque
/// bytes and never logged.
const PASS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "NODE_EXTRA_CA_CERTS",
    "SystemRoot",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];

/// Never passed on, even if a future allow list named them: an API key here would move billing
/// off the user's sign-in, and Cartoline's own variables are Cartoline's.
const NEVER: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CARTOLINE_AI_KEY",
    "CARTOLINE_AI_API_KEY",
    "CARTOLINE_AI_BASE_URL",
];

/// Set on every run.
const FIXED: &[(&str, &str)] = &[
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("DISABLE_AUTOUPDATER", "1"),
];

fn passes(name: &str) -> bool {
    PASS.contains(&name)
        || (name.starts_with("XDG_")
            && (name.ends_with("_HOME") || name.ends_with("_DIR") || name.ends_with("_DIRS")))
}

/// The environment an agent runs with: an allow list over a source environment, minus the
/// variables that hold keys. Tests build one from pairs, so they never touch the process's own.
#[derive(Clone, Default)]
pub struct EnvPolicy {
    vars: Vec<(OsString, OsString)>,
}

impl EnvPolicy {
    /// `deny` adds names to drop: every `key_env` of providers.toml.
    pub fn from_pairs(
        pairs: impl IntoIterator<Item = (OsString, OsString)>,
        deny: &[String],
    ) -> Self {
        let vars = pairs
            .into_iter()
            .filter(|(k, _)| {
                k.to_str().is_some_and(|n| {
                    passes(n) && !NEVER.contains(&n) && !deny.iter().any(|d| d == n)
                })
            })
            .collect();
        Self { vars }
    }

    /// The process's environment through the allow list.
    pub fn process(deny: &[String]) -> Self {
        Self::from_pairs(std::env::vars_os(), deny)
    }

    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.vars
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_os_str())
    }

    /// A copy with `name` set to `value`, for a setting Cartoline itself gives one round. The
    /// name must not be one [`NEVER`] holds back. O(variables), about twenty.
    pub fn with(&self, name: &str, value: &str) -> Self {
        debug_assert!(!NEVER.contains(&name));
        let mut vars: Vec<(OsString, OsString)> = self
            .vars
            .iter()
            .filter(|(k, _)| k != name)
            .cloned()
            .collect();
        vars.push((name.into(), value.into()));
        Self { vars }
    }

    /// The names passed on, for `cartoline doctor`. Never the values.
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .vars
            .iter()
            .filter_map(|(k, _)| k.to_str().map(str::to_owned))
            .chain(FIXED.iter().map(|(k, _)| (*k).to_owned()))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    fn apply_std(&self, c: &mut std::process::Command) {
        c.env_clear();
        c.envs(self.vars.iter().map(|(k, v)| (k, v)));
        c.envs(FIXED.iter().copied());
    }

    fn apply(&self, c: &mut Command) {
        c.env_clear();
        c.envs(self.vars.iter().map(|(k, v)| (k, v)));
        c.envs(FIXED.iter().copied());
    }
}

// ---- killing a group -------------------------------------------------------------------------

/// SIGKILL (or SIGTERM) to every process in the group `pgid`. Never group 0 or 1.
#[cfg(unix)]
pub fn kill_group(pgid: u32, term: bool) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let Some(pid) = i32::try_from(pgid)
        .ok()
        .filter(|p| *p > 1)
        .and_then(Pid::from_raw)
    else {
        return;
    };
    let sig = if term { Signal::TERM } else { Signal::KILL };
    let _ = kill_process_group(pid, sig);
}

#[cfg(not(unix))]
pub fn kill_group(_pgid: u32, _term: bool) {}

// ---- the working folder ----------------------------------------------------------------------

/// The folder the agent runs in: empty, owner-only, one per round, removed when dropped.
pub struct RunDir(PathBuf);

/// Where the run folders live, under the data folder.
pub fn runs_root(data: &Path) -> PathBuf {
    data.join("cli-runs")
}

impl RunDir {
    pub fn new(data: &Path) -> std::io::Result<Self> {
        let root = runs_root(data);
        cartoline_core::paths::create_private_dir(&root)?;
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).map_err(|_| std::io::Error::other("no OS random source"))?;
        let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let dir = root.join(name);
        // Not recursive: the folder must be new, so it is empty and ours.
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&dir)?;
        Ok(Self(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Removes run folders a crash left behind. Only ones older than ten minutes, so a `cartoline ask`
/// running beside the server keeps its own.
pub fn sweep(data: &Path) {
    let Ok(rd) = std::fs::read_dir(runs_root(data)) else {
        return;
    };
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d > Duration::from_secs(600));
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

// ---- a short probe, for detection ------------------------------------------------------------

/// What a probe printed (at most `cap` bytes) and how it exited; `None` when it ran past the
/// timeout and was killed.
pub struct Probe {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
}

/// Runs `bin args` to completion, blocking, in `cwd`, with `env`, no stdin and no stderr, at most
/// `timeout` and `cap` bytes of stdout. Used off the async threads only.
pub fn probe(
    bin: &Path,
    args: &[&str],
    env: &EnvPolicy,
    cwd: &Path,
    timeout: Duration,
    cap: usize,
) -> std::io::Result<Probe> {
    use std::io::Read;
    let mut c = std::process::Command::new(bin);
    c.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    env.apply_std(&mut c);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c.spawn()?;
    let pid = child.id();
    let out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(o) = out {
            let _ = o.take(cap as u64).read_to_end(&mut buf);
        }
        buf
    });
    let end = std::time::Instant::now() + timeout;
    let code = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s.code().unwrap_or(-1));
        }
        if std::time::Instant::now() >= end {
            kill_group(pid, false);
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // Anything the leader started and left behind goes with it.
    kill_group(pid, false);
    let stdout = reader.join().unwrap_or_default();
    Ok(Probe { code, stdout })
}

// ---- a round's process -----------------------------------------------------------------------

/// Why reading stopped early.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadErr {
    /// No line within the wait.
    Timeout,
    /// One line or all of stdout passed its cap.
    TooLarge,
    Io,
}

/// A running agent. Dropping it kills its group and removes its folder.
pub struct Proc {
    child: Child,
    pgid: Option<u32>,
    reaped: bool,
    stdout: BufReader<ChildStdout>,
    read: usize,
    line_cap: usize,
    total_cap: usize,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_task: AbortOnDrop,
    _stdin_task: AbortOnDrop,
    _dir: RunDir,
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if !self.reaped
            && let Some(p) = self.pgid
        {
            // The leader isn't reaped, so its pid (the group id) can't have been reused.
            kill_group(p, false);
        }
        let _ = self.child.start_kill();
    }
}

/// Starts `bin args` in `dir` with `env`, and writes `input` to its stdin from a task of its own.
pub fn spawn(
    bin: &Path,
    args: &[OsString],
    env: &EnvPolicy,
    dir: RunDir,
    input: Vec<u8>,
    line_cap: usize,
    total_cap: usize,
) -> std::io::Result<Proc> {
    let mut c = Command::new(bin);
    c.args(args)
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    env.apply(&mut c);
    #[cfg(unix)]
    c.process_group(0);
    let mut child = c.spawn()?;
    let pgid = child.id();
    let mut stdin = child.stdin.take();
    let stdin_task = tokio::spawn(async move {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(&input).await;
            let _ = s.shutdown().await;
        }
        drop(stdin);
    });
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let ring = stderr.clone();
    let mut err = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let Some(e) = err.as_mut() else { return };
        let mut buf = vec![0u8; 8192];
        loop {
            match e.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    let mut r = ring.lock().unwrap_or_else(|p| p.into_inner());
                    r.extend_from_slice(&buf[..n]);
                    if r.len() > STDERR_KEEP {
                        let cut = r.len() - STDERR_KEEP;
                        r.drain(..cut);
                    }
                }
            }
        }
    });
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("no stdout"))?;
    Ok(Proc {
        child,
        pgid,
        reaped: false,
        stdout: BufReader::with_capacity(64 * 1024, stdout),
        read: 0,
        line_cap,
        total_cap,
        stderr,
        stderr_task: AbortOnDrop(stderr_task),
        _stdin_task: AbortOnDrop(stdin_task),
        _dir: dir,
    })
}

impl Proc {
    /// The next stdout line without its newline, `None` at the end, within `wait`.
    pub async fn line(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, ReadErr> {
        match tokio::time::timeout(wait, self.read_line()).await {
            Err(_) => Err(ReadErr::Timeout),
            Ok(r) => r,
        }
    }

    async fn read_line(&mut self) -> Result<Option<Vec<u8>>, ReadErr> {
        let mut line = Vec::new();
        loop {
            let buf = self.stdout.fill_buf().await.map_err(|_| ReadErr::Io)?;
            if buf.is_empty() {
                return Ok((!line.is_empty()).then_some(line));
            }
            let (take, done) = match buf.iter().position(|b| *b == b'\n') {
                Some(i) => (i, true),
                None => (buf.len(), false),
            };
            if line.len() + take > self.line_cap {
                return Err(ReadErr::TooLarge);
            }
            line.extend_from_slice(&buf[..take]);
            let used = take + usize::from(done);
            self.stdout.consume(used);
            self.read += used;
            if self.read > self.total_cap {
                return Err(ReadErr::TooLarge);
            }
            if done {
                return Ok(Some(line));
            }
        }
    }

    /// The last bytes of stderr, as text, once the pipe has closed (or `wait` has passed).
    pub async fn stderr_tail(&mut self, wait: Duration) -> String {
        let _ = tokio::time::timeout(wait, &mut self.stderr_task.0).await;
        let r = self.stderr.lock().unwrap_or_else(|p| p.into_inner());
        String::from_utf8_lossy(&r).into_owned()
    }

    /// Waits up to `wait` for the leader to exit, reaps it, then kills anything left in its
    /// group. `None` when it didn't exit in time (it is killed then).
    pub async fn finish(&mut self, wait: Duration) -> Option<i32> {
        let code = match tokio::time::timeout(wait, self.child.wait()).await {
            Ok(Ok(s)) => {
                self.reaped = true;
                Some(s.code().unwrap_or(-1))
            }
            _ => None,
        };
        if let Some(p) = self.pgid {
            // After a reap the group id stays reserved while any member is alive, so this reaches
            // only stragglers of this group.
            kill_group(p, false);
        }
        code
    }

    /// The timeout path: SIGTERM to the group, a short grace, then SIGKILL.
    pub async fn terminate(&mut self) {
        if let Some(p) = self.pgid {
            kill_group(p, true);
        }
        if tokio::time::timeout(TERM_GRACE, self.child.wait())
            .await
            .is_ok_and(|r| r.is_ok())
        {
            self.reaped = true;
        }
        if let Some(p) = self.pgid {
            kill_group(p, false);
        }
        let _ = self.child.start_kill();
    }

    /// The group's id, for tests.
    #[cfg(test)]
    pub fn pid(&self) -> Option<u32> {
        self.pgid
    }
}
