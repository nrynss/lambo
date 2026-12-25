//! Re-key stored concepts after the canonical-key rule changed: identifier
//! tokens stopped being stemmed (#148), and empty stems stopped reaching the
//! key (#301).
//!
//! Builds before #148 stemmed every token, so a stored concept whose content
//! holds an identifier token (`v2`, `2122de39e47e`, `src/main.rs`) carries a
//! key the current [`canonical_key`] no longer derives, and a new write of the
//! same text would mint a second concept. Builds before #301 kept the empty
//! stem Snowball English gives `''s`, so `''s-lease` was stored as `" leas"`,
//! where the current rule derives `leas`. `lambo provision` calls
//! [`crate::store::GraphStore::rekey_canonical_keys`], which reads every
//! concept's `(id, session, content, key, type)` and the synonyms, plans here,
//! and writes the plan in one transaction.
//!
//! The plan only touches a row whose stored key is exactly what one of the
//! old rules derives from its content (through the session's synonyms):
//! [`legacy_canonical_key`] (before #148, empty stems kept) or
//! [`unfiltered_canonical_key`] (from #148 up to #301). Anything else
//! (a repository-scoped Resource key, an action key (#385), a key a current
//! build wrote) is left alone, so a rerun finds nothing to do. An action
//! still holds the canonical key of its text against the rows that move
//! ([`crate::graph::stored_key::lookup_key`]), as a statement. That holds for
//! the rules above, which are all older than action keys. A later change to
//! the tokenizer or the stemmer must re-key actions too: a load compares the
//! order half of an action key with the content, so a session whose actions
//! keep the old order half would not load. Already-merged concepts stay
//! merged: the surviving concept keeps the content its first write gave it.
//!
//! A row whose new key would make it the same concept as another concept in
//! the session (possible only when a current build wrote that concept before
//! the re-key ran) keeps its old key and is reported, never merged. Since
//! #375 that means the other holds the key and either both are labels or the
//! two have one word order ([`crate::graph::canonical::same_concept`]): such
//! a pair would break the rule a load checks and, for two labels, the
//! stores' unique index. Two statements in different word orders may take
//! one new key. A row also keeps its old key when its staging placeholder
//! ([`placeholder_key`]) is one another concept already holds: keys are
//! caller-supplied, so the planner checks rather than assumes. So does a row
//! whose new key is the key of a durable name bound to another concept
//! ([`NameRow`]): the session would no longer load.
//!
//! A row whose new key would be empty (its text has only stopwords and empty
//! stems, such as `''s ''s`, which an old build stored as `" "`) also keeps
//! its old key and is reported ([`RekeyPlan::kept_empty`]): an empty key is
//! one no write accepts, and in the key index every stopword-only text would
//! resolve to that concept. Like a collision, such a row keeps the marker
//! from being recorded (fail closed), so every provision reports it until the
//! concept is retracted by its full id. It cannot be rewritten: a write of the
//! same text derives the empty key and is refused.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::graph::canonical::{
    canonical_key, legacy_canonical_key, ordered_stems, unfiltered_canonical_key,
};
use crate::graph::stored_key::{is_stored_label, lookup_key};
use crate::types::ConceptType;

/// One stored concept, as the re-key reads it. `id` is the adapter's id text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    pub id: String,
    pub session_id: String,
    pub content: String,
    pub canonical_key: String,
    /// The concept's type: an `Observation` is exempt from the
    /// one-concept-per-key rule, and two labels (an `Entity`, or a
    /// `Resource` whose key is not an action key) collide on the key alone
    /// where any other pair also needs one word order (#375, #385).
    pub concept_type: ConceptType,
}

impl KeyRow {
    fn observation(&self) -> bool {
        self.concept_type == ConceptType::Observation
    }
}

/// What holds a key during the plan: whether it is a label, and its order
/// sequence. Two of these under one key are the same concept when both are
/// labels or their sequences are equal (`same_concept`, on rows).
struct Held {
    label: bool,
    order: Vec<String>,
}

impl Held {
    fn of(row: &KeyRow) -> Self {
        Held {
            label: is_stored_label(row.concept_type, &row.canonical_key),
            order: ordered_stems(&row.content),
        }
    }

