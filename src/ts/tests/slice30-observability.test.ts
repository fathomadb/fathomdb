// Slice 30 (`ADR-0.8.39 #110`) — TypeScript SDK observability, error ergonomics,
// `Symbol.asyncDispose`, optional `drain(timeoutMs?)`, and synchronous subscriber re-entry refusal.

import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

import {
  ActuationError,
  ClosingError,
  ConsolidatorError,
  CorruptionError,
  CudaContextLostError,
  CudaPoolExhaustedError,
  CudaPrivateBuildRefusedError,
  DatabaseLockedError,
  DatabaseNotFoundError,
  DependencyClosureError,
  DependencyError,
  DependencyTraceError,
  EmbedDevicePolicyError,
  EmbedderDimensionMismatchError,
  EmbedderError,
  EmbedderIdentityMismatchError,
  EmbedderNotConfiguredError,
  EmbedderRequiredError,
  Engine,
  ErasureIncompleteError,
  EvidenceError,
  ExtractorError,
  FathomDbError,
  FrozenReadError,
  GraphExpansionError,
  IllegalTransitionError,
  IncompatibleSchemaVersionError,
  InvalidArgumentError,
  InvalidFilterError,
  KindNotVectorIndexedError,
  MaintenanceError,
  MigrationError,
  NotLifecycleAddressableError,
  OpStoreError,
  OverloadedError,
  PageError,
  ProjectionDestructiveError,
  ProjectionError,
  ProjectionGenerationError,
  ProvenanceError,
  ReadOnlyError,
  RerankerDevicePolicyError,
  RuntimeConfigurationError,
  read,
  SchedulerError,
  SchemaValidationError,
  ScopePolicy,
  ScopeViolationError,
  StorageError,
  VectorEquivalenceMismatchError,
  VectorError,
  VectorVerificationError,
  WriteValidationError,
  histogramPercentileUpperUs,
  type ErrorCategory,
  type HistogramSnapshot,
} from "../src/index.js";
import { freshDbPath } from "./helpers.js";

test("Engine drain(timeoutMs?) defaults omitted/undefined to 0 and rejects null/negative/non-integer", async () => {
  await using engine = await Engine.open(freshDbPath());
  await engine.drain();
  await engine.drain(undefined);
  await engine.drain(0);
  await engine.drain(100);
  await assert.rejects(() => engine.drain(null as unknown as number), TypeError);
  await assert.rejects(() => engine.drain("5" as unknown as number), TypeError);
  await assert.rejects(() => engine.drain(-1), RangeError);
  await assert.rejects(() => engine.drain(1.5), RangeError);
  await assert.rejects(() => engine.drain(0x1_0000_0000), RangeError);
});

test("Engine Symbol.asyncDispose closes cleanly and leaks zero FDs/threads across 100 iterations on Linux", async () => {
  if (process.platform !== "linux") {
    await using engine = await Engine.open(freshDbPath());
    await engine.write([{ kind: "note", body: "dispose", sourceId: "src:d", logicalId: "l:d" }]);
    return;
  }
  const fdCount = () => readdirSync("/proc/self/fd").length;
  const fathomdbThreadCount = () =>
    readdirSync("/proc/self/task").filter((tid) => {
      try {
        return readFileSync(`/proc/self/task/${tid}/comm`, "utf8").startsWith("fathomdb-");
      } catch {
        return false;
      }
    }).length;

  // Warm up Node libuv + NAPI Tokio thread pools with the full open/write/search/dispose path.
  for (let w = 0; w < 3; w++) {
    await using warm = await Engine.open(freshDbPath());
    await warm.write([{ kind: "note", body: `warm ${w}`, sourceId: "src:w", logicalId: `l:w${w}` }]);
    await warm.search(`warm ${w}`);
    assert.ok(fathomdbThreadCount() > 0, "open engine must spawn fathomdb-* worker threads");
  }
  assert.equal(fathomdbThreadCount(), 0, "warmup dispose must join all fathomdb-* threads");

  const fdsBefore = fdCount();
  for (let i = 0; i < 100; i++) {
    await using engine = await Engine.open(freshDbPath());
    await engine.write([
      { kind: "note", body: `iter ${i}`, sourceId: `src:${i}`, logicalId: `l:${i}` },
    ]);
    await engine.search(`iter ${i}`);
  }
  const fdsAfter = fdCount();
  assert.ok(fdsAfter - fdsBefore <= 0, `FD leak: before=${fdsBefore}, after=${fdsAfter}`);
  assert.equal(
    fathomdbThreadCount(),
    0,
    "all fathomdb-* engine threads must be joined after 100 asyncDispose iterations",
  );
});

