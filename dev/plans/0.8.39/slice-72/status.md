---
title: "FathomDB 0.8.39 — Slice 72 Status (SDK-MICRO-PARITY-SMOKE-AND-CHECKLIST)"
status: LANDED
slice: 72
release: 0.8.39
branch: dev/0.8.39
landed_sha: 3246ca3b9
date: 2026-12-24
---

# Slice 72 Status — `SDK-MICRO-PARITY-SMOKE-AND-CHECKLIST`

## Summary

Slice `72` landed onto `dev/0.8.39` (`f782434eb` + `FIX-1` `3246ca3b9`, merged into `dev/0.8.39`) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`). Zero `_fathomdb.pyi`, `native_stub_sha256`, Rust, `Cargo.lock`, `src/conformance/`, or `governed-surface-pin.json` churn; `SCHEMA_VERSION = 41` unchanged; `0.8.38` publication hold intact; and `pyright` now exits `0` (`0 errors`) across all Python source & tests.

### Landed Commits (`slice/0.8.39-s72`)

1. `f782434eb` — Pure-language `HistogramSnapshot.percentile_upper_us(p)` in Python (`src/python/fathomdb/types.py`) and `histogramPercentileUpperUs(snapshot, p)` in TypeScript (`src/ts/src/open.ts`, re-exported from `index.ts`) matching Rust `telemetry.rs:89-110` 1:1; registered in `python_surface_additions.json` and `sdk-surface-parity.test.ts`; documented in `dev/interfaces/{python,typescript}.md`; tightened Slice `30` Python & TS drop-on-full / observability tests; resolved pre-existing Slice `40` `pyright` annotation error in `src/python/tests/test_slice38_properties.py:507`; brought `scripts/release/smoke/{registry-python.py,registry-node.mjs,installed-graph-evidence.mts}` to `0.8.39` smoke parity (preserving `-I`, ESM `.mjs`, all markers, and `GraphEvidenceResolveRequestV1` negative control); synced all live counts in `dev/design/cross-cutting-change-checklist.md` (`23` CLI doctor verbs, `78` facade types, `66` canonical ops, `110`/`5`/`5`/`2` pins, `50` error classes, `SC-01`–`SC-11`).
2. `3246ca3b9` — `FIX-1`: Remediated all `3 P2` findings from Reviewer A plus bundled Reviewer B nits:
   - `[Reviewer A P2 #1]` Hardened Python `HistogramSnapshot.percentile_upper_us` with strict `int` / non-`bool` / non-negative guards on `count`/`max_us`/`buckets`, `bytes`/`bytearray` rejection, `isinstance(p, (int, float))`, and `(OverflowError, TypeError)` handling + expanded edge-case unit tests (`5e-324`, `10**400`, `nan`/`±inf`/`bool`/`1.5`).
   - `[Reviewer A P2 #2]` Hardened TS `histogramPercentileUpperUs` with `Number.isInteger` + non-negative guards on `count`/`maxUs`/`buckets` + expanded unit tests (`Number.MIN_VALUE`, `1.5`, `NaN`/`Inf`/`-1`).
   - `[Reviewer A P2 #3]` Replaced single-shot `Atomics.wait(500)` in `src/ts/tests/slice30-observability.test.ts` with bounded `50 ms` stalls gated on `Number(record.droppedRecordsTotal) === 0` (2 s cap) + `firstDelivered` signal with 5 s timeout (`20/20` consecutive passes under `taskset -c 0,1`).
   - `[Bundled Reviewer B Nits]` Tightened `registry-python.py` & `registry-node.mjs` with `p50 >= 32`, `ro_cat.exact` / `roCat.exact`, distinct `55`-ID set checks + loop bound, and a real `\x1e` sentinel `WriteValidationError` zero-echo check.

## Verification Receipts (`3246ca3b9`)

- Python: `.venv/bin/ruff check`, `.venv/bin/pyright src/python/fathomdb src/python/tests` (`0 errors`), `.venv/bin/pytest -q -o pythonpath=src/python/tests` (`52 passed`), live `.venv/bin/python -I scripts/release/smoke/registry-python.py write/reopen` — all exit `0`.
- TypeScript: `npm run build`, `npm run typecheck`, `npx tsc -p tsconfig.json`, Node `v24.19.0` (`31/31`), Node `v26.13.0` (`31/31`), `20/20` consecutive `taskset -c 0,1` drop-on-full passes, live `registry-node.mjs inspect/write/reopen` (Node `24` & `26`) — all exit `0`.
- Governance & smoke: `test_smoke_scripts.sh`, `test_native_artifact_runtime_validation.sh` (incl. `installed-graph-evidence.mts` & negative control), `check-governed-surface-pin.sh`, `check-sdk-surface-parity.py`, `check-public-doc-truth.py` (`0.8.38`), `check-dev-hygiene.sh`, `check-module-boundaries.sh`, `agent-lint-shell.sh`, `agent-lint-md.sh` — all exit `0`.
