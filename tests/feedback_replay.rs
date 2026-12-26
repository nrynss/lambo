//! #380: the replay example under `examples/feedback_replay/` reads the
//! event file as the library writes it, never looks ahead, counts one episode
//! once, and keeps what it cannot use out of its estimate. A line read before
//! is not used again, so files that overlap change nothing.
//!
//! `fixtures/feedback/events.jsonl` is synthetic: its good lines come from
//! the library's own `Table::issue` and `Table::judge`, so a change of the
//! file's format fails here. Regenerate both fixture files with
//! `LAMBO_UPDATE_GOLDEN=1 cargo test --test feedback_replay`.

mod common;
#[path = "../examples/feedback_replay/main.rs"]
#[allow(dead_code)]
mod example;

use std::ffi::OsString;
use std::io::{Error, ErrorKind, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use lambo::feedback::{
    Also, At, Caller, Carrier, Exposure, How, Intent, Policy, RecallFacts, Shown, Table, Verdict,
    Work,
};
use lambo::time::Timestamp;
use lambo::types::NodeId;
use serde_json::{json, Value};
use uuid::Uuid;

use example::replay::{self, Coverage, Prediction, Recall, Replay, Scores, Skipped, Thread};

fn replay_of<S: AsRef<str>>(lines: &[S]) -> Replay {
    let mut replay = Replay::default();
    for line in lines {
        replay.line(line.as_ref().as_bytes());
    }
    replay
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-12, "got {got}, want {want}");
}

fn predictions(replay: &Replay) -> Vec<Prediction> {
    replay.recalls.iter().map(|r| r.prediction).collect()
}

fn joined(replay: &Replay) -> usize {
    replay.recalls.iter().filter(|r| r.effect.is_some()).count()
}

fn everything(_: &Recall) -> bool {
    true
}

fn coverage(replay: &Replay) -> Coverage {
    let all = replay.coverage(everything);
    let groups = all.judged + all.unsure + all.unusable + all.refused + all.silent;
    assert_eq!(groups, all.recalls, "the groups add up to the recalls");
    all
}

fn scores(replay: &Replay) -> Scores {
    replay.scores(everything)
}

fn scored(replay: &Replay, thread: Thread) -> u64 {
    replay.scores(|recall| recall.thread == thread).scored
}

/// The rows of a report that start with `start`.
fn rows<'a>(report: &'a str, start: &str) -> Vec<&'a str> {
    let rows = report.lines().map(str::trim);
    rows.filter(|row| row.starts_with(start)).collect()
}

