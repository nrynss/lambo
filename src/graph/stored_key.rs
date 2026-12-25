//! The stored form of a concept's `canonical_key`, and the one place that
//! reads it (#385).
//!
//! A concept's `canonical_key` field holds one of three forms:
//!
//! * the **canonical key** of its text ([`crate::graph::canonical::canonical_key`]):
//!   sorted lowercase stems, the form every concept had before #129;
//! * a **repository-scoped path key** ([`crate::graph::resource::RESOURCE_KEY_PREFIX`],
//!   #129), which is its own lookup key;
//! * an **action key** ([`action_key`], #385): the `action` text of a
//!   `record_action` is a sentence stored as a `Resource`, and its key
//!   carries its word order, `Action:v1:<canonical key><TAB><stems in the
//!   order written>`. So two actions that differ only in direction have two
//!   stored keys, and the stores' unique index on the keys of `Entity` and
//!   `Resource` rows, which reads no content, lets both in and still refuses
//!   a second copy of one.
//!
//! [`StoredKey::of`] is the only parser. Everything that asks which key a
//! stored concept is looked up under, or whether it is a label, asks through
//! it ([`crate::types::Concept::lookup_key`],
//! [`crate::types::Concept::is_label`], [`lookup_key`]); comparing a
//! `canonical_key` field with a text's canonical key directly is wrong for an
//! action. Lean: `Statement.actionKey`, `Statement.readKey`,
//! `Statement.ofRow` (`formal/LamboProofs/Statement/Spec.lean`).
//!
//! No text forges an action key. A canonical key is lowercase, so it never
//! starts with the prefix's `A`, and it holds no tab; a scoped key starts
//! with its own prefix; a durable name's key and the key a synonym row gives
//! come from the same normalizer.

use crate::graph::canonical::TextKind;
use crate::graph::resource::{is_scoped_key, RESOURCE_KEY_PREFIX};
use crate::types::{Concept, ConceptType};

/// The start of an action's stored key. Disjoint from canonical keys, whose
/// Unicode lowercase normalization cannot produce its ASCII uppercase `A`,
/// and from [`RESOURCE_KEY_PREFIX`].
pub const ACTION_KEY_PREFIX: &str = "Action:v1:";

/// What parts the two halves of an action key. No stem holds one: the
/// normalizer splits on whitespace.
pub const ACTION_KEY_SEPARATOR: char = '\t';

/// The stored key of an action whose text has the canonical key `key` and
/// the order sequence `order` ([`crate::graph::canonical::ordered_stems`]):
/// the prefix, the canonical key, a tab, the stems in the order written,
/// joined by single spaces. Lean: `Statement.actionKey`.
pub fn action_key(key: &str, order: &[String]) -> String {
    format!(
        "{ACTION_KEY_PREFIX}{key}{ACTION_KEY_SEPARATOR}{}",
        order.join(" ")
    )
}

/// A stored `canonical_key`, read as the form it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredKey<'a> {
    /// The canonical key of the concept's text.
    Text(&'a str),
    /// A repository-scoped path key (#129), whole.
    Scoped(&'a str),
    /// An action key (#385): the canonical key of the action's text, and
    /// its order sequence joined by single spaces.
    Action {
        /// The canonical half.
        key: &'a str,
        /// The order half.
        order: &'a str,
    },
}

impl<'a> StoredKey<'a> {
    /// Read a stored `canonical_key`. A key with the action prefix and no
    /// tab is not an action key and is read as text, as any other key is
    /// (Lean `Statement.readKey`).
    pub fn of(stored: &'a str) -> Self {
        if let Some((key, order)) = stored
            .strip_prefix(ACTION_KEY_PREFIX)
            .and_then(|rest| rest.split_once(ACTION_KEY_SEPARATOR))
        {
            return StoredKey::Action { key, order };
        }
        if is_scoped_key(stored) {
            return StoredKey::Scoped(stored);
        }
        StoredKey::Text(stored)
    }

    /// The key the concept is looked up under: an action's canonical half,
    /// any other key whole.
    pub fn lookup(self) -> &'a str {
        match self {
            StoredKey::Text(key) | StoredKey::Scoped(key) | StoredKey::Action { key, .. } => key,
        }
    }

    /// Whether this is an action key.
    pub fn is_action(self) -> bool {
        matches!(self, StoredKey::Action { .. })
    }
}

