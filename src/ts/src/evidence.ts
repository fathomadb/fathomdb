import { validateCollapse, type CollapseOptions } from "./grouping.js";
import { validateCeOptions, type CeWindowOptions } from "./ce.js";
import type { NativeEngine } from "./binding.js";
// Private evidence owner for the TypeScript SDK package root.
import {
  type NativeEvidenceResolveManyItemV1,
  type NativeEvidenceSearchResultV1,
  type NativeResolvedEvidenceV1,
} from "./binding.js";
import { ClosingError, DependencyTraceError, EvidenceError, FrozenReadError, InvalidArgumentError } from "./errors.js";
import { intercept } from "./native-call.js";
import {
  decodeNativeProperties,
  parseLosslessJson,
  type PropertyMap,
  type PropertyPredicateExpr,
} from "./properties.js";
import { evidencePointerSegment, validateFfiString } from "./validation.js";
import {
  GraphEvidenceResolveRequestV1,
  ResolvedGraphEvidenceV1,
  validateResolvedGraphEvidence,
} from "./graph.js";
import {
  nativeFrozenContext,
  validateAndEncodeGraphArmOptions,
  validateQueryVector,
  validateRankedResultLimit,
  type GraphArmSeedSource,
  type GraphSeedMode,
  type QueryVectorInput,
} from "./search.js";

import {
  validateNativeEvidenceResolveMany,
  validateNativeEvidenceSearch,
  validateNativeResolvedEvidence,
} from "./evidence-validation.js";

import { LifecycleState, SourceDependencyV1 } from "./write.js";

import { SoftFallbackBranch, FrozenReadContextV1, mapNativeSearchResult, SearchResult } from "./search.js";


export type DependencyTraceDirectionV1 = "to_source" | "to_dependents";

export interface DependencyTraceRequestV1 {
  schemaVersion: 1;
  rootRevisionId: string;
  direction: DependencyTraceDirectionV1;
  context: FrozenReadContextV1;
  maxRelations?: number;
  maxWorkUnits?: number;
}

export interface TraceNodeLifecycleV1 {
  schemaVersion: 1;
  artifactClass: "node" | "edge";
  state?: "pending" | "active" | "deleted";
  superseded: boolean;
  validAtEffective: boolean;
}

export interface DependencyTraceNodeV1 {
  schemaVersion: 1;
  artifactRevisionId: string;
  artifactClass: "node" | "edge";
  role: "canonical_source" | "derived";
  depth: number;
  lifecycle: TraceNodeLifecycleV1;
}

export interface DependencyTraceEdgeV1 {
  schemaVersion: 1;
  dependencyId: string;
  sourceRevisionId: string;
  derivedRevisionId: string;
  registeredDependencyGeneration: string;
}

export interface TraceReadBoundaryV1 {
  schemaVersion: 1;
  effectiveAtEpochS: number;
  observedWriteBoundary: string;
  dependencyGeneration: string;
  projectionGenerationId: string;
}

export interface DependencyTraceResultV1 {
  schemaVersion: 1;
  rootRevisionId: string;
  direction: DependencyTraceDirectionV1;
  nodes: DependencyTraceNodeV1[];
  dependencyEdges: DependencyTraceEdgeV1[];
  checkedWorkUnits: number;
  complete: true;
  readBoundary: TraceReadBoundaryV1;
}

/** Maximum number of evidence references accepted by `Engine.resolveEvidenceMany`. */
export const EVIDENCE_RESOLVE_MANY_MAX = 50;

/** Closed refusal reasons returned on per-slot `resolveEvidenceMany` outcomes. */
export type EvidenceErrorReasonV1 =
  | "unsupported_schema_version"
  | "evidence_unavailable"
  | "evidence_corrupt"
  | "evidence_incomplete";

export interface EvidenceSearchRequestV1 {
  collapse?: CollapseOptions;
  schemaVersion: 1;
  query: string;
  context: FrozenReadContextV1;
  rerankDepth?: number;
  useGraphArm?: boolean;
  alpha?: number;
  poolN?: number;
  includeExplanation?: boolean;
  limit?: number;
  graphSeed?: GraphSeedMode;
  graphSeedK?: number;
  graphEdgeKinds?: readonly string[];
  graphEdgePredicates?: readonly PropertyPredicateExpr[];
  hints?: boolean;
  ceObservations?: boolean;
  ceWindows?: CeWindowOptions;
  queryVector?: QueryVectorInput;
}

export interface EvidenceResolveRequestV1 {
  schemaVersion: 1;
  evidenceRef: string;
  context: FrozenReadContextV1;
}

export interface EvidenceResolveManyRequestV1 {
  schemaVersion: 1;
  evidenceRefs: string[];
  context: FrozenReadContextV1;
}

export type EvidenceResolveManyItemV1 =
  | { status: "resolved"; resolved: ResolvedEvidenceV1 }
  | { status: "refused"; reason: EvidenceErrorReasonV1; fieldPath: string };

export interface EvidenceSidecarEntryV1 {
  schemaVersion: 1;
  resultIndex: number;
  artifactRevisionId: string;
  evidenceRef: string;
}

export interface EvidenceContributionV1 {
  schemaVersion: 1;
  vectorRank: number | null;
  textRank: number | null;
  graphRank: number | null;
  fusedScore: number;
  ceScore: number | null;
  blendedScore: number;
  importance: number | null;
  confidence: number | null;
}

export interface EvidenceGraphOriginV1 {
  kind: "edge_seed" | "traversal";
  edgeArtifactRevisionId: string | null;
  hopCount: number | null;
  seedSource: GraphArmSeedSource;
}

