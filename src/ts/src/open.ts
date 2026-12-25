import type { NativeEngine } from "./binding.js";
import { interceptSync } from "./native-call.js";
// Private open owner for the TypeScript SDK package root.
import {
  type NativeCudaAllocatorReport,
  type NativeCudaDeviceInfo,
  type NativeCudaVisibleDevice,
  type NativeEffectiveEmbedDevice,
  type NativeEmbedderDeviceResolution,
  type NativeEmbedderEvent,
  type NativeGpuAllocationWitness,
  type NativeGpuAllocationMeasurement,
  type NativeOpenReport,
} from "./binding.js";

export interface MigrationStepReport {
  readonly stepId: number;
  readonly durationMs: number | null;
  readonly failed: boolean;
}

export interface EmbedderIdentity {
  readonly name: string;
  readonly revision: string;
  readonly dimension: number;
}

/**
 * EU-6 FIX-2 — discriminated-union shape for `OpenReport.embedderEvents`.
 *
 * Each variant interface carries a closed `kind` literal + the
 * variant-specific payload fields (non-optional). Callers pattern-match
 * with `if (event.kind === "...")` and tsc narrows the payload access
 * accordingly. See `dev/design/0.7.1-EU-6-FIX-2-design.md` §6.3.
 */
export interface DefaultEmbedderDownloadEvent {
  readonly kind: "DefaultEmbedderDownload";
  readonly file: string;
  readonly url: string;
  readonly bytes: number;
  readonly sha256: string;
  readonly cachePath: string;
  readonly durationMs: number;
}

export interface DefaultEmbedderCacheHitEvent {
  readonly kind: "DefaultEmbedderCacheHit";
  readonly file: string;
  readonly sha256: string;
  readonly cachePath: string;
}

export interface MeanVecPinnedEvent {
  readonly kind: "MeanVecPinned";
  readonly dim: number;
  readonly docCount: number;
}

/**
 * Forward-compat fallback for `kind` values not known to this build.
 * Part of the public `EmbedderEvent` union for soundness: a future or
 * replaced native extension may emit kinds this build does not know
 * about, and exposing them under a typed fallback member is more honest
 * than pretending the runtime is exhaustive at compile time. Because
 * `kind` here is the open type `string`, tsc cannot exclude this member
 * purely from a literal `event.kind === "..."` check on the bare union
 * — wrap such checks in {@link isKnownEmbedderEvent} first to recover
 * precise narrowing on the three known variants.
 */
export interface UnknownEmbedderEvent {
  readonly kind: string;
  readonly [field: string]: unknown;
}

export type EmbedderEvent =
  | DefaultEmbedderDownloadEvent
  | DefaultEmbedderCacheHitEvent
  | MeanVecPinnedEvent
  | UnknownEmbedderEvent;

/**
 * Type guard that narrows an {@link EmbedderEvent} to the three known
 * variants, excluding {@link UnknownEmbedderEvent}. Use as a gate before
 * discriminating on `event.kind`:
 *
 * ```ts
 * if (isKnownEmbedderEvent(event)) {
 *   if (event.kind === "DefaultEmbedderDownload") {
 *     const bytes: number = event.bytes; // narrowed precisely
 *   }
 * }
 * ```
 *
 * Without this guard, the open `kind: string` on `UnknownEmbedderEvent`
 * prevents tsc from removing it from the union on a literal-equality
 * check, so payload field access widens to `unknown`.
 */
export function isKnownEmbedderEvent(
  event: EmbedderEvent,
): event is DefaultEmbedderDownloadEvent | DefaultEmbedderCacheHitEvent | MeanVecPinnedEvent {
  return (
    event.kind === "DefaultEmbedderDownload" ||
    event.kind === "DefaultEmbedderCacheHit" ||
    event.kind === "MeanVecPinned"
  );
}

/**
 * @internal — maps the wide napi-rs `NativeEmbedderEvent` into the
 * narrow discriminated `EmbedderEvent` union at the binding → SDK
 * seam. The non-null assertions are sound under the Rust emitter
 * invariant codified by AC-FIX2-6's runtime shape consistency test:
 * for each known `kind`, the emitter populates exactly the variant-
 * appropriate fields. Unknown `kind` values pass through as
 * `UnknownEmbedderEvent` so a forward-compatible variant addition
 * remains a strict refinement, not a breaking change.
 */
