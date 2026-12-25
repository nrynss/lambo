//! Re-key a store after the identity rule changed: identifier tokens stopped
//! being stemmed (#148), empty stems stopped reaching the key (#301), and
//! identity stopped reading the outside marks of a text (#374).
//!
//! `lambo provision` calls
//! [`crate::store::GraphStore::rekey_canonical_keys`], which reads every
//! concept's `(id, session, content, key, type)`, the synonym rows and the
//! durable names, plans here ([`plan_rekey`]), and writes the plan in one
//! transaction. Lean: `formal/LamboProofs/Statement/Spec.lean` and
//! `Proofs.lean`, section "The re-key" (`planRows`, `planNames`,
//! `storedAfter`; `rekey_plan_load`, `rekey_names_load`,
//! `rekey_action_rows`).
//!
//! #374 changed the key and the order sequence of nearly every stored
//! sentence (one that ends in a full stop), so unlike the two older changes
//! this one is not optional: a store that was not re-keyed is refused at
//! attach ([`marker_admits`]). Each session is planned by itself, in four
//! steps.
//!
//! 1. **Durable names** take the key their spelling has now
//!    ([`crate::graph::names::name_key`]). Two spellings of one name on one
//!    concept that now share a key are folded into one row
//!    ([`RekeyPlan::folded_names`]).
//! 2. **Concepts.** A row is a candidate when its stored key is one an older
//!    rule derives from its text, through the session's synonyms
//!    ([`legacy_canonical_key`] before #148, [`unfiltered_canonical_key`] up
//!    to #301, [`untrimmed_canonical_key`] up to #374), or is the row's own
//!    placeholder ([`placeholder_key`]), where an earlier run set it aside.
//!    A candidate moves to the key its text has now unless it would then be
//!    the same concept as another ([`crate::graph::canonical::same_concept`]:
//!    one key, and both labels or one word order), or a durable name bound
//!    to another concept holds that key, or the key would be empty. Such a
//!    row keeps its old key and is reported, never merged
//!    ([`RekeyPlan::collisions`], [`RekeyPlan::kept_empty`]). A key no rule
//!    derives (a repository-scoped path, a key a synonym row gave that is
//!    gone since) is left alone.
//! 3. **Actions** (#385). The canonical half of an action key moves as a
//!    plain key does. The order half is written again from the content, for
//!    every action, because a load compares it with the content. A row whose
//!    order half is neither the sequence the rule before #374 gives nor the
//!    one the rule gives now is left and reported
//!    ([`RekeyPlan::stale_actions`]); its session does not load.
//! 4. **Rows that stay.** The order sequence changed, so two rows that keep
//!    their key can be one concept now (`renew lease.` and `renew lease`
//!    under the key one synonym row gave both). The later one by id is set
//!    aside on its placeholder and reported ([`RekeyPlan::set_aside`]). It
//!    is a candidate in the next run and gets its key once the other row is
//!    gone.
//!
//! Then **synonym rows**: a row whose target text no longer gives the key
//! of the concept it led to is pointed at that concept's content
//! ([`RekeyPlan::synonym_changes`]), or reported when that does not give
//! the key either, or when it led to several concepts that now have
//! different keys ([`RekeyPlan::unresolved_synonyms`]). A row whose source
//! text is a durable name is passed over: the name answers that text before
//! any row does ([`crate::graph::Graph::name_for_text`]), so a name is how
//! an operator settles a reported row. What a row led to is read under the
//! rule its store was keyed by, so only the run that first re-keys a store
//! rewrites rows; a later one ([`plan_rekey_from`]) reports a row again as
//! long as its text reaches nothing.
//!
//! Nothing is merged or deleted, except the second spelling of a folded
//! name. A row that keeps an old key is still found by recall and by id;
//! writing its text again reaches the other concept.
//!
//! **A blocked session** ([`RekeyPlan::blocked`]) has nothing written:
//! a name that [`name_key`](crate::graph::names::name_key) now refuses, two
//! names bound to two concepts that now share a key, a name whose new key
//! another concept holds, or a row that holds another row's placeholder
//! (a key no rule derives). Which name gives way is the operator's choice:
//! delete one `concept_names` row and provision again. Other sessions of
//! the store are not affected.
//!
//! Every row whose stored key changes is parked on its placeholder between
//! the two update passes, actions included, so no intermediate state trips
//! the unique index: rows may trade keys, and an action whose order half is
//! written again can take the stored key another action is leaving.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::graph::canonical::{
    canonical_key, legacy_canonical_key, ordered_stems, unfiltered_canonical_key,
    untrimmed_canonical_key, untrimmed_ordered_stems,
};
use crate::graph::stored_key::{action_key, is_stored_label, StoredKey};
use crate::types::{ConceptType, GraphSnapshot};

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
/// sequence under the current rule. Two of these under one key are the same
/// concept when both are labels or their sequences are equal
/// (`same_concept`, on rows).
struct Held {
    label: bool,
    order: Vec<String>,
}

impl Held {
    fn same(&self, other: &Held) -> bool {
        (self.label && other.label) || self.order == other.order
    }
}

/// One stored durable name, as the re-key reads it. `node_id` is the
/// adapter's id text, as [`KeyRow::id`]; `name` is the spelling the key is
/// derived from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameRow {
    pub session_id: String,
    pub name_key: String,
    pub node_id: String,
    pub name: String,
}

/// One planned key change of a concept: the whole stored keys, so an
/// action's are action keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyChange {
    pub id: String,
    pub old_key: String,
    pub new_key: String,
}

/// One planned key change of a durable name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameChange {
    pub session_id: String,
    pub name: String,
    pub old_key: String,
    pub new_key: String,
}

/// A second spelling of one name on one concept: under the current rule it
/// has the key of the spelling `kept`, so its row is removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldedName {
    pub session_id: String,
    pub name: String,
    pub old_key: String,
    pub kept: String,
}

/// A synonym row, by session and source text; with its target texts when
/// the row is rewritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SynonymChange {
    pub session_id: String,
    pub source_key: String,
    pub old_target: String,
    pub new_target: String,
}

/// Why a session was left as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// `name_key` refuses the spelling now: it trims to an id (`deadbeef.`).
    NameRefused { name: String, name_key: String },
    /// Two names bound to two concepts have one key now.
    NamesShareKey {
        name: String,
        name_key: String,
        other: String,
        new_key: String,
    },
    /// A concept that is not the name's target holds the name's new key.
    NameKeyHeld {
        name: String,
        name_key: String,
        new_key: String,
        concept: String,
    },
    /// The concept `holder` is stored under the placeholder of `id`.
    PlaceholderTaken { id: String, holder: String },
}

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Blocked::NameRefused { name, name_key } => write!(
                f,
                "the name {name:?} (name_key {name_key:?}) is an id once its outside marks \
                 are trimmed, which no name may be"
            ),
            Blocked::NamesShareKey {
                name,
                name_key,
                other,
                new_key,
            } => write!(
                f,
                "the names {name:?} (name_key {name_key:?}) and {other:?} are bound to two \
                 concepts and both have the key {new_key:?} now"
            ),
            Blocked::NameKeyHeld {
                name,
                name_key,
                new_key,
                concept,
            } => write!(
                f,
                "the name {name:?} (name_key {name_key:?}) has the key {new_key:?} now, which \
                 concept {concept} holds and the name is not bound to"
            ),
            Blocked::PlaceholderTaken { id, holder } => write!(
                f,
                "concept {holder} is stored under the re-key placeholder of concept {id}"
            ),
        }
    }
}

