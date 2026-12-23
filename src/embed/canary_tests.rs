//! #176: the canary fingerprint — pin, verify, drift, jitter, modes, the
//! #87 threshold and its cache. Deterministic: every vector comes from a
//! seeded hash of its text.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::*;
use crate::embed::EmbedError;

const DIM: usize = 64;

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A pseudo-random direction for `text`, not normalized.
fn base(text: &str) -> Vec<f64> {
    let mut seed = 0xcbf2_9ce4_8422_2325u64;
    for b in text.bytes() {
        seed = (seed ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    (0..DIM as u64)
        .map(|i| {
            let r = splitmix(seed ^ splitmix(i));
            (r >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        })
        .collect()
}

fn unit(v: Vec<f64>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.into_iter().map(|x| (x / n) as f32).collect()
}

/// Deterministic test embedder. `drift` adds that much of a second,
/// text-specific direction (a "model change"); `rel:<i>:<side>` texts share
/// the `rel:<i>` direction, so pairs of them are related but distinct.
struct Probe {
    drift: f64,
    fail: bool,
    calls: AtomicUsize,
}

impl Probe {
    fn new(drift: f64) -> Self {
        Self {
            drift,
            fail: false,
            calls: AtomicUsize::new(0),
        }
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl Embedder for Probe {
    fn dimensions(&self) -> usize {
        DIM
    }

    async fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(EmbedError::Unavailable("probe is down".into()));
        }
        let mut v = match text.strip_prefix("rel:") {
            Some(rest) => {
                let group = rest.split(':').next().unwrap_or("");
                let shared = base(&format!("rel:{group}"));
                let own = base(text);
                shared.iter().zip(&own).map(|(s, o)| s + 0.45 * o).collect()
            }
            None => base(text),
        };
        if self.drift != 0.0 {
            let d = base(&format!("drift:{text}"));
            let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            for (x, y) in v.iter_mut().zip(d) {
                *x += self.drift * n * y / (DIM as f64 / 3.0).sqrt();
            }
        }
        Ok(unit(v))
    }
}

fn contract() -> EmbeddingContract {
    EmbeddingContract {
        kind: "probe".into(),
        model: Some("m1".into()),
        dim: DIM,
    }
}

fn warn() -> CanaryOptions {
    CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: None,
    }
}

fn store() -> crate::MemoryStore {
    crate::MemoryStore::new()
}

#[tokio::test]
async fn the_first_check_pins_and_the_second_verifies() {
    let store = store();
    let probe = Probe::new(0.0);
    let first = check(&store, &probe, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert_eq!(first.verdict, CanaryVerdict::Pinned);
    assert_eq!(first.merge_threshold, 0.85);
    let raw = store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .expect("pinned");
    let fp: Fingerprint = serde_json::from_str(&raw).unwrap();
    assert_eq!(fp.vectors.len(), CANARY_PHRASES.len());
    assert_eq!(fp.random_pair.pairs, 190);
    assert!(
        fp.random_pair.p99 < 0.6,
        "unrelated canaries: {:?}",
        fp.random_pair
    );

    let second = check(&store, &probe, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    match second.verdict {
        CanaryVerdict::Verified { min_cosine, .. } => assert!(min_cosine > 0.999_999),
        other => panic!("{other:?}"),
    }
    // Verifying records when, and keeps the pinned vectors.
    let again: Fingerprint = serde_json::from_str(
        &store
            .read_store_meta(&fingerprint_key(&contract()))
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert!(again.verified_at.is_some());
    assert_eq!(again.vectors, fp.vectors);
    assert_eq!(again.pinned_at, fp.pinned_at);
}

#[tokio::test]
async fn verify_mode_never_trusts_the_recheck_window() {
    // A daemon restarted on a swapped embedder inside the window attaches
    // once and then runs for days: under verify it must embed every time.
    let store = store();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    let verify = CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: None,
    };
    let probe = Probe::new(0.0);
    check_at(&store, &probe, &contract(), &verify, 0.85, at(0))
        .await
        .unwrap();
    let first = check_at(&store, &probe, &contract(), &verify, 0.85, at(1))
        .await
        .unwrap();
    assert!(matches!(first.verdict, CanaryVerdict::Verified { .. }));
    let drifted = Probe::new(0.3);
    let out = check_at(&store, &drifted, &contract(), &verify, 0.85, at(60))
        .await
        .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Drifted { .. }),
        "{out:?}"
    );
    assert_eq!(drifted.calls(), CANARY_PHRASES.len());
}

#[tokio::test]
async fn a_recent_verification_is_trusted_and_an_old_one_is_not() {
    let store = store();
    let t0 = crate::time::Timestamp::now();
    let probe = Probe::new(0.0);
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    check_at(&store, &probe, &contract(), &warn(), 0.85, at(0))
        .await
        .unwrap();
    // The first check after a pin always embeds.
    let first = check_at(&store, &probe, &contract(), &warn(), 0.85, at(1))
        .await
        .unwrap();
    assert!(matches!(first.verdict, CanaryVerdict::Verified { .. }));
    let calls = probe.calls();

    // Inside the window: one store read, no embed, even for a drifted
    // embedder. That is the documented trade.
    let drifted = Probe::new(0.3);
    let recent = check_at(&store, &drifted, &contract(), &warn(), 0.85, at(60))
        .await
        .unwrap();
    assert_eq!(recent.verdict, CanaryVerdict::RecentlyVerified);
    assert_eq!(drifted.calls(), 0);
    assert_eq!(probe.calls(), calls);

    // Past it, the drift is caught.
    let late = CANARY_RECHECK.as_secs() as i64 + 2;
    let out = check_at(&store, &drifted, &contract(), &warn(), 0.85, at(late))
        .await
        .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Drifted { .. }),
        "{out:?}"
    );
    // A clock that went backwards is not "recent" either.
    let back = check_at(&store, &drifted, &contract(), &warn(), 0.85, at(-60))
        .await
        .unwrap();
    assert!(
        matches!(back.verdict, CanaryVerdict::Drifted { .. }),
        "{back:?}"
    );
}

