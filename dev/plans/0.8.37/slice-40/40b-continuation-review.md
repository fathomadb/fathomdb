---
title: Slice40B continuation independent design review
status: CLOSED
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B continuation refinement — independent read-only design review

APPROVE. No P0/P1/P2 design finding remains in the reviewed refinement.

Reviewed draft SHA256:
`f4147e0ab9c208608e6feb99cd010faae1bc638cdc8f639ce02744d42aceda4e`
(`/tmp/fathomdb-s40b-continuation-refinement.md`), together with the original
bindings P2 review and evidence-witness audit. The draft was authored by the
other planner/Root; this review performed no source edits, tests, builds, model
work or implementation commission. Heavy40B pause remains in force.

## Why the previous gap is closed in the design

- The final physical occurrence stream is committed while authenticated actual
  scope/class/locator ownership is available, before output conversion removes
  it. Explicit signed ownerless rowids, checked positive canonical cursors,
  class/scope/ordinal/count and ordered occurrences prevent public-ID twins or
  unchanged-visibility ownerless row replacement from substituting membership.
  No second key vector or public digest accessor is proposed.
- The private skipped witness on an existing non-exhaustive value plus an
  explicit documented public VALUE comparator adds no Engine verb/exported
  type or CE/lexical route. None/None is false; clone preserves comparison state;
  serde/Debug/public Eq/native output deliberately do not reveal it. Public
  comparator status is acknowledged, not hidden behind doc(hidden).
- Complete stable public material is a separate obligation from physical
  identity. Count/order/multiplicity and every rendered positional companion
  are bound. Fixed100 actual-route replay, complete pre/post VisibilityState,
  retained frozen authority, scope/epoch/store authority and post-validation
  presentation prevent page-dependent ranking/refill/quota reset.
- Evidence enrichment explicitly uses the current key and complete stable
  Payload plus authenticated plaintext generation/existence, not randomized
  nonce/token equality. Original immutable server-minted raw refs remain bound
  to cache authority; fresh refs are discarded only after all stronger checks.
  No resolver, old-ref decoder or extra source-body load is introduced.
- Stronger witness-only failure clears the evidence-domain proof to None and
  never leaves a physical-only Some. Ordinary SDK mint-required errors/success
  semantics are preserved; only MCP initial/replay requires the stronger proof.
  This avoids broadening ordinary SDK frozen invalidation or treating a
  conservative continuation stale result as global frozen-context invalidation.
- The proposed shared already-loaded-subject validator is explicitly factored
  at the resolver's existing pre/subject/post checkpoints, with exact artifact
  filter/lifecycle/source/provenance/dependency predicates and the additional
  EvidenceGraph partition where applicable. SearchNoGraph is not assumed
  equivalent. Snapshot/key/time/scope/context/generation checks remain explicit.
- Existing1MiB-entry/16MiB-session/shared16MiB-request and per-bucket256 caps
  remain. Arc lifetime retains the charge through in-flight ownership. No new
  staging allowance, public operation/type, graph route, historical route,
  model/CE scope or monetary/campaign budget is required by this design.

## Source checks

- `evidence/codec.rs:122–140` defines Payload; `:174–245` canonically encodes
  current-key MAC, six commitments, generation protection, score/rank/graph
  fields and token bound. The draft covers all stable members and additionally
  names contribution schema/version; only generation nonce/ciphertext are
  replaced with verified plaintext generation in comparison.
- `evidence/ranked.rs:125–315` shows mint's source/lifecycle/provenance validation,
  payload/token construction and final sidecar positions. `:412–578` shows
  resolver-only edge partition and artifact-filter checks which mint cannot
  assume from search; `:1091–1115` checks decrypted generation validity and row
  existence. These gaps are now explicit stronger-proof obligations.
- `frozen_read.rs:295–350` authenticates the current frozen token/key/database/
  scope/context. `:354–525` enforces surface-specific snapshots; in particular
  EvidenceGraph at477+ cannot be replaced with SearchNoGraph at428+.
- `read.rs:74–90` defines the complete six-field VisibilityStateV1 named in
  the draft. `search_api.rs:332–345` currently authenticates before reader
  dispatch, so same-reader reauthentication/partition proof in the draft is a
  necessary implementation change rather than an existing guarantee.
- `search_types.rs:569` and unchanged legacy
  `tests/default_slices/slice50_record_identity.rs:539–557` preserve the separate
  ownerless+explain whole-request Storage boundary; nothing in this refinement
  authorizes a new structural lifecycle mapping.

## Qualification obligations, not runtime approval

Approval is for the exact normative design. Before continuation RED, the ADR,
surface lock and affected contracts must record its carrier/comparator/encoding,
stronger-proof failure semantics and fixed replay algorithm. The encoding must
use one explicit version/tag/byte-order policy in its implementation and tests.

In particular, implementation must prove same-reader pre-copy reservation across
mint and retained source-cache/property/token/staging coexistence; preserve old
resolver validation/error ordering; reauthenticate the original context under
that same snapshot's current key; and bind immutable ORIGINAL raw ref authority
without comparing fresh randomized token strings or adding an uncharged third
state allocation. All are already required by the reviewed text.

The requested real-DB/property/serde/Debug/key-rotation/partition/generation/
source-size/Arc-eviction RED witnesses remain mandatory. The design does not
establish runtime correctness, allocator bounds, a qualified CPU result or
permission to restart heavy40B work during A verification.
