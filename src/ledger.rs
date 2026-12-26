//! I1/I2 — the serve call ledger: one JSONL line per MCP tool call.
//!
//! Lambo is strong on **state** observability (`canonization_events` audits
//! every promotion, `lambo_stats` reports health, the store answers any
//! post-hoc SQL question) and was blind to **flow**: nothing recorded the calls
//! agents actually make, so "agent X recalled, then derived, and a blast-radius
//! warning rendered" existed only in the conversation that received it. This
//! module is the serve-side record of that (workstream I,
//! observability).
//!
//! # The two rules that shape every line of this file
//!
//! **1. Observability must never take down memory.** A tool call hands its line
//! to a bounded [`std::sync::mpsc::sync_channel`] with `try_send` and returns.
//! There is **no `await`, no file I/O, and no lock held across anything that can
//! block** on the calling path — the one lock `append` takes is a
//! `parking_lot::Mutex` around the sender, held for the duration of a
//! non-blocking `try_send` and nothing else — and no allocation of the writer's
//! making. A full channel **drops the line** and bumps
//! [`LedgerCounters::dropped_channel_full`]. Writing happens on a dedicated OS
//! thread — not a Tokio worker — so a slow or hung filesystem cannot starve the
//! runtime of the worker that would otherwise run `Memory::close` on SIGTERM.
//!
//! Every failure mode is a *drop*, counted and visible in `lambo_stats`. The two
//! counters are separate because they are different operational facts: a full
//! channel means the writer is behind, an unwritten batch means the path is
//! broken, and an operator reading one total cannot tell those apart.
//!
//! | failure | behaviour |
//! | --- | --- |
//! | channel full (writer behind) | drop the line, `dropped_channel_full += 1` |
//! | path **cannot** be opened (`ENOENT`, `ENOTDIR`, `EACCES`) | one WARN from the writer thread, every batch drops, serve serves |
//! | path's `open` **blocks** (a FIFO with no reader, a hung mount) | the writer thread parks; serve starts, serves, and shuts down normally. Lines **queue** (visible immediately as `ledger_queued_lines`, `written` and both drop counters still `0`); once the queue fills they drop as channel-full; any still queued at shutdown are counted as `dropped_write_failed` by the abandoned-lines path |
//! | path unwritable mid-run | one WARN, `dropped_write_failed += batch`, keep dropping |
//! | file ends inside a line (an append that failed half way, a process that died in one) | the next batch starts with a line feed, so the torn line stands alone and costs no line after it |
//! | shutdown drain exceeds [`SHUTDOWN_DRAIN`] | give up waiting, log, count the abandoned lines as `dropped_write_failed`, exit |
//!
//! "Cannot open" and "open blocks" are deliberately separate rows: the first is
//! a typo and is loud, the second is a filesystem condition no amount of
//! error-handling can turn into a return value. Both are survivable because
//! **nothing on the startup path opens the file** — the probe that makes a typo
//! loud runs as the writer thread's first act, which is precisely the thread the
//! OS-thread design exists to let park.
//!
//! There are **no silent caps**: both drop counters are reported next to
//! `written`, so silence in the file is always distinguishable from silence in
//! the traffic. A *queue* is not a drop, so it needs its own field — a parked
//! writer has dropped nothing yet, and reporting only drops made it look
//! identical to an idle one until the queue filled. [`LedgerCounters::queued`]
//! (`ledger_queued_lines`) closes that blind spot (I-R2-3).
//!
//! **2. The ledger is not the store.** No replay semantics, nothing on the serve
//! path ever *reads* it, and the only schema promise is "one JSON object per
//! line, carrying a `v` field". Rotation is the operator's problem
//! (`logrotate`, or just `mv`): the writer reopens the path in append mode for
//! every batch, so a moved-away file is simply recreated on the next line and no
//! `SIGHUP` handling is needed.
//!
//! # Hygiene
//!
//! Concept text and recall queries already live in the store, so the ledger may
//! carry them — and it inherits the store's rules: the file lives **outside the
//! repo** (`~/lambo-dogfood/`), reaches `evidence/` only through the curated
//! export path, and never carries Endor-internal content.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Schema version stamped on every line as `v`.
///
/// Bump when a field changes meaning or disappears. Adding a field does **not**
/// need a bump: consumers are documented to ignore unknown keys (the analysis
/// kit in `scripts/observability/` does).
pub const LINE_VERSION: u32 = 1;

/// Lines that may sit between the tool calls and the writer thread.
///
/// Sized for a burst, not a backlog. The writer drains everything available per
/// wakeup and does one `write` per batch, so it only falls behind on a genuinely
/// stalled filesystem — exactly the case where dropping is the right answer.
pub const CHANNEL_CAPACITY: usize = 1024;

/// Longest a batch may grow before the writer stops draining and writes.
///
/// Bounds the writer's own buffer so a flood cannot turn into unbounded RSS.
const MAX_BATCH_BYTES: usize = 1 << 20;

/// How long [`Ledger::shutdown`] waits for the writer to finish.
///
/// Bounded on purpose: an unresponsive filesystem must not hold process exit
/// hostage. Exceeding it loses at most **[`CHANNEL_CAPACITY`] lines plus one
/// in-flight batch** (the batch the writer is holding inside its `write`, itself
/// bounded by `MAX_BATCH_BYTES`) — and those lines are *counted*, as
/// `dropped_write_failed`, by [`Ledger::shutdown`] before it returns. The policy
/// is documented, bounded and visible rather than a surprise.
pub const SHUTDOWN_DRAIN: Duration = Duration::from_millis(500);

/// The crate version this binary was built from.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The git sha this binary was built from, or `"unknown"`.
///
/// Deliberately an `option_env!` and not a `build.rs`: the heartbeat needs to
/// answer "which pinned binary produced this stretch of ledger", and a build
/// script that shells out to `git` on every consumer's `cargo install` is more
/// machinery than that question is worth. Set it at build time to get a real
/// value —
///
/// ```sh
/// LAMBO_GIT_SHA=$(git rev-parse --short HEAD) cargo build --release
/// ```
///
/// — and note the consequence of *not* setting it: two builds of the same crate
/// version both report `"unknown"`, so a dogfood upgrade event shows as a sha
/// change only if the rig sets the variable when it builds the pinned binary.
/// The dogfood rig runbook (`docs/operations/dogfood-rig.md`) owns the rig's
/// build step and is the place that sets it.
pub const GIT_SHA: &str = match option_env!("LAMBO_GIT_SHA") {
    Some(sha) => sha,
    None => "unknown",
};

/// Written / dropped line counts, shared with the writer thread.
///
/// The dropped counts are the load-bearing ones: they are what `lambo_stats`
/// reports so that a gap in the ledger is never mistaken for a gap in the
/// traffic. They are **split by cause** because the two causes are different
/// operational facts and a single total cannot distinguish them — which is
/// exactly the position an earlier revision left an operator (and a test) in.
#[derive(Debug, Default)]
pub struct LedgerCounters {
    written: AtomicU64,
    /// Backpressure: `try_send` rejected the line because the writer is behind.
    channel_full: AtomicU64,
    /// Everything else: see [`LedgerCounters::dropped_write_failed`].
    write_failed: AtomicU64,
    /// Lines the channel accepted — written, still in flight, or abandoned.
    ///
    /// Not reported directly, but [`LedgerCounters::queued`] derives
    /// `lambo_stats`'s `ledger_queued_lines` from it, and [`Ledger::shutdown`]
    /// uses the same arithmetic to count the lines an abandoned writer was still
    /// holding instead of losing them silently.
    ///
    /// Note what this does **not** count: a `channel_full` drop was rejected by
    /// `try_send` and never accepted, so it never appears here. That is why both
    /// derivations subtract `write_failed` rather than the `dropped` total.
    accepted: AtomicU64,
}

impl LedgerCounters {
    /// Lines successfully appended to the file.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    /// Lines the channel refused because the writer was behind — **backpressure**.
    ///
    /// The first row of this module's failure table, and the one a genuinely
    /// stalled filesystem produces. Non-zero here means the ledger is an
    /// undercount *and* that the writer could not keep up.
    pub fn dropped_channel_full(&self) -> u64 {
        self.channel_full.load(Ordering::Relaxed)
    }

    /// Lines that never reached the file for any reason other than backpressure:
    ///
    /// * a batch whose `write` (or its `open`) failed — the path is broken;
    /// * a batch abandoned when [`SHUTDOWN_DRAIN`] expired;
    /// * an [`Ledger::append`] after [`Ledger::shutdown`];
    /// * a `Value` that would not serialize (a caller bug, still only a drop).
    ///
    /// Non-zero here points at the *path or the process*, not at throughput.
    pub fn dropped_write_failed(&self) -> u64 {
        self.write_failed.load(Ordering::Relaxed)
    }

