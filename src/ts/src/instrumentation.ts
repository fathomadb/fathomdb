import type { NativeEngine, NativeEngineStatus } from "./binding.js";
import { intercept, interceptSync } from "./native-call.js";
import { validateFfiString } from "./validation.js";
import type { CounterSnapshot, MetricsSnapshot, SubscriberCallback } from "./open.js";
// Private instrumentation owner for the TypeScript SDK package root.

/**
 * 0.8.8 Slice 15 — validate a relevance-label id array before the native call
 * (mirrors the Python `_validate_id_list` guard for cross-SDK parity). Ids are
 * non-negative integers (the stable `SearchHit.id` identity carrier).
 */
export function validateIdArray(name: string, value: number[]): void {
  if (!Array.isArray(value)) {
    throw new TypeError(`${name} must be an array of non-negative integers`);
  }
  for (const item of value) {
    if (!Number.isInteger(item)) {
      throw new RangeError(`${name} must contain only integers, got ${typeof item}`);
    }
    if (item < 0) {
      throw new RangeError(`${name} must contain only non-negative integers, got ${item}`);
    }
  }
}

export async function enableTelemetry(nativeEngine: NativeEngine, sinkPath: string): Promise<void> {
    validateFfiString(sinkPath);
    await intercept(() => nativeEngine.enableTelemetry(sinkPath));
  }

export function lastTelemetryQueryId(nativeEngine: NativeEngine): string | null {
    return interceptSync(() => nativeEngine.lastTelemetryQueryId());
  }

export async function recordFeedback(nativeEngine: NativeEngine, queryId: string, relevantIds: number[], irrelevantIds: number[], labelSource: string): Promise<void> {
    validateFfiString(queryId);
    validateFfiString(labelSource);
    validateIdArray("relevantIds", relevantIds);
    validateIdArray("irrelevantIds", irrelevantIds);
    await intercept(() =>
      nativeEngine.recordFeedback(queryId, relevantIds, irrelevantIds, labelSource),
    );
  }

export function counters(nativeEngine: NativeEngine): CounterSnapshot {
    const snap = interceptSync(() => nativeEngine.counters());
    return {
      queries: snap.queries,
      writes: snap.writes,
      writeRows: snap.writeRows,
      adminOps: snap.adminOps,
      cacheHit: snap.cacheHit,
      cacheMiss: snap.cacheMiss,
      errorsByCode: { ...(snap.errorsByCode ?? {}) },
    };
  }

export async function status(nativeEngine: NativeEngine): Promise<NativeEngineStatus> {
    return intercept(() => nativeEngine.status());
  }

export async function metricsSnapshot(nativeEngine: NativeEngine): Promise<MetricsSnapshot> {
    const raw = await intercept(() => nativeEngine.metricsSnapshot());
    return {
      status: raw.status,
      counters: {
        queries: raw.counters.queries,
        writes: raw.counters.writes,
        writeRows: raw.counters.writeRows,
        adminOps: raw.counters.adminOps,
        cacheHit: raw.counters.cacheHit,
        cacheMiss: raw.counters.cacheMiss,
        errorsByCode: { ...(raw.counters.errorsByCode ?? {}) },
      },
      degradationsByReason: { ...(raw.degradationsByReason ?? {}) },
      softFallbackCount: raw.softFallbackCount,
      rerankFallbackCount: raw.rerankFallbackCount,
      frozenReadStateDriftedCount: raw.frozenReadStateDriftedCount,
      projectionLagRows: raw.projectionLagRows ?? null,
      projectionQueueDepth: raw.projectionQueueDepth,
      projectionCommitFailures: raw.projectionCommitFailures,
      embedDispatchQueueDepth: raw.embedDispatchQueueDepth,
      embedDispatchActive: raw.embedDispatchActive,
      overloadedRejections: raw.overloadedRejections,
      storageGaugesAvailable: raw.storageGaugesAvailable,
      dbBytes: raw.dbBytes ?? null,
      pageCount: raw.pageCount ?? null,
      freelistCount: raw.freelistCount ?? null,
      pageSize: raw.pageSize ?? null,
      fragmentationRatio: raw.fragmentationRatio ?? null,
      walCheckpointBusyCount: raw.walCheckpointBusyCount,
      incrementalVacuumPagesReclaimed: raw.incrementalVacuumPagesReclaimed,
      readerPoolBusyCount: raw.readerPoolBusyCount,
      droppedEvents: raw.droppedEvents,
      writeCommit: raw.writeCommit,
      writerLockWait: raw.writerLockWait,
      embedDispatchWait: raw.embedDispatchWait,
      readerPoolWait: raw.readerPoolWait,
      meanDevice: raw.meanDevice,
      clsDevice: raw.clsDevice,
      rerankerDevice: raw.rerankerDevice,
      modelsLoadedBitmap: raw.modelsLoadedBitmap,
      releaseModelsCalls: raw.releaseModelsCalls,
      releaseModelsBusyRejections: raw.releaseModelsBusyRejections,
      tegraPoolUsedBytes: raw.tegraPoolUsedBytes ?? null,
      tegraPoolReservedBytes: raw.tegraPoolReservedBytes ?? null,
      cudaPoolExhaustedCount: raw.cudaPoolExhaustedCount,
      cudaContextLostCount: raw.cudaContextLostCount,
      owedPhysicalErasuresCount: raw.owedPhysicalErasuresCount ?? null,
      erasureIncompleteByStage: { ...(raw.erasureIncompleteByStage ?? {}) },
      actuationIdempotentReplayCount: raw.actuationIdempotentReplayCount,
    };
  }

export function setProfiling(nativeEngine: NativeEngine, enabled: boolean): void {
    interceptSync(() => nativeEngine.setProfiling(enabled));
  }

export function setSlowThresholdMs(nativeEngine: NativeEngine, value: number): void {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw new RangeError("slowThresholdMs must be a nonnegative safe integer");
  }
  interceptSync(() => nativeEngine.setSlowThresholdMs(value));
}

export function attachSubscriber(nativeEngine: NativeEngine, callback: SubscriberCallback): void {
    interceptSync(() => nativeEngine.attachSubscriber(callback));
  }
