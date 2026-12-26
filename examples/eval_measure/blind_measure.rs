//! #190: the measurement of #174's rule on the blind slice
//! (`fixtures/eval/blind/`), one side at a time.
//!
//! **The rule.** A question's score is its highest cosine to a concept of
//! its own side. The bar is the split-conformal quantile of the scores of
//! the calibration side's `no_answer` questions at α = 0.10: the k-th
//! smallest of n, k = ⌈(n + 1)(1 − α)⌉. A question at or below the bar is
//! "nothing stored". A no-answer question above the bar is a **false
//! answer**; an answerable one at or below it is a **lost answer**. The two
//! are always reported together, because a bar that refuses everything has
//! no false answer at all.
//!
//! **One side per run.** [`run`] embeds the concepts and the questions of
//! one side and nothing of the other ([`side_view`] is the only place that
//! picks texts). The evaluation side takes its bars from the report of a
//! calibration run, so that run fixes them before the evaluation side is
//! read, and the calibration side is not embedded a second time.
//!
//! **Four counts** (PROTOCOL.md sections 9 and 11): the agreed questions;
//! the disputed ones counted as `no_answer`; the disputed ones counted as
//! `answerable`; the agreed ones without the 20 that do not stand alone.
//! Each is judged with the one bar of the agreed questions, which decides,
//! and beside it with the bar of its own calibration questions.
//!
//! **Intervals.** 95%, as the hull of two: a percentile interval from
//! resampling whole groups with a fixed seed, since questions about one
//! subject are not independent, and the exact (Clopper-Pearson) interval
//! that counts every question as independent, since resampling shows no
//! spread at all when no error, or nothing but errors, was seen. With fewer
//! than two groups nothing is known about the spread between subjects, and
//! the interval is 0 to 1.
//!
//! Included by path beside `blind.rs`. No report or message quotes a
//! question or a concept: only ids and numbers.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use lambo::embed::canary::cosine64;
use lambo::Embedder;
use serde_json::{json, Value};

use super::blind::{BlindSet, Concept, Kind, LabelFile, Query, Side};

/// α as a fraction, so that the rank is whole-number arithmetic.
pub const ALPHA: (usize, usize) = (1, 10);
pub const FRAMINGS: [&str; 2] = ["raw", "self"];
/// What a one-concept `lambo_derive` stores, so its numbers decide.
pub const DECIDING_FRAMING: &str = "self";
/// "The bar works" needs both error rates shown to be at most these, and
/// "the bar does not work" one of them shown to be above
/// (`evidence/issue-190-blind/PLAN.md`).
pub const MAX_FALSE_ANSWERS: f64 = 0.20;
pub const MAX_LOST_ANSWERS: f64 = 0.20;
pub const RESAMPLES: usize = 10_000;
pub const SEED: u64 = 1_901_742_026;

pub const WORKS: &str = "works";
pub const DOES_NOT_WORK: &str = "does not work";
pub const CANNOT_SAY: &str = "cannot say";

/// The questions that cannot be understood without the issue they came from
/// (PROTOCOL.md section 11). The slice is frozen and holds no such field, so
/// the list is here; `tests/eval_blind_measure.rs` holds it to the protocol.
pub const NOT_STANDALONE: [&str; 20] = [
    "bq-0027", "bq-0029", "bq-0040", "bq-0048", "bq-0075", "bq-0088", "bq-0152", "bq-0153",
    "bq-0214", "bq-0222", "bq-0230", "bq-0255", "bq-0347", "bq-0356", "bq-0406", "bq-0418",
    "bq-0464", "bq-0485", "bq-0521", "bq-0530",
];

pub const STANDING_RULES_WEAKNESS: &str = "The sessions of the question writers and of the \
    labellers held standing agent rules that state facts about the project, so the slice may \
    lean towards what those rules cover (PROTOCOL.md section 11).";
