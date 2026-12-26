//! The replay itself: event lines in, counts and estimates out. No I/O.
//!
//! [`Replay::line`] takes one line of an event file, and the lines must come
//! in file order. `impl Display` prints the report. `main.rs` is the only
//! reader of files, and `tests/feedback_replay.rs` drives this module through
//! `#[path]`.
//!
//! # The estimate
//!
//! A feedback is *judged* when its effect says whether the recall helped:
//! `changed_plan`, `confirmed_plan` and `avoided_error` are 1, `misleading`
//! and `none` are 0. `unsure`, a refused feedback and a recall without
//! feedback are unknown and are never counted as 0.
//!
//! An *episode* is one full work tag (project, repo, ticket, objective). All
//! judged feedback of one episode and intent is averaged, and that mean
//! enters with weight 1, however many feedbacks it is made of. A feedback
//! whose recall had no work tag is counted and scored, and not learned from.
//!
//! The levels are global, project, (project, repo) and (project, repo,
//! ticket), each per intent, and a work tag reaches down to its last known
//! value. With `n` the episodes with judged feedback at a level and `S` the
//! sum of their means:
//!
//! ```text
//! p(global) = (1 + S) / (2 + n)
//! p(child)  = (4 * p(parent) + S) / (4 + n)
//! ```
//!
//! So a level without data has its parent's estimate.
//!
//! # No look ahead
//!
//! The prediction for a recall is taken when its `exposure` line is read,
//! from the lines before it, and is never touched again. A feedback is scored
//! against that prediction first and learned from afterwards. The lines are
//! never sorted: the server appends them in arrival order.
//!
//! # A recall id in two exposure lines
//!
//! This happens when the files overlap or one is given twice, and it can
//! happen when a handle is drawn a second time, after a restart or once the
//! first has left the table. Nothing in the file says which of the two
//! recalls a later feedback answers. So the second exposure line is counted
//! and skipped, and every feedback for that id from then on is counted and
//! skipped. What the first recall had before stays, since a feedback that
//! came before the second exposure can only be about the first.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

use lambo::feedback::{
    Carrier, Effect, Handle, How, Intent, EVENT_VERSION, KIND_EXPOSURE, KIND_FEEDBACK, KIND_REFUSED,
};
use serde_json::{Map, Value};

/// The weight of the parent's estimate in a child level's, in episodes.
const PARENT_WEIGHT: f64 = 4.0;

/// The `reason` words of a `feedback_refused` line. The file says `unknown`
/// and `foreign` where the caller is told `unknown_recall`.
const REASONS: [&str; 7] = [
    "malformed",
    "unknown",
    "foreign",
    "already_answered",
    "expired",
    "not_shown",
    "ambiguous_pick",
];

/// How many memories the report lists with their pick counts.
const MEMORIES_LISTED: usize = 20;

/// The work tag of a recall, as the file holds it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Work {
    pub project: Option<String>,
    pub repo: Option<String>,
    pub ticket: Option<String>,
    pub objective: Option<String>,
}

impl Work {
    /// The values the levels below global are keyed by: project, repo and
    /// ticket, up to the first that is absent.
    fn chain(&self) -> Vec<String> {
        [&self.project, &self.repo, &self.ticket]
            .into_iter()
            .map_while(|value| value.clone())
            .collect()
    }
}

/// What the replay predicted for one recall, at its exposure line.
#[derive(Clone, Debug, PartialEq)]
pub struct Prediction {
    /// Read by the tests only.
    #[allow(dead_code)]
    pub recall_id: String,
    /// The estimate at the deepest level of the recall's work tag.
    pub p: f64,
    /// The estimate at the global level of the recall's intent.
    pub baseline: f64,
}

/// Lines that were skipped, by why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Empty, or only white space.
    pub blank: u64,
    /// Not one JSON object: a torn line and two joined lines too.
    pub unparsed: u64,
    /// A JSON object whose `v` is not 1.
    pub other_version: u64,
    /// Version 1, and a `kind` this replay does not know.
    pub unknown_kind: u64,
    /// Version 1 and a known kind, without the fields of that kind.
    pub invalid: u64,
}

