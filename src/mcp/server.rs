//! The MCP tools of `lambo serve`, including `lambo_stale` (#208) and
//! `lambo_derive_image` (#22) where the deployment can serve it.
//!
//! # `lambo_derive_image` is listed only where it can work (#22 design 6.1)
//!
//! The router keeps the tool only when the session's embedder embeds images
//! or the operator accepts client vectors (`image_tool_listed`). Both are
//! process facts: the embedder is resolved once per process and
//! `accept_client_vectors` is process config, so every session one serve
//! holds lists the same tools, and nothing about a session or a caller
//! changes the list. A text-only deployment (BGE-M3, candle, Gemini, with
//! client vectors off) does not list the image tool, and a call to the unlisted name is rmcp's
//! "tool not found".
//!
//! One process owns the session (spec §2.2); every tool call is a task inside
//! it. [`LamboServer`] is a cheap handle — cloning it clones an `Arc<Memory>`,
//! never a second [`Memory`] (a second one would spawn a rival task trio
//! against a divergent RAM copy of the same session).
//!
//! # Flush timestamps are server-side
//!
//! `created_at` remains server-stamped for every tool call. `lambo_derive` and
//! `lambo_record_action` additionally accept an optional `event_time`: the
//! historical about-time of a fact, such as its commit or document date. It is
//! not an observed-at claim and therefore does not weaken the server's flush
//! timestamp authority. No other client-supplied time surface is accepted.
//!
//! # Error convention
//!
//! Per rmcp's own guidance: `Err(ErrorData)` is for requests the server cannot
//! route (the client renders those opaquely, so the message never reaches the
//! user); `Ok(CallToolResult::error(..))` is for "the tool ran and it did not
//! work", whose content the caller actually sees. Memory-level failures —
//! conflicts, unknown nodes, a closed session — are the latter.
//!
//! # Layout
//!
//! This file is the facade: the [`LamboServer`] handle, its constructors, the
//! per-call orchestration (`answered`: trace, panic containment, receipt
//! delivery) and the thin `#[tool]` wrappers rmcp's router macros see, kept
//! together here. Everything else is delegated:
//!
//! * `params` — the published parameter schemas and the `agent_id` door check;
//! * `response` — model-safe errors, warnings, receipts and panic containment;
//! * `trace` — the call ledger's per-call trace slot and recall facts;
//! * `feedback` — recall feedback on the wire (#380), off unless
//!   `serve --feedback` names an event file;
//! * `stats` — the `lambo_stats` / heartbeat payload;
//! * `tools` — the tool bodies, one file per tool (the two text writes share
//!   one).

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use rmcp::handler::server::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{tool, tool_handler, tool_router, ServerHandler};

use crate::ledger::Ledger;
use crate::memory::Memory;
use crate::types::AgentId;

mod feedback;
pub(crate) mod layers;
mod params;
mod response;
mod stats;
mod tools;
mod trace;

pub use feedback::FeedbackLog;
pub use params::{
    DeriveImageParams, DeriveParams, InspectParams, RecallParams, RecordActionParams,
    ReserveParams, SaintsParams, StaleParams, StatsParams, WireConcept, WireConceptType,
    WireEmbeddingContract, WireImage, WireImageConceptType, WireParentOf, WireQueryVector,
    WireReference, WireResource, WireVector,
};
use response::attach_receipts;
pub(crate) use trace::{CallCredential, CallGrant};

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// MCP surface over one [`Memory`].
#[derive(Clone)]
pub struct LamboServer {
    mem: Arc<Memory>,
    tool_router: ToolRouter<Self>,
    /// Call ledger, `None` unless `serve --ledger` named a path.
    ///
    /// `None` is the whole of "off": no scope is established, so no facts are
    /// built, no timestamps are taken beyond the one `Instant` every call
    /// already affords, and `lambo_stats` emits exactly the payload it emitted
    /// before this field existed.
    ledger: Option<Arc<Ledger>>,
    /// When this process's server handle was created — the heartbeat's uptime.
    started_at: Instant,
    /// The session's use, for the serve's idle detach and eviction (#32 PR
    /// 6): every tool call holds an in-flight guard on it. `None` outside
    /// `lambo serve`.
    activity: Option<Arc<crate::mcp::serve::activity::SessionActivity>>,
    /// The shared layers this session's `lambo_recall` also reads (#33 PR
    /// 3) and a call's `scope` may name (PR 4: writes, reserve and saints
    /// too), nearest tier first; empty for an unlayered session, whose
    /// tool results and instructions are byte-identical to 0.5.0's (its
    /// `tools/list` is not: every tool but lambo_stats lists `scope`). Set
    /// by a multi-session serve from `[serve] layers`.
    layers: layers::ServerLayers,
    /// Whether this session is itself a layer of another session in this
    /// serve (#33 PR 4 review): every project reads it, so its own
    /// writes refuse relative file paths as a write scoped to it does. Set
    /// by a multi-session serve from `[serve] layers`; `false` otherwise.
    is_layer: bool,
    /// Recall feedback (#380), `None` unless `serve --feedback` named an
    /// event file.
    ///
    /// `None` is the whole of "off", as for the ledger: no argument is taken
    /// out of a call, no handle is issued, and every schema, instruction,
    /// result and refusal is byte for byte what it was before the field
    /// existed. See `feedback`.
    feedback: Option<feedback::FeedbackWire>,
}