pub const NOT_STANDALONE_WEAKNESS: &str = "20 of the 602 questions do not stand alone, so a \
    no_answer label for one of them may mean that nobody could tell what was asked \
    (PROTOCOL.md section 11); one count leaves them out.";

pub const STORE_SIZE_WEAKNESS: &str = "A question is scored against the concepts of its own \
    side only, and the two sides do not hold the same number of concepts. The best cosine of \
    a question rises with the number of concepts, so a bar from one side meets somewhat \
    different scores on the other.";

/// What a one-concept derive embeds: `context_text(content, Some(origin))`
/// in src/graph/hybrid.rs with the derive prompt as origin, which for a
/// single concept is the content itself.
pub fn frame(text: &str, framing: &str) -> String {
    match framing {
        "raw" => text.to_string(),
        _ => format!("{text} — {text}"),
    }
}

fn r4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

// ---------------------------------------------------------------------------
// The bar
// ---------------------------------------------------------------------------

/// Which of `n` calibration scores, counted from the smallest, is the bar:
/// ⌈(n + 1)(1 − α)⌉. `None` when that is more than `n`, which for α = 0.10
/// is any n under 9: too few scores to promise anything, so no finite bar.
pub fn conformal_rank(n: usize) -> Option<usize> {
    let (num, den) = ALPHA;
    let k = ((n + 1) * (den - num)).div_ceil(den);
    (k <= n).then_some(k)
}

/// A bar and what it was computed from. Without a `value` it refuses every
/// question.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// How many calibration `no_answer` scores it was computed from.
    pub n: usize,
    /// The order statistic taken, counted from the smallest score.
    pub rank: Option<usize>,
    pub value: Option<f64>,
}

impl Bar {
    pub fn of(scores: &[f64]) -> Bar {
        let mut sorted = scores.to_vec();
        sorted.sort_by(f64::total_cmp);
        let rank = conformal_rank(sorted.len());
        Bar {
            n: sorted.len(),
            rank,
            value: rank.map(|k| sorted[k - 1]),
        }
    }

    /// As a report holds it. `value_bits` is the value's 64 bits in hex: a
    /// later run must compare with the very same number, and a decimal read
    /// back from JSON may be the neighbouring one.
    pub fn json(&self) -> Value {
        json!({
            "n": self.n,
            "rank": self.rank,
            "value": self.value,
            "value_bits": self.value.map(|v| format!("{:016x}", v.to_bits())),
        })
    }

    pub fn from_json(v: &Value) -> Result<Bar, String> {
        let n = v["n"].as_u64().ok_or("no n")? as usize;
        let rank = v["rank"].as_u64().map(|k| k as usize);
        let value = match (&v["value_bits"], &v["value"]) {
            (Value::Null, Value::Null) => None,
            (Value::String(bits), Value::Number(decimal)) => {
                let value = u64::from_str_radix(bits, 16)
                    .map(f64::from_bits)
                    .map_err(|e| format!("value_bits: {e}"))?;
                let decimal = decimal.as_f64().unwrap_or(f64::NAN);
                if (value - decimal).abs() > 1e-9 || !value.is_finite() {
                    return Err(format!("value {decimal} and value_bits {bits} disagree"));
                }
                Some(value)
            }
            _ => return Err("value and value_bits must both be there, or both null".into()),
        };
        if rank != conformal_rank(n) || rank.is_some() != value.is_some() {
            return Err(format!("rank {rank:?} is not the rank for n = {n}"));
        }
        Ok(Bar { n, rank, value })
    }

    /// "Nothing stored answers this": the score is at or below the bar.
    pub fn refuses(&self, score: f64) -> bool {
        self.value.is_none_or(|bar| score <= bar)
    }
}

// ---------------------------------------------------------------------------
// The four counts
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    NoAnswer,
    Answerable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Questions both labellers put in one class. The main count.
    Agreed,
    DisputesAsNoAnswer,
    DisputesAsAnswerable,
    /// The agreed questions without [`NOT_STANDALONE`].
    AgreedStandingAlone,
}

