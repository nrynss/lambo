//! #374: random small stores as the builds before it wrote them, re-keyed.
//!
//! The seeds are fixed, so a failure repeats; the message carries the store.
//! What is checked of every store: a session that is not blocked loads, one
//! that is blocked is written nothing of and does not load, no text written
//! again makes a new concept unless its row is listed, a synonym row leads
//! to the label it led to or is listed, and a second run rewrites no synonym
//! row.

use std::collections::BTreeMap;

use super::*;
use crate::graph::canonical::{
    canonicalize, legacy_canonical_key, unfiltered_canonical_key, untrimmed_canonical_key,
    untrimmed_ordered_stems, CanonicalizeResult, TextKind,
};
use crate::graph::stored_key::{action_key, is_stored_label, lookup_key, StoredKey};
use crate::store::rekey::REKEY_MARKER_KEY;

const SESSION: &str = "random";

/// Stores per rule. The three together take about two seconds.
const STORES: u64 = 150;

type KeyRule = fn(&str) -> String;

/// The rules a store can have been written under, with the marker its
/// build recorded.
const RULES: [(KeyRule, &str); 3] = [
    (
        |t| untrimmed_canonical_key(t, |_| None),
        "301-empty-stems-dropped",
    ),
    (
        |t| unfiltered_canonical_key(t, |_| None),
        "148-identifier-tokens-verbatim",
    ),
    (|t| legacy_canonical_key(t, |_| None), "none"),
];

/// A multiplicative generator: the test needs repeatable, not good, numbers.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n
    }

    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[self.below(from.len())]
    }

    /// One to three words, often one of a few, with up to two outside marks.
    fn text(&mut self) -> String {
        const WORDS: [&str; 15] = [
            "lease", "leases", "renew", "A", "a", "the", "x.y", "''s", "users", "v2.", "go,",
            "./n", "src/f.rs", "is", "b",
        ];
        let words: Vec<&str> = (0..=self.below(3)).map(|_| self.pick(&WORDS)).collect();
        let mut text = words.join(self.pick(&[" ", " ", "-", "  "]));
        for _ in 0..self.below(3) {
            text = match self.below(9) {
                0 => format!("\"{text}\""),
                1 => format!("({text})"),
                2 => format!("`{text}`"),
                3..=5 => format!("{text}."),
                6 => format!("{text};"),
                7 => format!("{text},"),
                _ => text,
            };
        }
        text
    }
}

#[derive(Debug)]
struct Row {
    id: NodeId,
    content: String,
    key: String,
    kind: ConceptType,
    order: Vec<String>,
}

impl Row {
    fn is_label(&self) -> bool {
        is_stored_label(self.kind, &self.key)
    }
}

#[derive(Debug)]
struct OldStore {
    rows: Vec<Row>,
    synonyms: BTreeMap<String, String>,
    /// Spelling, stored key and target.
    names: Vec<(String, String, NodeId)>,
}

