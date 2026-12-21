// Slice 58 (EXT-P1-01): TypeScript SDK `eraseSources` strict array & element
// type validation regression tests. Uses `useDefaultEmbedder: false` for
// offline deterministic execution.

import test from "node:test";
import assert from "node:assert/strict";

import { Engine, WriteValidationError, read } from "../src/index.js";
import { freshDbPath } from "./helpers.js";

test("EXT-P1-01: eraseSources rejects scalar strings, non-array iterables, and non-string elements without erasing data", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await engine.write([
      { kind: "doc", body: "source a body", sourceId: "a", logicalId: "node-a" },
      { kind: "doc", body: "source b body", sourceId: "b", logicalId: "node-b" },
      { kind: "doc", body: "source ab body", sourceId: "ab", logicalId: "node-ab" },
    ]);

    // Passing a scalar string "ab" must NOT iterate into ["a", "b"] and erase them.
    await assert.rejects(
      () => engine.eraseSources("ab" as unknown as readonly string[]),
      (err: unknown) => err instanceof TypeError,
      "scalar string must throw TypeError",
    );

    // Passing a non-array iterable Set must also throw TypeError.
    await assert.rejects(
      () => engine.eraseSources(new Set(["a"]) as unknown as readonly string[]),
      (err: unknown) => err instanceof TypeError,
      "Set iterable must throw TypeError",
    );

    // Passing an array containing a non-string element must throw TypeError before any erasure.
    await assert.rejects(
      () => engine.eraseSources([123] as unknown as readonly string[]),
      (err: unknown) => err instanceof TypeError,
      "non-string array element must throw TypeError",
    );
    await assert.rejects(
      () => engine.eraseSources(["a", 123] as unknown as readonly string[]),
      (err: unknown) => err instanceof TypeError,
      "mixed array with non-string element must throw TypeError before erasing earlier elements",
    );

    // All three seeded sources MUST remain completely intact.
    assert.equal((await read.get(engine, "node-a"))?.body, "source a body");
    assert.equal((await read.get(engine, "node-b"))?.body, "source b body");
    assert.equal((await read.get(engine, "node-ab"))?.body, "source ab body");

    // Empty string inside a valid array preserves WriteValidationError parity with eraseSource("").
    await assert.rejects(
      () => engine.eraseSource(""),
      (err: unknown) => err instanceof WriteValidationError,
      "eraseSource('') throws WriteValidationError",
    );
    await assert.rejects(
      () => engine.eraseSources([""]),
      (err: unknown) => err instanceof WriteValidationError,
      "eraseSources(['']) must match eraseSource('') with WriteValidationError",
    );

    // Valid array ["ab"] erases ONLY "ab", leaving "a" and "b" intact.
    const report = await engine.eraseSources(["ab"]);
    assert.ok(report.nodesExcised >= 1);
    assert.equal(await read.get(engine, "node-ab"), null);
    assert.equal((await read.get(engine, "node-a"))?.body, "source a body");
    assert.equal((await read.get(engine, "node-b"))?.body, "source b body");
  } finally {
    await engine.close();
  }
});