#[tokio::test]
async fn a_model_change_behind_the_same_name_is_a_drift() {
    let store = store();
    check(&store, &Probe::new(0.0), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    let pinned = store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap();
    let out = check(&store, &Probe::new(0.2), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    match out.verdict {
        CanaryVerdict::Drifted { min_cosine, worst } => {
            assert!(min_cosine < CANARY_MIN_COSINE, "{min_cosine}");
            assert!(worst < CANARY_PHRASES.len());
        }
        other => panic!("{other:?}"),
    }
    // A drift never overwrites the pin it failed against.
    let after = store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap();
    assert_eq!(after, pinned);
}

#[tokio::test]
async fn numerical_jitter_is_not_a_drift() {
    let store = store();
    check(&store, &Probe::new(0.0), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    let out = check(&store, &Probe::new(0.01), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Verified { min_cosine, .. } if min_cosine >= CANARY_MIN_COSINE),
        "{out:?}"
    );
}

#[tokio::test]
async fn off_embeds_and_writes_nothing() {
    let store = store();
    let probe = Probe::new(0.0);
    let out = check(&store, &probe, &contract(), &CanaryOptions::off(), 0.85)
        .await
        .unwrap();
    assert_eq!(out.verdict, CanaryVerdict::Off);
    assert_eq!(probe.calls(), 0);
    assert!(store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn an_unreachable_embedder_is_unverified_and_pins_nothing() {
    let store = store();
    let mut probe = Probe::new(0.0);
    probe.fail = true;
    let out = check(&store, &probe, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Unverified(_)),
        "{out:?}"
    );
    assert_eq!(out.merge_threshold, 0.85);
    assert!(store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn each_contract_keeps_its_own_fingerprint() {
    let store = store();
    let other = EmbeddingContract {
        model: Some("m2".into()),
        ..contract()
    };
    check(&store, &Probe::new(0.0), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    // A different (drifted-looking) embedder under another contract pins its
    // own row rather than failing against the first.
    let out = check(&store, &Probe::new(0.3), &other, &warn(), 0.85)
        .await
        .unwrap();
    assert_eq!(out.verdict, CanaryVerdict::Pinned);
    let back = check(&store, &Probe::new(0.0), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert!(matches!(back.verdict, CanaryVerdict::Verified { .. }));
}

#[tokio::test]
async fn another_canary_version_or_a_corrupt_row_is_pinned_again() {
    let store = store();
    let key = fingerprint_key(&contract());
    check(&store, &Probe::new(0.0), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    let mut fp: Fingerprint =
        serde_json::from_str(&store.read_store_meta(&key).await.unwrap().unwrap()).unwrap();
    fp.version = CANARY_VERSION + 1;
    store
        .write_store_meta(&key, &serde_json::to_string(&fp).unwrap())
        .await
        .unwrap();
    let out = check(&store, &Probe::new(0.3), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert_eq!(out.verdict, CanaryVerdict::Pinned);

    store.write_store_meta(&key, "{not json").await.unwrap();
    let out = check(&store, &Probe::new(0.0), &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert_eq!(out.verdict, CanaryVerdict::Pinned);
}

/// A per-test directory under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lambo-canary-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_pairs(dir: &std::path::Path, n: usize, tag: &str) -> PathBuf {
    let pairs: Vec<_> = (0..n)
        .map(
            |i| serde_json::json!({"a": format!("rel:{tag}{i}:a"), "b": format!("rel:{tag}{i}:b")}),
        )
        .collect();
    let path = dir.join(format!("pairs-{tag}-{n}.json"));
    std::fs::write(&path, serde_json::to_vec(&pairs).unwrap()).unwrap();
    path
}

#[tokio::test]
async fn the_merge_threshold_is_the_p99_of_enough_related_pairs_and_is_cached() {
    let dir = Scratch::new();
    let store = store();
    let probe = Probe::new(0.0);
    let options = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(write_pairs(dir.path(), 120, "x")),
    };
    let out = check(&store, &probe, &contract(), &options, 0.85)
        .await
        .unwrap();
    assert_eq!(
        out.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 120 }
    );

    // The value is the nearest-rank p99 of the pair cosines.
    let mut cosines = Vec::new();
    for i in 0..120 {
        let a = probe.embed(&format!("rel:x{i}:a")).await.unwrap();
        let b = probe.embed(&format!("rel:x{i}:b")).await.unwrap();
        cosines.push(cosine64(&a, &b));
    }
    let expected = pair_quantiles(cosines).unwrap().p99;
    assert_eq!(out.merge_threshold, expected);
    let fp: Fingerprint = serde_json::from_str(
        &store
            .read_store_meta(&fingerprint_key(&contract()))
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert!(out.merge_threshold > fp.random_pair.p99);

    // Cached: a second attach embeds only the canaries.
    let before = probe.calls();
    let again = check(&store, &probe, &contract(), &options, 0.85)
        .await
        .unwrap();
    assert_eq!(again.merge_threshold, expected);
    assert_eq!(probe.calls() - before, CANARY_PHRASES.len());

    // A changed file is measured again.
    let changed = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), 130, "y")),
        ..options.clone()
    };
    let before = probe.calls();
    let third = check(&store, &probe, &contract(), &changed, 0.85)
        .await
        .unwrap();
    assert_eq!(
        third.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 130 }
    );
    assert_eq!(probe.calls() - before, CANARY_PHRASES.len() + 260);

    // Without the file, the configured value is back, cache or not.
    let plain = check(&store, &probe, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert_eq!(plain.threshold_source, ThresholdSource::Configured);
    assert_eq!(plain.merge_threshold, 0.85);
}

/// #181: a reader gets the writer's derived threshold from the cache, for
/// the same file only, and nothing when the canary is off, the file is
/// unreadable, too short, or not yet measured, or there is no fingerprint.
#[tokio::test]
async fn a_reader_reads_the_derivation_the_writer_cached() {
    let dir = Scratch::new();
    let store = store();
    let probe = Probe::new(0.0);
    let options = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(write_pairs(dir.path(), 120, "r")),
    };
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &options).await,
        None,
        "no fingerprint yet"
    );
    let out = check(&store, &probe, &contract(), &options, 0.85)
        .await
        .unwrap();
    assert_eq!(
        out.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 120 }
    );
    let calls = probe.calls();
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &options).await,
        Some(out.merge_threshold)
    );
    assert_eq!(probe.calls(), calls, "a reader embeds nothing");
    let config = crate::Config::default();
    assert_eq!(
        reader_merge_threshold(&store, &contract(), &options, &config).await,
        out.merge_threshold
    );

    let changed = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), 130, "s")),
        ..options.clone()
    };
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &changed).await,
        None
    );
    assert_eq!(
        reader_merge_threshold(&store, &contract(), &changed, &config).await,
        config.semantic_match_threshold,
        "falls back as the writer does before it measures the new file"
    );
    let off = CanaryOptions {
        mode: CanaryMode::Off,
        ..options.clone()
    };
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &off).await,
        None
    );
    let missing = CanaryOptions {
        related_pairs: Some("/nonexistent/lambo-pairs.json".into()),
        ..options.clone()
    };
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &missing).await,
        None
    );
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &warn()).await,
        None
    );

    let short = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), MIN_RELATED_PAIRS - 1, "t")),
        ..options
    };
    let out = check(&store, &probe, &contract(), &short, 0.85)
        .await
        .unwrap();
    assert_eq!(out.threshold_source, ThresholdSource::Configured);
    assert_eq!(
        cached_merge_threshold(&store, &contract(), &short).await,
        None,
        "a cached but unusable derivation"
    );
}

#[tokio::test]
async fn fewer_than_a_hundred_pairs_keep_the_configured_threshold() {
    let dir = Scratch::new();
    let store = store();
    let options = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(write_pairs(dir.path(), MIN_RELATED_PAIRS - 1, "z")),
    };
    let out = check(&store, &Probe::new(0.0), &contract(), &options, 0.85)
        .await
        .unwrap();
    assert_eq!(out.threshold_source, ThresholdSource::Configured);
    assert_eq!(out.merge_threshold, 0.85);
}

#[tokio::test]
async fn unrelated_pairs_never_become_the_merge_threshold() {
    // 120 "pairs" of unrelated texts: their p99 sits at the random-pair
    // floor, which a merge threshold must clear (#176 correction).
    let dir = Scratch::new();
    let pairs: Vec<_> = (0..120)
        .map(|i| serde_json::json!({"a": format!("u{i}a"), "b": format!("u{i}b")}))
        .collect();
    let path = dir.path().join("unrelated.json");
    std::fs::write(&path, serde_json::to_vec(&pairs).unwrap()).unwrap();
    let store = store();
    let options = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(path),
    };
    let out = check(&store, &Probe::new(0.0), &contract(), &options, 0.85)
        .await
        .unwrap();
    assert_eq!(out.threshold_source, ThresholdSource::Configured, "{out:?}");
}

#[tokio::test]
async fn an_unreadable_pairs_file_is_a_configuration_error() {
    let store = store();
    let options = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some("/nonexistent/lambo-pairs.json".into()),
    };
    let err = check(&store, &Probe::new(0.0), &contract(), &options, 0.85)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("related_pairs"), "{err}");
}

