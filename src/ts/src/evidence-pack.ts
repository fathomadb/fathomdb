import { native } from "./binding.js";
import { InvalidArgumentError } from "./errors.js";
import { interceptSync } from "./native-call.js";
import type { SourceLocator } from "./write.js";
import type { ResolvedEvidenceV1, EvidenceSidecarEntryV1 } from "./evidence.js";
import type { SearchHit } from "./search.js";
import type { CeHitObservation } from "./ce.js";

/** Caller-supplied previously resolved evidence and an optional contained source-byte selection. */
export interface EvidencePackInput { evidenceRef: string; resolved: ResolvedEvidenceV1; selection?: SourceLocator | null }
/** Required whole-rendered UTF-8 byte budget, including labels/separators (1..65536). */
export interface EvidencePackOptions { budgetBytes: number }
/** A positional source map; decimal-string source offsets preserve exact u64 values. */
export type EvidencePackEntry =
  | { status: "emitted"; inputIndex: number; label: string; evidenceRef: string; artifactRevisionId: string; sourceId: string; sourceVersionId: string; sourceRevisionId: string; canonicalSourceHash: string; sourceStartByte: string; sourceEndByte: string; renderedStartByte: number; renderedEndByte: number }
  | { status: "budget_exceeded" | "empty_span"; inputIndex: number };
/** Rendered text with exact full byte count and one input-order outcome per slot. */
export interface EvidencePack { text: string; bytesUsed: number; entries: EvidencePackEntry[] }
/** Exact structural CE mapping, or a reason with no substituted source selection. Never authorization. */
export type CeEvidenceMapping =
  | { status: "mapped"; sourceStartByte: string; sourceEndByte: string }
  | { status: "unmappable"; reason: "winner_unavailable" | "identity_mismatch" | "body_hash_mismatch" | "body_mismatch" | "invalid_winner_span" };

