//! Hunks (IDX-29): the line ranges each commit changed in each text file, as
//! `git diff --first-parent -U0` reports them. Line ranges only, never diff text, so no code or
//! secret is copied into the index. XS-26 maps them to symbols; this module owns the table and the
//! read helper.
//!
//! A hunk is stored with git's own numbers: `old_start` and `new_start` are 1-based, and for an
//! empty range the line *before* it (0 at the top of the file), as `@@ -3,0 +4,2 @@` writes them.
//! An added file is one hunk `0,0 -> 1,n`, a deleted one `1,n -> 0,0`; a file moved with a content
//! change is diffed against its old blob (it is one lineage, IDX-18), and an exact move has none.
//!
//! ponytail: the diff is Myers with the indent heuristic, as git's default. git's xdiff and
//! imara-diff share the algorithm but not every tie-break, so a large input of repeating lines can
//! place a hunk differently. The differential test pins the ordinary cases.

use std::collections::HashMap;

use cartoline_git::{CommitStep, GitError, ObjectId, Repo, read_text};
use cartoline_parse::MAX_BLOB_BYTES;
use cartoline_store::rusqlite::{self, Connection, params};
use imara_diff::{Algorithm, Diff, InternedInput};
use rayon::prelude::*;

/// Hunks kept per file and commit (IDX-29 scale); a larger diff (generated code) keeps its first
/// ones.
pub const MAX_HUNKS: usize = 200;

/// git reads a file as binary when a NUL is in its first 8,000 bytes, and shows no hunks for it.
const BINARY_PROBE: usize = 8000;

/// One changed range, in git's `@@ -old_start,old_len +new_start,new_len @@` numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
}

/// A step's hunks by the path each changed file has after it (a deleted file: before it), as the
/// step's changes name it.
pub type StepHunks = HashMap<String, Vec<Hunk>>;

/// The hunks of `after` against `before`: none for a binary file, for equal text, or for a text
/// that isn't a change to read. At most [`MAX_HUNKS`], the first ones: what the index stores.
pub fn diff(before: &[u8], after: &[u8]) -> Vec<Hunk> {
    let mut h = unified(before, after);
    h.truncate(MAX_HUNKS);
    h
}

/// Every hunk of `after` against `before`, uncapped: what the diff viewer reads (SRV-08 `/diff`).
/// [`diff`] is this cut to [`MAX_HUNKS`], so the viewer and the stored rows never disagree. Bounded
/// by the line count of the inputs (each at most `MAX_BLOB_BYTES`), 16 bytes a hunk.
pub fn unified(before: &[u8], after: &[u8]) -> Vec<Hunk> {
    if before == after || is_binary(before) || is_binary(after) {
        return Vec::new();
    }
    let input = InternedInput::new(before, after);
    let mut d = Diff::compute(Algorithm::Myers, &input);
    d.postprocess_lines(&input);
    d.hunks()
        .map(|h| {
            let start = |r: &std::ops::Range<u32>| if r.is_empty() { r.start } else { r.start + 1 };
            Hunk {
                old_start: start(&h.before),
                old_len: h.before.len() as u32,
                new_start: start(&h.after),
                new_len: h.after.len() as u32,
            }
        })
        .collect()
}

/// git's binary test, shared with the diff viewer so both refuse the same files.
pub fn is_binary(b: &[u8]) -> bool {
    b[..b.len().min(BINARY_PROBE)].contains(&0)
}

