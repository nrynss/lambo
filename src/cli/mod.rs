//! CLI surface (spec §6.2) — read verbs are lease-free reader processes;
//! write verbs open exactly one [`Memory`] (which acquires the T8.6 writer
//! lease), perform the op, and [`Memory::close`].
//!
//! The request limits and validators the CLI enforces live in
//! [`crate::surface`], shared with MCP, the web portal and the write queue;
//! [`caps`] adapts them to [`CliError`] and re-exports them.

pub mod canon;
pub mod caps;
pub mod demo;
pub mod derive;
pub mod derive_image;
pub mod embed;
pub mod erase_session;
pub mod inspect;
pub mod names;
pub mod provision;
pub mod re_embed;
pub mod recall;
pub mod recall_index;
pub mod record_action;
pub mod reserve;
pub mod saints;
pub mod serve_web;
pub mod session;
pub mod stats;

pub use caps::{check_size, CliError, ConceptKind};

use std::sync::Arc;

use parking_lot::RwLock;

use crate::graph::index::InvertedIndex;
use crate::graph::Graph;
use crate::memory::Memory;
use crate::resolve::{assert_session_embedding_compatible, ResolvedBackends};
use crate::store::GraphStore;
use crate::types::{EmbeddingContract, LamboError, SessionId};

/// Session materialized for a lease-free reader command.
pub(crate) struct LoadedReader {
    pub graph: Arc<RwLock<Graph>>,
    pub index: Arc<RwLock<InvertedIndex>>,
    pub session: SessionId,
}

/// Load a session as a reader process (spec §2.2). Never touches the lease.
///
/// Uses the async core, not the sync `load_session` wrapper (that parks a
/// worker thread). A missing session is a first use — empty graph + index.
/// Store-only readers attach no embedder, so there is no contract to enforce
/// against; see [`load_reader_graph_with_contract`] for the embedder-bearing
/// reader path.
pub(crate) async fn load_reader_graph(
    store: &dyn GraphStore,
    session: &str,
) -> Result<LoadedReader, CliError> {
    load_reader_graph_with_contract(store, session, None).await
}

/// Reader variant that carries an [`EmbeddingContract`] to enforce (T1 part 2 #1).
///
/// `Some(contract)` refuses when the stored session disagrees with the live
/// embedder (exactly like `assert_session_embedding_compatible`); `None`
/// (store-only reader) attaches no embedder, so the check is skipped. A fresh
/// session is **not** stamped here — the writer owns stamping, so a reader
/// never mutates the session it merely reads.
pub(crate) async fn load_reader_graph_with_contract(
    store: &dyn GraphStore,
    session: &str,
    contract: Option<&EmbeddingContract>,
) -> Result<LoadedReader, CliError> {
    let session = SessionId::new(session);
    // E2E-F5: readers preflight too. The writer attach has done this since J3
    // F5, but `stats` / `saints` / `inspect` opened a store and read from it
    // with no schema check at all, so B4's live vector-width guarantee was
    // "on attach, on some verbs". Measured before this line existed: a config
    // at `vector_dim = 1536` against an initialized `vector(768)` Postgres
    // schema had `provision` and `derive` refuse by name and `stats` print a
    // normal snapshot at rc 0. No vector is misread on that path (`stats`
    // reads no vectors), so this closes a completeness gap rather than a
    // correctness bug: the point is that the guarantee is now "on attach",
    // full stop. `provision` is deliberately NOT routed through here, since
    // its whole job is to reach a store that has no schema yet.
    store
        .preflight_schema()
        .await
        .map_err(|e| CliError::Runtime(e.to_string()))?;
    let loaded = crate::store::load::load_session_async(store, &session)
        .await
        .map_err(|e| CliError::Runtime(e.to_string()))?;
    if let Some(contract) = contract {
        assert_session_embedding_compatible(loaded.graph.embedding(), contract)
            .map_err(|e| CliError::Runtime(e.to_string()))?;
    }
    Ok(LoadedReader {
        graph: Arc::new(RwLock::new(loaded.graph)),
        index: Arc::new(RwLock::new(loaded.index)),
        session,
    })
}

/// Open exactly one writer via [`MemoryBuilder::build`](crate::MemoryBuilder::build) (acquires the T8.6 lease).
///
/// A [`LamboError::Conflict`] is returned as-is — it already names the holder,
/// age, and `OPERATOR_OVERRIDE`.
pub(crate) async fn open_writer(
    backends: ResolvedBackends,
    session: &str,
    agent: &str,
) -> Result<Memory, CliError> {
    // Cadence overrides from `[daemon]` reach the writer here (T2), mirroring
    // `mcp::serve`'s `serve_builder`. Every full-resolve CLI writer verb (`derive` /
    // `record-action` / `reserve` / `release`) opens its one Memory through this
    // site; `serve` and `demo` use their own builders. So a lowered
    // `gc_interval` in lambo.toml is now honoured by these writer verbs too,
    // not silently dropped to `Config::default()` (T1-R1-2: `open_writer`
    // previously dropped `backends.config`). Resolution already validated the
    // cadence (T1's `resolve_backends`), so this cannot resurrect a degenerate
    // file.

    let config = backends.config.clone();
    Memory::builder()
        .session(session)
        .agent(agent)
        .config(config)
        .backends(backends)
        .build()
        .await
        .map_err(map_writer_err)
}

/// [`Memory::close`] after a write, so the lease is released and the tail is
/// durable. A failed close is always surfaced (retryable per T8.1) even when
/// the op itself succeeded.
pub(crate) async fn close_writer(
    mem: Memory,
    out: Result<String, CliError>,
) -> Result<String, CliError> {
    close_writer_with(&mem, out, None).await
}

/// [`close_writer`] with a step that runs inside the close, after the final
/// flush and before the lease is released ([`Memory::close_with`], #396).
/// The step runs only when the close's result is `Ok`, and what it did is
/// the caller's to report: this returns what [`close_writer`] would have.
/// Not bounded, like [`close_writer`]: a step that never returns hangs the
/// command.
pub(crate) async fn close_writer_with(
    mem: &Memory,
    out: Result<String, CliError>,
    before_release: Option<crate::memory::BeforeRelease<'_>>,
) -> Result<String, CliError> {
    let close = mem.close_with(before_release).await;
    match (out, close) {
        (Ok(s), Ok(())) => Ok(s),
        (Err(e), Ok(())) => Err(e),
        (Ok(_), Err(e)) => Err(CliError::Runtime(format!("close: {e}"))),
        (Err(e), Err(close_err)) => Err(CliError::Runtime(format!(
            "{e}; close also failed: {close_err}"
        ))),
    }
}

fn map_writer_err(err: LamboError) -> CliError {
    // Conflict already names the holder / age / override. Keep the Display
    // text so subprocess tests can match `single-writer` and the agent token.
    CliError::Runtime(err.to_string())
}

