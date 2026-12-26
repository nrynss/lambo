# Plan: the first measurement on the blind slice (#190, for #174)

Written and committed before any score of a text of `fixtures/eval/blind/` existed that says something about the text: no real embedder and no keyword search has been given a question or a concept of either side. Every number that comes out of this plan carries the sentence "labelled by two models of one family (Claude); model labels, not audited" and the two weaknesses of section 11 of `fixtures/eval/blind/PROTOCOL.md`: the sessions of the writers and the labellers held standing agent rules that state facts about the project, and 20 of the 602 questions do not stand alone.

**History.** An earlier version of this plan measured one rule, a bar on the best cosine, and allowed an outcome that this slice cannot give. A review found that before any score existed, and this version was then written whole. A second review, also before any score, corrected four sentences of it (sections 3, 7 and 10) and no rule.

**What had been run when this was written.** The tests (`tests/eval_blind_measure.rs`) measure slices made up in the test. The program was run with the real embedder on a slice of invented texts that has the ids, groups and kinds of the real one, both sides, and on the v0 development set (`evidence/eval-set/`). On the invented slice both searches ran for every question, recall's best cosine and the program's own differed by at most 0.0000002, and a second calibration run gave the same report bit for bit but for the time it took to load the model. An earlier version of the program was run once on the calibration side of the real slice with the fixture embedder, whose vectors are a hash of the text and carry nothing of its meaning, to see that the files load; it computed cosines of those vectors and no keyword score, and its output is not in this repository. The evaluation side has not been given to any embedder or search. The code and the checks use ids, sides, kinds and groups only, and no question was read for this work.

## 1. What this slice can and cannot show

**It can show that a rule fails, or leave it open. It cannot show that a rule works.** The evaluation side has 32 disputed questions, on whose class the two labellers do not agree. A rule answers such a question or it does not. If it does, that is a false answer in the count that takes disputes as `no_answer`; if it does not, that is a lost answer in the count that takes them as answerable. So those two counts together hold at least 32 errors, whatever the rule is. For both to say "works" they may hold at most 23 false answers in 170 questions and 5 lost answers in 58, which is 28 together, and 32 > 28. That these counts must lead to one conclusion is section 9 of the protocol, written before any label existed, and it stays. A later slice that is to show that a rule works needs its disputes settled by a person, or fewer of them.

**What it can still say about the good case.** The agreed questions have their own two counts, and those can say "works". If they do for a rule, the outcome is reported in these words: "cannot say: on the agreed questions the rule works, and the disputes leave it open".

**What it cannot show, whatever comes out:**

- That a rule meets the limit of #174 for false answers, α + 0.02 = 0.12. The upper end of the interval is at most 0.12 only with 8 or fewer false answers in 138, and a rule that truly gives 10% has a chance of 6% of that.
- That the labels are right. Two models of one family labelled the slice, and no person has checked a sample yet.
- Anything about real recall queries. The questions were written by a model from issue texts; no ledger query is in the slice.
- Anything about another embedder, a store of mixed projects, or a store much larger than 96 concepts.
- Which of the three rules is best. See section 3.

## 2. What #174 asks for

#174 asks for an opt-in signal that says "no stored memory clearly matches this query". The issue computes one confidence per recall from the calibrated keyword and vector scores, sets its threshold as the split-conformal quantile over no-answer queries, and recommends α = 0.10. Its comments changed the score twice: first to a noisy-OR of the two legs, then to a threshold of its own for each leg, each with half of α, where a recall is answered when either leg passes. The comments also plan to calibrate each session on its own earlier recalls, which needs no labels; nothing here measures that. For acceptance it asks for a false-answer rate of at most α + 0.02 on held-out questions. For answerable questions it says "report it; no hard bar".

So #174 has a limit for false answers, which this slice cannot show to be met, and none for lost answers. The limits of section 6 are this plan's own.

## 3. The three rules

A **false answer** is a `no_answer` question that a rule answers. A **lost answer** is an answerable question that it does not answer. The two are always given together, because a rule that refuses everything has no false answer. An answerable question that is answered counts as answered also when its best concept is a wrong one.

| Rule | A question is answered when | α | Where the score comes from |
|---|---|---|---|
| `two_legs` | the best BM25 is above the BM25 bar, or the best cosine is above the cosine bar | 0.05 for each bar | `top_legs` of lambo's own recall |
| `confidence` | recall's `noisy-or-v0` value is above its bar | 0.10 | `confidence` of lambo's own recall |
| `cosine` | the best cosine alone is above its bar | 0.10 | computed by the program |

