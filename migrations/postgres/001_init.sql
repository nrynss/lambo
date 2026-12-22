-- Lambo v0.1 schema (spec §4), PostgreSQL + pgvector translation.
--
-- THIS FILE IS NOT VALID SQL AS SHIPPED. The dense-vector width is a
-- placeholder (the unique token substituted by PostgresDialect::init_sql
-- before execute). Applying this file with psql without substitution
-- fails loudly (the placeholder is not a number).
-- That is the documented cost of keeping a reviewable schema file while
-- inverting Cockroach's parse-out data flow: Cockroach reads VECTOR(n)
-- out of a static file; Postgres writes vector(n) in.
--
-- Idempotent: every statement is IF NOT EXISTS (or DROP IF EXISTS), so
-- init_schema can re-run. Executed by PostgresStore::init_schema via
-- sqlx raw_sql, then two convergence ALTERs from
-- PostgresDialect::post_init_statements (endpoint TEXT, current_token
-- BIGINT). Those two stay out of this file so the shared init_schema
-- shape stays raw_sql + two query() calls, matching Cockroach.
--
-- Type mapping (Cockroach -> PostgreSQL):
--   STRING        -> TEXT
--   INT           -> BIGINT   (Cockroach INT is INT8 on the wire; the
--                              shared decoder reads i64. PostgreSQL INT
--                              is int4 and would break those reads.)
--   FLOAT         -> FLOAT    (float8 on both)
--   VECTOR(n)     -> vector(n)  (pgvector; n substituted at init)
--   UUID, TIMESTAMPTZ, JSONB stay.
-- Inline INDEX clauses are Cockroach-only; they become CREATE INDEX
-- IF NOT EXISTS below (same shape SQLite already uses).
--
-- hnsw from init (B2, recorded 2026-08-19): the index is created in this
-- same file, not by a later migration. ivfflat is rejected: it clusters
-- at build time and Lambo's tables start empty. Index parameters are
-- pgvector defaults (m=16, ef_construction=64; ef_search=40 is a GUC,
-- not an index option, and is left at the default: no knobs yet).
--
-- The hnsw ceiling on type vector is 2000 dimensions. That bound is
-- enforced in Rust (PostgresDialect::init_sql) so CREATE INDEX is never
-- the thing that discovers it. The halfvec hatch is named in that error
-- and is not implemented here.

CREATE EXTENSION IF NOT EXISTS vector;

CREATE TABLE IF NOT EXISTS sessions (
    session_id      TEXT PRIMARY KEY,
    root_goal       JSONB,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at       TIMESTAMPTZ,
    embedding_kind  TEXT,
    embedding_model TEXT,
    embedding_dim   BIGINT,
    mutation_epoch  BIGINT NOT NULL DEFAULT 0,
    last_gc_epoch   BIGINT NOT NULL DEFAULT 0,
    last_gc_at      TIMESTAMPTZ
);

ALTER TABLE sessions ADD COLUMN IF NOT EXISTS embedding_kind TEXT;
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS embedding_model TEXT;
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS embedding_dim BIGINT;

-- Issue #17: the durable mutation counter. flush upserts it monotonically
-- (GREATEST) in the batch's own transaction; load_session returns it so the
-- graph resumes the epoch across a writer restart instead of resetting it.
-- Existing clusters predate the column; the ALTER backfills 0 and the
-- accounting accumulates forward.
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS mutation_epoch BIGINT NOT NULL DEFAULT 0;

-- Issue #29: GC's sweep accounting, persisted beside mutation_epoch the same
-- way (flush upserts both monotonically in the batch's own transaction;
-- load_session returns them). last_gc_epoch is the epoch the next gc_interval
-- and idle floor are measured from, so a writer restart no longer sweeps
-- again and bumps every gc_survived; last_gc_at is the gc_max_interval clock.
-- Existing clusters backfill 0 / NULL: the daemon anchors the clock on first
-- attach rather than sweeping.
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS last_gc_epoch BIGINT NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS last_gc_at TIMESTAMPTZ;

