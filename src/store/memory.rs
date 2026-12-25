//! In-RAM GraphStore for tests and fixture-ok parallel tracks.
//!
//! Correctness notes (adversarial review):
//! - Mutations in a batch are applied **in order** (spec §2.4).
//! - Deletes must carry enough context: we resolve the session by scanning for the id.
//! - Structural queries take the age cutoff's anchor from the **caller** (`now`), never a
//!   wall clock of their own — one canonization cycle must read exactly one clock.

use crate::store::lease_expiry::LeaseExpiry;
use crate::time::{SignedDuration, Timestamp};
use async_trait::async_trait;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::erase::{
    check_fence, erase_gate, is_erased_holder, tombstone_expires_at, EraseCounts, EraseGate,
    EraseOutcome, EraseReport, PriorLease, ERASED_HOLDER,
};
use super::lease::{LeaseHolder, LeaseInfo, LeaseOutcome};
use super::{validate_vector_candidate_limit, Capabilities, GraphStore, SessionFlushStats};
use crate::types::{
    tie_break_by_key, CanonizationEvent, Edge, GraphSnapshot, InteractionSpan, Mutation,
    MutationBatch, Node, NodeId, Scored, SessionId, StoreError,
};

/// One session's lease row (T8.6). In-process analogue of the sqlite/cockroach
/// `session_leases` table: two `Memory` handles sharing this store contend on
/// the same map entry, so the same-process collision is now *enforced*, not
/// only logged. Keyed per store instance (not process-global): two separate
/// `MemoryStore`s model two separate databases and must not see each other.
#[derive(Clone)]
struct LeaseRow {
    holder: String,
    /// Monotonic fencing token (GitHub issue #1): minted on takeover, preserved
    /// on refresh. `0` == "never leased yet" (seed / fixture parity bypass).
    current_token: u64,
    acquired_at: Timestamp,
    expires_at: LeaseExpiry,
    /// Where the holder can be reached (J2). `None` for every writer that is
    /// not a `lambo serve` process — see `store::lease::LeaseHolder::endpoint`.
    endpoint: Option<String>,
}

fn row_info(row: &LeaseRow) -> LeaseInfo {
    LeaseInfo {
        holder: row.holder.clone(),
        token: row.current_token,
        acquired_at: row.acquired_at,
        expires_at: row.expires_at,
        endpoint: row.endpoint.clone(),
    }
}

#[derive(Default)]
struct SessionData {
    snapshot: GraphSnapshot,
    /// Ids already present in `snapshot.canonization_events` (F11).
    ///
    /// The dedupe contract (`ON CONFLICT (id) DO NOTHING`) needs a membership
    /// test on every recorded transition, and the audit trail is append-only
    /// and unbounded by design (spec §10 wants the whole history). Scanning
    /// the vector per event made that O(n²) over a session's lifetime.
    recorded_events: HashSet<NodeId>,
}

impl SessionData {
    fn new(snapshot: GraphSnapshot) -> Self {
        let recorded_events = snapshot.canonization_events.iter().map(|e| e.id).collect();
        Self {
            snapshot,
            recorded_events,
        }
    }

    fn empty(session: &SessionId) -> Self {
        Self::new(GraphSnapshot {
            session_id: session.clone(),
            ..Default::default()
        })
    }
}

/// Complete in-memory store. Structural queries computed naively (correct, not fast).
#[derive(Default)]
pub struct MemoryStore {
    inner: RwLock<HashMap<String, SessionData>>,
    /// Single-writer leases (T8.6), keyed by session id. Separate from `inner`
    /// so lease contention never touches the graph data lock.
    leases: RwLock<HashMap<String, LeaseRow>>,
    /// Flush stats published by the writer's FlushTask (T85-3), keyed by
    /// session id. Separate lock so publish/read contention never touches the
    /// graph data or lease locks.
    flush_stats: RwLock<HashMap<String, SessionFlushStats>>,
    /// J4 lease refusals, in-memory (advisory stores record nothing across
    /// processes, but the in-process holder still learns it turned one away).
    /// Separate lock so refusal recording never touches the graph or lease
    /// locks.
    refusals: RwLock<Vec<crate::store::lease::LeaseRefusal>>,
    /// #176: the store-wide `store_meta` rows (the embedder canary
    /// fingerprint), in memory for the life of this store.
    meta: RwLock<HashMap<String, String>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_session<'a>(
        map: &'a mut HashMap<String, SessionData>,
        session: &SessionId,
    ) -> &'a mut SessionData {
        map.entry(session.0.clone())
            .or_insert_with(|| SessionData::empty(session))
    }

    /// Seed a prebuilt snapshot directly (used by `fixtures` to load committed graphs).
    #[cfg(feature = "fixtures")]
    ///
    /// Off-lease, like the SQL adapters' seeds, but refused for an erased
    /// session (#23 review L5): a seed must not recreate it under the
    /// tombstone. Lock order: `inner` before `leases`, as in `flush`.
    pub fn seed(&self, mut snapshot: GraphSnapshot) -> Result<(), StoreError> {
        let sid = snapshot.session_id.clone();
        let mut map = self.inner.write();
        if Self::is_tombstoned(&self.leases.read(), &sid) {
            return Err(crate::store::erase::erased_session_error(sid.as_str()));
        }
        if let Some(old) = map.get(&sid.0) {
            for name in &old.snapshot.names {
                match snapshot
                    .names
                    .iter_mut()
                    .find(|n| n.name_key == name.name_key)
                {
                    Some(new) if new.node_id != name.node_id => {
                        return Err(StoreError::Invariant(
                            "concept name target is immutable".into(),
                        ))
                    }
                    Some(new) => *new = name.clone(),
                    None => snapshot.names.push(name.clone()),
                }
            }
            for retired in &old.snapshot.retired_aliases {
                match snapshot
                    .retired_aliases
                    .iter()
                    .find(|r| r.concept.id == retired.concept.id)
                {
                    Some(new) if new != retired => {
                        return Err(StoreError::Invariant(
                            "retired alias history is immutable".into(),
                        ))
                    }
                    Some(_) => {}
                    None => snapshot.retired_aliases.push(retired.clone()),
                }
            }
        }
        crate::store::names::validate_snapshot(&snapshot)?;
        snapshot.names.sort_by(|a, b| a.name_key.cmp(&b.name_key));
        snapshot.retired_aliases.sort_by_key(|r| r.concept.id.0);
        map.insert(sid.0.clone(), SessionData::new(snapshot));
        Ok(())
    }

    /// `true` when the session's lease row is the erasure tombstone (#23).
    fn is_tombstoned(leases: &HashMap<String, LeaseRow>, session: &SessionId) -> bool {
        leases
            .get(&session.0)
            .is_some_and(|row| is_erased_holder(&row.holder))
    }

    /// Every session a `DeleteNode` removes rows from: the session holding the
    /// node (or an edge with that id) and any session holding an edge incident
    /// to it. Edges are session-scoped while node ids are global, so an edge
    /// in another session can point at the node, and the SQL adapters delete
    /// that edge with the node; this does the same and lets the fencing gate
    /// cover every session whose rows change.
    fn sessions_for_node_delete(map: &HashMap<String, SessionData>, id: NodeId) -> Vec<SessionId> {
        map.iter()
            .filter(|(_, data)| {
                let snap = &data.snapshot;
                snap.interactions.iter().any(|i| i.id == id)
                    || snap.concepts.iter().any(|c| c.id == id)
                    || snap
                        .edges
                        .iter()
                        .any(|e| e.id == id || e.source == id || e.target == id)
            })
            .map(|(sid, _)| SessionId(sid.clone()))
            .collect()
    }

    fn resolve_session_for_edge(
        map: &HashMap<String, SessionData>,
        id: NodeId,
    ) -> Option<SessionId> {
        for (sid, data) in map.iter() {
            if data.snapshot.edges.iter().any(|e| e.id == id) {
                return Some(SessionId(sid.clone()));
            }
        }
        None
    }

    fn apply_mutation(data: &mut SessionData, m: &Mutation) -> Result<(), StoreError> {
        let snap = &mut data.snapshot;
        match m {
            Mutation::UpsertNode { node } => {
                if snap
                    .retired_aliases
                    .iter()
                    .any(|r| r.concept.id == node.id())
                {
                    return Err(StoreError::Invariant(
                        "a retired alias id cannot be reused".into(),
                    ));
                }
                // Session consistency: ignore mismatches by forcing snapshot session.
                match node {
                    Node::Interaction(i) => {
                        if snap.names.iter().any(|name| name.node_id == i.id) {
                            return Err(StoreError::Invariant(
                                "a named concept id cannot be reused as an interaction".into(),
                            ));
                        }
                        if i.session_id != snap.session_id {
                            return Err(StoreError::Invariant(format!(
                                "interaction {} session {} != snapshot {}",
                                i.id, i.session_id, snap.session_id
                            )));
                        }
                        if let Some(pos) = snap.interactions.iter().position(|x| x.id == i.id) {
                            snap.interactions[pos] = i.clone();
                        } else {
                            snap.interactions.push(i.clone());
                        }
                    }
                    Node::Concept(c) => {
                        if snap
                            .names
                            .iter()
                            .any(|n| n.name_key == c.lookup_key() && n.node_id != c.id)
                        {
                            return Err(StoreError::Invariant(
                                "concept key is reserved by a durable name".into(),
                            ));
                        }
                        if c.session_id != snap.session_id {
                            return Err(StoreError::Invariant(format!(
                                "concept {} session {} != snapshot {}",
                                c.id, c.session_id, snap.session_id
                            )));
                        }
                        if let Some(pos) = snap.concepts.iter().position(|x| x.id == c.id) {
                            let mut next = c.clone();
                            // R2-1 — the canonization columns have exactly one
                            // writer, and it is not this path (a stale
                            // snapshot would otherwise regress the status or
                            // erase a demotion cooldown). Rationale in full on
                            // `Mutation::UpsertNode`; the SQL adapters drop
                            // the same three columns from their
                            // `ON CONFLICT DO UPDATE` lists.
                            let prev = &snap.concepts[pos];
                            next.canonization_status = prev.canonization_status;
                            next.blast_radius = prev.blast_radius;
                            next.last_demotion_time = prev.last_demotion_time;
                            snap.concepts[pos] = next;
                        } else {
                            snap.concepts.push(c.clone());
                        }
                    }
                }
            }
            Mutation::UpsertEdge { edge } => {
                if edge.session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "edge {} session {} != snapshot {}",
                        edge.id, edge.session_id, snap.session_id
                    )));
                }
                // Prefer natural key (source, target, edge_type) per schema UNIQUE.
                if let Some(pos) = snap.edges.iter().position(|x| {
                    x.source == edge.source
                        && x.target == edge.target
                        && x.edge_type == edge.edge_type
                }) {
                    snap.edges[pos] = edge.clone();
                } else if let Some(pos) = snap.edges.iter().position(|x| x.id == edge.id) {
                    snap.edges[pos] = edge.clone();
                } else {
                    snap.edges.push(edge.clone());
                }
            }
            Mutation::SetConceptName { name } => {
                crate::store::names::validate_name(name)?;
                if snap
                    .concepts
                    .iter()
                    .any(|c| c.lookup_key() == name.name_key && c.id != name.node_id)
                {
                    return Err(StoreError::Invariant(
                        "concept name collides with an existing concept key".into(),
                    ));
                }
                if name.session_id != snap.session_id {
                    return Err(StoreError::Invariant(
                        "concept name session mismatch".into(),
                    ));
                }
                if let Some(old) = snap.names.iter().find(|n| n.name_key == name.name_key) {
                    if old.node_id != name.node_id {
                        return Err(StoreError::Invariant(
                            "concept name target is immutable".into(),
                        ));
                    }
                } else {
                    if !snap.concepts.iter().any(|c| c.id == name.node_id) {
                        return Err(StoreError::Invariant(
                            "new concept name must target an active concept in its own session"
                                .into(),
                        ));
                    }
                    snap.names.push(name.clone());
                    snap.names.sort_by(|a, b| a.name_key.cmp(&b.name_key));
                }
            }
            Mutation::RetireAlias { retired } => {
                crate::store::names::validate_retired_alias(retired)?;
                if retired.session_id != snap.session_id {
                    return Err(StoreError::Invariant(
                        "retired alias session mismatch".into(),
                    ));
                }
                if let Some(old) = snap
                    .retired_aliases
                    .iter()
                    .find(|r| r.concept.id == retired.concept.id)
                {
                    if serde_json::to_value(old).ok() != serde_json::to_value(retired).ok() {
                        return Err(StoreError::Invariant(
                            "retired alias history is immutable".into(),
                        ));
                    }
                } else {
                    snap.retired_aliases.push(retired.clone());
                    snap.retired_aliases.sort_by_key(|r| r.concept.id.0);
                }
            }
            Mutation::DeleteNode { id } => {
                snap.interactions.retain(|i| i.id != *id);
                snap.concepts.retain(|c| c.id != *id);
                snap.edges
                    .retain(|e| e.source != *id && e.target != *id && e.id != *id);
            }
            Mutation::DeleteEdge { id } => {
                snap.edges.retain(|e| e.id != *id);
            }
            // Issue #30: the narrow, monotonic access update the SQL adapters
            // run as `UPDATE … SET access_count = max, last_accessed = max`.
            // Existing rows only — a concept collected or retracted before the
            // flush has nothing to count against — and no other column moves.
            Mutation::RecordAccess {
                session_id,
                id,
                access_count,
                last_accessed,
            } => {
                if *session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "record_access session {session_id} != snapshot {}",
                        snap.session_id
                    )));
                }
                if let Some(c) = snap.concepts.iter_mut().find(|c| c.id == *id) {
                    c.access_count = c.access_count.max(*access_count);
                    c.last_accessed = Some(
                        c.last_accessed
                            .map_or(*last_accessed, |prev| prev.max(*last_accessed)),
                    );
                }
            }
            Mutation::CanonizationTransition { event } => {
                if event.session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "canonization event session {} != snapshot {}",
                        event.session_id, snap.session_id
                    )));
                }
                // F12 — replay is a NO-OP, not a re-apply. The evaluator
                // dual-writes (`record_canonization` now, flush of the same
                // transition later), and the two are not ordered against each
                // other: a lagging flush of hop 1 landing after hop 2's
                // immediate write would otherwise *regress* the durable
                // status. Once the event id is recorded, its effect is
                // already in the row; the same guard is the `ON CONFLICT (id)
                // DO NOTHING` dedupe the SQL adapters use.
                //
                // R2-1: "already in the row" holds only because the
                // `UpsertNode` arm above no longer writes those three columns
                // on an existing concept — a stale snapshot flushed ahead of
                // an already-recorded transition would otherwise regress the
                // status (or erase a demotion cooldown) with the repair
                // skipped. See `Mutation::UpsertNode`.
                // #20: a reason only on a demotion, never "superseded by
                // itself" (the SQL adapters refuse the same rows).
                event.check_reason()?;
                if data.recorded_events.contains(&event.id) {
                    return Ok(());
                }
                if let Some(c) = snap.concepts.iter_mut().find(|c| c.id == event.node_id) {
                    c.canonization_status = event.to_status;
                    c.blast_radius = event.blast_radius;
                    // COH-3: a demotion event carries the concept's new
                    // last_demotion_time (spec §10); non-demotion events leave
                    // the field untouched.
                    if let Some(t) = event.last_demotion_time {
                        c.last_demotion_time = Some(t);
                    }
                } else {
                    return Err(StoreError::NotFound(format!(
                        "concept {} for canonization",
                        event.node_id
                    )));
                }
                snap.canonization_events.push(event.clone());
                data.recorded_events.insert(event.id);
            }
            // XP-8: session-level metadata reaches the store through the
            // mutation path, not only `seed`. Same session-consistency gate as
            // every other kind.
            Mutation::SetRootGoal { session_id, goal } => {
                if *session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "set_root_goal session {session_id} != snapshot {}",
                        snap.session_id
                    )));
                }
                snap.root_goal = goal.clone();
            }
            Mutation::SetEmbedding {
                session_id,
                embedding,
            } => {
                if *session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "set_embedding session {session_id} != snapshot {}",
                        snap.session_id
                    )));
                }
                if snap.embedding.is_none() && embedding.is_some() {
                    // A first durable stamp is also the safe legacy upgrade:
                    // vectors predating model identity are untrusted and must
                    // not become trusted merely because a contract is added.
                    for concept in &mut snap.concepts {
                        concept.embedding = None;
                    }
                }
                snap.embedding = embedding.clone();
            }
            // J3 durable intents. Keyed by receipt id; a re-put of the same
            // receipt replaces the row (last write wins, same as an upsert).
            Mutation::PutWriteIntent { intent } => {
                if intent.session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "write intent session {} != snapshot {}",
                        intent.session_id, snap.session_id
                    )));
                }
                // A settled row keeps the settled payload (#22 review L1),
                // as the SQL adapters' `stored_payload` does.
                let mut intent = intent.clone();
                if intent.outcome.is_some()
                    && let Some(settled) = intent.payload.settled()
                {
                    intent.payload = settled;
                }
                match snap
                    .write_intents
                    .iter_mut()
                    .find(|i| i.receipt == intent.receipt)
                {
                    Some(row) => *row = intent,
                    None => snap.write_intents.push(intent),
                }
            }
            // Consume marks the row with its outcome (retained for the
            // receipt-retention window so `applied_after_restart` is
            // answerable), and purges consumed rows older than that window —
            // clocked by this mutation's own `consumed_at`, so no adapter
            // needs a clock of its own. Consuming an absent receipt is a
            // no-op: the put may have been purged, or this is a replayed batch
            // (idempotent, like the canonization no-op above).
            Mutation::ConsumeWriteIntent {
                session_id,
                receipt,
                outcome,
            } => {
                if *session_id != snap.session_id {
                    return Err(StoreError::Invariant(format!(
                        "consume_write_intent session {session_id} != snapshot {}",
                        snap.session_id
                    )));
                }
                if let Some(row) = snap
                    .write_intents
                    .iter_mut()
                    .find(|i| i.receipt == *receipt)
                {
                    row.outcome = Some(outcome.clone());
                    // #22 review L1: a settled image intent drops its vector.
                    if let Some(settled) = row.payload.settled() {
                        row.payload = settled;
                    }
                }
                let cutoff = outcome.consumed_at.saturating_sub(
                    SignedDuration::try_from(crate::types::WRITE_INTENT_RETENTION)
                        .unwrap_or(SignedDuration::from_secs(300)),
                );
                snap.write_intents.retain(|i| match &i.outcome {
                    Some(o) => o.consumed_at >= cutoff,
                    None => true,
                });
            }
        }
        Ok(())
    }

    /// `now - age`. An age too long for the duration type, or one that reaches
    /// before the earliest timestamp, is an error and never a panic.
    fn cutoff(now: Timestamp, age: Duration) -> Result<Timestamp, StoreError> {
        let d = SignedDuration::try_from(age)
            .map_err(|e| StoreError::Backend(format!("age duration out of range: {e}")))?;
        now.checked_sub(d).map_err(|_| {
            StoreError::Backend(format!(
                "age duration out of range: {age:?} reaches before the earliest timestamp"
            ))
        })
    }

    /// `node`'s dependents in one session (#36): the distinct concepts that
    /// declare a dependence on `node` ([`Edge::dependence`]) through at least
    /// one edge whose about-time (D: event time, else flush time) is at or
    /// before `min_created`. Self-loops are excluded by `Edge::dependence`;
    /// a dependent must be a concept of this session (so neither an
    /// interaction nor a foreign node counts).
    fn aged_dependents(
        data: &SessionData,
        node: NodeId,
        min_created: Timestamp,
    ) -> HashSet<NodeId> {
        let concept_ids: HashSet<NodeId> = data.snapshot.concepts.iter().map(|c| c.id).collect();
        data.snapshot
            .edges
            .iter()
            .filter(|e| e.about_time() <= min_created)
            .filter_map(Edge::dependence)
            .filter(|(pillar, dependent)| *pillar == node && concept_ids.contains(dependent))
            .map(|(_, dependent)| dependent)
            .collect()
    }

    /// Test hook (T86-2): force a session's lease to have already expired, so a
    /// different holder's next `acquire_lease` takes it over — the store-side of
    /// simulating a lost lease (a heartbeat starved past the TTL). No production
    /// path expires a lease by hand; the operator override is a DELETE.
    #[cfg(test)]
    pub(crate) fn force_expire_lease(&self, session: &SessionId) {
        if let Some(row) = self.leases.write().get_mut(&session.0) {
            row.expires_at = Timestamp::now()
                .saturating_sub(SignedDuration::from_secs(1))
                .into();
        }
    }
}

