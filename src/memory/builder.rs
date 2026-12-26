//! Construction and attach: [`MemoryBuilder`] and the [`Attach`] outcome.
//!
//! `build_attach` is the **only** place a `Memory` is assembled, and its order
//! is load-bearing:
//!
//! 1. validate the merged config, then the schema preflight — before the lease,
//!    so a refusal has nothing to release;
//! 2. acquire the single-writer lease (a held lease is returned as
//!    [`Attach::Held`], data rather than an error); arm the serve's early
//!    shutdown in the `Acquired` arm and nowhere else;
//! 3. the startup load and the Level B embedding-contract check, raced against
//!    that early shutdown; any error from here releases the fresh lease;
//! 4. spawn the daemon (its first events receiver subscribed before `spawn`),
//!    the flush task and the canonization task, then the lease heartbeat;
//! 5. build the write pipeline (which spawns its calibration probe) and spawn
//!    the durable-intent replay;
//! 6. register the handle in the second-writer registry, last, so a failed
//!    build registers nothing.
//!
//! Everything after step 3 is synchronous, so nothing under the early-shutdown
//! arm waits unboundedly. One builder builds one session; a process hosting
//! many sessions (#32) clones the builder (cheap: `Arc`s) and attaches each.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use crate::time::Timestamp;
use parking_lot::{Mutex as PlMutex, RwLock};
use tokio::sync::RwLock as AsyncRwLock;

use super::reads::{concept_stats, expects_text_vectors};
use super::{final_flush, register_session, spawn_lease_heartbeat, LeaseLostSignal, Memory};
use crate::canon::CanonizationTask;
use crate::config::{Config, ScoringWeights};
use crate::daemon::access::AccessLedger;
use crate::daemon::{Clock, Daemon};
use crate::embed::Embedder;
use crate::recall::cache::SharedRecallCache;
use crate::recall::query_cache::QueryEmbeddingCache;
use crate::resolve::{
    embedding_mismatch_error, session_embedding_compatibility, ResolvedBackends,
    SessionEmbeddingCompatibility,
};
use crate::store::flush::{FlushParams, FlushTask};
use crate::store::lease::{LeaseHolder, LeaseOutcome, LEASE_TTL};
use crate::store::load::load_session_async;
use crate::store::GraphStore;
use crate::types::{AgentId, EmbeddingContract, LamboError, MatchStrategy, SessionId, StoreError};
use crate::writeq::{EmbedderCalibration, WriteCtx, WritePipeline};

/// The shutdown pre-arm a serving process hands [`MemoryBuilder::build_attach`],
/// as the builder needs it: armed at lease acquisition, and raced against
/// the startup load.
///
/// A trait so `memory` does not depend on the serving layer: `serve`
/// implements it (`crate::mcp::serve::EarlyShutdown`), and a process hosting
/// many sessions (#32) can hand every attach the same process-wide handle.
pub(crate) trait AttachShutdown: Send + Sync {
    /// Install the signal handling. Called once, from the
    /// `LeaseOutcome::Acquired` arm and nowhere else; synchronous and
    /// non-blocking, so it adds no `await` to the acquire it follows.
    fn arm(&self);

