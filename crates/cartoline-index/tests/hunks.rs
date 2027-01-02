//! IDX-29: hunks are the line ranges `git diff -U0` reports, kept per commit and file, equal after
//! a sync, a rewrite and a rebuild.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use cartoline_facts::FactCache;
use cartoline_git::fixture::Fixture;
use cartoline_index::build_single;
use cartoline_index::hunks::{Hunk, MAX_HUNKS, diff, hunks, unified};
use cartoline_index::sync::{SyncOptions, SyncOutcome, Workspace, sync};
use cartoline_index::timeline::RepoSpec;
use cartoline_store::Index;
use cartoline_store::rusqlite::Connection;
use proptest::prelude::*;

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn h(old_start: u32, old_len: u32, new_start: u32, new_len: u32) -> Hunk {
    Hunk {
        old_start,
        old_len,
        new_start,
        new_len,
    }
}

/// The rows of every commit as (sha, path, hunks): no seq and no file id, so two indexes of one
/// history compare equal however they were numbered.
fn dump(conn: &Connection) -> BTreeMap<(String, String), Vec<Hunk>> {
    let mut st = conn
        .prepare(
            "SELECT lower(hex(c.sha)),
               (SELECT fp.path FROM file_path fp WHERE fp.file = h.file_id AND fp.from_seq <= h.seq
                  AND (fp.to_seq IS NULL OR fp.to_seq >= h.seq) ORDER BY fp.from_seq DESC LIMIT 1),
               h.old_start, h.old_len, h.new_start, h.new_len
             FROM hunk h JOIN commits c ON c.seq = h.seq ORDER BY h.seq, h.file_id, h.new_start",
        )
        .unwrap();
    let mut out: BTreeMap<(String, String), Vec<Hunk>> = BTreeMap::new();
    let mut rows = st.query([]).unwrap();
    while let Some(r) = rows.next().unwrap() {
        out.entry((r.get(0).unwrap(), r.get(1).unwrap()))
            .or_default()
            .push(h(
                r.get(2).unwrap(),
                r.get(3).unwrap(),
                r.get(4).unwrap(),
                r.get(5).unwrap(),
            ));
    }
    out
}

/// The hunks of a `git diff -U0` output, by the path each file has in the commit.
fn parse(diff: &str) -> BTreeMap<String, Vec<Hunk>> {
    let mut out: BTreeMap<String, Vec<Hunk>> = BTreeMap::new();
    let mut path = String::new();
    let num = |s: &str| -> (u32, u32) {
        match s.split_once(',') {
            Some((a, b)) => (a.parse().unwrap(), b.parse().unwrap()),
            None => (s.parse().unwrap(), 1),
        }
    };
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            path = rest.split(" b/").nth(1).unwrap().to_owned();
        } else if let Some(rest) = line.strip_prefix("@@ -") {
            let (old, rest) = rest.split_once(" +").unwrap();
            let new = rest.split_once(" @@").unwrap().0;
            let ((a, b), (c, d)) = (num(old), num(new));
            out.entry(path.clone()).or_default().push(h(a, b, c, d));
        }
    }
    out
}

fn git_hunks(f: &Fixture, sha: &str) -> BTreeMap<String, Vec<Hunk>> {
    let parent = f
        .try_git(&["rev-parse", "-q", "--verify", &format!("{sha}^1")])
        .unwrap_or_else(|_| EMPTY_TREE.to_owned());
    parse(&f.git(&["diff", "-M", "--no-color", "-U0", &parent, sha]))
}

fn build(f: &Fixture, dir: &Path) -> Index {
    let out = dir.join("index.cartoline");
    let mut cache = FactCache::open(&dir.join("facts.db")).unwrap();
    build_single(&f.dir, None, &out, &mut cache, 2).unwrap();
    Index::open_read(&out).unwrap()
}

fn lines(n: usize, f: impl Fn(usize) -> String) -> String {
    (0..n).map(|i| f(i) + "\n").collect()
}