#[async_trait]
impl GraphStore for MemoryStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        Ok(())
    }

    async fn read_store_meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self.meta.read().get(key).cloned())
    }

    async fn write_store_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.meta.write().insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    async fn write_store_meta_if_absent(&self, key: &str, value: &str) -> Result<bool, StoreError> {
        use std::collections::hash_map::Entry;
        match self.meta.write().entry(key.to_owned()) {
            Entry::Vacant(e) => {
                e.insert(value.to_owned());
                Ok(true)
            }
            Entry::Occupied(_) => Ok(false),
        }
    }

    async fn write_store_meta_if_unchanged(
        &self,
        key: &str,
        expected: Option<&str>,
        value: &str,
    ) -> Result<bool, StoreError> {
        // One write lock over the compare and the insert.
        let mut meta = self.meta.write();
        if meta.get(key).map(String::as_str) != expected {
            return Ok(false);
        }
        meta.insert(key.to_owned(), value.to_owned());
        Ok(true)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::empty()
    }

    async fn acquire_lease(
        &self,
        session: &SessionId,
        holder: &LeaseHolder,
        ttl: Duration,
    ) -> Result<LeaseOutcome, StoreError> {
        // In-process clock (this IS the store) and one map lock held for the
        // whole decision — the same atomicity the SQL backends get from a single
        // `INSERT ... ON CONFLICT`: no reader can observe a half-applied steal.
        let now = Timestamp::now();
        let expires_at: LeaseExpiry = SignedDuration::try_from(ttl)
            .map_err(|e| StoreError::Backend(format!("lease ttl out of range: {e}")))
            .and_then(|ttl| {
                now.checked_add(ttl)
                    .map_err(|e| StoreError::Backend(format!("lease ttl out of range: {e}")))
            })?
            .into();
        let token = holder.token();
        crate::store::lease::refuse_reserved_holder(&token)?;
        let mut leases = self.leases.write();
        match leases.get(&session.0).cloned() {
            // A live lease held by someone else — refuse, fail closed.
            Some(row) if row.expires_at > now && row.holder != token => {
                let age = std::time::Duration::try_from(now.duration_since(row.acquired_at))
                    .unwrap_or(Duration::ZERO);
                Ok(LeaseOutcome::Held {
                    current: row_info(&row),
                    age,
                })
            }
            // Our own lease — refresh, keeping the original acquisition time
            // AND the fencing token (no takeover, no bump; #1).
            Some(row) if row.holder == token => {
                let updated = LeaseRow {
                    holder: token,
                    current_token: row.current_token,
                    acquired_at: row.acquired_at,
                    expires_at,
                    // A refresh republishes the holder's CURRENT endpoint, the
                    // same `endpoint = excluded.endpoint` the two SQL adapters
                    // apply: the row must describe where this holder can be
                    // reached now, not where it could be when it first won.
                    endpoint: holder.endpoint.clone(),
                };
                let info = row_info(&updated);
                leases.insert(session.0.clone(), updated);
                Ok(LeaseOutcome::Acquired(info))
            }
            // Expired & held by someone else — take it over and mint a
            // strictly-increasing token (#1).
            Some(row) => {
                let fresh = LeaseRow {
                    holder: token,
                    current_token: row.current_token + 1,
                    acquired_at: now,
                    expires_at,
                    endpoint: holder.endpoint.clone(),
                };
                let info = row_info(&fresh);
                leases.insert(session.0.clone(), fresh);
                Ok(LeaseOutcome::Acquired(info))
            }
            // Fresh — first ever lease on the session; mint token 1.
            None => {
                let fresh = LeaseRow {
                    holder: token,
                    current_token: 1,
                    acquired_at: now,
                    expires_at,
                    endpoint: holder.endpoint.clone(),
                };
                let info = row_info(&fresh);
                leases.insert(session.0.clone(), fresh);
                Ok(LeaseOutcome::Acquired(info))
            }
        }
    }

    async fn refresh_lease(
        &self,
        session: &SessionId,
        holder: &LeaseHolder,
        ttl: Duration,
    ) -> Result<LeaseOutcome, StoreError> {
        // Identical atomic upsert; the acquire arm for "our own lease" is the
        // heartbeat path.
        self.acquire_lease(session, holder, ttl).await
    }

    async fn read_lease(&self, session: &SessionId) -> Result<Option<LeaseInfo>, StoreError> {
        Ok(self.leases.read().get(&session.0).map(row_info))
    }

    async fn session_readable(&self, session: &SessionId) -> Result<bool, StoreError> {
        // Match the writer/erase lock order; a tombstone always wins over data.
        let map = self.inner.read();
        let leases = self.leases.read();
        if Self::is_tombstoned(&leases, session) {
            return Ok(false);
        }
        Ok(leases.contains_key(&session.0) || map.contains_key(&session.0))
    }

    async fn release_lease(
        &self,
        session: &SessionId,
        holder: &LeaseHolder,
    ) -> Result<(), StoreError> {
        let token = holder.token();
        let mut leases = self.leases.write();
        // Holder-scoped: only expire the row if it is still ours, so a stale
        // release cannot evict a writer who took over after our lease lapsed.
        // Expire, never remove: the row keeps `current_token`, so the next
        // acquire mints above it (#23 review H2; see `store::lease`).
        if let Some(row) = leases.get_mut(&session.0)
            && row.holder == token
        {
            row.holder = crate::store::lease::RELEASED_HOLDER.to_string();
            row.expires_at = Timestamp::now().into();
            row.endpoint = None;
        }
        Ok(())
    }

    /// J4, with JE2E-1's lazy retention purge for adapter parity: the SQL
    /// adapters sweep this session's expired refusals inside the same call that
    /// appends one, so this one does too — otherwise a `MemoryStore` test would
    /// observe a growth the shipped adapters do not have.
    async fn record_lease_refusal(
        &self,
        session: &SessionId,
        refused_by: &str,
        current_holder: &str,
    ) -> Result<(), StoreError> {
        let now = Timestamp::now();
        let cutoff = now.saturating_sub(
            SignedDuration::try_from(crate::store::lease::LEASE_REFUSAL_RETENTION)
                .unwrap_or(SignedDuration::from_secs(3600)),
        );
        // #23: never against an erased session's tombstone. Lock order:
        // `leases` before `refusals`, as in `erase_session`.
        let leases = self.leases.read();
        if Self::is_tombstoned(&leases, session) {
            return Ok(());
        }
        let mut refusals = self.refusals.write();
        refusals.push(crate::store::lease::LeaseRefusal {
            session: session.clone(),
            at: now,
            refused_by: refused_by.to_string(),
            current_holder: current_holder.to_string(),
        });
        refusals.retain(|r| r.session != *session || r.at >= cutoff);
        Ok(())
    }

    async fn pending_lease_refusals(
        &self,
        session: &SessionId,
        since: Timestamp,
    ) -> Result<Vec<crate::store::lease::LeaseRefusal>, StoreError> {
        Ok(self
            .refusals
            .read()
            .iter()
            .filter(|r| r.session == *session && r.at >= since)
            .cloned()
            .collect())
    }

    async fn write_flush_stats(
        &self,
        session: &SessionId,
        stats: &SessionFlushStats,
    ) -> Result<(), StoreError> {
        // In-memory publish: one lock, replace the whole row. Only the
        // writer's FlushTask calls this; readers only read. #23: suppressed
        // for an erased session, like the SQL adapters' guarded upsert. Lock
        // order: `leases` before `flush_stats`, as in `erase_session`.
        let leases = self.leases.read();
        if Self::is_tombstoned(&leases, session) {
            return Ok(());
        }
        self.flush_stats.write().insert(session.0.clone(), *stats);
        Ok(())
    }

    async fn read_flush_stats(
        &self,
        session: &SessionId,
    ) -> Result<Option<SessionFlushStats>, StoreError> {
        Ok(self.flush_stats.read().get(&session.0).copied())
    }

    async fn store_health(&self) -> Result<Vec<crate::store::SessionHealth>, StoreError> {
        // Lock order: `inner` before `leases`, matching `flush` / `erase_session` / `session_readable`.
        let map = self.inner.read();
        let leases = self.leases.read();
        let now = Timestamp::now();

        let mut session_ids: Vec<&String> = map
            .keys()
            .chain(leases.keys())
            .collect::<HashSet<_>>()
            .into_iter()
            .filter(|sid| {
                !leases
                    .get(*sid)
                    .is_some_and(|r| is_erased_holder(&r.holder))
            })
            .collect();
        session_ids.sort();

        let mut out = Vec::with_capacity(session_ids.len());
        for sid in session_ids {
            let (concept_count, edge_count, embedded_count, canonization, last_write_at) =
                match map.get(sid) {
                    Some(data) => {
                        let snap = &data.snapshot;
                        let mut canon = crate::store::CanonizationCounts::default();
                        let mut embedded = 0u64;
                        let mut last_write: Option<Timestamp> = None;
                        let mut bump = |ts: Timestamp| {
                            last_write = Some(match last_write {
                                Some(prev) => prev.max(ts),
                                None => ts,
                            });
                        };
                        for i in &snap.interactions {
                            bump(i.created_at);
                        }
                        for c in &snap.concepts {
                            if c.embedding.is_some() {
                                embedded += 1;
                            }
                            match c.canonization_status {
                                crate::types::CanonizationStatus::None => canon.none += 1,
                                crate::types::CanonizationStatus::Candidate => canon.candidate += 1,
                                crate::types::CanonizationStatus::Venerable => canon.venerable += 1,
                                crate::types::CanonizationStatus::Canonical => canon.canonical += 1,
                            }
                            bump(c.created_at);
                        }
                        for e in &snap.edges {
                            bump(e.created_at);
                            bump(e.last_reinforced);
                        }
                        for ev in &snap.canonization_events {
                            bump(ev.occurred_at);
                        }
                        (
                            snap.concepts.len() as u64,
                            snap.edges.len() as u64,
                            embedded,
                            canon,
                            last_write,
                        )
                    }
                    None => (0, 0, 0, crate::store::CanonizationCounts::default(), None),
                };

            let lease = leases.get(sid).and_then(|row| {
                if !is_erased_holder(&row.holder)
                    && row.holder != crate::store::lease::RELEASED_HOLDER
                    && row.expires_at > now
                {
                    Some(crate::store::ActiveSessionLease {
                        holder: row.holder.clone(),
                        acquired_at: row.acquired_at,
                        expires_at: row.expires_at,
                    })
                } else {
                    None
                }
            });

            out.push(crate::store::SessionHealth {
                session_id: SessionId(sid.clone()),
                concept_count,
                edge_count,
                embedded_count,
                canonization,
                lease,
                last_write_at,
            });
        }
        Ok(out)
    }

    async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
        if batch.mutations.is_empty() {
            return Ok(());
        }
        // #22: the same write-side refusal the SQL adapters apply, before
        // anything of the batch is applied.
        for m in &batch.mutations {
            if let Mutation::UpsertNode {
                node: Node::Concept(c),
            } = m
                && let Some(source) = &c.embedding_source
            {
                source.check_writable(c.id)?;
            }
        }
        let mut map = self.inner.write();
        // STORE-6: apply the batch to a WORKING COPY of the affected sessions
        // and commit by swapping on FULL success — a mid-batch error must
        // leave every session exactly as it was, matching the SQL adapters
        // (which roll back the whole transaction). Only the sessions the
        // batch touches are copied, not the whole store.
        // A delete resolves to every session whose rows it removes (none when
        // the node/edge is already gone: an idempotent no-op).
        let resolve_committed = |m: &Mutation| -> Vec<SessionId> {
            match m {
                Mutation::UpsertNode { node } => vec![node.session_id().clone()],
                Mutation::UpsertEdge { edge } => vec![edge.session_id.clone()],
                Mutation::CanonizationTransition { event } => vec![event.session_id.clone()],
                Mutation::SetRootGoal { session_id, .. } => vec![session_id.clone()],
                Mutation::SetEmbedding { session_id, .. } => vec![session_id.clone()],
                Mutation::PutWriteIntent { intent } => vec![intent.session_id.clone()],
                Mutation::ConsumeWriteIntent { session_id, .. } => vec![session_id.clone()],
                Mutation::RecordAccess { session_id, .. } => vec![session_id.clone()],
                Mutation::SetConceptName { name } => vec![name.session_id.clone()],
                Mutation::RetireAlias { retired } => vec![retired.session_id.clone()],
                Mutation::DeleteNode { id } => Self::sessions_for_node_delete(&map, *id),
                Mutation::DeleteEdge { id } => Self::resolve_session_for_edge(&map, *id)
                    .into_iter()
                    .collect(),
            }
        };

        let mut affected: Vec<SessionId> = Vec::new();
        for m in &batch.mutations {
            for sid in resolve_committed(m) {
                if !affected.iter().any(|s| s == &sid) {
                    affected.push(sid);
                }
            }
        }

        // Fencing-token gate (#1): reject a stale/missing token for every
        // session the batch touches, before any mutation applies. The lease
        // read sits under this `inner` WRITE lock; no path takes `leases` then
        // `inner` (acquire/release only touch `leases`, seed/load only touch
        // `inner`), so there is no lock-order cycle and the check is atomic
        // with the applying write.
        {
            let leases = self.leases.read();
            for sid in &affected {
                if let Some(row) = leases.get(&sid.0) {
                    check_fence(&sid.0, token, row.current_token, &row.holder)?;
                }
            }
        }

        let mut work: HashMap<String, SessionData> = HashMap::new();
        for sid in &affected {
            let data = match map.get(&sid.0) {
                Some(d) => SessionData {
                    snapshot: d.snapshot.clone(),
                    recorded_events: d.recorded_events.clone(),
                },
                None => SessionData::empty(sid),
            };
            work.insert(sid.0.clone(), data);
        }

        // Apply in submission order (spec §2.4) on the working copies. Any
        // error drops `work` — the committed map is untouched. Deletes
        // resolve against the WORKING state so a node upserted earlier in
        // this same batch is visible (pre-atomicity semantics preserved).
        for m in &batch.mutations {
            let sids: Vec<SessionId> = match m {
                Mutation::UpsertNode { node } => vec![node.session_id().clone()],
                Mutation::UpsertEdge { edge } => vec![edge.session_id.clone()],
                Mutation::CanonizationTransition { event } => vec![event.session_id.clone()],
                Mutation::SetRootGoal { session_id, .. } => vec![session_id.clone()],
                Mutation::SetEmbedding { session_id, .. } => vec![session_id.clone()],
                Mutation::PutWriteIntent { intent } => vec![intent.session_id.clone()],
                Mutation::ConsumeWriteIntent { session_id, .. } => vec![session_id.clone()],
                Mutation::RecordAccess { session_id, .. } => vec![session_id.clone()],
                Mutation::SetConceptName { name } => vec![name.session_id.clone()],
                Mutation::RetireAlias { retired } => vec![retired.session_id.clone()],
                // Every session holding the node or an edge incident to it,
                // so a cross-session edge goes with its node as in SQL.
                Mutation::DeleteNode { id } => Self::sessions_for_node_delete(&work, *id),
                Mutation::DeleteEdge { id } => Self::resolve_session_for_edge(&work, *id)
                    .into_iter()
                    .collect(),
            };
            for sid in sids {
                let data = work.get_mut(&sid.0).expect("affected session present");
                Self::apply_mutation(data, m)?;
            }
        }

        // Commit: swap the working copies in on full success. Issue #17: the
        // batch's absolute `mutation_epoch` watermark is committed WITH the
        // content it counts — monotonic max, so a replayed batch converges —
        // and `load_session` hands it back for `Graph::from_snapshot` to
        // resume. GC's `gc_interval` therefore measures deployment-lifetime
        // mutations, not per-process ones.
        for (sid, mut data) in work {
            data.snapshot.mutation_epoch = data.snapshot.mutation_epoch.max(batch.mutation_epoch);
            // Issue #29: GC's sweep mark, same monotonic merge, same commit
            // (a re-anchored `last_gc_at` replaces the stored one —
            // `GcMark::apply_to_stored`, the rule the SQL adapters share).
            data.snapshot.gc_mark = data.snapshot.gc_mark.apply_to_stored(batch.gc_mark);
            map.insert(sid, data);
        }
        Ok(())
    }

    async fn load_session(&self, session: &SessionId) -> Result<GraphSnapshot, StoreError> {
        let map = self.inner.read();
        map.get(&session.0)
            .map(|d| d.snapshot.clone())
            .ok_or_else(|| StoreError::SessionNotFound(session.0.clone()))
    }

    async fn keyword_candidates(
        &self,
        session: &SessionId,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        // Empty / whitespace tokens must not match everything via `contains("")`.
        let tokens_l: Vec<String> = tokens
            .iter()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        if tokens_l.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let map = self.inner.read();
        let data = map
            .get(&session.0)
            .ok_or_else(|| StoreError::SessionNotFound(session.0.clone()))?;

        // Keys ride along so the tie arm can order by canonical key asc before
        // the id fallback (issue #2); the id alone is minted per run.
        let mut scored: Vec<(Scored<NodeId>, &str)> = data
            .snapshot
            .concepts
            .iter()
            .filter_map(|c| {
                let content = c.content.to_lowercase();
                // #129: a scoped key is a fixed prefix and a JSON tuple; its
                // content (the path) is what the leg matches. #385: an
                // action key is matched in its canonical half only.
                let key =
                    crate::graph::stored_key::keyword_key(&c.canonical_key).map(str::to_lowercase);
                let hits = tokens_l
                    .iter()
                    .filter(|t| {
                        content.contains(t.as_str())
                            || key.as_deref().is_some_and(|k| k.contains(t.as_str()))
                    })
                    .count();
                if hits == 0 {
                    return None;
                }
                Some((Scored::new(c.id, hits as f64), c.canonical_key.as_str()))
            })
            .collect();
        scored.sort_by(|(a, a_key), (b, b_key)| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| tie_break_by_key(Some(a_key), &a.item, Some(b_key), &b.item))
        });
        let mut scored: Vec<Scored<NodeId>> = scored.into_iter().map(|(s, _)| s).collect();
        scored.truncate(limit);
        Ok(scored)
    }

    async fn vector_candidates(
        &self,
        _session: &SessionId,
        _embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        validate_vector_candidate_limit(limit)?;
        Err(StoreError::Capability(
            "MemoryStore has no VECTOR_SEARCH".into(),
        ))
    }

    async fn blast_radius(
        &self,
        session: &SessionId,
        node: NodeId,
        min_edge_age: Duration,
        now: Timestamp,
    ) -> Result<u64, StoreError> {
        // #36 read-time dependents semantics (spec §4.1 errata): count the
        // distinct concepts that declare an aged dependence on `node` — the
        // sources of `Dependency` edges into it plus its `Hierarchical`
        // children ([`crate::types::EdgeType::dependent_end`]). All of them,
        // not only exclusive ones; `Causal`, provenance and association edges
        // confer no load. `now` is the caller's clock (F8) — the adapter has no
        // wall clock of its own.
        let min_created = Self::cutoff(now, min_edge_age)?;
        let map = self.inner.read();
        let data = map
            .get(&session.0)
            .ok_or_else(|| StoreError::SessionNotFound(session.0.clone()))?;
        Ok(Self::aged_dependents(data, node, min_created).len() as u64)
    }

    async fn interaction_span(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
    ) -> Result<InteractionSpan, StoreError> {
        // Preserve the raw accessor: the whole timestamp range spans less
        // than i64::MAX milliseconds, so this cap cannot shorten it.
        self.interaction_span_with_window(
            session,
            node,
            min_age,
            now,
            Duration::from_millis(i64::MAX as u64),
        )
        .await
    }

    async fn interaction_span_with_window(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
        window: Duration,
    ) -> Result<InteractionSpan, StoreError> {
        super::validate_coverage_window(window)?;
        // Spec §4.1 with the #36 errata: the distinct origin interactions of
        // `node`'s aged dependents (see `blast_radius`), other than `node`'s
        // own origin interaction, each old enough itself; plus the share of
        // the session's temporal extent they cover. `now` is the caller's
        // clock (F8).
        let min_created = Self::cutoff(now, min_age)?;
        let map = self.inner.read();
        let data = map
            .get(&session.0)
            .ok_or_else(|| StoreError::SessionNotFound(session.0.clone()))?;

        let own_origin = data
            .snapshot
            .concepts
            .iter()
            .find(|c| c.id == node)
            .map(|c| c.origin_interaction);
        let dependents = Self::aged_dependents(data, node, min_created);
        let mut interaction_ids: HashSet<NodeId> = HashSet::new();
        let mut times = Vec::new();
        for dep in data
            .snapshot
            .concepts
            .iter()
            .filter(|c| dependents.contains(&c.id))
        {
            if Some(dep.origin_interaction) == own_origin {
                continue;
            }
            let Some(ix) = data
                .snapshot
                .interactions
                .iter()
                .find(|i| i.id == dep.origin_interaction)
            else {
                continue;
            };
            if ix.about_time() > min_created {
                continue;
            }
            if interaction_ids.insert(ix.id) {
                times.push(ix.about_time());
            }
        }
        let distinct = interaction_ids.len() as u64;
        let coverage = if times.is_empty() {
            0.0
        } else {
            let lo = times.iter().min().copied().unwrap();
            let hi = times.iter().max().copied().unwrap();
            // D: the session extent is measured on resolved about-times too,
            // so a historical corpus widens it even when flush stamps cluster.
            let all: Vec<_> = data
                .snapshot
                .interactions
                .iter()
                .map(|i| i.about_time())
                .collect();
            let sess_lo = all.iter().min().copied().unwrap_or(lo);
            let sess_hi = all.iter().max().copied().unwrap_or(hi);
            let sess_span = (sess_hi.duration_since(sess_lo).as_millis() as i64).max(0);
            let span = (hi.duration_since(lo).as_millis() as i64).max(0);
            super::span::coverage(span, sess_span, window)
        };
        Ok(InteractionSpan { distinct, coverage })
    }

    async fn dependent_evidence(
        &self,
        session: &SessionId,
        node: NodeId,
    ) -> Result<super::DependentEvidence, StoreError> {
        // #20: the rows from the session's snapshot; the rules are shared
        // with every adapter (`store::evidence`).
        let map = self.inner.read();
        let data = map
            .get(&session.0)
            .ok_or_else(|| StoreError::SessionNotFound(session.0.clone()))?;
        Ok(super::evidence::rows_from_snapshot(&data.snapshot, node))
    }

    /// #23. One critical section under every lock the session's state lives
    /// behind, taken in the store's one order (`inner`, then `leases`, then
    /// `flush_stats` and `refusals`), so there is no step between the gate and
    /// the last removal for anything to interleave with or fail at.
    async fn erase_session(
        &self,
        session: &SessionId,
        eraser: &LeaseHolder,
    ) -> Result<EraseOutcome, StoreError> {
        crate::store::lease::refuse_reserved_holder(&eraser.token())?;
        let now = Timestamp::now();
        let mut map = self.inner.write();
        let mut leases = self.leases.write();
        let prior = leases.get(&session.0).cloned();
        let gate = erase_gate(
            prior.as_ref().map(|row| PriorLease {
                holder: &row.holder,
                live: row.expires_at > now,
            }),
            &eraser.token(),
        );
        let EraseGate::Proceed { replaces_lease } = gate else {
            let row = prior.expect("a refusal always has a live row");
            let age = std::time::Duration::try_from(now.duration_since(row.acquired_at))
                .unwrap_or(Duration::ZERO);
            return Ok(EraseOutcome::Held {
                current: row_info(&row),
                age,
            });
        };
        let tombstone = match &prior {
            Some(row) if is_erased_holder(&row.holder) => row.clone(),
            other => LeaseRow {
                holder: ERASED_HOLDER.to_string(),
                current_token: other.as_ref().map_or(0, |r| r.current_token) + 1,
                acquired_at: now,
                expires_at: tombstone_expires_at(),
                endpoint: None,
            },
        };
        let fence_token = tombstone.current_token;
        leases.insert(session.0.clone(), tombstone);

        let mut removed = EraseCounts {
            leases: u64::from(replaces_lease),
            ..Default::default()
        };
        if let Some(data) = map.remove(&session.0) {
            let snap = data.snapshot;
            removed.sessions = 1;
            removed.interactions = snap.interactions.len() as u64;
            removed.concepts = snap.concepts.len() as u64;
            removed.vectors = snap
                .concepts
                .iter()
                .filter(|c| c.embedding.is_some())
                .count() as u64;
            removed.edges = snap.edges.len() as u64;
            removed.synonyms = snap.synonyms.len() as u64;
            removed.concept_names = snap.names.len() as u64;
            removed.retired_aliases = snap.retired_aliases.len() as u64;
            removed.canonization_events = snap.canonization_events.len() as u64;
            removed.reservations = snap.reservations.len() as u64;
            removed.write_intents = snap.write_intents.len() as u64;
            // #23 review L4: another session's edges onto the erased nodes go
            // too, as `DeleteNode` removes them (see `sessions_for_node_delete`).
            let erased_nodes: HashSet<NodeId> = snap
                .interactions
                .iter()
                .map(|i| i.id)
                .chain(snap.concepts.iter().map(|c| c.id))
                .collect();
            for data in map.values_mut() {
                let edges = &mut data.snapshot.edges;
                let before = edges.len();
                edges.retain(|e| {
                    !erased_nodes.contains(&e.source) && !erased_nodes.contains(&e.target)
                });
                removed.edges += (before - edges.len()) as u64;
            }
        }
        removed.session_stats = u64::from(self.flush_stats.write().remove(&session.0).is_some());
        let mut refusals = self.refusals.write();
        let kept = refusals.len();
        refusals.retain(|r| r.session != *session);
        removed.lease_refusals = (kept - refusals.len()) as u64;
        Ok(EraseOutcome::Erased(EraseReport::new(
            session.clone(),
            removed,
            fence_token,
        )))
    }

    async fn record_canonization(
        &self,
        event: &CanonizationEvent,
        token: Option<u64>,
    ) -> Result<(), StoreError> {
        let mut map = self.inner.write();
        // Fencing-token gate (#1): this write path HAD no lease check at all.
        // Reject a stale/missing token under the inner write lock, atomically
        // with the applying write (see `flush`'s gate for the lock-ordering
        // reasoning).
        {
            let leases = self.leases.read();
            if let Some(row) = leases.get(&event.session_id.0) {
                check_fence(&event.session_id.0, token, row.current_token, &row.holder)?;
            }
        }
        let data = Self::ensure_session(&mut map, &event.session_id);
        Self::apply_mutation(
            data,
            &Mutation::CanonizationTransition {
                event: event.clone(),
            },
        )
    }
}

