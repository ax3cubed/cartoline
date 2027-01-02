//! SRV-08's code viewer over a real server: `/source` pages through a blob with its line headers
//! and caps, `/diff` answers added, modified, deleted, moved, binary, LFS and oversized files, and
//! `…/commits/{sha}/files` and `…/nodes/{id}/versions` list what changed, paged. Every JSON body is
//! checked against the generated schema.

mod common;

use cartoline_git::fixture::Fixture;
use common::*;
use serde_json::Value;

const LONG: usize = 6_000;

struct Shas {
    one: String,
    two: String,
    three: String,
    other: String,
}

fn long(edited: bool) -> String {
    (1..=LONG)
        .map(|i| {
            if edited && i % 2 == 0 {
                format!("line {i} edited\n")
            } else {
                format!("line {i}\n")
            }
        })
        .collect()
}

fn old_ts() -> String {
    (1..=20)
        .map(|i| format!("export const v{i} = {i};\n"))
        .collect()
}

/// Two repos (`app` and `other`) in one workspace; `app` has three commits with every kind of
/// change, `other` one.
fn server() -> (Running, Shas) {
    let d = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let acme = root.join("acme");
    let mut f = Fixture::init(&acme.join("app"));
    f.write("package.json", r#"{"name":"app","private":true}"#);
    f.write("src/long.ts", &long(false));
    f.write("src/keep.ts", "a\nb\nc\n");
    f.write("src/gone.ts", "bye\n");
    f.write("src/old.ts", &old_ts());
    f.write(
        "src/same.ts",
        "export const same = 1;\nexport const more = 2;\n",
    );
    f.write("src/empty.ts", "");
    f.write("src/nonl.ts", "a\nb");
    f.write("src/wide.ts", &format!("{}\nafter\n", "é".repeat(40_000)));
    f.write_bytes("src/data.ts", b"\x00\x01\x02binary");
    f.write(
        "src/pointer.ts",
        "version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 12\n",
    );
    f.write("src/huge.ts", &"x\n".repeat((8 << 20) / 2 + 10));
    let one = f.commit("one");
    f.write("src/keep.ts", "a\nB\nc\n");
    f.remove("src/gone.ts");
    f.remove("src/old.ts");
    f.write("src/new.ts", &old_ts().replace("v3 = 3", "v3 = 33"));
    f.remove("src/same.ts");
    f.write(
        "src/moved.ts",
        "export const same = 1;\nexport const more = 2;\n",
    );
    f.write("src/added.ts", "x\ny\n");
    f.write_bytes("src/data.ts", b"\x00\x01\x03binary!");
    let two = f.commit("two");
    f.write("src/keep.ts", "a\nB\nc\nd\n");
    f.write("src/long.ts", &long(true));
    let three = f.commit("three");
    let mut o = Fixture::init(&acme.join("other"));
    o.write("src/o.ts", "o\n");
    let other = o.commit("o");
    std::fs::write(
        acme.join("acme.code-workspace"),
        r#"{ "folders": [ { "path": "app" }, { "path": "other" } ] }"#,
    )
    .unwrap();
    let data = root.join("data");
    let ws = register(&data, &acme);
    let shas = Shas {
        one,
        two,
        three,
        other,
    };
    (start_in(d, data, ws), shas)
}

fn w(r: &Running, tail: &str) -> String {
    format!("/api/v1/w/{}/{tail}", r.ws)
}

/// The body, checked against the route's 200 schema.
fn json(r: &Running, row: &str, tail: &str) -> Value {
    let reply = get(r, &w(r, tail));
    assert_eq!(reply.status, 200, "{tail}: {}", reply.body);
    let api = openapi();
    let schema =
        &api["paths"][row]["get"]["responses"]["200"]["content"]["application/json"]["schema"];
    assert!(schema.is_object(), "{row} has no 200 schema");
    let v = reply.json();
    validate(&api, schema, &v, tail).unwrap_or_else(|e| panic!("{e}"));
    v
}

fn diff(r: &Running, q: &str) -> Value {
    json(r, "/api/v1/w/{ws}/diff", &format!("diff?{q}"))["data"].clone()
}

fn lines(d: &Value) -> Vec<String> {
    d["hunks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|h| h["lines"].as_array().unwrap().iter())
        .map(|l| l.as_str().unwrap().to_owned())
        .collect()
}

fn source(r: &Running, q: &str) -> Reply {
    get(r, &w(r, &format!("source?{q}")))
}

#[test]
fn source_pages_concatenate_to_the_blob() {
    let (r, s) = server();
    let mut joined = String::new();
    let mut a = 1;
    loop {
        let reply = source(
            &r,
            &format!(
                "node=app/src/long.ts&commit={}&lines={a}-{}",
                s.one,
                a + 399
            ),
        );
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.headers["cartoline-total-lines"], LONG.to_string());
        assert_eq!(
            reply.headers["cartoline-commit"], s.one,
            "the commit it resolved to"
        );
        assert_eq!(reply.headers["content-type"], "text/plain; charset=utf-8");
        let win = &reply.headers["cartoline-lines"];
        if win == "0-0" {
            assert!(reply.body.is_empty());
            break;
        }
        let (x, y) = win.split_once('-').unwrap();
        assert_eq!(x.parse::<usize>().unwrap(), a);
        joined.push_str(&reply.body);
        a = y.parse::<usize>().unwrap() + 1;
    }
    assert_eq!(joined, long(false));
    // No lines: the first page.
    let first = source(&r, &format!("node=app/src/long.ts&commit={}", s.one));
    assert_eq!(first.headers["cartoline-lines"], "1-400");
}

#[test]
fn source_caps_lines_and_bytes_and_clips_a_long_line() {
    let (r, s) = server();
    let many = source(
        &r,
        &format!("node=app/src/long.ts&commit={}&lines=1-1000", s.one),
    );
    assert_eq!(many.headers["cartoline-lines"], "1-400");
    assert_eq!(many.headers["cartoline-truncated"], "lines");
    assert_eq!(many.body.lines().count(), 400);
    let wide = source(
        &r,
        &format!("node=app/src/wide.ts&commit={}&lines=1-2", s.one),
    );
    assert_eq!(wide.status, 200);
    assert_eq!(wide.headers["cartoline-lines"], "1-1");
    assert_eq!(wide.headers["cartoline-truncated"], "line");
    assert!(wide.body.len() <= 64 * 1024);
    assert!(wide.body.chars().all(|c| c == 'é'), "cut on a character");
    let next = source(
        &r,
        &format!("node=app/src/wide.ts&commit={}&lines=2-3", s.one),
    );
    assert_eq!(next.body, "after\n");
    assert!(!next.headers.contains_key("cartoline-truncated"));
}

#[test]
fn source_empty_and_no_trailing_newline() {
    let (r, s) = server();
    let e = source(&r, &format!("node=app/src/empty.ts&commit={}", s.one));
    assert_eq!(e.status, 200, "{}", e.body);
    assert_eq!(
        (
            e.headers["cartoline-lines"].as_str(),
            e.headers["cartoline-total-lines"].as_str()
        ),
        ("0-0", "0")
    );
    let n = source(&r, &format!("node=app/src/nonl.ts&commit={}", s.one));
    assert_eq!(n.body, "a\nb");
    assert_eq!(n.headers["cartoline-total-lines"], "2");
    let past = source(
        &r,
        &format!("node=app/src/nonl.ts&commit={}&lines=9-12", s.one),
    );
    assert_eq!(
        (past.status, past.headers["cartoline-lines"].as_str()),
        (200, "0-0")
    );
}

#[test]
fn source_refuses_binary_lfs_and_over_8mb() {
    let (r, s) = server();
    for (path, what) in [
        ("app/src/data.ts", "binary"),
        ("app/src/pointer.ts", "LFS"),
        ("app/src/huge.ts", "too large"),
    ] {
        let reply = source(&r, &format!("node={path}&commit={}", s.one));
        assert_eq!(reply.status, 400, "{path}: {}", reply.body);
        assert!(reply.body.contains(what), "{path}: {}", reply.body);
    }
}

#[test]
fn diffs_of_added_modified_deleted_and_moved_files() {
    let (r, s) = server();
    let add = diff(&r, &format!("node=app/src/added.ts&commit={}", s.two));
    assert_eq!(add["status"], "added", "{add}");
    assert!(add["old"].is_null());
    assert_eq!(lines(&add), ["+x", "+y"]);
    assert_eq!(
        (add["added"].as_u64(), add["removed"].as_u64()),
        (Some(2), Some(0))
    );

    // A deleted file doesn't resolve by path at the commit that deleted it: by id, from the list.
    let files = json(
        &r,
        "/api/v1/w/{ws}/commits/{sha}/files",
        &format!("commits/{}/files?limit=200", s.two),
    );
    let gone = files["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["change"] == "deleted")
        .unwrap()["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let del = diff(&r, &format!("node={gone}&commit={}", s.two));
    assert_eq!(del["status"], "deleted", "{del}");
    assert_eq!(lines(&del), ["-bye"]);
    assert!(del["new"].is_null());

    let m = diff(&r, &format!("node=app/src/keep.ts&commit={}", s.two));
    assert_eq!(m["status"], "modified");
    assert_eq!(lines(&m), [" a", "-b", "+B", " c"]);
    // With no context, each group is one stored hunk: the viewer and the index agree.
    let zero = diff(
        &r,
        &format!("node=app/src/keep.ts&commit={}&context=0", s.two),
    );
    let stored = json(
        &r,
        "/api/v1/w/{ws}/commits/{sha}/symbols",
        &format!("commits/{}/symbols", s.two),
    );
    let keep = stored["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "app/src/keep.ts")
        .unwrap();
    let ranges = |v: &Value| -> Vec<[u64; 4]> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|h| {
                ["old_start", "old_len", "new_start", "new_len"].map(|k| h[k].as_u64().unwrap())
            })
            .collect()
    };
    assert_eq!(ranges(&zero["hunks"]), ranges(&keep["hunks"]));

    let mv = diff(&r, &format!("node=app/src/new.ts&commit={}", s.two));
    assert_eq!(mv["status"], "renamed", "{mv}");
    assert_eq!(mv["old"]["path"], "app/src/old.ts");
    assert_eq!(mv["new"]["path"], "app/src/new.ts");
    assert!(mv["similarity"].as_u64().unwrap() >= 50);
    assert_eq!(lines(&mv).iter().filter(|l| l.starts_with('+')).count(), 1);

    let exact = diff(&r, &format!("node=app/src/moved.ts&commit={}", s.two));
    assert_eq!(exact["status"], "renamed", "{exact}");
    assert_eq!(exact["old"]["path"], "app/src/same.ts");
    assert!(exact["hunks"].as_array().unwrap().is_empty());
    assert!(exact["new_total"].is_null(), "an exact move reads no blob");

    let same = diff(&r, &format!("node=app/src/gone.ts&commit={}", s.one));
    assert_eq!(same["status"], "added");
    let un = diff(&r, &format!("node=app/src/added.ts&commit={}", s.three));
    assert_eq!(un["status"], "unchanged");
    assert_eq!(un["last_change"]["sha"], s.two.as_str());
}

#[test]
fn diff_binary_lfs_and_too_large_are_statuses() {
    let (r, s) = server();
    let b = diff(&r, &format!("node=app/src/data.ts&commit={}", s.two));
    assert_eq!(b["status"], "binary", "{b}");
    assert!(b["hunks"].as_array().unwrap().is_empty());
    let l = diff(&r, &format!("node=app/src/pointer.ts&commit={}", s.one));
    assert_eq!(l["status"], "lfs");
    let t = diff(&r, &format!("node=app/src/huge.ts&commit={}", s.one));
    assert_eq!(t["status"], "too_large");
}

#[test]
fn diff_against_a_base_and_the_refusals() {
    let (r, s) = server();
    let d = diff(
        &r,
        &format!("node=app/src/keep.ts&commit={}&base={}", s.three, s.one),
    );
    assert_eq!(d["status"], "modified");
    assert_eq!(lines(&d), [" a", "-b", "+B", " c", "+d"]);
    assert_eq!(d["old"]["commit"]["sha"], s.one.as_str());
    let other = get(
        &r,
        &w(
            &r,
            &format!(
                "diff?node=app/src/keep.ts&commit={}&base={}",
                s.three, s.other
            ),
        ),
    );
    assert_eq!(other.status, 400, "{}", other.body);
    let ctx = get(
        &r,
        &w(
            &r,
            &format!("diff?node=app/src/keep.ts&commit={}&context=11", s.two),
        ),
    );
    assert_eq!(ctx.status, 400);
    let missing = get(&r, &w(&r, "diff?node=app/src/keep.ts&commit=deadbeefdead"));
    assert_eq!(missing.status, 404, "{}", missing.body);
    let kids = get(&r, &w(&r, "nodes/workspace/children")).json();
    let service = kids["data"][0]["id"].as_str().unwrap().to_owned();
    let folder = get(&r, &w(&r, &format!("diff?node={service}&commit={}", s.two)));
    assert_eq!(folder.status, 400, "{}", folder.body);
}

#[test]
fn diff_pages_join_by_cursor() {
    let (r, s) = server();
    let mut all = Vec::new();
    let mut cursor = String::new();
    let mut pages = 0;
    loop {
        let d = diff(
            &r,
            &format!("node=app/src/long.ts&commit={}&context=0{cursor}", s.three),
        );
        assert_eq!(
            (d["added"].as_u64(), d["removed"].as_u64()),
            (Some(3000), Some(3000))
        );
        let page = lines(&d);
        assert!(page.len() <= 5_000);
        all.extend(page);
        pages += 1;
        match d["next_cursor"].as_str() {
            Some(c) => cursor = format!("&cursor={c}"),
            None => break,
        }
    }
    assert!(pages > 1);
    assert_eq!(all.len(), 6_000);
    for pair in all.chunks(2) {
        let n: usize = pair[0].trim_start_matches("-line ").parse().unwrap();
        assert_eq!(pair[1], format!("+line {n} edited"));
    }
}

#[test]
fn commit_files_list_binary_and_moved_files_and_page() {
    let (r, s) = server();
    let mut rows: Vec<Value> = Vec::new();
    let mut cursor = String::new();
    loop {
        let v = json(
            &r,
            "/api/v1/w/{ws}/commits/{sha}/files",
            &format!("commits/{}/files?limit=2{cursor}", s.two),
        );
        let page = v["data"].as_array().unwrap();
        assert!(page.len() <= 2);
        rows.extend(page.iter().cloned());
        match v["next_cursor"].as_str() {
            Some(c) => cursor = format!("&cursor={c}"),
            None => break,
        }
    }
    let by = |p: &str| {
        rows.iter()
            .find(|f| f["path"] == p)
            .unwrap_or_else(|| panic!("{p}: {rows:?}"))
    };
    assert_eq!(by("app/src/data.ts")["change"], "modified");
    assert!(
        by("app/src/data.ts")["added"].is_null(),
        "binary has no hunks"
    );
    assert_eq!(by("app/src/new.ts")["change"], "renamed");
    assert_eq!(by("app/src/new.ts")["old_path"], "app/src/old.ts");
    assert_eq!(by("app/src/moved.ts")["change"], "renamed");
    assert_eq!(by("app/src/added.ts")["change"], "added");
    assert_eq!(by("app/src/gone.ts")["change"], "deleted");
    let keep = by("app/src/keep.ts");
    assert_eq!(
        (keep["added"].as_u64(), keep["removed"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(rows.len(), 6, "{rows:?}");
}

#[test]
fn versions_are_newest_first_with_the_delete_and_page() {
    let (r, s) = server();
    let node = |p: &str| {
        let v = get(
            &r,
            &w(
                &r,
                &format!("nodes/{}", p.replace('/', "%2F").replace(':', "%3A")),
            ),
        );
        assert_eq!(v.status, 200, "{p}: {}", v.body);
        v.json()["data"]["node"]["id"].as_str().unwrap().to_owned()
    };
    let keep = node("app:src/keep.ts");
    let v = json(
        &r,
        "/api/v1/w/{ws}/nodes/{id}/versions",
        &format!("nodes/{keep}/versions"),
    );
    let shas: Vec<&str> = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["commit"]["sha"].as_str().unwrap())
        .collect();
    assert_eq!(shas, [s.three.as_str(), s.two.as_str(), s.one.as_str()]);
    assert_eq!(v["data"][2]["change"], "added");
    assert_eq!(v["data"][0]["added"], 1);
    let first = json(
        &r,
        "/api/v1/w/{ws}/nodes/{id}/versions",
        &format!("nodes/{keep}/versions?limit=1"),
    );
    assert_eq!(first["data"].as_array().unwrap().len(), 1);
    assert_eq!(first["next_cursor"], "o1");

    let files = json(
        &r,
        "/api/v1/w/{ws}/commits/{sha}/files",
        &format!("commits/{}/files", s.two),
    );
    let gone = files["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["change"] == "deleted")
        .unwrap()["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let g = json(
        &r,
        "/api/v1/w/{ws}/nodes/{id}/versions",
        &format!("nodes/{gone}/versions"),
    );
    let changes: Vec<&str> = g["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["change"].as_str().unwrap())
        .collect();
    assert_eq!(changes, ["deleted", "added"]);
}
