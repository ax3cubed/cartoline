//! The diff viewer's reads (SRV-08): `/diff` (a file at a commit against its first parent, or
//! against `base`), `…/commits/{sha}/files` and `…/nodes/{id}/versions`.
//!
//! `/diff` finds its two blobs in the index ([`cartoline_query::Snapshot::diff_sides`], one seek),
//! lets go of the snapshot, then reads the blobs through the [`crate::blobs::Code`] cache and
//! diffs them with the indexer's own [`cartoline_index::hunks::unified`], so the viewer agrees
//! with the stored hunks. The ranges are cached by blob pair, so the next page of a big diff costs
//! O(page). Each answer holds at most [`MAX_DIFF_LINES`] lines and [`MAX_DIFF_BYTES`] bytes, each
//! line at most [`MAX_LINE_BYTES`]; `next_cursor` asks for the groups after.

use std::sync::Arc;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use cartoline_api::types::{CodeDiff, DiffHunk, DiffSide, DiffStatus, Envelope, ReadParams};
use cartoline_git::ObjectId;
use cartoline_index::hunks::Hunk;
use cartoline_query::{At, Limits, Page, QueryError, Side};
use serde::Deserialize;

use crate::blobs::{BlobError, Kind, TextBlob};
use crate::routes::{Answer, App, error, json, read_page};

/// A side over this is `too_large`: the indexer's parse cap (`cartoline_parse::MAX_BLOB_BYTES`), so
/// the viewer and the stored hunks agree on which files have a diff.
pub(crate) const DIFF_MAX_BLOB: u64 = 1 << 20;
pub(crate) const MAX_DIFF_LINES: usize = 5_000;
pub(crate) const MAX_DIFF_BYTES: usize = 256 * 1024;
pub(crate) const MAX_LINE_BYTES: usize = 4 * 1024;
const MAX_CONTEXT: usize = 10;
const DEFAULT_CONTEXT: usize = 3;

#[derive(Deserialize)]
pub(crate) struct DiffParams {
    node: Option<String>,
    commit: Option<String>,
    base: Option<String>,
    context: Option<String>,
    cursor: Option<String>,
}

fn bad(what: impl Into<String>, why: impl Into<String>, action: &str) -> QueryError {
    QueryError::BadRequest {
        what: what.into(),
        why: why.into(),
        action: action.into(),
    }
}

fn parse(p: DiffParams) -> Result<(String, At, Option<At>, usize, Start), QueryError> {
    let node = p.node.filter(|n| !n.is_empty()).ok_or_else(|| {
        bad(
            "node is missing",
            "a diff is of one file",
            "pass node=<file id>",
        )
    })?;
    let commit = At::parse(p.commit.as_deref().unwrap_or("now"))?;
    let base = p
        .base
        .as_deref()
        .filter(|b| !b.is_empty())
        .map(At::parse)
        .transpose()?;
    let context = match p.context.as_deref().filter(|c| !c.is_empty()) {
        None => DEFAULT_CONTEXT,
        Some(c) => c
            .parse::<usize>()
            .ok()
            .filter(|c| *c <= MAX_CONTEXT)
            .ok_or_else(|| {
                bad(
                    "context is out of range",
                    "context is the unchanged lines around a change, 0 to 10",
                    "for example context=3",
                )
            })?,
    };
    let from = Start::parse(p.cursor.as_deref())?;
    Ok((node, commit, base, context, from))
}

