//! #190: the measurement of the rules of #174 on the blind slice
//! (`examples/eval_measure/`: `blind_measure.rs`, `blind_recall.rs` and
//! `cli.rs`), on numbers worked out by hand.
//!
//! Nothing here embeds or searches a text of `fixtures/eval/blind/`. The
//! slices measured are made up in this file, with vectors chosen so that
//! every cosine is known; the frozen slice is read for its ids, sides and
//! kinds only, and its files are copied as bytes.

#[path = "../examples/eval_measure/blind.rs"]
#[allow(dead_code)]
mod blind;
#[path = "../examples/eval_measure/blind_measure.rs"]
#[allow(dead_code)]
mod blind_measure;
#[path = "../examples/eval_measure/blind_recall.rs"]
#[allow(dead_code)]
mod blind_recall;
#[path = "../examples/eval_measure/cli.rs"]
#[allow(dead_code)]
mod cli;
#[path = "../examples/eval_measure/schema.rs"]
#[allow(dead_code)]
mod schema;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use blind::{Kind, Side};
use blind_measure::{
    bars_of, check_scores, conclusion, conformal_rank, errors, exact_interval, group_interval,
    in_words, limit_of_the_slice, most_errors_that_pass, retrieval_report, rule_report,
    score_quantiles, side_view, stays_above, verdict, Bar, Class, Found, Rate, Rule, Scored,
    Variant, ALPHA, ALPHA_PER_LEG, CANNOT_SAY, DOES_NOT_WORK, NOT_STANDALONE,
    TOO_MANY_FALSE_ANSWERS, TOO_MANY_LOST_ANSWERS, VARIANTS, WORKS,
};
use blind_recall::Legs;
use serde_json::{json, Value};

fn blind_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/eval/blind")
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-6
}

/// A new empty directory, removed when this is dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "lambo-190-{name}-{}-{}",
            std::process::id(),
            lambo::NodeId::new().0
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------
// The bar
// ---------------------------------------------------------------------------

/// k = ⌈(n + 1)(1 − α)⌉, by hand. At 0.10: 125 · 0.9 = 112.5, 137 · 0.9 =
/// 123.3, 124 · 0.9 = 111.6, 20 · 0.9 = 18, 11 · 0.9 = 9.9, 10 · 0.9 = 9. At
/// 0.05: 125 · 0.95 = 118.75, 137 · 0.95 = 130.15, 124 · 0.95 = 117.8, 20 ·
/// 0.95 = 19. Under 9 or 19 scores the rank would be past the last one, so
/// there is no bar.
#[test]
fn the_rank_is_the_split_conformal_one() {
    for (n, tenth, twentieth) in [
        (124, Some(113), Some(119)),
        (136, Some(124), Some(131)),
        (123, Some(112), Some(118)),
        (19, Some(18), Some(19)),
        (18, Some(18), None),
        (10, Some(10), None),
        (9, Some(9), None),
        (8, None, None),
        (0, None, None),
    ] {
        assert_eq!(conformal_rank(n, ALPHA), tenth, "n = {n}");
        assert_eq!(conformal_rank(n, ALPHA_PER_LEG), twentieth, "n = {n}");
    }
}

fn some(scores: &[f64]) -> Vec<Option<f64>> {
    scores.iter().copied().map(Some).collect()
}

/// 19 scores, given out of order, with a tie at the rank: sixteen below
/// 0.70, then 0.70 twice, then 0.80. The 18th smallest is the second 0.70.
#[test]
fn the_bar_is_that_order_statistic_and_a_tie_is_refused() {
    let mut scores = vec![0.80, 0.70];
    scores.extend((1..=16).map(|i| f64::from(i) * 0.04));
    scores.push(0.70);
    let bar = Bar::of(&some(&scores), ALPHA);
    assert_eq!((bar.n, bar.rank, bar.value), (19, Some(18), Some(0.70)));
    // At the bar is "nothing stored"; only above it is an answer.
    assert!(bar.refuses(0.70));
    assert!(bar.refuses(0.10));
    assert!(!bar.refuses(0.700_000_1));
    let above = scores.iter().filter(|s| !bar.refuses(**s)).count();
    assert_eq!(above, 1, "of the 19, only 0.80 is above");
    // The bar of one leg is the highest of the 19.
    assert_eq!(Bar::of(&some(&scores), ALPHA_PER_LEG).value, Some(0.80));
}

/// A calibration question without a score is answered whatever the bar is,
/// so it stands above every score: one of 19 leaves the 18th smallest as the
/// highest score there is, and two leave no bar.
#[test]
fn a_question_without_a_score_stands_above_every_score() {
    let mut scores = some(&(1..=18).map(|i| f64::from(i) * 0.05).collect::<Vec<_>>());
    scores.insert(3, None);
    let bar = Bar::of(&scores, ALPHA);
    assert_eq!((bar.n, bar.without_a_score, bar.rank), (19, 1, Some(18)));
    assert!(close(bar.value.unwrap(), 0.90));
    scores[7] = None;
    let bar = Bar::of(&scores, ALPHA);
    assert_eq!((bar.n, bar.without_a_score, bar.rank), (19, 2, Some(18)));
    assert_eq!(bar.value, None);
    assert_eq!(Bar::from_json(&bar.json(), ALPHA), Ok(bar));
    // A value where there can be none was not made by this rule.
    scores[7] = Some(0.40);
    let mut damaged = Bar::of(&scores, ALPHA).json();
    assert!(Bar::from_json(&damaged, ALPHA).is_ok());
    damaged["without_a_score"] = json!(2);
    assert!(Bar::from_json(&damaged, ALPHA).is_err());
}

/// A report carries the bar's 64 bits, and a later run takes those: a
/// decimal read back from JSON may be the neighbouring number, and a score
/// that ties with the bar would then fall on the other side of it.
#[test]
fn the_bar_travels_bit_for_bit() {
    let value = f64::from_bits(0.9_f64.to_bits() + 1);
    let scores: Vec<f64> = (0..9).map(|i| value - f64::from(i) * 0.01).collect();
    let bar = Bar::of(&some(&scores), ALPHA);
    assert_eq!(bar.value, Some(value));
    let mut written = bar.json();
    assert_eq!(Bar::from_json(&written, ALPHA), Ok(bar));
    // The decimal beside the bits is for readers; the bits decide.
    written["value"] = json!(0.9);
    let read = Bar::from_json(&written, ALPHA).unwrap();
    assert_eq!(read.value, Some(value));
    // A decimal that is another number altogether is a damaged file.
    written["value"] = json!(0.8);
    assert!(Bar::from_json(&written, ALPHA).is_err());
    // A bar that says another rank than its n gives was not made by this
    // rule, and neither was one of another α.
    let mut other = bar.json();
    other["rank"] = json!(8);
    assert!(Bar::from_json(&other, ALPHA).is_err());
    assert!(Bar::from_json(&bar.json(), ALPHA_PER_LEG).is_err());
    // No bar at all travels too.
    let none = Bar::of(&[Some(0.5)], ALPHA);
    assert_eq!(Bar::from_json(&none.json(), ALPHA), Ok(none));
}

// ---------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------

/// A question with these scores: recall's three, and this program's best
/// cosine in each framing.
fn scored(id: &str, group: &str, kind: Kind, legs: Option<[f64; 3]>, own: f64, raw: f64) -> Scored {
    let found = |best: f64| Found::new(vec![(best, "c-1".to_string())]);
    Scored {
        id: id.into(),
        group: group.into(),
        kind,
        stands_alone: !NOT_STANDALONE.contains(&id),
        legs: legs.map(|[bm25, vector_cosine, confidence]| Legs {
            bm25,
            vector_cosine,
            confidence,
        }),
        own: found(own),
        raw: found(raw),
        both: BTreeSet::new(),
        either: BTreeSet::new(),
    }
}

/// The same score everywhere, for a test that is not about the rules.
fn all_at(id: &str, group: &str, kind: Kind, score: f64) -> Scored {
    scored(id, group, kind, Some([score; 3]), score, score)
}

fn bar(value: f64) -> Bar {
    Bar {
        n: 0,
        without_a_score: 0,
        rank: None,
        value: Some(value),
    }
}

/// Each rule reads its own scores: BM25 over 2.0 or the cosine over 0.9;
/// the confidence over 0.8; the best cosine of its own framing over 0.9.
#[test]
fn each_rule_answers_by_its_own_scores() {
    let answers = |q: &Scored| {
        [
            Rule::TwoLegs.answers(q, &[bar(2.0), bar(0.9)]),
            Rule::Confidence.answers(q, &[bar(0.8)]),
            Rule::Cosine.answers(q, &[bar(0.9)]),
            Rule::CosineRaw.answers(q, &[bar(0.9)]),
        ]
    };
    let q = |legs, own, raw| scored("q", "g", Kind::NoAnswer, legs, own, raw);
    let (yes, no) = (Some(true), Some(false));
    // Either leg is enough, and a score at its bar is not above it.
    assert_eq!(
        answers(&q(Some([2.1, 0.1, 0.1]), 0.1, 0.1)),
        [yes, no, no, no]
    );
    assert_eq!(
        answers(&q(Some([0.0, 0.95, 0.1]), 0.1, 0.1)),
        [yes, no, no, no]
    );
    assert_eq!(answers(&q(Some([2.0, 0.9, 0.8]), 0.9, 0.9)), [no; 4]);
    assert_eq!(
        answers(&q(Some([0.0, 0.1, 0.81]), 0.1, 0.1)),
        [no, yes, no, no]
    );
    assert_eq!(
        answers(&q(Some([0.0, 0.1, 0.1]), 0.95, 0.1)),
        [no, no, yes, no]
    );
    assert_eq!(
        answers(&q(Some([0.0, 0.1, 0.1]), 0.1, 0.95)),
        [no, no, no, yes]
    );
    // Without recall's scores the two rules that need them say nothing.
    assert_eq!(answers(&q(None, 0.95, 0.1)), [None, None, yes, no]);
    // The two bars of `two_legs` are at half the α of the others.
    assert_eq!(Rule::TwoLegs.alpha(), (1, 20));
    for rule in [Rule::Confidence, Rule::Cosine, Rule::CosineRaw] {
        assert_eq!(rule.alpha(), (1, 10));
    }
}

/// A question for which recall gave no keyword or no vector score is a false
/// answer when it is a no-answer one and a lost answer when it is an
/// answerable one, under the two rules that use recall.
#[test]
fn a_question_without_a_leg_is_an_error_in_either_class() {
    let qs = [
        scored("n1", "g1", Kind::NoAnswer, None, 0.1, 0.1),
        scored("a1", "g2", Kind::Answerable, None, 0.95, 0.95),
    ];
    let count = |rule, bars: &[Bar]| {
        let (f, l) = errors(&qs, rule, Variant::Agreed, bars);
        (f.count, l.count)
    };
    assert_eq!(count(Rule::TwoLegs, &[bar(2.0), bar(0.9)]), (1, 1));
    assert_eq!(count(Rule::Confidence, &[bar(0.8)]), (1, 1));
    assert_eq!(count(Rule::Cosine, &[bar(0.9)]), (0, 0));
    // In a bar it counts as a score above every other.
    let bars = Rule::TwoLegs.bars(&qs, Variant::Agreed);
    assert_eq!(bars.len(), 2);
    assert!(bars.iter().all(|b| (b.n, b.without_a_score) == (1, 1)));
}

