import { mapNativeGrouping, validateCollapse, type CollapseOptions, type GroupingDiagnostics } from "./grouping.js";
import { mapNativeCeObservations, validateCeOptions, type CeObservations, type CeWindowOptions } from "./ce.js";
import type { NativeEngine } from "./binding.js";
// Private search owner for the TypeScript SDK package root.
import {
  type NativeFrozenReadContextV1,
  type NativeArmDegradation,
  type NativeGraphArmOptionsInput,
  type NativeHint,
  type NativePropertyPredicateInput,
  type NativeSearchExpandResult,
  type NativeSearchFilter,
  type NativePerHitExplain,
  type NativeSearchResult,
  type NativeSnippetV1,
} from "./binding.js";
import { FathomDbError, ProjectionGenerationError, FrozenReadError, InvalidArgumentError, InvalidFilterError } from "./errors.js";
import { native } from "./binding.js";
import { intercept, interceptSync } from "./native-call.js";
import {
  decodeNativeProperties,
  decodeNativePropertyPredicates,
  encodePropertyPredicates,
  type PropertyMap,
  type PropertyPredicateExpr,
} from "./properties.js";
import { validateFfiString, validateFfiTree } from "./validation.js";
import type { GraphTruncationReasonV1, SearchExpandResult } from "./graph.js";
import { toNodeRecord, type Predicate, type ReadView } from "./read.js";

export type SoftFallbackBranch = "vector" | "text" | "text_edge" | "graph_arm";

/** Controls how the opt-in graph retrieval arm selects depth-0 BFS seeds. */
export type GraphSeedMode = "graph_fts" | "fused_top_k" | "both";

/** Which seed source introduced a `"graph_arm"` hit. */
export type GraphArmSeedSource = "fused_top_k" | "edge_fts" | "entity_fts";

export interface SoftFallback {
  branch: SoftFallbackBranch;
}

/** Why a requested search arm did not run. */
export type DegradationReason = "embedder_absent" | "embedder_timeout" | "embedder_overloaded";

/**
 * One search arm that was requested but did not run, and why.
 * `embedder_absent`: no numerical runtime was configured for this query.
 * `embedder_timeout`: the query started in its provider but exceeded the
 * dispatcher deadline; its worker retains its slot until it returns.
 * `embedder_overloaded`: the query embedding was refused because the embed
 * queue was full, or it expired in that queue; the search still returned the
 * hits of its other arms.
 */
export interface ArmDegradation {
  arm: SoftFallbackBranch;
  reason: DegradationReason;
}

/**
 * EP-17 match-centred snippet options (`snippet` on `search`,
 * `searchTextOnly` and `searchFrozen`). Every field is optional; an omitted
 * field takes its default. `maxBytes` (default 300, `40..=4000`) is the output
 * budget in UTF-8 bytes, ellipses included; `maxWindows` (default 1, `1..=3`);
 * `headBytes` (default 0, `0..=maxBytes / 2`) reserves the record start as its
 * own window; `highlights` (default false) asks for highlight ranges;
 * `maxPointQueries` (default 20, `0..=255`) caps the hits per search that get
 * a combined span query, in rank order, and later hits get the record start;
 * the per-term pass draws on a second pool of the same size. Search rejects a
 * value out of range with `InvalidArgumentError`; {@link snippetFor} clamps
 * instead.
 */
export interface SnippetOptions {
  maxBytes?: number;
  maxWindows?: number;
  headBytes?: number;
  highlights?: boolean;
  maxPointQueries?: number;
}

/** Where a snippet's text comes from: the whole body, a match window, or the record start. */
export type SnippetAnchor = "whole" | "match" | "start";

/**
 * One hit's snippet. Ranges are `[start, end)` UTF-8 byte offsets (not
 * UTF-16 indices): `windows` and `spans` into the record body, `highlights`
 * into `text`. `text` is at most `maxBytes` bytes: the windows joined in body
 * order with `"… "`, `" … "` and `" …"`. `highlights` is empty unless
 * requested; `cut` is true when any of the body is left out.
 *
 * To read a range, slice the UTF-8 bytes and decode:
 * `Buffer.from(body, "utf8").subarray(start, end).toString("utf8")` for a
 * window or span, and the same over `text` for a highlight.
 */
export interface SnippetV1 {
  /** Exact contributing stored-head extent; absent makes no extent claim. */
  scoredBytes?: number;
  text: string;
  anchor: SnippetAnchor;
  windows: [number, number][];
  spans: [number, number][];
  highlights: [number, number][];
  cut: boolean;
}

/**
 * C-2 (0.8.19 / OPP-12 Phase-1, TC-8) — the typed id-space carrier for
 * `SearchHit.id`. `space` is the lowercase discriminant (`"logical"` |
 * `"content"` | `"passage"`), mirroring the engine's `IdSpaceKind` enum (the
 * C-2 binding — a typed carrier, not a magic-prefixed string). `value` is the
 * bare id (id-space prefix stripped). The prefixed form is `${prefix}${value}`
 * (`l:`/`h:`/`p:`) — byte-identical to the pre-0.8.19 `stableId`. Only `logical`
 * ids are lifecycle-addressable.
 */
export interface IdSpace {
  space: string;
  value: string;
}

export interface SearchHit {
  /**
   * C-2 (0.8.19 / TC-8) — the typed, non-null, id-space-total hit id
   * (`{ space, value }`). Governed hits are `logical` (`"l:"`), doc-seeded hits
   * `content` (`"h:"`), synthetic passages `passage` (`"p:"`). Its `value` is
   * the bare (prefix-stripped) id; the prefixed form (`{prefix}{value}`) equals
   * the pre-0.8.19 `stableId` (which this subsumes) so cross-session
   * real-gold keying continues on `id`; it survives re-ingest and never
   * participates in ranking. The pre-C-2 positional `write_cursor` id is
   * engine-internal and no longer surfaced.
   */
  id: IdSpace;
  kind: string;
  body: string;
  /**
   * G9 RRF-fused relevance (`Σ 1/(RRF_K + rank)`; higher = more relevant),
   * optionally recency-reweighted. Raw `vec_distance_l2`/`bm25()` are fused on
   * rank, never compared raw.
   */
  score: number;
  branch: SoftFallbackBranch;
  /**
   * G0 Phase-2 — source-document provenance, the identifier `eraseSource`
   * consumes. TC-31 (0.8.20): populated on EVERY hit path, not just the graph
   * arm. Node hits (text/vector) carry the node's own `source_id`; edge hits
   * (edge-FTS, vector edge-fact) carry the edge's own; graph-arm hits carry the
   * traversed edge's (unchanged). `null` only when the stored row really has
   * NULL provenance: written before 0.8.20, or a governed row spared by the
   * step-21 backfill under the TC-11 pin.
   */
  sourceId: string | null;
  /**
   * 0.8.5 (EXP-0) — per-candidate CE score (`ce_norm = sigmoid(ce_logit)`) for
   * hits inside the reranked pool; `null` otherwise (out-of-pool, the identity
   * path, or no CE model loaded).
   */
  ceScore: number | null;
  /** Optional typed inline property map stored outside `body` (O(1) hydrated). */
  properties?: PropertyMap | null;
}

/**
 * G10 — closed metadata filter for `engine.search(query, filter?)`. All fields
 * optional; an all-`undefined` filter (or omitted) is the unfiltered path. A
 * closed shape, not an open DSL. `createdAfter` is a `created_at >= bound` lower
 * bound in unix seconds. `status` filters the vector-index `status` metadata
 * column, which ships an empty-string sentinel only (no real population source
 * yet), so a `status: "open"`-style filter prunes every row until a population
 * slice lands. Mirrors the Python `SearchFilter` (cross-binding parity).
 */
export interface SearchFilter {
  sourceType?: string;
  kind?: string;
  createdAfter?: number;
  status?: string;
  /** Ordered AND equality predicates over declared `filterable` projections. */
  attributes?: [string, string][];
  /** Typed property predicates (`Compare`, `In`, `And`, `Or`) over declared `filterable` node properties. */
  propertyPredicates?: PropertyPredicateExpr[];
}

/** Versioned validity and eligibility request for a frozen read. */
export interface ReadContextV1 {
  schemaVersion: 1;
  view: ReadView;
  eligibility: SearchFilter;
}

/** Database-local, authenticated read context minted by an Engine. */
export interface FrozenReadContextV1 {
  schemaVersion: 1;
  effectiveValidAt: number;
  context: ReadContextV1;
  token: string;
}

/** What an opt-in search hint suggests doing next. */
export type HintAction = "search" | "none";

/** Why an opt-in search hint was emitted. */
export type HintReason = "degraded" | "no_results" | "more_results";

/** Search mode suggested by a `no_results` hint. */
export type HintMode = "text" | "hybrid";

/** One opt-in agent search hint returned on `SearchResult.hints`. */
export interface Hint {
  action: HintAction;
  reason: HintReason;
  mode?: HintMode;
  limit?: number;
  arm?: string;
  cause?: string;
}

