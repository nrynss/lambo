//! The published text of a timestamp at each place Lambo writes or reads one,
//! pinned ahead of the move from `chrono` to `jiff` (#362).
//!
//! Every expected value is a row of
//! [`TEXT_PINS`](crate::test_util::timestamps::TEXT_PINS) or
//! [`READ_PINS`](crate::test_util::timestamps::READ_PINS): string literals and
//! whole seconds, with no timestamp type in them. The tests for functions this
//! module cannot reach sit beside those functions and read the same tables:
//! the SQLite codec (`store::sqlite`), `lambo_stats`' `gc` object and the tools
//! (`mcp::server::tests::timestamps`), the heartbeat's `refused_takeover` line
//! (`mcp::serve`), the ledger's `ts` (`ledger`), `session verify`'s summary
//! (`cli::session`), `stats --store` (`cli::stats`), the web feed
//! (`cli::serve_web`) and inspect's `last demotion` line (`canon::explain`).

use std::time::Duration;

use serde_json::{json, Value};

use crate::test_util::props;
use crate::test_util::timestamps::{
    epoch_parts, instant, read_of, Read, BASE_SECS, READ_PINS, TEXT_PINS, YEAR_9999_END_SECS,
};
use crate::types::{AgentId, Edge, EdgeType, Interaction, LamboError, Reservation};

fn interaction(secs: i64, nanos: u32) -> Interaction {
    Interaction {
        id: props::cid(900),
        session_id: props::sid(),
        agent_id: AgentId::from("agent-a"),
        prompt_text: None,
        previous_id: None,
        created_at: instant(secs, nanos),
        event_time: Some(instant(secs, nanos)),
    }
}

fn edge(secs: i64, nanos: u32) -> Edge {
    Edge {
        id: props::cid(901),
        session_id: props::sid(),
        source: props::cid(900),
        target: props::cid(902),
        edge_type: EdgeType::Dependency,
        weight: 1.0,
        reinforcements: 0,
        created_at: instant(secs, nanos),
        last_reinforced: instant(secs, nanos),
        event_time: Some(instant(secs, nanos)),
    }
}

fn reservation(secs: i64, nanos: u32) -> Reservation {
    Reservation {
        session_id: props::sid(),
        node_id: props::cid(900),
        agent_id: AgentId::from("agent-c"),
        expires_at: instant(secs, nanos),
    }
}

/// Serde JSON of a stored type writes `Z` and a fraction of 0, 3, 6 or 9
/// digits, on every timestamp field.
#[test]
fn stored_types_serialize_a_timestamp_with_z_and_a_padded_fraction() {
    for pin in TEXT_PINS {
        let want = json!(pin.auto_z);
        let i = serde_json::to_value(interaction(pin.secs, pin.nanos)).unwrap();
        assert_eq!(i["created_at"], want);
        assert_eq!(i["event_time"], want);
        let e = serde_json::to_value(edge(pin.secs, pin.nanos)).unwrap();
        assert_eq!(e["created_at"], want);
        assert_eq!(e["last_reinforced"], want);
        assert_eq!(e["event_time"], want);
        let r = serde_json::to_value(reservation(pin.secs, pin.nanos)).unwrap();
        assert_eq!(r["expires_at"], want);
        // As a string, the way a store's JSON column and a snapshot file hold it.
        assert!(
            serde_json::to_string(&reservation(pin.secs, pin.nanos))
                .unwrap()
                .contains(&format!("\"expires_at\":\"{}\"", pin.auto_z)),
            "{}",
            pin.auto_z
        );
    }
}

/// Every published spelling reads back as the instant it was written from, cut
/// where the spelling cuts it, through a stored type's serde field.
#[test]
fn stored_types_read_back_every_spelling_lambo_writes() {
    let read = |text: &str| {
        let mut v = serde_json::to_value(interaction(0, 0)).unwrap();
        v["created_at"] = json!(text);
        read_of(serde_json::from_value::<Interaction>(v).map(|i| i.created_at))
    };
    for pin in TEXT_PINS {
        let millis = pin.nanos / 1_000_000 * 1_000_000;
        assert_eq!(read(pin.offset), Read::At(pin.secs, pin.nanos), "{pin:?}");
        assert_eq!(read(pin.auto_z), Read::At(pin.secs, pin.nanos), "{pin:?}");
        assert_eq!(read(pin.secs_z), Read::At(pin.secs, 0), "{pin:?}");
        assert_eq!(read(pin.millis_z), Read::At(pin.secs, millis), "{pin:?}");
        assert_eq!(read(pin.display), Read::At(pin.secs, pin.nanos), "{pin:?}");
    }
}

