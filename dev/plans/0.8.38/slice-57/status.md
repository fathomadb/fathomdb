# FathomDB 0.8.38 — Slice 57 Status (`REAL-WORLD-E2E-CHAOS-SOAK`)

- **Branch / Worktree:** `feat/0.8.38-s57` (`/mnt/data/worktrees/fathomdb-0.8.38-s57`, base `7b0842e86`)
- **Spec:** [`plan.md`](plan.md) (`APPROVED`)
- **State:** All `7` workstreams (`E57-1`, `E57-1b`, `E57-2`, `E57-3`, `E57-4`, `E57-5`, `E57-6`, `E57-7`), `2` real product defects fixed via strict TDD RED -> GREEN (zero retrieval-code scope per `seq-445`), live `4/4` QEMU/KVM `dm-flakey` campaign, full `600 s` sustained polyglot + MCP stdio soak, 2-core constrained runs, and all Section 4 governance gates **PASS**. Ready for independent Gemini Carbon Medium code review.

## 1. Real Built Artifacts Exercised

All campaigns executed against real artifacts compiled from `/mnt/data/worktrees/fathomdb-0.8.38-s57`:

- Release `fathomdb` CLI (`--features "default-embedder default-reranker"`): `target/release/fathomdb`
- Release `fathomdb-mcp` stdio server (`--features default-embedder`): `target/release/fathomdb-mcp`
- Checkout-owned Python wheel (`bash scripts/setup-python-owned.sh --build`, `default-embedder` + `default-reranker`): `.venv` (`fathomdb-0.8.37-cp310-abi3-manylinux_2_39_x86_64.whl`)
- Checkout-owned TypeScript N-API package (`npm run build:native:debug && npx tsc -p tsconfig.json`): `src/ts/dist/`
- Release `fathomdb-dmflakey-harness`: `target/release/fathomdb-dmflakey-harness`
- Local cached CPU ML weights verified under `~/.cache/fathomdb/{embedders,reranker}` (`OpenReport.rerank_available == True` asserted in `FATHOMDB_S57_FULL=1`).

## 2. Workstream Summary (`E57-1` – `E57-7`)

| Workstream | Artifact / Suite | Full Campaign Result | CI-Safe Default Result |
| --- | --- | --- | --- |
| `E57-1` + `E57-1b` (Python) | `src/python/tests/test_slice57_consumer_e2e.py` | **4/4 PASS** (`105.09 s`, real BGE + TinyBERT CE, `50k` scaling, `5,000`-source erase, `~50 MiB` bulk import) | **4/4 PASS** (`FATHOMDB_SKIP_NETWORK_TESTS=1`, strictly provider-free) |
| `E57-1` (CLI `MTP-O1..O3`) | `src/rust/crates/fathomdb-cli/tests/slice57_migrate_recover_e2e.rs` | **3/3 PASS** (`1.64 s`, golden `38/39/40 -> 41`, exit `70`/`71`/`64`/`0`, `SIGKILL` Normal & Full) | **3/3 PASS** (`serial-contended` registered in `.config/nextest.toml`) |
| `E57-1` (TS provider-free) | `src/ts/tests/slice57-e2e-polyglot.test.ts` | **1/1 PASS** (`297 ms`, zero network-skip token; `test_ts_cache_coverage_split.sh` `13/13` PASS) | **1/1 PASS** (`node --test`) |
| `E57-2` (MCP RO/RW/hosted/SC-11) | `src/rust/crates/fathomdb-mcp/tests/slice57_real_world_e2e.rs` | **4/4 PASS** (`2.11 s` with release `default-embedder` `FATHOMDB_S57_MCP_BIN`, real BGE hybrid + `feedback` `recorded` + telemetry redaction) | **4/4 PASS** (`0.84 s` with debug `CARGO_BIN_EXE_fathomdb-mcp`) |
| `E57-3` (Polyglot live stack) | `src/python/tests/test_slice57_polyglot_chaos_soak.py` (`test_e57_3`) | **PASS** (`15.08 s`, all `6+` live processes hard-asserted, `566` writer steps, `568` MCP calls, `15` verified exports, `0` errors) | **PASS** |
| `E57-4` (Stage 1 & GDPR runbook) | `src/python/tests/test_slice57_polyglot_chaos_soak.py` (`test_e57_4`) | **PASS** (`241,605,072` B pinned WAL > `64 MiB`, `wal_growth_warning == True`, WAL salt rotated `71ddbe32b41ee939 -> 71ddbe33b2a6c537`, `0` canary bytes) | **PASS** (`litestream` CLI absent on host; covered by real external SQLite `BEGIN DEFERRED` shipper) |
| `E57-5` (Chaos, MCP contention, `0555`, 2-core) | `test_e57_5` + `taskset -c 0,1` + `check-low-core-concurrency.sh` | **PASS** (full-host + `taskset -c 0,1` `3.57 s` + `check-low-core-concurrency.sh --iterations 2 --require-taskset` `ok`) | **PASS** |
| `E57-6` (QEMU/KVM `dm-flakey`) | `fathomdb-dmflakey-harness.rs` + `scripts/run-dmflakey-campaign.sh` | **4/4 LIVE KVM PASS** (`all_ok: true`, zero host `sudo`, staged in `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm`) | **11/11** local unit tests PASS + `--self-test` (`16` cases) PASS |
| `E57-7` (Sustained `600 s` soak) | `src/python/tests/test_slice57_polyglot_chaos_soak.py` (`test_e57_7`) | **PASS** (`600.22 s`, `11,841` writer steps, `18,939` MCP calls, `10,637` Py RO + `5,909` TS RO reads, `0` non-monotonic, `0` errors, `0` DPI findings) | **PASS** (`10 s` CI-default) |