/// What became of the `exposure` and `feedback` lines that parsed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Joins {
    pub exposure_lines: u64,
    /// Exposure lines whose recall id an earlier exposure line had.
    pub repeated_exposures: u64,
    pub feedback_lines: u64,
    /// Feedback lines that were joined to a recall and counted.
    pub joined: u64,
    /// Feedback lines with no exposure line before them.
    pub orphans: u64,
    /// Feedback lines whose recall id two exposure lines had.
    pub for_repeated: u64,
    /// Feedback lines whose agent, session, intent or work is not their
    /// exposure's.
    pub mismatched: u64,
    /// Feedback lines for a recall that already had one.
    pub second: u64,
    /// Judged feedback of a recall without a work tag: scored, not learned.
    pub judged_without_work: u64,
    /// Joined feedback lines with a pick.
    pub picks: u64,
    /// Of those, picks of an id printed as `also <id>`, not the hit's own.
    pub also_picks: u64,
}

/// Sums of squared error and of log loss over the scored predictions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scores {
    pub scored: u64,
    brier: f64,
    log: f64,
    base_brier: f64,
    base_log: f64,
}

impl Scores {
    fn add(&mut self, prediction: &Prediction, helped: bool) {
        let y = if helped { 1.0 } else { 0.0 };
        let loss = |p: f64| -> f64 {
            if helped {
                -p.ln()
            } else {
                -(1.0 - p).ln()
            }
        };
        self.scored += 1;
        self.brier += (prediction.p - y).powi(2);
        self.log += loss(prediction.p);
        self.base_brier += (prediction.baseline - y).powi(2);
        self.base_log += loss(prediction.baseline);
    }

    fn mean(&self, sum: f64) -> Option<f64> {
        (self.scored > 0).then(|| sum / self.scored as f64)
    }

    /// The mean squared error of the predictions; `None` with nothing scored.
    pub fn brier(&self) -> Option<f64> {
        self.mean(self.brier)
    }

    pub fn log_loss(&self) -> Option<f64> {
        self.mean(self.log)
    }

    pub fn baseline_brier(&self) -> Option<f64> {
        self.mean(self.base_brier)
    }

    pub fn baseline_log_loss(&self) -> Option<f64> {
        self.mean(self.base_log)
    }
}

/// Where a tagged recall stands in the work of its agent id and session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thread {
    /// The same episode as the tagged recall before it.
    Continued,
    /// An episode seen before, after another one.
    Revisited,
    /// An episode not seen before.
    New,
    /// The recall has no work tag.
    Untagged,
}

impl Thread {
    const ALL: [Thread; 4] = [
        Thread::Continued,
        Thread::Revisited,
        Thread::New,
        Thread::Untagged,
    ];

    fn label(self) -> &'static str {
        match self {
            Thread::Continued => "same episode continued",
            Thread::Revisited => "episode revisited after another",
            Thread::New => "new episode",
            Thread::Untagged => "no work tag",
        }
    }
}

/// How the recalls of one group were answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub recalls: u64,
    /// With a joined feedback, judged or `unsure`.
    pub feedback: u64,
    pub judged: u64,
    pub helped: u64,
    pub unsure: u64,
    /// Without a joined feedback, and with a refused one that named them.
    pub refused_only: u64,
    /// Without any feedback line that names them.
    pub silent: u64,
}

/// One recall, from its exposure line on.
#[derive(Debug)]
struct Seen {
    agent: String,
    session: String,
    intent: Option<Intent>,
    work: Option<Work>,
    /// Its place in [`Replay::predictions`].
    prediction: usize,
    thread: Thread,
    showed: bool,
    answer: Option<Effect>,
    refused: bool,
    /// A second exposure line had this recall id.
    repeated: bool,
}

/// The work of one agent id and session so far.
#[derive(Debug, Default)]
struct Trail {
    last: Option<Work>,
    seen: HashSet<Work>,
}

/// The judged feedback of one episode and intent.
#[derive(Clone, Copy, Debug, Default)]
struct Episode {
    helped: u32,
    judged: u32,
}

impl Episode {
    fn mean(self) -> Option<f64> {
        (self.judged > 0).then(|| f64::from(self.helped) / f64::from(self.judged))
    }
}

/// The evidence at one level and intent.
#[derive(Clone, Copy, Debug, Default)]
struct Sums {
    /// Episodes with judged feedback.
    n: u32,
    /// The sum of their means.
    s: f64,
}

/// Counts by key.
#[derive(Debug)]
struct Tally<K>(HashMap<K, u64>);

