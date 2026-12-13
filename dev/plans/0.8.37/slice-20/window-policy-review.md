# S20 O1 fixed window-policy design review

Verdict: REQUEST CHANGES — two P2 design corrections before implementing this fixed policy. No models, builds, measurements or checkout edits performed. This reviews `/tmp/fathomdb-037-s20-window-policy-design.md` against the current S20 source and approved Slice20 contract; it is not the later full implementation review.

## P2-1 — Backward snapping does not preserve the promised tail

The design promises starts including head/tail, but snaps every start backward to its full word and then snaps the end backward within B tokens. If the terminal desired start N-B lies inside a multi-subtoken word, the backward start consumes extra capacity and the bounded end no longer reaches N. For example N=1000,B=381,desired619 with its word starting618 gives exclusive end<=999, omitting the actual tail. Appending body.len() afterward either exceeds the checked capacity or refuses an otherwise admissible ordinary document. The independently retokenized fit check catches overflow but does not make the sampling policy true.

Resolve terminal construction explicitly before source authoring. A narrow deterministic rule is to snap only the terminal start forward to a full-word boundary and end at original body.len(), while interiors can snap backward and use bounded ends. Keep head at byte0. Any final exact-fit adjustment must be deterministic and must not silently discard the tail or reduce the caller's cap based on efficacy. Add a focused multi-subtoken regression with N-B inside a word, asserting last original span contains the final token, char boundaries are valid and the actual untruncated packed pair is<=512. Existing alpha-only literal span tests do not cover this case.

## P2-2 — Token limit alone does not bound query preparation

The body has a64KiB pre-tokenization limit, but the design only rejects a query after exact untruncated tokenization finds>128 tokens. Arbitrarily large whitespace/control-normalizing text can stay below128 tokens while allocating and processing arbitrarily large strings in the new preparation path. The128-token count therefore does not establish its claimed bounded scratch/work envelope. No existing pre-tokenization query-byte bound was found in the searched engine/query route sources.

Freeze a concrete query-byte ceiling and check it before tokenizer cloning/encoding (or cite and test an existing route-level ceiling that is genuinely enforced on ordinary/frozen/evidence paths). This limit belongs only to opted-in O1; preserve the legacy disabled route. Add an oversized whitespace/control input regression proving early typed refusal without invoking tokenization, plus a within-byte-limit129-token refusal. No model trial or new policy tuning is necessary.

## Sound design direction and implementation checks

- Root's source/quality lock33b2b1b964bcdb0839d65dc0029585a604bca7f1 precedes this engineering candidate. No model efficacy or held-out labels are used to select uniform sampling. Default/head route and absence of default cap remain intact.
- Actual fusion source confirms GraphFts has final CE only; FusedTopK/Both can score seed+final in BOTH deferred/hydrated branches. Conservative checked phases*pool_n*max_windows before seed is sound and intentionally may refuse graph requests that could fit only through speculative cache reuse. Test both branches, checked overflow and final-phase envelope refusal before any seed scorer call.
- Non-graph all-pool preparation/dedup before any CE call is appropriate. Actual pair attempts, reserved upper bound, batch API calls, candidate pool membership and cache hits need separate denominators. Provider score_batch may make multiple<=32 native forwards, so no inferred native-forward count.
- An opt-in clone with padding/truncation disabled avoids mutating the default scorer. Use native encode byte offsets (not encode_char_offsets/decoded text), exact original slicing, char-boundary checks and final untruncated packed pair verification including postprocessor specials. Empty-pair special budget is an allocation estimate; actual pair length is decisive. The short-fit check must use an untruncated offset-free pair count and apply input limits before returning full-body cheaply.
- Freeze handling of word_ids=None/added literal special tokens as atomic offset-bearing units; avoid grouping all None IDs into one giant word. Include explicit tests for literal[CLS]/[SEP], multi-subtoken words, leading/trailing whitespace, dropped controls, composed/decomposed accents, CJK and emoji at window boundaries. Normalized tokens must never be decoded back into the source witness.
- Ordinary O1 batch failure must not retry per pair. Partial/native chunk success does not authorize a sampled winner if a mandatory window remains unmeasured. Preserve strict/device failures and reject malformed cardinality/nonfinite logits truthfully. Cache the incomplete/fallback structured result so graph reuse does not retry work covertly.
- Full RecordKey under immutable query/policy/snapshot is the correct private cache identity. The namespaced store/snapshot-local record_version + exact original body SHA is honest; it must not be described as global revision/provenance. Tie-breaking on raw logit then original start/end avoids sigmoid saturation ties; final result ordering remains stable.
- Full candidate-pool summaries should explicitly describe chosen per-candidate sampled maxima, rather than implying all-window/raw-pair distribution. No exact-global, exhaustive-window, quality/default or latency-cap promotion follows from mechanically valid spans.
- Resource/quality pilots remain separately locked; this design review does not authorize measurements or alter R3, the fixed input split, budgets, or ceilings.

Approval pending the two narrow design corrections and independent rereview. O8 core implementation/parity remains subject to its later diff review.

## FIX1 final design rereview

Final verdict: APPROVE the synchronized engineering policy design. Both P2 design findings are resolved; no remaining P1/P2 design blocker identified. This is approval to implement the fixed mechanics under seq428, not implementation acceptance, pilot authorization or a quality/default-promotion claim.

Independent reread confirms:

- Terminal W>=2 starts snap forward from N-B to the next full word boundary and the exact original substring through body.len() is offered to scoring. Head/interior backward snapping is now explicitly separate; there is no remaining contradictory generic backward-start instruction. The staged `unable` two-subtoken plus507alpha regression makes N-B fall within the first word and requires the actual tail byte end and independent packed fit.
- O1 now refuses query>4096 UTF-8 bytes and body>64KiB before tokenizer clone/encoding, then applies query128/body16,384 token bounds. The staged closure/factory regression panics if oversized ASCII whitespace, multibyte whitespace or control inputs reach tokenization; it also checks an exact4096-byte input. This bounds normalization-heavy input rather than depending on resulting token count. Per root's concrete design ruling, the above-envelope request maps to existing InvalidArgument; disabled/head and O8-only semantics remain unchanged. Carry this explicit bound/mapping into interface/ADR documentation in the implementation diff.
- GraphFts can prepare and reserve its exact final pool before its sole CE phase. FusedTopK/Both conservatively reserve checked2*pool_n*max_windows before seed without speculative cache credit. This matches the inspected native phase branches and avoids unnecessary GraphFts refusal.

The window helper implementation is still absent (test module only). Staged tests have been inspected but no RED/GREEN, build, model, database or measurement execution was performed for this rereview; native execution remains paused during C30 timing. Actual RED-first receipts, property/special-token handling, all affected route parity and resource-lock compliance remain implementation-review requirements already recorded above.

## Immutable tokenizer reuse clarification

Approved design clarification: one lazy model-owned immutable clone of the pinned tokenizer, with truncation/padding disabled once, may be reused by opted-in O1 under the model lease instead of cloning its vocabulary per candidate. Every O1 query/body byte guard must precede initialization/use; default/head/O8-only paths never initialize/call the offset planner and the original fast tokenizer is untouched. Local encodings remain per-call; this is configuration reuse, not a score/result cache. Include the one-time clone in later scratch/RSS accounting and retain cold-invalid-input/no-initialization and disabled-route tripwires. No execution performed during this clarification.
