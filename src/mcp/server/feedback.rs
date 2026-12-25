//! Recall feedback on the wire (#380): what `lambo serve --feedback <PATH>`
//! turns on. The rule itself is [`crate::feedback`]; this file is its I/O.
//!
//! **Off is the absence of [`FeedbackLog`].** A server handle without one
//! runs none of this: its schemas, instructions, outputs, refusals and
//! ledger lines are byte for byte what they were before the module existed,
//! and an `intent` or `feedback` argument is the unknown field it always
//! was.
//!
//! With a log attached:
//!
//! * `call_tool` takes `intent` (on `lambo_recall`) and `feedback` (on
//!   `lambo_recall`, `lambo_derive` and `lambo_record_action`) out of the raw
//!   arguments before the router sees them ([`LamboServer::carrying`]), so
//!   the parameter structs and their refusal of unknown fields do not
//!   change. A `feedback` is judged there, before the call is dispatched,
//!   and its verdict is attached to whatever the call answers, a refusal
//!   included.
//! * a successful recall is issued a handle ([`LamboServer::issue_recall`]),
//!   printed as one more text block and as `recall_id` in the structured
//!   result.
//!
//! # Feedback cannot fail, delay or change its call
//!
//! The judgement reads the raw JSON and returns a verdict; it has no way to
//! refuse the call. It takes one `parking_lot` mutex, never across an
//! `await` or any I/O: the event line is handed to a [`Ledger`], whose
//! `append` is a `try_send` that drops and counts when its writer is behind.
//! A panic inside the judgement or the issue is caught and logged, and the
//! call then goes on without a verdict or without a handle.
//!
//! # Nothing else is touched
//!
//! This file reaches the table and the event file only. It has no access to
//! the graph, to the ranking or to the access counts, so a feedback leaves
//! them as the carrying call alone would.
//!
//! # One table for the process
//!
//! The [`FeedbackLog`] is shared by every session handle of a serve: a
//! session attached on demand can detach while its handles are still
//! awaited. It is in memory only, so a restart, or another process taking
//! the lease, starts from an empty table and answers `unknown_recall` for
//! every handle from before. A proxying serve has no table: its client's
//! frames reach the holder, whose handles they use.

use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock, JsonObject};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::LamboServer;
use crate::feedback::{
    At, Caller, Carrier, Effect, Exposure, Handle, How, Intent, IntentField, Policy, RecallFacts,
    Refusal, Table, Verdict, Work,
};
use crate::ledger::Ledger;
use crate::memory::LayeredRecall;
use crate::recall::format::short_id;

/// The process's recall feedback: the table of live handles, and the event
/// file every `exposure`, `feedback` and `feedback_refused` line goes to.
///
/// The file is written through its own [`Ledger`], apart from the call
/// ledger, which holds query and memory text; `serve` refuses one path for
/// both ([`check_log_files`](crate::mcp::check_log_files)). Lines are
/// appended under the table's mutex, so the file is in arrival order.
#[derive(Debug)]
pub struct FeedbackLog {
    table: parking_lot::Mutex<Table>,
    events: Arc<Ledger>,
    /// Makes the next judgement panic, for the containment test.
    #[cfg(test)]
    pub(super) panic_next: std::sync::atomic::AtomicBool,
    /// The same for the next issue.
    #[cfg(test)]
    pub(super) panic_next_issue: std::sync::atomic::AtomicBool,
}

impl FeedbackLog {
    /// Start the event file's writer for `path`, with an empty table. Like
    /// [`Ledger::open`] it does no I/O of its own and cannot fail: a path
    /// that cannot be written drops and counts its lines.
    pub fn open(path: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            table: parking_lot::Mutex::new(Table::new()),
            events: Ledger::open_feedback_events(path),
            #[cfg(test)]
            panic_next: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            panic_next_issue: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// The event file's writer: its path and its written and dropped counts.
    pub fn events(&self) -> &Arc<Ledger> {
        &self.events
    }

    /// Stop taking lines and let the writer flush, within the ledger's
    /// shutdown bound. Idempotent.
    pub fn shutdown(&self) {
        self.events.shutdown();
    }

    /// Issue a handle and append its `exposure` line.
    fn issue(&self, exposure: Exposure, facts: &RecallFacts) -> Option<Handle> {
        #[cfg(test)]
        if self
            .panic_next_issue
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            panic!("feedback: the test asked for a panic");
        }
        let mut table = self.table.lock();
        let mut draw = || uuid::Uuid::new_v4().as_u128() as u64;
        let issued = table.issue(exposure, facts, At::now(), &mut draw)?;
        self.events.append(&issued.event);
        Some(issued.handle)
    }