/// The key a stored `canonical_key` is looked up under
/// ([`StoredKey::lookup`]): the canonical key of the concept's text, for an
/// action too, or the whole key of a repository-scoped path.
pub fn lookup_key(stored: &str) -> &str {
    StoredKey::of(stored).lookup()
}

/// Whether a stored concept of type `concept_type` under the key `stored`
/// is a label (#375, #385): an `Entity` or a `Resource` whose key is not an
/// action key. Two labels are one concept on the key alone; anything else is
/// a sentence, matched in its own word order only. For a row that is not a
/// [`Concept`] (the re-key reads `(type, key)` pairs).
pub fn is_stored_label(concept_type: ConceptType, stored: &str) -> bool {
    crate::graph::canonical::is_label(concept_type) && !StoredKey::of(stored).is_action()
}

impl Concept {
    /// The key this concept is looked up under ([`lookup_key`]): what a
    /// text's canonical key is compared with. It equals `canonical_key`
    /// except for an action (#385), whose stored key also carries its word
    /// order.
    pub fn lookup_key(&self) -> &str {
        lookup_key(&self.canonical_key)
    }

    /// Whether this concept is an action: a `Resource` that the `action`
    /// text of a `record_action` created under an action key (#385). An
    /// action stored by a build before #385 has a plain key and is a label.
    pub fn is_action(&self) -> bool {
        self.concept_type == ConceptType::Resource && StoredKey::of(&self.canonical_key).is_action()
    }

    /// This concept as a text being matched: [`TextKind::Action`] for an
    /// action, its type for any other. What the insert gate asks
    /// [`crate::graph::canonical::same_concept`] with.
    pub fn text_kind(&self) -> TextKind {
        if self.is_action() {
            TextKind::Action
        } else {
            TextKind::Concept(self.concept_type)
        }
    }

    /// Whether this concept is a label ([`is_stored_label`]): an `Entity` or
    /// a `Resource` that is not an action. A text matches a label on the key
    /// alone and any other concept only in that concept's word order
    /// ([`crate::graph::canonical::same_concept`]).
    pub fn is_label(&self) -> bool {
        is_stored_label(self.concept_type, &self.canonical_key)
    }
}

/// What is wrong with `c`'s action key, if anything (#385): an action key
/// belongs on a `Resource`, its order half is the order sequence of the
/// concept's own content, and its canonical half is the canonical key of
/// that content. `has_synonym` says whether the session has a legacy synonym
/// row for the content: the canonical half then came through the row as it
/// was when the action was written, which nothing stored can reproduce, so
/// that half is not compared.
///
/// The insert gate and the load check both ask
/// ([`crate::graph::Graph::insert_concept`],
/// [`crate::graph::Graph::assert_invariants`]). Without the order half's
/// check two rows could pass the rest of the load check, which reads word
/// order from the content, and break the stores' unique index, which reads
/// the key (Lean `Statement.ActionRowsOk`, `Statement.index_of_load`,
/// `Statement.uniq_alone_misses_index`).
pub(crate) fn action_key_error(c: &Concept, has_synonym: bool) -> Option<String> {
    let StoredKey::Action { key, order } = StoredKey::of(&c.canonical_key) else {
        return None;
    };
    if c.concept_type != ConceptType::Resource {
        return Some(format!(
            "concept {} is a {:?} under an action key; only a Resource holds one (#385)",
            c.id, c.concept_type
        ));
    }
    if order != crate::graph::canonical::ordered_stems(&c.content).join(" ") {
        return Some(format!(
            "concept {} has an action key whose word order is not that of its content (#385)",
            c.id
        ));
    }
    if !has_synonym && key != crate::graph::canonical::canonical_key(&c.content, |_| None) {
        return Some(format!(
            "concept {} has an action key whose canonical half is not the canonical key of \
             its content (#385)",
            c.id
        ));
    }
    None
}

/// The lowercase spelling of [`RESOURCE_KEY_PREFIX`], for [`tie_form`].
const TIE_PREFIX: &str = "reporesource:v1:";

/// A key's form in the canonical-key tie order (issue #2). A canonical key
/// is itself. An action key is its canonical half (#385), so an action
/// sorts where its text's key does. A scoped key's ASCII prefix is
/// lowercased (#129), so the uppercase prefix no longer sorts every scoped
/// key ahead of every other. SQLite computes the same bytes
/// ([`KeySql::tie_form`]).
pub fn tie_form(stored: &str) -> std::borrow::Cow<'_, str> {
    match StoredKey::of(stored) {
        StoredKey::Text(key) | StoredKey::Action { key, .. } => std::borrow::Cow::Borrowed(key),
        StoredKey::Scoped(key) => {
            std::borrow::Cow::Owned(format!("{TIE_PREFIX}{}", &key[RESOURCE_KEY_PREFIX.len()..]))
        }
    }
}