#[cfg(all(test, feature = "store-memory", feature = "embed-fixture"))]
mod tests {
    use super::*;
    use crate::cli::caps::{check_size, MAX_CONTENT_BYTES};
    use crate::embed::{EmbedderConfig, EmbedderKind, FixtureEmbedder};
    use crate::mcp::server::{
        DeriveParams, RecallParams, RecordActionParams, WireConcept, WireConceptType, WireParentOf,
        WireResource,
    };
    use crate::mcp::LamboServer;
    use crate::store::lease::{LeaseHolder, LeaseOutcome};
    use crate::store::{Capabilities, StoreConfig, StoreKind};
    use crate::time::Timestamp;
    use crate::types::{
        CanonizationEvent, EmbeddingContract, GraphSnapshot, InteractionSpan, MutationBatch,
        NodeId, Scored, StoreError,
    };
    use crate::MemoryStore;
    use async_trait::async_trait;
    use std::time::Duration;

    /// E2E-F5: every reader verb preflights the schema, so an un-provisioned
    /// or un-migrated store is refused by name instead of failing somewhere
    /// downstream (or, on Postgres, quietly serving a snapshot from a schema
    /// whose vector width disagrees with this process).
    ///
    /// Delete the `store.preflight_schema()` call in
    /// `load_reader_graph_with_contract` and this fails: the load still errors
    /// on a store with no tables, but with the adapter's raw complaint rather
    /// than the actionable `lambo provision` refusal, and on the Postgres width
    /// mismatch (which has real tables) it would not error at all.
    #[cfg(feature = "store-sqlite")]
    #[tokio::test]
    async fn reader_verbs_refuse_an_unprovisioned_store_by_name() {
        let store = crate::store::SqliteStore::connect("sqlite::memory:").unwrap();
        let err = match load_reader_graph(&store, "s1").await {
            Ok(_) => panic!("a reader must refuse a store with no schema"),
            Err(e) => e.to_string(),
        };
        assert!(
            err.contains("lambo provision"),
            "the reader refusal must be the actionable preflight one: {err}"
        );

        // And the same reader is happy once the store is provisioned, so the
        // preflight is a gate rather than a blanket refusal.
        store.init_schema().await.unwrap();
        assert!(
            load_reader_graph(&store, "s1").await.is_ok(),
            "a provisioned store must read normally"
        );
    }

    /// `Arc<MemoryStore>` as a `GraphStore` so sequential CLI commands can
    /// share one in-RAM store the way two process invocations share a file.
    /// The second field overrides advertised capabilities (T83-5: claim
    /// `VECTOR_SEARCH` while the inner store has none).
    #[derive(Clone)]
    struct SharedMemory(Arc<MemoryStore>, Capabilities);

