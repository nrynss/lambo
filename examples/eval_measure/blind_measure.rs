//! #190: the measurement of the rules of #174 on the blind slice
//! (`fixtures/eval/blind/`), one side at a time.
//!
//! **The rules.** Each gives a question one or two scores and answers it when
//! a score is above its bar. A bar is the split-conformal quantile of that
//! score over the calibration side's `no_answer` questions: the k-th smallest
//! of n, k = ⌈(n + 1)(1 − α)⌉. A question at or below every bar is "nothing
//! stored".
//!
//! * `two_legs`: the best BM25 and the best cosine, each with a bar of its
//!   own at α = 0.05.
//! * `confidence`: recall's `noisy-or-v0`, at α = 0.10.
//! * `cosine`: the best cosine alone, at α = 0.10, with the concepts framed
//!   as a one-concept derive stores them. The same with the bare texts,
//!   `cosine_raw`, is reported beside the rules and decides nothing.
//!
//! The scores of the first two come from lambo's own recall
//! (`blind_recall.rs`). Those of the third are computed here, and the two
//! must agree on the cosine they share, or there is no result.
//!
//! A no-answer question that is answered is a **false answer**; an
//! answerable one that is not is a **lost answer**. The two are always
//! reported together, because a bar that refuses everything has no false
//! answer at all. A question for which recall gave no keyword score or no
//! vector score is an error in whichever class it is in, under the two rules
//! that use recall's scores.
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
//! Each is judged with the bars of the agreed questions, which decide, and
//! beside it with the bars of its own calibration questions.
//!
//! **Intervals.** 95%, as the hull of two: a percentile interval from
//! resampling whole groups with a fixed seed, since questions about one
//! subject are not independent, and the exact (Clopper-Pearson) interval
//! that counts every question as independent, since resampling shows no
//! spread at all when no error, or nothing but errors, was seen. With fewer
//! than two groups nothing is known about the spread between subjects, and
//! the interval is 0 to 1. A report gives the count and the size of every
//! group, without its name, which is all an interval is computed from.
//!
//! Included by path beside `blind.rs` and `blind_recall.rs`. No report or
//! message quotes a question or a concept, only ids and numbers, and no
//! message holds a score.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use lambo::embed::canary::cosine64;
use lambo::{Embedder, EmbeddingContract};
use serde_json::{json, Value};

use super::blind::{BlindSet, Concept, Kind, LabelFile, Query, Side};
use super::blind_recall::{recall_all, Legs, CONFIDENCE_BASIS};

/// α as a fraction, so that a rank is whole-number arithmetic.
pub type Alpha = (usize, usize);
/// A rule with one bar.
pub const ALPHA: Alpha = (1, 10);
/// Each bar of the rule that answers when either leg passes: half, so that
/// the two together stay at about [`ALPHA`] (#174).
pub const ALPHA_PER_LEG: Alpha = (1, 20);
pub const FRAMINGS: [&str; 2] = ["raw", "self"];
/// "Works" needs both error rates shown to be at most these, and "does not
/// work" one of them shown to be above
/// (`evidence/issue-190-blind/PLAN.md`).
pub const MAX_FALSE_ANSWERS: f64 = 0.20;
pub const MAX_LOST_ANSWERS: f64 = 0.20;
pub const RESAMPLES: usize = 10_000;
pub const SEED: u64 = 1_901_742_026;
/// How far recall's best cosine may be from the one computed here.
pub const COSINE_TOLERANCE: f64 = 1e-5;

pub const WORKS: &str = "works";
pub const DOES_NOT_WORK: &str = "does not work";
pub const CANNOT_SAY: &str = "cannot say";
pub const TOO_MANY_FALSE_ANSWERS: &str = "too many false answers";
pub const TOO_MANY_LOST_ANSWERS: &str = "too many lost answers";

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
    side only, and the two sides do not hold the same number of concepts. The best score of a \
    question rises with the number of concepts, and in a keyword score a rare word weighs more \
    among more of them, so on the larger side a bar from the smaller one gives more false \
    answers and fewer lost ones.";
pub const IN_SAMPLE_WEAKNESS: &str = "This is the calibration side: its no_answer questions set \
    the bars, so its false answers are not a test of the bars, and no outcome is drawn from \
    this side.";
pub const THREE_RULES: &str = "Three rules are measured in one read, all fixed before any score \
    of the slice existed. Each has an outcome of its own. No rule is called the best, and none \
    is chosen from these results.";
pub const SIZE_CHECK: &str = "Size check, decides nothing. The mean false-answer rate of the \
    cosine rule under the same bar if the evaluation corpus held only as many of its concepts \
    as the calibration corpus has, drawn at random; computed over all such draws, not from a \
    sample of them. It cannot be higher than the main rate. It is not a corrected result: the \
    main rate is the result. Lost answers have no such number, and the larger corpus makes \
    them look fewer.";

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
/// ⌈(n + 1)(1 − α)⌉. `None` when that is more than `n`, which is any n under
/// 9 for α = 0.10 and under 19 for 0.05: too few scores to promise anything,
/// so no finite bar.
pub fn conformal_rank(n: usize, alpha: Alpha) -> Option<usize> {
    let (num, den) = alpha;
    let k = ((n + 1) * (den - num)).div_ceil(den);
    (k <= n).then_some(k)
}