## 3. Quantitative Performance, Scaling & Resource Measurements

### 3.1 `MTP-R7` Scaling Cliff (`1k` / `10k` / `50k` Canonical Nodes, Real BGE CPU)

Measured in `test_slice57_consumer_e2e.py` under `FATHOMDB_S57_FULL=1 FATHOMDB_S57_SCALE_50K=1` with a bounded vector-enrolled MMS cohort (`adopted_memory`) plus non-vector-enrolled canonical rows (`ConversationTurn`, `WMEntity`, `memory_source`), `rerank_depth=0`:

| Canonical Node Count | Warm Hit Search Median (ms) | 0-Hit Search Median (ms) | `_GUARD_VIEW` `get_many(50)` Median (ms) |
| ---: | ---: | ---: | ---: |
| `1,000` | `71.196` | `0.442` | `0.347` |
| `10,000` | `68.587` | `0.360` | `0.307` |
| `50,000` | `70.422` | `0.436` | `0.381` |

Result: Completely flat `1k -> 50k` latency (`0.99x` ratio, `< 200 ms` @ `10k` gate met with `~2.9x` headroom, zero O(N) `canonical_nodes` scan cliff).

### 3.2 `MTP-E3` Large-Metadata Erasure (`5,000` Sources)

- **Pre-erase DB size:** `249.21 MiB` (`5,000` distinct sources + `800` surviving saved items)
- **Batch `erase_sources` (5 x `1,000`) duration:** `2.819 s` (`8.771 s` end-to-end including setup & SHA-256 verification)
- **Post-erase integrity:** `100%` surviving item SHA-256 verbatim match, `0` retired rows, `fathomdb doctor data-plane-integrity --unbounded --json` reports `status == "clean"`, `complete == true`, `0` findings.

### 3.3 `MTP-F4` Bulk `~50 MiB` Transcript Import (Real BGE)

- **Volume:** `48.71 MiB` across `100` transcripts / `3,000` chunks via `Engine.actuate` with `use_default_embedder=True`
- **Duration:** `5.480 s` (including `drain()`)
- **Resources:** RSS `443.60 MiB -> 444.39 MiB` (`+0.79 MiB` delta), `-wal` after drain `10,942,752` B (`10.44 MiB`), `41` open FDs, `0` unbounded DPI findings.

### 3.4 `E57-4` Stage 1 ExternalLitestream + GDPR Handoff Runbook

- **Host environment:** `litestream` CLI absent on host (`shutil.which("litestream") is None`); exercised via real external bundled-SQLite `BEGIN DEFERRED` WAL reader/shipper child process (recorded per `plan.md` §3 `E57-4`).
- **Stalled replicator detection:** Pinned `-wal` pushed to `241,605,072` B (`230.41 MiB > 64 MiB`), verified both `Engine.status().wal_growth_warning == True` and `fathomdb doctor status --json --wal-warn-bytes` exact `wal_bytes` parity.
- **GDPR runbook:** Queued `source_all_at_cut` ticket via `ExplicitMaintenance`, observed `{"outcome": "incomplete", "status": {"blocker": "wal_checkpoint", ...}}` while pinned (positive canary bytes verified in `-wal`), paused shipper, completed `TRUNCATE` (`{"outcome": "complete"}`), verified WAL salt rotation (`71ddbe32b41ee939 -> 71ddbe33b2a6c537`), `0` canary bytes across `[main, -wal, Engine.backup, CLI doctor safe-export]`, and `100%` survivor SHA-256 parity after shipper resume.