impl std::fmt::Debug for LamboServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LamboServer")
            .field("session", self.mem.session())
            .field("agent", self.mem.agent())
            .field("ledger", &self.ledger.as_ref().map(|l| l.path()))
            .field("layers", &self.layers)
            .finish_non_exhaustive()
    }
}

impl LamboServer {
    /// Wrap a live [`Memory`]. The `Arc` is the point: every clone of this
    /// server — one per HTTP request, in the streamable-http transport — shares
    /// the single session owner.
    pub fn new(mem: Arc<Memory>) -> Self {
        let mut tool_router = Self::tool_router();
        if !image_tool_listed(&mem) {
            tool_router.remove_route("lambo_derive_image");
        }
        Self {
            mem,
            tool_router,
            ledger: None,
            started_at: Instant::now(),
            activity: None,
            layers: layers::ServerLayers::default(),
            is_layer: false,
            feedback: None,
        }
    }

    /// The same handle, reading `layers` beside its own session on every
    /// `lambo_recall` (#33 PR 3). Clones share them.
    pub(crate) fn with_layers(self, layers: layers::ServerLayers) -> Self {
        // #380: the layers are part of what a recall is ranked by, so the
        // hash an exposure line carries is taken again.
        let feedback = self.feedback.as_ref().map(feedback::FeedbackWire::rehashed);
        Self {
            layers,
            feedback,
            ..self
        }
    }

    /// The same handle, serving a session that is itself a layer of
    /// another (#33 PR 4 review). Clones share it.
    pub(crate) fn serving_a_layer(self, is_layer: bool) -> Self {
        Self { is_layer, ..self }
    }

    /// Whether this session is itself a layer of another.
    pub(crate) fn is_layer(&self) -> bool {
        self.is_layer
    }

    /// The shared layers this session's recall reads, nearest tier first.
    pub(crate) fn layers(&self) -> &layers::ServerLayers {
        &self.layers
    }

    /// The same handle, recording the session's use on `activity` (#32 PR
    /// 6): each tool call is in flight on it from start to end, whichever
    /// transport it arrived on. Clones share it.
    pub(crate) fn with_activity(
        self,
        activity: Arc<crate::mcp::serve::activity::SessionActivity>,
    ) -> Self {
        Self {
            activity: Some(activity),
            ..self
        }
    }

    /// The same handle, recording every tool call to the call ledger.
    ///
    /// `serve --ledger` is the only caller. Clones share the ledger, as they
    /// share the `Memory`: the streamable-http transport clones this handle per
    /// request and all of them must append to one file.
    ///
    /// The handle kept is `ledger` scoped to this server's session
    /// ([`Ledger::for_session`]), so every call line names the session it was
    /// made against (#32 decision 15); it shares `ledger`'s file and counters.
    pub fn with_ledger(mem: Arc<Memory>, ledger: Arc<Ledger>) -> Self {
        let ledger = ledger.for_session(&mem.session().0);
        Self {
            ledger: Some(ledger),
            ..Self::new(mem)
        }
    }

    /// The session this process owns.
    pub fn memory(&self) -> &Arc<Memory> {
        &self.mem
    }

    /// The call ledger, when one is configured.
    pub fn ledger(&self) -> Option<&Arc<Ledger>> {
        self.ledger.as_ref()
    }

