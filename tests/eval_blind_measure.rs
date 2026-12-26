//! #190: the measurement of #174's bar on the blind slice
//! (`examples/eval_measure/blind_measure.rs`), on numbers worked out by hand.
//!
//! Nothing here embeds a text of `fixtures/eval/blind/`. The slices measured
//! are made up in this file, with vectors chosen so that every cosine is
//! known; the frozen slice is read for its ids, sides and kinds only, and
//! its files are copied as bytes.

#[path = "../examples/eval_measure/blind.rs"]
#[allow(dead_code)]
mod blind;
#[path = "../examples/eval_measure/blind_measure.rs"]
#[allow(dead_code)]
mod blind_measure;
#[path = "../examples/eval_measure/schema.rs"]
#[allow(dead_code)]
mod schema;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

use blind::{BlindSet, Concept, ConceptKind, Kind, Label, LabelFile, Query, Side};
use blind_measure::{
    conclusion, conformal_rank, errors, exact_interval, group_interval, run, side_view, verdict,
    Bar, Class, Rate, Scored, Variant, CANNOT_SAY, DOES_NOT_WORK, NOT_STANDALONE, WORKS,
};
use serde_json::{json, Value};

fn blind_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/eval/blind")
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-6
}

// ---------------------------------------------------------------------------
// The bar
// ---------------------------------------------------------------------------

/// k = ⌈(n + 1) · 0.9⌉, by hand: 125 · 0.9 = 112.5, 137 · 0.9 = 123.3,
/// 124 · 0.9 = 111.6, 20 · 0.9 = 18, 11 · 0.9 = 9.9, 10 · 0.9 = 9. Under 9
/// scores the rank would be past the last one, so there is no bar.
#[test]
fn the_rank_is_the_split_conformal_one() {
    for (n, k) in [
        (124, 113),
        (136, 124),
        (123, 112),
        (19, 18),
        (10, 10),
        (9, 9),
    ] {
        assert_eq!(conformal_rank(n), Some(k), "n = {n}");
    }
    for n in [0, 1, 5, 8] {
        assert_eq!(conformal_rank(n), None, "n = {n}");
    }
}

/// 19 scores, given out of order, with a tie at the rank: sixteen below
/// 0.70, then 0.70 twice, then 0.80. The 18th smallest is the second 0.70.
#[test]
fn the_bar_is_that_order_statistic_and_a_tie_is_refused() {
    let mut scores = vec![0.80, 0.70];
    scores.extend((1..=16).map(|i| f64::from(i) * 0.04));
    scores.push(0.70);
    let bar = Bar::of(&scores);
    assert_eq!((bar.n, bar.rank, bar.value), (19, Some(18), Some(0.70)));
    // At the bar is "nothing stored"; only above it is an answer.
    assert!(bar.refuses(0.70));
    assert!(bar.refuses(0.10));
    assert!(!bar.refuses(0.700_000_1));
    let above = scores.iter().filter(|s| !bar.refuses(**s)).count();
    assert_eq!(above, 1, "of the 19, only 0.80 is above");
}

/// A report carries the bar's 64 bits, and a later run takes those: a
/// decimal read back from JSON may be the neighbouring number, and a score
/// that ties with the bar would then fall on the other side of it.
#[test]
fn the_bar_travels_bit_for_bit() {
    let value = f64::from_bits(0.9_f64.to_bits() + 1);
    let scores: Vec<f64> = (0..9).map(|i| value - f64::from(i) * 0.01).collect();
    let bar = Bar::of(&scores);
    assert_eq!(bar.value, Some(value));
    let mut written = bar.json();
    assert_eq!(Bar::from_json(&written), Ok(bar));
    // The decimal beside the bits is for readers; the bits decide.
    written["value"] = json!(0.9);
    assert_eq!(Bar::from_json(&written).unwrap().value, Some(value));
    // A decimal that is another number altogether is a damaged file.
    written["value"] = json!(0.8);
    assert!(Bar::from_json(&written).is_err());
    // A bar that says another rank than its n gives was not made by this rule.
    let mut other = bar.json();
    other["rank"] = json!(8);
    assert!(Bar::from_json(&other).is_err());
    // No bar at all travels too.
    let none = Bar::of(&[0.5]);
    assert_eq!(Bar::from_json(&none.json()), Ok(none));
}

