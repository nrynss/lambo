//! #380: the replay example under `examples/feedback_replay/` reads the
//! event file as the library writes it, never looks ahead, counts one episode
//! once, and keeps what it cannot use out of its estimate.
//!
//! `fixtures/feedback/events.jsonl` is synthetic: its good lines come from
//! the library's own `Table::issue` and `Table::judge`, so a change of the
//! file's format fails here. Regenerate both fixture files with
//! `LAMBO_UPDATE_GOLDEN=1 cargo test --test feedback_replay`.

#[path = "../examples/feedback_replay/replay.rs"]
#[allow(dead_code)]
mod replay;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lambo::feedback::{
    Also, At, Caller, Carrier, Exposure, How, Intent, Policy, RecallFacts, Shown, Table, Verdict,
    Work,
};
use lambo::time::Timestamp;
use lambo::types::NodeId;
use replay::{Replay, Thread};
use serde_json::{json, Value};
use uuid::Uuid;

fn replay_of<S: AsRef<str>>(lines: &[S]) -> Replay {
    let mut replay = Replay::new();
    for line in lines {
        replay.line(line.as_ref().as_bytes());
    }
    replay
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-12, "got {got}, want {want}");
}

// ---- lines written by hand, for the rules -------------------------------

/// A recall id from a number: `r` and 8 digits.
fn rid(n: u32) -> String {
    format!("r{n:08}")
}

/// A work tag of project, repo, ticket and objective; `-` is absent.
fn tag(work: &str) -> Value {
    let part = |i: usize| match work.split(' ').nth(i) {
        Some("-") | None => Value::Null,
        Some(word) => json!(word),
    };
    json!({"project": part(0), "repo": part(1), "ticket": part(2), "objective": part(3)})
}

fn work_of(work: Option<&str>) -> Value {
    work.map_or(Value::Null, tag)
}

fn exposure(n: u32, agent: &str, intent: Option<&str>, work: Option<&str>) -> String {
    json!({
        "v": 1, "kind": "exposure", "recall_id": rid(n), "session": "s1", "agent_id": agent,
        "intent": intent, "work": work_of(work),
        "shown": [{"pos": 0, "session": "s1", "node_id": "n0", "how": "whole", "also": []}],
    })
    .to_string()
}

fn feedback(n: u32, agent: &str, intent: Option<&str>, work: Option<&str>, effect: &str) -> String {
    let hit = json!({"pos": 0, "session": "s1", "node_id": "n0", "how": "whole"});
    let pick = match effect {
        "none" | "unsure" => Value::Null,
        _ => json!({"session": "s1", "node_id": "n0", "hit": hit}),
    };
    json!({
        "v": 1, "kind": "feedback", "recall_id": rid(n), "session": "s1", "agent_id": agent,
        "carried_by": "lambo_derive", "effect": effect, "pick": pick,
        "intent": intent, "work": work_of(work),
    })
    .to_string()
}

const CHECK: Option<&str> = Some("check_constraint");

/// A recall and its feedback, one after the other.
fn answered(n: u32, intent: Option<&str>, work: Option<&str>, effect: &str) -> [String; 2] {
    [
        exposure(n, "a", intent, work),
        feedback(n, "a", intent, work, effect),
    ]
}

fn estimate(replay: &Replay, intent: Option<Intent>, work: &str) -> f64 {
    let get = |key: &str| tag(work)[key].as_str().map(str::to_string);
    let work = replay::Work {
        project: get("project"),
        repo: get("repo"),
        ticket: get("ticket"),
        objective: get("objective"),
    };
    replay.estimate(intent, Some(&work)).0
}