    fn same(&self, other: &Held) -> bool {
        (self.label && other.label) || self.order == other.order
    }
}

/// One stored durable name, as the re-key reads it: a name's key must not be
/// a concept key of another concept in the session, or the session no
/// longer loads. `node_id` is the adapter's id text, as [`KeyRow::id`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameRow {
    pub session_id: String,
    pub name_key: String,
    pub node_id: String,
}

/// One planned key change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyChange {
    pub id: String,
    pub old_key: String,
    pub new_key: String,
}

/// What the re-key will do (or did).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RekeyPlan {
    /// Rows to re-key, sorted by id.
    pub changes: Vec<KeyChange>,
    /// Rows that keep their old key because under the new one the row would
    /// be the same concept as another (or the row's staging placeholder is
    /// taken, or a durable name bound to another concept holds the new
    /// key), by id.
    pub collisions: Vec<String>,
    /// Rows that keep their old key because the current rule gives them the
    /// empty key, by id.
    pub kept_empty: Vec<String>,
    /// The store's `store_meta` marker ([`REKEY_MARKER_KEY`]) said a previous
    /// re-key finished clean, so nothing was read or planned (#171).
    pub skipped: bool,
}

/// The `store_meta` key a clean re-key records (#171), so the next
/// `lambo provision` skips the full concept scan.
///
/// Written in the re-key's own transaction, and only when it left no
/// collision and no row kept from an empty key behind
/// ([`RekeyPlan::is_clean`]): such a store is checked again on every
/// provision, since the operator may resolve it. Removed again by a forced
/// re-key (`lambo provision --rekey`) that finds one.
///
/// The marker records what this build did, not what every writer since has
/// done: a pre-#148 binary still writing to a Postgres or Cockroach store
/// after the re-key (a 0.6.0 cannot open a migrated SQLite store) writes
/// stemmed keys the skip will not see. `lambo provision --rekey` runs the
/// full pass whatever the marker says.
pub const REKEY_MARKER_KEY: &str = "canonical_key_rule";

impl RekeyPlan {
    /// Whether the pass left nothing behind, so the store may record
    /// [`REKEY_MARKER_KEY`]: no collision and no row kept from an empty key.
    /// Either one withdraws the marker, so every provision reports it again
    /// until the operator resolves it.
    pub fn is_clean(&self) -> bool {
        self.collisions.is_empty() && self.kept_empty.is_empty()
    }
}

/// The value [`REKEY_MARKER_KEY`] holds once every key follows the current
/// rule. It changed when #301 changed the rule, so a store whose marker a
/// build before #301 recorded is scanned once more.
pub const REKEY_MARKER_VALUE: &str = "301-empty-stems-dropped";

