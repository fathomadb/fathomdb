import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import {
  Engine,
  FrozenReadError,
  GraphExpansionError,
  InvalidArgumentError,
  PageError,
  graph,
  validateGraphExpandResult,
  type GraphExpandRequestV1,
} from "../src/index.js";

function withTempDir(fn: (dir: string) => Promise<void>): Promise<void> {
  const dir = mkdtempSync(join(tmpdir(), "fathomdb-s50-ts-"));
  return fn(dir).finally(() => rmSync(dir, { recursive: true, force: true }));
}

function node(logicalId: string, kind = "leaf", body?: string): object {
  return {
    kind,
    body: body ?? `body ${logicalId}`,
    sourceId: "src:s50-ts",
    logicalId,
  };
}

function edge(logicalId: string, from: string, to: string, kind = "link"): object {
  return {
    edge: {
      kind,
      from,
      to,
      sourceId: "src:s50-ts",
      logicalId,
    },
  };
}

test("slice50: graph.neighbors paginates >50 direct neighbors and enforces tamper & drift", async () => {
  await withTempDir(async (dir) => {
    const engine = await Engine.open(join(dir, "neighbors.sqlite"), { useDefaultEmbedder: false });
    try {
      const writes: object[] = [node("hub", "hub")];
      for (let i = 0; i < 120; i += 1) {
        const lid = `n:${String(i).padStart(3, "0")}`;
        writes.push(node(lid));
        writes.push(edge(`e:${String(i).padStart(3, "0")}`, "hub", lid));
      }
      await engine.write(writes);

      // Default limit 50 -> 3 pages (50 + 50 + 20)
      const seen: string[] = [];
      let cursor: string | undefined = undefined;
      let pages = 0;
      while (true) {
        const page = await graph.neighbors(
          engine,
          "hub",
          1,
          "outgoing",
          undefined,
          cursor === undefined ? undefined : { cursor },
        );
        assert.equal(page.schemaVersion, 1);
        pages += 1;
        for (const n of page.nodes) seen.push(n.logicalId);
        if (page.complete) {
          assert.equal(page.truncationReason, null);
          assert.equal(page.nextCursor, null);
          break;
        }
        assert.equal(page.truncationReason, "result_limit");
        assert.ok(page.nextCursor !== null && page.nextCursor.startsWith("fdbgc1."));
        cursor = page.nextCursor;
      }
      assert.equal(pages, 3);
      const expected = Array.from({ length: 120 }, (_, i) => `n:${String(i).padStart(3, "0")}`);
      assert.deepEqual(seen, expected);

      // Single page at limit 250 completes immediately.
      const full = await graph.neighbors(engine, "hub", 1, "outgoing", undefined, { limit: 250 });
      assert.equal(full.complete, true);
      assert.equal(full.truncationReason, null);
      assert.equal(full.nextCursor, null);
      assert.deepEqual(
        full.nodes.map((n) => n.logicalId),
        expected,
      );

      // Invalid limits fail closed with InvalidArgumentError.
      for (const bad of [0, 251, 1.5, Number.NaN]) {
        await assert.rejects(
          () => graph.neighbors(engine, "hub", 1, "outgoing", undefined, { limit: bad }),
          InvalidArgumentError,
        );
      }

      // Empty & multi-byte UTF-8 oversize cursor (>2,048 UTF-8 bytes despite <2,048 UTF-16 code units).
      await assert.rejects(
        () => graph.neighbors(engine, "hub", 1, "outgoing", undefined, { cursor: "" }),
        (err: unknown) =>
          err instanceof PageError &&
          err.reason === "cursor_malformed" &&
          err.fieldPath === "/cursor",
      );
      await assert.rejects(
        () =>
          graph.neighbors(engine, "hub", 1, "outgoing", undefined, {
            cursor: "\u20ac".repeat(683),
          }),
        (err: unknown) =>
          err instanceof PageError &&
          err.reason === "cursor_too_large" &&
          err.fieldPath === "/cursor",
      );

      // Tamper & parameter mismatch fail closed with PageError.
      const p1 = await graph.neighbors(engine, "hub", 1, "outgoing", undefined, { limit: 10 });
      assert.ok(p1.nextCursor !== null);
      const c1 = p1.nextCursor;
      const tampered = c1.slice(0, -1) + (c1.endsWith("A") ? "B" : "A");
      await assert.rejects(
        () => graph.neighbors(engine, "hub", 1, "outgoing", undefined, { limit: 10, cursor: tampered }),
        PageError,
      );
      await assert.rejects(
        () => graph.neighbors(engine, "hub", 1, "outgoing", undefined, { limit: 20, cursor: c1 }),
        PageError,
      );

      // Mid-pagination write drifts cursor watermark -> FrozenReadError.
      await engine.write([node("n:999")]);
      await assert.rejects(
        () => graph.neighbors(engine, "hub", 1, "outgoing", undefined, { limit: 10, cursor: c1 }),
        FrozenReadError,
      );
    } finally {
      await engine.close();
    }
  });
});

