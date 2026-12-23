//! `lambo recall` — lease-free reader process (spec §2.2).
//!
//! Loads the session, builds a [`Daemon`] **without spawning** (spawn would run
//! GC = writer), embeds the query only when the store claims `VECTOR_SEARCH`,
//! and prints the T5.3 context block.
//!
//! H3: the public [`run`] stays a thin wrapper over `run_detailed`, the
//! single-execution seam that produces BOTH the operator-visible string and
//! the structured presentation model the HTTP `/api/recall` payload is
//! serialized from. The CLI string and the HTTP `context` are the same
//! execution's output by construction.

use std::sync::Arc;

use parking_lot::Mutex;

use super::caps::{
    check_in_range_cli, check_size_cli, clamp_cfg_default, require_nonempty, CliError,
    MAX_MAX_TOKENS, MAX_TOP_K, MAX_TRAVERSAL_DEPTH,
};
use super::{load_reader_graph, LoadedReader};
use crate::config::Config;
use crate::daemon::{Daemon, RecallPipeline};
use crate::recall::cache::SharedRecallCache;
use crate::recall::candidates;
use crate::recall::detail::{Annotation, AnnotationKind, DetailedHit, DetailedRecall};
use crate::recall::query_cache::{embed_query_cached, QueryEmbeddingCache};
use crate::recall::query_vector::{self, QueryBy};
use crate::resolve::{assert_session_embedding_compatible, ResolvedBackends};
use crate::store::vector_source::VectorCandidates;
use crate::surface::image::{check_submitted_vector_as, sniff_mime, validate, MAX_IMAGE_BYTES};
use crate::types::{
    EmbeddingContract, ProvisionalConfidence, RecallQuery, TopLegs, SUPPLIED_UNIT_NORM_TOLERANCE,
};

use super::derive_image::{read_capped, VectorFile, MAX_VECTOR_FILE_BYTES};
use std::path::{Path, PathBuf};

/// The result of one detailed recall: the full `lambo recall` string plus the
/// H3 presentation model, all from the same execution.
pub(crate) struct CliRecall {
    /// The complete `lambo recall` output — the ⚑ header (if any) above the
    /// rendered context blocks. This is byte-identical to what [`run`]
    /// returns and what `/api/recall` puts in `context`.
    pub(crate) context: String,
    /// The presentation hits, serialized on the wire as `hits`.
    pub(crate) hits: Vec<DetailedHit>,
    /// Response-global annotations in producer order: `vector_degraded`
    /// (query embedding failure, CLI side) first, then the daemon's own
    /// (`traversal` for a dispatched structural query).
    pub(crate) response_annotations: Vec<Annotation>,
    /// #256: the best phase-1 keyword and vector scores, over every
    /// candidate each leg scored.
    pub(crate) top_legs: TopLegs,
    /// #256: their provisional combined value, when it can be computed.
    pub(crate) confidence: Option<ProvisionalConfidence>,
}

impl CliRecall {
    /// The one-line score report `lambo recall` prints to **stderr** (#256):
    /// `recall scores: ` and one JSON object with `top_legs` and, when
    /// present, `confidence`, named as every other surface names them.
    /// Standard output stays the context block alone.
    pub(crate) fn scores_line(&self) -> String {
        format!(
            "recall scores: {}",
            scores_json(self.top_legs, self.confidence.as_ref())
        )
    }

    fn into_output(self) -> RecallOutput {
        RecallOutput {
            scores: self.scores_line(),
            context: self.context,
        }
    }
}

/// `{"top_legs": {...}}` plus `"confidence": {...}` when present: the #256
/// keys as the MCP result, the serve ledger and `/api/recall` carry them.
pub(crate) fn scores_json(
    top_legs: TopLegs,
    confidence: Option<&ProvisionalConfidence>,
) -> serde_json::Value {
    let mut out = serde_json::json!({ "top_legs": top_legs });
    if let (Some(c), Some(map)) = (confidence, out.as_object_mut()) {
        map.insert("confidence".into(), serde_json::json!(c));
    }
    out
}

/// What `lambo recall` prints: the context block for standard output and
/// the score report for standard error.
#[derive(Debug)]
pub struct RecallOutput {
    /// The context block, exactly what [`run`] and [`run_by`] return.
    pub context: String,
    /// The #256 score line: `recall scores: {"top_legs": {"bm25": ...,
    /// "vector_cosine": ...}, "confidence": {"value": ..., "basis": ...,
    /// "provisional": true}}`, `confidence` only when present.
    pub scores: String,
}