/// A session of which nothing was written, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedSession {
    pub session_id: String,
    pub reasons: Vec<Blocked>,
}

/// What the re-key will do (or did).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RekeyPlan {
    /// Concept rows to re-key, sorted by id.
    pub changes: Vec<KeyChange>,
    /// Rows that keep their old key because under the new one the row would
    /// be the same concept as another, or a durable name bound to another
    /// concept holds the new key, by id.
    pub collisions: Vec<String>,
    /// Rows that keep their old key because the current rule gives them the
    /// empty key, by id.
    pub kept_empty: Vec<String>,
    /// Rows on their placeholder key after this run, by id: they kept their
    /// key and are now the same concept as an earlier row that kept the
    /// same key. A row an earlier run set aside is here again until the
    /// key of its text is free.
    pub set_aside: Vec<String>,
    /// Actions left as they are because the order half of their key is not
    /// a sequence the content gives, or the key is not on a Resource, by
    /// id. Their sessions do not load.
    pub stale_actions: Vec<String>,
    /// Durable names to re-key.
    pub name_changes: Vec<NameChange>,
    /// Second spellings of one name, removed.
    pub folded_names: Vec<FoldedName>,
    /// Synonym rows pointed at the content of the concept they led to.
    pub synonym_changes: Vec<SynonymChange>,
    /// Synonym rows that no longer lead to the concept they led to, as
    /// `(session, source text)`. Binding the source text as a durable name
    /// settles one, and so does deleting it.
    pub unresolved_synonyms: Vec<(String, String)>,
    /// Sessions of which nothing was written.
    pub blocked: Vec<BlockedSession>,
    /// The store's `store_meta` marker ([`REKEY_MARKER_KEY`]) said a previous
    /// re-key finished clean, so nothing was read or planned (#171).
    pub skipped: bool,
}

/// The `store_meta` key the re-key records its result under.
///
/// Written in the re-key's own transaction: [`REKEY_MARKER_VALUE`] when the
/// pass left nothing behind ([`RekeyPlan::is_clean`]), and
/// [`REKEY_MARKER_OPEN`] when it reported something. A fresh store gets the
/// clean value when its schema is created. The next `lambo provision` skips
/// the scan only for the clean value (#171); an open store is checked again
/// on every provision, since the operator may have resolved what was
/// reported. `lambo provision --rekey` runs the full pass whatever the
/// marker says.
///
/// Attach reads it too (#374, [`marker_admits`]): a store with no marker, or
/// with one an older rule recorded, is refused until it is provisioned.
///
/// The marker records what this build did, not what every writer since has
/// done: an older binary that still writes to the store after the re-key
/// writes keys of its own rule, which neither the skip nor the attach check
/// sees. Upgrade every process on a store together, and run
/// `lambo provision --rekey` after a mistake.
pub const REKEY_MARKER_KEY: &str = "canonical_key_rule";

/// The value [`REKEY_MARKER_KEY`] holds once every key follows the current
/// rule. It changes whenever the rule does (#301, #374), so a store whose
/// marker an older build recorded is scanned again, and refused at attach
/// until then.
pub const REKEY_MARKER_VALUE: &str = "374-outer-marks";

/// The value [`REKEY_MARKER_KEY`] holds when the re-key ran under the
/// current rule and reported something it left behind.
pub const REKEY_MARKER_OPEN: &str = "374-outer-marks:open";

/// Whether a store whose marker is `marker` may be attached to: its keys
/// were re-keyed under the current rule, cleanly or with a report.
pub fn marker_admits(marker: Option<&str>) -> bool {
    matches!(marker, Some(REKEY_MARKER_VALUE | REKEY_MARKER_OPEN))
}

/// The attach refusal for a store that was not re-keyed under the current
/// rule (#374). `store` names the adapter.
pub fn not_rekeyed_err(store: &str, marker: Option<&str>) -> crate::types::StoreError {
    let found = match marker {
        None => "it records no re-key".to_string(),
        Some(other) => format!("it records the rule {other:?}"),
    };
    crate::types::StoreError::Capability(format!(
        "{store} store's canonical keys were not re-keyed to the rule of this build \
         ({REKEY_MARKER_VALUE}; {found}): since #374 a text is the same concept with and \
         without its final full stop, comma or semicolon and its outside quotes or brackets, \
         and concepts stored under the earlier rule would not be found. Stop every holder on \
         this store, upgrade every process that uses it, and run `lambo provision` against it, \
         then retry"
    ))
}

impl RekeyPlan {
    /// Whether the pass left nothing behind, so the store may record
    /// [`REKEY_MARKER_VALUE`]; otherwise it records [`REKEY_MARKER_OPEN`]
    /// and every provision reports again until the operator resolves it.
    /// A folded name and a rewritten synonym row are done, not left behind.
    pub fn is_clean(&self) -> bool {
        self.collisions.is_empty()
            && self.kept_empty.is_empty()
            && self.set_aside.is_empty()
            && self.stale_actions.is_empty()
            && self.unresolved_synonyms.is_empty()
            && self.blocked.is_empty()
    }

    /// The marker value this pass records.
    pub fn marker(&self) -> &'static str {
        if self.is_clean() {
            REKEY_MARKER_VALUE
        } else {
            REKEY_MARKER_OPEN
        }
    }

    /// Whether the plan writes anything but the marker.
    pub fn writes(&self) -> usize {
        self.changes.len()
            + self.name_changes.len()
            + self.folded_names.len()
            + self.synonym_changes.len()
    }
}

/// Whether every key of `snapshot` is one the current rule derives, so that
/// a store that holds only this snapshot may record [`REKEY_MARKER_VALUE`]:
/// provision would write nothing and report nothing. `lambo session split`
/// asks it of each target, whose rows may come from a JSON export of any
/// age.
pub fn follows_current_rule(snapshot: &GraphSnapshot) -> bool {
    let session = &snapshot.session_id.0;
    let mut rows: Vec<KeyRow> = snapshot
        .concepts
        .iter()
        .map(|c| KeyRow {
            id: c.id.0.to_string(),
            session_id: session.clone(),
            content: c.content.clone(),
            canonical_key: c.canonical_key.clone(),
            concept_type: c.concept_type,
        })
        .collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let synonyms = snapshot
        .synonyms
        .iter()
        .map(|s| {
            let key = (session.clone(), s.source_key.clone());
            (key, s.canonical_key.clone())
        })
        .collect();
    let names: Vec<NameRow> = snapshot
        .names
        .iter()
        .map(|n| NameRow {
            session_id: session.clone(),
            name_key: n.name_key.clone(),
            node_id: n.node_id.0.to_string(),
            name: n.name.clone(),
        })
        .collect();
    let plan = plan_rekey(&rows, &synonyms, &names);
    plan.writes() == 0 && plan.is_clean()
}

/// One concept row during the plan of its session.
struct Planned<'a> {
    row: &'a KeyRow,
    /// The key the row is looked up under as stored.
    lookup: &'a str,
    action: bool,
    /// An action the plan leaves alone.
    stale: bool,
    /// The lookup key the row may move to.
    wants: Option<String>,
    held: Held,
}

/// Plan the re-key of a store an older rule keyed. `rows` are every concept
/// in id order; `synonyms` maps `(session_id, source_key)` to the synonym's
/// target text, as the `synonyms` table stores it; `names` are the durable
/// names.
pub fn plan_rekey(
    rows: &[KeyRow],
    synonyms: &HashMap<(String, String), String>,
    names: &[NameRow],
) -> RekeyPlan {
    plan_rekey_from(None, rows, synonyms, names)
}

