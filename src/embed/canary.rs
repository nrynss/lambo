//! #176: the embedder canary fingerprint.
//!
//! An [`EmbeddingContract`] is `{kind, model, dim}`, compared as strings. A
//! change behind the same name (a re-quantised GGUF, another llama.cpp build,
//! a provider's model revision) passes that check and mixes two vector spaces
//! in one store. The canary catches it: [`CANARY_PHRASES`] are embedded once
//! when the store is first opened under a contract, the vectors are kept in
//! `store_meta` (key [`fingerprint_key`]), and every later writer attach
//! embeds them again. Any phrase whose cosine against its stored vector is
//! below [`CANARY_MIN_COSINE`] means the embedder no longer produces the space
//! the store was written in.
//!
//! What a failed check does is `[embedder] canary` ([`CanaryMode`]):
//! `verify` refuses the writer attach (fail closed) unless the operator passed
//! the embedding-mismatch override, `warn` logs and attaches, `off` skips the
//! check. Reads that do not take the writer lease are not gated.
//!
//! The fingerprint is per store, not per session: every session in a store
//! shares its embedder, so a per-session copy could only drift or disagree.
//! It is keyed by the contract, so a store holding sessions under two
//! contracts keeps one fingerprint for each.
//!
//! The fingerprint also records the quantiles of the cosine between pairs of
//! *different* canary phrases ([`PairQuantiles`]). Those are unrelated texts,
//! so this is a relevance floor and nothing more. It is never a merge
//! threshold: under lambo's framing unrelated pairs sit near 0.5–0.62 on
//! BGE-M3, and a merge threshold there would merge every related-but-distinct
//! pair (#176, #87).
//!
//! The merge threshold may instead be derived per #87: the p99 cosine of
//! operator-labelled related-but-distinct pairs (`[embedder] related_pairs`,
//! a JSON array of `{"a": .., "b": ..}`), with at least
//! [`MIN_RELATED_PAIRS`] of them. With fewer, or none, the writer keeps
//! its fallback: the contract's calibrated threshold when it has one
//! ([`super::calibration`]), else the configured `semantic_match_threshold`. The derived value is cached in the
//! fingerprint against the file's SHA-256, so the pairs are embedded again
//! only when the file changes. A pairs file that fails to embed while the
//! canaries do (a slow or flaky embedder, or a file overrunning
//! [`CANARY_EMBED_TIMEOUT`]) is not cached; it is retried with an
//! exponential backoff ([`PairsRetry`], #191), so a failing file does not
//! cost every writer attach a full re-embed.
//!
//! # Writing the pin row (#304)
//!
//! The row has several writers: a writer attach's first pin, its pin over an
//! unusable row and its bookkeeping (`verified_at`, the #87 threshold, the
//! #191 retry) in [`check`], and a full `lambo re-embed`'s pin (`swap`, the
//! second half of [`repin`]). Each reads the row, embeds for up to
//! [`CANARY_EMBED_TIMEOUT`] or rewrites a session, and then writes. So every
//! write is a swap
//! ([`GraphStore::write_store_meta_if_unchanged`]): it lands only if the row
//! is still, byte for byte, the string its writer read when it decided, where
//! "no row" is a value too. A refused swap writes nothing, and the writer
//! reads the row again and decides on that, at most [`REPIN_ATTEMPTS`] times.
//! No writer replaces a row it did not judge: a re-embed never replaces a pin
//! written during its rewrite unless it was told to (`--repin-canary`), and
//! an attach's bookkeeping never puts back a pin a re-embed replaced.
//!
//! For a writer attach a refused swap is also news about its verdict: the
//! pin it verified against may be gone. It judges the row now there, with
//! the canary vectors it already has, and reports a drift against that pin
//! like any other.
//!
//! # The pin and the session's lease (#396)
//!
//! The pin row takes no lease token: it belongs to the store and the
//! contract, and every session under the contract reads it. A writer attach
//! reads it only after it holds its session's lease. So a full `lambo
//! re-embed` embeds the canaries before it appends its rewrite (`prepare`),
//! and swaps the pin inside its close (`swap`), after the final flush and
//! before the lease is released, with a refresh of the lease on either side.
//! When the refresh after the swap answers the token the re-embed attached
//! with, no other writer held the session's lease since that attach, so every
//! later writer of the session reads the pin after the swap.
//!
//! Not covered: whatever keeps the swap from landing after the flush leaves
//! the old pin over the new vectors, and the lease is then released or
//! lapses: a crash between the two, a close that failed although its flush
//! landed, a swap that is refused or fails, canaries that could not be
//! embedded. A writer of another session under the contract can read the old
//! pin at any time. And an attach that compared nothing
//! ([`CanaryVerdict::RecentlyVerified`], [`CanaryVerdict::Unverified`]) is
//! admitted whatever the pin says.

use crate::time::SignedDuration;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Embedder;
use crate::store::GraphStore;
use crate::types::{EmbeddingContract, LamboError};

/// Bump when [`CANARY_PHRASES`] change: a fingerprint of another version is
/// pinned again rather than compared.
pub const CANARY_VERSION: u32 = 1;

/// Below this cosine against its stored vector, a canary phrase has drifted
/// (#176: fail closed below 0.99).
pub const CANARY_MIN_COSINE: f64 = 0.99;

/// #87: the fewest labelled related-but-distinct pairs a derived merge
/// threshold may rest on.
pub const MIN_RELATED_PAIRS: usize = 100;

/// Per-call bound on the canary embeds, so a wedged embedder cannot hold a
/// startup for ever. A timeout leaves the check unverified, not failed.
pub const CANARY_EMBED_TIMEOUT: Duration = Duration::from_secs(60);

