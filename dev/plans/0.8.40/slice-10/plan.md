---
title: FathomDB 0.8.40 — Slice 10 Plan (BASELINE-HYGIENE-ADRS-AND-SCHEMA-42)
status: APPROVED
target_release: 0.8.40
slice: 10
ceremony_profile: Full
date: 2026-12-30
base_commit: 132a9b3a0
---

# Slice 10 Plan — `BASELINE-HYGIENE-ADRS-AND-SCHEMA-42`

> **Authority:** Master plan [`dev/plans/0.8.40/plan.md`](../plan.md), Gate 1 owner rulings [`dev/plans/0.8.40/prework/gate-1-rulings.md`](../prework/gate-1-rulings.md) (`seq-460`), and Gate 1 adversarial review [`dev/plans/0.8.40/prework/review-gate-1.md`](../prework/review-gate-1.md).
> **Ceremony Profile:** `Full` (Schema `41 -> 42` additive migration, `erasure.rs` / `erasure_queue.rs` / `inspector/src/graph.rs` index-seek rewrites, golden Schema `41` upgrade fixture, ADRs `#116–#118`).
> **Worktree & Commit Strategy:** Isolated linked worktree `/mnt/data/worktrees/fathomdb-0.8.40-s10` (branch `slice/0.8.40-s10` cut off `dev/0.8.40`). Land as **3 clean, reviewable commits** (`W10-1`, `W10-2`, `W10-3`) so every commit stays green and auditable.

---

## 1. Objectives & Strict Ordering (`dev/` File-Count Guard First)

`git ls-files dev/ | wc -l` is currently **`747 / 750`** (`scripts/check-dev-hygiene.sh` `MAX_TRACKED_FILES=750`, advisory warning ceiling). Adding `slice-10/plan.md` (`748`) and `slice-10/review.md` (`749`) leaves `1` file of headroom. Therefore **`W10-1` MUST prune verified zero-reference historical intermediates in `dev/plans/0.8.34..0.8.39` FIRST** (bringing `dev/` to `<= 620` files) before `W10-2` creates ADRs `#116–#118` and before `W10-3` creates `dev/fixtures/golden-0.8.39-schema41.sqlite`.

### Non-Negotiable Holds & Invariants

