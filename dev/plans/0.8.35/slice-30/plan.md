# Slice 30 Plan — `TRACKS-ONE-FOUR`

**Goal:** Execute Track 1 (Evidence Sufficiency & Embedded Retrieval vs. SQLite+FTS5, SQLite+FTS5+`sqlite-vec`, and LanceDB) and Track 4 (Cross-SDK, MCP & Hardware Matrix across Rust, Python, TypeScript, MCP, and `TC5` exact-`f32` fidelity) on the frozen `0.8.34` / release-mode `0.8.35` candidate surface, producing verified, receipt-backed results for Slice 50 (`docs/benchmarks/`).

## Slice Prep & Non-Goals

- **Product freeze (`0.8.35/plan.md`):** Root `Cargo.toml` remains `0.8.34` until Slice 50; do **not** modify `src/rust/crates/*` product code in Slice 30 unless an escalated bug is found.
- **No host paths or raw dumps in git:** Instantiate resolved configs containing absolute host paths or binary SHA-256s in an external private directory (`/mnt/data/fathomdb-0.8.35-bench/`, with `FATHOMDB_BENCH_TRACE_ROOT=/mnt/data/fathomdb-bench-traces/`). Commit only portable templates and path-free receipts/scoreboards under `experiments/`.
- **Single RTX 3090 GPU pin:** All CUDA runs mask the host to `CUDA_VISIBLE_DEVICES=GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b` (leaving the second RTX 3090 and Quadro K620 free); inside the masked process, `embed_device` is `cuda:0`.
- **GPU Availability & Backoff Protocol:** Check `nvidia-smi` before CUDA runs; if NVML/GPU is unavailable or shared-host load is high, complete CPU (`x86_64`) and `$0` dry-run workstreams first and report CUDA/Orin/API-key/corpus gates cleanly rather than stalling.

## Workstreams

1. **WS-1 — TDD Harness & Adapter Fixes (Before Live Runs):**
   - **`experiments/adapters/_common.py` (`ReaderJudgeClient`):** Implement live `google-genai` `gemini-hydrogen` reader & judge calls when `dry_run=False`, enforcing the `$50` cumulative spend ledger and `GEMINI_API_KEY` fail-closed check (unit-tested with `$0` mocked client).
   - **`experiments/adapters/sqlite_fts5.py` (`evaluate_track1_run`):** Add `CheckpointStore` per-query resume for `answer` runs and replace the `cited_pred` heuristic slice with explicit citation/span extraction + host-level abstention scoring (supporting the 5 Design-Controls query classes: `exact-ID`, `paraphrase`, `conflicting-revision`, `missing-evidence abstention`, `graph-hop`).
   - **`experiments/adapters/fathomdb_track1.py`:**
     - Add `ProjectionSpec(name="dense", roles=frozenset({ProjectionRole.SEARCHABLE}), vector=True)` when `search_mode != "fts"` so `_fathomdb_vector_rows` indexes vectors (matching `sdk_benchmark.py`).
     - Increase `engine.drain(timeout_s=...)` from hardcoded `30` to configurable `settings.get("drain_timeout_s", 1800)` for `50k`/`100k` CPU/GPU ingest.
     - Remove the double search in `_search()` when `search_mode != "fts"` and `use_evidence_resolve=True` (call `freeze_read_context` + `search_with_evidence` + `resolve_evidence_many` directly without a redundant `engine.search`).
     - Support `graph-hop` (`edges` / `search_expand_frozen`) and `conflicting-revision` / `valid_as_of` temporal queries (`R35-03`), plus shared precomputed 384-d BGE embeddings for `sqlite_vec_stack.py` and `lancedb_track1.py` parity.
   - **`experiments/tc5_gpu_v2.py` & `fathomdb-tc5-benchmark` CPU/CUDA driver:** Update `tc5_gpu_v2.py` release allowlist under TDD to accept `0.8.34` / `0.8.35` (and masked `cuda:0`), and wire a clean CPU baseline runner (or `tc5_live_executor.py` / `tc5_manifest.py` CPU spec path) for `fathomdb-tc5-benchmark --features tc5-benchmark` against `~/.cache/fathomdb-comp/tc5-10000/` and `tc5-17272/`.

2. **WS-2 — Track 1 & Track 4 Portable Configs, Scale Fixtures & Documentation Hygiene:**
   - Author `experiments/prepare_track1_track4_fixtures.py` to stage:
     - **Track 1:** BEIR NFCorpus (reusing `~/.cache/fathomdb-comp/nfcorpus-input/`, 3,633 docs, 323 queries), `10k` / `50k` / `100k` scale tiers (reusing `tc5-17272/` and explicitly disclosing `50k`/`100k` as `derived_fixture` growth), and Design-Controls 5-class fixture schema.
     - **Track 4:** `sdk.fixture.v2` fixtures across `1k` / `10k` / `50k` / `100k+` scale tiers with deterministic `oracles` for every `latency_capacity` case, plus mutating (`BT-R13`), frozen/evidence, and `graph.expand` cases.
   - Author portable configs (separate config per `scoreboard`: `retrieval`, `latency_capacity`, `answer`) under `experiments/configs/competitive/` (Track 1) and `experiments/configs/sdk/` (Track 4, explicitly scoping Track 4 answer parity to `first_sentence_v1` / retrieval / latency across the 20 measured ops and `mcp_driver` 11-op surface + `MCP_UNSUPPORTED_OPERATIONS`).
   - Verify fixture generation, TDD unit tests (`pytest tests/experiments/`), `ruff`, `scripts/agent-lint.sh`, and `scripts/agent-lint-md.sh`, and **commit WS-1 + WS-2 cleanly** so the git tree is clean before `build_manifest.py`.