pub const VARIANTS: [Variant; 4] = [
    Variant::Agreed,
    Variant::DisputesAsNoAnswer,
    Variant::DisputesAsAnswerable,
    Variant::AgreedStandingAlone,
];

impl Variant {
    pub fn name(self) -> &'static str {
        match self {
            Variant::Agreed => "agreed",
            Variant::DisputesAsNoAnswer => "disputes_as_no_answer",
            Variant::DisputesAsAnswerable => "disputes_as_answerable",
            Variant::AgreedStandingAlone => "agreed_standing_alone",
        }
    }

    /// The class a question of `kind` has in this count, if it is counted.
    /// `partial` and `cross_side` questions are in no class in any count.
    pub fn class(self, kind: Kind, stands_alone: bool) -> Option<Class> {
        let disputed = match self {
            Variant::DisputesAsNoAnswer => Some(Class::NoAnswer),
            Variant::DisputesAsAnswerable => Some(Class::Answerable),
            Variant::Agreed | Variant::AgreedStandingAlone => None,
        };
        if self == Variant::AgreedStandingAlone && !stands_alone {
            return None;
        }
        match kind {
            Kind::NoAnswer => Some(Class::NoAnswer),
            Kind::Answerable => Some(Class::Answerable),
            Kind::Disputed => disputed,
            Kind::Partial | Kind::CrossSide => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Intervals
// ---------------------------------------------------------------------------

/// SplitMix64: small, fixed, and the same on every machine and toolchain.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        ((u128::from(self.next()) * n as u128) >> 64) as usize
    }
}

/// The 95% percentile interval of `sum of numerators / sum of denominators`
/// over [`RESAMPLES`] resamples of the groups, drawn with replacement by
/// [`SEED`]. `groups` holds one `(numerator, denominator)` per group, each
/// with a positive denominator. `None` with fewer than two groups: one group
/// resampled is always itself, and a zero-width interval from that would
/// claim a certainty nobody has.
pub fn group_interval(groups: &[(f64, f64)]) -> Option<(f64, f64)> {
    if groups.len() < 2 {
        return None;
    }
    let mut rng = SplitMix64(SEED);
    let mut stats = Vec::with_capacity(RESAMPLES);
    for _ in 0..RESAMPLES {
        let (mut num, mut den) = (0.0, 0.0);
        for _ in 0..groups.len() {
            let (n, d) = groups[rng.below(groups.len())];
            num += n;
            den += d;
        }
        stats.push(num / den);
    }
    stats.sort_by(f64::total_cmp);
    let at = |q: f64| stats[((q * RESAMPLES as f64).ceil() as usize).clamp(1, RESAMPLES) - 1];
    Some((at(0.025), at(0.975)))
}

fn ln_choose(n: usize, k: usize) -> f64 {
    (1..=k)
        .map(|i| ((n - k + i) as f64).ln() - (i as f64).ln())
        .sum()
}

/// P(X ≤ x) for X binomial(n, p).
fn binomial_cdf(x: usize, n: usize, p: f64) -> f64 {
    if x >= n || p <= 0.0 {
        return 1.0;
    }
    if p >= 1.0 {
        return 0.0;
    }
    let sum: f64 = (0..=x)
        .map(|k| (ln_choose(n, k) + k as f64 * p.ln() + (n - k) as f64 * (1.0 - p).ln()).exp())
        .sum();
    sum.min(1.0)
}

