// Slice 40 (`ADR-0.8.39 #111` + `ADR-0.8.39 #112`) — TypeScript SDK real-DB tests
// for governed `read.catalog()` and `F3` `PropertyPredicate` (`in`, `and`, `or`).

import test from "node:test";
import assert from "node:assert/strict";

import {
  Engine,
  FrozenReadError,
  GraphExpansionError,
  InvalidArgumentError,
  InvalidFilterError,
  ScopePolicy,
  graph,
  read,
  type CatalogV1,
  type PropertyPredicateExpr,
} from "../src/index.js";
import { freshDbPath } from "./helpers.js";

const SRC = "ts-s40:src";

test("Slice 40: read.catalog() RW + openReadonly parity, safe integers, and D01 scope isolation", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await engine.configureProjections([
      { name: "status", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "kind_tag", roles: ["filterable"], entityClass: "edge", fts: false, vector: false },
    ]);
    await engine.write([
      {
        logicalId: "doc-1",
        kind: "doc",
        body: "catalog alpha document",
        sourceId: SRC,
        properties: { status: "open", score: 10 },
      },
      {
        logicalId: "doc-2",
        kind: "note",
        body: "catalog beta note",
        sourceId: SRC,
        properties: { status: "closed" },
      },
      {
        edge: {
          from: "doc-1",
          to: "doc-2",
          kind: "links_to",
          body: "edge body",
          sourceId: SRC,
          logicalId: "edge-1",
          properties: { kind_tag: "primary" },
        },
      },
    ]);

    const rwCatalog: CatalogV1 = await read.catalog(engine);
    assert.equal(rwCatalog.schemaVersion, 1);
    assert.equal(rwCatalog.dbSchemaVersion, 41);
    assert.equal(rwCatalog.exact, true);
    assert.equal(rwCatalog.timeCapped, false);
    assert.equal(rwCatalog.kindsComplete, true);
    assert.equal(rwCatalog.edgeKindsComplete, true);
    assert.equal(rwCatalog.propertyKeysComplete, true);
    assert.equal(rwCatalog.collectionsComplete, true);
    assert.equal(rwCatalog.projectionsComplete, true);
    assert.equal(rwCatalog.operationalGroupsComplete, true);

    assert.ok(Number.isSafeInteger(rwCatalog.bounds.sectionItemCap));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.rowScanCap));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.responseByteCap));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.namePreviewBytes));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.workDeadlineMs));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.examined));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.metadataBytes));
    assert.ok(Number.isSafeInteger(rwCatalog.bounds.reservedEnvelopeBytes));

    assert.equal(rwCatalog.bounds.sectionItemCap, 200);
    assert.equal(rwCatalog.bounds.rowScanCap, 100_000);
    assert.equal(rwCatalog.bounds.responseByteCap, 2_097_152);
    assert.equal(rwCatalog.bounds.namePreviewBytes, 4096);
    assert.equal(rwCatalog.bounds.workDeadlineMs, 25_000);

    assert.deepEqual(
      rwCatalog.kinds.map((k) => [k.kind, k.count, k.exact]),
      [
        ["doc", 1, true],
        ["note", 1, true],
      ],
    );
    assert.deepEqual(
      rwCatalog.edgeKinds.map((k) => [k.kind, k.count, k.exact]),
      [["links_to", 1, true]],
    );
    assert.equal(rwCatalog.namespaceCounts.nodes, 2);
    assert.equal(rwCatalog.namespaceCounts.edges, 1);
    assert.equal(rwCatalog.namespaceCounts.nodesExact, true);
    assert.equal(rwCatalog.namespaceCounts.edgesExact, true);

    const statusKey = rwCatalog.propertyKeys.find(
      (k) => k.entityClass === "node" && k.key === "status",
    );
    assert.ok(statusKey);
    assert.equal(statusKey.declaredFilterable, true);

    // Open read-only and verify identical catalog snapshot.
    const ro = await Engine.openReadonly(dbPath, { useDefaultEmbedder: false });
    try {
      const roCatalog = await read.catalog(ro);
      assert.deepEqual(roCatalog.kinds, rwCatalog.kinds);
      assert.deepEqual(roCatalog.edgeKinds, rwCatalog.edgeKinds);
      assert.deepEqual(roCatalog.propertyKeys, rwCatalog.propertyKeys);
      assert.deepEqual(roCatalog.projections, rwCatalog.projections);
      assert.deepEqual(roCatalog.namespaceCounts, rwCatalog.namespaceCounts);
    } finally {
      await ro.close();
    }
  } finally {
    await engine.close();
  }

  // D01 scope nondisclosure: scoped handle hides foreign kinds/property keys.
  const scopedPath = freshDbPath();
  const writerA = await Engine.open(scopedPath, {
    useDefaultEmbedder: false,
    engineConfig: { scopePolicy: ScopePolicy.readWrite(["tenant-a"], "tenant-a") },
  });
  try {
    await writerA.write([
      {
        logicalId: "a-1",
        kind: "alpha_only_kind",
        body: "tenant a body",
        sourceId: SRC,
        properties: { secret_a: "hidden" },
      },
    ]);
  } finally {
    await writerA.close();
  }
  const readerB = await Engine.open(scopedPath, {
    useDefaultEmbedder: false,
    engineConfig: { scopePolicy: ScopePolicy.readWrite(["tenant-b"], "tenant-b") },
  });
  try {
    await readerB.write([
      {
        logicalId: "b-1",
        kind: "beta_kind",
        body: "tenant b body",
        sourceId: SRC,
        properties: { visible_b: "ok" },
      },
    ]);
    const catB = await read.catalog(readerB);
    assert.deepEqual(
      catB.kinds.map((k) => k.kind),
      ["beta_kind"],
    );
    assert.ok(!catB.propertyKeys.some((k) => k.key === "secret_a"));
    assert.equal(catB.namespaceCounts.nodes, 1);
  } finally {
    await readerB.close();
  }
});