test("slice50: graph.neighbors depth=2 cte_cap reports incomplete with null cursor", async () => {
  await withTempDir(async (dir) => {
    const engine = await Engine.open(join(dir, "cte_cap.sqlite"), { useDefaultEmbedder: false });
    try {
      const writes: object[] = [node("root", "hub"), node("sink", "sink")];
      for (let i = 0; i < 40; i += 1) {
        const mid = `m:${String(i).padStart(2, "0")}`;
        writes.push(node(mid, "mid"));
        writes.push(edge(`rm:${String(i).padStart(2, "0")}`, "root", mid));
        for (let j = 0; j < 63; j += 1) {
          writes.push(edge(`ms:${i}:${j}`, mid, "sink", `k${j}`));
        }
      }
      await engine.write(writes);

      const page = await graph.neighbors(engine, "root", 2, "outgoing", undefined, { limit: 50 });
      assert.equal(page.complete, false);
      assert.equal(page.truncationReason, "cte_cap");
      assert.equal(page.nextCursor, null);
      assert.ok(page.nodes.length <= 50);
    } finally {
      await engine.close();
    }
  });
});

test("slice50: graph.expand paginates across 65 targets with schemaVersion 2, frozen & drift checks", async () => {
  await withTempDir(async (dir) => {
    const engine = await Engine.open(join(dir, "expand.sqlite"), { useDefaultEmbedder: false });
    try {
      const writes: object[] = [node("root", "hub")];
      for (let i = 0; i < 65; i += 1) {
        const lid = `t:${String(i).padStart(3, "0")}`;
        writes.push(node(lid, "leaf"));
        writes.push(edge(`e:${String(i).padStart(3, "0")}`, "root", lid));
      }
      await engine.write(writes);

      const makeReq = (cursor?: string): GraphExpandRequestV1 => ({
        schemaVersion: 1,
        seed: {
          schemaVersion: 1,
          type: "explicit",
          logicalIds: [{ space: "logical", value: "root" }],
        },
        direction: "outgoing",
        edgeKinds: [],
        targetKinds: [],
        context: {
          schemaVersion: 1,
          type: "current",
          context: { schemaVersion: 1, view: {}, eligibility: {} },
        },
        maxDepth: 1,
        resultLimit: 20,
        maxWorkUnits: "1000",
        includeExplanation: true,
        ...(cursor === undefined ? {} : { cursor }),
      });

      const collected: string[] = [];
      let cursor: string | undefined = undefined;
      let firstCursor: string | undefined = undefined;
      let pages = 0;
      while (true) {
        const res = await graph.expand(engine, makeReq(cursor));
        assert.equal(res.schemaVersion, 2);
        assert.equal(res.seeds[0]?.schemaVersion, 1);
        if (res.targets.length > 0) {
          assert.equal(res.targets[0]?.schemaVersion, 1);
          assert.equal(res.targets[0]?.origin.schemaVersion, 1);
        }
        assert.equal(res.explanation?.schemaVersion, 1);
        pages += 1;
        for (const t of res.targets) collected.push(t.logicalId);
        if (res.complete) {
          assert.equal(res.truncationReason, null);
          assert.equal(res.nextCursor, null);
          break;
        }
        assert.equal(res.truncationReason, "result_limit");
        assert.ok(res.nextCursor !== null);
        if (firstCursor === undefined) firstCursor = res.nextCursor;
        cursor = res.nextCursor;
      }

      assert.equal(pages, 4);
      assert.deepEqual(
        collected,
        Array.from({ length: 65 }, (_, i) => `t:${String(i).padStart(3, "0")}`),
      );

      // Frozen graph.expand pagination across pages 1 & 2 yields disjoint slices.
      const frozen = await engine.freezeReadContext({ schemaVersion: 1, view: {}, eligibility: {} });
      const makeFrozenReq = (c?: string): GraphExpandRequestV1 => ({
        schemaVersion: 1,
        seed: {
          schemaVersion: 1,
          type: "explicit",
          logicalIds: [{ space: "logical", value: "root" }],
        },
        direction: "outgoing",
        edgeKinds: [],
        targetKinds: [],
        context: { schemaVersion: 1, type: "frozen", context: frozen },
        maxDepth: 1,
        resultLimit: 20,
        maxWorkUnits: "1000",
        includeExplanation: false,
        ...(c === undefined ? {} : { cursor: c }),
      });
      const fp1 = await graph.expand(engine, makeFrozenReq());
      assert.equal(fp1.schemaVersion, 2);
      assert.equal(fp1.complete, false);
      assert.equal(fp1.truncationReason, "result_limit");
      assert.ok(fp1.nextCursor !== null);
      const fp2 = await graph.expand(engine, makeFrozenReq(fp1.nextCursor));
      assert.equal(fp2.targets.length, 20);
      const fp1Ids = new Set(fp1.targets.map((t) => t.logicalId));
      for (const t of fp2.targets) {
        assert.equal(fp1Ids.has(t.logicalId), false);
      }

      // UTF-8 byte-length > 2,048 rejected with PageError(cursor_too_large).
      await assert.rejects(
        () => graph.expand(engine, makeReq("\u20ac".repeat(683))),
        (err: unknown) =>
          err instanceof PageError &&
          err.reason === "cursor_too_large" &&
          err.fieldPath === "/cursor",
      );

      // Mid-pagination write drifts watermark -> FrozenReadError.
      await engine.write([node("t:999")]);
      await assert.rejects(
        () => graph.expand(engine, makeReq(firstCursor)),
        FrozenReadError,
      );
    } finally {
      await engine.close();
    }
  });
});

