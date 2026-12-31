---
title: 0.6.0 User Needs
date: 2026-05-02
target_release: 0.6.0
desc: Customer, functional, and non-functional user needs for the 0.6.0 rewrite
blast_radius: dev/requirements.md; dev/acceptance.md; dev/architecture.md; dev/design/*; dev/interfaces/*; dev/test-plan.md; docs/positions/*
status: locked
---

# User Needs

## Current applicability

The stable 0.6 rewrite identifiers below are retained traceability, not permission
for public automatic migration or superseded identity/provider behavior. Current
contracts are owned by accepted [ADRs](adr/ADR-0.6.0-decision-index.md), maintained
[interfaces](interfaces/rust.md) and the
[active architecture](design/fathomdb-data-plane-architecture-v2.md).
The current integrated tree admits fresh/current schema 41 (Path A packed-BLOB
vectors, `40`-table `TABLE_MANIFEST`) by default on `Engine::open`
(`CurrentOnly`), with logical_id-alone active identity within the caller's
authorized scope (single-scope default `scope = ""` with opt-in `ScopePolicy`
per [`ADR-0.8.32-caller-scope-isolation.md`](adr/ADR-0.8.32-caller-scope-isolation.md)),
built-in-provider-or-none admission, and explicit maintenance as documented there.
Per
[`ADR-0.8.31-cli-pypi-wheel-and-37-to-38-upgrade.md`](adr/ADR-0.8.31-cli-pypi-wheel-and-37-to-38-upgrade.md),
[`ADR-0.8.32-caller-scope-isolation.md`](adr/ADR-0.8.32-caller-scope-isolation.md),
[`ADR-0.8.32-mcp-read-write-and-distribution.md`](adr/ADR-0.8.32-mcp-read-write-and-distribution.md),
[`ADR-0.8.34-standing-migration-and-day2-maintenance.md`](adr/ADR-0.8.34-standing-migration-and-day2-maintenance.md),
and
[`ADR-0.8.36-path-a-vector-storage.md`](adr/ADR-0.8.36-path-a-vector-storage.md)
(`#105`), `REQ-036`/`REQ-045` support the five-root operator CLI (`doctor`
including `compact`/`recompute-mean`/`migration-history`/`verify-export`,
`recover`, `migrate` [`37 -> 38 -> 39 -> 40 -> 41`], `export`,
`import`), governed SDK Day-2 `Engine::backup` and `Engine::compact`, and
opt-in SDK `Engine::open(..., migrate=True, migrate_backup_dir=...)` (with the
`ADR-0.8.36 #105` `< 41 -> >= 41` CLI-only `legacy-vec0-migrate` carve-out),
while default `Engine::open` and `fathomdb-mcp` remain `CurrentOnly` (no
default automatic migration) and `REQ-037`/`AC-041` remain intact via companion
`fathomdb-cli` and `fathomdb-mcp` PyPI wheels (`fathomdb` keeps
`[project.scripts]` empty).
Current release-local needs/requirements and accepted measurement replacements
live in the canonical active release selected by `scripts/release-current.py`
(published `v0.8.39` at `15f0e9fdd` / `2026-12-26` / Schema `41` is the latest
published baseline; active branch development is
[`dev/plans/0.8.40/plan.md`](plans/0.8.40/plan.md)).
Historical migration fixtures do not establish a default automatic upgrade
path; global acceptance IDs/thresholds in `dev/acceptance.md` are unchanged.

This file captures the user-needs framing for the 0.6.0 rewrite: who FathomDB
is for, what outcomes they need, and what constraints matter. It is intentionally
not a requirements list and does not own numerical targets.

Conventions:

- Each need is a stable id `NEED-###` and a single falsifiable statement.
- Needs are outcome- and constraint-oriented, not implementation prescriptions.
- This document stands on its own. It is not derived from `requirements.md`.

## Primary Persona (HITL 2026-05-02)

**Application engineer (not a DB expert)** building agent/application workloads
that store hard-to-recreate canonical data, and need FTS + similarity search
over that data. They need strong reliability, transparent backup/restore, and
worst-case recoverability without becoming database operators.

Secondary personas (covered insofar as they overlap the primary):

- Operator/platform engineer deploying the embedded engine in constrained
  environments.
- SDK consumer integrating from Python/TypeScript (and a Rust facade).

## Customer Needs

NEED-001: **Trustworthy storage for hard-to-recreate canonical data.**
Users need confidence that canonical data is stored durably and that the system
fails loudly and diagnostically rather than silently corrupting or serving
incorrect results.

Primary canonical data types (HITL 2026-05-02; non-exhaustive examples):

- web pages / crawls
- meeting transcripts
- media metadata
- e-mails and messages
- "world models" (structured representations derived from canonical sources)

NEED-002: **Local-first privacy and offline operation.**
Users need the core system to work without a network connection and without
implicitly transmitting user data.

NEED-003: **Low-ceremony embedded deployment.**
Users need a deployable artifact that does not require running a server or
operating a separate database service. They want "a file path + a library" as
the default experience.

NEED-004: **Operator-grade backup/export and worst-case recovery.**
Users need a clear backup/export story and a recovery story that can be executed
from operator tooling rather than bespoke application code.

NEED-004a: **Backup workflows that do not impose long service interruptions.**
Users need backup workflows that preserve read availability and minimize write
interruption for practical database sizes.

Voice-of-customer (HITL 2026-05-02; expectation, not a locked requirement):

- For a ~100 MB database, "no reads" longer than ~2 minutes is not acceptable.
- For a ~100 MB database, "no writes" longer than ~5 minutes is not acceptable.

NEED-005: **Predictable licensing compatibility.**
Users need permissive-license compatibility suitable for embedding into a broad
range of applications (including commercial distribution), and do not want
surprise licensing constraints introduced through core dependencies.

HITL 2026-05-02 license posture (constraints, not requirements):

- Acceptable (permissive): MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
  Unlicense/CC0, PSF.
- Use with caution (weak copyleft): LGPL, MPL.
- Not acceptable (restrictive/copyleft): GPLv2/GPLv3, AGPL, SSPL, CC BY-NC,
  CC BY-ND.

NEED-006: **Release quality bar suitable for a database.**
Users need conservative releases with strict CI and a strong bias toward "it
keeps working" rather than relying on frequent micro-releases to patch basic
reliability issues.

## Functional Needs

NEED-010: **Small, learnable SDK surface.**
Users need a small, learnable application runtime API surface that is easy to
learn and hard to misuse, with consistent behavior across supported languages.

NEED-011: **Clear boundary between runtime SDK and operator tooling.**
Users need a hard boundary between the application runtime API and operator
recovery/inspection workflows, so application code cannot accidentally invoke
lossy repair operations.

NEED-011a: **A dedicated operator surface for inspection/export/recovery.**
Users need a dedicated operator surface that supports inspection, export, and
recovery workflows without requiring bespoke application code changes.

NEED-012: **Hybrid retrieval over canonical data.**
Users need to write canonical entities/relationships and retrieve them via text
search, similarity search, and hybrid paths without maintaining separate storage
systems.

NEED-013: **Graph-oriented model compatibility.**
Users need a model that supports graph-oriented application/agent workflows (at
minimum node/edge style relationships and queryable traversals) without forcing
a separate graph database.

NEED-014: **Explicit "catch-up" barrier for derived work.**
Users need a way to determine when derived indexing/projection work has caught
up to canonical writes for workflows like tests and batch ingest.

NEED-015: **Low-burden upgrades with explicit reporting.**
Users need upgrades to be low-operator-burden and to provide an explicit,
machine-readable report of what changed (or why the upgrade failed).

NEED-016: **Cross-platform support for common developer environments.**
Users need the project to run on the major desktop/server platforms they
develop and ship on, without OS-specific footguns.

Deployment envelope (HITL 2026-05-02):

- desktop/server: in-scope
- mobile: nice-to-have, not a requirement for 0.6.0

NEED-017: **No implicit model download or network dependency.**
Users need embedder/model lifecycle to remain caller-owned; the system should
not surprise them by downloading model weights or requiring external services.

**Exception (default embedder only, opt-in).** When the caller opts into
the default embedder by passing `use_default_embedder=true` (or by
selecting it explicitly at construction), the engine MAY download the
single declared default-embedder weight set from a fixed URL set on first
use, cache it under the platform user-cache directory, verify by sha256,
and load it. This exception is scoped to: (a) the single named
default-embedder identity recorded in the workspace; (b) weight files
referenced by sha256 in the published `fathomdb-embedder` crate; (c) no
other model, no arbitrary URL, no user-controllable model name.
Caller-supplied embedders remain caller-owned per the unchanged rule.
The first-use download path SHALL emit a structured
`default_embedder_download` event in `OpenReport.embedder_events`
describing url + bytes + sha256 + cache-path, so the wire/disk activity
is visible. _Cross-cite:_ ADR-0.7.1-default-embedder-weight-fetch.

## Non-Functional Needs

NEED-020: **Reliability: bounded shutdown and no deadlocks.**
Users need engine lifecycle behavior that does not hang processes on exit and
does not deadlock under expected concurrency patterns.

NEED-020a: **Multi-process concurrency without unacceptable query latency.**
Users need to support concurrent application querying while a single writer is
active, specifically to keep query response latency low.

Deployment constraint (HITL 2026-05-02):

- This must work on Linux (the three most-used local filesystems), macOS, and
  Windows (NTFS).

NEED-021: **Safety: corruption detection with actionable diagnostics.**
Users need corruption and incompatibility to be detected early with structured
errors that make next steps obvious (including when the correct next step is an
operator recovery/inspection workflow).

NEED-022: **Performance that supports interactive agent/application use.**
Users need search and write performance that is "fast enough" for interactive
use without external services, with explicit perf gates defined elsewhere
(requirements/ADRs/acceptance).

NEED-023: **Usability for non-DB experts.**
Users need the system to be operable with minimal database expertise: clear
errors, stable diagnostics, and documented workflows for the scary cases.

NEED-024: **Operational transparency.**
Users need enough observability (lifecycle events, counters, profiling) to
understand "what is slow" and "what is broken" without guessing.

NEED-025: **Minimal migrations and bounded upgrade complexity.**
Users need upgrade posture that avoids long chains of accumulated migrations and
avoid compatibility shims that hide breaking changes.

NEED-026: **Security hardening at every externally influenced boundary.**
Users need local operation without implicit network egress, bounded validation,
and safe handling of search and structured inputs.

## Out of Scope / Non-Needs (0.6.0)

These are intentionally not user needs for 0.6.0 and should be treated as
explicit non-goals unless a successor decision revises scope:

- Running as a networked server or hosting a wire protocol endpoint.
- Automatic cloud sync or multi-device replication.
- Implicit embedder/model downloads, hosting, or lifecycle management by the
  engine.
- Runtime application API recovery/repair operations (repair is an operator
  concern, not an application concern).

## Notes (HITL)

The needs above are intended to be stable "what" statements. Lower-level
user-experience and API behavior choices (for example, what happens when a
writer is busy) are intentionally out of scope for this document.

## Appendix: External Context (Non-Binding)

These are not requirements. They are external reference points used only to
validate that the needs match real-world expectations for embedded, local-first
systems:

- SQLite WAL is designed to support concurrency where readers do not block a
  writer and a writer does not block readers (with a single writer at a time).
  See <https://www.sqlite.org/wal.html>
- SQLite WAL locking behavior is explicitly exclusive for writers; embedded
  deployments must define a clear lock and concurrency contract.
  See SQLite WAL mode format notes: <https://sqlite.org/walformat.html>
- SQLite provides an "online backup" API intended to create backups of live
  databases incrementally, reducing the need to hold a read-lock for the entire
  copy duration.
  See <https://www.sqlite.org/backup.html>
- SQLite vector extensions exist specifically to enable local-first ANN search
  without external services; this reinforces the "offline + embedded" posture.
  See sqlite-vec overview: <https://builders.mozilla.org/project/sqlite-vec/>

## 0.8.37 release needs and dispositions

- **N37-SCORES / N37-LONG (Slice 20 — O8/O1, shipped):** Callers need actual
  finite cross-encoder raw logits, truthful inference/fallback status, pre-limit
  phase populations, and opt-in bounded multi-window CE scoring (`1..=4`
  original-byte windows, `1..=160` whole-query pair budget) with deterministic
  earliest-span ties and exact body/revision witnesses while keeping default
  offset-free head-only scoring unchanged.
- **N37-CPU (Slice 30 — Candle profiling/tuning, completed with defaults
  unchanged):** Callers need measured, identity-preserving CPU embedding
  throughput/latency receipts without silent vector drift. The bounded 4-setting
  × 3-store study completed with exact byte/L2 equivalence (`L2 = 0`), but
  promotion barriers (drain eligibility, mixed CE burst p95, null memory
  ceiling) stayed explicit, so no production default or model identity changed.
- **N37-EVIDENCE (Slice 40A — exact evidence packaging, shipped):** SDK callers
  need bounded prompt excerpts whose rendered bytes map exactly to immutable
  resolved source revision/ranges, without confusing presentation labels, CE
  artifact-body spans or packaging with authorization or answer quality. The
  stateless helper remains independent of grouped retrieval.
- **N37-GROUP (Slice 40B — O4 group-aware bounded grouping, shipped):** Callers
  need useful group diversity over typed declared property keys (`CollapseOptions`,
  active-only CPV authority, bounded key/candidate memory, truthful
  `domain_complete` / `stop_reason` / `source_domains_complete` completion)
  before arm/fusion/CE truncation, without claiming unconditional exhaustive
  Exact-mode guarantees ([`ADR-0.8.37-group-aware-bounded-grouping.md`](adr/ADR-0.8.37-group-aware-bounded-grouping.md)).
- **N37-THIN (Slice 50 — compatible precomputed query input, shipped):** Callers
  opening an existing supported default-profile dense store with
  `EmbedderChoice::None` need to supply a compatible `QueryVectorInput`
  (`384`-d `uncentered_normalized_f32`) for provider-free dense/hybrid search
  with zero embedder loads or mutations, cryptographic frozen/evidence/MCP
  binding, and fail-closed validation (loaded `QueryOnly` mode remains excluded
  by `R2`/`seq-421`; [`ADR-0.8.28-vector-compatibility-open-policy.md`](adr/ADR-0.8.28-vector-compatibility-open-policy.md)
  Slice 50 amendment).
- **N37-GRAPH & empirical checkpoints (Slice 60 — non-blocking dispositions, no
  engine feature added):** Adapter-first graph (`60A` -> `INCONCLUSIVE`),
  span attribution/packaging (`60B-1` -> packaging `PASS`, answer-quality
  `UNAVAILABLE` at `$0`), R3 risk/coverage (`60B-2` -> primary `win_4`
  `INCONCLUSIVE`, diagnostic `win_2` `PASS`, no engine abstention verdict),
  10k/300s readiness (`60C` -> `UNMET`, `7,808/10,000` at `300.00s`), and
  standalone int8 ORT pilot (`60D` -> `UNAVAILABLE`,
  `NO_GO_FOR_0_8_37_PRODUCTION_INTEGRATION`) closed honestly without modifying
  product code.
- **N37-QUAL (Slice 70 — integrated qualification & CUDA policy closure,
  pre-publish ready):** Maintainers and consumers need an audited lockstep
  `0.8.37` surface (preserving Axis E `0.8.0`, private Inspector `0.3.0`, and
  dynamic Tegra tarball exceptions), traced `Need -> REQ -> AC -> Test`
  alignment, clean local (`agent-verify.sh`, `AGENT_LONG=1`, 2-core stress,
  local RTX 3090 CUDA `12.6`) and cross-OS `CI` (`49263286768`) verification,
  and an explicit CUDA policy disposition (`seq-441` owner-ratified retention
  of `ADR-0.8.28` CUDA `12.6` in `0.8.37`, moving CUDA `13.0` decisions/lane
  scoping to `0.8.39`).

## 0.8.38 release needs

- **N38-RO (Cross-process read-only coexistence — `PR-08`, `ADR #108`):**
  Operators and applications running one active FathomDB writer need concurrent
  cross-process read-only handles (`Engine::open_readonly` / `openReadonly`)
  for live out-of-process CLI `fathomdb doctor safe-export` and read-only
  diagnostic verbs as well as concurrent read-only `fathomdb-mcp` servers,
  without weakening single-writer exclusion, offline maintenance exclusion,
  symlink/reparse safety, read-only directory support, or GDPR telemetry
  guarantees.
- **N38-REP (Stage 1 single-writer replication & GDPR reconciliation — `PR-03`
  Phase B, `ADR #109`):** Operators running single-writer production stores
  need both verified portable `Engine::backup` (`VACUUM INTO` + `.sha256` +
  `doctor verify-export`) snapshots and an opt-in Litestream-compatible WAL
  mode (`WalReplicationMode::ExternalLitestream`) that explicitly reconciles
  external WAL shipping with `PRAGMA secure_delete = ON` +
  `PhysicalErasurePolicy::ExplicitMaintenance` physical-erasure guarantees,
  avoids silent uncheckpointed-WAL close hazards, and exposes deterministic
  WAL-growth health visibility.
- **N38-WAL (Bounded post-`drain()` & bulk-ingest WAL footprint — `0.8.35`
  Finding #2, `ADR #109`):** Applications performing bulk writes and `drain()`
  need bounded steady-state `-wal` growth via coordinated non-blocking
  checkpointing without regressing single-write latency, `AC-018` drain
  budgets, concurrent `open_readonly` readers, or opt-in external WAL
  replication.

## 0.8.39 release needs (published `v0.8.39`, `15f0e9fdd`)

- **N39-OBS (`PR-14`, `ADR #110`):** Operators and applications need low-latency
  observability (`engine.metrics_snapshot()`, `CounterSnapshot.errors_by_code`,
  opt-in `QueryTrace.timings_ms` and `GraphFrontierStats`), typed error
  categories (`ErrorCategory` / `is_retryable()`), zero-echo
  `WriteValidationError.{field, reason}`, and SDK ergonomics (`py.typed`,
  Python context manager, TypeScript `Symbol.asyncDispose`).
- **N39-FILTER-CAT (`ADR #111`, `ADR #112`):** Applications need bounded `F3`
  property predicates (`in` and `and`/`or` groups pushed down to Path A attrs)
  and snapshot-consistent metadata discovery (`read.catalog()`).
- **N39-GRAPH-PAG (`1F`, `ADR #113`):** High-fanout graph callers need truthful
  truncation reporting (`complete`, `truncation_reason`, `cte_cap = 2500`) and
  authenticated `fdbgc1.` keyset pagination across `graph.neighbors` and
  `graph.expand`.
- **N39-DIST-CPU (`PR-10`, `ADR #114`, `ADR #115`):** Non-Python CLI users need
  prebuilt `fathomdb` binaries and a clean `Node 24 LTS + Node 26 LTS` support
  window, alongside opt-in `CpuBatchPacingConfig` (`enabled = false` default /
  Slice `53` `PART A: DEFERRED`).

## 0.8.40 release needs (`seq-460`)

- **N40-SCALE (Workstream A, `1F` / `1H-2`):** Operators and code-intelligence
  workloads need verified interactive latency, truthful pagination, bounded
  `status()`/integrity execution, and indexed `EXPLAIN QUERY PLAN` seeks at
  `100k` nodes / `1M` bodyless edges / `100k` active 384-d vectors without
  Cypher or analytical query bloat.
- **N40-RETENTION (Workstream A, `1F` / `1H-2`):** Workloads with high revision
  churn need predictable vector scan latency and bounded disk footprint under
  `100k` active + `1M–2M` superseded vectors, including default-on unchanged-body
  vector reuse (`P3`), opt-in `ActiveOnly` vector retention with real storage
  reclamation (`P2`), and chunk-level `active_head_count` skipping (`P1`) while
  keeping canonical/Git text history and physical GDPR erasure guarantees intact.
- **N40-PCHUNK (Workstream B, `1E`):** Callers storing multi-hundred-chunk
  documents need scored passage text cleanly separated from non-scored metadata
  and `O(1)`-op atomic multi-chunk save/supersede/retirement
  (`ActuationOperationV1::ActivateStagedSource`) without orphaned child passages,
  scope-wide dense search disabling, or broken provenance spans.
- **N40-QUAL (Governance & single additive migration):** Maintainers need a
  single additive Schema `41 -> 42` migration (`S42-SCALE-RETENTION`, zero
  table rebuilds, zero `INSERT…SELECT`), golden Schema `41` upgrade coverage,
  CUDA `12.6` unchanged, `1G` MkDocs overhaul held for `0.8.41`, and
  quality-roadmap-aligned verification.
