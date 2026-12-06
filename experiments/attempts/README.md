# Experiment Attempts Archive (`0.8.35` Pruned)

Raw `.tar.gz` attempt dumps and `*.scratch-record.*.json` files from the `0.8.27` `COMP-01`/`02`/`03` campaigns (`46` files, `4.9 MiB`) were pruned in `0.8.35` Slice 10 (`S2-P2`) to eliminate repository bloat.

- **Historical recovery:** All pruned payloads remain recoverable from Git history (`dev/0.8.35~1:experiments/attempts/`).
- **`0.8.35` raw trace storage:** All raw benchmark traces and multi-hundred-MB outputs belong outside git under `/mnt/data/fathomdb-bench-traces/` (override via `FATHOMDB_BENCH_TRACE_ROOT`), never inside `experiments/` or `dev/plans/`.