export function mapEmbedderEvent(n: NativeEmbedderEvent): EmbedderEvent {
  switch (n.kind) {
    case "DefaultEmbedderDownload":
      return {
        kind: "DefaultEmbedderDownload",
        file: n.file!,
        url: n.url!,
        bytes: n.bytes!,
        sha256: n.sha256!,
        cachePath: n.cachePath!,
        durationMs: n.durationMs!,
      };
    case "DefaultEmbedderCacheHit":
      return {
        kind: "DefaultEmbedderCacheHit",
        file: n.file!,
        sha256: n.sha256!,
        cachePath: n.cachePath!,
      };
    case "MeanVecPinned":
      return {
        kind: "MeanVecPinned",
        dim: n.dim!,
        docCount: n.docCount!,
      };
    default: {
      // Forward-compat: surface unknown kinds verbatim, dropping any
      // nullish wide-shape fields so the resulting object has only the
      // keys the emitter actually populated. `UnknownEmbedderEvent` is
      // part of the declared `EmbedderEvent` union, so no cast through
      // `unknown` is required — callers recover precise narrowing on
      // the known variants via `isKnownEmbedderEvent`.
      const out: Record<string, unknown> = { kind: n.kind };
      for (const [k, v] of Object.entries(n)) {
        if (k !== "kind" && v !== null && v !== undefined) out[k] = v;
      }
      return out as UnknownEmbedderEvent;
    }
  }
}

export interface OpenReport {
  readonly schemaVersionBefore: number;
  readonly schemaVersionAfter: number;
  readonly migrationSteps: ReadonlyArray<MigrationStepReport>;
  readonly embedderWarmupMs: number;
  readonly queryBackend: string;
  readonly defaultEmbedder: EmbedderIdentity;
  /** EU-5b — wall-time ms the loader spent fetching default-embedder
   *  weights, or `null` on full cache hit / caller-supplied embedder. */
  readonly embedderDownloadMs: number | null;
  /** EU-5b — structured loader events (downloads, cache hits,
   *  mean-vec pin). */
  readonly embedderEvents: ReadonlyArray<EmbedderEvent>;
  /** EU-5b — static identity capability (mean-centering required for
   *  bge-small). */
  readonly embedderMeanCenteringRequired: boolean;
  /** EU-5a2 — dynamic workspace state (`mean_vec IS NOT NULL` after the
   *  256-doc threshold crossing). */
  readonly embedderMeanVecPinned: boolean;
  /** Strict CPU/CUDA selection used to construct the embedder, or `null` when
   *  no embedder was configured. */
  readonly embedderDeviceResolution: DeviceResolution | null;
  /** Independent cross-encoder CPU/CUDA selection. It never attests SQLite or
   * embedding work and is `null` when this artifact lacks the reranker. */
  readonly rerankerDeviceResolution: DeviceResolution | null;
  /** 0.8.23 Slice 80.6 (D-80.6-6, AC80-6) — the in-process GPU allocation
   *  witness measured during this open, or `null` when none was measured.
   *
   *  `null` means **no witness was taken**, never "a witness measured
   *  nothing": a zero, negative, or below-floor allocation delta is a typed
   *  failure inside the witness and fails the open, so a zero-valued record is
   *  not reachable here. */
  readonly embedderGpuAllocationWitness: GpuAllocationWitness | null;
  /**
   * SHA-256 (lowercase hex) of the engine's effective query stop words, so a
   * receipt can record it without running a query.
   */
  readonly stopWordsSha256: string;
  /** True when this binary was compiled with the `default-reranker` feature. */
  readonly rerankerCompiled: boolean;
  /** True when this binary was compiled with CUDA support (`embed-cuda` or `rerank-cuda`). */
  readonly cudaCompiled: boolean;
  /** True when local reranking is ready at open time without network I/O or GPU allocation. */
  readonly rerankAvailable: boolean;
}

/** Discrete-device raw control for the global-free witness. */
export interface GpuGlobalFreeMeasurement {
  readonly kind: "global_free";
  readonly controlAllocationRequestBytes: number;
  readonly controlBlockCount: number;
  readonly controlFreeBeforeBytes: number;
  readonly controlFreeAfterBytes: number;
  readonly controlDeltaBytes: number;
  readonly soleGpuConsumerPrecondition: string;
}