CREATE TABLE IF NOT EXISTS interactions (
    id              UUID PRIMARY KEY,
    session_id      TEXT NOT NULL REFERENCES sessions(session_id),
    agent_id        TEXT NOT NULL,
    prompt_text     TEXT,
    previous_id     UUID REFERENCES interactions(id),
    created_at      TIMESTAMPTZ NOT NULL,
    event_time      TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS interactions_session_created_idx
    ON interactions (session_id, created_at);

CREATE TABLE IF NOT EXISTS concepts (
    id                  UUID PRIMARY KEY,
    session_id          TEXT NOT NULL REFERENCES sessions(session_id),
    content             TEXT NOT NULL,
    canonical_key       TEXT NOT NULL,
    concept_type        TEXT NOT NULL,
    origin_interaction  UUID NOT NULL REFERENCES interactions(id),
    origin_agent        TEXT NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL,
    access_count        BIGINT NOT NULL DEFAULT 0,
    last_accessed       TIMESTAMPTZ,
    gc_survived         BIGINT NOT NULL DEFAULT 0,
    canonization_status TEXT NOT NULL DEFAULT 'None',
    blast_radius        BIGINT,
    last_demotion_time  TIMESTAMPTZ,
    embedding           vector(__LAMBO_VECTOR_DIM__),
    chunk_group_id      TEXT,
    human_confirmed     BIGINT NOT NULL DEFAULT 0,
    embedding_source    TEXT
);

CREATE INDEX IF NOT EXISTS concepts_session_status_idx
    ON concepts (session_id, canonization_status);

ALTER TABLE concepts ADD COLUMN IF NOT EXISTS chunk_group_id TEXT;

ALTER TABLE concepts ADD COLUMN IF NOT EXISTS human_confirmed BIGINT NOT NULL DEFAULT 0;

-- #22: the provenance of a supplied vector (compact JSON, NULL = embedded from
-- the content of the concept itself). Nullable with no default, so existing
-- rows read NULL, which is true of every concept written before #22. Fresh
-- installs get it from the CREATE TABLE above and this is a no-op.
ALTER TABLE concepts ADD COLUMN IF NOT EXISTS embedding_source TEXT;

-- Spec §4 errata: canonical-key uniqueness is partial. Demoted Observations
-- may share a key. The DROP CONSTRAINT covers a table-level UNIQUE a
-- pre-errata cluster might still carry.
-- #323: store the full key in the row and index a fixed-width digest.
-- The database encoding is fixed and the conversion target is UTF-8. Pin the
-- search path so the conversion uses the built-in PostgreSQL catalog.
CREATE OR REPLACE FUNCTION lambo_canonical_key_digest(TEXT)
RETURNS BYTEA
LANGUAGE SQL IMMUTABLE STRICT PARALLEL SAFE
SET search_path = pg_catalog
AS 'SELECT pg_catalog.sha256(pg_catalog.convert_to($1, ''UTF8''))';

-- #375: the index constrains labels only. Two Entity or Resource concepts
-- never share a key; Logic and Constraint concepts may, when their word order
-- differs, and that finer rule needs the content, so it is enforced in RAM
-- (`Graph::insert_concept`, `Graph::assert_invariants`). Written with IN;
-- PostgreSQL stores and prints the predicate as `= ANY (ARRAY[...])`, which is
-- the text the guard below and canonical_index_preflight.sql compare.
CREATE UNIQUE INDEX IF NOT EXISTS concepts_key_digest_label_idx
    ON concepts (session_id, lambo_canonical_key_digest(canonical_key))
    WHERE concept_type IN ('Entity', 'Resource');
