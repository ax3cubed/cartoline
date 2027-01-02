//! AI-13: the agent loop. The engine has already answered and its rows are in the handle table;
//! this adds the model: it gets the findings and the five tools, may call them up to the AI-04
//! limits, and its text goes through the citation checker (G5). More than 30% unsupported gets one
//! repair call; still failing, or any provider failure, leaves the engine's answer standing with a
//! notice.
//!
//! Nothing the model says is run, opened or used as a path: a tool name is matched against the
//! five-name allow list (G6), its arguments go through the tool's closed schema, and its text is
//! only ever shown after the checker has passed it: a sentence it cannot support is removed. The loop never touches the network itself;
//! `ModelClient` is the only door; the real providers sit behind it in `ai::provider`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cartoline_api::events::RunEvent;
use cartoline_api::types::{ContextBlock, ContextTool, RemovedSentence, Sentence, Usage};
use futures_util::StreamExt;
use serde_json::Value;

use super::budget;
use super::cite::Checked;
use super::inspect::Captured;
use super::pack;
use super::prompt::{self, Data};
use super::runs::{MAX_OUTPUT_TOKENS, MAX_ROUND_TRIPS, Run, tool_name};
use super::tools::{AskTools, Handle};
use crate::ai::client::{
    ModelClient, ModelError, ModelEvent, ModelRequest, Step, ToolSpec, ToolUse,
};
use crate::mcp::registry;
use cartoline_api::events::RunActor;

/// Reasoning effort, low to max; the setting's `tier` indexes it.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// Input tokens one run may spend over all its round trips.
pub const DEFAULT_INPUT_CEILING: u32 = 400_000;
/// A tool result is cut here, in characters.
const RESULT_CAP: usize = 20_000;

/// The provider a run talks to, as the settings and the registry resolved it.
#[derive(Clone)]
pub struct Model {
    pub client: Arc<dyn ModelClient>,
    pub name: String,
    pub tier: usize,
    pub input_ceiling: u32,
    /// The context window from the registry or the provider; `None` is the 64,000 default.
    pub window: Option<u32>,
    /// Set per run from the request.
    pub ultra: bool,
    /// Characters per token for this model, as ask.db has learned it.
    pub factor: f64,
    pub prices: Option<budget::Prices>,
    pub local: bool,
    /// Where the client connects, which the outbound policy judges before the loop starts.
    pub base_url: String,
    pub allow_http: bool,
    /// An installed agent (`ai::cli`) that bills the user's own plan: Ask may use it when the user
    /// asks, background jobs (summaries) never do.
    pub cli: bool,
}

/// How the model's part of a run ended.
#[derive(Debug)]
pub enum Outcome {
    /// The model's checked answer replaces the engine's, with the sentences the checker took out.
    Model(Vec<Sentence>, Vec<RemovedSentence>),
    /// The engine's answer stands; a notice said why.
    Fallback,
    Stopped,
}

pub struct Report {
    pub outcome: Outcome,
    pub usage: Usage,
    pub rounds: u32,
    /// The estimate of what the first request held, the budget it was packed to, what the provider
    /// said that request took, and the findings the budget left out.
    pub estimated: u32,
    pub budget: u32,
    pub first_reported: Option<u32>,
    pub dropped: u32,
    /// What the model was given, for the retrieval inspector (AI-17); `None` when the run ended
    /// before the first request was built.
    pub context: Option<Captured>,
    /// Per round, what an installed agent reported: ms to its process start and to its first
    /// text. Empty for the HTTP providers.
    pub timing: Vec<Timing>,
}

/// One round's start-up times, in ms from the round's start.
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
pub struct Timing {
    pub spawn_ms: Option<u32>,
    /// The first answer text. Claude streams deltas, so this is time to first token; Codex sends
    /// whole messages (or growing `item.updated` copies, when it emits them), so there it can be
    /// the whole message's latency, and the two agents' numbers aren't comparable.
    pub first_token_ms: Option<u32>,
}

/// What `drive` learns about the context besides how the run ended.
#[derive(Default)]
struct Ctx {
    estimated: u32,
    budget: u32,
    first_reported: Option<u32>,
    dropped: u32,
    captured: Option<Captured>,
}

enum RoundErr {
    Stopped,
    Model(ModelError),
}

#[derive(Default)]
struct Round {
    text: String,
    calls: Vec<ToolUse>,
}

fn tool_specs() -> Vec<ToolSpec> {
    registry()
        .into_iter()
        .filter(|t| t.ask)
        .map(|t| ToolSpec {
            name: t.wire_name().to_owned(),
            description: t.description.to_owned(),
            schema: t.input,
        })
        .collect()
}