    /// Every dropped line, whatever the cause.
    ///
    /// Retained as the headline number (`lambo_stats`'s `ledger_dropped_lines`)
    /// so "is this ledger complete?" stays one field; the split answers "why".
    pub fn dropped(&self) -> u64 {
        self.dropped_channel_full() + self.dropped_write_failed()
    }

    /// Lines accepted but not yet on disk — the writer's queue depth.
    ///
    /// `lambo_stats`'s `ledger_queued_lines`, and the answer to a blind spot
    /// (I-R2-3): on a path whose `open` blocks — a reader-less FIFO, a hung mount
    /// — the writer parks *before its first write*, so `written`, and both drop
    /// counters, stay `0` until [`CHANNEL_CAPACITY`] lines have piled up. An
    /// operator watching the other keys reads that as "no traffic" when it is
    /// really "writer parked". This one moves on the very first call.
    ///
    /// Bounded by [`CHANNEL_CAPACITY`] plus one in-flight batch. Subtracts
    /// `write_failed` and **not** `dropped`, for the reason on
    /// `LedgerCounters::accepted`: a `channel_full` drop was never accepted, so
    /// subtracting it would understate the depth by exactly the backpressure
    /// count — and would drive this key back to `0` in the stalled-and-full case
    /// it exists to make visible.
    ///
    /// A gauge sampled from relaxed loads, so it can be momentarily inconsistent
    /// with its parts under concurrency; `saturating_sub` keeps it at worst `0`
    /// rather than wrapping.
    pub fn queued(&self) -> u64 {
        self.accepted
            .load(Ordering::Relaxed)
            .saturating_sub(self.written())
            .saturating_sub(self.dropped_write_failed())
    }

    /// Count every line still queued as failed, for a writer abandoned at
    /// shutdown, once no sender remains (so the count is settled), and
    /// return how many that was.
    fn abandon_queued(&self) -> u64 {
        let abandoned = self.queued();
        self.write_failed.fetch_add(abandoned, Ordering::Relaxed);
        abandoned
    }
}

/// How a batch reaches durable storage.
///
/// Production always uses [`write_batch`]. The indirection exists for one
/// reason: the channel-full row of this module's failure table is only reachable
/// when the writer is *inside* a write that has not returned, and no black-box
/// test can hold a real filesystem there deterministically. Injecting the sink
/// lets a test park the writer on demand and prove backpressure drops rather
/// than blocking the caller.
type BatchSink = Arc<dyn Fn(&Path, &[u8]) -> std::io::Result<()> + Send + Sync>;

/// What the writer's own messages in the process log say: which file they are
/// about, and the `lambo_stats` key that counts the lines it dropped.
///
/// One writer, two files: the call ledger, and the event file of recall
/// feedback (#380). A serve can have both, so a message that named the wrong
/// one would send its reader to the wrong path and the wrong counter.
#[derive(Debug)]
struct Messages {
    /// The OS refused the writer thread.
    no_thread: &'static str,
    /// A line would not serialize.
    unserializable: &'static str,
    /// The shutdown gave up on the writer.
    abandoned: &'static str,
    /// The path could not be opened at the start.
    unopenable: &'static str,
    /// A batch could not be appended.
    append_failed: &'static str,
}

static CALL_LEDGER: Messages = Messages {
    no_thread: "lambo serve: could not spawn the ledger writer thread; every line will be \
                DROPPED and counted in lambo_stats",
    unserializable: "ledger: line could not be serialized; dropped",
    abandoned: "ledger: writer did not drain within the shutdown budget; abandoning it. \
                The lines it still held are counted in ledger_dropped_lines — bounded by \
                the channel capacity plus one batch, and never silent.",
    unopenable: "lambo serve: the call ledger path could not be opened; every line will be \
                 DROPPED and counted in lambo_stats (ledger_dropped_lines). Serving continues — \
                 observability never takes down memory.",
    append_failed: "ledger: append failed; these lines are DROPPED and counted in \
                    lambo_stats (ledger_dropped_lines). Further failures are silent until \
                    one write succeeds. Tool calls are unaffected.",
};

static FEEDBACK_EVENTS: Messages = Messages {
    no_thread: "lambo serve: could not spawn the writer thread of the recall feedback event \
                file; every line will be DROPPED and counted in lambo_stats \
                (feedback_dropped_lines)",
    unserializable: "recall feedback event file: line could not be serialized; dropped and \
                     counted in lambo_stats (feedback_dropped_lines)",
    abandoned: "recall feedback event file: writer did not drain within the shutdown budget; \
                abandoning it. The lines it still held are counted in feedback_dropped_lines — \
                bounded by the channel capacity plus one batch, and never silent.",
    unopenable: "lambo serve: the recall feedback event file (--feedback) could not be opened; \
                 every line will be DROPPED and counted in lambo_stats (feedback_dropped_lines). \
                 Serving continues, and feedback is still judged and answered.",
    append_failed: "recall feedback event file: append failed; these lines are DROPPED and \
                    counted in lambo_stats (feedback_dropped_lines). Further failures are silent \
                    until one write succeeds. Tool calls are unaffected.",
};

/// One line on its way to the writer thread, with the counters of the
/// session it was appended for, so the writer can count it there too.
#[derive(Debug)]
struct Queued {
    bytes: Vec<u8>,
    scope: Option<Arc<LedgerCounters>>,
}

/// Each session's own counters, keyed by session, shared by every handle
/// onto one ledger.
type ScopeCounters = Arc<parking_lot::Mutex<HashMap<Arc<str>, Arc<LedgerCounters>>>>;

/// A handle onto the append-only call ledger.
///
/// Cheap to clone-by-`Arc` and safe to share: [`Ledger::append`] takes `&self`,
/// never blocks, and never fails.
///
/// # Session scope (#32 decision 15)
///
/// [`Ledger::for_session`] returns another handle onto the **same** file,
/// writer thread and counters that stamps `session` on every line it appends
/// that does not already carry one. One `--ledger` file will hold many
/// sessions once a serve hosts more than one, so every line must say which
/// session it is about; a serve scopes its handle to its session, and each
/// attached session will get its own scoped handle (#32 PR 4). The field is
/// additive: no existing key changes, and [`LINE_VERSION`] does not move.
///
/// Every line is counted twice: in the file's counters
/// ([`Ledger::counters`]) and, when it was appended through a scoped
/// handle, in that session's own ([`Ledger::session_counters`]), which is
/// what `lambo_stats` and the heartbeat report (#32 PR 4 review L5).
#[derive(Debug)]
pub struct Ledger {
    path: PathBuf,
    /// `None` once [`Ledger::shutdown`] has run — the writer thread ends when
    /// the last sender drops, so shutdown must be able to drop this one.
    /// Shared by every scoped handle, so a shutdown through any of them closes
    /// the one writer.
    tx: Arc<parking_lot::Mutex<Option<SyncSender<Queued>>>>,
    counters: Arc<LedgerCounters>,
    /// Every session's counters, shared by every handle onto this file.
    scopes: ScopeCounters,
    /// This handle's session's counters, when it is scoped.
    scope: Option<Arc<LedgerCounters>>,
    /// Joined by [`Ledger::shutdown`], bounded by [`SHUTDOWN_DRAIN`]. Shared
    /// like `tx`.
    writer: Arc<parking_lot::Mutex<Option<std::thread::JoinHandle<()>>>>,
    /// The session this handle stamps on its lines, if it is scoped.
    session: Option<Arc<str>>,
    /// What the process log is told about this file.
    says: &'static Messages,
}