#[test]
fn quantiles_are_nearest_rank() {
    let q = pair_quantiles((1..=100).map(f64::from).collect()).unwrap();
    assert_eq!((q.p50, q.p90, q.p99, q.max), (50.0, 90.0, 99.0, 100.0));
    let one = pair_quantiles(vec![0.3]).unwrap();
    assert_eq!((one.p50, one.p99), (0.3, 0.3));
    assert!(pair_quantiles(Vec::new()).is_none());
}

#[test]
fn modes_parse_and_print() {
    for m in [CanaryMode::Verify, CanaryMode::Warn, CanaryMode::Off] {
        assert_eq!(m.to_string().parse::<CanaryMode>().unwrap(), m);
    }
    assert_eq!(
        " VERIFY ".parse::<CanaryMode>().unwrap(),
        CanaryMode::Verify
    );
    assert!("strict".parse::<CanaryMode>().is_err());
    assert_eq!(CanaryOptions::default().mode, CanaryMode::Off);
    assert_eq!(
        crate::embed::EmbedderConfig::default().canary,
        CanaryMode::Warn
    );
}

/// The builder gate: `verify` refuses a drifted writer attach, `warn` and the
/// operator override attach.
#[tokio::test]
async fn verify_refuses_a_drifted_attach_and_warn_attaches() {
    let store: Arc<dyn GraphStore> = Arc::new(store());
    let attach = |drift: f64, mode: CanaryMode, allow: bool, session: &'static str| {
        let store = store.clone();
        async move {
            crate::Memory::builder()
                .session(session)
                .agent("a")
                .store(store)
                .embedder(Arc::new(Probe::new(drift)) as Arc<dyn Embedder>)
                .embedding_contract(contract())
                .canary(CanaryOptions {
                    mode,
                    related_pairs: None,
                })
                .allow_embedding_mismatch(allow)
                .build()
                .await
        }
    };
    let pin = attach(0.0, CanaryMode::Verify, false, "s1").await.unwrap();
    pin.close().await.unwrap();
    assert!(store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .is_some());

    let err = match attach(0.2, CanaryMode::Verify, false, "s2").await {
        Err(e) => e,
        Ok(_) => panic!("a drifted verify attach must refuse"),
    };
    let msg = err.to_string();
    assert!(
        msg.contains("canary drifted") && msg.contains("lambo re-embed"),
        "{msg}"
    );

    for (mode, allow, session) in [
        (CanaryMode::Warn, false, "s3"),
        (CanaryMode::Verify, true, "s4"),
        (CanaryMode::Off, false, "s5"),
    ] {
        let mem = attach(0.2, mode, allow, session).await.unwrap();
        mem.close().await.unwrap();
    }
}

/// Answers every batch one vector short.
struct Short(Probe);

#[async_trait::async_trait]
impl Embedder for Short {
    fn dimensions(&self) -> usize {
        DIM
    }
    async fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.0.embed(text).await
    }
    fn batch_capacity(&self) -> usize {
        64
    }
    async fn embed_batch(
        &self,
        texts: &[&str],
        _deadline: tokio::time::Instant,
    ) -> Vec<Result<Vec<f32>, EmbedError>> {
        let mut out = Vec::new();
        for t in &texts[..texts.len().saturating_sub(1)] {
            out.push(self.0.embed(t).await);
        }
        out
    }
}

#[tokio::test]
async fn a_short_batch_leaves_the_check_unverified_and_pins_nothing() {
    let store = store();
    let short = Short(Probe::new(0.0));
    let out = check(&store, &short, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert!(
        matches!(&out.verdict, CanaryVerdict::Unverified(why) if why.contains("19 vectors for 20")),
        "{out:?}"
    );
    assert!(store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn two_sessions_racing_the_first_pin_share_one_fingerprint() {
    // The second attach must compare against the winner's pin, not invent
    // another. Pre-seed the store with a pin, then a second check with a
    // drifted embedder must see Drifted (it lost any chance to pin).
    let store = store();
    let key = fingerprint_key(&contract());
    let probe = Probe::new(0.0);
    let first = check(&store, &probe, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert_eq!(first.verdict, CanaryVerdict::Pinned);
    let winner = store.read_store_meta(&key).await.unwrap().unwrap();

    // A second "first pin" path: clear is not available, so simulate the
    // race loser by calling write_store_meta_if_absent ourselves with a
    // different payload — it must refuse — then check with a drifted probe.
    let inserted = store
        .write_store_meta_if_absent(&key, "should-not-land")
        .await
        .unwrap();
    assert!(!inserted);
    assert_eq!(
        store.read_store_meta(&key).await.unwrap().as_deref(),
        Some(winner.as_str())
    );

    let drifted = Probe::new(0.3);
    let out = check(&store, &drifted, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Drifted { .. }),
        "{out:?}"
    );
}

#[tokio::test]
async fn a_too_short_related_pairs_file_is_cached_for_the_recheck_window() {
    let dir = Scratch::new();
    let path = dir.0.join("pairs.json");
    // Fewer than MIN_RELATED_PAIRS.
    let pairs: Vec<_> = (0..10)
        .map(|i| serde_json::json!({"a": format!("rel:{i}:a"), "b": format!("rel:{i}:b")}))
        .collect();
    std::fs::write(&path, serde_json::to_string(&pairs).unwrap()).unwrap();
    let opts = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(path),
    };
    let store = store();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    let probe = Probe::new(0.0);
    let first = check_at(&store, &probe, &contract(), &opts, 0.85, at(0))
        .await
        .unwrap();
    assert_eq!(first.verdict, CanaryVerdict::Pinned);
    assert_eq!(first.merge_threshold, 0.85);
    let verified = check_at(&store, &probe, &contract(), &opts, 0.85, at(1))
        .await
        .unwrap();
    assert!(matches!(verified.verdict, CanaryVerdict::Verified { .. }));
    let calls = probe.calls();
    // Inside the window the unusable cache must still short-circuit.
    let recent = check_at(&store, &probe, &contract(), &opts, 0.85, at(60))
        .await
        .unwrap();
    assert_eq!(recent.verdict, CanaryVerdict::RecentlyVerified);
    assert_eq!(probe.calls(), calls);
}

/// #191: answers the canaries, but fails every labelled-pair text while
/// `pairs_down` is set (an embedder that is down or slow for the large file).
struct PairsDown {
    probe: Probe,
    pairs_down: std::sync::atomic::AtomicBool,
    /// How long a failing pair text hangs first (a slow embedder).
    hang: Duration,
}

impl PairsDown {
    fn new() -> Self {
        Self {
            probe: Probe::new(0.0),
            pairs_down: std::sync::atomic::AtomicBool::new(true),
            hang: Duration::ZERO,
        }
    }
    fn recover(&self) {
        self.pairs_down.store(false, Ordering::SeqCst);
    }
    fn calls(&self) -> usize {
        self.probe.calls()
    }
}

#[async_trait::async_trait]
impl Embedder for PairsDown {
    fn dimensions(&self) -> usize {
        DIM
    }

    async fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        if text.starts_with("rel:") && self.pairs_down.load(Ordering::SeqCst) {
            self.probe.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.hang).await;
            return Err(EmbedError::Unavailable("pairs embed timed out".into()));
        }
        self.probe.embed(text).await
    }
}

async fn stored_fingerprint(store: &crate::MemoryStore) -> Fingerprint {
    let raw = store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .expect("pinned");
    serde_json::from_str(&raw).unwrap()
}