/// Plan the re-key. `synonyms` maps `(session_id, source_key)` to the
/// synonym's target text, as the `synonyms` table stores it; `names` are the
/// session's durable names, whose keys a concept may take only if the name
/// is bound to it.
pub fn plan_rekey(
    rows: &[KeyRow],
    synonyms: &HashMap<(String, String), String>,
    names: &[NameRow],
) -> RekeyPlan {
    let mut candidates: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut kept_empty: Vec<String> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        // The write path's raw lookup (trimmed, exact) before normalizing;
        // trimming the target again changes no token.
        let raw = r.content.trim();
        let effective = synonyms
            .get(&(r.session_id.clone(), raw.to_string()))
            .map_or(raw, String::as_str);
        if legacy_canonical_key(effective, |_| None) != r.canonical_key
            && unfiltered_canonical_key(effective, |_| None) != r.canonical_key
        {
            continue;
        }
        let new_key = canonical_key(effective, |_| None);
        if new_key == r.canonical_key {
            continue;
        }
        // Never write the empty key: no write accepts it, and the key index
        // would resolve every stopword-only text to this concept.
        if new_key.is_empty() {
            kept_empty.push(r.id.clone());
            continue;
        }
        candidates.insert(r.id.clone(), (i, new_key));
    }
    // A changed row parks on its placeholder between the two update passes.
    // Keys are caller-supplied, so a non-Observation concept in the same
    // session may already hold that placeholder; parking there would break
    // the unique index and roll the whole re-key back. Refuse such a row up
    // front (it keeps its old key and is reported).
    let all_keys: HashSet<(&str, &str)> = rows
        .iter()
        .filter(|r| !r.observation())
        .map(|r| (r.session_id.as_str(), r.canonical_key.as_str()))
        .collect();
    let mut refused: HashSet<String> = candidates
        .iter()
        .filter(|(id, (i, _))| {
            let r = &rows[*i];
            !r.observation()
                && all_keys.contains(&(r.session_id.as_str(), placeholder_key(id).as_str()))
        })
        .map(|(id, _)| id.clone())
        .collect();
    // A durable name's key is held by the concept it is bound to: a load
    // refuses a name whose key another concept carries (Observations
    // included), so a row whose new key is such a name's key is refused as
    // a collision. Names are not re-keyed, so this is fixed before the
    // fixpoint.
    for (id, (i, new_key)) in &candidates {
        let r = &rows[*i];
        if names
            .iter()
            .any(|n| n.session_id == r.session_id && n.name_key == *new_key && n.node_id != *id)
        {
            refused.insert(id.clone());
        }
    }
    // Fixpoint (Lean `Statement.rekeyRound`, `newlyRefused`): each round
    // starts by holding every non-Observation that keeps its key, under that
    // key, and takes the moving rows under their new keys in id order. A
    // moving row that would be the same concept as something already held
    // is refused, and then its own old key stays held too; any other is held
    // from then on. So rows may trade keys, and two statements in different
    // word orders may take one new key. The loop ends because the refused
    // set only grows. At its exit the plan's result passes the load check
    // (`Statement.rekey_plan_uniq`), given that the rows that keep their key
    // pass it among themselves, which a store that loaded does.
    let orders: HashMap<&str, Held> = rows
        .iter()
        .filter(|r| !r.observation())
        .map(|r| (r.id.as_str(), Held::of(r)))
        .collect();
    loop {
        let mut held: HashMap<(&str, &str), Vec<&Held>> = HashMap::new();
        for r in rows.iter().filter(|r| !r.observation()) {
            if !candidates.contains_key(&r.id) || refused.contains(&r.id) {
                // #385: an action holds the canonical key of its text.
                held.entry((&r.session_id, lookup_key(&r.canonical_key)))
                    .or_default()
                    .push(&orders[r.id.as_str()]);
            }
        }
        let mut changed = false;
        for (id, (i, new_key)) in &candidates {
            let r = &rows[*i];
            if r.observation() || refused.contains(id) {
                continue;
            }
            let mine = &orders[r.id.as_str()];
            let holders = held.entry((&r.session_id, new_key)).or_default();
            if holders.iter().any(|other| mine.same(other)) {
                refused.insert(id.clone());
                changed = true;
            } else {
                holders.push(mine);
            }
        }
        if !changed {
            break;
        }
    }
    kept_empty.sort();
    let mut plan = RekeyPlan {
        kept_empty,
        ..RekeyPlan::default()
    };
    for (id, (i, new_key)) in candidates {
        if refused.contains(&id) {
            plan.collisions.push(id);
        } else {
            plan.changes.push(KeyChange {
                id,
                old_key: rows[i].canonical_key.clone(),
                new_key,
            });
        }
    }
    plan
}

/// The placeholder a changed row holds between the two update passes, so no
/// intermediate state can trip the unique index (two rows trading keys). The
/// normaliser splits on `-`, so no derived key contains `lambo-rekey`; and
/// it is plain text, which Postgres accepts (it refuses NUL).
pub fn placeholder_key(id: &str) -> String {
    format!("~lambo-rekey~:{id}")
}

/// The first live lease among `(session, holder)` rows whose lease has not
/// expired, skipping the store's own reserved rows: an erased session's
/// tombstone never expires and a released row names no process, so neither
/// is a running holder.
pub fn first_live_holder(rows: &[(String, String)]) -> Option<&(String, String)> {
    rows.iter()
        .find(|(_, holder)| !crate::store::lease::is_reserved_holder(holder))
}