/// The hunks of every step, by commit. Only the files a step changed are read, two blobs each, so a
/// sync pays for the new commits alone. Parallel on `pool`, one repository handle per worker.
pub fn compute(
    repo: &Repo,
    steps: &[CommitStep],
    pool: &rayon::ThreadPool,
) -> Result<HashMap<ObjectId, StepHunks>, GitError> {
    let work: Vec<(usize, &str, Option<ObjectId>, Option<ObjectId>)> = steps
        .iter()
        .enumerate()
        .flat_map(|(i, s)| pairs(s).into_iter().map(move |(p, o, n)| (i, p, o, n)))
        .filter(|(.., o, n)| o != n)
        .collect();
    let done: Vec<(usize, &str, Vec<Hunk>)> = pool.install(|| {
        work.par_iter()
            .map_init(
                || repo.local(),
                |local, &(i, path, old, new)| {
                    let (Some(a), Some(b)) = (
                        read_text(local, old, MAX_BLOB_BYTES)?,
                        read_text(local, new, MAX_BLOB_BYTES)?,
                    ) else {
                        return Ok((i, path, Vec::new()));
                    };
                    Ok((i, path, diff(&a, &b)))
                },
            )
            .collect::<Result<_, GitError>>()
    })?;
    let mut out: HashMap<ObjectId, StepHunks> = HashMap::new();
    for (i, path, hunks) in done {
        if !hunks.is_empty() {
            out.entry(steps[i].sha)
                .or_default()
                .insert(path.to_owned(), hunks);
        }
    }
    Ok(out)
}

/// `(path, old blob, new blob)` of a step's files: a change as it is, and a move as its old blob
/// against its new one, under the new path.
fn pairs(s: &CommitStep) -> Vec<(&str, Option<ObjectId>, Option<ObjectId>)> {
    let moved_from: HashMap<&str, &str> = s
        .renames
        .iter()
        .map(|r| (r.to.as_str(), r.from.as_str()))
        .collect();
    let old_of = |p: &str| s.changes.iter().find(|c| c.path == p).and_then(|c| c.old);
    s.changes
        .iter()
        .filter(|c| !s.renames.iter().any(|r| r.from == c.path))
        .map(|c| match moved_from.get(c.path.as_str()) {
            Some(from) => (c.path.as_str(), old_of(from), c.new),
            None => (c.path.as_str(), c.old, c.new),
        })
        .collect()
}

/// The hunks of a file in a commit, in order. Empty for a file with none stored: unchanged text,
/// binary, over the size cap, or a commit indexed before hunks existed.
pub fn hunks(conn: &Connection, seq: i64, file_id: i64) -> rusqlite::Result<Vec<Hunk>> {
    conn.prepare_cached(
        "SELECT old_start, old_len, new_start, new_len FROM hunk
         WHERE seq = ?1 AND file_id = ?2 ORDER BY new_start, old_start",
    )?
    .query_map(params![seq, file_id], |r| {
        Ok(Hunk {
            old_start: r.get(0)?,
            old_len: r.get(1)?,
            new_start: r.get(2)?,
            new_len: r.get(3)?,
        })
    })?
    .collect()
}

/// A removed folder's stored hunks after `floor`, by commit and the path each file had at it, to
/// carry them to the new step numbers when its steps are replayed (before the rows are truncated).
pub(crate) fn kept(
    conn: &Connection,
    repo: i64,
    floor: i64,
) -> rusqlite::Result<HashMap<ObjectId, StepHunks>> {
    let mut st = conn.prepare(
        "SELECT c.sha,
           (SELECT fp.path FROM file_path fp WHERE fp.file = h.file_id AND fp.from_seq <= h.seq
              AND (fp.to_seq IS NULL OR fp.to_seq >= h.seq) ORDER BY fp.from_seq DESC LIMIT 1),
           h.old_start, h.old_len, h.new_start, h.new_len
         FROM hunk h JOIN commits c ON c.seq = h.seq JOIN file f ON f.id = h.file_id
         WHERE f.repo = ?1 AND h.seq > ?2 ORDER BY h.seq, h.file_id, h.new_start, h.old_start",
    )?;
    let mut out: HashMap<ObjectId, StepHunks> = HashMap::new();
    let mut rows = st.query(params![repo, floor])?;
    while let Some(r) = rows.next()? {
        let (Ok(sha), Some(path)) = (
            ObjectId::try_from(r.get_ref(0)?.as_blob()?),
            r.get::<_, Option<String>>(1)?,
        ) else {
            continue;
        };
        out.entry(sha)
            .or_default()
            .entry(path)
            .or_default()
            .push(Hunk {
                old_start: r.get(2)?,
                old_len: r.get(3)?,
                new_start: r.get(4)?,
                new_len: r.get(5)?,
            });
    }
    Ok(out)
}
