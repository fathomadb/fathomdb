// 0.8.36 Slice 60 TypeScript SDK regression tests:
// - setSlowThresholdMs accepts u64 safe integers > u32::MAX (e.g. 2**32 + 100) and
//   rejects negative, NaN, Infinity, non-integer, and unsafe integers.
// - FDB_ENGINE envelope maps to base FathomDbError (not StorageError).
// - Slice 52: > 2 MiB canonical row erases cleanly via eraseSource and purge, and
//   ErasureIncompleteError preserves stage === "physical_admission" with payload-free
//   detail and zero rows deleted.
// - Schema 41 Path A: > 8 (10) Filterable node projections queried on the 9th and 10th
//   attributes via search and searchTextOnly.

import test from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";

import { Engine, read } from "../src/index.js";
import {
  ErasureIncompleteError,
  FathomDbError,
  StorageError,
  rethrowTyped,
} from "../src/errors.js";
import { freshDbPath } from "./helpers.js";

test("setSlowThresholdMs accepts values above u32::MAX and rejects invalid numbers", async () => {
  const engine = await Engine.open(freshDbPath(), { useDefaultEmbedder: false });
  try {
    engine.setSlowThresholdMs(0);
    engine.setSlowThresholdMs(2 ** 32 + 100);
    engine.setSlowThresholdMs(Number.MAX_SAFE_INTEGER);

    for (const bad of [-1, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
      assert.throws(
        () => engine.setSlowThresholdMs(bad),
        RangeError,
        `expected RangeError for slowThresholdMs=${String(bad)}`,
      );
    }
  } finally {
    await engine.close();
  }
});

test("FDB_ENGINE envelope maps to base FathomDbError rather than StorageError", () => {
  const env = JSON.stringify({ code: "FDB_ENGINE", message: "operator-only variant", payload: null });
  assert.throws(
    () => rethrowTyped(new Error(env)),
    (err: unknown) => {
      assert.ok(err instanceof FathomDbError);
      assert.equal(err instanceof StorageError, false);
      assert.equal(err.message, "operator-only variant");
      return true;
    },
  );
});

test("Slice 52: > 2 MiB canonical row erases cleanly via eraseSource and purge", async () => {
  const dbPath = freshDbPath();
  const hugeBody = "x".repeat((2 << 20) + 128);
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await engine.write([
      {
        kind: "doc",
        body: hugeBody,
        sourceId: "src-huge-erase",
        logicalId: "huge-erase-id",
      },
      {
        kind: "doc",
        body: hugeBody,
        sourceId: "src-huge-purge",
        logicalId: "huge-purge-id",
      },
    ]);

    const report = await engine.eraseSource("src-huge-erase");
    assert.equal(report.nodesExcised, 1);
    assert.equal(await read.get(engine, "huge-erase-id"), null);

    await engine.transition("huge-purge-id", "deleted", "retire large row");
    await engine.purge("huge-purge-id");
    assert.equal(await read.get(engine, "huge-purge-id"), null);
  } finally {
    await engine.close();
  }
});

test("Slice 52: physical_admission refusal preserves stage and payload-free detail", async () => {
  const dbPath = freshDbPath();
  const init = await Engine.open(dbPath, { useDefaultEmbedder: false });
  await init.close();

  // Seed 16,385 rows for one source (> MAX_TARGET_CURSORS = 16,384) to trigger
  // the real pre-delete physical_admission refusal path.
  const db = new DatabaseSync(dbPath);
  try {
    db.exec("BEGIN IMMEDIATE");
    const stmt = db.prepare(
      "INSERT INTO canonical_nodes(write_cursor, scope, kind, row_kind, logical_id, source_id, body, state) " +
        "VALUES(?, '', 'doc', 'leaf', ?, 'src-secret-over-cap', 'secret-payload-body', 'active')",
    );
    for (let cursor = 1; cursor <= 16_385; cursor++) {
      stmt.run(cursor, `lid-${cursor}`);
    }
    db.exec("COMMIT");
  } finally {
    db.close();
  }

  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await assert.rejects(
      () => engine.eraseSource("src-secret-over-cap"),
      (err: unknown) => {
        assert.ok(err instanceof ErasureIncompleteError, `expected ErasureIncompleteError, got ${String(err)}`);
        assert.equal(err.stage, "physical_admission");
        assert.ok(err.detail.includes("limit=target_cursors"), err.detail);
        assert.ok(err.detail.includes("measured=16385"), err.detail);
        assert.ok(err.detail.includes("cap=16384"), err.detail);
        assert.equal(err.detail.includes("src-secret-over-cap"), false, err.detail);
        assert.equal(err.detail.includes("secret-payload-body"), false, err.detail);
        return true;
      },
    );
  } finally {
    await engine.close();
  }

  const verify = new DatabaseSync(dbPath);
  try {
    const row = verify
      .prepare("SELECT count(*) AS c FROM canonical_nodes WHERE source_id='src-secret-over-cap'")
      .get() as { c: number };
    assert.equal(row.c, 16_385);
  } finally {
    verify.close();
  }
});

test("Schema 41 Path A: > 8 (10) Filterable attributes work on search and searchTextOnly", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    const specs = Array.from({ length: 10 }, (_, idx) => ({
      name: `attr_${String(idx + 1).padStart(2, "0")}`,
      roles: ["filterable" as const],
      fts: false,
      vector: false,
    }));
    await engine.configureProjections(specs);

    const commonAttrs: Record<string, string> = {};
    for (let i = 1; i <= 8; i++) {
      commonAttrs[`attr_${String(i).padStart(2, "0")}`] = `a${i}`;
    }
    await engine.write([
      {
        kind: "doc",
        logicalId: "doc-match",
        body: JSON.stringify({
          text: "pathats river target",
          ...commonAttrs,
          attr_09: "ninth_match",
          attr_10: "tenth_match",
        }),
        sourceId: "test:path-a-10-ts",
      },
      {
        kind: "doc",
        logicalId: "doc-other",
        body: JSON.stringify({
          text: "pathats river distractor",
          ...commonAttrs,
          attr_09: "ninth_other",
          attr_10: "tenth_other",
        }),
        sourceId: "test:path-a-10-ts",
      },
    ]);

    const cases: [string, string][][] = [
      [["attr_09", "ninth_match"]],
      [["attr_10", "tenth_match"]],
      [
        ["attr_09", "ninth_match"],
        ["attr_10", "tenth_match"],
      ],
    ];
    for (const attributes of cases) {
      const searchRes = await engine.search("pathats", { attributes });
      const textRes = await engine.searchTextOnly("pathats", { filter: { attributes } });
      assert.deepEqual(
        searchRes.results.map((h) => h.id),
        [{ space: "logical", value: "doc-match" }],
      );
      assert.deepEqual(
        textRes.results.map((h) => h.id),
        [{ space: "logical", value: "doc-match" }],
      );
    }

    const missAttrs: [string, string][] = [
      ["attr_09", "ninth_match"],
      ["attr_10", "tenth_other"],
    ];
    assert.deepEqual((await engine.search("pathats", { attributes: missAttrs })).results, []);
    assert.deepEqual((await engine.searchTextOnly("pathats", { filter: { attributes: missAttrs } })).results, []);
  } finally {
    await engine.close();
  }
});
