-- Lambo v0.1 schema (spec §4). Idempotent for re-runs of scripts/provision.sh.
-- CockroachDB-specific: VECTOR(1024), CREATE VECTOR INDEX.

CREATE TABLE IF NOT EXISTS sessions (
    session_id      STRING PRIMARY KEY,
    root_goal       JSONB,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at       TIMESTAMPTZ,
    embedding_kind  STRING,
    embedding_model STRING,
    embedding_dim   INT,
    mutation_epoch  INT NOT NULL DEFAULT 0,
    last_gc_epoch   INT NOT NULL DEFAULT 0,
    last_gc_at      TIMESTAMPTZ
);

-- P3 review round 1 (schema persistence): sessions now carries the embedding
-- contract (kind/model/dim) as nullable snapshot metadata (S5-class — no mutation
-- kind writes it; load_session materializes GraphSnapshot.embedding when present).
-- Existing clusters predate these columns, so the ALTER (idempotent — Cockroach
-- supports IF NOT EXISTS on ADD COLUMN) covers them; fresh installs get the columns
-- from the CREATE TABLE above and the ALTER is a no-op.
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS embedding_kind STRING;
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS embedding_model STRING;
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS embedding_dim INT;

-- Issue #17: the durable mutation counter. flush upserts it monotonically
-- (GREATEST) in the batch's own transaction; load_session returns it so the
-- graph resumes the epoch across a writer restart instead of resetting it.
-- Existing clusters predate the column; the ALTER backfills 0 and the
-- accounting accumulates forward.
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS mutation_epoch INT NOT NULL DEFAULT 0;

-- Issue #29: GC's sweep accounting, persisted beside mutation_epoch the same
-- way (flush upserts both monotonically in the batch's own transaction;
-- load_session returns them). last_gc_epoch is the epoch the next gc_interval
-- and idle floor are measured from, so a writer restart no longer sweeps
-- again and bumps every gc_survived; last_gc_at is the gc_max_interval clock.
-- Existing clusters backfill 0 / NULL: the daemon anchors the clock on first
-- attach rather than sweeping.
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS last_gc_epoch INT NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS last_gc_at TIMESTAMPTZ;

CREATE TABLE IF NOT EXISTS interactions (
    id              UUID PRIMARY KEY,
    session_id      STRING NOT NULL REFERENCES sessions(session_id),
    agent_id        STRING NOT NULL,
    prompt_text     STRING,
    previous_id     UUID REFERENCES interactions(id),
    created_at      TIMESTAMPTZ NOT NULL,
    event_time      TIMESTAMPTZ, -- D: nullable about-time; NULL = live fact
    INDEX (session_id, created_at)
);

CREATE TABLE IF NOT EXISTS concepts (
    id                  UUID PRIMARY KEY,
    session_id          STRING NOT NULL REFERENCES sessions(session_id),
    content             STRING NOT NULL,
    canonical_key       STRING NOT NULL,
    concept_type        STRING NOT NULL,
    origin_interaction  UUID NOT NULL REFERENCES interactions(id),
    origin_agent        STRING NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL,
    access_count        INT NOT NULL DEFAULT 0,
    last_accessed       TIMESTAMPTZ,
    gc_survived         INT NOT NULL DEFAULT 0,
    canonization_status STRING NOT NULL DEFAULT 'None',
    blast_radius        INT,
    last_demotion_time  TIMESTAMPTZ,
    embedding           VECTOR(1024),
    chunk_group_id      STRING,
    human_confirmed     INT NOT NULL DEFAULT 0,
    embedding_source    STRING,
    INDEX (session_id, canonization_status)
);

-- P3 review round 1 (schema persistence): concepts now persists chunk_group_id
-- (T2.5 — Observations demoted from one context-overflow chunk share this id for
-- sibling co-retrieval, spec §7/§8, read by T5.2). Without the column a flush→load
-- cycle silently dropped it. Existing clusters predate the column, so the ALTER
-- (idempotent — IF NOT EXISTS on ADD COLUMN) covers them; fresh installs get it
-- from the CREATE TABLE above and the ALTER is a no-op.
ALTER TABLE concepts ADD COLUMN IF NOT EXISTS chunk_group_id STRING;

