//! #148, #301, #374 on SQLite: provision re-keys concepts an older rule keyed,
//! merges nothing, refuses while held, and a rerun is a no-op. A store that
//! was not re-keyed is refused at attach.

use super::*;
use crate::graph::canonical::{canonical_key, legacy_canonical_key};
use crate::store::rekey::{
    placeholder_key, Blocked, REKEY_MARKER_KEY, REKEY_MARKER_OPEN, REKEY_MARKER_VALUE,
};

async fn set_marker(store: &SqliteStore, value: Option<&str>) {
    sqlx::query("DELETE FROM store_meta WHERE key = ?")
        .bind(REKEY_MARKER_KEY)
        .execute(store.pool())
        .await
        .unwrap();
    if let Some(value) = value {
        sqlx::query("INSERT INTO store_meta (key, value) VALUES (?, ?)")
            .bind(REKEY_MARKER_KEY)
            .bind(value)
            .execute(store.pool())
            .await
            .unwrap();
    }
}

async fn keys(store: &SqliteStore) -> Vec<(String, String)> {
    sqlx::query_as("SELECT content, canonical_key FROM concepts ORDER BY content")
        .fetch_all(store.pool())
        .await
        .unwrap()
}

/// A store as a pre-#148 build leaves it: every key the old rule's.
async fn legacy_store(contents: &[&str]) -> (SqliteStore, SessionId) {
    let store = test_store();
    store.init_schema().await.unwrap();
    // An older build recorded no re-key under this rule.
    set_marker(&store, None).await;
    let sid = SessionId::from("rekey");
    let ts = Timestamp::new(1_752_000_000, 0).unwrap();
    let origin = NodeId::new();
    let mut mutations = vec![plant_interaction(&sid, origin, None, ts)];
    for c in contents {
        mutations.push(plant_concept(
            &sid,
            NodeId::new(),
            origin,
            c,
            ConceptType::Entity,
            ts,
        ));
    }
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
    for c in contents {
        sqlx::query("UPDATE concepts SET canonical_key = ? WHERE content = ?")
            .bind(legacy_canonical_key(c, |_| None))
            .bind(*c)
            .execute(store.pool())
            .await
            .unwrap();
    }
    (store, sid)
}

#[tokio::test]
async fn provision_rekeys_identifier_concepts_once() {
    let (store, sid) = legacy_store(&["2122de39e47", "release 2122de39e47e", "update users"]).await;
    let before = keys(&store).await;
    assert_eq!(before[1].1, "2122de39e47 releas", "the old rule stemmed it");

    let plan = store.rekey_canonical_keys(false).await.unwrap();
    assert_eq!(plan.changes.len(), 1);
    assert!(plan.collisions.is_empty());
    let after = keys(&store).await;
    for (content, key) in &after {
        assert_eq!(key, &canonical_key(content, |_| None), "{content}");
    }
    // Rerun: the store_meta marker skips the scan (#171), nothing written.
    assert_eq!(
        store.rekey_canonical_keys(false).await.unwrap(),
        crate::store::rekey::RekeyPlan {
            skipped: true,
            ..Default::default()
        }
    );
    assert_eq!(keys(&store).await, after);
    // A forced rerun checks every concept again and finds nothing to do.
    assert_eq!(
        store.rekey_canonical_keys(true).await.unwrap(),
        Default::default()
    );

    // The 12-character id now has its own key, distinct from the 11-character
    // concept's, so a write of it no longer lands on that concept.
    let snap = store.load_session(&sid).await.unwrap();
    let held: Vec<&str> = snap
        .concepts
        .iter()
        .map(|c| c.canonical_key.as_str())
        .collect();
    assert!(held.contains(&"2122de39e47"));
    assert!(!held.contains(&canonical_key("2122de39e47e", |_| None).as_str()));
}

#[tokio::test]
async fn a_live_lease_refuses_the_rekey_and_changes_nothing() {
    let (store, _) = legacy_store(&["release 2122de39e47e"]).await;
    let before = keys(&store).await;
    sqlx::query(
        "INSERT INTO session_leases (session_id, holder, acquired_at, expires_at) \
         VALUES ('rekey', 'old-writer', strftime('%Y-%m-%dT%H:%M:%fZ','now'), \
                 strftime('%Y-%m-%dT%H:%M:%fZ','now','+60 seconds'))",
    )
    .execute(store.pool())
    .await
    .unwrap();
    let err = store.rekey_canonical_keys(false).await.unwrap_err();
    assert!(matches!(err, StoreError::Capability(_)), "{err:?}");
    assert!(err.to_string().contains("lambo provision"), "{err}");
    assert_eq!(keys(&store).await, before);
}

/// Two concepts trading keys would trip the unique index mid-update without
/// the placeholder pass; and a new key already taken is reported, not merged.
#[tokio::test]
async fn a_taken_key_is_reported_and_left_alone() {
    let (store, _) = legacy_store(&["build 2122de39e47e"]).await;
    // A current build wrote the same text as a second concept before provision.
    let ts = Timestamp::new(1_752_000_100, 0).unwrap();
    let sid = SessionId::from("rekey");
    let origin = NodeId::new();
    let Mutation::UpsertNode {
        node: NodeKind::Concept(mut c),
    } = plant_concept(
        &sid,
        NodeId::new(),
        origin,
        "Build 2122de39e47e",
        ConceptType::Entity,
        ts,
    )
    else {
        unreachable!()
    };
    c.canonical_key = canonical_key("build 2122de39e47e", |_| None);
    store
        .flush(
            &MutationBatch {
                mutation_epoch: 0,
                gc_mark: Default::default(),
                mutations: vec![
                    plant_interaction(&sid, origin, None, ts),
                    Mutation::UpsertNode {
                        node: NodeKind::Concept(c),
                    },
                ],
            },
            None,
        )
        .await
        .unwrap();
    // #171: a marker an earlier clean pass left behind.
    set_marker(&store, Some(crate::store::rekey::REKEY_MARKER_VALUE)).await;
    let before = keys(&store).await;
    let plan = store.rekey_canonical_keys(true).await.unwrap();
    assert!(plan.changes.is_empty());
    assert_eq!(plan.collisions.len(), 1);
    assert_eq!(keys(&store).await, before);
    // A collision opens the marker, so every provision reports it again.
    assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
    let again = store.rekey_canonical_keys(false).await.unwrap();
    assert!(!again.skipped);
    assert_eq!(again.collisions.len(), 1);
}

/// #301: a row whose current key would be empty keeps its old key and, like
/// a collision, opens the marker, so every provision reports it again.
#[tokio::test]
async fn a_row_kept_from_an_empty_key_blocks_the_marker() {
    let (store, _) = legacy_store(&["''s ''s", "release 2122de39e47e"]).await;
    set_marker(&store, Some("148-identifiers-unstemmed")).await;
    let plan = store.rekey_canonical_keys(false).await.unwrap();
    assert!(
        !plan.skipped,
        "a pre-#301 marker is scanned again: {plan:?}"
    );
    assert_eq!(plan.kept_empty.len(), 1, "{plan:?}");
    assert_eq!(plan.changes.len(), 1, "{plan:?}");
    assert!(plan.collisions.is_empty());
    assert_eq!(
        keys(&store).await[0],
        ("''s ''s".to_string(), " ".to_string())
    );
    assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
    let again = store.rekey_canonical_keys(false).await.unwrap();
    assert!(!again.skipped);
    assert_eq!(again.kept_empty.len(), 1);
}

