---
title: Slice 40B bindings handoff
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B binding specialist — owner-requested pause, 2026-12-13

## Exact checkout and safety

- Parent `/root` ordered STOP NEW IMPLEMENTATION and next-session handoff at 19:55 local. All work stopped; final already-running focused Rust check was reaped exit0 at 19:56. NO live tool sessions/jobs remain.
- Checkout `/home/coreyt/.codex/worktrees/s40b-bindings/fathomdb`; branch `llm/0.8.37-s40b-bindings`; unchanged HEAD `ecb4ce8845d77d2783f24a7e07b032e4ec70b35c`.
- **26 changed/new tracked paths, all staged; no unstaged diff. NOT committed or independently reviewed; NOT integratable.** No hooks bypassed. A normal commit was deliberately not attempted because source is partial, not yet rustfmt/scoped-lint/surface-qualified.
- Preserved full binary staged patch `/tmp/fathomdb-s40b-bindings-paused.patch`, SHA256 `5e310b4bdfa0a8d8aca8d8bbc7e312b74c3210d73faa9a13856346a43222e250`.
- No engine/core/RustSDK, release-state, ledger or MCP files edited. No merge/push/PR/full gate/campaign/models/GPU/paid runs. No worktree deletion. Owner pause after40 still binding: no50/publication.

## Implemented partial source (not a delivery claim)

- Four Python frozen dataclasses and TS interfaces; public exports, optional collapse on ordinary/frozen/text/property/evidence requests and optional grouping diagnostics.
- Python private strict name/quota codec, Hypothesis codec tests, grouping JSON mapper. Shared result mapper caches native results list ONCE; ordinary/text/property now use it. **Individual hit.id getter is still accessed twice and needs correction/proof.** Existing exception behavior must remain.
- TS private closed control codec and redacted diagnostic mapper; ordinary/frozen/text/property/evidence existing route forwarding. Manual lexical constructors replaced by shared mapper. TS typecheck passed before the final native admission additions; no source TS changes after it except ratified fixture correction.
- Existing PyO3/NAPI routes append optional collapse_json,32KiB pre-serde limit, closed two-field parser/default quota1, optional grouping_json output. PyO3 explicitly declares already-locked serde; Cargo.lock delta is exactly one serde dependency edge for fathomdb-py, no version resolution changes.
- Evidence request uses existing public `.collapse`, no invented builder/op. Current upstream evidence witness deliberately remains None pending core agent's genuine mint proof; no workaround.
- Private mirrored grouped_output.rs typed walkers count retained String/Vec capacities, property/map/container allowances, explain/snippet/CE/grouping/evidence fields and conservative overlapping native/getter/Python/JS text+containers. Count-first actual serde writer and bounded exactly reserved output writer for grouped CE/grouping JSON. Successful grouped native routes check before clone; absence preserves old admission behavior.
- Private guarded convert_search_result and cfg(test) thread-local conversion-entry counter, no exported native hook/op/type. Engine routes use guard; evidence guards whole nested result before existing From conversion.
- No Graph/search_expand explicit collapse refusal plumbing yet, no MCP, no exact additive declaration registration/normalization yet. Native stub has approved grouping_json plus5collapse kwargs but strict normalization not updated.

## Actual tests and receipts

- `/tmp/s40b-bindings-ts-red.log`: actual TS missing CollapseOptions/module/options/grouping RED; also new invalid ProjectionSpec fixture missing fts/vector.
- `/tmp/s40b-bindings-python-red.log`: meaningful installed-owned-wheel RED ImportError missing CollapseOptions. Two earlier invocation attempts hit source-shadowing/conftest import setup; not product RED. Correct scoped invocation: `PYTHONPATH=$PWD/src/python/tests .venv/bin/python -m pytest -o pythonpath= --import-mode=importlib ...`.
- `/tmp/s40b-bindings-python-green1.log`:11 codec/property tests PASS; realDB fixture failed provenance source_version_conflict BEFORE retrieval. Not a product regression. Corrected fixture has NOT been rerun due owner stop.
- Parent ratified ONLY: NEW TS ProjectionSpec add fts:false/vector:false; NEW Python/TS fixture id→logical_id/logicalId and shared source version→unique group-v{i}. Assertions and legacy fixtures untouched. Applied/staged; no runtime/provenance relaxation.
- `/tmp/s40b-bindings-ts-check1.log`: tsc noEmit exit0 after initial TS implementation. New stubs/metadata normalization still pending.
- Ruff for changed Python runtime files passed before final types.__all__/native-stub-only edits.
- `/tmp/s40b-bindings-output-red.log`: actual Rust missing grouped_output module E0432 RED.
- `/tmp/s40b-bindings-output-green1.log`:2/2 focused PyO3 release tests pass: actual serializer escape/count/cap equivalence; realDB-minted empty grouped receipt with oversized retained Vec capacity refuses, legacy absence bypasses.
- `/tmp/s40b-bindings-converter-red.log`: actual E0425 missing private guard/counter RED.
- `/tmp/s40b-bindings-output-green2.log`:3/3 focused release tests PASS, including overflow refuses BEFORE native converter entry (counter unchanged). Final command OS exit0, session reaped. This tests retained-capacity overflow, NOT yet a large actual body/metadata output route.
- `/tmp/s40b-bindings-surface-red.log`: strict parsed Python source declaration mismatch1759vs1729, expected before exact approved additions. Native stubs subsequently edited but old normalization/digests left unchanged. Do not regenerate baselines or loosen counts.
- No NAPI compilation/native load or TS runtime test yet. No current full green claim.