test("slice50: searchExpand and searchExpandFrozen surface truthful complete & truncationReason", async () => {
  await withTempDir(async (dir) => {
    const engine = await Engine.open(join(dir, "search_expand.sqlite"), {
      useDefaultEmbedder: false,
    });
    try {
      const writes: object[] = [node("anchor", "hub", "uniquesearchneedle anchor")];
      for (let i = 0; i < 55; i += 1) {
        const lid = `x:${String(i).padStart(2, "0")}`;
        writes.push(node(lid, "leaf", `leaf ${i}`));
        writes.push(edge(`ex:${i}`, "anchor", lid));
      }
      await engine.write(writes);
      await engine.drain(30_000);

      const live = await graph.searchExpand(engine, "uniquesearchneedle", 1);
      assert.equal(live.searchHits.length, 1);
      assert.equal(live.expanded.length, 50);
      assert.equal(live.complete, false);
      assert.equal(live.truncationReason, "result_limit");

      const frozen = await engine.freezeReadContext({ schemaVersion: 1, view: {}, eligibility: {} });
      const fr = await engine.searchExpandFrozen("uniquesearchneedle", frozen, 1);
      assert.equal(fr.searchHits.length, 1);
      assert.equal(fr.expanded.length, 50);
      assert.equal(fr.complete, false);
      assert.equal(fr.truncationReason, "result_limit");
    } finally {
      await engine.close();
    }
  });
});

test("slice50: validateGraphExpandResult rejects root schemaVersion != 2 and preserves nested schemaVersion == 1", () => {
  const valid = {
    schemaVersion: 2,
    seeds: [{ schemaVersion: 1, logicalId: "s", seedOrdinal: 0, queryScore: null }],
    targets: [],
    complete: true,
    truncationReason: null,
    nextCursor: null,
    workUnits: "0",
    degradationCodes: [],
    explanation: null,
  };
  assert.equal(validateGraphExpandResult(valid).schemaVersion, 2);

  for (const badVersion of [1, 3]) {
    assert.throws(
      () => validateGraphExpandResult({ ...valid, schemaVersion: badVersion }),
      (err: unknown) =>
        err instanceof GraphExpansionError &&
        err.reason === "unsupported_schema_version" &&
        err.fieldPath === "/schemaVersion",
    );
  }

  // Nested objects MUST reject schemaVersion: 2 (Option A scopes v2 strictly to root).
  assert.throws(
    () =>
      validateGraphExpandResult({
        ...valid,
        seeds: [{ schemaVersion: 2, logicalId: "s", seedOrdinal: 0, queryScore: null }],
      }),
    (err: unknown) =>
      err instanceof GraphExpansionError &&
      err.reason === "unsupported_schema_version" &&
      err.fieldPath === "/seeds/0/schemaVersion",
  );
  assert.throws(
    () =>
      validateGraphExpandResult({
        ...valid,
        targets: [
          {
            schemaVersion: 2,
            logicalId: "t",
            kind: "leaf",
            body: "b",
            writeCursor: "1",
            origin: {
              schemaVersion: 1,
              seedLogicalId: "s",
              seedOrdinal: 0,
              predecessorLogicalId: "s",
              targetLogicalId: "t",
              hopCount: 1,
              terminalEdgeKind: "link",
              terminalDirection: "outgoing",
            },
          },
        ],
      }),
    (err: unknown) =>
      err instanceof GraphExpansionError &&
      err.reason === "unsupported_schema_version" &&
      err.fieldPath === "/targets/0/schemaVersion",
  );
});
