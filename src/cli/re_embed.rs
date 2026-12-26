//! `lambo re-embed` — the migration verb: rewrite a session's EVERY concept
//! vector into the configured live embedding space and swap the session's
//! [`EmbeddingContract`] in the same atomic flush.
//!
//! Why this exists: Level B refuses to attach a writer whose stored contract
//! disagrees with the configured embedder, because two model spaces in one
//! session is the corruption it guards against. That refusal is correct for
//! every ordinary attach — and exactly wrong for the one operation that ENDS a
//! mixed-space risk instead of creating one. `re-embed` attaches through
//! `crate::memory::MemoryBuilder::reembed_mode`, embeds every concept
//! content outside any lock, then appends the whole rewrite as one ordered
//! batch via [`crate::graph::Graph::reembed_all`]: every `UpsertNode` first,
//! the trailing `SetEmbedding` last (on a session with no contract the
//! `SetEmbedding` comes first, so the store's first-stamp legacy quarantine
//! runs before the new vectors land, #322). The final flush in
//! `super::close_writer` drains that batch transactionally with the lease
//! token (one store transaction per batch), so the durable session goes
//! old-consistent → new-consistent with no observable window in between —
//! and on a crash mid-migration the old contract and old vectors survive
//! together, which is consistent.
//!
//! This is the migration path; it deliberately REFUSES
//! `--allow-embedding-mismatch`, which relabels vectors without rewriting them.
//!
//! # Image concepts (#22)
//!
//! An image concept's vector (`embedding_source` set) is not a function of
//! its text, so re-embed never embeds its caption:
//!
//! * a full migration **refuses** while any image concept still carries a
//!   vector, because that vector would stay in the old space; with
//!   `--drop-image-vectors` it nulls them in the same batch (keeping each
//!   source, so the concept stays an image concept whose vector is missing)
//!   and reports the count. Re-deriving the same image under the new
//!   embedder restores the vector.
//! * `--missing-only` skips image concepts and reports how many it skipped.
//!
//! # A session already under the live contract (#296)
//!
//! A plain re-embed refuses a session that already carries the live
//! contract: there is nothing to migrate. Two modes act on that state:
//!
//! * `--missing-only` fills the vectors that are missing. It writes vectors
//!   from the live embedder into the session's own space, so it runs the
//!   embedder canary like any writer attach: under `canary = "verify"` a
//!   drift refuses it before it writes.
//! * `--rewrite-same-contract` rewrites every text concept vector in place
//!   ([`crate::graph::Graph::reembed_in_place`]) and keeps the contract. It
//!   is the repair for a canary drift (the same contract name, different
//!   vectors), which is only ever detected on a session in this state.
//!
//! # The canary pin
//!
//! A full rewrite pins the store's canary for the live contract again once
//! the rewrite is durable. The pin is per store and contract, and the
//! store's other sessions under that contract rest on it, so before writing
//! the rewrite reads what the pin says about the live embedder
//! ([`crate::embed::canary::compare_pin`]). A pin it cannot confirm (the
//! live embedder drifted from it, or could not be checked) is replaced only
//! with `--repin-canary`, and the run then says that the other sessions are
//! no longer flagged.
//!
//! That check refuses before anything is written. The pin itself is written
//! after the rewrite, which can take long, and other writers write the same
//! row meanwhile: a writer attach pins it or rewrites its bookkeeping, and
//! another re-embed replaces it. So the pin step (`canary::swap`, #304)
//! reads the row again after the rewrite, judges that row, and replaces it
//! only if it is still the row it judged. A pin the live embedder
//! reproduces, or a row with no usable pin, is replaced. A pin it does not
//! reproduce is replaced with `--repin-canary` (with the same line about the
//! other sessions). Without the flag, such a pin can only have been written
//! during the rewrite (the check above refuses otherwise) and is left in
//! place: the command then exits 1 after its durable rewrite and names the
//! two repairs. Until one of them has run, the session must not be attached
//! with the build that pin was taken from: the canary compares the pin with
//! the live embedder, never with a session's vectors, so it would pass
//! there.
//!
//! # The pin is written before the lease is released (#396)
//!
//! A writer attach reads the pin only once it holds the session's lease. So
//! the order is: embed the concepts, embed the canaries
//! (`canary::prepare`, while the heartbeat still runs), append the rewrite,
//! and close with one step of this command's between the close's final
//! flush and its lease release (`Memory::close_with`). The step runs only
//! when the close's result is `Ok`. It renews the lease, swaps the pin, and
//! refreshes the lease once more. The lease's token rises whenever another
//! writer is granted it, so an answer at the token of this run's attach
//! says that no other writer held the session from the attach to that
//! moment: every later writer of the session reads the pin after the swap.
//! Which pin it reads then is not said: another session's re-embed can
//! replace it again.
//!
//! Once the store has confirmed the rewrite the lease is released, whatever
//! the step did. A close whose last flush failed (also when it landed and
//! only the answer was lost) keeps the lease on purpose, because such a
//! close can be tried again. After it, a release that the store did not
//! take, a crash or a panic, the lease lapses 45 s after its last renewal
//! (`LEASE_TTL`).
//!
//! The second refresh has four other answers, and the pin step's own result
//! is reported beside each (`Report`):
//!
//! * another writer holds the lease (it lapsed during the close: the
//!   heartbeat stops before the flush join and the final flush): exit 1,
//!   naming the holder;
//! * the session was erased meanwhile: exit 1, and nothing is left to
//!   repair in it;
//! * the lease is this run's again at another token, so a writer came and
//!   went, or an operator released the lease by hand: exit 1, with no
//!   holder to name;
//! * the store did not answer: a warning, and the exit status the pin step
//!   gives. If the refresh before the swap had already found the lease
//!   lost, that counts, as one of the cases above. What it found is then
//!   told as seen before: who holds the lease now is not known.
//!
//! A lease the first refresh finds lost does not stop the swap: the rewrite
//! is durable, so the old pin is wrong whoever holds the lease. Canaries
//! that could not be embedded leave nothing to swap; the step then only
//! asks about the lease.
//!
//! Not covered: whatever keeps the swap from landing after the flush leaves
//! the old pin over the new vectors, and the lease is then released or
//! lapses. That is a crash between the flush and the swap, a close that
//! failed although its flush landed (the store's answer was lost), a swap
//! that is refused (the row holds a pin this run may not replace) or fails,
//! and canaries that could not be embedded. All but the crash are reported,
//! each with its repair. Writers of the store's other sessions under the
//! contract hold other leases and read the pin at any time. And under
//! `canary = "warn"` a writer of another build attaches whatever the pin
//! says: with a warning, or with none when a check against that pin passed
//! in the last 10 minutes (`CanaryVerdict::RecentlyVerified`).
//!
//! The step is not bounded: a store that never answers one of its calls
//! hangs the command. That does not keep the lease. The heartbeat has
//! stopped, so the lease lapses 45 s after its last renewal while the command
//! still waits, and another writer can take it.

use std::sync::Arc;

use super::caps::{check_size_cli, require_nonempty, CliError};
use super::{close_writer, close_writer_with, map_writer_err};
use crate::embed::canary::{self, CanaryMode, PreparedPin, Repin, CANARY_MIN_COSINE};
use crate::embed::Embedder;
use crate::memory::{LeaseCheck, Memory};
use crate::resolve::ResolvedBackends;
use crate::store::erase::{is_erased_holder, read_tombstone, Tombstone};
use crate::types::{EmbeddingContract, LamboError, NodeId};

/// Parsed `re-embed` flags.
pub struct Args {
    pub session: String,
    pub agent: String,
    /// Accepted on the wire only so the clap shape mirrors the other writers;
    /// always refused. Re-embed IS the mismatch migration.
    pub allow_embedding_mismatch: bool,
    /// Backfill mode: embed only the concepts that currently have NO vector,
    /// leaving every existing vector and the session contract untouched.
    ///
    /// The default (full migration) refuses to run when the live contract is
    /// already the stored one, which is correct for a migration and useless for
    /// a repair: a session that accumulated NULL vectors inside its own current
    /// space then has no path back to full coverage. That is the state the
    /// dogfood session was found in on 2026-09-01, with 555 of 946 concepts
    /// unembedded and `re-embed` refusing by design.
    pub missing_only: bool,
    /// Full migration only: null the vector of every image concept (#22)
    /// instead of refusing on it. An image vector cannot be recomputed from
    /// its caption; the image concept stays, findable by its caption, until
    /// the image is derived again under the new embedder.
    pub drop_image_vectors: bool,
    /// Full rewrite of a session that already carries the live contract
    /// (#296): re-embed every text concept in place and keep the contract.
    /// The repair for an embedder canary drift. Refused unless the session
    /// carries the live contract and holds a vector; without it, such a
    /// session is refused as before.
    pub rewrite_same_contract: bool,
    /// Full rewrite only (#296): replace the store's canary pin for the live
    /// contract even when the live embedder does not reproduce it (it
    /// drifted, or could not be checked). Without it such a rewrite is
    /// refused before it writes, because the store's other sessions under
    /// that contract rest on the pin.
    pub repin_canary: bool,
    /// The `lambo.toml` given with `--config`, `None` without the flag. The
    /// run reads nothing from it (`backends` is resolved already); the
    /// commands its report names carry the flag, so that they reach the same
    /// store (#396).
    pub config: Option<std::path::PathBuf>,
}

/// Run the re-embed migration for one session.
pub async fn run(backends: ResolvedBackends, args: Args) -> Result<String, CliError> {
    require_nonempty("session", &args.session)?;
    check_size_cli("session", &args.session)?;
    require_nonempty("agent", &args.agent)?;
    check_size_cli("agent", &args.agent)?;
    if args.allow_embedding_mismatch && args.missing_only {
        return Err(CliError::Usage(
            "--missing-only and --allow-embedding-mismatch are contradictory: the backfill \
             writes vectors into the space the session already declares, so there is no \
             mismatch for the override to permit."
                .to_string(),
        ));
    }
    if args.missing_only && args.drop_image_vectors {
        return Err(CliError::Usage(
            "--missing-only and --drop-image-vectors are contradictory: the backfill never \
             touches an existing vector, and it already skips image concepts."
                .to_string(),
        ));
    }
    if args.missing_only && (args.rewrite_same_contract || args.repin_canary) {
        return Err(CliError::Usage(
            "--missing-only fills missing vectors in the session's own space and never pins \
             the canary; --rewrite-same-contract and --repin-canary belong to a full rewrite."
                .to_string(),
        ));
    }
    if args.allow_embedding_mismatch {
        return Err(CliError::Usage(
            "--allow-embedding-mismatch is refused by re-embed: re-embed IS the embedding \
             migration. It attaches past the contract check itself, embeds every concept into \
             the configured live space, and swaps the contract atomically; pairing it with the \
             relabel override (which leaves old-space vectors mislabelled) would be \
             contradictory. Drop the flag."
                .to_string(),
        ));
    }

    // The builder is constructed directly because `open_writer` does not expose
    // `reembed_mode`. Backends pass through UNCHANGED:
    // `allow_embedding_mismatch` stays false (the override field is simply
    // unused here), and `reembed_mode(true)` bypasses the contract check by its
    // own mechanism, never by flipping the override.
    let config = backends.config.clone();
    let canary_mode = backends.embedder_cfg.canary;
    if args.repin_canary && canary_mode == crate::embed::canary::CanaryMode::Off {
        return Err(CliError::Usage(
            "--repin-canary has nothing to replace: with [embedder] canary = \"off\" a \
             re-embed neither checks nor pins the canary, and leaves any pin the store holds \
             as it is. Drop the flag, or turn the canary on."
                .to_string(),
        ));
    }
    // #296: the backfill runs the configured canary like any writer attach;
    // a full rewrite attaches with it off and checks the pin itself below.
    let canary = if args.missing_only {
        backends.canary_options()
    } else {
        crate::embed::canary::CanaryOptions::off()
    };
    let store: std::sync::Arc<dyn crate::store::GraphStore> = Arc::from(backends.store);
    let embedder: std::sync::Arc<dyn Embedder> = Arc::from(backends.embedder);
    let live_contract: EmbeddingContract = backends.embedding.clone();

    let mem = Memory::builder()
        .session(&args.session)
        .agent(&args.agent)
        .config(config)
        .store(store.clone())
        .embedder(embedder.clone())
        .embedding_contract(live_contract.clone())
        .canary(canary)
        .reembed_mode(true)
        .build()
        .await
        .map_err(map_writer_err)?;

    // Snapshot concept ids + contents under the graph READ lock, sorted by id
    // for deterministic embed order, then DROP the lock: the embed calls below
    // are real model inference and must never run under any lock.
    //
    // #22: only TEXT concepts (no `embedding_source`) are embedded from
    // their content. Image concepts are counted, never embedded: one that
    // still carries a vector blocks a full migration unless
    // --drop-image-vectors, and one whose vector is missing is skipped by
    // both modes (re-deriving the image restores it).
    let (concepts, images, total, prior_contract, has_vectors) = {
        let g = mem.graph().read();
        let prior_contract = g.embedding().cloned();
        let has_vectors = g.concepts().any(|c| c.embedding.is_some());
        let mut images = ImageCounts::default();
        let mut snapshot: Vec<(NodeId, String)> = Vec::new();
        for c in g.concepts() {
            match (&c.embedding_source, &c.embedding) {
                (Some(_), Some(_)) => images.with_vector += 1,
                (Some(_), None) => images.without_vector += 1,
                (None, embedding) => {
                    if !args.missing_only || embedding.is_none() {
                        snapshot.push((c.id, c.content.clone()));
                    }
                }
            }
        }
        snapshot.sort_by_key(|(id, _)| id.0);
        (
            snapshot,
            images,
            g.concepts().count(),
            prior_contract,
            has_vectors,
        )
    };

    // Every path below — success or any mid-run abort — funnels into
    // close_writer at the end of this function: a failed migration
    // must release the writer lease immediately, not hold it to TTL.
    //
    // #396: `pin` is the canaries of the live embedder, embedded by
    // `rewrite_all` after the concepts and before it appends anything. Set
    // only by a full rewrite with the canary on.
    let mut pin: Option<Result<PreparedPin, LamboError>> = None;
    let out = if !args.missing_only && images.with_vector > 0 && !args.drop_image_vectors {
        let n = images.with_vector;
        Err(CliError::Runtime(format!(
            "session '{}': {n} image concept{} still carr{} an image vector, which re-embed \
             cannot recompute from a caption: rewriting the session's space would leave \
             {} in the old one. Refused; nothing was written. Rerun with \
             --drop-image-vectors to null them (the image concepts stay, findable by \
             caption, and deriving the same image again under the new embedder restores \
             each vector), or keep the current embedder.",
            args.session,
            if n == 1 { "" } else { "s" },
            if n == 1 { "ies" } else { "y" },
            if n == 1 { "it" } else { "them" },
        )))
    } else if total == 0 {
        Ok(format!(
            "session '{}' has no concepts; nothing to re-embed",
            args.session
        ))
    } else if args.missing_only && prior_contract.is_none() {
        // #322: a backfill fills vectors into the contract the session
        // already has, and never stamps one (`Graph::embed_missing`). Refuse
        // before embedding anything, and name the full re-embed.
        Err(CliError::Runtime(format!(
            "session '{}' has no recorded contract (for example, one written before \
             embedding contracts), and its stored vectors are ignored at load. --missing-only fills \
             vectors into the contract a session already has. Refused; nothing was written. \
             Run `lambo re-embed` without --missing-only to embed every text concept and \
             record the live contract.",
            args.session
        )))
    } else if args.missing_only && concepts.is_empty() {
        Ok(format!(
            "session '{}': every text concept already carries a vector; nothing to \
             backfill{}",
            args.session,
            images.skipped_note()
        ))
    } else if args.missing_only {
        backfill_missing(
            &mem,
            &args.session,
            &args.agent,
            &embedder,
            &live_contract,
            &concepts,
        )
        .await
        .map(|out| out + &images.skipped_note())
    } else if let Some(refusal) =
        contract_refusal(&args, prior_contract.as_ref(), &live_contract, has_vectors)
    {
        Err(refusal)
    } else {
        match repin_guard(
            store.as_ref(),
            embedder.as_ref(),
            &live_contract,
            canary_mode,
            args.repin_canary,
            &args.session,
        )
        .await
        {
            Err(refusal) => Err(refusal),
            Ok(()) => rewrite_all(
                &mem,
                &args.session,
                &args.agent,
                &embedder,
                &live_contract,
                &concepts,
                args.drop_image_vectors,
                args.rewrite_same_contract,
                (canary_mode != CanaryMode::Off).then_some(&mut pin),
            )
            .await
            .map(|out| out + &images.skipped_note()),
        }
    };
    // #176: a full rewrite moved this session into the live space (or
    // rewrote it in place), so the store's canary is pinned again from the
    // live embedder: after the rewrite is durable, never before. A backfill
    // changes no space.
    //
    // #396: and before the lease is released. A writer attach reads the pin
    // only once it holds the session's lease, so the swap is a step of the
    // close, between its final flush and its release, and runs only when the
    // close's result is `Ok` (the rewrite is durable). The close stopped the
    // heartbeat long before, so the step renews the lease, swaps, and asks
    // once more whose the lease is: the same token as at the attach says
    // that no other writer held the session in between.
    //
    // A rewrite that failed has no such step. One whose canaries could not
    // be embedded has no pin to swap, and still asks about the lease: a
    // writer that took it needs stopping before the repair.
    let pin = match pin {
        Some(pin) if out.is_ok() => pin,
        _ => return close_writer(mem, out).await,
    };
    let stepped = std::sync::OnceLock::new();
    let step: crate::memory::BeforeRelease<'_> = {
        let (mem, store, stepped) = (&mem, store.as_ref(), &stepped);
        let replace_unconfirmed = args.repin_canary;
        Box::pin(async move {
            let renewed = mem.refresh_own_lease().await;
            // #304: the pin is read again here, after the rewrite, and
            // replaced only by a swap of that read. `repin_guard` judged the
            // row before anything was written; this judges the row that is
            // replaced, which a writer attach or another re-embed may have
            // written since. A lease the renewal found lost does not stop
            // it: the rewrite is durable, so the old pin is wrong whoever
            // holds the lease. The loss is reported below.
            let swapped = match pin {
                Ok(prepared) => canary::swap(store, &prepared, replace_unconfirmed).await,
                Err(e) => Err(e),
            };
            let confirmed = mem.refresh_own_lease().await;
            let _ = stepped.set((swapped, LeaseVerdict::of(renewed, confirmed)));
        })
    };
    let report = Report {
        args: &args,
        no_vector: concepts.is_empty(),
    };
    let rewritten = match close_writer_with(&mem, out, Some(step)).await {
        Ok(rewritten) => rewritten,
        // The rewrite's own result was `Ok`, so this is the close's error.
        Err(e) => {
            let erased = tokio::time::timeout(
                ERASED_LOOK_TIMEOUT,
                read_tombstone(store.as_ref(), mem.session()),
            )
            .await
                == Ok(Tombstone::Yes);
            return Err(report.close_failed(&e, erased));
        }
    };
    let (swapped, lease) = stepped.into_inner().unwrap_or_else(|| {
        // Not reached: a close that answers `Ok` has run its step.
        let e = "embedder canary: the close did not run the pin step";
        (Err(LamboError::Config(e.to_string())), LeaseVerdict::Kept)
    });
    report.finish(rewritten, swapped, lease)
}

