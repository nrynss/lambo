//! The blind slice of the #190 evaluation set (`fixtures/eval/blind/`): its
//! file formats, and the checks a Rust reader of it relies on.
//!
//! `scripts/eval/check_blind.py` proves the slice against its protocol: the
//! hash rule, the ids, the sources, the hygiene, the agreement report and
//! the file hashes. This module repeats none of that. [`validate`] covers
//! only what code here would silently get wrong: a label for a concept or a
//! question that is not there, a kind the two labels do not give, a side
//! that is not the group's, and counts that are not the manifest's.
//! [`file_faults`] is the one check of the files as bytes: a measurement must
//! not run on a slice that is not the frozen one, so it compares each file
//! with the hash the manifest froze.
//!
//! Included by path beside `schema.rs`, whose `read` it uses, so an includer
//! declares both modules at its root. No message quotes a question or a
//! concept: only ids.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::schema::read;

/// The half of the slice a group, and all of its concepts and questions, is
/// on. Tune on `Calibration`; every read of `Evaluation` goes into
/// `reads.md` (PROTOCOL.md section 11). It has no default on purpose: whoever
/// reads questions says which side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Calibration,
    Evaluation,
}

pub const SIDES: [Side; 2] = [Side::Calibration, Side::Evaluation];

/// What the two labels say of a question together (PROTOCOL.md section 7).
/// The first three are agreed classes. A `CrossSide` question counts in no
/// class, and a `Disputed` one is reported beside the main number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Answerable,
    NoAnswer,
    Partial,
    Disputed,
    CrossSide,
}

pub const KINDS: [Kind; 5] = [
    Kind::Answerable,
    Kind::NoAnswer,
    Kind::Partial,
    Kind::Disputed,
    Kind::CrossSide,
];

/// An issue with its pull requests, or a pull request of its own.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub issues: Vec<u64>,
    pub pulls: Vec<u64>,
    pub side: Side,
    /// Whether the hash let the group into the corpus; a held-back group
    /// has questions and no concepts.
    pub corpus: bool,
    pub concepts: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConceptKind {
    Decision,
    Constraint,
    Observation,
    Action,
}

/// Where a concept's text was copied or shortened from.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Source {
    Url { url: String },
    File { file: String, commit: String },
}

/// One concept. The labellers read the whole corpus, both sides, for every
/// question; a measurement of one side scores its questions against that
/// side's concepts only (`blind_measure.rs`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Concept {
    pub id: String,
    pub group: String,
    pub side: Side,
    pub kind: ConceptKind,
    pub text: String,
    pub source: Source,
    pub source_date: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub id: String,
    pub group: String,
    pub side: Side,
    pub issue: u64,
    pub batch: u32,
    pub query: String,
    pub kind: Kind,
}

/// One labeller's concepts for one question: those that answer it on their
/// own (grade 2) and those that help (grade 1).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub query: String,
    pub answers: Vec<String>,
    pub helps: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelFile {
    /// The labeller's model id.
    pub labeller: String,
    pub labels: Vec<Label>,
}

/// Who labelled, or who wrote the questions: a model id, and for a labeller
/// its family (PROTOCOL.md section 10).
#[derive(Debug, Clone, Deserialize)]
pub struct Model {
    pub model: String,
    #[serde(default)]
    pub family: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Labellers {
    pub a: Model,
    pub b: Model,
}

/// The part of `manifest.json` a reader needs: what a report must say about
/// the labels, the counts, and the hash each file was frozen with. The other
/// fields are `check_blind.py`'s, so they are not refused here.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub audit: String,
    pub labellers: Labellers,
    pub writer: Model,
    pub questions: usize,
    pub counts: BTreeMap<Side, BTreeMap<Kind, usize>>,
    /// File name to the SHA-256 of its bytes, in lowercase hex.
    pub sha256: BTreeMap<String, String>,
}