#[test]
fn the_back_off_is_the_designed_formula() {
    // Four episodes of one intent, with means 1, 1/2, 0 and 1.
    let lines = [
        answered(1, CHECK, Some("pa ra t1 o1"), "changed_plan"),
        answered(2, CHECK, Some("pa ra t1 o1"), "avoided_error"),
        answered(3, CHECK, Some("pa ra t2 o1"), "confirmed_plan"),
        answered(4, CHECK, Some("pa ra t2 o1"), "none"),
        answered(5, CHECK, Some("pa rb t3 o1"), "misleading"),
        answered(6, CHECK, Some("pb - - o1"), "changed_plan"),
    ]
    .concat();
    let replay = replay_of(&lines);
    let check = Some(Intent::CheckConstraint);
    let at = |work: &str| estimate(&replay, check, work);

    // global: n 4, S 5/2, so (1 + 5/2) / (2 + 4).
    let global = 7.0 / 12.0;
    close(replay.estimate(check, None).0, global);
    // project pa: n 3, S 3/2, so (4 * 7/12 + 3/2) / 7.
    close(at("pa - - -"), 23.0 / 42.0);
    // (pa, ra): n 2, S 3/2, so (4 * 23/42 + 3/2) / 6.
    close(at("pa ra - -"), 155.0 / 252.0);
    // (pa, ra, t1): n 1, S 1, so (4 * 155/252 + 1) / 5.
    close(at("pa ra t1 o1"), 218.0 / 315.0);
    // project pb: n 1, S 1, so (4 * 7/12 + 1) / 5.
    close(at("pb - - o1"), 2.0 / 3.0);

    // A level without data is its parent, at every depth.
    close(at("pa ra t9 o1"), 155.0 / 252.0);
    close(at("pa rz t1 o1"), 23.0 / 42.0);
    close(at("pz ra t1 o1"), global);
    // The levels stop at the first absent value: a repo without a project
    // names no level.
    close(at("- ra t1 o1"), global);
    // The objective is part of the episode and not a level.
    close(at("pa ra t1 o9"), 218.0 / 315.0);
    // Another intent has learned nothing: the prior, at every level.
    close(
        estimate(&replay, Some(Intent::ResumeWork), "pa ra t1 o1"),
        0.5,
    );
    close(replay.estimate(None, None).0, 0.5);
}

#[test]
fn repeats_in_one_episode_do_not_add_weight() {
    let work = Some("pa ra t1 o1");
    let once = replay_of(&answered(1, CHECK, work, "changed_plan"));
    let five: Vec<String> = (1..=5)
        .flat_map(|n| answered(n, CHECK, work, "changed_plan"))
        .collect();
    let five = replay_of(&five);
    let check = Some(Intent::CheckConstraint);
    assert_eq!(five.joins.joined, 5);
    for work in ["pa ra t1 o1", "pa ra - -", "pa - - -", "pz - - -"] {
        close(estimate(&five, check, work), estimate(&once, check, work));
    }
    // One feedback: n 1, S 1, so 2/3; five would give 6/7.
    close(five.estimate(check, None).0, 2.0 / 3.0);

    // Four that helped and one that did not are one episode of mean 4/5.
    let mut mixed: Vec<String> = (1..=4)
        .flat_map(|n| answered(n, CHECK, work, "confirmed_plan"))
        .collect();
    mixed.extend(answered(5, CHECK, work, "none"));
    close(replay_of(&mixed).estimate(check, None).0, (1.0 + 0.8) / 3.0);

    // The same episode under two intents counts once for each.
    let two = [
        answered(1, CHECK, work, "changed_plan"),
        answered(2, Some("resume_work"), work, "none"),
    ]
    .concat();
    let two = replay_of(&two);
    close(two.estimate(check, None).0, 2.0 / 3.0);
    close(two.estimate(Some(Intent::ResumeWork), None).0, 1.0 / 3.0);
}