export interface EvidenceProjectionOriginV1 {
  schemaVersion: 1;
  artifactClass: "node" | "edge";
  representativeArm: SoftFallbackBranch;
  projectionGenerationId: string;
  graphOrigin: EvidenceGraphOriginV1 | null;
}

export interface EvidenceArtifactLifecycleV1 {
  kind: "node" | "edge";
  state: LifecycleState | null;
  superseded: boolean;
  validAtEffective: boolean | null;
}

export interface EvidenceSearchResultV1 {
  schemaVersion: 1;
  searchResult: SearchResult;
  evidence: EvidenceSidecarEntryV1[];
}

export interface ResolvedEvidenceV1 {
  schemaVersion: 1;
  logicalId: string | null;
  artifactRevisionId: string;
  sourceId: string;
  sourceVersionId: string;
  sourceRevisionId: string;
  locator:
    { kind: "whole_body" } | { kind: "utf8_bytes"; startInclusive: string; endExclusive: string };
  canonicalSourceBody: string;
  evidenceText: string;
  canonicalSourceHash: string;
  effectiveValidAt: number;
  artifactLifecycle: EvidenceArtifactLifecycleV1;
  sourceLifecycleState: LifecycleState;
  projectionOrigin: EvidenceProjectionOriginV1;
  retrievalContribution: EvidenceContributionV1;
  dependency: SourceDependencyV1 | null;
  properties?: PropertyMap | null;
}

export function mapNativeEvidenceSearch(r: NativeEvidenceSearchResultV1): EvidenceSearchResultV1 {
  validateNativeEvidenceSearch(r);
  return {
    schemaVersion: r.schemaVersion as 1,
    searchResult: mapNativeSearchResult(r.searchResult),
    evidence: r.evidence.map((item) => ({
      schemaVersion: item.schemaVersion as 1,
      resultIndex: item.resultIndex,
      artifactRevisionId: item.artifactRevisionId,
      evidenceRef: item.evidenceRef,
    })),
  };
}

export function mapNativeResolvedEvidence(r: NativeResolvedEvidenceV1): ResolvedEvidenceV1 {
  validateNativeResolvedEvidence(r);
  const graph = r.projectionOrigin.graphOrigin;
  const locator: ResolvedEvidenceV1["locator"] =
    r.locator.kind === "utf8_bytes"
      ? {
          kind: "utf8_bytes",
          startInclusive: r.locator.startInclusive!,
          endExclusive: r.locator.endExclusive!,
        }
      : { kind: "whole_body" };
  return {
    schemaVersion: r.schemaVersion as 1,
    logicalId: r.logicalId ?? null,
    artifactRevisionId: r.artifactRevisionId,
    sourceId: r.sourceId,
    sourceVersionId: r.sourceVersionId,
    sourceRevisionId: r.sourceRevisionId,
    locator,
    canonicalSourceBody: r.canonicalSourceBody,
    evidenceText: r.evidenceText,
    canonicalSourceHash: r.canonicalSourceHash,
    effectiveValidAt: r.effectiveValidAt,
    artifactLifecycle: {
      kind: r.artifactLifecycle.kind as "node" | "edge",
      state: (r.artifactLifecycle.state ?? null) as LifecycleState | null,
      superseded: r.artifactLifecycle.superseded,
      validAtEffective: r.artifactLifecycle.validAtEffective ?? null,
    },
    sourceLifecycleState: r.sourceLifecycleState as LifecycleState,
    projectionOrigin: {
      schemaVersion: r.projectionOrigin.schemaVersion as 1,
      artifactClass: r.projectionOrigin.artifactClass as "node" | "edge",
      representativeArm: r.projectionOrigin.representativeArm as SoftFallbackBranch,
      projectionGenerationId: r.projectionOrigin.projectionGenerationId,
      graphOrigin: graph
        ? {
            kind: graph.kind as EvidenceGraphOriginV1["kind"],
            edgeArtifactRevisionId: graph.edgeArtifactRevisionId ?? null,
            hopCount: graph.hopCount ?? null,
            seedSource: graph.seedSource as GraphArmSeedSource,
          }
        : null,
    },
    retrievalContribution: {
      schemaVersion: r.retrievalContribution.schemaVersion as 1,
      vectorRank: r.retrievalContribution.vectorRank ?? null,
      textRank: r.retrievalContribution.textRank ?? null,
      graphRank: r.retrievalContribution.graphRank ?? null,
      fusedScore: r.retrievalContribution.fusedScore,
      ceScore: r.retrievalContribution.ceScore ?? null,
      blendedScore: r.retrievalContribution.blendedScore,
      importance: r.retrievalContribution.importance ?? null,
      confidence: r.retrievalContribution.confidence ?? null,
    },
    dependency: r.dependency
      ? {
          schemaVersion: r.dependency.schemaVersion as 1,
          dependencyId: r.dependency.dependencyId,
          sourceRevisionId: r.dependency.sourceRevisionId,
          derivedRevisionId: r.dependency.derivedRevisionId,
          registeredDependencyGeneration: r.dependency.registeredDependencyGeneration,
        }
      : null,
    properties: decodeNativeProperties(r.properties),
  };
}

export function evidenceRequestError(reason: string, fieldPath: string): never {
  throw new EvidenceError(`${reason} at ${fieldPath}`, reason, fieldPath);
}

export function assertKnownEvidenceKeys(value: object, allowed: readonly string[], basePath = ""): void {
  const unknown = Object.keys(value)
    .filter((key) => !allowed.includes(key))
    .sort();
  if (unknown.length > 0) {
    evidenceRequestError("unknown_field", `${basePath}/${evidencePointerSegment(unknown[0]!)}`);
  }
}