/// [`plan_rekey`] for a store whose marker is `marker`. When it is one of
/// the current rule's ([`marker_admits`]), an earlier run settled what each
/// synonym row leads to, so none is rewritten: read again under the old
/// rule, a row could be pointed at another concept that has the old key
/// now.
pub fn plan_rekey_from(
    marker: Option<&str>,
    rows: &[KeyRow],
    synonyms: &HashMap<(String, String), String>,
    names: &[NameRow],
) -> RekeyPlan {
    let rekeyed = marker_admits(marker);
    let mut sessions: BTreeSet<&str> = rows.iter().map(|r| r.session_id.as_str()).collect();
    sessions.extend(names.iter().map(|n| n.session_id.as_str()));
    sessions.extend(synonyms.keys().map(|(s, _)| s.as_str()));
    let mut plan = RekeyPlan::default();
    for session in sessions {
        let rows: Vec<&KeyRow> = rows.iter().filter(|r| r.session_id == session).collect();
        let names: Vec<&NameRow> = names.iter().filter(|n| n.session_id == session).collect();
        let synonyms: BTreeMap<&str, &str> = synonyms
            .iter()
            .filter(|((s, _), _)| s == session)
            .map(|((_, source), target)| (source.as_str(), target.as_str()))
            .collect();
        plan_session(session, rekeyed, &rows, &synonyms, &names, &mut plan);
    }
    plan.changes.sort_by(|a, b| a.id.cmp(&b.id));
    for ids in [
        &mut plan.collisions,
        &mut plan.kept_empty,
        &mut plan.set_aside,
        &mut plan.stale_actions,
    ] {
        ids.sort();
    }
    plan
}