/// The files a measurement reads. Each must have a hash in the manifest.
pub const MEASURED_FILES: [&str; 5] = [
    "groups.json",
    "corpus.json",
    "queries.json",
    "labels-a.json",
    "labels-b.json",
];

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Clone)]
pub struct BlindSet {
    pub groups: Vec<Group>,
    /// The concepts of both sides together.
    pub corpus: Vec<Concept>,
    /// The questions of the calibration and the evaluation side. A
    /// measurement takes [`BlindSet::questions`]; this is for checks of the
    /// files as a whole.
    pub both_sides: Vec<Query>,
    pub a: LabelFile,
    pub b: LabelFile,
    pub manifest: Manifest,
}

/// Load the slice from its directory, `fixtures/eval/blind`.
pub fn load(dir: &Path) -> Result<BlindSet, String> {
    Ok(BlindSet {
        groups: read(dir, "groups.json")?,
        corpus: read(dir, "corpus.json")?,
        both_sides: read(dir, "queries.json")?,
        a: read(dir, "labels-a.json")?,
        b: read(dir, "labels-b.json")?,
        manifest: read(dir, "manifest.json")?,
    })
}

/// Every file under `dir` that is not the one the manifest froze: a hash
/// that differs, a file that cannot be read, and a file a measurement reads
/// that the manifest has no hash for. Empty for the frozen slice.
pub fn file_faults(dir: &Path, manifest: &Manifest) -> Vec<String> {
    let mut faults = Vec::new();
    for name in MEASURED_FILES {
        if !manifest.sha256.contains_key(name) {
            faults.push(format!("{name}: the manifest holds no hash for it"));
        }
    }
    for (name, frozen) in &manifest.sha256 {
        match std::fs::read(dir.join(name)) {
            Err(e) => faults.push(format!("{name}: {e}")),
            Ok(bytes) => {
                let found = sha256_hex(&bytes);
                if !found.eq_ignore_ascii_case(frozen) {
                    faults.push(format!(
                        "{name}: its SHA-256 is {found}, the manifest froze {frozen}"
                    ));
                }
            }
        }
    }
    faults
}

/// Load the slice and refuse it unless it is the frozen one: every file has
/// the hash the manifest froze, and [`validate`] finds nothing. Also returns
/// the SHA-256 of `manifest.json` as read, which a report carries, since no
/// file holds the manifest's own hash.
pub fn load_frozen(dir: &Path) -> Result<(BlindSet, String), String> {
    let manifest = std::fs::read(dir.join("manifest.json"))
        .map_err(|e| format!("{}: {e}", dir.join("manifest.json").display()))?;
    let set = load(dir)?;
    let mut faults = file_faults(dir, &set.manifest);
    faults.extend(validate(&set));
    if !faults.is_empty() {
        return Err(format!(
            "{} is not the frozen slice:\n{}",
            dir.display(),
            faults.join("\n")
        ));
    }
    Ok((set, sha256_hex(&manifest)))
}

impl BlindSet {
    /// The questions of one side.
    pub fn questions(&self, side: Side) -> impl Iterator<Item = &Query> {
        self.both_sides.iter().filter(move |q| q.side == side)
    }
}

impl Label {
    /// Every concept the label names, whatever its grade.
    pub fn named(&self) -> impl Iterator<Item = &str> {
        self.answers.iter().chain(&self.helps).map(String::as_str)
    }

    /// The question's class by this label alone (PROTOCOL.md section 6).
    pub fn class(&self) -> Kind {
        if !self.answers.is_empty() {
            Kind::Answerable
        } else if !self.helps.is_empty() {
            Kind::Partial
        } else {
            Kind::NoAnswer
        }
    }
}

/// The kind of a question on `side` from its two labels. A concept of the
/// other side, named by either labeller at any grade, decides before the
/// classes do.
pub fn kind_of(side: Side, a: &Label, b: &Label, side_of: &BTreeMap<&str, Side>) -> Kind {
    let crosses = a
        .named()
        .chain(b.named())
        .any(|c| side_of.get(c).is_some_and(|s| *s != side));
    if crosses {
        Kind::CrossSide
    } else if a.class() == b.class() {
        a.class()
    } else {
        Kind::Disputed
    }
}

