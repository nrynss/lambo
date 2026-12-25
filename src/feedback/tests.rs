use std::collections::BTreeSet;

use proptest::prelude::*;
use uuid::Uuid;

use super::*;
use crate::test_util::props;

/// Two ids that share their first 8 hex characters, and one that does not.
const TWIN_A: u128 = 0xab12cd34_0000_4000_8000_000000000001;
const TWIN_B: u128 = 0xab12cd34_0000_4000_8000_000000000002;
const LONE: u128 = 0x11111111_0000_4000_8000_000000000003;
const UNSEEN: u128 = 0x22222222_0000_4000_8000_000000000004;
const FAR: u128 = 0x33333333_0000_4000_8000_000000000005;

fn node(id: u128) -> NodeId {
    NodeId(Uuid::from_u128(id))
}

fn full(id: u128) -> String {
    node(id).0.to_string()
}

fn short(id: u128) -> String {
    crate::recall::format::short_id(node(id))
}

fn at(base: Instant, secs: u64) -> At {
    At {
        mono: base + Duration::from_secs(secs),
        wall: Timestamp::UNIX_EPOCH,
    }
}

fn shown(session: &str, ids: &[u128]) -> Vec<Shown> {
    ids.iter()
        .enumerate()
        .map(|(pos, id)| Shown {
            pos,
            session: session.into(),
            node: node(*id),
            also: Vec::new(),
            how: How::Whole,
        })
        .collect()
}

fn exposure(agent: &str, session: &str, ids: &[u128]) -> Exposure {
    Exposure {
        agent: agent.into(),
        session: session.into(),
        intent: Some(Intent::CheckConstraint),
        work: None,
        shown: shown(session, ids),
    }
}

fn facts() -> RecallFacts {
    RecallFacts {
        scope: None,
        policy: Policy {
            version: "0.0.0",
            git_sha: "unknown",
            config: [7; 32],
        },
        top_k: 5,
        max_tokens: 500,
        returned: 3,
    }
}

fn caller<'a>(agent: &'a str, session: &'a str) -> Caller<'a> {
    Caller {
        agent: Some(agent),
        session,
        tool: Carrier::Derive,
    }
}

fn fb(handle: Handle, pick: Option<&str>, effect: &str) -> Value {
    match pick {
        Some(pick) => json!({ "recall_id": handle.to_string(), "pick": pick, "effect": effect }),
        None => json!({ "recall_id": handle.to_string(), "effect": effect }),
    }
}

/// A table with one recall by `claude` in `lambo` at time 0 that showed the
/// twins and the lone hit.
fn one_recall() -> (Table, Handle, Instant) {
    let base = Instant::now();
    let mut table = Table::new();
    let issued = table
        .issue(
            exposure("claude", "lambo", &[TWIN_A, TWIN_B, LONE]),
            &facts(),
            at(base, 0),
            &mut || 0x12_3456_789a,
        )
        .expect("an empty table issues");
    (table, issued.handle, base)
}

fn refused(reason: Refusal) -> Verdict {
    Verdict::Refused(reason)
}

// ---------------------------------------------------------------------------
// The rows of the answer table
// ---------------------------------------------------------------------------

#[test]
fn a_shown_hit_is_accepted_by_its_full_id_and_by_its_short_one() {
    for pick in [full(TWIN_B), short(LONE), short(LONE).to_uppercase()] {
        let (mut table, handle, base) = one_recall();
        let judged = table.judge(
            &fb(handle, Some(&pick), "changed_plan"),
            caller("claude", "lambo"),
            at(base, 5),
        );
        assert_eq!(judged.verdict, Verdict::Accepted, "pick {pick}");
        let event = judged.event.expect("an acceptance is written");
        let want = if pick == full(TWIN_B) { TWIN_B } else { LONE };
        assert_eq!(event["kind"], KIND_FEEDBACK);
        assert_eq!(event["pick"]["node_id"], full(want));
        assert_eq!(event["pick"]["hit"]["node_id"], full(want));
        assert_eq!(event["effect"], "changed_plan");
        assert_eq!(event["carried_by"], "lambo_derive");
        assert_eq!(event["recall_id"], handle.to_string());
        assert_eq!(event["intent"], "check_constraint");
    }
}

#[test]
fn feedback_without_a_pick_is_accepted_for_none_and_unsure() {
    for effect in ["none", "unsure"] {
        let (mut table, handle, base) = one_recall();
        let judged = table.judge(
            &fb(handle, None, effect),
            caller("claude", "lambo"),
            at(base, 5),
        );
        assert_eq!(judged.verdict, Verdict::Accepted);
        assert_eq!(judged.event.expect("written")["pick"], Value::Null);
    }
}

/// The verdict on `raw` as the first feedback for the handle of a fresh
/// [`one_recall`], sent by its owner. `raw` is given the handle's text.
fn first_verdict(raw: impl Fn(String) -> Value) -> Verdict {
    let (mut table, handle, base) = one_recall();
    let raw = raw(handle.to_string());
    table
        .judge(&raw, caller("claude", "lambo"), at(base, 5))
        .verdict
}

