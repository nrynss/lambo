# Plan: the first measurement on the blind slice (#190, for #174)

Written and committed before any embedding, cosine or recall result was computed for a text of `fixtures/eval/blind/`, on either side, with any embedder but the fixture one. Nothing in this file may change after the calibration run is committed. A change before that is a new commit that says what changed and why.

The slice is labelled by two models of one family (Claude); model labels, not audited. Every number that comes out of this plan carries that sentence, and the two weaknesses of section 11 of `fixtures/eval/blind/PROTOCOL.md`: the sessions of the writers and the labellers held standing agent rules that state facts about the project, and 20 of the 602 questions do not stand alone.

**What had been run when this was written.** The code is commit `c230052a`. Its tests (`tests/eval_blind_measure.rs`) measure slices made up in the test and embed no text of the slice. `eval_measure --set blind` was run on a slice of invented texts, both sides, with the fixture embedder and with the real one. It was run once on the calibration side of the real slice with the fixture embedder, whose vectors are a hash of the text and carry nothing of its meaning, to see that the files load and that the counts are those of section 3; that output was not kept. The real embedder was run on the v0 development set (`evidence/eval-set/`, commit `9b7b1b34`). The evaluation side of the real slice has not been given to any embedder, and no question of either side was printed or read for this work: the code and the checks use ids, sides, kinds and groups only.

## 1. The question