/** Closed declaration of centering and normalization applied to a precomputed query vector. */
export type QueryVectorRepresentation = "uncentered_normalized_f32";

/**
 * Caller-supplied precomputed query vector targeting an existing stored
 * embedder profile.
 *
 * `profile`, `embedderName`, `embedderRevision`, and `dimension` select and
 * check compatibility with the stored profile; they are compatibility
 * metadata, not cryptographic provenance of how `values` were computed.
 * `values` must be uncentered, finite, and L2-normalized (`||v||_2` within
 * `1.0 ± 1e-4` in f64). FathomDB never silently renormalizes or subtracts
 * `mean_vec` at the input boundary.
 */
export interface QueryVectorInput {
  profile?: string;
  embedderName: string;
  embedderRevision: string;
  dimension: number;
  representation?: QueryVectorRepresentation;
  values: readonly number[];
}

const DEFAULT_QUERY_VECTOR_PROFILE = "default";
const SUPPORTED_QUERY_VECTOR_REPRESENTATION = "uncentered_normalized_f32";
const DEFAULT_QUERY_VECTOR_DIMENSION = 384;
const MAX_QUERY_VECTOR_METADATA_BYTES = 4096;
const QUERY_VECTOR_L2_NORM_TOLERANCE = 1e-4;

function hasLoneUtf16Surrogate(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      if (i + 1 >= value.length) return true;
      const next = value.charCodeAt(i + 1);
      if (next < 0xdc00 || next > 0xdfff) return true;
      i += 1;
    } else if (code >= 0xdc00 && code <= 0xdfff) {
      return true;
    }
  }
  return false;
}

function validateQueryVectorMetadataString(field: string, value: unknown): string {
  if (
    typeof value !== "string" ||
    value.length === 0 ||
    Buffer.byteLength(value, "utf8") > MAX_QUERY_VECTOR_METADATA_BYTES ||
    value.includes("\u0000") ||
    value.includes("\u001e") ||
    hasLoneUtf16Surrogate(value)
  ) {
    throw new InvalidArgumentError(
      `${field} must be nonempty valid UTF-8, at most ${MAX_QUERY_VECTOR_METADATA_BYTES} bytes, without NUL or RS`,
    );
  }
  return value;
}

/** Validate a caller-supplied precomputed query vector and encode closed JSON. */
export function validateQueryVector(value: QueryVectorInput | undefined): string | undefined {
  if (value === undefined) return undefined;
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new InvalidArgumentError("queryVector must be a QueryVectorInput object");
  }
  assertKnownKeys(
    value,
    ["profile", "embedderName", "embedderRevision", "dimension", "representation", "values"],
    "QueryVectorInput",
  );
  const profile =
    value.profile === undefined
      ? DEFAULT_QUERY_VECTOR_PROFILE
      : validateQueryVectorMetadataString("queryVector.profile", value.profile);
  if (profile !== DEFAULT_QUERY_VECTOR_PROFILE) {
    throw new InvalidArgumentError(
      `queryVector.profile must be ${JSON.stringify(DEFAULT_QUERY_VECTOR_PROFILE)}, got ${JSON.stringify(profile)}`,
    );
  }
  const embedderName = validateQueryVectorMetadataString(
    "queryVector.embedderName",
    value.embedderName,
  );
  const embedderRevision = validateQueryVectorMetadataString(
    "queryVector.embedderRevision",
    value.embedderRevision,
  );
  const representation =
    value.representation === undefined ? SUPPORTED_QUERY_VECTOR_REPRESENTATION : value.representation;
  if (
    typeof representation !== "string" ||
    representation !== SUPPORTED_QUERY_VECTOR_REPRESENTATION
  ) {
    throw new InvalidArgumentError(
      `queryVector.representation must be ${JSON.stringify(SUPPORTED_QUERY_VECTOR_REPRESENTATION)}, got ${JSON.stringify(representation)}`,
    );
  }
  const dimension = value.dimension;
  if (typeof dimension !== "number" || !Number.isSafeInteger(dimension)) {
    throw new InvalidArgumentError("queryVector.dimension must be an integer");
  }
  if (dimension !== DEFAULT_QUERY_VECTOR_DIMENSION) {
    throw new InvalidArgumentError(
      `queryVector.dimension must be ${DEFAULT_QUERY_VECTOR_DIMENSION}, got ${dimension}`,
    );
  }
  if (!Array.isArray(value.values)) {
    throw new InvalidArgumentError("queryVector.values must be an array of finite numbers");
  }
  if (value.values.length !== DEFAULT_QUERY_VECTOR_DIMENSION) {
    throw new InvalidArgumentError(
      `queryVector.values length ${value.values.length} does not match dimension ${dimension}`,
    );
  }
  const canonical: number[] = new Array(DEFAULT_QUERY_VECTOR_DIMENSION);
  let sumSq = 0;
  for (let i = 0; i < DEFAULT_QUERY_VECTOR_DIMENSION; i += 1) {
    const raw = value.values[i];
    if (typeof raw !== "number" || !Number.isFinite(raw)) {
      throw new InvalidArgumentError(`queryVector.values[${i}] must be a finite number`);
    }
    const narrowed = Math.fround(raw);
    if (!Number.isFinite(narrowed)) {
      throw new InvalidArgumentError(`queryVector.values[${i}] overflows f32`);
    }
    const c = narrowed === 0 ? 0 : narrowed;
    sumSq += c * c;
    canonical[i] = c;
  }
  const norm = Math.sqrt(sumSq);
  if (norm === 0 || !Number.isFinite(norm)) {
    throw new InvalidArgumentError("queryVector.values must have positive finite L2 norm");
  }
  if (Math.abs(norm - 1.0) > QUERY_VECTOR_L2_NORM_TOLERANCE) {
    throw new InvalidArgumentError(
      `queryVector.values L2 norm ${norm.toFixed(8)} is outside 1.0 ± ${QUERY_VECTOR_L2_NORM_TOLERANCE}`,
    );
  }
  return JSON.stringify({
    profile,
    embedder_name: embedderName,
    embedder_revision: embedderRevision,
    dimension,
    representation,
    values: canonical,
  });
}

/**
 * Per-call ranked-search controls that cannot weaken a frozen context.
 * `snippet` (EP-17) is presentation, not part of the frozen context.
 */
export interface FrozenSearchOptions {
  collapse?: CollapseOptions;
  rerankDepth?: number;
  useGraphArm?: boolean;
  alpha?: number;
  poolN?: number;
  explain?: boolean;
  limit?: number;
  snippet?: SnippetOptions;
  graphSeed?: GraphSeedMode;
  graphSeedK?: number;
  graphEdgeKinds?: readonly string[];
  graphEdgePredicates?: readonly PropertyPredicateExpr[];
  hints?: boolean;
  ceObservations?: boolean;
  ceWindows?: CeWindowOptions;
  queryVector?: QueryVectorInput;
}

/**
 * Shared read-view and presentation options for non-graph search paths.
 */
export type BaseSearchOptions = ReadView & {
  collapse?: CollapseOptions;
  limit?: number;
  snippet?: SnippetOptions;
};

/**
 * Options for hybrid `search`. `limit` defaults to 10 and is 1–100.
 * `snippet` (EP-17) fills `SearchResult.snippets`.
 * `graphSeed`/`graphSeedK`/`graphEdgeKinds`/`graphEdgePredicates` configure
 * opt-in graph-arm seeding and edge filtering.
 * `hints` enables opt-in agent hints on `SearchResult.hints`.
 */
export type SearchOptions = BaseSearchOptions & {
  graphSeed?: GraphSeedMode;
  graphSeedK?: number;
  graphEdgeKinds?: readonly string[];
  graphEdgePredicates?: readonly PropertyPredicateExpr[];
  hints?: boolean;
  ceObservations?: boolean;
  ceWindows?: CeWindowOptions;
  queryVector?: QueryVectorInput;
};

/** Alias for {@link SearchOptions} covering per-call hybrid search options. */
export type SearchCallOptions = SearchOptions;

/** Direct body FTS options. Filters apply before candidate bounds and ranking. */
export type TextSearchOptions = BaseSearchOptions & { filter?: SearchFilter };

/** Options for the initial ranked hits returned by {@link graph.searchExpand}. */
export interface SearchExpandOptions {
  searchLimit?: number;
  view?: ReadView;
  /** Optional bounded grouping; graph expansion refuses a present value. */
  collapse?: CollapseOptions;
}

export function validateRankedResultLimit(name: string, limit: number | undefined): number {
  const resolved = limit ?? 10;
  if (!Number.isInteger(resolved) || resolved < 1 || resolved > 100) {
    throw new InvalidArgumentError(`${name} must be an integer in 1..=100; got ${resolved}`);
  }
  return resolved;
}

