//! `cartoline report` (SRV-25): `reports/<timestamp>.md` built from the last recorded failure.
//!
//! The report is the one artefact a user is asked to share, so it is built from the record's
//! allowlisted fields only: the version, the OS, the failing step, the extractor and its version,
//! the scrubbed error chain and counts. The chain is scrubbed again here and run through the
//! provider-key Redactor. Nothing is sent; the command prints the path and the issue address.

use crate::Shown;
use std::path::Path;

use cartoline_core::failure::{self, Record};
use cartoline_core::{ExitCode, Report, paths};
use cartoline_server::ai::keys::Redactor;
use serde_json::json;

use crate::data_dir;
use crate::output::Out;

/// Reports kept; older ones are deleted when a new one is written.
const KEEP: usize = 20;

pub fn run(out: &Out) -> Result<(), Report> {
    let data = data_dir()?;
    let Some(rec) = failure::last(&data) else {
        out.print(
            "no failure has been recorded, so there is nothing to report",
            json!({ "report": null }),
        );
        return Ok(());
    };
    let url = format!(
        "{}/issues/new",
        env!("CARGO_PKG_REPOSITORY").trim_end_matches('/')
    );
    let at = failure::utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .replace([':', '-'], "");
    let dir = data.join("reports");
    let file = dir.join(format!("{at}.md"));
    let io = |e: std::io::Error| Report {
        what: format!("can't write the report in {}", dir.shown()),
        why: e.to_string(),
        action: "check the folder's permissions and the free disk space".into(),
        exit_code: ExitCode::Error,
    };
    paths::create_private_dir(&dir).map_err(io)?;
    paths::write_private(&file, markdown(&rec).as_bytes()).map_err(io)?;
    prune(&dir);
    out.print(
        &format!(
            "wrote {}\nlook it over, then attach it to an issue: {url}\nnothing was sent",
            file.shown()
        ),
        json!({ "report": file.to_string_lossy(), "issue_url": url }),
    );
    Ok(())
}

/// The report text. Every field passes through [`failure::word`] or [`failure::scrub`].
pub fn markdown(rec: &Record) -> String {
    let keys = Redactor::default();
    let clean = |s: &str| keys.redact(&failure::scrub(s, &[]));
    let mut m = String::from("# Cartoline failure report\n\n");
    let mut row = |k: &str, v: String| m.push_str(&format!("- {k}: {v}\n"));
    row("version", failure::word(&rec.version));
    row(
        "os",
        format!("{} {}", failure::word(&rec.os), failure::word(&rec.arch)),
    );
    let stamp = rec
        .at
        .bytes()
        .all(|b| b.is_ascii_digit() || b"-:TZ".contains(&b));
    row(
        "when",
        if stamp {
            rec.at.clone()
        } else {
            "unknown".into()
        },
    );
    row("kind", failure::word(&rec.kind));
    row("command", failure::word(&rec.command));
    row("failing step", failure::word(&rec.step));
    if let Some(e) = &rec.extractor {
        let v = rec.extractor_version.as_deref().unwrap_or("unknown");
        row(
            "extractor",
            format!("{} {}", failure::word(e), failure::word(v)),
        );
    }
    m.push_str("\n## Error chain\n\n");
    for (i, l) in rec.chain.iter().enumerate() {
        m.push_str(&format!("{}. {}\n", i + 1, clean(l).replace('\n', " ")));
    }
    if !rec.counts.is_empty() {
        m.push_str("\n## Counts\n\n");
        for (k, v) in &rec.counts {
            m.push_str(&format!("- {}: {v}\n", failure::word(k)));
        }
    }
    m.push_str(
        "\nPaths, file names, code, commit messages, remote addresses and keys are left out.\n",
    );
    m
}

/// Deletes all but the newest [`KEEP`] reports (their names sort by time).
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<_> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    names.sort();
    let extra = names.len().saturating_sub(KEEP);
    for p in names.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
}
