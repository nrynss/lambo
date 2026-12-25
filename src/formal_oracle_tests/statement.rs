//! `formal/oracle/Statement.json`: Lean `Statement.orderF`, `same` and
//! `accepts` (`formal/LamboProofs/Statement/Spec.lean`, #375, #402), with the
//! `Canonical` model's tables `stop0` and `stem0`, against `ordered_stems`,
//! `same_concept` (`src/graph/canonical.rs`) and `Graph::name_accepts`
//! (`src/graph/graph/names.rs`).
//!
//! As in the `Canonical` replay, the stemmer is not reimplemented in Lean:
//! every input stems only words of `tables.stem0`, and this test first
//! checks the real stemmer against that table. `accepts` reads the name's
//! target and nothing else of the name, so a case has no spelling for it:
//! the replay binds the text itself as the name, which the rule must not
//! read, and half of the cases give the text a synonym row to the target's
//! content, which it must not follow.

use rust_stemmers::{Algorithm, Stemmer};
use serde::Deserialize;

use super::{precondition, vectors, Vectors};
use crate::graph::canonical::{canonical_key, ordered_stems, same_concept};
use crate::test_util::citations::{concept_with_id, graph};
use crate::types::{Concept, ConceptName, ConceptType, Node, NodeId};

/// The model this module replays (`formal/oracle/Statement.json`).
pub(super) const MODEL: &str = "Statement";

fn kind(name: &str) -> ConceptType {
    match name {
        "entity" => ConceptType::Entity,
        "logic" => ConceptType::Logic,
        "constraint" => ConceptType::Constraint,
        "resource" => ConceptType::Resource,
        "observation" => ConceptType::Observation,
        other => panic!("Statement: unknown kind {other:?}"),
    }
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

/// A stored concept with `content`, keyed as the model keys it (no synonym).
fn stored(content: &str, concept_type: ConceptType) -> (crate::graph::Graph, Concept) {
    let (mut g, i) = graph("oracle-statement");
    let id = concept_with_id(&mut g, i, NodeId::new(), content, concept_type);
    let c = match g.node(id) {
        Some(Node::Concept(c)) => c.clone(),
        _ => unreachable!("just inserted"),
    };
    (g, c)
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
        let (mut g, target) = stored(&c.target, ConceptType::Logic);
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
}
