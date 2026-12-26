# Evaluation set (#190)

Labelled queries and labelled text pairs drawn from the dogfood memory. They
are the shared yardstick for #87 / #176 (the `[embedder] related_pairs`
threshold), #173 (RRF fusion), #174 (conformal abstention), the concluded #175
graph-expansion study, #181 (redundancy) and #198 (what a refused identifier merge is,
and the precision of its suspected-supersession trigger).

**Status: v0, labelled by agents; every item that needed the owner's
judgment is settled by the owner** (see "Owner rulings" below), and none
awaits the owner now. Every item says who labelled it (`labeller`,
`labelled_on`). An item whose label needs the owner carries a `review`
note and is kept out of the export and out of every reported number until
the owner settles it.

## What v0 is, and is not

**v0 is a development and regression set. Its `held_out` split is not held-out evidence.** Use it to develop a change and to see that a later change did not make things worse. Do not quote a `held_out` number from it as an independent measurement. The split names stay as they are, so that old reports can still be compared with new runs.

There are three reasons, each counted from the files here. First, the split leaks. It is a hash of the item id, not of the subject, so one subject is on both sides: all 21 topics have queries in both splits, 60 of the 100 concepts are named by queries in both, 82 of the 97 `held_out` answerable queries name a concept that a `dev` query also names, and 117 of the 185 `held_out` pairs share a text with a `dev` pair. Second, the `held_out` half has been read many times. Ten committed reports quote numbers from it: `evidence/eval-set/`, `evidence/issue-87-calibration/`, `evidence/issue-173-fusion/`, `evidence/issue-181/`, `evidence/issue-198-trigger/`, `evidence/issue-198c-candidates/`, `evidence/issue-221/`, `evidence/issue-237/`, `evidence/issue-254/` and `evidence/issue-374-tokens/`. The first nine tuned on `dev` only, and the rule in the tenth had been scored on both halves while it was designed. The set has guided choices since October 2026, and a half that is read after every change is no longer unseen. Third, every one of the 106 no-answer queries was written to have no answer, by the same labeller that wrote the corpus, and 32 of them are in `held_out`. Their style may give them away, and no rate of real misses follows from them.

Every query has one labeller, and no item was labelled twice. Of the 547 pairs, 395 and 142 were labelled by one agent each and 10 by the owner. The committed BGE-M3 run in `evidence/eval-set/` was taken again on 2026-12-26 on the 547 pairs and 262 answerable queries here, on another machine than the run of 2026-10-23, which had measured 403 pairs and 204 answerable queries; its README sets the two side by side.

An independent number needs a slice that was split by subject before it was labelled, labelled twice without scores, and frozen before the first run. That slice is in `blind/`, described next. Real ledger queries are not part of either: a ledger query is not public text, and none is committed here.

## The blind slice (`blind/`)

