# #374: punctuation at the edges of a word, in search and in the identifier guard

Two changes are measured here, each before and after, on the #190 evaluation set (`fixtures/eval/`, v0, a development set) under BGE-M3 (candle, CPU, `BAAI/bge-m3` at revision `5617a9f6`, `pytorch_model.bin`).

1. **The keyword index's rule.** `normalize_tokens`, which the keyword leg uses for stored text and for queries, drops the punctuation at the edges of each word. Before, `lease.` and `(embedder)` were terms of their own and the last word of a sentence was not stemmed.
2. **The identifier guard.** `same_identifiers` also compares the comparison written before a number, so `limit <5` and `limit >5` no longer merge by vector.

Canonical keys, order sequences, action keys and name keys do not change in either (`tests/identity_pins.rs`), so nothing stored moves and these numbers need no re-key.

## Method

`examples/eval_fusion` derives the 100 corpus concepts into a SQLite session and recalls every query through `Memory::recall` with `top_k = 10`, as in `evidence/issue-173-fusion/`. Three variants: `max` (the default fusion), `rrf` (`k = 3`, weights 1, 1, 0.3) and the new `keyword`, which ranks by the keyword leg alone (`rrf:vector=0,recent=0,wd=0`).

"Before" is the commit before the two changes with this tree's two example programs copied over it, so the harness is the same on both sides. "After" for the search rule is a build with the new rule and the old guard (`after-*.json`). `final-dev.json` is `dev` again on the final tree, with the guard change too: `max`, `rrf` and `keyword` give the same ranking metrics as in `after-dev.json`, so the guard does not move the ranking on this set. The files are not identical: 77 of the 717 top scores differ, by 0.0001.

`dev` was run first for both rules, then `held_out` once for each (`*-confirm.json`), and the search rule was not changed after it. No constant was tuned.

**The held-out half had been scored before.** While the change was being designed, and before the rule was settled, a Python copy of the tokenizer and of BM25 scored three rules on both halves: the old one, this one, and the one issue #374 proposed. The copy is approximate: it has a light suffix stripper where the crate has a stemmer, and it ranks by keyword alone. It gave nDCG@10 0.829 for the old rule on `held_out` and 0.882 for each of the other two. The halves are also not independent of each other: 82 of the 97 answerable `held_out` queries share a relevant concept with an answerable `dev` query. So the held-out numbers below are not independent evidence for this rule. They only show that it does not fail there. `fixtures/eval/README.md` calls the whole set a development set and gives the reasons. No program of this report reads the blind slice in `fixtures/eval/blind/`.

**What a zero-weight leg does to the tail of the top 10.** Under `keyword` the vector and recent legs have weight 0, but they still propose candidates. Those candidates get a fused value of 0 and are returned after every concept the keyword leg matched, in tie-break order, when fewer than ten matched. So the ten hits of `keyword` are not all keyword hits: on average 0.40 of the ten before the change and 0.37 after it come from the other legs on `dev`, and about 0.51 and 0.45 on `held_out`. (A `*-confirm.json` file gives one average over both splits, 0.44 and 0.40; `summarise.py` takes the `dev` part out of it.) The report gives both readings: `metrics` over the ten hits as returned, and `metrics_scored_only` over the hits with a score above 0, which is the keyword leg's own ranking. The two differ only before the change on `dev`, where the filled-in hits raise nDCG@10 from 0.788 to 0.790, MRR@10 from 0.757 to 0.759, hit@5 from 0.867 to 0.873 and hit@10 from 0.885 to 0.891; after it, and on `held_out`, they are equal. A filled-in hit never moves a hit the keyword leg scored, but where that leg matched few concepts it stands high enough to count.

The identifier guard is measured with `examples/eval_measure --detail` on the 547 labelled pairs: the guard's answer per pair, beside the self-framed cosine (what a one-concept derive stores and a merge compares). `guard.py` reduces the two detail files to `runs/guard-pairs.json`. "Would merge at 0.85" is a pair the guard passes whose cosine is at or above the default merge threshold.

## What the numbers say