`two_legs` is the rule #174 has now. `confidence` is the value that recall reports today, with its provisional constants (`src/recall/confidence.rs`). `cosine` is the vector leg alone.

**Three rules in one read.** All three were fixed before any score existed, and each gets an outcome of its own. No rule is called the best, no rule is chosen from the result, and no sentence in a report compares them. Three outcomes are three chances of a wrong word, and nothing here corrects for that, so each is to be read alone.

**Framing.** In `cosine` a concept is embedded as `"{t} — {t}"`, which is what a one-concept `lambo_derive` stores (`self`), and the question is embedded bare, as recall embeds a query. The same rule with the concept's bare text (`raw`, reported as `cosine_raw`) stands beside the rules. It decides nothing and gets no outcome word.

**Own side only.** A question is scored against the concepts of its own side: 65 on the calibration side, 96 on the evaluation side. So a calibration run embeds and searches no evaluation text, and the other way round. The labellers read the whole corpus for every question, so `no_answer` holds for either part of it. Only questions of kind `no_answer`, `answerable` and `disputed` are scored. `partial` and `cross_side` questions are in no class; they are counted and never embedded.

**Bar.** A bar is computed from the scores of the `no_answer` questions of the calibration side: with s(1) ≤ ... ≤ s(n), it is s(k) with k = ⌈(n + 1)(1 − α)⌉. A score **at or below** its bar is refused; only one above it is an answer. The two bars of `two_legs` are computed each from its own leg.

| Count | n | k at α = 0.10 (`confidence`, `cosine`) | k at α = 0.05 (each leg of `two_legs`) |
|---|---|---|---|
| `agreed` | 124 | 113 | 119 |
| `disputes_as_no_answer` | 136 | 124 | 131 |
| `disputes_as_answerable` | 124 | 113 | 119 |
| `agreed_standing_alone` | 123 | 112 | 118 |

**How recall is asked.** The program makes a new SQLite session in a temporary folder and stores each concept of the side by a derive of its own, with the real embedder. Decisions are stored as `Logic`, constraints as `Constraint`, observations and actions as `Observation`; the type is in neither score. Semantic merging is off, and if two concepts still end up as one, the run stops without a result. Each question is one `Memory::recall`. The two leg scores are the best of the whole session and not of the returned hits, so `top_k` does not matter. No `lambo.toml`, no `LAMBO_*` store setting and no existing store is read. The folder is removed at the end, also when the run fails; if the process is killed from outside it can stay behind, and it then holds concepts and their vectors, and no question and no score, and is deleted by hand.

**What recall adds of its own, and what happens to it.**

- *Dependency questions.* Recall answers a question such as "what depends on X" by following edges, without a keyword or a vector search, when X has dependents. No concept in this session has an edge of that kind, so every question is expected to run both searches. A question for which recall ran no keyword leg or no vector leg is an error in whichever class it is in, for `two_legs` and `confidence`; in a bar it stands above every score. The report gives the number of such questions, and how many of them ran one leg and not the other, which would be a failed embedding and not a property of the question. `cosine` has a score for every question.
- *The exact-name flag.* Recall marks a question that is the durable name of a concept. The slice's concepts have no names, so it is never set. The report gives the count, and no rule reads the flag.
- *The other legs.* Recency, edges and the choice of hits change neither leg score nor the confidence.

**The two ways to the cosine must agree.** The best cosine that recall reports and the best `self` cosine that the program computes are from separate embeddings of the same texts. If they differ by more than 0.00001 for any question, the run stops before it prints anything.

## 4. Four counts

| Count | `no_answer` | answerable | Evaluation questions |
|---|---|---|---|
| `agreed` | agreed `no_answer` | agreed `answerable` | 138 and 26 |
| `disputes_as_no_answer` | agreed, and every `disputed` | agreed | 170 and 26 |
| `disputes_as_answerable` | agreed | agreed, and every `disputed` | 138 and 58 |
| `agreed_standing_alone` | agreed, without the 20 of section 11 | the same | 130 and 25 |

**The bars of the `agreed` count decide in all four counts**, for every rule. Beside each count the same numbers are given under the bars of its own calibration questions. Those decide nothing.