-- C2 (SoloPolicy): concepts persists `human_confirmed` — the count of explicit
-- human confirmations, the one spec §3.2 solo-score input no existing structure
-- carries (sessions, valid actions and reverts derive from interactions,
-- structural edges and the canonization event log). Bumped only through the
-- confirm verb; agents cannot write it. Existing clusters predate the column,
-- so the idempotent ALTER covers them; fresh installs get it from the CREATE
-- TABLE above and the ALTER is a no-op.
ALTER TABLE concepts ADD COLUMN IF NOT EXISTS human_confirmed INT NOT NULL DEFAULT 0;

-- #22: the provenance of a supplied vector (compact JSON, NULL = embedded from
-- the content of the concept itself). Nullable with no default, so rows on an
-- existing cluster read NULL, which is true of every concept written before
-- #22. Fresh installs get it from the CREATE TABLE above and this is a no-op.
ALTER TABLE concepts ADD COLUMN IF NOT EXISTS embedding_source STRING;

-- Canonical-key uniqueness is **partial**, and since #375 it constrains
-- labels only: two Entity or Resource concepts never share a key. Logic and
-- Constraint concepts may, when their word order differs (two statements with
-- the same words in another order are two concepts); that finer rule needs the
-- content, so it is enforced in RAM (`Graph::insert_concept`,
-- `Graph::assert_invariants`).
CREATE UNIQUE INDEX IF NOT EXISTS concepts_key_label_idx
    ON concepts (session_id, canonical_key)
    WHERE concept_type IN ('Entity','Resource');
-- The index this replaces covered every non-Observation (errata 2026-08-11,
-- P2 integration / muse-spark M1-M2), so it would refuse the second statement.
-- Dropped after its replacement exists, in the same batch; a no-op once it is
-- gone. CASCADE because CockroachDB treats a unique index as a constraint. A
-- build before #375 refuses to provision a store that holds two statements
-- under one key: rolling back is restoring a backup.
DROP INDEX IF EXISTS concepts@concepts_key_non_obs_idx CASCADE;
-- Demoted Observations (spec §7) skip the match step and may legitimately
-- share a canonical key (identical sentences from different chunks are distinct
-- context-overflow records), so they were always exempt.
-- Clusters provisioned before the errata still carry the auto-named table-level
-- UNIQUE from the original DDL (P3 review R2 proved it live: legal demotes were
-- rejected with `concepts_session_id_canonical_key_key`). Drop it — idempotent;
-- fresh installs (no legacy constraint) no-op. The partial index above is the
-- only uniqueness authority the store holds on (session_id, canonical_key).
ALTER TABLE concepts DROP CONSTRAINT IF EXISTS concepts_session_id_canonical_key_key;