#[test]
fn unsure_takes_a_pick() {
    let (mut table, handle, base) = one_recall();
    let judged = table.judge(
        &fb(handle, Some(&short(LONE)), "unsure"),
        caller("claude", "lambo"),
        at(base, 5),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
    assert_eq!(judged.event.expect("written")["pick"]["hit"]["pos"], 2);
}

#[test]
fn every_effect_but_none_and_unsure_needs_a_pick() {
    for effect in [
        "changed_plan",
        "confirmed_plan",
        "avoided_error",
        "misleading",
    ] {
        let without = first_verdict(|id| json!({ "recall_id": id, "effect": effect }));
        assert_eq!(without, refused(Refusal::Malformed), "{effect}");
        let with =
            first_verdict(|id| json!({ "recall_id": id, "effect": effect, "pick": full(LONE) }));
        assert_eq!(with, Verdict::Accepted, "{effect}");
    }
}

#[test]
fn a_pick_of_null_is_no_pick() {
    for effect in ["none", "unsure"] {
        let verdict =
            first_verdict(|id| json!({ "recall_id": id, "effect": effect, "pick": null }));
        assert_eq!(verdict, Verdict::Accepted, "{effect}");
    }
}

#[test]
fn spaces_around_a_value_are_not_part_of_it() {
    let lone = short(LONE);
    let handle = first_verdict(
        |id| json!({ "recall_id": format!(" {id}\n"), "effect": "changed_plan", "pick": lone }),
    );
    assert_eq!(handle, Verdict::Accepted, "recall_id");
    let effect =
        first_verdict(|id| json!({ "recall_id": id, "effect": "\tchanged_plan ", "pick": lone }));
    assert_eq!(effect, Verdict::Accepted, "effect");
    let pick = first_verdict(
        |id| json!({ "recall_id": id, "effect": "changed_plan", "pick": format!(" {lone} ") }),
    );
    assert_eq!(pick, Verdict::Accepted, "pick");
    assert_eq!(
        IntentField::read(Some(&json!(" resume_work\n"))),
        IntentField::Known(Intent::ResumeWork)
    );
}

/// The keys count too: `recall_id`, `effect`, `pick` and their values, with
/// spaces after the pick to reach the size.
#[test]
fn a_feedback_of_1024_bytes_is_read_and_one_of_1025_is_not() {
    let sized = |bytes: usize| {
        first_verdict(|id| {
            let lone = full(LONE);
            let text = ["recall_id", &id, "effect", "unsure", "pick", &lone].concat();
            let pick = format!("{lone}{}", " ".repeat(bytes - text.len()));
            json!({ "recall_id": id, "effect": "unsure", "pick": pick })
        })
    };
    assert_eq!(sized(1024), Verdict::Accepted);
    assert_eq!(sized(1025), refused(Refusal::Malformed));
}

#[test]
fn a_shape_that_is_not_a_feedback_is_malformed() {
    let (mut table, handle, base) = one_recall();
    let id = handle.to_string();
    let lone = full(LONE);
    let cases = [
        json!("changed_plan"),
        json!([{ "recall_id": id, "effect": "none" }]),
        json!({}),
        json!({ "recall_id": id }),
        json!({ "effect": "none" }),
        json!({ "recall_id": id, "effect": "helped" }),
        json!({ "recall_id": "r17", "effect": "none" }),
        json!({ "recall_id": short(LONE), "effect": "none" }),
        json!({ "recall_id": id, "effect": "none", "note": "it helped" }),
        json!({ "recall_id": id, "effect": "none", "pick": lone }),
        json!({ "recall_id": id, "effect": "changed_plan" }),
        json!({ "recall_id": id, "effect": "changed_plan", "pick": null }),
        json!({ "recall_id": id, "effect": "changed_plan", "pick": 0 }),
        json!({ "recall_id": id, "effect": "changed_plan", "pick": "the first one" }),
        json!({ "recall_id": id, "effect": "changed_plan", "pick": "ab12cd3" }),
        json!({ "recall_id": id, "effect": ["none"] }),
        json!({ "recall_id": id, "effect": "unsure", "pick": format!("{lone}{}", " ".repeat(1024)) }),
    ];
    for raw in cases {
        let judged = table.judge(&raw, caller("claude", "lambo"), at(base, 5));
        assert_eq!(judged.verdict, refused(Refusal::Malformed), "{raw}");
        assert_eq!(judged.event.expect("written")["reason"], "malformed");
    }
    // None of them used the handle up.
    let judged = table.judge(
        &fb(handle, None, "none"),
        caller("claude", "lambo"),
        at(base, 6),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
}

#[test]
fn a_malformed_feedback_keeps_only_the_handle_and_the_effect_that_parsed() {
    let (mut table, handle, base) = one_recall();
    let raw = json!({ "recall_id": handle.to_string(), "effect": "misleading", "note": "prose" });
    let event = table
        .judge(&raw, caller("claude", "lambo"), at(base, 5))
        .event
        .expect("written");
    assert_eq!(event["recall_id"], handle.to_string());
    assert_eq!(event["effect"], "misleading");
    let raw = json!({ "recall_id": "not a handle", "effect": "prose", "pick": "prose" });
    let event = table
        .judge(&raw, caller("claude", "lambo"), at(base, 5))
        .event
        .expect("written");
    assert!(event.get("recall_id").is_none() && event.get("effect").is_none());
}

/// The bug this guards against: a refusal that the operator cannot trace, or
/// one that names the handle's owner where the caller belongs.
#[test]
fn a_refused_line_names_the_caller_and_its_tool() {
    let (mut table, handle, base) = one_recall();
    let line = |reason: &str, agent: Value, tool: &str| {
        json!({
            "v": EVENT_VERSION,
            "ts": Timestamp::UNIX_EPOCH.to_offset_text(),
            "kind": "feedback_refused",
            "reason": reason,
            "session": "general",
            "agent_id": agent,
            "carried_by": tool,
            "recall_id": handle.to_string(),
            "effect": "none",
        })
    };
    let codex = Caller {
        agent: Some("codex"),
        session: "general",
        tool: Carrier::RecordAction,
    };
    let foreign = table.judge(&fb(handle, None, "none"), codex, at(base, 5));
    assert_eq!(
        foreign.event,
        Some(line("foreign", json!("codex"), "lambo_record_action"))
    );
    let nobody = Caller {
        agent: None,
        session: "general",
        tool: Carrier::Recall,
    };
    let malformed = fb(handle, Some("the first one"), "none");
    let malformed = table.judge(&malformed, nobody, at(base, 5));
    assert_eq!(
        malformed.event,
        Some(line("malformed", Value::Null, "lambo_recall"))
    );
}

#[test]
fn a_handle_never_issued_is_unknown() {
    let (mut table, handle, base) = one_recall();
    let other = Handle::from_bits(1);
    assert_ne!(other, handle);
    let judged = table.judge(
        &fb(other, None, "none"),
        caller("claude", "lambo"),
        at(base, 5),
    );
    assert_eq!(judged.verdict, refused(Refusal::UnknownRecall));
    let event = judged.event.expect("written");
    assert_eq!(event["reason"], "unknown");
    assert_eq!(event["recall_id"], other.to_string());
}

/// The bug this guards against: an answer that tells a caller that a handle
/// it guessed is live for another agent or in another session.
#[test]
fn foreign_and_unknown_look_the_same() {
    let (mut table, handle, base) = one_recall();
    let unknown = table.judge(
        &fb(Handle::from_bits(1), Some(&short(LONE)), "changed_plan"),
        caller("claude", "lambo"),
        at(base, 5),
    );
    let callers = [
        caller("codex", "lambo"),
        caller("claude", "general"),
        Caller {
            agent: None,
            session: "lambo",
            tool: Carrier::Derive,
        },
    ];
    for foreign in callers {
        let judged = table.judge(
            &fb(handle, Some(&short(LONE)), "changed_plan"),
            foreign,
            at(base, 5),
        );
        assert_eq!(judged.verdict, unknown.verdict);
        assert_eq!(judged.verdict.wire(), unknown.verdict.wire());
        assert_eq!(
            judged.verdict.wire(),
            json!({ "status": "refused", "reason": "unknown_recall" })
        );
        // The file tells them apart, for the operator.
        assert_eq!(judged.event.expect("written")["reason"], "foreign");
    }
    // The owner's feedback is still accepted afterwards.
    let judged = table.judge(
        &fb(handle, Some(&short(LONE)), "changed_plan"),
        caller("claude", "lambo"),
        at(base, 6),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
}

/// The bug this guards against: an answer that tells another caller that a
/// handle was answered, or how, or that it has expired.
#[test]
fn the_owner_is_checked_before_the_answer_and_before_the_age() {
    let (mut table, handle, base) = one_recall();
    let answer = fb(handle, Some(&short(LONE)), "changed_plan");
    let other = fb(handle, None, "none");
    let late = at(base, 2 * LIFETIME.as_secs());
    let strangers = [caller("codex", "lambo"), caller("claude", "general")];
    for stranger in strangers {
        let judged = table.judge(&answer, stranger, late);
        assert_eq!(judged.verdict, refused(Refusal::UnknownRecall), "expired");
    }
    let mine = table.judge(&answer, caller("claude", "lambo"), at(base, 5));
    assert_eq!(mine.verdict, Verdict::Accepted);
    for stranger in strangers {
        for raw in [&answer, &other] {
            let judged = table.judge(raw, stranger, at(base, 6));
            assert_eq!(judged.verdict, refused(Refusal::UnknownRecall), "answered");
            assert_eq!(judged.event.expect("written")["reason"], "foreign");
        }
    }
}

#[test]
fn the_same_answer_again_is_a_duplicate_and_another_is_refused() {
    let (mut table, handle, base) = one_recall();
    let first = fb(handle, Some(&short(LONE)), "changed_plan");
    let me = caller("claude", "lambo");
    assert_eq!(
        table.judge(&first, me, at(base, 5)).verdict,
        Verdict::Accepted
    );
    let again = table.judge(&first, me, at(base, 6));
    assert_eq!(again.verdict, Verdict::Duplicate);
    assert_eq!(again.event, None, "a duplicate writes nothing");
    assert_eq!(again.verdict.wire(), json!({ "status": "duplicate" }));
    // A retry long after the lifetime is still the same answer.
    let late = table.judge(&first, me, at(base, 2 * LIFETIME.as_secs()));
    assert_eq!(late.verdict, Verdict::Duplicate);
    for other in [
        fb(handle, Some(&short(LONE)), "misleading"),
        fb(handle, Some(&full(TWIN_A)), "changed_plan"),
        fb(handle, None, "none"),
    ] {
        let judged = table.judge(&other, me, at(base, 7));
        assert_eq!(judged.verdict, refused(Refusal::AlreadyAnswered));
        let event = judged.event.expect("written");
        assert_eq!(event["reason"], "already_answered");
        assert_eq!(event["effect"], other["effect"]);
        assert!(event.get("pick").is_none());
    }
    // The first answer still stands.
    assert_eq!(
        table.judge(&first, me, at(base, 8)).verdict,
        Verdict::Duplicate
    );
}

/// An answer is the id that was sent, in either case, and not the hit it names.
#[test]
fn the_same_hit_under_another_id_is_another_answer() {
    let (mut table, handle, base) = one_recall();
    let me = caller("claude", "lambo");
    let by = |pick: String| fb(handle, Some(&pick), "changed_plan");
    let first = table.judge(&by(short(LONE)), me, at(base, 5));
    assert_eq!(first.verdict, Verdict::Accepted);
    let same = table.judge(&by(short(LONE).to_uppercase()), me, at(base, 6));
    assert_eq!(same.verdict, Verdict::Duplicate);
    let full = table.judge(&by(full(LONE)), me, at(base, 6));
    assert_eq!(full.verdict, refused(Refusal::AlreadyAnswered));
}

#[test]
fn a_handle_expires_at_the_lifetime_and_not_a_second_before() {
    let life = LIFETIME.as_secs();
    let (mut table, handle, base) = one_recall();
    let raw = fb(handle, None, "none");
    let me = caller("claude", "lambo");
    let late = table.judge(&raw, me, at(base, life));
    assert_eq!(late.verdict, refused(Refusal::Expired));
    assert_eq!(late.event.expect("written")["reason"], "expired");
    assert_eq!(
        table.judge(&raw, me, at(base, life - 1)).verdict,
        Verdict::Accepted
    );
}

#[test]
fn a_pick_that_was_not_shown_is_refused() {
    let (mut table, handle, base) = one_recall();
    for pick in [full(UNSEEN), short(UNSEEN)] {
        let judged = table.judge(
            &fb(handle, Some(&pick), "avoided_error"),
            caller("claude", "lambo"),
            at(base, 5),
        );
        assert_eq!(judged.verdict, refused(Refusal::NotShown));
        assert_eq!(judged.event.expect("written")["reason"], "not_shown");
    }
}

#[test]
fn a_short_pick_that_two_shown_hits_share_is_ambiguous() {
    let (mut table, handle, base) = one_recall();
    assert_eq!(short(TWIN_A), short(TWIN_B));
    let me = caller("claude", "lambo");
    let judged = table.judge(
        &fb(handle, Some(&short(TWIN_A)), "confirmed_plan"),
        me,
        at(base, 5),
    );
    assert_eq!(judged.verdict, refused(Refusal::AmbiguousPick));
    assert_eq!(judged.event.expect("written")["reason"], "ambiguous_pick");
    // The full id settles it.
    let judged = table.judge(
        &fb(handle, Some(&full(TWIN_A)), "confirmed_plan"),
        me,
        at(base, 6),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
    assert_eq!(judged.event.expect("written")["pick"]["hit"]["pos"], 0);
}

/// A layer can hold a concept under the id the caller's session uses. The
/// pick is an id alone, so it cannot say which of the two was meant.
#[test]
fn a_full_id_shown_from_two_sessions_is_ambiguous() {
    let base = Instant::now();
    let mut table = Table::new();
    let mut exposure = exposure("claude", "lambo", &[LONE]);
    exposure.shown.push(Shown {
        pos: 1,
        session: "general".into(),
        node: node(LONE),
        also: Vec::new(),
        how: How::Warned,
    });
    let handle = table
        .issue(exposure, &facts(), at(base, 0), &mut || 9)
        .expect("issued")
        .handle;
    let judged = table.judge(
        &fb(handle, Some(&full(LONE)), "misleading"),
        caller("claude", "lambo"),
        at(base, 1),
    );
    assert_eq!(judged.verdict, refused(Refusal::AmbiguousPick));
}

/// One recall that showed `hits` of the session `lambo`, each an id and what
/// was printed beside it as `also <id>`, with the session of each.
fn recall_with_also(hits: &[(u128, &[(&str, u128)])]) -> (Table, Issued, Instant) {
    let base = Instant::now();
    let mut table = Table::new();
    let ids: Vec<u128> = hits.iter().map(|(id, _)| *id).collect();
    let mut exposure = exposure("claude", "lambo", &ids);
    for (shown, (_, also)) in exposure.shown.iter_mut().zip(hits) {
        shown.also = also
            .iter()
            .map(|(session, id)| Also {
                session: (*session).into(),
                node: node(*id),
            })
            .collect();
    }
    let issued = table
        .issue(exposure, &facts(), at(base, 0), &mut || 9)
        .expect("issued");
    (table, issued, base)
}

/// What the first feedback, with `pick`, does to a [`recall_with_also`]: the
/// verdict, and the `pick` of the line.
fn pick_from(hits: &[(u128, &[(&str, u128)])], pick: &str) -> (Verdict, Value) {
    let (mut table, issued, base) = recall_with_also(hits);
    let judged = table.judge(
        &fb(issued.handle, Some(pick), "misleading"),
        caller("claude", "lambo"),
        at(base, 1),
    );
    let mut event = judged.event.expect("written");
    (judged.verdict, event["pick"].take())
}

/// The bug this guards against: a concept that was skipped as redundant with a
/// hit is called misleading, and the line reads as if the hit was.
#[test]
fn a_pick_of_an_also_id_is_recorded_beside_the_hit_it_stands_under() {
    let hits: &[(u128, &[(&str, u128)])] = &[
        (UNSEEN, &[]),
        (LONE, &[("lambo", TWIN_A), ("general", FAR)]),
    ];
    let shown = recall_with_also(hits).1.event["shown"].take();
    assert_eq!(shown[0]["also"], json!([]));
    assert_eq!(
        shown[1]["also"],
        json!([
            { "session": "lambo", "node_id": full(TWIN_A) },
            { "session": "general", "node_id": full(FAR) },
        ])
    );
    let hit = json!({ "pos": 1, "session": "lambo", "node_id": full(LONE), "how": "whole" });
    for (session, id) in [("lambo", LONE), ("lambo", TWIN_A), ("general", FAR)] {
        for pick in [full(id), short(id)] {
            let want = json!({ "session": session, "node_id": full(id), "hit": hit });
            assert_eq!(pick_from(hits, &pick), (Verdict::Accepted, want), "{pick}");
        }
    }
}

/// Two sessions can hold a concept under one id, and then recall prints it
/// twice under one hit. No longer id would tell them apart, so the pick is
/// taken, for the first of them.
#[test]
fn an_id_printed_twice_under_one_hit_is_the_first() {
    let own: &[(u128, &[(&str, u128)])] = &[(LONE, &[("general", LONE)])];
    let beside: &[(u128, &[(&str, u128)])] = &[(UNSEEN, &[("general", LONE), ("team", LONE)])];
    for (hits, session) in [(own, "lambo"), (beside, "general")] {
        for pick in [full(LONE), short(LONE)] {
            let (verdict, event) = pick_from(hits, &pick);
            assert_eq!(verdict, Verdict::Accepted, "{session} {pick}");
            assert_eq!(event["session"], session);
        }
    }
}

/// The ids can be two memories, so the line could not say which was meant.
#[test]
fn a_short_pick_that_two_ids_under_one_hit_share_is_ambiguous() {
    let own: &[(u128, &[(&str, u128)])] = &[(TWIN_A, &[("lambo", TWIN_B)])];
    let beside: &[(u128, &[(&str, u128)])] = &[(LONE, &[("lambo", TWIN_A), ("lambo", TWIN_B)])];
    for hits in [own, beside] {
        let (verdict, _) = pick_from(hits, &short(TWIN_B));
        assert_eq!(verdict, refused(Refusal::AmbiguousPick));
        let (verdict, event) = pick_from(hits, &full(TWIN_B));
        assert_eq!(verdict, Verdict::Accepted, "the full id settles it");
        assert_eq!(event["node_id"], full(TWIN_B));
    }
}

#[test]
fn an_id_that_stands_under_two_hits_is_ambiguous() {
    // Beside one hit, and a hit of its own.
    let own: &[(u128, &[(&str, u128)])] = &[(LONE, &[("lambo", TWIN_A)]), (TWIN_A, &[])];
    // Beside both.
    let beside: &[(u128, &[(&str, u128)])] =
        &[(LONE, &[("lambo", TWIN_A)]), (UNSEEN, &[("lambo", TWIN_A)])];
    for hits in [own, beside] {
        for pick in [full(TWIN_A), short(TWIN_A)] {
            let (verdict, _) = pick_from(hits, &pick);
            assert_eq!(verdict, refused(Refusal::AmbiguousPick), "{pick}");
        }
        // The id that only one of them has settles it.
        assert_eq!(pick_from(hits, &full(LONE)).0, Verdict::Accepted);
    }
}

/// The bug this guards against: a typo in a pick, or a retry that arrives
/// too early, losing the real answer.
#[test]
fn a_refusal_does_not_use_the_handle() {
    let (mut table, handle, base) = one_recall();
    let me = caller("claude", "lambo");
    let refusals = [
        (
            json!({ "recall_id": handle.to_string() }),
            Refusal::Malformed,
        ),
        (
            fb(handle, Some(&short(UNSEEN)), "changed_plan"),
            Refusal::NotShown,
        ),
        (
            fb(handle, Some(&short(TWIN_A)), "changed_plan"),
            Refusal::AmbiguousPick,
        ),
    ];
    for (raw, reason) in refusals {
        assert_eq!(table.judge(&raw, me, at(base, 5)).verdict, refused(reason));
    }
    assert_eq!(
        table
            .judge(
                &fb(handle, Some(&short(LONE)), "changed_plan"),
                caller("codex", "lambo"),
                at(base, 5)
            )
            .verdict,
        refused(Refusal::UnknownRecall)
    );
    let judged = table.judge(
        &fb(handle, Some(&full(TWIN_A)), "changed_plan"),
        me,
        at(base, 6),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
    assert_eq!(judged.verdict.wire(), json!({ "status": "accepted" }));
}

// ---------------------------------------------------------------------------
// Handles and the table
// ---------------------------------------------------------------------------

#[test]
fn a_handle_is_r_and_eight_characters_and_reads_back() {
    let handle = Handle::from_bits(u64::MAX);
    assert_eq!(handle.to_string(), "rzzzzzzzz");
    assert_eq!(Handle::from_bits(0).to_string(), "r00000000");
    for bits in [0, 1, 31, 32, 0x12_3456_789a, (1 << 40) - 1] {
        let handle = Handle::from_bits(bits);
        let text = handle.to_string();
        assert_eq!(text.len(), 9);
        assert_eq!(Handle::parse(&text), Some(handle));
        assert_eq!(Handle::parse(&text.to_uppercase()), Some(handle));
        assert_eq!(Handle::parse(&text[1..]), None);
        // Never the shape of a short node id.
        assert!(!is_short_id_shaped(&text));
    }
    for bad in [
        "",
        "r",
        "r1234567",
        "r123456789",
        "x12345678",
        "r1234567i",
        "r1234567é",
    ] {
        assert_eq!(Handle::parse(bad), None, "{bad}");
    }
}

/// The bug this guards against: a table keyed by more bits than the text of a
/// handle has, so that the handle the agent sends back is unknown.
#[test]
fn a_handle_of_a_64_bit_draw_is_found_by_its_text() {
    let base = Instant::now();
    let mut table = Table::new();
    let handle = table
        .issue(
            exposure("claude", "lambo", &[LONE]),
            &facts(),
            at(base, 0),
            &mut || 0xfedc_ba98_7654_3210,
        )
        .expect("issued")
        .handle;
    let judged = table.judge(
        &fb(handle, None, "none"),
        caller("claude", "lambo"),
        at(base, 1),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
}

/// The numbers the documentation gives.
#[test]
fn a_handle_lives_24_hours_and_the_table_holds_4096() {
    assert_eq!(LIFETIME, Duration::from_secs(86_400));
    assert_eq!(MAX_LIVE, 4_096);
    let table = Table::new();
    assert_eq!((table.cap, table.lifetime), (MAX_LIVE, LIFETIME));
}

/// The table is shared: another agent's recalls in another session push a
/// handle out as the owner's own do.
#[test]
fn later_recalls_by_anyone_end_a_handle() {
    for (later, want) in [
        (4_095, Verdict::Accepted),
        (4_096, refused(Refusal::UnknownRecall)),
    ] {
        let (mut table, handle, base) = one_recall();
        for bits in 0..later {
            table
                .issue(
                    exposure("codex", "general", &[]),
                    &facts(),
                    at(base, 1),
                    &mut || bits,
                )
                .expect("issued");
        }
        let judged = table.judge(
            &fb(handle, None, "none"),
            caller("claude", "lambo"),
            at(base, 2),
        );
        assert_eq!(judged.verdict, want, "after {later} later recalls");
    }
}

#[test]
fn a_live_handle_is_drawn_again_and_never_given_twice() {
    let base = Instant::now();
    let mut table = Table::new();
    let first = table
        .issue(
            exposure("claude", "lambo", &[LONE]),
            &facts(),
            at(base, 0),
            &mut || 5,
        )
        .expect("issued")
        .handle;
    let mut draws = [5u64, 5, 6].into_iter();
    let second = table
        .issue(
            exposure("codex", "lambo", &[UNSEEN]),
            &facts(),
            at(base, 1),
            &mut || draws.next().expect("three draws are enough"),
        )
        .expect("issued")
        .handle;
    assert_ne!(first, second);
    assert_eq!(second, Handle::from_bits(6));
    // The first recall's handle is still its own.
    let judged = table.judge(
        &fb(first, Some(&short(LONE)), "changed_plan"),
        caller("claude", "lambo"),
        at(base, 2),
    );
    assert_eq!(judged.verdict, Verdict::Accepted);
    // A draw that is always live gives up, and changes nothing.
    let none = table.issue(
        exposure("codex", "lambo", &[UNSEEN]),
        &facts(),
        at(base, 3),
        &mut || 5,
    );
    assert_eq!(none, None);
    assert_eq!(table.len(), 2);
}

#[test]
fn at_the_cap_the_oldest_handle_leaves_first() {
    let base = Instant::now();
    let mut table = Table::with_limits(2, LIFETIME);
    let mut next = 0u64;
    let mut issue = |table: &mut Table, secs| {
        next += 1;
        let bits = next;
        table
            .issue(
                exposure("claude", "lambo", &[LONE]),
                &facts(),
                at(base, secs),
                &mut || bits,
            )
            .expect("issued")
            .handle
    };
    let (first, second) = (issue(&mut table, 0), issue(&mut table, 1));
    let third = issue(&mut table, 2);
    assert_eq!(table.len(), 2);
    let me = caller("claude", "lambo");
    let gone = table.judge(&fb(first, None, "none"), me, at(base, 3));
    assert_eq!(gone.verdict, refused(Refusal::UnknownRecall));
    assert_eq!(gone.event.expect("written")["reason"], "unknown");
    for live in [second, third] {
        assert_eq!(
            table
                .judge(&fb(live, None, "none"), me, at(base, 3))
                .verdict,
            Verdict::Accepted
        );
    }
    assert!(Table::default().is_empty());
}

// ---------------------------------------------------------------------------
// Intent and the work tag
// ---------------------------------------------------------------------------

#[test]
fn an_intent_is_one_of_five_words_and_anything_else_is_recorded_as_absent() {
    assert_eq!(IntentField::read(None), IntentField::Absent);
    assert_eq!(IntentField::read(Some(&Value::Null)), IntentField::Absent);
    for intent in Intent::ALL {
        let field = IntentField::read(Some(&json!(intent.as_str())));
        assert_eq!(field, IntentField::Known(*intent));
        assert_eq!(field.known(), Some(*intent));
    }
    assert_eq!(Intent::ALL.len(), 5);
    for raw in [json!("checking"), json!(3), json!(["other"]), json!("")] {
        let field = IntentField::read(Some(&raw));
        assert_eq!(field, IntentField::Unknown);
        assert_eq!(field.known(), None);
    }
}

#[test]
fn the_work_tag_is_read_from_the_start_of_the_query_and_never_guessed() {
    let work = Work::from_query(
        "[work project=lambo repo=github.com/nrynss/lambo ticket=nrynss/lambo#380 \
         objective=recall-feedback] how are handles issued",
    )
    .expect("a tag");
    assert_eq!(work.project.as_deref(), Some("lambo"));
    assert_eq!(work.repo.as_deref(), Some("github.com/nrynss/lambo"));
    assert_eq!(work.ticket.as_deref(), Some("nrynss/lambo#380"));
    assert_eq!(work.objective.as_deref(), Some("recall-feedback"));

    let work = Work::from_query("  [work project=lambo repo=none ticket=None objective=NONE] q")
        .expect("a tag");
    assert_eq!(
        work,
        Work {
            project: Some("lambo".into()),
            ..Work::default()
        }
    );

    for query in [
        "how are handles issued",
        "see [work project=lambo] for more",
        "[work project=lambo",
        "[working project=lambo] q",
        "[work project=lambo project=other] q",
        "[work project=lambo owner=me] q",
        "[work project=lambo urgent] q",
        "[work] q",
        "[work repo=none ticket=none] q",
        "",
    ] {
        assert_eq!(Work::from_query(query), None, "{query}");
    }
}

/// The table keeps a tag as long as its handle lives, so a query must not be
/// able to fill it.
#[test]
fn a_work_tag_is_kept_as_the_event_file_may_hold_it() {
    let remote = "https://user:token@example.com/nrynss/lambo";
    let long = "a".repeat(16_000);
    let work = Work::from_query(&format!("[work repo={remote} objective={long}] q"));
    let work = work.expect("a tag");
    for (kept, sent) in [(work.repo, remote), (work.objective, long.as_str())] {
        let kept = kept.expect("a value");
        assert_eq!(kept, safe(sent));
        assert_eq!(kept.len(), "sha256:".len() + 16);
    }
}

// ---------------------------------------------------------------------------
// The event values
// ---------------------------------------------------------------------------

/// The characters text from outside may have in the event file.
const PLAIN: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.:/#-";

#[test]
fn text_with_any_other_character_is_a_hash() {
    let ascii = (0..128u8).map(char::from);
    for c in ascii.chain(['é', 'К', '\u{200b}', '😀']) {
        let text = format!("a{c}b");
        assert_eq!(safe(&text) == text, PLAIN.contains(c), "{text:?}");
    }
}

#[test]
fn a_remote_an_address_and_an_absolute_path_are_hashes() {
    for private in [
        "https://user:token@example.com/nrynss/lambo",
        "https://github.com/nrynss/lambo",
        "git@github.com:nrynss/lambo.git",
        "jane.doe@example.com",
        "/Users/jane/private/notes",
        "file:/Users/jane/private/notes",
        "build-host:/Users/jane/private/notes",
        "C:/Users/jane/private/notes",
        "~/private/notes",
        "/",
    ] {
        assert!(safe(private).starts_with("sha256:"), "{private}");
    }
}

/// What the documentation says still passes, so that the file is private.
#[test]
fn a_word_without_spaces_is_kept_whatever_it_says() {
    for word in [
        "the-writer-lease-must-be-renewed-before-every-write",
        "0123456789abcdefABCDEF0123456789",
        "private/notes",
        "build-host:private/notes",
    ] {
        assert_eq!(safe(word), word);
    }
}

#[test]
fn safe_text_is_kept_and_anything_else_is_a_hash() {
    for plain in [
        "claude-fable-5-2",
        "github.com/nrynss/lambo",
        "nrynss/lambo#380",
        "a",
        &"a".repeat(128),
    ] {
        assert_eq!(safe(plain), plain);
    }
    for odd in ["", "two words", "naïve", "tab\there", &"a".repeat(129)] {
        let hashed = safe(odd);
        assert_eq!(hashed.len(), "sha256:".len() + 16, "{odd:?}");
        assert!(hashed.starts_with("sha256:"));
        assert_eq!(hashed, safe(odd), "the same text gives the same hash");
    }
    assert_ne!(safe("two words"), safe("two  words"));
}

#[test]
fn an_exposure_line_holds_the_recall_and_what_was_shown() {
    let base = Instant::now();
    let mut table = Table::new();
    let mut exposure = exposure("claude", "lambo", &[TWIN_A, LONE]);
    exposure.shown[1].pos = 4;
    exposure.shown[1].how = How::Warned;
    exposure.shown[1].session = "general".into();
    exposure.shown[0].also = vec![Also {
        session: "team".into(),
        node: node(UNSEEN),
    }];
    exposure.work = Work::from_query("[work project=lambo ticket=380] q");
    let mut facts = facts();
    facts.scope = Some("lambo".into());
    let issued = table
        .issue(exposure, &facts, at(base, 0), &mut || 3)
        .expect("issued");
    assert_eq!(
        issued.event,
        json!({
            "v": EVENT_VERSION,
            "ts": Timestamp::UNIX_EPOCH.to_offset_text(),
            "kind": "exposure",
            "recall_id": "r00000003",
            "session": "lambo",
            "agent_id": "claude",
            "intent": "check_constraint",
            "work": { "project": "lambo", "repo": null, "ticket": "380", "objective": null },
            "scope": "lambo",
            "policy": { "version": "0.0.0", "git_sha": "unknown", "config": "07".repeat(32) },
            "top_k": 5,
            "max_tokens": 500,
            "returned": 3,
            "shown": [
                {
                    "pos": 0, "session": "lambo", "node_id": full(TWIN_A), "how": "whole",
                    "also": [{ "session": "team", "node_id": full(UNSEEN) }],
                },
                {
                    "pos": 4, "session": "general", "node_id": full(LONE), "how": "warned",
                    "also": [],
                },
            ],
        })
    );
    // The feedback line copies the intent and the work, and names the hit.
    let event = table
        .judge(
            &fb(issued.handle, Some(&short(LONE)), "avoided_error"),
            Caller {
                agent: Some("claude"),
                session: "lambo",
                tool: Carrier::RecordAction,
            },
            at(base, 1),
        )
        .event
        .expect("written");
    assert_eq!(
        event,
        json!({
            "v": EVENT_VERSION,
            "ts": Timestamp::UNIX_EPOCH.to_offset_text(),
            "kind": "feedback",
            "recall_id": "r00000003",
            "session": "lambo",
            "agent_id": "claude",
            "carried_by": "lambo_record_action",
            "effect": "avoided_error",
            "pick": {
                "session": "general",
                "node_id": full(LONE),
                "hit": { "pos": 4, "session": "general", "node_id": full(LONE), "how": "warned" },
            },
            "intent": "check_constraint",
            "work": { "project": "lambo", "repo": null, "ticket": "380", "objective": null },
        })
    );
}

/// The keys an event line may have, at any depth.
const EVENT_KEYS: &[&str] = &[
    "v",
    "ts",
    "kind",
    "recall_id",
    "session",
    "agent_id",
    "intent",
    "work",
    "project",
    "repo",
    "ticket",
    "objective",
    "scope",
    "policy",
    "version",
    "git_sha",
    "config",
    "top_k",
    "max_tokens",
    "returned",
    "shown",
    "pos",
    "node_id",
    "also",
    "hit",
    "how",
    "carried_by",
    "effect",
    "pick",
    "reason",
];

/// Every key is a known one, and every string is 1 to 128 characters of
/// [`PLAIN`], which has no whitespace and no quote.
fn assert_only_allowed(value: &Value, path: &str) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                assert!(EVENT_KEYS.contains(&key.as_str()), "key {key} at {path}");
                assert_only_allowed(inner, &format!("{path}.{key}"));
            }
        }
        Value::Array(items) => items.iter().for_each(|v| assert_only_allowed(v, path)),
        Value::String(text) if path.ends_with(".ts") => {
            Timestamp::parse_strict(text).expect("ts is a timestamp");
        }
        Value::String(text) => assert!(
            (1..=128).contains(&text.len()) && text.chars().all(|c| PLAIN.contains(c)),
            "{text:?} at {path}"
        ),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// The bug this guards against: text a caller wrote reaching the event file.
/// Prose is put everywhere a caller can put it: the query with its tag, the
/// agent id, the session and scope, and every part of the feedback.
#[test]
fn events_hold_only_allowed_fields() {
    const PROSE: &str = "the writer lease must be renewed, said \"single-writer-lease\"";
    let query = format!(
        "[work project={p} repo=github.com/x/y?{p} ticket=\"380\" objective=naïve] {PROSE}",
        p = PROSE.replace(' ', "+")
    );
    let base = Instant::now();
    let mut table = Table::new();
    let mut events = Vec::new();
    let mut exposure = exposure(PROSE, PROSE, &[TWIN_A, TWIN_B, LONE]);
    exposure.work = Work::from_query(&query);
    assert!(exposure.work.is_some(), "the tag parses, with odd values");
    exposure.shown[2].session = PROSE.into();
    exposure.shown[2].also = vec![Also {
        session: PROSE.into(),
        node: node(FAR),
    }];
    let mut facts = facts();
    facts.scope = Some(PROSE.into());
    let issued = table
        .issue(exposure, &facts, at(base, 0), &mut || 3)
        .expect("issued");
    events.push(issued.event);
    let id = issued.handle.to_string();
    let owner = caller(PROSE, PROSE);
    let feedbacks = [
        (json!(PROSE), owner),
        (
            json!({ "recall_id": PROSE, "effect": PROSE, "pick": PROSE }),
            owner,
        ),
        (
            json!({ "recall_id": id, "effect": "none", "consequence": PROSE }),
            owner,
        ),
        (json!({ PROSE: PROSE }), owner),
        (
            json!({ "recall_id": id, "effect": "changed_plan", "pick": PROSE }),
            owner,
        ),
        (
            json!({ "recall_id": id, "effect": "changed_plan", "pick": { "id": PROSE } }),
            owner,
        ),
        (fb(Handle::from_bits(77), None, "none"), owner),
        (
            fb(issued.handle, None, "none"),
            caller("someone else", PROSE),
        ),
        (
            fb(issued.handle, None, "none"),
            Caller {
                agent: None,
                session: PROSE,
                tool: Carrier::Recall,
            },
        ),
        (fb(issued.handle, Some(&short(UNSEEN)), "misleading"), owner),
        (fb(issued.handle, Some(&short(TWIN_A)), "misleading"), owner),
        (fb(issued.handle, Some(&full(FAR)), "misleading"), owner),
        (fb(issued.handle, Some(&full(FAR)), "misleading"), owner),
        (fb(issued.handle, None, "unsure"), owner),
    ];
    let mut kinds = BTreeSet::new();
    let mut reasons = BTreeSet::new();
    for (raw, who) in feedbacks {
        if let Some(event) = table.judge(&raw, who, at(base, 1)).event {
            events.push(event);
        }
    }
    for event in &events {
        assert_only_allowed(event, "");
        let line = event.to_string();
        for leak in ["writer", "lease", "said", "naïve", "someone", "\\\""] {
            assert!(!line.contains(leak), "{leak} in {line}");
        }
        kinds.insert(event["kind"].as_str().expect("kind").to_owned());
        if let Some(reason) = event.get("reason") {
            reasons.insert(reason.as_str().expect("reason").to_owned());
        }
    }
    // The run reached every kind of line and every reason but `expired`.
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        ["exposure", "feedback", "feedback_refused"]
    );
    assert_eq!(
        reasons.into_iter().collect::<Vec<_>>(),
        [
            "already_answered",
            "ambiguous_pick",
            "foreign",
            "malformed",
            "not_shown",
            "unknown"
        ]
    );
}

// ---------------------------------------------------------------------------
// Random runs against a naive reference
// ---------------------------------------------------------------------------

/// The reference: the table as `formal/LamboProofs/Feedback/Spec.lean` has
/// it, a list searched from the front, with agents and sessions as numbers.
#[derive(Default)]
struct Reference {
    live: Vec<RefEntry>,
    /// Lean `State.log`: handle, agent, session, picked id, effect.
    log: Vec<(Handle, usize, usize, Option<RefId>, Effect)>,
}

/// Lean's shown id: the position of a hit, and an id that stands under it.
type RefId = (u64, NodeId);

struct RefEntry {
    handle: Handle,
    agent: usize,
    session: usize,
    issued: u64,
    shown: Vec<RefId>,
    answer: Option<(Option<Pick>, Effect)>,
}

const CAP: usize = 3;
const LIFE: u64 = 100;
const NAMES: [&str; 2] = ["one", "two"];
const POOL: [u128; 4] = [TWIN_A, TWIN_B, LONE, UNSEEN];

impl Reference {
    /// Lean `issue` for each draw in turn, with `evict` of the oldest at the
    /// cap before the one that stores.
    fn issue(&mut self, draws: &[u64], agent: usize, session: usize, now: u64, shown: &[RefId]) {
        for bits in draws {
            let handle = Handle::from_bits(*bits);
            if self.live.iter().any(|e| e.handle == handle) {
                continue;
            }
            if self.live.len() == CAP {
                self.live.remove(0);
            }
            self.live.push(RefEntry {
                handle,
                agent,
                session,
                issued: now,
                shown: shown.to_vec(),
                answer: None,
            });
            return;
        }
    }

    /// Lean `judge`, after the shape rule.
    fn judge(&mut self, fb: &Feedback, agent: usize, session: usize, now: u64) -> Verdict {
        let Some(e) = self.live.iter_mut().find(|e| e.handle == fb.recall_id) else {
            return refused(Refusal::UnknownRecall);
        };
        if e.agent != agent || e.session != session {
            return refused(Refusal::UnknownRecall);
        }
        if let Some(answer) = &e.answer {
            return if *answer == (fb.pick.clone(), fb.effect) {
                Verdict::Duplicate
            } else {
                refused(Refusal::AlreadyAnswered)
            };
        }
        if LIFE <= now.saturating_sub(e.issued) {
            return refused(Refusal::Expired);
        }
        let hit = match &fb.pick {
            None => None,
            Some(pick) => {
                let named: Vec<RefId> = e
                    .shown
                    .iter()
                    .copied()
                    .filter(|(_, id)| match pick {
                        Pick::Full(full) => full == id,
                        Pick::Short(prefix) => id.0.simple().to_string().starts_with(prefix),
                    })
                    .collect();
                match named.as_slice() {
                    [] => return refused(Refusal::NotShown),
                    [one] => Some(*one),
                    _ => return refused(Refusal::AmbiguousPick),
                }
            }
        };
        e.answer = Some((fb.pick.clone(), fb.effect));
        self.log
            .push((e.handle, e.agent, e.session, hit, fb.effect));
        Verdict::Accepted
    }
}

#[derive(Clone, Debug)]
enum Op {
    Issue {
        draws: Vec<u64>,
        agent: usize,
        session: usize,
        shown: Vec<(usize, Vec<usize>)>,
    },
    Judge {
        handle: u64,
        pick: Option<(usize, bool)>,
        effect: usize,
        agent: usize,
        session: usize,
    },
    Wait(u64),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (
            proptest::collection::vec(0u64..6, DRAWS),
            0usize..2,
            0usize..2,
            proptest::collection::vec(
                (0usize..POOL.len(), proptest::collection::vec(0usize..POOL.len(), 0..3)),
                0..4,
            ),
        )
            .prop_map(|(draws, agent, session, shown)| Op::Issue { draws, agent, session, shown }),
        6 => (
            0u64..6,
            proptest::option::of((0usize..POOL.len(), any::<bool>())),
            0usize..Effect::ALL.len(),
            0usize..2,
            0usize..2,
        )
            .prop_map(|(handle, pick, effect, agent, session)| Op::Judge {
                handle,
                pick,
                effect,
                agent,
                session,
            }),
        1 => (1u64..60).prop_map(Op::Wait),
    ]
}

proptest! {
    #![proptest_config(props::config())]

    /// Over random runs of recalls, feedback and waiting, by two agents in
    /// two sessions with six handles and a cap of three: every answer, the
    /// number of live handles and the accepted feedback with the id it picked
    /// and the hit above it, in order, are the reference's. And as the model proves, no handle is
    /// accepted twice in a run that draws none again after it left.
    #[test]
    fn random_runs_match_the_reference(ops in proptest::collection::vec(op(), 0..60)) {
        let base = Instant::now();
        let mut table = Table::with_limits(CAP, Duration::from_secs(LIFE));
        let mut reference = Reference::default();
        let mut log = Vec::new();
        let mut now = 0u64;
        let mut drawn_again = false;
        let mut ever = BTreeSet::new();
        for op in ops {
            match op {
                Op::Issue { draws, agent, session, shown } => {
                    let hits: Vec<u128> = shown.iter().map(|(hit, _)| POOL[*hit]).collect();
                    let mut exposure = exposure(NAMES[agent], NAMES[session], &hits);
                    let mut shown_ids: Vec<RefId> = Vec::new();
                    for (hit, (_, also)) in exposure.shown.iter_mut().zip(&shown) {
                        let also: Vec<NodeId> = also.iter().map(|i| node(POOL[*i])).collect();
                        for id in [hit.node].into_iter().chain(also.iter().copied()) {
                            let id = (hit.pos as u64, id);
                            if !shown_ids.contains(&id) {
                                shown_ids.push(id);
                            }
                        }
                        hit.also = also
                            .into_iter()
                            .map(|node| Also { session: NAMES[session].into(), node })
                            .collect();
                    }
                    let mut next = draws.iter().copied();
                    let issued = table.issue(
                        exposure,
                        &facts(),
                        at(base, now),
                        &mut || next.next().expect("no more than DRAWS draws"),
                    );
                    let before: Vec<Handle> = reference.live.iter().map(|e| e.handle).collect();
                    reference.issue(&draws, agent, session, now, &shown_ids);
                    let stored = reference.live.last().map(|e| e.handle);
                    match issued {
                        Some(issued) => {
                            prop_assert_eq!(Some(issued.handle), stored);
                            prop_assert!(!before.contains(&issued.handle));
                            drawn_again |= !ever.insert(issued.handle.to_string());
                        }
                        None => prop_assert_eq!(
                            before,
                            reference.live.iter().map(|e| e.handle).collect::<Vec<_>>()
                        ),
                    }
                }
                Op::Judge { handle, pick, effect, agent, session } => {
                    let handle = Handle::from_bits(handle);
                    let pick = pick.map(|(i, long)| if long { full(POOL[i]) } else { short(POOL[i]) });
                    let effect = Effect::ALL[effect];
                    let raw = fb(handle, pick.as_deref(), effect.as_str());
                    let judged = table.judge(&raw, caller(NAMES[agent], NAMES[session]), at(base, now));
                    let want = match parse(&raw) {
                        Ok(fb) => reference.judge(&fb, agent, session, now),
                        Err(_) => refused(Refusal::Malformed),
                    };
                    prop_assert_eq!(judged.verdict, want);
                    prop_assert_eq!(judged.event.is_none(), want == Verdict::Duplicate);
                    if judged.verdict == Verdict::Accepted {
                        let event = judged.event.expect("an acceptance is written");
                        let picked = event["pick"]["node_id"].as_str().map(|id| {
                            let id = NodeId(Uuid::parse_str(id).expect("a node id"));
                            (event["pick"]["hit"]["pos"].as_u64().expect("a position"), id)
                        });
                        log.push((handle, agent, session, picked, effect));
                        prop_assert_eq!(event["agent_id"].as_str(), Some(NAMES[agent]));
                        prop_assert_eq!(event["session"].as_str(), Some(NAMES[session]));
                    }
                }
                Op::Wait(secs) => now += secs,
            }
            prop_assert_eq!(table.len(), reference.live.len());
            prop_assert!(table.len() <= CAP);
        }
        prop_assert_eq!(&log, &reference.log);
        if !drawn_again {
            let handles: BTreeSet<String> = log.iter().map(|r| r.0.to_string()).collect();
            prop_assert_eq!(handles.len(), log.len(), "one accepted feedback per handle");
        }
    }
}