impl Ledger {
    /// Start the ledger's writer thread for `path`.
    ///
    /// **Never fails the server, and performs no I/O of its own.** Opening,
    /// probing and writing all happen on the writer thread, so neither an
    /// unopenable path (a typo: one WARN, every batch dropped) nor a path whose
    /// `open` *blocks* (a FIFO with no reader, a hung mount: the writer parks)
    /// can delay or wedge the caller. That distinction is the whole reason the
    /// probe is not here, and **where `serve` calls this has now moved twice**,
    /// so the argument is written against today's ordering rather than a
    /// remembered one (JE2E-6; the third generation of staleness at this site,
    /// after I-R2-1 and I-R3-1).
    ///
    /// # Where this is called from, at HEAD
    ///
    /// `serve` calls it in the **pre-lease** group (J4): after `authorize_bind`
    /// / `authorize_ledger` / the endpoint derivation, and **before**
    /// `resolve_role` makes its first acquire attempt — because a serve that
    /// *loses* the lease exits before it can reach the holder path where this
    /// used to open, so the acquire could not be where a losing serve's story
    /// starts. It is therefore also **before every SIGTERM arming** a serve
    /// performs. Neither "after the lease is taken" nor "after the handler is
    /// armed" is true any more, and this call is not "the next one" after
    /// anything — the startup line and `serve_builder` sit between it and the
    /// election.
    ///
    /// "The arming" is two points since J6, and this call is above both: the
    /// pre-arm at the acquire *inside* `resolve_role`
    /// (`crate::mcp::serve::EarlyShutdown`), and the older one on the far side
    /// of it. Written as one point until J6, which is the same staleness this
    /// docstring already carries a scar for — the claim stayed true here only
    /// because the arming moved *earlier*, and a reader checking "is this still
    /// pre-arm?" against the old wording would have been checking a point that
    /// no longer exists.
    ///
    /// # What that ordering would cost, were the probe ever moved back here
    ///
    /// Still an **availability** hazard rather than a durability one, and the
    /// premises are different from the ones that used to be written here:
    ///
    /// * **No lease is at stake.** A blocking `open` now wedges the process
    ///   *before* the election, so no lease is taken and none is stranded for a
    ///   TTL. The blast radius is one client — this one — rather than the
    ///   session; another client's serve wins the lease and works.
    /// * **The process is still unkillable**, and for a worse reason than
    ///   before: the shutdown future is not merely un-polled, it has not been
    ///   *created* yet, so the signal keeps its default disposition and the
    ///   wedged serve dies to the kill rather than shutting down. There is
    ///   nothing to lose by then — no lease, no tail, no graph — so this is
    ///   noise rather than data loss.
    /// * **The client sees a server that never answers `initialize`**, which is
    ///   the outcome J2-L2 spent an election budget to avoid: a client that
    ///   gives up reports NO TOOLS, not "starting".
    ///
    /// Before I-R1-3 the block was real, and — the handler then being armed
    /// only below this call — it lost the *tail* instead, the signal hitting
    /// its default disposition and killing the process outright
    /// (workstream I's design narrated it). Every version of this is
    /// observability taking down memory through the flag that turns
    /// observability on, which is why the probe stays on the writer thread.
    ///
    /// The operator still learns about a typo at startup rather than from an
    /// empty file a day later — the writer thread probes as its first act, with
    /// no tool call needed to provoke it.
    pub fn open(path: impl Into<PathBuf>) -> Arc<Self> {
        Self::open_with_sink(path, &CALL_LEDGER, Arc::new(write_batch))
    }

    /// The same writer for the event file of recall feedback (#380): what it
    /// says in the process log names that file and its counter.
    pub(crate) fn open_feedback_events(path: impl Into<PathBuf>) -> Arc<Self> {
        Self::open_with_sink(path, &FEEDBACK_EVENTS, Arc::new(write_batch))
    }

    /// [`Ledger::open`], with the messages and the durable-write step
    /// injected. See [`Messages`] and [`BatchSink`].
    fn open_with_sink(
        path: impl Into<PathBuf>,
        says: &'static Messages,
        sink: BatchSink,
    ) -> Arc<Self> {
        let path = path.into();
        let counters = Arc::new(LedgerCounters::default());

        let (tx, rx) = sync_channel::<Queued>(CHANNEL_CAPACITY);
        let writer = std::thread::Builder::new()
            .name("lambo-ledger".to_string())
            .spawn({
                let path = path.clone();
                let counters = Arc::clone(&counters);
                move || writer_loop(&path, rx, &counters, &sink, says)
            });

        let writer = match writer {
            Ok(handle) => Some(handle),
            Err(err) => {
                // The OS refused a thread. Same policy as an unopenable path:
                // count drops, keep serving.
                tracing::warn!(
                    target: "lambo::ledger",
                    error = %err,
                    "{}",
                    says.no_thread
                );
                None
            }
        };

        Arc::new(Self {
            path,
            tx: Arc::new(parking_lot::Mutex::new(Some(tx))),
            counters,
            scopes: ScopeCounters::default(),
            scope: None,
            writer: Arc::new(parking_lot::Mutex::new(writer)),
            session: None,
            says,
        })
    }

    /// A handle onto this ledger that stamps `session` on every line it
    /// appends (#32 decision 15). Shares the file, the writer thread and the
    /// counters with `self`; a line that already names a `session` keeps its
    /// own. Scoping a scoped handle replaces the scope. Every handle scoped
    /// to one session shares that session's counters.
    pub fn for_session(&self, session: &str) -> Arc<Self> {
        let session: Arc<str> = Arc::from(session);
        let scope = Arc::clone(self.scopes.lock().entry(Arc::clone(&session)).or_default());
        Arc::new(Self {
            path: self.path.clone(),
            tx: Arc::clone(&self.tx),
            counters: Arc::clone(&self.counters),
            scopes: Arc::clone(&self.scopes),
            scope: Some(scope),
            writer: Arc::clone(&self.writer),
            session: Some(session),
            says: self.says,
        })
    }

    /// The session this handle stamps on its lines, if it is scoped.
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// The path lines are appended to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Written / dropped counts for the whole file, every session's lines
    /// and the unscoped ones together.
    pub fn counters(&self) -> &Arc<LedgerCounters> {
        &self.counters
    }

    /// Written / dropped counts for this handle's session only, for
    /// `lambo_stats` and the heartbeat (#32 PR 4 review L5): with several
    /// sessions on one file, the file's counters would put the same numbers
    /// in every session's line, so a kit summing them would count each line
    /// once per session, and one session's stats would show the others'
    /// call volume. An unscoped handle reports the file's. A serve with one
    /// session appends every line through handles scoped to it, so its
    /// numbers are the file's, as before.
    pub fn session_counters(&self) -> &Arc<LedgerCounters> {
        self.scope.as_ref().unwrap_or(&self.counters)
    }

    /// Count on the file's counters and on this handle's session's.
    fn count(&self, bump: impl Fn(&LedgerCounters)) {
        bump(&self.counters);
        if let Some(scope) = &self.scope {
            bump(scope);
        }
    }

    /// Append one line. **Never blocks, never fails, never awaits.**
    ///
    /// Serialization happens on the calling thread (it is a few hundred bytes of
    /// `serde_json`, and doing it here keeps the writer thread's batch a single
    /// contiguous `write`); handing it over is a `try_send`. A full channel bumps
    /// `dropped_channel_full`; a departed writer or a post-shutdown call bumps
    /// `dropped_write_failed`.
    pub fn append(&self, line: &Value) {
        // A scoped handle adds `session` to an object line that lacks one
        // (#32 decision 15). A line that names its own session keeps it, and
        // a non-object value is passed through as it is. The key is spliced
        // into the serialized bytes rather than inserted into a clone of the
        // map, so a large line (a recall with its top-k facts) is not
        // deep-copied on every call.
        let stamp = match (&self.session, line) {
            (Some(session), Value::Object(obj)) if !obj.contains_key("session") => {
                Some((session, obj.is_empty()))
            }
            _ => None,
        };
        let mut bytes = match serde_json::to_vec(line) {
            Ok(b) => b,
            Err(err) => {
                // A `Value` that will not serialize is a bug in the caller, not
                // an operational condition — but it is still only a dropped
                // line, never a failed tool call.
                tracing::debug!(
                    target: "lambo::ledger",
                    error = %err,
                    "{}",
                    self.says.unserializable
                );
                self.count(|c| {
                    c.write_failed.fetch_add(1, Ordering::Relaxed);
                });
                return;
            }
        };
        if let Some((session, empty)) = stamp
            && bytes.last() == Some(&b'}')
        {
            // An object serializes as `{...}`; open it at the closing brace.
            bytes.pop();
            if !empty {
                bytes.push(b',');
            }
            bytes.extend_from_slice(b"\"session\":");
            // A `str` always serializes; the fallback is unreachable.
            let _ = serde_json::to_writer(&mut bytes, &**session);
            bytes.push(b'}');
        }
        bytes.push(b'\n');

        let guard = self.tx.lock();
        let Some(tx) = guard.as_ref() else {
            // Post-shutdown call. Counted, not silent.
            self.count(|c| {
                c.write_failed.fetch_add(1, Ordering::Relaxed);
            });
            return;
        };
        let queued = Queued {
            bytes,
            scope: self.scope.clone(),
        };
        match tx.try_send(queued) {
            Ok(()) => self.count(|c| {
                c.accepted.fetch_add(1, Ordering::Relaxed);
            }),
            // The writer is behind. This is the failure table's first row and
            // the one a stalled filesystem produces; counted on its own so an
            // operator (and a test) can tell it from a broken path.
            Err(TrySendError::Full(_)) => self.count(|c| {
                c.channel_full.fetch_add(1, Ordering::Relaxed);
            }),
            // The writer thread is gone (it panicked, or the OS refused to
            // spawn it). Not backpressure — the line had nowhere to go.
            Err(TrySendError::Disconnected(_)) => self.count(|c| {
                c.write_failed.fetch_add(1, Ordering::Relaxed);
            }),
        }
    }