-- Vector index (spec §12.1 — CockroachDB Distributed Vector Indexing).
-- May require feature.vector_index.enabled on some plans.
--
-- T7.4 (2026-08-13): this index MUST be PARTIAL on `embedding IS NOT NULL`.
-- The production query (`VECTOR_CANDIDATES_SQL`) carries that same predicate —
-- it is load-bearing, because 715+ rows hold a NULL embedding and the adapter
-- decodes `dist` as f64, so a NULL-`dist` row hard-errors the whole query the
-- moment k exceeds the non-null count. Against a NON-partial vector index the
-- optimizer cannot prove the predicate is implied by the index, so it plans a
-- FULL SCAN on concepts_pkey and the §12.1 "we used the vector index" claim is
-- false. Against this partial index the UNCHANGED query plans as
-- `vector search` on concepts@concepts_embedding_idx. Evidence:
-- evidence/20260813-130218-vector-index-predicate-finding.txt and
-- …-131108-vector-index-camera-proof-diagnosis.txt.
--
-- !! UPGRADING A PRE-T7.4 CLUSTER — provision.sh handles it; read why.
--
-- Clusters provisioned before T7.4 carry a NON-partial index under this same
-- canonical name, and the statement below will NOT fix them:
-- `CREATE VECTOR INDEX IF NOT EXISTS` matches on NAME ONLY. Measured live
-- 2026-08-13 against a legacy non-partial index: it reports `CREATE INDEX`,
-- succeeds in ~1s, and leaves the non-partial index exactly as it was. It does
-- not error — it silently reports success.
--
-- `./scripts/provision.sh` RECONCILES THIS AUTOMATICALLY (since d335130): it
-- classifies the index as absent | partial | legacy, drops a legacy one first,
-- and then FAILS LOUDLY if the result is not partial. No manual step is needed
-- — just run it (the drop is ~3s, the rebuild ~85-96s):
--
--     ./scripts/provision.sh
--
-- Only if you are applying this file WITHOUT provision.sh (e.g. by hand) must
-- you drop the legacy index yourself first:
--
--     DROP INDEX IF EXISTS concepts@concepts_embedding_idx;
--
-- WHY THE DROP IS NOT IN THIS FILE (this is deliberate, do not "fix" it by
-- adding one): this file is not only applied by provision.sh — it is embedded
-- verbatim as `INIT_SQL` (`include_str!`) and executed by
-- `CockroachStore::init_schema()` on store construction, over a pool whose every
-- connection carries a hard 20s `statement_timeout` (`STATEMENT_TIMEOUT`,
-- src/store/cockroach.rs). `CREATE VECTOR INDEX` takes ~85-96s on the demo
-- cluster. An unconditional `DROP INDEX` here would therefore make EVERY
-- `init_schema()` call destroy the vector index and then time out rebuilding it,
-- leaving the cluster with no vector index at all. Measured: it broke
-- `conformance_suite` and `cockroach_three_hop_progression_matches_memory` with
-- "query execution canceled due to statement timeout".
--
-- The invariant this file must satisfy: EVERY statement here is a no-op in
-- steady state and completes well inside 20s. provision.sh (psql, no statement
-- timeout) is the only thing allowed to do slow schema work. CockroachDB has no
-- DO blocks and provision.sh's splitter rejects dollar-quoting, so a conditional
-- "drop only if non-partial" cannot be expressed in this file at all; it belongs
-- in the applier (scripts/provision.sh does it).
--
-- A cluster that misses this upgrade fails LOUDLY and specifically, not silently:
-- `vector_explain_camera_proof` asserts `vector search`, the canonical index name,
-- and the absence of `FULL SCAN`.
CREATE VECTOR INDEX IF NOT EXISTS concepts_embedding_idx
    ON concepts (embedding)
    WHERE embedding IS NOT NULL;

CREATE TABLE IF NOT EXISTS edges (
    id              UUID PRIMARY KEY,
    session_id      STRING NOT NULL REFERENCES sessions(session_id),
    source          UUID NOT NULL,
    target          UUID NOT NULL,
    edge_type       STRING NOT NULL,
    weight          FLOAT NOT NULL,
    reinforcements  INT NOT NULL DEFAULT 0,
    created_at      TIMESTAMPTZ NOT NULL,
    event_time      TIMESTAMPTZ, -- D: inherited from the writing interaction
    last_reinforced TIMESTAMPTZ NOT NULL,
    UNIQUE (source, target, edge_type),
    INDEX (session_id, target, edge_type),
    INDEX (session_id, source, edge_type)
);

-- D (about-time): interactions/edges persist `event_time` — the nullable
-- about-time of the fact (NULL = live fact, fallback created_at; an edge
-- inherits it from the writing interaction). Existing clusters provisioned
-- before D predate the columns, so the idempotent ALTERs cover them; fresh
-- installs get them from the CREATE TABLEs above and the ALTERs are no-ops.
-- (Same CREATE + ALTER `ADD COLUMN IF NOT EXISTS` pattern as chunk_group_id /
-- human_confirmed above. D shipped the columns inline-only, which left pre-D
-- clusters failing the column preflight with no convergence path.)
ALTER TABLE interactions ADD COLUMN IF NOT EXISTS event_time TIMESTAMPTZ;
ALTER TABLE edges ADD COLUMN IF NOT EXISTS event_time TIMESTAMPTZ;