const VALID_PROPERTY_PREDICATE_OPS = new Set(["eq", "ne", "lt", "lte", "gt", "gte"]);
const ORDER_PROPERTY_PREDICATE_OPS = new Set(["lt", "lte", "gt", "gte"]);
const I64_MIN_BIGINT = -(1n << 63n);
const I64_MAX_BIGINT = (1n << 63n) - 1n;

function isValidPredicateString(value: unknown, allowEmpty: boolean): value is string {
  if (typeof value !== "string") return false;
  if (!allowEmpty && value.length === 0) return false;
  if (value.includes("\0") || value.includes("\x1e")) return false;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      if (i + 1 >= value.length) return false;
      const next = value.charCodeAt(i + 1);
      if (next < 0xdc00 || next > 0xdfff) return false;
      i += 1;
    } else if (code >= 0xdc00 && code <= 0xdfff) {
      return false;
    }
  }
  return true;
}

function classifyPredicateScalar(
  predVal: unknown,
  path: string,
  failInvalid: (path: string) => never,
): "bool" | "int" | "float" | "string" {
  if (typeof predVal === "boolean") {
    return "bool";
  }
  if (typeof predVal === "number") {
    if (!Number.isFinite(predVal)) {
      failInvalid(path);
    }
    if (Object.is(predVal, -0)) {
      return "float";
    }
    return Number.isSafeInteger(predVal) ? "int" : "float";
  }
  if (typeof predVal === "bigint") {
    if (predVal < I64_MIN_BIGINT || predVal > I64_MAX_BIGINT) {
      failInvalid(path);
    }
    return "int";
  }
  if (typeof predVal === "string") {
    if (!isValidPredicateString(predVal, true)) {
      failInvalid(path);
    }
    return "string";
  }
  failInvalid(path);
}

function validateFrozenPropertyPredicates(
  value: unknown,
  basePath: string,
  checkEntryKeys: (entry: Record<string, unknown>, allowed: readonly string[], path: string) => void,
  failInvalid: (path: string) => never,
): void {
  if (value === undefined) return;
  if (!Array.isArray(value) || value.length > 64) {
    failInvalid(basePath);
  }
  const budget = { terms: 0, binds: 0 };
  const walk = (item: unknown, itemPath: string, depth: number): void => {
    if (typeof item !== "object" || item === null || Array.isArray(item)) {
      failInvalid(itemPath);
    }
    const entry = item as Record<string, unknown>;
    if (typeof entry.op !== "string") {
      failInvalid(`${itemPath}/op`);
    }
    if (entry.op === "in") {
      checkEntryKeys(entry, ["key", "op", "values"], itemPath);
      budget.terms += 1;
      if (budget.terms > 64) {
        failInvalid(itemPath);
      }
      if (!isValidPredicateString(entry.key, false)) {
        failInvalid(`${itemPath}/key`);
      }
      if (!Array.isArray(entry.values) || entry.values.length === 0 || entry.values.length > 64) {
        failInvalid(`${itemPath}/values`);
      }
      let firstTag: string | undefined;
      entry.values.forEach((v, vIdx) => {
        const tag = classifyPredicateScalar(v, `${itemPath}/values/${vIdx}`, failInvalid);
        if (firstTag === undefined) {
          firstTag = tag;
        } else if (tag !== firstTag) {
          failInvalid(`${itemPath}/values/${vIdx}`);
        }
      });
      budget.binds += entry.values.length;
      if (budget.binds > 512) {
        failInvalid(`${itemPath}/values`);
      }
      return;
    }
    if (entry.op === "and" || entry.op === "or") {
      checkEntryKeys(entry, ["op", "predicates"], itemPath);
      if (depth >= 2) {
        failInvalid(itemPath);
      }
      if (
        !Array.isArray(entry.predicates) ||
        entry.predicates.length === 0 ||
        entry.predicates.length > 8
      ) {
        failInvalid(`${itemPath}/predicates`);
      }
      entry.predicates.forEach((child, cIdx) => {
        walk(child, `${itemPath}/predicates/${cIdx}`, depth + 1);
      });
      return;
    }
    if (!VALID_PROPERTY_PREDICATE_OPS.has(entry.op)) {
      failInvalid(`${itemPath}/op`);
    }
    checkEntryKeys(entry, ["key", "op", "value"], itemPath);
    budget.terms += 1;
    budget.binds += 1;
    if (budget.terms > 64 || budget.binds > 512) {
      failInvalid(itemPath);
    }
    if (!isValidPredicateString(entry.key, false)) {
      failInvalid(`${itemPath}/key`);
    }
    const tag = classifyPredicateScalar(entry.value, `${itemPath}/value`, failInvalid);
    if (tag === "bool" && ORDER_PROPERTY_PREDICATE_OPS.has(entry.op)) {
      failInvalid(`${itemPath}/op`);
    }
  };
  value.forEach((item, index) => {
    walk(item, `${basePath}/${index}`, 0);
  });
}

function assertEvidenceObject(value: unknown): asserts value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    evidenceRequestError("evidence_unavailable", "/evidenceRef");
  }
}

