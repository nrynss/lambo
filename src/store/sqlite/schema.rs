//! Schema authority for the SQLite adapter: the embedded T3.1 DDL, its
//! idempotent application with guarded column convergence (`init_schema`), and
//! the read-only preflight that diffs a live database against the same DDL
//! (`preflight_schema`). `migrations/sqlite/001_init.sql` is the only source
//! of table and column names; nothing here re-spells them.

use sqlx::{SqliteConnection, SqlitePool};

use super::codec::db_err;
use super::SqliteStore;
use crate::store::vector::{decode_legacy_text_blob, SQLITE_VECTOR_CODEC};
use crate::store::{
    columns_in_ddl, tables_in_ddl, unprovisioned_column_err, unprovisioned_empty_store_err,
    unprovisioned_store_err,
};
use crate::types::StoreError;

/// T3.1 DDL — embedded and executed verbatim by [`SqliteStore::init_schema`](crate::store::GraphStore::init_schema),
/// and read for its table names by [`SqliteStore::preflight_schema`](crate::store::GraphStore::preflight_schema) (J3 F5).
/// Idempotent by construction (`IF NOT EXISTS` everywhere).
pub(super) const INIT_SQL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/migrations/sqlite/001_init.sql"
));

/// Idempotent post-T3.1 column convergence: SQLite has no
/// `ADD COLUMN IF NOT EXISTS`, so check `pragma_table_info` first and ALTER
/// only when the column is absent. Safe to call on every `init_schema` (fresh
/// databases already carry the columns from the DDL — no-op), and on two
/// connections at once (see [`add_column`]).
pub(super) async fn ensure_column(
    pool: &SqlitePool,
    table: &str,
    column: &str,
    alter_ddl: &'static str,
) -> Result<(), StoreError> {
    if !column_present(pool, table, column).await? {
        add_column(pool, table, column, alter_ddl).await?;
    }
    Ok(())
}

async fn column_present(pool: &SqlitePool, table: &str, column: &str) -> Result<bool, StoreError> {
    let present: Option<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info(?) WHERE name = ?")
            .bind(table)
            .bind(column)
            .fetch_optional(pool)
            .await
            .map_err(|e| db_err(&format!("init_schema: inspect {table}.{column}"), e))?;
    Ok(present.is_some())
}

/// Run `alter_ddl` to add `table.column`, which [`ensure_column`] saw
/// missing. Check-then-ALTER races: two `lambo provision` runs on one file
/// can both see the column missing, and the second ALTER then fails with
/// "duplicate column name" (#22 review L3). So a failed ALTER re-checks, and
/// if the column now exists the goal is met and this returns `Ok`. Any other
/// failure is returned as it was.
pub(super) async fn add_column(
    pool: &SqlitePool,
    table: &str,
    column: &str,
    alter_ddl: &'static str,
) -> Result<(), StoreError> {
    match sqlx::query(alter_ddl).execute(pool).await {
        Ok(_) => Ok(()),
        // A concurrent provision may have added it first; anything else, or a
        // re-check that itself fails, reports the ALTER's own error.
        Err(e) => match column_present(pool, table, column).await {
            Ok(true) => Ok(()),
            Ok(false) | Err(_) => Err(db_err(&format!("init_schema: add {table}.{column}"), e)),
        },
    }
}

