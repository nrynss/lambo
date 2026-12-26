# The first measurement on the blind slice (#190, for #174)

**Every number here is labelled by two models of one family (Claude); model labels, not audited.** The labellers were `claude-opus-5-6` and `claude-fable-5-2`, and the questions were written by a third model, `claude-sonnet-5-6`. Two weaknesses belong to every number (`fixtures/eval/blind/PROTOCOL.md`, section 11). The sessions of the question writers and the labellers held standing agent rules that state facts about the project, so the slice may lean towards what those rules cover; and 20 of the 602 questions do not stand alone, so a `no_answer` label for one of them may mean that nobody could tell what was asked.

**"Works" could not come out.** Each of the 32 disputed evaluation questions is a false answer in one of the two dispute counts or a lost answer in the other, and for "works" those two counts may hold 28 errors together. The slice could show that a rule fails, or leave it open. The plan said so before any score existed (`PLAN.md`, section 1).

## The result

The question was whether recall can tell "nothing stored answers this" on questions nobody tuned on, with a bar set on other questions. Three rules were fixed beforehand and measured in one read of the evaluation side.

**The outcome is "cannot say" for each of the three.** No rule is recommended, none is ruled out, and nothing in the engine and no constant changes.

A **false answer** is a no-answer question that the rule answers. A **lost answer** is an answerable question that it does not answer; one that is answered counts as answered also when its best concept is a wrong one. The brackets are 95% intervals. A count says "works" when both intervals end at 0.20 or below, "does not work" when one of them lies wholly above 0.20, and "cannot say" otherwise; a rule fails when all four counts say so. Each rule is to be read alone: the plan allows no comparison between them, and three rules are three chances of a wrong word.

**`two_legs`**: answered when recall's best BM25 is above 11.0873 or its best cosine is above 0.5842 (α = 0.05 for each bar). This is what #174 proposes now. Outcome: **cannot say**.

| Count | False answers | Lost answers | Says |
|---|---|---|---|
| Agreed questions | 25 of 138: 0.181 [0.111, 0.256] | 10 of 26: 0.385 [0.202, 0.667] | does not work: too many lost answers |
| Disputes as `no_answer` | 40 of 170: 0.235 [0.173, 0.306] | 10 of 26: 0.385 [0.202, 0.667] | does not work: too many lost answers |
| Disputes as answerable | 25 of 138: 0.181 [0.111, 0.256] | 27 of 58: 0.466 [0.333, 0.610] | does not work: too many lost answers |
| Agreed, standing alone | 24 of 130: 0.185 [0.110, 0.262] | 9 of 25: 0.360 [0.179, 0.643] | cannot say |

Three of the four counts say "does not work", the agreed questions among them, each time for lost answers; two of the three rest on the same 10 of 26. The fourth leaves the outcome open by one question: 9 of 25 are lost, and the word needs at least 10. Seen afterwards: on the agreed questions the interval of the false answers starts at 0.111, above the 0.10 that the bars promise.

**`confidence`**: answered when recall's `noisy-or-v0` value is above 0.7646 (α = 0.10). Outcome: **cannot say**.

| Count | False answers | Lost answers | Says |
|---|---|---|---|
| Agreed questions | 23 of 138: 0.167 [0.107, 0.240] | 9 of 26: 0.346 [0.158, 0.667] | cannot say |
| Disputes as `no_answer` | 40 of 170: 0.235 [0.163, 0.321] | 9 of 26: 0.346 [0.158, 0.667] | cannot say |
| Disputes as answerable | 23 of 138: 0.167 [0.107, 0.240] | 24 of 58: 0.414 [0.286, 0.591] | does not work: too many lost answers |
| Agreed, standing alone | 22 of 130: 0.169 [0.105, 0.245] | 8 of 25: 0.320 [0.143, 0.625] | cannot say |

One of the four counts says "does not work", the one that takes disputes as answerable. Seen afterwards: on the agreed questions the interval of the false answers starts at 0.107, above the 0.10 that the bar promises.

**`cosine`**: answered when the best cosine alone is above 0.5603, with concepts embedded as a one-concept derive stores them (α = 0.10). Outcome: **cannot say**.

| Count | False answers | Lost answers | Says |
|---|---|---|---|
| Agreed questions | 13 of 138: 0.094 [0.051, 0.156] | 8 of 26: 0.308 [0.143, 0.536] | cannot say |
| Disputes as `no_answer` | 27 of 170: 0.159 [0.106, 0.223] | 8 of 26: 0.308 [0.143, 0.536] | cannot say |
| Disputes as answerable | 13 of 138: 0.094 [0.051, 0.156] | 26 of 58: 0.448 [0.317, 0.585] | does not work: too many lost answers |
| Agreed, standing alone | 13 of 130: 0.100 [0.054, 0.165] | 7 of 25: 0.280 [0.121, 0.500] | cannot say |

One of the four counts says "does not work", the one that takes disputes as answerable. Seen afterwards: on the agreed questions the interval of the false answers runs from 0.051 to 0.156, with the 0.10 that the bar promises inside it, so it shows neither that the promise is kept nor that it is broken.

The bars come from the 124 agreed no-answer questions of the calibration side and decide in all four counts. The reports also give each count under the bars of its own calibration questions, which decide nothing.

## What this says for #174, and what it does not

