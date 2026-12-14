# Slice40A qualification repair

## Scope and original outcome

C1 `468744b8f0504b4fc75a9e8e01903ea14f238134` remains the reviewed helper implementation.
The original independent full attempt was NONPASS:70 registered,68 run,62 passed,
6 failed,2 skipped,0 excluded. Its canonical failure marker was41m35s; actual
OS exit remains unknown after outer wrapper143. Original reports and artifacts
remain under the C1 verifier preservation manifest; this repair does not replace
or relabel that attempt. No replacement full gate or campaign ran here.

## Exact corrections

- Merged frozen coordinator `840da50dd` as second parent of `6332cfaf8` so the
  candidate descends the current release baseline and preserves actual C1 content
  provenance. Product `src/**`, `Cargo.toml` and `Cargo.lock` remain byte-identical
  to C1; `src` tree is `888c28be0707acca9f9c1f2db29a35cce9a371ff`.
- Classified `pack_evidence` and `map_ce_winner_to_evidence` explicitly as pure
  client helpers excluded from database query benchmarks. No driver, measured
  route, EARP knob, model or ranking oracle changed.
- Reconciled current signed/live censuses105/63, exact approved member rows and
  four named-spelling removal witnesses. Frozen small fixtures and all existing
  strict added/removed/hash/denylist/order/malformed-count/HITL oracles remain.
- Corrected generated public-doc current census to63; exact source-derived rows,
  determinism and stale-output checks remain unchanged.
- Corrected the pin content pointer to actual C1 commit468744b8f containing Git
  blob `e5f9d0fb3e81efc61fdb30e4c75ae276687b232a`. Seq429 remains separate owner
  authorization. The earlier attempt to redefine the pointer as the ruling
  commit was wrong. Strict provenance tests were preserved and now pass.

## RED and scoped verification

The two newly staged classification witnesses failed first with the expected
SDK registry drift; raw receipt `fathomdb-s40a-qualification-red.log` preserves
both failures. The prior full logs preserve the stale census/provenance REDs.

Scoped governance/pin and generated-doc/plan batches passed. Experiment harness
passed420 with6 skipped; native experiment controls passed64 with8 skipped;
extra SDK parity passed9. Ruff/Pyright passed for changed Python. Canonical
ShellCheck ratchet and Markdown/state checks exited0. Direct unratcheted
ShellCheck reported only pre-existing deferred SC2312; no suppression/ratchet
change was made.

All6 earlier CLI cases passed with the existing owned CLI directory on PATH.
CLI SHA256 is `377dee7c78b9a268d2df67b06cc30044b8552f3c150fc44f6b60aed64d7b8c70`.
Tests and CLI discovery code stayed unchanged. Source equality establishes why
C1 runtime artifacts can serve these scoped checks; they are not represented
as newly built C2 native artifacts.

The first direct release-suite invocation omitted checkout `.venv/bin` on PATH
and failed only the synthetic pip-skew setup with PEP668. Its failed receipt is
retained. The owned-environment rerun uses canonical checkout Python plus pinned
Node/npm and the existing owned CLI directory. It exited0 in80.608s. The existing pip-skew prerequisite check skipped because
setuptools/wheel are absent in owned Python; that is a recorded suite skip, not
a behavioral pass. Its raw log and command environment remain in the accompanying
qualification receipts.

## Limits and next gate

Only six qualification files changed beyond merged coordinator metadata. No
helper implementation, interface, option, limit, auth/source map contract,
allowlist bytes, SDK codec or frozen oracle changed. This repair grants no publication or additional Slice40B authority; coordinator
decisions govern B. A clean corrected candidate and independent review are
provided for the owner to consider a replacement full-candidate exception;
there is no aggregate full-green claim from scoped passes.
