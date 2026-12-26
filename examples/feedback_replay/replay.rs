//! The replay itself: event lines in, counts and estimates out. No I/O.
//!
//! [`Replay::line`] takes one line of an event file, and the lines must come
//! in file order. `impl Display` prints the report. `main.rs` is the only
//! reader of files, and `tests/feedback_replay.rs` drives both through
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
//! from the lines before it, and is never touched again. Its feedback is
//! scored against that prediction. The lines are never sorted: the server
//! appends them in arrival order. Files given in the wrong order would undo
//! this, so the lines with an earlier `ts` than a line before them are
//! counted, and the report says what that means when there are any.
//!
//! # Files that overlap
//!
//! A line with the bytes of a line read before, but for a carriage return at
//! its end, is the same event, since an event line holds a random handle and a
//! time. It is counted as read before
//! and not used. So a file given twice, or after an earlier copy of itself,
//! changes only how many lines were read and read before; a copy that ends
//! inside a line adds one that does not parse. The one exception is two
//! refusals of the same kind in the same instant, which count as one. Only a
//! 64-bit hash of each line is kept.
//!
//! # A recall id in two exposure lines
//!
//! Two different exposure lines have one recall id when a handle is drawn a
//! second time, after a restart or once the first has left the table. Nothing
//! in the file says which of the two recalls a later feedback answers. So the
//! second exposure line is counted and skipped, and every feedback for that id
//! from then on is counted and skipped. What the first recall had before
//! stays, since a feedback that came before the second exposure can only be
//! about the first.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::{self, Display};
use std::hash::{DefaultHasher, Hasher};

use lambo::feedback::{
    Carrier, Effect, Handle, How, Intent, EVENT_VERSION, KIND_EXPOSURE, KIND_FEEDBACK, KIND_REFUSED,
};
use lambo::time::Timestamp;
use serde_json::Value;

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

/// How many levels, and how many memories, the report lists.
const LISTED: usize = 20;

/// The work tag of a recall: the values of [`WORK_KEYS`].
pub type Work = [Option<String>; 4];

const WORK_KEYS: [&str; 4] = ["project", "repo", "ticket", "objective"];

/// The values the levels below global are keyed by: project, repo and ticket,
/// up to the first that is absent.
fn chain(work: &Work) -> Vec<String> {
    work[..3].iter().map_while(Clone::clone).collect()
}

/// A session and an agent id.
type Caller = (String, String);

/// A session and a node id.
type Memory = (String, String);

/// What a recall's `exposure` line and its `feedback` line both hold.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    caller: Caller,
    pub intent: Option<Intent>,
    pub work: Option<Work>,
}

/// An estimate of whether a recall helps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prediction {
    /// At the deepest level of the recall's work tag.
    pub p: f64,
    /// At the global level of the recall's intent.
    pub baseline: f64,
}

/// Where a tagged recall stands in the work of its agent id and session.
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// The id that was picked, and the hit it stands under.
#[derive(Clone, Debug)]
struct Pick {
    memory: Memory,
    pos: u64,
    how: How,
    /// It is an id printed beside the hit, not the hit's own.
    beside: bool,
}

/// A feedback that was joined to a recall.
#[derive(Clone, Debug)]
struct Answer {
    recall: Handle,
    intent: Option<Intent>,
    effect: Effect,
    carrier: Carrier,
    pick: Option<Pick>,
}

/// One recall, from its exposure line on.
#[derive(Clone, Debug)]
pub struct Recall {
    id: Handle,
    pub about: About,
    /// Whether it showed a hit.
    pub showed: bool,
    pub thread: Thread,
    pub prediction: Prediction,
    /// Of the feedback that was joined to it.
    pub effect: Option<Effect>,
    /// Its own agent id and session had a feedback for it refused.
    refused: bool,
    /// A second exposure line had its recall id.
    repeated: bool,
}

/// Lines that were skipped, by why.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Skipped {
    /// The bytes of a line read before. The reasons below are for the others.
    pub read_before: u64,
    /// Empty, or only white space.
    pub blank: u64,
    /// Not one JSON object: a torn line and two joined lines too.
    pub unparsed: u64,
    /// A JSON object whose `v` is not 1.
    pub other_version: u64,
    /// Version 1, and a `kind` this replay does not know.
    pub unknown_kind: u64,
    /// Version 1 and a known kind, without the fields read here.
    pub invalid: u64,
}