/// #301: a concept is never re-keyed onto a durable name's key bound to
/// another concept, which would make the session refuse to load; it keeps
/// its old key, is reported as a collision, and the session still loads.
#[tokio::test]
async fn a_new_key_held_by_a_durable_name_is_a_collision() {
    let (store, sid) = legacy_store(&["''s-lease", "single writer lease"]).await;
    let b: String = sqlx::query_scalar("SELECT id FROM concepts WHERE content = ?")
        .bind("single writer lease")
        .fetch_one(store.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO concept_names (session_id, name, name_key, node_id) VALUES (?, ?, ?, ?)",
    )
    .bind(sid.as_str())
    .bind("lease")
    .bind("leas")
    .bind(&b)
    .execute(store.pool())
    .await
    .unwrap();
    // `legacy_store` plants no Derives edges, which a graph load requires.
    let origin: String = sqlx::query_scalar("SELECT id FROM interactions WHERE session_id = ?")
        .bind(sid.as_str())
        .fetch_one(store.pool())
        .await
        .unwrap();
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM concepts")
        .fetch_all(store.pool())
        .await
        .unwrap();
    let node = |s: &str| NodeId(uuid::Uuid::parse_str(s).unwrap());
    let ts = Timestamp::new(1_752_000_000, 0).unwrap();
    let edges = ids
        .iter()
        .map(|id| Mutation::UpsertEdge {
            edge: crate::types::Edge {
                event_time: None,
                id: NodeId::new(),
                session_id: sid.clone(),
                source: node(&origin),
                target: node(id),
                edge_type: EdgeType::Derives,
                weight: 1.0,
                reinforcements: 1,
                created_at: ts,
                last_reinforced: ts,
            },
        })
        .collect();
    store
        .flush(
            &MutationBatch {
                mutation_epoch: 1,
                gc_mark: Default::default(),
                mutations: edges,
            },
            None,
        )
        .await
        .unwrap();
    let plan = store.rekey_canonical_keys(false).await.unwrap();
    assert!(plan.changes.is_empty(), "{plan:?}");
    assert_eq!(plan.collisions.len(), 1, "{plan:?}");
    assert_eq!(
        keys(&store).await[0],
        ("''s-lease".to_string(), " leas".to_string())
    );
    assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
    // The failure the check prevents: re-keyed onto "leas", the concept would
    // carry the name's key and every load of the session would be refused.
    let snap = crate::store::GraphStore::load_session(&store, &sid)
        .await
        .expect("the session loads");
    let g = crate::graph::Graph::from_snapshot(snap).expect("the graph loads");
    assert_eq!(g.name_target("lease").map(|id| id.to_string()), Some(b));
}

/// The adapter-agnostic testkit the live Postgres test also runs.
#[tokio::test]
async fn the_shared_rekey_testkit_passes_on_sqlite() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("rekey-kit");
    crate::store::rekey::testkit::plant_legacy(&store, &sid, None).await;
    crate::store::rekey::testkit::check_rekeyed(&store, &sid).await;
}

/// An erased session's tombstone (and a released row) never expires, but
/// names no running holder, so it does not block the re-key.
#[tokio::test]
async fn reserved_lease_rows_do_not_block_the_rekey() {
    let (store, _) = legacy_store(&["release 2122de39e47e"]).await;
    for (sid, holder) in [("gone", "lambo:erased"), ("done", "lambo:released")] {
        sqlx::query(
            "INSERT INTO session_leases (session_id, holder, acquired_at, expires_at) \
             VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'), '9999-12-31T00:00:00.000Z')",
        )
        .bind(sid)
        .bind(holder)
        .execute(store.pool())
        .await
        .unwrap();
    }
    assert_eq!(
        store
            .rekey_canonical_keys(false)
            .await
            .unwrap()
            .changes
            .len(),
        1
    );
}

/// Keys are caller-supplied, so a concept may already hold another row's
/// placeholder, a key no rule derives. Parking the other row there would
/// trip the unique index, so the session is blocked: the report names both
/// rows and nothing is written. Once the squatter has another key, provision
/// re-keys the session.
#[tokio::test]
async fn a_taken_placeholder_blocks_the_session_and_nothing_is_written() {
    let (store, _) =
        legacy_store(&["build 2122de39e47e", "release 2122de39e47e", "squatter"]).await;
    let id_of = |content: &'static str| {
        let pool = store.pool().clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT id FROM concepts WHERE content = ?")
                .bind(content)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let id = id_of("build 2122de39e47e").await;
    let squatter = id_of("squatter").await;
    sqlx::query("UPDATE concepts SET canonical_key = ? WHERE content = 'squatter'")
        .bind(placeholder_key(&id))
        .execute(store.pool())
        .await
        .unwrap();
    let before = keys(&store).await;
    let plan = store.rekey_canonical_keys(false).await.unwrap();
    assert!(
        plan.changes.is_empty() && plan.collisions.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.blocked.len(), 1, "{plan:?}");
    assert_eq!(
        plan.blocked[0].reasons,
        [Blocked::PlaceholderTaken {
            id,
            holder: squatter
        }]
    );
    assert_eq!(keys(&store).await, before);
    assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));

    sqlx::query("UPDATE concepts SET canonical_key = 'squatter' WHERE content = 'squatter'")
        .execute(store.pool())
        .await
        .unwrap();
    let plan = store.rekey_canonical_keys(false).await.unwrap();
    assert_eq!(plan.changes.len(), 2, "{plan:?}");
    assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
}

async fn marker(store: &SqliteStore) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM store_meta WHERE key = ?")
        .bind(crate::store::rekey::REKEY_MARKER_KEY)
        .fetch_optional(store.pool())
        .await
        .unwrap()
}

/// #171: a clean re-key records the marker, and while it stands provision
/// reads no concept: a legacy key planted after it (what a pre-#148 writer
/// would leave) is not seen until a forced re-key, which re-keys it.
#[tokio::test]
async fn a_clean_rekey_is_recorded_and_skipped_until_forced() {
    let (store, sid) = legacy_store(&["release 2122de39e47e"]).await;
    assert_eq!(marker(&store).await, None, "init_schema records no re-key");
    assert_eq!(
        store
            .rekey_canonical_keys(false)
            .await
            .unwrap()
            .changes
            .len(),
        1
    );
    assert_eq!(
        marker(&store).await.as_deref(),
        Some(crate::store::rekey::REKEY_MARKER_VALUE)
    );

    let content = "deploy 2122de39e47e";
    let ts = Timestamp::new(1_752_000_200, 0).unwrap();
    let origin = NodeId::new();
    store
        .flush(
            &MutationBatch {
                mutation_epoch: 0,
                gc_mark: Default::default(),
                mutations: vec![
                    plant_interaction(&sid, origin, None, ts),
                    plant_concept(
                        &sid,
                        NodeId::new(),
                        origin,
                        content,
                        ConceptType::Entity,
                        ts,
                    ),
                ],
            },
            None,
        )
        .await
        .unwrap();
    sqlx::query("UPDATE concepts SET canonical_key = ? WHERE content = ?")
        .bind(legacy_canonical_key(content, |_| None))
        .bind(content)
        .execute(store.pool())
        .await
        .unwrap();

    let skipped = store.rekey_canonical_keys(false).await.unwrap();
    assert!(skipped.skipped && skipped.changes.is_empty(), "{skipped:?}");
    let forced = store.rekey_canonical_keys(true).await.unwrap();
    assert!(!forced.skipped);
    assert_eq!(forced.changes.len(), 1, "{forced:?}");
    let after = keys(&store).await;
    assert!(
        after.iter().all(|(c, k)| k == &canonical_key(c, |_| None)),
        "{after:?}"
    );
}

