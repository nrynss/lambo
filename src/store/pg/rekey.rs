//! #148, #301, #374 on Postgres and Cockroach: read, plan
//! ([`crate::store::rekey::plan_rekey`]) and write the re-key in one
//! transaction. `lambo provision` runs it on both, after the schema.

use std::collections::HashMap;

use super::codec::backend;
use super::dialect::Dialect;
use super::PgStore;
use crate::store::rekey::{
    live_lease_err, name_placeholder_key, placeholder_key, plan_rekey, KeyRow, NameRow, RekeyPlan,
    REKEY_MARKER_KEY, REKEY_MARKER_VALUE,
};
use crate::types::StoreError;

impl<D: Dialect> PgStore<D> {
    pub(super) async fn rekey_keys(&self, force: bool) -> Result<RekeyPlan, StoreError> {
        let pool = self.pool().await?;
        let mut tx = pool.begin().await.map_err(backend)?;
        // #171. `FOR UPDATE` on the marker row, when there is one, so a
        // concurrent forced re-key cannot withdraw it between this read and
        // the skip; without a row the concept scan below locks every concept.
        if !force {
            let marker: Option<String> =
                sqlx::query_scalar("SELECT value FROM store_meta WHERE key = $1 FOR UPDATE")
                    .bind(REKEY_MARKER_KEY)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(backend)?;
            if marker.as_deref() == Some(REKEY_MARKER_VALUE) {
                tx.rollback().await.map_err(backend)?;
                return Ok(RekeyPlan {
                    skipped: true,
                    ..RekeyPlan::default()
                });
            }
        }
        let rows: Vec<(uuid::Uuid, String, String, String, String)> = sqlx::query_as(
            "SELECT id, session_id, content, canonical_key, concept_type FROM concepts \
             ORDER BY id FOR UPDATE",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(backend)?;
        let rows: Vec<KeyRow> = rows
            .into_iter()
            .map(|(id, session_id, content, canonical_key, ty)| {
                Ok(KeyRow {
                    id: id.to_string(),
                    session_id,
                    content,
                    canonical_key,
                    concept_type: super::codec::parse_concept_type(&ty)?,
                })
            })
            .collect::<Result<_, StoreError>>()?;
        let synonyms: Vec<(String, String, String)> =
            sqlx::query_as("SELECT session_id, source_key, canonical_key FROM synonyms")
                .fetch_all(&mut *tx)
                .await
                .map_err(backend)?;
        let synonyms: HashMap<(String, String), String> =
            synonyms.into_iter().map(|(s, k, v)| ((s, k), v)).collect();
        let names: Vec<(String, String, uuid::Uuid, String)> =
            sqlx::query_as("SELECT session_id, name_key, node_id, name FROM concept_names")
                .fetch_all(&mut *tx)
                .await
                .map_err(backend)?;
        let names: Vec<NameRow> = names
            .into_iter()
            .map(|(session_id, name_key, node_id, name)| NameRow {
                session_id,
                name_key,
                node_id: node_id.to_string(),
                name,
            })
            .collect();
        let plan = plan_rekey(&rows, &synonyms, &names);
        if plan.writes() == 0 {
            record_marker(&mut tx, &plan).await?;
            tx.commit().await.map_err(backend)?;
            return Ok(plan);
        }
        let live: Vec<(String, String)> = sqlx::query_as(
            "SELECT session_id, holder FROM session_leases WHERE expires_at > now()",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(backend)?;
        if let Some((session, holder)) = crate::store::rekey::first_live_holder(&live) {
            return Err(live_lease_err(session, holder, plan.writes()));
        }
        // Every changed row parks on its placeholder first, then takes its
        // new key. A row that is already there (set aside by an earlier run)
        // or that ends there (set aside by this one) skips that pass.
        for last in [false, true] {
            for change in &plan.changes {
                let parked = placeholder_key(&change.id);
                let (from, to) = if last {
                    (&parked, &change.new_key)
                } else {
                    (&change.old_key, &parked)
                };
                if from == to {
                    continue;
                }
                let id = uuid::Uuid::parse_str(&change.id).map_err(backend)?;
                let done = sqlx::query(
                    "UPDATE concepts SET canonical_key = $1 WHERE id = $2 AND canonical_key = $3",
                )
                .bind(to)
                .bind(id)
                .bind(from)
                .execute(&mut *tx)
                .await
                .map_err(backend)?;
                changed_one(done.rows_affected(), || format!("concept {}", change.id))?;
            }
        }
        for folded in &plan.folded_names {
            let done = sqlx::query(
                "DELETE FROM concept_names WHERE session_id = $1 AND name_key = $2 AND name = $3",
            )
            .bind(&folded.session_id)
            .bind(&folded.old_key)
            .bind(&folded.name)
            .execute(&mut *tx)
            .await
            .map_err(backend)?;
            changed_one(done.rows_affected(), || {
                format!("durable name {:?}", folded.name)
            })?;
        }
        for last in [false, true] {
            for change in &plan.name_changes {
                let parked = name_placeholder_key(&change.old_key);
                let (from, to) = if last {
                    (&parked, &change.new_key)
                } else {
                    (&change.old_key, &parked)
                };
                let done = sqlx::query(
                    "UPDATE concept_names SET name_key = $1 \
                     WHERE session_id = $2 AND name_key = $3 AND name = $4",
                )
                .bind(to)
                .bind(&change.session_id)
                .bind(from)
                .bind(&change.name)
                .execute(&mut *tx)
                .await
                .map_err(backend)?;
                changed_one(done.rows_affected(), || {
                    format!("durable name {:?}", change.name)
                })?;
            }
        }
        for change in &plan.synonym_changes {
            let done = sqlx::query(
                "UPDATE synonyms SET canonical_key = $1 \
                 WHERE session_id = $2 AND source_key = $3 AND canonical_key = $4",
            )
            .bind(&change.new_target)
            .bind(&change.session_id)
            .bind(&change.source_key)
            .bind(&change.old_target)
            .execute(&mut *tx)
            .await
            .map_err(backend)?;
            changed_one(done.rows_affected(), || {
                format!("synonym {:?}", change.source_key)
            })?;
        }
        record_marker(&mut tx, &plan).await?;
        tx.commit().await.map_err(backend)?;
        Ok(plan)
    }
}

/// A guarded write must change exactly one row, or something wrote to the
/// store under the re-key.
fn changed_one(rows: u64, what: impl FnOnce() -> String) -> Result<(), StoreError> {
    if rows == 1 {
        return Ok(());
    }
    Err(StoreError::Backend(format!(
        "rekey: {} changed under the re-key",
        what()
    )))
}

/// Record what this pass did (#171, #374, [`REKEY_MARKER_KEY`]): the clean
/// value, or the open one when it reported something it left behind. Plain
/// `INSERT .. ON CONFLICT` works on both Postgres and Cockroach.
async fn record_marker(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &RekeyPlan,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO store_meta (key, value) VALUES ($1, $2) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(REKEY_MARKER_KEY)
    .bind(plan.marker())
    .execute(&mut **tx)
    .await
    .map_err(backend)?;
    Ok(())
}

/// #148 on live Postgres: a session keyed by the old rule is re-keyed by the
/// provision step, a held session refuses it, and a rerun is a no-op. Run it
/// by name, alone (`--exact`): the re-key is store-wide, so a live test
/// holding another session in parallel makes it refuse.
#[cfg(feature = "store-postgres")]
#[tokio::test]
#[ignore = "live: requires LAMBO_POSTGRES_DSN against pinned pgvector/pgvector:pg17"]
async fn postgres_rekeys_identifier_concepts() {
    use std::time::Duration;

    use super::postgres::{postgres_dsn_or_skip, PostgresStore};
    use crate::store::lease::{LeaseHolder, LeaseOutcome};
    use crate::store::rekey::testkit::{check_rekeyed, plant_legacy};
    use crate::store::{GraphStore, StoreConfig, StoreKind};
    use crate::types::{AgentId, SessionId};

    let Some(dsn) = postgres_dsn_or_skip("postgres_rekeys_identifier_concepts") else {
        return;
    };
    let store = PostgresStore::new(StoreConfig {
        kind: StoreKind::Postgres,
        dsn: Some(dsn),
        path: None,
        vector_dim: None,
    })
    .expect("construct");
    store.init_schema().await.expect("init_schema");
    let sid = SessionId::from(format!("rekey-{}", uuid::Uuid::new_v4()));
    let holder = LeaseHolder {
        endpoint: None,
        agent: AgentId::new("rekey-test"),
        pid: 1,
        host: "test".into(),
    };
    let LeaseOutcome::Acquired(lease) = store
        .acquire_lease(&sid, &holder, Duration::from_secs(60))
        .await
        .expect("acquire")
    else {
        panic!("a fresh session's lease is free");
    };
    plant_legacy(&store, &sid, Some(lease.token)).await;
    let err = store
        .rekey_canonical_keys(true)
        .await
        .expect_err("a held session refuses the re-key");
    assert!(err.to_string().contains("lambo provision"), "{err}");
    store.release_lease(&sid, &holder).await.expect("release");
    check_rekeyed(&store, &sid).await;
    store
        .erase_session(&sid, &holder)
        .await
        .expect("erase the test session");
}