#[test]
fn missing_is_not_zero() {
    let work = Some("pa ra t1 o1");
    let refused = json!({
        "v": 1, "kind": "feedback_refused", "reason": "not_shown", "session": "s1",
        "agent_id": "a", "carried_by": "lambo_recall", "recall_id": rid(3), "effect": "none",
    })
    .to_string();
    let lines = [
        exposure(1, "a", CHECK, work),
        exposure(2, "a", CHECK, work),
        feedback(2, "a", CHECK, work, "unsure"),
        exposure(3, "a", CHECK, work),
        refused,
    ];
    let replay = replay_of(&lines);
    let check = Some(Intent::CheckConstraint);
    close(estimate(&replay, check, "pa ra t1 o1"), 0.5);
    assert_eq!(replay.scores.scored, 0);
    assert_eq!(replay.scores.brier(), None);

    let all = replay.coverage(|_, _, _| true);
    assert_eq!(
        (all.recalls, all.feedback, all.judged, all.unsure),
        (3, 1, 0, 1)
    );
    assert_eq!((all.refused_only, all.silent), (1, 1));

    // A rate with nothing under it is printed as unknown.
    let report = replay.to_string();
    assert!(
        report.contains("helped unknown (0 of 0) of the judged"),
        "{report}"
    );
    assert!(report.contains("all: unknown, 0 predictions scored"));
    assert!(!report.contains("NaN"), "{report}");

    // One that did not help is a 0, and moves the estimate.
    let mut lines = lines.to_vec();
    lines.extend(answered(4, CHECK, work, "none"));
    close(replay_of(&lines).estimate(check, None).0, 1.0 / 3.0);
}

#[test]
fn what_cannot_be_used_is_counted_and_not_learned_from() {
    let work = Some("pa ra t1 o1");
    let good = feedback(7, "a", CHECK, work, "changed_plan");
    let lines = [
        // An orphan: its exposure comes after it, or never.
        good.clone(),
        exposure(7, "a", CHECK, work),
        feedback(8, "a", CHECK, work, "changed_plan"),
        // A torn line, two joined lines, and prose.
        good[..good.len() / 2].to_string(),
        format!("{}{good}", &good[..20]),
        "not json".to_string(),
        "[1, 2]".to_string(),
        // Other versions, with and without a known kind.
        good.replace("\"v\":1", "\"v\":2"),
        r#"{"kind":"feedback"}"#.to_string(),
        // Version 1 of a kind this replay does not know: a ledger line.
        r#"{"v":1,"kind":"call","tool":"lambo_recall"}"#.to_string(),
        r#"{"v":1}"#.to_string(),
        // Known kinds without their fields, or with a word that is no word.
        r#"{"v":1,"kind":"feedback","recall_id":"r00000007"}"#.to_string(),
        good.replace("changed_plan", "helpful"),
        exposure(9, "a", Some("browse"), work),
        r#"{"v":1,"kind":"feedback_refused","reason":"other","carried_by":"lambo_recall"}"#
            .to_string(),
        String::new(),
        "  ".to_string(),
        // Another agent's line under a known recall id.
        feedback(7, "b", CHECK, work, "changed_plan"),
    ];
    let replay = replay_of(&lines);
    assert_eq!(replay.lines, lines.len() as u64);
    let skipped = replay.skipped;
    assert_eq!((skipped.blank, skipped.unparsed), (2, 4));
    assert_eq!((skipped.other_version, skipped.unknown_kind), (2, 2));
    assert_eq!(skipped.invalid, 4);
    let joins = replay.joins;
    assert_eq!((joins.exposure_lines, joins.feedback_lines), (1, 3));
    assert_eq!((joins.orphans, joins.mismatched, joins.joined), (2, 1, 0));
    close(replay.estimate(Some(Intent::CheckConstraint), None).0, 0.5);
    assert_eq!(replay.scores.scored, 0);

    // The same feedback after its exposure is learned from.
    let mut lines = lines.to_vec();
    lines.push(good.clone());
    lines.push(good.replace("changed_plan", "none"));
    let replay = replay_of(&lines);
    assert_eq!((replay.joins.joined, replay.joins.second), (1, 1));
    close(
        replay.estimate(Some(Intent::CheckConstraint), None).0,
        2.0 / 3.0,
    );
}

