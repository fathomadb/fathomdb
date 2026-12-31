---
title: 0.6.0 Test Plan
date: 2026-05-01
target_release: 0.6.0
desc: AC id to test id to layer mapping for the 0.6.0 rewrite
blast_radius: acceptance.md; src/rust/crates/*/tests; src/python/tests; src/ts/tests; CI workflows
status: locked
---

# Test Plan

## Current applicability

The stable 0.6 rewrite identifiers below are retained traceability, not permission
for public migration or superseded identity/provider behavior. Current contracts
are owned by accepted [ADRs](adr/ADR-0.6.0-decision-index.md), maintained
[interfaces](interfaces/README.md) (shared capability contracts under
`interfaces/contracts/` and thin deltas including [rust.md](interfaces/rust.md)),
and the [active architecture](design/fathomdb-data-plane-architecture-v2.md).
The current `0.8.40` workspace (published baseline `v0.8.39` at `15f0e9fdd` /
`2026-12-26` / Schema `41`) targets Schema `42` (`S42-SCALE-RETENTION`, Path A
packed-BLOB vectors, `40`-table `TABLE_MANIFEST`, `20` visibility-trigger tables
/ `60` triggers, `66`-op / `110`-allowlist SDK, `50` shared error classes, `78`
Rust facade types, `23` CLI doctor verbs at published `v0.8.39`) with offline
`fathomdb migrate` (`37..=40 -> 41/42`, CLI-only `legacy-vec0-migrate`) and
opt-in `Engine.open(..., migrate=True, migrate_backup_dir=...)` (`ADR-0.8.34 #104`,
amended by `ADR-0.8.36 #105` so `< 41 -> >= 41` upgrades are CLI-only,
supporting `41 -> 42` in-process), `logical_id`-alone active identity,
engine-enforced caller `scope`, built-in-provider-or-none admission, hot
`Engine.backup()`, bounded `Engine.compact()`, streaming
`fathomdb.logical-export/v2`, cross-process `open_readonly` / dual-lockfile
coexistence (`ADR-0.8.38 #108`), Stage 1 single-writer replication & coordinated
WAL checkpoints (`ADR-0.8.38 #109`), low-latency observability (`ADR #110`),
`F3` predicates (`ADR #111`), `read.catalog()` (`ADR #112`), `1F` `fdbgc1.`
graph pagination (`ADR #113`), and explicit maintenance as documented there.
Current release-local needs and requirements live in the
[0.8.40 release plan](plans/0.8.40/plan.md).
Historical migration fixtures do not establish a general public upgrade path;
global acceptance IDs and thresholds are unchanged.

This file binds every `acceptance.md` criterion to an executable test identity,
layer, owner, fixture family, and scaffold location.

## ID convention

Every AC has exactly one primary test id by deterministic transform:

- `AC-001` -> `T-001`
- `AC-003a` -> `T-003a`
- `AC-048b` -> `T-048b`

Additional narrow tests may suffix the primary id, for example
`T-035a-open-wal-replay`, but the unsuffixed id remains the traceability
anchor. No test id is valid without an AC back-reference.

## Suite Map

| AC ids           | Layer                | Owning package                                        | Fixture family                                                                                                                            | Scaffold path                                                                                                                                                                                                                                                   |
| ---------------- | -------------------- | ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| AC-001..AC-010   | integration          | `fathomdb-engine` + bindings                          | lifecycle subscriber, diagnostics, counters, profiling, projection status                                                                 | `src/rust/crates/fathomdb-engine/tests/lifecycle_observability.rs`; binding mirrors under `src/python/tests/` and `src/ts/tests/`                                                                                                                               |
| AC-011a..AC-020, AC-081a/b | perf       | `fathomdb-engine`                                     | 1M chunk/vector corpora, seeded benchmark DB, deterministic embedder, read-mix generator, projection-freshness harness, drain-100 harness | `src/rust/crates/fathomdb-engine/tests/perf_gates.rs`                                                                                                                                                                                                           |
| AC-081c          | integration          | `fathomdb-engine`                                     | real-database reader-pool snapshot rendezvous                                                                                             | `src/rust/crates/fathomdb-engine/tests/reader_pool.rs`                                                                                                                                                                                                          |
| AC-021..AC-025   | integration          | `fathomdb-engine`                                     | concurrent reader/admin DDL, open/close fd accounting, second-open lock, pending-vector shutdown                                          | `src/rust/crates/fathomdb-engine/tests/default_core/lifecycle_reliability.rs`                                                                                                                                                                                     |
| AC-026..AC-028c  | integration          | `fathomdb-cli` + `fathomdb-engine`                    | WAL-only export, shadow corruption, recovery/excise source fixtures                                                                       | `src/rust/crates/fathomdb-cli/tests/recovery_cli.rs`                                                                                                                                                                                                            |
| AC-029..AC-033   | integration/soak     | `fathomdb-engine`                                     | frozen scheduler, deterministic drain jobs, provenance retention workload                                                                 | `src/rust/crates/fathomdb-engine/tests/test_hooks_core/projection_runtime.rs`                                                                                                                                                                                     |
| AC-034a..AC-035c | soak                 | `fathomdb-engine`                                     | power-cut harness, OS-crash VM harness, 1GB recovery DB, open-path corruption matrix                                                      | `src/rust/crates/fathomdb-engine/tests/durability_soak.rs`                                                                                                                                                                                                      |
| AC-035d..AC-045  | integration/security | `fathomdb-cli`, Python, TypeScript                    | no-listen syscall capture, netns-deny-egress, FTS injection, safe-export manifest, doctor/recover CLI                                     | `src/rust/crates/fathomdb-cli/tests/operator_cli.rs`; `src/rust/crates/fathomdb-cli/tests/recovery_cli.rs`; `src/python/tests/test_no_recovery_surface.py`; `src/ts/tests/no-recovery-surface.test.ts`; `src/rust/crates/fathomdb/tests/no_recovery_surface.rs` |
| AC-046a..AC-050c | unit/integration     | `fathomdb-schema`, `fathomdb-engine`, release scripts | n-to-n+k migration DB, poison migration, 0.5 fixture, AST scanner, changelog/removal fixtures                                             | `src/rust/crates/fathomdb-schema/tests/migrations.rs`; `src/rust/crates/fathomdb-engine/tests/compatibility.rs`                                                                                                                                                 |
| AC-051a..AC-056  | integration/release  | release scripts + package managers                    | cargo/pip skew fixtures, co-tag/version files, registry-installed wheel smoke                                                             | `dev/release/tests/` and CI release workflow checks                                                                                                                                                                                                             |
| AC-057a..AC-060b | integration          | Rust facade, Python, TypeScript                       | public-surface introspection, cursor read/write fixture, typed error matrix, JSON Schema payloads                                         | `src/rust/crates/fathomdb/tests/governed_surface.rs`; `src/python/tests/test_surface.py`; `src/ts/tests/surface.test.ts`                                                                                                                                        |
| AC-061a..AC-063c | integration          | `fathomdb-engine` + `fathomdb-cli`                    | op-store append/latest collections, registry lifecycle, projection failure/restart/regenerate                                             | `src/rust/crates/fathomdb-engine/tests/default_core/op_store.rs`; `src/rust/crates/fathomdb-cli/tests/recovery_cli.rs`                                                                                                                                            |
| AC-G1-\*, AC-FTS-tokenizer-floor | unit/functional | `fathomdb-engine`, Python, TypeScript | structured `SearchHit` shape (id/kind/body/score/branch), dedup-on-body + vector-first order, FTS5 tokenizer recall floor across the step-11 migration, **SDK functional-harness tier** (write → search → retrieve, structured hit shape end-to-end across the FFI, cross-binding equivalence) | `src/rust/crates/fathomdb-engine/tests/test_hooks_search_eval/pr_g1_search_hits.rs`; `src/rust/crates/fathomdb-engine/tests/pr_g1_tokenizer_recall.rs`; `src/python/tests/test_functional_search.py`; `src/ts/tests/functional-search.test.ts` |
| AC-G0-\* (Slice 15, keystone) | unit/functional | `fathomdb-schema`, `fathomdb-engine`, Python, TypeScript | **G0 canonical-identity substrate** — step-12 migration pins (`logical_id`/`superseded_at` columns + partial-unique-active + folded G4/G5 indexes on both canonical tables; `user_version == 12`), accretion-exemption-marker mirror (additive `ALTER` passes the guard ONLY with the marker); engine identity tier — tombstone-then-insert supersession idempotence (one active per `logical_id`, separately for nodes/edges), **partial-unique NULL-safety** (many NULL-`logical_id` rows coexist active), two-active-same-key collision fires, superseded+active coexist, `WriteReceipt.row_cursors` 1:1 with the batch, legacy v11→v12 in-place upgrade with NULL back-fill; **SDK row_cursors + Py≡TS equivalence + supersession write case** | `src/rust/crates/fathomdb-schema/tests/migrations.rs`; `src/rust/crates/fathomdb-engine/tests/pr_g0_identity.rs`; `src/python/tests/test_functional_search.py`; `src/ts/tests/functional-search.test.ts` |
| G8/F10 (Slice 20; gap-tracked, no AC id) | unit/functional | `fathomdb-engine`, Python, TypeScript | **G8 dangling-edge flag-and-count** — `WriteReceipt.dangling_edge_endpoints`: one-missing-endpoint counts 1, same-batch later-inserted node NOT flagged (cross-row), edge→superseded node counts, default flag-and-count commits the batch, sum-over-both-endpoints (both-missing → 2), **per-endpoint EXISTS probe hits the step-12 partial index `canonical_nodes_logical_active_idx` (EXPLAIN QUERY PLAN, no SCAN)**, legacy NULL-`logical_id` baseline writes with a well-defined count; **SDK `dangling_edge_endpoints` + Py≡TS equivalence (clean 0, both-missing 2)** | `src/rust/crates/fathomdb-engine/tests/pr_g8_dangling_edges.rs`; `src/python/tests/test_functional_search.py`; `src/ts/tests/functional-search.test.ts` |
| AC-G9-\*, AC-G10-\*, AC-G12-recency (Slice 10) | unit/functional | `fathomdb-engine`, Python, TypeScript | **G9 RRF-fusion tier** — `fuse_rrf` formula (`Σ w/(30+rank)`), agreement-outranks-single-branch, vector-first tiebreak, dedup-on-body, `rerank_fused` identity stub, end-to-end determinism, vector-empty soft-fallback before branch collapse; **G10 filtered-KNN tier** — `SearchFilter` prunes in phase 1, **`filter=None` byte-identical-to-0.7.2 SQL pin**, aux-vs-`TEXT` regression, 3-way shape-sentinel back-fills `status` on a simulated Pack-1 DB, `status` empty-string sentinel prunes; **G12-recency tier** — off-by-default no-op / equal-RRF tie reorders by recency / clear-signal not overridden / reweight-latency gate; **SDK filter parity + cross-binding RRF order** | `src/rust/crates/fathomdb-engine/tests/test_hooks_search_eval/pr_g9_rrf_fusion.rs`; `src/rust/crates/fathomdb-engine/tests/test_hooks_core/pr_g10_filtered_knn.rs`; `src/rust/crates/fathomdb-engine/tests/test_hooks_core/pr_g12_recency.rs`; `src/python/tests/test_functional_search.py`; `src/ts/tests/functional-search.test.ts` |

## Required Fixtures

The lock-blocking fixture set from `acceptance.md` is implemented once and
reused across suites:

- 1M chunk-row corpus with FTS5 + Path A packed-BLOB vector (`fathomdb-vector-simd`) indexes
- 1GB seeded DB
- open-path corruption matrix: WAL replay, header probe, schema probe,
  embedder-profile corruption
- power-cut and OS-crash harnesses
- shadow-table and page-corruption injection tools
- deterministic slow CTE, poison operation, mixed retrieval stress, read-mix,
  compressed provenance workload, vector/FTS 100-query suites
- AST scanner, removal-detect linter, cargo/pip skew fixtures, synthetic
  changelog fixtures, netns-deny-egress, and no-listen syscall capture

## Implementation Order

1. Replace scaffold property tests with failing tests for public surface,
   locking, cursor, and migration contracts.
2. Add CLI recovery/doctor tests before implementing CLI verbs.
3. Add durability/perf/soak harnesses behind explicit CI labels so normal
   `agent-verify` can stay fast while release gates still execute the full
   acceptance set.

   **Gate boundary — agent-verify vs check.sh AGENT_LONG=1:**
   - `scripts/agent-verify.sh` (fast local loop) runs lint → typecheck →
     unit/integration tests EXCLUDING long-run variants. It does NOT
     exercise: AC-021's 60 s spec-conforming window, AC-059b's
     ~1000-iteration cursor-race fixture
     (`cursor_read_after_write::projection_cursor_bounds_observed_row_count`),
     and AC-081a/b's implemented absolute sequential/eight-reader comparison
     (`perf_gates.rs::ac_081_absolute_read_performance`). `agent-verify` runs the AC-021 5 s
     smoke variant only; the smoke run
     does not satisfy AC-021's measurement protocol on its own.
   - `scripts/check.sh` with `AGENT_LONG=1` (full evidence gate) runs
     everything `agent-verify` runs PLUS the long-run variants: AC-021's
     60 s spec-conforming window, AC-059b's ~1000-iteration race
     fixture, and AC-081a/b's implemented sequential/eight-reader comparison. AC-059b has no smoke
     variant — its evidence comes exclusively from this gate.

   A reviewer reading just this section should be able to attribute each
   long-run AC's evidence to a single command.

4. Keep thresholds in `acceptance.md`; tests read or restate those parameters
   but do not invent new gates.

## Current Perf Attribution

- `src/rust/crates/fathomdb-engine/tests/perf_gates.rs` binds AC-011a/b,
  AC-017 and AC-018. AC-017/018 run under `scripts/agent-verify.sh`.
  AC-011a/b use their exact five-second warm-up and 60-second measurement only
  when `AGENT_LONG=1` and `FATHOMDB_TIER1_WRITE_PERF=1`; the canonical entry is
  `scripts/run-ac011-write-throughput.sh`, which requires Linux x86_64, at least
  eight online CPUs, at least 15 GiB visible RAM, the exact `windchill3` host,
  and a temporary directory resolved to a local `/dev/nvme*` device. It runs
  the two exact optimized, serial selectors separately and emits
  `AC011_NUMBERS`.
- AC-012 / AC-013 / AC-019 protocol-complete fixture harnesses landed
  in Pack D (Phase 9) at `tests/perf_gates.rs`. All three are
  `long_run_enabled()`-gated (early-return without `AGENT_LONG=1`) and
  evidenced exclusively by `scripts/check.sh` with `AGENT_LONG=1`.
  - **AC-012** seeder: deterministic seeded-LCG token stream over a
    1024-token vocabulary with Zipfian (s=1.0) frequency distribution;
    chunk bodies ≈ 500 B (55–75 tokens); held-out query token band
    indices [10%, 50%) of vocab — i.e. the 50th–90th percentile term-
    frequency band per ADR-0.6.0-text-query-latency-gates. Warmup pass
    discarded; second pass measured (P-PERF-SAMPLES = 1,000).
  - **AC-013** seeder *(historical pre-Schema-41 `vec0` note; Schema `41+` uses
    Path A packed-BLOB `_fathomdb_vector_*` + `fathomdb-vector-simd` per
    `ADR-0.8.36 #105`)*: same chunk-body generator wired through a
    deterministic-but-varying embedder (`VaryingEmbedder`,
    FNV-1a hash projected to 6 sparse coordinates with unit-norm) so
    vector search returns distinct k=10 neighbors. Held-out query
    body set drawn from the same distribution with a different LCG
    seed (mirrors ADR-0.6.0-retrieval-latency-gates "held-out slice").
  - **AC-013b** recall@10 floor *(historical Pack 2 RED note from `vec0` era;
    live Path A ground-truth comparisons scan `_fathomdb_vector_f32` directly)*:
    reuses `seed_ac013_corpus` + `ac013_query_bodies` so latency and recall
    share a single corpus. Per query: re-embeds via `VaryingEmbedder`,
    runs `engine.search` for production top-10, compares against exact f32
    ground-truth (historically `SELECT rowid FROM vector_default WHERE
    embedding MATCH vec_f32(?1) ORDER BY distance LIMIT 10` on pre-Schema-41
    `vec0`), looks up bodies through `canonical_nodes.write_cursor`, and reports
    `RECALL_NUMBERS` with mean recall@10 over `PERF_SAMPLES`. Floor
    HITL-locked at ≥ 0.90 (`dev/plans/0.7.0-HITL-recommendations.md`
    line 89; ADR-0.7.0-vector-binary-quant § 2).
  - **AC-019** workload: re-runs AC-013's protocol immediately
    preceding the stress pass (per acceptance.md AC-019 wording),
    captures `baseline_p99`, then runs `AC019_THREADS=8` concurrent
    reader threads × `AC019_QUERIES_PER_THREAD=250` mixed FTS5 +
    vector + canonical reads. Tail latency captured via a bounded
    32-bucket power-of-two `LatencyHistogram` (microseconds) per the
    plan's "no unbounded `Vec<Duration>`" instruction.
  - **Scale knobs.** Canonical scale is 1,000,000 chunk rows (ADR). The CI
    runner sets `AC_FULL_SCALE=1` to honor it; `AC012_CORPUS_N` /
    `AC013_CORPUS_N` env vars override per host (AC-007a/b runner-pin
    precedent). Budgets pinned to ADR values; do not relax (`AC-013` /
    `AC-072` 10k binding tier: p50 ≤ 80 ms / p99 ≤ 300 ms).
  - **Historical Pack D dev-runner status (pre-Schema-41 `vec0` baseline,
    aarch64 Linux 5.15-tegra, 2026-05-05):** AC-012 at N=100,000 measured
    p50=29.7 ms / p99=85 ms; AC-013 at N=10,000 measured p50=33 ms / p99=48 ms,
    and legacy `vec0` single-row seeding took 1,800 s for 10,000 rows (resolved
    by Schema `41` Path A packed-BLOB storage in `0.8.36`; `0.8.39` Slice `80`
    `ac_013` `n=10k` measured p50=54 ms / p99=61 ms).
  - **Deferral.** AC-012 / AC-013 / AC-019 are **DEFERRED for 0.6.0**
    as of Pack D close (2026-05-05) — paralleling AC-020. Harnesses
    are protocol-complete and `AGENT_LONG`-gated; canonical-runner
    measurement + the vec0 bulk-seed engine-surface gap are early
    Pack 7 work per
    `dev/plans/0.6.0-Phase-9-Pack-7-canonical-perf-measurement.md`.
    0.6.0 ships with these three gates documented as DEFERRED, not
    weakened. Budgets stay pinned at ADR values.
- AC-020 was **DEFERRED for 0.6.0** as of Pack 6.G close (2026-05-04)
  and retired by seq-277 for 0.8.25. AC-081a/b now own absolute batch budgets;
  AC-081c separately owns deterministic reader independence.
  Its historical harness remains compiled but ignored; the active AC-081a/b
  harness is long-run-only and env-gated. The documented read
  mix is 50% vector-only semantic queries (`semantic-*`) and 50% hybrid
  queries (`hybrid-*`) over a pre-drained vector-indexed fixture, 50
  rounds per reader thread. Evidenced by `scripts/check.sh` with
  `AGENT_LONG=1`; `agent-verify.sh` executes only the early-return path
  and is not evidence for the AC.

  Latest measured medians (N=5, current `0.6.0-rewrite` tip, this host
  Linux 5.15-tegra ~3× slower in absolute ms than the Pack 5 reference
  machine): seq=563 ms, conc=161 ms, bound=105 ms, speedup=3.530×
  (required ≥ 5.0× packet rule / ≥ 5.33× test bound). AC-017 + AC-018
  stay green throughout. Best individual run on this host (G.1 run 5):
  seq=503 / conc=118 / speedup=4.263× — single-run only, not a gate.

  **Deferral rationale.** Pack 5 + Pack 6 + Pack 6.G falsified every
  canonical-SQLite lever measurable on the AC-020 read-only fixture
  (mutex track via B.1 / C.1; parse-cost track via E.1; pool-topology
  track via F.0 KEPT but does not close; allocator-arena via G.1
  LANDED INCONCLUSIVE; page-cache via G.3.5 SKIP_G4 — `cache_used` =
  3.35% / `delta_miss_rate` = 0.023% leaves no headroom; WAL atomics +
  checkpoint = 0% under stack-aware classification). Residual
  `page_cache` 6.29% conc share is from `pcache1` mutex acquires on
  every page-fetch (hit-path), which canonical SQLite cannot eliminate
  without `SQLITE_CONFIG_PCACHE2` custom allocator install. That,
  WAL2, reader/writer physical separation, and vendor-SQLite swap
  are all Pack 7 territory — see
  `dev/plans/0.6.0-Phase-9-Pack-5-performance-diagnostics.md` §13.

  These historical AC-020 results remain RED. They were not relabeled passing
  when seq-277 retired the ratio oracle; active 0.8.25 acceptance is AC-081a/b/c.

  Evidence trail:
  - `dev/notes/performance-whitepaper-notes.md` (§4 kept ledger
    incl. F.0 / G.1; §5 reverted ledger; §11 Pack 5 narrative;
    §12 Pack 6 + Pack 6.G synthesis).
  - `dev/plans/0.6.0-Phase-9-Pack-5-performance-diagnostics.md` (DoE
    plan, §12 audit trail, §13 Pack 7 proposed work).
  - Historical Pack 5/6 telemetry artifacts (archived in Git history; pruned
    from the working tree in `0.8.33`): `F0-thread-affine-readers-output.json`
    (F.0 topology + numbers), `G0-wal-checkpoint-telemetry-output.json`
    (stack-aware symbol classification), `G1-reader-lookaside-output.json`
    (lookaside LANDED INCONCLUSIVE), and
    `G3_5-cache-pressure-telemetry-output.json` (page-cache lever falsified).
  - `dev/plans/runs/STATUS.md` (Pack 5 / 6 / 6.G close-state board).

## Component Scaffold Targets

The implementation module tree for `fathomdb-engine/src/` should be:

- `runtime/` for `Engine.open`, `Engine.close`, config, lock lifecycle, and
  open reports
- `writer/` and `reader/` for connection ownership and typed execution
- `migrations/`, `errors/`, `op_store/`, `embedder/`, `scheduler/`, `vector/`,
  `projections/`, `retrieval/`, and `lifecycle/` matching `architecture.md`
- `recovery/` only for engine helpers consumed by the CLI; no SDK recovery
  surface

The existing 0.6.0 scaffold crates (`fathomdb-cli`, `fathomdb-embedder-api`,
`fathomdb-embedder`, and `src/ts`) should be shaped in place rather than
created from scratch.

## 0.8.36+ / 0.8.37 Operational Test Architecture & Coverage Matrix

The table below documents **what gets tested** and **how it gets tested** across
the `0.8.36+` / `0.8.37` (Schema `41` Path A) workspace, release artifacts,
external-database exit path, and `fathomdb-inspector`.

| Surface / Layer | What gets tested | How it gets tested (canonical commands & suites) | Execution tier |
| --- | --- | --- | --- |
| Rust engine, schema, CLI, SDK, MCP | Schema `37/38/39/40 -> 41` Path A migrations (`dev/fixtures/golden-0.8.30-schema37.sqlite`, `golden-0.8.31-schema38.sqlite`, `golden-0.8.32-schema39.sqlite`, `golden-0.8.35-schema40.sqlite`), `fathomdb-vector-simd` SIMD/portable/proptest kernels, `packed_vector` `PA-AC-01`..`09` + `SAVEPOINT` upserts, `.config/nextest.toml` selector gate, hot `Engine::backup()`, bounded `Engine::compact()`, `fathomdb.logical-export/v2` export/import, multi-DB combine safety invariants, retrieval/graph/provenance/erasure/MCP contracts, module boundaries, clippy, rustfmt, ruff, pyright, tsc, markdown/docs | `./scripts/agent-verify.sh` (fast local loop); `AGENT_LONG=1 ./scripts/check.sh` (full evidence gate adding AC-021 60 s window, AC-059b ~1000-iteration cursor race, AC-081a/b absolute read comparison, and `mkdocs build --strict`) | Local dev + `.github/workflows/ci.yml` |
| Concurrency & crash durability | Constrained-CPU / 2-core lock and reader contention; power-cut crash recovery under write/WAL/checkpoint load | `scripts/check-low-core-concurrency.sh`; `dm-flakey` KVM power-cut durability campaign | Local hardware / KVM release gate |
| Python & TypeScript bindings + installed-package consumer smokes | Real installed wheel/npm/crate consumer lifecycles: version pinning, native binary identity, Linux glibc floor, CLI co-install, two-process `write`/`reopen`, trace/explain/refusals, `Engine.backup()` (`.sha256` receipt + snapshot reopen), `Engine.compact(64)`, fail-closed SDK `migrate=True` refusal on legacy `< 41` fixtures (`ADR-0.8.36 #105` H2), and offline CLI `37..=40 -> 41` migration smoke | `scripts/release/smoke/smoke-pypi-wheel.{sh,ps1}` (`registry-python.py` + `src/python/tests/smoke_slice55_installed.py`), `scripts/release/smoke/smoke-npm-package.{sh,ps1}` (`registry-node.mjs`), `scripts/release/smoke/smoke-crates-sdk.sh` (`registry-sdk.rs`), `scripts/release/smoke/smoke-cli-wheel-migrate.{sh,ps1}`; structural & compile checks via `scripts/tests/test_smoke_scripts.sh`, `scripts/tests/test_pypi_smoke_shell.sh`, `scripts/check-release-smoke-sdk-compile.sh`, `scripts/check-release-contract-truth.py`, `scripts/agent-lint-shell.sh` | Local pre-tag + `.github/workflows/release.yml` post-publish |
| Live PostgreSQL + `pgvector` exit parity | End-to-end `fathomdb export --include-vectors` -> manifest SHA-256 verification -> live PostgreSQL + `pgvector` load using the exact DDL and streaming NDJSON + `vectors.f32.bin` (`:.9g`) recipe from `docs/operations/postgres-exit-and-combine.md`; asserts exact parity on active/total counts, named & anonymous (`IS NULL`) lookups, typed JSONB `properties` predicates, and cosine `<=>` top-k vector ordering | `.venv/bin/python scripts/tests/test_postgres_pgvector_parity.py` (supports `FATHOMDB_TEST_PG_DSN` in an isolated temp schema or ephemeral rootless `podman`/`docker` `pgvector/pgvector:pg16` container); offline streaming & multi-DB combine suite in `src/python/tests/test_slice50_postgres_exit_and_combine.py` | Local container / DSN pre-tag gate + `pytest` |
| `fathomdb-inspector` (`src/inspector/`) | Read-only admission & preflight guards, session-worker isolation, records/graph/lexical/vector/scope/operational views, whole-DB hot backup & logical export v2 UI/API, UI comparison/UX helpers, and local release packaging | Rust integration/admission/backup/export: `cargo test -p fathomdb-inspector` (`src/inspector/tests/{cli,launch,worker}.rs`, `src/inspector/tests/integration/*.rs` incl. `admission.rs`, `preflight_guards.rs`, `backup_export.rs`); JS unit tests: `node --test src/inspector/tests/unit/comparison.mjs src/inspector/tests/unit/ux.mjs`; headless Playwright browser tests: `src/inspector/tests/browser/{api,ux,scope,backup-export}.mjs` (and full `src/inspector/tests/browser/` matrix); packaging tests: `python3 -m unittest discover -s src/inspector/tests/tools -p 'test_*.py'` (incl. `test_local_release.py`); local aggregate runner: `src/inspector/tools/local-ci.sh` | Local (`local-ci.sh`) + hosted `inspector-browser-smoke` job in `.github/workflows/ci.yml` |

## 0.8.35 Benchmark & Verification Additions

| Surface / Layer | What gets tested | How it gets tested (canonical commands & suites) | Execution tier |
| --- | --- | --- | --- |
| Benchmark runner, 4 drivers & scoreboards (`R35-01`, `R35-02`) | `sdk.experiment.v2` / `competitive.experiment.v3` schema validation, 2-root identical-treatment-hash repeatability, 60-op SDK vs. 9-tool MCP driver parity, cross-platform RSS, `$0` dry-run + `<= $50` budget guard, and paired bootstrap 95% CIs | `.venv/bin/python -m pytest tests/experiments/test_sdk_benchmark.py tests/experiments/test_sdk_benchmark_v2.py tests/experiments/test_competitive_runner.py tests/experiments/test_competitive_runner_v3.py tests/experiments/test_sdk_python_driver.py tests/experiments/test_sdk_typescript_driver.py tests/experiments/test_mcp_agent_loop.py tests/experiments/test_sdk_registry.py tests/experiments/test_sdk_scoreboard.py`; `cargo test --offline --manifest-path experiments/sdk_drivers/rust/Cargo.toml` | `scripts/agent-test.sh` (`test-program-experiment-harness`, `test-rust-benchmark-driver`) + `.github/workflows/ci.yml` (`verify-fast`) |

## 0.8.37 Slice 20–70 verification bindings

| Slice / Feature | Acceptance IDs | Candidate executable test suites & commands | Qualification tier |
| --- | --- | --- | --- |
| Slice 20 — O8 CE receipts & O1 bounded multi-window CE | `AC37-SCORES`, `AC37-LONG` | `fathomdb-embedder/src/ce_windows/tests.rs` (7 tests), `fathomdb-engine/src/rerank/tests.rs` (31 tests), `fathomdb/tests/reexports.rs::ce_observation_and_window_types_resolve_through_facade`, `fathomdb-mcp/tests/ce_controls.rs::ce_controls_are_explicitly_refused_by_real_handler_before_search`, `src/python/tests/test_ce_observations.py` (4 tests), `src/ts/tests/ce-observations.test.ts` (7 `node --test` cases across 4 test blocks, incl. CE-enabled NAPI) | `scripts/agent-verify.sh` + CE-enabled NAPI |
| Slice 30 — Bounded Candle study (defaults unchanged) | `AC37-CPU` | Fixed 4-setting × 3-store 1k study receipt (`dev/plans/0.8.37/slice-30/results.md`, `verification.json`: `L2 = 0`, 12/12 reopen probes, 14,400 SDK calls; defaults unchanged) | Bounded study receipt + `scripts/agent-verify.sh` |
| Slice 40A — Stateless exact evidence packaging | `AC37-EVIDENCE-MAP`, `AC37-EVIDENCE-BUDGET`, `AC37-EVIDENCE-RESOLVE`, `AC37-EVIDENCE-CE-MAP` | `fathomdb-engine/tests/slice40a_evidence_pack.rs` (12 tests, incl. `proptest`), `fathomdb-sdk/tests/slice40a_evidence_pack.rs` (1 test), `src/python/tests/test_slice40a_evidence_pack.py` (9 tests, incl. Hypothesis), `src/ts/tests/slice40a-evidence-pack.test.ts` (6 tests) | `scripts/agent-verify.sh` + SDK parity/pin gates |
| Slice 40B — O4 group-aware bounded grouping | `AC37-GROUP-COLLECT`, `AC37-GROUP-BOUND`, `AC37-GROUP-FROZEN` | `fathomdb-engine/src/collapse/tests.rs` (28 tests), `fathomdb-sdk/tests/slice40_bounded_grouping.rs` (12 tests), `fathomdb-mcp/tests/grouped_search.rs` (14 tests), `src/python/tests/test_slice40b_grouping.py` (6 tests), `src/ts/tests/slice40b-grouping.test.ts` (3 tests), plus bounded CPU campaign `data/0.8.37/slice-40/40b-cpu-campaign.json` (`seq-440`: `M02 p95 = 53.68 ms <= 71.2 ms`, `M03 p95 = 83.18 ms <= 111.5 ms`, `8/8 invariants_ok`) | `scripts/agent-verify.sh` + 2-core stress + CE NAPI + bounded CPU campaign |
| Slice 50 — Compatible precomputed `QueryVectorInput` | `AC37-THIN-QUERY`, `AC37-THIN-VALIDATE`, `AC37-THIN-STATE`, `AC37-THIN-FROZEN` | `fathomdb-engine/tests/slice50_query_vector.rs` (8 tests, incl. `real_default_embedder_capture_matches_reopen_none_search_frozen_and_evidence` under `default-embedder` and `slice30_observer_records_not_run_precomputed_query_vector_without_dispatch` under `slice30-observer`), `fathomdb-sdk/tests/slice50_query_vector.rs` (3 tests, incl. `sdk_default_embedder_capture_matches_reopen_none_equality`), `fathomdb-mcp/tests/slice50_query_vector.rs` (6 tests, incl. `default_embedder_capture_and_provider_free_reopen_match_exactly`), `src/python/tests/test_slice50_query_vector.py` (7 tests, incl. Hypothesis & `default-embedder-tests` CI wiring), `src/ts/tests/slice50-query-vector.test.ts` (4 tests) | `scripts/agent-verify.sh` (`slice30-observer` heavy suite) + `default-embedder-tests` CI + 2-core stress + `$0` pilot receipt |
| Slice 60 — Four bounded empirical checkpoints (non-blocking) | `AC37-S60-DISP` | `experiments/tests/test_slice60_checkpoints.py` (7 tests, wired in `scripts/agent-test.sh`), `tests/experiments/test_slice20_track1.py`, `tests/experiments/test_slice20_track3.py`; offline `$0` receipts under `data/0.8.37/slice-60/` (`60A` `INCONCLUSIVE`, `60B-1` packaging `PASS` / quality `UNAVAILABLE`, `60B-2` `win_4` `INCONCLUSIVE` / `win_2` `PASS`, `60C` `UNMET`, `60D` `UNAVAILABLE`) | Harness unit tests + empirical receipts (no product code changed) |
| Slice 70 — Integrated qualification, deep alignment & CUDA closure | `AC37-QUAL-VERSION`, `AC37-QUAL-TRACE`, `AC37-QUAL-DESIGN`, `AC37-QUAL-CUDA`, `AC37-QUAL-REVIEW` | `scripts/set-version.sh --check-files`, `scripts/check-public-doc-truth.py`, `scripts/generate-public-docs.py --check`, `scripts/check-sdk-surface-parity.py`, `scripts/check-governed-surface-pin.sh`, `scripts/agent-lint-md.sh`, `scripts/agent-lint-docs.sh`, `scripts/check-architecture-authority.py`, `scripts/check-design-lifecycle.py`, `scripts/check-traceability-contracts.py`, `scripts/check-agents-md-paths.py`, `scripts/check-release-state-views.sh`, `scripts/check-release-contract-truth.py`, `scripts/agent-verify.sh` (incl. `slice30-observer` Slice 50 & Slice 60 checkpoint harness wiring), `scripts/check-low-core-concurrency.sh`, `AGENT_LONG=1` (`AC-021` 60 s / `AC-059b` / `AC-034a/b`), local RTX 3090 CUDA `12.6` (`embed-cuda,rerank-cuda`: `ce_windows` `7/7`, `rerank::tests` `30/30`, `slice50_query_vector::real_default_embedder_capture_matches_reopen_none_search_frozen_and_evidence` `1/1`, with offline `test-feature-complete.sh` ONNX caveat; `seq-440`), hosted cross-OS `CI` (`49263286768`, plus `default-embedder-tests` Slice 50 Rust/Python wiring) + `CodeQL` (`49263285301`), and owner-ratified CUDA `13.0 -> 0.8.39` deferral (`seq-441`) | Pre-CI alignment + full local, `AGENT_LONG=1`, local CUDA `12.6` & cross-OS `main` CI gate |

Test IDs are enumerated in [acceptance](acceptance.md#0837-release-acceptance-and-dispositions).
Exact native-artifact provenance and qualification exits live in each slice's
verification receipt; empirical quality/throughput claims remain distinct from
mechanical correctness gates.

## 0.8.40 Slice 10–70 verification bindings (`seq-460`)

| Slice / Feature | Acceptance IDs | Target executable test suites & commands | Qualification tier |
| --- | --- | --- | --- |
| Slice 10 — Hygiene, ADRs `#116`–`#118` & Schema `41 -> 42` | `AC40-SCHEMA42`, `AC40-QUAL` | `fathomdb-schema/tests/step42_migration.rs`, `fathomdb-cli/tests/migrate_cli.rs` (`golden-0.8.39-schema41.sqlite`), pre-/post-`ANALYZE` erasure EQP non-scan tests (`erasure.rs` + `erasure_queue.rs`), Inspector `graph.rs` regression test, `scripts/agent-lint-migrations.sh`, `scripts/check-dev-hygiene.sh`, `scripts/agent-verify.sh --tier=fast` | Per-slice gate + CI |
| Slice 20 — Superseded-vector hygiene (`P0`–`P3`) | `AC40-RET-ACTIVE`, `AC40-VEC-REUSE` | `packed_vector/grouped.rs` P0 tests, 5-path `active_head_count` + disabled-optimization differential oracle tests, `VectorRetentionMode::ActiveOnly` reclamation/GDPR/`SoftFallback`/rebuild/`logical-export/v2` tests, call-counting `P3` metadata-only reuse tests | `scripts/agent-verify.sh --tier=fast` + 2-core stress |
| Slice 30 — High-scale graph, integrity & watermarked `status()` | `AC40-SCALE-100K-1M` | Iterative BFS (`cte_cap = 2500`), `graph.expand` keyset pushdown, bounded `GraphArm`, streaming `check_integrity`/`projection_rebuild`/DPI, `doctor` `registered_provenance_integrity`, watermarked `status()` happy-path & tamper/crash/race failure-mode unit & E2E tests | `scripts/agent-verify.sh --tier=fast` + 2-core stress |
| Slice 40 — `1E` parent/chunk Pattern 3 completion | `AC40-PCHUNK-ATOM` | `dependency_closure` P0 fix, `ActivateStagedSource` `200–1,500`-chunk atomic cutover/rollback/erasure tests, `TextLedger` & `grouped_output.rs` parity, opt-in/bounded `fathomdb-mcp` `properties` readback (`field_census.rs`) | `scripts/agent-verify.sh --tier=fast` + MCP/SDK parity |
| Slices 50, 65, 70 — Surface parity, `100k`/`1M`/`100k` scale qualification & docs | `AC40-SCALE-100K-1M`, `AC40-RET-ACTIVE`, `AC40-QUAL` | Cross-SDK/CLI/MCP parity & settings->behavior docs, `AGENT_LONG=1` `100k`/`1M`/`100k` + `1M`-superseded qualification harness, `scripts/check-low-core-concurrency.sh`, bounded `fuzz/` smoke, full `scripts/agent-verify.sh`, hosted 5-platform `ci.yml` + `security-audit.yml` | Release qualification gate |
