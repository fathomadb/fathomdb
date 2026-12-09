---
title: Resumable physical cleanup with scoped foreground admission
date: 2026-11-03
status: accepted
target_release: 0.8.28
supersedes: ADR-0.8.25-dependency-lifecycle-closure.md and ADR-0.8.27-offline-physical-erasure-completion.md (physical retry scheduling and mutation fence only)
---

# Resumable physical cleanup

## Context

Owner-authorized CH1 Phase 2 requires useful unrelated service while physical
cleanup remains owed. Slice 82 repaired the native scan cost; splitting atomic
canonical deletion is not justified by that evidence. The reviewed
Slice 83 design (`../plans/0.8.28/features/slice-83/design.md`, historical, pruned) records the bounded
admission envelope and qualification obligations.

## Decision

Keep synchronous physical-success semantics: success requires structural zero,
original telemetry redaction, retained-term sanitation and successful WAL
TRUNCATE. An incomplete call retains durable debt. No accepted-only success,
cleanup API, deadline or latency guarantee is introduced.

Admit one bounded native operation and delete its full canonical scope atomically.
While sanitation remains owed, allow only certified unrelated plain legacy node
and edge writes, including bounded supersession. Deny affected source and stable
identities, old and new edge endpoints and provenance-owned supersession.
Dependency registration, provenance, receipts, lifecycle operations, administrative
mutations and projection publication remain fenced. Same-batch rows are checked
after earlier effects. Temporary FTS secure deletion prevents survivor updates
from restarting erased-term debt. Existing snapshots run to completion; snapshots
admitted after deletion see complete canonical removal before scoring or limits.

The versioned root journal binds closure IDs, immutable admission scope, exact
dependency generation and a separately certified monotone safe-write watermark.
Missing or inconsistent authority refuses open. Legacy pending journals retain
their conservative validator and global fence.

One Engine-owned worker services committed units, including after reopen and
while idle, without requiring the original argument. It shares the primary
connection, requests priority against ordinary writers, yields between units,
backs off after refusal and joins before connection shutdown. This supersedes the
exact-retry-only and offline-only scheduling limitations of the prior ADRs.
Exact retry and existing offline operator recovery remain supported.

Finalization temporarily gates new owned reader snapshots and waits at most
100 ms per attempt for existing ones. It never cancels readers. After redaction
of original telemetry sinks, persist an identity-free finalization tombstone
under a global mutation fence, then require TRUNCATE before completion. Temporary
source/identity/retry hashes are removed before that checkpoint. The final commit
introduces no subject identity. Existing authorized closure and audit metadata
is retained. New readers resume after each attempt; an external pinned reader
can prolong the post-tombstone mutation fence without a finite upper bound.
A new erase/purge call completes any prior tombstone before processing its own
argument, and cannot return another operation's success as its own.

**0.8.31 targeted amendment (Autonomous mode two-truncate ordering):** In
Autonomous mode only (where `RootDebt` holds only SHA-256 hashes and integer
cursors with zero plaintext selectors), finalization runs the first
`wal_checkpoint(TRUNCATE)` **before** `prepare_redacted` clears
`denied_sources`/`denied_identities` and sets `debt.redacted = true`. If that
first truncate fails BUSY, `debt.redacted` remains `false`, keeping unrelated
plain canonical writes open via `guard_plain_write_inner` + `certify_plain_write`
while denied sources/identities and dependency/actuation/admin writes stay
strictly fenced. Once the first truncate succeeds, `prepare_redacted` + final
`wal_checkpoint(TRUNCATE)` + finalize complete the closure with zero debt
metadata left in the WAL at rest. ExplicitMaintenance tickets retain their
existing scrub-before-truncate ordering unchanged.

**0.8.36 Slice 52 amendment (Per-operation admission bounds & payload-free diagnostics):**
Whole-database arbitrary size/row/metadata ceilings in `physical_erasure::admission::envelope`
(`1 GiB` file size, `100,000` canonical rows, `256 MiB` total bodies, `2 MiB`
largest single row, `1,000,000` vectors, and `64 MiB` across the 9
`physical_erasure_metadata` tables) are retired. Because ordinary writes and
monotonic actuation-receipt tables (`_fathomdb_actuation_receipts`,
`_fathomdb_actuation_receipt_source_refs`) are not gated by those global caps,
crossing `64 MiB` of metadata or writing a `> 2 MiB` row previously bricked all
subsequent erasures permanently (including `ExplicitMaintenance` and offline CLI
`recover --excise-source`) while also imposing a 10-table full scan on every
erasure and certified plain write. Physical erasure work and memory remain
strictly bounded per operation by `MAX_TARGET_CURSORS` (`16,384` canonical
cursors per erasure, enforced fail-closed before any deletion or debt),
incremental `64`-page FTS sanitation units, and the `8 MiB` / `16` queued /
`4,096` total `_fathomdb_erasure_requests` queue budget. Every remaining
`physical_admission` refusal emits a structured, payload-free diagnostic detail
naming the tripped guard or integer limit/cap (e.g., `limit=target_cursors
measured=<n> cap=16384`, `reason=<guard>`) without echoing user payloads,
source IDs, logical IDs, or hashes.

## Consequences

Root and closure blockers persist on synchronous and worker failures. Reopening
can make progress without another public call, but downtime, unavailable original
sinks and external readers remain completion exclusions. Sink identity is never
guessed; wrong, absent, unbound or multiple outstanding original sinks retain
truthful incomplete status. No new schema migration or public governed operation
is required. The end-of-Slice-83 owner decision on the broader physical guarantee
and any specific cleanup API remains open; this decision records implementation
mechanics authorized for Phase 2, not that future product guarantee.

The certified write class excludes application-trigger fallback execution.
Admission reuses the canonical commit path's managed-trigger predicate; that
path disables all triggers through write certification and visibility advance.
Persistent/TEMP application-trigger effects cannot enlarge the admitted scope.
Ordinary writes without pending physical debt retain their prior trigger behavior.