/// #171: a refused re-key records nothing.
#[tokio::test]
async fn a_refused_rekey_records_no_marker_and_an_empty_one_does() {
    let (store, _) = legacy_store(&["release 2122de39e47e"]).await;
    sqlx::query(
        "INSERT INTO session_leases (session_id, holder, acquired_at, expires_at) \
         VALUES ('rekey', 'old-writer', strftime('%Y-%m-%dT%H:%M:%fZ','now'), \
                 strftime('%Y-%m-%dT%H:%M:%fZ','now','+60 seconds'))",
    )
    .execute(store.pool())
    .await
    .unwrap();
    store.rekey_canonical_keys(false).await.unwrap_err();
    assert_eq!(marker(&store).await, None);

    // #374: an empty store has nothing to re-key, so creating its schema
    // records the rule, and provision reads no concept.
    let empty = test_store();
    empty.init_schema().await.unwrap();
    assert_eq!(marker(&empty).await.as_deref(), Some(REKEY_MARKER_VALUE));
    assert!(empty.rekey_canonical_keys(false).await.unwrap().skipped);
    assert_eq!(
        empty.rekey_canonical_keys(true).await.unwrap(),
        Default::default()
    );
}

async fn hold(store: &SqliteStore, holder: &str, seconds: &str) {
    sqlx::query(
        "INSERT INTO session_leases (session_id, holder, acquired_at, expires_at) \
         VALUES ('rekey', ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'), \
                 strftime('%Y-%m-%dT%H:%M:%fZ','now', ?)) \
         ON CONFLICT (session_id) DO UPDATE SET expires_at = excluded.expires_at",
    )
    .bind(holder)
    .bind(seconds)
    .execute(store.pool())
    .await
    .unwrap();
}

/// #374: a held session refuses the re-key also when every key already
/// follows the rule. The marker is a change too: the holder may be an older
/// process, which goes on writing keys of its own rule, and a store that
/// records a clean re-key is never looked at again.
#[tokio::test]
async fn a_held_store_with_nothing_to_rekey_gets_no_marker() {
    for (recorded, force) in [
        (None, false),
        (Some("301-empty-stems-dropped"), false),
        (Some(REKEY_MARKER_OPEN), false),
        (Some(REKEY_MARKER_OPEN), true),
    ] {
        let (store, _) = legacy_store(&["update users"]).await;
        set_marker(&store, recorded).await;
        hold(&store, "old-writer", "+60 seconds").await;
        let err = store.rekey_canonical_keys(force).await.unwrap_err();
        assert!(matches!(err, StoreError::Capability(_)), "{err:?}");
        for part in ["old-writer", "lambo provision"] {
            assert!(err.to_string().contains(part), "{err}");
        }
        assert_eq!(marker(&store).await.as_deref(), recorded);
        hold(&store, "old-writer", "-1 seconds").await;
        let plan = store.rekey_canonical_keys(force).await.unwrap();
        assert_eq!(plan, Default::default(), "nothing but the marker to write");
        assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
    }
}

/// #374: nor does the schema step record the rule in a store that is held
/// and holds no concept yet: its writer may be an older one that has
/// flushed nothing.
#[tokio::test]
async fn a_held_empty_store_gets_no_marker_from_the_schema_step() {
    let store = test_store();
    store.init_schema().await.unwrap();
    set_marker(&store, None).await;
    hold(&store, "old-writer", "+60 seconds").await;
    store.init_schema().await.unwrap();
    assert_eq!(marker(&store).await, None);
    store.rekey_canonical_keys(false).await.unwrap_err();
    assert_eq!(marker(&store).await, None);
}

/// #171: a marker recorded under another key rule is not this rule's, so
/// provision re-keys and records the current value.
#[tokio::test]
async fn a_marker_from_another_key_rule_re_keys() {
    let (store, _) = legacy_store(&["release 2122de39e47e"]).await;
    set_marker(&store, Some("147-some-earlier-rule")).await;
    let plan = store.rekey_canonical_keys(false).await.unwrap();
    assert!(!plan.skipped, "{plan:?}");
    assert_eq!(plan.changes.len(), 1, "{plan:?}");
    assert_eq!(
        marker(&store).await.as_deref(),
        Some(crate::store::rekey::REKEY_MARKER_VALUE)
    );
}

// -----------------------------------------------------------------------
// #374: the outside marks
// -----------------------------------------------------------------------

#[cfg(feature = "embed-fixture")]
mod outer_marks {
    use super::*;
    use crate::embed::{Embedder, FixtureEmbedder};
    use crate::graph::action::Action;
    use crate::graph::canonical::{
        ordered_stems, untrimmed_canonical_key, untrimmed_ordered_stems,
    };
    use crate::graph::stored_key::action_key;
    use crate::memory::Memory;
    use crate::types::{LamboError, MatchStrategy};
    use std::sync::Arc;
    use ConceptType::{Entity, Logic};

    const SESSION: &str = "outer";

    /// The marker the build before #374 left after a clean re-key.
    const MARKER_301: &str = "301-empty-stems-dropped";

    async fn open(store: &Arc<SqliteStore>, session: &str) -> Result<Memory, LamboError> {
        Memory::builder()
            .session(session)
            .agent("agent-a")
            .flush_interval(std::time::Duration::from_secs(3_600))
            .match_strategy(MatchStrategy::Canonical)
            .store(store.clone() as Arc<dyn crate::store::GraphStore>)
            .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
            .embedding_contract(EmbeddingContract {
                kind: "fixture".into(),
                model: None,
                dim: FixtureEmbedder::new().dimensions(),
            })
            .build()
            .await
    }

    fn agent() -> AgentId {
        AgentId::new("agent-a")
    }

    async fn derive(mem: &Memory, text: &str, kind: ConceptType) -> (NodeId, bool) {
        let out = mem
            .derive_as(&agent(), &[(text, kind)], &ParentOf::none())
            .await
            .unwrap();
        match (out.created.as_slice(), out.matched.as_slice()) {
            ([id], []) => (*id, true),
            ([], [id]) => (*id, false),
            _ => panic!("{text:?}: {out:?}"),
        }
    }

    fn act(mem: &Memory, text: &str) -> NodeId {
        mem.record_action_as(
            &agent(),
            &Action {
                repo_scope: None,
                event_time: None,
                action: text,
                produces: &[],
                modifies: &[],
                depends_on: &[],
            },
        )
        .unwrap()
        .action_node
    }