fn check_side(
    errors: &mut Vec<String>,
    id: &str,
    group: &str,
    side: Side,
    group_side: &BTreeMap<&str, Side>,
) {
    match group_side.get(group) {
        None => errors.push(format!("{id}: unknown group {group}")),
        Some(s) if *s != side => errors.push(format!(
            "{id}: on {side:?}, but its group {group} is on {s:?}"
        )),
        Some(_) => {}
    }
}

/// The labels of one file by question, reporting whatever would make a
/// lookup miss or pick one of two.
fn by_question<'a>(
    errors: &mut Vec<String>,
    name: &str,
    file: &'a LabelFile,
    questions: &BTreeSet<&str>,
    side_of: &BTreeMap<&str, Side>,
) -> BTreeMap<&'a str, &'a Label> {
    let mut labels = BTreeMap::new();
    for l in &file.labels {
        if !questions.contains(l.query.as_str()) {
            errors.push(format!(
                "labels {name}: a label for unknown question {}",
                l.query
            ));
        }
        if labels.insert(l.query.as_str(), l).is_some() {
            errors.push(format!("labels {name}: {} is labelled twice", l.query));
        }
        let mut seen = BTreeSet::new();
        for c in l.named() {
            if !side_of.contains_key(c) {
                errors.push(format!(
                    "labels {name}: {} names unknown concept {c}",
                    l.query
                ));
            }
            if !seen.insert(c) {
                errors.push(format!("labels {name}: {} names {c} twice", l.query));
            }
        }
    }
    for q in questions {
        if !labels.contains_key(q) {
            errors.push(format!("labels {name}: no label for {q}"));
        }
    }
    labels
}

/// Every violation of what a reader relies on, not just the first.
pub fn validate(set: &BlindSet) -> Vec<String> {
    let mut errors = Vec::new();

    let mut group_side = BTreeMap::new();
    for g in &set.groups {
        if group_side.insert(g.id.as_str(), g.side).is_some() {
            errors.push(format!("{}: repeated group", g.id));
        }
    }
    let mut side_of = BTreeMap::new();
    for c in &set.corpus {
        if side_of.insert(c.id.as_str(), c.side).is_some() {
            errors.push(format!("{}: repeated concept id", c.id));
        }
        check_side(&mut errors, &c.id, &c.group, c.side, &group_side);
    }
    let mut questions = BTreeSet::new();
    for q in &set.both_sides {
        if !questions.insert(q.id.as_str()) {
            errors.push(format!("{}: repeated question id", q.id));
        }
        check_side(&mut errors, &q.id, &q.group, q.side, &group_side);
    }

    let a = by_question(&mut errors, "a", &set.a, &questions, &side_of);
    let b = by_question(&mut errors, "b", &set.b, &questions, &side_of);
    let mut counts: BTreeMap<(Side, Kind), usize> = BTreeMap::new();
    for q in &set.both_sides {
        *counts.entry((q.side, q.kind)).or_default() += 1;
        // A missing label is reported above.
        if let (Some(la), Some(lb)) = (a.get(q.id.as_str()), b.get(q.id.as_str())) {
            let want = kind_of(q.side, la, lb, &side_of);
            if q.kind != want {
                errors.push(format!(
                    "{}: kind {:?}, but the labels give {want:?}",
                    q.id, q.kind
                ));
            }
        }
    }

    if set.manifest.questions != set.both_sides.len() {
        errors.push(format!(
            "the manifest says {} questions, queries.json holds {}",
            set.manifest.questions,
            set.both_sides.len()
        ));
    }
    for side in SIDES {
        for kind in KINDS {
            let found = counts.get(&(side, kind)).copied().unwrap_or(0);
            let said = set
                .manifest
                .counts
                .get(&side)
                .and_then(|kinds| kinds.get(&kind))
                .copied();
            if said != Some(found) {
                errors.push(format!(
                    "the manifest counts {said:?} {kind:?} questions on {side:?}, queries.json holds {found}"
                ));
            }
        }
    }
    errors
}