-- #146: durable citation names have immutable targets and outlive target deletion.
-- No concept FK: deleting a target must leave its name permanently reserved.
CREATE TABLE IF NOT EXISTS concept_names (
    session_id STRING NOT NULL REFERENCES sessions(session_id),
    name STRING NOT NULL,
    name_key STRING NOT NULL,
    node_id UUID NOT NULL,
    PRIMARY KEY (session_id, name_key)
);

-- Retired alias records preserve their original concept and incident edges.
-- The payload is versioned by the Rust RetiredAlias type, kept outside active nodes.
CREATE TABLE IF NOT EXISTS retired_aliases (
    session_id STRING NOT NULL REFERENCES sessions(session_id),
    alias_id UUID NOT NULL,
    payload STRING NOT NULL,
    PRIMARY KEY (session_id, alias_id)
);

CREATE TABLE IF NOT EXISTS synonyms (
    session_id      STRING NOT NULL REFERENCES sessions(session_id),
    source_key      STRING NOT NULL,
    canonical_key   STRING NOT NULL,
    PRIMARY KEY (session_id, source_key)
);

CREATE TABLE IF NOT EXISTS canonization_events (
    id              UUID PRIMARY KEY,
    session_id      STRING NOT NULL,
    node_id         UUID NOT NULL,
    from_status     STRING NOT NULL,
    to_status       STRING NOT NULL,
    blast_radius    INT,
    last_demotion_time TIMESTAMPTZ,
    occurred_at     TIMESTAMPTZ NOT NULL,
    reason          STRING,
    superseded_by   UUID,
    INDEX (session_id, occurred_at)
);
-- Wave 3 (COH-3): canonization_events carries the demotion timestamp. Existing
-- clusters predate the column, so the idempotent ALTER (same pattern as the
-- sessions embedding-contract columns above) covers them; fresh installs get it
-- from the CREATE TABLE and the ALTER is a no-op.
ALTER TABLE canonization_events ADD COLUMN IF NOT EXISTS last_demotion_time TIMESTAMPTZ;
-- #20: why a demotion happened ('budget' | 'superseded') and the superseding
-- concept. Nullable and additive: a historical row's NULL pair reads as a
-- budget demotion (no reason on a promotion). No foreign key, so collecting the
-- superseding concept never deletes audit rows.
ALTER TABLE canonization_events ADD COLUMN IF NOT EXISTS reason STRING;
ALTER TABLE canonization_events ADD COLUMN IF NOT EXISTS superseded_by UUID;

-- Soft locks (S5): an expired row persists until a later write overwrites it,
-- so external SQL readers MUST filter `WHERE expires_at > now()` — never read
-- the table without the expiry predicate.
CREATE TABLE IF NOT EXISTS reservations (
    session_id      STRING NOT NULL,
    node_id         UUID NOT NULL,
    agent_id        STRING NOT NULL,
    expires_at      TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (session_id, node_id)
);

-- Single-writer lease (spec §2.2, T8.6): one row per session enforcing one
-- writer across processes and hosts. holder = 'agent@host#pid', optionally
-- followed by ';boot=<id>;pidns=<inode>' (#126, the holder process's boot and
-- PID namespace; older rows lack it); acquired_at /
-- expires_at are stamped from the CLUSTER clock (now()) — never a client
-- argument (F18) — which is the authority two processes actually share. The
-- adapter's acquire is a single INSERT ... ON CONFLICT DO UPDATE guarded by an
-- expiry check, so concurrent acquirers serialize with no read-then-write race.
-- `endpoint` (J2) is where the holder can be reached — a unix socket path for a
-- `lambo serve` holder, NULL for every other writer (a CLI verb holds the lease
-- for one command and is not proxyable, so NULL means "no hub here", not
-- missing data). It is written by the same acquire that takes the lease. Note
-- it is a path on the HOLDER's machine: `holder` carries the host, and a reader
-- on a different host must not dial it — see `mcp::serve`'s proxy checks.
-- A live holder's row has expires_at > now(); an expired row lingers until the
-- next acquire steals it. A row is never deleted: a release expires it (holder
-- 'lambo:released') and keeps current_token, so fencing tokens only ever go up
-- for a session id. Operator override — force a takeover from a
-- wedged-but-still-heartbeating holder (no auto-preemption by design;
-- store::lease::OPERATOR_OVERRIDE):
--   UPDATE session_leases SET holder = 'lambo:released', expires_at = acquired_at,
--     endpoint = NULL WHERE session_id = '<session>' AND holder <> 'lambo:erased';
CREATE TABLE IF NOT EXISTS session_leases (
    session_id  STRING PRIMARY KEY,
    holder      STRING NOT NULL,
    acquired_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at  TIMESTAMPTZ NOT NULL,
    current_token INT NOT NULL DEFAULT 0,
    endpoint    STRING
);

