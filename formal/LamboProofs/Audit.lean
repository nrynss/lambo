import LamboProofs.Score
import LamboProofs.Order
import LamboProofs.Expand
import LamboProofs.TopK
import LamboProofs.TopK.Planned
import LamboProofs.Fit
import LamboProofs.Canon
import LamboProofs.Gc
import LamboProofs.Cite
import LamboProofs.Names
import LamboProofs.Lease
import LamboProofs.Receipts
import LamboProofs.Reserve
import LamboProofs.Contract.Stamp
import LamboProofs.Contract.Reembed
import LamboProofs.Contract.Store
import LamboProofs.Contract.Planned
import LamboProofs.Contract.Repin.Planned
import LamboProofs.Fusion.Max
import LamboProofs.Fusion.Rrf
import LamboProofs.Confidence
import LamboProofs.Canonical
import LamboProofs.Dispatch
import LamboProofs.Supersession.Suspected
import LamboProofs.Supersession.Pass
import LamboProofs.Supersession.Recall
import LamboProofs.Policy.Sessions
import LamboProofs.Policy.Support
import LamboProofs.Policy.Score
import LamboProofs.Conflict.Detect
import LamboProofs.Conflict.Contradiction
import LamboProofs.Conflict.Planned
import LamboProofs.Hotlist.List
import LamboProofs.Hotlist.Recall
import LamboProofs.Hotlist.Cycle
import LamboProofs.Drain.Spec.Base
import LamboProofs.Drain.Proofs.Base
import LamboProofs.Drain.Spec.Replay
import LamboProofs.Drain.Proofs.Replay
import LamboProofs.Drain.Spec.Worker
import LamboProofs.Drain.Proofs.Worker
import LamboProofs.Drain.Spec.Close
import LamboProofs.Drain.Proofs.Close
import LamboProofs.Drain.Examples
import LamboProofs.Drain.History
import LamboProofs.Flush.Retry
import LamboProofs.Flush.Loop
import LamboProofs.Flush.Errors
import LamboProofs.BatchQueue.Pure
import LamboProofs.BatchQueue.Worker
import LamboProofs.BatchQueue.Runs
import LamboProofs.Registry.Step
import LamboProofs.Registry.Pure
import LamboProofs.Registry.Runs
import LamboProofs.Registry.Planned
import LamboProofs.Resolve.Construction
import LamboProofs.Resolve.Serve
import LamboProofs.Resolve.Auth
import LamboProofs.Resolve.Args
import LamboProofs.Tiered.Pure
import LamboProofs.Tiered.Machine
import LamboProofs.Tiered.Runs
import LamboProofs.Tiered.History
import LamboProofs.Discovery
import LamboProofs.Feedback.Planned
import LamboProofs.Statement.Spec
import LamboProofs.Statement.Proofs
import LamboProofs.Statement.Examples
import LamboProofs.Statement.Planned
import LamboProofs.Statement.Rekey.Planned
import LamboProofs.Statement.Demote.Planned

/-
# Axiom audit

`#print axioms` lists every axiom a theorem depends on. For this development
the expected output for each line is either "does not depend on any axioms" or
a subset of Lean's three standard axioms: `propext`, `Classical.choice` and
`Quot.sound`. `sorryAx` must never appear. CI (`.github/workflows/lean.yml`)
re-elaborates this file and fails if any answer names another axiom, or if
the number of answers differs from the number of `#print axioms` lines.
-/

open Lambo

-- Scoring
#print axioms Score.score_range
#print axioms Score.rawScore_le
#print axioms Score.score_mono
#print axioms Score.live_le_livePlusFrequency
#print axioms Score.le_listMax

-- Ranking comparators
#print axioms Order.rankMembers_lawful
#print axioms Order.rankMembers_separating
#print axioms Order.rankMembers_canonical_first
#print axioms Order.sorted_unique

-- Recall: expansion, top-K, token budget
#print axioms Expand.expand_sound
#print axioms Expand.expand_complete
#print axioms Expand.expand_nodup
#print axioms TopK.forced_mem_emit
#print axioms TopK.emit_free_le_topK
#print axioms TopK.emit_free_eq_take
#print axioms Fit.fit_prefix_ok
#print axioms Fit.fit_stops_at_first_miss
#print axioms Fit.fit_longest

-- Canonization and garbage collection
#print axioms Canon.legal_demotion_unique
#print axioms Canon.cycle_one_hop
#print axioms Canon.cycle_never_skips
#print axioms Canon.stage3_no_overflow
#print axioms Gc.venerable_canonical_never_collected
#print axioms Gc.bump_never_resets

-- Graph writes
#print axioms Cite.batch_acyclic
#print axioms Cite.written_loadOk
#print axioms Cite.cite_gate_preserves
#print axioms Cite.parent_gate_preserves
#print axioms Cite.redirect_preserves
#print axioms Cite.drop_preserves
#print axioms Cite.loadOk_of_loadOkUnion
#print axioms Cite.union_check_rejects_written
#print axioms Cite.child_cites_parent_loadOk
#print axioms Cite.hierarchical_cycle_not_loadOk
#print axioms Cite.dependency_cycle_not_loadOk
#print axioms Cite.loadOkB_sound
#print axioms Names.names_permanent
#print axioms Names.resolve_never_rebinds

-- Writer lease, receipts, reservations, embedding contract
#print axioms Lease.token_mono
#print axioms Lease.stale_token_refused
#print axioms Lease.later_holder_excludes_earlier
#print axioms Lease.beat_latches_iff
#print axioms Lease.override_beat_latches
#print axioms Lease.refresh_same_token_unbroken
#print axioms Receipts.settleAll_fixed
#print axioms Receipts.expire_keeps_unsettled
#print axioms Receipts.lane_fifo
#print axioms Reserve.takeover_needs_expiry
#print axioms Contract.stampAll_keeps