/// How long a full rewrite whose close failed waits for the store to say
/// whether the session was erased. The store may be the reason the close
/// failed, and without an answer the message is the ordinary one.
const ERASED_LOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// #396: whether the re-embed still held its session's lease once the pin
/// step was over, from the two refreshes around the swap.
enum LeaseVerdict {
    /// The refresh after the swap answered the token of the attach.
    Kept,
    /// Another writer held the lease at the last refresh that the store
    /// answered; its holder string.
    LostTo {
        holder: String,
        unanswered: Unanswered,
    },
    /// The session was erased: its lease row is the erasure tombstone.
    Erased,
    /// The lease is this run's again at another token: a writer came and
    /// went, or an operator released the lease by hand
    /// ([`crate::store::lease::OPERATOR_OVERRIDE`]). There is none to name.
    Retaken {
        attached: u64,
        now: u64,
        unanswered: Unanswered,
    },
    /// The store did not answer the refresh after the swap, and the one
    /// before it had not found the lease lost; the store's error.
    Unknown(String),
}

/// The store's error, when the loss was seen by the refresh before the swap
/// and the store did not answer the one after it: then it is not known who
/// holds the lease now.
type Unanswered = Option<String>;

impl LeaseVerdict {
    /// The refresh after the swap decides. Where the store did not answer
    /// it, a loss the refresh before the swap already found still counts:
    /// the token never comes back.
    fn of(renewed: LeaseCheck, confirmed: LeaseCheck) -> Self {
        let (seen, unanswered) = match (confirmed, renewed) {
            (LeaseCheck::Unanswered(e), LeaseCheck::Ours | LeaseCheck::Unanswered(_)) => {
                return Self::Unknown(e);
            }
            (LeaseCheck::Unanswered(e), lost) => (lost, Some(e)),
            (answered, _) => (answered, None),
        };
        match seen {
            LeaseCheck::Ours => Self::Kept,
            // An erased session stays erased, so an older answer counts.
            LeaseCheck::HeldBy(holder) if is_erased_holder(&holder) => Self::Erased,
            LeaseCheck::HeldBy(holder) => Self::LostTo { holder, unanswered },
            LeaseCheck::Retaken { attached, now } => Self::Retaken {
                attached,
                now,
                unanswered,
            },
            LeaseCheck::Unanswered(e) => Self::Unknown(e),
        }
    }
}

/// #396: what a full rewrite says once its close is over.
///
/// The pin and the lease each have an outcome of their own, and every pair
/// of them can happen. So each gets a line that states its own facts, and
/// the repair of the session is named once: by the pin's line when the pin
/// is not the live embedder's, since that repair rewrites the session and so
/// covers what a lost lease may have done to it, and by the lease's line
/// otherwise. An erased session has nothing to repair, and no line names a
/// command for it.
struct Report<'a> {
    args: &'a Args,
    /// The rewrite left the session no vector: it has no text concept, and
    /// its image vectors were dropped, or there were none. Then
    /// `--rewrite-same-contract` refuses it ([`contract_refusal`]), so the
    /// pin is repaired from another session.
    no_vector: bool,
}

impl Report<'_> {
    /// A `lambo re-embed` of this session by this agent, to be pasted into a
    /// shell.
    fn command(&self, flags: &[&str]) -> String {
        self.command_on(&shell_word(&self.args.session), flags)
    }

    /// [`Report::command`] on `session`, one word of a shell or a
    /// placeholder. The `--config` of this run goes with it: without it the
    /// command could reach another store that holds a session of this name.
    fn command_on(&self, session: &str, flags: &[&str]) -> String {
        let flags: String = flags.iter().map(|f| format!("{f} ")).collect();
        let config = match self.args.config.as_deref().map(std::path::Path::to_str) {
            None => String::new(),
            Some(Some(path)) => format!(" --config {}", shell_word(path)),
            Some(None) => " --config <path>".to_string(),
        };
        format!(
            "lambo re-embed {flags}--session {session} --agent {}{config}",
            shell_word(&self.args.agent)
        )
    }

    /// The last line of a report that names a command: what the command
    /// line does not carry.
    fn note(&self, switches_build: bool) -> String {
        let mut note = "note: run each command named above in the same directory and with the \
                        same environment variables as this one. LAMBO_* variables can choose the \
                        store and the embedder too."
            .to_string();
        if switches_build {
            note.push_str(" For the other build, change only the embedder settings.");
        }
        if self
            .args
            .config
            .as_deref()
            .is_some_and(|p| p.to_str().is_none())
        {
            note.push_str(
                " <path> stands for the path this command was given with --config: it is not \
                 valid UTF-8, so it is not printed.",
            );
        }
        note
    }

    /// The repair of the store's pin for a session that holds no vector.
    fn repair_elsewhere(&self) -> String {
        let command = self.command_on(
            "<other session>",
            &["--rewrite-same-contract", "--repin-canary"],
        );
        format!(
            "run `{command}` on another session under this contract that holds a vector. If \
             there is none, attach this one under canary = \"warn\", derive a text concept, and \
             run that command on it"
        )
    }

    /// The run's result after a close that answered `Ok`: the rewrite's own
    /// lines, the pin's line, and the lease's line unless the lease was
    /// kept. A pin that was left in place and a lost lease are failures that
    /// wrote. A pin that could not be written and a store that did not
    /// answer about the lease are warnings.
    fn finish(
        &self,
        rewritten: String,
        pin: Result<Repin, LamboError>,
        lease: LeaseVerdict,
    ) -> Result<String, CliError> {
        let session = &self.args.session;
        let again = self.command(&["--rewrite-same-contract"]);
        let again_and_repin = self.command(&["--rewrite-same-contract", "--repin-canary"]);
        let other_session = self.repair_elsewhere();
        let pinned = matches!(pin, Ok(Repin::Replaced { .. }));
        let mut failed = matches!(pin, Ok(Repin::Kept { .. }));
        let note = self.note(failed && !self.no_vector);

        let erased = matches!(lease, LeaseVerdict::Erased);
        let not_pinned = |kind: &str, fact: String, repair: String| {
            if erased {
                format!("{kind}: {fact}")
            } else {
                format!(
                    "{kind}: the rewrite of session '{session}' is durable, but {fact} {repair}"
                )
            }
        };
        let pin_line = match pin {
            Ok(Repin::Replaced { unconfirmed: false }) => {
                "embedder canary pinned again for the live contract".to_string()
            }
            // The canary is store-wide per contract. A re-pin over a pin the
            // live embedder did not reproduce (--repin-canary; the drift the
            // canary exists for) leaves the store's other sessions under
            // that contract in the pinned embedder's space, and after this
            // pin nothing flags them any more: say so. The line follows the
            // row replaced, not what `repin_guard` saw before the rewrite.
            Ok(Repin::Replaced { unconfirmed: true }) => {
                "embedder canary pinned again for the live contract, replacing a pin the live \
                 embedder did not reproduce (--repin-canary). Any other session in this store \
                 under the same contract still holds vectors from the embedder that pin \
                 recorded, and the canary no longer flags it: re-embed each of them with \
                 --rewrite-same-contract"
                    .to_string()
            }
            // #304: the store's pin is one the live embedder does not
            // reproduce, and it was not when this run checked before writing
            // (that check refuses), so it was written during the rewrite. It
            // was never judged by this run's operator, so it is not
            // replaced. Until it is repaired that other build would pass the
            // canary over this run's vectors: the canary compares the pin
            // with the live embedder, never with a session's vectors.
            Ok(Repin::Kept { min_cosine, worst }) => not_pinned(
                "error",
                format!(
                    "the embedder canary was not pinned again. The store's pin for this contract \
                     is now one the live embedder does not reproduce (canary {worst} has cosine \
                     {min_cosine:.5}, below {CANARY_MIN_COSINE}). That was not so when this \
                     command checked, before it wrote anything, so another build of the model \
                     pinned it meanwhile. That pin was left as it is."
                ),
                if self.no_vector {
                    format!(
                        "After the rewrite the session holds no vector, so there is none to mix. \
                         To keep the other build, make it the configured embedder: there is \
                         nothing to rewrite. To keep this embedder, {other_session}. Then \
                         re-embed the store's other sessions under this contract with \
                         --rewrite-same-contract."
                    )
                } else {
                    format!(
                        "Do not attach session '{session}' with that other build until one of \
                         these two repairs has run: the canary would let it in, and it would mix \
                         its vectors with the ones just written, with nothing flagged. To keep \
                         this embedder, run `{again_and_repin}`, then re-embed the store's other \
                         sessions under this contract with --rewrite-same-contract. To keep the \
                         other build, keep the store, make that build the configured embedder, \
                         and run `{again}`."
                    )
                },
            ),
            // #296: the canaries could not be embedded, or the store failed
            // the swap. #304: or the swap kept being refused, and then
            // another writer changed the row after this run last read it. In
            // none of them is it known here which pin the store holds.
            Err(e) => not_pinned(
                "warning",
                format!("the embedder canary could not be pinned again ({e})."),
                if self.no_vector {
                    format!(
                        "After the rewrite the session holds no vector, so there is none to mix. \
                         Whether the store's pin for this contract is the live embedder's is not \
                         known. If it was taken from another build of the model, a writer with \
                         this embedder is refused under canary = \"verify\". To pin the canary \
                         once the cause above is gone, {other_session}."
                    )
                } else {
                    format!(
                        "Whether the store's pin for this contract is the live embedder's is not \
                         known. If it was taken from another build of the model, that build \
                         passes the canary and would mix its vectors with the ones just written, \
                         and a writer with this embedder is refused under canary = \"verify\". So \
                         do not attach session '{session}' with another build until the canary is \
                         pinned again. Once the cause above is gone, run `{again_and_repin}`, \
                         which rewrites the session's vectors again and pins the canary."
                    )
                },
            ),
        };

        let lost = "this command lost the writer lease";
        let durable = "after the rewrite was durable";
        // Whether the lease is known to be lost, what else is known, and
        // which writer to stop first.
        let (is_lost, fact, stop) = match lease {
            LeaseVerdict::Kept => {
                let said = format!("{rewritten}\n{pin_line}");
                return match (pinned, failed) {
                    (true, _) => Ok(said),
                    (false, false) => Ok(format!("{said}\n{note}")),
                    (false, true) => Err(CliError::Runtime(format!("{said}\n{note}"))),
                };
            }
            LeaseVerdict::Erased => {
                return Err(CliError::Runtime(format!(
                    "{rewritten}\n{pin_line}\nerror: session '{session}' was erased (lambo \
                     erase-session) while this command closed, {durable}. Its vectors are gone \
                     with it, so there is nothing left to repair in this session."
                )));
            }
            LeaseVerdict::LostTo {
                holder,
                unanswered: None,
            } => (
                true,
                format!(
                    "{lost} of session '{session}' while it closed, {durable}: {holder} holds the \
                     lease now."
                ),
                Some("that writer"),
            ),
            LeaseVerdict::LostTo {
                holder,
                unanswered: Some(e),
            } => (
                true,
                format!(
                    "{lost} of session '{session}' while it closed, {durable}: {holder} held it \
                     when the store last answered. The store did not answer when asked again \
                     ({e}), so it is not known who holds the lease now."
                ),
                Some("any other writer of the session"),
            ),
            LeaseVerdict::Retaken {
                attached,
                now,
                unanswered,
            } => {
                let (when, since) = match &unanswered {
                    None => ("now", String::new()),
                    Some(e) => (
                        "when the store last answered",
                        format!(
                            " The store did not answer when asked again ({e}), so another writer \
                             may have taken the lease since."
                        ),
                    ),
                };
                (
                    true,
                    format!(
                        "{lost} of session '{session}' while it closed, {durable}, and then got \
                         it back (lease token {attached} before, {now} {when}). Another writer \
                         took the lease and gave it up again, or it was released by hand, so \
                         there is no holder to name.{since}"
                    ),
                    unanswered.map(|_| "any other writer of the session"),
                )
            }
            LeaseVerdict::Unknown(e) => (
                false,
                format!(
                    "the store did not answer when this command asked whether it still held the \
                     writer lease of session '{session}' ({e}), so another writer may have taken \
                     it."
                ),
                Some("any other writer of the session"),
            ),
        };
        failed |= is_lost;
        let kind = if is_lost { "error" } else { "warning" };
        let risk = "The canary may have let a writer of another build of the model attach in that \
                    time, and such a writer may write its own vectors into the session.";
        let action = if pinned {
            let stop = stop.map_or(String::new(), |who| format!("stop {who} and "));
            let none = if self.no_vector {
                " If that answers that the session holds no vector, there is nothing to repair."
            } else {
                ""
            };
            format!(
                "If every writer of this session runs the same build of the model as this \
                 command, there is nothing to do. Otherwise {stop}run `{again}`, which rewrites \
                 the session's vectors again and pins the canary.{none}"
            )
        } else {
            let stop = stop.map_or(String::new(), |who| format!("Stop {who} first. "));
            if self.no_vector {
                format!(
                    "{stop}After the repair above, also run `{again}`. If that answers that the \
                     session holds no vector, there is nothing more to repair."
                )
            } else {
                format!(
                    "{stop}The repair above covers this too: it rewrites the session's vectors \
                     again."
                )
            }
        };
        let said = format!("{rewritten}\n{pin_line}\n{kind}: {fact} {risk} {action}\n{note}");
        if failed {
            Err(CliError::Runtime(said))
        } else {
            Ok(said)
        }
    }

    /// The run's result after a close that failed, `close` being its error.
    /// The flush that carried the rewrite may have landed all the same (the
    /// store committed it and the answer was lost), so the session is under
    /// the old contract or under the live one, and the command to run
    /// depends on which. The first one named answers that question: over a
    /// rewrite that did not land it is right, and over one that did it is
    /// refused before it writes, by [`contract_refusal`].
    fn close_failed(&self, close: &CliError, erased: bool) -> CliError {
        let session = &self.args.session;
        if erased {
            return CliError::Runtime(format!(
                "session '{session}' was erased (lambo erase-session) while this command ran. The \
                 embedder canary was not pinned again. There is nothing left to repair in this \
                 session."
            ));
        }
        let in_place = self.args.rewrite_same_contract;
        let mut flags = Vec::new();
        if self.args.repin_canary {
            flags.push("--repin-canary");
        }
        if self.args.drop_image_vectors {
            flags.push("--drop-image-vectors");
        }
        let same_contract: Vec<&str> = ["--rewrite-same-contract"]
            .into_iter()
            .chain(flags.iter().copied())
            .collect();
        let same = self.command(if in_place { &same_contract } else { &flags });
        let landed = if in_place {
            "holds no vector"
        } else {
            "already carries the live contract"
        };
        let then = if self.no_vector {
            format!(
                " If that answers that the session {landed}, the rewrite did reach the store and \
                 left no vector to rewrite: to pin the canary, {}.",
                self.repair_elsewhere()
            )
        } else if in_place {
            String::new()
        } else {
            format!(
                " If that answers that the session {landed}, the rewrite did reach the store: run \
                 `{}` instead.",
                self.command(&same_contract)
            )
        };
        CliError::Runtime(format!(
            "{close}\nerror: it is not known whether the rewrite of session '{session}' reached \
             the store, and the embedder canary was not pinned again. Do not attach the session \
             with another build of the model before this is repaired. Stop any other writer of \
             the session, wait {} seconds for this command's own writer lease to run out, and run \
             the same command again: `{same}`.{then}\n{}",
            crate::store::lease::LEASE_TTL.as_secs(),
            self.note(false)
        ))
    }
}

