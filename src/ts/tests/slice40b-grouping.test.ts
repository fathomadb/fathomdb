import assert from "node:assert/strict";
import test from "node:test";
import {
  Engine,
  FrozenReadError,
  GraphExpansionError,
  InvalidArgumentError,
  graph,
  type CollapseOptions,
} from "../src/index.js";
import { mapNativeGrouping, validateCollapse } from "../src/grouping.js";
import { freshDbPath } from "./helpers.js";

test("closed grouping controls preserve UTF-8 and reject null, surrogates, unsafe ints, and unknown fields", () => {
  assert.equal(validateCollapse(undefined), undefined);
  const collapse: CollapseOptions = { collapseBy: "doc_id café 中 🦀" };
  assert.deepEqual(JSON.parse(validateCollapse(collapse)!), {
    collapse_by: collapse.collapseBy,
    max_per_group: 1,
  });
  assert.deepEqual(JSON.parse(validateCollapse({ collapseBy: "doc_id", maxPerGroup: 100 })!), {
    collapse_by: "doc_id",
    max_per_group: 100,
  });

  const invalidCases: unknown[] = [
    null,
    [],
    "doc_id",
    { collapseBy: "" },
    { collapseBy: 123 },
    { collapseBy: "a\u0000b" },
    { collapseBy: "a\u001eb" },
    { collapseBy: "\ud800" },
    { collapseBy: "\ud800a" },
    { collapseBy: "\udc00" },
    { collapseBy: "\udc00\ud800" },
    { collapseBy: "é".repeat(2049) },
    { collapseBy: "a", maxPerGroup: null },
    { collapseBy: "a", maxPerGroup: true },
    { collapseBy: "a", maxPerGroup: false },
    { collapseBy: "a", maxPerGroup: 1.5 },
    { collapseBy: "a", maxPerGroup: 0 },
    { collapseBy: "a", maxPerGroup: -1 },
    { collapseBy: "a", maxPerGroup: 101 },
    { collapseBy: "a", maxPerGroup: Number.MAX_SAFE_INTEGER + 1 },
    { collapseBy: "a", maxPerGroup: Number.NaN },
    { collapseBy: "a", maxPerGroup: Number.POSITIVE_INFINITY },
    { collapseBy: "a", maxPerGroup: "1" },
    { collapseBy: "a", mode: "Exact" },
  ];
  for (const value of invalidCases) {
    assert.throws(() => validateCollapse(value as CollapseOptions), InvalidArgumentError);
  }
});

test("grouping diagnostics mapper preserves absent results and null withheld counters", () => {
  assert.deepEqual(mapNativeGrouping(undefined), {});
  assert.deepEqual(mapNativeGrouping(null), {});
  const mapped = mapNativeGrouping(
    JSON.stringify({
      schema_version: 1,
      policy_id: "grouped_v1",
      max_per_group: 2,
      sources: [
        {
          source: "vector",
          eligible_observations: null,
          retained_candidates: 3,
          resident_groups: 2,
          domain_complete: false,
          stop_reason: "budget_exhausted",
        },
      ],
      stages: [
        {
          stage: "fusion",
          considered: null,
          retained: 2,
          resident_groups: 2,
          pruned: null,
        },
      ],
      returned_rows: 2,
      returned_groups: 2,
      selection_pruned: null,
      source_domains_complete: false,
    }),
  );
  assert.deepEqual(mapped, {
    grouping: {
      schemaVersion: 1,
      policyId: "grouped_v1",
      maxPerGroup: 2,
      sources: [
        {
          source: "vector",
          eligibleObservations: null,
          retainedCandidates: 3,
          residentGroups: 2,
          domainComplete: false,
          stopReason: "budget_exhausted",
        },
      ],
      stages: [
        {
          stage: "fusion",
          considered: null,
          retained: 2,
          residentGroups: 2,
          pruned: null,
        },
      ],
      returnedRows: 2,
      returnedGroups: 2,
      selectionPruned: null,
      sourceDomainsComplete: false,
    },
  });
});

