---
title: 0.6.0 Traceability Matrix
date: 2026-05-11
target_release: 0.6.0
desc: Needs to requirements to design/interfaces to test-plan traceability for the 0.6.0 rewrite
blast_radius: dev/needs.md; dev/requirements.md; dev/acceptance.md; dev/design/*; dev/interfaces/*; dev/test-plan.md
status: locked
---

# Traceability Matrix

## Current applicability

The stable 0.6 rewrite identifiers below are retained traceability, not permission
for public migration or superseded identity/provider behavior. Current contracts
are owned by accepted [ADRs](adr/ADR-0.6.0-decision-index.md), maintained
[interfaces](interfaces/README.md) (shared capability contracts under
`interfaces/contracts/` and thin deltas including [rust.md](interfaces/rust.md)),
and the [active architecture](design/fathomdb-data-plane-architecture-v2.md).
Published `v0.8.38` (`ecea52b20` / `2026-12-22`) / active `0.8.39` workspace
admits Schema `41` (Path A packed-BLOB vectors, `40`-table `TABLE_MANIFEST`,
`20` visibility-trigger tables / `60` triggers, `64` governed ops / `107`
allowlist spellings, `50` shared error classes, `63` Rust facade types at
published `v0.8.38`; offline `fathomdb migrate` for `37..=40 -> 41`),
`logical_id`-alone active identity, engine-enforced caller `scope`,
built-in-provider-or-none admission, cross-process `open_readonly` /
dual-lockfile coexistence, Stage 1 replication, and explicit maintenance as
documented there. Current release-local needs and requirements live in the
[0.8.39 release plan](plans/0.8.39/plan.md).
Historical migration fixtures do not establish a general public upgrade path;
global acceptance IDs and thresholds are unchanged.

This file proves end-to-end traceability for the 0.6.0 rewrite:

`needs.md` -> `requirements.md` -> `design/*` and `interfaces/*` -> `test-plan.md`.

Rules:

- Every `NEED-*` maps to at least one `REQ-*`.
- Every `REQ-*` maps to at least one `AC-*` and therefore at least one `T-*`
  (per `dev/test-plan.md` ID convention).
- Every planned test exists to satisfy one or more `REQ-*` (and therefore one
  or more `NEED-*`).

This matrix is intentionally coarse-grained: it ties needs to the owning
requirements and the owning design/interface docs, and points to test-plan suite
coverage for execution identity.

## Matrix

| NEED      | Need summary                                                                             | Key REQs                                                               | Design owners                                                                 | Interface owners                                          | Test-plan coverage                                  |
| --------- | ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- | ----------------------------------------------------------------------------- | --------------------------------------------------------- | --------------------------------------------------- |
| NEED-001  | trustworthy canonical storage                                                            | REQ-021, REQ-022a/b, REQ-023, REQ-031d, REQ-042                        | design/engine.md, design/migrations.md, design/errors.md, design/recovery.md  | interfaces/{python,typescript,rust}.md, interfaces/cli.md | AC-021..AC-025, AC-034a..AC-035c, AC-046a..AC-050c  |
| NEED-002  | local-first privacy/offline                                                              | REQ-033, REQ-054, REQ-037                                              | design/embedder.md, design/recovery.md                                        | interfaces/{python,typescript,rust}.md, interfaces/cli.md | AC-035d..AC-045, AC-041, AC-058                     |
| NEED-003  | low-ceremony embedded deploy                                                             | REQ-053, REQ-024, REQ-021                                              | design/bindings.md, design/engine.md                                          | interfaces/{python,typescript,rust,cli}.md                | AC-057a..AC-060b, AC-023a/b                         |
| NEED-004  | backup/export + recovery                                                                 | REQ-012, REQ-035, REQ-036, REQ-037, REQ-038, REQ-039, REQ-040, REQ-054 | design/recovery.md, design/errors.md                                          | interfaces/cli.md                                         | AC-026..AC-028c, AC-039a/b..AC-045, AC-058..AC-063c |
| NEED-004a | backup minimizes service interruption                                                    | REQ-012, REQ-024                                                       | design/recovery.md, design/engine.md                                          | interfaces/cli.md                                         | AC-035d..AC-045                                     |
| NEED-005  | permissive licensing posture                                                             | REQ-047, REQ-048, REQ-049, REQ-050, REQ-052                            | design/release.md                                                             | (n/a)                                                     | AC-051a..AC-056                                     |
| NEED-006  | database-quality releases                                                                | REQ-047, REQ-048, REQ-049, REQ-050, REQ-052                            | design/release.md                                                             | (n/a)                                                     | AC-051a..AC-056                                     |
| NEED-010  | small learnable SDK                                                                      | REQ-053, REQ-056                                                       | design/bindings.md, design/errors.md                                          | interfaces/{python,typescript,rust}.md                    | AC-057a..AC-060b                                    |
| NEED-011  | SDK vs operator boundary                                                                 | REQ-037, REQ-054                                                       | design/recovery.md, design/bindings.md                                        | interfaces/cli.md, interfaces/{python,typescript,rust}.md | AC-041, AC-054, AC-057a, AC-058                     |
| NEED-011a | dedicated operator surface                                                               | REQ-035, REQ-036, REQ-037, REQ-038, REQ-039, REQ-040, REQ-054          | design/recovery.md                                                            | interfaces/cli.md                                         | AC-026..AC-028c, AC-039a/b..AC-045, AC-058..AC-063c |
| NEED-012  | hybrid retrieval                                                                         | REQ-010, REQ-011, REQ-017, REQ-018, REQ-029, REQ-034                   | design/retrieval.md, design/vector.md, design/projections.md                  | interfaces/{python,typescript,rust}.md                    | AC-011a..AC-020, AC-081a/b/c                       |
| NEED-013  | graph-oriented model                                                                     | REQ-053 (typed writes), REQ-057..REQ-059                               | design/engine.md, design/op-store.md                                          | interfaces/{python,typescript,rust}.md                    | AC-061a..AC-063c                                    |
| NEED-014  | explicit catch-up barrier                                                                | REQ-030, REQ-016, REQ-008                                              | design/scheduler.md, design/projections.md, design/bindings.md                | interfaces/{python,typescript,rust}.md                    | AC-029..AC-033                                      |
| NEED-015  | migrations-on-open reporting                                                             | REQ-042, REQ-046a/b                                                    | design/migrations.md, design/engine.md, design/errors.md                      | interfaces/{python,typescript,rust}.md                    | AC-046a..AC-050c                                    |
| NEED-016  | cross-platform support                                                                   | REQ-048, REQ-052                                                       | design/release.md                                                             | (n/a)                                                     | AC-051a..AC-056                                     |
| NEED-017  | no implicit model download (0.7.1 exception: opt-in default-embedder weight fetch per ADR-0.7.1-default-embedder-weight-fetch) | REQ-033                                                                | design/embedder.md                                                            | interfaces/{python,typescript,rust}.md                    | AC-035d..AC-045                                     |
| NEED-020  | bounded shutdown/no deadlocks                                                            | REQ-021, REQ-023, REQ-024, REQ-030                                     | design/engine.md, design/lifecycle.md, design/scheduler.md                    | interfaces/{python,typescript,rust}.md                    | AC-021..AC-025, AC-029..AC-033                      |
| NEED-020a | concurrent queries stay low-latency                                                      | REQ-010, REQ-011, REQ-018, REQ-022a                                    | design/retrieval.md, design/engine.md                                         | interfaces/{python,typescript,rust}.md                    | AC-011a..AC-020, AC-021..AC-025, AC-081a/b/c        |
| NEED-021  | corruption detection/diagnostics                                                         | REQ-031d, REQ-038, REQ-039, REQ-040, REQ-063, REQ-064                  | design/recovery.md, design/errors.md, design/engine.md                        | interfaces/cli.md, interfaces/{python,typescript,rust}.md | AC-035d..AC-045, AC-043a/b/c, AC-069, AC-070        |
| NEED-022  | interactive performance                                                                  | REQ-009a/b, REQ-010, REQ-011                                           | design/retrieval.md, design/vector.md                                         | interfaces/{python,typescript,rust}.md                    | AC-011a..AC-020                                     |
| NEED-023  | usable without DB expertise                                                              | REQ-001..REQ-008, REQ-042, REQ-056                                     | design/lifecycle.md, design/errors.md, design/engine.md                       | interfaces/{python,typescript,rust,cli}.md                | AC-001..AC-010, AC-057a..AC-060b                    |
| NEED-024  | operational transparency                                                                 | REQ-001..REQ-008                                                       | design/lifecycle.md                                                           | interfaces/{python,typescript,rust}.md                    | AC-001..AC-010                                      |
| NEED-025  | minimal migrations/upgrade complexity                                                    | REQ-046a/b, REQ-047..REQ-050                                           | design/migrations.md, design/release.md                                       | (n/a)                                                     | AC-046a..AC-056                                     |
| NEED-026  | security hardening (no implicit network egress; bounded validation; FTS5 / input safety) | REQ-060, REQ-061, REQ-062, REQ-065, REQ-066                            | design/embedder.md, design/op-store.md, design/retrieval.md, design/errors.md | interfaces/cli.md, interfaces/{python,typescript,rust}.md | AC-064, AC-065, AC-066, AC-067, AC-068a/b/c/d       |

### Note on NEED-026

NEED-026 was added 2026-05-11 to give the security-hardening AC cluster
(REQ-060..REQ-066 / AC-064..AC-070) an explicit traceability row. The
underlying user-facing concerns are implicit in NEED-001 (trustworthy
storage), NEED-002 (local-first / no implicit egress), and NEED-021
(corruption detection / safety). NEED-026 is the dedicated trace row for
the 2026-05-02 HITL security amendment; NEED-021 also picks up the
diagnostic-facing REQ-063 / REQ-064 / AC-069 / AC-070 rows because they
overlap with corruption diagnostics.

## Pre-Lock Validation

The coarse matrix is ready for HITL lock review with the following checks
complete:

- Every `NEED-*` row maps to concrete `REQ-*` ids present in
  `dev/requirements.md`.
- Every referenced design/interface file exists and is the owning surface for
  the cited behavior.
- `dev/acceptance.md` carries the authoritative REQ->AC matrix; `dev/test-plan.md`
  defines deterministic `AC-*` -> `T-*` identities and suite/scaffold ownership.

Deep traceability to every explicit `T-*` id and concrete fixture file remains
deferred until the test fixtures and scaffold paths stabilize during
implementation.

## 0.8.37 Need -> REQ -> AC -> Candidate Test Trace

| Slice | Need | Requirement | Acceptance | Design / Interface Owners | Actual candidate test witness / disposition |
| --- | --- | --- | --- | --- | --- |
| 20 | `N37-SCORES` | `R37-SCORES` | `AC37-SCORES` | `design/retrieval.md`, `design/embedder.md`, `interfaces/contracts/search-filter.md`, `interfaces/{rust,rust-sdk,python,typescript,mcp}.md` | `fathomdb-engine/src/rerank/tests.rs::a_successful_batch_returns_its_logits`; `src/python/tests/test_ce_observations.py::test_ce_observations_disabled_scores_are_not_fabricated`; `src/ts/tests/ce-observations.test.ts` (`CE receipts preserve disabled status...`); `fathomdb-mcp/tests/ce_controls.rs::ce_controls_are_explicitly_refused_by_real_handler_before_search` |
| 20 | `N37-LONG` | `R37-LONG` | `AC37-LONG` | `design/embedder.md`, `design/retrieval.md`, `interfaces/contracts/search-filter.md`, `interfaces/{rust,python,typescript}.md` | `fathomdb-embedder/src/ce_windows/tests.rs::ce_windows_sample_uniform_original_spans_and_do_not_mutate_head_tokenizer`, `ce_windows_unicode_spans_recover_original_substrings_with_full_packed_fit`; `fathomdb/tests/reexports.rs::ce_observation_and_window_types_resolve_through_facade`; `src/python/tests/test_ce_observations.py::test_ce_short_fit_winner_is_exact_original_body_on_all_routes`; `src/ts/tests/ce-observations.test.ts` (`CE short-fit winner uses exact original UTF-8 body...`) |
| 30 | `N37-CPU` | `R37-CPU` | `AC37-CPU` | `design/embedder.md`, `dev/plans/0.8.37/slice-30/{results.md,verification.json}` | Bounded 4-setting × 3-store study completed (`L2 = 0`, 12/12 reopen probes, 14,400 SDK calls); **defaults unchanged** because promotion barriers stayed explicit |
| 40A | `N37-EVIDENCE` | `R37-EVIDENCE` | `AC37-EVIDENCE-MAP` | `interfaces/contracts/graph-evidence.md`, `design/bindings.md`, `interfaces/{rust,rust-sdk,python,typescript}.md` | `fathomdb-engine/tests/slice40a_evidence_pack.rs::exact_utf8_span_and_framing_are_in_the_byte_budget`, `property_unicode_source_and_rendered_map_roundtrip`; `src/python/tests/test_slice40a_evidence_pack.py::test_property_source_rendered_roundtrip` |
| 40A | `N37-EVIDENCE` | `R37-EVIDENCE-BUDGET` | `AC37-EVIDENCE-BUDGET` | `interfaces/contracts/graph-evidence.md`, `design/bindings.md` | `fathomdb-engine/tests/slice40a_evidence_pack.rs::hard_arity_identity_and_body_admission_is_not_render_admission`, `closed_json_codec_keeps_decimal_source_offsets_and_refuses_bad_types`; `fathomdb-sdk/tests/slice40a_evidence_pack.rs::approved_stateless_functions_and_value_types_resolve_through_application_sdk` |
| 40A | `N37-EVIDENCE` | `R37-EVIDENCE-AUTH` | `AC37-EVIDENCE-RESOLVE` | `interfaces/contracts/graph-evidence.md`, `design/bindings.md` | `fathomdb-engine/tests/slice40a_evidence_pack.rs::real_db_authorized_frozen_duplicate_resolution_then_erasure_refusal`, `real_derived_source_mapping_and_foreign_frozen_authority_are_separate`; `src/python/tests/test_slice40a_evidence_pack.py::test_real_frozen_resolver_and_erasure_keep_authority` |
| 40A | `N37-EVIDENCE` | `R37-EVIDENCE-CE` | `AC37-EVIDENCE-CE-MAP` | `interfaces/contracts/graph-evidence.md`, `design/bindings.md` | `fathomdb-engine/tests/slice40a_evidence_pack.rs::ce_mapping_translates_only_exact_resolved_source_bytes`, `ce_metadata_admission_includes_winner_hash_even_for_unmappable_inputs`; `src/ts/tests/slice40a-evidence-pack.test.ts` (`CE adapter maps verified exact bytes...`) |
| 40B | `N37-GROUP` | `R37-GROUP` | `AC37-GROUP-COLLECT` | `adr/ADR-0.8.37-group-aware-bounded-grouping.md`, `design/retrieval.md`, `design/fathomdb-data-plane-architecture-v2.md`, `interfaces/contracts/search-filter.md`, `interfaces/{rust,rust-sdk,python,typescript,mcp,mcp-tools}.md` | `fathomdb-engine/src/collapse/tests.rs::layer_collector_prioritizes_first_children_and_exports_metric_order`; `fathomdb-sdk/tests/slice40_bounded_grouping.rs::lexical_duplicate_skew_preserves_b_and_c_beyond_the_old_shortlist`, `numeric_tags_boolean_and_signed_zero_have_the_locked_identity`; `src/python/tests/test_slice40b_grouping.py::test_collapse_codec_is_closed_and_preserves_utf8`; `src/ts/tests/slice40b-grouping.test.ts` |
| 40B | `N37-GROUP` | `R37-GROUP-BOUND` | `AC37-GROUP-BOUND` | `adr/ADR-0.8.37-group-aware-bounded-grouping.md`, `design/retrieval.md`, `design/mcp-adapter/design.md` | `fathomdb-engine/src/collapse/tests.rs::bounded_collector_never_retains_more_than_capacity_or_internal_quota`, `amended_vector_traversal_status_is_truthful_boolean_with_withheld_counts`; `fathomdb-sdk/tests/slice40_bounded_grouping.rs::undeclared_key_and_grouped_graph_refuse_instead_of_ignoring_the_option`; `fathomdb-mcp/tests/grouped_search.rs::grouped_collapse_input_validation_schema_and_output_contract`; `data/0.8.37/slice-40/40b-cpu-campaign.json` (`seq-440`: `M02 p95 = 53.68 ms`, `M03 p95 = 83.18 ms`, `8/8 invariants_ok`) |
| 40B | `N37-GROUP` | `R37-GROUP-FROZEN` | `AC37-GROUP-FROZEN` | `adr/ADR-0.8.37-group-aware-bounded-grouping.md`, `interfaces/contracts/graph-evidence.md`, `design/mcp-adapter/design.md` | `fathomdb-sdk/tests/slice40_bounded_grouping.rs::reusable_frozen_eligibility_can_change_collapse_and_zero_ce_ignores_large_pool`; `fathomdb-mcp/tests/grouped_search.rs::grouped_continuation_refuses_managed_write_erase_and_epoch_drift`, `grouped_continuation_refuses_raw_ownerless_fts_rowid_swap_with_unchanged_visibility`; `src/python/tests/test_slice40b_grouping.py::test_grouping_routes_refusals_and_reusable_frozen_context` |
| 50 | `N37-THIN` | `R37-THIN-QUERY` | `AC37-THIN-QUERY` | `adr/ADR-0.8.28-vector-compatibility-open-policy.md` (Slice 50 amendment), `design/rust-vec-path-a-design.md`, `design/engine.md`, `interfaces/contracts/open-config.md`, `interfaces/{rust,rust-sdk,python,typescript,mcp,mcp-tools,wire}.md` | `fathomdb-engine/tests/slice50_query_vector.rs::provider_capture_reopen_none_equality_uncentered_and_mean_pinned_both_quant_modes`, `slice30_observer_records_not_run_precomputed_query_vector_without_dispatch`; `fathomdb-sdk/tests/slice50_query_vector.rs::sdk_default_embedder_capture_matches_reopen_none_equality`; `fathomdb-mcp/tests/slice50_query_vector.rs::default_embedder_capture_and_provider_free_reopen_match_exactly`; `src/python/tests/test_slice50_query_vector.py::test_real_db_provider_free_matches_provider_baseline_collapse_and_backlog`; `src/ts/tests/slice50-query-vector.test.ts` |
| 50 | `N37-THIN` | `R37-THIN-VALIDATE` | `AC37-THIN-VALIDATE` | `adr/ADR-0.8.28-vector-compatibility-open-policy.md`, `interfaces/contracts/search-filter.md`, `interfaces/contracts/open-config.md` | `fathomdb-engine/tests/slice50_query_vector.rs::fail_closed_validation_refusals_perform_zero_vector_scans`, `corrupt_profile_mean_and_null_mean_above_threshold_return_storage_before_scan`; `fathomdb-mcp/tests/slice50_query_vector.rs::query_vector_schema_validation_and_fail_closed_refusals_without_leaks`, `stored_non_default_cohort_refuses_fail_closed_without_leaks`; `src/python/tests/test_slice50_query_vector.py::test_property_negative_zero_canonicalization_and_idempotence`, `test_property_norm_tolerance_boundary_and_no_silent_renormalization` |
| 50 | `N37-THIN` | `R37-THIN-STATE` | `AC37-THIN-STATE` | `adr/ADR-0.8.28-vector-compatibility-open-policy.md`, `design/engine.md` | `fathomdb-engine/tests/slice50_query_vector.rs::zero_durable_mutation_and_preexisting_blocked_backlog_truthfulness` |
| 50 | `N37-THIN` | `R37-THIN-FROZEN` | `AC37-THIN-FROZEN` | `interfaces/contracts/graph-evidence.md`, `interfaces/wire.md`, `design/mcp-adapter/design.md` | `fathomdb-engine/tests/slice50_query_vector.rs::frozen_reuse_trigger_bypass_tampering_evidence_binding_and_precedence`; `fathomdb-sdk/tests/slice50_query_vector.rs::sdk_query_vector_validation_and_frozen_evidence_precedence`; `fathomdb-mcp/tests/slice50_query_vector.rs::frozen_and_grouped_query_vector_refuse_post_mint_mean_vec_drift_without_leaks`, `grouped_and_frozen_query_vector_refuse_post_mint_managed_write_drift` |
| 60 | `N37-GRAPH` / checkpoints | `R37-GRAPH-CONTROL`, `R37-ATTRIBUTION-CONTROL`, `R37-RISK-CURVE`, `R37-READY-CHECKPOINT`, `R37-INT8-COMPARAND` | `AC37-S60-DISP` | `dev/plans/0.8.37/slice-60/status.md`, `data/0.8.37/slice-60/` | **Non-blocking dispositions (no product code changed):** `experiments/tests/test_slice60_checkpoints.py` (7 tests) + `$0` offline receipts (`60A` `INCONCLUSIVE`, `60B-1` packaging `PASS` / quality `UNAVAILABLE`, `60B-2` primary `win_4` `INCONCLUSIVE` / diagnostic `win_2` `PASS`, `60C` `UNMET`, `60D` `UNAVAILABLE`) |
| 70 | `N37-QUAL` | `R37-QUAL-VERSION`, `R37-QUAL-TRACE`, `R37-QUAL-DESIGN`, `R37-QUAL-CUDA`, `R37-QUAL-REVIEW` | `AC37-QUAL-*` | `dev/plans/0.8.37/slice-70/{plan.md,alignment-table.md,cuda-review-closure.md}`, `design/cuda-version-support-review.md`, `dev/plans/0.8.39/scope.md` | Part A + Part B alignment audits, `scripts/agent-lint-md.sh`, `scripts/check-architecture-authority.py`, `scripts/check-design-lifecycle.py`, `scripts/check-traceability-contracts.py`, `scripts/check-agents-md-paths.py`, `scripts/check-release-state-views.sh`, `scripts/check-release-contract-truth.py`, `scripts/agent-verify.sh`, `AGENT_LONG=1` (`AC-021`/`AC-059b`/`AC-034a/b`) + local RTX 3090 CUDA `12.6` (`seq-440`), hosted cross-OS `CI` (`49263286768`) + `CodeQL` (`49263285301`), owner-ratified CUDA `13.0 -> 0.8.39` deferral (`seq-441`), dedicated independent adversarial reviews (`808b6b10`, `0ade03e9`) |

Exact native-artifact provenance and full-verifier receipts live in each
slice's status/qualification record; mechanical correctness tests do not claim
held-out answer-quality or unmeasured throughput improvements.

## 0.8.38 Need -> REQ -> AC -> Executed Verification Trace

| Slice | Need | Requirement | Acceptance | Design / Interface / ADR Owners | Verification targets |
| --- | --- | --- | --- | --- | --- |
| 10 | `N38-RO`, `N38-REP`, `N38-WAL` | `R38-QUAL-HYGIENE` | `AC38-HYGIENE` | `adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md`, `adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md`, `design/recovery.md`, `dev/plans/0.8.38/slice-10/plan.md` | Landed (`5ac088c66`): `cargo test -p fathomdb-engine --lib errors`, `durability_open_path`, `scripts/tests/test_{set_version,verify_release_gates,smoke_scripts}.sh`, `test_worktree_consolidator.py`, `test_tiering.py`, `check-traceability-contracts.py`, `check-design-lifecycle.py`, `check-architecture-authority.py`, `check-public-doc-truth.py`, `agent-lint*.sh` |
| 20 | `N38-RO` | `R38-RO-LOCK`, `R38-RO-ENGINE` | `AC38-RO-LOCK`, `AC38-RO-ENGINE` | `adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md`, `design/engine.md`, `design/bindings.md`, `design/errors.md`, `interfaces/contracts/open-config.md` | Landed (`2448e86a9`): `fathomdb-engine/tests/slice20_open_readonly_locking.rs` (multi-process dual-lockfile matrix, `AC-024b` byte-identity, exhaustive `require_writable()`, RO-dir `immutable=1` matrix, RO `VACUUM INTO`, cross-process visibility/cache coherence) |
| 30 | `N38-RO` | `R38-RO-PARITY` | `AC38-RO-PARITY` | `adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md`, `interfaces/{rust,rust-sdk,python,typescript,cli,mcp,mcp-tools}.md`, `scripts/governed-surface-pin.json` | Landed (`0e8f7187c`): cross-SDK `open_readonly` + `ReadOnly` (`49 -> 50`) parity (`check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`), live child-process CLI `doctor safe-export` -> `verify-export`, `fathomdb-mcp/tests/{readonly,probe_3b_readonly_coexistence}.rs` (`SC-10`/`SC-11`) |
| 40 | `N38-REP` | `R38-REP-BACKUP`, `R38-REP-LITESTREAM` | `AC38-REP-BACKUP`, `AC38-REP-LITESTREAM` | `adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md`, `design/engine.md`, `interfaces/contracts/{open-config,erasure-maintenance}.md`, `interfaces/{rust,rust-sdk,python,typescript,mcp}.md` | Landed (`bc402abd9`): `fathomdb-engine/tests/slice40_stage1_replication_gdpr.rs` (`Engine::backup` concurrent write + GDPR zero-canary proofs; `WalReplicationMode::ExternalLitestream` with `wal_autocheckpoint = 0`, Option 2 `NO_CKPT_ON_CLOSE = 0`, 50-cycle restart under `BEGIN DEFERRED`, `stat("-wal")` gauge, fail-closed `ExplicitMaintenance` + `TRUNCATE` handoff) |
| 50 | `N38-WAL` | `R38-WAL-BOUNDS` | `AC38-WAL-BOUNDS` | `adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md`, `design/engine.md` | Landed (`405695f97`): `fathomdb-engine/tests/slice50_coordinated_wal_checkpoints.rs` (`1k`–`10k` bulk-ingest + `drain()` steady-state `-wal` bounds within `AC-018`/`AC-017`, concurrent `open_readonly` non-blocking, `ExternalLitestream` suppression, `windows-wal-attribution`, 2-core `check-low-core-concurrency.sh`) |
| 55–57 | `N38-RO`, `N38-REP`, `N38-WAL` | `R38-QUAL-HYGIENE` | `AC38-HUNT-QUAL` | `dev/plans/0.8.38/plan.md`, `dev/plans/0.8.38/slice-{55,56,57}/plan.md` | Landed (`7123dcad3`, `5f3d2e58f`, `81f369fd2`): Slice `55` almost-escape-hunt (`13` defects fixed), Slice `56` ASan libFuzzer + `7,950` stateful proptest/hypothesis cases (`1` defect fixed), Slice `57` polyglot + MCP E2E/chaos/`4/4` KVM `dm-flakey`/`600 s` soak (`2` defects fixed) |
| 58, 58.5, 59 | `N38-RO`, `N38-REP`, `N38-WAL` | `R38-QUAL-HYGIENE` | `AC38-HUNT-QUAL` | `dev/plans/0.8.38/slice-{58,58b,59}/plan.md`, `dev/inspector/design/high-level-design.md` | Landed (`826e524f6`, `5904daea5`, `9f6b6c3ce`): Slice `58` `28/28` multi-reviewer & `0.8.35`–`0.8.37` audit remediations + `4/4` KVM mid-`INFLIGHT` proof (`seq-451`); Slice `58-b` Inspector `0.8.38` `open_readonly`/WAL parity (`91/91` `local-ci.sh`) + `bm25f` RO fix; Slice `59` full-surface post-remediation testing (`9` drifts fixed, `T59-1`–`T59-5` PASS) |
| 60 | `N38-RO`, `N38-REP`, `N38-WAL` | `R38-QUAL-HYGIENE` | `AC38-HUNT-QUAL` | `dev/plans/0.8.38/slice-60/plan.md`, `design/fathomdb-data-plane-architecture-v2.md`, `docs/{operations,compatibility,concepts,guides,reference}/` | Active qualification (`Slice 60`): public docs & internal authority sync, Axis-W `0.8.38` bump & version-pin audit, full `agent-verify.sh`, `AGENT_LONG=1`, release `perf_gates`, `local-dry-run.sh`, `mkdocs build --strict`, Tier 3 RTX 3090 CUDA + Tier 4 Jetson probe, 5-platform hosted `ci.yml` + `security-audit.yml` on `release/0.8.38`, pre-publish hold |
