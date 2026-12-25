//! Recall feedback, the rule (#380): the table of recall handles, and the
//! judgement of a `feedback` object against it.
//!
//! **Experimental.** This module is the rule alone: it parses, keeps the
//! table, and builds the event values. It does no I/O, reads no clock and
//! draws no random number; the caller passes those in. Its caller is the
//! serve path, `src/mcp/server/feedback.rs`, which issues a handle at each
//! successful recall and carries feedback on later calls. That is behind
//! `lambo serve --feedback <PATH>` and off by default.
//!
//! The module is public for one user, the replay example planned under
//! `examples/feedback_replay/`: an example is another crate than this library,
//! and it reads the event file with the kinds and the enumerated words from
//! here. It is not a stable surface: it belongs to an experiment and may
//! change in any release without a note under "Upgrading".
//!
//! # The rule
//!
//! A successful recall is issued a [`Handle`], and its [`Exposure`] is kept in
//! a [`Table`] in memory: who asked (agent id and session), when, and which
//! hits were shown. A later call may carry a `feedback` object that names the
//! handle and, for most effects, one shown id. [`Table::judge`] accepts it
//! only when all of this holds, checked in this order:
//!
//! 1. the object has the right shape ([`parse`]);
//! 2. the handle is live, and was issued to the same agent id and session;
//! 3. it has not been answered yet (the same answer again is a duplicate);
//! 4. it is younger than [`LIFETIME`];
//! 5. the pick, if any, names exactly one id that the recall showed: a shown
//!    hit's own, or one that recall printed beside a hit as `also <id>`.
//!
//! Anything else is a refusal that changes nothing in the table, so a
//! corrected feedback for the same handle is still accepted. The first
//! accepted feedback wins.
//!
//! The table is shared by every agent and session of the process and holds
//! [`MAX_LIVE`] handles. So a handle can end before its lifetime: after 4,096
//! later recalls, whoever made them, it is unknown.
//!
//! # What an agent id is worth
//!
//! An agent id is what the caller says it is. Nothing checks it, and several
//! conversations of one model often share one. Between those conversations
//! only the random handle keeps one's feedback off another's recall. A handle
//! is 40 random bits, so a repeat is very unlikely, not impossible. A handle
//! of another agent or session is answered exactly as one that was never
//! issued, so the answer confirms nothing about it.
//!
//! # The event values
//!
//! [`Table::issue`] and [`Table::judge`] return the line to append to the
//! event file: `exposure`, `feedback` or `feedback_refused`. The caller holds
//! the table's mutex over the call and the append, so the file is in arrival
//! order. A line holds ids, positions, enumerated words, counts and the
//! [`Policy`]; it never holds memory text, durable names, warning text, scores,
//! any input that did not parse, or anything of the query but the values of
//! its work tag.
//!
//! Every string that comes from outside (agent id, session, scope and the
//! values of the work tag) goes through [`safe`]. It is written as it is only
//! when it is one word of 1 to 128 characters of `A-Z a-z 0-9 _ . : / # -`,
//! and as a SHA-256 prefix otherwise. A text that contains `@` or `:/`, or
//! starts with `/` or `~`, is always hashed, so a pasted remote with a token
//! in it, an e-mail address and an absolute path, with a host or a drive
//! before it or not, do not reach the file.
//!
//! **The file is private all the same, as the call ledger is.** One word
//! without spaces of up to 128 characters still passes in each field, and a
//! work tag has four fields: a ticket or repository name, a relative path,
//! prose joined with hyphens, a bare token. And a hash hides a text only from
//! a reader who cannot guess it.
//!
//! # The model
//!
//! `formal/LamboProofs/Feedback/Spec.lean` models the table: `issue`, `judge`,
//! the eviction at the cap and a restart, one step each. It proves that every
//! accepted feedback was for a handle issued to the same agent id and session,
//! and that it records the only shown id its pick names, or none when it has
//! no pick (`accepted_names_one_shown`); that the answer is `accepted` exactly
//! when a feedback is recorded (`accepted_iff_recorded`); and that a handle has
//! at most one accepted feedback as long as no handle is drawn again once it
//! has left the table (`one_accepted_per_handle`). It does not model parsing,
//! the event lines or the size of the cap.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::surface::resolve::{
    id_has_hex_prefix, is_hyphenated_id, is_short_id_shaped, parse_full_id,
};
use crate::time::Timestamp;
use crate::types::NodeId;

