// 0.8.20 Slice 5d (R-20-E4, design §4 item 9b) — `eraseSource` is a first-class
// SDK lifecycle verb, reachable with NO CLI on `PATH`.
//
// The gap this closes: `purge` addresses a GOVERNED node by `logicalId`, so
// anonymous content — rows written with no `logicalId` — was reachable by no
// SDK verb at all. The only erasure path was the operator CLI
// (`fathomdb recover --excise-source`), which an embedded SDK consumer may not
// have. A consumer holding a deletion obligation over anonymous content could
// therefore not discharge it.
//
// Cross-binding equivalence anchor: `src/python/tests/test_erase_source.py`
// asserts the SAME behaviour for the same inputs (Py ≡ TS, R-X-1).
//
// Test-design contract (design §3, Rule 1): an erasure witness must NOT be a
// `search()` call — both read paths gate on `canonical_nodes`, so a search
// assertion passes on the broken code. The witnesses here are the returned
// report counts (a second erase proves the first did not touch the other
// source) plus durability across a close/re-open. The raw-table assertions for
// the same erasure live in the engine suites, which have SQL access.

import test from "node:test";
import assert from "node:assert/strict";

import { createHash } from "node:crypto";
import { unlinkSync } from "node:fs";

import { Engine } from "../src/index.js";
import { ErasureIncompleteError, WriteValidationError } from "../src/errors.js";
import { freshDbPath } from "./helpers.js";

function anonymousNode(body: string, sourceId: string): object {
  // No `logicalId` — this is exactly the content `purge` cannot reach.
  return { kind: "doc", body, sourceId };
}

test("eraseSource erases anonymous content end-to-end without the CLI", async () => {
  const engine = await Engine.open(freshDbPath());
  try {
    await engine.write([
      anonymousNode("erasable alpha payload", "tenant-a"),
      anonymousNode("erasable beta payload", "tenant-a"),
      anonymousNode("retained gamma payload", "tenant-b"),
    ]);

    const report = await engine.eraseSource("tenant-a");
    assert.equal(report.sourceRef, "tenant-a");
    assert.equal(report.nodesExcised, 2, "both tenant-a rows must be erased, and ONLY those");
    assert.equal(report.completedPendingErasure, false);

    // Non-perturbation, asserted as a SECOND erase: its count proves tenant-b's
    // row still existed after the first call.
    const second = await engine.eraseSource("tenant-b");
    assert.equal(second.nodesExcised, 1, "the first erasure must not have touched tenant-b");
    assert.equal(second.completedPendingErasure, false);
  } finally {
    await engine.close();
  }
});

test("eraseSource addresses an embedded NUL sourceId exactly", async () => {
  const engine = await Engine.open(freshDbPath(), { useDefaultEmbedder: false });
  const sourceId = "tenant\0a";
  try {
    await engine.write([
      anonymousNode("nul source payload", sourceId),
      anonymousNode("other source payload", "tenant-a"),
    ]);
    const report = await engine.eraseSource(sourceId);
    assert.equal(report.sourceRef, sourceId);
    assert.equal(report.nodesExcised, 1);
    assert.equal((await engine.eraseSource(sourceId)).nodesExcised, 0);
    assert.equal((await engine.eraseSource("tenant-a")).nodesExcised, 1);
  } finally {
    await engine.close();
  }
});

test("eraseSource is idempotent (an absent source is a zero-count success)", async () => {
  const engine = await Engine.open(freshDbPath());
  try {
    await engine.write([anonymousNode("idempotence payload", "tenant-a")]);
    assert.equal((await engine.eraseSource("tenant-a")).nodesExcised, 1);
    // Retrying an interrupted erasure obligation must not throw.
    assert.equal((await engine.eraseSource("tenant-a")).nodesExcised, 0);
    assert.equal((await engine.eraseSource("never-written")).nodesExcised, 0);
  } finally {
    await engine.close();
  }
});