-- Phase-1 leg fusion and the exact-name step (#288)
#print axioms Fusion.merged_mono
#print axioms Fusion.assign_lowers_named_concept
#print axioms Fusion.raise_keyword_ge_one
#print axioms Fusion.raise_keyword_ge_bm25
#print axioms Fusion.raise_local
#print axioms Fusion.raise_no_demotion
#print axioms Fusion.raise_ahead_le
#print axioms Fusion.raise_eq_assign
#print axioms Fusion.full_keyword_ge_bm25
#print axioms Fusion.full_keyword_eq
#print axioms Fusion.full_local
#print axioms Fusion.full_ahead_le
#print axioms Fusion.full_ahead_le_raise
#print axioms Fusion.full_eq_raise
#print axioms Fusion.full_keeps_beyond_cap_bm25

-- Top-K emission: redundancy skip (#181)
#print axioms TopK.emitR_sublist
#print axioms TopK.forced_mem_emitR
#print axioms TopK.emitR_free_count
#print axioms TopK.emitR_eq_emit_of_no_redundant_pair
#print axioms TopK.emitR_eq_emit_of_no_redundant_distinct_pair
#print axioms TopK.skipsR_nil_of_no_red_distinct
#print axioms TopK.emitR_window_zero
#print axioms TopK.skipsR_spec
#print axioms TopK.skipsR_pairwise
#print axioms TopK.skipsR_not_emitted
#print axioms TopK.skipsR_length_le
-- the rule for #308
#print axioms TopK.skipsLB_spec
#print axioms TopK.load_bearing_mem_emitLB
#print axioms TopK.load_bearing_fit_mem_emitLB
#print axioms TopK.emitLB_eq_emit_of_load_bearing_fill
-- Where an unfound pillar is shown (#280): the planned rule, not in the Rust yet
#print axioms TopK.presentOrder_perm
#print axioms TopK.presentOrder_kept_order
#print axioms TopK.presentOrder_id
#print axioms TopK.shownOrder_found_first
#print axioms TopK.depended_pillar_never_down
-- Recall confidence
#print axioms Confidence.provisional_inUnit
#print axioms Confidence.keywordTerm_half
#print axioms Confidence.keywordTerm_tendsto_one
#print axioms Confidence.provisional_mono_bm25
#print axioms Confidence.provisional_mono_cosine
#print axioms Confidence.noisyOr_eq_one_iff
#print axioms Confidence.keywordOnly_le_noisyOr
#print axioms Confidence.provisional_basis_iff
#print axioms Confidence.provisional_twoLeg_without_median
#print axioms Confidence.provisional_exactName
#print axioms Confidence.topLegs_keywordPhase
#print axioms Confidence.keywordLeg_bm25_best
#print axioms Confidence.topLegs_vector_max
#print axioms Confidence.provisional_isSome_of_built
-- Canonical keys and names
#print axioms Canonical.key_perm
#print axioms Canonical.key_segments_perm
#print axioms Canonical.key_sep_alike
#print axioms Canonical.key_lower
#print axioms Canonical.key_stop_segment
#print axioms Canonical.key_all_stop
#print axioms Canonical.key_eq_iff_perm
#print axioms Canonical.key_idem
#print axioms Canonical.nameKey_eq_iff_perm
#print axioms Canonical.nameKey_all_stop
#print axioms Canonical.issue290_order
#print axioms Canonical.issue290_stopword
#print axioms Canonical.ons_not_idempotent
#print axioms Canonical.leas_not_idempotent
#print axioms Canonical.empty_stem_key
-- empty stems dropped (#301)
#print axioms Canonical.canonicalKeyF_tidy
#print axioms Canonical.keyF_tidy
#print axioms Canonical.keyF_eq_key
#print axioms Canonical.canonicalKeyF_eq_canonicalKey
#print axioms Canonical.nameKeyF_eq_nameKey
#print axioms Canonical.keyF_all_empty
#print axioms Canonical.nameKeyF_all_empty
#print axioms Canonical.keyF_eq_iff_perm
#print axioms Canonical.keyF0_tidy
#print axioms Canonical.issue301_fixed
#print axioms Canonical.pgIndexKey_width
#print axioms Canonical.pgIndexKey_same_key
-- Reciprocal rank fusion (#173) and the name step under RRF
#print axioms Fusion.rrf_range
#print axioms Fusion.rrfSum_mono
#print axioms Fusion.legRank_lt_iff
#print axioms Fusion.legRank_perm
#print axioms Fusion.rrf_perm
#print axioms Fusion.rrf_one_leg_agrees
#print axioms Fusion.rrf_full_named_up
#print axioms Fusion.rrf_full_other
#print axioms Fusion.rrf_full_ahead_le
#print axioms Fusion.full_passes_only_below_floor
#print axioms Fusion.full_rank_eq_raise
#print axioms Fusion.full_rrf_eq_raise
#print axioms Fusion.rrf_name_step_reorders_unnamed
#print axioms Fusion.rrf_beyond_cap_shifts_neighbour
-- Dependency-question dispatch
#print axioms Dispatch.classify_iff
#print axioms Dispatch.classify_marker
#print axioms Dispatch.classify_inside_word
#print axioms Dispatch.classify_into_word
#print axioms Dispatch.depends_only_structural
#print axioms Dispatch.depend_not_marker
#print axioms Dispatch.dependence_types
#print axioms Dispatch.mem_ranked
#print axioms Dispatch.weight_spec
#print axioms Dispatch.ranked_sorted
#print axioms Dispatch.ranked_canonical_first
#print axioms Dispatch.ranked_unique
#print axioms Dispatch.traversal_sound
#print axioms Dispatch.traversal_complete
#print axioms Dispatch.traversal_exact
#print axioms Dispatch.traversal_length_le
#print axioms Dispatch.traversal_canonical_first
#print axioms Dispatch.fitsStructuralWith_iff
#print axioms Dispatch.fitsStructural_iff
#print axioms Dispatch.recall_blend_input
#print axioms Dispatch.recall_one_snapshot
#print axioms Dispatch.recall_skip_fires
#print axioms Dispatch.marker_no_dependents_blends
-- word-boundary markers (#299)
#print axioms Dispatch.classifyWB_iff
#print axioms Dispatch.wb_inside_word
#print axioms Dispatch.wb_into_word
#print axioms Dispatch.wb_hyphen_before
#print axioms Dispatch.wb_hyphen_after
#print axioms Dispatch.issue_queries_general
#print axioms Dispatch.classifyWB_marker
#print axioms Dispatch.classifyWB_each_marker
#print axioms Dispatch.classifyWB_structural
#print axioms Dispatch.classifyWB_agrees
#print axioms Dispatch.traversal_exact_wb
#print axioms Dispatch.fitsStructuralWB_iff
#print axioms Dispatch.recall_blend_input_wb
#print axioms Dispatch.general_blends_wb
-- Embedding contract: override and re-embed
#print axioms Contract.attach_no_override_ok_iff
#print axioms Contract.attach_override_ok_iff
#print axioms Contract.contract_change_explicit
#print axioms Contract.reembed_one_space
#print axioms Contract.no_mixing_without_override
#print axioms Contract.attach_override_relabel_mixes
#print axioms Contract.reembedCmd_refuses_same_contract
#print axioms Contract.reembed_repins_without_warning
#print axioms Contract.missingOnly_skips_canary
-- the fixed re-embed verb (#296)
#print axioms Contract.reembedCmdFixed_repairs_drift
#print axioms Contract.reembedCmdFixed_full_spec
#print axioms Contract.missingOnly_fixed_refuses_drift
#print axioms Contract.fixed_repin_unsafe_needs_optin
#print axioms Contract.gatePinAfter_only_creates
#print axioms Contract.pinAfterFixed_changes_to_live
#print axioms Contract.pinAfterFixed_no_silent_replace
#print axioms Contract.blind_put_lands
-- The rule for #304: a pin row is replaced only by a swap of the row read
#print axioms Contract.pinRun_judged
#print axioms Contract.swap_repin_no_silent_replace
#print axioms Contract.swap_attach_keeps_pin
#print axioms Contract.swap_attach_judges_stored_pin
#print axioms Contract.runAll2_keeps
#print axioms Contract.contract_change_explicit2
#print axioms Contract.runAll2_oneSpace
#print axioms Contract.attachWarnsFixed_relabelled
-- re-embed on a contract-less session (#322)
#print axioms Contract.reembed_contractless_durable_loses_vectors
#print axioms Contract.reembedOrdered_contractless_durable
#print axioms Contract.reembedOrdered_contractless_matches_graph
#print axioms Contract.reembedCmd322_contractless_durable
#print axioms Contract.reembedCmd322_stamped_agrees
#print axioms Contract.reembedOrdered_graph_eq
#print axioms Contract.reembedBatchOrdered_perm
#print axioms Contract.missingOnly_contractless_writes_nothing
-- The override checks the canary pin before it relabels (#307): the planned rule, not in the Rust yet
#print axioms Contract.attachGuarded_ok_iff
#print axioms Contract.attachGuarded_only_refuses
#print axioms Contract.attachGuarded_no_vectors
#print axioms Contract.guarded_relabel_reproduces
#print axioms Contract.renames_judged_by_first_pin
-- The order planned for #396, not in the Rust yet
#print axioms Contract.PinLease.pinned_before_admitted
#print axioms Contract.PinLease.stale_flush_no_pin
-- Context fitting with truncation (#130)
#print axioms Fit.fitBlocks_fits
#print axioms Fit.fitBlocks_of_first_fits
#print axioms Fit.fitBlocks_whole
#print axioms Fit.fitBlocks_rendered_pos
#print axioms Fit.fitBlocks_context_ne_nil
#print axioms Fit.fitBlocks_truncated_prefix
#print axioms Fit.mem_contentCuts
#print axioms Fit.bsearch_spec
#print axioms Fit.truncFirst_longest
#print axioms Fit.fitBlocks_rendered_zero_iff
#print axioms Fit.fitBlocks_rendered_zero_iff_of_le
#print axioms Fit.rust_default_steady
#print axioms Fit.rust_default_longest
#print axioms Fit.rust_rule3_of_mono
#print axioms Fit.rust_jump_skips_a_fitting_form
#print axioms Fit.jump_skips_a_fitting_form
#print axioms Fit.jump_renders_without_the_marker
-- Supersession (#20, #198)
#print axioms Lambo.Supersession.candidate_symm
#print axioms Lambo.Supersession.candidate_dir
#print axioms Lambo.Supersession.candidate_tie
#print axioms Lambo.Supersession.recordRefused_wellDated
#print axioms Lambo.Supersession.suspected_acyclic
#print axioms Lambo.Supersession.select_newer_matches_trigger
#print axioms Lambo.Supersession.select_newer_never_replaced_by_new
#print axioms Lambo.Supersession.verdict_sound
#print axioms Lambo.Supersession.verdict_ne
#print axioms Lambo.Supersession.pair_rule
#print axioms Lambo.Supersession.verdict_outranks_reverse
#print axioms Lambo.Supersession.applySup_unique
#print axioms Lambo.Supersession.applySup_eq_cycle
#print axioms Lambo.Supersession.off_agrees
#print axioms Lambo.Supersession.probesFor_ignore_suspected
#print axioms Lambo.Supersession.signal_suspected
#print axioms Lambo.Supersession.pss_newer
-- highest score per id (#302)
#print axioms Lambo.Supersession.keepF_best
#print axioms Lambo.Supersession.selectF_order_independent
#print axioms Lambo.Supersession.selectF_swap
#print axioms Lambo.Supersession.selectF_mem
#print axioms Lambo.Supersession.selectF_length
#print axioms Lambo.Supersession.selectF_newer_matches_trigger
#print axioms Lambo.Supersession.selectF_newer_not_replaced
#print axioms Lambo.Supersession.selectF_newer_never_replaced_by_new
#print axioms Lambo.Supersession.selectF_tie_not_newer
-- Solo policy
#print axioms Policy.sessionCount_perm
#print axioms Policy.sessionCount_max
#print axioms Policy.sessionCount_attained
#print axioms Policy.sessionCount_mono
#print axioms Policy.sessionCount_zero_gap
#print axioms Policy.sessionCount_window
#print axioms Policy.causal_not_recurrence
#print axioms Policy.supportingTimes_reflush
#print axioms Policy.a_bulk_ingest_recurs_only_under_event_time
#print axioms Policy.score10_mono
#print axioms Policy.classify_mono
#print axioms Policy.policy_cycle_one_hop
#print axioms Policy.solo_cycle_capped
#print axioms Policy.mem_soloCandidates
#print axioms Policy.parse_sound
#print axioms Policy.hierarchical_child_is_dependent_not_recurrence
#print axioms Policy.reused_action_dependency_is_dated_by_its_origin
#print axioms Policy.exact_tie_orders_by_key
#print axioms Policy.spread_days_on_the_boundary
-- dependence dated by its writer (#300)
#print axioms Policy.reused_action_dependency_is_dated_by_its_writer
#print axioms Policy.own_origin_is_the_writing_turn
#print axioms Policy.dependentOriginsW_not_own
#print axioms Policy.dependency_time_supports
#print axioms Policy.supportingTimesW_eq
#print axioms Policy.recurrenceSessionsW_eq
#print axioms Policy.dependentOriginsW_eq
#print axioms Policy.recurrenceW_mono_edge
#print axioms Policy.dependentOriginsW_mono_edge
#print axioms Policy.causal_not_recurrenceW
#print axioms Policy.policy_cycle_one_hop_fixed
#print axioms Policy.band_mono_fixed_edge
-- Conflict detection and contradiction dating
#print axioms Lambo.Conflict.conflictAt_isSome_iff
#print axioms Lambo.Conflict.single_agent_never_conflicts
#print axioms Lambo.Conflict.qualifies_iff
#print axioms Lambo.Conflict.conflictAt_perm_secondsAgo
#print axioms Lambo.Conflict.excluded_edge_irrelevant
#print axioms Lambo.Conflict.lapse_permanent
#print axioms Lambo.Conflict.resend_drops_original_writer
#print axioms Lambo.Conflict.declaredAt_le_createdAt
#print axioms Lambo.Conflict.declaredAt_mono_write
#print axioms Lambo.Conflict.backdated_not_eligible
#print axioms Lambo.Conflict.contradictionAt_no_cutoff
#print axioms Lambo.Conflict.contradictionAt_sound
#print axioms Lambo.Conflict.contradictionAt_perm
-- first and latest writer per edge (#297)
#print axioms Lambo.Conflict.resend_keeps_creator
#print axioms Lambo.Conflict.resend_still_fires
#print axioms Lambo.Conflict.conflictAtFixed_of_unreinforced
#print axioms Lambo.Conflict.conflictAtFixed_of_conflictAt
#print axioms Lambo.Conflict.conflictAtFixed_perm_secondsAgo
#print axioms Lambo.Conflict.issue_297_fixed
#print axioms Lambo.Conflict.second_resend_drops_first_resender
-- Writes stamped ahead of the clock (#305): the planned rule, not in the Rust yet
#print axioms Lambo.Conflict.qualifiesBy_iff
#print axioms Lambo.Conflict.future_excludedBy
#print axioms Lambo.Conflict.conflictAtBy_isSome_iff
#print axioms Lambo.Conflict.conflictAtBy_writer
#print axioms Lambo.Conflict.conflictAtBy_of_fixed
#print axioms Lambo.Conflict.conflictAtBy_eq_of_honest
#print axioms Lambo.Conflict.admissibleB_iff
#print axioms Lambo.Conflict.new_only_if_ahead
#print axioms Lambo.Conflict.contradictionAtB_of_old
#print axioms Lambo.Conflict.contradictionAtB_sound
-- #362: the time library's limits (jiff's).
#print axioms Lambo.Conflict.windowStart_durationOf
#print axioms Lambo.Conflict.conflictAtFixed_lo_irrelevant
#print axioms Lambo.Conflict.cutoff_durationOf
#print axioms Lambo.Conflict.contradictionAt_lo_irrelevant
-- Daemon hot list (#179, #196)
#print axioms Lambo.Hotlist.enforce_length_le
#print axioms Lambo.Hotlist.enforce_countC_le
#print axioms Lambo.Hotlist.enforce_evicts_lowest
#print axioms Lambo.Hotlist.enforce_keeps_reserved
#print axioms Lambo.Hotlist.insertFull_evicts_le_one
#print axioms Lambo.Hotlist.insert_refresh
#print axioms Lambo.Hotlist.insertFull_inv
#print axioms Lambo.Hotlist.insertMany_inv
#print axioms Lambo.Hotlist.prio_tie_inv
#print axioms Lambo.Hotlist.insertAll_order_irrelevant
#print axioms Lambo.Hotlist.order_matters_when_full
#print axioms Lambo.Hotlist.mem_hotPayloads
#print axioms Lambo.Hotlist.lapsed_not_forced
#print axioms Lambo.Hotlist.windowCheck_none_iff
#print axioms Lambo.Hotlist.forces_iff
#print axioms Lambo.Hotlist.hot_member_emitted
#print axioms Lambo.Hotlist.hot_member_emittedR
#print axioms Lambo.Hotlist.collected_not_emitted
#print axioms Lambo.Hotlist.cycle_drops_collected
#print axioms Lambo.Hotlist.cycle_evicts_fresh_hit
-- the cycle since #298
#print axioms Lambo.Hotlist.cycleFixed_inv
#print axioms Lambo.Hotlist.cycleFixed_sound
#print axioms Lambo.Hotlist.cycleFixed_evicts_only_for_held
#print axioms Lambo.Hotlist.cycleFixed_keeps_hits
#print axioms Lambo.Hotlist.cycleFixed_keys_eq_hits
#print axioms Lambo.Hotlist.cycleFixed_perm_cycle_of_no_evict
#print axioms Lambo.Hotlist.cycleFixed_keeps_fresh_hit
-- Write-queue drain and replay (#116, #117)
#print axioms Lambo.Drain.drain_fifo
#print axioms Lambo.Drain.drain_settles_each
#print axioms Lambo.Drain.crash_never_reapplies
#print axioms Lambo.Drain.close_settles_all
#print axioms Lambo.Drain.shutdown_no_silent_loss
#print axioms Lambo.Drain.replay_drained
#print axioms Lambo.Drain.replay_idempotent
#print axioms Lambo.Drain.replay_complete_idem
#print axioms Lambo.Drain.replay_seq_order
#print axioms Lambo.Drain.replay_epoch_seq_order
#print axioms Lambo.Drain.inputFact_goes_on
#print axioms Lambo.Drain.sessionWide_stops
#print axioms Lambo.Drain.transient_skip_reorders
#print axioms Lambo.Drain.outage_then_replay_reorders
#print axioms Lambo.Drain.clock_step_reorders
#print axioms Lambo.Drain.outage_failed_then_applied
#print axioms Lambo.Drain.store_error_blocks_backlog
-- input refusals, per-agent order and the in-session hold (#294, #295)
#print axioms Lambo.Drain.replayStep_inputRefusal_stops
#print axioms Lambo.Drain.stepQ_failed
#print axioms Lambo.Drain.stepQ_sessionWide
#print axioms Lambo.Drain.fixed_sessionWide_stops
#print axioms Lambo.Drain.stepFixed_refusesInput
#print axioms Lambo.Drain.loopD_deferred
#print axioms Lambo.Drain.loopD_applied
#print axioms Lambo.Drain.loopD_failed
#print axioms Lambo.Drain.loopD_skip
#print axioms Lambo.Drain.loopD_stop
#print axioms Lambo.Drain.loopD_facts
#print axioms Lambo.Drain.loopD_no_overtake
#print axioms Lambo.Drain.replayD_cases
#print axioms Lambo.Drain.replayD_facts
#print axioms Lambo.Drain.replayD_applied_pending
#print axioms Lambo.Drain.mem_eq_of_key
#print axioms Lambo.Drain.fixedD_input_goes_on
#print axioms Lambo.Drain.minE_spec
#print axioms Lambo.Drain.minE_self
#print axioms Lambo.Drain.swapIn_perm
#print axioms Lambo.Drain.swapIn_length
#print axioms Lambo.Drain.swapIn_epochs
#print axioms Lambo.Drain.regroupN_perm
#print axioms Lambo.Drain.regroupN_epochs
#print axioms Lambo.Drain.regroupN_sorted
#print axioms Lambo.Drain.regroupN_of_sorted
#print axioms Lambo.Drain.insertK_perm
#print axioms Lambo.Drain.loadOrder_perm
#print axioms Lambo.Drain.replayOrder_perm
#print axioms Lambo.Drain.replayOrder_sorted
#print axioms Lambo.Drain.replayOrder_epochs
#print axioms Lambo.Drain.replayOrder_agrees
#print axioms Lambo.Drain.orderInv_perm
#print axioms Lambo.Drain.applyMut_jobs
#print axioms Lambo.Drain.foldl_jobs
#print axioms Lambo.Drain.loopD_preserves
#print axioms Lambo.Drain.replayD_preserves
#print axioms Lambo.Drain.pairwise_of_agent_filters
#print axioms Lambo.Drain.stepQ_skip
#print axioms Lambo.Drain.serveQ_block
#print axioms Lambo.Drain.serveQ_log
#print axioms Lambo.Drain.applyLog_append
#print axioms Lambo.Drain.applyLog_keys
#print axioms Lambo.Drain.applyLog_sorted
#print axioms Lambo.Drain.replayP_preserves
#print axioms Lambo.Drain.loopD_settles
#print axioms Lambo.Drain.replayP_progress
#print axioms Lambo.Drain.ofAgent_append
#print axioms Lambo.Drain.ofAgent_cons
#print axioms Lambo.Drain.ofAgent_nil
#print axioms Lambo.Drain.mem_ofAgent
#print axioms Lambo.Drain.head_agent
#print axioms Lambo.Drain.ofAgent_single
#print axioms Lambo.Drain.dropFirst_spec
#print axioms Lambo.Drain.ordW_init
#print axioms Lambo.Drain.ordW_move
#print axioms Lambo.Drain.startW_ord
#print axioms Lambo.Drain.finishW_ord
#print axioms Lambo.Drain.stepW_ord
#print axioms Lambo.Drain.runW_ord
#print axioms Lambo.Drain.capsW_shrink
#print axioms Lambo.Drain.startW_caps
#print axioms Lambo.Drain.finishW_caps
#print axioms Lambo.Drain.stepW_caps
#print axioms Lambo.Drain.runW_caps
#print axioms Lambo.Drain.retry_settles_head
#print axioms Lambo.Drain.stepW_fenced
#print axioms Lambo.Drain.fence_stops_applies
#print axioms Lambo.Drain.sessionW_orderInv
#print axioms Lambo.Drain.serveR_reported
#print axioms Lambo.Drain.serveR_log
#print axioms Lambo.Drain.sessionW_then_serve_order
#print axioms Lambo.Drain.work_log
#print axioms Lambo.Drain.drained_final
#print axioms Lambo.Drain.workerStep_atomic
#print axioms Lambo.Drain.loop_facts
#print axioms Lambo.Drain.close_answer
#print axioms Lambo.Drain.retry_upgrades
#print axioms Lambo.Drain.replay_applied_pending
#print axioms Lambo.Drain.replay_order
#print axioms Lambo.Drain.load_seq_order
#print axioms Lambo.Drain.load_epoch_seq_order
#print axioms Lambo.Drain.outage_failed_but_owed
#print axioms Lambo.Drain.bad_id_never_settled
-- The close, crash and shutdown over the current worker (#295 on)
#print axioms Lambo.Drain.keysW_of
#print axioms Lambo.Drain.stepW_inv
#print axioms Lambo.Drain.runW_inv
#print axioms Lambo.Drain.sessionW_inv
#print axioms Lambo.Drain.ansOf_closeD_settled
#print axioms Lambo.Drain.ansOf_closeD_unsettled
#print axioms Lambo.Drain.owedW_of
#print axioms Lambo.Drain.held_at_close
#print axioms Lambo.Drain.outage_holds
#print axioms Lambo.Drain.heldErrW_holds
#print axioms Lambo.Drain.lookupTimeout_settles
#print axioms Lambo.Drain.stepW_log
#print axioms Lambo.Drain.runW_log_refines
#print axioms Lambo.Drain.serveR_applied_pending
#print axioms Lambo.Drain.flushed_write_never_reapplied
#print axioms Lambo.Drain.FateW.holds_answer
#print axioms Lambo.Drain.not_owed_of_consumed
#print axioms Lambo.Drain.shutdown_exactly_one
-- Dead-lettered batches at close (#345)
#print axioms Lambo.Drain.keysLanded_disjoint
#print axioms Lambo.Drain.sessLog_puts_nodup
#print axioms Lambo.Drain.dropped_iff_not_committed
#print axioms Lambo.Drain.closeW_vouches_dead_letteredW
#print axioms Lambo.Drain.closeW_vouches_dead_lettered
#print axioms Lambo.Drain.closeD_durable_iff
#print axioms Lambo.Drain.closeD_retry
#print axioms Lambo.Drain.keptAtConsume_vouches_after_panic
#print axioms Lambo.Drain.runP_inv
#print axioms Lambo.Drain.settlePrune_exact
#print axioms Lambo.Drain.settlePrune_unsettled_bounded
#print axioms Lambo.Drain.settlePrune_settled_forgotten
-- Where the lookup-timeout streak resets (#346)
#print axioms Lambo.Drain.lookupStreak_eq_runSince
#print axioms Lambo.Drain.timeout_held_iff
#print axioms Lambo.Drain.streak_old_counts_across_commit
#print axioms Lambo.Drain.streak_okArm_counts_across_commit
#print axioms Lambo.Drain.streak_both_forgets_run
-- Store flush path
#print axioms Flush.flushWithRetry_backoff
#print axioms Flush.ladder_exhausted
#print axioms Flush.ladder_ok_effect
#print axioms Flush.upsert_idempotent
#print axioms Flush.good_reachable
#print axioms Flush.step_calls_unconsumed
#print axioms Flush.never_resent
#print axioms Flush.committed_sublist
#print axioms Flush.transient_retried
#print axioms Flush.exhausted_retained
#print axioms Flush.constraint_dead_lettered
#print axioms Flush.stale_write_one_call
#print axioms Flush.stale_write_retained
#print axioms Flush.override_refresh_retakes
#print axioms Flush.flush_after_fence_latched
#print axioms Flush.stop_requeues
#print axioms Flush.stopped_accounted
#print axioms Flush.no_silent_loss
#print axioms Flush.abort_loses
#print axioms Flush.fencing_refuses_after_takeover
#print axioms Flush.degraded_silent
-- the fence since #293
#print axioms Flush.stepFixed_agrees
#print axioms Flush.takeover_fences_fixed
#print axioms Flush.no_flush_after_fence_fixed
#print axioms Flush.fence_before_due_tick_fixed
#print axioms Flush.stale_write_never_resent
#print axioms Flush.stop_drops_fenced
#print axioms Flush.good_reachable_fixed
#print axioms Flush.no_silent_loss_fixed
#print axioms Flush.close_ok_no_drop
#print axioms Flush.close_ok_over_drop
-- guarded lease and stats calls (#301)
#print axioms Flush.lease_panic_loses
#print axioms Flush.stats_panic_loses
#print axioms Flush.lease_hang_blocks_stop
#print axioms Flush.close_ok_over_panic
#print axioms Flush.stepUnguarded_agrees
#print axioms Flush.closeOkUnguarded_agrees
#print axioms Flush.cycleFixed_erased_irrelevant
#print axioms Flush.good_reachable_guarded
#print axioms Flush.no_silent_loss_guarded
#print axioms Flush.stop_exits_guarded
#print axioms Flush.close_ok_no_drop_guarded
#print axioms Flush.close_ok_accounted_guarded
-- error classes (#301)
#print axioms Flush.permanent_retryable_old
#print axioms Flush.permanent_retried_retained
#print axioms Flush.permanent_one_call
#print axioms Flush.permanent_degrades_classed
#print axioms Flush.permanent_never_resent_classed
#print axioms Flush.transient_retryable_fixed
#print axioms Flush.via_fixed_agrees
#print axioms Flush.stepClassed_agrees
#print axioms Flush.runClassed_old
#print axioms Flush.good_reachable_classed
#print axioms Flush.no_silent_loss_classed
#print axioms Flush.stopped_accounted_classed
#print axioms Flush.close_not_ok_degraded
#print axioms Flush.close_ok_no_drop_classed
#print axioms Flush.close_ok_accounted_classed
-- value-scoped and store-scoped permanent errors (#301)
#print axioms Flush.value_rejected_not_retryable
#print axioms Flush.store_permanent_not_retryable
#print axioms Flush.transient_retryable_split
#print axioms Flush.via_cls
#print axioms Flush.via_split_agrees
#print axioms Flush.value_rejected_dead_letters
#print axioms Flush.store_permanent_degrades_split
#print axioms Flush.no_silent_loss_split
#print axioms Flush.close_ok_accounted_split
#print axioms Flush.backoffAt_capped
#print axioms Flush.flushWithRetry_sleep_total
#print axioms Flush.ladder_length_le
#print axioms Flush.ladder_same_batch
#print axioms Flush.ladder_dropLast_retryable
#print axioms Flush.replay_absorbs
#print axioms Flush.retained_leads
#print axioms Flush.run_calls_after
#print axioms Flush.cycle_held
#print axioms Flush.cycle_poll_waits
#print axioms Flush.run_stopped_silent
#print axioms Flush.fenced_stops
#print axioms Flush.flush_after_takeover
-- Candle batch queue
#print axioms Lambo.BatchQueue.answered_at_most_once
#print axioms Lambo.BatchQueue.eventually_all_answered
#print axioms Lambo.BatchQueue.served_when_left_alone
#print axioms Lambo.BatchQueue.shutdown_drains
#print axioms Lambo.BatchQueue.answers_are_own
#print axioms Lambo.BatchQueue.answers_wired
#print axioms Lambo.BatchQueue.forwards_capped
#print axioms Lambo.BatchQueue.forwardIsolated_rowwise
#print axioms Lambo.BatchQueue.take_ends
#print axioms Lambo.BatchQueue.pick_progress
#print axioms Lambo.BatchQueue.takePrioritized_fst
#print axioms Lambo.BatchQueue.lengthChunks_perm
#print axioms Lambo.BatchQueue.chunksOf_eq_lit
#print axioms Lambo.BatchQueue.removeDesc_eq
#print axioms Lambo.BatchQueue.worker_death_transient
#print axioms Lambo.BatchQueue.transient_fault_recovers
#print axioms Lambo.BatchQueue.queued_bulk_starves
#print axioms Lambo.BatchQueue.test_stream_of_singles
#print axioms Lambo.BatchQueue.long_recall_waits_out_the_take
#print axioms Lambo.BatchQueue.death_after_shutdown_abandons_queue
#print axioms Lambo.BatchQueue.wedged_stays
#print axioms Lambo.BatchQueue.core_at_rest
#print axioms Lambo.BatchQueue.work_progress
#print axioms Lambo.BatchQueue.workN_idle
#print axioms Lambo.BatchQueue.good_reachable
#print axioms Lambo.BatchQueue.restart_serves_queue
#print axioms Lambo.BatchQueue.chunksOf_slack
#print axioms Lambo.BatchQueue.takePrioritized_length_le
#print axioms Lambo.BatchQueue.topUp_cap
#print axioms Lambo.BatchQueue.takePrioritized_perm
#print axioms Lambo.BatchQueue.forwardIsolated_device_down
#print axioms Lambo.BatchQueue.forwardIsolated_width_mismatch
#print axioms Lambo.BatchQueue.forwardIsolated_length
#print axioms Lambo.BatchQueue.phi_rust
#print axioms Lambo.BatchQueue.pullOf_drive
#print axioms Lambo.BatchQueue.pullOf_nil
#print axioms Lambo.BatchQueue.lengthChunks_long_text_alone
#print axioms Lambo.BatchQueue.lengthChunks_slack_edge
#print axioms Lambo.BatchQueue.test_healthy
#print axioms Lambo.BatchQueue.test_one_bad
#print axioms Lambo.BatchQueue.test_panic
#print axioms Lambo.BatchQueue.test_device_down
#print axioms Lambo.BatchQueue.test_lone_bad
#print axioms Lambo.BatchQueue.test_lone_rerun
#print axioms Lambo.BatchQueue.test_width_mismatch
#print axioms Lambo.BatchQueue.test_take_singles_first
#print axioms Lambo.BatchQueue.test_initial_take
#print axioms Lambo.BatchQueue.test_top_up
#print axioms Lambo.BatchQueue.test_recall_next_forward
#print axioms Lambo.BatchQueue.test_no_pull_after_shutdown
#print axioms Lambo.BatchQueue.test_gave_up_not_forwarded
-- Serve session registry
#print axioms Lambo.Registry.reach_inv
#print axioms Lambo.Registry.mems_le_places
#print axioms Lambo.Registry.attaches_le_permits
#print axioms Lambo.Registry.unplaced_le_cap
#print axioms Lambo.Registry.one_build
#print axioms Lambo.Registry.erase_claim_quiescent
#print axioms Lambo.Registry.erasing_no_build
#print axioms Lambo.Registry.retry_admits_over_held
#print axioms Lambo.Registry.drop_clears
#print axioms Lambo.Registry.timeout_clears
#print axioms Lambo.Registry.retry_waits_previous
#print axioms Lambo.Registry.retry_backoff
#print axioms Lambo.Registry.sweep_skips_in_flight
#print axioms Lambo.Registry.detach_release
#print axioms Lambo.Registry.write_refused_fenced
#print axioms Lambo.Registry.beat_latches
#print axioms Lambo.Registry.stale_latches_and_wakes
#print axioms Lambo.Registry.watcher_fires_after_latch
#print axioms Lambo.Registry.lost_detach_preserves_replacement
#print axioms Lambo.Registry.dropped_flight_fences_next
#print axioms Lambo.Registry.late_release_fences_next
-- The rule for #313
#print axioms Lambo.Registry.gated_release_no_handle
#print axioms Lambo.Registry.gated_release_spares_handles
-- The rule planned for #395, not in the Rust yet
#print axioms Lambo.Registry.counted_release_no_handle
#print axioms Lambo.Registry.counted_release_spares_handles
#print axioms Lambo.Registry.unanswered_stays_unattachable
#print axioms Lambo.Registry.gate_refuses_iff
#print axioms Lambo.Registry.chooseVictim_max
#print axioms Lambo.Registry.at_share_evicts_own
#print axioms Lambo.Registry.placeShare_fair
#print axioms Lambo.Registry.inv_step
#print axioms Lambo.Registry.live_on_demand_le_places
#print axioms Lambo.Registry.previous_wait_expires
#print axioms Lambo.Registry.fAdmit_own
#print axioms Lambo.Registry.start_needs_absent
#print axioms Lambo.Registry.admit_fills_or_releases
#print axioms Lambo.Registry.tomb_never_admitted
#print axioms Lambo.Registry.attach_waits_previous
#print axioms Lambo.Registry.mem_due
#print axioms Lambo.Registry.rResult_slot
#print axioms Lambo.Registry.pinnedRetry_ge
#print axioms Lambo.Registry.sweep_never_pinned
#print axioms Lambo.Registry.sweep_takes_idle
#print axioms Lambo.Registry.evict_victim
#print axioms Lambo.Registry.detach_leaves
#print axioms Lambo.Registry.write_through_live
#print axioms Lambo.Registry.beat_own_gen
#print axioms Lambo.Registry.stale_not_own_gen
#print axioms Lambo.Registry.parked_needs_wake
#print axioms Lambo.Registry.erase_fence_not_lost
#print axioms Lambo.Registry.lostRun_matching_live
#print axioms Lambo.Registry.lostRun_preserves_other_handle
#print axioms Lambo.Registry.eClaim_fences
#print axioms Lambo.Registry.eClaim_refuses_busy
#print axioms Lambo.Registry.eEnd_commit
#print axioms Lambo.Registry.forScope_exit_iff
#print axioms Lambo.Registry.stdio_exits_on_loss
#print axioms Lambo.Registry.unplacedCap_pos
#print axioms Lambo.Registry.placeShare_pos
#print axioms Lambo.Registry.chooseVictim_eligible
#print axioms Lambo.Registry.chooseVictim_none_iff
#print axioms Lambo.Registry.answer_retry_after_ge
#print axioms Lambo.Registry.answer_erasing
#print axioms Lambo.Registry.answer_live_iff
#print axioms Lambo.Registry.slotViews_pinned_first
#print axioms Lambo.Registry.slotViews_complete
#print axioms Lambo.Registry.negGet_create_not_absent
#print axioms Lambo.Registry.negGet_expired
#print axioms Lambo.Registry.busy_never_cached
#print axioms Lambo.Registry.panic_after_admit
-- Command resolution and serve preflight
#print axioms Lambo.Resolve.load_refuses_unknown
#print axioms Lambo.Resolve.load_store_no_fallback
#print axioms Lambo.Resolve.resolve_built_allowed
#print axioms Lambo.Resolve.main_built_allowed
#print axioms Lambo.Resolve.resolve_builds_at_most_one
#print axioms Lambo.Resolve.embedder_only_when_needed
#print axioms Lambo.Resolve.verify_builds_embedder_though_needs_embedder_false
#print axioms Lambo.Resolve.store_read_only_iff
#print axioms Lambo.Resolve.full_ok
#print axioms Lambo.Resolve.storeOnly_ok
#print axioms Lambo.Resolve.storeOnly_kind_and_store_differ
#print axioms Lambo.Resolve.echo_never_width_mismatch
#print axioms Lambo.Resolve.cockroach_width_refused
#print axioms Lambo.Resolve.pin_mismatch_refused
#print axioms Lambo.Resolve.search_contract_holds
#print axioms Lambo.Resolve.resolve_ok_arm
#print axioms Lambo.Resolve.main_never_mismatch_or_panic
#print axioms Lambo.Resolve.main_canon
#print axioms Lambo.Resolve.resolve_canon_would_build_store
#print axioms Lambo.Resolve.unknown_key_exit1
#print axioms Lambo.Resolve.preflight_exit_codes
#print axioms Lambo.Resolve.preflight_exit1
#print axioms Lambo.Resolve.preflight_stdio_many
#print axioms Lambo.Resolve.preflight_stdio_ignores_tokens
#print axioms Lambo.Resolve.preflight_bad_flag
#print axioms Lambo.Resolve.preflight_bad_env
#print axioms Lambo.Resolve.preflight_env_wins
#print axioms Lambo.Resolve.preflight_ok_stdio
#print axioms Lambo.Resolve.preflight_ok_http
#print axioms Lambo.Resolve.preflight_ok_start_allowed
#print axioms Lambo.Resolve.exposed_bind_refused_before_build
#print axioms Lambo.Resolve.heartbeat_without_ledger_refused_before_build
#print axioms Lambo.Resolve.serve_preflight_refusal_builds_nothing
#print axioms Lambo.Resolve.render_noninterference
#print axioms Lambo.Resolve.parseAuthArg_total
#print axioms Lambo.Resolve.statsValid_iff
#print axioms Lambo.Resolve.embedValid_iff
#print axioms Lambo.Resolve.credential_refusal_reveals_equality
#print axioms Lambo.Resolve.serve_web_flag_refusal_leaks
-- auth-token redaction (#315)
#print axioms Lambo.Resolve.parseWebAuthArg_ok_iff
#print axioms Lambo.Resolve.parseWebAuthArg_error_iff
#print axioms Lambo.Resolve.web_flag_refusal_eq_serve
#print axioms Lambo.Resolve.web_flag_refusal_keeps_reason
#print axioms Lambo.Resolve.serve_web_flag_refusal_fixed
#print axioms Lambo.Resolve.hyphen_token_leaked
#print axioms Lambo.Resolve.unexpected_arg_leaked
#print axioms Lambo.Resolve.unexpected_arg_constant
#print axioms Lambo.Resolve.argShown_from_flag
#print axioms Lambo.Resolve.unexpected_arg_fixed
#print axioms Lambo.Resolve.flagTakesHyphen_total
#print axioms Lambo.Resolve.b1_fail_open
#print axioms Lambo.Resolve.authFlagValue_spaced_none_iff
#print axioms Lambo.Resolve.authFlagValue_eq_form
#print axioms Lambo.Resolve.flagTakes_agrees_base
#print axioms Lambo.Resolve.argShownFixed_from_flag
#print axioms Lambo.Resolve.quotedRender_hidden
#print axioms Lambo.Resolve.quotedRender_shown
#print axioms Lambo.Resolve.quotedRender_noninterference
#print axioms Lambo.Resolve.quotedRender_unexpected_is_render
#print axioms Lambo.Resolve.missing_value_kept
#print axioms Lambo.Resolve.re_review_fixed
#print axioms Lambo.Resolve.load_unknownKey
#print axioms Lambo.Resolve.load_embed_no_fallback
#print axioms Lambo.Resolve.needsEmbedder_table
#print axioms Lambo.Resolve.mismatchFlag_writer
#print axioms Lambo.Resolve.readers_no_mismatch_flag
#print axioms Lambo.Resolve.resolveBackends_trace
#print axioms Lambo.Resolve.resolveStoreOnly_trace
#print axioms Lambo.Resolve.no_serving_store
#print axioms Lambo.Resolve.full_loaded_reads_none
#print axioms Lambo.Resolve.resolveEmbed_ok
#print axioms Lambo.Resolve.resolveBackends_store_uncompiled
#print axioms Lambo.Resolve.hard_error_examples
#print axioms Lambo.Resolve.storeOnly_ignores_embedder
#print axioms Lambo.Resolve.embed_ignores_store
#print axioms Lambo.Resolve.memory_any_dim
#print axioms Lambo.Resolve.preflight_bad_transport
#print axioms Lambo.Resolve.debug_constant
#print axioms Lambo.Resolve.secretNew_ok
#print axioms Lambo.Resolve.secretNew_examples
#print axioms Lambo.Resolve.recall_rules_test
#print axioms Lambo.Resolve.canon_rules_test
#print axioms Lambo.Resolve.serve_has_no_clap_rules
-- Tiered store
#print axioms Lambo.Tiered.indexSide_keeps_durable
#print axioms Lambo.Tiered.write_commits
#print axioms Lambo.Tiered.lease_mono
#print axioms Lambo.Tiered.mirror_ends
#print axioms Lambo.Tiered.repair_converges
#print axioms Lambo.Tiered.repair_silent_after_loss
#print axioms Lambo.Tiered.erase_silences_repair
#print axioms Lambo.Tiered.mirror_starts_held
#print axioms Lambo.Tiered.settle_consistent
#print axioms Lambo.Tiered.reader_stays_inSync
#print axioms Lambo.Tiered.breaker_open_falls_back
#print axioms Lambo.Tiered.breaker_one_probe
#print axioms Lambo.Tiered.read_breaker_open
#print axioms Lambo.Tiered.finish_overtaken
#print axioms Lambo.Tiered.rerank_exact
#print axioms Lambo.Tiered.rerank_ignores_engine
#print axioms Lambo.Tiered.knnFetch_bounds
#print axioms Lambo.Tiered.nextVersion_refuses_older
#print axioms Lambo.Tiered.nextVersion_gt
#print axioms Lambo.Tiered.noteRefresh_never_adopts
#print axioms Lambo.Tiered.reembed_migration_misindexed
#print axioms Lambo.Tiered.inplace_reembed_mixes_builds
#print axioms Lambo.Tiered.reader_never_rechecks
#print axioms Lambo.Tiered.mirror_lands_after_erase
#print axioms Lambo.Tiered.mirror_does_not_submit_after_erase
#print axioms Lambo.Tiered.mirror_bulk_in_flight_does_not_recreate_marker
#print axioms Lambo.Tiered.repair_uses_rechecked_snapshot
#print axioms Lambo.Tiered.edge_only_batch_leaves_marker_behind
#print axioms Lambo.Tiered.rerank_partial_not_exact
#print axioms Lambo.Tiered.stale_pass_keeps_newer_version
#print axioms Lambo.Tiered.mirTimeout_ends
#print axioms Lambo.Tiered.run_lease_mono
#print axioms Lambo.Tiered.fenced_write_refused
#print axioms Lambo.Tiered.putAll_eq
#print axioms Lambo.Tiered.reconcile_matches
#print axioms Lambo.Tiered.finish_inSync
#print axioms Lambo.Tiered.breaker_trips
#print axioms Lambo.Tiered.breaker_counts
#print axioms Lambo.Tiered.breaker_probe_outcome
#print axioms Lambo.Tiered.read_not_inSync_falls_back
#print axioms Lambo.Tiered.fenced_iff
#print axioms Lambo.Tiered.checkMarker_inSync_iff
#print axioms Lambo.Tiered.settle_trusted
#print axioms Lambo.Tiered.version_holder_first
#print axioms Lambo.Tiered.version_counter
-- contract-moving batches (#319)
#print axioms Lambo.Tiered.switches_noSet
#print axioms Lambo.Tiered.switches_stampFirst
#print axioms Lambo.Tiered.switches_names
#print axioms Lambo.Tiered.mirror_agrees
#print axioms Lambo.Tiered.write_agrees
#print axioms Lambo.Tiered.write_agrees_noSet
#print axioms Lambo.Tiered.write_agrees_stampFirst
#print axioms Lambo.Tiered.mirror_switch_writes_nothing
#print axioms Lambo.Tiered.write_switch_writes_nothing
#print axioms Lambo.Tiered.reembed_migration_held_back
#print axioms Lambo.Tiered.reembed_migration_repaired
#print axioms Lambo.Tiered.relabel_leaves_new_index_empty
#print axioms Lambo.Tiered.projectFinal_misses_relabel
#print axioms Lambo.Tiered.projectFinal_ahead_of_durable
#print axioms Lambo.Tiered.reorder_changes_durable

-- serve-web session discovery listing (#276)
#print axioms Lambo.Discovery.old_lists_erased
#print axioms Lambo.Discovery.old_not_fresh
#print axioms Lambo.Discovery.old_violates
#print axioms Lambo.Discovery.fixed_coderabbit
#print axioms Lambo.Discovery.fixed_shares
#print axioms Lambo.Discovery.fixed_fresh
#print axioms Lambo.Discovery.listing_safe
#print axioms Lambo.Discovery.fixed_no_erased_listed
#print axioms Lambo.Discovery.one_read_at_a_time

-- Recall feedback, the handle table (#380): the planned rule, not in the Rust yet
#print axioms Lambo.Feedback.accepted_was_shown
#print axioms Lambo.Feedback.one_accepted_per_handle
#print axioms Lambo.Feedback.refusal_keeps_state
-- Statement identity (#375, #385, #402, #403): the rule the Rust follows
#print axioms Lambo.Statement.same_order
#print axioms Lambo.Statement.label_same_iff
#print axioms Lambo.Statement.matched_iff
#print axioms Lambo.Statement.label_match_by_key
#print axioms Lambo.Statement.insert_uniq
#print axioms Lambo.Statement.create_uniq
#print axioms Lambo.Statement.create_names_ok
#print axioms Lambo.Statement.uniq_mono
#print axioms Lambo.Statement.rekey_plan_uniq
#print axioms Lambo.Statement.named_match
#print axioms Lambo.Statement.refused_iff
#print axioms Lambo.Statement.refused_writes_nothing
#print axioms Lambo.Statement.named_answer_stable
#print axioms Lambo.Statement.sentence_match_order
#print axioms Lambo.Statement.restatement_matches
#print axioms Lambo.Statement.created_match_iff
#print axioms Lambo.Statement.sentence_match_unique
#print axioms Lambo.Statement.two_matches
#print axioms Lambo.Statement.label_ambiguous_iff
#print axioms Lambo.Statement.match_stays
#print axioms Lambo.Statement.repeatsObservation_iff
#print axioms Lambo.Statement.resolveRef_iff
#print axioms Lambo.Statement.ref_two_candidates
#print axioms Lambo.Statement.dedupe_same
#print axioms Lambo.Statement.dedupe_joins
#print axioms Lambo.Statement.orderF_eq_tokensF
-- The stored key of an action (#385)
#print axioms Lambo.Statement.actionKey_iff
#print axioms Lambo.Statement.actionKey_apart
#print axioms Lambo.Statement.write_keyOk
#print axioms Lambo.Statement.ofRow_toRow
#print axioms Lambo.Statement.toRow_actionRowsOk
#print axioms Lambo.Statement.index_of_load
-- The identity rule planned for #374 and its re-key, not in the Rust yet
#print axioms Lambo.Statement.outer_words
#print axioms Lambo.Statement.outer_key
#print axioms Lambo.Statement.outer_path
#print axioms Lambo.Statement.outer_bare_path
#print axioms Lambo.Statement.outer_idem
#print axioms Lambo.Statement.outer_final_mark
#print axioms Lambo.Statement.keyO_eq_iff_perm
#print axioms Lambo.Statement.nameKeyO_none_iff
#print axioms Lambo.Statement.rekey_plan_load
#print axioms Lambo.Statement.rekey_turn
#print axioms Lambo.Statement.rekey_names_load
#print axioms Lambo.Statement.blocked_never_loads
#print axioms Lambo.Statement.rekey_action_rows
#print axioms Lambo.Statement.rekey_reads_back
-- The rule planned for #386, not in the Rust yet
#print axioms Lambo.Statement.demote_refused_unchanged
#print axioms Lambo.Statement.demote_refused_iff
#print axioms Lambo.Statement.demote_ids
#print axioms Lambo.Statement.demote_names_ok
#print axioms Lambo.Statement.demote_load_ok
#print axioms Lambo.Statement.demote_unnamed
-- Findings about the rule the Rust follows
#print axioms Lambo.Statement.issue375_pairs
#print axioms Lambo.Statement.plain_order_merges_migrate
#print axioms Lambo.Statement.restatements_match
#print axioms Lambo.Statement.labels_ignore_order
#print axioms Lambo.Statement.order_rule_merges
#print axioms Lambo.Statement.order_rule_splits
#print axioms Lambo.Statement.label_text_merges_reversed
#print axioms Lambo.Statement.named_reorder_refused
#print axioms Lambo.Statement.issue402
#print axioms Lambo.Statement.strict_name_costs
#print axioms Lambo.Statement.named_observation_repeats
#print axioms Lambo.Statement.synonym_joins_labels_only
#print axioms Lambo.Statement.synonym_onto_name
#print axioms Lambo.Statement.synonym_order_breaks_uniq
#print axioms Lambo.Statement.same_not_transitive
#print axioms Lambo.Statement.label_has_two_matches
#print axioms Lambo.Statement.label_fallback_not_stable
#print axioms Lambo.Statement.reference_ambiguous
#print axioms Lambo.Statement.call_holds_created_only
#print axioms Lambo.Statement.rekey_plan_cases
#print axioms Lambo.Statement.order_rule_change_breaks_uniq
#print axioms Lambo.Statement.issue403
#print axioms Lambo.Statement.prefer_label_moves
#print axioms Lambo.Statement.call_observation_moves
#print axioms Lambo.Statement.text_twice_in_call
#print axioms Lambo.Statement.name_beside_row_moves_label
-- Findings about the stored key of an action
#print axioms Lambo.Statement.issue385
#print axioms Lambo.Statement.old_action_rows
#print axioms Lambo.Statement.uniq_alone_misses_index
