//! #374: what decides identity did not move when the tokenizer was split.
//!
//! `fixtures/identity-pins.json` holds the canonical key and the order
//! sequence of every input of `fixtures/canonicalization-cases.json` and of
//! every text of the evaluation set (`fixtures/eval/`: corpus texts, both
//! sides of each pair, queries), as the build before the split derived them
//! (origin/main at 649ad475). A store written by that build opens and matches
//! the same way only while these stay equal.
//!
//! The values are frozen in the file; nothing here compares the function
//! with itself. The small fixture is pinned in full. An evaluation text is
//! pinned as a digest of its key and order sequence, under a digest of the
//! text, to keep the file small.
//!
//! When a change to keys is intended (it then needs a re-key in
//! `lambo provision`), write the file again with
//! `LAMBO_WRITE_IDENTITY_PINS=1 cargo test --test identity_pins` and review
//! the diff.

#[path = "../examples/eval_measure/schema.rs"]
#[allow(dead_code)]
mod schema;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lambo::graph::canonical::{canonical_key, ordered_stems};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Case {
    input: String,
    key: String,
    order: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Pins {
    note: String,
    /// The inputs of `fixtures/canonicalization-cases.json`, in file order.
    cases: Vec<Case>,
    /// Digest of an evaluation text -> digest of its key and order sequence.
    eval: BTreeMap<String, String>,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn digest(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p.as_bytes());
    }
    h.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn key(text: &str) -> String {
    canonical_key(text, |_| None)
}

fn identity_digest(text: &str) -> String {
    let order = ordered_stems(text);
    let mut parts = vec![key(text)];
    parts.extend(order);
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    digest(&parts)
}

fn case_inputs() -> Vec<String> {
    #[derive(Deserialize)]
    struct Row {
        input: String,
    }
    let bytes = std::fs::read(fixtures().join("canonicalization-cases.json")).unwrap();
    let rows: Vec<Row> = serde_json::from_slice(&bytes).unwrap();
    rows.into_iter().map(|r| r.input).collect()
}

fn eval_texts() -> Vec<String> {
    let s = schema::load(&fixtures().join("eval")).expect("the evaluation set loads");
    let mut out: Vec<String> = Vec::new();
    out.extend(s.corpus.into_iter().map(|c| c.text));
    for p in s.pairs {
        out.push(p.a);
        out.push(p.b);
    }
    out.extend(s.queries.into_iter().map(|q| q.query));
    out
}

fn current() -> Pins {
    Pins {
        note: "Canonical key and order sequence as origin/main at 649ad475 derived them \
               (#374). Read by tests/identity_pins.rs."
            .into(),
        cases: case_inputs()
            .into_iter()
            .map(|input| Case {
                key: key(&input),
                order: ordered_stems(&input),
                input,
            })
            .collect(),
        eval: eval_texts()
            .iter()
            .map(|t| (digest(&[t]), identity_digest(t)))
            .collect(),
    }
}

#[test]
fn keys_and_order_sequences_are_the_frozen_ones() {
    let path = fixtures().join("identity-pins.json");
    if std::env::var_os("LAMBO_WRITE_IDENTITY_PINS").is_some() {
        let mut json = serde_json::to_string_pretty(&current()).unwrap();
        json.push('\n');
        std::fs::write(&path, json).unwrap();
        return;
    }
    let pins: Pins = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();

    // The pins cover today's fixture and evaluation set, no less.
    assert_eq!(
        pins.cases.iter().map(|c| &c.input).collect::<Vec<_>>(),
        case_inputs().iter().collect::<Vec<_>>(),
        "identity-pins.json does not list the inputs of canonicalization-cases.json"
    );
    let texts = eval_texts();
    assert!(texts.len() > 1000, "{} evaluation texts", texts.len());

    for c in &pins.cases {
        assert_eq!(key(&c.input), c.key, "key of {:?}", c.input);
        assert_eq!(ordered_stems(&c.input), c.order, "order of {:?}", c.input);
    }
    let mut moved = Vec::new();
    for t in &texts {
        match pins.eval.get(&digest(&[t])) {
            None => panic!("no pin for the evaluation text {t:?}"),
            Some(pinned) if *pinned != identity_digest(t) => moved.push(t),
            Some(_) => {}
        }
    }
    assert!(
        moved.is_empty(),
        "the key or order sequence of {} of {} evaluation texts moved, first: {:?} \
         (key now {:?}, order now {:?})",
        moved.len(),
        texts.len(),
        moved[0],
        key(moved[0]),
        ordered_stems(moved[0])
    );
}
