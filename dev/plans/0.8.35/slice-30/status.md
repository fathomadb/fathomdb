# Slice 30 Status — `TRACKS-ONE-FOUR`

- **State:** `IN_PROGRESS` (CPU `x86_64`, code/configs, and `$0` validation complete & Carbon-approved at `adbfce3e3`; CUDA RTX 3090, Jetson Orin, and priced Gemini Hydrogen Design-Controls live runs pending host gates)
- **Code / Config SHA:** `adbfce3e3` (`dev/0.8.35`)
- **Adversarial Code Review:** Carbon (`Model: "pro"`) -> **`VERDICT: APPROVE`** (`37b82bee4..adbfce3e3`)
- **Verification on `adbfce3e3`:**
  - `.venv/bin/ruff check --no-cache experiments tests/experiments`: passed (`All checks passed!`).
  - `pytest` (`test_slice30_ws1.py`, `test_slice30_ws2.py`, `test_tc5_gpu_v2.py`, `test_slice25_ws1.py`): `49 passed, 1 skipped` (`sqlite_vec` optional in base `.venv`).
  - `scripts/agent-lint.sh`, `scripts/agent-typecheck.sh`, `scripts/agent-lint-md.sh`: passed.
  - **CPU `x86_64` Track 4 (`sdk_benchmark.py`):**
    - `track4-scale-latency-1k` (`smoke=True`, 20×5=100 samples): **4/4 `complete`** (`python` `p99=4.231 ms`, `typescript` `p99=7.107 ms`, `rust` `p99=4.628 ms`, `mcp` `p99=27.734 ms`).
    - `track4-scale-latency-10k` (`smoke=True`, `use_default_embedder=true`, `limit=1`, 20×5=100 samples): **4/4 `complete`** (`python` `p99=118.650 ms`, `typescript` `p99=97.081 ms`, `rust` `p99=89.365 ms`, `mcp` `p99=9368.308 ms`).
    - `track4-retrieval-answer`: **8/8 `complete`** (`python`, `typescript`, `rust`, `mcp`).
    - `track4-ops-parity` (`165e068f1`): **18/20 `complete`**, 2 expected MCP `unsupported_operation`.
    - `track4-ops-mutating`: **31/36 `complete`**, 5 expected MCP `unsupported_operation`.
  - **CPU `x86_64` Track 1 (`competitive_runner.py`, `/mnt/data/fathomdb-track1-venv`):**
    - All 32 `$0` runs (`nfcorpus` retrieval/latency, `10k`/`50k`/`100k` scale sweeps, `design_controls_smoke` retrieval/answer) exited 0 with `status: "complete"` under `/mnt/data/worktrees/fathomdb-0.8.35-bench/receipts/`.
- **Remaining Host-Gated Runs (to mark Slice 30 `LANDED`):**
  1. **RTX 3090 CUDA (`windchill3`) & `TC5` exact-`f32`:** Blocked on host NVML mismatch (`nvidia-smi` `580.178.04` kernel vs `580.196` lib; requires host reboot).
  2. **ARM64 / Jetson Orin (`10.83.10.13`):** Host reachable (`Orin (nvgpu), 540.5.0`); awaiting ARM64/Tegra build & execution.
  3. **Priced `gemini-hydrogen` Design-Controls (`<= $50` cap):** Blocked on `GEMINI_API_KEY` and external held-out Design-Controls corpus (`HITL-03`).