// Paused: the wait is counted from the failure, so the attempt must take
// no time for the deadlines below to be exact.
#[tokio::test(start_paused = true)]
async fn failing_related_pairs_back_off_and_are_measured_once_the_embedder_recovers() {
    let dir = Scratch::new();
    let opts = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(write_pairs(dir.path(), 120, "b")),
    };
    let store = store();
    let embedder = PairsDown::new();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);

    // Attach 1: pins, fails the pairs, records a retry.
    let first = check_at(&store, &embedder, &contract(), &opts, 0.85, at(0))
        .await
        .unwrap();
    assert_eq!(first.verdict, CanaryVerdict::Pinned);
    assert_eq!(first.threshold_source, ThresholdSource::Configured);
    let retry = stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .expect("a retry is recorded");
    assert_eq!(retry.failures, 1);
    assert_eq!(retry.next_attempt_at, at(60));
    assert!(
        retry.last_error.contains("timed out"),
        "{}",
        retry.last_error
    );

    // Attach 2, inside the backoff: the canaries verify, the pairs are not
    // embedded again.
    let before = embedder.calls();
    let second = check_at(&store, &embedder, &contract(), &opts, 0.85, at(1))
        .await
        .unwrap();
    assert!(matches!(second.verdict, CanaryVerdict::Verified { .. }));
    assert_eq!(second.merge_threshold, 0.85);
    assert_eq!(embedder.calls() - before, CANARY_PHRASES.len());

    // Attach 3, inside the backoff and the recheck window: nothing embedded.
    let before = embedder.calls();
    let third = check_at(&store, &embedder, &contract(), &opts, 0.85, at(2))
        .await
        .unwrap();
    assert_eq!(third.verdict, CanaryVerdict::RecentlyVerified);
    assert_eq!(third.merge_threshold, 0.85);
    assert_eq!(embedder.calls(), before);

    // Attach 4, after next_attempt_at, with the embedder back: measured,
    // cached, and the retry cleared.
    embedder.recover();
    let before = embedder.calls();
    let fourth = check_at(&store, &embedder, &contract(), &opts, 0.85, at(60))
        .await
        .unwrap();
    assert_eq!(
        fourth.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 120 }
    );
    assert_eq!(embedder.calls() - before, CANARY_PHRASES.len() + 240);
    let fp = stored_fingerprint(&store).await;
    assert!(fp.related_pairs_retry.is_none());
    assert_eq!(fp.merge_threshold.unwrap().pairs, 120);
}

#[test]
fn the_pairs_backoff_doubles_up_to_the_cap() {
    let secs: Vec<u64> = (1..=9).map(|n| PairsRetry::delay(n).as_secs()).collect();
    assert_eq!(secs, [60, 120, 240, 480, 960, 1920, 3600, 3600, 3600]);
    assert_eq!(PairsRetry::delay(0), PAIRS_RETRY_BASE);
    assert_eq!(PairsRetry::delay(u32::MAX), PAIRS_RETRY_CAP);
}

// Paused: the wait is counted from the failure, so the attempt must take
// no time for the deadlines below to be exact.
#[tokio::test(start_paused = true)]
async fn repeated_pairs_failures_grow_the_wait() {
    let dir = Scratch::new();
    let opts = CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: Some(write_pairs(dir.path(), 120, "g")),
    };
    let store = store();
    let embedder = PairsDown::new();
    let t0 = crate::time::Timestamp::now();
    let mut now = t0;
    for (failures, wait) in [(1, 60), (2, 120), (3, 240), (4, 480)] {
        check_at(&store, &embedder, &contract(), &opts, 0.85, now)
            .await
            .unwrap();
        let retry = stored_fingerprint(&store)
            .await
            .related_pairs_retry
            .unwrap();
        assert_eq!(retry.failures, failures);
        assert_eq!(
            retry.next_attempt_at,
            now + crate::time::SignedDuration::from_secs(wait)
        );
        // One second short of the wait: still backing off, so the count
        // does not move.
        check_at(
            &store,
            &embedder,
            &contract(),
            &opts,
            0.85,
            retry.next_attempt_at - crate::time::SignedDuration::from_secs(1),
        )
        .await
        .unwrap();
        assert_eq!(
            stored_fingerprint(&store)
                .await
                .related_pairs_retry
                .unwrap()
                .failures,
            failures
        );
        now = retry.next_attempt_at;
    }
}

#[tokio::test]
async fn a_changed_pairs_file_is_measured_during_a_backoff() {
    let dir = Scratch::new();
    let store = store();
    let embedder = PairsDown::new();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    let old = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(write_pairs(dir.path(), 120, "o")),
    };
    check_at(&store, &embedder, &contract(), &old, 0.85, at(0))
        .await
        .unwrap();
    check_at(&store, &embedder, &contract(), &old, 0.85, at(1))
        .await
        .unwrap();
    assert!(stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .is_some());

    // Inside both the backoff and the recheck window, a new file is
    // measured, not trusted.
    embedder.recover();
    let new = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), 110, "n")),
        ..old.clone()
    };
    let before = embedder.calls();
    let out = check_at(&store, &embedder, &contract(), &new, 0.85, at(2))
        .await
        .unwrap();
    assert_eq!(
        out.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 110 }
    );
    assert_eq!(embedder.calls() - before, CANARY_PHRASES.len() + 220);
    assert!(stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .is_none());
}

#[tokio::test]
async fn a_new_file_that_fails_starts_its_own_count_and_never_uses_the_old_threshold() {
    let dir = Scratch::new();
    let store = store();
    let embedder = PairsDown::new();
    embedder.recover();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    let old = CanaryOptions {
        mode: CanaryMode::Warn,
        related_pairs: Some(write_pairs(dir.path(), 120, "p")),
    };
    let first = check_at(&store, &embedder, &contract(), &old, 0.85, at(0))
        .await
        .unwrap();
    assert_eq!(
        first.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 120 }
    );
    check_at(&store, &embedder, &contract(), &old, 0.85, at(1))
        .await
        .unwrap();

    // The file changes and the embedder goes down for the pairs.
    embedder.pairs_down.store(true, Ordering::SeqCst);
    let new = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), 130, "q")),
        ..old.clone()
    };
    let failed = check_at(&store, &embedder, &contract(), &new, 0.85, at(2))
        .await
        .unwrap();
    assert_eq!(failed.threshold_source, ThresholdSource::Configured);
    let fp = stored_fingerprint(&store).await;
    assert_eq!(fp.related_pairs_retry.as_ref().unwrap().failures, 1);
    // The old file's derivation is kept, but never applied to the new file,
    // also on the recheck-window shortcut.
    assert_eq!(fp.merge_threshold.unwrap().pairs, 120);
    let recent = check_at(&store, &embedder, &contract(), &new, 0.85, at(3))
        .await
        .unwrap();
    assert_eq!(recent.verdict, CanaryVerdict::RecentlyVerified);
    assert_eq!(recent.threshold_source, ThresholdSource::Configured);
    assert_eq!(recent.merge_threshold, 0.85);
}

#[tokio::test]
async fn verify_still_embeds_the_canaries_during_a_pairs_backoff() {
    let dir = Scratch::new();
    let opts = CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: Some(write_pairs(dir.path(), 120, "v")),
    };
    let store = store();
    let embedder = PairsDown::new();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    check_at(&store, &embedder, &contract(), &opts, 0.85, at(0))
        .await
        .unwrap();
    for secs in [1, 2, 30] {
        let before = embedder.calls();
        let out = check_at(&store, &embedder, &contract(), &opts, 0.85, at(secs))
            .await
            .unwrap();
        assert!(matches!(out.verdict, CanaryVerdict::Verified { .. }));
        assert_eq!(embedder.calls() - before, CANARY_PHRASES.len());
    }
}