## 5. Intervals

Every error rate comes with its count, the number of questions, the number of groups, and a 95% interval, which is the hull of two:

- **Resampling whole groups.** For each group that holds a question of the class, take the pair (errors, questions). The pairs are sorted by errors and then by questions. A resample draws as many pairs as there are, with replacement; the statistic is errors over questions in the drawn pairs. There are 10,000 resamples, and the interval runs from the 250th to the 9,750th smallest value. The generator is SplitMix64 from the seed 1901742026, started anew for every interval; a draw is the high 64 bits of its next value times the number of pairs.
- **Exact binomial (Clopper-Pearson)**, with every question counted as independent. It is there because resampling shows no spread at all when no error was seen, or nothing but errors: 0 of 26 would get 0 to 0, and it is 0 to 0.132.

The interval used is never narrower than the exact one. With fewer than two groups it is 0 to 1. The report holds the sorted pairs of every rule and count, without names, so every interval can be computed again without a second read.

## 6. What each outcome is called

Outcomes are read on the **evaluation side** only. For one rule and one count, with F the interval of the false-answer rate and L the interval of the lost-answer rate:

- **"works"**: the upper end of F and the upper end of L are both at most 0.20.
- **"does not work"**: the lower end of F or the lower end of L is above 0.20. The report names which: "too many false answers", "too many lost answers", or both.
- **"cannot say"**: anything else.

The outcome of a rule is **"does not work"** when all four counts say so, and **"cannot say"** in every other case, except that four times "works" would be "works", which section 1 rules out. The program prints these words itself, so nothing is left to judge afterwards.

| Evaluation side, one rule | "works" needs at most | "does not work" needs at least |
|---|---|---|
| False answers, `agreed` and `disputes_as_answerable` (138) | 18 | 38 |
| False answers, `disputes_as_no_answer` (170) | 23 | 45 |
| False answers, `agreed_standing_alone` (130) | 16 | 36 |
| Lost answers, `agreed` and `disputes_as_no_answer` (26) | 1 | 10 |
| Lost answers, `disputes_as_answerable` (58) | 5 | 19 |
| Lost answers, `agreed_standing_alone` (25) | 0 | 10 |

These numbers follow from the exact interval, so they are the best case. With the errors packed in the largest groups, "works" allows only 9 of 138, 11 of 170 and 9 of 130.

**Why 0.20.** A rule that keeps its promise of 0.10 should rarely be called a failure, and 0.20 is far enough from 0.10 for that. For lost answers the limit is a choice of this plan: a gate that hides more than one in five of the answers a memory holds is not worth its promise. Stricter limits could be shown in principle: with none lost of 26 the upper end is 0.132. The limits are not a recommendation for a product constant.

**No outcome is drawn from the calibration side.** Its `no_answer` questions set the bars: under `confidence` and `cosine` 11 of the 124 are above the bar by construction, and under `two_legs` 5 are above each bar and so 5 to 10 above either, fewer in each case if scores tie at a bar. Its 12 answerable questions come from 6 groups, and with none lost their interval still reaches 0.265.

## 7. What the promise is worth here

If the scores of the calibration questions and of a new `no_answer` question are exchangeable, a bar at α is passed by the new one with a chance of at most α, on average over calibration sets. For `two_legs` that is at most 0.05 for each leg and so at most 0.10 for either. Three things that are known beforehand break the assumption.

**Groups.** The 124 calibration questions come from 30 groups and the 138 evaluation ones from 33, and questions of one group are alike. For independent scores the true rate behind a bar at 0.10 is above 0.15 in about 3% of calibration sets and above 0.20 about once in 1,600. With likeness inside the groups (a normal model with the real group sizes and a correlation of 0.1, 0.3 or 0.5 inside a group) a rate above 0.20 comes about once in 770, 150 or 65. In the same model, a rate of exactly 0.10 was shown to be above 0.20 in none of 600 trials, and one from a bar set on such groups in at most 0.2% of them.

**Other subjects.** The evaluation side holds other subjects by design. That is what the read is for.

