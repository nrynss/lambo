//! Lambo — agentic graph memory library.
//!
//! Lambo gives a group of agents a shared memory that is a graph rather than a
//! transcript. Agents write what they learn and what they did; Lambo links it,
//! scores it, and hands back the part that matters for the next query.
//!
//! # The primary type
//!
//! Everything routes through [`Memory`]. The MCP server and the CLI are both
//! thin wrappers over it.
//!
//! ```no_run
//! # async fn example() -> Result<(), lambo::LamboError> {
//! use lambo::{resolve_backends, LamboFile, Memory, RecallQuery};
//!
//! // In a real program the file comes from `lambo.toml`.
//! let backends = resolve_backends(LamboFile::default())?;
//!
//! let mem = Memory::builder()
//!     .session("demo")
//!     .agent("agent-a")
//!     // Cloned before `backends` is moved into `.backends()` below: a writer
//!     // built from a resolved backend MUST pass the config, or the [daemon]
//!     // cadence overrides the resolver applied are silently lost (see
//!     // `MemoryBuilder::backends`).
//!     .config(backends.config.clone())
//!     .backends(backends)
//!     .build()
//!     .await?;
//!
//! let result = mem.recall(RecallQuery {
//!     query: "user schema".into(),
//!     top_k: 5,
//!     max_tokens: 500,
//!     traversal_depth: 2,
//! }).await?;
//! println!("{}", result.context);
//!
//! mem.close().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # How a session behaves
//!
//! * **One writer.** A session has exactly one [`Memory`] writing it, held by a
//!   lease that a second writer is refused against by name. Readers query the
//!   store directly and take no lease.
//! * **Durability is eventual.** Writes land in an in-memory graph and a
//!   write-behind log, and flush to the store on an interval, in batched
//!   statements. [`Memory::stats`] reports the current lag, which is the loss
//!   bound. There is no on-disk journal, so a tail abandoned by a close that
//!   ran out of time is lost rather than replayed.
//! * **Canonization is earned.** Concepts become canonical facts from
//!   structural evidence, not because an agent declared one important. See
//!   [`CanonizationStatus`] and [`CanonizationEvent`].
//! * **Text is validated on the way in.** Control characters other than tab and
//!   newline, and invisible formatting characters such as bidi overrides, are
//!   refused. Invisible characters that real writing needs are kept in content
//!   and ignored when matching concepts, so they cannot mint a hidden duplicate.
//!
//! # Pluggable backends
//!
//! Backends are **Level B** pluggable: Cargo features compile adapters in, and
//! `lambo.toml` or the environment selects among them at runtime. One binary
//! carries every adapter it was built with. See
//! `docs/reference/config.mdx` ("Features").
//!
//! Implement [`GraphStore`] for durable storage and [`Embedder`] for vectors.
//! A store declares what it can do through [`Capabilities`]: only a store
//! reporting `VECTOR_SEARCH` serves recall's vector leg, and the others fall
//! back to keyword matching plus graph expansion.
//!
//! # Where to look next
//!
//! * [`Memory`] and [`MemoryBuilder`] — the API surface.
//! * [`types`] — the contracts every surface shares.
//! * [`store`] and [`embed`] — the adapter traits and the shipped adapters.
//! * [`mcp`] and [`cli`] — the two user-facing surfaces, and [`surface`] — the
//!   request limits and validation they share.

pub mod canon;
pub mod cli;
pub mod config;
pub mod daemon;
pub mod embed;
pub mod feedback;
#[cfg(feature = "fixtures")]
pub mod fixtures;
#[cfg(test)]
mod formal_constants_tests;
#[cfg(test)]
mod formal_oracle_tests;
// Shared Google OAuth: the Gemini embedder's Vertex calls and the Postgres store's
// Cloud SQL IAM login are one identity and one code path (2026-08-24).
#[cfg(any(feature = "embed-gemini", feature = "store-postgres"))]
pub mod gcp_auth;
pub mod graph;
#[cfg(any(
    feature = "embed-bge",
    feature = "embed-gemini",
    feature = "recall-elastic",
    feature = "store-postgres",
))]
mod http_client;
pub mod ledger;
pub mod mcp;
pub mod memory;
// The credential transport rule (https, or http to loopback) shared by the
// hosted embedders and the `[recall]` Elasticsearch tier.
#[cfg(any(feature = "embed-bge", feature = "recall-elastic"))]
pub(crate) mod net;
pub mod recall;
pub mod resolve;

pub mod session;
pub mod store;
pub mod surface;
#[cfg(test)]
pub mod test_util;
pub mod time;
#[cfg(test)]
mod timestamp_text_tests;
pub mod types;
pub mod writeq;

pub use config::{Config, DaemonConfig, LamboFile, RecallWeights, ScoringWeights};
#[cfg(feature = "embed-bge")]
pub use embed::BgeM3LlamaCppEmbedder;

pub use canon::{
    CanonizationTask, EvalOutcome, EvalParams, Evaluator, PromotionPolicy, PromotionScorer,
};
pub use daemon::Daemon;
pub use embed::{
    build_embedder, cosine, embedder_from_env, EmbedError, Embedder, EmbedderConfig, EmbedderKind,
};
#[cfg(feature = "embed-fixture")]
pub use embed::{near_far_contract, FixtureEmbedder, FAR, NEAR_A, NEAR_B, NEAR_PAIR};
pub use graph::Graph;
pub use memory::{
    CanonicalMemory, DryRun, GcStats, GcSweepSummary, ImpactReport, LayerCopy, LayerRef,
    LayerTopLegs, LayeredHit, LayeredRecall, Memory, MemoryBuilder, MemoryStats, MissingVectors,
};
pub use recall::layered::{DEFAULT_LAYER_MIN_SIMILARITY, DEFAULT_LAYER_WEIGHT};

pub use resolve::{
    assert_session_embedding_compatible, check_vector_compatibility, resolve_backends,
    resolve_from_config_path, resolve_store_only, resolve_store_only_read_only, ResolvedBackends,
    RESOLVE_ENV_VARS,
};

#[cfg(feature = "store-memory")]
pub use store::MemoryStore;
pub use store::{
    build_store, store_dsn_identity, store_from_env, ActiveSessionLease, CanonizationCounts,
    Capabilities, GraphStore, SessionHealth, StoreConfig, StoreKind,
};

// Explicit re-exports (no `types::*` glob — keeps the public surface auditable).
pub use types::{
    AgentId, CanonizationEvent, CanonizationStatus, Concept, ConceptCitations, ConceptName,
    ConceptNaming, ConceptType, DaemonEvent, DemotionReason, DependentEnd, Edge, EdgeType,
    EmbeddingContract, EmbeddingSource, GraphSnapshot, ImageMimeWire, Interaction, InteractionSpan,
    LamboError, MatchStrategy, Mutation, MutationBatch, Node, NodeId, OwnWords, PinnedCitations,
    PinnedReference, ProvisionalConfidence, RecallHit, RecallQuery, RecallResult,
    ReferenceCandidate, ReferenceField, ReferenceRefusal, ReferenceRefusalKind, Reservation,
    RetiredAlias, ScoreTable, Scored, SessionId, SourceModality, StoreError, Synonym, TextMatch,
    TopLegs, VectorOrigin,
};
