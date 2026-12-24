---
title: FathomDB 0.8.39 Slice 72 Plan — SDK Micro-Parity, Smoke Parity, Slice 30 Test Tightenings, and Checklist Sync
status: APPROVED
slice: 72
short_name: SDK-MICRO-PARITY-SMOKE-AND-CHECKLIST
target_release: 0.8.39
adrs:
  - ADR-0.8.39-low-latency-observability-and-error-ergonomics (#110)
  - ADR-0.8.39-f3-property-predicate-in-and-bounded-or (#111)
  - ADR-0.8.39-governed-read-catalog (#112)
  - ADR-0.8.39-graph-neighbor-pagination (#113)
ledger_authority: seq-457
date: 2026-12-24
---

# Slice 72 Plan — `SDK-MICRO-PARITY-SMOKE-AND-CHECKLIST` (`seq-457`)

> **Status:** `DRAFT` (planning-only artifact; zero source, test, script, interface, or release-state edits made). Every anchor below is verified against `dev/0.8.39` `HEAD` (`d288bb7ad`, post-Slice `52`). Because Slice `72` depends on Slices `60`, `64`, and `68`, re-verify `HEAD` line anchors (especially CLI doctor verb count `21 -> 23` after Slice `60`) and pass independent adversarial review before starting TDD RED.

---

## 1. Scope, Dependencies & Non-Goals

### 1.1 Dependencies

- Slice `60` (`CLI-INSPECTION-AND-ERROR-ERGONOMICS`) — advances `fathomdb doctor` verbs from `21` to `23` (adding `catalog` and `metrics`).
- Slice `64` (`MCP-F3-PREDICATES-AND-PARITY`) — locks MCP `F3` predicates, opt-in trace timings/frontier, and static `WriteValidation` detail while keeping `7`/`9` tools.
- Slice `68` (`INSPECTOR-0839-PARITY`) — completes `fathomdb-inspector` `0.8.39` parity.

### 1.2 Locked Scope (`seq-457`, `+0` Governed-Surface Pin Updates)

1. **Pure-language `HistogramSnapshot` quantile parity (`telemetry.rs:89-110`):**
   - **Python:** Add pure-Python method `HistogramSnapshot.percentile_upper_us(self, p: float) -> int | None` on the frozen dataclass in `src/python/fathomdb/types.py:2280-2288`, with **zero** `src/python/fathomdb/_fathomdb.pyi`, `fathomdb-py`, or `native_stub_sha256` churn. Record the two public method declarations (`fathomdb.HistogramSnapshot.percentile_upper_us` and `fathomdb.types.HistogramSnapshot.percentile_upper_us`) in `src/python/tests/python_surface_additions.json`.
   - **TypeScript:** Export pure helper `histogramPercentileUpperUs(snapshot: HistogramSnapshot, p: number): number | null` from `src/ts/src/open.ts` and re-export from `src/ts/src/index.ts`, adding `"histogramPercentileUpperUs"` to `PACKAGE_NON_COMMAND` in `src/ts/tests/sdk-surface-parity.test.ts:25-42` (zero `fathomdb-napi`, `src/ts/src/binding.ts`, or `instrumentation.ts` churn; zero breaking change to `export interface HistogramSnapshot` structural object literals).
   - **Docs:** Document both helpers in `dev/interfaces/python.md` (`20,437 B` -> wide headroom below `51,200 B` cap) and `dev/interfaces/typescript.md` (`21,384 B` -> wide headroom below `51,200 B` cap).
2. **`0.8.39` release-smoke parity with `scripts/release/smoke/registry-sdk.rs`:**
   - Upgrade `scripts/release/smoke/registry-python.py`, `scripts/release/smoke/registry-node.mjs`, and `scripts/release/smoke/installed-graph-evidence.mts` to cover `metrics_snapshot()`/`metricsSnapshot()` + quantile helper, `read.catalog()`, `F3` predicates (`in` + bounded `or`), `1F` `graph.neighbors`/`graph.expand` pagination (`complete == false`, `truncation_reason == "result_limit"`, `next_cursor`, root `schema_version == 2`), `ErrorCategory`/`is_retryable()`, static zero-echo `WriteValidationError`, and `Engine.open_readonly`/`openReadonly`, **without touching any `0.8.38` version pins** and **without breaking existing `test_smoke_scripts.sh` or `test_native_artifact_runtime_validation.sh` contracts**.
3. **Slice `30` non-blocking test tightenings (`dev/plans/0.8.39/slice-30/status.md:45-46`):**
   - Python: add `done = threading.Event()` synchronization in `test_logging_subscriber_drop_on_full_tracks_dropped_events` (`src/python/tests/test_slice30_observability.py:347-378`, `assert delivered > 0` at line `378`).
   - TypeScript: make drop-on-full saturation deterministic so `snap.droppedEvents > 0` is strictly asserted in `src/ts/tests/slice30-observability.test.ts:368-387`.
4. **Sync stale counts in `dev/design/cross-cutting-change-checklist.md`:**
   - Update every verified stale count at lines `:84, :93, :102-104, :109-110, :112, :137, :139` plus record the post-Slice-`60` CLI doctor verb count (`23`) at `:68` (verify against `HEAD` post-Slice-`60`).

### 1.3 Explicit Non-Goals

- No new governed operations, error classes, or changes to `src/conformance/*.json` / `scripts/governed-surface-pin.json` (`+0` pin; remains `66` live ops / `110` allowlist / `5` core / `5` recovery_denylist / `2` runtime_controls / `50` errors).
- No Rust ABI, `fathomdb-engine`, `fathomdb-py`, `_fathomdb.pyi`, `native_stub_sha256`, `fathomdb-napi`, or `src/ts/src/binding.ts` edits.
- No `0.8.39` version bump, `check-public-doc-truth.py` target flip, or public README/docs banner update (owned by Slice `80`).
- No `Cargo.lock` or `package-lock.json` edits.
- No mocked databases in smoke or integration tests.
- No edits to `scripts/release/smoke/smoke-pypi-wheel.{sh,ps1}`, `smoke-npm-package.{sh,ps1}`, or `smoke-local-native-artifacts.{sh,ps1}` unless strictly required by `installed-graph-evidence.mts` (see §2.2 `check-installed-types.mjs` trap).

### 1.4 Triage of Slice `52` Non-Blocking Nits (`slice-52/status.md:42-43`)

**Recommendation: Leave both Slice `52` nits to Slice `75` (`ALMOST-ESCAPE-HUNT`)** rather than folding them into Slice `72`.

| Item | Verified Anchor at `d288bb7ad` | Exact Root Cause / Fix Sketch | Owner |
| --- | --- | --- | --- |
| `cli_dl_match` YAML regex tightening | `scripts/check-release-contract-truth.py:634-638` | `r"uses: actions/download-artifact@[^\n]+\n(.*?pattern: cli-release-\*)"` with `re.DOTALL` can cross YAML step boundaries (`\n      -` list item prefix). Restrict body to a single step item + add negative fixture in `scripts/tests/test_release_contract_truth.sh`. | Slice `75` |
| `0o644` mode before `os.replace` | `scripts/release/package-cli-binary.sh:191-200` | `tempfile.NamedTemporaryFile` defaults to `0o600`, so `.tar.gz`/`.zip` and `.sha256` inherit `0o600`. Add `os.chmod(tmp_archive_path, 0o644)` and `os.chmod(tmp_sha_path, 0o644)` before `os.replace(...)` + assert mode in `scripts/tests/test_package_cli_binary.sh`. | Slice `75` |
| Live Windows `win32-x64-msvc` rehearsal | `slice-52/status.md:42` | Confirm `$GITHUB_PATH` prepend and LF `.sha256` output on real `windows-latest` runner before tagging. | Slice `75` / `80` |

Rationale: `seq-457` locks Slice `72` to SDK micro-parity, smoke parity, Slice `30` test tightenings, and checklist sync. Folding the two packaging nits in would pull `4` unrelated release-packaging files into Slice `72`; Slice `75` already owns release-script adversarial hardening.

---

## 2. Ground-Truth Findings & Verified Design at `d288bb7ad`

### 2.1 `HistogramSnapshot` Representation & Exact Rust Algorithm

**Verified representations:**

- **Rust (`src/rust/crates/fathomdb-engine/src/telemetry.rs:9, 75-111`):** `LATENCY_HISTOGRAM_BUCKETS = 24`; `HistogramSnapshot { count: u64, sum_us: u64, max_us: u64, buckets: [u64; 24] }`; `pub fn percentile_upper_us(&self, p: f64) -> Option<u64>`.
- **Python (`src/python/fathomdb/types.py:2280-2288`):** `@dataclass(frozen=True) class HistogramSnapshot` with `count: int = 0`, `sum_us: int = 0`, `max_us: int = 0`, `buckets: tuple[int, ...] = (0,) * 24`. Constructed by `_map_histogram_snapshot()` (`src/python/fathomdb/_sdk_instrumentation.py:58-64`). Raw native `_fathomdb.HistogramSnapshot` (`src/python/fathomdb/_fathomdb.pyi:311-315`) is **not** modified; `native_stub_sha256` (`4f3939dbb5bff1f0616cdc3520d1d7d9bcf7f946d9c2d1421d1e7b7f8a2f7dac`) stays untouched.
- **TypeScript (`src/ts/src/open.ts:515-520`):** Plain structural `export interface HistogramSnapshot { readonly count: number; readonly sumUs: number; readonly maxUs: number; readonly buckets: readonly number[]; }`, re-exported inside the `export { ... } from "./open.js"` block in `src/ts/src/index.ts:182-210` (line `206`), and passed through verbatim in `src/ts/src/instrumentation.ts:95-98` from N-API `i64` fields (`src/rust/crates/fathomdb-napi/src/types.rs:14-31`, `src/ts/src/binding.ts:935`).
  - **Why standalone helper `histogramPercentileUpperUs(snapshot, p)` instead of mutating `HistogramSnapshot` into a class:** Making `percentileUpperUs` a required method on `HistogramSnapshot` breaks every plain object literal `{ count, sumUs, maxUs, buckets }` and requires changing `export type` to a value export plus wrapping all 4 histograms inside `instrumentation.ts`. A pure exported function matches the existing repository convention (`snippetFor`, `isKnownEmbedderEvent`, `mapOpenReport`, `validateGraphExpandResult` in `sdk-surface-parity.test.ts:25-42`).

**Exact Rust 1:1 semantics (`src/rust/crates/fathomdb-engine/src/telemetry.rs:89-110`):**

```rust
pub fn percentile_upper_us(&self, p: f64) -> Option<u64> {
    if self.count == 0 || !p.is_finite() || !(0.0..=1.0).contains(&p) {
        return None;
    }
    let target = if p <= 0.0 {
        1
    } else {
        ((p * (self.count as f64)).ceil() as u64).clamp(1, self.count)
    };
    let mut cumulative: u64 = 0;
    for (idx, &bucket_count) in self.buckets.iter().enumerate() {
        cumulative = cumulative.saturating_add(bucket_count);
        if cumulative >= target {
            return Some(if idx == LATENCY_HISTOGRAM_BUCKETS - 1 {
                self.max_us.max(32u64 << (LATENCY_HISTOGRAM_BUCKETS - 2))
            } else {
                32u64 << idx
            });
        }
    }
    Some(self.max_us)
}
```

**24-bucket upper-bound table (`LATENCY_HISTOGRAM_BUCKETS = 24`):**

| Bucket `idx` | Range (`µs`) | Returned exclusive upper bound (`µs`) |
| --- | --- | --- |
| `0` | `[0, 32)` | `32` (`32 * 2^0`) |
| `1` | `[32, 64)` | `64` (`32 * 2^1`) |
| `2..=21` | `[32 * 2^(i-1), 32 * 2^i)` | `32 * 2^i` (`128` .. `67,108,864`) |
| `22` | `[67,108,864, 134,217,728)` | `134,217,728` (`32 * 2^22`) |
| `23` (overflow) | `[134,217,728, +inf)` | `max(max_us, 134,217,728)` |

**Critical parity & edge-case rules:**

1. **`p` domain is `0.0..=1.0`, NOT `0..=100`:** `p < 0.0`, `p > 1.0` (including `50.0`, `100.0`), `NaN`, `+Inf`, and `-Inf` all return `None` / `null`.
2. **`p = -0.0`:** Finite and satisfies `0.0 <= -0.0 <= 1.0` and `-0.0 <= 0.0`, so `target = 1` (matches Rust).
3. **Empty / non-positive / malformed snapshot guard (`count <= 0`, `len(buckets) != 24`, negative bucket):** Returns `None` / `null` when `count <= 0` (also preventing signed `count < 0` from returning `32`), or when `len(buckets) != 24` or any `bucket_count < 0`. Also guard `isinstance(p, bool)` and catch `OverflowError` on huge Python ints (`float(p)` / `math.isfinite(10**400)`).
4. **Target calculation & clamping:** `target = 1` if `p <= 0.0`, else `clamp(ceil(p * float(count)), 1, count)`.
   - In Python: add `import math` to `src/python/fathomdb/types.py` (currently has zero `math` imports); convert `p` safely via `float(p)` (catching `OverflowError` -> `None`), reject `isinstance(p, bool)`, non-finite `p`, `p < 0.0`, `p > 1.0`, `self.count <= 0`, `len(self.buckets) != 24`, or any negative bucket count.
   - Clamp `target = min(max(math.ceil(p * float(self.count)), 1), self.count)` matches Rust `((p * count as f64).ceil() as u64).clamp(1, count)` including `count = 2**64 - 1`.
5. **JS 32-bit shift safety:** Use `32 * 2 ** idx` (and constant `OVERFLOW_BUCKET_FLOOR_US = 134_217_728`) in TypeScript rather than `32 << idx` to avoid signed-int32 lint hazards, and use `snapshot.buckets[idx] ?? 0` (avoiding `!`). Guard `snapshot.count <= 0 || !Number.isFinite(snapshot.count) || snapshot.buckets.length !== 24` and negative/non-finite bucket entries -> `null`.
6. **Bucket-23 ceiling & boundary:** `idx == 22` returns `134_217_728`; `idx == 23` returns `max(max_us, 134_217_728)` (so if a synthetic bucket-23 snapshot has `max_us = 10` it returns `134_217_728`, and if `max_us = 500_000_000` it returns `500_000_000`).
7. **Inconsistent synthetic snapshot (`sum(buckets) < target`):** Loop exits without hitting `cumulative >= target` -> returns `max_us` (matches Rust line `109`).
8. **Python surface signature format:** Verify exact `inspect.signature` string against `src/python/tests/test_slice130_package_boundary.py` (`python-method` format: `"def percentile_upper_us(self, p: float) -> int | None"` — check exact spacing/quotes when adding to `src/python/tests/python_surface_additions.json`).

**Exact Python implementation (`src/python/fathomdb/types.py:2280-2288`, adding `import math` at top of file):**

```python
_LATENCY_HISTOGRAM_BUCKETS = 24
_HISTOGRAM_OVERFLOW_FLOOR_US = 32 << (_LATENCY_HISTOGRAM_BUCKETS - 2)  # 134_217_728


@dataclass(frozen=True)
class HistogramSnapshot:
    """Fixed 24-bucket power-of-2 microsecond latency histogram (`ADR-0.8.39 #110`)."""

    count: int = 0
    sum_us: int = 0
    max_us: int = 0
    buckets: tuple[int, ...] = (0,) * 24

    def percentile_upper_us(self, p: float) -> int | None:
        """Return the exclusive upper bound in microseconds for quantile ``p`` in ``0.0..=1.0``.

        Matches Rust ``fathomdb_engine::telemetry::HistogramSnapshot::percentile_upper_us``.
        Returns ``None`` when ``count <= 0``, ``buckets`` is malformed (not 24 non-negative
        counts), or ``p`` is a ``bool``, non-finite, or outside ``0.0..=1.0``.
        For the overflow bucket (index ``23``), returns ``max(max_us, 134_217_728)``.
        """
        if (
            self.count <= 0
            or isinstance(p, bool)
            or len(self.buckets) != _LATENCY_HISTOGRAM_BUCKETS
        ):
            return None
        try:
            pf = float(p)
        except OverflowError:
            return None
        if not math.isfinite(pf) or pf < 0.0 or pf > 1.0:
            return None
        if any(b < 0 for b in self.buckets):
            return None
        target = 1 if pf <= 0.0 else min(max(math.ceil(pf * float(self.count)), 1), self.count)
        cumulative = 0
        for idx, bucket_count in enumerate(self.buckets):
            cumulative += bucket_count
            if cumulative >= target:
                if idx == _LATENCY_HISTOGRAM_BUCKETS - 1:
                    return max(self.max_us, _HISTOGRAM_OVERFLOW_FLOOR_US)
                return 32 << idx
        return self.max_us
```

**Exact TypeScript implementation (`src/ts/src/open.ts` near `HistogramSnapshot:515-520`, re-exported in `src/ts/src/index.ts`):**

```ts
const LATENCY_HISTOGRAM_BUCKETS = 24;
const HISTOGRAM_OVERFLOW_FLOOR_US = 134_217_728; // 32 * 2^22

/**
 * Return the exclusive upper bound in microseconds for quantile `p` (`0.0..=1.0`),
 * matching Rust `HistogramSnapshot::percentile_upper_us`. Returns `null` when
 * `snapshot.count <= 0`, `snapshot.buckets` is not 24 non-negative finite counts,
 * or `p` is non-finite or outside `0.0..=1.0`. For the overflow bucket (`23`),
 * returns `Math.max(snapshot.maxUs, 134_217_728)`.
 */
export function histogramPercentileUpperUs(
  snapshot: HistogramSnapshot,
  p: number,
): number | null {
  if (
    !Number.isFinite(snapshot.count) ||
    snapshot.count <= 0 ||
    snapshot.buckets.length !== LATENCY_HISTOGRAM_BUCKETS ||
    !Number.isFinite(p) ||
    p < 0 ||
    p > 1
  ) {
    return null;
  }
  for (let idx = 0; idx < LATENCY_HISTOGRAM_BUCKETS; idx += 1) {
    const b = snapshot.buckets[idx] ?? -1;
    if (!Number.isFinite(b) || b < 0) {
      return null;
    }
  }
  const target =
    p <= 0 ? 1 : Math.min(Math.max(Math.ceil(p * snapshot.count), 1), snapshot.count);
  let cumulative = 0;
  for (let idx = 0; idx < LATENCY_HISTOGRAM_BUCKETS; idx += 1) {
    cumulative += snapshot.buckets[idx] ?? 0;
    if (cumulative >= target) {
      return idx === LATENCY_HISTOGRAM_BUCKETS - 1
        ? Math.max(snapshot.maxUs, HISTOGRAM_OVERFLOW_FLOOR_US)
        : 32 * 2 ** idx;
    }
  }
  return snapshot.maxUs;
}
```

### 2.2 Smoke Parity Matrix (`registry-sdk.rs` Reference)

Reference: `scripts/release/smoke/registry-sdk.rs:59-290`.

| Check | `registry-sdk.rs` | `registry-python.py` (stdlib + installed `fathomdb`, `-I` isolated!) | `registry-node.mjs` (pure ESM `.mjs`, no `tsc`) | `installed-graph-evidence.mts` (`tsc --strict --noEmit`) |
| --- | --- | --- | --- | --- |
| Existing `test_smoke_scripts.sh` markers | `engine.backup(`, `engine.compact(`, `.with_migrate(` | **Preserve:** `Engine.open`, `engine.close()`, `"source_id": "smoke:pypi-wheel"`, `engine.backup(`, `engine.compact(`, `migrate_backup_dir=` | **Preserve:** `Engine.open`, `await engine.close()`, `sourceId: "smoke:npm-package"`, `await engine.backup(`, `await engine.compact(`, `migrateBackupDir` | **Preserve:** `GraphEvidenceResolveRequestV1` (`test_native_artifact_runtime_validation.sh:427` negative control!) |
| `metrics_snapshot()` + quantile helper | `:232-235` | `metrics = engine.metrics_snapshot()`, assert `len(metrics.write_commit.buckets) == 24`, `metrics.storage_gauges_available is True`; in `write` phase (after writes) assert `isinstance(metrics.write_commit.percentile_upper_us(0.5), int)` and `percentile_upper_us(float("nan")) is None`; in `reopen` phase (before any write) assert `metrics.write_commit.percentile_upper_us(0.5) is None` | `metrics = await engine.metricsSnapshot()`, assert `metrics.writeCommit.buckets.length === 24`, `metrics.storageGaugesAvailable === true`; in `write` phase (after writes) assert `typeof histogramPercentileUpperUs(metrics.writeCommit, 0.5) === "number"` and `histogramPercentileUpperUs(..., Number.NaN) === null`; in `reopen` phase (before any write) assert `histogramPercentileUpperUs(metrics.writeCommit, 0.5) === null` | Type-check `MetricsSnapshot`, `HistogramSnapshot`, `histogramPercentileUpperUs`, `engine.metricsSnapshot()` |
| Static zero-echo `WriteValidationError` + `ErrorCategory`/`is_retryable` | `:236-248` (`write(&[])` -> `field: Some("batch")`, `reason: "empty_batch"`, `ErrorCategory::Caller`, `!is_retryable()`) | Import `from fathomdb.errors import WriteValidationError` (not top-level `__init__`); catch `WriteValidationError` on `engine.write([])`; assert `field == "batch"`, `reason == "empty_batch"`, `category is ErrorCategory.CALLER`, `is_retryable() is False` | `assert.rejects(() => engine.write([]))` -> `WriteValidationError`, `field === "batch"`, `reason === "empty_batch"`, `category === "caller"`, `isRetryable() === false` | Type-check `ErrorCategory`, `WriteValidationError` (`.field`, `.reason`, `.category`, `.isRetryable()`) |
| `read.catalog()` | `:265-268` (`schema_version == 1`, `db_schema_version == 41`, `exact == true`) | `cat = read.catalog(engine)`, assert `cat.schema_version == 1`, `cat.db_schema_version == 41`, `cat.exact is True` | `cat = await read.catalog(engine)`, assert `cat.schemaVersion === 1`, `cat.dbSchemaVersion === 41`, `cat.exact === true` | Type-check `read.catalog`, `CatalogV1` |
| `F3` predicates (`in` + bounded `or`) | `:269-272` | Declare `filterable` projections for `"tag"` and `"n"` (`entity_class="node"`, `roles=frozenset({"filterable"})`) via `engine.configure_projections(...)` in `write` phase, seed matching + non-matching nodes, and execute `search_text_only` with `PropertyOrGroup(predicates=(PropertyInPredicate(key="tag", values=("a",)), PropertyPredicate(key="n", op="eq", value=1)))` verifying exact hit filtering (avoids `InvalidFilterError` from `filter.rs:518-527`) | Declare `filterable` projections for `"tag"` and `"n"` (`entityClass: "node"`, `roles: ["filterable"]`) via `await engine.configureProjections(...)` in `write` phase, seed matching + non-matching nodes, and execute `searchTextOnly` with `{ filter: { propertyPredicates: [{ op: "or", predicates: [{ key: "tag", op: "in", values: ["a"] }, { key: "n", op: "eq", value: 1 }] }] } }` verifying exact hit filtering | Type-check `PropertyPredicateExpr`, `PropertyInPredicate`, `PropertyOrGroup` |
| `1F` `graph.neighbors` + `graph.expand` pagination | `:59-161` (`55` neighbors, `limit=50`, `2` pages, `complete == false`, `truncation_reason == ResultLimit`, `next_cursor`, `expand` `schema_version == 2`) | Seed `registry-smoke:graph-root` + `55` neighbors in `write` phase; verify `2` pages on both `write` & `reopen`, `fdbgc1.` cursor prefix, `schema_version == 2` on `graph.expand`, `complete is False`/`True`, `truncation_reason == "result_limit"`/`None` | Same `55`-neighbor fixture in `write` phase (note `graph.neighbors` takes `{ limit: 50, cursor }` as the **6th** positional argument, with `view = undefined` as 5th per `src/ts/src/graph.ts:1284-1291`); verify `2` pages on both `write` & `reopen`, `fdbgc1.` prefix, `schemaVersion === 2` on `graph.expand`, `complete === false`/`true`, `truncationReason === "result_limit"`/`null` | Type-check `graph.neighbors` (`NeighborsOptions.cursor`, `GraphNeighborsPageV1`, `GraphTruncationReasonV1`), `graph.expand` (`GraphExpandRequestV1.cursor`, `GraphExpandResultV1` `schemaVersion: 2`) |
| `Engine.open_readonly` / `openReadonly` in `reopen` phase | `:274-282` | `ro = Engine.open_readonly(store, use_default_embedder=False)`, assert `ro.is_readonly is True` (property, not method!), `read.get(ro, record_id).body == body`, `read.catalog(ro).db_schema_version == 41`, `ro_cat.namespace_counts.nodes == cat.namespace_counts.nodes` | `ro = await Engine.openReadonly(store, { useDefaultEmbedder: false })`, assert `ro.isReadonly === true` (property, not method!), `(await read.get(ro, "source"))?.body === sourceBody`, `roCat.dbSchemaVersion === 41`, `roCat.namespaceCounts.nodes === cat.namespaceCounts.nodes` | Type-check `Engine.openReadonly` |

**Traps verified for smoke scripts:**

1. **`registry-python.py` runs with `python -I`** (`smoke-pypi-wheel.sh:130-131`): stdlib + installed `fathomdb` imports only.
2. **`check-installed-types.mjs:17-20` passes `--target ES2022` with NO `--lib ESNext.Disposable`:** Do **not** put `await using` syntax in `installed-graph-evidence.mts` unless `check-installed-types.mjs` adds `--lib ES2022,ESNext.Disposable`; either avoid `await using` in the `.mts` fixture (note `Symbol.asyncDispose` itself requires `ESNext.Disposable`) or pass `--lib ES2022,ESNext.Disposable` in `check-installed-types.mjs` (verify `test_native_artifact_runtime_validation.sh:419-439` passes). Prefer explicitly checking `tsc` before assuming.
3. **Never test updated `registry-python.py` / `registry-node.mjs` against published `0.8.38` registry packages** — those scripts validate the candidate `0.8.39+` wheel/package being built/published. Verify locally against the checkout-owned `.venv` wheel and built `src/ts` package, leaving all `0.8.38` version pins untouched.
4. **Update `scripts/tests/test_smoke_scripts.sh` assertions** cleanly only to add coverage for the new `0.8.39` checks (never delete existing checks).

### 2.3 Slice `30` Test Tightenings (Verified `d288bb7ad` Anchors)

Note the line-number drift from `dev/plans/0.8.39/slice-30/status.md:45-46` (measured at `d288bb7ad`):

1. **Python (`src/python/tests/test_slice30_observability.py:347-378`; `status.md:46` cited `:193`, which at `d288bb7ad` is blank right after `assert err.is_retryable() is False` at `:192`):**
   - Add `done = threading.Event()`.
   - In `BlockingHandler.emit()`, set `done.set()` immediately after `delivered += 1`.
   - Keep `gate.set()` and `logger.removeHandler(handler)` in `finally:`, then right **after** `finally:` (immediately before `assert delivered > 0` at line `378`) wait `assert done.wait(timeout=5.0), "BlockingHandler must complete emit()"` — never masking a primary failure inside `try:`.
   - Eliminates the race where the main thread reads `delivered` before the background delivery thread resumes from `gate.wait(timeout=5.0)` and increments `delivered`.
2. **TypeScript (`src/ts/tests/slice30-observability.test.ts:368-387`; `status.md:45` cited `:403-422`):**
   - Currently registers a non-blocking `() => { delivered += 1; }` callback and asserts the weak disjunction `delivered > 0 || snap.droppedEvents > 0` plus tautology `snap.droppedEvents >= 0`.
   - **Deterministic saturation fix:** `src/rust/crates/fathomdb-napi/src/subscriber.rs:21,60-63,218-251,272-285` uses `Mutex<Queue>` + `VecDeque<Value>` (`CAPACITY = 4096`, `DRAIN_BATCH = 64`) with non-blocking `try_lock()` and releases the lock before `call_listener()`. On the *first* callback invocation only (`if (!blocked) { blocked = true; Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 500); }`), synchronously pause the JS thread (verified working on main thread in Node `v24.19.0` & `v26.13.0`, zero `TypeError`, zero deadlock) while a larger concurrent batch (`>= 3_500` `engine.search("seed")` calls -> `>= 7_000` events, >`1.7×` capacity) runs on Tokio. Wait for `await Promise.all(batch)`, read `const snap = await engine.metricsSnapshot()`, and assert **strictly** `assert.ok(delivered > 0)` and `assert.ok(snap.droppedEvents > 0)`. Verify 20 consecutive passes under `taskset -c 0,1`.

### 2.4 `dev/design/cross-cutting-change-checklist.md` Count Audit (`d288bb7ad`)

Every count below was verified directly against `HEAD` files:

| Line(s) | Current Text | Actual `HEAD` Value (`d288bb7ad`) | Ground-Truth Source | Action in Slice `72` |
| --- | --- | --- | --- | --- |
| `:27` | `Shared error taxonomy (50)` | `50` | `fathomdb-sdk/tests/surface.rs:291`, `dev/design/errors.md:240` | Keep |
| `:34-37` | `SCHEMA_VERSION (41)`, `TABLE_MANIFEST (40 tables: 36 regular + 4 FTS5 virtual; 20 visibility-trigger tables / 60 triggers)` | `41`, `40`, `36 + 4`, `20 / 60` | `fathomdb-schema/src/lib.rs:22`, `schema/manifest.rs:69,105,110`, `schema/README.md:50-54` | Keep |
| `:60-61` | `20-table / 60-trigger classification (8 scope-bearing, 5 row-owned, 7 global metadata)` | `8 + 5 + 7 = 20` (`manifest.rs` collapses Class 2 + 3 into `GlobalStruct = 12`) | `fathomdb-schema/src/schema/migrations.rs:413-428` | Keep |
| `:68` | `src/rust/crates/fathomdb-cli/src/cli/{migrate,doctor}.rs` (`migrate` and `doctor`) | `21` at `d288bb7ad` -> **`23` post-Slice-`60`** (`catalog` + `metrics`) | `fathomdb-cli/src/cli/args.rs`, `fathomdb-cli/src/lib.rs:11`, `non-engine-parity-audit.md:55` | Update to mention `23` doctor verbs (verify exact `HEAD` count post-Slice-`60`) |
| `:84` | `` `GOVERNED_SURFACE_ALLOWLIST` `63` types `` | **`78`** | `fathomdb/tests/governed_surface.rs:281-285` | **Update `63` -> `78`** |
| `:86` | `` `SHARED_ERROR_CLASSES: [&str; 50]` `` | `50` | `fathomdb-sdk/tests/surface.rs:291` | Keep |
| `:93` | `` `64/64` assertion `` | **`66/66`** | `src/ts/tests/sdk-surface-parity.test.ts:100` | **Update `64/64` -> `66/66`** |
| `:102-104` | `63` live governed ops / `105` allowlist members, `runtime_controls = 2`, `49` shared error classes = `1` base + `48` leaf; `core = 5` and `recovery_denylist = 5` | **`66`** ops / **`110`** allowlist, `runtime_controls = 2`, **`50`** shared error classes = `1` base + **`49`** leaf; `core = 5`, `recovery_denylist = 5` | `governed-operation-parity.json` (`66`), `governed-surface-allowlist.json` (`110`, `5`, `5`, `2`), `governed-surface-pin.json`, `dev/design/errors.md:240-241` | **Update `63->66`, `105->110`, `49->50`, `48->49`** |
| `:109-110` | ``(`105`/`5`/`5`/`2`)`` and ``(`105`/`63`)`` | **`110`/`5`/`5`/`2`** and **`110`/`66`** | `scripts/tests/test_check_governed_surface_pin.sh:148,287`, `scripts/tests/test_check_sdk_surface_parity.py:170-171,411` | **Update `105->110`, `63->66`** |
| `:112` | `49` classes = `1` base + `48` leaf | **`50`** classes = `1` base + **`49`** leaf | `dev/design/errors.md:240-241` | **Update `49->50`, `48->49`** |
| `:137` | `` `SC-01`–`SC-10` `` | **`SC-01`–`SC-11`** | `fathomdb-mcp/src/config.rs`, `dev/interfaces/mcp.md` | **Update `SC-10` -> `SC-11`** |
| `:139` | `` `SC-01`–`SC-10` `` | **`SC-01`–`SC-11`** | `dev/interfaces/mcp.md` | **Update `SC-10` -> `SC-11`** |
| `:141-142` | `7` read + `2` write tools | `7` read + `2` write = `9` | `fathomdb-mcp/tests/field_census.rs:191,223` | Keep |

---

## 3. Exact Test Matrix (`HistogramSnapshot` Quantile Parity + Smoke + Slice `30`)

Every row below runs identically in **both** Python (`src/python/tests/test_slice30_observability.py`, including Hypothesis property test) and TypeScript (`src/ts/tests/slice30-observability.test.ts`):

| Case | Snapshot (`count`, `max_us`, `buckets`) | `p` | Expected (`Py` / `TS`) |
| --- | --- | --- | --- |
| Empty histogram | `count=0, max_us=0, all zeros` | `0.0`, `0.5`, `1.0` | `None` / `null` |
| Rust unit test parity (`telemetry.rs:644-657`) | `[10, 50, 1000]` -> `count=3, max_us=1000, b[0]=1, b[1]=1, b[5]=1` | `0.0` / `0.5` / `1.0` | `32` / `64` / `1024` |
| Negative / out-of-range `p` | `[10, 50, 1000]` | `-0.1`, `-0.0001`, `1.0001`, `1.1`, `50.0`, `100.0` | `None` / `null` |
| Non-finite `p` | `[10, 50, 1000]` | `NaN`, `+Inf`, `-Inf` | `None` / `null` |
| Signed zero `-0.0` | `[10, 50, 1000]` | `-0.0` | `32` / `32` |
| Exact bucket boundaries (`0..=22`) | Single sample in bucket `i` (`count=1, max_us=start_i, b[i]=1`) | `0.5`, `1.0` | `32 << i` (`32 * 2 ** i`), ending at `b[22] -> 134_217_728` |
| Overflow bucket `23` (floor dominates) | `count=1, max_us=10, b[23]=1` | `0.5`, `1.0` | `134_217_728` |
| Overflow bucket `23` (`max_us` dominates) | `count=1, max_us=500_000_000, b[23]=1` | `0.5`, `1.0` | `500_000_000` |
| Boundary `134_217_727` vs `134_217_728` | `b[22]=1, b[23]=1, count=2, max_us=200_000_000` | `0.5` / `1.0` | `134_217_728` / `200_000_000` |
| Inconsistent synthetic (`sum(buckets) < target`) | `count=5, max_us=777, b[0]=1` | `1.0` | `777` (`max_us` fallback) |
| Live real-DB snapshot | From `engine.metrics_snapshot().write_commit` after real write | `0.0`, `0.5`, `0.99`, `1.0` | Monotonic non-decreasing `int`/`number`, `>= 32`, `<= max(max_us, 134_217_728)` |
| Property test (Python Hypothesis; deterministic seeded sweep in TS) | Random 24-bucket non-negative counts with `count = sum(buckets) > 0` | `p1 <= p2` in `[0.0, 1.0]` | Monotonic `q(p1) <= q(p2)`, upper bound matches exact reference formula |

Also verify Python `count = 2**64 - 1` (`u64::MAX`) with `b[23] = 2**64 - 1, max_us = 2**64 - 1` -> `percentile_upper_us(1.0) == 2**64 - 1`, huge `p = 10**400` -> `None`, `p = True`/`False` -> `None`, `count = -1` -> `None`/`null`, `len(buckets) != 24` -> `None`/`null`, and negative bucket count -> `None`/`null`. (TS `number` covers safe integers up to `Number.MAX_SAFE_INTEGER`, matching `fathomdb-napi` JS `number` bounds.)

---

## 4. TDD Commit Sequence (RED -> GREEN)

1. **Commit 1 — RED tests (`Slice 30` tightenings + quantile matrix):**
   - Add failing Python quantile unit + Hypothesis tests (referencing `HistogramSnapshot.percentile_upper_us`) and `done = threading.Event()` in `src/python/tests/test_slice30_observability.py`.
   - Add failing TS quantile unit + monotonicity sweep tests (importing `histogramPercentileUpperUs`) and deterministic `Atomics.wait` drop-on-full test (`assert.ok(snap.droppedEvents > 0)`) in `src/ts/tests/slice30-observability.test.ts`.
   - Verify RED explicitly: Python fails with `AttributeError: 'HistogramSnapshot' object has no attribute 'percentile_upper_us'`; TS fails compilation on missing `histogramPercentileUpperUs`.
2. **Commit 2 — GREEN Python & TS helpers, surface metadata & interface docs:**
   - Implement `HistogramSnapshot.percentile_upper_us` in `src/python/fathomdb/types.py:2280-2288` (zero `_fathomdb.pyi` edits).
   - Register `fathomdb.HistogramSnapshot.percentile_upper_us` and `fathomdb.types.HistogramSnapshot.percentile_upper_us` in `src/python/tests/python_surface_additions.json`.
   - Implement `histogramPercentileUpperUs` in `src/ts/src/open.ts`, re-export in `src/ts/src/index.ts`, and add `"histogramPercentileUpperUs"` to `PACKAGE_NON_COMMAND` in `src/ts/tests/sdk-surface-parity.test.ts:25-42`.
   - Document both helpers concisely in `dev/interfaces/python.md` and `dev/interfaces/typescript.md` (verify both stay well under `51,200 B`).
3. **Commit 3 — Smoke Parity (`registry-python.py`, `registry-node.mjs`, `installed-graph-evidence.mts`):**
   - Update `scripts/release/smoke/registry-python.py` (preserving `-I` stdlib-only imports and all `test_smoke_scripts.sh` markers).
   - Update `scripts/release/smoke/registry-node.mjs` (preserving pure ESM `.mjs` and all `test_smoke_scripts.sh` markers).
   - Update `scripts/release/smoke/installed-graph-evidence.mts` (preserving `GraphEvidenceResolveRequestV1`; check `check-installed-types.mjs` `--lib` before using `ESNext.Disposable`).
   - Extend `scripts/tests/test_smoke_scripts.sh` assertions for the new `0.8.39` smoke checks.
   - Run both `registry-python.py` (`write` + `reopen` in separate processes via checkout-owned `.venv`) and `registry-node.mjs` (`inspect` + `write` + `reopen` against locally built `src/ts` package, staged in temp dir — never touching `0.8.38` registry pins!).
4. **Commit 4 — Checklist Sync & Governance Cleanup:**
   - Update all verified stale counts in `dev/design/cross-cutting-change-checklist.md` (§2.4), including post-Slice-`60` CLI doctor verb count (`23` — re-verified against `HEAD`).
   - Write `dev/plans/0.8.39/slice-72/status.md` with exact verification receipts.

---

## 5. Verification Commands (Exact)

Run from `/mnt/data/worktrees/fathomdb-0.8.39` using the checkout-owned `.venv` (never borrow another checkout's venv):

```bash
# 1. Surface, pin, and governance invariants (+0 pin churn)
bash scripts/check-governed-surface-pin.sh
.venv/bin/python scripts/check-sdk-surface-parity.py
bash scripts/check-release-smoke-sdk-compile.sh
.venv/bin/python scripts/check-public-doc-truth.py
bash scripts/check-dev-hygiene.sh

# 2. Python (owned wheel — rebuilt via scripts/setup-python-owned.sh only if stale; never editable)
.venv/bin/ruff check src/python/fathomdb/types.py src/python/tests/test_slice30_observability.py scripts/release/smoke/registry-python.py
.venv/bin/pyright src/python/fathomdb/types.py src/python/tests/test_slice30_observability.py
.venv/bin/pytest -q \
  src/python/tests/test_slice30_observability.py \
  src/python/tests/test_slice130_package_boundary.py \
  src/python/tests/test_surface.py \
  src/python/tests/test_sdk_surface_parity_oracle.py

# 3. TypeScript (verify on Node 24.19.0 and Node 26.13.1 per Slice 52 LTS window)
(cd src/ts && npm run build && node --test \
  dist/tests/slice30-observability.test.js \
  dist/tests/sdk-surface-parity.test.js \
  dist/tests/surface.test.js)

# 4. Real-DB isolated smoke scripts (local checkout builds — zero 0.8.38 registry calls)
bash scripts/tests/test_smoke_scripts.sh
bash scripts/tests/test_native_artifact_runtime_validation.sh
# Execute registry-python.py write + reopen via .venv/bin/python -I in a mktemp dir
# Execute registry-node.mjs write + reopen in a temp consumer dir linked to local packed src/ts

# 5. Shell, Markdown, and interface-cap checks
bash scripts/agent-lint-shell.sh
bash scripts/agent-lint-md.sh
wc -c dev/interfaces/python.md dev/interfaces/typescript.md  # must remain <= 51200 B
git diff --stat -- src/python/fathomdb/_fathomdb.pyi src/conformance/ scripts/governed-surface-pin.json Cargo.lock  # must be empty
```

---

## 6. Independent Adversarial Review Checklist

1. **Exact 1:1 Rust quantile parity:** Does every edge case (`count == 0`, `-0.0`, `p < 0`, `p > 1`, `NaN`, `±Inf`, bucket `22` vs `23`, `max_us < 134_217_728`, `max_us > 134_217_728`, `sum(buckets) < target`, Python `u64::MAX` saturation) match `telemetry.rs:89-110` verbatim?
2. **Zero ABI / stub / pin churn:** Are `src/python/fathomdb/_fathomdb.pyi`, `native_stub_sha256`, `fathomdb-py`, `fathomdb-napi`, `src/ts/src/binding.ts`, `src/conformance/*.json`, `scripts/governed-surface-pin.json`, and `Cargo.lock` completely unchanged?
3. **TS structural compatibility:** Does `export interface HistogramSnapshot` still accept plain object literals without requiring a method? Is `histogramPercentileUpperUs` listed in `PACKAGE_NON_COMMAND` (`sdk-surface-parity.test.ts`)?
4. **Smoke script isolation & safety:** Does `registry-python.py` still run under `python -I` with zero repo-relative or dev-dep imports? Does `registry-node.mjs` stay pure ESM `.mjs` with zero `tsc` dependency? Do both preserve every `test_smoke_scripts.sh` marker and `0.8.38` version pin?
5. **Non-vacuous `installed-graph-evidence.mts`:** Does `test_native_artifact_runtime_validation.sh` still pass its missing-export negative control on `GraphEvidenceResolveRequestV1`, and do all newly added `0.8.39` type assertions compile strictly under `check-installed-types.mjs`?
6. **Deterministic Slice `30` tests:** Does `test_slice30_observability.py` synchronize on `done.wait(timeout=5.0)` before asserting `delivered > 0`? Does `slice30-observability.test.ts` strictly assert `snap.droppedEvents > 0` (no weak `||` fallback) and pass repeatably on constrained 2-core load (`taskset -c 0,1`) without flakiness?
7. **Checklist accuracy:** Does every updated number in `dev/design/cross-cutting-change-checklist.md` match actual `HEAD` post-Slices `60`/`64`/`68` (specifically verifying `doctor` verb count `23`, facade types `78`, ops `66`, allowlist `110`, errors `50 = 1 + 49`, MCP `SC-01`–`SC-11`, `7`/`9` tools, `SCHEMA_VERSION = 41`, `TABLE_MANIFEST = 40`)?
8. **Scope & publication hold:** Zero `0.8.39` public-doc flips, zero edits to `scripts/check-release-contract-truth.py` or `scripts/release/package-cli-binary.sh` (deferred to Slice `75`).

---

## 7. Exit Criteria

- All 4 TDD commits landed linearly onto `dev/0.8.39` after independent adversarial code review (`APPROVE`, `0 P1`, `0 P2`).
- Every command in §5 exits `0` (with real-DB `registry-python.py` and `registry-node.mjs` two-phase `write` + `reopen` execution receipts recorded in `dev/plans/0.8.39/slice-72/status.md`).
- Zero `_fathomdb.pyi`, `native_stub_sha256`, `fathomdb-py`, `fathomdb-napi`, `Cargo.lock`, or `governed-surface-pin.json` diff.
- `dev/design/cross-cutting-change-checklist.md` counts match actual `HEAD` 100%.
- `check-public-doc-truth.py` remains green on `0.8.38`.
