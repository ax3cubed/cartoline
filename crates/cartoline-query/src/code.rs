//! The code viewer's index reads (SRV-08): which blobs a file diff compares, the commits that
//! changed a file, and the files a commit changed. Index only, like [`Snapshot::source_blob`]:
//! the server reads the blobs these name, never an object or a path a request chose.
//!
//! Cost: every read here is an index seek on `file_version_file` or `file_path_file` (by file,
//! then seq), O(log n) a row. [`Snapshot::changed_files`] seeks the seq indexes format 7 added
//! (`file_version_from`, `file_version_to`, `file_path_seq`) and pages by file id, so each page is
//! O(log n + page) however long the history and however deep the page.

use std::path::PathBuf;

use cartoline_api::types::{ChangedFile, CommitRef, FileChange, FileVersion};
use cartoline_core::NodeId;
use cartoline_store::rusqlite::{OptionalExtension, params};

use crate::resolve::hex;
use crate::{At, Page, Paged, QueryError, Snapshot, node_id};

/// Rows a page of changed files or versions holds at most.
pub const MAX_CHANGED_FILES: usize = 200;
pub const MAX_VERSIONS: usize = 100;

/// One side of a diff as the index names it.
#[derive(Debug, Clone)]
pub struct Side {
    /// The blob id's raw bytes.
    pub blob: Vec<u8>,
    pub path: String,
    /// The commit this version came in with.
    pub commit: CommitRef,
}

/// What `/diff` compares: the repo folder, the two sides (`None` for an absent one), and the move
/// between them. `unchanged` holds the commit the file last changed at when it didn't change at
/// the one asked for.
#[derive(Debug, Clone)]
pub struct DiffSides {
    pub repo: PathBuf,
    pub file: NodeId,
    pub old: Option<Side>,
    pub new: Option<Side>,
    pub similarity: Option<u32>,
    pub unchanged: Option<CommitRef>,
}

#[derive(Clone)]
struct VersionRow {
    blob: Vec<u8>,
    from: i64,
    to: Option<i64>,
}

struct PathRow {
    path: String,
    from: i64,
    via: String,
    similarity: Option<u32>,
}