    /// Stop accepting lines and give the writer up to [`SHUTDOWN_DRAIN`] to
    /// flush what it already holds.
    ///
    /// Idempotent. Bounded: a writer stuck on a hung filesystem is abandoned
    /// with a log line rather than allowed to hold process exit. The lines it
    /// was still holding are **counted as drops before this returns** — the
    /// sender is already gone, so `accepted - written - write_failed` is exactly
    /// what the abandoned writer had in hand plus whatever is still queued,
    /// bounded by [`CHANNEL_CAPACITY`] plus one `MAX_BATCH_BYTES` batch.
    pub fn shutdown(&self) {
        // Dropping the sender is what tells the writer loop to finish.
        drop(self.tx.lock().take());
        let Some(handle) = self.writer.lock().take() else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_DRAIN;
        while !handle.is_finished() {
            if Instant::now() >= deadline {
                // No sender remains, so `accepted` can no longer move: the
                // arithmetic below is a settled count, not a sample. Each
                // session's counters settle the same way.
                let abandoned = self.counters.abandon_queued();
                for scope in self.scopes.lock().values() {
                    scope.abandon_queued();
                }
                tracing::warn!(
                    target: "lambo::ledger",
                    abandoned,
                    dropped = self.counters.dropped(),
                    written = self.counters.written(),
                    "{}",
                    self.says.abandoned
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // Finished: the join is immediate and cannot block.
        let _ = handle.join();
    }
}

/// Open `path` for appending, creating it if absent.
///
/// Reopened per batch rather than held: that is what makes `logrotate` (or a
/// bare `mv`) work with no signal handling, and what makes "the path became
/// unwritable mid-run" a condition this module can actually observe.
fn open_for_append(path: &Path) -> std::io::Result<std::fs::File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// The writer thread: probe once, then drain, write, repeat until every sender
/// is gone.
///
/// **The probe lives here, not in [`Ledger::open`].** It is the same check it
/// always was — an `open` in append mode, dropped immediately, so a typo in
/// `--ledger` is loud at startup instead of showing up as an empty file a day
/// later — but running it on this thread is what makes the loudness free. An
/// `open` that cannot succeed warns; an `open` that *blocks* parks this thread
/// and nothing else, which is exactly the failure the OS-thread design exists to
/// absorb. On the runtime's main task the same call wedged `serve` between the
/// lease and the SIGTERM handler.
fn writer_loop(
    path: &Path,
    rx: Receiver<Queued>,
    counters: &LedgerCounters,
    sink: &BatchSink,
    says: &Messages,
) {
    // One WARN for the whole run, however many writes fail (I1: "logs its own
    // failure once"). A recovered write re-arms it, so an operator who fixes the
    // path and breaks it again is told twice — which is information, not noise.
    let warned = AtomicBool::new(false);

    if let Err(err) = open_for_append(path) {
        tracing::warn!(
            target: "lambo::ledger",
            path = %path.display(),
            error = %err,
            "{}",
            says.unopenable
        );
        // Already told. The first failing batch must not repeat it.
        warned.store(true, Ordering::Relaxed);
    }

    while let Ok(first) = rx.recv() {
        let mut batch = first.bytes;
        let mut scopes = vec![first.scope];
        // Drain whatever else is already queued into the same write.
        while batch.len() < MAX_BATCH_BYTES {
            match rx.try_recv() {
                Ok(next) => {
                    batch.extend_from_slice(&next.bytes);
                    scopes.push(next.scope);
                }
                Err(_) => break,
            }
        }
        let lines = scopes.len() as u64;

        match sink(path, &batch) {
            Ok(()) => {
                counters.written.fetch_add(lines, Ordering::Relaxed);
                for scope in scopes.iter().flatten() {
                    scope.written.fetch_add(1, Ordering::Relaxed);
                }
                warned.store(false, Ordering::Relaxed);
            }
            Err(err) => {
                counters.write_failed.fetch_add(lines, Ordering::Relaxed);
                for scope in scopes.iter().flatten() {
                    scope.write_failed.fetch_add(1, Ordering::Relaxed);
                }
                if !warned.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        target: "lambo::ledger",
                        path = %path.display(),
                        error = %err,
                        lines,
                        "{}",
                        says.append_failed
                    );
                }
            }
        }
    }
}

/// One `open` + one `write_all` + one `flush` per batch. A file that ends
/// inside a line gets a line feed before the batch: joined to the torn line,
/// the batch's first line would be lost to every reader and counted as written.
fn write_batch(path: &Path, batch: &[u8]) -> std::io::Result<()> {
    let mut file = open_for_append(path)?;
    if ends_inside_a_line(&file, path) {
        file.write_all(&[b"\n", batch].concat())?;
    } else {
        file.write_all(batch)?;
    }
    file.flush()
}

/// Whether `file`, which is open for appending at `path`, is a regular file
/// whose last byte is not a line feed.
///
/// Best effort: `false` for whatever cannot be told, which appends as if the
/// file were whole. A FIFO or a device is never opened for reading, and the
/// open does not block should one take the path's place in between. Nor is the
/// last byte of another file taken for this one's, when a log rotation puts one
/// at `path` in between (checked on Unix).
fn ends_inside_a_line(file: &std::fs::File, path: &Path) -> bool {
    let last_byte = || -> std::io::Result<Option<u8>> {
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() == 0 {
            return Ok(None);
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
        let mut tail = options.open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let other = tail.metadata()?;
            if (other.dev(), other.ino()) != (meta.dev(), meta.ino()) {
                return Ok(None);
            }
        }
        tail.seek(SeekFrom::End(-1))?;
        let mut byte = [0];
        tail.read_exact(&mut byte)?;
        Ok(Some(byte[0]))
    };
    matches!(last_byte(), Ok(Some(byte)) if byte != b'\n')
}

// ---------------------------------------------------------------------------
// Line builders
// ---------------------------------------------------------------------------

/// The common head every line carries: `v`, a **server** timestamp, and `kind`.
///
/// The timestamp is stamped here and nowhere else. F18's rule for the graph — no
/// client ever supplies a time — holds for the ledger too, for the same reason:
/// a ledger whose ordering a client can influence cannot answer the
/// recall-first question.
fn head(kind: &str) -> Value {
    json!({
        "v": LINE_VERSION,
        "ts": crate::time::Timestamp::now().to_offset_text(),
        "kind": kind,
    })
}

/// A `call` line: one MCP tool call.
///
/// `facts` are the per-tool payload facts (see `scripts/observability/README.md`
/// for the per-tool shape) and are merged into the line at the top level.
pub fn call_line(
    tool: &str,
    agent_id: &str,
    outcome: &str,
    error_kind: Option<&str>,
    duration_us: u64,
    facts: Option<Value>,
) -> Value {
    let mut line = head("call");
    let obj = line.as_object_mut().expect("head is an object");
    obj.insert("tool".into(), json!(tool));
    obj.insert("agent_id".into(), json!(agent_id));
    obj.insert("outcome".into(), json!(outcome));
    if let Some(kind) = error_kind {
        obj.insert("error_kind".into(), json!(kind));
    }
    obj.insert("duration_us".into(), json!(duration_us));
    if let Some(Value::Object(facts)) = facts {
        for (k, v) in facts {
            obj.insert(k, v);
        }
    }
    line
}

/// A `stats` heartbeat line (I2): the `lambo_stats` payload plus uptime and the
/// binary's identity.
pub fn stats_line(stats: Value, uptime: Duration) -> Value {
    let mut line = head("stats");
    let obj = line.as_object_mut().expect("head is an object");
    obj.insert("uptime_secs".into(), json!(uptime.as_secs()));
    obj.insert("version".into(), json!(VERSION));
    obj.insert("git_sha".into(), json!(GIT_SHA));
    obj.insert("stats".into(), stats);
    line
}

// ---------------------------------------------------------------------------
// J4 line builders — lease conflicts leave an artifact
// ---------------------------------------------------------------------------

// The lexically-distinct shapes J4 appends all ride [`Ledger::append`] — the
// same append path every other line uses. They are additive: no existing line
// shape changes, `scripts/observability/*` and `verify.sh` keep parsing what
// they always parsed, and the analysis kit ignores unknown `kind`s by design.

/// A `startup` line: this serve's intent to acquire the single-writer lease,
/// written **before** the acquire attempt (J4).
///
/// A serve that loses the lease — and so exits before it can open a ledger, or
/// opens one only *after* acquiring — was structurally invisible to I1. This
/// line is the fix's first half: it is appended the moment the ledger opens,
/// before [`crate::mcp::serve`](mod@crate::mcp::serve)'s `resolve_role` makes its first lease-acquire
/// attempt, so even a serve that is about to lose the lease has already left an
/// artifact recording that it tried.
pub fn startup_line(session: &str, agent: &str, transport: &str) -> Value {
    let mut line = head("startup");
    let obj = line.as_object_mut().expect("head is an object");
    obj.insert("session".into(), json!(session));
    obj.insert("agent_id".into(), json!(agent));
    obj.insert("transport".into(), json!(transport));
    obj.insert("state".into(), json!("acquiring"));
    line
}

/// A `lease` line: one side of a lease conflict (J4).
///
/// "From both sides" means exactly this: a refused lease acquisition produces
/// two lines — the **refuser** (the serve that lost, which writes `refused`
/// while it still has a process to write from) and the **holder** (which
/// records the refused takeover it witnessed).
///
/// A proxying serve writes `proxying` when it starts forwarding — on its first
/// dial and on every reconnect — and `proxying_stopped` when the connection it
/// was forwarding over ends. Those two **bracket a degradation episode**: the
/// window between them is the window in which that client had no memory, which
/// is the question J4 exists to answer. One pair per episode, never one line
/// per retry (JE2E-3); `proxying_stopped` carries `lost`, the calls that were
/// in flight, which is commonly **0** because the commonest holder death is one
/// that happens while the proxy is idle.
///
/// Fields: `event` is one of `refused` | `proxying` | `proxying_stopped` |
/// `refused_takeover`; `side` is `loser` or `holder`; `agent_id` is the id of
/// the process writing the line; and `detail` carries per-event facts that do
/// not fit the fixed head.
///
/// # The other party's key is named for what it is (JE2E-11)
///
/// It used to be `holder` on every event, and it meant three different things:
/// the *incumbent's* token on `refused`, the **loser's** token on
/// `refused_takeover`, and a **socket path** on `proxying` /
/// `proxying_stopped`. Nothing broke — the kit ignores unknown `kind`s — but an
/// operator grepping `holder:` got counterparties and file paths back
/// interchangeably, which makes the field unusable for the question it exists
/// to answer.
///
/// So [`party_key`] chooses the name from the event, in one place, and the two
/// cannot drift apart:
///
/// * `counterparty` — the *other* process's lease token, on the two refusal
///   events. Read it as "who was on the other side of this refusal", which is
///   true from both sides without the reader having to know which side they are
///   looking at.
/// * `dialled` — the socket path this proxy was forwarding over, on the two
///   proxying events. It is a path, and now it says so.
pub fn lease_line(
    event: &str,
    side: &str,
    session: &str,
    agent: &str,
    party: &str,
    detail: Option<Value>,
) -> Value {
    let mut line = head("lease");
    let obj = line.as_object_mut().expect("head is an object");
    obj.insert("event".into(), json!(event));
    obj.insert("side".into(), json!(side));
    obj.insert("session".into(), json!(session));
    obj.insert("agent_id".into(), json!(agent));
    obj.insert(party_key(event).into(), json!(party));
    if let Some(Value::Object(detail)) = detail {
        for (k, v) in detail {
            obj.insert(k, v);
        }
    }
    line
}

/// Which key [`lease_line`]'s other-party string lands under, for `event`
/// (JE2E-11).
///
/// Exhaustive over the four events J4 produces. The fallback is
/// `counterparty` and it is the safe half of the split — a future event that
/// forgets to be added here labels a *process* as a process, where the failure
/// mode this function exists to end was labelling a *path* as a holder.
pub fn party_key(event: &str) -> &'static str {
    match event {
        "proxying" | "proxying_stopped" => "dialled",
        // `refused`, `refused_takeover`, and anything added later.
        _ => "counterparty",
    }
}