test("metricsSnapshot, counters.errorsByCode, D01 redaction, QueryTrace timings/frontier, and zero-echo WriteValidationError", async () => {
  const dbPath = freshDbPath();
  {
    await using engine = await Engine.open(dbPath);
    await engine.write([
      { kind: "note", body: "photonic resonator lattice", sourceId: "src:a", logicalId: "l:a" },
      { kind: "note", body: "optical waveguide coupler", sourceId: "src:b", logicalId: "l:b" },
      {
        edge: {
          kind: "links",
          from: "l:a",
          to: "l:b",
          sourceId: "src:e",
          logicalId: "l:e",
        },
      },
    ]);
    await engine.drain(5_000);

    const plain = await engine.search("photonic resonator");
    assert.equal(plain.explanation, null);

    const explained = await engine.search(
      "photonic resonator",
      undefined,
      undefined,
      true,
      undefined,
      undefined,
      true,
    );
    assert.ok(explained.explanation !== null);
    assert.ok(explained.explanation.trace.timingsMs !== undefined);
    assert.ok(explained.explanation.trace.timingsMs.totalTxMs >= 0);
    assert.ok(explained.explanation.trace.graphFrontier !== undefined);
    assert.ok(explained.explanation.trace.graphFrontier.seedsConsidered >= 1);

    const sentinel = "SENTINEL_SECRET_VALUE_99";
    await assert.rejects(
      () =>
        engine.write([
          {
            kind: "note",
            body: sentinel,
            sourceId: "src:bad",
            logicalId: `${sentinel}\x1ebad`,
          },
        ]),
      (err: unknown) => {
        assert.ok(err instanceof WriteValidationError);
        assert.equal(err.field, "logical_id");
        assert.equal(err.reason, "contains_record_separator");
        assert.ok(!err.message.includes(sentinel));
        assert.equal(err.category, "caller");
        assert.equal(err.isRetryable(), false);
        return true;
      },
    );
    // Zero-echo on NUL FFI string guard and negative telemetry feedback IDs (`checked_ids_napi`).
    await assert.rejects(
      () =>
        engine.write([
          {
            kind: "note",
            body: `${sentinel}\0nul`,
            sourceId: "src:nul",
            logicalId: "l:nul",
          },
        ]),
      (err: unknown) => {
        assert.ok(err instanceof WriteValidationError);
        assert.ok(!err.message.includes(sentinel), `echoed sentinel on NUL: ${err.message}`);
        return true;
      },
    );
    // Zero-echo on native `checked_ids_napi` negative ID guard (bypassing JS RangeError pre-check).
    await assert.rejects(
      async () => engine._native.recordFeedback("q1-0", [-987654321], [], "agent:test"),
      (err: unknown) => {
        const msg = err instanceof Error ? err.message : String(err);
        assert.ok(msg.includes("FDB_WRITE_VALIDATION"), `expected FDB_WRITE_VALIDATION envelope: ${msg}`);
        assert.ok(
          msg.includes("expected_non_negative_integer"),
          `expected expected_non_negative_integer reason: ${msg}`,
        );
        assert.ok(msg.includes("relevantIds"), `expected relevantIds field: ${msg}`);
        assert.ok(
          !msg.includes("987654321"),
          `checked_ids_napi must not echo negative ID: ${msg}`,
        );
        return true;
      },
    );

    const c = engine.counters();
    assert.ok((c.errorsByCode.WriteValidationError ?? 0) >= 1);

    const snap = await engine.metricsSnapshot();
    assert.equal(snap.storageGaugesAvailable, true);
    assert.ok(snap.dbBytes !== null && snap.dbBytes > 0);
    assert.equal(snap.writeCommit.buckets.length, 24);
    assert.ok(snap.writeCommit.count >= 1);
    assert.equal(snap.tegraPoolUsedBytes, null);
    assert.ok((snap.counters.errorsByCode.WriteValidationError ?? 0) >= 1);

    // AC-004c non-perturbation.
    const snap2 = await engine.metricsSnapshot();
    assert.deepEqual(snap2.counters, snap.counters);
  }

  // D01 scoped nondisclosure.
  await using scoped = await Engine.open(dbPath, {
    scopePolicy: ScopePolicy.single("tenant-a"),
  });
  const scopedSnap = await scoped.metricsSnapshot();
  assert.equal(scopedSnap.storageGaugesAvailable, false);
  assert.equal(scopedSnap.dbBytes, null);
  assert.equal(scopedSnap.pageCount, null);
  assert.equal(scopedSnap.projectionLagRows, null);
  assert.equal(scopedSnap.owedPhysicalErasuresCount, null);
});

