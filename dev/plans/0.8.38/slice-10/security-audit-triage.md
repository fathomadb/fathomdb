---
title: FathomDB 0.8.38 Slice 10 — Online Security Audit & Dependabot Triage
status: COMPLETE
target_release: 0.8.38
date: 2026-12-18
---

# FathomDB `0.8.38` Slice `10` — Online Security Audit Triage (`S1-P2`)

**Live Audit Witnesses:**

- GitHub Actions `security-audit.yml` run `49453254497` (`2026-12-15T03:13:37Z`, `completed` / `failure`).
- Live GitHub Dependabot open alerts API (`gh api 'repos/:owner/:repo/dependabot/alerts?state=open&per_page=100'`, queried `2026-12-18`, `29` open alerts — **`0` on shipped manifests**).
- Local `cargo tree -i url:2.5.8 --all-features`, `src/rust/crates/fathomdb-mcp/Cargo.toml`, `deny.toml`, and `.cargo/audit.toml` verification in `/mnt/data/worktrees/fathomdb-0.8.38-s10`.

## 1. Workflow Job & Dependabot Summary

| Surface / Job | Run `49453254497` Result | Shipped? | Summary & Disposition |
| --- | --- | --- | --- |
| `Python pip-audit (shipped manifests)` | **PASS** | Yes | Zero runtime dependencies / zero vulnerabilities on `src/python`, `src/python-cli`, `src/python-mcp`. |
| `npm audit (root & src/ts)` | **PASS** | Yes | Zero vulnerabilities on shipped `src/ts/package-lock.json` and root `package-lock.json`. |
| `Rust cargo-deny & cargo-audit` | **FAIL** (`Run cargo deny check` exited `1`; `Run cargo audit` **skipped**) | Yes | Advisory failures on `url 2.5.8` (`RUSTSEC-2026-0592`) and `rmcp 3.5.1` (`RUSTSEC-2026-0457`, `RUSTSEC-2026-0461`, `RUSTSEC-2026-0462`). See §2 below. |
| `Rust cargo-audit (eval-only competitor drivers)` | FAIL (`continue-on-error: true`) | No | Eval-only `experiments/comp_drivers/surrealdb/Cargo.lock` (`rsa` / `quick-xml`). Non-shipped. |
| `Python pip-audit (eval-only experiments/ manifest)` | FAIL (`continue-on-error: true`) | No | Eval-only `experiments/pyproject.toml`. Non-shipped. |
| `npm audit (non-shipped dev/tools/mermaid)` | FAIL (`continue-on-error: true`) | No | Dev-tooling `dev/tools/mermaid/package-lock.json` (`dompurify` alert `#211`). Non-shipped. |

**Live GitHub Dependabot Open Alerts (`29` total, `0` shipped):**

- `27` alerts (`#213`–`#239`, `filelock`, `low`/`medium`): non-shipped `python/uv.lock`.
- `1` alert (`#212`, `rsa`, `medium`, `GHSA-c38w-74pg-36hr`): non-shipped eval-only `experiments/comp_drivers/surrealdb/Cargo.lock`.
- `1` alert (`#211`, `dompurify`, `high`, `GHSA-hrxw-jjj6-2g2j`): non-shipped `dev/tools/mermaid/package-lock.json`.
- **Shipped manifests (`Cargo.lock`, `src/python/*`, `src/ts/*`): `0` open Dependabot alerts.**

**CI Pipeline Hardening Follow-up:** Because `Run cargo deny check` exited `1` in job `Rust cargo-deny & cargo-audit`, the subsequent step `Run cargo audit` (covering root `Cargo.lock`, `dev/tools/module-boundary-gate/Cargo.lock`, and `experiments/sdk_drivers/rust/Cargo.lock`) was **skipped**. Recommend adding `if: always()` to `Run cargo audit` in `.github/workflows/security-audit.yml` in a follow-up CI hardening pass so `cargo audit` always emits full coverage even when `cargo deny` flags an advisory.

## 2. Shipped Rust Advisory Classification

### 2.1 `RUSTSEC-2026-0592` (`url 2.5.8`, patched `>= 2.5.9`)

- **Reachability (verified via `cargo tree -i url:2.5.8 --all-features`):**
  1. **Shipped normal runtime transitive dependency** of `fathomdb-engine` via `jsonschema 0.18.3` (reaches `fathomdb`, `fathomdb-sdk`, `fathomdb-cli`, `fathomdb-mcp`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-inspector`).
  2. **Shipped optional (`default-embedder`) runtime transitive dependency** of `fathomdb-embedder` via `ureq 2.12.1`.
  3. **Dev-only transitive dependency** of `fathomdb-embedder` via `httpmock 0.8.3`.
- **Action:** Must be resolved by updating `url` to `>= 2.5.9` (`cargo update -p url` across active Rust lockfiles) as a **hard gate before Slice `60` `security-audit.yml` qualification** (deferred out of Slice `10` because Slice `10` keeps `Cargo.lock` dependency resolution untouched offline; online lockfile bump executes before Slice `60` qualification).

### 2.2 `RUSTSEC-2026-0457`, `RUSTSEC-2026-0461`, `RUSTSEC-2026-0462` (`rmcp 3.5.1`)

- **Advisories:**
  - `RUSTSEC-2026-0457` (`rmcp < 3.7.0`): OAuth metadata / SSRF in `auth` feature.
  - `RUSTSEC-2026-0461` (`rmcp < 3.6.0`): Streamable HTTP server tool cache (`transport-streamable-http-server`).
  - `RUSTSEC-2026-0462` (`rmcp < 3.9.0`): Streamable HTTP client body buffering (`transport-streamable-http-client`).
- **Compiled feature audit (`src/rust/crates/fathomdb-mcp/Cargo.toml`):**
  - Production `[dependencies]` line `25`: `rmcp = { version = "=3.5.1", features = ["server", "macros", "transport-io"] }`.
  - Test `[dev-dependencies]` line `59`: `rmcp = { version = "=3.5.1", features = ["client", "transport-async-rw"] }`.
  - **None** of the vulnerable `auth` or `transport-streamable-http-*` features are enabled or compiled in FathomDB (`fathomdb-mcp` is stdio-only).
- **Action:** Retain `rmcp = "=3.5.1"` per `S1-P7` in Slice `10`. Before Slice `60` `security-audit.yml` qualification, record an explicit owner choice between:
  1. Adding documented uncompiled-feature ignores for `RUSTSEC-2026-0457`/`0461`/`0462` in `deny.toml` / `.cargo/audit.toml` (with feature-guard comments), **or**
  2. Owner-approved `rmcp` bump to `>= 3.9.0` with full MCP wire/tool regression verification.

### 2.3 Active Allowlist Retention (`RUSTSEC-2024-0436`, `paste 1.0.15`)

- `paste 1.0.15` (unmaintained) remains actively present in `Cargo.lock` via `gemm 0.19.0 -> candle-core-fathomdb 0.13.0` (`default-embedder`).
- **Action:** **Keep** `"RUSTSEC-2024-0436"` intact in both `deny.toml` (line `10`) and `.cargo/audit.toml` (line `6`). Do **not** remove it in `0.8.38`.