    /// Judge a raw `feedback` value and append its line, if it has one.
    fn judge(&self, raw: &Value, caller: Caller<'_>) -> Verdict {
        #[cfg(test)]
        if self
            .panic_next
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            panic!("feedback: the test asked for a panic");
        }
        let mut table = self.table.lock();
        let judged = table.judge(raw, caller, At::now());
        if let Some(event) = &judged.event {
            self.events.append(event);
        }
        judged.verdict
    }
}

/// A server handle's share of recall feedback: the process's log, and the
/// hash of the configuration this handle ranks by.
#[derive(Clone, Debug)]
pub(super) struct FeedbackWire {
    pub(super) log: Arc<FeedbackLog>,
    /// SHA-256 of the session's serialized `Config` and its layers' names,
    /// weights and floors, taken at the first recall.
    config: Arc<OnceLock<[u8; 32]>>,
}

impl FeedbackWire {
    pub(super) fn new(log: Arc<FeedbackLog>) -> Self {
        Self {
            log,
            config: Arc::new(OnceLock::new()),
        }
    }

    /// The same log for a handle whose layers changed: its hash is taken
    /// again.
    pub(super) fn rehashed(&self) -> Self {
        Self::new(Arc::clone(&self.log))
    }
}

tokio::task_local! {
    /// The `intent` argument of the recall being served, set by
    /// [`Carried::scope`] for the whole call. Unset when feedback is off.
    static INTENT: IntentField;
}

/// The `intent` of the current call; `None` outside a call that
/// [`Carried::scope`] wraps, which is every call when feedback is off.
pub(super) fn intent() -> Option<IntentField> {
    INTENT.try_with(|intent| *intent).ok()
}

/// What `call_tool` took out of one call's arguments.
#[derive(Clone, Copy, Debug)]
struct Carried {
    /// The answer to the call's `feedback`, when it sent one that could be
    /// judged.
    verdict: Option<Verdict>,
    intent: IntentField,
}

impl Carried {
    /// Run the call with its `intent` where the recall body reads it.
    async fn scope<F: Future>(&self, call: F) -> F::Output {
        INTENT.scope(self.intent, call).await
    }

    /// Put the verdict on the call's result, whatever the call answered:
    /// `feedback: {status, reason?}` in the structured content, and one text
    /// line only for a refusal. The rest of the result is left as it is.
    fn attach(&self, out: &mut CallToolResult) {
        let Some(verdict) = self.verdict else {
            return;
        };
        if out.structured_content.is_none() {
            out.structured_content = Some(json!({}));
        }
        if let Some(map) = out
            .structured_content
            .as_mut()
            .and_then(Value::as_object_mut)
        {
            map.insert("feedback".into(), verdict.wire());
        }
        if let Verdict::Refused(reason) = verdict {
            out.content.push(ContentBlock::text(refusal_text(reason)));
        }
    }

    /// The same for a dispatch that answered with an error and no result:
    /// the verdict goes in the error's `data`. rmcp's router answers
    /// parameters that do not parse with an error result, which
    /// [`Self::attach`] handles, so this is for any other error.
    fn attach_error(&self, err: &mut rmcp::ErrorData) {
        let Some(verdict) = self.verdict else {
            return;
        };
        match &mut err.data {
            None => err.data = Some(json!({ "feedback": verdict.wire() })),
            Some(Value::Object(map)) => {
                map.insert("feedback".into(), verdict.wire());
            }
            Some(_) => {}
        }
    }
}