**Size of the corpus.** The best of 96 scores tends to be higher than the best of 65. If every concept added its own independent chance, 0.10 at 65 concepts would be 1 − 0.9^(96/65) = 0.144 at 96, and 0.05 would be 0.073 for each leg. That is an upper guide: the layer run of this repository grew more slowly, from 58.5% to 65.2% between 64 and 96 concepts (`evidence/issue-254/README.md`). For BM25 the scale itself moves too: a word that one concept holds weighs ln(44) = 3.78 among 65 concepts and ln(64.7) = 4.17 among 96, about 10% more, and the confidence, which is made from BM25 and the cosine, moves with it. The larger corpus also makes lost answers look fewer, for the same reasons. A store in use grows in the same way after its bar was set, so this is part of the question and is not corrected.

So a false-answer rate shown to be above 0.20 means that the promise **failed on new questions, or on a larger corpus**, and not that the calibration set was unlucky.

**The size check.** For `cosine` only, the report gives one number that helps to tell those two apart. A question with `a` concepts above the bar would still have one of them if only 65 of the 96 concepts were kept, drawn at random, with a chance of 1 − C(96 − a, 65) / C(96, 65). The number is the mean of that chance over the 138 agreed `no_answer` questions: the exact mean over all draws, so there is no seed. Beside it the report must say: "Size check, decides nothing. The mean false-answer rate of the cosine rule under the same bar if the evaluation corpus held only as many of its concepts as the calibration corpus has, drawn at random; computed over all such draws, not from a sample of them. It cannot be higher than the main rate. It is not a corrected result: the main rate is the result. Lost answers have no such number, and the larger corpus makes them look fewer." If it stays well above 0.10, size alone does not explain the excess. If it falls to 0.10, size is enough to explain it, which does not prove that size was the cause.

**The chances, for a rule whose true rates were known.** If a rule truly gives 10% false answers and questions are independent, it gets at most 18 of 138 with a chance of 90% and at most 16 of 130 with 85%. With the likeness inside groups of the model above, 90% becomes about 84%, 76% or 68%. If the corpus size raises the rate to 0.144, 90% and 85% become 38% and 30%. If a rule truly loses 40% of the answers, at least 10 of 26 are lost with a chance of 64%, and at 50% with 92%. The word is read from the wider interval, so "too many lost answers" comes less often: in about 50% and 80% of simulated sets with the real group sizes and independent questions, and in fewer when the questions of a group are alike. So "cannot say" is the likely outcome for a rule that is neither very good nor very bad.

**What 26 answerable questions are.** They come from 12 groups, one of which holds 9 of them (9, 3, 3, 2, 2 and seven of 1). If the questions of a group stand or fall together they are worth about 6 independent ones (26² / 114), and 0 lost of 6 has an upper end of 0.46. A "works" for the agreed questions therefore rests on questions of one group being at least partly independent, which resampling 12 groups tests only weakly.

## 8. What is reported, for each side

1. First, that "works" cannot come out, with the sum of section 1.
2. The side, the model ids of the labellers and the question writer, the label sentence, the weaknesses, and that three rules are measured in one read.
3. For every rule: the bars (n, k, value), the false and the lost answers in the four counts under the bars of the agreed questions and under each count's own, with intervals and group pairs; on the evaluation side also the word of each count, what failed, and the outcome.
4. Beside the rules, deciding nothing: `cosine_raw`; the size check (evaluation side); quantiles of BM25, the confidence and both cosines for `no_answer`, `answerable` and `disputed` questions; and hit@1, hit@5 and MRR of the agreed answerable questions in both framings, once with the concepts both labellers graded 2 as relevant and once with those either did, with the number of questions that have none. Concepts with equal cosines are ranked by id.
5. The number of questions without a keyword or a vector leg, by kind, and of questions that are a concept's name.
6. The number of `partial`, `cross_side`, `disputed` and not standing alone questions.

No output file holds the text of a question or a concept, only ids and numbers. The evaluation run writes no score per question: `--detail` is refused with `--evaluation`.

## 9. Embedder, environment, commands

**Embedder.** Kind `candle`, BGE-M3, 1024 dimensions. Weights: `model.safetensors` of the hub repository `nrynss/bge-m3-f16-safetensors` at `main`, which the local cache resolves to snapshot `bbec9a2ac6e222e16afffd65d7886b16329093db`, an f16 cast of `BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181`; SHA-256 of the file `68440cc1b73b9af8ab85ecdc138b51877493ffbcec92a0a16e5d7e518eb22908`, which lambo checks before loading. The report must show the identity `BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181 model.safetensors sha256:68440cc1b73b`. CPU, f32, `RAYON_NUM_THREADS=6`. Offline: `offline = true` in `evidence/issue-190-blind/embedder.toml` and `HF_HUB_OFFLINE=1`; nothing is downloaded, and a missing file stops the run.

