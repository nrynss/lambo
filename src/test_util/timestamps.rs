//! The published text of a timestamp, pinned ahead of the move from `chrono`
//! to `jiff` (#362).
//!
//! Every test that reads these tables states what it expects as a string
//! literal, or as whole seconds and nanoseconds since the Unix epoch, so the
//! same assertions must hold byte for byte once the timestamp type changes.
//! The only code here that names the timestamp library is [`instant`] and
//! [`epoch_parts`]: they are the two functions the switch rewrites, and nothing
//! else in a test that uses this module should need to change.
//!
//! Lambo writes a timestamp as text in five spellings. A row of [`TEXT_PINS`]
//! gives all five for one instant:
//!
//! | field | spelling | written by |
//! |-------|----------|------------|
//! | `offset` | `+00:00`, fraction of 0, 3, 6 or 9 digits | reserve, saints, `gc` stats, the ledger, canon reports, the web feed |
//! | `auto_z` | `Z`, fraction of 0, 3, 6 or 9 digits | serde JSON of every stored type, `lambo stats --store` |
//! | `secs_z` | `Z`, fraction cut off | recall's warning lines, `last demotion` |
//! | `millis_z` | `Z`, exactly 3 digits, the rest cut off | the SQLite store's TEXT columns, `session verify` |
//! | `display` | `YYYY-MM-DD HH:MM:SS[.fff] UTC` | the soft-lock refusal, `retired at:` |
//!
//! The fraction is never the shortest one: half a second is `.500`, never
//! `.5`, and 120 ms is `.120`. A cut fraction is cut, never rounded, and a cut
//! before 1970 still moves toward the earlier second.

use chrono::{DateTime, Utc};

/// The instant `secs` whole seconds and `nanos` nanoseconds after the Unix
/// epoch (`nanos` below one second; `secs` may be negative).
pub fn instant(secs: i64, nanos: u32) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, nanos).expect("an instant inside the supported range")
}

/// The inverse of [`instant`]: whole seconds since the Unix epoch, rounded
/// toward the past, and the nanoseconds after that second.
///
/// A leap second read from text (`23:59:60`) is the one case where the
/// nanoseconds reach a full second or more: the second stays `:59` and the
/// nanoseconds carry the extra second.
pub fn epoch_parts(at: DateTime<Utc>) -> (i64, u32) {
    (at.timestamp(), at.timestamp_subsec_nanos())
}

/// What a reader made of one input, as a [`Read`].
pub fn read_of<E>(read: Result<DateTime<Utc>, E>) -> Read {
    match read {
        Ok(at) => {
            let (secs, nanos) = epoch_parts(at);
            Read::At(secs, nanos)
        }
        Err(_) => Read::Refused,
    }
}

/// Whether `text` is a wall-clock instant in the `offset` spelling:
/// `YYYY-MM-DDTHH:MM:SS`, then nothing or a fraction of exactly 3, 6 or 9
/// digits, then `+00:00`. For the places that stamp the time themselves, where
/// a test cannot choose the instant.
pub fn is_offset_spelling(text: &str) -> bool {
    let Some(head) = text.strip_suffix("+00:00") else {
        return false;
    };
    let (seconds, fraction) = match head.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => (head, None),
    };
    let shape = |text: &str, pattern: &str| {
        text.len() == pattern.len()
            && text.bytes().zip(pattern.bytes()).all(|(b, p)| match p {
                b'd' => b.is_ascii_digit(),
                _ => b == p,
            })
    };
    shape(seconds, "dddd-dd-ddTdd:dd:dd")
        && fraction
            .is_none_or(|f| matches!(f.len(), 3 | 6 | 9) && f.bytes().all(|b| b.is_ascii_digit()))
}

/// One instant and each published spelling of it.
#[derive(Clone, Copy, Debug)]
pub struct TextPin {
    /// Whole seconds since the Unix epoch.
    pub secs: i64,
    /// Nanoseconds after `secs`.
    pub nanos: u32,
    /// `+00:00`, with the fraction at 0, 3, 6 or 9 digits.
    pub offset: &'static str,
    /// `Z`, with the fraction at 0, 3, 6 or 9 digits.
    pub auto_z: &'static str,
    /// `Z`, whole seconds.
    pub secs_z: &'static str,
    /// `Z`, exactly three fraction digits.
    pub millis_z: &'static str,
    /// The space-separated form that ends in ` UTC`.
    pub display: &'static str,
}

impl TextPin {
    /// The instant itself.
    pub fn at(&self) -> DateTime<Utc> {
        instant(self.secs, self.nanos)
    }
}