/// A report without the two rows that a line read again may change.
fn but_for_lines_read(replay: &Replay) -> String {
    let report = replay.to_string();
    let rows = report.lines();
    rows.filter(|row| !row.starts_with("  read: ") && !row.starts_with("  read before"))
        .collect::<Vec<_>>()
        .join("\n")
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

/// A refusal of agent id `agent`'s feedback for recall `n`.
fn refused(n: u32, agent: &str, reason: &str) -> String {
    json!({
        "v": 1, "kind": "feedback_refused", "reason": reason, "session": "s1",
        "agent_id": agent, "carried_by": "lambo_recall", "recall_id": rid(n), "effect": "none",
    })
    .to_string()
}

/// `line` with one change to its JSON.
fn changed(line: &str, change: impl FnOnce(&mut Value)) -> String {
    let mut value = serde_json::from_str(line).expect("an event line");
    change(&mut value);
    value.to_string()
}

/// `line` with the `ts` of a second.
fn at(second: i64, line: &str) -> String {
    let ts = Timestamp::from_second(1_800_000_000 + second).unwrap();
    changed(line, |line| line["ts"] = json!(ts.to_offset_text()))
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
    let tag = tag(work);
    let work: replay::Work =
        ["project", "repo", "ticket", "objective"].map(|key| tag[key].as_str().map(str::to_string));
    replay.estimate(intent, Some(&work)).p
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
    close(replay.estimate(check, None).p, global);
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
    close(replay.estimate(None, None).p, 0.5);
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
    assert_eq!(joined(&five), 5);
    for work in ["pa ra t1 o1", "pa ra - -", "pa - - -", "pz - - -"] {
        close(estimate(&five, check, work), estimate(&once, check, work));
    }
    // One feedback: n 1, S 1, so 2/3; five would give 6/7.
    close(five.estimate(check, None).p, 2.0 / 3.0);

    // Four that helped and one that did not are one episode of mean 4/5.
    let mut mixed: Vec<String> = (1..=4)
        .flat_map(|n| answered(n, CHECK, work, "confirmed_plan"))
        .collect();
    mixed.extend(answered(5, CHECK, work, "none"));
    close(replay_of(&mixed).estimate(check, None).p, (1.0 + 0.8) / 3.0);

    // The same episode under two intents counts once for each.
    let two = [
        answered(1, CHECK, work, "changed_plan"),
        answered(2, Some("resume_work"), work, "none"),
    ]
    .concat();
    let two = replay_of(&two);
    close(two.estimate(check, None).p, 2.0 / 3.0);
    close(two.estimate(Some(Intent::ResumeWork), None).p, 1.0 / 3.0);
}

#[test]
fn missing_is_not_zero() {
    let work = Some("pa ra t1 o1");
    let lines = [
        exposure(1, "a", CHECK, work),
        exposure(2, "a", CHECK, work),
        feedback(2, "a", CHECK, work, "unsure"),
        exposure(3, "a", CHECK, work),
        refused(3, "a", "not_shown"),
    ];
    let replay = replay_of(&lines);
    let check = Some(Intent::CheckConstraint);
    close(estimate(&replay, check, "pa ra t1 o1"), 0.5);
    assert_eq!(scores(&replay).scored, 0);

    let all = coverage(&replay);
    assert_eq!((all.recalls, all.judged, all.unsure), (3, 0, 1));
    assert_eq!((all.refused, all.silent), (1, 1));

    // A rate with nothing under it is not printed.
    let report = replay.to_string();
    assert!(rows(&report, "helped").is_empty(), "{report}");
    assert!(rows(&report, "all, ").is_empty(), "{report}");
    assert!(!report.contains("NaN"), "{report}");

    // One that did not help is a 0, and moves the estimate.
    let mut lines = lines.to_vec();
    lines.extend(answered(4, CHECK, work, "none"));
    let replay = replay_of(&lines);
    close(replay.estimate(check, None).p, 1.0 / 3.0);
    let report = replay.to_string();
    assert_eq!(
        rows(&report, "helped")[0],
        "helped 0 of 1 (0.0%) of the judged"
    );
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
    let unused = replay.unused;
    assert_eq!((unused.orphans, unused.mismatched), (2, 1));
    assert_eq!((replay.recalls.len(), joined(&replay)), (1, 0));
    close(replay.estimate(Some(Intent::CheckConstraint), None).p, 0.5);
    assert_eq!(scores(&replay).scored, 0);

    // A feedback after its exposure is learned from, and a second one is not.
    let mut lines = lines.to_vec();
    lines.push(at(1, &good));
    lines.push(good.replace("changed_plan", "none"));
    let replay = replay_of(&lines);
    assert_eq!((joined(&replay), replay.unused.second), (1, 1));
    close(
        replay.estimate(Some(Intent::CheckConstraint), None).p,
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
        at(1, &exposure(2, "a", CHECK, w1)),
        feedback(2, "a", CHECK, w1, "none"),
    ];
    let replay = replay_of(&lines);
    let unused = replay.unused;
    assert_eq!((unused.repeated, unused.for_repeated), (2, 3));
    assert_eq!((replay.recalls.len(), joined(&replay)), (2, 1));
    let check = Some(Intent::CheckConstraint);
    close(replay.estimate(check, None).p, 2.0 / 3.0);
    close(estimate(&replay, check, "pb rb t2 o1"), 2.0 / 3.0);
    let all = coverage(&replay);
    assert_eq!((all.judged, all.unusable, all.silent), (1, 1, 0));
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
    // After recalls 1 and 2 the one episode has mean 1/2: global (1 + 1/2) / 3
    // = 1/2, and each level below is (4 * 1/2 + 1/2) / 5 = 1/2 too.
    assert_eq!(replay.recalls.len(), 5);
    for prediction in predictions(&replay) {
        close(prediction.p, 0.5);
    }
    let all = scores(&replay);
    assert_eq!(all.scored, 4);
    close(all.brier / 4.0, 0.25);
    close(all.log / 4.0, std::f64::consts::LN_2);
    close(all.base_brier / 4.0, 0.25);

    // Recall 1 opens an episode and 2 continues it. Recall 4 is another
    // episode, so 5 comes back to the first. Recall 3 has no tag.
    assert_eq!(scored(&replay, Thread::New), 1);
    assert_eq!(scored(&replay, Thread::Continued), 1);
    assert_eq!(scored(&replay, Thread::Revisited), 1);
    assert_eq!(scored(&replay, Thread::Untagged), 1);

    // A prediction that is not the prior: the second recall of an episode
    // whose first helped. global 2/3, then 11/15, 59/75, 311/375.
    let lines = [
        answered(1, CHECK, work, "changed_plan"),
        answered(2, CHECK, work, "none"),
    ]
    .concat();
    let replay = replay_of(&lines);
    let second = predictions(&replay)[1];
    close(second.p, 311.0 / 375.0);
    close(second.baseline, 2.0 / 3.0);
    let all = scores(&replay);
    close(all.brier, 0.25 + (311.0f64 / 375.0).powi(2));
    close(all.base_brier, 0.25 + (2.0f64 / 3.0).powi(2));
    // The first helped at 1/2, and the second did not at 311/375 and at 2/3.
    close(all.log, 2.0f64.ln() - (64.0f64 / 375.0).ln());
    close(all.base_log, 2.0f64.ln() - (1.0f64 / 3.0).ln());
}

#[test]
fn an_episode_is_the_full_tag_and_a_hole_ends_its_levels() {
    let check = Some(Intent::CheckConstraint);
    // A project and a ticket without a repo reach the project's level only:
    // global 2/3, so (4 * 2/3 + 1) / 5 there, and nothing for the ticket.
    let hole = replay_of(&answered(1, CHECK, Some("pa - t1 o1"), "changed_plan"));
    for work in ["pa - t1 o1", "pa - t2 o1", "pa - - -"] {
        close(estimate(&hole, check, work), 11.0 / 15.0);
    }
    let report = hole.to_string();
    assert_eq!(rows(&report, "check_constraint | ").len(), 2, "{report}");

    // Two objectives of one ticket are two episodes: (1 + 2) / (2 + 2).
    let two = [
        answered(1, CHECK, Some("pa ra t1 o1"), "changed_plan"),
        answered(2, CHECK, Some("pa ra t1 o2"), "changed_plan"),
    ]
    .concat();
    close(replay_of(&two).estimate(check, None).p, 3.0 / 4.0);
}

#[test]
fn an_episode_is_followed_per_agent_id_and_session() {
    let (w1, w2) = (Some("pa ra t1 o1"), Some("pa ra t2 o1"));
    let elsewhere = |n, work| {
        changed(&exposure(n, "a", CHECK, work), |line| {
            line["session"] = json!("s2");
        })
    };
    let lines = [
        exposure(1, "a", CHECK, w1),
        exposure(2, "b", CHECK, w1),
        elsewhere(3, w1),
        exposure(4, "a", CHECK, w1),
        exposure(5, "a", CHECK, w2),
        exposure(6, "a", CHECK, None),
        exposure(7, "a", CHECK, w1),
        exposure(8, "a", CHECK, w1),
        elsewhere(9, w2),
        exposure(10, "a", CHECK, w1),
    ];
    let replay = replay_of(&lines);
    let threads: Vec<Thread> = replay.recalls.iter().map(|r| r.thread).collect();
    use Thread::{Continued, New, Revisited, Untagged};
    let want = [
        New, New, New, Continued, New, Untagged, Revisited, Continued, New, Continued,
    ];
    assert_eq!(threads, want);
}

// ---- what a line must hold ------------------------------------------------

#[test]
fn a_feedback_that_differs_from_its_exposure_is_not_used() {
    let work = Some("pa ra t1 o1");
    let good = feedback(1, "a", CHECK, work, "changed_plan");
    let differs = [
        ("agent_id", json!("b")),
        ("session", json!("s2")),
        ("intent", json!("resume_work")),
        ("intent", Value::Null),
        ("work", tag("pa ra t1 o2")),
        ("work", Value::Null),
    ];
    for (key, value) in differs {
        let odd = changed(&good, |line| line[key] = value.clone());
        let replay = replay_of(&[exposure(1, "a", CHECK, work), odd]);
        assert_eq!(
            (replay.unused.mismatched, joined(&replay)),
            (1, 0),
            "{key} {value}"
        );
        assert_eq!(coverage(&replay).unusable, 1);
    }
    assert_eq!(
        joined(&replay_of(&[exposure(1, "a", CHECK, work), good])),
        1
    );
}

#[test]
fn absent_reads_as_null_and_a_tag_without_a_value_is_no_tag() {
    let null = exposure(1, "a", None, None);
    let answer = feedback(1, "a", None, None, "none");
    let absent = |line: &str| {
        changed(line, |line| {
            for key in ["intent", "work", "pick"] {
                line.as_object_mut().unwrap().remove(key);
            }
        })
    };
    let empty = |line: &str| changed(line, |line| line["work"] = tag("- - - -"));
    for (first, second) in [
        (absent(&null), answer.clone()),
        (null.clone(), absent(&answer)),
        (empty(&null), answer.clone()),
        (null.clone(), empty(&answer)),
    ] {
        let replay = replay_of(&[first, second]);
        assert_eq!(replay.skipped, Skipped::default());
        assert_eq!(joined(&replay), 1);
        assert_eq!(replay.recalls[0].thread, Thread::Untagged);
        assert!(replay.recalls[0].about.work.is_none());
    }
}

#[test]
fn a_hit_without_its_fields_makes_the_line_invalid() {
    let recall = exposure(1, "a", CHECK, None);
    let answer = feedback(1, "a", CHECK, None, "changed_plan");
    let breaks: [fn(&mut Value); 4] = [
        |hit| hit["how"] = json!("glimpsed"),
        |hit| hit["pos"] = json!("0"),
        |hit| drop(hit.as_object_mut().unwrap().remove("session")),
        |hit| drop(hit.as_object_mut().unwrap().remove("node_id")),
    ];
    for (n, cut) in breaks.into_iter().enumerate() {
        let odd = changed(&recall, |line| cut(&mut line["shown"][0]));
        assert_eq!(replay_of(&[odd]).skipped.invalid, 1, "shown, break {n}");
        let odd = changed(&answer, |line| cut(&mut line["pick"]["hit"]));
        let replay = replay_of(&[recall.clone(), odd]);
        assert_eq!(
            (replay.skipped.invalid, joined(&replay)),
            (1, 0),
            "pick, break {n}"
        );
    }
}

// ---- how the recalls were answered ----------------------------------------

#[test]
fn a_feedback_that_could_not_be_used_is_not_called_missing() {
    let work = Some("pa ra t1 o1");
    let lines = [
        // Its feedback comes before it, as when the files are in the wrong
        // order.
        feedback(1, "a", CHECK, work, "none"),
        exposure(1, "a", CHECK, work),
        // Another agent's feedback, and a refused one of its own.
        exposure(2, "a", CHECK, work),
        feedback(2, "b", CHECK, work, "none"),
        refused(2, "a", "not_shown"),
        // Its recall id is in two exposure lines.
        exposure(3, "a", CHECK, work),
        exposure(3, "b", CHECK, work),
        feedback(3, "a", CHECK, work, "none"),
        // Only refused, then nothing at all, then answered with a second
        // feedback that is not used.
        exposure(4, "a", CHECK, work),
        refused(4, "a", "not_shown"),
        exposure(5, "a", CHECK, work),
        exposure(6, "a", CHECK, work),
        feedback(6, "a", CHECK, work, "unsure"),
        feedback(6, "a", CHECK, work, "none"),
    ];
    let replay = replay_of(&lines);
    let all = coverage(&replay);
    assert_eq!((all.recalls, all.unusable), (6, 3));
    assert_eq!((all.refused, all.silent, all.unsure), (1, 1, 1));
    let report = replay.to_string();
    assert_eq!(
        rows(&report, "unsure: ")[0],
        "unsure: 1 of 6 (16.7%); only a feedback that could not be used: 3 of 6 (50.0%); \
         only a refused feedback: 1 of 6 (16.7%); no readable feedback line: 1 of 6 (16.7%)"
    );
}

#[test]
fn a_refusal_counts_only_for_its_own_caller() {
    let recall = exposure(1, "a", CHECK, None);
    let own = refused(1, "a", "not_shown");
    let session = |value: Value| changed(&own, |line| line["session"] = value);
    for (line, counted) in [
        (own.clone(), 1),
        (refused(1, "b", "foreign"), 0),
        (session(json!("s2")), 0),
        (changed(&own, |line| line["agent_id"] = Value::Null), 0),
    ] {
        let replay = replay_of(&[recall.clone(), line]);
        let all = coverage(&replay);
        assert_eq!((all.refused, all.silent), (counted, 1 - counted));
        // It is counted as a refusal either way.
        assert_eq!(replay.refused.iter().sum::<u64>(), 1);
    }
}

// ---- several files --------------------------------------------------------

#[test]
fn an_earlier_copy_of_a_file_changes_only_the_lines_read() {
    let work = Some("pa ra t1 o1");
    let monday = [
        at(1, &exposure(1, "a", CHECK, work)),
        at(2, &exposure(2, "a", CHECK, Some("pa ra t2 o1"))),
        at(3, &refused(2, "a", "not_shown")),
        String::new(),
        "{\"v\":1,\"ki".to_string(),
        r#"{"v":2}"#.to_string(),
        r#"{"v":1,"kind":"call"}"#.to_string(),
        r#"{"v":1,"kind":"exposure"}"#.to_string(),
        at(4, &exposure(3, "a", None, None)),
    ];
    // By Friday the recalls have their answers.
    let friday = [
        &monday[..],
        &[
            at(5, &feedback(1, "a", CHECK, work, "changed_plan")),
            at(6, &feedback(3, "a", None, None, "misleading")),
            at(7, &refused(2, "a", "expired")),
        ],
    ]
    .concat();
    let alone = replay_of(&friday);
    assert_eq!(joined(&alone), 2);
    let both = replay_of(&[&monday[..], &friday].concat());
    assert_eq!(both.lines, 21);
    assert_eq!(both.skipped.read_before, 9);
    assert_eq!(but_for_lines_read(&both), but_for_lines_read(&alone));
    // Also when the earlier copy was given other line ends.
    let crlf = monday.clone().map(|line| line + "\r");
    let both = replay_of(&[&crlf[..], &friday].concat());
    assert_eq!(both.skipped.read_before, 9);
    assert_eq!(but_for_lines_read(&both), but_for_lines_read(&alone));
    assert_eq!(
        rows(&both.to_string(), "read before"),
        ["read before, the same line again: 9 of 21 (42.9%)"]
    );
}

#[test]
fn lines_out_of_order_are_counted_and_the_report_warns() {
    let file = |from: u32| -> Vec<String> {
        let lines = [from, from + 1].map(|n| answered(n, CHECK, Some("pa ra t1 o1"), "none"));
        let lines = lines.concat();
        let from = i64::from(from) * 10;
        lines
            .iter()
            .zip(from..)
            .map(|(line, ts)| at(ts, line))
            .collect()
    };
    let (old, new) = (file(1), file(3));
    let warning = "So predictions may have seen later feedback";

    let right = replay_of(&[old.clone(), new.clone()].concat());
    assert_eq!(right.out_of_order, 0);
    assert!(!right.to_string().contains(warning));

    let wrong = replay_of(&[new.clone(), old.clone()].concat());
    assert_eq!(wrong.out_of_order, 4);
    let report = wrong.to_string();
    let row = rows(&report, "out of order");
    assert_eq!(row, ["out of order by their ts: 4 of 8 (50.0%)"]);
    assert!(report.contains(warning), "{report}");

    // A line read before is not one, nor is one of the same time, nor one
    // whose ts is missing or no time. An offset is read.
    let same = changed(&new[3], |line| line["recall_id"] = json!(rid(9)));
    let ts = |ts: &str| changed(&same, |line| line["ts"] = json!(ts));
    let fine = [new.clone(), new.clone(), vec![same.clone()]].concat();
    assert_eq!(replay_of(&fine).out_of_order, 0);
    let odd = [
        ts("yesterday"),
        exposure(8, "a", CHECK, None),
        // 08:00:33 UTC is the last of `new`; these are after and before it.
        ts("2027-01-15T07:00:34-01:00"),
        ts("2027-01-15T09:00:32+01:00"),
    ];
    assert_eq!(replay_of(&[new, odd.to_vec()].concat()).out_of_order, 1);
}

// ---- the report ------------------------------------------------------------

#[test]
fn what_counted_nothing_is_not_listed() {
    let report = Replay::default().to_string();
    assert_eq!(
        rows(&report, "not listed: nothing counted").len(),
        9,
        "{report}"
    );
    let one = replay_of(&[exposure(1, "a", CHECK, None)]).to_string();
    for report in [report, one] {
        assert!(!report.contains(" of 0 "), "{report}");
        assert!(!report.contains("NaN"), "{report}");
        // The one 0 that says something: a recall without a feedback.
        let zeros = report.lines().filter(|row| row.contains(": 0 of "));
        assert_eq!(zeros.count(), 0, "{report}");
    }
}

#[test]
fn the_longest_lists_are_cut_and_say_so() {
    // 25 tickets, each its own episode and memory; the first memory is picked
    // three times and the second twice.
    let mut lines = Vec::new();
    let mut n = 0;
    for ticket in 0..25 {
        let work = format!("pa ra t{ticket:02} o1");
        let effects: &[&str] = match ticket {
            0 => &["misleading", "changed_plan", "changed_plan"],
            1 => &["misleading", "misleading"],
            _ => &["avoided_error"],
        };
        for effect in effects {
            n += 1;
            let [recall, answer] = answered(n, CHECK, Some(&work), effect);
            lines.push(recall);
            lines.push(changed(&answer, |line| {
                line["pick"]["node_id"] = json!(format!("n{ticket:02}"));
            }));
        }
    }
    let report = replay_of(&lines).to_string();
    let levels = rows(&report, "check_constraint | ");
    assert_eq!(levels.len(), 20);
    assert!(levels[0].starts_with("check_constraint | global: n 25, S 23.667, p "));
    assert!(levels[1].starts_with("check_constraint | project=pa: n 25, "));
    assert!(levels[2].starts_with("check_constraint | project=pa repo=ra: n 25, "));
    assert!(levels[3].starts_with("check_constraint | project=pa repo=ra ticket=t00: n 1, "));
    // 28 levels and 25 memories.
    assert_eq!(
        rows(&report, "and ")[1..],
        ["and 8 more, not listed", "and 5 more, not listed"]
    );
    assert!(report.contains("\nPicks per memory (memories picked: 25)\n"));
    let memories = rows(&report, "n");
    let memories: Vec<&str> = memories
        .into_iter()
        .filter(|row| row.contains(" in s1: "))
        .collect();
    assert_eq!(memories.len(), 20);
    assert_eq!(memories[0], "n00 in s1: 3 (changed_plan 2, misleading 1)");
    assert_eq!(memories[1], "n01 in s1: 2 (misleading 2)");
    assert_eq!(memories[19], "n19 in s1: 1 (avoided_error 1)");
    // Every misleading report is there to be checked.
    let want = [(1, "n00"), (4, "n01"), (5, "n01")]
        .map(|(n, node)| format!("recall {}: {node} in s1", rid(n)));
    assert_eq!(rows(&report, "recall r"), want);
}

#[test]
fn an_id_beside_the_hit_is_told_by_its_session_too() {
    let recall = exposure(1, "a", CHECK, None);
    let answer = feedback(1, "a", CHECK, None, "changed_plan");
    let beside = changed(&answer, |line| line["pick"]["session"] = json!("s2"));
    for (answer, want) in [(answer, 0), (beside, 1)] {
        let report = replay_of(&[recall.clone(), answer]).to_string();
        assert_eq!(rows(&report, "picks of an id beside").len(), want);
    }
}

#[test]
fn the_report_holds_no_control_character_of_a_file() {
    let odd = "x\u{1b}[31m\r\u{9b}2J\u{202e}y";
    let set = |line: &str| {
        changed(line, |line| {
            line["session"] = json!(odd);
            line["work"]["project"] = json!(odd);
            if line["kind"] == "feedback" {
                line["pick"]["session"] = json!(odd);
                line["pick"]["node_id"] = json!(odd);
            }
        })
    };
    let lines = answered(1, CHECK, Some("pa ra t1 o1"), "misleading");
    let replay = replay_of(&lines.map(|line| set(&line)));
    let report = replay.to_string();
    assert_eq!(rows(&report, "recall r").len(), 1);
    let bad = |c: char| (c.is_control() && c != '\n') || c == '\u{202e}';
    assert!(!report.contains(bad), "{report:?}");
    assert!(report.contains("project=x\\u{1b}[31m\\r\\u{9b}2J\\u{202e}y"));
}

// ---- the program -----------------------------------------------------------

/// Run the example on `args`: its exit status, output and errors.
fn run(args: &[OsString]) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = example::run(args, &mut out, &mut err);
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (status, text(out), text(err))
}