impl Snapshot<'_> {
    /// The file row and repo folder of a file node, or a 400 for another kind of node.
    fn file_of(&self, reference: &str, seq: u64) -> Result<(i64, i64, i64, PathBuf), QueryError> {
        let row = self.resolve_row(reference, seq)?;
        // (file, kind, repo, repo folder)
        type Row = (Option<i64>, String, Option<i64>, Option<String>);
        let found: Option<Row> = self
            .conn()
            .prepare_cached(
                "SELECT n.file, n.kind, f.repo, r.path FROM node n
                 LEFT JOIN file f ON f.id = n.file LEFT JOIN repo r ON r.id = f.repo
                 WHERE n.id = ?1",
            )?
            .query_row([row], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?;
        match found {
            Some((Some(file), kind, Some(repo), Some(path))) if kind == "file" => {
                Ok((row, file, repo, PathBuf::from(path)))
            }
            _ => Err(QueryError::bad(
                "that node isn't a file",
                "only a file has code and diffs",
                "pass a file node's id",
            )),
        }
    }

    fn repo_of_commit(&self, seq: u64) -> Result<i64, QueryError> {
        Ok(self
            .conn()
            .prepare_cached("SELECT repo FROM commits WHERE seq = ?1")?
            .query_row([seq as i64], |r| r.get(0))?)
    }

    /// The last two versions that started at or before `seq`, newest first: one index seek.
    fn versions_upto(&self, file: i64, seq: i64) -> Result<Vec<VersionRow>, QueryError> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT blob, from_seq, to_seq FROM file_version
                 WHERE file = ?1 AND from_seq <= ?2 ORDER BY from_seq DESC LIMIT 2",
            )?
            .query_map(params![file, seq], |r| {
                Ok(VersionRow {
                    blob: r.get(0)?,
                    from: r.get(1)?,
                    to: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    /// The version live at `seq`, if the file existed then.
    fn version_at(&self, file: i64, seq: i64) -> Result<Option<VersionRow>, QueryError> {
        Ok(self
            .versions_upto(file, seq)?
            .into_iter()
            .next()
            .filter(|v| v.to.is_none_or(|t| t > seq)))
    }

    /// The last two path rows that started at or before `seq`, newest first.
    fn paths_upto(&self, file: i64, seq: i64) -> Result<Vec<PathRow>, QueryError> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT path, from_seq, via, similarity FROM file_path
                 WHERE file = ?1 AND from_seq <= ?2 ORDER BY from_seq DESC LIMIT 2",
            )?
            .query_map(params![file, seq], |r| {
                Ok(PathRow {
                    path: r.get(0)?,
                    from: r.get(1)?,
                    via: r.get(2)?,
                    similarity: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    fn path_at(&self, file: i64, seq: i64) -> Result<String, QueryError> {
        Ok(self
            .paths_upto(file, seq)?
            .into_iter()
            .next()
            .map(|p| p.path)
            .unwrap_or_default())
    }

    /// `/diff`'s sides. With no `base`: the file at `commit` against its first parent (the index
    /// walks first parents only, so the version before is the parent's). With `base`: the
    /// versions live at each commit, which must be in the same repository.
    pub fn diff_sides(
        &self,
        reference: &str,
        commit: &At,
        base: Option<&At>,
    ) -> Result<DiffSides, QueryError> {
        let c = self.resolve_at(commit)?;
        let s = c.seq as i64;
        let (row, file, repo, folder) = self.file_of(reference, c.seq)?;
        let id = NodeId(node_id(row));
        let side = |v: VersionRow, path_seq: i64| -> Result<Side, QueryError> {
            Ok(Side {
                commit: self.commit_ref(v.from as u32)?,
                path: self.path_at(file, path_seq)?,
                blob: v.blob,
            })
        };
        let gone = || QueryError::NotFound {
            what: "the file has no content at that commit".into(),
            action: "pass a commit at which the file exists, or one that deleted it".into(),
        };
        if let Some(base) = base {
            let b = self.resolve_at(base)?;
            let bs = b.seq as i64;
            if self.repo_of_commit(b.seq)? != repo || self.repo_of_commit(c.seq)? != repo {
                return Err(QueryError::bad(
                    "the commits are in different repositories",
                    "a diff compares two commits of the file's own repository",
                    "pick a base commit from the same repository",
                ));
            }
            let old = self.version_at(file, bs)?;
            let new = self.version_at(file, s)?;
            if old.is_none() && new.is_none() {
                return Err(gone());
            }
            let old = old.map(|v| side(v, bs)).transpose()?;
            let new = new.map(|v| side(v, s)).transpose()?;
            let similarity = match (&old, &new) {
                (Some(o), Some(n)) if o.path != n.path => self
                    .paths_upto(file, s)?
                    .into_iter()
                    .next()
                    .and_then(|p| p.similarity),
                _ => None,
            };
            let unchanged = match (&old, &new) {
                (Some(o), Some(n)) if o.blob == n.blob && o.path == n.path => {
                    Some(n.commit.clone())
                }
                _ => None,
            };
            return Ok(DiffSides {
                repo: folder,
                file: id,
                old,
                new,
                similarity,
                unchanged,
            });
        }
        let vs = self.versions_upto(file, s)?;
        let paths = self.paths_upto(file, s)?;
        let Some(top) = vs.first() else {
            return Err(gone());
        };
        // A move at `s` with no content change keeps its version: the path rows say so.
        let moved = paths
            .first()
            .filter(|p| p.from == s && p.via != "add")
            .map(|p| p.similarity);
        let (old, new) = if top.from == s {
            (
                vs.get(1).filter(|v| v.to == Some(s)).cloned(),
                Some(top.clone()),
            )
        } else if top.to == Some(s) {
            (Some(top.clone()), None)
        } else if top.to.is_none_or(|t| t > s) {
            if moved.is_none() {
                return Ok(DiffSides {
                    repo: folder,
                    file: id,
                    old: None,
                    new: None,
                    similarity: None,
                    unchanged: Some(self.commit_ref(top.from as u32)?),
                });
            }
            (Some(top.clone()), Some(top.clone()))
        } else {
            return Err(gone());
        };
        // The old side's path is the one it had just before `s`; the new side's, at `s`.
        let old = old.map(|v| side(v, s - 1)).transpose()?;
        let new = new.map(|v| side(v, s)).transpose()?;
        let similarity = match (&old, &new) {
            (Some(o), Some(n)) if o.path != n.path => moved.flatten(),
            _ => None,
        };
        Ok(DiffSides {
            repo: folder,
            file: id,
            old,
            new,
            similarity,
            unchanged: None,
        })
    }

    /// Lines added and removed in a file at a commit, from the stored hunks (one primary-key range
    /// read); `None` when none are stored.
    fn hunk_counts(&self, seq: i64, file: i64) -> Result<(Option<u32>, Option<u32>), QueryError> {
        let (n, removed, added): (i64, i64, i64) = self
            .conn()
            .prepare_cached(
                "SELECT count(*), coalesce(sum(old_len), 0), coalesce(sum(new_len), 0) FROM hunk
                 WHERE seq = ?1 AND file_id = ?2",
            )?
            .query_row(params![seq, file], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        Ok(if n == 0 {
            (None, None)
        } else {
            (Some(added as u32), Some(removed as u32))
        })
    }

    /// How `file` changed at `seq`, with the path before and after.
    fn change_at(
        &self,
        file: i64,
        seq: i64,
    ) -> Result<(FileChange, String, Option<String>), QueryError> {
        let vs = self.versions_upto(file, seq)?;
        let starts = vs.first().is_some_and(|v| v.from == seq);
        let ends = vs
            .iter()
            .skip(usize::from(starts))
            .take(1)
            .any(|v| v.to == Some(seq));
        let before = self.path_at(file, seq - 1)?;
        let after = self.path_at(file, seq)?;
        Ok(match (ends, starts) {
            (true, false) => (FileChange::Deleted, before, None),
            (false, true) => (FileChange::Added, after, None),
            _ if before != after && !before.is_empty() => {
                (FileChange::Renamed, after, Some(before))
            }
            _ => (FileChange::Modified, after, None),
        })
    }

    /// `GET …/commits/{sha}/files`: the files a commit changed, by file id, binary and moved ones
    /// too (the versions and path rows say so, not the hunks, which some commits have none of).
    pub fn changed_files(&self, sha: &str, page: Page) -> Result<Paged<ChangedFile>, QueryError> {
        let c = self.commit_at(sha)?;
        let seq = c.seq as i64;
        let limit = page.limit.min(MAX_CHANGED_FILES);
        // Keyset paging: the cursor's number is the file id to start at, so a deep page costs what
        // the first does. One branch per index, each a range seek already in file order.
        let files: Vec<i64> = self
            .conn()
            .prepare_cached(
                "SELECT file FROM file_version WHERE from_seq = ?1 AND file >= ?3
                 UNION SELECT file FROM file_version WHERE to_seq = ?1 AND file >= ?3
                 UNION SELECT file FROM file_path WHERE from_seq = ?1 AND file >= ?3
                   AND via <> 'add'
                 ORDER BY 1 LIMIT ?2",
            )?
            .query_map(params![seq, limit as i64 + 1, page.offset as i64], |r| {
                r.get(0)
            })?
            .collect::<Result<_, _>>()?;
        let more = files.len() > limit;
        let next = files.get(limit).copied();
        let mut rows = Vec::with_capacity(limit);
        for file in files.into_iter().take(limit) {
            let Some(node) = self.file_node(file)? else {
                continue;
            };
            let (change, path, old_path) = self.change_at(file, seq)?;
            let (added, removed) = self.hunk_counts(seq, file)?;
            rows.push(ChangedFile {
                file: NodeId(node_id(node)),
                path,
                old_path,
                change,
                added,
                removed,
            });
        }
        Ok(Paged {
            rows,
            next_cursor: next.filter(|_| more).map(|f| format!("o{f}")),
        })
    }

    fn file_node(&self, file: i64) -> Result<Option<i64>, QueryError> {
        Ok(self
            .conn()
            .prepare_cached("SELECT id FROM node WHERE file = ?1 AND kind = 'file'")?
            .query_row([file], |r| r.get(0))
            .optional()?)
    }

    /// `GET …/nodes/{id}/versions`: the commits that changed a file (content, a move or its
    /// deletion), newest first. Reads the file's own version and path rows, O(V) for V versions of
    /// this one file, then O(log n) a row on the page.
    pub fn file_versions(
        &self,
        reference: &str,
        page: Page,
    ) -> Result<Paged<FileVersion>, QueryError> {
        let now = self.resolve_at(&At::Now)?;
        let (_, file, _, _) = self.file_of(reference, now.seq)?;
        let mut seqs: Vec<i64> = self
            .conn()
            .prepare_cached(
                "SELECT from_seq FROM file_version WHERE file = ?1
                 UNION SELECT to_seq FROM file_version WHERE file = ?1 AND to_seq IS NOT NULL
                 UNION SELECT from_seq FROM file_path WHERE file = ?1 AND via <> 'add'",
            )?
            .query_map([file], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        seqs.sort_unstable_by(|a, b| b.cmp(a));
        seqs.dedup();
        let limit = page.limit.min(MAX_VERSIONS);
        let end = (page.offset + limit).min(seqs.len());
        let mut rows = Vec::with_capacity(end.saturating_sub(page.offset));
        for &seq in seqs.get(page.offset..end).unwrap_or_default() {
            let (change, path, old_path) = self.change_at(file, seq)?;
            let (added, removed) = self.hunk_counts(seq, file)?;
            rows.push(FileVersion {
                commit: self.commit(seq as u32)?,
                path,
                old_path,
                change,
                added,
                removed,
            });
        }
        Ok(Paged {
            rows,
            next_cursor: (end < seqs.len()).then(|| format!("o{end}")),
        })
    }
}

/// Blob ids go on the wire as hex.
pub fn blob_hex(b: &[u8]) -> String {
    hex(b)
}