### 3.5 `E57-3` Polyglot Live Stack & `E57-7` Sustained `600 s` Mixed-Load + MCP Stdio Soak

| Metric | `E57-3` Live Stack (`15.08 s`) | `E57-7` Sustained Soak (`600.22 s`) |
| --- | ---: | ---: |
| Writer steps | `566` | `11,841` |
| Hot `Engine.backup` created | `0` | `338` |
| CLI `doctor safe-export` verified (`verify-export` = `ok`) | `15` | `297` |
| Transient `ErasureIncompleteError` external-pin retries (all recovered) | `0` | `150` |
| Release `fathomdb-mcp` stdio calls (`2` live servers) | `568` | `18,939` |
| Python RO reader (`Engine.open_readonly`) reads / `nonMonotonic` / errors | `355` / `0` / `0` | `10,637` / `0` / `0` |
| TypeScript RO reader (`Engine.openReadonly`) reads / `nonMonotonic` / errors | `319` / `0` / `0` | `5,909` / `0` / `0` |
| `canonical_write_boundary` range (`min -> max`) | `16 -> 972` | `18 -> 20,159` |
| Write latency `p50 / p95 / p99` (ms) | `0.755 / 2.429 / 3.024` | `1.987 / 5.291 / 7.185` |
| Writer search latency `p50 / p95 / p99` (ms) | `1.197 / 1.899 / 3.077` | `13.451 / 27.660 / 35.872` |
| MCP stdio call latency `p50 / p95 / p99` (ms) | `2.782 / 4.560 / 5.436` | `12.934 / 23.827 / 31.089` |
| CLI `safe-export` latency `p50 / p95 / p99` (ms) | `37.831 / 42.243 / 42.243` | `108.577 / 178.673 / 202.877` |
| Python RO latency `p50 / p95 / p99` (ms) | `1.747 / 3.112 / 3.676` | `15.929 / 30.026 / 39.451` |
| TS RO latency `p50 / p95 / p99` (ms) | `6.439 / 11.822 / 12.849` | `59.037 / 118.885 / 133.280` |

#### `600 s` Soak Resource Curves (`19` Samples @ `30 s` Cadence)

| Elapsed (s) | Step | `-wal` (bytes) | Writer RSS (MiB) / FDs / Threads | MCP-0 RSS (MiB) / FDs / Threads | MCP-1 RSS (MiB) / FDs / Threads |
| ---: | ---: | ---: | --- | --- | --- |
| `30.0` | `1,068` | `1,487,352` | `89.38` / `50` / `15` | `34.55` / `23` / `37` | `34.18` / `23` / `36` |
| `120.1` | `3,608` | `4,317,792` | `96.39` / `50` / `15` | `39.90` / `23` / `37` | `40.24` / `23` / `37` |
| `240.4` | `6,320` | `41,232` | `98.84` / `50` / `15` | `47.38` / `23` / `37` | `47.39` / `23` / `37` |
| `360.6` | `8,552` | `2,051,792` | `105.39` / `50` / `15` | `51.65` / `23` / `37` | `50.70` / `23` / `37` |
| `480.7` | `10,360` | `41,232` | `107.42` / `50` / `15` | `54.02` / `23` / `37` | `52.51` / `23` / `37` |
| `572.2` | `11,500` | `41,232` | `106.92` / `50` / `15` | `50.03` / `23` / `38` | `49.79` / `23` / `37` |

- **RSS plateau:** Writer final-third median `106.93 MiB` (`1.20x` post-warmup baseline, limit `<= 2.0x + 128 MiB`); MCP-0/MCP-1 plateaued at `~50–51 MiB`.
- **FD & thread hygiene:** Writer FDs constant `50` (`<= 128`), threads constant `15`; MCP-0/1 FDs constant `23` (`<= 128`), threads stable `36–38`.
- **WAL bound:** Peak sampled `-wal` `4,346,632` B (`4.14 MiB << 64 MiB`), repeatedly checkpointed back to `41,232` B.
- **Post-soak integrity:** `fathomdb doctor data-plane-integrity --unbounded --json` `0` findings (`complete: true`).

