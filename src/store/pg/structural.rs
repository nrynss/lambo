//! Read-side graph queries for the Postgres-wire family that are not vector
//! search: keyword candidates and the two §4.1 structural queries
//! (`blast_radius`, `interaction_span`). Their SQL is in `sql.rs`; the
//! semantics are recorded on the Cockroach dialect's module doc (the T3.2
//! design log). Each runs as a single statement on the pool.

use crate::time::{EventTime, Timestamp};
use sqlx::Row;
use std::time::Duration;

use super::codec::{backend, cutoff, order_candidates, parse_node_id};
use super::sql::{
    keyword_candidates_sql, BLAST_RADIUS_SQL, EVIDENCE_EXTENT_SQL, INTERACTION_SPAN_SQL,
};
use super::{Dialect, PgStore};
use crate::store::evidence::{DependentEvidence, DependentEvidenceRow};
use crate::types::{InteractionSpan, NodeId, Scored, SessionId, StoreError};

/// Keyword hit count for one candidate row, case-folded on BOTH sides (MemoryStore
/// parity). The SQL predicate matches `lower(content)`/`lower(canonical_key)`, so the
/// score must apply the same folding to the raw row text — a mixed-case row ("Register
/// User") matched by token "register" would otherwise be selected yet score 0.0
/// (P3 review R1). Tokens arrive pre-normalized (lowercased) from
/// [`PgStore::normalize_tokens`].
pub(super) fn score_keyword_hits(content: &str, canonical_key: &str, tokens: &[String]) -> usize {
    let content = content.to_lowercase();
    // #129, #385: a scoped key's text is not matched, and an action key is
    // matched in its canonical half only (see `keyword_key`).
    let key = crate::graph::stored_key::keyword_key(canonical_key).map(str::to_lowercase);
    tokens
        .iter()
        .filter(|t| {
            content.contains(t.as_str()) || key.as_deref().is_some_and(|k| k.contains(t.as_str()))
        })
        .count()
}

impl<D: Dialect> PgStore<D> {
    pub(super) async fn session_exists(&self, session: &SessionId) -> Result<bool, StoreError> {
        let pool = &self.pool().await?;
        let row = sqlx::query("SELECT 1 AS one FROM sessions WHERE session_id = $1")
            .bind(&session.0)
            .fetch_optional(pool)
            .await
            .map_err(backend)?;
        Ok(row.is_some())
    }

    /// Normalized keyword tokens (MemoryStore parity: trim + lowercase, drop empties).
    pub(super) fn normalize_tokens(tokens: &[String]) -> Vec<String> {
        tokens
            .iter()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect()
    }

    pub(super) async fn select_keyword_candidates(
        &self,
        session: &SessionId,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        let tokens = Self::normalize_tokens(tokens);
        if tokens.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        if !self.session_exists(session).await? {
            return Err(StoreError::SessionNotFound(session.0.clone()));
        }
        let pool = &self.pool().await?;
        let sql = keyword_candidates_sql::<D>(tokens.len());
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&session.0);
        for t in &tokens {
            q = q.bind(t);
        }
        let rows = q.fetch_all(pool).await.map_err(backend)?;

