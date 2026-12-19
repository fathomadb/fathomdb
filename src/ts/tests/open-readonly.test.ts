// Slice 30 (S30-AC-1) — TypeScript Engine.openReadonly & isReadonly tests.

import test from "node:test";
import assert from "node:assert/strict";
import { existsSync } from "node:fs";

import {
  DatabaseNotFoundError,
  Engine,
  InvalidArgumentError,
  ReadOnlyError,
  read,
} from "../src/index.js";
import { freshDbPath } from "./helpers.js";

test("Engine.openReadonly coexists with active writer and refuses writes", async () => {
  const dbPath = freshDbPath();
  const writer = await Engine.open(dbPath);
  try {
    assert.equal(writer.isReadonly, false);
    await writer.write([
      {
        kind: "doc",
        body: "initial ts body",
        sourceId: "ts-ro:test",
        logicalId: "doc:1",
      },
    ]);

    const reader = await Engine.openReadonly(dbPath);
    try {
      assert.equal(reader.isReadonly, true);
      const first = await read.get(reader, "doc:1");
      assert.ok(first !== null);
      assert.equal(first.body, "initial ts body");

      // External writer commits another row; reader observes it live.
      await writer.write([
        {
          kind: "doc",
          body: "second ts body",
          sourceId: "ts-ro:test",
          logicalId: "doc:2",
        },
      ]);
      const second = await read.get(reader, "doc:2");
      assert.ok(second !== null);
      assert.equal(second.body, "second ts body");

      await assert.rejects(
        () =>
          reader.write([
            {
              kind: "doc",
              body: "blocked",
              sourceId: "ts-ro:test",
              logicalId: "doc:3",
            },
          ]),
        ReadOnlyError,
      );

      // Explicit createIfMissing: false is accepted on an existing store.
      const reader2 = await Engine.openReadonly(dbPath, { createIfMissing: false });
      try {
        assert.equal(reader2.isReadonly, true);
        await reader2.drain(1000);
      } finally {
        await reader2.close();
      }

      await reader.drain(1000);
    } finally {
      await reader.close();
    }
  } finally {
    await writer.close();
  }
});

test("Engine.openReadonly preserves TypeError before InvalidArgumentError option precedence", async () => {
  const missing = freshDbPath();

  // TypeError on wrong JS types BEFORE InvalidArgumentError on disallowed values.
  await assert.rejects(
    () => Engine.openReadonly(missing, null as unknown as Record<string, unknown>),
    TypeError,
  );
  await assert.rejects(
    () => Engine.openReadonly(missing, [] as unknown as Record<string, unknown>),
    TypeError,
  );
  await assert.rejects(
    () => Engine.openReadonly(missing, 123 as unknown as Record<string, unknown>),
    TypeError,
  );
  await assert.rejects(
    () =>
      Engine.openReadonly(missing, {
        useDefaultEmbedder: "yes" as unknown as boolean,
      }),
    TypeError,
  );
  await assert.rejects(
    () =>
      Engine.openReadonly(missing, {
        createIfMissing: "yes" as unknown as boolean,
      }),
    TypeError,
  );
  await assert.rejects(
    () =>
      Engine.openReadonly(missing, {
        migrate: 1 as unknown as boolean,
      }),
    TypeError,
  );
  await assert.rejects(
    () =>
      Engine.openReadonly(missing, {
        migrateBackupDir: 123 as unknown as string,
      }),
    TypeError,
  );

  // InvalidArgumentError on well-typed disallowed write/migrate or unknown options.
  await assert.rejects(
    () =>
      Engine.openReadonly(missing, {
        unknownKey: 1,
      } as unknown as Record<string, unknown>),
    InvalidArgumentError,
  );
  await assert.rejects(
    () => Engine.openReadonly(missing, { createIfMissing: true }),
    InvalidArgumentError,
  );
  await assert.rejects(
    () => Engine.openReadonly(missing, { migrate: true }),
    InvalidArgumentError,
  );
  await assert.rejects(
    () => Engine.openReadonly(missing, { migrateBackupDir: "/tmp/bak" }),
    InvalidArgumentError,
  );

  assert.equal(existsSync(missing), false);
  assert.equal(existsSync(`${missing}.rlock`), false);
});

test("Engine.openReadonly on missing path rejects with DatabaseNotFoundError and zero sidecars", async () => {
  const missing = freshDbPath();
  await assert.rejects(() => Engine.openReadonly(missing), DatabaseNotFoundError);
  assert.equal(existsSync(missing), false);
  assert.equal(existsSync(`${missing}.rlock`), false);
  assert.equal(existsSync(`${missing}.lock`), false);
});