/// The plan of one session, added to `plan`; for a blocked session only its
/// [`BlockedSession`].
fn plan_session(
    session: &str,
    rekeyed: bool,
    rows: &[&KeyRow],
    synonyms: &BTreeMap<&str, &str>,
    names: &[&NameRow],
    plan: &mut RekeyPlan,
) {
    let mut blocked: Vec<Blocked> = Vec::new();
    let mut kept_empty: Vec<String> = Vec::new();

    // Step 1, first half: the key each name's spelling has now.
    let name_keys: Vec<Option<String>> = names
        .iter()
        .map(|n| crate::graph::names::name_key(&n.name).ok())
        .collect();
    for (i, n) in names.iter().enumerate() {
        let Some(key) = &name_keys[i] else {
            blocked.push(Blocked::NameRefused {
                name: n.name.clone(),
                name_key: n.name_key.clone(),
            });
            continue;
        };
        if let Some(j) = (0..names.len())
            .find(|&j| name_keys[j].as_ref() == Some(key) && names[j].node_id != n.node_id)
        {
            blocked.push(Blocked::NamesShareKey {
                name: n.name.clone(),
                name_key: n.name_key.clone(),
                other: names[j].name.clone(),
                new_key: key.clone(),
            });
        }
    }

    // Steps 2 and 3, first half: what each row is and where it may move.
    let planned: Vec<Planned<'_>> = rows
        .iter()
        .map(|&row| {
            let stored = StoredKey::of(&row.canonical_key);
            let lookup = stored.lookup();
            let new_order = ordered_stems(&row.content);
            let stale = match stored {
                StoredKey::Action { order, .. } => {
                    row.concept_type != ConceptType::Resource
                        || (order != new_order.join(" ")
                            && order != untrimmed_ordered_stems(&row.content).join(" "))
                }
                _ => false,
            };
            let scoped = matches!(stored, StoredKey::Scoped(_));
            // The write path's raw lookup (trimmed, exact) before
            // normalizing; trimming the target again changes no token.
            let raw = row.content.trim();
            let effective = synonyms.get(raw).copied().unwrap_or(raw);
            let old_form = legacy_canonical_key(effective, |_| None) == lookup
                || unfiltered_canonical_key(effective, |_| None) == lookup
                || untrimmed_canonical_key(effective, |_| None) == lookup
                || lookup == placeholder_key(&row.id);
            let mut wants = None;
            if !stale && !scoped && old_form {
                let new_key = canonical_key(effective, |_| None);
                if new_key == lookup {
                    // Already under the current rule.
                } else if new_key.is_empty() {
                    // Never write the empty key: no write accepts it, and the
                    // key index would resolve every stopword-only text to
                    // this concept.
                    kept_empty.push(row.id.clone());
                } else {
                    wants = Some(new_key);
                }
            }
            Planned {
                row,
                lookup,
                action: stored.is_action(),
                stale,
                wants,
                held: Held {
                    label: is_stored_label(row.concept_type, &row.canonical_key),
                    order: new_order,
                },
            }
        })
        .collect();

    // A row that holds the placeholder of another: no rule derives such a
    // key, and parking the other row there would break the unique index.
    let by_lookup: HashMap<&str, &str> = planned
        .iter()
        .map(|p| (p.lookup, p.row.id.as_str()))
        .collect();
    for p in &planned {
        if let Some(&holder) = by_lookup.get(placeholder_key(&p.row.id).as_str())
            && holder != p.row.id
        {
            blocked.push(Blocked::PlaceholderTaken {
                id: p.row.id.clone(),
                holder: holder.to_string(),
            });
        }
    }

    // A durable name's key is held by the concept it is bound to: a load
    // refuses a name whose key another concept carries (Observations
    // included), so a row whose new key is such a name's new key is refused
    // as a collision.
    let mut refused: HashSet<&str> = HashSet::new();
    for p in &planned {
        let Some(new_key) = &p.wants else { continue };
        if (0..names.len())
            .any(|i| name_keys[i].as_ref() == Some(new_key) && names[i].node_id != p.row.id)
        {
            refused.insert(&p.row.id);
        }
    }
    // Fixpoint (Lean `Statement.rekeyRound`, `newlyRefused`): each round
    // starts by holding every non-Observation that keeps its key, under that
    // key, and takes the moving rows under their new keys in id order. A
    // moving row that would be the same concept as something already held
    // is refused, and then its own old key stays held too; any other is held
    // from then on. So rows may trade keys, and two statements in different
    // word orders may take one new key. The loop ends because the refused
    // set only grows.
    loop {
        let mut held: HashMap<&str, Vec<&Held>> = HashMap::new();
        for p in planned.iter().filter(|p| !p.row.observation()) {
            if p.wants.is_none() || refused.contains(p.row.id.as_str()) {
                // #385: an action holds the canonical key of its text.
                held.entry(p.lookup).or_default().push(&p.held);
            }
        }
        let mut changed = false;
        for p in planned.iter().filter(|p| !p.row.observation()) {
            let Some(new_key) = &p.wants else { continue };
            if refused.contains(p.row.id.as_str()) {
                continue;
            }
            let holders = held.entry(new_key.as_str()).or_default();
            if holders.iter().any(|other| p.held.same(other)) {
                refused.insert(&p.row.id);
                changed = true;
            } else {
                holders.push(&p.held);
            }
        }
        if !changed {
            break;
        }
    }
    let moves = |p: &Planned<'_>| p.wants.is_some() && !refused.contains(p.row.id.as_str());

    // Step 4 (Lean `Statement.setAside`): of the rows that stay, in id
    // order, one that is now the same concept as an earlier one is set
    // aside. A stale action and a scoped path hold their key and are never
    // moved.
    let mut aside: HashSet<&str> = HashSet::new();
    {
        let mut held: HashMap<&str, Vec<&Held>> = HashMap::new();
        let stays = |p: &&Planned<'_>| !p.row.observation() && !moves(p);
        for p in planned.iter().filter(stays).filter(|p| p.stale) {
            held.entry(p.lookup).or_default().push(&p.held);
        }
        for p in planned.iter().filter(stays).filter(|p| !p.stale) {
            let holders = held.entry(p.lookup).or_default();
            if holders.iter().any(|other| p.held.same(other)) {
                aside.insert(&p.row.id);
            } else {
                holders.push(&p.held);
            }
        }
    }

    // The key each row is looked up under after the plan.
    let final_lookup = |p: &Planned<'_>| -> String {
        if aside.contains(p.row.id.as_str()) {
            placeholder_key(&p.row.id)
        } else if moves(p) {
            p.wants.clone().expect("a moving row has a new key")
        } else {
            p.lookup.to_string()
        }
    };

    // Step 1, second half: a name whose new key a concept other than its
    // target holds after steps 2 to 4.
    let finals: Vec<String> = planned.iter().map(&final_lookup).collect();
    for (i, n) in names.iter().enumerate() {
        let Some(key) = &name_keys[i] else { continue };
        if let Some(j) =
            (0..planned.len()).find(|&j| finals[j] == *key && planned[j].row.id != n.node_id)
        {
            blocked.push(Blocked::NameKeyHeld {
                name: n.name.clone(),
                name_key: n.name_key.clone(),
                new_key: key.clone(),
                concept: planned[j].row.id.clone(),
            });
        }
    }

    if !blocked.is_empty() {
        plan.blocked.push(BlockedSession {
            session_id: session.to_string(),
            reasons: blocked,
        });
        return;
    }

    // The concept rows: every stored key that changes.
    plan.kept_empty.extend(kept_empty);
    for (p, lookup) in planned.iter().zip(&finals) {
        let id = p.row.id.as_str();
        if p.stale {
            plan.stale_actions.push(id.to_string());
            continue;
        }
        // One an earlier run set aside and that cannot move yet, too.
        if *lookup == placeholder_key(id) {
            plan.set_aside.push(id.to_string());
        } else if p.wants.is_some() && !moves(p) {
            plan.collisions.push(id.to_string());
        }
        let new_key = if p.action {
            action_key(lookup, &p.held.order)
        } else {
            lookup.clone()
        };
        if new_key != p.row.canonical_key {
            plan.changes.push(KeyChange {
                id: id.to_string(),
                old_key: p.row.canonical_key.clone(),
                new_key,
            });
        }
    }

    // The names (Lean `Statement.planNames`): each on the key its spelling
    // has now. Of several rows with one new key, which are bound to one
    // concept here, the one that already holds the key stays, else the
    // first by spelling.
    let mut by_key: BTreeMap<&str, Vec<&NameRow>> = BTreeMap::new();
    for (i, n) in names.iter().enumerate() {
        let key = name_keys[i].as_deref().expect("no name is blocked");
        by_key.entry(key).or_default().push(n);
    }
    for (new_key, mut group) in by_key {
        group.sort_by_key(|n| (n.name_key != new_key, n.name.as_str()));
        let kept = group[0];
        if kept.name_key != new_key {
            plan.name_changes.push(NameChange {
                session_id: session.to_string(),
                name: kept.name.clone(),
                old_key: kept.name_key.clone(),
                new_key: new_key.to_string(),
            });
        }
        for n in &group[1..] {
            plan.folded_names.push(FoldedName {
                session_id: session.to_string(),
                name: n.name.clone(),
                old_key: n.name_key.clone(),
                kept: kept.name.clone(),
            });
        }
    }

    // Synonym rows. A write of a row's source text is keyed by the row's
    // target text. Where the concepts that key led to do not have the key
    // the target gives now, the row is pointed at the content of one of
    // them, which gives their key. The key of the target alone does not
    // tell: a target that is a stored key can read the same under both rules
    // (`table. user`) while the concept it is the key of moved.
    for (&source, &target) in synonyms {
        let old_key = untrimmed_canonical_key(target, |_| None);
        let new_key = canonical_key(target, |_| None);
        let mut led_to: Vec<usize> = (0..planned.len())
            .filter(|&i| planned[i].lookup == old_key || planned[i].lookup == target)
            .collect();
        // A synonym joins labels (#375), so where the key had a label and a
        // statement, the row led to the label.
        if led_to.iter().any(|&i| planned[i].held.label) {
            led_to.retain(|&i| planned[i].held.label);
        }
        // A name that answers the source text comes before the row. One that
        // did not under the earlier rule (`lease-rule.` for `lease-rule`)
        // and is bound to another concept takes the text over: the first
        // re-key says so, and after it the text is the name's.
        let source_key = canonical_key(source, |_| None);
        let mut answers = (0..names.len())
            .filter(|&i| name_keys[i].as_deref() == Some(source_key.as_str()))
            .map(|i| names[i])
            .peekable();
        if answers.peek().is_some() {
            let before = [
                untrimmed_canonical_key(source, |_| None),
                unfiltered_canonical_key(source, |_| None),
                legacy_canonical_key(source, |_| None),
            ];
            let settled = rekeyed
                || led_to.is_empty()
                || answers.any(|n| {
                    before.contains(&n.name_key)
                        || led_to.iter().any(|&i| planned[i].row.id == n.node_id)
                });
            if !settled {
                plan.unresolved_synonyms
                    .push((session.to_string(), source.to_string()));
            }
            continue;
        }
        let keys: BTreeSet<&str> = led_to.iter().map(|&i| finals[i].as_str()).collect();
        if keys.is_empty() || keys.iter().all(|k| *k == new_key) {
            continue;
        }
        if rekeyed {
            let reaches = |(p, key): (&Planned<'_>, &String)| p.held.label && *key == new_key;
            if !planned.iter().zip(&finals).any(reaches) {
                plan.unresolved_synonyms
                    .push((session.to_string(), source.to_string()));
            }
            continue;
        }
        let content = (keys.len() == 1)
            .then(|| {
                led_to
                    .iter()
                    .map(|&i| planned[i].row.content.trim())
                    .find(|c| {
                        !synonyms.contains_key(c)
                            && keys.contains(canonical_key(c, |_| None).as_str())
                    })
            })
            .flatten();
        match content {
            Some(content) => plan.synonym_changes.push(SynonymChange {
                session_id: session.to_string(),
                source_key: source.to_string(),
                old_target: target.to_string(),
                new_target: content.to_string(),
            }),
            None => plan
                .unresolved_synonyms
                .push((session.to_string(), source.to_string())),
        }
    }
}

/// The statement that removes one durable name, for an operator: provision
/// and the load errors print it.
pub const DELETE_NAME_ROW: &str = "`DELETE FROM concept_names WHERE session_id = '<session>' \
     AND name_key = '<name_key>' AND name = '<name>'`";

/// The statement that removes one legacy synonym row. Nothing else reads or
/// writes the row.
const DELETE_SYNONYM_ROW: &str =
    "`DELETE FROM synonyms WHERE session_id = '<session>' AND source_key = '<text>'`";