/** Integrated-device live USED proof from its actual private pool. */
export interface GpuPrivatePoolUsedMeasurement {
  readonly kind: "private_pool_used";
  /** Checked uint64 context identity, kept as lossless decimal text. */
  readonly contextId: string;
  readonly poolIdentity: string;
  readonly usedBeforeBytes: number;
  readonly usedAfterBytes: number;
  readonly deltaBytes: number;
  readonly controlRequestBytes: number;
  readonly controlBeforeBytes: number;
  readonly controlLiveBytes: number;
  readonly controlReleasedBytes: number;
  readonly poolExclusivityPrecondition: string;
}

/** Exactly one current method-specific allocation proof. */
export type GpuAllocationMeasurement = GpuGlobalFreeMeasurement | GpuPrivatePoolUsedMeasurement;

/** Current in-process witness; global values remain diagnostic on private pools. */
export interface GpuAllocationWitness {
  readonly schema: string;
  readonly processId: number;
  readonly deviceIntegrated: boolean;
  readonly deviceOrdinalRequested: number;
  readonly deviceOrdinalActual: number;
  readonly deviceUuid: string;
  readonly deviceName: string;
  readonly computeCapability: string;
  readonly freeBeforeBytes: number;
  readonly freeAfterBytes: number;
  readonly totalBytes: number;
  readonly deltaBytes: number;
  readonly deltaFloorBytes: number;
  readonly embeddedVectorDim: number;
  readonly measurement: GpuAllocationMeasurement;
}

/** Where a GPU pool setting in force came from. */
export type CudaPoolSettingSource = "sdk" | "env" | "default";

/**
 * The CUDA allocator decision behind one device. Each string is the stable
 * core name: `path` is `private`, `default_pool` or `synchronous` (`null`
 * when unknown); `poolMaxSizeBytes` and `releaseThreshold` are `null` unless
 * the path is private. `poolMode` is the pool mode in force (`null` for a
 * malformed `FATHOMDB_POOL_MODE`), and each `*Source` says whether a setting
 * came from an open (`sdk`), its environment variable (`env`) or the default.
 */
export interface CudaAllocatorReport {
  readonly path: string | null;
  readonly reason: string;
  readonly poolMaxSizeBytes: number | null;
  readonly releaseThreshold: "0" | "max" | null;
  readonly moduleLoadInit: string;
  readonly poolMode: "auto" | "on" | "off" | null;
  readonly poolModeSource: CudaPoolSettingSource | null;
  readonly poolMaxSizeSource: CudaPoolSettingSource | null;
  readonly poolReleaseThresholdSource: CudaPoolSettingSource | null;
}

function mapPoolSettingSource(source: string | null | undefined): CudaPoolSettingSource | null {
  const value = source ?? null;
  if (value !== null && value !== "sdk" && value !== "env" && value !== "default") {
    throw new Error(`invalid native CUDA pool setting source: ${value}`);
  }
  return value;
}

/**
 * One CUDA library the process loaded for a CUDA device (0.8.28 Slice 31).
 * `library` is `driver`, `cublas`, `curand`, `cublasLt` or `nvrtc`; `path`
 * is the canonical file and `builtMajor` the CUDA major it was checked
 * against.
 */
export interface CudaLibraryReport {
  readonly library: string;
  readonly openedAs: string;
  readonly path: string | null;
  readonly version: string | null;
  readonly builtMajor: number;
}

/**
 * Safe CUDA provider facts associated with an effective CUDA selection.
 * `cudaAllocator` is `null` off aarch64 Linux CUDA builds; `cudaLibraries`
 * lists the CUDA libraries the probe checked and loaded.
 */
export interface CudaDeviceInfo {
  readonly ordinal: number;
  readonly uuid: string | null;
  readonly name: string | null;
  readonly driverVersion: string | null;
  readonly computeCapability: string | null;
  readonly cudaToolkitVersion: string | null;
  readonly cudaAllocator: CudaAllocatorReport | null;
  readonly cudaLibraries: readonly CudaLibraryReport[];
}

/** One CUDA device visible to the process after `CUDA_VISIBLE_DEVICES`. */
export interface CudaVisibleDevice {
  readonly visibleOrdinal: number;
  readonly uuid: string;
  readonly name: string;
  readonly computeCapability: string | null;
}

/** The CPU or CUDA backend selected for one embedder device policy. */
export type EffectiveEmbedDevice =
  | { readonly kind: "cpu"; readonly cudaDevice: null }
  | { readonly kind: "cuda"; readonly cudaDevice: CudaDeviceInfo };

/**
 * Strict CPU/CUDA policy outcome captured when an embedder was constructed.
 * `requestedPolicy` is exactly `auto`, `cpu`, or `cuda:N`; `reason` explains
 * an automatic CPU fallback and is `null` for an explicitly selected device.
 */
