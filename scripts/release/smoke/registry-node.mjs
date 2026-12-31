import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  closeSync,
  copyFileSync,
  existsSync,
  fstatSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  readSync,
  realpathSync,
  rmSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const [phase, work, expectedVersion, installLog, installExit] = process.argv.slice(2);
const sourceBody = "slice55 registry Node persisted café";
const platform = process.platform;
const arch = process.arch;
const glibc = platform === "linux" ? process.report.getReport().header.glibcVersionRuntime : undefined;
const triple = {
  "linux-x64": glibc ? "linux-x64-gnu" : undefined,
  "linux-arm64": glibc ? "linux-arm64-gnu" : undefined,
  "darwin-x64": "darwin-x64",
  "darwin-arm64": "darwin-arm64",
  "win32-x64": "win32-x64-msvc",
}[`${platform}-${arch}`];
const expectedOptional = triple === "win32-x64-msvc"
  ? "fathomdb-native-win32-x64-msvc"
  : triple && `fathomdb-${triple}`;
const versionFormat = /^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$/;

function resolvePath(require, specifier) {
  try {
    return realpathSync(require.resolve(specifier));
  } catch {
    return undefined;
  }
}

function manifest(path) {
  try {
    return path && JSON.parse(readFileSync(path, "utf8"));
  } catch {
    return undefined;
  }
}

function knownVersion(value) {
  if (value === undefined) return "missing";
  return typeof value === "string" && value.length <= 64 && versionFormat.test(value)
    ? value
    : "invalid";
}

function inConsumer(path) {
  if (!path) return false;
  const fromModules = relative(join(realpathSync(work), "node_modules"), path);
  return fromModules !== ".." && !fromModules.startsWith(`..${sep}`) && !isAbsolute(fromModules);
}

