---
title: "FathomDB 0.8.39 — Slice 10 Status (BASELINE-SECURITY-CI-AND-HYGIENE)"
status: LANDED
slice: 10
release: 0.8.39
branch: dev/0.8.39
landed_sha: 5993806ba
date: 2026-12-23
---

# Slice 10 Status — `BASELINE-SECURITY-CI-AND-HYGIENE`

## Summary

Slice `10` landed linearly onto `dev/0.8.39` (`4a57cd737..5993806ba`, `5` commits) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`).

## Landed Commits

| Commit | Workstream | Summary |
| --- | --- | --- |
| `ae631a16b` | `W10-1` | Resolved deferred `0.8.38` Rust advisories (`serde_json 1.0.157`, `url 2.5.9`, `webpki-roots 1.0.12`, `rustix 1.1.7`, `rmcp = "=3.9.0"` + lockstep `rmcp-macros = "=3.9.0"` per `G1-RMCP-351`), added `fathomdb-mcp/tests/manifest.rs` feature/pin guard, removed stale `RUSTSEC-2024-0436` from `deny.toml` (retaining `.cargo/audit.toml`), and wired `if: always()` on `Run cargo audit` in `.github/workflows/security-audit.yml`. |
| `08049c69b` | `W10-2`..`W10-5` | Fixed `.github/workflows/ci.yml` rerun artifact names (`workspace-tests-${{ github.run_id }}` & `linux-test-artifacts-${{ github.run_id }}`, `overwrite: true`), wired `check-test-target-coverage.py` into `agent-lint.sh`, wired pure-unit `test_slice58_benchmark_integrity.py` into `agent-test.sh`, expanded `check-low-core-concurrency.sh` (+3 targets), routed `check.sh` `perf_gates` through `--release-perf-gates` in `test-rust-workspace.sh`, and added dual-partition disk & stale `/tmp/fathomdb-*` hygiene checks to `preflight.sh` (`test_preflight_disk_hygiene.sh` + 7 callers). |
| `c0723260f` | `W10-6b` | Deleted `22` verified zero-reference `0.8.37`/`0.8.38` intermediate files (`-1,137` net LoC), reconciled post-`0.8.38` internal docs (`dev/design/README.md` -> `27` maintained docs), sanitized prework transcript hygiene, parameterized `fathomdb-cli/src/cli/args.rs` & `scripts/generate-public-docs.py`, and bumped `dev/tools/mermaid/package-lock.json` `dompurify` `3.4.18 -> 3.5.2` (`0` vulnerabilities). |
| `00d14e9a4` | `W10-6a` | Authored accepted ADRs `#110`–`#115` (`ADR-0.8.39-*`), updated `dev/adr/ADR-0.6.0-decision-index.md`, promoted `dev/design/low-latency-observability.md` to `ACTIVE`/`maintained`, and updated `dev/design/document-lifecycle.json` & `dev/design/current-owner-authority.json`. |
| `5993806ba` | `FIX-1` | Switched `preflight.sh` to POSIX `df -Pk` floor division & fail-closed behavior (`22/22` `test_preflight_disk_hygiene.sh`), hardened `manifest.rs` against renamed `rmcp` alias forwarding and exact unsuffixed HTTP/SSE feature names, updated `dev/interfaces/mcp.md` & `dev/design/mcp-adapter/design.md` to `rmcp = "=3.9.0"`, added fail-closed `passed > 0` + live 2-core checks across all 4 `check-low-core-concurrency.sh` targets, tightened CI/workspace gate tests, and refreshed `docs/generated/contributor-map.md`. |

## Double Independent `TIER_DEEP` Adversarial Review

- **Reviewer A (Contracts, Lockfiles, CI & ADRs):** Initial `REQUEST_CHANGES` (`0 P1`, `2 P2`, `5 Nit`) -> **`APPROVE`** on `5993806ba` (`0 P1`, `0 P2`).
- **Reviewer B (Security, Edge Cases, Shell/Scripts, Preflight & Tests):** Initial `REQUEST_CHANGES` (`1 P1`, `5 P2`, `6 Nit`) -> **`APPROVE`** on `5993806ba` (`0 P1`, `0 P2`).

## Key Verification Receipts (All Exit `0`)

- `cargo deny --features default-embedder check` (`advisories ok, bans ok, licenses ok, sources ok`)
- `cargo audit` on all 3 lockfiles (`Cargo.lock`, `dev/tools/module-boundary-gate/Cargo.lock`, `experiments/sdk_drivers/rust/Cargo.lock`)
- `cargo nextest run --no-pager --offline --profile ci -p fathomdb-mcp` & `cargo test --offline -p fathomdb-mcp --test manifest` (`5/5`)
- `cargo check --offline --manifest-path fuzz/Cargo.toml --bins` & `cargo clippy --offline -p fathomdb-mcp --all-targets -- -D warnings`
- `bash scripts/agent-lint-shell.sh`, `bash scripts/agent-lint-md.sh`, `bash scripts/check-module-boundaries.sh`, `python3 scripts/check-public-doc-truth.py`, `python3 scripts/generate-public-docs.py --check`, `bash scripts/check-dev-hygiene.sh` (`699` tracked `dev/` files)
- `bash scripts/tests/test_preflight_disk_hygiene.sh` (`22/22`), `test_ci_rust_workspace_gate.sh`, `test_rust_workspace_gate.sh`, `test_security_audit_workflow.sh`, `test_check_low_core_concurrency.sh` (live 2-core runs across all 4 targets + 0-test fail-closed arm), `test_test_targets.py`, `test_generated_public_docs.py` (`8/8`)
- `PYTHONPATH=. python3 -m pytest -q experiments/tests/test_slice58_benchmark_integrity.py` (`13 passed`)
