// 0.8.34 Slice 20 (HITL-1) + 0.8.36 H2 TypeScript opt-in `Engine.open(..., { migrate, migrateBackupDir })` tests.

import test from "node:test";
import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  DatabaseLockedError,
  Engine,
  IncompatibleSchemaVersionError,
  StorageError,
} from "../src/index.js";

const __dirname = dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = resolve(__dirname, "../../../../dev/fixtures");
const GOLDEN_V37 = join(FIXTURES_DIR, "golden-0.8.30-schema37.sqlite");
const GOLDEN_V39 = join(FIXTURES_DIR, "golden-0.8.32-schema39.sqlite");
const GOLDEN_V40 = join(FIXTURES_DIR, "golden-0.8.35-schema40.sqlite");

test("Engine.open defaults to CurrentOnly refusal and migrate=true requires migrateBackupDir", async () => {
  const dir = mkdtempSync(join(tmpdir(), "fathomdb-ts-migrate-refuse-"));
  const db = join(dir, "golden40.sqlite");
  copyFileSync(GOLDEN_V40, db);

  await assert.rejects(
    () => Engine.open(db),
    (err: unknown) => err instanceof IncompatibleSchemaVersionError,
  );

  await assert.rejects(
    () => Engine.open(db, { migrate: true }),
    (err: unknown) => err instanceof StorageError,
  );
});

test("Engine.open with migrate=true refuses legacy vec0 stores (H2) and is a no-op on Schema 41", async () => {
  const dir = mkdtempSync(join(tmpdir(), "fathomdb-ts-migrate-h2-"));
  const backupDir = join(dir, "backups");

  for (const [label, fixture] of [
    ["v37", GOLDEN_V37],
    ["v39", GOLDEN_V39],
    ["v40", GOLDEN_V40],
  ] as const) {
    const db = join(dir, `${label}.sqlite`);
    copyFileSync(fixture, db);
    const before = readFileSync(db);
    await assert.rejects(
      () => Engine.open(db, { migrate: true, migrateBackupDir: backupDir }),
      (err: unknown) =>
        err instanceof IncompatibleSchemaVersionError &&
        String(err).includes("fathomdb migrate"),
    );
    assert.deepEqual(readFileSync(db), before);
    assert.equal(existsSync(backupDir), false);
  }

  const db41 = join(dir, "current41.sqlite");
  const created = await Engine.open(db41);
  try {
    const report = created.openReport();
    assert.equal(report.schemaVersionBefore, 0);
    assert.equal(report.schemaVersionAfter, 41);
  } finally {
    await created.close();
  }

  const reopened = await Engine.open(db41, { migrate: true, migrateBackupDir: backupDir });
  try {
    const report = reopened.openReport();
    assert.equal(report.schemaVersionBefore, 41);
    assert.equal(report.schemaVersionAfter, 41);
    assert.equal(report.migrationSteps.length, 0);
  } finally {
    await reopened.close();
  }
  assert.equal(existsSync(backupDir), false);
});

test("Engine.open with migrate=true rejects empty backup dir, parent collision, and locked DB", async () => {
  const dir = mkdtempSync(join(tmpdir(), "fathomdb-ts-migrate-neg-"));
  const db = join(dir, "schema41_neg.sqlite");
  const init = await Engine.open(db);
  await init.close();

  await assert.rejects(
    () => Engine.open(db, { migrate: true, migrateBackupDir: "" }),
    (err: unknown) => err instanceof StorageError,
  );
  await assert.rejects(
    () => Engine.open(db, { migrate: true, migrateBackupDir: dir }),
    (err: unknown) => err instanceof StorageError,
  );

  const liveDb = join(dir, "live41.sqlite");
  const backupDir = join(dir, "backups");
  const live = await Engine.open(liveDb);
  try {
    await assert.rejects(
      () => Engine.open(liveDb, { migrate: true, migrateBackupDir: backupDir }),
      (err: unknown) => err instanceof DatabaseLockedError,
    );
  } finally {
    await live.close();
  }
});
