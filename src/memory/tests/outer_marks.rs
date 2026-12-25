//! #374, the identity half, on the `Memory` surface: a text with and without
//! its outside marks is one concept for a write, a citation and a durable
//! name, and nothing inside a text is trimmed.

use super::statement_order::{agent, cite, derive, edge, memory_with, stored};
use super::*;
use crate::types::{EdgeType, ReferenceField, ReferenceRefusalKind};
use ConceptType::{Entity, Logic};

async fn memory(session: &str) -> Memory {
    memory_with(
        Arc::new(MemoryStore::new()),
        session,
        MatchStrategy::Canonical,
        Arc::new(FixtureEmbedder::new()),
    )
    .await
}

/// Every spelling of one sentence with outside marks is the concept the
/// first write created, in whichever spelling came first.
#[tokio::test]
async fn outside_marks_do_not_make_a_second_concept() {
    const SPELLINGS: [&str; 7] = [
        "renew the writer lease",
        "renew the writer lease.",
        "renew the writer lease;",
        "\"renew the writer lease\"",
        "(renew the writer lease).",
        "`renew the writer lease`,",
        "renew the writer lease.\u{200D}",
    ];
    for kind in [Entity, Logic] {
        for first in SPELLINGS {
            let mem = memory(&format!("outer-one-{kind:?}-{}", first.len())).await;
            let id = stored(&mem, first, kind).await;
            for again in SPELLINGS {
                let out = derive(&mem, &[(again, kind)], &[]).await.unwrap();
                assert_eq!(
                    (out.created.as_slice(), out.matched.as_slice()),
                    (&[][..], &[id][..]),
                    "{kind:?} {first:?} then {again:?}"
                );
            }
            mem.close().await.unwrap();
        }
    }
}

/// Section 1 of the design: a trim of every word would make each pair one
/// concept. Identity trims the outside only, so both are stored.
#[tokio::test]
async fn texts_that_differ_inside_stay_two_concepts() {
    let mem = memory("outer-inside").await;
    for (a, b) in [
        ("No, changes are allowed", "No changes are allowed"),
        (
            "we do not deploy. on failure we roll back",
            "we do not deploy on failure. we roll back",
        ),
        ("is the lease safe?", "the lease is safe"),
        ("(x + y) * z", "x + (y * z)"),
        ("index columns a, b", "index columns b"),
        ("the `or` operator", "the `and` operator"),
        ("x is in [0, 1)", "x is in (0, 1]"),
        ("go test ./...", "go test ./"),
    ] {
        for kind in [Entity, Logic] {
            let out = derive(&mem, &[(a, kind), (b, kind)], &[]).await.unwrap();
            // The second type meets the concepts of the first.
            assert_eq!(
                out.created.len() + out.matched.len(),
                2,
                "{a:?} / {b:?}: {out:?}"
            );
            let (x, y) = (
                super::statement_order::with_content(&mem, a),
                super::statement_order::with_content(&mem, b),
            );
            assert!(!x.is_empty() && !y.is_empty() && x != y, "{a:?} / {b:?}");
        }
    }
    mem.close().await.unwrap();
}

/// A text whose key would be empty, or that would lose a word, without its
/// mark is still written, under the key it had before.
#[tokio::test]
async fn a_text_that_would_lose_a_word_is_still_written() {
    for (text, key) in [
        ("`or`", "`or`"),
        ("a.", "a."),
        ("the A.", "a."),
        ("the flag is on.", "flag on."),
    ] {
        let mem = memory(&format!("outer-writable-{key}")).await;
        let id = stored(&mem, text, Logic).await;
        {
            let graph = mem.graph().read();
            let Some(crate::types::Node::Concept(c)) = graph.node(id) else {
                panic!("{text:?} is a concept");
            };
            assert_eq!(c.canonical_key, key, "{text:?}");
        }
        mem.close().await.unwrap();
    }
}

