//! SRV-13's done-when: a commit made while the app is open becomes an `index.changed` event with
//! no user action, and the map read after it has the new data; a cancel leaves the index readable;
//! two sync requests at once make one run.

mod common;

use std::time::{Duration, Instant};

use cartoline_git::fixture::Fixture;
use common::*;

fn post(r: &Running, path: &str, body: &str) -> Reply {
    write(r, "POST", path, Some(body))
}

#[test]
fn a_commit_while_the_app_is_open_becomes_an_event_and_new_data() {
    let r = start();
    let before = get(&r, &format!("/api/v1/w/{}/graph", r.ws)).json();
    let files = before["data"]["nodes"]["name"].as_array().unwrap().len();
    let mut ev = Events::open(&r);
    let first = ev.wait("freshness", 10);
    assert_eq!(first["ws"], r.ws.as_str());
    assert_eq!(first["freshness"]["state"], "current");

    // Re-running `git init` on the fixture repo only reattaches to it.
    let mut f = Fixture::init(&r.data.parent().unwrap().join("repo"));
    f.set_clock(1_700_000_000);
    f.write("src/d.ts", "import { b } from './b';\n");
    f.commit("three");

    // No request from here on: the ticker sees the repo behind and syncs in the background.
    let started = ev.wait("job.started", 30);
    assert_eq!(started["by"], "background");
    assert_eq!(started["kind"], "sync");
    let finished = ev.wait("job.finished", 60);
    assert_eq!(finished["ok"], true, "{finished}");
    let changed = ev.wait("index.changed", 30);
    assert_eq!(changed["ws"], r.ws.as_str());
    let after = get(&r, &format!("/api/v1/w/{}/graph", r.ws));
    assert_eq!(
        after.headers["cartoline-generation"],
        changed["generation"].to_string()
    );
    let now = after.json()["data"]["nodes"]["name"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(now, files + 1, "src/d.ts is on the map");
}

#[test]
fn two_requests_make_one_run_and_a_cancel_keeps_the_index_readable() {
    let r = start();
    let path = format!("/api/v1/w/{}/jobs", r.ws);
    let a = post(&r, &path, r#"{"kind":"rebuild","repo":null}"#);
    let b = post(&r, &path, r#"{"kind":"rebuild","repo":null}"#);
    assert_eq!(a.status, 200, "{}", a.body);
    let id = a.json()["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        b.json()["data"]["id"],
        id.as_str(),
        "the running job, not a second"
    );

    let cancel = write(&r, "DELETE", &format!("/api/v1/jobs/{id}"), None);
    assert_eq!(cancel.status, 200, "{}", cancel.body);
    let t = Instant::now();
    let state = loop {
        let j = get(&r, &format!("/api/v1/jobs/{id}")).json();
        let s = j["data"]["state"].as_str().unwrap().to_owned();
        if s != "running" || t.elapsed() > Duration::from_secs(60) {
            break s;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(state, "cancelled");
    let read = get(&r, &format!("/api/v1/w/{}/graph", r.ws));
    assert_eq!(read.status, 200, "the previous index is still readable");

    // Only a sync or a rebuild can be started.
    let bad = post(&r, &path, r#"{"kind":"shell","repo":null}"#);
    assert_eq!((bad.status, bad.code().as_str()), (400, "bad_request"));
    let extra = post(&r, &path, r#"{"kind":"sync","repo":null,"cmd":"rm"}"#);
    assert_eq!((extra.status, extra.code().as_str()), (400, "bad_request"));
}

/// The server's own reader pool keeps connections to the index open between requests, and Windows
/// can't replace a file that is open. A rebuild closes this process's idle readers before it swaps
/// the new file in, so it goes in while the app is open and reading, on every OS.
#[test]
fn a_rebuild_goes_in_while_the_server_holds_readers_open() {
    let r = start();
    let graph = format!("/api/v1/w/{}/graph", r.ws);
    let before = get(&r, &graph);
    assert_eq!(before.status, 200, "{}", before.body);
    let generation: u64 = before.headers["cartoline-generation"].parse().unwrap();
    // A stream keeps the ticker reading the index every second while the rebuild runs.
    let mut ev = Events::open(&r);
    ev.wait("freshness", 10);
    let job = post(
        &r,
        &format!("/api/v1/w/{}/jobs", r.ws),
        r#"{"kind":"rebuild","repo":null}"#,
    );
    assert_eq!(job.status, 200, "{}", job.body);
    let id = job.json()["data"]["id"].as_str().unwrap().to_owned();
    let t = Instant::now();
    let done = loop {
        let j = get(&r, &format!("/api/v1/jobs/{id}")).json();
        if j["data"]["state"] != "running" && j["data"]["state"] != "queued" {
            break j;
        }
        assert!(t.elapsed() < Duration::from_secs(120), "{j}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(done["data"]["state"], "done", "{done}");
    let after = get(&r, &graph);
    assert_eq!(after.status, 200, "{}", after.body);
    let now: u64 = after.headers["cartoline-generation"].parse().unwrap();
    assert!(
        now > generation,
        "the rebuilt file is read: {generation} -> {now}"
    );
}

#[test]
fn at_most_16_streams() {
    let r = start();
    let open: Vec<Events> = (0..16).map(|_| Events::open(&r)).collect();
    let p = r.info.port;
    let seventeenth = raw(
        p,
        &format!(
            "GET /api/v1/events HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nAuthorization: Bearer {}",
            r.info.token
        ),
    );
    assert_eq!(
        (seventeenth.status, seventeenth.code().as_str()),
        (429, "too_many_requests")
    );
    drop(open);
}

#[test]
fn a_failed_index_says_why_and_what_to_run() {
    let r = start();
    // A sync killed part way: the index says syncing, but nobody holds the writer lock.
    let index = r
        .data
        .join("workspaces")
        .join(&r.ws)
        .join("index.cartoline");
    let c = cartoline_store::rusqlite::Connection::open(&index).unwrap();
    c.execute("UPDATE meta SET value = 'syncing' WHERE key = 'state'", [])
        .unwrap();
    drop(c);
    // Past the freshness check's 1 s memo.
    std::thread::sleep(Duration::from_millis(1100));
    let f = get(&r, &format!("/api/v1/w/{}/freshness", r.ws)).json();
    assert_eq!(f["data"]["state"], "failed", "{f}");
    let action = f["data"]["error"]["try"].as_str().unwrap_or_default();
    assert!(action.contains("cartoline sync"), "{f}");
    assert!(f["data"]["error"]["why"].as_str().is_some(), "{f}");
}

#[test]
fn a_damaged_index_answers_with_its_own_code() {
    let r = start();
    let index = r
        .data
        .join("workspaces")
        .join(&r.ws)
        .join("index.cartoline");
    for ext in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", index.display()));
    }
    std::fs::write(&index, vec![0u8; 4096]).unwrap();
    let g = get(&r, &format!("/api/v1/w/{}/graph", r.ws));
    assert_eq!(g.status, 503, "{}", g.body);
    assert_eq!(g.code(), "index_damaged", "{}", g.body);
}

#[test]
fn the_ticker_s_first_look_sends_what_it_sees() {
    let r = start();
    let mut ev = Events::open(&r);
    let connect = ev.wait("freshness", 10);
    assert_eq!(connect["ws"], r.ws.as_str());
    // A sync that ends between the connect and the first tick changes the state the tab was sent;
    // the first tick sends what it sees rather than only recording it.
    let tick = ev.wait("freshness", 5);
    assert_eq!(tick["ws"], r.ws.as_str());
}

#[test]
fn rewritten_history_syncs_in_the_background() {
    let r = start();
    let mut ev = Events::open(&r);
    assert_eq!(ev.wait("freshness", 10)["freshness"]["state"], "current");
    // The indexed tip ("two") is no longer on the branch: history was rewritten, in one ref update.
    let mut f = Fixture::init(&r.data.parent().unwrap().join("repo"));
    f.set_clock(1_700_000_000);
    let one = f.git(&["rev-parse", "HEAD~1"]);
    f.write("src/e.ts", "export const e = 1;\n");
    f.commit_with_parents("two, again", &[&one]);
    let started = ev.wait("job.started", 30);
    assert_eq!(started["by"], "background");
    let finished = ev.wait("job.finished", 60);
    assert_eq!(finished["ok"], true, "{finished}");
    // The freshness check is memoised for 1 s, so the ticker reports current within a tick or two.
    let t = Instant::now();
    while ev.wait("freshness", 30)["freshness"]["state"] != "current" {
        assert!(t.elapsed() < Duration::from_secs(30), "never current again");
    }
}

/// FE-16's done-when, server half: a sync from the CLI becomes an unread `activity.new` row on
/// every open stream, and marking it read on one stream reaches the others.
#[test]
fn a_cli_sync_raises_activity_and_read_state_is_shared() {
    let r = start();
    // Only the CLI syncs here: no background sync may take the commit first.
    std::fs::write(r.data.join("config.toml"), "auto_sync = \"never\"\n").unwrap();
    let (mut a, mut b) = (Events::open(&r), Events::open(&r));
    a.wait("freshness", 10);
    b.wait("freshness", 10);
    // The ticker's first look has passed: rows already there aren't announced again.
    std::thread::sleep(Duration::from_millis(1500));
    let mut f = Fixture::init(&r.data.parent().unwrap().join("repo"));
    f.set_clock(1_700_000_000);
    f.author.0 = "Tom Ellery".into();
    f.write("src/d.ts", "export const d = 1;\n");
    f.commit("three");
    // `cartoline sync`, in this process: the sync, then its activity rows.
    sync(&r.data, &r.ws);
    cartoline_server::activity::after_cli_sync(&r.data, &r.ws);
    let row = a.wait("activity.new", 30);
    assert_eq!(b.wait("activity.new", 30), row, "every stream gets the row");
    assert_eq!(row["kind"], "sync", "{row}");
    assert_eq!(row["unread"], true);
    assert!(
        row["text"]
            .as_str()
            .unwrap()
            .ends_with("· 1 commit by Tom Ellery"),
        "{row}"
    );
    assert!(
        row["detail"]
            .as_str()
            .unwrap()
            .starts_with("Indexed from the CLI · cartoline "),
        "{row}"
    );

    let list = get(&r, "/api/v1/activity").json();
    assert_eq!(list["data"][0]["id"], row["id"], "{list}");
    let read = write(
        &r,
        "POST",
        "/api/v1/activity/read",
        Some(&format!(r#"{{"ids":[{}]}}"#, row["id"])),
    );
    assert_eq!(read.status, 204, "{}", read.body);
    assert_eq!(b.wait("activity.read", 10)["ids"][0], row["id"]);
    let list = get(&r, "/api/v1/activity").json();
    assert_eq!(list["data"][0]["unread"], false, "{list}");
}