const SNIPPET_INTEGER_FIELDS = ["maxBytes", "maxWindows", "headBytes", "maxPointQueries"] as const;

/**
 * Type-checks EP-17 snippet options before the native call. Ranges are the
 * engine's check (`InvalidArgumentError`); an integer past the safe range is
 * out of every range and is refused here, because napi cannot carry it
 * exactly.
 */
export function validateSnippetOptions(snippet: unknown): void {
  validateSnippetOptionTypes(snippet);
  if (snippet === undefined) return;
  const fields = snippet as Record<string, unknown>;
  for (const name of SNIPPET_INTEGER_FIELDS) {
    const value = fields[name];
    if (typeof value === "number" && !Number.isSafeInteger(value)) {
      throw new InvalidArgumentError(`snippet ${name} is out of range, got ${value}`);
    }
  }
}

function validateSnippetOptionTypes(snippet: unknown): void {
  if (snippet === undefined) return;
  if (typeof snippet !== "object" || snippet === null || Array.isArray(snippet)) {
    throw new TypeError(`snippet must be a SnippetOptions object, got ${typeof snippet}`);
  }
  assertKnownKeys(snippet, [...SNIPPET_INTEGER_FIELDS, "highlights"], "SnippetOptions");
  const fields = snippet as Record<string, unknown>;
  for (const name of SNIPPET_INTEGER_FIELDS) {
    const value = fields[name];
    if (value !== undefined && (typeof value !== "number" || !Number.isInteger(value))) {
      throw new TypeError(`snippet ${name} must be an integer, got ${String(value)}`);
    }
  }
  if (fields.highlights !== undefined && typeof fields.highlights !== "boolean") {
    throw new TypeError(`snippet highlights must be a boolean, got ${typeof fields.highlights}`);
  }
}

/**
 * EP-17 pure snippet selector, the same function search uses. `spans` are
 * match spans as `[start, end)` UTF-8 byte offsets into `body` (not UTF-16
 * indices), so `Buffer.from(body, "utf8").subarray(start, end).toString("utf8")`
 * is the matched text; spans that are empty, run past the body or split a
 * character are ignored. `options` defaults to all-default `SnippetOptions`; values out of
 * range are clamped, so this does not throw for a well-typed call. No
 * database is involved.
 *
 * @throws TypeError when `body` is not a string, a span is not a pair of
 *   integers, or an option has the wrong type.
 * @throws InvalidArgumentError when `options` has an unknown key.
 */
export function snippetFor(
  body: string,
  spans: readonly (readonly [number, number])[],
  options?: SnippetOptions,
): SnippetV1 {
  if (typeof body !== "string") {
    throw new TypeError(`body must be a string, got ${typeof body}`);
  }
  if (!Array.isArray(spans)) {
    throw new TypeError("spans must be an array of [start, end] pairs");
  }
  const nativeSpans: number[][] = [];
  for (const span of spans) {
    if (!Array.isArray(span) || span.length !== 2 || !span.every(Number.isInteger)) {
      throw new TypeError(`each span must be a [start, end] pair of integers, got ${String(span)}`);
    }
    // napi cannot carry an unsafe integer exactly; no body reaches that far.
    if (span.every(Number.isSafeInteger)) nativeSpans.push([span[0]!, span[1]!]);
  }
  validateSnippetOptionTypes(options);
  let nativeOptions = options;
  if (options !== undefined) {
    const bound = Number.MAX_SAFE_INTEGER;
    const clamp = (v: number | undefined) => (v === undefined ? v : Math.max(-bound, Math.min(bound, v)));
    nativeOptions = {
      maxBytes: clamp(options.maxBytes),
      maxWindows: clamp(options.maxWindows),
      headBytes: clamp(options.headBytes),
      highlights: options.highlights,
      maxPointQueries: clamp(options.maxPointQueries),
    };
  }
  return mapNativeSnippet(interceptSync(() => native.snippetFor(body, nativeSpans, nativeOptions)));
}

export function validateAndEncodeGraphArmOptions(input: {
  graphSeed?: unknown;
  graphSeedK?: unknown;
  graphEdgeKinds?: unknown;
  graphEdgePredicates?: unknown;
}): NativeGraphArmOptionsInput | undefined {
  const { graphSeed, graphSeedK, graphEdgeKinds, graphEdgePredicates } = input;
  if (
    graphSeed === undefined &&
    graphSeedK === undefined &&
    graphEdgeKinds === undefined &&
    graphEdgePredicates === undefined
  ) {
    return undefined;
  }
  const out: NativeGraphArmOptionsInput = {};
  if (graphSeed !== undefined) {
    if (typeof graphSeed !== "string") {
      throw new TypeError(`graphSeed must be a string, got ${typeof graphSeed}`);
    }
    validateFfiString(graphSeed);
    if (graphSeed !== "graph_fts" && graphSeed !== "fused_top_k" && graphSeed !== "both") {
      throw new InvalidArgumentError(
        `graphSeed must be "graph_fts", "fused_top_k", or "both"; got ${JSON.stringify(graphSeed)}`,
      );
    }
    out.graphSeed = graphSeed;
  }
  if (graphSeedK !== undefined) {
    if (typeof graphSeedK !== "number" || !Number.isInteger(graphSeedK)) {
      throw new InvalidArgumentError(`graphSeedK must be an integer in 1..=100; got ${String(graphSeedK)}`);
    }
    if (graphSeedK < 1 || graphSeedK > 100) {
      throw new InvalidArgumentError(`graphSeedK must be an integer in 1..=100; got ${graphSeedK}`);
    }
    out.graphSeedK = graphSeedK;
  }
  if (graphEdgeKinds !== undefined) {
    if (!Array.isArray(graphEdgeKinds)) {
      throw new TypeError(`graphEdgeKinds must be an array of strings, got ${typeof graphEdgeKinds}`);
    }
    const kinds: string[] = [];
    for (const item of graphEdgeKinds) {
      if (typeof item !== "string") {
        throw new TypeError(`graphEdgeKinds entries must be strings, got ${typeof item}`);
      }
      validateFfiString(item);
      if (item.length === 0 || item.includes("\x1e")) {
        throw new InvalidFilterError(
          "graphEdgeKinds entries must be non-empty and contain no record separator bytes",
        );
      }
      kinds.push(item);
    }
    out.graphEdgeKinds = kinds;
  }
  if (graphEdgePredicates !== undefined) {
    if (!Array.isArray(graphEdgePredicates)) {
      throw new TypeError(
        `graphEdgePredicates must be an array of PropertyPredicateExpr, got ${typeof graphEdgePredicates}`,
      );
    }
    if (graphEdgePredicates.length > 32) {
      throw new InvalidFilterError(
        `graphEdgePredicates accepts at most 32 predicates; got ${graphEdgePredicates.length}`,
      );
    }
    out.graphEdgePredicates = encodePropertyPredicates(
      graphEdgePredicates as PropertyPredicateExpr[],
    );
  }
  return out;
}

export function splitSearchOptions(options: SearchOptions | undefined): {
  limit: number;
  view: ReadView | undefined;
  snippet: SnippetOptions | undefined;
  graphOptions: NativeGraphArmOptionsInput | undefined;
  hints: boolean | undefined;
  ceObservations: boolean | undefined;
  ceWindows: CeWindowOptions | undefined;
  collapseJson: string | undefined;
  queryVectorJson: string | undefined;
} {
  if (options === undefined) {
    return {
      limit: 10,
      view: undefined,
      snippet: undefined,
      graphOptions: undefined,
      hints: undefined,
      ceObservations: undefined,
      ceWindows: undefined,
      collapseJson: undefined,
      queryVectorJson: undefined,
    };
  }
  const {
    limit,
    snippet,
    graphSeed,
    graphSeedK,
    graphEdgeKinds,
    graphEdgePredicates,
    hints,
    ceObservations,
    ceWindows,
    collapse,
    queryVector,
    ...view
  } = options;
  if (hints !== undefined && typeof hints !== "boolean") {
    throw new TypeError(`hints must be a boolean, got ${typeof hints}`);
  }
  validateSnippetOptions(snippet);
  const graphOptions = validateAndEncodeGraphArmOptions({
    graphSeed,
    graphSeedK,
    graphEdgeKinds,
    graphEdgePredicates,
  });
  return {
    limit: validateRankedResultLimit("limit", limit),
    view: Object.keys(view).length === 0 ? undefined : view,
    snippet,
    graphOptions,
    hints,
    ceObservations,
    ceWindows,
    collapseJson: validateCollapse(collapse),
    queryVectorJson: validateQueryVector(queryVector),
  };
}

export function mapNativeHints(native: NativeHint[] | null | undefined): { hints?: Hint[] } {
  if (native === null || native === undefined) return {};
  return {
    hints: native.map((entry) => ({
      action: entry.action as HintAction,
      reason: entry.reason as HintReason,
      ...(entry.mode == null ? {} : { mode: entry.mode as HintMode }),
      ...(entry.limit == null ? {} : { limit: entry.limit }),
      ...(entry.arm == null ? {} : { arm: entry.arm }),
      ...(entry.cause == null ? {} : { cause: entry.cause }),
    })),
  };
}