/// `word` as one word of a POSIX shell: as it is when no character in it
/// means anything to a shell, else in single quotes.
fn shell_word(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:@%+=,".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// #296: the full rewrite's contract precondition, checked before anything
/// is embedded or written. `--rewrite-same-contract` needs a session already
/// under the live contract that holds a vector; without it, a session
/// already under the live contract is refused, as `Graph::reembed_all`
/// refuses it, but here, naming the two modes that act on that state.
fn contract_refusal(
    args: &Args,
    prior: Option<&EmbeddingContract>,
    live: &EmbeddingContract,
    has_vectors: bool,
) -> Option<CliError> {
    let describe = |c: &EmbeddingContract| {
        format!(
            "kind={} model={} dim={}",
            c.kind,
            c.model.as_deref().unwrap_or("<unset>"),
            c.dim
        )
    };
    let session = &args.session;
    let under_live = prior == Some(live);
    let message = if args.rewrite_same_contract && !under_live {
        format!(
            "session '{session}': --rewrite-same-contract rewrites a session that already \
             carries the live contract ({}), and this one carries {}: re-embedding it into the \
             live contract is a migration. Refused; nothing was written. Drop the flag.",
            describe(live),
            prior.map_or_else(|| "no recorded contract".to_string(), describe),
        )
    } else if args.rewrite_same_contract && !has_vectors {
        format!(
            "session '{session}' carries the live contract but holds no vector, so there is \
             nothing to rewrite in place. Refused; nothing was written. Fill its missing \
             vectors with --missing-only."
        )
    } else if !args.rewrite_same_contract && under_live {
        format!(
            "session '{session}' already carries the live contract ({}), so there is nothing to \
             migrate. Refused; nothing was written. To fill missing vectors, run with \
             --missing-only; to rewrite every vector in place (the repair for an embedder \
             canary drift), run with --rewrite-same-contract.",
            describe(live),
        )
    } else {
        return None;
    };
    Some(CliError::Runtime(message))
}

/// #296: before a full rewrite writes anything, read what the store's canary
/// pin for the live contract says about the live embedder. The rewrite pins
/// the canary again afterwards, and the store's other sessions under that
/// contract rest on the pin, so a pin the live embedder does not reproduce
/// (it drifted, or could not be checked) is replaced only with
/// `--repin-canary`. This is the check that refuses before anything is
/// written. It does not decide what the re-pin replaces: the row may change
/// during the rewrite, so the pin step (`canary::swap`) reads and judges it
/// again (#304).
async fn repin_guard(
    store: &dyn crate::store::GraphStore,
    embedder: &dyn Embedder,
    live: &EmbeddingContract,
    mode: crate::embed::canary::CanaryMode,
    repin: bool,
    session: &str,
) -> Result<(), CliError> {
    use crate::embed::canary::{self, CanaryMode, CanaryVerdict};
    if mode == CanaryMode::Off {
        return Ok(());
    }
    let contract = format!(
        "kind={} model={} dim={}",
        live.kind,
        live.model.as_deref().unwrap_or("<unset>"),
        live.dim
    );
    let why = match canary::compare_pin(store, embedder, live)
        .await
        .map_err(CliError::from)?
    {
        Some(CanaryVerdict::Drifted { min_cosine, worst }) => format!(
            "the live embedder no longer reproduces that pin (canary {worst} has cosine \
             {min_cosine:.5}, below {})",
            canary::CANARY_MIN_COSINE
        ),
        // The check could not run (the embedder errored, timed out, or
        // answered the wrong width or too few vectors). That is usually
        // transient, so the advice is to retry; the opt-in is only for an
        // operator who knows the pin is another build's.
        Some(CanaryVerdict::Unverified(reason)) => {
            if repin {
                return Ok(());
            }
            return Err(CliError::Runtime(format!(
                "session '{session}': the store holds an embedder canary pin for {contract}, \
                 which this re-embed pins again after its rewrite, but the check of the live \
                 embedder against that pin could not run ({reason}). Refused; nothing was \
                 written. Retry once the embedder answers. Pass --repin-canary only to replace \
                 that pin deliberately, knowing it was taken from another build of the model: \
                 the store's other sessions under that contract keep vectors from that build, \
                 and after the re-pin the canary would no longer flag them."
            )));
        }
        // No usable pin, or one the live embedder reproduces: the re-pin
        // takes nothing from any other session. `compare_pin` returns no
        // other verdict.
        None
        | Some(
            CanaryVerdict::Verified { .. }
            | CanaryVerdict::Off
            | CanaryVerdict::Pinned
            | CanaryVerdict::RecentlyVerified,
        ) => return Ok(()),
    };
    if repin {
        return Ok(());
    }
    Err(CliError::Runtime(format!(
        "session '{session}': this re-embed would pin the embedder canary again for \
         {contract}, replacing the store's pin for that contract, and {why}. Any other session \
         in this store under that contract holds vectors from the pinned embedder, and after \
         the re-pin the canary would no longer flag it. Refused; nothing was written. Rerun \
         with --repin-canary to replace the pin anyway (then re-embed each of those sessions \
         with --rewrite-same-contract), or restore the embedder the pin was taken from."
    )))
}

/// The image concepts (#22) a re-embed found, which it never embeds.
#[derive(Default)]
struct ImageCounts {
    /// Image concepts that carry a vector.
    with_vector: usize,
    /// Image concepts whose vector is missing (quarantined or dropped).
    without_vector: usize,
}

impl ImageCounts {
    /// The report line for the image concepts left without a vector, or
    /// nothing when there are none.
    fn skipped_note(&self) -> String {
        match self.without_vector {
            0 => String::new(),
            n => format!(
                "\nskipped {n} image concept(s) whose vector is missing: an image vector is \
                 never recomputed from a caption; derive the image again to restore it"
            ),
        }
    }
}

/// The backfill body: embed only the concepts handed in (already filtered to
/// those with no vector) and append them through [`Graph::embed_missing`](crate::graph::Graph::embed_missing),
/// which leaves the session contract exactly as it found it.
///
/// Same all-or-nothing discipline as [`rewrite_all`]: every embed happens
/// before any mutation, so an embedder failure part-way leaves the graph
/// untouched rather than half-backfilled, and `close_writer` still releases
/// the lease on that path.
async fn backfill_missing(
    mem: &Memory,
    session: &str,
    agent: &str,
    embedder: &Arc<dyn Embedder>,
    live_contract: &EmbeddingContract,
    missing: &[(NodeId, String)],
) -> Result<String, CliError> {
    let mut updates: Vec<(NodeId, Vec<f32>)> = Vec::with_capacity(missing.len());
    for (id, content) in missing {
        let vector = embedder.embed(content).await.map_err(|e| {
            CliError::Runtime(format!(
                "backfill aborted BEFORE mutating the graph: embedding concept {id} \
                 ({content:?}) failed: {e}"
            ))
        })?;
        updates.push((*id, vector));
    }

    debug_assert_eq!(mem.session().as_str(), session);
    let (filled, total, after) = {
        let mut g = mem.graph().write();
        let total = g.concepts().count();
        let filled = g
            .embed_missing(updates, live_contract)
            .map_err(CliError::from)?;
        let after = g.concepts().filter(|c| c.embedding.is_some()).count();
        (filled, total, after)
    };

    Ok(format!(
        "backfilled session '{session}' as agent '{agent}': {filled} concept(s) that had no \
         vector embedded into the session's existing space\n\
         coverage: embedded {}/{total} -> {after}/{total}\n\
         contract unchanged: kind={} model={} dim={}\n\
         existing vectors were not touched; this is a repair, not a migration",
        after - filled,
        live_contract.kind,
        live_contract.model.as_deref().unwrap_or("<unset>"),
        live_contract.dim,
    ))
}

/// The all-or-nothing rewrite body: embed EVERY concept BEFORE mutating the
/// graph. Any embed failure aborts here — no mutation appended, no partial
/// rewrite, no mixed-space state — and the caller's `close_writer` still
/// releases the lease on this error path. `in_place`
/// (`--rewrite-same-contract`, #296) keeps the contract
/// ([`crate::graph::Graph::reembed_in_place`]). With `pin`, the canaries are
/// embedded too, after the concepts and before the append, and left there
/// for the caller's pin step (#396).
#[allow(clippy::too_many_arguments)]
async fn rewrite_all(
    mem: &Memory,
    session: &str,
    agent: &str,
    embedder: &Arc<dyn Embedder>,
    live_contract: &EmbeddingContract,
    concepts: &[(NodeId, String)],
    drop_image_vectors: bool,
    in_place: bool,
    pin: Option<&mut Option<Result<PreparedPin, LamboError>>>,
) -> Result<String, CliError> {
    let mut updates: Vec<(NodeId, Vec<f32>)> = Vec::with_capacity(concepts.len());
    for (id, content) in concepts {
        let vector = embedder.embed(content).await.map_err(|e| {
            CliError::Runtime(format!(
                "re-embed aborted BEFORE mutating the graph: embedding concept {id} \
                 ({content:?}) failed: {e}"
            ))
        })?;
        updates.push((*id, vector));
    }

    // #396: the canaries are embedded here, after the concepts and before
    // anything is appended, while the lease heartbeat still runs: they can
    // take up to `CANARY_EMBED_TIMEOUT`, longer than the lease lasts once
    // the close has stopped the heartbeat. A failure does not stop the
    // rewrite (#296): the caller then pins nothing and says so.
    if let Some(pin) = pin {
        *pin = Some(canary::prepare(embedder.as_ref(), live_contract).await);
    }

    // Under the graph WRITE lock: capture before-coverage, append the whole
    // ordered batch, capture after-coverage. Deliberately NO manual drain:
    // the close's final flush drains this exact log (UpsertNodes then
    // SetEmbedding, or on a session with no contract SetEmbedding then
    // UpsertNodes, #322) and flushes it as one store transaction that the
    // lease token fences. The lease is released later, by a separate store
    // call, after the pin step (#396). The write lock makes the
    // append sequence atomic against the flush task's drain_log, so no
    // partial batch can ever be flushed between the two coverages.
    let rewritten = concepts.len();
    debug_assert_eq!(mem.session().as_str(), session);
    let (before, after, total, dropped) = {
        let mut g = mem.graph().write();
        let total = g.concepts().count();
        let before = g.concepts().filter(|c| c.embedding.is_some()).count();
        let dropped = match (in_place, drop_image_vectors) {
            (false, true) => g
                .reembed_all_dropping_image_vectors(updates, live_contract.clone())
                .map_err(CliError::from)?,
            (false, false) => {
                g.reembed_all(updates, live_contract.clone())
                    .map_err(CliError::from)?;
                0
            }
            (true, true) => g
                .reembed_in_place_dropping_image_vectors(updates, live_contract)
                .map_err(CliError::from)?,
            (true, false) => {
                g.reembed_in_place(updates, live_contract)
                    .map_err(CliError::from)?;
                0
            }
        };
        let after = g.concepts().filter(|c| c.embedding.is_some()).count();
        (before, after, total, dropped)
    };
    let dropped_line = if drop_image_vectors {
        format!(
            "\ndropped {dropped} image vector(s) (--drop-image-vectors): those image concepts \
             keep their caption and source; derive each image again to restore its vector"
        )
    } else {
        String::new()
    };

    let (contract_line, flush_line) = if in_place {
        (
            "contract unchanged (rewritten in place)",
            "the vector rewrite flushes as ONE transaction, fenced by this writer's lease token",
        )
    } else {
        (
            "contract now",
            "the vector rewrite and contract swap flush as ONE transaction, fenced by this \
             writer's lease token",
        )
    };
    Ok(format!(
        "re-embedded session '{session}' as agent '{agent}': {rewritten} concept(s) rewritten \
         into the live space\n\
         coverage: embedded {before}/{total} -> {after}/{total}\n\
         {contract_line}: kind={} model={} dim={}\n\
         {flush_line}{dropped_line}",
        live_contract.kind,
        live_contract.model.as_deref().unwrap_or("<unset>"),
        live_contract.dim,
    ))
}

/// Test seeding shared by the store tests below: no store or embedder
/// feature, so the Postgres live test (`--no-default-features --features
/// store-postgres`) uses it too. Compiled only with one of its users, so a
/// build with neither (`--no-default-features --features store-sqlite`) has no
/// dead code under `-D warnings`.
#[cfg(all(
    test,
    any(
        all(feature = "store-memory", feature = "embed-fixture"),
        feature = "store-postgres"
    )
))]
mod seed {
    use std::time::Duration;

    use crate::store::{
        lease::{LeaseHolder, LeaseOutcome},
        GraphStore,
    };
    use crate::types::{
        AgentId, CanonizationStatus, Concept, ConceptType, EmbeddingContract, Interaction,
        Mutation, MutationBatch, NodeId, SessionId,
    };

    /// Plant the damage shape `re-embed` repairs directly in the durable store
    /// under `contract`: one interaction, two concepts, "user schema" WITH a
    /// `dim`-wide vector and "auth middleware" with a NULL embedding (the
    /// row an interrupted or degraded writer leaves behind). With no
    /// contract it is a pre-contract (legacy) session (#322): the vectored
    /// concept's row keeps a vector no contract describes. `source` and
    /// `unvectored` are the two concepts' `embedding_source` (#22).
    pub(super) async fn seed_session<S: GraphStore + ?Sized>(
        store: &S,
        session: &str,
        dim: usize,
        contract: Option<EmbeddingContract>,
        source: Option<crate::types::EmbeddingSource>,
        unvectored: Option<crate::types::EmbeddingSource>,
    ) {
        let sid = SessionId::from(session);
        let seeder = LeaseHolder::for_this_process(&AgentId::from("seeder"));
        let LeaseOutcome::Acquired(info) = store
            .acquire_lease(&sid, &seeder, Duration::from_secs(30))
            .await
            .unwrap()
        else {
            panic!("test setup must acquire the seed lease");
        };
        let ts = crate::time::Timestamp::now();
        let i1 = NodeId::new();
        let concept =
            |id: NodeId,
             content: &str,
             emb: Option<Vec<f32>>,
             embedding_source: Option<crate::types::EmbeddingSource>| {
                Mutation::UpsertNode {
                    node: crate::types::Node::Concept(Concept {
                        id,
                        session_id: sid.clone(),
                        content: content.into(),
                        canonical_key: content.to_lowercase(),
                        concept_type: ConceptType::Entity,
                        origin_interaction: i1,
                        origin_agent: AgentId::from("seeder"),
                        created_at: ts,
                        access_count: 0,
                        last_accessed: None,
                        gc_survived: 0,
                        canonization_status: CanonizationStatus::None,
                        blast_radius: None,
                        last_demotion_time: None,
                        embedding: emb,
                        human_confirmed: 0,
                        embedding_source,
                        chunk_group_id: None,
                    }),
                }
            };
        let c1 = NodeId::new();
        let c2 = NodeId::new();
        let derives_edge = |target: NodeId| Mutation::UpsertEdge {
            edge: crate::types::Edge {
                event_time: None,
                id: NodeId::new(),
                session_id: sid.clone(),
                source: i1,
                target,
                edge_type: crate::types::EdgeType::Derives,
                weight: 1.0,
                reinforcements: 1,
                created_at: ts,
                last_reinforced: ts,
            },
        };
        // Contract FIRST: the store treats a contract stamped over already
        // stored vectors as a legacy upgrade and strips them (untrusted
        // provenance) — which would manufacture damage instead of modeling it.
        let set_contract = contract.map(|embedding| Mutation::SetEmbedding {
            session_id: sid.clone(),
            embedding: Some(embedding),
        });
        let interaction = Mutation::UpsertNode {
            node: crate::types::Node::Interaction(Interaction {
                event_time: None,
                id: i1,
                session_id: sid.clone(),
                agent_id: AgentId::from("seeder"),
                prompt_text: Some("seed".into()),
                previous_id: None,
                created_at: ts,
            }),
        };
        let batch = MutationBatch {
            mutation_epoch: 0,
            gc_mark: Default::default(),
            mutations: [interaction]
                .into_iter()
                .chain(set_contract)
                .chain([
                    concept(c1, "user schema", Some(vec![0.25_f32; dim]), source),
                    derives_edge(c1),
                    concept(c2, "auth middleware", None, unvectored),
                    derives_edge(c2),
                ])
                .collect(),
        };
        store.flush(&batch, Some(info.token)).await.unwrap();
        store.release_lease(&sid, &seeder).await.unwrap();
    }

    /// The raw durable session, read straight from the store (no load
    /// quarantine): its contract, and each concept's content and vector,
    /// sorted by content.
    pub(super) async fn raw_session<S: GraphStore + ?Sized>(
        store: &S,
        session: &str,
    ) -> (Option<EmbeddingContract>, Vec<(String, Option<Vec<f32>>)>) {
        let snap = store.load_session(&SessionId::from(session)).await.unwrap();
        let mut concepts: Vec<_> = snap
            .concepts
            .iter()
            .map(|c| (c.content.clone(), c.embedding.clone()))
            .collect();
        concepts.sort_by(|a, b| a.0.cmp(&b.0));
        (snap.embedding, concepts)
    }

    /// Whether a new writer can take `session`'s lease now. The probe
    /// releases what it took, so a test can go on writing.
    pub(super) async fn lease_is_free<S: GraphStore + ?Sized>(store: &S, session: &str) -> bool {
        let probe = LeaseHolder::for_this_process(&AgentId::from("probe"));
        let sid = SessionId::from(session);
        let free = matches!(
            store
                .acquire_lease(&sid, &probe, Duration::from_secs(5))
                .await
                .unwrap(),
            LeaseOutcome::Acquired(_)
        );
        if free {
            store.release_lease(&sid, &probe).await.unwrap();
        }
        free
    }
}

#[cfg(all(test, feature = "store-memory", feature = "embed-fixture"))]
mod tests {
    use super::*;
    use crate::store::{
        lease::{LeaseHolder, LeaseOutcome},
        GraphStore,
    };
    use crate::types::{AgentId, GraphSnapshot, MutationBatch, NodeId, SessionId, StoreError};
    use crate::{embed::FixtureEmbedder, MemoryStore};
    use crate::{
        embed::{EmbedderConfig, EmbedderKind},
        store::{StoreConfig, StoreKind},
    };
    use std::time::Duration;

    const SESSION: &str = "k2-reembed";
    const AGENT: &str = "operator";

    /// `Arc<S>` as a `GraphStore` so the seeded store is shared by identity
    /// between the seed phase and the verb under test (the same
    /// two-processes-one-file shape the sibling CLI tests model).
    ///
    /// The second field makes every conditional `store_meta` write lose
    /// (#304: a pin row that keeps changing under its writer). The third is
    /// what happens around the pin step, and what the step was seen to do
    /// (#396, [`Stage`]).
    struct ArcStore<S>(Arc<S>, bool, Option<Arc<Stage>>);

    /// Something that happens to the store just before one call of the pin
    /// step reaches it (#396).
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    enum Meanwhile {
        #[default]
        Nothing,
        /// The re-embed's lease has lapsed and [`other_writer`] has taken it.
        Taken,
        /// As [`Meanwhile::Taken`], and that writer has released it again.
        TakenAndReleased,
        /// The re-embed's lease has lapsed, a writer took it and released it
        /// again, and [`other_writer`] has taken it since.
        TakenTwice,
        /// An operator released the re-embed's lease by hand
        /// (`OPERATOR_OVERRIDE`), and no other writer attached.
        ReleasedByHand,
        /// The session was erased.
        Erased,
        /// The store does not answer this call.
        StoreErrs,
    }

    /// The writer that takes a lapsed lease in these tests.
    fn other_writer() -> LeaseHolder {
        LeaseHolder {
            agent: AgentId::from("another-build"),
            pid: 4242,
            host: "elsewhere".into(),
            endpoint: None,
        }
    }

    /// A script for the store calls of the pin step, and a record of them
    /// (#396). The step's calls are a refresh of the lease (the renewal),
    /// the pin write, and a second refresh (the confirm); no test here runs
    /// long enough for a heartbeat, so these are the only refreshes.
    #[derive(Default)]
    struct Stage {
        before_renewal: Meanwhile,
        before_pin_write: Meanwhile,
        before_confirm: Meanwhile,
        /// Before the first flush.
        before_flush: Meanwhile,
        /// Every flush through the double fails.
        flush_fails: bool,
        /// Every flush lands, and the store's answer to it is lost.
        flush_answer_lost: bool,
        /// The holder the re-embed acquired with.
        holder: std::sync::Mutex<Option<LeaseHolder>>,
        flushes: std::sync::atomic::AtomicUsize,
        refreshes: std::sync::atomic::AtomicUsize,
        pin_writes: std::sync::atomic::AtomicUsize,
        /// Set once a flush that carries the session's contract has landed:
        /// the rewrite is durable.
        durable: Arc<std::sync::atomic::AtomicBool>,
        /// At the first pin write: whether another writer's acquire was
        /// refused, and the contract kind the stored session carried.
        at_pin_write: std::sync::Mutex<Option<(bool, Option<String>)>>,
    }

