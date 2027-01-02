//! AI-04: the run API. `POST /api/v1/w/{ws}/ask/runs` starts a run and answers with its event
//! stream; `GET …/runs/{id}/events?after=` reattaches; `DELETE …/runs/{id}` stops it.
//!
//! A run is a task of its own that appends its events to a log; every stream is a reader of that
//! log. Ruling N8, recommended default: only Stop cancels. A dropped connection ends a reader, not
//! the run, which is bounded by its limits and can be reattached to (FE-20). With no provider the
//! run is the engine's answer: run.started, plan, tool.call and tool.result for each tool, answer,
//! done. The request carries no base URL and no key, ever: the body is a closed schema.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use cartoline_api::events::{RunActor, RunEvent, RunStatus};
use cartoline_api::types::{
    ApiError, AskCommand, ErrorCode, McpToolName, Problem, RemovedSentence, RunRequest, Sentence,
};
use cartoline_core::{LinkId, NodeId};
use cartoline_query::{At, Limits, Snapshot, parse_instant};
use cartoline_store::rusqlite;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::watch;

use super::agent;
use super::budget;
use super::cite::{Checker, SnapIndex};
use super::engine::{self, Opts};
use super::history;
use super::inspect;
use super::tools::{AskTools, Handle, at_arg};
use crate::mcp::Tools;
use crate::routes::{App, body, error, json as json_response};

/// Two runs at once in a process; a third is refused (SRV-19 proposed four per workspace).
pub const MAX_RUNS: usize = 2;
/// The question, in characters.
pub const MAX_QUESTION: usize = 4_000;
/// The request body, in bytes.
pub const MAX_BODY: usize = 64 * 1024;
/// `@` picks per question.
const MAX_MENTIONS: usize = 20;
/// A run ends at this wall-clock time, however far it got.
pub const WALL_CLOCK: Duration = Duration::from_secs(120);
/// Model round trips and output tokens per run. ponytail: nothing counts them until a provider
/// can run (AI-08); the engine makes none.
pub const MAX_ROUND_TRIPS: u32 = 6;
pub const MAX_OUTPUT_TOKENS: u32 = 2_000;
/// Finished runs kept for a late reattach.
const KEEP: usize = 16;
const HEARTBEAT: Duration = Duration::from_secs(15);

/// One run: its events so far, and what ends it.
pub struct Run {
    pub id: String,
    pub(super) cancel: Arc<AtomicBool>,
    timed_out: AtomicBool,
    /// SSE `(event, data)` in order; an event's id is its position, counting from 1.
    log: Mutex<Vec<(String, String)>>,
    done: AtomicBool,
    tx: watch::Sender<usize>,
}