export interface DeviceResolution {
  readonly requestedPolicy: string;
  readonly cudaCompiled: boolean;
  readonly effectiveDevice: EffectiveEmbedDevice;
  readonly visibleCudaDevices: readonly CudaVisibleDevice[];
  readonly selectedCudaUuid: string | null;
  readonly reason: string | null;
}

function mapPoolMode(mode: string | null | undefined): "auto" | "on" | "off" | null {
  const value = mode ?? null;
  if (value !== null && value !== "auto" && value !== "on" && value !== "off") {
    throw new Error(`invalid native CUDA pool mode: ${value}`);
  }
  return value;
}

export function mapCudaAllocatorReport(report: NativeCudaAllocatorReport): CudaAllocatorReport {
  const threshold = report.releaseThreshold ?? null;
  if (threshold !== null && threshold !== "0" && threshold !== "max") {
    throw new Error(`invalid native CUDA release threshold: ${threshold}`);
  }
  return {
    path: report.path ?? null,
    reason: report.reason,
    poolMaxSizeBytes: report.poolMaxSizeBytes ?? null,
    releaseThreshold: threshold,
    moduleLoadInit: report.moduleLoadInit,
    poolMode: mapPoolMode(report.poolMode),
    poolModeSource: mapPoolSettingSource(report.poolModeSource),
    poolMaxSizeSource: mapPoolSettingSource(report.poolMaxSizeSource),
    poolReleaseThresholdSource: mapPoolSettingSource(report.poolReleaseThresholdSource),
  };
}

export function mapCudaDeviceInfo(info: NativeCudaDeviceInfo): CudaDeviceInfo {
  return {
    ordinal: info.ordinal,
    uuid: info.uuid ?? null,
    name: info.name ?? null,
    driverVersion: info.driverVersion ?? null,
    computeCapability: info.computeCapability ?? null,
    cudaToolkitVersion: info.cudaToolkitVersion ?? null,
    cudaAllocator: info.cudaAllocator ? mapCudaAllocatorReport(info.cudaAllocator) : null,
    cudaLibraries: (info.cudaLibraries ?? []).map((report) => ({
      library: report.library,
      openedAs: report.openedAs,
      path: report.path ?? null,
      version: report.version ?? null,
      builtMajor: report.builtMajor,
    })),
  };
}

export function mapCudaVisibleDevice(device: NativeCudaVisibleDevice): CudaVisibleDevice {
  return {
    visibleOrdinal: device.visibleOrdinal,
    uuid: device.uuid,
    name: device.name,
    computeCapability: device.computeCapability ?? null,
  };
}

export function mapEffectiveEmbedDevice(device: NativeEffectiveEmbedDevice): EffectiveEmbedDevice {
  if (device.kind === "cpu") return { kind: "cpu", cudaDevice: null };
  if (device.kind === "cuda" && device.cudaDevice) {
    return { kind: "cuda", cudaDevice: mapCudaDeviceInfo(device.cudaDevice) };
  }
  throw new Error(`invalid native embedder effective device: ${device.kind}`);
}

export function mapDeviceResolution(resolution: NativeEmbedderDeviceResolution): DeviceResolution {
  return {
    requestedPolicy: resolution.requestedPolicy,
    cudaCompiled: resolution.cudaCompiled,
    effectiveDevice: mapEffectiveEmbedDevice(resolution.effectiveDevice),
    visibleCudaDevices: resolution.visibleCudaDevices.map(mapCudaVisibleDevice),
    selectedCudaUuid: resolution.selectedCudaUuid ?? null,
    reason: resolution.reason ?? null,
  };
}

function mapGpuAllocationMeasurement(measurement: NativeGpuAllocationMeasurement): GpuAllocationMeasurement {
  switch (measurement.kind) {
    case "global_free":
      return {
        kind: "global_free",
        controlAllocationRequestBytes: measurement.controlAllocationRequestBytes,
        controlBlockCount: measurement.controlBlockCount,
        controlFreeBeforeBytes: measurement.controlFreeBeforeBytes,
        controlFreeAfterBytes: measurement.controlFreeAfterBytes,
        controlDeltaBytes: measurement.controlDeltaBytes,
        soleGpuConsumerPrecondition: measurement.soleGpuConsumerPrecondition,
      };
    case "private_pool_used":
      return {
        kind: "private_pool_used",
        contextId: measurement.contextId,
        poolIdentity: measurement.poolIdentity,
        usedBeforeBytes: measurement.usedBeforeBytes,
        usedAfterBytes: measurement.usedAfterBytes,
        deltaBytes: measurement.deltaBytes,
        controlRequestBytes: measurement.controlRequestBytes,
        controlBeforeBytes: measurement.controlBeforeBytes,
        controlLiveBytes: measurement.controlLiveBytes,
        controlReleasedBytes: measurement.controlReleasedBytes,
        poolExclusivityPrecondition: measurement.poolExclusivityPrecondition,
      };
  }
  throw new Error("invalid native GPU allocation measurement kind");
}

