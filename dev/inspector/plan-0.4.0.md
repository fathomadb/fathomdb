---
title: FathomDB Inspector 0.4.0 (0.8.40 parity & backlog expansion) plan
date: 2026-12-31
product: FathomDB Inspector
target_release: 0.4.0
desc: Approved five-slice execution plan bringing Inspector to full 0.8.40 parity and delivering feasible deferred roadmap capabilities
status: APPROVED
---

# FathomDB Inspector `0.4.0` (`0.8.40` Parity & Backlog Expansion) Plan

> **Branch & worktree:** `inspector/0.8.40-parity` at `/mnt/data/worktrees/fathomdb-0.8.40-inspector`, cut from `slice/0.8.40-s50` commit `2025a7b83` (which includes `0.8.40` Slices `10–40` + `W50-1..W50-5`). Rebase onto `dev/0.8.40` once Slice `50` merges.
> **Ceremony profile:** `Standard` (Inspector-only feature slices on frozen Schema `42`, plus one surgical compile-time read-only `integrity-check` feature split out of `fathomdb-engine/operator` matching `0.8.34`'s `logical-export-v2` precedent).

## 1. Locked Owner Decisions (`2026-12-31`)

1. **Target & version (`D-IS-01`):** Target FathomDB `0.8.40` (rebase onto `dev/0.8.40` after Slice `50` merges) and bump `fathomdb-inspector` from `0.3.0` to **`0.4.0`**.
2. **Cross-Encoder boundary (`D-IS-02`):** Keep CE strictly excluded from Inspector (`default-reranker` stays uncompiled; no `fathomdb-embedder` edits) until a separate embedder slice adds a sealed cache-only reranker loader.
3. **Read-only integrity checks (`D-IS-03`):** Split a surgical read-only `integrity-check = []` feature out of `fathomdb-engine/operator` (`operator = ["logical-export-v2", "integrity-check"]`), matching `0.8.34`'s `logical-export-v2` precedent so destructive/recovery symbols (`rebuild_*`, `excise_source`, `truncate_wal`, `recompute_mean`, `safe_export`) stay compiled out of `fathomdb-inspector`. Wrap `Engine::check_integrity` and bounded/resumable `Engine::check_data_plane_integrity` with Inspector `D-01` / scope redaction.

## 2. Five-Slice Execution Ladder

| Slice | Short Name | Scope |
| --- | --- | --- |
| **IS-10** | `SCALE-ADMISSION-AND-W50-CLOSEOUT` | Wire `parity-0840.mjs` into `.github/workflows/ci.yml` (`inspector-browser-smoke`), add `ActiveOnly` Schema `42` `database_export` (`logical-export/v2`) manifest round-trip coverage, clear stale `RM-05`/`RM-06`/`INSP-B10` *"writers must stop"* docs, and overhaul `lexical_admission` & `graph_admission` to SQL-aggregate/per-route memory bounds so `100k`-node / `1M`-bodyless-edge `0.8.40` stores no longer hit bogus `100k`-row `budget_exhausted` refusals while preserving every existing oversized-payload, alias-scratch, and `F06` refusal invariant. |
| **IS-20** | `0840-RETRIEVAL-AND-STAGED-LIFECYCLE` | Wire `CollapseOptions` (`ADR #107` / `1E` Pattern 3) + `GroupingDiagnostics` into `serving` (`search_frozen_with_ce_options`) & `lexical`; expose full `ReadView` (`include_superseded`, `include_inactive`, `include_out_of_window`, `valid_as_of`), `SearchFilter`, `GraphArmOptions`, `SnippetOptions`, and `hints` on `serving` (observing `ActiveOnly` `SoftFallback { branch: Vector }` live); distinguish `active_only`-retired vectors in `vectors()`; add lifecycle `state` filter (`active`/`pending`/`deleted`) to Browse, read-only **Actuation Receipts** view (`_fathomdb_actuation_receipts` + source refs, scope & `D-01` filtered), and paginated `recorded_derived` / `registered_dependency_to_dependents` in `associations` & `investigate`. |
| **IS-30** | `DIAGNOSTICS-DISTRIBUTIONS-AND-DEEP-VIEWS` | Split read-only `integrity-check` feature out of `fathomdb-engine/operator` and wire `Engine::check_integrity` + resumable `Engine::check_data_plane_integrity` into Inspector Health & Anomalies view under `D-01` / scope redaction (`RM-10`, `INSP-B09`); add bounded Data Summaries & Property Distributions view (`RM-03`, `RM-08`, `INSP-B07`) + property-predicate Browse filter; add side-by-side Binary-shortlist (`bin_blob`/`sq8_blob` Hamming) vs. Exact Float L2 comparison (`RM-01`, `INSP-B08`), optional zero-CDN 2D PCA vector projection SVG (`RM-11`), and inactive/historical stored FTS inspection (`RM-02`). |
| **IS-40** | `WORKSPACES-AND-FILTERED-EXPORT` | Add in-session query history, bookmarks, and explicit local Save/Load Investigation Workspace JSON files bound to DB identity & schema with live `D-01` / revision re-validation on restore (`RM-09`, `INSP-B05`); add bounded Filtered Subset & Query-Result Export (JSON / NDJSON / CSV) via supervisor atomic non-overwrite file sink with per-row `D-01` re-evaluation and fail-closed partial/cancel handling (`RM-09`, `INSP-B06`). |
| **IS-50** | `DOCS-VERSION-HARDENING-AND-QUAL` | Bump `fathomdb-inspector` to `0.4.0`, sync `dev/inspector/*`, `src/inspector/{README,package/README,tools/README}.md`, `docs/inspector/*`, `.github/workflows/ci.yml`, `local-ci.sh`, and `run-installed.sh`; rebase cleanly onto `dev/0.8.40`; run full `local-ci.sh`, `agent-lint-md.sh`, `agent-lint-docs.sh`, `check-version-pins.py`, and independent `2× pro` adversarial review. |

## 3. Slice IS-10 Scoped Spec & Blast-Radius Audit (FIX-1)

### 3.1 Owned Files

- `.github/workflows/ci.yml` (`inspector-browser-smoke` step & comment at `:1303`)
- `src/inspector/src/admission.rs` (single-pass SQL aggregate admission tick-budget helper, keeping the 30 s wall-clock deadline intact)
- `src/inspector/src/session.rs` (`admission_connection()` helper using the single-pass admission tick budget)
- `src/inspector/src/lexical.rs` (`lexical_admission`)
- `src/inspector/src/graph.rs` (`graph_admission`)
- `src/inspector/src/process.rs` (forward `vector_retention` from decoded `ManifestV2` in `database_export` JSON response)
- `src/inspector/tests/integration/parity_0840.rs` (`> 110k`-row scale-admission & `EXPLAIN QUERY PLAN` tests)
- `src/inspector/tests/worker.rs` (`ActiveOnly` `database_export` + `D-01` + `vectors_exported` + re-import round-trip integration test using `env!("CARGO_BIN_EXE_fathomdb-inspector")`)
- `src/inspector/tests/integration/lexical.rs` (oversized bodyless-edge `properties` `VALUE_CAP`, `search_index_v2_content.c3`, `limit = 1` oversized-edge/FTS/tampered-`search_index_edges` refusal, and single `15 MiB` body-bearing edge non-double-count tests)
- `src/inspector/tests/browser/parity-0840.mjs`
- `dev/inspector/ROADMAP.md`, `dev/inspector/BACKLOG.md`

### 3.2 Technical Design

1. **Admission progress-handler budget (`P1-2`, [`src/inspector/src/admission.rs`](../../src/inspector/src/admission.rs), [`src/inspector/src/session.rs`](../../src/inspector/src/session.rs)):**
   - Standard `ReadConnection` retains `admission.rs:57-63`'s `100_000`-tick (~100M VDBE opcode) and `30 s` wall-clock `progress_handler`.
   - For single-pass SQL aggregate admission (`graph_admission` / `lexical_admission`), open a dedicated read-only connection via `session.admission_connection()` with a raised `2_000_000`-tick (~2B VDBE opcode) cap while preserving the exact `30 s` wall-clock deadline (`Duration::from_secs(30)`) so legitimate single-pass SQL `MAX`/`SUM` scans over `100k`-node / `1M`-edge stores do not false-abort mid-scan.
   - Decode every SQL aggregate via a fail-closed `ValueRef` helper: `Null => Ok(0)`, `Integer(n) if n >= 0 => Ok(n as u64)`, `Real(_) | Integer(_) => Err("budget_exhausted")` (mapping SQLite float overflow to `budget_exhausted` rather than `"storage"`), other => `Err("storage")`. All Rust multiplications/additions use `checked_mul` / `checked_add` (`budget_exhausted` on overflow).

2. **Scale-safe single-pass `graph_admission` (`P1-2`, `P2-1`, `P2-2`, `P2-5`, [`src/inspector/src/graph.rs`](../../src/inspector/src/graph.rs)):**
   - Execute **strictly 4 single-pass SQL aggregate queries** (one per table: `canonical_nodes`, `canonical_edges`, `_fathomdb_artifact_revisions`, `_fathomdb_source_links`), wrapping every `MAX(...)`/`SUM(...)` in `COALESCE(..., 0)`:
     - `canonical_nodes` (single pass): `COUNT(*)`, `COALESCE(SUM(row_bytes), 0)`, `COALESCE(MAX(COALESCE(octet_length(body),0) + COALESCE(octet_length(properties),0)), 0)` (`node_max`), `COALESCE(MAX(CASE WHEN EXISTS(SELECT 1 FROM _fathomdb_artifact_revisions a WHERE a.scope=canonical_nodes.scope AND a.artifact_class='node' AND a.write_cursor=canonical_nodes.write_cursor AND a.artifact_role='canonical_source') THEN COALESCE(octet_length(body),0) ELSE 0 END), 0)` (`source_max`), and `COALESCE(MAX(meta_bytes), 0)` (`key_max`).
     - `canonical_edges` (single pass, no `WHERE body IS NOT NULL` filter so bodyless edges with oversized `properties` are still charged!): `COUNT(*)`, `COALESCE(SUM(row_bytes), 0)`, `COALESCE(MAX(COALESCE(octet_length(body),0) + COALESCE(octet_length(properties),0)), 0)` (`edge_max`), `COALESCE(MAX(meta_bytes), 0)`.
     - `_fathomdb_artifact_revisions` and `_fathomdb_source_links` (one pass each): `COUNT(*)`, `COALESCE(SUM(row_bytes), 0)`, `COALESCE(MAX(meta_bytes), 0)`.
   - Preserve the exact worst-case hydration formula using checked arithmetic: `charged = 32 MiB + node_max * 50 + edge_max * 50 + source_max * 100 + key_max * 1000 <= 64 MiB`.
   - Preserve exact JSON response keys and types (`rows`: u64, `scanned_bytes`: u64, `charged_bytes`: u64, `byte_cap`: `64*1024*1024`, `source_hydration_multiplicity`: 100, `target_body_multiplicity`: 50, `terminal_body_multiplicity`: 50, `whole_payload_preload`: false, `context`).
   - Preserves `graph.rs:177` (`source_large=true` -> `632 MiB`, `source_large=false` -> `232 MiB` > `64 MiB`) and `graph.rs:715` (`1 MiB * 50 + 32 MiB = 82 MiB > 64 MiB`). Verify via `EXPLAIN QUERY PLAN` test that `EXISTS(...)` seeks `_fathomdb_artifact_revisions` by `(scope, artifact_class, write_cursor)`.

3. **Scale-safe single-pass `lexical_admission` (`P1-1`, `P1-2`, `P2-1`, `P2-3`, `P2-5`, [`src/inspector/src/lexical.rs`](../../src/inspector/src/lexical.rs)):**
   - Execute **strictly 1 single-pass SQL aggregate per table** across all 6 tables (`canonical_nodes`, `canonical_edges`, `search_index_content` [cols `c0,c1,c2`], `search_index_edges_content` [cols `c0,c1,c2`], `search_index_v2_content` [cols `c0,c1,c2,c3`], `property_search_index_content` [cols `c0,c1,c2`]), with inner-subquery length factoring, `COALESCE(..., 0)`, and fail-closed `ValueRef` decoding:
     - **Per-value cap (`VALUE_CAP = 16 MiB`, all routes, all 6 tables incl. bodyless `canonical_edges.properties` and FTS `c2`/`c3`):** refuse `budget_exhausted` if any single column `MAX(COALESCE(octet_length(col), 0)) > 16 MiB` (preserves `lexical.rs:675`).
     - **Oversized-row mass cap (soundness for `serving`, tie boundaries, fallback sorts, & tampered FTS shadow tables — `P1-1`):** for `canonical_nodes`, `search_index_content`, and `property_search_index_content`, compute `SUM(CASE WHEN row_bytes > 65536 THEN row_bytes ELSE 0 END)` (`non_edge_oversized`). Refuse `budget_exhausted` if `non_edge_oversized > BYTE_CAP` (`64 MiB`) — blocks multi-MiB match floods even at `limit = 1` while adding `0 B` on `100k`-node / `1M`-edge normal stores. Residual `<= 64 KiB` engine tie-expansion or legacy fallback scans remain bounded by the `2 GiB` / `30 s` progress-handler & worker `RLIMIT_AS` confinement guards.
     - **Unbounded edge-FTS mass cap (`P1-1`, `P2-1`, `P2-2`):** fold `SUM(CASE WHEN body IS NOT NULL THEN (body + properties + kind + logical_id + source_id + 512) ELSE 0 END)` into the single `canonical_edges` aggregate query (`0 B` on bodyless-edge stores). When `search_index_edges_content` is non-empty (`edge_fts_rows > 0`, zero cost when empty), run one indexed `search_index_edges JOIN canonical_edges ON ce.write_cursor = sei.write_cursor` aggregate so tampered `search_index_edges` pointing at bodyless edges carrying large `properties` cannot bypass `edge_fts_bytes = edge_fts_canonical_bytes.max(joined_edge_bytes) + edge_fts_shadow_bytes <= BYTE_CAP` (`64 MiB`).
     - **Output-limit hydration bound (`Route::Body`, active `Route::Property`, `serving` — `P2-4`, `Nit-1`):** compute `effective_limit = if route == Body { limit.max(10) } else { limit }` (matching `SEARCH_RERANK_LIMIT = 10`), `non_edge_hydration = non_edge_relevant_bytes.min(non_edge_max_row * effective_limit)`, and check `non_edge_hydration.max(non_edge_oversized) + edge_fts_bytes <= BYTE_CAP` (`64 MiB`) — zero 3× double-counting so a single `15 MiB` body-bearing edge at `limit = 1` and `lexical_large_payloads` (`10.5 MiB` at `limit = 10`) succeed cleanly while `installed.mjs:72` (`F06` `scale-large` at `limit = 100`) refuses with `budget_exhausted`.
     - **`Route::Bm25f`:** `bm25f_search` has no native `LIMIT`; check `search_index_v2_content` total `SUM(row_bytes) <= BYTE_CAP` (`64 MiB`).
     - **Relaxed historical `Route::Property` (`include_inactive || include_superseded`, `P2-3`, `P2-5`):** check `alias_count < ROW_CAP`, `prop_fts_rows + node_rows * (1 + alias_count) < ROW_CAP`, and `prop_fts_bytes + node_bytes * (1 + alias_count) + node_rows * alias_name_bytes <= BYTE_CAP` using `COALESCE(SUM(octet_length(name)), 0)` (preserves `lexical.rs:220`: 24 aliases × ~3 MiB ≈ `72 MiB > 64 MiB`).
   - Preserve exact JSON response keys and types (`context`, `scope`, `strategy`, `charged_rows`: u64, `charged_bytes`: String, `row_cap`: `ROW_CAP`, `byte_cap`: `BYTE_CAP`, `per_value_byte_cap`: `VALUE_CAP`, `whole_payload_preload`: false).

4. **`W50-5` closeout & stale doc fixes (`P2-4`, `Nit-1`):**
   - Add `src/inspector/tests/browser/parity-0840.mjs` to `inspector-browser-smoke` in `.github/workflows/ci.yml` and update the stale comment at `:1303` (validate with `actionlint`).
   - Forward `"vector_retention": manifest.embedder_identity.as_ref().map(|id| id.vector_retention.as_str())` in `OwnedWorker::database_export` (`src/inspector/src/process.rs`).
   - Add an `ActiveOnly` Schema `42` `database_export` (`logical-export/v2`) test in `src/inspector/tests/worker.rs` (using `env!("CARGO_BIN_EXE_fathomdb-inspector")`) separately verifying: (a) `D-01` guards in `prepare_database_export` (`include_audit` refused without `--show-erased`, queued-erasure refusal), (b) decoded `manifest.json` AND `database_export` reply both record `"vector_retention": "active_only"` (and `vectors_exported > 0` / `== 0`) for `include_vectors: true` and `false`, and (c) offline `import_logical_archive_v2` round-trip reopens in Inspector with `catalog().database.vector_retention == "active_only"`.
   - Update stale `RM-05`/`RM-06` in `dev/inspector/ROADMAP.md` and `INSP-B10` in `dev/inspector/BACKLOG.md` to accurately reflect `0.8.38`'s shipped `Engine::open_readonly` live-writer/nonempty-WAL coexistence (matching `docs/inspector/ROADMAP.md`).

### 3.3 Acceptance Criteria (IS-10)

- **AC-IS10-01:** On a real Schema `42` DB with `> 110,000` total rows across `canonical_nodes`, bodyless `canonical_edges`, `_fathomdb_artifact_revisions`, `_fathomdb_source_links`, and FTS tables (normal ~200 B bodies), `lexical` (`Route::Body`), `graph_serving`, and (when `cached-cpu`) `serving` succeed with `status: "complete"` instead of `budget_exhausted`; `EXPLAIN QUERY PLAN` confirms `_fathomdb_artifact_revisions` uses an index seek in `graph_admission`.
- **AC-IS10-02:** All existing memory-safety refusal tests remain 100% GREEN untouched (`lexical_admission_charges_inline_properties_on_nodes_and_edges`, `native_resource_admission_accounts_for_historical_property_alias_expansion`, `native_graph_admission_refuses_repeated_large_source_and_large_target_before_hydration`, `native_graph_admission_charges_inline_properties_on_nodes_and_edges`, `installed.mjs` F06 `serving` `limit=100`, `tests/worker.rs:422`), **plus** new regression tests prove (a) oversized `properties` on a bodyless edge still trips `VALUE_CAP`, and (b) `limit = 1` with `> 64 MiB` of oversized edges/FTS shadow rows still returns `budget_exhausted`.
- **AC-IS10-03:** `database_export` on a Schema `42` `ActiveOnly` fixture honors `D-01` guards, emits `"vector_retention": "active_only"` in both the decoded `manifest.json` and `database_export` response (for `include_vectors: true` and `false`), and round-trips through `import_logical_archive_v2` to reopen with `"active_only"`.
- **AC-IS10-04:** `.github/workflows/ci.yml` runs `parity-0840.mjs` in `inspector-browser-smoke` and passes `actionlint`; `dev/inspector/{ROADMAP,BACKLOG}.md` pass `./scripts/agent-lint-md.sh`.

## 4. Explicitly Excluded (Blocked or Out-of-Boundary)

- Cross-Encoder Reranker / Best-Window CE (`D-IS-02`: no sealed cache-only loader in `fathomdb-embedder`).
- Multi-window vectors (`RM-12` / `S9-010`: Engine enforces single head window `0`).
- Session-wide frozen forensic snapshot pinning across active writers (would starve WAL checkpointing).
- Cross-platform builds & extra OS packages (`INSP-B10`: macOS/Windows/aarch64 require separate OS confinement & signing matrix).
- Older-schema read adapters (`RM-04`: `< 42` unsupported; `<= 40` used removed `sqlite-vec`).
- In-place write/admin/repair controls & remote multi-user server.