/// Under [`CanaryMode::Warn`], a fingerprint verified this recently is
/// trusted without embedding the canaries again, so a burst of one-shot CLI
/// writers (each a writer attach) costs one store read each, not twenty
/// embeds. A pin is never trusted this way: the first attach after it always
/// verifies. [`CanaryMode::Verify`] never uses the window: the verification
/// is the store's, not this process's, so an embedder swapped and restarted
/// inside it (a daemon attaches once and then runs for days) would go
/// unchecked.
pub const CANARY_RECHECK: Duration = Duration::from_secs(10 * 60);

/// #191: the first wait after the related pairs fail to embed. Each further
/// failure of the same file doubles it, up to [`PAIRS_RETRY_CAP`].
pub const PAIRS_RETRY_BASE: Duration = Duration::from_secs(60);

/// #191: the longest wait between attempts to embed a failing pairs file.
pub const PAIRS_RETRY_CAP: Duration = Duration::from_secs(60 * 60);

/// #191: the most characters of a pairs failure kept in the pin.
const LAST_ERROR_MAX: usize = 300;

/// The fixed canary set: mixed domains and languages, prose, code,
/// identifiers and numbers. Versioned by [`CANARY_VERSION`].
pub const CANARY_PHRASES: [&str; 20] = [
    "The quarterly invoice was paid late because the bank holiday moved the cutoff.",
    "fn parse_config(path: &Path) -> Result<Config, Error>",
    "Photosynthesis converts light energy into chemical energy stored in glucose.",
    "Retry the POST /v1/orders request with exponential backoff and jitter.",
    "The river flooded the lower town twice during the spring of 1927.",
    "SELECT id, name FROM users WHERE created_at > now() - interval '7 days'",
    "A minor key often sounds sad, while a major key sounds bright.",
    "Kubernetes evicted the pod after it exceeded its memory limit of 512Mi.",
    "She preferred tea over coffee and always added a slice of lemon.",
    "ERR_CONNECTION_REFUSED on localhost:8080 after the container restarted",
    "The patient reported mild headaches and was advised to drink more water.",
    "Use a mutex to guard the shared counter across worker threads.",
    "Le chat dort sur le canapé pendant que la pluie tombe dehors.",
    "The offside rule applies when an attacker is behind the last defender.",
    "git rebase --onto main feature~3 feature",
    "Compound interest grows savings faster than simple interest over decades.",
    "The migration adds a NOT NULL column with a default to avoid a table rewrite.",
    "Basalt forms when lava cools quickly at the surface.",
    "Ship the hotfix behind the LAMBO_SAFE_MODE feature flag first.",
    "東京の天気は明日晴れるでしょう。",
];

/// `[embedder] canary`: what a failed canary check does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CanaryMode {
    /// Refuse the writer attach when the canary drifted (fail closed).
    Verify,
    /// Log the drift and attach anyway. The default for this release.
    #[default]
    Warn,
    /// No canary: nothing is embedded, pinned or compared.
    Off,
}

impl std::str::FromStr for CanaryMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "verify" => Ok(Self::Verify),
            "warn" => Ok(Self::Warn),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "unknown canary mode {other:?} (expected verify, warn or off)"
            )),
        }
    }
}

impl std::fmt::Display for CanaryMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Verify => "verify",
            Self::Warn => "warn",
            Self::Off => "off",
        })
    }
}

/// What the writer attach runs: the mode and the optional labelled pairs.
/// The default is [`CanaryOptions::off`]: a hand-assembled builder runs no
/// check; `[embedder] canary` defaults to `warn` on the resolved path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanaryOptions {
    pub mode: CanaryMode,
    /// `[embedder] related_pairs`: labelled related-but-distinct pairs for a
    /// #87 merge threshold.
    pub related_pairs: Option<PathBuf>,
}

impl Default for CanaryOptions {
    fn default() -> Self {
        Self::off()
    }
}

impl CanaryOptions {
    /// No check at all: what a builder without `.backends(..)` runs.
    pub fn off() -> Self {
        Self {
            mode: CanaryMode::Off,
            related_pairs: None,
        }
    }
}

/// Cosine quantiles over pairs of texts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairQuantiles {
    pub pairs: usize,
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    pub max: f64,
}

/// A merge threshold derived per #87, and the file it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DerivedThreshold {
    /// p99 cosine of the labelled related-but-distinct pairs.
    pub value: f64,
    pub pairs: usize,
    /// SHA-256 (hex) of the pairs file, so a changed file is measured again.
    pub source_sha256: String,
}

/// #191: the related pairs failed to embed; when to try again. Kept against
/// the file's SHA-256, so a changed file is measured at the next attach.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairsRetry {
    pub source_sha256: String,
    /// Consecutive failures of this file.
    pub failures: u32,
    /// No attach embeds this file's pairs before this time.
    pub next_attempt_at: crate::time::Timestamp,
    pub last_error: String,
}

impl PairsRetry {
    /// The wait after `failures` consecutive failures:
    /// `PAIRS_RETRY_BASE · 2^(failures − 1)`, at most [`PAIRS_RETRY_CAP`].
    pub fn delay(failures: u32) -> Duration {
        let doublings = failures.saturating_sub(1).min(31);
        PAIRS_RETRY_BASE
            .saturating_mul(1u32 << doublings)
            .min(PAIRS_RETRY_CAP)
    }