    /// Resolves once a shutdown has been requested, **immediately** if one
    /// already was.
    fn fired(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// Where a serving process has every release of a session's lease issued, so
/// that it can count the release as pending until the store has answered
/// (#395).
///
/// A release is scoped by holder, and every handle one process attaches to a
/// session shares that holder. So a release that reaches the store after the
/// same process has attached the session again takes the new handle's lease.
/// A process that attaches a session more than once (`lambo serve` with more
/// than one session) therefore must not start an attach while a release of
/// that session is still with the store, and it can only know that if the
/// release is never dropped: its caller is. A close cut at its deadline, an
/// attach cut by its timeout, a second signal and a panic each drop whatever
/// future the caller was polling.
///
/// A trait so `memory` does not depend on the serving layer, as
/// [`AttachShutdown`]: `serve` implements it
/// (`crate::mcp::serve::registry::LeaseReleases`) and installs it on the
/// builder of every session its registry attaches. The builder uses it for
/// the release after a failed startup load, and the `Memory` it builds keeps
/// it for the release of its close. Without one (the library, every CLI
/// verb, a one-session serve) the store is called where the release is
/// awaited, as before.
pub(crate) trait LeaseReleaser: Send + Sync {
    /// Issue `store.release_lease(session, holder)`.
    ///
    /// **Everything that matters happens before this returns**: the release
    /// is counted as pending and its store call is running on a task of its
    /// own, which nothing drops. The returned future only waits for the
    /// store's answer; dropping it drops the wait and nothing else. The
    /// caller calls this in the same poll in which it decided to release,
    /// with no `await` between, so no cancellation can fall between "this
    /// handle has released" and "the release is counted".
    fn release(
        &self,
        store: Arc<dyn GraphStore>,
        session: &SessionId,
        holder: &LeaseHolder,
    ) -> LeaseReleaseAnswer;
}

/// The store's answer to a lease release that was issued already.
pub(crate) type LeaseReleaseAnswer = Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send>>;

/// Issue the release of `session`'s lease: through `releaser` when the
/// process has one ([`LeaseReleaser`]), else by the store call itself, which
/// then runs only while the answer is awaited, as it always has.
///
/// Synchronous on purpose: with a releaser the release is issued when this
/// returns, whatever becomes of the answer.
pub(super) fn issue_lease_release(
    releaser: Option<&Arc<dyn LeaseReleaser>>,
    store: &Arc<dyn GraphStore>,
    session: &SessionId,
    holder: &LeaseHolder,
) -> LeaseReleaseAnswer {
    match releaser {
        Some(releaser) => releaser.release(Arc::clone(store), session, holder),
        None => {
            let (store, session, holder) = (Arc::clone(store), session.clone(), holder.clone());
            Box::pin(async move { store.release_lease(&session, &holder).await })
        }
    }
}

/// What a session lease refusal tells the loser.
///
/// The refusal has always carried this information; it was once formatted
/// into a string and the structure was thrown away, which is why a losing
/// `serve` could only exit. `mcp::serve` needs the holder's *endpoint* to proxy
/// to it, and the host inside `holder` to know whether that endpoint means
/// anything on this machine.
#[derive(Clone)]
pub struct LeaseHeldElsewhere {
    /// The operator-facing refusal, byte-identical to the message
    /// [`MemoryBuilder::build`] returns as [`LamboError::Conflict`].
    pub message: String,
    /// The lease row as the store reported it — holder token, fencing token,
    /// timings, and the holder's published `endpoint`.
    pub current: crate::store::lease::LeaseInfo,
    /// How long the current holder has held it.
    pub age: Duration,
    /// The store this attach was refused against.
    ///
    /// Handed back so a caller that becomes a proxy can **re-read** the lease
    /// row on every reconnect attempt without opening a second connection —
    /// Level B's "one store per process" is preserved, and the proxy still runs
    /// no `store::load` and holds no in-RAM graph.
    pub store: Arc<dyn GraphStore>,
}

/// The outcome of an attach: this process owns the session, or someone else does.
///
/// **Why a type rather than a new [`LamboError`] variant.** A code path must
/// never be selected by matching an error *variant* with several producers.
/// The other way to honour that is not to widen the error enum at all:
/// [`MemoryBuilder::build`] still returns exactly the `LamboError::Conflict` it
/// always did — same bytes, same `err_class`, same tool-error redaction, same
/// CLI text and exit code — and the one caller that needs the
/// structure asks for it by calling [`MemoryBuilder::build_attach`] instead.
/// Nothing downstream of `build` moved.
pub enum Attach {
    /// The lease is ours; the session is live. Boxed because a `Memory` handle
    /// is an order of magnitude larger than the refusal report, and every
    /// caller moves it straight out of the enum anyway.
    Attached(Box<Memory>),
    /// A live lease is held by another writer.
    Held(Box<LeaseHeldElsewhere>),
}

/// The named setters below (`match_strategy`, `flush_interval`,
/// `scoring_weights`) override the corresponding [`Config`] field and are
/// applied at `build()` time, so they commute with [`MemoryBuilder::config`].
/// Everything else the session needs already has a `Config` knob, so pass a
/// whole [`Config`] rather than looking for more setters. **No new knobs are
/// introduced by this type.**
/// `Clone` is deliberate and load-bearing: `mcp::serve` retries the attach
/// when the session's lease is held by a holder that turns out to be
/// unreachable, and it must retry the *same* configuration — one store, one
/// embedder, one contract, all behind `Arc`s, so a clone is cheap and does not
/// violate Level B's single construction site.
#[derive(Clone, Default)]
pub struct MemoryBuilder {
    pub(super) session: Option<SessionId>,
    pub(super) agent: Option<AgentId>,
    pub(super) store: Option<Arc<dyn GraphStore>>,
    pub(super) embedder: Option<Arc<dyn Embedder>>,
    pub(super) embedding: Option<EmbeddingContract>,
    pub(super) allow_embedding_mismatch: bool,
    /// Crate-internal attach mode for the re-embed migration: load the
    /// session WITHOUT the Level B contract check, because this caller is about
    /// to rewrite every vector into the live space atomically (see
    /// [`crate::graph::Graph::reembed_all`]). Set only by `lambo re-embed`;
    /// never relabels anything. The canary gate runs in this mode only on a
    /// session already under the live contract, with the options the caller
    /// set (#296: the backfill passes the configured canary, a full rewrite
    /// none).
    pub(super) reembed_mode: bool,
    pub(super) config: Config,
    // Held as overrides rather than written straight into `config`, so
    // `.config(..)` and the named setters commute — calling them in either
    // order gives the same session. They are applied in `build`.
    pub(super) match_strategy: Option<MatchStrategy>,
    pub(super) flush_interval: Option<Duration>,
    pub(super) scoring_weights: Option<ScoringWeights>,
    // Crate-private, and not a knob: see `MemoryBuilder::clock`.
    pub(super) clock: Option<Clock>,
    pub(super) endpoint: Option<String>,
    /// An optional call ledger this process appends its own conflict and
    /// write-intent **completion** lines to (pre-lease startup, lease refusals,
    /// proxying/degraded, and durable-intent completion, all from the
    /// J multi-client work). `None` for every
    /// writer that is not a `serve` and for a `serve` run without `--ledger`.
    /// Set only by [`crate::mcp::serve()`]; every ordinary writer keeps the
    /// default.
    pub(super) ledger: Option<Arc<crate::ledger::Ledger>>,
    /// The shutdown pre-arm a `serve` process wants installed the instant
    /// this builder takes the single-writer lease, closing the window between
    /// the acquire and the arming at `holder_shutdown` in which a SIGTERM had
    /// the default disposition and killed the process with `close()` un-run.
    ///
    /// Handed in already-constructed but **unarmed**: this builder decides
    /// *when* (the `LeaseOutcome::Acquired` arm below, and nowhere else), and
    /// `serve` decides *what*. `None` — every CLI writer verb, every library
    /// caller, every test — installs no handler at all, which is deliberate:
    /// a library `build()` must not change the calling process's signal
    /// disposition. See [`AttachShutdown`]; `serve`'s implementation is
    /// `crate::mcp::serve::EarlyShutdown`.
    pub(super) early_shutdown: Option<Arc<dyn AttachShutdown>>,
    /// #395. Where this attach, and the `Memory` it builds, have the release
    /// of the session's lease issued. `None` (the default) calls the store
    /// where the release is awaited. See [`LeaseReleaser`]; set by the
    /// registry of a `serve` that attaches sessions itself.
    pub(super) lease_releaser: Option<Arc<dyn LeaseReleaser>>,
    /// #32 PR 3. The process-wide write-queue calibration this session's
    /// pipeline reads its probe from. `None` (the default) spawns a probe of
    /// the pipeline's own, as every session did before.
    pub(super) calibration: Option<EmbedderCalibration>,
    /// #176: the embedder canary the writer attach runs. Off unless set by
    /// [`MemoryBuilder::canary`] or taken from `[embedder]` by
    /// [`MemoryBuilder::backends`].
    pub(super) canary: crate::embed::canary::CanaryOptions,
}

impl MemoryBuilder {
    /// Session this process owns (spec §2.2 — one writer per session).
    pub fn session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(SessionId::new(session));
        self
    }

    /// Agent id stamped on every interaction and concept this handle writes.
    pub fn agent(mut self, agent: impl Into<String>) -> Self {
        self.agent = Some(AgentId::new(agent));
        self
    }

    /// Durable store. Accepts the `Box<dyn GraphStore>` that
    /// [`ResolvedBackends`] carries, or an `Arc` you already share.
    pub fn store(mut self, store: impl Into<Arc<dyn GraphStore>>) -> Self {
        self.store = Some(store.into());
        self
    }

    /// Embedder. Accepts [`ResolvedBackends::embedder`] directly.
    pub fn embedder(mut self, embedder: impl Into<Arc<dyn Embedder>>) -> Self {
        self.embedder = Some(embedder.into());
        self
    }

    /// The live embedding space (stamped on a fresh session; checked against a
    /// loaded one — see [`MemoryBuilder::build`]).
    pub fn embedding_contract(mut self, contract: EmbeddingContract) -> Self {
        self.embedding = Some(contract);
        self
    }

    /// Explicitly allow a same-width stored/live embedding-contract mismatch.
    ///
    /// This is a dangerous migration escape hatch, not a compatibility mode.
    /// With vectors present, it only permits a same-kind model-identifier
    /// rename and the caller must know those identifiers denote the same
    /// vector space. Cross-kind migration requires the old vectors to have
    /// been atomically cleared/re-embedded first. Different dimensions remain
    /// a hard error.
    pub fn allow_embedding_mismatch(mut self, allow: bool) -> Self {
        self.allow_embedding_mismatch = allow;
        self
    }

    /// Attach WITHOUT the Level B contract check (`pub(crate)`).
    ///
    /// A normal attach refuses a stored/live contract mismatch because two
    /// model spaces in one session is exactly the corruption Level B exists to
    /// prevent. The re-embed migration needs the OPPOSITE: it must attach a
    /// session that carries an old contract and old-space vectors, because it
    /// is about to rewrite every one of those vectors into the live space
    /// atomically ([`crate::graph::Graph::reembed_all`]) and swap the contract
    /// in the same flushed batch. Skipping the check here loads the session
    /// as-is — old contract, old vectors — and nothing is relabelled.
    ///
    /// The embedder canary still applies to whatever this attach writes into
    /// the session's own space: on a session already under the live
    /// contract, the gate runs with the options set by
    /// [`MemoryBuilder::canary`] (#296; off unless the caller sets them).
    ///
    /// Only `lambo re-embed` sets this; it is deliberately unreachable from
    /// outside the crate, so no ordinary caller can bypass the mismatch refusal.
    pub(crate) fn reembed_mode(mut self, on: bool) -> Self {
        self.reembed_mode = on;
        self
    }

    /// Level B: take store + embedder + contract from **one**
    /// `resolve_backends` / `resolve_from_config_path` call.
    ///
    /// This is the single-construction-site path (spec §3.4): prefer it over
    /// setting the three pieces separately, and never rebuild the store or
    /// embedder with a second config pass.
    ///
    /// **Config is deliberately NOT applied here.** This method forwards only
    /// the store/embedder/embedding — `backends.config` is consumed and
    /// dropped. A writer built from a resolved backend MUST also pass
    /// `.config(backends.config.clone())` (before or after — the two fields
    /// commute), as `open_writer` and `serve`'s `serve_builder` do; otherwise the
    /// `[daemon]` cadence overrides the resolver applied are silently lost and
    /// the session behaves as `Config::default()`.
    pub fn backends(mut self, backends: ResolvedBackends) -> Self {
        self.canary = backends.canary_options();
        self.store = Some(Arc::from(backends.store));
        self.embedder = Some(Arc::from(backends.embedder));
        self.embedding = Some(backends.embedding);
        self.allow_embedding_mismatch = backends.allow_embedding_mismatch;
        self
    }

    /// The embedder canary (#176, [`crate::embed::canary`]). A builder given
    /// [`MemoryBuilder::backends`] takes `[embedder] canary` and
    /// `related_pairs`; one assembled by hand runs none unless this is set.
    ///
    /// The check runs once per writer attach, after the embedder's
    /// `prepare`: twenty embeds (one batch on a batching adapter). A drift
    /// under [`CanaryMode::Verify`](crate::embed::canary::CanaryMode::Verify)
    /// refuses the attach unless [`MemoryBuilder::allow_embedding_mismatch`]
    /// is set.
    pub fn canary(mut self, options: crate::embed::canary::CanaryOptions) -> Self {
        self.canary = options;
        self
    }

    /// `Canonical` (keyword-only) or `Hybrid` (keyword + vector merge).
    /// Selects the recall matching scope, whether a derive embeds, **and** the
    /// call-time validation rule set (see [`MatchStrategy`] in `types`, which
    /// documents all three consequences). Dispatched on by [`Memory::derive`].
    /// Overrides `Config::match_strategy`.
    pub fn match_strategy(mut self, strategy: MatchStrategy) -> Self {
        self.match_strategy = Some(strategy);
        self
    }

    /// `backend_flush_interval` (spec §2.4). Overrides the config value.
    pub fn flush_interval(mut self, interval: Duration) -> Self {
        self.flush_interval = Some(interval);
        self
    }

    /// Daemon scoring weights (spec §9; default 0.25 / 0.20 / 0.20 / 0.35).
    /// Overrides `Config::scoring`.
    pub fn scoring_weights(mut self, weights: ScoringWeights) -> Self {
        self.scoring_weights = Some(weights);
        self
    }

    /// The process clock every interaction this handle opens is stamped from.
    /// Defaults to [`Timestamp::now`].
    ///
    /// **`pub(crate)` on purpose, and it stays that way.** The invariant this
    /// crate enforces is that no *caller* supplies a timestamp (the MCP
    /// params are `deny_unknown_fields`, `lambo_derive` refuses a `timestamp`
    /// argument by name, and no CLI verb takes one). That invariant is about
    /// the trust boundary, not about the identity of the function that reads
    /// the clock: a process may decide, once, at construction, what "now"
    /// means for every write it will make. It may not let a caller decide it
    /// per write, which is why this is a builder setter and not a `derive`
    /// argument, and why it is not reachable from outside the crate at all.
    ///
    /// The one caller is `lambo demo`, which needs the session's temporal
    /// extent to be a property of its script rather than of the scheduler —
    /// see [`crate::cli::demo::script_clock`].
    pub(crate) fn clock(mut self, clock: Clock) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Where this writer can be reached, published into the lease row's
    /// `endpoint` column when the lease is acquired.
    ///
    /// Set by [`crate::mcp::serve`](mod@crate::mcp::serve) and by nothing else. A `serve` process is
    /// the only writer another process can forward MCP tool calls to, so it is
    /// the only one whose address is worth recording; unset — every CLI writer
    /// verb, every library caller, every test — leaves the column NULL, which a
    /// refused `serve` reads as "no hub here" and reports honestly instead of
    /// dialling nothing. See `store::lease::LeaseHolder::endpoint`.
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Attach a call ledger for this serve's own conflict / completion
    /// lines. `None` (the default) writes nothing.
    pub fn ledger(mut self, ledger: Option<Arc<crate::ledger::Ledger>>) -> Self {
        self.ledger = ledger;
        self
    }

    /// Arm this handle the instant the single-writer lease is acquired.
    ///
    /// Crate-private, and set by `crate::mcp::serve` alone. The handle
    /// arrives unarmed and is armed from exactly one place — the
    /// `LeaseOutcome::Acquired` arm of [`MemoryBuilder::build_attach`] — so a
    /// build that never takes the lease never installs a signal handler. That
    /// is what keeps the startup election killable, and what makes "a proxy
    /// never arms" the same statement as "a proxy never takes the lease".
    pub(crate) fn early_shutdown(mut self, early: impl AttachShutdown + 'static) -> Self {
        self.early_shutdown = Some(Arc::new(early));
        self
    }

    /// Have every release of this session's lease issued through `releaser`
    /// (#395): the one after a failed startup load, and the built handle's
    /// own at its close. Crate-private, and set by `crate::mcp::serve`'s
    /// registry alone. See [`LeaseReleaser`].
    pub(crate) fn lease_releaser(mut self, releaser: Arc<dyn LeaseReleaser>) -> Self {
        self.lease_releaser = Some(releaser);
        self
    }

    /// Share the write queue's embedder calibration probe with every other
    /// session in this process (#32 PR 3, design decision 14).
    ///
    /// The probe measures the embedder, so builders over one shared embedder
    /// that are handed clones of one [`EmbedderCalibration`] probe it once:
    /// the first build spawns the probe and every later one fires no probe
    /// embed. Each session's observed rate stays its own. The calibration's
    /// owner aborts the probe ([`EmbedderCalibration::abort`]); a session's
    /// close does not, since other sessions read it.
    ///
    /// Closing every session does not stop a probe still running, and the
    /// probe holds the embedder until it ends (bounded by
    /// [`PROBE_WARMUP_BUDGET`](crate::writeq::PROBE_WARMUP_BUDGET) plus
    /// [`PROBE_BUDGET`](crate::writeq::PROBE_BUDGET)); call
    /// [`EmbedderCalibration::abort`] when the last session over an embedder
    /// goes if a caller keeps the calibration.
    ///
    /// Unset, each build spawns a probe of its own, aborted at its close,
    /// which is what a single-session library caller wants.
    pub fn calibration(mut self, calibration: EmbedderCalibration) -> Self {
        self.calibration = Some(calibration);
        self
    }

    /// The embedder this builder will hand every session it builds, once
    /// [`MemoryBuilder::embedder`] or [`MemoryBuilder::backends`] set one.
    ///
    /// For `serve`'s process-wide tasks (#32 PR 4): the #13 keep-warm
    /// touches the one shared embedder, so it takes it from the template
    /// builder rather than from whichever session attached first.
    pub(crate) fn shared_embedder(&self) -> Option<Arc<dyn Embedder>> {
        self.embedder.clone()
    }

    /// The store this builder will hand every session it builds, once
    /// [`MemoryBuilder::store`] or [`MemoryBuilder::backends`] set one.
    ///
    /// For `serve`'s session registry (#32 PR 4): a background
    /// attach abandoned at shutdown releases the lease it may have taken
    /// through the same store.
    pub(crate) fn shared_store(&self) -> Option<Arc<dyn GraphStore>> {
        self.store.clone()
    }

    /// Base [`Config`] for every knob the named setters do not cover.
    ///
    /// Order-independent: `match_strategy` / `flush_interval` /
    /// `scoring_weights` are applied on top of this at `build()` time whether
    /// they were set before or after this call.
    pub fn config(mut self, config: Config) -> Self {
        self.config = config;
        self
    }

    /// Load the session and start all three background tasks.
    ///
    /// 1. `load_session` — a missing session is a first use, not an error.
    /// 2. **Level B contract check**: if the loaded session carries an
    ///    [`EmbeddingContract`], [`session_embedding_compatibility`]
    ///    refuses a kind / model / dim mismatch (the model-mixing refusal).
    ///    A fresh session is stamped with the live contract instead.
    /// 3. Spawn the daemon, the flush task and the **canonization task**.
    ///
    /// The daemon's first cycle *is* the spec §2.5 warm-up rescore, so
    /// [`Memory::events`]'s first receiver is subscribed **before** `spawn`
    /// (`broadcast` delivers only what is sent after subscription, and a
    /// resumed session publishes its whole restored condition set on that
    /// first cycle).
    pub async fn build(self) -> Result<Memory, LamboError> {
        match self.build_attach().await? {
            Attach::Attached(mem) => Ok(*mem),
            // The exact error this function has always returned — see `Attach`.
            Attach::Held(held) => Err(LamboError::Conflict(held.message)),
        }
    }

    /// [`MemoryBuilder::build`], reporting a lease refusal as data rather than
    /// as an error. See [`Attach`] for why this is a second method rather than
    /// a change to `build`'s error type.
    pub async fn build_attach(self) -> Result<Attach, LamboError> {
        let session = self.session.ok_or_else(|| {
            LamboError::Config("Memory::builder: .session(..) is required".into())
        })?;
        let agent = self
            .agent
            .ok_or_else(|| LamboError::Config("Memory::builder: .agent(..) is required".into()))?;
        let store = self.store.ok_or_else(|| {
            LamboError::Config(
                "Memory::builder: .store(..) or .backends(..) is required (Level B: resolve once)"
                    .into(),
            )
        })?;
        let embedder = self.embedder.ok_or_else(|| {
            LamboError::Config(
                "Memory::builder: .embedder(..) or .backends(..) is required (Level B: resolve once)"
                    .into(),
            )
        })?;
        let embedding = self.embedding.ok_or_else(|| {
            LamboError::Config(
                "Memory::builder: .embedding_contract(..) or .backends(..) is required — a session \
                 without a stamped embedding space cannot refuse a model swap"
                    .into(),
            )
        })?;
        // Named setters win over the base config, whatever order they came in.
        let mut config = self.config;
        if let Some(strategy) = self.match_strategy {
            config.match_strategy = strategy;
        }
        if let Some(interval) = self.flush_interval {
            config.backend_flush_interval = interval;
        }
        if let Some(weights) = self.scoring_weights {
            config.scoring = weights;
        }
        let config = config;
        // Fail closed before any side effect: a zero cadence would panic
        // tokio::interval inside the spawned tasks, so validate the merged
        // config (named setters included) before the lease is even acquired.
        config.validate()?;
        let clock = self.clock.unwrap_or_else(|| Arc::new(Timestamp::now));

        // (0a) Schema preflight, BEFORE the lease: `init_schema`
        // runs only from `lambo provision`, never here, so a store provisioned
        // by an older build is missing whatever tables this build's DDL added.
        // Measured on such a store: the session attaches, every write is acked,
        // and NOTHING becomes durable — a write's mutations and its
        // `PutWriteIntent` share one flush transaction, so one missing table
        // rolls each batch back whole and the operator learns only from the
        // failed final flush at close. Refusing here is honest and actionable;
        // acking into a void is neither. Ordered before the acquire so the
        // refusal has no lease to release.
        store.preflight_schema().await.map_err(LamboError::Store)?;

        // (0) Single-writer lease (spec §2.2) — the store-enforced gate,
        // taken BEFORE the startup load. Claiming the session first means
        // a losing racer gets the honest, named refusal below rather than an
        // opaque `database is locked`: the load path opens a `BEGIN IMMEDIATE`
        // write transaction, so two simultaneous `serve` startups used to contend
        // on the SQLite write lock during the load — before either reached the
        // lease — and the loser died on the lock, never producing the designed
        // "held by <holder>, run this override" message. Nothing in the load
        // depends on the lease and nothing in the acquire depends on the load, so
        // the order is free to fix.
        //
        // **Acquiring the lease says NOTHING about durability.** If the previous
        // holder crashed, its lease expired but its write-behind tail died with
        // it (in-RAM log, no WAL) — this is exactly why the `load_session_async`
        // below runs unconditionally and replays whatever WAS made durable. The
        // lease is a concurrency gate, not a completeness guarantee; the startup
        // load is what makes the new holder correct.
        //
        // Every ordinary startup error after acquisition explicitly releases
        // this holder-scoped lease below. A process crash can still only be
        // recovered by TTL, but a clean refusal must never look like a crash to
        // the next invocation.
        let lease_holder = match &self.endpoint {
            // Reachability is published by the same acquire that takes the
            // lease, so a live row always names the current holder's address —
            // there is no window in which a refused racer can read a leased row
            // with no endpoint in it.
            Some(endpoint) => LeaseHolder::for_this_process(&agent).reachable_at(endpoint.clone()),
            None => LeaseHolder::for_this_process(&agent),
        };
        let lease_token = match store
            .acquire_lease(&session, &lease_holder, LEASE_TTL)
            .await
            .map_err(LamboError::Store)?
        {
            // Capture the monotonic fencing token (GitHub issue #1) the store
            // minted for this holder. A refresh PRESERVES it, so the value is
            // stable for the handle's life; every durable write (flush + canon)
            // presents it and the store rejects a stale one after a takeover.
            // The heartbeat is handed it too: a refresh that comes back at any
            // other token means the lease was lost and re-taken, and fences
            // the handle (#293).
            LeaseOutcome::Acquired(info) => {
                // The pre-arm, HERE, the first statement after the lease
                // is ours. Everything from this point on holds something a
                // signal must not be allowed to destroy: the lease itself, and
                // shortly the write-behind tail. Before this, the whole span
                // down to `holder_shutdown` in `serve` ran under the default
                // disposition, so a SIGTERM in it killed the process with
                // `close()` un-run — CI run 32710994512.
                //
                // It cannot move above the acquire: the election loop that
                // calls this may legitimately run for `ELECTION_BUDGET` (20s),
                // and a registration nothing polls is deafness for exactly as
                // long as nothing polls it. Below the acquire, that
                // loop is over by construction.
                //
                // Synchronous and non-blocking: it installs the handlers and
                // returns, adding no `await` to the acquire it follows.
                if let Some(early) = &self.early_shutdown {
                    early.arm();
                }
                info.token
            }
            // #23: the session was erased. Its lease row is the tombstone, which
            // no acquire can take over, so this is not a writer to proxy to or
            // wait out: refuse with the store's stable erased error, and do not
            // report it as `Held` (that would send `serve` dialling a holder
            // that does not exist and record a lease refusal against an erased
            // session).
            LeaseOutcome::Held { current, .. } if crate::store::erase::is_tombstone(&current) => {
                return Err(LamboError::Store(
                    crate::store::erase::erased_session_error(session.as_str()),
                ));
            }
            LeaseOutcome::Held { current, age } => {
                // Fail closed, naming the current holder and the lease row's
                // facts. Reported as data so `mcp::serve` can proxy to
                // the holder; `build` returns the same message as
                // `LamboError::Conflict`. The row cannot say whether the
                // holder is alive, so the message does not claim it is (#118).
                let message =
                    super::lease_refusal::lease_held_message(&session, &current, age, false);
                return Ok(Attach::Held(Box::new(LeaseHeldElsewhere {
                    message,
                    current,
                    age,
                    store,
                })));
            }
        };

        // Single-writer-lease fence: shared by the flush loop and the
        // lease heartbeat. Latched `true` the instant the heartbeat detects the
        // lease was lost; from then the flush loop stops (and drops its tail)
        // and the write gate refuses. Created before both consumers.
        let lease_lost = Arc::new(AtomicBool::new(false));
        // The wake-up and the winner's id, latched beside the fence.
        let lease_lost_signal = Arc::new(LeaseLostSignal::default());
        // Heartbeat: refresh the lease at a fraction of its TTL so a live holder
        // keeps the session and a crashed one's lease lapses.
        //
        // Started HERE, the moment the lease is ours and before the startup
        // load (#31): since the holder's model load moved into the
        // startup (step 2b), the stretch from the acquire to the first refresh
        // includes reading ~1.1 GB of weights onto a device, on top of the
        // session load. Beating from the acquire means a slow load can no
        // longer run the lease out (LEASE_TTL 45 s) before the first refresh.
        // A lease lost meanwhile latches the fence, which the flush task and
        // the write gate built below inherit. The guard aborts the beat if
        // this attach does not complete (an error, a shutdown abandon, or the
        // caller dropping this future), so an abandoned attach cannot keep a
        // lease alive it is about to release or leave to lapse.
        let mut heartbeat_guard = AbortOnDrop(Some(spawn_lease_heartbeat(
            store.clone(),
            session.clone(),
            lease_holder.clone(),
            lease_token,
            lease_lost.clone(),
            lease_lost_signal.clone(),
        )));

        // (1) Startup load (spec §2.5). The async core, not the sync wrapper:
        // `store::load::load_session` parks a worker thread and joins it, which
        // would block a runtime worker from inside this async fn. The lease is
        // already ours (step 0), so this load is the winner replaying durable
        // state — never a loser contending on the store's write lock.
        let startup = async {
            let loaded = load_session_async(store.as_ref(), &session).await?;
            let existing = !loaded.graph.is_empty();
            let write_intents = loaded.write_intents;
            let mut graph = loaded.graph;

            // (2) Level B — the model-mixing refusal's second half.
            // `None` on a fresh session is not a mismatch — it is an unstamped
            // space, so stamp it.
            //
            // reembed_mode (the `lambo re-embed` migration) skips this
            // entire check and loads the session AS-IS — old contract, old
            // vectors. That is safe precisely because that caller immediately
            // rewrites every concept vector into the live space and swaps the
            // contract in one ordered batch (`Graph::reembed_all`), which the
            // final flush persists transactionally; nothing is ever relabelled.
            // Without the skip, build_attach would refuse the very attach the
            // migration exists to perform (cross-kind + vectors present).
            if !self.reembed_mode {
                match session_embedding_compatibility(graph.embedding(), &embedding) {
                    SessionEmbeddingCompatibility::Unrecorded => {
                        graph.stamp_embedding(embedding.clone())?;
                    }
                    SessionEmbeddingCompatibility::Compatible => {}
                    SessionEmbeddingCompatibility::Mismatch { stored, live } => {
                        if !self.allow_embedding_mismatch || stored.dim != live.dim {
                            return Err(embedding_mismatch_error(&stored, &live));
                        }
                        graph.replace_embedding_with_operator_override(live.clone())?;
                        // #296: logged once the relabel happened, never ahead
                        // of a relabel that refuses (a kind change over
                        // stored vectors).
                        tracing::warn!(
                            session = %session,
                            stored_kind = %stored.kind,
                            stored_model = ?stored.model,
                            live_kind = %live.kind,
                            live_model = ?live.model,
                            dim = live.dim,
                            "operator allowed an embedding contract mismatch; relabeled the session's \
                             existing vectors with the configured live contract"
                        );
                        // The override relabel must be durable BEFORE the
                        // first write — the checked candidate read compares the
                        // *durable* contract against the expected one, so a
                        // write-behind relabel (flush at interval / close) would
                        // refuse the very first hybrid write on a vector-capable
                        // store (live-reproduced on Cockroach: the documented
                        // `--allow-embedding-mismatch` workflow failed its first
                        // run and only succeeded on the second). Flush the queued
                        // `SetEmbedding` synchronously here, armored exactly like
                        // the close-time final flush; it stays an ordered durable
                        // mutation (later writes append after it in the log). A
                        // failed relabel flush refuses the attach: the writer
                        // would otherwise hit the same refusal on its first
                        // write, and the startup-error path below releases the
                        // freshly acquired lease.
                        let relabel = graph.drain_log();
                        if !relabel.mutations.is_empty() {
                            final_flush(store.as_ref(), &relabel, Some(lease_token))
                                .await
                                .map_err(|e| {
                                    LamboError::Store(StoreError::Backend(format!(
                                        "session {session}: the operator override relabel could not \
                                         be made durable before the first write: {e}"
                                    )))
                                })?;
                            // #60: the relabel is durable; keep the graph's
                            // unflushed set exact.
                            graph.mark_durable_through(relabel.mutation_epoch);
                        }
                    }
                }
            }
            // (2b) Issue #31 — the holder's model load. The role is decided
            // (the lease is ours, step 0) and the session's contract has been
            // checked (step 2), so this is the first point at which the
            // weights are both needed and allowed: a lease loser returned
            // `Attach::Held` above, and a contract refusal returned before
            // loading anything. Inside this future, so the shutdown race below
            // covers it and a signal mid-load releases the lease; ahead of
            // the write pipeline, so the calibration probe and the intent
            // replay never wait on it, and ahead of the return, so no serve
            // handshake or first recall does either. A no-op for adapters
            // with nothing deferred, and for an embedder an earlier session
            // in this process already prepared (#32: one shared embedder).
            //
            // Error class (#31): a load that may succeed later (the
            // device or memory was momentarily unavailable) is
            // `EmbedUnavailable`, which a pinned session's background retry
            // keeps retrying; anything else (a changed or corrupt artifact)
            // is `Config`, permanent until an operator restarts the serve.
            embedder.prepare().await.map_err(|e| {
                let message = format!("session {session}: the embedder could not be loaded: {e}");
                if e.is_transient() {
                    LamboError::EmbedUnavailable(message)
                } else {
                    LamboError::Config(message)
                }
            })?;
            // (2c) #176 — the embedder canary, now the weights are loaded.
            //
            // In reembed_mode (#296) the caller chooses the canary: the
            // backfill (`re-embed --missing-only`) writes vectors from the
            // live embedder into the session's own space, so it passes the
            // configured canary and is gated like any writer attach; a full
            // rewrite passes none (the builder default, off), because it
            // replaces the space and re-pins after its rewrite is durable.
            // The gate runs only on a session already under the live
            // contract: on any other the backfill refuses on its own, and the
            // gate must not pin a contract the session does not carry. The
            // re-embed merges nothing, so no merge threshold either way.
            let merge_threshold = if self.reembed_mode {
                if graph.embedding() == Some(&embedding) {
                    canary_gate(
                        store.as_ref(),
                        embedder.as_ref(),
                        &embedding,
                        &self.canary,
                        config.semantic_match_threshold,
                        self.allow_embedding_mismatch,
                        &session,
                        true,
                    )
                    .await?;
                }
                None
            } else {
                let derived = canary_gate(
                    store.as_ref(),
                    embedder.as_ref(),
                    &embedding,
                    &self.canary,
                    config.semantic_match_threshold,
                    self.allow_embedding_mismatch,
                    &session,
                    false,
                )
                .await?;
                // #87: labelled pairs first, then the contract's measured
                // threshold (unless `calibrated_merge_threshold = false`),
                // else the configured one.
                derived.or_else(|| {
                    let calibrated = crate::embed::calibration::merge_threshold(
                        config.calibrated_merge_threshold,
                        &embedding,
                        config.semantic_match_threshold,
                    );
                    if let Some(threshold) = calibrated {
                        tracing::info!(
                            session = %session,
                            threshold,
                            configured = config.semantic_match_threshold,
                            "semantic_match_threshold from the built-in calibration of this \
                             embedding contract (#87)"
                        );
                    }
                    calibrated
                })
            };
            Ok::<_, LamboError>((
                existing,
                graph,
                loaded.index,
                write_intents,
                merge_threshold,
            ))
        };
        // The one unbounded `await` under the pre-arm, and therefore the
        // one place the pre-arm could have become the immunity a past
        // ruling rejected. The startup load reads the whole durable session
        // back; on a large session or a wedged store that is not quick, and a
        // recorded signal that nobody acts on until it finishes is deafness with no
        // bound at all — worse than the 20 seconds that ruling refused.
        //
        // So the load is RACED against the record. A signal here abandons it
        // and falls into the startup-error path immediately below, which
        // already releases the freshly-acquired lease — strictly better than
        // the bare kill it replaces, which left the row to lapse at
        // `LEASE_TTL` and wedged the session for that long.
        //
        // Everything under the pre-arm after this point is synchronous (the
        // three task spawns, the attach log, the write pipeline, the `Memory`
        // construction, the return through `resolve_role`), so this is the last
        // place a signal can be parked across. The pre-arm covers no unbounded
        // wait.
        let startup = match &self.early_shutdown {
            Some(early) => {
                tokio::pin!(startup);
                tokio::select! {
                    // Bias toward the load: if it is already done, take that
                    // answer rather than a signal delivered in the same poll.
                    biased;
                    loaded = &mut startup => loaded,
                    () = early.fired() => Err(LamboError::Config(format!(
                        "session {session}: a shutdown signal arrived while the session was \
                         still loading, before it was ever attached — the startup load was \
                         abandoned and the single-writer lease released. Nothing was written \
                         and nothing was lost; start again when you are ready."
                    ))),
                }
            }
            None => startup.await,
        };
        let (existing, graph, index, write_intents, merge_threshold) = match startup {
            Ok(startup) => startup,
            Err(startup_error) => {
                // Stop beating before releasing, so no refresh races the release.
                drop(heartbeat_guard);
                // Issued here, in the poll that found the load failed, and
                // only then awaited (#395): a caller that drops this attach
                // while the store has the release (`serve`'s `ATTACH_TIMEOUT`,
                // its shutdown, a panic) drops the wait, and a process with a
                // `LeaseReleaser` still counts the release until it is
                // answered.
                let released = issue_lease_release(
                    self.lease_releaser.as_ref(),
                    &store,
                    &session,
                    &lease_holder,
                );
                if let Err(release_error) = released.await {
                    tracing::warn!(
                        session = %session,
                        holder = %lease_holder,
                        error = %release_error,
                        "could not release writer lease after startup refusal; it will lapse at TTL"
                    );
                }
                return Err(startup_error);
            }
        };

        if existing
            && !self.reembed_mode
            && expects_text_vectors(&config, store.as_ref())
            && let Some(gap) = concept_stats(&graph, clock(), true).2
        {
            tracing::warn!(
                target: "lambo::memory::missing_vectors",
                session = %session,
                missing_vectors = gap.count,
                oldest_age_secs = gap.oldest_age_secs,
                "{}",
                gap.warning()
            );
        }

        let graph = Arc::new(RwLock::new(graph));
        let index = Arc::new(RwLock::new(index));
        let mut config = config;
        if let Some(threshold) = merge_threshold {
            config.semantic_match_threshold = threshold;
        }
        let config = config;

        // (3) Daemon first — the canonization task borrows its score table and
        // event sender, so it must exist before `CanonizationTask::from_daemon`.
        // Issue #30: the read paths note accesses here; the daemon cycle
        // applies them through the graph's write path, and `close` applies
        // the remainder before its final drain.
        let accesses = Arc::new(AccessLedger::new());
        let daemon = Daemon::from_config(graph.clone(), &config)
            .with_index(index.clone())
            .with_access_ledger(accesses.clone());
        // Subscribe BEFORE spawn or the warm-up condition set is lost.
        let startup_events = daemon.events();

        let flush = FlushTask::new(
            graph.clone(),
            store.clone(),
            FlushParams {
                interval: config.backend_flush_interval,
                max_batch: config.backend_flush_max_batch,
                retries: config.backend_flush_retries,
                log_max: config.backend_log_max,
            },
        )
        .with_fence(lease_lost.clone())
        .with_token(lease_token)
        .with_stale_wake({
            let signal = Arc::clone(&lease_lost_signal);
            move || signal.wake()
        });
        // #23: a background write refused because the session was
        // erased latches the fence and the wake-up at once, with the
        // tombstone as the winner, exactly as the heartbeat would on its next
        // beat — so `erased()` holds and reads of the deleted data stop now.
        let erased_latch: crate::store::erase::ErasedLatch = {
            let (fence, signal) = (lease_lost.clone(), lease_lost_signal.clone());
            Arc::new(move || {
                fence.store(true, std::sync::atomic::Ordering::Release);
                signal.latch(crate::store::erase::ERASED_HOLDER);
            })
        };
        let flush = flush.with_erased_latch(erased_latch.clone());
        let canon = CanonizationTask::from_daemon(graph.clone(), store.clone(), &daemon, &config)
            .with_token(lease_token)
            .with_erased_latch(erased_latch);

        // Each `spawn` panics if called twice — each is called exactly once,
        // here, and nowhere else in this type.
        let daemon_handle = daemon.spawn();
        let flush_handle = flush.spawn();
        // The heartbeat started at the acquire (above); the `Memory` owns it
        // from here.
        let heartbeat_handle = heartbeat_guard
            .0
            .take()
            .expect("the heartbeat is taken exactly once, here");

        tracing::info!(
            session = %session,
            agent = %agent,
            existing,
            match_strategy = ?config.match_strategy,
            // Beside `match_strategy` for the same reason it is here: both are
            // enum-valued `Config` knobs a process file or an environment
            // variable can select, and an operator reading one line must be
            // able to see which value actually won. `promotion_policy`
            // especially — a `lambo.toml` saying `Solo` under a stale
            // `LAMBO_PROMOTION_POLICY=Swarm` is a correct, silent override
            // whose only other evidence is days of absent canonization events.
            promotion_policy = %config.promotion_policy,
            embedder = %embedding.kind,
            dim = embedding.dim,
            "Memory session attached (daemon + flush + canonization running)"
        );
        // The background write pipeline. Built here, with `Arc` clones of the
        // shared state its workers need and deliberately NOT a handle on the
        // `Memory` being constructed — see `WriteCtx`. `spawn` also starts the
        // calibration probe that measures this deployment's embedder, unless a
        // shared calibration already has one for it (#32 PR 3); it is spawned
        // rather than awaited, so it costs this startup nothing.
        let pipeline = Arc::new(WritePipeline::spawn(
            WriteCtx {
                session: session.clone(),
                clock: clock.clone(),
                contradiction_evidence_min_age: config.canonization_edge_min_age,
                graph: graph.clone(),
                index: index.clone(),
                store: store.clone(),
                embedder: embedder.clone(),
                embedding: embedding.clone(),
                match_strategy: config.match_strategy,
                max_cooccurrence_per_derive: config.max_cooccurrence_per_derive,
                semantic_match_threshold: config.semantic_match_threshold,
                daemon_wake: daemon.waker(),
                lease_lost: lease_lost.clone(),
                // #32 decision 15: completion lines name this session.
                ledger: self.ledger.map(|l| l.for_session(&session.0)),
            },
            clock.clone(),
            self.calibration.as_ref(),
        ));

        // Durable intents: replay whatever a previous process acked and
        // could not apply, one at a time in admission order. The producer and
        // its staged spans guard ordinary writes until the graph is safe to
        // use. The replay also seeds receipt answers for the previous writer.
        pipeline.spawn_replay(write_intents, Some(flush.replay_waker()));
        // The evaluator can write audit rows directly. Arm the startup replay
        // latch before it can gather any speculative graph effects.
        let canon_handle = canon.spawn();

        // Last, so nothing registers for a `build()` that failed. Released by
        // a successful `close()` or, failing that, by `Drop`.
        register_session(&session, &agent);

        Ok(Attach::Attached(Box::new(Memory {
            pipeline,
            session,
            agent,
            config,
            graph,
            index,
            store,
            embedder,
            embedding,
            daemon,
            flush,
            canon,
            daemon_handle: PlMutex::new(Some(daemon_handle)),
            flush_handle: PlMutex::new(Some(flush_handle)),
            canon_handle: PlMutex::new(Some(canon_handle)),
            heartbeat_handle: PlMutex::new(Some(heartbeat_handle)),
            startup_events: PlMutex::new(Some(startup_events)),
            recall_cache: SharedRecallCache::new(),
            query_embeddings: PlMutex::new(QueryEmbeddingCache::new()),
            accesses,
            writers: AsyncRwLock::new(()),
            close_state: Default::default(),
            close_verdict: Default::default(),
            closed: AtomicBool::new(false),
            registered: AtomicBool::new(true),
            lease_holder,
            lease_token,
            lease_released: AtomicBool::new(false),
            lease_releaser: self.lease_releaser.clone(),
            lease_lost,
            lease_lost_signal,
            clock,
        })))
    }
}

/// Aborts the task it holds when dropped, unless the task was taken out
/// first. `build_attach` holds the lease heartbeat in one from the acquire
/// until the `Memory` takes it (#31).
struct AbortOnDrop(Option<tokio::task::JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

/// #176: run the canary check and apply its mode. `Some(t)` when the merge
/// threshold was derived from labelled pairs (#87) and replaces the
/// configured one for this session. `reembed_mode` is the
/// `re-embed --missing-only` attach (#296), whose drift refusal gives advice
/// re-embed can follow: it refuses `--allow-embedding-mismatch`.
#[allow(clippy::too_many_arguments)]
async fn canary_gate(
    store: &dyn crate::store::GraphStore,
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
    options: &crate::embed::canary::CanaryOptions,
    configured_threshold: f64,
    allow_mismatch: bool,
    session: &SessionId,
    reembed_mode: bool,
) -> Result<Option<f64>, LamboError> {
    use crate::embed::canary::{self, CanaryMode, CanaryVerdict, ThresholdSource};
    let outcome = canary::check(store, embedder, contract, options, configured_threshold).await?;
    match &outcome.verdict {
        CanaryVerdict::Off | CanaryVerdict::RecentlyVerified => {}
        CanaryVerdict::Pinned => tracing::info!(
            session = %session,
            embedder = %contract.kind,
            model = ?contract.model,
            "embedder canary pinned: this store had no fingerprint for this embedding contract"
        ),
        CanaryVerdict::Verified { min_cosine, .. } => tracing::debug!(
            session = %session,
            min_cosine,
            "embedder canary verified"
        ),
        CanaryVerdict::Unverified(reason) => tracing::warn!(
            session = %session,
            reason = %reason,
            "embedder canary could not be checked; the next writer attach checks again"
        ),
        CanaryVerdict::Drifted { min_cosine, worst } => {
            let remedy = if reembed_mode {
                "Repair this session in place with `lambo re-embed --rewrite-same-contract` \
                 instead of backfilling it, and each other session under this contract too \
                 (the first one also with --repin-canary, which replaces this pin); restore \
                 the previous embedder; or, knowing the spaces still agree, set [embedder] \
                 canary = \"warn\" to backfill anyway."
            } else {
                "Re-embed each of the store's sessions under this contract in place with \
                 `lambo re-embed --rewrite-same-contract` (the first one also with \
                 --repin-canary, which replaces this pin), restore the previous embedder, or, \
                 knowing the spaces still agree, attach with --allow-embedding-mismatch or set \
                 [embedder] canary = \"warn\"."
            };
            let message = format!(
                "session {session}: embedder canary drifted — canary {worst} ({:?}) has cosine \
                 {min_cosine:.5} against the vector this store pinned for kind={} model={} \
                 dim={}, below {}. The embedder behind this contract no longer produces the \
                 vectors already stored (a re-quantised model, another server build, a provider \
                 revision), and new vectors would land in a different space. {remedy}",
                canary::CANARY_PHRASES[*worst],
                contract.kind,
                contract.model.as_deref().unwrap_or("(default)"),
                contract.dim,
                canary::CANARY_MIN_COSINE,
            );
            if options.mode == CanaryMode::Verify && !allow_mismatch {
                return Err(LamboError::Config(message));
            }
            tracing::warn!(session = %session, mode = %options.mode, allow_mismatch, "{message}");
        }
    }
    Ok(match outcome.threshold_source {
        ThresholdSource::Configured => None,
        ThresholdSource::RelatedPairs { pairs } => {
            tracing::info!(
                session = %session,
                threshold = outcome.merge_threshold,
                pairs,
                configured = configured_threshold,
                "semantic_match_threshold derived from labelled related pairs (#87)"
            );
            Some(outcome.merge_threshold)
        }
    })
}