/// A `completion` line: the durable lifecycle of one write intent, so a closed
/// acked write is measurable (proof obligation 5, J4 — metric 2 regains its
/// facts).
///
/// `state` is `applied` | `applied_after_restart` | `failed` | `deferred`.
/// For the two applied states, `detail` carries the I1 metric-2 fact set from
/// `AppliedSummary::ledger_facts` — `created_count` / `matched_count`, plus
/// `semantic_merged` / `reinforced` (derive), `edges` (record_action) and
/// `embedded` (hybrid strategy) when the write kind has them (#12) — the facts
/// a replayed durable intent previously hid, because replay bypassed the
/// ordinary call path that builds `call`-line facts.
pub fn completion_line(agent: &str, receipt: &str, state: &str, detail: Option<Value>) -> Value {
    let mut line = head("completion");
    let obj = line.as_object_mut().expect("head is an object");
    obj.insert("agent_id".into(), json!(agent));
    obj.insert("receipt".into(), json!(receipt));
    obj.insert("state".into(), json!(state));
    if let Some(Value::Object(detail)) = detail {
        for (k, v) in detail {
            obj.insert(k, v);
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch dir for a ledger; removed when the returned guard drops, so the
    /// caller keeps it alive for the test's duration.
    fn temp_dir(tag: &str) -> crate::test_util::ScratchDir {
        crate::test_util::ScratchDir::new(&format!("lambo-ledger-{tag}"))
    }

    /// Spin until `f` holds or the budget expires. The writer is a real thread,
    /// so tests wait on its effect rather than sleeping a guessed interval.
    fn until(budget: Duration, mut f: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        f()
    }

    #[test]
    fn ledger_lines_round_trip_as_one_json_object_per_line() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("calls.jsonl");
        let ledger = Ledger::open(&path);
        for i in 0..50 {
            ledger.append(&call_line(
                "lambo_derive",
                "agent-a",
                "ok",
                None,
                100 + i,
                Some(json!({"created": i, "matched": 0})),
            ));
        }
        ledger.shutdown();

        let text = std::fs::read_to_string(&path).expect("ledger file");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 50, "one line per append: {text}");
        for line in lines {
            let v: Value = serde_json::from_str(line).expect("every line parses as JSON");
            assert_eq!(v["v"], json!(LINE_VERSION));
            assert_eq!(v["kind"], json!("call"));
            assert_eq!(v["tool"], json!("lambo_derive"));
            assert_eq!(v["agent_id"], json!("agent-a"));
            // #362: the server timestamp's spelling, an offset and a fraction
            // of 0, 3, 6 or 9 digits.
            let ts = v["ts"].as_str().expect("server timestamp present");
            assert!(crate::test_util::timestamps::is_offset_spelling(ts), "{ts}");
        }
        assert_eq!(ledger.counters().dropped(), 0);
        assert_eq!(ledger.counters().written(), 50);
    }

    #[test]
    fn an_unopenable_path_drops_every_line_and_never_panics() {
        // A path whose parent is a *file*, so no `create` can succeed.
        let dir = temp_dir("unopenable");
        let blocker = dir.join("not-a-dir");
        std::fs::write(&blocker, b"x").expect("blocker");
        let path = blocker.join("calls.jsonl");

        let ledger = Ledger::open(&path);
        for _ in 0..10 {
            ledger.append(&call_line("lambo_stats", "a", "ok", None, 1, None));
        }
        assert!(
            until(Duration::from_secs(5), || ledger.counters().dropped() == 10),
            "every line drops when the path cannot be opened, dropped={}",
            ledger.counters().dropped()
        );
        assert_eq!(
            ledger.counters().dropped_write_failed(),
            10,
            "an unopenable path is a broken path, not backpressure"
        );
        assert_eq!(
            ledger.counters().dropped_channel_full(),
            0,
            "the channel never filled: the writer drains it and fails on the write"
        );
        assert_eq!(ledger.counters().written(), 0);
        ledger.shutdown();
    }

    #[test]
    fn a_path_that_becomes_unwritable_mid_run_drops_and_keeps_counting() {
        let dir = temp_dir("mid-run");
        let path = dir.join("calls.jsonl");
        let ledger = Ledger::open(&path);

        ledger.append(&call_line("lambo_recall", "a", "ok", None, 1, None));
        assert!(
            until(Duration::from_secs(5), || ledger.counters().written() == 1),
            "the first line lands"
        );

        // Remove the whole directory: the writer reopens per batch, so the next
        // batch's `open` fails. Chosen over `chmod` because it fails the same
        // way for root, which some CI containers are.
        std::fs::remove_dir_all(&dir).expect("remove the ledger's directory");

        for _ in 0..5 {
            ledger.append(&call_line("lambo_recall", "a", "ok", None, 1, None));
        }
        assert!(
            until(Duration::from_secs(5), || ledger.counters().dropped() == 5),
            "post-failure lines are dropped and counted, dropped={}",
            ledger.counters().dropped()
        );
        assert_eq!(
            ledger.counters().written(),
            1,
            "the one pre-failure line stays written"
        );
        ledger.shutdown();
    }

    const TORN: &str = r#"{"v":1,"kind":"call","tool":"lambo_re"#;

    /// The file at `path` after one batch of one line was appended to it.
    fn after_a_batch(path: &Path) -> String {
        write_batch(path, b"{\"v\":1}\n").expect("append");
        std::fs::read_to_string(path).expect("read back")
    }

    /// A process that died in a write leaves half a line. The next one's first
    /// line stands on a line of its own, and the torn one is left as it is.
    #[test]
    fn a_torn_tail_of_an_earlier_process_costs_no_line() {
        for open in [Ledger::open, Ledger::open_feedback_events] {
            let dir = temp_dir("torn");
            let path = dir.join("lines.jsonl");
            std::fs::write(&path, format!("{{\"v\":1}}\n{TORN}")).unwrap();
            let ledger = open(path.clone());
            ledger.append(&call_line("lambo_recall", "a", "ok", None, 1, None));
            ledger.append(&call_line("lambo_stats", "a", "ok", None, 1, None));
            ledger.shutdown();
            assert_eq!(ledger.counters().written(), 2);

            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines[..2], [r#"{"v":1}"#, TORN], "{text}");
            let tools: Vec<Value> = lines[2..]
                .iter()
                .map(|line| serde_json::from_str::<Value>(line).expect(line)["tool"].clone())
                .collect();
            assert_eq!(tools, ["lambo_recall", "lambo_stats"], "{text}");
            assert!(text.ends_with('\n'));
        }
    }

    /// The same within one run: the disk fills in the middle of a batch, and
    /// has room again for the next.
    #[test]
    fn a_batch_that_failed_half_way_costs_only_itself() {
        let dir = temp_dir("half-way");
        let path = dir.join("lines.jsonl");
        let failed = AtomicBool::new(false);
        let sink: BatchSink = Arc::new(move |path: &Path, batch: &[u8]| {
            if failed.swap(true, Ordering::Relaxed) {
                return write_batch(path, batch);
            }
            write_batch(path, &batch[..batch.len() / 2])?;
            Err(std::io::Error::other("no space left"))
        });
        let ledger = Ledger::open_with_sink(&path, &CALL_LEDGER, sink);
        ledger.append(&call_line("lambo_recall", "a", "ok", None, 1, None));
        assert!(until(Duration::from_secs(5), || ledger
            .counters()
            .dropped()
            == 1));
        ledger.append(&call_line("lambo_stats", "a", "ok", None, 1, None));
        ledger.shutdown();
        assert_eq!(ledger.counters().written(), 1);

        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(serde_json::from_str::<Value>(lines[0]).is_err(), "{text}");
        let whole: Value = serde_json::from_str(lines[1]).expect("the line that was written");
        assert_eq!(whole["tool"], json!("lambo_stats"));
    }

    /// What is not torn gets the batch and nothing else: a file that is not
    /// there, an empty one, and one that ends in a line feed, whatever its
    /// lines hold.
    #[test]
    fn a_healthy_files_bytes_are_the_batches_alone() {
        let dir = temp_dir("healthy");
        let line = "{\"v\":1}\n";
        assert_eq!(after_a_batch(&dir.join("new")), line);
        let path = dir.join("lines.jsonl");
        for before in ["", line, "\n", "not json\n\n"] {
            std::fs::write(&path, before).unwrap();
            assert_eq!(after_a_batch(&path), format!("{before}{line}"));
            assert_eq!(after_a_batch(&path), format!("{before}{line}{line}"));
        }
    }

    /// A log rotation between the two opens puts another file at the path. Its
    /// last byte says nothing about the file that is written to.
    #[cfg(unix)]
    #[test]
    fn the_last_byte_of_another_file_is_not_taken_for_this_ones() {
        let dir = temp_dir("rotated");
        let path = dir.join("lines.jsonl");
        std::fs::write(&path, "{\"v\":1}\n").unwrap();
        let whole = open_for_append(&path).expect("open");
        assert!(!ends_inside_a_line(&whole, &path));
        std::fs::rename(&path, dir.join("lines.jsonl.1")).unwrap();
        std::fs::write(&path, TORN).unwrap();
        assert!(!ends_inside_a_line(&whole, &path), "the file moved away");
        let torn = open_for_append(&path).expect("open");
        assert!(ends_inside_a_line(&torn, &path), "the file at the path");
    }

    /// A file the serve may append to and not read is appended to as it is.
    #[cfg(unix)]
    #[test]
    fn a_torn_file_that_cannot_be_read_is_appended_to() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("write-only");
        let path = dir.join("lines.jsonl");
        std::fs::write(&path, TORN).unwrap();
        let mode = |mode| std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
        mode(0o200);
        // Root reads it all the same, and then the line is repaired.
        let between = if std::fs::File::open(&path).is_ok() {
            "\n"
        } else {
            ""
        };
        write_batch(&path, b"{\"v\":1}\n").expect("append");
        mode(0o600);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{TORN}{between}{{\"v\":1}}\n")
        );
    }

    /// What is not a regular file has no last byte to look at. A FIFO gets the
    /// bytes of the batches and nothing blocks; a device takes them.
    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_a_regular_file_is_appended_to_as_it_is() {
        write_batch(Path::new("/dev/null"), b"{\"v\":1}\n").expect("a device");

        let dir = temp_dir("fifo-append");
        let path = dir.join("lines.jsonl");
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        if !made.is_ok_and(|status| status.success()) {
            // As above: no FIFO here, so nothing to say about one.
            return;
        }
        let (tx, rx) = sync_channel(1);
        let fifo = path.clone();
        std::thread::spawn(move || {
            // Held open for both batches, so the second finds a reader too.
            let mut reader = std::fs::File::open(&fifo).expect("open the FIFO");
            let mut got = Vec::new();
            while got.len() < TORN.len() + 8 {
                let mut some = [0; 64];
                let n = reader.read(&mut some).expect("read the FIFO");
                got.extend_from_slice(&some[..n]);
            }
            let _ = tx.send(got);
        });
        write_batch(&path, TORN.as_bytes()).expect("a FIFO");
        write_batch(&path, b"{\"v\":1}\n").expect("a FIFO");
        let got = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("both batches arrive");
        assert_eq!(
            String::from_utf8(got).unwrap(),
            format!("{TORN}{{\"v\":1}}\n")
        );
    }

    /// What a writer that says `says` puts in the process log when its path
    /// cannot be opened, when an append fails, and when the shutdown gives up
    /// on it, in that order.
    fn said(tag: &str, says: &'static Messages) -> Vec<String> {
        let dir = temp_dir(tag);
        let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::DEBUG);
        let one_line = || {
            let (tx, rx) = sync_channel::<Queued>(1);
            let line = Queued {
                bytes: b"{}\n".to_vec(),
                scope: None,
            };
            tx.send(line).expect("queued");
            rx
        };
        let counters = LedgerCounters::default();
        // The writer's loop, run here because the capture is this thread's.
        let missing = dir.join("no-such-dir").join("lines.jsonl");
        let sink: BatchSink = Arc::new(write_batch);
        writer_loop(&missing, one_line(), &counters, &sink, says);
        let full: BatchSink = Arc::new(|_: &Path, _: &[u8]| Err(std::io::Error::other("full")));
        writer_loop(&dir.join("full"), one_line(), &counters, &full, says);
        assert_eq!(counters.dropped_write_failed(), 2);

        let (release, parked) = sync_channel::<()>(0);
        let parked = parking_lot::Mutex::new(parked);
        let stuck: BatchSink = Arc::new(move |_: &Path, _: &[u8]| {
            let _ = parked.lock().recv();
            Ok(())
        });
        let ledger = Ledger::open_with_sink(dir.join("stuck"), says, stuck);
        ledger.append(&json!({}));
        ledger.shutdown();
        assert_eq!(ledger.counters().dropped_write_failed(), 1);
        drop(release);
        // Without the colour codes the capture writes.
        let logged = logs.contents();
        let mut parts = logged.split("\x1b[");
        let mut plain = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            plain.push_str(part.split_once('m').map_or(part, |(_, text)| text));
        }
        plain.lines().map(str::to_owned).collect()
    }

    /// The call ledger's messages, word for word as they were before the
    /// writer also wrote the event file of recall feedback (#380).
    #[test]
    fn the_call_ledgers_messages_are_pinned() {
        let said = said("says-ledger", &CALL_LEDGER);
        assert_eq!(said.len(), 3, "{said:?}");
        for (line, want) in said.iter().zip([
            "WARN lambo::ledger: lambo serve: the call ledger path could not be opened; every \
             line will be DROPPED and counted in lambo_stats (ledger_dropped_lines). Serving \
             continues — observability never takes down memory. path=",
            "WARN lambo::ledger: ledger: append failed; these lines are DROPPED and counted in \
             lambo_stats (ledger_dropped_lines). Further failures are silent until one write \
             succeeds. Tool calls are unaffected. path=",
            "WARN lambo::ledger: ledger: writer did not drain within the shutdown budget; \
             abandoning it. The lines it still held are counted in ledger_dropped_lines — bounded \
             by the channel capacity plus one batch, and never silent. abandoned=1 dropped=1 \
             written=0",
        ]) {
            assert!(line.contains(want), "{line}\nshould hold\n{want}");
        }
    }

    /// #380: the same three about the event file of recall feedback name that
    /// file and `feedback_dropped_lines`, and never the call ledger's.
    #[test]
    fn the_feedback_files_messages_name_it_and_its_counter() {
        let said = said("says-feedback", &FEEDBACK_EVENTS);
        assert_eq!(said.len(), 3, "{said:?}");
        for line in &said {
            let (_, message) = line.split_once("lambo::ledger: ").expect("the target");
            let message = message.split(" path=").next().unwrap();
            assert!(message.contains("recall feedback event file"), "{line}");
            assert!(message.contains("feedback_dropped_lines"), "{line}");
            assert!(!message.contains("ledger"), "{line}");
        }
        // The two no test can bring about.
        for message in [FEEDBACK_EVENTS.no_thread, FEEDBACK_EVENTS.unserializable] {
            assert!(message.contains("recall feedback event file"), "{message}");
            assert!(message.contains("feedback_dropped_lines"), "{message}");
            assert!(!message.contains("ledger"), "{message}");
        }
    }

    /// **The failure table's first row, actually exercised.** A previous
    /// revision named a test for this and measured the unopenable-path arm
    /// instead: `writer_loop` calls `rx.recv()` first, so a receiver is never
    /// parked by a path it cannot open, and the channel never filled once in
    /// 3072 lines. Creating real backpressure needs the writer held *inside* its
    /// write, which is what the injected [`BatchSink`] is for.
    #[test]
    fn a_full_channel_drops_rather_than_blocking_the_caller() {
        let dir = temp_dir("channel-full");
        let path = dir.join("calls.jsonl");

        // The sink parks on first entry and stays parked until released, so the
        // writer holds exactly one batch and drains nothing.
        let entered = Arc::new(AtomicU64::new(0));
        let released = Arc::new((parking_lot::Mutex::new(false), parking_lot::Condvar::new()));
        let ledger = {
            let entered = Arc::clone(&entered);
            let released = Arc::clone(&released);
            Ledger::open_with_sink(
                &path,
                &CALL_LEDGER,
                Arc::new(move |p: &Path, batch: &[u8]| {
                    entered.fetch_add(1, Ordering::Relaxed);
                    let (lock, cv) = &*released;
                    let mut open = lock.lock();
                    while !*open {
                        cv.wait(&mut open);
                    }
                    // Released: write for real, so the file is still the file.
                    write_batch(p, batch)
                }),
            )
        };

        // One line to get the writer into the sink, where it parks.
        ledger.append(&call_line("lambo_derive", "a", "ok", None, 1, None));
        assert!(
            until(Duration::from_secs(10), || entered.load(Ordering::Relaxed)
                >= 1),
            "the writer must be inside the sink before backpressure can be built"
        );

        // The channel now takes CHANNEL_CAPACITY lines and refuses the rest.
        let overflow = 64u64;
        let burst = CHANNEL_CAPACITY as u64 + overflow;
        let started = Instant::now();
        for _ in 0..burst {
            ledger.append(&call_line("lambo_derive", "a", "ok", None, 1, None));
        }
        let elapsed = started.elapsed();

        assert!(
            ledger.counters().dropped_channel_full() > 0,
            "a full channel must drop: dropped_channel_full={} of a {burst}-line burst",
            ledger.counters().dropped_channel_full()
        );
        assert_eq!(
            ledger.counters().dropped_channel_full(),
            overflow,
            "exactly the lines past the capacity are dropped as backpressure"
        );
        assert_eq!(
            ledger.counters().dropped_write_failed(),
            0,
            "nothing failed to write — this arm is backpressure, not a broken path"
        );
        // `append` returned for every line while the writer was parked. The
        // budget is deliberately loose: the assertion is "did not block", not a
        // throughput measurement.
        assert!(
            elapsed < Duration::from_secs(5),
            "append must not block on a full channel; {burst} appends took {elapsed:?}"
        );

        // I-R2-3: the queue depth is visible while the writer is parked, and it
        // does NOT collapse just because backpressure is also being counted.
        // `accepted - written - write_failed` = the batch in the sink plus the
        // full channel; subtracting the `dropped` total instead would understate
        // it by exactly `overflow`.
        assert_eq!(
            ledger.counters().queued(),
            1 + CHANNEL_CAPACITY as u64,
            "a parked writer's queue depth is the in-flight batch plus the full \
             channel; written={} channel_full={} write_failed={}",
            ledger.counters().written(),
            ledger.counters().dropped_channel_full(),
            ledger.counters().dropped_write_failed()
        );

        // Release and let it drain, so the shutdown path is the normal one.
        {
            let (lock, cv) = &*released;
            *lock.lock() = true;
            cv.notify_all();
        }
        let want = 1 + CHANNEL_CAPACITY as u64;
        assert!(
            until(Duration::from_secs(20), || ledger.counters().written()
                == want),
            "the accepted lines land once the writer is released: written={} of {want}",
            ledger.counters().written()
        );
        assert_eq!(ledger.counters().queued(), 0, "a drained queue reads zero");
        ledger.shutdown();
        assert_eq!(
            ledger.counters().dropped(),
            overflow,
            "the total is the backpressure drops and nothing else"
        );
    }

    /// **I-R1-3.** `Ledger::open` must not perform the ledger's first `open`.
    ///
    /// A FIFO with no reader is the cheapest real path whose `open(2)` blocks
    /// forever, and it stands in for the hung mount that motivates the rule.
    ///
    /// **The property this pins is unchanged; the reason it used to give is
    /// dead** (JE2E-6). It said `serve` calls `Ledger::open` *after* the
    /// single-writer lease is taken, "so an `open` on that path would hold the
    /// lease in a process that never serves". J4 moved the call into the
    /// pre-lease group, so a blocking `open` there holds **no** lease — see
    /// [`Ledger::open`]'s own docs for what it does cost instead.
    ///
    /// The property matters *more* pre-lease, not less: the wedge now happens
    /// before the election and before **any** SIGTERM arming — J6's pre-arm at
    /// the acquire included, since that sits below the election this call is
    /// above — so the shutdown future does not merely go un-polled: it has not
    /// been created, and the signal keeps its default disposition. A `serve` that hangs before it
    /// serves is a failure however its eventual death arrives, and the
    /// guarantee here is the same one it always was: `Ledger::open` performs no
    /// I/O at all.
    ///
    /// Guarded by a timeout rather than asserted structurally, and skipped
    /// rather than failed where `mkfifo` does not exist.
    #[test]
    fn opening_a_ledger_does_not_block_even_when_the_paths_open_blocks() {
        let dir = temp_dir("fifo");
        let path = dir.join("calls.jsonl");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !made {
            // No FIFO available (no `mkfifo`, or a filesystem that refuses one).
            // Nothing to assert; do not fail a platform this claim is not about.
            return;
        }

        let (done_tx, done_rx) = sync_channel::<()>(1);
        let probe = path.clone();
        std::thread::spawn(move || {
            let ledger = Ledger::open(&probe);
            // `open` returned. Appending must also return — the writer is parked
            // in its own `open`, so these are channel-full drops, not blocks.
            for _ in 0..10 {
                ledger.append(&call_line("lambo_stats", "a", "ok", None, 1, None));
            }
            let _ = done_tx.send(());
            // Deliberately leaked: this ledger's writer thread is blocked in
            // `open(2)` on a reader-less FIFO and cannot be joined. It costs one
            // parked thread for the rest of the test binary's life, which is the
            // point — the process still exits.
            std::mem::forget(ledger);
        });

        assert!(
            done_rx.recv_timeout(Duration::from_secs(10)).is_ok(),
            "Ledger::open (and append) must return promptly on a path whose open blocks"
        );
    }

    #[test]
    fn a_stats_line_carries_the_version_and_the_sha() {
        let line = stats_line(json!({"node_count": 3}), Duration::from_secs(90));
        assert_eq!(line["kind"], json!("stats"));
        assert_eq!(line["v"], json!(LINE_VERSION));
        assert_eq!(line["uptime_secs"], json!(90));
        assert_eq!(line["version"], json!(VERSION));
        assert_eq!(
            line["git_sha"],
            json!(GIT_SHA),
            "the sha field is always present, 'unknown' when unset at build time"
        );
        assert_eq!(line["stats"]["node_count"], json!(3));
    }

    #[test]
    fn a_call_line_merges_per_tool_facts_at_the_top_level() {
        let line = call_line(
            "lambo_derive",
            "agent-x",
            "error",
            Some("invalid params"),
            42,
            Some(json!({"created": 0, "matched": 0})),
        );
        assert_eq!(line["outcome"], json!("error"));
        assert_eq!(line["error_kind"], json!("invalid params"));
        assert_eq!(line["duration_us"], json!(42));
        assert_eq!(line["created"], json!(0));
        assert_eq!(line["matched"], json!(0));
    }

    #[test]
    fn appending_after_shutdown_is_counted_not_silent() {
        let dir = temp_dir("post-shutdown");
        let path = dir.join("calls.jsonl");
        let ledger = Ledger::open(&path);
        ledger.append(&call_line("lambo_stats", "a", "ok", None, 1, None));
        ledger.shutdown();
        ledger.shutdown(); // idempotent
        ledger.append(&call_line("lambo_stats", "a", "ok", None, 1, None));
        assert_eq!(ledger.counters().dropped(), 1);
        assert_eq!(
            ledger.counters().dropped_write_failed(),
            1,
            "a post-shutdown append had nowhere to go; that is not backpressure"
        );
        assert_eq!(ledger.counters().dropped_channel_full(), 0);
        assert_eq!(ledger.counters().written(), 1);
    }
    #[test]
    fn j4_line_builders_carry_the_field_head_and_no_aliases() {
        // Startup line: the J4 pre-lease intent record.
        let s = startup_line("sess-1", "agent-a", "stdio");
        assert_eq!(s["kind"], "startup");
        assert_eq!(s["v"], LINE_VERSION);
        assert_eq!(s["session"], "sess-1");
        assert_eq!(s["agent_id"], "agent-a");
        assert_eq!(s["transport"], "stdio");
        assert_eq!(s["state"], "acquiring");

        // Lease line, both sides of one refusal. JE2E-11: the other party is a
        // PROCESS on both refusal events, and it lands under `counterparty` —
        // read from either side as "who was on the other side of this".
        let loser = lease_line("refused", "loser", "sess-1", "agent-b", "agent-a@h#1", None);
        assert_eq!(loser["kind"], "lease");
        assert_eq!(loser["event"], "refused");
        assert_eq!(loser["side"], "loser");
        assert_eq!(loser["counterparty"], "agent-a@h#1");
        let holder = lease_line(
            "refused_takeover",
            "holder",
            "sess-1",
            "agent-a",
            "agent-b@h#2",
            None,
        );
        assert_eq!(holder["event"], "refused_takeover");
        assert_eq!(holder["side"], "holder");
        assert_eq!(holder["counterparty"], "agent-b@h#2");

        // Proxy lines ride the same builder, and their other party is a PATH,
        // so it lands under `dialled`. This is the whole of JE2E-11: one key
        // used to carry both, so `holder:` returned tokens and file paths
        // interchangeably.
        let px = lease_line(
            "proxying",
            "loser",
            "sess-1",
            "agent-c",
            "/run/user/1000/lambo/s-abc.sock",
            None,
        );
        assert_eq!(px["event"], "proxying");
        assert_eq!(px["dialled"], "/run/user/1000/lambo/s-abc.sock");
        let stopped = lease_line(
            "proxying_stopped",
            "loser",
            "sess-1",
            "agent-c",
            "/run/user/1000/lambo/s-abc.sock",
            Some(json!({ "lost": 2, "ended_hang": true })),
        );
        assert_eq!(stopped["event"], "proxying_stopped");
        assert_eq!(stopped["dialled"], "/run/user/1000/lambo/s-abc.sock");
        assert_eq!(stopped["lost"], 2);
        assert_eq!(stopped["ended_hang"], true);

        // No event carries both, and no event carries the ambiguous old key.
        for line in [&loser, &holder, &px, &stopped] {
            assert!(
                line.get("holder").is_none(),
                "the ambiguous key is gone: {line}"
            );
            assert_ne!(
                line.get("counterparty").is_some(),
                line.get("dialled").is_some(),
                "exactly one of the two, chosen by the event: {line}"
            );
        }
        // The fallback labels a process as a process — the safe half of the
        // split, since the failure this ends was labelling a PATH as a holder.
        assert_eq!(party_key("some_future_event"), "counterparty");

        // Completion line carries the metric-2 fact set.
        let c = completion_line(
            "agent-a",
            "r-1",
            "applied",
            Some(json!({ "created_count": 1, "matched_count": 0, "receipt": "r-1" })),
        );
        assert_eq!(c["kind"], "completion");
        assert_eq!(c["state"], "applied");
        assert_eq!(c["created_count"], 1);
        assert_eq!(c["matched_count"], 0);
        // `receipt` lives on the fixed head; a fact must not overwrite it.
        assert_eq!(c["receipt"], "r-1");
    }

    /// #32 decision 15: a handle scoped to a session stamps `session` on every
    /// line it appends that does not already carry one, shares the file and
    /// the counters with the handle it came from, and leaves an unscoped
    /// handle's lines untouched.
    ///
    /// Mutation: drop the insertion in `append`, or overwrite a line's own
    /// `session` → red.
    #[test]
    fn a_session_scoped_handle_stamps_every_line_it_appends() {
        let dir = temp_dir("session-scope");
        let path = dir.join("calls.jsonl");
        let ledger = Ledger::open(&path);
        let scoped = ledger.for_session("sess-a");
        assert_eq!(ledger.session(), None);
        assert_eq!(scoped.session(), Some("sess-a"));
        assert_eq!(scoped.path(), ledger.path());
        assert!(
            Arc::ptr_eq(scoped.counters(), ledger.counters()),
            "one file, one set of counters"
        );

        scoped.append(&call_line("lambo_recall", "agent-a", "ok", None, 7, None));
        scoped.append(&completion_line("agent-a", "r-1", "applied", None));
        scoped.append(&stats_line(
            json!({"node_count": 1}),
            Duration::from_secs(1),
        ));
        // A line that names its own session keeps it.
        scoped.append(&lease_line(
            "refused", "loser", "sess-b", "agent-b", "x", None,
        ));
        // The unscoped handle adds nothing.
        ledger.append(&call_line("lambo_stats", "agent-a", "ok", None, 1, None));
        // A non-object value is passed through untouched rather than dropped.
        scoped.append(&json!("not an object"));

        assert!(
            until(Duration::from_secs(5), || ledger.counters().written() == 6),
            "written {}",
            ledger.counters().written()
        );
        let text = std::fs::read_to_string(&path).expect("read ledger");
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).expect("json"))
            .collect();
        assert_eq!(lines.len(), 6);
        for line in &lines[..3] {
            assert_eq!(line["session"], "sess-a", "{line}");
        }
        assert_eq!(lines[3]["session"], "sess-b", "the line's own session wins");
        assert!(lines[4].get("session").is_none(), "{}", lines[4]);
        assert_eq!(lines[5], json!("not an object"));

        // Re-scoping replaces the scope rather than nesting it.
        let rescoped = scoped.for_session("sess-c");
        assert_eq!(rescoped.session(), Some("sess-c"));

        ledger.shutdown();
        // Shutdown through one handle closes the shared writer for all.
        scoped.append(&call_line("lambo_recall", "agent-a", "ok", None, 1, None));
        assert_eq!(ledger.counters().dropped_write_failed(), 1);
    }

    /// #32 PR 4 review L5: each session's counters count only the lines
    /// appended through handles scoped to it; the file's counters count
    /// every line. Handles scoped to one session share its counters, and a
    /// drop is counted on the session that appended it.
    #[test]
    fn each_session_counts_only_its_own_lines() {
        let dir = temp_dir("per-session");
        let ledger = Ledger::open(dir.join("l.jsonl"));
        let a = ledger.for_session("a");
        let again = ledger.for_session("a");
        let b = ledger.for_session("b");
        assert!(Arc::ptr_eq(a.session_counters(), again.session_counters()));
        assert!(Arc::ptr_eq(ledger.session_counters(), ledger.counters()));
        for i in 0..3 {
            a.append(&json!({"n": i}));
        }
        again.append(&json!({"n": 3}));
        b.append(&json!({"n": 4}));
        ledger.append(&json!({"n": 5}));
        assert!(
            until(Duration::from_secs(5), || ledger.counters().written() == 6),
            "written {}",
            ledger.counters().written()
        );
        assert_eq!(a.session_counters().written(), 4);
        assert_eq!(b.session_counters().written(), 1);
        assert_eq!(a.counters().written(), 6, "a scoped handle's file counters");

        ledger.shutdown();
        b.append(&json!({"n": 6}));
        assert_eq!(b.session_counters().dropped_write_failed(), 1);
        assert_eq!(a.session_counters().dropped(), 0);
        assert_eq!(ledger.counters().dropped_write_failed(), 1);
    }

    /// The stamp is spliced into the serialized bytes (no clone of the line),
    /// so pin the edges: an empty object, and a session id that needs JSON
    /// escaping (`--session` keeps its loose rule). Every other key survives.
    ///
    /// Mutation: always write the comma, or skip escaping → red.
    #[test]
    fn the_spliced_stamp_is_valid_json_at_the_edges() {
        let dir = temp_dir("session-splice");
        let path = dir.join("calls.jsonl");
        let ledger = Ledger::open(&path);
        let odd = "sess \"q\" \\ \u{e9}";
        let scoped = ledger.for_session(odd);
        scoped.append(&json!({}));
        scoped.append(&json!({"a": 1, "nested": {"session": "inner"}, "z": [1, 2]}));
        assert!(
            until(Duration::from_secs(5), || ledger.counters().written() == 2),
            "written {}",
            ledger.counters().written()
        );
        let text = std::fs::read_to_string(&path).expect("read ledger");
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
            .collect();
        assert_eq!(lines[0], json!({"session": odd}));
        assert_eq!(
            lines[1],
            json!({"a": 1, "nested": {"session": "inner"}, "z": [1, 2], "session": odd})
        );
        ledger.shutdown();
    }
}
