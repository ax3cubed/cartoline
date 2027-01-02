//! HD-14: the index file's format promise (B3, E2). One small golden index per `format_version`
//! lives in `tests/golden/`, and every golden must still open, migrate or be refused as the rules
//! say. A release that bumps `FORMAT_VERSION` adds its golden or this file fails.
//!
//! Regenerating, and adding the golden for a new format (from the repo root):
//!
//! ```text
//! BLESS_GOLDEN=1 cargo test -p cartoline-store --test format_compat bless
//! ```
//!
//! That writes `tests/golden/index-v<FORMAT_VERSION>.cartoline` from the current `schema.sql`
//! plus one marker row; then add the version to `GOLDENS`. Never regenerate a golden for a format
//! that has been released: it is the frozen sample of what that release wrote.
//!
//! Covered: the current golden (format 7, unreleased, so it may be regenerated until release), the
//! frozen format 6 and 5 goldens (migrated; format 5 with facts added to it in the old layout),
//! older formats 6, 5, 4, 3 and 2 made from the current golden with the `UNDO_V*` blocks that
//! migrate.rs keeps for tests,
//! an unknown older format (rebuild), newer-but-readable and newer-and-unreadable. Format 1 can't
//! be produced from the current code (its undo isn't kept), so only its migration step is
//! exercised, by the unit tests in `src/tests.rs`.

use std::path::{Path, PathBuf};

use cartoline_core::{ExitCode, Explain};
use cartoline_store::migrate::{self, UNDO_V4, UNDO_V5, UNDO_V6, UNDO_V7};
use cartoline_store::writer::WriterLock;
use cartoline_store::{FORMAT_VERSION, Index, State, StoreError};
use rusqlite::Connection;

/// Every golden, oldest first. The last must be `FORMAT_VERSION`.
const GOLDENS: &[i64] = &[5, 6, 7];
const MARKER: &str = "golden-marker";

fn golden_path(v: i64) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("index-v{v}.cartoline"))
}

/// A writable copy of a golden in a fresh folder.
fn copy_of(v: i64) -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("index.cartoline");
    std::fs::copy(golden_path(v), &p).unwrap_or_else(|e| {
        panic!("missing golden for format {v} ({e}); see the header of this file")
    });
    (d, p)
}

fn exec(p: &Path, sql: &str) {
    Connection::open(p).unwrap().execute_batch(sql).unwrap();
}

/// The shape of a file: every table and index by name, and each table's columns as a set (a
/// migration appends columns with ALTER, so their order and the SQL text legitimately differ).
fn shape(p: &Path) -> Vec<String> {
    let c = Connection::open(p).unwrap();
    let mut st = c
        .prepare("SELECT type, name FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name")
        .unwrap();
    let objects: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = Vec::new();
    for (kind, name) in objects {
        if kind != "table" {
            out.push(format!("{kind} {name}"));
            continue;
        }
        let mut cols: Vec<String> = c
            .prepare(&format!(
                "SELECT name || ' ' || type || ' ' || \"notnull\" || ' ' || pk
                 FROM pragma_table_info('{name}')"
            ))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        cols.sort();
        out.push(format!("table {name} ({})", cols.join(", ")));
    }
    out
}

fn fresh_shape() -> Vec<String> {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("fresh.cartoline");
    drop(Index::create(&p).unwrap());
    shape(&p)
}