/// `GET …/diff?node=&commit=&base=&context=&cursor=`.
pub(crate) async fn diff(
    State(app): State<Arc<App>>,
    Path(ws): Path<String>,
    q: Result<Query<DiffParams>, QueryRejection>,
) -> Response {
    let p = match q {
        Ok(Query(p)) => p,
        Err(r) => {
            return error(
                &bad(
                    "the query string is malformed",
                    r.body_text(),
                    "check the parameter names and values against the API reference",
                )
                .to_api(),
            );
        }
    };
    let (node, commit, base, context, from) = match parse(p) {
        Ok(x) => x,
        Err(e) => return error(&e.to_api()),
    };
    let done = tokio::task::spawn_blocking(move || -> Result<(u64, CodeDiff), QueryError> {
        let store = app.store(&ws)?;
        let (generation, sides) = {
            let snap = store.snapshot(Limits::default())?;
            (
                snap.generation,
                snap.diff_sides(&node, &commit, base.as_ref())?,
            )
        };
        Ok((generation, file_diff(&app.code, sides, context, from)?))
    })
    .await;
    match done {
        Ok(Ok((generation, d))) => {
            let mut env = Envelope::new(generation, d);
            env.next_cursor = env.data.next_cursor.clone();
            let mut res = json(axum::http::StatusCode::OK, &env);
            res.headers_mut()
                .insert("cartoline-generation", generation.into());
            res
        }
        Ok(Err(e)) => error(&e.to_api()),
        Err(e) => {
            tracing::error!(error = %e, "a diff panicked");
            error(&QueryError::Internal.to_api())
        }
    }
}

fn oid(b: &[u8]) -> Result<ObjectId, QueryError> {
    ObjectId::try_from(b).map_err(|_| QueryError::Internal)
}

fn wire(s: &Side) -> DiffSide {
    DiffSide {
        path: s.path.clone(),
        commit: s.commit.clone(),
        blob: cartoline_query::blob_hex(&s.blob),
    }
}

fn unavailable() -> QueryError {
    QueryError::Unavailable {
        why: "the repository this file came from can't be read".into(),
        action: "check that the repo is still on disk, then run cartoline doctor".into(),
    }
}

/// A side read for a diff: its blob id and text, `None` when the side is absent.
type Read = Option<(ObjectId, Arc<TextBlob>)>;

/// Why a diff has no hunks to show: a status for the answer, or an error for the request.
enum Stop {
    Status(DiffStatus),
    Error(QueryError),
}

/// The diff the index's sides name, paged from `from`.
pub(crate) fn file_diff(
    code: &crate::blobs::Code,
    sides: cartoline_query::DiffSides,
    context: usize,
    from: Start,
) -> Result<CodeDiff, QueryError> {
    let mut out = CodeDiff {
        file: sides.file.clone(),
        status: DiffStatus::Unchanged,
        old: sides.old.as_ref().map(wire),
        new: sides.new.as_ref().map(wire),
        similarity: sides.similarity,
        added: 0,
        removed: 0,
        old_total: None,
        new_total: None,
        last_change: sides.unchanged.clone(),
        hunks: Vec::new(),
        next_cursor: None,
    };
    if sides.unchanged.is_some() {
        return Ok(out);
    }
    let moved = matches!((&sides.old, &sides.new), (Some(o), Some(n)) if o.path != n.path);
    // An exact move: nothing to read.
    if let (Some(o), Some(n)) = (&sides.old, &sides.new)
        && o.blob == n.blob
    {
        out.status = if moved {
            DiffStatus::Renamed
        } else {
            DiffStatus::Unchanged
        };
        return Ok(out);
    }
    let read = |s: &Option<Side>| -> Result<Read, Stop> {
        let Some(s) = s else { return Ok(None) };
        let id = oid(&s.blob).map_err(Stop::Error)?;
        match code.blob(&sides.repo, id, DIFF_MAX_BLOB) {
            Ok(b) if b.kind == Kind::Lfs => Err(Stop::Status(DiffStatus::Lfs)),
            Ok(b) if b.kind == Kind::Binary => Err(Stop::Status(DiffStatus::Binary)),
            Ok(b) => Ok(Some((id, b))),
            Err(BlobError::TooLarge) => Err(Stop::Status(DiffStatus::TooLarge)),
            Err(BlobError::Git(e)) => {
                tracing::warn!(error = %e, "a blob the index names can't be read");
                Err(Stop::Error(unavailable()))
            }
        }
    };
    let (old, new) = match (read(&sides.old), read(&sides.new)) {
        (Ok(o), Ok(n)) => (o, n),
        (Err(Stop::Error(e)), _) | (_, Err(Stop::Error(e))) => return Err(e),
        (Err(Stop::Status(s)), _) | (_, Err(Stop::Status(s))) => {
            out.status = s;
            return Ok(out);
        }
    };
    let empty = TextBlob::new(Vec::new());
    let (ob, nb) = (
        old.as_ref().map_or(&empty, |x| &x.1),
        new.as_ref().map_or(&empty, |x| &x.1),
    );
    out.old_total = old.as_ref().map(|x| x.1.total() as u32);
    out.new_total = new.as_ref().map(|x| x.1.total() as u32);
    out.status = match (&old, &new) {
        (None, _) => DiffStatus::Added,
        (_, None) => DiffStatus::Deleted,
        _ if moved => DiffStatus::Renamed,
        _ => DiffStatus::Modified,
    };
    let kind = old.as_ref().or(new.as_ref()).map(|x| x.0.kind());
    let null = kind.map(ObjectId::null);
    let key = (
        old.as_ref()
            .map(|x| x.0)
            .or(null)
            .ok_or(QueryError::Internal)?,
        new.as_ref()
            .map(|x| x.0)
            .or(null)
            .ok_or(QueryError::Internal)?,
    );
    let cached = code
        .ranges
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key);
    let ranges = match cached {
        Some(r) => r,
        None => {
            let r: Arc<[Hunk]> = cartoline_index::hunks::unified(&ob.bytes, &nb.bytes).into();
            code.ranges
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .put(key, r.clone(), r.len() * 16);
            r
        }
    };
    out.added = ranges.iter().map(|h| h.new_len).sum();
    out.removed = ranges.iter().map(|h| h.old_len).sum();
    let (hunks, next) = page(ob, nb, &ranges, context, from);
    out.hunks = hunks;
    out.next_cursor = next.map(Start::cursor);
    Ok(out)
}