/// 2026-12-22T10:00:00Z, the second every row but the last starts from.
pub const BASE_SECS: i64 = 1_797_933_600;

/// Instants with 0, 1, 2, 3, 6 and 9 significant fraction digits, and one
/// before 1970 (where cutting the fraction must not round toward zero).
pub const TEXT_PINS: [TextPin; 7] = [
    TextPin {
        secs: BASE_SECS,
        nanos: 0,
        offset: "2026-12-22T10:00:00+00:00",
        auto_z: "2026-12-22T10:00:00Z",
        secs_z: "2026-12-22T10:00:00Z",
        millis_z: "2026-12-22T10:00:00.000Z",
        display: "2026-12-22 10:00:00 UTC",
    },
    TextPin {
        secs: BASE_SECS,
        nanos: 500_000_000,
        offset: "2026-12-22T10:00:00.500+00:00",
        auto_z: "2026-12-22T10:00:00.500Z",
        secs_z: "2026-12-22T10:00:00Z",
        millis_z: "2026-12-22T10:00:00.500Z",
        display: "2026-12-22 10:00:00.500 UTC",
    },
    TextPin {
        secs: BASE_SECS,
        nanos: 120_000_000,
        offset: "2026-12-22T10:00:00.120+00:00",
        auto_z: "2026-12-22T10:00:00.120Z",
        secs_z: "2026-12-22T10:00:00Z",
        millis_z: "2026-12-22T10:00:00.120Z",
        display: "2026-12-22 10:00:00.120 UTC",
    },
    TextPin {
        secs: BASE_SECS,
        nanos: 123_000_000,
        offset: "2026-12-22T10:00:00.123+00:00",
        auto_z: "2026-12-22T10:00:00.123Z",
        secs_z: "2026-12-22T10:00:00Z",
        millis_z: "2026-12-22T10:00:00.123Z",
        display: "2026-12-22 10:00:00.123 UTC",
    },
    TextPin {
        secs: BASE_SECS,
        nanos: 123_456_000,
        offset: "2026-12-22T10:00:00.123456+00:00",
        auto_z: "2026-12-22T10:00:00.123456Z",
        secs_z: "2026-12-22T10:00:00Z",
        millis_z: "2026-12-22T10:00:00.123Z",
        display: "2026-12-22 10:00:00.123456 UTC",
    },
    TextPin {
        secs: BASE_SECS,
        nanos: 123_456_789,
        offset: "2026-12-22T10:00:00.123456789+00:00",
        auto_z: "2026-12-22T10:00:00.123456789Z",
        secs_z: "2026-12-22T10:00:00Z",
        millis_z: "2026-12-22T10:00:00.123Z",
        display: "2026-12-22 10:00:00.123456789 UTC",
    },
    TextPin {
        secs: -1,
        nanos: 999_500_000,
        offset: "1969-12-31T23:59:59.999500+00:00",
        auto_z: "1969-12-31T23:59:59.999500Z",
        secs_z: "1969-12-31T23:59:59Z",
        millis_z: "1969-12-31T23:59:59.999Z",
        display: "1969-12-31 23:59:59.999500 UTC",
    },
];

/// What a reader of timestamp text does with one input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// Accepted, as this instant: seconds and nanoseconds as [`epoch_parts`]
    /// gives them.
    At(i64, u32),
    /// Refused.
    Refused,
}

/// One input and what each of the two readers does with it.
#[derive(Clone, Copy, Debug)]
pub struct ReadPin {
    /// The text.
    pub input: &'static str,
    /// The strict reader: `canon --at`, `session verify --at` (after
    /// trimming) and the SQLite store's TEXT columns.
    pub strict: Read,
    /// The lenient reader: every serde field, which is how an MCP
    /// `event_time` and a stored type's JSON are read.
    pub lenient: Read,
}

const fn both(input: &'static str, read: Read) -> ReadPin {
    ReadPin {
        input,
        strict: read,
        lenient: read,
    }
}

const fn lenient_only(input: &'static str, read: Read) -> ReadPin {
    ReadPin {
        input,
        strict: Read::Refused,
        lenient: read,
    }
}

/// 9999-12-31T23:59:59Z.
pub const YEAR_9999_END_SECS: i64 = 253_402_300_799;