export function validateEvidenceFrozenContext(context: FrozenReadContextV1): void {
  assertEvidenceObject(context);
  assertKnownEvidenceKeys(
    context,
    ["schemaVersion", "effectiveValidAt", "context", "token"],
    "/context",
  );
  assertEvidenceObject(context.context);
  assertKnownEvidenceKeys(
    context.context,
    ["schemaVersion", "view", "eligibility"],
    "/context/context",
  );
  assertEvidenceObject(context.context.view);
  assertKnownEvidenceKeys(
    context.context.view,
    ["includeSuperseded", "includeInactive", "includeOutOfWindow", "validAsOf"],
    "/context/context/view",
  );
  assertEvidenceObject(context.context.eligibility);
  assertKnownEvidenceKeys(
    context.context.eligibility,
    ["sourceType", "kind", "createdAfter", "status", "attributes", "propertyPredicates"],
    "/context/context/eligibility",
  );
  validateFrozenPropertyPredicates(
    context.context.eligibility.propertyPredicates,
    "/context/context/eligibility/propertyPredicates",
    (entry, allowed, path) => assertKnownEvidenceKeys(entry, allowed, path),
    () => evidenceRequestError("evidence_unavailable", "/evidenceRef"),
  );
}

export function dependencyTraceRequestError(reason: string, fieldPath: string): never {
  throw new DependencyTraceError(`${reason} at ${fieldPath}`, reason, fieldPath);
}

export function frozenTraceRequestError(reason: string, fieldPath: string): never {
  throw new FrozenReadError(`${reason} at ${fieldPath}`, reason, fieldPath);
}

export function frozenTraceRecord(value: unknown, path: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    frozenTraceRequestError("context_invalid", path);
  }
  return value as Record<string, unknown>;
}

export function validateFrozenTraceKeys(
  value: Record<string, unknown>,
  allowed: readonly string[],
  path: string,
): void {
  const unknown = Object.keys(value)
    .filter((key) => !allowed.includes(key))
    .sort()[0];
  if (unknown !== undefined) {
    frozenTraceRequestError("context_invalid", `${path}/${escapeTracePointerToken(unknown)}`);
  }
}

export function validateFrozenTraceContext(value: unknown): FrozenReadContextV1 {
  const frozen = frozenTraceRecord(value, "/context");
  validateFrozenTraceKeys(
    frozen,
    ["schemaVersion", "effectiveValidAt", "context", "token"],
    "/context",
  );
  if (frozen.schemaVersion !== 1) {
    frozenTraceRequestError("unsupported_schema_version", "/context/schemaVersion");
  }
  if (!Number.isSafeInteger(frozen.effectiveValidAt)) {
    frozenTraceRequestError("context_invalid", "/context/effectiveValidAt");
  }
  if (typeof frozen.token !== "string") {
    frozenTraceRequestError("token_malformed", "/context/token");
  }
  if (new TextEncoder().encode(frozen.token).length > 1024) {
    frozenTraceRequestError("token_too_large", "/context/token");
  }
  const context = frozenTraceRecord(frozen.context, "/context/context");
  validateFrozenTraceKeys(context, ["schemaVersion", "view", "eligibility"], "/context/context");
  if (context.schemaVersion !== 1) {
    frozenTraceRequestError("unsupported_schema_version", "/context/context/schemaVersion");
  }
  const view = frozenTraceRecord(context.view, "/context/context/view");
  validateFrozenTraceKeys(
    view,
    ["includeSuperseded", "includeInactive", "includeOutOfWindow", "validAsOf"],
    "/context/context/view",
  );
  for (const field of ["includeSuperseded", "includeInactive", "includeOutOfWindow"] as const) {
    if (view[field] !== undefined && typeof view[field] !== "boolean") {
      frozenTraceRequestError("context_invalid", `/context/context/view/${field}`);
    }
  }
  if (
    view.validAsOf !== undefined &&
    view.validAsOf !== null &&
    !Number.isSafeInteger(view.validAsOf)
  ) {
    frozenTraceRequestError("context_invalid", "/context/context/view/validAsOf");
  }
  const eligibility = frozenTraceRecord(context.eligibility, "/context/context/eligibility");
  validateFrozenTraceKeys(
    eligibility,
    ["sourceType", "kind", "createdAfter", "status", "attributes", "propertyPredicates"],
    "/context/context/eligibility",
  );
  for (const field of ["sourceType", "kind", "status"] as const) {
    if (eligibility[field] !== undefined && typeof eligibility[field] !== "string") {
      frozenTraceRequestError("context_invalid", `/context/context/eligibility/${field}`);
    }
  }
  if (
    eligibility.createdAfter !== undefined &&
    eligibility.createdAfter !== null &&
    !Number.isSafeInteger(eligibility.createdAfter)
  ) {
    frozenTraceRequestError("context_invalid", "/context/context/eligibility/createdAfter");
  }
  if (eligibility.attributes !== undefined) {
    if (!Array.isArray(eligibility.attributes) || eligibility.attributes.length > 64) {
      frozenTraceRequestError("context_invalid", "/context/context/eligibility/attributes");
    }
    eligibility.attributes.forEach((pair, index) => {
      if (
        !Array.isArray(pair) ||
        pair.length !== 2 ||
        typeof pair[0] !== "string" ||
        typeof pair[1] !== "string"
      ) {
        frozenTraceRequestError(
          "context_invalid",
          `/context/context/eligibility/attributes/${index}`,
        );
      }
    });
  }
  validateFrozenPropertyPredicates(
    eligibility.propertyPredicates,
    "/context/context/eligibility/propertyPredicates",
    (entry, allowed, path) => validateFrozenTraceKeys(entry, allowed, path),
    (path) => frozenTraceRequestError("context_invalid", path),
  );
  return value as FrozenReadContextV1;
}

export function escapeTracePointerToken(value: string): string {
  return value.replaceAll("~", "~0").replaceAll("/", "~1");
}