impl SqliteStore {
    pub(super) async fn apply_schema(&self) -> Result<(), StoreError> {
        // #375: `IF NOT EXISTS` matches an index by its name alone, so an
        // index of another shape under this name would be kept, the preflight
        // would refuse the store and send the operator back here. Refused
        // before anything is changed, the index it replaces included, as
        // PostgreSQL's DDL does.
        let index = KeyIndex::read(self.pool()).await?;
        if index.present && !index.current {
            return Err(StoreError::Capability(format!(
                "sqlite store has an index named {KEY_INDEX} that is not the one this build \
                 needs: unique over (session_id, canonical_key), for Entity and Resource \
                 concepts only (#375). Nothing was changed. No lambo writes that shape, so \
                 `lambo provision` will not replace it: run `DROP INDEX {KEY_INDEX}` on the \
                 store, then `lambo provision` again"
            )));
        }
        // The T3.1 DDL is idempotent (every statement IF NOT EXISTS); the
        // SQLite driver executes multi-statement strings statement-by-statement
        // and aborts on the first error.
        sqlx::query(INIT_SQL)
            .execute(self.pool())
            .await
            .map_err(|e| db_err("init_schema (migrations/sqlite/001_init.sql)", e))?;

        // Both timestamp columns are authoritative DDL metadata. Historical
        // partial session tables must converge before the loader reads them.
        for (column, alter) in [
            (
                "created_at",
                "ALTER TABLE sessions ADD COLUMN created_at TEXT",
            ),
            (
                "closed_at",
                "ALTER TABLE sessions ADD COLUMN closed_at TEXT",
            ),
        ] {
            ensure_column(self.pool(), "sessions", column, alter).await?;
        }

        // Post-T3.1 columns (P3 wave 2 remediation): fresh databases carry them
        // inline from the DDL above; pre-existing databases converge here.
        // SQLite has no `ADD COLUMN IF NOT EXISTS` (verified: 3.53.4 rejects
        // the syntax), so each column is inspected via `pragma_table_info` and
        // a plain ALTER is issued only when it is missing — making the whole
        // init idempotent on any database state. See the migration header.
        ensure_column(
            self.pool(),
            "concepts",
            "chunk_group_id",
            "ALTER TABLE concepts ADD COLUMN chunk_group_id TEXT",
        )
        .await?;
        // C2 (SoloPolicy): the explicit human-confirmation count. Existing
        // databases converge here; fresh ones carry the column inline from the
        // DDL and this is a no-op.
        ensure_column(
            self.pool(),
            "concepts",
            "human_confirmed",
            "ALTER TABLE concepts ADD COLUMN human_confirmed INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        // #22: a supplied vector's provenance (compact JSON). Nullable with
        // no default: existing rows read NULL, which is the truth for every
        // concept written before #22 (each was embedded from its content).
        ensure_column(
            self.pool(),
            "concepts",
            "embedding_source",
            "ALTER TABLE concepts ADD COLUMN embedding_source TEXT",
        )
        .await?;
        // D (about-time): the nullable about-time of interactions and edges
        // (NULL = live fact, fallback created_at; an edge inherits it from the
        // writing interaction). Existing pre-D databases converge here; fresh
        // ones carry the columns inline from the DDL and these are no-ops.
        ensure_column(
            self.pool(),
            "interactions",
            "event_time",
            "ALTER TABLE interactions ADD COLUMN event_time TEXT",
        )
        .await?;
        ensure_column(
            self.pool(),
            "edges",
            "event_time",
            "ALTER TABLE edges ADD COLUMN event_time TEXT",
        )
        .await?;
        ensure_column(
            self.pool(),
            "sessions",
            "embedding_kind",
            "ALTER TABLE sessions ADD COLUMN embedding_kind TEXT",
        )
        .await?;
        ensure_column(
            self.pool(),
            "sessions",
            "embedding_model",
            "ALTER TABLE sessions ADD COLUMN embedding_model TEXT",
        )
        .await?;
        ensure_column(
            self.pool(),
            "sessions",
            "embedding_dim",
            "ALTER TABLE sessions ADD COLUMN embedding_dim INTEGER",
        )
        .await?;
        ensure_column(
            self.pool(),
            "canonization_events",
            "last_demotion_time",
            "ALTER TABLE canonization_events ADD COLUMN last_demotion_time TEXT",
        )
        .await?;
        // #20: why a demotion happened. Nullable and additive: a historical
        // row's NULL pair reads as a budget demotion (or no reason, on a
        // promotion). `superseded_by` is a bare id with no foreign key, so
        // collecting the superseding concept never deletes audit rows.
        ensure_column(
            self.pool(),
            "canonization_events",
            "reason",
            "ALTER TABLE canonization_events ADD COLUMN reason TEXT",
        )
        .await?;
        ensure_column(
            self.pool(),
            "canonization_events",
            "superseded_by",
            "ALTER TABLE canonization_events ADD COLUMN superseded_by TEXT",
        )
        .await?;
        ensure_column(
            self.pool(),
            "session_leases",
            "current_token",
            "ALTER TABLE session_leases ADD COLUMN current_token INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        // J2. Additive and nullable, so an ALREADY-PROVISIONED store (the
        // dogfood rig's `lambo-dev.db` among them) converges here on the next
        // attach without a re-provision: existing rows get NULL, which reads as
        // "this holder published no endpoint" — exactly what a pre-J2 holder
        // did. No default, deliberately: a fabricated address would be worse
        // than an honest absence.
        ensure_column(
            self.pool(),
            "session_leases",
            "endpoint",
            "ALTER TABLE session_leases ADD COLUMN endpoint TEXT",
        )
        .await?;
        // Issue #17: the durable mutation counter. NOT NULL DEFAULT 0, so the
        // ALTER backfills existing rows and the accounting accumulates forward
        // from a session's first post-upgrade flush.
        ensure_column(
            self.pool(),
            "sessions",
            "mutation_epoch",
            "ALTER TABLE sessions ADD COLUMN mutation_epoch INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        // Issue #29: GC's sweep accounting. The epoch backfills 0 (never
        // swept) and the time NULL, which the daemon treats as "anchor the
        // `gc_max_interval` clock on first attach", never "sweep now".
        ensure_column(
            self.pool(),
            "sessions",
            "last_gc_epoch",
            "ALTER TABLE sessions ADD COLUMN last_gc_epoch INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        ensure_column(
            self.pool(),
            "sessions",
            "last_gc_at",
            "ALTER TABLE sessions ADD COLUMN last_gc_at TEXT",
        )
        .await?;
        // #55: last, so every column the transcode reads already exists.
        self.converge_vector_codec().await?;
        // #374: a store with nothing to re-key follows the current rule. One
        // with a lease row was in use, perhaps by an older process that has
        // flushed nothing yet, and is left to the re-key, which refuses
        // while it is held.
        sqlx::query(
            "INSERT INTO store_meta (key, value) SELECT ?, ? \
             WHERE NOT EXISTS (SELECT 1 FROM concepts) \
               AND NOT EXISTS (SELECT 1 FROM concept_names) \
               AND NOT EXISTS (SELECT 1 FROM synonyms) \
               AND NOT EXISTS (SELECT 1 FROM session_leases) \
             ON CONFLICT (key) DO NOTHING",
        )
        .bind(crate::store::rekey::REKEY_MARKER_KEY)
        .bind(crate::store::rekey::REKEY_MARKER_VALUE)
        .execute(self.pool())
        .await
        .map_err(|e| {
            db_err(
                "init_schema: record the canonical-key rule of an empty store",
                e,
            )
        })?;
        Ok(())
    }

    /// #55: bring `concepts.embedding` to packed `f32` and record it.
    ///
    /// The codec is never sniffed from the bytes (a packed vector can start
    /// with `[`): `store_meta.vector_codec = 'f32le'` says the rows are packed,
    /// and its absence says the store was written by a pre-#55 build, whose
    /// rows are the CON-8 text literal. Text rows are decoded and re-encoded
    /// here, without an embedder, and the marker is written in the same
    /// `BEGIN IMMEDIATE` transaction: a crash leaves the old codec and the old
    /// rows together, and a rerun on a migrated store reads the marker and
    /// writes nothing.
    ///
    /// Refused while a session lease is live: a running pre-#55 holder would
    /// keep writing text rows into a store marked packed.
    async fn converge_vector_codec(&self) -> Result<(), StoreError> {
        let mut conn = self
            .pool()
            .acquire()
            .await
            .map_err(|e| db_err("init_schema: vector codec: acquire", e))?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *conn)
            .await
            .map_err(|e| db_err("init_schema: vector codec: begin", e))?;
        let outcome = transcode_text_vectors(&mut conn).await;
        let end = if outcome.is_ok() {
            "COMMIT"
        } else {
            "ROLLBACK"
        };
        let ended = sqlx::query(end).execute(&mut *conn).await;
        outcome?;
        ended.map_err(|e| db_err("init_schema: vector codec: commit", e))?;
        Ok(())
    }

    /// J3 F5 + J3-R2R-3. A `sqlite_master` read, diffed against the **table**
    /// names in the DDL this build ships, then a `pragma_table_info` read per
    /// required table, diffed against the **column** set the same DDL declares.
    /// Cheap (no DDL, no write) and run before the lease is taken, so a refusal
    /// leaves no lease to release. The column half matters because a missing
    /// *column* is F5's exact consequence — attaches, acks, and loses
    /// everything, loud only at close — and the table check cannot see it
    /// (J3-R2R-3 measured it at the same magnitude as a missing table).
    ///
    /// The last check is the re-key marker's; [`Self::verify_schema_shape`]
    /// is the rest.
    pub(super) async fn verify_schema(&self) -> Result<(), StoreError> {
        self.verify_schema_shape().await?;
        self.verify_rekeyed().await
    }

    /// Whether the store has this build's tables, columns, index and vector
    /// codec, whatever rule its keys follow.
    pub(super) async fn verify_schema_shape(&self) -> Result<(), StoreError> {
        let present: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table'")
                .fetch_all(self.pool())
                .await
                .map_err(|e| db_err("preflight_schema: list tables", e))?;
        let required = tables_in_ddl(INIT_SQL);
        let missing_tables: Vec<&str> = required
            .iter()
            .copied()
            .filter(|t| !present.iter().any(|p| p == t))
            .collect();
        if !required.is_empty() && missing_tables.len() == required.len() {
            // #222: none of the required tables exists — a fresh or empty
            // database (`lambo serve` on a brand-new path), not a store an
            // older lambo provisioned. The `!required.is_empty()` guard keeps
            // a degenerate empty parse (0 == 0) from refusing as fresh. The partial-schema sentence below
            // would blame a version mismatch that never happened.
            return Err(unprovisioned_empty_store_err("sqlite"));
        }
        if !missing_tables.is_empty() {
            return Err(unprovisioned_store_err("sqlite", &missing_tables));
        }
        // Column preflight (J3-R2R-3): every required (table, column) from the
        // same DDL source, diffed per table against `pragma_table_info`.
        let mut by_table: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        for (table, col) in columns_in_ddl(INIT_SQL) {
            by_table.entry(table).or_default().push(col);
        }
        for (table, cols) in by_table {
            let present_cols: Vec<String> =
                sqlx::query_scalar("SELECT name FROM pragma_table_info(?)")
                    .bind(table)
                    .fetch_all(self.pool())
                    .await
                    .map_err(|e| db_err("preflight_schema: list columns", e))?;
            let missing: Vec<&str> = cols
                .iter()
                .copied()
                .filter(|c| !present_cols.iter().any(|p| p == c))
                .collect();
            if !missing.is_empty() {
                return Err(unprovisioned_column_err("sqlite", table, &missing));
            }
        }
        // #375: the canonical-key index covers labels only. A store an
        // older build provisioned still carries the index over every
        // non-Observation, which would refuse a second statement under one
        // key at flush time, after the write was acknowledged.
        let index = KeyIndex::read(self.pool()).await?;
        if !index.current || index.replaced {
            return Err(StoreError::Capability(format!(
                "sqlite store's canonical-key index predates this build: it must be \
                 {KEY_INDEX}, unique over Entity and Resource concepts only, with \
                 {REPLACED_KEY_INDEX} gone, so that two statements with the same words in \
                 another order can both be stored (#375). Stop every holder on this store \
                 and run `lambo provision` (idempotent) against it, then retry"
            )));
        }
        // #55: the table can exist (an interrupted provision) without the
        // marker; only the marker says the rows are packed.
        let codec = read_vector_codec(self.pool()).await?;
        if codec.as_deref() != Some(SQLITE_VECTOR_CODEC) {
            return Err(StoreError::Capability(format!(
                "sqlite store holds concept vectors as {}, and this build reads only packed \
                 f32 ({SQLITE_VECTOR_CODEC}). Run `lambo provision` (idempotent) against this \
                 store to transcode them in place, with no session holder running, then retry",
                codec.map_or_else(
                    || "decimal text (written before #55)".to_string(),
                    |c| format!("codec {c:?}")
                ),
            )));
        }
        Ok(())
    }

    /// #374: keys written under an earlier rule are not found by this
    /// build, so a store `lambo provision` has not re-keyed is refused.
    async fn verify_rekeyed(&self) -> Result<(), StoreError> {
        let rule: Option<String> = sqlx::query_scalar("SELECT value FROM store_meta WHERE key = ?")
            .bind(crate::store::rekey::REKEY_MARKER_KEY)
            .fetch_optional(self.pool())
            .await
            .map_err(|e| db_err("preflight_schema: read store_meta.canonical_key_rule", e))?;
        if !crate::store::rekey::marker_admits(rule.as_deref()) {
            return Err(crate::store::rekey::not_rekeyed_err(
                "sqlite",
                rule.as_deref(),
            ));
        }
        Ok(())
    }
}

/// The partial unique index on `(session_id, canonical_key)` for labels
/// (#375), as `001_init.sql` names it.
const KEY_INDEX: &str = "concepts_key_label_idx";

/// The index [`KEY_INDEX`] replaced, over every non-Observation concept.
const REPLACED_KEY_INDEX: &str = "concepts_key_non_obs_idx";

/// What a store has of the canonical-key index: the provision's guard and
/// the attach preflight read the same answer.
struct KeyIndex {
    /// An index named [`KEY_INDEX`] exists, on any table.
    present: bool,
    /// It is the one this build ships.
    current: bool,
    /// [`REPLACED_KEY_INDEX`] is still on `concepts`.
    replaced: bool,
}

impl KeyIndex {
    async fn read(pool: &SqlitePool) -> Result<Self, StoreError> {
        let indexes: Vec<(String, i64, i64)> =
            sqlx::query_as("SELECT name, \"unique\", partial FROM pragma_index_list('concepts')")
                .fetch_all(pool)
                .await
                .map_err(|e| db_err("schema: list concepts indexes", e))?;
        let sql: Option<Option<String>> =
            sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?")
                .bind(KEY_INDEX)
                .fetch_optional(pool)
                .await
                .map_err(|e| db_err("schema: read the canonical-key index", e))?;
        Ok(Self {
            present: sql.is_some(),
            current: indexes
                .iter()
                .any(|(name, unique, partial)| name == KEY_INDEX && *unique == 1 && *partial == 1)
                && sql
                    .flatten()
                    .is_some_and(|sql| key_index_is_labels_only(&sql)),
            replaced: indexes
                .iter()
                .any(|(name, _, _)| name == REPLACED_KEY_INDEX),
        })
    }
}

/// Whether an index's stored `CREATE` text ends in this index's columns and
/// the labels-only predicate, whatever its spacing or case outside quotes.
/// The quoted values are compared as written: SQLite compares them by case,
/// so an index over `'entity'` covers no stored label. `sqlite_master.sql`
/// holds the statement as it was written.
fn key_index_is_labels_only(sql: &str) -> bool {
    let mut quoted = false;
    let mut squeezed = String::with_capacity(sql.len());
    for c in sql.chars() {
        quoted ^= c == '\'';
        if quoted {
            squeezed.push(c);
        } else if !c.is_whitespace() {
            squeezed.extend(c.to_lowercase());
        }
    }
    squeezed
        .trim_end_matches(';')
        .ends_with("onconcepts(session_id,canonical_key)whereconcept_typein('Entity','Resource')")
}

const VECTOR_CODEC_SQL: &str = "SELECT value FROM store_meta WHERE key = 'vector_codec'";

async fn read_vector_codec(pool: &SqlitePool) -> Result<Option<String>, StoreError> {
    sqlx::query_scalar(VECTOR_CODEC_SQL)
        .fetch_optional(pool)
        .await
        .map_err(|e| db_err("preflight_schema: read store_meta.vector_codec", e))
}

/// The body of [`SqliteStore::converge_vector_codec`], inside its transaction.
async fn transcode_text_vectors(conn: &mut SqliteConnection) -> Result<(), StoreError> {
    let codec: Option<String> = sqlx::query_scalar(VECTOR_CODEC_SQL)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| db_err("init_schema: read store_meta.vector_codec", e))?;
    match codec.as_deref() {
        Some(SQLITE_VECTOR_CODEC) => return Ok(()),
        None => {}
        Some(other) => {
            return Err(StoreError::Backend(format!(
                "store_meta.vector_codec is {other:?}, which this build does not know; \
                 it was written by a newer lambo"
            )))
        }
    }
    // Checked even when no row holds a vector yet: a live pre-#55 holder
    // would write its first text rows after the marker said packed.
    {
        let live: Vec<(String, String)> = sqlx::query_as(
            "SELECT session_id, holder FROM session_leases \
             WHERE expires_at > strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| db_err("init_schema: read live leases", e))?;
        // An erased session's tombstone never expires and a released row
        // names no process: neither is a running holder.
        let live: Vec<_> = live
            .into_iter()
            .filter(|(_, holder)| !crate::store::lease::is_reserved_holder(holder))
            .collect();
        if let Some((session, holder)) = live.first() {
            return Err(StoreError::Capability(format!(
                "cannot transcode concept vectors to packed f32 while session {session:?} is \
                 held by {holder:?} ({} live lease(s)): a running older holder would keep \
                 writing text rows. Stop every holder on this store, then rerun `lambo provision`",
                live.len()
            )));
        }
    }
    let rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("SELECT id, embedding FROM concepts WHERE embedding IS NOT NULL")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| db_err("init_schema: read text vectors", e))?;
    for (id, text) in &rows {
        let v = decode_legacy_text_blob(id, text)?;
        // Not `encode_vector_blob`: a stored row is transcoded as it is. A
        // legacy row the encoder would now refuse (zero norm) is the data the
        // store already holds, and re-encoding must not lose it.
        let packed: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        sqlx::query("UPDATE concepts SET embedding = ? WHERE id = ?")
            .bind(packed)
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(|e| db_err("init_schema: write packed vector", e))?;
    }
    sqlx::query("INSERT INTO store_meta (key, value) VALUES ('vector_codec', ?)")
        .bind(SQLITE_VECTOR_CODEC)
        .execute(&mut *conn)
        .await
        .map_err(|e| db_err("init_schema: record store_meta.vector_codec", e))?;
    Ok(())
}
