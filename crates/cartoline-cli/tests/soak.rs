//! SRV-31's soak test: 8 readers, SSE streams and a sync against one `cartoline serve` for 30
//! minutes, with a flat memory ceiling. It is `#[ignore]`d, so pull requests never run it; the
//! nightly workflow runs it on the remotion index, and anyone can run it on demand:
//!
//! ```sh
//! CARTOLINE_SOAK_MINUTES=2 cargo test --profile perf -p cartoline-cli --test soak -- --ignored
//! ```
//!
//! Settings (environment):
//! - `CARTOLINE_SOAK_REPO`: a git repository to serve. Its working tree gets one new commit per
//!   sync, so point it at a throwaway clone. Default: a clone of the northwind fixture.
//! - `CARTOLINE_SOAK_MINUTES`: how long, default 30.
//! - `CARTOLINE_SOAK_MAX_RSS_MB`: the ceiling on the server's memory, default 1024. On Linux it
//!   is the anonymous memory (`RssAnon`, the heap); elsewhere all of RSS, mmap included, so set
//!   it higher there for a large index.
//!   Measured on remotion (4-core runner, 30 minutes, 90 syncs): the heap sits near 0.5 GB and a
//!   sync lifts it to at most 0.76 GB, so 1 GB is that peak with a third to spare. The glibc
//!   allocator's arena retention (SRV-31's first nightly, 1.6 to 1.9 GB) fails it.
//! - `CARTOLINE_SOAK_SYNC_SECONDS`: seconds between syncs, default 20.
//! - `CARTOLINE_SOAK_OUT`: a folder for `soak.md` and `soak.csv` (seconds, RSS, and on Linux
//!   its anonymous and file-backed parts and the anonymous part in transparent huge pages, in MB).
//!
//! It fails when the server exits, a read answers 5xx or not at all, a stream ends, a sync fails,
//! memory passes the ceiling, or memory keeps growing: the peak of the last fifth of the run more
//! than 10% (the HD-09 tolerance) over the peak of the second fifth. The first fifth is warm-up
//! (caches filling) and is not compared.
//!
//! Why not all of RSS on Linux: SQLite maps the index into each pooled reader (256 MB each), and
//! RSS counts those clean, shared page-cache pages once per mapping. On remotion that is a flat
//! ~1 GB with four readers from the first second, the OS's to reclaim; the file-backed part is
//! still written to `soak.csv` and the total to `soak.md`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cartoline_api::routes::{Kind, routes};
use serde_json::Value;

const READERS: usize = 8;
const STREAMS: usize = 4;
const SYNC_EVERY: Duration = Duration::from_secs(20);
const SAMPLE_EVERY: Duration = Duration::from_secs(2);
const GROWTH_TOLERANCE: f64 = 0.10;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn bin(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cartoline"));
    c.env("CARTOLINE_HOME", home)
        .env("HOME", home)
        .env("CARTOLINE_KEYSTORE", "file")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::null());
    c
}

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=soak",
            "-c",
            "user.email=soak@example.invalid",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

struct Server {
    child: Child,
    port: u16,
    token: String,
    origin: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(home: &Path) -> Server {
    let child = bin(home)
        .arg("serve")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut s = Server {
        child,
        port: 0,
        token: String::new(),
        origin: String::new(),
    };
    let t = Instant::now();
    loop {
        if let Ok(b) = std::fs::read(home.join("server.json"))
            && let Ok(v) = serde_json::from_slice::<Value>(&b)
            && let Some(port) = v["port"].as_u64()
            && TcpStream::connect(("127.0.0.1", port as u16)).is_ok()
        {
            s.port = port as u16;
            s.token = v["token"].as_str().unwrap_or_default().to_owned();
            s.origin = format!("http://127.0.0.1:{}", s.port);
            return s;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "the server started");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One request, `Connection: close`; the status and the body. `None` when nothing came back.
fn request(
    port: u16,
    token: &str,
    origin: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Option<(u16, String)> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(120))).ok()?;
    let body = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\n\
         Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (top, rest) = text.split_once("\r\n\r\n")?;
    let status = top.split(' ').nth(1)?.parse().ok()?;
    let chunked = top
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    Some((
        status,
        if chunked {
            dechunk(rest)
        } else {
            rest.to_owned()
        },
    ))
}

/// The body of a chunked reply.
fn dechunk(mut rest: &str) -> String {
    let mut out = String::new();
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else {
            break;
        };
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].trim_start_matches("\r\n");
    }
    out
}

fn json_of(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or(Value::Null)
}