/// Lines that were read as events and not used, by why.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Unused {
    /// Exposure lines whose recall id an earlier exposure line had.
    pub repeated: u64,
    /// Feedback lines with no exposure line before them.
    pub orphans: u64,
    /// Feedback lines whose recall id two exposure lines had.
    pub for_repeated: u64,
    /// Feedback lines whose agent, session, intent or work is not their
    /// exposure's.
    pub mismatched: u64,
    /// Feedback lines for a recall that already had one.
    pub second: u64,
}

/// How the recalls of one group were answered. The groups without `helped`
/// add up to the recalls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coverage {
    pub recalls: u64,
    pub judged: u64,
    /// Of the judged.
    pub helped: u64,
    pub unsure: u64,
    /// Not answered, and a feedback line that names them could not be used.
    pub unusable: u64,
    /// Neither, and a feedback of their own caller was refused.
    pub refused: u64,
    pub silent: u64,
}

/// Sums of squared error (Brier) and of log loss over scored predictions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scores {
    pub scored: u64,
    pub brier: f64,
    pub log: f64,
    pub base_brier: f64,
    pub base_log: f64,
}

/// A number of things and the sum of their values: the judged feedback of an
/// episode, or the episodes of a level with their means.
#[derive(Clone, Copy, Debug, Default)]
struct Sums {
    n: u32,
    s: f64,
}

/// `Some(true)` when the effect says the recall helped, `Some(false)` when it
/// says it did not, and `None` for `unsure`.
fn judged(effect: Effect) -> Option<bool> {
    match effect {
        Effect::ChangedPlan | Effect::ConfirmedPlan | Effect::AvoidedError => Some(true),
        Effect::Misleading | Effect::None => Some(false),
        Effect::Unsure => None,
    }
}

// The readers below give `None` for a value that is not what they read.

/// A text of the file as the report can print it, with control characters
/// escaped. What the server writes has none.
fn text(value: &Value) -> Option<String> {
    Some(value.as_str()?.escape_debug().to_string())
}

fn handle(value: &Value) -> Option<Handle> {
    Handle::parse(value.as_str()?)
}

/// An enumerated word.
fn word<T>(parse: fn(&str) -> Option<T>) -> impl Fn(&Value) -> Option<T> {
    move |value| parse(value.as_str()?)
}

/// The value under `key`, where absent and `null` are both `Some(None)`.
fn maybe<T>(line: &Value, key: &str, read: impl Fn(&Value) -> Option<T>) -> Option<Option<T>> {
    match line.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(value) => read(value).map(Some),
    }
}

fn caller(line: &Value) -> Option<Caller> {
    Some((text(line.get("session")?)?, text(line.get("agent_id")?)?))
}

fn work(value: &Value) -> Option<Work> {
    value.as_object()?;
    let mut work = Work::default();
    for (slot, key) in work.iter_mut().zip(WORK_KEYS) {
        *slot = maybe(value, key, text)?;
    }
    Some(work)
}

fn about(line: &Value) -> Option<About> {
    Some(About {
        caller: caller(line)?,
        intent: maybe(line, "intent", word(Intent::parse))?,
        // A tag without a value is no tag.
        work: maybe(line, "work", work)?.filter(|work| *work != Work::default()),
    })
}

fn memory(value: &Value) -> Option<Memory> {
    Some((text(value.get("session")?)?, text(value.get("node_id")?)?))
}

/// An entry of `shown`, or the hit that a pick stands under.
fn hit(value: &Value) -> Option<(Memory, u64, How)> {
    let how = value.get("how").and_then(word(How::parse))?;
    Some((memory(value)?, value.get("pos")?.as_u64()?, how))
}

fn pick(value: &Value) -> Option<Pick> {
    let memory = memory(value)?;
    let (own, pos, how) = hit(value.get("hit")?)?;
    Some(Pick {
        beside: memory != own,
        memory,
        pos,
        how,
    })
}