/// What a serde timestamp field accepts and refuses, on a required field and
/// on an optional one, through two stored types.
#[test]
fn stored_types_accept_and_refuse_timestamp_text_like_the_lenient_reader() {
    for pin in READ_PINS {
        let mut i = serde_json::to_value(interaction(0, 0)).unwrap();
        i["created_at"] = json!(pin.input);
        i["event_time"] = json!(pin.input);
        let got = serde_json::from_value::<Interaction>(i);
        assert_eq!(
            read_of(got.as_ref().map(|i| i.created_at).map_err(|_| ())),
            pin.lenient,
            "Interaction.created_at {:?}",
            pin.input
        );
        if let Ok(i) = got {
            assert_eq!(
                read_of(i.event_time.ok_or(())),
                pin.lenient,
                "Interaction.event_time {:?}",
                pin.input
            );
        }
        let mut e = serde_json::to_value(edge(0, 0)).unwrap();
        e["last_reinforced"] = json!(pin.input);
        assert_eq!(
            read_of(serde_json::from_value::<Edge>(e).map(|e| e.last_reinforced)),
            pin.lenient,
            "Edge.last_reinforced {:?}",
            pin.input
        );
    }
    // A timestamp is text: a number of seconds is refused, and a missing
    // required field is not read as any instant.
    let mut i = serde_json::to_value(interaction(0, 0)).unwrap();
    i["created_at"] = json!(BASE_SECS);
    assert!(serde_json::from_value::<Interaction>(i.clone()).is_err());
    i["created_at"] = Value::Null;
    assert!(serde_json::from_value::<Interaction>(i).is_err());
}

/// `canon --at` and `session verify --at`: the strict reader, after trimming
/// the argument.
#[test]
fn the_at_argument_accepts_and_refuses_like_the_strict_reader_after_trimming() {
    for pin in READ_PINS {
        // Outer whitespace is trimmed away, which leaves a plain form here.
        let want = if pin.input.trim() == pin.input {
            pin.strict
        } else {
            pin.lenient
        };
        let got = crate::cli::canon::parse_at(pin.input);
        if let Err(e) = &got {
            assert_eq!(e.exit_code(), 2, "{:?}", pin.input);
        }
        assert_eq!(read_of(got), want, "--at {:?}", pin.input);
    }
    for pin in TEXT_PINS {
        let read = |text: &str| read_of(crate::cli::canon::parse_at(text));
        assert_eq!(read(pin.offset), Read::At(pin.secs, pin.nanos));
        assert_eq!(read(pin.auto_z), Read::At(pin.secs, pin.nanos));
        assert_eq!(
            read(&format!("  {}\n", pin.auto_z)),
            Read::At(pin.secs, pin.nanos)
        );
        assert_eq!(read(pin.display), Read::Refused);
    }
}

/// Recall's warning lines cut the fraction and write `Z`.
#[test]
fn recall_warning_lines_write_whole_seconds_and_z() {
    use crate::recall::format::{contradiction_warning, reservation_warning, superseded_warning};
    for pin in TEXT_PINS {
        let by = props::cid(7);
        let id = crate::recall::format::short_id(by);
        assert_eq!(
            contradiction_warning(by, &AgentId::from("agent-b"), pin.at(), None),
            format!("⚠ Contradicted at {} by agent-b (id {id})", pin.secs_z)
        );
        assert_eq!(
            superseded_warning(by, pin.at(), None),
            format!("⤓ Superseded at {} (id {id})", pin.secs_z)
        );
        assert_eq!(
            reservation_warning(&reservation(pin.secs, pin.nanos)),
            format!("Reserved by agent-c until {}", pin.secs_z)
        );
    }
}

/// The soft-lock refusal names the expiry in the display form, the one place a
/// model is shown it.
#[test]
fn the_soft_lock_refusal_names_the_expiry_in_the_display_form() {
    for pin in TEXT_PINS {
        let mut g = props::graph_of([]);
        let node = props::origin();
        // Reserved 60 s before the pinned instant, for 60 s.
        let held = crate::graph::reserve::reserve(
            &mut g,
            node,
            &AgentId::from("alice"),
            Duration::from_secs(60),
            instant(pin.secs - 60, pin.nanos),
        )
        .unwrap();
        assert_eq!(epoch_parts(held.expires_at), (pin.secs, pin.nanos));
        let err = crate::graph::reserve::reserve(
            &mut g,
            node,
            &AgentId::from("bob"),
            Duration::from_secs(60),
            instant(pin.secs - 30, 0),
        )
        .unwrap_err();
        match err {
            LamboError::SoftLock(msg) => assert_eq!(
                msg,
                format!(
                    "node {node} already reserved by alice until {}",
                    pin.display
                )
            ),
            other => panic!("expected SoftLock, got {other:?}"),
        }
    }
}