- **`$0.00` paid API spend**; **zero new Cargo/Python/npm crates (`S1-P4`)**; **CUDA `12.6` unchanged**.
- **`1G` Public OSS / MkDocs overhaul postponed to `0.8.41`** (public `docs/` edits strictly limited to live `0.8.39` factual/API-contradiction fixes in `W10-1`).
- **Publication hold preserved:** `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, and `dev/platform-capabilities.json` stays at `0.8.39`. Remove `"public_docs_target_release"` from `dev/plans/release-state-0.8.40.json` until Slice `70` so `scripts/check-public-doc-truth.py` cleanly evaluates against the published `0.8.39` / Schema `41` state during development (`P1-4`).
- **Zero DB mocking; zero `--no-verify`; zero `INSERT…SELECT` data migrations; zero table rebuilds.**
- **Historical immutability (`S2-P07`):** Never touch `CHANGELOG.md`, `docs/release-notes/*`, `docs/inspector/releases/*`, `docs/benchmarks/index.md`, `dev/steward/steward-ledger.jsonl` (hand-edits), `dev/todos-and-considerations-ledger*`, `dev/experiments-ledger.md`, `dev/perf-history/*`, `dev/plans/release-state-0.8.*.json` (historical), `dev/plans/runs/STATUS-0.8.*.md` (historical), or `dev/plans/0.8.33/CLOSEOUT.md`.

---

## 2. Work Breakdown (3 Atomic Commits)

### Commit `W10-1`: Baseline Hygiene, `dev/` Pruning, CI/Workflow Pins, `0.8.39` Doc-Lag Sync & `0.8.40` REQs/ACs

1. **`dev/` Intermediate Pruning (`S2-P02`, FIRST):**
   - Prune verified zero-reference intermediate files under `dev/plans/0.8.34..0.8.39` (per `dev/plans/README.md` retention policy; recoverable from `v0.8.34..v0.8.39` git tags), reducing `git ls-files dev/ | wc -l` from `749` to **`<= 620`** (`>= 130` files headroom below `750`).
   - **Mandatory verification before every `git rm`:** Grep the entire repository (`rg -F <basename-or-path>`) to confirm zero references in `scripts/`, `tests/`, `src/`, `docs/`, `dev/adr/`, `dev/design/`, `dev/interfaces/`, `dev/agent-memory/`, `dev/plans/release-state-*.json`, `dev/plans/runs/STATUS-*.md`, or surviving `dev/plans/` files.
   - **Strict Protected Allowlist (NEVER delete):**
     - All `plan.md`, `scope.md`, `CLOSEOUT.md`, `release-state-0.8.*.json`, `runs/STATUS-0.8.*.md`
     - `dev/plans/0.8.36/slice-55/qualification/*`
     - `dev/plans/0.8.37/gate-2/manifests/{acceptance,baseline,campaign,inputs}.json`
     - `dev/plans/0.8.37/slice-40/40b-{continuation-lock,policy-review,binding-byte-ledger}.md`
     - `dev/plans/0.8.37/slice-60/{60c-manifest.json,status.md}`
     - `dev/plans/0.8.37/slice-70/{alignment-table,cuda-review-closure,status}.md`
     - `dev/plans/0.8.37/research/cpu-audit.md`
     - `dev/plans/0.8.38/prework/slice-{4,9-triage}.md` (pinned by `scripts/tests/test_prework_fanout_workflow.py:151,180`)
     - `dev/plans/0.8.38/research/spike-{a,b}*.md`
     - `dev/plans/0.8.38/slice-{10/security-audit-triage,58/{plan,status,carbon-review}}.md`
     - `dev/plans/0.8.39/{prework/gate-1-rulings,remediation-backlog-0.8.35-0.8.38,retro-notes}.md` and `dev/plans/0.8.39/research/*`
     - All `dev/plans/0.8.40/**` files
   - Confirm `scripts/check-dev-hygiene.sh`, `scripts/agent-lint-md.sh`, and `pytest scripts/tests/test_prework_fanout_workflow.py` pass cleanly after pruning.
   - *(Note: `S2-P01` untracked local files in `/home/coreyt/projects/fathomdb` are outside `dev/0.8.40` and explicitly untouched by workers.)*

2. **CI, Workflow & Gate Pin Hygiene (`S1-P2`, `S1-P3`, `S7-01`, `S7-02`, `S7-04`):**
   - `S1-P2`: Pin `mkdocs==1.6.1` via `-r tools/docs/requirements.txt` in:
     - `.github/workflows/docs-pages.yml:103` (`python3 -m pip install --disable-pip-version-check -r tools/docs/requirements.txt`)
     - `.github/workflows/jetson-tegra-cuda-evidence.yml:443` (`python3 -m pip install --disable-pip-version-check -r tools/docs/requirements.txt`)
     - `.github/workflows/ci.yml:2464` (`uv pip install --system -r tools/docs/requirements.txt`, preserving `uv pip install --system`)
   - `S1-P3`: Unify the 7 drifted `actions/download-artifact` pins (`d3f86a106a0bac45b974a628896c90dbdf5c8093 # v4.3.0`) in `.github/workflows/release.yml` (`:374, 1013, 1018, 1023, 1157, 1161, 1165`) to `actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c # v8.0.1` (matching `:1736-2281` and all other workflows).
   - `S7-01`: Wire `scripts/check-board-currency.sh --tip HEAD` into `scripts/agent-lint-md.sh` guarded on non-shallow repositories (`[ "$(git rev-parse --is-shallow-repository 2>/dev/null || echo true)" = "false" ]`).
   - `S7-02`: Update `scripts/release/check-version-pins.py` (`collect_target_files`) to include `src/inspector/package/README.md` and `src/inspector/tools/README.md`, and add targeted active-prose pin patterns matching backticked ``FathomDB `(<ver>)` `` (covering the newly added Inspector READMEs), `FathomDB **(<ver>)**`, `under (<ver>)`, and `from (<ver>) qualification` — explicitly **NOT** adding `0.8.36–<ver>` (which is truthful historical Schema `41` prose in `docs/compatibility/index.md:152` and `docs/operations/postgres-exit-and-combine.md:4` once `0.8.40` ships Schema `42`). Add unit tests in `scripts/tests/test_check_version_pins.py`.
   - `S7-04`: Add `experiments/**` and `tests/experiments/**` routing to `.github/workflows/ci.yml` `paths-filter` so PRs touching experiment harnesses trigger `verify-python` (updating `scripts/tests/test_ci_proportional_routing.py` to cover the new routing).
   - Validate all edited workflows with `actionlint` and existing workflow/pin contract tests.

3. **`0.8.39` Baseline Doc-Lag Sync & `0.8.40` REQs/ACs (`S2-P03..P06`, `S3-P01..P07`, `S4-P2`, `P-S6-01..P-S6-03`):**
   - **Live end-user API reference fixes (`P-S6-01`):**
     - `docs/reference/python-api.md` & `docs/reference/typescript-api.md`: fix the 5 live `0.8.39` contradictions (`graph.neighbors` -> `GraphNeighborsPageV1` with `view`/`limit`/`cursor`; `SearchExpandResult` `complete` + `truncation_reason`/`truncationReason`; `CounterSnapshot` `errors_by_code`/`errorsByCode`; optional `drain(timeoutMs?)` in TS; `F3` `in`/`and`/`or` on `SearchFilter.property_predicates`/`propertyPredicates`).
     - `docs/operations/erasure.md:206` & `docs/compatibility/index.md:152`: update `0.8.36–0.8.38` -> `0.8.36–0.8.39`.
   - **Program, roadmap, quality & harness docs (`S2-P03`, `S2-P05`, `S3-P02`, `P-S6-02`):**
     - `ROADMAP.md`, `dev/ROADMAP.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, `dev/plans/README.md`, `dev/plans/0.9.0/backlog.md`, `dev/plans/0.8.33/rolled-forward-public-oss-scope.md`: record `v0.8.39` published (`2026-12-26`, `15f0e9fdd`), slot `0.8.40` strictly to Workstreams A & B (CUDA `12.6` unchanged), and move `1G` to `0.8.41` / defer `1D`.
     - `dev/notes/production-readiness/PATH-TO-PRODUCTION-CHECKLIST.md`, `dev/notes/parked-decisions-2026-12-17.md`, `dev/notes/fathomdb-quality-testing-roadmap.md` (fix spacing typos, record `0.8.34..0.8.39` milestones & `0.8.40` mapping).
     - `.claude/commands/decisions.md`: replace retired `0.8.20` state & deleted `0.8.x-STEWARD-HANDOFF.md` with `python3 scripts/release-current.py`, `AGENTS.md §7`, and `RELEASE-AND-SLICE-PLANNING-TEMPLATE.md`.
   - **Internal architecture, authority & interface baseline sync (`S2-P04`, `S4-P2`, `P-S6-03`):**
     - Sync to live `v0.8.39` counts (`66` ops / `110` allowlist / `50` errors / `78` facade types / `23` CLI doctor verbs / `ADR #110–#115`): `dev/design/fathomdb-data-plane-architecture-v2.md`, `dev/design/current-owner-authority.json`, `dev/design/document-lifecycle.json`, `dev/design/{bindings,retrieval,recovery,errors,migrations,rust-vec-path-a-design,engine,cross-cutting-change-checklist}.md`, `dev/interfaces/{README,cli}.md`, and `dev/inspector/{README,needs,requirements,acceptance,ROADMAP,design/high-level-design}.md`.
   - **`0.8.39` baseline + `0.8.40` Needs / Requirements / Acceptance / Traceability / Test Plan (`S3-P01`, `S3-P03..P07`):**
     - Sync `dev/{needs,requirements,acceptance,traceability,test-plan}.md` to published `v0.8.39`, fix stale `vec0`-era scale annotations (`dev/acceptance.md:1202,1357`, `dev/test-plan.md:145-189`) without weakening 10k binding thresholds, and add `0.8.40` sections (`N40-*`, `R40-*`, `AC40-*`, traceability links to existing `NEED-###` preserving `NEED-###[a-z]?` grammar enforced by `scripts/check-traceability-contracts.py`).
   - **Live online security preflight (`S1-P1`):** Coordinator verifies `.github/workflows/security-audit.yml` `workflow_dispatch` on `main` GREEN + live Dependabot alerts confirming `0` shipped advisories.
   - Verify `python3 scripts/check-public-doc-truth.py` exits `0` (with `"public_docs_target_release"` removed from `dev/plans/release-state-0.8.40.json` until Slice `70`).

---

### Commit `W10-2`: Ratified ADRs `#116`, `#117`, `#118` & Authority Index Updates

Create three accepted ADRs (next sequential IDs after `#115` in `dev/adr/ADR-0.6.0-decision-index.md`), update `dev/adr/ADR-0.6.0-decision-index.md`, `dev/design/current-owner-authority.json`, `dev/design/document-lifecycle.json`, and linked design/interface owner docs:

1. **`ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md` (`#116`, amends `#105` `ADR-0.8.36`):**
   - P0 `packed_vector/grouped.rs` fixes (`L238` active/lifecycle filter before `observed += 1`; `L200` exact-`100k` off-by-one).
   - Default-on `P3` unchanged-body vector reuse with all 5 mandatory edge guards (`mean_vec IS NULL` fallback/accumulator, `old.kind == new.kind` + 4-table commit check, read-before-`P2`-delete ordering, synchronous `_fathomdb_projection_terminal = 'up_to_date'`, preserved `lifecycle` + `active_head_count`).
   - Opt-in `P2` `VectorRetentionMode::{AllRevisions, ActiveOnly}` persisted in `_fathomdb_embedder_profiles.vector_retention` (default `'all_revisions'`, included in `declaration_digest`), inline superseded slot retirement + `PRAGMA secure_delete = ON` zeroing, `projection_worker.rs:1248-1258` supersession-before-drain guard, lifted-cap `compact_dead_chunks_on_conn` + `CompactReport` compacted-chunk count, `SoftFallback { branch: Vector }` on `include_superseded = true`, active-only streaming `projection_rebuild`, `logical-export/v2` `vector_retention` round-trip, `doctor` parity, and auditing all `INSERT OR REPLACE INTO _fathomdb_embedder_profiles` call sites in Slice `20` so `'active_only'` is never silently clobbered.
   - `P1` `active_head_count` zone map + partial index `WHERE active_head_count > 0` across all 5 `packed_vector` mutation paths + `validate_active_mask_popcount` + `verify_single_chunk_on_conn`.
   - Per-chunk batched `backfill_node_vector_attrs`.
   - Binding Gate 1 Ruling #2 documentation clarity mandate (settings->behavior tables in Slice `50` interfaces & Slice `70` public `docs/`).
   - Preserves Path A `Bin1F32` default, physical erasure invariants (zero erasure redesign), and Path B ANN post-`1.0` park.

2. **`ADR-0.8.40-high-scale-graph-readiness-and-ops.md` (`#117`, amends `#113` `ADR-0.8.39` & `#105`):**
   - `UNION ALL` + `CROSS JOIN ... INDEXED BY` on `graph_neighbors` (`d2..3`) and `search_expand`; bounded iterative Rust BFS eliminating the `10.1 s` `WITH RECURSIVE` `130k`-superhub queue explosion while preserving `cte_cap = 2500` truthful truncation semantics.
   - Schema `42` covering active edge indexes (`canonical_edges_scope_from_active_idx(scope, from_id, kind, to_id)` / `canonical_edges_scope_to_active_idx(scope, to_id, kind, from_id)` `WHERE superseded_at IS NULL`) + `graph.expand` keyset pushdown + `prepare_cached` eliminating the `10k` work-unit cliff on `25k+` hubs.
   - Dropping redundant non-partial `canonical_edges_scope_{from,to}_id_idx` (`-26.4 MiB` net vs. Schema `41`) coupled with rewriting all 4 unfiltered `canonical_edges` endpoint query sites (`erasure.rs:1074,1131,1309`, `erasure_queue.rs:535-556`) AND `src/inspector/src/graph.rs:555-558` into partial-index seeks (verified pre- and post-`ANALYZE`).
   - Bounded `search(use_graph_arm=true)` per-arm `LIMIT 64/256` + `INDEXED BY` + `prepare_cached`, **explicitly recording the determinism contract note** (per-arm `LIMIT` selects in `(scope, from_id/to_id, kind, to_id/from_id)` index order before outer `ORDER BY write_cursor + 0` rather than scanning all 50k edges for global earliest `write_cursor`).
   - Schema `42` partial `canonical_edges WHERE body IS NOT NULL` indexes (`+8 KiB`) + `pending_edge_projection_probe` `CROSS JOIN`.
   - Adding streaming/bounded `registered_provenance_integrity` to `doctor data-plane-integrity` + `Engine::check_integrity(full=true)` FIRST, then gating hot-path `status()` skips via `_fathomdb_scope_visibility_watermarks` (`destructive_generation` + `add_generation` + `state_nonce` + trusted engine-write delta, `~340–390 ms` vs. `1,136 ms`), recording Gate 1 Ruling #4's mandatory happy-path/failure-mode unit & E2E reliability/perf test matrix.
   - Streaming `Engine::check_integrity`, streaming + batched-terminal `projection_rebuild`, and per-active-slot work-unit accounting in `data_plane_integrity/streaming.rs:2704`.

3. **`ADR-0.8.40-1e-staged-parent-chunk-cutover.md` (`#118`, Pattern 3 completion):**
   - P0 fix for `dependency_closure::vector_arm_requires_fallback` (active-read check restricted to live eligible derived owners so superseding 1 parent never disables dense search scope-wide, zero retired-v1 leakage).
   - Cached parent body hash (`load_cached_source_body_hash`), hoisted source lookup, batched `apply_soft_effects` (`EraseTargets::Many`), and 9-query `json_each` `soft_proof`.
   - Option B2 `ActuationOperationV1::ActivateStagedSource` (`O(1)`-op atomic cutover, `+0` top-level governed ops, unbounded chunks, zero `_fathomdb_actuation_receipts` rebuild): strict `Pending`-only `write_commit.rs:783` relaxation, revision-scoped `logical_id`, optional `require_embedded: bool` guard, single-tx parent-before-child activation + batched `lifecycle_blob (1->0)` & `active_head_count` updates + `v1` soft-closure retirement + parent-only `affected_revision_ids` receipt + `erase_source` redaction parity + widened `apply_soft_effects` `state IN ('active','pending')` abandoned-staging GC.
   - Tuned `collapse/hydrate.rs` `TextLedger` (`128× -> 8–12×`, drop duplicate evidence charge, deduplicate `source_body` by `source_revision_id`) + aligned `fathomdb-py`/`fathomdb-napi` `grouped_output.rs:130` (`2,048 B`/key) + opt-in/bounded `properties` readback on `fathomdb-mcp` (`Hit`/`RecordOut`/`Target`).
   - Preserves `1A` caller-owned chunking and keeps Pattern 5 stand-off byte-span tables parked for `1.x`.

---

### Commit `W10-3`: Additive Schema `41 -> 42` Migration (`S42-SCALE-RETENTION`), 5-Site Edge-Index Rewrites, Atomic `declaration_digest` Sync & Golden Schema `41` Fixture

#### 2.3.1 `fathomdb-schema` (`SCHEMA_VERSION = 42`, Zero Table Rebuilds, Zero `INSERT…SELECT`)

- Keep `STEP_41_SQL`, `PATH_A_VECTOR_TABLES_SQL`, and `STEP_41_METADATA` **100% immutable** (preserving `37..40 -> 41 -> 42` checksums).
- Bump `pub const SCHEMA_VERSION: u32 = 42;` in `src/rust/crates/fathomdb-schema/src/lib.rs:22`.
- Define `STEP_42_ID = "S42-SCALE-RETENTION"`, `STEP_42_RUST_TAG = "engine-s42-v1"`, `STEP_42_METADATA` (`from_version: 41, to_version: 42, tier: MigrationTier::TierB, needs_projection_rebuild: false`, computed SHA-256), and `STEP_42_SQL` (with `-- MIGRATION-ACCRETION-EXEMPTION: ...`):

  ```sql
  -- MIGRATION-ACCRETION-EXEMPTION: Schema 42 (S42-SCALE-RETENTION) adds additive vector_retention and active_head_count columns, partial body/active_head indexes, replaces active canonical_edges indexes with covering (from,kind,to)/(to,kind,from) variants, and drops redundant non-partial scope_{from,to}_id_idx per ADR #116 and ADR #117 (zero table rebuilds, zero INSERT...SELECT).
  ALTER TABLE _fathomdb_embedder_profiles ADD COLUMN vector_retention TEXT NOT NULL DEFAULT 'all_revisions' CHECK(vector_retention IN ('all_revisions', 'active_only'));
  ALTER TABLE _fathomdb_vector_chunks ADD COLUMN active_head_count INTEGER NOT NULL DEFAULT 0 CHECK(active_head_count >= 0);
  CREATE INDEX IF NOT EXISTS _fathomdb_vector_chunks_active_head_idx ON _fathomdb_vector_chunks(scope, kind, source_type) WHERE active_head_count > 0;
  CREATE INDEX IF NOT EXISTS canonical_edges_scope_cursor_body_idx ON canonical_edges(scope, write_cursor) WHERE body IS NOT NULL;
  CREATE INDEX IF NOT EXISTS canonical_edges_scope_tinvalid_body_idx ON canonical_edges(scope, t_invalid) WHERE body IS NOT NULL AND t_invalid IS NOT NULL;
  CREATE INDEX IF NOT EXISTS canonical_edges_write_cursor_body_idx ON canonical_edges(write_cursor) WHERE body IS NOT NULL;
  DROP INDEX IF EXISTS canonical_edges_scope_from_active_idx;
  DROP INDEX IF EXISTS canonical_edges_scope_to_active_idx;
  CREATE INDEX canonical_edges_scope_from_active_idx ON canonical_edges(scope, from_id, kind, to_id) WHERE superseded_at IS NULL;
  CREATE INDEX canonical_edges_scope_to_active_idx ON canonical_edges(scope, to_id, kind, from_id) WHERE superseded_at IS NULL;
  DROP INDEX IF EXISTS canonical_edges_scope_from_id_idx;
  DROP INDEX IF EXISTS canonical_edges_scope_to_id_idx;
  ```

- Export `STEP_42_ID`, `STEP_42_RUST_TAG`, `STEP_42_SQL`, `STEP_42_METADATA` from `fathomdb-schema` and append step `42` to `UPGRADE_STEPS` and `MIGRATIONS`. `TABLE_MANIFEST` remains `40` tables.
- *Scope boundary note (verified safe in Slice `10` review):* `W10-3` adds the `active_head_count` column (`DEFAULT 0`), partial index, and `41 -> 42` backfill (`apply_42_pre_stamp` + `verify_42_post`); live `active_head_count` updates across all 5 `packed_vector` write paths and switching search scans to `WHERE active_head_count > 0` land together in Slice `20` (all queries remain on `live_count > 0` during Slice `10`).

#### 2.3.2 All 5 `canonical_edges` Endpoint / Dropped-Index Rewrites (BEFORE Dropping Redundant Indexes)

1. **`src/rust/crates/fathomdb-engine/src/erasure.rs:1074`** (`touching` check when node absent): rewrite to 4-arm `EXISTS(... UNION ALL ...)` with `INDEXED BY` (`canonical_edges_scope_{from,to}_{active,sup_kind}_idx`) covering `(from_id=?2, IS NULL)`, `(from_id=?2, IS NOT NULL)`, `(to_id=?2, IS NULL)`, `(to_id=?2, IS NOT NULL)`.
2. **`src/rust/crates/fathomdb-engine/src/erasure.rs:1131`** (`edge_cursors` collection): rewrite to 4-arm disjoint `UNION ALL` with `INDEXED BY` across `(from_id=?2, IS NULL)`, `(from_id=?2, IS NOT NULL)`, `(to_id=?2 AND from_id!=?2, IS NULL)`, `(to_id=?2 AND from_id!=?2, IS NOT NULL)`.
3. **`src/rust/crates/fathomdb-engine/src/erasure.rs:1309`** (`DELETE FROM canonical_edges`): per `review-gate-1.md` Caution #2 (SQLite forbids `DELETE ... UNION ALL`), execute **4 targeted `DELETE` statements** inside the existing transaction (`from_id=?2 AND superseded_at IS NULL`, `from_id=?2 AND superseded_at IS NOT NULL`, `to_id=?2 AND from_id!=?2 AND superseded_at IS NULL`, `to_id=?2 AND from_id!=?2 AND superseded_at IS NOT NULL`), verified by pre- AND post-`ANALYZE` EQP non-scan tests.
4. **`src/rust/crates/fathomdb-engine/src/erasure_queue.rs:535-556`** (`DeletedLogicalAllAtCut` `canonical_edges` branch, `P1-2`): rewrite `SELECT write_cursor FROM canonical_edges WHERE scope=?1 AND (from_id=?2 OR to_id=?2)` to the exact same 4-arm disjoint `UNION ALL` with `INDEXED BY` (`from_id!=?2` on the `to_id` arms), covered by the pre-/post-`ANALYZE` EQP non-scan test.
5. **`src/inspector/src/graph.rs:555-558`** (`no_show_inactive == false && resolved_cursor.is_none()`, `P1-1`): rewrite dynamic `INDEXED BY canonical_edges_scope_{column}_idx` (which resolved to the dropped `canonical_edges_scope_{from,to}_id_idx`!) to a 2-arm `UNION ALL` over `active_idx` (`superseded_at IS NULL`) and `sup_idx` (`superseded_at IS NOT NULL`), mirroring `graph.rs:514-531`, with a real-DB Inspector regression test covering `no_show_inactive = false` + `resolved_cursor = None`.

#### 2.3.3 `fathomdb-engine`: Atomic `declaration_digest` Sync (`review-gate-1.md` Caution #1)

- In `src/rust/crates/fathomdb-engine/src/projection_generation.rs:declaration_digest()`: when `schema_version >= 42`, read `vector_retention` from `_fathomdb_embedder_profiles WHERE profile='default'` and feed it via `put_scalar(&mut bytes, &vector_retention)` (leaves `< 42` digests untouched).
- Add `pub(crate) fn rehash_serving_declaration_for_schema_42(connection: &Connection) -> Result<(), EngineError>` in `projection_generation.rs` (mirroring `rehash_serving_declaration_for_schema_38`), wired directly into `apply_42_post_stamp` in `migration_runner.rs` **in the exact same commit `W10-3`**.
- Update `recompute_serving_declaration_digest` in `src/rust/crates/fathomdb-engine/tests/slice53_rich_upgrade_paths.rs:192` for `schema_version >= 42`.

#### 2.3.4 `fathomdb-engine`: `migration_runner.rs` Step 42 & `logical_export_v2.rs`

- Add `STEP_42_METADATA` entry to `ENGINE_STEPS` in `src/rust/crates/fathomdb-engine/src/migration_runner.rs`:
  - `apply_42_pre_stamp`: wrapped in `MigrationVisibilityCoalesceGuard`, iterates `_fathomdb_vector_chunks(chunk_id, row_count, active_mask, lifecycle_blob)`, strictly validates blob invariants matching `packed_vector/mod.rs:556-567,781-784` (`row_count >= 0`, `active_mask.len() == row_count.div_ceil(8)`, zero trailing padding bits in `active_mask`, `lifecycle_blob.len() == row_count`, and `(lc & !3) == 0` — fail-closed on corruption), computes exact `active_head_count` (`(active_mask[slot >> 3] >> (slot & 7)) & 1 == 1 && lifecycle_blob[slot] == 0`), and updates `active_head_count` on every chunk.
  - `apply_42_post_stamp`: calls `projection_generation::rehash_serving_declaration_for_schema_42(conn)`.
  - `verify_42_post` (`P1-3`): because `migration_runner.rs:2077-2078` invokes only `chain.last().verify_post`, **`verify_42_post(conn)` MUST invoke shared Path A post-verification (`verify_41_post` / `verify_path_a_post(conn, 42)`) FIRST** so chained `37..40 -> 41 -> 42` upgrades never skip `vec0` drop checks, `sqlite_master` audit, trigger checks, 4-way vector bijection, or `PackedVectorStore::verify_integrity`! Then assert: `_fathomdb_embedder_profiles.vector_retention` exists & all rows are in `('all_revisions', 'active_only')`; `_fathomdb_vector_chunks.active_head_count` exists & equals exact validated popcount on every chunk (with the same strict `active_mask`/`lifecycle_blob` validation); `_fathomdb_vector_chunks_active_head_idx` exists; all 3 partial `canonical_edges WHERE body IS NOT NULL` indexes exist; `canonical_edges_scope_{from,to}_active_idx` SQL includes the covering 4th column (`to_id`/`from_id`); `canonical_edges_scope_{from,to}_id_idx` do NOT exist; and any serving projection generation's `declaration_sha256` equals `declaration_digest(conn)`.
  - Update `validate_schema_invariants()` (`migration_runner.rs:3812-3824`) to include `vector_retention` on `_fathomdb_embedder_profiles` and `active_head_count` on `_fathomdb_vector_chunks` (`P2-5`).
  - Preserve `PATH_A_SCHEMA_VERSION = 41` so `< 41` remains CLI-only (`legacy-vec0-migrate`, `ADR-0.8.36` H2) while SDK `migrate = true` cleanly supports `41 -> 42`.
- `src/rust/crates/fathomdb-engine/src/logical_export_v2.rs` (`P2-4`):
  - `39..=SCHEMA_VERSION` (`:532`) and exact `SCHEMA_VERSION` (`:1954`) automatically follow `42`; update file doc comment (`:1`).
  - Add `#[serde(default = "default_vector_retention")] pub vector_retention: String` (`"all_revisions"`) on `ManifestEmbedderIdentityV2` (compatible with `#[serde(deny_unknown_fields)]` for pre-42 archives).
  - Update `validate_manifest_v2()` (`:525-580`) to validate `vector_retention` is strictly `"all_revisions"` or `"active_only"` (clean typed `MalformedArchive` error before SQLite `CHECK` abort).
  - Update export `SELECT` (`:2539`) to read `vector_retention` from `_fathomdb_embedder_profiles`, and update all 3 import `INSERT OR REPLACE INTO _fathomdb_embedder_profiles(...)` sites (`:4324, 4346, 4400`) to write `vector_retention` explicitly.

#### 2.3.5 Golden `v0.8.39` Schema `41` Fixture (`S5-06`)

- Generate `dev/fixtures/golden-0.8.39-schema41.sqlite` using the **published `v0.8.39` code (`15f0e9fdd`)** (via clean read-only `git archive v0.8.39` into `/tmp` to build & run a small generator, then remove the temp dir):
  - Must contain active + superseded canonical nodes, active + superseded edges (both bodyless and with body, plus a self-loop edge), Path A packed vectors across at least 2 chunks (including both mixed active+superseded slots so `0 < active_head_count < live_count` AND an all-superseded `active_head_count == 0` chunk!), and a physically erased GDPR canary string absent from raw file bytes.
  - Zero sidecars (`-wal`, `-shm`, `-journal`, `.lock`), `PRAGMA user_version == 41`, compact size (`< 512 KiB`), SHA-256 + size cap pinned in `src/rust/crates/fathomdb-cli/tests/migrate_cli.rs` (mirroring `golden-0.8.35-schema40.sqlite`).

#### 2.3.6 Cross-Crate, Inspector, SDK, Smoke, CI & Contract Sync (`S7-03`, `P2-1`, `P2-2`, `P2-5`)

- **EQP covering-index matchers (`P2-1`):** update `USING INDEX` assertions to accept `USING COVERING INDEX` / `USING INDEX` in `src/rust/crates/fathomdb-engine/tests/slice38_query_plans.rs`, `src/rust/crates/fathomdb-engine/tests/test_hooks_core/slice50_graph_pagination.rs:551,556`, and verify `src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs:2323,2325` and `src/rust/crates/fathomdb-engine/tests/test_hooks_projections/slice60_graph_expand.rs:763-771`.
- **Hardcoded `41` / future-`42` assertions & CLI help text (`P2-2`):**
  - `fathomdb-schema`: `src/lib.rs:74,126,152`, `tests/{migrations.rs,step39_scope_schema.rs,step38_property_schema.rs:67-68,slice45_step33.rs:27,migration_lint.rs}` + new `tests/step42_migration.rs`.
  - `fathomdb-engine`: `tests/{slice53_rich_upgrade_paths.rs:192,1954,slice40_fresh_database_cutover.rs,slice40_stage1_replication_gdpr.rs,slice40_catalog_and_f3_predicates.rs,slice58_remediation.rs,slice95_visibility_coalescing.rs,slice20_migrate_38_to_39.rs,slice50_migrate_37_to_38.rs,test_hooks_projections/slice60_graph_expand.rs:754}`.
  - `fathomdb-sdk`: `tests/opt_in_migrate.rs:83,88,89,133` (future version `42 -> 43`), `tests/error_classification.rs:289`.
  - `fathomdb-cli`: `src/lib.rs:1773`, `src/cli/args.rs:17,25-29,62,85,89` (help text), `tests/{migrate_cli.rs,rich_upgrade_cli.rs,slice57_migrate_recover_e2e.rs,export_import_cli.rs,operator_cli.rs,slice55_composed_recovery.rs,slice30_operator_integrity_cli.rs:229}` (including adding `41 -> 42` + chained `37..40 -> 42` + rollback-on-fault + SDK `migrate=true` `41 -> 42` tests).
  - `fathomdb-inspector`: `src/admission.rs` (manifest columns `vector_retention` + `active_head_count`), `src/graph.rs:555-558` (`P1-1`), `tests/integration/{admission.rs:129-130,scope.rs:22,graph.rs}`, `tests/tools/test_local_release.py:208`, `tests/browser/installed.mjs:61`.
  - `src/python`: `tests/{test_slice40_day2_ops.py:42,test_slice57_consumer_e2e.py:719,test_slice20_opt_in_migrate.py:72,79,80,test_slice40_catalog_and_f3.py:115,smoke_slice55_installed.py:141,188,189,193}` (rebuild checkout-owned `.venv` wheel via `bash scripts/setup-python-owned.sh --provision` so Python tests exercise Schema `42`!).
  - `src/ts`: `tests/{slice20-opt-in-migrate.test.ts:66,74,75,slice40-catalog-and-f3.test.ts:61,slice40-day2-ops.test.ts:34,slice57-e2e-polyglot.test.ts:183}` (rebuild N-API native addon if TS tests run).
  - Smoke & CI contracts: `scripts/release/smoke/{cli_wheel_migrate_smoke.py:84,182-185,214,389-404,registry-python.py,registry-node.mjs,registry-sdk.rs}`, `scripts/tests/{test_package_cli_binary.sh,test_slice73_windows_napi_ci.py,test_ci_proportional_routing.py}`, `scripts/check-public-doc-truth.py` (`RELEASE_SCHEMAS` add `"0.8.40": 42` while keeping `dev/platform-capabilities.json` at `0.8.39`), `dev/interfaces/wire.md`, `dev/design/migrations.md`, and `dev/design/schema-management/{design,requirements-and-acceptance}.md`.

---

## 3. Blast Radius & File Ownership

| Commit | Owned Paths | Key Risks & Mitigations |
| --- | --- | --- |
| `W10-1` | `dev/plans/0.8.34..0.8.39/**` (pruned intermediates only), `.github/workflows/{ci,release,docs-pages,jetson-tegra-cuda-evidence}.yml`, `scripts/{agent-lint-md.sh,release/check-version-pins.py}`, `scripts/tests/{test_check_version_pins.py,test_ci_proportional_routing.py}`, `ROADMAP.md`, `dev/{ROADMAP,needs,requirements,acceptance,traceability,test-plan}.md`, `dev/design/**`, `dev/interfaces/{README,cli}.md`, `dev/notes/**`, `dev/inspector/**`, `.claude/commands/decisions.md`, `docs/reference/{python,typescript}-api.md`, `docs/{operations/erasure,compatibility/index}.md` | Accidental deletion of referenced file -> grep entire repo + `S2-P02` allowlist + `agent-lint-md.sh` & `test_prework_fanout_workflow.py`. `check-public-doc-truth.py` red -> remove `public_docs_target_release` from `release-state-0.8.40.json` until Slice `70`. Workflow regressions -> `actionlint` + contract tests. |
| `W10-2` | `dev/adr/ADR-0.8.40-*.md` (`#116–#118`), `dev/adr/ADR-0.6.0-decision-index.md`, `dev/design/{current-owner-authority.json,document-lifecycle.json}` | Authority/lifecycle checker failures -> `check-architecture-authority.py`, `check-design-lifecycle.py`, `agent-lint-md.sh`. |
| `W10-3` | `src/rust/crates/fathomdb-{schema,engine,sdk,cli}/**`, `src/inspector/**`, `src/python/tests/**`, `src/ts/tests/**`, `dev/fixtures/golden-0.8.39-schema41.sqlite`, `scripts/release/smoke/**`, `scripts/tests/**`, `scripts/check-public-doc-truth.py`, `dev/interfaces/wire.md`, `dev/design/{migrations,schema-management/*}.md` | Runtime Inspector crash (`graph.rs:556`) & queued erasure scan (`erasure_queue.rs:535`) -> rewrite all 5 sites BEFORE dropping redundant indexes. Skipped `verify_41_post` on chained `37..40 -> 42` -> call shared Path A verifier inside `verify_42_post`. Digest mismatch -> atomic `declaration_digest` + `rehash_serving_declaration_for_schema_42`. |

---

## 4. Falsifiable Acceptance Criteria & Verification Matrix

1. **`dev/` Hygiene:** `git ls-files dev/ | wc -l <= 620` (well under `750`), `scripts/check-dev-hygiene.sh` PASS, `pytest scripts/tests/test_prework_fanout_workflow.py` PASS, `scripts/agent-lint-md.sh` PASS (including newly wired `check-board-currency.sh --tip HEAD`).
2. **CI & Security Hygiene:** `actionlint` PASS on all workflows, `pytest scripts/tests/test_check_version_pins.py scripts/tests/test_ci_proportional_routing.py` PASS, live `security-audit.yml` `workflow_dispatch` GREEN with `0` shipped advisories, `0` new crates in `Cargo.lock`.
3. **Architecture & Doc Authority:** `check-architecture-authority.py`, `check-design-lifecycle.py`, `check-traceability-contracts.py`, `check-agents-md-paths.py`, `check-public-doc-truth.py`, and `agent-lint-docs.sh` all PASS; `dev/platform-capabilities.json` remains at `0.8.39`.
4. **Migration & Lint Invariants (`TDD RED -> GREEN`):**
   - `scripts/agent-lint-migrations.sh` PASS (`STEP_42_METADATA` checksum, accretion guard, `ENGINE_STEPS` bijection).
   - Golden `golden-0.8.39-schema41.sqlite` upgrades cleanly `41 -> 42` via both `fathomdb migrate` AND SDK `migrate = true`, backfilling exact `active_head_count` (including mixed and all-superseded chunks), refreshing `declaration_sha256` cleanly, and passing `doctor data-plane-integrity` (`0` findings).
   - Chained `37..40 -> 42` upgrades pass via `fathomdb migrate` (`legacy-vec0-migrate`) exercising full Path A `verify_41_post` invariants via `verify_42_post`; SDK `migrate = true` continues to refuse `< 41`.
   - Fault-injection rollback test on `41 -> 42` leaves DB at `user_version == 41` with zero partial DDL/data corruption.
   - Corrupt `active_mask` / `lifecycle_blob` length or padding bits during `41 -> 42` fail closed and roll back cleanly.
5. **Erasure & Inspector EQP Non-Scan Gate (Pre- AND Post-`ANALYZE`):**
   - Real-DB test asserts zero `SCAN canonical_edges` and explicit index seeks (`canonical_edges_scope_{from,to}_{active,sup_kind}_idx`) for all 4 engine erasure queries (`erasure.rs:1074,1131,1309` and `erasure_queue.rs:535-556`), both before AND after `ANALYZE`, plus functional purge tests covering active, superseded, and self-loop edges.
   - Real-DB Inspector test exercises `graph.rs:555-558` (`no_show_inactive = false` + `resolved_cursor = None`) cleanly without missing-index errors.
6. **Per-Slice Closeout Gates (`0.8.39` retro):**
   - `cargo nextest run` on all modified/new Rust tests (`fathomdb-schema`, `fathomdb-engine`, `fathomdb-sdk`, `fathomdb-cli`, `fathomdb-inspector`).
   - `python3 scripts/check-test-target-coverage.py` PASS.
   - `bash scripts/check-release-smoke-sdk-compile.sh` PASS.
   - `bash scripts/agent-verify.sh --tier=fast` PASS (with checkout-owned `.venv` wheel rebuilt via `bash scripts/setup-python-owned.sh --provision`).
   - `2× pro` independent read-only adversarial code review -> `APPROVE` (Lever #1 targeted `FIX-n` if needed).
   - Landing on `dev/0.8.40` + `release-state-0.8.40.json` + `STATUS-0.8.40.md` verified by `scripts/check-release-state-views.sh` and `scripts/check-board-currency.sh --tip HEAD`.
