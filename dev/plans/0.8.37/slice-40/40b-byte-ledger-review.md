---
title: Slice40B byte-ledger independent design review
status: CLOSED
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B binding byte-ledger — independent read-only design review

APPROVE, with the stated controlled grouped-success/output scope. No P1/P2 design
finding. This is design approval, not evidence of actual allocation bounds or a
runtime commission. B builds/tests/source edits remain paused during A gate.
Only this /tmp review was written.

The plan correctly replaces per-layer counting with phase maxima of overlapping
owners, checked before allocation. R/N/getter/host/JSON/native/evidence/manual
mapping routes are explicitly included; ownership releases require actual Drop,
not merely crossing crates. Host allowance is declared and qualified for the
supported mapping, not represented as a VM/RSS guarantee. Arbitrary caller
retention/private repeated getter calls after the controlled SDK request and
foreign transport allocations are not silently certified.

## Owned stdio clarification checked against pinned code

- Cargo.lock pins rmcp3.5.1, tokio1.54.1, bytes1.11.1.
- rmcp service.rs:1208 exposes RequestContext.id by borrowed access. The numeric
  and Arc-string RequestId serialize without making a preliminary owned-ID clone.
- rmcp model.rs:572–576 has exactly jsonrpc/id/result outer success fields.
  With final newline, frame syntax contributes34bytes; therefore
  F=encodedID+encodedCallToolResult+34 is correct for this shape. P must use the
  actual complete response Serialize shape, including every optional field when
  present (not a hand-maintained subset). CallToolResult currently includes
  resultType/content/structuredContent/isError/_meta at model.rs:3972–4008.
- rmcp async_rw.rs:111–115 serializes writes through a mutex and SinkExt::send;
  codec encode at467–474 writes Serialize directly into BytesMut and adds one
  newline. It does not create a separate whole-frame JSON String.
- Tokio blocking.rs:29 and156–192 cap each stdout Buf copy at2MiB; copy_from at
 285–292 extends its Vec from the borrowed input slice. Output framing can coexist
  with that owned chunk; ignoring the chunk would undercount the phase.
- Conservative3F plus3min(F,2MiB) is a defensible proposed reservation for the
  current/new buffer-growth overlap under these pinned sinks. It remains an
  implementation/lifetime obligation, not a benchmark-derived constant. In
  particular the implementation/tests must establish serialized-send/empty-frame
  buffer boundaries, actual capacities/reclaim/growth, bounded headers/minimum
  allocations and retained old/current chunks; no foreign sink guarantee follows.

The actual native wrappers and MCP finish/to_result paths currently allocate
before measuring, as the draft states. Count-only serialization must stay
allocation-free in its own adapters: a custom Serialize implementation that
constructs Value/String first is not made safe merely by receiving a count-only
writer. The draft's borrowed typed walkers/response views and encoder-entry
witnesses are the required correction, not proof those old converters are safe.

## Scope and admission assessment

- The frame reservation must be added to still-live tool DOM/text/page/source
  ownership, not treated as another16MiB. Original bodies/cache tags leave a
  phase only after proven actual drop; in-flight Arc state remains charged under
  the session ledger after eviction.
- Fixing canonical whole-list membership first and shrinking presentation only
  afterward preserves ADR107 ranking/group quotas. Count-first prefix shaping
  must construct only admitted owned output, rather than allocating discarded
  candidates and then enforcing max_tokens.
- Early refusal for an oversized escaped request ID is legitimate without a
  protocol rewrite: it prevents controlled grouped-success copies. The existing
  mandatory generic RPC ID echo/error/input-storage path remains outside this
  narrow claim. It would be incorrect to advertise a16MiB ceiling for every
  protocol response/error or total process heap; the draft explicitly does not.
  Gate errors must remain content-free and must not echo the ID into tool text.
- Private fallible bridge conversion and a cached shared Python mapping path add
  no public Engine operation/type/budget selector. No per-layer reset, host-body
  parser, protocol message-size rule or broader model/CE scope is proposed.

## Required proof before runtime green

Keep all listed RED boundaries. Especially require exact CallToolResult/frame
serializer equivalence including nested escaping and metadata; control-heavy
numeric/string IDs; exact-cap/cap+1 early refusal before clone/owned encoder;
all ordinary/frozen/text/projected/evidence bridge constructors; repeated-getter
counts; many small typed/container fields; native+host coexistence; source/cache
and request16MiB coexistence; post-eviction Arc lifetime; and unchanged absent-
collapse/default paths. Numeric representation/container allowances and all
buffer capacities must be explicit in code/test receipts. A low token budget,
old cache limit or this review alone proves none of these runtime properties.
