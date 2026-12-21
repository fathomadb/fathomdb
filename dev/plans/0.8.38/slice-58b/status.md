---
title: FathomDB 0.8.38 Slice 58-b (58.5) — Inspector 0.8.38 Parity Status & Receipts
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Slice 58-b (`58.5`) Execution Status — `INSPECTOR-0838-PARITY`

- **Branch / Worktree:** `feat/0.8.38-s58b` (`/mnt/data/worktrees/fathomdb-0.8.38-s58b`, cut from `dev/0.8.38` @ `8b9f6c163`)
- **Plan:** [`plan.md`](plan.md) (`APPROVED`)
- **Independent Adversarial Code Review (`neon-s58b-code`, Gemini Neon XHigh):**
  - Initial review (`8b9f6c163..ffec06ae9`): `REQUEST_CHANGES` (`0 P0 / 3 P1 / 4 P2 / 3 Nit`; Commit 1 `10a57081b` approved cleanly).
  - FIX-1 confirmation review (`ffec06ae9..403c03fa9`, overall `8b9f6c163..403c03fa9`): **`APPROVE`** (`0 P0 / 0 P1 / 0 P2`; `Nit-3` in `bm25f.rs` intentionally deferred to keep `10a57081b..HEAD` 100% Inspector-scoped).

## 1. Commits Landed on `feat/0.8.38-s58b`

| # | SHA | Scope | Summary |
| --- | --- | --- | --- |
| 1 | `10a57081b` | `src/rust/crates/fathomdb-engine/` | `fix(engine): use in-memory scratch connection for bm25f_search tokenization on open_readonly` — fixes `SQLITE_READONLY` failure on `temp.bm25f_tok` under `PRAGMA query_only = ON` with zero public API, schema, surface-pin, or scoring drift; adds `s20_bm25f_search_on_open_readonly_matches_writer_and_preserves_0555_dir`. |
| 2 | `ffec06ae9` | `src/inspector/` | `feat(inspector): bring fathomdb-inspector to full 0.8.38 open_readonly and WAL parity` — implements `I58B-1` through `I58B-4` (two-branch zero-raw-FD VFS header probe & `.rlock`/RO-dir preflight, `Engine::open_readonly` single-pass session lifecycle & Landlock/`deny_dense_writes()` confinement, `.rlock` destination collision guards, live backup vs fail-closed export contention, `Engine::status()` WAL health JSON & UI rendering, `parity_0838.rs`, `parity-0838.mjs`, and regression alignment). |
| 3 | `403c03fa9` | `src/inspector/` | `fix(inspector): address Neon XHigh live-coexistence and test-hygiene findings` — remediates all `3 P1`, `4 P2`, `Nit-1`, and `Nit-2` findings (`DEFERRED` `BEGIN` snapshots in `validate_layout` & `model::ready`, concurrent writer-close/truncate `WalScan::VanishedOrEmpty` handling, quiescent `model::ready` zero-`-shm`, `chmod 0555 -> 0755` immutable posture expiry, buffered WAL scan, canonical `.lock -> .rlock` order, `ChildWriter` `Drop`, `0555` `model::ready(true)` check, deterministic `Refresh this view` & cleanup/`.rlock` release check in `parity-0838.mjs`). |

## 2. TDD RED -> GREEN Receipts

1. **JS Unit (`src/inspector/tests/unit/ux.mjs`):**
   - **RED** (pre-change `8b9f6c163`): `node --test src/inspector/tests/unit/ux.mjs` -> exit `1` (`AssertionError: formatPosture must be exported: 'undefined' !== 'function'`).
   - **GREEN** (`ffec06ae9` / `403c03fa9`): `node --test src/inspector/tests/unit/*.mjs` -> exit `0` (`12/12` passed).
2. **Inspector Parity Suite (`src/inspector/tests/integration/parity_0838.rs`):**
   - **RED** (pre-change `8b9f6c163`): `cargo test --locked --offline -p fathomdb-inspector parity_0838_tests --no-run` -> exit `101` (`error[E0609]: no field 'immutable' on type 'Admitted'`).
   - **GREEN** (`403c03fa9`): all 6 parity scenarios (`scenario_1`..`scenario_6`) pass inside default, `--features fixture-control`, and `--no-default-features --features cached-cpu` suites (`exit 0`).
3. **Engine `bm25f_search` on `open_readonly` (`slice20_open_readonly_locking.rs`):**
   - **RED** (pre-fix): `cargo test --locked --offline -p fathomdb-engine --test slice20_open_readonly_locking --features operator s20_bm25f_search_on_open_readonly_matches_writer_and_preserves_0555_dir` -> exit `101` (`open_readonly bm25f_search must succeed under PRAGMA query_only = ON: Storage`).
   - **GREEN** (`10a57081b`): `15 passed; 0 failed; 6 ignored` (`exit 0`), plus all `fathomdb-engine` `bm25f` tests and `cargo clippy -p fathomdb-engine --all-targets -- -D warnings` (`exit 0`).