export function validateDependencyTraceRequest(request: DependencyTraceRequestV1): void {
  if (request.schemaVersion !== 1) {
    dependencyTraceRequestError("unsupported_schema_version", "/schemaVersion");
  }
  const unknown = Object.keys(request)
    .filter(
      (key) =>
        ![
          "schemaVersion",
          "rootRevisionId",
          "direction",
          "context",
          "maxRelations",
          "maxWorkUnits",
        ].includes(key),
    )
    .sort()[0];
  if (unknown !== undefined) {
    dependencyTraceRequestError("unknown_field", `/${escapeTracePointerToken(unknown)}`);
  }
  if (
    typeof request.rootRevisionId !== "string" ||
    !/^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/.test(request.rootRevisionId) ||
    request.rootRevisionId.startsWith("_fdb:")
  ) {
    dependencyTraceRequestError("trace_root_invalid", "/rootRevisionId");
  }
  if (request.direction !== "to_source" && request.direction !== "to_dependents") {
    dependencyTraceRequestError("trace_direction_invalid", "/direction");
  }
  if (
    typeof request.context !== "object" ||
    request.context === null ||
    Array.isArray(request.context)
  ) {
    dependencyTraceRequestError("trace_corrupt", "/context");
  }
  validateFrozenTraceContext(request.context);
  if (
    request.maxRelations !== undefined &&
    (!Number.isInteger(request.maxRelations) ||
      request.maxRelations < 1 ||
      request.maxRelations > 100)
  ) {
    dependencyTraceRequestError("trace_limit_invalid", "/maxRelations");
  }
  if (
    request.maxWorkUnits !== undefined &&
    (!Number.isInteger(request.maxWorkUnits) ||
      request.maxWorkUnits < 1 ||
      request.maxWorkUnits > 101)
  ) {
    dependencyTraceRequestError("trace_limit_invalid", "/maxWorkUnits");
  }
}

export function traceRecord(value: unknown, path: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    dependencyTraceRequestError("trace_corrupt", path);
  }
  return value as Record<string, unknown>;
}

export function traceArray(value: unknown, path: string): unknown[] {
  if (!Array.isArray(value)) dependencyTraceRequestError("trace_corrupt", path);
  return value;
}

export function traceField(value: Record<string, unknown>, name: string, path: string): unknown {
  if (!(name in value)) dependencyTraceRequestError("trace_corrupt", path);
  return value[name];
}

export function traceSchema(value: Record<string, unknown>, path: string): void {
  if (traceField(value, "schemaVersion", path) !== 1) {
    dependencyTraceRequestError("unsupported_schema_version", path);
  }
}

export function traceId(value: unknown, path: string): string {
  if (
    typeof value !== "string" ||
    !/^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/.test(value) ||
    value.startsWith("_fdb:")
  ) {
    dependencyTraceRequestError("trace_corrupt", path);
  }
  return value;
}

export function traceU32(value: unknown, path: string): number {
  if (!Number.isInteger(value) || (value as number) < 0 || (value as number) > 0xffff_ffff) {
    dependencyTraceRequestError("trace_corrupt", path);
  }
  return value as number;
}

export function traceI64(value: unknown, path: string): number {
  if (!Number.isSafeInteger(value)) dependencyTraceRequestError("trace_corrupt", path);
  return value as number;
}

export function traceU64(value: unknown, path: string): string {
  if (typeof value !== "string" || !/^(0|[1-9][0-9]*)$/.test(value)) {
    dependencyTraceRequestError("trace_corrupt", path);
  }
  try {
    if (BigInt(value) > 0xffff_ffff_ffff_ffffn) {
      dependencyTraceRequestError("trace_corrupt", path);
    }
  } catch {
    dependencyTraceRequestError("trace_corrupt", path);
  }
  return value;
}

export function traceBoolean(value: unknown, path: string): boolean {
  if (typeof value !== "boolean") dependencyTraceRequestError("trace_corrupt", path);
  return value;
}