test("all 50 error classes classify identically to Rust/Python with locked instance refinements", () => {
  const cases: Array<[FathomDbError, ErrorCategory]> = [
    [new OverloadedError("m"), "capacity"],
    [new CudaPoolExhaustedError("m", { ordinal: 0, maxSizeBytes: 1 }), "capacity"],
    [new DatabaseLockedError(), "transient"],
    [new ErasureIncompleteError("m", "", ""), "caller"],
    [new SchedulerError("m"), "transient"],
    [new RuntimeConfigurationError("m", { reason: "too_late" }), "caller"],
    [new KindNotVectorIndexedError("m"), "caller"],
    [new EmbedDevicePolicyError("m", { kind: "k" }), "caller"],
    [new RerankerDevicePolicyError("m", { kind: "k" }), "caller"],
    [new EmbedderNotConfiguredError("m"), "caller"],
    [new EmbedderRequiredError("m", { operation: "o", state: "s", remediations: [], documentationUrl: "" }), "caller"],
    [new OpStoreError("m"), "caller"],
    [new WriteValidationError("m"), "caller"],
    [new SchemaValidationError("m"), "caller"],
    [new ProvenanceError("m", "r", "/p"), "caller"],
    [new DependencyError("m", "r", "/p"), "caller"],
    [new DependencyClosureError("m", "r", "/p"), "caller"],
    [new ActuationError("m", "r", "/p"), "caller"],
    [new DatabaseNotFoundError(), "caller"],
    [new EmbedderIdentityMismatchError({ storedName: "a", storedRevision: "1", suppliedName: "b", suppliedRevision: "2" }), "caller"],
    [new EmbedderDimensionMismatchError({ stored: 384, supplied: 768 }), "caller"],
    [new InvalidFilterError("m"), "caller"],
    [new FrozenReadError("m", "invalid_token", "/t"), "caller"],
    [new EvidenceError("m", "r", "/p"), "caller"],
    [new PageError("m", "r", "/p"), "caller"],
    [new DependencyTraceError("m", "r", "/p"), "caller"],
    [new GraphExpansionError("m", "r", "/p"), "caller"],
    [new InvalidArgumentError("m"), "caller"],
    [new IllegalTransitionError("m", { fromState: "a", toState: "b", legal: [] }), "caller"],
    [new NotLifecycleAddressableError("m", "h"), "caller"],
    [new MaintenanceError("m", "invalid_state"), "caller"],
    [new ProjectionDestructiveError("m", "n", "d"), "caller"],
    [new ScopeViolationError("m"), "caller"],
    [new ReadOnlyError("m"), "caller"],
    [new FathomDbError("m"), "fatal"],
    [new StorageError("m"), "fatal"],
    [new ProjectionError("m"), "fatal"],
    [new ProjectionGenerationError("m", "r", "/p"), "fatal"],
    [new VectorError("m"), "fatal"],
    [new EmbedderError("m"), "fatal"],
    [new ClosingError("m"), "fatal"],
    [new CorruptionError({ kind: "k", stage: "s", recoveryHintCode: "c", docAnchor: "a" }), "fatal"],
    [new IncompatibleSchemaVersionError("m"), "fatal"],
    [new MigrationError("m"), "fatal"],
    [new ExtractorError("m"), "fatal"],
    [new ConsolidatorError("m"), "fatal"],
    [new VectorEquivalenceMismatchError("m", "r"), "fatal"],
    [new VectorVerificationError("m", { probeOrdinal: 0, causeCode: "invalid_state", causeMessage: "c" }), "fatal"],
    [new CudaContextLostError("m", { recordedContextId: "1", currentContextId: null, driverError: "e", operation: "op" }), "fatal"],
    [new CudaPrivateBuildRefusedError("m", { ordinal: 0 }), "fatal"],
  ];
  assert.equal(cases.length, 50);
  for (const [err, cat] of cases) {
    assert.equal(err.category, cat, `${err.name}: expected ${cat}, got ${err.category}`);
    assert.equal(err.isRetryable(), cat === "transient" || cat === "capacity");
  }

  // Instance refinements.
  assert.equal(new FrozenReadError("m", "state_drifted", "/c").category, "transient");
  assert.equal(new FrozenReadError("m", "state_drifted", "/c").isRetryable(), true);
  assert.equal(new MaintenanceError("m", "maintenance_busy").category, "transient");
  assert.equal(new MaintenanceError("m", "capacity").category, "capacity");
  assert.equal(new ErasureIncompleteError("m", "wal_checkpoint", "d").category, "transient");
  assert.equal(new ErasureIncompleteError("m", "telemetry_redaction", "d").category, "transient");
  assert.equal(new ErasureIncompleteError("m", "physical_admission", "d").category, "caller");
});

