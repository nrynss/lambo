//! The SQLite store's TEXT timestamp columns (#362): what is written, what is
//! read back, and what the reader accepts and refuses. Expected values are
//! rows of `crate::test_util::timestamps`, which name no timestamp type.

use super::super::codec::{cutoff_text, text_to_ts, ts_to_text};
use super::*;
use crate::test_util::timestamps::{
    epoch_parts, instant, read_of, Read, READ_PINS, TEXT_PINS, YEAR_9999_END_SECS,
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
    // and stores carry.
    assert_eq!(
        read("9999-12-31T23:59:59.000Z"),
        Read::At(YEAR_9999_END_SECS, 0)
    );
    assert_eq!(
        read("9999-12-31T00:00:00.000Z"),
        Read::At(YEAR_9999_END_SECS - 86_399, 0)
    );
}

#[test]
fn a_timestamp_column_accepts_and_refuses_like_the_strict_reader() {
    for pin in READ_PINS {
        assert_eq!(
            read_of(text_to_ts(pin.input)),
            pin.strict,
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
