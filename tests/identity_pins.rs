//! #374: what decides identity moves only when a change means it to.
//!
//! `fixtures/identity-pins.json` holds the canonical key and the order
//! sequence of every input of `fixtures/canonicalization-cases.json` and of
//! every text of the evaluation set (`fixtures/eval/`: corpus texts, both
//! sides of each pair, queries), as the build at the commit the file names
//! derived them. A store written by that build opens and matches the same
//! way only while these stay equal.
//!
//! The first pins were those of origin/main at 649ad475, taken when the
//! tokenizer was split into a search rule and an identity rule, and that
//! split moved none. The identity half of #374 then moved them on purpose:
//! identity reads a text without its outside marks, so each of the 588
//! evaluation texts that end in a full stop which may go has the key and the
//! order sequence of the text without it. No other pin moved: none of the
//! inputs of `canonicalization-cases.json`, and not the two evaluation texts
//! that end in `companion_of.`, where the last word would become a stopword.
//! `lambo provision` re-keys a store written under the earlier pins.
//!
//! The values are frozen in the file; nothing here compares the function
//! with itself. The small fixture is pinned in full. An evaluation text is
//! pinned as a digest of its key and order sequence, under a digest of the
//! text, to keep the file small.
//!
//! Write the file again when a text was added to either set, or when a
//! change to keys is intended (it then needs a re-key in `lambo provision`):
//! commit the change, run
//! `LAMBO_WRITE_IDENTITY_PINS=1 cargo test --test identity_pins` and review
//! the diff. Every pin is taken again and the file names the commit they were
//! taken from, so for an added text the diff may change no pin that was
//! there.

#[path = "../examples/eval_measure/schema.rs"]
#[allow(dead_code)]
mod schema;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    /// The commit whose build derived every value below.
    commit: String,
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

/// How to write the file again, as a failure says it.
const REWRITE: &str = "commit the change, run `LAMBO_WRITE_IDENTITY_PINS=1 cargo test --test \
                       identity_pins` and review the diff of fixtures/identity-pins.json";

/// The pins this build gives, `commit` being the commit it was built from.
fn take(commit: String, cases: Vec<String>, texts: &[String]) -> Pins {
    Pins {
        note: "Canonical keys and order sequences as the build at `commit` derived them (#374). \
               Read and written by tests/identity_pins.rs."
            .into(),
        commit,
        cases: cases
            .into_iter()
            .map(|input| Case {
                key: key(&input),
                order: ordered_stems(&input),
                input,
            })
            .collect(),
        eval: texts
            .iter()
            .map(|t| (digest(&[t]), identity_digest(t)))
            .collect(),
    }
}

/// The commit of the checkout, for a file written now. Refused while the
/// sources that decide a key have changes the commit does not hold.
fn source_commit() -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let changed = git(&[
        "status",
        "--porcelain",
        "--",
        "src",
        "Cargo.toml",
        "Cargo.lock",
    ]);
    assert!(
        changed.is_empty(),
        "the file records the commit its pins were taken from, so commit these first:\n{changed}"
    );
    git(&["rev-parse", "--short=8", "HEAD"])
}

/// What is wrong between the pins and this build, and what to do about it.
/// A pinned text whose key moved comes before a text with no pin: writing
/// the file again would hide it.
fn problem(pins: &Pins, cases: &[String], texts: &[String]) -> Option<String> {
    let moved: Vec<&String> = pins
        .cases
        .iter()
        .filter(|c| key(&c.input) != c.key || ordered_stems(&c.input) != c.order)
        .map(|c| &c.input)
        .chain(texts.iter().filter(|t| {
            pins.eval
                .get(&digest(&[t]))
                .is_some_and(|pinned| *pinned != identity_digest(t))
        }))
        .collect();
    if let Some(first) = moved.first() {
        return Some(format!(
            "pinned texts whose key or order sequence is not what the build at {1} derived: {0}, \
             first: {first:?} (key now {2:?}, order now {3:?}). Concepts that build stored would \
             not be found under their keys. If that is intended, it needs a re-key in \
             `lambo provision`; then {REWRITE}",
            moved.len(),
            pins.commit,
            key(first),
            ordered_stems(first),
        ));
    }
    let unpinned: Vec<&String> = cases
        .iter()
        .filter(|c| !pins.cases.iter().any(|p| p.input == **c))
        .chain(
            texts
                .iter()
                .filter(|t| !pins.eval.contains_key(&digest(&[t]))),
        )
        .collect();
    unpinned.first().map(|first| {
        format!(
            "texts of fixtures/canonicalization-cases.json and fixtures/eval/ with no pin: {}, \
             first: {first:?}. No pinned text moved, so the keys are as they were and the texts \
             were added or reworded. To pin them, {REWRITE}: it may change no pin that was there",
            unpinned.len()
        )
    })
}

#[test]
fn keys_and_order_sequences_are_the_frozen_ones() {
    let path = fixtures().join("identity-pins.json");
    let (cases, texts) = (case_inputs(), eval_texts());
    assert!(texts.len() > 1000, "{} evaluation texts", texts.len());
    if std::env::var_os("LAMBO_WRITE_IDENTITY_PINS").is_some() {
        let pins = take(source_commit(), cases, &texts);
        let mut json = serde_json::to_string_pretty(&pins).unwrap();
        json.push('\n');
        std::fs::write(&path, json).unwrap();
        return;
    }
    let pins: Pins = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    if let Some(problem) = problem(&pins, &cases, &texts) {
        panic!("{problem}");
    }
}

/// A text added to a set fails with what to do, and a key that moved is
/// reported as that even when a text was added too.
#[test]
fn a_text_with_no_pin_says_what_to_do() {
    let cases = vec!["User Schema".to_string()];
    let mut texts = vec!["renew the writer lease.".to_string()];
    let mut pins = take("0123abcd".into(), cases.clone(), &texts);
    assert_eq!(problem(&pins, &cases, &texts), None);

    texts.push("a sentence added later".into());
    let said = problem(&pins, &cases, &texts).unwrap();
    for part in [
        "with no pin: 1",
        "a sentence added later",
        "LAMBO_WRITE_IDENTITY_PINS=1",
    ] {
        assert!(said.contains(part), "{part:?} in {said}");
    }

    pins.cases[0].key = "user".into();
    let said = problem(&pins, &cases, &texts).unwrap();
    for part in ["0123abcd", "User Schema", "lambo provision"] {
        assert!(said.contains(part), "{part:?} in {said}");
    }
    assert!(!said.contains("with no pin"), "{said}");
}