/// A bar and what it was computed from. Without a `value` it refuses every
/// score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// How many calibration `no_answer` questions it was computed from.
    pub n: usize,
    /// How many of them recall gave no score. They are answered whatever the
    /// bar is, so they stand above every score.
    pub without_a_score: usize,
    /// The order statistic taken, counted from the smallest score.
    pub rank: Option<usize>,
    pub value: Option<f64>,
}

impl Bar {
    pub fn of(scores: &[Option<f64>], alpha: Alpha) -> Bar {
        let mut sorted: Vec<f64> = scores.iter().flatten().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let rank = conformal_rank(scores.len(), alpha);
        Bar {
            n: scores.len(),
            without_a_score: scores.len() - sorted.len(),
            rank,
            value: rank.and_then(|k| sorted.get(k - 1)).copied(),
        }
    }

    /// As a report holds it. `value_bits` is the value's 64 bits in hex: a
    /// later run must compare with the very same number, and a decimal read
    /// back from JSON may be the neighbouring one.
    pub fn json(&self) -> Value {
        json!({
            "n": self.n,
            "without_a_score": self.without_a_score,
            "rank": self.rank,
            "value": self.value,
            "value_bits": self.value.map(|v| format!("{:016x}", v.to_bits())),
        })
    }

    pub fn from_json(v: &Value, alpha: Alpha) -> Result<Bar, String> {
        let whole = |field: &str| {
            let n = v[field].as_u64().ok_or_else(|| format!("no {field}"))?;
            Ok::<_, String>(n as usize)
        };
        let (n, without_a_score) = (whole("n")?, whole("without_a_score")?);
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
        if rank != conformal_rank(n, alpha) {
            return Err(format!("rank {rank:?} is not the rank for n = {n}"));
        }
        if value.is_some() != rank.is_some_and(|k| k + without_a_score <= n) {
            return Err("the value and the rank do not go together".into());
        }
        Ok(Bar {
            n,
            without_a_score,
            rank,
            value,
        })
    }

    /// The score is at or below the bar.
    pub fn refuses(&self, score: f64) -> bool {
        self.value.is_none_or(|bar| score <= bar)
    }
}

// ---------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Answered when either leg's best score is above its bar.
    TwoLegs,
    /// Recall's combined value.
    Confidence,
    /// The best cosine to a concept framed as a derive stores it.
    Cosine,
    /// The best cosine to a bare concept. Reported, and decides nothing.
    CosineRaw,
}

/// The rules that are given an outcome.
pub const RULES: [Rule; 3] = [Rule::TwoLegs, Rule::Confidence, Rule::Cosine];
const RULES_AND_RAW: [Rule; 4] = [
    Rule::TwoLegs,
    Rule::Confidence,
    Rule::Cosine,
    Rule::CosineRaw,
];

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Rule::TwoLegs => "two_legs",
            Rule::Confidence => "confidence",
            Rule::Cosine => "cosine",
            Rule::CosineRaw => "cosine_raw",
        }
    }

    pub fn answered_when(self) -> &'static str {
        match self {
            Rule::TwoLegs => {
                "recall's best BM25 is above its bar, or recall's best cosine is above its bar"
            }
            Rule::Confidence => "recall's confidence (noisy-or-v0) is above its bar",
            Rule::Cosine => {
                "the best cosine of the bare question to a concept framed as a one-concept \
                 derive stores it is above its bar"
            }
            Rule::CosineRaw => {
                "the best cosine of the bare question to a concept's bare text is above its bar"
            }
        }
    }

    pub fn alpha(self) -> Alpha {
        match self {
            Rule::TwoLegs => ALPHA_PER_LEG,
            Rule::Confidence | Rule::Cosine | Rule::CosineRaw => ALPHA,
        }
    }

    /// The scores that are compared, each with a bar of its own.
    pub fn score_names(self) -> &'static [&'static str] {
        match self {
            Rule::TwoLegs => &["bm25", "vector_cosine"],
            Rule::Confidence => &["confidence"],
            Rule::Cosine => &["cosine_self"],
            Rule::CosineRaw => &["cosine_raw"],
        }
    }

    /// The question's scores, in the order of [`Rule::score_names`]. `None`
    /// when the rule needs recall's and recall did not give both.
    fn scores(self, q: &Scored) -> Option<Vec<f64>> {
        match self {
            Rule::TwoLegs => q.legs.map(|l| vec![l.bm25, l.vector_cosine]),
            Rule::Confidence => q.legs.map(|l| vec![l.confidence]),
            Rule::Cosine => Some(vec![q.own.best()]),
            Rule::CosineRaw => Some(vec![q.raw.best()]),
        }
    }

    /// The bars that the `no_answer` questions of one count give.
    pub fn bars(self, scored: &[Scored], variant: Variant) -> Vec<Bar> {
        let scores: Vec<Option<Vec<f64>>> = scored
            .iter()
            .filter(|q| variant.class(q.kind, q.stands_alone) == Some(Class::NoAnswer))
            .map(|q| self.scores(q))
            .collect();
        (0..self.score_names().len())
            .map(|i| {
                let one: Vec<Option<f64>> =
                    scores.iter().map(|s| s.as_ref().map(|s| s[i])).collect();
                Bar::of(&one, self.alpha())
            })
            .collect()
    }

    /// Whether the question is answered: one of its scores is above its bar.
    /// `None` when it has no score.
    pub fn answers(self, q: &Scored, bars: &[Bar]) -> Option<bool> {
        self.scores(q)
            .map(|scores| scores.iter().zip(bars).any(|(s, bar)| !bar.refuses(*s)))
    }
}

