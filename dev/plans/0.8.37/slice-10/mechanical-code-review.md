---
title: Independent mechanical runner code review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Seq-426 mechanical runner FIX-1 re-review

Verdict: APPROVE reviewed experiment-only code. No remaining P1/P2 findings.
No model, store setup, benchmark or campaign attempt was executed in review.

All three prior P2 findings are resolved:

- Canonical source_paths now binds the real workspace ROOT/Cargo.lock. Added
  regression checks actual path/existence. Product-directory equivalence,
  qualified owned wheel/native/lock bindings and clean candidate checks remain.
- Query watchdog now installs SIG_DFL termination and a30second real timer,
  rather than relying on a deferred Python exception callback around Rust.
  Each query's in-flight marker is persisted before arming/calling; previous
  completed calls remain on disk. Parent captures nonzero signal exit and stops
  without a retry, preserving partial receipts. The new actual subprocess test
  blocks in libc sleep via ctypes and confirms SIGALRM termination, exercising
  the native-block problem without mocking any DB/model. Final campaign elapsed
  is checked <=1200seconds before a complete result can be assigned.
- Assets must equal exactly the six qualified loader paths/digests from the
  unchanged input inventory, in addition to actual file rehashes. Duplicate,
  arbitrary and altered-digest substitutions fail. XDG_CACHE_HOME overrides
  outside the established cache are refused before model open. The concrete
  runtime plan must still bind those exact assets and qualified native/wheel.

Inspected staged RED logs for the new regressions and supplied GREEN log:
41passed. Independently ran the three focused regression tests using the owned
interpreter/cache disabled: exit0,3passed/38deselected. No inference involved.

The rest of the full runner was re-read: actual public API fields, fixed view,
canonical readback slots, ready decimal counters, vector-only readiness and
profile/1000coverage match source contracts. Literal target membership and
finite CE/score/provenance checks run for every warmup and timed call. Fixed
schedule remains600total search calls across10fresh serial query processes;
complete summaries require full blocks. Raw result IDs/hashes remain empirical
observations, never exact top10 gold. Ranking_oracle_status stays unverified,
quality claims empty; exact-oracle SDK runner/product code are unchanged.

This approves the experiment-only implementation under seq426. Before the one
measurement, root must finish the authorized scoped checks, bind the actual
prospective classification authority/input manifest, commit reviewed source and
run with a frozen clean candidate. Preserve the approved20minute/setup/query
and byte budgets, no retries/model downloads and no additional full workspace
gate. A schema/fixture/runtime/readiness/mechanical failure remains a blocked
final observation, not permission to repair-and-rerun the spent campaign.

Classification and summary sidecars must bind actual source/result hashes;
DATA_PLANE timing/resource/count observations do not ratify derived ceilings,
prove exact ranking or authorize subsequent feature work/publication. Existing
606a99e61 full verification remains the product baseline; this new diff's scoped
validation must not be described as a fresh full workspace run.
