//! The SQLite store's TEXT timestamp columns (#362): what is written, what is
//! read back, and what the reader accepts and refuses. Expected values are
//! rows of `crate::test_util::timestamps`, which name no timestamp type.

use super::super::codec::{cutoff_text, text_to_expiry, text_to_ts, ts_to_text};
use super::*;
use crate::store::lease::LeaseExpiry;
use crate::test_util::timestamps::{
    epoch_parts, instant, read_of, Read, RANGE_END, READ_PINS, TEXT_PINS, YEAR_9999_END_SECS,
};

/// The nanoseconds a TEXT column keeps: whole milliseconds, the rest cut.
fn millis_of(nanos: u32) -> u32 {
    nanos / 1_000_000 * 1_000_000
}

#[test]
fn a_timestamp_column_holds_z_and_exactly_three_fraction_digits() {
    for pin in TEXT_PINS {
        assert_eq!(ts_to_text(pin.at()), pin.millis_z, "{pin:?}");
        assert_eq!(pin.millis_z.len(), 24, "the fixed width SQL compares by");
        // An age cutoff is bound as the same text.
        assert_eq!(
            cutoff_text(instant(pin.secs + 90, pin.nanos), Duration::from_secs(90)).unwrap(),
            pin.millis_z,
            "{pin:?}"
        );
        assert_eq!(
            cutoff_text(pin.at(), Duration::ZERO).unwrap(),
            pin.millis_z,
            "{pin:?}"
        );
    }
}

/// An age too long for the duration type, and one that fits it but reaches
/// before the earliest timestamp, are both refused with an error.
#[test]
fn an_age_cutoff_out_of_range_is_an_error_not_a_panic() {
    for secs in [10_000_000_000_000, u64::MAX] {
        let err = cutoff_text(TEXT_PINS[0].at(), Duration::from_secs(secs)).unwrap_err();
        assert!(
            err.to_string().contains("age duration out of range"),
            "{secs}: {err}"
        );
    }
}

#[test]
fn a_timestamp_column_reads_back_every_spelling_lambo_writes() {
    let read = |text: &str| read_of(text_to_ts(text));
    for pin in TEXT_PINS {
        assert_eq!(
            read(pin.millis_z),
            Read::At(pin.secs, millis_of(pin.nanos)),
            "{pin:?}"
        );
        assert_eq!(read(pin.auto_z), Read::At(pin.secs, pin.nanos), "{pin:?}");
        assert_eq!(read(pin.offset), Read::At(pin.secs, pin.nanos), "{pin:?}");
        assert_eq!(read(pin.secs_z), Read::At(pin.secs, 0), "{pin:?}");
        assert_eq!(read(pin.display), Read::Refused, "{pin:?}");
    }
    // The erasure tombstone's expiry, and the year-9999 literal older tests
    // and stores carry: both are past the timestamp range (#362). A lease
    // column reads them as "never"; any other column as the end of the range.
    for text in ["9999-12-31T23:59:59.000Z", "9999-12-31T00:00:00.000Z"] {
        assert_eq!(text_to_expiry(text).unwrap(), LeaseExpiry::Never);
        assert_eq!(read(text), RANGE_END);
    }
    assert_eq!(
        LeaseExpiry::Never.to_millis_z_text(),
        "9999-12-31T23:59:59.000Z"
    );
    assert_eq!(
        crate::store::lease_expiry::NEVER_EPOCH_SECS,
        YEAR_9999_END_SECS
    );
    // The last millisecond in range is an instant in both.
    assert_eq!(
        text_to_expiry("9999-12-30T22:00:00.999Z").unwrap(),
        LeaseExpiry::At(instant(253_402_207_200, 999_000_000))
    );
}

#[test]
fn a_timestamp_column_accepts_and_refuses_like_the_strict_reader() {
    for pin in READ_PINS {
        assert_eq!(
            read_of(text_to_ts(pin.input)),
            pin.stored_strict(),
            "{:?}",
            pin.input
        );
    }
}