/// The state of one pass over the event lines, and its report.
#[derive(Debug, Default)]
pub struct Replay {
    pub lines: u64,
    pub skipped: Skipped,
    /// The other lines, used or not.
    pub events: u64,
    pub unused: Unused,
    /// Lines with an earlier `ts` than a line before them.
    pub out_of_order: u64,
    /// `feedback_refused` lines, by the place of their reason in [`REASONS`].
    pub refused: [u64; REASONS.len()],
    /// One per used exposure line, in file order.
    pub recalls: Vec<Recall>,
    /// The joined feedback, in file order.
    answers: Vec<Answer>,

    /// The hash of every line read.
    read: HashSet<u64>,
    latest: Option<Timestamp>,
    /// The place of each recall in `recalls`.
    places: HashMap<Handle, usize>,
    /// The recall ids of the feedback lines that were not used.
    unusable: HashSet<Handle>,
    /// The episode of each caller's last tagged recall, and all it had.
    last: HashMap<Caller, Work>,
    begun: HashSet<(Caller, Work)>,
    episodes: HashMap<(Option<Intent>, Work), Sums>,
    levels: HashMap<(Option<Intent>, Vec<String>), Sums>,
}

impl Replay {
    /// The next line of the file, without its line feed.
    pub fn line(&mut self, line: &[u8]) {
        self.lines += 1;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let mut hash = DefaultHasher::new();
        hash.write(line);
        if !self.read.insert(hash.finish()) {
            self.skipped.read_before += 1;
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            self.skipped.blank += 1;
            return;
        }
        let Ok(line @ Value::Object(_)) = serde_json::from_slice(line) else {
            self.skipped.unparsed += 1;
            return;
        };
        let ts = line.get("ts").and_then(Value::as_str);
        if let Some(ts) = ts.and_then(|ts| Timestamp::parse_strict(ts).ok()) {
            self.out_of_order += u64::from(self.latest > Some(ts));
            self.latest = self.latest.max(Some(ts));
        }
        if line.get("v").and_then(Value::as_u64) != Some(u64::from(EVENT_VERSION)) {
            self.skipped.other_version += 1;
            return;
        }
        let read = match line.get("kind").and_then(Value::as_str) {
            Some(KIND_EXPOSURE) => self.exposure(&line),
            Some(KIND_FEEDBACK) => self.feedback(&line),
            Some(KIND_REFUSED) => self.refusal(&line),
            _ => {
                self.skipped.unknown_kind += 1;
                return;
            }
        };
        match read {
            Some(()) => self.events += 1,
            None => self.skipped.invalid += 1,
        }
    }

    fn exposure(&mut self, line: &Value) -> Option<()> {
        let id = handle(line.get("recall_id")?)?;
        let about = about(line)?;
        let shown = line.get("shown")?.as_array()?;
        if shown.iter().any(|entry| hit(entry).is_none()) {
            return None;
        }

        if let Some(first) = self.places.get(&id) {
            self.recalls[*first].repeated = true;
            self.unused.repeated += 1;
            return Some(());
        }
        let thread = match &about.work {
            None => Thread::Untagged,
            Some(work) => {
                let last = self.last.insert(about.caller.clone(), work.clone());
                if self.begun.insert((about.caller.clone(), work.clone())) {
                    Thread::New
                } else if last.as_ref() == Some(work) {
                    Thread::Continued
                } else {
                    Thread::Revisited
                }
            }
        };
        self.places.insert(id, self.recalls.len());
        self.recalls.push(Recall {
            id,
            showed: !shown.is_empty(),
            thread,
            // Taken here and nowhere else: only the lines before this one
            // have been learned from.
            prediction: self.estimate(about.intent, about.work.as_ref()),
            about,
            effect: None,
            refused: false,
            repeated: false,
        });
        Some(())
    }