function count(value: number, upper: number, field: string): number {
  if (!Number.isSafeInteger(value) || value < 0 || value > upper) throw new InvalidArgumentError(`${field} must be an integer in 0..${upper}`);
  return value;
}
class Admission {
  bodies = 0; text = 0; identity = 0;
  add(value: string, category: "bodies" | "text" | "identity"): string {
    const cap = category === "identity" ? 256 * 1024 : 8 * 1024 * 1024;
    if (typeof value !== "string" || value.length > cap) throw new InvalidArgumentError(`evidence pack ${category} admission`);
    for (const scalar of value) { const cp = scalar.codePointAt(0)!; if (cp >= 0xd800 && cp <= 0xdfff) throw new InvalidArgumentError("evidence pack requires valid Unicode scalars"); }
    this[category] += Buffer.byteLength(value, "utf8");
    if (this[category] > cap) throw new InvalidArgumentError(`evidence pack ${category} admission`);
    return value;
  }
}
function object(value: unknown, field: string): asserts value is Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) throw new InvalidArgumentError(`invalid ${field} carrier`);
}
function literal(value: unknown, allowed: readonly string[], field: string): string {
  if (typeof value !== "string" || value.length > Math.max(...allowed.map((item) => item.length)) || !allowed.includes(value)) throw new InvalidArgumentError(`invalid ${field}`);
  return value;
}
function locator(value: SourceLocator | null | undefined): object | null {
  if (value == null) return null;
  if (typeof value !== "object" || Array.isArray(value)) throw new InvalidArgumentError("invalid evidence pack locator");
  if (value.kind === "whole_body") {
    if (Object.keys(value).some((key) => key !== "kind")) throw new InvalidArgumentError("unknown locator field");
    return { kind: "whole_body" };
  }
  if (value.kind !== "utf8_bytes" || Object.keys(value).some((key) => !["kind", "startInclusive", "endExclusive"].includes(key))) throw new InvalidArgumentError("invalid locator fields");
  for (const coordinate of [value.startInclusive, value.endExclusive]) {
    if (typeof coordinate !== "string" || coordinate.length > 20 || !/^(0|[1-9][0-9]*)$/.test(coordinate) || BigInt(coordinate) > 18446744073709551615n) throw new InvalidArgumentError("locator coordinate must be canonical decimal u64 string");
  }
  return { kind: "utf8_bytes", start_inclusive: value.startInclusive, end_exclusive: value.endExclusive };
}
function resolved(value: ResolvedEvidenceV1, admission: Admission): object {
  object(value, "resolved"); object(value.projectionOrigin, "projectionOrigin");
  literal(value.projectionOrigin.artifactClass, ["node", "edge"], "artifactClass");
  admission.add(value.canonicalSourceBody, "bodies"); admission.add(value.evidenceText, "text");
  if (value.logicalId !== null) admission.add(value.logicalId, "identity");
  return {
    schema_version: count(value.schemaVersion, 4294967295, "schemaVersion"), logical_id: value.logicalId,
    artifact_revision_id: admission.add(value.artifactRevisionId, "identity"), source_id: admission.add(value.sourceId, "identity"), source_version_id: admission.add(value.sourceVersionId, "identity"), source_revision_id: admission.add(value.sourceRevisionId, "identity"), canonical_source_hash: admission.add(value.canonicalSourceHash, "identity"),
    canonical_source_body: value.canonicalSourceBody, evidence_text: value.evidenceText, locator: locator(value.locator), artifact_class: admission.add(value.projectionOrigin.artifactClass, "identity"),
  };
}
function encode(value: unknown): string {
  const result = JSON.stringify(value);
  if (Buffer.byteLength(result, "utf8") > 128 * 1024 * 1024) throw new InvalidArgumentError("evidence pack transport admission");
  return result;
}
interface NativeEntry { status: "emitted" | "budget_exceeded" | "empty_span"; input_index: number; label: string; evidence_ref: string; artifact_revision_id: string; source_id: string; source_version_id: string; source_revision_id: string; canonical_source_hash: string; source_start_byte: string; source_end_byte: string; rendered_start_byte: number; rendered_end_byte: number }
/**
 * Render whole selected source spans or omit them, within a full UTF-8 byte cap.
 * Order/duplicate arity survive; later fitting spans remain eligible. No clipping,
 * normalization, model or storage access. Throws InvalidArgumentError for malformed
 * or oversized input. Resolve first: this helper cannot authenticate refs or detect
 * later erasure/revocation of caller-supplied values.
 */
export function packEvidence(inputs: readonly EvidencePackInput[], options: EvidencePackOptions): EvidencePack {
  if (!Array.isArray(inputs) || inputs.length > 50) throw new InvalidArgumentError("at most50 evidence pack inputs required");
  if (options == null || typeof options !== "object" || Object.keys(options).some((key) => key !== "budgetBytes")) throw new InvalidArgumentError("invalid evidence pack options");
  const budget = count(options.budgetBytes, 65536, "budgetBytes"); if (budget === 0) throw new InvalidArgumentError("budgetBytes must be positive");
  const admission = new Admission();
  const items = inputs.map((input) => {
    if (input == null || typeof input !== "object" || Object.keys(input).some((key) => !["evidenceRef", "resolved", "selection"].includes(key))) throw new InvalidArgumentError("invalid evidence pack input");
    const reference = admission.add(input.evidenceRef, "identity");
    if (Buffer.byteLength(reference, "utf8") < 1 || Buffer.byteLength(reference, "utf8") > 2048) throw new InvalidArgumentError("invalid evidence reference carrier");
    return { evidence_ref: reference, resolved: resolved(input.resolved, admission), selection: locator(input.selection) };
  });
  const value = JSON.parse(interceptSync(() => native.packEvidenceJson(encode({ inputs: items, options: { budget_bytes: budget } })))) as { text: string; bytes_used: number; entries: NativeEntry[] };
  return { text: value.text, bytesUsed: value.bytes_used, entries: value.entries.map((entry): EvidencePackEntry => entry.status === "emitted" ? {
    status: "emitted", inputIndex: entry.input_index, label: entry.label, evidenceRef: entry.evidence_ref, artifactRevisionId: entry.artifact_revision_id, sourceId: entry.source_id, sourceVersionId: entry.source_version_id, sourceRevisionId: entry.source_revision_id, canonicalSourceHash: entry.canonical_source_hash, sourceStartByte: entry.source_start_byte, sourceEndByte: entry.source_end_byte, renderedStartByte: entry.rendered_start_byte, renderedEndByte: entry.rendered_end_byte,
  } : { status: entry.status, inputIndex: entry.input_index }) };
}
/**
 * Map measured CE bytes only when the scored body equals resolved evidence text.
 * Joins result position/ID and sidecar/resolved revision; recordVersion stays opaque.
 * Explicit mismatches return unmappable without a fallback span. Malformed or
 * oversized input throws InvalidArgumentError. No caller-created value is authenticated.
 */
