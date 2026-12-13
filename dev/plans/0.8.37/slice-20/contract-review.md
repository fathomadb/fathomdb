# Independent intermediate S20 contract/parity-direction review

Date: 2026-12-13. Read-only review in `/mnt/data/worktrees/fathomdb-0.8.37-s20`
of the in-progress ADR, interface/shared contracts, public reference additions,
SDK forwarding/codecs, facade type-pin direction and intentional MCP refusal.
Writer remains active. No build, test, model, network or measurement execution;
C30 CPU quiet window was respected. No checkout/state writes by reviewer.

## Verdict

**APPROVE — corrected intermediate contract direction. No remaining P1/P2
contract-design finding in the inspected draft.** This is not final runtime,
SDK parity, O1 implementation or feature-completion acceptance.

## Corrections made through direct author feedback

- The original graph-evidence sentence universally promising authentication before
  scoring-option validation was too broad for the existing dynamic evidence
  wrappers. The corrected contract states that the native consumer authenticates
  before CE work, dynamic frozen-search preserves its preflight precedence and
  evidence wrappers preserve existing argument-validation ordering. No new HMAC
  policy token or gratuitous precedence redesign is introduced.
- The original pool `attempted` label suggested new candidates. It now explicitly
  means new candidate/window pairs; population/measured/failed/unscored/cache_hits
  are candidate entries. Window raw aggregates describe each fully measured
  candidate's sampled maximum, not all raw window logits. Query work/scorer API
  counters remain distinct from phase membership and actual model forwards.
- Duplicate query-byte-limit lines in the ADR/shared search contract were removed.

## Coherence checked

- ADR #106 and shared contracts preserve default offset-free head scoring,
  raw/sigmoid/fallback distinctions, full pre-truncation phase populations,
  checked sampled-pair admission, exact original-byte winners and explicit
  incomplete/no-winner outcomes. No global exact ranking, exhaustive-window
  guarantee, calibrated engine abstention or efficacy/default-promotion claim.
- Fixed engineering window policy follows the parent input lock and reviewed
  terminal-forward boundary/query-byte-limit fixes. Public limits include the
  4096-byte early query bound, 128 query tokens, 64KiB body, 16,384 offsets,
  512 actual packed positions and 1..4/1..160 window/pair controls.
- Full RecordKey under immutable query/policy/reader snapshot is private cache
  identity. The proposed public record_version is opaque, namespaced and
  store/snapshot-local, with body hash/byte spans separate. It is not presented
  as artifact revision authority, cross-store identity or cryptographic origin.
- Ordinary/frozen/evidence CE options compose with existing eligibility and
  read context. Frozen snapshots authenticate authority; scoring options are
  explicitly forwarded like existing alpha/pool, not new authority tokens.
- Rust/Python/TypeScript direction uses existing search options/request carriers,
  typed receipt values and explicit conversions, preserving false/None defaults.
  Closed bounded window options reject unknown/malformed fields. Public docs mark
  .37 development and retain qualified/absent-score semantics.
- MCP intentionally declines true observation or any window request with
  invalid_request/bad_argument and SDK guidance, rather than silently dropping
  controls or pretending to have a caller CE depth/pool contract. False/omitted
  observation retains current behavior. The targeted refusal tests are part of
  the active author work, not evidence of an already completed handler.
- Eight added Rust CE control/receipt values imply a value-only facade positive
  type-pin extension from 47 to 55, synchronized with reexports/tests/docs. This
  does not change the 61 governed operations, command allowlist, core set or
  recovery denylist; no command hash should be changed merely for these values.

## Final diff/verification items still in progress

Do not interpret incomplete native O1, record_version propagation, facade export/
55-type pin updates, MCP handler/schema wiring, generated docs or SDK GREEN rebuild
as completed by this review. The writer owns those updates and later verification.
The final implementation review must check actual refusal/absence/error/cardinality
semantics and all ordinary/frozen/evidence converters against the final native
carrier, including record_version in Python/TS and deliberate MCP refusal.

This verdict requires no additional owner scope decision and authorizes no new
experiment, model run or public publication. Existing seq-428 boundaries remain.