#[test]
fn files_are_read_in_the_order_given_to_their_last_byte() {
    let dir = common::ScratchDir::new("lambo-feedback-replay");
    let work = Some("pa ra t1 o1");
    let file = |name: &str, lines: &[String]| -> OsString {
        let path = dir.join(name);
        // No line feed at the end, as when the last write was cut short.
        std::fs::write(&path, lines.join("\n")).unwrap();
        path.into()
    };
    let [recall, answer] = answered(1, CHECK, work, "changed_plan");
    let (old, new) = ([recall], [answer, exposure(2, "a", CHECK, work)]);
    // In the other order the answer would be an orphan.
    let (status, out, err) = run(&[file("b", &old), file("a", &new)]);
    let whole = replay_of(&[&old[..], &new].concat());
    assert_eq!((whole.recalls.len(), joined(&whole)), (2, 1));
    assert_eq!((status, err.as_str()), (0, ""));
    assert_eq!(out, format!("files read: 2\n{whole}"));
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_fails_the_run() {
    let dir = common::ScratchDir::new("lambo-feedback-replay");
    let there = dir.join("there.jsonl");
    std::fs::write(&there, "").unwrap();
    let missing = dir.join("missing.jsonl");
    let (status, out, err) = run(&[there.into(), missing.into()]);
    assert_eq!((status, out.as_str()), (1, ""));
    assert!(
        err.contains("cannot read") && err.contains("missing.jsonl"),
        "{err}"
    );

    let (status, out, err) = run(&[]);
    assert_eq!((status, out.as_str()), (2, ""));
    assert!(err.starts_with("usage: "));
    let (status, out, err) = run(&["--help".into()]);
    assert_eq!((status, err.as_str()), (0, ""));
    assert!(out.starts_with("usage: "));
}

/// A reader that is gone, or a disk that is full.
struct Closed(ErrorKind);

impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(Error::from(self.0))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_closed_pipe_ends_the_report_quietly() {
    let args = [fixture("events.jsonl").into()];
    let mut err = Vec::new();
    let status = example::run(&args, &mut Closed(ErrorKind::BrokenPipe), &mut err);
    assert_eq!((status, err.len()), (0, 0));
    let status = example::run(&args, &mut Closed(ErrorKind::StorageFull), &mut err);
    assert_eq!(status, 1);
    assert!(String::from_utf8(err).unwrap().contains("cannot write"));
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

/// A log of recalls, feedback in any order and for any recall, refusals,
/// repeated recall ids, orphans and lines that are not events. Every event
/// has its own `ts`, as in a real file.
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
        let now = lines.len() as i64;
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
            lines.push(at(now, &exposure(n, recall.1, recall.2, recall.3)));
            recalls.push(recall);
        } else if roll < 82 {
            let (n, agent, intent, work) = rng.pick(&recalls);
            let n = if rng.below(15) == 0 { n + 5000 } else { n };
            let line = feedback(n, agent, intent, work, rng.pick(&EFFECTS));
            lines.push(at(now, &line));
        } else if roll < 88 {
            let (n, agent, ..) = rng.pick(&recalls);
            let reason = rng.pick(&["not_shown", "expired"]);
            lines.push(at(now, &refused(n, agent, reason)));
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
    let (mut informed, mut answers, mut unused) = (0, 0, 0);
    for _ in 0..40 {
        let log = random_log(&mut rng, 120);
        let replay = replay_of(&log);
        let whole = predictions(&replay);
        for cut in 0..=log.len() {
            let prefix = predictions(&replay_of(&log[..cut]));
            assert_eq!(prefix, whole[..prefix.len()], "cut at {cut}");
        }
        // And the first prediction of every log is the prior.
        close(whole[0].p, 0.5);
        informed += whole.iter().filter(|p| p.p != 0.5).count();
        answers += joined(&replay);
        let why = replay.unused;
        unused += why.orphans + why.for_repeated + why.second;
    }
    // The logs exercise what they are for.
    assert!(informed > 500 && answers > 500 && unused > 100);
}

#[test]
fn the_same_file_twice_is_the_file_once() {
    let mut rng = Rng(0x190);
    let (mut refusals, mut repeated) = (0, 0);
    for _ in 0..20 {
        let log = random_log(&mut rng, 120);
        let once = replay_of(&log);
        let twice = replay_of(&[log.clone(), log].concat());
        assert_eq!(twice.skipped.read_before, once.skipped.read_before + 120);
        assert_eq!(predictions(&twice), predictions(&once));
        assert_eq!(but_for_lines_read(&twice), but_for_lines_read(&once));
        refusals += once.refused.iter().sum::<u64>();
        repeated += once.unused.for_repeated;
    }
    assert!(refusals > 50 && repeated > 20);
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
    assert_eq!(replay.skipped, Skipped::default(), "a line was not read");
    assert_eq!(replay.unused, replay::Unused::default());
    assert_eq!(replay.out_of_order, 0);
    assert_eq!((replay.recalls.len(), joined(&replay)), (11, 9));
    assert_eq!(replay.refused, [1; 7]);
    assert_eq!(scored(&replay, Thread::Untagged), 1);
    let report = replay.to_string();
    let beside = "picks of an id beside the hit (also): 1 of 6 (16.7%)";
    assert_eq!(rows(&report, "picks of an id"), [beside]);
    let misleading = rows(&report, "recall r");
    assert_eq!(misleading.len(), 1);
    assert!(misleading[0].ends_with(&format!(": {} in s1", node(4).0)));

    // check_constraint: episode W1 has 1, 0, 1 (mean 2/3) and W2 has 0, 1
    // (mean 1/2). global: n 2, S 7/6, so (1 + 7/6) / 4 = 13/24.
    let check = Some(Intent::CheckConstraint);
    close(replay.estimate(check, None).p, 13.0 / 24.0);
    // project proj-a: the same two episodes, so (4 * 13/24 + 7/6) / 6 = 5/9.
    close(estimate(&replay, check, "proj-a - - -"), 5.0 / 9.0);
    // find_precedent: one episode of mean 0, so 1/3; its project is
    // (4 * 1/3 + 0) / 5 = 4/15, and its absent repo ends the levels.
    close(
        estimate(&replay, Some(Intent::FindPrecedent), "proj-b - - obj-2"),
        4.0 / 15.0,
    );

    let all = coverage(&replay);
    assert_eq!((all.recalls, all.judged, all.helped), (11, 8, 5));
    assert_eq!((all.unsure, all.refused, all.silent), (1, 1, 1));
    assert_eq!(replay.coverage(|r| r.about.work.is_none()).recalls, 2);
    assert_eq!(replay.coverage(|r| !r.showed).recalls, 1);
    assert_eq!(scored(&replay, Thread::Revisited), 2);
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
    // From a file of another run, an earlier line whose exposure line was
    // dropped: an orphan.
    let (other, _) = history();
    let orphan = other
        .lines
        .iter()
        .find(|line| line.contains("\"kind\":\"feedback\""));
    lines.insert(4, torn.clone());
    lines[9] = format!("{torn}{}", lines[9]);
    lines.push(String::new());
    for junk in [
        r#"{"v":1,"kind":"call"}"#,
        r#"{"v":2,"kind":"exposure"}"#,
        r#"{"v":1,"kind":"feedback","effect":"none"}"#,
    ] {
        let ts = rig.at().wall.to_offset_text();
        lines.push(changed(junk, |line| line["ts"] = json!(ts)));
    }
    let orphan = orphan.expect("a feedback line");
    let id = orphan.find("\"recall_id\":\"r").expect("a recall id") + 14;
    let other_id: String = orphan[id..id + 8].chars().rev().collect();
    lines.push(format!("{}{other_id}{}", &orphan[..id], &orphan[id + 8..]));
    // The last exposure once more, as in a later copy of the file, which then
    // holds its feedback.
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
    assert_eq!((skipped.read_before, replay.out_of_order), (1, 1));
    // The joined line cost an exposure line, so that recall's feedback is the
    // second orphan.
    assert_eq!(replay.unused.orphans, 2);
    assert_eq!((replay.recalls.len(), joined(&replay)), (10, 9));
    pinned("replay-report.txt", &replay.to_string());
}