test("eraseSource succeeds after correction and keeps requested-bucket counts", async () => {
  const engine = await Engine.open(freshDbPath());
  try {
    await engine.actuate({
      schemaVersion: 1,
      operationId: "erase-correction-seed",
      operations: [
        {
          type: "put_canonical_node",
          record: {
            kind: "doc",
            body: "correction original body",
            sourceId: "correction-bucket",
            logicalId: "correction-source",
            provenance: {
              schemaVersion: 1,
              role: "canonical",
              artifactRevisionId: "correction-source-r1",
              sourceVersionId: "correction-source-v1",
            },
          },
        },
      ],
    });
    // A registered derived dependent makes the correction admit completed
    // closures that the correction receipt references; without it the
    // erasure ordering defect is unreachable.
    await engine.write([
      {
        kind: "fact",
        body: "correction derived body",
        sourceId: "correction-bucket",
        logicalId: "correction-derived",
        provenance: {
          schemaVersion: 1,
          role: "derived",
          artifactRevisionId: "correction-derived-r1",
          sourceVersionId: "correction-source-v1",
          sourceRevisionId: "correction-source-r1",
          sourceLocator: { kind: "whole_body" },
          canonicalSourceHash: {
            algorithm: "sha256",
            digestHex: createHash("sha256").update("correction original body").digest("hex"),
          },
        },
      },
    ]);
    await engine.registerSourceDependency({
      schemaVersion: 1,
      dependencyId: "correction-dependency",
      sourceRevisionId: "correction-source-r1",
      derivedRevisionId: "correction-derived-r1",
    });
    const receipt = await engine.actuate({
      schemaVersion: 1,
      operationId: "erase-correction-replace",
      operations: [
        {
          type: "transition_lifecycle",
          logicalId: "correction-source",
          expectedCurrentRevisionId: "correction-source-r1",
          toState: "deleted",
          reason: "corrected",
        },
        {
          type: "put_canonical_node",
          record: {
            kind: "doc",
            body: "correction replacement body",
            sourceId: "correction-bucket",
            logicalId: "correction-source",
            provenance: {
              schemaVersion: 1,
              role: "canonical",
              artifactRevisionId: "correction-source-r2",
              sourceVersionId: "correction-source-v2",
            },
          },
        },
      ],
    });
    assert.ok(receipt.closureOperationIds.length > 0);
    const report = await engine.eraseSource("correction-bucket");
    assert.equal(report.sourceRef, "correction-bucket");
    assert.equal(report.nodesExcised, 3);
  } finally {
    await engine.close();
  }
});

test("eraseSource maps a postcommit incomplete result", async () => {
  const dbPath = freshDbPath();
  const sink = `${dbPath}.telemetry.jsonl`;
  const engine = await Engine.open(dbPath);
  try {
    await engine.enableTelemetry(sink);
    await engine.write([{ kind: "doc", body: "mapped incomplete body", sourceId: "mapped" }]);
    await engine.search("mapped incomplete");
    unlinkSync(sink);
    await assert.rejects(
      engine.eraseSource("mapped"),
      (error: unknown) =>
        error instanceof ErasureIncompleteError && error.stage === "telemetry_redaction",
    );
  } finally {
    await engine.close();
  }
});

// The engine's reserved namespace is reachable ONLY through the CLI recovery
// seam. A caller able to erase `_legacy:pre-0.8.20` through the governed verb
// could wipe every pre-0.8.20 anonymous row in a single call.
for (const sourceId of ["", "   ", "_engine:coverage", "_legacy:pre-0.8.20"]) {
  test(`eraseSource rejects empty or reserved sourceId ${JSON.stringify(sourceId)}`, async () => {
    const engine = await Engine.open(freshDbPath());
    try {
      await assert.rejects(
        () => engine.eraseSource(sourceId),
        (err: unknown) => {
          assert.ok(err instanceof WriteValidationError);
          return true;
        },
      );
    } finally {
      await engine.close();
    }
  });
}

test("eraseSources erases a multi-source batch and preserves unrelated sources", async () => {
  const engine = await Engine.open(freshDbPath());
  try {
    const nulSource = "tenant\u0000batch";
    await engine.write([
      { kind: "doc", body: "alphaquartz secret payload", sourceId: "batch-a" },
      { kind: "doc", body: "nulcobalt secret payload", sourceId: nulSource },
      { kind: "doc", body: "survivorjade retained record", sourceId: "batch-keep" },
    ]);

    const empty = await engine.eraseSources([]);
    assert.equal(empty.nodesExcised, 0);
    assert.equal(empty.sourceRef, "");

    await assert.rejects(
      () => engine.eraseSources(["batch-a", "_engine:forbidden"]),
      (err: unknown) => err instanceof WriteValidationError,
    );
    assert.equal((await engine.search("alphaquartz")).results.length, 1);

    const report = await engine.eraseSources([nulSource, "batch-a", "batch-a"]);
    assert.ok(report.sourceRef.startsWith("batch:2:"));
    assert.equal(report.nodesExcised, 2);
    assert.equal(report.edgesExcised, 0);
    assert.equal((await engine.search("alphaquartz")).results.length, 0);
    assert.equal((await engine.search("nulcobalt")).results.length, 0);
    assert.equal((await engine.search("survivorjade")).results.length, 1);

    const repeat = await engine.eraseSources(["batch-a", nulSource]);
    assert.equal(repeat.sourceRef, report.sourceRef);
    assert.equal(repeat.nodesExcised, 0);
  } finally {
    await engine.close();
  }
});