/// The refusal while a session is held: a live holder's graph still carries
/// the old keys and would flush them back (or mint a duplicate).
pub fn live_lease_err(session: &str, holder: &str, pending: usize) -> crate::types::StoreError {
    crate::types::StoreError::Capability(format!(
        "cannot re-key {pending} concept(s) to the current canonical-key rule (#148, #301) \
         while session {session:?} is held by {holder:?}: a running holder keeps the old \
         keys in memory. Stop every holder on this store, then rerun `lambo provision`"
    ))
}

/// The provision line for a plan that was applied.
pub fn report(plan: &RekeyPlan) -> String {
    if plan.skipped {
        return "canonical keys already follow the current rule (#148, #301; recorded in store_meta; \
                `lambo provision --rekey` checks every concept again)"
            .to_owned();
    }
    let mut out = format!(
        "re-keyed {} concept(s) to the current canonical-key rule (#148, #301)",
        plan.changes.len()
    );
    if !plan.collisions.is_empty() {
        out.push_str(&format!(
            "; {} kept their old key because under the new key they would be the same \
             concept as another (two labels, or two texts with one word order), or another \
             concept holds their re-key placeholder, or a durable name bound to another \
             concept holds the new key: {}",
            plan.collisions.len(),
            plan.collisions.join(", ")
        ));
    }
    if !plan.kept_empty.is_empty() {
        out.push_str(&format!(
            "; {} kept their old key because the current rule gives them an empty key \
             (text of only stopwords and empty stems, which no write accepts now; retract \
             them by these ids): {}",
            plan.kept_empty.len(),
            plan.kept_empty.join(", ")
        ));
    }
    out
}

/// #148 testkit, any durable adapter: plant `sid` with concepts keyed by the
/// pre-#148 rule (as an old build flushed them), and after the caller has
/// released its lease, re-key and check every key is the current rule's and a
/// rerun is a no-op. Other sessions in a shared live database may also be
/// re-keyed; the checks look only at `sid`.
#[cfg(all(test, any(feature = "store-sqlite", feature = "store-postgres")))]
pub(crate) mod testkit {
    use crate::time::Timestamp;

    use crate::graph::canonical::{canonical_key, legacy_canonical_key};
    use crate::store::GraphStore;
    use crate::types::{
        AgentId, CanonizationStatus, Concept, ConceptType, Interaction, Mutation, MutationBatch,
        Node, NodeId, SessionId,
    };

    pub(crate) const CONTENTS: [&str; 3] = ["2122de39e47", "release 2122de39e47e", "update users"];

    pub(crate) async fn plant_legacy(store: &dyn GraphStore, sid: &SessionId, token: Option<u64>) {
        let origin = NodeId::new();
        let mut mutations = vec![Mutation::UpsertNode {
            node: Node::Interaction(Interaction {
                event_time: None,
                id: origin,
                session_id: sid.clone(),
                agent_id: AgentId::new("rekey-test"),
                prompt_text: Some("q".into()),
                previous_id: None,
                created_at: Timestamp::now(),
            }),
        }];
        for content in CONTENTS {
            mutations.push(Mutation::UpsertNode {
                node: Node::Concept(Concept {
                    id: NodeId::new(),
                    session_id: sid.clone(),
                    content: content.into(),
                    canonical_key: legacy_canonical_key(content, |_| None),
                    concept_type: ConceptType::Entity,
                    origin_interaction: origin,
                    origin_agent: AgentId::new("rekey-test"),
                    created_at: Timestamp::now(),
                    access_count: 0,
                    last_accessed: None,
                    gc_survived: 0,
                    canonization_status: CanonizationStatus::None,
                    blast_radius: None,
                    last_demotion_time: None,
                    embedding: None,
                    human_confirmed: 0,
                    chunk_group_id: None,
                    embedding_source: None,
                }),
            });
        }
        store
            .flush(
                &MutationBatch {
                    mutations,
                    ..Default::default()
                },
                token,
            )
            .await
            .expect("flush the legacy-keyed session");
    }