**Search.** nDCG@10 rises for the keyword leg alone, from 0.790 to 0.841 on `dev` and from 0.841 to 0.893 on `held_out`, and exact-identifier queries go from 0.889 to 1.000 on `dev`. `max` follows the keyword leg closely (0.792 to 0.838, 0.840 to 0.896), because BM25 is unbounded and decides most of its merges. `rrf` does not move on `dev`: 0.855 after the change, and before it 0.852 in the run of the table and 0.854 in two others (`before-confirm.json`, `before-dev-k.json`), so that is no rise: two runs of the old build differ by nearly as much. On `held_out` it goes from 0.872 to 0.888.

After the change `max` is ahead of `rrf` on `held_out` (0.896 against 0.888), where it was behind (0.840 against 0.872). On `dev` `rrf` is still ahead (0.855 against 0.838).

**What got worse, as measured.** The families are small, so several of these are a single query.

- `max` and `keyword` on `dev`: rationale nDCG@10 falls from 0.993 to 0.952 (9 queries; one lost its first place).
- `rrf` on `dev`: hit@1 falls from 0.746 to 0.739 (one query of 165), fact-lookup nDCG@10 from 0.877 to 0.864 (80 queries), and vocabulary-mismatch hit@5 from 0.733 to 0.700 (one query of 30).
- `max` and `keyword` on `held_out`: superseded nDCG@10 falls from 0.679 to 0.620 under `max` and to 0.632 under `keyword` (2 queries), and contrast hit@5 from 1.000 to 0.929 under both (one query of 14), while contrast nDCG@10 rises.
- `rrf` on `held_out`: the top score tells answerable from no-answer queries less well, with an AUC of 0.694 before and 0.682 after. The split-conformal gate refitted on `dev` passes 0.928 of the answerable queries, where it passed 0.969. Contrast nDCG@10 is 0.879 before and 0.878 after.

**Constants that may now be off, not changed here.**

- `DEFAULT_RRF_K` is 3. Before the change `k` was flat from 1 to 3 on `dev` (0.853, 0.851, 0.854). After it `k = 1` gives 0.869 and `k = 2` 0.865 against 0.855 for `k = 3`, a difference of 0.014. That was measured on `dev` only.
- BM25 scores are higher: under `max` the median top score of an answerable query goes from 6.16 to 7.45 on `dev`, and of a no-answer query from 4.06 to 4.82. Whatever reads a keyword score on an absolute scale moves with it, such as the provisional `confidence` (`KEYWORD_HALF_SCORE` is 5) and a top-score gate fitted before the change. Under `max` the split-conformal gate refitted on `dev` passes fewer no-answer queries on `dev` (0.622 to 0.568) and the same share on `held_out` (0.656).

**The guard.** It passed 70 of the 547 pairs and now passes 69. No pair it refused is passed now (`newly_allowed` is empty; `tests/eval_set.rs` checks the same against frozen answers). The pair it newly refuses is a paraphrase with a cosine of 0.93, so one merge that was right is no longer made: 47 of 118 paraphrase pairs would merge before and 46 after. The wrong merges on this set are unchanged at 9 of 309 related-but-distinct pairs: the set holds no pair that differs only in a comparison, so what the change prevents is shown by the unit tests (`src/graph/canonical/guard_tests.rs`, `src/graph/hybrid/tests/guards.rs`) and not here.

The pair is `p-emb-04-para`: one side writes `a >512-token embed`, the other `an embed longer than 512 tokens`. A comparison against the same comparison in words is refused. This follows from counting the comparison as part of the identifier.

The first form of the change also kept an arrow before a number as a mark of its own, and with it the guard passed 68: it refused a second paraphrase, `p-fnd-02-terse` on `dev`, where one side writes `=> 0.077`, an arrow for "gives", and the other `a dedup rate of 0.077`. Arrows were taken out after that count had been read, so in this one respect the guard was fitted to this set.

## Results

`summarise.py` prints these from `runs/`.

### dev

| variant | rule | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 |
|---|---|---|---|---|---|---|
| `max` | before | 0.792 | 0.759 | 0.679 | 0.873 | 0.897 |
| `max` | after | 0.838 | 0.815 | 0.751 | 0.897 | 0.915 |
| `rrf` | before | 0.852 | 0.821 | 0.746 | 0.921 | 0.946 |
| `rrf` | after | 0.855 | 0.823 | 0.739 | 0.927 | 0.952 |
| `keyword` | before | 0.790 | 0.759 | 0.679 | 0.873 | 0.891 |
| `keyword` | after | 0.841 | 0.818 | 0.758 | 0.897 | 0.915 |