    /// Run a tool through [`LamboServer::observed`] and then piggyback this
    /// caller's settled write receipts onto the result.
    ///
    /// **One wrapper, so it cannot be forgotten for one tool.** The same
    /// reasoning that keeps every `*_impl` behind
    /// [`contain_panic`](response::contain_panic) applies here: the piggyback
    /// is the delivery channel for outcomes that no longer arrive on the
    /// write's own response, and a tool that skipped it would be a tool after
    /// which an agent silently never hears about its writes. It deliberately
    /// does not live inside `observed`, which returns early when no ledger is
    /// attached — that would have made receipt delivery depend on `--ledger`.
    ///
    /// Every tool carries it, `lambo_derive` included: a derive whose own ack
    /// is a receipt is exactly the call after which an *earlier* write is most
    /// likely to have settled.
    async fn answered(
        &self,
        tool: &'static str,
        agent_id: String,
        fut: impl Future<Output = CallToolResult>,
    ) -> CallToolResult {
        let mut out = self.observed(tool, self.ledger_agent(&agent_id), fut).await;
        // Only for an id the door would accept. A refused id owns no receipts
        // by construction (nothing could have been written under it), so this
        // is about not doing a lookup on an unvalidated string rather than
        // about hiding anything.
        if self.check_agent_id(&agent_id).is_ok() {
            let acting = AgentId::new(&agent_id);
            // #33 PR 4: from every pipeline the call may have written to
            // (this session's alone when it has no layers).
            let (taken, remaining) = self.take_receipts(&acting);
            attach_receipts(&mut out, &taken, remaining);
        }
        out
    }
}

/// Whether `lambo_derive_image` is listed over `mem` (#22 design 6.1): the
/// embedder embeds images, or `[embedder] accept_client_vectors` is on. See
/// the module docs for why this is a process fact.
pub(crate) fn image_tool_listed(mem: &Memory) -> bool {
    mem.embedder()
        .modalities()
        .contains(crate::embed::Modalities::IMAGE)
        || mem.config().accept_client_vectors
}