export function mapNativeSearchResult(r: NativeSearchResult): SearchResult {
  const branch = r.softFallback?.branch;
  const e = r.explanation;
  return {
    projectionCursor: r.projectionCursor,
    softFallback:
      branch === "vector" || branch === "text" || branch === "text_edge" || branch === "graph_arm"
        ? { branch: branch as SoftFallbackBranch }
        : null,
    results: r.results.map((hit) => ({
      id: { space: hit.id.space, value: hit.id.value },
      kind: hit.kind,
      body: hit.body,
      score: hit.score,
      branch:
        hit.branch === "vector" || hit.branch === "text_edge" || hit.branch === "graph_arm"
          ? (hit.branch as SoftFallbackBranch)
          : "text",
      sourceId: hit.sourceId ?? null,
      ceScore: hit.ceScore ?? null,
      properties: decodeNativeProperties(hit.properties),
    })),
    explanation: e ? mapCandidateNativeExplanation(e, r.results) : null,
    ...mapNativeDegradations(r.degradations),
    ...mapNativeSnippets(r.snippets),
    ...mapNativeHints(r.hints),
    ...mapNativeCeObservations(r.ceObservationsJson),
    ...mapNativeGrouping(r.groupingJson),
  };
}

/** `{ snippets }` when the native sidecar is present, else `{}`. */
export function mapNativeSnippets(
  native: NativeSnippetV1[] | null | undefined,
): { snippets?: SnippetV1[] } {
  if (native === null || native === undefined) return {};
  return { snippets: native.map(mapNativeSnippet) };
}

function mapNativeSnippet(native: NativeSnippetV1): SnippetV1 {
  const extent = native.scoredBytes;
  if (extent != null && (typeof extent !== "number" || !Number.isInteger(extent) || extent < 0 || extent > 0xffffffff)) {
    throw new ProjectionGenerationError("projection generation projection_generation_corrupt at /scoredBytes", "projection_generation_corrupt", "/scoredBytes");
  }
  const pairs = (ranges: number[][]): [number, number][] =>
    ranges.map((range) => [range[0]!, range[1]!]);
  return {
    ...(extent == null ? {} : {scoredBytes: extent}),
    text: native.text,
    anchor: native.anchor as SnippetAnchor,
    windows: pairs(native.windows),
    spans: pairs(native.spans),
    highlights: pairs(native.highlights),
    cut: native.cut,
  };
}

/**
 * `{ degradations }` when the native list is non-empty, else `{}`, so the key
 * is absent when no bounded cause is reported.
 */
export function mapNativeDegradations(
  native: NativeArmDegradation[] | null | undefined,
): { degradations?: ArmDegradation[] } {
  if (!native || native.length === 0) return {};
  return {
    degradations: native.map((entry) => ({
      arm: entry.arm as SoftFallbackBranch,
      reason: entry.reason as DegradationReason,
    })),
  };
}

export function assertKnownKeys(value: object, allowed: readonly string[], name: string): void {
  const unknown = Object.keys(value)
    .filter((key) => !allowed.includes(key))
    .sort();
  if (unknown.length > 0) {
    throw new InvalidArgumentError(`${name} has unknown field ${unknown[0]}`);
  }
}

export function validateReadContext(context: ReadContextV1): void {
  assertKnownKeys(context, ["schemaVersion", "view", "eligibility"], "ReadContextV1");
  if (context.schemaVersion !== 1) {
    throw new InvalidArgumentError("ReadContextV1.schemaVersion must be 1");
  }
  assertKnownKeys(
    context.view,
    ["includeSuperseded", "includeInactive", "includeOutOfWindow", "validAsOf"],
    "ReadContextV1.view",
  );
  assertKnownKeys(
    context.eligibility,
    ["sourceType", "kind", "createdAfter", "status", "attributes", "propertyPredicates"],
    "ReadContextV1.eligibility",
  );
}

export function toNativeSearchFilter(
  filter: SearchFilter | undefined,
): NativeSearchFilter | undefined {
  if (filter === undefined) return undefined;
  return {
    sourceType: filter.sourceType,
    kind: filter.kind,
    createdAfter: filter.createdAfter,
    status: filter.status,
    attributes: filter.attributes,
    propertyPredicates:
      filter.propertyPredicates === undefined
        ? undefined
        : encodePropertyPredicates(filter.propertyPredicates),
  };
}

function toNativeFrozenEligibility(
  filter: SearchFilter | undefined,
  propertyPredicatesFieldPath: string,
): NativeSearchFilter {
  if (filter === undefined) return {};
  let propertyPredicates: NativePropertyPredicateInput[] | undefined;
  if (filter.propertyPredicates !== undefined) {
    try {
      propertyPredicates = encodePropertyPredicates(filter.propertyPredicates);
    } catch (err) {
      if (err instanceof InvalidFilterError) {
        throw new FrozenReadError(
          `context_invalid at ${propertyPredicatesFieldPath}`,
          "context_invalid",
          propertyPredicatesFieldPath,
        );
      }
      throw err;
    }
  }
  return {
    sourceType: filter.sourceType,
    kind: filter.kind,
    createdAfter: filter.createdAfter,
    status: filter.status,
    attributes: filter.attributes,
    propertyPredicates,
  };
}

export function nativeFrozenContext(context: FrozenReadContextV1): NativeFrozenReadContextV1 {
  return {
    schemaVersion: context.schemaVersion,
    effectiveValidAt: context.effectiveValidAt,
    context: {
      schemaVersion: context.context.schemaVersion,
      view: context.context.view,
      eligibility: toNativeFrozenEligibility(
        context.context.eligibility,
        "/context/eligibility/propertyPredicates",
      ),
    },
    token: context.token,
  };
}

/**
 * 0.8.11 Slice 40 (#17) — one term of the unified `Filter` grammar (G4 + G10),
 * a discriminated union mirroring `fathomdb_engine::FilterTerm`
 * (ADR-0.8.11, Option A). Six variants: the four G10 shorthand metadata fields,
 * the general G4 json-path `Predicate` (`json`), and the typed declared-property
 * `PropertyPredicate` (`property`). The `json` term is accepted on
 * `read.listFilter` but **typed-rejected** on `search` (D3: an arbitrary
 * json-path predicate is never demoted to a post-KNN `json_extract`).
 */
export type FilterTerm =
  | { term: "source_type"; value: string }
  | { term: "kind"; value: string }
  | { term: "created_after"; value: number }
  | { term: "status"; value: string }
  | { term: "json"; predicate: Predicate }
  | { term: "property"; predicate: PropertyPredicateExpr };

/**
 * 0.8.11 Slice 40 (#17) — the unified, closed `Filter` contract. ONE typed
 * surface (implicit-AND `terms`) dispatched to two backends: search filtering
 * and `read.listFilter`. The shipped `SearchFilter` (G10) and `Predicate` lists
 * (G4) re-express as sugar that lowers into this type (D4). Mirrors the Python
 * `fathomdb.filter.Filter` (cross-binding parity, X1).
 */
export interface Filter {
  terms: FilterTerm[];
}

export const SEARCH_JSON_REJECT =
  "arbitrary json-path predicate not supported on search_filtered; it would " +
  "require a post-KNN json_extract that defeats the indexed pre-KNN filter " +
  "(ADR-0.8.11 D3 no-demotion guarantee)";

export function isUnifiedFilter(f: SearchFilter | Filter | undefined): f is Filter {
  return f !== undefined && Array.isArray((f as Filter).terms);
}

/**
 * Search backend lowering of the unified `Filter` to the shipped `SearchFilter`
 * sugar. Typed-rejects a `json` term with `InvalidFilterError` (D3 no-demotion
 * guarantee); the lowering is canonical-order-independent.
 */
export function filterToSearchFilter(filter: Filter): SearchFilter {
  const sf: SearchFilter = {};
  const propertyPredicates: PropertyPredicateExpr[] = [];
  for (const t of filter.terms) {
    switch (t.term) {
      case "source_type":
        sf.sourceType = t.value;
        break;
      case "kind":
        sf.kind = t.value;
        break;
      case "created_after":
        sf.createdAfter = t.value;
        break;
      case "status":
        sf.status = t.value;
        break;
      case "property":
        propertyPredicates.push(t.predicate);
        break;
      case "json":
        throw new InvalidFilterError(SEARCH_JSON_REJECT);
    }
  }
  if (propertyPredicates.length > 0) {
    encodePropertyPredicates(propertyPredicates);
    sf.propertyPredicates = propertyPredicates;
  }
  return sf;
}