nDCG@10 by query family (n), dev:

| variant | rule | exact-identifier | vocabulary-mismatch | contrast | fact-lookup | rationale | superseded |
|---|---|---|---|---|---|---|---|
| `max` | before | 0.923 (18) | 0.456 (30) | 0.911 (22) | 0.832 (80) | 0.993 (9) | 0.860 (4) |
| `max` | after | 0.980 (18) | 0.503 (30) | 0.959 (22) | 0.882 (80) | 0.952 (9) | 0.936 (4) |
| `rrf` | before | 0.930 (18) | 0.646 (30) | 0.925 (22) | 0.877 (80) | 0.980 (9) | 0.864 (4) |
| `rrf` | after | 0.941 (18) | 0.661 (30) | 0.950 (22) | 0.864 (80) | 0.980 (9) | 0.940 (4) |
| `keyword` | before | 0.889 (18) | 0.457 (30) | 0.911 (22) | 0.834 (80) | 0.993 (9) | 0.860 (4) |
| `keyword` | after | 1.000 (18) | 0.506 (30) | 0.959 (22) | 0.881 (80) | 0.952 (9) | 0.936 (4) |

Top score of answerable against no-answer queries, dev:

| variant | rule | median top score, answerable | no-answer | no-answer AUC | no-answer past gate |
|---|---|---|---|---|---|
| `max` | before | 6.163 | 4.061 | 0.772 | 0.622 |
| `max` | after | 7.453 | 4.822 | 0.781 | 0.568 |
| `rrf` | before | 0.850 | 0.776 | 0.677 | 0.784 |
| `rrf` | after | 0.860 | 0.785 | 0.687 | 0.703 |

`keyword`, dev: the ten hits against the hits the keyword leg scored

| rule | hits | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 | zero-score hits in the top 10 |
|---|---|---|---|---|---|---|---|
| before | all ten | 0.790 | 0.759 | 0.679 | 0.873 | 0.891 | 0.40 |
| before | scored only | 0.788 | 0.757 | 0.679 | 0.867 | 0.885 | |
| after | all ten | 0.841 | 0.818 | 0.758 | 0.897 | 0.915 | 0.37 |
| after | scored only | 0.841 | 0.818 | 0.758 | 0.897 | 0.915 | |

### held_out

| variant | rule | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 |
|---|---|---|---|---|---|---|
| `max` | before | 0.840 | 0.820 | 0.742 | 0.928 | 0.938 |
| `max` | after | 0.896 | 0.882 | 0.835 | 0.938 | 0.969 |
| `rrf` | before | 0.872 | 0.850 | 0.773 | 0.959 | 0.969 |
| `rrf` | after | 0.888 | 0.867 | 0.794 | 0.979 | 0.979 |
| `keyword` | before | 0.841 | 0.820 | 0.742 | 0.928 | 0.938 |
| `keyword` | after | 0.893 | 0.877 | 0.825 | 0.949 | 0.969 |

nDCG@10 by query family (n), held_out:

| variant | rule | exact-identifier | vocabulary-mismatch | contrast | fact-lookup | rationale | superseded |
|---|---|---|---|---|---|---|---|
| `max` | before | 0.948 (11) | 0.672 (18) | 0.912 (14) | 0.853 (44) | 0.916 (8) | 0.679 (2) |
| `max` | after | 0.982 (11) | 0.718 (18) | 0.935 (14) | 0.932 (44) | 0.988 (8) | 0.620 (2) |
| `rrf` | before | 0.899 (11) | 0.724 (18) | 0.879 (14) | 0.910 (44) | 0.978 (8) | 0.756 (2) |
| `rrf` | after | 0.899 (11) | 0.725 (18) | 0.878 (14) | 0.943 (44) | 0.989 (8) | 0.760 (2) |
| `keyword` | before | 0.948 (11) | 0.674 (18) | 0.912 (14) | 0.853 (44) | 0.916 (8) | 0.679 (2) |
| `keyword` | after | 0.982 (11) | 0.717 (18) | 0.935 (14) | 0.924 (44) | 0.988 (8) | 0.632 (2) |

Top score of answerable against no-answer queries, held_out:

| variant | rule | median top score, answerable | no-answer | no-answer AUC | no-answer past gate |
|---|---|---|---|---|---|
| `max` | before | 6.284 | 4.638 | 0.669 | 0.656 |
| `max` | after | 7.499 | 5.480 | 0.739 | 0.656 |
| `rrf` | before | 0.837 | 0.779 | 0.694 | 0.719 |
| `rrf` | after | 0.860 | 0.785 | 0.682 | 0.688 |

`keyword`, held_out: the ten hits against the hits the keyword leg scored

| rule | hits | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 | zero-score hits in the top 10 |
|---|---|---|---|---|---|---|---|
| before | all ten | 0.841 | 0.820 | 0.742 | 0.928 | 0.938 | 0.51 |
| before | scored only | 0.841 | 0.820 | 0.742 | 0.928 | 0.938 | |
| after | all ten | 0.893 | 0.877 | 0.825 | 0.949 | 0.969 | 0.45 |
| after | scored only | 0.893 | 0.877 | 0.825 | 0.949 | 0.969 | |

### dev: `k` under `rrf`

| variant | rule | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 |
|---|---|---|---|---|---|---|
| `rrf:k=1` | before | 0.853 | 0.827 | 0.758 | 0.921 | 0.933 |
| `rrf:k=1` | after | 0.869 | 0.845 | 0.788 | 0.915 | 0.952 |
| `rrf:k=2` | before | 0.851 | 0.821 | 0.746 | 0.921 | 0.946 |
| `rrf:k=2` | after | 0.865 | 0.836 | 0.764 | 0.933 | 0.952 |
| `rrf` | before | 0.854 | 0.822 | 0.746 | 0.921 | 0.952 |
| `rrf` | after | 0.855 | 0.823 | 0.739 | 0.927 | 0.952 |
| `rrf:k=5` | before | 0.839 | 0.800 | 0.703 | 0.915 | 0.952 |
| `rrf:k=5` | after | 0.838 | 0.799 | 0.697 | 0.909 | 0.952 |
| `rrf:k=10` | before | 0.800 | 0.746 | 0.612 | 0.915 | 0.946 |
| `rrf:k=10` | after | 0.808 | 0.754 | 0.624 | 0.909 | 0.958 |

### The identifier guard on the labelled pairs

| label | pairs | passed the guard, before | after | would merge at 0.85, before | after |
|---|---|---|---|---|---|
| paraphrase | 118 | 51 | 50 | 47 | 46 |
| related_distinct | 309 | 19 | 19 | 9 | 9 |
| unrelated | 120 | 0 | 0 | 0 | 0 |

Pairs whose answer changed:

| pair | label | family | split | cosine | before | after |
|---|---|---|---|---|---|---|
| `p-emb-04-para` | paraphrase | rewording | held_out | 0.9294 | same | differ |

## Files

- `runs/before-dev.json`, `runs/after-dev.json`: `max`, `rrf` and `keyword` on `dev`, old and new search rule.
- `runs/before-confirm.json`, `runs/after-confirm.json`: the same with `--held-out`, run once with these programs (see Method for the earlier score). They report both splits; their `dev` numbers can differ from the `dev` runs in the third decimal, because the daemon's recency term reads the wall clock.
- `runs/before-dev-k.json`, `runs/final-dev.json`: `k` in 1, 2, 3, 5, 10 on `dev`, old rule and final tree.
- `runs/*.queries.jsonl`: per query, the top three concept ids and the top score. Ids, families and numbers only.
- `runs/pairs-before.json`, `runs/pairs-after.json`: the `eval_measure` reports. They are equal apart from the timing, since the cosines do not depend on the guard.
- `runs/guard-pairs.json`: the guard per label, and the pairs whose answer changed.

## Not measured

- Only BGE-M3. EmbeddingGemma 2 and Qwen need their embedding servers, which were not run. The keyword leg does not depend on the embedder, so the `keyword` rows hold for any; `max` and `rrf` do not.
- The weights are `BAAI/bge-m3` `pytorch_model.bin` (f32), not candle's default f16 artifact, which was not in the local cache. `max` before the change gives 0.792 on `dev` here against 0.790 in `evidence/issue-173-fusion/runs-v2/`.
- No real store. The dogfood ledger was not read.

## Re-run

```bash
BEFORE=/path/to/before-tree CONFIG=embedder.toml bash evidence/issue-374-tokens/run.sh
python3 evidence/issue-374-tokens/summarise.py
```

`run.sh` says how to make the before tree and what the settings file holds.