    /// Turn every key of the store into the key the build before #374 wrote
    /// for the same text, and its marker into that build's. The store must
    /// hold no two texts that build would have stored as one.
    async fn as_written_before_374(store: &SqliteStore) {
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT id, content, canonical_key FROM concepts")
                .fetch_all(store.pool())
                .await
                .unwrap();
        for (id, content, key) in rows {
            let old = untrimmed_canonical_key(&content, |_| None);
            let old = if key.starts_with("Action:v1:") {
                action_key(&old, &untrimmed_ordered_stems(&content))
            } else if key.starts_with("RepoResource:v1:") {
                key
            } else {
                old
            };
            sqlx::query("UPDATE concepts SET canonical_key = ? WHERE id = ?")
                .bind(old)
                .bind(id)
                .execute(store.pool())
                .await
                .unwrap();
        }
        let names: Vec<(String,)> = sqlx::query_as("SELECT name FROM concept_names")
            .fetch_all(store.pool())
            .await
            .unwrap();
        for (name,) in names {
            sqlx::query("UPDATE concept_names SET name_key = ? WHERE name = ?")
                .bind(untrimmed_canonical_key(&name, |_| None))
                .bind(name)
                .execute(store.pool())
                .await
                .unwrap();
        }
        set_marker(store, Some(MARKER_301)).await;
    }

    async fn table(store: &SqliteStore, sql: &'static str) -> Vec<(String, String)> {
        sqlx::query_as(sql).fetch_all(store.pool()).await.unwrap()
    }

    /// Everything of a session but the keys: concepts, edges and receipts.
    async fn census(store: &SqliteStore) -> Vec<Vec<(String, String)>> {
        let mut out = Vec::new();
        for sql in [
            "SELECT id, content FROM concepts ORDER BY id",
            "SELECT id, source || '>' || target || ':' || edge_type FROM edges ORDER BY id",
            "SELECT id, session_id FROM interactions ORDER BY id",
            "SELECT name, node_id FROM concept_names ORDER BY name",
            "SELECT receipt, COALESCE(outcome_tag, '') FROM write_intents ORDER BY receipt",
        ] {
            out.push(table(store, sql).await);
        }
        out
    }

    async fn key_of(store: &SqliteStore, content: &str) -> String {
        sqlx::query_scalar("SELECT canonical_key FROM concepts WHERE content = ?")
            .bind(content)
            .fetch_one(store.pool())
            .await
            .unwrap()
    }

    async fn id_of(store: &SqliteStore, content: &str) -> String {
        sqlx::query_scalar("SELECT id FROM concepts WHERE content = ?")
            .bind(content)
            .fetch_one(store.pool())
            .await
            .unwrap()
    }

    async fn fresh() -> (crate::test_util::ScratchDir, Arc<SqliteStore>) {
        let (dir, path) = scratch_db();
        let store = Arc::new(SqliteStore::connect(&path).unwrap());
        store.init_schema().await.unwrap();
        (dir, store)
    }

    /// A store with `texts` as the build before #374 wrote them, and that
    /// build's marker.
    async fn store_before_374(
        texts: &[(&str, ConceptType)],
    ) -> (crate::test_util::ScratchDir, Arc<SqliteStore>) {
        let (dir, store) = fresh().await;
        let mem = open(&store, SESSION).await.unwrap();
        for (text, kind) in texts {
            // Each under a key of its own first, as that build keyed it.
            let (id, _) = derive(&mem, &format!("placeholder text {}", NodeId::new()), *kind).await;
            let _ = id;
            let _ = text;
        }
        mem.close().await.unwrap();
        let ids: Vec<(String,)> = sqlx::query_as("SELECT id FROM concepts ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
        for ((id,), (text, _)) in ids.iter().zip(texts) {
            sqlx::query("UPDATE concepts SET content = ?, canonical_key = ? WHERE id = ?")
                .bind(*text)
                .bind(untrimmed_canonical_key(text, |_| None))
                .bind(id)
                .execute(store.pool())
                .await
                .unwrap();
        }
        set_marker(&store, Some(MARKER_301)).await;
        (dir, store)
    }

    /// The upgrade, end to end. A store the build before #374 wrote is
    /// refused at attach with a message that names `lambo provision`.
    /// Provision re-keys it. Then it opens with every id, edge, name and
    /// receipt as before, and a sentence without its full stop is the
    /// concept that was stored with one. A second provision changes nothing.
    #[tokio::test]
    async fn a_store_written_before_the_rule_is_refused_then_provisioned_then_opens() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) = fresh().await;
        let mem = open(&store, SESSION).await.unwrap();
        let (sentence, _) = derive(&mem, "Renew the writer lease before it expires.", Logic).await;
        let (label, _) = derive(&mem, "\"single writer\"", Entity).await;
        let (plain, _) = derive(&mem, "update users", Entity).await;
        let (kept, _) = derive(&mem, "the flag is on.", Logic).await;
        let out = mem
            .derive_as(
                &agent(),
                &[("Leases expire after thirty seconds;", Logic)],
                &ParentOf::from_pairs(&[(
                    "Renew the writer lease before it expires.",
                    "Leases expire after thirty seconds;",
                )]),
            )
            .await
            .unwrap();
        let child = out.created[0];
        assert!(mem.declare_name("lease-renewal.", sentence).unwrap());
        let action = act(&mem, "Renewed the writer lease.");
        // A write through the queue, so the store holds a receipt.
        let submitted = mem
            .derive_async_as(
                &agent(),
                &[("Receipts outlive the upgrade.", Logic)],
                &ParentOf::none(),
                None,
            )
            .await
            .unwrap();
        let answer = mem
            .pipeline()
            .wait(&agent(), submitted.receipt, crate::writeq::RECEIPT_WAIT_MAX)
            .await;
        assert_eq!(answer.tag(), "applied", "{answer:?}");
        mem.close().await.unwrap();

        as_written_before_374(&store).await;
        // What that build stored, spelled out.
        for (content, key) in [
            (
                "Renew the writer lease before it expires.",
                "befor expires. it leas renew writer",
            ),
            ("\"single writer\"", "\"singl writer\""),
            ("update users", "updat user"),
            ("the flag is on.", "flag on."),
            (
                "Renewed the writer lease.",
                "Action:v1:lease. renew writer\trenew writer lease.",
            ),
        ] {
            assert_eq!(key_of(&store, content).await, key, "{content}");
        }
        let before = census(&store).await;
        assert!(before.iter().all(|t| !t.is_empty()), "{before:?}");

        // Refused at attach, by this build, naming the way out.
        for marker in [Some(MARKER_301), None, Some("374-outer-mark")] {
            set_marker(&store, marker).await;
            let err = match open(&store, SESSION).await {
                Ok(_) => panic!("a store that was not re-keyed opened ({marker:?})"),
                Err(e) => e,
            };
            let msg = err.to_string();
            assert!(
                msg.contains("were not re-keyed") && msg.contains("`lambo provision`"),
                "{marker:?}: {msg}"
            );
        }
        assert_eq!(
            census(&store).await,
            before,
            "a refused attach writes nothing"
        );