#[test]
fn a_recall_id_in_two_exposure_lines_is_settled_on_the_safe_side() {
    let (w1, w2) = (Some("pa ra t1 o1"), Some("pb rb t2 o1"));
    let lines = [
        exposure(1, "a", CHECK, w1),
        feedback(1, "a", CHECK, w1, "changed_plan"),
        // The handle again, for another recall. Its feedback could be meant
        // for either, so it is not used; what the first had stays.
        exposure(1, "b", CHECK, w2),
        feedback(1, "b", CHECK, w2, "none"),
        feedback(1, "a", CHECK, w1, "none"),
        // Repeated before any answer: no feedback for it is used.
        exposure(2, "a", CHECK, w1),
        exposure(2, "a", CHECK, w1),
        feedback(2, "a", CHECK, w1, "none"),
    ];
    let replay = replay_of(&lines);
    let joins = replay.joins;
    assert_eq!((joins.exposure_lines, joins.repeated_exposures), (4, 2));
    assert_eq!((joins.joined, joins.for_repeated), (1, 3));
    assert_eq!(replay.predictions.len(), 2);
    let check = Some(Intent::CheckConstraint);
    close(replay.estimate(check, None).0, 2.0 / 3.0);
    close(estimate(&replay, check, "pb rb t2 o1"), 2.0 / 3.0);
    assert!(replay.to_string().contains("A repeated recall id means"));
}

#[test]
fn predictions_are_scored_as_they_stood_at_the_exposure() {
    let work = Some("pa ra t1 o1");
    let lines = [
        exposure(1, "a", CHECK, work),
        exposure(2, "a", CHECK, work),
        feedback(1, "a", CHECK, work, "changed_plan"),
        // Taken before the feedback above, so still the prior.
        feedback(2, "a", CHECK, work, "none"),
        exposure(3, "a", CHECK, None),
        exposure(4, "a", CHECK, Some("pb rb t2 o1")),
        exposure(5, "a", CHECK, work),
        feedback(5, "a", CHECK, work, "none"),
        feedback(3, "a", CHECK, None, "confirmed_plan"),
    ];
    let replay = replay_of(&lines);
    let p: Vec<f64> = replay.predictions.iter().map(|p| p.p).collect();
    // After recalls 1 and 2 the one episode has mean 1/2: global (1 + 1/2) / 3
    // = 1/2, and each level below is (4 * 1/2 + 1/2) / 5 = 1/2 too.
    for (got, want) in p.iter().zip([0.5, 0.5, 0.5, 0.5, 0.5]) {
        close(*got, want);
    }
    assert_eq!(replay.scores.scored, 4);
    close(replay.scores.brier().unwrap(), 0.25);
    close(replay.scores.log_loss().unwrap(), std::f64::consts::LN_2);
    close(replay.scores.baseline_brier().unwrap(), 0.25);
    assert_eq!(replay.joins.judged_without_work, 1);

    // Recall 1 opens an episode and 2 continues it. Recall 4 is another
    // episode, so 5 comes back to the first. Recall 3 has no tag.
    assert_eq!(replay.scores_of(Thread::New).scored, 1);
    assert_eq!(replay.scores_of(Thread::Continued).scored, 1);
    assert_eq!(replay.scores_of(Thread::Revisited).scored, 1);
    assert_eq!(replay.scores_of(Thread::Untagged).scored, 1);

    // A prediction that is not the prior: the second recall of an episode
    // whose first helped. global 2/3, then 11/15, 59/75, 311/375.
    let lines = [
        answered(1, CHECK, work, "changed_plan"),
        answered(2, CHECK, work, "none"),
    ]
    .concat();
    let replay = replay_of(&lines);
    let second = &replay.predictions[1];
    close(second.p, 311.0 / 375.0);
    close(second.baseline, 2.0 / 3.0);
    let want = (0.25 + (311.0f64 / 375.0).powi(2)) / 2.0;
    close(replay.scores.brier().unwrap(), want);
    let want = (0.25 + (2.0f64 / 3.0).powi(2)) / 2.0;
    close(replay.scores.baseline_brier().unwrap(), want);
}

// ---- random logs ---------------------------------------------------------

/// xorshift64*, so the logs are the same on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % n
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

const INTENTS: [Option<&str>; 4] = [CHECK, Some("resume_work"), Some("find_precedent"), None];
const WORKS: [Option<&str>; 6] = [
    Some("pa ra t1 o1"),
    Some("pa ra t2 o1"),
    Some("pa rb t3 o2"),
    Some("pb - - o1"),
    Some("pa ra t1 o2"),
    None,
];
const EFFECTS: [&str; 6] = [
    "changed_plan",
    "confirmed_plan",
    "avoided_error",
    "misleading",
    "none",
    "unsure",
];