/// The placeholder a changed row holds between the two update passes, so no
/// intermediate state can trip the unique index (two rows trading keys),
/// and the key a row that was set aside keeps. The normaliser splits on `-`,
/// so no derived key contains `lambo-rekey`; and it is plain text, which
/// Postgres accepts (it refuses NUL).
pub fn placeholder_key(id: &str) -> String {
    format!("~lambo-rekey~:{id}")
}

/// Where a durable name's row is parked between the two update passes:
/// two names may trade keys. `old_key` is unique in its session, and no
/// name key holds `lambo-rekey`.
pub fn name_placeholder_key(old_key: &str) -> String {
    format!("~lambo-rekey~:name:{old_key}")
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
/// the old keys and would flush them back (or mint a duplicate). It comes
/// before the plan and also when nothing would change, because the run
/// records the marker, and a store that records the clean value is not
/// checked again.
pub fn live_lease_err(session: &str, holder: &str) -> crate::types::StoreError {
    crate::types::StoreError::Capability(format!(
        "cannot re-key this store to the current canonical-key rule (#148, #301, #374) \
         while session {session:?} is held by {holder:?}: a running holder keeps the old \
         keys in memory. Stop every holder on this store, then rerun `lambo provision`"
    ))
}

/// The provision line for a plan that was applied. Blocked sessions come
/// first.
pub fn report(plan: &RekeyPlan) -> String {
    if plan.skipped {
        return "canonical keys already follow the current rule (#148, #301, #374; recorded in \
                store_meta; `lambo provision --rekey` checks every concept again)"
            .to_owned();
    }
    let mut out = String::new();
    if !plan.blocked.is_empty() {
        out.push_str(&format!(
            "{} session(s) BLOCKED and left as they were, so they will not load: ",
            plan.blocked.len()
        ));
        for (i, b) in plan.blocked.iter().enumerate() {
            if i > 0 {
                out.push_str("; ");
            }
            let reasons: Vec<String> = b.reasons.iter().map(Blocked::to_string).collect();
            out.push_str(&format!(
                "session {:?}: {}",
                b.session_id,
                reasons.join(", and ")
            ));
        }
        out.push_str(&format!(
            ". To unblock a session, choose the name that gives way, delete its row \
             ({DELETE_NAME_ROW}), and run `lambo provision` again. "
        ));
    }
    out.push_str(&format!(
        "re-keyed {} concept(s), {} durable name(s) and {} synonym row(s) to the current \
         canonical-key rule (#148, #301, #374)",
        plan.changes.len(),
        plan.name_changes.len(),
        plan.synonym_changes.len()
    ));
    if !plan.folded_names.is_empty() {
        let folded: Vec<String> = plan
            .folded_names
            .iter()
            .map(|f| {
                format!(
                    "{:?} into {:?} (session {:?})",
                    f.name, f.kept, f.session_id
                )
            })
            .collect();
        out.push_str(&format!(
            "; {} second spelling(s) of a durable name removed, each bound to the concept its \
             first spelling is bound to: {}",
            folded.len(),
            folded.join(", ")
        ));
    }
    if !plan.collisions.is_empty() {
        out.push_str(&format!(
            "; {} kept their old key because under the new key they would be the same \
             concept as another (two labels, or two texts with one word order), or a durable \
             name bound to another concept holds the new key: {}",
            plan.collisions.len(),
            plan.collisions.join(", ")
        ));
    }
    if !plan.set_aside.is_empty() {
        out.push_str(&format!(
            "; {} are set aside under a placeholder key because they are the same concept as \
             another one now. Leaving them is safe: each is still found by recall and by its \
             id. To end the report, retract one of the two by its id (`Memory::retract`; no \
             command does it), then provision again: {}",
            plan.set_aside.len(),
            plan.set_aside.join(", ")
        ));
    }
    if !plan.kept_empty.is_empty() {
        out.push_str(&format!(
            "; {} kept their old key because the current rule gives them an empty key \
             (text of only stopwords and empty stems, which no write accepts now). Leaving \
             them is safe; `Memory::retract` removes one by its id: {}",
            plan.kept_empty.len(),
            plan.kept_empty.join(", ")
        ));
    }
    if !plan.stale_actions.is_empty() {
        out.push_str(&format!(
            "; {} action(s) were left as they are because the word order in their key is not \
             that of their content, so their sessions will not load: {}",
            plan.stale_actions.len(),
            plan.stale_actions.join(", ")
        ));
    }
    if !plan.unresolved_synonyms.is_empty() {
        let rows: Vec<String> = plan
            .unresolved_synonyms
            .iter()
            .map(|(session, source)| format!("{source:?} (session {session:?})"))
            .collect();
        out.push_str(&format!(
            "; {} synonym row(s) no longer lead to the concept they led to, so a write of \
             such a text does not reach it: {}. For each, bind the text to the concept you \
             mean (`lambo names assign --session <session> --name '<text>' --target <full \
             concept id>`), or drop the row ({DELETE_SYNONYM_ROW}), and provision again. A \
             text that is now a spelling of a durable name reaches that name's concept, and \
             the next run does not list its row",
            rows.len(),
            rows.join(", ")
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
            name: "lease".into(),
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
            name: "2122de39e47e".into(),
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
            // An Observation: two other rows under one key with no word
            // between them would be one concept, which no store holds.
            KeyRow {
                concept_type: ConceptType::Observation,
                ..row("b", "''s the ''s", " ")
            },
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

    /// #385: an action key the current rule wrote is left as it is, and an
    /// action holds the canonical key of its text by word order: a legacy
    /// row may take that key in another word order and is refused it in the
    /// action's own.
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

    /// A row that holds another row's placeholder, a key no rule derives,
    /// blocks its session: nothing of it is planned, and the report names
    /// both rows. A row on its own placeholder does not.
    #[test]
    fn a_taken_placeholder_blocks_the_session() {
        let legacy = legacy_canonical_key("build 2122de39e47e", |_| None);
        let rows = [
            row("a", "build 2122de39e47e", &legacy),
            // A caller-supplied key that happens to be a's placeholder.
            row("p", "anything", &placeholder_key("a")),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert!(
            plan.changes.is_empty() && plan.collisions.is_empty(),
            "{plan:?}"
        );
        assert_eq!(
            plan.blocked,
            vec![BlockedSession {
                session_id: "s".into(),
                reasons: vec![Blocked::PlaceholderTaken {
                    id: "a".into(),
                    holder: "p".into()
                }],
            }]
        );
        assert!(!plan.is_clean());
        let line = report(&plan);
        assert!(line.starts_with("1 session(s) BLOCKED"), "{line}");
        assert!(line.contains("placeholder of concept a"), "{line}");
        // Another session's row does not block it, and is not blocked by it.
        let mut other = rows.clone();
        other[1].session_id = "t".into();
        let plan = plan_rekey(&other, &none(), &[]);
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert!(plan.blocked.is_empty());
    }

    fn typed_row(id: &str, content: &str, key: &str, ty: ConceptType) -> KeyRow {
        KeyRow {
            concept_type: ty,
            ..row(id, content, key)
        }
    }

    /// A row as the build before #374 stored it.
    fn before(id: &str, content: &str, ty: ConceptType) -> KeyRow {
        typed_row(id, content, &untrimmed_canonical_key(content, |_| None), ty)
    }

    /// An action as the build before #374 stored it.
    fn action_before(id: &str, content: &str) -> KeyRow {
        typed_row(
            id,
            content,
            &action_key(
                &untrimmed_canonical_key(content, |_| None),
                &untrimmed_ordered_stems(content),
            ),
            ConceptType::Resource,
        )
    }

    fn name(spelling: &str, node: &str) -> NameRow {
        NameRow {
            session_id: "s".into(),
            name_key: untrimmed_canonical_key(spelling, |_| None),
            node_id: node.into(),
            name: spelling.into(),
        }
    }

    /// The rows of a session after the plan, as `(id, stored key)`.
    fn apply(rows: &[KeyRow], plan: &RekeyPlan) -> Vec<KeyRow> {
        rows.iter()
            .map(|r| {
                let mut r = r.clone();
                if let Some(c) = plan.changes.iter().find(|c| c.id == r.id) {
                    assert_eq!(c.old_key, r.canonical_key);
                    r.canonical_key = c.new_key.clone();
                }
                r
            })
            .collect()
    }

    /// #374: a sentence that ends in a full stop moves to the key of the
    /// sentence without it, whatever its type, and a second run finds
    /// nothing to do.
    #[test]
    fn a_sentence_with_a_full_stop_is_rekeyed() {
        use ConceptType::{Entity, Logic, Observation};
        let rows = [
            before("a", "renew the writer lease.", Logic),
            before("b", "\"single writer\"", Entity),
            before("c", "the flag is on.", Logic),
            before("d", "it broke;", Observation),
            before("e", "src/foo.rs.", Entity),
        ];
        assert_eq!(rows[0].canonical_key, "lease. renew writer");
        let plan = plan_rekey(&rows, &none(), &[]);
        let moved: Vec<(&str, &str)> = plan
            .changes
            .iter()
            .map(|c| (c.id.as_str(), c.new_key.as_str()))
            .collect();
        assert_eq!(
            moved,
            [
                ("a", "leas renew writer"),
                ("b", "singl writer"),
                ("d", "broke it")
            ]
        );
        assert!(plan.is_clean(), "{plan:?}");
        assert_eq!(plan.marker(), REKEY_MARKER_VALUE);
        let after = apply(&rows, &plan);
        assert_eq!(plan_rekey(&after, &none(), &[]), RekeyPlan::default());
    }

    /// The collision table, concept rows. Two labels with one new key: the
    /// later by id keeps its old key. Two statements with one key and one
    /// order: the same. Two statements with one key and two orders: both
    /// move. A row that stays wins against a row that moves, whatever the
    /// ids.
    #[test]
    fn rows_that_become_one_concept_are_reported_not_merged() {
        use ConceptType::{Entity, Logic};
        for ty in [Entity, Logic] {
            let rows = [
                before("a", "renew the lease.", ty),
                before("b", "renew the lease;", ty),
            ];
            let plan = plan_rekey(&rows, &none(), &[]);
            assert_eq!(plan.changes.len(), 1, "{ty:?}: {plan:?}");
            assert_eq!(plan.changes[0].id, "a");
            assert_eq!(plan.collisions, ["b"]);
            assert_eq!(plan.marker(), REKEY_MARKER_OPEN);
            // The next run reports it again and changes nothing.
            let after = apply(&rows, &plan);
            let again = plan_rekey(&after, &none(), &[]);
            assert!(again.changes.is_empty(), "{again:?}");
            assert_eq!(again.collisions, ["b"]);
            // Once the other row is gone it takes its key.
            let alone = plan_rekey(&after[1..], &none(), &[]);
            assert_eq!(alone.changes.len(), 1, "{alone:?}");
            assert!(alone.is_clean());
        }
        // The row without the full stop stays, so the one with it is refused.
        let rows = [
            before("a", "renew the lease.", Logic),
            before("b", "renew the lease", Logic),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert!(plan.changes.is_empty(), "{plan:?}");
        assert_eq!(plan.collisions, ["a"]);
        // One key, two orders: both move.
        let rows = [
            before("a", "migrate A to B.", Logic),
            before("b", "migrate B to A.", Logic),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(plan.changes.len(), 2, "{plan:?}");
        assert_eq!(plan.changes[0].new_key, plan.changes[1].new_key);
        assert!(plan.is_clean());
    }

    /// Step 4. Two statements under the key one synonym row gave both, with
    /// and without a full stop, had two orders and have one now. Neither is
    /// a candidate, so no round sees them: the later is set aside on its
    /// placeholder. The next run takes it up again; it stays there while
    /// the other row does, and gets its key back once that row is gone.
    #[test]
    fn two_rows_that_stay_and_are_now_one_concept() {
        use ConceptType::Logic;
        let rows = [
            typed_row("a", "renew lease.", "lease", Logic),
            typed_row("b", "renew lease", "lease", Logic),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(
            plan.changes,
            [KeyChange {
                id: "b".into(),
                old_key: "lease".into(),
                new_key: placeholder_key("b"),
            }]
        );
        assert_eq!(plan.set_aside, ["b"]);
        assert!(plan.collisions.is_empty());
        assert_eq!(plan.marker(), REKEY_MARKER_OPEN);
        assert!(report(&plan).contains("set aside"), "{}", report(&plan));

        let after = apply(&rows, &plan);
        // `b` wants the key of its own text now, which nothing holds.
        let again = plan_rekey(&after, &none(), &[]);
        assert_eq!(again.changes.len(), 1, "{again:?}");
        assert_eq!(again.changes[0].new_key, "leas renew");
        assert!(again.blocked.is_empty(), "its own placeholder is free");

        // While a row that is the same concept holds that key, it stays.
        let mut held = after.clone();
        held[0].canonical_key = "leas renew".into();
        let stays = plan_rekey(&held, &none(), &[]);
        assert!(stays.changes.is_empty(), "{stays:?}");
        // Under the same name as the run that put it there.
        assert_eq!(stays.set_aside, ["b"]);
        assert!(stays.collisions.is_empty());
    }

    /// Step 3. An action's order half is written again from the content,
    /// and the canonical half moves as a plain key does. A second run finds
    /// nothing to do.
    #[test]
    fn an_action_with_a_full_stop_gets_both_halves_again() {
        let text = "Renewed the writer lease.";
        let rows = [action_before("a", text), action_before("b", "ship it")];
        assert_eq!(
            rows[0].canonical_key,
            "Action:v1:lease. renew writer\trenew writer lease."
        );
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(
            plan.changes,
            [KeyChange {
                id: "a".into(),
                old_key: rows[0].canonical_key.clone(),
                new_key: "Action:v1:leas renew writer\trenew writer leas".into(),
            }]
        );
        assert_eq!(
            plan.changes[0].new_key,
            action_key(&canonical_key(text, |_| None), &ordered_stems(text))
        );
        assert!(plan.is_clean());
        let after = apply(&rows, &plan);
        assert_eq!(plan_rekey(&after, &none(), &[]), RekeyPlan::default());
    }

    /// An action whose canonical half a synonym row gave keeps that half and
    /// still gets its order half again. Two of them, with and without a full
    /// stop, are one concept now: the second is set aside, and the first
    /// takes the stored key the second had, which is why every changed row
    /// is parked first.
    #[test]
    fn an_action_keeps_a_half_no_rule_derives_and_is_set_aside_like_any_row() {
        let stored = |content: &str| action_key("release", &untrimmed_ordered_stems(content));
        let rows = [
            typed_row("a", "ship it.", &stored("ship it."), ConceptType::Resource),
            typed_row("b", "ship it", &stored("ship it"), ConceptType::Resource),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(plan.set_aside, ["b"]);
        assert_eq!(plan.changes.len(), 2, "{plan:?}");
        assert_eq!(plan.changes[0].new_key, rows[1].canonical_key);
        assert_eq!(
            plan.changes[1].new_key,
            action_key(&placeholder_key("b"), &ordered_stems("ship it"))
        );
    }

    /// An action whose order half is no sequence its content gives, or an
    /// action key on another type, is left and reported.
    #[test]
    fn a_stale_action_is_left_and_reported() {
        let mut wrong_order = action_before("a", "Renewed the writer lease.");
        wrong_order.canonical_key = action_key("lease. renew writer", &["lease".to_string()]);
        let mut wrong_type = action_before("b", "ship it.");
        wrong_type.concept_type = ConceptType::Logic;
        let rows = [
            wrong_order,
            wrong_type,
            before("c", "other text.", ConceptType::Logic),
        ];
        let plan = plan_rekey(&rows, &none(), &[]);
        assert_eq!(plan.stale_actions, ["a", "b"]);
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert_eq!(plan.changes[0].id, "c");
        assert_eq!(plan.marker(), REKEY_MARKER_OPEN);
        assert!(report(&plan).contains("will not load"), "{}", report(&plan));
    }

    /// Step 1. A name takes the key its spelling has now. A concept may move
    /// onto the key of a name bound to it, and is refused the key of a name
    /// bound to another concept.
    #[test]
    fn a_durable_name_takes_the_key_of_its_spelling() {
        use ConceptType::Logic;
        let rows = [
            before("a", "The single writer lease.", Logic),
            before("b", "the single writer lease;", Logic),
        ];
        let names = [
            name("\"single writer lease\"", "a"),
            name("other-name.", "a"),
        ];
        assert_eq!(names[0].name_key, "\"singl lease\" writer");
        let plan = plan_rekey(&rows, &none(), &names);
        assert_eq!(
            plan.name_changes,
            [
                NameChange {
                    session_id: "s".into(),
                    name: "\"single writer lease\"".into(),
                    old_key: "\"singl lease\" writer".into(),
                    new_key: "leas singl writer".into(),
                },
                NameChange {
                    session_id: "s".into(),
                    name: "other-name.".into(),
                    old_key: "name. other".into(),
                    new_key: "name other".into(),
                },
            ]
        );
        // `a` is the name's target and takes the key; `b` is not.
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert_eq!(plan.changes[0].id, "a");
        assert_eq!(plan.changes[0].new_key, "leas singl writer");
        assert_eq!(plan.collisions, ["b"]);
        assert!(plan.blocked.is_empty());
    }

    /// Two spellings of one name on one concept with one new key: the row
    /// that already holds the key stays, the other is removed and reported.
    #[test]
    fn a_second_spelling_of_one_name_is_folded() {
        let names = [name("lease-rule.", "a"), name("lease-rule", "a")];
        let plan = plan_rekey(&[], &none(), &names);
        assert!(plan.name_changes.is_empty(), "{plan:?}");
        assert_eq!(
            plan.folded_names,
            [FoldedName {
                session_id: "s".into(),
                name: "lease-rule.".into(),
                old_key: "leas rule.".into(),
                kept: "lease-rule".into(),
            }]
        );
        assert!(plan.is_clean(), "a folded name is done, not left behind");
        assert!(report(&plan).contains("\"lease-rule.\" into \"lease-rule\""));
        // Neither holds the key yet: the first by spelling moves to it.
        let names = [name("lease-rule;", "a"), name("lease-rule.", "a")];
        let plan = plan_rekey(&[], &none(), &names);
        assert_eq!(plan.name_changes.len(), 1, "{plan:?}");
        assert_eq!(plan.name_changes[0].name, "lease-rule.");
        assert_eq!(plan.folded_names[0].name, "lease-rule;");
    }

    /// The three blocked cases of the names. Nothing of the session is
    /// planned, another session is, and the report comes first and gives the
    /// way out.
    #[test]
    fn a_blocked_name_blocks_its_session_and_no_other() {
        use ConceptType::Logic;
        let other_session = KeyRow {
            session_id: "t".into(),
            ..before("z", "renew the lease.", Logic)
        };
        let cases: [(Vec<KeyRow>, Vec<NameRow>, &str); 3] = [
            // Two names, two targets, one new key.
            (
                vec![before("a", "some text.", Logic)],
                vec![name("lease-rule.", "a"), name("lease-rule", "b")],
                "both have the key \"leas rule\" now",
            ),
            // A concept that is not the target holds the name's new key.
            (
                vec![
                    before("a", "some text.", Logic),
                    typed_row("c", "anything", "leas rule", Logic),
                ],
                vec![name("lease-rule.", "a")],
                "which concept c holds",
            ),
            // The spelling trims to an id.
            (
                vec![before("a", "some text.", Logic)],
                vec![name("deadbeef.", "a")],
                "is an id once its outside marks are trimmed",
            ),
        ];
        for (mut rows, names, says) in cases {
            rows.push(other_session.clone());
            let plan = plan_rekey(&rows, &none(), &names);
            assert_eq!(plan.blocked.len(), 1, "{says}: {plan:?}");
            assert_eq!(plan.blocked[0].session_id, "s");
            assert!(plan.name_changes.is_empty() && plan.folded_names.is_empty());
            assert_eq!(plan.changes.len(), 1, "{says}: {plan:?}");
            assert_eq!(plan.changes[0].id, "z", "only the other session moves");
            assert_eq!(plan.marker(), REKEY_MARKER_OPEN);
            let line = report(&plan);
            assert!(line.starts_with("1 session(s) BLOCKED"), "{line}");
            assert!(line.contains(says), "{says:?} in {line}");
            assert!(line.contains("DELETE FROM concept_names"), "{line}");
            assert!(line.contains("`lambo provision` again"), "{line}");
        }
        // With the name row gone the session is planned.
        let rows = [before("a", "some text.", Logic)];
        let plan = plan_rekey(&rows, &none(), &[name("lease-rule", "b")]);
        assert!(
            plan.blocked.is_empty() && plan.changes.len() == 1,
            "{plan:?}"
        );
    }

    /// A name whose key is not empty before #374 never gets an empty key:
    /// `the-A.` keeps its mark.
    #[test]
    fn a_name_never_loses_its_key() {
        let names = [name("the-A.", "a")];
        assert_eq!(names[0].name_key, "a.");
        assert_eq!(plan_rekey(&[], &none(), &names), RekeyPlan::default());
    }

    /// Synonym rows. A concept stored through a row moves with the row's
    /// target text, and the row is left. A row whose target is the stored
    /// key of a concept that the new rule reads differently is pointed at
    /// that concept's content, which gives the key.
    #[test]
    fn a_synonym_row_follows_the_concept_it_led_to() {
        use ConceptType::Logic;
        // The write path's shape: content is the source, the key is the
        // target's.
        let mut syn = none();
        syn.insert(("s".into(), "ship".into()), "release the build.".into());
        let rows = [typed_row("a", "ship", "build. releas", Logic)];
        let plan = plan_rekey(&rows, &syn, &[]);
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert_eq!(plan.changes[0].new_key, "build releas");
        assert!(
            plan.synonym_changes.is_empty() && plan.is_clean(),
            "{plan:?}"
        );

        // A target that is a stored key: `b (x y)` has the key `(x b y)`,
        // which the new rule unwraps when it reads it as a text.
        let mut syn = none();
        syn.insert(("s".into(), "the pair".into()), "(x b y)".into());
        let rows = [before("a", "b (x y)", Logic)];
        assert_eq!(rows[0].canonical_key, "(x b y)");
        let plan = plan_rekey(&rows, &syn, &[]);
        assert!(plan.changes.is_empty(), "{plan:?}");
        assert_eq!(
            plan.synonym_changes,
            [SynonymChange {
                session_id: "s".into(),
                source_key: "the pair".into(),
                old_target: "(x b y)".into(),
                new_target: "b (x y)".into(),
            }]
        );
        assert!(plan.is_clean());
        // With the row rewritten a second run finds nothing.
        syn.insert(("s".into(), "the pair".into()), "b (x y)".into());
        assert_eq!(plan_rekey(&rows, &syn, &[]), RekeyPlan::default());

        // No content gives the key: reported.
        let mut syn = none();
        syn.insert(("s".into(), "the pair".into()), "(x b y)".into());
        let rows = [typed_row("a", "something else", "(x b y)", Logic)];
        let plan = plan_rekey(&rows, &syn, &[]);
        assert_eq!(
            plan.unresolved_synonyms,
            [("s".to_string(), "the pair".to_string())]
        );
        assert_eq!(plan.marker(), REKEY_MARKER_OPEN);
    }

    fn row_of(source: &str, target: &str) -> HashMap<(String, String), String> {
        HashMap::from([(("s".into(), source.into()), target.into())])
    }

    /// A target that is the stored key of a concept can read the same under
    /// both rules, because its marks are inside it, while the concept moved:
    /// `The user table.` had the key `table. user`. The row follows it.
    #[test]
    fn a_synonym_row_whose_own_key_stays_follows_a_concept_that_moves() {
        let syn = row_of("people table", "table. user");
        assert_eq!(
            canonical_key("table. user", |_| None),
            untrimmed_canonical_key("table. user", |_| None)
        );
        let rows = [before("a", "The user table.", ConceptType::Entity)];
        assert_eq!(rows[0].canonical_key, "table. user");
        let plan = plan_rekey(&rows, &syn, &[]);
        assert_eq!(plan.synonym_changes.len(), 1, "{plan:?}");
        assert_eq!(plan.synonym_changes[0].new_target, "The user table.");
        assert!(plan.is_clean(), "{plan:?}");
    }

    /// Two statements in two orders under one key, of which one moves: the
    /// row led to both, and which one it is for is not for the re-key to
    /// say. It is reported, with its target as it was. A second run neither
    /// loses the report nor settles on the one that kept the old key.
    #[test]
    fn a_synonym_row_that_led_to_two_concepts_is_reported() {
        use ConceptType::Logic;
        let syn = row_of("drop it", "renew lease.");
        let rows = [
            before("a", "renew lease.", Logic),
            before("b", "lease. renew", Logic),
        ];
        assert_eq!(rows[0].canonical_key, rows[1].canonical_key);
        let unresolved = [("s".to_string(), "drop it".to_string())];
        let plan = plan_rekey(&rows, &syn, &[]);
        assert_eq!(plan.changes.len(), 1, "{plan:?}");
        assert!(plan.synonym_changes.is_empty(), "{plan:?}");
        assert_eq!(plan.unresolved_synonyms, unresolved);

        let after = apply(&rows, &plan);
        let again = plan_rekey_from(Some(plan.marker()), &after, &syn, &[]);
        assert_eq!(again.writes(), 0, "{again:?}");
        assert_eq!(again.unresolved_synonyms, unresolved);
    }

    /// A synonym joins labels, so of a label and a statement under one key
    /// the row led to the label, and it follows the label. A later run
    /// leaves the row alone: the statement still has the old key, and a
    /// second reading under the old rule would point the row at it.
    #[test]
    fn a_synonym_row_follows_the_label_and_a_later_run_does_not_move_it() {
        use ConceptType::{Entity, Logic};
        let rows = [
            before("a", "renew lease.", Entity),
            before("b", "lease. renew", Logic),
        ];
        assert_eq!(rows[0].canonical_key, rows[1].canonical_key);
        for (target, rewritten) in [("renew lease.", 0), ("lease. renew", 1)] {
            let mut syn = row_of("drop it", target);
            let plan = plan_rekey(&rows, &syn, &[]);
            assert!(plan.is_clean(), "{target}: {plan:?}");
            assert_eq!(plan.synonym_changes.len(), rewritten, "{target}: {plan:?}");
            for c in &plan.synonym_changes {
                assert_eq!(c.new_target, "renew lease.");
                syn.insert(
                    (c.session_id.clone(), c.source_key.clone()),
                    c.new_target.clone(),
                );
            }
            let after = apply(&rows, &plan);
            let again = plan_rekey_from(Some(REKEY_MARKER_VALUE), &after, &syn, &[]);
            assert_eq!(again, RekeyPlan::default(), "{target}");
        }
    }

    /// A durable name answers a text before a synonym row does, so a row
    /// whose source text is one is neither rewritten nor reported.
    #[test]
    fn a_synonym_row_a_name_answers_for_is_passed_over() {
        let syn = row_of("the pair", "(x b y)");
        let rows = [typed_row(
            "a",
            "something else",
            "(x b y)",
            ConceptType::Logic,
        )];
        for marker in [None, Some(REKEY_MARKER_OPEN)] {
            let open = plan_rekey_from(marker, &rows, &syn, &[]);
            assert_eq!(open.unresolved_synonyms.len(), 1, "{open:?}");
            let line = report(&open);
            assert!(line.contains("lambo names assign"), "{line}");
            assert!(line.contains("DELETE FROM synonyms"), "{line}");
            let named = plan_rekey_from(marker, &rows, &syn, &[name("The pair.", "a")]);
            assert!(named.is_clean(), "{named:?}");
        }
    }

    /// The name `lease-rule.` did not answer the text `lease-rule` before and
    /// does now, so it takes the text from a synonym row that led to another
    /// concept. The first run says so. A name that answered before, or one
    /// bound to the concept the row led to, changes nothing.
    #[test]
    fn a_name_that_takes_over_a_synonym_rows_text_is_reported_once() {
        let rows = [
            before("a", "release checklist", ConceptType::Entity),
            before("b", "writer lease", ConceptType::Entity),
        ];
        let syn = row_of("lease-rule", "release checklist");
        for (n, listed) in [
            (name("lease-rule.", "b"), true),
            (name("lease-rule.", "a"), false),
            (name("lease-rule", "b"), false),
        ] {
            let plan = plan_rekey(&rows, &syn, std::slice::from_ref(&n));
            assert_eq!(plan.unresolved_synonyms.len(), usize::from(listed), "{n:?}");
            assert!(plan.synonym_changes.is_empty(), "{n:?}: {plan:?}");
            let now = [NameRow {
                name_key: canonical_key(&n.name, |_| None),
                ..n.clone()
            }];
            let again = plan_rekey_from(Some(plan.marker()), &rows, &syn, &now);
            assert_eq!(again, RekeyPlan::default(), "{n:?}");
        }
    }

    /// The attach gate's rule: the clean and the open value of this rule,
    /// and nothing else.
    #[test]
    fn only_a_marker_of_this_rule_admits_an_attach() {
        assert!(marker_admits(Some("374-outer-marks")));
        assert!(marker_admits(Some("374-outer-marks:open")));
        for refused in [None, Some("301-empty-stems-dropped"), Some("374"), Some("")] {
            assert!(!marker_admits(refused), "{refused:?}");
            let err = not_rekeyed_err("sqlite", refused).to_string();
            assert!(err.contains("lambo provision"), "{err}");
        }
    }
}