/// The text of a stored key the keyword leg may match tokens inside. An
/// action key gives its canonical half (#385): matched whole, the words
/// `action` and `v1` would match every action. A scoped key gives nothing
/// (#129): it is a fixed prefix and a JSON tuple, and its content (the path)
/// is matched instead.
pub fn keyword_key(stored: &str) -> Option<&str> {
    match StoredKey::of(stored) {
        StoredKey::Text(key) | StoredKey::Action { key, .. } => Some(key),
        StoredKey::Scoped(_) => None,
    }
}

/// The SQL dialects the key expressions are written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySql {
    /// SQLite: `instr`, `char`.
    Sqlite,
    /// PostgreSQL and CockroachDB: `strpos`, `chr`.
    Postgres,
}

impl KeySql {
    /// The 1-based position of the first tab in `canonical_key`, or 0.
    fn tab_at(self) -> &'static str {
        match self {
            KeySql::Sqlite => "instr(canonical_key, char(9))",
            KeySql::Postgres => "strpos(canonical_key, chr(9))",
        }
    }

    /// The SQL condition for [`StoredKey::Action`] over a `canonical_key`
    /// column.
    fn is_action(self) -> String {
        format!(
            "(substr(canonical_key, 1, 10) = 'Action:v1:' AND {} > 0)",
            self.tab_at()
        )
    }

    /// The SQL spelling of an action key's canonical half, valid where
    /// [`KeySql::is_action`] holds.
    fn action_half(self) -> String {
        format!("substr(canonical_key, 11, {} - 11)", self.tab_at())
    }

    /// The SQL spelling of [`keyword_key`] over a `canonical_key` column:
    /// the text the keyword leg matches inside, and the empty string for a
    /// scoped key.
    pub fn keyword_key(self) -> String {
        format!(
            "CASE WHEN substr(canonical_key, 1, 16) = 'RepoResource:v1:' THEN '' \
             WHEN {} THEN {} ELSE canonical_key END",
            self.is_action(),
            self.action_half()
        )
    }

    /// The SQL spelling of [`tie_form`] over a `canonical_key` column.
    pub fn tie_form(self) -> String {
        format!(
            "CASE WHEN substr(canonical_key, 1, 16) = 'RepoResource:v1:' \
             THEN 'reporesource:v1:' || substr(canonical_key, 17) \
             WHEN {} THEN {} ELSE canonical_key END",
            self.is_action(),
            self.action_half()
        )
    }

    /// The SQL condition "this row's lookup key is the bound text"
    /// ([`lookup_key`]), for a durable name's collision check: `p` is the
    /// placeholder of the bound key (`?2`, `$2`). True for a row whose
    /// `canonical_key` is the text, unless it is an action, which is asked
    /// by its canonical half.
    pub fn lookup_key_is(self, p: &str) -> String {
        format!(
            "(CASE WHEN {} THEN {} = {p} ELSE canonical_key = {p} END)",
            self.is_action(),
            self.action_half()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::canonical::{canonical_key, ordered_stems};
    use crate::graph::resource::scoped_key_unchecked;

    fn key_of(text: &str) -> String {
        action_key(&canonical_key(text, |_| None), &ordered_stems(text))
    }

    /// The issue's two texts have one canonical key and two action keys;
    /// the same text in other case and with other stopwords has the first.
    #[test]
    fn an_action_key_carries_the_word_order() {
        let there = key_of("moved lease from store to graph");
        let back = key_of("moved lease from graph to store");
        assert_eq!(
            there,
            "Action:v1:from graph leas move store\tmove leas from store graph"
        );
        assert_eq!(
            back,
            "Action:v1:from graph leas move store\tmove leas from graph store"
        );
        assert_eq!(key_of("Moved the lease from store to graph"), there);
        assert_eq!(lookup_key(&there), lookup_key(&back));
        assert_eq!(lookup_key(&there), "from graph leas move store");
        assert_eq!(
            StoredKey::of(&there),
            StoredKey::Action {
                key: "from graph leas move store",
                order: "move leas from store graph",
            }
        );
    }

    /// No text or name has a key of the action form: the normalizer
    /// lowercases and leaves no tab. A scoped key is not one either,
    /// whatever its path holds.
    #[test]
    fn no_text_forges_an_action_key() {
        let forged = key_of("moved lease from store to graph");
        for text in [
            forged.as_str(),
            "Action:v1:a\tb",
            "Action:v1:",
            "ACTION:V1:a\tb",
            "\u{0410}ction:v1:a\tb",
        ] {
            let key = canonical_key(text, |_| None);
            assert_eq!(StoredKey::of(&key), StoredKey::Text(&key), "{text:?}");
            assert!(!key.contains('\t') && !key.starts_with(ACTION_KEY_PREFIX));
            if let Ok(name) = crate::graph::names::name_key(text) {
                assert_eq!(StoredKey::of(&name), StoredKey::Text(&name), "{text:?}");
            }
        }
        let scoped = scoped_key_unchecked("Action:v1:a\tb", "repo");
        assert_eq!(StoredKey::of(&scoped), StoredKey::Scoped(&scoped));
        assert_eq!(lookup_key(&scoped), scoped);
        // The prefix without a tab is not the action form.
        assert_eq!(
            StoredKey::of("Action:v1:no tab"),
            StoredKey::Text("Action:v1:no tab")
        );
    }

    /// A label is an Entity or a Resource that is not an action.
    #[test]
    fn an_action_is_not_a_label() {
        let key = key_of("moved lease from store to graph");
        assert!(!is_stored_label(ConceptType::Resource, &key));
        assert!(is_stored_label(
            ConceptType::Resource,
            "from graph leas move store"
        ));
        assert!(is_stored_label(ConceptType::Entity, "schema user"));
        assert!(!is_stored_label(ConceptType::Logic, "schema user"));
        let scoped = scoped_key_unchecked("src/main.rs", "repo");
        assert!(is_stored_label(ConceptType::Resource, &scoped));
    }

    /// The tie form and the keyword text of an action key are its
    /// canonical half; a scoped key keeps #129's forms.
    #[test]
    fn tie_and_keyword_forms_strip_the_prefix_and_the_order_half() {
        let action = key_of("moved lease from store to graph");
        assert_eq!(tie_form(&action), "from graph leas move store");
        assert_eq!(keyword_key(&action), Some("from graph leas move store"));
        let scoped = scoped_key_unchecked("notes.md", "r");
        assert_eq!(tie_form("aaa notes"), "aaa notes");
        assert_eq!(keyword_key("aaa notes"), Some("aaa notes"));
        assert!(tie_form(&scoped).starts_with("reporesource:v1:"));
        assert!(*tie_form("aaa notes") < *tie_form(&scoped));
        assert!(*tie_form(&scoped) < *tie_form("zzz notes"));
        assert_eq!(keyword_key(&scoped), None);
    }

    /// The PostgreSQL and CockroachDB spelling of the key expressions, which
    /// no test here can run: the SQLite spelling is run against the Rust in
    /// `store::sqlite::tests::structural`, and the two differ only in the
    /// names of `instr`/`strpos` and `char`/`chr`, which take the same
    /// arguments and count from 1 in both.
    #[test]
    fn the_postgres_key_sql_is_the_sqlite_one_with_strpos_and_chr() {
        for (lite, pg) in [
            (KeySql::Sqlite.keyword_key(), KeySql::Postgres.keyword_key()),
            (KeySql::Sqlite.tie_form(), KeySql::Postgres.tie_form()),
            (
                KeySql::Sqlite.lookup_key_is("$2"),
                KeySql::Postgres.lookup_key_is("$2"),
            ),
        ] {
            assert!(lite.contains("instr(canonical_key, char(9))"), "{lite}");
            assert_eq!(
                lite.replace(
                    "instr(canonical_key, char(9))",
                    "strpos(canonical_key, chr(9))"
                ),
                pg
            );
        }
        assert_eq!(
            KeySql::Postgres.keyword_key(),
            "CASE WHEN substr(canonical_key, 1, 16) = 'RepoResource:v1:' THEN '' \
             WHEN (substr(canonical_key, 1, 10) = 'Action:v1:' AND \
             strpos(canonical_key, chr(9)) > 0) \
             THEN substr(canonical_key, 11, strpos(canonical_key, chr(9)) - 11) \
             ELSE canonical_key END"
        );
    }
}