test("subscriber callback synchronously refuses re-entrant engine calls across sync and async APIs", async () => {
  await using engine = await Engine.open(freshDbPath());
  const caught: unknown[] = [];
  let fired = false;
  let pending = 6;
  let doneResolve: (() => void) | null = null;
  const done = new Promise<void>((resolve) => {
    doneResolve = resolve;
  });
  const markDone = () => {
    pending -= 1;
    if (pending <= 0) doneResolve?.();
  };

  engine.attachSubscriber(() => {
    if (fired) return;
    fired = true;
    try {
      engine.counters();
    } catch (err) {
      caught.push(err);
    }
    const checkAsync = (p: Promise<unknown>) =>
      p.then(
        () => {
          markDone();
        },
        (err: unknown) => {
          caught.push(err);
          markDone();
        },
      );
    void checkAsync(engine.metricsSnapshot());
    void checkAsync(engine.close());
    void checkAsync(
      engine.write([{ kind: "note", body: "re", sourceId: "src:re", logicalId: "l:re" }]),
    );
    void checkAsync(engine.search("event"));
    void checkAsync(engine.searchTextOnly("event"));
    void checkAsync(read.get(engine, "l:ev"));
  });

  await engine.write([{ kind: "note", body: "event", sourceId: "src:ev", logicalId: "l:ev" }]);
  await Promise.race([done, new Promise((r) => setTimeout(r, 2_000))]);

  assert.ok(fired, "subscriber callback should have received an event");
  assert.equal(
    caught.length,
    7,
    `expected 1 sync + 6 async re-entry refusals (counters, metricsSnapshot, close, write, search, searchTextOnly, read.get), got ${caught.length}`,
  );
  for (const err of caught) {
    assert.ok(err instanceof InvalidArgumentError, `expected InvalidArgumentError, got ${String(err)}`);
  }
});

test("subscriber bounded queue drops cleanly and increments droppedEvents when saturated", async () => {
  await using engine = await Engine.open(freshDbPath());
  await engine.write([{ kind: "note", body: "seed", sourceId: "src:drop", logicalId: "l:drop" }]);
  let delivered = 0;
  let resolveFirstDelivered: (() => void) | null = null;
  const firstDelivered = new Promise<void>((resolve) => {
    resolveFirstDelivered = resolve;
  });
  const pauseBuf = new Int32Array(new SharedArrayBuffer(4));
  const stallDeadlineMs = Date.now() + 2_000;
  engine.attachSubscriber((record) => {
    delivered += 1;
    resolveFirstDelivered?.();
    resolveFirstDelivered = null;
    if (Number(record.droppedRecordsTotal) === 0 && Date.now() < stallDeadlineMs) {
      Atomics.wait(pauseBuf, 0, 0, 50);
    }
  });
  // Flood >= 3,500 concurrent searches (>= 7,000 events > 1.7x 4096 capacity) while bounded
  // 50ms stalls (capped at 2s) hold the JS thread until droppedRecordsTotal > 0 is observed.
  const batch: Promise<unknown>[] = [];
  for (let i = 0; i < 3_500; i += 1) {
    batch.push(engine.search("seed"));
  }
  await Promise.all(batch);
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      firstDelivered,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new Error("timed out waiting for first subscriber delivery")),
          5_000,
        );
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
  const snap = await engine.metricsSnapshot();
  assert.ok(delivered > 0, `expected delivered > 0, got ${delivered}`);
  assert.ok(snap.droppedEvents > 0, `expected droppedEvents > 0, got ${snap.droppedEvents}`);
});

