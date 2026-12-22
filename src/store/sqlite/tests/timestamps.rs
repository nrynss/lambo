//! The SQLite store's TEXT timestamp columns (#362): what is written, what is
//! read back, and what the reader accepts and refuses. Expected values are
//! rows of `crate::test_util::timestamps`, which name no timestamp type.

use super::super::codec::{cutoff_text, text_to_event, text_to_expiry, text_to_ts, ts_to_text};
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
        if !pin.input.starts_with(['+', '-']) {
            assert_eq!(
                read_of(text_to_event(pin.input)),
                pin.event_strict(),
                "event_time {:?}",
                pin.input
            );
        }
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
        interaction.event_time = Some(pin.at().into());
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

/// A flushed session: `turns` interactions one second apart, each deriving the
/// one Constraint returned, with the given text put in each turn's
/// `event_time` column by hand (as a store written before #362 has it).
async fn planted_event_times(
    store: &SqliteStore,
    sid: &SessionId,
    event_times: &[&str],
) -> (NodeId, Vec<NodeId>) {
    let created = |n: usize| instant(crate::test_util::timestamps::BASE_SECS + n as i64, 0);
    let turns: Vec<NodeId> = event_times.iter().map(|_| NodeId::new()).collect();
    let concept = NodeId::new();
    let mut mutations = Vec::new();
    for (n, id) in turns.iter().enumerate() {
        let previous = n.checked_sub(1).map(|p| turns[p]);
        mutations.push(plant_interaction(sid, *id, previous, created(n)));
    }
    mutations.push(plant_concept(
        sid,
        concept,
        turns[0],
        "the lease holds",
        ConceptType::Constraint,
        created(0),
    ));
    for (n, id) in turns.iter().enumerate() {
        mutations.push(Mutation::UpsertEdge {
            edge: Edge {
                id: NodeId::new(),
                session_id: sid.clone(),
                source: *id,
                target: concept,
                edge_type: EdgeType::Derives,
                weight: 1.0,
                reinforcements: 1,
                created_at: created(n),
                last_reinforced: created(n),
                event_time: None,
            },
        });
        if let Some(previous) = n.checked_sub(1) {
            mutations.push(Mutation::UpsertEdge {
                edge: Edge {
                    id: NodeId::new(),
                    session_id: sid.clone(),
                    source: *id,
                    target: turns[previous],
                    edge_type: EdgeType::Temporal,
                    weight: 1.0,
                    reinforcements: 1,
                    created_at: created(n),
                    last_reinforced: created(n),
                    event_time: None,
                },
            });
        }
    }
    store
        .flush(
            &MutationBatch {
                mutations,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    for (id, text) in turns.iter().zip(event_times) {
        for sql in [
            "UPDATE interactions SET event_time = ?1 WHERE id = ?2",
            "UPDATE edges SET event_time = ?1 WHERE source = ?2",
        ] {
            sqlx::query(sql)
                .bind(text)
                .bind(id.0.to_string())
                .execute(store.pool())
                .await
                .unwrap();
        }
    }
    (concept, turns)
}

/// #362: a store written before the move can hold an `event_time` past the
/// timestamp range (late in year 9999). Such a store
/// opens, the instant is kept exactly, and neither reading the row nor
/// reinforcing its edge changes the text. A second `:60` reads as `:59`, and a
/// hand-made reservation past the range as the end of it.
#[tokio::test]
async fn an_event_time_past_the_range_is_kept_through_load_and_reinforcement() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("past-range");
    const TEXTS: [&str; 2] = ["9999-12-31T12:00:00.000Z", "2026-12-31T23:59:60.250Z"];
    const LATE_RESERVATION: &str = "9999-12-31T23:59:59.999Z";
    let (concept, turns) = planted_event_times(&store, &sid, &TEXTS).await;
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

    let texts = |table: &'static str, key: &'static str| {
        let (store, turns) = (&store, &turns);
        async move {
            let mut out = Vec::new();
            for id in turns {
                let text: String = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                    "SELECT event_time FROM {table} WHERE {key} = ?1"
                )))
                .bind(id.0.to_string())
                .fetch_one(store.pool())
                .await
                .unwrap();
                out.push(text);
            }
            out
        }
    };
    const WANT: [(i64, u32); 2] = [(253_402_257_600, 0), (1_798_761_599, 250_000_000)];

    let mut loaded = load_session_async(&store, &sid).await.unwrap();
    let snap = store.load_session(&sid).await.unwrap();
    assert_eq!(epoch_parts(snap.reservations[0].expires_at), {
        let Read::At(secs, nanos) = RANGE_END else {
            unreachable!()
        };
        (secs, nanos)
    });
    for (id, want) in turns.iter().zip(WANT) {
        let i = snap.interactions.iter().find(|i| i.id == *id).unwrap();
        assert_eq!(epoch_parts(i.event_time.unwrap()), want);
        let e = snap
            .edges
            .iter()
            .find(|e| e.source == *id && e.edge_type == EdgeType::Derives && e.target == concept);
        assert_eq!(epoch_parts(e.unwrap().event_time.unwrap()), want);
    }

    // Reinforcing an edge writes its whole row again, its own date included.
    let graph = &mut loaded.graph;
    let _ = graph.drain_log();
    for id in &turns {
        let edge = graph
            .edge_between(*id, concept, EdgeType::Derives)
            .unwrap()
            .clone();
        graph.upsert_edge(edge).unwrap();
    }
    let batch = graph.drain_log();
    assert_eq!(batch.mutations.len(), turns.len());
    store.flush(&batch, None).await.unwrap();
    let reinforced: Vec<i64> =
        sqlx::query_scalar("SELECT reinforcements FROM edges WHERE target = ?1")
            .bind(concept.0.to_string())
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert!(reinforced.iter().all(|n| *n > 1), "{reinforced:?}");
    // The interactions' rows were not named by the write.
    assert_eq!(texts("interactions", "id").await, TEXTS);
    // The one text that moves is the leap second Lambo no longer has.
    let mut edges = TEXTS;
    edges[1] = "2026-12-31T23:59:59.250Z";
    assert_eq!(
        texts("edges", "edge_type = 'Derives' AND source").await,
        edges
    );
    let reserved: String =
        sqlx::query_scalar("SELECT expires_at FROM reservations WHERE session_id = ?1")
            .bind(&sid.0)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(reserved, LATE_RESERVATION);
}