/// A citation by text reaches a sentence that was stored with its full
/// stop, and the other way round.
#[tokio::test]
async fn a_citation_reaches_the_sentence_with_or_without_its_full_stop() {
    for (stored_as, cited_as) in [
        ("renew the writer lease.", "renew the writer lease"),
        ("renew the writer lease", "renew the writer lease."),
    ] {
        let mem = memory(&format!("outer-cite-{}", stored_as.len())).await;
        let ruling = stored(&mem, stored_as, Logic).await;
        let out = mem
            .derive_cited_as(
                &agent(),
                &[("a decision resting on it", Logic)],
                &ParentOf::none(),
                &[cite("a decision resting on it", &[cited_as])],
            )
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], ruling, EdgeType::Dependency),
            "{stored_as:?} cited as {cited_as:?}"
        );
        mem.close().await.unwrap();
    }
}

/// A sentence with a full stop reaches a durable name, which it did not
/// before: in the target's own word order it is the target, and in another
/// it is refused with `NameOrder`, as the same sentence without the full
/// stop always was.
#[tokio::test]
async fn a_sentence_with_a_full_stop_reaches_a_durable_name() {
    let mem = memory("outer-name").await;
    let ruling = stored(&mem, "the single writer lease", Logic).await;
    assert!(mem.declare_name("single-writer-lease", ruling).unwrap());
    for text in [
        "The lease of the single writer.",
        "The lease of the single writer",
        "\"lease of the single writer\"",
    ] {
        let err = derive(&mem, &[(text, Logic)], &[]).await.unwrap_err();
        let LamboError::Reference(refusal) = &err else {
            panic!("{text:?}: {err}");
        };
        assert_eq!(refusal.field, ReferenceField::Name, "{text:?}");
        assert!(
            matches!(
                &refusal.kind,
                ReferenceRefusalKind::NameOrder { target, .. } if target.node == ruling
            ),
            "{text:?}: {err}"
        );
    }
    let out = derive(&mem, &[("The single writer lease.", Logic)], &[])
        .await
        .unwrap();
    assert_eq!(out.matched, [ruling]);
    // The name itself, with a full stop, is the name.
    assert_eq!(
        mem.graph().read().name_target("single-writer-lease."),
        Some(ruling)
    );
    mem.close().await.unwrap();
}

/// A name that trims to an id is refused as the id is.
#[tokio::test]
async fn a_name_that_trims_to_an_id_is_refused() {
    use crate::graph::names::name_key;
    let mem = memory("outer-name-id").await;
    let id = stored(&mem, "the single writer lease", Logic).await;
    for name in [
        "deadbeef",
        "deadbeef.",
        "\"deadbeef\"",
        "(DeadBeef);",
        "deadbeef.\u{200D}",
        "123e4567-e89b-12d3-a456-426614174000.",
    ] {
        assert!(name_key(name).is_err(), "{name:?}");
        assert!(mem.declare_name(name, id).is_err(), "{name:?}");
    }
    // Not an id once trimmed: nine digits, or a word.
    assert_eq!(name_key("deadbeef1.").unwrap(), "deadbeef1");
    assert_eq!(name_key("writer-lease.").unwrap(), "leas writer");
    mem.close().await.unwrap();
}

/// An image suffix behind an outside mark is still an image suffix: the
/// text has the image concept's key, so it is refused as concept text.
#[test]
fn an_image_suffix_behind_an_outside_mark_is_refused() {
    use crate::surface::validate::check_no_image_suffix;
    for text in [
        "red saree [image:r17]",
        "red saree [image:r17].",
        "\"red saree [image:r17]\"",
        "(red saree [image:r17]);",
    ] {
        assert!(check_no_image_suffix("content", text).is_err(), "{text:?}");
    }
    for text in ["see [image: diagram].", "the [image:<id>] suffix."] {
        assert!(check_no_image_suffix("content", text).is_ok(), "{text:?}");
    }
}