    fn feedback(&mut self, line: &Value) -> Option<()> {
        let id = handle(line.get("recall_id")?)?;
        let about = about(line)?;
        let effect = line.get("effect").and_then(word(Effect::parse))?;
        let answer = Answer {
            recall: id,
            intent: about.intent,
            effect,
            carrier: line.get("carried_by").and_then(word(Carrier::parse))?,
            pick: maybe(line, "pick", pick)?,
        };

        let place = self.places.get(&id);
        let why = match place.map(|place| &mut self.recalls[*place]) {
            None => &mut self.unused.orphans,
            Some(recall) if recall.repeated => &mut self.unused.for_repeated,
            Some(recall) if recall.about != about => &mut self.unused.mismatched,
            Some(recall) if recall.effect.is_some() => &mut self.unused.second,
            Some(recall) => {
                recall.effect = Some(effect);
                self.answers.push(answer);
                if let (Some(work), Some(helped)) = (&about.work, judged(effect)) {
                    self.learn(about.intent, work, helped);
                }
                return Some(());
            }
        };
        *why += 1;
        self.unusable.insert(id);
        Some(())
    }

    fn refusal(&mut self, line: &Value) -> Option<()> {
        let reason = line.get("reason")?.as_str()?;
        let reason = REASONS.iter().position(|known| *known == reason)?;
        // The handle is there only when it could be read.
        let id = maybe(line, "recall_id", handle)?;
        self.refused[reason] += 1;
        if let Some(place) = id.and_then(|id| self.places.get(&id)) {
            let recall = &mut self.recalls[*place];
            // Another caller's refusal says nothing about this recall.
            recall.refused |= caller(line).as_ref() == Some(&recall.about.caller);
        }
        Some(())
    }

    /// Add one judged feedback to its episode, and the change of the
    /// episode's mean to every level above it.
    fn learn(&mut self, intent: Option<Intent>, work: &Work, helped: bool) {
        let mean = |sums: Sums| sums.s / f64::from(sums.n.max(1));
        let episode = self.episodes.entry((intent, work.clone())).or_default();
        let before = *episode;
        episode.n += 1;
        episode.s += f64::from(u8::from(helped));
        let change = mean(*episode) - mean(before);
        let chain = chain(work);
        for depth in 0..=chain.len() {
            let key = (intent, chain[..depth].to_vec());
            let level = self.levels.entry(key).or_default();
            level.n += u32::from(before.n == 0);
            level.s += change;
        }
    }

    /// The estimate for a recall of this intent and work from what was
    /// learned so far.
    pub fn estimate(&self, intent: Option<Intent>, work: Option<&Work>) -> Prediction {
        self.estimate_at(intent, &work.map(chain).unwrap_or_default())
    }

    fn estimate_at(&self, intent: Option<Intent>, chain: &[String]) -> Prediction {
        let at = |depth: usize| {
            let level = self.levels.get(&(intent, chain[..depth].to_vec()));
            level.copied().unwrap_or_default()
        };
        let baseline = (1.0 + at(0).s) / (2.0 + f64::from(at(0).n));
        let p = (1..=chain.len()).fold(baseline, |parent, depth| {
            let level = at(depth);
            (PARENT_WEIGHT * parent + level.s) / (PARENT_WEIGHT + f64::from(level.n))
        });
        Prediction { p, baseline }
    }

    /// How the recalls that `keep` takes were answered.
    pub fn coverage(&self, keep: impl Fn(&Recall) -> bool) -> Coverage {
        let mut all = Coverage::default();
        for recall in self.recalls.iter().filter(|recall| keep(recall)) {
            all.recalls += 1;
            let group = match recall.effect.map(judged) {
                Some(Some(helped)) => {
                    all.helped += u64::from(helped);
                    &mut all.judged
                }
                Some(None) => &mut all.unsure,
                None if self.unusable.contains(&recall.id) => &mut all.unusable,
                None if recall.refused => &mut all.refused,
                None => &mut all.silent,
            };
            *group += 1;
        }
        all
    }

    /// How the predictions did for the recalls that `keep` takes and that have
    /// a judged feedback.
    pub fn scores(&self, keep: impl Fn(&Recall) -> bool) -> Scores {
        let mut all = Scores::default();
        for recall in self.recalls.iter().filter(|recall| keep(recall)) {
            let Some(helped) = recall.effect.and_then(judged) else {
                continue;
            };
            // The error is what was missing to the certain and right answer.
            let error = |p: f64| if helped { 1.0 - p } else { p };
            let off = error(recall.prediction.p);
            let base_off = error(recall.prediction.baseline);
            all.scored += 1;
            all.brier += off.powi(2);
            all.log -= (1.0 - off).ln();
            all.base_brier += base_off.powi(2);
            all.base_log -= (1.0 - base_off).ln();
        }
        all
    }
}