/// With too few calibration scores there is no bar, and every question is
/// refused: no false answer at all, and every answer lost. Read alone, the
/// first number would look perfect.
#[test]
fn a_bar_that_refuses_everything_loses_every_answer() {
    let bar = Bar::of(&some(&[0.1, 0.2, 0.3]), ALPHA);
    assert_eq!((bar.rank, bar.value), (None, None));
    assert!(bar.refuses(1.0));
    let qs: Vec<Scored> = (0..6)
        .map(|i| {
            let kind = if i < 3 {
                Kind::NoAnswer
            } else {
                Kind::Answerable
            };
            all_at(&format!("q{i}"), &format!("g{i}"), kind, 0.99)
        })
        .collect();
    let (false_answers, lost_answers) = errors(&qs, Rule::Cosine, Variant::Agreed, &[bar]);
    assert_eq!((false_answers.count, false_answers.of), (0, 3));
    assert_eq!((lost_answers.count, lost_answers.of), (3, 3));
    assert_ne!(
        verdict(false_answers.interval, lost_answers.interval).word,
        WORKS
    );
}

// ---------------------------------------------------------------------------
// The four counts
// ---------------------------------------------------------------------------

#[test]
fn a_dispute_is_counted_each_way_and_in_no_class_otherwise() {
    use Variant::*;
    let class = |v: Variant, kind| v.class(kind, true);
    for v in [
        Agreed,
        DisputesAsNoAnswer,
        DisputesAsAnswerable,
        AgreedStandingAlone,
    ] {
        assert_eq!(class(v, Kind::NoAnswer), Some(Class::NoAnswer));
        assert_eq!(class(v, Kind::Answerable), Some(Class::Answerable));
        assert_eq!(class(v, Kind::Partial), None);
        assert_eq!(class(v, Kind::CrossSide), None);
    }
    assert_eq!(class(Agreed, Kind::Disputed), None);
    assert_eq!(class(AgreedStandingAlone, Kind::Disputed), None);
    assert_eq!(
        class(DisputesAsNoAnswer, Kind::Disputed),
        Some(Class::NoAnswer)
    );
    assert_eq!(
        class(DisputesAsAnswerable, Kind::Disputed),
        Some(Class::Answerable)
    );
    // Only one count leaves out a question that does not stand alone.
    assert_eq!(AgreedStandingAlone.class(Kind::NoAnswer, false), None);
    assert_eq!(Agreed.class(Kind::NoAnswer, false), Some(Class::NoAnswer));
}

/// A bar of 0.5 over: no-answer 0.4 and 0.6; answerable 0.7 and 0.3;
/// disputed 0.9 and 0.2; a partial and a cross-side one that no count sees.
#[test]
fn the_errors_of_each_count_by_hand() {
    let qs = vec![
        all_at("n1", "g1", Kind::NoAnswer, 0.4),
        // bq-0088 is on the list of questions that do not stand alone.
        all_at("bq-0088", "g2", Kind::NoAnswer, 0.6),
        all_at("a1", "g3", Kind::Answerable, 0.7),
        all_at("a2", "g4", Kind::Answerable, 0.3),
        all_at("d1", "g5", Kind::Disputed, 0.9),
        all_at("d2", "g6", Kind::Disputed, 0.2),
        all_at("p1", "g7", Kind::Partial, 0.99),
        all_at("x1", "g8", Kind::CrossSide, 0.01),
    ];
    let counts = |v| {
        let (f, l) = errors(&qs, Rule::Cosine, v, &[bar(0.5)]);
        ((f.count, f.of), (l.count, l.of))
    };
    assert_eq!(counts(Variant::Agreed), ((1, 2), (1, 2)));
    // 0.9 is a false answer, 0.2 is rightly refused.
    assert_eq!(counts(Variant::DisputesAsNoAnswer), ((2, 4), (1, 2)));
    // 0.9 is rightly answered, 0.2 is a lost answer.
    assert_eq!(counts(Variant::DisputesAsAnswerable), ((1, 2), (2, 4)));
    assert_eq!(counts(Variant::AgreedStandingAlone), ((0, 1), (1, 2)));
}

// ---------------------------------------------------------------------------
// Intervals
// ---------------------------------------------------------------------------

/// Clopper-Pearson by hand where it has a closed form: 0 of n gives
/// 1 − 0.025^(1/n) above; 1 of 2 gives 1 − √0.975 and √0.975.
#[test]
fn the_exact_interval_matches_the_closed_forms() {
    let (lo, hi) = exact_interval(0, 26);
    assert!(
        lo == 0.0 && close(hi, 1.0 - 0.025_f64.powf(1.0 / 26.0)),
        "{hi}"
    );
    assert!(close(hi, 0.132_275));
    let (lo, hi) = exact_interval(26, 26);
    assert!(hi == 1.0 && close(lo, 0.867_725), "{lo}");
    let (lo, hi) = exact_interval(1, 2);
    assert!(close(lo, 1.0 - 0.975_f64.sqrt()) && close(hi, 0.975_f64.sqrt()));
    // From tables: 3 of 10 is 0.0667 to 0.6525.
    let (lo, hi) = exact_interval(3, 10);
    assert!(close(lo, 0.066_740) && close(hi, 0.652_453), "{lo} {hi}");
    assert_eq!(exact_interval(0, 0), (0.0, 1.0));
}

#[test]
fn resampling_groups_gives_the_spread_between_groups() {
    // Two groups of two, one all errors and one none: a resample is 0, 0.5
    // or 1, with chances 1/4, 1/2, 1/4, so the 95% interval is 0 to 1.
    assert_eq!(group_interval(&[(2.0, 2.0), (0.0, 2.0)]), Some((0.0, 1.0)));
    // Groups that agree give no spread.
    assert_eq!(
        group_interval(&[(1.0, 2.0), (2.0, 4.0), (3.0, 6.0)]),
        Some((0.5, 0.5))
    );
}

/// The seed and the generator are fixed, so a run can be repeated. The
/// interval for these twelve groups (11 of 45 overall) was worked out by a
/// separate program: SplitMix64 from the seed 1901742026, a group drawn as
/// the high 64 bits of `next * 12`, 10,000 resamples, the 250th and the
/// 9,750th smallest value.
#[test]
fn the_resampling_is_the_seeded_one() {
    let groups = [
        (1.0, 3.0),
        (0.0, 5.0),
        (2.0, 2.0),
        (1.0, 9.0),
        (0.0, 1.0),
        (3.0, 4.0),
        (0.0, 2.0),
        (1.0, 1.0),
        (0.0, 6.0),
        (2.0, 7.0),
        (0.0, 3.0),
        (1.0, 2.0),
    ];
    assert_eq!(blind_measure::SEED, 1_901_742_026);
    assert_eq!(blind_measure::RESAMPLES, 10_000);
    assert_eq!(group_interval(&groups), Some((4.0 / 37.0, 0.44)));
}

/// One group resampled is always itself. A zero-width interval from that
/// would say the rate is known exactly; it is not known at all.
#[test]
fn one_group_gives_no_interval_and_no_certainty() {
    assert_eq!(group_interval(&[(3.0, 3.0)]), None);
    assert_eq!(group_interval(&[]), None);
    let all_lost = Rate::of(&[("g1", true), ("g1", true), ("g1", true)]);
    assert_eq!((all_lost.count, all_lost.of), (3, 3));
    assert_eq!(all_lost.each_group, [(3, 3)]);
    assert_eq!(all_lost.from_groups, None);
    assert_eq!(all_lost.interval, (0.0, 1.0));
    // So one group can never carry an outcome, whatever it shows.
    let none_lost = Rate::of(&[("g1", false), ("g1", false)]);
    assert_eq!(none_lost.interval, (0.0, 1.0));
    assert_eq!(verdict((0.0, 0.05), all_lost.interval).word, CANNOT_SAY);
    assert_eq!(verdict((0.0, 0.05), none_lost.interval).word, CANNOT_SAY);
    assert_eq!(Rate::of(&[]).interval, (0.0, 1.0));
}

/// When no error was seen, every resample has none either. The interval
/// must still say how little 26 questions can show: up to 13%.
#[test]
fn no_error_seen_is_not_no_error() {
    let items: Vec<(String, bool)> = (0..26).map(|i| (format!("g{}", i % 12), false)).collect();
    let items: Vec<(&str, bool)> = items.iter().map(|(g, e)| (g.as_str(), *e)).collect();
    let rate = Rate::of(&items);
    assert_eq!((rate.count, rate.of, rate.each_group.len()), (0, 26, 12));
    assert_eq!(rate.from_groups, Some((0.0, 0.0)));
    assert!(close(rate.interval.1, 0.132_275), "{:?}", rate.interval);
    assert_eq!(rate.json()["interval_95"], json!([0.0, 0.1323]));
}

/// The groups are reported as sorted pairs without a name, and they are all
/// an interval is computed from: whoever reads the report can compute it
/// again, whatever the groups were called.
#[test]
fn an_interval_follows_from_the_reported_pairs() {
    // Per group (errors, questions): zebra (2, 3), mole (0, 4), ant (1, 1).
    let mut items = vec![("zebra", true), ("zebra", true), ("zebra", false)];
    items.extend([("mole", false); 4]);
    items.push(("ant", true));
    let rate = Rate::of(&items);
    let written = rate.json();
    assert_eq!(written["each_group"], json!([[0, 4], [1, 1], [2, 3]]));
    assert_eq!(written["groups"], 3);
    for name in ["zebra", "mole", "ant"] {
        assert!(!written.to_string().contains(name));
    }
    let pairs: Vec<(f64, f64)> = serde_json::from_value(written["each_group"].clone()).unwrap();
    assert_eq!(group_interval(&pairs), rate.from_groups);
    // Other names, so another order of the names: the same interval.
    let renamed: Vec<(&str, bool)> = items
        .iter()
        .map(|(g, e)| (if *g == "zebra" { "aardvark" } else { *g }, *e))
        .collect();
    assert_eq!(Rate::of(&renamed), rate);
}

// ---------------------------------------------------------------------------
// The outcome words
// ---------------------------------------------------------------------------