export function mapCeWinnerToEvidence(hit: SearchHit, observation: CeHitObservation, sidecar: EvidenceSidecarEntryV1, source: ResolvedEvidenceV1): CeEvidenceMapping {
  object(hit, "hit"); object(observation, "observation"); object(sidecar, "sidecar"); object(hit.id, "hit.id");
  literal(hit.id.space, ["logical", "content", "passage"], "hit.id.space");
  literal(observation.status, ["measured", "failed_fallback", "model_unavailable", "disabled", "out_of_pool"], "CE status");
  literal(observation.entityClass, ["node", "edge", "ownerless_node_fts"], "CE entityClass");
  if (observation.winnerSpan !== null) object(observation.winnerSpan, "winnerSpan");
  const admission = new Admission(); const sourceWire = resolved(source, admission);
  const prefixes: Record<string, string> = { logical: "l:", content: "h:", passage: "p:" };
  if (!Object.hasOwn(prefixes, hit.id.space) || typeof hit.id.value !== "string" || hit.id.value.length > 256 * 1024) throw new InvalidArgumentError("invalid hit identity");
  const recordId = admission.add(prefixes[hit.id.space] + hit.id.value, "identity"); admission.add(hit.body, "text");
  for (const score of [observation.rawLogit, observation.ceScore]) if (score !== null && (typeof score !== "number" || !Number.isFinite(score))) throw new InvalidArgumentError("CE observations must be finite numbers or null");
  const winner = observation.winnerSpan;
  const observed = { result_index: count(observation.resultIndex, 4294967295, "resultIndex"), record_id: admission.add(observation.recordId, "identity"), record_version: admission.add(observation.recordVersion, "identity"), entity_class: admission.add(observation.entityClass, "identity"), raw_logit: observation.rawLogit, ce_score: observation.ceScore, status: observation.status, winner_span: winner === null ? null : { start_byte: count(winner.startByte, 4294967295, "startByte"), end_byte: count(winner.endByte, 4294967295, "endByte"), body_sha256: admission.add(winner.bodySha256, "identity") } };
  const side = { schema_version: count(sidecar.schemaVersion, 4294967295, "sidecar.schemaVersion"), result_index: count(sidecar.resultIndex, 4294967295, "sidecar.resultIndex"), artifact_revision_id: admission.add(sidecar.artifactRevisionId, "identity"), evidence_ref: admission.add(sidecar.evidenceRef, "identity") };
  const value = JSON.parse(interceptSync(() => native.mapCeWinnerToEvidenceJson(encode({ hit: { record_id: recordId, body: hit.body }, observation: observed, sidecar: side, resolved: sourceWire })))) as { status: "mapped" | "unmappable"; source_start_byte: string; source_end_byte: string; reason: Extract<CeEvidenceMapping, { status: "unmappable" }>["reason"] };
  return value.status === "mapped" ? { status: "mapped", sourceStartByte: value.source_start_byte, sourceEndByte: value.source_end_byte } : { status: "unmappable", reason: value.reason };
}