/// #362: the Solo recurrence term reads the distance between stored event
/// times and never caps them at the write time, so two that are a day apart
/// past the range must stay two sessions, as they were under chrono.
#[tokio::test]
async fn event_times_past_the_range_keep_their_solo_sessions() {
    use crate::canon::solo_breakdown;
    let store = test_store();
    store.init_schema().await.unwrap();
    for (n, (texts, sessions)) in [
        (
            vec!["9999-12-30T22:30:00.000Z", "9999-12-31T23:00:00.000Z"],
            2,
        ),
        (
            vec!["9999-12-30T12:00:00.000Z", "9999-12-31T13:00:00.000Z"],
            2,
        ),
        (
            vec!["9999-12-31T00:00:00.000Z", "9999-12-31T23:00:00.000Z"],
            1,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let sid = SessionId::from(format!("solo-past-range-{n}").as_str());
        let (concept, _) = planted_event_times(&store, &sid, &texts).await;
        let graph = load_session_async(&store, &sid).await.unwrap().graph;
        let Some(NodeKind::Concept(c)) = graph.node(concept) else {
            panic!("the concept");
        };
        // A Constraint scores 1.5 for each session: two are the 3.0 the
        // candidate bar asks for, one is not.
        let solo = solo_breakdown(&graph, c, 0);
        assert_eq!(solo.sessions, sessions, "{texts:?}");
        assert_eq!(solo.score, sessions as f64 * 1.5, "{texts:?}");
    }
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