    impl<S: GraphStore + 'static> ArcStore<S> {
        /// Put the store in the state `what` describes. A lapsed lease that
        /// another writer took leaves the row that a release followed by
        /// that writer's acquire leaves: its holder, at the next token.
        async fn meanwhile(&self, what: Meanwhile) -> Result<(), StoreError> {
            let Some(stage) = &self.2 else { return Ok(()) };
            let session = SessionId::from(SESSION);
            match what {
                Meanwhile::Nothing => Ok(()),
                Meanwhile::StoreErrs => Err(StoreError::Backend("the store is away".into())),
                Meanwhile::ReleasedByHand => {
                    let holder = stage.holder.lock().unwrap().clone().expect("attached");
                    self.0.release_lease(&session, &holder).await
                }
                Meanwhile::Erased => {
                    let holder = stage.holder.lock().unwrap().clone().expect("attached");
                    let erased = self.0.erase_session(&session, &holder).await?;
                    assert!(
                        matches!(erased, crate::store::erase::EraseOutcome::Erased(_)),
                        "test setup: {erased:?}"
                    );
                    Ok(())
                }
                Meanwhile::Taken | Meanwhile::TakenAndReleased | Meanwhile::TakenTwice => {
                    let holder = stage.holder.lock().unwrap().clone().expect("attached");
                    self.0.release_lease(&session, &holder).await?;
                    let other = other_writer();
                    if what == Meanwhile::TakenTwice {
                        let first = LeaseHolder {
                            agent: AgentId::from("came-and-went"),
                            ..other_writer()
                        };
                        let ttl = Duration::from_secs(30);
                        self.0.acquire_lease(&session, &first, ttl).await?;
                        self.0.release_lease(&session, &first).await?;
                    }
                    let taken = self
                        .0
                        .acquire_lease(&session, &other, Duration::from_secs(30))
                        .await?;
                    assert!(taken.is_acquired(), "test setup: {taken:?}");
                    if what == Meanwhile::TakenAndReleased {
                        self.0.release_lease(&session, &other).await?;
                    }
                    Ok(())
                }
            }
        }
    }

    #[async_trait::async_trait]
    impl<S: GraphStore + 'static> GraphStore for ArcStore<S> {
        async fn init_schema(&self) -> Result<(), StoreError> {
            self.0.init_schema().await
        }
        fn capabilities(&self) -> crate::store::Capabilities {
            self.0.capabilities()
        }
        fn vector_dimensions(&self) -> Option<usize> {
            self.0.vector_dimensions()
        }
        async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
            let Some(stage) = &self.2 else {
                return self.0.flush(batch, token).await;
            };
            let nth = stage
                .flushes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if nth == 0 {
                self.meanwhile(stage.before_flush).await?;
            }
            if stage.flush_fails {
                return Err(StoreError::Backend("the flush is refused".into()));
            }
            self.0.flush(batch, token).await?;
            if stage.flush_answer_lost {
                return Err(StoreError::Backend(
                    "connection lost during the commit".into(),
                ));
            }
            if batch
                .mutations
                .iter()
                .any(|m| matches!(m, crate::types::Mutation::SetEmbedding { .. }))
            {
                stage
                    .durable
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(())
        }
        async fn load_session(&self, session: &SessionId) -> Result<GraphSnapshot, StoreError> {
            self.0.load_session(session).await
        }
        async fn keyword_candidates(
            &self,
            session: &SessionId,
            tokens: &[String],
            limit: usize,
        ) -> Result<Vec<crate::types::Scored<NodeId>>, StoreError> {
            self.0.keyword_candidates(session, tokens, limit).await
        }
        async fn blast_radius(
            &self,
            session: &SessionId,
            node: NodeId,
            min_edge_age: Duration,
            now: crate::time::Timestamp,
        ) -> Result<u64, StoreError> {
            self.0.blast_radius(session, node, min_edge_age, now).await
        }
        async fn interaction_span(
            &self,
            session: &SessionId,
            node: NodeId,
            min_age: Duration,
            now: crate::time::Timestamp,
        ) -> Result<crate::types::InteractionSpan, StoreError> {
            self.0.interaction_span(session, node, min_age, now).await
        }
        async fn interaction_span_with_window(
            &self,
            session: &SessionId,
            node: NodeId,
            min_age: Duration,
            now: crate::time::Timestamp,
            window: Duration,
        ) -> Result<crate::types::InteractionSpan, StoreError> {
            self.0
                .interaction_span_with_window(session, node, min_age, now, window)
                .await
        }
        async fn acquire_lease(
            &self,
            session: &SessionId,
            holder: &LeaseHolder,
            ttl: Duration,
        ) -> Result<LeaseOutcome, StoreError> {
            if let Some(stage) = &self.2 {
                *stage.holder.lock().unwrap() = Some(holder.clone());
            }
            self.0.acquire_lease(session, holder, ttl).await
        }
        async fn refresh_lease(
            &self,
            session: &SessionId,
            holder: &LeaseHolder,
            ttl: Duration,
        ) -> Result<LeaseOutcome, StoreError> {
            if let Some(stage) = &self.2 {
                let nth = stage
                    .refreshes
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.meanwhile(match nth {
                    0 => stage.before_renewal,
                    1 => stage.before_confirm,
                    _ => Meanwhile::Nothing,
                })
                .await?;
            }
            self.0.refresh_lease(session, holder, ttl).await
        }
        async fn release_lease(
            &self,
            session: &SessionId,
            holder: &LeaseHolder,
        ) -> Result<(), StoreError> {
            self.0.release_lease(session, holder).await
        }
        async fn read_lease(
            &self,
            session: &SessionId,
        ) -> Result<Option<crate::store::lease::LeaseInfo>, StoreError> {
            self.0.read_lease(session).await
        }
        async fn vector_candidates(
            &self,
            session: &SessionId,
            embedding: &[f32],
            limit: usize,
        ) -> Result<Vec<crate::types::Scored<NodeId>>, StoreError> {
            self.0.vector_candidates(session, embedding, limit).await
        }
        async fn record_canonization(
            &self,
            event: &crate::types::CanonizationEvent,
            token: Option<u64>,
        ) -> Result<(), StoreError> {
            self.0.record_canonization(event, token).await
        }
        // #176/#296: the canary pin lives in `store_meta`; without these the
        // double would read every pin as absent.
        async fn read_store_meta(&self, key: &str) -> Result<Option<String>, StoreError> {
            self.0.read_store_meta(key).await
        }
        async fn write_store_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
            self.0.write_store_meta(key, value).await
        }
        async fn write_store_meta_if_absent(
            &self,
            key: &str,
            value: &str,
        ) -> Result<bool, StoreError> {
            self.0.write_store_meta_if_absent(key, value).await
        }
        async fn write_store_meta_if_unchanged(
            &self,
            key: &str,
            expected: Option<&str>,
            value: &str,
        ) -> Result<bool, StoreError> {
            if self.1 {
                return Ok(false);
            }
            if let Some(stage) = &self.2 {
                let first = stage
                    .pin_writes
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    == 0;
                if first {
                    let session = SessionId::from(SESSION);
                    let probe = LeaseHolder::for_this_process(&AgentId::from("probe"));
                    let refused = match self
                        .0
                        .acquire_lease(&session, &probe, Duration::from_secs(5))
                        .await?
                    {
                        LeaseOutcome::Held { .. } => true,
                        LeaseOutcome::Acquired(_) => {
                            self.0.release_lease(&session, &probe).await?;
                            false
                        }
                    };
                    // `None` once the session was erased.
                    let stored = self.0.load_session(&session).await.ok();
                    let contract = stored.and_then(|s| s.embedding).map(|c| c.kind);
                    *stage.at_pin_write.lock().unwrap() = Some((refused, contract));
                    self.meanwhile(stage.before_pin_write).await?;
                }
            }
            self.0
                .write_store_meta_if_unchanged(key, expected, value)
                .await
        }
    }

    fn backends_on<S: GraphStore + 'static>(
        store: Arc<S>,
        kind: &str,
        model: &str,
    ) -> ResolvedBackends {
        ResolvedBackends {
            store: Box::new(ArcStore(store, false, None)),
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
                kind: kind.into(),
                model: Some(model.into()),
                dim: 1024,
            },
            allow_embedding_mismatch: false,
            config: crate::Config::default(),
        }
    }

    /// Plant the damage shape `re-embed` repairs directly in the durable store:
    /// one interaction, two concepts under a LEGACY contract — one WITH a
    /// legacy vector, one with a NULL embedding (the row an interrupted or
    /// degraded writer leaves behind).
    async fn seed_damaged_session(store: &Arc<MemoryStore>) {
        seed_session_with_source(store, None).await;
    }

    /// [`seed_damaged_session`], with `source` as the vectored concept's
    /// `embedding_source` (#22).
    async fn seed_session_with_source(
        store: &Arc<MemoryStore>,
        source: Option<crate::types::EmbeddingSource>,
    ) {
        seed_session_with_sources(store, source, None).await;
    }

    /// [`seed_damaged_session`], with `vectored` and `unvectored` as the
    /// `embedding_source` of its vectored and its NULL-vector concept (#22:
    /// a sourced NULL-vector concept is an image whose vector is missing).
    async fn seed_session_with_sources(
        store: &Arc<MemoryStore>,
        source: Option<crate::types::EmbeddingSource>,
        unvectored: Option<crate::types::EmbeddingSource>,
    ) {
        seed_session_under(
            store.as_ref(),
            Some(EmbeddingContract {
                kind: "legacy".into(),
                model: Some("v1".into()),
                dim: 1024,
            }),
            source,
            unvectored,
        )
        .await;
    }

    /// [`seed_damaged_session`] under `contract`, into any store. With no
    /// contract it is a pre-contract (legacy) session (#322): the vectored
    /// concept's row keeps a vector no contract describes.
    async fn seed_session_under<S: GraphStore>(
        store: &S,
        contract: Option<EmbeddingContract>,
        source: Option<crate::types::EmbeddingSource>,
        unvectored: Option<crate::types::EmbeddingSource>,
    ) {
        super::seed::seed_session(store, SESSION, 1024, contract, source, unvectored).await;
    }

    /// Durable reader-side assertions: stamped contract kind plus per-concept
    /// vector widths (None == NULL row).
    async fn durable_state(store: &Arc<MemoryStore>) -> (Option<String>, Vec<Option<usize>>) {
        let loaded = crate::cli::load_reader_graph(store.as_ref(), SESSION)
            .await
            .unwrap();
        let g = loaded.graph.read();
        let mut widths = g
            .concepts()
            .map(|c| c.embedding.as_ref().map(|v| v.len()))
            .collect::<Vec<_>>();
        widths.sort();
        (g.embedding().map(|c| c.kind.clone()), widths)
    }

    #[tokio::test]
    async fn re_embed_fills_null_rows_and_stamps_the_new_contract() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        // Pre-state sanity: the durable session is genuinely damaged.
        let (kind, widths) = durable_state(&store).await;
        assert_eq!(kind.as_deref(), Some("legacy"));
        assert_eq!(widths, vec![None, Some(1024)]);

        let out = run(
            backends_on(store.clone(), "fixture", "fixture-model"),
            Args {
                session: SESSION.into(),
                agent: AGENT.into(),
                allow_embedding_mismatch: false,
                missing_only: false,
                drop_image_vectors: false,
                rewrite_same_contract: false,
                repin_canary: false,
                config: None,
            },
        )
        .await
        .expect("re-embed");

        // The NULL row is filled and the live contract is stamped.
        assert!(out.contains("coverage: embedded 1/2 -> 2/2"), "{out}");
        let (kind, widths) = durable_state(&store).await;
        assert_eq!(kind.as_deref(), Some("fixture"), "contract must migrate");
        assert_eq!(widths, vec![Some(1024), Some(1024)]);
    }

    /// [`super::seed::raw_session`] of this module's session.
    async fn raw_session<S: GraphStore>(
        store: &S,
    ) -> (Option<EmbeddingContract>, Vec<(String, Option<Vec<f32>>)>) {
        super::seed::raw_session(store, SESSION).await
    }

    /// #322: `lambo re-embed` on a pre-contract session (no durable
    /// contract; one legacy vector, one NULL row) must leave the new vectors
    /// in the store, under the live contract. Before the fix the batch wrote
    /// the vectors, then stamped the contract, and the store's first-stamp
    /// legacy quarantine nulled every vector in the same transaction, while
    /// the report said 2/2.
    ///
    /// Mirrors `reembedCmd322_contractless_durable` (every text concept
    /// holds a live vector) and `reembedOrdered_contractless_matches_graph`
    /// (the store is the graph, so the reported coverage is the store's) in
    /// `formal/LamboProofs/Contract/Store.lean`; the old behaviour is
    /// `reembed_contractless_durable_loses_vectors`.
    async fn assert_contractless_re_embed_keeps_its_vectors<S: GraphStore + 'static>(
        store: Arc<S>,
    ) {
        let (contract, rows) = raw_session(store.as_ref()).await;
        assert_eq!(contract, None, "the seed is a pre-contract session");
        assert_eq!(
            rows.iter()
                .map(|(c, v)| (c.as_str(), v.as_ref().map(Vec::len)))
                .collect::<Vec<_>>(),
            vec![("auth middleware", None), ("user schema", Some(1024))],
            "the legacy row keeps its vector until a contract is stamped"
        );

        let out = run(
            backends_on(store.clone(), "fixture", "fixture-model"),
            args(false, false),
        )
        .await
        .expect("re-embed");
        // The graph loads through the legacy quarantine, so the legacy
        // vector is not counted before; both concepts are after.
        assert!(out.contains("coverage: embedded 0/2 -> 2/2"), "{out}");
        assert!(out.contains("contract now: kind=fixture"), "{out}");

        let (contract, rows) = raw_session(store.as_ref()).await;
        assert_eq!(
            contract.map(|c| c.kind).as_deref(),
            Some("fixture"),
            "the live contract is stamped"
        );
        let widths: Vec<_> = rows
            .iter()
            .map(|(c, v)| (c.as_str(), v.as_ref().map(Vec::len)))
            .collect();
        let fixture = FixtureEmbedder::new();
        for (content, vector) in &rows {
            assert!(
                vector.as_ref() == Some(&fixture.embed(content).await.unwrap()),
                "the store holds the new vector of {content:?}; stored widths: {widths:?}"
            );
        }
        assert_eq!(rows.len(), 2);
        assert!(
            lease_is_free_on(store.as_ref()).await,
            "the lease was released"
        );
    }

    #[tokio::test]
    async fn re_embed_of_a_contractless_session_keeps_its_new_vectors() {
        let store = Arc::new(MemoryStore::new());
        seed_session_under(store.as_ref(), None, None, None).await;
        assert_contractless_re_embed_keeps_its_vectors(store).await;
    }

    /// [`re_embed_of_a_contractless_session_keeps_its_new_vectors`] on
    /// SQLite, whose `set_embedding` quarantine is its own SQL. Multi-thread
    /// flavor: the sync session load joins a worker runtime, and SQLite's
    /// single pooled connection must be returnable meanwhile (the
    /// cross-runtime caveat in `store::sqlite`).
    #[cfg(feature = "store-sqlite")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn re_embed_of_a_contractless_sqlite_session_keeps_its_new_vectors() {
        let store = Arc::new(crate::store::SqliteStore::connect("sqlite::memory:").unwrap());
        store.init_schema().await.unwrap();
        seed_session_under(store.as_ref(), None, None, None).await;
        assert_contractless_re_embed_keeps_its_vectors(store).await;
    }

    /// #322: `--missing-only` fills vectors into the space a session already
    /// declares, so on a pre-contract session it is refused before it embeds
    /// or writes anything, and names the full re-embed instead
    /// (`missingOnly_contractless_writes_nothing`).
    #[tokio::test]
    async fn re_embed_missing_only_refuses_a_contractless_session() {
        let store = Arc::new(MemoryStore::new());
        seed_session_under(store.as_ref(), None, None, None).await;
        let before = raw_session(store.as_ref()).await;
        let err = run(
            backends_on(store.clone(), "fixture", "fixture-model"),
            args(true, false),
        )
        .await
        .expect_err("a backfill never stamps a contract");
        assert!(matches!(err, CliError::Runtime(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("no recorded contract"), "{msg}");
        assert!(msg.contains("without --missing-only"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert_eq!(raw_session(store.as_ref()).await, before, "no writes");
        assert!(
            lease_is_free(&store).await,
            "the refusal released the lease"
        );
    }

    fn image_source() -> crate::types::EmbeddingSource {
        crate::types::EmbeddingSource {
            modality: crate::types::SourceModality::Image,
            origin: crate::types::VectorOrigin::Client,
            sha256: None,
            mime: None,
        }
    }

    /// Every durable concept as (content, vector width, has a source).
    async fn durable_concepts(store: &Arc<MemoryStore>) -> Vec<(String, Option<usize>, bool)> {
        let snap = store.load_session(&SessionId::from(SESSION)).await.unwrap();
        let mut out: Vec<_> = snap
            .concepts
            .iter()
            .map(|c| {
                (
                    c.content.clone(),
                    c.embedding.as_ref().map(Vec::len),
                    c.embedding_source.is_some(),
                )
            })
            .collect();
        out.sort();
        out
    }

    fn args(missing_only: bool, drop_image_vectors: bool) -> Args {
        Args {
            session: SESSION.into(),
            agent: AGENT.into(),
            allow_embedding_mismatch: false,
            missing_only,
            drop_image_vectors,
            rewrite_same_contract: false,
            repin_canary: false,
            config: None,
        }
    }

    /// Whether a new writer can take the session's lease now. The probe
    /// releases what it took, so a test can go on writing.
    async fn lease_is_free(store: &Arc<MemoryStore>) -> bool {
        lease_is_free_on(store.as_ref()).await
    }

    /// [`lease_is_free`] on any store.
    async fn lease_is_free_on<S: GraphStore>(store: &S) -> bool {
        super::seed::lease_is_free(store, SESSION).await
    }

    /// #22: a full migration must not leave an image vector in
    /// the old space, and cannot recompute one from a caption, so it refuses
    /// before any embed or write, releases the lease, and names the flag.
    #[tokio::test]
    async fn re_embed_refuses_image_vectors_unless_told_to_drop_them() {
        let store = Arc::new(MemoryStore::new());
        seed_session_with_source(&store, Some(image_source())).await;
        let before = durable_state(&store).await;
        let err = run(
            backends_on(store.clone(), "fixture", "fixture-model"),
            args(false, false),
        )
        .await
        .expect_err("image vectors block a migration");
        assert!(matches!(err, CliError::Runtime(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("1 image concept still carries"), "{msg}");
        assert!(msg.contains("--drop-image-vectors"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert_eq!(durable_state(&store).await, before, "no writes");
        assert!(
            lease_is_free(&store).await,
            "the refusal released the lease"
        );
    }

    /// With `--drop-image-vectors` the migration nulls the image vectors in
    /// the same batch (keeping each source), rewrites every text concept,
    /// swaps the contract, and reports the count.
    #[tokio::test]
    async fn re_embed_drop_image_vectors_nulls_them_and_reports_the_count() {
        let store = Arc::new(MemoryStore::new());
        seed_session_with_source(&store, Some(image_source())).await;
        let out = run(
            backends_on(store.clone(), "fixture", "fixture-model"),
            args(false, true),
        )
        .await
        .expect("re-embed");
        assert!(out.contains("1 concept(s) rewritten"), "{out}");
        assert!(out.contains("dropped 1 image vector(s)"), "{out}");
        assert!(out.contains("coverage: embedded 1/2 -> 1/2"), "{out}");
        let (kind, _) = durable_state(&store).await;
        assert_eq!(kind.as_deref(), Some("fixture"), "contract migrated");
        assert_eq!(
            durable_concepts(&store).await,
            vec![
                ("auth middleware".into(), Some(1024), false),
                ("user schema".into(), None, true),
            ],
            "the text concept is embedded; the image keeps its source, not a caption vector"
        );
    }

    /// `--missing-only` fills text concepts only and says how many image
    /// concepts it skipped; a full migration likewise leaves an image concept
    /// whose vector is already missing alone.
    #[tokio::test]
    async fn re_embed_never_gives_an_image_concept_a_caption_vector() {
        for missing_only in [true, false] {
            let store = Arc::new(MemoryStore::new());
            // The vectored concept is text; the NULL one is an image whose
            // vector is missing.
            seed_session_with_sources(&store, None, Some(image_source())).await;
            let out = run(
                backends_on(
                    store.clone(),
                    if missing_only { "legacy" } else { "fixture" },
                    if missing_only { "v1" } else { "fixture-model" },
                ),
                args(missing_only, false),
            )
            .await
            .expect("re-embed");
            assert!(
                out.contains("skipped 1 image concept(s) whose vector is missing"),
                "{missing_only}: {out}"
            );
            let concepts = durable_concepts(&store).await;
            assert!(
                concepts.contains(&("auth middleware".into(), None, true)),
                "{missing_only}: the image stays without a vector: {concepts:?}"
            );
            assert!(
                concepts.contains(&("user schema".into(), Some(1024), false)),
                "{missing_only}: {concepts:?}"
            );
        }
    }

    #[tokio::test]
    async fn re_embed_refuses_missing_only_with_drop_image_vectors() {
        let err = run(
            backends_on(Arc::new(MemoryStore::new()), "fixture", "m"),
            args(true, true),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
    }

    #[tokio::test]
    async fn re_embed_refuses_the_allow_embedding_mismatch_override() {
        let err = run(
            backends_on(Arc::new(MemoryStore::new()), "fixture", "m"),
            Args {
                session: SESSION.into(),
                agent: AGENT.into(),
                allow_embedding_mismatch: true,
                missing_only: false,
                drop_image_vectors: false,
                rewrite_same_contract: false,
                repin_canary: false,
                config: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
        assert!(
            err.to_string().contains("re-embed IS the embedding"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn re_embed_on_an_empty_session_is_an_honest_no_op() {
        let store = Arc::new(MemoryStore::new());
        let out = run(
            backends_on(store, "fixture", "fixture-model"),
            Args {
                session: SESSION.into(),
                agent: AGENT.into(),
                allow_embedding_mismatch: false,
                missing_only: false,
                drop_image_vectors: false,
                rewrite_same_contract: false,
                repin_canary: false,
                config: None,
            },
        )
        .await
        .expect("an empty session is Ok, not an error");
        assert!(out.contains("no concepts; nothing to re-embed"), "{out}");
    }

    #[tokio::test]
    async fn re_embed_reports_a_held_lease_as_a_conflict() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;

        // Another writer owns the session: the honest, named refusal.
        let other = LeaseHolder::for_this_process(&AgentId::from("another-writer"));
        match store
            .acquire_lease(&SessionId::from(SESSION), &other, Duration::from_secs(30))
            .await
            .unwrap()
        {
            LeaseOutcome::Acquired(_) => {}
            other => panic!("test setup must hold the lease, got {other:?}"),
        }

        let err = run(
            backends_on(store, "fixture", "fixture-model"),
            Args {
                session: SESSION.into(),
                agent: AGENT.into(),
                allow_embedding_mismatch: false,
                missing_only: false,
                drop_image_vectors: false,
                rewrite_same_contract: false,
                repin_canary: false,
                config: None,
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("already held"), "{err}");
    }

    /// The embedder a drifted pin was taken from: the fixture's vectors of
    /// other texts, so no canary phrase is near the live fixture's.
    struct OldBuild(FixtureEmbedder);

    #[async_trait::async_trait]
    impl Embedder for OldBuild {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            Ok(self
                .0
                .embed_sync(&format!("an older build of the model: {text}")))
        }
    }

    /// The contract [`seed_damaged_session`] stamps.
    fn legacy() -> EmbeddingContract {
        EmbeddingContract {
            kind: "legacy".into(),
            model: Some("v1".into()),
            dim: 1024,
        }
    }

    fn with_canary(
        mut backends: ResolvedBackends,
        mode: crate::embed::canary::CanaryMode,
    ) -> ResolvedBackends {
        backends.embedder_cfg.canary = mode;
        backends
    }

    /// Pin `contract`'s canary in `store` from `embedder`.
    async fn pin_from(
        store: &Arc<MemoryStore>,
        embedder: &dyn Embedder,
        contract: &EmbeddingContract,
    ) {
        crate::embed::canary::repin(store.as_ref(), embedder, contract, true)
            .await
            .unwrap();
    }

    /// What the live fixture embedder measures against `contract`'s pin.
    async fn verdict(
        store: &Arc<MemoryStore>,
        contract: &EmbeddingContract,
    ) -> crate::embed::canary::CanaryVerdict {
        crate::embed::canary::check(
            store.as_ref(),
            &FixtureEmbedder::new(),
            contract,
            &crate::embed::canary::CanaryOptions {
                mode: crate::embed::canary::CanaryMode::Verify,
                related_pairs: None,
            },
            0.85,
        )
        .await
        .unwrap()
        .verdict
    }

    /// #296, finding 1: the drift repair can be followed. A canary drift is
    /// only ever seen on a session under the live contract; the plain verb
    /// still refuses that session, now naming the flag, and
    /// `--rewrite-same-contract` rewrites every vector in place, keeps the
    /// contract and re-pins the canary. Over a drifted pin the re-pin also
    /// needs `--repin-canary`, and the run then says the store's other
    /// sessions under the contract are no longer flagged.
    ///
    /// Mirrors `Contract.reembedCmdFixed_repairs_drift`,
    /// `Contract.reembedCmdFixed_full_spec`,
    /// `Contract.reembedCmdFixed_plain_refuses_same_contract` and
    /// `Contract.example_drift_repaired_in_place`.
    #[tokio::test]
    async fn re_embed_rewrite_same_contract_repairs_a_canary_drift() {
        use crate::embed::canary::{CanaryMode, CanaryVerdict};
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &OldBuild(FixtureEmbedder::new()), &legacy()).await;
        assert!(
            matches!(
                verdict(&store, &legacy()).await,
                CanaryVerdict::Drifted { .. }
            ),
            "test setup: the live embedder drifted from the pin"
        );
        let live = || {
            with_canary(
                backends_on(store.clone(), "legacy", "v1"),
                CanaryMode::Verify,
            )
        };
        let before = durable_concepts(&store).await;

        let err = run(live(), args(false, false))
            .await
            .expect_err("the plain verb still refuses a same-contract session");
        assert!(err.to_string().contains("--rewrite-same-contract"), "{err}");
        assert_eq!(durable_concepts(&store).await, before, "no writes");

        let err = run(
            live(),
            Args {
                rewrite_same_contract: true,
                ..args(false, false)
            },
        )
        .await
        .expect_err("a drifted pin is not replaced without --repin-canary");
        let msg = err.to_string();
        assert!(msg.contains("--repin-canary"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert_eq!(durable_concepts(&store).await, before, "no writes");
        assert!(
            lease_is_free(&store).await,
            "the refusal released the lease"
        );

        let out = run(
            live(),
            Args {
                rewrite_same_contract: true,
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .expect("the in-place repair");
        assert!(out.contains("coverage: embedded 1/2 -> 2/2"), "{out}");
        assert!(out.contains("no longer flags"), "{out}");

        let snap = store.load_session(&SessionId::from(SESSION)).await.unwrap();
        assert_eq!(snap.embedding, Some(legacy()), "the contract did not move");
        let fixture = FixtureEmbedder::new();
        for c in &snap.concepts {
            assert_eq!(
                c.embedding.as_deref(),
                Some(fixture.embed_sync(&c.content).as_slice()),
                "{}: every vector is the live embedder's",
                c.content
            );
        }
        assert!(
            matches!(
                verdict(&store, &legacy()).await,
                CanaryVerdict::Verified { .. }
            ),
            "the canary is pinned again from the live embedder"
        );
        assert!(lease_is_free(&store).await);
    }

    /// `--rewrite-same-contract` is refused on a session not under the live
    /// contract (a migration) and on a session that holds no vector (a
    /// backfill), before anything is written.
    ///
    /// Mirrors `Contract.example_same_contract_preconditions`.
    #[tokio::test]
    async fn re_embed_rewrite_same_contract_refuses_a_migration_or_an_empty_space() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let before = durable_concepts(&store).await;
        let err = run(
            backends_on(store.clone(), "fixture", "fixture-model"),
            Args {
                rewrite_same_contract: true,
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .expect_err("a migration is not an in-place rewrite");
        assert!(err.to_string().contains("--rewrite-same-contract"), "{err}");
        assert_eq!(durable_concepts(&store).await, before, "no writes");

        // Two image concepts and no text concept: once a migration with
        // --drop-image-vectors nulls the one image vector, the session
        // holds none.
        let store = Arc::new(MemoryStore::new());
        seed_session_with_sources(&store, Some(image_source()), Some(image_source())).await;
        run(
            backends_on(store.clone(), "legacy", "v2"),
            args(false, true),
        )
        .await
        .expect("migration dropping the image vector");
        let err = run(
            backends_on(store.clone(), "legacy", "v2"),
            Args {
                rewrite_same_contract: true,
                ..args(false, false)
            },
        )
        .await
        .expect_err("a session with no vector has nothing to rewrite in place");
        assert!(err.to_string().contains("--missing-only"), "{err}");
    }

    /// #296, finding 3: `--missing-only` runs the canary. Under `verify` a
    /// drift refuses the backfill like any writer attach, before it writes;
    /// under `warn` the backfill runs as before.
    ///
    /// Mirrors `Contract.missingOnly_fixed_refuses_drift`,
    /// `Contract.missingOnly_fixed_agrees` and
    /// `Contract.example_drifted_backfill_fixed`.
    #[tokio::test]
    async fn re_embed_missing_only_runs_the_canary() {
        use crate::embed::canary::CanaryMode;
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &OldBuild(FixtureEmbedder::new()), &legacy()).await;
        let before = durable_concepts(&store).await;

        let err = run(
            with_canary(
                backends_on(store.clone(), "legacy", "v1"),
                CanaryMode::Verify,
            ),
            args(true, false),
        )
        .await
        .expect_err("a drifted backfill under verify is refused");
        let msg = err.to_string();
        assert!(msg.contains("canary drifted"), "{msg}");
        // Advice re-embed can follow: it refuses --allow-embedding-mismatch.
        assert!(msg.contains("--rewrite-same-contract"), "{msg}");
        assert!(!msg.contains("--allow-embedding-mismatch"), "{msg}");
        assert_eq!(durable_concepts(&store).await, before, "no writes");
        assert!(
            lease_is_free(&store).await,
            "the refusal released the lease"
        );

        let out = run(
            with_canary(backends_on(store.clone(), "legacy", "v1"), CanaryMode::Warn),
            args(true, false),
        )
        .await
        .expect("warn logs the drift and backfills");
        assert!(out.contains("coverage: embedded 1/2 -> 2/2"), "{out}");
    }

    /// #296, finding 2: no silent re-pin. A migration into a contract whose
    /// store pin the live embedder does not reproduce (another session's
    /// vectors rest on it) is refused before it writes unless
    /// `--repin-canary` is given, and then says the other sessions are no
    /// longer flagged. Over a pin the live embedder reproduces, the
    /// migration re-pins as before, without the opt-in or the warning.
    ///
    /// Mirrors `Contract.fixed_repin_unsafe_needs_optin`,
    /// `Contract.reembedCmdFixed_migration_agrees` and
    /// `Contract.example_repin_guard`.
    #[tokio::test]
    async fn re_embed_never_silently_replaces_a_pin_it_cannot_confirm() {
        use crate::embed::canary::CanaryMode;
        let target = EmbeddingContract {
            kind: "fixture".into(),
            model: Some("fixture-model".into()),
            dim: 1024,
        };
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &OldBuild(FixtureEmbedder::new()), &target).await;
        let before = durable_state(&store).await;

        let err = run(
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            ),
            args(false, false),
        )
        .await
        .expect_err("a drifted pin is not replaced silently");
        let msg = err.to_string();
        assert!(msg.contains("--repin-canary"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert_eq!(durable_state(&store).await, before, "no writes");
        assert!(
            lease_is_free(&store).await,
            "the refusal released the lease"
        );

        let out = run(
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            ),
            Args {
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .expect("the opt-in replaces the pin");
        assert!(out.contains("no longer flags"), "{out}");
        assert_eq!(durable_state(&store).await.0.as_deref(), Some("fixture"));

        // A pin the live embedder reproduces: re-pinned with no opt-in and
        // no warning.
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &FixtureEmbedder::new(), &target).await;
        let out = run(
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            ),
            args(false, false),
        )
        .await
        .expect("an agreeing pin needs no opt-in");
        assert!(out.contains("embedder canary pinned again"), "{out}");
        assert!(!out.contains("no longer flags"), "{out}");
    }

    /// Embeds one text at a time, but fails every batch. The canary check
    /// embeds its 20 phrases through `embed_batch`, so it cannot run, while
    /// the rewrite's own one-at-a-time embeds succeed: a provider throttling
    /// the canary burst.
    struct CanaryBatchFails(FixtureEmbedder);

    #[async_trait::async_trait]
    impl Embedder for CanaryBatchFails {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            Ok(self.0.embed_sync(text))
        }
        async fn embed_batch(
            &self,
            texts: &[&str],
            _deadline: tokio::time::Instant,
        ) -> Vec<Result<Vec<f32>, crate::embed::EmbedError>> {
            texts
                .iter()
                .map(|_| Err(crate::embed::EmbedError::Backend("throttled".into())))
                .collect()
        }
    }

    /// #296 review: a pin check that could not run is not a drift. A
    /// migration over an existing pin whose check fails (here only the
    /// canary batch fails) is refused before it writes, with advice to retry
    /// once the embedder answers and `--repin-canary` offered only as the
    /// deliberate override; the retry with a working embedder then needs no
    /// opt-in. With the opt-in the rewrite runs, and when the pin after it
    /// fails the output names the exact recovery, which then works.
    ///
    /// Mirrors `Contract.fixed_repin_unsafe_needs_optin` and
    /// `Contract.pinAfterFixed_no_silent_replace` (an `unchecked` pin is
    /// replaced only with the opt-in).
    #[tokio::test]
    async fn re_embed_retries_rather_than_replaces_a_pin_it_could_not_check() {
        use crate::embed::canary::CanaryMode;
        let target = EmbeddingContract {
            kind: "fixture".into(),
            model: Some("fixture-model".into()),
            dim: 1024,
        };
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &FixtureEmbedder::new(), &target).await;
        let before = durable_state(&store).await;
        let throttled = |store: &Arc<MemoryStore>| {
            let mut b = with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            );
            b.embedder = Box::new(CanaryBatchFails(FixtureEmbedder::new()));
            b
        };

        let err = run(throttled(&store), args(false, false))
            .await
            .expect_err("an unchecked pin is not replaced without the opt-in");
        let msg = err.to_string();
        assert!(msg.contains("could not run"), "{msg}");
        assert!(msg.contains("Retry once the embedder answers"), "{msg}");
        assert!(
            msg.contains("knowing it was taken from another build"),
            "{msg}"
        );
        assert!(msg.contains("nothing was written"), "{msg}");
        assert_eq!(durable_state(&store).await, before, "no writes");
        assert!(
            lease_is_free(&store).await,
            "the refusal released the lease"
        );

        // The retry, once the embedder answers: the pin agrees, no opt-in.
        let out = run(
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            ),
            args(false, false),
        )
        .await
        .expect("the retry migrates");
        assert!(!out.contains("no longer flags"), "{out}");

        // The deliberate override: the rewrite runs, the pin after it fails,
        // and the output names the recovery.
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &OldBuild(FixtureEmbedder::new()), &target).await;
        let out = run(
            throttled(&store),
            Args {
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .expect("the opt-in rewrites");
        assert!(out.contains("could not be pinned again"), "{out}");
        assert!(
            out.contains(&format!(
                "lambo re-embed --rewrite-same-contract --repin-canary --session {SESSION} \
                 --agent {AGENT}"
            )),
            "{out}"
        );
        assert_eq!(durable_state(&store).await.0.as_deref(), Some("fixture"));

        // The named recovery works once the embedder answers.
        let out = run(
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Verify,
            ),
            Args {
                rewrite_same_contract: true,
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .expect("the recovery");
        assert!(out.contains("embedder canary pinned again"), "{out}");
        assert!(
            matches!(
                verdict(&store, &target).await,
                crate::embed::canary::CanaryVerdict::Verified { .. }
            ),
            "the pin is the live embedder's"
        );
    }

    type Hook = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

    /// The live fixture embedder, running `hook` once before the first text
    /// that is not a canary phrase: something another writer does to the
    /// store while this re-embed is rewriting (#304). With `first_embed` it
    /// runs before the first text of any kind: a session with no text concept
    /// embeds nothing but the canaries, which a re-embed embeds before it
    /// appends its rewrite (#396), so the hook still runs before the pin
    /// step reads the row.
    struct MidRewrite {
        live: FixtureEmbedder,
        first_embed: bool,
        hook: std::sync::Mutex<Option<Hook>>,
    }

    impl MidRewrite {
        fn new(
            first_embed: bool,
            hook: impl std::future::Future<Output = ()> + Send + 'static,
        ) -> Box<Self> {
            Box::new(Self {
                live: FixtureEmbedder::new(),
                first_embed,
                hook: std::sync::Mutex::new(Some(Box::pin(hook))),
            })
        }
    }

    #[async_trait::async_trait]
    impl Embedder for MidRewrite {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            if self.first_embed || !crate::embed::canary::CANARY_PHRASES.contains(&text) {
                let hook = self.hook.lock().unwrap().take();
                if let Some(hook) = hook {
                    hook.await;
                }
            }
            Ok(self.live.embed_sync(text))
        }
    }

    fn fixture_contract() -> EmbeddingContract {
        EmbeddingContract {
            kind: "fixture".into(),
            model: Some("fixture-model".into()),
            dim: 1024,
        }
    }

    async fn pin_row(store: &Arc<MemoryStore>, contract: &EmbeddingContract) -> Option<String> {
        store
            .read_store_meta(&crate::embed::canary::fingerprint_key(contract))
            .await
            .unwrap()
    }

    /// A migration into the fixture contract whose embedder lets another
    /// build's first pin of that contract land during the rewrite. Returns
    /// the run's result and the row that pin wrote.
    async fn run_with_a_pin_written_mid_rewrite(
        store: &Arc<MemoryStore>,
        repin_canary: bool,
    ) -> (Result<String, CliError>, Option<String>) {
        run_with_a_foreign_pin(
            store,
            false,
            Args {
                repin_canary,
                ..args(false, false)
            },
        )
        .await
    }

    /// [`run_with_a_pin_written_mid_rewrite`] with these arguments;
    /// `first_embed` as in [`MidRewrite`].
    async fn run_with_a_foreign_pin(
        store: &Arc<MemoryStore>,
        first_embed: bool,
        args: Args,
    ) -> (Result<String, CliError>, Option<String>) {
        let written = Arc::new(std::sync::Mutex::new(None));
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            crate::embed::canary::CanaryMode::Warn,
        );
        backends.embedder = MidRewrite::new(first_embed, {
            let (store, written) = (store.clone(), written.clone());
            async move {
                assert_eq!(
                    pin_row(&store, &fixture_contract()).await,
                    None,
                    "the re-embed checked before writing and found no pin"
                );
                pin_from(
                    &store,
                    &OldBuild(FixtureEmbedder::new()),
                    &fixture_contract(),
                )
                .await;
                *written.lock().unwrap() = pin_row(&store, &fixture_contract()).await;
            }
        });
        let out = run(backends, args).await;
        let written = written.lock().unwrap().clone();
        assert!(written.is_some(), "the other build pinned mid-rewrite");
        (out, written)
    }

    /// Every text vector the store holds for the session is the live
    /// fixture embedder's, under the fixture contract.
    async fn assert_rewritten_by_the_live_embedder(store: &Arc<MemoryStore>) {
        let (contract, rows) = raw_session(store.as_ref()).await;
        assert_eq!(contract.map(|c| c.kind).as_deref(), Some("fixture"));
        let fixture = FixtureEmbedder::new();
        assert!(!rows.is_empty());
        for (content, vector) in &rows {
            assert!(
                vector.as_ref() == Some(&fixture.embed(content).await.unwrap()),
                "the store holds the live embedder's vector of {content:?}"
            );
        }
    }

    /// #304 as filed: a pin another build writes during the rewrite is not
    /// replaced by the re-pin that follows it. The re-embed judged no such
    /// pin before it wrote, so without `--repin-canary` it leaves the pin,
    /// exits 1 after its (durable) rewrite, and says what state the store is
    /// in and how to repair it.
    ///
    /// Mirrors `Contract.example_repin_replaces_unread` and
    /// `Contract.swap_repin_no_silent_replace`.
    #[tokio::test]
    async fn re_embed_does_not_replace_a_pin_written_during_its_rewrite() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let (out, written) = run_with_a_pin_written_mid_rewrite(&store, false).await;
        let err = out.expect_err("the pin was not replaced, and the run says so");
        assert_eq!(err.exit_code(), 1);
        let msg = err.to_string();
        assert!(msg.contains("coverage: embedded"), "{msg}");
        assert!(msg.contains(&format!("session '{SESSION}'")), "{msg}");
        assert!(msg.contains("is durable"), "{msg}");
        assert!(msg.contains("was not pinned again"), "{msg}");
        assert!(
            msg.contains(&format!(
                "Do not attach session '{SESSION}' with that other build"
            )),
            "{msg}"
        );
        for repair in [
            format!(
                "lambo re-embed --rewrite-same-contract --repin-canary --session {SESSION} \
                 --agent {AGENT}"
            ),
            format!("lambo re-embed --rewrite-same-contract --session {SESSION} --agent {AGENT}"),
        ] {
            assert!(msg.contains(&repair), "{repair}: {msg}");
        }
        assert_eq!(
            pin_row(&store, &fixture_contract()).await,
            written,
            "the other build's pin is left exactly as it was"
        );
        assert_rewritten_by_the_live_embedder(&store).await;
        assert!(lease_is_free(&store).await, "the lease was released");
    }

    /// #304: a session left with no vector (image concepts only, their
    /// vectors dropped) cannot be repaired by rewriting it again, which is
    /// refused, so the message names repairs that work, and does not warn of
    /// mixing vectors the session does not have.
    #[tokio::test]
    async fn re_embed_names_a_repair_that_works_for_a_session_left_without_vectors() {
        let store = Arc::new(MemoryStore::new());
        seed_session_with_sources(&store, Some(image_source()), Some(image_source())).await;
        let (out, written) = run_with_a_foreign_pin(&store, true, args(false, true)).await;
        let err = out.expect_err("the pin was not replaced, and the run says so");
        assert_eq!(err.exit_code(), 1);
        let msg = err.to_string();
        assert!(msg.contains("was not pinned again"), "{msg}");
        assert!(msg.contains("holds no vector"), "{msg}");
        assert!(!msg.contains("Do not attach"), "{msg}");
        assert!(
            !msg.contains(&format!("--session {SESSION}")),
            "a rewrite of this session is refused: {msg}"
        );
        assert!(
            msg.contains(&format!(
                "lambo re-embed --rewrite-same-contract --repin-canary --session <other session> \
                 --agent {AGENT}"
            )),
            "{msg}"
        );
        assert_eq!(pin_row(&store, &fixture_contract()).await, written);

        // The refusal the message steers around.
        let refused = run(
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                crate::embed::canary::CanaryMode::Warn,
            ),
            Args {
                rewrite_same_contract: true,
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .expect_err("nothing to rewrite in place");
        assert!(refused.to_string().contains("holds no vector"), "{refused}");
    }

    /// #304: the repair named for a session with no vector when no other
    /// session holds one, on a store with vector search: under
    /// `canary = "warn"` the drifted attach is admitted, a text concept gives
    /// the session a vector, and the command that was refused then pins.
    #[cfg(feature = "store-sqlite")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_left_without_vectors_is_repaired_through_a_text_concept() {
        use crate::embed::canary::{compare_pin, repin, CanaryMode, CanaryVerdict};
        let store = Arc::new(crate::store::SqliteStore::connect("sqlite::memory:").unwrap());
        store.init_schema().await.unwrap();
        let image = Some(image_source());
        seed_session_under(
            store.as_ref(),
            Some(fixture_contract()),
            image.clone(),
            image,
        )
        .await;
        let live = || {
            with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            )
        };
        let rewrite = |repin_canary, drop_image_vectors| Args {
            rewrite_same_contract: true,
            repin_canary,
            ..args(false, drop_image_vectors)
        };
        run(live(), rewrite(false, true))
            .await
            .expect("the image vectors are dropped");
        repin(
            store.as_ref(),
            &OldBuild(FixtureEmbedder::new()),
            &fixture_contract(),
            true,
        )
        .await
        .unwrap();
        let refused = run(live(), rewrite(true, false)).await.unwrap_err();
        assert!(refused.to_string().contains("holds no vector"), "{refused}");

        let backends = live();
        let options = backends.canary_options();
        let writer = Memory::builder()
            .session(SESSION)
            .agent(AGENT)
            .config(backends.config.clone())
            .store(store.clone() as Arc<dyn GraphStore>)
            .embedder(Arc::from(backends.embedder))
            .embedding_contract(backends.embedding.clone())
            .canary(options)
            .build()
            .await
            .expect("a drift under warn is admitted");
        writer
            .derive(
                &[("a text concept", crate::types::ConceptType::Logic)],
                &crate::graph::derive::ParentOf::none(),
            )
            .await
            .expect("derive");
        writer.close().await.expect("close");

        let out = run(live(), rewrite(true, false))
            .await
            .expect("the named repair");
        assert!(
            out.contains("replacing a pin the live embedder did not reproduce"),
            "{out}"
        );
        let now = compare_pin(store.as_ref(), &FixtureEmbedder::new(), &fixture_contract())
            .await
            .unwrap();
        assert!(
            matches!(now, Some(CanaryVerdict::Verified { .. })),
            "{now:?}"
        );
    }

    /// #304: `--repin-canary` is consent for the contract, not for one row.
    /// With it the pin written during the rewrite is replaced, and the run
    /// prints the line that says the other sessions are no longer flagged,
    /// although the check before the rewrite found nothing to replace.
    ///
    /// Mirrors `Contract.swap_repin_no_silent_replace` (the warning follows
    /// the row replaced).
    #[tokio::test]
    async fn re_embed_with_repin_canary_replaces_a_pin_written_during_its_rewrite_and_says_so() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let (out, written) = run_with_a_pin_written_mid_rewrite(&store, true).await;
        let out = out.expect("the opt-in replaces the pin");
        assert!(
            out.contains("replacing a pin the live embedder did not reproduce"),
            "{out}"
        );
        assert!(out.contains("no longer flags"), "{out}");
        assert_ne!(pin_row(&store, &fixture_contract()).await, written);
        assert!(
            matches!(
                verdict(&store, &fixture_contract()).await,
                crate::embed::canary::CanaryVerdict::Verified { .. }
            ),
            "the pin is the live embedder's"
        );
        assert_rewritten_by_the_live_embedder(&store).await;
    }

    /// #304: the swap is against the row read after the rewrite. A writer
    /// attach of the same build verifies during the rewrite, which rewrites
    /// the row (`verified_at`) and leaves the pin; the re-pin judges that
    /// row, replaces it and prints the plain line.
    ///
    /// Mirrors `Contract.example_stamp_refuses_old_read`.
    #[tokio::test]
    async fn re_embed_repins_over_a_pin_only_stamped_during_its_rewrite() {
        use crate::embed::canary::{CanaryMode, CanaryVerdict, Fingerprint};
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &FixtureEmbedder::new(), &fixture_contract()).await;
        let before = pin_row(&store, &fixture_contract()).await;
        let stamped = Arc::new(std::sync::Mutex::new(None));
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Warn,
        );
        backends.embedder = MidRewrite::new(false, {
            let (store, stamped) = (store.clone(), stamped.clone());
            async move {
                assert!(matches!(
                    verdict(&store, &fixture_contract()).await,
                    CanaryVerdict::Verified { .. }
                ));
                *stamped.lock().unwrap() = pin_row(&store, &fixture_contract()).await;
            }
        });
        let out = run(backends, args(false, false))
            .await
            .expect("a stamp is not a reason to refuse");
        let stamped = stamped.lock().unwrap().clone();
        assert_ne!(stamped, before, "the attach rewrote the row mid-rewrite");
        assert!(out.contains("embedder canary pinned again"), "{out}");
        assert!(!out.contains("no longer flags"), "{out}");
        let after = pin_row(&store, &fixture_contract()).await.expect("pinned");
        assert_ne!(Some(&after), stamped.as_ref(), "the fresh pin replaced it");
        let fresh: Fingerprint = serde_json::from_str(&after).unwrap();
        assert_eq!(fresh.verified_at, None, "a fresh pin, not the stamped row");
        assert_rewritten_by_the_live_embedder(&store).await;
    }

    /// #304: a re-pin whose swap keeps being refused (the row changes
    /// between each read and write) is reported through the warning a failed
    /// re-pin already had, after a durable rewrite, with the recovery line.
    #[tokio::test]
    async fn re_embed_warns_when_the_repin_keeps_losing_its_swap() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &FixtureEmbedder::new(), &fixture_contract()).await;
        let before = pin_row(&store, &fixture_contract()).await;
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            crate::embed::canary::CanaryMode::Warn,
        );
        backends.store = Box::new(ArcStore(store.clone(), true, None));
        let out = run(backends, args(false, false))
            .await
            .expect("the rewrite is durable; the pin is a warning");
        assert!(out.contains("could not be pinned again"), "{out}");
        assert!(out.contains("kept changing"), "{out}");
        // Another writer changed the row after this run last read it, so the
        // warning must not say which pin the store holds now.
        assert!(!out.contains("still holds the old pin"), "{out}");
        assert!(out.contains("not known"), "{out}");
        assert!(
            out.contains(&format!("do not attach session '{SESSION}'")),
            "{out}"
        );
        assert!(
            out.contains(&format!(
                "lambo re-embed --rewrite-same-contract --repin-canary --session {SESSION} \
                 --agent {AGENT}"
            )),
            "{out}"
        );
        assert_eq!(pin_row(&store, &fixture_contract()).await, before);
        assert_rewritten_by_the_live_embedder(&store).await;
    }

    /// A migration into the fixture contract through a double that follows
    /// `stage` (#396), under `canary = "warn"`. The store holds a pin for
    /// that contract from the live embedder, so a pin step that lands
    /// replaces a row this test can tell from the new one. Returns the run's
    /// result, the stage, and that row.
    async fn run_staged(
        store: &Arc<MemoryStore>,
        stage: Stage,
    ) -> (Result<String, CliError>, Arc<Stage>, Option<String>) {
        seed_damaged_session(store).await;
        pin_from(store, &FixtureEmbedder::new(), &fixture_contract()).await;
        let before = pin_row(store, &fixture_contract()).await;
        let stage = Arc::new(stage);
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Warn,
        );
        backends.store = Box::new(ArcStore(store.clone(), false, Some(stage.clone())));
        let out = run(backends, args(false, false)).await;
        (out, stage, before)
    }

    fn count(n: &std::sync::atomic::AtomicUsize) -> usize {
        n.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Who holds the session's lease in `store` now, if a writer does.
    async fn lease_holder(store: &Arc<MemoryStore>) -> Option<String> {
        let probe = LeaseHolder::for_this_process(&AgentId::from("probe"));
        let sid = SessionId::from(SESSION);
        match store
            .acquire_lease(&sid, &probe, Duration::from_secs(5))
            .await
            .unwrap()
        {
            LeaseOutcome::Held { current, .. } => Some(current.holder),
            LeaseOutcome::Acquired(_) => {
                store.release_lease(&sid, &probe).await.unwrap();
                None
            }
        }
    }

    /// #396 as filed: the pin is written while the re-embed still holds the
    /// session's lease. At the pin write another writer's acquire is
    /// refused, so no writer can attach between the rewrite and the pin and
    /// be judged against the pin from before; once the command returns the
    /// lease is free.
    ///
    /// Mirrors `Contract.PinLease.pinned_before_admitted` and its first
    /// `example` (the order before #396).
    #[tokio::test]
    async fn re_embed_pins_the_canary_while_it_still_holds_the_lease() {
        let store = Arc::new(MemoryStore::new());
        let (out, stage, before) = run_staged(&store, Stage::default()).await;
        let out = out.expect("the migration");
        assert!(out.contains("embedder canary pinned again"), "{out}");
        assert!(!out.contains("warning"), "{out}");
        let (refused, _) = stage.at_pin_write.lock().unwrap().clone().expect("pinned");
        assert!(
            refused,
            "another writer's acquire must be refused while the pin is written"
        );
        assert_eq!(count(&stage.refreshes), 2, "a renewal and a confirm");
        assert_ne!(pin_row(&store, &fixture_contract()).await, before);
        assert!(lease_is_free(&store).await, "released after the pin");
    }

    /// #396: the pin is written after the rewrite is durable, never before.
    /// At the pin write the stored session already carries the new contract
    /// and the live embedder's vectors, so a crash can leave the old pin over
    /// the new vectors (the configured build is then refused under
    /// `verify`), and never the new pin over the old vectors (which the
    /// configured build would pass).
    ///
    /// Mirrors `Contract.PinLease.stale_flush_no_pin` and the `example` with
    /// the pin first.
    #[tokio::test]
    async fn re_embed_pins_the_canary_only_over_its_durable_rewrite() {
        let store = Arc::new(MemoryStore::new());
        let (out, stage, _) = run_staged(&store, Stage::default()).await;
        out.expect("the migration");
        let (_, contract) = stage.at_pin_write.lock().unwrap().clone().expect("pinned");
        assert_eq!(
            contract.as_deref(),
            Some("fixture"),
            "the stored session is under the new contract when the pin is written"
        );
        assert!(stage.durable.load(std::sync::atomic::Ordering::SeqCst));
        assert_rewritten_by_the_live_embedder(&store).await;
    }

    /// #396: a rewrite that is not durable pins nothing. The final flush
    /// fails, so the command exits 1, the pin row is the one from before, and
    /// the pin step never ran: no refresh of the lease, no pin write.
    ///
    /// Mirrors `Contract.PinLease.stale_flush_no_pin`.
    #[tokio::test]
    async fn re_embed_whose_final_flush_fails_leaves_the_pin_alone() {
        let store = Arc::new(MemoryStore::new());
        let (out, stage, before) = run_staged(
            &store,
            Stage {
                flush_fails: true,
                ..Stage::default()
            },
        )
        .await;
        let err = out.expect_err("the rewrite did not land");
        assert_eq!(err.exit_code(), 1, "{err}");
        assert!(err.to_string().contains("close:"), "{err}");
        assert_eq!(pin_row(&store, &fixture_contract()).await, before);
        assert_eq!(count(&stage.pin_writes), 0);
        assert_eq!(count(&stage.refreshes), 0);
        assert_eq!(
            durable_state(&store).await.0.as_deref(),
            Some("legacy"),
            "the old contract, the old vectors and the old pin are left together"
        );
    }

    /// What a run that lost its lease to [`other_writer`] must say and
    /// leave: exit 1 through the command's own result, the holder by name,
    /// that it holds the lease now or, if the store did not answer the
    /// confirm (`unanswered`), that it did when the store last answered, the
    /// command to run, the pin replaced all the same, and that writer's
    /// lease untouched by the release.
    async fn assert_lost_to_the_other_writer(
        store: &Arc<MemoryStore>,
        out: Result<String, CliError>,
        before: Option<String>,
        unanswered: bool,
    ) {
        let err = out.expect_err("a lost lease is a failure that wrote");
        assert_eq!(err.exit_code(), 1, "{err}");
        let msg = err.to_string();
        let other = other_writer().token();
        assert!(msg.contains(&other), "the holder is named: {msg}");
        let now = msg.contains(&format!("{other} holds the lease now"));
        let last = msg.contains(&format!("{other} held it when the store last answered"));
        assert_eq!((now, last), (!unanswered, unanswered), "{msg}");
        let unknown = msg.contains("not known who holds the lease now");
        assert_eq!(unknown, unanswered, "{msg}");
        let that = msg.contains("stop that writer");
        let any = msg.contains("stop any other writer of the session");
        assert_eq!((that, any), (!unanswered, unanswered), "{msg}");
        assert!(
            msg.contains(&format!(
                "lambo re-embed --rewrite-same-contract --session {SESSION} --agent {AGENT}"
            )),
            "{msg}"
        );
        assert!(msg.contains("embedder canary pinned again"), "{msg}");
        assert_ne!(
            pin_row(store, &fixture_contract()).await,
            before,
            "the rewrite is durable, so the pin is written whoever holds the lease"
        );
        assert_rewritten_by_the_live_embedder(store).await;
        assert_eq!(
            lease_holder(store).await,
            Some(other),
            "the release is the re-embed's own and leaves the new holder's lease"
        );
    }

    /// #396, the first answer of the confirm: the lease lapsed during the
    /// close and another writer took it before the pin was written. That
    /// writer was judged against the pin from before and stays attached, so
    /// the order alone is not trusted: the refresh after the pin write
    /// answers `Held`, and the command exits 1 naming the holder.
    ///
    /// Mirrors the second `example` of `Contract.PinLease` (the order
    /// without the confirm).
    #[tokio::test]
    async fn re_embed_that_loses_its_lease_before_the_pin_write_exits_1_and_names_the_holder() {
        let store = Arc::new(MemoryStore::new());
        let (out, _, before) = run_staged(
            &store,
            Stage {
                before_pin_write: Meanwhile::Taken,
                ..Stage::default()
            },
        )
        .await;
        assert_lost_to_the_other_writer(&store, out, before, false).await;
    }

    /// #396: a lease that the renewal before the swap already finds lost
    /// does not stop the pin. The rewrite is durable, so the pin from before
    /// is wrong whoever holds the lease; it is replaced, and the command
    /// exits 1 naming the holder.
    #[tokio::test]
    async fn re_embed_that_finds_its_lease_lost_at_the_renewal_pins_and_exits_1() {
        let store = Arc::new(MemoryStore::new());
        let (out, stage, before) = run_staged(
            &store,
            Stage {
                before_renewal: Meanwhile::Taken,
                ..Stage::default()
            },
        )
        .await;
        assert_eq!(count(&stage.pin_writes), 1);
        assert_lost_to_the_other_writer(&store, out, before, false).await;
    }

    /// #396, the second answer of the confirm: another writer took the
    /// lapsed lease and released it again. The refresh answers `Acquired`,
    /// so the lease is this run's, but at a later token than the attach's.
    /// Exit 1; there is no holder to name, and none is named.
    ///
    /// Mirrors the third `example` of `Contract.PinLease`.
    #[tokio::test]
    async fn re_embed_whose_lease_came_back_at_another_token_exits_1_and_names_no_holder() {
        let store = Arc::new(MemoryStore::new());
        let (out, _, before) = run_staged(
            &store,
            Stage {
                before_pin_write: Meanwhile::TakenAndReleased,
                ..Stage::default()
            },
        )
        .await;
        let err = out.expect_err("a writer came and went");
        assert_eq!(err.exit_code(), 1, "{err}");
        let msg = err.to_string();
        assert!(msg.contains("no holder to name"), "{msg}");
        assert!(msg.contains("gave it up again"), "{msg}");
        assert!(
            msg.contains("lease token 2 before, 4 now"),
            "the seed's attach had token 1, this run's 2, the other writer's 3: {msg}"
        );
        assert!(!msg.contains(&other_writer().token()), "{msg}");
        assert!(!msg.contains("holds the lease now"), "{msg}");
        assert!(
            msg.contains(&format!(
                "lambo re-embed --rewrite-same-contract --session {SESSION} --agent {AGENT}"
            )),
            "{msg}"
        );
        assert!(msg.contains("embedder canary pinned again"), "{msg}");
        assert_ne!(pin_row(&store, &fixture_contract()).await, before);
        assert!(lease_is_free(&store).await, "released at once");
    }

    /// #396, the third answer of the confirm: the store does not answer it.
    /// The rewrite and the pin are done, so this is a warning and exit 0, as
    /// a pin that could not be written is. A store that did not answer the
    /// renewal, and then confirms the token, leaves nothing to say.
    #[tokio::test]
    async fn re_embed_warns_when_the_store_does_not_answer_the_confirm() {
        let store = Arc::new(MemoryStore::new());
        let (out, _, before) = run_staged(
            &store,
            Stage {
                before_confirm: Meanwhile::StoreErrs,
                ..Stage::default()
            },
        )
        .await;
        let out = out.expect("an unanswered confirm is a warning");
        assert!(out.contains("embedder canary pinned again"), "{out}");
        assert!(
            out.contains("warning: the store did not answer"),
            "the run says that it could not confirm its lease: {out}"
        );
        assert!(out.contains("the store is away"), "{out}");
        assert!(!out.contains("error:"), "{out}");
        assert_ne!(pin_row(&store, &fixture_contract()).await, before);
        assert!(lease_is_free(&store).await, "released at once");

        let store = Arc::new(MemoryStore::new());
        let (out, _, before) = run_staged(
            &store,
            Stage {
                before_renewal: Meanwhile::StoreErrs,
                ..Stage::default()
            },
        )
        .await;
        let out = out.expect("the confirm answered the attach's token");
        assert!(!out.contains("warning"), "{out}");
        assert_ne!(pin_row(&store, &fixture_contract()).await, before);
    }

    /// #396: the confirm decides, but a loss the renewal already found is
    /// not forgotten when the store then fails to answer the confirm: the
    /// token never comes back. Exit 1 naming the holder, not a warning. That
    /// writer may have gone since, so the text says when it was seen, and to
    /// stop any other writer, not that one.
    #[tokio::test]
    async fn re_embed_reports_a_lease_lost_at_the_renewal_though_the_confirm_is_unanswered() {
        let store = Arc::new(MemoryStore::new());
        let (out, _, before) = run_staged(
            &store,
            Stage {
                before_renewal: Meanwhile::Taken,
                before_confirm: Meanwhile::StoreErrs,
                ..Stage::default()
            },
        )
        .await;
        assert_lost_to_the_other_writer(&store, out, before, true).await;
    }

    /// The live fixture embedder, counting the texts it is asked for once
    /// the rewrite is durable (`late`) and the canary phrases before that.
    struct Watched {
        live: FixtureEmbedder,
        durable: Arc<std::sync::atomic::AtomicBool>,
        late: Arc<std::sync::atomic::AtomicUsize>,
        canaries: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Embedder for Watched {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            use std::sync::atomic::Ordering::SeqCst;
            if self.durable.load(SeqCst) {
                self.late.fetch_add(1, SeqCst);
            } else if crate::embed::canary::CANARY_PHRASES.contains(&text) {
                self.canaries.fetch_add(1, SeqCst);
            }
            Ok(self.live.embed_sync(text))
        }
    }

    /// #396: nothing is embedded once the rewrite is durable. The close has
    /// stopped the lease heartbeat by then, and the canary embeds may take
    /// longer than the lease lasts, so they run before the rewrite is
    /// appended and the pin step is store calls only.
    #[tokio::test]
    async fn re_embed_embeds_nothing_once_its_rewrite_is_durable() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let stage = Arc::new(Stage::default());
        let (late, canaries) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Warn,
        );
        backends.store = Box::new(ArcStore(store.clone(), false, Some(stage.clone())));
        backends.embedder = Box::new(Watched {
            live: FixtureEmbedder::new(),
            durable: stage.durable.clone(),
            late: late.clone(),
            canaries: canaries.clone(),
        });
        let out = run(backends, args(false, false))
            .await
            .expect("the migration");
        assert!(out.contains("embedder canary pinned again"), "{out}");
        assert!(stage.durable.load(SeqCst), "test setup: the flush was seen");
        assert_eq!(
            canaries.load(SeqCst),
            crate::embed::canary::CANARY_PHRASES.len(),
            "the canaries were embedded once, before the rewrite was durable"
        );
        assert_eq!(
            late.load(SeqCst),
            0,
            "no embed after the rewrite is durable"
        );
    }

    /// #396: a pin step that fails does not keep the lease. A pin write that
    /// the store fails keeps the outcome it had (a warning after a durable rewrite, exit 0, the
    /// pin from before left in place), and the lease is free as soon as the
    /// command returns, not at its TTL.
    #[tokio::test]
    async fn re_embed_whose_pin_write_fails_still_releases_the_lease_at_once() {
        let store = Arc::new(MemoryStore::new());
        let (out, stage, before) = run_staged(
            &store,
            Stage {
                before_pin_write: Meanwhile::StoreErrs,
                ..Stage::default()
            },
        )
        .await;
        let out = out.expect("the rewrite is durable; the pin is a warning");
        assert!(out.contains("could not be pinned again"), "{out}");
        assert!(out.contains("the store is away"), "{out}");
        assert_eq!(pin_row(&store, &fixture_contract()).await, before);
        assert_eq!(count(&stage.refreshes), 2, "the confirm still ran");
        assert_rewritten_by_the_live_embedder(&store).await;
        assert!(lease_is_free(&store).await, "released at once");
    }

    /// #396: `canary = "off"` and `--missing-only` have no pin step, as
    /// before: the close is the plain one, and nothing refreshes the lease
    /// or writes a pin after the flush.
    #[tokio::test]
    async fn re_embed_without_a_pin_has_no_pin_step() {
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let stage = Arc::new(Stage::default());
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Off,
        );
        backends.store = Box::new(ArcStore(store.clone(), false, Some(stage.clone())));
        let out = run(backends, args(false, false))
            .await
            .expect("the migration");
        assert!(!out.contains("canary"), "{out}");
        assert_eq!(count(&stage.refreshes), 0);
        assert_eq!(count(&stage.pin_writes), 0);
        assert_eq!(pin_row(&store, &fixture_contract()).await, None);
        assert!(lease_is_free(&store).await);

        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        pin_from(&store, &FixtureEmbedder::new(), &legacy()).await;
        let stage = Arc::new(Stage::default());
        let mut backends =
            with_canary(backends_on(store.clone(), "legacy", "v1"), CanaryMode::Warn);
        backends.store = Box::new(ArcStore(store.clone(), false, Some(stage.clone())));
        let out = run(backends, args(true, false))
            .await
            .expect("the backfill");
        assert!(out.contains("coverage: embedded 1/2 -> 2/2"), "{out}");
        assert!(!out.contains("pinned again"), "{out}");
        assert_eq!(count(&stage.refreshes), 0);
        assert!(lease_is_free(&store).await);
    }

    /// What became of the pin in a full re-embed, for
    /// [`every_outcome_of_a_re_embed_names_a_repair_that_works`].
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Pin {
        /// Written over a pin the live embedder reproduces.
        Pinned,
        /// Written over another build's, with `--repin-canary`.
        PinnedOver,
        /// Another build pinned during the rewrite; its pin was left.
        Kept,
        /// The store failed the pin write.
        SwapFailed,
        /// The canary phrases could not be embedded.
        NotEmbedded,
    }

    /// The live fixture embedder, failing on the canary phrases.
    struct NoCanaries(FixtureEmbedder);

    #[async_trait::async_trait]
    impl Embedder for NoCanaries {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            if crate::embed::canary::CANARY_PHRASES.contains(&text) {
                return Err(crate::embed::EmbedError::Unavailable(
                    "the embedder is away".into(),
                ));
            }
            Ok(self.0.embed_sync(text))
        }
    }

    /// The `--config` of the runs whose named commands are checked.
    const CONFIG: &str = "/srv/lambo/lambo.toml";

    /// A migration into the fixture contract that ends with `pin` and meets
    /// `lease`: what happens just before the renewal and just before the
    /// confirm. With `vectors` the session has text concepts, else only
    /// images, whose vectors are dropped.
    async fn run_to(
        store: &Arc<MemoryStore>,
        pin: Pin,
        lease: (Meanwhile, Meanwhile),
        vectors: bool,
    ) -> Result<String, CliError> {
        let image = (!vectors).then(image_source);
        seed_session_with_sources(store, image.clone(), image).await;
        let old_build = OldBuild(FixtureEmbedder::new());
        let mut stage = Stage {
            before_renewal: lease.0,
            before_confirm: lease.1,
            ..Stage::default()
        };
        let mut embedder: Box<dyn Embedder> = Box::new(FixtureEmbedder::new());
        match pin {
            Pin::Pinned => pin_from(store, &FixtureEmbedder::new(), &fixture_contract()).await,
            Pin::PinnedOver => pin_from(store, &old_build, &fixture_contract()).await,
            Pin::Kept => {
                let store = store.clone();
                embedder = MidRewrite::new(!vectors, async move {
                    pin_from(&store, &old_build, &fixture_contract()).await;
                });
            }
            Pin::SwapFailed => stage.before_pin_write = Meanwhile::StoreErrs,
            Pin::NotEmbedded => embedder = Box::new(NoCanaries(FixtureEmbedder::new())),
        }
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Warn,
        );
        backends.embedder = embedder;
        backends.store = Box::new(ArcStore(store.clone(), false, Some(Arc::new(stage))));
        let args = Args {
            repin_canary: pin == Pin::PinnedOver,
            config: Some(CONFIG.into()),
            ..args(false, !vectors)
        };
        run(backends, args).await
    }

    /// The commands a message names, in its order.
    fn named_commands(message: &str) -> Vec<String> {
        message
            .split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }

    /// Run a named command as it is printed, with `embedder`, in the fixture
    /// contract.
    async fn run_named(
        store: &Arc<MemoryStore>,
        command: &str,
        embedder: impl Embedder + 'static,
    ) -> Result<String, CliError> {
        let mut parsed = args(false, false);
        let mut words = command
            .strip_prefix("lambo re-embed ")
            .unwrap_or_else(|| panic!("not a re-embed: {command}"))
            .split(' ');
        while let Some(word) = words.next() {
            match word {
                "--rewrite-same-contract" => parsed.rewrite_same_contract = true,
                "--repin-canary" => parsed.repin_canary = true,
                "--drop-image-vectors" => parsed.drop_image_vectors = true,
                "--session" => parsed.session = words.next().expect("a session").into(),
                "--agent" => parsed.agent = words.next().expect("an agent").into(),
                "--config" => parsed.config = Some(words.next().expect("a path").into()),
                other => panic!("{other}: {command}"),
            }
        }
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Verify,
        );
        backends.embedder = Box::new(embedder);
        run(backends, parsed).await
    }

    async fn assert_repaired(store: &Arc<MemoryStore>, case: &str) {
        let now = verdict(store, &fixture_contract()).await;
        assert!(
            matches!(now, crate::embed::canary::CanaryVerdict::Verified { .. }),
            "{case}: the pin is the live embedder's: {now:?}"
        );
    }

    /// #396: every outcome of the pin step with every state of the lease.
    /// The exit status is 1 when the pin was left in place or the lease was
    /// lost, else 0, and an `error:` line gives each cause. No command is
    /// named twice, every command named for this session works when it is run
    /// as printed (after the writer that the message says to stop has
    /// stopped), and it leaves the live embedder's pin and vectors. An
    /// erased session has no command named for it. Every command carries the
    /// run's `--config`, and one line says what else must be the same.
    #[tokio::test]
    async fn every_outcome_of_a_re_embed_names_a_repair_that_works() {
        use Meanwhile::*;
        let pins = [
            Pin::Pinned,
            Pin::PinnedOver,
            Pin::Kept,
            Pin::SwapFailed,
            Pin::NotEmbedded,
        ];
        let leases = [
            (Nothing, Nothing),
            (Nothing, Taken),
            (Nothing, TakenTwice),
            (Nothing, Erased),
            (Nothing, TakenAndReleased),
            (Nothing, ReleasedByHand),
            (Nothing, StoreErrs),
            // A loss that only the renewal saw.
            (Taken, StoreErrs),
            (Erased, StoreErrs),
            (TakenAndReleased, StoreErrs),
        ];
        for (pin, vectors) in pins.into_iter().flat_map(|p| [(p, true), (p, false)]) {
            for steps in leases {
                let case = format!("{pin:?}, vectors {vectors}, lease {steps:?}");
                let store = Arc::new(MemoryStore::new());
                let out = run_to(&store, pin, steps, vectors).await;
                // What the command knows, and whether it is what holds now.
                let (lease, unanswered) = match steps {
                    (Nothing, seen) => (seen, seen == StoreErrs),
                    (seen, _) => (seen, true),
                };
                let status = out.as_ref().map_or_else(|e| e.exit_code(), |_| 0);
                let said = out.unwrap_or_else(|e| e.to_string());
                let case = format!("{case}:\n{said}");

                let lost = !matches!(lease, Nothing | StoreErrs);
                assert_eq!(status, u8::from(lost || pin == Pin::Kept), "{case}");
                assert_eq!(
                    said.lines().filter(|l| l.starts_with("error: ")).count(),
                    usize::from(lost) + usize::from(pin == Pin::Kept),
                    "{case}"
                );
                let pinned = matches!(pin, Pin::Pinned | Pin::PinnedOver);
                assert_eq!(said.contains("pinned again for the live"), pinned, "{case}");

                let named = named_commands(&said);
                let (other_session, here): (Vec<_>, Vec<_>) =
                    named.iter().partition(|c| c.contains("<other session>"));
                for command in &named {
                    assert!(command.ends_with(&format!(" --config {CONFIG}")), "{case}");
                }
                let notes = said.lines().filter(|l| l.starts_with("note: "));
                assert_eq!(notes.count(), usize::from(!named.is_empty()), "{case}");
                let mut once = here.clone();
                once.sort();
                once.dedup();
                assert_eq!(once.len(), here.len(), "{case}");
                if lease == Erased {
                    assert!(said.contains("was erased (lambo erase-session)"), "{case}");
                    assert!(!said.contains("lambo:erased"), "{case}");
                    assert_eq!(named, Vec::<String>::new(), "{case}");
                    continue;
                }
                if matches!(lease, TakenAndReleased | ReleasedByHand) {
                    // The answer is the same for both, so the text is too.
                    let both = "Another writer took the lease and gave it up again, or it was \
                                released by hand, so there is no holder to name";
                    assert!(said.contains(both), "{case}");
                }
                assert_eq!(said.contains("store did not answer"), unanswered, "{case}");
                // A writer is told to stop by name only if it holds the
                // lease now.
                let said_to_stop = said.to_lowercase();
                assert_eq!(
                    said_to_stop.contains("stop that writer"),
                    matches!(lease, Taken | TakenTwice) && !unanswered,
                    "{case}"
                );
                assert_eq!(
                    said_to_stop.contains("stop any other writer of the session"),
                    unanswered,
                    "{case}"
                );
                if pinned && lease != Nothing {
                    // Not on the build of the one writer it can name.
                    let whose = "If every writer of this session runs the same build of the model";
                    assert!(said.contains(whose), "{case}");
                }
                if matches!(lease, Taken | TakenTwice) {
                    let other = other_writer();
                    let seen = if unanswered {
                        "held it when the store last answered"
                    } else {
                        "holds the lease now"
                    };
                    let named = format!("{} {seen}", other.token());
                    assert!(said.contains(&named), "{case}");
                    for command in &here {
                        run_named(&store, command, FixtureEmbedder::new())
                            .await
                            .expect_err("the writer still holds the lease");
                    }
                    store
                        .release_lease(&SessionId::from(SESSION), &other)
                        .await
                        .unwrap();
                }
                if pinned && lease == Nothing {
                    assert_eq!(named, Vec::<String>::new(), "{case}");
                    continue;
                }

                if !vectors && !pinned {
                    // The pin is repaired from another session.
                    assert_eq!(other_session.len(), 1, "{case}");
                    let other = "holds-a-vector";
                    let contract = Some(fixture_contract());
                    super::seed::seed_session(store.as_ref(), other, 1024, contract, None, None)
                        .await;
                    let command = other_session[0].replace("<other session>", other);
                    run_named(&store, &command, FixtureEmbedder::new())
                        .await
                        .unwrap_or_else(|e| panic!("{case}\n{command}: {e}"));
                    assert_repaired(&store, &case).await;
                } else {
                    assert_eq!(other_session.len(), 0, "{case}");
                }
                if !vectors {
                    // Named only when a writer may have written a vector.
                    assert_eq!(here.len(), usize::from(lease != Nothing), "{case}");
                    for command in here {
                        let answer = run_named(&store, command, FixtureEmbedder::new())
                            .await
                            .expect_err("no writer wrote a vector here");
                        assert!(answer.to_string().contains("holds no vector"), "{answer}");
                    }
                    continue;
                }
                assert_eq!(here.len(), 1 + usize::from(pin == Pin::Kept), "{case}");
                if pin == Pin::Kept {
                    // The second repair is for keeping the other build.
                    run_named(&store, here[1], OldBuild(FixtureEmbedder::new()))
                        .await
                        .unwrap_or_else(|e| panic!("{case}\n{}: {e}", here[1]));
                }
                run_named(&store, here[0], FixtureEmbedder::new())
                    .await
                    .unwrap_or_else(|e| panic!("{case}\n{}: {e}", here[0]));
                assert_repaired(&store, &case).await;
                assert_rewritten_by_the_live_embedder(&store).await;
            }
        }
    }

    /// #396: a close that fails after the rewrite was appended. The store
    /// may have refused the flush, or committed it and lost the answer, and
    /// the command cannot tell. It exits 1, says that it does not know and
    /// that the canary was not pinned, and names the same command again. If
    /// the rewrite did land, that command is refused with the answer the
    /// message quotes, and the second one it names works.
    #[tokio::test]
    async fn re_embed_whose_close_fails_names_a_command_that_is_right_either_way() {
        for (landed, in_place, vectors) in [
            (false, false, true),
            (false, true, true),
            (true, false, true),
            (true, true, true),
            (false, false, false),
            (true, false, false),
            (true, true, false),
        ] {
            let case = format!("landed {landed}, in place {in_place}, vectors {vectors}");
            let store = Arc::new(MemoryStore::new());
            let image = (!vectors).then(image_source);
            let seeded = if in_place {
                fixture_contract()
            } else {
                legacy()
            };
            seed_session_under(store.as_ref(), Some(seeded), image.clone(), image).await;
            // The pin is another build's, as after a drift.
            let old_build = OldBuild(FixtureEmbedder::new());
            pin_from(&store, &old_build, &fixture_contract()).await;
            let before = pin_row(&store, &fixture_contract()).await;
            let stage = Stage {
                flush_fails: !landed,
                flush_answer_lost: landed,
                ..Stage::default()
            };
            let mut backends = with_canary(
                backends_on(store.clone(), "fixture", "fixture-model"),
                CanaryMode::Warn,
            );
            backends.store = Box::new(ArcStore(store.clone(), false, Some(Arc::new(stage))));
            let args = Args {
                rewrite_same_contract: in_place,
                repin_canary: true,
                config: Some(CONFIG.into()),
                ..args(false, !vectors)
            };
            let err = run(backends, args).await.expect_err("the close failed");
            assert_eq!(err.exit_code(), 1, "{case}");
            let said = err.to_string();
            let case = format!("{case}:\n{said}");
            assert!(said.starts_with("close: backend: "), "{case}");
            assert!(said.contains("not known whether the rewrite"), "{case}");
            assert!(said.contains("was not pinned again"), "{case}");
            assert_eq!(pin_row(&store, &fixture_contract()).await, before, "{case}");
            // The wait it advises: a failed close keeps the lease, so a new
            // process is refused until the lease lapses.
            assert!(said.contains("wait 45 seconds"), "{case}");
            assert!(!lease_is_free(&store).await, "{case}");

            let named = named_commands(&said);
            for command in &named {
                assert!(command.ends_with(&format!(" --config {CONFIG}")), "{case}");
            }
            assert_eq!(said.matches("\nnote: ").count(), 1, "{case}");
            let again = run_named(&store, &named[0], FixtureEmbedder::new()).await;
            if landed && !(in_place && vectors) {
                let answer = again.expect_err("it landed").to_string();
                let quoted = if in_place {
                    "holds no vector"
                } else {
                    "already carries the live contract"
                };
                assert!(answer.contains(quoted), "{case}\n{answer}");
                assert!(said.contains(quoted), "{case}");
                if vectors {
                    run_named(&store, &named[1], FixtureEmbedder::new())
                        .await
                        .unwrap_or_else(|e| panic!("{case}\n{e}"));
                } else {
                    assert!(named[1].contains("--session <other session>"), "{case}");
                    continue;
                }
            } else {
                again.unwrap_or_else(|e| panic!("{case}\n{e}"));
            }
            assert_repaired(&store, &case).await;
            if vectors {
                assert_rewritten_by_the_live_embedder(&store).await;
            }
        }
    }

    /// #396: a close that fails because the session was erased, or because
    /// another writer took it, before the flush. Over an erased session
    /// there is nothing to run again; over the other writer's, the named
    /// command works once that writer has stopped.
    #[tokio::test]
    async fn re_embed_whose_close_fails_over_a_lost_lease_says_what_is_left_to_do() {
        for lease in [Meanwhile::Erased, Meanwhile::Taken] {
            let store = Arc::new(MemoryStore::new());
            let stage = Stage {
                before_flush: lease,
                ..Stage::default()
            };
            let (out, _, before) = run_staged(&store, stage).await;
            let err = out.expect_err("the flush is refused as stale");
            assert_eq!(err.exit_code(), 1, "{err}");
            let said = err.to_string();
            assert_eq!(pin_row(&store, &fixture_contract()).await, before);
            if lease == Meanwhile::Erased {
                assert!(said.contains("was erased (lambo erase-session)"), "{said}");
                assert!(said.contains("nothing left to repair"), "{said}");
                assert_eq!(named_commands(&said), Vec::<String>::new(), "{said}");
                continue;
            }
            assert!(said.contains("Stop any other writer"), "{said}");
            store
                .release_lease(&SessionId::from(SESSION), &other_writer())
                .await
                .unwrap();
            run_named(&store, &named_commands(&said)[0], FixtureEmbedder::new())
                .await
                .expect("the named command");
            assert_rewritten_by_the_live_embedder(&store).await;
        }
    }

    /// #396: a store that does not answer the confirm adds a warning and
    /// takes no failure away: a pin that was left in place is still exit 1.
    #[tokio::test]
    async fn re_embed_that_left_a_pin_exits_1_though_the_confirm_is_unanswered() {
        let store = Arc::new(MemoryStore::new());
        let unanswered = (Meanwhile::Nothing, Meanwhile::StoreErrs);
        let err = run_to(&store, Pin::Kept, unanswered, true)
            .await
            .expect_err("the pin was left in place");
        assert_eq!(err.exit_code(), 1, "{err}");
        let msg = err.to_string();
        assert!(msg.contains("was not pinned again"), "{msg}");
        assert!(msg.contains("warning: the store did not answer"), "{msg}");
    }

    /// #396: the renewal answers a later token, so the lease was lost and
    /// got back, and the store does not answer the confirm. The loss is
    /// known: exit 1, not a warning.
    #[tokio::test]
    async fn re_embed_whose_lease_was_back_at_the_renewal_exits_1_though_the_confirm_is_unanswered()
    {
        let store = Arc::new(MemoryStore::new());
        let (out, _, _) = run_staged(
            &store,
            Stage {
                before_renewal: Meanwhile::TakenAndReleased,
                before_confirm: Meanwhile::StoreErrs,
                ..Stage::default()
            },
        )
        .await;
        let err = out.expect_err("a writer came and went");
        assert_eq!(err.exit_code(), 1, "{err}");
        let msg = err.to_string();
        assert!(msg.contains("no holder to name"), "{msg}");
        assert!(!msg.contains("warning:"), "{msg}");
        assert!(
            msg.contains("lease token 2 before, 4 when the store last answered"),
            "{msg}"
        );
        assert!(
            msg.contains("another writer may have taken the lease since"),
            "{msg}"
        );
        assert!(
            msg.contains("stop any other writer of the session"),
            "{msg}"
        );
    }

    /// #396: an erased session stays erased, so a tombstone that only the
    /// renewal saw still counts: exit 1, nothing to repair, no command.
    #[tokio::test]
    async fn re_embed_whose_session_was_erased_at_the_renewal_says_so_though_the_confirm_is_unanswered(
    ) {
        let store = Arc::new(MemoryStore::new());
        let (out, _, _) = run_staged(
            &store,
            Stage {
                before_renewal: Meanwhile::Erased,
                before_confirm: Meanwhile::StoreErrs,
                ..Stage::default()
            },
        )
        .await;
        let err = out.expect_err("the session was erased");
        assert_eq!(err.exit_code(), 1, "{err}");
        let msg = err.to_string();
        assert!(msg.contains("was erased (lambo erase-session)"), "{msg}");
        assert!(!msg.contains("did not answer"), "{msg}");
        assert_eq!(named_commands(&msg), Vec::<String>::new(), "{msg}");
    }

    /// #396: a rewrite that the graph refuses is not appended, so the close
    /// flushes nothing and answers `Ok`, and the pin must not be written over
    /// the old vectors. The embedder here gives concepts a wrong width and
    /// the canaries the right one.
    #[tokio::test]
    async fn re_embed_whose_rewrite_is_refused_pins_nothing() {
        struct NarrowConcepts(FixtureEmbedder);
        #[async_trait::async_trait]
        impl Embedder for NarrowConcepts {
            fn dimensions(&self) -> usize {
                1024
            }
            async fn embed(&self, text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
                let mut vector = self.0.embed_sync(text);
                if !crate::embed::canary::CANARY_PHRASES.contains(&text) {
                    vector.truncate(8);
                }
                Ok(vector)
            }
        }
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Warn,
        );
        backends.embedder = Box::new(NarrowConcepts(FixtureEmbedder::new()));
        let err = run(backends, args(false, false))
            .await
            .expect_err("a vector of the wrong width");
        assert_eq!(err.exit_code(), 1, "{err}");
        assert_eq!(
            pin_row(&store, &fixture_contract()).await,
            None,
            "a pin over the old vectors"
        );
        assert_eq!(durable_state(&store).await.0.as_deref(), Some("legacy"));
        assert!(lease_is_free(&store).await, "released at once");
    }

    /// #396: a `--config` path that is not text cannot be printed. The
    /// commands then hold a placeholder, which no shell takes for a path,
    /// and the note says what it stands for.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_config_path_that_is_not_utf8_is_a_placeholder_in_the_named_commands() {
        use std::os::unix::ffi::OsStrExt;
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let stage = Stage {
            before_pin_write: Meanwhile::StoreErrs,
            ..Stage::default()
        };
        let mut backends = with_canary(
            backends_on(store.clone(), "fixture", "fixture-model"),
            CanaryMode::Warn,
        );
        backends.store = Box::new(ArcStore(store.clone(), false, Some(Arc::new(stage))));
        let path = std::ffi::OsStr::from_bytes(b"/srv/caf\xe9/lambo.toml");
        let args = Args {
            config: Some(path.into()),
            ..args(false, false)
        };
        let said = run(backends, args).await.expect("the pin is a warning");
        assert_eq!(
            named_commands(&said),
            [format!(
                "lambo re-embed --rewrite-same-contract --repin-canary --session {SESSION} \
                 --agent {AGENT} --config <path>"
            )]
        );
        assert!(said.contains("<path> stands for the path"), "{said}");
        assert!(
            !said.contains("caf") && !said.contains('\u{fffd}'),
            "{said}"
        );
    }

    /// A printed command is one a shell reads as it was meant.
    #[test]
    fn a_named_command_quotes_what_a_shell_would_split() {
        for (word, printed) in [
            ("github.com/nrynss/lambo", "github.com/nrynss/lambo"),
            ("my session", "'my session'"),
            ("it's $HOME", "'it'\\''s $HOME'"),
            ("", "''"),
        ] {
            assert_eq!(shell_word(word), printed);
        }
    }

    /// #296 review: `--repin-canary` under `canary = "off"` is a usage
    /// error, not silently ignored: with the canary off nothing is checked
    /// or pinned, so there is no pin for it to replace.
    ///
    /// Mirrors the usage refusal in `Contract.reembedCmdFixed`.
    #[tokio::test]
    async fn re_embed_refuses_repin_canary_with_the_canary_off() {
        let err = run(
            with_canary(
                backends_on(Arc::new(MemoryStore::new()), "fixture", "m"),
                crate::embed::canary::CanaryMode::Off,
            ),
            Args {
                repin_canary: true,
                ..args(false, false)
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err}");
        assert!(err.to_string().contains("canary = \"off\""), "{err}");
    }

    /// An embedder whose every embed fails — drives the mid-run abort path.
    struct FailingEmbedder;

    #[async_trait::async_trait]
    impl Embedder for FailingEmbedder {
        fn dimensions(&self) -> usize {
            1024
        }
        async fn embed(&self, _text: &str) -> Result<Vec<f32>, crate::embed::EmbedError> {
            Err(crate::embed::EmbedError::Backend("failing embedder".into()))
        }
    }

    #[tokio::test]
    async fn re_embed_embed_failure_still_releases_the_lease() {
        // The old code returned from run() on an embed failure
        // WITHOUT close_writer, so the session stayed unwritable for the rest
        // of the TTL. The abort message is honest AND the lease goes back.
        let store = Arc::new(MemoryStore::new());
        seed_damaged_session(&store).await;
        let mut backends = backends_on(store.clone(), "fixture", "m");
        backends.embedder = Box::new(FailingEmbedder);

        let err = run(
            backends,
            Args {
                session: SESSION.into(),
                agent: AGENT.into(),
                allow_embedding_mismatch: false,
                missing_only: false,
                drop_image_vectors: false,
                rewrite_same_contract: false,
                repin_canary: false,
                config: None,
            },
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("re-embed aborted BEFORE mutating the graph"),
            "{err}"
        );

        // Durable state untouched: old contract and old vectors survive.
        let (kind, widths) = durable_state(&store).await;
        assert_eq!(kind.as_deref(), Some("legacy"));
        assert_eq!(widths, vec![None, Some(1024)]);

        // The point of the fix: a DIFFERENT writer can take the lease right
        // now, not after the TTL.
        let verifier = LeaseHolder::for_this_process(&AgentId::from("lease-verifier"));
        match store
            .acquire_lease(
                &SessionId::from(SESSION),
                &verifier,
                Duration::from_secs(30),
            )
            .await
            .unwrap()
        {
            LeaseOutcome::Acquired(_) => {}
            other => panic!("lease must be released after a failed migration, got {other:?}"),
        }
    }
}