/// The exact (Clopper-Pearson) 95% interval for `x` of `n`, every one of the
/// `n` counted as independent.
pub fn exact_interval(x: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    // `rises` says whether `f` grows with p; the root of f(p) = 0.025.
    let solve = |f: &dyn Fn(f64) -> f64, rises: bool| {
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..100 {
            let mid = (lo + hi) / 2.0;
            if (f(mid) < 0.025) == rises {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    };
    let lower = if x == 0 {
        0.0
    } else {
        solve(&|p| 1.0 - binomial_cdf(x - 1, n, p), true)
    };
    let upper = if x == n {
        1.0
    } else {
        solve(&|p| binomial_cdf(x, n, p), false)
    };
    (lower, upper)
}

/// A count of `count` in `of` questions from `groups` groups, with its
/// intervals. `interval` is the one to read.
#[derive(Debug, Clone, PartialEq)]
pub struct Rate {
    pub count: usize,
    pub of: usize,
    pub groups: usize,
    pub from_groups: Option<(f64, f64)>,
    pub if_independent: (f64, f64),
    pub interval: (f64, f64),
}

impl Rate {
    /// From one `(group, counted)` per question.
    pub fn of(items: &[(&str, bool)]) -> Rate {
        let mut by_group: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
        for (group, counted) in items {
            let g = by_group.entry(group).or_default();
            g.0 += f64::from(u8::from(*counted));
            g.1 += 1.0;
        }
        let groups: Vec<(f64, f64)> = by_group.into_values().collect();
        let count = items.iter().filter(|(_, counted)| *counted).count();
        let from_groups = group_interval(&groups);
        let if_independent = exact_interval(count, items.len());
        let interval = match from_groups {
            Some((lo, hi)) => (lo.min(if_independent.0), hi.max(if_independent.1)),
            None => (0.0, 1.0),
        };
        Rate {
            count,
            of: items.len(),
            groups: groups.len(),
            from_groups,
            if_independent,
            interval,
        }
    }

    pub fn json(&self) -> Value {
        let pair = |(lo, hi): (f64, f64)| json!([r4(lo), r4(hi)]);
        json!({
            "count": self.count,
            "of": self.of,
            "rate": (self.of > 0).then(|| r4(self.count as f64 / self.of as f64)),
            "groups": self.groups,
            "interval_95": pair(self.interval),
            "interval_from_resampling_groups": self.from_groups.map(pair),
            "interval_if_questions_were_independent": pair(self.if_independent),
        })
    }
}

// ---------------------------------------------------------------------------
// The outcome words
// ---------------------------------------------------------------------------

/// What one count says, from the two 95% intervals. "Works" needs both
/// rates shown to be at most their limit; "does not work" needs one shown to
/// be above it; anything between is "cannot say".
pub fn verdict(false_answers: (f64, f64), lost_answers: (f64, f64)) -> &'static str {
    if false_answers.0 > MAX_FALSE_ANSWERS || lost_answers.0 > MAX_LOST_ANSWERS {
        DOES_NOT_WORK
    } else if false_answers.1 <= MAX_FALSE_ANSWERS && lost_answers.1 <= MAX_LOST_ANSWERS {
        WORKS
    } else {
        CANNOT_SAY
    }
}

/// The four counts lead to one conclusion or to none.
pub fn conclusion(verdicts: &[&'static str]) -> &'static str {
    match verdicts.first() {
        Some(first) if verdicts.iter().all(|v| v == first) => first,
        _ => CANNOT_SAY,
    }
}

// ---------------------------------------------------------------------------
// One side
// ---------------------------------------------------------------------------

/// The texts of one side that a measurement embeds: its concepts, and its
/// questions that some count puts in a class. Nothing of the other side.
pub struct SideView<'s> {
    pub side: Side,
    pub concepts: Vec<&'s Concept>,
    pub questions: Vec<&'s Query>,
}

pub fn side_view(set: &BlindSet, side: Side) -> SideView<'_> {
    SideView {
        side,
        concepts: set.corpus.iter().filter(|c| c.side == side).collect(),
        questions: set
            .questions(side)
            .filter(|q| VARIANTS.iter().any(|v| v.class(q.kind, true).is_some()))
            .collect(),
    }
}

/// One question's result in one framing.
#[derive(Debug, Clone)]
pub struct Scored {
    pub id: String,
    pub group: String,
    pub kind: Kind,
    pub stands_alone: bool,
    /// The highest cosine to a concept of the question's side.
    pub best: f64,
    /// The side's concepts, best first; ties by id.
    pub ranking: Vec<(f64, String)>,
    /// Concepts both labellers graded 2, and those either did.
    pub both: BTreeSet<String>,
    pub either: BTreeSet<String>,
}

impl Scored {
    /// The place, from 1, of the best-ranked concept of `relevant`.
    fn first(&self, relevant: &BTreeSet<String>) -> Option<usize> {
        self.ranking
            .iter()
            .position(|(_, id)| relevant.contains(id))
            .map(|p| p + 1)
    }
}

fn summary(mut v: Vec<f64>) -> Value {
    if v.is_empty() {
        return json!({ "n": 0 });
    }
    v.sort_by(f64::total_cmp);
    let q = |q: f64| r4(v[((q * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1]);
    json!({
        "n": v.len(), "min": r4(v[0]), "p10": q(0.10), "p50": q(0.50), "p90": q(0.90),
        "max": r4(v[v.len() - 1]),
    })
}

/// The scores of the `no_answer` questions of one count.
fn no_answer_scores(scored: &[Scored], variant: Variant) -> Vec<f64> {
    scored
        .iter()
        .filter(|s| variant.class(s.kind, s.stands_alone) == Some(Class::NoAnswer))
        .map(|s| s.best)
        .collect()
}

/// False and lost answers of one count under one bar.
pub fn errors(scored: &[Scored], variant: Variant, bar: &Bar) -> (Rate, Rate) {
    let of = |class: Class, wrong: &dyn Fn(f64) -> bool| {
        let items: Vec<(&str, bool)> = scored
            .iter()
            .filter(|s| variant.class(s.kind, s.stands_alone) == Some(class))
            .map(|s| (s.group.as_str(), wrong(s.best)))
            .collect();
        Rate::of(&items)
    };
    (
        of(Class::NoAnswer, &|score| !bar.refuses(score)),
        of(Class::Answerable, &|score| bar.refuses(score)),
    )
}

/// hit@1, hit@5 and MRR over the answerable questions of one count that
/// have a relevant concept under `relevant`.
fn retrieval(
    scored: &[Scored],
    variant: Variant,
    relevant: &dyn Fn(&Scored) -> &BTreeSet<String>,
) -> Result<Value, String> {
    let answerable: Vec<&Scored> = scored
        .iter()
        .filter(|s| variant.class(s.kind, s.stands_alone) == Some(Class::Answerable))
        .collect();
    let mut places = Vec::new();
    for s in answerable.iter().filter(|s| !relevant(s).is_empty()) {
        let place = s
            .first(relevant(s))
            .ok_or_else(|| format!("{}: none of its relevant concepts is on its own side", s.id))?;
        places.push((s.group.as_str(), place));
    }
    let hit = |k: usize| {
        let items: Vec<(&str, bool)> = places.iter().map(|(g, p)| (*g, *p <= k)).collect();
        Rate::of(&items).json()
    };
    let mut by_group: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for (group, place) in &places {
        let g = by_group.entry(group).or_default();
        g.0 += 1.0 / *place as f64;
        g.1 += 1.0;
    }
    let groups: Vec<(f64, f64)> = by_group.into_values().collect();
    let total: f64 = groups.iter().map(|g| g.0).sum();
    Ok(json!({
        "questions": places.len(),
        "without_a_relevant_concept": answerable.len() - places.len(),
        "hit@1": hit(1),
        "hit@5": hit(5),
        "mrr": {
            "value": (!places.is_empty()).then(|| r4(total / places.len() as f64)),
            "groups": groups.len(),
            "interval_from_resampling_groups":
                group_interval(&groups).map(|(lo, hi)| json!([r4(lo), r4(hi)])),
        },
    }))
}

/// Everything reported for one side in one framing. `bars` are the
/// calibration side's, by the name of the count.
fn framing_report(
    scored: &[Scored],
    bars: &BTreeMap<&'static str, Bar>,
    judged: bool,
) -> Result<Value, String> {
    let fixed = &bars[Variant::Agreed.name()];
    let mut variants = BTreeMap::new();
    let mut verdicts = Vec::new();
    for v in VARIANTS {
        let (false_answers, lost_answers) = errors(scored, v, fixed);
        let word = verdict(false_answers.interval, lost_answers.interval);
        verdicts.push(word);
        let (own_false, own_lost) = errors(scored, v, &bars[v.name()]);
        variants.insert(
            v.name(),
            json!({
                "bar_of_the_agreed_questions": {
                    "false_answers": false_answers.json(),
                    "lost_answers": lost_answers.json(),
                    "says": judged.then_some(word),
                },
                "bar_of_its_own_questions": {
                    "false_answers": own_false.json(),
                    "lost_answers": own_lost.json(),
                },
            }),
        );
    }
    let class_scores = |kind: Kind| {
        summary(
            scored
                .iter()
                .filter(|s| s.kind == kind)
                .map(|s| s.best)
                .collect(),
        )
    };
    let mut found = BTreeMap::new();
    for v in [Variant::Agreed, Variant::AgreedStandingAlone] {
        found.insert(
            v.name(),
            json!({
                "concepts_both_graded_2": retrieval(scored, v, &|s| &s.both)?,
                "concepts_either_graded_2": retrieval(scored, v, &|s| &s.either)?,
            }),
        );
    }
    Ok(json!({
        "bars": bars.iter().map(|(name, bar)| (*name, bar.json())).collect::<BTreeMap<_, _>>(),
        "best_cosine": {
            "no_answer": class_scores(Kind::NoAnswer),
            "answerable": class_scores(Kind::Answerable),
            "disputed": class_scores(Kind::Disputed),
        },
        "counts": variants,
        "conclusion": judged.then(|| conclusion(&verdicts)),
        "retrieval": found,
    }))
}

/// What the report says about the labels beside its numbers (PROTOCOL.md
/// section 10), from the manifest.
pub fn label_note(set: &BlindSet) -> String {
    let m = &set.manifest;
    let family = |f: &Option<String>| f.clone().unwrap_or_else(|| "unknown".into());
    let (a, b) = (family(&m.labellers.a.family), family(&m.labellers.b.family));
    let families = if a == b {
        format!("one family ({a})")
    } else {
        format!("two families ({a}, {b})")
    };
    format!("labelled by two models of {families}; {}", m.audit)
}

/// The bars a run on the evaluation side takes from the report of a
/// calibration run, after checking that the report is of the calibration
/// side, of this slice, of this embedder and of this rule.
fn bars_from(
    calibration: &Value,
    head: &Value,
) -> Result<BTreeMap<&'static str, BTreeMap<&'static str, Bar>>, String> {
    if calibration["side"] != json!("calibration") {
        return Err("the bars file is not the report of a calibration run".into());
    }
    for field in ["slice_manifest_sha256", "rule", "embedder"] {
        if calibration[field] != head[field] {
            return Err(format!(
                "the bars file was made with another {field}: it has {}, this run {}",
                calibration[field], head[field]
            ));
        }
    }
    let mut out = BTreeMap::new();
    for f in FRAMINGS {
        let mut bars = BTreeMap::new();
        for v in VARIANTS {
            let bar = Bar::from_json(&calibration["framings"][f]["bars"][v.name()])
                .map_err(|e| format!("the bars file holds no bar for {f}, {}: {e}", v.name()))?;
            bars.insert(v.name(), bar);
        }
        out.insert(f, bars);
    }
    Ok(out)
}

/// The rule as the report states it; a run on the evaluation side refuses
/// bars that were made under another.
fn rule() -> Value {
    json!({
        "score": "the highest cosine between the bare question and a concept of its own side",
        "alpha": ALPHA.0 as f64 / ALPHA.1 as f64,
        "bar": "the k-th smallest score of the calibration side's no_answer questions, \
                k = ceil((n + 1)(1 - alpha))",
        "nothing_stored": "score <= bar",
        "false_answer": "a no_answer question above the bar",
        "lost_answer": "an answerable question at or below the bar",
        "deciding_framing": DECIDING_FRAMING,
        "deciding_bar": "the bar of the agreed questions, in all four counts",
        "works_needs": {
            "false_answers_interval_at_most": MAX_FALSE_ANSWERS,
            "lost_answers_interval_at_most": MAX_LOST_ANSWERS,
        },
        "does_not_work_needs_one_interval_wholly_above": {
            "false_answers": MAX_FALSE_ANSWERS,
            "lost_answers": MAX_LOST_ANSWERS,
        },
        "interval": "95%: the hull of the percentile interval from resampling whole groups \
                     and the exact binomial interval; 0 to 1 with fewer than two groups",
        "resamples": RESAMPLES,
        "seed": SEED,
    })
}

/// The concepts one labeller graded 2, by question.
fn grade_2(file: &LabelFile) -> HashMap<&str, BTreeSet<String>> {
    file.labels
        .iter()
        .map(|l| (l.query.as_str(), l.answers.iter().cloned().collect()))
        .collect()
}

/// A report, and the per-question scores behind it (ids and numbers).
pub struct Measured {
    pub report: Value,
    pub detail: Value,
}

/// Measure one side. `embedder_described` is what the report says of the
/// embedder; `manifest_sha256` is the hash of `manifest.json` as read.
/// `calibration` is the report of a calibration run: required for the
/// evaluation side, refused for the calibration side. Every check comes
/// before the first text is embedded.
pub async fn run(
    set: &BlindSet,
    side: Side,
    embedder: &dyn Embedder,
    embedder_described: &Value,
    manifest_sha256: &str,
    calibration: Option<&Value>,
) -> Result<Measured, String> {
    let view = side_view(set, side);
    let side_name = match side {
        Side::Calibration => "calibration",
        Side::Evaluation => "evaluation",
    };
    let count = |kind: Kind| set.questions(side).filter(|q| q.kind == kind).count();
    let alone: BTreeSet<&str> = NOT_STANDALONE.into_iter().collect();
    let mut weaknesses = vec![
        STANDING_RULES_WEAKNESS,
        NOT_STANDALONE_WEAKNESS,
        STORE_SIZE_WEAKNESS,
    ];
    if side == Side::Calibration {
        weaknesses.push(
            "This is the calibration side: its no_answer questions set the bar, so its false \
             answers are not a test of the bar, and no outcome is drawn from this side.",
        );
    }
    let mut report = json!({
        "measurement": "#190: the first measurement of #174's bar on the blind slice",
        "side": side_name,
        "reads_the_evaluation_side": side == Side::Evaluation,
        "labels": label_note(set),
        "labellers": [set.manifest.labellers.a.model, set.manifest.labellers.b.model],
        "question_writer": set.manifest.writer.model,
        "weaknesses": weaknesses,
        "slice_manifest_sha256": manifest_sha256,
        "rule": rule(),
        "embedder": embedder_described,
        "side_holds": {
            "concepts": view.concepts.len(),
            "questions": set.questions(side).count(),
            "answerable": count(Kind::Answerable),
            "no_answer": count(Kind::NoAnswer),
            "disputed": count(Kind::Disputed),
            "in_no_class": { "partial": count(Kind::Partial), "cross_side": count(Kind::CrossSide) },
            "not_standing_alone": set.questions(side).filter(|q| alone.contains(q.id.as_str())).count(),
        },
    });

    let given = match (side, calibration) {
        (Side::Calibration, None) => None,
        (Side::Calibration, Some(_)) => {
            return Err("the calibration side computes its own bars; it takes none".into());
        }
        (Side::Evaluation, None) => {
            return Err(
                "the evaluation side is judged by the bars of a committed calibration run: \
                 pass its report with --bars"
                    .into(),
            );
        }
        (Side::Evaluation, Some(calibration)) => Some(bars_from(calibration, &report)?),
    };
    if view.concepts.is_empty() {
        return Err(format!("the {side_name} side holds no concept"));
    }

    // Vectors: the side's concepts in each framing, then its questions, bare.
    let mut docs: HashMap<String, Vec<f32>> = HashMap::new();
    let mut texts: Vec<String> = FRAMINGS
        .iter()
        .flat_map(|f| view.concepts.iter().map(|c| frame(&c.text, f)))
        .collect();
    texts.sort_by_key(String::len);
    texts.dedup();
    let cap = embedder.batch_capacity().max(1);
    for chunk in texts.chunks(cap) {
        let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(600);
        let answers = embedder.embed_batch(&refs, deadline).await;
        if answers.len() != chunk.len() {
            return Err(format!(
                "the embedder returned {} vectors for a batch of {}",
                answers.len(),
                chunk.len()
            ));
        }
        for (text, v) in chunk.iter().zip(answers) {
            docs.insert(
                text.clone(),
                v.map_err(|e| format!("embedding a concept: {e}"))?,
            );
        }
    }
    eprintln!(
        "  embedded {} concept texts of the {side_name} side",
        docs.len()
    );
    let mut queries: HashMap<&str, Vec<f32>> = HashMap::new();
    for q in &view.questions {
        let v = embedder
            .embed_query(&q.query)
            .await
            .map_err(|e| format!("embedding question {}: {e}", q.id))?;
        queries.insert(q.id.as_str(), v);
    }
    eprintln!(
        "  embedded {} questions of the {side_name} side",
        queries.len()
    );

    let (a, b) = (grade_2(&set.a), grade_2(&set.b));
    let none = BTreeSet::new();

    let mut framings = BTreeMap::new();
    let mut detail = Vec::new();
    for f in FRAMINGS {
        let mut scored = Vec::new();
        for q in &view.questions {
            let qv = &queries[q.id.as_str()];
            let mut ranking: Vec<(f64, String)> = view
                .concepts
                .iter()
                .map(|c| (cosine64(qv, &docs[&frame(&c.text, f)]), c.id.clone()))
                .collect();
            ranking.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
            let (qa, qb) = (
                a.get(q.id.as_str()).unwrap_or(&none),
                b.get(q.id.as_str()).unwrap_or(&none),
            );
            detail.push(json!({
                "framing": f, "id": q.id, "group": q.group, "kind": format!("{:?}", q.kind),
                "top": ranking.iter().take(3).map(|(c, id)| json!([id, r4(*c)])).collect::<Vec<_>>(),
            }));
            scored.push(Scored {
                id: q.id.clone(),
                group: q.group.clone(),
                kind: q.kind,
                stands_alone: !alone.contains(q.id.as_str()),
                best: ranking[0].0,
                ranking,
                both: qa.intersection(qb).cloned().collect(),
                either: qa.union(qb).cloned().collect(),
            });
        }
        let bars = match &given {
            Some(given) => given[f].clone(),
            None => VARIANTS
                .iter()
                .map(|v| (v.name(), Bar::of(&no_answer_scores(&scored, *v))))
                .collect(),
        };
        framings.insert(f, framing_report(&scored, &bars, side == Side::Evaluation)?);
    }
    report["conclusion"] = match side {
        Side::Calibration => Value::Null,
        Side::Evaluation => json!({
            "framing": DECIDING_FRAMING,
            "the_bar": framings[DECIDING_FRAMING]["conclusion"],
        }),
    };
    report["framings"] = json!(framings);
    Ok(Measured {
        report,
        detail: json!(detail),
    })
}