/// How long a handle takes feedback after its recall, on the monotonic clock.
/// On macOS and Linux that clock stands still while the machine sleeps, so
/// there a handle can live longer than this by the wall clock.
pub const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// The most handles a [`Table`] keeps, over all agents and sessions. One more
/// recall, by anyone, drops the oldest.
pub const MAX_LIVE: usize = 4096;

/// The most bytes the keys and values of a `feedback` object may add up to.
/// A well-formed one is under 100.
pub const MAX_FEEDBACK_BYTES: usize = 1024;

/// Schema version stamped on every event line as `v`.
pub const EVENT_VERSION: u32 = 1;

/// How many handles [`Table::issue`] draws before it gives up. Each draw is
/// live with a chance of at most `MAX_LIVE / 2^40`.
const DRAWS: usize = 8;

/// The `kind` of the line for a recall that was issued a handle.
pub const KIND_EXPOSURE: &str = "exposure";
/// The `kind` of the line for an accepted feedback.
pub const KIND_FEEDBACK: &str = "feedback";
/// The `kind` of the line for a refused feedback.
pub const KIND_REFUSED: &str = "feedback_refused";

/// The longest text [`safe`] writes as it is.
const SAFE_CHARS: usize = 128;

/// Text from outside, as an event line may hold it: itself when it is one
/// plain word, and otherwise `sha256:` and the first 16 hex characters of its
/// SHA-256.
///
/// A plain word is 1 to 128 characters of `A-Z a-z 0-9 _ . : / # -`, does not
/// start with `/` and does not contain `:/`. Prose with spaces, a URL, an
/// absolute path (`/x`, `host:/x` and `C:/x` alike), a path from `~` and an
/// e-mail address are therefore hashed (`~` and `@` are not in the alphabet).
/// A bare token, a relative path and prose joined with hyphens are plain words
/// and pass.
pub fn safe(text: &str) -> String {
    let plain = (1..=SAFE_CHARS).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/#-".contains(&b))
        && !text.starts_with('/')
        && !text.contains(":/");
    if plain {
        text.to_owned()
    } else {
        format!("sha256:{}", hex::encode(&Sha256::digest(text)[..8]))
    }
}