/** Map the current witness without losing its tagged observations or identity. */
export function mapGpuAllocationWitness(witness: NativeGpuAllocationWitness): GpuAllocationWitness {
  return {
    schema: witness.schema,
    processId: witness.processId,
    deviceIntegrated: witness.deviceIntegrated,
    deviceOrdinalRequested: witness.deviceOrdinalRequested,
    deviceOrdinalActual: witness.deviceOrdinalActual,
    deviceUuid: witness.deviceUuid,
    deviceName: witness.deviceName,
    computeCapability: witness.computeCapability,
    freeBeforeBytes: witness.freeBeforeBytes,
    freeAfterBytes: witness.freeAfterBytes,
    totalBytes: witness.totalBytes,
    deltaBytes: witness.deltaBytes,
    deltaFloorBytes: witness.deltaFloorBytes,
    embeddedVectorDim: witness.embeddedVectorDim,
    measurement: mapGpuAllocationMeasurement(witness.measurement),
  };
}

function requireOpenReportBoolean(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") {
    throw new TypeError(`OpenReport.${field} must be a boolean, got ${typeof value}`);
  }
  return value;
}

/**
 * @internal Map the native open-time snapshot into the public SDK shape.
 * Kept separate so the binding contract is testable without a CUDA host.
 */
export function mapOpenReport(r: NativeOpenReport): OpenReport {
  return {
    schemaVersionBefore: r.schemaVersionBefore,
    schemaVersionAfter: r.schemaVersionAfter,
    migrationSteps: r.migrationSteps,
    embedderWarmupMs: r.embedderWarmupMs,
    queryBackend: r.queryBackend,
    defaultEmbedder: r.defaultEmbedder,
    embedderDownloadMs: r.embedderDownloadMs,
    embedderEvents: r.embedderEvents.map(mapEmbedderEvent),
    embedderMeanCenteringRequired: r.embedderMeanCenteringRequired,
    embedderMeanVecPinned: r.embedderMeanVecPinned,
    embedderDeviceResolution: r.embedderDeviceResolution
      ? mapDeviceResolution(r.embedderDeviceResolution)
      : null,
    rerankerDeviceResolution: r.rerankerDeviceResolution
      ? mapDeviceResolution(r.rerankerDeviceResolution)
      : null,
    embedderGpuAllocationWitness: r.embedderGpuAllocationWitness
      ? mapGpuAllocationWitness(r.embedderGpuAllocationWitness)
      : null,
    stopWordsSha256: r.stopWordsSha256 ?? "",
    rerankerCompiled: requireOpenReportBoolean(r.rerankerCompiled, "rerankerCompiled"),
    cudaCompiled: requireOpenReportBoolean(r.cudaCompiled, "cudaCompiled"),
    rerankAvailable: requireOpenReportBoolean(r.rerankAvailable, "rerankAvailable"),
  };
}

export interface CounterSnapshot {
  queries: number;
  writes: number;
  writeRows: number;
  adminOps: number;
  cacheHit: number;
  cacheMiss: number;
  errorsByCode: Record<string, number>;
}

export interface HistogramSnapshot {
  readonly count: number;
  readonly sumUs: number;
  readonly maxUs: number;
  readonly buckets: readonly number[];
}

const LATENCY_HISTOGRAM_BUCKETS = 24;
const HISTOGRAM_OVERFLOW_FLOOR_US = 134_217_728; // 32 * 2^22

/**
 * Return the exclusive upper bound in microseconds for quantile `p` (`0.0..=1.0`),
 * matching Rust `HistogramSnapshot::percentile_upper_us`. Returns `null` when
 * `snapshot.count` is not a positive integer, `snapshot.maxUs` is not a
 * non-negative integer, `snapshot.buckets` is not a 24-element array of
 * non-negative integers, or `p` is non-finite or outside `0.0..=1.0`. For the
 * overflow bucket (`23`), returns `Math.max(snapshot.maxUs, 134_217_728)`.
 */