/** D4 sugar: re-express a shipped `SearchFilter` as the unified `Filter`. */
export function searchFilterToFilter(sf: SearchFilter): Filter {
  if (sf.attributes !== undefined && sf.attributes.length > 0) {
    throw new InvalidFilterError(
      "projected attribute predicates are not supported by the unified Filter grammar",
    );
  }
  const terms: FilterTerm[] = [];
  if (sf.sourceType !== undefined) terms.push({ term: "source_type", value: sf.sourceType });
  if (sf.kind !== undefined) terms.push({ term: "kind", value: sf.kind });
  if (sf.createdAfter !== undefined) terms.push({ term: "created_after", value: sf.createdAfter });
  if (sf.status !== undefined) terms.push({ term: "status", value: sf.status });
  if (sf.propertyPredicates !== undefined) {
    for (const predicate of sf.propertyPredicates) {
      terms.push({ term: "property", predicate });
    }
  }
  return { terms };
}

/**
 * 0.8.8 EXP-OBS (Slice 10) — query-level retrieval trace (mirror of the Rust
 * `QueryTrace`). Present only on the opt-in `search(..., { explain: true })` path,
 * inside `Explanation.trace`. `queryChars` is the query LENGTH only (never the
 * text); `embedderId` is `"name@rev (dim=N)"` (`""` when none). Field
 * names/order mirror the Python `QueryTrace` (cross-binding parity).
 */
/** Opt-in per-stage wall-clock retrieval timings in milliseconds (`ADR-0.8.39 #110`). */
export interface QueryTimings {
  embedWaitMs: number;
  embedComputeMs: number;
  ftsNodeMs: number;
  ftsEdgeMs: number;
  vecPhase1BitMs: number;
  vecPhase2F32Ms: number;
  graphArmMs: number;
  fusionMs: number;
  rerankMs: number;
  snapshotWaitMs: number;
  totalTxMs: number;
}

/** Opt-in graph-arm frontier diagnostics (`ADR-0.8.39 #110`). */
export interface GraphFrontierStats {
  seedsConsidered: number;
  seedsResolved: number;
  frontierNonempty: boolean;
  graphCandidatesEmitted: number;
  boundReached: boolean;
}

export interface QueryTrace {
  queryChars: number;
  k: number;
  rerankDepth: number;
  poolN: number;
  alpha: number;
  useGraphArm: boolean;
  recency: boolean;
  embedderId: string;
  ceActive: boolean;
  vectorHits: number;
  textHits: number;
  graphHits: number;
  /**
   * Route-qualified edge-FTS counter on `Explanation.trace`. Without `collapse`,
   * this is the legacy counterfactual census of edge-FTS candidates excluded
   * only by a node-scoped attribute predicate. On successful grouped queries
   * (`grouping.policyId === "grouped_v1"`), this counts edge-FTS candidates
   * delivered to the grouped collector and then rejected by a node-scoped
   * attribute predicate: because `grouped_v1` enforces eligibility in SQL before
   * delivery and has no post-admission rejection stage, its exact known-work
   * count is `0` (not a counterfactual census, not an estimate of SQL-filtered
   * edges, and not group/quota/cap pruning).
   */
  droppedEdgeHits: number;
  /**
   * SHA-256 (lowercase hex) of the engine's effective query stop words, sorted
   * and joined by newline; {@link DEFAULT_STOP_WORDS_SHA256} for the built-in list.
   */
  stopWordsSha256: string;
  /** Opt-in per-stage wall-clock timings (`ADR-0.8.39 #110`). */
  timingsMs?: QueryTimings;
  /** Opt-in graph-arm frontier diagnostics (`ADR-0.8.39 #110`). */
  graphFrontier?: GraphFrontierStats;
}

/**
 * 0.8.8 EXP-OBS (Slice 10) — per-hit provenance + score breakdown (mirror of the
 * Rust `PerHitExplain`); parallel to (and same order as) `SearchResult.results`.
 * `id` is the engine-internal positional `write_cursor` (a `number`) — NOT the
 * typed `SearchHit.id` (`IdSpace`). Correlate an explain entry to its
 * `SearchHit` by ARRAY POSITION (`perHit[i]` ↔ `results[i]`), not by id.
 * `fusedScore` is the RAW post-recency, pre-CE RRF score (not normalized).
 * `importance`/`confidence` (0.8.16 Slice 5 / F9) are the node importance / edge
 * confidence applied to this hit's contribution (`null` = graceful-absent /
 * neutral); they mirror the Python `PerHitExplain` additive fields.
 */
export interface PerHitExplain {
  id: number;
  arm: SoftFallbackBranch;
  vectorRank: number | null;
  textRank: number | null;
  graphRank: number | null;
  fusedScore: number;
  ceScore: number | null;
  blended: number;
  importance: number | null;
  confidence: number | null;
  graphSeedSource?: GraphArmSeedSource | null;
  graphHopDepth?: number | null;
  /**
   * Pre-RRF cosine similarity (`1.0 - vec_distance_cosine`, clamped to `[-1.0, 1.0]`)
   * when this hit was scored by the vector arm (`vectorRank !== null`); `null` otherwise
   * or for zero-norm vectors.
   */
  readonly vectorCosine?: number | null;
  structural?: StructuralInclusionV1;
}

export type StructuralInclusionStateV1 = "included" | "degraded";
export type StructuralProjectionOriginV1 =
  "synchronous_body_fts" | "current_dense_generation" | "graph_traversal";
export type StructuralDependencyStateV1 = "not_applicable" | "not_registered" | "registered";
export type StructuralLifecycleStateV1 =
  "node_pending" | "node_active" | "node_deleted" | "edge_valid";
export type StructuralDegradationCodeV1 =
  | "soft_fallback_text"
  | "soft_fallback_text_edge"
  | "projection_legacy_unverified"
  | "projection_blocked"
  | "projection_deferred"
  | "graph_bound_reached";

export interface StructuralInclusionV1 {
  schemaVersion: 1;
  inclusionState: StructuralInclusionStateV1;
  projectionOrigin: StructuralProjectionOriginV1;
  dependencyState: StructuralDependencyStateV1;
  lifecycleState: StructuralLifecycleStateV1;
  degradationCodes: StructuralDegradationCodeV1[];
}

/**
 * @internal — map one native per-hit explain object into the public
 * {@link PerHitExplain}. Factored out of `Engine.search` so the mapping is
 * unit-testable against a fake native object without the compiled `.node`
 * (0.8.16 Slice 5 / F9, codex §9 fix-2). `importance`/`confidence` are the
 * additive F9 fields (node importance / edge confidence applied to this hit's
 * contribution; `null` = graceful-absent / neutral), symmetric with the Python
 * `_map_per_hit_explain` wrapper.
 */