/// Through the store itself: the column holds the fixed-width text, and a
/// load gives the instant back cut to the millisecond.
#[tokio::test]
async fn a_flushed_timestamp_is_stored_as_millisecond_text_and_loads_cut_to_it() {
    let store = test_store();
    store.init_schema().await.unwrap();
    for (n, pin) in TEXT_PINS.iter().enumerate() {
        let sid = SessionId::from(format!("ts-pin-{n}").as_str());
        let id = NodeId::new();
        let Mutation::UpsertNode {
            node: NodeKind::Interaction(mut interaction),
        } = plant_interaction(&sid, id, None, pin.at())
        else {
            unreachable!()
        };
        interaction.event_time = Some(pin.at());
        store
            .flush(
                &MutationBatch {
                    mutations: vec![Mutation::UpsertNode {
                        node: NodeKind::Interaction(interaction),
                    }],
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        let (created, event): (String, Option<String>) =
            sqlx::query_as("SELECT created_at, event_time FROM interactions WHERE id = ?")
                .bind(id.0.to_string())
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(created, pin.millis_z, "{pin:?}");
        assert_eq!(event.as_deref(), Some(pin.millis_z), "{pin:?}");
        let loaded = store.load_session(&sid).await.unwrap();
        let want = (pin.secs, millis_of(pin.nanos));
        assert_eq!(epoch_parts(loaded.interactions[0].created_at), want);
        assert_eq!(
            loaded.interactions[0].event_time.map(epoch_parts),
            Some(want)
        );
    }
}

/// #362: a store written before the move can hold text that names an instant
/// past the timestamp range (an `event_time` or a reservation late in year
/// 9999) or a second `:60`. Such a store still opens: the row is read as the
/// end of the range, or as second `:59`, and reading does not rewrite it.
#[tokio::test]
async fn a_row_past_the_timestamp_range_loads_as_its_end_and_is_not_rewritten() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("past-range");
    let (late, leap, plain) = (NodeId::new(), NodeId::new(), NodeId::new());
    let created = instant(crate::test_util::timestamps::BASE_SECS, 0);
    store
        .flush(
            &MutationBatch {
                mutations: vec![
                    plant_interaction(&sid, late, None, created),
                    plant_interaction(&sid, leap, Some(late), created),
                ],
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    const LATE: &str = "9999-12-31T12:00:00.000Z";
    const LEAP: &str = "2026-12-31T23:59:60.250Z";
    const LATE_RESERVATION: &str = "9999-12-31T23:59:59.999Z";
    for (id, text) in [(late, LATE), (leap, LEAP)] {
        sqlx::query("UPDATE interactions SET event_time = ?1 WHERE id = ?2")
            .bind(text)
            .bind(id.0.to_string())
            .execute(store.pool())
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO reservations (session_id, node_id, agent_id, expires_at) \
         VALUES (?1, ?2, 'a', ?3)",
    )
    .bind(&sid.0)
    .bind(NodeId::new().0.to_string())
    .bind(LATE_RESERVATION)
    .execute(store.pool())
    .await
    .unwrap();

    let stored = || async {
        let events: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id, event_time FROM interactions WHERE session_id = ?1")
                .bind(&sid.0)
                .fetch_all(store.pool())
                .await
                .unwrap();
        let reserved: Vec<String> =
            sqlx::query_scalar("SELECT expires_at FROM reservations WHERE session_id = ?1")
                .bind(&sid.0)
                .fetch_all(store.pool())
                .await
                .unwrap();
        (events, reserved)
    };
    let check = |loaded: &GraphSnapshot| {
        let event = |id: NodeId| {
            let i = loaded.interactions.iter().find(|i| i.id == id).unwrap();
            read_of(i.event_time.ok_or(()))
        };
        assert_eq!(event(late), RANGE_END);
        assert_eq!(event(leap), Read::At(1_798_761_599, 250_000_000));
        assert_eq!(
            read_of(Ok::<_, ()>(loaded.reservations[0].expires_at)),
            RANGE_END
        );
        // The about-time a verdict reads is the event time capped at the
        // write time, so the clamp changes none: both are the write time.
        for i in &loaded.interactions {
            assert_eq!(
                i.event_time.unwrap_or(i.created_at).min(i.created_at),
                created
            );
        }
    };

    check(&store.load_session(&sid).await.unwrap());
    // A later write to the session leaves the rows it does not name alone.
    store
        .flush(
            &MutationBatch {
                mutations: vec![plant_interaction(&sid, plain, Some(leap), created)],
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    check(&store.load_session(&sid).await.unwrap());
    let (events, reserved) = stored().await;
    let text_of = |id: NodeId| {
        let id = id.0.to_string();
        events.iter().find(|(i, _)| *i == id).unwrap().1.clone()
    };
    assert_eq!(text_of(late).as_deref(), Some(LATE));
    assert_eq!(text_of(leap).as_deref(), Some(LEAP));
    assert_eq!(text_of(plain), None);
    assert_eq!(reserved, vec![LATE_RESERVATION.to_string()]);
}

/// #362: a lease whose stored expiry is past the timestamp range (the erasure
/// tombstone, or a hand-made row in year 9999) never lapses. It is read as
/// `Never`, nobody else acquires over it, and its text stays as written.
#[tokio::test]
async fn a_lease_past_the_timestamp_range_never_lapses() {
    use crate::store::lease::{LeaseHolder, LeaseOutcome};
    let store = test_store();
    store.init_schema().await.unwrap();
    let me = LeaseHolder {
        agent: AgentId::new("me"),
        pid: 1,
        host: "test".into(),
        endpoint: None,
    };
    for (n, text) in [
        "9999-12-31T23:59:59.000Z",
        "9999-12-31T00:00:00.000Z",
        "9999-12-30T22:00:01.000Z",
    ]
    .into_iter()
    .enumerate()
    {
        let sid = SessionId::from(format!("held-forever-{n}").as_str());
        sqlx::query(
            "INSERT INTO session_leases \
                 (session_id, holder, acquired_at, expires_at, current_token, endpoint) \
             VALUES (?1, 'other@host#9', '2026-12-22T10:00:00.000Z', ?2, 7, NULL)",
        )
        .bind(&sid.0)
        .bind(text)
        .execute(store.pool())
        .await
        .unwrap();
        let read = store.read_lease(&sid).await.unwrap().expect("the row");
        assert_eq!(read.expires_at, LeaseExpiry::Never, "{text}");
        assert!(read.expires_at.is_after(crate::time::Timestamp::now()));
        assert!(read.expires_at.is_after(crate::time::Timestamp::MAX));
        let outcome = store
            .acquire_lease(&sid, &me, Duration::from_secs(60))
            .await
            .unwrap();
        assert!(
            matches!(
                &outcome,
                LeaseOutcome::Held { current, .. }
                    if current.holder == "other@host#9"
                        && current.token == 7
                        && current.expires_at == LeaseExpiry::Never
            ),
            "{text}: {outcome:?}"
        );
        let after: String =
            sqlx::query_scalar("SELECT expires_at FROM session_leases WHERE session_id = ?1")
                .bind(&sid.0)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(after, text, "reading and a refused acquire rewrite nothing");
    }
    // The last instant in range is an ordinary expiry, not `Never`.
    let sid = SessionId::from("held-to-the-end");
    sqlx::query(
        "INSERT INTO session_leases \
             (session_id, holder, acquired_at, expires_at, current_token, endpoint) \
         VALUES (?1, 'other@host#9', '2026-12-22T10:00:00.000Z', \
                 '9999-12-30T22:00:00.999Z', 7, NULL)",
    )
    .bind(&sid.0)
    .execute(store.pool())
    .await
    .unwrap();
    let read = store.read_lease(&sid).await.unwrap().expect("the row");
    assert_eq!(
        read.expires_at,
        LeaseExpiry::At(instant(253_402_207_200, 999_000_000))
    );
}