#[test]
fn a_backoff_the_clock_moved_back_past_is_not_honoured() {
    let now = crate::time::Timestamp::now();
    let retry = PairsRetry {
        source_sha256: "s".into(),
        failures: 7,
        next_attempt_at: now + crate::time::SignedDuration::try_from(PAIRS_RETRY_CAP).unwrap(),
        last_error: String::new(),
    };
    assert!(retry.holds("s", now));
    assert!(!retry.holds("other", now));
    assert!(!retry.holds("s", now - crate::time::SignedDuration::from_secs(1)));
    assert!(!retry.holds("s", retry.next_attempt_at));
}

#[tokio::test]
async fn a_pin_written_without_the_retry_field_still_decodes() {
    let store = store();
    let probe = Probe::new(0.0);
    check(&store, &probe, &contract(), &warn(), 0.85)
        .await
        .unwrap();
    let raw = store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .unwrap();
    // A pin with no retry writes no field, as 0.7.0 did.
    assert!(!raw.contains("related_pairs_retry"), "{raw}");
    let fp: Fingerprint = serde_json::from_str(&raw).unwrap();
    assert!(fp.related_pairs_retry.is_none());
    // And with one set, it round-trips.
    let with = Fingerprint {
        related_pairs_retry: Some(PairsRetry {
            source_sha256: "abc".into(),
            failures: 2,
            next_attempt_at: crate::time::Timestamp::now(),
            last_error: "down".into(),
        }),
        ..fp
    };
    let back: Fingerprint = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
    assert_eq!(back, with);
}

#[tokio::test]
async fn a_retry_for_another_file_is_dropped() {
    let dir = Scratch::new();
    let store = store();
    let embedder = PairsDown::new();
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    let failing = CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: Some(write_pairs(dir.path(), 120, "f")),
    };
    check_at(&store, &embedder, &contract(), &failing, 0.85, at(0))
        .await
        .unwrap();
    assert!(stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .is_some());

    // A too-short file (cached as unusable, nothing embedded for it) drops
    // the other file's retry, so going back to the failing file measures it.
    let short = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), 10, "s")),
        ..failing.clone()
    };
    check_at(&store, &embedder, &contract(), &short, 0.85, at(1))
        .await
        .unwrap();
    assert!(stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .is_none());

    embedder.recover();
    let back = check_at(&store, &embedder, &contract(), &failing, 0.85, at(2))
        .await
        .unwrap();
    assert_eq!(
        back.threshold_source,
        ThresholdSource::RelatedPairs { pairs: 120 }
    );

    // No file at all drops a retry too.
    embedder.pairs_down.store(true, Ordering::SeqCst);
    let other = CanaryOptions {
        related_pairs: Some(write_pairs(dir.path(), 120, "h")),
        ..failing.clone()
    };
    check_at(&store, &embedder, &contract(), &other, 0.85, at(3))
        .await
        .unwrap();
    assert!(stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .is_some());
    let none = CanaryOptions {
        related_pairs: None,
        ..failing
    };
    check_at(&store, &embedder, &contract(), &none, 0.85, at(4))
        .await
        .unwrap();
    assert!(stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .is_none());
}

// Paused: the hang advances tokio's clock, not the test's wall time.
#[tokio::test(start_paused = true)]
async fn a_slow_pairs_failure_still_waits_the_full_delay() {
    let dir = Scratch::new();
    let opts = CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: Some(write_pairs(dir.path(), 120, "w")),
    };
    let store = store();
    // Hangs past the budget: the attempt fails at the deadline, 60 s in.
    let embedder = PairsDown {
        hang: Duration::from_secs(90),
        ..PairsDown::new()
    };
    let t0 = crate::time::Timestamp::now();
    let at = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);
    check_at(&store, &embedder, &contract(), &opts, 0.85, at(0))
        .await
        .unwrap();
    let retry = stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .unwrap();
    let budget = CANARY_EMBED_TIMEOUT.as_secs() as i64;
    assert_eq!(retry.next_attempt_at, at(budget + 60));

    // Past `now + delay` but inside the wait counted from the failure: the
    // pairs are not tried again.
    let before = embedder.calls();
    check_at(&store, &embedder, &contract(), &opts, 0.85, at(budget + 59))
        .await
        .unwrap();
    assert_eq!(embedder.calls() - before, CANARY_PHRASES.len());
}

#[tokio::test(start_paused = true)]
async fn a_pairs_failure_keeps_no_pair_text_in_the_pin() {
    let dir = Scratch::new();
    let opts = CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: Some(write_pairs(dir.path(), 120, "secret")),
    };
    let store = store();
    let embedder = PairsDown::new();
    check_at(
        &store,
        &embedder,
        &contract(),
        &opts,
        0.85,
        crate::time::Timestamp::now(),
    )
    .await
    .unwrap();
    let raw = store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
        .unwrap();
    assert!(raw.contains("related_pairs_retry"), "{raw}");
    assert!(!raw.contains("rel:secret"), "{raw}");
    let retry = stored_fingerprint(&store)
        .await
        .related_pairs_retry
        .unwrap();
    assert!(
        retry.last_error.starts_with("embedding text 1 of 240"),
        "{}",
        retry.last_error
    );
}

// ---------------------------------------------------------------------------
// #304: every write of the pin row is a swap of the row its writer read.
// ---------------------------------------------------------------------------

type Hook = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// A [`Probe`] that runs `hook` once, before its first canary phrase is
/// embedded: what another writer of the pin row does between this writer's
/// read of the row and its write.
struct Meanwhile {
    probe: Probe,
    hook: std::sync::Mutex<Option<Hook>>,
}

impl Meanwhile {
    fn new(drift: f64, hook: impl std::future::Future<Output = ()> + Send + 'static) -> Self {
        Self {
            probe: Probe::new(drift),
            hook: std::sync::Mutex::new(Some(Box::pin(hook))),
        }
    }
}

#[async_trait::async_trait]
impl Embedder for Meanwhile {
    fn dimensions(&self) -> usize {
        DIM
    }
    async fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        if CANARY_PHRASES.contains(&text) {
            let hook = self.hook.lock().unwrap().take();
            if let Some(hook) = hook {
                hook.await;
            }
        }
        self.probe.embed(text).await
    }
}

fn verify() -> CanaryOptions {
    CanaryOptions {
        mode: CanaryMode::Verify,
        related_pairs: None,
    }
}

async fn row(store: &dyn GraphStore) -> Option<String> {
    store
        .read_store_meta(&fingerprint_key(&contract()))
        .await
        .unwrap()
}

/// Whether the stored pin is the one `drift`'s build takes.
async fn pin_is_of(store: &dyn GraphStore, drift: f64) -> bool {
    matches!(
        compare_pin(store, &Probe::new(drift), &contract())
            .await
            .unwrap(),
        Some(CanaryVerdict::Verified { min_cosine, .. }) if min_cosine > 0.999_999
    )
}

/// A store with build 1's pin (`Probe::new(0.0)`), not yet verified.
async fn pinned_by_build_one() -> Arc<crate::MemoryStore> {
    let store = Arc::new(store());
    let first = check(
        store.as_ref(),
        &Probe::new(0.0),
        &contract(),
        &verify(),
        0.85,
    )
    .await
    .unwrap();
    assert_eq!(first.verdict, CanaryVerdict::Pinned);
    store
}

/// What a full re-embed under another build (`Probe::new(0.3)`) given
/// `--repin-canary` does to the pin row.
async fn another_builds_repin(store: Arc<crate::MemoryStore>) {
    let done = repin(store.as_ref(), &Probe::new(0.3), &contract(), true)
        .await
        .unwrap();
    assert!(matches!(done, Repin::Replaced { .. }), "{done:?}");
}