/// One enumerated wire word per variant, with its spelling and its parser.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $word:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            /// Every value, in the order of the wire documentation.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The word on the wire and in the event file.
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $word),+
                }
            }

            /// The value `word` spells, exactly.
            pub fn parse(word: &str) -> Option<$name> {
                match word {
                    $($word => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

words! {
    /// Why the agent recalled, as the agent says.
    Intent {
        CheckConstraint => "check_constraint",
        ResumeWork => "resume_work",
        FindPrecedent => "find_precedent",
        VerifyClaim => "verify_claim",
        Other => "other",
    }
}

words! {
    /// What the recall did for the agent, as the agent says.
    Effect {
        ChangedPlan => "changed_plan",
        ConfirmedPlan => "confirmed_plan",
        AvoidedError => "avoided_error",
        Misleading => "misleading",
        /// Nothing shown was of use. Takes no pick.
        None => "none",
        /// The agent cannot tell. Takes a pick or none.
        Unsure => "unsure",
    }
}

words! {
    /// How a hit reached the agent.
    How {
        /// Its whole block was in the context.
        Whole => "whole",
        /// It was the first block, cut to the token budget.
        Truncated => "truncated",
        /// Its block was cut, and a warning line about it was sent.
        Warned => "warned",
    }
}

words! {
    /// The tool whose call carried a feedback.
    Carrier {
        Recall => "lambo_recall",
        Derive => "lambo_derive",
        RecordAction => "lambo_record_action",
    }
}

/// The `intent` argument of a recall, read from the raw arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentField {
    /// Not sent, or `null`.
    Absent,
    Known(Intent),
    /// Anything else. It is recorded as absent, and the recall runs; the
    /// caller is told in a warning.
    Unknown,
}

impl IntentField {
    /// Read the raw `intent` argument.
    pub fn read(raw: Option<&Value>) -> IntentField {
        match raw {
            None | Some(Value::Null) => IntentField::Absent,
            Some(Value::String(word)) => match Intent::parse(word.trim()) {
                Some(intent) => IntentField::Known(intent),
                None => IntentField::Unknown,
            },
            Some(_) => IntentField::Unknown,
        }
    }

    /// The intent to record.
    pub fn known(self) -> Option<Intent> {
        match self {
            IntentField::Known(intent) => Some(intent),
            IntentField::Absent | IntentField::Unknown => None,
        }
    }
}

/// The work a recall belongs to: the leading `[work project=… repo=…
/// ticket=… objective=…]` tag of its query. A key that is not in the tag, or
/// whose value is `none` in any case, is `None`.
///
/// Each value is kept as [`safe`] gives it, so a tag in the [`Table`] is
/// bounded whatever the query held.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Work {
    project: Option<String>,
    repo: Option<String>,
    ticket: Option<String>,
    objective: Option<String>,
}

impl Work {
    /// The work tag at the start of `query`, parsed and never guessed: `None`
    /// unless the query starts with `[work`, the tag closes, every word in it
    /// is `key=value` with one of the four keys, no key repeats, and at least
    /// one has a value.
    pub fn from_query(query: &str) -> Option<Work> {
        let rest = query.trim_start().strip_prefix("[work")?;
        let (inside, _) = rest.split_once(']')?;
        if !inside.is_empty() && !inside.starts_with(char::is_whitespace) {
            return None;
        }
        let mut slots: [Option<Option<String>>; 4] = [None, None, None, None];
        for word in inside.split_whitespace() {
            let (key, value) = word.split_once('=')?;
            let slot = match key {
                "project" => 0,
                "repo" => 1,
                "ticket" => 2,
                "objective" => 3,
                _ => return None,
            };
            if slots[slot].is_some() {
                return None;
            }
            let given = !value.is_empty() && !value.eq_ignore_ascii_case("none");
            slots[slot] = Some(given.then(|| safe(value)));
        }
        let [project, repo, ticket, objective] = slots.map(Option::flatten);
        let work = Work {
            project,
            repo,
            ticket,
            objective,
        };
        (work != Work::default()).then_some(work)
    }

    fn event(&self) -> Value {
        json!({
            "project": self.project,
            "repo": self.repo,
            "ticket": self.ticket,
            "objective": self.objective,
        })
    }
}

/// The alphabet of a handle: Crockford's base 32, lower case.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// What a recall is issued and a feedback names: `r` and 8 characters for 40
/// random bits, as `rk7m2q9xd`. The `r` keeps it from ever reading as the 8
/// hex characters of a node id.
///
/// A handle is not a reference to a concept. In `depends_on` of
/// `lambo_record_action` it would be unknown text, which creates a concept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(u64);

impl Handle {
    /// The handle of the low 40 bits of `bits`.
    pub fn from_bits(bits: u64) -> Handle {
        Handle(bits & ((1 << 40) - 1))
    }

    /// The handle `text` spells: `r` and 8 characters of the alphabet, all in
    /// either case.
    pub fn parse(text: &str) -> Option<Handle> {
        let (b'r' | b'R', digits) = text.as_bytes().split_first()? else {
            return None;
        };
        if digits.len() != 8 {
            return None;
        }
        let mut bits = 0u64;
        for digit in digits {
            let digit = digit.to_ascii_lowercase();
            let value = ALPHABET.iter().position(|c| *c == digit)?;
            bits = bits << 5 | value as u64;
        }
        Some(Handle(bits))
    }
}

impl fmt::Display for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("r")?;
        for i in (0..8).rev() {
            let digit = ALPHABET[(self.0 >> (5 * i) & 31) as usize];
            write!(f, "{}", digit as char)?;
        }
        Ok(())
    }
}

/// The id a feedback is about, as sent: the 8 hex characters recall prints
/// (lower case here), or the full node id in its hyphenated form. It is a
/// hit's own id, or one that recall printed beside a hit as `also <id>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Short(String),
    Full(NodeId),
}

impl Pick {
    /// The pick `text` spells, without spaces around it.
    fn parse(text: &str) -> Option<Pick> {
        if is_short_id_shaped(text) {
            Some(Pick::Short(text.to_ascii_lowercase()))
        } else if is_hyphenated_id(text) {
            parse_full_id(text).map(Pick::Full)
        } else {
            None
        }
    }