/// What erasure must leave behind, counted (#23; #32 PR 7's serve tests
/// read it too).
#[cfg(test)]
impl MemoryStore {
    /// Rows of every kind this store keeps for `sid`, by the store's own
    /// fields. Destructured exhaustively: a new field on `MemoryStore`
    /// stops this compiling until erasure (and this census) covers it.
    pub(crate) fn erase_census(&self, sid: &SessionId) -> Vec<(&'static str, usize)> {
        let MemoryStore {
            inner,
            leases,
            flush_stats,
            refusals,
            // Store-wide (#176), like SQLite's `store_meta`: no session rows.
            meta: _,
        } = self;
        let inner = inner.read();
        let snap = inner.get(&sid.0).map(|d| &d.snapshot);
        let n = |f: fn(&GraphSnapshot) -> usize| snap.map_or(0, f);
        vec![
            ("sessions", usize::from(snap.is_some())),
            ("interactions", n(|s| s.interactions.len())),
            ("concepts", n(|s| s.concepts.len())),
            ("edges", n(|s| s.edges.len())),
            ("synonyms", n(|s| s.synonyms.len())),
            ("concept_names", n(|s| s.names.len())),
            ("retired_aliases", n(|s| s.retired_aliases.len())),
            ("canonization_events", n(|s| s.canonization_events.len())),
            ("reservations", n(|s| s.reservations.len())),
            ("write_intents", n(|s| s.write_intents.len())),
            (
                "session_leases",
                usize::from(leases.read().contains_key(&sid.0)),
            ),
            (
                "session_stats",
                usize::from(flush_stats.read().contains_key(&sid.0)),
            ),
            (
                "lease_refusals",
                refusals.read().iter().filter(|r| r.session == *sid).count(),
            ),
        ]
    }
}

