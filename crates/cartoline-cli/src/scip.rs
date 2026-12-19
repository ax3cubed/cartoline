//! `cartoline scip import` and `cartoline scip export` (XS-27). Neither is in the CLI spec (3.2).
//!
//! Import reads a SCIP file the user names, as untrusted protobuf (see `cartoline_facts::scip`),
//! and attaches its documents to the blobs of one repo's tree. It takes the writer lock a sync
//! takes, so the two never write together. Export writes the index as a SCIP file the `scip` CLI
//! can read, beside its target and renamed into place.

use crate::Shown;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use cartoline_core::{ExitCode, Report, paths};
use cartoline_discovery::setup;
use cartoline_facts::scip::{Limits, ScipError};
use cartoline_index::scip::{self, ImportError};
use cartoline_query::{At, Store};
use cartoline_store::Index;
use cartoline_store::writer::WriterLock;
use serde_json::json;

use crate::output::{Out, sanitize};
use crate::{data_dir, default_index, io_report, lossy};

fn fail(what: String, why: String, action: &str, code: ExitCode) -> Report {
    Report {
        what,
        why,
        action: action.into(),
        exit_code: code,
    }
}

fn index_path(dir: &Path) -> Result<PathBuf, Report> {
    let data = data_dir()?;
    Ok(
        match setup::locate(&data, dir).map_err(|e| Report::from_error(&e))? {
            Some(ws) => paths::workspace_dir(&data, &ws.workspace_id).join("index.cartoline"),
            None => default_index(&data, dir),
        },
    )
}

pub fn import(
    out: &Out,
    dir: &Path,
    file: &Path,
    repo: &str,
    commit: Option<&str>,
) -> Result<(), Report> {
    let index = index_path(dir)?;
    let src = File::open(file).map_err(|e| io_report(format!("can't open {}", file.shown()), e))?;
    let meta = src
        .metadata()
        .map_err(|e| io_report(format!("can't read {}", file.shown()), e))?;
    if !meta.is_file() {
        return Err(fail(
            format!("{} isn't a file", file.shown()),
            "a SCIP index is one file, usually index.scip".into(),
            "pass the path of the file the indexer wrote",
            ExitCode::Usage,
        ));
    }
    let wdir = index.parent().unwrap_or(Path::new("."));
    let _lock = WriterLock::try_acquire(wdir)
        .map_err(|e| io_report("can't take the writer lock".into(), e))?
        .ok_or_else(|| {
            fail(
                "a sync is writing the index".into(),
                "an import and a sync never write together".into(),
                "wait for `cartoline sync` to finish, then import again",
                ExitCode::Error,
            )
        })?;
    let ix = Index::open_write(&index).map_err(|e| Report::from_error(&e))?;
    let sql = |e: cartoline_store::rusqlite::Error| {
        fail(
            "can't write the index".into(),
            e.to_string(),
            "run `cartoline sync`, then import again",
            ExitCode::Error,
        )
    };
    ix.conn.execute_batch("BEGIN IMMEDIATE").map_err(sql)?;
    let done = scip::import(
        &ix.conn,
        repo,
        commit,
        BufReader::new(src),
        &Limits::default(),
    );
    let r = match done {
        Ok(r) => {
            ix.conn.execute_batch("COMMIT").map_err(sql)?;
            r
        }
        Err(e) => {
            let _ = ix.conn.execute_batch("ROLLBACK");
            return Err(match e {
                ImportError::File(ScipError::TooLarge(what)) => fail(
                    format!("{} is over a limit", file.shown()),
                    format!("it is over the limit on {what}"),
                    "a SCIP index over 512 MiB, or with documents past the caps, is refused",
                    ExitCode::Error,
                ),
                ImportError::File(e) => fail(
                    format!("can't import {}", file.shown()),
                    sanitize(&e.to_string()).into_owned(),
                    "check that the file is an index.scip an indexer wrote",
                    ExitCode::Error,
                ),
                ImportError::Target(m) => fail(
                    sanitize(&m).into_owned(),
                    "the repo and commit say where the documents go".into(),
                    "run `cartoline status` to see the repos and the indexed commits",
                    ExitCode::Usage,
                ),
                ImportError::Sql(e) => sql(e),
            });
        }
    };
    out.print(
        &format!(
            "imported {} documents from {} {} into {repo}: {} held, {} already known, {} not in \
             the tree, {} with a bad path, {} occurrences ({} left out)",
            r.documents,
            sanitize(&r.tool),
            sanitize(&r.version),
            r.imported,
            r.known,
            r.unknown_paths,
            r.bad_paths,
            r.occurrences,
            r.dropped
        ),
        json!({
            "tool": r.tool, "version": r.version, "repo": repo, "seq": r.seq,
            "documents": r.documents, "imported": r.imported, "known": r.known,
            "unknown_paths": r.unknown_paths, "bad_paths": r.bad_paths,
            "occurrences": r.occurrences, "dropped": r.dropped,
        }),
    );
    Ok(())
}

pub fn export(
    out: &Out,
    dir: &Path,
    repo: &str,
    at: Option<&str>,
    file: &Path,
) -> Result<(), Report> {
    let index = index_path(dir)?;
    let at = At::parse(at.unwrap_or("now")).map_err(|e| Report::from_error(&e))?;
    let store = Store::open_path(&index).map_err(|e| Report::from_error(&e))?;
    // Beside the target, renamed into place: a failed export leaves no half file under its name.
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".partial");
    let tmp = PathBuf::from(tmp);
    let sink =
        File::create(&tmp).map_err(|e| io_report(format!("can't write {}", file.shown()), e))?;
    let mut w = BufWriter::new(sink);
    let done = store.scip_export(repo, &at, &mut w);
    let r = match done {
        Ok(r) => r,
        Err(e) => {
            drop(w);
            let _ = std::fs::remove_file(&tmp);
            return Err(Report::from_error(&e));
        }
    };
    let finish = w
        .into_inner()
        .map_err(|e| e.into_error())
        .and_then(|f| f.sync_all())
        .and_then(|()| std::fs::rename(&tmp, file));
    if let Err(e) = finish {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_report(format!("can't write {}", file.shown()), e));
    }
    out.print(
        &format!(
            "wrote {}: {} documents, {} occurrences, {} bytes",
            file.shown(),
            r.documents,
            r.occurrences,
            r.bytes
        ),
        json!({
            "file": lossy(file), "repo": repo, "documents": r.documents,
            "occurrences": r.occurrences, "bytes": r.bytes,
        }),
    );
    Ok(())
}