Can a bar on the best cosine tell "nothing stored answers this" (#174) on questions nobody tuned on? A negative answer is a result. Nothing in the engine and no constant changes because of what comes out, whatever it is.

## 2. The rule that is measured

**Score.** The score of a question is the highest cosine between the bare question, embedded as `lambo_recall` embeds a query, and a concept of the question's own side. A concept is embedded in two framings: `raw`, the text as it is, and `self`, the text as `"{t} — {t}"`, which is what a one-concept `lambo_derive` stores. **`self` is the main framing and decides**, because that is what a store holds; `raw` is reported beside it and decides nothing.

**Own side only.** A question is scored against the concepts of its own side: 65 on the calibration side, 96 on the evaluation side. So a calibration run embeds no evaluation text at all, and no evaluation question is scored against a concept that calibration questions lean on. This has a cost, and it is not corrected: the best of 96 cosines tends to be higher than the best of 65, so the bar meets somewhat higher scores on the evaluation side, and more false answers there can come from the size of the corpus alone. A real bar is used the same way, on a store that has grown since it was set. The labellers read the whole corpus for every question, so `no_answer` holds for either corpus.

**Questions.** Only questions of kind `no_answer`, `answerable` and `disputed` are embedded. `partial` and `cross_side` questions are in no class; they are counted and never scored.

**Bar.** Let s(1) ≤ ... ≤ s(n) be the scores of the agreed `no_answer` questions of the calibration side. The bar is s(k) with k = ⌈(n + 1)(1 − α)⌉ and α = 0.10, computed in whole numbers as ⌈9(n + 1)/10⌉. For n = 124 that is **k = 113**: the 113th smallest score. A question whose score is **at or below** the bar is "nothing stored"; one above it is answered. A score equal to the bar is refused. If k were larger than n (n under 9) there would be no bar and every question would be refused; that cannot happen with these counts.

**What the bar promises.** If the calibration scores and the score of a new `no_answer` question are exchangeable, the chance that the new one is above the bar is at most α = 0.10, and at least 0.10 − 1/125 when no two scores are equal. That is an average over calibration sets. For this one bar the rate can be higher: with 124 exchangeable scores it is above 0.15 with a chance of about 3%, and above 0.20 with a chance of about 0.06%. **The assumption does not hold here**, in three ways that are known beforehand: questions come in groups (124 questions from 30 groups on the calibration side), and questions of one group are alike; the evaluation side is other subjects, by design; and the two corpora differ in size, as said above. The measurement is there to see what is left of the promise.

**Errors.** A **false answer** is a `no_answer` question above the bar. A **lost answer** is an answerable question at or below it. They are always given together: a bar that refuses everything has no false answer.

## 3. Four counts, and which bar

| Count | `no_answer` | answerable | Calibration: n, k | Evaluation questions |
|---|---|---|---|---|
| `agreed` (main) | agreed `no_answer` | agreed `answerable` | 124, 113 | 138 and 26 |
| `disputes_as_no_answer` | agreed, and every `disputed` | agreed | 136, 124 | 170 and 26 |
| `disputes_as_answerable` | agreed | agreed, and every `disputed` | 124, 113 | 138 and 58 |
| `agreed_standing_alone` | agreed, without the 20 of section 11 | the same | 123, 112 | 130 and 25 |

**One bar decides:** the bar of the `agreed` count, s(113) of 124, is used in all four counts, and only these four results enter the conclusion. Beside each, the same count is given under the bar of its own calibration questions (the n and k of the table; for `disputes_as_answerable` that is the same bar). Those numbers are reported and decide nothing.

**If the four counts under the one bar do not lead to one outcome, there is no conclusion**, and the result is called "cannot say".

## 4. Intervals

Every error rate comes with its count, the number of questions, the number of groups they come from, and a 95% interval. The interval is the hull of two:

- **Resampling whole groups.** The groups that hold a question of the class are drawn with replacement, as many as there are, 10,000 times, with SplitMix64 from the seed 1901742026; the statistic is errors over questions in the drawn groups; the interval runs from the 250th to the 9,750th smallest value. This is the interval that respects the groups.
- **Exact binomial (Clopper-Pearson)**, with every question counted as independent. It is too narrow when questions of a group stand or fall together. It is there because resampling shows no spread at all when no error was seen, or nothing but errors: 0 of 26 would get the interval 0 to 0, and it is 0 to 0.132.

With fewer than two groups the interval is 0 to 1: one group says nothing about the spread between subjects.

## 5. What each outcome is called

The outcome is read on the **evaluation side**, in the `self` framing, under the one bar of section 3. For one count, with F the interval of the false-answer rate and L the interval of the lost-answer rate:

- **"works"**: the upper end of F is at most 0.20, and the upper end of L is at most 0.20.
- **"does not work"**: the lower end of F is above 0.20, or the lower end of L is above 0.20.
- **"cannot say"**: anything else.

The result is **"the bar works"** when all four counts say "works", **"the bar does not work"** when all four say "does not work", and **"cannot say"** in every other case. `eval_measure` computes these words itself (`verdict` and `conclusion` in `examples/eval_measure/blind_measure.rs`), so no reading of the numbers is left for afterwards.

**Why 0.20, for both.** The promise for false answers is α = 0.10 on average. A bar set from 124 exchangeable scores has a true rate above 0.20 about once in 1,600 times, so a rate shown to be above 0.20 means the promise failed on new questions, and not that this calibration set was unlucky; and 0.20, twice the promised rate, is about the least that 138 questions can separate from 0.10: a bar that truly holds 0.10 passes this limit about nine times in ten. #174 as it can be read on this machine names no limit for lost answers, so the same number is used: a gate that hides more than one in five of the answers the memory holds is not worth its false-answer promise, and no stricter limit could be shown with 26 questions. The limits are fixed here and are not a recommendation for a product constant.

**What the counts alone put out of reach.** These follow from the exact interval, which is the narrower of the two; the group interval can only make an outcome harder to reach.

| Evaluation side, one bar | "works" needs at most | "does not work" needs at least |
|---|---|---|
| False answers, `agreed` and `disputes_as_answerable` (138) | 18 | 38 |
| False answers, `disputes_as_no_answer` (170) | 23 | 45 |
| False answers, `agreed_standing_alone` (130) | 16 | 36 |
| Lost answers, `agreed` and `disputes_as_no_answer` (26) | 1 | 10 |
| Lost answers, `disputes_as_answerable` (58) | 5 | 19 |
| Lost answers, `agreed_standing_alone` (25) | 0 | 10 |

So **"the bar works" needs no lost answer among the 25 answerable questions that stand alone**, at most 5 among the 58 with the disputes, and at most 16 false answers among 130. If the bar truly held 10% false answers and questions were independent, the chance of at most 18 in 138 would be about 90%, and of at most 16 in 130 about 85%. If it truly lost 5% of the answers, the chance of losing none of 25 would be 28%; at 2%, 60%. **A bar that loses a few answers in a hundred can therefore easily come out as "cannot say": this slice can show that a bar fails, and can hardly show that it works.** Between 2 and 9 lost answers of 26 the result is "cannot say" whatever the false answers are, unless the false answers alone show a failure.

**What 26 and 12 answerable questions cannot show at all.** The 26 answerable questions of the evaluation side come from 12 groups, one of which holds 9 of them (9, 3, 3, 2, 2 and seven of 1). If the questions of a group stand or fall together they are worth about 6 independent questions (26² / Σm² = 676 / 114), and 0 lost of 6 has an upper end of 0.46. So a "works" from this slice rests on the questions of one group being at least partly independent, which resampling 12 groups tests only weakly. If the outcome is "the bar works", the report says it in these words: "the bar works on this slice, as far as 26 answerable questions from 12 groups can show; with the groups as the unit, a lost-answer rate up to 0.46 is not excluded". The 12 answerable questions of the calibration side come from 6 groups (4, 3, 2, 1, 1, 1); with none lost their interval still reaches 0.265, so they could never show a rate under 0.20.

**No outcome is drawn from the calibration side.** Its `no_answer` questions set the bar, so its false answers are 11 of 124 by construction (fewer if scores tie at the bar), and its 12 answerable questions are too few. Its numbers are reported with the words "in sample" and are not given an outcome word.

**The `raw` framing** gets the same words, reported beside `self`. If it differs, the report says so in one sentence and the `self` result stands.

## 6. What is reported, for each side

1. The side, the model ids of the two labellers and of the question writer, the label sentence and the weaknesses.
2. The bars: n, k and the value, for the four counts and both framings.
3. False answers and lost answers, together, in the four counts under the one bar, and under each count's own bar: count, questions, rate, groups, the interval, and its two parts.
4. Counts of `partial` and `cross_side` questions, which are in no class, of `disputed` ones, and of the questions that do not stand alone.
5. Quantiles of the best cosine of the `no_answer`, `answerable` and `disputed` questions.
6. Retrieval on the agreed answerable questions, over the concepts of their own side: hit@1, hit@5 and MRR, once with the concepts both labellers graded 2 as relevant and once with those either did (section 7 of the protocol), each on the questions that have such a concept, with the number that have none. Concepts with equal cosines are ranked by id. Given for `agreed` and for `agreed_standing_alone`. Retrieval decides nothing here.
7. On the evaluation side only: the outcome word of each count and the conclusion.

No output file holds the text of a question or a concept, only ids and numbers. The evaluation run writes no per-question file: `--detail` is refused with `--evaluation`.

## 7. Embedder, environment, commands

**Embedder.** Kind `candle`, BGE-M3, 1024 dimensions. Weights: `model.safetensors` of the hub repository `nrynss/bge-m3-f16-safetensors` at `main`, which the local cache resolves to snapshot `bbec9a2ac6e222e16afffd65d7886b16329093db`, an f16 cast of `BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181`; SHA-256 of the file `68440cc1b73b9af8ab85ecdc138b51877493ffbcec92a0a16e5d7e518eb22908`, which lambo checks before loading. The report must show the identity `BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181 model.safetensors sha256:68440cc1b73b`. Device: CPU, f32. Threads: `RAYON_NUM_THREADS=6`. Offline: `offline = true` in `evidence/issue-190-blind/embedder.toml` and `HF_HUB_OFFLINE=1`; nothing is downloaded, and a missing file stops the run.

**Machine.** Apple M3 Pro, 6 performance and 6 efficiency cores, 18 GB, macOS 26.7.3, rustc 1.100.0. The same machine, toolchain, weights and environment as the v0 run of 2026-12-26 in `evidence/eval-set/`, which is the check that they work.

**Code.** The binary is built from a clean tree at the commit that the calibration commit names. Between this plan and that commit nothing under `examples/eval_measure/`, `src/` or `fixtures/eval/blind/` may differ, except to mend a fault that stops the run before it prints, and then the commit says so.

```sh
cargo build --locked --release --features embed-candle --example eval_measure

# Calibration side. Committed with its result before the next command is run.
env -i HOME="$HOME" PATH="$PATH" HF_HUB_OFFLINE=1 RAYON_NUM_THREADS=6 \
  LAMBO_EMBEDDER=candle LAMBO_EMBED_DEVICE=cpu \
  EVAL_EMBEDDER_CONFIG=evidence/issue-190-blind/embedder.toml \
  target/release/examples/eval_measure --set blind \
  --out evidence/issue-190-blind/runs/calibration.json

# Evaluation side, once.
env -i HOME="$HOME" PATH="$PATH" HF_HUB_OFFLINE=1 RAYON_NUM_THREADS=6 \
  LAMBO_EMBEDDER=candle LAMBO_EMBED_DEVICE=cpu \
  EVAL_EMBEDDER_CONFIG=evidence/issue-190-blind/embedder.toml \
  target/release/examples/eval_measure --set blind --evaluation \
  --bars evidence/issue-190-blind/runs/calibration.json \
  --out evidence/issue-190-blind/runs/evaluation.json
```

Both run from the root of the repository. Each takes well under five minutes: the run on invented texts took 9 seconds for 54 texts, and a side has at most 388. `env -i` leaves no other variable to change the embedder. Standard output, which is the same report, and standard error go to a log outside the repository. No `--cache` (it is refused: no vector of the slice is kept in a file) and no `--detail`.

**What the program checks before it embeds anything.** Every file of the slice has the SHA-256 that `manifest.json` froze, and the checks of `examples/eval_measure/blind.rs` hold. The report carries the SHA-256 of `manifest.json` itself, which must be `12c6769a9ba5510044499a1baa4dd8691f4dbb2c1d4cc351867b48117776f956`. The evaluation run takes its bars from `runs/calibration.json`, bit for bit, and refuses them unless that file is a calibration report with the same manifest hash, the same rule and the same embedder identity. It embeds no calibration text.

## 8. Order, and what counts as a read

1. This plan is committed. Then the calibration command is run.
2. The calibration result is looked at and committed: `runs/calibration.json` as written. From that commit on, this file does not change, and neither do the bars.
3. The evaluation command is run **once**, whatever the calibration side showed. No result on the calibration side stops it or changes it, because the question of section 1 is answered on the evaluation side only.
4. The evaluation result is committed as written, in the same commit as its entry in `fixtures/eval/blind/reads.md`, with the revision of the code. Then the README of this folder is written from the two files.

**A failed run.** The program prints and writes its report at the very end, in one piece, and prints no score before that; on the way it prints only how many texts it has embedded. A run that stops before the report is printed has shown no score: it is not a read, it may be run again with the same command, and the README says how often that happened and why. Once a report of the evaluation side has been printed or written, in whole or in part, that is the read, also if the file is lost, the program then fails, or a fault is found in the code afterwards. A second run after that is a second read: it gets its own entry in `reads.md`, and the first result stays in the README beside it.

**What the evaluation side is read for** (the sentence for `reads.md`): the claim of #174 that a bar on a question's best cosine, set as the split-conformal quantile at α = 0.10 of the agreed `no_answer` questions of the calibration side under candle BGE-M3, tells "nothing stored answers this" on questions nobody tuned on: the false and the lost answers of the evaluation side under that bar, in four counts, and the retrieval of its answerable questions.

**What is changed afterwards:** nothing in the engine and no constant. After this read the evaluation side has been seen for this rule; a later choice of another bar, α or score made with knowledge of the result turns that side into development data for that choice, and `reads.md` must say so then.

## 9. What this cannot show, whatever comes out

- That the labels are right. Two models of one family labelled the slice, and no person has checked a sample yet.
- Anything about real recall queries. The questions were written by a model from issue texts; no ledger query is in the slice.
- Anything about another embedder, another store size or a store of mixed projects. The bar is a cosine under one contract over 65 concepts.
- The rate of lost answers to better than the table in section 5 allows.
- Whether the full recall pipeline, with its keyword and graph legs, would do better or worse than the best cosine alone. The rule measured is the one #174 names.