test("grouped routes, GraphArm/searchExpand refusals, and reusable frozen contexts", async () => {
  const engine = await Engine.open(freshDbPath());
  try {
    await engine.configureProjections([
      { name: "doc_id", roles: ["filterable"], entityClass: "node", fts: false, vector: false },
      { name: "title", roles: ["searchable"], entityClass: "node", fts: true, vector: false },
    ]);
    await engine.write(
      [{ doc_id: "a" }, { doc_id: "a" }, { doc_id: "b" }, {}, {}].map((properties, i) => ({
        logicalId: `n:${i}`,
        kind: "doc",
        body: "collapseparityneedle",
        sourceId: "group-test",
        properties: { ...properties, title: "collapseparityneedle title" },
        provenance: {
          schemaVersion: 1 as const,
          role: "canonical" as const,
          artifactRevisionId: `group-r${i}`,
          sourceVersionId: `group-v${i}`,
        },
      })),
    );
    const frozen = await engine.freezeReadContext({
      schemaVersion: 1,
      view: {},
      eligibility: {},
    });
    const collapse: CollapseOptions = { collapseBy: "doc_id" };

    // Ungrouped calls keep grouping absent.
    assert.equal((await engine.searchTextOnly("collapseparityneedle")).grouping, undefined);
    assert.equal((await engine.search("collapseparityneedle")).grouping, undefined);
    assert.equal((await engine.searchFrozen("collapseparityneedle", frozen)).grouping, undefined);
    assert.equal(
      (await engine.searchProjectedText("collapseparityneedle", "title")).grouping,
      undefined,
    );

    // All five supported routes honor CollapseOptions and emit GroupingDiagnostics.
    const ordinary = await engine.search(
      "collapseparityneedle",
      undefined,
      undefined,
      false,
      undefined,
      undefined,
      true,
      { collapse },
    );
    const textOnly = await engine.searchTextOnly("collapseparityneedle", { collapse });
    const frozenRes = await engine.searchFrozen("collapseparityneedle", frozen, {
      explain: true,
      collapse,
    });
    const projected = await engine.searchProjectedText(
      "collapseparityneedle",
      "title",
      undefined,
      { collapse },
    );
    const evidence = await engine.searchWithEvidence({
      schemaVersion: 1,
      query: "collapseparityneedle",
      context: frozen,
      collapse,
    });

    for (const result of [ordinary, textOnly, frozenRes, projected, evidence.searchResult]) {
      assert.ok(result.grouping);
      assert.equal(result.grouping.policyId, "grouped_v1");
      assert.equal(result.results.length, 4);
      assert.equal(result.grouping.returnedRows, 4);
      assert.equal(result.grouping.returnedGroups, 4);
      assert.equal(typeof result.grouping.sourceDomainsComplete, "boolean");
      assert.equal(result.results.filter((hit) => hit.properties?.doc_id === "a").length, 1);
      assert.equal("sameGroupedSequence" in result.grouping, false);
    }
    assert.equal(ordinary.explanation?.trace.droppedEdgeHits, 0);
    assert.equal(frozenRes.explanation?.trace.droppedEdgeHits, 0);
    assert.equal(evidence.evidence.length, 4);

    // Explicit GraphArm and view refusals across ordinary, frozen, and evidence routes.
    await assert.rejects(
      () =>
        engine.search("collapseparityneedle", undefined, 0, true, undefined, undefined, false, {
          collapse,
        }),
      InvalidArgumentError,
    );
    await assert.rejects(
      () => engine.searchFrozen("collapseparityneedle", frozen, { useGraphArm: true, collapse }),
      InvalidArgumentError,
    );
    await assert.rejects(
      () =>
        engine.searchWithEvidence({
          schemaVersion: 1,
          query: "collapseparityneedle",
          context: frozen,
          useGraphArm: true,
          collapse,
        }),
      InvalidArgumentError,
    );
    await assert.rejects(
      () => engine.searchTextOnly("collapseparityneedle", { collapse, includeInactive: true }),
      InvalidArgumentError,
    );
    await assert.rejects(
      () => engine.searchTextOnly("collapseparityneedle", { collapse, includeSuperseded: true }),
      InvalidArgumentError,
    );

    // Explicit searchExpand and searchExpandFrozen collapse refusals.
    await assert.rejects(
      () => graph.searchExpand(engine, "collapseparityneedle", 1, undefined, { collapse }),
      InvalidArgumentError,
    );
    await assert.rejects(
      () => engine.searchExpandFrozen("collapseparityneedle", frozen, 1, { collapse }),
      InvalidArgumentError,
    );

    // Malformed frozen token precedes collapse refusal on searchExpandFrozen.
    const malformed = { ...frozen, token: `${frozen.token}0` };
    await assert.rejects(
      () => engine.searchExpandFrozen("collapseparityneedle", malformed, 1, { collapse }),
      (error: unknown) =>
        error instanceof FrozenReadError && error.reason === "token_malformed",
    );

    // Active frozen context stays reusable after refused expand/graph calls.
    const reusedExpand = await engine.searchExpandFrozen("collapseparityneedle", frozen, 0);
    assert.equal(reusedExpand.searchHits.length, 5);
    const reusedGrouped = await engine.searchFrozen("collapseparityneedle", frozen, { collapse });
    assert.equal(reusedGrouped.grouping?.returnedRows, 4);

    // Lexical CE refusals and standalone graph.expand closed schema remain intact.
    await assert.rejects(
      () =>
        engine.searchTextOnly("collapseparityneedle", {
          ceObservations: true,
        } as unknown as Parameters<typeof engine.searchTextOnly>[1]),
      InvalidArgumentError,
    );
    await assert.rejects(
      () =>
        engine.searchProjectedText("collapseparityneedle", "title", undefined, {
          ceObservations: true,
        } as unknown as Parameters<typeof engine.searchProjectedText>[3]),
      InvalidArgumentError,
    );
    await assert.rejects(
      () =>
        graph.expand(engine, {
          schemaVersion: 1,
          seed: { schemaVersion: 1, type: "explicit", logicalIds: [{ space: "logical", value: "n:0" }] },
          direction: "both",
          edgeKinds: [],
          targetKinds: [],
          context: { schemaVersion: 1, type: "frozen", context: frozen },
          maxDepth: 1,
          resultLimit: 10,
          maxWorkUnits: "100",
          includeExplanation: false,
          collapse,
        } as unknown as Parameters<typeof graph.expand>[1]),
      GraphExpansionError,
    );
  } finally {
    await engine.close();
  }
});