        // `lambo provision`: the schema, then the re-key.
        set_marker(&store, Some(MARKER_301)).await;
        store.init_schema().await.unwrap();
        assert_eq!(
            marker(&store).await.as_deref(),
            Some(MARKER_301),
            "init_schema vouches for no key"
        );
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert!(plan.is_clean(), "{plan:?}");
        assert_eq!(plan.changes.len(), 5, "{plan:?}");
        assert_eq!(plan.name_changes.len(), 1, "{plan:?}");
        assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
        assert_eq!(census(&store).await, before, "only keys moved");
        for (content, key) in [
            (
                "Renew the writer lease before it expires.",
                "befor expir it leas renew writer",
            ),
            ("\"single writer\"", "singl writer"),
            ("update users", "updat user"),
            ("the flag is on.", "flag on."),
            (
                "Renewed the writer lease.",
                "Action:v1:leas renew writer\trenew writer leas",
            ),
        ] {
            assert_eq!(key_of(&store, content).await, key, "{content}");
        }

        // It opens, and every spelling reaches what was stored.
        let mem = open(&store, SESSION).await.unwrap();
        for (text, kind, id) in [
            ("renew the writer lease before it expires", Logic, sentence),
            ("Renew the writer lease before it expires.", Logic, sentence),
            ("single writer", Entity, label),
            ("update users.", Entity, plain),
            ("the flag is on.", Logic, kept),
            ("leases expire after thirty seconds", Logic, child),
        ] {
            assert_eq!(derive(&mem, text, kind).await, (id, false), "{text:?}");
        }
        assert_eq!(act(&mem, "renewed the writer lease"), action);
        {
            let graph = mem.graph().read();
            assert_eq!(graph.name_target("lease-renewal"), Some(sentence));
            assert_eq!(graph.name_target("lease-renewal."), Some(sentence));
            assert!(graph
                .edge_between(sentence, child, EdgeType::Hierarchical)
                .is_some());
        }
        mem.close().await.unwrap();