impl<K> Default for Tally<K> {
    fn default() -> Self {
        Tally(HashMap::new())
    }
}

impl<K: Hash + Eq> Tally<K> {
    fn add(&mut self, key: K) {
        *self.0.entry(key).or_default() += 1;
    }

    fn get(&self, key: &K) -> u64 {
        self.0.get(key).copied().unwrap_or(0)
    }
}

/// The pick of a feedback line: the id, and the hit it stands under.
struct Picked {
    session: String,
    node: String,
    pos: u64,
    how: How,
    /// The id is the hit's own, not one printed beside it.
    own: bool,
}

/// A line of version 1 and a known kind that lacks a field of its kind.
struct Invalid;

type Line = Map<String, Value>;

fn text<'a>(line: &'a Line, key: &str) -> Result<&'a str, Invalid> {
    line.get(key).and_then(Value::as_str).ok_or(Invalid)
}

/// An enumerated word that must be there.
fn word<T>(line: &Line, key: &str, parse: fn(&str) -> Option<T>) -> Result<T, Invalid> {
    parse(text(line, key)?).ok_or(Invalid)
}

/// An enumerated word, or `null`.
fn word_or_null<T>(
    line: &Line,
    key: &str,
    parse: fn(&str) -> Option<T>,
) -> Result<Option<T>, Invalid> {
    match line.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(word)) => parse(word).map(Some).ok_or(Invalid),
        Some(_) => Err(Invalid),
    }
}

fn recall_id(line: &Line) -> Result<String, Invalid> {
    let id = text(line, "recall_id")?;
    Handle::parse(id).map(|_| id.to_string()).ok_or(Invalid)
}

fn work(line: &Line) -> Result<Option<Work>, Invalid> {
    let tag = match line.get("work") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(tag)) => tag,
        Some(_) => return Err(Invalid),
    };
    let value = |key: &str| match tag.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(Invalid),
    };
    let work = Work {
        project: value("project")?,
        repo: value("repo")?,
        ticket: value("ticket")?,
        objective: value("objective")?,
    };
    let empty = [&work.project, &work.repo, &work.ticket, &work.objective]
        .iter()
        .all(|value| value.is_none());
    Ok((!empty).then_some(work))
}

/// Whether the `shown` list of an exposure line holds a hit. Each entry must
/// have a position and a known `how`.
fn showed(line: &Line) -> Result<bool, Invalid> {
    let shown = line.get("shown").and_then(Value::as_array).ok_or(Invalid)?;
    for hit in shown {
        let hit = hit.as_object().ok_or(Invalid)?;
        hit.get("pos").and_then(Value::as_u64).ok_or(Invalid)?;
        word(hit, "how", How::parse)?;
    }
    Ok(!shown.is_empty())
}

fn pick(line: &Line) -> Result<Option<Picked>, Invalid> {
    let pick = match line.get("pick") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(pick)) => pick,
        Some(_) => return Err(Invalid),
    };
    let hit = pick.get("hit").and_then(Value::as_object).ok_or(Invalid)?;
    let (session, node) = (text(pick, "session")?, text(pick, "node_id")?);
    Ok(Some(Picked {
        session: session.to_string(),
        node: node.to_string(),
        pos: hit.get("pos").and_then(Value::as_u64).ok_or(Invalid)?,
        how: word(hit, "how", How::parse)?,
        own: text(hit, "session")? == session && text(hit, "node_id")? == node,
    }))
}

/// `Some(true)` when the effect says the recall helped, `Some(false)` when it
/// says it did not, and `None` for `unsure`.
pub fn judged(effect: Effect) -> Option<bool> {
    match effect {
        Effect::ChangedPlan | Effect::ConfirmedPlan | Effect::AvoidedError => Some(true),
        Effect::Misleading | Effect::None => Some(false),
        Effect::Unsure => None,
    }
}

/// The state of one pass over the event lines, and its report.
#[derive(Debug, Default)]
pub struct Replay {
    pub lines: u64,
    pub skipped: Skipped,
    pub joins: Joins,
    pub refused_lines: u64,
    /// One per used exposure line, in file order.
    pub predictions: Vec<Prediction>,
    /// The scores of all scored predictions.
    pub scores: Scores,
    /// The ids picked by a `misleading` feedback: recall id, session, node id.
    pub misleading: Vec<(String, String, String)>,