/// `path` from the route table with its parameters filled: `{id}` takes a real node id.
fn fill(path: &str, ids: &[String], n: usize) -> String {
    let id = &ids[n % ids.len()];
    let p = path
        .replace("{id}", id)
        .replace("{sha}", "HEAD")
        .replace("{row}", "0");
    if p.ends_with("/search") {
        format!("{p}?q=e")
    } else if p.ends_with("/source") || p.ends_with("/diff") {
        format!("{p}?node={id}")
    } else {
        p
    }
}

/// Resident memory split, in MB, from `/proc/<pid>/status` on Linux: anonymous (the heap) and
/// file-backed (mapped files, such as SQLite's mmap of the index). Elsewhere `None`.
fn rss_split_mb(pid: u32) -> Option<(f64, f64)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb = |key: &str| -> Option<f64> {
        let line = status.lines().find(|l| l.starts_with(key))?;
        line[key.len()..]
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()
    };
    Some((kb("RssAnon:")? / 1024.0, kb("RssFile:")? / 1024.0))
}

/// The anonymous memory in transparent huge pages, in MB, from `/proc/<pid>/smaps_rollup`
/// (Linux). On one commit the heap's floor sat ~300 MB higher on some nights than on others; a
/// huge page is resident whole however little of it the allocator still uses, so this tells that
/// apart from the server holding more.
fn anon_huge_mb(pid: u32) -> Option<f64> {
    let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    let line = rollup.lines().find(|l| l.starts_with("AnonHugePages:"))?;
    let kb: f64 = line["AnonHugePages:".len()..]
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb / 1024.0)
}

fn rss_mb(pid: u32) -> Option<f64> {
    let o = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let kb: f64 = String::from_utf8_lossy(&o.stdout).trim().parse().ok()?;
    Some(kb / 1024.0)
}

/// The repository to serve: `CARTOLINE_SOAK_REPO`, or a clone of northwind under `scratch`.
fn repo(scratch: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("CARTOLINE_SOAK_REPO") {
        return std::fs::canonicalize(p).expect("CARTOLINE_SOAK_REPO exists");
    }
    let to = scratch.join("northwind");
    let o = Command::new("git")
        .args(["clone", "--quiet"])
        .arg(cartoline_fixtures::northwind())
        .arg(&to)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::canonicalize(to).unwrap()
}

/// Peaks of the second and the last fifth of the samples, for the growth check.
fn growth(samples: &[(f64, f64)]) -> Option<(f64, f64)> {
    let end = samples.last()?.0;
    let peak = |from: f64, to: f64| {
        samples
            .iter()
            .filter(|(t, _)| *t >= from * end && *t <= to * end)
            .map(|(_, m)| *m)
            .fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.max(m))))
    };
    Some((peak(0.2, 0.4)?, peak(0.8, 1.0)?))
}

