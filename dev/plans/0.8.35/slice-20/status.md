# Slice 20 Status — `COMPETITIVE-ADAPTERS`

- **State:** `LANDED`
- **Final Slice 20 SHA:** `5495c79dd` (`dev/0.8.35`)
- **Workstream SHAs:**
  - WS-1 (`competitive_run.py`, `competitive_runner.py`, `competitive_product.py`, `experiments/pyproject.toml`, `.github/workflows/security-audit.yml`, `experiments/adapters/_common.py`): `88143b3a0`
  - WS-2 (Track 1 adapters `sqlite_fts5.py`, `fathomdb_track1.py`, `sqlite_vec_stack.py`, `lancedb_track1.py`, `tests/experiments/test_slice20_track1.py`): `9016e36ac`
  - WS-3 (Track 2 adapters `naive_rag_track2.py`, `fathomdb_track2.py`, `mem0_track2.py`, `graphiti_track2.py`, `tests/experiments/test_slice20_track2.py`): `963344e25`
  - WS-4 (Track 3 adapters `fathomdb_track3.py`, `kuzu_track3.py`, `surrealdb_track3.py`, `hipporag2_track3.py`, `experiments/comp_drivers/surrealdb/src/main.rs`, `tests/experiments/test_slice20_track3.py`): `dc8f4188d`
  - Merge `slice20-ws2`, `slice20-ws3`, `slice20-ws4` -> `dev/0.8.35`: `9476e01e2`
  - WS-5 (`mcp_driver.py`, `sdk_benchmark.py`, `fathomdb_fts.py`, `scripts/agent-test.sh`, `tests/experiments/test_slice20_ws5.py`, `docs/generated/contributor-map.md`): `cc7aa92c2`
  - Adversarial review fixes: `2369c2035`, `5495c79dd`
- **Adversarial Review:** Carbon (`Model: "pro"`) -> **`VERDICT: APPROVE`**
  - Tracked non-blocking note for Slices 30/40: `hipporag2_track3.py` `_BRIDGE_SCRIPT` currently runs manual graph BFS rather than live `hipporag.HippoRAG` APIs when `dry_run=False`; wire live `HippoRAG` invocation before running live Track 3 HippoRAG-2 benchmarks in Slice 40.
- **Verification on `5495c79dd`:**
  - `.venv/bin/ruff check --no-cache experiments tests/experiments`: passed (`All checks passed!`).
  - `pytest` across all 13 competitive/slice20/sdk/mcp suites (`tests/experiments/`): `157 passed, 13 skipped` (10 Slice 20 gated integration tests skipped where optional extras/binaries `sqlite_vec`, `lancedb`, `fathomdb` CLI on `PATH`, `mem0`, `graphiti_core`, `kuzu`, `comp-surrealdb-driver`, `/mnt/data/fathomdb-hipporag-venv/bin/python` are unprovisioned in base `.venv`, plus 3 `test_sdk_benchmark.py` skips).
  - `scripts/agent-lint.sh` and `scripts/agent-typecheck.sh`: passed (on `2369c2035`, plus ruff/pytest on `5495c79dd`).
  - `cargo test --locked --offline --manifest-path experiments/comp_drivers/surrealdb/Cargo.toml`: `4 passed, 0 failed`.
