//! #148, #301, #374 on SQLite: read, plan ([`crate::store::rekey::plan_rekey_from`]) and
//! write the re-key in one `BEGIN IMMEDIATE` transaction.

use std::collections::HashMap;

use sqlx::SqliteConnection;

use super::codec::{db_err, text_to_enum};
use super::SqliteStore;
use crate::store::rekey::{
    name_placeholder_key, placeholder_key, plan_rekey_from, KeyRow, NameRow, RekeyPlan,
    REKEY_MARKER_KEY, REKEY_MARKER_VALUE,
};
use crate::types::StoreError;

impl SqliteStore {
    pub(super) async fn rekey_keys(&self, force: bool) -> Result<RekeyPlan, StoreError> {
        let mut conn = self
            .pool()
            .acquire()
            .await
            .map_err(|e| db_err("rekey: acquire", e))?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *conn)
            .await
            .map_err(|e| db_err("rekey: begin", e))?;
        let outcome = rekey_in(&mut conn, force).await;
        let end = if outcome.is_ok() {
            "COMMIT"
        } else {
            "ROLLBACK"
        };
        let ended = sqlx::query(end).execute(&mut *conn).await;
        let plan = outcome?;
        ended.map_err(|e| db_err("rekey: commit", e))?;
        Ok(plan)
    }
}

async fn rekey_in(conn: &mut SqliteConnection, force: bool) -> Result<RekeyPlan, StoreError> {
    // #171: read under the same `BEGIN IMMEDIATE` as the re-key, so two
    // provisions cannot both see "not done" and both scan.
    let marker: Option<String> = sqlx::query_scalar("SELECT value FROM store_meta WHERE key = ?")
        .bind(REKEY_MARKER_KEY)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| db_err("rekey: read store_meta marker", e))?;
    if !force && marker.as_deref() == Some(REKEY_MARKER_VALUE) {
        return Ok(RekeyPlan {
            skipped: true,
            ..RekeyPlan::default()
        });
    }
    let plan = plan_and_apply(&mut *conn, marker.as_deref()).await?;
    record_marker(&mut *conn, &plan).await?;
    Ok(plan)
}

/// Record what this pass did (#171, #374, [`REKEY_MARKER_KEY`]): the clean
/// value, or the open one when it reported something it left behind.
async fn record_marker(conn: &mut SqliteConnection, plan: &RekeyPlan) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO store_meta (key, value) VALUES (?, ?) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(REKEY_MARKER_KEY)
    .bind(plan.marker())
    .execute(&mut *conn)
    .await
    .map_err(|e| db_err("rekey: record store_meta marker", e))?;
    Ok(())
}

/// One guarded `UPDATE`: exactly one row must change, or something wrote to
/// the store under the re-key.
async fn update_one(
    conn: &mut SqliteConnection,
    sql: &'static str,
    binds: &[&String],
    what: &str,
) -> Result<(), StoreError> {
    let mut query = sqlx::query(sql);
    for b in binds {
        query = query.bind(b.as_str());
    }
    let done = query
        .execute(&mut *conn)
        .await
        .map_err(|e| db_err("rekey: update", e))?;
    if done.rows_affected() != 1 {
        return Err(StoreError::Backend(format!(
            "rekey: {what} changed under the re-key"
        )));
    }
    Ok(())
}

async fn plan_and_apply(
    conn: &mut SqliteConnection,
    marker: Option<&str>,
) -> Result<RekeyPlan, StoreError> {
    let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT id, session_id, content, canonical_key, concept_type FROM concepts ORDER BY id",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| db_err("rekey: read concepts", e))?;
    let rows: Vec<KeyRow> = rows
        .into_iter()
        .map(|(id, session_id, content, canonical_key, ty)| {
            Ok(KeyRow {
                id,
                session_id,
                content,
                canonical_key,
                concept_type: text_to_enum(&ty, "concept_type")?,
            })
        })
        .collect::<Result<_, StoreError>>()?;
    let synonyms: Vec<(String, String, String)> =
        sqlx::query_as("SELECT session_id, source_key, canonical_key FROM synonyms")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| db_err("rekey: read synonyms", e))?;
    let synonyms: HashMap<(String, String), String> =
        synonyms.into_iter().map(|(s, k, v)| ((s, k), v)).collect();
    let names: Vec<(String, String, String, String)> =
        sqlx::query_as("SELECT session_id, name_key, node_id, name FROM concept_names")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| db_err("rekey: read concept names", e))?;
    let names: Vec<NameRow> = names
        .into_iter()
        .map(|(session_id, name_key, node_id, name)| NameRow {
            session_id,
            name_key,
            node_id,
            name,
        })
        .collect();
    // Before any change, and the marker is one: the holder may be an old
    // process, and what it writes later is in keys no later run looks for.
    let live: Vec<(String, String)> = sqlx::query_as(
        "SELECT session_id, holder FROM session_leases \
         WHERE expires_at > strftime('%Y-%m-%dT%H:%M:%fZ','now')",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| db_err("rekey: read live leases", e))?;
    if let Some((session, holder)) = crate::store::rekey::first_live_holder(&live) {
        return Err(crate::store::rekey::live_lease_err(session, holder));
    }
    let plan = plan_rekey_from(marker, &rows, &synonyms, &names);
    // Every changed row parks on its placeholder first, then takes its new
    // key. A row that is already there (set aside by an earlier run) or
    // that ends there (set aside by this one) skips that pass.
    const KEY: &str = "UPDATE concepts SET canonical_key = ? WHERE id = ? AND canonical_key = ?";
    for last in [false, true] {
        for change in &plan.changes {
            let parked = placeholder_key(&change.id);
            let (from, to) = if last {
                (&parked, &change.new_key)
            } else {
                (&change.old_key, &parked)
            };
            if from != to {
                let what = format!("concept {}", change.id);
                update_one(conn, KEY, &[to, &change.id, from], &what).await?;
            }
        }
    }
    const NAME: &str =
        "UPDATE concept_names SET name_key = ? WHERE session_id = ? AND name_key = ? AND name = ?";
    for folded in &plan.folded_names {
        update_one(
            conn,
            "DELETE FROM concept_names WHERE session_id = ? AND name_key = ? AND name = ?",
            &[&folded.session_id, &folded.old_key, &folded.name],
            &format!("durable name {:?}", folded.name),
        )
        .await?;
    }
    for last in [false, true] {
        for change in &plan.name_changes {
            let parked = name_placeholder_key(&change.old_key);
            let (from, to) = if last {
                (&parked, &change.new_key)
            } else {
                (&change.old_key, &parked)
            };
            let what = format!("durable name {:?}", change.name);
            update_one(
                conn,
                NAME,
                &[to, &change.session_id, from, &change.name],
                &what,
            )
            .await?;
        }
    }
    for change in &plan.synonym_changes {
        update_one(
            conn,
            "UPDATE synonyms SET canonical_key = ? \
             WHERE session_id = ? AND source_key = ? AND canonical_key = ?",
            &[
                &change.new_target,
                &change.session_id,
                &change.source_key,
                &change.old_target,
            ],
            &format!("synonym {:?}", change.source_key),
        )
        .await?;
    }
    Ok(plan)
}