-- J4 lease refusals: a
-- writer refused the single-writer lease records the refusal here so the
-- incumbent holder can learn it turned away a takeover ("from both sides").
-- refused_at is the STORE clock (F18 — never a caller instant).
-- JE2E-1: rows are retained and purged. `record_lease_refusal` deletes this
-- session's rows older than `store::lease::LEASE_REFUSAL_RETENTION` (1 h) in
-- the same call that appends one — the lazy-purge shape `write_intents` uses —
-- because nothing deleted them before and a client auto-respawning a losing
-- serve (the founding scenario) grew this table forever.
CREATE TABLE IF NOT EXISTS lease_refusals (
    session_id     STRING NOT NULL,
    refused_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    refused_by     STRING NOT NULL,
    current_holder STRING NOT NULL
);

-- JE2E-1. Both accesses are (session_id, refused_at): the holder's recorder
-- task polls `WHERE session_id = $1 AND refused_at >= $2` every 500 ms, and the
-- retention purge deletes on the same two columns. Additive: a separate
-- `IF NOT EXISTS` statement rather than an inline INDEX clause, so a cluster
-- already carrying the table converges here on its next `scripts/provision.sh`
-- run instead of needing a fresh one. A cluster that has not re-provisioned
-- keeps working — the preflight checks tables and columns, never indexes.
CREATE INDEX IF NOT EXISTS lease_refusals_session_time_idx
    ON lease_refusals (session_id, refused_at);

-- J3 durable write intents:
-- a validated, acked background write that has not yet been applied. Written
-- at ack time through the write-behind log, so the close-time final flush
-- carries it — at a clean close every acked write is either applied or here.
-- An unconsumed row (consumed_at IS NULL) is owed a replay by the next serve
-- of the session; a consumed row is retained for the receipt-retention window
-- (300 s) so a restarted session can answer applied_after_restart, then purged
-- by the adapter's consume step. payload is the serialized WriteIntentPayload
-- JSON; receipt is the ReceiptId display form and the idempotency key.
CREATE TABLE IF NOT EXISTS write_intents (
    session_id      STRING NOT NULL REFERENCES sessions(session_id),
    receipt         STRING NOT NULL,
    agent           STRING NOT NULL,
    interaction_id  UUID NOT NULL,
    lane_seq        INT NOT NULL,
    issued_ms       INT NOT NULL,
    payload         STRING NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL,
    consumed_at     TIMESTAMPTZ,
    outcome_tag     STRING,
    outcome_summary STRING,
    PRIMARY KEY (session_id, receipt)
);

-- Flush stats published by the writer's FlushTask (T85-3): one row per
-- session, upserted after each flush cycle so a reader in another process can
-- render real flush_lag_ms / log_depth instead of n/a. Writers WRITE, readers
-- READ. An absent row means "no writer has published yet" (the honest n/a).
CREATE TABLE IF NOT EXISTS session_stats (
    session_id   STRING PRIMARY KEY,
    flush_lag_ms INT NOT NULL,
    log_depth    INT NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Store-wide facts, not session data (#171), one row per key. The first is
-- `canonical_key_rule`: a clean #148 re-key records it so `lambo provision`
-- skips the full concept scan next time (`lambo provision --rekey` forces
-- it). Never erased with a session.
CREATE TABLE IF NOT EXISTS store_meta (
    key   STRING PRIMARY KEY,
    value STRING NOT NULL
);