/// #304: the re-pin judges the row it replaces. A pin the live embedder does
/// not reproduce is kept without the opt-in and replaced with it; an absent,
/// unusable or reproduced one is replaced either way.
///
/// Mirrors `Contract.swap_repin_no_silent_replace`.
#[tokio::test]
async fn a_repin_replaces_a_pin_it_cannot_reproduce_only_when_told_to() {
    let store = pinned_by_build_one().await;
    let before = row(store.as_ref()).await;
    let kept = repin(store.as_ref(), &Probe::new(0.3), &contract(), false)
        .await
        .unwrap();
    assert!(
        matches!(kept, Repin::Kept { min_cosine, .. } if min_cosine < CANARY_MIN_COSINE),
        "{kept:?}"
    );
    assert_eq!(row(store.as_ref()).await, before, "nothing was written");

    let replaced = repin(store.as_ref(), &Probe::new(0.3), &contract(), true)
        .await
        .unwrap();
    assert_eq!(replaced, Repin::Replaced { unconfirmed: true });
    assert!(pin_is_of(store.as_ref(), 0.3).await);

    // A pin the live embedder reproduces, with and without the opt-in.
    for flag in [false, true] {
        let again = repin(store.as_ref(), &Probe::new(0.3), &contract(), flag)
            .await
            .unwrap();
        assert_eq!(again, Repin::Replaced { unconfirmed: false });
    }

    // No row, and a row with no usable pin.
    let empty = crate::MemoryStore::new();
    let first = repin(&empty, &Probe::new(0.0), &contract(), false)
        .await
        .unwrap();
    assert_eq!(first, Repin::Replaced { unconfirmed: false });
    let key = fingerprint_key(&contract());
    empty.write_store_meta(&key, "{not json").await.unwrap();
    let over = repin(&empty, &Probe::new(0.3), &contract(), false)
        .await
        .unwrap();
    assert_eq!(over, Repin::Replaced { unconfirmed: false });
    assert!(pin_is_of(&empty, 0.3).await);
}

/// #304, the direction found while modelling. A writer attach reads build
/// 1's pin and reproduces it; while it embeds, a re-embed under build 2
/// replaces the pin (`--repin-canary`). The attach's bookkeeping must not put
/// build 1's pin back, and the attach is judged against the pin now there:
/// a drift, with the canaries embedded once.
///
/// Mirrors `Contract.example_stamp_undoes_repin`,
/// `Contract.swap_attach_keeps_pin`, `Contract.example_refused_stamp_rejudges`
/// and `Contract.swap_attach_judges_stored_pin`.
#[tokio::test]
async fn an_attachs_bookkeeping_does_not_undo_a_repin() {
    let store = pinned_by_build_one().await;
    let attach = Meanwhile::new(0.0, another_builds_repin(store.clone()));
    let out = check(store.as_ref(), &attach, &contract(), &verify(), 0.85)
        .await
        .unwrap();
    assert!(
        pin_is_of(store.as_ref(), 0.3).await,
        "the re-pin is still the store's pin"
    );
    assert_eq!(
        stored_fingerprint(&store).await.verified_at,
        None,
        "the attach's stamp did not land"
    );
    assert!(
        matches!(out.verdict, CanaryVerdict::Drifted { .. }),
        "the attach is judged against the pin now there: {out:?}"
    );
    assert_eq!(out.merge_threshold, 0.85);
    assert_eq!(
        attach.probe.calls(),
        CANARY_PHRASES.len(),
        "the second look embeds nothing"
    );
}

/// The same race through the builder's gate: `verify` refuses the attach,
/// `warn` logs and attaches, and neither puts the replaced pin back.
#[tokio::test]
async fn an_attach_whose_pin_was_replaced_meanwhile_is_gated_on_the_new_pin() {
    for mode in [CanaryMode::Verify, CanaryMode::Warn] {
        let store = pinned_by_build_one().await;
        let attach = Meanwhile::new(0.0, another_builds_repin(store.clone()));
        let built = crate::Memory::builder()
            .session("s1")
            .agent("a")
            .store(store.clone() as Arc<dyn GraphStore>)
            .embedder(Arc::new(attach) as Arc<dyn Embedder>)
            .embedding_contract(contract())
            .canary(CanaryOptions {
                mode,
                related_pairs: None,
            })
            .build()
            .await;
        match (mode, built) {
            (CanaryMode::Verify, Err(e)) => {
                assert!(e.to_string().contains("canary drifted"), "{e}")
            }
            (CanaryMode::Verify, Ok(_)) => {
                panic!("verify must refuse an attach whose pin was replaced under it")
            }
            (_, Ok(mem)) => mem.close().await.unwrap(),
            (_, Err(e)) => panic!("warn attaches: {e}"),
        }
        assert!(pin_is_of(store.as_ref(), 0.3).await, "{mode}");
    }
}

/// #304: a refused stamp is not a drift when only the bookkeeping changed.
/// Another attach of the same build stamps the row while this one embeds:
/// this attach's swap is refused, the row it reads again holds the same
/// pin, and it stays verified. Its own stamp is skipped.
#[tokio::test]
async fn an_attach_whose_row_was_only_stamped_meanwhile_stays_verified() {
    let store = pinned_by_build_one().await;
    let earlier = crate::time::Timestamp::now() - SignedDuration::from_secs(5);
    let attach = Meanwhile::new(0.0, {
        let store = store.clone();
        async move {
            let other = check(
                store.as_ref(),
                &Probe::new(0.0),
                &contract(),
                &verify(),
                0.85,
            )
            .await
            .unwrap();
            assert!(matches!(other.verdict, CanaryVerdict::Verified { .. }));
        }
    });
    let out = check_at(
        store.as_ref(),
        &attach,
        &contract(),
        &verify(),
        0.85,
        earlier,
    )
    .await
    .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Verified { .. }),
        "{out:?}"
    );
    let at = stored_fingerprint(&store)
        .await
        .verified_at
        .expect("the other attach's stamp");
    assert!(at > earlier, "this attach's stamp was skipped, not written");
    assert_eq!(attach.probe.calls(), CANARY_PHRASES.len());
}

/// #304: the verdict an attach reports is the one on the pin it was
/// admitted against. A re-pin a little off the first pin, but within the
/// threshold, lands during the check, and the measurement returned is of
/// that pin, not the first.
#[tokio::test]
async fn an_attach_judged_again_reports_the_second_measurement() {
    let store = pinned_by_build_one().await;
    let attach = Meanwhile::new(0.0, {
        let store = store.clone();
        async move {
            repin(store.as_ref(), &Probe::new(0.08), &contract(), true)
                .await
                .unwrap();
        }
    });
    let out = check(store.as_ref(), &attach, &contract(), &verify(), 0.85)
        .await
        .unwrap();
    let CanaryVerdict::Verified { min_cosine, .. } = out.verdict else {
        panic!("within the threshold: {out:?}");
    };
    assert!(
        min_cosine < 0.9999,
        "the first pin's measurement was reported: {min_cosine}"
    );
    assert!(min_cosine >= CANARY_MIN_COSINE);
}

/// #304, the third blind write: an attach that read an unusable row and
/// would pin over it does not replace a pin another writer put there
/// meanwhile. It compares against that pin.
///
/// Mirrors `Contract.swap_attach_keeps_pin` and `Contract.pinRun_judged`.
#[tokio::test]
async fn an_unusable_row_is_not_overwritten_once_another_writer_pinned_it() {
    let store = Arc::new(store());
    let key = fingerprint_key(&contract());
    store.write_store_meta(&key, "{not json").await.unwrap();
    let attach = Meanwhile::new(0.0, another_builds_repin(store.clone()));
    let out = check(store.as_ref(), &attach, &contract(), &verify(), 0.85)
        .await
        .unwrap();
    assert!(
        pin_is_of(store.as_ref(), 0.3).await,
        "the other writer's pin stays"
    );
    assert!(
        matches!(out.verdict, CanaryVerdict::Drifted { .. }),
        "{out:?}"
    );
    assert_eq!(attach.probe.calls(), CANARY_PHRASES.len());
}