#[test]
fn the_outcome_words_follow_the_limits() {
    let says = |f, l| {
        let v = verdict(f, l);
        (v.word, v.failed)
    };
    // Both rates shown to be at most 0.20.
    assert_eq!(says((0.05, 0.20), (0.0, 0.132)), (WORKS, vec![]));
    // One interval reaches past the limit: not shown.
    assert_eq!(says((0.05, 0.201), (0.0, 0.132)), (CANNOT_SAY, vec![]));
    assert_eq!(says((0.05, 0.15), (0.0, 0.251)), (CANNOT_SAY, vec![]));
    // One interval wholly above its limit, whatever the other says; and
    // which one it was.
    assert_eq!(
        says((0.05, 0.15), (0.202, 0.594)),
        (DOES_NOT_WORK, vec![TOO_MANY_LOST_ANSWERS])
    );
    assert_eq!(
        says((0.21, 0.40), (0.0, 0.132)),
        (DOES_NOT_WORK, vec![TOO_MANY_FALSE_ANSWERS])
    );
    assert_eq!(
        says((0.21, 0.40), (0.202, 0.594)),
        (
            DOES_NOT_WORK,
            vec![TOO_MANY_FALSE_ANSWERS, TOO_MANY_LOST_ANSWERS]
        )
    );
    // An interval that starts at the limit is not above it.
    assert_eq!(says((0.05, 0.15), (0.20, 0.594)), (CANNOT_SAY, vec![]));

    // Four counts lead to one conclusion or to none.
    assert_eq!(conclusion(&[WORKS, WORKS, WORKS, WORKS]), WORKS);
    assert_eq!(conclusion(&[DOES_NOT_WORK; 4]), DOES_NOT_WORK);
    assert_eq!(conclusion(&[WORKS, WORKS, CANNOT_SAY, WORKS]), CANNOT_SAY);
    assert_eq!(
        conclusion(&[DOES_NOT_WORK, WORKS, DOES_NOT_WORK, DOES_NOT_WORK]),
        CANNOT_SAY
    );
    assert_eq!(conclusion(&[]), CANNOT_SAY);
}

/// When only the two dispute counts keep a rule from "works", the outcome is
/// still "cannot say", and the sentence says what the agreed ones show.
#[test]
fn the_sentence_says_when_only_the_disputes_leave_it_open() {
    let sentence = |words: [&'static str; 4]| {
        let counts: Vec<(Variant, &'static str)> = VARIANTS.into_iter().zip(words).collect();
        in_words(&counts)
    };
    // In the order of the counts: agreed, disputes as no_answer, disputes as
    // answerable, agreed standing alone.
    let open = "cannot say: on the agreed questions the rule works, and the disputes leave it open";
    assert_eq!(sentence([WORKS, CANNOT_SAY, WORKS, WORKS]), open);
    assert_eq!(sentence([WORKS, DOES_NOT_WORK, DOES_NOT_WORK, WORKS]), open);
    assert_eq!(sentence([WORKS, WORKS, WORKS, CANNOT_SAY]), CANNOT_SAY);
    assert_eq!(sentence([CANNOT_SAY; 4]), CANNOT_SAY);
    assert_eq!(sentence([WORKS; 4]), "the rule works on this slice");
    assert_eq!(
        sentence([DOES_NOT_WORK; 4]),
        "the rule does not work on this slice"
    );
    assert_eq!(in_words(&[]), CANNOT_SAY);
}

/// 20 false answers of 40, all of them in two of four groups. If the
/// questions were independent the rate would be shown to be over 0.20
/// (0.338 to 0.662); between the groups nothing is shown (0 to 1). The word
/// and the interval printed are of the wider one.
#[test]
fn the_word_is_read_from_the_wider_interval() {
    let mut qs = Vec::new();
    for i in 0..40 {
        let score = if i < 20 { 0.9 } else { 0.1 };
        qs.push(all_at(
            &format!("n{i}"),
            &format!("g{}", i / 10),
            Kind::NoAnswer,
            score,
        ));
    }
    for i in 0..30 {
        qs.push(all_at(
            &format!("a{i}"),
            &format!("h{i}"),
            Kind::Answerable,
            0.9,
        ));
    }
    let bars: BTreeMap<&'static str, Vec<Bar>> = VARIANTS
        .iter()
        .map(|v| (v.name(), vec![bar(0.5)]))
        .collect();
    let report = rule_report(Rule::Cosine, &qs, &bars, true);
    let agreed = &report["counts"]["agreed"]["bars_of_the_agreed_questions"];
    let rate = &agreed["false_answers"];
    assert_eq!(
        rate["interval_if_questions_were_independent"],
        json!([0.338, 0.662])
    );
    assert_eq!(rate["interval_95"], json!([0.0, 1.0]));
    assert_eq!(agreed["says"], CANNOT_SAY);
    assert_eq!(report["outcome"]["word"], CANNOT_SAY);

    // The same 20 errors, five in each group: now it is shown.
    for (i, q) in qs.iter_mut().take(40).enumerate() {
        *q = all_at(
            &format!("n{i}"),
            &format!("g{}", i % 4),
            Kind::NoAnswer,
            if i < 20 { 0.9 } else { 0.1 },
        );
    }
    let report = rule_report(Rule::Cosine, &qs, &bars, true);
    let agreed = &report["counts"]["agreed"]["bars_of_the_agreed_questions"];
    assert_eq!(agreed["says"], DOES_NOT_WORK);
    assert_eq!(agreed["failed"], json!([TOO_MANY_FALSE_ANSWERS]));
    assert_eq!(
        report["outcome"],
        json!({ "word": DOES_NOT_WORK, "in_words": "the rule does not work on this slice" })
    );
    // On the calibration side nothing gets a word.
    let report = rule_report(Rule::Cosine, &qs, &bars, false);
    let agreed = &report["counts"]["agreed"]["bars_of_the_agreed_questions"];
    assert_eq!(agreed["says"], Value::Null);
    assert_eq!(report["outcome"], Value::Null);
}

/// How many errors "works" allows, from the exact interval, and what that
/// makes of the 32 disputes: 23 and 5 are 28, so no rule can be shown to
/// work on this slice. Counts of the frozen slice only.
#[test]
fn works_cannot_come_out_on_the_frozen_slice() {
    for (n, most) in [
        (138, Some(18)),
        (170, Some(23)),
        (130, Some(16)),
        (26, Some(1)),
        (58, Some(5)),
        (25, Some(0)),
        (12, None),
    ] {
        assert_eq!(most_errors_that_pass(n, 0.20), most, "n = {n}");
    }
    let mut set = blind::load(&blind_dir()).unwrap();
    let limit = limit_of_the_slice(&set).expect("the slice has this limit");
    for part in [
        "\"Works\" cannot come out",
        "Each of the 32 disputed questions",
        "at most 23 false answers in 170",
        "5 lost answers in 58, 28 together",
        "can show that a rule fails, or leave it open",
    ] {
        assert!(limit.contains(part), "{part:?} is not in {limit}");
    }
    // With every dispute settled as no_answer there would be none.
    for q in &mut set.both_sides {
        if q.kind == Kind::Disputed {
            q.kind = Kind::NoAnswer;
        }
    }
    assert_eq!(limit_of_the_slice(&set), None);
    // With too few questions there is another.
    set.both_sides.retain(|q| q.kind != Kind::Answerable);
    let limit = limit_of_the_slice(&set).unwrap();
    assert!(limit.contains("0 answerable questions"), "{limit}");
}

// ---------------------------------------------------------------------------
// The size check
// ---------------------------------------------------------------------------

/// The closed form against every way to draw 3 of 6 concepts, and at the
/// sizes of the slice: with one concept above the bar it is 65 of 96.
#[test]
fn the_size_check_is_the_mean_over_every_draw() {
    for above in 0..=6 {
        let draws: Vec<u32> = (0..64_u32).filter(|d| d.count_ones() == 3).collect();
        let hit = draws
            .iter()
            .filter(|d| *d & ((1 << above) - 1) != 0)
            .count();
        let want = hit as f64 / draws.len() as f64;
        let got = stays_above(6, 3, above);
        assert!((got - want).abs() < 1e-12, "{above}: {got} and {want}");
    }
    assert!((stays_above(96, 65, 1) - 65.0 / 96.0).abs() < 1e-12);
    assert_eq!(stays_above(96, 65, 0), 0.0);
    assert_eq!(stays_above(96, 65, 32), 1.0);
    assert_eq!(stays_above(96, 65, 96), 1.0);
}

// ---------------------------------------------------------------------------
// What stops a run, and what is shown beside the rules
// ---------------------------------------------------------------------------

#[test]
fn a_score_that_is_no_number_or_two_cosines_apart_stop_the_run() {
    let q = |id: &str, legs, own| scored(id, "g", Kind::NoAnswer, legs, own, 0.1);
    let fine = q("q1", Some([1.0, 0.5, 0.3]), 0.500_009);
    let gap = check_scores(std::slice::from_ref(&fine)).unwrap();
    assert!((gap - 0.000_009).abs() < 1e-12);
    for broken in [
        q("q2", Some([f64::NAN, 0.5, 0.3]), 0.5),
        q("q2", Some([1.0, 0.5, f64::INFINITY]), 0.5),
        q("q2", Some([1.0, 0.5, 0.3]), f64::NAN),
    ] {
        let e = check_scores(&[fine.clone(), broken]).unwrap_err();
        assert_eq!(e, "q2: a score is not a finite number");
    }
    let apart = [
        fine.clone(),
        q("q3", Some([1.0, 0.500_02, 0.3]), 0.5),
        q("q4", Some([1.0, 0.7, 0.3]), 0.5),
    ];
    let e = check_scores(&apart).unwrap_err();
    assert!(e.contains("2 questions, the first of them q3"), "{e}");
    // The refusal shows no score, and a question without a leg has none to
    // compare.
    assert!(!e.contains("0.5") && !e.contains("0.7"), "{e}");
    assert_eq!(check_scores(&[q("q5", None, 0.5)]), Ok(0.0));
}

/// Nearest-rank quantiles, each score and each kind apart: of 10 values the
/// 1st, the 5th, the 9th and the 10th.
#[test]
fn the_quantiles_are_of_the_score_and_the_kind_they_name() {
    let mut qs = Vec::new();
    for (kind, base) in [
        (Kind::NoAnswer, 0.10),
        (Kind::Answerable, 0.30),
        (Kind::Disputed, 0.50),
    ] {
        for i in 1..=10 {
            let x = base + f64::from(i) * 0.01;
            let legs = Some([x + 5.0, x, x + 0.2]);
            qs.push(scored(&format!("q{i}"), "g", kind, legs, x + 0.1, x + 0.3));
        }
    }
    let got = score_quantiles(&qs);
    let of = |base: f64| {
        let at = |i: f64| ((base + i * 0.01) * 1e4).round() / 1e4;
        json!({ "n": 10, "min": at(1.0), "p10": at(1.0), "p50": at(5.0), "p90": at(9.0),
                "max": at(10.0) })
    };
    for (score, shift) in [
        ("bm25", 5.0),
        ("confidence", 0.2),
        ("cosine_self", 0.1),
        ("cosine_raw", 0.3),
    ] {
        for (kind, base) in [("no_answer", 0.1), ("answerable", 0.3), ("disputed", 0.5)] {
            assert_eq!(got[score][kind], of(base + shift), "{score}, {kind}");
        }
    }
}

/// Six concepts; the places of the relevant ones by hand. In `self` the
/// order is c1 to c6; in `raw` it is c6 to c1, except that c2 and c3 tie and
/// the lower id goes first.
#[test]
fn retrieval_by_hand() {
    let ids = ["c1", "c2", "c3", "c4", "c5", "c6"];
    let own: Vec<(f64, String)> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (0.9 - i as f64 * 0.1, id.to_string()))
        .collect();
    let raw: Vec<(f64, String)> = [0.1, 0.3, 0.3, 0.4, 0.5, 0.6]
        .into_iter()
        .zip(ids)
        .rev()
        .map(|(c, id)| (c, id.to_string()))
        .collect();
    let q = |id: &str, both: &[&str], either: &[&str]| {
        let set = |ids: &[&str]| ids.iter().map(|c| c.to_string()).collect();
        Scored {
            own: Found::new(own.clone()),
            raw: Found::new(raw.clone()),
            both: set(both),
            either: set(either),
            ..all_at(id, id, Kind::Answerable, 0.5)
        }
    };
    let qs = [
        q("a1", &["c1"], &["c1", "c6"]),
        q("a2", &["c4", "c3"], &["c4", "c3"]),
        q("a3", &["c6"], &["c6"]),
        // The labellers agree that it is answered, and on no concept.
        q("a4", &[], &["c2"]),
        // Does not stand alone.
        q("bq-0088", &["c1"], &["c1"]),
        all_at("n1", "g", Kind::NoAnswer, 0.5),
    ];
    let got = retrieval_report(&qs).unwrap();
    let numbers = |framing: &str, count: &str, relevant: &str| {
        let r = &got[framing][count][relevant];
        (
            r["questions"].as_u64().unwrap(),
            r["without_a_relevant_concept"].as_u64().unwrap(),
            pair(&r["hit@1"]),
            pair(&r["hit@5"]),
            r["mrr"]["value"].as_f64().unwrap(),
        )
    };
    let (both, either) = ("concepts_both_graded_2", "concepts_either_graded_2");
    // self: places 1, 3, 6, none, 1.
    assert_eq!(
        numbers("self", "agreed", both),
        (4, 1, (2, 4), (3, 4), 0.625)
    );
    assert_eq!(
        numbers("self", "agreed_standing_alone", both),
        (3, 1, (1, 3), (2, 3), 0.5)
    );
    // Places 1, 3, 6, 2, 1: the mean of 1, 1/3, 1/6, 1/2 and 1 is 0.6.
    assert_eq!(
        numbers("self", "agreed", either),
        (5, 0, (2, 5), (4, 5), 0.6)
    );
    // raw: c6, c5, c4, c2, c3, c1, so places 6, 3, 1, none, 6: the mean of
    // 1/6, 1/3, 1 and 1/6 is 0.4167.
    assert_eq!(
        numbers("raw", "agreed", both),
        (4, 1, (1, 4), (2, 4), 0.4167)
    );
    // Places 1, 3, 1, 4, 6: c2 is fourth and not fifth.
    assert_eq!(
        numbers("raw", "agreed", either),
        (5, 0, (2, 5), (4, 5), 0.55)
    );
    // The interval of the MRR follows from its groups' pairs too, here the
    // reciprocal places 1/6, 1/3, 1 and 1.
    let mrr = &got["self"]["agreed"][both]["mrr"];
    let pairs: Vec<(f64, f64)> = serde_json::from_value(mrr["each_group"].clone()).unwrap();
    let thirds: Vec<f64> = pairs.iter().map(|p| (p.0 * 6.0).round()).collect();
    assert_eq!(thirds, [1.0, 2.0, 6.0, 6.0]);
    let (lo, hi) = group_interval(&pairs).unwrap();
    let written = &mrr["interval_from_resampling_groups"];
    assert!((written[0].as_f64().unwrap() - lo).abs() < 1e-4);
    assert!((written[1].as_f64().unwrap() - hi).abs() < 1e-4);
    // A relevant concept that is not on the side is a damaged slice.
    let e = retrieval_report(&[q("a9", &["c9"], &["c9"])]).unwrap_err();
    assert!(e.starts_with("a9: "), "{e}");
}

