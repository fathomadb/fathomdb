---
title: 0.8.37 group-aware grouping independent code audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Read-only critique: group-aware bounded grouping in 0.8.37

Date: 2026-12-12. Source checkout `/mnt/data/worktrees/fathomdb-0.8.37`, base `0fee614bf`. No repo edits, tests, model runs or measurements. This is an independent architectural assessment of the supplied review, not a recorded owner ruling.

## Recommendation

Agree with the central scope correction: ship/qualify anti-skew bounded grouping on the existing flagship pipeline before proposing a new exhaustive global retrieval executor. The previous analysis was accurate about global exactness but prematurely converted technical feasibility into a dual-mode release commitment. Group-aware candidate admission is a higher-leverage hypothesis than merely raising/refilling ungrouped candidate caps. Do not add an Exact enum or capability matrix solely to reserve a future design. A product API must describe what is actually supported.

## Eight key findings

1. **The vector seam is real.** `packed_vector/mod.rs::scan_validated_chunk_filtered` validates lifecycle/time/status/attribute eligibility, computes Hamming distance and calls `push_candidate` into one global top-k heap. `search_filtered_with_explain` already loads chunk attribute BLOBs from `_fathomdb_vector_chunk_attrs`; `score_preselected_rowids_filtered` is a separate slot loop with the same global candidate heap. A selected grouping property's typed slot value can feed a group-aware admission data structure before Hamming shortlist truncation. Both paths need the change; the group key must be loaded even when it is not itself an attribute filter. Packed keys cover declared node Filterable projections (`vector_storage.rs::desired_vector_attr_names`), so node/edge domain semantics still need explicit specification.

2. **Per-group limits alone are not globally bounded memory.** Keeping m children for every encountered group consumes O(G*m) candidates/keys over G groups. Maintain a separate total candidate/group budget and a capped retained-group map/heap (or another verified bounded design). Hashing/copying arbitrary-length property strings also has cost; bound accounted bytes, not only row counts. A single vector pass has O(N*ceil(d/word)) distance work plus grouping overhead; it is O(1) passes, not O(1) time. No constant latency or RAM claim is established by the code inspection.

3. **Candidate quota must not silently equal final max_per_group.** Keeping only one Hamming-best child when the response requests one child per group can evict the group's strongest f32/CE child. Example: child A1 is better in Hamming; A2 is worse in Hamming but has much higher CE relevance. Group-aware selection should use a bounded internal candidate allowance per group (possibly > final max_per_group) and a total budget, then select final winner/max score after the intended scoring stage. This still trades recall for budget; it does not eliminate all duplicate-skew or ranking loss.

4. **Protect diversity through every truncation boundary.** A diversified vector shortlist can be overwhelmed again by lexical or graph results at fusion/hydration/CE-pool selection. `search/fusion_stage.rs` invokes the text collector with finite limits and hydrates only a bounded final/rerank pool; `rerank.rs::blend_ce_norms` consumes only top-N. FTS-only and relational-preselection routes need a real design, not an assumption that packed-vector work covers them. FTS can use bounded group-aware scanning/refill before its own cutoff, with explicit work budget; a SQL partition/window rewrite may require sorting a large match set and should be profiled rather than assumed cheap. Graph contributions likewise need preserved identity and bounded diversity.

5. **Define fusion semantics rather than collapsing each arm independently by accident.** Existing `fusion.rs::fuse_records` uses per-record positional arm ranks. Group-aware candidate collection can preserve original rank information; renumbering after per-arm collapsing can change score meanings. Select CE candidates with a declared group-diversity policy, freeze that pool, normalize once, and then apply final group selection. Current `rerank.rs::blend_ce_norms` min-max normalizes its selected pool and appends its raw-RRF tail. A grouped response cannot sort that mixture by a single float as if it were calibrated. Shared group max/winner/tie semantics must specify how scored and unscored candidates are handled; final output should not imply that all returned groups received CE if some did not.

6. **No new exhaustive executor reduces snapshot burden but does not remove WAL pinning.** `search/fusion_stage.rs` opens an attributed read transaction and performs work inside it. A one-pass search still pins a read snapshot during its lifetime. The defensible claim is no additional exhaustive-rescan design is required; cancellation, snapshot consistency, resource budgets and held-read duration still need regression/performance checks. Full hybrid+CE compatibility is a plausible design goal, not something already proved merely by changing the vector heap.

7. **Telemetry must state scope and stage.** A boolean named exhausted is ambiguous: did the corpus stream finish, did a candidate budget run out, or did CE capacity fill? A count must state what was examined (eligible vector slots, lexical matches, fused records, CE pairs, groups). Scanning all binary slots does not establish global final-score exactness after pruning. Keep visible scope/lifecycle rules and non-disclosure behavior; measure what is useful without reporting cross-scope counts. Deterministic typed key equality, missing-key handling, per-scope group identity, stable ties and evidence/snippet alignment belong to one shared contract.

8. **The public-contract argument is directionally right, but permanent lock-in is overstated.** FathomDB's decision index explicitly retains a pre-1.0 no-shims/no multi-release deprecation policy. Public changes require contract/ADR work and parity, but are not literally permanent. Avoid speculative fields because of cost and misleading semantics, not a false assertion that pre-1.0 APIs can never change. An options object/non-exhaustive Rust type can ease future extension; adding JSON/TS/Python fields later still requires real codec, validation, binding and continuation review.

## Suggested bounded deliverable and evidence

One grouping option with declared Filterable key and final child count; internal group-aware candidate allowance and total work/memory budgets. Admission is after relevant eligibility and before each lossy cutoff. The CE pool contains diverse groups while keeping enough child alternatives to preserve scorer quality; final max score/winner is among evaluated eligible children, not global corpus. No public Exact mode and no exhaustive alternative for .37 absent approved consumer demand.

Minimum diagnostic fixtures: dominant A across chunk boundaries with B/C just past old top-k; A1/A2 Hamming-to-f32/CE reversal; dense unique keys and very long keys; missing keys and typed scalar collisions; FTS-only, filtered preselection, vector, hybrid, graph; scope/frozen/lifecycle; pool smaller than requested groups; CE absent/failure and appended-tail behavior. Compare no-group baseline on normal diversity, group coverage, relevant-child retention, scorer count, peak bytes and paired latency. An independent small complete oracle explains approximation loss; it is not a production exact executor.

Do not increase the earlier goal probabilities solely from this design argument. It likely improves implementation focus and plausible anti-skew behavior; measured group coverage and end-to-end quality/latency remain unproven.