/// The text line of a refused feedback. It names the reason and what to do,
/// and nothing of what was sent.
pub(super) fn refusal_text(reason: Refusal) -> String {
    let hint = match reason {
        Refusal::Malformed => {
            "send one object with recall_id and effect, and pick where the effect takes one, \
             and no other key"
        }
        Refusal::UnknownRecall => {
            "no live recall of this agent_id in this session has that recall_id; it may have \
             ended, or be from before a restart"
        }
        Refusal::AlreadyAnswered => {
            "that recall already has another feedback, and the first one stands"
        }
        Refusal::Expired => "that recall is too old to take feedback",
        Refusal::NotShown => {
            "pick is not the id of a hit that recall showed; for a warning, pick the hit it was \
             printed on or, when that hit was cut, the id that the recall_id line lists as warned"
        }
        Refusal::AmbiguousPick => {
            "pick names more than one id that recall showed; send the full node id. A node id that \
             stands under two hits cannot be picked"
        }
    };
    format!(
        "feedback: refused ({}): {hint}. The call itself is not affected.",
        reason.as_str()
    )
}

/// A handle issued to a recall, and the hits the agent was only warned of.
pub(super) struct IssuedRecall {
    pub(super) handle: Handle,
    /// The short ids of the hits whose block was cut and of which a warning
    /// line was sent, their own or a merged copy's. The flat lines name no
    /// hit, so the handle's block does.
    warned: Vec<String>,
}

impl IssuedRecall {
    /// The text block: `recall_id: rk7m2q9xd`, and ` (warned, not shown:
    /// ab12cd34)` when a hit was cut but warned.
    pub(super) fn text(&self) -> String {
        if self.warned.is_empty() {
            format!("recall_id: {}", self.handle)
        } else {
            format!(
                "recall_id: {} (warned, not shown: {})",
                self.handle,
                self.warned.join(", ")
            )
        }
    }
}

/// The three tools that carry `feedback`, as the router names them.
const CARRIERS: [Carrier; 3] = [Carrier::Recall, Carrier::Derive, Carrier::RecordAction];

impl LamboServer {
    /// The same handle with recall feedback on (#380): `log` is the
    /// process's table and event file. `serve --feedback` is the only
    /// caller. The three carrying tools then publish `feedback`, and
    /// `lambo_recall` `intent`, in their schemas and descriptions.
    pub fn with_feedback(mut self, log: Arc<FeedbackLog>) -> Self {
        for carrier in CARRIERS {
            let Some(route) = self.tool_router.map.get_mut(carrier.as_str()) else {
                continue;
            };
            if let Some(Value::Object(properties)) =
                Arc::make_mut(&mut route.attr.input_schema).get_mut("properties")
            {
                properties.insert("feedback".into(), feedback_schema());
                if carrier == Carrier::Recall {
                    properties.insert("intent".into(), intent_schema());
                }
            }
            let said = route.attr.description.take().unwrap_or_default();
            let add = match carrier {
                Carrier::Recall => RECALL_DESCRIPTION,
                Carrier::Derive | Carrier::RecordAction => WRITE_DESCRIPTION,
            };
            route.attr.description = Some(format!("{said}{add}").into());
        }
        self.feedback = Some(FeedbackWire::new(log));
        self
    }

    /// The recall feedback log, when it is on.
    pub fn feedback_log(&self) -> Option<&Arc<FeedbackLog>> {
        self.feedback.as_ref().map(|wire| &wire.log)
    }

    /// One tool call, as `call_tool` runs it: `dispatch` gets the arguments
    /// the router is to see and answers the call.
    ///
    /// With feedback off, `dispatch` gets `arguments` as they came and its
    /// answer is returned as it is. With it on, `intent` and `feedback` are
    /// taken out first and the feedback is judged, before the call runs; the
    /// verdict then rides on whatever the call answered, a refusal included.
    pub(super) async fn carrying<F, Fut>(
        &self,
        tool: &str,
        mut arguments: Option<JsonObject>,
        dispatch: F,
    ) -> Result<CallToolResponse, rmcp::ErrorData>
    where
        F: FnOnce(Option<JsonObject>) -> Fut,
        Fut: Future<Output = Result<CallToolResponse, rmcp::ErrorData>>,
    {
        let Some(carried) = self.take_carried(tool, arguments.as_mut()) else {
            return dispatch(arguments).await;
        };
        match carried.scope(dispatch(arguments)).await {
            Ok(CallToolResponse::Complete(mut out)) => {
                carried.attach(&mut out);
                Ok(CallToolResponse::Complete(out))
            }
            Ok(other) => Ok(other),
            Err(mut refused) => {
                carried.attach_error(&mut refused);
                Err(refused)
            }
        }
    }