/// A log of recalls, feedback in any order and for any recall, repeated
/// recall ids, orphans and lines that are not events.
fn random_log(rng: &mut Rng, len: usize) -> Vec<String> {
    type Recall = (
        u32,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
    );
    let mut recalls: Vec<Recall> = Vec::new();
    let mut lines = Vec::new();
    while lines.len() < len {
        let roll = rng.below(100);
        if roll < 40 || recalls.is_empty() {
            let n = match rng.below(20) {
                0 if !recalls.is_empty() => rng.pick(&recalls).0,
                _ => recalls.len() as u32 + 1,
            };
            let recall = (
                n,
                rng.pick(&["a", "b"]),
                rng.pick(&INTENTS),
                rng.pick(&WORKS),
            );
            lines.push(exposure(n, recall.1, recall.2, recall.3));
            recalls.push(recall);
        } else if roll < 88 {
            let (n, agent, intent, work) = rng.pick(&recalls);
            let n = if rng.below(15) == 0 { n + 5000 } else { n };
            lines.push(feedback(n, agent, intent, work, rng.pick(&EFFECTS)));
        } else {
            lines.push(
                rng.pick(&["", "{\"v\":1,\"kind\":\"ex", "{\"v\":3}", "{\"v\":1}"])
                    .into(),
            );
        }
    }
    lines
}

/// The property that matters most: what the replay predicted for a recall
/// never depends on a line after that recall's exposure. So the predictions
/// for any prefix of a file are the first ones for the whole file.
#[test]
fn a_prediction_ignores_everything_after_its_recall() {
    let mut rng = Rng(0x380_380_380);
    let (mut informed, mut joined, mut unused) = (0, 0, 0);
    for _ in 0..40 {
        let log = random_log(&mut rng, 120);
        let whole = replay_of(&log);
        for cut in 0..=log.len() {
            let prefix = replay_of(&log[..cut]);
            let n = prefix.predictions.len();
            assert_eq!(
                prefix.predictions[..],
                whole.predictions[..n],
                "cut at {cut}"
            );
        }
        // And the first prediction of every log is the prior.
        close(whole.predictions[0].p, 0.5);
        informed += whole.predictions.iter().filter(|p| p.p != 0.5).count();
        joined += whole.joins.joined;
        let joins = whole.joins;
        unused += joins.orphans + joins.for_repeated + joins.second;
    }
    // The logs exercise what they are for.
    assert!(informed > 500 && joined > 500 && unused > 100);
}

#[test]
fn the_same_file_twice_changes_no_estimate() {
    let mut rng = Rng(0x190);
    let log = random_log(&mut rng, 200);
    let once = replay_of(&log);
    let twice = replay_of(&[log.clone(), log].concat());
    let n = once.predictions.len();
    assert_eq!(twice.predictions, once.predictions);
    assert_eq!(twice.joins.joined, once.joins.joined);
    assert_eq!(twice.scores, once.scores);
    assert!(twice.joins.repeated_exposures >= n as u64);
    for intent in [
        Some(Intent::CheckConstraint),
        Some(Intent::ResumeWork),
        None,
    ] {
        for work in ["pa ra t1 o1", "pa rb t3 o2", "pb - - o1"] {
            close(
                estimate(&twice, intent, work),
                estimate(&once, intent, work),
            );
        }
    }
    assert_eq!(
        twice.coverage(|_, _, _| true),
        once.coverage(|_, _, _| true)
    );
}

// ---- lines written by the library ----------------------------------------

/// A synthetic node id: `a00000NN-…`, so its 8 characters name it.
fn node(n: u128) -> NodeId {
    NodeId(Uuid::from_u128(((0xa000_0000 + n) << 96) | n))
}

fn hit(pos: usize, n: u128, how: How) -> Shown {
    Shown {
        pos,
        session: "s1".into(),
        node: node(n),
        also: Vec::new(),
        how,
    }
}

/// A feedback table and the lines it wrote, as `lambo serve --feedback`
/// would append them.
struct Rig {
    table: Table,
    lines: Vec<String>,
    start: Instant,
    calls: u64,
}

