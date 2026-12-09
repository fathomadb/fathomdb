---
title: FathomDB 0.8.36 Slice 52 Status — Physical-Erasure Admission Envelope Catch-22 Fix & Payload-Free Diagnostics
status: CLOSED
date: 2026-12-08
slice: 52
target_release: 0.8.36
---

# Slice 52 Status — Physical-Erasure Admission Envelope Catch-22 Fix & Payload-Free Diagnostics

- **Status:** `CLOSED` (`@reviewer` `gemini-4-carbon-medium` adversarial diff review `VERDICT: APPROVE` at board `#56`)
- **Branch / Worktree:** `dev/0.8.36` (`/mnt/data/worktrees/fathomdb-0.8.36`)

## Root Cause

`physical_erasure::admission::envelope()` previously ran a 10-table full scan on
every `erase_source`, `purge`, `queue_physical_erasure`,
`complete_physical_erasure`, `certify_plain_write`, and CLI
`recover --accept-data-loss --excise-source` call, refusing the entire store
whenever six hard-coded global ceilings tripped (`1 GiB` file size, `100,000`
canonical rows, `256 MiB` total canonical bodies, `2 MiB` largest single row,
`1,000,000` vectors, or `64 MiB` summed across the 9 `physical_erasure_metadata`
tables). Because ordinary writes and monotonic actuation-receipt tables
(`_fathomdb_actuation_receipts`, `_fathomdb_actuation_receipt_source_refs`) are
not gated by those caps, crossing `64 MiB` of provenance/receipt metadata or
writing any `> 2 MiB` canonical row permanently bricked every erasure path
without naming which cap tripped.

## Landed Changes

1. **Retired whole-DB arbitrary admission caps & 10-table scan (`ADR-0.8.28` Slice 52 amendment):**
   - Replaced `physical_erasure::admission::envelope()`'s 10-table scan and six
     whole-store caps in
     `src/rust/crates/fathomdb-engine/src/physical_erasure/admission.rs` with an
     `O(1)` admission seam while retaining true per-operation work and memory
     bounds: single-sourced `MAX_TARGET_CURSORS = 16_384` (enforced fail-closed
     before per-cursor body/provenance SQL loops and before arming
     `VisibilityCoalescingGuard` in `purge_inner`, `excise_source_inner_with_prior`,
     `erasure_queue::preview`, `physical_erasure::capture`, and persisted
     `RootDebt` / `_fathomdb_erasure_requests` decode), incremental `64`-page
     FTS sanitation units, and the `8 MiB` / `16` queued / `4,096` total
     `_fathomdb_erasure_requests` queue budget.
   - Mapped `"physical_admission"` explicitly to `ErasureBlocker::ResourceEnvelopeChanged`
     in `erasure_queue.rs` fallback blocker handling.
2. **Structured, payload-free `physical_admission` diagnostics:**
   - Replaced the opaque static `refused()` message with `refused_limit(limit,
     measured, cap)` (`limit=target_cursors measured=<n> cap=16384`) and
     `refused_reason(reason)` across every `physical_admission` refusal site in
     `admission.rs` and `physical_erasure.rs` (zero user payloads, source IDs,
     logical IDs, or hashes).
3. **TDD regression coverage:**
   - Added `slice52_erasure_succeeds_above_64mib_metadata_and_2mib_row_envelope`
     (proving `erase_source` and `purge` succeed with `> 64 MiB`
     `_fathomdb_actuation_receipts` and `> 2 MiB` canonical nodes).
   - Updated `unsupported_native_envelope_refuses_before_deletion_or_debt` to
     verify `MAX_TARGET_CURSORS = 16,384` fail-closed refusal (`16,385` cursors,
     zero rows deleted, zero debt, payload-free `limit=target_cursors` detail).
   - Updated `slice38_erasure_and_audit.rs` (`> 2 MiB` edge `properties`
     write/erase symmetry), `slice85_physical.rs` (unrelated `> 2 MiB` write
     no longer bricks queued `ExplicitMaintenance` tickets while
     `ResourceEnvelopeChanged` remains intact), and `physical_metrics.rs`.
4. **Docs, ADR & follow-on ledger:**
   - Amended `dev/adr/ADR-0.8.28-resumable-physical-cleanup.md`,
     `dev/design/explicit-maintenance-erasure/production-design.md`,
     `dev/interfaces/contracts/erasure-maintenance.md`,
     `docs/operations/erasure.md`, `docs/reference/errors.md`, `CHANGELOG.md`,
     and `dev/plans/0.8.36/plan.md`.
   - Tracked explicit opt-in operator CLI actuation-receipt pruning
     (`fathomdb doctor prune-receipts`) in
     `dev/todos-and-considerations-ledger.jsonl` (`seq 396`,
     `TC-5761c17f-2e90-424f-901f-a48b31a6aab1`, `area: release/0.8.38`) so
     default `(scope, operation_id)` idempotent replay semantics remain
     unchanged.