/// The erasure tombstone expires at the last second of year 9999, and every
/// spelling of that instant is one a store can hold and read back.
#[test]
fn the_tombstone_expiry_is_the_last_second_of_year_9999_in_every_spelling() {
    let at = crate::store::erase::tombstone_expires_at();
    assert_eq!(epoch_parts(at), (YEAR_9999_END_SECS, 0));
    let lease = serde_json::to_value(reservation(YEAR_9999_END_SECS, 0)).unwrap();
    assert_eq!(lease["expires_at"], json!("9999-12-31T23:59:59Z"));
    assert_eq!(
        read_of(crate::cli::canon::parse_at("9999-12-31T23:59:59.000Z")),
        Read::At(YEAR_9999_END_SECS, 0)
    );
}

/// The CLI's readers over a planted session: `saints` and the missing-vector
/// listing write an offset, `stats --store` writes what serde writes, and
/// `inspect` of a retired alias writes the display form.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn the_cli_readers_write_a_planted_timestamp_as_pinned() {
    use crate::test_util::timestamps::planted;
    for (n, pin) in TEXT_PINS.iter().enumerate() {
        let session = format!("cli-ts-pin-{n}");
        let p = planted(&session, pin.at());
        let store = crate::MemoryStore::new();
        store.seed(p.snapshot).unwrap();

        let saints = crate::cli::saints::run(&store, &session).await.unwrap();
        assert!(
            saints.contains(&format!("  since {}\n", pin.offset)),
            "{saints}"
        );

        let stats = crate::cli::stats::run_with_missing_vectors(&store, &session, true)
            .await
            .unwrap();
        assert!(
            stats.ends_with(&format!("{} kind=text created_at={}", p.saint, pin.offset)),
            "{stats}"
        );

        let health = crate::cli::stats::run_store(&store, false).await.unwrap();
        assert!(
            health.ends_with(&format!("\n  last_write: {}", pin.auto_z)),
            "{health}"
        );
        let health: Value =
            serde_json::from_str(&crate::cli::stats::run_store(&store, true).await.unwrap())
                .unwrap();
        assert_eq!(health["sessions"][0]["last_write_at"], json!(pin.auto_z));

        let inspect = crate::cli::inspect::run(&store, &session, &p.alias.0.to_string(), 1)
            .await
            .unwrap();
        assert!(
            inspect.contains(&format!("\nretired at: {}\narchived", pin.display)),
            "{inspect}"
        );
    }
}

/// The canon reports: `at=` with an offset as text, and what serde writes as
/// JSON. The dry run itself is the fair-test fixture's; only its clock field
/// is replaced, since the renderers read nothing else of it.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn the_canon_reports_write_their_clock_as_pinned() {
    use crate::canon::alias_preview::{alias_preview, render_alias_preview, PairInput};
    use crate::canon::dry_run::{dry_run_all, render_report, DryRunParams};
    use crate::canon::PromotionPolicy;
    use crate::test_util::fair_test as fair;
    let mut params = DryRunParams::new(PromotionPolicy::Swarm, fair::now());
    params.min_quiet_cycles = 5;
    params.max_cycles = 500;
    let policies = [PromotionPolicy::Swarm];
    let mut report = dry_run_all(fair::snapshot(true), &policies, &params)
        .await
        .unwrap();
    let mut preview = alias_preview(fair::snapshot(true), &PairInput::Detect, &policies, &params)
        .await
        .unwrap();
    for pin in TEXT_PINS {
        report.at = pin.at();
        preview.at = pin.at();
        let at = format!(" at={} concepts=", pin.offset);
        assert!(render_report(&report).contains(&at), "{pin:?}");
        assert!(
            render_alias_preview(&preview, false).contains(&at),
            "{pin:?}"
        );
        assert_eq!(
            serde_json::to_value(&report).unwrap()["at"],
            json!(pin.auto_z)
        );
        assert_eq!(
            serde_json::to_value(&preview).unwrap()["at"],
            json!(pin.auto_z)
        );
    }
    // A clock before the data is named in the refusal, with an offset. The
    // row before 1970 is before any fixture.
    let early = TEXT_PINS[6];
    params.now = early.at();
    let report = dry_run_all(fair::snapshot(true), &policies, &params)
        .await
        .unwrap();
    let clock = report
        .invariants
        .iter()
        .find(|i| i.name == "clock_after_the_data")
        .unwrap();
    assert!(
        clock
            .detail
            .starts_with(&format!("--at {} is earlier than the data: ", early.offset)),
        "{}",
        clock.detail
    );
}