/// The answer the checker leaves (supported sentences only, with the citations that stood) and
/// the sentences it removed.
fn split(c: &Checked) -> (Vec<Sentence>, Vec<RemovedSentence>) {
    let mut out = Vec::new();
    let mut removed = Vec::new();
    for s in &c.sentences {
        if s.supported {
            out.push(Sentence {
                p: s.p,
                text: s.text.clone(),
                cites: s.kept(),
            });
        } else {
            removed.push(s.removed());
        }
    }
    (out, removed)
}

/// A 400 that names the reasoning setting: the request is sent again without it, once.
fn names_setting(e: &ModelError) -> bool {
    let l = e.0.to_lowercase();
    l.contains("400")
        && ["effort", "reasoning", "thinking"]
            .iter()
            .any(|w| l.contains(w))
}

async fn wait_cancel(cancel: &AtomicBool) {
    while !cancel.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// One round trip: text goes out as `tail` as it arrives, tool calls and usage are collected.
async fn round(
    client: &dyn ModelClient,
    req: ModelRequest,
    run: &Run,
    usage: &mut Usage,
    timing: &mut Vec<Timing>,
) -> Result<Round, RoundErr> {
    let mut t = Timing::default();
    let r = round_events(client, req, run, usage, &mut t).await;
    // Kept however the round ended, so a slow start is measured on a failed round too.
    if t.spawn_ms.is_some() || t.first_token_ms.is_some() {
        timing.push(t);
    }
    r
}

async fn round_events(
    client: &dyn ModelClient,
    req: ModelRequest,
    run: &Run,
    usage: &mut Usage,
    tm: &mut Timing,
) -> Result<Round, RoundErr> {
    let mut s = client.stream(req);
    let mut r = Round::default();
    loop {
        let item = tokio::select! {
            it = s.next() => it,
            () = wait_cancel(&run.cancel) => return Err(RoundErr::Stopped),
        };
        match item {
            None | Some(Ok(ModelEvent::Done)) => return Ok(r),
            Some(Err(e)) => return Err(RoundErr::Model(e)),
            Some(Ok(ModelEvent::Text(t))) => {
                run.push(&RunEvent::Tail { text: t.clone() });
                r.text.push_str(&t);
            }
            Some(Ok(ModelEvent::ToolCall {
                id,
                name,
                args,
                signature,
            })) => {
                r.calls.push(ToolUse {
                    id,
                    name,
                    args,
                    signature,
                });
            }
            Some(Ok(ModelEvent::Usage {
                prompt,
                completion,
                cached,
                cache_write,
            })) => {
                usage.prompt_tokens += prompt;
                usage.completion_tokens += completion;
                usage.cached_tokens += cached;
                usage.cache_write_tokens += cache_write;
            }
            Some(Ok(ModelEvent::Spawned { ms })) => tm.spawn_ms = Some(ms),
            Some(Ok(ModelEvent::FirstToken { ms })) => tm.first_token_ms = Some(ms),
        }
    }
}

fn result_text(out: &crate::ask::tools::ToolOut, nonce: &str) -> String {
    let raw = match (&out.output.structured, out.output.is_error) {
        (Some(v), false) => v["data"].to_string(),
        _ => out.output.content.clone(),
    };
    let cut: String = raw.chars().take(RESULT_CAP).collect();
    prompt::spotlight(nonce, &Data::Free(&cut))
}

/// Runs the model's part of the turn. `check` marks text against the table as the index is now.
#[allow(clippy::too_many_arguments)]
pub fn run(
    run: &Run,
    m: &Model,
    ask: &mut AskTools<'_, '_>,
    check: &dyn Fn(&[Handle], &str) -> Checked,
    question: &str,
    date: &str,
) -> Report {
    let mut usage = Usage {
        prompt_tokens: 0,
        completion_tokens: 0,
        cached_tokens: 0,
        cache_write_tokens: 0,
        cost_usd: None,
        local: m.local,
    };
    let mut cx = Ctx::default();
    let mut rounds = 0;
    let mut timing = Vec::new();
    let rt = tokio::runtime::Handle::current();
    let outcome = drive(
        &rt,
        run,
        m,
        ask,
        check,
        question,
        date,
        &mut usage,
        &mut rounds,
        &mut cx,
        &mut timing,
    );
    usage.cost_usd = m.prices.as_ref().map(|p| budget::cost(&usage, p));
    let context = cx.captured.take().map(|mut c| {
        c.reported = cx.first_reported;
        c.usage = Some(usage.clone());
        c
    });
    if usage.prompt_tokens + usage.completion_tokens > 0 {
        run.push(&RunEvent::Usage(usage.clone()));
    }
    Report {
        outcome,
        usage,
        rounds,
        estimated: cx.estimated,
        budget: cx.budget,
        first_reported: cx.first_reported,
        dropped: cx.dropped,
        context,
        timing,
    }
}

#[allow(clippy::too_many_arguments)]
fn drive(
    rt: &tokio::runtime::Handle,
    run: &Run,
    m: &Model,
    ask: &mut AskTools<'_, '_>,
    check: &dyn Fn(&[Handle], &str) -> Checked,
    question: &str,
    date: &str,
    usage: &mut Usage,
    rounds: &mut u32,
    cx: &mut Ctx,
    timing: &mut Vec<Timing>,
) -> Outcome {
    let nonce = prompt::new_nonce();
    // AI-14: the findings are packed in order while the estimate fits the budget (the engine's rows
    // come first, so what is dropped is the tail); what's left out is reported, not hidden.
    let weigh = |p: &prompt::Prompt| {
        let tools: usize = p
            .tools
            .iter()
            .map(|t| t.name.len() + t.description.len() + t.schema.to_string().len())
            .sum();
        let msgs: usize = p.messages.iter().map(|x| x.content.chars().count()).sum();
        p.system.chars().count() + tools + msgs
    };
    let bare = prompt::build(&nonce, tool_specs(), &[], date, &[], question);
    let limit = budget::budget(m.ultra, m.window);
    let room = limit.saturating_sub(budget::estimate(weigh(&bare), m.factor));
    // AI-16: an ultra run adds the rows nearest the evidence, in what room the evidence leaves.
    let seeds: Vec<String> = ask
        .table
        .rows()
        .iter()
        .filter(|h| h.kind == super::tools::HandleKind::Node)
        .map(|h| h.handle.clone())
        .collect();
    let mut unpacked = 0;
    let mut scores = Vec::new();
    if m.ultra {
        let spent: u32 = ask
            .table
            .rows()
            .iter()
            .map(|h| pack::cost(&nonce, &h.handle, &h.label, m.factor))
            .sum();
        let at = ask
            .at()
            .and_then(cartoline_query::parse_instant)
            .map_or(cartoline_query::At::Now, cartoline_query::At::Time);
        let packed = pack::pack(
            ask.snapshot(),
            &mut ask.table,
            &at,
            &nonce,
            m.factor,
            room.saturating_sub(spent),
        );
        unpacked = packed.left_out;
        scores = packed.scores;
    }
    let rows: Vec<String> = ask
        .table
        .rows()
        .iter()
        .map(|h| format!("[{}] {}", h.handle, h.label))
        .collect();
    let findings: Vec<Data> = rows.iter().map(|r| Data::Name(r)).collect();
    // ponytail: no earlier turns yet; a thread's history and its nonce arrive with AI-06's reads.
    let costs: Vec<u32> = findings
        .iter()
        .map(|f| budget::estimate(prompt::spotlight(&nonce, f).chars().count() + 1, m.factor))
        .collect();
    let kept = budget::fit(&costs, room);
    let p = prompt::build(&nonce, tool_specs(), &[], date, &findings[..kept], question);
    cx.budget = limit;
    cx.estimated = budget::estimate(weigh(&p), m.factor);
    cx.dropped = (findings.len() - kept) as u32;
    let left_out = ask.table.left_out + cx.dropped + unpacked;
    // AI-17: what the first request held, with the nonce already hidden, kept for the inspector.
    let seen = |i: usize| {
        let h = &ask.table.rows()[i];
        ContextBlock {
            handle: Some(h.handle.clone()),
            label: h.label.chars().take(prompt::NAME_CAP).collect(),
            text: prompt::redact_nonce(&prompt::spotlight(&nonce, &findings[i]), &nonce),
            tokens: costs[i],
        }
    };
    let mut blocks: Vec<ContextBlock> = (0..kept).map(seen).collect();
    let q = prompt::spotlight(&nonce, &Data::Free(question));
    blocks.push(ContextBlock {
        handle: None,
        label: "question".into(),
        tokens: budget::estimate(q.chars().count() + 1, m.factor),
        text: prompt::redact_nonce(&q, &nonce),
    });
    cx.captured = Some(Captured {
        system: p.system.clone(),
        tools: p
            .tools
            .iter()
            .map(|t| ContextTool {
                name: t.name.clone(),
                description: t.description.clone(),
            })
            .collect(),
        date: date.to_owned(),
        blocks,
        dropped: ask.table.rows()[kept..]
            .iter()
            .map(|h| h.handle.clone())
            .collect(),
        seeds,
        scores,
        ultra: m.ultra,
        budget: limit,
        estimated: cx.estimated,
        left_out,
        reported: None,
        usage: None,
    });
    run.push(&RunEvent::Budget {
        used_tokens: cx.estimated,
        budget_tokens: limit,
        left_out,
    });
    let mut effort = EFFORTS.get(m.tier).map(|e| (*e).to_owned());
    let mut steps: Vec<Step> = Vec::new();
    // No model sentence is shown before the check passes, so the engine's answer is still the one
    // on screen when the model's is given up.
    let fall = |why: String| {
        run.push(&RunEvent::Notice { text: why });
        Outcome::Fallback
    };
    let mut repaired = false;
    loop {
        if run.cancel.load(Ordering::SeqCst) {
            return Outcome::Stopped;
        }
        // A repair is one extra call, outside the round trips the model may spend on tools.
        if *rounds >= MAX_ROUND_TRIPS && !repaired {
            return fall(format!(
                "the model used its {MAX_ROUND_TRIPS} round trips; showing the graph answer"
            ));
        }
        if usage.prompt_tokens >= m.input_ceiling {
            return fall(format!(
                "the run reached its {} input token limit; showing the graph answer",
                m.input_ceiling
            ));
        }
        let mut retried = false;
        let r = loop {
            let req = ModelRequest {
                model: m.name.clone(),
                system: p.system.clone(),
                messages: p.messages.clone(),
                // The repair call has no tools: it rewrites, it doesn't look anything up.
                tools: if repaired {
                    Vec::new()
                } else {
                    p.tools.clone()
                },
                effort: effort.clone(),
                max_output_tokens: MAX_OUTPUT_TOKENS,
                steps: steps.clone(),
            };
            *rounds += 1;
            match rt.block_on(round(m.client.as_ref(), req, run, usage, timing)) {
                Ok(r) => {
                    if cx.first_reported.is_none() && usage.prompt_tokens > 0 {
                        cx.first_reported = Some(usage.prompt_tokens);
                    }
                    break r;
                }
                Err(RoundErr::Stopped) => return Outcome::Stopped,
                Err(RoundErr::Model(e)) if !retried && effort.is_some() && names_setting(&e) => {
                    retried = true;
                    effort = None;
                }
                Err(RoundErr::Model(e)) => {
                    tracing::warn!("the model call failed");
                    let why: String = e.0.chars().take(200).collect();
                    return fall(format!(
                        "model call failed: {why}; showing the graph answer"
                    ));
                }
            }
        };
        if !r.calls.is_empty() && !repaired {
            let calls: Vec<(String, Value)> = r
                .calls
                .iter()
                .map(|c| (c.name.clone(), c.args.clone()))
                .collect();
            let outs = ask.call_many(calls);
            let mut results = Vec::new();
            for (c, out) in r.calls.iter().zip(&outs) {
                if let Some(id) = &out.call_id
                    && let Some(l) = ask.log.iter().find(|l| &l.call_id == id)
                {
                    run.push(&RunEvent::ToolCall {
                        call_id: id.clone(),
                        tool: tool_name(&l.tool),
                        args: l.args.clone(),
                        by: RunActor::Model,
                    });
                    run.push(&RunEvent::ToolResult {
                        call_id: id.clone(),
                        rows: out.rows,
                        handles: out.handles.clone(),
                        ms: l.ms,
                    });
                }
                results.push((c.id.clone(), result_text(out, &nonce)));
            }
            steps.push(Step {
                text: r.text,
                calls: r.calls,
                results,
                then: None,
            });
            continue;
        }
        // The answer: every sentence is checked before it is shown as one.
        let checked = check(ask.table.rows(), &r.text);
        let (out, removed) = split(&checked);
        if checked.sentences.is_empty() {
            return fall("the model gave no answer; showing the graph answer".into());
        }
        if repaired {
            if checked.needs_repair() {
                return fall(
                    "the model's answer couldn't be checked after one repair; showing the graph answer"
                        .into());
            }
            run.push(&RunEvent::AnswerReplace {
                sentences: out.clone(),
            });
            return Outcome::Model(out, removed);
        }
        // An answer that is about to be repaired is not shown: unsupported sentences never are.
        if !checked.needs_repair() {
            for s in &out {
                run.push(&RunEvent::Sentence(s.clone()));
            }
            return Outcome::Model(out, removed);
        }
        let bad: Vec<String> = checked
            .sentences
            .iter()
            .filter(|s| !s.supported)
            .map(|s| {
                format!(
                    "- {} ({})",
                    s.text,
                    s.why.as_deref().unwrap_or("no support")
                )
            })
            .collect();
        steps.push(Step {
            text: r.text,
            calls: Vec::new(),
            results: Vec::new(),
            then: Some(format!(
                "Rewrite the answer. These sentences are not supported by a cited finding:\n{}\n\
                 Cite only handles listed in the findings, or drop the claim.",
                bad.join("\n")
            )),
        });
        repaired = true;
    }
}

#[cfg(test)]
mod tests;