/** @internal Recursively validate one decoded native dependency-trace response. */
export function validateDependencyTraceResponse(value: unknown): DependencyTraceResultV1 {
  const rootValue = traceRecord(value, "");
  traceSchema(rootValue, "/schemaVersion");
  const rootRevisionId = traceId(
    traceField(rootValue, "rootRevisionId", "/rootRevisionId"),
    "/rootRevisionId",
  );
  const direction = traceField(rootValue, "direction", "/direction");
  if (direction !== "to_source" && direction !== "to_dependents") {
    dependencyTraceRequestError("trace_corrupt", "/direction");
  }
  const rawNodes = traceArray(traceField(rootValue, "nodes", "/nodes"), "/nodes");
  if (rawNodes.length < 1 || rawNodes.length > 101) {
    dependencyTraceRequestError("trace_corrupt", "/nodes");
  }
  const revisionIds = new Set<string>();
  const nodes = rawNodes.map((rawNode, index): DependencyTraceNodeV1 => {
    const base = `/nodes/${index}`;
    const node = traceRecord(rawNode, base);
    traceSchema(node, `${base}/schemaVersion`);
    const artifactRevisionId = traceId(
      traceField(node, "artifactRevisionId", `${base}/artifactRevisionId`),
      `${base}/artifactRevisionId`,
    );
    if (revisionIds.has(artifactRevisionId)) {
      dependencyTraceRequestError("trace_corrupt", `${base}/artifactRevisionId`);
    }
    revisionIds.add(artifactRevisionId);
    const artifactClass = traceField(node, "artifactClass", `${base}/artifactClass`);
    if (artifactClass !== "node" && artifactClass !== "edge") {
      dependencyTraceRequestError("trace_corrupt", `${base}/artifactClass`);
    }
    const role = traceField(node, "role", `${base}/role`);
    if (role !== "canonical_source" && role !== "derived") {
      dependencyTraceRequestError("trace_corrupt", `${base}/role`);
    }
    const lifecyclePath = `${base}/lifecycle`;
    const lifecycle = traceRecord(traceField(node, "lifecycle", lifecyclePath), lifecyclePath);
    traceSchema(lifecycle, `${lifecyclePath}/schemaVersion`);
    if (
      traceField(lifecycle, "artifactClass", `${lifecyclePath}/artifactClass`) !== artifactClass
    ) {
      dependencyTraceRequestError("trace_corrupt", `${lifecyclePath}/artifactClass`);
    }
    const state = lifecycle.state;
    if (artifactClass === "node") {
      if (state !== "pending" && state !== "active" && state !== "deleted") {
        dependencyTraceRequestError("trace_corrupt", `${lifecyclePath}/state`);
      }
    } else if ("state" in lifecycle) {
      dependencyTraceRequestError("trace_corrupt", `${lifecyclePath}/state`);
    }
    return {
      schemaVersion: 1,
      artifactRevisionId,
      artifactClass,
      role,
      depth: traceU32(traceField(node, "depth", `${base}/depth`), `${base}/depth`),
      lifecycle: {
        schemaVersion: 1,
        artifactClass,
        ...(artifactClass === "node" ? { state: state as "pending" | "active" | "deleted" } : {}),
        superseded: traceBoolean(
          traceField(lifecycle, "superseded", `${lifecyclePath}/superseded`),
          `${lifecyclePath}/superseded`,
        ),
        validAtEffective: traceBoolean(
          traceField(lifecycle, "validAtEffective", `${lifecyclePath}/validAtEffective`),
          `${lifecyclePath}/validAtEffective`,
        ),
      },
    };
  });
  const rawEdges = traceArray(
    traceField(rootValue, "dependencyEdges", "/dependencyEdges"),
    "/dependencyEdges",
  );
  if (rawEdges.length > 100) dependencyTraceRequestError("trace_corrupt", "/dependencyEdges");
  const dependencyIds = new Set<string>();
  const dependencyEdges = rawEdges.map((rawEdge, index): DependencyTraceEdgeV1 => {
    const base = `/dependencyEdges/${index}`;
    const edge = traceRecord(rawEdge, base);
    traceSchema(edge, `${base}/schemaVersion`);
    const dependencyId = traceId(
      traceField(edge, "dependencyId", `${base}/dependencyId`),
      `${base}/dependencyId`,
    );
    if (dependencyIds.has(dependencyId)) {
      dependencyTraceRequestError("trace_corrupt", `${base}/dependencyId`);
    }
    dependencyIds.add(dependencyId);
    return {
      schemaVersion: 1,
      dependencyId,
      sourceRevisionId: traceId(
        traceField(edge, "sourceRevisionId", `${base}/sourceRevisionId`),
        `${base}/sourceRevisionId`,
      ),
      derivedRevisionId: traceId(
        traceField(edge, "derivedRevisionId", `${base}/derivedRevisionId`),
        `${base}/derivedRevisionId`,
      ),
      registeredDependencyGeneration: traceU64(
        traceField(
          edge,
          "registeredDependencyGeneration",
          `${base}/registeredDependencyGeneration`,
        ),
        `${base}/registeredDependencyGeneration`,
      ),
    };
  });
  const checkedWorkUnits = traceU32(
    traceField(rootValue, "checkedWorkUnits", "/checkedWorkUnits"),
    "/checkedWorkUnits",
  );
  if (
    checkedWorkUnits !== dependencyEdges.length + 1 ||
    nodes.length !== dependencyEdges.length + 1
  ) {
    dependencyTraceRequestError("trace_corrupt", "/checkedWorkUnits");
  }
  if (traceField(rootValue, "complete", "/complete") !== true) {
    dependencyTraceRequestError("trace_corrupt", "/complete");
  }
  const expectedRootRole = direction === "to_source" ? "derived" : "canonical_source";
  if (nodes[0]!.artifactRevisionId !== rootRevisionId || nodes[0]!.depth !== 0) {
    dependencyTraceRequestError("trace_corrupt", "/nodes/0");
  }
  if (nodes[0]!.role !== expectedRootRole) {
    dependencyTraceRequestError("trace_corrupt", "/nodes/0/role");
  }
  for (let index = 0; index < dependencyEdges.length; index += 1) {
    const node = nodes[index + 1]!;
    const edge = dependencyEdges[index]!;
    if (node.depth !== 1) dependencyTraceRequestError("trace_corrupt", `/nodes/${index + 1}/depth`);
    if (direction === "to_dependents") {
      if (node.role !== "derived")
        dependencyTraceRequestError("trace_corrupt", `/nodes/${index + 1}/role`);
      if (edge.sourceRevisionId !== rootRevisionId)
        dependencyTraceRequestError("trace_corrupt", `/dependencyEdges/${index}/sourceRevisionId`);
      if (edge.derivedRevisionId !== node.artifactRevisionId)
        dependencyTraceRequestError("trace_corrupt", `/dependencyEdges/${index}/derivedRevisionId`);
    } else {
      if (node.role !== "canonical_source")
        dependencyTraceRequestError("trace_corrupt", `/nodes/${index + 1}/role`);
      if (edge.derivedRevisionId !== rootRevisionId)
        dependencyTraceRequestError("trace_corrupt", `/dependencyEdges/${index}/derivedRevisionId`);
      if (edge.sourceRevisionId !== node.artifactRevisionId)
        dependencyTraceRequestError("trace_corrupt", `/dependencyEdges/${index}/sourceRevisionId`);
    }
  }
  for (let index = 2; index < nodes.length; index += 1) {
    if (nodes[index - 1]!.artifactRevisionId > nodes[index]!.artifactRevisionId) {
      dependencyTraceRequestError("trace_corrupt", "/nodes");
    }
  }
  for (let index = 1; index < dependencyEdges.length; index += 1) {
    const previous = dependencyEdges[index - 1]!;
    const current = dependencyEdges[index]!;
    if (
      `${previous.derivedRevisionId}\0${previous.dependencyId}` >
      `${current.derivedRevisionId}\0${current.dependencyId}`
    ) {
      dependencyTraceRequestError("trace_corrupt", "/dependencyEdges");
    }
  }
  const boundaryValue = traceRecord(
    traceField(rootValue, "readBoundary", "/readBoundary"),
    "/readBoundary",
  );
  traceSchema(boundaryValue, "/readBoundary/schemaVersion");
  const projectionGenerationId = traceField(
    boundaryValue,
    "projectionGenerationId",
    "/readBoundary/projectionGenerationId",
  );
  if (
    typeof projectionGenerationId !== "string" ||
    !/^pgen1:[0-9a-f]{32}$/.test(projectionGenerationId)
  ) {
    dependencyTraceRequestError("trace_corrupt", "/readBoundary/projectionGenerationId");
  }
  const effectiveAtEpochS = traceI64(
    traceField(boundaryValue, "effectiveAtEpochS", "/readBoundary/effectiveAtEpochS"),
    "/readBoundary/effectiveAtEpochS",
  );
  const observedWriteBoundary = traceU64(
    traceField(boundaryValue, "observedWriteBoundary", "/readBoundary/observedWriteBoundary"),
    "/readBoundary/observedWriteBoundary",
  );
  const dependencyGeneration = traceU64(
    traceField(boundaryValue, "dependencyGeneration", "/readBoundary/dependencyGeneration"),
    "/readBoundary/dependencyGeneration",
  );
  for (let index = 0; index < dependencyEdges.length; index += 1) {
    const edgeGeneration = BigInt(dependencyEdges[index]!.registeredDependencyGeneration);
    if (edgeGeneration === 0n || edgeGeneration > BigInt(dependencyGeneration)) {
      dependencyTraceRequestError(
        "trace_corrupt",
        `/dependencyEdges/${index}/registeredDependencyGeneration`,
      );
    }
  }
  return {
    schemaVersion: 1,
    rootRevisionId,
    direction,
    nodes,
    dependencyEdges,
    checkedWorkUnits,
    complete: true,
    readBoundary: {
      schemaVersion: 1,
      effectiveAtEpochS,
      observedWriteBoundary,
      dependencyGeneration,
      projectionGenerationId,
    },
  };
}

