//! `cartoline ai …` (AI-07, AI-08): the model providers and their keys. Nothing here opens a
//! socket. A key is read from stdin (never argv, so it stays out of shell history and `ps`); on a
//! terminal the echo is switched off for the line.

use std::io::{BufRead, IsTerminal};

use cartoline_api::types::{CliState, CliStatus};
use cartoline_core::{ExitCode, Report};
use cartoline_server::ai::cli::detect;
use cartoline_server::ai::cli::proc::EnvPolicy;
use cartoline_server::ai::keys::KeyStore;
use cartoline_server::ai::policy::{self, OutboundPolicy};
use cartoline_server::ai::registry::{self, Kind, Provider};
use serde_json::json;

use crate::output::Out;
use crate::{AiCommand, KeyCommand, data_dir};

fn fail(what: impl Into<String>, why: impl Into<String>, action: &str) -> Report {
    Report {
        what: what.into(),
        why: why.into(),
        action: action.into(),
        exit_code: ExitCode::Error,
    }
}

pub fn run(out: &Out, cmd: AiCommand) -> Result<(), Report> {
    match cmd {
        AiCommand::Providers => providers(out),
        AiCommand::Key(KeyCommand::Set { provider }) => key_set(out, &provider),
        AiCommand::Key(KeyCommand::Rm { provider }) => key_rm(out, &provider),
        AiCommand::Test { provider } => test(out, &provider),
    }
}

fn load() -> Result<(KeyStore, Vec<Provider>), Report> {
    let data = data_dir()?;
    let mut reg = registry::load(&data).map_err(|e| {
        fail(
            "providers.toml can't be read",
            e.to_string(),
            "fix the line it names, or delete the file to use the built-in providers",
        )
    })?;
    let keys = KeyStore::open(&data);
    reg.extend(keys.env_provider());
    Ok((keys, reg))
}

fn find<'a>(reg: &'a [Provider], id: &str) -> Result<&'a Provider, Report> {
    reg.iter().find(|p| p.id == id).ok_or_else(|| {
        fail(
            format!("no provider `{id}`"),
            "no built-in or providers.toml entry has that id",
            "run `cartoline ai providers`",
        )
    })
}

fn origin(p: &Provider) -> String {
    policy::parse(&p.base_url)
        .map(|u| u.origin())
        .unwrap_or_default()
}

/// An installed agent's state in a few words.
pub fn cli_words(s: &CliStatus) -> String {
    let v = s
        .version
        .as_deref()
        .map(|v| format!(" {v}"))
        .unwrap_or_default();
    let hint = s
        .hint
        .as_deref()
        .map(|h| format!(": {h}"))
        .unwrap_or_default();
    match s.state {
        CliState::Ready => format!("ready{v}"),
        CliState::NotInstalled => "not installed".into(),
        CliState::NotLoggedIn => format!("not signed in{hint}"),
        CliState::NeedsUpdate => format!("update needed{v}{hint}"),
    }
}

fn providers(out: &Out) -> Result<(), Report> {
    let (keys, reg) = load()?;
    let mut rows = registry::list(&reg, |p| keys.state(p));
    let deny: Vec<String> = reg.iter().filter_map(|p| p.key_env.clone()).collect();
    let (claude, codex) = detect::detect_both(&EnvPolicy::process(&deny));
    for r in &mut rows {
        r.cli = match r.kind {
            Kind::ClaudeCli => Some(claude.status.clone()),
            Kind::CodexCli => Some(codex.status.clone()),
            _ => None,
        };
    }
    let human: Vec<String> = rows
        .iter()
        .map(|r| match &r.cli {
            Some(s) => format!(
                "{:<12} {:<8} {:<42} agent {}",
                r.id,
                r.origin,
                "uses your plan",
                cli_words(s)
            ),
            None => format!(
                "{:<12} {:<8} {:<42} key {}",
                r.id,
                r.origin,
                r.base_url,
                if r.key_saved { r.source } else { "not saved" }
            ),
        })
        .collect();
    out.print(&human.join("\n"), json!({ "providers": rows }));
    Ok(())
}

/// One line from stdin; with a terminal on stdin, the echo is off while it is typed.
fn read_key() -> Result<String, Report> {
    let stdin = std::io::stdin();
    let tty = stdin.is_terminal();
    let stty = |arg: &str| {
        std::process::Command::new("stty")
            .arg(arg)
            .stdin(std::process::Stdio::inherit())
            .status()
            .is_ok_and(|s| s.success())
    };
    if tty {
        if !stty("-echo") {
            return Err(fail(
                "can't turn off the echo",
                "stty isn't available",
                "pipe the key in: `cartoline ai key set <provider> < keyfile`",
            ));
        }
        eprint!("key (not shown): ");
    }
    let mut line = String::new();
    let r = stdin.lock().read_line(&mut line);
    if tty {
        stty("echo");
        eprintln!();
    }
    r.map_err(|e| fail("can't read the key", e.to_string(), "try again"))?;
    Ok(line.trim_end_matches(['\n', '\r']).to_owned())
}

fn key_set(out: &Out, id: &str) -> Result<(), Report> {
    let (keys, reg) = load()?;
    let p = find(&reg, id)?;
    let key = read_key()?;
    keys.set(p, &origin(p), &key).map_err(|e| {
        fail(
            "the key wasn't saved",
            e.to_string(),
            "run `cartoline doctor`",
        )
    })?;
    out.print(&format!("saved the key for {id}"), json!({ "saved": id }));
    Ok(())
}

fn key_rm(out: &Out, id: &str) -> Result<(), Report> {
    let (keys, reg) = load()?;
    let p = find(&reg, id)?;
    keys.remove(p).map_err(|e| {
        fail(
            "the key wasn't removed",
            e.to_string(),
            "run `cartoline doctor`",
        )
    })?;
    out.print(
        &format!("removed the key for {id}"),
        json!({ "removed": id }),
    );
    Ok(())
}

/// ponytail: checks the address against the outbound policy and that a key is there; it sends no
/// request. The real round trip arrives with the provider client in the loop wave.
fn test(out: &Out, id: &str) -> Result<(), Report> {
    let (keys, reg) = load()?;
    let p = find(&reg, id)?;
    let verdict = OutboundPolicy::default().check_url(&p.base_url, p.allow_http);
    let (saved, source) = keys.state(p);
    let agent = cartoline_server::ai::cli::Flavor::of(p.kind).map(|f| {
        let deny: Vec<String> = reg.iter().filter_map(|p| p.key_env.clone()).collect();
        detect::detect(f, &EnvPolicy::process(&deny))
    });
    let ok = verdict.is_ok()
        && match &agent {
            Some(d) => d.ready(),
            None => saved || p.auth == registry::Auth::None,
        };
    let why = match (&verdict, &agent) {
        (Ok(_), Some(d)) => format!(
            "the agent's service passes the outbound policy; agent {}",
            cli_words(&d.status)
        ),
        (Ok(_), None) => format!(
            "the address passes the outbound policy; key {}",
            if saved { source } else { "not saved" }
        ),
        (Err(e), _) => e.to_string(),
    };
    out.print(
        &format!(
            "{id}: {} ({why}; no request sent)",
            if ok { "ready" } else { "not ready" }
        ),
        json!({ "id": id, "ready": ok, "detail": why, "request_sent": false }),
    );
    if ok {
        Ok(())
    } else {
        Err(fail(
            format!("{id} isn't ready"),
            why,
            "run `cartoline ai providers`",
        ))
    }
}