    recalls: HashMap<String, Seen>,
    trails: HashMap<(String, String), Trail>,
    episodes: HashMap<(Work, Option<Intent>), Episode>,
    sums: HashMap<(Option<Intent>, Vec<String>), Sums>,
    scores_by_thread: HashMap<Thread, Scores>,
    refused_by_reason: Tally<&'static str>,
    refused_by_carrier: Tally<Carrier>,
    by_carrier: Tally<Carrier>,
    by_intent: Tally<(Option<Intent>, Effect)>,
    /// By the position of the hit the pick stands under; `None` is no pick.
    by_pos: Tally<(Option<u64>, Effect)>,
    by_how: Tally<(Option<How>, Effect)>,
    /// By the picked id: session and node id.
    by_memory: Tally<((String, String), Effect)>,
}

impl Replay {
    pub fn new() -> Replay {
        Replay::default()
    }

    /// The next line of the file, without its line feed.
    pub fn line(&mut self, line: &[u8]) {
        self.lines += 1;
        if line.iter().all(u8::is_ascii_whitespace) {
            self.skipped.blank += 1;
            return;
        }
        let Ok(Value::Object(line)) = serde_json::from_slice::<Value>(line) else {
            self.skipped.unparsed += 1;
            return;
        };
        if line.get("v").and_then(Value::as_u64) != Some(u64::from(EVENT_VERSION)) {
            self.skipped.other_version += 1;
            return;
        }
        let read = match line.get("kind").and_then(Value::as_str) {
            Some(KIND_EXPOSURE) => self.exposure(&line),
            Some(KIND_FEEDBACK) => self.feedback(&line),
            Some(KIND_REFUSED) => self.refused(&line),
            _ => {
                self.skipped.unknown_kind += 1;
                return;
            }
        };
        if read.is_err() {
            self.skipped.invalid += 1;
        }
    }

    fn exposure(&mut self, line: &Line) -> Result<(), Invalid> {
        let id = recall_id(line)?;
        let agent = text(line, "agent_id")?.to_string();
        let session = text(line, "session")?.to_string();
        let intent = word_or_null(line, "intent", Intent::parse)?;
        let work = work(line)?;
        let showed = showed(line)?;

        self.joins.exposure_lines += 1;
        if let Some(first) = self.recalls.get_mut(&id) {
            first.repeated = true;
            self.joins.repeated_exposures += 1;
            return Ok(());
        }
        let thread = match &work {
            None => Thread::Untagged,
            Some(work) => {
                let trail = self
                    .trails
                    .entry((session.clone(), agent.clone()))
                    .or_default();
                let thread = if trail.last.as_ref() == Some(work) {
                    Thread::Continued
                } else if trail.seen.contains(work) {
                    Thread::Revisited
                } else {
                    Thread::New
                };
                trail.seen.insert(work.clone());
                trail.last = Some(work.clone());
                thread
            }
        };
        // The prediction is taken here and nowhere else: only the lines
        // before this one have been learned from.
        let (p, baseline) = self.estimate(intent, work.as_ref());
        self.predictions.push(Prediction {
            recall_id: id.clone(),
            p,
            baseline,
        });
        self.recalls.insert(
            id,
            Seen {
                agent,
                session,
                intent,
                work,
                prediction: self.predictions.len() - 1,
                thread,
                showed,
                answer: None,
                refused: false,
                repeated: false,
            },
        );
        Ok(())
    }