test("Slice 40: read.catalog() truncates cleanly above 200 kinds and refuses subscriber re-entry", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    const batch = [];
    for (let i = 0; i < 205; i += 1) {
      batch.push({
        logicalId: `k-${i}`,
        kind: `kind_${String(i).padStart(3, "0")}`,
        body: `body ${i}`,
        sourceId: SRC,
      });
    }
    await engine.write(batch);
    const cat = await read.catalog(engine);
    assert.equal(cat.kinds.length, 200);
    assert.equal(cat.kindsComplete, false);
    assert.equal(cat.exact, false);
    assert.equal(cat.namespaceCounts.nodes, 205);

    // Subscriber re-entry guard (spawn_napi_future, zero `pub async fn`) — non-vacuous check.
    let subscriberFired = false;
    let reentrantErr: unknown;
    engine.attachSubscriber(() => {
      if (!subscriberFired) {
        subscriberFired = true;
        try {
          read.catalog(engine).catch((err: unknown) => {
            reentrantErr = err;
          });
        } catch (err: unknown) {
          reentrantErr = err;
        }
      }
    });
    engine.setProfiling(true);
    await engine.searchTextOnly("body");
    await new Promise((r) => setTimeout(r, 100));
    assert.equal(subscriberFired, true, "expected profiling subscriber callback to fire");
    assert.ok(
      reentrantErr instanceof InvalidArgumentError,
      `expected InvalidArgumentError on re-entrant read.catalog, got ${String(reentrantErr)}`,
    );
  } finally {
    await engine.close();
  }
});

