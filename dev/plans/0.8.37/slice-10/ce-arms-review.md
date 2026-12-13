---
title: Slice 10 unsupported CE arm guard review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 shared-arm CE preflight review

Verdict: APPROVE. No P1/P2 findings in the narrow guard/test change.

The coordinator now validates CE-arm capability after closed shape/scalar
validation and before output creation or fixture/native binding loads. Shared
cases reach every arm; any explicit rerank_depth/pool_n field with a non-Python
arm is rejected. This is conservative even for depth0/poolNone and prevents a
misleading supported-control claim or MCP silently dropping configured CE.
Python-only approved controls/defaults remain unchanged. load_plan remains its
existing shape-only API; actual validate/run both pass through preflight.
No MCP/TypeScript/Rust/product behavior or SDK signature was changed.

New regression test was staged and failed before the helper existed, as shown
in the supplied RED log. Independently ran the test with owned Python and cache
disabled: exit0,1passed/17deselected. Also independently serialized each
MCP-only, TypeScript-only and Rust-only CE manifest into temporary review files
and called actual preflight. All three fail with the intended Python-only
capability diagnostic before nonexistent artifact loads or output creation.
The actual preflight wiring is therefore checked, not merely the helper.

Existing tests/oracles were not weakened. Full unchanged verification still
needs its eventual real rerun/exit; no broad gate or performance claim follows
from this isolated review. B02/B03 exact-oracle blocks and treatment/publication
holds remain intact.

Provenance bookkeeping: this guard changes coordinator bytes after B01 ran.
Preserve B01's actual executed-runner digest and disclose the later narrow guard
plus final coordinator hash separately; do not overwrite historical measured
code identity to make it appear to have included the later guard. No B01 rerun
is justified merely by this fail-closed non-Python-arm change.

Read-only code review; no checkout mutation, model, build or measurement started.