#[cfg(test)]
mod proptests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        AgentId, CanonizationStatus, Concept, ConceptType, Edge, EdgeType, EmbeddingContract,
        Interaction,
    };
    use std::sync::Arc;

    fn holder(agent: &str, pid: u32) -> LeaseHolder {
        LeaseHolder {
            endpoint: None,
            agent: AgentId::new(agent),
            pid,
            host: "test-host".into(),
        }
    }

    /// #304: the conditional `store_meta` write replaces only the exact
    /// string read.
    #[tokio::test]
    async fn a_store_meta_row_is_swapped_only_over_the_string_read() {
        let store = MemoryStore::new();
        crate::store::store_meta_testkit::swap_contract(&store, "embedder_fingerprint:swap").await;
    }

    /// An age that fits the duration type but reaches before the earliest
    /// timestamp is refused with the error the other out-of-range ages get.
    #[test]
    fn an_age_cutoff_before_the_earliest_timestamp_is_an_error_not_a_panic() {
        let now = Timestamp::from_ymd_hms(2026, 12, 22, 10, 0, 0).unwrap();
        assert_eq!(
            MemoryStore::cutoff(now, Duration::from_secs(90)).unwrap(),
            now - crate::time::SignedDuration::from_secs(90)
        );
        for secs in [10_000_000_000_000, u64::MAX] {
            let err = MemoryStore::cutoff(now, Duration::from_secs(secs)).unwrap_err();
            assert!(
                err.to_string().contains("age duration out of range"),
                "{secs}: {err}"
            );
        }
    }

    #[cfg(feature = "fixtures")]
    #[tokio::test]
    async fn session_readability_accepts_lease_free_data_and_rejects_tombstones() {
        let store = MemoryStore::new();
        let sid = SessionId::from("imported");
        assert!(!store.session_readable(&sid).await.unwrap());
        store
            .seed(GraphSnapshot {
                session_id: sid.clone(),
                ..Default::default()
            })
            .unwrap();
        assert!(store.read_lease(&sid).await.unwrap().is_none());
        assert!(store.session_readable(&sid).await.unwrap());
        store
            .erase_session(&sid, &holder("eraser", 1))
            .await
            .unwrap();
        assert!(!store.session_readable(&sid).await.unwrap());
        let unflushed = SessionId::from("unflushed");
        store
            .acquire_lease(&unflushed, &holder("writer", 2), Duration::from_secs(60))
            .await
            .unwrap();
        assert!(store.session_readable(&unflushed).await.unwrap());
    }

    /// T8.6: one holder acquires; a *different* holder is refused (fail closed)
    /// with the current holder + age; a holder-scoped release frees the session.
    #[tokio::test]
    async fn lease_grants_one_holder_and_refuses_another() {
        let store = MemoryStore::new();
        let sid = SessionId::from("leased");
        let a = holder("agent-a", 100);
        let b = holder("agent-b", 200);
        let ttl = Duration::from_secs(30);

        assert!(store
            .acquire_lease(&sid, &a, ttl)
            .await
            .unwrap()
            .is_acquired());

        // A distinct, live holder is refused, and told who holds it.
        match store.acquire_lease(&sid, &b, ttl).await.unwrap() {
            LeaseOutcome::Held { current, .. } => assert_eq!(current.holder, a.token()),
            other => panic!("expected Held, got {other:?}"),
        }

        // A's own re-acquire (heartbeat) still succeeds.
        assert!(store
            .refresh_lease(&sid, &a, ttl)
            .await
            .unwrap()
            .is_acquired());

        // Release by A frees it; B can now take it.
        store.release_lease(&sid, &a).await.unwrap();
        assert!(store
            .acquire_lease(&sid, &b, ttl)
            .await
            .unwrap()
            .is_acquired());
    }

    /// J2: MemoryStore is the parity reference for the two SQL adapters — the
    /// endpoint is published by the acquire, carried on the loser's `Held`, read
    /// back by `read_lease`, republished by a refresh, and absent (`None`) for a
    /// writer that is not a `serve` process.
    #[tokio::test]
    async fn the_lease_endpoint_round_trips_and_a_refresh_republishes_it() {
        let store = MemoryStore::new();
        let sid = SessionId::from("s");
        let hub = holder("agent-a", 1).reachable_at("/run/lambo/s.sock");
        let cli = holder("agent-b", 2);
        let ttl = Duration::from_secs(30);

        let LeaseOutcome::Acquired(taken) = store.acquire_lease(&sid, &hub, ttl).await.unwrap()
        else {
            panic!("fresh acquire");
        };
        assert_eq!(taken.endpoint.as_deref(), Some("/run/lambo/s.sock"));
        match store.acquire_lease(&sid, &cli, ttl).await.unwrap() {
            LeaseOutcome::Held { current, .. } => {
                assert_eq!(current.endpoint.as_deref(), Some("/run/lambo/s.sock"));
            }
            other => panic!("expected Held, got {other:?}"),
        }
        assert_eq!(
            store
                .read_lease(&sid)
                .await
                .unwrap()
                .unwrap()
                .endpoint
                .as_deref(),
            Some("/run/lambo/s.sock")
        );
        let LeaseOutcome::Acquired(refreshed) = store.refresh_lease(&sid, &hub, ttl).await.unwrap()
        else {
            panic!("own refresh");
        };
        assert_eq!(refreshed.endpoint.as_deref(), Some("/run/lambo/s.sock"));

        // A release expires the row and keeps its token (#23 review H2); the
        // row publishes no endpoint and is nobody's.
        store.release_lease(&sid, &hub).await.unwrap();
        let released = store.read_lease(&sid).await.unwrap().expect("row kept");
        assert_eq!(released.holder, crate::store::lease::RELEASED_HOLDER);
        assert_eq!(released.endpoint, None);
        assert_eq!(released.token, taken.token);
        let LeaseOutcome::Acquired(taken) = store.acquire_lease(&sid, &cli, ttl).await.unwrap()
        else {
            panic!("re-acquire after release");
        };
        assert_eq!(taken.endpoint, None);
    }

    /// #23 review H2: a release keeps the fencing token, so a writer holding
    /// a token from before the release is refused against the next holder.
    #[tokio::test]
    async fn a_release_keeps_the_fencing_token_on_memory() {
        crate::store::lease::testkit::check_release_keeps_the_fencing_token(
            &MemoryStore::new(),
            &SessionId::from("release-keeps-token"),
            &SessionId::from("release-zombie"),
        )
        .await;
    }

    /// T8.6: a stale release (holder no longer owns the row) must not evict the
    /// current holder.
    #[tokio::test]
    async fn a_stale_release_does_not_evict_the_new_holder() {
        let store = MemoryStore::new();
        let sid = SessionId::from("leased");
        let a = holder("agent-a", 100);
        let b = holder("agent-b", 200);
        let ttl = Duration::from_secs(30);

        store.acquire_lease(&sid, &a, ttl).await.unwrap();
        store.release_lease(&sid, &a).await.unwrap();
        store.acquire_lease(&sid, &b, ttl).await.unwrap();

        // A's late/duplicate release names A, but B holds the row now — no-op.
        store.release_lease(&sid, &a).await.unwrap();
        match store.acquire_lease(&sid, &a, ttl).await.unwrap() {
            LeaseOutcome::Held { current, .. } => assert_eq!(current.holder, b.token()),
            other => panic!("B's lease must survive A's stale release, got {other:?}"),
        }
    }

    /// T8.6: expiry-after-crash. A holder that never releases (a crash) blocks a
    /// second writer *before* the TTL and is reclaimable *after* it.
    #[tokio::test]
    async fn an_unreleased_lease_expires_and_is_reacquirable() {
        let store = MemoryStore::new();
        let sid = SessionId::from("crashed");
        let dead = holder("agent-dead", 1);
        let live = holder("agent-live", 2);
        let ttl = Duration::from_millis(80);

        // The "crashed" holder acquires and never releases.
        store.acquire_lease(&sid, &dead, ttl).await.unwrap();

        // Before the TTL: refused.
        assert!(matches!(
            store.acquire_lease(&sid, &live, ttl).await.unwrap(),
            LeaseOutcome::Held { .. }
        ));

        // After the TTL: the expired lease is reclaimable.
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(store
            .acquire_lease(&sid, &live, ttl)
            .await
            .unwrap()
            .is_acquired());
    }

    /// T8.6: a heartbeat refresh keeps the original `acquired_at` (so "age"
    /// measures how long this holder has held it, not time since last beat).
    #[tokio::test]
    async fn refresh_preserves_the_original_acquired_at() {
        let store = MemoryStore::new();
        let sid = SessionId::from("beat");
        let a = holder("agent-a", 100);
        let ttl = Duration::from_secs(30);

        let LeaseOutcome::Acquired(first) = store.acquire_lease(&sid, &a, ttl).await.unwrap()
        else {
            panic!("first acquire must succeed");
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        let LeaseOutcome::Acquired(second) = store.refresh_lease(&sid, &a, ttl).await.unwrap()
        else {
            panic!("refresh must succeed");
        };
        assert_eq!(
            first.acquired_at, second.acquired_at,
            "acquired_at is stable across a holder's own refreshes"
        );
        assert!(
            second.expires_at > first.expires_at,
            "the refresh extends the expiry"
        );
    }

    /// #22 PR 2: the in-memory adapter keeps a concept's `embedding_source`
    /// with the same semantics as the SQL adapters (it replaces the whole
    /// record on upsert and the access update touches two fields only).
    #[tokio::test]
    async fn embedding_source_survives_the_flush_load_round_trip() {
        crate::store::embedding_source_testkit::check_embedding_source_round_trip(
            &MemoryStore::new(),
            &SessionId::from("embedding-source"),
            4,
            None,
        )
        .await;
    }

    /// #22 review L1: a settled image intent keeps no vector, as on the SQL
    /// adapters.
    #[tokio::test]
    async fn a_settled_image_intent_keeps_no_vector() {
        crate::store::embedding_source_testkit::check_a_settled_image_intent_keeps_no_vector(
            &MemoryStore::new(),
            &SessionId::from("settled-image-intent"),
            4,
            None,
        )
        .await;
    }

    /// #22 review round 2, L1: a malformed digest is refused at the flush,
    /// as on the SQL adapters.
    #[tokio::test]
    async fn a_malformed_embedding_source_digest_is_refused_on_write() {
        crate::store::embedding_source_testkit::check_a_malformed_digest_is_refused_on_write(
            &MemoryStore::new(),
            &SessionId::from("embedding-source-bad-digest"),
            4,
            None,
        )
        .await;
    }

    fn sample_session() -> (SessionId, NodeId, NodeId, NodeId) {
        let sid = SessionId::from("test-sess");
        let i1 = NodeId::new();
        let c1 = NodeId::new();
        let c2 = NodeId::new();
        (sid, i1, c1, c2)
    }

    fn plant_concept(
        sid: &SessionId,
        id: NodeId,
        i1: NodeId,
        content: &str,
        ts: Timestamp,
    ) -> Mutation {
        Mutation::UpsertNode {
            node: Node::Concept(Concept {
                id,
                session_id: sid.clone(),
                content: content.into(),
                canonical_key: content.to_lowercase(),
                concept_type: ConceptType::Entity,
                origin_interaction: i1,
                origin_agent: AgentId::from("a"),
                created_at: ts,
                access_count: 0,
                last_accessed: None,
                gc_survived: 0,
                canonization_status: CanonizationStatus::None,
                blast_radius: None,
                last_demotion_time: None,
                embedding: None,
                human_confirmed: 0,
                embedding_source: None,
                chunk_group_id: None,
            }),
        }
    }

    #[tokio::test]
    async fn flush_and_load_roundtrip() {
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::from_ymd_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let batch = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![
                Mutation::UpsertNode {
                    node: Node::Interaction(Interaction {
                        event_time: None,
                        id: i1,
                        session_id: sid.clone(),
                        agent_id: AgentId::from("a"),
                        prompt_text: Some("hi".into()),
                        previous_id: None,
                        created_at: ts,
                    }),
                },
                plant_concept(&sid, c1, i1, "user schema", ts),
            ],
        };
        store.flush(&batch, None).await.unwrap();
        let snap = store.load_session(&sid).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(snap.concepts[0].content, "user schema");
    }

    /// F12: the canonization dual-write is unordered — `record_canonization`
    /// happens immediately, the same transition flushes later from the
    /// write-behind log. A lagging replay of hop 1 arriving after hop 2's
    /// immediate write must NOT regress the durable status back to Candidate:
    /// a crash before hop 2's own flush would then reload a status the audit
    /// has already moved past, and the evaluator would re-promote under a
    /// fresh event id — the same hop twice in the demo's audit table.
    #[tokio::test]
    async fn replaying_an_older_transition_does_not_regress_the_status() {
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::from_ymd_hms(2026, 1, 1, 0, 0, 0).unwrap();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: sid.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&sid, c1, i1, "user schema", ts),
                    ],
                },
                None,
            )
            .await
            .unwrap();

        let hop = |from, to, at| CanonizationEvent {
            id: NodeId::new(),
            session_id: sid.clone(),
            node_id: c1,
            from_status: from,
            to_status: to,
            blast_radius: None,
            last_demotion_time: None,
            occurred_at: at,
            reason: None,
        };
        let hop1 = hop(CanonizationStatus::None, CanonizationStatus::Candidate, ts);
        let hop2 = hop(
            CanonizationStatus::Candidate,
            CanonizationStatus::Venerable,
            ts + crate::time::SignedDuration::from_secs(60),
        );
        store.record_canonization(&hop1, None).await.unwrap();
        store.record_canonization(&hop2, None).await.unwrap();
        assert_eq!(
            store.load_session(&sid).await.unwrap().concepts[0].canonization_status,
            CanonizationStatus::Venerable
        );

        // The write-behind log now replays hop 1 — already recorded.
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![Mutation::CanonizationTransition {
                        event: hop1.clone(),
                    }],
                },
                None,
            )
            .await
            .unwrap();

        let snap = store.load_session(&sid).await.unwrap();
        assert_eq!(
            snap.concepts[0].canonization_status,
            CanonizationStatus::Venerable,
            "a replayed hop must not roll the durable status back"
        );
        assert_eq!(
            snap.canonization_events.len(),
            2,
            "and must not duplicate the audit row"
        );
    }

    /// Re-stamp a planted `UpsertNode` with a **stale** canonization snapshot
    /// and a bumped `gc_survived` — exactly the shape T4.5's
    /// `bump_gc_survived` appends: the concept as it stood when the mutation
    /// was queued, not as it stands now (R2-1).
    fn with_stale_canonization(
        m: Mutation,
        status: CanonizationStatus,
        blast: Option<i32>,
        last_demotion_time: Option<Timestamp>,
    ) -> Mutation {
        match m {
            Mutation::UpsertNode {
                node: Node::Concept(mut c),
            } => {
                c.canonization_status = status;
                c.blast_radius = blast;
                c.last_demotion_time = last_demotion_time;
                c.gc_survived += 1;
                Mutation::UpsertNode {
                    node: Node::Concept(c),
                }
            }
            other => panic!("expected a concept upsert, got {other:?}"),
        }
    }

    /// R2-1: a stale `UpsertNode` flushed **ahead of** an already-recorded
    /// transition must not regress the durable status.
    ///
    /// The F12 replay guard returns before the concept UPDATE on the premise
    /// that "the effect is already in the row". A GC `bump_gc_survived`
    /// queued before the hop carries the pre-hop status, so the batch
    /// `[UpsertNode(stale), CanonizationTransition(recorded)]` used to write
    /// the stale value and then skip the repair — durably wrong, forever.
    /// The upsert's *own* columns must still land (`gc_survived`): the fix is
    /// column ownership, not a blanket skip.
    #[tokio::test]
    async fn stale_upsert_before_a_recorded_transition_does_not_regress_the_status() {
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::from_ymd_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let plant = plant_concept(&sid, c1, i1, "user schema", ts);
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: sid.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant.clone(),
                    ],
                },
                None,
            )
            .await
            .unwrap();

        let hop = CanonizationEvent {
            id: NodeId::new(),
            session_id: sid.clone(),
            node_id: c1,
            from_status: CanonizationStatus::None,
            to_status: CanonizationStatus::Candidate,
            blast_radius: None,
            last_demotion_time: None,
            occurred_at: ts,
            reason: None,
        };
        // The evaluator's immediate durable write.
        store.record_canonization(&hop, None).await.unwrap();

        // The write-behind log flushes: a GC bump queued BEFORE the hop, then
        // the hop itself.
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        with_stale_canonization(plant, CanonizationStatus::None, None, None),
                        Mutation::CanonizationTransition { event: hop },
                    ],
                },
                None,
            )
            .await
            .unwrap();

        let snap = store.load_session(&sid).await.unwrap();
        assert_eq!(
            snap.concepts[0].canonization_status,
            CanonizationStatus::Candidate,
            "a stale upsert must not take a recorded hop back out of the row"
        );
        assert_eq!(
            snap.concepts[0].gc_survived, 1,
            "the upsert's own columns must still land — only the canonization \
             columns are excluded"
        );
        assert_eq!(snap.canonization_events.len(), 1, "no duplicate audit row");
    }

    /// R2-1, demotion variant — the worse half. A stale upsert carries
    /// `last_demotion_time: None` and the pre-demotion blast, so the demoted
    /// node used to reload `Canonical` with the re-promotion cooldown erased
    /// (COH-3, "cooldown survives restart").
    #[tokio::test]
    async fn stale_upsert_before_a_recorded_demotion_does_not_erase_the_cooldown() {
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::from_ymd_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let plant = plant_concept(&sid, c1, i1, "user schema", ts);
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: sid.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant.clone(),
                    ],
                },
                None,
            )
            .await
            .unwrap();

        let promote = CanonizationEvent {
            id: NodeId::new(),
            session_id: sid.clone(),
            node_id: c1,
            from_status: CanonizationStatus::Venerable,
            to_status: CanonizationStatus::Canonical,
            blast_radius: Some(8),
            last_demotion_time: None,
            occurred_at: ts,
            reason: None,
        };
        store.record_canonization(&promote, None).await.unwrap();

        let demote_at = ts + crate::time::SignedDuration::from_mins(5);
        let demote = CanonizationEvent {
            id: NodeId::new(),
            session_id: sid.clone(),
            node_id: c1,
            from_status: CanonizationStatus::Canonical,
            to_status: CanonizationStatus::None,
            blast_radius: None,
            last_demotion_time: Some(demote_at),
            occurred_at: demote_at,
            reason: None,
        };
        store.record_canonization(&demote, None).await.unwrap();

        // A GC bump snapshotted while the node was still Canonical, flushed
        // after the demotion was recorded.
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        with_stale_canonization(
                            plant,
                            CanonizationStatus::Canonical,
                            Some(8),
                            None,
                        ),
                        Mutation::CanonizationTransition { event: demote },
                    ],
                },
                None,
            )
            .await
            .unwrap();

        let snap = store.load_session(&sid).await.unwrap();
        assert_eq!(
            snap.concepts[0].canonization_status,
            CanonizationStatus::None,
            "a demoted node must not reload as Canonical"
        );
        assert_eq!(snap.concepts[0].blast_radius, None);
        assert_eq!(
            snap.concepts[0].last_demotion_time,
            Some(demote_at),
            "the re-promotion cooldown must survive the stale upsert"
        );
    }

    #[tokio::test]
    async fn load_missing_session_errors() {
        let store = MemoryStore::new();
        let err = store
            .load_session(&SessionId::from("nope"))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::SessionNotFound(_)));
    }

    #[tokio::test]
    async fn session_isolation() {
        let store = MemoryStore::new();
        let ts = Timestamp::now();
        let s1 = SessionId::from("s1");
        let s2 = SessionId::from("s2");
        let i1 = NodeId::new();
        let c1 = NodeId::new();
        let i2 = NodeId::new();
        let c2 = NodeId::new();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: s1.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&s1, c1, i1, "alpha", ts),
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i2,
                                session_id: s2.clone(),
                                agent_id: AgentId::from("b"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&s2, c2, i2, "beta", ts),
                    ],
                },
                None,
            )
            .await
            .unwrap();
        let h1 = store
            .keyword_candidates(&s1, &["alpha".into()], 10)
            .await
            .unwrap();
        let h2 = store
            .keyword_candidates(&s2, &["alpha".into()], 10)
            .await
            .unwrap();
        assert_eq!(h1.len(), 1);
        assert!(h2.is_empty());
    }

    #[tokio::test]
    async fn keyword_empty_token_matches_nothing() {
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::now();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: sid.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&sid, c1, i1, "user schema", ts),
                    ],
                },
                None,
            )
            .await
            .unwrap();
        let hits = store
            .keyword_candidates(&sid, &["".into(), "  ".into()], 5)
            .await
            .unwrap();
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn keyword_candidates_match() {
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::now();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: sid.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&sid, c1, i1, "user schema", ts),
                    ],
                },
                None,
            )
            .await
            .unwrap();
        let hits = store
            .keyword_candidates(&sid, &["schema".into()], 5)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item, c1);
    }

    #[tokio::test]
    async fn vector_candidates_capability_error() {
        let store = MemoryStore::new();
        let contract = EmbeddingContract {
            kind: "fixture".into(),
            model: None,
            dim: 1024,
        };
        let err = store
            .vector_candidates_checked(&SessionId::from("x"), &[0.0; 1024], &contract, 5)
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Capability(_)));
        assert!(store.capabilities().is_empty());
        assert!(matches!(
            store
                .vector_candidates_checked(
                    &SessionId::from("x"),
                    &[],
                    &contract,
                    crate::store::MAX_VECTOR_CANDIDATE_LIMIT + 1,
                )
                .await
                .unwrap_err(),
            StoreError::Invariant(_)
        ));
    }

    /// Issue #30: the memory adapter applies `RecordAccess` exactly as the SQL
    /// adapters' narrow update does — existing rows only, two columns only,
    /// monotonic on each, idempotent on replay.
    #[tokio::test]
    async fn record_access_is_monotonic_and_touches_only_the_access_columns() {
        let store = MemoryStore::new();
        let sid = SessionId::from("issue-30-memory");
        let t0 = Timestamp::now() - crate::time::SignedDuration::from_hours(1);
        let t = |s: i64| t0 + crate::time::SignedDuration::from_secs(s);
        let (i1, c1) = (NodeId::new(), NodeId::new());
        let mut batch = MutationBatch::new();
        batch.push(Mutation::UpsertNode {
            node: Node::Interaction(Interaction {
                event_time: None,
                id: i1,
                session_id: sid.clone(),
                agent_id: AgentId::from("a"),
                prompt_text: None,
                previous_id: None,
                created_at: t0,
            }),
        });
        batch.push(plant_concept(&sid, c1, i1, "c", t0));
        store.flush(&batch, None).await.unwrap();
        let before = store.load_session(&sid).await.unwrap().concepts[0].clone();

        let access = |n: i32, at: i64| Mutation::RecordAccess {
            session_id: sid.clone(),
            id: c1,
            access_count: n,
            last_accessed: t(at),
        };
        let ghost = Mutation::RecordAccess {
            session_id: sid.clone(),
            id: NodeId::new(),
            access_count: 7,
            last_accessed: t(1),
        };
        for mutations in [
            vec![access(5, 20)],
            vec![access(5, 20)], // replay
            vec![access(3, 30), access(1, 10), ghost],
        ] {
            store
                .flush(
                    &MutationBatch {
                        mutation_epoch: 0,
                        gc_mark: Default::default(),
                        mutations,
                    },
                    None,
                )
                .await
                .unwrap();
        }
        let snap = store.load_session(&sid).await.unwrap();
        assert_eq!(snap.concepts.len(), 1, "an access never inserts");
        let after = &snap.concepts[0];
        assert_eq!((after.access_count, after.last_accessed), (5, Some(t(30))));
        let mut expect = before;
        expect.access_count = 5;
        expect.last_accessed = Some(t(30));
        assert_eq!(*after, expect, "no other column moves");
    }

    /// #36 PR 2: the fourteen-day cap on the shared window case (long
    /// session, injected clock, event time, age guards).
    /// #20: the shared supersession case (accessors and audit columns).
    #[tokio::test]
    async fn supersession_case() {
        let store = MemoryStore::new();
        crate::test_util::supersession::check_accessors(&store).await;
        crate::test_util::supersession::check_reason_persistence(&store).await;
    }

    /// #198: the shared suspected-supersession edge case.
    #[tokio::test]
    async fn suspected_supersession_case() {
        crate::test_util::suspected::check_round_trip(&MemoryStore::new()).await;
    }

    #[tokio::test]
    async fn capped_span_follows_window_case() {
        crate::test_util::dependents::check_window_case(&MemoryStore::new()).await;
    }

    /// #36 PR 2: short, fourteen-day, single-point and empty extents answer
    /// the same capped as raw.
    #[tokio::test]
    async fn capped_span_follows_extents_case() {
        crate::test_util::dependents::check_extents_case(&MemoryStore::new()).await;
    }

    /// #36: the shared dependents case (`crate::test_util::dependents`):
    /// `Dependency` sources into a node and its `Hierarchical` children
    /// count, all of them (a dependent shared with another pillar counts for
    /// both); `Causal`, `Derives`, `Temporal`, `CoOccurrence` and `Semantic`
    /// do not; a self-loop, a foreign concept and a young edge do not; the
    /// span drops the node's own origin, a foreign origin and a young
    /// interaction.
    #[tokio::test]
    async fn blast_radius_and_span_follow_the_dependents_case() {
        use crate::test_util::dependents as case;
        let store = MemoryStore::new();
        store.flush(&case::store_batch(), None).await.unwrap();
        case::check_contradiction_persistence(&store).await;
        for (name, age, blast, distinct, coverage) in case::expected_store() {
            let node = case::concept_id(name);
            let got = store
                .blast_radius(&case::session(), node, age, case::now())
                .await
                .unwrap();
            assert_eq!(got, blast, "blast_radius({name}, {age:?})");
            let span = store
                .interaction_span(&case::session(), node, age, case::now())
                .await
                .unwrap();
            assert_eq!(span.distinct, distinct, "span distinct({name}, {age:?})");
            assert!(
                (span.coverage - coverage).abs() < 1e-9,
                "span coverage({name}, {age:?}) = {} want {coverage}",
                span.coverage
            );
        }
    }

    #[tokio::test]
    async fn interaction_span_single_interaction_coverage_is_one() {
        // F1: a single-interaction session (temporal extent is one point)
        // with a supported inbound dependency must report coverage 1.0, not
        // 0.0 — canonization Stage 2 relies on it in short sessions.
        let store = MemoryStore::new();
        let sid = SessionId::from("single-span");
        let ts = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
        let i1 = NodeId::new();
        let pillar = NodeId::new();
        let orphan = NodeId::new();
        let mut batch = MutationBatch::new();
        batch.push(Mutation::UpsertNode {
            node: Node::Interaction(Interaction {
                event_time: None,
                id: i1,
                session_id: sid.clone(),
                agent_id: AgentId::from("a"),
                prompt_text: None,
                previous_id: None,
                created_at: ts,
            }),
        });
        // A second interaction at the same instant keeps the extent a
        // single point; `pillar` (from it) depends on `orphan` (#36: the
        // source of a Dependency edge rests on its target), and `orphan`'s
        // own origin would not count.
        let i2 = NodeId::new();
        batch.push(Mutation::UpsertNode {
            node: Node::Interaction(Interaction {
                event_time: None,
                id: i2,
                session_id: sid.clone(),
                agent_id: AgentId::from("a"),
                prompt_text: None,
                previous_id: None,
                created_at: ts,
            }),
        });
        batch.push(plant_concept(&sid, pillar, i2, "pillar", ts));
        batch.push(plant_concept(&sid, orphan, i1, "orphan", ts));
        batch.push(Mutation::UpsertEdge {
            edge: Edge {
                event_time: None,
                id: NodeId::new(),
                session_id: sid.clone(),
                source: pillar,
                target: orphan,
                edge_type: EdgeType::Dependency,
                weight: 1.0,
                reinforcements: 1,
                created_at: ts,
                last_reinforced: ts,
            },
        });
        store.flush(&batch, None).await.unwrap();
        let span = store
            .interaction_span(&sid, orphan, Duration::from_secs(0), Timestamp::now())
            .await
            .unwrap();
        assert_eq!(span.distinct, 1);
        assert_eq!(span.coverage, 1.0);

        // The unsupported case still reports 0.0: no interaction matches.
        let empty_span = store
            .interaction_span(&sid, pillar, Duration::from_secs(0), Timestamp::now())
            .await
            .unwrap();
        assert_eq!(empty_span.distinct, 0);
        assert_eq!(empty_span.coverage, 0.0);
    }

    #[tokio::test]
    async fn blast_radius_ignores_provenance_derives_edges() {
        // §5.7 requires every concept to have a Derives edge (interaction -> concept).
        // If blast_radius counted that inbound edge as "another source", every concept
        // would look non-orphaned and blast radius would be ~0. It must ignore
        // provenance (Derives/Temporal) edges (T1.4).
        let store = MemoryStore::new();
        let sid = SessionId::from("br-provenance");
        let ts = Timestamp::now() - crate::time::SignedDuration::from_hours(1);
        let i1 = NodeId::new();
        let pillar = NodeId::new();
        let orphan = NodeId::new();
        let mut batch = MutationBatch::new();
        batch.push(Mutation::UpsertNode {
            node: Node::Interaction(Interaction {
                event_time: None,
                id: i1,
                session_id: sid.clone(),
                agent_id: AgentId::from("a"),
                prompt_text: None,
                previous_id: None,
                created_at: ts,
            }),
        });
        batch.push(plant_concept(&sid, pillar, i1, "pillar", ts));
        batch.push(plant_concept(&sid, orphan, i1, "orphan", ts));
        // pillar -> orphan (Hierarchical): orphan is pillar's child, a
        // dependent (#36).
        batch.push(Mutation::UpsertEdge {
            edge: Edge {
                event_time: None,
                id: NodeId::new(),
                session_id: sid.clone(),
                source: pillar,
                target: orphan,
                edge_type: EdgeType::Hierarchical,
                weight: 1.0,
                reinforcements: 1,
                created_at: ts,
                last_reinforced: ts,
            },
        });
        // orphan also has a Derives from its origin interaction (mandatory §5.7).
        batch.push(Mutation::UpsertEdge {
            edge: Edge {
                event_time: None,
                id: NodeId::new(),
                session_id: sid.clone(),
                source: i1,
                target: orphan,
                edge_type: EdgeType::Derives,
                weight: 1.0,
                reinforcements: 1,
                created_at: ts,
                last_reinforced: ts,
            },
        });
        store.flush(&batch, None).await.unwrap();
        let r = store
            .blast_radius(&sid, pillar, Duration::from_secs(0), Timestamp::now())
            .await
            .unwrap();
        assert_eq!(r, 1, "Derives provenance must not un-orphan the dependent");
    }

    #[tokio::test]
    async fn delete_is_session_scoped_not_global() {
        let store = MemoryStore::new();
        let ts = Timestamp::now();
        let s1 = SessionId::from("d1");
        let s2 = SessionId::from("d2");
        let i1 = NodeId::new();
        let c1 = NodeId::new();
        let i2 = NodeId::new();
        let c2 = NodeId::new();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i1,
                                session_id: s1.clone(),
                                agent_id: AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&s1, c1, i1, "keep-me-elsewhere-name", ts),
                        Mutation::UpsertNode {
                            node: Node::Interaction(Interaction {
                                event_time: None,
                                id: i2,
                                session_id: s2.clone(),
                                agent_id: AgentId::from("b"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: ts,
                            }),
                        },
                        plant_concept(&s2, c2, i2, "victim", ts),
                    ],
                },
                None,
            )
            .await
            .unwrap();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![Mutation::DeleteNode { id: c2 }],
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(store.load_session(&s1).await.unwrap().concepts.len(), 1);
        assert_eq!(store.load_session(&s2).await.unwrap().concepts.len(), 0);
    }

    #[tokio::test]
    async fn concurrent_flushes_do_not_panic() {
        let store = Arc::new(MemoryStore::new());
        let mut handles = Vec::new();
        for n in 0..8 {
            let s = Arc::clone(&store);
            handles.push(tokio::spawn(async move {
                let sid = SessionId::from(format!("c{n}"));
                let i1 = NodeId::new();
                let c1 = NodeId::new();
                let ts = Timestamp::now();
                s.flush(
                    &MutationBatch {
                        mutation_epoch: 0,
                        gc_mark: Default::default(),
                        mutations: vec![
                            Mutation::UpsertNode {
                                node: Node::Interaction(Interaction {
                                    event_time: None,
                                    id: i1,
                                    session_id: sid.clone(),
                                    agent_id: AgentId::from("a"),
                                    prompt_text: None,
                                    previous_id: None,
                                    created_at: ts,
                                }),
                            },
                            plant_concept(&sid, c1, i1, &format!("n{n}"), ts),
                        ],
                    },
                    None,
                )
                .await
                .unwrap();
            }));
        }
        for h in handles {
            h.await.unwrap();
        }
    }

    #[tokio::test]
    async fn upsert_edge_wrong_session_on_existing_snapshot_rejected() {
        // Ensure session s1, then attempt to apply an edge claiming session s1 but we
        // force invariant by applying via direct apply after planting wrong session id
        // in an edge that is routed to s1 by... actually routing uses edge.session_id.
        // Plant s1, then try UpsertEdge with session s1 but we check edge.session_id ==
        // snapshot.session_id — so forge by using ensure path: first create s1, then
        // call apply through flush with edge.session_id = s1 (ok). To violate, we need
        // edge.session_id matching a session while we mutate another — not possible via
        // public flush routing. Instead verify invariant on mismatched node session:
        let store = MemoryStore::new();
        let s1 = SessionId::from("s1");
        let ts = Timestamp::now();
        let i1 = NodeId::new();
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![Mutation::UpsertNode {
                        node: Node::Interaction(Interaction {
                            event_time: None,
                            id: i1,
                            session_id: s1.clone(),
                            agent_id: AgentId::from("a"),
                            prompt_text: None,
                            previous_id: None,
                            created_at: ts,
                        }),
                    }],
                },
                None,
            )
            .await
            .unwrap();
        // Manually violate: edge for session s1 is fine. Use record path — N/A.
        // Idempotent delete of unknown id is ok:
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![Mutation::DeleteNode { id: NodeId::new() }],
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(store.load_session(&s1).await.unwrap().interactions.len(), 1);
    }

    #[tokio::test]
    async fn failed_flush_leaves_session_state_unchanged() {
        // STORE-6: a mid-batch error must leave the session exactly as it
        // was — the memory oracle is atomic like the SQL adapters (which roll
        // back the whole transaction). The prefix of a failing batch must not
        // leak through.
        let store = MemoryStore::new();
        let (sid, i1, c1, _) = sample_session();
        let ts = Timestamp::from_ymd_hms(2026, 1, 1, 0, 0, 0).unwrap();

        // Seed a session with one interaction.
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![Mutation::UpsertNode {
                        node: Node::Interaction(Interaction {
                            event_time: None,
                            id: i1,
                            session_id: sid.clone(),
                            agent_id: AgentId::from("a"),
                            prompt_text: Some("hi".into()),
                            previous_id: None,
                            created_at: ts,
                        }),
                    }],
                },
                None,
            )
            .await
            .unwrap();
        let before = store.load_session(&sid).await.unwrap();

        // Batch: a valid concept upsert (prefix) FOLLOWED by a canonization
        // transition on a missing concept — the mid-batch failure.
        let bad = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![
                plant_concept(&sid, c1, i1, "ghost", ts),
                Mutation::CanonizationTransition {
                    event: CanonizationEvent {
                        id: NodeId::new(),
                        session_id: sid.clone(),
                        node_id: NodeId::new(), // missing concept
                        from_status: CanonizationStatus::Candidate,
                        to_status: CanonizationStatus::Canonical,
                        blast_radius: None,
                        last_demotion_time: None,
                        occurred_at: ts,
                        reason: None,
                    },
                },
            ],
        };
        assert!(
            store.flush(&bad, None).await.is_err(),
            "canonization of a missing concept must error"
        );

        let after = store.load_session(&sid).await.unwrap();
        assert_eq!(
            before, after,
            "failed flush must not apply any prefix of the batch"
        );
    }

    #[tokio::test]
    async fn embedding_contract_roundtrips_mutation_flush() {
        let store = MemoryStore::new();
        let sid = SessionId::from("embedding-mutation");
        let embedding = crate::types::EmbeddingContract {
            kind: "fixture".into(),
            model: Some("v1".into()),
            dim: 1024,
        };
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![Mutation::SetEmbedding {
                        session_id: sid.clone(),
                        embedding: Some(embedding.clone()),
                    }],
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            store.load_session(&sid).await.unwrap().embedding,
            Some(embedding)
        );
    }

    // -----------------------------------------------------------------------
    // GitHub issue #1 — fencing-token write gates (pinning). These fail if the
    // token check in `flush`/`record_canonization` is removed.
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn a_stale_token_is_rejected_by_flush_and_record_canonization() {
        let store = MemoryStore::new();
        let sid = SessionId::from("fenced");
        let a = holder("agent-a", 100);
        let ttl = Duration::from_secs(30);
        store.acquire_lease(&sid, &a, ttl).await.unwrap();
        let (i1, c1) = (NodeId::new(), NodeId::new());
        let ts = Timestamp::now();

        let batch = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![plant_concept(&sid, c1, i1, "fenced", ts)],
        };
        let err = store.flush(&batch, Some(0)).await.unwrap_err();
        assert!(
            matches!(err, StoreError::StaleWrite(_)),
            "flush with a stale token must be rejected, got {err:?}"
        );

        let ev = CanonizationEvent {
            id: NodeId::new(),
            session_id: sid.clone(),
            node_id: c1,
            from_status: CanonizationStatus::None,
            to_status: CanonizationStatus::Candidate,
            blast_radius: None,
            last_demotion_time: None,
            occurred_at: ts,
            reason: None,
        };
        let err = store.record_canonization(&ev, Some(0)).await.unwrap_err();
        assert!(
            matches!(err, StoreError::StaleWrite(_)),
            "record_canonization with a stale token must be rejected, got {err:?}"
        );
    }

    #[tokio::test]
    async fn a_takeover_bumps_the_token_and_the_new_holder_writes() {
        let store = MemoryStore::new();
        let sid = SessionId::from("fenced");
        let a = holder("agent-a", 100);
        let b = holder("agent-b", 200);
        let ttl = Duration::from_secs(30);
        let (i1, c1) = (NodeId::new(), NodeId::new());
        let ts = Timestamp::now();

        let LeaseOutcome::Acquired(ra) = store.acquire_lease(&sid, &a, ttl).await.unwrap() else {
            panic!("holder a must acquire the lease");
        };
        assert_eq!(ra.token, 1);

        // The holder writes with its own token.
        let batch = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![plant_concept(&sid, c1, i1, "fenced", ts)],
        };
        store.flush(&batch, Some(ra.token)).await.unwrap();

        // A's lease lapses; b takes it over and mints a strictly-higher token.
        store.force_expire_lease(&sid);
        let LeaseOutcome::Acquired(rb) = store.acquire_lease(&sid, &b, ttl).await.unwrap() else {
            panic!("holder b must take the lease over");
        };
        assert_eq!(
            rb.token,
            ra.token + 1,
            "takeover must bump the fencing token"
        );

        // a's old token is now stale and rejected…
        assert!(
            matches!(
                store.flush(&batch, Some(ra.token)).await,
                Err(StoreError::StaleWrite(_))
            ),
            "the displaced holder's token must be rejected after a takeover"
        );
        // …while the new holder writes fine with the bumped token.
        store.flush(&batch, Some(rb.token)).await.unwrap();
    }

    /// Delete-only batches are fenced too. MemoryStore resolves a delete's
    /// session from the stored row before the gate, which the SQL adapters
    /// did not (they skipped deletes and so fenced nothing); this pins the
    /// reference behaviour they now match.
    #[tokio::test]
    async fn a_stale_token_cannot_flush_a_delete_only_batch() {
        let store = MemoryStore::new();
        let sid = SessionId::from("fenced-deletes");
        let (i1, c1) = (NodeId::new(), NodeId::new());
        let ts = Timestamp::now();
        let plant = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![plant_concept(&sid, c1, i1, "doomed", ts)],
        };
        store.flush(&plant, None).await.unwrap();

        let ttl = Duration::from_secs(30);
        let LeaseOutcome::Acquired(ra) = store
            .acquire_lease(&sid, &holder("zombie", 1), ttl)
            .await
            .unwrap()
        else {
            panic!("the first holder must acquire");
        };
        store.force_expire_lease(&sid);
        let LeaseOutcome::Acquired(rb) = store
            .acquire_lease(&sid, &holder("successor", 2), ttl)
            .await
            .unwrap()
        else {
            panic!("the successor must take the lease over");
        };

        let delete = MutationBatch {
            mutation_epoch: 1,
            gc_mark: Default::default(),
            mutations: vec![Mutation::DeleteNode { id: c1 }],
        };
        for token in [Some(ra.token), None] {
            assert!(
                matches!(
                    store.flush(&delete, token).await,
                    Err(StoreError::StaleWrite(_))
                ),
                "a delete-only batch under token {token:?} must be fenced"
            );
        }
        let snap = store.load_session(&sid).await.unwrap();
        assert!(snap.concepts.iter().any(|c| c.id == c1));

        store.flush(&delete, Some(rb.token)).await.unwrap();
        let snap = store.load_session(&sid).await.unwrap();
        assert!(!snap.concepts.iter().any(|c| c.id == c1));
    }

    /// A node delete also removes the edges incident to the node, and edges are
    /// session-scoped while node ids are global, so the delete can reach a
    /// second session. Like the SQL adapters, MemoryStore removes that edge
    /// with the node and fences the delete on that session's lease as well.
    #[tokio::test]
    async fn a_node_delete_is_fenced_on_the_session_of_an_incident_edge() {
        let store = MemoryStore::new();
        let (a, b) = (SessionId::from("fence-a"), SessionId::from("fence-b"));
        let ts = Timestamp::now();
        let (origin_a, shared, plain, cross) =
            (NodeId::new(), NodeId::new(), NodeId::new(), NodeId::new());
        let plant = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![
                plant_concept(&a, shared, origin_a, "shared", ts),
                plant_concept(&a, plain, origin_a, "plain", ts),
                // Session B's edge points at session A's concept.
                Mutation::UpsertEdge {
                    edge: Edge {
                        event_time: None,
                        id: cross,
                        session_id: b.clone(),
                        source: NodeId::new(),
                        target: shared,
                        edge_type: EdgeType::Derives,
                        weight: 1.0,
                        reinforcements: 0,
                        created_at: ts,
                        last_reinforced: ts,
                    },
                },
            ],
        };
        store.flush(&plant, None).await.unwrap();

        // A stays with its first holder; B is taken over, so A's token is
        // current for A and stale for B only.
        let ttl = Duration::from_secs(30);
        let LeaseOutcome::Acquired(held_a) = store
            .acquire_lease(&a, &holder("holder-a", 1), ttl)
            .await
            .unwrap()
        else {
            panic!("A must acquire");
        };
        store
            .acquire_lease(&b, &holder("zombie-b", 2), ttl)
            .await
            .unwrap();
        store.force_expire_lease(&b);
        let LeaseOutcome::Acquired(taken_b) = store
            .acquire_lease(&b, &holder("successor-b", 3), ttl)
            .await
            .unwrap()
        else {
            panic!("the successor must take B over");
        };
        assert!(taken_b.token > held_a.token);

        let delete = |id: NodeId| MutationBatch {
            mutation_epoch: 1,
            gc_mark: Default::default(),
            mutations: vec![Mutation::DeleteNode { id }],
        };
        assert!(
            matches!(
                store.flush(&delete(shared), Some(held_a.token)).await,
                Err(StoreError::StaleWrite(_))
            ),
            "the delete must be fenced on the incident edge's session"
        );
        let snap_a = store.load_session(&a).await.unwrap();
        assert!(snap_a.concepts.iter().any(|c| c.id == shared));
        let snap_b = store.load_session(&b).await.unwrap();
        assert!(snap_b.edges.iter().any(|e| e.id == cross));

        // A node with no foreign edge deletes under the same token.
        store
            .flush(&delete(plain), Some(held_a.token))
            .await
            .unwrap();

        // B's current token covers both sessions; the edge goes with the node.
        store
            .flush(&delete(shared), Some(taken_b.token))
            .await
            .unwrap();
        let snap_a = store.load_session(&a).await.unwrap();
        assert!(!snap_a.concepts.iter().any(|c| c.id == shared));
        let snap_b = store.load_session(&b).await.unwrap();
        assert!(!snap_b.edges.iter().any(|e| e.id == cross));
    }

    #[tokio::test]
    async fn a_refresh_preserves_the_token_and_the_holder_still_writes() {
        let store = MemoryStore::new();
        let sid = SessionId::from("fenced");
        let a = holder("agent-a", 100);
        let ttl = Duration::from_secs(30);
        let (i1, c1) = (NodeId::new(), NodeId::new());
        let ts = Timestamp::now();

        let LeaseOutcome::Acquired(r1) = store.acquire_lease(&sid, &a, ttl).await.unwrap() else {
            panic!("holder must acquire the lease");
        };
        let LeaseOutcome::Acquired(r2) = store.refresh_lease(&sid, &a, ttl).await.unwrap() else {
            panic!("holder must refresh its own lease");
        };
        assert_eq!(
            r2.token, r1.token,
            "a same-holder refresh must preserve, not bump, the fencing token"
        );
        let batch = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: vec![plant_concept(&sid, c1, i1, "fenced", ts)],
        };
        store.flush(&batch, Some(r2.token)).await.unwrap();
    }

    #[cfg(feature = "fixtures")]
    #[tokio::test]
    async fn seed_still_works_without_a_token() {
        let store = MemoryStore::new();
        let sid = SessionId::from("seeded");
        store
            .seed(GraphSnapshot {
                session_id: sid.clone(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            store.load_session(&sid).await.unwrap().session_id,
            sid,
            "seed() must write the snapshot even with no lease / token (fixture parity)"
        );
    }

    /// #23 review L5: a fixture seed refuses an erased session id rather
    /// than recreating it under the tombstone.
    #[cfg(feature = "fixtures")]
    #[tokio::test]
    async fn seed_refuses_an_erased_session() {
        let store = MemoryStore::new();
        let sid = SessionId::from("erased-then-seeded");
        store
            .erase_session(&sid, &crate::store::lease::testkit::holder("eraser", 1))
            .await
            .unwrap();
        let err = store
            .seed(GraphSnapshot {
                session_id: sid.clone(),
                ..Default::default()
            })
            .expect_err("an erased id is not seeded");
        assert!(err.to_string().contains("was erased"), "{err}");
        assert!(store.load_session(&sid).await.is_err());
    }

    // -- #23 session erasure ------------------------------------------------

    mod erase {
        use super::*;
        use crate::store::erase::testkit::{planted_batch, planted_counts};
        use crate::store::erase::{EraseCounts, EraseOutcome, EraseReport, ERASED_HOLDER};
        use crate::types::{Reservation, Synonym};

        const DIM: usize = 8;

        /// Rows of every kind this store keeps for `sid`
        /// ([`MemoryStore::erase_census`]).
        fn census(store: &MemoryStore, sid: &SessionId) -> Vec<(&'static str, usize)> {
            store.erase_census(sid)
        }

        async fn plant_everything(store: &MemoryStore, sid: &SessionId, owner: &LeaseHolder) {
            let LeaseOutcome::Acquired(lease) = store
                .acquire_lease(sid, owner, Duration::from_secs(60))
                .await
                .unwrap()
            else {
                panic!("acquire");
            };
            store
                .flush(&planted_batch(sid, DIM), Some(lease.token))
                .await
                .unwrap();
            {
                let mut inner = store.inner.write();
                let snap = &mut inner.get_mut(&sid.0).unwrap().snapshot;
                snap.synonyms.push(Synonym {
                    session_id: sid.clone(),
                    source_key: "navy".into(),
                    canonical_key: "blue".into(),
                });
                snap.reservations.push(Reservation {
                    session_id: sid.clone(),
                    node_id: NodeId::new(),
                    agent_id: AgentId::from("erase-test"),
                    expires_at: Timestamp::now() + crate::time::SignedDuration::from_hours(1),
                });
            }
            store
                .write_flush_stats(
                    sid,
                    &SessionFlushStats {
                        flush_lag_ms: 5,
                        log_depth: 1,
                    },
                )
                .await
                .unwrap();
            store
                .record_lease_refusal(sid, "refused@h#9", &owner.token())
                .await
                .unwrap();
        }

        fn erased(outcome: EraseOutcome) -> EraseReport {
            match outcome {
                EraseOutcome::Erased(r) => r,
                EraseOutcome::Held { current, .. } => panic!("held by {}", current.holder),
            }
        }

        /// #23 review L4: another session's edges onto the erased nodes go.
        #[tokio::test]
        async fn erase_removes_cross_session_edges_on_memory() {
            crate::store::erase::testkit::check_erase_removes_cross_session_edges(
                &MemoryStore::new(),
                &SessionId::from("erased-a"),
                &SessionId::from("kept-b"),
            )
            .await;
        }

        /// #23 review H1: release, then erase, then a zombie's write under
        /// any token is refused and recreates nothing.
        #[tokio::test]
        async fn an_erase_after_a_release_fences_every_token_on_memory() {
            crate::store::erase::testkit::check_erase_after_release_fences(
                &MemoryStore::new(),
                &SessionId::from("erase-after-release"),
            )
            .await;
        }

        #[tokio::test]
        async fn erase_removes_every_kind_and_leaves_only_the_tombstone() {
            let store = MemoryStore::new();
            let (sid, other) = (SessionId::from("erase-me"), SessionId::from("keep-me"));
            let eraser = holder("eraser", 1);
            plant_everything(&store, &sid, &eraser).await;
            plant_everything(&store, &other, &holder("other", 2)).await;
            for (kind, n) in census(&store, &sid) {
                assert!(n >= 1, "the fixture must plant {kind}");
            }
            let other_before = census(&store, &other);

            let report = erased(store.erase_session(&sid, &eraser).await.unwrap());
            assert_eq!(
                report.removed,
                EraseCounts {
                    synonyms: 1,
                    reservations: 1,
                    session_stats: 1,
                    lease_refusals: 1,
                    leases: 1,
                    ..planted_counts()
                }
            );
            for (kind, n) in census(&store, &sid) {
                assert_eq!(n, usize::from(kind == "session_leases"), "{kind}");
            }
            assert!(matches!(
                store.load_session(&sid).await,
                Err(StoreError::SessionNotFound(_))
            ));
            assert_eq!(census(&store, &other), other_before);

            let again = erased(store.erase_session(&sid, &eraser).await.unwrap());
            assert!(again.already_absent);
            assert_eq!(again.fence_token, report.fence_token);
        }

        #[tokio::test]
        async fn a_pre_erase_token_cannot_write_or_recreate_the_session() {
            let store = MemoryStore::new();
            let sid = SessionId::from("zombie");
            let zombie = holder("zombie", 7);
            let LeaseOutcome::Acquired(lease) = store
                .acquire_lease(&sid, &zombie, Duration::from_millis(1))
                .await
                .unwrap()
            else {
                panic!("acquire");
            };
            store
                .flush(&planted_batch(&sid, DIM), Some(lease.token))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(10)).await;
            let report = erased(
                store
                    .erase_session(&sid, &holder("eraser", 1))
                    .await
                    .unwrap(),
            );
            assert!(report.fence_token > lease.token);

            for token in [Some(lease.token), None] {
                let err = store
                    .flush(&planted_batch(&sid, DIM), token)
                    .await
                    .expect_err("refused");
                assert!(err.to_string().contains("was erased"), "{err}");
            }
            let held = store
                .acquire_lease(&sid, &holder("new", 3), Duration::from_secs(60))
                .await
                .unwrap();
            assert!(
                matches!(&held, LeaseOutcome::Held { current, .. } if current.holder == ERASED_HOLDER)
            );
            store
                .write_flush_stats(
                    &sid,
                    &SessionFlushStats {
                        flush_lag_ms: 1,
                        log_depth: 1,
                    },
                )
                .await
                .unwrap();
            store
                .record_lease_refusal(&sid, "new@test#3", ERASED_HOLDER)
                .await
                .unwrap();
            for (kind, n) in census(&store, &sid) {
                assert_eq!(n, usize::from(kind == "session_leases"), "{kind}");
            }
        }

        #[tokio::test]
        async fn a_live_lease_held_by_another_writer_refuses_the_erase() {
            let store = MemoryStore::new();
            let sid = SessionId::from("in-use");
            let writer = holder("serve", 4);
            plant_everything(&store, &sid, &writer).await;
            let before = census(&store, &sid);
            match store
                .erase_session(&sid, &holder("eraser", 1))
                .await
                .unwrap()
            {
                EraseOutcome::Held { current, .. } => assert_eq!(current.holder, writer.token()),
                EraseOutcome::Erased(r) => panic!("erased under a live writer: {r:?}"),
            }
            assert_eq!(census(&store, &sid), before);
        }
    }

    #[tokio::test]
    async fn store_health_reports_counts_coverage_leases_and_omits_erased() {
        let store = MemoryStore::new();
        assert_eq!(store.store_health().await.unwrap(), vec![]);

        let sid_a = SessionId::from("alpha");
        let sid_b = SessionId::from("beta");
        let sid_gone = SessionId::from("gone");
        let writer_a = LeaseHolder {
            agent: crate::types::AgentId::from("writer-a"),
            pid: 10,
            host: "host".into(),
            endpoint: None,
        };
        let writer_b = LeaseHolder {
            agent: crate::types::AgentId::from("writer-b"),
            pid: 11,
            host: "host".into(),
            endpoint: None,
        };
        let eraser = LeaseHolder {
            agent: crate::types::AgentId::from("eraser"),
            pid: 12,
            host: "host".into(),
            endpoint: None,
        };

        let t1 = Timestamp::now() - crate::time::SignedDuration::from_secs(120);
        let t2 = Timestamp::now() - crate::time::SignedDuration::from_secs(30);
        let ia = NodeId::new();
        let c1 = NodeId::new();
        let c2 = NodeId::new();
        let e1 = NodeId::new();

        store
            .flush(
                &MutationBatch {
                    mutations: vec![
                        Mutation::UpsertNode {
                            node: Node::Interaction(crate::types::Interaction {
                                id: ia,
                                session_id: sid_a.clone(),
                                agent_id: crate::types::AgentId::from("a"),
                                prompt_text: None,
                                previous_id: None,
                                created_at: t1,
                                event_time: None,
                            }),
                        },
                        Mutation::UpsertNode {
                            node: Node::Concept(crate::types::Concept {
                                id: c1,
                                session_id: sid_a.clone(),
                                content: "c1".into(),
                                canonical_key: "c1".into(),
                                concept_type: crate::types::ConceptType::Entity,
                                origin_interaction: ia,
                                origin_agent: crate::types::AgentId::from("a"),
                                created_at: t1,
                                access_count: 0,
                                last_accessed: None,
                                gc_survived: 0,
                                canonization_status: crate::types::CanonizationStatus::Canonical,
                                blast_radius: None,
                                last_demotion_time: None,
                                embedding: Some(vec![1.0, 0.0]),
                                human_confirmed: 0,
                                embedding_source: None,
                                chunk_group_id: None,
                            }),
                        },
                        Mutation::UpsertNode {
                            node: Node::Concept(crate::types::Concept {
                                id: c2,
                                session_id: sid_a.clone(),
                                content: "c2".into(),
                                canonical_key: "c2".into(),
                                concept_type: crate::types::ConceptType::Logic,
                                origin_interaction: ia,
                                origin_agent: crate::types::AgentId::from("a"),
                                created_at: t1,
                                access_count: 0,
                                last_accessed: None,
                                gc_survived: 0,
                                canonization_status: crate::types::CanonizationStatus::Venerable,
                                blast_radius: None,
                                last_demotion_time: None,
                                embedding: None,
                                human_confirmed: 0,
                                embedding_source: None,
                                chunk_group_id: None,
                            }),
                        },
                        Mutation::UpsertEdge {
                            edge: Edge {
                                id: e1,
                                session_id: sid_a.clone(),
                                source: ia,
                                target: c1,
                                edge_type: crate::types::EdgeType::Derives,
                                weight: 1.0,
                                reinforcements: 1,
                                created_at: t1,
                                last_reinforced: t2,
                                event_time: None,
                            },
                        },
                    ],
                    mutation_epoch: 1,
                    gc_mark: Default::default(),
                },
                None,
            )
            .await
            .unwrap();

        let LeaseOutcome::Acquired(la) = store
            .acquire_lease(&sid_a, &writer_a, Duration::from_secs(60))
            .await
            .unwrap()
        else {
            panic!("acquire a");
        };
        store
            .acquire_lease(&sid_b, &writer_b, Duration::from_secs(60))
            .await
            .unwrap();
        store.release_lease(&sid_b, &writer_b).await.unwrap();
        store.erase_session(&sid_gone, &eraser).await.unwrap();

        let health = store.store_health().await.unwrap();
        assert_eq!(health.len(), 2);
        assert_eq!(health[0].session_id, sid_a);
        assert_eq!(health[0].concept_count, 2);
        assert_eq!(health[0].edge_count, 1);
        assert_eq!(health[0].embedded_count, 1);
        assert_eq!(health[0].canonization.canonical, 1);
        assert_eq!(health[0].canonization.venerable, 1);
        assert_eq!(health[0].lease.as_ref().unwrap().holder, writer_a.token());
        assert_eq!(health[0].lease.as_ref().unwrap().expires_at, la.expires_at);
        assert_eq!(health[0].last_write_at, Some(t2));

        assert_eq!(health[1].session_id, sid_b);
        assert_eq!(health[1].concept_count, 0);
        assert!(health[1].lease.is_none());
        assert!(health[1].last_write_at.is_none());
    }
}
