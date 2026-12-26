# Changelog

## Unreleased

## 0.18.0 (2026-12-27)

### Highlights

- **Every existing store needs `lambo provision` before this version opens it.**
  Stop every process and back up first; see Upgrading below.
- A text with and without its final full stop, or in quotes, is one memory, with
  a few exceptions. It was two, and a citation with the full stop missed the
  rule stored without it (#374).
- Search finds a word that ends a sentence or sits beside punctuation (#374).
- Lambo no longer folds a text into a memory that says something else: two
  actions that differ in direction are two (#385), a statement is a durable
  name's concept only in that concept's word order (#402), a label that
  matches two concepts is refused (#403), and `limit <5` does not merge into
  `limit >5` (#374).
- `lambo serve` no longer loses a healthy session's lease to a late release of
  its own (#395), and `lambo re-embed` pins its canary before it gives the
  lease up (#396).
- `Memory::demote` stores a whole chunk or nothing (#386).
- Experimental and off by default: agents can report whether a recall helped
  (#380).

### Upgrading from 0.17.0

- **Breaking: identity no longer reads a text's outside marks, and every store
  needs `lambo provision` (#374).** A text with and without its final full
  stop, comma or semicolon, or inside one pair of quotes, backticks or round
  brackets, is now one concept: `Renew the writer lease.` and
  `Renew the writer lease` were two. Marks inside a text stay. A mark also
  stays when a word would be lost without it (`the flag is on.`), when the key
  would be empty, or when what is left would be a path (`src/foo.rs.`). The
  rule is under `lambo_derive` in `docs/reference/mcp.mdx`.
  - The canonical key and the word order of nearly every stored sentence
    change. Let queued writes finish, stop every process on the store, back
    up, and run `lambo provision` with the new binary. It re-keys concepts,
    durable names and action keys in one transaction; ids, texts, edges,
    synonym rows and receipts do not change, and no concepts are merged. It
    refuses while a session is held, unless it would change nothing.
  - The new version refuses to attach to a store that was not re-keyed, on
    SQLite, PostgreSQL and CockroachDB, and the error names `lambo provision`.
    A store created by this version needs nothing. `lambo canon dry-run`,
    `alias-preview` and `suspected` refuse such a file too, so give them a
    copy of the backup that was provisioned. `lambo session split` copies old
    keys as they are: the output must be provisioned before use, and the
    summary and the report's new `needs_provision` say so.
  - Upgrade every process on a store together, readers included. A binary
    older than this change must not write to the store afterwards: it writes
    keys of its own rule and nothing fences it out. After such a write, stop
    it and run `lambo provision --rekey`, also when every session still loads:
    otherwise this version does not find what was written. A session that does
    not load because of one names that command in the error.
  - Roll back only by restoring the backup. A stopped process can leave the
    `-wal` and `-shm` files of a SQLite store behind. Delete them before you
    copy the backup over the `.db` file: SQLite replays them onto it, which
    brings the upgrade back or corrupts the file.
  - The PostgreSQL and CockroachDB re-key has not been run against a live
    database. Try it on a restored copy of the store first.
  - Two concepts that would become one are both kept: one keeps its old key,
    or is set aside under a placeholder key, and the provision line lists it.
    Leaving both is safe, and only the library's `Memory::retract` removes one.
    A legacy synonym row whose text leads to no entity or resource is listed
    too, with two ways to settle it; `lambo session split` refuses such a row
    and names it.
    A session with a durable name that is now an id (`deadbeef.`), with two
    names that now share a key, or with a name whose key another concept
    holds, is listed as `BLOCKED`: nothing of it is written and it does not
    load until one `concept_names` row is deleted and provision has run again.
    So is one in which a concept holds the placeholder key of another, and the
    line gives the statement that ends it. Provision exits 0 all the same, so a
    script must read its output.
    `docs/reference/migration.mdx`, "Outside marks", has every case.
  - From 0.16.0, the same `lambo provision` run also makes the index change of
    0.17.0. Read "Upgrading from 0.16.0" under that version too, with one
    change of order. A store first written before 0.12.0 may need `lambo names
    migrate`: run it with the previous binary, first as a preview and then with
    `--apply --expect-epoch <source_epoch from the preview>`, both after the
    backup and before `lambo provision`. The re-key does not rewrite synonym
    rows, and one row left with an old key makes this version refuse the whole
    import. If that happened, or the previous binary has no `names` command,
    bind each text that the provision line lists with `lambo names assign`, or
    delete its row with the statement that line prints if the concept is gone,
    and run the import again.
  - Known limits: `x = 1.` and `x = 1` are one concept, and so are `"null"`
    and `null`, and `pytest --rootdir=.` and `pytest --rootdir=`; `TCP/IP.`
    keeps its full stop while `use TCP/IP.` loses it; `./my notes.md.` takes
    the key of the path `./my notes.md`. Quotes and brackets stay around a
    text that starts or ends with a stopword, that is a path, or that starts
    with an anchored path (`"./run.sh starts the tests"`). A mark with a space
    before it and a pair with a space inside it stay (`renew lease ;`,
    `( renew lease )`, `« Renouveler le bail »`), and so do the pairs `„…“`,
    `»…«` and the full-width `（…）`. A `-` or `_` after a mark keeps the mark.
  - A durable name that is an id once its marks are trimmed is refused, and a
    statement that reaches a durable name in another word order is refused
    with or without its full stop.
  - A session's root goal follows the same rule. `Memory::set_root_goal`, drift
    detection and garbage collection compared the goal's text with each
    concept's exact content and stored key, so with `Ship the release` stored
    the goal `Ship the release.` named nothing, and nothing said so: no
    promotion to Venerable, no drift warning, no protection from collection.
    A goal now also names the concept that a content reference with its text
    would reach, through a durable name too, and a statement only in its own
    word order. This only adds matches. Drift and collection apply it to the
    goal a session already has; the promotion happens when a goal is set. All
    three ask one function, the new `Graph::root_goal_concepts`.
  - Formal models: the rule and its re-key were stated before the Rust and
    are now the Statement model's own (`formal/LamboProofs/Statement/Spec.lean`).
    The trim never drops a word and never leaves a text without a key
    (`outer_words`, `outer_key`), once is enough (`outer_idem`), and it leaves
    no path without whitespace (`outer_bare_path`). After the re-key the
    concept rows pass the load check with nothing assumed of the rows that
    keep their key (`rekey_plan_load`, which replaces `rekey_plan_uniq`), the
    names pass it when none is blocked (`rekey_names_load`), and a blocked
    session loads under no keys of its name rows (`blocked_never_loads`).
    The oracle vectors gain `outer` cases (`formal/oracle/Statement.json`).
    Not modelled: the marks of other scripts, the bound of 32 rounds, synonym
    rows, the marker and the attach gate.
- **Two actions that differ only in direction are now two concepts (#385).**
  The `action` text of `lambo_record_action` is matched to a stored concept
  only in that concept's own word order, where it was matched on its canonical
  key alone. A new action is stored under a key that carries its word order.
  What this changes for a store and its clients:
  - Let queued writes finish, stop every writer, back up, and upgrade every
    process on the store together, readers included. There is no schema change
    and no migration step for this change by itself; the re-key for #374,
    above, writes action keys again.
  - Roll back only by restoring the backup. Nothing fences an older build out
    of an upgraded store: it reads an action key as an ordinary key, does not
    find the action, and can write the same action again under the plain key.
    After that the session may not load on this version, and the error names
    both concepts, the cause and `lambo provision --rekey`, which sets one of
    the two aside so that the session loads.
  - An action recorded by 0.17.0 or earlier keeps its key and stays a label.
    The same text in the same word order is still that action, so the upgrade
    duplicates nothing, and its reverse is a new action. A `produces`,
    `modifies` or `depends_on` text or a content reference with its words in
    any order still reaches the old one, so a reference by text to the new
    reverse action matches both and is refused; cite it by id. Actions that an
    earlier version merged stay merged.
  - An action whose text reaches a durable name in another word order than the
    named concept's is now refused, where it was recorded as that concept. One
    queued by 0.17.0 settles `failed`, and the writes behind it apply.
  - The load check also covers action keys: each is on a `resource`, and its
    order half is the word order of its row's content. A row that disagrees
    stops the session from loading, and the error names the concept. No write
    of this version makes one.
  - Under `repo_scope`, an action text that is a path and holds whitespace,
    such as `/etc/app.conf now listens on 0.0.0.0:443`, is now a sentence like
    any other action and is no longer scoped to the repository. It used to take
    its path's scoped key, which drops a trailing `:443`, so it merged with the
    same sentence ending `:80`. One stored that way is still matched by its own
    text, as long as no other concept is that text. An action text that is a path with no whitespace is still the
    repository's path. Without `repo_scope` every action text is a sentence, so
    `migrate/from-store-to-graph` and `migrate/from-graph-to-store` are two
    actions.
  - `names migrate` and `session split` give a legacy synonym row to the
    concept it was written for when an action holds the same words in another
    order. Rows are older than action keys.
  - Not run: the PostgreSQL and CockroachDB changes (the keyword search and
    tie order over action keys, and the name-collision check) against a live
    database. Their SQL for reading a key is run on SQLite, with `instr` and
    `char` for `strpos` and `chr`, against the Rust, and the live conformance
    test that covers actions is ignored without a DSN.
- **Some writes that succeeded are now refused (#403).** A label text that
  matches both a stored label in another word order and a stored statement in
  its own, such as the entity `user schema` when memory holds the entity
  `schema user` and the logic `user schema`, used to be taken as the statement.
  It is now refused, on `lambo_derive` and on `lambo_record_action`, which was
  never refused for a text's word order before. The refusal lists both concepts
  and says what to send instead.
- **A statement written in a durable name's words is now refused (#402).** A
  `logic`, `constraint` or `observation` whose text reaches a durable name is
  the named concept only when it is written in the word order of that
  concept's own text. 0.17.0 also took it in the word order of the name's
  first spelling, and in any order when its text had a legacy synonym row that
  led to the named concept. Those writes are refused now, with the refusal
  0.17.0 already gave other statements that reach a name, reworded. What this
  changes in practice:
  - With `writer-lease` naming a ruling worded otherwise, the logic `writer
    lease` matched that ruling and is now refused. Write the ruling as it is
    written, or word the statement differently and cite the ruling by id or
    name in `depends_on` or `against`. As an
    `entity` or `resource`, as a `produces`, `modifies` or `depends_on` text of
    `lambo_record_action` and as a reference, `writer lease` still reaches the
    ruling. As an action text it is refused too (#385, above).
  - The same holds for the text of a legacy synonym row that leads to a named
    concept, imported by `names migrate` or not, and for the source text of the
    library's `Memory::declare_synonym`, which binds a name: as a statement it
    is refused, as a label it is the named concept. As before, a row's text is
    a reference to that concept only once it is a durable name.
  - No name, row or concept is changed or removed, every reference by name
    resolves as before, and this change by itself does not alter what `names
    migrate` imports. The re-key for #374, above, does.
- **`lambo re-embed` has a new exit status 1 (#396).** A full re-embed whose
  rewrite landed now exits with status 1 when it finds that it lost the
  session's writer lease before it could confirm the canary pin, or that the
  session was erased meanwhile. It exited 0 before, because it did not look.
  A script that treats status 1 as "nothing was written" must read the
  message: the rewrite was durable, and the message names the holder, if there
  is one, and the command to run, if there is anything to repair. See Fixed.
- **Receipts.** A write queued by 0.17.0 that is ambiguous when this build
  applies it, or is a statement that only 0.17.0's name rule took, settles
  `failed` with the refusal. The writes behind it apply.
- **Breaking (library API):** `Graph::match_concept` returns a `ConceptMatch` (`None`, `One`,
  `Ambiguous`) where it returned an `Option<NodeId>`. `ReferenceRefusalKind`
  has two new variants, `AmbiguousText` and `TypedTwice`, and `ReferenceField`
  one, `ConceptText`; both enums are `#[non_exhaustive]`. `TextMatch` is new.
- **Breaking (library API):** `ReferenceRefusalKind::NameOrder` has a new
  field, `own_words`, of the new type `OwnWords` (`No`, `Shown`, `Inspect`): whether
  sending the named concept's own text would be taken as that concept, and
  whether the content the refusal shows is that text. `Graph::name_accepts`
  takes the text's order sequence and the name, and no longer the text.
  A derive of the source text of `Memory::declare_synonym` as a `Logic`,
  `Constraint` or `Observation` returns that refusal where it matched.
- **Breaking (library API):** for #385.
  - `graph::stored_key` is new and is the one reader of a stored
    `canonical_key`: `StoredKey`, `action_key`, `lookup_key`, `tie_form`,
    `keyword_key`, `KeySql`, and `Concept::lookup_key`, `is_action`, `is_label`
    and `text_kind`. `graph::resource::tie_form`, `TIE_FORM_SQL`,
    `keyword_matches_key` and `KEYWORD_KEY_GUARD_SQL` are removed; use
    `stored_key::tie_form`, `KeySql::tie_form`, `stored_key::keyword_key` and
    `KeySql::keyword_key`.
  - `graph::canonical::TextKind` (`Concept(ConceptType)`, `Action`) is new.
    `is_label`, `canonicalize`, `Graph::match_concept`, `Graph::name_accepts`
    and `Graph::name_order_refusal` take `impl Into<TextKind>` where they took
    a `ConceptType`; a `ConceptType` still converts. `same_concept` compares a
    stored concept by its lookup key and treats an action as a sentence.
  - `ReferenceField` has a new variant, `ActionText` (wire name `action`), the
    field of a `NameOrder` refusal of an action text. `TextMatch::is_action`
    is new.
  - `Graph::insert_concept` and `Graph::from_snapshot` refuse a concept whose
    action key disagrees with its content.
  - A custom `GraphStore` must store and return `canonical_key` byte for byte,
    the tab in an action key included, and keep its unique index on the raw
    key of `Entity` and `Resource` rows. Its keyword leg must match a token
    against `stored_key::keyword_key` of the key (the canonical half of an
    action key, nothing of a scoped key) and never against the raw key, or a
    search for `action` or `v1` returns every action; its ties must order by
    `stored_key::tie_form`; and a check that a durable name's key is no other
    concept's key must compare the name with `stored_key::lookup_key`. A key of
    an action is about twice as long as its text's canonical key.
- **Breaking (library API):** `store::rekey`, for #374. A custom `GraphStore`
  that stores keys durably must re-key them itself, with `plan_rekey`: the
  default `rekey_canonical_keys` does nothing, and the default
  `preflight_schema` does not refuse the attach of a store with old keys.
  `NameRow` has a new field, `name`, and `RekeyPlan` has `set_aside`,
  `stale_actions`, `name_changes`, `folded_names`, `unresolved_synonyms` and
  `blocked`. `live_lease_err` no longer takes the number of pending concepts.
- **Breaking (library API):** `graph::canonical::normalize_tokens` is now the
  rule for search terms: it drops the punctuation at the edges of each word
  (#374). It returned the words of the canonical key, and it still compiles
  where that was meant. Use the new `graph::canonical::key_tokens` for anything
  compared with a stored key.
- **Breaking (library API):** `mcp::ServeOptions` gains
  `feedback: Option<PathBuf>` (#380). A struct literal must name it;
  `..ServeOptions::new(..)` keeps compiling.
- **Breaking (library API):** `cli::re_embed::Args` gains
  `config: Option<PathBuf>` (#396), the path given with `--config`. The
  commands that the report of `cli::re_embed::run` names carry it; `run` does
  not read the file. A struct literal must name the field; `None` leaves the
  flag out of the commands.
- **Breaking (library API): `Memory::demote` answers a sentence that a durable
  name holds in a new way (#386).** Four things a caller can see:
  - The refusal is typed. A sentence whose key a durable name holds, and that
    is not written in the word order of the named concept's own text, refuses
    the call with `LamboError::Reference` on the new
    `ReferenceField::DemotedSentence`: `ReferenceRefusalKind::NameOrder`, or
    `Retired` when the name's concept is gone. It was a plain invariant error
    ("concept key is reserved by durable name"). The refusal's `reference` is
    the sentence. The message of a `NameOrder` names the name and its concept,
    and offers the concept's own words where they are the way out: written in
    the sentence's place, on a line of their own, they are that concept
    (`own_words` is then `Shown` or `Inspect`). Otherwise reword the sentence,
    or leave it out and cite the named concept in the write that rests on it.
    The message of a `Retired` says that the name's concept is gone and does
    not say which name it is; reword the sentence or leave it out.
    `ReferenceField` is non-exhaustive, so a `match` on it keeps compiling.
  - A refused call writes nothing. Before, the sentences ahead of the refused
    one and the interaction stayed stored (see Fixed).
  - An id in the result can be old and can repeat. A sentence written in the
    named concept's word order is now that concept, where it was refused: its
    place in the result holds that concept's id, which existed before the
    call, and a chunk that states the ruling twice gets the id twice. A caller
    that took every returned id for a new `Observation` of its own must not
    retract or count such an id as one. The named concept does not join the
    chunk group, so sibling recall does not bring it along with the chunk, and
    the `Derives` edge it gets from the call's interaction counts as evidence
    for its promotion, as the edge of a derive that restates it does.
  - `graph::demote::demote`, the public function on a `Graph`, now opens a
    `Graph::transaction` of its own. Transactions do not nest, so it panics
    when it is called inside one, where it ran before, as
    `graph::derive::derive` does. Call it outside your transaction, or let
    `Memory::demote` do it, which opens the interaction and the transaction
    itself.

  A chunk in which no sentence reaches a durable name is stored as before,
  identical sentences as separate concepts included. `demote` has no CLI or
  MCP surface.
- **No table or index changes.** `lambo provision` is needed for the re-key at
  the top of this section (#374), and no other change here needs a step.

### Changes

- **Experimental: recall feedback, off by default (#380).**
  `lambo serve --feedback <PATH>` turns it on. Without the flag nothing
  changes: schemas, instructions, results, refusals and ledger lines are the
  same, and `intent` and `feedback` are refused as unknown fields.
  - With the flag, every successful `lambo_recall` result carries a
    `recall_id`, in the structured result and as a text block of its own.
    `lambo_recall` accepts an optional `intent`. `lambo_recall`,
    `lambo_derive` and `lambo_record_action` accept an optional `feedback`
    object: the `recall_id`, an `effect` (`changed_plan`, `confirmed_plan`,
    `avoided_error`, `misleading`, `none`, `unsure`) and, for most effects, a
    `pick`: the id of one hit that recall showed. For a warning, that is the
    hit it was printed on or, when that hit was cut, the id that the
    `recall_id` line lists as warned; not an id inside the warning.
  - Feedback never fails, delays or changes the call that carries it. The
    call's result gains `feedback`: `accepted`, `duplicate`, or `refused` with
    a reason. A call that is itself refused still says so, in its error
    result.
  - A feedback is accepted only from the agent id and session of its recall,
    within 24 hours, and once. Handles live in the memory of the serving
    process: a restart forgets them, and one table holds 4,096 for all
    callers. Another caller's handle is answered as one that was never issued.
  - The events go to `PATH` as JSONL: `exposure`, `feedback` and
    `feedback_refused`. Nothing in Lambo reads them: no ranking, score,
    canonization state or access count changes. The file holds ids, positions,
    counts and enumerated words, never the text of a query, a memory, a name
    or a warning, and no score. It still names agents and memory ids, so keep
    it private, like the ledger. The ledger does hold such text, so one file
    for `--ledger` and `--feedback` refuses the start (exit 2), also when it
    does not exist yet, or when one path is relative or goes through a link.
    Two paths that differ only in letter case or Unicode form are refused too
    while neither file exists, since they could be one file. Dropped lines are
    counted in `lambo_stats` as `feedback_dropped_lines`, and with `--ledger` a
    recall's `call` line carries `recall_id`.
  - A serve that proxies to the holder of the session ignores the flag with
    one warning. The rule is under "Recall feedback (experimental)" in
    `docs/reference/mcp.mdx`.
  - Library: `mcp::FeedbackLog`, `mcp::check_log_files`,
    `LamboServer::with_feedback` and `LamboServer::feedback_log` are new.
    Like `lambo::feedback`, they belong to the experiment and may change in
    any release.
  - An example reads the event file:
    `cargo run --example feedback_replay -- <events.jsonl>...`. It is for the
    experiment and not part of the binary, so no ranking can reach it. It
    writes nothing and prints a report: lines read and skipped, recalls and
    how many were answered, refusals by reason, effects by intent and by the
    picked hit, picks per memory id, the ids reported as misleading, and an
    estimate of how often a recall helped, per intent and work context. One
    work tag and intent counts once, `unsure`, refused and missing feedback
    are unknown and never 0, and a prediction for a recall uses only the
    lines before it. Give several files oldest first; lines out of order are
    counted, and the report warns of them. A line read before is not used
    again, so files that overlap are safe. Orphans, lines that do not parse,
    unknown kinds and versions and recall ids in two different exposure lines
    are counted and not used. See "The event file" in
    `docs/reference/mcp.mdx`.

### Fixed

- **`lambo serve`: a late lease release of the serve no longer takes the lease
  of a later attach of the same session (#395).** #313 fixed this for the
  release of an attach that was given up. Four more releases were issued under
  a wait that could end before the store answered, and ending the wait dropped
  the call, which does not recall a statement the store already has. Each could
  land after the same serve had attached the session again. A release is by
  holder, which every attachment of one serve shares, so it released the new
  attachment's lease, and that attachment's next heartbeat fenced a healthy
  session, which lost its unflushed writes with no other writer involved.
  The four: the last step of a session close, which every idle detach and
  eviction runs under an 8 s deadline (the common one, and not in the issue);
  the release after a close that was cut earlier (2 s); the release after a
  failed erase of an attached session (2 s); and the release an attach issues
  itself when its load fails, if the 60 s attach time then cuts it short (the
  release issued for the abandoned attach was waited for, this one was not).
  Each needed a store that stalled past the wait and then applied the release
  after the next attach.
  - Now every release of the serve is issued in one place. It counts as
    pending from before the session can be attached again until the store has
    answered, and its store call is never dropped: a deadline, the attach
    time, a second shutdown signal and a failure of the caller end only the
    wait. Two releases of one session can be pending at once, and both are
    waited for. While one is pending the serve does not ask the store for
    that session's lease. A request for an on-demand session waits for the
    attach, and gets the usual `503` with `Retry-After` after 15 s. A pinned
    session's background retry is put off a second at a time, and a request
    for it gets its `503` at once, as for any pinned session that is not
    attached.
  - What you see: a session whose detach or failed erase left a release
    unanswered now answers `503` until the store answers, where it used to
    attach and could then be fenced. Other sessions do not wait for the
    release, but a call that needs the same store connection does, and a
    SQLite store has only one, so there a stuck release holds up every
    session, as before. An attach that waits takes no attach permit and no
    place, but it counts toward the bound on attaches waiting to start (twice
    `max_attached`). With that many sessions waiting at once, a request that
    would attach another on-demand session gets `503` too. The bound does not
    refuse a request for a session that is attached.
  - A release the store has not answered after 60 s is logged once at ERROR,
    with the session and what to do. There is no timer that gives up: if the
    store's connection is dead the answer never comes, the session stays at
    `503`, and the remedy is to restart the serve; the lease lapses 45 s after
    its last renewal. An answer that comes after its caller stopped waiting is
    logged, with whether the session can be attached again or still waits for
    another release.
  - The warnings at these sites no longer say that the lease "will lapse at
    TTL" when the release is still on its way: they say that it is in flight
    and that a later attach waits for it.
  - A close whose deadline, or a second shutdown signal, cuts it in its last
    step, the lease release, no longer says that the tail is LOST. The flush
    is over by then. The close now reports its own result: `Ok` when its
    writes are in the store, and its own error when they may not be (a flush
    task that panicked can have lost some). One WARN says that the store had
    not answered the release. **So the exit status changes**: a serve whose
    shutdown is cut there with every close `Ok`, also a serve of one session,
    exits 0 where it exited 1. A close cut before that step, or one that ended
    with an error, reports the loss and exits 1 as before.
  - The shutdown's bounds are unchanged, but more of it is used. The close
    stage waits up to its 10 s budget for every release the store has not
    answered: one a detach left behind minutes earlier, and one the shutdown's
    own close issued and stopped waiting for at 8 s. Before, only an abandoned
    attach's was waited for so. **A second signal (Ctrl-C again) still ends
    the wait**, 2 s later at most, the time a close cut by that signal gives
    its release. It ends the wait for a detach or an erase still in flight
    too, which it did not before. A release still pending when the serve exits
    is dropped with the process, and the lease lapses at its TTL unless the
    store still applies it.
  - What is left: on PostgreSQL and CockroachDB a release whose connection
    fails is answered with an error while the server may still be running the
    statement, for up to its 20 s `statement_timeout`. The serve takes the
    error as the answer, so an attach granted in that time can still lose its
    lease to it. SQLite is not affected.
  - Not changed: a serve of one session with no on-demand sessions releases
    at its shutdown as before, and so do the CLI and the library, since they
    never attach a session a second time after a release. Such a serve's
    release after a failed erase is counted like any other. `lambo re-embed`'s
    release is the entry on #396 below.
  - A failed erase sends its release only when the store answered the erase
    with an error. When the store answered that another writer holds the
    session, nothing is sent, as before.
- **`lambo re-embed` writes the canary pin before it gives up the session's
  writer lease (#396).** A full re-embed closed its writer, which released the
  lease, and only then embedded the canary phrases and replaced the pin. For
  that time, up to about a minute, a writer of another build of the model
  could attach to the session just rewritten, pass the canary against the old
  pin, and stay attached after the pin was replaced, writing its vectors among
  the new ones with nothing flagged. It needed two builds under one contract
  name and an attach in that window; a serve that retries a pinned session
  every 5 s could hit it. Found while modelling #304, not seen in use.
  - The order is now: embed the concepts, embed the canary phrases, append the
    rewrite, flush it, renew the lease, replace the pin, ask the store once
    more whose the lease is, release. A writer attach reads the pin only once
    it holds the lease, and the lease's token rises whenever another writer is
    granted it. So when that last answer carries the token the command
    attached with, no other writer held the session in between, and every
    later writer of the session reads the pin after the swap.
  - The lease can run out while the command closes, because the heartbeat
    stops before the last flush. The command then reports what it found, after
    the lines about the rewrite and the pin. Another writer holds the lease:
    exit status 1 and the holder named. The lease is the command's own again
    under a later token, because a writer came and went or it was released by
    hand: exit status 1 and no holder to name. The session was erased: exit
    status 1 and nothing left to repair in it. The store did not answer: a
    warning, and the exit status is otherwise unchanged. Unless the session
    was erased, the message says when there is nothing to do, and otherwise
    which writer to stop and to run `lambo re-embed --rewrite-same-contract`
    again. The pin is written in all four when it can be, also when the lease
    was already lost before the pin write, because the rewrite is durable and
    the old pin is wrong whoever holds the lease. When it was not written, the
    line about the pin names the one repair that covers both. A loss that only
    the look before the pin write saw, because the store did not answer the
    one after it, is exit status 1 too; the message then says that it is not
    known who holds the lease now.
  - Every command that these messages name carries the `--config` path of the
    run, quoted for a shell, and one line asks for the same directory and
    environment. A command without it could reach a session of the same name
    in another store.
  - A close that fails is still exit status 1, and now says more than the
    store's error: that it is not known whether the rewrite reached the store,
    that the pin was not written, and which command to run. The advice is
    right in both cases: the same command again, and for a migration that is
    then refused because the rewrite did land, the in-place one. When the
    session was erased meanwhile, it says so instead.
  - Not changed: `--missing-only` and `[embedder] canary = "off"` pin nothing.
    A pin that cannot be written keeps its outcome: canary phrases that could
    not be embedded, a store that fails the write, and a pin row that kept
    changing are a warning with exit status 0 while the lease was not lost,
    and a pin that another build wrote during the rewrite is left in place
    with exit status 1. Once the store has confirmed the rewrite the lease is
    released, whatever became of the pin. After a last flush that failed (also
    when it landed and only the answer was lost), a release that the store did
    not take, a crash or a panic, it runs out 45 seconds after its last
    renewal, as before.
  - What is left. In those cases, when the close fails although the store
    made the rewrite durable, and when the process stops between the flush
    and the pin, the lease is released or runs out with the old pin over the
    new vectors, and a writer of the old build passes the canary. Under
    `canary = "warn"` a writer of another build attaches whatever the pin
    says: with a warning, or with none if a check against that pin passed less
    than 10 minutes ago. A writer of another session under the contract holds
    another lease and can read the old pin at any time. The pin step has no
    time limit of its own: a store that never answers one of its calls leaves
    the command waiting. That does not keep the lease, which runs out 45
    seconds after its last renewal, and another writer can then take it.
  - The command's summary and `lambo re-embed --help` said that the rewrite
    flushes "as ONE transaction with this writer's lease release". It never
    did: the flush is one transaction that the lease token fences, and the
    release is a separate store call after it. Both texts now say so.
  - Library: `embed::canary::repin` is unchanged. `lambo re-embed` no longer
    calls it. `cli::re_embed::Args` has a new field; see
    Upgrading from 0.17.0.
- **`Memory::demote` stores a whole chunk or nothing (#386).** It inserted one
  `Observation` per sentence with no transaction and no look at the durable
  names. A sentence with the key of a durable name was refused by the insert,
  and by then the sentences before it and the call's interaction were in the
  graph and in the write-behind log, so they became durable, while the caller
  got an error and no ids and the search index did not hold them until a
  restart. Since #374 a sentence that ends in a full stop reaches a name, so
  this was no longer limited to headings and unfinished last lines. Now every
  sentence is checked before the first write, and one write lock and one
  transaction cover the interaction and all the sentences: after a refusal or
  any other error the graph, the log, the epoch, the temporal chain and the
  index are as they were, and no interaction is left, also for an empty chunk
  group id. Another writer can no longer declare a name between the call's
  interaction and its sentences. A sentence in the named concept's own word
  order is that concept and is no longer refused; what the caller sees of that
  is under "Upgrading from 0.17.0".
- **A query word now finds a stored word that ends a sentence or sits beside
  punctuation (#374).** Recall's keyword leg kept the punctuation at the edges
  of a word, so `Recall must never block on the embedder.` was indexed under
  `embedder.`, unstemmed, and the query `embedder` gave it no keyword credit;
  `leases` did not find `renew the writer lease.` either. The keyword index
  and the query now drop the punctuation at the edges of each word (a final
  `.` `,` `;` `:` `!` `?` or `。` `，` `、` `；` `：` `！` `？`, a leading `,` `;`
  `¿` or `¡`, and quotes, backticks, dashes, `…` and round, square or curly
  brackets on either side) before the word is tested as a stopword and stemmed.
  - What a name carries stays: `C#`, `#198`, `<5`, `50%`, `.env`, `./x`,
    `::1`, `v0.5.0`, `src/main.rs` and `2001:db8::/32` are still one term each
    and match only themselves. So do other marks: `**lease**`, `（lease）`,
    `「lease」` and `lease．` are still not found by the word `lease`.
  - This part changes nothing stored: the index is built in memory from the
    stored text when a session loads. It is a rule for search terms only
    (`graph::canonical::normalize_tokens`); stored keys come from
    `graph::canonical::key_tokens`. Which texts are one concept, with or without
    a final full stop, is the first entry under "Upgrading from 0.17.0".
  - Keyword scores move. More stored words match, so BM25 values, `top_legs`
    and the provisional `confidence` of a recall differ from 0.17.0 for the
    same store and query, and under the default `max` fusion more hits are
    ranked by their keyword score. The measurements are in
    `evidence/issue-374-tokens/`.

- **`limit <5` and `limit >5` no longer merge by vector (#374).** The
  identifier guard, which refuses a merge of two texts that name different
  identifiers however close their vectors, dropped a `<` or `>` written
  before a number, so two facts that differ only in the comparison could be
  merged into one. A comparison before a number (`<`, `>`, `<=`, `>=`, `≤`,
  `≥`, with or without a space) is now part of what the guard compares.
  `<=` and `≤` are one comparison, and so are `>=` and `≥`.
  - The guard only refuses more: no pair it refused can merge now. A text
    that writes a comparison no longer merges into one that writes the
    number without it or says it in words (`a >512-token input` against `an
    input longer than 512 tokens`); the second is stored as its own concept.
  - Two such texts can say the same and still be shown as a suspected
    replacement (#198): with `the retry limit is <= 5` stored, deriving `the
    retry limit is at most 5` makes a second concept, and recall can print
    `⚠ Possibly superseded by "the retry limit is at most 5"` on the first.
    The line is a hint, as before. Citing one from the other in `depends_on`
    removes it.
  - Only those six are compared. An arrow, a shift or an equals sign before a
    number (`->`, `<-`, `=>`, `<<`, `=`) is not, so `raised from 512 -> 1024`
    and `raised from 512 to 1024` may merge as before.
  - Not covered, and as before: a comparison with something else between it and
    the number (`<$5`, `<~5`, `>=v18` against `<v18`), and one in words (`at
    most 5` against `at least 5`).
  - `lambo canon alias-preview --similar` applies the same rule to its
    suggestions, and so does recall's check for repeats, which includes the
    guard.
  - On the 547 labelled pairs of the evaluation set the guard passed 70 and
    now passes 69; the one it newly refuses is a rewording
    (`evidence/issue-374-tokens/`).

- **Two actions that differ only in direction are no longer one concept
  (#385).** `lambo record-action --action "moved lease from store to graph"`
  and then `--action "moved lease from graph to store"` reported success twice
  and stored one `resource`: the second call's `produces`, `modifies` and
  `depends_on` edges were recorded on the first action, and the second action
  was lost without an error. The `action` text is now a sentence. It is a
  stored concept only in that concept's own word order, through a durable name
  too, and two actions that differ only in direction are two `resource`
  concepts, each with its own edges and each found by a recall of its text.
  - The same action again, in other case or with other stopwords or word
    endings, is still the stored action and creates nothing.
  - `produces`, `modifies` and `depends_on` texts, and a `parent_of` end the
    call does not declare, are still labels and match in any word order, so
    two such texts that differ only in direction are still one concept. Word
    them differently.
  - An action is reached by a later text only in its own word order, whatever
    type the text declares, and by a retract or a reference by text the same
    way. A text near it in another word order never merges into it by
    similarity, is not suggested as its duplicate, and is not folded into it
    across layers.
  - An action whose text reaches a durable name and is not written in the
    named concept's word order is refused, at the ack and when applied:
    `reference refused: action text ... reaches the durable name ..., which
    belongs to concept ..., and is not written in that concept's word order, so
    it is not taken as the same statement`. It says to write the action as the
    named concept is written, when that text would be taken, or to reword it
    and cite the named concept in the reworded action's `depends_on` or
    `against`.
  - A `produces`, `modifies` or `depends_on` text can match a label in another
    word order and an action in its own, stored or the one the call creates.
    It is refused as matching both (#403), and the message names the action
    and says how to mean it: by its full node id in `depends_on`, by its
    durable name, as `logic` in a derive, or, for the call's own action, by
    leaving the entry out.
  - A search for `action` or `v1` does not match every action: the keyword leg
    reads an action by its content and the canonical half of its key, in the
    memory store and in SQL, and ties order by that half.
  - No message, `inspect`, `saints` or web view shows the stored key with its
    tab and order half; each shows the canonical key of the action's text.

- **A durable name no longer folds a reversed statement into its own (#402).**
  With the logic `the store depends on the embedder` named
  `embedder-depends-store`, deriving the logic `the embedder depends on the
  store` reported a match and stored nothing, so the opposite claim was lost
  without an error: the text was in the name's word order, and 0.17.0 accepted
  that. A legacy synonym row that led to the named concept had the same
  effect, whatever the row spelled. Now a statement that reaches a name is
  the named concept only in the word order of that concept's own text. Any
  other is refused with nothing written: `reference refused: concept text ...
  reaches the durable name ..., which belongs to concept ..., and is not
  written in that concept's word order, so it is not taken as the same
  statement`.
  - The refusal gives the ways out, and each one works in the field it names.
    To restate the named concept, it quotes that concept's text when sending
    it would be taken as the concept; it does not for a text declared
    `observation`, for a text that MCP and the CLI refuse, such as an image
    concept's, or when the text shown was shortened.
    Otherwise it says to reword, and gives the id for the reworded concept's
    `depends_on` or `against`. The text still cannot be stored as a concept of its own while the
    name holds its key.
  - The rule reads order, not meaning. It also refuses a name's own words
    typed as a statement when the named concept is worded otherwise, a
    harmless reordering of them, and a restatement that differs in an article
    written `A` after the first word, which 0.17.0 took when the name was the
    statement's words in order.
  - Unchanged: an `entity` or `resource` text, an undeclared `parent_of` end,
    the `produces`, `modifies` and `depends_on` texts of
    `lambo_record_action`, and every reference (`depends_on`, `against`,
    `retract`, `inspect`) reach a name in any word order. The `action` text
    does not (#385, above). A name
    whose target is gone still refuses as retired, and a name still holds its
    key alone.
  - The check runs when the call is accepted and again when it is applied, in
    both match strategies, and reads only the named concept, so the two agree.
    A write queued under 0.17.0's rule settles `failed` and does not hold up
    the queue.
- **A label write no longer changes its target when a second match appears
  (#403).** A label text (`entity`, `resource`, or text whose type is inferred:
  an undeclared `parent_of` end, and the `produces`, `modifies` and
  `depends_on` text of `lambo_record_action`) can match two concepts, a label
  with its words in another order and a statement in its own word order. The
  statement used to win, so a text that had been the stored label became the
  statement as soon as one was stored, and the write's edges were recorded on
  the statement with no error. Now neither is chosen: the whole call is
  refused, both concepts are listed, and nothing is written. To mean the
  label, use its own spelling; to mean the statement, use its durable name or,
  in a derive, declare the text as `logic`; or reword it. An action's
  `depends_on` takes a full node id instead, and its refusal says so.
  - The check runs when the call is accepted and again when it is applied, in
    both match strategies. A queued write that became ambiguous in between
    settles `failed` and does not hold up the queue.
  - The concepts a call creates count, whatever the order of its entries: with
    the entity `schema user` stored, a call that declares `User schema` as an
    entity and `user schema` as a logic is refused. One spelling listed under
    two types is one concept or the call is refused; before, the second entry
    was dropped without a word.
  - A match can still move in six cases, none of them refused, listed under
    *Where a match can still move* in the MCP reference: an observation of the
    text's own call, a legacy synonym row beside a later name, inferred text
    that is an unscoped `resource` under `repo_scope` once a scoped path exists,
    a path-like action text stored under a scoped key once the same text is
    stored outside that scope (#385), an 8-hex `depends_on` entry of an action once a concept has that text, and
    the removal of a concept.
- **A refused action no longer shows an id for a path it would have created.**
  Under `repo_scope`, an action that creates a path and lists the same text in
  `depends_on`, beside a stored concept with that text that is not a
  `resource`, was refused with the ids of both. The path's id named nothing,
  because the refused call writes nothing, and sent back it was stored as a new
  concept. The refusal now says that the call creates one of the two, and to
  cite the stored one by its id.
- **A torn line in the call ledger no longer costs the line after it (#380).**
  A serve that dies in the middle of a write, or an append that fails half way,
  leaves a file that ends inside a line. The next line was joined to it, so no
  reader could use either, and `lambo_stats` counted it as written. `lambo serve
  --ledger` now starts a new line first when the last byte of the file is not a
  line feed. The torn line stays, alone on its line. A file that was never torn
  gets the same bytes as before, and so does one the serve may not read, a FIFO
  and a device. The file of `--feedback` has the same writer.

### Development

- Pull requests and pushes to `main` run only formatting and clippy for Rust,
  beside the docs and Lean checks. The test suites and the other feature builds
  run in CI for a release only, started by hand on `main`.
  `scripts/pre-push.sh` runs them locally, and `AGENTS.md` requires it before
  every push.
- Formal models: the statement identity model follows the Rust for #403. `lookup`
  answers `ambiguous` for a text that is the same concept as two (`matchText`,
  over both legs of `Graph::match_concept`), and match-or-create writes nothing
  for it. No oracle vector moved.
  - Only a label is ever ambiguous, between a label in another word order and a
    statement in its own, and the refusal lists those two
    (`label_ambiguous_iff`). Storing concepts or declaring names does not move a
    text from one concept to another while the text's key stays the same
    (`match_stays`), with two exceptions: a text that is an Observation of its
    own call is a new concept, or another stored one, in a later call
    (`call_observation_moves`), and a name declared on the words of a text that
    has a legacy synonym row takes the text over
    (`name_beside_row_moves_label`). Not covered: removing a concept, and a text
    whose key changes, such as `docs/reference` in `depends_on` under a
    repository scope, which moves from an unscoped Resource to the scoped one
    once that is stored.
  - Applied text by text, the rule does not settle one text declared under two
    types in a call (`text_twice_in_call`); the Rust checks that over the whole
    call.
  - Three results are gone with `find`, the old rule that took the statement
    first: `find_same`, `find_iff` and `label_find_by_key`. `matched_iff` and
    `label_match_by_key` say what they said about the rule as it is now, for a
    text that reaches no durable name.
  - Two results changed. `restatement_matches` no longer holds for a label
    text when a label holds its key in another order: that text is refused
    now, so the result has that as a hypothesis. `created_match_iff` says a
    later text of a call is the concept the call created exactly when it is the
    same concept as that one and as no other. These two, `matched_iff`,
    `label_match_by_key` and `label_ambiguous_iff` ask for distinct concept ids.
    `refused_writes_nothing` covers both refusals.
- Formal models: the statement identity model follows the Rust for #402. The
  rule was first stated beside the model, in
  `formal/LamboProofs/Statement/Planned.lean`, and is now the model's own:
  `accepts` reads the order sequence of the name's target and nothing else, a
  name has no spelling in the model, and `rowLeads` and `rowCands` are gone.
  - A sentence is matched to a stored concept only when that concept has its
    word order, through a name or not (`sentence_match_order`, which replaces
    `sentence_fold`). `named_match`, `refused_iff`, `refused_writes_nothing`,
    `named_answer_stable` and `match_stays` are restated for the rule.
  - Gone with the earlier rule: `rowLeads_mono`, and from the examples
    `name_in_reverse_order_folds`, `second_row_spelling` and
    `second_spelling_without_row`, whose cases are now refusals in `issue402`
    (was `issue402_planned`) and `strict_name_costs`, which takes in
    `named_refusal_costs`. Gone from `Planned.lean`, as the same results now
    stand in the model, about its own lookup: `sentence_own_order`,
    `ownOrder_iff`, `judge_noName`, `judge_match_stays`, `nameOrder_iff` and
    `refusal_writes_nothing`; and `planned_only_refuses`, which compared the
    planned rule with the one it has replaced.
  - The `accepts` oracle vectors are regenerated
    (`formal/oracle/Statement.json`): the Rust replay binds the text itself as
    the name and, in half the cases, adds a synonym row from the text to the
    target, and neither may change the answer.
- Formal models: the stored key of an action (#385) was stated before the
  Rust, in `formal/LamboProofs/Statement/Planned.lean`, and is now part of the
  model the Rust follows. Its definitions are in `Statement/Spec.lean` and its
  results are `Spec` propositions with the statements they had, proved in
  `Statement/Proofs.lean`, so docs anchors can cite them; `Planned.lean` is
  gone. Two examples are renamed with their statements unchanged, so the old
  names are gone: `issue385_planned` is `issue385`, and
  `load_check_misses_index` is `uniq_alone_misses_index`, since the Rust's load
  check now refuses those rows. New oracle vectors replay `actionKey`,
  `readKey`, and `same` and `accepts` for an action
  (`formal/oracle/Statement.json`).
  - An action's text is a sentence, and its stored key carries its word
    order. Two action keys are equal exactly when the canonical keys and the
    word orders are (`actionKey_iff`), and none is another concept's key
    (`actionKey_apart`). Actions stored before the change keep their key and are
    still matched in their own order (`old_action_rows`).
  - Found: one concept per key and word order (`Uniq`) alone does not imply
    the stores' unique index once keys carry the word order
    (`uniq_alone_misses_index`). It does when each
    action key carries the order of its own content, which every key a write
    makes does (`index_of_load`, `toRow_actionRowsOk`), and the Rust's load
    check and insert gate now require it.
  - Found: the order rule still merges statements that differ only in
    stopwords and word endings, such as `402 blocks 385` and `402 is blocked on
    385`, and a number and its negative (`order_rule_merges`).

  The models had 2,483 theorems in 62 files after this change.

- Formal models: the rules for eight issues were stated as planned layers before
  the Rust. The Rust follows five of them now (#374, #380, #386, #395, #396),
  and their layers are models of the code; the one for #374 is described with
  its entry above. Three are still planned: #305, #280 and #307. The Rust does
  not follow those yet, and no docs anchor may cite them.
  - `formal/LamboProofs/Conflict/Planned.lean` (#305): a write stamped ahead of
    the clock. In the conflict window the write that counts is the larger of
    the edge's two stamps that are not after `now`, so a stamp from a fast
    clock, on the first write or on a re-send, no longer hides the other write
    (`qualifiesBy_iff`). The writers at both stamps are agents, the named
    writer among them (`conflictAtBy_writer`), and no conflict that fires today
    is lost (`conflictAtBy_of_fixed`). A concept whose origin
    is stamped after a contradiction's own write can be contradicted, unless
    the contradiction is backdated (`admissibleB_iff`, `fires_of_old`,
    `new_only_if_ahead`).
  - `formal/LamboProofs/TopK/Planned.lean` (#280): the hits recall chooses stay
    as they are; a load-bearing hit that no query leg found is shown after the
    hits a leg did find. The step is a permutation (`presentOrder_perm`), each
    kind of hit keeps its order (`presentOrder_kept_order`), no hit it may move
    is shown ahead of a found one (`shownOrder_found_first`), and a pillar that
    something the query found directly depends on never moves down
    (`depended_pillar_never_down`). "Depends on" is `Edge::dependence`. A
    found copy that was skipped for a shown hit counts: that hit counts as
    found, and a pillar the copy depends on stays.
  - `formal/LamboProofs/Contract/Planned.lean` (#307): before
    `--allow-embedding-mismatch` relabels stored vectors, the live embedder
    must reproduce the canary pin of the stored contract, and that of the live
    contract if there is one (`attachGuarded_ok_iff`). The guard only refuses
    (`attachGuarded_only_refuses`), a session without vectors needs no pin
    (`attachGuarded_no_vectors`), and after a guarded relabel the live embedder
    reproduces the space of every stored vector when those vectors are in the
    space the old pin was taken from (`guarded_relabel_reproduces`). The
    relabel carries the old pin to the new contract, so a chain of renames is
    judged against the first pin as long as no name on the way holds another
    pin (`renames_judged_by_first_pin`). A name that does keeps it, because a
    pin belongs to the name for the whole store: an accepted limit, since such
    a rename must reproduce both pins. Vectors written after an admitted rename
    are near the pin, not in its space, so a second rename need not reproduce
    them.
  - `formal/LamboProofs/Contract/PinLease.lean` (#396): the pin is swapped
    after the flush and before the release, and a refresh that answers the
    re-embed's own token shows that no other writer held the lease in between,
    so each writer admitted since read the pin after the swap
    (`pinned_before_admitted`, on the new `Lease.refresh_same_token_unbroken`;
    `stale_flush_no_pin`). It was a planned rule
    (`Contract/Repin/Planned.lean`) and is now the model of the pin step of
    `lambo re-embed` (`src/cli/re_embed.rs`, `Memory::close_with`). Otherwise
    the command says so: another writer holds the lease, or one came and went
    (exit 1 for both), or the store does not answer (a warning, exit 0).
    Whatever keeps the swap from landing after the flush (a crash, a swap
    refused or failed, canaries that cannot be embedded) still leaves the old
    pin over the new vectors.
  - `formal/LamboProofs/Registry/Late.lean` (#395): the releases of a
    detach, a failed erase and a failed load can land after their caller has
    gone on. It was a planned rule (`Registry/Planned.lean`) and is now the
    model of `LeaseReleases::issue_release` in
    `src/mcp/serve/registry/on_demand.rs`. Before the fix each took the next
    attach's lease, also when the lease had been lost before the release was
    sent (five runs). With every release counted as pending until the store
    has answered, none does (`counted_release_no_handle`,
    `counted_release_spares_handles`), for a store whose answer is final: the
    PostgreSQL and CockroachDB case under Fixed is outside the model. A detach
    cut in its release leaves exactly one release pending
    (`late_detach_release`). A session whose release is never answered is then
    never attached (`unanswered_stays_unattachable`). The rule refuses no other session's
    lease (`gate_refuses_iff`), but an attach that waits counts toward the cap
    on unplaced attaches, so many such sessions can use the cap up.
  - `formal/LamboProofs/Statement/Spec.lean` (#386): `demote` as one plan and
    one transaction. It was a planned rule (`Statement/Demote/Planned.lean`)
    and is now the model of `src/graph/demote.rs` and `Memory::demote`. A
    refused call writes nothing (`demote_refused_unchanged`), and a call is
    refused exactly for a sentence whose key a durable name holds while the
    name's target does not have the sentence's word order: another order, a
    target worded differently, or a target that is gone
    (`demote_refused_iff`). A call that succeeds returns one id per sentence,
    each a new Observation or the name's target (`demote_ids`), and a chunk no
    name touches stores one Observation per sentence, in order
    (`demote_unnamed_stored`), which is what the loop before the fix did
    (`demote_unnamed` in `Statement/Examples.lean`, beside that loop).
  - `formal/LamboProofs/Feedback/Spec.lean`, proved in `Feedback/Proofs.lean`
    with concrete cases in `Feedback/Examples.lean` (#380): the handle table of
    recall feedback. It was a planned rule and is now the model of
    `src/feedback.rs`, the table that `lambo serve --feedback` judges against.
    Feedback is accepted only for a live handle issued to the same
    agent id and session and inside its lifetime, and it records the only shown
    id that its pick names, or none when it has no pick
    (`accepted_names_one_shown`); the answer is `accepted` exactly when the
    feedback is recorded (`accepted_iff_recorded`); when no handle is drawn
    again once it has left the table there is at most one accepted feedback per
    handle (`one_accepted_per_handle`); and a refusal leaves the table as it
    was (`refusal_keeps_state`).

  With them the models have 2,608 theorems in 70 files.

## 0.17.0 (2026-12-23)

### Highlights

- Two statements with the same words in another order are two concepts. The
  second used to be taken for the first and lost (#375).
- The lease release that `lambo serve` issues for an attach that timed out or
  died can no longer take the lease of a later attach of that session (#313).
- `lambo re-embed` and writer attaches no longer replace an embedder canary
  pin they did not judge (#304).
- Recall with `skip_redundant` on never skips a Canonical hit as a duplicate,
  so its load-bearing line is not lost with it (#308).
- Dependencies are updated, with the serde_json fix for RUSTSEC-2026-0650, and
  chrono is gone in favour of jiff (#362).

### Upgrading from 0.16.0

- **Provision the store (#375). Back up first.** Let accepted writes finish,
  stop every writer, and take a consistent backup; keep the 0.16.0 binary and
  its configuration. Then run `lambo --config lambo.toml provision` with the
  new binary. It replaces the unique index on canonical keys with one over
  Entity and Resource concepts only. On SQLite and PostgreSQL the new binary
  refuses to attach until that has run. The PostgreSQL and CockroachDB
  migrations have not been run against a live database, so try them on a
  restored copy of the store first.
- **CockroachDB: provision from a v0.17.0 checkout.** There `lambo provision`
  runs the `scripts/provision.sh` and the migration of the Lambo checkout the
  current directory is in, not DDL from the binary, and checks no version. From
  an older checkout it reports success and leaves the old index in place.
  Nothing refuses the attach afterwards. While the old index is there, the
  second statement stored under one key makes the store reject a whole batch of
  writes that were already acknowledged, unrelated ones included, and the batch
  is dropped. After provisioning, check that `concepts` has
  `concepts_key_label_idx` and no longer has `concepts_key_non_obs_idx`.
- **Import legacy synonyms before the new binary takes writes**, in every
  session whose legacy synonym rows were never imported as durable names (a
  store first written before 0.12.0). For each session, preview with
  `lambo --config lambo.toml names migrate --session <id>`, then run it again
  with `--apply --expect-epoch <source_epoch from the preview>`. Without
  `--apply` nothing is written. A synonym row no longer makes a statement the
  row's target. A Logic, an action text or a `depends_on` text that is a
  synonym of a stored Logic becomes a new concept under the same key, unless
  the row's text is a durable name of that Logic, which is what the import
  makes it.

  If that was missed and such a text was written, the import refuses as
  ambiguous for every remaining row onto that key and imports nothing. Run
  `lambo names assign --session <id> --name <the row's text> --target <the
  intended concept's full id>` for each remaining row onto the key (the refusal
  names one row at a time), previewing and applying it the same way, then run
  the import again. The extra concepts already written stay. If an assignment
  is refused because another concept holds the name, follow "If the import was
  missed" in the migration guide.
- **Upgrade every process on the store together**, readers such as
  `lambo serve-web` included. On PostgreSQL a 0.16.0 binary refuses the store
  as soon as it has been provisioned. On every store, once two concepts other
  than Observations share a canonical key (two reversed statements, or a
  statement and an Entity written with its words in another order), a build
  before this change refuses to load the session and may fail to provision the
  store. There is no downgrade step: rolling back is restoring the backup, and
  writes made since it are lost.
- **No concept's text is rewritten.** Every existing store loads as it is once
  provisioned. Statements that an earlier version merged are not separated: the
  second text was never stored as a concept (it is kept only as the text of
  its call, in `interactions`). Derive it again if you need it. The steps are
  in the migration guide, under "Statements and word order".
- **Agents that cite by text.** Cite a stored statement by its id or durable
  name. A `depends_on` or `against` text with a stored Logic's or Constraint's
  words in another order used to reach it. `lambo_derive` and
  `lambo_record_action` now refuse the call, except that `lambo_record_action`
  creates a new Entity for such a `depends_on` text.
  A statement that reaches a durable name in a word order that is neither the
  name's nor the named concept's is refused too.
- **MCP clients.** A `tools/call` whose `arguments` is `null` is now refused; a
  `null` used to count as omitted. Omit it or send an object. Several error
  codes and HTTP answers changed too; the rmcp entry under Changes lists them.
- **HTTP servers.** An idle MCP session keeps its place under `--max-sessions`
  (default 32, shared among the credentials) while its client is connected; it
  used to close after five idle minutes. Raise the limit if you serve more
  long-lived clients than that.
- **Timestamps.** An `event_time` or `--at` outside
  `-009999-01-02T01:59:59Z` to `9999-12-30T22:00:00.999999999Z` is refused,
  and a second written `:60` is read as `:59` (#362).
- **Rust library.** Public timestamps are `lambo::time::Timestamp`, stored
  event times `EventTime` and lease expiries `LeaseExpiry`; chrono durations
  are jiff's `SignedDuration` (#362). `canonicalize` takes the concept type,
  `Graph::concept_by_key` is no longer public, `MergeGuarded` and
  `SimilarGuarded` have a new `word_order` field, and `store::rekey::KeyRow`
  has `concept_type` in place of `observation` (#375). `embed::canary::repin`
  replaces `embed::canary::pin` (#304). In a `GraphStore` of your own, limit
  any unique constraint on `(session_id, canonical_key)` to Entity and Resource
  concepts, and implement `write_store_meta_if_unchanged` if `read_store_meta`
  returns rows.

### Changes

- Under `[selection] skip_redundant`, a Canonical hit is no longer skipped as
  a copy of a hit ranked above it (#308). A Canonical hit carries a ⚑
  load-bearing line that states its own blast radius, and the copy kept does
  not state it: a skipped pillar with 10 dependents was reported through a
  kept one's "3 nodes depend on this" and an `also <id>` label. The rule is
  now that a hit that would carry a ⚑ line is never skipped as redundant,
  and the skip's exemption and the renderers read that from one predicate
  (`format::load_bearing`, every Canonical hit). So within one session's
  recall, the Canonical hits that fit in `top_k` are all returned, each with
  its own line. A plain copy of a Canonical hit is still skipped for it.
  Nothing changes with the default (`skip_redundant = false`). The cost:
  copies among Canonical hits each take a slot, so each one kept displaces
  the lowest-ranked hit the recall would otherwise have shown and its block
  counts against `max_tokens`, and when Canonical hits fill `top_k` by
  themselves the setting changes nothing. With the default signal that takes
  two Canonical concepts with one text under two concept types; with
  `similar_signals = true` it is any Canonical pair joined by a `Semantic`
  edge or at or above the merge threshold.
- Formal models: the top-K emission model states the rule for #308, written
  before the Rust that now follows it (`formal/LamboProofs/TopK.lean`, its
  last section; the fix is the entry above). The check for a warning line of a
  hit's own also counts the ⚑ line, read from the one predicate that renders
  it. Under the rule a hit that would carry a ⚑ line is never skipped and no
  other exemption is lost (`skipsLB_spec`), over one ranked list the skip
  never removes a ⚑ line that the walk without it shows
  (`load_bearing_mem_emitLB`), and Canonical hits that fit in `top_k` are all
  emitted, whichever order the recall ranks in
  (`load_bearing_fit_mem_emitLB`); all three hold from any state of the walk,
  so in each of assembly's passes. The cost is stated too: when Canonical hits
  fill `top_k` by themselves the rule skips nothing and the result is the one
  without the setting, so the distinct lower-ranked hit that the skip let in
  before the fix is not shown (`emitLB_eq_emit_of_load_bearing_fill`).
  `skipped_canonical_kept_canonical`, which described the behaviour before the
  fix, is deleted. The models now have 2,451 theorems in 62 files.
- Formal models: the embedding contract model states the rule for #304,
  written before the Rust that now follows it
  (`formal/LamboProofs/Contract/Reembed.lean`, its last section; the fix is
  the #304 entry under Fixed, below). The model now has the store's canary
  pin row with any number of writers. Before the fix a write of that row
  landed whatever the row held (`blind_put_lands`): a full `lambo re-embed`
  replaced a pin that another build's writer attach wrote during its rewrite
  (`example_repin_replaces_unread`). Modelling it found the same hole the
  other way round, which the issue's proposal (a compare-and-swap in the
  re-embed) leaves open: a writer attach's bookkeeping write, built from the
  row it read, put back a pin that a re-embed given `--repin-canary` replaced
  in between (`example_stamp_undoes_repin`). It also showed that a swap
  against the row read before the rewrite would be refused by that
  bookkeeping alone (`example_stamp_refuses_old_read`). The rule the model
  proves sufficient is that every write of the pin row is a swap of the row
  its writer read, with the re-embed reading again after its rewrite. Under
  it, over every interleaving of re-embeds and attaches, a re-embed replaces a
  pin the live embedder does not reproduce only with `--repin-canary` and its
  warning, and a writer attach never replaces a usable pin's vectors
  (`pinRun_judged`, `swap_repin_no_silent_replace`, `swap_attach_keeps_pin`).
  A writer attach whose swap is refused judges the row now there before it is
  admitted, so it is admitted against the pin the store holds when its write
  arrives (`swap_attach_judges_stored_pin`). A pin replaced after that is not
  caught: the attach stays admitted (`example_refused_stamp_rejudges`, #396).
  The
  models now have 2,447 theorems in 62 files.
- Formal models: the serve registry model states the rule for #313, written
  before the Rust that now follows it (`formal/LamboProofs/Registry/`; the
  fix is the #313 entry under Fixed, below). Without the rule a
  `release_abandoned` that lands after its session is attached again takes
  the new handle's lease, and the handle's next heartbeat fences it. The
  model now lets that release outlive its caller's `LEASE_RELEASE_GRACE` wait,
  as the store allows, and lets a flight that dies or times out in its acquire
  have been granted the lease. That adds a second way to the same end,
  `late_release_fences_next`: an attach that times out, a release that lands
  late, and no cached `Failed` in between, on the path that already releases
  before it removes the slot. So neither change the issue proposed closes it:
  releasing before the slot is removed is that path, and a release scoped to
  the token the flight took cannot tell the next attach's lease from the dead
  flight's, because a same-holder acquire keeps the token. The rule the model
  proves sufficient is that the store grants this process no lease on a
  session while an abandoned release of it is pending (`gated`). Under it a
  session with a pending release has no handle in its slot, live, detaching or
  attached and being erased, so the release takes no such handle's lease, over
  every interleaving (`gated_release_no_handle`,
  `gated_release_spares_handles`). It covers `release_abandoned` only: a
  close's, a failed erase's and a failed load's own releases are other calls,
  which the model applies in their event's own step. The models now have 2,435
  theorems in 62 files.
- Formal models: a model of statement identity, written before the Rust
  for #375 (`formal/LamboProofs/Statement/`, in Spec and Proofs form). It
  states the rule the fix implements (the #375 entry under Fixed, below). The
  model was merged before the Rust and changed no behaviour by itself. Under
  the rule a text and a stored concept are the same concept when their keys are
  equal and, unless both are labels (Entity, Resource), their order sequences
  are equal: the stems in the order written, stopwords dropped, except that a
  word written exactly `A` counts unless it is the first word, which separates
  `migrate A to B` from `migrate B to A`. 25 propositions: a match with a
  sentence on either side has its word order (`same_order`, `find_same`); a
  restatement in the same order matches; labels behave as before unless a
  sentence holds the same key. A durable name is asked first, with a synonym's
  key too, and still answers a label in any order. A text declared Logic,
  Constraint or Observation that reaches a name is refused unless its order is
  the name's or the target's, or its synonym row leads to the target (the
  owner's decision of 2026-12-22): the name's own words and a same-order
  restatement of the target are never refused (`named_match`), exactly the
  other sentences are (`refused_iff`), a refused text writes nothing
  (`refused_writes_nothing`), the answer depends on the name's target and no
  other concept, so the ack and the commit agree (`named_answer_stable`), and
  so a sentence is never folded into a concept in another word order unless a
  rule of a name says so (`sentence_fold`). No created concept carries a key a
  name holds (`create_names_ok`); the invariant that replaces key uniqueness
  (`Uniq`, checkable at a load) is kept by the insert gate, match-or-create,
  removal and a whole re-key plan (`rekey_plan_uniq`); a sentence has at most
  one match and a label at most two (`sentence_match_unique`, `two_matches`); a
  content reference finds a stored Logic or Constraint by its own order and, by
  key, never by another (`resolveRef_iff`), and the Observation repeat refusal
  (outside durable names, where it stays as it was) and the cross-layer key
  dedupe never join a statement to a reordered one. `Statement/Examples.lean`
  holds the findings: the issue's pairs under the rule, what the order rule
  still merges and newly splits, that two `record_action` texts that differ
  only in direction still merge because an action is a label, that a durable
  name refuses the reverse of its statement where it used to fold it in, what
  that refusal costs (a harmless reordering of a name's words, a name's second
  spelling and two other cases are refused too), the gap it leaves (a name
  spelled in the reverse order of its own statement still folds the reversed
  sentence), that a synonym no longer joins two sentences or a label and a
  sentence, and that the match is not transitive across kinds, so a label can
  match two stored concepts and a content reference can be ambiguous. The
  models now have 2,424 theorems in 62 files. The oracle vectors came with the
  Rust (`formal/oracle/Statement.json`): `orderF` against `ordered_stems`,
  `same` against `same_concept` and `accepts` against `Graph::name_accepts`.
  With the Rust in, the model's comments describe the Rust as it is,
  `formal/models.toml` lists the functions that hold the rule and the SQLite
  items that pin the labels index's name, columns and predicate (the PostgreSQL
  and CockroachDB DDL is not covered by the drift check), and the Canonical,
  Cite, Names, drain worker and Receipts models were read again against the
  Rust that changed under them: comments only, no definition or statement
  changed.
- Formal models: the drain model is in Spec and Proofs form (#350). Each
  subsystem file under `formal/LamboProofs/Drain/` is now two:
  `Drain/Spec/<File>.lean` holds the definitions and each guarantee about the
  current Rust as a named proposition `Spec.<name>` with no proof (42 of
  them), and `Drain/Proofs/<File>.lean` proves it as
  `theorem <name> : Spec.<name>`, beside the lemmas the proofs need, which
  are stated in full as before. `scripts/formal/check-decl-equivalence.py
  --spec-form` checks that each proposition states exactly what its theorem
  stated (the printed kernel terms are equal and every definition they reach
  is unchanged). 13 theorems moved unchanged to `Drain/History.lean` (9:
  results over layers the Rust has left behind, and the lemmas only they
  use) and `Drain/Examples.lean` (4 findings). 32 theorems, with 17
  definitions only they used, were deleted because they stated no guarantee
  about the current Rust or a kept result states them: `rfl` unfoldings of a
  definition's arms, the model compared with itself, and statements over the
  first in-session hold model, the replay without its retry pass and rules
  the Rust no longer runs (`formal/audit/deleted-theorems.tsv`, "#350 Spec
  review"). The models now have 2,367 theorems, from 2,399; the four `Spec`
  files are about 1,400 lines, against about 3,200 lines of proofs.
  `--only-form-changes` runs the form comparison alone, definitions each
  statement reaches included, on every pull request, and skips it, with a
  CI warning, when `formal/lean-toolchain` changes; a `--renames` row older
  than the base must name a declaration the base has.
  `scripts/formal/audit-theorems.py --check` now also fails on a `Spec`
  proposition that the theorem of its name does not prove, and on a
  `Proofs` lemma that no proof outside `History.lean` and `Examples.lean`
  uses. Docs anchors cite the propositions (`lean: Drain.Spec.<name>`) or
  definitions, and the anchor check refuses a theorem or lemma of the proofs
  layer. Claims ledger rows D-86, S-136a and S-136d are TESTED, not PROVEN:
  the theorems they cited did not entail them or were `rfl` unfoldings,
  since deleted. `formal/README.md`, "Reading a Spec file", describes the
  form and when a theorem gets a proposition; the other models are not in
  it yet. Earlier entries below name the drain files and theorems as they
  were.
- Formal models: the drain specification states its results over what the
  Rust runs, without the model's history (#350). The replay's step is one
  definition, `stepQ`, where it was a chain of four layers, and the close is
  one, `closeD` (`Memory::close`, with the puts a dead letter dropped); the
  four propositions that only linked a layer to the next are gone, and each
  result stated over an earlier layer is restated. `stepQ_failed` and
  `stepQ_skip` say exactly at which inputs the replay's step answers
  `failed` and at which it answers `skip`. `held_at_close` and
  `shutdown_exactly_one` hold at a close with any dead-lettered puts, where
  they held only with none; `shutdown_exactly_one` states what
  `shutdown_no_silent_lossD`, `closeD_never_vouches_dropped` and
  `closeD_vouches_only_committed` stated and that the fate is unique, and
  the docs anchors and ledger rows cite it. Propositions kept ones entail
  are deleted (those three, `lookupTimeout_run_holdsW`, which `outage_holds`
  states with the definition `heldErrW`, and
  `timeout_after_commit_settlesW`, which `lookupTimeout_settles` and
  `timeout_held_iff` state), and so are those a definition states
  (`unavailable_skips` and `unavailable_stops`, the arm of `stepQ` for a
  transient answer, and `heldErrW_holds`, now a lemma of the proofs);
  `retry_settles_head` states what `retry_enabled` stated. A refused
  admission changes nothing in the worker model, as in
  `WritePipeline::admit`. The three hypotheses eleven propositions repeated
  are one predicate, `ReachW`. Renamed: `fixedLoad` and its results to
  `replayOrder` (the Rust's `replay_order`), `streakNew` to `lookupStreak`,
  `heldNew_iff` to `timeout_held_iff`, `crash_never_reappliesW` to
  `flushed_write_never_reapplied`, and five results lose a `W` or `D` suffix
  (`held_at_close`, `outage_holds`, `lookupTimeout_settles`,
  `shutdown_exactly_one`, `closeD_retry`). The step's earlier layers and the
  close before #345 are in `Drain/History.lean` with the theorems over them.
  Claims ledger rows D-85 and S-87b are TESTED, not PROVEN: that the
  worker holds an agent's later writes behind an owed one is an arm of
  `startW` no result states. S-134a is no longer PROVEN either:
  `loopD_no_overtake` proves that the agent's later writes wait, but the
  page said the replay goes on past a transient embedder answer, and the
  third in a row stops it, so the row is CONTRADICTED and the page's
  `lambo_stats` replay paragraph now says when the replay stops. D-95a is PROVEN, as D-95b of the same shape
  is: `timeout_held_iff` and `outage_holds` entail both. The four `Spec` files are 1,174 lines with 28
  propositions, from 1,392 and 42, against about 2,900 lines of proofs; the
  models have 2,351 theorems, from 2,367
  (`formal/audit/deleted-theorems.tsv`, "#350 Spec trim"). The
  entry above and earlier ones name the theorems as they were.
- Formal models: the conflict, contradiction and session models no longer
  state their boundaries in chrono's terms (#362). This readied the models
  for the Rust's move from chrono 0.4 to jiff 1, which the timestamps entry
  below describes. A time library enters
  `Conflict/Detect.lean` as a `TimeLib`: the earliest and latest instant a
  timestamp holds, the longest signed duration, and the fact that such a
  duration spans the range. It had `chrono` and `jiff` as its two values
  until the move, and has `jiff` since.
  `windowStart_durationOf` proves that the recency window starts at
  `max lo (now - window)` for every `Duration` under either, and
  `cutoff_durationOf` that a minimum age too long for the signed duration is
  the case of a cutoff out of range, so the Rust's two ways of reaching the
  lower end are one. `conflictAtFixed_lo_irrelevant` and
  `contradictionAt_lo_irrelevant` prove that where the range starts changes
  no verdict on edges it holds, so jiff's narrower range (years -9999 to
  9999, against chrono's -262143 to 262142) is not visible in either
  detector on a graph jiff can load. `formal/time-library.md` lists, for each
  modelled site, the call the Rust makes, and what the narrower range changed
  outside the models. `formal_constants_tests::conflict` pins jiff's three
  limits since the move. The models had 2,358 theorems with this entry, from
  2,351.
- Dependencies: rmcp and rmcp-macros go from 3.11.0 to 3.17.0. rmcp stays
  pinned exactly, and from 3.15 it requires its macros at exactly its own
  version, so a `cargo update` can no longer move one without the other.
  The published tool schemas are unchanged (the golden passes as it was),
  and so are the session cap, the request and frame limits, cancellation,
  the shape of a parameter error and the protocol versions offered. rmcp no
  longer uses chrono (it is optional from 3.12 and Lambo leaves it off), so
  Lambo named the `chrono04` feature of schemars itself, which gave
  `event_time` its `date-time` schema, until its own timestamps left chrono
  (#362, the timestamps entry below); rmcp brings in jiff 1.1.1 in its
  place. Answers that
  rmcp gives on its own changed, and a client can see these:
  - A `tools/call` whose `params` rmcp cannot read is a JSON-RPC error,
    `-32602` "invalid parameters for tools/call". That is a missing `params`
    or `name`, an `arguments` that is not an object, and a `null`
    `arguments`, `inputResponses` or `requestState`. A `null` used to count
    as absent and the tool ran (a `null` `arguments` gave the tool's
    missing-field result); the other shapes were `-32601`, method not found.
    Omit `arguments` or send an object.
  - A `tools/list` that carries a `cursor` is a JSON-RPC error, `-32602`.
    Lambo's list is one page and issues no cursor; one sent anyway used to
    be ignored.
  - Over HTTP, a body that is not a JSON-RPC message is answered `400` with
    a JSON-RPC error body (`-32700` when it is not JSON, `-32600`
    otherwise), where it was `415` with a text body.
  - Over HTTP, a `DELETE` naming an MCP session the server does not hold is
    `404`, as a `POST` or a `GET` naming one already was; it was `202`. A
    session another credential opened is still answered exactly as an
    unknown one.
  - Over HTTP, a request that carries `Mcp-Session-Id` or
    `MCP-Protocol-Version` more than once is refused with `400`. When the
    first `Mcp-Session-Id` is readable but is not an MCP session the caller
    opened, the answer is the `404` that naming such a session always gets.
  - Over HTTP, a `GET` with `Last-Event-ID` replays only the events after the
    one it names; that event itself used to be sent again. The stream of a
    request that has been answered can now be resumed too, for 60 seconds
    after the answer; it used to come back empty.
  - On stdio and the session endpoint, a notification sent before
    `initialize` is dropped and the server goes on waiting for the
    `initialize`; it used to end the connection.

  Two more changes are not answers. Over HTTP, an MCP session is no longer
  closed after five idle minutes while a client is connected to its `GET`
  stream or to the stream of an unanswered request, so such a session holds
  its place under `--max-sessions` until the client disconnects or sends
  `DELETE`; a session with no connected client still closes after five
  minutes. And rmcp logs a request's content at trace level, not debug: a
  server run with `RUST_LOG=rmcp=debug` now logs each request's id and
  method only (and, over stdio and the session endpoint, a line it cannot
  read as an MCP message, whole), and `RUST_LOG=rmcp=trace` is what writes
  each image and vector of `lambo_derive_image` to stderr. The MCP reference
  said debug and is corrected. `formal/claims/mcp.md`, "Re-verify on an rmcp
  bump", lists what was rechecked and names the test that pins each of these
  answers and the idle close. The configuration reference now says under
  "Concurrent sessions" when an MCP session gives its place back.
- Dependencies: toml goes from 0.9.12 to 1.2.3, and toml_datetime with it from
  0.7.5 to 1.1.3. toml 0.9 and winnow 0.7 leave `Cargo.lock`; no other crate
  held them. The tokenizer underneath, toml_parser 1.1.7, is the version Lambo
  already had, so what counts as TOML and how a number is read do not change.
  `lambo.toml`, a TOML classification-rules file and a TOML query set are read
  as before: an unknown key, a duplicate key or table, a float where an
  integer belongs, a number out of range and a date or time under any key are
  refused with the same message and, for `lambo.toml`, at the same line and
  column; tests now pin the `lambo.toml` answers. One answer differs, for a
  file that was refused and still is. A header two tables down, such as
  `[serve.session_layers.a]`, leaves the table between implied, and toml 0.9
  refused a later dotted key that added to it (`session_layers.b = []` under
  `[serve]`) as `duplicate key` at that key. toml 1.x reads such a file, as
  the TOML specification says, so Lambo now names what is wrong with its shape
  (here `invalid type: map, expected a sequence`, at line 1). No key of
  Lambo's holds a table inside a table inside a section, so no valid file
  reads differently; a file with that form and a real duplicate can have the
  duplicate reported on a different line. Lambo writes no TOML outside its
  tests, and the two evaluation examples that quote a string with the crate
  get the same text.
- Dependencies: pem goes from 3.0.6 to 4.0.1, and `Cargo.toml` requires
  4.0.1 or newer, since 4.0.0 parses as 3.0.6 did. Its base64 moves from
  0.22 to 0.23, the version Lambo already used; the two decode the same
  texts. Lambo parses PEM in one place, the `private_key` of a Google
  service-account credentials file, which signs the token request for the
  `gemini` embedder and for a Cloud SQL IAM login; no certificate is read
  with it. What that accepts is as before, and tests now pin it: one
  `PRIVATE KEY` (PKCS#8) or `RSA PRIVATE KEY` (PKCS#1) block, with LF, CRLF,
  CR or no line ends and with text before or after it. The first block in
  the text is the one read and a later block is ignored; any other tag, an
  encrypted key, markers that do not agree and a body that is not the
  key's base64 are refused. What differs is how a marker is found. pem 3
  could miss one when the text just before it looked like the marker's own
  start; pem 4.0.1 does not, and that changes three answers. First, a stray
  dash or a cut-off marker (`-----B`) before `-----BEGIN ` could hide the
  block, so a key written with, for example, six dashes was refused and is
  now accepted. Where a second block followed the hidden one, pem 3 read the
  second: if the first is not a usable key, the credentials were accepted on
  the second block's key and are now refused, as they always were without
  the stray text, and if both are keys, the first now signs where the second
  did. Second, a stray CR hid the blank CRLF line that ends a block's header
  lines (the bytes CR CR LF CR LF). A key with those bytes in or after its
  base64 was accepted and is now refused, as one with a plain blank line
  there always was, and a key whose header lines end that way was refused
  and is now accepted. Third, an `-----END ` straight after a dash inside a
  header line was passed over and now ends the block, so such a key was
  accepted and is now refused. No credentials file that Google issues has
  any of these forms.
- Timestamps: Lambo's dates and times move from chrono 0.4 to jiff 1.1.1
  (#362). chrono leaves Lambo and every dependency graph, and with it the
  RUSTSEC-2026-0543 exception in `deny.toml`. Everything Lambo writes is
  byte for byte what it was: the fraction digits and the offset spelling in
  every store's text and columns, receipts, the ledger, logs, MCP responses
  and the published tool schemas. Lambo reads timestamp text with its own two
  readers (`lambo::time`), which keep the formats chrono accepted and
  refused; jiff's more lenient parser is not reachable from input, stored
  text, serde or SQL. `src/test_util/timestamps.rs` lists every case. What a
  user can see differs in these places, all at the ends of jiff's narrower
  range, `-009999-01-02T01:59:59Z` to `9999-12-30T22:00:00.999999999Z`
  (chrono's ran from year -262143 to 262142):
  - An `event_time` or a `--at` outside that range is refused, with an error
    that names the limit it is past. That is the last 26 hours of year 9999
    and, for `event_time`, the signed years chrono read. `event_time`'s
    schema description still ends "No additional date-range bounds are
    applied", which is now only true inside the range.
  - A second written `:60` is read as `:59` with the same fraction, because
    jiff has no leap second. chrono kept the extra second.
  - A store that already holds an `event_time` past the range (late in year
    9999, later still, or in SQLite before the range's start) opens and keeps
    it exactly, though SQLite could not open one with a signed year before
    this release (see Fixed). A stored `event_time` is a
    `lambo::time::EventTime`, which holds every year chrono held. The Solo
    recurrence count, which reads the distance between two event times, the
    coverage extent, `lambo session classify`, `split` and `verify`, an export
    and a reinforced edge all see the value the row has. A stored `:60` is the
    exception: it is read as `:59`, and a write that sends its row again, such
    as reinforcing the edge, stores `:59`.
  - An erased session stays erased. Its tombstone's expiry,
    `9999-12-31T23:59:59Z`, is past the range, so a lease expiry is now an
    instant or never (`LeaseExpiry`): the tombstone is written and read as
    the same text and means never, and so does any stored lease expiry past
    the range, which is printed as the tombstone's text.
  - A reservation whose expiry would fall after the range is refused, where
    the limit was year 262142; the error now names the limit. Only the Rust
    API can ask for one: `lambo_reserve` allows at most 3600 seconds.
  - A `canonization_repromotion_cooldown` of about 8,000 years or more ends
    after the range. The concept is still cooling, as before, but the gate
    progress has no `cooldown_until` and the admission explanation gives the
    seconds left as infinite, where they were a date and a number. The
    default is 300 seconds.
  - `lambo canon dry-run` stops with an error when its simulated clock would
    step past the range, which needs a `--at` at the very end of it.
  For a Rust caller, `DateTime<Utc>` in the public API is now
  `lambo::time::Timestamp`, which has checked and saturating arithmetic and
  no `+` or `-`; `LeaseInfo::expires_at` and `ActiveSessionLease::expires_at`
  are `LeaseExpiry`. `Interaction::event_time`, `Edge::event_time` and the
  `about_time()` of both are `EventTime`, which a `Timestamp` converts into
  and compares with; `canon::separated_session_count` takes a slice of them,
  and the event times and extent of `DependentEvidence` are `EventTime` too.
  The Postgres and CockroachDB adapters no longer use
  sqlx's chrono feature: Lambo binds `TIMESTAMPTZ` itself, as the same
  microseconds. That codec is covered by unit tests and has not been run
  against a live server. In the formal models `Conflict/Detect.lean` loses
  `chronoLo`, `chronoHi`, `chronoDurMax` and `chrono : TimeLib`; `jiff` is
  the one `TimeLib`, with all three limits pinned against the Rust, and no
  theorem was added, deleted or restated. `formal/time-library.md` now
  describes the calls as they are.

### Fixed

- The embedder canary pin: no writer replaces a pin it did not judge (#304).
  Every write of the pin row is now a swap that lands only if the row is
  still, byte for byte, the string its writer read (no row included,
  `GraphStore::write_store_meta_if_unchanged`); a refused swap writes nothing
  and the writer reads the row again. It closes two directions. A full `lambo
  re-embed` checked the pin before its rewrite and wrote a new one after it,
  whatever the row then held, so a pin that another build's writer attach
  wrote during the rewrite was replaced without `--repin-canary` and without
  the warning, and the store's sessions from that build were no longer
  flagged. The re-embed now reads the pin again after its rewrite and judges
  that row. A pin the live embedder does not reproduce is replaced only with
  `--repin-canary`, with the line about the sessions no longer flagged;
  without the flag it is left in place and the command exits with status 1
  after its durable rewrite, naming the two repairs and warning not to
  attach the session with the other build until one has run. The other
  direction: a writer attach read the pin, embedded its canaries and wrote
  its bookkeeping (`verified_at`, the cached threshold) back from the row it
  had read, which put back a pin that a re-embed given `--repin-canary` had
  replaced in between, after that run printed that the canary was pinned
  again. An attach's bookkeeping, and its pin over an unusable row, are now
  swaps too, and an attach whose swap is refused is judged against the pin
  now there: a drift refuses it under `canary = "verify"`. A row that another
  writer put there is tested like the first read, so a pin of another canary
  version is pinned again and never compared. Not covered (#396): the
  re-embed releases the writer lease before it pins, so a writer of another
  build that attaches in between and finishes its check before the pin is
  replaced stays attached. On Postgres and CockroachDB the swap is one
  `UPDATE ... WHERE key = $2 AND value = $3`; it is compiled here, and its
  test needs a live database, so it has not been run.
  `formal/LamboProofs/Contract/Reembed.lean`'s last section is the model.
  **Breaking (library API):** `embed::canary::pin` is removed. Its
  replacement, `embed::canary::repin`, takes whether to replace a pin the
  live embedder does not reproduce and returns what it did. A `GraphStore`
  adapter that returns rows from `read_store_meta` must implement the new
  `write_store_meta_if_unchanged`: the default refuses a write over a row
  with a capability error, which fails the writer attach. An adapter that
  keeps the `store_meta` defaults, and so no row, needs no change.
- `lambo serve`: the lease release of an attach that was given up can no
  longer take the lease of a later attach of the same session (#313). This is
  the release `lambo serve` issues when an on-demand attach dies (a panic or
  an abort of its task) or runs past its 60 s attach time, when a pinned
  session's background retry runs past that time, and when the shutdown
  interrupts either (`release_abandoned`). It releases by holder, and an
  attach by the same process refreshes the row at the same token, so a release
  that reached the store after the session had been attached again released
  the new attachment's lease, and that attachment's next heartbeat fenced it:
  a healthy session lost its unflushed writes with no other writer involved.
  There were two ways there. A dead attach's slot was cleared before its
  release was issued, so a request could attach the session first. And a
  release the store had not answered within 2 s was dropped, which does not
  recall a statement the store already has, so it could land after the next
  attach; this second way is on the path the issue called safe. Now the
  release counts as pending from before the slot is given up until the store
  has answered it, its store call is never dropped, and while one is pending
  the serve does not ask the store for that session's lease. An on-demand
  attach waits before it takes an attach permit or a place or evicts anything,
  so it holds no permit or place that another session's attach or erase needs;
  a pinned retry is put off by a second at a time and the rest of its round
  goes on. The unanswered call still holds its store connection, and SQLite
  has only the one, so there a stuck release holds up every session. A request
  that waits gets the usual `503` with `Retry-After` after 15 s, and attaches
  of that one session get `503` for as long as the store leaves the release
  unanswered. The serve logs the store's answer when it comes, also when it
  comes after the 2 s. A release the store never answers now holds the
  shutdown's wait for background tasks up to its 10 s close budget, where it
  was dropped after about 2 s. That budget now also covers the 2 s for which
  an attach the shutdown interrupts holds up the taking of the attached
  sessions, so one release costs the shutdown 10 s in all and its longest run
  is unchanged. Not covered: the releases issued elsewhere under a bounded
  wait, which can still land after a later attach (#395). They are the releases of a
  session close that ran past its deadline (its own and the one issued after
  it), the release after a failed in-serve erase, and the release an attach
  issues itself when its load fails, if the 60 s attach time then cuts that
  call short.
- Two statements with the same words in another order are two concepts (#375).
  A concept was matched on its canonical key alone, which sorts the words, so
  `the embedder depends on the store` derived after `the store depends on the
  embedder` was taken for the stored statement: no error, no second concept,
  and the claim was lost. Now a Logic, Constraint or Observation also needs
  the same word order to match. The order is the words as written, after the
  key's normalization, with stopwords dropped, except that a word written
  exactly `A` that is not the first word counts (`migrate A to B` and `migrate
  B to A` are two statements). A restatement in the same order still matches,
  whatever its case, spacing, stopwords and word endings. An Entity or
  Resource still matches another on the key alone, in any order, and so does
  text whose type is inferred: an undeclared `parent_of` end, a content
  reference, and the action, `produces`, `modifies` and `depends_on` text of
  `lambo_record_action`. Any of these reaches a stored Logic or Constraint
  only in that statement's word order, or through its durable name. The
  canonical key itself is unchanged, and so is the key of a durable name. See
  "Upgrading from 0.16.0" above before running this build on an existing store.

  **Refused now.** A Logic, Constraint or Observation whose text reaches a
  durable name in a word order that is neither the name's nor the named
  concept's is refused before the ack, with nothing written: `reference
  refused: concept text ... reaches the durable name ..., which belongs to
  concept ...` (`ReferenceRefusalKind::NameOrder`). It used to be folded into
  the named concept. The ways out: write it in the word order of the name or
  of the named concept, or reword it. It cannot be stored as a concept of its
  own while the name holds its key. The rule reads order, not meaning, so it
  also refuses a harmless reordering of a name's words (`lease of the writer`
  when `writer-lease` names a ruling in other words), a statement in a second
  spelling of a name (only the spelling that first took the key counts;
  `declare_name` returning `false`, `declare_synonym` and `names assign` keep
  the first), and a restatement that differs in an article written `A` after
  the first word when the name's order differs too. A write replayed after a
  restart that meets the refusal settles `failed`, and the writes behind it
  apply. Also refused before the ack: one call that names a concept and
  declares another new concept with the name's key, and one name for two
  statements that are each other's reverse.

  **References and retract.** A content reference in `depends_on` or `against`
  reaches a stored Logic or Constraint only in that statement's word order;
  the same words in another order now match nothing and refuse the call. It
  still reaches an Entity or Resource in any order, and a durable name's key
  still reaches the named concept in any order. An Entity written in another
  order beside a statement in the reference's order is ambiguous.
  `Memory::retract` by text follows the same rule and never picks between two
  concepts the text could mean: it is refused as ambiguous, listing them, also
  when the text is the exact content of an Observation beside the concept its
  key reaches, or of two Observations, where it used to remove one of them.
  Retract by the full id then. A `lambo_record_action` `depends_on` text with a
  stored statement's words in another order no longer cites that statement: it
  creates a new Entity.

  **Still merged, known.** Statements that differ only in stopwords (`switch
  on to off` and `switch off to on`), in a lowercase `a` used as a name, or in
  a first-word `A`. A name spelled in the reverse order of its own statement
  still takes the reversed statement, and so does a legacy synonym row that
  leads to the named concept. Reversed sentences that arrive as labels still
  merge: two `lambo_record_action` actions whose texts differ only in
  direction are one Resource and the second action's edges are recorded on the
  first (#385). `demote` is unchanged (#386).

  **Also changed.** Under `Hybrid`, one call that declares an Observation in
  two spellings writes one concept, where it wrote two; the `Canonical`
  strategy already did. `Canonical`'s repeated-Observation refusal now needs
  the same word order, except for a text that reaches a durable name. The
  similarity merge never ties a statement to the same words in another order,
  and the receipt sentence counts such a refused hit (`, N for another word
  order`). Layered recall keeps a statement and its reordered twin in another
  layer as two hits, at any cosine. `canon alias-preview --similar` never
  suggests two statements of one type that differ only in word order
  (`word_order=N` in its summary line). The `lambo provision` re-key lets two
  statements in different word orders take one new key. A legacy graph synonym
  still joins two labels and no longer joins two statements or a label and a
  statement; a synonym onto a durable name whose concept has other text now
  reaches that concept, where the write used to fail with an invariant error
  that stopped a replay. A declared concept with an empty key, or one that
  reaches a retired name, is now refused at the ack under `Hybrid` on a store
  without vector search too.

  **Stores.** The unique index on canonical keys covers Entity and Resource
  rows only: `concepts_key_label_idx` on SQLite and CockroachDB,
  `concepts_key_digest_label_idx` on PostgreSQL, each replacing the index over
  every non-Observation. On SQLite, as on PostgreSQL, `lambo provision`
  refuses an index that has the new name and another definition, and names the
  one to drop. Two statements with one key and one word order are
  refused in RAM, by the insert gate and the load check. The PostgreSQL and
  CockroachDB changes were compiled and never run against a live database.

  **Rust API.** `canonicalize` takes the concept type. New and public:
  `ordered_stems`, `is_label`, `same_concept`, `Graph::match_concept`,
  `Graph::name_for_text`, `Graph::name_accepts`, `Graph::name_order_refusal`
  and `ReferenceRefusalKind::NameOrder` (the enum is non-exhaustive).
  `Graph::concept_by_key` is no longer public: a text key can hold several
  statements, so "the concept with this key" has no single answer.
  `MergeGuarded` and `SimilarGuarded` each gain a `word_order` count. The rule
  is modelled in `formal/LamboProofs/Statement/`, and the Rust is replayed
  against it by the `Statement` oracle vectors.
- Under a `repo_scope`, a derive whose undeclared `parent_of` end is one of
  the call's own concepts in another spelling (`src/main.rs` declared, and a
  pair onto `SRC/main.rs`, or `scripts/build` and `scripts/build:12`) is
  refused before the ack when the pair joins that concept to itself. It was
  acknowledged and then failed on its receipt every time, with nothing
  written, because the check before the ack read the stored graph and not the
  call's own concepts. An end that names both a path and a concept that is
  not a Resource, at least one of which the call creates, is refused with the
  new `ReferenceRefusalKind::AmbiguousInCall`, which says to declare the end;
  the refusal used to list the id of a concept that was then not written.
- A synchronous write refused for its input leaves nothing in the session.
  `Memory::derive` (and `lambo derive`), `derive_image_as` and
  `record_action` opened their interaction before some of the checks, so a
  reflexive `parent_of` pair, a pair of one concept with itself, a hierarchy
  cycle, a text with no key, or an action that would close a cycle said that
  nothing was written and left an empty interaction and its `Temporal` edge.
  They now run the asynchronous path's checks first. The MCP server's writes
  already did. A failure of the embedder or the store still leaves the
  interaction, as before.
- An extreme `canonization_edge_min_age` no longer panics the canonization
  stages' store queries. The in-memory, SQLite and Postgres-family adapters
  subtracted the age from the clock unchecked, so an age that fits the
  duration type but reaches before the earliest timestamp panicked. It is now
  the "age duration out of range" store error that longer ages already got.
  That was over about 264,000 years under chrono and is over about 12,000
  years since the move to jiff (#362, the timestamps entry above).
- A SQLite session with an `event_time` before year 0000 or after year 9999
  opens again. Both were accepted (a date before year 0000 still is, down to
  the start of the range above; one after year 9999 is now refused) and were
  stored with a signed year, `-0752-04-21T00:00:00.000Z` or
  `+10000-01-01T00:00:00.000Z`, which the column reader then refused, so one
  accepted write left a session no later process could load. The reader now
  takes the signed years Lambo writes, in the `event_time` columns only, and
  the structural queries order them by the instant they name instead of as
  text. The stored text is unchanged, and a session that would not load for
  this reason loads as it is (#362).
- Dependencies: `Cargo.lock` is at the newest semver-compatible version of
  every crate that the holds below and the crates' own requirements allow (165
  crates moved), and the `cargo deny` checks of the weekly `dependencies` job,
  which has failed since 2026-12-07, pass on its four target and feature rows.
  serde_json goes from 1.0.151 to 1.0.157 for RUSTSEC-2026-0649, -0650 and
  -0659, and `Cargo.toml` now requires 1.0.157 or newer. Lambo reached one of
  the three. RUSTSEC-2026-0650 (a nested `$serde_json::private::RawValue` key
  takes parsing a `Value` past the depth limit until the stack overflows)
  needs serde_json's `raw_value` feature, which axum turns on in every build,
  and untrusted JSON parsed into a `Value`, which is what an MCP frame is:
  rmcp parses the arguments of a tool call into a map of `Value`s, and the
  `lambo serve` proxy parses each client frame into a `Value` to read its id.
  The advisory's payload at 80 layers, an 85 KB frame against the 4 MiB frame
  cap, overflowed a 2 MiB thread stack (the size of a tokio worker's) in a
  release build under serde_json 1.0.151, and a stack overflow aborts the
  process; 1.0.157 refuses the same payload as a parse error. That was
  measured against serde_json alone with the advisory's payload inside a
  `tools/call` frame, not against a running Lambo, so it shows that a client
  able to send one MCP frame could reach the fault, not that a server was
  stopped this way. The other two were not reachable: nothing in Lambo, rmcp
  or axum deserializes a `RawValue` from a `Map` (RUSTSEC-2026-0649) or a map
  with `bool` keys from JSON text (RUSTSEC-2026-0659). serde, serde_core and
  serde_derive leave the yanked 1.0.229 for 1.0.230, and pin-project-lite the
  yanked 0.2.17 for 0.2.19. The bundled SQLite goes from 3.54.0 to 3.54.1
  (libsqlite3-sys 0.40.0). Held back: ureq stays at 3.5.2, because ureq 3.6.0
  changed its default TLS provider from ring to aws-lc-rs, a C and CMake build
  that `deny.toml` bans, and hf-hub 0.5 takes ureq's defaults, so the candle
  builds would have pulled it in; after a `cargo update`, the hold is restored
  with `cargo update -p ureq --precise 3.5.2`, and the `aws-lc-sys` ban in
  `deny.toml` names it. zune-jpeg, the JPEG decoder under the `image` crate, is
  now pinned to 0.5.15 in `Cargo.toml`, under `embed-eg2`: 0.5.17 decodes JPEG
  to different pixels (a CMYK JPEG by up to two steps a sample, a plain one by
  one step in a few samples), which changes the canonical image EmbeddingGemma
  2 embeds and would need a new prompt profile. Before the pin, a build that
  ignored `Cargo.lock`, such as `cargo install` without `--locked`, could pick
  it up. No advisory names 0.5.15. rustls 0.23.48 deprecated the ring provider's
  constructor because ring has no post-quantum key exchange; Lambo's HTTP
  clients stay on ring and say so at the call. No major version changed in
  that update: hf-hub 1.0 and tokenizers 1.0 are not taken, and toml 1.2
  and pem 4.0 are taken on their own, under Changes above.
- The in-process candle embedder answers a request its coalescer worker died
  holding as a transient `Unavailable` error. The write is refused and can be
  retried, where it was refused as if its text had been rejected (#309).
- The in-process candle embedder reruns a text that was forwarded alone when
  its forward fails and the canary forward then succeeds, as it already did
  for two or more texts. A device fault that has passed by the canary (a
  Metal command buffer error, a CUDA out-of-memory) no longer refuses the
  write of a text forwarded alone as if that text had been rejected. A lone
  text that fails now costs three forwards instead of two (#310).

## 0.16.0 (2026-11-27)

### Highlights

- Startup replay isolates rejected writes and keeps later intents available
  for a clean restart (#324).
- PostgreSQL stores long canonical keys, and Elasticsearch recall repairs
  preserve the latest writer's mirror state (#323, #321).
- New guides cover choosing between stdio and Streamable HTTP, operating an
  HTTP writer, troubleshooting missing memory, and checking Lean models
  against Rust (#353).

### Upgrading from 0.15.0

- **PostgreSQL.** Stop the writer before upgrading. Run
  `lambo --config lambo.toml provision` with the v0.16.0 binary and the
  configuration for the existing store. Restart the writer after provisioning
  succeeds. Provision replaces the canonical-key index with one that indexes
  a fixed-width digest. Lambo retains the full keys for matching and refuses
  to attach while the store still uses the legacy index (#323).
- **Configuration.** Remove `canonization_min_peer_count` if set. Configurations
  that name `bedrock` or `titan` must select a supported embedder kind (#352).
- **Source builds.** Use Rust 1.100 or later (#352).

### Changes

- `lambo serve-web` no longer loads the embedder at startup (#247). Browsing
  (the page, counts, the canonization feed, inspect, the graph and
  `/api/session`) never loads it; the first `/api/recall` that needs a query
  vector loads it once, concurrent recalls share that load, and the model is
  kept for the life of the process. With an in-process candle BGE-M3 this
  keeps a portal nobody recalls on about 1.3 GB lighter. A failed load
  degrades that recall to the keyword and recent legs with the usual
  `query embedding failed ...; vector leg skipped` line and is retried by the
  next recall. The new `[web] embedder = false` key and the `--no-embedder`
  flag never load it: recall runs on its keyword and recent legs and, on a
  store that can search by vector, carries a `vector_degraded` line saying
  the vector leg is off by configuration; `/api/session` and `/api/pulse`
  report `vector_search: false`, and recall's `confidence` has the
  `keyword-only-v0` basis, as after a failed embed. The portal's recall
  reads one session and never merges a layer, so no layer hit is lost.
  Startup prints which of the two applies. The configured embedder is still
  resolved (identity and width, no weights), so the embedding-contract
  status is unchanged.
- Formal models are reorganized; no kept theorem's statement changes. The
  large models are split along their Rust seams into directories in the same
  namespace (`Drain/`, `Conflict/`, `Policy/`, `Contract/`, `Supersession/`,
  `Hotlist/`, `Flush/`, `Resolve/`, `Fusion/`, `Registry/`, `Tiered/`,
  `BatchQueue/`), the runs of the Rust before a fix move to `History.lean`
  files the docs may not cite (`Drain/`, `Tiered/`), generic list facts move
  to `LamboProofs/Lib/List.lean`, and every model's header now says what it
  models, which Rust, its end results and what it does not cover. Every
  theorem is used by another proof or has a doc comment stating what it
  guarantees about which Rust behaviour, and CI checks that rule
  (`scripts/formal/audit-theorems.py --check`). The 81 theorems that met
  neither, or whose doc comment did not hold up against the Rust on review
  (pure order theory or arithmetic, a design not in the Rust), are deleted,
  each listed with its reason in `formal/audit/deleted-theorems.tsv`. They
  include the whole #280 gated-order design model, which the Rust does not
  implement, removed with the nine definitions only it used. A theorem nothing
  else references keeps its place only with a reviewed verdict in
  `formal/audit/reviewed-theorems.tsv`, and `--check` fails on one without.
  `scripts/formal/check-decl-equivalence.py` compares the Lean environments of
  two trees and confirms that every other theorem is stated exactly as before,
  with the moved helpers in `formal/audit/moved-helpers.tsv`. Earlier entries
  below name model files as they were before the split.
- Formal models: `formal/LamboProofs/Drain.lean` states the close, crash and
  shutdown accounting over the current write-queue worker (#295's held
  writes, retries and fence), not only over the worker before #295, under
  which an in-session embedder outage answered `failed`. Over the current
  worker, after a close every admitted write is exactly one of applied,
  failed with its intent consumed, failed after a lost lease with its intent
  left unconsumed (the session's current holder's to apply, if an earlier
  flush took it), `intent_durable` and owed in the flushed log, or
  `close_unflushed` (`shutdown_no_silent_lossW`, `shutdown_exactly_oneW`); a
  held write answers `pending_replay` while held, and the close never answers
  it `failed` but `intent_durable` or `close_unflushed` (`held_at_closeW`,
  `outage_holdsW`); a lookup timeout settles `failed` and consumes its intent,
  except a first attempt once a run of them has reached the limit, which is
  held (`lookupTimeout_settlesW`, `lookupTimeout_run_holdsW`); and no write in a durable prefix of the log is
  applied again by the current two-pass serve (`crash_never_reappliesW`,
  through `runW_log_refines` and `serveR_applied_pending`). The older
  theorems stay, each labelled as describing the worker before #295 and
  naming its counterpart; `outage_failed_but_owed` and
  `outage_failed_then_applied` say the current Rust does not behave that
  way. It does not model a write refused at admission, which in the Rust
  answers `dropped` with no intent: the theorems speak only of admitted
  writes. Review of this model found the two Rust defects under Fixed
  below (#345, #346), each now modelled. `docs/reference/mcp.mdx` now cites the new
  theorems for close and crash accounting, and says a run of slow vector
  lookups holds every later first attempt until a write applies, not only the
  third. `scripts/formal/count-theorems.py` counts the theorems by the rule
  `formal/README.md` states (2,486 with the #345 and #346 models below; the
  README said 2,393 for files it counts as 2,394).
- Repository: the frozen v0.1 hackathon spec (`lambo-hackathon-spec-v0.1.md`)
  and the `dev-diary/` tree are removed. Lambo has outgrown both, and agents
  read them as rules. The source and the reference docs are the authority;
  the dogfood rig runbook moved to `docs/operations/dogfood-rig.md` and the
  backend design rules to the Features section of `docs/reference/config.mdx`.
  The originals stay in git history (for example at `v0.15.0`), which is what
  remaining `spec §N` and `dev-diary/` citations in comments, earlier entries
  here and `evidence/` refer to.
- `scripts/run-llama-embed.sh` starts `llama-server` with `--batch-size` and
  `--ubatch-size` (default: the context size; `LAMBO_LLAMA_EMBED_BATCH`
  overrides). Without them llama-server answered HTTP 500 for any input over
  512 tokens while `/health` passed. `--check`, and the script finding a
  server already running, now embed a 700-word input and fail with a restart
  hint when it is refused. The installation page's `llama-server` command
  carries the same flags.
- `candle` fetches weights into the cache `HF_HOME` names (and from
  `HF_ENDPOINT`), the same cache `offline = true` reads. Before, an online
  fetch always went to `~/.cache/huggingface/hub`, so with `HF_HOME` set an
  offline start reported weights it had just fetched as not cached.
- `docs/reference/config.mdx` documents the embedder keys it never listed:
  `device`, `repo`, `revision`, `weights_file`, `offline` and `weights_dir`
  for `candle`, `dimensions` for `bge_m3`, the four `gemini_*` keys, and
  their environment variables.

### Removed

- Removed the unused Bedrock feature and SDK. Configurations that specify
  `bedrock` or `titan` now fail with an unknown embedder kind error (#352).
- Removed the inert `canonization_min_peer_count` option. Delete it from
  configurations that still set it (#352).

### Fixed

- An HTTP erase conflict explains that the live lease can still belong to
  the same serve after it detaches the session (#314).
- A stale background flush wakes serve as soon as it fences the writer
  (#303).
- Dependency-question classification and subject matching use the same
  Unicode normalization for marker boundaries (#306).
- Updated the shipped MCP, SQLite, TLS, and Candle dependencies to address
  RustSec advisories. A scheduled scan now checks every release profile
  and runs on dependency changes (#352).
- Elasticsearch recall repairs keep the newest writer's mirror version and
  rebuild from the snapshot used to check the sync marker. Large flushes send
  vector changes in bounded bulk requests (#321).
- PostgreSQL now accepts canonical keys beyond the B-tree text size limit
  (#323).
- MCP errors for control characters in an `agent_id` now explain the
  single-line rule and show the offending code point (#338).
- A delayed lease-loss detach can only close the HTTP attachment that lost
  its lease. A replacement continues serving its requests (#312).
- The Elasticsearch mirror checks the durable writer lease before sending a
  bulk write and again before sending the sync marker. An already authorized
  request can still land after session erasure (#320).
- Closing a session reports an error after a background flush task panic and
  still attempts to flush surviving writes. A receipt whose intent was lost
  can return `restart_lost` after a restart (#318).
- Startup replay isolates a rejected write and reports `failed` after the
  store confirms its outcome. Later intents remain `pending_replay` and can
  apply on a later restart. Lambo refuses new writes during startup replay,
  while outcomes await confirmation, or when recovery requires a restart
  (#324).
- **A bind beyond loopback with no credential, and a misused
  `--ledger-heartbeat`, are refused before anything is built, with exit 2
  (#316).** `lambo serve --transport http --bind 0.0.0.0` with no token and
  no `[[serve.credential]]` passed `serve_preflight`, built the store and
  the embedder, and was then refused with exit 1, while `lambo serve-web`
  refused the same bind with exit 2, also after the build. Both now refuse
  it before any backend is built, with exit 2, the code of every other
  credential refusal. `--ledger-heartbeat` without `--ledger`, or `0`, is
  refused the same way, before `lambo.toml` is read (it was exit 1 after
  the build). `lambo::mcp::serve` and `serve_web::run` keep their own
  checks for library callers, and the pure checks are public:
  `lambo::mcp::check_bind`, `lambo::mcp::check_ledger` and
  `serve_web::plan_bind`. Modelled first in
  `formal/LamboProofs/Resolve/Serve.lean` (`preflight_ok_start_allowed`,
  `exposed_bind_refused_before_build`,
  `heartbeat_without_ledger_refused_before_build`; the two theorems that
  described the old order are deleted).
- **A close no longer answers `intent_durable` for a write whose intent a
  dead letter dropped (#345).** A background flush the store refuses with a
  constraint violation (or a value it cannot hold) drops its whole batch
  while the session goes on, and that batch can hold the intent of a write
  still held or queued. The close then found nothing left to flush and
  answered that write `intent_durable`, though the next serve had nothing
  to replay. The flush now notes the receipt ids of the intents in every
  batch it dead-letters, and the close answers those writes
  `close_unflushed` (ledger reason `intent_dead_lettered`), whatever its
  final flush does; a retried close no longer upgrades them. The rule is
  exact for a close whose final flush completes: it answers
  `intent_durable` exactly when the write's intent reached the store. A
  close whose final flush does not complete still answers every set-aside
  write `close_unflushed`, as before. `close_unflushed`'s description now says the close
  could not confirm the write was saved, since an incomplete final flush is
  no longer its only cause. Modelled first in
  `formal/LamboProofs/Drain.lean` (`closeW_vouches_dead_lettered`, the
  defect; `closeD_durable_iff`, `closeD_retryD`, `shutdown_no_silent_lossD`,
  the fix).
- **A lookup timeout that follows a successful write no longer counts
  toward the run of slow lookups (#346).** The in-session streak of lookup
  timeouts reset in a write's settle block, after its commit, so another
  agent's timeout landing between the two counted as part of the old run
  and could be held instead of settled `failed`. The streak now resets
  inside the write's commit, under the same graph lock hold, which is the
  documented rule: three timeouts in a row with nothing applied between.
  Modelled first in `Drain.lean` (`streak_old_counts_across_commit` and
  `streak_okArm_counts_across_commit`, the defect at the settle and at the
  worker's `Ok` arm; `streakNew_eq_runSince`, `heldNew_iff`, the fix).

## 0.15.0 (2026-11-22)

### Highlights

- **An embedder outage no longer reorders an agent's writes (#295).** In
  session, a write that meets an outage is held and answers `pending_replay`
  instead of `failed`; the agent's later writes wait behind it, and the
  worker retries the oldest on a backoff (1 s, doubling, at most 30 s)
  without needing a new write. Writes still held at close answer
  `intent_durable`, and the next serve replays them in admission order.
- **Sessions holding a mixed `parent_of`/citation cycle load (#325).** A
  child citing its own parent was accepted at write time, after which every
  load of the session failed with "Causal/Dependency/Hierarchical cycle
  detected". Such sessions now load with no data change.
- **Store-wide session discovery in `lambo serve-web` (#276).** Opt in with
  `--discover-sessions` or `[web] discover_sessions = true`: callers whose
  scope already covers every served session also read every live session in
  the store, including ones created after startup.
- **Canary drift repair (#296).** `lambo re-embed --rewrite-same-contract`
  rewrites a drifted session's text vectors in place under its contract.
- **Lease and flush fixes (#293, #301).** A writer that lost its lease is
  fenced even when its own heartbeat re-takes it, and a store error no retry
  can fix is no longer retried every 10 s.
- **The Lean models are checked against the Rust (#291, developer-facing).**
  A model drift check, pinned constants, property tests and a differential
  oracle; the oracle found the zero-score tie fixed in #328.

### Upgrading from 0.14.0

No re-embedding is needed, and no table or column is added.

- Run `lambo provision` on each store. Its re-key marker changed, so the
  first run scans the store once and re-keys any concept whose canonical key
  held an empty stem (from a standalone `''s` token) (#301). A durable name
  with such a key now stops its session from opening, and the error names
  the row; the #301 entry below gives the SQL to find and remove it.
- A write that meets an in-session embedder outage answers `pending_replay`,
  not `failed` (#295). `failed` now means this server wrote nothing and will
  not try again. `write_queue_failed` no longer counts embedder outages,
  `write_queue_outstanding` counts held writes until they settle, and
  `write_queue_replay_blocked` reads `embedder` or `other` instead of `null`
  while intents stay owed.
- On `lambo serve` and `lambo serve-web`, a token that starts with `-` is
  passed as `--auth-token=-abc`; the space form is refused, as in 0.14.0
  (#315). From the flag on, a rejected argument now prints as `<redacted>`,
  and `serve-web` no longer quotes a malformed token. The exit code is still
  `2`.
- Sessions 0.14.0 could not load because of a mixed `parent_of`/citation
  cycle now load, and `lambo canon alias-preview` and
  `lambo names migrate --map` (preview and apply) move a citation that closes
  such a cycle instead of refusing it (#325).
- Ranking: zero-score ties under RRF and the default max fusion fall to the
  tie-break (canonical key, then id) instead of the zero's sign (#328); an
  exact durable-name match keeps its BM25 when that is above 1.0 (#288); a
  dependency-question phrase routes to traversal only as whole words (#299).
  Solo canonization dates a dependence by the turn that wrote it, so some
  Solo Candidates and Venerables can lose score (#300).
- `lambo re-embed`: a full re-embed refuses to replace a canary pin the live
  embedder does not reproduce unless `--repin-canary` is given, and
  `--missing-only` runs the canary, refusing on a drift under
  `canary = "verify"` (#296). `--missing-only` on a session with no
  embedding contract is refused before it embeds anything (#322).
- A store error no retry can fix (an undefined table, a missing privilege)
  degrades the session to `durability = "none"` at once and `close` returns
  an error; a value the store rejects is dead-lettered (#301).
- `[web] discover_sessions` is off by default, so existing configs serve
  exactly their allowlist. A 0.14.0 binary refuses a file that sets it
  (unknown key), so leave it out if you might roll back.
- Library API: `StoreError` gains `Permanent` and `DropReason` gains
  `HeldLane`, so an exhaustive `match` outside the crate must handle them;
  `StoreError::Constraint` now also covers values the store rejects.

### Changes

- Recall: under RRF fusion (`[fusion] kind = "rrf"`), candidates whose
  fused score is zero are now ordered by the tie-break (canonical key, then
  id) like every other tie (#328). A candidate whose only leg score was
  non-finite earns no rank and fused to `-0.0` (an empty `f64` sum), while
  one ranked only in a leg of weight zero fused to `+0.0`, and the sort put
  every `+0.0` first: with a zero leg weight configured, a keyed concept
  could sort after keyless ones. The fused sum now starts at `+0.0`, and a
  `-0.0` leg score ranks with `+0.0` by the tie-break. The same held under
  the default max fusion: a candidate whose best leg score was `-0.0`
  sorted after one at `+0.0` whatever their keys; every fused value is now
  normalised so a zero is `+0.0`. Found by the #291
  differential oracle; `Fusion.lean` already ordered them this way.
- Load: a session holding a cycle that mixes `parent_of` with citations or
  action edges now loads (#325). The write-time checks refuse a cycle in
  `Causal`/`Dependency` (`record_action`, `depends_on`) and, separately, a
  cycle in the `parent_of` hierarchy, but the load check refused a cycle
  through any mix of the three. A child citing its own parent
  (`depends_on: [P]` with `parent_of: [(P, C)]`, in one call or two) was
  written and flushed, and every later load of the session (a restart,
  `lambo names assign`, canon dry-run, the names migration) failed with
  "Causal/Dependency/Hierarchical cycle detected" until the database was
  edited by hand. The load check now checks the same two conditions as the
  write checks (spec §5.7), so a session already written this way loads
  with no data change; a cycle within either condition is still refused.
  `lambo canon alias-preview`, which refused to move a citation that
  would close such a mixed cycle, now moves it like any other, and
  `lambo names migrate --map ...` (preview and apply), which refused the
  whole upgrade with "alias repair would create a cycle" for such a
  citation, now accepts it. Both still refuse a move that would close a
  `Causal`/`Dependency` cycle. Modelled first in
  `formal/LamboProofs/Cite.lean` (`written_loadOk`,
  `union_check_rejects_written`, `redirect_preserves`).
- Formal models: `formal/models.toml` maps each Lean model in
  `formal/LamboProofs/` to the Rust files and items it models and a
  `read_digest`, a fingerprint of that Rust as it was when the model was last
  read (comments and `#[cfg(test)]` code blanked, whitespace collapsed outside
  string and char literals, literals kept verbatim), and
  `scripts/formal/check-model-drift.py` flags a model whose Rust no longer
  matches it (#291). The warning stays until the model is re-read and bumped
  with `--bump <Model>`; editing the model file alone does not clear it, and
  since the ref list is part of the fingerprint, dropping or narrowing a ref
  is drift too. The check needs no git history, so it holds across squash and
  rebase merges and in shallow clones. An optional `read_against` commit
  narrows the report to the refs that changed, at their changed lines, only
  when it is in the clone and the refs there fingerprint to `read_digest`;
  otherwise every ref of the model is listed. Digests are written
  `v<N>:sha256:<hex>`, N the digest scheme: after a change to the
  normalisation the check fails once with "digest scheme changed" until
  `--bump-all` is run. Drift is a warning, not a failure (`--strict` makes it
  one); a broken manifest (a model with no entry, a listed path or item that
  no longer exists, a malformed `read_digest` or one of another scheme)
  fails. `formal/README.md` says how to clear the warning.
- Property tests (#291): proptest (dev-dependency only) checks the Rust
  against the Lean theorems with generated inputs, each oracle written from
  the Lean definition rather than from the code under test: graph expansion
  (`Expand`), the member and tie-break orders (`Order`), forced members and
  the #181 selection (`TopK`), context fitting (`Fit`), the lease fence
  (`Lease`), the citation cycle check (`Cite`), one canonization cycle
  replayed against Lean `cycle` (`Canon`), canonical keys (`Canonical`) and
  candle's length chunks (`BatchQueue`). `rank_members` now sorts by a named
  `rank_cmp`, unchanged, so the order laws run on the real comparator.
  Cases default to 256 (`PROPTEST_CASES` overrides) and no regression files
  are written.
- Formal models: a differential oracle (#291). `lake exe oracle`
  (`formal/OracleExport/`) evaluates the Lean definitions over a fixed set of
  generated inputs and writes inputs and outputs to `formal/oracle/*.json`;
  `src/formal_oracle_tests.rs` replays every input through the real Rust and
  asserts the Lean output, so nothing in the comparison is transcribed from
  the model by hand. Covered: `Order` (`rank_cmp`, `rank_members`,
  `tie_break_by_key`), `Fit` (`fit_blocks`), `Canonical` (`canonical_key`,
  `unfiltered_canonical_key`, `name_key`), `TopK` (`emitted`, with and
  without the #181 selection), `Expand` (`expand`), `BatchQueue`
  (`length_chunks`, with `embed-candle`), `Score` (`score`,
  `bonus_and_modifier`, within `1e-9` of the exact model), `Fusion` (RRF in
  `rank`) and `Canon` (the transition gate and stage predicates). Where a
  model leaves Rust logic abstract (the stemmer, `tie_form`, the redundancy
  signals, graph adjacency), the inputs are restricted to where it is
  trivial and the test checks that first. `scripts/formal/check-oracle.sh`
  regenerates the vectors and fails if the committed ones are stale; a
  change under `formal/oracle/` runs the Rust CI. The oracle found that RRF
  ordered two candidates whose exact value is zero by the sign of the zero
  instead of by the tie-break (#328, fixed below). Test-only
  `formal_oracle` modules expose the private functions.
- Formal models: the constants the Lean models in `formal/LamboProofs/`
  hard-code are now pinned to the Rust (#291). `src/formal_constants_tests.rs`
  has one test per model that asserts each threshold, weight, bound and
  default the model copies (Stage 1 to 3 thresholds, score weights and bonus
  bounds, the write-queue and receipt caps, the RRF defaults, the backoff
  ladder, the serve's retry and grace constants, the coalescer's batch
  constants and others), with fixed-point values asserted at the model's
  scale. Each test reads its model's source, comments dropped, and compares
  the Rust against the value the model states: a scalar is parsed from its
  one declaration and must be a bare literal, a formula is matched as a
  shape whose literals are read out, and a table over an enum is evaluated
  per constructor. Each value is written once, in the model, so changing a
  constant on either side fails the test and names the Lean definition (a
  `Bool` guard's operators, outside its values, are still a second copy in
  the test); a
  change under `formal/LamboProofs/` now starts the Rust CI. A new Rust
  variant does not compile until its Lean constructor is named, and a new
  Lean constructor fails the test. Private constants are read through
  test-only `formal_pins` aliases; no production visibility changed.
  `Registry.lean`'s witness `cfgEx` mixes fixed constants with example
  settings (a 60 s `idle_detach`, `max_attached = 2` and the `cap` it
  gives); its doc now says which are which, and the test builds the settings
  as a `ServeConfig` and checks `ServeConfig::validate` accepts them.
- Recall tier: a flush that changes a session's embedding contract is now
  re-indexed from the store instead of mirrored (#319). `lambo re-embed`
  into another model drains every rewritten concept before the trailing
  `SetEmbedding`, and the mirror projected those vectors into the **old**
  contract's index, wrote nothing to the new one, advanced the sync marker
  and stayed in sync: vector recall under the new contract silently found
  nothing until `lambo recall-index backfill`. The `--allow-embedding-mismatch`
  relabel (a lone `SetEmbedding` over kept vectors) left the new index empty
  the same way. Now a batch that moves an existing contract, or stamps one
  after an upsert that carries a vector, writes nothing to the index: the
  session goes stale (not counted as a mirror failure), its reads fall back
  to the store, and the writer asks for a repair from the durable snapshot,
  which indexes every vector under the new contract and sweeps the old
  contract's documents. The repair starts right away unless a recent failed
  repair is still backing off, in which case it runs once the backoff ends.
  If the command releases the lease before the repair finishes, the next
  writer's load finishes it. Batches without a contract
  change, and first stamps that come before the concepts (every derive), are
  mirrored as before. Modelled first in `formal/LamboProofs/Tiered.lean`
  (`mirror_switch_writes_nothing`, `write_agrees`,
  `reembed_migration_repaired`).
- Flush loop: a store error that no retry can fix and that is not a
  constraint violation is no longer retried (#301). Both SQL adapters
  mapped it to a retryable backend error, so the batch was retried, kept,
  and resent every 10 s until the backlog passed `backend_log_max`, against
  the classification's own "everything else is permanent". Such errors now
  split by scope:
  - An error about the store itself, such as an undefined table (SQLSTATE
    class `42`, SQLite "no such table") or a missing privilege, is the new
    `StoreError::Permanent`: the flush loop does not retry it, the session
    degrades to `durability = "none"` at once, and `close` returns an error.
  - An error about a value the batch holds (SQLSTATE classes `21`, `22`,
    `44` and `54000`; `SQLITE_TOOBIG`, `SQLITE_MISMATCH`), such as a
    character the encoding cannot hold, is reported as
    `StoreError::Constraint` and dead-lettered like a constraint violation:
    the batch is dropped and counted in `dead_lettered`, and the session
    goes on. `StoreError::Constraint`'s message now reads "constraint
    violated or value rejected".

  The permanent codes are an explicit list per adapter
  (`src/store/error.rs`); connection failures, timeouts, serialization
  conflicts, `SQLITE_BUSY` / `SQLITE_LOCKED`, `0A000` (Postgres also returns
  it for a cached plan that clears on reconnect), errors without a code and
  any code not on the list stay retryable as before. The Postgres /
  CockroachDB transaction replay no longer replays a permanent error. A
  server's background attach still retries a permanent store error, as it
  did the backend error it used to be, so a pinned session recovers once
  the operator fixes the store (a migration, a `GRANT`) without a restart.
  An attach that hits a value rejection, now a constraint error, marks the
  pinned session failed instead of retrying it. A rejected value's statement
  and the driver's message are logged at warn (`StoreValueRejected`) when it
  is mapped, since the dead letter keeps only its code.
  The adapters now tell SQLite and Postgres codes apart by the driver's
  error type, so a numeric SQLSTATE whose low byte matches a SQLite code
  (`42501` and `22021` read as `SQLITE_BUSY`) is no longer misread.
  `docs/reference/api.mdx` describes the new paths under
  `backend_flush_retries` and `backend_log_max`, and
  `docs/reference/mcp.mdx` what `dead_lettered` now counts.
  **Breaking (library API):** `StoreError` has a new variant, `Permanent`,
  so an exhaustive `match` on `StoreError` outside this crate no longer
  compiles until it handles it. `StoreError::Constraint` is wider: a caller
  that treats it as a key collision now also gets the codes of SQLSTATE
  classes `21`, `22` and `44` and `54000`, and `SQLITE_TOOBIG` and
  `SQLITE_MISMATCH`.
- `lambo re-embed` on a session with no embedding contract (for example one
  written before contracts existed, which the load tells you to re-embed) now keeps
  the vectors it writes (#322). The batch wrote the new vectors and then
  stamped the contract, and every store treats a first stamp as the legacy
  upgrade that nulls all of the session's vectors in the same transaction,
  so the session ended under the live contract with no vector while the
  command reported full coverage. On such a session the contract is now
  stamped first, then the vectors are written; a session that already has a
  contract is re-embedded exactly as before. `lambo re-embed --missing-only`
  on a session with no contract is now refused before it embeds anything,
  naming the full re-embed (it was refused only after embedding every
  concept). The load warning and `docs/reference/cli.mdx` now say what to
  run: the full re-embed while no writer has attached since, and
  `--missing-only` once one has, since a writer attach records the live
  contract.
- Flush loop: the lease read behind the erased check that follows a failed
  flush, and the flush-stats row write, now run under the same 30 s timeout
  and panic containment as a flush attempt (#301). A store adapter that
  panicked in either killed the flush task with the batch it held:
  `degraded` stayed false, nothing was counted, and `close` logged the join
  error and returned `Ok` over the lost batch. One that never returned kept
  the flush loop from serving `close`'s stop, so `close` never returned. A
  lease read that panics or times out now counts as a read that failed (the
  session is not erased), so the batch is retained as after any failed flush;
  a stats write that panics or times out is logged and ignored, as a failed
  one was.
- Security: `lambo serve-web --auth-token` no longer prints a malformed
  token (#315). The flag was parsed through `AuthToken`'s `FromStr`, so
  clap's error quoted the refused value (`invalid value 'NOTASECRET-probe '
  for '--auth-token <TOKEN>': ...`), and a token with a stray trailing space
  reached stderr and any log capturing it. The refusal is now built the way
  `lambo serve`'s is: it names the flag and the rule the token broke, says
  the value is not shown, and still exits `2` at parse time, before
  `lambo.toml` is read. `docs/reference/cli.mdx` already promised this.
  `formal/LamboProofs/Resolve.lean` models the fix
  (`serveWebFlagRefusalFixed`, and `render_noninterference` now covers this
  path).
  On `lambo serve` and `lambo serve-web`, clap's "unexpected argument"
  error could also print a token: one starting with `-` was taken for a
  flag (`--auth-token --abc` printed `'--abc'`, `-abc` printed `'-a'`), and
  the rest of an unquoted token with a space was printed whole. From
  `--auth-token` on, an argument the command does not accept, an invalid
  value of a flag it accepts (`--port <it>`) and an unrecognized subcommand
  are now shown as `<redacted>`, with a tip to check the arguments and quote
  the token; the usage line, where clap prints one, is replaced by the
  command's plain usage. The exit code is still `2`.
  An unexpected argument before the flag, a missing value ("a value is
  required") and a misplaced `--auth-token` itself are shown as before. A
  flag right after `--auth-token ` is still refused, never taken as the
  token; a token that starts with `-` is given as `--auth-token=-abc`.
  `Resolve.lean` models this path (`quotedRender`, `authFlagValue`).

- Embedding canary drift repair (#296). On a drift the refusal told the
  operator to run `lambo re-embed`, which refuses a session already under the
  live contract, the only state a drift is detected in. `lambo re-embed
  --rewrite-same-contract` now rewrites every text vector of such a session
  in place and keeps the contract; it is refused on a session under another
  contract or with no vector, and checks the lease, widths and image vectors
  as a migration does. A plain `lambo re-embed` on a same-contract session is
  still refused, now before embedding anything and naming the two modes. The
  drift refusal and `docs/reference/config.mdx` name the new flag, and
  `docs/reference/cli.mdx` gains *Repairing a canary drift*.
  `lambo re-embed --missing-only` now runs the embedder canary like any
  writer attach: under `canary = "verify"` a drift refuses it before it
  writes (it used to backfill vectors from the drifted embedder). A full
  re-embed now reads the store's canary pin for the live contract before it
  writes and refuses to replace a pin the live embedder does not reproduce
  (a drift, or a check that could not run) unless `--repin-canary` is given,
  because the store's other sessions under that contract rest on it; the
  re-pin used to be silent, and its warning keyed on a condition no
  successful rewrite met. With the opt-in the output says those sessions are
  no longer flagged. A check that could not run (the embedder errored, timed
  out, or answered the wrong width) is refused with advice to retry once the
  embedder answers; `--repin-canary` there is only for a pin known to be from
  another build. `--repin-canary` under `canary = "off"`, which neither
  checks nor pins, is a usage error rather than silently ignored. If the
  re-pin fails after the rewrite is durable, the output names the recovery
  (`lambo re-embed --rewrite-same-contract --repin-canary` on that session),
  which `docs/reference/cli.mdx` also documents for a process that stops
  between the two. A drift refusal reached through `--missing-only` now
  advises the in-place rewrite instead of `--allow-embedding-mismatch`, which
  re-embed refuses. The `--allow-embedding-mismatch` WARN ("relabeled the
  session's existing vectors") is now logged after the relabel succeeds,
  never ahead of a cross-kind relabel that refuses.
  `formal/LamboProofs/Contract.lean` models the fix (`reembedCmdFixed`).

- Solo canonization: a dependence is now dated by the turn that wrote it, in
  both of the Solo score's time terms (#300). The recurrence term
  (`supporting_interaction_times`) dated a `Dependency` edge by its source
  concept's origin interaction, and the dependents term credited every
  dependence edge to its dependent's origin, so a dependence written later
  by an older concept was invisible: `record_action` reuses an existing
  action node, and a day-5 repeat of an action first recorded on day 0,
  adding `depends_on` Y, added no session to Y and, when Y came from the
  day-0 turn too, no dependent either. The recurrence term now reads the
  edge's own about-time (`Edge::about_time`, stamped from the writing turn),
  and the dependents term (`canon::solo_dependent_interactions` and
  `solo_dependent_interaction_counts`, read by `SoloScorer` and Solo's
  inspect breakdown) credits the interaction flushed at the edge's
  `created_at`, falling back to the dependent's origin when no single
  interaction was. The own-origin exclusion now asks whether the pillar's
  own turn wrote the dependence. Where every dependence was written in its
  dependent's origin turn (a fresh action or concept, the usual case)
  nothing changes. Scores can also drop: a dependence written in the
  concept's own turn from an older concept (a repeated action whose
  `depends_on` creates the concept) no longer counts as a dependent and its
  support moves to the writing day, so existing Solo Candidates and
  Venerables can lose score. Re-sending an identical dependence reinforces
  the edge and keeps its date, so it still adds nothing. Swarm's Stage 1
  count and Stage 2's span keep crediting the dependent's origin,
  unchanged, so a concept can now become a Solo Candidate on writer-dated
  evidence that Stage 2 does not count toward Venerable. The evaluator
  resolves writers once per graph epoch and lends them to the policy
  (`PromotionScorer::candidates_with` / `admits_hop_with`, `canon::Writers`),
  so a cycle does not rebuild them per concept, and only for a policy whose
  `PromotionScorer::reads_writers` is true (Solo): a Swarm cycle with
  supersession off resolves none, as before. The dry run resolves them at
  most once per survey.
  `formal/LamboProofs/Policy.lean` models the fix
  (`reused_action_dependency_is_dated_by_its_writer`).
- Replacement candidates: a concept the store's vector hits list more than
  once is now listed at its highest cosine, not at its first occurrence's
  (#302). `select` documented its hits as taken "in any order" and its
  candidates as "ranked by cosine", but the first occurrence decided the
  cosine and so the rank. Latent: no current vector source returns a
  duplicate id. `formal/LamboProofs/Supersession.lean` models the fix
  (`selectF`) and proves the list does not depend on the order or repetition
  of the hits (`selectF_order_independent`).
- Canonical keys: an empty stem no longer reaches a key (#301, item 1). The
  Snowball English stemmer stems a standalone `''s` (or `''s'`) token to the
  empty string, and the tokenizer kept it, so `''s-lease` keyed as
  `" leas"` (a leading space, and a different concept from `lease`) and the
  name `''s ''s` keyed as `" "` and was accepted. `normalize_tokens` now
  drops empty stems, so a key never has a leading, trailing or doubled
  space: `''s-lease` keys as `leas`, and an input whose stems are all empty
  keys as the empty key, which names, `derive` and `record_action` already
  refuse. Only keys containing an empty stem change; every other key, and
  the keyword index's terms for text without one, are unchanged.
  `formal/LamboProofs/Canonical.lean` models the fix (`keyF`, `keyF_tidy`,
  `keyF_eq_key`, `issue301_fixed`).

  Stored data written before this change:

  * **Concepts.** `lambo provision` re-keys a stored concept whose key held
    an empty stem, and now also recognises keys written between #148 and
    this change (identifier unstemmed, empty stem kept). The re-key marker
    in `store_meta` changed, so the next plain `lambo provision` scans each
    store once (`--rekey` forces it as before). A concept whose current key
    would be empty (text of only stopwords and `''s` tokens, stored as
    `" "`) keeps its old key and is listed in the provision line ("kept
    their old key because the current rule gives them an empty key"): the
    re-key never writes an empty key. Like a collision, such a row keeps
    the marker from being recorded, so every provision scans and reports it
    again until the concept is removed with the API's `retract`, given its
    full id (the provision line lists the ids; a write of the same text
    derives the empty key and is refused, so it cannot be rewritten). A concept is
    also never re-keyed onto the key of a durable name bound to another
    concept, which would stop the session loading: it keeps its old key and
    is reported as a collision.
  * **Durable names.** A stored name whose key held an empty stem makes the
    whole session fail to open (every command that loads it, `lambo names`
    included), by design: the name no longer passes the load-time name
    check. The error names the row, for example
    `invariant violated: concept name "''s-lease" of session dogfood (bound
    to <node id>) has key " leas", but the current rule derives "leas"`, or,
    for a name whose stems are all empty, `... concept name "''s ''s" of
    session dogfood (bound to <node id>) has key " ", but the current rule
    refuses the name: ...`. Find and
    remove the row with the session stopped (the same SQL on SQLite,
    Postgres and Cockroach; double each `'` inside a literal), then declare
    the name again if it is still wanted:

    ```sql
    -- Find: names whose stored key has a leading, trailing or doubled space.
    SELECT session_id, name, name_key, node_id FROM concept_names
     WHERE name_key LIKE ' %' OR name_key LIKE '% ' OR name_key LIKE '%  %';
    -- Remove one, by its primary key.
    DELETE FROM concept_names
     WHERE session_id = '<session>' AND name_key = '<stored key>' AND name = '<name>';
    ```

    Updating `name_key` to the current key instead keeps the binding only
    if no other name or concept in the session holds that key.

- Conflict detection: a re-send by another agent no longer drops an edge's
  original writer from the conflict agent set (#297). Re-sending an edge (the
  same source, target and type, through `record_action` or `lambo_derive`'s
  `depends_on`) reinforces the one edge and moves its `last_reinforced`, and
  `daemon::conflict` resolved the edge's writer only at that latest write,
  so the edge read as the re-sender's alone and a real conflict could vanish.
  An edge now contributes its writers at its first write (`created_at`, the
  instant contradiction dating already attributes at) and at its latest
  write. The window test, the named `writer` and `seconds_ago` still describe
  the latest write. Where no edge was re-sent nothing changes, and every
  conflict the old rule found still fires. The graph keeps only an edge's
  first and latest write, so a writer between them (re-sent over by a third
  write) is still not attributable. `formal/LamboProofs/Conflict.lean` models
  the fix (`conflictAtFixed`).
- Recall: a dependency-question phrase ("depends on", "dependents of",
  "what uses", "safe to delete", ...) now routes a query to graph traversal
  only where it stands as whole words (#299). The classifier was a substring
  test, so "the answer depends only on the score" (via "depends on"), "who
  are the independents of the senate" and "the team somewhat uses the old
  schema" were answered by traversal when the words after the phrase named a
  concept with dependents. The phrase now follows the word rule subject names
  already follow (letters, digits, `_` and combining marks are word
  characters; a hyphen between word characters joins them), and anchor
  resolution measures a subject's distance only from those whole-word
  phrases. `formal/LamboProofs/Dispatch.lean` models the fixed classifier and
  proves that a phrase glued to a longer word never counts, that every phrase
  as whole words still does, and that the dispatch theorems hold for it.
- Daemon: a cycle no longer lets an entry it has stopped detecting evict a
  fresh hot-list warning (#298). `detect_into_hot_list` used to enforce the
  bound and the contradiction budget on every insert and drop undetected
  entries only afterwards, so on a full list an old entry of a higher tier
  (say a lapsed conflict) could push off a fresh high-risk, drift or stale
  hit and then be dropped itself, leaving the list below its bound and the
  hit without its warning line or force-inclusion until a later cycle. The
  detectors now insert inside a new crate-internal `HotList::sync_cycle`,
  which defers the sort, the bound and the budget while they run (inserts
  refresh or push through an index, so a cycle sorts the list once instead
  of once per hit), cuts the list to the cycle's condition set, then
  enforces both once (also when a detector panics). While the cycle's hits
  fit, the list now holds every one of them; when they do not, only they
  are evicted, the lowest-priority first (contradictions over the budget
  first, which may outrank a kept entry of another kind). Events are
  unchanged. `prime_offline` shares the path. `formal/LamboProofs/Hotlist.lean` models
  the fixed cycle (`cycleFixed`) and proves it keeps the invariant, keeps
  every fresh hit that fits (`cycleFixed_keeps_hits`,
  `cycleFixed_keys_eq_hits`), evicts only detected entries, ranked at or
  below every kept one except for contradictions over the budget
  (`cycleFixed_evicts_only_for_held`), and agrees with the old cycle
  whenever that one evicted nothing while inserting. That the two agree
  whenever no entry lapses, even with overflowing hits, is checked on
  examples only.

- Single-writer lease: a holder that lost its lease is now fenced even when
  its own heartbeat takes the lease back (#293). A refresh is an acquire, so
  after the documented operator takeover (or a takeover and release by another
  writer between two heartbeats) the wedged holder's next refresh could re-take
  the row at a new fencing token. The heartbeat ignored that token, so it never
  latched the fence, while every flush still presented the old token and was
  refused as stale, retained and re-sent every 10 seconds; the session kept
  accepting writes until it degraded, and other writers were refused the whole
  time. The heartbeat now latches the fence when a refresh comes back at a
  token other than the one the session holds, and stops refreshing, so the
  re-taken lease lapses at its TTL. It also stops after latching on a lease
  held by another writer, so a fenced handle can no longer re-take the lease
  once that writer releases it. The Elasticsearch recall tier no longer adopts
  a re-taken token as held, so a fenced handle's index repair stops at its
  next fence check. In the flush loop a `StaleWrite` is now
  terminal, as `StoreError::is_retryable` documents: it latches the fence and
  the pending batch is dropped as a fenced handle's is, never retained or
  re-sent. The loop also checks the fence after each drain and before each
  retry, so no flush is issued once the fence is latched (it was seen one pass
  late), and a stop that arrives after the fence drops the tail instead of
  handing it back for `close`'s final flush. A fenced loop no longer publishes
  its flush-stats row. Because the fence can now latch while `close` stops the
  flush loop (a flush in flight comes back stale), `close` checks the fence
  again after joining the loop, and reports the lease-lost error, answers
  set-aside writes `close_unflushed` and keeps its hands off the lease,
  instead of returning `Ok` over the dropped batch. The lease-lost error now
  names every way the lease can be lost (expiry, a forced takeover, a flush
  refused as stale). `formal/LamboProofs/Flush.lean` and `Lease.lean` model
  the fixed heartbeat, loop and close and prove that after any takeover the
  fence latches at the next heartbeat, that no flush is issued after it
  latches, that a stale write is never re-sent, that the loop itself loses
  nothing silently, and that `close` returns `Ok` only when every batch that
  left the loop was committed or dead-lettered.
- Write queue: a lane whose worker panicked is no longer stranded. The
  panicked worker's finished handle stayed in the lane table, so admission
  saw a worker and spawned none, and every later write of that agent stayed
  `pending` for the rest of the serve. Admission now replaces a finished
  handle with a new worker and logs an error; the write that was running
  stays unsettled until the session closes (then `intent_durable`).
- Write queue, re-review of the #295 hold. Held writes could be stranded:
  they counted against admission while the only retry was the agent's next
  admitted write, so a lane (or the whole queue) full of held writes refused
  every write that could have retried them, and an agent waiting on its
  `pending_replay` receipt never wrote again. An agent's worker now stays
  alive while it has held writes and retries the oldest on a backoff timer:
  1 s after the failed attempt, doubling per failed attempt, at most 30 s
  (the embed budget). No new write is needed, and none starts a retry
  sooner, admitted or refused, so an agent resubmitting in a loop costs no
  extra embeds; a write that never embeds costs one attempt (itself up to
  30 s) per cycle of at most a minute. A refusal caused by held writes says
  they are retried in the background instead of telling the agent to wait on
  receipts; it is a new `DropReason::HeldLane` variant, which breaks code
  that matches `DropReason` exhaustively. Held writes now stay
  counted until each settles: their bytes against the payload cap (they used
  to leave it when taken off the queue), and the lane and queue counts during
  a retry (a retry used to take every held write out of the count). The
  worker takes one write at a time and checks the lease fence before each,
  so a lease lost during a retry runs no later held write. A lookup timeout
  in session follows the replay's rule: one settles its write `failed`, and
  only a run of three in a row (the store slow for everyone) holds it; the
  run counts first attempts only, so the held write's retry settles it
  `failed` if the lookup times out again, and a lookup that is slow every
  time for one input never holds a lane for the serve. A held write's
  `pending_replay` detail, and the refusals held writes cause, now say it may
  be held in this server, behind an embedder outage or a slow vector lookup,
  not only owed by an earlier one. Counters: an embedder outage no longer counts
  in `write_queue_failed`, and held writes count in `write_queue_outstanding`
  until they settle. A replay halted by a lost lease or a closing session
  with intents owed now reports `write_queue_replay_blocked = "other"`
  instead of `null`. Only a receipt id in another version of the format
  (`lwr<digits>.` other than `lwr1.`) is quarantined, and named once per row
  at each start; any other unparseable id is settled `failed`. To clear a
  quarantined row, serve the session with the build that wrote it, or delete
  the row (dropping that write): `DELETE FROM write_intents WHERE session_id
  = '<session>' AND receipt = '<receipt>';` in SQLite or Postgres.
  `formal/LamboProofs/Drain.lean` adds an event model with admission, the
  caps, retries and the fence, and proves that a retry of held writes needs
  no admission and is always available while writes are held (that it comes
  due is the timer, which the model does not cover), that the caps hold over
  held writes and their bytes and are never read by a retry, that nothing
  taken after the fence is applied, and that per-agent order holds from the
  session through the next serve.
- Write-queue replay, review follow-ups to #295. An agent the replay deferred
  at a transient embedder answer now gets one more attempt at the end of the
  pass, from its oldest owed intent, so a write that blinked once no longer
  waits for the next serve; one that fails both attempts still holds its
  agent's intents, in order, for the next serve (bounding a write that never
  embeds is an open question). A durable intent whose receipt id is in
  another format (an `lwrN.` prefix other than `lwr1`, as a newer build would
  write) is no longer settled `failed`, which could not be undone: it is
  quarantined, left owed and warned about at seeding and at replay, and its
  agent's later intents wait behind it. Only a malformed `lwr1.` id is still
  settled `failed`, and the seeding warning now says which of the two a row
  is (and nothing about settling a row already consumed).
  `write_queue_replay_blocked` is no longer `null` while a finished replay
  leaves intents owed: `embedder` when an agent was deferred at an outage,
  `other` when only quarantined intents hold others back.
  `formal/LamboProofs/Drain.lean` models the retry pass, the quarantine and
  the block reason, and proves the order still holds through both passes,
  that a retry the embedder answers leaves nothing owed, and that the block
  reason is never null while intents are owed.
- Write queue: an embedder outage in session no longer lets one agent's later
  write apply ahead of the write it left owed (#295, the in-session half). A
  write the worker reaches during an outage is now held: its intent stays
  owed, as before, and its receipt answers `pending_replay` instead of
  `failed`, since it may still apply in this serve. The agent's later writes
  are held behind it, also `pending_replay`, and the worker re-attempts the
  held writes, oldest first, before the agent's next write: once the embedder
  answers they apply in order (`applied`). Writes still held at close answer
  `intent_durable` and the next serve replays them in order. Other agents are
  not held. Held writes count against the lane and queue bounds at admission,
  and each failed re-attempt logs a warning naming the attempt count, so a
  write that never embeds is visible. `failed` now means this server wrote
  nothing and will not try again (part of #302; a lease loss is the one case
  where another server may still apply it). `formal/LamboProofs/Drain.lean`
  models the hold and proves each agent's writes of one process apply in
  admission order in session and across the next serve, whatever the embedder
  answers.
- Write-queue replay keeps one agent's writes in order and stops trusting the
  wall clock for it (#295). A transient embedder answer at replay (below the
  three-in-a-row threshold) used to leave that intent durable and go on to
  the next, which could be the same agent's later write, so a later serve
  applied the agent's writes out of order. Now it defers that agent for the
  rest of the serve: its later intents wait too, other agents' intents still
  apply, and the threshold still counts transients across them; the next
  serve replays the agent's writes in order. Within one process, intents now
  replay in `lane_seq` (admission) order even when its clock stepped back
  between two admissions: the adapters still load by (`issued_ms`,
  `lane_seq`), which decides how different processes' intents interleave, and
  the replay puts each process's own intents in `lane_seq` order within that
  (`writeq::replay::replay_order`; the rows carry no epoch column, so Postgres
  and SQLite share the one ordering). An intent whose receipt id does not
  parse is settled `failed` instead of being skipped on every serve and
  counted in `write_queue_replay_owed` forever, and the seeding warning now
  says so. (A write the in-session worker meets during an embedder outage is
  covered by the later #295 entry above: it is held and answers
  `pending_replay`.) `formal/LamboProofs/Drain.lean` models the fixed
  replay and proves that, across serves and whatever the embedder answers,
  each agent's writes of one process apply in admission order, with no clock
  assumption.
- Write-queue replay: a durable intent refused at replay because its input no
  longer fits the graph now settles `failed` and the replay goes on, as a
  cycle refusal already did and as the in-session worker does (#294). The
  refusals are a second derive of one `Observation`, a second `Hierarchical`
  parent for a child, and a `parent_of` pair whose ends resolve to one
  canonical key or one concept. Two such writes acked back to back both pass
  the ack; before, the second took the replay's stop arm (block reason
  `other`), so it and every intent behind it stayed `pending_replay` on every
  serve. They are marked by `StoreError::is_input_refusal` (a message prefix
  on `StoreError::Invariant`, like `is_cycle_refusal`, which it includes); any
  other `Invariant` still stops the replay. What a caller is told is unchanged
  (`store error`). `formal/LamboProofs/Drain.lean` models the fixed step and
  proves the replay settles every input refusal and still stops on every other
  non-transient error.
- Recall: an exact durable-name match now raises the named concept's
  phase-1 keyword score to at least 1.0 instead of overwriting it with 1.0
  (#288). BM25 is unnormalized and routinely above 1.0, so the overwrite could
  drop the concept the query named below a weaker lexical neighbour under max
  fusion. The per-hit keyword leg (`legs.keyword`, the ledger's per-hit
  `legs.bm25`) for the named concept is now the higher of its BM25 and 1.0,
  its BM25 read off the whole ranked search: a named concept whose hit ranks
  beyond phase 1's keyword over-fetch cap (`top_k` times 4) keeps its BM25
  too, where it used to get exactly 1.0, and no other node beyond the cap
  joins the leg. `top_legs.bm25`, `top_legs.exact_name_match` and
  `confidence` are unchanged. `formal/LamboProofs/Fusion.lean` models the
  step and proves that, under max fusion, the named concept's phase-1 fused
  score and its phase-1 rank can no longer fall, and that other nodes' leg
  scores are untouched (RRF fusion is not modelled).
- `lambo serve-web` gains opt-in store-wide session discovery (#276):
  `[web] discover_sessions = true` or `--discover-sessions` (default off, so
  existing configs serve exactly their allowlist). On, callers whose scope
  already covers every served session (the unauthenticated loopback window,
  `LAMBO_AUTH_TOKEN` / `--auth-token`, a `[[web.credential]]` `"*"`) also read
  every live session in the store at `/s/<session>/`, including sessions
  created after startup, without editing `lambo.toml` or restarting.
  Exact-name, `session_prefix` and inherited `[[serve.credential]]` scopes are
  unchanged. Each request probes existence and erasure before a lazy,
  `max_loaded_sessions`-bounded load, so erased (`lambo:erased`) and unknown
  sessions keep the uniform `404` (an erased startup session stays an empty
  page, as without discovery); names outside the addressed-id charset are
  skipped. On a loopback bind discovery also registers `GET /api/sessions`,
  which lists the store's sessions (from `GraphStore::store_health`) after the
  served ones; beyond loopback the listing still needs `list_sessions`. Every
  listing comes from a store read that began after the request arrived, so a
  discovered session erased before the request is never listed. The portal
  issues one read at a time (a read it gave up on after a timeout may still
  be running in the store), and requests that arrive during a read share the
  next one rather than reuse it (`formal/LamboProofs/Discovery.lean`).
- Durable display names now surface through layered recall, `lambo_inspect`,
  and MCP tool schemas (#285). Layered recall preserves `LayeredHit::names`
  across merged and single-session recalls, emits `names [...]` in rendered
  context headers scoped to the shown hit's session so deduplicated
  farther-tier copies never leak names across sessions, and exposes additive
  `structuredContent.hits[].names` (omitted when unnamed to preserve v0.5.0
  byte identity). `lambo_inspect` renders up to three durable display names in
  normalized-key order as `names: [...]` in text and additive
  `structuredContent.focus.names`, preserving unnamed output byte-identically
  and keeping CloudOps parsers compatible. MCP `get_info` instructions, tool
  schemas (`WireConcept.name`, durable-name `depends_on` / `against` /
  `InspectParams.focus` guidance, and tightened `agent_id` descriptions), and
  `docs/reference/mcp.mdx` (with its site mirror) are updated to match.
- `scripts/observability/_ledger.py` now tracks heartbeat restarts per session
  instead of globally across a shared multi-session ledger (#281, fixing #279).
  `session_key` extracts the top-level `session` string (or `None` for legacy
  session-less lines), `Ledger.restart_times_by_session()` tracks monotonic
  `uptime_secs` per session (ignoring non-integer and boolean values), and
  `Ledger.restart_times()` returns their chronologically sorted union.
  `scripts/observability/recall_first.py` groups each agent's calls by
  `(agent_id, session)` and splits work sessions on that session's restarts and
  idle gaps exceeding `--gap-minutes`, so interleaved heartbeats, restarts in
  another session, or legacy session-less heartbeats do not distort
  recall-first metrics. Its `--json` output keeps `restarts` and adds `session`
  on each work-session row, `restarts_by_session` for named sessions, and
  `restarts_unspecified_session` for legacy session-less restarts (preventing
  collision with a literal `"<unspecified>"` session name).

## 0.14.0 (2026-11-20)

- Live `lambo_inspect` results now include `structuredContent.focus.concept_type`
  and `focus.resolution` (#251). Clients can read the concept type and tell
  whether a durable name, UUID, short ID, exact text, or fuzzy match resolved
  the focus.
- `lambo serve` warns when disabling layer floor calibration makes an unset
  floor stricter than its calibrated value (#260). For Elastic Jina v3, the
  fallback of 0.50 exceeds the calibrated floor of 0.39 and can exclude hits
  the calibrated floor would admit.
- `lambo embed` prints query or document vectors and their configured
  embedding contract without opening a store (#258). It can frame a document
  with its origin or export one query vector per line as JSON Lines.
  `lambo recall --query-vector-as-text` replays text recall from an exported
  query vector and the original query text.
- Recall ledger lines include `concept_count` and `layer_concept_counts` (#257),
  so the existing best per-leg scores can be compared against the size of the
  session and layer graphs at recall time. The new fields are additive in
  ledger version 1.
- Hybrid writers warn at attach and in `lambo_stats` and ledger heartbeats
  when text concepts have been missing vectors for at least 60 seconds (#249).
  The warning gives the count, the oldest concept's age, and the
  `lambo re-embed --missing-only` repair command. `lambo stats --missing-vectors`
  lists missing text and image vectors in the durable session snapshot.
- `lambo stats --store` (with optional `--json`) reports a read-only,
  lease-free overview of every non-erased session in the store without
  constructing an embedder (#248): concept and edge counts, raw vector coverage
  across all concepts, canonization status counts, active writer lease holder
  and expiry (or `no writer`), and last-write time. Backed by
  `GraphStore::store_health` (`SessionHealth`, `CanonizationCounts`,
  `ActiveSessionLease`).
- MCP tool schemas now inline the `concept_type` enums on `lambo_derive` and
  `lambo_derive_image` instead of referencing `$defs`, `concept_type`
  deserialization errors list every accepted value for both invalid strings and
  non-string JSON types, `image.mime` deserialization errors list the accepted
  MIME types for non-string JSON types (while invalid strings continue to be
  refused by `surface::image::validate` with the accepted MIME types and
  without echoing caller input), and `docs/reference/mcp.mdx` documents the
  inlined lowercase enum values and refusal error messages (#250).
- Added `scripts/loadtest/ledger_drift.py` for offline recall-quality change
  detection over `lambo serve --ledger` files using an online Sleepy Jumper
  conformal exchangeability martingale with O(log n) randomized rank p-values,
  per-(session, contract, contract epoch, query class) conditioning using
  score-independent execution modes (`traversal`, `image`, `vector`,
  `exact_name`, `hybrid`, `keyword_only`, `vector_only`, `other`), separate
  `top_bm25` / `top_bm25_legacy` streams across the 0.13.0 scale change,
  operational-event correlation, and synthetic shift injection (#177).

## 0.13.0 (2026-11-19)

### Recall strength scores

- Every recall reports how strong its best match was (#256). `top_legs`
  (`bm25`, `vector_cosine`, `exact_name_match`) is the best score each
  first-phase search leg gave any concept of the session for the query,
  returned or not, and `null` for a leg that did not run. `bm25` is the
  index's own BM25, never the 1.0 a concept whose durable name is the query is
  ranked with; `exact_name_match` reports that match. `confidence` is a
  provisional combination, shipped as an object, `{"value", "basis",
  "provisional": true}`: basis `"noisy-or-v0"` when both legs reported under
  an embedding contract with a measured pairwise null median, basis
  `"keyword-only-v0"` (`bm25 / (bm25 + 5)`) when the keyword leg ran and the
  vector leg did not (no vector search, a failed embed or vector read, no
  embedded concept), and
  absent otherwise (both legs under an unmeasured contract, or under
  `calibration = "off"` for any contract but BGE-M3; no keyword leg; a recall
  by image or vector; a dependency question answered by traversal). Values of
  different bases are different quantities. Both are in `RecallResult`,
  `lambo_recall`'s `structuredContent`, `/api/recall`, the `--ledger` recall
  line, and one `recall scores:` line that `lambo recall` prints to standard
  error (standard output is unchanged). A layered recall reports the session's
  own values and each layer's under `layer_top_legs`. No hit, ranking or
  threshold changes. Neither number is a probability or comparable across
  embedding contracts or store sizes, and `confidence` may change or be
  removed without a deprecation cycle until #174 calibrates it. Each
  calibration row records the pairwise null median the two-leg basis uses
  (`ContractCalibration::null_median_cosine`). Rust callers building a
  `RecallResult` or `ContractCalibration` literal must add the new fields;
  the new `TopLegs`, `ProvisionalConfidence` and `LayerTopLegs` are
  `#[non_exhaustive]` and built by recall only.
- A dependency question whose traversal answer was predicted but declined
  because a write changed the graph in between (its anchor lost its last
  dependent, or was renamed or retired) used to fall through to a blended
  recall with no vector leg and no sign of it (#263). When the recall has a
  vector leg to run (the caller supplied a query embedding and the store
  searches vectors), it now runs the vector search it skipped, once, with no
  graph lock held, and answers from the graph as it is then: by traversal if
  another write gave the anchor dependents back, else by the blend with both
  legs, the same hits, ranking, `top_legs` and `confidence` as the same recall
  made after the write. Without a query embedding or vector search there is no
  vector leg to recover: the declined dispatch blends without one and runs
  no search, as any recall without a vector leg does. No query is
  embedded twice, and a recall whose dispatch fires, or that plans none, makes
  no extra search. If that search fails and the answer is the blend, it says
  so as any failed vector read does (`vector_degraded`, keyword-only); if a
  later write gave the anchor dependents back, the traversal answer reads no
  vector leg and carries no such note. The interim `vector_degraded` warnings
  that named a dispatch that "did not fire" are gone. A library recall with
  `top_k` 0 whose subject is one concept, at which the traversal has nothing
  to return, no longer plans a dependency-question dispatch: it is an ordinary
  recall at that `top_k` (`vector_cosine` `null`, `keyword-only-v0`, no hit
  but one kept past `top_k` for its conflict, hot or reservation warning),
  with no warning of its own (a failed vector read still says so, as at any
  `top_k`). An ambiguous subject (its best match ties between concepts in
  different repositories, or between a repository-scoped concept and an
  unscoped one, and the question does not name exactly one of their
  repositories) is still dispatched at `top_k` 0, as at any other: no hit,
  and the one warning that lists them and asks for the repository.
- Each built-in calibration row records the corpus size its recall constants
  were measured on (`ContractCalibration::measured_corpus_concepts`: 100, the
  #190 set), and the BGE-M3 reference records the 12-concept layer its 0.50
  floor was chosen on (#157). `lambo stats` now prints
  `calibration=calibrated (layer floor measured on N concepts)` for a
  calibrated contract, so a layer much larger than N can be spotted (#254).
  No constant, threshold or ranking changes. Rust callers building a
  `ContractCalibration` literal must add the new field.
- `scripts/loadtest/mcp_ab.py ab` retries a call the serve's rate limit refuses
  (HTTP 429), after `Retry-After` or with bounded backoff, instead of aborting
  the run. Only the successful attempt is timed, and the output's new
  `rate_limited_retries` field counts the retries per side.

## 0.12.0 (2026-11-16)

### Durable concept names

- Durable, normalized concept names bind to fixed IDs and work in citations,
  contradictions, inspection and recall. Named declarations and queued writes
  preserve identity across rollback, shutdown and restart replay.
  `Memory::declare_synonym` now requires an existing target; derive it first
  or declare its name on the initial derive.
- `lambo names assign` attaches names to existing concepts. `lambo names migrate`
  previews legacy-synonym upgrades and reviewed alias repairs; applying requires
  the reviewed source epoch and the session writer lease. Repairs preserve
  original citation times and archive old IDs and provenance for inspection.
- Existing SQL stores must run `lambo provision` for the two additional tables.
  No re-embedding is needed. Downgrading after names or repair is unsupported;
  restore the pre-upgrade backup to return to an older binary.
- Drain accepted writes, stop store writers and take a consistent backup before
  provisioning or applying repairs. Review exact bindings and alias-ID pairs
  before applying with the preview's `source_epoch`. See the
  [migration guide](https://nrynss.github.io/lambo/migration/) for the complete
  upgrade, verification and recovery procedure. Migration never guesses lost
  names or approves repairs from similarity alone.
- Rust callers using explicit struct literals must add `name: None` for
  unnamed `ConceptCitations` and preserve the new `GraphSnapshot.names` and
  `GraphSnapshot.retired_aliases` fields. Custom adapters and export/import
  tools must retain both names and retired history. Session splitting refuses
  snapshots containing them until identity remapping is supported.

### Fixed and documented

- The deterministic demo declares its complete fixed alias set while warming
  up GC. Recall now displays durable names, so stopping at a scheduler-dependent
  prefix could make otherwise identical runs produce different output.
- Adapter-free builds compile without unused store validators or test helpers.
  The `Memory` example creates a synonym target before naming it and verifies
  the durable binding without creating an alias Entity. Full CI includes
  doctests as well as the isolated feature configurations.
- Expanded the API, CLI and MCP references with durable-name examples, receipt
  handling and retired-ID inspection. Added the public migration guide and
  removed the hackathon submission page. API and migration reference/site
  copies now participate in the documentation mirror check.

## 0.11.0 (2026-11-11)

### Highlights

- **Read newly created prefix sessions without restarting the web reader
  (#241).** A web credential's explicit `session_prefix`, including an
  inherited prefix, can now read existing sessions created after
  `serve-web` starts. Exact names, `"*"` and opt-in session listing keep
  their startup allowlist boundaries.
- **Dynamic reads stay bounded and never create sessions.** Dynamic views
  use the existing TTL and loaded-view cap; their metadata and query
  caches are also capped and expire after five idle minutes on subsequent
  dynamic requests. Missing, erased and unauthorized dynamic ids return
  the same empty `404`, including after a cached read. Existing imported
  sessions can be read without first attaching a writer.

### Added

- `serve-web` credentials with an explicit `session_prefix` can read existing
  sessions created after the reader started (#241), including inherited prefix
  credentials. Missing, erased and unauthorized dynamic sessions return the same
  empty 404; the reader never creates a session. Exact names and `"*"` keep their
  startup allowlist scope, and opt-in session listing never expands a prefix.
  Dynamic session metadata and query caches share `max_loaded_sessions`' cap,
  expire after five idle minutes on subsequent dynamic requests, and return
  `503` with `Retry-After: 1` when every cached slot has an active request.

### Upgrading from 0.10.1

No `lambo provision` or re-embedding is needed: there is no schema or
embedding contract change, and no new configuration key.

- An existing explicit web `session_prefix` now also reaches existing
  sessions beyond the startup allowlist. Check that each configured or
  inherited prefix describes the sessions its credential should read.
  Exact names and `"*"` still require startup-served sessions, and
  `list_sessions` remains opt-in without expanding prefixes.
- Rolling back to 0.10.1 accepts the same configuration, but sessions
  outside its startup allowlist return `404` again. Add those names to
  the allowlist and restart that reader if they must remain reachable.
- Custom `GraphStore` adapters that support dynamic prefix reads must
  implement the new `session_readable` method. It is a read-only point
  probe: a durable session row or a non-erased lease establishes
  existence, and an erasure tombstone takes precedence. It must not
  create a session or load its graph. The default explicitly reports
  unsupported capability, so dynamic reads on an adapter that has not
  implemented it return `503`; reads of sessions served at startup are
  unchanged. All bundled adapters implement the probe.

## 0.10.1 (2026-11-10)

### Highlights

- **Elastic `.jina-embeddings-v3` contract calibrated (#237).** The exact
  contract — `kind = "elastic"`, `.jina-embeddings-v3` at 1024 dims with
  `send_input_type` on — now ships its measured row
  (`evidence/issue-237/`): recent-leg 0.13, layer floor 0.39, merge
  threshold 0.86. Neighbouring contracts (`;input_type=off`, another
  endpoint id or width) still warn as uncalibrated, and the
  suspected-supersession line stays unvalidated for every elastic
  contract.
- **Embedder timeouts are configurable, and transport failures name their
  cause (#236, #238).** `[embedder] connect_timeout_ms` (default 5000)
  and `timeout_ms` (default 60000) bound the `bge_m3`, `embeddinggemma2`
  and `elastic` HTTP calls, with `LAMBO_EMBED_CONNECT_TIMEOUT_MS` and
  `LAMBO_EMBED_TIMEOUT_MS` overriding them; a zero is refused naming the
  key. A failure before any answer, or one that cuts a body off mid-read,
  now says whether it timed out, the connection failed, or something else
  broke, with the underlying cause appended. Error variants are unchanged,
  and so is every retry and fallback. The `[recall]` tier renders its
  transport failures the same way.

### Upgrading from 0.10.0

You don't need to run `lambo provision`: there is no schema change. You
don't need to re-embed: the new timeouts carry no space information and
are not part of the embedding contract.
- Only the exact elastic contract above changes scoring: its future
  merges use 0.86, its unset layer floors resolve to 0.39, and its recent
  leg scores 0.13. Concepts already merged stay merged. Every other
  contract recalls exactly as before.
- The new `[embedder]` keys are optional and default to 0.10.0's
  behaviour. A 0.10.0 binary refuses a file that names them (unknown
  keys), so keep it off new files if you might roll back.

## 0.10.0 (2026-11-09)

### Highlights

- **Elastic embedder (#233).** `[embedder] kind = "elastic"` (feature
  `embed-elastic`, in released binaries) creates embeddings through the
  Elasticsearch Inference API: `url` is the cluster, `model` the
  inference endpoint id (both required; `GET /_inference/_all` lists
  them, such as `.jina-embeddings-v3`), and `api_key_env` sends
  `Authorization: ApiKey` over https or loopback http. Documents go with
  `input_type: INGEST`, queries with `SEARCH`; an endpoint that refuses
  the field fails with a hint to set `send_input_type = false`, never a
  silent retry. The contract is kind `elastic` with the endpoint id as
  model. There is no calibration row, and `canary = "verify"` is
  recommended because Elastic can change the model behind a stable id.
  There is no fallback for an outage: under `hybrid` the write answers
  `failed` but keeps its durable intent, and the next serve re-attempts
  it (`pending_replay`, then `applied_after_restart`), so agents should
  recall before re-deriving. Using Elastic for both `[recall]` and the
  embedder puts both of recall's vector dependencies on one service;
  either works without the other.
- **The `[recall]` tier keeps its API key off the wire in clear text.**
  With `api_key` set, `recall.url` must be https or plain http to a
  loopback host, redirects are no longer followed (a 3xx is an error that
  does not name its target), and an echoed key is scrubbed from error
  reasons as `(token not shown)`.
- **A success response cut off mid-body is an outage, and an oversized
  one is refused.** For the `elastic`, `bge_m3` and `embeddinggemma2`
  embedders, a body cut by a reset or a stall past the request timeout
  now keeps the write's durable intent instead of failing it for good,
  and a body past 64 bytes a dimension (at least 4 MiB) is refused
  unread. The `[recall]` tier reads at most 32 MiB of any response (more
  only for a kNN search whose neighbours need it).

### Fixed

- **A `bge_m3` or `embeddinggemma2` write cut off mid-response now keeps
  its durable intent, and an oversized response is refused.** A success
  response whose body the connection cut off (a reset, or a stall past the
  request timeout, which covers the body) failed the write for good; it
  now counts as an outage, so under `hybrid` the next serve re-attempts
  it. The success body was read whole however long it was; past 64 bytes
  a dimension (at least 4 MiB) it is now refused without being read
  further or quoted.
- **The `[recall]` tier no longer sends its API key in clear text or to a
  redirect target.** With `api_key` set, `recall.url` must now be https,
  or plain http to a loopback host (`localhost`, `127.0.0.0/8`, `::1`),
  the rule the hosted embedders already follow; plain http to any other
  host is refused at startup, naming the host and scheme, never the key.
  The tier also no longer follows redirects: a 3xx is an error that does
  not show the redirect target, so the key is never resent elsewhere. A
  loopback http client with a key ignores the proxy environment. An http
  URL without a key is unchanged. A deployment that sent a key over plain
  http to a remote cluster must switch `recall.url` to https.
- **The `[recall]` tier no longer quotes an echoed API key in its errors.**
  It quoted Elasticsearch's `error.type` and `error.reason` (and a bulk
  item's error) verbatim, so a cluster or proxy that echoed the key it
  refused put the key in logs and MCP receipts. With `api_key` set, every
  detectable echo (raw, JSON-escaped, percent-encoded, or a run of 8 or
  more of its bytes) is now replaced with `(token not shown)`, the rule
  the hosted embedders already follow.
- **The `[recall]` tier no longer downloads a response of any size.**
  Every response body, error bodies included, was read whole, bounded
  only by the request timeout (300 seconds for maintenance calls), so a
  broken or hostile cluster or proxy could stream without end into
  memory. A body is now read up to 32 MiB, or for a kNN search what its
  neighbours can take if that is more (32 bytes a dimension and 32 KiB a
  neighbour); a longer one is an error that quotes neither the body nor
  the key, handled like any other failure of the index.

### Upgrading from 0.9.2

You don't need to run `lambo provision`: there is no schema change.
- **A `[recall]` tier with `api_key` over plain http to a remote host is
  refused at startup.** Switch `recall.url` to https. Loopback http and
  http without a key are unchanged.
- **A `[recall]` tier behind a redirect now errors.** Point `recall.url`
  at the final address.
- Recall ranking and every existing embedder's configuration are
  unchanged; `elastic` is a new, opt-in `[embedder] kind`.

## 0.9.2 (2026-11-04)

### Highlights

- **Inspect warns where recall warns.** `lambo_inspect`, `lambo inspect`
  and `/api/inspect` now carry the contradiction warning for a
  contradicted focus (same ruling and text as recall), plus the
  fuzzy-resolution note and the store-fault explanation line on the web
  endpoint. The portal renders warnings in the details panel and on the
  hero strip. Inspect ledger lines gain `warnings` and `contradicted`
  facts.
- **Release from a tested commit.** Releases require successful full CI for
  the exact tagged commit. Release builds no longer compile or run the
  binary parity tests again. CI shares the SQLite test/lint build, gives
  feature rows separate caches, cancels superseded PR runs, and avoids
  Rust builds for documentation-only changes.

### Upgrading from 0.9.1

You don't need to run `lambo provision`: there is no schema change.
Recall behavior and configuration are unchanged.

## 0.9.1 (2026-11-04)

### Highlights

- **Qwen recall fixed by fusion, not constants (#221, reopened).**
  0.9.0's calibration rows changed nothing on the reported case:
  phase 1 takes `max(keyword, recent, vector)`, so the keyword leg
  decided every fused value and `builtin`/`off` were identical. Qwen
  contracts now default to RRF at #173's existing defaults when
  `[fusion]` is unset and calibration is `builtin` — no new constants,
  BGE-M3/EG2 unchanged. Measured on the #190 set: dev nDCG
  0.7905→0.8521 (vocab-mismatch 0.446→0.699), held-out 0.8403→0.8685
  (0.672→0.802). The exact 8-concept session ranks the lesson 1st at
  both widths (was 2nd at 1.77 behind 2.92).
- **Inspect warns on a contradicted focus (#226).** `lambo_inspect`
  fills `warnings` and `lambo inspect` appends the line, by the same
  `contradiction_at` ruling and text recall renders. The web
  `/api/inspect` page is unchanged (tracked follow-up).

### Upgrading from 0.9.0

You don't need to run `lambo provision`: there is no schema change.
- **Qwen-backed recall reorders.** Only Qwen contracts change, and only
  when `[fusion]` is unset: RRF replaces max. Set `[fusion]` explicitly
  (or `calibration = "off"`, which keeps max with uncalibrated
  constants) to hold the old order.
- BGE-M3 and EmbeddingGemma 2 contracts recall exactly as before.

## 0.9.0 (2026-11-04)

### Highlights

- **Qwen3 Embedding 4B calibration (#221).** Measured rows for both
  Qwen widths (2560 full width and the 1024 Matryoshka truncation),
  by the #87 quantile-match method on the #190 set
  (`evidence/issue-221/`). Qwen contracts no longer recall on
  BGE-M3-shaped fallback constants: in the live probe the paging lesson
  ranks 1st (3.37 vs 1.84) with the unrelated observation 3rd.
- **Uncalibrated contracts warn (#221).** `lambo serve` logs once at
  startup when the embedding contract has no calibration row, and
  `lambo stats` prints a `calibration=` line, so an uncalibrated ranking
  is never silent.
- **The OpenAI adapter sends `dimensions` (#221).** `[embedder]
  dimensions` (`LAMBO_EMBED_DIMENSIONS`) is sent as the OpenAI
  `dimensions` field when set (and must equal `dim`); unset sends
  nothing, so the llama.cpp BGE-M3 path is byte-identical. This is what
  makes the 1024 truncation measurable on Matryoshka models.
- **Fresh stores are named as fresh (#222).** `serve` (and every other
  attach) against a new or empty SQLite/Postgres store now refuses with
  "no schema yet — run `lambo provision`", instead of blaming an older
  lambo. The older-lambo wording is kept for stores that have some
  tables but not all.

### Upgrading from 0.8.0

You don't need to run `lambo provision`: there is no schema change.
- **Qwen-backed stores recall differently.** Contracts on
  `qwen3-embedding-4b` previously fell back to the BGE-M3-shaped
  defaults; they now use their measured constants (recent 0.41/0.42,
  layer floor 0.59/0.60, merge 0.89/0.90). Rankings change where the
  vector leg was under-weighted before — that is the fix.
  `[embedder] calibration = "off"` restores the previous values.
- BGE-M3 and EmbeddingGemma 2 contracts are unchanged.

## 0.8.0 (2026-10-28)

### Highlights

- **Stale knowledge is named where it is recalled.** A contradiction of
  ordinary memory now warns and shows the correction beside the stale fact
  (#179). A memory that cites a contradicted concept through `depends_on`
  is warned too (#207). A write carrying `against` reports the
  dependencies it left stale, and `lambo_stale` pages through them (#208).
- **Undeclared supersessions (#198).** A hybrid write flags a
  same-type, high-cosine pair that differs in one value slot as a
  suspected supersession, and recall names it on the older hit:
  precision 0.97 dev and 0.96 held-out on the #211 pairs. Because real
  replacements are mostly reworded, a derive's outcome also lists up to 3
  replacement candidates per created concept, so the writer can cite one
  in `against`. Both are informational and change no score or merge.
  `lambo canon suspected` reports the pairs an existing store holds.
- **Per-embedder calibration (#87).** Under EmbeddingGemma 2 (768 dims),
  writers merge at 0.93, the recent leg scores 0.63, and an unset layer
  floor is 0.72. BGE-M3 is unchanged.
- **Safer merges (#193).** Hybrid derive no longer merges by similarity
  across different identifiers, or into a concept the write's own
  `against` names.
- **Opt-in recall improvements.** `[fusion] kind = "rrf"` (#173) and
  `[selection] skip_redundant` (#181) are off by default. The evaluation
  set they were measured on is in `fixtures/eval/` (#190).
- **`session_activity` is relative to the most-derived concept (#180)**,
  so it no longer fades towards zero as a session ages.

### Upgrading from 0.7.0

You don't need to run `lambo provision`: there is no schema change.
- **The new edge type is one-way.** Once a 0.8.0 writer records a
  `SuspectedSupersedes` edge, a 0.7.0 or older binary refuses to load
  that session. Keep a backup if you might roll back. That includes a
  dogfood or MCP writer pinned to an older release.
- **EmbeddingGemma 2 stores behave differently:**
  - They merge less: a concept that would have merged at a cosine of
    0.85–0.93 is now kept as its own concept.
  - Layered recall drops its lowest-scoring true hits, about 7.5% of them.
  - `[embedder] calibration = "off"` restores 0.7.0's values. The
    individual switches are listed under Changed.
- **Score ranges change.** `session_activity` now spans 0 to 1, so
  composite scores and the daemon score table move. Rankings change only
  where that term separated concepts.

### Changed

- **Contract change: a derive's settled outcome lists replacement
  candidates (#198 part c).** Real replacements are mostly reworded, so
  the one-span trigger rarely flags them, and the writer usually knows
  what it replaced without saying so in `against`. A hybrid derive now
  lists, for each concept it created, the existing concepts it most likely
  replaces: its vector hits at or above the write's merge threshold (0.85
  under BGE-M3, 0.93 under EmbeddingGemma 2 by #87), of the same session,
  type (`Logic`, `Constraint` or `Observation`) and recorded repository
  scope (a condition that filters only once a scope is recorded on these
  types; today it never excludes), with
  no `against`/`depends_on` between the two, never one the same call
  wrote, closest first, at most 3 per concept. The concept the write
  merged with is listed, marked `"merged": true` (every member of a tied
  merge tier; a text line saying it was merged with and may be replaced;
  `replacement_merged` flags on the ledger line): a similarity merge
  declares no replacement, and a reworded reversal with no conflicting
  identifiers merges. A merge refused because the store returned a
  non-concept candidate lists nothing.
  Lambo records nothing for them: no edge, score, merge, canonization or
  recall change. Wire additions, each present only when a write listed a
  candidate, so every other response is byte-identical: `lambo_stats`'s
  `receipt` and the piggybacked `structuredContent.write_receipts[]` gain
  `replacement_candidates` (`{"candidates": [{"id", "node_id", "excerpt",
  "cosine", "new_id"}], "total"}`, rows bounded at 2048 bytes of serialized JSON); the
  receipt text and `lambo derive`'s output gain `; N replacement
  candidate(s): …` and one line per candidate; the `--ledger` completion
  line gains `replacement_candidates` and `replacement_cosines`. A
  candidate dated after the new concept (a backfilled `event_time`, or an
  older decision recorded after its replacement), by the clamped
  about-time the trigger orders a pair by, is still listed but marked: a
  `"newer": true` field (absent otherwise), a text line saying it may
  replace this write and is not one to cite, and a `replacement_newer`
  flag list on the ledger line when any row is marked; a tie is not
  marked. The
  published tool list changes: `lambo_derive`'s description says what the
  list means, to cite a candidate in `against` only if it really is
  replaced, and never to cite one marked newer. Library: `DeriveOutcome::replacement_candidates`,
  `AppliedSummary::replacement`, and `ReceiptAnswer::AppliedAfterRestart`
  gains a third field. Measured (`evidence/issue-198c-candidates/`): on the
  #211 pairs the floor lists 37/43 dev and 25/27 held-out supersessions
  (the misses are reworded pairs below 0.85); on a private copy of the
  dogfood store the list is non-empty for 2.8% of writes and never longer
  than 3, and the 4 labelled real supersessions (cosine 0.857 to 0.899)
  each rank first on the later write.
- **Behaviour change: an undeclared supersession is suspected and named
  (#198).** Only contradictions declared with `against` were seen, so an
  agent that wrote "the embedder listens on port 8081" without citing
  "... port 8080" left the stale fact ranking with no warning, and since
  #195 the identifier guard refuses the merge that used to tie the two. A
  hybrid write now records a `SuspectedSupersedes` edge, newer -> older,
  when a vector hit at or above the merge threshold (the calibrated one
  where #87 applies) was refused by the identifier guard, both concepts
  are the same `Logic`, `Constraint` or `Observation` type with the same
  recorded repository scope (which filters only once a scope is recorded
  on these types; today it never excludes) and no `against`/`depends_on`
  between them, and the
  texts differ in exactly one token span that starts after the first
  predicate cue in both ("one span and value slot", owner decision; the
  cue list is `graph::suspected::PREDICATE_CUES`, hand-written English).
  The later concept by clamped about-time is the replacement; a tie
  records nothing. When both are in a recall's result, the older hit gets
  `⚠ Possibly superseded by "…" (id …), not declared`, at most once, and
  nothing is forced, moved or rescored: a recall with no shown pair
  renders exactly as before. The line is shown only under a contract whose
  trigger precision was measured at 0.90 or better, today BGE-M3 (0.97
  dev, 0.96 held-out on the #211 pairs, 95% lower bound 0.81;
  `evidence/issue-198-trigger/`); EmbeddingGemma 2 is unmeasured and gets
  the structured field only. `[embedder] suspected_supersession_line =
  "validated" | "on" | "off"` changes that. The edge lapses when either
  concept is collected or an `against`/`depends_on` between the two is
  written. It confers no score, dependents, blast radius, expansion,
  decay, GC connectivity or conflict agent; #207 never follows it, and
  #181's `[selection] skip_redundant` treats a pair as never redundant
  (`recall::redundancy::never_redundant` calls
  `graph::suspected::is_suspected_pair`). Only new writes are flagged:
  `lambo canon suspected --store <file> --session <s>` reports the pairs
  an existing store holds and records them with `--apply` (under the
  session's lease). Recall on real memory will be low: real dogfood
  supersessions are mostly reworded, which the rule does not flag.
- **Contract change: a new edge type and annotation (#198).** Edges gain
  the type `SuspectedSupersedes` (the column and JSON string on every
  backend; a build before it refuses to load a session that holds one).
  The detailed recall (web portal `/api/recall`, `lambo recall` detail)
  gains the annotation kind `possibly_superseded` and the hit field
  `possibly_superseded_by`, serialized only when set; the `--ledger`
  recall line gains `possibly_superseded_by` on a hit and a top-level
  `possibly_superseded`, both only when set (`v` stays 1); `lambo session
  verify` reports the kind. A derive receipt adds `; N possible
  undeclared supersession(s) flagged` only when a write flagged one.
  MCP `lambo_recall`'s `structuredContent.hits[]` gains
  `possibly_superseded_by` on the older hit, only when set and whatever
  the line gate says, so an agent under an unvalidated embedder still
  sees the pair. The published tool list changes: the `lambo_recall`
  description names the possibly-superseded line and field, and
  `lambo_derive`'s `against` and `depends_on` say that naming the other
  concept of a marked pair settles it.
- Writes carrying `against` report up to 50 direct stale dependencies in
  their settled receipt, with a total count. `lambo_stale` pages through the
  current session or a shared layer for restartable re-checks (#208).

- **Behaviour change: a memory that cites a contradicted concept is
  warned (#207).** #179 warns on a concept that a newer concept
  contradicts, but not on a memory that only cites it through
  `depends_on`, so a fact built on a withdrawn one (a memo that "list-all
  returns every memo" citing `GET /api/v1/memo`, after "list-all removed
  in v0.22" was written `against` it) came back with no warning. Recall
  now adds `⚠ Rests on a contradicted concept: "…" (id …), contradicted by
  "…" (id …)` to a hit for each concept its own `depends_on` cites that is
  contradicted, by exactly #179's rule at the recall's clock: at most 3
  lines in the cited concepts' id order, then one `⚠ Rests on N more
  contradicted concepts` line. Direct citations only (no chains, no
  `parent_of`). It is a warning only: scores, statuses, ranking, `top_k`
  and companions are unchanged, and neither the cited nor the
  contradicting concept is pulled in for it. It is checked on every
  recall (single-session, layered, `lambo session verify`), so it shows
  on the first recall after the `against` write, and also when the #196
  contradiction budget has dropped the cited concept's own hot-list entry
  (the hit warns; the cited concept, if shown, has no *Contradicted*
  line). The lines count against `max_tokens` inside the hit's block, as
  #179's lines do, so under a tight budget a later hit can fall out of
  the rendered context (`included_in_context` false); hits, scores, order
  and `top_k` are unchanged. The detailed recall's
  annotation kind is `rests_on_contradicted` (web portal `/api/recall`,
  `--ledger` recall lines; `lambo session verify` reports that kind). A
  recall with no stale citation renders exactly as before. The predicate
  is `daemon::contradiction::stale_citations`, with the edge test
  `daemon::contradiction::supporting_citation` (a
  `daemon::contradiction::direct_citation` whose citing concept does not
  itself contradict the cited one: a memory that contradicts what it
  cites gets no line for it, whoever else contradicts it).
- **Contract change: the `lambo_recall` tool description names the
  stale-citation warning (#207).** The published description, which
  since #179 covers contradiction warnings on any contradicted concept
  (not only a Canonical or Venerable one), now also says that a concept
  whose `depends_on` cites a contradicted concept is warned that it rests
  on it. The input schema is unchanged; a client that pins tool
  descriptions sees the new text.
- **Behaviour change: `session_activity` is the derivation count over the
  session maximum, not over the interaction count (#180).** Recall and the
  daemon score table used `derived_by / |interactions|`. The term shrinks as
  a session ages — about 0.01 in a 98-interaction census — so a fifth of the
  composite carried nothing. It is now `derived_by / max derived_by`, the
  same shape as density. The most-derived concept scores 1, a concept
  nothing derived scores 0, and a session with no derivations scores 0
  rather than NaN. On the 2026-10-27 `lambo-dev` snapshot (5599 concepts,
  2069 interactions, maximum 5) Kendall τ of the daemon table against the
  old ratio is 0.9983 (13,275 discordant pairs). The concept derived five
  times climbs 1212 places. The log form `ln(1+k) / ln(1+k_max)` was not
  taken: the maximum is 5, so `1/5` is already on a usable scale, and the
  log form inverted more pairs (14,920). **GC's step-2 cut is unchanged.**
  It still scores `derived_by / |interactions|`, the scale
  `MIN_CONCEPT_SCORE` was calibrated on. Max-normalization would clear that
  bar for an aged, unread Resource or Entity whenever the session maximum
  is 1 or 2. On the snapshot, a sweep at measurement time has an empty
  step-2 candidate set under either formula. With the clock moved 366 days
  past the recency window, that set is 844 concepts on the ratio and 154
  on the max-normalized activity (690 only on the ratio). The collection
  cap is 280 and nothing structural is ahead of the cut, so one sweep
  takes 280 of the ratio set and all 154 of the other; it does not take
  the whole 844. `eviction_score` matches the ratio on every concept.
  Swarm Stage 1 does not
  threshold the composite: membership is `gc_survived >= 3` and two aged
  dependent interactions, and the score only orders that queue. Solo
  promotion does not read the daemon composite. Neither admission bar was
  recalibrated. `session-rest-api` still ranks `user schema` first. Its
  recall goldens keep that hit order; the printed scores rise by about
  0.09, because each of those concepts is derived once and the blended
  score shows half of the activity weight. Evidence: `evidence/issue-180/`.
- **Behaviour change, EmbeddingGemma 2 only: the recent leg is calibrated
  per embedding contract (#87).** The recent-interactions leg scored a flat
  0.35, a value set on BGE-M3's cosine scale. Under EmbeddingGemma 2 (768
  dims, `ggml-org/embeddinggemma-2-GGUF@bfcd2987/Q8_0`, prompt profile
  `lambo-eg2-v2`) every irrelevant concept scores above that (median 0.63),
  so every vector hit outranked recency. Under that contract the leg now
  scores 0.63, the value with the same rank under EG2 that 0.35 has under
  BGE-M3: below every true hit on the #190 evaluation set, and above about
  half of all irrelevant concepts instead of none. It applies to a text
  recall whose vector leg runs (a recall by image or vector keeps 0.35). BGE-M3 and every other contract are unchanged.
  `[embedder] calibration = "off"` restores 0.35. Evidence and method:
  `evidence/issue-87-calibration/`.
- **Behaviour change, EmbeddingGemma 2 only: writers merge at 0.93, not
  0.85 (#87).** Under the EG2 contract above, the default
  `semantic_match_threshold` 0.85 puts about 78% of the set's
  related-but-distinct pairs over the threshold by cosine (BGE-M3: 35–44%),
  and merges every one the identifier guard lets through. A writer attach
  under that contract now merges at its calibrated 0.93, which matches
  BGE-M3's rate. **Existing EG2 stores merge less from this version on:** a
  new concept that would have merged into a near neighbour at 0.85–0.93 is
  kept as its own concept. Concepts merged before stay merged. A usable
  `related_pairs` derivation still wins. `[embedder]
  calibrated_merge_threshold = false` restores `semantic_match_threshold`
  (and logs a warning at each writer attach under that contract). BGE-M3 and
  every other contract are unchanged.
- **Behaviour change, EmbeddingGemma 2 layers only: an unset layer floor
  is 0.72, not 0.50 (#87).** A layer's `min_similarity` (the vector cosine
  an ordinary layer hit must reach to merge) defaulted to BGE-M3's 0.50.
  Under the EG2 contract above, 0.50 admits 99.9% of irrelevant concepts on
  the #190 held-out split (BGE-M3: 3.2%), so the floor filtered nothing. A
  layer whose `[[serve.layer]] min_similarity` is unset, or a `LayerRef`
  left at its default, now takes that contract's calibrated 0.72 in a
  layered recall. That floor admits 3.1% of irrelevant concepts and keeps
  92.5% of true hits. **For an EG2 session that reads a layer, about 7.5% of
  true hits (the lowest-scoring ones) can drop out of its layered recall.**
  The floor is resolved at recall time from the calling session's embedding
  contract. A `min_similarity` you set always applies, 0.50 included: a
  `lambo.toml` that copied the old documentation example
  (`min_similarity = 0.50`) keeps 0.50 until that line is removed, and
  `lambo serve` logs a warning for a layer floor below its contract's
  calibrated one. `[embedder] calibrated_layer_floor = false`, or
  `calibration = "off"`, restores 0.50. `lambo session verify` replays the same floor. BGE-M3,
  every other contract and sessions without layers are unchanged.
- **`LayerRef::min_similarity` is now `Option<f64>` (#87).** `None`, what
  `LayerRef::new` gives, is an unset floor that takes the contract's
  calibrated one; `Some(x)` always applies. An assignment
  `layer.min_similarity = 0.5` no longer compiles: write
  `Some(0.5)` or use `with_min_similarity`, which is unchanged. This keeps
  an explicit 0.50 from being read as unset.
- **`Config` gains `recall_selection`, `LamboFile` gains `selection`, and
  `LayeredHit` and `LayerCopy` gain `skipped_redundant`** (#181). A
  `Config` or `LamboFile` struct literal that names every field no longer
  compiles; `..Default::default()` keeps compiling, and the defaults
  recall exactly as before (`skip_redundant = false`). `LayeredHit` and `LayerCopy`
  are `#[non_exhaustive]`, so no caller builds one with a literal.
  `resolve::VerifyIo` gains `canary`, the `[embedder]` canary options the
  replay reads the cached merge threshold with.
- **`Config` gains `recall_fusion`, `LamboFile` gains `fusion`,
  `recall::candidates::Phase1Input` gains `fusion`, and
  `recall::candidates::LegScores` gains `keyword_rank`, `recent_rank`,
  `vector_rank` and `rrf`** (#173). A struct literal that names every field
  no longer compiles; `..Default::default()` keeps compiling, and every
  default ranks exactly as before (`FusionKind::Max`).
- **`Config` and `EmbedderConfig` gain `calibrated_layer_floor`, and
  `LayerSpec` gains `min_similarity_configured`** (#87). A `Config` or
  `EmbedderConfig` struct literal that names every field no longer compiles;
  `..Default::default()` keeps compiling. `LayerSpec` is `#[non_exhaustive]`,
  so no caller builds one with a literal.
- **`Config` and `EmbedderConfig` gain `calibration` and
  `calibrated_merge_threshold`, and `recall::candidates::Phase1Input` gains
  `recent_score`** (#87). A struct literal that names every field no longer
  compiles; `..Default::default()` keeps compiling (`Phase1Input::default()`
  sets `recent_score` to `RECENT_SCORE`).
- **Behaviour change: contradictions of ordinary memory now warn, and the
  correction is shown with the stale fact (#179).** Until now `against`
  only flagged a Canonical or Venerable concept ("contradicting ordinary
  memory is just memory"). Most stale knowledge is ordinary memory, so a
  superseded fact with a high score kept ranking first with no warning:
  the paper's "embedder question came back stale twice" result. Now any
  concept that a newer concept contradicts, more recently than anything
  that supports it, carries the `⚠ Contradicted` line. What recall
  includes depends on the hit's status:
  - **Canonical or Venerable:** unchanged (#19). The hit is kept past
    `top_k`, and the contradicting concept is shown beside it.
  - **Any other status:** the hit must earn its own place in the first
    `top_k`. When it does, the contradicting concept is added beside it,
    past `top_k` if it did not rank in by itself. That is at most one extra
    hit per contradicted hit, so a recall can return more than `top_k`
    hits. The added concept holds no `top_k` slot, so the hits that earned
    slots are the same as before. It is not chased further: a concept that
    contradicts the companion is not added after it.

  Scores and statuses are unchanged; only the result's membership and its
  warnings change. A layered merge follows the same rule: an ordinary
  contradicted hit needs a merged slot, and when it gets one its companion
  is added past `top_k`. A demotion no longer lifts the warning.
- **`companion_of` on a contradiction companion (#179).** A hit that is in
  the result only as the contradicting concept of a shown hit carries the
  ids of the hits it contradicts: `companion_of` in `lambo_recall`'s
  `structuredContent` hits and in the web portal's `/api/recall` hits
  (both only when non-empty), and `LayeredHit::companion_of` in the
  library. A contradicting concept that ranked in by itself carries the
  `contradicts` line but not the field.
- **Behaviour change: hybrid derive refuses two similarity merges (#193).**
  A new concept is no longer merged by vector similarity into a concept
  whose text names different identifiers (digit runs or identifier tokens
  such as `v0.5.0`, `src/mcp/server.rs`, `round3`), so `release v0.5.0 is
  current` and `release v0.6.0 is current` stay two facts at any cosine.
  It is also never merged into a concept that its own `against` names: the
  `Contradicts` edge is still written, but no `Semantic` edge beside it.
  These are the guards `canon alias-preview --similar` already applies
  (#178), now shared through `graph::canonical::same_identifiers`. A
  refused hit leaves the concept fresh (its vector kept) unless another
  hit at or above the threshold passes. The commit's re-plan check
  ignores rivals the guards refuse. Every store is covered, including
  the Postgres family's unflushed union. Merges can only become rarer.
  `DeriveOutcome::merge_guarded` counts the refused hits, and the receipt
  adds `N similarity merge(s) refused (...)` only when one was.

- **Contradictions can no longer starve the other hot-list warnings
  (#196).** Since #179 every live contradiction is a hot-list entry, in the
  top severity tier, and contradictions persist; a store with more than
  `hot_list_max` of them evicted every high-risk, drift and stale warning.
  Contradictions now have a budget, `Config::hot_list_contradiction_max`
  (default half of `hot_list_max`): over it the lowest-priority
  contradictions are dropped first, and the rest of the list stays
  available to the other kinds. A cycle's contradictions are inserted
  oldest-declared first, so a full budget keeps the most recently declared
  ones (before, node-id order decided which survived a full list). Under
  the budget nothing else changes. Set the budget equal to `hot_list_max`
  for the old single bound.

### Added

- **Opt-in redundancy-aware selection: `[selection] skip_redundant`
  (#181).** A reader sees the first two or three hits, and two copies of
  one fact could take two of those slots: a semantic match writes its own
  node beside the one it matched, and stores written before embedding
  coverage hold one text twice (the 2026-09-07 efficacy run had an
  `Entity` and an `Observation` copy at ranks 2 and 3 in two of twelve
  queries). With `skip_redundant = true`, recall walks its hits in the
  usual order and skips one redundant with a hit already taken, so the next
  distinct hit gets the slot; then `top_k` and `max_tokens` apply as
  before. Redundant means the same text once spacing, Unicode
  composition and invisible characters are set aside, case kept
  (across concept types; `canonical_key` is not used, since it sorts and
  stems words).
  **`similar_signals = true` (off by default, needs `skip_redundant`)**
  also counts a `Semantic` edge, or vectors of the session's contract at
  or above its effective merge threshold (the #87 calibrated or
  labelled-pairs one; the one-shot readers and `lambo session verify`
  read the labelled-pairs threshold the store caches for the configured
  file, so they use the threshold a serve does). A member without a
  vector is never judged by cosine. A pair joined by `Contradicts` or by
  #198's `SuspectedSupersedes` either way is never redundant (owner
  decision on #198: the newer of a suspected pair is never skipped as a
  copy of the stale one), nor is one whose texts differ in an identifier
  (snake_case, CamelCase, all-caps, paths, versions and file names, seven
  or more hex digits; case kept) or a digit of any script, negate a
  different number of times (negators, `n't` with any apostrophe,
  `avoid`, `unless`, `non-`), set a word against its opposite (`enable` /
  `disable`, `safe` / `unsafe`), or share content words in another order
  (swapped roles); this recall-side guard is stricter than the write
  path's `same_identifiers`, which is unchanged. Forced hits (hot-list,
  #19 forcing and companions, kept reservation holders) and hits
  carrying a warning line of their own (hot-list or contradiction, #207
  stale citation, #20 supersession, reservation) are never skipped, nor
  is either end of a suspected pair of its session (#198), so the older
  hit's `possibly_superseded_by` field and line are not dropped and its
  replacement stays shown beside it; Canonical concepts still come first.
  Only the first `min(20, 4 × top_k)` hits are checked, each against at
  most 20 taken. The kept hit names what it replaced in its label, `(score
  …, id …, also 5e6f7a8b)`, at most three ids and then `+N more`, so the
  mention counts against `max_tokens`; the skips, each with its signal
  (`same_content`, `semantic_edge`, `cosine`), are `skipped_redundant` on
  the hit in `lambo_recall`'s `structuredContent`, the web portal's
  `/api/recall` and the `--ledger` recall line, present only on a hit that
  skipped something; in a layered recall, what a merged layer copy skipped
  is `also_skipped_redundant` on the hit (`session`, `node_id`, `signal`),
  present only when a copy skipped something. **Off by default; off, or with nothing redundant in
  the window, recall is byte-identical** (goldens included). A layered
  merge applies each session's setting inside that session's recall and
  keeps the `also` items after `from <session>`; across tiers the #33
  dedupe is unchanged, and a copy it merges keeps what its own session
  skipped for it (`also <id> in <session>`). `lambo session verify`
  replays the setting and counts a skipped hit as merged, not lost.
  Nothing is written or merged: this is selection only. On the #190 set
  under BGE-M3, with copies and rewordings injected, the shipped default
  (identical text only) raised the distinct memories in a 500-token
  context at `top_k = 3` from 1.44 to 2.05 (dev) and 1.45 to 2.03
  (held-out), and skipped no related-but-distinct partner. The
  similarity signals are off by default because, against that control in
  the run before the review fixes, they added 3 answer facets over the 8
  cells with injected copies and lost 42 over the 8 cells with labelled
  related-but-distinct partners, every wrong skip from one of five pairs
  the write path had merged with a `Semantic` edge (`p-can-02-rbd1`,
  `p-can-02-rbd2`, `p-can-03-rbd1`, `p-con-05-rbd1`, `p-pro-01-rbd1`).
  The stricter guard now rejects all five there, but the signals stay off
  until measured on real stores.
  Declaring the contradiction with `against` protects such a pair mainly
  because the write path then refuses the merge, not through recall's
  `Contradicts` veto. MMR and facility location were compared offline
  and did not beat either. In-process recall cost is a few
  microseconds. New `recall::redundancy` module (`RecallSelection`,
  `RedundancySignal`, `RedundantSkip`, `normalized_content`,
  `negation_count`, `claim_identifiers`, `distinct_claims`,
  `never_redundant`, `window`, `PAIR_BUDGET`);
  harnesses `examples/eval_redundancy` and `examples/bench_redundancy`;
  evidence `evidence/issue-181/`.
- **Opt-in reciprocal rank fusion of recall's legs: `[fusion]` (#173).**
  `kind = "rrf"` ranks each of the keyword, vector and recent legs on its
  own (the recent leg by recency) and scores a hit `Σ w / (k + rank)`,
  normalised to [0, 1], instead of the highest raw leg score, where BM25's
  unbounded scale beats any cosine. Defaults `k = 3`, weights 1, 1 and 0.3.
  **The default stays `kind = "max"`, so nothing changes unless you opt
  in.** On the #190 set, through the whole pipeline, RRF raised nDCG@10
  from 0.848 to 0.893 (BGE-M3) and 0.889 (EmbeddingGemma 2) on `dev`, and
  from 0.865 to 0.887 and 0.881 on `held_out` (below #173's +0.05 bar for
  a new default), but lowered held-out exact-identifier queries (0.948 to
  0.899 and 0.881) and contrast queries, and did not consistently change
  how a no-answer query's top score compares. With 58 more labelled queries
  (36 vocabulary-mismatch, where keyword-led `max` is weakest) the `dev`
  gain rises to +0.064 and +0.059 and `held_out` to +0.032 and +0.023,
  with the same held-out losses. The literature's `k = 60` scored 0.698
  on `dev`: so flat that the daemon's half of the score decides the order.
  The ledger records each phase-1 hit's leg ranks and both fused values
  (`fusion` on the hit) under either kind. New `recall::fusion` module
  (`RecallFusion`, `FusionKind`); harness `examples/eval_fusion`; evidence
  `evidence/issue-173-fusion/`.
- **`Config::hot_list_contradiction_max`, `HotList::with_budget`,
  `HotList::contradiction_max` and `hotlist::default_contradiction_max`**
  (#196), with `CycleParams::hot_list_contradiction_max`. `validate` refuses
  a budget above `hot_list_max`.
- **`daemon::contradiction::forces_inclusion` and
  `daemon::contradiction::contradicts_either_way`.** The status rule above,
  and the either-direction `Contradicts` pair check that
  `canon alias-preview --similar` uses (and #181's redundancy rule will).

### Fixed

- **A `related_pairs` file that fails to embed no longer costs every writer
  attach a full re-embed (#191).** When the canaries embedded but the pairs
  did not (a slow or flaky embedder, or a large file overrunning the
  canary's 60 s budget), nothing was recorded, so every later attach
  re-embedded the canaries and all the pair texts and failed again, and the
  `warn` recheck window never applied. The
  failure is now recorded in the canary pin against the file's SHA-256
  (`Fingerprint::related_pairs_retry`, a `PairsRetry`), and the file is
  retried after `PAIRS_RETRY_BASE` (1 minute), doubling per failure up to
  `PAIRS_RETRY_CAP` (1 hour), counted from when the attempt failed. The
  stored error names a text by its position, never by its content, so no
  labelled text is copied into the store. Inside the wait the configured threshold
  stays, nothing is re-embedded for the pairs, and under `warn` the recheck
  window applies again. `verify` still embeds the canaries at every attach.
  A file whose contents changed is measured at the next attach; a success
  caches the threshold and clears the retry, and a retry for another file is
  dropped. Once the wait reaches the cap, the warning says the file likely
  does not embed within the budget. A cached derivation of an older file is
  never applied to the current one, also on the recheck-window shortcut.
  The field is optional, so a pin written by 0.7.0 still decodes.

- **GC no longer collects the correction of a contradicted ordinary concept
  (#197).** Since #179 recall shows the contradicting concept beside any
  contradicted concept, but GC protected it only when the contradicted
  concept was Venerable or Canonical, so a stale ordinary fact could
  outlive its correction and be recalled with a warning naming a concept
  that was gone. A sweep now also protects the correction of every
  contradiction the detector reports at the sweep's clock (the same check
  recall uses), as long as the contradicted concept is still in memory. The
  protection ends once that concept is collected or newer evidence
  outweighs the contradiction. Concepts that only contradict each other, in
  a pair or a longer cycle, keep none of themselves alive. GC runs on the
  session graph for every store, so the rule holds on all of them.
  Like the promoted-target rule, it lets any agent keep a concept alive
  by contradicting a long-lived one; the docs say so.
  `GcParams::contradiction_evidence_min_age` carries the session's
  `canonization_edge_min_age` from the daemon.

## 0.7.0 (2026-10-19)

### Highlights

- **Faster recall, writes and provision (#171).** Keyword recall p50 18.7 ms
  to 7.5 ms and 16 concurrent clients 63 to 1,104 recalls per second; a
  back-to-back write is acknowledged in 0.8 ms instead of 24.8 ms; a clean
  provision takes 5.6 ms instead of 143 ms (synthetic SQLite stores, p50,
  `evidence/issue-171-perf/`). SQLite vectors are packed `f32` (#55), and
  structural recall no longer normalizes every concept per query (#165).
- **Embedder canary (#176).** Twenty fixed phrases pinned per store and
  contract catch a model change behind the same `{kind, model, dim}`.
  `[embedder] canary = "verify"` refuses the writer attach on a drift
  (unless `--allow-embedding-mismatch`); `"warn"`, the default, logs it.
  An optional labelled `related_pairs` file derives the merge threshold
  (#87).
- **Near-duplicate alias suggestions (#178).** `lambo canon alias-preview
  --similar` suggests alias pairs from 3-gram MinHash and vector cosine,
  with identifier, digit, type and contradiction guards and an
  accept/reject overrides file. It only suggests; nothing is merged.
- **Distinct identifiers no longer merge (#148)**, and Gemini / Cloud SQL
  IAM find gcloud's application-default credentials (#7).

### Performance

- **Structural recall is fast again (#165).** Anchor resolution, which
  every structural query runs (`blast radius`, `depends on`, ...), Unicode
  normalized every concept's text on every query, and since 0.6.0 that cost
  about 260 ms per query on a 9,100-concept store. ASCII text now skips
  normalization, which is the identity there, and a concept longer than the
  query is skipped before any work. Non-ASCII concepts are still normalized
  in full, so matching is unchanged. On a synthetic 9,100-concept store,
  release build: about 70 ms per query on 0.6.0 against about 1 ms now.
- **SQLite vectors are packed `f32` (#55).** About 3x smaller on disk and no
  decimal parsing on session load or the recall scan. Measured on a
  generated 3,600-concept store at dim 1024 (release build): file 47.3 MB
  as text against 17.1 MB packed; decoding every vector 161 ms as text
  against 3.4 ms packed; `load_session` on the packed store 83 ms. The
  transcode itself took 0.44 s. Round-trips are bit-exact.

- **Recall is 2-3x faster and concurrent recalls no longer queue (#171).**
  The cosine kernel accumulates in 16 independent lanes, which the compiler
  vectorizes (a fixed order, so every target scores the same bits), and the
  vector scan sorts only the top `k` instead of every candidate. Recall no
  longer holds the session's recall-cache lock or the daemon's hot-list
  write lock for the whole recall: the cache locks for one lookup and one
  insert, the hot list for its revalidation. A structural recall resolves
  its anchor once instead of three times. Release builds use thin LTO with
  one codegen unit. Measured end to end over MCP on a 9,500-concept SQLite
  store: keyword recall p50 18.7 ms to 7.5 ms, 16 concurrent clients 63 to
  1,104 recalls per second (`evidence/issue-171-perf/`). Scores can differ
  from 0.6.0 in the last bit or so; rankings break ties by key and id as
  before.
- **A stream of writes no longer pays a full rescore per write (#171).** A
  rescore walked each concept's incident edges three times. It now walks
  them once, with the same result to the bit (checked against the old path
  in the tests): 201 ms to 31 ms per rescore of a 9,100-concept session. A
  wake-triggered daemon cycle within 25 ms of the previous one now waits
  out the gap, so the writes in a burst share one rescore of the graph as
  it then stands. Ticks are not delayed, and the first wake after an idle
  spell still runs at once, and a tick due inside the gap ends it. End to end over MCP on a 9,500-concept SQLite
  store, a back-to-back `lambo_derive` is acknowledged in 0.8 ms p50
  instead of 24.8 ms, and applied in 6.3 ms instead of 32.4 ms. The score
  table can trail a burst by up to 25 ms more than before.

- **`lambo provision` skips the #148 re-key scan once it has run clean
  (#171).** The re-key read and re-derived every concept's key on every
  provision. It now records a finished, collision-free pass in `store_meta`
  (`canonical_key_rule`) and later provisions skip the scan; a pass that
  leaves a collision records nothing, so the store is checked again until
  the operator resolves it. `--rekey` forces the full pass. On a
  9,508-concept store a provision now takes 5.6 ms instead of 143 ms (p50,
  `evidence/issue-171-perf/`).

### Upgrading from 0.6.0

In short: run `lambo provision` once per store, with no session holder
running. It transcodes SQLite vectors (#55), creates `store_meta` on
Postgres and Cockroach (#171), and re-keys identifier concepts (#148). A 0.6.0 binary
cannot read a migrated SQLite store's vectors, so keep a backup if you may
roll back. Postgres and Cockroach stores refuse attach until provisioned.
The first writer attach after upgrading pins the embedder canary (#176);
`[embedder] canary = "off"` skips it.

- **SQLite stores need `lambo provision` once (#55).** Concept vectors are
  now stored as packed little-endian `f32` instead of decimal text. Until
  the store is provisioned, every attach, reader and `lambo session`
  command refuses it with a message naming `lambo provision`. Provision
  transcodes every existing vector in place, in one transaction, with no
  embedder call, and records the codec in a new `store_meta` table; a rerun
  changes nothing. Stop every session holder on the store first: provision
  refuses while a lease is live, because a running 0.6.0 holder would keep
  writing text rows. A 0.6.0 binary cannot read a migrated store's vectors
  (it fails loudly on load), so keep a backup if you may roll back.
  (Postgres and Cockroach gain their own `store_meta` table too; see the
  next entry.)
- **Postgres and Cockroach stores need `lambo provision` once for the new
  `store_meta` table (#171).** Attach checks every table the shipped schema
  names, so until provision creates it (`CREATE TABLE IF NOT EXISTS`, no
  data touched) every attach, reader and `lambo session` command refuses
  the store with a message naming `lambo provision`. The #148 re-key below
  needs that provision anyway.
- **Run `lambo provision` once, with no session holder running (#148).**
  Canonical keys no longer stem identifier tokens (below), so a concept an
  older build keyed from text like `release 2122de39e47e` carries a key the
  new build does not derive. Provision re-keys those concepts in one
  transaction on SQLite, Postgres and Cockroach, refuses while any session
  lease is live, and a rerun changes nothing. Until it runs, a write of such
  text creates a second concept beside the old one; provision then leaves
  the old one on its key and names it. Concepts the old rule had already
  merged stay merged. A clean re-key is recorded in `store_meta`, and later
  provisions skip the concept scan; `lambo provision --rekey` runs it again.
  Run that after a pre-0.7.0 binary has written to a Postgres or Cockroach
  store, since such a writer still derives the old keys.

### Breaking (library API)

- **`gcp_auth::credentials_path_from_env` is now `gcp_auth::credentials_path`
  (#7).** It no longer reads only the environment, so the old name was wrong.
  It returns the same answer whenever either credential variable is set.
- **`canon::alias_preview::PairInput` is no longer `Eq` (#178).** Its new
  `Similar` variant carries `f64` parameters. `PartialEq` remains.

### Added

- **Gemini and Cloud SQL IAM find gcloud's application-default credentials
  (#7).** With neither `GCP_LAMBO_CREDENTIALS` nor
  `GOOGLE_APPLICATION_CREDENTIALS` set, the shared Google credential chain
  now uses the file `gcloud auth application-default login` writes:
  `$CLOUDSDK_CONFIG/application_default_credentials.json` when
  `CLOUDSDK_CONFIG` is set, else
  `~/.config/gcloud/application_default_credentials.json`
  (`%APPDATA%\gcloud\...` on Windows). The file is used only if it exists
  and is a file; a variable naming a missing file still fails loudly naming
  the path. Exporting `GOOGLE_APPLICATION_CREDENTIALS` by hand after a
  gcloud login is no longer needed. `CLOUDSDK_CONFIG` joins
  `RESOLVE_ENV_VARS`; clearing it falls back to the gcloud directory under
  `HOME`, so a hermetic harness should point it at an empty directory.
- **Embedder canary (#176).** A model change behind the same contract name
  (a re-quantised GGUF, another llama.cpp build, a provider revision) used
  to pass the `{kind, model, dim}` check and mix two vector spaces in one
  store. A writer attach now embeds 20 fixed phrases and compares them with
  the vectors pinned for that contract in `store_meta`. Any phrase below
  cosine 0.99 is a drift. `[embedder] canary` (`LAMBO_EMBED_CANARY`) picks
  what follows: `verify` refuses the attach unless
  `--allow-embedding-mismatch` is passed, `warn` (the default for this
  release) logs it, and `off` skips the check. An unpinned store is pinned
  at its next writer attach. Under `warn`, a check that passed within the
  last 10 minutes is trusted without embedding again; `verify` embeds at
  every writer attach. An unreachable embedder leaves the check unverified
  rather than refused. `lambo re-embed` pins again after its rewrite. The
  pin is per store and contract, so after re-embedding one session under an
  unchanged contract name, re-embed the store's other sessions under it too;
  re-embed says so. The pin also records cosine quantiles over pairs
  of different canary phrases, as a relevance floor only, never as a merge
  threshold.
- **`[embedder] related_pairs` derives the merge threshold (#87, #176).**
  Given a JSON file of at least 100 labelled related-but-distinct pairs,
  `semantic_match_threshold` becomes their p99 cosine under the configured
  embedder, provided that sits above the canary's random-pair floor.
  Otherwise the configured value stays. The result is cached in the pin
  against the file's SHA-256.
- **`GraphStore::read_store_meta` / `write_store_meta` (#176).** Store-wide
  key/value rows on SQLite, Postgres, Cockroach and the memory store, with
  defaults (nothing recorded) for other implementations.

- **Near-duplicate alias suggestions: `lambo canon alias-preview --similar`
  (#178).** Concepts the canonical key keeps apart although they are the
  same thing (separator, case and typo variants; the same text stored as an
  Entity and as an Observation; pairs a write-time vector merge never
  compared because the older concept had no vector yet) are suggested as
  alias pairs and previewed like any other. Two sources: character 3-gram
  Jaccard of the folded text (128-permutation MinHash, 32×4 LSH, exact
  Jaccard ≥ 0.7, at least 12 characters) and vector cosine at or above
  `--cosine`. Guards, on both: equal digit runs, equal identifier tokens,
  the same type unless the text is identical, no `Contradicts` edge, and no
  Canonical concept without `--include-canonical`, so versions, ports,
  hashes, issue numbers and file names are never suggested (#148). The
  more-cited concept rules. `--overrides` records `accept` and `reject`
  decisions so a decided pair is not suggested again. Suggestions only:
  nothing is merged. On 10,000 concepts (release build, 8 cores) the text
  source takes about 0.4 s and the vector source, 1024 wide, about 1.4 s
  more. Precision on labelled pairs: `evidence/issue-178-similar/`.
  Library: `canon::similar`, `PairInput::Similar`, `PairSource::Similar` and
  `AliasPreviewReport::similar` are new.

### Fixed

- **Distinct identifiers no longer merge into one concept (#148).**
  Canonicalization stemmed every token, and the Porter stemmer drops a
  trailing `e`, so `2122de39e47e` and `2122de39e47` were one concept that
  shared dependents and status. A token containing a digit, `/` or `.`
  (hashes, ids, versions, paths, file names) is now kept as written after
  lowercasing; words are stemmed as before. Recall's keyword index uses the
  same rule. This changes spec section 7.1 step 2 (recorded as errata).

## 0.6.0 (2026-10-13)

### Highlights

- **Per-project sessions with a shared layer (#33).** A serve can hold one
  session per project and layer a shared session, such as `general`, under
  each (`[serve] layers`, per-project URLs `/mcp/s/<session>`). Recall merges
  the layers with the project's own hits and says which session each hit came
  from. Writes can name their session with `scope`. A shared-layer hit must be
  similar to the query by vector; a keyword match alone no longer admits it
  (#157, floor 0.50).
- **Moving one mixed session into per-project ones (#33).** `lambo session
  classify` proposes where every record goes. `lambo session split` writes
  the target sessions into a new SQLite file with exact accounting, and its
  re-runs write nothing. `lambo session verify` compares recall before and
  after the split, the way agents will see it. All three are offline and
  read-only on their sources.
- **Canonization promotes rulings, not artifacts (#36).** Support now
  comes from the concepts that depend on a ruling, not the actions that
  touched a file, and is counted by their distinct origin interactions (the
  ruling's own origin excluded), so several dependents from one interaction
  count once. Swarm admission is evidence-led, and Solo is gated on stage verdicts.
  Agents cite rulings by id in `depends_on`. `lambo canon dry-run` and
  `alias-preview` show the effect on a backup before it happens.
- **Contradictions (#19).** `against` on `lambo_derive` and
  `lambo_record_action` records that a write shows an existing concept to be
  wrong. Recall warns when a Canonical or Venerable concept is contradicted by
  something newer than its support, and shows the contradicting concept. A
  contradiction never changes a score or a status, and no longer counts as a
  GC connection. The one exception: GC protects a concept that contradicts a
  Venerable or Canonical concept until that target is demoted.
- **Supersession, off by default (#20).** With `canonization_supersede =
  true`, a contradicting concept that earns its own newer evidence demotes the
  Canonical concept it contradicts. The audit records why each demotion
  happened.
- **Repository-scoped paths (#129).** With `repo_scope`, `README.md` in two
  repositories is two concepts, not one hub. Recall and inspect show the
  repository, and an ambiguous lookup is refused rather than guessed.

### Upgrading from 0.5.0

- **Layer relevance (#157).** The default `min_similarity` rises from 0.40
  to 0.50. Ordinary layer hits now require vector cosine above that cutoff;
  keywords no longer bypass it. Anchored dependency answers still pass.
  Weight stays 0.5 and both knobs remain configurable. BGE-M3 measurements
  reduced general top-5 appearances from 36/37 project queries to 3/37 while
  preserving rule-probe visibility. Layers without vector evidence contribute
  no ordinary hits; the primary session still supports keyword recall. See
  `dev-diary/notes/feat-157-layer-tuning.md` for aggregates and limitations.

- **Citations (#36 PR 4) need nothing migrated, and rewrite nothing
  already written.** Existing citations that landed on a short alias
  Entity stay there; the reviewed alias backfill (#36 PR 5) is what
  redirects them. From now on a ruling can be cited by id: `depends_on` on
  a `lambo_derive` concept, or a `lambo_record_action` `depends_on` entry.
  There is no `name` field: in-memory names could not be made safe in
  0.6.0, and durable names are a follow-up.
- **`record_action` `depends_on` entries that are ids now cite.** An entry
  in the hyphenated node-id form that names a concept of the session, or
  exactly 8 hex characters (the short id recall prints) whose text names
  no concept and that start exactly one concept's id, now resolves to that concept instead of
  creating a concept named by the id. An interaction's id, or a short id
  two concepts share, is refused (`reference refused`), and so is a
  hyphenated id that names nothing here but a concept in one of the
  session's layers. Everything else keeps the 0.5.0 text rule: commit
  hashes of other lengths, 9 to 32 hex characters (MD5s, longer prefixes,
  the unhyphenated node-id form), `urn:uuid:` and braced ids, paths, issue references, a
  hyphenated id that names nothing, and an id whose text a 0.5.0 write
  already minted as an Entity. A commit hash that happens to prefix a
  concept's id cites that concept (about concepts / 2^32).
- **Downgrading to 0.5.0 after cited writes.** A cited derive's durable
  intent is a new kind (`derive_cited`). Once it settles (applied or
  failed), its stored payload is rewritten to the empty `derive` 0.5.0
  decodes, as an image intent's is, so a downgrade loads the session. An
  unconsumed one is refused by name by 0.5.0, which stops that session's
  load rather than apply the write without its citations: let the 0.6.0
  writer drain its queue (a clean close applies or settles what it can)
  before downgrading. An action intent's new `depends_on_pins` field is
  ignored by 0.5.0, which re-resolves the entries by its own text rule.
- **Code or scripts that read `session_leases.holder` or
  `LeaseHolder::token()`.** The holder string gains an optional
  `;boot=<id>;pidns=<inode>` suffix after the pid. Ignore anything after
  the pid that starts with `;`. Releasing another process's lease now needs
  the holder-scoped operator statement below, not a rebuilt `LeaseHolder`.
  See Breaking (library API).
- **Nothing to migrate for #36.** No schema, stored edge or `lambo.toml`
  key changed for it. Stored edges are read with the #36 meaning when the store
  answers.
- **Existing Venerables are re-checked before they can go Canonical
  (Swarm).** Venerables admitted by 0.5.0 counted inbound `Causal` edges
  (actions that produced or modified them) as support. That no longer
  counts, and under Swarm a Venerable must now pass Stage 2 again before
  Stage 3 can promote it, so an old Venerable with only `Causal` support
  stays Venerable instead of jumping to Canonical on its first cycle.
  Nothing is demoted. This includes a session's root goal, which
  `set_root_goal` makes Venerable directly: under Swarm it now needs Stage 2
  support (three dependents' interactions spanning 30% of the capped
  session extent) to go Canonical. Since #36 PR 3 the same re-check runs
  under Solo (below). On a copy of the
  dogfood store taken 2026-10-12, no Candidate or Venerable would have
  promoted on the first evaluation, with or without this check, and all 7
  Venerables lose their Stage 2 support.
- **Long sessions can pass Stage 2 with less spread (#36 PR 2).** In a
  session whose about-time extent (first to last interaction, by event
  time, else creation time) exceeds fourteen days, coverage now divides by
  fourteen days,
  so a concept that fell just short before may become Venerable, and a
  Venerable that also has more than five dependents may go Canonical.
  Nothing is demoted. On a copy of the dogfood store taken 2026-10-12 (one
  53-day session), 3 concepts move from failing to passing Stage 2, all of
  them Resources with three dependents: none is a Candidate, and the one
  Venerable has blast radius 3, so no transition follows.
- **Stored blast-radius stamps are history.** `Concept::blast_radius` and
  `CanonizationEvent::blast_radius` rows written by 0.5.0 hold the older
  exclusive count. Readers that show a current count (recall, inspect,
  saints, the portal, the high-risk check) compute it from the graph.
- **Expect different counts.** Blast radius is now the number of
  dependents, so a file or entity that many actions name in `depends_on`
  reports a larger count than before, and an action record that depended
  on many things reports a smaller one.
- **Candidates are admitted on evidence, not by quota (#36 PR 3).** Under
  Swarm, Stage 1 no longer needs 20 peers and a score above their 90th
  percentile: a concept becomes a Candidate when it has survived three GC
  sweeps and its dependents come from at least two other interactions.
  Small and young sessions can promote; reading a concept never makes it
  more promotable. Nothing is demoted: a 0.5.0 Candidate without that
  evidence stays a Candidate and simply cannot climb further. On a copy of
  the dogfood store taken 2026-10-12 07:26 (5,005 concepts), evaluated at
  2026-10-12T12:00Z with `lambo canon dry-run`, the first
  evaluation would admit 63 new Candidates (42 Resource, 20 Entity, 1
  Constraint), and, run to a fixed point, 2 of them (both Resources) become
  Venerable. **No concept turns Canonical**, and none of the 404 existing
  Candidates or 7 Venerables moves. The new Candidates are almost all
  artifacts, because on today's history only actions declare dependence;
  rulings need #36 PR 4's citations.
- **This build queues depended-on artifacts and names for promotion; do
  not re-pin the rig to it until #36 PR 5's dry run has been reviewed.**
  "No concept turns Canonical" holds for today's snapshot only and is not
  a forecast: on the same copy two Entities already have more than five
  dependents (7 and 10, from 6 and 9 other interactions) and lack only
  Stage 2's spread (coverage 0.065 and 0.119 against 0.3). A few more days
  of citations would take them to Canonical with the load-bearing warning.
  `lambo canon dry-run` lists such concepts by id.
- **Run `lambo canon dry-run` on a backup before re-pinning a writer
  (#36 PR 5).** It reports, per policy, what this build would promote on
  that session and which concepts are one gate away, without writing
  anything. On the 2026-10-12 copy it reproduces the figures above exactly.
  `lambo canon alias-preview` shows what moving old citations of short
  names onto their rulings would change; applying any such move is an
  operator decision this release does not automate.
- **Solo needs the stage evidence (#36 PR 3).** Under `Solo` a concept
  still becomes a Candidate by its score band, but every later hop now also
  needs the Stage 2 or Stage 3 verdict Swarm needs, cooldown included. The
  score's "valid actions" term is now distinct dependent interactions, and
  its recurrence term no longer counts actions that only produced or
  modified the concept (`Causal`), so a file many actions modified no
  longer scores for either. A Solo session that promoted on its bands alone
  stops climbing until it has declared dependents. Nothing is demoted, and
  Solo Canonicals from 0.5.0 are kept (budget demotion still applies). On
  the same store copy, Solo's first evaluation would admit 218 new
  Candidates (140 Resource, 68 Entity, 8 Constraint, 2 Logic; 244 before
  `Causal` left recurrence), 2 become Venerable at the fixed point, and
  **no concept turns Canonical**.
- **A third-party store without `interaction_span_with_window` stops every
  Solo concept at Candidate (#36 PR 3).** Solo now needs the Stage 2
  verdict, which such a store cannot give: each Candidate gets no evidence
  and each cycle logs one `CanonizationStage2Unsupported` warning, as under
  Swarm since PR 2. Forward the call if your adapter wraps a built-in
  store.
- **High-risk alerts fire on fewer nodes (#36 PR 3).** A node is
  high-value only when it is Canonical or has more than five live
  dependents (Stage 3's bar; it was Canonical, any Venerable, or five or
  more). A fresh write to a Venerable with five or fewer dependents no
  longer raises "High-risk modification".
- **`lambo demo` ends with 15 canonization events, not 5.** Ten concepts
  with dependents from two other interactions become Candidates, four
  reach Venerable, and `user schema` alone goes Canonical as before; the
  CANONIZATION section now narrates the nine other promotions. Agent B's
  recall carries eight warnings, as in 0.5.0: `auth middleware` (five
  dependents) is not high-value.
- **Downgrading or mixing versions with `Contradicts` edges (#19).**
  `against` on `lambo_derive` and `lambo_record_action` (and the CLI's
  `--against`) now writes `Contradicts` edges (#19(b)), as can a library
  caller or a hand-built batch. A 0.5.0 (or older) binary refuses to load a
  session, and to read a snapshot, that holds one: `load_session` fails on
  the unknown edge type. Before downgrading, or before a 0.5.0 writer
  opens a store a newer one wrote, remove them on that store:

  ```sql
  DELETE FROM edges WHERE edge_type = 'Contradicts';
  ```
- **Repository-scoped paths (#129 part 2, #33 PR 7) need nothing
  migrated.** A write without the new `repo_scope` keeps the 0.5.0
  identity for every path. Path concepts already in a session, including
  the shared hubs several repositories' `README.md` or `src/main.rs` were
  joined into, stay as they are and keep their ids: their edges do not say
  which repository each came from, so Lambo cannot split them truthfully.
  Scoped writes create new, per-repository concepts beside them; cite an
  old one by its id. A scoped write's durable intent is a new kind
  (`repo_scoped`): settled, it is rewritten to the empty `derive` 0.5.0
  decodes; unconsumed, 0.5.0 refuses it by name, so let the 0.6.0 writer
  drain its queue before downgrading.
- **A plain concept can make a scoped reference ambiguous.** In a session
  that already holds a plain (non-Resource) concept named like a file, for
  example an Entity `README.md` minted by an unscoped `depends_on`, a
  scoped `depends_on`, citation or `against` of `README.md` reaches that
  concept while no scoped `README.md` exists, and is refused as
  `Ambiguous` once one does, listing both with their ids. Name the one you
  mean by its id.

  A derive's `against` rides in the `derive_cited` intent and an action's
  in a new `action_cited` intent. Once settled (applied or failed), both
  are stored as the empty `derive` 0.5.0 decodes. An **unconsumed** one
  stops the load by name: 0.5.0 knows neither kind, and a 0.6.0 build from
  before #19(b) refuses `action_cited` and a `derive_cited` carrying
  `against`. Removing `Contradicts` edges does not help there: shut the
  0.6.0 writer down cleanly first, so its queue drains and every intent is
  consumed, then downgrade.
- **Supersession (#20) is off until you turn it on.** Nothing changes for
  a session that does not set `canonization_supersede = true`. Before you
  turn it on, give every agent its own `agent_id`: support written by the
  agent that declared a contradiction never counts for the concept it
  contradicted, so with one writer (or a shared id) nothing that writer adds
  can release a contradicted belief. The audit table `canonization_events`
  gains two nullable columns, `reason` and `superseded_by`: Postgres and
  Cockroach converge an existing table with `ADD COLUMN IF NOT EXISTS` at
  `lambo provision` / `init_schema`, SQLite through its column guard on
  attach. Existing rows keep a `NULL` pair, which reads as a budget demotion
  (or no reason, on a promotion), and budget demotions keep writing `NULL`.
  A row whose pair this build cannot read loads as an unknown reason with a
  `CanonizationReasonUnreadable` warning instead of failing the load; a
  session holding one cannot be copied to another store (seed, split
  import) until that row is fixed, since every write refuses it.
  Downgrading to 0.5.0 after a supersession loads the session; 0.5.0
  ignores the columns, so that row reads as an ordinary demotion (see also
  *Downgrading to 0.5.0 after cited writes*, above, for what else a
  downgrade needs).

### Breaking (library API)

- **`HotListPayload::Contradiction { by, writer, at }` and
  `daemon::hotlist::Condition::Contradiction`** (#19(c)): new variants, so
  an exhaustive `match` on either needs an arm. `Condition::severity`
  gives `Contradiction` the same tier as `Conflict`. **`CycleParams` gains
  `contradiction_evidence_min_age`**; a struct literal needs it (or
  `..Default::default()`).
- **`LamboError::Reference(Box<ReferenceRefusal>)`** (#36 PR 4): a new
  variant, so an exhaustive `match` on `LamboError` needs an arm. It carries
  a typed `ReferenceRefusal` (`field`, `concept`, `reference`, `kind`:
  `ReferenceRefusalKind::{Missing, Ambiguous, NotAConcept, ForeignScope,
  SelfReference, Cycle, Changed, Limit, UnknownConcept,
  DependsOnAndAgainst}`), and its message is shown to callers intact, with the
  class `reference refused`.
- **`DeriveOutcome` gains `cited`** (#36 PR 4) **and `contradicted`**
  (#19(b)); a struct literal needs them (or `..Default::default()`).
- **`WriteIntentPayload` gains the `DeriveCited` variant, and its `Action`
  variant gains `depends_on_pins`** (#36 PR 4), **and the `ActionCited`
  variant** (#19(b): an action with `against`, settled like `DeriveCited`;
  its SQL settle pattern is `ACTION_CITED_PAYLOAD_LIKE`). An exhaustive
  `match` needs the new arms, and an `Action { .. }` literal the new field.
  A payload without citations, contradictions or id entries serializes
  byte for byte as before.
- **`mcp::server::WireConcept` and `cli::derive::Args` gain
  `depends_on`** (#36 PR 4) **and `against`** (#19(b)), and
  **`RecordActionParams` and `cli::record_action::Args` gain `against`**
  (#19(b)); struct literals need them (`RecordActionParams` also takes
  `..Default::default()`). `ConceptCitations` and `PinnedCitations` gain
  `against`, and `ReferenceField` (`#[non_exhaustive]`) gains `Against` and
  `ActionAgainst`.
- **`graph::action::record_action` resolves id-shaped `depends_on`
  entries** (#36 PR 4; see Upgrading from 0.5.0), and can return
  `LamboError::Reference`.
- **`canon::stage1_candidates(graph, scores, min_age, now)`**
  ([#36](https://github.com/nrynss/lambo/issues/36) PR 3) replaces
  `stage1_candidates(graph, scores, min_peer_count)`: Stage 1 admits on
  evidence aged by `min_age` at `now`, and returns the admitted set ordered
  by composite score (highest first), not by `NodeId`.
- **`PromotionScorer::admits_hop(graph, node, to, params, now)`** (#36
  PR 3): it takes the cycle's `EvalParams` and clock, so Solo's
  dependent-interaction term ages its evidence like Stage 1, and it no
  longer takes `evidence`: the evaluator asks only about a node whose
  stage verdict passed, and asks first when building the Stage 2 and 3
  windows. `PromotionScorer::candidates` now returns its admitted set in
  the order a bounded cycle should take it.
- **`EvalParams::min_peer_count` and `Config::canonization_min_peer_count`
  are `#[deprecated]` and inert** (#36 PR 3). They still exist and
  deserialize, no policy reads them, and `Config::warnings` names a
  non-default value.
- **`Config` gains `canonization_coverage_window` and `EvalParams` gains
  `coverage_window`** ([#36](https://github.com/nrynss/lambo/issues/36)
  PR 2). Exhaustive struct literals need the field, or
  `..Default::default()`. A serialized `Config` without the field
  deserializes to fourteen days. `Config::validate` rejects a cap below one
  day (`MIN_COVERAGE_WINDOW`), a cap with a fraction of a millisecond, and
  one above `i64::MAX` milliseconds.
- **Stage 2 needs `GraphStore::interaction_span_with_window`** (#36 PR 2).
  The new trait method has a default body, so a third-party store still
  compiles, but the default returns `StoreError::Capability`: Stage 2 never
  substitutes the uncapped measurement. Until the store implements it (a
  wrapper forwards it), under Swarm no Candidate becomes Venerable and no
  Venerable becomes Canonical: each concept checked gets no Stage 2
  evidence. The cycle itself still succeeds, so Stage 1 admission and the
  Canonical budget's demotions continue, and each cycle logs one
  `CanonizationStage2Unsupported` warning naming the missing capability.
  Solo never asks for the span and is unaffected. The portal's inspect
  panel omits the Swarm gates for such a store. `stage2_passes` and
  `gate_progress` keep their signatures and now measure against the
  default cap; `stage2_passes_with_window` and `gate_progress_with_config`
  take a chosen one. `interaction_span` itself is unchanged and still
  divides by the whole session extent.
- **`EdgeType` gains `Contradicts` (#19, edge groundwork).** Exhaustive
  matches must handle the new variant. It connects concepts, persists as
  `Contradicts`, and declares opposition without dependence, canonization
  support, blast radius, score density or edge bonus, or GC Resource
  protection. Existing schemas accept it without migration. Older binaries
  cannot decode rows containing it (see Upgrading).
- **`LeaseHolder::token()` and its `Display`, and the
  `session_leases.holder` column, have a new format** (#126). A holder for
  the current process writes `agent@host#pid;boot=<id>;pidns=<inode>`
  instead of `agent@host#pid`; a holder naming any other pid or host keeps
  the old format. The struct's fields are unchanged.
- **Releasing another process's lease by rebuilding its `LeaseHolder` no
  longer works** (#126). Release matches the exact holder string, and only
  the holder's own process reproduces the boot and namespace fields. To
  expire one specific holder's row, run the operator override scoped to
  the exact holder string read from the row:

  ```sql
  UPDATE session_leases SET holder = 'lambo:released', expires_at = acquired_at,
    endpoint = NULL WHERE session_id = '<session>' AND holder = '<holder as read>';
  ```

  Do not use the unscoped `store::lease::OPERATOR_OVERRIDE` for this: it
  also expires a new, healthy writer that took the lease after you read the
  row.
- **`GraphStore::blast_radius` and `GraphStore::interaction_span` have a new
  contract (#36).** Both now read one relation, a node's *dependents*: the
  sources of `Dependency` edges into it plus its `Hierarchical` children.
  Blast radius counts all of them instead of the concepts the node would
  orphan, and the span drops the node's own origin interaction. `Causal`
  edges no longer count in either. A third-party adapter must follow
  `MemoryStore`; the SQL is in `src/store/sqlite/structural.rs` and
  `src/store/pg/sql.rs`.
- `lambo::recall::format::{blast_radius, blast_radii}` and
  `lambo::recall::dispatch::dependents` return the same relation, so their
  values change for the same graph. `recall::format::inbound_sources` is
  unchanged and is now documented as #29's GC input only.
- **`ServeConfig` and `ServeOptions` gain fields, so struct literals
  break** (#33 PR 3). `ServeConfig` gains `layers: Vec<String>`,
  `session_layers: BTreeMap<String, Vec<String>>` and
  `layer: Vec<LayerConfig>`; `ServeOptions` gains
  `layers: ServeLayers`. A literal that ends in `..Default::default()`
  (`ServeConfig`) or `..ServeOptions::new(..)` keeps compiling.
  The new `LayerConfig` is `#[non_exhaustive]` (team tiers may add
  knobs): build it with `LayerConfig::default()` and set its fields.
- **`RecallParams` and `InspectParams` gain `scope: Option<String>`** (#33
  PR 3), breaking a struct literal that names every field; `..Default::default()` keeps
  compiling. `DeriveParams`, `RecordActionParams`, `ReserveParams`,
  `InspectParams`, `SaintsParams` and `DeriveImageParams` now derive
  `Default` too, so optional fields added later (such as the write tools'
  `scope`) do not break literals written that way.
- **`DeriveParams`, `RecordActionParams`, `DeriveImageParams`,
  `ReserveParams` and `SaintsParams` gain `scope: Option<String>`** (#33
  PR 4), breaking a struct literal that names every field;
  `..Default::default()` keeps compiling. On the wire the field is
  optional and omitting it changes nothing; a server older than this one
  refuses a call that sends it (the parameters deny unknown fields), so a
  scoped write never lands in the wrong session.
- **#20 supersession.** `CanonizationEvent` gains `reason:
  Option<DemotionReason>` (new public enum `DemotionReason { Budget,
  Superseded { by }, Unknown { reason, superseded_by } }`, not `Copy`,
  serialized `{"kind": "budget"}` / `{"kind": "superseded", "by": ...}` and
  omitted when `None`), so struct literals need `reason: None`; read it
  through `CanonizationEvent::demotion_reason()`. `Unknown` is produced only
  by a load; every write gate refuses it, a reason on a promotion, and a
  supersession by the demoted concept itself. `EvalOutcome` gains
  `supersessions` (committed first) and `transitions()` now yields
  supersessions, promotions, then demotions; audit event ids of a cycle are
  time-ordered. `EvalParams` gains `supersede`, `Config` and `LamboFile`
  gain `canonization_supersede`. `GraphStore` gains `dependent_evidence`
  (default `StoreError::Capability`, so a third-party store compiles
  unchanged and skips supersession), returning the new public
  `store::DependentEvidence` / `DependentEvidenceRow`.
  `canon::Measurements` gains `held_by` and `take_hold`, an admission can
  carry a `held` check, `canon::dry_run::DryRunReport` gains `supersede`,
  `cli::canon::CommonArgs` gains `supersede`, and `cli::inspect` gains
  `run_with_settings`.
- **`Action` gains `repo_scope: Option<&str>`, and `WriteIntentPayload`
  gains the `RepoScoped { repo_scope, payload }` variant** (#129, #33 PR 7).
  An `Action { .. }` literal needs the field (`None` keeps 0.5.0
  behaviour), and an exhaustive `match` on `WriteIntentPayload` needs the
  arm. `ParentOf::with_repo_scope` and `ParentOf::repo_scope` are new and
  scope a derive; the existing constructors stay unscoped.
- **`RecallHit` gains `repo_scope: Option<String>`** (#129, #33 PR 7). A
  `RecallHit { .. }` literal needs the field (`None` for an unscoped
  concept). `ReferenceField` gains `RetractTarget` and `ParentOf`; it is
  `#[non_exhaustive]`, so a `match` already has a wildcard arm and nothing
  breaks. `Memory::retract` now returns `LamboError::Reference` with
  `ReferenceRefusalKind::Ambiguous` for text that matches a
  repository-scoped path and another concept.
- **`repo_scope: Option<String>` on `cli::derive::Args`,
  `cli::record_action::Args`, `DeriveParams` and `RecordActionParams`**
  (#129, #33 PR 7). A struct literal needs the field (`None` keeps 0.5.0
  behaviour); the two `Params` also take `..Default::default()`.

### Added

- Manual Elasticsearch integration checks (#18) against a disposable local
  cluster cover mapping, leased projection, recall parity, deletion, erase
  isolation, outage fallback and client restart/resume. They remain ignored
  in ordinary test runs; no live CI step is added.

- **Recall warns when a newer assertion contradicts a promoted concept**
  ([#19](https://github.com/nrynss/lambo/issues/19) part c). A Canonical or
  Venerable hit that another concept contradicts (`against`) more recently
  than its latest supporting evidence gets the line
  `⚠ Contradicted at <time> by <agent>: "<excerpt>" (id <short id>)`, is
  kept past `top_k`, and has the contradicting concept shown beside it with
  `⚠ Contradicts "<excerpt>" (id <short id>)`, also past `top_k`. Supporting
  evidence is the concept's dependents (#36), dated by the write that
  declared each, eligible once `canonization_edge_min_age` old, excluding
  the concept's own origin interaction, and excluding support written by the
  contradicting agent or by the contradicting concept itself. Evidence is
  eligible by when it was written, whatever its `event_time`. Both sides are
  dated by about-time: the write's `event_time` if it gave one, otherwise
  its write time, never later than its write time, so a backdated
  contradiction is outweighed by later-dated evidence and a future-dated one
  counts from when it was written; re-sending a contradiction or a citation
  does not re-date it (write a concept with different content to restate
  it). A hit shows one contradiction, the newest. It appears from the
  daemon's next cycle, and not on dependency-question answers. It is a daemon hot-list condition
  (`daemon::contradiction`), re-checked on every recall, so it lapses on
  demotion, newer evidence or removal of the contradicting concept; it
  publishes no daemon event and changes no status. In a layered recall the
  two are kept past `top_k` but never past a layer's floor, and a
  contradiction never crosses sessions. New annotation kinds `contradiction`
  and `contradicts`; the `--ledger` recall line gains
  `contradiction_warning`. The `lambo_recall` tool description mentions
  the warning, and the `against` descriptions say how it is dated.

- `lambo session classify` (#33 D1) reads a copied standalone SQLite backup
  or exported snapshot and writes a deterministic private review plan. Rules
  configure project evidence, conservative general rulings, fixed-seed
  smoothing and shared identity hub hints. Complete reviewed labels and audited
  overrides are bound to the source without modifying it; imported labels
  cannot erase protected provenance. Plans carry durable source, rules and
  corruption-detection fingerprints. New library APIs live in
  `lambo::session`; the central resolver exposes a read-only classification
  source. This command does not split or cut over a writer.

- `lambo session split` (#33 D2) writes a validated classification plan's
  target sessions into a new offline SQLite file. The plan must reproduce
  from the source, rules, reviewed labels and overrides files (the plan's own
  overrides never authorize themselves). Targets are built in memory with
  deterministic per-target ids, shared-hub copies, origin replicas (for
  assigned concepts and for hub copies, across projects as well as into
  `general`) and Temporal chains rebuilt as subsequences of the original
  chain, and each is validated as a complete graph first. A replica outside
  its own session is a stub without prompt text (the full text stays in its
  own target); in `general` it keeps its text only when the interaction
  passes the general-interaction test. An interaction with
  hard protected provenance is never copied out of its session. Every source
  edge lands in exactly one ledger category (intra, cross-session Temporal,
  hub reattached, Derives reattached, dropped with a named reason). Each
  target imports in one transaction with a `split_imports` receipt and
  in-transaction verification of rows and receipt; a rerun verifies committed
  targets with zero writes and resumes the rest. Pending write intents are
  refused; consumed ones are counted and not migrated. A private create-new
  report carries the accounting with a replica matrix, the edge ledger, id
  maps, the low-confidence inventory and a general-provenance notice.
  `lambo::session::build_split` is the pure library entry point;
  `lambo::resolve::resolve_split_io` resolves the inputs. No cut-over is
  performed.

- `lambo session verify` (#33 D3) compares recall before and after a split,
  as agents will see it. For each query of a per-project query set it runs
  plain recall on the mixed source session and layered recall on the
  project's target session plus the layer stack the serving `[serve]` table
  gives it (pinned sessions and `default_session` worked out as an HTTP
  serve does), merged as a serve merges it. Each query is embedded once for
  both sides. Hits are matched by origin through the split's placements (hub
  copies and replicas included), and a private create-new report gives
  recall@k (cut at rank `k`), lost, merged-by-dedupe and gained hits, rank
  shifts, other projects' hits removed, foreign-primary after hits, the
  session each hit came from, and changed annotation and warning kinds. Ids
  are named only for queried projects and their layers; everything else,
  and every `--aggregate-only` session, appears as counts. The split is
  rebuilt from the source and plan and the output must hold exactly its
  receipted targets with matching rows. Both inputs are read-only
  (immutable, no lease, flush or schema initialization), and the replay
  runs on a pinned clock without noting accesses, so it is deterministic.
  It measures SQLite-holder behaviour and needs the serving `--config` with
  a SQLite `[store]` (parsed, never opened) and no `[recall]` tier.
  `lambo::session::verify_split` is the library entry point;
  `lambo::resolve::resolve_verify_io` resolves the inputs.

- **Citations on `lambo_derive`**
  ([#36](https://github.com/nrynss/lambo/issues/36) PR 4). Each concept
  may carry `depends_on`, existing concepts it rests on (at most 8, and 32
  per call). A reference resolves by full node id, recall's short id or
  its exact content (never through a synonym) to exactly one concept of
  the session, or the whole call is refused before the ack with a typed
  `reference refused` error: missing, ambiguous, an interaction id, in
  another scope ("is in scope 'general'; cross-session citations are not
  recorded"), the concept itself, or a dependency cycle. A citation is
  written as `citing -Dependency-> cited`, so the cited concept gains a
  dependent. What each reference named is pinned at the ack and checked
  again when the write is applied, in session and after a restart, so a
  cited concept removed in between fails the receipt instead of linking
  elsewhere. Re-sending a citation reinforces its one edge; a similarity
  merge into the cited concept drops that citation. The same on the CLI:
  `lambo derive --depends-on <REF>`. In the
  library: `Memory::derive_cited_as`, `derive_cited_for_ingest_as`,
  `derive_cited_async_as`, `ConceptCitations`, `PinnedCitations`,
  `PinnedReference`, and `graph::cite`'s limits.
- **Contradictions on `lambo_derive` and `lambo_record_action`**
  ([#19](https://github.com/nrynss/lambo/issues/19) part b). A concept, or
  an action, may carry `against`: existing concepts it says are wrong (at
  most 8 per concept or action, and 32 per derive call, counted apart from
  `depends_on`). Each is written as a `Contradicts` edge from the concept
  (or action) that declares it to the one it names: the direction comes
  from that write, not from which concept is older, and the date is that
  write's about-time (its `event_time` if one was given, otherwise its
  write time; re-sending does not re-date it). It adds no
  dependent or blast radius, changes no score or promotion stage, and makes
  no conflict line (#19(c) owner decision 2, applied here: a
  contradiction's writer does not join the conflict agent set). It is
  still a fresh write to its target, so a load-bearing target gets the
  short-lived high-risk alert (decision 3). Garbage collection does not
  count it as connectivity (#19(c), decision 1). References resolve exactly
  like citations, through the same resolver, and are refused the same
  typed ways before the ack (missing, ambiguous, an interaction id, the
  concept or action itself, in another scope, including a scoped write's
  own or other session: "cross-session contradictions are not recorded").
  Citing and contradicting one concept from the same concept or action in
  one call is refused (`DependsOnAndAgainst`); separate writes may record
  both. A queued write from an earlier 0.6.0 development build that names one
  concept in both now fails on replay. A contradiction is never created. What each named is pinned at the ack and resolved again
  inside the commit's transaction, so a target removed or shadowed in
  between fails the receipt (owner decision: not part of hybrid's plan
  check). Two concepts may contradict each other; a similarity merge keeps
  the contradiction; re-sending reinforces the one edge. Durable intents
  carry them, and a replay re-resolves. The receipt says `; N
  contradiction(s) recorded`. The CLI takes `--against <REF>` on `lambo
  derive` (first concept) and `lambo record-action`; the library,
  `ConceptCitations::against`, `Memory::record_action_against_async_as` and
  `record_action_against_embedded_as`. Recall annotates a contradicted
  Canonical or Venerable concept (#19 part c, below).
- **One strict resolver for references in writes** (`crate::surface::resolve`,
  crate-internal): no substring leg, never creates. `lambo_inspect`'s
  short-id leg now shares its prefix matcher. #19(b)'s `against` and
  #33's scoped writes use it.
- **Inspect explains each concept's next promotion (#36 PR 3).**
  `lambo_inspect` and `lambo inspect` print a `canonization (<policy>):
  <status> -> <next> eligible|refused` line with one reason per gate that
  fails, and `lambo_inspect`'s structured result and `/api/inspect` carry
  the same as `admission` (`policy`, `status`, `next`, `eligible`, `checks`,
  `solo`, `reasons`). It runs the evaluator's own gates. `lambo inspect`
  explains under the policy `lambo.toml` and `LAMBO_PROMOTION_POLICY`
  select. In the library: `canon::admission_inputs`,
  `canon::explain_admission`, `canon::render_admission`, `Admission`,
  `AdmissionCheck`, `AdmissionInputs`, `Comparison`,
  `canon::dependent_interaction_counts`, `canon::dependent_interactions`,
  `canon::solo_breakdown`, `SoloBreakdown`, `canon::Measurements`,
  `canon::explain_measured`, `canon::gate_progress_measured` and
  `cli::inspect::run_with_policy`. A Venerable is not explained eligible
  while the Canonical budget is full (`canonical_budget`).
- **The canonization fair-test fixture** (`fixtures/session-fair-test.json`,
  #36 PR 3): four supported rulings, under-supported variants, chaff and one
  contradiction. Both policies promote exactly the four rulings to
  Canonical on Memory and SQLite, with no seeded statuses. A live
  Postgres and Cockroach run is manual, like the dependents check:
  `LAMBO_POSTGRES_DSN=<dsn> cargo test --no-default-features --features store-postgres --lib store::pg::fair_test_live -- --ignored`,
  and the Cockroach conformance suite.
- **`lambo canon dry-run` and `lambo canon alias-preview` (#36 PR 5).**
  Read-only operator commands over a SQLite store file: the file is hashed,
  copied into a private scratch directory and only the copy is opened,
  read-only; the evaluator runs on an in-memory copy of the session; no
  lease is taken, renewed or stolen; the scratch copy is removed and the
  input hashed again. `dry-run` reports per policy the first evaluation's
  per-gate failures, the hops a run to the fixed point takes, new
  Candidates, Venerables and Canonicals with their Resource split, the
  concepts one gate away, the load-bearing concepts Stage 2 still stops,
  and named invariants (exit 1 when one fails), with `--json` and
  `--baseline` comparison. `alias-preview` pairs cited short names with the
  ruling whose opening phrase they are (an ambiguous name is refused), or
  takes a reviewed `--map` of ids, refuses chains and cycles, and reports
  what moving their citations to the ruling would change; any refused line
  of a reviewed map fails the preview (exit 1). A `--at` earlier than the
  newest row fails `clock_after_the_data` and counts what it would leave
  out; a hot `-journal` beside the input is refused; on SIGINT or SIGTERM
  the scratch copy is removed. Ids, labels and counts only, never concept
  text. Library: `canon::dry_run`,
  `canon::alias`, `canon::alias_preview`, `cli::canon`. It replaces
  `examples/canon36_admission.rs`, which is removed.
- **Stdio project patterns (#33 PR 5).** `[[serve.projects]] path` accepts
  `*` in its final component, covering matching sibling directories and
  descendants. Matching roots follow symlinks; deepest canonical root wins,
  then literal over pattern, with conflicting pattern ties refused. Patterns
  are byte-exact and case-sensitive. Parent-component stars are refused.
- `EdgeType::Contradicts` persistence and synthetic exclusion checks across
  the store adapters (#19(a)). It does not decay. The write-tool field is
  `against` (above), and recall warns about contradictions (#19(c),
  above). Evidence-driven supersession follows separately (#20).
- A live check of the #36 dependents case on Postgres and Cockroach, with
  MemoryStore parity. It is manual by the owner's decision and is not part
  of CI: run `LAMBO_POSTGRES_DSN=<dsn> cargo test --no-default-features --features store-postgres --lib store::pg::dependents_live -- --ignored` or, for
  Cockroach, `LAMBO_COCKROACH_DSN=<dsn> cargo test --features store-cockroach,fixtures --lib conformance_suite -- --ignored`.
- `EdgeType::dependent_end`, `DependentEnd` (re-exported at the crate
  root), `Edge::dependence` and `recall::format::dependents_of`.
- `lambo inspect` and `lambo_inspect` list the dependents their blast radius
  counts: a `dependents (N):` section in the text, and `dependents` plus
  `dependents_truncated` in the structured result.
- **Layered recall in the library (#33).** `Memory::recall_layered` reads
  a session and a stack of layers (other sessions, such as a shared
  `general`), passed nearest tier first as `LayerRef`s, and returns a
  `LayeredRecall` whose hits each name their session. The query is embedded
  once. Lists are merged by `weight / rank` (a layer's weight defaults to
  0.5 and must be greater than 0); a layer hit needs
  vector similarity of at least its `min_similarity` (default 0.50), or a
  place in the layer's traversal answer, and no warning lifts that floor;
  hits with a conflict, hot or reservation warning are kept beyond
  `top_k`; the same memory in two tiers keeps the nearer copy; and one
  `max_tokens` budget covers the merged context, where a layer hit's label
  says `from <session>`. A dependency question ("what depends on X") is
  answered by traversal in every session where X is found, layers included,
  and each traversal warning counts that session's dependents shown in the
  merged context. A layer that is closed, has another embedding contract or
  panics is left out with a warning; a layer whose vector search fails
  answers from its keyword results. The default weight and floor are not
  calibrated yet (#87). With no layers the call returns exactly what
  `recall` returns. Serve configuration and the MCP surface follow in later
  0.6.0 changes.

- **A vector-candidate lookup timeout is `LamboError::EmbedUnavailable`,
  not `LamboError::Store`** (#125). `hybrid::derive` and `Memory::derive`
  return it when a hybrid derive's lookup does not answer within its own
  15 s budget (`hybrid::VECTOR_LOOKUP_TIMEOUT`, from when the lookup starts,
  inside the call's 30 s). Its message reads `embed: hybrid vector
  candidate lookup timed out after 15s; ...` and its error kind is
  "embedding error" (it was `store error`), on write receipts too. Other
  store errors from the lookup are unchanged.
- `Embedder::embed_batch(texts, deadline)` and `Embedder::batch_capacity`,
  default methods (non-breaking): embed several texts in one call, one result
  per text, keeping the texts finished by the deadline. The defaults call
  `embed` per text and report a capacity of 1.
- `writeq::REPLAY_LOOKUP_TIMEOUT_LIMIT` (3): consecutive lookup timeouts at
  replay that stop it (#125).
- `graph::hybrid::VECTOR_LOOKUP_TIMEOUT` (15 s): one vector-candidate
  lookup's own budget inside a hybrid call's 30 s (#125).

- **Layered `lambo_recall` in `lambo serve` (#33 PR 3).** `[serve]
  layers = ["general"]` makes every pinned session that is not itself a
  layer read `general` too: one `lambo_recall` merges both under one
  budget, a layer hit's block says `from general`, and every hit of a
  layered session carries `session` in `structuredContent.hits[]`.
  `[serve.session_layers]` overrides the stack per session (`[]` opts
  out) and `[[serve.layer]]` sets a layer's `weight` and
  `min_similarity`. Every shape is a list; one layer per session is
  supported in this release. `lambo_recall` and `lambo_inspect` take
  `scope` to read one session alone: the session itself or one of its
  layers (a layer hit's id is inspected with its layer's `scope`; a
  `scope = <layer>` recall says so in a warning). A direct layer read
  draws on the layer's `per_session_rps`. A layer that is
  not serving (its lease lost, detaching) leaves each layered recall to
  the session's own hits with a `layer_unavailable` warning, and losing
  its lease detaches the layer alone; a `scope` naming a layer that failed
  for good or was erased is refused as permanent, and an erased layer is
  warned of at start. A serve refuses to start when a
  layer or a layered session is not pinned, when a credential reaches a
  layered session but not its layer, or when their embedding contracts
  differ. With `--ledger`, a layered session's recall line names each
  hit's session and counts them in `session_hits`, and any recall line
  carries `scope` when the call sent one. The server instructions of a
  layered session name its layers. A stdio serve holding its session itself stays unlayered and
  says so once; one that forwards to an HTTP holder gets the holder's
  layering. Unlayered sessions' tool results and server instructions are
  unchanged byte for byte (`tools/list` is not: `lambo_recall` and
  `lambo_inspect` list the new optional `scope`);
  `lambo recall` and `lambo serve-web` read one session, as before. New
  library items: `config::{LayerConfig, LayerSpec, ServeLayers}`,
  `ServeConfig::{resolve_layers, layer_stack_of, stdio_layers}`,
  `mcp::plan_layers`.
- **`scope` on the writes and the remaining tools (#33 PR 4).**
  `lambo_derive`, `lambo_record_action`, `lambo_derive_image`,
  `lambo_reserve` and `lambo_saints` take `scope`, as `lambo_recall` and
  `lambo_inspect` do: omitted (or this session's name) acts on the
  addressed session; a configured layer's name, such as `"general"`, acts
  on that layer, so an agent can write a ruling that applies in every
  project to `general` at its own discretion. Any other value is refused
  before the ack, listing the session's own scopes; a credential that
  does not reach the layer gets the generic refusal. A scoped write is
  validated, ordered and applied by the layer's own write queue, draws one
  token from the layer's `per_session_rps`, and its ack adds a line and a
  `session` key naming the layer. **Writes to different sessions have no
  ordering between them**, as the tool descriptions and server
  instructions now say. Receipts keep their format and are delivered only
  through the session that wrote: settled outcomes from every pipeline
  the session writes to come back on its next tool response (one budget
  of 8, each pipeline with receipts waiting getting a slot), and
  `lambo_stats` with a receipt finds it in the pipeline that issued it (by
  its epoch); another project's server, or the layer's own address, never
  hands it out, even to the same `agent_id`, and answers `forbidden` by
  id. A receipt asked for while a layer is not serving, which no serving
  pipeline knows, answers `pending` (ask again) rather than
  `restart_lost`. A write resolves its references against the session it
  writes to; one held elsewhere, the caller's own session included, is
  refused as cross-session, naming the reference, and so is a
  `record_action` `depends_on` text naming a concept of the caller's own
  session on a write scoped to a layer. `against` (#19(b)) follows the same
  rule: a scoped write contradicts only concepts of the layer it writes
  to. No edge ever joins two sessions.
  Every write into a layer, scoped to it or sent to the layer's own
  address, refuses a bare relative file path (`README.md`, `.env`,
  `Makefile`, `src/main.rs:12`, `../x/y.toml`) in any concept's content,
  a `parent_of` end, or `record_action`'s `produces`, `modifies` and
  `depends_on`, since every project reads the layer; absolute paths, URLs,
  `git@host:path` remotes, domain and library names (`crates.io`,
  `Node.js`, `vercel/next.js`) and prose pass. A layer that stops serving
  during a scoped call before the write is admitted, or loses its lease
  before the ack, is a retryable "stopped serving during this call"
  refusal with nothing applied, never the store's lease error; one that
  closes cleanly after admitting the write still applies it, and the ack
  carries a warning not to resend it. A scoped `lambo_derive_image` embeds its image
  holding nothing of the layer (so a slow embed cannot delay the layer's
  re-attach), and its configuration refusals name the layer's settings.
  With `--ledger`, a scoped call's line carries `scope`. A layered
  session's server instructions now say how to write to a layer. The
  five tools' descriptions changed for every session, layered or not
  (each mentions `scope`, and the writes say that writes to different
  sessions are not ordered); unscoped calls on an unlayered session
  otherwise answer byte for byte as before (`tools/list` gains the
  optional `scope`). New library items: `WritePipeline::knows_receipt`,
  `take_piggyback_at_most`, `lookup_for` and `wait_for`, and
  `ServeLayers::is_layer`.
- **Evidence-driven supersession (#20).** With `canonization_supersede =
  true` (top-level `lambo.toml` key or `Config` field, default `false`), a
  Canonical concept is demoted to `None` when a concept contradicting it
  has earned dependent evidence newer than the Canonical concept's latest
  that clears Stage 2's bars (three other origins, coverage 0.3). An
  assertion alone never demotes; the contradicting concept is not
  promoted; evidence uses #19(c)'s clock and self-suppression (only
  certain attributions; an ambiguous one skips the pair rather than
  demote); both sides respect the re-promotion cooldown; supersession
  commits before promotions, so a freed slot is spent in the same cycle.
  The **hold** (owner-approved): while a contradicting concept would
  supersede it at once, a Venerable stays Venerable, whether or not it was
  ever Canonical. The **pair rule**: of two concepts that each qualify
  against the other, only the one with the newest counted evidence acts,
  decided before anything commits. The audit records `Superseded { by }`,
  recall marks such a hit with a `superseded` annotation and a
  `⤓ Superseded at ...` line (history: never forced), inspect names the
  latest demotion and shows the hold, and `lambo canon dry-run` /
  `alias-preview` take `--supersede`. Each node's evidence is read once per
  cycle, at most 256 probes run per cycle, and a full budget reads no Stage
  3 window unless something was superseded.
- **`repo_scope` on `lambo_derive` and `lambo_record_action`, and
  `--repo-scope` on `lambo derive` and `lambo record-action`**
  ([#129](https://github.com/nrynss/lambo/issues/129) part 2, #33 PR 7).
  It names the repository a call's path-like Resources belong to, such as
  `github.com/acme/widgets`, so `README.md` in two repositories of one
  session is two concepts instead of one shared hub. The scope and path
  are matched as exact text after trimming and NFC (case and `./` count),
  under a key no unscoped concept can have (`RepoResource:v1:` and a JSON
  pair; `docs/` and `docs` are one directory). A scoped path never merges
  by similarity and nothing merges into it, in a derive or in a layered
  recall's dedupe. Where the type is inferred (an action's `depends_on`,
  an undeclared `parent_of` end, a citation or `against`), an existing
  scoped path is that Resource, an existing non-Resource concept under its
  plain key (a Logic `config.toml`, an Entity `TCP/IP`) is that concept,
  and both at once is refused as ambiguous; a new entry becomes a scoped
  path only if it reads as a file or a `dir/`, so slash prose (`TCP/IP`,
  `CI/CD`) stays plain text. A `parent_of` directory of a scoped child
  (`src` over `src/main.rs`) is that repository's directory. An unscoped
  path Resource is never a fallback, and an id stays an exact reference.
  In a shared layer, a relative path the scope covers is no longer
  refused. The scope is caller-asserted and never verified; one that is
  empty, over 512 bytes, or holds whitespace, a control or an invisible
  character is refused before the ack. The keyword search matches a scoped
  path by its text, not its repository. A trailing line reference names
  the same file (`src/main.rs:12` is `src/main.rs`). A name only loosely a
  path (`scripts/build`) that a `depends_on` meets first stays plain text,
  and a later `produces` of it is a separate scoped path; spelled
  `./scripts/build` or `scripts/build/`, both are the one scoped path. The
  library exposes `lambo::graph::resource` (the path predicate and key).
  See *Repository-scoped paths* in the MCP reference. `against` (#19(b))
  resolves path text under the scope like `depends_on`, and a scoped write
  with `against` is durably the same `repo_scoped` wrapper. A recall hit
  for a scoped path carries `repo_scope` and its label names the
  repository (`README.md [Resource, repo "github.com/acme/widgets"]`), as
  does `lambo_inspect`'s label for the node; unscoped hits, nodes and
  recall output are unchanged. Text that matches a scoped path and another
  concept is no longer resolved to one of them quietly: `lambo_inspect`'s
  focus and `Memory::retract` refuse it as ambiguous, listing each
  candidate's id and repository, and `retract` now also takes a concept's
  full node id. A dependency question about such a path (`what depends on
  README.md`) answers for the repository it names, and otherwise lists the
  candidates with their repositories and answers for none.

### Changed

- **Garbage collection no longer counts a contradiction as connectivity**
  (#19(c) owner decision 1, option C). A concept whose only edges are
  `Contradicts` edges is an orphan, and a `Contradicts` edge keeps nothing
  reachable from the interaction chain
  (`EdgeType::counts_toward_gc_connectivity`). The one exception: a concept
  that contradicts a Venerable or Canonical concept is protected from
  collection, as a Venerable concept is, while that concept keeps its
  status, so a recall warning's evidence lasts as long as the warning can
  fire. Protection is not a current warning: it checks only the target's
  status, so it outlasts a warning that lapsed because newer evidence
  arrived. Its neighbours are not protected through it, and the protection
  lapses on the first sweep after the target is demoted. Any agent can use
  `against` this way to keep a concept alive; that is the owner's call.

- **A contradiction no longer makes a conflict (#19(c) owner decision 2,
  applied with #19(b)).** The conflict detector skips `Contradicts` edges
  when it collects writers, so another agent contradicting a concept never
  turns a fresh write to it into a two-agent conflict. #19(a) pinned the
  opposite; that test is inverted.
- **`lambo_inspect` lists every edge between the focus hop and a
  neighbour.** It listed each neighbour once, by the first edge found, so a
  `Contradicts` edge could hide behind a `Dependency` to the same concept,
  or one direction of a mutual contradiction behind the other. A second
  edge is now its own line under its kind (and its own row in
  `levels[].neighbours`, same `node_id`); the neighbour still counts once
  against the 200-neighbour cap and is not expanded twice.
- **Layered serving documentation and cut-over runbook (#33 PR 6).**
  Project URL examples separate `general-usage` fallback writes from
  shared `general` rulings, distinguish MCP recall/inspect read scope from
  CLI session readers, and document verified Claude Code, Codex and Cursor
  project overrides. The runbook includes worktree checks and rollback
  boundaries; applying it remains the operator's action. Write scope
  arrived with #33 PR 4 (see Added), and the runbook's checks cover it.
- **`lambo_record_action` `depends_on` entries that are concept ids cite
  those concepts** (#36 PR 4). See Upgrading from 0.5.0. The
  `lambo_derive` and `lambo_record_action` tool descriptions and the
  server's instructions now ask agents to cite the rulings they rely on by
  id, and the schemas describe the new field. Since #19(b) they also ask
  agents to name a concept a write shows to be wrong in `against`.
- **Swarm admits Candidates on evidence; Solo needs the stage evidence for
  every later hop** ([#36](https://github.com/nrynss/lambo/issues/36) PR 3).
  See Upgrading from 0.5.0. The `lambo_inspect` tool description now
  mentions the explanation.
- **Stage 2 coverage is measured against at most fourteen days**
  ([#36](https://github.com/nrynss/lambo/issues/36) PR 2). The bars are
  unchanged (three dependent origin interactions, coverage at least 0.3),
  but the denominator is min(session extent, 14 days), so a session whose
  about-time extent exceeds fourteen days needs 4.2 days of spread instead
  of 30% of that extent. Sessions whose extent is fourteen days or less,
  the demo and the REST API fixture included, measure exactly as before.
  This is a cap on the denominator, not an expiry: evidence older than
  fourteen days still counts. Evaluation and the portal's inspect panel
  use the same configured cap, and `stage2_evidence_passes` is the shared
  comparison later stages reuse.
- The MCP tool descriptions say what a concept is and how to send
  `agent_id` ([#98](https://github.com/nrynss/lambo/issues/98),
  [#99](https://github.com/nrynss/lambo/issues/99)). `lambo_derive`, its
  `concept.content` field and the server instructions say a concept is one
  fact, stated atomically and short, such as a decision with its reason, not
  a log line or a paragraph, with a good and a bad example;
  `lambo_record_action` says it is where activity goes. Every tool's
  `agent_id` description and the server instructions say to keep one stable
  id for an agent's whole life, never one per call, task or topic, so
  attribution stays whole; and that agents sharing an id share soft locks,
  so concurrent agents that must keep out of each other's edits need
  distinct stable ids (a model id plus a stable instance suffix). The
  published tool schemas change only in these descriptions; the golden is
  updated to match. Write acks now name the id the write is recorded under,
  as the last line of their first text block and as
  `structuredContent.agent_id` (both additive).
- The lease holder string now names the holder's boot and PID namespace
  ([#126](https://github.com/nrynss/lambo/issues/126)), each field only when
  the OS reports it (boot id on Linux and macOS, PID namespace on Linux).
  Readers accept both formats; a row written by an older Lambo parses as
  before. A lease refusal now says plainly that the holder process is gone
  only when the holder ran in this process's boot and PID namespace and its
  pid is not visible (with that match the host name is not compared);
  otherwise it keeps the hedged "looks gone" wording. A VM cloned from a
  snapshot, or a CRIU restore, keeps the boot id and the root PID namespace
  inode, so on such clones the plain wording is still only a hint. Lease,
  fencing and takeover are unchanged, and the hint stays advisory.
  In a mixed fleet, a 0.5.0 reader shows no liveness hint for a 0.6.0
  holder (it cannot parse the pid out of the new string); proxying between
  versions is unaffected, since the host still reads the same.
- **Load-bearing means "other work depends on this" (#36).** The ⚑ warning,
  inspect, the portal's dependents list, `saints`, Swarm canonization
  Stage 2 and Stage 3, budget demotion and the high-risk check now count the
  concepts that depend on a node: actions that named it in `depends_on`,
  concepts with a `Dependency` edge to it, and its `parent_of` children. An
  action that produced or modified a node no longer counts toward it there.
  `Causal` edges still count for the score's edge-type bonus and #29's GC
  protection; since #36 PR 3 they no longer count anywhere in the Solo
  score.
- A Venerable must pass Stage 2 again before Stage 3 can promote it, under
  both policies (Swarm since #36 PR 1, Solo since PR 3).
- The high-risk check reads a node's live dependent count instead of the
  stored blast-radius stamp. A node is high-value when it is Canonical or
  has more than five live dependents (Stage 3's bar); being Venerable is
  not enough on its own. The live count has no age floor, unlike Stage 3,
  and the edge that gives a node its sixth dependent is itself a fresh
  write, so passing five fires a high-risk warning at once. In the demo,
  agent B's recall carries eight warnings, as in 0.5.0: `auth middleware`
  (five dependents) is not high-value.
- The REST API fixture plants `user schema`'s eight fields as `parent_of`
  children, so it has 14 dependents (was 8). The demo's `user schema` reports
  15 (its nine children plus the six actions that depend on it; was 9).
- The second-`parent_of` refusal no longer says a second parent would zero
  the blast radius. The refusal itself is unchanged.
- The cloudops scripts read inspect's dependents list, and the client-side
  `check_single_source` guard is gone (Lambo refuses a second parent itself).
- **Inspect names a concept's latest demotion (#20).** `lambo inspect`
  and `lambo_inspect` end the canonization section with `last demotion
  <time>: budget` or `superseded by "..." (id ...)` for a concept that was
  ever demoted; concepts never demoted print as before. `lambo inspect`
  reads `canonization_supersede` from `lambo.toml`.
- **Supersessions count toward Solo's revert penalty (#20).** `revert_count`
  counts every Canonical -> None demotion, so with supersession on a
  superseded concept carries the same -3.0 per revert a budget-demoted one
  does.
- **Splitting a session keeps a supersession (#20, #33 D2).**
  `superseded_by` goes through the same per-target concept mapping as the
  rest of the row, and `lambo session split`'s importer writes the
  `reason` / `superseded_by` pair (it used to drop it, so the row reloaded
  as a budget demotion); the target digest covers the pair, so verify
  catches a destination that lost it.
- **The budget cut passes over concepts that are no longer Canonical
  (#20).** It used to take the first `overflow` ranked concepts and skip
  any that had moved, demoting fewer than the overflow; it now demotes the
  next Canonical one instead.
- **The fair-test fixture grew (#20).** `fixtures/session-fair-test.json`
  gains two supersession pairs; its dry-run golden counts six Canonicals
  instead of four, and no existing row's outcome moved.

### Fixed

- **A layer refuses an action text that is a relative path (#33 PR 4
  follow-up).** `lambo_record_action` writes its action text as a Resource,
  but a write into a shared layer checked only `produces`, `modifies` and
  `depends_on`, so an action named `README.md` was minted there. The
  action text is now checked like a target.

- **A huge configured window no longer panics the daemon cycle.** The
  conflict, staleness and high-risk detectors saturated an out-of-range
  window to chrono's maximum and then subtracted it from the clock, which
  overflowed and panicked. A window reaching past chrono's range now covers
  all of time (found in #19(c) review).

- SQLite session loads preserve persisted creation and close timestamps,
  including in immutable classification source fingerprints. Writable schema
  initialization converges these existing DDL columns on partial legacy
  session tables; classification does not migrate them.

- **A dependency question no longer anchors on a word fragment.**
  Substring matching picked `db` in `dbadmin`, and shortest-first picked
  `db` over a named `user db schema`. Under layered recall (#134), the wrong
  anchor also admitted a layer's traversal answer past its relevance floor.
  Anchors now match whole words after NFC normalization and per-character
  lowercase; Unicode letters, digits, combining marks and underscores are
  word characters, and internal hyphens join identifiers. An edge that is
  punctuation needs no word boundary on that side (`.env` matches in
  `config/.env`); `src/main.rs` needs boundaries on both word edges.
  Contained names are skipped, then the subject nearest after the question
  marker wins, with type and length breaking ties. Marker-overlapping
  clauses cannot hide the subject. Function-word concepts are skipped
  except uppercase acronyms explicitly written uppercase in the query.
  Queries over 16 KiB or candidates over 256 bounded occurrences refuse
  anchoring; containment uses a sorted sweep. A layer's anchor must agree
  with the caller's resolved subject; layers still answer when the caller
  resolves none. The security-group prose fallback is unchanged. No fixture
  or golden output changed.

- **A recall no longer comes back empty when its top hit is long (#130).**
  `context` keeps whole hit blocks while they fit `max_tokens` and stops at
  the first that does not. When that was the first block, the context was
  empty although `hits` held the answer, so a client reading only the text
  saw a miss. With the default budget of 500 tokens this hit any concept over
  about 1,700 bytes. Now the concept's text is cut at a character boundary
  and marked `…`, the block's label (type, canonical marker, score, id,
  blast radius) and, when they fit, its warning lines are kept, and a
  `[truncated: N tokens left out; lambo_inspect <id> for the full concept]`
  line follows. The marker counts toward the budget, nothing follows a
  truncated block, and a budget too small for the marker (about 22 tokens)
  still gives an empty context. Every recall whose first block fits renders
  byte for byte as before. The blended and the structural
  (dependency-question) recall share one budget cut now, so they behave the
  same.
  - The truncated hit carries `truncated_in_context: true` (absent on every
    other hit) in `lambo_recall`'s `structuredContent`, in the web portal's
    recall payload and on the `--ledger` recall line, and keeps
    `included_in_context: false`. The ledger's `canonical_marker` counts it
    when its label was kept.
  - The portal shows it as "Partly in context (truncated)", expanded, and
    does not list its warnings as excluded. In `lambo recall` and the portal
    text, warning lines that did not fit print above the context.

- **One bad text no longer fails other agents' writes on candle (#125).** The
  candle coalescer failed every caller in a batch when the batch's forward
  failed or panicked, so a write coalesced with a bad text by timing alone
  failed as a permanent refusal. A failed forward is now followed by a
  one-word canary forward: if the canary fails too, the device is at fault
  and every caller gets a transient error with no per-text retries;
  otherwise each text is rerun alone and only the bad one fails.
- **A vector-candidate lookup timeout no longer loses an acked write
  (#125 review).** The lookup ran under the same deadline as a derive's
  embeds, and its timeout was a store error, which the write queue settles
  `failed`, consuming the write's durable intent. It is now transient, like an
  embed timeout, and it has its own 15 s budget from when it starts, so a
  lookup timeout means the store did not answer (slow embeds that use up the
  call's budget fail as an ordinary embed-budget error instead): the receipt
  says `failed`, the intent stays durable, and the
  session's next serve replays it (nothing retries it within the session). If
  the lookup times out again at replay, the intent settles `failed` with a
  reason that says so, rather than holding the backlog on every restart;
  three in a row with nothing applied between stop the replay and leave the
  rest durable, so at most two writes are settled failed per attach when the
  store is slow. A derive also no longer starts an embed or a lookup once its
  deadline has passed.

### Performance

- **One embedder call per write (#125).** A hybrid derive or record_action
  now embeds all of its texts in one batched call instead of one call per
  concept, when the embedder batches (the candle adapter does; the HTTP
  adapters keep their one-at-a-time behaviour). Each write still plans,
  validates and commits on its own; a text the call could not embed is
  embedded alone, so one bad text fails only its own write. Measured with
  `mcp_concurrent.py` on an M3 Pro (candle on Metal, a store copy, 120 s),
  apply latency p50/p90: 51/71 ms against 64/94 ms on 0.5.0 at 8 agents, and
  70/134 ms against 113/189 ms at 16 agents; recall p99 better on the means
  (one 16-agent run regressed, 132.7 against 119.9 ms);
  0 failed and 0 dropped writes in every run. 0.5.0 did not show its earlier
  multi-second backlog in these runs, so this compares two unbacklogged
  queues. See `dev-diary/notes/perf-125-batched-embeds.md`.
- **Candle forwards in short, length-sorted chunks (#125).** A coalesced
  take now runs as forwards of at most 8 texts of similar length, so one long
  text no longer pads every other text in its batch. Measured on Metal: a
  16-wide batch with one 910-byte text took 1,280 ms padded and 312 ms as
  three chunks. Single embeds (a recall's query) are served before batched
  ones, and a request whose caller has stopped waiting is not forwarded.

## 0.5.0 (2026-10-12)

### Highlights

Measured on an Apple M3 Pro with the candle BGE-M3 embedder on Metal, against
copies of a real store (4,949 concepts for the concurrent runs). The
concurrent runs use `scripts/loadtest/mcp_concurrent.py` for 120 s with a
40/38/18/4 mix of recall, derive, record_action and stats. The method and the
aggregate files are in `evidence/0.5.0-acceptance/`.

- **Concurrent writers no longer fail (#116).** With 8 agents, 0.4.0 failed
  249 of 519 writes ("hybrid derive could not commit after 8 concurrent graph
  changes"). 0.5.0 applied 522 of 522 with none failed, and a write reached
  the graph 93 ms after its ack at p50 (146 ms at p90). With 16 agents, 0.5.0
  applied 1,999 of 1,999, with none failed or dropped. Apply latency at 16
  agents is still high (see Known issues, #125).
- **A derive's commit no longer stalls the session (#102).** The commit's
  write-lock hold (release build) fell from 6.8 ms to 16.5 µs at 10,000
  concepts, from 36.2 ms to 17 µs at 50,000, and from 168 ms to 21 µs at
  100,000. Every recall and write on the session used to wait behind it.
- **A proxying serve no longer loads the model (#31).** On Metal, the
  embedder of a `lambo serve` that becomes a proxy now takes about 4 MB
  instead of about 1.4 GB. The candle weight digest is cached, so a start
  with an unchanged model reads its identity in under 1 ms instead of
  hashing 1.1 GB.
- **Same write outcomes as 0.4.0.** A replay of 293 real write calls through
  0.4.0 and 0.5.0 gave identical write outcomes. One call that 0.4.0 failed
  on its 30 s I/O deadline, because it re-embedded on every replan, applies
  in 5 s on 0.5.0. With canonization switched off during the replay, the two
  final stores are field-identical, and a fixed-clock evaluation of them is
  byte-identical.
- **Cycles are refused (#116 review).** A `parent_of` pair or a
  `record_action` edge that would close a cycle in an acyclic relationship is
  refused with nothing written, and the caller is told why.
- **Honest durability and lease answers (#117, #118).** A write the close
  could not flush answers the new receipt state `close_unflushed` instead of
  "durable intent". The docs now say what a crash can lose. A lease refusal
  reports the lease row's facts instead of claiming the holder is alive.
- **CUDA 13.4 builds directly (#111).** `embed-candle-cuda` no longer needs
  `CUDARC_CUDA_VERSION=13030` to build against CUDA 13.4.

### Upgrading from 0.4.0

1. **No re-provision is needed.** No schema or migration changed since
   0.4.0, and no `lambo.toml` key was added. A 0.4.0 store attaches as it is.
   The toolchain is unchanged (Rust 1.99, edition 2024). A CUDA build
   against 13.4 can drop `CUDARC_CUDA_VERSION=13030`.
2. **Update library code.** The details are under Breaking (library API) and
   Changed.
   - `lambo::writeq::ReceiptAnswer` has a new variant, `CloseUnflushed`, and
     is now `#[non_exhaustive]`. A `match` on it outside this crate needs a
     wildcard arm.
   - `Embedder` gains `prepare` and `is_prepared`, both with defaults, so
     existing adapters compile unchanged. A wrapping embedder should forward
     both.
   - `CandleEmbedder::new` still loads eagerly. `CandleEmbedder::deferred`
     builds one that loads on `prepare`.
3. **Check these behaviour changes.**
   - **Cycle refusals.** A `lambo_derive` whose `parent_of` pairs would close
     a `Hierarchical` cycle is refused with "store error: parent_of would
     close a Hierarchical cycle (the hierarchy must stay acyclic); nothing
     was written". A `lambo_record_action` whose edges would close a Causal
     or Dependency cycle now says so ("store error: record_action would close
     a Causal or Dependency cycle ...; nothing was written") instead of the
     generic store error. Nothing from the call is written. A `parent_of`
     cycle the graph already shows is refused when the call is accepted;
     otherwise the refusal comes when the write is applied, so check the
     receipt. A durable write refused this way at replay settles `failed`,
     and the replay goes on.
   - **New receipt state `close_unflushed`.** A write still pending when the
     session closed answers `intent_durable` only once the close's final
     flush has completed. If that flush did not complete, it answers
     `close_unflushed`: the write may or may not have been saved, so recall
     before re-deriving. A client that switches on receipt states must
     handle it. There are now twelve states.
   - **`wait_ms` at close.** A `lambo_stats` `wait_ms` waiter on a write
     still pending at close is released when the close's final flush
     reports, so it can wait up to the close's flush bound. It used to be
     released at the queue quiesce.
   - **Crash durability.** The docs no longer say an acked write is durable
     at admission. A clean shutdown loses no acked write. A crash (SIGKILL,
     an OOM kill, power loss) can lose the writes acked since the last flush
     (`backend_flush_interval`, 1 s by default). Those writes are not
     replayed, and their receipts answer `restart_lost` on the next server.
   - **The candle model loads at attach.** With `[embedder] kind = "candle"`,
     the resolve now only identifies the artifact and reads its width from
     `config.json`. The weights reach the device once a serve has won the
     session's lease, inside the attach and before it serves. So an error
     loading the tokenizer or the weights now surfaces at attach rather than
     at startup. A corrupt or changed artifact (a truncated weight file,
     a missing tensor, a file that differs from the one the resolve
     identified) fails the attach permanently. A load that fails for lack of
     memory or a busy device is retried. A `hidden_size` that differs from
     `embedder.dim` is refused at resolve. `lambo serve-web` still loads the
     model at startup.
   - **Proxies and keep-warm.** A `lambo serve` that becomes a proxy, or is
     refused for a mismatched embedding contract, never loads the model.
     Keep-warm skips its touch until a session has loaded the model, so an
     HTTP serve that holds no session yet stays light.
   - **Candle identity cache.** The weight, `config.json` and
     `tokenizer.json` digests are cached under
     `$XDG_CACHE_HOME/lambo/candle-identity` (else
     `~/.cache/lambo/candle-identity`), created 0700. The first start of
     0.5.0 still hashes the 1.1 GB weight file once to fill the cache; later
     starts with unchanged files skip it. A changed file is hashed again. An
     unusable cache only costs the hash. There is no cache outside Unix.
   - **Lease refusal wording.** A refused lease no longer says the holder
     "is still refreshing it". It reports when the lease was last refreshed
     and when it expires. When the holder names this host and its pid is not
     visible here, it says the holder's process looks gone, hedged, and
     points to the takeover note. `lambo erase-session`, the HTTP erase and
     `recall-index backfill` no longer call the holder "a live writer". A
     script that matches the old text needs updating. Lease acquisition,
     fencing and takeover are unchanged.

### Known issues

- Write apply latency grows with concurrent agents
  ([#125](https://github.com/nrynss/lambo/issues/125)). Each hybrid derive
  embeds its own items one write at a time, so the embedder is the
  bottleneck. At 16 agents a write reaches the graph 7.1 s after its ack at
  p50 (12.3 s at p90), against 93 ms at 8 agents. Nothing fails or is
  dropped, and the queue drains about 5 s after load stops, but an agent
  that derives and then recalls will usually not see its own write unless it
  waits on the receipt.
- The lease holder string `agent@host#pid` does not identify a process
  across PID namespaces ([#126](https://github.com/nrynss/lambo/issues/126)).
  Containers on the host network share the host name, two hosts that both
  fall back to `unknown-host` match, and a pid can be reused after a reboot.
  So the "looks gone" hint in a lease refusal stays a hedge: a live holder
  can look gone. Nothing takes over automatically.
- A crash can lose the writes acked in the last flush interval (#117), by
  design. The write intent rides the write-behind log and reaches the store
  with the next flush (1 s by default). A clean shutdown loses none.
- Recall scores and the merge threshold are not calibrated per embedder
  ([#87](https://github.com/nrynss/lambo/issues/87)). They were tuned on
  BGE-M3. Under EmbeddingGemma 2, irrelevant vector hits score high and
  outrank the recent leg, and most paraphrases stay unmerged.
- Some live database tests run only by hand. CI's `postgres-live` job runs a
  fixed set, which does not yet include #60's live merge-freshness test.
  The `cockroach-live` job is disabled.
- There is no Windows binary
  ([#39](https://github.com/nrynss/lambo/issues/39)). v0.2.2 is the last
  release with one.

### Breaking (library API)

- `lambo::writeq::ReceiptAnswer` gained the variant `CloseUnflushed` (#117)
  and is now `#[non_exhaustive]`, so a later answer is not another breaking
  change. A `match` on it outside this crate needs a wildcard arm.

### Fixed

- `embed-candle-cuda` builds against CUDA 13.4 (#111). `cudarc` is now
  0.19.10, which knows 13.4; 0.4.0's knew versions only up to 13.3 and
  needed `CUDARC_CUDA_VERSION=13030` set for the build.
- The docs no longer say an acked write is durable at admission (#117). The
  write intent recorded at admission rides the write-behind log and reaches
  the store with the next flush (`backend_flush_interval`, 1 s by default). A
  clean shutdown loses no acked write; a crash (SIGKILL, an OOM kill, power
  loss) can lose writes acked since the last flush, which are not replayed
  and answer `restart_lost` on the next server. What was flushed replays.
  `mcp.mdx` now says so under `lambo_derive` and `lambo_stats`.
- A write the close deferred is answered `intent_durable` only after the
  close's final flush has completed (#117). It used to be answered during
  the queue quiesce, before that flush ran, so a close whose flush then
  failed, or a degraded or fenced session, had told a still-connected caller
  "durable intent" about an intent that never reached the store. Such a
  receipt now answers the new state `close_unflushed`: the write may or may
  not have been saved, so recall before re-deriving. A retried close whose
  flush completes upgrades it to `intent_durable`. The ledger writes a
  `close_unflushed` completion line for it, and `write_queue_deferred`
  counts only writes the close made durable. `scripts/loadtest/
  check_durability.py`, `mcp_concurrent.py` and `replay_parity.py`
  recognise the new answer. A `wait_ms` waiter on a write still pending at
  close is now released when the final flush reports (so up to the close's
  flush bound), not at the queue quiesce.
- A refused lease no longer claims the holder "is still refreshing it"
  (#118). A lease row cannot tell a live holder from one that crashed before
  its lease expired, so the refusal now reports the row's facts: when the
  lease was last refreshed and when it expires. When the holder names this
  host and its pid is not visible from here (Unix only, and never for the
  `unknown-host` fallback name), the refusal says its process looks gone,
  hedged because a host name is not a PID namespace, gives the time until
  the lease expires and points to the takeover note; `serve`'s budget
  refusal then ends "or have an operator take over" rather than "or stop
  the other holder". `lambo erase-session`, the HTTP erase and
  `recall-index backfill` refusals no longer call the holder "a live
  writer". Lease acquisition and
  fencing are unchanged, and nothing takes over automatically.
- **A `lambo serve` that becomes a proxy no longer loads the candle model
  (#31).** The resolve used to load the whole embedder (about 1.1 GB of
  Metal weights for BGE-M3) before the startup election, so every serve
  that lost it held a model it never embeds with until it learned its role.
  The candle embedder is now built in two steps: the resolve computes its
  contract identity (source and weight sha256), device and width, and the
  weights reach the device only once a serve has won the session's lease,
  inside the attach and before it serves. Measured on an M3 Pro: a proxying
  serve's embedder adds about 4 MB instead of about 1.4 GB. A session
  refused for a mismatched embedding contract no longer loads the weights
  either, and neither does an HTTP serve that holds no session yet:
  keep-warm skips its touch until a session has loaded the model. Holder
  startup and the first recall are unchanged, since the load still finishes
  before the serve answers its client. The load checks that the weight file,
  `config.json` and `tokenizer.json` are the ones the resolve identified and
  refuses to load changed files. A load that fails for lack of memory or a
  busy device leaves a pinned session retrying rather than failed.
- **The candle weight digest is cached (#31).** The contract identity hashed
  the 1.1 GB weight file on every start. The digest is now cached under
  `$XDG_CACHE_HOME/lambo/candle-identity` (else
  `~/.cache/lambo/candle-identity`), keyed by the file's path, size,
  modification and status-change times, device and inode, so a changed file
  is hashed again. The directory is created private (0700), and an entry
  another user could write is ignored. An unusable cache only costs a hash.
- Concurrent hybrid derives no longer starve each other (#116). A derive
  plans, embeds with no lock held, then commits. Its commit went ahead only
  if nothing at all had changed in the graph since it planned. Any other
  write in that window forced a replan, and each replan re-embedded every
  item. After 8 replans the write failed with "hybrid derive could not
  commit after 8 concurrent graph changes". With 8 concurrent agents, about
  a third of writes failed this way.
  - The commit now rechecks only what its plan read: the session's
    embedding contract, each item's canonical key and canonical match, and
    the concepts written since the plan that could change a semantic-merge
    choice.
  - A write on unrelated keys commits alongside.
  - A write that claims the same canonical key sends the derive round
    again, and the replan matches that concept instead of creating a
    duplicate.
  - A concept written since the plan that would win, tie or change the
    merge target also sends it round again. So does a change to the target.
  - A replan reuses every vector the derive has already embedded, so it
    makes no embedder call for them.
  - The recheck is bounded so it cannot hold the write lock for long; a
    derive over the bound plans again. Its last attempt checks with a much
    higher bound, so a large derive under a steady stream of unrelated
    writes still commits. One that cannot fails with "... more was written
    to the graph during each one than its plan can be rechecked against
    ...; split the call" rather than the old message.
  - For a single writer, derive outcomes are unchanged.
- A hybrid derive's commit no longer copies the whole session graph under
  the write lock (#102). The copy cost grew with the session (10.7 ms at
  10,000 concepts, 168 ms at 100,000) and every recall and write waited
  behind it.
  - The commit now writes in place and undoes every write if any step
    fails, so a failed derive still leaves the graph, its write-behind log
    and its epoch untouched.
  - Matching a canonical key, and the uniqueness check on a new concept,
    now use an index instead of scanning every concept.
  - The commit's write-lock hold is now about 20 µs at 10,000, 50,000 and
    100,000 concepts (release build, M3 Pro), down from 6.8 ms at 10,000
    and 36 ms at 50,000 measured the same way. Rechecking a plan under
    concurrent writes adds at most about 6 ms (about 180 ms on a derive's
    final attempt).
- A `parent_of` pair that would close a `Hierarchical` cycle is now
  refused, with nothing written, in both match strategies. Before, only a
  pair naming the same concept twice was refused. So `parent_of: [(a, b)]`
  followed by `[(b, a)]`, a chain `a -> b -> c` followed by `(c, a)`, or
  both directions in one call, wrote a cycle into a relationship the spec
  defines as acyclic (§5.7). The caller is told "store error: parent_of
  would close a Hierarchical cycle (the hierarchy must stay acyclic);
  nothing was written"; the pair is named only in the server log. It is
  refused when the call is accepted if the graph already shows the cycle,
  and otherwise when the write is applied (a write applied in between
  closed it).
- `lambo_record_action`'s refusal of an edge that would close a Causal or
  Dependency cycle now tells the caller so ("store error: record_action
  would close a Causal or Dependency cycle ...; nothing was written")
  instead of the generic "store error (the detail was logged
  server-side)".
- A durable write refused at replay because it would close a cycle
  (either kind) now settles `failed` on its own, and the replay goes on.
  Before, it stopped the replay as a session-wide fault, so every later
  durable write of the session stayed `pending_replay` until an operator
  intervened.
- `scripts/observability/dedup_rate.py` reported `sem.merged = 0` for every
  bucket (#112). It now reads `semantic_merged` and `reinforced` off the
  applied completion lines, shows `n/a` for a ledger from before 0.4.0 and a
  lower bound (`N+`) for one that spans the upgrade, and `--store` counts the
  Semantic edges created inside the ledger's derive window.
  `duplicates.py` marks partial figures the same way.

### Changed

- **The candle width check reads `config.json` (#31).** The resolve-time
  dimension check for `kind = "candle"` takes the width from the artifact's
  `config.json` (`hidden_size`) rather than from a loaded model, and now
  refuses an artifact whose `hidden_size` differs from `embedder.dim` at
  resolve instead of at its first embed. The store-authoritative checks
  (`store.vector_dim`, the store's vector width) are unchanged.
- **`Embedder::prepare` and `Embedder::is_prepared` (#31).** The `Embedder`
  trait has two new defaulted methods: `prepare` loads what an adapter
  deferred at construction, and `is_prepared` says whether that is done.
  `Memory` attaches await `prepare` once the lease is won; an adapter that
  overrides neither is unaffected. A wrapper embedder should forward both
  with the other methods. `CandleEmbedder::deferred`, `load`, `is_loaded` and
  `load_count` are new; `CandleEmbedder::new` still loads eagerly.
  `lambo serve-web` loads the embedder at startup, before it listens.

### Added

- `Graph::transaction`, `Graph::hierarchical_path` and
  `Graph::concept_by_key` (#102, #116), and `StoreError::is_cycle_refusal`.
  All are additive.
- Load-test harnesses in `scripts/loadtest/` (see its README):
  - `mcp_ab.py` (#109): a latency A/B between two serve builds on copies of
    one store, with per-path percentiles and a top-k overlap check.
  - `mcp_concurrent.py` (#120): N concurrent agents on a weighted
    recall/derive/record_action/stats mix, reporting aggregates, the
    server's `write_queue_*` counters after a drain, and each acked write's
    receipt outcome. Since #124 it paces its receipt queries
    (`--receipt-rps`, 40/s by default) and retries a rate-limited one, so a
    long run no longer counts most receipts as `query_error`.
  - `replay_parity.py` (#120): replays a store's recent real write calls
    through two builds and classifies every difference against a reason
    catalogue (`--reasons`).
- Evidence for this release in `evidence/0.5.0-acceptance/`.


## 0.4.0 (2026-10-11)

### Highlights

- **Images in memory (#22).** A new `embeddinggemma2` embedder (feature
  `embed-eg2`, carried by the released binaries) runs EmbeddingGemma 2 on
  llama.cpp's `llama-server`. It embeds text, and images too when the server
  is started with `--mmproj`, into one space. `lambo_derive_image` and
  `lambo derive-image` store an image concept, and `lambo_recall` and
  `lambo recall` search by an image or a client query vector. Every image is
  sent in one canonical form, a lossless PNG whose longer side is 768 px, so
  an image embeds nearly the same at any submitted size (the limits are
  under Added).
- **Multi-session `lambo serve` (#32).** One HTTP serve holds several
  sessions at `/mcp/s/{session}`. Each `[[serve.credential]]` token reaches
  only its own sessions. Sessions in a credential's reach attach on demand
  within the `[serve]` bounds. An operator can erase a session or list
  sessions over HTTP. A stdio serve takes its session from
  `[[serve.projects]]`.
- **Session erasure (#23).** `lambo erase-session` erases a whole session in
  one transaction on every store and leaves a tombstone that no writer can
  take over.
- **A multi-session read-only portal (#4, #92).** `lambo serve-web` serves an
  allowlist of sessions. `[[web.credential]]` gives each token its own read
  scope, and the page offers a session picker. Without a credential it checks
  `Host` against DNS rebinding. It also sends `nosniff`, and its page carries
  a strict Content-Security-Policy.
- **Fresh and young memory ranks fairly (#79, #95).** A concept the daemon
  has not scored yet now ranks by query relevance instead of below older
  noise. In a session younger than 10 minutes, recency uses a 10-minute
  floor, so a scheduler stall can no longer flip two scores.
- **A 4 MiB request cap on every transport (#101).** Stdio and the session
  endpoint now refuse a request over 4 MiB before parsing it, as HTTP
  already did.
- **Merges stay fresh on PostgreSQL and CockroachDB (#60).** A paraphrase
  derived seconds after the original now merges into it while the flush
  lags, instead of becoming a permanent near-duplicate.
- **An optional Elasticsearch recall tier (#18).** `[recall] kind =
  "elastic"` (feature `recall-elastic`, carried by the released binaries)
  mirrors each flush to an index that serves recall's vector leg. The store
  stays the source of truth.
- **Faster recall on SQLite (#8, #14).** The session holder ranks vectors
  from memory: warm recall p50 went from 219 ms to 4.3 ms on a
  3,600-concept session. A repeated query reuses its cached vector.

### Upgrading from 0.3.0

1. **Re-provision every store.** Run `lambo provision` before this build
   attaches. Stores gain a `concepts.embedding_source` column (#22), and the
   preflight refuses an unprovisioned store by name. Provisioning only adds
   the column (see Breaking).
2. **Building from source needs Rust 1.99 or newer.** The crate also moves to
   edition 2024 (#42).
3. **Update library code.** Struct literals and exhaustive matches break;
   `..Default::default()` or a wildcard arm fixes most of them. The details
   are under Breaking.
   - `RecallParams`: `image`, `query_vector`; it now derives `Default`.
   - `Concept`: `embedding_source`.
   - `Config` and `EmbedderConfig`: `accept_client_vectors`.
     `EmbedderConfig`: `images`.
   - New enum variants: `EmbedderKind::EmbeddingGemma2`,
     `WriteKind::DeriveImage`, `WriteIntentPayload::DeriveImage`,
     `ReplayBlockReason::ImageConfig`, `LamboError::ImageIdTaken` and
     `EmbedError::Unsupported`. `EmbedError` is now `#[non_exhaustive]`.
   - `LamboFile`: `serve`. `ServeOptions`: `sessions`, `bounds` and
     `credentials` (`ServeOptions::new` fills all three).
   - `lambo::cli::serve_web::Args`: `sessions`, `allowed_hosts` and
     `credentials`. `lambo::config::WebConfig`: `list_sessions`,
     `inherit_serve_credentials` and `credentials`.
   - `Embedder` and `GraphStore` gain methods with defaults, so existing
     adapters compile unchanged (see Added). Two caveats:
     - A wrapping embedder should forward `embed_query`, `modalities` and
       `embed_image`.
     - `GraphStore::erase_session` refuses by default.
4. **New `lambo.toml` keys.** All of them are optional, and 0.3.0 refuses a
   file that has `[serve]` or `[web]`. See Added and the configuration
   reference.
   - `[serve]`: `sessions`, `default_session`, `max_attached`,
     `attach_concurrency`, `idle_detach_secs` and `per_session_rps`.
   - `[[serve.projects]]`.
   - `[[serve.credential]]`: `name`, `token_env`, `sessions`,
     `session_prefix`, `create`, `erase` and `admin`.
   - `[web]`: `sessions`, `allowed_hosts`, `view_ttl_ms`,
     `max_loaded_sessions`, `load_concurrency`, `recall_concurrency`,
     `list_sessions` and `inherit_serve_credentials`.
   - `[[web.credential]]`: `name`, `token_env`, `sessions` and
     `session_prefix`.
   - `[embedder]`: `kind = "embeddinggemma2"` with `url`, `dim`, `model` and
     `images`.
   - `[embedder] accept_client_vectors`, also set by
     `LAMBO_ACCEPT_CLIENT_VECTORS`.
   - `[embedder] api_key_env` for `bge_m3` and its `openai` alias (#21).
   - `[recall]`: `kind = "elastic"`, `url`, `api_key = { env = ... }`,
     `index_prefix`, `refresh` and `timeout_ms`.
5. **Check these behaviour changes.**
   - **Portal `Host` check.** `lambo serve-web` with no credential now
     answers `403` to any `Host` other than `localhost`, `127.0.0.1` or
     `[::1]`. A reverse proxy that forwards its public name as `Host`
     (Caddy's default) must pass that name with `--allowed-host` or
     `[web] allowed_hosts`. An exhibit launched by
     `scripts/aws-infra/launch_exhibit_ec2.py` before this release needs the
     user-data edit given under Breaking, or a relaunch.
   - **Portal security headers.** Every routed response carries
     `X-Content-Type-Options: nosniff`. The HTML page also carries a
     Content-Security-Policy that allows no inline script or style, so a
     proxy that injects either into the page is blocked.
   - **4 MiB cap on stdio.** A stdio request over 4 MiB gets JSON-RPC error
     `-32600` instead of reaching the tool. Split a large `lambo_derive`
     batch into smaller calls.
   - **HTTP `lambo serve` routes and auth.**
     - It serves exactly `/mcp` and `/mcp/s/{session}`, so drop a trailing
       slash from `/mcp/`.
     - Once any `[[serve.credential]]` is configured, loopback requests need
       a token too.
     - `--rate-limit-rps` applies per credential.
   - **Recency in young sessions (#95).** Recency scores change in sessions
     younger than 10 minutes. Sessions of 10 minutes or more score bit for
     bit as before.
   - **Cold mode (#79).** While a relevant concept is still unscored, that
     recall ranks every hit by `w_query` × query relevance. Recall lines in
     `serve --ledger` carry `cold_start`.
   - **Receipts and error text.** A hybrid `record_action` receipt reads
     `(M embedded)`. `lambo.toml` errors no longer quote values, and a parse
     error reads `(line N, column M)`.
   - **Shutdown watchdog (#40).** Set a supervisor kill timeout above 20 s;
     30 s is recommended.
6. **EmbeddingGemma 2 uses the `lambo-eg2-v2` profile.** Its contract model
   defaults to
   `ggml-org/embeddinggemma-2-GGUF@bfcd2987/Q8_0;prompts=lambo-eg2-v2`. Use
   `llama-server` b11452 or later, with `--mmproj` for images, and these
   flags: `--image-min-tokens 280 --image-max-tokens 280 --batch-size 8192
   --ubatch-size 8192`. The full command line is in `lambo.example.toml`.
   `lambo-eg2-v1` was never released, so there is nothing to migrate.
7. **One-way changes.**
   - Going back to 0.3.0 is loud by design: 0.3.0 cannot read an unapplied
     image write intent, so it fails to load that session.
   - `lambo re-embed` over image concepts needs `--drop-image-vectors`.
     That nulls their vectors until each image is derived again.
   - Erasing a session is permanent. Reusing an erased id takes a
     deliberate operator UPDATE.
   - Never delete a lease row. A release now keeps the row and its fencing
     token, and the operator override is an UPDATE.
   - Existing canonical keys are not rewritten (#25).
8. **Backfill vectors that 0.3.0 skipped.** Under the hybrid strategy (the
   default), 0.3.0 stored a concept created only as a `parent_of` end with no
   vector, so recall can reach it by keyword but not by meaning. 0.4.0 embeds
   these ends on write but does not go back for old ones. With the writer
   stopped, run `lambo re-embed --missing-only --session <id> --agent <id>`.
   It embeds only the text concepts that have no vector and leaves every
   other vector and the session contract alone. It skips image concepts
   without a vector and reports how many; deriving each image again
   restores its vector. To check first, `lambo_stats` reports the gap as
   `concept_count` minus `embedded_concepts`, which counts image concepts
   too.

### Known issues

- Recall scores and the merge threshold are not calibrated per embedder
  ([#87](https://github.com/nrynss/lambo/issues/87)). They were tuned on
  BGE-M3. Under EmbeddingGemma 2, irrelevant vector hits score high and
  outrank the recent leg, and most paraphrases stay unmerged.
- Hybrid derive clones the whole session graph under the write lock on every
  commit ([#102](https://github.com/nrynss/lambo/issues/102)). The clone
  took about 10.7 ms at 10k concepts, 60 ms at 50k and 168 ms at 100k, and
  each recall and derive on the session waits for it.
- Some live database tests run only by hand. CI's `postgres-live` job runs a
  fixed set, which does not yet include #60's live merge-freshness test.
  The `cockroach-live` job is disabled.
- There is no Windows binary
  ([#39](https://github.com/nrynss/lambo/issues/39)). v0.2.2 is the last
  release with one.

### Breaking

- `RecallParams` (the `lambo_recall` parameters, re-exported from
  `lambo::mcp::server`) gains two public fields, `image: Option<WireImage>`
  and `query_vector: Option<WireQueryVector>` (#22 PR 6), so code that
  builds it with a struct literal must add `image: None, query_vector:
  None`, or end the literal with `..Default::default()`: `RecallParams`
  now derives `Default`, so the next optional field will not break such a
  literal again. Deserializing it, and its published schema, are
  unaffected.
- `Concept` gains a public field, `embedding_source: Option<EmbeddingSource>`
  (#22). Code that builds a `Concept` with a struct literal must add
  `embedding_source: None`; code that reads or deserializes one is
  unaffected (the field is serde-defaulted and omitted when `None`, so
  fixture JSON and every output that prints a concept are unchanged).
- Stores gain a nullable `concepts.embedding_source` column (#22). An
  existing SQLite, Postgres or Cockroach store must be re-provisioned with
  `lambo provision` before this build attaches: the column preflight refuses
  it by name until then, as it did for `human_confirmed`. Provisioning only
  adds the column; existing rows read `NULL`, meaning embedded from their
  own content.
- `WriteKind` and `WriteIntentPayload` each gain a `DeriveImage` variant
  (#22), so library code that matches either exhaustively needs the new arm.
  An unapplied image intent is unreadable to an older build, which fails to
  load the session rather than replay it without its vector (design risk R5:
  a downgrade is loud). A settled image intent (applied or failed) keeps
  only its outcome: the store overwrites its payload with an empty text
  derive, so its vector does not outlive it and an older build loads it.
  `Graph::reembed_all` now leaves
  image concepts out of its coverage rule and refuses while one carries a
  vector; `Graph::reembed_all_dropping_image_vectors` is the variant that
  nulls them.
- `ReplayBlockReason` gains a variant, `ImageConfig` (#22), and the
  `write_queue_replay_blocked` stat a value, `"image_config"`: a durable
  image intent replayed by a process whose strategy is not `hybrid` or
  whose store has no vector search stops the replay with that reason and a
  log line saying what to change, rather than the generic `"other"`.
- `EmbedError` gains a variant, `Unsupported` (#22): an embedder refusing a
  kind of input it cannot embed at all, such as an image sent to a text-only
  model. `is_transient()` classes it as permanent. `EmbedError` is also now
  `#[non_exhaustive]`, so library code that matches it outside this crate
  needs a wildcard arm (or can call `is_transient()`), and later variants
  will not break it again. Code that implements `Embedder` is unaffected (see
  Added). The new `ImageMime` enum is `#[non_exhaustive]` from the start.
- `LamboFile` gains a public `serve: ServeConfig` field (#32). Code that
  builds a `LamboFile` with a struct literal must add
  `serve: Default::default()`; code that parses one is unaffected.
- `ServeOptions` gains a public `sessions: Vec<String>` field (#32, fourth
  part): every session the serve pins, with `session` the default among them.
  Code that builds `ServeOptions` with a struct literal must add it
  (`sessions: vec![session.clone()]` keeps one session);
  `ServeOptions::new` fills it. `lambo serve --session` is now a repeatable
  flag.
- `ServeOptions` gains a public `bounds: SessionBounds` field (#32, sixth
  part): the `[serve]` bounds on attached sessions. Code that builds
  `ServeOptions` with a struct literal must add `bounds:
  SessionBounds::default()` (or `SessionBounds::from_config(&file.serve)`);
  `ServeOptions::new` fills the defaults.
- An HTTP `lambo serve` with a credential that reaches past its pinned
  sessions (a `session_prefix`, or an unpinned name) now attaches those
  sessions on demand (#32, sixth part), where before such a request got
  the `404`. Such a serve, even with one pinned session, no longer runs the
  startup election and does not exit on a lost lease: only the session that
  lost it is detached. A serve whose credentials reach only the pinned
  sessions (the legacy token, the implicit `local`, or exact pinned names)
  is unchanged.
- `lambo serve --transport http` serves exactly `/mcp` and
  `/mcp/s/{session}` (#32). A request to any other path under `/mcp/`
  (which reached the one session before, because the service ignored the
  path) gets a plain 404 now. That includes `/mcp/` with a trailing slash:
  a client configured with `http://host:port/mcp/` must drop the slash.
- `lambo serve --transport http` enforces `[[serve.credential]]` (#32,
  fifth part). A loopback serve whose `lambo.toml` configures any credential
  no longer accepts a request without a token: every request must present
  one of the configured tokens (or `LAMBO_AUTH_TOKEN` / `--auth-token`) and
  reaches only that credential's sessions. A loopback serve with no
  credential and no token is unchanged. `ServeOptions` gains a public
  `credentials: Vec<ServeCredential>` field; code that builds `ServeOptions`
  with a struct literal must add `credentials: Vec::new()` (`ServeOptions::new`
  fills it).
- With several credentials, `--rate-limit-rps` applies per credential and
  each credential may hold at most `--max-sessions` divided by the number of
  credentials (rounded down, at least 1) MCP sessions (#32, fifth part). A
  serve with one credential (a legacy token alone, or none on loopback)
  keeps its old limits. A configured or legacy token with surrounding
  whitespace, a byte outside printable ASCII or more than 4096 bytes now
  refuses the start (exit 2); a request with two `Authorization` headers
  gets `401`. An `initialize` counts against the cap and the share whenever
  it would mint an MCP session: one carrying `Last-Event-ID`, or an
  `Mcp-Session-Id` that is not visible ASCII, no longer slips past them, and
  initializes arriving together can no longer overshoot either. The MCP
  session is attributed to its credential even if the client disconnects
  before the response, and a client that disconnects from a sessionless
  request (a per-request-protocol call) cancels it, as rmcp does. The body
  of a session-opening request must arrive in full within 30 s (`408`
  otherwise), and one still arriving holds no slot of the session cap; a
  chunked one is held to the same 4 MiB as a declared one. Other requests'
  bodies are not read before routing. Only an `initialize` counts against
  the cap while in flight, so parallel sessionless calls (per-request
  `tools/call`, `server/discover`) are no longer refused at a credential's
  share.
- A `LAMBO_AUTH_TOKEN` that is set but not valid UTF-8 refuses the start of
  `lambo serve --transport http` and `lambo serve-web` (exit 2, naming the
  variable) instead of being read as unset. A stdio `lambo serve` ignores
  `LAMBO_AUTH_TOKEN` and `--auth-token` again whatever their value: since the
  stricter checks above, a stray token they refuse had made it exit 2.
- Minimum supported Rust is now 1.99 (`rust-version = "1.99"` in
  `Cargo.toml`; there was none before), and the crate moves from edition 2021
  to edition 2024. The pinned toolchain moves from 1.97.1 to 1.99.0, and CI and
  the release workflow install it directly. Building from source, including
  `cargo install lambo`, needs Rust 1.99 or newer (#42). The edition change
  alters no behaviour: every drop-order site the migration lints flagged was
  reviewed and none moves a lock release, and formatting stays on the 2021
  style edition for now.
- Canonical keys change for text containing some invisible codepoints (#25,
  re-landing review finding V1, which was fixed on 2026-08-15 and then lost
  the same day). Stored concepts keep the keys they were written with; nothing
  is re-keyed on load, so every existing store still loads and its uniqueness
  check cannot newly collide.
  - The Mongolian free variation selectors `U+180B`-`U+180D` and `U+180F` are
    still accepted in content but are now stripped from canonical keys. A
    concept already stored with one keeps its old key, so a new derive of the
    same text no longer matches it. That derive creates a new concept, or merges
    into an existing plain-text concept with the stripped key, and the old row
    is left out of future matching.
  - Text containing the unassigned `Default_Ignorable_Code_Point` codepoints
    `U+2065`, `U+FFF0`-`U+FFF8`, `U+E0080`-`U+E00FF` and `U+E01F0`-`U+E0FFF` is
    now refused wherever a surface size-checks text: concept and action
    content, inspect focus, recall query, and agent and session ids.
    Stored content holding them still loads and renders, but the same text can
    no longer be submitted again.
  - **Operator action:** none expected. The lambo dogfood store (3,966 concepts)
    held none of these codepoints in content or keys when checked on
    2026-10-08. A store that does hold them can be found by comparing each
    stored `canonical_key` with one recomputed from its content.
- Under the hybrid strategy (the default) an applied `record_action` receipt
  now reads `recorded action: N concept(s) created (M embedded), E edge(s)`
  and its JSON carries `embedded`, as a hybrid `derive` receipt does. Under
  `canonical` the sentence and JSON are unchanged. A client that parses the
  sentence must accept the optional `(M embedded)`;
  `scripts/loadtest/check_durability.py` now does.
- Hybrid `derive` refuses more inputs, each with a `Config` error and nothing
  written, because `parent_of` ends are now embedded (below):
  - a `parent_of` end the call creates whose origin-framed context is over
    16 KiB, the rule the call's own concepts already had;
  - a call whose only new concepts are `parent_of` ends, when the session's
    embedding contract does not match the live embedder (such a call used to
    apply keyword-only);
  - a call that would embed more than 256 items (`MAX_HYBRID_EMBEDS`): new
    concepts plus the `parent_of` ends it creates. On the asynchronous MCP path
    this is refused at the call, not on the receipt. Split the call. A store
    without vector search embeds nothing and is not limited.

- `LamboError` gains a variant, `ImageIdTaken(String)` (#22 PR 4): an
  image derive refused because a text concept already holds the image's
  caption and id. It replaces the `Embed` refusal PR 3 used for that case, so
  library code that matches `LamboError` exhaustively needs the new arm. Its
  only field is the caller's image id, and every surface shows it with the
  fix (choose another image id); the ledger's `error_kind` for it is
  `"image id taken"`.
- `Config` and `EmbedderConfig` each gain a public field,
  `accept_client_vectors: bool` (#22 PR 4). Code that builds either with a
  struct literal must add it (or use `..Default::default()`); both default to
  `false`, and `lambo.toml` files are unaffected.
- `EmbedderKind` gains a variant, `EmbeddingGemma2` (#22 PR 5), so library
  code that matches it exhaustively needs the new arm. `EmbedderConfig`
  gains a public field, `images: Option<bool>`; code that builds one with a
  struct literal must add `images: None` (or use `..Default::default()`).
  `lambo.toml` files are unaffected.

- `lambo serve-web` checks `Host` while no credential is configured (#4
  PR 2, a DNS-rebinding fix, see Fixed): no `LAMBO_AUTH_TOKEN` or
  `--auth-token`, no `[[web.credential]]`, nothing inherited (PR 3). An
  unauthenticated window reached under any name other than `localhost`,
  `127.0.0.1` or `[::1]` now answers `403`: a reverse proxy that forwards
  its public name as `Host` (Caddy's default) must pass that name with
  `--allowed-host` (or `[web] allowed_hosts`). A window with any credential
  accepts any `Host`, as before.
  `scripts/aws-infra/launch_exhibit_ec2.py` now does: with `--hostname` the
  service passes `--allowed-host <hostname>`, and with `--self-signed` Caddy
  sends the upstream address as `Host`. An exhibit launched before this
  change keeps its old user data, so before it runs a build with the check,
  add `--allowed-host <hostname>` to the `exec` line of
  `/usr/local/bin/lambo-serve-web` (self-signed: add
  `header_up Host {upstream_hostport}` under `reverse_proxy` in
  `/etc/caddy/Caddyfile`), or relaunch it.
- `lambo::cli::serve_web::Args` gains `sessions: Vec<String>` and
  `allowed_hosts: Vec<String>` (#4 PR 2). Code that builds it with a struct
  literal must add both (`Vec::new()` keeps one session and no extra host).
  `lambo serve-web --session` is now repeatable and no longer required when
  `[web] sessions` names one; with neither it still exits `2`, after reading
  `lambo.toml`.
- `lambo::cli::serve_web::Args` gains `credentials: Vec<WebCredential>`, and
  `lambo::config::WebConfig` gains `list_sessions`,
  `inherit_serve_credentials` and `credentials` (#4 PR 3). Code that builds
  either with a struct literal must add them (`Vec::new()` and `false` keep
  today's behaviour; `WebConfig` also takes `..Default::default()`). Code
  that parses `lambo.toml` is unaffected.
- A `lambo.toml` with `[[web.credential]]`, or with `[web]
  inherit_serve_credentials = true` beside `[[serve.credential]]`, makes
  `lambo serve-web` require a bearer token on every request, loopback
  included, and turns its `Host` check off (#4 PR 3), as one token does
  today. Without either key nothing changes.
- A `LAMBO_AUTH_TOKEN` or `--auth-token` longer than 4 KiB refuses the start
  of `lambo serve-web` (exit 2, naming the bound, never the value) (#4 PR 2).
  The window now authenticates through the shared credential set, which
  refuses a longer presented token before comparing, so such a token could
  never have been accepted. So does one with leading or trailing whitespace
  or a byte outside printable ASCII, which no request can present (the
  presented credential is trimmed, and such a header value is unreadable),
  so the window used to answer every request `401` with no hint why. The
  rule and its messages are now one validator shared with `lambo serve`.
  A request carrying two `Authorization` headers now gets the `401`, as
  `lambo serve` answers it; before, the first header decided.

### Changed

- `lambo serve-web` sends two security headers (#92). Every response the
  router answers, including a Host `403`, a bearer `401`, the uniform
  `404`, a `405`, a `308`, `/healthz`, JSON and the assets, carries
  `X-Content-Type-Options: nosniff`. Hyper's own replies to a request it
  cannot parse (a malformed request line, a `431` for oversized headers)
  never reach the router and carry neither header. The HTML page (`GET`
  and `HEAD` of `/` and `/s/<session>/`) also carries
  `Content-Security-Policy: default-src 'none'; script-src
  'self'; style-src 'self'; connect-src 'self'; img-src 'self'; font-src
  'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none';
  object-src 'none'`. `img-src` is `'self'` only: the page has no image,
  no CSS `url(` and no `data:` URL, so the draft's `data:` is not in the
  policy. There is no `'unsafe-inline'` and no `'unsafe-eval'`. JSON, the
  assets, `/healthz`, redirects and errors do not carry the policy.
  Relative to the commit this change is based on, the responses compared
  in `dev-diary/notes/feature-92-portal-csp.md` match apart from these two
  headers, and the layer does not rewrite bodies.
- Daemon recency in a session younger than 10 minutes no longer treats that
  short span as the whole `[0, 1]` range (#95). The denominator is
  `max(span, 10 minutes)` in integer milliseconds, clamped to `[0, 1]`, so a
  stall of tens of milliseconds cannot flip a real query gap. A session at
  least 10 minutes long scores bit-for-bit as before, including one whose
  span is exactly 10 minutes. Garbage-collection eviction recency is
  unchanged. A session with no interactions scores recency `1.0`, as
  before. `lambo demo` keeps a 10ms wall pause and widens its script clock
  to 60 seconds a step. Each close also reads that clock, and two closes
  come before act III, so the twelve interactions are calls 0–8, 10, 11
  and 13: a 13-minute span, above the floor, with the positions the old
  10ms step gave them. The demo's recency values, P90 candidate set,
  printed GC headroom and recall output are what they were. Because the
  script clock now spans minutes, the demo's `conflict_recency_window` is
  30 seconds plus that span (810 seconds), so agent B's recall still
  carries all eight warnings, including its own conflict lines on `redis
  backend` and `middleware/session.rs`.

- A tool call that fails because a vector read refused its probe (the
  session's embedding contract changed mid-query, or the vector width
  differs) now tells the caller to re-check the session's embedding
  contract (`lambo_stats`) and retry, instead of a bare `store error (the
  detail was logged server-side)` (#22 PR 6 review). The text is fixed and
  echoes nothing from the refusal; the class, and the ledger's
  `error_kind`, stay `store error`. A recall by image or query vector is
  where this is usually seen, since it fails rather than degrade.

- `lambo_recall`'s published schema changes additively (#22 PR 6): two
  optional properties, `image` and `query_vector`, and `query` is no longer
  in `required` (it gains `"default": ""` and a description saying it is
  required unless an image or a query vector is sent; the server still
  refuses a call with none of the three). The tool-list golden is updated
  for `lambo_recall` only; the other seven schemas are byte-identical.
  `lambo recall --query` is likewise optional beside `--image` or
  `--query-vector-json`. A `lambo_recall` call with no `query` (and neither
  of the two) now gets a tool error (`isError`), `query must be a
  non-empty string (or send image or query_vector)`, where before serde
  refused it as a JSON-RPC invalid-params error (`missing field query`).
- `lambo serve-web` serves an allowlist of sessions (#4 PR 2): the ordered
  union of the repeatable `--session` and `[web] sessions`, each at
  `/s/<session>/` (data routes under `/s/<session>/api/...`), the first also
  at the unscoped `/` and `/api/...`, which answer exactly as before. There
  is no store discovery. With more than one session every name must be 1 to
  128 bytes of `[A-Za-z0-9._:-]` (exit 2 naming the one that is not); one
  session keeps `--session`'s looser rule. A session that is not served, a
  malformed, percent-encoded or oversized id and an unrouted path answer the
  same empty `404` on every method, before any store read; with any
  credential configured the `401` comes first and is the same for every
  id. A request other than `GET` or `HEAD` on a served
  session's route is `405` (`HEAD` is answered like `GET`). A served session never written, or erased, is an
  empty page (`200`). The scoped page carries `no-store` and
  `Referrer-Policy: same-origin`. Startup prints one more line, naming the
  credential and how many sessions it reads. The page's script fetches
  relative `api/...` URLs, so the page at `/s/<session>/` reads that
  session and the page at `/` the default; `GET` or `HEAD` of
  `/s/<session>` without the slash is a `308` to `/s/<session>/` (the query
  kept), so the relative URLs resolve under it. (#4 PR 4 added the page's
  session picker.) The page sends no `Authorization` header, so with any
  credential configured a plain browser cannot open it at all: it needs a
  proxy that adds the header for each user (design 4.4; a login flow is
  out of scope).
- `lambo.toml` `[serve]` `attach_concurrency`, `idle_detach_secs` and
  `per_session_rps` are enforced by an HTTP `lambo serve` (#32, sixth
  part), so the startup notice no longer names them; none applies to a
  stdio serve, which does not name them either. The notice is now logged
  only by an HTTP serve whose table sets `[[serve.projects]]`.
- The startup warning about credentials (#32, fifth part) now names a
  credential without `create` that reaches sessions the serve does not pin
  (#32, sixth part): it attaches one only once the session exists. The
  warnings about unpinned names being unreachable are gone, since they are
  reachable on demand.
- Every session of an HTTP serve with several sessions, or with sessions
  attached on demand, draws its own request bucket at `[serve]
  per_session_rps` (default `--rate-limit-rps`, burst twice that) after the
  credential's (#32, sixth part); a request over it gets `429` with
  `Retry-After: 1`, as the credential's limit answers. A serve of one
  session that attaches nothing on demand draws one only when
  `per_session_rps` is set, so it answers as before, each credential at its
  full `--rate-limit-rps`.
- A multi-session `lambo serve` whose pinned session was erased now starts
  and serves the other sessions, answering the erased one with the erased
  error (MCP error `-32003` to a `POST` of one JSON-RPC request with an
  `id`, `initialize` included; `410` to anything else); it used
  to refuse to start. A pinned session found erased on a background retry
  answers the same, instead of the `503` for a session that needs an
  operator (#32, seventh part). An on-demand session found erased (#32,
  sixth part) gets the same answer, where it got `410` alone.
- `lambo serve-web` reads each session it serves through a shared
  per-session view (#4 PR 1). Every request and every open tab reads one
  load of the session until it is older than `[web] view_ttl_ms` (1.5 s by
  default, the page's poll interval), so the store sees about one load per
  session per 1.5 s however many tabs are open, and concurrent requests for
  a stale view share one load. So the page is staler than before: it can
  show durable state up to `view_ttl_ms` older than a fresh store read
  would (`0` reloads on every request); the writer-published flush lag is
  still read on every poll. An erased session's content stays at most one
  `view_ttl_ms`.
  Startup checks the store schema and no longer loads the session: a store
  error other than an unprovisioned schema now shows on the first request
  rather than at startup, and the embedding-mismatch warning is printed at
  the session's first load, naming the session. Routes, payloads, status
  codes and `no-store` are otherwise unchanged; `/api/recall` validates its
  arguments before touching the store, as before.
- A hybrid derive whose embedding text would exceed 16 KiB is refused when
  it is called, not on its receipt (#74): each new concept and `parent_of`
  end is embedded framed with the whole call's text, so on a store with
  vector search a concept sent alone may be at most 8,189 bytes.
  `lambo_derive` and `lambo_derive_image` refuse it as a bad parameter,
  `lambo derive` and `derive-image` as a usage error, and `Memory`'s derive
  calls with `LamboError::Config`, each naming the part that is too long.
  The check runs before matching is known, so an over-long concept that
  would have matched is refused too. The `lambo_derive` tool description
  states the limit.
- `lambo_derive`, `lambo_record_action`'s `action`, `lambo derive`
  (`--content`, `--concept`) and `lambo record-action --action` refuse text
  holding a token that reads exactly `[image:<id>]` (a valid image id) once
  canonicalized, the way the concept key reads it (#22 PR 4). Prose that only
  mentions `[image:` is accepted. Only `lambo_derive_image` builds that
  suffix; a text concept holding it could take an image's identity before the
  image is derived.
  References (`parent_of` ends; `produces`, `modifies`, `depends_on`) still
  accept it, since naming an image concept's content is how a text write
  links to it.
- A write that fails because its image id is taken now says so, with the
  fix and the caller's image id, on the tool error, on the receipt and after
  a replay, instead of "embedding error (the detail was logged
  server-side)" (#22 PR 4). Every other failure reads as before.
- `lambo_stats` (and the I2 heartbeat payload) gains `embedding_contract`
  and `embedding_modalities`, and its text summary an `embedding:` line
  (#22 PR 4). Additive.
- A `[[serve.projects]]` `path` must now be absolute or start with `~/` (or
  be `~`); a relative path or `~user` is refused when `lambo.toml` is read,
  naming the entry (#32).
- The write queue's probe log lines (`write queue: bounds are static ...`
  and `the embedder could not be probed`) gain a `scope` field, `session`
  or `process`, beside the `session=<id>` they already carried (#32).
  `lambo serve`'s probe is process-wide now: with `scope=process` the
  figures are the embedder's for every session in the process, and
  `session` names the session whose attach started the probe (in a
  one-session serve, its session, as before). The failure warning says
  who goes without probe telemetry. Filters on `session=` keep matching.
- `lambo.toml` parse errors no longer quote the offending line. They give
  the parser's message and a line and column instead, so a misspelled key
  next to a secret (a DSN with a password, say) no longer prints the secret
  into a startup log. A script that matched the old `TOML parse error at
  line N` text must match `(line N, column M)` instead.
- An unknown `[store] kind` or `[embedder] kind` (in `lambo.toml` or
  `LAMBO_STORE` / `LAMBO_EMBEDDER`) no longer quotes the value: the error
  lists the accepted kinds with `(value not shown)`. A wrong-typed or unknown
  enum value in `lambo.toml` reads `string (value not shown)` or
  `unknown variant (value not shown)`, and an unknown `promotion_policy` is
  quoted only when it is a short word. A DSN or token pasted under the wrong
  key no longer reaches a startup log.
- `lambo.toml` `[serve]` `sessions`, `default_session` and `max_attached`
  are enforced by an HTTP `lambo serve` (#32, fourth part). The startup
  notice reads `[serve] sets keys this serve ignores` and
  names only keys the serve does not act on; after the sixth part that is
  `[[serve.projects]]` on an HTTP serve (only a stdio serve reads it, #32
  eighth part), and it is not logged for a table that does not set it.
  With several sessions, `--ledger-heartbeat` writes one `stats` line per
  session per interval.
- The `[serve]` startup notice no longer lists `[[serve.credential]]`, which
  an HTTP serve enforces (#32, fifth part); a stdio serve authenticates
  nobody, ignores the credentials and does not read their variables. The
  notice drops its "this serve still authenticates only with --auth-token"
  clause.
- A request whose credential does not reach a session gets the same empty
  404 as an unhosted session or an unrouted path, whatever state the session
  is in (#32, fifth part). Before, anyone holding the one token could tell a
  hosted session that was held elsewhere, detaching or failed (503) from a
  name the serve did not host (404). The credential is checked in memory
  before the session is looked up, and no store call is made for a refused
  request.
- `LAMBO_AUTH_TOKEN` is now read, and an empty one refused (exit 2), before
  `lambo serve` builds its backends, so the refusal no longer waits for a
  model to load.
- `lambo serve` warns at startup when `LAMBO_AUTH_TOKEN` (or
  `--auth-token`) is set beside `[[serve.credential]]` (#32, fifth part);
  the warnings about credentials that reach unpinned sessions are the sixth
  part's, above.
  A refused bearer token is logged at WARN once per 10 seconds, with a
  count of those held back, and at DEBUG otherwise.
- With `--ledger`, a `call` line made through a configured credential
  carries `credential`, its name (#32, fifth part). Additive; lines for the
  legacy `default`, the implicit `local` and stdio are unchanged.
- Every `serve --ledger` line now carries `session` (#32). `startup` and
  `lease` lines always did; `call`, `completion` and `stats` lines gain it so
  one ledger file can hold every session of a multi-session serve.
  Additive: `v` stays `1` and no existing key changes.
- The write queue's startup probe now times a representative write instead
  of one embed (#11), so `write_queue_probe_serial_items_per_sec` and
  `write_queue_items_per_sec` read in writes per second, the unit
  `write_queue_serial_items_per_sec` has always used once your own writes
  are observed. A `lambo_derive` embeds each concept together with the text
  of every concept in the call, so a write costs several embeds and its cost
  grows faster than its concept count. The probe now embeds exactly what a
  two-concept derive of about 340-byte concepts embeds. Expect the probe
  figures to read about half what they did. Measured on an M3 Pro with the
  candle Metal BGE-M3 and a scratch SQLite store: probe 11.4 to 11.6 against
  an observed 2.3 to 2.8 writes/s before (4.1x to 5.0x apart), 5.7 against
  the same observed rate after (2.0x to 2.5x; what is left is derives larger
  than the representative one). The drain rate itself is unchanged: after
  #8 a write's time is its embeds. An embedder that answers one request at
  a time may not finish the probe's four-wide leg in its 5 s budget; the
  serial figures are then still published, and `write_queue_items_per_sec`
  is `null`, where the whole probe used to read `unmeasured`. A probe that
  measures nothing logs which leg failed and which budget ran out.
- The longest `lambo_stats` `wait_ms` is now 34000 (was 4000), and the
  published schema says so (#11). It covers the longest one write can take
  to apply (the 30 s hybrid I/O deadline plus two 2 s drain budgets), so a
  wait that ends `pending` now means other writes were queued ahead of it.
  On the Metal rig a three- or four-concept derive took up to 4.6 s to
  apply, so a read-your-writes wait could answer `pending` about a healthy
  write. A wait still returns the moment the write settles, and at most 16
  waits run at once, of which one `agent_id` holds at most 8: a wait over
  either cap answers at once with the receipt's current state. A wait also
  answers once the session closes, so a wait on a `pending_replay` receipt
  no longer outlives the server's shutdown; a wait on a write the close
  defers answers `intent_durable`, not `pending`.
- `flush_lag_ms` (in `lambo_stats`, the heartbeat and the stats a reader
  process reads from the store) is now the time since the store last held
  every write, not the time since the last successful flush (#16 §3). An
  idle writer reads under 100 ms instead of its idle time: the dogfood rigs
  read 13.7 minutes, 12.1 hours and 48 hours while `log_depth` was 0 in
  every snapshot. With writes waiting on a store that is not taking them it
  grows as before, counted from the moment the last successful flush
  drained its batch, so it covers writes that landed while that flush was
  still running. The key, type and unit are unchanged. The stats row a
  reader process reads is now republished between flushes when it has
  drifted (at most every 5 s); it used to change only when a flush was
  attempted, so it never showed an idle writer's lag and froze through the
  10 s pause after a failed flush. A degraded session stops republishing
  it. A batch the store rejects outright resets the lag although it never
  landed; `dead_lettered` is what counts it.
- On SQLite, the process that holds a session (`lambo serve`, or an embedded
  `Memory`) now ranks recall's vector leg and hybrid `derive`'s semantic match
  against the vectors its in-memory graph already holds, instead of reading,
  decoding and re-parsing every stored vector from the database on each recall
  and once per unmatched concept on each derive (#8). Rankings over flushed
  data are unchanged, bit for bit: same candidates, order, scores, ties and
  refusals. Measured on a 3,600-concept session (fixture embedder, release,
  macOS): warm recall p50 219 ms to 4.3 ms, a one-concept derive acknowledged
  to applied 246 ms to 14 ms, a three-concept derive 670 ms to 20 ms. No
  memory is added: the scan borrows the vectors the graph holds.
  - A concept is a vector candidate as soon as it is written, before the
    write-behind flush (which can lag by minutes), so recall finds it and a
    later `derive` can merge a near paraphrase into it. A removed concept stops
    being a candidate at once.
  - Readers without a live session (`lambo recall`, `lambo serve-web`) still
    scan the database. Postgres and CockroachDB keep their database-side
    search: they score by database distance, so their ranking would change.
  - A derive no longer competes with the flush for SQLite's single connection
    while it matches, and the matching scan no longer spends the derive's 30 s
    store-I/O deadline: it runs in memory, about 0.8 µs per stored vector at
    1,024 dimensions.
- A session holder (`lambo serve`, or an embedded `Memory`) now keeps the
  query vectors of its recent recalls, so a repeated recall of the same text
  no longer calls the embedder (#14). The vector depends only on the text and
  the embedder, not on the graph, so a write between two identical recalls
  still reuses it; the recall itself runs in full every time, so results are
  unchanged. Measured with candle BGE-M3 on Metal over a 3,600-concept SQLite
  session (release, macOS): a repeated warm recall p50 22.3 ms to 4.1 ms, and
  the same recall with a derive applied between each pair 21.5 ms to 3.6 ms.
  A novel query still pays its embed (21.9 ms to 21.8 ms).
  - The cache belongs to one session and is never shared across sessions in a
    process, so reply timing cannot reveal another session's queries.
  - Bounded at 128 entries and 1 MiB per session (about 560 KiB for short
    queries at 1,024 dimensions), least recently used first out. A failed
    embed is not cached. A closed or erased session refuses the recall before
    the cache is consulted.
  - A vector already cached is reused while the embedder is unavailable, so a
    repeated query keeps its vector leg through an embedder outage instead of
    degrading to keyword-only with the `vector_degraded` warning.
  - `lambo recall` (one recall per process) is unchanged.

### Added

- Documentation for multi-session serving (#32, ninth part). The command
  line reference's "Several sessions in one serve" is now one overview:
  pinned vs on-demand sessions, who reaches which session, one table of
  every bound with its default and its answer, the admin routes and
  shutdown. The configuration reference gains a `[[serve.credential]]` key
  table and corrects the HTTP transport's limits (the rate limit is per
  credential; the MCP-session cap spans every session, has a
  per-credential share and answers `Retry-After: 5`).
  `dev-diary/notes/feature-32-multi-session.md` records the design and
  every decision and deviation across the parts. The spec's single-writer
  rule now reads "one writer per session; a process may hold many"
  (`dev-diary/notes/spec-deviation-2-2-many-leases.md`; the spec itself is
  frozen). The dogfood runbook describes the move to several sessions,
  which the rig has not made. `scripts/docs/check-mirror-drift.sh` now also
  gates `config.mdx`, and reports every drifted page rather than stopping
  at the first.

- EmbeddingGemma 2 embedder over llama.cpp (#22 PR 5): `[embedder] kind =
  "embeddinggemma2"` (aliases `embeddinggemma-2`, `eg2`), feature
  `embed-eg2`, which released binaries (`ship`) now carry. One
  `llama-server` (b11452 or later) embeds text and, when started with
  `--mmproj`, images into one space, so `lambo_derive_image` can send the
  image itself. Lambo adds the model card's task prefixes (documents
  `title: none | text: `, recall queries `task: search result | query: `,
  images none), truncates to `dim` (768, 512, 256 or 128) and
  re-normalizes. The contract `model` is the weights artifact plus the
  prompt profile, by default
  `ggml-org/embeddinggemma-2-GGUF@bfcd2987/Q8_0;prompts=lambo-eg2-v2`, since
  `llama-server` ignores the request's model name. The profile sends every
  image in a canonical form: Lambo decodes each PNG, JPEG or WebP and sends
  a lossless PNG whose longer side is exactly 768 px (Lanczos3 down,
  Catmull-Rom up, aspect ratio kept; the exact rule is in the
  configuration reference). A flat image then embeds bit-identically at
  any submitted size from 128 to 3000 px; a patterned one stays close but
  not identical (measured on b11517: at least 0.9991 cosine between renders
  at 768 px and above, 0.982 for a checkerboard submitted at 128 px), since
  resampling changes its pixels. **Size invariance has a limit:** small
  images with sharp detail can drift by up to about 2%, so if bit-identical
  vectors matter (comparing vectors directly, deduplicating), always send
  the same rendition of an image, such as the original file. A WebP is
  never sent as WebP (`llama-server` decodes it only through an external
  `ffmpeg`). Decoding is
  bounded (4096 px a side, two at a time), and an image Lambo cannot decode
  is refused as unreadable before the server sees it. The canonical pixels
  are pinned by golden tests: if a dependency update moves them, that ships
  as a new profile name. Downscaled and JPEG cases are pinned to within one
  step per sample, since they are not bit-exact across platforms; that
  wobble is not a new profile. The `embed-eg2` feature now pulls in the `image`
  crate (PNG, JPEG and WebP only) for this. The profile was `lambo-eg2-v1` during
  development, without the canonical form; nothing was released with it, so
  there is no migration. The profile fixes the
  image budget at 280 tokens: start the server with `--image-min-tokens 280
  --image-max-tokens 280 --batch-size 8192 --ubatch-size 8192` (at the
  default ubatch of 512 the server silently caps the budget to 256). Lambo
  checks the budget by embedding a reference image of its own and refuses
  images when the server reports another token count for it. Before its
  first embed, and again every 60 seconds and after a failed embed request,
  the adapter asks `/props` which file the server loaded and whether it has
  vision, and refuses a file that is not EmbeddingGemma 2, another
  quantization than the artifact names (llama.cpp's `Q4_K - Medium` matches
  `Q4_K_M`), or images on a server without a vision projector. An image
  sent to such a server anyway is a permanent configuration error naming
  `--mmproj`, and an image the server cannot decode a content refusal, not
  the transient error their HTTP 500 used to mean. `[embedder] images =
  false` (default on) makes it text-only. `api_key_env` works with this
  kind as with `bge_m3`. See `lambo.example.toml` for the full server
  command line.
- Recall by image or by a client query vector (#22 PR 6, the Dresscode
  "close to the one you dismissed" path). `lambo_recall` takes an optional
  `image` (mime and base64, embedded by the server with
  `Embedder::embed_image`, no prompt) or `query_vector` (values and the
  contract they are in), at most one; with either, `query` is optional and
  still feeds the keyword leg, and the vector leg searches by the image or
  vector. With no text the recent-interactions leg is skipped: its flat
  0.35 was calibrated on text and would rank whatever was derived last
  above a true image match scoring lower; with text it runs as for any
  recall. The same checks as `lambo_derive_image`: base64 capped before it
  is decoded, MIME matched to the magic bytes, a client vector accepted
  only with `[embedder] accept_client_vectors = true` and only in exactly
  the session's contract, refused with no echo. Not cached (the #14 query
  cache holds text queries only), never logged; the ledger line gains only
  `by: "image" | "vector"`. A store without vector search, an image the
  embedder cannot embed, or a failed vector read is an error rather than an
  answer without the vector leg, and
  a structural phrasing beside an image is not dispatched to traversal.
  Library: `Memory::recall_by` with `recall::query_vector::QueryBy`;
  `surface::image::check_submitted_vector_as`; CLI `lambo recall --image
  PATH [--mime M] | --query-vector-json PATH`, under derive-image's file
  caps. Works over every vector source (#8's holder graph, the store's
  checked read on SQLite, Postgres and Cockroach, and #18's tier); no store
  contract changed.
- Documentation for the multi-session read-only window (#4 PR 5). The
  command line reference's "Watch a session in a browser" opens with an
  overview of several sessions in one window, set against "Several sessions
  in one serve" (#32): the window is a lease-free reader of exactly the
  served sessions, attaches nothing on demand, and is up to `view_ttl_ms`
  behind the store. `lambo.example.toml` explains every `[web]` key with its
  default, and `lambo serve-web --help` says "credential" where it said
  "token". `dev-diary/notes/feature-4-multi-session-portal.md` records the
  design and every decision and deviation across the five PRs, and closes
  hardening task H7.
- Per-credential read scope for `lambo serve-web` (#4 PR 3):
  `[[web.credential]]` entries (`name`, `token_env`, `sessions` with `"*"`
  for every served session, `session_prefix`), each a bearer token that
  reads only the served sessions in its scope, beside the `default`
  credential from `LAMBO_AUTH_TOKEN` / `--auth-token`, which reads them all.
  The grammar is `[[serve.credential]]`'s, shared in one module, minus the
  write capabilities: `create`, `erase` and `admin` are refused by name,
  whatever their value. `[web] inherit_serve_credentials = true` also
  accepts every `[[serve.credential]]` token as a read credential with its
  scope, its capabilities dropped; an inherited `"*"` is what `"*"` reaches
  on `lambo serve` (the `[serve] sessions` plus every session under a
  `[[serve.credential]]` prefix), never every served session. A session outside the caller's scope is
  the same empty `404` as an unserved one, before any store read; the
  unscoped `/` and `/api/...` serve the default session only to a credential
  that may read it. Tokens are read at startup, before any backend, and a
  missing variable, an unpresentable token, or a token shared by two
  credentials or with `LAMBO_AUTH_TOKEN` exits `2` naming the credential,
  never a value. Startup prints one count line per credential and warns
  about a legacy token left beside configured credentials, a credential
  naming sessions that are not served, and a credential that reads no
  served session; it also notes an `inherit_serve_credentials` that imports
  nothing (saying so plainly when that leaves the window unauthenticated
  on loopback). `[embedder] api_key_env` may not name a
  `[[web.credential]]` variable. The page still sends no `Authorization`
  header, so per-credential scope serves a proxy that adds it, and scripts.
- `[web] list_sessions = true` (#4 PR 3): `GET /api/sessions` answers
  `{"sessions": [...]}` (`no-store`, no store read) with the served sessions
  the presenting credential names exactly, in served order, or every served
  session for `default`, `"*"` and the unauthenticated window (startup
  warns about the last). It never expands a prefix or shows another
  credential's names. Off (the default), the route does not exist and is
  the same empty `404` as any unknown path; under `/s/<session>/` it is
  always that `404`.
- A session picker on the `lambo serve-web` page (#4 PR 4). It appears only
  when the caller reads more than one served session: `/api/session` then
  carries `"switchable": true`. The field is absent otherwise, so for a
  single-session window the `/api/session` JSON and the response headers
  are unchanged and the page looks the same; the page's HTML gained the
  picker's markup, hidden. With `list_sessions` on it offers the listed
  names plus "Other session…", a text field for a session reached through
  a `session_prefix` (the listing never expands one); otherwise it is a
  text field plus the names this browser profile has opened
  (`localStorage` `lambo-sessions`, names only, shared by whoever uses the
  profile). Switching asks for the target page with `HEAD`, then navigates to
  `/s/<session>/`; a name the caller
  cannot read (the portal's `404`) is reported in place and dropped from
  the history, while a `401`, a `5xx` or no answer keeps it and says to
  try again. A long name is cut with an ellipsis on a narrow screen. A
  session with nothing in it says "No memory in this session yet" instead
  of implying concepts are being recorded, judged by the poll's counts so
  it follows a first write or an erase within one poll.
- `[web] sessions` and `[web] allowed_hosts`, and the repeatable
  `lambo serve-web --allowed-host` flag (#4 PR 2). A refused session name or
  host is quoted (neither is a secret); an empty, repeated or
  control-character session name and a host that is not an HTTP authority
  are refused when the file is read.
- On-demand sessions for `lambo serve --transport http` (#32, sixth part). A
  request for an unattached session inside a credential's scope attaches it:
  always for a credential with `create = true`, and for one without only
  once the session exists (it has a lease row); otherwise the `404`.
  Concurrent first requests share one attach. An erased session answers a
  `POST` of one JSON-RPC request with an `id` (`initialize` included) with
  the erased error (MCP error `-32003`) and anything else with `410`
  (seventh part), and is never recreated. At most `[serve]
  max_attached` sessions are attached: at the cap the least recently used
  on-demand session with no tool call running is detached to make room, else
  `503` with `Retry-After: 5`. A session idle (no tool call) for
  `idle_detach_secs` is detached. A detach flushes and releases the lease,
  keeping the fencing token, so a reattach takes the next one. A session
  another writer holds answers `503` with a `Retry-After` of when its lease
  could lapse. At most `attach_concurrency` attaches run at once (one on
  SQLite). Pinned sessions are never evicted or idle-detached, and the
  shutdown closes and releases on-demand sessions with the pinned ones. An
  attach checks that the session exists, is not erased and is not held by
  another writer before it detaches anything to make room; a session with a
  request or call running, or used in the last 2 seconds, is never the one
  detached. The on-demand places are shared among the credentials that reach
  them (the places divided by their number, rounded down, at least 1): at
  the cap a credential at its share detaches only its own sessions. A `404`,
  `410` or failed attach is remembered for 30 seconds (at most 1,024
  sessions), never stopping a credential with `create`. A request waits at
  most 15 seconds for an attach, and an attach is abandoned (its lease
  released) after 60 seconds, as is a pinned session's background retry;
  both answer `503` with `Retry-After: 5`. At most twice `max_attached`
  attaches wait to start; past that a request for another unattached session
  gets `503` with `Retry-After: 5`. A startup warning names a `max_attached`
  that leaves no on-demand place, and a library `idle_detach` under a second
  is refused.
- `[web]` in `lambo.toml` (#4 PR 1): `view_ttl_ms` (1500, 0 to 60000),
  `max_loaded_sessions` (4), `load_concurrency` (2, 1 to 1024, always 1 on
  SQLite) and `recall_concurrency` (4, 1 to 1024) bound the read-only
  window's views. Unknown keys and out-of-range values are refused when the
  file is read, naming the key and never the value. An older binary refuses
  a file with `[web]`.
- `lambo serve-web` answers a recall that waits 2 s for one of the
  `recall_concurrency` slots with `503`, `Retry-After: 1` and `no-store`
  (#4 PR 1), and keeps a per-session query-embedding cache (#14's, 128
  entries or 1 MiB), so a repeated recall query skips the embed.
- MCP tool `lambo_derive_image` (#22 PR 4): one image concept per call, a
  caption plus either the image (`image`: mime and base64, embedded by the
  server on the call path) or a client-computed vector (`vector`: values and
  the embedding contract they are in). Acked with a receipt like
  `lambo_derive`; only the vector is queued, made durable or replayed. It is
  listed only when the server's embedder embeds images or client vectors are
  enabled, so a text-only deployment still lists exactly the seven tools,
  with byte-identical schemas (pinned by a golden). Base64 is capped at
  2,796,204 characters before it is decoded, also on stdio. A client vector
  must declare exactly the session's contract (AC4); a refusal names the
  differing fields and never echoes the vector, the declared strings or the
  image.
- `lambo derive-image` (#22 PR 4): the CLI twin, from `--image PATH`
  (`--mime` defaults to the file's type) or `--vector-json PATH`.
- `[embedder] accept_client_vectors` (default `false`) and its overlay
  `LAMBO_ACCEPT_CLIENT_VECTORS` (#22 PR 4): whether this process accepts
  client-computed image vectors. One setting for every session a server
  holds; a call with a vector while it is off is refused naming the key.

- `Embedder` gains three methods with defaults, so every existing adapter
  compiles and behaves unchanged (#22, first part):
  - `embed_query`: the recall query role. It defaults to `embed`, and recall
    now embeds its query through it. Every shipped adapter (BGE-M3, candle,
    Gemini, the fixture) keeps the default, so recall answers exactly as
    before; an asymmetric model can now give queries their own prompt.
  - `modalities`: what the adapter embeds, `Modalities::TEXT` by default.
  - `embed_image`: embeds an `ImageInput` into the same space; by default it
    refuses with `EmbedError::Unsupported`.
  A wrapper that delegates to another embedder should forward all three, and
  `as_any`; one that implements only `embed` inherits the defaults.
- `EmbeddingSource` (#22): where a concept's vector came from when it is not
  an embedding of its own content, persisted per concept in the new
  `concepts.embedding_source` column as compact JSON. It holds the modality
  (`image`), which side computed the vector (`server` or `client`), the MIME
  type when known and, for a server-embedded image, the hex sha256 of the
  bytes; never the bytes. Every store round-trips it, a read access leaves
  it alone, and erasing a session erases it with the concept row. When an
  embedding contract change quarantines a session's vectors, the sources
  are kept: the concept stays marked as image-sourced with no vector, so
  a later re-embed cannot give it a vector of its caption. A stored
  value this build cannot read fails the load rather than reading as
  unset. Image derives (below) write it.
- Image concepts in the library API (#22, third part):
  `Memory::derive_image_as` and `Memory::derive_image_async_as` take a
  `graph::image::ImageDerive` (caption, type, optional image id, the image
  bytes or a client-computed vector with its declared contract, `parent_of`,
  event time) and derive one concept whose vector is the image's, not the
  caption's. Its content is `"{caption} [image:{id}]"`, the id being 1 to 64
  characters of `[a-z0-9]` or, by default, 16 hex characters of the image's
  (or the vector's) sha256, so the same image derives onto one concept and
  two images with one caption stay two. Image bytes are embedded on the call
  path and never stored, queued or written to a durable intent: the queue and
  its replay carry the vector. A submitted vector must declare exactly the
  live embedding contract and have its width, finite values and a non-zero
  norm; the server renormalizes it. An image derive needs the `hybrid`
  strategy and a store with vector search, refuses an `observation` type,
  never semantic-merges, and no text concept ever merges into an image; an
  image derive whose caption and id a text concept already holds is refused
  rather than left without a vector. A text query reaches image concepts
  through the ordinary vector leg. A durable image intent replayed under a different live contract settles
  `failed`. Its receipt kind is `lambo_derive_image`; the MCP tool and CLI
  verb are `lambo_derive_image` and `lambo derive-image` (#22 PR 4, above).
- `lambo re-embed` handles image concepts (#22): a full migration refuses
  while an image concept still carries a vector (it cannot be recomputed
  from a caption), unless `--drop-image-vectors`, which nulls those vectors
  in the same transaction as the migration, keeps each image concept and its
  source, and reports the count; deriving the same image again restores the
  vector. `--missing-only` and the full migration never give an image concept
  a vector of its caption, and report the image concepts they skipped. This
  replaces the blanket refusal of any session holding an image source.
- `FixtureEmbedder` embeds images (#22): a PNG carrying a `lambo-label`
  text chunk embeds exactly as a text query for that label, and any other
  image as a vector seeded from its digest. `png_with_label` builds such a
  PNG in code for tests.
- `lambo::surface::image::validate` (#22): the image rule every surface will
  share, and the only constructor of `ImageInput`. The declared type must be
  exactly `image/png`, `image/jpeg` or `image/webp`; the bytes must be
  non-empty, at most 2 MiB (`MAX_IMAGE_BYTES`), and carry the magic bytes of
  the declared type (a mismatch is refused, never corrected); and the header
  must declare each side between 1 and 4096 px (`MAX_IMAGE_SIDE_PX`), read
  from the PNG, JPEG or WebP header without decoding pixels. Refusals never
  quote the bytes or the declared type. `lambo_derive_image`,
  `lambo derive-image` and recall by image (above) call it.
- An optional `[serve]` table in `lambo.toml` for multi-session serving
  (#32, first part): pinned `sessions`, `default_session`, `max_attached`,
  `attach_concurrency`, `idle_detach_secs`, `per_session_rps`, a
  `[[serve.projects]]` cwd map and `[[serve.credential]]` entries that name
  the environment variable holding their token. The first part parsed and
  validated it only; the later parts enforce every key, and the one
  startup warning left (`[serve] sets keys this serve ignores`) names `[[serve.projects]]` when an HTTP serve's table sets it,
  since only a stdio serve reads the map. `token_env` must be an upper-case
  variable name and must not look like a token; a value that fails is
  refused without being quoted. A
  malformed table, a session name that cannot be
  addressed by URL, an inline token, or more pinned sessions than
  `max_attached` stops every command. An older binary refuses a file that
  has `[serve]` (unknown key).
- A stdio `lambo serve` no longer needs `--session` when `lambo.toml`
  names one (#32, eighth part): it uses the `[[serve.projects]]` entry whose
  `path` contains its working directory (the longest such path wins), then
  `[serve] default_session`, and otherwise refuses with the same missing
  `--session` error and exit code 2 as before, now before any backend is
  built. The working directory and each entry are compared as real paths
  (`~` expanded, symlinks, `.` and `..` resolved, whole components only);
  an entry that does not exist never matches, a working directory that
  cannot be resolved falls back to `default_session`, and two entries for
  one directory naming different sessions are refused (exit code 1). With
  `HOME` unset or relative, `~` entries are skipped with one warning and the
  rest of the map applies. A global map only applies when the client passes
  `--config` or sets `LAMBO_CONFIG`; otherwise each project's own
  `./lambo.toml` is read.
  `--session` always wins, and a stdio serve still takes at most one;
  `--transport http` pins its sessions as before (`--session` and
  `[serve] sessions`) and never reads the map.
  The serve logs which entry it used by its configured path; nothing
  quotes the working directory. Library: `ServeConfig::select_stdio_session` (and `_with`, with
  the working directory and home injected), `SelectedSession`,
  `SessionSource`, `SessionSelectionError`, `MissingSession`,
  `SESSION_REQUIRED`. The startup `[serve]` notice no longer names
  `default_session` or `[[serve.projects]]` for a stdio serve; an HTTP
  serve still names `[[serve.projects]]`.
- Multi-session serving (#32, fourth part): one `lambo serve --transport
  http` holds several pinned sessions, named by a repeated `--session`
  and/or `[serve] sessions`. Each is served at `/mcp/s/{session}`, and `/mcp`
  serves the default (the first `--session`, else `[serve] default_session`,
  else the first pinned). Each session keeps its own lease, fencing token,
  graph, caches, write queue and local endpoint (so a stdio `serve
  --session <name>` proxies into it); the embedder, store and listener are
  shared, and `--max-sessions` counts MCP sessions across the process. An
  unhosted or malformed id gets the same empty 404 as an unrouted path. A
  session held by another writer at startup is answered with 503 and
  `Retry-After` and retried 5 to 6 s after each failed attempt; a session
  that loses its lease is detached and retried while the others keep serving.
  A one-session serve is unchanged, including exiting when it loses its
  lease. Shutdown closes every session concurrently inside the existing
  budget and releases every lease. Credentials and the operator surface are
  the fifth and seventh parts below; on-demand sessions are the sixth, above.
- Credentials for `lambo serve --transport http` (#32, fifth part).
  `[[serve.credential]]` entries are enforced: each names the variable
  holding its token (read at startup; an unset, empty or non-UTF-8 one
  refuses the start with exit 2 before any backend is built, naming the
  credential, never a value) and reaches the sessions in its `sessions`
  and/or `session_prefix`. `--auth-token` / `LAMBO_AUTH_TOKEN` becomes the
  credential `default`, reaching every pinned session; with no credential at
  all, a loopback serve keeps answering every request as the implicit
  `local` credential. A non-loopback bind is satisfied by any credential.
  The presented token is compared with every configured one in constant
  time, with no early exit. A configured token equal to the legacy one, or
  shared by two credentials, refuses the start without quoting either.
  `lambo::mcp::check_serve_credentials` runs those checks for a library
  caller. `create` lets a credential attach a session that does not exist
  yet (the on-demand sessions above, sixth part); `erase` and `admin` open
  the operator surface below.
- Erase a session from a running HTTP `lambo serve` (#32, seventh part):
  `POST /admin/s/<session>/erase` with `{"confirm": "<session>"}`, for a
  credential with `erase` that reaches the session. The answer is the same
  JSON report `lambo erase-session` prints (`200`; a repeat reports
  `already_absent`), `400` for a bad body or a confirm that does not repeat
  the id, `408` for a body that does not arrive in time, `409` when another
  process holds the session, `503` while it is being erased, attached or
  detached, when another session's attach does not finish within 10
  seconds (the erase waits no longer for it), or the serve is shutting
  down, and `500` when the store fails, saying whether the session is
  durably erased, untouched, or in an unknown state (a repeat is always
  safe). A credential without `erase`, or one
  that does not reach the session, gets the empty `404` of an unrouted path,
  and no store is consulted. A session the serve holds is fenced in the
  process, its MCP sessions ended and its handle closed (its tasks stopped
  and joined) without flushing or releasing the lease, then erased as the
  lease's holder, so no other writer can take it in between. While the
  erase runs its requests get `503` with `Retry-After: 1`; once erased, a
  `POST` of one JSON-RPC request with an `id` (`initialize` included) gets
  the erased error (MCP error `-32003`, as a proxy to an erased session
  answers), anything else (a `GET` or `DELETE`, a notification, a
  response, a batch, an unreadable body) gets `410`, and nothing recreates
  it.
  An erased on-demand session is remembered like the sixth part's other
  negative outcomes. A one-session serve answers the erase and then exits.
  The shutdown waits for an erase in flight within its close budget, and cuts
  one still running 8 seconds after it began closing the sessions short
  with an unknown outcome. Not an MCP tool: the tool list is unchanged. `GET
  /admin/sessions`, for a credential with `admin`, lists the sessions in
  its reach with their state and, for live ones, their size. Neither route
  counts against the MCP-session cap.
- `lambo::writeq::EmbedderCalibration` and `MemoryBuilder::calibration`
  (#32, third part): the write queue's startup calibration probe once per
  embedder for the whole process. Builders over one shared embedder that are
  given clones of one calibration probe it once; every later build fires no
  probe embed and reports the same probe figures in `lambo_stats`, while each
  session's observed rate stays its own. A probe that failed or was
  aborted is run again by the next build over that embedder, at most once
  per `writeq::PROBE_RETRY_BACKOFF` (60 s); a measured one never is. The
  calibration's owner aborts the probe (`EmbedderCalibration::abort`, or
  dropping the last clone). Without one, each build probes for itself as
  before. `lambo serve` now creates one per process and aborts its probe at
  shutdown stage 2, beside the keep-warm.
- `lambo::surface::session`: session-id validation for ids taken from a
  request (`parse_addressed`: `[A-Za-z0-9._:-]`, 1 to 128 bytes, no leading
  `.`, no percent-decoding), the in-memory authorization types the
  multi-session routes and the web portal share, and their one uniform 404.
  `--session` keeps its looser rule.
- `Ledger::for_session`, a handle onto the same ledger that stamps `session`
  on its lines.
- `lambo_stats` reports `write_queue_probe_optimism` (the startup probe's
  rate divided by the observed one, `null` until your writes have been
  observed) and `write_queue_apply_samples` with
  `write_queue_apply_ms_p50` / `_p90` / `_max`: acknowledgement-to-applied
  time over the last 256 applied writes, `null` before the first (#11).
  Together they show whether a deployment's derives fit the `wait_ms`
  maximum without joining the call ledger. Additive keys; nothing else in
  the payload changes.
- The `bge_m3` embedder can send a bearer token, so it reaches hosted
  OpenAI-compatible embeddings endpoints such as Cloudflare Workers AI (#21).
  - `[embedder] api_key_env` names the environment variable holding the token
    (overridden by `LAMBO_EMBED_API_KEY_ENV`, which also holds a name). The
    token never goes in `lambo.toml`: an inline `api_key` is refused, and so is
    an `api_key_env` that is not an upper-case variable name or looks like a
    token, without quoting the value.
  - `api_key_env` may not name `LAMBO_AUTH_TOKEN` or any
    `[[serve.credential]]` `token_env`, which hold `lambo serve`'s own
    credentials, so the embeddings endpoint is not sent serve's token. The
    `LAMBO_AUTH_TOKEN` rule is the one `token_env` already had, now shared in
    one place. Neither `api_key_env` nor `token_env` may name a variable
    lambo reads its own credentials from: `LAMBO_COCKROACH_DSN`,
    `LAMBO_POSTGRES_DSN`, `DATABASE_URL`, `GCP_LAMBO_CREDENTIALS`,
    `GOOGLE_APPLICATION_CREDENTIALS` or `LAMBO_GEMINI_CREDENTIALS`.
  - The variable is read at startup. Unset or empty is a hard error naming it,
    never a request without a key. With a token, every embed request carries
    `Authorization: Bearer <token>`; without `api_key_env` no `Authorization`
    header is sent, so local `llama-server` setups see no change. `Debug`
    output shows only that a token is set. When an error body is quoted into
    an error, every run of 8 or more consecutive characters of the token is
    replaced, in its raw, JSON-escaped and percent-encoded forms; a shorter,
    case-changed or otherwise re-encoded echo is not detected. A quoted body
    is cut at 8 KiB, and a `2xx` body that does not parse is not quoted at
    all. Logs and errors print the embedder URL as scheme, host, port and
    path, never userinfo or a query. A `401` or `403` stays a permanent
    configuration error.
  - Redirects are never followed: a `3xx` is a permanent configuration
    error naming the status, not the redirect target, so the token is never
    resent to another URL. Plain `http` to a loopback host ignores
    `HTTP_PROXY` and friends, so a loopback token never reaches a proxy;
    `https` still honours them (the proxy only tunnels TLS). A base URL with
    a query or fragment is refused, since the embeddings path is appended to
    it.
  - A token is sent only over `https`, or over plain `http` to a loopback
    host (`localhost`, `127.0.0.0/8`, `::1`). `api_key_env` with a plain
    `http` URL to any other host is refused at startup, naming the host,
    before the variable is read. Configs without `api_key_env` are
    unaffected.
  - `api_key_env` with any kind other than `bge_m3` is refused.
  - `kind = "openai"` is an alias of `bge_m3`. It still reports and stamps
    `bge_m3`, so no existing session's embedding contract changes. Set `model`
    to the hosted id (for example `@cf/baai/bge-m3`): a hosted model is a
    different embedding contract from a local GGUF of the same model.
  - `lambo.example.toml` and the configuration reference document the Workers
    AI setup. The adapter's `check_health` remains llama.cpp-only.
- An optional Elasticsearch recall tier (#18, feature `recall-elastic`): a
  top-level `[recall]` section in `lambo.toml` wraps the configured store in a
  `TieredStore`. The store stays the source of truth and keeps leases, fencing,
  canonization and graph queries; each committed flush is mirrored to a
  per-embedding-contract index at an external version built from the fencing
  token and a per-session flush counter, and the index serves the vector leg of
  recall. A mirror failure never fails a flush: the session is marked stale,
  vector recall falls back to the store's own read (or to the keyword and
  recent legs when the store has no vector search), and the lease holder
  repairs the index at its next load or flush. A per-session sync marker in the
  index makes a crash between commit and mirror visible at the next load.
  `erase-session` also removes the session from the index and does not report
  success until a refreshed count finds nothing of it. The API key is by
  reference only (`api_key = { env = "NAME" }`). A build without the feature
  refuses a `[recall]` section by name. See
  `dev-diary/notes/feature-18-elastic-tier.md`.
  Hardened in review: every delete-by-query refreshes first and retries
  version conflicts; hits are re-scored with exact cosine from their stored
  vectors (16 extra fetched) and indices pin float `hnsw`; repairs run in the
  background, one per session, with deadlines (mirror 15 s, repair 10 min,
  delete-by-query 300 s); reads skip the index for 30 s after 3 failed or slow
  reads; a marker ahead of a load is re-checked, never repaired from; the
  marker `_id` is the SHA-256 of the session id; unleased writes are not
  mirrored; per-session state is evicted on release and bounded; index
  prefixes containing `-v-` or ending in `-v`, URL query strings or fragments,
  and `timeout_ms = 0` are refused. Errors follow the `[serve]` redaction
  rules: an unknown `kind` is not quoted, and `api_key.env` is quoted only
  while it reads as a variable name.
- `lambo recall-index backfill --session <s>`: rebuild one session's recall
  index from the store under the session's lease (#18).
- `GraphStore::holder_derive_source()` (default `HolderDeriveSource::Store`)
  and the `HolderDeriveSource` enum: a store whose checked vector read lags
  the session holder declares where the holder's hybrid derive takes its
  semantic-merge candidates, while recall keeps reading the store (#18 review
  M6, amending #8's single constructor; #60). `HolderDeriveSource::Graph`
  ranks every vector in the holder's in-memory graph; `TieredStore` declares
  it, because its index lags past the flush. `HolderDeriveSource::StoreAndUnflushed`
  asks the store for what the flush has made durable and ranks only the
  holder's unflushed concepts in memory; the Postgres family's `PgStore`
  declares it. The enum is `#[non_exhaustive]`. Additive.
- `GraphStore::backfill_recall_index()` (default `Ok(None)`): the hook the
  backfill verb calls; only a store with a recall tier overrides it. Additive.
- `GraphStore::exact_vector_scan()` (default `false`): an adapter declares its
  checked vector read is an exact cosine scan of every vector it stores, so a
  session holder may answer that read from its graph (#8). `SqliteStore`
  returns `true`. A wrapper around SQLite keeps the database path unless it
  forwards the method, which it should do only when its vector read is plain
  delegation (a wrapper that filters, records or tiers that read must not, or
  a holder would bypass it). Additive: existing adapters are unaffected.
- `lambo serve` logs each of its seven shutdown stages when it starts and
  when it finishes, with the elapsed time (`lambo serve: shutdown stage 3/7
  session_close finished in 12 ms`), then `lambo serve: shutdown finished in
  N ms`. The session close logs its ten steps the same way (`close: step
  4/10 writers_gate started`), and a close abandoned by its timeout or a
  second signal logs, at WARN, the step it was abandoned in. A shutdown that
  stalls now names its stage (#40). The line formats are listed in
  `dev-diary/notes/fix-40-shutdown-stages.md`.
- `lambo erase-session --session <s> --confirm <s>` erases a whole session for
  account deletion (#23): every interaction, concept, vector, edge, synonym,
  reservation, canonization record, durable write intent (their payloads hold
  concept text), published flush stats row and lease refusal, plus the
  `sessions` row with its embedding contract. It prints one JSON report after
  the store committed: counts removed per kind, `already_absent` (nothing was
  left to remove, as on a repeat), and the tombstone's fencing token.
  - Safe to repeat, and one transaction on every store (SQLite, PostgreSQL,
    CockroachDB, memory): a failure part way leaves the session as it was and
    a rerun completes.
  - The session's lease row is replaced by a tombstone rather than deleted.
    Every write to the erased session is refused with a stable "was erased"
    error whatever fencing token it presents, unleased writes and fixture
    seeds included, and recreates nothing; no writer can take the session
    over, and `derive`, `serve` and the other writer verbs refuse to attach.
    Reusing an erased id is a deliberate operator act: an UPDATE that hands
    the row back and keeps its fencing token (statement in the CLI reference),
    never a DELETE.
  - Edges in other sessions that point at the erased session's concepts or
    interactions are removed with it (counted in `edges`).
  - It never preempts a live writer. While a `serve` or writer verb holds the
    session, the erase is refused and names the holder; stop it, then erase. A
    writer whose lease had already lapsed is fenced by its first refused write
    or its next heartbeat, whichever comes first, and winds down; a `serve`
    proxying to the session answers the next call with the erased error and
    exits.
  - An operator verb: the authority is access to the store, never an agent id,
    and there is no MCP tool for it. A `--confirm` that differs from
    `--session` is a usage error and erases nothing.
  - Not reached: backups and snapshots taken before the erase, and the serve
    call ledger file (`--ledger`), which can hold recall queries and truncated
    concept text. The operator's retention policy governs both.
- `GraphStore::erase_session` (with `store::erase`'s `EraseReport`,
  `EraseOutcome` and tombstone rule). The default implementation returns a
  `Capability` error, so a third-party adapter that does not implement it
  fails closed instead of reporting a deletion it did not do. `EraseCounts`
  and `EraseReport` are `#[non_exhaustive]`.
- Decisions for #23: erasure is CLI-only (an MCP or portal surface waits for
  #32's authority design; #32's seventh part then added the HTTP admin
  erase, above, and there is still no MCP tool or portal surface), the
  tombstone keeps the plain session id, and the `serve --ledger` file and
  backups are operator-owned and not scrubbed.

### Fixed

- `lambo serve` over stdio, and the session endpoint a proxying serve
  forwards to, now cap one request at 4 MiB before parsing it, the same
  ceiling as the HTTP body limit (#101). rmcp reads those transports a line
  at a time with no limit and parses every argument into memory before any
  Lambo check runs, so an oversized `image.data` on `lambo_derive_image` or
  `lambo_recall`, or an oversized `vector.values` or `query_vector.values`,
  was allocated in full, and then again as a JSON value tree, before the
  tool refused it. A longer request line is now discarded unread up to its
  newline and logged at WARN with its size, never its content, and answered
  with a JSON-RPC error, code `-32600`, "request too large (over 4 MiB)",
  keyed to the request's `id` when it can be read from the line's start or
  end (before or after `params`), else to `null`. The connection stays open
  and the session goes on serving. A proxying serve drops such a request
  from its client itself, unforwarded, and answers it the same way.
  Requests of at most 4 MiB reach rmcp byte for byte, so a field over its
  own cap inside one is refused by the tool exactly as before (same
  message, still a tool error), and the tool schemas are unchanged. The
  HTTP service now sets rmcp's body ceiling from Lambo's constant instead
  of inheriting rmcp's default; it was already 4 MiB and answers `413`
  before parsing.

  **Behaviour change for stdio clients that sent requests over 4 MiB.** The
  cap is not above every request the tools' own limits allow: a
  `lambo_derive` with 64 concepts and 256 `parent_of` pairs at 16 KB a
  string is about 9.5 MB, a `lambo_derive_image` with a full image and 256
  pairs about 11.2 MB, and `\uXXXX` escaping makes either up to three times
  larger. Stdio used to accept those; they are now refused with the error
  above, as HTTP already refused them with `413`. Split such a batch into
  calls under 4 MiB. The `parent_of` limit (256 pairs, 512 concepts and
  pairs combined) is now in the MCP reference's limits table.
- On PostgreSQL and CockroachDB, a paraphrase derived seconds after the
  original now merges into it instead of becoming a permanent near-duplicate
  (#60). The database's vector search sees only flushed rows, and the
  write-behind flush can lag by minutes. The process that holds a session
  (`lambo serve`, or an embedded `Memory`) now asks the database for the
  concepts already flushed and compares the new concept against its own
  in-memory copy of the ones it has not flushed yet, then ranks the union by
  exact cosine similarity on its own vectors. A concept stays in that
  unflushed set until the flush that carries it has committed (one the flush
  drops stays in it for good), so nothing is in neither place. The cost stays
  flat in the session's size: the database's indexed search plus about
  0.8 µs per unflushed concept per new concept (about 0.8 ms with 1,000
  unflushed, measured in a release build at 1,024 dimensions), where
  comparing against every concept in memory took 8.5 ms per new concept at
  10,000 concepts, 46 ms at 50,000 and 98 ms at 100,000. Until a session's
  first flush (or after a re-embed, until it is flushed), the database cannot
  answer under the session's embedding contract, so the holder compares
  against every concept it holds; it does the same while about 2,000
  concepts are unflushed (2,048 minus the derive's limit, counting distinct
  concepts and pending deletes rather than writes), the most the database's
  read can over-fetch for. This is the per-purpose split #18 made for
  the Elasticsearch tier: `PgStore` declares
  `HolderDeriveSource::StoreAndUnflushed`. Recall is unchanged and still
  ranks vectors in the database. Merge scores are now exact cosine instead of
  the database's distance (`1 - d` on Postgres, `1 - d²/2` on Cockroach), so
  a pair whose similarity sits right at `semantic_match_threshold` can decide
  differently than before; a flushed concept the Cockroach approximate index
  misses is still missed, as before. The library function
  `graph::hybrid::derive` keeps asking the database only (see its docs).
  A batch the flush drops instead of committing (a dead-lettered constraint
  violation, a degraded session's drop, a lost lease) keeps its concepts in
  the unflushed set until the process restarts, since they never reached
  the database. A degraded session, or one dead-lettered batch of about
  2,000 concepts, therefore derives by comparing against every concept in
  memory for the rest of the process; the holder logs a warning the first
  time that happens.
- A freshly derived text or image concept ranks by query relevance before
  the daemon scores it (#79). Previously its missing daemon score counted as
  0 inside the 0.5/0.5 blend, so a fresh relevant EG2 image (0.3616) ranked
  below older, daemon-scored noise (about 0.655). Now, while a keyword- or
  vector-backed phase-1 concept that query relevance alone would show
  (within `top_k`, or force-included as hot) has no score-table entry, that
  recall scores every hit `w_query × query relevance`, old hits included. A
  fresh concept that could not make the result leaves the blend alone.
  Applying the query score only to the new concept would instead lift fresh
  noise over an established relevant hit with a low daemon score. A
  recent-only hit, a traversal or sibling member, a stale vector id and an
  explicit daemon 0 do not start this mode; `w_query = 0` keeps daemon-only
  ranking. While cold, traversal and sibling members score 0 and rank last,
  and a reservation holder the blend would have shown is kept with its
  warning. The recall's `serve --ledger` line carries a new `cold_start`
  boolean (additive; `v` stays 1).
  The window lasts until the daemon's next completed cycle, not just the
  rescore. On a dogfood-scale fixture graph (6,466 nodes, 11,600 edges,
  release) a cycle takes about 9 ms (rescore about 5 ms, detectors about
  6 ms), a GC sweep about 11 ms more, and an isolated derive is scored in
  6 ms median, 23 ms worst of 60. It persists through sustained write
  bursts: with a derive every 2 ms some concept stayed unscored for the
  whole 3 s burst. Replaying the dogfood ledger, whose write rate is low
  (about 20 derives a day), 1.18% (window up to 50 ms) to 1.55% (1 s) of
  recalls could overlap a window; a write-heavy multi-agent session will
  see more, which `cold_start` now makes measurable. Once the daemon scores
  the concept, the normal blend returns and ranks can change.
  Expected-output change: the assembly test fixture with a deliberately
  unscored phase-1 member (c2) now orders `c1,c2,c5,c3,c4,c6`
  (`.75,.375,.15,0,0,0`) instead of `c1,c2,c5,c6,c4,c3`
  (`.95,.375,.30,.15,.10,.05`): its structural-only members lose their
  daemon share and tie at zero. The blended-formula golden is kept byte for
  byte with an explicit daemon 0 for c2. No fixture file changed, and every
  golden test passes with the cold mode made to panic, so fully scored
  goldens (recall, context and H3 payload goldens) are unchanged.
  `RECENT_SCORE`, merge thresholds and cosine scales are untouched (#87).
- A daemon rescore that panicked no longer leaves the score table stale
  until the next write: the cycle marks its epoch done only after
  publishing, so the next cycle retries. The rescore is contained on its
  own, so one that panics every cycle no longer stops detection, the hot
  list and GC; it logs one warning per epoch (#79 review).
- `graded_similarity_ranks_by_cosine_not_recency_on_sqlite` no longer fails
  intermittently. The daemon's recency is a concept's millisecond position
  in the session's wall-clock span, and the fixture's session lasts about
  2 ms. A scheduler stall before the 0.3 look's derive gave it recency near
  1 against 0 for the 0.5 look, enough under the 0.5/0.5 blend to flip
  them. The graded looks are now derived worst first, so recency can only
  widen the cosine order; a stalled variant pins it. The holder and tier
  tests that share the fixture had the same latent flake. #79's rule is not
  the fix: every look is daemon-scored when the test reads.

- A `bge_m3` or `embeddinggemma2` input longer than the llama-server's
  physical batch is now a content refusal, settled as failed with a hint
  naming `--ubatch-size`. llama-server answers it with HTTP 500 ("increase
  the physical batch size"), which Lambo read as a busy server, so such a
  concept was retried forever.
- The `embeddinggemma2` embedder no longer drops its `/props` and image
  budget checks on a 503 "busy" (each retried image cost an extra `/props`
  GET and reference embed); only no answer at all or a 503 "Loading model"
  reads as a restart. A server that refuses Lambo's reference image is
  reported as a server problem, not a decode failure of the user's image.
  `/props` strings (file name, `model_ftype`) in messages and logs are cut
  to 128 printable ASCII characters.
- A text recall whose vector read fails (a backend error, a timeout, a tier
  whose durable fallback failed too) still answers from its keyword and
  recent legs, but no longer silently: the result carries a
  `vector_degraded` annotation and the same line in `warnings`, so
  `Memory::recall`, `lambo_recall` and `lambo recall` all say the vector leg
  was skipped. The line names no backend detail (that is logged). The
  embedding-contract race's `vector_degraded` line (E2E-6) now reaches
  `warnings` too, where before only the CLI and the portal showed it.
- `lambo serve-web` validated no `Host` header (#4 PR 2), so with no
  credential configured any web page the local user visited could rebind its
  own name to `127.0.0.1` and read every served session same-origin. Without
  a credential it now answers only `localhost`, `127.0.0.1`, `[::1]` (any port) and the
  allowed hosts, and anything else, including a missing or malformed `Host`
  (user info, an empty or non-numeric port) and a request with two `Host`
  headers, gets one fixed `403` before any other check. With any credential
  configured (a token, a `[[web.credential]]` or an inherited one) any
  `Host` is accepted, as `lambo serve` does (a rebound page cannot present
  a token).
- The multi-session refusal poller kept a ledger cursor only for pinned
  sessions, so an on-demand session's cursor would have been rebuilt every
  round and re-booked the last `LEASE_TTL` of lease refusals each time (#32,
  sixth part; caught before release). A cursor is now kept while its
  session is pinned or attached, and for `LEASE_TTL` after an on-demand
  session is detached (at most 1,024 such), so a reattach inside that
  window does not book its refusals again either.
- A close on a handle whose lease was lost aborted its flush,
  canonization and daemon tasks without waiting for them to stop, so a
  flush already past its store commit could still mirror into the recall
  index after the close returned. They are now aborted and joined (#32,
  seventh part).
- `lambo serve-web`'s `/api/pulse`, polled every 1.5 s by every open tab,
  loaded the whole session twice: once for the event feed and again for the
  counts (#4 PR 1). `/api/stats` did the same. Each now costs one load (and
  with the shared view, none inside the TTL), and the feed and the counts in
  one response always come from the same snapshot.
- A `lambo serve` with a token bound beyond loopback answered `403` to every
  MCP request, because rmcp's default `Host` allow-list admits only
  `localhost`, `127.0.0.1` and `::1` (#32, fifth part). A serve that requires
  a token now accepts any `Host`; a loopback serve with no credential keeps
  the allow-list as DNS-rebinding protection.
- An MCP session id answered any credential that presented it; it now
  answers only the credential that opened it, and another gets rmcp's
  unknown-session answer (#32, fifth part).
- `lambo_stats` and the ledger's stats heartbeat no longer under-report a writer's not-yet-durable mutations. The flush task
  drained the graph's log into its pending batch and updated its depth only
  after releasing the graph lock, so `log_depth + flush_depth` could read 0
  for a session that was still dirty. The depth is now published under the
  same write lock as the drain, and `Memory::stats` reads both under the graph
  lock. Observability only: nothing was ever lost.
- The ledger's applied `completion` lines (`applied` and
  `applied_after_restart`) now carry `semantic_merged`, `reinforced`, `edges`
  and `embedded` beside `created_count` / `matched_count` (#12), so the
  metric-2 facts and embedding coverage outlive the 300 s receipt. Additive:
  `v` and the existing keys are unchanged, and each new key is present only
  for the write kind that has it.

- The write queue's startup probe no longer reports `unmeasured` when the
  embedder's first call is slow (#11). Its discarded warm-up embed shared
  the 5 s budget of the timed legs, and the candle Metal BGE-M3's first
  embed on a cold page cache outran it, so the session never had a probe
  figure to compare its writes against. The warm-up now has its own 30 s
  bound.
- A reported write-queue rate no longer exceeds 1024 items/s (#11). The cap
  was documented but applied only to a zero time, so a fixture embedder's
  probe published about 200,000 items/s.
- A `lambo serve` shutdown is now bounded even when its own timers cannot
  fire (#40). Every shutdown bound is a timer inside the server's async
  runtime, and a wedged runtime (every worker thread blocked, or the thread
  driving the server blocked) fires none of them, so the process logs
  nothing more and waits for its supervisor's kill. The live writer's stall
  in #40 is consistent with that (it was not reproduced). A watchdog thread
  outside the runtime now warns when a stage outlives its own bound by more than 1 s,
  and 20 s after the shutdown began it logs the stalled stage and aborts the
  process. On macOS the abort leaves a crash report with every thread's stack
  in `~/Library/Logs/DiagnosticReports/`. A healthy shutdown takes at most
  18.5 s, so the watchdog never fires on one. **Operator action:** a
  supervisor's kill timeout should exceed 20 s so the watchdog acts first; 30
  s is recommended (launchd `ExitTimeOut`, whose default is 20 s; systemd
  `TimeoutStopSec`). Pre-existing.
- A clean lease release no longer resets a session's fencing token (single
  writer, #1; found by the #23 review). A release deleted the
  `session_leases` row, so the next acquire minted token 1 again, and a writer
  whose lease had lapsed and been taken over could write over the next holder
  once the taker closed cleanly. A release now expires the row (holder
  `lambo:released`) and keeps its token, so tokens only go up for the life of
  a session id, on SQLite, PostgreSQL, CockroachDB and the in-memory store. A
  session that was ever leased therefore refuses unleased writes, as it
  already did while an expired row was present. The documented operator
  override for a wedged holder (`store::lease::OPERATOR_OVERRIDE`) is now the
  matching UPDATE; never delete a lease row.
- A `Memory::close()` cancelled while it was stopping the background write
  queue (for example by a caller's timeout) no longer leaves lane workers or
  the durable-intent replay running. Every worker is aborted before any is
  joined, and handles not yet joined are kept, so a retried `close()` waits for
  them before it drains the log (#27). That retried `close()` also no longer
  waits the full 2 s write-queue drain budget for workers the cancelled call
  had already aborted; it goes straight to joining them. No write was lost
  before: each job is a durable intent the next serve replays.
- `lambo serve-web` checks its bearer token with the same constant-time
  comparison as `lambo serve --transport http` (#28). Its own copy looped
  over the configured token, so the time a check took tracked the secret's
  length; the shared one loops over the presented value, which the caller
  already knows. Which tokens are accepted is unchanged. Pre-existing.
- A holder's shutdown now ends the sessions of clients attached through the
  session endpoint (proxies) once the session is closed, and waits for them,
  for up to 3 s (#28). They used to stay connected until the process exited,
  so a call arriving after the close was refused against a closed session and
  could still write to the call ledger as it drained. A proxy sees the same
  dropped connection a holder exit gives it, a little earlier. A shutdown with
  proxies attached can take up to 3 s longer, after the tail is durable and
  the lease released, never before. Pre-existing.
- Concepts created as `parent_of` ends are embedded (issue #16 §2). Hybrid
  `derive` created an end named only in `parent_of` with no vector, so it was
  invisible to recall's vector leg until `re-embed --missing-only` backfilled
  it, and the receipt read "2 created (1 embedded)". Ends the call creates are
  now embedded with the same context, deadline, failure rule and contract
  stamp as its concepts, and counted in `embedded`. They are not matched
  against existing concepts. A store that advertises vector search but refuses
  the checked lookup leaves them keyword-only, whatever else the call carries.
- Hybrid `record_action` no longer embeds on a store without vector search,
  matching `derive`: nothing is embedded or stamped, and the receipt says
  `(0 embedded)`. Pre-existing.
- The hybrid embedding-context cap counts the real framing bytes (5 with an
  origin, 9 without, not 3), so a context can no longer exceed 16 KiB by up to
  6 bytes. Pre-existing.
- The in-memory graph's write gate refuses a concept whose id names an
  existing interaction, before anything is written or logged (#50). It used to
  overwrite the interaction, and the flush then stored both rows under one id,
  leaving a session that could no longer be loaded. No shipped caller passed
  such an id. An interaction whose id names a concept is now refused with a
  message that says so, instead of one that read as internal corruption.
  Pre-existing.
- Loading a session snapshot refuses a node id that appears twice (two
  concepts, two interactions, or a concept reusing an interaction's id) instead
  of keeping the last concept or failing on an unrelated-looking check (#50).
  No store writes such a snapshot. Pre-existing.

## 0.3.0 (2026-10-07)

### Breaking

- No Windows binary in 0.3.0. The shared session endpoint added for multiple
  clients uses Unix sockets and Unix file metadata with no platform gate, so the
  crate does not compile for `x86_64-pc-windows-msvc`, and regular CI never built
  for Windows to catch it. The release matrix drops the Windows entry and
  `install.sh` points Windows users at v0.2.2, the last release with a Windows
  build. Restoring Windows is #39.

- GC sweep accounting is durable and GC's step-2 cut changed (issue #29). Public
  structs gained fields, so struct-literal construction breaks where
  `..Default::default()` is not used: `MutationBatch::gc_mark` and
  `GraphSnapshot::gc_mark` (new `lambo::types::GcMark`; serde-defaulted and
  omitted when unset, so pre-#29 JSON round-trips unchanged),
  `Config::{gc_max_interval, gc_idle_floor}`,
  `DaemonConfig::{gc_max_interval_secs, gc_idle_floor}`,
  `CycleParams::{gc_max_interval, gc_idle_floor}`,
  `GcParams::{recency_window, max_collect_fraction, min_collect_cap}` and
  `GcOutcome::{collection_cap, collections_deferred, deferred, resources_spared_by_dependents, trigger}`.
  **Operator action:** the schema gains `sessions.last_gc_epoch` and
  `sessions.last_gc_at` on all three dialects, so an already-provisioned
  store (SQLite included: the attach preflight reads the DDL) refuses to
  attach until `lambo provision` re-runs; provisioning adds the columns in
  place (guarded `ALTER`, no data touched). If the rigs have not yet been re-provisioned for
  #17's `mutation_epoch`, one re-provision covers both. Existing rows backfill
  watermark 0 and no sweep time: the first writer to attach starts the
  `gc_max_interval` clock rather than sweeping, so the first timed sweep comes
  a day (and at least 100 mutations) after the upgrade.

- `lambo::Mutation` gained a `RecordAccess` variant (issue #30: the narrow,
  monotonic access-column update), so an exhaustive `match` on it no longer
  compiles; `lambo::store::batch::FlushStep` gained `Accesses` and
  `BulkLimits` gained an `accesses` field for the same reason. Not a wire or
  persisted format: mutations are applied in-process, and the only serialized
  form (the fixtures' JSON loader) gains an additive `record_access` tag.

- `lambo::canon::gate_progress` takes a `PromotionPolicy` argument (fourth
  position, before `min_edge_age`). It decides whether the four store-evidence
  gates are measured at all, so the caller cannot be trusted to check it: under
  `Solo` none of `gc_survived`, blast radius, distinct interactions or coverage
  participates in promotion, and shipping them anyway put "0 of 4 gates met"
  beside a concept due to go Canonical on the next cycle.
- `GateProgress`'s four gate fields moved into a new `SwarmGates` struct behind
  `GateProgress::gates: Option<SwarmGates>`, absent under `Solo`. Rust field
  access moves one level down, but the **move itself** changes no JSON: the
  holder is `#[serde(flatten)]`ed, so under `Swarm` the four keys serialize in
  the same place, with the same names, in the same order as before. The object
  around them is not unchanged — it gained `policy`, and under `Solo` the four
  keys are absent — so a client that only reads the four gates under `Swarm`
  needs no change, while one that enumerates the object's keys does. The
  cooldown fields stayed put deliberately: the re-promotion cooldown is
  policy-independent, and this struct is its only carrier.
- `GateProgress::met_count` returns `Option<usize>` rather than `usize`: `None`
  when the live policy does not read the four gates, so a caller cannot render
  "0 of 4" for a concept whose policy has no such count.
- `LamboFile` gained a public `promotion_policy: Option<PromotionPolicy>`
  field. The struct has all-public fields and no `#[non_exhaustive]`, so every
  external struct-literal construction and exhaustive destructuring of it
  breaks. `..Default::default()` does not.

- `lambo serve` exits **0**, not 1, when a client disconnects before completing
  the MCP `initialize` handshake. That is `rmcp`'s stream-ended case — on stdio,
  EOF on stdin — and reporting it as a config error called an ordinary
  lifecycle event a misconfiguration: the session had already closed and
  flushed cleanly, and the failing status was appended to a successful
  shutdown. It also split the contract across the handshake boundary, since an
  EOF one frame *later* already exited 0. Anything scripting `lambo serve` that
  treated a pre-handshake hangup as a failure will now see success. Every other
  handshake error stays fatal: a client opening with the wrong frame, a
  protocol violation, or a transport fault is still a non-zero exit.

- `store.kind = "postgres"` and `"pg"` now select `StoreKind::Postgres`, not
  CockroachDB. `"cockroach"` and `"crdb"` remain Cockroach. A leftover
  `kind = "postgres"` pointed at a Cockroach cluster fails at provision
  (`CREATE EXTENSION vector`) or first vector query (`<=>`) rather than
  silently ranking with Cockroach SQL.

- `ActionOutcome` gained a public `embedded: usize` field — how many of
  `created` were written with a vector. The struct has all-public fields and no
  `#[non_exhaustive]`, so external struct-literal construction and exhaustive
  destructuring of it break; field access and `..` patterns do not. It is
  reported rather than inferred so that "embedded nothing because it created
  nothing" is distinguishable from "created concepts and left them unembedded",
  which is the exact distinction whose absence hid the defect below.

- Public types gained fields since v0.2.2. None of these structs is
  `#[non_exhaustive]`, so external struct-literal construction and exhaustive
  destructuring break; field access and `..Default::default()` / `..` patterns
  do not. Serialized forms stay compatible: every new serde field is
  `#[serde(default)]`, so JSON written by v0.2.2 still loads.
  - Graph types: `Concept::human_confirmed: i32`;
    `event_time: Option<DateTime<Utc>>` on `Interaction`, `Edge` and
    `lambo::graph::Action` (omitted from JSON when unset);
    `GraphSnapshot::{mutation_epoch, write_intents}`;
    `MutationBatch::mutation_epoch`.
  - Outcomes and stats: `DeriveOutcome::embedded`,
    `MemoryStats::embedded_concepts`, `CanonicalMemory::canonical_key`.
  - Configuration: `Config::promotion_policy`, `EvalParams::promotion_policy`,
    `StoreConfig::vector_dim`, `ServeOptions::{ledger, ledger_heartbeat}`, and
    eleven `EmbedderConfig` fields for the candle and Gemini embedders
    (`device`, `repo`, `revision`, `weights_dir`, `weights_file`, `offline`,
    `keep_warm_secs`, `gemini_project`, `gemini_location`, `gemini_model`,
    `gemini_credentials`).
  - Leases and loading: `LeaseHolder::endpoint`, `LeaseInfo::endpoint`,
    `LoadedSession::write_intents`.
  - MCP parameter structs: `DeriveParams::event_time`,
    `RecordActionParams::event_time`, `StatsParams::{receipt, wait_ms}`; the
    CLI's `re_embed::Args` gained `allow_embedding_mismatch` and
    `missing_only`.

  **Operator action:** the new `event_time` (interactions, edges),
  `human_confirmed` (concepts) and `session_leases.endpoint` columns are added
  in place by `lambo provision` (guarded `ALTER`, no data touched); the same
  re-provision #17 and #29 call for covers them.
- Public enums gained variants, and none is `#[non_exhaustive]`, so an
  exhaustive `match` on them no longer compiles: `StoreKind::Postgres`,
  `EmbedderKind::{Candle, Gemini}`, `LamboError::{EmbedUnavailable, SoftLock}`,
  `Mutation::{PutWriteIntent, ConsumeWriteIntent}` and
  `lambo::store::batch::FlushStep::PutIntents`.
- `lambo::cli::provision::run` takes a third argument, `dsn: Option<&str>`
  (the resolved `store.dsn`; only the Cockroach arm reads it).
  `lambo::store::cockroach::CockroachStore` is now a type alias for
  `PgStore<CockroachDialect>`; its `new` and `seed` keep their signatures.
- Public constants changed value. `lambo::recall::candidates::RECENT_SCORE`
  dropped from `0.5` to `0.35`, a **behaviour change**: concepts that enter
  recall only through the recent-interaction leg now score 0.35, so they rank
  below any genuine BM25 or vector hit (BGE-M3 calibration put the lowest
  durable true semantic hit at 0.3991) instead of above many of them, and
  recall scores a client sees for those concepts drop accordingly (see
  `evidence/mooshik-g-recall-calibration/`). The bind-parameter counts in
  `lambo::store::batch` grew with the new columns: `CONCEPT_COLUMNS` 16 to 17,
  `INTERACTION_COLUMNS` 6 to 7, `EDGE_COLUMNS` 9 to 10.

### Added

- `lambo_stats` (and the `serve --ledger` heartbeat) carries a `gc` object:
  the session's durable sweep mark (`last_gc_at`, `last_gc_epoch`) and the
  last sweep this server ran (`trigger`, `collected`, `deferred`,
  `collection_cap`, `cap_bound`, `resources_spared_by_dependents`,
  `survivors_deferred`; `null` until one runs), plus a `gc:` line on the text
  summary. Additive: no existing key changed. Library: `Memory::gc_stats`,
  `GcStats`, `GcSweepSummary` (issue #29).
- `SessionEndpoint::resolve_in` is now public: `resolve` with the endpoint
  directory supplied, for deriving the address a holder would bind in a
  directory other than this process's own.
- `promotion_policy` as a top-level `lambo.toml` key with a
  `LAMBO_PROMOTION_POLICY` environment override (non-empty env wins; an empty
  value is unset, as everywhere else Lambo overlays the environment). It
  threads onto the `Config` that `Memory::builder().config(..)` reads, so a
  `lambo serve` process selects a canonization policy without a code change.
  The default stays `Swarm`, and an unset key does not move existing
  behaviour. Both surfaces parse through `PromotionPolicy::from_str` —
  trimmed and case-insensitive, like `store.kind` and `embedder.kind` — and an
  unrecognised value is a hard startup error naming both what was written and
  the valid set, never a silent fallback to the default. There is no
  `serve --promotion-policy` flag: no `serve` flag in Lambo duplicates a
  `lambo.toml` key.
- `PromotionPolicy::ALL`, `FromStr` and `Display`. Every refusal message
  enumerates `ALL` and `from_str` searches it, so a variant missing from it
  would be unselectable from both `lambo.toml` and `LAMBO_PROMOTION_POLICY`
  while every refusal kept naming only the others. `ALL` and the enum are
  therefore generated from one variant list, length included, which makes that
  state unrepresentable rather than merely tested — a `PromotionPolicy` variant
  cannot be declared anywhere else.
- `promotion_policy` on the `lambo_stats` payload, its text summary, and the
  `serve --ledger` heartbeat. The payload and the heartbeat come from one
  shared builder (`stats_json`) and so cannot disagree; the text summary is a
  separate `format!` over the same live `Config`, so all three report the same
  value but only two of them are structurally prevented from drifting.
  Read from the live `Config`, so it reports the value that won —
  file, environment, or default. The cycle counters cannot answer the question:
  `canonization_cycles` climbs identically under both policies, and
  `canonical_count` staying at zero is both the normal reading for a young
  `Swarm` session and the whole symptom of a `Solo` selection that did not
  take.
- `/api/inspect` names its own resolution in `promotion_policy` (always
  present, including on a miss) and labels every absent gate block in
  `gate_progress_omitted` (`already_canonical` or `unavailable`). `serve-web`
  is a lease-free reader that resolves its own config, so a gate count with no
  policy beside it was unattributable; the two omission causes used to be one
  indistinguishable `null`. The page acts on the difference rather than merely
  receiving it: `already_canonical` draws nothing, and `unavailable` says the
  checks could not be read — a failed store query no longer renders identically
  to a promoted fact.
- `lambo::RESOLVE_ENV_VARS`: **every** environment variable a Level B resolve
  reads, in one place, for tests and harnesses that need the config to be
  exactly the `--config` file they wrote. Replaces five hand-maintained copies
  of the same list, which had already fallen out of step — and completes it:
  the five copies all named nine variables, omitting `LAMBO_POSTGRES_DSN` and
  the five (`LAMBO_EMBED_DEVICE`, `LAMBO_GEMINI_*`) that `EmbedderConfig`
  overlays regardless of `embedder.kind`. A harness that cleared the old list,
  wrote `store.kind = "postgres"` with no `dsn`, and ran `lambo provision` took
  its DSN from the ambient shell.
  "Every variable a resolve reads" also covers what `build_store` and
  `build_embedder` read after the file overlay, which the first version of this
  list did not: `GCP_LAMBO_CREDENTIALS`, `GOOGLE_APPLICATION_CREDENTIALS` (both
  through `gcp_auth::credentials_path_from_env`, called eagerly by the Gemini
  embedder build and by `PgStore::new` under the IAM opt-in) and
  `LAMBO_POSTGRES_IAM`. Those three pick an *identity* rather than a database:
  a harness that cleared the old list and built a Gemini embedder with no
  `gemini_credentials` authenticated as whatever service account the ambient
  shell named, and billed Vertex calls to it. `LAMBO_VECTOR_BEAM_SIZE` is
  excluded on purpose — it is read when the pool is first used, not during the
  resolve.
- `lambo::store::POSTGRES_IAM_ENV`, the `LAMBO_POSTGRES_IAM` name as a public
  const, declared unconditionally so `RESOLVE_ENV_VARS` can name it in every
  feature row. Pinned equal to the `store-postgres` const `PgStore::new`
  actually reads.

- `StoreKind::Postgres` and Cargo feature `store-postgres` (same sqlx postgres
  driver as `store-cockroach`; no second driver). B2 lands templated-width
  pgvector DDL with an hnsw index from init. Dimensions above 2000 are
  refused at init, naming the pgvector hnsw ceiling and the unimplemented
  `halfvec` hatch. `lambo provision` for `kind = "postgres"` runs
  `init_schema` (not `scripts/provision.sh`).
- DSN identity normalisation beside `store_identity`: two spellings of one
  database (`postgres://u@host/db` and `postgres://u@host:5432/db`) derive one
  session endpoint. Password is stripped from the identity so it never reaches
  the filesystem or the lease row.
- `store_is_shareable(Postgres) = true`: a networked store another process can
  open, ruled in the exhaustive match, not defaulted.
- Postgres ranking: pgvector `<=>` (cosine distance) converts with `1 - d`.
  Cockroach stays `<->` L2 and `1 - d^2/2`. Copying either formula onto the
  other dialect is pinned to fail.

- Cargo feature `embed-gemini`: Vertex `gemini-embedding-001` embeddings, with a
  dim guard for the 768 / 1536 / 3072 the model truncates to.
- `src/gcp_auth.rs`: one Google OAuth path for every adapter that authenticates
  as a Google principal, gated `embed-gemini` OR `store-postgres`. Handles both
  credential kinds (service-account key by `jwt-bearer`, authorized-user ADC by
  `refresh_token`) and asks for the caller's own scope on both grants (the signed
  `scope` claim on one, the `scope` form field on the other), so a Cloud SQL login
  and a Vertex call share an identity without sharing authority. On an ADC the ask
  can only narrow what `gcloud auth application-default login` granted; asking for
  more is refused as `invalid_scope` by the token endpoint rather than later by the
  database.
- The Gemini embedder resolves credentials from `GCP_LAMBO_CREDENTIALS` before
  `GOOGLE_APPLICATION_CREDENTIALS`, the chain the Postgres store already used, so
  one exported variable names one identity for both.
- Cloud SQL IAM database authentication for `store-postgres`, opted into with
  `LAMBO_POSTGRES_IAM` set to a **non-empty** value (empty is the ordinary password
  path, as everywhere else lambo overlays the environment): the connection password
  is an OAuth token minted from the shared credential file, and the pool is rebuilt
  when that token expires. The opt-in is PostgreSQL only
  (`Dialect::SUPPORTS_CLOUD_SQL_IAM_AUTH`), so a build carrying both adapters never
  hands a Cloud SQL token to a Cockroach cluster.
- `scripts/cloudsql-allowlist.sh`: add the running host's egress IP to a Cloud SQL
  instance's authorized networks, idempotently, preserving entries it did not add.
- Released binaries (`ship`) now carry `store-postgres` and `embed-gemini`, so a
  `lambo.toml` naming `postgres` or `gemini` runs on a prebuilt binary.
- `lambo serve` embedder keep-warm (issue #13): a holder-side task embeds one
  short fixed probe every interval and discards the vector, so an idle writer's
  recently touched model weights are more likely to still be resident when the
  next call lands, which reduces how often a call pays the swap-in. It does not
  guarantee residency under heavy memory pressure. Set with `[embedder]
  keep_warm_secs` / `LAMBO_EMBED_KEEP_WARM_SECS`: omitted means auto, `0` is
  off, `N` is every N seconds for any embedder kind. **Behaviour change for
  candle on Metal:** auto is on there (every 10 s), because those weights sit in
  unified memory the macOS pager compresses. Everything else defaults off: CUDA
  weights live in VRAM, the fixture has no weights, and `bge_m3`/`gemini` hold
  their weights in another process. A touch writes nothing (no store I/O, graph
  mutation, ledger line or recall-cache entry), is not part of the embedding
  contract, and first fires one interval after startup, so the handshake gains
  no work. Proxies and one-shot CLI commands never run it.
- A Metal release asset, `lambo-<version>-macos-arm64-metal` (with its
  `.sha256`): the `ship` adapter set plus `embed-candle-metal`, so an Apple
  silicon machine can run the in-process candle embedder (`[embedder]
  kind = "candle"`, `device = "metal"`) from a published binary instead of a
  hand build. It links only macOS system frameworks and `/usr/lib` libraries,
  which the release workflow asserts. The stock `ship` assets are unchanged and
  still carry no candle.
- `install.sh` takes `LAMBO_FLAVOR=metal` to install that asset, with the same
  SHA-256 verification. It is refused with an error on anything but macOS arm64;
  unset, the script installs the stock build as before. `LAMBO_DRY_RUN` set to
  any non-empty value other than `0` (`1`, `yes`, `true`, ...) prints the asset
  and URLs it would fetch, then exits without downloading; unset, empty or `0`
  installs.
- The release workflow can be run by hand (`workflow_dispatch`, `dry_run`
  default true) to build, parity-test and checksum every asset as workflow
  artifacts without tagging. A dispatch never publishes a GitHub release or a
  crate: those jobs run only on a `v*` tag push, and a dispatch with
  `dry_run=false` is refused. Release binaries are now built with
  `LAMBO_GIT_SHA`, so the `serve --ledger` heartbeat names the release commit
  instead of `unknown`.

- Historical event time on writes (D1/D2). `lambo_derive` and
  `lambo_record_action` accept an optional `event_time`, an RFC3339
  about-time such as a commit or document date, stored on the interaction and
  its edges beside the server-stamped `created_at`. Omit it for a live fact,
  which is about now. Every other timestamp argument is still refused by
  name, so `created_at` stays server-owned.

### Fixed

- SQLite's blast radius now counts only structural dependents (#35). A concept
  the focus reached through any edge, including `CoOccurrence`, `Semantic` and
  `Temporal`, counted as a dependent, while Postgres, Cockroach, the in-memory
  store and the graph count `Dependency`, `Causal` and `Hierarchical` edges
  only. On a 3,370-concept dogfood store 673 concepts got a different value and
  14 cleared Stage 3's `blast_radius > 5` bar through non-structural edges
  alone. Stage 3 and budget demotion recompute blast radius when they evaluate a
  concept, so new decisions use the corrected value; values already stored on
  concepts and in canonization events keep the old count until that concept is
  evaluated again.

- A `lambo serve` that loses the election and proxies to the session holder no
  longer keeps its resolved embedder alive. It used to hold the full model for
  as long as its client stayed attached (with candle on Metal, ~1.1 GB of
  weights plus the coalescer threads) without ever embedding; the backends are
  now released before the proxy starts. The model is still loaded while the
  backends resolve and through the election wait, until the role is known
  (tracked in #31). Pre-existing, found in the issue #13 review.
- GC sweeps at human pace without deleting reasoning by session age
  (issue #29). Behaviour changes, each deliberate:
  - **A restart no longer sweeps by itself.** GC's watermark was per-process state starting
    at 0, so once a session passed `gc_interval` lifetime mutations every writer
    restart swept once and bumped every `gc_survived` — three restarts reached
    Stage 1's floor with no new information. The watermark and the time of the
    last sweep now persist with the session beside `mutation_epoch` (stamped on
    every flushed batch, merged monotonically in the flush transaction,
    resumed on load), so a restarted writer sweeps only if a sweep was already
    due by the stored mark: a previously swept session that took at least
    `gc_idle_floor` mutations and was down past `gc_max_interval` sweeps once
    on its first cycle back, which is intended. A never-swept session anchors
    its clock on first attach instead of time-sweeping, and keeps #17's single
    catch-up sweep on the mutation count. The anchor only delays the timed
    trigger: a never-swept session counts its whole lifetime toward
    `gc_idle_floor`, so one with at least that many mutations sweeps once,
    `gc_max_interval_secs` after the anchor, even if idle since (a deliberate
    catch-up; afterwards the mark is set and idle sessions never sweep).
  - **Timed sweeps.** A session also sweeps once `[daemon] gc_max_interval_secs`
    (default 86 400) has passed since its last sweep, if it took at least
    `[daemon] gc_idle_floor` (default 100) mutations since. Idle sessions never
    sweep on time; a writer down for N days sweeps once. The 10 000-mutation
    trigger and every promotion threshold are unchanged.
  - **Step 2 protects reasoning.** Logic, Constraint and Observation are
    exempt from the score cut (orphans and disconnected components are still
    collected; the exemption is `ConceptType::exempt_from_gc_score_cut`, an
    exhaustive table), so the cut removes only Entities and isolated
    Resources. GC's eviction recency is now time since last touch over a fixed
    365-day window (Lambo is long-term memory; what the cut can still reach is
    mostly long-tail pointers, about 4% of the rig's store) instead of
    position in the session span; recall ranking and canonization
    still use the span-relative score. Collections per sweep are capped at
    `max(32, 5%)` of unprotected concepts; a sweep that hits the cap logs a
    warning and reports `GcOutcome::collections_deferred`.
  - **Resources with dependents are kept (operator decision).** The score cut
    no longer collects a Resource that another concept has a `Dependency`,
    `Causal` or `Hierarchical` edge into (what `record_action` writes into the
    things an action depends on, produces or modifies), nor one whose blast
    radius is non-zero (the action node that is the only structural source of
    something). Isolated, untouched Resources still age out over the 365-day
    window. Reported as `GcOutcome::resources_spared_by_dependents`.
  - **An access can only help in GC's cut.** GC no longer switches the whole
    session to the full composite once any concept has been read (ALGO-1's
    switch, which made every unread concept ~20% easier to collect: one access
    on one concept took the rig's first sweep from 159 to 412). Each concept
    scores the live-dimension score plus its own frequency term
    (`score::score_live_plus_frequency`). Recall ranking, the daemon's score
    table and canonization are unchanged.
  - **A future sweep time is re-anchored.** A forward wall-clock jump used to
    persist a future `last_gc_at` that the monotonic merge kept after the
    clock was corrected, switching the time trigger off until real time caught
    up. A stored time more than 5 minutes ahead of `now` is now re-anchored at
    `now`; the regression persists through a flagged path in the session-row
    upsert (`GcMark::last_gc_at_reset`, never stored). `last_gc_epoch` stays
    strictly monotonic.
  - **Repeated clock jumps persist.** A second forward jump and correction in
    one process now re-anchors in the store too; the writer-side reset flag is
    never carried in snapshots.
  - **Sweeps are cheap.** Scoring no longer scans every interaction per
    concept, so a sweep is linear in the store instead of concepts times
    interactions: on the rig copy the first sweep went from 67.5 ms to 9.0 ms
    under the write lock, with identical results.
  - `lambo_stats` reads GC stats once per answer, and
    `resources_spared_by_dependents` no longer counts a Resource that step 3
    collected as disconnected.
  - On a copy of the Metal rig store the first sweep now collects nothing
    (was 537, including 42 Logic and 324 Observations), and collection no
    longer grows with session span alone. Untouched sparse concepts still age
    out once older than the window: an untouched store converges on 130
    collections (Resource 121, Entity 9; 3.9% of the store), with 884 under-bar
    Resources kept by the dependents rule and no change in the concepts above
    Stage 3's blast-radius bar (41 before and after). One access never adds a
    collection. Details in `dev-diary/notes/gc-time-bound-29.md`.
- `access_count` and `last_accessed` are now written (issue #30). No path ever
  wrote them, so the spec §9 `frequency` dimension was dead: GC's step 2 ran on
  the renormalized three-dimension score (ALGO-1) and could not see what agents
  actually recall (all 3,370 concepts on the Metal rig read 0). Every concept
  hit a writer's recall returns now counts once per recall — cache-served or
  not, inside the token budget or not — and a resolved `lambo_inspect` counts
  its focus concept (not the neighbourhood; a refusal counts nothing). Reads
  note hits in a leaf-locked ledger; the daemon applies them in RAM once per
  tick and marks the concepts access-dirty; the write-behind flush persists
  them as one narrow, monotonic update per concept (`access_count` and
  `last_accessed` only, `max` of stored and new — no full-row rewrite, no
  embedding, no vector-index touch; idempotent on replay, fenced like every
  write) through the existing columns (no schema change, no re-provision), and
  `close` takes the remainder, so the counts survive a writer restart. A
  recall that finishes after `close` took the ledger is not counted. Reads
  never grow the mutation log: during a store outage the flush holds at most
  one access update per concept (and never more than half of
  `backend_log_max`), so read traffic alone cannot degrade a session to
  `durability="none"`, and the latest counts land once the store recovers.
  That held drain can occupy up to half of the degrade budget, so while reads
  are active during an outage, writes alone degrade the session at about half
  the configured bound.
  Accesses do **not** advance the mutation epoch, so GC's `gc_interval`
  trigger, the recall cache and hybrid replanning are unaffected and a
  read-heavy session does not sweep on reads. Reader processes (`lambo
  recall`, `serve-web`) count nothing; a proxied call counts once, in the
  holder. Operator-visible effects: recency counts a read as a touch (the later
  of `created_at` and `last_accessed`); **a read-only session no longer goes
  Stale** — reads are activity, by decision (the staleness detector already
  read `last_accessed`; it now has something to read); the daemon score
  table, which recall ranks with, picks up new frequency only at the next real
  write (it rescores on epoch change; an accepted lag: ranking between two
  writes stays stable and cacheable); `lambo_saints` reports non-zero `access_count`. GC's
  score cut adds each concept's own frequency term on top of the live-dimension
  score (#29's additive rule), so an access can only raise that concept's score
  and never makes another concept easier to collect; accesses never advance the
  epoch, so they cannot reach `gc_interval` or `gc_idle_floor`, and a read
  postpones GC's 365-day recency cut for the recalled concept (see
  `dev-diary/notes/issue-30-access-count.md`). Recall ranking, the score table
  and canonization Stage 1 have no such switch: an access moves only the
  accessed concept's score.
- Canonization now fires in long-running low-write deployments: the mutation
  epoch the GC interval measures persists with the session instead of resetting
  on every writer start (issue #17). Thirteen days of dogfooding produced zero
  consolidations because the chain was closed by construction — Stage 1 needs
  `gc_survived >= 3`, survivor bumps come only from GC sweeps, GC ran only
  every 10,000 **in-process** mutations, and the epoch restarted at 0 each
  start, so a single supervised writer never crossed even one sweep. The fix
  is the accounting, not the predicates: `Graph::drain_log` stamps each flushed
  batch with the absolute epoch, every store upserts
  `sessions.mutation_epoch = MAX/GREATEST(existing, stamped)` inside the flush
  transaction (replays converge; a crash cannot separate the counter from the
  content it counts), `load_session` returns it, and `Graph::from_snapshot`
  resumes it. The daemon is unchanged; a writer attaching to a session whose
  resumed epoch already exceeds the interval sweeps once immediately (a
  catch-up, not new collection criteria), then the normal cadence holds.
  Operator-visible: the schema gains `sessions.mutation_epoch` on all three
  dialects, so an already-provisioned store refuses to attach until
  re-provisioned (`lambo provision`); existing rows backfill to 0 and
  accumulate forward — past mutations are not backdated. The recall cache's
  `mutation_epoch` key component now keeps one comparable scale across
  restarts instead of restarting at 0 with each process.
- `lambo_inspect` no longer refuses the focus approximations a model actually
  types, and recall's rendered text now carries the handle it talks about
  (issue #9). On the dogfood rig inspect failed 28.2% of the time (22 of 78
  calls), every one the bare `no concept matching` refusal, because a caller
  working from recall's rendered block had no way to reach the durable node id:
  the id lived only in `structuredContent`, the text a model actually read
  carried none, and at p90 a concept is 548 B a model will not retype. Four
  changes close the gap, and the 2,000-concept fuzzy-scan cap survives all of
  them with its value, its keying on concept count and the O(total-content)
  lowercase pass it refuses all intact:

  - Recall's rendered block is now
    `<content> [Type] (score N.NN, id <short8>, blast radius N)`, the short
    form being the first 8 hex chars of the node id's simple form. The renderer
    and the resolver share one constant (`format::SHORT_ID_CHARS`), and a
    pure-hex focus of 8..=32 chars now resolves through a short-form id leg in
    `resolve_focus` (unique prefix resolves; several refuse with named
    candidates; none falls through to the content legs), so the token a caller
    reads is itself a valid, durable focus by construction. The floor of 8 is
    the deliberate tradeoff: shorter hex prefixes collide with concept ids
    often enough that hex-looking words like "def" would hijack substring
    foci. The portal's structured hit payload gained an additive `node_id`
    field because its byte-for-byte parity check re-renders the context from
    the payload; the MCP `structuredContent` shapes did not move.
  - A focus that matches nothing now offers near-matches the way the Ambiguous
    arm does: the closest concepts by focus-token overlap, recency breaking
    ties, listed with their node ids under an explicit "suggestions (not
    matches)" header, never a silent match. The ranking is bounded by
    construction (it runs only under the scan cap and keeps at most
    `MAX_INSPECT_CANDIDATES` candidates), a focus sharing no token stays a
    bare refusal, and past the cap the suggestions come from the bounded
    subset only, named as such.
  - Past 2,000 concepts the fuzzy leg no longer refuses outright: it scans a
    bounded subset, the 256 most recently created concepts plus the 256
    highest live blast-radius concepts, deterministic and comparison-only to
    build, and every outcome announces the bound (the fuzzy note, the
    ambiguous message and the refusal all name the subset and the cap). A
    match inside the subset resolves; a match outside it fails honestly as
    Oversized rather than pretending nothing exists. Refusing, not trimming,
    remains the rule for the full pass: it is the fallback that is bounded and
    loud, not the search that is silent.
  - Every failed inspect now records its failure mode and its focus in the
    ledger facts before the error returns (`failure` carrying `missing`,
    `ambiguous` or `oversized`, alongside a focus truncated to 200 characters
    with the explicit marker), so the rig's telemetry can classify Missing,
    Ambiguous and Oversized without reproducing the call. The ledger's
    `error_kind` on these lines deliberately stays `unclassified`: the
    classification rides the new fact, and no new error_kind vocabulary was
    minted.

  Acceptance 4 of the issue, the post-change error rate on the rig, is
  post-deploy measurement and has not been taken; nothing here deploys.

- The H3 cross-store parity suite no longer requires zero rank displacement
  from the `postgres-exact` lane. Issue #2's tie-break change invalidated the
  old contract silently: the midpoint probe of "user schema" and "create
  user" ties exactly in the f64 lane (now settled by canonical key, "creat
  user" first) while pgvector's f32 round-trip sees a strict order the other
  way. Both adapters are faithful to their own scores, so a rank swap whose
  score gap sits inside the f32 round-trip bound (`H3_SCORE_SKEW_EPSILON`)
  in both outputs is now accepted, and any swap across a real gap above the
  bound still fails the suite.
- Every score-ordered list now breaks an exact tie on the concept's
  `canonical_key` before falling back to its node id (issue #2). Node ids
  are minted per run (`Uuid::new_v4`), so an id-settled tie was
  deterministic inside a run and arbitrary across them: the same session
  recalled in a different order, and which synonym duplicate surfaced
  first was seeded by process start, not by the data. The chain is
  **score first, then `canonical_key` ascending, then `NodeId`
  ascending**, stated once in `types::tie_break_by_key` and used by
  recall rank and assemble, the inverted index, daemon rescore and the
  stale-session anchor, canonization window and budget demotion, saints,
  inspect focus, the hybrid merge pick, and the store adapters (sqlite
  and the pg family order in SQL, where sqlite's `BINARY` collation
  makes byte order equal to Rust `str` order; `canonical_key` is
  `NOT NULL` in all three schemas, so the SQL `ASC` can never reach the
  comparator's keyless-sorts-last arm).

  Key *presence* is part of the order — a keyless node sorts after every
  keyed one — because the obvious comparator (compare keys when both are
  present, fall through to the id otherwise) is intransitive on mixed
  input: a keyed node could sort both behind and ahead of the same
  keyless one depending on the third element, so sort results depended
  on input order. The id fallback stays because the key is not a total
  separator — synonym duplicates share one, and interactions carry none
  — but it is final only inside each presence class.

  Three fixes rode along where the chain exposed adjacent defects: the
  inverted index's `remove` now drops the tie-break key entry along with
  the postings, so the map's lifecycle mirrors the postings' it was
  pinned to; the hybrid merge pick moved from the async gather phase
  (which holds no graph, and had been picking by raw id) to the commit
  phase, which validates every tier member as a Concept and picks by
  canonical key; and the web event feed orders same-instant events by
  the moved concept's key, which eval makes routine by stamping every
  event in a cycle with the same `now`.

  Deliberately left id-primary, each named at its site: the
  recent-interactions leg (interactions carry no canonical key),
  presentation orderings with no score to tie (drift hits, conflict and
  high-risk output lists), the hotlist (its `seq` is already a total
  order), and rows a `LIMIT` cut before any tie-break could see them —
  `has_boundary_tie` still forces the exact session query, which is
  authoritative, not unconditionally deterministic.

- `lambo_record_action` embeds the concepts it creates. It had no embedder hop
  at all, so every concept it wrote stored `embedding: NULL` while `derive`'s
  concepts were embedded — an inversion in which everything an agent
  **concluded** was findable by semantic recall and everything it **did** was
  reachable by keyword and graph traversal only. Found by dogfooding on
  2026-09-01: 555 of 946 concepts on the live session carried no vector, and
  the split was categorical rather than partial (Observation 68/68, Logic
  109/109, Constraint 130/130 embedded, all of them `derive`'s; Resource
  394/454 and Entity 161/185 NULL, the action string plus every
  `produces`/`modifies`/`depends_on` entry). It accrued daily rather than
  draining, so it was not a backlog any re-embed could clear.

  Embedding happens off-lock through `embed_action_contents`, with
  `hybrid::derive`'s deadline and its transient/permanent error split, because
  the durable-intent replay's consume-or-keep decision turns on that
  difference. An embedder failure **fails the write** rather than degrading it
  (J3-R3-1): degrading silently to `NULL` is what let this go unnoticed. Both
  the write-queue path (every MCP client) and the new async
  `Memory::record_action_embedded_as` (the CLI's `lambo record-action`) stamp
  the contract first and are gated on `MatchStrategy::Hybrid` — under
  `Canonical` there is no vector leg, and embedding there would stamp a
  contract on a session that asked for none. The synchronous
  `Memory::record_action` keeps its old keyword-only behaviour: a sync
  signature has nowhere to put a model call, so it is now the deliberate
  choice rather than the only one.

- `lambo re-embed --missing-only` backfills concepts that have no vector,
  leaving every existing vector and the session contract untouched. Without it
  a session that accumulated `NULL` vectors inside its own current space had no
  repair path: the full migration refuses to run when the live contract is
  already the stored one ("already carries exactly this contract"), which is
  correct for a migration and is exactly the state a repair runs in. The
  backing `Graph::embed_missing` refuses to overwrite an existing vector (that
  is a migration, and migrations move the contract with them) and appends no
  trailing `SetEmbedding`, so a repair never reads as a migration in the
  mutation log.

- A bounded close could abandon its own flush. `close_bounded` registered a
  *fresh* shutdown listener, so the SIGTERM that started the shutdown could be
  the one that listener recorded — and the close then read it as the operator's
  give-up second press and stopped flushing. `EarlyShutdown` now counts signal
  arrivals rather than latching a flag, so the wind-down and the bounded close
  read one shared record and "a second press" means exactly that. The escape
  hatch is deliberately kept: without it a stalled flush is an unkillable
  process.
- `lambo demo` no longer waits on an exact canonization status. It polled for
  equality every 2ms against a ladder advancing one rung per 25ms cycle, so a
  loaded machine could step Candidate → Venerable *between two polls*, after
  which the wait could never match and burned its full 60s deadline on a state
  that had already passed. It now waits for the concept to have reached **at
  least** the rung in question, which is what the demo means and cannot be
  missed.

- `install.sh` on Apple silicon from an x86_64 (Rosetta) shell installs the
  native arm64 build instead of refusing the machine as Intel macOS: it checks
  `sysctl hw.optional.arm64` when `uname -m` says `x86_64`.

### Notes

- B0's extraction already made `crate::store::pg::{PgStore, Dialect}` and
  `crate::store::pg::cockroach::CockroachDialect` public crate API. 0.3.0 is
  the first release that carries them.