/// A hunk in 0-based, half-open line ranges.
#[derive(Clone, Copy)]
struct Span {
    o: usize,
    ol: usize,
    n: usize,
    nl: usize,
}

fn span(h: &Hunk) -> Span {
    let z = |start: u32, len: u32| if len == 0 { start } else { start - 1 } as usize;
    Span {
        o: z(h.old_start, h.old_len),
        ol: h.old_len as usize,
        n: z(h.new_start, h.new_len),
        nl: h.new_len as usize,
    }
}

/// Hunks whose context touches, merged as git merges them: index ranges into `ranges`.
fn groups(ranges: &[Hunk], context: usize) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, h) in ranges.iter().enumerate() {
        let s = span(h);
        let joins = out.last().is_some_and(|g| {
            let p = span(&ranges[g.end - 1]);
            s.o - (p.o + p.ol) <= 2 * context
        });
        match out.last_mut() {
            Some(g) if joins => g.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// A line for the wire: no line end, cut to [`MAX_LINE_BYTES`] at a character boundary.
fn text(prefix: char, line: &[u8], long: &mut bool) -> String {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut cut = line.len();
    if cut > MAX_LINE_BYTES {
        *long = true;
        cut = MAX_LINE_BYTES;
        while cut > 0 && (line[cut] & 0xC0) == 0x80 {
            cut -= 1;
        }
    }
    // Not UTF-8: each bad byte becomes a 3-byte U+FFFD, so the cap is checked on the text as sent.
    let (body, cut_again) = crate::blobs::lossy_capped(&line[..cut], MAX_LINE_BYTES);
    *long |= cut_again;
    let mut s = String::with_capacity(body.len() + 1);
    s.push(prefix);
    s.push_str(&body);
    s
}

/// Where a page starts: a group, and a line inside it (0 for its first). A group too big for one
/// answer goes on over the pages after, so every line of a diff can be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Start {
    group: usize,
    line: usize,
}

impl Start {
    /// `o<group>` or `o<group>.<line>`.
    fn parse(c: Option<&str>) -> Result<Self, QueryError> {
        let Some(c) = c.filter(|c| !c.is_empty()) else {
            return Ok(Self::default());
        };
        let bad = || {
            bad(
                "cursor is malformed",
                "a cursor is the next_cursor of the page before",
                "pass next_cursor as it came, or leave cursor out for the first page",
            )
        };
        let rest = c.strip_prefix('o').ok_or_else(bad)?;
        let (g, l) = rest.split_once('.').unwrap_or((rest, "0"));
        Ok(Self {
            group: g.parse().map_err(|_| bad())?,
            line: l.parse().map_err(|_| bad())?,
        })
    }

    fn cursor(self) -> String {
        if self.line == 0 {
            format!("o{}", self.group)
        } else {
            format!("o{}.{}", self.group, self.line)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Ctx,
    Del,
    Add,
}

/// A run of lines of one kind in a group, with the 0-based old and new line it starts at.
#[derive(Clone, Copy)]
struct Seg {
    op: Op,
    o: usize,
    n: usize,
    len: usize,
}

/// A group's lines as runs: context, removed, added, in the order `git diff` prints them.
/// O(hunks in the group).
fn segments(ranges: &[Hunk], ob: usize, nb: usize, after: usize) -> Vec<Seg> {
    let mut out = Vec::with_capacity(ranges.len() * 3 + 1);
    let (mut o, mut n) = (ob, nb);
    for r in ranges {
        let s = span(r);
        if s.o > o {
            out.push(Seg {
                op: Op::Ctx,
                o,
                n,
                len: s.o - o,
            });
            n += s.o - o;
        }
        if s.ol > 0 {
            out.push(Seg {
                op: Op::Del,
                o: s.o,
                n,
                len: s.ol,
            });
        }
        o = s.o + s.ol;
        if s.nl > 0 {
            out.push(Seg {
                op: Op::Add,
                o,
                n: s.n,
                len: s.nl,
            });
        }
        n = s.n + s.nl;
    }
    if after > 0 {
        out.push(Seg {
            op: Op::Ctx,
            o,
            n,
            len: after,
        });
    }
    out
}

/// A git hunk start: an empty range names the line before it.
fn git_start(start0: usize, len: usize) -> u32 {
    (if len == 0 { start0 } else { start0 + 1 }) as u32
}

/// The lines from `from` on, up to the caps, as hunks, and where the next page starts. A group
/// that fits whole on the next page isn't split; one that can't (it is over the caps on its own)
/// is cut where the caps fall, and the next page starts at its next line. Each piece's header
/// names the lines it holds, so pieces join. O(hunks) to find the groups, then O(page).
fn page(
    old: &TextBlob,
    new: &TextBlob,
    ranges: &[Hunk],
    context: usize,
    from: Start,
) -> (Vec<DiffHunk>, Option<Start>) {
    let gs = groups(ranges, context);
    let (ot, nt) = (old.total(), new.total());
    let mut out = Vec::new();
    let (mut lines, mut bytes) = (0usize, 0usize);
    for (gi, g) in gs.iter().enumerate().skip(from.group) {
        let (first, last) = (span(&ranges[g.start]), span(&ranges[g.end - 1]));
        let before = context.min(first.o).min(first.n);
        let after = context
            .min(ot - (last.o + last.ol))
            .min(nt - (last.n + last.nl));
        let segs = segments(
            &ranges[g.clone()],
            first.o - before,
            first.n - before,
            after,
        );
        let size: usize = segs.iter().map(|s| s.len).sum();
        let skip = if gi == from.group {
            from.line.min(size)
        } else {
            0
        };
        if !out.is_empty() && lines + (size - skip) > MAX_DIFF_LINES {
            return (
                out,
                Some(Start {
                    group: gi,
                    line: skip,
                }),
            );
        }
        // The run and the offset in it the piece starts at, and its first old and new line.
        let (mut si, mut off) = (0, skip);
        while si < segs.len() && off >= segs[si].len {
            off -= segs[si].len;
            si += 1;
        }
        let (o0, n0) = segs.get(si).map_or((0, 0), |s| match s.op {
            Op::Ctx => (s.o + off, s.n + off),
            Op::Del => (s.o + off, s.n),
            Op::Add => (s.o, s.n + off),
        });
        let mut h = DiffHunk {
            old_start: 0,
            old_len: 0,
            new_start: 0,
            new_len: 0,
            lines: Vec::new(),
            long_line: false,
            truncated: false,
        };
        let (mut ol, mut nl, mut long) = (0usize, 0usize, false);
        let mut fit = true;
        'emit: for s in &segs[si..] {
            for k in off..s.len {
                let t = match s.op {
                    Op::Ctx => text(' ', old.line(s.o + k + 1), &mut long),
                    Op::Del => text('-', old.line(s.o + k + 1), &mut long),
                    Op::Add => text('+', new.line(s.n + k + 1), &mut long),
                };
                if lines + 1 > MAX_DIFF_LINES || bytes + t.len() > MAX_DIFF_BYTES {
                    fit = false;
                    break 'emit;
                }
                lines += 1;
                bytes += t.len();
                h.lines.push(t);
                ol += usize::from(s.op != Op::Add);
                nl += usize::from(s.op != Op::Del);
            }
            off = 0;
        }
        if !fit && !out.is_empty() {
            // It fits on the next page whole, or starts it.
            return (
                out,
                Some(Start {
                    group: gi,
                    line: skip,
                }),
            );
        }
        h.old_start = git_start(o0, ol);
        h.old_len = ol as u32;
        h.new_start = git_start(n0, nl);
        h.new_len = nl as u32;
        h.long_line = long;
        h.truncated = !fit;
        let emitted = h.lines.len();
        out.push(h);
        if !fit {
            return (
                out,
                Some(Start {
                    group: gi,
                    line: skip + emitted,
                }),
            );
        }
    }
    (out, None)
}

/// `GET …/commits/{sha}/files`: the files a commit changed, 200 a page at most.
pub(crate) async fn commit_files(
    State(app): State<Arc<App>>,
    Path((ws, sha)): Path<(String, String)>,
    q: Result<Query<ReadParams>, QueryRejection>,
) -> Response {
    let page = match paging(q) {
        Ok(p) => p,
        Err(e) => return e,
    };
    read_page(app, ws, move |s| {
        s.changed_files(&sha, page).map(Answer::from)
    })
    .await
}

/// `GET …/nodes/{id}/versions`: the commits that changed a file, newest first, 100 a page at most.
pub(crate) async fn versions(
    State(app): State<Arc<App>>,
    Path((ws, id)): Path<(String, String)>,
    q: Result<Query<ReadParams>, QueryRejection>,
) -> Response {
    let page = match paging(q) {
        Ok(p) => p,
        Err(e) => return e,
    };
    read_page(app, ws, move |s| {
        s.file_versions(&id, page).map(Answer::from)
    })
    .await
}

fn paging(q: Result<Query<ReadParams>, QueryRejection>) -> Result<Page, Response> {
    let p = q.map(|Query(p)| p).map_err(|r| {
        error(
            &bad(
                "the query string is malformed",
                r.body_text(),
                "check the parameter names and values against the API reference",
            )
            .to_api(),
        )
    })?;
    Page::parse(p.limit, p.cursor.as_deref()).map_err(|e| error(&e.to_api()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(lines: &[&str]) -> TextBlob {
        TextBlob::new(
            lines
                .iter()
                .map(|l| format!("{l}\n"))
                .collect::<String>()
                .into_bytes(),
        )
    }

    fn diff(a: &TextBlob, b: &TextBlob, context: usize) -> Vec<DiffHunk> {
        let r = cartoline_index::hunks::unified(&a.bytes, &b.bytes);
        page(a, b, &r, context, Start::default()).0
    }

    #[test]
    fn a_change_gets_its_context_and_git_numbers() {
        let a = blob(&["1", "2", "3", "4", "5", "6", "7"]);
        let b = blob(&["1", "2", "3", "four", "5", "6", "7"]);
        let h = diff(&a, &b, 2);
        assert_eq!(h.len(), 1);
        assert_eq!(
            (h[0].old_start, h[0].old_len, h[0].new_start, h[0].new_len),
            (2, 5, 2, 5)
        );
        assert_eq!(h[0].lines, [" 2", " 3", "-4", "+four", " 5", " 6"]);
    }

    #[test]
    fn close_changes_merge_and_far_ones_dont() {
        let a: Vec<String> = (1..=30).map(|i| i.to_string()).collect();
        let mut b = a.clone();
        b[2] = "x".into();
        b[7] = "y".into(); // 4 lines between: merged at context 3
        b[25] = "z".into();
        let r = |v: &[String]| blob(&v.iter().map(String::as_str).collect::<Vec<_>>());
        let h = diff(&r(&a), &r(&b), 3);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].old_start, 1);
        let zero = diff(&r(&a), &r(&b), 0);
        assert_eq!(zero.len(), 3);
        assert!(zero.iter().all(|g| g.lines.len() == 2));
    }

    #[test]
    fn an_added_and_a_deleted_file() {
        let e = TextBlob::new(Vec::new());
        let b = blob(&["a", "b"]);
        let add = diff(&e, &b, 3);
        assert_eq!(
            (
                add[0].old_start,
                add[0].old_len,
                add[0].new_start,
                add[0].new_len
            ),
            (0, 0, 1, 2)
        );
        assert_eq!(add[0].lines, ["+a", "+b"]);
        let del = diff(&b, &e, 3);
        assert_eq!(del[0].lines, ["-a", "-b"]);
    }

    #[test]
    fn pages_join_to_the_whole_diff() {
        let a: Vec<String> = (0..20_000).map(|i| format!("line {i}")).collect();
        let b: Vec<String> = a
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if i % 10 == 0 {
                    format!("{l} edited")
                } else {
                    l.clone()
                }
            })
            .collect();
        let r = |v: &[String]| blob(&v.iter().map(String::as_str).collect::<Vec<_>>());
        let (ta, tb) = (r(&a), r(&b));
        let ranges = cartoline_index::hunks::unified(&ta.bytes, &tb.bytes);
        let mut whole: Vec<String> = Vec::new();
        let mut from = Start::default();
        loop {
            let (h, next) = page(&ta, &tb, &ranges, 3, from);
            let n: usize = h.iter().map(|x| x.lines.len()).sum();
            assert!(n <= MAX_DIFF_LINES);
            whole.extend(h.into_iter().flat_map(|x| x.lines));
            match next {
                Some(g) => from = g,
                None => break,
            }
        }
        let removed = whole.iter().filter(|l| l.starts_with('-')).count();
        assert_eq!(removed, 2_000);
        assert_eq!(whole.iter().filter(|l| l.starts_with('+')).count(), 2_000);
    }

    /// Every page of a diff, joined: (the lines, each piece's header numbers, pages).
    fn all_pages(a: &TextBlob, b: &TextBlob) -> (Vec<String>, Vec<DiffHunk>, usize) {
        let ranges = cartoline_index::hunks::unified(&a.bytes, &b.bytes);
        let (mut lines, mut hunks, mut pages) = (Vec::new(), Vec::new(), 0);
        let mut from = Start::default();
        loop {
            let (h, next) = page(a, b, &ranges, 3, from);
            pages += 1;
            assert!(h.iter().map(|x| x.lines.len()).sum::<usize>() <= MAX_DIFF_LINES);
            assert!(
                h.iter()
                    .flat_map(|x| &x.lines)
                    .map(String::len)
                    .sum::<usize>()
                    <= MAX_DIFF_BYTES
            );
            for x in h {
                lines.extend(x.lines.iter().cloned());
                hunks.push(x);
            }
            match next {
                Some(n) => {
                    assert_eq!(Start::parse(Some(&n.cursor())).unwrap(), n);
                    from = n;
                }
                None => break,
            }
            assert!(pages < 1000, "paging stalls");
        }
        (lines, hunks, pages)
    }

    #[test]
    fn a_group_over_the_caps_pages_through_to_its_last_line() {
        let e = TextBlob::new(Vec::new());
        let n = MAX_DIFF_LINES * 3;
        let text: Vec<String> = (1..=n).map(|i| format!("line {i}")).collect();
        let b = blob(&text.iter().map(String::as_str).collect::<Vec<_>>());
        // added: every line, in order, over several pages, each piece's header right
        let (lines, hunks, pages) = all_pages(&e, &b);
        assert!(pages >= 3);
        let want: Vec<String> = text.iter().map(|l| format!("+{l}")).collect();
        assert_eq!(lines, want);
        let mut next_new = 1;
        for h in &hunks {
            assert_eq!(h.new_start as usize, next_new);
            assert_eq!(h.new_len as usize, h.lines.len());
            assert_eq!(h.old_len, 0);
            next_new += h.lines.len();
        }
        // deleted, the same
        let (lines, _, _) = all_pages(&b, &e);
        assert_eq!(
            lines,
            text.iter().map(|l| format!("-{l}")).collect::<Vec<_>>()
        );
        // a big rewrite then small edits: nothing after the big group is lost
        let mut c = text.clone();
        for l in c.iter_mut().take(n * 4 / 5) {
            l.push_str(" changed");
        }
        c[n - 10] = "tail edit".into();
        let cb = blob(&c.iter().map(String::as_str).collect::<Vec<_>>());
        let (lines, hunks, _) = all_pages(&b, &cb);
        assert!(lines.contains(&"+tail edit".to_string()));
        assert_eq!(
            lines.iter().filter(|l| l.starts_with('-')).count(),
            n * 4 / 5 + 1
        );
        assert_eq!(
            lines.iter().filter(|l| l.starts_with('+')).count(),
            n * 4 / 5 + 1
        );
        // pieces of one group join: each starts where the one before it ended
        for w in hunks.windows(2) {
            // git numbers an empty range by the line before it
            let end = |start: u32, len: u32| if len == 0 { start + 1 } else { start + len };
            let first = |start: u32, len: u32| if len == 0 { start + 1 } else { start };
            if w[0].truncated {
                assert_eq!(
                    first(w[1].old_start, w[1].old_len),
                    end(w[0].old_start, w[0].old_len)
                );
                assert_eq!(
                    first(w[1].new_start, w[1].new_len),
                    end(w[0].new_start, w[0].new_len)
                );
            }
        }
    }

    #[test]
    fn a_cursor_is_checked() {
        assert_eq!(Start::parse(None).unwrap(), Start::default());
        assert_eq!(
            Start::parse(Some("o3")).unwrap(),
            Start { group: 3, line: 0 }
        );
        assert_eq!(
            Start::parse(Some("o3.40")).unwrap(),
            Start { group: 3, line: 40 }
        );
        assert!(Start::parse(Some("3")).is_err());
        assert!(Start::parse(Some("o3.x")).is_err());
    }

    #[test]
    fn diff_lines_that_arent_utf8_keep_to_the_caps() {
        let e = TextBlob::new(Vec::new());
        let mut bytes = Vec::new();
        for _ in 0..400 {
            bytes.extend(std::iter::repeat_n(0xE9u8, MAX_LINE_BYTES - 1));
            bytes.push(b'\n');
        }
        let b = TextBlob::new(bytes);
        let (lines, _, _) = all_pages(&e, &b);
        assert_eq!(lines.len(), 400);
        assert!(lines.iter().all(|l| l.len() <= MAX_LINE_BYTES + 1));
    }

    #[test]
    fn one_huge_group_is_cut_and_long_lines_are_flagged() {
        let e = TextBlob::new(Vec::new());
        let lines: Vec<String> = (0..MAX_DIFF_LINES + 10).map(|i| i.to_string()).collect();
        let b = blob(&lines.iter().map(String::as_str).collect::<Vec<_>>());
        let h = diff(&e, &b, 3);
        assert_eq!(h.len(), 1);
        assert!(h[0].truncated);
        assert_eq!(h[0].lines.len(), MAX_DIFF_LINES);
        let long = "é".repeat(MAX_LINE_BYTES);
        let b = blob(&[long.as_str()]);
        let h = diff(&e, &b, 3);
        assert!(h[0].long_line);
        assert!(h[0].lines[0].len() <= MAX_LINE_BYTES + 1);
        let big = "x".repeat(MAX_LINE_BYTES - 10);
        let many: Vec<&str> = (0..200).map(|_| big.as_str()).collect();
        let h = diff(&e, &blob(&many), 3);
        let bytes: usize = h.iter().flat_map(|x| &x.lines).map(String::len).sum();
        assert!(bytes <= MAX_DIFF_BYTES);
        assert!(h[0].truncated);
    }
}