/// Every rule gets the bars of every count from the no-answer questions of
/// that count.
#[test]
fn the_bars_of_every_rule_and_count() {
    let mut qs: Vec<Scored> = (1..=19)
        .map(|i| {
            let x = f64::from(i) * 0.01;
            let id = if i == 19 {
                "bq-0088".into()
            } else {
                format!("n{i}")
            };
            scored(
                &id,
                "g",
                Kind::NoAnswer,
                Some([x + 5.0, x, x + 0.2]),
                x + 0.1,
                x + 0.3,
            )
        })
        .collect();
    qs.push(scored("d", "g", Kind::Disputed, Some([9.0; 3]), 9.0, 9.0));
    qs.push(scored(
        "a",
        "g",
        Kind::Answerable,
        Some([99.0; 3]),
        99.0,
        99.0,
    ));
    let bars = bars_of(&qs);
    let got = |rule: &str, count: &str| -> Vec<Option<f64>> {
        let values = bars[rule][count].iter().map(|b| b.value);
        values.map(|v| v.map(|v| (v * 1e4).round() / 1e4)).collect()
    };
    // 19 questions: the 19th at 0.05 and the 18th at 0.10.
    for count in ["agreed", "disputes_as_answerable"] {
        assert_eq!(got("two_legs", count), [Some(5.19), Some(0.19)]);
        assert_eq!(got("confidence", count), [Some(0.38)]);
        assert_eq!(got("cosine", count), [Some(0.28)]);
        assert_eq!(got("cosine_raw", count), [Some(0.48)]);
    }
    // 20: the 20th, which is the dispute, and the 19th.
    assert_eq!(got("two_legs", "disputes_as_no_answer"), [Some(9.0); 2]);
    assert_eq!(got("confidence", "disputes_as_no_answer"), [Some(0.39)]);
    // 18: none, and the 18th.
    assert_eq!(got("two_legs", "agreed_standing_alone"), [None; 2]);
    assert_eq!(got("cosine", "agreed_standing_alone"), [Some(0.28)]);
}

fn pair(rate: &Value) -> (u64, u64) {
    (
        rate["count"].as_u64().unwrap(),
        rate["of"].as_u64().unwrap(),
    )
}

/// What is read from one recall.
#[test]
fn a_recall_is_read_as_it_stands() {
    let recalled = |top_legs: Value, confidence: Value| -> lambo::RecallResult {
        let mut result = json!({ "hits": [], "context": "", "warnings": [], "top_legs": top_legs });
        if !confidence.is_null() {
            result["confidence"] = confidence;
        }
        serde_json::from_value(result).unwrap()
    };
    let noisy_or = json!({ "value": 0.4, "basis": "noisy-or-v0", "provisional": true });
    let both = json!({ "bm25": 1.5, "vector_cosine": 0.6, "exact_name_match": false });
    let got = blind_recall::read("q1", &recalled(both.clone(), noisy_or.clone())).unwrap();
    assert_eq!(
        got.legs,
        Some(Legs {
            bm25: 1.5,
            vector_cosine: 0.6,
            confidence: 0.4
        })
    );
    assert!(!got.only_one_leg && !got.exact_name);
    // Neither leg ran: a dependency question answered by its edges.
    let got = blind_recall::read("q1", &recalled(json!({}), Value::Null)).unwrap();
    assert_eq!((got.legs, got.only_one_leg), (None, false));
    // One leg without the other is no score either, and is counted apart.
    let keyword = json!({ "value": 0.2, "basis": "keyword-only-v0", "provisional": true });
    let got = blind_recall::read("q1", &recalled(json!({ "bm25": 1.5 }), keyword.clone())).unwrap();
    assert_eq!((got.legs, got.only_one_leg), (None, true));
    let got = blind_recall::read(
        "q1",
        &recalled(json!({ "vector_cosine": 0.5 }), Value::Null),
    );
    assert_eq!(got.map(|r| (r.legs, r.only_one_leg)), Ok((None, true)));
    // Both legs without the confidence, or with another formula's.
    let e = blind_recall::read("q1", &recalled(both.clone(), Value::Null)).unwrap_err();
    assert!(e.starts_with("q1: recall gave no confidence"), "{e}");
    let e = blind_recall::read("q1", &recalled(both, keyword)).unwrap_err();
    assert!(e.contains("keyword-only-v0, not noisy-or-v0"), "{e}");
    let named = json!({ "bm25": 0.0, "vector_cosine": 0.6, "exact_name_match": true });
    assert!(
        blind_recall::read("q1", &recalled(named, noisy_or))
            .unwrap()
            .exact_name
    );
}

// ---------------------------------------------------------------------------
// The frozen slice: ids, sides, kinds and bytes only
// ---------------------------------------------------------------------------

/// The list in the code is the table in PROTOCOL.md section 11, id for id,
/// and its counts by side and kind are the table's.
#[test]
fn the_questions_that_do_not_stand_alone_are_the_protocols() {
    let protocol = std::fs::read_to_string(blind_dir().join("PROTOCOL.md")).unwrap();
    let table: Vec<&str> = protocol
        .lines()
        .skip_while(|l| !l.starts_with("| Kind | Calibration | Evaluation |"))
        .take_while(|l| !l.starts_with("| All |"))
        .collect();
    assert_eq!(table.len(), 7, "a header, a rule and five kinds");
    let mut listed = BTreeSet::new();
    for line in &table {
        for (at, _) in line.match_indices("`bq-") {
            listed.insert(&line[at + 1..at + 8]);
        }
    }
    let ours: BTreeSet<&str> = NOT_STANDALONE.into_iter().collect();
    assert_eq!(ours.len(), 20);
    assert_eq!(listed, ours);

    let set = blind::load(&blind_dir()).unwrap();
    let mut counts: BTreeMap<(Side, Kind), usize> = BTreeMap::new();
    for q in set
        .both_sides
        .iter()
        .filter(|q| ours.contains(q.id.as_str()))
    {
        *counts.entry((q.side, q.kind)).or_default() += 1;
    }
    let want = [
        ((Side::Calibration, Kind::NoAnswer), 1),
        ((Side::Calibration, Kind::Partial), 1),
        ((Side::Calibration, Kind::Disputed), 1),
        ((Side::Calibration, Kind::CrossSide), 1),
        ((Side::Evaluation, Kind::NoAnswer), 8),
        ((Side::Evaluation, Kind::Answerable), 1),
        ((Side::Evaluation, Kind::Partial), 3),
        ((Side::Evaluation, Kind::Disputed), 2),
        ((Side::Evaluation, Kind::CrossSide), 2),
    ];
    assert_eq!(counts, BTreeMap::from(want));
}

/// What a run on one side would embed, on the frozen slice: that side's
/// concepts, and its questions that some count puts in a class. Nothing is
/// embedded here.
#[test]
fn one_side_of_the_frozen_slice_holds_nothing_of_the_other() {
    let set = blind::load(&blind_dir()).unwrap();
    for (side, concepts, questions) in [
        (Side::Calibration, 65, 124 + 12 + 12),
        (Side::Evaluation, 96, 138 + 26 + 32),
    ] {
        let view = side_view(&set, side);
        assert_eq!(view.concepts.len(), concepts, "{side:?}");
        assert_eq!(view.questions.len(), questions, "{side:?}");
        assert!(view.concepts.iter().all(|c| c.side == side));
        assert!(view.questions.iter().all(|q| q.side == side));
        assert!(view
            .questions
            .iter()
            .all(|q| !matches!(q.kind, Kind::Partial | Kind::CrossSide)));
    }
}

/// A copy of the frozen slice in a fresh directory, as bytes.
fn copy_of_the_slice(name: &str) -> TempDir {
    let to = TempDir::new(name);
    for entry in std::fs::read_dir(blind_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.0.join(entry.file_name())).unwrap();
    }
    to
}