    /// Whether the pick names `node`.
    fn names(&self, node: NodeId) -> bool {
        match self {
            Pick::Short(prefix) => id_has_hex_prefix(node.0, prefix),
            Pick::Full(id) => *id == node,
        }
    }
}

/// A `feedback` object that has the right shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feedback {
    pub recall_id: Handle,
    pub pick: Option<Pick>,
    pub effect: Effect,
}

/// A `feedback` value that does not have the right shape, with the two
/// enumerated parts of it that did parse. Nothing else of it is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Malformed {
    pub recall_id: Option<Handle>,
    pub effect: Option<Effect>,
}

/// Read a raw `feedback` value.
///
/// It must be one object with the keys `recall_id` and `effect`, and `pick`
/// where the effect takes one, and no other key. The values are strings; a
/// `pick` of `null` is no pick. `changed_plan`, `confirmed_plan`,
/// `avoided_error` and `misleading` need a pick, `none` refuses one, and
/// `unsure` takes either. Keys and values over [`MAX_FEEDBACK_BYTES`] in sum
/// are refused whatever they hold.
pub fn parse(raw: &Value) -> Result<Feedback, Malformed> {
    let Value::Object(map) = raw else {
        return Err(Malformed::default());
    };
    let word = |key: &str| map.get(key).and_then(Value::as_str).map(str::trim);
    let bad = Malformed {
        recall_id: word("recall_id").and_then(Handle::parse),
        effect: word("effect").and_then(Effect::parse),
    };
    let mut bytes = 0usize;
    for (key, value) in map {
        let known = matches!(key.as_str(), "recall_id" | "pick" | "effect");
        let len = match value {
            Value::String(text) => text.len(),
            Value::Null if key == "pick" => 0,
            _ => return Err(bad),
        };
        bytes = bytes.saturating_add(key.len()).saturating_add(len);
        if !known || bytes > MAX_FEEDBACK_BYTES {
            return Err(bad);
        }
    }
    let (Some(recall_id), Some(effect)) = (bad.recall_id, bad.effect) else {
        return Err(bad);
    };
    let pick = match word("pick") {
        None => None,
        Some(text) => Some(Pick::parse(text).ok_or(bad)?),
    };
    let fits = match effect {
        Effect::None => pick.is_none(),
        Effect::Unsure => true,
        _ => pick.is_some(),
    };
    if !fits {
        return Err(bad);
    }
    Ok(Feedback {
        recall_id,
        pick,
        effect,
    })
}

/// An id that recall printed beside a hit as `also <id>`, with or without
/// `in <session>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Also {
    /// The session the id is from: for a layer's copy another one than the
    /// hit's.
    pub session: String,
    pub node: NodeId,
}

/// One hit as the agent was shown it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// Its position among the hits the recall returned, from 0.
    pub pos: usize,
    /// The session the hit is from: the caller's, or a layer's.
    pub session: String,
    pub node: NodeId,
    /// The ids recall printed beside the hit as `also <id>`, in that order.
    /// They are of two kinds: another session's copy of the hit, merged into
    /// it, and a concept that was skipped as redundant with the hit, which can
    /// be another memory than the hit. Only ids that were printed belong here:
    /// not those that `+N more` stands for, and none for a [`How::Warned`]
    /// hit, whose block was not printed.
    pub also: Vec<Also>,
    pub how: How,
}

/// An id the recall showed, and the hit it stands under.
#[derive(Clone, Copy)]
struct Picked<'a> {
    session: &'a str,
    node: NodeId,
    hit: &'a Shown,
}