export function histogramPercentileUpperUs(
  snapshot: HistogramSnapshot,
  p: number,
): number | null {
  if (
    !Number.isInteger(snapshot.count) ||
    snapshot.count <= 0 ||
    !Number.isInteger(snapshot.maxUs) ||
    snapshot.maxUs < 0 ||
    !Array.isArray(snapshot.buckets) ||
    snapshot.buckets.length !== LATENCY_HISTOGRAM_BUCKETS ||
    !Number.isFinite(p) ||
    p < 0 ||
    p > 1
  ) {
    return null;
  }
  for (let idx = 0; idx < LATENCY_HISTOGRAM_BUCKETS; idx += 1) {
    const b = snapshot.buckets[idx];
    if (typeof b !== "number" || !Number.isInteger(b) || b < 0) {
      return null;
    }
  }
  const target =
    p <= 0 ? 1 : Math.min(Math.max(Math.ceil(p * snapshot.count), 1), snapshot.count);
  let cumulative = 0;
  for (let idx = 0; idx < LATENCY_HISTOGRAM_BUCKETS; idx += 1) {
    cumulative += snapshot.buckets[idx] ?? 0;
    if (cumulative >= target) {
      return idx === LATENCY_HISTOGRAM_BUCKETS - 1
        ? Math.max(snapshot.maxUs, HISTOGRAM_OVERFLOW_FLOOR_US)
        : 32 * 2 ** idx;
    }
  }
  return snapshot.maxUs;
}

export interface MetricsSnapshot {
  readonly status: import("./binding.js").NativeEngineStatus;
  readonly counters: CounterSnapshot;
  readonly degradationsByReason: Record<string, number>;
  readonly softFallbackCount: number;
  readonly rerankFallbackCount: number;
  readonly frozenReadStateDriftedCount: number;
  readonly projectionLagRows: number | null;
  readonly projectionQueueDepth: number;
  readonly projectionCommitFailures: number;
  readonly embedDispatchQueueDepth: number;
  readonly embedDispatchActive: number;
  readonly overloadedRejections: number;
  readonly storageGaugesAvailable: boolean;
  readonly dbBytes: number | null;
  readonly pageCount: number | null;
  readonly freelistCount: number | null;
  readonly pageSize: number | null;
  readonly fragmentationRatio: number | null;
  readonly walCheckpointBusyCount: number;
  readonly incrementalVacuumPagesReclaimed: number;
  readonly readerPoolBusyCount: number;
  readonly droppedEvents: number;
  readonly writeCommit: HistogramSnapshot;
  readonly writerLockWait: HistogramSnapshot;
  readonly embedDispatchWait: HistogramSnapshot;
  readonly readerPoolWait: HistogramSnapshot;
  readonly meanDevice: string;
  readonly clsDevice: string;
  readonly rerankerDevice: string;
  readonly modelsLoadedBitmap: number;
  readonly releaseModelsCalls: number;
  readonly releaseModelsBusyRejections: number;
  readonly tegraPoolUsedBytes: number | null;
  readonly tegraPoolReservedBytes: number | null;
  readonly cudaPoolExhaustedCount: number;
  readonly cudaContextLostCount: number;
  readonly owedPhysicalErasuresCount: number | null;
  readonly erasureIncompleteByStage: Record<string, number>;
  readonly actuationIdempotentReplayCount: number;
}

export type SubscriberEvent =
  | {
      kind: "event";
      phase: "started" | "slow" | "heartbeat" | "finished" | "failed";
      source: "engine" | "sqlite_internal";
      category: "writer" | "search" | "admin" | "error" | "corruption" | "recovery" | "io";
      code?: string;
      droppedRecordsTotal: string;
    }
  | {
      kind: "profile";
      wallClockMs: string;
      stepCount: string;
      cacheDelta: string;
      droppedRecordsTotal: string;
    }
  | {
      kind: "slowStatement";
      statement: string;
      wallClockMs: string;
      droppedRecordsTotal: string;
    }
  | {
      kind: "stressFailure";
      threadGroupId: string;
      opKind: string;
      lastErrorChain: string[];
      projectionState: string;
      droppedRecordsTotal: string;
    };

export type SubscriberCallback = (event: SubscriberEvent) => void;

export function openReport(nativeEngine: NativeEngine): OpenReport {
    return interceptSync(() => mapOpenReport(nativeEngine.openReport()));
  }