impl Run {
    pub(super) fn push(&self, e: &RunEvent) {
        let v = serde_json::to_value(e).unwrap_or_default();
        let name = v["event"].as_str().unwrap_or("message").to_owned();
        let terminal = matches!(e, RunEvent::Done { .. });
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.push((name, v["data"].to_string()));
        if terminal {
            self.done.store(true, Ordering::SeqCst);
        }
        let n = log.len();
        drop(log);
        self.tx.send_replace(n);
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    /// Stop: the run ends at its next step and says `stopped`.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// The events from position `after` on, as `(event, data)`; for tests and reattaching.
    pub fn events(&self, after: usize) -> Vec<(String, String)> {
        let log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.iter().skip(after).cloned().collect()
    }
}

#[derive(Default)]
pub struct Runs {
    /// Tests: a run waits here, as a long one would, until it is stopped or this is cleared.
    #[cfg(test)]
    hold: AtomicBool,
    /// Tests: how many runs have reached the hold.
    #[cfg(test)]
    held: AtomicUsize,
    live: AtomicUsize,
    next: AtomicU64,
    /// The provider a run uses after the engine, when one is ready (AI-13).
    // Tests and `run_local` set it; unset, `App::model` builds the real client from the saved
    // selection.
    model: Mutex<Option<agent::Model>>,
    /// `set_model` was called, so the model (or its absence) is the caller's and `App::model` does
    /// not fall back to the saved selection: `--no-model` and the tests rely on it.
    fixed: AtomicBool,
    map: Mutex<Kept>,
}

/// The runs by id, and their ids oldest first.
type Kept = (HashMap<String, Arc<Run>>, VecDeque<String>);

/// Decrements the live count when the run's thread ends, however it ends.
struct Live(Arc<App>);

impl Drop for Live {
    fn drop(&mut self) {
        self.0.ask.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Runs {
    /// Runs whose thread is still working: the number Stop must bring down within a second.
    pub fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    pub fn set_model(&self, m: Option<agent::Model>) {
        self.fixed.store(true, Ordering::SeqCst);
        *self.model.lock().unwrap_or_else(|p| p.into_inner()) = m;
    }

    pub(crate) fn model(&self) -> Option<agent::Model> {
        self.model.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub(crate) fn is_fixed(&self) -> bool {
        self.fixed.load(Ordering::SeqCst)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Run>> {
        self.map
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .0
            .get(id)
            .cloned()
    }

    fn reserve(&self) -> bool {
        let mut n = self.live.load(Ordering::SeqCst);
        while n < MAX_RUNS {
            match self
                .live
                .compare_exchange(n, n + 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return true,
                Err(now) => n = now,
            }
        }
        false
    }

    fn remember(&self, run: Arc<Run>) {
        let mut m = self.map.lock().unwrap_or_else(|p| p.into_inner());
        m.1.push_back(run.id.clone());
        m.0.insert(run.id.clone(), run);
        // Only finished runs are forgotten, oldest first.
        while m.1.len() > KEEP {
            let Some(i) =
                m.1.iter()
                    .position(|id| m.0.get(id).is_none_or(|r| r.is_done()))
            else {
                break;
            };
            if let Some(id) = m.1.remove(i) {
                m.0.remove(&id);
            }
        }
    }

    fn id(&self) -> String {
        let mut b = [0u8; 6];
        getrandom::fill(&mut b).expect("the OS random source");
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        format!("r{}-{hex}", self.next.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

/// A history write that failed never fails the run; the text it names stays out of the log.
fn note(what: &str, r: rusqlite::Result<()>) {
    if let Err(e) = r {
        tracing::warn!(error = %e, "ask history {what} failed");
    }
}

fn problem(e: &ApiError) -> Problem {
    Problem {
        what: e.what.clone(),
        why: e.why.clone(),
        action: e.action.clone(),
    }
}

pub(super) fn tool_name(s: &str) -> McpToolName {
    match s {
        "find" => McpToolName::Find,
        "describe" => McpToolName::Describe,
        "neighbors" => McpToolName::Neighbors,
        "path" => McpToolName::Path,
        _ => McpToolName::Impact,
    }
}

/// Everything the run does, on a blocking thread: the engine is synchronous and reads one snapshot.
fn execute(app: &App, run: &Run, ws: &str, req: &RunRequest, thread: String) {
    let started = Instant::now();
    let turn_id = format!("{}-t1", run.id);
    // AI-20: the policy judges the provider's address by name, before anything resolves or connects.
    let mut blocked: Option<String> = None;
    let model = app.model().filter(|m| {
        let pol = crate::ai::routes::outbound_policy(&app.data_dir, None);
        blocked = pol
            .check_url(&m.base_url, m.allow_http)
            .err()
            .map(|e| e.to_string());
        blocked.is_none()
    });
    if model.is_none() && blocked.is_none() && !app.ask.is_fixed() {
        // A chosen installed agent that isn't ready (signed out, removed): say so.
        blocked = crate::ai::provider::unready_agent(
            &app.data_dir,
            &app.keys,
            &crate::ai::cli::proc::EnvPolicy::process,
        );
    }
    let model = model.map(|mut m| {
        m.ultra = req.ultra;
        m.factor = budget::factor(&app.data_dir, ws, &m.name);
        m
    });
    run.push(&RunEvent::RunStarted {
        run_id: run.id.clone(),
        thread_id: thread.clone(),
        turn_id: turn_id.clone(),
        model: model.as_ref().map(|m| m.name.clone()),
    });
    // AI-06: a running row now, so a crash leaves a stub; the whole turn when the run ends.
    note(
        "begin",
        history::begin(
            &app.data_dir,
            ws,
            &thread,
            &turn_id,
            &req.question,
            req.at.as_deref(),
        ),
    );
    let fail = |p: Problem, status: RunStatus| {
        note(
            "end",
            history::end_bare(
                &app.data_dir,
                ws,
                &turn_id,
                history::End::Failed,
                started.elapsed().as_millis() as u64,
            ),
        );
        run.push(&RunEvent::Error(p));
        run.push(&RunEvent::Done {
            status,
            stats: json!({}),
        });
    };
    let store = match app.store(ws) {
        Ok(s) => s,
        Err(e) => return fail(problem(&e.to_api()), RunStatus::Failed),
    };
    let snap = match store.snapshot(Limits::default()) {
        Ok(s) => s,
        Err(e) => return fail(problem(&e.to_api()), RunStatus::Failed),
    };
    let fresh = match crate::sync::freshness(&app.data_dir, ws, &snap) {
        Ok(f) => f,
        Err(e) => return fail(problem(&e.to_api()), RunStatus::Failed),
    };
    // The date asked about: now, a time, or a commit's own.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let t_ms = match req.at.as_deref().map(At::parse) {
        None | Some(Ok(At::Now)) => None,
        Some(Ok(At::Time(s))) => Some(s * 1000),
        Some(Ok(At::Sha(sha))) => match snap.commit_by_sha(&sha) {
            Ok(c) => parse_instant(&c.date).map(|s| s * 1000),
            Err(e) => return fail(problem(&e.to_api()), RunStatus::Failed),
        },
        Some(Err(e)) => return fail(problem(&e.to_api()), RunStatus::Failed),
    };
    #[cfg(test)]
    {
        app.ask.held.fetch_add(1, Ordering::SeqCst);
        while app.ask.hold.load(Ordering::SeqCst) && !run.cancel.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let mut tools = Tools::new(app.data_dir.clone(), app.data_dir.clone());
    tools.ensure_fresh = false;
    let mut ask =
        AskTools::new(&tools, &snap, ws, fresh, at_arg(t_ms)).cancel_on(run.cancel.clone());
    let (tool, question) = engine::parse_command(&req.question);
    let mut answer = engine::ask(
        &mut ask,
        question,
        &Opts {
            ids: req.mentions.iter().map(|n| n.0.clone()).collect(),
            tool,
            now_ms,
            t_ms,
        },
        &mut |plan| {
            run.push(&RunEvent::Plan {
                steps: engine::plan_steps(plan),
            });
        },
    );
    if run.timed_out.load(Ordering::SeqCst) {
        return fail(
            Problem {
                what: "the run ran past 120 s".into(),
                why: "each run has a time limit".into(),
                action: "ask a narrower question".into(),
            },
            RunStatus::Failed,
        );
    }
    // G5: every sentence is checked against this turn's table, whoever worded it. Rule 2 reads
    // the index as it is now, which a writer may have moved since the turn's snapshot.
    let (checked, mut removed) = match store.snapshot(Limits::default()) {
        Ok(now) => check_answer(
            &answer.sentences,
            ask.table.rows(),
            t_ms.unwrap_or(now_ms),
            &now,
        ),
        Err(_) => check_answer(
            &answer.sentences,
            ask.table.rows(),
            t_ms.unwrap_or(now_ms),
            &snap,
        ),
    };
    answer.sentences = checked;
    // A stopped turn keeps its calls and plan but no answer: it never said one.
    let record = |end: history::End,
                  sentences: &[Sentence],
                  model: Option<String>,
                  ask: &AskTools<'_, '_>,
                  cap: Option<&inspect::Captured>,
                  left_out: u32,
                  removed: &[RemovedSentence]| {
        let said = end == history::End::Done;
        let table = ask.table.to_json();
        note(
            "end",
            history::finish(
                &app.data_dir,
                ws,
                &turn_id,
                &history::Finished {
                    end,
                    plan: json!(answer.plan).as_str().map(str::to_owned),
                    answer: if said { sentences } else { &[] },
                    nodes: if said { &answer.nodes } else { &[] },
                    links: if said { &answer.links } else { &[] },
                    handles: table["handles"].clone(),
                    calls: &ask.log,
                    model,
                    fact_hash: format!("g{}", snap.generation),
                    ms: started.elapsed().as_millis() as u64,
                },
            ),
        );
        // AI-17: what the model was given and what became of each row, kept with the turn.
        let cited: std::collections::HashSet<&str> = if said {
            sentences
                .iter()
                .flat_map(|s| s.cites.iter().map(String::as_str))
                .collect()
        } else {
            Default::default()
        };
        note(
            "context",
            inspect::save(
                &app.data_dir,
                ws,
                &turn_id,
                cap,
                ask.table.rows(),
                &ask.log,
                &cited,
                left_out,
                removed,
            ),
        );
    };
    if run.cancel.load(Ordering::SeqCst) {
        record(
            history::End::Stopped,
            &answer.sentences,
            None,
            &ask,
            None,
            ask.table.left_out,
            &removed,
        );
        return run.push(&RunEvent::Done {
            status: RunStatus::Stopped,
            stats: json!({"tool_calls": ask.log.len()}),
        });
    }
    for c in &ask.log {
        run.push(&RunEvent::ToolCall {
            call_id: c.call_id.clone(),
            tool: tool_name(&c.tool),
            args: c.args.clone(),
            by: RunActor::Engine,
        });
        run.push(&RunEvent::ToolResult {
            call_id: c.call_id.clone(),
            rows: c.rows,
            handles: c.handles.clone(),
            ms: c.ms,
        });
    }
    // The engine's answer goes out at once; the model, when there is one, comes after it.
    run.push(&RunEvent::Answer {
        sentences: answer.sentences.clone(),
        nodes: answer.nodes.iter().cloned().map(NodeId).collect(),
        links: answer.links.iter().cloned().map(LinkId).collect(),
    });
    let mut status = RunStatus::Done;
    if let Some(why) = blocked {
        run.push(&RunEvent::Notice {
            text: format!("Ask didn't call the model: {why}. The map's own answer stands."),
        });
        status = RunStatus::Fallback;
    }
    let mut final_sentences = answer.sentences.clone();
    let mut extra = json!({});
    let mut left_out = ask.table.left_out;
    let mut captured = None;
    let mut context_left_out = ask.table.left_out;
    if let Some(m) = &model {
        let date = engine::fmt_dmy(t_ms.unwrap_or(now_ms));
        // The checker reads the index as it is when the model finishes.
        let check = |table: &[Handle], text: &str| match store.snapshot(Limits::default()) {
            Ok(now) => {
                Checker::new(table, t_ms.unwrap_or(now_ms), &SnapIndex(&now)).check_text(text)
            }
            Err(_) => {
                Checker::new(table, t_ms.unwrap_or(now_ms), &SnapIndex(&snap)).check_text(text)
            }
        };
        let rep = agent::run(run, m, &mut ask, &check, question, &date);
        extra = json!({"model": m.name, "rounds": rep.rounds, "usage": rep.usage});
        // An installed agent's start-up cost, measured per round: the first round's numbers and
        // every round's, so a warm session can be judged on real runs.
        if let Some(first) = rep.timing.first() {
            tracing::info!(
                spawn_ms = first.spawn_ms,
                first_token_ms = first.first_token_ms,
                rounds = rep.timing.len(),
                "installed agent timing"
            );
            extra["spawn_ms"] = json!(first.spawn_ms);
            extra["first_token_ms"] = json!(first.first_token_ms);
            extra["timing"] = json!(rep.timing);
        }
        left_out += rep.dropped;
        if let Some(c) = &rep.context {
            context_left_out = c.left_out;
        }
        captured = rep.context;
        note(
            "usage",
            budget::record(
                &app.data_dir,
                ws,
                &turn_id,
                &m.name,
                &rep.usage,
                rep.estimated,
                rep.budget,
                rep.first_reported,
                m.factor,
            ),
        );
        match rep.outcome {
            agent::Outcome::Model(s, r) => {
                final_sentences = s;
                removed = r;
            }
            agent::Outcome::Fallback => status = RunStatus::Fallback,
            agent::Outcome::Stopped => {
                if run.timed_out.load(Ordering::SeqCst) {
                    return fail(
                        Problem {
                            what: "the run ran past 120 s".into(),
                            why: "each run has a time limit".into(),
                            action: "ask a narrower question".into(),
                        },
                        RunStatus::Failed,
                    );
                }
                record(
                    history::End::Stopped,
                    &final_sentences,
                    Some(m.name.clone()),
                    &ask,
                    captured.as_ref(),
                    context_left_out,
                    &removed,
                );
                return run.push(&RunEvent::Done {
                    status: RunStatus::Stopped,
                    stats: json!({"tool_calls": ask.log.len()}),
                });
            }
        }
    }
    record(
        history::End::Done,
        &final_sentences,
        model.as_ref().map(|m| m.name.clone()),
        &ask,
        captured.as_ref(),
        context_left_out,
        &removed,
    );
    let table = ask.table.to_json();
    run.push(&RunEvent::Done {
        status,
        stats: json!({
            "plan": answer.plan,
            "title": answer.title,
            "steps": answer.steps,
            "tool_calls": ask.log.len(),
            "handles": table["handles"],
            "left_out": left_out,
            // Board G13's "6 of 7 kept" row and its removal notice: the sentences kept, the
            // ones removed, and every citation that fell with them.
            "kept": final_sentences.len(),
            "removed": removed.len(),
            "dropped": removed.iter().flat_map(|r| &r.cites).collect::<Vec<_>>(),
            "uncited": removed.iter().filter(|r| r.cites.is_empty()).count(),
            "ms": started.elapsed().as_millis() as u64,
            "agent": extra,
        }),
    });
}

/// The sentences as the checker leaves them: only the citations that stood, and a sentence the
/// four rules of G5 do not support removed, returned beside the answer.
fn check_answer(
    sentences: &[Sentence],
    table: &[Handle],
    at_ms: i64,
    index: &Snapshot<'_>,
) -> (Vec<Sentence>, Vec<RemovedSentence>) {
    let index = SnapIndex(index);
    let mut checker = Checker::new(table, at_ms, &index).engine_wording();
    let (mut kept, mut removed) = (Vec::new(), Vec::new());
    for s in sentences {
        // The engine words only what its rows say. A line that names no row (a count, a
        // "nothing found") has no handle to check, so it stays as it is; a line that cites is
        // held to the rules. Model text has no such pass: it goes through `Checker::check_text`.
        if s.cites.is_empty() {
            kept.push(s.clone());
            continue;
        }
        let c = checker.check_one(s.p, &s.text, &s.cites);
        if c.supported {
            kept.push(Sentence {
                p: s.p,
                text: s.text.clone(),
                cites: c.kept(),
            });
        } else {
            removed.push(c.removed());
        }
    }
    (kept, removed)
}

/// Starts a run of `req` on workspace `ws`; `None` when two are already running.
pub fn start(app: &Arc<App>, ws: &str, req: RunRequest) -> Option<Arc<Run>> {
    if !app.ask.reserve() {
        return None;
    }
    let (tx, _) = watch::channel(0);
    let run = Arc::new(Run {
        id: app.ask.id(),
        cancel: Arc::new(AtomicBool::new(false)),
        timed_out: AtomicBool::new(false),
        log: Mutex::new(Vec::new()),
        done: AtomicBool::new(false),
        tx,
    });
    app.ask.remember(run.clone());
    let thread = req
        .thread_id
        .clone()
        .unwrap_or_else(|| format!("th-{}", run.id));
    let ws2 = ws.to_owned();
    let (a, r, ws) = (app.clone(), run.clone(), ws.to_owned());
    let live = Live(app.clone());
    let work = tokio::task::spawn_blocking(move || {
        let _live = live;
        execute(&a, &r, &ws, &req, thread);
    });
    // The watchdog: past the wall clock the run is told to stop; a panic is an error, not silence.
    let (r, app2, ws2) = (run.clone(), app.clone(), ws2);
    tokio::spawn(async move {
        let mut work = work;
        let res = tokio::select! {
            res = &mut work => res,
            () = tokio::time::sleep(WALL_CLOCK) => {
                r.timed_out.store(true, Ordering::SeqCst);
                r.cancel.store(true, Ordering::SeqCst);
                work.await
            }
        };
        if res.is_err() && !r.is_done() {
            tracing::error!("an ask run panicked");
            note(
                "end",
                history::end_bare(
                    &app2.data_dir,
                    &ws2,
                    &format!("{}-t1", r.id),
                    history::End::Failed,
                    0,
                ),
            );
            r.push(&RunEvent::Error(problem(&ApiError::new(
                ErrorCode::Internal,
                "the run failed",
                "something went wrong inside the server",
                "ask again",
            ))));
            r.push(&RunEvent::Done {
                status: RunStatus::Failed,
                stats: json!({}),
            });
        }
    });
    Some(run)
}

/// A reader of the run's log from position `after`: it ends when the run's `done` has been sent.
fn stream(run: Arc<Run>, after: usize) -> Response {
    let rx = run.tx.subscribe();
    let s = futures_util::stream::unfold((run, after, rx), |(run, idx, mut rx)| async move {
        loop {
            {
                let log = run.log.lock().unwrap_or_else(|p| p.into_inner());
                if let Some((name, data)) = log.get(idx) {
                    let e = Event::default()
                        .id((idx + 1).to_string())
                        .event(name)
                        .data(data);
                    drop(log);
                    return Some((Ok::<_, Infallible>(e), (run, idx + 1, rx)));
                }
                if run.is_done() {
                    return None;
                }
            }
            if rx.changed().await.is_err() {
                return None;
            }
        }
    });
    Sse::new(s)
        .keep_alive(KeepAlive::new().interval(HEARTBEAT).text(""))
        .into_response()
}

fn refuse(code: ErrorCode, what: &str, why: &str, action: &str) -> Response {
    error(&ApiError::new(code, what, why, action))
}

/// The limits every entry shares (the route and `cartoline ask`): `None` when the request is fine.
pub fn invalid(req: &RunRequest) -> Option<ApiError> {
    let bad = |what: &str, why: &str, action: &str| {
        Some(ApiError::new(ErrorCode::BadRequest, what, why, action))
    };
    if req.question.trim().is_empty() || req.question.chars().count() > MAX_QUESTION {
        return bad(
            "the question is empty or too long",
            &format!("a question is 1 to {MAX_QUESTION} characters"),
            "shorten it",
        );
    }
    if req.mentions.len() > MAX_MENTIONS
        || req.thread_id.as_deref().is_some_and(|t| {
            t.len() > 64
                || !t
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    {
        return bad(
            "the mentions or the thread id are not valid",
            &format!(
                "a question names at most {MAX_MENTIONS} nodes, and a thread id is up to 64 letters, digits, - and _"
            ),
            "pick fewer nodes, or start a new thread",
        );
    }
    match req.at.as_deref().map(At::parse) {
        Some(Err(e)) => Some(e.to_api()),
        _ => None,
    }
}

/// The model the saved selection names, on the real provider client, for a run in this process.
/// `name` replaces the selection's model id (`--model`).
pub fn local_model(data: &std::path::Path, name: Option<&str>) -> Option<agent::Model> {
    let keys = crate::ai::keys::KeyStore::open(data);
    let mut m = crate::ai::provider::selected_model(data, &keys)?;
    if let Some(n) = name {
        m.name = n.to_owned();
    }
    Some(m)
}

/// AI-18: one run in this process, with no listener and no HTTP: the same `start` and `execute`
/// the route uses, so the answer and the stored turn are the same. `on_event` gets each event as
/// `(name, data)` in order. Ctrl-C stops the run, which stores a stopped turn.
pub fn run_local(
    data: &std::path::Path,
    ws: &str,
    req: RunRequest,
    model: Option<agent::Model>,
    mut on_event: impl FnMut(&str, &str),
) -> Result<(), ApiError> {
    let internal = |why: String| {
        ApiError::new(
            ErrorCode::Internal,
            "the run didn't start",
            &why,
            "ask again",
        )
    };
    if let Some(e) = invalid(&req) {
        return Err(e);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| internal(e.to_string()))?;
    let info = crate::ServerInfo {
        pid: std::process::id(),
        host: std::net::Ipv4Addr::LOCALHOST.into(),
        port: 0,
        token: String::new(),
        version: String::new(),
    };
    let app = Arc::new(App::new(data.to_owned(), None, &info));
    app.ask.set_model(model);
    let out = rt.block_on(async {
        let run = start(&app, ws, req).ok_or_else(|| internal("another run is live".into()))?;
        let mut sigint = std::pin::pin!(tokio::signal::ctrl_c());
        let (mut seen, mut stopped) = (0, false);
        loop {
            let done = run.is_done();
            for (name, data) in run.events(seen) {
                seen += 1;
                on_event(&name, &data);
            }
            if done {
                return Ok(());
            }
            tokio::select! {
                _ = &mut sigint, if !stopped => { run.stop(); stopped = true; }
                () = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        }
    });
    // A blocking job that outlives the run is left behind rather than waited on.
    rt.shutdown_timeout(Duration::from_secs(1));
    out
}

/// `POST /api/v1/w/{ws}/ask/runs`.
pub async fn post(State(app): State<Arc<App>>, Path(ws): Path<String>, bytes: Bytes) -> Response {
    let req: RunRequest = match body(&bytes) {
        Ok(r) => r,
        Err(e) => return e,
    };
    if let Some(e) = invalid(&req) {
        return error(&e);
    }
    if !app.workspace_ids().contains(&ws) {
        return refuse(
            ErrorCode::NotFound,
            "no such workspace",
            "the workspace isn't registered here",
            "pick one from GET /api/v1/workspaces",
        );
    }
    match start(&app, &ws, req) {
        Some(run) => stream(run, 0),
        None => refuse(
            ErrorCode::TooManyRequests,
            "two questions are already running",
            &format!("the server runs {MAX_RUNS} Ask runs at a time"),
            "wait for one to finish, or stop it",
        ),
    }
}

#[derive(Deserialize)]
pub struct After {
    after: Option<usize>,
}

fn no_run() -> Response {
    refuse(
        ErrorCode::NotFound,
        "no such run",
        "it never started here, or it finished long ago",
        "ask again",
    )
}

/// `GET /api/v1/w/{ws}/ask/runs/{id}/events?after=`: reattach to a run, from the event after `after`.
pub async fn events(
    State(app): State<Arc<App>>,
    Path((_ws, id)): Path<(String, String)>,
    Query(q): Query<After>,
) -> Response {
    match app.ask.get(&id) {
        Some(run) => stream(run, q.after.unwrap_or(0)),
        None => no_run(),
    }
}

/// `DELETE /api/v1/w/{ws}/ask/runs/{id}`: Stop.
pub async fn stop(
    State(app): State<Arc<App>>,
    Path((_ws, id)): Path<(String, String)>,
) -> Response {
    match app.ask.get(&id) {
        Some(run) => {
            run.stop();
            let mut res = Response::new(axum::body::Body::empty());
            *res.status_mut() = StatusCode::NO_CONTENT;
            res
        }
        None => no_run(),
    }
}

/// `GET /api/v1/w/{ws}/ask/commands`.
pub async fn commands() -> Response {
    let rows: Vec<AskCommand> = engine::COMMANDS
        .iter()
        .map(|(name, summary)| AskCommand {
            name: format!("/{name}"),
            summary: (*summary).to_owned(),
        })
        .collect();
    json_response(
        StatusCode::OK,
        &cartoline_api::types::Envelope::new(0, rows),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const WS: &str = "northwind";

    /// An app over the northwind fixture, and the runtime its runs live on.
    fn app() -> (tempfile::TempDir, Arc<App>, tokio::runtime::Runtime) {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        let dir = cartoline_core::paths::workspace_dir(&data, WS);
        std::fs::create_dir_all(&dir).unwrap();
        let built = tempfile::tempdir().unwrap();
        let ix = cartoline_fixtures::index(&cartoline_fixtures::northwind(), built.path());
        std::fs::copy(ix, dir.join("index.cartoline")).unwrap();
        let info = crate::ServerInfo {
            pid: 1,
            host: std::net::Ipv4Addr::LOCALHOST.into(),
            port: 1,
            token: "t".into(),
            version: "t".into(),
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        (d, Arc::new(App::new(data, None, &info)), rt)
    }

    fn req(q: &str) -> RunRequest {
        RunRequest {
            question: q.into(),
            at: None,
            thread_id: None,
            mentions: vec![],
            ultra: false,
        }
    }

    fn wait(run: &Run, secs: u64) {
        let end = Instant::now() + Duration::from_secs(secs);
        while !run.is_done() {
            assert!(Instant::now() < end, "the run didn't finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn names(run: &Run) -> Vec<String> {
        run.events(0).into_iter().map(|e| e.0).collect()
    }

    /// G5 runs over the engine's own wording too: what the rows say stands, and every sentence
    /// that cites a handle keeps only handles of this turn.
    #[test]
    fn the_engine_answer_passes_the_four_rules() {
        let (_d, app, rt) = app();
        for q in [
            "What breaks if I change schema.ts?",
            "what does checkout.ts do",
            "how does checkout reach stripeadapter?",
            "what changed in the last 90 days",
            "when did checkout.ts first import schema.ts",
        ] {
            let run = rt.block_on(async { start(&app, WS, req(q)) }).unwrap();
            wait(&run, 20);
            let ev = run.events(0);
            let answer: Value = serde_json::from_str(&ev[ev.len() - 2].1).unwrap();
            let done: Value = serde_json::from_str(&ev[ev.len() - 1].1).unwrap();
            let handles = done["stats"]["handles"].as_array().unwrap();
            // Nothing the engine said was removed, and no sentence carries a flag.
            assert_eq!(done["stats"]["removed"], 0, "{q}");
            for s in answer["sentences"].as_array().unwrap() {
                assert!(s.get("supported").is_none(), "{q}: {s}");
                for c in s["cites"].as_array().unwrap() {
                    assert!(handles.iter().any(|h| h["handle"] == *c), "{q}: {c}");
                }
            }
        }
    }

    #[test]
    fn with_no_provider_a_question_streams_the_engine_answer() {
        let (_d, app, rt) = app();
        let run = rt.block_on(async { start(&app, WS, req("What breaks if I change schema.ts?")) });
        let run = run.unwrap();
        wait(&run, 20);
        assert_eq!(
            names(&run),
            [
                "run.started",
                "plan",
                "tool.call",
                "tool.result",
                "answer",
                "done"
            ]
        );
        let ev = run.events(0);
        let done: Value = serde_json::from_str(&ev[5].1).unwrap();
        assert_eq!(done["status"], "done");
        assert_eq!(done["stats"]["plan"], "impact");
        let answer: Value = serde_json::from_str(&ev[4].1).unwrap();
        let cites: Vec<&str> = answer["sentences"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["cites"].as_array().unwrap())
            .map(|c| c.as_str().unwrap())
            .collect();
        assert!(!cites.is_empty());
        let handles = done["stats"]["handles"].as_array().unwrap();
        for c in cites {
            assert!(handles.iter().any(|h| h["handle"] == c), "{c}");
        }
        // The call and its result agree, and the call says the engine made it.
        let call: Value = serde_json::from_str(&ev[2].1).unwrap();
        let result: Value = serde_json::from_str(&ev[3].1).unwrap();
        assert_eq!(
            (call["by"].as_str(), call["tool"].as_str()),
            (Some("engine"), Some("impact"))
        );
        assert_eq!(call["call_id"], result["call_id"]);
        // A finished run frees its slot.
        let end = Instant::now() + Duration::from_secs(1);
        while app.ask.live() > 0 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn stop_frees_the_run_within_a_second_and_the_third_run_is_refused() {
        let (_d, app, rt) = app();
        app.ask.hold.store(true, Ordering::SeqCst);
        let a = rt.block_on(async { start(&app, WS, req("what does checkout.ts do")) });
        let b = rt.block_on(async { start(&app, WS, req("what does checkout.ts do")) });
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(app.ask.live(), 2);
        assert!(
            rt.block_on(async { start(&app, WS, req("a third")) })
                .is_none(),
            "two at a time"
        );
        // The second counts from when both runs wait, as a long one would: before that they are
        // still opening the index and reading git, which takes longer than that on a busy Windows
        // runner.
        until("both runs wait", || {
            app.ask.held.load(Ordering::SeqCst) == 2
        });
        let t = Instant::now();
        a.stop();
        b.stop();
        while app.ask.live() > 0 {
            assert!(t.elapsed() < Duration::from_secs(1), "still live after 1 s");
            std::thread::sleep(Duration::from_millis(5));
        }
        wait(&a, 1);
        wait(&b, 1);
        let done: Value = serde_json::from_str(&a.events(0).last().unwrap().1).unwrap();
        assert_eq!(done["status"], "stopped");
        // The slot is free again.
        app.ask.hold.store(false, Ordering::SeqCst);
        let c = rt.block_on(async { start(&app, WS, req("what does checkout.ts do")) });
        wait(&c.unwrap(), 20);
    }

    fn turn_status(app: &App, turn: &str) -> Option<String> {
        let c = crate::activity::open(&app.data_dir, WS).unwrap().unwrap();
        c.query_row("SELECT status FROM ask_turn WHERE id = ?1", [turn], |r| {
            r.get(0)
        })
        .ok()
    }

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_finished_run_writes_one_turn_and_stop_writes_a_stopped_one() {
        let (_d, app, rt) = app();
        let mut r = req("What breaks if I change schema.ts?");
        r.thread_id = Some("th-a".into());
        let run = rt.block_on(async { start(&app, WS, r) }).unwrap();
        wait(&run, 20);
        let t = history::get(&app.data_dir, WS, "th-a").unwrap().unwrap();
        assert_eq!(t.turns.len(), 1);
        let turn = &t.turns[0];
        assert_eq!(turn.question, "What breaks if I change schema.ts?");
        assert!(!turn.answer.is_empty() && !turn.tool_calls.is_empty());
        assert!(turn.citations.iter().all(|c| c.checked && c.node.is_some()));
        let c = crate::activity::open(&app.data_dir, WS).unwrap().unwrap();
        let plan: String = c
            .query_row("SELECT plan FROM ask_turn", [], |r| r.get(0))
            .unwrap();
        assert_eq!(plan, "impact");
        drop(c);
        assert_eq!(
            turn_status(&app, &format!("{}-t1", run.id)).as_deref(),
            Some("done")
        );

        app.ask.hold.store(true, Ordering::SeqCst);
        let mut r = req("what does checkout.ts do");
        r.thread_id = Some("th-b".into());
        let run = rt.block_on(async { start(&app, WS, r) }).unwrap();
        let id = format!("{}-t1", run.id);
        // While it runs, its row is a visible stub.
        until("no running row", || {
            turn_status(&app, &id).as_deref() == Some("running")
        });
        run.stop();
        wait(&run, 2);
        until("no stopped row", || {
            turn_status(&app, &id).as_deref() == Some("stopped")
        });
        let t = history::get(&app.data_dir, WS, "th-b").unwrap().unwrap();
        assert_eq!(t.turns.len(), 1);
        assert!(t.turns[0].answer.is_empty(), "a stopped turn said nothing");
    }

    #[test]
    fn a_dropped_connection_does_not_cancel_and_a_reader_can_reattach() {
        let (_d, app, rt) = app();
        app.ask.hold.store(true, Ordering::SeqCst);
        let run = rt
            .block_on(async { start(&app, WS, req("what does checkout.ts do")) })
            .unwrap();
        // A reader that came and went (the stream is only a view of the log).
        rt.block_on(async { drop(stream(run.clone(), 0)) });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!run.is_done() && !run.cancel.load(Ordering::SeqCst));
        app.ask.hold.store(false, Ordering::SeqCst);
        wait(&run, 20);
        let all = run.events(0);
        assert_eq!(run.events(2), all[2..], "after=2 gives the rest");
        assert_eq!(all[0].0, "run.started");
        assert_eq!(all.last().unwrap().0, "done");
        assert!(app.ask.get(&run.id).is_some());
        assert!(app.ask.get("nope").is_none());
    }

    #[test]
    fn a_missing_workspace_and_a_bad_date_end_as_a_failed_run_not_a_panic() {
        let (_d, app, rt) = app();
        let run = rt
            .block_on(async { start(&app, "00000000", req("what does checkout.ts do")) })
            .unwrap();
        wait(&run, 20);
        let last: Value = serde_json::from_str(&run.events(0).last().unwrap().1).unwrap();
        assert_eq!(last["status"], "failed");
        assert!(names(&run).contains(&"error".to_owned()));
        let mut r = req("what does checkout.ts do");
        r.at = Some("2026-02-30".into());
        let run = rt.block_on(async { start(&app, WS, r) }).unwrap();
        wait(&run, 20);
        assert_eq!(names(&run).last().unwrap(), "done");
    }
}