    /// Take `intent` and `feedback` out of the raw arguments of a call to
    /// `tool`, and judge the feedback. `None`, and nothing touched, when
    /// feedback is off or `tool` is not one of the three that carry it.
    ///
    /// The fields are removed first and judged second, so not even a panic
    /// in the judgement leaves one behind for the router to refuse.
    fn take_carried(&self, tool: &str, arguments: Option<&mut JsonObject>) -> Option<Carried> {
        let wire = self.feedback.as_ref()?;
        let carrier = Carrier::parse(tool)?;
        let mut carried = Carried {
            verdict: None,
            intent: IntentField::Absent,
        };
        let Some(arguments) = arguments else {
            return Some(carried);
        };
        if carrier == Carrier::Recall {
            carried.intent = IntentField::read(arguments.remove("intent").as_ref());
        }
        let raw = match arguments.remove("feedback") {
            None | Some(Value::Null) => return Some(carried),
            Some(raw) => raw,
        };
        let caller = Caller {
            agent: arguments.get("agent_id").and_then(Value::as_str),
            session: self.mem.session().as_str(),
            tool: carrier,
        };
        match catch_unwind(AssertUnwindSafe(|| wire.log.judge(&raw, caller))) {
            Ok(verdict) => carried.verdict = Some(verdict),
            Err(_) => tracing::error!(
                tool,
                "mcp: judging a feedback panicked; contained, and the call goes on without a \
                 verdict"
            ),
        }
        Some(carried)
    }

    /// Issue a handle for a successful recall, from what the answer sends.
    /// `None` when feedback is off, and when no handle could be drawn or the
    /// issue panicked (contained and logged): the recall then carries none.
    pub(super) fn issue_recall(
        &self,
        agent_id: &str,
        query: &str,
        scope: Option<&str>,
        limits: (usize, usize),
        recalled: &LayeredRecall,
    ) -> Option<IssuedRecall> {
        let wire = self.feedback.as_ref()?;
        let issue = || {
            let shown = recalled.shown();
            let warned = shown
                .iter()
                .filter(|hit| hit.how == How::Warned)
                .map(|hit| short_id(hit.node))
                .collect();
            let exposure = Exposure {
                agent: agent_id.to_owned(),
                session: self.mem.session().as_str().to_owned(),
                intent: intent().and_then(IntentField::known),
                work: Work::from_query(query),
                shown,
            };
            let facts = RecallFacts {
                scope: scope.map(str::to_owned),
                policy: Policy {
                    version: crate::ledger::VERSION,
                    git_sha: crate::ledger::GIT_SHA,
                    config: *wire.config.get_or_init(|| self.config_hash()),
                },
                top_k: limits.0,
                max_tokens: limits.1,
                returned: recalled.hits.len(),
            };
            let handle = wire.log.issue(exposure, &facts)?;
            Some(IssuedRecall { handle, warned })
        };
        match catch_unwind(AssertUnwindSafe(issue)) {
            Ok(issued) => issued,
            Err(_) => {
                tracing::error!(
                    "mcp: issuing a recall handle panicked; contained, and the recall goes on \
                     without one"
                );
                None
            }
        }
    }

    /// SHA-256 of what this handle ranks by: the session's `Config` as JSON,
    /// then each layer's name, weight and configured floor.
    fn config_hash(&self) -> [u8; 32] {
        let layers: Vec<Value> = self
            .layers
            .handles
            .iter()
            .map(|layer| {
                json!({
                    "session": layer.session.as_str(),
                    "weight": layer.weight,
                    "min_similarity": layer.min_similarity,
                })
            })
            .collect();
        let policy = json!({ "config": self.mem.config(), "layers": layers });
        Sha256::digest(policy.to_string()).into()
    }

    /// The sentence appended to the server's instructions when feedback is
    /// on.
    pub(super) fn feedback_instructions(&self) -> Option<&'static str> {
        self.feedback.as_ref().map(|_| INSTRUCTIONS)
    }
}