    /// Whether `now` is inside this retry's wait for the file `sha`. A wait
    /// longer than [`PAIRS_RETRY_CAP`] from `now` (the clock moved back) is
    /// not honoured, so a skewed clock cannot park the pairs for ever.
    fn holds(&self, sha: &str, now: crate::time::Timestamp) -> bool {
        self.source_sha256 == sha
            && now < self.next_attempt_at
            && std::time::Duration::try_from(self.next_attempt_at.duration_since(now))
                .is_ok_and(|wait| wait <= PAIRS_RETRY_CAP)
    }
}

/// What `store_meta` keeps for one contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fingerprint {
    pub version: u32,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub dim: usize,
    pub pinned_at: crate::time::Timestamp,
    /// One base64 packed little-endian f32 vector per [`CANARY_PHRASES`] entry.
    pub vectors: Vec<String>,
    /// Cosine between different canary phrases: a relevance floor only,
    /// never a merge threshold (module docs).
    pub random_pair: PairQuantiles,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_threshold: Option<DerivedThreshold>,
    /// The last attach that embedded the canaries and found them within
    /// [`CANARY_MIN_COSINE`]. `None` until the first verification after a pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<crate::time::Timestamp>,
    /// #191: set while the related pairs file keeps failing to embed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_pairs_retry: Option<PairsRetry>,
}

impl Fingerprint {
    fn decoded(&self) -> Option<Vec<Vec<f32>>> {
        if self.vectors.len() != CANARY_PHRASES.len() {
            return None;
        }
        self.vectors
            .iter()
            .map(|v| {
                let bytes = base64::engine::general_purpose::STANDARD.decode(v).ok()?;
                let (chunks, rest) = bytes.as_chunks::<4>();
                if !rest.is_empty() || chunks.len() != self.dim {
                    return None;
                }
                Some(chunks.iter().map(|c| f32::from_le_bytes(*c)).collect())
            })
            .collect()
    }
}

/// How the attach's check went.
#[derive(Clone, Debug, PartialEq)]
pub enum CanaryVerdict {
    /// `canary = "off"`, or an attach given no canary options (a full
    /// `lambo re-embed` attaches so and checks the pin itself with
    /// [`compare_pin`]; `--missing-only` runs the configured canary).
    Off,
    /// No fingerprint (or one of another canary version): this attach pinned it.
    Pinned,
    /// Every phrase is at or above [`CANARY_MIN_COSINE`].
    Verified { min_cosine: f64, worst: usize },
    /// Verified less than [`CANARY_RECHECK`] ago; nothing was embedded.
    RecentlyVerified,
    /// At least one phrase is below [`CANARY_MIN_COSINE`].
    Drifted { min_cosine: f64, worst: usize },
    /// The canaries could not be embedded (the embedder is down or slow).
    /// Not a measured drift, so never a refusal of a writer attach; the next
    /// attach checks again. A full `lambo re-embed`, which would replace the
    /// pin, refuses on it unless `--repin-canary` is given (#296).
    Unverified(String),
}

/// Which merge threshold the attach runs with.
#[derive(Clone, Debug, PartialEq)]
pub enum ThresholdSource {
    /// `semantic_match_threshold` as configured. The writer attach may still
    /// replace it with the contract's calibrated threshold (#87).
    Configured,
    /// #87: the p99 of this many labelled related-but-distinct pairs.
    RelatedPairs { pairs: usize },
}

/// The result of [`check`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanaryOutcome {
    pub verdict: CanaryVerdict,
    pub merge_threshold: f64,
    pub threshold_source: ThresholdSource,
}

/// The `store_meta` key a contract's fingerprint lives under.
pub fn fingerprint_key(contract: &EmbeddingContract) -> String {
    format!(
        "embedder_fingerprint:{}:{}:{}",
        contract.kind,
        contract.model.as_deref().unwrap_or(""),
        contract.dim
    )
}

/// One labelled pair in the `related_pairs` file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelatedPair {
    pub a: String,
    pub b: String,
}