/// #304: the row put there meanwhile is itself unusable (another canary
/// version, with well-formed vectors). It is judged by the same test as the
/// first read, never compared: the attach swaps again and pins.
#[tokio::test]
async fn an_unusable_row_replaced_by_another_unusable_row_is_pinned_over() {
    let store = Arc::new(store());
    let key = fingerprint_key(&contract());
    store.write_store_meta(&key, "{not json").await.unwrap();
    let attach = Meanwhile::new(0.0, {
        let (store, key) = (store.clone(), key.clone());
        async move {
            // Another canary version's pin, taken from another build.
            repin(store.as_ref(), &Probe::new(0.3), &contract(), true)
                .await
                .unwrap();
            let mut other = stored_fingerprint(&store).await;
            other.version = CANARY_VERSION + 1;
            store
                .write_store_meta(&key, &serde_json::to_string(&other).unwrap())
                .await
                .unwrap();
        }
    });
    let out = check(store.as_ref(), &attach, &contract(), &verify(), 0.85)
        .await
        .unwrap();
    assert_eq!(out.verdict, CanaryVerdict::Pinned, "never compared");
    assert_eq!(stored_fingerprint(&store).await.version, CANARY_VERSION);
    assert!(pin_is_of(store.as_ref(), 0.0).await);
    assert_eq!(attach.probe.calls(), CANARY_PHRASES.len());
}

/// A [`GraphStore`] double of which the canary can reach only `store_meta`:
/// the methods given are the ones it implements, every other `store_meta`
/// method is the trait's default, and the rest of the store is unreachable.
macro_rules! store_meta_double {
    ($double:ty { $($methods:tt)* }) => {
        #[async_trait::async_trait]
        impl GraphStore for $double {
            fn capabilities(&self) -> crate::store::Capabilities {
                crate::store::Capabilities::empty()
            }
            async fn init_schema(&self) -> Result<(), crate::types::StoreError> {
                unreachable!()
            }
            async fn flush(
                &self,
                _: &crate::types::MutationBatch,
                _: Option<u64>,
            ) -> Result<(), crate::types::StoreError> {
                unreachable!()
            }
            async fn load_session(
                &self,
                _: &crate::types::SessionId,
            ) -> Result<crate::types::GraphSnapshot, crate::types::StoreError> {
                unreachable!()
            }
            async fn keyword_candidates(
                &self,
                _: &crate::types::SessionId,
                _: &[String],
                _: usize,
            ) -> Result<Vec<crate::types::Scored<crate::types::NodeId>>, crate::types::StoreError> {
                unreachable!()
            }
            async fn vector_candidates(
                &self,
                _: &crate::types::SessionId,
                _: &[f32],
                _: usize,
            ) -> Result<Vec<crate::types::Scored<crate::types::NodeId>>, crate::types::StoreError> {
                unreachable!()
            }
            async fn blast_radius(
                &self,
                _: &crate::types::SessionId,
                _: crate::types::NodeId,
                _: Duration,
                _: crate::time::Timestamp,
            ) -> Result<u64, crate::types::StoreError> {
                unreachable!()
            }
            async fn interaction_span(
                &self,
                _: &crate::types::SessionId,
                _: crate::types::NodeId,
                _: Duration,
                _: crate::time::Timestamp,
            ) -> Result<crate::types::InteractionSpan, crate::types::StoreError> {
                unreachable!()
            }
            async fn record_canonization(
                &self,
                _: &crate::types::CanonizationEvent,
                _: Option<u64>,
            ) -> Result<(), crate::types::StoreError> {
                unreachable!()
            }
            async fn interaction_span_with_window(
                &self,
                _: &crate::types::SessionId,
                _: crate::types::NodeId,
                _: Duration,
                _: crate::time::Timestamp,
                _: Duration,
            ) -> Result<crate::types::InteractionSpan, crate::types::StoreError> {
                unreachable!()
            }
            $($methods)*
        }
    };
}

/// A store whose `store_meta` is a [`crate::MemoryStore`]'s, except that
/// every conditional write loses: the row "kept changing".
struct RefusesSwaps {
    inner: crate::MemoryStore,
    swaps: AtomicUsize,
}

store_meta_double!(RefusesSwaps {
    async fn read_store_meta(&self, key: &str) -> Result<Option<String>, crate::types::StoreError> {
        self.inner.read_store_meta(key).await
    }
    async fn write_store_meta(&self, _: &str, _: &str) -> Result<(), crate::types::StoreError> {
        unreachable!("#304: no writer of the pin row writes it blind")
    }
    async fn write_store_meta_if_absent(
        &self,
        _: &str,
        _: &str,
    ) -> Result<bool, crate::types::StoreError> {
        unreachable!("#304: the pin row is written only through the swap")
    }
    async fn write_store_meta_if_unchanged(
        &self,
        _: &str,
        _: Option<&str>,
        _: &str,
    ) -> Result<bool, crate::types::StoreError> {
        self.swaps.fetch_add(1, Ordering::SeqCst);
        Ok(false)
    }
});

impl RefusesSwaps {
    async fn holding(row: Option<&str>) -> Self {
        let inner = store();
        if let Some(row) = row {
            inner
                .write_store_meta(&fingerprint_key(&contract()), row)
                .await
                .unwrap();
        }
        Self {
            inner,
            swaps: AtomicUsize::new(0),
        }
    }
}

/// #304: an attach whose swap over an unusable row keeps being refused has
/// no verdict, so it admits nothing: a transient store error after
/// [`REPIN_ATTEMPTS`] tries, which a pinned session's retry takes up again.
#[tokio::test]
async fn an_attach_that_keeps_losing_its_swap_over_an_unusable_row_fails_transiently() {
    for unusable in [None, Some("{not json")] {
        let store = RefusesSwaps::holding(unusable).await;
        let probe = Probe::new(0.0);
        let err = check(&store, &probe, &contract(), &verify(), 0.85)
            .await
            .expect_err("no verdict, so no admission");
        assert!(
            matches!(
                &err,
                LamboError::Store(crate::types::StoreError::Other(why)) if why.to_string().contains("kept changing")
            ),
            "{err:?}"
        );
        assert_eq!(store.swaps.load(Ordering::SeqCst), REPIN_ATTEMPTS);
        assert_eq!(probe.calls(), CANARY_PHRASES.len());
    }
}

/// #304: an attach that verified a pin and then keeps losing its
/// bookkeeping swap, while the pin itself stays, is still verified: the
/// stamp is skipped after one refusal, not retried.
#[tokio::test]
async fn a_verified_attach_whose_stamp_is_refused_keeps_its_verdict_when_the_pin_stays() {
    let pinned = pinned_by_build_one().await;
    let store = RefusesSwaps::holding(row(pinned.as_ref()).await.as_deref()).await;
    let out = check(&store, &Probe::new(0.0), &contract(), &verify(), 0.85)
        .await
        .unwrap();
    assert!(
        matches!(out.verdict, CanaryVerdict::Verified { .. }),
        "{out:?}"
    );
    assert_eq!(store.swaps.load(Ordering::SeqCst), 1);
}

/// #304: a re-pin whose swap keeps being refused gives up after
/// [`REPIN_ATTEMPTS`] reads and conditional writes, having embedded the
/// canaries once and written nothing.
#[tokio::test]
async fn a_repin_that_keeps_losing_its_swap_gives_up() {
    let pinned = pinned_by_build_one().await;
    let before = row(pinned.as_ref()).await;
    let store = RefusesSwaps::holding(before.as_deref()).await;
    let probe = Probe::new(0.0);
    let err = repin(&store, &probe, &contract(), false)
        .await
        .expect_err("the pin kept changing");
    assert!(
        matches!(&err, LamboError::Config(why) if why.contains("kept changing")),
        "{err:?}"
    );
    assert_eq!(store.swaps.load(Ordering::SeqCst), REPIN_ATTEMPTS);
    assert_eq!(probe.calls(), CANARY_PHRASES.len());
    assert_eq!(row(&store).await, before);
}