- **The limit of #174 is not shown for any rule.** #174 asks for at most α + 0.02 = 0.12 false answers, and no interval ends at or below 0.12. With 138 questions that takes 8 false answers or fewer, and even then the interval from resampling groups may end higher. A rule that truly gives 10% has 8 or fewer with a chance of 6% if the questions are independent, which is what the plan's 6% assumes without saying so; questions of one group are alike, and the chance is then another one.
- **Each rule lost answers.** On the agreed questions 8 to 10 of 26 answerable ones were taken for "nothing stored". The 26 come from 12 groups, one of which holds 9 of them, so the intervals are wide: the lowest starts at 0.143 and the highest ends at 0.667. #174 sets no limit for lost answers; the 0.20 is this plan's.
- **What the disputes do.** Of the 32 disputed questions one labeller called 21 `no_answer` and the other `partial`, and one called 11 answerable and the other `partial`. They make "works" impossible. Counted as answerable they give "does not work" for lost answers under each rule, but that is the harshest reading: neither labeller called those 21 answerable. Without the two dispute counts each outcome would still be "cannot say".
- **How far it reaches.** One embedder (BGE-M3), one project, 96 concepts, and questions a model wrote from issue texts. No question is a real recall query.

**Seen afterwards, so not a finding of the plan.** The plan has no word for a false-answer rate that is above 0.10 and below 0.20, and where the interval starts is given under each rule for that reason. The plan names three things, known beforehand, that can let a bar at 0.10 pass more than that on new questions: the questions come in groups, so the bar itself varies with the calibration set; the evaluation side holds other subjects by design; and its corpus is larger (96 concepts against 65), which by the plan's upper guide turns 0.10 into 0.144. This read cannot tell them apart.

## Beside the rules, deciding nothing

**Scores of the agreed no-answer questions on the two sides:**

| Score | Calibration p10, p50, p90 | Evaluation p10, p50, p90 |
|---|---|---|
| BM25 | 4.90, 7.09, 9.75 | 5.66, 7.84, 11.51 |
| Confidence | 0.586, 0.684, 0.761 | 0.612, 0.698, 0.784 |
| Cosine (`self`) | 0.447, 0.507, 0.559 | 0.431, 0.502, 0.560 |

**Size check, decides nothing.** The mean false-answer rate of the `cosine` rule under the same bar if the evaluation corpus held only as many of its concepts as the calibration corpus has, drawn at random; computed over all such draws, not from a sample of them. It cannot be higher than the main rate. It is not a corrected result: the main rate is the result. Lost answers have no such number, and the larger corpus makes them look fewer. It is 0.071 beside the main rate of 0.094.

**Concepts embedded as their bare text** (`cosine_raw`, bar 0.5757): on the agreed questions 17 of 138 false answers, 0.123 [0.073, 0.190], and 8 of 26 lost ones, 0.308 [0.143, 0.536]. It has no outcome.

**Retrieval of the 26 agreed answerable questions by cosine**, with the concepts both labellers graded 2 as relevant:

| Framing | hit@1 | hit@5 | MRR |
|---|---|---|---|
| `self` | 16 of 26: 0.615 [0.406, 0.889] | 24 of 26: 0.923 [0.749, 1.000] | 0.742 [0.619, 0.931] |
| `raw` | 14 of 26: 0.538 [0.334, 0.842] | 25 of 26: 0.962 [0.804, 1.000] | 0.704 [0.575, 0.896] |

**Counts.** Every one of the 148 and the 196 questions ran both the keyword and the vector leg, and none is the name of a concept. The evaluation side also holds 78 `partial` and 55 `cross_side` questions, which are in no class and were never embedded. Recall's best cosine and the program's own differed by less than 0.000001.

## The calibration side

Its false answers are in sample: 10 of 124 for `two_legs`, 11 of 124 for `confidence` and for `cosine`, which is what a bar of that rank leaves. No outcome is drawn from it. Its 12 answerable questions come from 6 groups; 4, 4 and 2 of them are lost.

## How it was run

- **Order.** The plan was committed (`6d7b387a`) before the first command. The calibration run started at 21:22:19 on 2026-12-26 (+05:30) and was committed (`b3cad8c1`) before the evaluation run started at 21:24:32. Both ran once. No run failed, and no code changed in between or since.
- **Before the plan closed** an earlier version of it, with one rule and an outcome that the slice cannot give, was replaced, and a review corrected four sentences of the present one. An earlier version of the program had run once on the calibration side with the fixture embedder, whose vectors are a hash of the text. `PLAN.md` says so at its top.
- **Program.** `examples/eval_measure`, SHA-256 `7d44242e19603911afe4a351791c4434fe8580950241ded12fa11c2cec5693d4` for both runs. The evaluation run took its bars from the calibration report bit for bit.
- **Embedder and machine.** Candle BGE-M3, weights `68440cc1b73b…`, CPU, six threads, offline, on an Apple M3 Pro. The commands are in `PLAN.md`, section 9.
- **The read** is entry 2 of `fixtures/eval/blind/reads.md`. A rule, a bar, an α or a score chosen with knowledge of this result has the evaluation side as development data.

**Checked again.** A separate Python program computed all 96 rates of the three rules, their intervals, the words, the outcomes and the size check again from the two reports, and found no difference. The reports hold the errors and questions of each group as sorted pairs, without names, so anyone can do the same without a second read.

## What a slice would need to answer the question

- Disputes settled by a person, or fewer of them. With 32 counted questions in dispute no rule can come out as "works".
- More answerable questions from more groups. With 26 at most one may be lost.
- An audit of the labels by the owner (section 10 of the protocol), which is still open.
- Real recall queries. None is in this slice.

| File | What it holds |
|---|---|
| `PLAN.md` | the plan, closed before the first run |
| `embedder.toml` | the embedder of both runs |
| `runs/calibration.json` | the calibration report, with the bars |
| `runs/evaluation.json` | the evaluation report |