### 3.6 `E57-6` Live QEMU/KVM `dm-flakey` Block-Layer Power-Loss Campaign (`4/4` PASS)

Receipt: `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm/results/campaign-summary.json` (`generated_at_utc: 2026-12-20T21:45:56.137109+00:00`, `all_ok: true`, zero host `sudo`):

| Case ID | Scenario | `matched_prefix` / `last_acked` | Active Nodes | Stale Lock Before Open | Verified Exports | `fsck_rc` | `check-integrity` / DPI `--unbounded` Findings |
| --- | --- | --- | ---: | --- | ---: | ---: | --- |
| `full_active_commit_poweroff` | `active_commit` | `33 / 33` | `66` | `true` | `0` | `0` | `clean` / `0` |
| `full_backup_safe_export_part_poweroff` | `backup_safe_export` | `49 / 49` | `54` | `true` | `22` | `0` | `clean` / `0` |
| `full_post_drain_ckpt_ro_poweroff` | `post_drain_ckpt_ro` | `40 / 40` | `44` | `true` | `0` | `0` | `clean` / `0` |
| `full_litestream_explicit_truncate_poweroff` | `litestream_explicit_truncate` | `14 / 14` (2 queued/in-flight tickets resumed via `ExplicitMaintenance`) | `8` survivors (`100%` SHA-256) | `true` | `0` | `0` | `clean` / `0` |

Harness hardening in `scripts/run-dmflakey-campaign.sh`: expanded `ALL_CASES` & `run_self_test` (`13 -> 16`), added pre-cut `! grep -F "SCENARIO_COMPLETE"` guard in `run_single_cut_case`, `--unbounded` DPI + `doctor verify-export --json` in `verify_after_reboot`, `pick_free_ssh_port` in `start_vm`, and shortened QMP Unix socket paths (`$VM_DIR/work/fqmp.sock` / `vqmp.sock`) to prevent Linux's 108-byte `sun_path` limit from truncating long scenario names such as `full_litestream_explicit_truncate_poweroff`.

## 4. Real Product Defects Found & Fixed (Strict TDD RED -> GREEN)

Zero retrieval/ranking/embedder/reranker code touched (`seq-445`). Two genuine non-retrieval defects were surfaced by Slice 57 real-world E2E & soak execution and fixed via strict RED -> GREEN TDD:

1. **Defect 1 — Python SDK `ResolvedEvidenceV1.locator` emitted `int` instead of canonical decimal `str` for `utf8_bytes` (`src/python/fathomdb/_sdk_evidence.py:550-551`):**
   - *Symptom:* Passing any `utf8_bytes` derived chunk resolved via `Engine.resolve_evidence` / `resolve_evidence_many` directly into `pack_evidence` or `map_ce_winner_to_evidence` crashed with `InvalidArgumentError: locator coordinate must be a canonical decimal u64 string` (violating `Utf8BytesSourceLocator` in `types.py:116-122`; TypeScript/N-API already serialized via `.to_string()`).
   - *RED test:* Added `test_utf8_bytes_resolved_evidence_locator_uses_decimal_strings_and_packs` in `src/python/tests/test_slice50_evidence.py` (failed RED with `{'start_inclusive': 1, 'end_exclusive': 7} != {'start_inclusive': '1', 'end_exclusive': '7'}`).
   - *Fix & GREEN:* Converted `value.locator_start_inclusive` / `value.locator_end_exclusive` via `str(...)` in `src/python/fathomdb/_sdk_evidence.py:550-551`, rebuilt owned Python wheel (`scripts/setup-python-owned.sh --build`), verified `26/26` PASS across `test_slice50_evidence.py` + `test_slice40a_evidence_pack.py` and `4/4` PASS in full `test_slice57_consumer_e2e.py`.