impl Shown {
    /// The ids that stand under this hit, each once: its own, then those of
    /// `also`. Two sessions can use one id; then only the first of them
    /// counts.
    fn ids(&self) -> impl Iterator<Item = Picked<'_>> {
        let own = Picked {
            session: &self.session,
            node: self.node,
            hit: self,
        };
        let also = self.also.iter().enumerate().filter(|(i, also)| {
            also.node != self.node && self.also[..*i].iter().all(|a| a.node != also.node)
        });
        std::iter::once(own).chain(also.map(|(_, also)| Picked {
            session: &also.session,
            node: also.node,
            hit: self,
        }))
    }

    /// The hit itself, as every line names it.
    fn event(&self) -> Value {
        json!({
            "pos": self.pos,
            "session": safe(&self.session),
            "node_id": self.node.0.to_string(),
            "how": self.how.as_str(),
        })
    }

    /// The hit as an `exposure` line lists it, with the ids beside it.
    fn listed(&self) -> Value {
        let also = self.also.iter().map(|a| id_event(&a.session, a.node));
        let mut hit = self.event();
        hit["also"] = Value::Array(also.collect());
        hit
    }
}

impl Picked<'_> {
    /// The pick as a `feedback` line holds it: the id that was picked, and the
    /// hit it stands under. The two can be different memories, so what the
    /// feedback says is about the id and not about the hit.
    fn event(self) -> Value {
        let mut pick = id_event(self.session, self.node);
        pick["hit"] = self.hit.event();
        pick
    }
}

/// A node id and the session it is from, on an event line.
fn id_event(session: &str, node: NodeId) -> Value {
    json!({ "session": safe(session), "node_id": node.0.to_string() })
}

/// What a recall showed, and to whom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exposure {
    /// The agent id of the recall, as the caller gave it.
    pub agent: String,
    /// The session the server handle serves.
    pub session: String,
    pub intent: Option<Intent>,
    pub work: Option<Work>,
    /// The hits that were shown: a whole block, the truncated first block,
    /// or a warning line, the hit's own or that of a copy merged into it. A
    /// hit cut by the budget without a warning is not in the list.
    pub shown: Vec<Shown>,
}

/// The build and configuration a recall was ranked by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub version: &'static str,
    pub git_sha: &'static str,
    /// SHA-256 of the serialized configuration, layer weights and floors.
    pub config: [u8; 32],
}

/// The facts of a recall that go to its `exposure` line and nowhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecallFacts {
    /// The `scope` argument, if one was sent.
    pub scope: Option<String>,
    pub policy: Policy,
    pub top_k: usize,
    pub max_tokens: usize,
    /// How many hits the recall returned, shown or not.
    pub returned: usize,
}

/// The time of one call: the monotonic clock, which the lifetime is measured
/// on, and the wall clock, which stamps the event line.
#[derive(Clone, Copy, Debug)]
pub struct At {
    pub mono: Instant,
    pub wall: Timestamp,
}

impl At {
    /// Both clocks, read now.
    pub fn now() -> At {
        At {
            mono: Instant::now(),
            wall: Timestamp::now(),
        }
    }
}

/// Who carried a feedback.
#[derive(Clone, Copy, Debug)]
pub struct Caller<'a> {
    /// The call's `agent_id` as sent, or `None` when it has none that is a
    /// string. Such a caller owns no handle.
    pub agent: Option<&'a str>,
    /// The session the server handle serves.
    pub session: &'a str,
    pub tool: Carrier,
}

words! {
    /// Why a feedback was refused, as the caller is told.
    Refusal {
        Malformed => "malformed",
        /// The handle was never issued, has left the table, is from before a
        /// restart, or is another agent's or session's. The caller is not told
        /// which.
        UnknownRecall => "unknown_recall",
        AlreadyAnswered => "already_answered",
        Expired => "expired",
        /// The pick is not the id of a hit that was shown. An id inside the
        /// text of a warning is none: the pick is the hit the warning was
        /// printed on or, when that hit was cut, the id the handle's text
        /// block lists as warned.
        NotShown => "not_shown",
        /// The pick names two shown ids or more: they share its 8 characters,
        /// or one id stands under two hits, as a hit's own or as `also <id>`.
        AmbiguousPick => "ambiguous_pick",
    }
}

/// The answer to a feedback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    /// The handle already has exactly this answer. Nothing is written.
    Duplicate,
    Refused(Refusal),
}

impl Verdict {
    /// `accepted`, `duplicate` or `refused`.
    pub fn status(self) -> &'static str {
        match self {
            Verdict::Accepted => "accepted",
            Verdict::Duplicate => "duplicate",
            Verdict::Refused(_) => "refused",
        }
    }

    /// The `feedback` object of the carrying call's structured result:
    /// `status`, and `reason` when refused.
    pub fn wire(self) -> Value {
        match self {
            Verdict::Refused(reason) => {
                json!({ "status": self.status(), "reason": reason.as_str() })
            }
            _ => json!({ "status": self.status() }),
        }
    }
}

