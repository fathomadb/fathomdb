# 40A qualification repair — independent actual-diff review

APPROVE — no P0/P1/P2 findings in the six-file qualification repair or metadata reconciliation.

Reviewed the actual staged binary diff in `/home/coreyt/.codex/worktrees/s40a/fathomdb`, SHA256 `1e4fff0b11bb24a17c0ea2eb9e60ef4e6278e577f867b0074509b417653fe41e`, after metadata merge `6332cfaf85f058f42c3010c24e89264c832a580a`. No repository edit, test, build, ref mutation or full verifier was performed by this review. Read-only audit facts are recorded in `/tmp/fathomdb-s40a-qualification-repair-audit.json`.

## Source and authority

The merge has exactly C1 `468744b8f0504b4fc75a9e8e01903ea14f238134` and frozen coordinator `840da50ddc12004d78f16f79d43027f5df9b9f0b` as parents. Both remain ancestors. Its changes from C1 are release/ADR/approval/memory metadata; no B implementation is imported. Product Git objects are identical to C1:

- `src`: `888c28be0707acca9f9c1f2db29a35cce9a371ff`.
- `Cargo.toml`: `53c57ead5bebb667c454041a8cc1f499edf5ae45`.
- `Cargo.lock`: `d9e244ab433bfa226f5165bd5d4d7e6d2a6651ed`.

No helper behavior, byte/admission limit, SDK binding/codec, interface, auth/source-map contract, runtime feature or actual signed allowlist bytes changed. The coordinator's pending attempt-1 JSON/status accurately retains NONPASS and no full-pass claim. The inherited broad vector-unknown status wording was identified separately; the coordinator reports correcting it to the actual seq-430 boolean/stop disclosure and null count contract before subsequent metadata reconciliation.

## Exact qualification changes

1. `experiments/sdk_registry.py` adds only the two approved IDs to the existing explicit pure-helper exclusion class. The complete live-operation partition and strict missing/unknown-operation refusal are unchanged. Neither helper gains a measured route, input schema, readiness/timing/normalizer contract, driver, EARP option or campaign capability. Two new classification witnesses require those non-measurement fields to remain null.
2. Current repository census assertions become exactly 105 signed spellings / 63 canonical operations. The explicit expected accumulated allowlist adds precisely `pack_evidence`, `packEvidence`, `map_ce_winner_to_evidence`, `mapCeWinnerToEvidence`. Exact three-SDK companion rows and observed Rust endpoints are independently pinned. The literal expected list matches the unchanged signed artifact and pin.
3. Existing frozen fixture baselines, ordering/hash/count/denylist/provenance/HITL predicates, unknown-operation tests, same-count drift and lazy-repin cases remain strict. Four named helper-removal cases strengthen the exact member/count/refusal checks. Core5/runtime2/recovery5/facade55 boundaries do not change.
4. The pin repairs its actual content provenance, rather than weakening its oracle. `468744b8f:src/conformance/governed-surface-allowlist.json` is blob `e5f9d0fb3e81efc61fdb30e4c75ae276687b232a`, SHA256 `8bd146fe4d120f08a5fc7adeeca643bff1ff13822eb9e4432b406f3d19b68dd9`. Those hashes, members and counts remain unchanged. Seq-429 authorization remains separate. C1 is now retained in ancestry, so the pointer is resolvable from an ancestry-preserving landed history.
5. The sixth file, `scripts/tests/test_generated_public_docs.py`, changes only the current operation census 61→63. Exact generated rows, SDK endpoints, determinism and stale-output checks are preserved; no generated golden was refreshed.

## Actual scoped evidence inspected

The two new classification witnesses first failed with the strict registry-drift error (`/tmp/fathomdb-s40a-qualification-red.log`). The original full attempt separately retains census/provenance/preflight and CLI-discovery REDs.

The author's completed command receipts and raw logs show:

- Documentation/plan batch, governance/pin batch, actual release-state/preflight checks: exit0.
- Experiment harness: 420 passed / 6 skipped; native controls: 64 passed / 8 skipped; extra SDK parity: 9 passed, all exit0.
- All six original unchanged CLI cases: passed after exposing the owned dedicated-target CLI on PATH. The binary remains SHA256 `377dee7c78b9a268d2df67b06cc30044b8552f3c150fc44f6b60aed64d7b8c70`. No locator/test fix or borrowed binary was introduced.
- Ruff/Pyright, canonical ShellCheck ratchet, Markdown/state checks: reported exit0 with supporting logs. No ShellCheck suppression/ratchet change was introduced.
- The first direct release batch failed the synthetic pip-skew setup under system Python with PEP668; that failure remains retained. The same release batch under the owned `.venv/bin` plus pinned Node/npm and owned CLI PATH completed exit0 in 80.608s. Its pre-existing setuptools/wheel-unavailable pip-skew skip remains explicit; it is not a newly waived test or a claim that this optional check executed.

Receipts: `/tmp/fathomdb-s40a-qualification-scoped-results.json`, `/tmp/fathomdb-s40a-qualification-release-owned-env.json`, `/tmp/fathomdb-s40a-qualification-source-proof.json`, corresponding raw logs, and repair narrative. C1 artifacts are used for these scoped checks only under the proved identical product objects; they are not relabeled as clean C2 native receipts.

## Approval boundary

The repair is suitable for a clean C2 commit with normal hooks and preserved receipts. This approval is not aggregate full-green, feature closure, landing qualification or authority for another full attempt. C1's original full run remains NONPASS: 62 passed / 6 failed / 2 skipped / 0 exclusions, with actual gate OS wait status unknown after supervisor143.

Before any replacement full gate: obtain the owner's explicit exception to the one-candidate allowance, reconcile any newly recorded coordinator metadata so the actual qualifier descends the live baseline, preserve C1 ancestry and exact product objects, prepare source-bound owned artifacts/CLI and both owned Python/CLI PATH entries, then freeze refs/source. No replacement full run or campaign has been authorized or executed by this review.