fn scored(id: &str, group: &str, kind: Kind, best: f64) -> Scored {
    Scored {
        id: id.into(),
        group: group.into(),
        kind,
        stands_alone: !NOT_STANDALONE.contains(&id),
        best,
        ranking: Vec::new(),
        both: BTreeSet::new(),
        either: BTreeSet::new(),
    }
}

/// With too few calibration scores there is no bar, and every question is
/// refused: no false answer at all, and every answer lost. Read alone, the
/// first number would look perfect.
#[test]
fn a_bar_that_refuses_everything_loses_every_answer() {
    let bar = Bar::of(&[0.1, 0.2, 0.3]);
    assert_eq!((bar.rank, bar.value), (None, None));
    assert!(bar.refuses(1.0));
    let qs: Vec<Scored> = (0..6)
        .map(|i| {
            let kind = if i < 3 {
                Kind::NoAnswer
            } else {
                Kind::Answerable
            };
            scored(&format!("q{i}"), &format!("g{i}"), kind, 0.99)
        })
        .collect();
    let (false_answers, lost_answers) = errors(&qs, Variant::Agreed, &bar);
    assert_eq!((false_answers.count, false_answers.of), (0, 3));
    assert_eq!((lost_answers.count, lost_answers.of), (3, 3));
    assert_ne!(
        verdict(false_answers.interval, lost_answers.interval),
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
        scored("n1", "g1", Kind::NoAnswer, 0.4),
        // bq-0088 is on the list of questions that do not stand alone.
        scored("bq-0088", "g2", Kind::NoAnswer, 0.6),
        scored("a1", "g3", Kind::Answerable, 0.7),
        scored("a2", "g4", Kind::Answerable, 0.3),
        scored("d1", "g5", Kind::Disputed, 0.9),
        scored("d2", "g6", Kind::Disputed, 0.2),
        scored("p1", "g7", Kind::Partial, 0.99),
        scored("x1", "g8", Kind::CrossSide, 0.01),
    ];
    let bar = Bar {
        n: 0,
        rank: None,
        value: Some(0.5),
    };
    let counts = |v| {
        let (f, l) = errors(&qs, v, &bar);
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
    assert_eq!((all_lost.count, all_lost.of, all_lost.groups), (3, 3, 1));
    assert_eq!(all_lost.from_groups, None);
    assert_eq!(all_lost.interval, (0.0, 1.0));
    // So one group can never carry an outcome, whatever it shows.
    let none_lost = Rate::of(&[("g1", false), ("g1", false)]);
    assert_eq!(none_lost.interval, (0.0, 1.0));
    assert_eq!(verdict((0.0, 0.05), all_lost.interval), CANNOT_SAY);
    assert_eq!(verdict((0.0, 0.05), none_lost.interval), CANNOT_SAY);
    assert_eq!(Rate::of(&[]).interval, (0.0, 1.0));
}

/// When no error was seen, every resample has none either. The interval
/// must still say how little 26 questions can show: up to 13%.
#[test]
fn no_error_seen_is_not_no_error() {
    let items: Vec<(String, bool)> = (0..26).map(|i| (format!("g{}", i % 12), false)).collect();
    let items: Vec<(&str, bool)> = items.iter().map(|(g, e)| (g.as_str(), *e)).collect();
    let rate = Rate::of(&items);
    assert_eq!((rate.count, rate.of, rate.groups), (0, 26, 12));
    assert_eq!(rate.from_groups, Some((0.0, 0.0)));
    assert!(close(rate.interval.1, 0.132_275), "{:?}", rate.interval);
    assert_eq!(rate.json()["interval_95"], json!([0.0, 0.1323]));
}

// ---------------------------------------------------------------------------
// The outcome words
// ---------------------------------------------------------------------------

#[test]
fn the_outcome_words_follow_the_limits() {
    // Both rates shown to be at most 0.20.
    assert_eq!(verdict((0.05, 0.20), (0.0, 0.132)), WORKS);
    // One interval reaches past the limit: not shown.
    assert_eq!(verdict((0.05, 0.201), (0.0, 0.132)), CANNOT_SAY);
    assert_eq!(verdict((0.05, 0.15), (0.0, 0.251)), CANNOT_SAY);
    // One interval wholly above its limit, whatever the other says.
    assert_eq!(verdict((0.05, 0.15), (0.202, 0.594)), DOES_NOT_WORK);
    assert_eq!(verdict((0.21, 0.40), (0.0, 0.132)), DOES_NOT_WORK);
    // An interval that starts at the limit is not above it.
    assert_eq!(verdict((0.05, 0.15), (0.20, 0.594)), CANNOT_SAY);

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
fn copy_of_the_slice(name: &str) -> PathBuf {
    let to = std::env::temp_dir().join(format!("lambo-190-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(blind_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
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
        blind::load_frozen(&dir).is_ok(),
        "an exact copy is the slice"
    );
    let corpus = dir.join("corpus.json");
    let mut bytes = std::fs::read(&corpus).unwrap();
    bytes.push(b' ');
    std::fs::write(&corpus, bytes).unwrap();
    let refused = blind::load_frozen(&dir).expect_err("an edited file");
    assert!(refused.contains("is not the frozen slice"), "{refused}");
    assert!(refused.contains("corpus.json: its SHA-256 is"), "{refused}");
    assert!(!refused.contains("queries.json"), "{refused}");
    std::fs::remove_dir_all(&dir).unwrap();

    // A file the measurement reads must have a frozen hash to be held to.
    let mut manifest = set.manifest.clone();
    manifest.sha256.remove("queries.json");
    let faults = blind::file_faults(&blind_dir(), &manifest);
    assert_eq!(faults, ["queries.json: the manifest holds no hash for it"]);

    // A file the manifest names and the directory lacks.
    let dir = copy_of_the_slice("short");
    std::fs::remove_file(dir.join("agreement.json")).unwrap();
    let faults = blind::file_faults(&dir, &set.manifest);
    assert!(
        faults.len() == 1 && faults[0].starts_with("agreement.json: "),
        "{faults:?}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------------------
// A made-up slice, measured end to end
// ---------------------------------------------------------------------------

/// An embedder for made-up texts. A text is `name@cosine`: its vector has
/// that cosine to the concept `x`, which is (1, 0, 0); the concept `z` is
/// (0, 0, 1), at cosine 0 to every question. A self-framed text is looked
/// up by its first half. It records every text it is asked for.
struct Table {
    asked: Mutex<Vec<String>>,
}

impl Table {
    fn new() -> Table {
        Table {
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl lambo::Embedder for Table {
    fn dimensions(&self) -> usize {
        3
    }

    async fn embed(&self, text: &str) -> Result<Vec<f32>, lambo::embed::EmbedError> {
        self.asked.lock().unwrap().push(text.to_string());
        let first = text.split(" — ").next().unwrap();
        let (_, spec) = first.rsplit_once('@').expect("name@spec");
        Ok(match spec {
            "x" => vec![1.0, 0.0, 0.0],
            "z" => vec![0.0, 0.0, 1.0],
            cosine => {
                let c: f32 = cosine.parse().expect("a cosine");
                vec![c, (1.0 - c * c).sqrt(), 0.0]
            }
        })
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
        Made {
            set: BlindSet {
                groups: Vec::new(),
                corpus: Vec::new(),
                both_sides: Vec::new(),
                a: LabelFile {
                    labeller: "labeller-one".into(),
                    labels: Vec::new(),
                },
                b: LabelFile {
                    labeller: "labeller-two".into(),
                    labels: Vec::new(),
                },
                manifest,
            },
        }
    }

    fn concept(&mut self, side: Side, id: &str, text: &str) {
        self.set.corpus.push(Concept {
            id: id.into(),
            group: "g-corpus".into(),
            side,
            kind: ConceptKind::Decision,
            text: text.into(),
            source: blind::Source::Url {
                url: "https://example.invalid/1".into(),
            },
            source_date: "2026-12-01".into(),
        });
    }

    /// A question with the cosine `to_x` to the concept `x` of its side, and
    /// the concepts each labeller graded 2.
    #[allow(clippy::too_many_arguments)]
    fn question(
        &mut self,
        side: Side,
        id: &str,
        group: &str,
        kind: Kind,
        to_x: &str,
        a: &[&str],
        b: &[&str],
    ) {
        let side_name = if side == Side::Calibration {
            "cal"
        } else {
            "eva"
        };
        self.set.both_sides.push(Query {
            id: id.into(),
            group: group.into(),
            side,
            issue: 1,
            batch: 1,
            query: format!("{side_name} question {id}@{to_x}"),
            kind,
        });
        for (file, answers) in [(&mut self.set.a, a), (&mut self.set.b, b)] {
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
/// Calibration: 19 no-answer questions with cosines 0.05, 0.10, ... 0.95, so
/// the 18th smallest, 0.90, is the bar, and one of them (0.95) is above it.
/// That one is `bq-0088`, which does not stand alone. Two answerable ones,
/// 0.97 (kept) and 0.50 (lost); one disputed, 0.99.
///
/// Evaluation: 12 no-answer questions, two of them above 0.90; four
/// answerable ones at 0.95, 0.92, 0.90 and 0.30, so two are lost, one of
/// them by standing exactly at the bar; one disputed at 0.10.
fn made_up() -> BlindSet {
    use Kind::*;
    use Side::*;
    let mut m = Made::new();
    m.concept(Calibration, "c-x", "cal concept@x");
    m.concept(Calibration, "c-z", "cal concept@z");
    m.concept(Evaluation, "e-x", "eva concept@x");
    m.concept(Evaluation, "e-z", "eva concept@z");

    for i in 1..=19 {
        let id = if i == 19 {
            "bq-0088".to_string()
        } else {
            format!("cn-{i:02}")
        };
        let cosine = format!("{:.2}", f64::from(i) * 0.05);
        m.question(
            Calibration,
            &id,
            &format!("g-cn-{}", i % 5),
            NoAnswer,
            &cosine,
            &[],
            &[],
        );
    }
    // Both name c-x: found in the first place.
    m.question(
        Calibration,
        "ca-1",
        "g-ca-1",
        Answerable,
        "0.97",
        &["c-x"],
        &["c-x"],
    );
    // Both name c-z, which is second; one also names c-x, which is first.
    m.question(
        Calibration,
        "ca-2",
        "g-ca-2",
        Answerable,
        "0.50",
        &["c-z"],
        &["c-z", "c-x"],
    );
    m.question(
        Calibration,
        "cd-1",
        "g-cd-1",
        Disputed,
        "0.99",
        &["c-x"],
        &[],
    );
    m.question(Calibration, "cp-1", "g-cp-1", Partial, "0.98", &[], &[]);
    m.question(Calibration, "cx-1", "g-cx-1", CrossSide, "0.98", &[], &[]);

    for (i, cosine) in [
        "0.10", "0.20", "0.30", "0.40", "0.50", "0.60", "0.70", "0.80", "0.85", "0.88", "0.93",
        "0.96",
    ]
    .into_iter()
    .enumerate()
    {
        let (id, group) = (format!("en-{i:02}"), format!("g-en-{}", i % 4));
        m.question(Evaluation, &id, &group, NoAnswer, cosine, &[], &[]);
    }
    for (i, cosine) in ["0.95", "0.92", "0.90", "0.30"].into_iter().enumerate() {
        let (id, group) = (format!("ea-{i}"), format!("g-ea-{i}"));
        m.question(
            Evaluation,
            &id,
            &group,
            Answerable,
            cosine,
            &["e-x"],
            &["e-x"],
        );
    }
    m.question(
        Evaluation,
        "ed-1",
        "g-ed-1",
        Disputed,
        "0.10",
        &["e-x"],
        &[],
    );
    m.question(Evaluation, "ep-1", "g-ep-1", Partial, "0.98", &[], &[]);
    m.set
}

fn embedder_described() -> Value {
    json!({ "kind": "Table", "identity": "made up" })
}

async fn calibration_report(set: &BlindSet, table: &Table) -> Value {
    run(
        set,
        Side::Calibration,
        table,
        &embedder_described(),
        "m-1",
        None,
    )
    .await
    .expect("the calibration side measures")
    .report
}

fn pair(rate: &Value) -> (u64, u64) {
    (
        rate["count"].as_u64().unwrap(),
        rate["of"].as_u64().unwrap(),
    )
}

/// False and lost answers of one count under the bar of the agreed
/// questions and under the bar of its own.
fn count(report: &Value, framing: &str, variant: &str) -> [(u64, u64); 4] {
    let c = &report["framings"][framing]["counts"][variant];
    [
        pair(&c["bar_of_the_agreed_questions"]["false_answers"]),
        pair(&c["bar_of_the_agreed_questions"]["lost_answers"]),
        pair(&c["bar_of_its_own_questions"]["false_answers"]),
        pair(&c["bar_of_its_own_questions"]["lost_answers"]),
    ]
}

#[tokio::test]
async fn the_calibration_side_by_hand() {
    let set = made_up();
    let table = Table::new();
    let report = calibration_report(&set, &table).await;

    assert_eq!(report["side"], "calibration");
    assert_eq!(report["reads_the_evaluation_side"], false);
    assert_eq!(
        report["labels"],
        "labelled by two models of one family (Claude); model labels, not audited"
    );
    assert_eq!(report["labellers"], json!(["labeller-one", "labeller-two"]));
    assert_eq!(report["question_writer"], "writer-one");
    assert_eq!(report["slice_manifest_sha256"], "m-1");
    // No outcome is drawn from the side that set the bar.
    assert_eq!(report["conclusion"], Value::Null);
    let holds = &report["side_holds"];
    assert_eq!(holds["concepts"], 2);
    assert_eq!(holds["questions"], 24);
    assert_eq!(
        holds["in_no_class"],
        json!({ "partial": 1, "cross_side": 1 })
    );
    assert_eq!(holds["disputed"], 1);
    assert_eq!(holds["not_standing_alone"], 1);

    for framing in ["raw", "self"] {
        let f = &report["framings"][framing];
        assert_eq!(f["conclusion"], Value::Null);
        // 19 scores: the 18th smallest, 0.90. With the dispute as a
        // no-answer question, 20: the 19th smallest, 0.95. Without the one
        // that does not stand alone, 18: the 18th smallest, 0.90 again.
        let bar = |variant: &str| {
            let b = &f["bars"][variant];
            (
                b["n"].as_u64().unwrap(),
                b["rank"].as_u64().unwrap(),
                (b["value"].as_f64().unwrap() * 1e4).round() / 1e4,
            )
        };
        assert_eq!(bar("agreed"), (19, 18, 0.90));
        assert_eq!(bar("disputes_as_no_answer"), (20, 19, 0.95));
        assert_eq!(bar("disputes_as_answerable"), (19, 18, 0.90));
        assert_eq!(bar("agreed_standing_alone"), (18, 18, 0.90));

        assert_eq!(
            count(&report, framing, "agreed"),
            [(1, 19), (1, 2), (1, 19), (1, 2)]
        );
        // The dispute, 0.99, is one more false answer under 0.90; under its
        // own bar, 0.95, it is the only one, and 0.97 is still kept.
        assert_eq!(
            count(&report, framing, "disputes_as_no_answer"),
            [(2, 20), (1, 2), (1, 20), (1, 2)]
        );
        assert_eq!(
            count(&report, framing, "disputes_as_answerable"),
            [(1, 19), (1, 3), (1, 19), (1, 3)]
        );
        assert_eq!(
            count(&report, framing, "agreed_standing_alone"),
            [(0, 18), (1, 2), (0, 18), (1, 2)]
        );
        let says = &f["counts"]["agreed"]["bar_of_the_agreed_questions"]["says"];
        assert_eq!(*says, Value::Null);

        // ca-1 is found first by either choice. ca-2: the concept both
        // named is second, one that either named is first.
        let found = &f["retrieval"]["agreed"];
        let both = &found["concepts_both_graded_2"];
        assert_eq!(pair(&both["hit@1"]), (1, 2));
        assert_eq!(pair(&both["hit@5"]), (2, 2));
        assert_eq!(both["mrr"]["value"], 0.75);
        let either = &found["concepts_either_graded_2"];
        assert_eq!(pair(&either["hit@1"]), (2, 2));
        assert_eq!(either["mrr"]["value"], 1.0);
        assert_eq!(both["without_a_relevant_concept"], 0);
    }

    // No text is in the report: ids and numbers only.
    let text = report.to_string();
    for word in ["question", "concept@"] {
        assert!(
            !text.contains(&format!("cal {word}")),
            "{word} in the report"
        );
    }
}

/// The calibration run asks the embedder for nothing of the evaluation
/// side, and for no question that is in no class. The evaluation run asks
/// for nothing of the calibration side.
#[tokio::test]
async fn a_run_embeds_one_side_and_only_what_is_counted() {
    let set = made_up();
    let table = Table::new();
    let calibration = calibration_report(&set, &table).await;
    let asked = table.asked();
    assert!(!asked.is_empty());
    assert!(asked.iter().all(|t| t.starts_with("cal ")), "{asked:?}");
    assert!(!asked
        .iter()
        .any(|t| t.contains("cp-1") || t.contains("cx-1")));
    // Each concept in both framings, each counted question once, bare.
    assert!(asked.contains(&"cal concept@x".to_string()));
    assert!(asked.contains(&"cal concept@x — cal concept@x".to_string()));
    assert_eq!(asked.len(), 2 * 2 + 19 + 2 + 1);

    let table = Table::new();
    run(
        &set,
        Side::Evaluation,
        &table,
        &embedder_described(),
        "m-1",
        Some(&calibration),
    )
    .await
    .expect("the evaluation side measures");
    let asked = table.asked();
    assert!(asked.iter().all(|t| t.starts_with("eva ")), "{asked:?}");
    assert_eq!(asked.len(), 2 * 2 + 12 + 4 + 1);
}

#[tokio::test]
async fn the_evaluation_side_is_judged_by_the_calibration_bars() {
    let set = made_up();
    let calibration = calibration_report(&set, &Table::new()).await;
    // The bars travel as the report is written to a file and read again.
    let calibration: Value = serde_json::from_str(&calibration.to_string()).unwrap();
    let report = run(
        &set,
        Side::Evaluation,
        &Table::new(),
        &embedder_described(),
        "m-1",
        Some(&calibration),
    )
    .await
    .unwrap()
    .report;

    assert_eq!(report["side"], "evaluation");
    assert_eq!(report["reads_the_evaluation_side"], true);
    for framing in ["raw", "self"] {
        let f = &report["framings"][framing];
        assert_eq!(f["bars"], calibration["framings"][framing]["bars"]);
        // Above 0.90: 0.93 and 0.96. At or below it: 0.90 itself and 0.30.
        assert_eq!(
            count(&report, framing, "agreed"),
            [(2, 12), (2, 4), (2, 12), (2, 4)]
        );
        // The dispute, 0.10: rightly refused, or one more lost answer.
        // Under the bar 0.95 only 0.96 is a false answer, and 0.95, 0.92,
        // 0.90 and 0.30 are all lost.
        assert_eq!(
            count(&report, framing, "disputes_as_no_answer"),
            [(2, 13), (2, 4), (1, 13), (4, 4)]
        );
        assert_eq!(
            count(&report, framing, "disputes_as_answerable"),
            [(2, 12), (3, 5), (2, 12), (3, 5)]
        );
        // Every count gets a word, and so does the framing.
        for variant in [
            "agreed",
            "disputes_as_no_answer",
            "disputes_as_answerable",
            "agreed_standing_alone",
        ] {
            let says = &f["counts"][variant]["bar_of_the_agreed_questions"]["says"];
            assert!(says.is_string(), "{variant}: {says}");
        }
        // 2 of 4 lost answers, each in a group of its own: the exact
        // interval is 0.068 to 0.932, so nothing is shown either way.
        assert_eq!(f["conclusion"], CANNOT_SAY);
    }
    assert_eq!(
        report["conclusion"],
        json!({ "framing": "self", "the_bar": CANNOT_SAY })
    );
}

/// Each refusal comes before the first text is embedded, so a refused run
/// is not a read of the side.
#[tokio::test]
async fn bars_from_elsewhere_are_refused_before_anything_is_embedded() {
    let set = made_up();
    let calibration = calibration_report(&set, &Table::new()).await;
    let table = Table::new();
    let refused = |side: Side, described: Value, manifest: &'static str, bars: Option<Value>| {
        let (set, table) = (&set, &table);
        async move {
            let out = run(set, side, table, &described, manifest, bars.as_ref()).await;
            out.err().expect("refused")
        }
    };

    let e = refused(Side::Evaluation, embedder_described(), "m-1", None).await;
    assert!(e.contains("--bars"), "{e}");
    let e = refused(
        Side::Calibration,
        embedder_described(),
        "m-1",
        Some(calibration.clone()),
    )
    .await;
    assert!(e.contains("computes its own bars"), "{e}");
    // The report of an evaluation run is no source of bars.
    let mut other = calibration.clone();
    other["side"] = json!("evaluation");
    let e = refused(Side::Evaluation, embedder_described(), "m-1", Some(other)).await;
    assert!(e.contains("not the report of a calibration run"), "{e}");
    // Bars of another embedder, of another state of the slice, of another
    // rule.
    let e = refused(
        Side::Evaluation,
        json!({ "kind": "Table", "identity": "another" }),
        "m-1",
        Some(calibration.clone()),
    )
    .await;
    assert!(e.contains("another embedder"), "{e}");
    let e = refused(
        Side::Evaluation,
        embedder_described(),
        "m-2",
        Some(calibration.clone()),
    )
    .await;
    assert!(e.contains("another slice_manifest_sha256"), "{e}");
    let mut other = calibration.clone();
    other["rule"]["alpha"] = json!(0.05);
    let e = refused(Side::Evaluation, embedder_described(), "m-1", Some(other)).await;
    assert!(e.contains("another rule"), "{e}");
    let mut other = calibration.clone();
    other["framings"]["self"]["bars"]["agreed"] = Value::Null;
    let e = refused(Side::Evaluation, embedder_described(), "m-1", Some(other)).await;
    assert!(e.contains("no bar for self, agreed"), "{e}");

    assert_eq!(table.asked(), Vec::<String>::new());
}