export function mapPerHitExplain(p: NativePerHitExplain): PerHitExplain {
  const invalid = (path: string): never => {
    throw new FathomDbError(`invalid explanation response at ${path}`);
  };
  const optionalU32 = (value: number | null | undefined, path: string): void => {
    if (
      value !== null &&
      value !== undefined &&
      (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff)
    ) {
      invalid(path);
    }
  };
  const finite = (value: number | null | undefined, path: string, optional = false): void => {
    if (optional && (value === null || value === undefined)) return;
    if (typeof value !== "number" || !Number.isFinite(value)) invalid(path);
  };
  if (!Number.isSafeInteger(p.id) || p.id < 0) invalid("/id");
  if (p.arm !== "vector" && p.arm !== "text" && p.arm !== "text_edge" && p.arm !== "graph_arm") {
    invalid("/arm");
  }
  optionalU32(p.vectorRank, "/vectorRank");
  optionalU32(p.textRank, "/textRank");
  optionalU32(p.graphRank, "/graphRank");
  finite(p.fusedScore, "/fusedScore");
  finite(p.ceScore, "/ceScore", true);
  finite(p.blended, "/blended");
  finite(p.importance, "/importance", true);
  finite(p.confidence, "/confidence", true);
  if (
    p.graphSeedSource !== null &&
    p.graphSeedSource !== undefined &&
    p.graphSeedSource !== "fused_top_k" &&
    p.graphSeedSource !== "edge_fts" &&
    p.graphSeedSource !== "entity_fts"
  ) {
    invalid("/graphSeedSource");
  }
  optionalU32(p.graphHopDepth, "/graphHopDepth");
  const rawVectorCosine = p.vectorCosine ?? null;
  if (
    rawVectorCosine !== null &&
    (typeof rawVectorCosine !== "number" ||
      !Number.isFinite(rawVectorCosine) ||
      rawVectorCosine < -1.0 ||
      rawVectorCosine > 1.0)
  ) {
    invalid("/vectorCosine");
  }
  const vectorCosine = Object.is(rawVectorCosine, -0) ? 0 : rawVectorCosine;
  const result: PerHitExplain = {
    id: p.id,
    arm: p.arm as SoftFallbackBranch,
    vectorRank: p.vectorRank ?? null,
    textRank: p.textRank ?? null,
    graphRank: p.graphRank ?? null,
    fusedScore: p.fusedScore,
    ceScore: p.ceScore ?? null,
    blended: p.blended,
    importance: p.importance ?? null,
    confidence: p.confidence ?? null,
    graphSeedSource: (p.graphSeedSource ?? null) as GraphArmSeedSource | null,
    graphHopDepth: p.graphHopDepth ?? null,
    vectorCosine,
  };
  if (p.structural !== undefined) {
    const structural = p.structural;
    if (structural === null || typeof structural !== "object") invalid("/structural");
    if (structural.schemaVersion !== 1) invalid("/structural/schemaVersion");
    if (structural.inclusionState !== "included" && structural.inclusionState !== "degraded") {
      invalid("/structural/inclusionState");
    }
    if (
      structural.projectionOrigin !== "synchronous_body_fts" &&
      structural.projectionOrigin !== "current_dense_generation" &&
      structural.projectionOrigin !== "graph_traversal"
    ) {
      invalid("/structural/projectionOrigin");
    }
    if (
      structural.dependencyState !== "not_applicable" &&
      structural.dependencyState !== "not_registered" &&
      structural.dependencyState !== "registered"
    ) {
      invalid("/structural/dependencyState");
    }
    if (
      structural.lifecycleState !== "node_pending" &&
      structural.lifecycleState !== "node_active" &&
      structural.lifecycleState !== "node_deleted" &&
      structural.lifecycleState !== "edge_valid"
    ) {
      invalid("/structural/lifecycleState");
    }
    if (!Array.isArray(structural.degradationCodes)) {
      invalid("/structural/degradationCodes");
    }
    const degradationOrder = [
      "soft_fallback_text",
      "soft_fallback_text_edge",
      "projection_legacy_unverified",
      "projection_blocked",
      "projection_deferred",
      "graph_bound_reached",
    ] as const;
    let previous = -1;
    structural.degradationCodes.forEach((code, index) => {
      const ordinal = degradationOrder.indexOf(code as (typeof degradationOrder)[number]);
      if (ordinal < 0 || ordinal <= previous) {
        invalid(`/structural/degradationCodes/${index}`);
      }
      previous = ordinal;
    });
    if ((structural.inclusionState === "included") !== (structural.degradationCodes.length === 0)) {
      invalid("/structural/inclusionState");
    }
    result.structural = {
      schemaVersion: 1,
      inclusionState: structural.inclusionState as StructuralInclusionStateV1,
      projectionOrigin: structural.projectionOrigin as StructuralProjectionOriginV1,
      dependencyState: structural.dependencyState as StructuralDependencyStateV1,
      lifecycleState: structural.lifecycleState as StructuralLifecycleStateV1,
      degradationCodes: structural.degradationCodes as StructuralDegradationCodeV1[],
    };
  }
  return result;
}

export function mapCandidateNativeExplanation(
  value: NonNullable<NativeSearchResult["explanation"]>,
  nativeResults: NativeSearchResult["results"],
): Explanation {
  const invalid = (path: string): never => {
    throw new FathomDbError(`invalid explanation response at ${path}`);
  };
  const u32 = (candidate: unknown, path: string, positive = false): number => {
    if (
      !Number.isInteger(candidate) ||
      (candidate as number) < 0 ||
      (candidate as number) > 0xffff_ffff ||
      (positive && candidate === 0)
    ) {
      invalid(path);
    }
    return candidate as number;
  };
  const trace = value.trace;
  if (trace === null || typeof trace !== "object") invalid("/trace");
  const queryChars = u32(trace.queryChars, "/trace/queryChars");
  const k = u32(trace.k, "/trace/k", true);
  if (k > 100) invalid("/trace/k");
  const rerankDepth = u32(trace.rerankDepth, "/trace/rerankDepth");
  const poolN = u32(trace.poolN, "/trace/poolN");
  if (typeof trace.alpha !== "number" || !Number.isFinite(trace.alpha)) {
    invalid("/trace/alpha");
  }
  if (typeof trace.useGraphArm !== "boolean") invalid("/trace/useGraphArm");
  if (typeof trace.recency !== "boolean") invalid("/trace/recency");
  if (typeof trace.embedderId !== "string") invalid("/trace/embedderId");
  if (typeof trace.ceActive !== "boolean") invalid("/trace/ceActive");
  const vectorHits = u32(trace.vectorHits, "/trace/vectorHits");
  const textHits = u32(trace.textHits, "/trace/textHits");
  const graphHits = u32(trace.graphHits, "/trace/graphHits");
  const droppedEdgeHits = u32(trace.droppedEdgeHits, "/trace/droppedEdgeHits");
  // Additive 0.8.28 field: an older native trace without it maps to "".
  const stopWordsSha256 = trace.stopWordsSha256 ?? "";
  if (typeof stopWordsSha256 !== "string") invalid("/trace/stopWordsSha256");
  if (
    value.correlationId !== undefined &&
    (typeof value.correlationId !== "string" ||
      !/^(?:q[0-9]+|x[0-9a-f]{32})-(?:0|[1-9][0-9]*)$/.test(value.correlationId))
  ) {
    invalid("/correlationId");
  }
  if (!Array.isArray(value.perHit) || value.perHit.length !== nativeResults.length) {
    invalid("/perHit");
  }
  const seenIds = new Set<number>();
  const allowedArms = new Set(["vector", "text", "text_edge", "graph_arm"]);
  const perHit = value.perHit.map((nativeExplain, index) => {
    const prefix = `/perHit/${index}`;
    let mapped: PerHitExplain;
    try {
      mapped = mapPerHitExplain(nativeExplain);
    } catch (error) {
      const marker = "invalid explanation response at ";
      if (error instanceof FathomDbError && error.message.startsWith(marker)) {
        invalid(`${prefix}${error.message.slice(marker.length)}`);
      }
      throw error;
    }
    if (seenIds.has(mapped.id)) invalid(`${prefix}/id`);
    seenIds.add(mapped.id);
    const nativeHit = nativeResults[index]!;
    if (!allowedArms.has(nativeHit.branch)) invalid(`/results/${index}/branch`);
    if (typeof nativeHit.score !== "number" || !Number.isFinite(nativeHit.score)) {
      invalid(`/results/${index}/score`);
    }
    const hitCeScore = nativeHit.ceScore ?? null;
    if (
      hitCeScore !== null &&
      (typeof hitCeScore !== "number" ||
        !Number.isFinite(hitCeScore) ||
        hitCeScore < 0 ||
        hitCeScore > 1)
    ) {
      invalid(`/results/${index}/ceScore`);
    }
    if (mapped.arm !== nativeHit.branch) invalid(`${prefix}/arm`);
    if (mapped.blended !== nativeHit.score) invalid(`${prefix}/blended`);
    if (mapped.ceScore !== hitCeScore) invalid(`${prefix}/ceScore`);
    return mapped;
  });
  const finiteMs = (candidate: unknown, path: string): number => {
    if (typeof candidate !== "number" || !Number.isFinite(candidate) || candidate < 0) {
      invalid(path);
    }
    return candidate as number;
  };
  let timingsMs: QueryTimings | undefined;
  if (trace.timingsMs !== undefined && trace.timingsMs !== null) {
    if (typeof trace.timingsMs !== "object") invalid("/trace/timingsMs");
    timingsMs = {
      embedWaitMs: finiteMs(trace.timingsMs.embedWaitMs, "/trace/timingsMs/embedWaitMs"),
      embedComputeMs: finiteMs(trace.timingsMs.embedComputeMs, "/trace/timingsMs/embedComputeMs"),
      ftsNodeMs: finiteMs(trace.timingsMs.ftsNodeMs, "/trace/timingsMs/ftsNodeMs"),
      ftsEdgeMs: finiteMs(trace.timingsMs.ftsEdgeMs, "/trace/timingsMs/ftsEdgeMs"),
      vecPhase1BitMs: finiteMs(trace.timingsMs.vecPhase1BitMs, "/trace/timingsMs/vecPhase1BitMs"),
      vecPhase2F32Ms: finiteMs(trace.timingsMs.vecPhase2F32Ms, "/trace/timingsMs/vecPhase2F32Ms"),
      graphArmMs: finiteMs(trace.timingsMs.graphArmMs, "/trace/timingsMs/graphArmMs"),
      fusionMs: finiteMs(trace.timingsMs.fusionMs, "/trace/timingsMs/fusionMs"),
      rerankMs: finiteMs(trace.timingsMs.rerankMs, "/trace/timingsMs/rerankMs"),
      snapshotWaitMs: finiteMs(trace.timingsMs.snapshotWaitMs, "/trace/timingsMs/snapshotWaitMs"),
      totalTxMs: finiteMs(trace.timingsMs.totalTxMs, "/trace/timingsMs/totalTxMs"),
    };
  }
  let graphFrontier: GraphFrontierStats | undefined;
  if (trace.graphFrontier !== undefined && trace.graphFrontier !== null) {
    if (typeof trace.graphFrontier !== "object") invalid("/trace/graphFrontier");
    if (typeof trace.graphFrontier.frontierNonempty !== "boolean") {
      invalid("/trace/graphFrontier/frontierNonempty");
    }
    if (typeof trace.graphFrontier.boundReached !== "boolean") {
      invalid("/trace/graphFrontier/boundReached");
    }
    graphFrontier = {
      seedsConsidered: u32(
        trace.graphFrontier.seedsConsidered,
        "/trace/graphFrontier/seedsConsidered",
      ),
      seedsResolved: u32(trace.graphFrontier.seedsResolved, "/trace/graphFrontier/seedsResolved"),
      frontierNonempty: trace.graphFrontier.frontierNonempty,
      graphCandidatesEmitted: u32(
        trace.graphFrontier.graphCandidatesEmitted,
        "/trace/graphFrontier/graphCandidatesEmitted",
      ),
      boundReached: trace.graphFrontier.boundReached,
    };
  }
  return {
    trace: {
      queryChars,
      k,
      rerankDepth,
      poolN,
      alpha: trace.alpha,
      useGraphArm: trace.useGraphArm,
      recency: trace.recency,
      embedderId: trace.embedderId,
      ceActive: trace.ceActive,
      vectorHits,
      textHits,
      graphHits,
      droppedEdgeHits,
      stopWordsSha256,
      ...(timingsMs !== undefined ? { timingsMs } : {}),
      ...(graphFrontier !== undefined ? { graphFrontier } : {}),
    },
    perHit,
    correlationId: value.correlationId,
  };
}

