import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, statSync, unlinkSync } from "node:fs";

import {
  ClosingError,
  Engine,
  InvalidArgumentError,
  type EngineConfig,
  type WalReplicationMode,
} from "../src/index.js";
import { freshDbPath } from "./helpers.js";

test("Slice 40: walReplicationMode GDPR fail-closed guard and Engine.status() WAL gauge", async () => {
  const freshNone = freshDbPath();
  await assert.rejects(
    Engine.open(freshNone, {
      engineConfig: { walReplicationMode: "external_litestream" },
    }),
    InvalidArgumentError,
  );
  assert.equal(existsSync(freshNone), false);
  assert.equal(existsSync(`${freshNone}.lock`), false);
  assert.equal(existsSync(`${freshNone}.rlock`), false);

  const freshAuto = freshDbPath();
  await assert.rejects(
    Engine.open(freshAuto, {
      engineConfig: {
        physicalErasurePolicy: "autonomous",
        walReplicationMode: "external_litestream",
      },
    }),
    InvalidArgumentError,
  );
  assert.equal(existsSync(freshAuto), false);

  const existingAuto = freshDbPath();
  const autoEngine = await Engine.open(existingAuto, {
    engineConfig: { schedulerRuntimeThreads: 1 },
  });
  await autoEngine.close();
  if (existsSync(`${existingAuto}.rlock`)) {
    unlinkSync(`${existingAuto}.rlock`);
  }
  await assert.rejects(
    Engine.open(existingAuto, {
      engineConfig: { walReplicationMode: "external_litestream" },
    }),
    InvalidArgumentError,
  );
  await assert.rejects(
    Engine.openReadonly(existingAuto, {
      engineConfig: { walReplicationMode: "external_litestream" },
    }),
    InvalidArgumentError,
  );
  assert.equal(existsSync(`${existingAuto}.rlock`), false);

  const badValPath = freshDbPath();
  await assert.rejects(
    Engine.open(badValPath, {
      engineConfig: { walReplicationMode: "litestream" as unknown as WalReplicationMode } as EngineConfig,
    }),
    TypeError,
  );
  assert.equal(existsSync(badValPath), false);

  const goodPath = freshDbPath();
  const engine = await Engine.open(goodPath, {
    engineConfig: {
      physicalErasurePolicy: "explicit_maintenance",
      walReplicationMode: "external_litestream",
      schedulerRuntimeThreads: 1,
    },
  });
  try {
    assert.equal(engine.config.walReplicationMode, "external_litestream");
    await engine.write([
      {
        type: "node",
        kind: "doc",
        body: "x".repeat(8192),
        sourceId: "ts-s40:src",
        logicalId: "doc:ts-s40",
      },
    ]);
    const st = await engine.status();
    assert.equal(st.walExists, true);
    assert.equal(st.walBytes, statSync(`${goodPath}-wal`).size);
    assert.ok(st.walBytes > 0);
    assert.equal(st.walWarningThresholdBytes, 64 * 1024 * 1024);
    assert.equal(st.walGrowthWarning, false);
    assert.equal(st.walReplicationMode, "external_litestream");
    assert.equal(st.isReadonly, false);

    const ro = await Engine.openReadonly(goodPath, {
      engineConfig: { walReplicationMode: "external_litestream" },
    });
    try {
      const roSt = await ro.status();
      assert.equal(roSt.isReadonly, true);
      assert.equal(roSt.walReplicationMode, "external_litestream");
      assert.equal(roSt.walBytes, st.walBytes);
    } finally {
      await ro.close();
    }
  } finally {
    await engine.close();
  }

  await assert.rejects(engine.status(), ClosingError);
});