## 3. Verification Gate Receipts (Verified on `403c03fa9`)

### Host & Installed Qualification Environment

- **Kernel:** `7.0.0-44-generic`
- **Userland / ELF Floor:** `glibc 2.39` (`ELF maximum GLIBC 2.39`)
- **Landlock:** `Landlock ABI 8`
- **Browser:** `Google Chrome for Testing 156.0.8078.4`

### Command Matrix & Exit Codes

| Gate | Command | Result | Exit |
| --- | --- | --- | --- |
| Rust formatting | `cargo fmt --all -- --check` | Clean | `0` |
| Engine clippy | `cargo clippy --locked --offline -p fathomdb-engine --all-targets -- -D warnings` | Zero warnings | `0` |
| Engine `open_readonly` + `bm25f` | `cargo test --locked --offline -p fathomdb-engine --test slice20_open_readonly_locking --features operator` & `cargo test --locked --offline -p fathomdb-engine bm25f` | `15/15` + `6/6` `bm25f` passed | `0` |
| Inspector clippy | `cargo clippy --locked --offline -p fathomdb-inspector --all-targets -- -D warnings` | Zero warnings | `0` |
| Inspector bins & examples | `cargo build --locked --offline -p fathomdb-inspector --bins --examples` | Built cleanly | `0` |
| Inspector default tests | `cargo test --locked --offline -p fathomdb-inspector --jobs 1 -- --test-threads=1` (via `local-ci.sh`) | `96` unit/int + `1` cli + `3` launch + `12` worker (`112/112` passed, `0` failed) | `0` |
| Inspector `fixture-control` | `cargo build ... --features fixture-control && cargo test --locked --offline -p fathomdb-inspector --features fixture-control -- --test-threads=1` | `96` unit/int + `1` cli + `3` launch + `13` worker (`113/113` passed, `0` failed) | `0` |
| Inspector `cached-cpu` | `cargo test --locked --offline -p fathomdb-inspector --no-default-features --features cached-cpu --jobs 1 -- --test-threads=1` (via `local-ci.sh`) | `97` unit/int + `1` cli + `3` launch + `12` worker (`113/113` passed, `0` failed) | `0` |
| Inspector JS unit | `node --test src/inspector/tests/unit/*.mjs` | `12/12` passed | `0` |
| Inspector tooling unit | `.venv/bin/python -m unittest discover -s src/inspector/tests/tools -p 'test_*.py'` | `25/25` passed | `0` |
| Dev browser E2E (`parity-0838`) | `XDG_CONFIG_HOME=/tmp/chrome-cfg-s58b node --test --test-concurrency=1 src/inspector/tests/browser/parity-0838.mjs` | `1/1` passed (`10.87 s`) | `0` |
| Clean-tree `local-ci.sh --scoped` | `INSPECTOR_FIXTURE_DIR=/tmp/inspector-s58b-fixtures CARGO_TARGET_DIR=/tmp/inspector-s58b-build-target bash src/inspector/tools/local-ci.sh --scoped --base 10a57081b` | `local-ci PASS mode=scoped base=10a57081b source=403c03fa9...`; `source`/`tooling`/`unit`/`native-build`/`seal`/`candidate`/`abi`/`extract`/`installed` (`91/91` installed browser tests incl. `parity-0838.mjs` in `4.57 s`) | `0` |
| Module boundaries | `bash scripts/check-module-boundaries.sh` | `193` modules, `33` governed, `192` reviewed configurations | `0` |
| Test target coverage | `python3 scripts/check-test-target-coverage.py` | `254` targets clean | `0` |
| Nextest selectors | `bash scripts/tests/test_nextest_config_selectors.sh` | `248` binaries, `4078` static test paths | `0` |
| SDK surface parity | `python3 scripts/check-sdk-surface-parity.py` | `107` signed members / `64` live canonical operations | `0` |
| Governed surface pin | `bash scripts/check-governed-surface-pin.sh` | Pin unchanged (`107` allowlist / `5` core / `5` recovery_denylist / `2` runtime_controls) | `0` |
| Version pins | `python3 scripts/release/check-version-pins.py` | `70` files clean for `target=0.8.37` | `0` |
| Markdown lint | `bash scripts/agent-lint-md.sh` | Clean | `0` |
| Release-state views | `bash scripts/check-release-state-views.sh` | `21` generated blocks across `17` release-state files match | `0` |

## 4. Guardrails Confirmed

- `SCHEMA_VERSION = 41` unchanged; `scripts/governed-surface-pin.json` unchanged (`64` ops / `107` allowlist / `50` errors).
- `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, `dev/steward/steward-ledger.jsonl`, and `.github/workflows/ci.yml` untouched.
- `src/inspector/README.md` retains `0.8.37` version pin string until Slice `60`.
- Zero lingering `fathomdb-inspector`, Chromium, or `Xvfb` child processes; temporary fixture/target directories under `/tmp` cleaned.