const W1: &str = "[work project=proj-a repo=repo-a ticket=t-1 objective=obj-1]";
const W2: &str = "[work project=proj-a repo=repo-a ticket=t-2 objective=obj-1]";
const W3: &str = "[work project=proj-b repo=none ticket=none objective=obj-2]";

impl Rig {
    fn new() -> Rig {
        Rig {
            table: Table::new(),
            lines: Vec::new(),
            start: Instant::now(),
            calls: 0,
        }
    }

    /// The time of the next call: one second after the last.
    fn at(&mut self) -> At {
        self.calls += 1;
        At {
            mono: self.start + Duration::from_secs(self.calls),
            wall: Timestamp::from_second(1_800_000_000 + self.calls as i64).unwrap(),
        }
    }

    fn recall(
        &mut self,
        agent: &str,
        intent: Option<Intent>,
        query: &str,
        shown: Vec<Shown>,
    ) -> String {
        let facts = RecallFacts {
            scope: None,
            policy: Policy {
                version: "0.0.0",
                git_sha: "0000000",
                config: [0; 32],
            },
            top_k: 5,
            max_tokens: 1000,
            returned: shown.len(),
        };
        let exposure = Exposure {
            agent: agent.into(),
            session: "s1".into(),
            intent,
            work: Work::from_query(query),
            shown,
        };
        let at = self.at();
        let mut bits = self.calls.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 20;
        let issued = self
            .table
            .issue(exposure, &facts, at, &mut || {
                bits += 1;
                bits
            })
            .expect("a handle");
        self.lines.push(issued.event.to_string());
        issued.handle.to_string()
    }

    fn judge(&mut self, agent: &str, tool: Carrier, raw: Value, at: At) -> &'static str {
        let caller = Caller {
            agent: Some(agent),
            session: "s1",
            tool,
        };
        let judged = self.table.judge(&raw, caller, at);
        self.lines
            .extend(judged.event.map(|event| event.to_string()));
        match judged.verdict {
            Verdict::Refused(reason) => reason.as_str(),
            verdict => verdict.status(),
        }
    }

    fn answer(
        &mut self,
        agent: &str,
        tool: Carrier,
        id: &str,
        effect: &str,
        pick: Option<&str>,
    ) -> &'static str {
        let mut raw = json!({"recall_id": id, "effect": effect});
        if let Some(pick) = pick {
            raw["pick"] = json!(pick);
        }
        let at = self.at();
        self.judge(agent, tool, raw, at)
    }
}