/**
 * 0.8.8 EXP-OBS (Slice 10) — opt-in retrieval explanation sidecar (mirror of the
 * Rust `Explanation`): a query-level `trace` + a per-hit breakdown. Returned when
 * ordinary or frozen retrieval explicitly requests explanation; `null` (default)
 * keeps the result byte-identical to the pre-0.8.8 shape.
 */
export interface Explanation {
  trace: QueryTrace;
  perHit: PerHitExplain[];
  correlationId?: string;
}

export interface SearchResult {
  /** Bounded grouping diagnostics, present only for grouped requests. */
  grouping?: GroupingDiagnostics;
  projectionCursor: number;
  softFallback: SoftFallback | null;
  results: SearchHit[];
  /**
   * Opt-in explanation sidecar; `null` unless the retrieval requests explanation.
   */
  explanation: Explanation | null;
  /** Requested arms that did not run; absent when no bounded cause is reported. */
  degradations?: ArmDegradation[];
  /**
   * EP-17 snippet sidecar: one {@link SnippetV1} per hit, in `results` order,
   * when the search asked for snippets; absent otherwise.
   */
  snippets?: SnippetV1[];
  /** Opt-in agent search hints sidecar when `hints: true`; absent otherwise. */
  hints?: Hint[];
  /** Actual CE receipt, present only when explicitly requested. */
  ceObservations?: CeObservations;
}

export async function freezeReadContext(nativeEngine: NativeEngine, context: ReadContextV1): Promise<FrozenReadContextV1> {
    validateReadContext(context);
    const nativeContext = {
      schemaVersion: context.schemaVersion,
      view: context.view,
      eligibility: toNativeFrozenEligibility(
        context.eligibility,
        "/eligibility/propertyPredicates",
      ),
    };
    const frozen = await intercept(() => nativeEngine.freezeReadContext(nativeContext));
    if (frozen.schemaVersion !== 1 || frozen.context.schemaVersion !== 1) {
      throw new FrozenReadError(
        "unsupported_schema_version at /schemaVersion",
        "unsupported_schema_version",
        "/schemaVersion",
      );
    }
    const propertyPredicates = decodeNativePropertyPredicates(
      frozen.context.eligibility.propertyPredicates,
    );
    return {
      schemaVersion: 1,
      effectiveValidAt: frozen.effectiveValidAt,
      context: {
        schemaVersion: 1,
        view: frozen.context.view,
        eligibility: {
          sourceType: frozen.context.eligibility.sourceType,
          kind: frozen.context.eligibility.kind,
          createdAfter: frozen.context.eligibility.createdAfter,
          status: frozen.context.eligibility.status,
          attributes: frozen.context.eligibility.attributes?.map(
            (pair) => [pair[0]!, pair[1]!] as [string, string],
          ),
          ...(propertyPredicates === undefined ? {} : { propertyPredicates }),
        },
      },
      token: frozen.token,
    };
  }

export async function searchFrozen(nativeEngine: NativeEngine, query: string, context: FrozenReadContextV1, options: FrozenSearchOptions = {}): Promise<SearchResult> {
    const nativeContext = nativeFrozenContext(context);
    const graphOrEdge =
      options !== null &&
      typeof options === "object" &&
      (options as { useGraphArm?: unknown }).useGraphArm === true;
    await intercept(() => nativeEngine.validateFrozenReadContext(nativeContext, graphOrEdge));
    validateFfiString(query);
    validateReadContext(context.context);
    assertKnownKeys(
      context,
      ["schemaVersion", "effectiveValidAt", "context", "token"],
      "FrozenReadContextV1",
    );
    assertKnownKeys(
      options,
      [
        "rerankDepth",
        "useGraphArm",
        "alpha",
        "poolN",
        "explain",
        "limit",
        "snippet",
        "graphSeed",
        "graphSeedK",
        "graphEdgeKinds",
        "graphEdgePredicates",
        "hints",
        "ceObservations",
        "ceWindows",
        "collapse",
        "queryVector",
      ],
      "FrozenSearchOptions",
    );
    if (options.rerankDepth !== undefined) {
      if (options.rerankDepth < 0) {
        throw new InvalidArgumentError(`rerankDepth must be >= 0; got ${options.rerankDepth}`);
      }
      if (!Number.isInteger(options.rerankDepth) || options.rerankDepth > 0xffffffff) {
        throw new RangeError(
          `rerankDepth must be an integer in 0..=4294967295; got ${options.rerankDepth}`,
        );
      }
    }
    if (options.useGraphArm !== undefined && typeof options.useGraphArm !== "boolean") {
      throw new TypeError(`useGraphArm must be a boolean, got ${typeof options.useGraphArm}`);
    }
    if (
      options.alpha !== undefined &&
      (typeof options.alpha !== "number" || !Number.isFinite(options.alpha))
    ) {
      throw new RangeError(`alpha must be a finite number, got ${options.alpha}`);
    }
    if (options.poolN !== undefined) {
      if (options.poolN < 0) {
        throw new InvalidArgumentError(`poolN must be >= 0; got ${options.poolN}`);
      }
      if (!Number.isInteger(options.poolN) || options.poolN > 0xffffffff) {
        throw new RangeError(`poolN must be an integer in 0..=4294967295; got ${options.poolN}`);
      }
    }
    if (options.explain !== undefined && typeof options.explain !== "boolean") {
      throw new TypeError(`explain must be a boolean, got ${typeof options.explain}`);
    }
    if (options.hints !== undefined && typeof options.hints !== "boolean") {
      throw new TypeError(`hints must be a boolean, got ${typeof options.hints}`);
    }
    const ceWindowsJson = validateCeOptions(options.ceObservations, options.ceWindows, options.rerankDepth ?? 0);
    validateRankedResultLimit("limit", options.limit);
    validateSnippetOptions(options.snippet);
    const graphOptions = validateAndEncodeGraphArmOptions({
      graphSeed: options.graphSeed,
      graphSeedK: options.graphSeedK,
      graphEdgeKinds: options.graphEdgeKinds,
      graphEdgePredicates: options.graphEdgePredicates,
    });
    const result = await intercept(() =>
      nativeEngine.searchFrozen(
        query,
        nativeContext,
        options.rerankDepth,
        options.useGraphArm,
        options.alpha,
        options.poolN,
        options.explain,
        options.limit,
        options.snippet,
        graphOptions,
        options.hints,
        options.ceObservations,
        ceWindowsJson,
        validateCollapse(options.collapse),
        validateQueryVector(options.queryVector),
      ),
    );
    return mapNativeSearchResult(result);
  }

export async function searchExpandFrozen(nativeEngine: NativeEngine, query: string, context: FrozenReadContextV1, depth: number, options: SearchExpandOptions = {}): Promise<SearchExpandResult> {
    const nativeContext = nativeFrozenContext(context);
    await intercept(() => nativeEngine.validateFrozenReadContext(nativeContext, true));
    validateFfiString(query);
    validateReadContext(context.context);
    assertKnownKeys(
      context,
      ["schemaVersion", "effectiveValidAt", "context", "token"],
      "FrozenReadContextV1",
    );
    assertKnownKeys(options, ["searchLimit", "collapse"], "SearchExpandOptions");
    if (!Number.isInteger(depth) || depth < 0 || depth > 3) {
      throw new InvalidArgumentError(
        `searchExpandFrozen depth must be an integer between 0 and 3; got ${depth}`,
      );
    }
    validateRankedResultLimit("searchLimit", options.searchLimit);
    const collapseJson = validateCollapse(options.collapse);
    const result = await intercept(() =>
      nativeEngine.searchExpandFrozen(query, nativeContext, depth, options.searchLimit, collapseJson),
    );
    return mapNativeSearchExpandFrozenResult(result);
  }

