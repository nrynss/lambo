# Evaluation set baselines (#190)

Runs of `examples/eval_measure` over the set in `fixtures/eval/` (v0: agent labels plus the owner's rulings on the five review items; see `fixtures/eval/README.md`). No item awaits owner review.

**v0 is a development and regression set.** Its `held_out` split shares subjects with `dev` and has been read after every change since October 2026, so no number below is held-out evidence, whatever the split is called (`fixtures/eval/README.md`, "What v0 is, and is not"). The numbers are here to develop against and to see that a later change did not make things worse.

## Runs

| File | Embedder | Where |
|---|---|---|
| `runs/bge-m3-candle-cpu.json` | candle BGE-M3, CPU, 1024 dims, `BAAI/bge-m3@5617a9f…`, weights sha256 `68440cc1b73b…` | Apple M3 Pro (6 performance and 6 efficiency cores, 18 GB), macOS 26.7.3, `RAYON_NUM_THREADS=6`, no accelerator used; 2026-12-26; one cold run (no cached vectors), offline from the local hub cache; `embed_secs` times the export as the canary embeds it |

**The run file was replaced on 2026-12-26, and the machine changed with it.** The run before it was taken on 2026-10-23 on a Linux box with 8 vCPU, when the files held 403 pairs and 204 answerable queries. The files now hold 547 pairs and 262 answerable queries, and this run measures all of them, with the code of commit `c230052a`. The weights are the same file. Where the two runs measure the same items they agree to the fourth decimal: the 120 unrelated pairs and the 106 no-answer queries have the same quantiles in both, the 107 related-distinct pairs outside the identifier family have the same p99 and the same share at 0.85, the quantiles of the canary floor differ by less than 0.0000001, and the export's p99 is 0.98921 in both. So the differences below come from the added items, not from the machine. Only the timing is the machine's. The earlier run is `git show 8d2269a9:evidence/eval-set/runs/bge-m3-candle-cpu.json`; a document that quotes 204 answerable queries or 403 pairs quotes that one.

| | Run of 2026-10-23 | Run of 2026-12-26 |
|---|---:|---:|
| Pairs: paraphrase, related-distinct, unrelated | 110, 173, 120 | 118, 309, 120 |
| Answerable and no-answer queries | 204, 106 | 262, 106 |
| Export: pairs, p99 (raw) | 173, 0.989 | 173, 0.989 |
| Export embedded in (346 texts) | 62.6 s | 46.4 s |
| Related-distinct p50, p99 (raw) | 0.837, 0.989 | 0.894, 0.990 |
| hit@1, nDCG@10, all answerable (self) | 0.7794, 0.8764 | 0.7634, 0.8545 |
| hit@1, nDCG@10, `dev` (self) | 0.8080, 0.8931 | 0.7879, 0.8654 |
| hit@1, nDCG@10, `held_out` (self) | 0.7342, 0.8500 | 0.7216, 0.8359 |
| Gate τ; `held_out` answerable kept; no-answer abstained (self) | 0.532; 81%; 41% | 0.518; 84%; 38% |

## What the baseline says

Two framings: **raw** (the texts as given, which is what `[embedder] related_pairs` embeds) and **self** (`"{t} — {t}"`, what a one-concept `lambo_derive` stores). Queries are always bare, as `lambo_recall` embeds them. Cosine quantiles are nearest rank, as the canary computes them.

### Pairs (#87, #176, #181, #198)

| Framing | Label | n | p05 | p50 | p95 | p99 |
|---|---|---:|---:|---:|---:|---:|
| raw | paraphrase | 118 | 0.8279 | 0.9228 | 0.9760 | 0.9840 |
| raw | related_distinct | 309 | 0.6133 | 0.8938 | 0.9863 | 0.9902 |
| raw | unrelated | 120 | 0.3423 | 0.4533 | 0.5338 | 0.5419 |
| self | paraphrase | 118 | 0.8163 | 0.9203 | 0.9728 | 0.9853 |
| self | related_distinct | 309 | 0.6120 | 0.8945 | 0.9881 | 0.9917 |
| self | unrelated | 120 | 0.3451 | 0.4605 | 0.5257 | 0.5380 |

The related-distinct rows now hold the 136 pairs added for #198 (below), all of the identifier family, which is why their median rose from 0.837 to 0.894: 202 of the 309 are identifier pairs, against 66 of 173 before.

- **#87.** `related_pairs` pointed at `fixtures/eval/related_pairs.json` (173 pairs, without the #198 ones) derives a threshold of **0.989** (p99), as before. It meets the count rule and clears the canary's random-pair floor (p99 0.524) (`threshold_rules_met`). Whether the canary gets to apply it depends on embedding the file inside its timeout (`within_canary_timeout`; see below). At 0.989 only 1 of 118 paraphrases (0.8%) would still merge: on this set, the p99 rule turns semantic merging almost off.
- **The default 0.85** is reached by 56% (raw) / 62% (self) of all 309 related-distinct pairs and by 89% / 86% of the paraphrases. Most of those related-distinct pairs are identifier pairs, which #193's guard refuses before any threshold applies.
- **Without the identifier family** (107 pairs, the same ones as in the earlier run), the related-distinct p99 is 0.955 (raw) / 0.960 (self); 22% / 14% of paraphrases sit above it, and 21% / 22% of those related-distinct pairs are at or above 0.85.
- Share at or above 0.85 by family (raw): identifier 75%, quantity 67%, repository 25%, correction 17%, polarity 14%, topic-neighbour 11%, exception 8%; paraphrase rewording 93%, terse 70%, same-event 63% (5 of 8).

### Canary timing (#191)

`eval_measure` embeds the export as the canary's `embed_all` does: every pair's `a` then `b` in file order, duplicates included (**346 texts** for the 173 pairs), in batches of the embedder's capacity, timed as one pass and never from the cache. On the machine of this run that took **46.4 s**, inside `CANARY_EMBED_TIMEOUT` of 60 s (`within_canary_timeout: true`), with six threads and a `lambo serve` of another session running beside it. On the Linux box of the earlier run the same 346 texts took 62.6 s (68.0 s and 70.2 s for the earlier 172- and 170-pair exports), over the timeout, and four earlier runs that embedded only the 274 distinct texts took 59.3 s, 59.2 s, 65.3 s and 62.1 s. So whether a related_pairs file of this size fits the canary on CPU depends on the machine; a slower one overruns, and that is the case #191's backoff is for.

### Retrieval over the 100-concept corpus (#173)

Grade-2 hit and graded nDCG, answerable queries only:

| Framing | Slice | n | hit@1 | hit@5 | hit@10 | MRR | nDCG@10 |
|---|---|---:|---:|---:|---:|---:|---:|
| self | all | 262 | 0.7634 | 0.9122 | 0.9427 | 0.8317 | 0.8545 |
| self | dev | 165 | 0.7879 | 0.9152 | 0.9333 | 0.8459 | 0.8654 |
| self | held_out | 97 | 0.7216 | 0.9072 | 0.9588 | 0.8076 | 0.8359 |
| self | vocabulary-mismatch | 48 | 0.6250 | 0.7500 | 0.8333 | 0.6933 | 0.7154 |
| self | exact-identifier | 29 | 0.7931 | 0.9655 | 1.0000 | 0.8632 | 0.8885 |
| raw | all | 262 | 0.7748 | 0.9313 | 0.9618 | 0.8412 | 0.8655 |
| raw | held_out | 97 | 0.7423 | 0.9278 | 0.9691 | 0.8179 | 0.8473 |

The 58 queries added on 2026-10-27 are vocabulary-mismatch (12 to 48), rationale (8 to 17) and contrast (23 to 36) ones. Only the first kind is harder for a vector alone: the vocabulary-mismatch row fell from hit@1 0.8333 on 12 queries to 0.6250 on 48, while the rationale row rose from 0.8750 to 0.8824 and the contrast row from 0.8261 to 0.8889, and the exact-identifier row, the same 29 queries, did not move.

True-recall band (bare query against each grade-2 concept, self-framed): p05 0.440, p50 0.598, p95 0.726 (n 267). A query against a concept graded irrelevant to it (self-framed, `dev`, 23,707 pairs): p50 0.359, p99 0.539.

### Abstention (#174)

Top-1 cosine, self-framed corpus: answerable p50 0.609 (dev) / 0.586 (`held_out`); no-answer p50 0.532 / 0.542. A split-conformal top-1 gate tuned on dev answerable at α = 0.10 gives τ = 0.518; on `held_out` it keeps 84% of answerable queries (raw: 88%) and abstains on 38% of no-answer queries (12 of 32; raw: 11 of 32). A cosine-only gate separates the two poorly on this corpus, which is near-domain by construction. These are development numbers: the 32 `held_out` no-answer queries are too few for #174, they were written to have no answer, and the split leaks. The measurement meant for #174 is the one on the blind slice, made on 2026-12-26 with the outcome "cannot say" (`evidence/issue-190-blind/README.md`); that one sets its bar from no-answer questions, which this gate does not.

## The #198 pairs (2026-10-27)

The set gained 144 pairs for #198 after the earlier run (see `fixtures/eval/README.md`, "Added for #198"): 62 `supersedes`, 74 `distinct_entity` (two of them relabelled from `supersedes` by the owner) in the suspected-supersession trigger's regime and 8 `same-event` paraphrases, all refused by the identifier guard and typed with `concept_types`. The run of 2026-10-23 measured the 403-pair set without them; the run of 2026-12-26 measures them, and its pair tables lean towards the identifier family for that reason. The #198 pairs are kept out of the export (owner decision, 2026-10-27), so it is still the 173 pairs that both runs' canary timing and threshold are for: the identifier guard refuses every one of them before any threshold applies, so they barely move the threshold the export derives (BGE-M3 p99 0.98921 with them out, 0.98934 with them in) while they pushed the canary's embed of the export from 62.6 s to 87.6 s on the Linux box of the earlier run, past its 60 s timeout. Neither of those two with-them-in numbers was measured again here. No run here measures the trigger: tuning its masked token Jaccard and reporting its precision per embedder are #198's own work. When it does, precision counts a flagged `supersedes` pair as a true positive and a flagged `distinct_entity` or `same-event` pair as a false positive (owner decision, 2026-10-27: a "possibly superseded" warning on two records of one event would mislead a reader), per split, over the in-regime pairs.

## Adding a run

```text
LAMBO_EMBEDDER=candle LAMBO_EMBED_DEVICE=cpu \
  cargo run --release --features embed-candle --example eval_measure -- \
  --cache /tmp/vectors.jsonl --out evidence/eval-set/runs/<name>.json
# the export is always embedded afresh for its timing, cache or not;
# --export-only stops after it.
```

The run of 2026-12-26 was made from the root of the repository, offline and with nothing else in the environment:

```text
cargo build --locked --release --features embed-candle --example eval_measure
env -i HOME="$HOME" PATH="$PATH" HF_HUB_OFFLINE=1 RAYON_NUM_THREADS=6 \
  LAMBO_EMBEDDER=candle LAMBO_EMBED_DEVICE=cpu \
  EVAL_EMBEDDER_CONFIG=evidence/issue-190-blind/embedder.toml \
  target/release/examples/eval_measure --out evidence/eval-set/runs/bge-m3-candle-cpu.json
```

It took 376 s in all. `evidence/issue-190-blind/embedder.toml` sets `kind = "candle"`, `device = "cpu"` and `offline = true`, so the weights come from the local hub cache or the run stops.

The run file records only the fields that name the model (kind, dim,
model, device, repo, revision, weights file, the candle identity with any
local weights directory replaced by `<local>`): no URL, credential or path.
`--cache` holds vectors keyed by hashes and `--detail` per-item cosines and
rankings; neither belongs in the repository.