fn marker_present(p: &Path) -> bool {
    Connection::open(p)
        .unwrap()
        .query_row("SELECT count(*) FROM repo WHERE name = ?1", [MARKER], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
        == 1
}

fn migrate_in_place(d: &Path, p: &Path) -> bool {
    let lock = WriterLock::try_acquire(d).unwrap().unwrap();
    migrate::migrate(&lock, p).unwrap()
}

/// Regenerates the golden for `FORMAT_VERSION`. Does nothing unless `BLESS_GOLDEN` is set.
#[test]
fn bless() {
    if std::env::var_os("BLESS_GOLDEN").is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let built = d.path().join("built.cartoline");
    let ix = Index::create(&built).unwrap();
    ix.conn
        .execute(
            "INSERT INTO repo (name, path, shallow) VALUES (?1, 'golden', 0)",
            [MARKER],
        )
        .unwrap();
    ix.conn
        .execute("UPDATE meta SET value = 'ready' WHERE key = 'state'", [])
        .unwrap();
    // Fixed, so a regenerated file differs only where the schema does.
    ix.conn
        .execute(
            "UPDATE meta SET value = '0.0.0' WHERE key = 'writer_version'",
            [],
        )
        .unwrap();
    drop(ix);
    // 512-byte pages: a 4 KiB page per table and index would make the file half a megabyte. The
    // format is the same; only the page size differs from a real index. Leaving WAL first lets
    // VACUUM change it, and leaves one file with no -wal beside it.
    let conn = Connection::open(&built).unwrap();
    conn.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA page_size = 512; VACUUM;")
        .unwrap();
    drop(conn);
    let out = golden_path(FORMAT_VERSION);
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::copy(&built, &out).unwrap();
}

#[test]
fn every_format_has_a_golden_and_goldens_stay_small() {
    assert_eq!(
        GOLDENS.last(),
        Some(&FORMAT_VERSION),
        "add this format's golden"
    );
    for v in GOLDENS {
        let len = std::fs::metadata(golden_path(*v))
            .unwrap_or_else(|e| panic!("no golden for format {v}: {e}"))
            .len();
        assert!(len < 512 * 1024, "golden {v} is {len} bytes; keep it small");
    }
}

#[test]
fn each_golden_opens_or_migrates_to_the_current_shape() {
    let want = fresh_shape();
    for &v in GOLDENS {
        let (d, p) = copy_of(v);
        let state = Index::open_read(&p).unwrap().state;
        if v == FORMAT_VERSION {
            assert_eq!(state, State::Current, "golden {v}");
            assert!(Index::open_write(&p).is_ok());
        } else {
            assert_eq!(state, State::NeedsMigrate, "golden {v}");
            assert!(migrate_in_place(d.path(), &p), "golden {v} has no path");
        }
        assert_eq!(shape(&p), want, "golden {v} differs from schema.sql");
        assert!(marker_present(&p), "golden {v} lost its row");
        assert_eq!(Index::open_write(&p).unwrap().state, State::Current);
    }
}

/// Older formats the current code can still produce: the current golden with each phase's
/// additions undone, then migrated forward by the real steps.
#[test]
fn older_formats_migrate_and_keep_their_rows() {
    let want = fresh_shape();
    let cases: [(i64, String); 5] = [
        (6, UNDO_V7.to_string()),
        (5, format!("{UNDO_V7} {UNDO_V6}")),
        (4, format!("{UNDO_V7} {UNDO_V6} {UNDO_V5}")),
        (3, format!("{UNDO_V7} {UNDO_V6} {UNDO_V5} {UNDO_V4}")),
        (2, migrate::undo_to_v2()),
    ];
    for (v, undo) in cases {
        let (d, p) = copy_of(FORMAT_VERSION);
        exec(
            &p,
            &format!(
                "{undo} UPDATE meta SET value = {v} WHERE key = 'format_version';
                 PRAGMA user_version = {v};"
            ),
        );
        assert_eq!(Index::open_read(&p).unwrap().state, State::NeedsMigrate);
        assert!(matches!(
            Index::open_write(&p),
            Err(StoreError::ReadOnly { .. })
        ));
        assert!(migrate_in_place(d.path(), &p), "format {v}");
        assert_eq!(shape(&p), want, "format {v}");
        assert!(marker_present(&p), "format {v}");
        assert_eq!(Index::open_write(&p).unwrap().state, State::Current);
    }
}

/// A format with no registered path is not migrated and not touched: the caller rebuilds.
#[test]
fn a_format_with_no_path_means_rebuild_and_leaves_the_file_alone() {
    let (d, p) = copy_of(FORMAT_VERSION);
    exec(
        &p,
        "UPDATE meta SET value = 0 WHERE key = 'format_version';",
    );
    let before = std::fs::read(&p).unwrap();
    assert!(!migrate_in_place(d.path(), &p));
    assert_eq!(std::fs::read(&p).unwrap(), before);
    assert_eq!(Index::open_read(&p).unwrap().state, State::NeedsMigrate);
}

fn set_versions(p: &Path, format: i64, min_reader: i64) {
    exec(
        p,
        &format!(
            "UPDATE meta SET value = {format} WHERE key = 'format_version';
             UPDATE meta SET value = {min_reader} WHERE key = 'min_reader_version';"
        ),
    );
}

#[test]
fn a_newer_readable_golden_opens_read_only() {
    let (_d, p) = copy_of(FORMAT_VERSION);
    set_versions(&p, FORMAT_VERSION + 1, FORMAT_VERSION);
    let ix = Index::open_read(&p).unwrap();
    assert_eq!(ix.state, State::NewerReadable);
    let n: i64 = ix
        .conn
        .query_row("SELECT count(*) FROM repo", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "its rows can be read");
    assert!(ix.conn.execute("DELETE FROM repo", []).is_err());
    assert!(matches!(
        Index::open_write(&p),
        Err(StoreError::ReadOnly {
            state: State::NewerReadable,
            ..
        })
    ));
}

#[test]
fn a_newer_unreadable_golden_gives_the_upgrade_error_and_exit_1() {
    let (_d, p) = copy_of(FORMAT_VERSION);
    set_versions(&p, FORMAT_VERSION + 1, FORMAT_VERSION + 1);
    for e in [
        Index::open_read(&p).err().unwrap(),
        Index::open_write(&p).err().unwrap(),
        Index::probe(&p).err().unwrap(),
    ] {
        assert!(matches!(e, StoreError::TooNew { .. }));
        assert!(e.action().contains("upgrade"), "{}", e.action());
        assert_eq!(e.exit_code(), ExitCode::Error);
        assert_eq!(i32::from(e.exit_code()), 1);
    }
}

/// The format 5 golden with facts in its layout (a payload per row, two blobs sharing one, as two
/// versions of a package.json with the same resolution fields do) migrates to format 6: each
/// payload once, every fact pointing at its own, the facts' hash unchanged, and a format 5 binary
/// told to upgrade.
#[test]
fn a_format_5_golden_with_facts_migrates_to_shared_payloads() {
    let (d, p) = copy_of(5);
    exec(
        &p,
        "INSERT INTO extractor (id, name, version) VALUES (1, 'manifest-js/package', '1.0.0'),
           (2, 'ts-imports/ts', '1.0.0');
         INSERT INTO fact (blob, extractor, payload) VALUES
           (x'a1', 1, x'0102'), (x'a2', 1, x'0102'), (x'b1', 2, x'0304'), (x'b2', 2, x'');",
    );
    let before = cartoline_store::fact_hash(&Index::open_read(&p).unwrap().conn).unwrap();
    assert!(migrate_in_place(d.path(), &p));
    let c = Connection::open(&p).unwrap();
    let rows: Vec<(String, String)> = c
        .prepare(
            "SELECT hex(f.blob), hex(pl.payload) FROM fact f
             JOIN fact_payload pl ON pl.id = f.payload_id ORDER BY f.blob",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let want = [("A1", "0102"), ("A2", "0102"), ("B1", "0304"), ("B2", "")];
    assert_eq!(
        rows,
        want.map(|(a, b)| (a.to_string(), b.to_string())).to_vec()
    );
    let payloads: i64 = c
        .query_row("SELECT count(*) FROM fact_payload", [], |r| r.get(0))
        .unwrap();
    assert_eq!(payloads, 3, "the shared payload is stored once");
    let min_reader: i64 = c
        .query_row(
            "SELECT value FROM meta WHERE key = 'min_reader_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(min_reader, 6);
    drop(c);
    let ix = Index::open_read(&p).unwrap();
    assert_eq!(ix.state, State::Current);
    assert_eq!(cartoline_store::fact_hash(&ix.conn).unwrap(), before);
    assert_eq!(shape(&p), fresh_shape());
}

/// What a format 5 binary does with a format 6 file: its open rules, run against the meta a
/// format 6 file carries, refuse it with the upgrade error (exit 1).
#[test]
fn a_format_6_file_is_too_new_for_a_format_5_reader() {
    let (_d, p) = copy_of(6);
    let c = Connection::open(&p).unwrap();
    let (format, min_reader): (i64, i64) = c
        .query_row(
            "SELECT (SELECT value FROM meta WHERE key = 'format_version'),
                    (SELECT value FROM meta WHERE key = 'min_reader_version')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((format, min_reader), (6, 6));
    // Format 5's rule (lib.rs at format 5): newer and min_reader above 5 means TooNew.
    let reader = 5;
    assert!(format > reader && min_reader > reader);
}
