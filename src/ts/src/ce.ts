import { InvalidArgumentError } from "./errors.js";

/** Bounded sampled-window CE: 1–4 windows and 1–160 whole-query pairs. */
export interface CeWindowOptions {
  maxWindows: number;
  maxTotalPairs: number;
}

/** Actual scorer outcome; absence of inference never becomes a measured zero. */
export type CeScoreStatus = "measured" | "failed_fallback" | "model_unavailable" | "disabled" | "out_of_pool";
/** Independently declared seed and final scoring populations. */
export type CePhase = "graph_seed" | "final";
/** Half-open original UTF-8 bytes and SHA-256 of the exact scored body. */
export interface CeWinnerSpan { startByte: number; endByte: number; bodySha256: string }
/** Inference status aligned with one returned result position. */
export interface CeHitObservation {
  resultIndex: number;
  recordId: string;
  /** Store/snapshot-local version locator, not global artifact provenance. */
  recordVersion: string;
  entityClass: string;
  rawLogit: number | null;
  ceScore: number | null;
  status: CeScoreStatus;
  winnerSpan: CeWinnerSpan | null;
}
/** Full admitted phase population, including candidates lost at result limit. */
export interface CePoolSummary {
  phase: CePhase;
  population: number;
  attempted: number;
  measured: number;
  failed: number;
  unscored: number;
  cacheHits: number;
  rawMin: number | null;
  rawMax: number | null;
  rawMean: number | null;
  complete: boolean;
}
/** Opt-in CE receipt. Scorer API calls do not count provider model forwards. */
export interface CeObservations {
  schemaVersion: number;
  policyId: string;
  rerankEnabled: boolean;
  perHit: CeHitObservation[];
  pools: CePoolSummary[];
  uniquePairsAttempted: number;
  scorerBatchCalls: number;
  scorerPairCalls: number;
  reservedPairs: number;
  complete: boolean;
}

/** Validate closed bounds/depth and encode the private native bridge; throws on invalid controls. */
export function validateCeOptions(observations: boolean | undefined, windows: CeWindowOptions | undefined, depth: number): string | undefined {
  if (observations !== undefined && typeof observations !== "boolean") throw new TypeError("ceObservations must be a boolean");
  if (windows === undefined) return undefined;
  if (windows === null || typeof windows !== "object" || Array.isArray(windows)) throw new TypeError("ceWindows must be an options object");
  if (Object.keys(windows).some((key) => key !== "maxWindows" && key !== "maxTotalPairs")) throw new InvalidArgumentError("unknown CE window option");
  for (const [name, value, upper] of [["maxWindows", windows.maxWindows, 4], ["maxTotalPairs", windows.maxTotalPairs, 160]] as const) {
    if (!Number.isInteger(value) || value < 1 || value > upper) throw new InvalidArgumentError(`${name} must be an integer in 1..=${upper}`);
  }
  if (depth < 1) throw new InvalidArgumentError("ceWindows requires positive rerankDepth");
  return JSON.stringify({ max_windows: windows.maxWindows, max_total_pairs: windows.maxTotalPairs });
}

interface NativeReceipt {
  schema_version: number; policy_id: string; rerank_enabled: boolean;
  per_hit: { result_index: number; record_id: string; record_version: string; entity_class: string; raw_logit: number | null; ce_score: number | null; status: CeScoreStatus; winner_span: { start_byte: number; end_byte: number; body_sha256: string } | null }[];
  pools: { phase: CePhase; population: number; attempted: number; measured: number; failed: number; unscored: number; cache_hits: number; raw_min: number | null; raw_max: number | null; raw_mean: number | null; complete: boolean }[];
  unique_pairs_attempted: number; scorer_batch_calls: number; scorer_pair_calls: number; reserved_pairs: number; complete: boolean;
}

/** Decode an engine-produced receipt, preserving null scores and ordered populations. */
export function mapNativeCeObservations(encoded: string | null | undefined): { ceObservations?: CeObservations } {
  if (encoded == null) return {};
  const value = JSON.parse(encoded) as NativeReceipt;
  return { ceObservations: {
    schemaVersion: value.schema_version, policyId: value.policy_id, rerankEnabled: value.rerank_enabled,
    perHit: value.per_hit.map((hit) => ({ resultIndex: hit.result_index, recordId: hit.record_id, recordVersion: hit.record_version, entityClass: hit.entity_class, rawLogit: hit.raw_logit, ceScore: hit.ce_score, status: hit.status, winnerSpan: hit.winner_span === null ? null : { startByte: hit.winner_span.start_byte, endByte: hit.winner_span.end_byte, bodySha256: hit.winner_span.body_sha256 } })),
    pools: value.pools.map((pool) => ({ phase: pool.phase, population: pool.population, attempted: pool.attempted, measured: pool.measured, failed: pool.failed, unscored: pool.unscored, cacheHits: pool.cache_hits, rawMin: pool.raw_min, rawMax: pool.raw_max, rawMean: pool.raw_mean, complete: pool.complete })),
    uniquePairsAttempted: value.unique_pairs_attempted, scorerBatchCalls: value.scorer_batch_calls, scorerPairCalls: value.scorer_pair_calls, reservedPairs: value.reserved_pairs, complete: value.complete,
  } };
}