    #[async_trait]
    impl GraphStore for SharedMemory {
        async fn init_schema(&self) -> Result<(), StoreError> {
            self.0.init_schema().await
        }
        fn capabilities(&self) -> Capabilities {
            self.1
        }
        fn vector_dimensions(&self) -> Option<usize> {
            self.0.vector_dimensions()
        }
        async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
            self.0.flush(batch, token).await
        }
        async fn load_session(&self, session: &SessionId) -> Result<GraphSnapshot, StoreError> {
            self.0.load_session(session).await
        }
        async fn keyword_candidates(
            &self,
            session: &SessionId,
            tokens: &[String],
            limit: usize,
        ) -> Result<Vec<Scored<NodeId>>, StoreError> {
            self.0.keyword_candidates(session, tokens, limit).await
        }
        async fn vector_candidates(
            &self,
            session: &SessionId,
            embedding: &[f32],
            limit: usize,
        ) -> Result<Vec<Scored<NodeId>>, StoreError> {
            self.0.vector_candidates(session, embedding, limit).await
        }
        async fn vector_candidates_checked(
            &self,
            session: &SessionId,
            embedding: &[f32],
            expected_contract: &EmbeddingContract,
            limit: usize,
        ) -> Result<Vec<Scored<NodeId>>, StoreError> {
            self.0
                .vector_candidates_checked(session, embedding, expected_contract, limit)
                .await
        }
        async fn blast_radius(
            &self,
            session: &SessionId,
            node: NodeId,
            min_edge_age: Duration,
            now: Timestamp,
        ) -> Result<u64, StoreError> {
            self.0.blast_radius(session, node, min_edge_age, now).await
        }
        async fn interaction_span(
            &self,
            session: &SessionId,
            node: NodeId,
            min_age: Duration,
            now: Timestamp,
        ) -> Result<InteractionSpan, StoreError> {
            self.0.interaction_span(session, node, min_age, now).await
        }
        async fn interaction_span_with_window(
            &self,
            session: &SessionId,
            node: NodeId,
            min_age: Duration,
            now: Timestamp,
            window: Duration,
        ) -> Result<InteractionSpan, StoreError> {
            self.0
                .interaction_span_with_window(session, node, min_age, now, window)
                .await
        }
        async fn record_canonization(
            &self,
            event: &CanonizationEvent,
            token: Option<u64>,
        ) -> Result<(), StoreError> {
            self.0.record_canonization(event, token).await
        }
        async fn acquire_lease(
            &self,
            session: &SessionId,
            holder: &LeaseHolder,
            ttl: Duration,
        ) -> Result<LeaseOutcome, StoreError> {
            self.0.acquire_lease(session, holder, ttl).await
        }
        async fn refresh_lease(
            &self,
            session: &SessionId,
            holder: &LeaseHolder,
            ttl: Duration,
        ) -> Result<LeaseOutcome, StoreError> {
            self.0.refresh_lease(session, holder, ttl).await
        }
        async fn release_lease(
            &self,
            session: &SessionId,
            holder: &LeaseHolder,
        ) -> Result<(), StoreError> {
            self.0.release_lease(session, holder).await
        }
    }

    fn backends_on(store: Arc<MemoryStore>) -> ResolvedBackends {
        ResolvedBackends {
            store: Box::new(SharedMemory(store, Capabilities::empty())),
            embedder: Box::new(FixtureEmbedder::new()),
            store_cfg: StoreConfig {
                kind: StoreKind::Memory,
                dsn: None,
                path: None,
                vector_dim: None,
            },
            embedder_cfg: EmbedderConfig {
                kind: EmbedderKind::Fixture,
                dim: 1024,
                llama_url: None,
                llama_model: None,
                ..Default::default()
            },
            embedding: EmbeddingContract {
                kind: "fixture".into(),
                model: None,
                dim: 1024,
            },
            allow_embedding_mismatch: false,
            config: crate::Config::default(),
        }
    }

    /// Wait for a J3 ack's write to be applied.
    ///
    /// The CLI half of this differential writes synchronously (`Memory::derive`
    /// is unchanged); the MCP half acks before the embedder. Comparing the two
    /// without waiting compares a written graph against an unwritten one — so
    /// the wait is not test scaffolding around a defect, it is the differential
    /// being honest about which surface is asynchronous.
    async fn await_receipt(
        server: &crate::mcp::LamboServer,
        agent_id: &str,
        ack: &rmcp::model::CallToolResult,
    ) {
        let id: crate::writeq::ReceiptId = ack.structured_content.as_ref().expect("ack payload")
            ["receipt"]
            .as_str()
            .expect("ack carries a receipt id")
            .parse()
            .expect("a well-formed receipt id");
        let answer = server
            .memory()
            .pipeline()
            .wait(
                &crate::types::AgentId::new(agent_id),
                id,
                crate::writeq::RECEIPT_WAIT_MAX,
            )
            .await;
        assert_eq!(
            answer.tag(),
            "applied",
            "the MCP write did not apply: {}",
            answer.describe()
        );
    }

    fn hit_contents(context: &str) -> Vec<String> {
        // T5.3 hit lines start with the concept text before ` [`.
        let mut out: Vec<String> = context
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('⚑') {
                    return None;
                }
                line.split(" [").next().map(|s| s.trim().to_string())
            })
            .filter(|s| !s.is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    #[tokio::test]
    async fn cli_mcp_differential_derive_record_recall() {
        // Isolated sessions, same ops via CLI command functions vs LamboServer
        // tools. Compare recall *content* (concept texts), not UUIDs/timestamps.
        let cli_store = Arc::new(MemoryStore::new());
        let mcp_store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let mcp_mem = Memory::builder()
            .session("cli-mcp-diff-mcp")
            .agent("agent-a")
            .store(mcp_store)
            .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn crate::embed::Embedder>)
            .embedding_contract(EmbeddingContract {
                kind: "fixture".into(),
                model: None,
                dim: 1024,
            })
            .flush_interval(Duration::from_secs(3_600))
            .build()
            .await
            .expect("mcp memory");
        let server = LamboServer::new(Arc::new(mcp_mem));

        let derived = crate::cli::derive::run(
            backends_on(cli_store.clone()),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "cli-mcp-diff-cli".into(),
                agent: "agent-a".into(),
                content: "user schema".into(),
                kind: ConceptKind::Entity,
                parent_of: vec!["auth middleware:user schema".into()],
                concept: vec!["auth middleware:entity".into()],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("cli derive");
        assert!(derived.contains("created"), "{derived}");

        let mcp_derived = server
            .derive_impl(DeriveParams {
                repo_scope: None,
                agent_id: "agent-a".into(),
                concepts: vec![
                    WireConcept {
                        name: None,
                        content: "user schema".into(),
                        concept_type: WireConceptType::Entity,
                        depends_on: None,
                        against: None,
                    },
                    WireConcept {
                        name: None,
                        content: "auth middleware".into(),
                        concept_type: WireConceptType::Entity,
                        depends_on: None,
                        against: None,
                    },
                ],
                parent_of: Some(vec![WireParentOf {
                    parent: "user schema".into(),
                    child: "auth middleware".into(),
                }]),
                event_time: None,
                scope: None,
            })
            .await;
        assert_eq!(mcp_derived.is_error, Some(false), "{mcp_derived:?}");
        // J3: the MCP write is acked before it is applied, so the differential
        // has to wait for it — otherwise it compares a CLI graph against an
        // MCP graph that has not been written yet. This is the read-your-writes
        // surface doing its job, and using it here is the point.
        await_receipt(&server, "agent-a", &mcp_derived).await;

        let recorded = crate::cli::record_action::run(
            backends_on(cli_store.clone()),
            crate::cli::record_action::Args {
                repo_scope: None,
                session: "cli-mcp-diff-cli".into(),
                agent: "agent-a".into(),
                action: "create user".into(),
                produces: vec!["user schema".into()],
                modifies: vec![],
                depends_on: vec!["auth middleware".into()],
                against: Vec::new(),
            },
        )
        .await
        .expect("cli record-action");
        assert!(recorded.contains("create user"), "{recorded}");

        let mcp_action = server
            .record_action_impl(RecordActionParams {
                repo_scope: None,
                agent_id: "agent-a".into(),
                action: "create user".into(),
                event_time: None,
                produces: Some(vec![WireResource("user schema".into())]),
                modifies: None,
                depends_on: Some(vec![WireResource("auth middleware".into())]),
                against: None,
                scope: None,
            })
            .await;
        assert_eq!(mcp_action.is_error, Some(false), "{mcp_action:?}");
        await_receipt(&server, "agent-a", &mcp_action).await;

        let cli_ctx = crate::cli::recall::run(
            &backends_on(cli_store.clone()),
            "cli-mcp-diff-cli",
            "update user schema",
            Some(5),
            Some(500),
            Some(2),
        )
        .await
        .expect("cli recall");
        let mcp_recall = server
            .recall_impl(RecallParams {
                agent_id: "agent-a".into(),
                query: "update user schema".into(),
                top_k: Some(5),
                max_tokens: Some(500),
                traversal_depth: Some(2),
                ..Default::default()
            })
            .await;
        assert_eq!(mcp_recall.is_error, Some(false), "{mcp_recall:?}");
        let mcp_ctx = match &mcp_recall.content[0] {
            rmcp::model::ContentBlock::Text(t) => t.text.clone(),
            other => panic!("expected text, got {other:?}"),
        };

        let cli_hits = hit_contents(&cli_ctx);
        let mcp_hits = hit_contents(&mcp_ctx);
        assert_eq!(
            cli_hits, mcp_hits,
            "CLI and MCP recall must name the same concepts\nCLI:\n{cli_ctx}\nMCP:\n{mcp_ctx}"
        );
        for needle in ["user schema", "auth middleware", "create user"] {
            assert!(
                cli_ctx.contains(needle) && mcp_ctx.contains(needle),
                "both surfaces must mention {needle}\nCLI:\n{cli_ctx}\nMCP:\n{mcp_ctx}"
            );
        }

        server.memory().close().await.expect("mcp close");
    }

    #[tokio::test]
    async fn cli_refuses_oversized_and_control_char_like_mcp() {
        let store = Arc::new(MemoryStore::new());
        let big = "A".repeat(MAX_CONTENT_BYTES + 1);
        let err = crate::cli::derive::run(
            backends_on(store.clone()),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "cli-caps".into(),
                agent: "agent-a".into(),
                content: big,
                kind: ConceptKind::Entity,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
        assert!(err.to_string().contains("exceeds"), "{err}");

        let err = crate::cli::derive::run(
            backends_on(store),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "cli-caps".into(),
                agent: "agent-a".into(),
                content: "ok\u{0001}no".into(),
                kind: ConceptKind::Entity,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("U+0001"), "{err}");
        assert!(!err.to_string().contains('\u{0001}'), "{err}");
    }

    /// #22 PR 4: the image suffix is refused in a derived concept's text and
    /// in an action, as over MCP, and nothing is written.
    #[tokio::test]
    async fn cli_refuses_an_image_suffix_in_concept_text_like_mcp() {
        let store = Arc::new(MemoryStore::new());
        for (content, concept) in [
            ("render 17 [image:r17]", vec![]),
            (
                "render 17",
                vec!["Render 17 [IMAGE:r17]:entity".to_string()],
            ),
        ] {
            let err = crate::cli::derive::run(
                backends_on(store.clone()),
                crate::cli::derive::Args {
                    name: None,
                    repo_scope: None,
                    session: "cli-image-suffix".into(),
                    agent: "agent-a".into(),
                    content: content.into(),
                    kind: ConceptKind::Entity,
                    parent_of: vec![],
                    concept,
                    depends_on: Vec::new(),
                    against: Vec::new(),
                },
            )
            .await
            .unwrap_err();
            assert!(matches!(err, CliError::Usage(_)), "{err}");
            assert!(err.to_string().contains("only lambo_derive_image"), "{err}");
        }
        let err = crate::cli::record_action::run(
            backends_on(store.clone()),
            crate::cli::record_action::Args {
                repo_scope: None,
                session: "cli-image-suffix".into(),
                agent: "agent-a".into(),
                action: "dismissed [image:r17]".into(),
                produces: vec![],
                modifies: vec![],
                depends_on: vec![],
                against: Vec::new(),
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
        assert!(store
            .load_session(&SessionId::new("cli-image-suffix"))
            .await
            .map(|s| s.concepts.is_empty())
            .unwrap_or(true));
    }

    /// #198 part c: `lambo derive` prints the replacement candidates a
    /// hybrid write listed, after the summary, and prints exactly what it
    /// printed before when it listed none.
    #[tokio::test]
    async fn cli_derive_prints_replacement_candidates() {
        struct Constant;
        #[async_trait]
        impl crate::embed::Embedder for Constant {
            fn dimensions(&self) -> usize {
                1024
            }
            async fn embed(&self, _text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
                let mut v = vec![0.0; 1024];
                v[0] = 1.0;
                Ok(v)
            }
        }
        let store = Arc::new(MemoryStore::new());
        let backends = || ResolvedBackends {
            store: Box::new(crate::test_util::GraphRanked(
                crate::test_util::VectorSearchable(store.clone()),
            )),
            embedder: Box::new(Constant),
            ..backends_on(store.clone())
        };
        let derive = |content: &str| crate::cli::derive::Args {
            name: None,
            repo_scope: None,
            session: "cli-replacement".into(),
            agent: "agent-a".into(),
            content: content.into(),
            kind: ConceptKind::Logic,
            parent_of: vec![],
            concept: vec![],
            depends_on: Vec::new(),
            against: Vec::new(),
        };
        let first =
            crate::cli::derive::run(backends(), derive("the embedder listens on port 8080"))
                .await
                .expect("derive the first");
        assert_eq!(first, "derived 1 concept(s): 1 created, 0 matched existing");
        let out = crate::cli::derive::run(
            backends(),
            derive("after the clash the embedder moved to port 9090 behind the proxy"),
        )
        .await
        .expect("derive the second");
        let snap = store
            .load_session(&SessionId::new("cli-replacement"))
            .await
            .unwrap();
        let id_of = |text: &str| {
            snap.concepts
                .iter()
                .find(|c| c.content == text)
                .map(|c| crate::recall::format::short_id(c.id))
                .unwrap()
        };
        let old = id_of("the embedder listens on port 8080");
        let new = id_of("after the clash the embedder moved to port 9090 behind the proxy");
        assert_eq!(
            out,
            format!(
                "derived 1 concept(s): 1 created, 0 matched existing; 1 replacement \
                 candidate(s): existing concepts this write may replace (nothing recorded; cite \
                 one in against on a later call only if it really is replaced)\n  - {old} \
                 \"the embedder listens on port 8080\" (cosine 1.0000, for {new})"
            )
        );
    }

    /// #19(b): `--against` on `lambo derive` and `lambo record-action`
    /// records the contradiction and says so; a reference that names
    /// nothing is a usage error and writes nothing; more than eight is
    /// refused before the writer opens.
    #[tokio::test]
    async fn cli_against_records_contradictions_and_refuses_bad_references() {
        let store = Arc::new(MemoryStore::new());
        let derive = |content: &str, against: Vec<String>| crate::cli::derive::Args {
            name: None,
            repo_scope: None,
            session: "cli-against".into(),
            agent: "agent-a".into(),
            content: content.into(),
            kind: ConceptKind::Logic,
            parent_of: vec![],
            concept: vec![],
            depends_on: Vec::new(),
            against,
        };
        let plain = crate::cli::derive::run(
            backends_on(store.clone()),
            derive("brand x runs true to size", vec![]),
        )
        .await
        .expect("derive the belief");
        assert!(!plain.contains("contradiction"), "{plain}");
        let out = crate::cli::derive::run(
            backends_on(store.clone()),
            derive(
                "brand x runs a size small",
                vec!["brand x runs true to size".into()],
            ),
        )
        .await
        .expect("derive the contradiction");
        assert!(out.ends_with("; 1 contradiction(s) recorded"), "{out}");
        let out = crate::cli::record_action::run(
            backends_on(store.clone()),
            crate::cli::record_action::Args {
                repo_scope: None,
                session: "cli-against".into(),
                agent: "agent-a".into(),
                action: "returned the shirt".into(),
                produces: vec![],
                modifies: vec![],
                depends_on: vec![],
                against: vec!["brand x runs true to size".into()],
            },
        )
        .await
        .expect("record the contradicting action");
        assert!(out.contains("1 edge(s) added"), "{out}");
        let snap = store
            .load_session(&SessionId::new("cli-against"))
            .await
            .expect("load");
        assert_eq!(
            snap.edges
                .iter()
                .filter(|e| e.edge_type == crate::types::EdgeType::Contradicts)
                .count(),
            2
        );
        let concepts = snap.concepts.len();

        let err = crate::cli::derive::run(
            backends_on(store.clone()),
            derive("a third claim", vec!["no such belief".into()]),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
        assert!(
            err.to_string()
                .contains("against \"no such belief\" on \"a third claim\" names no concept"),
            "{err}"
        );
        let err = crate::cli::derive::run(
            backends_on(store.clone()),
            derive("a third claim", (0..9).map(|n| format!("r{n}")).collect()),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("at most 8"), "{err}");
        let err = crate::cli::record_action::run(
            backends_on(store.clone()),
            crate::cli::record_action::Args {
                repo_scope: None,
                session: "cli-against".into(),
                agent: "agent-a".into(),
                action: "returned another".into(),
                produces: vec![],
                modifies: vec![],
                depends_on: vec![],
                against: vec!["no such belief".into()],
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
        let snap = store
            .load_session(&SessionId::new("cli-against"))
            .await
            .expect("load");
        assert_eq!(snap.concepts.len(), concepts, "the refusals wrote nothing");
    }

    /// #25: the two count-cap refusals come from one builder each
    /// (`surface::validate::check_concept_count` / `check_action_targets`), so
    /// the CLI's usage error and MCP's tool error carry the same bytes.
    #[tokio::test]
    async fn cli_and_mcp_count_cap_refusals_are_byte_identical() {
        use crate::surface::limits::{MAX_ACTION_TARGETS, MAX_CONCEPTS_PER_DERIVE};
        use crate::surface::validate::{check_action_targets, check_concept_count};
        use rmcp::model::ContentBlock;

        fn mcp_text(r: &rmcp::model::CallToolResult) -> String {
            assert_eq!(r.is_error, Some(true), "{r:?}");
            match &r.content[0] {
                ContentBlock::Text(t) => t.text.clone(),
                other => panic!("expected text content, got {other:?}"),
            }
        }
        fn usage(e: CliError) -> String {
            match e {
                CliError::Usage(m) => m,
                other => panic!("a cap refusal is a usage error, got {other:?}"),
            }
        }

        let store = Arc::new(MemoryStore::new());
        let mcp_mem = Memory::builder()
            .session("cli-mcp-caps-mcp")
            .agent("agent-a")
            .store(Arc::new(MemoryStore::new()) as Arc<dyn GraphStore>)
            .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn crate::embed::Embedder>)
            .embedding_contract(EmbeddingContract {
                kind: "fixture".into(),
                model: None,
                dim: 1024,
            })
            .flush_interval(Duration::from_secs(3_600))
            .build()
            .await
            .expect("mcp memory");
        let server = LamboServer::new(Arc::new(mcp_mem));

        // One over the derive cap: the CLI counts the positional content too.
        let cli = crate::cli::derive::run(
            backends_on(store.clone()),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "cli-mcp-caps-cli".into(),
                agent: "agent-a".into(),
                content: "c0".into(),
                kind: ConceptKind::Entity,
                parent_of: vec![],
                concept: (1..=MAX_CONCEPTS_PER_DERIVE)
                    .map(|i| format!("c{i}:entity"))
                    .collect(),
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .unwrap_err();
        let mcp = server
            .derive_impl(DeriveParams {
                repo_scope: None,
                agent_id: "agent-a".into(),
                concepts: (0..=MAX_CONCEPTS_PER_DERIVE)
                    .map(|i| WireConcept {
                        name: None,
                        content: format!("c{i}"),
                        concept_type: WireConceptType::Entity,
                        depends_on: None,
                        against: None,
                    })
                    .collect(),
                parent_of: None,
                event_time: None,
                scope: None,
            })
            .await;
        let shared = check_concept_count(MAX_CONCEPTS_PER_DERIVE + 1).unwrap_err();
        assert_eq!(usage(cli), shared);
        assert_eq!(mcp_text(&mcp), shared);

        // One over the action-target cap, split across the lists.
        let produces: Vec<String> = (0..MAX_ACTION_TARGETS).map(|i| format!("p{i}")).collect();
        let cli = crate::cli::record_action::run(
            backends_on(store),
            crate::cli::record_action::Args {
                repo_scope: None,
                session: "cli-mcp-caps-cli".into(),
                agent: "agent-a".into(),
                action: "touch everything".into(),
                produces: produces.clone(),
                modifies: vec!["m0".into()],
                depends_on: vec![],
                against: Vec::new(),
            },
        )
        .await
        .unwrap_err();
        let mcp = server
            .record_action_impl(RecordActionParams {
                repo_scope: None,
                agent_id: "agent-a".into(),
                action: "touch everything".into(),
                event_time: None,
                produces: Some(produces.into_iter().map(WireResource).collect()),
                modifies: Some(vec![WireResource("m0".into())]),
                depends_on: None,
                against: None,
                scope: None,
            })
            .await;
        let shared = check_action_targets(MAX_ACTION_TARGETS + 1).unwrap_err();
        assert_eq!(usage(cli), shared);
        assert_eq!(mcp_text(&mcp), shared);

        server.memory().close().await.expect("mcp close");
    }

    #[test]
    fn shared_validators_are_the_caps_module() {
        // Once extracted, MCP and CLI cannot drift: there is one check_size.
        let err = check_size("query", "ok\u{0001}no").unwrap_err();
        assert!(err.contains("U+0001"), "{err}");
        let big = "A".repeat(MAX_CONTENT_BYTES + 1);
        assert!(check_size("content", &big).is_err());
        assert_eq!(MAX_CONTENT_BYTES, crate::cli::caps::MAX_CONTENT_BYTES);
    }

    #[tokio::test]
    async fn parent_of_writes_hierarchical_edge_parent_to_child() {
        let store = Arc::new(MemoryStore::new());
        crate::cli::derive::run(
            backends_on(store.clone()),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "t83-parent-of".into(),
                agent: "agent-a".into(),
                content: "user schema".into(),
                kind: ConceptKind::Entity,
                parent_of: vec!["auth middleware:user schema".into()],
                concept: vec!["auth middleware:entity".into()],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("derive");

        let loaded =
            load_reader_graph(&SharedMemory(store, Capabilities::empty()), "t83-parent-of")
                .await
                .expect("load");
        let g = loaded.graph.read();
        let parent = g
            .concepts()
            .find(|c| c.content == "user schema")
            .map(|c| c.id)
            .expect("parent");
        let child = g
            .concepts()
            .find(|c| c.content == "auth middleware")
            .map(|c| c.id)
            .expect("child");
        assert!(
            g.edge_between(parent, child, crate::types::EdgeType::Hierarchical)
                .is_some(),
            "Hierarchical edge must run parent → child (right of colon → left of --parent-of)"
        );
        assert!(
            g.edge_between(child, parent, crate::types::EdgeType::Hierarchical)
                .is_none(),
            "an inverted parent_of map must fail this test"
        );
    }

    #[tokio::test]
    async fn reader_recall_does_not_spawn_gc_or_mutate_epoch() {
        let src = include_str!("recall.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
        assert!(
            !prod.contains(".spawn()") && !prod.contains("Daemon::spawn"),
            "readers never spawn GC (spawn = writer); adding daemon.spawn() in recall.rs must fail this test"
        );

        let store = Arc::new(MemoryStore::new());
        crate::cli::derive::run(
            backends_on(store.clone()),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "t83-no-gc".into(),
                agent: "agent-a".into(),
                content: "user schema".into(),
                kind: ConceptKind::Entity,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("derive");

        let before = load_reader_graph(
            &SharedMemory(store.clone(), Capabilities::empty()),
            "t83-no-gc",
        )
        .await
        .expect("load before");
        let epoch_before = before.graph.read().epoch();
        let statuses_before: Vec<_> = {
            let g = before.graph.read();
            let mut v: Vec<_> = g
                .concepts()
                .map(|c| (c.id, c.canonization_status))
                .collect();
            v.sort_by_key(|(id, _)| id.0);
            v
        };

        crate::cli::recall::run(
            &backends_on(store.clone()),
            "t83-no-gc",
            "user schema",
            Some(5),
            Some(500),
            Some(2),
        )
        .await
        .expect("recall");

        let after = load_reader_graph(&SharedMemory(store, Capabilities::empty()), "t83-no-gc")
            .await
            .expect("load after");
        let epoch_after = after.graph.read().epoch();
        let statuses_after: Vec<_> = {
            let g = after.graph.read();
            let mut v: Vec<_> = g
                .concepts()
                .map(|c| (c.id, c.canonization_status))
                .collect();
            v.sort_by_key(|(id, _)| id.0);
            v
        };
        assert_eq!(
            epoch_after, epoch_before,
            "reader recall must not mutate graph epoch"
        );
        assert_eq!(
            statuses_after, statuses_before,
            "reader recall must not mutate canonization statuses"
        );
    }

    struct FailingEmbedder;

    #[async_trait]
    impl crate::embed::Embedder for FailingEmbedder {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, _text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            Err(crate::embed::EmbedError::Unavailable("down".into()))
        }
    }

    #[tokio::test]
    async fn recall_prints_skipped_vector_leg_when_embed_fails() {
        let store = Arc::new(MemoryStore::new());
        crate::cli::derive::run(
            backends_on(store.clone()),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "t83-vector-skip".into(),
                agent: "agent-a".into(),
                content: "user schema".into(),
                kind: ConceptKind::Entity,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("derive");

        let backends = ResolvedBackends {
            store: Box::new(SharedMemory(store, Capabilities::VECTOR_SEARCH)),
            embedder: Box::new(FailingEmbedder),
            store_cfg: StoreConfig {
                kind: StoreKind::Memory,
                dsn: None,
                path: None,
                vector_dim: None,
            },
            embedder_cfg: EmbedderConfig {
                kind: EmbedderKind::Fixture,
                dim: 1024,
                llama_url: None,
                llama_model: None,
                ..Default::default()
            },
            embedding: EmbeddingContract {
                kind: "fixture".into(),
                model: None,
                dim: 1024,
            },
            allow_embedding_mismatch: false,
            config: crate::Config::default(),
        };
        let out = crate::cli::recall::run(
            &backends,
            "t83-vector-skip",
            "user schema",
            Some(5),
            Some(500),
            Some(2),
        )
        .await
        .expect("recall");
        assert!(
            out.contains("vector leg skipped"),
            "operator must see the skipped vector leg: {out}"
        );
        assert!(
            out.contains("query embedding failed"),
            "operator must see the embed failure: {out}"
        );
    }
    #[tokio::test]
    async fn open_writer_forwards_resolved_config_daemon_overrides() {
        // T2 regression (T2-R1-1): `open_writer` must carry the resolved
        // `[daemon]` cadence overrides into the Memory it builds. A non-default
        // sentinel `gc_interval = 17` makes the effective config observable; if
        // the writer ever fell back to `Config::default()` (the T1-R1-2
        // divergence this task exists to close), the assertion would fail.
        let store = Arc::new(MemoryStore::new());
        let mut backends = backends_on(store);
        backends.config.gc_interval = 17;
        let mem = open_writer(backends, "t2-daemon-config", "agent-a")
            .await
            .expect("open_writer carries the resolved config");
        assert_eq!(mem.config().gc_interval, 17);
        mem.close().await.expect("close releases the writer lease");
    }

    #[tokio::test]
    async fn reader_refuses_mismatched_embedding_contract() {
        // T1 part 2 #1 — the embedding contract was enforced for writers only
        // (`MemoryBuilder::build`); readers reached sessions through
        // `load_reader_graph`, which never checked it, so serve-web/recall
        // would happily attach a disagreeing embedder and return confident
        // nonsense. The refusal must hold on the READER path too, while a
        // store-only (None-contract) reader — which attaches no embedder —
        // must not error.
        let store = Arc::new(MemoryStore::new());
        // A writer stamps the session's live contract (dim 1024 fixture).
        {
            let mem = Memory::builder()
                .session("t1p2-reader-embed")
                .agent("writer")
                .store(store.clone() as Arc<dyn crate::store::GraphStore>)
                .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn crate::embed::Embedder>)
                .embedding_contract(EmbeddingContract {
                    kind: "fixture".into(),
                    model: None,
                    dim: 1024,
                })
                .flush_interval(Duration::from_secs(3_600))
                .build()
                .await
                .expect("writer build stamps the contract");
            mem.close().await.expect("writer close persists it");
        }

        let shared = SharedMemory(store.clone(), Capabilities::empty());

        // Agreeing contract → loads.
        let agreeing = EmbeddingContract {
            kind: "fixture".into(),
            model: None,
            dim: 1024,
        };
        load_reader_graph_with_contract(&shared, "t1p2-reader-embed", Some(&agreeing))
            .await
            .expect("an agreeing embedder contract loads");

        // Disagreeing contract → REFUSAL (this is the invariant that once
        // passed silently).
        let disagreeing = EmbeddingContract {
            kind: "fixture".into(),
            model: None,
            dim: 512,
        };
        let err =
            match load_reader_graph_with_contract(&shared, "t1p2-reader-embed", Some(&disagreeing))
                .await
            {
                Ok(_) => panic!("a disagreeing embedder contract must refuse"),
                Err(e) => e,
            };
        let msg = err.to_string();
        assert!(
            msg.to_lowercase().contains("incompatible"),
            "refusal must name the incompatibility: {msg}"
        );
        // Acceptance #1 (T1b-R1-6): the message must name the model that WROTE
        // the vectors — the stored contract's dim (1024), not just "incompatible".
        assert!(
            msg.contains("dim=1024"),
            "refusal must name the stored/writing contract's dim (1024): {msg}"
        );

        // Store-only reader (no contract → no embedder attached) does not error.
        load_reader_graph(&shared, "t1p2-reader-embed")
            .await
            .expect("a store-only reader attaches no embedder, so no mismatch");
    }
}

#[cfg(all(test, feature = "store-sqlite", feature = "embed-fixture"))]
mod sqlite_tests {
    use super::*;
    use crate::cli::caps::ConceptKind;
    use crate::resolve::resolve_from_config_path;
    use crate::store::StoreKind;

    /// One list, shared with `src/main.rs` and the three integration tests
    /// that spawn the binary. Both users of this module — `resolve_clean` and
    /// the T83 sqlite walk — go through `load_resolved` /
    /// `resolve_from_config_path`, which overlay every one of these on top of
    /// the `--config` file, so a variable missing from the list is a test that
    /// resolves something other than what it wrote to disk.
    const ENV_KEYS: &[&str] = crate::resolve::RESOLVE_ENV_VARS;

    fn scratch() -> (crate::test_util::ScratchDir, std::path::PathBuf) {
        let dir = crate::test_util::ScratchDir::new("lambo-cli-sqlite");
        let db = dir.join("t.sqlite");
        let cfg = dir.join("lambo.toml");
        std::fs::write(
            &cfg,
            format!(
                "[store]\nkind = \"sqlite\"\npath = \"{}\"\n\n[embedder]\nkind = \"fixture\"\ndim = 1024\n",
                db.display()
            ),
        )
        .unwrap();
        (dir, cfg)
    }

    fn resolve_clean(cfg: &std::path::Path) -> ResolvedBackends {
        let env = crate::test_util::env_lock();
        resolve_clean_locked(cfg, &env)
    }

    /// The body of [`resolve_clean`], for a caller that already holds the env
    /// lock.
    ///
    /// `env_lock` is a plain non-reentrant `Mutex`, so a test that has to set a
    /// variable *and* resolve cannot call `resolve_clean` — it would deadlock —
    /// and the alternative it reaches for instead is to set the variable, drop
    /// the guard, and resolve unlocked. That leaves the value visible to every
    /// other test in this binary for the length of the call, which is how a
    /// suite-wide flake gets built out of two individually correct tests. Taking
    /// the guard by reference makes "I already hold it" expressible, so the
    /// whole set → resolve → restore sequence stays inside one critical
    /// section.
    fn resolve_clean_locked(
        cfg: &std::path::Path,
        env: &crate::test_util::EnvGuard,
    ) -> ResolvedBackends {
        for k in ENV_KEYS {
            env.remove(k);
        }
        resolve_from_config_path(Some(cfg)).expect("resolve sqlite")
    }

    /// **P3-5.** `resolve_clean` must actually resolve clean.
    ///
    /// When the `promotion_policy` override landed it was added to
    /// `src/main.rs`'s copy of the clean-slate list and not to this module's
    /// byte-identical one. Nothing failed: no assertion on this path runs long
    /// enough for `Solo` to promote anything, so an ambient
    /// `LAMBO_PROMOTION_POLICY=Solo` silently changed what the T83 walk
    /// resolved without changing what it observed. That is the least useful way
    /// for a hermeticity list to be wrong, and a live trap for the next
    /// canonization assertion added here. Both lists are now
    /// `resolve::RESOLVE_ENV_VARS`.
    ///
    /// The second assertion is a control, not a second finding: it proves the
    /// selector genuinely reaches `ResolvedBackends.config` on this path, so
    /// the first assertion is about the environment being cleared and not about
    /// the key being inert here.
    ///
    /// **R4-3.** The whole body runs under one `env_lock` guard, and the
    /// scratch file it needs is written *before* the guard is taken. The first
    /// version of this test could not hold the guard across `resolve_clean`
    /// (which takes it), so it set `LAMBO_PROMOTION_POLICY=Solo`, dropped the
    /// guard, and did its two resolves and a file write with that value live in
    /// the process environment — where three of this change's own new tests
    /// (`promotion_policy_env_beats_file_and_unknown_value_fails_closed`,
    /// `promotion_policy_empty_env_is_unset_and_leaves_the_file_value`,
    /// `resolve_env_vars_clears_every_override_it_names`) assert on that exact
    /// variable while holding the lock they had every right to trust. A test
    /// that pins hermeticity must not itself be the leak.
    #[tokio::test]
    async fn resolve_clean_ignores_an_ambient_promotion_policy() {
        let (dir, cfg) = scratch();
        // Written before the guard: file I/O under the env lock would hold it
        // across a syscall for no reason, and nothing here needs it.
        let with_policy = dir.join("solo.toml");
        std::fs::write(
            &with_policy,
            format!(
                "promotion_policy = \"Solo\"\n{}",
                std::fs::read_to_string(&cfg).unwrap()
            ),
        )
        .unwrap();

        let env = crate::test_util::env_lock();
        env.set("LAMBO_PROMOTION_POLICY", "Solo");

        assert_eq!(
            resolve_clean_locked(&cfg, &env).config.promotion_policy,
            crate::canon::PromotionPolicy::Swarm,
            "a stray LAMBO_PROMOTION_POLICY in the ambient shell must not reach \
             a resolve that claims to be clean"
        );

        // The same file, with the key set: proof that this path carries a
        // file-set policy through, so the assertion above is about the
        // environment and not about the selector being inert here.
        assert_eq!(
            resolve_clean_locked(&with_policy, &env)
                .config
                .promotion_policy,
            crate::canon::PromotionPolicy::Solo,
            "the file's own selector must still reach the resolved Config"
        );

        drop(env);
    }

    #[tokio::test]
    async fn provision_then_every_subcommand_against_sqlite() {
        let (_dir, cfg) = scratch();
        let session = "t83-sqlite";

        let store = {
            let env = crate::test_util::env_lock();
            for k in ENV_KEYS {
                env.remove(k);
            }
            let file = crate::LamboFile::load_resolved(Some(&cfg)).expect("file");
            assert_eq!(file.store.kind, StoreKind::Sqlite);
            crate::resolve_store_only(Some(&cfg)).expect("store")
        };
        let out = crate::cli::provision::run(store, StoreKind::Sqlite, None, false)
            .await
            .expect("provision");
        assert!(out.contains("sqlite"), "{out}");

        let derived = crate::cli::derive::run(
            resolve_clean(&cfg),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: session.into(),
                agent: "agent-a".into(),
                content: "user schema".into(),
                kind: ConceptKind::Entity,
                parent_of: vec![],
                concept: vec!["auth middleware:entity".into()],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("derive");
        assert!(derived.contains("created"), "{derived}");

        let recorded = crate::cli::record_action::run(
            resolve_clean(&cfg),
            crate::cli::record_action::Args {
                repo_scope: None,
                session: session.into(),
                agent: "agent-a".into(),
                action: "create user".into(),
                produces: vec!["user schema".into()],
                modifies: vec![],
                depends_on: vec!["auth middleware".into()],
                against: Vec::new(),
            },
        )
        .await
        .expect("record-action");
        assert!(recorded.contains("create user"), "{recorded}");

        let ctx = crate::cli::recall::run(
            &resolve_clean(&cfg),
            session,
            "update user schema",
            Some(5),
            None,
            None,
        )
        .await
        .expect("recall");
        assert!(ctx.contains("user schema"), "{ctx}");

        let saints = crate::cli::saints::run(resolve_clean(&cfg).store.as_ref(), session)
            .await
            .expect("saints");
        assert!(saints.contains(session), "{saints}");

        let view = crate::cli::inspect::run(
            resolve_clean(&cfg).store.as_ref(),
            session,
            "user schema",
            2,
        )
        .await
        .expect("inspect");
        assert!(view.contains("user schema"), "{view}");
        // #36 PR 3: the reader explains the focus's canonization outcome
        // under the policy it resolved (this session's `user schema` has
        // survived no sweep and has no dependents).
        assert!(
            view.contains(
                "canonization (Swarm): None -> Candidate refused\n  \
                 - survived 0 GC sweeps, needs at least 3\n"
            ),
            "{view}"
        );
        let solo = crate::cli::inspect::run_with_policy(
            resolve_clean(&cfg).store.as_ref(),
            session,
            "user schema",
            0,
            crate::canon::PromotionPolicy::Solo,
        )
        .await
        .expect("inspect under Solo");
        assert!(
            solo.contains("canonization (Solo): None -> Candidate refused\n"),
            "{solo}"
        );
        assert!(solo.contains("  - solo score "), "{solo}");

        let stats = crate::cli::stats::run(resolve_clean(&cfg).store.as_ref(), session)
            .await
            .expect("stats");
        assert!(stats.contains("nodes="), "{stats}");
        assert!(
            stats.contains("n/a") && stats.contains("writer-only"),
            "{stats}"
        );

        let backends = resolve_clean(&cfg);
        let loaded = load_reader_graph(backends.store.as_ref(), session)
            .await
            .expect("load");
        let node = {
            let g = loaded.graph.read();
            g.concepts()
                .find(|c| c.content == "user schema")
                .map(|c| c.id)
                .expect("user schema concept")
        };
        let reserved = crate::cli::reserve::reserve(
            resolve_clean(&cfg),
            crate::cli::reserve::ReserveArgs {
                session: session.into(),
                agent: "agent-a".into(),
                node: node.0.to_string(),
                ttl_seconds: Some(30),
            },
        )
        .await
        .expect("reserve");
        assert!(reserved.contains("advisory"), "{reserved}");
        // #362: the expiry is stamped by the clock, so its spelling is what
        // is pinned: an offset and a fraction of 0, 3, 6 or 9 digits.
        let expires = reserved
            .split_once("(expires_at ")
            .and_then(|(_, rest)| rest.split_once(' '))
            .map(|(at, _)| at)
            .expect("the summary names the expiry");
        assert!(
            crate::test_util::timestamps::is_offset_spelling(expires),
            "{reserved}"
        );
        assert!(
            reserved.contains("this process exits"),
            "reserve must say the lock ends when the process exits: {reserved}"
        );
        assert!(
            !reserved.contains("lost on restart"),
            "must not blame restart for a lock that is already gone: {reserved}"
        );

        // Reservations are RAM-local (S5) and die with close(), so a second
        // CLI invocation cannot release what the first reserved. The command
        // still has to exist (MCP parity) and must fail closed, not panic.
        let released = crate::cli::reserve::release(
            resolve_clean(&cfg),
            crate::cli::reserve::ReleaseArgs {
                session: session.into(),
                agent: "agent-a".into(),
                node: node.0.to_string(),
            },
        )
        .await;
        assert!(
            released.is_err(),
            "release after a closed reserve must not invent a lock: {released:?}"
        );
    }

    /// #129: `--repo-scope` gives a path Resource its repository key, which
    /// a SQLite store persists across processes; an unscoped write keeps the
    /// legacy key, and an empty scope is a usage error before anything opens.
    #[tokio::test]
    async fn repo_scoped_paths_persist_distinct_keys_in_sqlite() {
        use crate::graph::resource::scoped_resource_key;
        let (_dir, cfg) = scratch();
        let session = "repo-scope-sqlite";
        let store = {
            let env = crate::test_util::env_lock();
            for k in ENV_KEYS {
                env.remove(k);
            }
            crate::resolve_store_only(Some(&cfg)).expect("store")
        };
        crate::cli::provision::run(store, StoreKind::Sqlite, None, false)
            .await
            .expect("provision");
        let derive = |repo_scope: Option<&str>| crate::cli::derive::Args {
            name: None,
            against: Vec::new(),
            repo_scope: repo_scope.map(str::to_string),
            session: session.into(),
            agent: "agent-a".into(),
            content: "README.md".into(),
            kind: ConceptKind::Resource,
            parent_of: vec![],
            concept: vec![],
            depends_on: Vec::new(),
        };
        let err = crate::cli::derive::run(resolve_clean(&cfg), derive(Some("  ")))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("--repo-scope"), "{err}");
        for repo in [Some("repo-a"), None] {
            crate::cli::derive::run(resolve_clean(&cfg), derive(repo))
                .await
                .expect("derive");
        }
        crate::cli::record_action::run(
            resolve_clean(&cfg),
            crate::cli::record_action::Args {
                against: Vec::new(),
                repo_scope: Some("repo-b".into()),
                session: session.into(),
                agent: "agent-a".into(),
                action: "rewrote the readme".into(),
                produces: vec![],
                modifies: vec!["README.md".into()],
                depends_on: vec![],
            },
        )
        .await
        .expect("record-action");
        let snap = resolve_clean(&cfg)
            .store
            .load_session(&SessionId::from(session))
            .await
            .expect("reload");
        let readme: Vec<&str> = snap
            .concepts
            .iter()
            .filter(|c| c.content == "README.md")
            .map(|c| c.canonical_key.as_str())
            .collect();
        let legacy = crate::graph::canonical::canonical_key("README.md", |_| None);
        let mut expected = vec![
            scoped_resource_key("README.md", Some("repo-a")).unwrap(),
            scoped_resource_key("README.md", Some("repo-b")).unwrap(),
            legacy,
        ];
        expected.sort();
        let mut got: Vec<String> = readme.iter().map(|k| (*k).to_string()).collect();
        got.sort();
        assert_eq!(got, expected);
    }

    #[tokio::test]
    async fn h1_sqlite_reopen_checks_models_allows_explicit_rename_and_accepts_legacy() {
        let (_dir, cfg) = scratch();
        let store = resolve_clean(&cfg).store;
        crate::cli::provision::run(store, StoreKind::Sqlite, None, false)
            .await
            .expect("provision");

        let mut first = resolve_clean(&cfg);
        first.embedding.model = Some("fixture-model-v1".into());
        first.embedder_cfg.llama_model = first.embedding.model.clone();
        crate::cli::derive::run(
            first,
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "h1-sqlite-model".into(),
                agent: "operator".into(),
                content: "stored with model v1".into(),
                kind: ConceptKind::Observation,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("initial writer");

        let mut changed = resolve_clean(&cfg);
        changed.embedding.model = Some("fixture-model-renamed".into());
        changed.embedder_cfg.llama_model = changed.embedding.model.clone();
        let err = crate::cli::derive::run(
            changed,
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "h1-sqlite-model".into(),
                agent: "operator".into(),
                content: "must refuse".into(),
                kind: ConceptKind::Observation,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("fixture-model-v1"), "{text}");
        assert!(text.contains("fixture-model-renamed"), "{text}");
        assert!(text.contains("--allow-embedding-mismatch"), "{text}");

        let mut override_backends = resolve_clean(&cfg);
        override_backends.embedding.model = Some("fixture-model-renamed".into());
        override_backends.embedder_cfg.llama_model = override_backends.embedding.model.clone();
        override_backends.allow_embedding_mismatch = true;
        crate::cli::derive::run(
            override_backends,
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "h1-sqlite-model".into(),
                agent: "operator".into(),
                content: "verified model alias".into(),
                kind: ConceptKind::Observation,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("explicit same-kind, same-width rename");

        let after = resolve_clean(&cfg);
        let loaded = load_reader_graph(after.store.as_ref(), "h1-sqlite-model")
            .await
            .unwrap();
        assert_eq!(
            loaded
                .graph
                .read()
                .embedding()
                .and_then(|c| c.model.as_deref()),
            Some("fixture-model-renamed")
        );

        // A pre-contract session is legacy metadata, not a mismatch. Create a
        // durable session row without SetEmbedding, then attach normally.
        let legacy = resolve_clean(&cfg);
        legacy
            .store
            .flush(
                &crate::types::MutationBatch {
                    mutation_epoch: 0,
                    gc_mark: Default::default(),
                    mutations: vec![crate::types::Mutation::SetRootGoal {
                        session_id: SessionId::new("h1-sqlite-legacy"),
                        goal: Some(serde_json::json!("legacy session")),
                    }],
                },
                None,
            )
            .await
            .expect("create legacy session row");
        crate::cli::derive::run(
            resolve_clean(&cfg),
            crate::cli::derive::Args {
                name: None,
                repo_scope: None,
                session: "h1-sqlite-legacy".into(),
                agent: "operator".into(),
                content: "legacy opens".into(),
                kind: ConceptKind::Observation,
                parent_of: vec![],
                concept: vec![],
                depends_on: Vec::new(),
                against: Vec::new(),
            },
        )
        .await
        .expect("unset contract still opens");
    }
}