/// Recall relevant memory for a query.
pub async fn run(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<String, CliError> {
    Ok(
        run_detailed(backends, session, query, top_k, max_tokens, traversal_depth)
            .await?
            .context,
    )
}

/// What `lambo recall` searches its vector leg by instead of the query
/// text's embedding (#22 PR 6): a local image file or a client vector file.
/// At most one of the two; with either, the text is optional.
#[derive(Debug, Default)]
pub struct RecallBy {
    /// A PNG, JPEG or WebP file for the configured embedder to embed.
    pub image: Option<PathBuf>,
    /// The image's MIME type; default, the type its magic bytes name.
    pub mime: Option<String>,
    /// A `{"values": [...], "contract": {...}}` file, as `lambo
    /// derive-image --vector-json` takes.
    pub query_vector_json: Option<PathBuf>,
}

/// [`run`], recalling by an image or a client vector file (#22 PR 6).
///
/// The store's vector search, and for `--image` the embedder's image
/// modality, are checked first, before any file is read or the store is
/// loaded. The files are read under the same caps as `lambo derive-image`'s
/// (through `take(cap + 1)`, so a pipe or a growing file cannot exceed
/// them), checked by the same `surface` rules, and never echoed. A vector
/// file needs `[embedder] accept_client_vectors = true` and the live
/// contract exactly. Nothing is cached and the vector leg is required: a
/// store without vector search, or an image the embedder cannot embed, is
/// an error rather than a keyword-only answer.
pub async fn run_by(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    by: &RecallBy,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<String, CliError> {
    Ok(run_reported(
        backends,
        session,
        query,
        by,
        top_k,
        max_tokens,
        traversal_depth,
    )
    .await?
    .context)
}

/// [`run_by`] (a text recall when `by` names neither file), returning the
/// score report beside the context block (#256). The binary prints
/// `context` to standard output and `scores` to standard error.
pub async fn run_reported(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    by: &RecallBy,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<RecallOutput, CliError> {
    if by.mime.is_some() && by.image.is_none() {
        return Err(CliError::Usage("--mime goes with --image".into()));
    }
    // What this deployment can do, before any file is read or the store is
    // loaded (review L4): the vector leg is the point of a recall by image
    // or vector, and only an image embedder embeds the image.
    if by.image.is_some() || by.query_vector_json.is_some() {
        require_vector_search(backends)?;
        if by.image.is_some()
            && !backends
                .embedder
                .modalities()
                .contains(crate::embed::Modalities::IMAGE)
        {
            return Err(CliError::Runtime(
                "the configured embedder does not embed images; a recall by image needs one \
                 that does, or --query-vector-json"
                    .into(),
            ));
        }
    }
    let bytes;
    let query_by = match (&by.image, &by.query_vector_json) {
        (None, None) => None,
        (Some(path), None) => {
            bytes = read_capped("--image", path, MAX_IMAGE_BYTES as u64)?;
            let mime = match &by.mime {
                Some(m) => m.clone(),
                None => sniff_mime(&bytes)
                    .ok_or_else(|| {
                        CliError::Usage("--image: the file is not a PNG, JPEG or WebP image".into())
                    })?
                    .as_str()
                    .to_owned(),
            };
            // An explicit --mime that disagrees with the bytes is refused.
            Some(QueryBy::Image(
                validate(&bytes, &mime).map_err(CliError::Usage)?,
            ))
        }
        (None, Some(path)) => {
            let (values, declared) = read_query_vector(backends, path)?;
            Some(QueryBy::Vector { values, declared })
        }
        (Some(_), Some(_)) => {
            return Err(CliError::Usage(
                "pass at most one of --image or --query-vector-json".into(),
            ));
        }
    };
    let detail = run_by_detailed(
        backends,
        session,
        query,
        query_by,
        top_k,
        max_tokens,
        traversal_depth,
    )
    .await?;
    Ok(detail.into_output())
}

fn require_vector_search(backends: &ResolvedBackends) -> Result<(), CliError> {
    if !VectorCandidates::from_store(backends.store.as_ref()).available() {
        return Err(CliError::Runtime(
            "a recall by image or by vector needs a store with vector search \
             (VECTOR_SEARCH), and this store does not search vectors"
                .into(),
        ));
    }
    Ok(())
}

fn read_query_vector(
    backends: &ResolvedBackends,
    path: &Path,
) -> Result<(Vec<f32>, EmbeddingContract), CliError> {
    if !backends.config.accept_client_vectors {
        return Err(CliError::Runtime(
            "this process does not accept client-computed vectors; enable them with \
             [embedder] accept_client_vectors = true (or LAMBO_ACCEPT_CLIENT_VECTORS=true)"
                .into(),
        ));
    }
    let raw = read_capped("--query-vector-json", path, MAX_VECTOR_FILE_BYTES)?;
    let (values, declared) = VectorFile::parse("--query-vector-json", &raw)?;
    check_submitted_vector_as("query_vector", &values, &declared, &backends.embedding)
        .map_err(CliError::Usage)?;
    Ok((values, declared))
}

/// Replay a text recall using the saved query-role vector instead of embedding
/// the original query again. Keep text dispatch, calibration and reporting.
pub async fn run_reported_with_text_vector(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    path: &Path,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<RecallOutput, CliError> {
    let request = RecallRequest::validate(session, query, top_k, max_tokens, traversal_depth)?;
    require_vector_search(backends)?;
    let (vector, _) = read_query_vector(backends, path)?;
    let norm = vector
        .iter()
        .map(|x| f64::from(*x).powi(2))
        .sum::<f64>()
        .sqrt();
    // Adapters may accumulate squared components in f32 before sqrt and
    // division. Allow rounding error to grow with width, while retaining the
    // existing floor for small vectors. Vector files are capped at 4096.
    let tolerance = SUPPLIED_UNIT_NORM_TOLERANCE
        .max((vector.len() as f64 + 4.0) * f64::from(f32::EPSILON) / 2.0);
    if (norm - 1.0).abs() > tolerance {
        return Err(CliError::Usage(
            "--query-vector-as-text requires a near-unit query vector; export one with lambo embed --query".into(),
        ));
    }
    let loaded = load_reader_graph(backends.store.as_ref(), session).await?;
    let input = VectorInput::Text(
        Some(Arc::from(vector)),
        QueryLeg::Embed(backends.embedder.as_ref()),
    );
    Ok(run_on(backends, &loaded, &request, input, None)
        .await?
        .into_output())
}

/// A text recall (`by` is `None`) or a recall by image or vector.
async fn run_by_detailed(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    by: Option<QueryBy<'_>>,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<CliRecall, CliError> {
    Ok(match by {
        None => run_detailed(backends, session, query, top_k, max_tokens, traversal_depth).await?,
        Some(by) => {
            run_detailed_by(
                backends,
                session,
                query,
                by,
                top_k,
                max_tokens,
                traversal_depth,
            )
            .await?
        }
    })
}

/// One recall execution producing the CLI string AND the H3 presentation
/// model. The HTTP endpoint runs the same execution on its session view
/// ([`run_detailed_on`]), so the page's `context` can never drift from
/// `lambo recall` — both project from the same execution's data.
pub(crate) async fn run_detailed(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<CliRecall, CliError> {
    let request = RecallRequest::validate(session, query, top_k, max_tokens, traversal_depth)?;
    let loaded = load_reader_graph(backends.store.as_ref(), session).await?;
    // One recall per process: nothing to reuse, so no query cache.
    run_detailed_on(backends, &loaded, &request, None).await
}

/// [`run_detailed`], searching the vector leg by `by` (#22 PR 6): the text
/// may be blank beside it, and is then no text.
async fn run_detailed_by(
    backends: &ResolvedBackends,
    session: &str,
    query: &str,
    by: QueryBy<'_>,
    top_k: Option<usize>,
    max_tokens: Option<usize>,
    traversal_depth: Option<usize>,
) -> Result<CliRecall, CliError> {
    let request =
        RecallRequest::validate_as(session, query, true, top_k, max_tokens, traversal_depth)?;
    let loaded = load_reader_graph(backends.store.as_ref(), session).await?;
    run_on(backends, &loaded, &request, VectorInput::ByVector(by), None).await
}

/// A recall's arguments, validated and with the defaults applied: every
/// usage refusal happens here, before any store call.
pub(crate) struct RecallRequest {
    query: String,
    top_k: usize,
    max_tokens: usize,
    traversal_depth: usize,
}

impl RecallRequest {
    /// Validate a recall exactly as `lambo recall` does.
    pub(crate) fn validate(
        session: &str,
        query: &str,
        top_k: Option<usize>,
        max_tokens: Option<usize>,
        traversal_depth: Option<usize>,
    ) -> Result<Self, CliError> {
        Self::validate_as(session, query, false, top_k, max_tokens, traversal_depth)
    }

    /// [`Self::validate`], where `by_vector` says the recall searches by an
    /// image or a client vector (#22 PR 6): beside one the text is
    /// optional, and blank text is no text.
    fn validate_as(
        session: &str,
        query: &str,
        by_vector: bool,
        top_k: Option<usize>,
        max_tokens: Option<usize>,
        traversal_depth: Option<usize>,
    ) -> Result<Self, CliError> {
        require_nonempty("session", session)?;
        check_size_cli("session", session)?;
        let query = if by_vector && crate::surface::validate::is_blank(query) {
            ""
        } else {
            require_nonempty("query", query)?;
            query
        };
        check_size_cli("query", query)?;

        let cfg = Config::default();
        let top_k = match top_k {
            Some(v) => v,
            None => clamp_cfg_default("default_top_k", cfg.default_top_k, 1, MAX_TOP_K),
        };
        let max_tokens = match max_tokens {
            Some(v) => v,
            None => clamp_cfg_default(
                "default_max_tokens",
                cfg.default_max_tokens,
                1,
                MAX_MAX_TOKENS,
            ),
        };
        let traversal_depth = match traversal_depth {
            Some(v) => v,
            None => clamp_cfg_default(
                "default_traversal_depth",
                cfg.default_traversal_depth,
                0,
                MAX_TRAVERSAL_DEPTH,
            ),
        };
        check_in_range_cli("top-k", top_k, 1, MAX_TOP_K)?;
        check_in_range_cli("traversal-depth", traversal_depth, 0, MAX_TRAVERSAL_DEPTH)?;
        check_in_range_cli("max-tokens", max_tokens, 1, MAX_MAX_TOKENS)?;
        Ok(Self {
            query: query.to_string(),
            top_k,
            max_tokens,
            traversal_depth,
        })
    }
}

/// [`run_detailed`] on an already loaded session: the same pipeline minus
/// the load, so the CLI and the portal's per-session view (#4) run one
/// recall implementation.
///
/// Fail-closed on the embedding contract of THIS load: a session whose
/// stored contract disagrees with the live embedder is refused here with the
/// same message `load_reader_graph_with_contract` gives, whoever loaded it.
///
/// `queries` is the session's query-embedding cache (#14) when the caller
/// keeps one (the portal, one per session); `None` embeds directly.
pub(crate) async fn run_detailed_on(
    backends: &ResolvedBackends,
    loaded: &LoadedReader,
    request: &RecallRequest,
    queries: Option<&Mutex<QueryEmbeddingCache>>,
) -> Result<CliRecall, CliError> {
    let leg = QueryLeg::Embed(backends.embedder.as_ref());
    run_detailed_on_leg(backends, loaded, request, queries, leg).await
}

/// How a text recall's vector leg gets its query vector (#247).
pub(crate) enum QueryLeg<'a> {
    /// Embed the query with this adapter: `ResolvedBackends::embedder`, or
    /// the portal's handle on it that loads the model on first use. It must
    /// embed in the space of `ResolvedBackends::embedding`.
    Embed(&'a dyn crate::embed::Embedder),
    /// The vector leg is off by configuration: nothing is embedded, and when
    /// the store could have searched by vector, the recall carries this line
    /// as its `vector_degraded` annotation. The keyword and recent legs run
    /// as they do after a failed embed.
    Off(&'a str),
}

/// [`run_detailed_on`], with the caller choosing how the query is embedded
/// ([`QueryLeg`]): the portal's lazily loaded embedder, or none at all
/// (#247). Everything else is the same pipeline.
pub(crate) async fn run_detailed_on_leg(
    backends: &ResolvedBackends,
    loaded: &LoadedReader,
    request: &RecallRequest,
    queries: Option<&Mutex<QueryEmbeddingCache>>,
    leg: QueryLeg<'_>,
) -> Result<CliRecall, CliError> {
    run_on(
        backends,
        loaded,
        request,
        VectorInput::Text(None, leg),
        queries,
    )
    .await
}

enum VectorInput<'a> {
    /// Text recall. An exported vector can replace just the embed step;
    /// otherwise the [`QueryLeg`] says how the query is embedded.
    Text(Option<Arc<[f32]>>, QueryLeg<'a>),
    /// An image or client vector is the search input rather than the text.
    ByVector(QueryBy<'a>),
}

/// [`run_detailed_on`], with either text recall or vector search.
/// Only a text recall that needs embedding consults the query cache.
async fn run_on(
    backends: &ResolvedBackends,
    loaded: &LoadedReader,
    request: &RecallRequest,
    input: VectorInput<'_>,
    queries: Option<&Mutex<QueryEmbeddingCache>>,
) -> Result<CliRecall, CliError> {
    // Scoped so the read guard never reaches an await.
    let compatible = {
        let graph = loaded.graph.read();
        assert_session_embedding_compatible(graph.embedding(), &backends.embedding)
    };
    compatible.map_err(|e| CliError::Runtime(e.to_string()))?;

    let cfg = reader_config(backends).await;
    let query = request.query.as_str();
    // Do NOT spawn: spawn would run GC, which is a writer. Config::default()
    // for knobs — same as `lambo serve` today (T82-12 is not T8.3's to fix).
    let daemon = Daemon::from_config(loaded.graph.clone(), &cfg).with_index(loaded.index.clone());

    // H3: the embed-failure line is a typed, response-global annotation
    // (`vector_degraded`) captured at its producer — never text-parsed later.
    let mut extra_annotations: Vec<Annotation> = Vec::new();
    // The same embed step `Memory::recall_detailed` uses (#27). The source is
    // the store: this is a reader, and the graph-backed source (#8) is chosen
    // only by a session holder (`VectorCandidates::for_holder`), whose graph is
    // the freshest copy. Over the same flushed state the two rank the same,
    // but the store read below is a later transaction than the snapshot load
    // above: if a writer (`lambo serve`) flushes in between, the store's
    // vector hits can include concepts this snapshot lacks, and assembly skips
    // them. Ranking against the snapshot's own graph instead would keep the
    // vector leg consistent with assembly and drop the second vector parse
    // (an open follow-up from #8).
    let vectors = VectorCandidates::from_store(backends.store.as_ref());
    let cache = SharedRecallCache::<RecallPipeline>::new();
    let rq = RecallQuery {
        query: query.to_string(),
        top_k: request.top_k,
        max_tokens: request.max_tokens,
        traversal_depth: request.traversal_depth,
    };
    let mut detail = match input {
        VectorInput::Text(saved, leg) => {
            let embedded = match (saved, leg, queries) {
                (Some(vector), _, _) => Ok(Some(vector)),
                // #247: no vector leg to skip on a store without vector
                // search, so nothing to say there either.
                (None, QueryLeg::Off(line), _) if vectors.available() => Err(line.to_string()),
                (None, QueryLeg::Off(_), _) => Ok(None),
                (None, QueryLeg::Embed(embedder), Some(cache)) => {
                    embed_query_cached(cache, vectors, embedder, &backends.embedding, query).await
                }
                (None, QueryLeg::Embed(embedder), None) => {
                    candidates::embed_query(vectors, embedder, query)
                        .await
                        .map(|vector| vector.map(Arc::from))
                }
            };
            let embedding: Option<Arc<[f32]>> = match embedded {
                Ok(vector) => vector,
                Err(text) => {
                    extra_annotations.push(Annotation::new(AnnotationKind::VectorDegraded, text));
                    None
                }
            };
            daemon
                .recall_with(
                    &loaded.session,
                    rq,
                    vectors,
                    embedding
                        .as_deref()
                        .map(|vector| (vector, &backends.embedding)),
                    cfg.recall_weights,
                    &cache,
                )
                .await
        }
        // #22 PR 6: the vector leg is the point, so no vector search, or a
        // failed vector read, is an error, not a degradation; and nothing
        // is cached (this process's cache is discarded anyway).
        VectorInput::ByVector(by) => {
            let vector =
                query_vector::resolve(by, backends.embedder.as_ref(), &backends.embedding).await?;
            daemon
                .recall_by_vector_with(
                    &loaded.session,
                    rq,
                    vectors,
                    (&vector, &backends.embedding),
                    cfg.recall_weights,
                    &cache,
                )
                .await
                .map_err(crate::types::LamboError::Store)?
        }
    };
    // Response-global annotations preserve producer order: the CLI-side
    // `vector_degraded` (embedded before recall) precedes the daemon's
    // (`traversal`, produced during recall).
    extra_annotations.append(&mut detail.response_annotations);
    detail.response_annotations = extra_annotations;

    let context = render_cli_text(&detail);
    Ok(CliRecall {
        context,
        hits: detail.detailed,
        response_annotations: detail.response_annotations,
        top_legs: detail.top_legs,
        confidence: detail.confidence,
    })
}

/// Render the operator-visible `lambo recall` string from a detailed recall —
/// the single renderer the CLI and the HTTP payload share. The context blocks
/// are the included hits' own rendered blocks (the pipeline's exact block
/// format, see [`crate::recall::format::render_detailed_block`]); the header
/// carries every warning whose owning block is outside the token budget,
/// preserving producer order: `vector_degraded` first, then each hit's
/// annotations in rank order, then the remaining response-global annotations
/// (`traversal`), then any pipeline `warnings` no annotation already carries
/// (E2E-5 — a warnings-only producer must never render empty output). A
/// warning line whose block IS in the context is not duplicated in the
/// header, and a warning text that a typed annotation already rendered is
/// not duplicated either.
///
/// The parity this enforces is the H3 losslessness property: every annotation
/// and warning text appears in the output exactly once — inside its included
/// block, or as a header line when the block was excluded.
pub(crate) fn render_cli_text(detail: &DetailedRecall) -> String {
    // #130: when the first hit was truncated, the pipeline's context is
    // exactly that one block (content head, `…`, the kept rest of the block,
    // then the marker naming its id) and nothing follows it. It cannot be
    // re-rendered from the hit alone, since the cut depends on the budget
    // and the estimator. `truncated_hit` reads the single source of truth,
    // `DetailedRecall::truncation`, never the per-hit wire flag.
    let truncated = detail.truncated_hit();
    let mut blocks: Vec<String> = Vec::new();
    if truncated.is_some() {
        blocks.push(detail.context.clone());
    } else {
        for h in &detail.detailed {
            if h.included_in_context {
                blocks.push(crate::recall::format::render_detailed_block(h));
            }
        }
    }
    let block_context = blocks.join("\n\n");

    let mut header = String::new();
    let mut push_header = |w: &str| {
        if w.contains('⚑') {
            header.push_str(w);
        } else {
            header.push('⚑');
            header.push(' ');
            header.push_str(w);
        }
        header.push('\n');
    };
    for a in &detail.response_annotations {
        if a.kind == AnnotationKind::VectorDegraded {
            push_header(&a.text);
        }
    }
    for (i, h) in detail.detailed.iter().enumerate() {
        if h.included_in_context {
            continue;
        }
        // A truncated first block that kept its warning lines already shows
        // every annotation once; one that dropped them (label-only or
        // content-only) sends them all to the header. Decided by the cut's
        // form, never by searching the text, so a warning whose words also
        // occur in the content head is still printed.
        if i == 0 && truncated.is_some_and(|(_, form)| form.keeps_warnings()) {
            continue;
        }
        for a in &h.annotations {
            push_header(&a.text);
        }
    }
    for a in &detail.response_annotations {
        if a.kind != AnnotationKind::VectorDegraded {
            push_header(&a.text);
        }
    }
    // E2E-5: pipeline warnings that no annotation already rendered. Every
    // warning a hit carries is also a typed annotation (assemble attaches
    // both), so the annotation-rendered set is the exact skip set — a plain
    // warning such as the warn_only refusal paths or the missing-index note
    // is neither, and would otherwise vanish from CLI and HTTP output.
    let annotated: std::collections::HashSet<&str> = detail
        .response_annotations
        .iter()
        .map(|a| a.text.as_str())
        .chain(
            detail
                .detailed
                .iter()
                .flat_map(|h| h.annotations.iter().map(|a| a.text.as_str())),
        )
        .collect();
    for w in &detail.warnings {
        if !annotated.contains(w.as_str()) {
            push_header(w);
        }
    }

    if header.is_empty() {
        block_context
    } else if block_context.is_empty() {
        header
    } else {
        format!("{header}{block_context}")
    }
}

/// The one-shot reader's daemon config: the defaults, plus the resolved
/// settings that shape recall itself, so `lambo recall` and `serve-web` rank
/// like a session does. #87: `[embedder] calibration`; #173: `[fusion]`;
/// #198: `[embedder] suspected_supersession_line`;
/// #181: `[selection]`, with the merge threshold its cosine signal uses:
/// the one a writer attach of this store runs with, the labelled-pairs
/// derivation the store caches first
/// ([`crate::embed::canary::reader_merge_threshold`]). Looked up only when
/// `similar_signals` lets the cosine signal fire; nothing else in a reader
/// reads it.
pub(crate) async fn reader_config(backends: &ResolvedBackends) -> Config {
    let resolved = &backends.config;
    let selection = resolved.recall_selection;
    let semantic_match_threshold = if selection.skip_redundant && selection.similar_signals {
        crate::embed::canary::reader_merge_threshold(
            backends.store.as_ref(),
            &backends.embedding,
            &backends.canary_options(),
            resolved,
        )
        .await
    } else {
        resolved.semantic_match_threshold
    };
    Config {
        calibration: resolved.calibration,
        suspected_supersession_line: resolved.suspected_supersession_line,
        recall_fusion: resolved.recall_fusion,
        recall_selection: selection,
        semantic_match_threshold,
        ..Config::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #198 H3 losslessness: a shown `possibly_superseded` line is printed
    /// exactly once, in its block or, when the block is cut, in the header;
    /// the structured field alone prints nothing.
    #[test]
    fn a_possibly_superseded_line_renders_once() {
        use crate::recall::detail::{Annotation, AnnotationKind, DetailedHit};
        use crate::types::{ConceptType, NodeId, RecallHit};
        let hit = RecallHit {
            repo_scope: None,
            node_id: NodeId(uuid::Uuid::from_u64_pair(2, 1)),
            content: "the embedder listens on port 8080".into(),
            concept_type: Some(ConceptType::Logic),
            score: 0.5,
            is_canonical: false,
            blast_radius: None,
        };
        let by = NodeId(uuid::Uuid::from_u64_pair(2, 2));
        let line = crate::recall::format::possibly_superseded_warning(
            by,
            "the embedder listens on port 8081",
        );
        for included in [true, false] {
            let mut d = DetailedHit::new(&hit, None);
            d.possibly_superseded_by = Some(by);
            d.included_in_context = included;
            d.annotations.push(Annotation::new(
                AnnotationKind::PossiblySuperseded,
                line.clone(),
            ));
            let mut detail = DetailedRecall::warn_only(line.clone());
            detail.hits = vec![hit.clone()];
            detail.detailed = vec![d];
            let text = render_cli_text(&detail);
            assert_eq!(text.matches(&line).count(), 1, "{included}: {text}");
        }
        // Field only: no line anywhere.
        let mut d = DetailedHit::new(&hit, None);
        d.possibly_superseded_by = Some(by);
        d.included_in_context = true;
        let mut detail = DetailedRecall::warn_only(String::new());
        detail.warnings.clear();
        detail.hits = vec![hit.clone()];
        detail.detailed = vec![d];
        assert!(!render_cli_text(&detail).contains("Possibly superseded"));
    }

    /// E2E-5: a warnings-only detailed result (the daemon's early refusal
    /// paths — limit validation, session mismatch — and the missing-index
    /// note) carries its message in `warnings` with empty `detailed` and no
    /// annotations. It must render non-empty, or the warning would silently
    /// vanish from both the CLI string and the HTTP `context`.
    #[test]
    fn a_warnings_only_detailed_result_renders_non_empty() {
        let warning = "recall: top-k validation failed; refusing to search";
        let detail = DetailedRecall::warn_only(warning.to_string());
        let text = render_cli_text(&detail);
        assert!(!text.is_empty(), "a warnings-only result must render");
        assert!(
            text.contains(warning),
            "the warning text must survive: {text:?}"
        );
        assert!(
            text.starts_with('⚑'),
            "a bare warning is ⚑-prefixed: {text:?}"
        );
    }

    /// E2E-5: a warning whose text an annotation already rendered must not be
    /// duplicated into the header (the H3 losslessness property). The
    /// embed-failure path and every per-hit warning are annotated; the
    /// warnings list carries the same text, and the skip set is the exact
    /// annotation-rendered set.
    #[test]
    fn a_warning_covered_by_an_annotation_is_not_duplicated() {
        let warning = "recall: query embedding failed (boom); vector leg skipped";
        let mut detail = DetailedRecall::warn_only(warning.to_string());
        detail
            .response_annotations
            .push(Annotation::new(AnnotationKind::VectorDegraded, warning));
        let text = render_cli_text(&detail);
        assert_eq!(
            text.matches(warning).count(),
            1,
            "annotated warning renders exactly once: {text:?}"
        );
    }

    /// E2E-5: a warning with no annotation renders even beside an included
    /// block — the header is additive, never swallowed by the context.
    #[test]
    fn an_unannotated_warning_renders_beside_context_blocks() {
        let mut detail = DetailedRecall::warn_only(
            "recall: no inverted index installed (Daemon::with_index) - keyword leg unavailable"
                .to_string(),
        );
        detail.warnings.push("recall: second note".to_string());
        let text = render_cli_text(&detail);
        assert_eq!(
            text.lines().count(),
            2,
            "one header line per warning: {text:?}"
        );
        assert!(text.contains("recall: second note"), "{text:?}");
    }

    /// A detailed recall whose only hit is a Canonical concept with
    /// `content` and the given annotation lines, cut to `budget` the way
    /// the pipeline cuts it.
    fn truncated_detail(
        content: String,
        lines: &[(AnnotationKind, String)],
        budget: usize,
    ) -> DetailedRecall {
        use crate::recall::format;
        use crate::types::{ConceptType, NodeId, RecallHit};

        let hit = RecallHit {
            repo_scope: None,
            node_id: NodeId(uuid::Uuid::from_u64_pair(2, 7)),
            content,
            concept_type: Some(ConceptType::Logic),
            score: 0.5,
            is_canonical: true,
            blast_radius: Some(3),
        };
        let mut d = crate::recall::detail::DetailedHit::new(
            &hit,
            Some(crate::types::CanonizationStatus::Canonical),
        );
        let texts: Vec<String> = lines.iter().map(|(_, t)| t.clone()).collect();
        for (kind, text) in lines {
            d.annotations.push(Annotation::new(*kind, text.clone()));
        }
        let fitted = format::fit_blocks(
            &[format::ContextBlock::for_hit(&hit, &texts)],
            budget,
            format::default_token_count,
        );
        let mut detailed = vec![d];
        let truncation = DetailedRecall::mark_context(&mut detailed, &fitted);
        assert!(truncation.is_some(), "the fixture must truncate");
        DetailedRecall {
            concept_count: None,
            anchor: None,
            hits: vec![hit],
            context: fitted.context,
            truncation,
            warnings: texts,
            legs: Default::default(),
            cold_start: false,
            top_legs: Default::default(),
            confidence: None,
            detailed,
            response_annotations: Vec::new(),
        }
    }

    /// #130: a truncated first block that kept its warning lines reaches the
    /// CLI and HTTP string as the pipeline's context, unchanged, and its
    /// warning is printed once, inside the block, not in the header.
    #[test]
    fn a_truncated_first_block_renders_as_the_pipeline_context() {
        let warning = crate::recall::format::blast_radius_warning(3);
        let detail = truncated_detail(
            "x".repeat(4_000),
            &[(AnnotationKind::LoadBearing, warning.clone())],
            500,
        );
        assert_eq!(
            detail.truncation,
            Some(crate::recall::format::Truncation::WithWarnings)
        );
        let text = render_cli_text(&detail);
        assert_eq!(
            text, detail.context,
            "no header: the warning is in the block"
        );
        assert_eq!(text.matches(warning.as_str()).count(), 1, "{text:?}");
        assert!(text.contains("[Logic, canonical]"), "{text:?}");
    }

    /// #130 and review L10: when the cut dropped the warning lines, every
    /// annotation goes to the header, even one whose text also occurs in the
    /// content head (the skip is decided by the cut's form, not by
    /// searching the text).
    #[test]
    fn a_truncated_block_without_its_warnings_prints_them_in_the_header() {
        let warning = crate::recall::format::blast_radius_warning(3);
        let long = format!("Reserved by {}", "agent-".repeat(400));
        let detail = truncated_detail(
            format!("{warning} {}", "x".repeat(4_000)),
            &[
                (AnnotationKind::LoadBearing, warning.clone()),
                (AnnotationKind::Reservation, long.clone()),
            ],
            200,
        );
        assert_eq!(
            detail.truncation,
            Some(crate::recall::format::Truncation::LabelOnly)
        );
        assert!(
            detail.context.starts_with(&warning),
            "the warning text is inside the content head"
        );
        let text = render_cli_text(&detail);
        assert!(text.starts_with(&warning), "header first: {text:?}");
        assert!(text.contains(&long), "{text:?}");
        assert!(text.ends_with(&detail.context), "{text:?}");
        assert_eq!(text.matches(long.as_str()).count(), 1);
    }
}

/// #22 PR 6: `lambo recall --image | --query-vector-json`'s refusals, on
/// the memory store. The end-to-end ranking runs on SQLite
/// (`store::sqlite::tests::image_e2e`), whose checked read really ranks.
#[cfg(all(test, feature = "store-memory", feature = "embed-fixture"))]
mod by_tests {
    use std::sync::Arc;

    use super::*;
    use crate::embed::{png_with_label, EmbedderConfig, EmbedderKind, FixtureEmbedder};
    use crate::store::{GraphStore, MemoryStore, StoreConfig, StoreKind};
    use crate::test_util::{ScratchDir, VectorSearchable};
    use crate::types::EmbeddingContract;

    const SECRET_MODEL: &str = "client-declared-model-label";

    /// The fixture's text, with the trait's default (text-only) modalities.
    struct TextOnly(FixtureEmbedder);

    #[async_trait::async_trait]
    impl crate::embed::Embedder for TextOnly {
        fn dimensions(&self) -> usize {
            self.0.dimensions()
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            crate::embed::Embedder::embed(&self.0, text).await
        }
    }

    fn backends(store: Box<dyn GraphStore>, accept_client_vectors: bool) -> ResolvedBackends {
        ResolvedBackends {
            store,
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
                accept_client_vectors,
                ..Default::default()
            },
            embedding: EmbeddingContract {
                kind: "fixture".into(),
                model: None,
                dim: 1024,
            },
            allow_embedding_mismatch: false,
            config: crate::Config {
                accept_client_vectors,
                ..crate::Config::default()
            },
        }
    }

    fn searchable(accept: bool) -> ResolvedBackends {
        backends(
            Box::new(VectorSearchable(Arc::new(MemoryStore::new()))),
            accept,
        )
    }

    fn write(dir: &ScratchDir, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    async fn refused(b: &ResolvedBackends, query: &str, by: RecallBy) -> CliError {
        run_by(b, "cli-recall-by", query, &by, Some(5), None, None)
            .await
            .expect_err("refused")
    }

    fn vector_file(dir: &ScratchDir, name: &str, contract: serde_json::Value) -> PathBuf {
        let v = FixtureEmbedder::new().embed_sync("red silk saree");
        let body = serde_json::json!({"values": v, "contract": contract});
        write(dir, name, body.to_string().as_bytes())
    }

    #[tokio::test]
    async fn the_flags_files_and_opt_in_are_checked_before_any_recall() {
        let dir = ScratchDir::new("lambo-cli-recall-by");
        let png = write(&dir, "q.png", &png_with_label("red silk saree"));
        let big = write(&dir, "big.png", &vec![0u8; MAX_IMAGE_BYTES + 1]);
        let text = write(&dir, "q.txt", b"SECRET-FILE-TEXT, not an image");
        let good = vector_file(
            &dir,
            "v.json",
            serde_json::json!({"kind": "fixture", "dim": 1024}),
        );
        let other = vector_file(
            &dir,
            "other.json",
            serde_json::json!({"kind": "fixture", "model": SECRET_MODEL, "dim": 1024}),
        );
        let b = searchable(true);

        let usage = |e: CliError| match e {
            CliError::Usage(m) => m,
            other => panic!("usage error: {other:?}"),
        };
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    image: Some(png.clone()),
                    query_vector_json: Some(good.clone()),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(
            m.contains("at most one of --image or --query-vector-json"),
            "{m}"
        );
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    mime: Some("image/png".into()),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(m.contains("--mime goes with --image"), "{m}");
        // Neither file: the text is required, as for plain `lambo recall`.
        let m = usage(refused(&b, "  ", RecallBy::default()).await);
        assert!(m.contains("query"), "{m}");
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    image: Some(big),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(m.contains("over the 2097152-byte limit"), "{m}");
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    image: Some(text),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(m.contains("not a PNG, JPEG or WebP"), "{m}");
        assert!(!m.contains("SECRET-FILE-TEXT"), "{m}");
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    image: Some(png),
                    mime: Some("image/jpeg".into()),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(
            m.contains("declared image/jpeg but the bytes are image/png"),
            "{m}"
        );
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    query_vector_json: Some(other),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(m.starts_with("query_vector.contract"), "{m}");
        assert!(m.contains("(model differs)"), "{m}");
        assert!(!m.contains(SECRET_MODEL), "{m}");
        let malformed = write(&dir, "bad.json", b"{\"values\": [\"SECRET-VALUE\"]}");
        let m = usage(
            refused(
                &b,
                "",
                RecallBy {
                    query_vector_json: Some(malformed),
                    ..Default::default()
                },
            )
            .await,
        );
        assert!(m.contains("line 1"), "{m}");
        assert!(!m.contains("SECRET-VALUE"), "{m}");

        // Client vectors off: refused naming the key.
        let off = searchable(false);
        let e = refused(
            &off,
            "",
            RecallBy {
                query_vector_json: Some(good.clone()),
                ..Default::default()
            },
        )
        .await;
        let CliError::Runtime(m) = e else {
            panic!("runtime error: {e:?}")
        };
        assert!(m.contains("[embedder] accept_client_vectors = true"), "{m}");

        // L4: the deployment is checked before any file is read: a path
        // that does not exist is never opened when the store cannot search
        // vectors, or (for --image) the embedder cannot embed images.
        let missing = dir.join("never-read.png");
        let plain = backends(Box::new(MemoryStore::new()), true);
        for by in [
            RecallBy {
                image: Some(missing.clone()),
                ..Default::default()
            },
            RecallBy {
                query_vector_json: Some(missing.clone()),
                ..Default::default()
            },
        ] {
            let e = refused(&plain, "", by).await;
            let CliError::Runtime(m) = e else {
                panic!("runtime error: {e:?}")
            };
            assert!(m.contains("VECTOR_SEARCH"), "{m}");
        }
        let mut text_only = searchable(true);
        text_only.embedder = Box::new(TextOnly(FixtureEmbedder::new()));
        let e = refused(
            &text_only,
            "",
            RecallBy {
                image: Some(missing),
                ..Default::default()
            },
        )
        .await;
        let CliError::Runtime(m) = e else {
            panic!("runtime error: {e:?}")
        };
        assert!(m.contains("does not embed images"), "{m}");

        // A store without vector search: refused naming the capability.
        let e = refused(
            &plain,
            "",
            RecallBy {
                query_vector_json: Some(good),
                ..Default::default()
            },
        )
        .await;
        let CliError::Runtime(m) = e else {
            panic!("runtime error: {e:?}")
        };
        assert!(m.contains("VECTOR_SEARCH"), "{m}");
    }

    /// #173, #87, #198, #181: `[fusion]`, `[embedder] calibration`,
    /// `[embedder] suspected_supersession_line` and `[selection]` reach the
    /// one-shot reader (`lambo recall`, `serve-web`), not only a session.
    /// With `similar_signals` the cosine
    /// signal uses the contract's calibrated merge threshold unless
    /// `calibrated_merge_threshold = false`, else the configured one (no
    /// labelled pairs here); without it the threshold is not looked up.
    #[tokio::test]
    async fn the_reader_config_carries_fusion_selection_and_the_threshold() {
        use crate::recall::fusion::{FusionKind, RecallFusion};
        use crate::recall::redundancy::RecallSelection;
        let mut b = backends(Box::new(MemoryStore::new()), false);
        b.config.recall_fusion = RecallFusion {
            kind: FusionKind::Rrf,
            k: 7.0,
            ..RecallFusion::default()
        };
        b.config.semantic_match_threshold = 0.8;
        b.config.recall_selection = RecallSelection {
            skip_redundant: true,
            similar_signals: true,
        };
        b.config.suspected_supersession_line = crate::recall::suspected::SuspectedLine::Off;
        let cfg = reader_config(&b).await;
        assert_eq!(cfg.recall_fusion, b.config.recall_fusion);
        assert_eq!(cfg.calibration, b.config.calibration);
        assert_eq!(
            cfg.suspected_supersession_line,
            crate::recall::suspected::SuspectedLine::Off
        );
        assert_eq!(cfg.recall_selection, b.config.recall_selection);
        assert_eq!(
            cfg.semantic_match_threshold, 0.8,
            "no row: the configured one"
        );

        let row = &crate::embed::calibration::BUILTIN[0];
        b.embedding = EmbeddingContract {
            kind: row.kind.into(),
            model: Some(row.model.into()),
            dim: row.dim,
        };
        assert_eq!(
            reader_config(&b).await.semantic_match_threshold,
            row.merge_threshold
        );
        b.config.calibrated_merge_threshold = false;
        assert_eq!(reader_config(&b).await.semantic_match_threshold, 0.8);
        b.config.calibrated_merge_threshold = true;
        b.config.recall_selection.similar_signals = false;
        assert_eq!(
            reader_config(&b).await.semantic_match_threshold,
            0.8,
            "identical content only: the cosine signal never fires"
        );
    }

    /// #181: the merge threshold of `[selection]`'s cosine signal is the
    /// same for a serve's session (the writer attach `lambo_recall` runs
    /// in), `lambo recall` / `serve-web` and `lambo session verify`: with
    /// labelled pairs, the derivation the store's fingerprint caches for
    /// that file; without them, the configured one.
    #[cfg(feature = "store-sqlite")]
    #[tokio::test]
    async fn a_serve_the_cli_and_verify_use_one_merge_threshold() {
        use crate::embed::canary::{
            self, CanaryMode, CanaryOptions, DerivedThreshold, Fingerprint,
        };
        use sha2::{Digest, Sha256};
        const DERIVED: f64 = 0.9734;
        let dir = ScratchDir::new("lambo-181-threshold");
        let db = dir.join("lambo.db");
        let pairs: Vec<serde_json::Value> = (0..120)
            .map(|i| serde_json::json!({"a": format!("pair {i} a"), "b": format!("pair {i} b")}))
            .collect();
        let pairs_bytes = serde_json::to_vec(&pairs).unwrap();
        let pairs_path = write(&dir, "pairs.json", &pairs_bytes);
        let config_file = |pairs: bool| {
            let related = if pairs {
                format!("related_pairs = {:?}\n", pairs_path.display().to_string())
            } else {
                String::new()
            };
            let text = format!(
                "[store]\nkind = \"sqlite\"\npath = {:?}\n[embedder]\nkind = \"fixture\"\n\
                 dim = 1024\ncanary = \"warn\"\n{related}[selection]\nskip_redundant = true\n\
                 similar_signals = true\n",
                db.display().to_string()
            );
            write(&dir, &format!("lambo-{pairs}.toml"), text.as_bytes())
        };
        let (with_pairs, without_pairs) = (config_file(true), config_file(false));

        // A store whose fingerprint caches a usable derivation of the file,
        // as a writer attach that embedded the pairs leaves it.
        let resolve = |file: &std::path::Path| {
            crate::test_util::with_clean_env(|| {
                crate::resolve::resolve_from_config_path(Some(file)).unwrap()
            })
        };
        let seed = resolve(&with_pairs);
        seed.store.init_schema().await.unwrap();
        let plain = CanaryOptions {
            mode: CanaryMode::Warn,
            related_pairs: None,
        };
        canary::check(
            seed.store.as_ref(),
            seed.embedder.as_ref(),
            &seed.embedding,
            &plain,
            0.85,
        )
        .await
        .unwrap();
        let key = canary::fingerprint_key(&seed.embedding);
        let raw = seed.store.read_store_meta(&key).await.unwrap().unwrap();
        let mut fp: Fingerprint = serde_json::from_str(&raw).unwrap();
        fp.random_pair.p99 = 0.5;
        fp.merge_threshold = Some(DerivedThreshold {
            value: DERIVED,
            pairs: 120,
            source_sha256: Sha256::digest(&pairs_bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        });
        seed.store
            .write_store_meta(&key, &serde_json::to_string(&fp).unwrap())
            .await
            .unwrap();
        drop(seed);

        for (file, expected, session) in [
            (&with_pairs, DERIVED, "t181-pairs"),
            (&without_pairs, 0.85, "t181-plain"),
        ] {
            let resolved = resolve(file);
            let config = resolved.config.clone();
            let mem = crate::Memory::builder()
                .session(session)
                .agent("agent-a")
                .backends(resolved)
                .config(config)
                .build()
                .await
                .unwrap();
            let serve = mem.config().semantic_match_threshold;
            mem.close().await.unwrap();
            let cli = reader_config(&resolve(file)).await.semantic_match_threshold;
            // Verify reads a completed standalone copy, as an operator makes.
            let backup = dir.join(format!("{session}-backup.db"));
            let raw = sqlx::SqlitePool::connect(&format!("sqlite://{}", db.display()))
                .await
                .unwrap();
            sqlx::query("VACUUM INTO ?")
                .bind(backup.to_str().unwrap())
                .execute(&raw)
                .await
                .unwrap();
            raw.close().await;
            let io = crate::test_util::with_clean_env(|| {
                crate::resolve::resolve_verify_io(file, Some(&backup), None, &backup).unwrap()
            });
            let verify = crate::cli::session::verify_merge_threshold(&io).await;
            assert_eq!(
                (serve, cli, verify),
                (expected, expected, expected),
                "{file:?}"
            );
        }
    }
}