export async function traceDependency(nativeEngine: NativeEngine, request: DependencyTraceRequestV1): Promise<DependencyTraceResultV1> {
    validateDependencyTraceRequest(request);
    const encoded = await intercept(() =>
      nativeEngine.traceDependency(
        request.rootRevisionId,
        request.direction,
        nativeFrozenContext(request.context),
        request.maxRelations,
        request.maxWorkUnits,
      ),
    );
    let value: unknown;
    try {
      value = JSON.parse(encoded);
    } catch {
      dependencyTraceRequestError("trace_corrupt", "");
    }
    return validateDependencyTraceResponse(value);
  }

export async function searchWithEvidence(nativeEngine: NativeEngine, request: EvidenceSearchRequestV1): Promise<EvidenceSearchResultV1> {
    assertKnownEvidenceKeys(request, [
      "schemaVersion",
      "query",
      "context",
      "rerankDepth",
      "useGraphArm",
      "alpha",
      "poolN",
      "includeExplanation",
      "limit",
      "graphSeed",
      "graphSeedK",
      "graphEdgeKinds",
      "graphEdgePredicates",
      "hints",
      "ceObservations",
      "ceWindows",
      "collapse",
      "queryVector",
    ]);
    if (request.schemaVersion !== 1) {
      evidenceRequestError("unsupported_schema_version", "/schemaVersion");
    }
    validateEvidenceFrozenContext(request.context);
    let nativeContext: ReturnType<typeof nativeFrozenContext>;
    try {
      nativeContext = nativeFrozenContext(request.context);
      const graphOrEdge =
        request !== null &&
        typeof request === "object" &&
        (request as { useGraphArm?: unknown }).useGraphArm === true;
      await intercept(() => nativeEngine.validateFrozenReadContext(nativeContext, graphOrEdge));
    } catch (error) {
      if (error instanceof ClosingError) throw error;
      if (error instanceof EvidenceError) throw error;
      evidenceRequestError("evidence_unavailable", "/evidenceRef");
    }
    validateFfiString(request.query);
    const limit = validateRankedResultLimit("limit", request.limit);
    if (request.rerankDepth !== undefined) {
      if (request.rerankDepth < 0) {
        throw new InvalidArgumentError(`rerankDepth must be >= 0; got ${request.rerankDepth}`);
      }
      if (!Number.isInteger(request.rerankDepth) || request.rerankDepth > 0xffffffff) {
        throw new RangeError(
          `rerankDepth must be an integer in 0..=4294967295; got ${request.rerankDepth}`,
        );
      }
    }
    if (request.useGraphArm !== undefined && typeof request.useGraphArm !== "boolean") {
      throw new TypeError(`useGraphArm must be a boolean, got ${typeof request.useGraphArm}`);
    }
    if (
      request.alpha !== undefined &&
      (typeof request.alpha !== "number" || !Number.isFinite(request.alpha))
    ) {
      throw new RangeError(`alpha must be a finite number, got ${request.alpha}`);
    }
    if (request.poolN !== undefined) {
      if (request.poolN < 0) {
        throw new InvalidArgumentError(`poolN must be >= 0; got ${request.poolN}`);
      }
      if (!Number.isInteger(request.poolN) || request.poolN > 0xffffffff) {
        throw new RangeError(`poolN must be an integer in 0..=4294967295; got ${request.poolN}`);
      }
    }
    if (
      request.includeExplanation !== undefined &&
      typeof request.includeExplanation !== "boolean"
    ) {
      throw new TypeError(
        `includeExplanation must be a boolean, got ${typeof request.includeExplanation}`,
      );
    }
    if (request.hints !== undefined && typeof request.hints !== "boolean") {
      throw new TypeError(`hints must be a boolean, got ${typeof request.hints}`);
    }
    const ceWindowsJson = validateCeOptions(request.ceObservations, request.ceWindows, request.rerankDepth ?? 0);
    const graphOptions = validateAndEncodeGraphArmOptions({
      graphSeed: request.graphSeed,
      graphSeedK: request.graphSeedK,
      graphEdgeKinds: request.graphEdgeKinds,
      graphEdgePredicates: request.graphEdgePredicates,
    });
    const collapseJson = validateCollapse(request.collapse);
    const queryVectorJson = validateQueryVector(request.queryVector);
    const result = await intercept(() =>
      nativeEngine.searchWithEvidence(
        request.query,
        nativeContext,
        request.rerankDepth,
        request.useGraphArm,
        request.alpha,
        request.poolN,
        request.includeExplanation,
        limit,
        graphOptions,
        request.hints,
        request.ceObservations,
        ceWindowsJson,
        collapseJson,
        queryVectorJson,
      ),
    );
    return mapNativeEvidenceSearch(result);
  }