    fn feedback(&mut self, line: &Line) -> Result<(), Invalid> {
        let id = recall_id(line)?;
        let effect = word(line, "effect", Effect::parse)?;
        let carrier = word(line, "carried_by", Carrier::parse)?;
        let agent = text(line, "agent_id")?;
        let session = text(line, "session")?;
        let intent = word_or_null(line, "intent", Intent::parse)?;
        let work = work(line)?;
        let pick = pick(line)?;

        self.joins.feedback_lines += 1;
        let Some(seen) = self.recalls.get_mut(&id) else {
            self.joins.orphans += 1;
            return Ok(());
        };
        if seen.repeated {
            self.joins.for_repeated += 1;
            return Ok(());
        }
        if seen.agent != agent
            || seen.session != session
            || seen.intent != intent
            || seen.work != work
        {
            self.joins.mismatched += 1;
            return Ok(());
        }
        if seen.answer.is_some() {
            self.joins.second += 1;
            return Ok(());
        }
        seen.answer = Some(effect);
        let (thread, prediction) = (seen.thread, seen.prediction);

        self.joins.joined += 1;
        self.by_carrier.add(carrier);
        self.by_intent.add((intent, effect));
        self.by_pos
            .add((pick.as_ref().map(|pick| pick.pos), effect));
        self.by_how
            .add((pick.as_ref().map(|pick| pick.how), effect));
        if let Some(pick) = pick {
            self.joins.picks += 1;
            if !pick.own {
                self.joins.also_picks += 1;
            }
            if effect == Effect::Misleading {
                self.misleading
                    .push((id, pick.session.clone(), pick.node.clone()));
            }
            self.by_memory.add(((pick.session, pick.node), effect));
        }

        let Some(helped) = judged(effect) else {
            return Ok(());
        };
        // Scored against what was predicted at the exposure, then learned.
        let prediction = &self.predictions[prediction];
        self.scores.add(prediction, helped);
        self.scores_by_thread
            .entry(thread)
            .or_default()
            .add(prediction, helped);
        match work {
            Some(work) => self.learn(intent, work, helped),
            None => self.joins.judged_without_work += 1,
        }
        Ok(())
    }

    fn refused(&mut self, line: &Line) -> Result<(), Invalid> {
        let reason = text(line, "reason")?;
        let reason = REASONS.iter().find(|known| **known == reason);
        let reason = *reason.ok_or(Invalid)?;
        let carrier = word(line, "carried_by", Carrier::parse)?;
        // The handle is there only when it could be read.
        let id = match line.get("recall_id") {
            None => None,
            Some(_) => Some(recall_id(line)?),
        };
        self.refused_lines += 1;
        self.refused_by_reason.add(reason);
        self.refused_by_carrier.add(carrier);
        if let Some(seen) = id.and_then(|id| self.recalls.get_mut(&id)) {
            seen.refused = true;
        }
        Ok(())
    }

    /// Add one judged feedback to its episode, and the episode's new mean to
    /// every level above it.
    fn learn(&mut self, intent: Option<Intent>, work: Work, helped: bool) {
        let chain = work.chain();
        let episode = self.episodes.entry((work, intent)).or_default();
        let before = episode.mean();
        episode.judged += 1;
        episode.helped += u32::from(helped);
        let after = episode.mean().unwrap_or(0.0);
        for depth in 0..=chain.len() {
            let sums = self
                .sums
                .entry((intent, chain[..depth].to_vec()))
                .or_default();
            match before {
                None => {
                    sums.n += 1;
                    sums.s += after;
                }
                Some(before) => sums.s += after - before,
            }
        }
    }

    /// The estimate for a recall of this intent and work from what was
    /// learned so far: at the deepest level of the work tag, and at the
    /// global level.
    pub fn estimate(&self, intent: Option<Intent>, work: Option<&Work>) -> (f64, f64) {
        let chain = work.map(Work::chain).unwrap_or_default();
        self.rate(intent, &chain)
    }

    fn rate(&self, intent: Option<Intent>, chain: &[String]) -> (f64, f64) {
        let at = |depth: usize| {
            let sums = self.sums.get(&(intent, chain[..depth].to_vec()));
            sums.copied().unwrap_or_default()
        };
        let top = at(0);
        let global = (1.0 + top.s) / (2.0 + f64::from(top.n));
        let p = (1..=chain.len()).fold(global, |parent, depth| {
            let sums = at(depth);
            (PARENT_WEIGHT * parent + sums.s) / (PARENT_WEIGHT + f64::from(sums.n))
        });
        (p, global)
    }

    /// The scores of the predictions for recalls of one kind of thread.
    pub fn scores_of(&self, thread: Thread) -> Scores {
        self.scores_by_thread
            .get(&thread)
            .copied()
            .unwrap_or_default()
    }

    /// The coverage of the recalls that `keep` takes, by intent, by whether
    /// the recall had a work tag and by whether it showed a hit.
    pub fn coverage(&self, keep: impl Fn(Option<Intent>, bool, bool) -> bool) -> Coverage {
        let mut all = Coverage::default();
        let kept = self
            .recalls
            .values()
            .filter(|seen| keep(seen.intent, seen.work.is_some(), seen.showed));
        for seen in kept {
            all.recalls += 1;
            match seen.answer.map(judged) {
                Some(verdict) => {
                    all.feedback += 1;
                    match verdict {
                        Some(helped) => {
                            all.judged += 1;
                            all.helped += u64::from(helped);
                        }
                        None => all.unsure += 1,
                    }
                }
                None if seen.refused => all.refused_only += 1,
                None => all.silent += 1,
            }
        }
        all
    }
}