/// Cosine in f64: the decision sits at 0.99, so the accumulation must not
/// add f32 rounding of its own.
pub fn cosine64(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (f64::from(*x), f64::from(*y));
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// Nearest-rank quantile of an ascending slice.
fn quantile(sorted: &[f64], q: f64) -> f64 {
    let rank = ((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

/// Quantiles of the given cosines. `None` when there are none.
pub fn pair_quantiles(mut cosines: Vec<f64>) -> Option<PairQuantiles> {
    if cosines.is_empty() {
        return None;
    }
    cosines.sort_by(f64::total_cmp);
    Some(PairQuantiles {
        pairs: cosines.len(),
        p50: quantile(&cosines, 0.50),
        p90: quantile(&cosines, 0.90),
        p99: quantile(&cosines, 0.99),
        max: *cosines.last().expect("non-empty"),
    })
}

/// Cosine between every pair of different canary vectors.
fn random_pair_quantiles(vectors: &[Vec<f32>]) -> PairQuantiles {
    let mut cosines = Vec::with_capacity(vectors.len() * vectors.len() / 2);
    for (i, a) in vectors.iter().enumerate() {
        for b in &vectors[i + 1..] {
            cosines.push(cosine64(a, b));
        }
    }
    pair_quantiles(cosines).expect("20 canaries make 190 pairs")
}

/// Embed `texts` in order, every vector `dim` wide. An error names a text by
/// its position, never by its content: a pairs failure is kept in the pin
/// (#191), and the operator's labelled texts must not be copied into the
/// store with it.
async fn embed_all(
    embedder: &dyn Embedder,
    texts: &[&str],
    dim: usize,
) -> Result<Vec<Vec<f32>>, String> {
    let deadline = tokio::time::Instant::now() + CANARY_EMBED_TIMEOUT;
    let mut out = Vec::with_capacity(texts.len());
    let cap = embedder.batch_capacity().max(1);
    for (c, chunk) in texts.chunks(cap).enumerate() {
        // The trait asks callers to guard a little past the deadline, so a
        // batching adapter that overruns it cannot hold the startup.
        let answers = tokio::time::timeout_at(
            deadline + Duration::from_secs(5),
            embedder.embed_batch(chunk, deadline),
        )
        .await
        .map_err(|_| format!("the canary embeds overran {CANARY_EMBED_TIMEOUT:?}"))?;
        for (j, vector) in answers.into_iter().take(chunk.len()).enumerate() {
            let n = c * cap + j + 1;
            let total = texts.len();
            let vector = vector.map_err(|e| format!("embedding text {n} of {total}: {e}"))?;
            if vector.len() != dim {
                return Err(format!(
                    "embedding text {n} of {total}: {} values, the contract says {dim}",
                    vector.len()
                ));
            }
            out.push(vector);
        }
    }
    // A batch that answers short would misalign every later phrase (and
    // every labelled pair) with its vector.
    if out.len() != texts.len() {
        return Err(format!(
            "the embedder returned {} vectors for {} texts",
            out.len(),
            texts.len()
        ));
    }
    Ok(out)
}

fn pack(vector: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for x in vector {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn store_err(what: &str, e: impl std::fmt::Display) -> LamboError {
    LamboError::Config(format!("embedder canary: {what}: {e}"))
}

/// A fresh fingerprint from freshly embedded canaries.
fn fingerprint_of(contract: &EmbeddingContract, vectors: &[Vec<f32>]) -> Fingerprint {
    Fingerprint {
        version: CANARY_VERSION,
        kind: contract.kind.clone(),
        model: contract.model.clone(),
        dim: contract.dim,
        pinned_at: crate::time::Timestamp::now(),
        vectors: vectors.iter().map(|v| pack(v)).collect(),
        random_pair: random_pair_quantiles(vectors),
        merge_threshold: None,
        verified_at: None,
        related_pairs_retry: None,
    }
}

fn encode(fingerprint: &Fingerprint) -> Result<String, LamboError> {
    serde_json::to_string(fingerprint).map_err(|e| store_err("encode", e))
}

/// The pin a stored row holds, with its vectors decoded: `None` for a row
/// that is pinned again instead of compared (unreadable JSON, another
/// [`CANARY_VERSION`], malformed vectors). The one test of a usable row for
/// every writer of the row and every read it makes of it (#304), the read of
/// a row another writer put there included: a pin of another version is
/// another phrase set's, and its vectors must never be compared with this
/// one's.
fn usable_pin(raw: &str) -> Option<(Fingerprint, Vec<Vec<f32>>)> {
    match serde_json::from_str::<Fingerprint>(raw) {
        Ok(f) if f.version == CANARY_VERSION => match f.decoded() {
            Some(vectors) => Some((f, vectors)),
            None => {
                tracing::info!(
                    "the stored embedder canary vectors are malformed; pinning it again"
                );
                None
            }
        },
        Ok(f) => {
            tracing::info!(
                stored_version = f.version,
                version = CANARY_VERSION,
                "embedder canary set changed; pinning it again"
            );
            None
        }
        Err(e) => {
            tracing::warn!(error = %e, "stored embedder fingerprint is unreadable; pinning it again");
            None
        }
    }
}

fn verdict_against(pinned: &[Vec<f32>], live: &[Vec<f32>]) -> CanaryVerdict {
    let (worst, min_cosine) = pinned
        .iter()
        .zip(live)
        .map(|(p, l)| cosine64(p, l))
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("20 canaries");
    if min_cosine < CANARY_MIN_COSINE {
        CanaryVerdict::Drifted { min_cosine, worst }
    } else {
        CanaryVerdict::Verified { min_cosine, worst }
    }
}

/// #304: the most times a writer of the pin row reads it and tries its
/// conditional write before it gives up. Each try is one read and one write;
/// nothing is embedded again.
pub const REPIN_ATTEMPTS: usize = 4;

/// What [`repin`] did.
#[derive(Clone, Debug, PartialEq)]
pub enum Repin {
    /// The store's pin is now the live embedder's. `unconfirmed`: the row
    /// replaced held a pin the live embedder did not reproduce, so the
    /// store's other sessions under the contract are no longer flagged.
    Replaced { unconfirmed: bool },
    /// The row holds a pin the live embedder does not reproduce and the
    /// caller did not ask to replace such a pin: nothing was written.
    Kept { min_cosine: f64, worst: usize },
}

/// The live embedder's canaries for one contract, embedded and not yet
/// written: what [`prepare`] hands to [`swap`] (#396).
pub(crate) struct PreparedPin {
    contract: EmbeddingContract,
    live: Vec<Vec<f32>>,
}

/// Embed the canaries for `contract`, once, and write nothing (#396). A full
/// `lambo re-embed` does this before it appends its rewrite, while its lease
/// heartbeat still runs, so that the [`swap`] inside its close embeds
/// nothing and is only a few store calls long.
pub(crate) async fn prepare(
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
) -> Result<PreparedPin, LamboError> {
    let live = embed_all(embedder, &CANARY_PHRASES, contract.dim)
        .await
        .map_err(LamboError::EmbedUnavailable)?;
    Ok(PreparedPin {
        contract: contract.clone(),
        live,
    })
}

/// Pin the prepared canaries as their contract's fingerprint, in place of
/// the row the store holds now. A cached #87 threshold is dropped with the
/// old vectors. Nothing is embedded here.
///
/// #304: the row is read here, after the caller's rewrite, judged, and
/// replaced only by a swap of that read
/// ([`GraphStore::write_store_meta_if_unchanged`]). A row with no usable pin
/// or with a pin the live embedder reproduces is replaced. A pin it does not
/// reproduce is replaced only with `replace_unconfirmed` (`--repin-canary`:
/// consent for the contract, not for one row) and is otherwise left as it
/// is ([`Repin::Kept`]). A refused swap means another writer changed the row
/// in between: it is read and judged again, [`REPIN_ATTEMPTS`] times in all,
/// and then the call fails having written nothing.
///
/// The write takes no lease token: the row belongs to the store and the
/// contract, not to a session. That the caller still holds its session's
/// lease is the caller's to establish (#396, `lambo re-embed` refreshes the
/// lease before this call and again after it).
pub(crate) async fn swap(
    store: &dyn GraphStore,
    prepared: &PreparedPin,
    replace_unconfirmed: bool,
) -> Result<Repin, LamboError> {
    let PreparedPin { contract, live } = prepared;
    let key = fingerprint_key(contract);
    let fresh = encode(&fingerprint_of(contract, live))?;
    for _ in 0..REPIN_ATTEMPTS {
        let row = store
            .read_store_meta(&key)
            .await
            .map_err(LamboError::Store)?;
        let unconfirmed = match row.as_deref().and_then(usable_pin) {
            None => false,
            Some((_, pinned)) => match verdict_against(&pinned, live) {
                CanaryVerdict::Drifted { min_cosine, worst } => {
                    if !replace_unconfirmed {
                        return Ok(Repin::Kept { min_cosine, worst });
                    }
                    true
                }
                _ => false,
            },
        };
        if store
            .write_store_meta_if_unchanged(&key, row.as_deref(), &fresh)
            .await
            .map_err(LamboError::Store)?
        {
            return Ok(Repin::Replaced { unconfirmed });
        }
    }
    Err(store_err(
        "pin",
        format!(
            "the store's pin row for this contract kept changing: it was read and judged \
             {REPIN_ATTEMPTS} times and another writer replaced it each time before the new pin \
             could be written, so nothing was written"
        ),
    ))
}

/// Embed the canaries and pin them as this contract's fingerprint, in place
/// of the row the store holds now: `prepare`, then `swap`, with the rules of
/// the swap (#304). The canaries are embedded once.
///
/// It holds no lease and checks none. `lambo re-embed` does not call it
/// (#396): it embeds before its rewrite and swaps inside its close, while it
/// still holds the session's lease.
pub async fn repin(
    store: &dyn GraphStore,
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
    replace_unconfirmed: bool,
) -> Result<Repin, LamboError> {
    let prepared = prepare(embedder, contract).await?;
    swap(store, &prepared, replace_unconfirmed).await
}

/// #304: settle an attach's verdict on the row in hand, embedding nothing.
/// `seen` is the row as stored (`None`: no row) and `pin` what
/// [`usable_pin`] made of it. A usable pin is compared with `live`. Where
/// there is none, a fresh pin is swapped in against `seen`; if the swap is
/// refused another writer changed the row, so it is read again and judged
/// the same way, with at most [`REPIN_ATTEMPTS`] swaps. On return `seen` is
/// the row the returned fingerprint came from.
///
/// When the last swap is refused over a row that still holds no usable pin
/// there is no verdict, and the error is a transient store error: nothing is
/// admitted, and a pinned session's retry tries again.
async fn settle(
    store: &dyn GraphStore,
    key: &str,
    contract: &EmbeddingContract,
    seen: &mut Option<String>,
    mut pin: Option<(Fingerprint, Vec<Vec<f32>>)>,
    live: &[Vec<f32>],
) -> Result<(Fingerprint, CanaryVerdict), LamboError> {
    let mut swaps = 0;
    loop {
        if let Some((fingerprint, pinned)) = pin {
            return Ok((fingerprint, verdict_against(&pinned, live)));
        }
        if swaps == REPIN_ATTEMPTS {
            return Err(LamboError::Store(crate::types::StoreError::Other(
                anyhow::anyhow!(
                    "embedder canary: the store's pin row for this contract kept changing: \
                     {REPIN_ATTEMPTS} attempts to pin it each lost to another writer, and the \
                     row still holds no usable pin, so the canary has no verdict"
                ),
            )));
        }
        swaps += 1;
        // Store-wide and atomic: two writers must not both invent a
        // fingerprint for the same contract, and a pin another writer put
        // over the row this one read is never replaced unjudged.
        let candidate = fingerprint_of(contract, live);
        let value = encode(&candidate)?;
        if store
            .write_store_meta_if_unchanged(key, seen.as_deref(), &value)
            .await
            .map_err(LamboError::Store)?
        {
            *seen = Some(value);
            return Ok((candidate, CanaryVerdict::Pinned));
        }
        *seen = store
            .read_store_meta(key)
            .await
            .map_err(LamboError::Store)?;
        pin = seen.as_deref().and_then(usable_pin);
    }
}

/// What the store's pin for `contract` says about `embedder`, read without
/// writing anything (#296). `None` when there is no usable pin: no row, or a
/// row of another canary version or with malformed vectors, which [`check`]
/// would pin again. Otherwise [`CanaryVerdict::Verified`],
/// [`CanaryVerdict::Drifted`], or [`CanaryVerdict::Unverified`] when the
/// canaries could not be embedded. A full `lambo re-embed` reads it before it
/// writes, so that a pin it cannot confirm is refused before anything is
/// written; the pin swap inside its close reads and judges the row again
/// (#304).
pub async fn compare_pin(
    store: &dyn GraphStore,
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
) -> Result<Option<CanaryVerdict>, LamboError> {
    let raw = store
        .read_store_meta(&fingerprint_key(contract))
        .await
        .map_err(LamboError::Store)?;
    let Some(pinned) = raw
        .and_then(|raw| serde_json::from_str::<Fingerprint>(&raw).ok())
        .filter(|f| f.version == CANARY_VERSION)
        .and_then(|f| f.decoded())
    else {
        return Ok(None);
    };
    Ok(Some(
        match embed_all(embedder, &CANARY_PHRASES, contract.dim).await {
            Ok(live) => verdict_against(&pinned, &live),
            Err(e) => CanaryVerdict::Unverified(e),
        },
    ))
}

/// Read and parse the labelled pairs file.
fn read_related_pairs(path: &Path) -> Result<(Vec<RelatedPair>, String), LamboError> {
    let bytes = std::fs::read(path).map_err(|e| {
        LamboError::Config(format!(
            "[embedder] related_pairs {}: cannot read it: {e}",
            path.display()
        ))
    })?;
    let sha = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let pairs: Vec<RelatedPair> = serde_json::from_slice(&bytes).map_err(|e| {
        LamboError::Config(format!(
            "[embedder] related_pairs {}: expected a JSON array of {{\"a\": .., \"b\": ..}}: {e}",
            path.display()
        ))
    })?;
    Ok((pairs, sha))
}

/// #87: the p99 cosine of the labelled pairs, embedded now.
async fn derive_threshold(
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
    pairs: &[RelatedPair],
    sha: String,
) -> Result<DerivedThreshold, String> {
    let texts: Vec<&str> = pairs
        .iter()
        .flat_map(|p| [p.a.as_str(), p.b.as_str()])
        .collect();
    let vectors = embed_all(embedder, &texts, contract.dim).await?;
    let cosines = vectors
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[a, b]| cosine64(a, b))
        .collect();
    let q = pair_quantiles(cosines).ok_or("no pairs")?;
    Ok(DerivedThreshold {
        value: q.p99,
        pairs: pairs.len(),
        source_sha256: sha,
    })
}

/// Whether a cached derivation is one an attach may run with: enough pairs,
/// a cosine in `[0, 1]`, above the random-pair floor.
fn usable(d: &DerivedThreshold, floor: Option<&PairQuantiles>) -> bool {
    d.pairs >= MIN_RELATED_PAIRS
        && d.value.is_finite()
        && (0.0..=1.0).contains(&d.value)
        && floor.is_none_or(|f| d.value > f.p99)
}

/// The threshold an attach runs with, given the (possibly updated) cached
/// derivation and the random-pair floor it must sit above.
fn effective_threshold(
    derived: Option<&DerivedThreshold>,
    floor: Option<&PairQuantiles>,
    configured: f64,
) -> (f64, ThresholdSource) {
    let Some(d) = derived else {
        return (configured, ThresholdSource::Configured);
    };
    if usable(d, floor) {
        (d.value, ThresholdSource::RelatedPairs { pairs: d.pairs })
    } else {
        tracing::warn!(
            derived = d.value,
            pairs = d.pairs,
            random_pair_p99 = floor.map(|f| f.p99),
            configured,
            "the related-pairs merge threshold is not usable (fewer than {MIN_RELATED_PAIRS} \
             pairs, or not above the random-pair floor); falling back to the contract's \
             calibrated threshold (#87) or semantic_match_threshold"
        );
        (configured, ThresholdSource::Configured)
    }
}

/// #181: the labelled-pairs merge threshold a writer attach of this store
/// runs with, read from the cached fingerprint without embedding or
/// writing anything: `Some` when `options` turn the canary on and name a
/// `related_pairs` file, and the fingerprint for `contract` holds a usable
/// derivation of that file (the same SHA-256). `None` otherwise: the
/// reader then falls back as the writer does, to the contract's calibrated
/// threshold or the configured one. A pairs file or fingerprint that cannot
/// be read is `None` with a warning, where the writer attach would refuse
/// to start. A file changed since the last writer attach is `None` until a
/// writer measures it, and a reader cannot see a canary drift, which makes
/// the writer fall back too.
pub(crate) async fn cached_merge_threshold(
    store: &dyn GraphStore,
    contract: &EmbeddingContract,
    options: &CanaryOptions,
) -> Option<f64> {
    if options.mode == CanaryMode::Off {
        return None;
    }
    let path = options.related_pairs.as_deref()?;
    let sha = match read_related_pairs(path) {
        Ok((_, sha)) => sha,
        Err(e) => {
            tracing::warn!(error = %e, "reader: using the fallback merge threshold");
            return None;
        }
    };
    let raw = match store.read_store_meta(&fingerprint_key(contract)).await {
        Ok(raw) => raw?,
        Err(e) => {
            tracing::warn!(error = %e, "reader: cannot read the embedder fingerprint; using the fallback merge threshold");
            return None;
        }
    };
    let f: Fingerprint = serde_json::from_str(&raw).ok()?;
    if f.version != CANARY_VERSION {
        return None;
    }
    f.merge_threshold
        .filter(|d| d.source_sha256 == sha && usable(d, Some(&f.random_pair)))
        .map(|d| d.value)
}

/// #181: the merge threshold a reader of a session under `contract` uses
/// for `[selection]`'s cosine signal: what a writer attach of `store` with
/// `options` and `config` runs with, from what the store has cached.
/// [`cached_merge_threshold`] first, then
/// [`super::calibration::reader_merge_threshold`]'s fallback.
pub(crate) async fn reader_merge_threshold(
    store: &dyn GraphStore,
    contract: &EmbeddingContract,
    options: &CanaryOptions,
    config: &crate::Config,
) -> f64 {
    super::calibration::reader_merge_threshold(
        cached_merge_threshold(store, contract, options).await,
        config.calibrated_merge_threshold,
        contract,
        config.semantic_match_threshold,
    )
}

/// The writer attach's check: pin, verify or skip the canary, and settle the
/// merge threshold. Returns `Err` only for a store or configuration failure;
/// a drift is [`CanaryVerdict::Drifted`] and the caller applies the mode.
pub async fn check(
    store: &dyn GraphStore,
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
    options: &CanaryOptions,
    configured_threshold: f64,
) -> Result<CanaryOutcome, LamboError> {
    check_at(
        store,
        embedder,
        contract,
        options,
        configured_threshold,
        crate::time::Timestamp::now(),
    )
    .await
}

/// [`check`] at a given time (tests drive the [`CANARY_RECHECK`] window).
pub(crate) async fn check_at(
    store: &dyn GraphStore,
    embedder: &dyn Embedder,
    contract: &EmbeddingContract,
    options: &CanaryOptions,
    configured_threshold: f64,
    now: crate::time::Timestamp,
) -> Result<CanaryOutcome, LamboError> {
    let configured = CanaryOutcome {
        verdict: CanaryVerdict::Off,
        merge_threshold: configured_threshold,
        threshold_source: ThresholdSource::Configured,
    };
    if options.mode == CanaryMode::Off {
        return Ok(configured);
    }
    let key = fingerprint_key(contract);
    // #304: `seen` is the row the fingerprint in hand came from, exactly as
    // stored: every write below lands only over it.
    let mut seen = store
        .read_store_meta(&key)
        .await
        .map_err(LamboError::Store)?;
    let stored = seen.as_deref().and_then(usable_pin);
    let related = options
        .related_pairs
        .as_deref()
        .map(read_related_pairs)
        .transpose()?;

    // Settled for this file: measured (usable or not), or inside its #191
    // backoff, so nothing would be embedded for it now.
    let cached_sha_matches = |f: &Fingerprint| match &related {
        None => true,
        Some((_, sha)) => {
            f.merge_threshold
                .as_ref()
                .is_some_and(|d| d.source_sha256 == *sha)
                || f.related_pairs_retry
                    .as_ref()
                    .is_some_and(|r| r.holds(sha, now))
        }
    };
    if let Some((f, _)) = &stored {
        let recent = f.verified_at.is_some_and(|at| {
            now >= at
                && std::time::Duration::try_from(now.duration_since(at))
                    .is_ok_and(|age| age < CANARY_RECHECK)
        });
        if recent && options.mode == CanaryMode::Warn && cached_sha_matches(f) {
            // During a backoff the cached derivation may be an older file's.
            let derived = f.merge_threshold.as_ref().filter(|d| {
                related
                    .as_ref()
                    .is_some_and(|(_, sha)| *sha == d.source_sha256)
            });
            let (merge_threshold, threshold_source) =
                effective_threshold(derived, Some(&f.random_pair), configured_threshold);
            return Ok(CanaryOutcome {
                verdict: CanaryVerdict::RecentlyVerified,
                merge_threshold,
                threshold_source,
            });
        }
    }

    let live = match embed_all(embedder, &CANARY_PHRASES, contract.dim).await {
        Ok(v) => v,
        Err(e) => {
            // Use what is cached, without re-measuring anything.
            let derived = stored
                .as_ref()
                .and_then(|(f, _)| f.merge_threshold.as_ref());
            let derived = derived.filter(|d| {
                related
                    .as_ref()
                    .is_some_and(|(_, sha)| *sha == d.source_sha256)
            });
            let (merge_threshold, threshold_source) = effective_threshold(
                derived,
                stored.as_ref().map(|(f, _)| &f.random_pair),
                configured_threshold,
            );
            return Ok(CanaryOutcome {
                verdict: CanaryVerdict::Unverified(e),
                merge_threshold,
                threshold_source,
            });
        }
    };

    let (mut fingerprint, mut verdict) =
        settle(store, &key, contract, &mut seen, stored, &live).await?;
    if matches!(verdict, CanaryVerdict::Drifted { .. }) {
        // A drifted embedder measures nothing worth caching: keep the old
        // fingerprint and the configured threshold.
        return Ok(CanaryOutcome {
            verdict,
            ..configured
        });
    }

    // A fresh pin already sat down in `settle`. Only a Verified (or a
    // related_pairs update below) needs another write.
    let mut dirty = false;
    if matches!(verdict, CanaryVerdict::Verified { .. }) {
        fingerprint.verified_at = Some(now);
        dirty = true;
    }
    // #191: a retry for another file, or for no file, is stale. The current
    // file is cached, measured, or gets its own retry below.
    if fingerprint.related_pairs_retry.as_ref().is_some_and(|r| {
        related
            .as_ref()
            .is_none_or(|(_, sha)| r.source_sha256 != *sha)
    }) {
        fingerprint.related_pairs_retry = None;
        dirty = true;
    }
    match &related {
        None => {}
        Some((pairs, sha)) => {
            let cached = fingerprint
                .merge_threshold
                .as_ref()
                .is_some_and(|d| d.source_sha256 == *sha);
            if !cached {
                if pairs.len() < MIN_RELATED_PAIRS {
                    tracing::warn!(
                        pairs = pairs.len(),
                        "[embedder] related_pairs has fewer than {MIN_RELATED_PAIRS} pairs; \
                         falling back to the contract's calibrated threshold (#87) or \
                         semantic_match_threshold"
                    );
                    // Record the unusable verdict against this file's SHA so
                    // the Warn recheck window still applies; effective_threshold
                    // refuses pairs < MIN_RELATED_PAIRS.
                    fingerprint.merge_threshold = Some(DerivedThreshold {
                        value: 0.0,
                        pairs: pairs.len(),
                        source_sha256: sha.clone(),
                    });
                    dirty = true;
                } else if let Some(r) = fingerprint
                    .related_pairs_retry
                    .as_ref()
                    .filter(|r| r.holds(sha, now))
                {
                    tracing::info!(
                        failures = r.failures,
                        next_attempt_at = %r.next_attempt_at,
                        "the related pairs are backing off after failing to embed; keeping \
                         the fallback merge threshold"
                    );
                } else {
                    let started = tokio::time::Instant::now();
                    match derive_threshold(embedder, contract, pairs, sha.clone()).await {
                        Ok(d) => {
                            tracing::info!(
                                threshold = d.value,
                                pairs = d.pairs,
                                random_pair_p99 = fingerprint.random_pair.p99,
                                "derived the merge threshold from the related pairs (#87)"
                            );
                            fingerprint.merge_threshold = Some(d);
                            fingerprint.related_pairs_retry = None;
                            dirty = true;
                        }
                        Err(e) => {
                            // #191: not cached (the next attempt may find the
                            // embedder back), but not retried at every attach
                            // either. A new file starts the count again.
                            let failures = fingerprint
                                .related_pairs_retry
                                .as_ref()
                                .filter(|r| r.source_sha256 == *sha)
                                .map_or(0, |r| r.failures)
                                .saturating_add(1);
                            let delay = PairsRetry::delay(failures);
                            // Counted from the failure, not from `now`: a
                            // slow failure (up to the embed budget) must not
                            // leave the next attach already due.
                            let failed_at = now.saturating_add(
                                SignedDuration::try_from(started.elapsed()).unwrap_or_default(),
                            );
                            let next_attempt_at = failed_at.saturating_add(
                                SignedDuration::try_from(delay)
                                    .expect("the delay is at most PAIRS_RETRY_CAP"),
                            );
                            if delay == PAIRS_RETRY_CAP {
                                // Hourly for good: likely the file, not the
                                // embedder (too large for the budget, or the
                                // wrong width).
                                tracing::warn!(
                                    error = %e,
                                    failures,
                                    %next_attempt_at,
                                    "the related pairs keep failing to embed and are retried \
                                     hourly; check that the file embeds within \
                                     {CANARY_EMBED_TIMEOUT:?}"
                                );
                            } else {
                                tracing::warn!(
                                    error = %e,
                                    failures,
                                    %next_attempt_at,
                                    "could not embed the related pairs; keeping \
                                     the fallback merge threshold and backing off"
                                );
                            }
                            fingerprint.related_pairs_retry = Some(PairsRetry {
                                source_sha256: sha.clone(),
                                failures,
                                next_attempt_at,
                                // embed_all never names a text's content;
                                // bound what an embedder's own message adds.
                                last_error: e.chars().take(LAST_ERROR_MAX).collect(),
                            });
                            dirty = true;
                        }
                    }
                }
            }
        }
    }
    // #304: the bookkeeping lands only over the row this attach judged. A
    // refused swap means another writer changed the row while this attach
    // embedded, and the pin it verified against may be gone (a re-embed
    // under another build pinned again), so the verdict is not kept: the row
    // now there is judged, with the canary vectors already in hand.
    if dirty
        && !store
            .write_store_meta_if_unchanged(&key, seen.as_deref(), &encode(&fingerprint)?)
            .await
            .map_err(LamboError::Store)?
    {
        seen = store
            .read_store_meta(&key)
            .await
            .map_err(LamboError::Store)?;
        let pin = seen.as_deref().and_then(usable_pin);
        let (_, again) = settle(store, &key, contract, &mut seen, pin, &live).await?;
        if matches!(again, CanaryVerdict::Drifted { .. }) {
            // As for the first comparison: nothing this attach measured is
            // worth keeping, and the caller applies the mode.
            return Ok(CanaryOutcome {
                verdict: again,
                ..configured
            });
        }
        // Verified: the same pin under other bookkeeping, or another pin the
        // live embedder reproduces, whose measurement is the one to report.
        // Pinned: the row held no usable pin any more and this attach
        // pinned it.
        verdict = again;
        // The stamp, retry or derivation this attach would have written is
        // dropped, not retried: it heals at a later attach. The threshold
        // derived above stays for this attach; it was measured on the live
        // embedder.
        tracing::debug!(
            "embedder canary: another writer changed the pin row during this check; the row was \
             judged again and this attach's bookkeeping was not written"
        );
    }
    let derived = fingerprint.merge_threshold.as_ref().filter(|d| {
        related
            .as_ref()
            .is_some_and(|(_, sha)| *sha == d.source_sha256)
    });
    let (merge_threshold, threshold_source) = effective_threshold(
        derived,
        Some(&fingerprint.random_pair),
        configured_threshold,
    );
    Ok(CanaryOutcome {
        verdict,
        merge_threshold,
        threshold_source,
    })
}

#[cfg(all(test, feature = "store-memory"))]
#[path = "canary_tests.rs"]
mod tests;