/// #322 on the live Postgres family: the store's first-stamp quarantine there
/// is `QUARANTINE_LEGACY_EMBEDDINGS_SQL`, run before the `SetEmbedding`'s
/// session write. Live only, `#[ignore]`d like every live-database test:
///
/// ```text
/// LAMBO_POSTGRES_DSN=<dsn> cargo test --no-default-features --features store-postgres \
///   --lib cli::re_embed::postgres_live -- --ignored
/// ```
///
/// No embedder feature in that build, so the test carries its own
/// deterministic embedder.
#[cfg(all(test, feature = "store-postgres"))]
mod postgres_live {
    use super::{run, seed, Args};
    use crate::embed::{EmbedError, Embedder, EmbedderConfig};
    use crate::resolve::ResolvedBackends;
    use crate::store::pg::postgres::{postgres_dsn_or_skip, PostgresStore};
    use crate::store::{GraphStore, StoreConfig, StoreKind};
    use crate::types::EmbeddingContract;

    /// A deterministic embedder of the store's width: the vector of a text
    /// is a function of its bytes, so the test can recompute it.
    struct ByteEmbedder(usize);

    #[async_trait::async_trait]
    impl Embedder for ByteEmbedder {
        fn dimensions(&self) -> usize {
            self.0
        }
        async fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
            let bytes = text.as_bytes();
            Ok((0..self.0)
                .map(|i| f32::from(bytes[i % bytes.len()]) / 255.0 + 0.01)
                .collect())
        }
    }

    fn store_config(dsn: &str) -> StoreConfig {
        StoreConfig {
            kind: StoreKind::Postgres,
            dsn: Some(dsn.to_string()),
            path: None,
            vector_dim: None,
        }
    }

    /// Mirrors `reembedCmd322_contractless_durable` and
    /// `reembedOrdered_contractless_matches_graph` in
    /// `formal/LamboProofs/Contract/Store.lean` on Postgres: after `lambo re-embed`
    /// of a pre-contract session, the raw rows hold the live contract and
    /// every new vector. Before the fix the trailing `SetEmbedding`'s
    /// quarantine nulled them (`reembed_contractless_durable_loses_vectors`).
    #[tokio::test]
    #[ignore = "live: requires LAMBO_POSTGRES_DSN against pinned pgvector/pgvector:pg17"]
    async fn postgres_re_embed_of_a_contractless_session_keeps_its_new_vectors() {
        let Some(dsn) = postgres_dsn_or_skip(
            "postgres_re_embed_of_a_contractless_session_keeps_its_new_vectors",
        ) else {
            return;
        };
        let store = PostgresStore::new(store_config(&dsn)).expect("construct");
        store.init_schema().await.expect("init_schema");
        let dim = store.vector_dimensions().expect("pg stores carry vectors");
        let session = format!("reembed-contractless-{}", uuid::Uuid::new_v4());
        seed::seed_session(&store, &session, dim, None, None, None).await;
        let (contract, rows) = seed::raw_session(&store, &session).await;
        assert_eq!(contract, None, "the seed is a pre-contract session");
        assert_eq!(
            rows.iter()
                .map(|(c, v)| (c.as_str(), v.as_ref().map(Vec::len)))
                .collect::<Vec<_>>(),
            vec![("auth middleware", None), ("user schema", Some(dim))],
            "the legacy row keeps its vector until a contract is stamped"
        );

        let live = EmbeddingContract {
            kind: "byte-test".into(),
            model: Some("v1".into()),
            dim,
        };
        let backends = ResolvedBackends {
            store: Box::new(PostgresStore::new(store_config(&dsn)).expect("construct")),
            embedder: Box::new(ByteEmbedder(dim)),
            store_cfg: store_config(&dsn),
            embedder_cfg: EmbedderConfig {
                dim,
                // No store-wide canary pin in a shared live database.
                canary: crate::embed::canary::CanaryMode::Off,
                ..Default::default()
            },
            embedding: live.clone(),
            allow_embedding_mismatch: false,
            config: crate::Config::default(),
        };
        let out = run(
            backends,
            Args {
                session: session.clone(),
                agent: "operator".into(),
                allow_embedding_mismatch: false,
                missing_only: false,
                drop_image_vectors: false,
                rewrite_same_contract: false,
                repin_canary: false,
                config: None,
            },
        )
        .await
        .expect("re-embed");
        assert!(out.contains("coverage: embedded 0/2 -> 2/2"), "{out}");

        let (contract, rows) = seed::raw_session(&store, &session).await;
        assert_eq!(contract, Some(live), "the live contract is stamped");
        let widths: Vec<_> = rows
            .iter()
            .map(|(c, v)| (c.as_str(), v.as_ref().map(Vec::len)))
            .collect();
        let embedder = ByteEmbedder(dim);
        for (content, vector) in &rows {
            assert!(
                vector.as_ref() == Some(&embedder.embed(content).await.unwrap()),
                "the store holds the new vector of {content:?}; stored widths: {widths:?}"
            );
        }
        assert_eq!(rows.len(), 2);
        assert!(
            seed::lease_is_free(&store, &session).await,
            "the lease was released"
        );
    }
}