// Each `#[tool]` handler is a thin, panic-contained wrapper around a
// `*_impl` body in the plain `impl` block below. Keeping the bodies out of the
// macro'd block means the containment cannot be forgotten for one tool: the
// wrapper is the only thing the router can reach.
#[tool_router]
impl LamboServer {
    /// Three-phase recall (spec §8) rendered as the context block.
    ///
    /// The block is returned verbatim as text content — it is the artifact the
    /// calling agent is meant to read — with warnings appended as a *second*
    /// text block and the hits alongside as structured content.
    #[tool(
        name = "lambo_recall",
        description = "Recall relevant memory for a query and return the Lambo context block \
                       (canonical markers, blast-radius warnings, conflict lines, and \
                       contradiction warnings: a concept that a newer concept contradicts is \
                       shown with that concept beside it, a concept whose depends_on cites \
                       a contradicted concept is warned that it rests on it, and a concept a \
                       newer one may replace without declaring it is marked possibly superseded: \
                       a 'Possibly superseded by' line where the embedder is validated, and the \
                       hit's possibly_superseded_by field either way)."
    )]
    async fn lambo_recall(&self, Parameters(p): Parameters<RecallParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_recall", agent_id, self.recall_impl(p))
            .await
    }

    /// Derive concepts from a fresh interaction (spec §7).
    ///
    /// The interaction's `created_at` is stamped server-side. Callers may
    /// optionally supply the evidence's historical `event_time`.
    #[tool(
        name = "lambo_derive",
        description = "Derive concepts from the current interaction into session memory. \
                       A concept is one fact, stated atomically and short enough that a later \
                       restatement of the same fact matches it, such as a decision with its \
                       reason. Good: 'Lease TTL is 45s because it must exceed the 15s \
                       shutdown budget'. Bad: a paragraph narrating what you did and found. \
                       It is not a log: record activity with lambo_record_action. To group \
                       facts under a decision, send each as its own concept and add parent_of \
                       pairs with the decision as parent and each fact as child. When a \
                       concept rests on a ruling or decision already in memory, cite it by id \
                       (the 8 hex characters recall shows) in that concept's depends_on: it \
                       must already exist and match exactly one concept, or the whole call is \
                       refused. A concept may declare an optional durable name; names shown \
                       by recall can also be used in depends_on and against. Names are \
                       session-local, normalized and bound to a fixed concept id. \
                       When a concept says an existing one is wrong, name that one \
                       the same way in the concept's against: it records the contradiction, \
                       dated by this write's event_time (else now), and adds no dependent, \
                       score or promotion. A settled outcome may list replacement_candidates: \
                       existing concepts of the same type, very close to a new one, that it \
                       may replace. Nothing is recorded for them; cite one in against on a \
                       later call only if the new concept really replaces it. A candidate marked \
                       newer is dated after the new concept: it may replace the new one, so \
                       never cite it in against. \
                       created_at is stamped server-side. event_time is optional RFC3339 \
                       historical about-time, such as a commit or document date; omit it for \
                       a live fact, which is about now. Returns as soon \
                       as the input is validated and ordered — the write is applied in the \
                       background and the ack carries a receipt id. The outcome is \
                       piggybacked on your next tool response; to wait for it, call \
                       lambo_stats with that receipt and a wait_ms. On a store with vector \
                       search each concept is embedded with the whole call's text, so a \
                       concept sent alone may be at most 8189 bytes; a longer call is \
                       refused before the ack, naming the part that is too long. scope \
                       (optional) writes to one of this session's shared layers instead; \
                       writes to different sessions have no ordering between them."
    )]
    async fn lambo_derive(&self, Parameters(p): Parameters<DeriveParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_derive", agent_id, self.derive_impl(p))
            .await
    }

    /// Record an agent action (spec §7) — a `Resource` concept plus `Causal` /
    /// `Dependency` edges, on a fresh server-stamped interaction.
    #[tool(
        name = "lambo_record_action",
        description = "Record an action the agent took, with what it produces, modifies and \
                       depends on. This is where activity goes: name the act in a short line \
                       (e.g. 'merged PR #52'), not a narrative. A fact or decision that later \
                       work should recall is a concept for lambo_derive. When the action relied \
                       on a ruling or decision from memory, cite it by id (the 8 hex characters \
                       recall shows) or its declared durable name in depends_on. When the action showed a concept in \
                       memory to be wrong, name it the same way in against (dated by this \
                       write's event_time, else now; never the action itself). created_at is \
                       stamped server-side. event_time is optional \
                       RFC3339 historical about-time, such as a commit or document date; omit \
                       it for a live fact, which is about now. \
                       Returns as soon as the input is validated and ordered — the write is \
                       applied in the background and the ack carries a receipt id, resolved \
                       the same way as lambo_derive's. scope (optional) writes to one of this \
                       session's shared layers instead, where a relative file path is \
                       refused; writes to different sessions have no ordering between them."
    )]
    async fn lambo_record_action(
        &self,
        Parameters(p): Parameters<RecordActionParams>,
    ) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_record_action", agent_id, self.record_action_impl(p))
            .await
    }

    /// Take (or release) a soft lock on a node — spec §11.
    ///
    /// Not durable: reservations are RAM-local to this process (a pinned
    /// contract). "No reservation" after a restart does **not** mean nobody
    /// else is working on the node.
    ///
    /// **Cooperative, and said so out loud.** The lock is held under the
    /// caller-asserted `agent_id`, which nothing here authenticates — over stdio
    /// the client owns the process, over HTTP one token authenticates the server
    /// rather than each agent. So: distinct ids get distinct locks and contend
    /// honestly; callers that send the same id share one lock and can release
    /// each other's. That is the same trust level §11 soft locks always had
    /// (advisory, RAM-only, never blocking a write); what was removed is the
    /// blanket refusal of foreign ids, which left every client but one of a
    /// shared serve with no mutual-exclusion primitive at all.
    #[tool(
        name = "lambo_reserve",
        description = "Take a soft lock on a memory node before editing it (or release one). \
                       Reservations are advisory and do not survive a server restart. The \
                       lock is held under the agent_id you send, which is caller-asserted \
                       and unverified: a distinct id gets a distinct lock, and callers \
                       sharing an id share the lock. scope (optional) names one of this \
                       session's shared layers, for a node from that layer."
    )]
    async fn lambo_reserve(&self, Parameters(p): Parameters<ReserveParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_reserve", agent_id, self.reserve_impl(p))
            .await
    }

    /// Neighbourhood around a focus concept — the read-only graph view.
    #[tool(
        name = "lambo_inspect",
        description = "Inspect the neighbourhood around a concept: its type, canonization \
                       status, blast radius, the dependents it counts, why it is or is not \
                       promoted next, and typed edges out to a depth."
    )]
    async fn lambo_inspect(&self, Parameters(p): Parameters<InspectParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_inspect", agent_id, self.inspect_impl(p))
            .await
    }

    /// The canonical ("saints") memories — spec §10.
    #[tool(
        name = "lambo_saints",
        description = "List the session's canonical memories — concepts that earned Canonical \
                       status through the audited transition path. scope (optional) lists \
                       one of this session's shared layers instead."
    )]
    async fn lambo_saints(&self, Parameters(p): Parameters<SaintsParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_saints", agent_id, self.saints_impl(p))
            .await
    }

    #[tool(
        name = "lambo_stale",
        description = "List direct dependencies currently resting on contradicted concepts, in deterministic pages of 50. Use offset for the next page and scope for a shared layer."
    )]
    async fn lambo_stale(&self, Parameters(p): Parameters<StaleParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_stale", agent_id, self.stale_impl(p))
            .await
    }

    /// Derive one image concept (#22): a caption plus the image (embedded
    /// here) or a client vector. Listed only where it can work; see the
    /// module docs.
    #[tool(
        name = "lambo_derive_image",
        description = "Derive one image concept into session memory: a caption, plus either \
                       the image itself (image: mime and base64 data, embedded by this \
                       server) or a vector you computed in this session's embedding space \
                       (vector: values and contract, from lambo_stats embedding_contract). \
                       Send exactly one of image or vector. The concept's content is the \
                       caption plus [image:<image_id>] and its vector is the image's, so a \
                       text recall finds it; the same caption and image_id derived again is \
                       the same concept. created_at is stamped server-side; event_time, \
                       parent_of, scope, the ack and its receipt work as for lambo_derive."
    )]
    async fn lambo_derive_image(
        &self,
        Parameters(p): Parameters<DeriveImageParams>,
    ) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_derive_image", agent_id, self.derive_image_impl(p))
            .await
    }

    /// Session health — the spec §2.4 observable durability bound.
    #[tool(
        name = "lambo_stats",
        description = "Session health: flush lag, write-behind log depth, background write \
                       queue depth, node/edge/concept counts, canonization progress and \
                       degraded state. Pass a receipt from a lambo_derive or \
                       lambo_record_action ack to ask what happened to that one write, and \
                       wait_ms to wait for it to be applied first."
    )]
    async fn lambo_stats(&self, Parameters(p): Parameters<StatsParams>) -> CallToolResult {
        let agent_id = p.agent_id.clone();
        self.answered("lambo_stats", agent_id, self.stats_impl(p))
            .await
    }
}