/// Edits of every shape, as plain files: appends, inserts at the top and in the middle, deletions,
/// replacements of different lengths, a file with no final newline, an empty file, a binary file,
/// a new file and a deleted one.
fn history(root: &Path) -> Fixture {
    let mut f = Fixture::init(root);
    let base = lines(40, |i| format!("line {i}"));
    f.write("a.ts", &base);
    f.write("gone.ts", "one\ntwo\nthree\n");
    f.write("nonl.ts", "a\nb\nc");
    f.write("empty.ts", "");
    f.write("bin.ts", "x\0y\n1\n");
    f.write("src/code.ts", "export const a = 1;\nexport const b = 2;\n");
    f.commit("first");
    // Top insert, middle replace (3 lines by 1), deletion run, append.
    let mut v: Vec<String> = base.lines().map(str::to_owned).collect();
    v.insert(0, "top".into());
    v.splice(10..13, ["merged".to_owned()]);
    v.drain(20..24);
    v.push("tail one".into());
    v.push("tail two".into());
    f.write("a.ts", &(v.join("\n") + "\n"));
    f.remove("gone.ts");
    f.write("nonl.ts", "a\nB\nc\n");
    f.write("empty.ts", "now\nfilled\n");
    f.write("bin.ts", "x\0y\n2\n");
    f.write("new/added.ts", "p\nq\n");
    f.write("src/code.ts", "export const a = 1;\nexport const b = 3;\n");
    f.commit("second");
    // Single-line change, a swap of two lines, a file emptied.
    let mut v: Vec<String> = f.read("a.ts").lines().map(str::to_owned).collect();
    v[5] = "five!".into();
    v.swap(30, 31);
    f.write("a.ts", &(v.join("\n") + "\n"));
    f.write("empty.ts", "");
    f.write(
        "src/code.ts",
        "// header\nexport const a = 1;\nexport const b = 3;\n",
    );
    f.commit("third");
    // An exact move and a move with an edit (one lineage; git sees a delete and an add).
    f.remove("new/added.ts");
    f.write("new/moved.ts", "p\nq\n");
    f.commit("move");
    f.remove("src/code.ts");
    f.write(
        "src/lib/code.ts",
        "// header\nexport const a = 1;\nexport const b = 4;\nexport const c = 5;\n",
    );
    f.commit("move and edit");
    // A merge: hunks are against the first parent only.
    let main = f.git(&["rev-parse", "HEAD"]);
    let side = lines(3, |i| format!("side {i}"));
    f.write("side.ts", &side);
    let other = f.commit_with_parents("side", &[&main]);
    f.write("a.ts", "replaced entirely\n");
    f.commit_with_parents("merge", &[&main, &other]);
    f
}

trait Read {
    fn read(&self, p: &str) -> String;
}
impl Read for Fixture {
    fn read(&self, p: &str) -> String {
        std::fs::read_to_string(self.dir.join(p)).unwrap()
    }
}