/// A count and what it is out of, which is never 0 here.
fn of(part: u64, whole: u64) -> String {
    let percent = 100.0 * part as f64 / whole as f64;
    format!("{part} of {whole} ({percent:.1}%)")
}

/// One text per part that is not 0, with what it is out of.
fn counts<L: Display>(whole: u64, parts: impl IntoIterator<Item = (L, u64)>) -> Vec<String> {
    let parts = parts.into_iter().filter(|(_, part)| *part > 0);
    parts
        .map(|(label, part)| format!("{label}: {}", of(part, whole)))
        .collect()
}

/// One row: how many feedbacks, and how many of each effect.
fn effects<'a>(label: String, answers: impl Iterator<Item = &'a Answer>) -> Option<String> {
    let given: Vec<Effect> = answers.map(|answer| answer.effect).collect();
    let count = |effect: &Effect| given.iter().filter(|other| *other == effect).count();
    let cells: Vec<String> = Effect::ALL
        .iter()
        .filter(|effect| count(effect) > 0)
        .map(|effect| format!("{} {}", effect.as_str(), count(effect)))
        .collect();
    (!given.is_empty()).then(|| format!("{label}: {} ({})", given.len(), cells.join(", ")))
}

fn coverage(label: &str, c: Coverage) -> Vec<String> {
    if c.recalls == 0 {
        return Vec::new();
    }
    let groups = counts(
        c.recalls,
        [
            ("judged", c.judged),
            ("unsure", c.unsure),
            ("only a feedback that could not be used", c.unusable),
            ("only a refused feedback", c.refused),
            ("no readable feedback line", c.silent),
        ],
    );
    let answered = of(c.judged + c.unsure, c.recalls);
    let mut rows = vec![
        format!("{label}: answered {answered}"),
        format!("    {}", groups.join("; ")),
    ];
    if c.judged > 0 {
        let helped = of(c.helped, c.judged);
        rows.push(format!("    helped {helped} of the judged"));
    }
    rows
}

fn scores(label: &str, s: Scores) -> Option<String> {
    let mean = |sum: f64| sum / s.scored as f64;
    (s.scored > 0).then(|| {
        format!(
            "{label}, {} scored: Brier score {:.4} (baseline {:.4}); log loss {:.4} (baseline {:.4})",
            s.scored,
            mean(s.brier),
            mean(s.base_brier),
            mean(s.log),
            mean(s.base_log)
        )
    })
}

/// The first rows of a list, and how many more there are.
fn cut(mut rows: Vec<String>) -> Vec<String> {
    let more = rows.len().saturating_sub(LISTED);
    rows.truncate(LISTED);
    if more > 0 {
        rows.push(format!("and {more} more, not listed"));
    }
    rows
}

/// Every intent in the order of the wire documentation, then none.
fn intents() -> impl Iterator<Item = Option<Intent>> {
    Intent::ALL.iter().copied().map(Some).chain([None])
}

fn intent_label(intent: Option<Intent>) -> &'static str {
    intent.map_or("no intent", Intent::as_str)
}

/// A title, and under it what the rows mean and the rows.
fn section(f: &mut fmt::Formatter<'_>, title: &str, note: &str, rows: &[String]) -> fmt::Result {
    writeln!(f, "\n{title}")?;
    if rows.is_empty() {
        return writeln!(f, "  not listed: nothing counted");
    }
    f.write_str(note)?;
    rows.iter().try_for_each(|row| writeln!(f, "  {row}"))
}