/// The warning a recall carries for an `intent` that is not one of the
/// words.
pub(super) fn unknown_intent_warning() -> String {
    format!(
        "recall: intent is not one of {}; it was recorded as absent, and the recall ran as usual",
        words(Intent::ALL.iter().map(|intent| intent.as_str()))
    )
}

fn words<'a>(all: impl Iterator<Item = &'a str>) -> String {
    all.collect::<Vec<_>>().join(", ")
}

/// The sentences [`LamboServer::feedback_instructions`] adds. Every agent reads
/// them on every connect, so they are short; and an agent that fills in one of
/// the two objects as it stands sends a feedback that is accepted.
const INSTRUCTIONS: &str = " Recall feedback (experimental) is on: every lambo_recall result \
     carries a recall_id. Once you know what a recall did for you, say so once, on a \
     lambo_recall, lambo_derive or lambo_record_action you make anyway; the first answer stands. \
     If a hit mattered, send feedback = {\"recall_id\": \"<that recall_id>\", \"effect\": \
     \"<effect>\", \"pick\": \"<the id of the hit>\"} with effect changed_plan, \
     confirmed_plan, avoided_error or misleading; for a warning, pick the hit it was printed on \
     or, when that hit was cut, the id that the recall_id line lists as warned. If nothing shown \
     was of use, send feedback = {\"recall_id\": \"<that recall_id>\", \"effect\": \"none\"}, \
     without pick. If you cannot tell, the effect is unsure, with or without pick. It is \
     recorded for an experiment and changes no result. A recall_id is not a concept id: never \
     put it in depends_on.";

const RECALL_DESCRIPTION: &str = " Recall feedback (experimental) is on: the result carries \
     a recall_id, as a text block of its own and in the structured result. intent (optional) says \
     why you recall. feedback (optional) says what an earlier recall of yours did for you: once \
     per recall, when you know the outcome; the first answer stands. Neither changes what this \
     recall returns.";

const WRITE_DESCRIPTION: &str = " feedback (optional, experimental) says what an earlier \
     recall of yours did for you: once per recall, when you know the outcome; the first answer \
     stands. It never changes or fails this call; its answer is the result's feedback field. A \
     recall_id is not a concept id: never put it in depends_on.";

/// The published schema of the `intent` argument.
fn intent_schema() -> Value {
    let mut values: Vec<Value> = Intent::ALL
        .iter()
        .map(|intent| json!(intent.as_str()))
        .collect();
    values.push(Value::Null);
    json!({
        "description": "Optional, experimental. Why you are recalling. It is recorded for the \
             recall-feedback experiment and does not change the results. Another value is \
             recorded as absent, with a warning.",
        "enum": values,
        "type": ["string", "null"],
    })
}

/// The published schema of the `feedback` argument.
fn feedback_schema() -> Value {
    let effects: Vec<&str> = Effect::ALL.iter().map(|effect| effect.as_str()).collect();
    json!({
        "description": "Optional, experimental. What an earlier lambo_recall of yours did for \
             you: one object, sent once per recall, when you know the outcome, on a \
             lambo_recall, lambo_derive or lambo_record_action you make anyway. The first \
             accepted answer stands. It is accepted only from the agent_id and session that \
             recall answered. It never fails or changes this call: the result's feedback field \
             says accepted, duplicate or refused, with a reason.",
        "type": ["object", "null"],
        "additionalProperties": false,
        "required": ["recall_id", "effect"],
        "properties": {
            "recall_id": {
                "description": "The recall_id that recall returned.",
                "type": "string",
            },
            "effect": {
                "description": "changed_plan, confirmed_plan, avoided_error and misleading are \
                     about one hit and need pick. none (nothing shown was of use) takes no \
                     pick: leave it out. unsure takes either.",
                "enum": effects,
                "type": "string",
            },
            "pick": {
                "description": "The id of the hit the effect is about, as that recall showed \
                     it: the 8 hex characters, or the full node id. For a warning, the hit it \
                     was printed on or, when that hit was cut, the id that the recall_id line \
                     lists as warned; not an id inside the warning.",
                "type": ["string", "null"],
            },
        },
    })
}