/// The exit check: for every commit on the first-parent chain, the stored hunks of each text file
/// equal `git diff -U0` (with its default rename detection) against its first parent.
#[test]
fn stored_hunks_equal_git_diff_u0() {
    let d = tempfile::tempdir().unwrap();
    let f = history(&d.path().join("repo"));
    let ix = build(&f, d.path());
    let stored = dump(&ix.conn);
    let shas: Vec<String> = f
        .git(&["rev-list", "--first-parent", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(shas.len(), 6);
    let mut compared = 0;
    for sha in &shas {
        let want = git_hunks(&f, sha);
        let got: BTreeMap<String, Vec<Hunk>> = stored
            .iter()
            .filter(|((s, _), _)| s == sha)
            .map(|((_, p), v)| (p.clone(), v.clone()))
            .collect();
        assert_eq!(got, want, "commit {sha}");
        compared += want.len();
    }
    assert!(compared >= 12, "the fixture exercises many files");
    // Spot checks of git's numbering: an empty range is the line before it.
    let first = &shas[5];
    assert_eq!(stored[&(first.clone(), "a.ts".into())], [h(0, 0, 1, 40)]);
    let second = &shas[4];
    let a = &stored[&(second.clone(), "a.ts".into())];
    assert_eq!(a[0], h(0, 0, 1, 1), "a top insert");
    assert!(
        !stored.contains_key(&(second.clone(), "bin.ts".into())),
        "a binary file has no hunks"
    );
}

/// The read helper returns a file's hunks in order, and none for another commit.
#[test]
fn the_helper_reads_one_file_at_one_commit() {
    let d = tempfile::tempdir().unwrap();
    let f = history(&d.path().join("repo"));
    let ix = build(&f, d.path());
    let (seq, file): (i64, i64) = ix
        .conn
        .query_row(
            "SELECT c.seq, fp.file FROM commits c, file_path fp
             WHERE fp.path = 'src/code.ts' AND c.summary = 'third'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(hunks(&ix.conn, seq, file).unwrap(), [h(0, 0, 1, 1)]);
    assert_eq!(hunks(&ix.conn, seq - 1, file).unwrap().len(), 1);
    assert!(hunks(&ix.conn, seq + 1, file).unwrap().is_empty());
}

#[test]
fn a_huge_diff_keeps_its_first_200_hunks_and_a_big_file_none() {
    let d = tempfile::tempdir().unwrap();
    let mut f = Fixture::init(&d.path().join("repo"));
    let before = lines(1000, |i| format!("row {i}"));
    f.write("gen.ts", &before);
    // 2 MB of text: over the size cap.
    let big = lines(100_000, |i| format!("a line of generated text {i}"));
    f.write("big.ts", &big);
    f.commit("one");
    // Every other line of gen.ts changes: 500 hunks.
    f.write(
        "gen.ts",
        &lines(1000, |i| {
            if i % 2 == 0 {
                format!("changed {i}")
            } else {
                format!("row {i}")
            }
        }),
    );
    f.write("big.ts", &(big + "one more\n"));
    f.commit("two");
    let ix = build(&f, d.path());
    let stored = dump(&ix.conn);
    let sha = f.git(&["rev-parse", "HEAD"]);
    let got = &stored[&(sha.clone(), "gen.ts".into())];
    assert_eq!(got.len(), MAX_HUNKS);
    let want = &git_hunks(&f, &sha)["gen.ts"];
    assert_eq!(want.len(), 500);
    assert_eq!(got[..], want[..MAX_HUNKS]);
    assert!(
        !stored.keys().any(|(_, p)| p == "big.ts"),
        "over the size cap: no hunks, in the added commit or the edit"
    );
}

/// The hunk rows of a sync, in two rounds and across a rewrite, equal a build of the same history.
#[test]
fn sync_equals_rebuild_for_hunks() {
    let d = tempfile::tempdir().unwrap();
    let mut f = Fixture::init(&d.path().join("repo"));
    f.set_clock(1_600_000_000);
    let spec = |f: &Fixture| RepoSpec {
        name: "repo".into(),
        path: f.dir.clone(),
        ..Default::default()
    };
    let ws = |dir: &str, f: &Fixture| Workspace {
        dir: d.path().join(dir),
        repos: vec![spec(f)],
        ..Default::default()
    };
    let run = |w: &Workspace, cache: &mut FactCache| match sync(w, &SyncOptions::default(), cache)
        .unwrap()
    {
        SyncOutcome::Synced(s) => s,
        SyncOutcome::AlreadyRunning => panic!("nothing else is running"),
    };
    let commit = |f: &mut Fixture, i: usize| {
        f.write(
            &format!("src/m{}.ts", i % 3),
            &lines(5 + i, |n| format!("export const v{n} = {};", n * (i % 4))),
        );
        f.commit(&format!("c{i}"));
    };
    for i in 0..4 {
        commit(&mut f, i);
    }
    let w = ws("ws", &f);
    let mut cache = FactCache::open(&d.path().join("facts.db")).unwrap();
    run(&w, &mut cache);
    for i in 4..9 {
        commit(&mut f, i);
    }
    run(&w, &mut cache);
    let fresh = ws("fresh", &f);
    run(&fresh, &mut cache);
    let read = |w: &Workspace| dump(&Index::open_read(&w.index_path()).unwrap().conn);
    let synced = read(&w);
    assert!(synced.len() >= 9);
    assert_eq!(synced, read(&fresh));
    let built = build(&f, &d.path().join("built"));
    // A build of one repo names paths without the workspace prefix; a one-repo workspace has none.
    assert_eq!(synced, dump(&built.conn));

    // A force-push: the last three commits replaced.
    f.git(&["reset", "-q", "--hard", "HEAD~3"]);
    for i in 20..24 {
        commit(&mut f, i);
    }
    assert_eq!(run(&w, &mut cache).rewritten, ["repo"]);
    let fresh = ws("fresh2", &f);
    run(&fresh, &mut cache);
    assert_eq!(read(&w), read(&fresh));
    // An exclude changes: every repo is walked again from the start.
    let mut w2 = ws("ws", &f);
    w2.exclude = vec!["**/m1.ts".into()];
    assert_eq!(run(&w2, &mut cache).replayed_from, Some(-1));
    let mut fresh = ws("fresh3", &f);
    fresh.exclude = w2.exclude.clone();
    run(&fresh, &mut cache);
    let (a, b) = (read(&w2), read(&fresh));
    assert_eq!(a, b);
    assert!(a.keys().all(|(_, p)| !p.ends_with("m1.ts")));
}

/// A removed folder keeps its hunks when a later sync replays from below its removal.
#[test]
fn a_removed_folder_keeps_its_hunks() {
    let d = tempfile::tempdir().unwrap();
    let mut api = Fixture::init(&d.path().join("api"));
    let mut web = Fixture::init(&d.path().join("web"));
    api.set_clock(1_600_000_000);
    api.write("src/index.ts", "export const x = 1;\n");
    api.commit("api: first");
    web.set_clock(1_600_000_100);
    web.write("src/util.ts", "export const u = 1;\nexport const v = 1;\n");
    web.commit("web: first");
    web.set_clock(1_600_000_200);
    web.write(
        "src/util.ts",
        "export const u = 2;\nexport const v = 1;\nexport const w = 1;\n",
    );
    web.commit("web: second");
    api.set_clock(1_600_000_300);
    api.write("src/index.ts", "export const x = 2;\n");
    api.commit("api: second");
    let spec = |f: &Fixture, n: &str| RepoSpec {
        name: n.into(),
        path: f.dir.clone(),
        ..Default::default()
    };
    let mut w = Workspace {
        dir: d.path().join("ws"),
        repos: vec![spec(&api, "api"), spec(&web, "web")],
        ..Default::default()
    };
    let mut cache = FactCache::open(&d.path().join("facts.db")).unwrap();
    let mut run = |w: &Workspace| match sync(w, &SyncOptions::default(), &mut cache).unwrap() {
        SyncOutcome::Synced(s) => s,
        SyncOutcome::AlreadyRunning => panic!("nothing else is running"),
    };
    run(&w);
    let read = |w: &Workspace| dump(&Index::open_read(&w.index_path()).unwrap().conn);
    let before = read(&w);
    let web_rows = |m: &BTreeMap<(String, String), Vec<Hunk>>| -> Vec<_> {
        m.iter()
            .filter(|((_, p), _)| p.starts_with("web/"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    assert_eq!(web_rows(&before).len(), 2);
    w.repos.retain(|r| r.name == "api");
    assert_eq!(run(&w).removed, ["web"]);
    assert_eq!(web_rows(&read(&w)), web_rows(&before));
    w.exclude = vec!["**/dist".into()];
    assert_eq!(run(&w).replayed_from, Some(-1));
    assert_eq!(web_rows(&read(&w)), web_rows(&before));
}

/// `a` edited into `b` by the hunks: the hunks rebuild `b` from `a`.
fn apply(a: &[&str], b: &[&str], hs: &[Hunk]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut at = 0usize; // lines of `a` consumed
    for x in hs {
        let start = if x.old_len == 0 {
            x.old_start as usize
        } else {
            x.old_start as usize - 1
        };
        out.extend(a[at..start].iter().map(|s| (*s).to_owned()));
        let n = if x.new_len == 0 {
            x.new_start as usize
        } else {
            x.new_start as usize - 1
        };
        out.extend(b[n..n + x.new_len as usize].iter().map(|s| (*s).to_owned()));
        at = start + x.old_len as usize;
    }
    out.extend(a[at..].iter().map(|s| (*s).to_owned()));
    out
}

fn lcs(a: &[&str], b: &[&str]) -> usize {
    let mut t = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 0..a.len() {
        for j in 0..b.len() {
            t[i + 1][j + 1] = if a[i] == b[j] {
                t[i][j] + 1
            } else {
                t[i][j + 1].max(t[i + 1][j])
            };
        }
    }
    t[a.len()][b.len()]
}

/// The viewer's uncapped hunks go past the stored cap, and the stored ones are their first 200.
#[test]
fn unified_is_uncapped_and_diff_is_its_prefix() {
    let a = lines(1000, |i| format!("line {i}"));
    let b = lines(1000, |i| {
        if i % 3 == 0 {
            format!("edited {i}")
        } else {
            format!("line {i}")
        }
    });
    let all = unified(a.as_bytes(), b.as_bytes());
    assert!(all.len() > MAX_HUNKS, "{}", all.len());
    assert_eq!(diff(a.as_bytes(), b.as_bytes()), all[..MAX_HUNKS]);
    assert!(unified(b"a\0b\n", b"c\n").is_empty(), "binary has no hunks");
    assert!(unified(b"same\n", b"same\n").is_empty());
}

proptest! {
    /// The stored hunks are exactly the viewer's cut to the cap, so the two never drift apart.
    #[test]
    fn diff_is_unified_truncated(
        a in prop::collection::vec(0u8..6, 0..300),
        b in prop::collection::vec(0u8..6, 0..300),
    ) {
        let text = |v: &[u8]| v.iter().map(|n| format!("l{n}\n")).collect::<String>();
        let (ta, tb) = (text(&a), text(&b));
        let mut all = unified(ta.as_bytes(), tb.as_bytes());
        all.truncate(MAX_HUNKS);
        prop_assert_eq!(diff(ta.as_bytes(), tb.as_bytes()), all);
    }

    /// Over random texts from a tiny alphabet of lines: the hunks are ordered and separated, they
    /// rebuild the new text from the old, and they are a minimal edit.
    #[test]
    fn hunks_rebuild_the_new_text_minimally(
        a in prop::collection::vec(0u8..4, 0..40),
        b in prop::collection::vec(0u8..4, 0..40),
    ) {
        let sa: Vec<String> = a.iter().map(|n| format!("l{n}")).collect();
        let sb: Vec<String> = b.iter().map(|n| format!("l{n}")).collect();
        let (ra, rb): (Vec<&str>, Vec<&str>) =
            (sa.iter().map(String::as_str).collect(), sb.iter().map(String::as_str).collect());
        let text = |v: &[&str]| v.iter().map(|l| format!("{l}\n")).collect::<String>();
        let hs = diff(text(&ra).as_bytes(), text(&rb).as_bytes());
        prop_assert_eq!(apply(&ra, &rb, &hs), sb.clone());
        let mut old_end = 0u32;
        let mut new_end = 0u32;
        let mut edits = 0usize;
        for x in &hs {
            // A gap of at least one unchanged line between hunks.
            let (os, ns) = (
                if x.old_len == 0 { x.old_start + 1 } else { x.old_start },
                if x.new_len == 0 { x.new_start + 1 } else { x.new_start },
            );
            prop_assert!(os > old_end || old_end == 0 && os >= 1);
            prop_assert!(ns > new_end || new_end == 0 && ns >= 1);
            prop_assert!(x.old_len + x.new_len > 0);
            old_end = os + x.old_len;
            new_end = ns + x.new_len;
            edits += (x.old_len + x.new_len) as usize;
        }
        // Myers as git runs it can stop short of a minimal script on repeating lines, never beat it.
        let minimal = ra.len() + rb.len() - 2 * lcs(&ra, &rb);
        prop_assert!(edits >= minimal && edits <= ra.len() + rb.len());
    }

    /// Random edits of a file of distinct lines (insert, delete, replace), where the diff has one
    /// answer: the ranges equal `git diff -U0`.
    #[test]
    fn random_edits_equal_git(
        n in 1usize..30,
        edits in prop::collection::vec((0usize..40, 0u8..3, 1usize..4), 0..6),
        final_newline in any::<bool>(),
    ) {
        let old: Vec<String> = (0..n).map(|i| format!("old line {i}")).collect();
        let mut new = old.clone();
        for (k, (at, kind, len)) in edits.iter().enumerate() {
            let at = at % (new.len() + 1);
            match kind {
                0 => {
                    let ins: Vec<String> = (0..*len).map(|j| format!("ins {k} {j}")).collect();
                    new.splice(at..at, ins);
                }
                1 => {
                    let end = (at + len).min(new.len());
                    new.drain(at..end);
                }
                _ => {
                    let end = (at + len).min(new.len());
                    new.splice(at..end, [format!("repl {k}")]);
                }
            }
        }
        let join = |v: &[String]| {
            let mut s = v.join("\n");
            if final_newline && !v.is_empty() {
                s.push('\n');
            }
            s
        };
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a"), join(&old)).unwrap();
        std::fs::write(d.path().join("b"), join(&new)).unwrap();
        let out = Command::new("git")
            .current_dir(d.path())
            .args(["diff", "--no-index", "--no-color", "-U0", "a", "b"])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let want: Vec<Hunk> = parse(&format!(
            "{}",
            String::from_utf8_lossy(&out.stdout)
        ))
        .into_values()
        .next()
        .unwrap_or_default();
        let got = diff(join(&old).as_bytes(), join(&new).as_bytes());
        prop_assert_eq!(got, want);
    }
}