test("Slice 40: F3 PropertyPredicate IN/AND/OR, Schema 41 sentinel-collision seeds, -0 guard, bigint, and 0x50 0x02 frozen round-trip", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await engine.configureProjections([
      { name: "v", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "tag", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "big", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "fval", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "weight", roles: ["filterable"], entityClass: "edge", fts: false, vector: false },
    ]);

    const big1 = (1n << 53n) + 1n;
    const big2 = (1n << 53n) + 2n;
    const big3 = (1n << 53n) + 3n;

    await engine.write([
      {
        logicalId: "s-empty",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { v: "", tag: "a", big: big1, fval: -0 },
      },
      {
        logicalId: "s-one",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { v: "1", tag: "b", big: big2, fval: 1.5 },
      },
      {
        logicalId: "i-one",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { v: 1, tag: "c", big: big3, fval: 2.5 },
      },
      {
        logicalId: "f-one",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { v: 1.5, tag: "a" },
      },
      {
        logicalId: "b-true",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { v: true, tag: "b" },
      },
      {
        logicalId: "b-false",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { v: false, tag: "c" },
      },
      {
        logicalId: "missing",
        kind: "item",
        body: "f3sentinel probe row",
        sourceId: SRC,
        properties: { tag: "z" },
      },
      {
        edge: {
          from: "s-empty",
          to: "s-one",
          kind: "rel",
          body: "edge 1",
          sourceId: SRC,
          logicalId: "e-1",
          properties: { weight: -0 },
        },
      },
      {
        edge: {
          from: "s-empty",
          to: "i-one",
          kind: "rel",
          body: "edge 2",
          sourceId: SRC,
          logicalId: "e-2",
          properties: { weight: 1.5 },
        },
      },
      {
        edge: {
          from: "s-empty",
          to: "b-true",
          kind: "rel",
          body: "edge 3",
          sourceId: SRC,
          logicalId: "e-3",
          properties: { weight: 9.5 },
        },
      },
    ]);

    const sortedIds = (hits: { id: { value: string } }[]) =>
      hits.map((h) => h.id.value).sort();

    // Schema 41 sentinel collision: String IN ["", "1"] MUST exclude Int(1), Float(1.5), Bool, missing!
    const strIn: PropertyPredicateExpr[] = [{ key: "v", op: "in", values: ["", "1"] }];
    assert.deepEqual(
      sortedIds((await engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: strIn } })).results),
      ["s-empty", "s-one"],
    );
    assert.deepEqual(
      (await read.list(engine, "item", undefined, 100, { terms: [{ term: "property", predicate: strIn[0]! }] }))
        .map((n) => n.logicalId)
        .sort(),
      ["s-empty", "s-one"],
    );

    // Schema 41 sentinel collision: String ne "x" MUST match ONLY String rows!
    const strNe: PropertyPredicateExpr[] = [{ key: "v", op: "ne", value: "x" }];
    assert.deepEqual(
      sortedIds((await engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: strNe } })).results),
      ["s-empty", "s-one"],
    );

    // Schema 41 sentinel collision: Bool IN [true, false] MUST match ONLY Bool rows!
    const boolIn: PropertyPredicateExpr[] = [{ key: "v", op: "in", values: [true, false] }];
    assert.deepEqual(
      sortedIds((await engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: boolIn } })).results),
      ["b-false", "b-true"],
    );

    // Bounded OR + nested AND across searchTextOnly, read.list, read.canonicalPage (0x50 0x02), and searchFrozen.
    const f3Tree: PropertyPredicateExpr[] = [
      {
        op: "or",
        predicates: [
          {
            op: "and",
            predicates: [
              { key: "v", op: "in", values: ["", "1"] },
              { key: "tag", op: "eq", value: "a" },
            ],
          },
          { key: "v", op: "eq", value: false },
        ],
      },
    ];
    assert.deepEqual(
      sortedIds((await engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: f3Tree } })).results),
      ["b-false", "s-empty"],
    );

    const frozen = await engine.freezeReadContext({
      schemaVersion: 1,
      view: {},
      eligibility: { propertyPredicates: f3Tree },
    });
    assert.deepEqual(frozen.context.eligibility.propertyPredicates, f3Tree);
    const page = await read.canonicalPage(engine, "item", frozen, { schemaVersion: 1, limit: 50 });
    assert.deepEqual(
      page.items.map((n) => n.logicalId).sort(),
      ["b-false", "s-empty"],
    );
    const frozenSearch = await engine.searchFrozen("f3sentinel", frozen);
    assert.deepEqual(sortedIds(frozenSearch.results), ["b-false", "s-empty"]);

    // BigInt > MAX_SAFE_INTEGER precision preservation in IN.
    const bigIn: PropertyPredicateExpr[] = [{ key: "big", op: "in", values: [big1, big3] }];
    assert.deepEqual(
      sortedIds((await engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: bigIn } })).results),
      ["i-one", "s-empty"],
    );

    // -0 vs 0 homogeneity guard: [-0, 0] MUST reject; [-0, 1.5] MUST succeed across search & graph.expand!
    await assert.rejects(
      () => engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: [{ key: "fval", op: "in", values: [-0, 0] }] } }),
      InvalidFilterError,
    );
    assert.deepEqual(
      sortedIds(
        (
          await engine.searchTextOnly("f3sentinel", {
            filter: { propertyPredicates: [{ key: "fval", op: "in", values: [-0, 1.5] }] },
          })
        ).results,
      ),
      ["s-empty", "s-one"],
    );

    // graph.expand with F3 edgePredicates including [-0, 1.5] and targetPredicates with OR.
    const expanded = await graph.expand(engine, {
      schemaVersion: 1,
      seed: { schemaVersion: 1, type: "explicit", logicalIds: [{ space: "logical", value: "s-empty" }] },
      direction: "outgoing",
      edgeKinds: ["rel"],
      targetKinds: ["item"],
      edgePredicates: [{ key: "weight", op: "in", values: [-0, 1.5] }],
      targetPredicates: [
        {
          op: "or",
          predicates: [
            { key: "v", op: "eq", value: "1" },
            { key: "v", op: "eq", value: 1 },
          ],
        },
      ],
      context: { schemaVersion: 1, type: "current", context: { schemaVersion: 1, view: {}, eligibility: {} } },
      maxDepth: 1,
      resultLimit: 10,
      maxWorkUnits: "100",
      includeExplanation: false,
    });
    assert.deepEqual(
      expanded.targets.map((t) => t.logicalId).sort(),
      ["i-one", "s-one"],
    );

    // graph.expand rejects mixed [-0, 0] with GraphExpansionError at nested /edgePredicates/0/values/1.
    await assert.rejects(
      () =>
        graph.expand(engine, {
          schemaVersion: 1,
          seed: { schemaVersion: 1, type: "explicit", logicalIds: [{ space: "logical", value: "s-empty" }] },
          direction: "outgoing",
          edgeKinds: ["rel"],
          targetKinds: ["item"],
          edgePredicates: [{ key: "weight", op: "in", values: [-0, 0] }],
          context: { schemaVersion: 1, type: "current", context: { schemaVersion: 1, view: {}, eligibility: {} } },
          maxDepth: 1,
          resultLimit: 10,
          maxWorkUnits: "100",
          includeExplanation: false,
        }),
      (err: unknown) => {
        assert.ok(err instanceof GraphExpansionError);
        assert.equal(err.reason, "graph_edge_predicates_invalid");
        assert.equal(err.fieldPath, "/edgePredicates/0/values/1");
        return true;
      },
    );

    // F3 validation refusals: empty IN, depth > 2, >8 branches, unknown keys.
    await assert.rejects(
      () => engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: [{ key: "v", op: "in", values: [] }] } }),
      InvalidFilterError,
    );
    const tooDeep: PropertyPredicateExpr = {
      op: "or",
      predicates: [
        {
          op: "and",
          predicates: [
            { op: "or", predicates: [{ key: "v", op: "eq", value: "1" }] },
          ],
        },
      ],
    };
    await assert.rejects(
      () => engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: [tooDeep] } }),
      InvalidFilterError,
    );
    const tooManyBranches: PropertyPredicateExpr = {
      op: "or",
      predicates: Array.from({ length: 9 }, (_, i) => ({ key: "v", op: "eq" as const, value: String(i) })),
    };
    await assert.rejects(
      () => engine.searchTextOnly("f3sentinel", { filter: { propertyPredicates: [tooManyBranches] } }),
      InvalidFilterError,
    );
    await assert.rejects(
      () =>
        engine.searchTextOnly("f3sentinel", {
          filter: {
            propertyPredicates: [{ key: "v", op: "in", values: ["1"], extra: true } as unknown as PropertyPredicateExpr],
          },
        }),
      InvalidFilterError,
    );
    // freezeReadContext maps invalid F3 predicates to FrozenReadError (context_invalid at /eligibility/propertyPredicates).
    for (const invalidPreds of [
      [{ key: "fval", op: "in", values: [-0, 0] }] as PropertyPredicateExpr[],
      [{ key: "v", op: "in", values: [] }] as PropertyPredicateExpr[],
      [tooDeep],
      [tooManyBranches],
    ]) {
      await assert.rejects(
        () =>
          engine.freezeReadContext({
            schemaVersion: 1,
            view: {},
            eligibility: { propertyPredicates: invalidPreds },
          }),
        (err: unknown) => {
          assert.ok(err instanceof FrozenReadError);
          assert.equal(err.reason, "context_invalid");
          assert.equal(err.fieldPath, "/eligibility/propertyPredicates");
          return true;
        },
      );
    }
  } finally {
    await engine.close();
  }
});