/// A count and what it is out of. With nothing under it the rate is unknown.
struct Of(u64, u64);

impl fmt::Display for Of {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Of(part, whole) = *self;
        if whole == 0 {
            write!(f, "unknown (0 of 0)")
        } else {
            let percent = 100.0 * part as f64 / whole as f64;
            write!(f, "{part} of {whole} ({percent:.1}%)")
        }
    }
}

/// A mean, or `unknown` when it is over nothing.
struct Mean(Option<f64>);

impl fmt::Display for Mean {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(mean) => write!(f, "{mean:.4}"),
            None => write!(f, "unknown"),
        }
    }
}

fn intent_label(intent: Option<Intent>) -> &'static str {
    intent.map_or("(no intent)", Intent::as_str)
}

/// Every intent in the order of the wire documentation, then none.
fn intents() -> impl Iterator<Item = Option<Intent>> {
    Intent::ALL
        .iter()
        .copied()
        .map(Some)
        .chain(std::iter::once(None))
}

fn level_label(chain: &[String]) -> String {
    let names = ["project", "repo", "ticket"];
    if chain.is_empty() {
        return "global".to_string();
    }
    let parts: Vec<String> = names
        .iter()
        .zip(chain)
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    parts.join(" ")
}

fn write_coverage(f: &mut fmt::Formatter<'_>, label: &str, c: Coverage) -> fmt::Result {
    let n = c.recalls;
    if n == 0 {
        return writeln!(f, "  {label}: 0 recalls, so every rate is unknown");
    }
    writeln!(f, "  {label}: {n} recalls")?;
    writeln!(
        f,
        "      with feedback {}; judged {}; unsure {}",
        Of(c.feedback, n),
        Of(c.judged, n),
        Of(c.unsure, n)
    )?;
    writeln!(
        f,
        "      without: only a refused feedback {}; no feedback line {}",
        Of(c.refused_only, n),
        Of(c.silent, n)
    )?;
    writeln!(f, "      helped {} of the judged", Of(c.helped, c.judged))
}

/// One row of an effect table: the row's total, then each effect's count.
/// A row without feedback is left out.
fn write_effects<K: Hash + Eq + Clone>(
    f: &mut fmt::Formatter<'_>,
    label: &str,
    tally: &Tally<(K, Effect)>,
    key: K,
) -> fmt::Result {
    let count = |effect: &Effect| tally.get(&(key.clone(), *effect));
    let total: u64 = Effect::ALL.iter().map(count).sum();
    if total == 0 {
        return Ok(());
    }
    let cells: Vec<String> = Effect::ALL
        .iter()
        .map(|effect| format!("{} {}", effect.as_str(), count(effect)))
        .collect();
    writeln!(f, "  {label}, {total} feedbacks: {}", cells.join(", "))
}

fn write_scores(f: &mut fmt::Formatter<'_>, label: &str, s: Scores) -> fmt::Result {
    if s.scored == 0 {
        return writeln!(f, "  {label}: unknown, 0 predictions scored");
    }
    writeln!(f, "  {label}, over {} scored predictions:", s.scored)?;
    writeln!(
        f,
        "      Brier score {} (baseline {}); log loss {} (baseline {})",
        Mean(s.brier()),
        Mean(s.baseline_brier()),
        Mean(s.log_loss()),
        Mean(s.baseline_log_loss())
    )
}