test("histogramPercentileUpperUs matches Rust telemetry.rs across edges, live DB, and seeded sweep", async () => {
  // Empty histogram returns null.
  const empty: HistogramSnapshot = {
    count: 0,
    sumUs: 0,
    maxUs: 0,
    buckets: new Array<number>(24).fill(0),
  };
  for (const p of [0, 0.5, 1]) {
    assert.equal(histogramPercentileUpperUs(empty, p), null);
  }

  // Rust telemetry.rs:644-657 parity ([10, 50, 1000] -> b[0]=1, b[1]=1, b[5]=1).
  const rustBuckets = new Array<number>(24).fill(0);
  rustBuckets[0] = 1;
  rustBuckets[1] = 1;
  rustBuckets[5] = 1;
  const rustSnap: HistogramSnapshot = { count: 3, sumUs: 1060, maxUs: 1000, buckets: rustBuckets };
  assert.equal(histogramPercentileUpperUs(rustSnap, 0), 32);
  assert.equal(histogramPercentileUpperUs(rustSnap, -0), 32);
  assert.equal(histogramPercentileUpperUs(rustSnap, Number.MIN_VALUE), 32);
  assert.equal(histogramPercentileUpperUs(rustSnap, 0.5), 64);
  assert.equal(histogramPercentileUpperUs(rustSnap, 1), 1024);

  // Out-of-range and non-finite p values return null.
  for (const badP of [-0.1, -0.0001, 1.0001, 1.1, 50, 100, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    assert.equal(histogramPercentileUpperUs(rustSnap, badP), null);
  }

  // Exact bucket boundaries 0..=22.
  for (let idx = 0; idx < 23; idx += 1) {
    const buckets = new Array<number>(24).fill(0);
    buckets[idx] = 1;
    const startUs = idx === 0 ? 0 : 32 * 2 ** (idx - 1);
    const snap: HistogramSnapshot = { count: 1, sumUs: startUs, maxUs: startUs, buckets };
    const expected = 32 * 2 ** idx;
    assert.equal(histogramPercentileUpperUs(snap, 0.5), expected);
    assert.equal(histogramPercentileUpperUs(snap, 1), expected);
  }
  assert.equal(32 * 2 ** 22, 134_217_728);

  // Overflow bucket 23: floor dominates vs maxUs dominates.
  const overBuckets = [...new Array<number>(23).fill(0), 1];
  const overFloor: HistogramSnapshot = { count: 1, sumUs: 10, maxUs: 10, buckets: overBuckets };
  assert.equal(histogramPercentileUpperUs(overFloor, 0.5), 134_217_728);
  assert.equal(histogramPercentileUpperUs(overFloor, 1), 134_217_728);

  const overMax: HistogramSnapshot = { count: 1, sumUs: 500_000_000, maxUs: 500_000_000, buckets: overBuckets };
  assert.equal(histogramPercentileUpperUs(overMax, 0.5), 500_000_000);
  assert.equal(histogramPercentileUpperUs(overMax, 1), 500_000_000);

  // Boundary between bucket 22 and bucket 23.
  const b2223 = [...new Array<number>(22).fill(0), 1, 1];
  const boundary: HistogramSnapshot = { count: 2, sumUs: 334_217_727, maxUs: 200_000_000, buckets: b2223 };
  assert.equal(histogramPercentileUpperUs(boundary, 0.5), 134_217_728);
  assert.equal(histogramPercentileUpperUs(boundary, 1), 200_000_000);

  // Inconsistent synthetic snapshot (sum(buckets) < target) falls back to maxUs.
  const inconsistent: HistogramSnapshot = {
    count: 5,
    sumUs: 777,
    maxUs: 777,
    buckets: [1, ...new Array<number>(23).fill(0)],
  };
  assert.equal(histogramPercentileUpperUs(inconsistent, 1), 777);

  // Malformed snapshots return null (negative, non-integer, non-finite, bad length, non-array).
  const validBuckets = [1, ...new Array<number>(23).fill(0)];
  assert.equal(histogramPercentileUpperUs({ count: -1, sumUs: 0, maxUs: 0, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1.5, sumUs: 0, maxUs: 0, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: Number.NaN, sumUs: 0, maxUs: 0, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: -1, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 1.5, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: Number.NaN, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: Number.POSITIVE_INFINITY, buckets: validBuckets }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 10, buckets: [1, ...new Array<number>(22).fill(0)] }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 10, buckets: [1, ...new Array<number>(24).fill(0)] }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 10, buckets: [-1, 2, ...new Array<number>(22).fill(0)] }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 10, buckets: [1.5, ...new Array<number>(23).fill(0)] }, 0.5), null);
  assert.equal(histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 10, buckets: [Number.POSITIVE_INFINITY, ...new Array<number>(23).fill(0)] }, 0.5), null);
  assert.equal(
    histogramPercentileUpperUs({ count: 1, sumUs: 10, maxUs: 10, buckets: "0".repeat(24) as unknown as number[] }, 0.5),
    null,
  );

  // Live real-DB snapshot monotonicity and bounds.
  await using engine = await Engine.open(freshDbPath(), { useDefaultEmbedder: false });
  await engine.write([{ kind: "note", body: "hist", sourceId: "src:h", logicalId: "l:h" }]);
  const hist = (await engine.metricsSnapshot()).writeCommit;
  const qs = [0, 0.5, 0.99, 1].map((p) => histogramPercentileUpperUs(hist, p));
  for (const q of qs) {
    assert.equal(typeof q, "number");
  }
  const nums = qs as number[];
  for (let i = 1; i < nums.length; i += 1) {
    assert.ok(nums[i - 1]! <= nums[i]!, `non-monotonic quantiles: ${nums.join(",")}`);
  }
  assert.ok(nums[0]! >= 32);
  assert.ok(nums[nums.length - 1]! <= Math.max(hist.maxUs, 134_217_728));

  // Deterministic seeded monotonicity + exact-reference sweep (200 trials).
  let state = 0x5f3759df;
  const nextRand = () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x1_0000_0000;
  };
  for (let trial = 0; trial < 200; trial += 1) {
    const buckets = Array.from({ length: 24 }, () => (nextRand() < 0.5 ? 0 : Math.floor(nextRand() * 1000)));
    let count = buckets.reduce((a, b) => a + b, 0);
    if (count === 0) {
      buckets[trial % 24] = 1;
      count = 1;
    }
    const maxUs = Math.floor(nextRand() * 500_000_000);
    const snap: HistogramSnapshot = { count, sumUs: maxUs, maxUs, buckets };
    const a = nextRand();
    const b = nextRand();
    const p1 = Math.min(a, b);
    const p2 = Math.max(a, b);
    const q1 = histogramPercentileUpperUs(snap, p1);
    const q2 = histogramPercentileUpperUs(snap, p2);
    assert.ok(q1 !== null && q2 !== null);
    assert.ok(q1 <= q2, `monotonicity failed for p1=${p1} p2=${p2}: q1=${q1} q2=${q2}`);
    for (const [p, got] of [[p1, q1], [p2, q2]] as const) {
      const target = p <= 0 ? 1 : Math.min(Math.max(Math.ceil(p * count), 1), count);
      let cum = 0;
      let expected = maxUs;
      for (let idx = 0; idx < 24; idx += 1) {
        cum += buckets[idx] ?? 0;
        if (cum >= target) {
          expected = idx === 23 ? Math.max(maxUs, 134_217_728) : 32 * 2 ** idx;
          break;
        }
      }
      assert.equal(got, expected);
    }
  }
});