/// A small synthetic history of two agents, through the library's own
/// builders. Returns the rig and the recall that is left unanswered.
fn history() -> (Rig, String) {
    use Carrier::{Derive, Recall, RecordAction};
    let check = Some(Intent::CheckConstraint);
    let mut rig = Rig::new();
    let whole = |n| vec![hit(0, n, How::Whole)];

    let a1 = rig.recall(
        "agent-a",
        check,
        W1,
        vec![
            hit(0, 1, How::Whole),
            hit(1, 2, How::Whole),
            hit(2, 3, How::Warned),
        ],
    );
    let a2 = rig.recall("agent-a", Some(Intent::ResumeWork), W1, whole(1));
    assert_eq!(
        rig.answer("agent-a", Derive, &a1, "changed_plan", Some("a0000003")),
        "accepted"
    );
    let b1 = rig.recall("agent-b", check, W2, vec![hit(0, 4, How::Truncated)]);
    assert_eq!(
        rig.answer("agent-a", Recall, &a2, "confirmed_plan", Some("a0000001")),
        "accepted"
    );
    assert_eq!(
        rig.answer("agent-b", RecordAction, &b1, "misleading", Some("a0000004")),
        "accepted"
    );
    let a3 = rig.recall("agent-a", check, W1, whole(2));
    assert_eq!(rig.answer("agent-a", Derive, &a3, "none", None), "accepted");
    let b2 = rig.recall("agent-b", Some(Intent::FindPrecedent), W3, Vec::new());
    assert_eq!(rig.answer("agent-b", Derive, &b2, "none", None), "accepted");
    let a4 = rig.recall("agent-a", None, "no tag", whole(1));
    assert_eq!(
        rig.answer("agent-a", Recall, &a4, "unsure", None),
        "accepted"
    );

    // One recall that only draws refusals, of every kind the table has.
    let a5 = rig.recall("agent-a", check, W2, whole(4));
    let at = rig.at();
    let odd = json!({"recall_id": a5, "effect": "none", "note": "x"});
    assert_eq!(rig.judge("agent-a", Derive, odd, at), "malformed");
    assert_eq!(
        rig.answer("agent-a", Derive, &a5, "changed_plan", Some("a0000009")),
        "not_shown"
    );
    assert_eq!(
        rig.answer("agent-b", Recall, &a5, "none", None),
        "unknown_recall"
    );
    assert_eq!(
        rig.answer("agent-a", Recall, "r00000000", "none", None),
        "unknown_recall"
    );
    assert_eq!(
        rig.answer("agent-a", RecordAction, &a1, "none", None),
        "already_answered"
    );
    assert_eq!(
        rig.answer("agent-a", Derive, &a1, "changed_plan", Some("a0000003")),
        "duplicate"
    );
    let late = At {
        mono: rig.start + Duration::from_secs(25 * 60 * 60),
        ..rig.at()
    };
    let raw = json!({"recall_id": a5, "effect": "none"});
    assert_eq!(rig.judge("agent-a", Derive, raw, late), "expired");

    // Back to the first episode after another; then a pick of an id printed
    // beside the hit, in another session, by its full id.
    let a6 = rig.recall(
        "agent-a",
        check,
        W1,
        vec![hit(0, 1, How::Whole), hit(1, 2, How::Whole)],
    );
    assert_eq!(
        rig.answer("agent-a", Derive, &a6, "avoided_error", Some("a0000002")),
        "accepted"
    );
    let mut beside = hit(0, 4, How::Whole);
    beside.also.push(Also {
        session: "shared".into(),
        node: node(6),
    });
    let b3 = rig.recall("agent-b", check, W2, vec![beside]);
    let full = node(6).0.to_string();
    assert_eq!(
        rig.answer("agent-b", RecordAction, &b3, "confirmed_plan", Some(&full)),
        "accepted"
    );
    // Two shown ids with the same 8 characters.
    let twin = NodeId(Uuid::from_u128((0xa000_0007 << 96) | 99));
    let mut second = hit(1, 7, How::Whole);
    second.node = twin;
    let a7 = rig.recall("agent-a", check, "", vec![hit(0, 7, How::Whole), second]);
    assert_eq!(
        rig.answer("agent-a", Derive, &a7, "changed_plan", Some("a0000007")),
        "ambiguous_pick"
    );
    let full = twin.0.to_string();
    assert_eq!(
        rig.answer("agent-a", Derive, &a7, "changed_plan", Some(&full)),
        "accepted"
    );
    let a8 = rig.recall("agent-a", Some(Intent::VerifyClaim), W1, whole(1));
    (rig, a8)
}

#[test]
fn lines_from_the_librarys_builders_are_all_read() {
    let (rig, _) = history();
    let replay = replay_of(&rig.lines);
    assert_eq!(replay.lines, rig.lines.len() as u64);
    assert_eq!(
        replay.skipped,
        replay::Skipped::default(),
        "a line was not read"
    );
    let joins = replay.joins;
    assert_eq!((joins.exposure_lines, joins.feedback_lines), (11, 9));
    assert_eq!((joins.joined, joins.picks, joins.also_picks), (9, 6, 1));
    assert_eq!(replay.refused_lines, 7);
    assert_eq!(joins.judged_without_work, 1);
    assert_eq!(replay.misleading.len(), 1);
    assert_eq!(replay.misleading[0].2, node(4).0.to_string());

    // check_constraint: episode W1 has 1, 0, 1 (mean 2/3) and W2 has 0, 1
    // (mean 1/2). global: n 2, S 7/6, so (1 + 7/6) / 4 = 13/24.
    let check = Some(Intent::CheckConstraint);
    close(replay.estimate(check, None).0, 13.0 / 24.0);
    // project proj-a: the same two episodes, so (4 * 13/24 + 7/6) / 6 = 5/9.
    close(estimate(&replay, check, "proj-a - - -"), 5.0 / 9.0);
    // find_precedent: one episode of mean 0, so 1/3; its project is
    // (4 * 1/3 + 0) / 5 = 4/15, and its absent repo ends the levels.
    close(
        estimate(&replay, Some(Intent::FindPrecedent), "proj-b - - obj-2"),
        4.0 / 15.0,
    );

    let all = replay.coverage(|_, _, _| true);
    assert_eq!(
        (all.recalls, all.feedback, all.judged, all.helped),
        (11, 9, 8, 5)
    );
    assert_eq!((all.unsure, all.refused_only, all.silent), (1, 1, 1));
    assert_eq!(replay.coverage(|_, tagged, _| !tagged).recalls, 2);
    assert_eq!(replay.coverage(|_, _, showed| !showed).recalls, 1);
    assert_eq!(replay.scores_of(Thread::Revisited).scored, 2);
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/feedback")
        .join(name)
}