The blind slice is there to give the abstention gate (#174) questions that the memory cannot answer: at least 100 to tune on (the calibration side) and at least 100 to be judged on (the evaluation side). Its rules are in `blind/PROTOCOL.md`, which was written before any of its text and committed together with the corpus. The corpus is 161 concepts copied or shortened from public text of this repository dated after 2026-10-27, in 50 groups; a group is an issue with its pull requests, and a hash of the group gives all its concepts and questions one side. The 602 questions were written by a model that saw only the title and first paragraph of 86 issues, never the corpus. No-answer is therefore found, not written: about half the issues were held out of the corpus by the hash, and both labellers read the whole corpus for every question. It was frozen on 2026-12-25, with the hash of every file in `blind/manifest.json`; `blind/reads.md` logs every read of the evaluation side.

**It was labelled by two models of one family (Claude); model labels, not audited.** A question's kind is computed from the two labels:

| Kind | Calibration | Evaluation |
|---|---:|---:|
| `no_answer` (both found nothing) | 124 | 138 |
| `answerable` (both found an answer) | 12 | 26 |
| `partial` (both found only help) | 46 | 78 |
| `disputed` (the two differ) | 12 | 32 |
| `cross_side` (a label names a concept of the other side) | 79 | 55 |
| All | 273 | 329 |

The slice does what it was built for and little more. It has the no-answer questions, but only 12 and 26 agreed answerable ones. The main reason is that few questions were answerable at all: both labellers found an answer to 54 of the 602, 20 on the calibration side and 34 on the evaluation side. The `cross_side` rule then takes 8 from each side. Under it a question that either labeller tied to a concept of the other side counts in neither class, so that no subject is on both sides, and in a project this small many questions touch a concept of another group. Those questions are kept in the files and are not evidence for either side.

**What it cannot measure.** The slice has too few answerable questions to measure ranking or to say much about how many real answers a gate throws away. They come from only 6 groups on the calibration side and 12 on the evaluation side, and one group, `issue-304`, gives 9 of the 26. A gate that lost none of them could still be losing up to about 22% of real answers, by the 12, or up to about 11%, by the 26. Those are one-sided 95% bounds that take the questions as independent; they come in groups, so the slice supports even less than that. The no-answer questions cannot make up for it, because a gate that refuses everything scores perfectly on `no_answer`. So a `no_answer` number from this slice is never reported without the answers lost beside it, as a count out of 12 or 26.

Agreement, before the `cross_side` rule is applied, with 95% intervals from resampling groups (`blind/agreement.json`, from `scripts/eval/agreement.py`):

| | Calibration (273 questions, 30 groups) | Evaluation (329 questions, 35 groups) |
|---|---|---|
| Raw agreement | 0.886 [0.857, 0.922] | 0.875 [0.834, 0.911] |
| Cohen's kappa | 0.800 [0.742, 0.862] | 0.792 [0.716, 0.851] |
| Agreement on `no_answer` | 0.905 [0.874, 0.937] | 0.911 [0.864, 0.946] |
| Agreement on `answerable` | 0.889 [0.765, 0.968] | 0.829 [0.667, 0.913] |
| Agreement on `partial` | 0.863 [0.818, 0.906] | 0.850 [0.802, 0.889] |
| Same answer set, where both call it answerable | 0.900 [0.762, 1.000] | 0.912 [0.818, 1.000] |

No question was put in `no_answer` by one labeller and `answerable` by the other; every dispute has `partial` on one side. Agreement shows that the instructions can be followed the same way twice. It does not show that the labels are right: two models of one family share blind spots, and a person has not yet checked a sample. The owner's audit of 40 agreed questions is still to come (`scripts/eval/assemble_blind.py audit-sheet`, then `audit-score`).

**A known weakness.** The writers and the labellers ran as agent sessions whose standing context also held this repository's `AGENTS.md` and the operator's own agent rules, which state some facts about the project. Writers were told not to draw on them, and labellers that a fact known from them is not in the corpus; nothing checks that they obeyed. The manifest records it, with how the sessions were run. A report that quotes a number from this slice says all three things: one model family, not audited, and this weakness. A measurement gives its number on agreed questions and, beside it, the same number with every disputed question counted as `no_answer` and then as `answerable`.

**A second known weakness: 20 questions do not stand alone.** The writers were asked for questions that can be understood without the issue they came from, and 20 of the 602 cannot: they point at something they neither name nor describe, as in "this change", with nothing in the question to say which. The labellers saw only the text, so a `no_answer` for one of these may mean that nobody could tell what was asked. On the calibration side there are 4: 1 `no_answer` (`bq-0088`), 1 `partial` (`bq-0048`), 1 `disputed` (`bq-0418`) and 1 `cross_side` (`bq-0027`). On the evaluation side there are 16: 8 `no_answer` (`bq-0029`, `bq-0075`, `bq-0255`, `bq-0347`, `bq-0406`, `bq-0464`, `bq-0485`, `bq-0521`), 1 `answerable` (`bq-0230`), 3 `partial` (`bq-0153`, `bq-0222`, `bq-0530`), 2 `disputed` (`bq-0152`, `bq-0214`) and 2 `cross_side` (`bq-0040`, `bq-0356`). The questions stay in the slice as they were frozen, and a measurement also gives its number without them. That leaves 123 and 130 agreed no-answer questions, so both sides keep the 100 they need. One model made this list, by the criterion in section 11 of `blind/PROTOCOL.md`, and no second reader has checked it.

**What the commits show, and what rests on the operator's word.** The commits show that the protocol, the corpus and the groups were committed before the questions and the labels, and have not changed since but for the protocol's revisions 3 and 4. They do not show that the protocol was written before the corpus, or the questions before the labels: each of those pairs was committed with one time, and the questions file already holds the kinds computed from the labels. That order is the operator's word. So are the writer's model id and the statement that no embedding or score was computed on the slice before the freeze, and neither of those two was verified. The session logs show each writer and each labeller opening only its own sheet, but they are not public, and only the operator's side has read them.

**How the seed was chosen.** At 15:41:58 on 2026-12-25 (+05:30), about three minutes before the protocol was first written, a script printed the number of groups and of tasks on each side for five seeds, `lambo-190-blind-v1` to `lambo-190-blind-v5`. The first, which is also the script's default, was used. No concept, question or label existed then, but it cannot be said that the seed was chosen without sight of the splits.

**A known flaw in the corpus.** `bc-105` leaves out a version. Its source describes rmcp 3.1.2, and the concept states the same behaviour with no version. `bc-076` describes rmcp 3.17.0, where a `tools/call` with `null` or non-object `arguments` is a JSON-RPC error, so the two read as if they disagree. The corpus is frozen, so the flaw is recorded here and the text stays as it is.

`python3 scripts/eval/check_blind.py` checks the files against the protocol, its stop rule and its kappa rule included, and computes the agreement report and the manifest's counts again. It searches for private text by its form, so it cannot detect the name of a person, an employer or a machine. `scripts/pre-push.sh` runs it and the tests in `scripts/eval/`. `tests/eval_set.rs` loads the slice through `examples/eval_measure/blind.rs` and checks what a Rust reader relies on: the files parse, every id a label names exists, sides agree with the groups, kinds follow from the two labels, and the counts are the manifest's. Its hygiene guard walks `blind/` with the rest of this directory.

## Files

| File | What |
|---|---|
| `corpus.json` | The retrieval universe: 100 concepts `{id, topic, type, text, origin, sources}`. `origin` is `dogfood` (23 concepts, verbatim text of a dogfood-store concept) or `authored` (77 atomic facts restated from the repo's own records, each citing its source file). A query is "no-answer" relative to this corpus. |
| `queries.json` | 368 queries `{id, query, kind, family, topic, split, relevant[{concept, grade}], facets[], source, labeller, labelled_on, review?}`. 262 `answerable` (graded relevance 2 = answers it, 1 = partial or supporting; `facets` = what a correct answer must say, for #181) and 106 `no_answer`. |
| `pairs.json` | 547 pairs `{id, a, b, label, family, relation?, concept_types?, split, source, labeller, labelled_on, concepts?, review?}`: 309 `related_distinct`, 118 `paraphrase`, 120 `unrelated`. `concept_types` is `[type of a, type of b]`, the concept type each text would be derived as (#198); every `supersedes` pair has it. |
| `related_pairs.json` | Generated export in the `[embedder] related_pairs` format (`[{"a", "b"}]`): the 173 adjudicated `related_distinct` pairs outside #198 (no `p-198-*` pair is exported). Point `related_pairs` at it to derive the merge threshold (#87). |
| `authoring/` | The sources: `t_*.py` topic modules (one `C()` per concept with its queries, rewordings, contrasts and facets), `dogfood_texts.json` (the public dogfood texts, from `extract_dogfood_texts.py`) and `build.py`, which writes the four files above deterministically. |

`tests/eval_set.rs` checks all of it in the Rust test suite: the schema (required fields,
unique ids and texts, known families, splits and relations, grades 1 or 2,
every text non-empty and within `MAX_CONTENT_BYTES`), the sizes below, that
the export equals the adjudicated `related_distinct` pairs outside #198
(exactly the 173 it held before #198) and loads as the canary's
`RelatedPair`, and a hygiene guard over every file here (no home
paths, e-mail addresses, IP addresses other than loopback, keys, tokens or
redaction markers). Edit `authoring/`, then run
`python3 fixtures/eval/authoring/build.py` and commit what it writes; the
test fails if `related_pairs.json` is stale against `pairs.json`.

## Counts

Pairs by label and family (the `relation` of identifier and correction pairs
answers #198: `supersedes`, `distinct_entity` or `contradicts`):

| Label | Family | Pairs |
|---|---|---:|
| related_distinct | identifier | 202 |
| | polarity | 36 |
| | topic-neighbour | 27 |
| | quantity | 15 |
| | exception | 13 |
| | correction | 12 |
| | repository | 4 |
| paraphrase | rewording | 97 |
| | terse | 10 |
| | same-event | 8 |
| | near-verbatim | 3 |
| unrelated | cross-area | 120 |

Splits (a hash of the id, about 70/30, except the #198 pairs, whose split
is set in their module and stratified by sub-kind, about 60/40; see
"Added for #198"): pairs 362 dev / 185 held-out; queries 239 dev / 129
held-out. Related-distinct relations: 82 contradicts, 129 distinct_entity,
71 supersedes (44 dev / 27 held-out), 27 none (families that need none).

Queries by family:

| Kind | Family | Queries |
|---|---|---:|
| answerable | fact-lookup | 124 |
| | exact-identifier | 29 |
| | contrast | 36 |
| | vocabulary-mismatch | 48 |
| | rationale | 17 |
| | superseded | 6 |
| | multi-hop | 2 |
| no_answer | near-domain | 80 |
| | false-premise | 13 |
| | efficacy | 7 |
| | off-domain | 6 |
| | ledger-miss | 0 (owner step, below) |

Per consumer:

- **#87 / #176**: 173 adjudicated related-but-distinct pairs in the export,
  over `MIN_RELATED_PAIRS` (100); #190's 150-before-adjudication target is
  met. The #198 pairs below are kept out of it (owner decision,
  2026-10-27): the identifier guard refuses every one of them before any threshold
  applies, so they barely move the threshold the export derives (BGE-M3 p99
  0.98921 with them out, 0.98934 with them in) while they push the canary's
  embed of the export from 62.6 s to 87.6 s, past its 60 s timeout (both times
  on the Linux box of the run of 2026-10-23; the run of 2026-12-26, on another
  machine, embeds the export in 46.4 s). The export is
  therefore the one the committed runs in `evidence/eval-set/` and
  `evidence/issue-87-calibration/` measured.
- **#173**: 262 answerable queries with graded ids; nDCG@10 is computed by
  the measurement example.
- **#174**: 106 no-answer queries (32 in held-out); #174 wants at least 100
  per contract, so this set cannot give #174 an evaluation number. The
  `blind/` slice is meant for that (see "What v0 is, and is not").
- **#175 (concluded, not adopted)**: the separate frozen-store experiment is
  archived under [`research/issue-175/`](../../research/issue-175/), with its
  [final disposition](../../research/issue-175/disposition-2026-11-12.md).
  This text-only corpus has no graph edges; its two `multi-hop` queries require
  two concepts but do not establish graph-only retrieval quality. A future
  graph-specific study would need new graph-structured inputs; that is no longer
  a pending deliverable for the retired #175 proposal.
- **#181**: the related-distinct families are #181's contrast families
  (polarity, repository, correction = old config vs correction, exception =
  rule plus exception, identifier); every answerable query carries `facets`.
- **#198**: identifier and correction pairs carry `relation`. For the
  suspected-supersession trigger's precision bar (0.90 per embedder), in
  the trigger's regime (both texts the same Logic, Constraint or
  Observation type, refused by the identifier guard; `tests/eval_set.rs`
  checks both with the guard itself) and adjudicated:

  | Kind | dev | held_out | All |
  |---|---:|---:|---:|
  | `supersedes` (positives) | 43 | 27 | 70 |
  | `distinct_entity` (hard negatives) | 47 | 30 | 77 |
  | `same-event` paraphrases (hard negatives) | 5 | 3 | 8 |

  How many positives an embedder's merge threshold lets reach the trigger
  (a pair under the threshold is never a vector hit): under BGE-M3 at its
  0.85, measured (candle on CPU, `BAAI/bge-m3@5617a9f6`, self-framed), 62
  of the 70 (37 dev / 25 held-out); the 8 below it are 7 earlier
  `correction`-family pairs, reworded rather than templated, and
  `p-198-s16`. Under EmbeddingGemma 2 at its calibrated 0.93: not measured.
  The tests require at least 60 in-regime positives and 60 in-regime
  `distinct_entity` negatives, with at least 25 of each in each split. The
  41 #178 file and commit-name pairs are typed Resource, which the
  trigger's type condition excludes; so is `p-emb-06-rbd1`, a re-pin
  action. `contradicts` pairs name no newer text; whether a trigger hit on
  one counts against precision is #198's call.

  Precision is TP / (TP + FP) over the adjudicated in-regime pairs the
  trigger flags: a flagged `supersedes` pair is a true positive, and a
  flagged `distinct_entity` **or `same-event`** pair is a false positive
  (owner decision, 2026-10-27): a same-event pair is two records of one
  event, not a replacement, and a "possibly superseded" warning on it
  would mislead a reader. Report it per split, tuning on dev and quoting
  held-out.

## Provenance

- **Dogfood text.** `authoring/dogfood_texts.json` holds the 64 dogfood-store
  texts that were already public: the `dogfood-i3` rows of
  `evidence/issue-178-similar/labelled-pairs.json`, the texts printed in
  `evidence/mooshik-i3-live-ledger/duplicates.txt`, and the full recall
  exports of the published, redacted copy of the 2026-09-07 runs in
  nrynss/lambo-paper at 696283e (`evaluation/results/2026-09-07/lambo-2026-09-07/exports/lambo/*.full.json`,
  lambo run only). That copy of the store was taken 2026-09-07T07:03Z, held
  990 concepts and was served on `lambo-e11fb06` with candle BGE-M3 on Metal
  (the paper's README). The six lambo-run efficacy questions seed the
  queries; their rubrics are the facets.
- **Added for #173 (2026-10-27).** `authoring/t_more173.py` appends 58
  answerable queries to existing concepts (36 vocabulary-mismatch, 9
  rationale, 13 contrast; 40 dev / 18 held-out by the usual hash), written
  against the corpus text only, after the owner asked for more
  vocabulary-mismatch coverage (dev had 5). They carry `labelled_on`
  2026-10-27; every earlier id, text and split is unchanged. A
  vocabulary-mismatch query avoids the concept's identifiers, numbers and
  names, asking for the fact as a user who does not know them would.
  A query takes its concept's `facets` unless `Q(..., facets=[...])` gives
  its own, for a query about a different part of the concept.
- **Authored text.** Concepts, rewordings and contrasts restate facts from
  this repository's records (`CHANGELOG.md`,
  `dev-diary/lambo-for-mooshik/DOGFOOD-FINDINGS.md` and `K-candle-embedder.md`,
  `evidence/mooshik-g-recall-calibration/`, source constants) and the paper
  suite's rubrics. Each concept names its source. Contrast partners are
  deliberately false or different claims; they are pair texts, never corpus
  concepts.
- **#178.** The 42 dogfood file/commit-name pairs (41 after one duplicate of
  a synthetic pair) and the 30 synthetic distinct pairs are reused, with
  family and relation added. The 89 synthetic typo duplicates are left out: a
  one-letter typo is not a paraphrase and would pull the paraphrase quantiles
  toward 1.0. (Two synthetic distinct pairs, `syn-neg-017` and `syn-neg-019`,
  are paraphrase duplicates by the owner's ruling below.) The 5 identical dogfood duplicates are left out too (cosine 1
  by construction).
- **Added for #198 (2026-10-27).** `authoring/t_supersede198.py` adds 144
  pairs, ids `p-198-sNN` (64 written as `supersedes`; the owner relabelled
  `s29` and `s30` `distinct_entity`), `p-198-nNN` (72 `distinct_entity`)
  and `p-198-eNN` (8 `same-event`), each id and split
  written at its call so neither depends on the order of the calls,
  labelled by `claude-opus-5-5 (agent)` (the set's other agent items carry
  build.py's default labeller, `Grok Bot (agent)`), every one authored
  from this repository's records (`CHANGELOG.md`, `DOGFOOD.md`, the
  adversarial-review files, evidence READMEs, `src/` constants, the git
  history of this README and of merges, the issue milestones) and citing
  its source. `build.py` checks each with a mirror of `same_identifiers`
  (`src/graph/canonical.rs`), and `tests/eval_set.rs` with the function
  itself: all differ in a digit run or an identifier-shaped token, so the
  #195 guard refuses all of them. The 12 earlier `supersedes` pairs gained
  `concept_types` (their anchor's corpus type), the #178 file and
  commit-name pairs `Resource`; no earlier id, text, label or split
  changed. None is from the dogfood store: its own texts are not public,
  and real store pairs reach the set only through the owner's sheet (owner
  steps below; `fold_owner_labels.py` carries a sheet row's
  `concept_types`, and refuses a `supersedes` row without them).
  - **Split.** Not the id hash: it is stratified by sub-kind, so held-out,
    where the trigger's precision is reported, gets its share of the
    hardest negatives. Within each of `supersedes`, `distinct_entity` and
    `same-event`, cut again by whether the two texts are identical once
    identifiers and digits are masked, every second and fourth of each
    five (by id) is held-out, about 40%; `build.py` fails if an adjudicated
    stratum of five or more holds under 30% or over 50% held-out.
  - **Template.** Negatives are written to share the positives' template:
    where the facts allow, the two texts differ only in identifiers and
    digits (counts in digits, one tense, an embedder by its model id,
    `BAAI/bge-m3` or `google/embeddinggemma-2`). Masked-token Jaccard is
    1.0 for 60 of the 74 #198 `distinct_entity` pairs, 57 of the 62 #198
    `supersedes` pairs and 1 of the 8 `same-event` pairs. The other 14
    negatives keep the words their facts need (a verdict, a constant's
    name, dev against held_out, with against without fusion, Mac against
    Linux, the old embedder's tense, a redesign round) and are not
    identifier-only.
- **Unrelated pairs** are drawn with a fixed seed across four topic areas,
  then read: nine draws judged related after all are rejected in `build.py`.
- **Not yet from the store itself.** The store and its ledger live on the
  owner's machine and were not available to build this. There is therefore
  no store snapshot SHA-256 here, no cosine-stratified sample of store pairs
  and no real ledger misses. The owner steps below add them.

## Hygiene

Only text already public in nrynss/lambo or in the published, redacted
lambo-paper results is used, plus authored text. The dogfood store also
holds concepts from other projects and material the paper redacted; none of
that is used: the vimanam run's exports and every text carrying a redaction
marker are dropped by the extractor, the paper's `calls.jsonl` (it names a
host) is not read, and no ledger file is read. Two retained dogfood texts
name paths under the operator's home by `~` (`~/lambo-dogfood/...`, and one
operator script path); both were already public. `tests/eval_set.rs`
enforces the guard above on every file here.

## Labelling protocol

- Pairs are labelled against the two texts only, without cosines.
  `sample_store_pairs.py` keeps the cosines in a separate key file for that
  reason.
- `related_distinct`: both texts are about the same subject and a merge would
  lose or corrupt a fact (a different identifier, the opposite claim, an
  exception, an older value). `paraphrase`: the same facts, reworded; a merge
  loses nothing. `unrelated`: different subjects.
- Related-distinct families: `identifier` (a different name, path, hash,
  version, flag or model: the #198 case), `quantity` (a different number for
  the same setting or measurement), `polarity` (the opposite or a false claim
  about the same thing), `exception` (a rule against the rule with its
  exception dropped or inverted), `correction` (an older or mistaken value
  against its correction), `repository` (the same path in two repositories),
  `topic-neighbour` (a different fact on the same subject).
- `relation` on identifier and correction pairs: `supersedes` (a is the newer
  value of the same fact and b the older one; a merge would hide the
  change), `contradicts` (the
  same slot with incompatible values, neither marked newer),
  `distinct_entity` (two things that can both be true).
- `supersedes` against `distinct_entity` (#198): a pair supersedes when both
  texts state the current value of one single-valued slot (a pin, a
  default, a constant, an unscoped current measurement, a count of this
  set) and only the value changed. Two texts that each name their own
  scope (a version, a review round, an issue, an embedder, a data size, a
  split) and both stay true are `distinct_entity`, however close their
  text: "on 0.6.0 recall p50 was 18.7 ms" does not supersede "on 0.7.0 it
  is 7.5 ms", while "recall p50 is 7.5 ms" supersedes "recall p50 is
  18.7 ms". Two records of one event are a `same-event` paraphrase.
- `concept_types`: the type a writer would derive each text as, by the
  #198 owner decision's types: a pin, default or calibration is Logic; a
  code constant, cap or toolchain requirement is Constraint; a measurement,
  count, verdict, release or merge is Observation; a file, commit or note
  name is Resource.
- Graded relevance: 2 if the concept answers the query on its own, 1 if it
  supports or partly answers it.
- When the label needs the owner (an ambiguous pair, or whether an answer is
  right), the item gets `review` and stays out of the export and the
  numbers.
- The 20% double-labelled overlap #190 asks for has not been done: v0 has one
  labeller. The owner's adjudication pass is the second label.

## Owner rulings

Every item that needed the owner's judgment was settled by the owner
(Narayan SS, 2026-10-25; the #198 rulings on 2026-10-27). The labels are
recorded in `authoring/owner_pairs.json` through
`scripts/eval/fold_owner_labels.py`, and `build.py` relabels each pair in
place (labeller "Narayan SS (owner)"), keeping its id, split and
`concept_types`.

| Id | Ruling |
|---|---|
| `p-x01`, `p-x02` | Two dogfood records of the same review event, each with details the other lacks (#178 had them as paraphrase duplicates): related-but-distinct, family `topic-neighbour`. |
| `p-srv-04-rbd1` | J3's resolution supersedes the J2 coupled-ceiling residual: related-but-distinct, `correction`, relation `supersedes` (a, the J3 resolution, is the newer). |
| `p-178-syn-neg-017` | Two commit hashes one hex digit apart are a typo of the same commit: paraphrase, `near-verbatim`. |
| `p-178-syn-neg-019` | `src/main.rs` against `src/mein.rs` is a typo of the same path: paraphrase, `near-verbatim`. |
| `p-con-01-rbd1`, `p-con-03-rbd1`, `p-cn-01-rbd1` | 2026-10-27: version-scoped, so `distinct_entity`, not `supersedes`: each text names its own version (Unreleased or 0.6.0 against 0.6.0 or before it) and both stay true of that version. They keep `correction` and their `concept_types`. |
| `same-event` pairs | 2026-10-27: they count against the trigger's precision; a trigger hit on one is a false positive (see #198 above). |
| `p-198-s29`, `p-198-s30` | 2026-10-27: `distinct_entity`, not `supersedes` (their review notes are gone): 17.1 MB / 3.4 ms against 47.3 MB / 161 ms for one 3,600-concept store, where each text names its own storage format (packed `f32` or text), and a store not yet provisioned on 0.7.0 still shows the text value, so both stay true. They keep their ids (with the `s`) and `concept_types`. |

## Owner steps (to complete #190 from the store)

1. On a **copy** of the dogfood store:
   `python3 scripts/eval/sample_store_pairs.py --store copy.db --session lambo-dev --out sheet.json --key key.json`
   draws 60 pairs per cosine bin ([0.55, 0.65) to [0.85, 1]) and writes the
   store's SHA-256 into the key file.
2. `python3 scripts/eval/ledger_misses.py --ledger calls.jsonl --session <session> --out misses.json --key misses-key.json`
   writes every distinct recall query of that one session as a sheet of query
   text only, in a seeded random order, with any leading `[work ...]` tag
   removed. Hit counts and cosines go to the key file, which the labeller
   does not open; nothing is chosen or ordered by a score. A ledger records
   no judgement, so the sheet lists candidates, not misses. Keep both files
   outside the repository.
3. Label both sheets. A row is kept only when its `label` is set and its
   `private` is set to `false`, after checking that both texts may be
   published; leave `private` as `null` (or set `true`) on anything unsure,
   and that row is never written. Then
   `python3 scripts/eval/fold_owner_labels.py --pairs sheet.json --queries misses.json --labeller "<name>" --date <YYYY-MM-DD>`,
   rerun `build.py` and `cargo test --test eval_set`. Private, skipped and
   unlabelled rows are never written. Folding a corrected sheet later also
   withdraws: a row now marked private, skip or unlabelled removes the
   earlier owner row for the same texts or query.
4. Settle any new review items the same way (an owner sheet folded in, or
   a relabel in the authoring module), and record the store SHA-256 here.

## Measuring

`examples/eval_measure/` measures the set under the configured embedder; see
`evidence/eval-set/README.md` for committed runs and how to add one.

`eval_measure --set blind` measures the blind slice instead: three rules for #174 on one side of it, in `examples/eval_measure/blind_measure.rs`. `two_legs` answers a question when recall's best BM25 or its best cosine is above a bar of its own, `confidence` when recall's `noisy-or-v0` value is, and `cosine` when the best cosine alone is. A bar is the split-conformal quantile of that score over the calibration side's no-answer questions, at α = 0.05 for each bar of `two_legs` and 0.10 for the others, and a question at or below its bars is "nothing stored". Recall's scores come from lambo's own recall, over a scratch SQLite session that holds the concepts of one side and is removed at the end, so the program must be built with `store-sqlite` beside the embedder's feature. The run reports false answers (no-answer questions that are answered) and lost answers (answerable ones that are not) together, in four counts: the agreed questions, the disputed ones counted each way, and the agreed ones without the 20 that do not stand alone. Each rate has a 95% interval from resampling whole groups, widened to the exact binomial interval, and the errors and questions of each group, without its name. Each rule gets an outcome of its own; none is called the best.

It reads the calibration side. The evaluation side needs `--evaluation`, `--bars` with the report of a calibration run, whose bars it takes, and `--out` with a file that is not there yet. It embeds nothing of the calibration side, and a calibration run embeds nothing of the evaluation side. Before the embedder is built the run refuses a slice whose files do not have the hashes in `blind/manifest.json`, and an `--out` file that exists. It takes no fixture embedder, because recall's keyword scores do not depend on the embedder and would be a real result. A report names its side and holds ids and numbers, never a text. `tests/eval_blind_measure.rs` checks the arithmetic on slices made up in the test, with numbers worked out by hand; it embeds and searches no text of the slice. **Every run with `--evaluation` is a read of the evaluation side and belongs in `blind/reads.md`.** The plan for the first measurement, written before any score of the slice existed, is `evidence/issue-190-blind/PLAN.md`; it says why no rule can come out as "works" on this slice. The evaluation side was read once by that plan, on 2026-12-26, and the outcome is "cannot say" for each rule: `evidence/issue-190-blind/README.md`.

## Known biases

- Most pairs are anchored on corpus concepts, and 77 of 100 concepts are
  authored restatements: rewordings were written by the same labeller as the
  originals, so paraphrase cosines are likely higher than for paraphrases
  agents produce independently.
- Contrast partners are short single-claim edits of their anchor, which is
  close to the hardest case for an embedder; real related-but-distinct pairs
  in a store differ more.
- Relevance was first labelled from the text alone, then pooled once
  against BGE-M3 (candle, CPU): for each answerable query whose top-1 was
  not a grade-2 concept, the top three were read, and 13 queries gained a
  concept that does answer or support them (two corpus concepts record the
  same review event twice). Labels were added only where the text answers;
  none was removed to suit the ranking. That pooling favours BGE-M3 slightly
  when another embedder is compared against it.
- The topics are the lambo project only; the corpus holds no other project's
  text, so cross-project confusions (the shared-layer case) are not covered.
- 106 no-answer queries are all hand-written or efficacy-derived; none comes
  from a real ledger yet.
- The 41 dogfood file-name pairs are very short texts; with the #198 pairs
  (136 of the 202) they make the identifier family mostly template pairs.
- Every #198 pair is authored, and the near-identical template shape the
  trigger looks for is how they were written. Real supersessions in the
  dogfood store are mostly reworded restatements, and its guard-refused
  same-type pairs are mostly two records of one event, so the trigger's
  real-world precision and recall need the store run #198 plans.
