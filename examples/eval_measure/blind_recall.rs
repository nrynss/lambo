//! What lambo's own recall says of a question (#190): the best score of its
//! keyword leg, the best of its vector leg, and the confidence it makes of
//! the two (`src/recall/confidence.rs`).
//!
//! Two of the rules of #174 are about these numbers. They are read from
//! `Memory::recall`, over a session that holds the concepts of one side, so
//! no formula of the engine is written a second time here.
//!
//! **The session** is made for one run, in a folder of its own that is
//! removed when the run ends, also when it fails. Its store is a new SQLite
//! file named here and nowhere else: no `lambo.toml` and no `LAMBO_*` store
//! setting is read. Each concept is stored by a derive of its own, so it is
//! embedded as `"{t} — {t}"`, and semantic merging is off, so every concept
//! stays one. If two end up as one all the same, there is no result.
//!
//! No message quotes a question or a concept, and none holds a score.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lambo::graph::derive::ParentOf;
use lambo::{
    build_store, ConceptType, Config, Embedder, EmbeddingContract, Memory, NodeId, RecallQuery,
    RecallResult, StoreConfig, StoreKind,
};

use super::blind::{Concept, ConceptKind, Query};

/// The one formula whose values are compared. Recall has a second one for a
/// recall without a vector leg, which is another quantity.
pub const CONFIDENCE_BASIS: &str = "noisy-or-v0";

/// The scores of a recall whose keyword and vector legs both ran.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Legs {
    pub bm25: f64,
    pub vector_cosine: f64,
    pub confidence: f64,
}

/// What recall said of one question.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recalled {
    /// `None` when the keyword leg or the vector leg gave no score. Recall
    /// runs neither for a dependency question that it answers by following
    /// edges.
    pub legs: Option<Legs>,
    /// One leg gave a score and the other did not, which is a failed embed
    /// or a failed read and not a property of the question.
    pub only_one_leg: bool,
    /// The question is a concept's durable name. No concept here has one.
    pub exact_name: bool,
}

/// Reads one recall. Both legs without a confidence is a contract that
/// recall has no constant for, which holds for every question, so it stops
/// the run.
pub fn read(id: &str, result: &RecallResult) -> Result<Recalled, String> {
    let top = &result.top_legs;
    let legs = match (top.bm25, top.vector_cosine) {
        (Some(bm25), Some(vector_cosine)) => {
            let confidence = result.confidence.as_ref().ok_or_else(|| {
                format!(
                    "{id}: recall gave no confidence, so this embedding contract has no \
                     measured null median"
                )
            })?;
            if confidence.basis != CONFIDENCE_BASIS {
                return Err(format!(
                    "{id}: recall's confidence is {}, not {CONFIDENCE_BASIS}",
                    confidence.basis
                ));
            }
            Some(Legs {
                bm25,
                vector_cosine,
                confidence: confidence.value,
            })
        }
        _ => None,
    };
    Ok(Recalled {
        legs,
        only_one_leg: top.bm25.is_some() != top.vector_cosine.is_some(),
        exact_name: top.exact_name_match,
    })
}

/// A new folder, removed with all it holds when this is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Scratch, String> {
        let folder = parent.join(format!("lambo-eval-blind-{}", NodeId::new().0));
        std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(Scratch(folder))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("  could not remove {}: {e}", self.0.display());
        }
    }
}

/// The type a concept is stored under. It is in neither leg's score: the
/// keyword leg reads the text, and the vector is of the framed text.
fn concept_type(kind: ConceptKind) -> ConceptType {
    match kind {
        ConceptKind::Decision => ConceptType::Logic,
        ConceptKind::Constraint => ConceptType::Constraint,
        ConceptKind::Observation | ConceptKind::Action => ConceptType::Observation,
    }
}

async fn open(
    folder: &Path,
    embedder: Arc<dyn Embedder>,
    contract: &EmbeddingContract,
) -> Result<Memory, String> {
    let store = build_store(StoreConfig {
        kind: StoreKind::Sqlite,
        path: Some(folder.join("session.db").display().to_string()),
        vector_dim: Some(contract.dim),
        ..StoreConfig::default()
    })
    .map_err(|e| format!("the scratch store: {e}"))?;
    store
        .init_schema()
        .await
        .map_err(|e| format!("the scratch store: {e}"))?;
    let config = Config {
        // No semantic merging: only a cosine of 1 reaches this.
        semantic_match_threshold: 1.0,
        calibrated_merge_threshold: false,
        // The first cycle runs at once and no later one runs during the run.
        daemon_tick_interval: Duration::from_secs(3_600),
        ..Config::default()
    };
    Memory::builder()
        .session("eval-blind")
        .agent("eval")
        .store(store)
        .embedder(embedder)
        .embedding_contract(contract.clone())
        .config(config)
        .build()
        .await
        .map_err(|e| format!("the scratch session: {e}"))
}

async fn store_concepts(memory: &Memory, concepts: &[&Concept]) -> Result<(), String> {
    let mut stored: HashMap<NodeId, &str> = HashMap::new();
    for c in concepts {
        let out = memory
            .derive(
                &[(c.text.as_str(), concept_type(c.kind))],
                &ParentOf::none(),
            )
            .await
            .map_err(|e| {
                let why = e.to_string().replace(&c.text, "(its text)");
                format!("storing concept {}: {why}", c.id)
            })?;
        let merged = out.matched.first().or(out.semantic_merged.first());
        match (out.created.as_slice(), merged) {
            ([node], None) => {
                stored.insert(*node, &c.id);
            }
            (_, merged) => {
                let other = merged.and_then(|node| stored.get(node));
                return Err(format!(
                    "concepts {} and {} ended up as one in the scratch session",
                    other.unwrap_or(&"(unknown)"),
                    c.id
                ));
            }
        }
    }
    Ok(())
}

async fn ask(memory: &Memory, questions: &[&Query]) -> Result<Vec<Recalled>, String> {
    let config = memory.config();
    let mut out = Vec::with_capacity(questions.len());
    for q in questions {
        let result = memory
            .recall(RecallQuery {
                query: q.query.clone(),
                top_k: config.default_top_k,
                max_tokens: config.default_max_tokens,
                traversal_depth: config.default_traversal_depth,
            })
            .await
            .map_err(|e| {
                let why = e.to_string().replace(&q.query, "(its text)");
                format!("recalling question {}: {why}", q.id)
            })?;
        out.push(read(&q.id, &result)?);
    }
    Ok(out)
}

/// Recall's scores of each question, in the order of `questions`, over a new
/// session that holds `concepts`. The session's folder is made in
/// `scratch_in` and is gone when this returns.
pub async fn recall_all(
    scratch_in: &Path,
    embedder: Arc<dyn Embedder>,
    contract: &EmbeddingContract,
    concepts: &[&Concept],
    questions: &[&Query],
) -> Result<Vec<Recalled>, String> {
    let scratch = Scratch::new(scratch_in)?;
    let memory = open(&scratch.0, embedder, contract).await?;
    let recalled = match store_concepts(&memory, concepts).await {
        Ok(()) => ask(&memory, questions).await,
        Err(e) => Err(e),
    };
    // The store's file is closed before its folder goes.
    let closed = memory.close().await;
    drop(memory);
    drop(scratch);
    let recalled = recalled?;
    closed.map_err(|e| format!("closing the scratch session: {e}"))?;
    Ok(recalled)
}