/// What is accepted and what is refused today, by each reader.
///
/// The rows marked `jiff 1:` are where `jiff::Timestamp`'s own parser was
/// measured to answer differently (jiff 1.1.1 against chrono 0.4.46), so they
/// are the rows a careless switch breaks.
pub const READ_PINS: &[ReadPin] = &[
    // The plain forms, with every fraction width up to nine digits.
    both("2026-12-22T10:00:00Z", Read::At(BASE_SECS, 0)),
    both("2026-12-22T10:00:00.5Z", Read::At(BASE_SECS, 500_000_000)),
    both("2026-12-22T10:00:00.12Z", Read::At(BASE_SECS, 120_000_000)),
    both("2026-12-22T10:00:00.123Z", Read::At(BASE_SECS, 123_000_000)),
    both(
        "2026-12-22T10:00:00.123456Z",
        Read::At(BASE_SECS, 123_456_000),
    ),
    both(
        "2026-12-22T10:00:00.123456789Z",
        Read::At(BASE_SECS, 123_456_789),
    ),
    // jiff 1: refuses more than nine fraction digits. Today the tenth and
    // later digits are dropped.
    both(
        "2026-12-22T10:00:00.1234567891Z",
        Read::At(BASE_SECS, 123_456_789),
    ),
    // Offsets: every spelling of UTC, and a real offset converted to UTC.
    both("2026-12-22T10:00:00+00:00", Read::At(BASE_SECS, 0)),
    both("2026-12-22T10:00:00-00:00", Read::At(BASE_SECS, 0)),
    both("2026-12-22T15:30:00+05:30", Read::At(BASE_SECS, 0)),
    both(
        "2026-12-22T10:00:00.500+00:00",
        Read::At(BASE_SECS, 500_000_000),
    ),
    both("2026-12-22T10:00:00+23:59", Read::At(BASE_SECS - 86_340, 0)),
    // jiff 1: accepts `+24:00`, an hour-only offset and an offset with seconds.
    both("2026-12-22T10:00:00+24:00", Read::Refused),
    both("2026-12-22T10:00:00+05", Read::Refused),
    both("2026-12-22T10:00:00+00:00:00", Read::Refused),
    // Lower-case letters and a space for the `T` are accepted by both readers.
    both("2026-12-22t10:00:00z", Read::At(BASE_SECS, 0)),
    both("2026-12-22 10:00:00Z", Read::At(BASE_SECS, 0)),
    // What only the lenient reader takes. jiff 1: refuses all of these but the
    // colonless offset.
    lenient_only("2026-12-22T10:00:00+0530", Read::At(BASE_SECS - 19_800, 0)),
    lenient_only("2026-12-22T10:00:00 Z", Read::At(BASE_SECS, 0)),
    lenient_only(" 2026-12-22T10:00:00Z", Read::At(BASE_SECS, 0)),
    lenient_only("2026-12-22T10:00:00Z ", Read::At(BASE_SECS, 0)),
    lenient_only("2026-12-22T1:00:00Z", Read::At(BASE_SECS - 32_400, 0)),
    lenient_only("26-12-22T10:00:00Z", Read::At(-61_315_970_400, 0)),
    // The display form (` UTC`), which the lenient reader takes back whatever
    // its fraction. jiff 1: refuses it.
    lenient_only("2026-12-22 10:00:00 UTC", Read::At(BASE_SECS, 0)),
    lenient_only(
        "2026-12-22 10:00:00.500 UTC",
        Read::At(BASE_SECS, 500_000_000),
    ),
    // U+2212 MINUS SIGN for the offset's sign. jiff 1: refuses it.
    both("2026-12-22T10:00:00\u{2212}00:00", Read::At(BASE_SECS, 0)),
    // jiff 1: accepts each of the next five (no seconds, the basic format, a
    // bracketed zone after the offset, a comma for the fraction).
    both("2026-12-22T10:00Z", Read::Refused),
    both("20261222T100000Z", Read::Refused),
    both("2026-12-22T10:00:00Z[UTC]", Read::Refused),
    both("2026-12-22T10:00:00+00:00[UTC]", Read::Refused),
    both("2026-12-22T10:00:00,5Z", Read::Refused),
    // No offset, no time, not a date at all.
    both("2026-12-22T10:00:00", Read::Refused),
    both("2026-12-22", Read::Refused),
    both("2026-12-22T10:00:00.Z", Read::Refused),
    both("2026-12-22T24:00:00Z", Read::Refused),
    both("2026-02-30T10:00:00Z", Read::Refused),
    both("2026-13-01T00:00:00Z", Read::Refused),
    both("", Read::Refused),
    both("now", Read::Refused),
    both("1797933600", Read::Refused),
    // A leap second is kept: second 59 with a full extra second of
    // nanoseconds. jiff 1: reads `:60` as `:59`, one second earlier.
    both(
        "2026-12-31T23:59:60Z",
        Read::At(1_798_761_599, 1_000_000_000),
    ),
    both(
        "2026-12-31T23:59:60.25Z",
        Read::At(1_798_761_599, 1_250_000_000),
    ),
    // Any second may be written `:60`, not only a day's last.
    both(
        "2026-12-22T10:00:60Z",
        Read::At(BASE_SECS + 59, 1_000_000_000),
    ),
    // The ends of the four-digit years. jiff 1: its last instant is
    // 9999-12-30T22:00:00.999999999Z, so it refuses the next three.
    both("9999-12-30T22:00:01Z", Read::At(253_402_207_201, 0)),
    both("9999-12-31T23:59:59Z", Read::At(YEAR_9999_END_SECS, 0)),
    both(
        "9999-12-31T23:59:59.999999999Z",
        Read::At(YEAR_9999_END_SECS, 999_999_999),
    ),
    both("0000-01-01T00:00:00Z", Read::At(-62_167_219_200, 0)),
    both("10000-01-01T00:00:00Z", Read::Refused),
    // Years outside 0000 to 9999, which only the lenient reader takes.
    // jiff 1: refuses the first two (a signed year needs six digits there) and
    // the last (past its range), and accepts the six-digit negative year.
    lenient_only("-0001-01-01T00:00:00Z", Read::At(-62_198_755_200, 0)),
    lenient_only("-9999-01-01T00:00:00Z", Read::At(-377_705_116_800, 0)),
    lenient_only("-000001-01-01T00:00:00Z", Read::At(-62_198_755_200, 0)),
    lenient_only("+010000-01-01T00:00:00Z", Read::At(253_402_300_800, 0)),
];

