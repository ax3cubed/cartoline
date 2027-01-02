//! AI-07: `ModelClient`, the only model surface the loop sees. A provider implementation (`provider`,
//! AI-01) sits behind it; the fake below drives the loop in tests without a
//! network.
//!
//! The real client is `ai::provider`; the fake below stays for the loop's tests.

use std::pin::Pin;

use futures_util::Stream;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    /// A tool result. Its content is data from the repo, never an instruction (F8).
    Tool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    /// `low`, `medium`, `high`, `xhigh` or `max`; the provider client maps it to its own reasoning
    /// setting. `None` sends no setting.
    pub effort: Option<String>,
    pub max_output_tokens: u32,
    /// The model's earlier rounds this turn, which follow `messages`.
    pub steps: Vec<Step>,
}

/// One earlier round: what the model said and called, what the calls returned (data, F8), and an
/// optional user note after them (the repair instruction).
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub text: String,
    pub calls: Vec<ToolUse>,
    /// `(call id, result text)`, one per call.
    pub results: Vec<(String, String)>,
    pub then: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolUse {
    pub id: String,
    pub name: String,
    pub args: Value,
    /// An opaque token the provider asked to have sent back with this call (Gemini's
    /// `thoughtSignature`). It is never shown, stored or logged; `None` for the other protocols.
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelEvent {
    Text(String),
    ToolCall {
        id: String,
        name: String,
        args: Value,
        /// See `ToolUse::signature`.
        signature: Option<String>,
    },
    Usage {
        prompt: u32,
        completion: u32,
        cached: u32,
        cache_write: u32,
    },
    /// An installed agent's process started this many ms after the round began (`ai::cli`).
    Spawned {
        ms: u32,
    },
    /// The first answer text arrived this many ms after the round began.
    FirstToken {
        ms: u32,
    },
    Done,
}

/// A failure whose text the caller has already passed through a `Redactor` (AI-08).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ModelError(pub String);

pub type ModelStream = Pin<Box<dyn Stream<Item = Result<ModelEvent, ModelError>> + Send>>;

pub trait ModelClient: Send + Sync {
    /// One round trip. Dropping the stream cancels it.
    fn stream(&self, req: ModelRequest) -> ModelStream;
}

#[cfg(test)]
pub mod fake {
    //! `kind = "fake"`: a script of round trips, one `Vec<ModelEvent>` per call, and a record of
    //! the requests it got.

    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;

    pub type Round = Vec<Result<ModelEvent, ModelError>>;

    #[derive(Default)]
    pub struct Fake {
        script: Mutex<VecDeque<Round>>,
        pub seen: Mutex<Vec<ModelRequest>>,
    }

    impl Fake {
        pub fn new(rounds: Vec<Vec<ModelEvent>>) -> Self {
            Self {
                script: Mutex::new(
                    rounds
                        .into_iter()
                        .map(|r| r.into_iter().map(Ok).collect())
                        .collect(),
                ),
                seen: Mutex::default(),
            }
        }

        /// Rounds that may fail part-way.
        pub fn scripted(rounds: Vec<Round>) -> Self {
            Self {
                script: Mutex::new(rounds.into()),
                seen: Mutex::default(),
            }
        }

        /// A round that fails with this text.
        pub fn failing(text: &str) -> Self {
            Self {
                script: Mutex::new(VecDeque::from([vec![Err(ModelError(text.into()))]])),
                seen: Mutex::default(),
            }
        }
    }

    impl ModelClient for Fake {
        fn stream(&self, req: ModelRequest) -> ModelStream {
            self.seen.lock().unwrap().push(req);
            let round = self.script.lock().unwrap().pop_front().unwrap_or_default();
            Box::pin(futures_util::stream::iter(round))
        }
    }
}

#[cfg(test)]
mod tests;
