---
title: FathomDB 0.8.37 environment and scaffold
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Slice 0 — environment and release scaffold

The dedicated `dev/0.8.37` worktree was created from live-verified `origin/main`
`0fee614bf5d1bcd6df61f917656dee2f6a2d5324`. The primary checkout and its
existing changes remain untouched. General preflight passed before creation.
Post-create scoped preflight correctly refused `no-active`: all earlier releases
were published. Creating this planning-only state/board pair commissions planning;
it does not authorize Slice 10 implementation or public publication.

## Environment observations

- Rust/Cargo 1.95.0, Python 3.12.3, Node 26.8.2, npm 12.0.2 observed.
- No checkout-owned `.venv`, root `node_modules`, or TS `node_modules` yet.
  Product build/test execution is not certified; never borrow another venv.
- `/mnt/data` has 608 GiB free; root filesystem has 140 GiB free.
- Sandbox `nvidia-smi` failed to communicate with driver. This establishes no
  usable GPU in the current executor; it does not diagnose the host driver.
- CUDA 12.6 toolkit directory exists; do not change drivers or primary toolkit.
- Linux x64 local reads work. Windows/macOS/Linux ARM64 and Orin execution
  remain untested in this planning session; historical release receipts are
  context only. No remote host or CI jobs were started.
- Live GitHub main branch SHA matches the fork point (2026-12-12).

## Boundaries and next steps

No product code, dependencies, canonical contracts, or published documentation
were changed. Standard audit selection is recorded in the master plan. Future
performance pilots need an owned build, fixed hardware/workload, paired baseline,
and explicit CPU/GPU availability evidence. Plan-only Markdown checks require
checkout-owned tooling; provisioning it is development setup, not product work.