**Machine.** Apple M3 Pro, 6 performance and 6 efficiency cores, 18 GB, macOS 26.7.3, rustc 1.100.0: the machine, toolchain, weights and environment of the v0 run of 2026-12-26 in `evidence/eval-set/`.

```sh
cargo build --locked --release --features embed-candle,store-sqlite --example eval_measure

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

Both run from the root of the repository, from a clean tree, with the same built file. On a slice of invented texts with the ids and counts of the real one, the calibration side took 1 minute and the evaluation side 1 minute and 20 seconds. `env -i` leaves no other variable to change the embedder. Standard output and standard error go to a log outside the repository.

**What the program refuses before it builds the embedder.** A slice whose files do not have the SHA-256 that `manifest.json` froze, or that fails the checks of `examples/eval_measure/blind.rs`. An evaluation run without `--out` or without `--bars`. An output file that is already there; its folder is created. The fixture embedder, `--cache`, and `--detail` with `--evaluation`.

**What it refuses before it embeds anything.** Bars that are not from a calibration report of the same slice (the SHA-256 of `manifest.json` must be `12c6769a9ba5510044499a1baa4dd8691f4dbb2c1d4cc351867b48117776f956`), the same built program (the report holds the SHA-256 of its file), the same embedder identity and the same rules, or whose n is not the number of questions that the calibration side has in that count.

**What stops it before it prints anything.** Two concepts that became one, a cosine that differs between recall and the program, a score that is not a finite number, a vector of the wrong width, or a recall without the `noisy-or-v0` confidence although both legs ran. No such message holds a score or a text.

## 10. The lock, the order, and what counts as a read

**This plan closes when the calibration command is first started.** Until then a change is a new commit that says what changed and why. After it nothing in this file changes, also when the calibration result has not been committed yet, and neither does anything under `examples/eval_measure/` or `src/` or a frozen file of `fixtures/eval/blind/`, with one exception: a fault that stops a run before it prints may be mended. The mended program must then first repeat the calibration run, into a new file, and give the same bars bit for bit (`value_bits`, every rule and count), and that file is committed with the change and is the one given to `--bars`. If one bar differs, this plan has failed and a new one starts, with a calibration side that has been seen. If the calibration run itself has not yet given a report, there is nothing to repeat, and the commit says what was mended.

1. This plan is committed. The calibration command is run.
2. `runs/calibration.json` is committed as written. The bars do not change after it was written.
3. The evaluation command is run **once**, whatever the calibration side showed.
4. The evaluation result is committed as written, in the same commit as its entry in `fixtures/eval/blind/reads.md`, with the revision of the code. The head of that file says that no embedding, score or recall result has been computed on the slice yet. To the letter that has been false since the fixture run named at the top of this plan, and it becomes false in substance with the calibration run. It is changed with the evaluation result, and the new head names both runs. The README of this folder is written from the two reports.

**A failed run.** The program writes and prints its report at the very end, in one piece: first to the `--out` file, then to standard output, and it still prints it if the file cannot be written. Before that it prints only how many texts it has embedded and how many questions it has recalled. A run that stops before the report has shown no score: it is not a read, it may be run again, and the README says how often that happened and why. Once a report of the evaluation side has been written or printed, in whole or in part, that is the read, also if the file is lost or a fault is found in the code afterwards. A second run after that is a second read, with an entry of its own in `reads.md`, and the first result stays in the README beside it.

**The sentence for `reads.md`.** The evaluation side is read for the claims of #174 that a split-conformal bar, set on the agreed `no_answer` questions of the calibration side, tells "nothing stored answers this" on questions nobody tuned on, for three rules fixed beforehand and measured in this one read: a bar on recall's best BM25 and one on its best cosine at α = 0.05 each, answered when either is passed; a bar on recall's `noisy-or-v0` confidence at α = 0.10; and a bar on the best cosine alone at α = 0.10; all under candle BGE-M3, with the false and the lost answers in four counts and the retrieval of the answerable questions.

**What is changed afterwards:** nothing in the engine and no constant. After this read the evaluation side has been seen for all three rules. A later choice of a rule, a bar, an α or a score made with knowledge of the result turns that side into development data for that choice, and `reads.md` must say so then.
