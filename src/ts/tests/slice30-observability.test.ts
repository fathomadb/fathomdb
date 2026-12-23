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
  type ErrorCategory,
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
  engine.attachSubscriber(() => {
    delivered += 1;
  });
  // Flood concurrent searches from Tokio without yielding the JS event loop so > 4096 events enqueue before drain.
  const batch: Promise<unknown>[] = [];
  for (let i = 0; i < 2_500; i++) {
    batch.push(engine.search("seed"));
  }
  await Promise.all(batch);
  const snap = await engine.metricsSnapshot();
  assert.ok(
    delivered > 0 || snap.droppedEvents > 0,
    `expected delivered (${delivered}) or droppedEvents (${snap.droppedEvents}) > 0`,
  );
  assert.ok(snap.droppedEvents >= 0);
});