3. **WS-3 — Release-Mode Candidate Builds, Isolated Venv & Preflight Validation (On Clean Committed SHA):**
   - Build CPU release artifacts in `/mnt/data/worktrees/fathomdb-0.8.35`:
     - `cargo build --release --locked -p fathomdb-cli --features default-embedder,default-reranker`
     - `cargo build --release --locked -p fathomdb-mcp --features default-embedder`
     - `cargo build --release --locked -p fathomdb-tc5-benchmark --features tc5-benchmark` (plus `-cuda` features once CUDA is available)
     - `src/ts` native build (`node src/ts/scripts/build-native.mjs`)
     - `experiments/sdk_drivers/rust`: `python3 experiments/sdk_drivers/rust/build_manifest.py --profile release --features default-embedder,default-reranker --output ...` (against the clean committed SHA; `--features embed-cuda,rerank-cuda` for CUDA).
   - Provision Python wheel (`scripts/setup-python-owned.sh --provision` for `fathomdb` with `default-embedder,default-reranker`) and `/mnt/data/fathomdb-track1-venv` with `experiments/pyproject.toml` `[track1,llm]` (`lancedb`, `pyarrow`, `sqlite-vec`, `google-genai`) + that built `fathomdb` wheel.
   - Instantiate resolved host manifests in `/mnt/data/fathomdb-0.8.35-bench/`, and run `competitive_runner.py preflight` + `$0` `dry_run: true` and `sdk_benchmark.py validate` on the resolved manifests.

4. **WS-4 — Track 4 Execution (`CPU x86_64`, `CPU ARM64`, `CUDA RTX 3090`, `Jetson Orin`, and `TC5` Exact-`f32`):**
   - **CPU (`x86_64`) now:** Run `sdk_benchmark.py` 4-arm matrix (`rust`, `python`, `typescript`, `mcp`) across `1k`/`10k`/`50k`/`100k+`, mutating (`BT-R13`), frozen/evidence, and `graph.expand`, plus `fathomdb-tc5-benchmark` CPU baseline.
   - **Gated on Host Prerequisites:** Run `CUDA RTX 3090` (`CUDA_VISIBLE_DEVICES=GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`, `embed_device: cuda:0`), `CPU ARM64`, and `Jetson Orin` arms + `TC5` CUDA fidelity once NVML mismatch and ARM64/Orin access are resolved.

5. **WS-5 — Track 1 Execution (`$0` IR/Latency + Priced Gemini Hydrogen Answer Evals):**
   - **CPU (`$0`) now:** Run BEIR NFCorpus (`retrieval` + `latency_capacity`) and `10k`/`50k`/`100k` scale sweeps (`latency_capacity` + `retrieval`) across `fathomdb_track1`, `sqlite_fts5`, `sqlite_vec_stack` (shared BGE vectors), and `lancedb_track1` (documenting FTS-only / non-graph / non-temporal capability exclusions cleanly).
   - **Gated on Host Prerequisites:** Run checkpointed Design-Controls 5-class `retrieval` + `answer` runs with `gemini-hydrogen` (`<= $50` cap) once `GEMINI_API_KEY` and the held-out Design-Controls corpus (`HITL-03`) are provided.

## Acceptance Criteria

1. **WS-1 & WS-2 (Committed Code/Configs):** All WS-1 TDD unit tests, `pytest tests/experiments/`, `ruff`, `scripts/agent-lint.sh`, and `scripts/agent-lint-md.sh` pass cleanly before WS-3 builds.
2. **WS-3 (Builds & Preflight):** Release-mode `fathomdb`, `fathomdb-mcp`, `fathomdb-tc5-benchmark`, `src/ts` N-API, `experiments/sdk_drivers/rust` (`build_manifest.py --features default-embedder,default-reranker`), `fathomdb` Python wheel (`scripts/setup-python-owned.sh --provision`), and `/mnt/data/fathomdb-track1-venv` (`[track1,llm]` + `fathomdb` wheel) build/provision cleanly and pass `competitive_runner.py preflight` + `$0` `dry_run: true` + `sdk_benchmark.py validate` on `/mnt/data/fathomdb-0.8.35-bench/`.
3. **WS-4 & WS-5 (CPU Execution vs Prerequisite-Gated Live Runs):**
   - **CPU (`x86_64`) Complete Now:** Track 4 4-arm CPU matrix (`1k`/`10k`/`50k`/`100k+`, mutating `BT-R13`, frozen/evidence, `graph.expand`, `TC5` CPU baseline) and Track 1 CPU `$0` NFCorpus + `10k`/`50k`/`100k` sweeps complete with validated receipts and zero raw dumps in `dev/plans/`.
   - **Prerequisite-Gated Follow-On:** RTX 3090 CUDA (`CUDA_VISIBLE_DEVICES=GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`), `CPU ARM64` / `Jetson Orin`, and priced Gemini Hydrogen Design-Controls 5-class runs complete once NVML mismatch, Orin access, `GEMINI_API_KEY`, and held-out Design-Controls corpus (`HITL-03`) are provided.

## Review Gate & Closeout

- Independent Carbon adversarial code review (`Model: "pro"`) on WS-1/WS-2 code & fixture changes.
- Reconcile `dev/plans/runs/STATUS-0.8.35.md` static rows and commit `dev/plans/0.8.35/slice-30/status.md` + `release-state-0.8.35.json`.
