// Slice 57 (E57-1 & E57-3): Strictly provider-free TypeScript real-world E2E
// and CLI-invocable Engine.openReadonly polyglot worker.
//
// In normal `node --test` mode (when FATHOMDB_S57_TS_WORKER_DB is unset), runs
// everyday ingest, FTS query, RO coexistence alongside a live writer, hot
// Engine.backup -> clean-path restore -> identical query serving, eraseSource,
// and compact reclamation.
//
// When invoked directly with FATHOMDB_S57_TS_WORKER_DB=<path>, runs a live
// Engine.openReadonly reader loop for polyglot stack & sustained soak tests
// and writes JSON metrics to FATHOMDB_S57_TS_WORKER_OUT.

import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { Engine, read } from "../src/index.js";
import { freshDbPath } from "./helpers.js";

async function runPolyglotRoWorker(): Promise<void> {
  const dbPath = process.env.FATHOMDB_S57_TS_WORKER_DB!;
  const maxSecs = Number(process.env.FATHOMDB_S57_TS_WORKER_SECS ?? "15");
  const outPath = process.env.FATHOMDB_S57_TS_WORKER_OUT ?? "";
  const stopFile = process.env.FATHOMDB_S57_TS_WORKER_STOP_FILE ?? "";
  const queryText = process.env.FATHOMDB_S57_TS_WORKER_QUERY ?? "polyglot";

  const ro = await Engine.openReadonly(dbPath, { useDefaultEmbedder: false });
  const started = Date.now();
  const deadline = started + maxSecs * 1000;
  let reads = 0;
  let searches = 0;
  let maxBoundary = -1;
  let minBoundary = Number.MAX_SAFE_INTEGER;
  let nonMonotonic = 0;
  let errors: string[] = [];
  const latenciesMs: number[] = [];

  try {
    while (Date.now() < deadline) {
      if (stopFile && existsSync(stopFile)) {
        break;
      }
      const t0 = performance.now();
      try {
        const vis = await read.visibilityState(ro);
        const boundary = Number(vis.canonicalWriteBoundary);
        if (boundary < maxBoundary) {
          nonMonotonic += 1;
        }
        if (boundary > maxBoundary) {
          maxBoundary = boundary;
        }
        if (boundary < minBoundary) {
          minBoundary = boundary;
        }
        reads += 1;

        const res = await ro.searchTextOnly(queryText, { limit: 10 });
        searches += 1;
        if (res.results.length > 0) {
          const topId = res.results[0]!.id.value;
          if (topId) {
            await read.get(ro, topId);
          }
        }
        latenciesMs.push(performance.now() - t0);
      } catch (err) {
        errors.push(err instanceof Error ? err.message : String(err));
        if (errors.length >= 20) {
          break;
        }
      }
      await new Promise((r) => setTimeout(r, 40));
    }
  } finally {
    await ro.close();
  }

  latenciesMs.sort((a, b) => a - b);
  const pct = (p: number): number => {
    if (latenciesMs.length === 0) return 0;
    const idx = Math.min(latenciesMs.length - 1, Math.floor((latenciesMs.length - 1) * p));
    return Number(latenciesMs[idx]!.toFixed(3));
  };

  const summary = {
    ok: errors.length === 0 && nonMonotonic === 0 && searches > 0,
    reads,
    searches,
    minBoundary: minBoundary === Number.MAX_SAFE_INTEGER ? 0 : minBoundary,
    maxBoundary: maxBoundary < 0 ? 0 : maxBoundary,
    nonMonotonic,
    p50Ms: pct(0.5),
    p95Ms: pct(0.95),
    p99Ms: pct(0.99),
    errors,
  };

  const payload = JSON.stringify(summary);
  if (outPath) {
    writeFileSync(outPath, `${payload}\n`, "utf8");
  } else {
    process.stdout.write(`${payload}\n`);
  }
  if (!summary.ok) {
    process.exitCode = 1;
  }
}