/// A session to seed a store with, where every timestamp is `at`: one
/// interaction, one Canonical concept derived from it (no vector), the
/// promotion events that took it there, and one retired alias of it.
pub struct Planted {
    /// The snapshot to seed.
    pub snapshot: crate::types::GraphSnapshot,
    /// The Canonical concept.
    pub saint: crate::types::NodeId,
    /// The retired alias's old id.
    pub alias: crate::types::NodeId,
}

/// [`Planted`] for `session` at `at`.
pub fn planted(session: &str, at: DateTime<Utc>) -> Planted {
    use crate::types::{
        AgentId, CanonizationEvent, CanonizationStatus, Concept, ConceptType, Edge, EdgeType,
        GraphSnapshot, Interaction, NodeId, RetiredAlias, SessionId,
    };
    let sid = SessionId::from(session);
    let (origin, saint, alias) = (NodeId::new(), NodeId::new(), NodeId::new());
    let concept = |id, content: &str, status| Concept {
        id,
        session_id: sid.clone(),
        content: content.into(),
        canonical_key: content.to_lowercase(),
        concept_type: ConceptType::Logic,
        origin_interaction: origin,
        origin_agent: AgentId::from("agent-a"),
        created_at: at,
        access_count: 0,
        last_accessed: None,
        gc_survived: 0,
        canonization_status: status,
        blast_radius: None,
        last_demotion_time: None,
        embedding: None,
        human_confirmed: 0,
        embedding_source: None,
        chunk_group_id: None,
    };
    let steps = [
        (CanonizationStatus::None, CanonizationStatus::Candidate),
        (CanonizationStatus::Candidate, CanonizationStatus::Venerable),
        (CanonizationStatus::Venerable, CanonizationStatus::Canonical),
    ];
    let snapshot = GraphSnapshot {
        session_id: sid.clone(),
        interactions: vec![Interaction {
            id: origin,
            session_id: sid.clone(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: None,
            previous_id: None,
            created_at: at,
            event_time: None,
        }],
        concepts: vec![concept(
            saint,
            "pinned ruling",
            CanonizationStatus::Canonical,
        )],
        edges: vec![Edge {
            id: NodeId::new(),
            session_id: sid.clone(),
            source: origin,
            target: saint,
            edge_type: EdgeType::Derives,
            weight: 1.0,
            reinforcements: 1,
            created_at: at,
            last_reinforced: at,
            event_time: None,
        }],
        canonization_events: steps
            .into_iter()
            .map(|(from_status, to_status)| CanonizationEvent {
                id: NodeId::new(),
                session_id: sid.clone(),
                node_id: saint,
                from_status,
                to_status,
                blast_radius: Some(0),
                last_demotion_time: None,
                occurred_at: at,
                reason: None,
            })
            .collect(),
        retired_aliases: vec![RetiredAlias {
            session_id: sid.clone(),
            concept: concept(
                alias,
                "pinned ruling, older wording",
                CanonizationStatus::None,
            ),
            target: saint,
            edges: Vec::new(),
            retired_at: at,
        }],
        ..Default::default()
    };
    Planted {
        snapshot,
        saint,
        alias,
    }
}