/// The fixture: the history above, with the lines a real file can also hold.
fn fixture_lines() -> Vec<String> {
    let (mut rig, open) = history();
    let mut lines = rig.lines.clone();
    let torn = lines[0][..60].to_string();
    // A file of another run, whose exposure line was dropped: an orphan.
    let (other, _) = history();
    let orphan = other
        .lines
        .iter()
        .find(|line| line.contains("\"kind\":\"feedback\""));
    lines.insert(4, torn.clone());
    lines[9] = format!("{torn}{}", lines[9]);
    lines.push(String::new());
    lines.push(r#"{"v":1,"ts":"2027-01-15T08:00:40+00:00","kind":"call"}"#.to_string());
    lines.push(r#"{"v":2,"ts":"2027-01-15T08:00:41+00:00","kind":"exposure"}"#.to_string());
    lines.push(
        r#"{"v":1,"ts":"2027-01-15T08:00:42+00:00","kind":"feedback","effect":"none"}"#.to_string(),
    );
    let orphan = orphan.expect("a feedback line");
    let id = orphan.find("\"recall_id\":\"r").expect("a recall id") + 14;
    let other_id: String = orphan[id..id + 8].chars().rev().collect();
    lines.push(format!("{}{other_id}{}", &orphan[..id], &orphan[id + 8..]));
    // The last exposure once more, as in a file that overlaps the one before
    // it, and then its feedback.
    let again = lines.iter().find(|line| line.contains(&open));
    lines.push(again.expect("its exposure line").clone());
    assert_eq!(
        rig.answer(
            "agent-a",
            Carrier::Derive,
            &open,
            "confirmed_plan",
            Some("a0000001")
        ),
        "accepted"
    );
    lines.push(rig.lines.pop().unwrap());
    lines
}

fn pinned(name: &str, built: &str) {
    let path = fixture(name);
    if std::env::var_os("LAMBO_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, built).expect("write the fixture");
    }
    let committed = std::fs::read_to_string(&path).expect("the fixture is there");
    assert_eq!(committed, built, "{path:?} is not what the test builds");
}

/// The committed event file is what the library writes today, and its report
/// is the committed one. Both are synthetic.
#[test]
fn the_fixture_and_its_report_are_pinned() {
    let lines = fixture_lines();
    pinned("events.jsonl", &(lines.join("\n") + "\n"));
    let replay = replay_of(&lines);
    let skipped = replay.skipped;
    assert_eq!(
        (skipped.blank, skipped.unparsed, skipped.other_version),
        (1, 2, 1)
    );
    assert_eq!((skipped.unknown_kind, skipped.invalid), (1, 1));
    let joins = replay.joins;
    assert_eq!(
        (joins.orphans, joins.repeated_exposures, joins.for_repeated),
        (2, 1, 1)
    );
    // The joined line cost an exposure line, so that recall's feedback is the
    // second orphan.
    assert_eq!(
        joins.exposure_lines + joins.feedback_lines + replay.refused_lines,
        29
    );
    pinned("replay-report.txt", &replay.to_string());
}