export async function search(nativeEngine: NativeEngine, query: string, filter?: SearchFilter | Filter, rerankDepth?: number, useGraphArm?: boolean, alpha?: number, poolN?: number, explain?: boolean, view?: SearchOptions): Promise<SearchResult> {
    validateFfiString(query);
    // 0.8.11 Slice 40 (#17) — accept the unified Filter on the hybrid search path;
    // lower to the SearchFilter sugar (typed-rejects a `json` term, D3).
    if (isUnifiedFilter(filter)) {
      filter = filterToSearchFilter(filter);
    }
    // G10 filter strings cross the FFI like `query` and must clear the same
    // AC-068a/AC-068b guard. napi-rs lossily replaces lone UTF-16 surrogates
    // with U+FFFD before the Rust-side guard runs (see validation.ts), so —
    // exactly like write/configure — the surrogate check must happen JS-side.
    // `createdAfter` is numeric (no string validation).
    if (filter !== undefined) {
      if (filter.sourceType !== undefined) validateFfiString(filter.sourceType);
      if (filter.kind !== undefined) validateFfiString(filter.kind);
      if (filter.status !== undefined) validateFfiString(filter.status);
      if (filter.attributes !== undefined) {
        for (const pair of filter.attributes) {
          if (!Array.isArray(pair) || pair.length !== 2) {
            throw new InvalidFilterError(
              "attribute predicates must be [name, canonicalText] pairs",
            );
          }
          validateFfiString(pair[0]);
          validateFfiString(pair[1]);
        }
      }
    }
    // 0.8.1 R1: rerankDepth validation (must be a non-negative integer <= u32::MAX).
    // FIX-5: changed TypeError → RangeError for non-integer (consistency with
    //   validateLimit and graph depth checks).
    // FIX-5: added u32::MAX upper-bound guard (napi_get_value_uint32 wraps mod 2^32).
    // FIX-7: removed `?? undefined` no-op (rerankDepth is already `number | undefined`).
    if (rerankDepth !== undefined) {
      if (!Number.isInteger(rerankDepth)) {
        throw new RangeError(`rerankDepth must be an integer, got ${typeof rerankDepth}`);
      }
      if (rerankDepth < 0) {
        throw new RangeError(`rerankDepth must be >= 0, got ${rerankDepth}`);
      }
      if (rerankDepth > 0xffffffff) {
        throw new RangeError(`rerankDepth must be <= 4294967295 (u32 max), got ${rerankDepth}`);
      }
    }
    // 0.8.1 R3 (Slice 30): useGraphArm validation.
    if (useGraphArm !== undefined && typeof useGraphArm !== "boolean") {
      throw new TypeError(`useGraphArm must be a boolean, got ${typeof useGraphArm}`);
    }
    // 0.8.5 (EXP-0): alpha is a finite number (clamped to [0,1] in the engine);
    // poolN is a non-negative integer <= u32::MAX (mirrors the rerankDepth guard).
    if (alpha !== undefined && (typeof alpha !== "number" || !Number.isFinite(alpha))) {
      throw new RangeError(`alpha must be a finite number, got ${alpha}`);
    }
    if (poolN !== undefined) {
      if (!Number.isInteger(poolN)) {
        throw new RangeError(`poolN must be an integer, got ${typeof poolN}`);
      }
      if (poolN < 0) {
        throw new RangeError(`poolN must be >= 0, got ${poolN}`);
      }
      if (poolN > 0xffffffff) {
        throw new RangeError(`poolN must be <= 4294967295 (u32 max), got ${poolN}`);
      }
    }
    // 0.8.8 EXP-OBS (Slice 10): explain validation (mirrors useGraphArm + the
    // Python `search` guard, cross-SDK parity).
    if (explain !== undefined && typeof explain !== "boolean") {
      throw new TypeError(`explain must be a boolean, got ${typeof explain}`);
    }
    const searchOptions = splitSearchOptions(view);
    const ceWindowsJson = validateCeOptions(searchOptions.ceObservations, searchOptions.ceWindows, rerankDepth ?? 0);
    const nativeFilter = toNativeSearchFilter(filter);
    const r = await intercept(() =>
      nativeEngine.search(
        query,
        nativeFilter,
        rerankDepth,
        useGraphArm,
        alpha,
        poolN,
        explain,
        searchOptions.view,
        searchOptions.limit,
        searchOptions.snippet,
        searchOptions.graphOptions,
        searchOptions.hints,
        searchOptions.ceObservations,
        ceWindowsJson,
        searchOptions.collapseJson,
        searchOptions.queryVectorJson,
      ),
    );
    return mapNativeSearchResult(r);
  }

export async function searchTextOnly(nativeEngine: NativeEngine, query: string, options?: TextSearchOptions): Promise<SearchResult> {
    validateFfiString(query);
    if (options !== undefined) {
      const raw = options as Record<string, unknown>;
      for (const forbidden of [
        "graphSeed",
        "graphSeedK",
        "graphEdgeKinds",
        "graphEdgePredicates",
        "hints",
        "ceObservations",
        "ceWindows",
        "queryVector",
      ]) {
        if (raw[forbidden] !== undefined) {
          throw new InvalidArgumentError(`searchTextOnly does not accept ${forbidden}`);
        }
      }
    }
    const { filter, ...view } = options ?? {};
    if (filter !== undefined) validateFfiTree(filter);
    const searchOptions = splitSearchOptions(view);
    const nativeFilter = toNativeSearchFilter(filter);
    const r = await intercept(() =>
      nativeEngine.searchTextOnly(query, searchOptions.view, searchOptions.limit, nativeFilter, searchOptions.snippet, searchOptions.collapseJson),
    );
    return mapNativeSearchResult(r);
  }

export async function searchProjectedText(nativeEngine: NativeEngine, query: string, name: string, filter?: SearchFilter, view?: BaseSearchOptions): Promise<SearchResult> {
    validateFfiString(query);
    validateFfiString(name);
    if (filter?.sourceType !== undefined) validateFfiString(filter.sourceType);
    if (filter?.kind !== undefined) validateFfiString(filter.kind);
    if (filter?.status !== undefined) validateFfiString(filter.status);
    if (filter?.attributes !== undefined) {
      for (const pair of filter.attributes) {
        if (!Array.isArray(pair) || pair.length !== 2) {
          throw new InvalidFilterError("attribute predicates must be [name, canonicalText] pairs");
        }
        validateFfiString(pair[0]);
        validateFfiString(pair[1]);
      }
    }
    if (view !== undefined && (view as Record<string, unknown>).queryVector !== undefined) {
      throw new InvalidArgumentError("searchProjectedText takes no queryVector option");
    }
    const searchOptions = splitSearchOptions(view);
    if (searchOptions.snippet !== undefined) {
      throw new InvalidArgumentError("searchProjectedText takes no snippet option");
    }
    if (searchOptions.graphOptions !== undefined) {
      throw new InvalidArgumentError("searchProjectedText takes no graph-arm seeding options");
    }
    if (searchOptions.hints !== undefined) {
      throw new InvalidArgumentError("searchProjectedText takes no hints option");
    }
    if (searchOptions.ceObservations !== undefined || searchOptions.ceWindows !== undefined) {
      throw new InvalidArgumentError("searchProjectedText takes no CE controls");
    }
    const nativeFilter = toNativeSearchFilter(filter);
    const r = await intercept(() =>
      nativeEngine.searchProjectedText(
        query,
        name,
        nativeFilter,
        searchOptions.view,
        searchOptions.limit,
        searchOptions.collapseJson,
      ),
    );
    return mapNativeSearchResult(r);
  }

/** Maps the native `searchExpandFrozen` result to the public shape. */
export function mapNativeSearchExpandFrozenResult(result: NativeSearchExpandResult): SearchExpandResult {
  return {
    searchHits: result.searchHits.map((hit) => ({
      id: { space: hit.id.space, value: hit.id.value },
      kind: hit.kind,
      body: hit.body,
      score: hit.score,
      branch:
        hit.branch === "vector" || hit.branch === "text_edge" || hit.branch === "graph_arm"
          ? hit.branch
          : "text",
      sourceId: hit.sourceId ?? null,
      ceScore: hit.ceScore ?? null,
      properties: decodeNativeProperties(hit.properties),
    })),
    expanded: result.expanded.map((e) => ({
      node: toNodeRecord(e.node),
      hopCount: e.hopCount,
    })),
    allLogicalIds: result.allLogicalIds,
    complete: result.complete,
    truncationReason: (result.truncationReason ?? null) as GraphTruncationReasonV1 | null,
    ...mapNativeDegradations(result.degradations),
  };
}