impl fmt::Display for Replay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (skipped, joins) = (self.skipped, self.joins);
        let read = skipped.blank
            + skipped.unparsed
            + skipped.other_version
            + skipped.unknown_kind
            + skipped.invalid;

        f.write_str(
            "Recall feedback replay (experimental, #380)\n\n\
             Read from the event files alone, in the order given. It writes nothing\n\
             and changes no ranking. It repeats ids and work tag values from the files,\n\
             so keep it as private as the files.\n\nLines\n",
        )?;
        let n = self.lines;
        writeln!(f, "  read: {n}")?;
        for (label, count) in [
            ("read as events", n - read),
            ("skipped, blank", skipped.blank),
            (
                "skipped, does not parse (a torn or a joined line too)",
                skipped.unparsed,
            ),
            ("skipped, another version than 1", skipped.other_version),
            ("skipped, an unknown kind", skipped.unknown_kind),
            ("skipped, a known kind without its fields", skipped.invalid),
        ] {
            writeln!(f, "  {label}: {}", Of(count, n))?;
        }
        f.write_str(
            "  Lines the server dropped are not in the files. A running server counts\n  \
             them in lambo_stats, as feedback_dropped_lines.\n\nRecalls (exposure lines)\n",
        )?;
        let n = joins.exposure_lines;
        writeln!(f, "  exposure lines: {n}")?;
        writeln!(
            f,
            "  counted as a recall: {}",
            Of(n - joins.repeated_exposures, n)
        )?;
        writeln!(
            f,
            "  not counted, a recall id that an earlier exposure line had: {}",
            Of(joins.repeated_exposures, n)
        )?;

        let n = joins.feedback_lines;
        writeln!(
            f,
            "\nAccepted feedback (feedback lines)\n  feedback lines: {n}"
        )?;
        for (label, count) in [
            ("joined to a recall and counted", joins.joined),
            (
                "not counted, an orphan (no exposure line before it)",
                joins.orphans,
            ),
            (
                "not counted, its recall id is in two exposure lines",
                joins.for_repeated,
            ),
            (
                "not counted, another agent, session, intent or work than its exposure",
                joins.mismatched,
            ),
            (
                "not counted, its recall already had a feedback",
                joins.second,
            ),
        ] {
            writeln!(f, "  {label}: {}", Of(count, n))?;
        }
        if joins.repeated_exposures + joins.for_repeated > 0 {
            f.write_str(
                "  A repeated recall id means that the files overlap, or that a handle was\n  \
                 drawn twice. Nothing says which recall such a feedback answers, so the\n  \
                 coverage below can be too low by the feedback lines not counted for it.\n",
            )?;
        }
        for carrier in Carrier::ALL {
            writeln!(
                f,
                "  carried by {}: {} of the joined",
                carrier.as_str(),
                Of(self.by_carrier.get(carrier), joins.joined)
            )?;
        }
        f.write_str(
            "  Whether an episode wrote anything is not in these files: only a feedback\n  \
             line names the tool that carried it.\n\nRefused feedback (feedback_refused lines)\n",
        )?;
        let n = self.refused_lines;
        writeln!(f, "  refused lines: {n}")?;
        for reason in REASONS {
            let count = self.refused_by_reason.get(&reason);
            writeln!(f, "  reason {reason}: {}", Of(count, n))?;
        }
        for carrier in Carrier::ALL {
            let count = self.refused_by_carrier.get(carrier);
            writeln!(f, "  carried by {}: {}", carrier.as_str(), Of(count, n))?;
        }
        f.write_str(
            "  A refused feedback is unknown. It is never counted as a 0.\n\n\
             Coverage of the recalls\n  \
             Judged is changed_plan, confirmed_plan and avoided_error (helped) and\n  \
             misleading and none (did not). Unsure, refused and missing are unknown.\n",
        )?;
        write_coverage(f, "all", self.coverage(|_, _, _| true))?;
        for intent in intents() {
            let label = format!("intent {}", intent_label(intent));
            write_coverage(f, &label, self.coverage(|i, _, _| i == intent))?;
        }
        for (label, tagged) in [("with a work tag", true), ("without a work tag", false)] {
            write_coverage(f, label, self.coverage(|_, w, _| w == tagged))?;
        }
        for (label, showed) in [("showed a hit", true), ("showed no hit", false)] {
            write_coverage(f, label, self.coverage(|_, _, s| s == showed))?;
        }

        writeln!(f, "\nEffects of the {} joined feedbacks", joins.joined)?;
        for intent in intents() {
            let label = format!("intent {}", intent_label(intent));
            write_effects(f, &label, &self.by_intent, intent)?;
        }
        let mut positions: Vec<u64> = self.by_pos.0.keys().filter_map(|(pos, _)| *pos).collect();
        positions.sort_unstable();
        positions.dedup();
        for pos in positions {
            let label = format!("pick under the hit at position {pos}");
            write_effects(f, &label, &self.by_pos, Some(pos))?;
        }
        write_effects(f, "no pick", &self.by_pos, None)?;
        for how in How::ALL {
            let label = format!("pick under a hit shown as {}", how.as_str());
            write_effects(f, &label, &self.by_how, Some(*how))?;
        }
        writeln!(
            f,
            "  picks of an id printed beside the hit (also): {} of the picks",
            Of(joins.also_picks, joins.picks)
        )?;
        f.write_str(
            "  With two or more warned ids an agent may pick the wrong one, so read the\n  \
             warned row apart.\n\nPredictions\n  \
             One per recall, taken at its exposure line from the lines before it.\n  \
             The baseline is the global level of the recall's intent alone.\n",
        )?;
        writeln!(
            f,
            "  scored against a judged feedback: {}",
            Of(self.scores.scored, self.predictions.len() as u64)
        )?;
        write_scores(f, "all", self.scores)?;
        for thread in Thread::ALL {
            write_scores(f, thread.label(), self.scores_of(thread))?;
        }

        f.write_str(
            "\nEstimate at the end of the files\n  \
             n is the episodes with judged feedback at the level, each counted once per\n  \
             intent, and S the sum of their means. p(global) = (1 + S) / (2 + n), and\n  \
             below it p = (4 * p(parent) + S) / (4 + n). A level that is not listed has\n  \
             no data and its parent's p. With no data at all p is 0.5.\n",
        )?;
        writeln!(
            f,
            "  judged feedback without a work tag, scored and not learned from: {}",
            Of(joins.judged_without_work, self.scores.scored)
        )?;
        let mut levels: Vec<&(Option<Intent>, Vec<String>)> = self.sums.keys().collect();
        let place = |intent: &Option<Intent>| intents().position(|i| i == *intent);
        levels.sort_by(|a, b| (place(&a.0), &a.1).cmp(&(place(&b.0), &b.1)));
        if levels.is_empty() {
            writeln!(f, "  no episode has a judged feedback")?;
        }
        for key in levels {
            let (sums, (p, _)) = (self.sums[key], self.rate(key.0, &key.1));
            writeln!(
                f,
                "  {} | {}: n {}, S {:.3}, p {p:.4}",
                intent_label(key.0),
                level_label(&key.1),
                sums.n,
                sums.s
            )?;
        }

        f.write_str(
            "\nPicks per memory\n  \
             Counts only, and no estimate: one pick per recall says nothing about the\n  \
             hits that were not picked.\n",
        )?;
        let mut memories: HashMap<&(String, String), u64> = HashMap::new();
        for ((memory, _), count) in &self.by_memory.0 {
            *memories.entry(memory).or_default() += count;
        }
        let mut memories: Vec<(&(String, String), u64)> = memories.into_iter().collect();
        memories.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        writeln!(
            f,
            "  memories picked: {}, listed: {}",
            memories.len(),
            memories.len().min(MEMORIES_LISTED)
        )?;
        for (memory, total) in memories.into_iter().take(MEMORIES_LISTED) {
            let cells: Vec<String> = Effect::ALL
                .iter()
                .map(|effect| (effect, self.by_memory.get(&(memory.clone(), *effect))))
                .filter(|(_, count)| *count > 0)
                .map(|(effect, count)| format!("{} {count}", effect.as_str()))
                .collect();
            let (session, node) = memory;
            writeln!(
                f,
                "  {node} in {session}, {total} picks: {}",
                cells.join(", ")
            )?;
        }

        writeln!(
            f,
            "\nReported as misleading, for someone to check\n  {} of the joined feedbacks",
            Of(self.misleading.len() as u64, joins.joined)
        )?;
        for (recall, session, node) in &self.misleading {
            writeln!(f, "  recall {recall}: {node} in {session}")?;
        }

        f.write_str(
            "\nLimits\n  \
             - Usefulness here is what an agent reported. It is not the truth, and\n    \
             confirmed_plan is the easy answer. No outcome was checked.\n  \
             - An agent id is what the caller says, and several conversations often\n    \
             share one. Then continued, revisited and new above can be wrong.\n  \
             - Feedback may not be missing at random: recalls that helped may be\n    \
             answered more often than the others, and the last recalls of a file may\n    \
             be answered after it ends.\n  \
             - This changes no ranking. Nothing in Lambo reads this report or the files.\n",
        )
    }
}
