---
title: Slice 40A single FIX1 resolution receipt
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40A single FIX1

[Initial review](40a-code-review-initial.md) requested two P2 corrections;
[final review](40a-code-review.md) approves their resolution without a remaining
P0/P1/P2. This is scoped implementation evidence, not a full verification,
benchmark, quality claim or release/publication approval.

## RED and implementation

- Staged native private tests failed with decoder-entry count1 instead of0 on
  escaped decoded-field and aggregate-body overflow. Test-only thread-local
  decoder/hash counters add no public API or production bypass.
- Python RED exposed malformed nested carriers/non-iterability, an unchecked
  status reaching a forbidden serializer, and a whole-string UTF-8 copy before
  byte admission. The arbitrary-iterator failure control remained unchanged.
- TypeScript RED exposed null projection-origin dereference before typed refusal.
- FIX1 adds participating carrier/closed-enum/f64 guards, preserves arbitrary
  user iterator/getter exceptions, and counts Python UTF-8 in4096-scalar chunks
  before larger wire copies. A fixed-buffer native lexical preflight counts
  decoded UTF-8 field/aggregate bytes (including escaped keys and surrogate
  pairs) before owned serde decoding/hash work; serde remains the full JSON
  grammar/schema authority. Source-map admission uses a bounded counting writer.

## Scoped passing receipts

The approved production snapshot is base0b42a3598 plus staged binary delta
47d6b25d1e62a4709de4bf82efb1b38bfd804e2650eb3f3b77a028b36cca65fa.
A later test-fixture-only correction produces staged delta
2b68f70d6080850073453fddd9c5ee048fcb262ab80636268576bf4dbbe7be3f.
Production code, the512KiB map cap and behavioral assertions are unchanged:
90KiB newline escapes to about180KiB, while the intended U+0001 fixture uses
six escape bytes (552960bytes), exceeding524288bytes. The coordinator explicitly
approved this fixture correction; lowering the production limit would be wrong.

- Native private admission/writer suite:6passed, proving no decoder/hash entry
  on decoded field, aggregate, coordinate and identity overflow, a real decoder
  entry on accepted input, and bounded output counting.
- Rust engine integration:12passed; Rust SDK surface behavior:1passed.
- Python affected helper/property/real-DB/declaration/parity/context regressions:
  59passed, including40Hypothesis cases and the new boundary witnesses.
- TypeScript affected helper/real-DB/parity/context regressions:50passed, zero
  skips; arbitrary getter failures remain caller failures.
- Strict affected four-crate all-target Clippy, Ruff, Pyright, TypeScript
  typecheck, module171/31/128-configuration guard and scoped Markdown/state pass.
- Public-doc truth/freshness/docs lint, exact63-operation/105-member pin checks
  and Rust registry-SDK consumer compile passed. The all-features attempt is
  blocked by Apple-only objc2 on Linux; no GPU/all-platform pass is claimed.

Raw receipts use `/tmp/fathomdb-s40a-*` filenames, including
`fix1-red-{native,python,ts}.log`, `fix1-green-native-final.log`,
`fix1-green-rust-final.log`, `fix1-green-python.log` and `fix1-green-ts.log`.
The staged-source owned wheel binds delta47d6b25d, Python native
`eb1a90dd0f9c2c1fc71220961af488924242a93c01575a33beb640bc93eada7a`, wheel
`73a436620804b00668257172881dbc071120a70b65dfedfff7f9bcd8d9efdce5`;
production-profile NAPI is
`ee3069e65ed7045b34f13d615bf4292b5485c3446d9b76d27230963df96c2cb2`.
These scoped observations do not replace the root-owned clean-candidate native
refresh/nonce/full gate. Raw proof is preserved separately before worktree
cleanup; the coordinator owns integration, release-state updates and closure.
No optional mechanical campaign or full verifier ran in this implementer task.