impl Display for Replay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (skipped, unused, answers) = (self.skipped, self.unused, &self.answers);
        let (recalls, joined) = (self.recalls.len() as u64, answers.len() as u64);

        f.write_str(
            "Recall feedback replay (experimental, #380)\n\n\
             Read from the event files alone, in the order given. It writes nothing\n\
             and changes no ranking. It repeats ids and work tag values from the files,\n\
             so keep it as private as the files. What counted nothing is not listed.\n",
        )?;

        let mut rows = vec![format!("read: {}", self.lines)];
        let before = ("read before, the same line again", skipped.read_before);
        rows.extend(counts(self.lines, [before]));
        rows.extend(counts(
            self.lines - skipped.read_before,
            [
                ("read as events", self.events),
                ("skipped, blank", skipped.blank),
                ("skipped, does not parse", skipped.unparsed),
                ("skipped, another version than 1", skipped.other_version),
                ("skipped, an unknown kind", skipped.unknown_kind),
                ("skipped, lacks a field of its kind", skipped.invalid),
                ("out of order by their ts", self.out_of_order),
            ],
        ));
        if self.out_of_order > 0 {
            rows.push(
                "    So predictions may have seen later feedback: give the files oldest first\n      \
                 (two servers that write at the same time, or a clock set back, do this too)."
                    .to_string(),
            );
        }
        section(
            f,
            "Lines",
            "  A line read before is not counted again below. A torn or a joined line does\n  \
             not parse. Lines the server dropped are not in the files: a running server\n  \
             counts them in lambo_stats, as feedback_dropped_lines.\n",
            &rows,
        )?;

        let lines = recalls + unused.repeated;
        let rows = counts(
            lines,
            [
                ("counted as a recall", recalls),
                ("not used, its recall id came before", unused.repeated),
            ],
        );
        section(f, &format!("Recalls (exposure lines: {lines})"), "", &rows)?;

        let lines =
            joined + unused.orphans + unused.for_repeated + unused.mismatched + unused.second;
        let mut rows = counts(
            lines,
            [
                ("joined to a recall", joined),
                ("not used, no exposure line before it", unused.orphans),
                ("not used, two exposures of its id", unused.for_repeated),
                ("not used, differs from its exposure", unused.mismatched),
                ("not used, its recall had one already", unused.second),
            ],
        );
        let carried = |carrier: &Carrier| {
            let by = answers.iter().filter(|answer| answer.carrier == *carrier);
            let label = format!("joined, carried by {}", carrier.as_str());
            (label, by.count() as u64)
        };
        rows.extend(counts(joined, Carrier::ALL.iter().map(carried)));
        section(
            f,
            &format!("Accepted feedback (feedback lines: {lines})"),
            "  One that differs has another agent, session, intent or work. Whether an\n  \
             episode wrote anything is not in these files: only a feedback line names\n  \
             the tool that carried it.\n",
            &rows,
        )?;

        let lines = self.refused.iter().sum();
        section(
            f,
            &format!("Refused feedback (feedback_refused lines: {lines})"),
            "  A refused feedback is unknown. It is never counted as a 0.\n",
            &counts(lines, REASONS.into_iter().zip(self.refused)),
        )?;

        let mut rows = coverage("all", self.coverage(|_| true));
        for intent in intents() {
            let those = self.coverage(|recall| recall.about.intent == intent);
            rows.extend(coverage(intent_label(intent), those));
        }
        for (label, tagged) in [("with a work tag", true), ("without a work tag", false)] {
            let those = self.coverage(|recall| recall.about.work.is_some() == tagged);
            rows.extend(coverage(label, those));
        }
        for (label, showed) in [("showed a hit", true), ("showed no hit", false)] {
            let those = self.coverage(|recall| recall.showed == showed);
            rows.extend(coverage(label, those));
        }
        section(
            f,
            "Coverage of the recalls",
            "  Judged is changed_plan, confirmed_plan and avoided_error (helped) and\n  \
             misleading and none (did not). Everything else is unknown, and never a 0.\n",
            &rows,
        )?;

        let mut rows = Vec::new();
        for intent in intents() {
            let those = answers.iter().filter(|answer| answer.intent == intent);
            rows.extend(effects(intent_label(intent).to_string(), those));
        }
        let picks: Vec<&Pick> = answers.iter().filter_map(|a| a.pick.as_ref()).collect();
        let picked = |label: String, keep: &dyn Fn(&Pick) -> bool| {
            let those = answers.iter().filter(|a| a.pick.as_ref().is_some_and(keep));
            effects(label, those)
        };
        let positions: BTreeSet<u64> = picks.iter().map(|pick| pick.pos).collect();
        for pos in positions {
            let label = format!("pick under the hit at position {pos}");
            rows.extend(picked(label, &|pick| pick.pos == pos));
        }
        for how in How::ALL {
            let label = format!("pick under a hit shown as {}", how.as_str());
            rows.extend(picked(label, &|pick| pick.how == *how));
        }
        let none = answers.iter().filter(|answer| answer.pick.is_none());
        rows.extend(effects("no pick".to_string(), none));
        let beside = picks.iter().filter(|pick| pick.beside).count() as u64;
        let beside = ("picks of an id beside the hit (also)", beside);
        rows.extend(counts(picks.len() as u64, [beside]));
        section(
            f,
            &format!("Effects (joined feedbacks: {joined})"),
            "  With two or more warned ids an agent may pick the wrong one, so read the\n  \
             warned row apart.\n",
            &rows,
        )?;

        let all = self.scores(|_| true);
        let mut rows = counts(recalls, [("scored against a judged feedback", all.scored)]);
        rows.extend(scores("all", all));
        for (label, thread) in [
            ("same episode continued", Thread::Continued),
            ("episode revisited after another", Thread::Revisited),
            ("new episode", Thread::New),
            ("no work tag, so not learned from", Thread::Untagged),
        ] {
            rows.extend(scores(label, self.scores(|recall| recall.thread == thread)));
        }
        section(
            f,
            "Predictions",
            "  One per recall, taken at its exposure line from the lines before it.\n  \
             The baseline is the global level of the recall's intent alone.\n",
            &rows,
        )?;

        let mut levels: Vec<_> = self.levels.iter().collect();
        levels.sort_by_cached_key(|((intent, chain), level)| {
            let place = intents().position(|other| other == *intent);
            (Reverse(level.n), place, chain.clone())
        });
        let rows = levels.into_iter().map(|((intent, chain), level)| {
            let mut name = intent_label(*intent).to_string() + " |";
            for (key, value) in WORK_KEYS.iter().zip(chain) {
                name += &format!(" {key}={value}");
            }
            if chain.is_empty() {
                name += " global";
            }
            let p = self.estimate_at(*intent, chain).p;
            format!("{name}: n {}, S {:.3}, p {p:.4}", level.n, level.s)
        });
        section(
            f,
            "Estimate at the end of the files",
            "  n is the episodes with judged feedback at the level, each counted once per\n  \
             intent, and S the sum of their means. p(global) = (1 + S) / (2 + n), and\n  \
             below it p = (4 * p(parent) + S) / (4 + n). A level without data has its\n  \
             parent's p, and with no data at all p is 0.5. An episode counts at each of\n  \
             its levels, so one answer moves its ticket's p far: a first one that\n  \
             helped, from 0.5 to 0.83. The levels with the most episodes come first.\n",
            &cut(rows.collect()),
        )?;

        let mut memories: BTreeMap<&Memory, Vec<&Answer>> = BTreeMap::new();
        for answer in answers {
            if let Some(pick) = &answer.pick {
                memories.entry(&pick.memory).or_default().push(answer);
            }
        }
        let mut memories: Vec<_> = memories.into_iter().collect();
        memories.sort_by_key(|(_, those)| Reverse(those.len()));
        let title = format!("Picks per memory (memories picked: {})", memories.len());
        let rows = memories.into_iter().filter_map(|((session, node), those)| {
            effects(format!("{node} in {session}"), those.into_iter())
        });
        section(
            f,
            &title,
            "  Counts only, and no estimate: one pick per recall says nothing about the\n  \
             hits that were not picked. The most picked come first.\n",
            &cut(rows.collect()),
        )?;

        let misleading = answers.iter().filter(|a| a.effect == Effect::Misleading);
        let rows = misleading.filter_map(|answer| {
            let (session, node) = &answer.pick.as_ref()?.memory;
            Some(format!("recall {}: {node} in {session}", answer.recall))
        });
        let rows: Vec<String> = rows.collect();
        section(f, "Reported as misleading, for someone to check", "", &rows)?;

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