/// A store the build of `rule` could have written: no two rows are one
/// concept under it, and no name holds the key of a concept it is not bound
/// to.
fn old_store(rule: usize, r: &mut Random) -> OldStore {
    let key_of = RULES[rule].0;
    let mut synonyms = BTreeMap::new();
    let with_synonyms = r.below(2) == 0;
    if with_synonyms {
        for _ in 0..=r.below(2) {
            let (source, target) = (r.text().trim().to_string(), r.text());
            if source != target {
                synonyms.insert(source, target);
            }
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    for _ in 0..2 + r.below(7) {
        let content = r.text();
        let text = content.trim();
        let key = key_of(synonyms.get(text).map_or(text, String::as_str));
        let (kind, action) = match r.below(6) {
            0 => (ConceptType::Entity, false),
            1 => (ConceptType::Resource, false),
            // Action keys (#385) are younger than the first two rules.
            2 => (ConceptType::Resource, rule == 0),
            3 => (ConceptType::Logic, false),
            4 => (ConceptType::Constraint, false),
            _ => (ConceptType::Observation, false),
        };
        let row = Row {
            id: NodeId::new(),
            order: untrimmed_ordered_stems(&content),
            key: if action {
                action_key(&key, &untrimmed_ordered_stems(&content))
            } else {
                key.clone()
            },
            content,
            kind,
        };
        let observation = |x: &Row| x.kind == ConceptType::Observation;
        // Word order (#375) told two statements apart under the last rule
        // only.
        let same = |x: &Row| {
            lookup_key(&x.key) == key
                && (rule > 0 || (row.is_label() && x.is_label()) || x.order == row.order)
        };
        if !key.is_empty()
            && (observation(&row) || !rows.iter().any(|x| !observation(x) && same(x)))
        {
            rows.push(row);
        }
    }
    // Some rows hold their concept's stored key as the target.
    if with_synonyms && !rows.is_empty() && r.below(2) == 0 {
        let target = lookup_key(&rows[r.below(rows.len())].key).to_string();
        let source = r.text().trim().to_string();
        if !rows.iter().any(|x| x.content.trim() == source) {
            synonyms.insert(source, target);
        }
    }
    let mut names: Vec<(String, String, NodeId)> = Vec::new();
    // Durable names are younger than the first rule.
    for _ in 0..if rule == 2 || rows.is_empty() {
        0
    } else {
        r.below(4)
    } {
        let spelling = r.text().trim().to_string();
        let key = key_of(&spelling);
        let target = rows[r.below(rows.len())].id;
        let held = |x: &Row| x.id != target && lookup_key(&x.key) == key;
        if !key.is_empty() && !names.iter().any(|n| n.1 == key) && !rows.iter().any(held) {
            names.push((spelling, key, target));
        }
    }
    OldStore {
        rows,
        synonyms,
        names,
    }
}

async fn write(old: &OldStore, marker: &str) -> SqliteStore {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from(SESSION);
    let at = Timestamp::new(1_752_000_000, 0).unwrap();
    let origin = NodeId::new();
    let mut mutations = vec![plant_interaction(&sid, origin, None, at)];
    for row in &old.rows {
        let mut concept = plant_concept(&sid, row.id, origin, &row.content, row.kind, at);
        if let Mutation::UpsertNode {
            node: NodeKind::Concept(c),
        } = &mut concept
        {
            c.canonical_key = row.key.clone();
        }
        mutations.push(concept);
        mutations.push(Mutation::UpsertEdge {
            edge: Edge {
                id: NodeId::new(),
                session_id: sid.clone(),
                source: origin,
                target: row.id,
                edge_type: EdgeType::Derives,
                weight: 1.0,
                reinforcements: 0,
                created_at: at,
                last_reinforced: at,
                event_time: None,
            },
        });
    }
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations,
    };
    store.flush(&batch, None).await.unwrap();
    for (spelling, key, target) in &old.names {
        sqlx::query(
            "INSERT INTO concept_names (session_id, name, name_key, node_id) VALUES (?, ?, ?, ?)",
        )
        .bind(SESSION)
        .bind(spelling)
        .bind(key)
        .bind(target.to_string())
        .execute(store.pool())
        .await
        .unwrap();
    }
    for (source, target) in &old.synonyms {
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
    sqlx::query("UPDATE store_meta SET value = ? WHERE key = ?")
        .bind(marker)
        .bind(REKEY_MARKER_KEY)
        .execute(store.pool())
        .await
        .unwrap();
    store
}

/// Returns whether the session was blocked.
async fn check(rule: usize, old: &OldStore) -> bool {
    let store = write(old, RULES[rule].1).await;
    let sid = SessionId::from(SESSION);
    let plan = store.rekey_canonical_keys(false).await.unwrap();
    let says = format!("rule {rule}\n{old:#?}\n{plan:#?}");
    let loaded = load_session_async(&store, &sid).await;
    if !plan.blocked.is_empty() {
        assert_eq!(plan.writes(), 0, "{says}");
        assert!(loaded.is_err(), "a blocked session loads: {says}");
        return true;
    }
    let g = loaded.unwrap_or_else(|e| panic!("{e}: {says}")).graph;

    let listed = |id: NodeId| {
        let id = id.to_string();
        [&plan.collisions, &plan.set_aside, &plan.kept_empty]
            .iter()
            .any(|ids| ids.contains(&id))
    };
    for row in &old.rows {
        // An observation is always a concept of its own.
        if row.kind == ConceptType::Observation || listed(row.id) {
            continue;
        }
        let kind = if StoredKey::of(&row.key).is_action() {
            TextKind::Action
        } else {
            TextKind::Concept(row.kind)
        };
        let reached = canonicalize(&row.content, kind, &g);
        let created = matches!(&reached, Ok(r) if !matches!(r, CanonicalizeResult::Matched { .. }));
        assert!(!created, "{:?} is a new concept: {says}", row.content);
    }
    for (source, target) in &old.synonyms {
        let key_of = RULES[rule].0;
        // A name answered the text, and the row was not read for it.
        if old.names.iter().any(|n| n.1 == key_of(source))
            || plan.unresolved_synonyms.iter().any(|(_, s)| s == source)
        {
            continue;
        }
        let key = key_of(target);
        let led_to = |x: &&Row| x.is_label() && lookup_key(&x.key) == key;
        if let Some(label) = old.rows.iter().find(led_to) {
            let reached = canonicalize(source, ConceptType::Entity, &g);
            assert!(
                matches!(&reached, Ok(CanonicalizeResult::Matched { node, .. }) if *node == label.id),
                "{source:?} led to {:?} and is not listed: {reached:?}: {says}",
                label.content
            );
        }
    }

    let again = store.rekey_canonical_keys(true).await.unwrap();
    assert!(again.synonym_changes.is_empty(), "{again:#?}: {says}");
    assert!(again.blocked.is_empty(), "{again:#?}: {says}");
    load_session_async(&store, &sid).await.unwrap();
    false
}

#[tokio::test]
async fn random_old_stores_load_after_the_rekey_or_are_blocked() {
    let _quiet = crate::test_util::quiet_logs();
    for rule in 0..RULES.len() {
        let mut blocked = 0;
        for seed in 0..STORES {
            let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xab_cdef);
            let old = old_store(rule, &mut r);
            if !old.rows.is_empty() && check(rule, &old).await {
                blocked += 1;
            }
        }
        // The case is met, and it is not most of what is tested. A store of
        // the first rule has no names, so nothing blocks it.
        assert_eq!(blocked > 0, rule < 2, "rule {rule}: {blocked}");
        assert!(blocked < STORES / 4, "rule {rule}: {blocked}");
    }
}
