//! `formal/oracle/Statement.json`: Lean `Statement.orderF`, `same`,
//! `accepts`, `actionKey`, `readKey` and `outer`
//! (`formal/LamboProofs/Statement/Spec.lean`, #375, #385, #402, #374), with the
//! `Canonical` model's tables `stop0` and `stem0`, against `ordered_stems`,
//! `same_concept` and `outer` (`src/graph/canonical.rs`), `Graph::name_accepts`
//! (`src/graph/graph/names.rs`), `action_key` and `StoredKey::of`
//! (`src/graph/stored_key.rs`). The model's kind `action` is
//! `TextKind::Action` for a text, and for a stored concept a Resource under
//! its action key.
//!
//! As in the `Canonical` replay, the stemmer is not reimplemented in Lean:
//! every input stems only words of `tables.stem0`, and this test first
//! checks the real stemmer against that table. `accepts` reads the name's
//! target and nothing else of the name, so a case has no spelling for it:
//! the replay binds the text itself as the name, which the rule must not
//! read, and half of the cases give the text a synonym row to the target's
//! content, which it must not follow.
//!
//! The model takes the two path tests of `outer` as parameters, and the
//! vectors set both to false. So the replay first checks that
//! `is_path_like` refuses every piece of an input that taking characters
//! off its two ends can leave, which covers whatever a round could reach.

use rust_stemmers::{Algorithm, Stemmer};
use serde::Deserialize;

use super::{precondition, vectors, Vectors};
use crate::graph::canonical::{canonical_key, ordered_stems, outer, same_concept, TextKind};
use crate::graph::resource::is_path_like;
use crate::graph::stored_key::{action_key, StoredKey};
use crate::test_util::citations::{concept_with_id, graph};
use crate::types::{Concept, ConceptName, ConceptType, Node, NodeId};

/// The model this module replays (`formal/oracle/Statement.json`).
pub(super) const MODEL: &str = "Statement";

fn kind(name: &str) -> TextKind {
    TextKind::Concept(match name {
        "entity" => ConceptType::Entity,
        "logic" => ConceptType::Logic,
        "constraint" => ConceptType::Constraint,
        "resource" => ConceptType::Resource,
        "observation" => ConceptType::Observation,
        "action" => return TextKind::Action,
        other => panic!("Statement: unknown kind {other:?}"),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Same {
    a: String,
    a_kind: String,
    b: String,
    b_kind: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Accepts {
    kind: String,
    row: bool,
    target: String,
    text: String,
}

/// A stored concept with `content`, keyed as the model keys it (no
/// synonym). An action is the row the model's `toRow` gives: a Resource
/// under its action key.
fn stored(content: &str, kind: TextKind) -> (crate::graph::Graph, Concept) {
    let (mut g, i) = graph("oracle-statement");
    let id = concept_with_id(&mut g, i, NodeId::new(), content, kind.concept_type());
    let mut c = match g.node(id) {
        Some(Node::Concept(c)) => c.clone(),
        _ => unreachable!("just inserted"),
    };
    if kind == TextKind::Action {
        c.canonical_key = action_key(&c.canonical_key, &ordered_stems(content));
    }
    (g, c)
}

/// Whether any piece of `s` left by taking characters off its two ends is a
/// path to `is_path_like`.
fn reaches_a_path(s: &str) -> bool {
    let cuts: Vec<usize> = s.char_indices().map(|(i, _)| i).chain([s.len()]).collect();
    cuts.iter().any(|&from| {
        cuts.iter()
            .any(|&to| from < to && is_path_like(&s[from..to]))
    })
}

/// Replay this model's vectors; run by `super::oracle`, not a test of its
/// own, so it cannot be ignored or gated alone.
pub(super) fn replay() {
    let v = Vectors::load(MODEL, vectors!("Statement"));

    let stemmer = Stemmer::create(Algorithm::English);
    for (word, stem) in v.table::<Vec<(String, String)>>("stem0") {
        let real = stemmer.stem(&word);
        precondition("Statement", real == stem, || {
            format!("Lean stem0 stems {word:?} to {stem:?}, rust-stemmers to {real:?}")
        });
    }

    v.replay("Lambo.Statement.orderF", |s: &String| ordered_stems(s));

    v.replay("Lambo.Statement.same", |c: &Same| {
        let (_, b) = stored(&c.b, kind(&c.b_kind));
        same_concept(
            kind(&c.a_kind),
            &canonical_key(&c.a, |_| None),
            &ordered_stems(&c.a),
            &b,
        )
    });

    v.replay("Lambo.Statement.accepts", |c: &Accepts| {
        let (mut g, target) = stored(&c.target, ConceptType::Logic.into());
        if c.row {
            g.declare_synonym(c.text.trim(), &c.target);
        }
        // The entry as the registry holds it; `name_accepts` reads its
        // target alone, so it need not be registered. Its spelling is the
        // text's own, which before #402 was accepted.
        let entry = ConceptName {
            session_id: g.session_id().clone(),
            name: c.text.trim().to_string(),
            name_key: canonical_key(&c.text, |_| None),
            node_id: target.id,
        };
        g.name_accepts(kind(&c.kind), &ordered_stems(&c.text), &entry)
    });

    v.replay("Lambo.Statement.actionKey", |s: &String| {
        action_key(&canonical_key(s, |_| None), &ordered_stems(s))
    });

    v.replay("Lambo.Statement.outer", |s: &String| {
        precondition("Statement", !s.contains('\'') && !reaches_a_path(s), || {
            format!("{s:?} has an apostrophe or reaches a path, which the vectors leave out")
        });
        outer(s)
    });

    v.replay(
        "Lambo.Statement.readKey",
        |k: &String| match StoredKey::of(k) {
            StoredKey::Action { key, order } => Some((key.to_string(), order.to_string())),
            StoredKey::Text(_) | StoredKey::Scoped(_) => None,
        },
    );
}