// `router = self.tool_router` on purpose: the macro's default is
// `Self::tool_router()`, which **rebuilds the whole router — every tool's JSON
// schema included — on every `tools/list` and every `tools/call`**. Pointing it
// at the field built once in `new()` keeps per-call work to a map lookup.
#[tool_handler(router = self.tool_router)]
impl ServerHandler for LamboServer {
    /// The macro's own dispatch, inside the call's credential scope
    /// (#32 PR 5 review): the configured credential the HTTP request
    /// authenticated as, read from the request parts rmcp attaches, so the
    /// call ledger can name it. Stdio, and the `default` and `local`
    /// credentials, carry none.
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let parts = context.extensions.get::<axum::http::request::Parts>();
        let caller = parts
            .and_then(|parts| parts.extensions.get::<CallCredential>())
            .map(|credential| Arc::clone(&credential.0));
        // #33 PR 3: how the call arrived, for a layered call's per-layer
        // check: an HTTP request with its grant (or, refused, without one),
        // or no parts at all (stdio and the session endpoint).
        let auth = parts.map(|parts| {
            trace::CallAuth::Http(
                parts
                    .extensions
                    .get::<CallGrant>()
                    .map(|grant| Arc::clone(&grant.0)),
            )
        });
        // In flight to the end of the call, so neither the idle sweeper nor
        // an eviction takes the session down under it (#32 PR 6).
        let _in_flight = self.activity.as_ref().map(|activity| activity.enter());
        // #380: with recall feedback on, `intent` and `feedback` leave the
        // raw arguments in `carrying`, before the router can refuse them.
        // With it off the arguments come back untouched and the call is
        // dispatched exactly as before.
        let mut request = request;
        let name = request.name.clone();
        let arguments = request.arguments.take();
        let dispatch = |arguments| {
            request.arguments = arguments;
            let call = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
            async move { self.tool_router.call(call).await }
        };
        trace::with_caller(caller, auth, self.carrying(&name, arguments, dispatch)).await
    }

    fn get_info(&self) -> ServerConfig {
        // `ServerConfig` / `Implementation` are `#[non_exhaustive]`: start from
        // the SDK's default (which carries the negotiated protocol version) and
        // set only what is ours.
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.server_info = Implementation::new("lambo", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(format!(
            "Lambo agentic graph memory for session '{}'. Call lambo_recall before \
                 acting on a task to load relevant prior memory, lambo_derive and \
                 lambo_record_action to write what you learned and did, lambo_reserve \
                 before editing a shared concept, and lambo_inspect / lambo_saints / \
                 lambo_stats to look around. A concept is one fact, stated atomically \
                 and short, such as a decision with its reason; it is not a log line or a \
                 paragraph, and activity goes to lambo_record_action. When a write rests \
                 on a ruling or decision recall showed you, cite it by its id (the 8 hex \
                 characters recall shows) or durable name in depends_on: \
                 lambo_record_action's, or the concept's on lambo_derive. Name standing \
                 rulings with a short kebab-case concepts[].name (e.g. writer-lease-ttl); \
                 omit it for observations or one-off facts. When a write shows an existing \
                 concept to be wrong, name it the same way in against. Every tool takes \
                 your agent_id: use one stable id for as long as you run, never one per \
                 call, task or topic: your model or client id (<your-model-id>), with a \
                 stable instance suffix if several of you run at once. It is \
                 caller-asserted and unverified. Work is recorded under it, so a stable \
                 id keeps attribution whole. Soft locks are held under it: distinct ids \
                 contend for a node, and callers sharing an id share its locks and can \
                 release each other's, so concurrent agents that must keep out of each \
                 other's edits need distinct stable ids. created_at is \
                 server-stamped: do not send a client flush timestamp. lambo_derive and \
                 lambo_record_action may take optional RFC3339 event_time for historical \
                 about-time, such as a commit or document date; omit it for a live fact, \
                 which is about now. Ordering is yours to manage, and \
                 writes are applied in the BACKGROUND: lambo_derive and \
                 lambo_record_action return once your input is validated and ordered, \
                 and their ack carries a receipt id. Their outcome arrives on your next \
                 tool response. If you need a write visible to the very next read, call \
                 lambo_stats with that receipt and a wait_ms first; otherwise carry on \
                 — writes you send one after another are applied in that order (two you \
                 fire at once have no order to keep).",
            self.mem.session().0
        ));
        // #33 PR 3: a layered session names its layers. Appended, so an
        // unlayered session's instructions are byte-identical to 0.5.0's
        // (its `tools/list` is not: every tool but lambo_stats lists `scope`).
        if !self.layers.is_empty()
            && let Some(text) = info.instructions.as_mut()
        {
            let names: Vec<&str> = self
                .layers
                .handles
                .iter()
                .map(|h| h.session.as_str())
                .collect();
            text.push_str(&format!(
                " lambo_recall in session '{session}' also searches its shared layers: {layers}. \
                 Every recall hit names the session it is from (structuredContent \
                 hits[].session, and 'from <session>' in a layer hit's block), and its id \
                 belongs to that session: pass the same scope (scope = \"{first}\") to \
                 lambo_inspect to inspect a hit from that layer. Pass scope = \"{first}\" to \
                 lambo_recall to read that layer alone, or scope = \"{session}\" for this \
                 session alone. Writes go to session '{session}' unless you pass scope: write \
                 a ruling or preference that applies in every project with scope = \
                 \"{first}\", and project facts, file actions and decisions without a scope. \
                 A write's depends_on must name concepts in the session it writes to, and a \
                 write into a layer refuses relative file paths. Writes to different sessions \
                 have no ordering between them. lambo_reserve and lambo_saints take the same \
                 scope, and lambo_stats finds a receipt from any of them.",
                session = self.mem.session().0,
                layers = names.join(", "),
                first = names[0],
            ));
        }
        // #380: appended like the layers' text, and only with feedback on.
        if let Some(more) = self.feedback_instructions()
            && let Some(text) = info.instructions.as_mut()
        {
            text.push_str(more);
        }
        info
    }
}

#[cfg(all(test, feature = "store-memory", feature = "embed-fixture"))]
mod tests;
