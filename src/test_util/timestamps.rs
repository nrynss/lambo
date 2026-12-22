//! The published text of a timestamp, pinned across the move from `chrono`
//! to `jiff` (#362).
//!
//! Every test that reads these tables states what it expects as a string
//! literal, or as whole seconds and nanoseconds since the Unix epoch, so the
//! same assertions ran before the timestamp type changed and run after it.
//! The switch rewrote the bodies of [`instant`] and [`epoch_parts`] and the
//! type name in the signatures here, and the rows listed below.
//!
//! Every row of [`TEXT_PINS`] held byte for byte through the switch. So did
//! every row of [`READ_PINS`] outside the groups below: jiff's own parser
//! answers some of those differently (the rows marked `jiff 1:`), which is why
//! Lambo reads text with its own reader ([`crate::time`]) and never with
//! jiff's. The rows in these groups name instants no `jiff::Timestamp` holds.
//! #362 decided each, and their rows changed with it:
//!
//! - **Leap second**: a second written `:60` is read as `:59` with the same
//!   fraction. chrono kept the extra second. Three rows.
//! - **Range ends**: input after `9999-12-30T22:00:00.999999999Z`
//!   (`9999-12-30T22:00:01Z`, both `9999-12-31` rows, `+010000-01-01` and
//!   `+262142-12-31`) or
//!   before `-009999-01-02T01:59:59Z` (`-9999-01-01`) is refused, with an
//!   error that names the limit. Six rows. A **stored** `event_time` past an
//!   end is read as the instant it names, and any other stored text as that end
//!   ([`STORED_PINS`]), so a store written before the switch still opens.
//! - **The erasure tombstone**: its expiry, `9999-12-31T23:59:59Z`
//!   ([`YEAR_9999_END_SECS`]), is past the same end. It is still written and
//!   read as that text, as `LeaseExpiry::Never`
//!   (`crate::store::lease_expiry`). The tests are the tombstone test in
//!   `crate::timestamp_text_tests` and the two year-9999 reads in the SQLite
//!   column test.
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
//! | `display` | `YYYY-MM-DD HH:MM:SS[.fff] UTC` | the soft-lock refusal, `retired at:` in `lambo_inspect` and `lambo inspect`; unpinned diagnostics below |
//!
//! Five diagnostics also write the display form, and no test pins them: the
//! demo's script-clock error (`cli::demo`), the warning that re-anchors the GC
//! clock (`daemon`) and three log lines about the related pairs' retry
//! (`embed::canary`). Their text may change with the type.
//!
//! The fraction is never the shortest one: half a second is `.500`, never
//! `.5`, and 120 ms is `.120`. A cut fraction is cut, never rounded, and a cut
//! before 1970 still moves toward the earlier second.

use crate::time::{EventTime, Timestamp};

/// The instant `secs` whole seconds and `nanos` nanoseconds after the Unix
/// epoch (`nanos` below one second; `secs` may be negative).
pub fn instant(secs: i64, nanos: u32) -> Timestamp {
    Timestamp::new(secs, nanos as i32).expect("an instant inside the supported range")
}

/// The inverse of [`instant`]: whole seconds since the Unix epoch, rounded
/// toward the past, and the nanoseconds after that second (always below one
/// second: a leap second read from text is second `:59`).
pub fn epoch_parts(at: impl Into<EventTime>) -> (i64, u32) {
    at.into().epoch_parts()
}