## Owned environments/artifact identity — stale relative to final source

- Own `.venv`, created with canonical setup-python-owned.sh --provision, production features `pyo3/extension-module,default-embedder,default-reranker`.
- All cargo/setup commands used CARGO_TARGET_DIR=/mnt/data/worktrees/s40b-bindings-target, CARGO_PROFILE_DEV_DEBUG=0,CARGO_BUILD_JOBS=4. Product executions used FATHOMDB_EMBED_DEVICE=cpu and FATHOMDB_RERANK_DEVICE=cpu; no model downloads.
- Own src/ts/node_modules via npmci with pinned npm11.20/Node26.13 PATH. No TS native artifact built.
- Latest own Python receipt `.cache/agent/python-native.json`: source ecb4ce884, dirty delta69860100788e391f74d100b8b1efd5d08ee33d269b8ad4e40b0f15fa5ef8a8e4, lockacabf3485337785bf41051563604019710424d55d064d7a1f78089680a35994b; wheel `/tmp/fathomdb-owned-python-a7c7_h61/fathomdb-0.8.36-cp310-abi3-manylinux_2_39_x86_64.whl`, SHA29fa4e13cb463924cdeabe0e8b5841d58da95afbdbe63ea0f15ba7b6b2a17113.
- Loaded native `/home/coreyt/.codex/worktrees/s40b-bindings/fathomdb/.venv/lib/python3.12/site-packages/fathomdb/_fathomdb.abi3.so`, SHA822ad6cb3c1b589463fea0c022faed7048ea85f602da8febf87fc5beb24801f8, Python3.12.3.
- **That installed wheel predates final output admission/exports/stubs/fixture correction. Do not claim it qualifies current source.** Need canonical clean-commit/freshnonce refresh before final qualification.
- First rebuild failed undeclared serde and nonexistent with_collapse; full diagnostics in rebuild1.log. Corrected explicit dependency/public field. Rebuild2 failed --locked dependency-edge mismatch; corrected offline full cargo metadata (no-deps had not updated lock). Rebuild3 succeeded. No bypass/manualnativecopy/editable install.

## Remaining next-session work / concrete risks

1. Get exact upstream core stable-mint proof checkpoint via Root, and Root's new execution-hold controller commit before final B full. Do not merge dirty core source or infer authority from physical-only proof.
2. Finish/refine native/host phase model and adversarial review. Current allowances are conservative declared model, not allocator/RSS proof. Cover many small metadata objects, Unicode/control-heavy outputs, exactcap±1, actual large realDB bodies BELOW core allowance but ABOVE native shared peak, evidence overlap, CE/json encoder-entry control and phase release. Private EvidenceRef exposes len notcapacity: current walker charges len for original token; must prove mint format allocation capacity bound or conservatively resolve this seam WITHOUT new public helper.
3. Python: cache each native id/properties/getter as needed, retain exception propagation; add repeated-getter regression and all frozen/evidence/property routes. Current grouped test hasn't reached retrieval after approved fixture correction.
4. TS: `maxPerGroup ?? 1` currently accepts explicit null; tighten according closed input contract next session with RED. Source should reject surrogates/unknown fields/unsafe ints, preserve absent/null diagnostics. Need actual CE-enabled NAPI artifact, loadedhash, runtime routes; production entrydist/index.js differs from testdist/src/index.js.
5. Explicit GraphArm/expand native+host admission refusals incl frozen, active-view validation and reusablecontext semantics. Preserve standalone graph closed argument lists and lexical CE refusals.
6. Exact Python additions registry/manual normalized signatures/stub reversal, TS surface declarations, binding-facing docs. Preserve frozen baseline/digest and40A additions/count63/105/pin468. Don't regenerate goldens/manifests.
7. MCP still **entirely untouched**, and Root explicitly owns any separate commission: immutable canonical fixed100 same-route proof, full VisibilityState, private comparator+stablematerial, original evidence refs/frozenauthority, scoped stale behavior;1MiB entry/16MiB acrossbuckets LRU+Arc lifetime; count-first output/stdio actual ID and serializers. No witness-None fallback.
8. rustfmt/scoped lint/typecheck/targeted runtime checks; independent read-only review; Root commissions ONE B full and CE/actual2core later. No new gate/campaign authorization inferred.

## Budget accounting

- Conservative charge for THIS specialist: **20min engineering;5min host setup+scoped verification** inside assigned60min, not new budget. Log creation/modification stamps establish setup19:42:59→19:45:16(137s), rebuild1~3s, rebuild2~1s, rebuild3~9s, outputRED~15s, first focused Rust~48s, converterRED~2s, final focused Rust~8s; npm<1s, other scoped checks only seconds. Rounded5min covers remaining invocations.
- Initial parent overall40B reported~32min verification used (core30+controller2); parent must aggregate this5min plus all concurrent specialists, preserve75min reserved full+CE/lowcore. Optional45min campaign budget untouched and separately authorized; never silently spend it.
