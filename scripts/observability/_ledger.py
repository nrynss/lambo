#!/usr/bin/env python3
"""Shared reader for the `lambo serve --ledger` JSONL call ledger (I1/I2).

One module so the five report generators agree on what a "call", a "write", a
"work session" and a "successful call" are. A metric computed two ways is a
metric nobody can quote.

Schema (from `src/ledger.rs`; every line carries `v`, currently 1).

**Five kinds since J4**, not two: `startup` and `lease` record the multi-client
lease story (which serve tried to acquire, who refused whom, which proxy was
forwarding where and when it stopped), and `completion` records the durable
lifecycle of one background write. This reader keeps `call` and `stats`
separate because every metric is computed over them, collects `completion`
because metric 2 and metric 3 **join** to it, and leaves `startup`/`lease` in
`unknown` — they answer operational questions, not the six DOGFOOD metrics, and
`header()` counts them so a reader is never silently ignoring half a file.

    common      v, ts (RFC3339, server-stamped), kind
                ("call" | "stats" | "startup" | "lease" | "completion"),
                session (the session the line is about: on every kind since
                #32 PR 1; `startup` and `lease` always carried their own.
                Older files lack it on call / completion / stats lines)
    call        tool, agent_id, outcome ("ok"|"error"|"panic"),
                error_kind (only when outcome != "ok"), duration_us
    + recall    query, top_k, hit_count, hits[], canonical_marker,
                blast_radius_warning, conflict_line, hot_warning,
                reservation_warning, response_annotations[], warning_count,
                cold_start (#79; absent on lines written before it),
                contradiction_warning (#19(c); absent on older lines),
                top_legs{}, confidence{} (when computed), layer_top_legs[]
                (merged recalls), concept_count, layer_concept_counts{}
      top_legs{}  (#256) bm25 and vector_cosine are the best phase-1 scores
                for the addressed session, or null when a leg did not run;
                exact_name_match is a bool. Present on successful lines since
                #256 and failed lines since #257; a refusal without a graph
                result has both scores null.
      confidence{}  (#256) provisional value, basis and provisional flag when
                computed. Values with different bases are not comparable.
      layer_top_legs[]  (#256) best scores per answering layer on merged recalls;
                unavailable layers have no entry, traversal scores are null.
      concept_count  (#257) live concepts in the addressed graph used for the
                answer: 0 means empty, null means no graph result (e.g. refusal).
      layer_concept_counts{}  (#257) layer session -> live concept count for
                each layer considered for a merge; null means unavailable and
                0 means empty. {} for single-session or scoped recalls and
                refused calls. Both count fields are additive (v stays 1);
                older v1 lines may omit them.
      hits[i]   node_id, content (truncated), score, legs{}, is_canonical,
                blast_radius, included_in_context, annotations[]
      legs{}    any of bm25 / recent / vector_cosine -> float. A key is present
                only when that phase-1 leg produced the hit. An EMPTY legs
                object means the hit was not a phase-1 candidate at all: it
                arrived through phase-2 traversal expansion.
    + derive    concepts_requested, admitted, receipt
                (J3: created / matched / semantic_merged / reinforced left the
                line — the ack precedes the write and cannot know them. J4 put
                created_count / matched_count back on a `completion` line
                carrying the same `receipt`, which is the join `completions()`
                below performs and `dedup_rate.py` / `duplicates.py` use. #12
                added semantic_merged / reinforced to that completion too.)
    + record_action  admitted, receipt
                (J3/J4: created is on the completion, same reason, same join.)
    + reserve   op ("reserve"|"release"), granted, ttl_seconds (grants only)
    + inspect   depth, fuzzy; errored calls add failure
                (("missing"|"ambiguous"|"oversized"), issue 9) and focus
                (the caller's focus string, truncated to 200 chars)
    + saints    canonical_count
    stats       uptime_secs, version, git_sha, stats{...the lambo_stats payload,
                including ledger_written_lines / ledger_dropped_lines /
                ledger_queued_lines and optional missing_vectors{
                count, oldest_age_secs, warning} for a persistent text vector gap}
    completion  agent_id, receipt, state ("applied" | "applied_after_restart" |
                "failed" | "deferred" | "close_unflushed", the last since #117:
                the close's final flush did not complete, so the write may not
                have been saved); the two applied states also carry
                created_count and matched_count, and since #12 (0.4.0)
                semantic_merged / reinforced (derive), edges (record_action)
                and embedded (hybrid), each ABSENT rather than zero when the
                write kind has none or the serve predates #12
    startup     session, agent_id, transport, state ("acquiring") — written
                BEFORE the lease acquire, so a serve that loses still leaves one
    lease       event ("refused" | "refused_takeover" | "proxying" |
                "proxying_stopped"), side ("loser" | "holder"), session,
                agent_id, and the other party: `counterparty` (a lease token) on
                the refusal events, `dialled` (a socket path) on the proxying
                ones

Forward compatibility: consumers here ignore unknown keys and unknown `kind`s,
so adding a field to a line does not need a `v` bump. A field that changes
meaning or disappears does — and this reader ACTS on `v` (see `KNOWN_VERSIONS`)
rather than merely recording it, because the failure mode of not acting is a
confidently wrong number.

Two quiet dependencies on the SHAPE of `ts`, written down here because both are
invisible at their use site and both break silently:

  1. **String sort is timestamp sort** (`Ledger.sorted_calls`,
     `restart_times_by_session` / `restart_times`, `queued_lines` — and only
     those three; `binaries` groups by `(version, git_sha)` and sorts by
     heartbeat count, so it never reads `ts`).
     True only while every stamp is the same fixed-offset RFC3339 form Lambo's
     `Timestamp::to_offset_text` emits — same field widths, same `+00:00` suffix. A producer
     that switched to `Z`, to local offsets, or to a variable number of
     fractional digits would reorder lines lexically without erroring.
     `queued_lines` is the strongest of the three, and the reason to keep this
     list current: its sibling `dropped_lines` takes a `max()` over VALUES and
     so never cared which stamp sorts last, whereas `queued_lines` is the kit's
     first COMPLETENESS verdict decided by lexical stamp order — a wrong
     "newest" heartbeat has `header()` call a ledger with a known backlog
     complete, silently and without erroring. `load()` accepts several paths,
     so a mixed-offset multi-file read is the realistic trigger.
  2. **Prefix slicing is bucketing** (`BUCKETS` in `dedup_rate.py`: `ts[:13]` is
     the hour, `ts[:10]` the day). True only for the same fixed-width form, and
     only while the stamp is UTC — a local-offset stamp would bucket by local
     wall clock while sorting by neither.

`parse_ts` normalises the one part of the shape that legitimately varies (the
number of fractional-second digits); nothing normalises the offset, so both
dependencies above remain conditions on the producer, not guarantees.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import sys
from dataclasses import dataclass, field
from typing import Any, Iterable, Iterator

#: Line schema versions this kit knows how to read (`LINE_VERSION` in
#: `src/ledger.rs`).
#:
#: `v` is the ledger's ONLY schema promise, and a reader that records it without
#: acting on it converts a schema change into a wrong number rather than a
#: message: a hypothetical `v:2` that renamed `matched` would make every dedup
#: rate read `0.000` — the exact opposite of the truth — with no warning anywhere.
#:
#: The choice here is **warn, do not refuse** (stated in the README's choices
#: list). A mixed file is the realistic case — one ledger spanning an upgrade, the
#: thing `git_sha` exists to make visible — and refusing it would throw away the
#: v1 lines that are still perfectly readable. So unknown-version lines are read
#: as best they can be AND announced in the header, in the same register as
#: dropped lines: capitals, first, unmissable.
KNOWN_VERSIONS = frozenset({1})

#: Tools that mutate the graph. "Did a recall precede the writes?" is a question
#: about exactly these two.
WRITE_TOOLS = ("lambo_derive", "lambo_record_action")

#: The read that recall-first compliance is about.
RECALL_TOOL = "lambo_recall"

#: `RECENT_SCORE` in `src/recall/candidates.rs` — the flat score every
#: recent-interaction candidate gets. Lowered from 0.5 to 0.35 by G2 because
#: G1 measured BGE-M3's true-match band starting at 0.4599. Overridable on the
#: scripts that use it, since a future per-embedder calibration may move it.
RECENT_FLOOR = 0.35

#: `SEMANTIC_MATCH_THRESHOLD_DEFAULT` in `src/graph/hybrid.rs` — the cosine at
#: or above which a hybrid derive MERGES an incoming concept into an existing
#: one instead of creating a duplicate. G1 kept it at 0.85.
MERGE_THRESHOLD = 0.85

#: Gap after which an agent is treated as having started a new work session.
#: The ledger has no session-boundary marker — `serve` owns one lambo session
#: for its whole life, while an *agent's* working stretches come and go — so an
#: idle gap is the honest proxy. A process restart is the other boundary, and
#: that one IS observable per session (see `Ledger.restart_times_by_session` and
#: `Ledger.restart_times`).
DEFAULT_SESSION_GAP_MINUTES = 30


class LedgerError(Exception):
    """A ledger that cannot be read as a ledger."""


#: Fractional-second digits `datetime.fromisoformat` accepts before Python 3.11.
_FRACTION_DIGITS = 6


def session_key(record: dict[str, Any]) -> str | None:
    """Top-level `session` of a ledger line, or `None` when absent/invalid.

    Since #32 (0.3.x), `Ledger::for_session` stamps `session` on every `call`,
    `completion`, and `stats` line so multiple sessions can share one ledger
    file. Pre-#32 lines lacking `session` share the single legacy `None` bucket.
    """
    session = record.get("session")
    return session if isinstance(session, str) and session else None


def parse_ts(raw: str) -> dt.datetime:
    """RFC3339 -> aware datetime. `serve` always stamps UTC with an offset.

    The producer is Lambo's `Timestamp::to_offset_text` (`src/time.rs`):
    it emits 0, 3, 6 or **9** fractional digits depending on the clock's
    resolution. `datetime.fromisoformat` accepts only 3 or 6 before Python 3.11,
    and nanosecond stamps are exactly what a Linux box produces — which is half
    the dogfood rig. Truncating to microseconds here (not rounding: a ledger
    timestamp is an ordering key, and truncation cannot reorder two stamps that
    string-sort in a given order) removes the Python floor this kit would
    otherwise have to declare, and keeps 3.10 boxes readable.

    Truncation is the only normalisation performed. The offset is left exactly as
    the producer wrote it — see this module's docstring for why the two callers
    that treat `ts` as a sortable, sliceable string depend on that.
    """
    head, sep, rest = raw.partition(".")
    if not sep:
        return dt.datetime.fromisoformat(raw)
    # `rest` is digits followed by the offset (`+00:00`, `-05:00` or `Z`).
    digits = ""
    for ch in rest:
        if not ch.isdigit():
            break
        digits += ch
    offset = rest[len(digits):]
    return dt.datetime.fromisoformat(f"{head}.{digits[:_FRACTION_DIGITS]}{offset}")


@dataclass
class Ledger:
    """Every line of one (or several concatenated) ledger file(s)."""

    calls: list[dict[str, Any]] = field(default_factory=list)
    heartbeats: list[dict[str, Any]] = field(default_factory=list)
    #: `completion` lines (J4). The durable lifecycle of one background write,
    #: carrying the `receipt` that joins it back to the `call` line that acked
    #: it — which is how metric 2 and metric 3 recover the created/matched facts
    #: J3's async ack took off the call line.
    completions: list[dict[str, Any]] = field(default_factory=list)
    #: Lines whose `kind` this reader does not know. Reported, never silently
    #: skipped — a consumer that ignores half a file without saying so is how a
    #: measurement quietly becomes wrong. `startup` and `lease` land here
    #: deliberately: they are real, documented kinds that answer operational
    #: questions rather than metric ones, and counting them beats pretending a
    #: reader that ignores them has read the whole file.
    unknown: list[dict[str, Any]] = field(default_factory=list)
    #: Lines that did not parse as JSON at all, as (line number, text).
    unparseable: list[tuple[int, str]] = field(default_factory=list)
    #: Line `v` values seen, so a report can say which schema it read.
    versions: set[int] = field(default_factory=set)
    #: Lines whose `v` is outside `KNOWN_VERSIONS`, or absent/non-integer, as
    #: (line number, the `v` value seen). Read anyway; announced loudly. See
    #: `KNOWN_VERSIONS` for why this warns rather than refusing.
    unknown_version: list[tuple[int, Any]] = field(default_factory=list)
    paths: list[str] = field(default_factory=list)

    @property
    def all_lines(self) -> list[dict[str, Any]]:
        return self.calls + self.heartbeats + self.completions + self.unknown

    def completions_by_receipt(self) -> dict[str, dict[str, Any]]:
        """The **terminal** `completion` line per receipt id (J4).

        One receipt can produce two completion lines, and this is not an
        anomaly: a write the close could not drain settles `deferred`, and the
        next serve of the same session applies it and settles
        `applied_after_restart`. With a shared `--ledger` path across restarts —
        the documented rig setup — both land in one file.

        Last-by-timestamp is therefore the terminal state, and it is terminal by
        construction rather than by preference: `deferred` is written by the
        close and `applied_after_restart` by the process after it, so the
        settled answer is always the later stamp. (String sort is timestamp
        sort — see this module's docstring for the shape dependency that rests
        on.)
        """
        out: dict[str, dict[str, Any]] = {}
        for line in sorted(self.completions, key=lambda r: r.get("ts", "")):
            receipt = line.get("receipt")
            if isinstance(receipt, str):
                out[receipt] = line
        return out

    def sorted_calls(self) -> list[dict[str, Any]]:
        """Calls in server-timestamp order.

        Concurrent tool calls append in completion order, and the writer batches,
        so file order is *nearly* but not exactly timestamp order. Every
        sequence question (recall-first above all) must sort first.
        """
        return sorted(self.calls, key=lambda r: r["ts"])

    def agents(self) -> list[str]:
        return sorted({c.get("agent_id", "?") for c in self.calls})

    def restart_times_by_session(self) -> dict[str | None, list[dt.datetime]]:
        """Per-session serve restarts, from each session's heartbeat uptime.

        In a shared multi-session ledger, each session's `serve` daemon emits
        its own monotonic `uptime_secs`, so heartbeats from concurrent sessions
        interleave in the file. Tracking `uptime_secs` monotonicity
        (`uptime <= previous`) per `session` — with pre-#32 heartbeats lacking
        `session` grouped in the `None` bucket — avoids false restarts on
        cross-session alternation while catching every true per-session reset.

        Returns a mapping from session key (`str` or `None`) to sorted restart
        timestamps, including only sessions that observed at least one restart.
        Non-integer and boolean `uptime_secs` values are ignored.
        """
        out: dict[str | None, list[dt.datetime]] = {}
        previous: dict[str | None, int] = {}
        for hb in sorted(self.heartbeats, key=lambda r: r["ts"]):
            uptime = hb.get("uptime_secs")
            if not (isinstance(uptime, int) and not isinstance(uptime, bool)):
                continue
            session = session_key(hb)
            prev = previous.get(session)
            if prev is not None and uptime <= prev:
                out.setdefault(session, []).append(parse_ts(hb["ts"]))
            previous[session] = uptime
        return {
            session: sorted(out[session])
            for session in sorted(out, key=lambda s: (s is None, s or ""))
        }

    def restart_times(self) -> list[dt.datetime]:
        """When any serve process restarted, flattened across all sessions.

        Returns the chronologically sorted union of the per-session restarts
        from `restart_times_by_session()`. A heartbeat whose `uptime_secs` is
        not greater than its own session's predecessor can only mean a new
        process. That is the one work-session boundary the ledger states rather
        than infers — and, with `git_sha`, the one that says *which binary* the
        next stretch came from.
        """
        return sorted(
            ts
            for times in self.restart_times_by_session().values()
            for ts in times
        )

    def binaries(self) -> list[tuple[str, str, int]]:
        """`(version, git_sha, heartbeat_count)`, most heartbeats first.

        More than one row means the ledger spans an upgrade — which is the point
        of stamping the sha (I2).
        """
        seen: dict[tuple[str, str], int] = {}
        for hb in self.heartbeats:
            key = (hb.get("version", "?"), hb.get("git_sha", "?"))
            seen[key] = seen.get(key, 0) + 1
        return sorted(
            ((v, s, n) for (v, s), n in seen.items()), key=lambda t: -t[2]
        )

    def queued_lines(self) -> int | None:
        """`ledger_queued_lines` from the LAST heartbeat, not the maximum.

        A gauge, not a counter — the writer's queue depth at that instant — so
        only the newest reading says anything about the state the file was left
        in. Non-zero means lines were accepted and are not on disk yet, which
        makes the tail of the file trail the traffic that produced it even when
        nothing was dropped. `None` means no heartbeat carried the key (no
        heartbeats, or a producer older than I-R2-3).

        A fully **parked** writer cannot be seen here at all: heartbeats travel
        the same channel as call lines, so a parked writer emits none of them
        (I-R3-2). That case is only visible in a live `lambo_stats` call.
        """
        for hb in sorted(self.heartbeats, key=lambda r: r["ts"], reverse=True):
            value = hb.get("stats", {}).get("ledger_queued_lines")
            if isinstance(value, int):
                return value
        return None

    def dropped_lines(self) -> int | None:
        """Highest `ledger_dropped_lines` any heartbeat reported.

        **Read this before trusting any count below it.** A non-zero value means
        the ledger is an undercount: the serve dropped lines rather than delay a
        tool call, exactly as designed. `None` means no heartbeat said (no
        heartbeats, or `--ledger-heartbeat` was off).
        """
        values = [
            hb.get("stats", {}).get("ledger_dropped_lines")
            for hb in self.heartbeats
        ]
        values = [v for v in values if isinstance(v, int)]
        return max(values) if values else None


def load(paths: Iterable[str]) -> Ledger:
    """Read one or more ledger files into a [`Ledger`]."""
    out = Ledger()
    for path in paths:
        out.paths.append(path)
        with open(path, encoding="utf-8") as fh:
            for lineno, raw in enumerate(fh, start=1):
                raw = raw.strip()
                if not raw:
                    continue
                try:
                    record = json.loads(raw)
                except json.JSONDecodeError:
                    # A torn line is the one legitimate case (the process was
                    # killed mid-write, or an append failed half way): the last
                    # one, or one that a later serve wrote on after. Recorded,
                    # not hidden.
                    out.unparseable.append((lineno, raw[:120]))
                    continue
                if not isinstance(record, dict):
                    out.unparseable.append((lineno, raw[:120]))
                    continue
                version = record.get("v")
                if isinstance(version, int):
                    out.versions.add(version)
                if version not in KNOWN_VERSIONS:
                    # Read it anyway (a mixed file's v1 lines are still good),
                    # but never silently: `header` says so in capitals.
                    out.unknown_version.append((lineno, version))
                kind = record.get("kind")
                if kind == "call":
                    out.calls.append(record)
                elif kind == "stats":
                    out.heartbeats.append(record)
                elif kind == "completion":
                    out.completions.append(record)
                else:
                    out.unknown.append(record)
    if not out.all_lines and not out.unparseable:
        raise LedgerError(f"no ledger lines in {list(paths)}")
    return out


def succeeded(call: dict[str, Any]) -> bool:
    """One definition of "the call worked", used by every script here."""
    return call.get("outcome") == "ok"


#: `completion` states that mean the write **landed**. `deferred` has not landed
#: yet (it is owed to a later serve) and `failed` never will, so neither
#: contributes facts to metric 2 or metric 3.
APPLIED_STATES = ("applied", "applied_after_restart")

#: The name each metric-2 fact carries on a `completion` line. The completion
#: reports true post-write counts, so `created` is `created_count` there; the
#: other two keep their names (`AppliedSummary::ledger_facts`, #12).
#:
#: **`semantic_merged` and `reinforced` are optional on the completion.** Lines
#: written before #12 (every pre-0.4.0 serve) carry the created/matched pair and
#: no more, and since #12 a `record_action` completion carries neither (they are
#: derive facts). A key that is absent is therefore "not available for this
#: write", never zero: `joined_facts` only copies a key that is present, and the
#: reports count the calls that lacked it instead of folding a zero in.
COMPLETION_FACTS = {
    "created": "created_count",
    "matched": "matched_count",
    "semantic_merged": "semantic_merged",
    "reinforced": "reinforced",
}


def joined_facts(
    call: dict[str, Any],
    completions: dict[str, dict[str, Any]],
) -> tuple[dict[str, int], str]:
    """The write facts for one `call` line, and where they came from.

    Three provenances, and telling them apart is the point:

    * ``"line"`` — a CLI-driven (synchronous) write, whose facts were known at
      call time and ride the call line, exactly as they did before J3.
    * ``"completion"`` — an MCP-driven (async-acked) write, whose facts moved to
      the write receipt at J3 and came back on a J4 `completion` line. The join
      key is `receipt`.
    * ``"none"`` — neither. **Not a zero**: it is a write whose outcome this
      file does not contain (the completion is in another file, or the write is
      still owed a replay, or a field was renamed). A reader that folded this
      into `created=0, matched=0` would turn a schema change into a confidently
      wrong number, which is the failure mode the whole kit is built against.

    A `completion` whose state is not applied contributes nothing and reports
    ``"none"``: a failed write created no concepts, and a deferred one has not
    created them *yet*.
    """
    facts = {
        name: call[name]
        for name in ("created", "matched", "semantic_merged", "reinforced")
        if isinstance(call.get(name), int)
    }
    if facts:
        return facts, "line"
    receipt = call.get("receipt")
    if not isinstance(receipt, str):
        return {}, "none"
    completion = completions.get(receipt)
    if not completion or completion.get("state") not in APPLIED_STATES:
        return {}, "none"
    joined = {
        name: completion[key]
        for name, key in COMPLETION_FACTS.items()
        if isinstance(completion.get(key), int)
    }
    return (joined, "completion") if joined else ({}, "none")


def work_sessions(
    calls: list[dict[str, Any]],
    gap_minutes: float = DEFAULT_SESSION_GAP_MINUTES,
    boundaries: Iterable[dt.datetime] = (),
) -> Iterator[list[dict[str, Any]]]:
    """Split one agent's timestamp-ordered calls into work sessions.

    A new session starts when the gap since the previous call exceeds
    `gap_minutes`, **or** when a serve restart happened in between. The gap is a
    proxy and is named as one; the restart is a fact.
    """
    cuts = sorted(boundaries)
    current: list[dict[str, Any]] = []
    previous: dt.datetime | None = None
    for call in calls:
        now = parse_ts(call["ts"])
        if previous is not None:
            idle = (now - previous).total_seconds() / 60.0
            restarted = any(previous < cut <= now for cut in cuts)
            if idle > gap_minutes or restarted:
                yield current
                current = []
        current.append(call)
        previous = now
    if current:
        yield current


def base_parser(description: str) -> argparse.ArgumentParser:
    """The argument surface every script in this kit shares."""
    parser = argparse.ArgumentParser(
        description=description,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "ledger",
        nargs="+",
        help="one or more `serve --ledger` JSONL files (concatenated in order)",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="emit the report as JSON instead of text (for piping into duckdb/jq)",
    )
    return parser


def header(title: str, ledger: Ledger) -> list[str]:
    """The provenance block every report opens with.

    Line counts, schema version, the binaries the lines came from, and — first,
    because they decide whether the rest can be quoted — the dropped-line count
    and, when the last heartbeat reported one, the writer's outstanding queue
    depth. A backlog is not a drop, but it is the other way this file can be an
    undercount, so "the ledger is complete" is never printed over one.
    """
    out = [
        f"== {title} ==",
        f"   ledger:   {', '.join(ledger.paths)}",
        f"   lines:    {len(ledger.calls)} call, {len(ledger.heartbeats)} heartbeat"
        + (f", {len(ledger.completions)} completion" if ledger.completions else "")
        + (f", {len(ledger.unknown)} of unknown kind" if ledger.unknown else "")
        + (f", {len(ledger.unparseable)} UNPARSEABLE" if ledger.unparseable else ""),
        f"   schema v: {sorted(ledger.versions) or 'unstated'}",
    ]
    if ledger.unknown_version:
        seen = sorted({str(v) for _, v in ledger.unknown_version})
        out.append(
            f"   schema:   {len(ledger.unknown_version)} LINE(S) AT AN UNKNOWN SCHEMA "
            f"VERSION (saw {', '.join(seen)}; this kit knows "
            f"{sorted(KNOWN_VERSIONS)}). They were read as v"
            f"{max(KNOWN_VERSIONS)} anyway, so any field whose MEANING changed is "
            "being reported wrong. Update this kit before quoting these numbers."
        )
        out.append(
            "             first at: "
            + ", ".join(f"L{n}" for n, _ in ledger.unknown_version[:5])
        )
    binaries = ledger.binaries()
    if binaries:
        out.append("   binaries: " + "; ".join(
            f"{v} @ {s} ({n} beats)" for v, s, n in binaries
        ))
        if len(binaries) > 1:
            out.append(
                "             ^ more than one binary: this ledger spans an upgrade, "
                "so read trends across the boundary with care"
            )
    dropped = ledger.dropped_lines()
    queued = ledger.queued_lines()
    if dropped is None:
        out.append(
            "   dropped:  UNKNOWN — no heartbeat lines, so the ledger cannot say "
            "whether it dropped any. Run with --ledger-heartbeat to close this."
        )
    elif dropped:
        out.append(
            f"   dropped:  {dropped} LINES DROPPED — every count below is a "
            "LOWER BOUND. The serve dropped rather than delay a tool call."
        )
    elif queued:
        out.append("   dropped:  0 — but the ledger is not complete; see `queued`")
    else:
        out.append("   dropped:  0 — the ledger is complete")
    if queued:
        out.append(
            f"   queued:   {queued} LINE(S) STILL QUEUED at the last heartbeat — "
            "accepted by the writer and not yet on disk, so this file's tail "
            "trails the traffic and every count below is a LOWER BOUND until the "
            "writer catches up."
        )
    if ledger.unparseable:
        out.append(
            "   note:     unparseable lines were skipped: "
            + ", ".join(f"L{n}" for n, _ in ledger.unparseable[:5])
        )
    return out


def emit(
    title: str,
    ledger: Ledger,
    text: list[str],
    data: dict[str, Any],
    as_json: bool,
) -> None:
    """Print the report, in whichever form was asked for.

    The provenance the text header leads with travels in the JSON too, under
    `ledger_schema` — a `--json` consumer piping into duckdb must not be the one
    reader that cannot see an unknown schema version or a dropped-line count.
    """
    if as_json:
        provenance = {
            "versions": sorted(ledger.versions),
            "known_versions": sorted(KNOWN_VERSIONS),
            "unknown_version_lines": [
                {"line": n, "v": v} for n, v in ledger.unknown_version
            ],
            "unparseable_lines": [n for n, _ in ledger.unparseable],
            "dropped_lines": ledger.dropped_lines(),
            "queued_lines": ledger.queued_lines(),
            "call_lines": len(ledger.calls),
            "heartbeat_lines": len(ledger.heartbeats),
            "completion_lines": len(ledger.completions),
            "unknown_kind_lines": len(ledger.unknown),
        }
        json.dump(
            {
                "report": title,
                "ledger": ledger.paths,
                "ledger_schema": provenance,
                **data,
            },
            sys.stdout,
            indent=2,
        )
        sys.stdout.write("\n")
    else:
        print("\n".join(header(title, ledger) + [""] + text))