/// What [`Table::issue`] returns: the handle, and its `exposure` line.
#[derive(Clone, Debug, PartialEq)]
pub struct Issued {
    pub handle: Handle,
    pub event: Value,
}

/// What [`Table::judge`] returns: the answer, and the line to append, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub verdict: Verdict,
    pub event: Option<Value>,
}

/// One live handle.
#[derive(Debug)]
struct Entry {
    exposure: Exposure,
    issued: Instant,
    /// The accepted feedback: the pick as sent, and the effect.
    answer: Option<(Option<Pick>, Effect)>,
}

/// The live handles of one process, oldest first.
///
/// One per process, behind one mutex, and not per session: a session served
/// on demand can detach while its handles are still awaited. A restart, or
/// another process taking the lease, starts from an empty table, so handles
/// from before are unknown there.
#[derive(Debug)]
pub struct Table {
    live: HashMap<Handle, Entry>,
    /// The live handles in the order they were issued.
    order: VecDeque<Handle>,
    cap: usize,
    lifetime: Duration,
}

impl Default for Table {
    fn default() -> Self {
        Table::new()
    }
}

impl Table {
    /// An empty table with [`MAX_LIVE`] and [`LIFETIME`].
    pub fn new() -> Table {
        Table::with_limits(MAX_LIVE, LIFETIME)
    }

    fn with_limits(cap: usize, lifetime: Duration) -> Table {
        Table {
            live: HashMap::new(),
            order: VecDeque::new(),
            cap: cap.max(1),
            lifetime,
        }
    }

    /// How many handles are live.
    pub fn len(&self) -> usize {
        self.live.len()
    }

    /// Whether no handle is live.
    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Issue a handle for a successful recall and keep its exposure.
    ///
    /// `draw` gives 40 random bits a call. A drawn handle that is live is
    /// drawn again, so a live handle is never given to a second recall. At
    /// the cap the oldest handle is dropped first. `None`, and nothing
    /// changed, only when every one of the draws was live: with a random
    /// `draw` that does not happen, and a recall then goes without a handle.
    pub fn issue(
        &mut self,
        exposure: Exposure,
        facts: &RecallFacts,
        at: At,
        draw: &mut dyn FnMut() -> u64,
    ) -> Option<Issued> {
        let handle = (0..DRAWS)
            .map(|_| Handle::from_bits(draw()))
            .find(|handle| !self.live.contains_key(handle))?;
        while self.live.len() >= self.cap {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.live.remove(&oldest);
        }
        let mut line = head(KIND_EXPOSURE, at);
        line.insert("recall_id".into(), json!(handle.to_string()));
        line.insert("session".into(), json!(safe(&exposure.session)));
        line.insert("agent_id".into(), json!(safe(&exposure.agent)));
        line.insert("intent".into(), json!(exposure.intent.map(Intent::as_str)));
        line.insert(
            "work".into(),
            json!(exposure.work.as_ref().map(Work::event)),
        );
        line.insert("scope".into(), json!(facts.scope.as_deref().map(safe)));
        line.insert(
            "policy".into(),
            json!({
                "version": facts.policy.version,
                "git_sha": facts.policy.git_sha,
                "config": hex::encode(facts.policy.config),
            }),
        );
        line.insert("top_k".into(), json!(facts.top_k));
        line.insert("max_tokens".into(), json!(facts.max_tokens));
        line.insert("returned".into(), json!(facts.returned));
        line.insert(
            "shown".into(),
            Value::Array(exposure.shown.iter().map(Shown::listed).collect()),
        );
        self.live.insert(
            handle,
            Entry {
                exposure,
                issued: at.mono,
                answer: None,
            },
        );
        self.order.push_back(handle);
        Some(Issued {
            handle,
            event: Value::Object(line),
        })
    }