        let scored: Vec<(Scored<NodeId>, String)> = rows
            .iter()
            .map(|r| {
                let id: String = r.try_get("id").map_err(backend)?;
                let content: String = r.try_get("content").map_err(backend)?;
                let key: String = r.try_get("canonical_key").map_err(backend)?;
                let hits = score_keyword_hits(&content, &key, &tokens);
                Ok((Scored::new(parse_node_id(&id)?, hits as f64), key))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;

        // MemoryStore parity: score desc, then canonical key asc, then id asc
        // (the issue-2 tie-break; the key rides along from the row).
        let mut scored = order_candidates(scored);
        scored.truncate(limit);
        Ok(scored)
    }

    pub(super) async fn count_blast_radius(
        &self,
        session: &SessionId,
        node: NodeId,
        min_edge_age: Duration,
        now: Timestamp,
    ) -> Result<u64, StoreError> {
        if !self.session_exists(session).await? {
            return Err(StoreError::SessionNotFound(session.0.clone()));
        }
        let pool = &self.pool().await?;
        // F8: the cutoff anchor is the caller's `now`, never a wall clock here.
        let cutoff = cutoff(now, min_edge_age)?;
        let row = sqlx::query(BLAST_RADIUS_SQL)
            .bind(&session.0)
            .bind(node.0)
            .bind(cutoff)
            .fetch_one(pool)
            .await
            .map_err(backend)?;
        let n: i64 = row.try_get("n").map_err(backend)?;
        Ok(n as u64)
    }

    pub(super) async fn select_interaction_span(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
        window: Duration,
    ) -> Result<InteractionSpan, StoreError> {
        crate::store::validate_coverage_window(window)?;
        if !self.session_exists(session).await? {
            return Err(StoreError::SessionNotFound(session.0.clone()));
        }
        let pool = &self.pool().await?;
        // F8: the cutoff anchor is the caller's `now`, never a wall clock here.
        let cutoff = cutoff(now, min_age)?;
        let row = sqlx::query(INTERACTION_SPAN_SQL)
            .bind(&session.0)
            .bind(node.0)
            .bind(cutoff)
            .bind(window.as_millis() as f64 / 1000.0)
            .fetch_one(pool)
            .await
            .map_err(backend)?;
        let distinct: i64 = row.try_get("distinct_count").map_err(backend)?;
        let coverage: f64 = row.try_get("coverage").map_err(backend)?;
        Ok(InteractionSpan {
            distinct: distinct as u64,
            coverage,
        })
    }
    /// #20: the raw evidence rows `crate::store::evidence` reads.
    pub(super) async fn select_evidence_rows(
        &self,
        session: &SessionId,
        node: NodeId,
    ) -> Result<DependentEvidence, StoreError> {
        if !self.session_exists(session).await? {
            return Err(StoreError::SessionNotFound(session.0.clone()));
        }
        let pool = &self.pool().await?;
        let own = sqlx::query(self.sql.select_evidence_own_origin.clone())
            .bind(&session.0)
            .bind(node.0)
            .fetch_optional(pool)
            .await
            .map_err(backend)?;
        let own_origin = match own {
            Some(row) => Some(parse_node_id(
                &row.try_get::<String, _>("origin").map_err(backend)?,
            )?),
            None => None,
        };
        let rows = sqlx::query(self.sql.select_evidence_rows.clone())
            .bind(&session.0)
            .bind(node.0)
            .fetch_all(pool)
            .await
            .map_err(backend)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let origin_created: Option<Timestamp> =
                row.try_get("origin_created").map_err(backend)?;
            let origin_event: Option<EventTime> = row.try_get("origin_event").map_err(backend)?;
            out.push(DependentEvidenceRow {
                edge: parse_node_id(&row.try_get::<String, _>("edge_id").map_err(backend)?)?,
                edge_created: row.try_get("edge_created").map_err(backend)?,
                edge_event: row.try_get("edge_event").map_err(backend)?,
                dependent: parse_node_id(&row.try_get::<String, _>("dependent").map_err(backend)?)?,
                origin: parse_node_id(&row.try_get::<String, _>("origin").map_err(backend)?)?,
                origin_dates: origin_created.map(|created| (created, origin_event)),
            });
        }
        let extent = sqlx::query(EVIDENCE_EXTENT_SQL)
            .bind(&session.0)
            .fetch_one(pool)
            .await
            .map_err(backend)?;
        let lo: Option<EventTime> = extent.try_get("lo").map_err(backend)?;
        let hi: Option<EventTime> = extent.try_get("hi").map_err(backend)?;
        Ok(DependentEvidence {
            own_origin,
            rows: out,
            extent: lo.zip(hi),
        })
    }
}