-- IF NOT EXISTS can skip an unrelated relation with this name. Refuse the
-- entire atomic DDL batch before removing the old protection in that case.
DO $$
DECLARE
    legacy_index regclass;
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_index i
        JOIN pg_class idx ON idx.oid = i.indexrelid
        JOIN pg_am am ON am.oid = idx.relam
        WHERE i.indexrelid = to_regclass('concepts_key_digest_label_idx')
          AND i.indrelid = 'concepts'::regclass
          AND i.indisunique AND i.indisvalid AND i.indisready AND i.indislive
          AND i.indnkeyatts = 2 AND i.indnatts = 2 AND am.amname = 'btree'
          AND pg_get_indexdef(i.indexrelid, 1, true) = 'session_id'
          AND pg_get_indexdef(i.indexrelid, 2, true) = 'lambo_canonical_key_digest(canonical_key)'
          AND pg_get_expr(i.indpred, i.indrelid) = '(concept_type = ANY (ARRAY[''Entity''::text, ''Resource''::text]))'
    ) THEN
        RAISE EXCEPTION 'invalid concepts_key_digest_label_idx; remove the conflicting relation and run lambo provision';
    END IF;
    -- The indexes this one replaces, each of which would refuse a second
    -- statement under one key: the raw-key index (before #323) and the digest
    -- index over every non-Observation (before #375). Dropped in this same
    -- batch, after the replacement is proven. Never let search_path resolve a
    -- legacy name to another table's index.
    FOR legacy_index IN
        SELECT i.indexrelid::regclass
        FROM pg_index i
        JOIN pg_class idx ON idx.oid = i.indexrelid
        WHERE i.indrelid = 'concepts'::regclass
          AND idx.relname IN ('concepts_key_non_obs_idx', 'concepts_key_digest_non_obs_idx')
    LOOP
        EXECUTE format('DROP INDEX %s', legacy_index);
    END LOOP;
END $$;
ALTER TABLE concepts DROP CONSTRAINT IF EXISTS concepts_session_id_canonical_key_key;

-- Partial: NULL embeddings must not enter the index. The recall query
-- filters embedding IS NOT NULL and decodes dist as f64; a NULL dist
-- hard-errors the whole query. vector_cosine_ops matches DISTANCE_OP
-- `<=>` (cosine distance). Do not use vector_l2_ops: that is Cockroach's
-- metric in pgvector clothes.
CREATE INDEX IF NOT EXISTS concepts_embedding_idx
    ON concepts
    USING hnsw (embedding vector_cosine_ops)
    WHERE embedding IS NOT NULL;

CREATE TABLE IF NOT EXISTS edges (
    id              UUID PRIMARY KEY,
    session_id      TEXT NOT NULL REFERENCES sessions(session_id),
    source          UUID NOT NULL,
    target          UUID NOT NULL,
    edge_type       TEXT NOT NULL,
    weight          FLOAT NOT NULL,
    reinforcements  BIGINT NOT NULL DEFAULT 0,
    created_at      TIMESTAMPTZ NOT NULL,
    event_time      TIMESTAMPTZ,
    last_reinforced TIMESTAMPTZ NOT NULL,
    UNIQUE (source, target, edge_type)
);

CREATE INDEX IF NOT EXISTS edges_session_target_type_idx
    ON edges (session_id, target, edge_type);
CREATE INDEX IF NOT EXISTS edges_session_source_type_idx
    ON edges (session_id, source, edge_type);

ALTER TABLE interactions ADD COLUMN IF NOT EXISTS event_time TIMESTAMPTZ;
ALTER TABLE edges ADD COLUMN IF NOT EXISTS event_time TIMESTAMPTZ;

-- #146: durable citation names have immutable targets and outlive target deletion.
-- No concept FK: deleting a target must leave its name permanently reserved.
CREATE TABLE IF NOT EXISTS concept_names (
    session_id TEXT NOT NULL REFERENCES sessions(session_id),
    name TEXT NOT NULL,
    name_key TEXT NOT NULL,
    node_id UUID NOT NULL,
    PRIMARY KEY (session_id, name_key)
);

-- Retired alias records preserve their original concept and incident edges.
-- The payload is versioned by the Rust RetiredAlias type, kept outside active nodes.
CREATE TABLE IF NOT EXISTS retired_aliases (
    session_id TEXT NOT NULL REFERENCES sessions(session_id),
    alias_id UUID NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (session_id, alias_id)
);

CREATE TABLE IF NOT EXISTS synonyms (
    session_id      TEXT NOT NULL REFERENCES sessions(session_id),
    source_key      TEXT NOT NULL,
    canonical_key   TEXT NOT NULL,
    PRIMARY KEY (session_id, source_key)
);

CREATE TABLE IF NOT EXISTS canonization_events (
    id              UUID PRIMARY KEY,
    session_id      TEXT NOT NULL,
    node_id         UUID NOT NULL,
    from_status     TEXT NOT NULL,
    to_status       TEXT NOT NULL,
    blast_radius    BIGINT,
    last_demotion_time TIMESTAMPTZ,
    occurred_at     TIMESTAMPTZ NOT NULL,
    reason          TEXT,
    superseded_by   UUID
);

CREATE INDEX IF NOT EXISTS canonization_events_session_time_idx
    ON canonization_events (session_id, occurred_at);

ALTER TABLE canonization_events ADD COLUMN IF NOT EXISTS last_demotion_time TIMESTAMPTZ;
-- #20: why a demotion happened ('budget' | 'superseded') and the superseding
-- concept. Nullable and additive: a historical row's NULL pair reads as a
-- budget demotion (no reason on a promotion). No foreign key, so collecting the
-- superseding concept never deletes audit rows.
ALTER TABLE canonization_events ADD COLUMN IF NOT EXISTS reason TEXT;
ALTER TABLE canonization_events ADD COLUMN IF NOT EXISTS superseded_by UUID;

CREATE TABLE IF NOT EXISTS reservations (
    session_id      TEXT NOT NULL,
    node_id         UUID NOT NULL,
    agent_id        TEXT NOT NULL,
    expires_at      TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (session_id, node_id)
);

-- holder = 'agent@host#pid', optionally followed by ';boot=<id>;pidns=<inode>'
-- (#126, the holder process's boot and PID namespace; older rows lack it).
CREATE TABLE IF NOT EXISTS session_leases (
    session_id  TEXT PRIMARY KEY,
    holder      TEXT NOT NULL,
    acquired_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at  TIMESTAMPTZ NOT NULL,
    current_token BIGINT NOT NULL DEFAULT 0,
    endpoint    TEXT
);

CREATE TABLE IF NOT EXISTS lease_refusals (
    session_id     TEXT NOT NULL,
    refused_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    refused_by     TEXT NOT NULL,
    current_holder TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS lease_refusals_session_time_idx
    ON lease_refusals (session_id, refused_at);

CREATE TABLE IF NOT EXISTS write_intents (
    session_id      TEXT NOT NULL REFERENCES sessions(session_id),
    receipt         TEXT NOT NULL,
    agent           TEXT NOT NULL,
    interaction_id  UUID NOT NULL,
    lane_seq        BIGINT NOT NULL,
    issued_ms       BIGINT NOT NULL,
    payload         TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL,
    consumed_at     TIMESTAMPTZ,
    outcome_tag     TEXT,
    outcome_summary TEXT,
    PRIMARY KEY (session_id, receipt)
);

CREATE TABLE IF NOT EXISTS session_stats (
    session_id   TEXT PRIMARY KEY,
    flush_lag_ms BIGINT NOT NULL,
    log_depth    BIGINT NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Store-wide facts, not session data (#171), one row per key. The first is
-- `canonical_key_rule`: a clean #148 re-key records it so `lambo provision`
-- skips the full concept scan next time (`lambo provision --rekey` forces
-- it). Never erased with a session.
CREATE TABLE IF NOT EXISTS store_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