    /// Judge the raw `feedback` value of a call.
    ///
    /// It never fails. Only [`Verdict::Accepted`] changes the table: the
    /// handle is answered. A refusal and a duplicate leave it as it was. The
    /// line of a refusal holds the reason, and the handle and the effect only
    /// when they parsed; there the reason for [`Refusal::UnknownRecall`] is
    /// `unknown` or `foreign`, which the caller is never told.
    pub fn judge(&mut self, raw: &Value, caller: Caller<'_>, at: At) -> Judged {
        let refused = |refusal: Refusal, reason: &str, bad: Malformed| Judged {
            verdict: Verdict::Refused(refusal),
            event: Some(refused_line(reason, bad, caller, at)),
        };
        let fb = match parse(raw) {
            Ok(fb) => fb,
            Err(bad) => return refused(Refusal::Malformed, Refusal::Malformed.as_str(), bad),
        };
        let parsed = Malformed {
            recall_id: Some(fb.recall_id),
            effect: Some(fb.effect),
        };
        let refuse = |refusal: Refusal| refused(refusal, refusal.as_str(), parsed);
        let Some(entry) = self.live.get_mut(&fb.recall_id) else {
            return refused(Refusal::UnknownRecall, "unknown", parsed);
        };
        if caller.agent != Some(entry.exposure.agent.as_str())
            || caller.session != entry.exposure.session
        {
            return refused(Refusal::UnknownRecall, "foreign", parsed);
        }
        if let Some(answer) = &entry.answer {
            if *answer == (fb.pick, fb.effect) {
                return Judged {
                    verdict: Verdict::Duplicate,
                    event: None,
                };
            }
            return refuse(Refusal::AlreadyAnswered);
        }
        if at.mono.saturating_duration_since(entry.issued) >= self.lifetime {
            return refuse(Refusal::Expired);
        }
        let picked = match &fb.pick {
            None => None,
            Some(pick) => {
                let ids = entry.exposure.shown.iter().flat_map(Shown::ids);
                let mut named = ids.filter(|id| pick.names(id.node));
                match (named.next(), named.next()) {
                    (None, _) => return refuse(Refusal::NotShown),
                    (Some(id), None) => Some(id),
                    (Some(_), Some(_)) => return refuse(Refusal::AmbiguousPick),
                }
            }
        };
        let mut line = head(KIND_FEEDBACK, at);
        line.insert("recall_id".into(), json!(fb.recall_id.to_string()));
        line.insert("session".into(), json!(safe(&entry.exposure.session)));
        line.insert("agent_id".into(), json!(safe(&entry.exposure.agent)));
        line.insert("carried_by".into(), json!(caller.tool.as_str()));
        line.insert("effect".into(), json!(fb.effect.as_str()));
        line.insert("pick".into(), json!(picked.map(Picked::event)));
        line.insert(
            "intent".into(),
            json!(entry.exposure.intent.map(Intent::as_str)),
        );
        line.insert(
            "work".into(),
            json!(entry.exposure.work.as_ref().map(Work::event)),
        );
        entry.answer = Some((fb.pick, fb.effect));
        Judged {
            verdict: Verdict::Accepted,
            event: Some(Value::Object(line)),
        }
    }
}

/// The head every event line carries: `v`, the server's time, and `kind`.
fn head(kind: &str, at: At) -> Map<String, Value> {
    let mut line = Map::new();
    line.insert("v".into(), json!(EVENT_VERSION));
    line.insert("ts".into(), json!(at.wall.to_offset_text()));
    line.insert("kind".into(), json!(kind));
    line
}

/// A `feedback_refused` line: the reason, who carried it, and of the feedback
/// itself only the handle and the effect, when they parsed.
fn refused_line(reason: &str, parsed: Malformed, caller: Caller<'_>, at: At) -> Value {
    let mut line = head(KIND_REFUSED, at);
    line.insert("reason".into(), json!(reason));
    line.insert("session".into(), json!(safe(caller.session)));
    line.insert("agent_id".into(), json!(caller.agent.map(safe)));
    line.insert("carried_by".into(), json!(caller.tool.as_str()));
    if let Some(handle) = parsed.recall_id {
        line.insert("recall_id".into(), json!(handle.to_string()));
    }
    if let Some(effect) = parsed.effect {
        line.insert("effect".into(), json!(effect.as_str()));
    }
    Value::Object(line)
}

#[cfg(test)]
mod tests;