export async function resolveEvidence(nativeEngine: NativeEngine, request: EvidenceResolveRequestV1): Promise<ResolvedEvidenceV1> {
    assertKnownEvidenceKeys(request, ["schemaVersion", "evidenceRef", "context"]);
    if (request.schemaVersion !== 1) {
      evidenceRequestError("unsupported_schema_version", "/schemaVersion");
    }
    validateFfiString(request.evidenceRef);
    validateEvidenceFrozenContext(request.context);
    return mapNativeResolvedEvidence(
      await intercept(() =>
        nativeEngine.resolveEvidence(request.evidenceRef, nativeFrozenContext(request.context)),
      ),
    );
  }

export async function resolveEvidenceMany(
  nativeEngine: NativeEngine,
  request: EvidenceResolveManyRequestV1,
): Promise<EvidenceResolveManyItemV1[]> {
  if (typeof request !== "object" || request === null || Array.isArray(request)) {
    throw new TypeError("request must be an EvidenceResolveManyRequestV1 object");
  }
  assertKnownEvidenceKeys(request, ["schemaVersion", "evidenceRefs", "context"]);
  if (request.schemaVersion !== 1) {
    evidenceRequestError("unsupported_schema_version", "/schemaVersion");
  }
  if (!Array.isArray(request.evidenceRefs)) {
    throw new TypeError("evidenceRefs must be an array of strings");
  }
  const refs: string[] = [];
  for (const ref of request.evidenceRefs) {
    if (typeof ref !== "string") {
      throw new TypeError(`evidenceRefs entries must be strings, got ${typeof ref}`);
    }
    validateFfiString(ref);
    refs.push(ref);
  }
  if (refs.length === 0 || refs.length > EVIDENCE_RESOLVE_MANY_MAX) {
    throw new InvalidArgumentError(
      `evidenceRefs must contain between 1 and ${EVIDENCE_RESOLVE_MANY_MAX} references; got ${refs.length}`,
    );
  }
  validateEvidenceFrozenContext(request.context);
  const nativeItems: NativeEvidenceResolveManyItemV1[] = await intercept(() =>
    nativeEngine.resolveEvidenceMany(
      request.schemaVersion,
      refs,
      nativeFrozenContext(request.context),
    ),
  );
  validateNativeEvidenceResolveMany(nativeItems, refs.length);
  return nativeItems.map((item): EvidenceResolveManyItemV1 => {
    if (item.status === "resolved") {
      return { status: "resolved", resolved: mapNativeResolvedEvidence(item.resolved!) };
    }
    return {
      status: "refused",
      reason: item.reason as EvidenceErrorReasonV1,
      fieldPath: item.fieldPath!,
    };
  });
}

export async function resolveGraphEvidence(nativeEngine: NativeEngine, request: GraphEvidenceResolveRequestV1): Promise<ResolvedGraphEvidenceV1> {
    assertKnownEvidenceKeys(request, ["schemaVersion", "evidenceRef", "context"]);
    if (request.schemaVersion !== 1) {
      evidenceRequestError("unsupported_schema_version", "/schemaVersion");
    }
    validateFfiString(request.evidenceRef);
    validateEvidenceFrozenContext(request.context);
    const encoded = await intercept(() =>
      nativeEngine.resolveGraphEvidence(
        request.evidenceRef,
        nativeFrozenContext(request.context),
      ),
    );
    let decoded: unknown;
    try {
      decoded = parseLosslessJson(encoded);
    } catch {
      evidenceRequestError("evidence_corrupt", "");
    }
    return validateResolvedGraphEvidence(decoded);
  }