/// The bars of every rule, by the rule's name and the count's.
pub type Bars = BTreeMap<&'static str, BTreeMap<&'static str, Vec<Bar>>>;

/// The bars that a calibration side gives.
pub fn bars_of(scored: &[Scored]) -> Bars {
    RULES_AND_RAW
        .iter()
        .map(|rule| {
            let by_count = VARIANTS
                .iter()
                .map(|v| (v.name(), rule.bars(scored, *v)))
                .collect();
            (rule.name(), by_count)
        })
        .collect()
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
/// with a positive denominator, in the order the draws number them; callers
/// sort them, so that the interval follows from the pairs alone. `None` with fewer than two groups: one group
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

/// A count of `count` in `of` questions from the groups in `each_group`,
/// with its intervals. `interval` is the one to read.
#[derive(Debug, Clone, PartialEq)]
pub struct Rate {
    pub count: usize,
    pub of: usize,
    /// `(count, of)` of every group, sorted, so no group can be told.
    pub each_group: Vec<(usize, usize)>,
    pub from_groups: Option<(f64, f64)>,
    pub if_independent: (f64, f64),
    pub interval: (f64, f64),
}

impl Rate {
    /// From one `(group, counted)` per question.
    pub fn of(items: &[(&str, bool)]) -> Rate {
        let mut by_group: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for (group, counted) in items {
            let g = by_group.entry(group).or_default();
            g.0 += usize::from(*counted);
            g.1 += 1;
        }
        let mut each_group: Vec<(usize, usize)> = by_group.into_values().collect();
        each_group.sort_unstable();
        let count = each_group.iter().map(|g| g.0).sum();
        let pairs: Vec<(f64, f64)> = each_group
            .iter()
            .map(|(count, of)| (*count as f64, *of as f64))
            .collect();
        let from_groups = group_interval(&pairs);
        let if_independent = exact_interval(count, items.len());
        let interval = match from_groups {
            Some((lo, hi)) => (lo.min(if_independent.0), hi.max(if_independent.1)),
            None => (0.0, 1.0),
        };
        Rate {
            count,
            of: items.len(),
            each_group,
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
            "groups": self.each_group.len(),
            "each_group": self.each_group,
            "interval_95": pair(self.interval),
            "interval_from_resampling_groups": self.from_groups.map(pair),
            "interval_if_questions_were_independent": pair(self.if_independent),
        })
    }
}

// ---------------------------------------------------------------------------
// The outcome words
// ---------------------------------------------------------------------------

/// What one count says, from the two 95% intervals, and which rate or rates
/// failed. "Works" needs both rates shown to be at most their limit; "does
/// not work" needs one shown to be above it; anything between is "cannot
/// say".
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub word: &'static str,
    pub failed: Vec<&'static str>,
}

pub fn verdict(false_answers: (f64, f64), lost_answers: (f64, f64)) -> Verdict {
    let mut failed = Vec::new();
    if false_answers.0 > MAX_FALSE_ANSWERS {
        failed.push(TOO_MANY_FALSE_ANSWERS);
    }
    if lost_answers.0 > MAX_LOST_ANSWERS {
        failed.push(TOO_MANY_LOST_ANSWERS);
    }
    let word = if !failed.is_empty() {
        DOES_NOT_WORK
    } else if false_answers.1 <= MAX_FALSE_ANSWERS && lost_answers.1 <= MAX_LOST_ANSWERS {
        WORKS
    } else {
        CANNOT_SAY
    };
    Verdict { word, failed }
}