function showInstallLog(log) {
  if (!log || !existsSync(log)) return;
  const fd = openSync(log, "r");
  let content;
  try {
    const size = fstatSync(fd).size;
    const edge = 16 * 1024;
    function readAt(length, position) {
      const buffer = Buffer.alloc(length);
      return buffer.subarray(0, readSync(fd, buffer, 0, length, position)).toString("utf8");
    }
    if (size > edge * 2) {
      // A partial line could retain the value while losing its redaction marker.
      const head = readAt(edge, 0);
      const tail = readAt(edge, size - edge);
      const tailStart = tail.indexOf("\n");
      content = `${head.slice(0, head.lastIndexOf("\n") + 1)}[npm install output truncated]\n${tailStart >= 0 ? tail.slice(tailStart + 1) : ""}`;
    } else {
      content = readAt(size, 0);
    }
  } finally {
    closeSync(fd);
  }
  for (const line of content.split(/\r?\n/)) {
    if (!line) continue;
    const redacted = /(?:^|[^\w])(?:PATH|PYTHONPATH|NODE_PATH|HOME|GITHUB_\w+|RUNNER_\w+|ACTIONS_\w+|\w*(?:TOKEN|SECRET|PASSWORD|KEY)\w*)["']?\s*[:=]/i.test(line)
      ? "[REDACTED environment transcript line]"
      : line.replace(/(https?:\/\/)[^\s/@]+@/gi, "$1[REDACTED]@")
        .replace(/\b(?:npm_[A-Za-z0-9]+|(?:Bearer|Basic)\s+\S+)/gi, "[REDACTED]")
        .replace(/##\[/g, "# [");
    console.error(`npm install: ${JSON.stringify(redacted)}`);
  }
}

function installedPackage() {
  const consumerRequire = createRequire(join(work, "package.json"));
  const mainPath = resolvePath(consumerRequire, "fathomdb/package.json");
  const main = manifest(mainPath);
  const mainRequire = mainPath ? createRequire(mainPath) : consumerRequire;
  const optionalPath = expectedOptional && resolvePath(mainRequire, `${expectedOptional}/package.json`);
  const optional = manifest(optionalPath);
  const expectedPath = expectedOptional && join(
    optionalPath ? dirname(optionalPath) : join(work, "node_modules", expectedOptional),
    `fathomdb.${triple}.node`,
  );
  const observed = expectedOptional && resolvePath(mainRequire, expectedOptional);
  const resolved = resolvePath(consumerRequire, "fathomdb");
  const valid = main?.name === "fathomdb" && main.version === expectedVersion && inConsumer(mainPath)
    && inConsumer(resolved)
    && expectedOptional && main.optionalDependencies?.[expectedOptional] === expectedVersion
    && optional?.name === expectedOptional && optional.version === expectedVersion
    && inConsumer(optionalPath) && observed === expectedPath && inConsumer(observed);

  if (phase === "inspect" || !valid) {
    const libc = platform === "linux" ? (glibc ? `glibc-${glibc}` : "non-glibc") : "n/a";
    console.error(`npm smoke: requested=${expectedVersion} resolved=${knownVersion(main?.version)} platform=${platform} arch=${arch} libc=${libc}`);
    console.error(`npm smoke: optional=${expectedOptional ?? "unsupported"} expected_version=${expectedVersion} installed_version=${knownVersion(optional?.version)} expected_path=${expectedPath ?? "unsupported"} observed_native=${observed ?? "missing"}`);
  }
  if ((installExit !== undefined && installExit !== "0") || !valid) {
    showInstallLog(installLog);
    throw new Error(`npm install exit=${installExit ?? "already-installed"}; expected resolved package and platform addon are required`);
  }
  return { mainRequire, resolved, nativePath: observed };
}

async function writeAndVerifyTrace(e, DependencyTraceError) {
  await e.write([
    {
      kind: "doc",
      body: sourceBody,
      sourceId: "smoke:npm-package",
      logicalId: "source",
      provenance: {
        schemaVersion: 1,
        role: "canonical",
        artifactRevisionId: "source-r1",
        sourceVersionId: "v1",
      },
    },
    {
      kind: "fact",
      body: "slice55 npm derived",
      sourceId: "smoke:npm-package",
      logicalId: "derived",
      provenance: {
        schemaVersion: 1,
        role: "derived",
        artifactRevisionId: "derived-r1",
        sourceVersionId: "v1",
        sourceRevisionId: "source-r1",
        sourceLocator: { kind: "whole_body" },
        canonicalSourceHash: {
          algorithm: "sha256",
          digestHex: createHash("sha256").update(sourceBody).digest("hex"),
        },
      },
    },
  ]);
  await e.registerSourceDependency({
    schemaVersion: 1,
    dependencyId: "dep-1",
    sourceRevisionId: "source-r1",
    derivedRevisionId: "derived-r1",
  });
  const context = await e.freezeReadContext({ schemaVersion: 1, view: {}, eligibility: {} });
  const trace = await e.traceDependency({
    schemaVersion: 1,
    rootRevisionId: "source-r1",
    direction: "to_dependents",
    context,
  });
  assert.equal(trace.complete, true);
  assert.equal(trace.dependencyEdges.length, 1);
  const explained = await e.search("slice55", undefined, 0, false, 0.3, 0, true);
  assert.ok(explained.explanation?.correlationId);
  assert.ok(explained.explanation.perHit.every((item) => item.structural !== undefined));
  await assert.rejects(
    e.traceDependency({
      schemaVersion: 1,
      rootRevisionId: "source-r1",
      direction: "invalid",
      context,
    }),
    (error) =>
      error instanceof DependencyTraceError &&
      error.reason === "trace_direction_invalid" &&
      error.fieldPath === "/direction",
  );
  assert.equal("checkDataPlaneIntegrity" in e, false);
  assert.equal("doctor" in e, false);
}

function findLegacyGoldenFixtures() {
  const scriptDir = dirname(fileURLToPath(import.meta.url));
  const fixturesDir = resolve(scriptDir, "..", "..", "..", "dev", "fixtures");
  const found = [];
  for (const name of ["golden-0.8.32-schema39.sqlite", "golden-0.8.35-schema40.sqlite"]) {
    const candidate = join(fixturesDir, name);
    if (existsSync(candidate)) {
      found.push({ name, path: candidate });
    }
  }
  return found;
}

async function verifyDay2Ops(engine, Engine, read, IncompatibleSchemaVersionError) {
  const tmpDir = mkdtempSync(join(tmpdir(), "fathomdb-npm-day2-"));
  try {
    const backupTarget = join(tmpDir, "snapshot.sqlite");
    const backupReport = await engine.backup(backupTarget);
    const shaPath = `${backupReport.path}.sha256`;
    assert.ok(existsSync(backupReport.path), "backup snapshot is missing");
    assert.ok(existsSync(shaPath), "backup .sha256 receipt is missing");
    assert.equal(backupReport.sha256.length, 64, "backup sha256 digest length mismatch");
    assert.ok(backupReport.bytes > 0, "backup bytes must be > 0");
    assert.equal(backupReport.schemaVersion, 42, "expected backup schemaVersion === 42");
    const receiptDigest = readFileSync(shaPath, "utf8").trim().split(/\s+/)[0];
    assert.equal(receiptDigest, backupReport.sha256, "backup .sha256 receipt digest mismatch");

    const reopened = await Engine.open(backupReport.path, { useDefaultEmbedder: false });
    try {
      const snapFound = await read.get(reopened, "source");
      assert.equal(snapFound?.body, sourceBody, "backup snapshot missing expected source body");
    } finally {
      await reopened.close();
    }

    const compactReport = await engine.compact(64);
    assert.equal(compactReport.autoVacuumMode, "incremental");
    assert.ok(compactReport.pageCountAfter <= compactReport.pageCountBefore);
    assert.ok(compactReport.pagesReclaimed >= 0);
    assert.ok(
      typeof compactReport.vectorChunksCompacted === "number" &&
        Number.isInteger(compactReport.vectorChunksCompacted) &&
        compactReport.vectorChunksCompacted >= 0,
      `invalid vectorChunksCompacted: ${compactReport.vectorChunksCompacted}`,
    );

    // 0.8.36 ADR-0.8.36 #105 (H2 carve-out): migrate: true refuses legacy < 41
    // fixtures fail-closed with IncompatibleSchemaVersionError, leaving copies
    // byte-identical with zero backup receipts written.
    const bakDir = join(tmpDir, "mig-backups");
    mkdirSync(bakDir);
    for (const [idx, fixture] of findLegacyGoldenFixtures().entries()) {
      const migDir = join(tmpDir, `mig-${idx}`);
      mkdirSync(migDir);
      const migDb = join(migDir, fixture.name);
      copyFileSync(fixture.path, migDb);
      const beforeBytes = readFileSync(migDb);
      await assert.rejects(
        () =>
          Engine.open(migDb, {
            useDefaultEmbedder: false,
            migrate: true,
            migrateBackupDir: bakDir,
          }),
        (error) => error instanceof IncompatibleSchemaVersionError,
        `expected IncompatibleSchemaVersionError for ${fixture.name}`,
      );
      assert.equal(
        Buffer.compare(readFileSync(migDb), beforeBytes),
        0,
        `refused fixture ${fixture.name} was mutated`,
      );
      const receipts = readdirSync(bakDir).filter((name) => name.endsWith(".sha256"));
      assert.equal(receipts.length, 0, `refused fixture ${fixture.name} wrote backup receipts`);
    }

    // Already-current Schema 42 store succeeds cleanly as a no-op with migrate: true.
    const noop = await Engine.open(backupReport.path, {
      useDefaultEmbedder: false,
      migrate: true,
      migrateBackupDir: bakDir,
    });
    try {
      const report = noop.openReport();
      assert.equal(report.schemaVersionBefore, 42);
      assert.equal(report.schemaVersionAfter, 42);
    } finally {
      await noop.close();
    }
    const noopReceipts = readdirSync(bakDir).filter((name) => name.endsWith(".sha256"));
    assert.equal(noopReceipts.length, 0, "already-current Schema 42 no-op wrote backup receipts");
  } finally {
    rmSync(tmpDir, { recursive: true, force: true });
  }
}

async function verify0839WriteValidation(engine, WriteValidationError) {
  await assert.rejects(
    () => engine.write([]),
    (error) =>
      error instanceof WriteValidationError &&
      error.field === "batch" &&
      error.reason === "empty_batch" &&
      error.category === "caller" &&
      error.isRetryable() === false,
  );
  const sentinel = "SMOKE_ZERO_ECHO_SENTINEL_72";
  await assert.rejects(
    () =>
      engine.write([
        {
          kind: "doc",
          body: sentinel,
          sourceId: "smoke:npm-package",
          logicalId: `${sentinel}\x1ebad`,
        },
      ]),
    (error) =>
      error instanceof WriteValidationError &&
      error.field === "logical_id" &&
      error.reason === "contains_record_separator" &&
      !error.message.includes(sentinel),
  );
}

async function verify0839F3AndGraph(engine, graph, seed) {
  const rootId = "registry-smoke:graph-root";
  const neighborCount = 55;
  if (seed) {
    await engine.configureProjections([
      { name: "tag", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "n", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
    ]);
    const writes = [
      {
        kind: "doc",
        body: "f3-smoke-needle tag match",
        sourceId: "smoke:npm-package",
        logicalId: "registry-smoke:f3-tag",
        properties: { tag: "a", n: 0 },
      },
      {
        kind: "doc",
        body: "f3-smoke-needle int match",
        sourceId: "smoke:npm-package",
        logicalId: "registry-smoke:f3-num",
        properties: { tag: "b", n: 1 },
      },
      {
        kind: "doc",
        body: "f3-smoke-needle non-match",
        sourceId: "smoke:npm-package",
        logicalId: "registry-smoke:f3-miss",
        properties: { tag: "c", n: 2 },
      },
      {
        kind: "doc",
        body: "graph pagination smoke root",
        sourceId: "smoke:npm-package",
        logicalId: rootId,
      },
    ];
    for (let idx = 0; idx < neighborCount; idx += 1) {
      const padded = String(idx).padStart(3, "0");
      const nbrId = `registry-smoke:nbr-${padded}`;
      writes.push({
        kind: "doc",
        body: `graph pagination neighbor ${idx}`,
        sourceId: "smoke:npm-package",
        logicalId: nbrId,
      });
      writes.push({
        edge: {
          kind: "rel",
          from: rootId,
          to: nbrId,
          sourceId: "smoke:npm-package",
          logicalId: `registry-smoke:e-${padded}`,
        },
      });
    }
    await engine.write(writes);
  }

  const f3Res = await engine.searchTextOnly("f3-smoke-needle", {
    filter: {
      propertyPredicates: [
        {
          op: "or",
          predicates: [
            { key: "tag", op: "in", values: ["a"] },
            { key: "n", op: "eq", value: 1 },
          ],
        },
      ],
    },
  });
  const gotF3 = [...new Set(f3Res.results.map((hit) => hit.id.value))].sort();
  assert.deepEqual(gotF3, ["registry-smoke:f3-num", "registry-smoke:f3-tag"]);

  const nbrIds = [];
  let cursor;
  let nbrPages = 0;
  while (true) {
    assert.ok(nbrPages < 10, "graph.neighbors pagination exceeded safety bound (10 pages)");
    const page = await graph.neighbors(
      engine,
      rootId,
      1,
      "outgoing",
      undefined,
      cursor === undefined ? { limit: 50 } : { limit: 50, cursor },
    );
    nbrPages += 1;
    for (const node of page.nodes) {
      nbrIds.push(node.logicalId);
    }
    if (page.complete) {
      assert.equal(page.truncationReason, null);
      assert.equal(page.nextCursor, null);
      break;
    }
    assert.equal(page.truncationReason, "result_limit");
    assert.ok(typeof page.nextCursor === "string" && page.nextCursor.startsWith("fdbgc1."));
    cursor = page.nextCursor;
  }
  assert.equal(nbrPages, 2, "55 neighbors at limit=50 must take 2 pages");
  assert.equal(nbrIds.length, neighborCount);
  assert.equal(new Set(nbrIds).size, neighborCount);

  const makeExpandReq = (expandCursor) => ({
    schemaVersion: 1,
    seed: {
      schemaVersion: 1,
      type: "explicit",
      logicalIds: [{ space: "logical", value: rootId }],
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
    resultLimit: 50,
    maxWorkUnits: "1000",
    includeExplanation: false,
    ...(expandCursor === undefined ? {} : { cursor: expandCursor }),
  });

  const page1 = await graph.expand(engine, makeExpandReq(undefined));
  assert.equal(page1.schemaVersion, 2);
  assert.equal(page1.complete, false);
  assert.equal(page1.truncationReason, "result_limit");
  assert.ok(typeof page1.nextCursor === "string" && page1.nextCursor.startsWith("fdbgc1."));
  const page2 = await graph.expand(engine, makeExpandReq(page1.nextCursor));
  assert.equal(page2.schemaVersion, 2);
  assert.equal(page2.complete, true);
  assert.equal(page2.truncationReason, null);
  assert.equal(page2.nextCursor, null);
  const expandIds = [...page1.targets, ...page2.targets].map((target) => target.logicalId);
  assert.equal(expandIds.length, neighborCount);
  assert.equal(new Set(expandIds).size, neighborCount);
}

async function main() {
  if (!["inspect", "write", "reopen"].includes(phase) || !work
      || !versionFormat.test(expectedVersion ?? "")) {
    throw new Error("usage: registry-node.mjs inspect|write|reopen <consumer-directory> <exact-version>");
  }
  const { mainRequire, resolved, nativePath } = installedPackage();
  if (phase === "inspect") {
    console.log(nativePath);
    return;
  }
  const store = join(work, "smoke.fdb");
  assert.ok(phase !== "reopen" || existsSync(store), "persisted store is missing");
  const {
    DependencyTraceError,
    Engine,
    IncompatibleSchemaVersionError,
    WriteValidationError,
    graph,
    histogramPercentileUpperUs,
    read,
  } = await import(pathToFileURL(resolved).href);
  const engine = await Engine.open(store, { useDefaultEmbedder: false });
  try {
    assert.equal(engine.vectorRetention(), "all_revisions");
    assert.ok(mainRequire.cache[nativePath], `the expected native module was not loaded: ${nativePath}`);
    if (phase === "reopen") {
      const reopenMetrics = await engine.metricsSnapshot();
      assert.equal(reopenMetrics.writeCommit.buckets.length, 24);
      assert.equal(reopenMetrics.storageGaugesAvailable, true);
      assert.equal(histogramPercentileUpperUs(reopenMetrics.writeCommit, 0.5), null);
    }
    await verify0839WriteValidation(engine, WriteValidationError);
    if (phase === "write") {
      await writeAndVerifyTrace(engine, DependencyTraceError);
    }
    const found = await read.get(engine, "source");
    assert.equal(found?.body, sourceBody, "persisted body is absent or wrong");
    assert.equal(await read.get(engine, "registry-smoke:missing"), null);
    await verify0839F3AndGraph(engine, graph, phase === "write");
    const cat = await read.catalog(engine);
    assert.equal(cat.schemaVersion, 1);
    assert.equal(cat.dbSchemaVersion, 42);
    assert.equal(cat.exact, true);
    if (phase === "write") {
      const writeMetrics = await engine.metricsSnapshot();
      assert.equal(writeMetrics.writeCommit.buckets.length, 24);
      assert.equal(writeMetrics.storageGaugesAvailable, true);
      const p50 = histogramPercentileUpperUs(writeMetrics.writeCommit, 0.5);
      assert.ok(typeof p50 === "number" && Number.isFinite(p50) && p50 >= 32, `expected finite p50 >= 32, got ${p50}`);
      assert.equal(histogramPercentileUpperUs(writeMetrics.writeCommit, Number.NaN), null);
    }
    if (phase === "reopen") {
      const ro = await Engine.openReadonly(store, { useDefaultEmbedder: false });
      try {
        assert.equal(ro.isReadonly, true);
        assert.equal(ro.vectorRetention(), "all_revisions");
        assert.equal((await read.get(ro, "source"))?.body, sourceBody);
        const roCat = await read.catalog(ro);
        assert.equal(roCat.dbSchemaVersion, 42);
        assert.equal(roCat.exact, true);
        assert.equal(roCat.namespaceCounts.nodes, cat.namespaceCounts.nodes);
      } finally {
        await ro.close();
      }
      await verifyDay2Ops(engine, Engine, read, IncompatibleSchemaVersionError);
    }
  } finally {
    await engine.close();
  }
  console.log(`npm ${phase}: pid=${process.pid} exact body and missing record verified; native=${nativePath}`);
}

try {
  await main();
} catch (error) {
  console.error(`npm smoke: ${error.message}`);
  process.exitCode = 1;
}