if (process.env.FATHOMDB_S57_TS_WORKER_DB) {
  void runPolyglotRoWorker().catch((err) => {
    process.stderr.write(`TS polyglot worker fatal: ${err instanceof Error ? err.stack : String(err)}\n`);
    process.exit(1);
  });
} else {
  test("slice57 TS everyday provider-free ingest, RO coexistence, backup restore, and erasure", async () => {
    const dbPath = freshDbPath();
    const dir = dirname(dbPath);
    const writer = await Engine.open(dbPath, { useDefaultEmbedder: false });
    try {
      await writer.write([
        {
          kind: "node",
          logicalId: "ts-e2e-1",
          body: "slice57 typescript everyday mountain watershed telemetry record alpha",
          sourceId: "src:ts-keep",
        },
        {
          kind: "node",
          logicalId: "ts-e2e-2",
          body: "slice57 typescript everyday coastal estuary telemetry record beta",
          sourceId: "src:ts-keep",
        },
        {
          kind: "node",
          logicalId: "ts-e2e-erase",
          body: "slice57 typescript transient secret_canary_ts_erase payload",
          sourceId: "src:ts-erase",
        },
      ]);
      await writer.drain(10_000);

      // Concurrent Engine.openReadonly coexistence while writer stays open and commits live updates.
      const reader = await Engine.openReadonly(dbPath, { useDefaultEmbedder: false });
      try {
        const before = await reader.searchTextOnly("watershed", { limit: 5 });
        assert.ok(before.results.some((h) => h.id.value === "ts-e2e-1"));

        const visBefore = await read.visibilityState(reader);
        await writer.write([
          {
            kind: "node",
            logicalId: "ts-e2e-live",
            body: "slice57 typescript live_ro_visibility_token glacier",
            sourceId: "src:ts-keep",
          },
        ]);
        await writer.drain(10_000);

        const visAfter = await read.visibilityState(reader);
        assert.ok(visAfter.canonicalWriteBoundary > visBefore.canonicalWriteBoundary);

        const liveHits = await reader.searchTextOnly("live_ro_visibility_token", { limit: 5 });
        assert.ok(liveHits.results.some((h) => h.id.value === "ts-e2e-live"));

        // Verify RO engine rejects writes cleanly.
        await assert.rejects(() =>
          reader.write([
            {
              kind: "node",
              logicalId: "ts-ro-bad",
              body: "must fail",
              sourceId: "src:bad",
            },
          ]),
        );

        // Hot backup while RO reader is active -> restore at clean path -> identical query serving.
        const backupPath = join(dir, "ts-e2e-backup.sqlite");
        const report = await writer.backup(backupPath);
        assert.ok(report.bytes > 0);
        assert.equal(report.schemaVersion, 41);

        const restored = await Engine.openReadonly(backupPath, { useDefaultEmbedder: false });
        try {
          const origHits = await reader.searchTextOnly("telemetry", { limit: 10 });
          const restHits = await restored.searchTextOnly("telemetry", { limit: 10 });
          assert.deepEqual(
            restHits.results.map((h) => h.id.value),
            origHits.results.map((h) => h.id.value),
          );
        } finally {
          await restored.close();
        }
      } finally {
        await reader.close();
      }

      // Erase source + compact reclamation + verify zero erased rows and surviving data intact.
      await writer.eraseSource("src:ts-erase");
      const erasedNode = await read.get(writer, "ts-e2e-erase");
      assert.equal(erasedNode, null);
      const erasedSearch = await writer.searchTextOnly("secret_canary_ts_erase", { limit: 5 });
      assert.equal(erasedSearch.results.length, 0);

      const compactReport = await writer.compact(2048);
      assert.equal(compactReport.autoVacuumMode, "incremental");
      const survivor = await read.get(writer, "ts-e2e-1");
      assert.ok(survivor !== null);
      assert.equal(survivor.logicalId, "ts-e2e-1");
    } finally {
      await writer.close();
    }
  });
}
