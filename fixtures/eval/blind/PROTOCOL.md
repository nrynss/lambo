# The blind slice: protocol (#190)

Protocol revision 4, 2026-12-25. Revision 1 was written before any concept, question or label of the slice existed, and committed together with the corpus. Revision 2 was written before any label existed and before any question was committed or read by anyone working on the slice, but while the questions were being written. Revisions 3 and 4 were written after the freeze: they correct statements about the slice and record a weakness of it, and change no rule by which it was made. Section 13 says what each revision changed, what the git history shows of the order of the work, and what rests on the operator's word. A labeller or a question writer who reads only the part addressed to them can work from it.

## 1. What the slice is for

The v0 set beside this directory cannot give an independent number: its split puts one subject on both sides, its held-out half has been read for every change since October 2026, and its no-answer queries were written to have no answer (see `../README.md`). This slice is built so that those three faults cannot happen. Its first use is the abstention gate (#174), which needs at least 100 questions that the memory cannot answer to tune on, and at least 100 more to be judged on.

The slice has two sides. The **calibration** side is for tuning. The **evaluation** side is read once for each claim, and every read is written down. A number from the evaluation side counts as independent only while every rule in section 11 holds.

Every label here is made by a model. Section 10 says what that can show and what it cannot. Until a person has checked a sample, every report on this slice says "model labels, not audited".

## 2. The order of work

The work is done in this order, and each step is its own commit. The commits show only a part of the order; section 13, under revision 3, says which part.

1. This protocol.
2. The corpus and the groups (`corpus.json`, `groups.json`). The task sheet for the question writers is made at the same time and is kept outside the repository.
3. The questions (`queries.json`), written by models that are given the task sheet and no other file of the slice. Section 10 says what else their sessions hold.
4. The labels (`labels-a.json`, `labels-b.json`), the agreement report and the manifest (`manifest.json`). This commit is the freeze.
5. Only after the freeze is merged may any embedding or score be computed on the slice. Each read of the evaluation side is added to `reads.md`.

Whoever builds the corpus does not write questions and does not label. Whoever writes questions does not label. Nobody who labels or writes questions has seen a score, a rank or a recall result for any text of the slice, because none exists before step 5. Writers and labellers are not blank, though: each runs as an agent session that also holds standing rules about this project (section 10).

## 3. The corpus

The corpus is about 150 concepts. It is small on purpose: a labeller can read all of it for every question, so "no answer" means "two readers read everything and found none", and not "a search found none".

Each concept is one fact, in the shape an agent would store in memory: a **decision** with its reason, a **constraint** (a rule that must hold), an **observation** (something measured or found), or an **action** (something done, with its effect). The text is copied or shortened from its source. It is not reworded to be easy or hard to find, and nothing is added that the source does not say.

A source is public text of the nrynss/lambo repository dated after 2026-10-27, the day the last v0 item was labelled: a pull request merged after that day, an issue closed after that day, or an entry of `CHANGELOG.md` in release 0.9.0 or later that names an issue or pull request of the group. Each concept records its source (the URL, or the file and commit) and the source's date. Text that is not public in that repository is never used. A concept holds no name of a person, no employer, no machine name, no address and no local path. No text of the private ledger and no stored memory is used.

Concept ids are `bc-001`, `bc-002` and so on, given in the order of the SHA-256 of the seed, a colon and the concept's text, so an id says nothing about the subject, the side or the source.

## 4. Groups, the seed and the split

A **group** is a source issue with its pull requests. Issues and pull requests are joined into one group when a pull request closes the issue, when a pull request's title names the issue or another pull request by number, or when an issue's title names another issue by number. Joining is carried through: if one pull request names three issues, all are one group. A group that holds an issue is called `issue-N` after its lowest issue number. A pull request joined to no issue is its own group, `pull-N`.

**The seed is `lambo-190-blind-v1`.** Section 13, under revision 3, says how it was chosen. For a group id `g`, take `h`, the SHA-256 of the text `lambo-190-blind-v1:g` in hexadecimal. The first eight digits of `h`, read as a number, decide the side: even is **calibration**, odd is **evaluation**. The next eight digits, read as a number, decide whether the group is in the corpus: even is **in the corpus**, odd is **held back**.

All concepts and all questions of a group are on the group's side. No concept is taken from a held-back group, or from a group whose issues are all still open and which has no merged pull request. Questions are written for every group that holds an issue opened after 2026-10-27, held back or not. The held-back groups are what makes "no answer" a found fact and not a written one: their questions come from the same kind of task, by the same writer, as the questions that do have an answer.

The retrieval universe is the whole corpus, both sides together. A question has no answer only if no concept of either side answers it.

## 5. For the question writer

You are given a list of tasks. Each task is the title and the first paragraph of an issue that someone opened in a software project. You are given nothing else of the project: not the fix, not the discussion, not the project's memory.

Your session may also hold standing rules for agents that work on this project: the repository's `AGENTS.md` and the operator's own agent rules. They state some facts about the project, such as how the writer lease works, which part owns the vector width and how durable names are matched. Do not draw on them. Write what the task's title and paragraph alone would make you ask, as if you had never read those rules. Do not use any tool, file or memory service.

Imagine you are an engineer or a coding agent who has just been handed the task. The project keeps a shared memory of past decisions, rules, findings and work done. Before you start, you ask that memory questions. For each task, write **eight** questions you would ask, numbered 1 to 8 in the order you think of them.

Write each question so that it stands alone: someone who has not seen the task must be able to understand it. Ask about one thing per question. Ask what you would truly want to know before starting, such as how a part works now, what was decided before and why, what must not be broken, what was tried, or what a term means. Do not ask the memory to do the task. Do not copy the title as a question. Do not write the issue number, a person's name or a file path that the task does not give. Do not try to guess what the memory holds, and do not try to write questions that have, or lack, an answer: you cannot know, and it is not your job. Use your own words; some questions may use the task's terms and some may not.

Return, for each task, its group id, the issue number and the eight questions in order.

**Batches.** The tasks may be shared out among several writers; each task has one writer. Batch `b` is every question numbered `b`. Batches are labelled in order, and the stop rule in section 8 decides how many are used. Two questions with the same text after trimming and lower-casing are one question: the one in the lower batch, then the lower issue number, is kept. A question that names a person, an employer, a machine or a local path is removed before labelling, by that rule alone. Question ids are `bq-0001` and so on, in the order of the SHA-256 of the seed, a colon and the question's text.

## 6. For the labeller

You are given the corpus and a list of questions. For each question you say which concepts answer it and which help. You do this from the texts alone. You have no search tool and no other source. You do not know who wrote a question, which task it came from or which side it is on, and you must not try to find out. Another labeller does the same work; you never see their labels.

Your session may also hold standing rules for agents that work on this project: the repository's `AGENTS.md` and the operator's own agent rules. They state some facts about the project, such as how the writer lease works, which part owns the vector width and how durable names are matched. **A fact you know from those rules is not in the corpus, and you must not use it.** Grade a concept only by what its own text states. If you could answer a question from those rules, but no concept states the answer, both lists are empty.

For every question, read the whole corpus. Then return two lists of concept ids:

- **`answers` (grade 2).** A concept is an answer if an agent that got back this concept alone would have its question settled. The concept must state the thing asked for. A concept that shows the question rests on a wrong belief also settles it, and is an answer.
- **`helps` (grade 1).** A concept helps if it gives part of what was asked, or a fact needed on the way to the answer, but would leave the agent still looking. When two concepts answer only together, both help and neither is an answer.

A concept on the same subject that does not say what was asked is neither. Being about the same part of the system is not enough. Do not use what you know about the project from elsewhere: if the corpus does not say it, it is not there. Do not reason "this must be so, given that": label what the texts state. If you cannot decide between two grades, give the lower one. Both lists may be empty, and for many questions they will be. Do not look for a share of answered questions that seems right; there is no target.

A question's **class** follows from your two lists and from nothing else. Any answer: `answerable`. No answer but some help: `partial`. Both lists empty: `no_answer`. You do not write the class.

**Worked examples.** These are about a made-up print shop system. Nothing in them is in the slice. The corpus:

- `x1`: "Orders over 500 sheets go to the offset press, not the digital one, because the digital press costs more per sheet above that size."
- `x2`: "The price table is loaded once at start. A changed price needs a restart."
- `x3`: "The queue service refused jobs for forty minutes on 3 March because its disk was full. The log folder was moved to a larger disk."
- `x4`: "A job may not be deleted while it is printing."

1. "Which press prints an order of 800 sheets?" `answers: [x1]`. The concept states the rule, and 800 is over 500. Class: answerable.
2. "Why do large orders skip the digital press?" `answers: [x1]`. The reason is in the concept. Answerable.
3. "I changed a price and the old one still shows. Why?" `answers: [x2]`. The words differ from the concept's, but it settles the question. Answerable.
4. "How do I reload prices without stopping the service?" `answers: [x2]`. The question believes there is a way; the concept says a restart is needed, so the belief is wrong and the agent has what it needs. Answerable.
5. "What caused the outage in March and can it happen again?" `answers: []`, `helps: [x3]`. The cause is stated. Whether it can happen again is not: a larger disk can fill too. Partial.
6. "Can a customer cancel a job that is already on the press?" `answers: []`, `helps: [x4]`. Deleting is forbidden while printing, but cancelling for a customer may be a different thing, and the corpus does not say. Partial.
7. "What does the offset press cost per sheet?" Both lists empty. `x1` is about the offset press and about cost, and still states no price. Class: no_answer.
8. "Who approves a discount?" Both lists empty. Nothing in the corpus is about discounts. No_answer.
9. "Which disk holds the price table?" Both lists empty. `x2` and `x3` share words with the question and neither says. No_answer.
10. "Is the digital press cheaper for 200 sheets?" `answers: []`, `helps: [x1]`. The concept says digital costs more above 500 sheets. That it is cheaper below is likely but is not stated. Partial.

Each labeller gets the corpus as ids and texts only, without groups, sides, kinds or sources, in its own random order, and the questions as ids and texts only, in its own random order. The orders are drawn with the seed, the labeller's slot (`a` or `b`) and the word `corpus` or `questions`. A label file is `{"labeller": the exact model id, "labels": [{"query": id, "answers": [...], "helps": [...]}]}`, with one entry for every question.

## 7. What follows from the labels

A question's class for one labeller is as in section 6. A question is **agreed** when both labellers give it the same class. Its kind in `queries.json` is that class when agreed, and `disputed` otherwise. Kinds are computed, never typed in.

One more kind is computed. If either labeller names, as an answer or as a help, a concept of the other side than the question's own, the question is `cross_side`, whatever its class. It counts in neither class and is reported. This keeps the rule that no subject is on both sides: a question on the evaluation side is never answered by a concept that calibration questions also lean on.

For an agreed answerable question, the relevant concepts are those that either labeller named, with the grade each gave; a measurement says which of the two it uses (the concepts both graded 2, or those either did) and reports the other beside it.

## 8. The stop rule

Label batch 1, then batch 2, and so on. After each batch, count the agreed `no_answer` questions on each side, leaving out `cross_side` ones. **Stop after the first batch at which both sides have at least 100.** All questions of every labelled batch stay in the slice; none is trimmed to make the count exact. Batches after the stop are not labelled and are not committed. If all eight batches are labelled and a side is still under 100, the slice is frozen as it is and every report says that the side is short and by how much.

The rule looks at labels only. No score exists when it is applied.

## 9. Agreement and disputes

`scripts/eval/agreement.py` computes, for each side and for the whole: the table of classes; raw agreement; agreement on `no_answer`, on `answerable` and on `partial` separately; Cohen's kappa; for questions both call answerable, the overlap of their answer sets; a 95% interval for each, from resampling whole groups, since questions about one subject are not independent; and the list of every dispute. Its output is committed with the labels. Agreement per class is read beside kappa, because kappa misleads when one class holds most of the questions, as `no_answer` may here.

**Disputes are kept and reported, never dropped in silence** and never settled by a third model or by the person running the work. Dropping them would leave only the easy questions. A measurement on this slice gives its main number on agreed questions, and beside it the same number twice more: with every disputed question counted as `no_answer`, and with every disputed question counted as `answerable`. If the three numbers do not lead to the same conclusion, there is no conclusion. Section 11 asks for one number more, without the questions that do not stand alone. Counts of `partial`, `disputed` and `cross_side` questions are given for each side.

If kappa on the calibration side is below 0.6 after a batch, the instructions in section 6 are at fault. They are revised under a new protocol revision, the batches labelled so far become development data and are marked so, and labelling starts again on batches not yet labelled, by labellers that have not seen the old labels. Agreement on the evaluation side is reported and is never used to choose, drop or reorder items.

## 10. What model labels can and cannot show

Two models that agree show that the instructions are clear enough to be followed the same way twice, and they catch slips. They do not show that the labels are right. Both may miss the same thing, and much of this repository's text was itself written by models. Two agreeing models are one opinion with less noise.

**The labellers of this slice are two different Claude models. That is one model family, and every report on the slice must say so**, in these or like words: "labelled by two models of one family (Claude); model labels, not audited". Two models of one family share more blind spots than two of different families would, so their agreement is weaker evidence than the same agreement across families. The question writer is also a model, and the report names it.

The exact model ids are fields of `manifest.json`, filled in at the freeze: `labellers.a.model`, `labellers.b.model`, `labellers.a.family`, `labellers.b.family` and `writer.model`. The two labeller ids must differ. Each labeller runs in its own fresh session and is given sections 6 and 7 of this file, the corpus and the questions, and no other file of the slice. Each writer runs in its own fresh session and is given the task sheet with the instructions of section 5.

**These sessions are not empty.** Each is an agent session whose standing context also holds this repository's `AGENTS.md` and the operator's own agent rules. Those rules state some facts about the project: the writer lease, the vector width, durable names and others. What the sessions do not have is this: a writer has no access to the corpus, and neither a writer nor a labeller has a search tool, a score, or sight of another writer's or labeller's work. Writers are told not to draw on the standing rules, and labellers are told that a fact known from them is not in the corpus. Nothing checks that they obey. The manifest records what the sessions held in `sessions.standing_context`, a list that names each thing in a session's standing context beyond what this protocol gives it.

The missing piece is a person. The owner labels 40 agreed questions drawn at random with the seed, 20 from each class, without seeing the model labels, and the error rate of the agreed labels is reported from that. When that is done, the manifest records it and reports may drop "not audited".

## 11. What "independent" means

A number from the evaluation side is independent only if all of these hold.

1. No item was chosen, ordered, dropped or labelled with a score, a rank or a hit list from Lambo. The code under test is not used to find candidates.
2. The texts and the questions are dated after the data that the measured constants were tuned on.
3. The question writer and the labellers did not write or tune the code that is measured, and did not see its results.
4. No subject is on both sides: a group has one side, and `cross_side` questions are set aside.
5. The hashes in the manifest were recorded, and merged, before the first run.
6. Every read of the evaluation side is in `reads.md`, with the date, the revision of the code, the claim it was read for and what was changed afterwards.

**A known weakness, not a rule that holds.** The sessions of the writers and the labellers held standing agent rules that state facts about the project (section 10). A writer may have asked about what those rules brought to mind, and a labeller may have leaned on them in spite of the instruction. Both would bend the slice towards what the rules cover, and neither can be seen in the files. A report that quotes a number from this slice names this weakness beside "model labels, not audited".

**A second known weakness: 20 questions do not stand alone.** Section 5 asks for questions that someone who has not seen the task can understand, and nothing checked that before the labelling. After the freeze all 602 were read for it, by a criterion that was written down first. A question is listed when a reader who knows the project and has read the corpus, but has not seen the issue, cannot tell what it is about, because it points at something that it neither names nor describes: a pronoun or a demonstrative with nothing in the question to refer to, a definite phrase ("the X") for a thing that only the issue introduces, or a comparison whose other side is missing. A question that is only broad, or that uses a name the reader may have to look up, is not listed. In doubt, a question is listed when two readings about different parts of the project are both natural.

| Kind | Calibration | Evaluation |
|---|---|---|
| `no_answer` | 1 of 124: `bq-0088` | 8 of 138: `bq-0029`, `bq-0075`, `bq-0255`, `bq-0347`, `bq-0406`, `bq-0464`, `bq-0485`, `bq-0521` |
| `answerable` | 0 of 12 | 1 of 26: `bq-0230` |
| `partial` | 1 of 46: `bq-0048` | 3 of 78: `bq-0153`, `bq-0222`, `bq-0530` |
| `disputed` | 1 of 12: `bq-0418` | 2 of 32: `bq-0152`, `bq-0214` |
| `cross_side` | 1 of 79: `bq-0027` | 2 of 55: `bq-0040`, `bq-0356` |
| All | 4 of 273 | 16 of 329 |

A labeller saw only a question's id and text, so for these a `no_answer` may mean that nobody could tell what was asked, and not that the corpus lacks the answer. The files stay as they were frozen and no question is dropped: a measurement gives its main number with these questions in it and, beside it, the same number without them. Without them 123 agreed `no_answer` questions are left on the calibration side and 130 on the evaluation side, so both sides still have the 100 of section 8. The read was made by one model, `claude-opus-5-6`, which also worked on the scripts that check the slice, and no second reader has repeated it. Eleven more were close calls and are not listed: `bq-0098`, `bq-0116`, `bq-0124`, `bq-0131`, `bq-0144`, `bq-0250`, `bq-0348`, `bq-0359`, `bq-0411`, `bq-0457` and `bq-0535`. With those left out as well, 121 and 127 would remain. `reads.md` logs the read. A later slice should have its questions read for this before they are labelled.

After a constant has been chosen with knowledge of an evaluation-side result, that side is development data for that constant, and `reads.md` says so. The owner's check in section 10 adds a seventh point: the labels do not rest on models alone.

## 12. The files

- `groups.json`: every group, as `{id, issues, pulls, side, corpus, concepts}`, where `corpus` is the hash's verdict and `concepts` the number taken.
- `corpus.json`: `{id, group, side, kind, text, source, source_date}`, with `kind` one of `decision`, `constraint`, `observation`, `action`, and `source` either `{url}` or `{file, commit}`.
- `queries.json`: `{id, group, side, issue, batch, query, kind}`, with `kind` computed as in section 7.
- `labels-a.json`, `labels-b.json`: as in section 6.
- `agreement.json`: the output of `scripts/eval/agreement.py`.
- `manifest.json`: the protocol revision the slice was labelled under, the seed, the dates, the model ids of section 10, `sessions.standing_context` as section 10 describes it, the number of batches labelled, the counts of each kind on each side, and the SHA-256 of every other file here.
- `reads.md`: the log of section 11.

`scripts/eval/check_blind.py` checks what can be checked from the files: the schema, the hash rule for every group, that no group is on both sides, and that no text is shared with v0. From the questions and the labels it computes again every kind, the agreement report, and the manifest's counts, number of questions and number of batches, and it refuses a difference. It also applies the stop rule of section 8 to the kinds, and the kappa rule of section 9 to the labels of every batch. Of the hygiene rules in sections 3 and 5 it covers only what has a form to search for: home and temporary paths, e-mail and IP addresses, account handles, and known kinds of key. **It cannot detect the name of a person, an employer or a machine.** That no text holds one rests on whoever read the texts, and no file here shows that reading.

## 13. Changing this protocol

A change gets a new revision number at the top and its own commit, and says what it changed and why. A change made after labels exist cannot be used to keep or drop a labelled item, except through the kappa rule of section 9.

**Revision 2, 2026-12-25.** Revision 1 said that writers and labellers get "nothing else". That was not quite true: each runs as an agent session whose standing context also holds this repository's `AGENTS.md` and the operator's own agent rules. Sections 2, 5, 6 and 10 now say so, section 5 tells writers not to draw on those rules, section 6 tells labellers that a fact known from them is not in the corpus, section 11 lists it as a known weakness, and the manifest gains `sessions.standing_context` (sections 10 and 12). Section 5 also now says that the tasks may be shared out among several writers. The three question writers were started while this revision was being written, so it does not come before the first question was written; they were given instructions of the same content (work only from the sheet, do not draw on the standing rules), and the revision was made before any label existed and before any question was committed or read by anyone working on the slice. No concept, group, seed, class or stop rule changed.

**Revision 3, 2026-12-25.** Written after the labels and the freeze, when a review of the slice found four things in this file that were wrong, said too much or were missing. No rule, class, stop rule, concept, group, side, question, label or kind changed, and the text given to writers and labellers (sections 5 to 7) is the same as in revision 2. The clock times below are the operator's local time, as in the commits (+05:30).

*The first commit.* Revision 2 said that revision 1 was "written and committed before any concept, question or label of the slice existed", and the message of the commit that added revision 1 says the same. It was written before any concept, but the corpus was finished by the time it was committed. Revision 1 was first written at 15:44:57 and the corpus was finished at 15:54:32; the two were then committed one after the other with one time, 15:55:47. So revision 1 was written before any concept and committed together with the corpus.

*What the commits show.* Section 2 said that each step is its own commit "so that the order can be checked later", and the top of this file said that the git history shows the order. The history shows that the corpus, the groups and revisions 1 and 2 were committed before the questions and the labels, and that the corpus and the groups have not changed since. It does not show that the questions came before the labels: the two commits carry one time, 16:14:00, and the `queries.json` of the first already holds the kinds computed from the labels of the second. A commit's time is also no more than what the committing machine wrote. The rest is the operator's word: that revision 1 was written before any concept and the questions before any label, and the two earlier times above. The session logs, which are not public, were read by the operator's side only; they give the time of the seed script below, and they show each writer and each labeller opening only its own sheet. Two things were not verified at all: that the writer's model is the one the manifest names, since the writers' files do not name it, and that no embedding or score was computed on the slice before the freeze.

*The seed.* Revisions 1 and 2 gave the seed and did not say how it was chosen. At 15:41:58, about three minutes before revision 1 was first written, a script printed the number of groups and of tasks on each side for five seeds, `lambo-190-blind-v1` to `lambo-190-blind-v5`. The first of them, `lambo-190-blind-v1`, which is also the script's default, was used. No concept, question or label existed then. Because those counts had been printed, it cannot be said that the seed was chosen without sight of the splits.

*The checker.* Section 12 said that `check_blind.py` checks the hygiene rules of section 3. It searches for patterns, and a name has none, so it cannot detect the name of a person, an employer or a machine. The step that removes questions before labelling (section 5) uses the same search, so the 0 private questions in the manifest's `removed_before_labelling` means only that no pattern was found. Section 12 now says what is searched for, and what else the checker computes since this revision.

The manifest keeps `protocol_revision` at 2, because the slice was labelled and frozen under revision 2. Its hash of this file is the hash of the newest revision, and a note in it says which that is.

**Revision 4, 2026-12-25.** Written after the freeze, when a review of the pull request pointed out that some questions name nothing that says what they are about. Section 11 now lists the questions that do not stand alone, with the criterion and the counts, and asks a measurement to give its number without them too; section 9 points to it. Section 12 now also names the stop rule and the kappa rule among the things the checker applies, which it did not do when the slice was frozen. No rule by which the slice was made, no class, concept, group, side, question, label or kind changed, and the text given to writers and labellers (sections 5 to 7) is the same as in revision 2.