    pub(crate) async fn check_rekeyed(store: &dyn GraphStore, sid: &SessionId) {
        let keys = |snap: crate::types::GraphSnapshot| {
            let mut k: Vec<(String, String)> = snap
                .concepts
                .into_iter()
                .map(|c| (c.content, c.canonical_key))
                .collect();
            k.sort();
            k
        };
        let before = keys(store.load_session(sid).await.expect("load"));
        assert_eq!(
            before[1].1, "2122de39e47 releas",
            "planted under the old rule"
        );
        // Forced: in a shared live database an earlier run may have recorded
        // the #171 marker, which would skip the scan this kit plants for.
        let plan = store.rekey_canonical_keys(true).await.expect("rekey");
        assert!(
            plan.changes
                .iter()
                .any(|c| c.new_key == "2122de39e47e releas"),
            "{plan:?}"
        );
        let after = keys(store.load_session(sid).await.expect("load"));
        for (content, key) in &after {
            assert_eq!(key, &canonical_key(content, |_| None), "{content}");
        }
        let again = store.rekey_canonical_keys(true).await.expect("rerun");
        assert!(
            again.changes.is_empty(),
            "a rerun re-keys nothing: {again:?}"
        );
        assert_eq!(keys(store.load_session(sid).await.expect("load")), after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, content: &str, key: &str) -> KeyRow {
        KeyRow {
            id: id.into(),
            session_id: "s".into(),
            content: content.into(),
            canonical_key: key.into(),
            concept_type: ConceptType::Entity,
        }
    }

    fn none() -> HashMap<(String, String), String> {
        HashMap::new()
    }

    #[test]
    fn identifier_rows_written_by_the_old_rule_are_rekeyed() {
        let rows = [
            row("a", "2122de39e47e", "2122de39e47"),
            row("b", "update users", "updat user"),
            row(
                "c",
                "deploy v2 schemas",
                &legacy_canonical_key("deploy v2 schemas", |_| None),
            ),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(
            plan.changes,
            vec![KeyChange {
                id: "a".into(),
                old_key: "2122de39e47".into(),
                new_key: "2122de39e47e".into(),
            }]
        );
        // `v2` was never changed by the stemmer, so `c` keeps its key.
        assert!(plan.collisions.is_empty());
    }

    #[test]
    fn a_rerun_and_foreign_keys_are_left_alone() {
        let rows = [
            // Already re-keyed.
            row("a", "2122de39e47e", "2122de39e47e"),
            // A repository-scoped Resource key: not the old rule's output.
            row(
                "b",
                "src/release.rs",
                "RepoResource:v1:[\"r\",\"src/release.rs\"]",
            ),
        ];
        assert_eq!(plan_rekey(&rows, &none(), &[]), RekeyPlan::default());
    }

    #[test]
    fn synonyms_are_followed_like_the_write_path() {
        let mut syn = none();
        syn.insert(
            ("s".into(), "release".into()),
            "release 2122de39e47e".into(),
        );
        let old = legacy_canonical_key("release", |r| {
            (r == "release").then_some("release 2122de39e47e")
        });
        let rows = [row("a", "release", &old)];
        let plan = plan_rekey(&rows, &syn, &[]);
        assert_eq!(plan.changes[0].new_key, "2122de39e47e releas");
    }

    #[test]
    fn a_taken_new_key_is_refused_and_reported_not_merged() {
        let rows = [
            row(
                "a",
                "build 2122de39e47e",
                &legacy_canonical_key("build 2122de39e47e", |_| None),
            ),
            // Written by a current build before provision ran.
            row("z", "build 2122de39e47e", "2122de39e47e build"),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert!(plan.changes.is_empty());
        assert_eq!(plan.collisions, vec!["a".to_string()]);
        // Another session is independent.
        let mut other = rows.clone();
        other[1].session_id = "t".into();
        assert_eq!(plan_rekey(&other, &none(), &[]).changes.len(), 1);
        // Observations are exempt from uniqueness, so they are re-keyed.
        let mut obs = rows.clone();
        obs[0].concept_type = ConceptType::Observation;
        assert_eq!(plan_rekey(&obs, &none(), &[]).changes.len(), 1);
    }

    /// #301: a key a build from #148 up to #301 wrote (identifier unstemmed,
    /// empty stem kept) is recognised and re-keyed, though the pre-#148 rule
    /// would stem the identifier and not match it.
    #[test]
    fn a_key_with_an_empty_stem_is_rekeyed() {
        let content = "''s build 2122de39e47e";
        let stored = unfiltered_canonical_key(content, |_| None);
        assert_eq!(stored, " 2122de39e47e build");
        assert_ne!(legacy_canonical_key(content, |_| None), stored);
        let rows = [
            row("a", content, &stored),
            // Written before #148: the legacy rule matches.
            row("b", "''s-lease", " leas"),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(
            plan.changes,
            vec![
                KeyChange {
                    id: "a".into(),
                    old_key: " 2122de39e47e build".into(),
                    new_key: "2122de39e47e build".into(),
                },
                KeyChange {
                    id: "b".into(),
                    old_key: " leas".into(),
                    new_key: "leas".into(),
                },
            ]
        );
        assert!(plan.collisions.is_empty() && plan.kept_empty.is_empty());
        // A rerun over the re-keyed rows finds nothing to do.
        let rekeyed = [
            row("a", content, "2122de39e47e build"),
            row("b", "''s-lease", "leas"),
        ];
        assert_eq!(plan_rekey(&rekeyed, &none(), &[]), RekeyPlan::default());
    }

    /// A row whose new key is a durable name's key bound to another concept
    /// is refused and reported: the session would no longer load. A name
    /// bound to the row itself does not block it, and neither does one in
    /// another session.
    #[test]
    fn a_new_key_held_by_another_concepts_name_is_a_collision() {
        let rows = [row("a", "''s-lease", " leas")];
        let name = |session: &str, node: &str| NameRow {
            session_id: session.into(),
            name_key: "leas".into(),
            node_id: node.into(),
        };
        let plan = plan_rekey(&rows, &none(), &[name("s", "b")]);
        assert!(plan.changes.is_empty(), "{plan:?}");
        assert_eq!(plan.collisions, vec!["a".to_string()]);
        assert!(!plan.is_clean());
        // An Observation is refused too: a load checks every concept.
        let mut obs = rows.clone();
        obs[0].concept_type = ConceptType::Observation;
        assert_eq!(
            plan_rekey(&obs, &none(), &[name("s", "b")]).collisions,
            vec!["a".to_string()]
        );
        // Its own name, or another session's, does not block it.
        for names in [[name("s", "a")], [name("t", "b")]] {
            let plan = plan_rekey(&rows, &none(), &names);
            assert_eq!(plan.changes.len(), 1, "{plan:?}");
            assert!(plan.is_clean());
        }
    }

    /// A row refused because of a name keeps its old key, which then blocks
    /// another candidate whose new key is that old key (the cascade).
    #[test]
    fn a_name_refusal_cascades_to_a_candidate_wanting_its_old_key() {
        // `a` (written before #148) would move "2122de39e47" ->
        // "2122de39e47e"; `b` (written before #301) would move
        // " 2122de39e47" -> "2122de39e47", the key `a` gives up.
        let b_old = unfiltered_canonical_key("2122de39e47 ''s", |_| None);
        assert_eq!(b_old, " 2122de39e47");
        let rows = [
            row("a", "2122de39e47e", "2122de39e47"),
            row("b", "2122de39e47 ''s", &b_old),
        ];
        // Without a name both move: `a` frees the key `b` takes.
        let free = plan_rekey(&rows, &none(), &[]);
        assert_eq!(free.changes.len(), 2, "{free:?}");
        assert!(free.is_clean());
        // A name on another concept holds `a`'s new key: `a` keeps
        // "2122de39e47", so `b` cannot take it either.
        let name = NameRow {
            session_id: "s".into(),
            name_key: "2122de39e47e".into(),
            node_id: "n".into(),
        };
        let plan = plan_rekey(&rows, &none(), std::slice::from_ref(&name));
        assert!(plan.changes.is_empty(), "{plan:?}");
        assert_eq!(plan.collisions, vec!["a".to_string(), "b".to_string()]);
    }

    /// #301: a row whose current key would be empty keeps its old key and is
    /// reported, never written as `""` (the key index would resolve every
    /// stopword-only text to it).
    #[test]
    fn an_empty_new_key_is_kept_and_reported() {
        let rows = [
            row("a", "''s ''s", " "),
            row("b", "''s the ''s", " "),
            // A current key that is already empty is not this case.
            row("c", "the", ""),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert!(plan.changes.is_empty(), "{plan:?}");
        assert!(plan.collisions.is_empty());
        assert_eq!(plan.kept_empty, vec!["a".to_string(), "b".to_string()]);
        let line = report(&plan);
        assert!(line.contains("2 kept their old key"), "{line}");
        assert!(line.contains("empty key"), "{line}");
        assert!(line.ends_with("a, b"), "{line}");
    }

    /// Two rows written by two older builds, whose old keys differ and whose
    /// new key is one: `a` before #148 (identifier stemmed), `b` from #148
    /// up to #301 (empty stem kept).
    fn two_rows_onto_one_key(b_content: &str) -> [KeyRow; 2] {
        let a = "build 2122de39e47e";
        let rows = [
            row("a", a, &legacy_canonical_key(a, |_| None)),
            row(
                "b",
                b_content,
                &unfiltered_canonical_key(b_content, |_| None),
            ),
        ];
        assert_ne!(rows[0].canonical_key, rows[1].canonical_key);
        assert_eq!(
            canonical_key(a, |_| None),
            canonical_key(b_content, |_| None)
        );
        rows
    }

    fn typed(mut rows: [KeyRow; 2], a: ConceptType, b: ConceptType) -> [KeyRow; 2] {
        rows[0].concept_type = a;
        rows[1].concept_type = b;
        rows
    }

    /// #375 (`Statement.rekey_plan_cases`): two statements in different word
    /// orders take one new key; in the same order the second keeps its old
    /// key and is reported; two labels collide in any order.
    #[test]
    fn two_statements_in_different_orders_take_one_new_key() {
        use ConceptType::{Constraint, Entity, Logic, Observation, Resource};
        let reordered = || two_rows_onto_one_key("2122de39e47e ''s build");
        let same_order = || two_rows_onto_one_key("build ''s 2122de39e47e");
        assert_ne!(
            ordered_stems(&reordered()[0].content),
            ordered_stems(&reordered()[1].content)
        );
        assert_eq!(
            ordered_stems(&same_order()[0].content),
            ordered_stems(&same_order()[1].content)
        );

        for (a, b) in [
            (Logic, Logic),
            (Logic, Constraint),
            (Entity, Logic),
            (Logic, Resource),
        ] {
            let plan = plan_rekey(&typed(reordered(), a, b), &none(), &[]);
            assert_eq!(plan.changes.len(), 2, "{a:?} {b:?}: {plan:?}");
            assert!(plan.is_clean());
            assert_eq!(plan.changes[0].new_key, plan.changes[1].new_key);
            // One word order is one concept, whatever the types.
            let plan = plan_rekey(&typed(same_order(), a, b), &none(), &[]);
            assert_eq!(plan.changes.len(), 1, "{a:?} {b:?}: {plan:?}");
            assert_eq!(plan.collisions, vec!["b".to_string()]);
        }
        // Two labels are one concept on the key alone.
        for (a, b) in [(Entity, Entity), (Entity, Resource), (Resource, Resource)] {
            for rows in [reordered(), same_order()] {
                let plan = plan_rekey(&typed(rows, a, b), &none(), &[]);
                assert_eq!(plan.changes.len(), 1, "{a:?} {b:?}: {plan:?}");
                assert_eq!(plan.collisions, vec!["b".to_string()]);
                assert!(!plan.is_clean());
            }
        }
        // An Observation neither holds a key nor is refused one.
        for (a, b) in [
            (Observation, Logic),
            (Logic, Observation),
            (Observation, Entity),
        ] {
            let plan = plan_rekey(&typed(same_order(), a, b), &none(), &[]);
            assert_eq!(plan.changes.len(), 2, "{a:?} {b:?}: {plan:?}");
        }
    }

    /// #385: the re-key never moves an action key, which no older rule
    /// wrote, and an action holds the canonical key of its text by word
    /// order: a legacy row may take that key in another word order and is
    /// refused it in the action's own.
    #[test]
    fn an_action_keeps_its_key_and_holds_its_lookup_key_by_word_order() {
        use crate::graph::stored_key::action_key;
        let action_text = "2122de39e47e build";
        let new_key = canonical_key(action_text, |_| None);
        let mut action = row(
            "act",
            action_text,
            &action_key(&new_key, &ordered_stems(action_text)),
        );
        action.concept_type = ConceptType::Resource;
        let plan = plan_rekey(std::slice::from_ref(&action), &none(), &[]);
        assert!(plan.changes.is_empty() && plan.is_clean(), "{plan:?}");

        for (legacy_text, taken) in [("build 2122de39e47e", true), (action_text, false)] {
            let mut legacy = row(
                "old",
                legacy_text,
                &legacy_canonical_key(legacy_text, |_| None),
            );
            legacy.concept_type = ConceptType::Resource;
            assert_ne!(legacy.canonical_key, new_key);
            let plan = plan_rekey(&[action.clone(), legacy], &none(), &[]);
            if taken {
                assert_eq!(plan.changes.len(), 1, "{plan:?}");
                assert_eq!(plan.changes[0].id, "old");
                assert_eq!(plan.changes[0].new_key, new_key);
                assert!(plan.is_clean());
            } else {
                assert!(plan.changes.is_empty(), "{plan:?}");
                assert_eq!(plan.collisions, vec!["old".to_string()]);
            }
        }
    }

    /// #375: a row that keeps its key holds it by word order too. A
    /// statement may take a key a current build's statement already holds
    /// in another order, and not in its own.
    #[test]
    fn a_held_key_refuses_only_the_same_concept() {
        let a = "build 2122de39e47e";
        let legacy = legacy_canonical_key(a, |_| None);
        let held = |content: &str, ty: ConceptType| {
            let mut z = row("z", content, "2122de39e47e build");
            z.concept_type = ty;
            let mut moving = row("a", a, &legacy);
            moving.concept_type = ConceptType::Logic;
            plan_rekey(&[moving, z], &none(), &[])
        };
        // Written by a current build in the other order: both hold the key.
        let plan = held("2122de39e47e build", ConceptType::Logic);
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert!(plan.is_clean());
        // In the same order, or as a statement against a label in its own
        // order: a collision.
        for (content, ty) in [
            ("the build 2122de39e47e", ConceptType::Constraint),
            ("build 2122de39e47e", ConceptType::Entity),
        ] {
            let plan = held(content, ty);
            assert!(plan.changes.is_empty(), "{content:?}: {plan:?}");
            assert_eq!(plan.collisions, vec!["a".to_string()]);
        }
        // A label in another order does not hold the key against a statement.
        assert_eq!(
            held("2122de39e47e build", ConceptType::Entity)
                .changes
                .len(),
            1
        );
    }

    #[test]
    fn an_occupied_placeholder_is_refused_before_any_update() {
        let legacy = legacy_canonical_key("build 2122de39e47e", |_| None);
        let rows = [
            row("a", "build 2122de39e47e", &legacy),
            // A caller-supplied key that happens to be a's staging placeholder.
            row("p", "anything", &placeholder_key("a")),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert!(plan.changes.is_empty(), "{plan:?}");
        assert_eq!(plan.collisions, vec!["a".to_string()]);
        // Another session's placeholder text does not block it.
        let mut other = rows.clone();
        other[1].session_id = "t".into();
        assert_eq!(plan_rekey(&other, &none(), &[]).changes.len(), 1);
        // An Observation holding it is exempt from the index.
        let mut obs = rows.clone();
        obs[1].concept_type = ConceptType::Observation;
        assert_eq!(plan_rekey(&obs, &none(), &[]).changes.len(), 1);
    }
}