2. **Defect 2 — `VisibilityStateV1.canonical_write_boundary` regressed backwards by `1` during retried physical erasure (`src/rust/crates/fathomdb-engine/src/erasure.rs:2033,2390`):**
   - *Symptom:* During the `600 s` polyglot soak (`150` transient `ErasureIncompleteError` retries under `4` live external RO processes), both Python RO (`102–120` drops) and TypeScript RO (`54` drops) observed `canonical_write_boundary` spike by `+1` (e.g. `13205 -> 13204`, `1202 -> 1201`) with unchanged `generation` whenever `suppress_duplicate_audit == true` (`completed_prior && nodes_excised == 0 && edges_excised == 0`, so `wrote_audit == false`) admitted `root_debt` with `proof_boundary = current_floor.saturating_add(1)` while writing no durable cursor at `current_floor + 1`; once `physical_erasure::finalize` cleared `_fathomdb_physical_erasure`, `load_next_cursor` regressed from `current_floor + 1` back to `current_floor`.
   - *RED test:* Added deterministic `slice57_suppress_duplicate_audit_never_regresses_canonical_write_boundary` (covering both `erase_source` and `erase_sources`) in `src/rust/crates/fathomdb-engine/tests/op_hooks_suite/slice38_erasure_and_audit.rs` (failed RED with `before=3 during(debt.boundary)=4 after=3`).
   - *Fix & GREEN:* Guarded `proof_boundary` in `excise_source_inner_with_prior` (`erasure.rs:2033`) and `excise_sources_inner_with_prior` (`erasure.rs:2396`) with `if will_suppress_audit { current_floor } else { current_floor.saturating_add(1) }` (matching `purge_inner` at `erasure.rs:1171`). Rebuilt all artifacts (`Python` wheel, release `CLI`/`MCP`, `TS` native), confirmed `0` drops across `2,842` reads / `64` forced retries in the 15 s reproducer, and verified `0` non-monotonic reads across all `16,546` Python + TS RO reads and `150` live retries in the clean `600 s` soak.

## 5. Section 4 Governance & Workspace Verification Gates

| Gate Command | Exit Code | Result |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | `0` | PASS |
| `cargo clippy --locked --offline -p fathomdb-engine -p fathomdb-tc5-benchmark -p fathomdb-mcp -p fathomdb-cli --all-targets -- -D warnings` | `0` | PASS (`0` warnings) |
| `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test op_hooks_suite slice57_suppress_duplicate_audit_never_regresses_canonical_write_boundary` | `0` | PASS (`1/1`) |
| `cargo test --locked --offline -p fathomdb-tc5-benchmark --bin fathomdb-dmflakey-harness` | `0` | PASS (`11/11`) |
| `cargo test --locked --offline -p fathomdb-cli --test slice57_migrate_recover_e2e` | `0` | PASS (`3/3`) |
| `cargo test --locked --offline -p fathomdb-mcp --test slice57_real_world_e2e` (debug + `FATHOMDB_S57_MCP_BIN` release) | `0` | PASS (`4/4` both modes) |
| `.venv/bin/ruff check` + `.venv/bin/pyright` (new & modified Python files) | `0` | PASS (`0` errors, `0` warnings) |
| `FATHOMDB_SKIP_NETWORK_TESTS=1 .venv/bin/python -m pytest -o pythonpath= src/python/tests/test_slice57_*.py test_slice50_evidence.py test_slice40a_evidence_pack.py` | `0` | PASS (`34/34`) |
| `cd src/ts && npm run typecheck && node --test dist/tests/slice57-e2e-polyglot.test.js` | `0` | PASS (`1/1`) |
| `bash scripts/tests/test_ts_cache_coverage_split.sh` | `0` | PASS (`13/13`) |
| `python3 scripts/check-test-target-coverage.py` | `0` | PASS (`253` targets) |
| `bash scripts/tests/test_nextest_config_selectors.sh` | `0` | PASS (`247` binaries, `4,043` paths) |
| `bash scripts/check-module-boundaries.sh` | `0` | PASS (`193` modules) |
| `python3 scripts/check-sdk-surface-parity.py` | `0` | PASS (`107` members / `64` ops) |
| `bash scripts/check-governed-surface-pin.sh` | `0` | PASS |
| `bash scripts/check-release-smoke-sdk-compile.sh` | `0` | PASS |
| `bash scripts/run-dmflakey-campaign.sh --self-test` | `0` | PASS (`16` cases) |
| `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` | `0` | PASS (`2` iters, `7` targets, `cpus=0,1`) |
| `bash scripts/agent-lint-md.sh` | `0` | PASS |
| `bash scripts/check-release-state-views.sh` | `0` | PASS (`21` blocks across `17` files) |
| Process hygiene (`pgrep -fa "fathomdb-mcp\|qemu-system-x86_64\|slice57"`) | `0` | `0` lingering child processes |