#[test]
#[ignore = "the soak runs nightly or on demand: CARTOLINE_SOAK_MINUTES=2 cargo test -p cartoline-cli --test soak -- --ignored"]
fn soak_readers_streams_and_syncs_hold_memory_flat() {
    let minutes: f64 = env_or("CARTOLINE_SOAK_MINUTES", 30.0);
    let ceiling: f64 = env_or("CARTOLINE_SOAK_MAX_RSS_MB", 1024.0);
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let repo = repo(scratch.path());

    let init = bin(&home)
        .args(["--json", "init"])
        .arg(&repo)
        .arg("--yes")
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "init: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let server = serve(&home);
    let (port, token, origin) = (server.port, server.token.clone(), server.origin.clone());
    let get = |path: &str| request(port, &token, &origin, "GET", path, None);
    let (status, body) = get("/api/v1/workspaces").expect("the workspace list");
    assert_eq!(status, 200, "{body}");
    let ws = json_of(&body)["data"][0]["id"]
        .as_str()
        .expect("a workspace")
        .to_owned();

    // Real node ids for the routes that take one, from a search for a common letter.
    let ids: Vec<String> = ["e", "a", "s"]
        .iter()
        .flat_map(|q| {
            let (_, b) = get(&format!("/api/v1/w/{ws}/search?q={q}&limit=20")).unwrap_or_default();
            json_of(&b)["data"]["results"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|r| r["id"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(!ids.is_empty(), "search found nothing to read");
    // Every GET read route in the table; `{id}` takes a real node id where the route reads nodes.
    let paths: Vec<String> = routes()
        .into_iter()
        .filter(|r| r.method == "GET" && matches!(r.kind, Kind::Read))
        .filter(|r| !r.path.contains("/fs/") && !r.path.contains("/ai/"))
        .map(|r| r.path.replace("{ws}", &ws))
        .collect();
    let ids = Arc::new(ids);

    let stop = Arc::new(AtomicBool::new(false));
    let failures: Arc<Mutex<Vec<String>>> = Arc::default();
    // Answers under 500, and of those the 2xx.
    let reads = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
    let events = Arc::new(AtomicU64::new(0));
    let syncs = Arc::new(AtomicU64::new(0));
    let fail = |f: &Arc<Mutex<Vec<String>>>, s: String| {
        let mut f = f.lock().unwrap();
        if f.len() < 20 {
            f.push(s);
        }
    };
    let mut threads = Vec::new();

    for r in 0..READERS {
        let (stop, failures, reads, paths, token, origin) = (
            stop.clone(),
            failures.clone(),
            reads.clone(),
            paths.clone(),
            token.clone(),
            origin.clone(),
        );
        let ids = ids.clone();
        threads.push(std::thread::spawn(move || {
            let mut n = r;
            while !stop.load(Ordering::Relaxed) {
                let path = fill(&paths[n % paths.len()], &ids, n / paths.len());
                match request(port, &token, &origin, "GET", &path, None) {
                    Some((s, _)) if s < 500 => {
                        reads.0.fetch_add(1, Ordering::Relaxed);
                        if (200..300).contains(&s) {
                            reads.1.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Some((s, b)) => fail(
                        &failures,
                        format!(
                            "GET {path}: {s} {}",
                            b.chars().take(200).collect::<String>()
                        ),
                    ),
                    None => fail(&failures, format!("GET {path}: no answer")),
                }
                n += READERS;
            }
        }));
    }

    for _ in 0..STREAMS {
        let (stop, failures, events, token, origin) = (
            stop.clone(),
            failures.clone(),
            events.clone(),
            token.clone(),
            origin.clone(),
        );
        threads.push(std::thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            // A short timeout so the thread sees `stop`; a timeout is not an end of stream.
            s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            write!(
                s,
                "GET /api/v1/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\n\r\n"
            )
            .unwrap();
            let mut lines = BufReader::new(s);
            let mut line = String::new();
            while !stop.load(Ordering::Relaxed) {
                line.clear();
                match lines.read_line(&mut line) {
                    Ok(0) => {
                        fail(&failures, "an event stream ended".into());
                        return;
                    }
                    Ok(_) => {
                        if line.starts_with("event:") || line.starts_with("data:") {
                            events.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(e) => {
                        fail(&failures, format!("an event stream failed: {e}"));
                        return;
                    }
                }
            }
        }));
    }

    {
        let (stop, failures, syncs, token, origin, ws, repo) = (
            stop.clone(),
            failures.clone(),
            syncs.clone(),
            token.clone(),
            origin.clone(),
            ws.clone(),
            repo.clone(),
        );
        threads.push(std::thread::spawn(move || {
            let mut n = 0u64;
            let mut next = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                if Instant::now() < next {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                next = Instant::now()
                    + Duration::from_secs(env_or(
                        "CARTOLINE_SOAK_SYNC_SECONDS",
                        SYNC_EVERY.as_secs(),
                    ));
                n += 1;
                let file = repo.join(format!("soak/s{n}.ts"));
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(
                    &file,
                    format!(
                        "import './s{}';\nexport const s{n} = {n};\n",
                        n.saturating_sub(1)
                    ),
                )
                .unwrap();
                git(&repo, &["add", "-A"]);
                git(&repo, &["commit", "--quiet", "-m", &format!("soak {n}")]);
                let started = request(
                    port,
                    &token,
                    &origin,
                    "POST",
                    &format!("/api/v1/w/{ws}/jobs"),
                    Some(r#"{"kind":"sync"}"#),
                );
                let Some((200, b)) = started else {
                    fail(&failures, format!("starting sync {n}: {started:?}"));
                    continue;
                };
                let Some(id) = json_of(&b)["data"]["id"].as_str().map(str::to_owned) else {
                    fail(&failures, format!("sync {n} gave no job id: {b}"));
                    continue;
                };
                let t = Instant::now();
                loop {
                    let state = request(
                        port,
                        &token,
                        &origin,
                        "GET",
                        &format!("/api/v1/jobs/{id}"),
                        None,
                    )
                    .map(|(_, b)| {
                        json_of(&b)["data"]["state"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned()
                    });
                    match state.as_deref() {
                        Some("done") => {
                            syncs.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                        Some("failed" | "cancelled") | None => {
                            fail(&failures, format!("sync {n} ended {state:?}"));
                            break;
                        }
                        _ if t.elapsed() > Duration::from_secs(600) => {
                            fail(&failures, format!("sync {n} ran past 10 minutes"));
                            break;
                        }
                        _ => std::thread::sleep(Duration::from_millis(250)),
                    }
                }
            }
        }));
    }

    // The sampler: this thread, until the time is up or something failed.
    let pid = server.child.id();
    let started = Instant::now();
    let total = Duration::from_secs_f64(minutes * 60.0);
    let mut samples: Vec<(f64, f64)> = Vec::new();
    let mut split: Vec<Option<(f64, f64)>> = Vec::new();
    let mut huge: Vec<Option<f64>> = Vec::new();
    let mut child = server;
    while started.elapsed() < total {
        if let Ok(Some(status)) = child.child.try_wait() {
            fail(&failures, format!("the server exited: {status}"));
            break;
        }
        match rss_mb(pid) {
            Some(m) => {
                samples.push((started.elapsed().as_secs_f64(), m));
                split.push(rss_split_mb(pid));
                huge.push(anon_huge_mb(pid));
            }
            None => fail(&failures, "no resident memory for the server".into()),
        }
        if !failures.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(SAMPLE_EVERY);
    }
    stop.store(true, Ordering::Relaxed);
    for t in threads {
        let _ = t.join();
    }

    let peak_of = |s: &[(f64, f64)]| s.iter().map(|(_, m)| *m).fold(0.0, f64::max);
    let peak = peak_of(&samples);
    // What the ceiling and the growth check read: the anonymous memory where the OS splits it out
    // (Linux), else all of it. SQLite maps the index into every pooled reader (mmap_size, 256 MB
    // each), and RSS counts the same clean, shared page-cache pages once per mapping: 4 readers
    // on a 4-core runner add a flat ~1 GB that is the OS's to reclaim, not the server's heap.
    let (what, checked): (&str, Vec<(f64, f64)>) = if split.iter().all(Option::is_some) {
        let anon = samples.iter().zip(&split);
        let anon = anon.map(|((t, _), s)| (*t, s.map_or(0.0, |(a, _)| a)));
        ("anonymous memory", anon.collect())
    } else {
        ("resident memory", samples.clone())
    };
    let held = peak_of(&checked);
    let mut bad = failures.lock().unwrap().clone();
    if held > ceiling {
        bad.push(format!(
            "{what} peaked at {held:.0} MB, over the {ceiling:.0} MB ceiling"
        ));
    }
    let flat = growth(&checked);
    if let Some((early, late)) = flat
        && late > early * (1.0 + GROWTH_TOLERANCE)
    {
        bad.push(format!(
            "{what} kept growing: the last fifth peaked at {late:.0} MB, the second fifth at {early:.0} MB (over {:.0}%)",
            GROWTH_TOLERANCE * 100.0
        ));
    }
    let (r, ok, e, s) = (
        reads.0.load(Ordering::Relaxed),
        reads.1.load(Ordering::Relaxed),
        events.load(Ordering::Relaxed),
        syncs.load(Ordering::Relaxed),
    );
    if s == 0 {
        bad.push("no sync finished".into());
    }
    if ok == 0 {
        bad.push("no read answered 2xx".into());
    }
    let summary = format!(
        "| minutes | reads (2xx) | event lines | syncs | peak RSS | peak checked (ceiling) | second fifth / last fifth | result |\n\
         |---|---|---|---|---|---|---|---|\n\
         | {:.1} | {r} ({ok}) | {e} | {s} | {peak:.0} MB | {what}: {held:.0} MB ({ceiling:.0}) | {} | {} |\n",
        started.elapsed().as_secs_f64() / 60.0,
        flat.map_or("n/a".into(), |(a, b)| format!("{a:.0} / {b:.0} MB")),
        if bad.is_empty() {
            "pass".into()
        } else {
            format!("FAIL: {}", bad.join("; "))
        },
    );
    eprintln!("{summary}");
    if let Ok(out) = std::env::var("CARTOLINE_SOAK_OUT") {
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("soak.md"), &summary).unwrap();
        let mb = |v: Option<f64>| v.map_or(String::new(), |v| format!("{v:.1}"));
        let csv: String =
            std::iter::once("seconds,rss_mb,anon_mb,file_mb,anon_huge_mb\n".to_owned())
                .chain(
                    samples
                        .iter()
                        .zip(&split)
                        .zip(&huge)
                        .map(|(((t, m), s), h)| {
                            format!(
                                "{t:.1},{m:.1},{},{},{}\n",
                                mb(s.map(|s| s.0)),
                                mb(s.map(|s| s.1)),
                                mb(*h)
                            )
                        }),
                )
                .collect();
        std::fs::write(out.join("soak.csv"), csv).unwrap();
    }
    drop(child);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn growth_compares_the_second_fifth_with_the_last() {
    let flat: Vec<(f64, f64)> = (0..=100)
        .map(|t| (f64::from(t), if t < 20 { 50.0 } else { 100.0 }))
        .collect();
    assert_eq!(growth(&flat), Some((100.0, 100.0)));
    let leak: Vec<(f64, f64)> = (0..=100)
        .map(|t| (f64::from(t), 100.0 + f64::from(t)))
        .collect();
    let (early, late) = growth(&leak).unwrap();
    assert!(late > early * (1.0 + GROWTH_TOLERANCE));
    assert_eq!(growth(&[]), None);
}
