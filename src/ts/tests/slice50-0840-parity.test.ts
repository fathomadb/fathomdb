import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { execFileSync } from "node:child_process";

import {
  ActuationError,
  Engine,
  InvalidArgumentError,
  read,
  type ActuationBatchV1,
  type ActuationOperationV1,
  type CompactReport,
  type VectorRetentionMode,
} from "../src/index.js";
import { freshDbPath } from "./helpers.js";

function sha256Hex(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

test("vectorRetention open/reopen/mismatch and invalid config values", async () => {
  const defaultPath = freshDbPath();
  {
    const engine = await Engine.open(defaultPath);
    try {
      const mode: VectorRetentionMode = engine.vectorRetention();
      assert.equal(mode, "all_revisions");
    } finally {
      await engine.close();
    }
  }
  {
    const reopened = await Engine.open(defaultPath);
    try {
      assert.equal(reopened.vectorRetention(), "all_revisions");
    } finally {
      await reopened.close();
    }
  }
  await assert.rejects(
    () => Engine.open(defaultPath, { engineConfig: { vectorRetention: "active_only" } }),
    (err: unknown) => err instanceof InvalidArgumentError,
  );

  const activeOnlyPath = freshDbPath();
  {
    const engine = await Engine.open(activeOnlyPath, {
      engineConfig: { vectorRetention: "active_only" },
    });
    try {
      assert.equal(engine.vectorRetention(), "active_only");
      assert.equal(engine.config.vectorRetention, "active_only");
    } finally {
      await engine.close();
    }
  }
  // Omitted on rw and ro reopen honors persisted active_only.
  {
    const reopened = await Engine.open(activeOnlyPath);
    try {
      assert.equal(reopened.vectorRetention(), "active_only");
    } finally {
      await reopened.close();
    }
  }
  {
    const ro = await Engine.openReadonly(activeOnlyPath);
    try {
      assert.equal(ro.isReadonly, true);
      assert.equal(ro.vectorRetention(), "active_only");
    } finally {
      await ro.close();
    }
  }
  // Matching explicit active_only succeeds; mismatched all_revisions fails closed.
  {
    const explicit = await Engine.open(activeOnlyPath, {
      engineConfig: { vectorRetention: "active_only" },
    });
    try {
      assert.equal(explicit.vectorRetention(), "active_only");
    } finally {
      await explicit.close();
    }
  }
  await assert.rejects(
    () => Engine.open(activeOnlyPath, { engineConfig: { vectorRetention: "all_revisions" } }),
    (err: unknown) => err instanceof InvalidArgumentError,
  );

  // Invalid config strings rejected before touching disk.
  const neverPath = freshDbPath();
  await assert.rejects(
    () =>
      Engine.open(neverPath, {
        engineConfig: { vectorRetention: "ACTIVE_ONLY" as VectorRetentionMode },
      }),
    (err: unknown) => err instanceof TypeError,
  );
  assert.equal(existsSync(neverPath), false);
});

test("compact reports vectorChunksCompacted on sparse ActiveOnly store", async () => {
  const path = freshDbPath();
  {
    const engine = await Engine.open(path, {
      engineConfig: { vectorRetention: "active_only" },
    });
    try {
      const clean: CompactReport = await engine.compact(64);
      assert.equal(clean.vectorChunksCompacted, 0);
    } finally {
      await engine.close();
    }
  }

  // Insert one valid 4-slot chunk with 1 live / 3 dead (75% dead >= 25%) via python3 sqlite3.
  const py = process.env.PYTHON ?? (process.platform === "win32" ? "python" : "python3");
  execFileSync(
    py,
    [
      "-c",
      `import sqlite3, struct, sys
db = sys.argv[1]
conn = sqlite3.connect(db)
dim = conn.execute("SELECT dimension FROM _fathomdb_embedder_profiles WHERE profile = 'default'").fetchone()[0]
bin_bytes = (dim + 7) // 8
row_count = 4
rowids = struct.pack("<4q", 101, 102, 103, 104)
bin_blob = bytes([0xAA]) * (row_count * bin_bytes)
active_mask = bytes([0x01])
lifecycle_blob = bytes([0] * row_count)
valid_from_blob = struct.pack("<4q", 0, 0, 0, 0)
valid_until_blob = struct.pack("<4q", (1 << 63) - 1, (1 << 63) - 1, (1 << 63) - 1, (1 << 63) - 1)
created_at_blob = struct.pack("<4q", 10, 20, 30, 40)
statuses_blob = bytes(row_count * 2)
cur = conn.execute(
  "INSERT INTO _fathomdb_vector_chunks(scope, kind, source_type, row_count, live_count, active_head_count, min_valid_from, max_valid_until, min_created_at, max_created_at, rowids_blob, bin_blob, active_mask, lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob, statuses_blob, quant_factors_blob) VALUES ('', 'note', 'node', 4, 1, 1, 0, ?, 10, 40, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
  ((1 << 63) - 1, rowids, bin_blob, active_mask, lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob, statuses_blob),
)
conn.execute("INSERT INTO _fathomdb_vector_row_loc(rowid, chunk_id, slot, created_at, status) VALUES (101, ?, 0, 10, '')", (cur.lastrowid,))
conn.commit()
conn.close()
`,
      path,
    ],
    { encoding: "utf8" },
  );

  const engine = await Engine.open(path);
  try {
    assert.equal(engine.vectorRetention(), "active_only");
    const rep = await engine.compact(64);
    assert.equal(rep.vectorChunksCompacted, 1);
    const rep2 = await engine.compact(64);
    assert.equal(rep2.vectorChunksCompacted, 0);
  } finally {
    await engine.close();
  }
});

test("activate_staged_source cutover, requireEmbedded refusal, and ActuationError validation", async () => {
  const path = freshDbPath();
  const engine = await Engine.open(path);
  try {
    await engine.configureProjections([
      {
        name: "chunk_vec",
        roles: ["searchable"],
        fts: false,
        vector: true,
        vectorKinds: ["chunk"],
        entityClass: "node",
      },
    ]);

    const v1ParentBody = "ts parent v1 alpha overview";
    const v2ParentBody = "ts parent v2 beta replacement";
    await engine.write([
      {
        kind: "document",
        body: v1ParentBody,
        sourceId: "src:v1",
        logicalId: "doc:v1",
        state: "active",
        provenance: {
          schemaVersion: 1,
          role: "canonical",
          artifactRevisionId: "rev:doc:v1",
          sourceVersionId: "ver:v1",
        },
      },
      {
        kind: "chunk",
        body: "ts chunk v1 alpha detail",
        sourceId: "src:v1",
        logicalId: "chunk:v1:0",
        state: "active",
        provenance: {
          schemaVersion: 1,
          role: "derived",
          artifactRevisionId: "rev:chunk:v1:0",
          sourceVersionId: "ver:v1",
          sourceRevisionId: "rev:doc:v1",
          sourceLocator: { kind: "whole_body" },
          canonicalSourceHash: { algorithm: "sha256", digestHex: sha256Hex(v1ParentBody) },
        },
      },
    ]);
    await engine.registerSourceDependency({
      schemaVersion: 1,
      dependencyId: "dep:v1:0",
      sourceRevisionId: "rev:doc:v1",
      derivedRevisionId: "rev:chunk:v1:0",
    });

    await engine.write([
      {
        kind: "document",
        body: v2ParentBody,
        sourceId: "src:v2",
        logicalId: "doc:v2",
        state: "pending",
        provenance: {
          schemaVersion: 1,
          role: "canonical",
          artifactRevisionId: "rev:doc:v2",
          sourceVersionId: "ver:v2",
        },
      },
      {
        kind: "chunk",
        body: "ts chunk v2 beta detail",
        sourceId: "src:v2",
        logicalId: "chunk:v2:0",
        state: "pending",
        provenance: {
          schemaVersion: 1,
          role: "derived",
          artifactRevisionId: "rev:chunk:v2:0",
          sourceVersionId: "ver:v2",
          sourceRevisionId: "rev:doc:v2",
          sourceLocator: { kind: "whole_body" },
          canonicalSourceHash: { algorithm: "sha256", digestHex: sha256Hex(v2ParentBody) },
        },
      },
    ]);
    await engine.registerSourceDependency({
      schemaVersion: 1,
      dependencyId: "dep:v2:0",
      sourceRevisionId: "rev:doc:v2",
      derivedRevisionId: "rev:chunk:v2:0",
    });

    // Validation errors map strictly to ActuationError with exact reason & fieldPath.
    await assert.rejects(
      () =>
        engine.actuate({
          schemaVersion: 1,
          operationId: "ts-act-null",
          operations: [
            {
              type: "activate_staged_source",
              stagedLogicalId: "doc:v2",
              expectedStagedRevisionId: "rev:doc:v2",
              requireEmbedded: null as unknown as boolean,
            },
          ],
        }),
      (err: unknown) =>
        err instanceof ActuationError &&
        err.reason === "field_type_invalid" &&
        err.fieldPath === "/operations/0/requireEmbedded",
    );

    await assert.rejects(
      () =>
        engine.actuate({
          schemaVersion: 1,
          operationId: "ts-act-unpaired",
          operations: [
            {
              type: "activate_staged_source",
              stagedLogicalId: "doc:v2",
              expectedStagedRevisionId: "rev:doc:v2",
              supersedeLogicalId: "doc:v1",
            },
          ],
        }),
      (err: unknown) =>
        err instanceof ActuationError &&
        err.reason === "field_missing" &&
        err.fieldPath === "/operations/0/expectedSupersededRevisionId",
    );

    await assert.rejects(
      () =>
        engine.actuate({
          schemaVersion: 1,
          operationId: "ts-act-unknown",
          operations: [
            {
              type: "activate_staged_source",
              stagedLogicalId: "doc:v2",
              expectedStagedRevisionId: "rev:doc:v2",
              bogusKey: true,
            } as unknown as ActuationOperationV1,
          ],
        }),
      (err: unknown) =>
        err instanceof ActuationError &&
        err.reason === "unknown_field" &&
        err.fieldPath === "/operations/0/bogusKey",
    );

    // Default requireEmbedded=true refuses unembedded vector-enrolled staged chunk.
    const refusedReq: ActuationBatchV1 = {
      schemaVersion: 1,
      operationId: "ts-cutover-refused",
      operations: [
        {
          type: "activate_staged_source",
          stagedLogicalId: "doc:v2",
          expectedStagedRevisionId: "rev:doc:v2",
          supersedeLogicalId: "doc:v1",
          expectedSupersededRevisionId: "rev:doc:v1",
        },
      ],
    };
    const refused = await engine.actuate(refusedReq);
    assert.equal(refused.outcome, "refused");
    assert.equal(refused.refusedOperationIndex, 0);
    assert.equal(refused.refusedFieldPath, "/operations/0/requireEmbedded");
    assert.ok(refused.reasonCodes.includes("lifecycle_refused"));

    // requireEmbedded=false commits cutover and supersedes doc:v1.
    const committed = await engine.actuate({
      schemaVersion: 1,
      operationId: "ts-cutover-relaxed",
      operations: [
        {
          type: "activate_staged_source",
          stagedLogicalId: "doc:v2",
          expectedStagedRevisionId: "rev:doc:v2",
          supersedeLogicalId: "doc:v1",
          expectedSupersededRevisionId: "rev:doc:v1",
          reason: "ts-sdk-cutover",
          requireEmbedded: false,
        },
      ],
    });
    assert.ok(
      committed.outcome === "committed" || committed.outcome === "committed_closure_pending",
    );
    assert.deepEqual(committed.affectedRevisionIds, ["rev:doc:v2", "rev:doc:v1"]);
    assert.notEqual(await read.get(engine, "doc:v2"), null);
    assert.notEqual(await read.get(engine, "chunk:v2:0"), null);
    assert.equal(await read.get(engine, "doc:v1"), null);
    assert.notEqual(await read.get(engine, "doc:v1", { includeSuperseded: true }), null);
  } finally {
    await engine.close();
  }
});