/// A store whose `store_meta` is the shared [`crate::MemoryStore`]'s, except
/// that `hook` runs once, when the first conditional write arrives and before
/// it is applied: what another writer of the pin row does between this
/// writer's read of the row and its swap.
struct SwapsAfter {
    inner: Arc<crate::MemoryStore>,
    hook: std::sync::Mutex<Option<Hook>>,
    swaps: AtomicUsize,
}

impl SwapsAfter {
    fn new(
        inner: &Arc<crate::MemoryStore>,
        hook: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Self {
        Self {
            inner: inner.clone(),
            hook: std::sync::Mutex::new(Some(Box::pin(hook))),
            swaps: AtomicUsize::new(0),
        }
    }
}

store_meta_double!(SwapsAfter {
    async fn read_store_meta(&self, key: &str) -> Result<Option<String>, crate::types::StoreError> {
        self.inner.read_store_meta(key).await
    }
    async fn write_store_meta(&self, _: &str, _: &str) -> Result<(), crate::types::StoreError> {
        unreachable!("#304: no writer of the pin row writes it blind")
    }
    async fn write_store_meta_if_unchanged(
        &self,
        key: &str,
        expected: Option<&str>,
        value: &str,
    ) -> Result<bool, crate::types::StoreError> {
        self.swaps.fetch_add(1, Ordering::SeqCst);
        let hook = self.hook.lock().unwrap().take();
        if let Some(hook) = hook {
            hook.await;
        }
        self.inner
            .write_store_meta_if_unchanged(key, expected, value)
            .await
    }
});

/// #304: a writer attach of the same build stamps the row between the
/// re-pin's read and its swap. The swap is refused, the stamped row is read
/// and judged, and the second swap replaces it.
///
/// Mirrors `Contract.example_stamp_refuses_old_read`.
#[tokio::test]
async fn a_repin_whose_row_is_stamped_before_its_swap_reads_it_again_and_replaces_it() {
    let inner = pinned_by_build_one().await;
    let store = SwapsAfter::new(&inner, {
        let inner = inner.clone();
        async move {
            let stamped = check(
                inner.as_ref(),
                &Probe::new(0.0),
                &contract(),
                &verify(),
                0.85,
            )
            .await
            .unwrap();
            assert!(matches!(stamped.verdict, CanaryVerdict::Verified { .. }));
            assert!(stored_fingerprint(&inner).await.verified_at.is_some());
        }
    });
    let probe = Probe::new(0.0);
    let done = repin(&store, &probe, &contract(), false).await.unwrap();
    assert_eq!(done, Repin::Replaced { unconfirmed: false });
    assert_eq!(store.swaps.load(Ordering::SeqCst), 2);
    assert_eq!(probe.calls(), CANARY_PHRASES.len());
    assert_eq!(
        stored_fingerprint(&inner).await.verified_at,
        None,
        "the row is the fresh pin, not the stamped one"
    );
}

/// #304: another build's pin lands between the re-pin's read and its swap.
/// The row read first was one the live embedder reproduced; that judgement
/// does not carry over to the row now there. Without the opt-in it is kept,
/// and with it it is replaced and reported as unconfirmed.
///
/// Mirrors `Contract.swap_repin_no_silent_replace` and
/// `Contract.pinRun_judged`.
#[tokio::test]
async fn a_repin_judges_again_a_pin_written_before_its_swap() {
    for flag in [false, true] {
        let inner = pinned_by_build_one().await;
        let theirs = Arc::new(std::sync::Mutex::new(None));
        let store = SwapsAfter::new(&inner, {
            let (inner, theirs) = (inner.clone(), theirs.clone());
            async move {
                another_builds_repin(inner.clone()).await;
                let now = row(inner.as_ref()).await;
                *theirs.lock().unwrap() = now;
            }
        });
        let probe = Probe::new(0.0);
        let done = repin(&store, &probe, &contract(), flag).await.unwrap();
        let theirs = theirs.lock().unwrap().clone();
        assert!(theirs.is_some(), "the other build pinned");
        if flag {
            assert_eq!(done, Repin::Replaced { unconfirmed: true });
            assert_eq!(store.swaps.load(Ordering::SeqCst), 2);
            assert!(pin_is_of(inner.as_ref(), 0.0).await);
        } else {
            assert!(
                matches!(done, Repin::Kept { min_cosine, .. } if min_cosine < CANARY_MIN_COSINE),
                "{done:?}"
            );
            assert_eq!(store.swaps.load(Ordering::SeqCst), 1);
            assert_eq!(
                row(inner.as_ref()).await,
                theirs,
                "their pin is left as it is"
            );
        }
        assert_eq!(probe.calls(), CANARY_PHRASES.len());
    }
}

/// An adapter that keeps every `store_meta` default, so it keeps no row.
struct KeepsNoRows;

store_meta_double!(KeepsNoRows {});

/// #304: a writer attach over an adapter that keeps the `store_meta`
/// defaults is admitted in every mode and with any pairs file, as before the
/// swap. It pins, and with a pairs file it then updates the row it believes
/// it inserted; the default swap answers that the row is gone, not with an
/// error that would refuse every attach for good.
#[tokio::test]
async fn an_attach_over_a_store_that_keeps_no_store_meta_is_admitted() {
    let dir = Scratch::new();
    for mode in [CanaryMode::Warn, CanaryMode::Verify] {
        for pairs in [0, 3, 120] {
            let options = CanaryOptions {
                mode,
                related_pairs: (pairs > 0).then(|| write_pairs(dir.path(), pairs, "k")),
            };
            let out = check(&KeepsNoRows, &Probe::new(0.0), &contract(), &options, 0.85)
                .await
                .unwrap_or_else(|e| panic!("{mode}, {pairs} pairs: {e:?}"));
            assert_eq!(out.verdict, CanaryVerdict::Pinned, "{mode}, {pairs} pairs");
            let source = if pairs < MIN_RELATED_PAIRS {
                ThresholdSource::Configured
            } else {
                ThresholdSource::RelatedPairs { pairs }
            };
            assert_eq!(out.threshold_source, source, "{mode}, {pairs} pairs");
        }
    }
}

/// An adapter from before #304: it keeps rows and does not implement the
/// swap.
struct RowsWithoutSwap(Arc<crate::MemoryStore>);

store_meta_double!(RowsWithoutSwap {
    async fn read_store_meta(&self, key: &str) -> Result<Option<String>, crate::types::StoreError> {
        self.0.read_store_meta(key).await
    }
});

/// #304: an adapter that returns rows and keeps the default swap fails the
/// attach that has to update one, rather than dropping the write.
#[tokio::test]
async fn an_attach_over_a_store_with_rows_and_no_swap_fails_loudly() {
    let inner = pinned_by_build_one().await;
    let before = row(inner.as_ref()).await;
    let err = check(
        &RowsWithoutSwap(inner.clone()),
        &Probe::new(0.0),
        &contract(),
        &verify(),
        0.85,
    )
    .await
    .expect_err("the stamp needs the swap");
    assert!(
        matches!(
            &err,
            LamboError::Store(crate::types::StoreError::Capability(why))
                if why.contains("write_store_meta_if_unchanged")
        ),
        "{err:?}"
    );
    assert_eq!(row(inner.as_ref()).await, before);
}