/// A slice edited after the freeze is refused, also when the edit leaves
/// every file well formed: one space after the last byte of `corpus.json`.
#[test]
fn a_slice_that_is_not_the_frozen_one_is_refused() {
    let (set, manifest_sha256) = blind::load_frozen(&blind_dir()).expect("the frozen slice loads");
    assert_eq!(manifest_sha256.len(), 64);
    assert_eq!(
        blind::file_faults(&blind_dir(), &set.manifest),
        Vec::<String>::new()
    );

    let dir = copy_of_the_slice("edited");
    assert!(
        blind::load_frozen(&dir.0).is_ok(),
        "an exact copy is the slice"
    );
    let corpus = dir.0.join("corpus.json");
    let mut bytes = std::fs::read(&corpus).unwrap();
    bytes.push(b' ');
    std::fs::write(&corpus, bytes).unwrap();
    let refused = blind::load_frozen(&dir.0).expect_err("an edited file");
    assert!(refused.contains("is not the frozen slice"), "{refused}");
    assert!(refused.contains("corpus.json: its SHA-256 is"), "{refused}");
    assert!(!refused.contains("queries.json"), "{refused}");
    // The program's own way in refuses it too.
    let args = parsed(&["--set", "blind"]).unwrap();
    let refused = cli::prepare_blind(&args, &dir.0).err().expect("refused");
    assert!(refused.contains("is not the frozen slice"), "{refused}");

    // A file the measurement reads must have a frozen hash to be held to.
    let mut manifest = set.manifest.clone();
    manifest.sha256.remove("queries.json");
    let faults = blind::file_faults(&blind_dir(), &manifest);
    assert_eq!(faults, ["queries.json: the manifest holds no hash for it"]);

    // A file the manifest names and the directory lacks.
    let dir = copy_of_the_slice("short");
    std::fs::remove_file(dir.0.join("agreement.json")).unwrap();
    let faults = blind::file_faults(&dir.0, &set.manifest);
    assert!(
        faults.len() == 1 && faults[0].starts_with("agreement.json: "),
        "{faults:?}"
    );
}

// ---------------------------------------------------------------------------
// The flags, and the files a run is given
// ---------------------------------------------------------------------------

fn parsed(args: &[&str]) -> Result<cli::Args, String> {
    cli::parse(args.iter().map(|a| a.to_string())).map(|a| a.expect("not a call for help"))
}

#[test]
fn the_flags_choose_the_side() {
    let calibration = parsed(&["--set", "blind", "--out", "c.json", "--detail", "d.json"]).unwrap();
    assert!(calibration.blind && !calibration.evaluation);
    assert_eq!(calibration.side(), Side::Calibration);
    let evaluation = parsed(&[
        "--set",
        "blind",
        "--evaluation",
        "--bars",
        "c.json",
        "--out",
        "e.json",
    ])
    .unwrap();
    assert_eq!(evaluation.side(), Side::Evaluation);
    assert_eq!(evaluation.bars.as_deref(), Some(Path::new("c.json")));
    assert_eq!(evaluation.out.as_deref(), Some(Path::new("e.json")));
    assert_eq!(cli::parse(["--help".to_string()]), Ok(None));
    // v0 as it was.
    let v0 = parsed(&["--allow-fixture", "--cache", "v.jsonl", "--detail", "d"]).unwrap();
    assert!(!v0.blind && v0.allow_fixture);
}

#[test]
fn flags_that_do_not_go_together_are_refused() {
    let evaluation = [
        "--set",
        "blind",
        "--evaluation",
        "--bars",
        "c",
        "--out",
        "e",
    ];
    let with = |more: &[&'static str]| [&evaluation[..], more].concat();
    for (args, why) in [
        (vec!["--evaluation"], "belong to --set blind"),
        (vec!["--bars", "c"], "belong to --set blind"),
        (vec!["--set", "blind", "--cache", "v"], "keeps no vector"),
        (vec!["--set", "blind", "--export-only"], "has no export"),
        (
            vec!["--set", "blind", "--allow-fixture"],
            "no fixture embedder",
        ),
        (vec!["--set", "blind", "--bars", "c"], "--bars together"),
        (
            vec!["--set", "blind", "--evaluation", "--out", "e"],
            "--bars together",
        ),
        (
            vec!["--set", "blind", "--evaluation", "--bars", "c"],
            "--evaluation needs --out",
        ),
        (with(&["--detail", "d"]), "does not give"),
        (with(&["--cache", "v"]), "keeps no vector"),
        (
            vec!["--export-only", "--detail", "d"],
            "--export-only skips",
        ),
        (vec!["--set", "other"], "unknown set"),
        (vec!["--sett"], "unknown argument"),
        (vec!["--out"], "usage"),
    ] {
        let e = parsed(&args).expect_err("refused");
        assert!(e.contains(why), "{args:?}: {e}");
    }
}

/// `--out` in a new folder, and never over a file that is there. Every
/// refusal comes from `prepare_blind`, which is called before an embedder is
/// built, and leaves no file behind.
#[test]
fn the_report_has_a_new_file_to_go_to_before_anything_runs() {
    let dir = TempDir::new("out");
    let bars = dir.0.join("calibration.json");
    std::fs::write(&bars, "{\"side\": \"calibration\"}").unwrap();
    let out = dir.0.join("runs/new/evaluation.json");
    let prepare = |bars: &Path, out: &Path| {
        let (bars, out) = (bars.to_str().unwrap(), out.to_str().unwrap());
        let evaluation = [
            "--set",
            "blind",
            "--evaluation",
            "--bars",
            bars,
            "--out",
            out,
        ];
        cli::prepare_blind(&parsed(&evaluation).unwrap(), &blind_dir())
    };
    let given = prepare(&bars, &out).unwrap();
    assert_eq!(given.side, Side::Evaluation);
    assert_eq!(given.calibration, Some(json!({ "side": "calibration" })));
    assert_eq!(
        given.manifest_sha256,
        "12c6769a9ba5510044499a1baa4dd8691f4dbb2c1d4cc351867b48117776f956"
    );
    assert!(out.parent().unwrap().is_dir() && !out.exists());

    // The file first, and then the same text on the terminal.
    let mut printed = Vec::new();
    cli::deliver("{\"a\": 1}", given.out.as_ref(), &mut printed).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"{\"a\": 1}\n");
    assert_eq!(printed, b"{\"a\": 1}\n");

    // The file is there now: a second run is refused before it starts, and
    // the first result stays as it is.
    let e = prepare(&bars, &out).err().expect("refused");
    assert!(e.contains("replaces no file"), "{e}");
    // The same if another file took the place while the run went on. The
    // report is still printed.
    let mut printed = Vec::new();
    let e = cli::deliver("{\"a\": 2}", given.out.as_ref(), &mut printed).unwrap_err();
    assert!(e.contains("could not be written"), "{e}");
    assert_eq!(printed, b"{\"a\": 2}\n");
    assert_eq!(std::fs::read(&out).unwrap(), b"{\"a\": 1}\n");

    // No folder can be made under a file; no bars, or none that are JSON.
    assert!(prepare(&bars, &bars.join("under/a.json")).is_err());
    let next = dir.0.join("next.json");
    assert!(prepare(&dir.0.join("none.json"), &next).is_err());
    std::fs::write(&bars, "not json").unwrap();
    assert!(prepare(&bars, &next).is_err());
    assert!(!next.exists());
}

/// The report is in its file before it is printed, so a terminal that is
/// gone does not lose it.
#[test]
fn a_report_that_cannot_be_printed_is_in_its_file() {
    struct Gone(PathBuf);
    impl std::io::Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            assert!(self.0.exists(), "printed before it was written");
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let dir = TempDir::new("gone");
    let path = dir.0.join("report.json");
    let file = cli::NewFile::at(&path).unwrap();
    let e = cli::deliver("{}", Some(&file), &mut Gone(path.clone())).unwrap_err();
    assert!(e.contains("could not be printed"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), b"{}\n");
}

// ---------------------------------------------------------------------------
// A made-up slice, measured end to end
// ---------------------------------------------------------------------------

/// These open the scratch session, which is SQLite.
#[cfg(feature = "store-sqlite")]
mod measured {
    use super::*;

    use std::sync::{Arc, Mutex};

    use blind::{BlindSet, Concept, ConceptKind, Label, LabelFile, Query};
    use blind_measure::{
        run, About, Measured, Setup, IN_SAMPLE_WEAKNESS, NOT_STANDALONE_WEAKNESS, RULES,
        STANDING_RULES_WEAKNESS, STORE_SIZE_WEAKNESS,
    };
    use lambo::{embed::EmbedError, Embedder, EmbeddingContract};

    const DIM: usize = 1024;