/// What a reader made of one input, as a [`Read`].
pub fn read_of<T: Into<EventTime>, E>(read: Result<T, E>) -> Read {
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
    pub fn at(&self) -> Timestamp {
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
///
/// Both columns are the answer for **input**. Stored text is read the same
/// way, except where it names an instant outside the timestamp range
/// ([`STORED_PINS`], [`ReadPin::stored_strict`], [`ReadPin::stored_lenient`]),
/// and that an `event_time` column takes a signed year
/// ([`ReadPin::event_strict`], [`ReadPin::event_lenient`]).
#[derive(Clone, Copy, Debug)]
pub struct ReadPin {
    /// The text.
    pub input: &'static str,
    /// The strict reader: `canon --at`, `session verify --at` (after
    /// trimming) and, for stored text, the SQLite store's TEXT columns.
    pub strict: Read,
    /// The lenient reader: an MCP `event_time` and, for stored text, every
    /// serde field of a stored type's JSON.
    pub lenient: Read,
}

impl ReadPin {
    /// What the strict reader of stored text (a SQLite TEXT column) makes of
    /// this input.
    pub fn stored_strict(&self) -> Read {
        match stored(self.input) {
            Some(pin) if !self.signed() => pin.clamped,
            _ => self.strict,
        }
    }

    /// What the lenient reader of stored text (a serde field of a stored
    /// type) makes of this input.
    pub fn stored_lenient(&self) -> Read {
        stored(self.input).map_or(self.lenient, |pin| pin.clamped)
    }

    /// What the reader of a stored `event_time` column (SQLite TEXT) makes of
    /// this input: the strict grammar and the signed years, and never an end of
    /// the range for an instant past it.
    pub fn event_strict(&self) -> Read {
        match stored(self.input) {
            Some(pin) => pin.event,
            None if self.signed() => self.lenient,
            None => self.strict,
        }
    }

    /// What the reader of a stored type's `event_time` JSON field makes of this
    /// input.
    pub fn event_lenient(&self) -> Read {
        stored(self.input).map_or(self.lenient, |pin| pin.event)
    }

    fn signed(&self) -> bool {
        self.input.starts_with(['+', '-'])
    }
}

/// The last instant a timestamp holds, `9999-12-30T22:00:00.999999999Z`.
pub const RANGE_END: Read = Read::At(253_402_207_200, 999_999_999);
/// The first instant a timestamp holds, `-009999-01-02T01:59:59Z`.
pub const RANGE_START: Read = Read::At(-377_705_023_201, 0);

/// Text that names an instant outside the timestamp range, and what the two
/// readers of **stored** text make of it.
#[derive(Clone, Copy, Debug)]
pub struct StoredPin {
    /// The text. As input it is refused (its row in [`READ_PINS`]).
    pub input: &'static str,
    /// In a column Lambo's clock stamps: the nearest end of the range. The
    /// signed years are not in the strict grammar, so only the lenient reader
    /// takes those.
    pub clamped: Read,
    /// In an `event_time`: the instant itself, as chrono read it.
    pub event: Read,
}

/// Every row of [`READ_PINS`] that names an instant outside the range.
pub const STORED_PINS: &[StoredPin] = &[
    stored_pin("9999-12-30T22:00:01Z", RANGE_END, 253_402_207_201, 0),
    stored_pin("9999-12-31T23:59:59Z", RANGE_END, YEAR_9999_END_SECS, 0),
    stored_pin(
        "9999-12-31T23:59:59.999999999Z",
        RANGE_END,
        YEAR_9999_END_SECS,
        999_999_999,
    ),
    stored_pin("+010000-01-01T00:00:00Z", RANGE_END, 253_402_300_800, 0),
    stored_pin("+262142-12-31T23:59:59Z", RANGE_END, 8_210_266_876_799, 0),
    stored_pin("-9999-01-01T00:00:00Z", RANGE_START, -377_705_116_800, 0),
];

const fn stored_pin(input: &'static str, clamped: Read, secs: i64, nanos: u32) -> StoredPin {
    StoredPin {
        input,
        clamped,
        event: Read::At(secs, nanos),
    }
}

fn stored(input: &str) -> Option<&'static StoredPin> {
    STORED_PINS.iter().find(|pin| pin.input == input)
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

/// What is accepted and what is refused, by each reader.
///
/// The rows marked `jiff 1:` are where `jiff::Timestamp`'s own parser was
/// measured to answer differently (jiff 1.1.1 against chrono 0.4.46), so they
/// are the rows that break if that parser is ever put in front of input.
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
    // A leap second is read as second 59, with the fraction it was written
    // with (#362; chrono kept the extra second: a full second of nanoseconds
    // more on second 59). jiff 1: the same.
    both("2026-12-31T23:59:60Z", Read::At(1_798_761_599, 0)),
    both(
        "2026-12-31T23:59:60.25Z",
        Read::At(1_798_761_599, 250_000_000),
    ),
    // Any second may be written `:60`, not only a day's last.
    both("2026-12-22T10:00:60Z", Read::At(BASE_SECS + 59, 0)),
    // The end of the range, 9999-12-30T22:00:00.999999999Z: the last instant
    // is read, and input after it is refused (#362; chrono read the next
    // three, to the end of year 9999). jiff 1: the same.
    both(
        "9999-12-30T22:00:00.999999999Z",
        Read::At(253_402_207_200, 999_999_999),
    ),
    both("9999-12-30T22:00:01Z", Read::Refused),
    both("9999-12-31T23:59:59Z", Read::Refused),
    both("9999-12-31T23:59:59.999999999Z", Read::Refused),
    both("0000-01-01T00:00:00Z", Read::At(-62_167_219_200, 0)),
    both("10000-01-01T00:00:00Z", Read::Refused),
    // Years outside 0000 to 9999, which only the lenient reader takes.
    // jiff 1: refuses the first (a signed year needs six digits there), and
    // accepts the six-digit negative year.
    lenient_only("-0001-01-01T00:00:00Z", Read::At(-62_198_755_200, 0)),
    lenient_only("-000001-01-01T00:00:00Z", Read::At(-62_198_755_200, 0)),
    // The start of the range, -009999-01-02T01:59:59Z, and input past either
    // end in a signed year: refused (#362; chrono read both, as
    // -377_705_116_800 and 253_402_300_800 seconds).
    lenient_only("-9999-01-02T01:59:59Z", Read::At(-377_705_023_201, 0)),
    both("-9999-01-01T00:00:00Z", Read::Refused),
    both("+010000-01-01T00:00:00Z", Read::Refused),
    // chrono's own last second, and years past its range, which it refused
    // whatever the text was for ("input is out of range"). Stored text in such
    // a year is refused too: Lambo could never have written it.
    both("+262142-12-31T23:59:59Z", Read::Refused),
    both("+262143-01-01T00:00:00Z", Read::Refused),
    both("+300000-01-01T00:00:00Z", Read::Refused),
    both("-262144-12-31T23:59:59Z", Read::Refused),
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
pub fn planted(session: &str, at: Timestamp) -> Planted {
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

/// A snapshot with one row of every kind that holds a timestamp, and `at` in
/// every timestamp field. Every id is fixed, so its JSON is the same on every
/// run. No struct here is filled with `..`: a timestamp field added to any of
/// these types must be given a value here before the tests compile.
pub fn full_snapshot(at: Timestamp) -> crate::types::GraphSnapshot {
    use crate::test_util::props::{cid, sid};
    use crate::types::{
        AgentId, CanonizationEvent, CanonizationStatus, Concept, ConceptType, Edge, EdgeType,
        GcMark, GraphSnapshot, Interaction, NodeId, Reservation, RetiredAlias, WriteIntent,
        WriteIntentOutcome, WriteIntentPayload,
    };
    let agent = || AgentId::from("agent-a");
    let concept = |id: NodeId, content: &str| Concept {
        id,
        session_id: sid(),
        content: content.into(),
        canonical_key: content.into(),
        concept_type: ConceptType::Logic,
        origin_interaction: cid(900),
        origin_agent: agent(),
        created_at: at,
        access_count: 1,
        last_accessed: Some(at),
        gc_survived: 0,
        human_confirmed: 0,
        canonization_status: CanonizationStatus::None,
        blast_radius: None,
        last_demotion_time: Some(at),
        embedding: None,
        chunk_group_id: None,
        embedding_source: None,
    };
    let edge = |id: NodeId, target: NodeId| Edge {
        id,
        session_id: sid(),
        source: cid(900),
        target,
        edge_type: EdgeType::Derives,
        weight: 1.0,
        reinforcements: 0,
        created_at: at,
        last_reinforced: at,
        event_time: Some(at.into()),
    };
    GraphSnapshot {
        names: Vec::new(),
        retired_aliases: vec![RetiredAlias {
            session_id: sid(),
            concept: concept(cid(902), "older wording"),
            target: cid(901),
            edges: vec![edge(cid(911), cid(902))],
            retired_at: at,
        }],
        session_id: sid(),
        root_goal: None,
        created_at: Some(at),
        closed_at: Some(at),
        interactions: vec![Interaction {
            id: cid(900),
            session_id: sid(),
            agent_id: agent(),
            prompt_text: None,
            previous_id: None,
            created_at: at,
            event_time: Some(at.into()),
        }],
        concepts: vec![concept(cid(901), "pinned ruling")],
        edges: vec![edge(cid(910), cid(901))],
        synonyms: Vec::new(),
        reservations: vec![Reservation {
            session_id: sid(),
            node_id: cid(901),
            agent_id: agent(),
            expires_at: at,
        }],
        canonization_events: vec![CanonizationEvent {
            id: cid(920),
            session_id: sid(),
            node_id: cid(901),
            from_status: CanonizationStatus::Canonical,
            to_status: CanonizationStatus::None,
            blast_radius: Some(0),
            last_demotion_time: Some(at),
            occurred_at: at,
            reason: None,
        }],
        embedding: None,
        write_intents: vec![WriteIntent {
            session_id: sid(),
            receipt: "receipt-1".into(),
            agent: agent(),
            interaction: cid(900),
            lane_seq: 1,
            issued_ms: 1,
            payload: WriteIntentPayload::Derive {
                concepts: Vec::new(),
                pairs: Vec::new(),
                receipt_destination: None,
            },
            created_at: at,
            outcome: Some(WriteIntentOutcome {
                tag: "applied".into(),
                summary: "applied".into(),
                consumed_at: at,
            }),
        }],
        mutation_epoch: 1,
        gc_mark: GcMark {
            last_gc_epoch: 1,
            last_gc_at: Some(at),
            last_gc_at_reset: false,
        },
    }
}