        // A second provision reads nothing; a forced one finds nothing.
        let keys_after = keys(&store).await;
        assert!(store.rekey_canonical_keys(false).await.unwrap().skipped);
        assert_eq!(
            store.rekey_canonical_keys(true).await.unwrap(),
            Default::default()
        );
        assert_eq!(keys(&store).await, keys_after);
        assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
    }

    /// Attach: a fresh store and an open marker are accepted; no marker and
    /// an older one are refused.
    #[tokio::test]
    async fn attach_reads_the_marker() {
        let (_dir, store) = fresh().await;
        assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
        store.preflight_schema().await.unwrap();
        open(&store, SESSION).await.unwrap().close().await.unwrap();
        set_marker(&store, Some(REKEY_MARKER_OPEN)).await;
        store.preflight_schema().await.unwrap();
        open(&store, SESSION).await.unwrap().close().await.unwrap();
        for refused in [None, Some(MARKER_301), Some("148-identifiers-unstemmed")] {
            set_marker(&store, refused).await;
            let err = store.preflight_schema().await.unwrap_err();
            assert!(matches!(err, StoreError::Capability(_)), "{err:?}");
            assert!(err.to_string().contains("`lambo provision`"), "{err}");
            assert!(open(&store, SESSION).await.is_err(), "{refused:?}");
        }
        // The schema of a store that holds a session vouches for no key.
        store.init_schema().await.unwrap();
        store.preflight_schema().await.unwrap_err();
    }

    /// The collision table, concept rows, on a real store. Two labels and
    /// two statements in one word order that now have one key: the first by
    /// id moves, the second keeps its key, is reported on every provision,
    /// and nothing is merged. The session loads, and the reported row is
    /// re-keyed once the other is retracted.
    #[tokio::test]
    async fn rows_that_would_be_one_concept_keep_their_keys_and_load() {
        let _quiet = crate::test_util::quiet_logs();
        for kind in [Entity, Logic] {
            let (_dir, store) =
                store_before_374(&[("renew the lease.", kind), ("renew the lease;", kind)]).await;
            let plan = store.rekey_canonical_keys(false).await.unwrap();
            assert_eq!(plan.changes.len(), 1, "{kind:?}: {plan:?}");
            assert_eq!(plan.collisions.len(), 1, "{kind:?}: {plan:?}");
            let moved = plan.changes[0].id.clone();
            let kept = plan.collisions[0].clone();
            assert!(moved < kept, "the first by id moves");
            assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
            let after = keys(&store).await;
            let mut stored: Vec<&str> = after.iter().map(|(_, k)| k.as_str()).collect();
            stored.sort();
            assert!(
                stored == ["leas renew", "lease. renew"]
                    || stored == ["leas renew", "lease; renew"],
                "{stored:?}"
            );
            // Again: reported, nothing written.
            let again = store.rekey_canonical_keys(false).await.unwrap();
            assert!(!again.skipped && again.changes.is_empty(), "{again:?}");
            assert_eq!(again.collisions, std::slice::from_ref(&kept));
            assert_eq!(keys(&store).await, after);
            // The session loads with both, and a write reaches the moved one.
            let mem = open(&store, SESSION).await.unwrap();
            let (id, new) = derive(&mem, "renew the lease", kind).await;
            assert_eq!((id.to_string(), new), (moved.clone(), false));
            mem.close().await.unwrap();
            // With the other row gone the kept one takes its key.
            sqlx::query("DELETE FROM edges WHERE source = ? OR target = ?")
                .bind(&moved)
                .bind(&moved)
                .execute(store.pool())
                .await
                .unwrap();
            sqlx::query("DELETE FROM concepts WHERE id = ?")
                .bind(&moved)
                .execute(store.pool())
                .await
                .unwrap();
            let last = store.rekey_canonical_keys(false).await.unwrap();
            assert_eq!(last.changes.len(), 1, "{last:?}");
            assert!(last.is_clean(), "{last:?}");
            assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
        }
    }

    /// Two statements with one new key and two word orders both move, and
    /// stay two concepts.
    #[tokio::test]
    async fn two_word_orders_both_take_the_key() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) =
            store_before_374(&[("migrate A to B.", Logic), ("migrate B to A.", Logic)]).await;
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(plan.changes.len(), 2, "{plan:?}");
        assert!(plan.is_clean(), "{plan:?}");
        let after = keys(&store).await;
        assert_eq!(after[0].1, after[1].1);
        let mem = open(&store, SESSION).await.unwrap();
        let (a, new_a) = derive(&mem, "migrate A to B", Logic).await;
        let (b, new_b) = derive(&mem, "migrate B to A", Logic).await;
        assert!(!new_a && !new_b && a != b);
        mem.close().await.unwrap();
    }

    /// Two rows that keep the key one synonym row gave both and are one
    /// concept now: the later is set aside on its placeholder, the session
    /// loads, and the next provision gives the row the key of its text.
    #[tokio::test]
    async fn a_row_set_aside_keeps_its_placeholder_and_the_session_loads() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) =
            store_before_374(&[("renew lease.", Logic), ("renew lease", Logic)]).await;
        sqlx::query("UPDATE concepts SET canonical_key = 'lease'")
            .execute(store.pool())
            .await
            .unwrap();
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(plan.set_aside.len(), 1, "{plan:?}");
        let aside = plan.set_aside[0].clone();
        assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
        let stored: String = sqlx::query_scalar("SELECT canonical_key FROM concepts WHERE id = ?")
            .bind(&aside)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(stored, placeholder_key(&aside));
        open(&store, SESSION).await.unwrap().close().await.unwrap();
        // While the other row holds the key of its text, a later run calls
        // it by the same name and gives the same advice.
        let other = async |key: &str| {
            sqlx::query("UPDATE concepts SET canonical_key = ? WHERE id <> ?")
                .bind(key)
                .bind(&aside)
                .execute(store.pool())
                .await
                .unwrap();
        };
        other("leas renew").await;
        let later = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(later.set_aside, plan.set_aside, "{later:?}");
        assert!(later.collisions.is_empty(), "{later:?}");
        let advice = |plan| {
            let line = crate::store::rekey::report(plan);
            line.split_once("; ").unwrap().1.to_string()
        };
        assert_eq!(advice(&plan), advice(&later));
        // The key of its text is free again.
        other("lease").await;
        let next = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(next.changes.len(), 1, "{next:?}");
        assert_eq!(next.changes[0].new_key, "leas renew");
        assert!(next.is_clean(), "{next:?}");
        open(&store, SESSION).await.unwrap().close().await.unwrap();
    }

    /// An action with a full stop: both halves of its key are written again
    /// and the session loads; without the re-key the load refuses the key.
    #[tokio::test]
    async fn an_action_with_a_full_stop_is_rekeyed_and_loads() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) = fresh().await;
        let mem = open(&store, SESSION).await.unwrap();
        let first = act(&mem, "Renewed the writer lease.");
        let second = act(&mem, "Shipped it");
        mem.close().await.unwrap();
        as_written_before_374(&store).await;
        let old = key_of(&store, "Renewed the writer lease.").await;
        assert_eq!(old, "Action:v1:lease. renew writer\trenew writer lease.");

        // What the gate at attach protects: this build cannot read that key.
        set_marker(&store, Some(REKEY_MARKER_VALUE)).await;
        assert!(
            open(&store, SESSION).await.is_err(),
            "the old order half loads"
        );
        set_marker(&store, Some(MARKER_301)).await;

        for force in [false, true, true] {
            let plan = store.rekey_canonical_keys(force).await.unwrap();
            assert!(plan.is_clean(), "{plan:?}");
            assert_eq!(plan.changes.len(), usize::from(!force), "{plan:?}");
            let text = "Renewed the writer lease.";
            assert_eq!(
                key_of(&store, text).await,
                action_key(&canonical_key(text, |_| None), &ordered_stems(text))
            );
        }
        let mem = open(&store, SESSION).await.unwrap();
        assert_eq!(act(&mem, "renewed the writer lease"), first);
        assert_eq!(act(&mem, "Shipped it."), second);
        mem.close().await.unwrap();
    }

    /// #385: a legacy row that would take an action's canonical key in the
    /// action's own word order is reported and kept; the action key the
    /// current rule wrote is left as it is.
    #[tokio::test]
    async fn a_row_in_an_actions_word_order_keeps_its_key() {
        let same_order = "release 2122de39e47e";
        let (store, sid) = legacy_store(&[same_order, "update users"]).await;
        let ts = Timestamp::new(1_752_000_000, 0).unwrap();
        let origin = NodeId::new();
        let text = "Released 2122de39e47e";
        let key = action_key(&canonical_key(text, |_| None), &ordered_stems(text));
        let mut m = plant_concept(&sid, NodeId::new(), origin, text, ConceptType::Resource, ts);
        if let Mutation::UpsertNode {
            node: NodeKind::Concept(c),
        } = &mut m
        {
            c.canonical_key = key.clone();
        }
        store
            .flush(
                &MutationBatch {
                    mutation_epoch: 1,
                    gc_mark: Default::default(),
                    mutations: vec![plant_interaction(&sid, origin, None, ts), m],
                },
                None,
            )
            .await
            .unwrap();
        for force in [false, true, true] {
            let plan = store.rekey_canonical_keys(force).await.unwrap();
            assert!(plan.changes.is_empty(), "{plan:?}");
            assert_eq!(plan.collisions.len(), 1, "{plan:?}");
            assert_eq!(key_of(&store, text).await, key);
        }
        assert_eq!(
            key_of(&store, same_order).await,
            legacy_canonical_key(same_order, |_| None)
        );
    }

    /// An action whose order half no rule gives for its content is left and
    /// reported, and the rest of the store is re-keyed.
    #[tokio::test]
    async fn a_stale_action_is_reported_and_left() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) = fresh().await;
        let mem = open(&store, SESSION).await.unwrap();
        act(&mem, "Renewed the writer lease.");
        derive(&mem, "some other text.", Logic).await;
        mem.close().await.unwrap();
        as_written_before_374(&store).await;
        let stale = "Action:v1:lease. renew writer\tlease.";
        sqlx::query("UPDATE concepts SET canonical_key = ? WHERE content LIKE 'Renewed%'")
            .bind(stale)
            .execute(store.pool())
            .await
            .unwrap();
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(
            plan.stale_actions,
            [id_of(&store, "Renewed the writer lease.").await]
        );
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert_eq!(key_of(&store, "Renewed the writer lease.").await, stale);
        assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
        assert!(open(&store, SESSION).await.is_err(), "a stale action loads");
    }

    /// Names: a name takes the key of its spelling and its target may move
    /// onto that key; a second spelling of one name is folded.
    #[tokio::test]
    async fn names_are_rekeyed_and_a_second_spelling_is_folded() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) = fresh().await;
        let mem = open(&store, SESSION).await.unwrap();
        let (target, _) = derive(&mem, "The single writer lease.", Logic).await;
        assert!(mem.declare_name("\"single writer lease\"", target).unwrap());
        mem.close().await.unwrap();
        as_written_before_374(&store).await;
        // The second spelling of one name, as that build accepted it.
        sqlx::query(
            "INSERT INTO concept_names (session_id, name, name_key, node_id) VALUES (?, ?, ?, ?)",
        )
        .bind(SESSION)
        .bind("single writer lease.")
        .bind("lease. singl writer")
        .bind(target.to_string())
        .execute(store.pool())
        .await
        .unwrap();

        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert!(plan.is_clean(), "{plan:?}");
        assert_eq!(plan.name_changes.len(), 1, "{plan:?}");
        assert_eq!(plan.folded_names.len(), 1, "{plan:?}");
        assert_eq!(
            table(&store, "SELECT name, name_key FROM concept_names").await,
            [(
                "\"single writer lease\"".to_string(),
                "leas singl writer".to_string()
            )]
        );
        let mem = open(&store, SESSION).await.unwrap();
        for spelling in [
            "single-writer-lease",
            "single writer lease.",
            "\"single writer lease\"",
        ] {
            assert_eq!(mem.graph().read().name_target(spelling), Some(target));
        }
        mem.close().await.unwrap();
        assert!(store.rekey_canonical_keys(false).await.unwrap().skipped);
    }

    /// The three blocked cases of the names. Each time: the report names
    /// the rows and the SQL, nothing of the session is written, the session
    /// refuses to load, and after the documented `DELETE` and a second
    /// provision it loads.
    #[tokio::test]
    async fn a_blocked_session_is_left_whole_and_loads_after_the_documented_delete() {
        let _quiet = crate::test_util::quiet_logs();
        // The other concept's text; the second name row (spelling, old key,
        // whether it is bound to the other concept); what the report says;
        // and how many rows move once the name row is deleted.
        let cases: [(&str, &str, &str, bool, &str, usize); 3] = [
            // Two names, two targets, one new key.
            (
                "Another sentence there.",
                "lease-rule.",
                "leas rule.",
                true,
                "both have the key \"leas rule\" now",
                2,
            ),
            // A name whose new key a concept it is not bound to holds: that
            // concept is the name's own sentence without the full stop.
            (
                "first sentence here",
                "first sentence here.",
                "first here. sentenc",
                false,
                "the name is not bound to",
                0,
            ),
            // A name that trims to an id.
            (
                "Another sentence there.",
                "deadbeef.",
                "deadbeef.",
                false,
                "is an id once its outside marks are trimmed",
                2,
            ),
        ];
        for (other_text, spelling, old_key, on_other, says, moves) in cases {
            let (_dir, store) = fresh().await;
            let mem = open(&store, SESSION).await.unwrap();
            let (first, _) = derive(&mem, "First sentence here.", Logic).await;
            let (other, _) = derive(&mem, "Another sentence there.", Logic).await;
            assert!(mem.declare_name("lease-rule", first).unwrap());
            mem.close().await.unwrap();
            // The build before #374 held the other text as its own concept.
            sqlx::query("UPDATE concepts SET content = ? WHERE id = ?")
                .bind(other_text)
                .bind(other.to_string())
                .execute(store.pool())
                .await
                .unwrap();
            as_written_before_374(&store).await;
            sqlx::query(
                "INSERT INTO concept_names (session_id, name, name_key, node_id) \
                 VALUES (?, ?, ?, ?)",
            )
            .bind(SESSION)
            .bind(spelling)
            .bind(old_key)
            .bind(if on_other { other } else { first }.to_string())
            .execute(store.pool())
            .await
            .unwrap();
            let before = (
                keys(&store).await,
                table(
                    &store,
                    "SELECT name, name_key FROM concept_names ORDER BY name",
                )
                .await,
            );

            let plan = store.rekey_canonical_keys(false).await.unwrap();
            assert_eq!(plan.blocked.len(), 1, "{says}: {plan:?}");
            assert_eq!(plan.blocked[0].session_id, SESSION);
            assert!(plan.changes.is_empty() && plan.name_changes.is_empty());
            let line = crate::store::rekey::report(&plan);
            assert!(line.contains(says), "{says:?} in {line}");
            assert!(line.contains("DELETE FROM concept_names"), "{line}");
            assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
            let now = (
                keys(&store).await,
                table(
                    &store,
                    "SELECT name, name_key FROM concept_names ORDER BY name",
                )
                .await,
            );
            assert_eq!(now, before, "{says}: nothing of the session is written");
            // The load error gives the way out too.
            let refused = open(&store, SESSION).await.map(|_| ()).unwrap_err();
            let refused = refused.to_string();
            for part in ["`lambo provision`", "DELETE FROM concept_names"] {
                assert!(refused.contains(part), "{says}: {part} not in {refused}");
            }
            // Provision again: the same report, still nothing written.
            let again = store.rekey_canonical_keys(false).await.unwrap();
            assert_eq!(again.blocked, plan.blocked);

            // The way out the report and the docs give.
            let gone = sqlx::query(
                "DELETE FROM concept_names WHERE session_id = ? AND name_key = ? AND name = ?",
            )
            .bind(SESSION)
            .bind(old_key)
            .bind(spelling)
            .execute(store.pool())
            .await
            .unwrap();
            assert_eq!(gone.rows_affected(), 1);
            let plan = store.rekey_canonical_keys(false).await.unwrap();
            assert!(plan.blocked.is_empty(), "{says}: {plan:?}");
            assert_eq!(plan.changes.len(), moves, "{says}: {plan:?}");
            // The sentence with the full stop stays beside the one without.
            assert_eq!(plan.collisions.len(), usize::from(moves == 0));
            let mem = open(&store, SESSION).await.unwrap();
            assert_eq!(mem.graph().read().name_target("lease-rule"), Some(first));
            mem.close().await.unwrap();
        }
    }

    /// Every changed row is parked first. Two actions under the key one
    /// synonym row gave both, with and without a full stop: the second is
    /// set aside, and the first, whose order half is written again, takes
    /// the stored key the second had. Written without parking, the first
    /// update breaks the unique index and provision fails.
    #[tokio::test]
    async fn an_action_takes_the_stored_key_another_is_leaving() {
        let (_dir, store) = fresh().await;
        let sid = SessionId::from(SESSION);
        let ts = Timestamp::new(1_752_000_000, 0).unwrap();
        let origin = NodeId::new();
        let mut ids = [NodeId::new(), NodeId::new()];
        ids.sort_by_key(|id| id.to_string());
        let stored = |text: &str| action_key("release", &untrimmed_ordered_stems(text));
        let mut mutations = vec![plant_interaction(&sid, origin, None, ts)];
        for (id, text) in ids.iter().zip(["ship it.", "ship it"]) {
            let mut m = plant_concept(&sid, *id, origin, text, ConceptType::Resource, ts);
            if let Mutation::UpsertNode {
                node: NodeKind::Concept(c),
            } = &mut m
            {
                c.canonical_key = stored(text);
            }
            mutations.push(m);
        }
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
        set_marker(&store, Some(MARKER_301)).await;
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(plan.set_aside, [ids[1].to_string()], "{plan:?}");
        assert_eq!(plan.changes.len(), 2, "{plan:?}");
        assert_eq!(key_of(&store, "ship it.").await, stored("ship it"));
        assert_eq!(
            key_of(&store, "ship it").await,
            action_key(
                &placeholder_key(&ids[1].to_string()),
                &ordered_stems("ship it")
            )
        );
    }

    /// A synonym row whose target was the stored key of a concept, and
    /// which the current rule would read as another text, is pointed at the
    /// concept's content. A second provision finds nothing to do.
    #[tokio::test]
    async fn a_synonym_row_is_pointed_at_the_concept_it_led_to() {
        let (_dir, store) = store_before_374(&[("b (x y)", Logic)]).await;
        assert_eq!(key_of(&store, "b (x y)").await, "(x b y)");
        sqlx::query(
            "INSERT INTO synonyms (session_id, source_key, canonical_key) VALUES (?, ?, ?)",
        )
        .bind(SESSION)
        .bind("the pair")
        .bind("(x b y)")
        .execute(store.pool())
        .await
        .unwrap();
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert!(plan.is_clean(), "{plan:?}");
        assert_eq!(plan.synonym_changes.len(), 1, "{plan:?}");
        assert_eq!(
            table(&store, "SELECT source_key, canonical_key FROM synonyms").await,
            [("the pair".to_string(), "b (x y)".to_string())]
        );
        assert_eq!(
            store.rekey_canonical_keys(true).await.unwrap(),
            Default::default()
        );
    }

    async fn add_synonym(store: &SqliteStore, source: &str, target: &str) {
        sqlx::query(
            "INSERT INTO synonyms (session_id, source_key, canonical_key) VALUES (?, ?, ?)",
        )
        .bind(SESSION)
        .bind(source)
        .bind(target)
        .execute(store.pool())
        .await
        .unwrap();
    }

    /// The case of the review: `people table` led to the entity
    /// `The user table.` by its stored key `table. user`, which reads the
    /// same under both rules. The entity moves, and the text still reaches
    /// it after the upgrade.
    #[tokio::test]
    async fn a_synonym_text_reaches_its_entity_after_the_upgrade() {
        let (_dir, store) = store_before_374(&[("The user table.", Entity)]).await;
        assert_eq!(key_of(&store, "The user table.").await, "table. user");
        let id = id_of(&store, "The user table.").await;
        add_synonym(&store, "people table", "table. user").await;
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert!(plan.is_clean(), "{plan:?}");
        let mem = open(&store, SESSION).await.unwrap();
        let (reached, created) = derive(&mem, "people table", Entity).await;
        assert_eq!((reached.to_string(), created), (id, false));
        mem.close().await.unwrap();
    }

    /// What the report and the docs say to do about a synonym row that leads
    /// to no concept any more. Each of the three ends the report, and with a
    /// name the row's text reaches the concept again.
    #[tokio::test]
    async fn the_remedies_for_an_unresolved_synonym_row_work() {
        use crate::cli::names::{run, Action as Names, Args};
        let _quiet = crate::test_util::quiet_logs();
        for remedy in ["migrate", "assign", "delete"] {
            // No text gives this key any more: `(x b y)` reads as `x b y`.
            let (_dir, store) = store_before_374(&[("something else", Entity)]).await;
            sqlx::query("UPDATE concepts SET canonical_key = '(x b y)'")
                .execute(store.pool())
                .await
                .unwrap();
            let id = id_of(&store, "something else").await;
            add_synonym(&store, "the pair", "(x b y)").await;
            let listed = [(SESSION.to_string(), "the pair".to_string())];
            // It is listed until something is done about it.
            for _ in 0..2 {
                let plan = store.rekey_canonical_keys(false).await.unwrap();
                assert_eq!(plan.unresolved_synonyms, listed, "{remedy}: {plan:?}");
                assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_OPEN));
            }
            let target = NodeId(uuid::Uuid::parse_str(&id).unwrap());
            let action = match remedy {
                "migrate" => Some(Names::Migrate { pairs: Vec::new() }),
                "assign" => Some(Names::Assign {
                    name: "the pair".into(),
                    target,
                }),
                _ => None,
            };
            if let Some(action) = action {
                let mut args = Args {
                    session: SESSION.into(),
                    action,
                    apply: false,
                    expect_epoch: None,
                };
                let preview = run(store.as_ref(), args.clone()).await.unwrap();
                let preview: serde_json::Value = serde_json::from_str(&preview).unwrap();
                args.apply = true;
                args.expect_epoch = preview["source_epoch"].as_u64();
                run(store.as_ref(), args).await.unwrap();
            } else {
                let gone =
                    sqlx::query("DELETE FROM synonyms WHERE session_id = ? AND source_key = ?")
                        .bind(SESSION)
                        .bind("the pair")
                        .execute(store.pool())
                        .await
                        .unwrap();
                assert_eq!(gone.rows_affected(), 1);
            }
            let plan = store.rekey_canonical_keys(false).await.unwrap();
            assert!(plan.is_clean(), "{remedy}: {plan:?}");
            assert_eq!(marker(&store).await.as_deref(), Some(REKEY_MARKER_VALUE));
            let mem = open(&store, SESSION).await.unwrap();
            let (reached, created) = derive(&mem, "the pair", Entity).await;
            assert_eq!(created, remedy == "delete", "{remedy}");
            assert_eq!(reached == target, remedy != "delete", "{remedy}");
            mem.close().await.unwrap();
        }
    }

    /// A build before #374 that writes to an upgraded store does not find a
    /// sentence stored with a full stop when it is sent the sentence
    /// without, and one before #385 does not find an action. Each writes a
    /// second row, and the session does not load. The error names
    /// `lambo provision --rekey`, which sets one of the two aside, and the
    /// session loads.
    #[tokio::test]
    async fn the_load_error_after_an_old_writer_names_a_way_out_that_works() {
        let _quiet = crate::test_util::quiet_logs();
        for action in [false, true] {
            let (_dir, store) = fresh().await;
            let mem = open(&store, SESSION).await.unwrap();
            let text = "Drain it later.";
            if action {
                act(&mem, text);
            } else {
                derive(&mem, text, Logic).await;
            }
            let (spare, _) = derive(&mem, "something else", ConceptType::Resource).await;
            mem.close().await.unwrap();
            // What the old build writes, as its own row.
            sqlx::query(
                "UPDATE concepts SET content = ?, canonical_key = ?, concept_type = ? WHERE id = ?",
            )
            .bind("Drain it later")
            .bind(untrimmed_canonical_key("Drain it later", |_| None))
            .bind(if action { "Resource" } else { "Logic" })
            .bind(spare.to_string())
            .execute(store.pool())
            .await
            .unwrap();
            let refused = open(&store, SESSION).await.map(|_| ()).unwrap_err();
            let refused = refused.to_string();
            assert!(refused.contains("`lambo provision --rekey`"), "{refused}");
            assert!(
                store.rekey_canonical_keys(false).await.unwrap().skipped,
                "the store records a clean re-key"
            );
            let plan = store.rekey_canonical_keys(true).await.unwrap();
            assert_eq!(plan.set_aside.len(), 1, "{plan:?}");
            open(&store, SESSION).await.unwrap().close().await.unwrap();
        }
    }

    /// A blocked session does not hold back another session of the store.
    #[tokio::test]
    async fn a_blocked_session_does_not_block_another() {
        let _quiet = crate::test_util::quiet_logs();
        let (_dir, store) = fresh().await;
        for session in [SESSION, "other"] {
            let mem = open(&store, session).await.unwrap();
            let (id, _) = derive(&mem, "First sentence here.", Logic).await;
            assert!(mem.declare_name("lease-rule", id).unwrap());
            mem.close().await.unwrap();
        }
        as_written_before_374(&store).await;
        let target: String =
            sqlx::query_scalar("SELECT node_id FROM concept_names WHERE session_id = ?")
                .bind(SESSION)
                .fetch_one(store.pool())
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO concept_names (session_id, name, name_key, node_id) VALUES (?, ?, ?, ?)",
        )
        .bind(SESSION)
        .bind("deadbeef.")
        .bind("deadbeef.")
        .bind(target)
        .execute(store.pool())
        .await
        .unwrap();
        let plan = store.rekey_canonical_keys(false).await.unwrap();
        assert_eq!(plan.blocked.len(), 1, "{plan:?}");
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        open(&store, "other").await.unwrap().close().await.unwrap();
        assert!(open(&store, SESSION).await.is_err());
    }
}