    /// What the made-up embedder does that it should not.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fault {
        None,
        /// This question fails to embed the second time, which is recall's.
        RecallCannotEmbed(&'static str),
        /// This question has another vector the second time.
        RecallSeesAnother(&'static str),
        /// This question's vector holds a number that is none.
        NotANumber(&'static str),
        /// This question's vector is of another width.
        TooShort(&'static str),
    }

    /// An embedder for made-up texts, which end in `[self raw]`. A question's
    /// vector has the first cosine to the concept `[x]` framed as a derive
    /// stores it and the second to its bare text; the two are apart, so a mix
    /// of the framings shows. Every other concept has directions of its own,
    /// except `[near]` and `[close]`, whose framed vectors are at cosine 0.999
    /// and 0.95 to that of `[x]`. A question asked in the role of a concept gets a vector that is
    /// at cosine 0 to every concept. Any other text, such as a probe of the
    /// session's own, gets one too.
    ///
    /// It records what it is asked for, by role.
    struct Table {
        fault: Fault,
        docs: Mutex<Vec<String>>,
        queries: Mutex<Vec<String>>,
    }

    impl Table {
        fn new() -> Arc<Table> {
            Table::with(Fault::None)
        }

        fn with(fault: Fault) -> Arc<Table> {
            Arc::new(Table {
                fault,
                docs: Mutex::new(Vec::new()),
                queries: Mutex::new(Vec::new()),
            })
        }

        fn asked(&self) -> (Vec<String>, Vec<String>) {
            let (docs, queries) = (self.docs.lock().unwrap(), self.queries.lock().unwrap());
            (docs.clone(), queries.clone())
        }
    }

    /// A vector with these parts on these axes, and what is missing to
    /// length 1 on the last axis.
    fn on(parts: &[(usize, f32)]) -> Vec<f32> {
        let mut v = vec![0.0; DIM];
        for (axis, part) in parts {
            v[*axis] = *part;
        }
        let rest: f32 = 1.0 - parts.iter().map(|(_, p)| p * p).sum::<f32>();
        v[DIM - 1] = rest.max(0.0).sqrt();
        v
    }

    fn spec(text: &str) -> Option<&str> {
        text.strip_suffix(']')?.rsplit_once('[').map(|(_, s)| s)
    }

    const X_RAW: usize = 0;
    const X_SELF: usize = 1;

    #[async_trait::async_trait]
    impl Embedder for Table {
        fn dimensions(&self) -> usize {
            DIM
        }

        async fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
            self.docs.lock().unwrap().push(text.to_string());
            let framed = text.contains(" — ");
            // An axis of its own, by the text.
            let own = 10 + text.bytes().map(usize::from).sum::<usize>() % 1_000;
            Ok(match spec(text) {
                Some("x") if framed => on(&[(X_SELF, 1.0)]),
                Some("x") => on(&[(X_RAW, 1.0)]),
                Some(s @ ("near" | "close")) if framed => {
                    let c: f32 = if s == "near" { 0.999 } else { 0.95 };
                    on(&[(X_SELF, c), (own, (1.0 - c * c).sqrt())])
                }
                _ => on(&[(own, 1.0)]),
            })
        }

        async fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
            let before = {
                let mut queries = self.queries.lock().unwrap();
                queries.push(text.to_string());
                queries.iter().filter(|q| *q == text).count() - 1
            };
            let Some((own, raw)) = spec(text).and_then(|s| s.split_once(' ')) else {
                return Ok(on(&[(DIM - 2, 1.0)]));
            };
            let (own, raw): (f32, f32) = (own.parse().unwrap(), raw.parse().unwrap());
            let v = on(&[(X_SELF, own), (X_RAW, raw)]);
            Ok(match self.fault {
                Fault::RecallCannotEmbed(q) if text.contains(q) && before > 0 => {
                    return Err(EmbedError::Unavailable("made up".into()));
                }
                Fault::RecallSeesAnother(q) if text.contains(q) && before > 0 => {
                    on(&[(X_SELF, own - 0.001), (X_RAW, raw)])
                }
                Fault::NotANumber(q) if text.contains(q) => vec![f32::NAN; DIM],
                Fault::TooShort(q) if text.contains(q) => v[..DIM - 1].to_vec(),
                _ => v,
            })
        }
    }

    fn contract() -> EmbeddingContract {
        // Recall has a null median for the reference BGE-M3 contract, and so
        // a confidence. The vectors are this file's.
        EmbeddingContract {
            kind: "candle".into(),
            model: Some("BAAI/bge-m3@made-up".into()),
            dim: DIM,
        }
    }

    struct Made {
        set: BlindSet,
    }

    impl Made {
        fn new() -> Made {
            let manifest = serde_json::from_value(json!({
                "audit": "model labels, not audited",
                "labellers": {
                    "a": { "model": "labeller-one", "family": "Claude" },
                    "b": { "model": "labeller-two", "family": "Claude" },
                },
                "writer": { "model": "writer-one" },
                "questions": 0,
                "counts": {},
                "sha256": {},
            }))
            .unwrap();
            let labels = |labeller: &str| LabelFile {
                labeller: labeller.into(),
                labels: Vec::new(),
            };
            Made {
                set: BlindSet {
                    groups: Vec::new(),
                    corpus: Vec::new(),
                    both_sides: Vec::new(),
                    a: labels("labeller-one"),
                    b: labels("labeller-two"),
                    manifest,
                },
            }
        }

        fn concept(&mut self, side: Side, id: &str, kind: ConceptKind, text: &str) {
            self.set.corpus.push(Concept {
                id: id.into(),
                group: "g-corpus".into(),
                side,
                kind,
                text: text.into(),
                source: blind::Source::Url {
                    url: "https://example.invalid/1".into(),
                },
                source_date: "2026-12-01".into(),
            });
        }

        /// A question in the group `g-<group>` with its two cosines and the
        /// words it shares with the concept `[x]`.
        fn question(
            &mut self,
            side: Side,
            id: &str,
            group: &str,
            kind: Kind,
            cosines: (f64, f64),
            words: &str,
        ) {
            let (own, raw) = cosines;
            self.set.both_sides.push(Query {
                id: id.into(),
                group: format!("g-{group}"),
                side,
                issue: 1,
                batch: 1,
                query: format!("asking {id} {words} [{own:.2} {raw:.3}]"),
                kind,
            });
            self.labels(id, &[], &[]);
        }

        /// The concepts each labeller graded 2.
        fn labels(&mut self, id: &str, a: &[&str], b: &[&str]) {
            for (file, answers) in [(&mut self.set.a, a), (&mut self.set.b, b)] {
                file.labels.retain(|l| l.query != id);
                file.labels.push(Label {
                    query: id.into(),
                    answers: answers.iter().map(|c| c.to_string()).collect(),
                    helps: Vec::new(),
                });
            }
        }
    }

    /// The made-up slice.
    ///
    /// Calibration, 2 concepts: 19 no-answer questions with cosines 0.05,
    /// 0.10, ... 0.95 to the framed concept `x`, and 0.285 down to 0.015 to
    /// the bare one. The 18th smallest is 0.90 framed and 0.27 bare; the 19th
    /// framed is 0.95. The last is `bq-0088`, which does not stand alone.
    /// The seventh shares two words with `x` and no other shares any, so the
    /// BM25 bar is two words' worth. Two answerable ones, 0.97 (answered)
    /// and 0.50 (lost); one disputed, 0.99.
    ///
    /// Evaluation, 4 concepts: `x`, one near it at 0.999, one near it at
    /// 0.95, and one far. 12 no-answer questions, 7 answerable ones and 2
    /// disputed ones; what each rule makes of them is in
    /// [`the_evaluation_side_by_hand`].
    fn made_up() -> BlindSet {
        use ConceptKind::*;
        use Kind::*;
        use Side::*;
        let mut m = Made::new();
        m.concept(Calibration, "c-x", Decision, "cedar harbor lantern [x]");
        m.concept(Calibration, "c-z", Action, "willow tunnel marble [z]");
        for i in 1..=19 {
            let id = match i {
                19 => "bq-0088".to_string(),
                _ => format!("cn-{i:02}"),
            };
            let cosines = (f64::from(i) * 0.05, f64::from(20 - i) * 0.015);
            let words = if i == 7 { "cedar harbor" } else { "" };
            m.question(
                Calibration,
                &id,
                &format!("cn-{}", i % 5),
                NoAnswer,
                cosines,
                words,
            );
        }
        // Both name c-x: found in the first place.
        m.question(Calibration, "ca-1", "ca-1", Answerable, (0.97, 0.2), "");
        m.labels("ca-1", &["c-x"], &["c-x"]);
        // Both name c-z, which is second; one also names c-x, which is first.
        m.question(Calibration, "ca-2", "ca-2", Answerable, (0.50, 0.2), "");
        m.labels("ca-2", &["c-z"], &["c-z", "c-x"]);
        m.question(Calibration, "cd-1", "cd-1", Disputed, (0.99, 0.1), "");
        m.question(Calibration, "cp-1", "cp-1", Partial, (0.98, 0.1), "");
        m.question(Calibration, "cx-1", "cx-1", CrossSide, (0.98, 0.1), "");

        m.concept(Evaluation, "e-x", Constraint, "copper meadow saddle [x]");
        m.concept(
            Evaluation,
            "e-near",
            Observation,
            "timber valley ribbon [near]",
        );
        m.concept(
            Evaluation,
            "e-close",
            Action,
            "quarry pebble anchor [close]",
        );
        m.concept(Evaluation, "e-far", Decision, "velvet canyon beacon [far]");
        for (i, (own, raw, words)) in [
            (0.10, 0.28, "copper meadow saddle"),
            (0.20, 0.28, "copper meadow"),
            (0.30, 0.28, ""),
            (0.40, 0.28, ""),
            (0.50, 0.28, ""),
            (0.60, 0.10, ""),
            (0.70, 0.10, ""),
            (0.80, 0.10, ""),
            (0.85, 0.10, ""),
            (0.88, 0.10, "copper meadow saddle"),
            (0.93, 0.10, ""),
            (0.96, 0.10, ""),
        ]
        .into_iter()
        .enumerate()
        {
            let (id, group) = (format!("en-{i:02}"), format!("en-{}", i % 4));
            m.question(Evaluation, &id, &group, NoAnswer, (own, raw), words);
        }
        for (i, (own, raw, words)) in [
            (0.97, 0.10, ""),
            (0.92, 0.28, ""),
            // Exactly the calibration question at the bar of `cosine`.
            (0.90, 0.030, ""),
            (0.30, 0.28, "copper meadow saddle"),
            (0.10, 0.28, ""),
            (0.89, 0.28, "copper meadow saddle"),
            (0.20, 0.28, "copper meadow"),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("ea-{i}");
            m.question(Evaluation, &id, &id, Answerable, (own, raw), words);
            m.labels(&id, &["e-x"], &["e-x"]);
        }
        m.question(Evaluation, "ed-1", "ed-1", Disputed, (0.10, 0.1), "");
        m.question(Evaluation, "ed-2", "ed-2", Disputed, (0.98, 0.1), "");
        m.question(Evaluation, "ep-1", "ep-1", Partial, (0.98, 0.1), "");
        m.set
    }

    fn described() -> Value {
        json!({ "kind": "Table", "identity": "made up" })
    }

    /// One run over `set`, with its scratch session in `scratch`.
    async fn measure_in(
        scratch: &Path,
        set: &BlindSet,
        side: Side,
        table: Arc<Table>,
        calibration: Option<&Value>,
    ) -> Result<Measured, String> {
        run(Setup {
            set,
            side,
            embedder: table,
            contract: &contract(),
            about: About {
                embedder: &described(),
                manifest_sha256: "m-1",
                program_sha256: "p-1",
            },
            calibration,
            scratch_in: scratch,
        })
        .await
    }

    /// The same, in a scratch folder of its own that must be empty after the
    /// run, whether or not the run gave a result.
    async fn measure(
        set: &BlindSet,
        side: Side,
        table: Arc<Table>,
        calibration: Option<&Value>,
    ) -> Result<Measured, String> {
        let scratch = TempDir::new("scratch");
        let out = measure_in(&scratch.0, set, side, table, calibration).await;
        assert_eq!(names_in(&scratch.0), Vec::<String>::new());
        out
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(dir).unwrap();
        entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// The report of the calibration side, as it is when it was written to a
    /// file and read again.
    async fn calibration_report(set: &BlindSet) -> Value {
        let measured = measure(set, Side::Calibration, Table::new(), None).await;
        let report = measured.expect("the calibration side measures").report;
        serde_json::from_str(&report.to_string()).unwrap()
    }

    /// False and lost answers of one count under the bars of the agreed
    /// questions and under the bars of its own.
    fn count(rule: &Value, variant: &str) -> [(u64, u64); 4] {
        let c = &rule["counts"][variant];
        [
            pair(&c["bars_of_the_agreed_questions"]["false_answers"]),
            pair(&c["bars_of_the_agreed_questions"]["lost_answers"]),
            pair(&c["bars_of_its_own_questions"]["false_answers"]),
            pair(&c["bars_of_its_own_questions"]["lost_answers"]),
        ]
    }

    const COUNTS: [&str; 4] = [
        "agreed",
        "disputes_as_no_answer",
        "disputes_as_answerable",
        "agreed_standing_alone",
    ];

    #[tokio::test]
    async fn the_calibration_side_by_hand() {
        let set = made_up();
        let Measured { report, detail } = measure(&set, Side::Calibration, Table::new(), None)
            .await
            .unwrap();

        assert_eq!(report["side"], "calibration");
        assert_eq!(report["reads_the_evaluation_side"], false);
        assert_eq!(
            report["labels"],
            "labelled by two models of one family (Claude); model labels, not audited"
        );
        assert_eq!(report["labellers"], json!(["labeller-one", "labeller-two"]));
        assert_eq!(report["question_writer"], "writer-one");
        assert_eq!(report["slice_manifest_sha256"], "m-1");
        let limit = limit_of_the_slice(&set).expect("too few questions");
        assert_eq!(report["a_limit_of_this_slice"], json!(limit));
        assert_eq!(report["program_sha256"], "p-1");
        assert_eq!(
            report["weaknesses"],
            json!([
                STANDING_RULES_WEAKNESS,
                NOT_STANDALONE_WEAKNESS,
                STORE_SIZE_WEAKNESS,
                IN_SAMPLE_WEAKNESS
            ])
        );
        // No outcome is drawn from the side that set the bars.
        assert_eq!(report["outcomes"], Value::Null);
        assert_eq!(report["beside_the_rules"]["size_check"], Value::Null);
        let holds = &report["side_holds"];
        assert_eq!(holds["concepts"], 2);
        assert_eq!(holds["questions"], 24);
        assert_eq!(
            holds["in_no_class"],
            json!({ "partial": 1, "cross_side": 1 })
        );
        assert_eq!(holds["disputed"], 1);
        assert_eq!(holds["not_standing_alone"], 1);

        // Recall ran both legs for every question, and saw the same cosines.
        let recall = &report["recall"];
        assert_eq!(
            recall["questions_without_a_leg"],
            json!({ "no_answer": 0, "answerable": 0, "disputed": 0 })
        );
        assert_eq!(recall["questions_that_are_a_concepts_name"], 0);
        assert!(recall["widest_gap_to_own_cosine"].as_f64().unwrap() <= 1e-5);

        // The bars: n, rank and value. 19 scores: the 18th is 0.90, the 19th
        // 0.95. With the dispute (0.99) as a no-answer question, 20: the 19th
        // and the 20th. Without the one that does not stand alone, 18: the
        // 18th is 0.90 again, and a leg's bar would be the 19th, so none.
        let bar = |rule: &Value, variant: &str, score: &str| {
            let b = &rule["bars"][variant][score];
            let value = b["value"].as_f64().map(|v| (v * 1e4).round() / 1e4);
            (b["n"].as_u64().unwrap(), b["rank"].as_u64(), value)
        };
        let cosine = &report["rules"]["cosine"];
        let raw = &report["beside_the_rules"]["cosine_raw"];
        let two = &report["rules"]["two_legs"];
        for (variant, own, bare, leg) in [
            (
                "agreed",
                (19, Some(18), Some(0.90)),
                (19, Some(18), Some(0.27)),
                (19, Some(19), Some(0.95)),
            ),
            (
                "disputes_as_no_answer",
                (20, Some(19), Some(0.95)),
                (20, Some(19), Some(0.27)),
                (20, Some(20), Some(0.99)),
            ),
            (
                "disputes_as_answerable",
                (19, Some(18), Some(0.90)),
                (19, Some(18), Some(0.27)),
                (19, Some(19), Some(0.95)),
            ),
            (
                "agreed_standing_alone",
                (18, Some(18), Some(0.90)),
                (18, Some(18), Some(0.285)),
                (18, None, None),
            ),
        ] {
            assert_eq!(bar(cosine, variant, "cosine_self"), own, "{variant}");
            assert_eq!(bar(raw, variant, "cosine_raw"), bare, "{variant}");
            assert_eq!(bar(two, variant, "vector_cosine"), leg, "{variant}");
        }
        // The confidence of a question without a shared word is
        // (c − 0.3586) / (1 − 0.3586), with recall's null median.
        let confidence = &report["rules"]["confidence"];
        let at = |c: f64| Some((((c - 0.3586) / 0.6414) * 1e4_f64).round() / 1e4);
        assert_eq!(
            bar(confidence, "agreed", "confidence"),
            (19, Some(18), at(0.90))
        );
        assert_eq!(
            bar(confidence, "disputes_as_no_answer", "confidence"),
            (20, Some(19), at(0.95))
        );
        // The BM25 bar is the seventh question's two words.
        let bm25_of = |id: &str| {
            let all = detail.as_array().unwrap();
            let one = all.iter().find(|q| q["id"] == id).unwrap();
            one["bm25"].as_f64().unwrap()
        };
        assert!(bm25_of("cn-07") > 0.0);
        assert_eq!(bm25_of("cn-06"), 0.0);
        assert_eq!(two["bars"]["agreed"]["bm25"]["value"], bm25_of("cn-07"));

        // 0.95 is above 0.90; 0.97 is answered and 0.50 lost. The dispute is
        // one more false answer, or one more answered question. Under its own
        // bar, 0.95, it is the only false answer.
        assert_eq!(count(cosine, "agreed"), [(1, 19), (1, 2), (1, 19), (1, 2)]);
        assert_eq!(
            count(cosine, "disputes_as_no_answer"),
            [(2, 20), (1, 2), (1, 20), (1, 2)]
        );
        assert_eq!(
            count(cosine, "disputes_as_answerable"),
            [(1, 19), (1, 3), (1, 19), (1, 3)]
        );
        assert_eq!(
            count(cosine, "agreed_standing_alone"),
            [(0, 18), (1, 2), (0, 18), (1, 2)]
        );
        // Without a bar, no false answer and every answer lost.
        assert_eq!(
            two["bars"]["agreed_standing_alone"]["bm25"]["value"],
            Value::Null
        );
        assert_eq!(
            count(two, "agreed_standing_alone"),
            [(0, 18), (1, 2), (0, 18), (2, 2)]
        );
        // Bare, only the first question (0.285) is above 0.27, and both
        // answerable ones (0.2) are lost.
        assert_eq!(count(raw, "agreed"), [(1, 19), (2, 2), (1, 19), (2, 2)]);
        for rule in RULES {
            let rule = &report["rules"][rule.name()];
            assert_eq!(rule["outcome"], Value::Null);
            for variant in COUNTS {
                let c = &rule["counts"][variant]["bars_of_the_agreed_questions"];
                assert_eq!(c["says"], Value::Null);
                assert_eq!(c["failed"], Value::Null);
            }
        }

        // ca-1 is found first by either choice. ca-2: the concept both named
        // is second, one that either named is first.
        let found = &report["beside_the_rules"]["retrieval"]["self"]["agreed"];
        let both = &found["concepts_both_graded_2"];
        assert_eq!(pair(&both["hit@1"]), (1, 2));
        assert_eq!(both["mrr"]["value"], 0.75);
        assert_eq!(pair(&found["concepts_either_graded_2"]["hit@1"]), (2, 2));

        // No text is in the report or in the detail: ids and numbers only.
        for text in [report.to_string(), detail.to_string()] {
            for word in ["asking", "cedar", "willow"] {
                assert!(!text.contains(word), "{word} is in the output");
            }
        }
    }

    /// Under the calibration bars (BM25 two words' worth in a corpus of two
    /// concepts, cosine 0.95; confidence 0.8441; cosine 0.90):
    ///
    /// | question | cosine | words | two_legs | confidence | cosine |
    /// |---|---|---|---|---|---|
    /// | en-00 | 0.10 | 3 | answered | | |
    /// | en-01 | 0.20 | 2 | answered | | |
    /// | en-09 | 0.88 | 3 | answered | answered | |
    /// | en-10 | 0.93 | 0 | | answered | answered |
    /// | en-11 | 0.96 | 0 | answered | answered | answered |
    /// | ea-0 | 0.97 | 0 | answered | answered | answered |
    /// | ea-1 | 0.92 | 0 | | answered | answered |
    /// | ea-2 | 0.90 | 0 | | | |
    /// | ea-3 | 0.30 | 3 | answered | | |
    /// | ea-4 | 0.10 | 0 | | | |
    /// | ea-5 | 0.89 | 3 | answered | answered | |
    /// | ea-6 | 0.20 | 2 | answered | | |
    #[tokio::test]
    async fn the_evaluation_side_by_hand() {
        let set = made_up();
        let calibration = calibration_report(&set).await;
        let report = measure(&set, Side::Evaluation, Table::new(), Some(&calibration))
            .await
            .unwrap()
            .report;

        assert_eq!(report["side"], "evaluation");
        assert_eq!(report["reads_the_evaluation_side"], true);
        let limit = limit_of_the_slice(&set).expect("too few questions");
        assert_eq!(report["a_limit_of_this_slice"], json!(limit));
        assert_eq!(
            report["weaknesses"],
            json!([
                STANDING_RULES_WEAKNESS,
                NOT_STANDALONE_WEAKNESS,
                STORE_SIZE_WEAKNESS
            ])
        );
        let rules = &report["rules"];
        let raw = &report["beside_the_rules"]["cosine_raw"];
        for rule in RULES {
            let name = rule.name();
            assert_eq!(rules[name]["bars"], calibration["rules"][name]["bars"]);
        }
        assert_eq!(
            raw["bars"],
            calibration["beside_the_rules"]["cosine_raw"]["bars"]
        );

        let agreed = |rule: &Value| {
            let [f, l, ..] = count(rule, "agreed");
            (f, l)
        };
        assert_eq!(agreed(&rules["two_legs"]), ((4, 12), (3, 7)));
        assert_eq!(agreed(&rules["confidence"]), ((3, 12), (4, 7)));
        assert_eq!(agreed(&rules["cosine"]), ((2, 12), (5, 7)));
        // Bare, over 0.27: the first five no-answer questions, and all
        // answerable ones but ea-0 and ea-2.
        assert_eq!(agreed(raw), ((5, 12), (2, 7)));

        // The disputes: 0.98 is a false answer or rightly answered, 0.10
        // rightly refused or lost. So each is an error in one of the two.
        assert_eq!(
            count(&rules["cosine"], "disputes_as_no_answer")[..2],
            [(3, 14), (5, 7)]
        );
        assert_eq!(
            count(&rules["cosine"], "disputes_as_answerable")[..2],
            [(2, 12), (6, 9)]
        );
        // Under the bar of its own questions, 0.95: 0.96 and 0.98 are false
        // answers, and only 0.97 is answered.
        assert_eq!(
            count(&rules["cosine"], "disputes_as_no_answer")[2..],
            [(2, 14), (6, 7)]
        );

        // Every rule has its outcome, every count its word, and the one
        // beside the rules neither. 5 of 7 lost answers, each in a group of
        // its own, are shown to be over 0.20 (0.29 to 0.96), and so are 6 of
        // 9 (0.30 to 0.93). 4 of 7 are not (0.18 to 0.90) and 5 of 9 are
        // (0.21 to 0.86), so `confidence` fails in one count, and one count
        // gives no outcome.
        let failed = |rule: &str, variant: &str| {
            let c = &rules[rule]["counts"][variant]["bars_of_the_agreed_questions"];
            (c["says"].clone(), c["failed"].clone())
        };
        for variant in COUNTS {
            assert_eq!(
                failed("cosine", variant),
                (json!(DOES_NOT_WORK), json!([TOO_MANY_LOST_ANSWERS]))
            );
            let one_fails = match variant {
                "disputes_as_answerable" => DOES_NOT_WORK,
                _ => CANNOT_SAY,
            };
            assert_eq!(failed("confidence", variant).0, one_fails);
            let c = &raw["counts"][variant]["bars_of_the_agreed_questions"];
            assert_eq!(c["says"], Value::Null);
        }
        assert_eq!(raw["outcome"], Value::Null);
        let outcome = |word: &str, in_words: &str| json!({ "word": word, "in_words": in_words });
        assert_eq!(
            report["outcomes"],
            json!({
                "two_legs": outcome(CANNOT_SAY, CANNOT_SAY),
                "confidence": outcome(CANNOT_SAY, CANNOT_SAY),
                "cosine": outcome(DOES_NOT_WORK, "the rule does not work on this slice"),
            })
        );
        for rule in RULES {
            let name = rule.name();
            assert_eq!(rules[name]["outcome"], report["outcomes"][name]);
        }

        // Over 0.90, framed: en-10 is at 0.93 to x and 0.929 to the one near
        // it; en-11 at 0.96, 0.959 and 0.912. Drawing 2 of the 4 concepts
        // keeps one of en-10's two with chance 5/6 and one of en-11's three
        // always: (5/6 + 1) / 12.
        let size = &report["beside_the_rules"]["size_check"];
        assert_eq!(
            (&size["concepts_held"], &size["concepts_drawn"]),
            (&json!(4), &json!(2))
        );
        assert_eq!(
            size["concepts_above_the_bar_of_each_false_answer"],
            json!([2, 3])
        );
        assert_eq!(size["questions"], 12);
        assert_eq!(size["mean_false_answer_rate"], 0.1528);
        assert_eq!(size["main_false_answer_rate"], 0.1667);

        // The groups of the false answers, without their names: en-10 is in
        // the third group of four and en-11 in the fourth.
        let rate =
            &rules["cosine"]["counts"]["agreed"]["bars_of_the_agreed_questions"]["false_answers"];
        assert_eq!(rate["each_group"], json!([[0, 3], [0, 3], [1, 3], [1, 3]]));
        for name in ["g-en", "g-ea", "g-ed"] {
            assert!(!report.to_string().contains(name));
        }
    }

    /// A run embeds and stores the concepts of one side and asks the
    /// questions of that side that some count uses, each in its own role,
    /// and nothing of the other side.
    #[tokio::test]
    async fn a_run_sees_one_side_and_only_what_is_counted() {
        let set = made_up();
        let calibration = calibration_report(&set).await;
        for (side, given) in [
            (Side::Calibration, None),
            (Side::Evaluation, Some(&calibration)),
        ] {
            let table = Table::new();
            measure(&set, side, table.clone(), given).await.unwrap();
            let (docs, queries) = table.asked();
            let view = side_view(&set, side);
            let mut want: Vec<&str> = Vec::new();
            for q in &view.questions {
                // Once by the program and once by recall.
                want.extend([q.query.as_str(); 2]);
            }
            let mut asked: Vec<&str> = queries
                .iter()
                .map(String::as_str)
                .filter(|q| q.contains("asking"))
                .collect();
            want.sort_unstable();
            asked.sort_unstable();
            assert_eq!(asked, want);
            for c in &set.corpus {
                let framed = format!("{} — {}", c.text, c.text);
                let times = |text: &str| docs.iter().filter(|d| *d == text).count();
                let want = if c.side == side { (1, 2) } else { (0, 0) };
                assert_eq!((times(&c.text), times(&framed)), want, "{}", c.id);
            }
            assert!(!docs.iter().any(|d| d.contains("asking")));
        }
    }

    /// Each refusal comes before the first text is embedded, so a refused
    /// run is not a read of the side.
    #[tokio::test]
    async fn bars_from_elsewhere_are_refused_before_anything_is_embedded() {
        let set = made_up();
        let calibration = calibration_report(&set).await;
        let table = Table::new();
        let refused = async |side: Side, bars: Option<&Value>| {
            let out = measure(&set, side, table.clone(), bars).await;
            out.err().expect("refused")
        };

        let e = refused(Side::Evaluation, None).await;
        assert!(e.contains("--bars"), "{e}");
        let e = refused(Side::Calibration, Some(&calibration)).await;
        assert!(e.contains("computes its own bars"), "{e}");
        let one = |value: Value| move |_: &Value| value.clone();
        type Change = Box<dyn Fn(&Value) -> Value>;
        let cases: Vec<(&str, Change, &str)> = vec![
            // The report of an evaluation run is no source of bars.
            (
                "/side",
                Box::new(one(json!("evaluation"))),
                "not the report",
            ),
            // Bars of another embedder, another state of the slice, another
            // program, another rule.
            (
                "/embedder/identity",
                Box::new(one(json!("another"))),
                "another embedder",
            ),
            (
                "/slice_manifest_sha256",
                Box::new(one(json!("m-2"))),
                "another slice_manifest_sha256",
            ),
            (
                "/program_sha256",
                Box::new(one(json!("p-2"))),
                "another program_sha256",
            ),
            (
                "/rule/rules/two_legs/alpha_of_each_bar",
                Box::new(one(json!(0.1))),
                "another rule",
            ),
            // Bars of other questions.
            (
                "/side_holds/no_answer",
                Box::new(one(json!(20))),
                "counts other questions",
            ),
            (
                "/rules/two_legs/bars/agreed/bm25",
                Box::new(one(Value::Null)),
                "no bar for two_legs, agreed, bm25",
            ),
            (
                "/beside_the_rules/cosine_raw/bars/agreed",
                Box::new(one(Value::Null)),
                "no bar for cosine_raw, agreed, cosine_raw",
            ),
            // A bar that is sound in itself and of another number of
            // questions: 18 and 19 have the same rank.
            (
                "/rules/cosine/bars/agreed_standing_alone/cosine_self/n",
                Box::new(one(json!(19))),
                "cosine, agreed_standing_alone, cosine_self is of 19 questions, and the \
                 calibration side has 18",
            ),
        ];
        for (at, change, why) in cases {
            let mut other = calibration.clone();
            let place = other.pointer_mut(at).expect(at);
            *place = change(place);
            let e = refused(Side::Evaluation, Some(&other)).await;
            assert!(e.contains(why), "{at}: {e}");
        }
        assert_eq!(table.asked(), (Vec::new(), Vec::new()));
    }

    /// What must not become a number stops the run, and the session's folder
    /// is gone all the same (`measure` looks). No message holds a text or a
    /// score.
    #[tokio::test]
    async fn a_run_that_cannot_be_trusted_gives_no_report() {
        for (fault, why) in [
            (Fault::RecallSeesAnother("cn-05"), "more than 0.00001 apart"),
            (Fault::NotANumber("cn-05"), "is not 1024 finite numbers"),
            (Fault::TooShort("cn-05"), "is not 1024 finite numbers"),
        ] {
            let set = made_up();
            let out = measure(&set, Side::Calibration, Table::with(fault), None).await;
            let e = out.err().expect("refused");
            assert!(e.contains(why) && e.contains("cn-05"), "{fault:?}: {e}");
            assert!(!e.contains("asking"), "{e}");
        }

        // An embedding contract that recall has no null median for.
        let scratch = TempDir::new("scratch");
        let set = made_up();
        let other = EmbeddingContract {
            model: Some("another".into()),
            ..contract()
        };
        let out = run(Setup {
            set: &set,
            side: Side::Calibration,
            embedder: Table::new(),
            contract: &other,
            about: About {
                embedder: &described(),
                manifest_sha256: "m-1",
                program_sha256: "p-1",
            },
            calibration: None,
            scratch_in: &scratch.0,
        })
        .await;
        let e = out.err().expect("refused");
        assert!(e.contains("no measured null median"), "{e}");
        assert_eq!(names_in(&scratch.0), Vec::<String>::new());
    }

    /// Recall goes on without its vector leg when it cannot embed a
    /// question. That question is an error, and is counted.
    #[tokio::test]
    async fn a_question_whose_vector_leg_failed_is_an_error_and_is_reported() {
        let set = made_up();
        let table = Table::with(Fault::RecallCannotEmbed("ca-1"));
        let report = measure(&set, Side::Calibration, table, None)
            .await
            .unwrap()
            .report;
        let recall = &report["recall"];
        assert_eq!(
            recall["questions_without_a_leg"],
            json!({ "no_answer": 0, "answerable": 1, "disputed": 0 })
        );
        assert_eq!(recall["of_these_one_leg_ran"], 1);
        // ca-1, at 0.97, is lost under the rules that use recall.
        let lost = |rule: &str| count(&report["rules"][rule], "agreed")[1];
        assert_eq!(lost("two_legs"), (2, 2));
        assert_eq!(lost("confidence"), (2, 2));
        assert_eq!(lost("cosine"), (1, 2));
    }

    /// Concepts that are only near each other stay apart (e-x and e-near are
    /// at cosine 0.999, in every evaluation run above). Two that the session
    /// makes one give no report: the same words in another case, or the same
    /// vector.
    #[tokio::test]
    async fn two_concepts_that_end_up_as_one_stop_the_run() {
        for (text, kind) in [
            ("Cedar Harbor Lantern [x]", ConceptKind::Decision),
            ("another text altogether [x]", ConceptKind::Decision),
        ] {
            let mut m = Made { set: made_up() };
            m.concept(Side::Calibration, "c-twin", kind, text);
            let out = measure(&m.set, Side::Calibration, Table::new(), None).await;
            let e = out.err().expect("refused");
            assert_eq!(
                e,
                "concepts c-x and c-twin ended up as one in the scratch session"
            );
        }
    }

    /// A question worded as a dependency question still runs both legs: no
    /// concept of the session has an edge that recall could follow instead.
    #[tokio::test]
    async fn a_dependency_question_runs_both_legs() {
        let mut set = made_up();
        for q in set.both_sides.iter_mut().filter(|q| q.id == "ca-1") {
            q.query = "what depends on cedar harbor lantern [0.97 0.200]".into();
        }
        let measured = measure(&set, Side::Calibration, Table::new(), None).await;
        let Measured { report, detail } = measured.unwrap();
        let without = &report["recall"]["questions_without_a_leg"];
        assert_eq!(without["answerable"], 0);
        let all = detail.as_array().unwrap();
        let one = all.iter().find(|q| q["id"] == "ca-1").unwrap();
        assert!(one["bm25"].as_f64().unwrap() > 0.0);
        assert!((one["vector_cosine"].as_f64().unwrap() - 0.97).abs() < 1e-5);
    }

    /// The session's store is the one named in the program. The calibration
    /// test above runs again as a process of its own, with an environment and
    /// a working directory that name other stores and a file that is no
    /// configuration, and it neither fails on them nor touches them.
    #[test]
    fn no_configuration_and_no_other_store_is_read() {
        let dir = TempDir::new("decoy");
        let toml = dir.0.join("lambo.toml");
        std::fs::write(&toml, "this is not a configuration").unwrap();
        let store = dir.0.join("other.db");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "measured::the_calibration_side_by_hand"])
            .current_dir(&dir.0)
            .env("LAMBO_CONFIG", &toml)
            .env("LAMBO_STORE", "cockroach")
            .env("LAMBO_STORE_KIND", "cockroach")
            .env("LAMBO_SQLITE_PATH", &store)
            .env(
                "LAMBO_COCKROACH_DSN",
                "postgresql://nobody@127.0.0.1:1/none",
            )
            .env("DATABASE_URL", "postgresql://nobody@127.0.0.1:1/none")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
        assert_eq!(names_in(&dir.0), ["lambo.toml"]);
    }
}