/// The four counts lead to one word or to none.
pub fn conclusion(words: &[&'static str]) -> &'static str {
    match words.first() {
        Some(first) if words.iter().all(|w| w == first) => first,
        _ => CANNOT_SAY,
    }
}

/// A rule's outcome in a sentence, from the word of each count.
pub fn in_words(words: &[(Variant, &'static str)]) -> &'static str {
    let all: Vec<&'static str> = words.iter().map(|(_, word)| *word).collect();
    let agreed_ones_work = words
        .iter()
        .filter(|(v, _)| matches!(v, Variant::Agreed | Variant::AgreedStandingAlone))
        .all(|(_, word)| *word == WORKS);
    match conclusion(&all) {
        WORKS => "the rule works on this slice",
        DOES_NOT_WORK => "the rule does not work on this slice",
        _ if agreed_ones_work && !all.is_empty() => {
            "cannot say: on the agreed questions the rule works, and the disputes leave it open"
        }
        _ => CANNOT_SAY,
    }
}

/// The most errors in `n` questions with which an interval can still end at
/// or below `limit`: the interval used is never narrower than the exact one.
pub fn most_errors_that_pass(n: usize, limit: f64) -> Option<usize> {
    (0..=n)
        .take_while(|x| exact_interval(*x, n).1 <= limit)
        .last()
}

/// Why "works" cannot come out for any rule, if it cannot. One rule with one
/// set of bars answers a disputed question or does not, so the question is a
/// false answer in the one dispute count or a lost answer in the other.
pub fn limit_of_the_slice(set: &BlindSet) -> Option<String> {
    let of = |v: Variant, class: Class| {
        class_size(set, Side::Evaluation, |kind| {
            v.class(kind, true) == Some(class)
        })
    };
    let no_answer = of(Variant::DisputesAsNoAnswer, Class::NoAnswer);
    let answerable = of(Variant::DisputesAsAnswerable, Class::Answerable);
    let disputed = class_size(set, Side::Evaluation, |kind| kind == Kind::Disputed);
    let (Some(false_answers), Some(lost_answers)) = (
        most_errors_that_pass(no_answer, MAX_FALSE_ANSWERS),
        most_errors_that_pass(answerable, MAX_LOST_ANSWERS),
    ) else {
        return Some(format!(
            "\"Works\" cannot come out for any rule on this slice: with {no_answer} no_answer \
             and {answerable} answerable questions on the evaluation side, disputes included, \
             one rate cannot be shown to be at most its limit even without an error."
        ));
    };
    let both = false_answers + lost_answers;
    (disputed > both).then(|| {
        format!(
            "\"Works\" cannot come out for any rule on this slice. Each of the {disputed} \
             disputed questions of the evaluation side is a false answer when disputes count as \
             no_answer, or a lost answer when they count as answerable, and for those two \
             counts to say \"works\" they may hold at most {false_answers} false answers in \
             {no_answer} and {lost_answers} lost answers in {answerable}, {both} together. The \
             slice can show that a rule fails, or leave it open."
        )
    })
}

// ---------------------------------------------------------------------------
// The size check
// ---------------------------------------------------------------------------

/// The chance that a question with `above` concepts over the bar still has
/// one of them when `kept` of the `held` concepts are drawn at random:
/// 1 − C(held − above, kept) / C(held, kept).
pub fn stays_above(held: usize, kept: usize, above: usize) -> f64 {
    let none_kept: f64 = (0..above)
        .map(|i| (held - kept).saturating_sub(i) as f64 / (held - i) as f64)
        .product();
    1.0 - none_kept
}

/// The size check, for the agreed `no_answer` questions under the bar of the
/// `cosine` rule. `None` unless this side holds more concepts than `kept`.
fn size_check(scored: &[Scored], bar: &Bar, held: usize, kept: usize) -> Option<Value> {
    if held <= kept {
        return None;
    }
    let above: Vec<usize> = scored
        .iter()
        .filter(|q| Variant::Agreed.class(q.kind, q.stands_alone) == Some(Class::NoAnswer))
        .map(|q| {
            q.own
                .ranking
                .iter()
                .filter(|(cosine, _)| !bar.refuses(*cosine))
                .count()
        })
        .collect();
    let stay: f64 = above.iter().map(|a| stays_above(held, kept, *a)).sum();
    let mut of_false_answers: Vec<usize> = above.iter().copied().filter(|a| *a > 0).collect();
    of_false_answers.sort_unstable();
    Some(json!({
        "what_it_is": SIZE_CHECK,
        "concepts_held": held,
        "concepts_drawn": kept,
        "questions": above.len(),
        "mean_false_answer_rate": (!above.is_empty()).then(|| r4(stay / above.len() as f64)),
        "main_false_answer_rate":
            (!above.is_empty()).then(|| r4(of_false_answers.len() as f64 / above.len() as f64)),
        "concepts_above_the_bar_of_each_false_answer": of_false_answers,
    }))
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

/// How many questions of a side have a kind that `counted` takes.
fn class_size(set: &BlindSet, side: Side, counted: impl Fn(Kind) -> bool) -> usize {
    set.questions(side).filter(|q| counted(q.kind)).count()
}

fn stands_alone(id: &str) -> bool {
    !NOT_STANDALONE.contains(&id)
}

/// What a side holds, by the files alone.
fn side_holds(set: &BlindSet, side: Side) -> Value {
    let count = |kind: Kind| class_size(set, side, |k| k == kind);
    json!({
        "concepts": set.corpus.iter().filter(|c| c.side == side).count(),
        "questions": set.questions(side).count(),
        "answerable": count(Kind::Answerable),
        "no_answer": count(Kind::NoAnswer),
        "disputed": count(Kind::Disputed),
        "in_no_class": { "partial": count(Kind::Partial), "cross_side": count(Kind::CrossSide) },
        "not_standing_alone": set.questions(side).filter(|q| !stands_alone(&q.id)).count(),
    })
}

/// A question's cosines to the concepts of its side in one framing.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Best first; ties by id.
    pub ranking: Vec<(f64, String)>,
}

impl Found {
    pub fn new(mut cosines: Vec<(f64, String)>) -> Found {
        cosines.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        Found { ranking: cosines }
    }

    /// The highest cosine. A side without a concept is refused before this.
    pub fn best(&self) -> f64 {
        self.ranking[0].0
    }

    /// The place, from 1, of the best-ranked concept of `relevant`.
    fn first(&self, relevant: &BTreeSet<String>) -> Option<usize> {
        self.ranking
            .iter()
            .position(|(_, id)| relevant.contains(id))
            .map(|p| p + 1)
    }
}

/// One question's scores.
#[derive(Debug, Clone)]
pub struct Scored {
    pub id: String,
    pub group: String,
    pub kind: Kind,
    pub stands_alone: bool,
    /// Recall's scores; `None` when it gave no keyword or no vector score.
    pub legs: Option<Legs>,
    /// Against the concepts as a one-concept derive stores them.
    pub own: Found,
    /// Against the concepts' bare texts.
    pub raw: Found,
    /// Concepts both labellers graded 2, and those either did.
    pub both: BTreeSet<String>,
    pub either: BTreeSet<String>,
}

/// False and lost answers of one count, by one rule under `bars`.
pub fn errors(scored: &[Scored], rule: Rule, variant: Variant, bars: &[Bar]) -> (Rate, Rate) {
    let of = |class: Class| {
        let items: Vec<(&str, bool)> = scored
            .iter()
            .filter(|q| variant.class(q.kind, q.stands_alone) == Some(class))
            .map(|q| {
                let right = match class {
                    Class::NoAnswer => Some(false),
                    Class::Answerable => Some(true),
                };
                // No score is an error in either class.
                (q.group.as_str(), rule.answers(q, bars) != right)
            })
            .collect();
        Rate::of(&items)
    };
    (of(Class::NoAnswer), of(Class::Answerable))
}

fn bars_json(rule: Rule, bars: &[Bar]) -> Value {
    let named = rule.score_names().iter().zip(bars);
    json!(named
        .map(|(name, bar)| (*name, bar.json()))
        .collect::<BTreeMap<_, _>>())
}

/// One rule on one side: its bars, and both error rates in every count. With
/// `judged` each count gets its word, and the rule its outcome.
pub fn rule_report(
    rule: Rule,
    scored: &[Scored],
    bars: &BTreeMap<&'static str, Vec<Bar>>,
    judged: bool,
) -> Value {
    let deciding = &bars[Variant::Agreed.name()];
    let mut counts = BTreeMap::new();
    let mut words = Vec::new();
    for v in VARIANTS {
        let (false_answers, lost_answers) = errors(scored, rule, v, deciding);
        let says = verdict(false_answers.interval, lost_answers.interval);
        words.push((v, says.word));
        let (own_false, own_lost) = errors(scored, rule, v, &bars[v.name()]);
        counts.insert(
            v.name(),
            json!({
                "bars_of_the_agreed_questions": {
                    "false_answers": false_answers.json(),
                    "lost_answers": lost_answers.json(),
                    "says": judged.then_some(says.word),
                    "failed": judged.then_some(says.failed),
                },
                "bars_of_its_own_questions": {
                    "false_answers": own_false.json(),
                    "lost_answers": own_lost.json(),
                },
            }),
        );
    }
    let all: Vec<&'static str> = words.iter().map(|(_, word)| *word).collect();
    json!({
        "bars": bars
            .iter()
            .map(|(count, bars)| (*count, bars_json(rule, bars)))
            .collect::<BTreeMap<_, _>>(),
        "counts": counts,
        "outcome": judged.then(|| json!({
            "word": conclusion(&all),
            "in_words": in_words(&words),
        })),
    })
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

/// Quantiles of each score by the kind of question.
pub fn score_quantiles(scored: &[Scored]) -> Value {
    type Score = fn(&Scored) -> Option<f64>;
    let scores: [(&str, Score); 4] = [
        ("bm25", |q| q.legs.map(|l| l.bm25)),
        ("confidence", |q| q.legs.map(|l| l.confidence)),
        ("cosine_self", |q| Some(q.own.best())),
        ("cosine_raw", |q| Some(q.raw.best())),
    ];
    let of = |score: Score, kind: Kind| {
        let asked = scored.iter().filter(|q| q.kind == kind);
        summary(asked.filter_map(score).collect())
    };
    json!(scores
        .iter()
        .map(|(name, score)| {
            let by_kind = json!({
                "no_answer": of(*score, Kind::NoAnswer),
                "answerable": of(*score, Kind::Answerable),
                "disputed": of(*score, Kind::Disputed),
            });
            (*name, by_kind)
        })
        .collect::<BTreeMap<_, _>>())
}

/// hit@1, hit@5 and MRR over the answerable questions of one count that
/// have a relevant concept under `relevant`.
fn retrieval(
    scored: &[Scored],
    variant: Variant,
    found: fn(&Scored) -> &Found,
    relevant: fn(&Scored) -> &BTreeSet<String>,
) -> Result<Value, String> {
    let answerable: Vec<&Scored> = scored
        .iter()
        .filter(|s| variant.class(s.kind, s.stands_alone) == Some(Class::Answerable))
        .collect();
    let mut places = Vec::new();
    for s in answerable.iter().filter(|s| !relevant(s).is_empty()) {
        let place = found(s)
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
    let mut groups: Vec<(f64, f64)> = by_group.into_values().collect();
    groups.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let total: f64 = groups.iter().map(|g| g.0).sum();
    Ok(json!({
        "questions": places.len(),
        "without_a_relevant_concept": answerable.len() - places.len(),
        "hit@1": hit(1),
        "hit@5": hit(5),
        "mrr": {
            "value": (!places.is_empty()).then(|| r4(total / places.len() as f64)),
            "groups": groups.len(),
            "each_group": groups,
            "interval_from_resampling_groups":
                group_interval(&groups).map(|(lo, hi)| json!([r4(lo), r4(hi)])),
        },
    }))
}

/// Retrieval in both framings, for the agreed questions with and without
/// those that do not stand alone, by both choices of the relevant concepts.
pub fn retrieval_report(scored: &[Scored]) -> Result<Value, String> {
    type InFraming = fn(&Scored) -> &Found;
    let framings: [(&str, InFraming); 2] = [("raw", |s| &s.raw), ("self", |s| &s.own)];
    let mut out = BTreeMap::new();
    for (framing, found) in framings {
        let mut counts = BTreeMap::new();
        for v in [Variant::Agreed, Variant::AgreedStandingAlone] {
            counts.insert(
                v.name(),
                json!({
                    "concepts_both_graded_2": retrieval(scored, v, found, |s| &s.both)?,
                    "concepts_either_graded_2": retrieval(scored, v, found, |s| &s.either)?,
                }),
            );
        }
        out.insert(framing, counts);
    }
    Ok(json!(out))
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
/// side, of this slice, of this program, embedder and rule, and that it
/// counted the questions this slice has.
fn bars_from(calibration: &Value, head: &Value, set: &BlindSet) -> Result<Bars, String> {
    if calibration["side"] != json!("calibration") {
        return Err("the bars file is not the report of a calibration run".into());
    }
    for field in [
        "slice_manifest_sha256",
        "program_sha256",
        "embedder",
        "rule",
    ] {
        if calibration[field] != head[field] {
            return Err(format!(
                "the bars file was made with another {field}: it has {}, this run {}",
                calibration[field], head[field]
            ));
        }
    }
    if calibration["side_holds"] != side_holds(set, Side::Calibration) {
        return Err("the bars file counts other questions than the calibration side holds".into());
    }
    let mut out = Bars::new();
    for rule in RULES_AND_RAW {
        let place = match rule {
            Rule::CosineRaw => &calibration["beside_the_rules"],
            _ => &calibration["rules"],
        };
        let mut by_count = BTreeMap::new();
        for v in VARIANTS {
            let asked = set
                .questions(Side::Calibration)
                .filter(|q| v.class(q.kind, stands_alone(&q.id)) == Some(Class::NoAnswer))
                .count();
            let mut bars = Vec::new();
            for score in rule.score_names() {
                let at = format!("{}, {}, {score}", rule.name(), v.name());
                let bar =
                    Bar::from_json(&place[rule.name()]["bars"][v.name()][score], rule.alpha())
                        .map_err(|e| format!("the bars file holds no bar for {at}: {e}"))?;
                if bar.n != asked {
                    return Err(format!(
                        "the bar for {at} is of {} questions, and the calibration side has {asked}",
                        bar.n
                    ));
                }
                bars.push(bar);
            }
            by_count.insert(v.name(), bars);
        }
        out.insert(rule.name(), by_count);
    }
    Ok(out)
}

/// The rules as the report states them; a run on the evaluation side refuses
/// bars that were made under others.
fn rule_text() -> Value {
    let described = |rules: &[Rule]| {
        rules
            .iter()
            .map(|rule| {
                let (num, den) = rule.alpha();
                let text = json!({
                    "answered_when": rule.answered_when(),
                    "alpha_of_each_bar": num as f64 / den as f64,
                });
                (rule.name(), text)
            })
            .collect::<BTreeMap<_, _>>()
    };
    json!({
        "rules": described(&RULES),
        "beside_the_rules": described(&[Rule::CosineRaw]),
        "bar": "the k-th smallest score of the calibration side's no_answer questions, \
                k = ceil((n + 1)(1 - alpha))",
        "nothing_stored": "every score is at or below its bar",
        "false_answer": "a no_answer question that is answered",
        "lost_answer": "an answerable question that is not answered; one that is answered counts \
                        as answered also when its best concept is a wrong one",
        "recall_ran_no_keyword_leg_or_no_vector_leg": "an error in whichever class the question \
                                                       is in, for the rules that use recall's \
                                                       scores",
        "deciding_bars": "the bars of the agreed questions, in all four counts",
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
        "each_group": "the count and the number of questions of every group, sorted, in the \
                       order the resampling takes them; no group is named",
        "resamples": RESAMPLES,
        "seed": SEED,
        "confidence_basis": CONFIDENCE_BASIS,
        "recall_and_own_cosine_agree_within": COSINE_TOLERANCE,
    })
}

/// The concepts one labeller graded 2, by question.
fn grade_2(file: &LabelFile) -> HashMap<&str, BTreeSet<String>> {
    file.labels
        .iter()
        .map(|l| (l.query.as_str(), l.answers.iter().cloned().collect()))
        .collect()
}

/// What a report says of the program that made it.
pub struct About<'a> {
    pub embedder: &'a Value,
    /// The hash of `manifest.json` as read.
    pub manifest_sha256: &'a str,
    /// The hash of the running program's file.
    pub program_sha256: &'a str,
}

/// What a run measures, and with what.
pub struct Setup<'a> {
    pub set: &'a BlindSet,
    pub side: Side,
    pub embedder: Arc<dyn Embedder>,
    /// What a session of this embedder is stamped with.
    pub contract: &'a EmbeddingContract,
    pub about: About<'a>,
    /// The report of a calibration run: required for the evaluation side,
    /// refused for the calibration side.
    pub calibration: Option<&'a Value>,
    /// Where the scratch session's folder is made and removed.
    pub scratch_in: &'a Path,
}

/// A report, and the per-question scores behind it (ids and numbers).
pub struct Measured {
    pub report: Value,
    pub detail: Value,
}

/// Embeds the texts and checks that each vector is one a cosine can be taken
/// of: `cosine64` gives 0 for a vector of another width, which would pass
/// for a score.
fn checked(v: Vec<f32>, dim: usize, of: &str) -> Result<Vec<f32>, String> {
    if v.len() != dim || !v.iter().all(|x| x.is_finite()) {
        return Err(format!(
            "the vector of {of} is not {dim} finite numbers, so it has no cosine"
        ));
    }
    Ok(v)
}

async fn embed_concepts(
    embedder: &dyn Embedder,
    dim: usize,
    concepts: &[&Concept],
) -> Result<HashMap<String, Vec<f32>>, String> {
    let mut texts: Vec<String> = FRAMINGS
        .iter()
        .flat_map(|f| concepts.iter().map(|c| frame(&c.text, f)))
        .collect();
    texts.sort_by_key(String::len);
    texts.dedup();
    let mut out = HashMap::new();
    for chunk in texts.chunks(embedder.batch_capacity().max(1)) {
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
            let v = v.map_err(|e| format!("embedding a concept: {e}"))?;
            out.insert(text.clone(), checked(v, dim, "a concept")?);
        }
    }
    Ok(out)
}

/// No result comes from a question whose scores are not numbers, or on which
/// recall and this program do not see the same best cosine. No score is in
/// the message: a run that stops here has shown none.
pub fn check_scores(scored: &[Scored]) -> Result<f64, String> {
    let mut widest = 0.0_f64;
    let mut apart = Vec::new();
    for q in scored {
        let own = q.own.ranking.iter().chain(&q.raw.ranking).map(|(c, _)| *c);
        let legs = q
            .legs
            .iter()
            .flat_map(|l| [l.bm25, l.vector_cosine, l.confidence]);
        if !own.chain(legs).all(f64::is_finite) {
            return Err(format!("{}: a score is not a finite number", q.id));
        }
        if let Some(legs) = q.legs {
            let gap = (legs.vector_cosine - q.own.best()).abs();
            widest = widest.max(gap);
            if gap > COSINE_TOLERANCE {
                apart.push(q.id.as_str());
            }
        }
    }
    if let Some(first) = apart.first() {
        return Err(format!(
            "recall's best cosine and the one computed here are more than {COSINE_TOLERANCE} \
             apart for {} questions, the first of them {first}",
            apart.len()
        ));
    }
    Ok(widest)
}

/// Measure one side. Every refusal of what was given comes before the first
/// text is embedded, and every other one before anything is reported.
pub async fn run(setup: Setup<'_>) -> Result<Measured, String> {
    let Setup { set, side, .. } = setup;
    let view = side_view(set, side);
    let side_name = match side {
        Side::Calibration => "calibration",
        Side::Evaluation => "evaluation",
    };
    let judged = side == Side::Evaluation;
    let mut weaknesses = vec![
        STANDING_RULES_WEAKNESS,
        NOT_STANDALONE_WEAKNESS,
        STORE_SIZE_WEAKNESS,
    ];
    if !judged {
        weaknesses.push(IN_SAMPLE_WEAKNESS);
    }
    let mut report = json!({
        "a_limit_of_this_slice": limit_of_the_slice(set),
        "measurement": "#190: the first measurement of the rules of #174 on the blind slice",
        "three_rules": THREE_RULES,
        "side": side_name,
        "reads_the_evaluation_side": judged,
        "labels": label_note(set),
        "labellers": [set.manifest.labellers.a.model, set.manifest.labellers.b.model],
        "question_writer": set.manifest.writer.model,
        "weaknesses": weaknesses,
        "slice_manifest_sha256": setup.about.manifest_sha256,
        "program_sha256": setup.about.program_sha256,
        "rule": rule_text(),
        "embedder": setup.about.embedder,
        "side_holds": side_holds(set, side),
    });

    let given = match (side, setup.calibration) {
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
        (Side::Evaluation, Some(calibration)) => Some(bars_from(calibration, &report, set)?),
    };
    if view.concepts.is_empty() {
        return Err(format!("the {side_name} side holds no concept"));
    }

    // This program's own cosines: the side's concepts in each framing, then
    // its questions, bare.
    let dim = setup.contract.dim;
    let docs = embed_concepts(setup.embedder.as_ref(), dim, &view.concepts).await?;
    eprintln!(
        "  embedded {} concept texts of the {side_name} side",
        docs.len()
    );
    let mut queries = Vec::with_capacity(view.questions.len());
    for q in &view.questions {
        let v = setup
            .embedder
            .embed_query(&q.query)
            .await
            .map_err(|e| format!("embedding question {}: {e}", q.id))?;
        queries.push(checked(v, dim, &format!("question {}", q.id))?);
    }
    eprintln!(
        "  embedded {} questions of the {side_name} side",
        queries.len()
    );

    // Recall's own scores, over a session that embeds everything again.
    let recalled = recall_all(
        setup.scratch_in,
        setup.embedder.clone(),
        setup.contract,
        &view.concepts,
        &view.questions,
    )
    .await?;
    eprintln!(
        "  recalled {} questions of the {side_name} side",
        recalled.len()
    );

    let (a, b) = (grade_2(&set.a), grade_2(&set.b));
    let none = BTreeSet::new();
    let mut scored = Vec::with_capacity(view.questions.len());
    for ((q, qv), recalled) in view.questions.iter().zip(&queries).zip(&recalled) {
        let found = |framing: &str| {
            let to = |c: &&Concept| (cosine64(qv, &docs[&frame(&c.text, framing)]), c.id.clone());
            Found::new(view.concepts.iter().map(to).collect())
        };
        let (qa, qb) = (
            a.get(q.id.as_str()).unwrap_or(&none),
            b.get(q.id.as_str()).unwrap_or(&none),
        );
        scored.push(Scored {
            id: q.id.clone(),
            group: q.group.clone(),
            kind: q.kind,
            stands_alone: stands_alone(&q.id),
            legs: recalled.legs,
            own: found("self"),
            raw: found("raw"),
            both: qa.intersection(qb).cloned().collect(),
            either: qa.union(qb).cloned().collect(),
        });
    }
    let widest_gap = check_scores(&scored)?;

    let bars = given.unwrap_or_else(|| bars_of(&scored));
    let ruled = |rule: Rule, judged| rule_report(rule, &scored, &bars[rule.name()], judged);
    let rules: BTreeMap<&str, Value> = RULES
        .iter()
        .map(|rule| (rule.name(), ruled(*rule, judged)))
        .collect();
    let cosine_bar = &bars[Rule::Cosine.name()][Variant::Agreed.name()][0];
    let smaller = set
        .corpus
        .iter()
        .filter(|c| c.side == Side::Calibration)
        .count();
    let without_a_leg = |kind: Kind| {
        let asked = scored.iter().filter(|q| q.kind == kind);
        asked.filter(|q| q.legs.is_none()).count()
    };
    report["outcomes"] = json!(judged.then(|| {
        rules
            .iter()
            .map(|(name, rule)| (*name, rule["outcome"].clone()))
            .collect::<BTreeMap<_, _>>()
    }));
    report["rules"] = json!(rules);
    report["beside_the_rules"] = json!({
        "decides": "nothing",
        Rule::CosineRaw.name(): ruled(Rule::CosineRaw, false),
        "size_check": judged
            .then(|| size_check(&scored, cosine_bar, view.concepts.len(), smaller)),
        "scores": score_quantiles(&scored),
        "retrieval": retrieval_report(&scored)?,
    });
    report["recall"] = json!({
        "session": "one side's concepts, each stored by a derive of its own in a new SQLite \
                    session; semantic merging off",
        "questions_without_a_leg": {
            "no_answer": without_a_leg(Kind::NoAnswer),
            "answerable": without_a_leg(Kind::Answerable),
            "disputed": without_a_leg(Kind::Disputed),
        },
        "of_these_one_leg_ran": recalled.iter().filter(|r| r.only_one_leg).count(),
        "questions_that_are_a_concepts_name": recalled.iter().filter(|r| r.exact_name).count(),
        "widest_gap_to_own_cosine": widest_gap,
    });
    let top = |found: &Found| {
        let first = found.ranking.iter().take(3);
        first.map(|(c, id)| json!([id, r4(*c)])).collect::<Vec<_>>()
    };
    let detail: Vec<Value> = scored
        .iter()
        .map(|q| {
            json!({
                "id": q.id, "group": q.group, "kind": format!("{:?}", q.kind),
                "bm25": q.legs.map(|l| l.bm25),
                "vector_cosine": q.legs.map(|l| l.vector_cosine),
                "confidence": q.legs.map(|l| l.confidence),
                "top_self": top(&q.own), "top_raw": top(&q.raw),
            })
        })
        .collect();
    Ok(Measured {
        report,
        detail: json!(detail),
    })
}
