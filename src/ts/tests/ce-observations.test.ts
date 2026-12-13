import assert from "node:assert/strict";
import test from "node:test";
import { Engine, InvalidArgumentError, type CeWindowOptions } from "../src/index.js";
import { freshDbPath } from "./helpers.js";

test("CE receipts preserve disabled status across ordinary, frozen and evidence routes", async () => {
  const engine = await Engine.open(freshDbPath());
  await engine.write([{ kind: "doc", body: "ceparityneedle", sourceId: "ce-test", provenance: { schemaVersion: 1, role: "canonical", artifactRevisionId: "ce-r1", sourceVersionId: "ce-v1" } }]);
  const plain = await engine.search("ceparityneedle");
  assert.equal(plain.ceObservations, undefined);
  const observed = await engine.search("ceparityneedle", undefined, 0, false, undefined, undefined, false, { ceObservations: true });
  const receipt = observed.ceObservations;
  assert.ok(receipt);
  assert.equal(receipt.policyId, "head_v1");
  assert.equal(receipt.rerankEnabled, false);
  assert.equal(receipt.perHit.length, 1);
  assert.equal(receipt.perHit[0]!.status, "disabled");
  assert.equal(receipt.perHit[0]!.rawLogit, null);
  assert.equal(receipt.perHit[0]!.ceScore, null);
  assert.equal(receipt.uniquePairsAttempted, 0);
  const context = await engine.freezeReadContext({ schemaVersion: 1, view: {}, eligibility: {} });
  const frozen = await engine.searchFrozen("ceparityneedle", context, { ceObservations: true });
  assert.deepEqual(frozen.ceObservations, receipt);
  const evidence = await engine.searchWithEvidence({ schemaVersion: 1, query: "ceparityneedle", context, ceObservations: true });
  assert.deepEqual(evidence.searchResult.ceObservations, receipt);
  await engine.close();
});

for (const ceWindows of [{ maxWindows: 0, maxTotalPairs: 1 }, { maxWindows: 5, maxTotalPairs: 160 }, { maxWindows: 2, maxTotalPairs: 0 }, { maxWindows: 2, maxTotalPairs: 161 }] satisfies CeWindowOptions[]) {
  test(`CE window bounds reject ${JSON.stringify(ceWindows)}`, async () => {
    const engine = await Engine.open(freshDbPath());
    await assert.rejects(() => engine.search("ceparityneedle", undefined, 1, false, undefined, undefined, false, { ceWindows }), InvalidArgumentError);
    await engine.close();
  });
}

test("CE short-fit winner uses exact original UTF-8 body across SDK routes", async (t) => {
  const engine = await Engine.open(freshDbPath());
  if (!engine.openReport().rerankAvailable) {
    await engine.close();
    t.skip("requires cached pinned CE; no model download is allowed");
    return;
  }
  const body = "ceparityneedle café 中 🦀";
  await engine.write([{ kind: "doc", body, sourceId: "ce-test", provenance: { schemaVersion: 1, role: "canonical", artifactRevisionId: "ce-r1", sourceVersionId: "ce-v1" } }]);
  const ceWindows = { maxWindows: 2, maxTotalPairs: 2 };
  const current = await engine.search("ceparityneedle", undefined, 1, false, undefined, undefined, false, { ceWindows });
  const context = await engine.freezeReadContext({ schemaVersion: 1, view: {}, eligibility: {} });
  const frozen = await engine.searchFrozen("ceparityneedle", context, { rerankDepth: 1, ceWindows });
  const evidence = await engine.searchWithEvidence({ schemaVersion: 1, query: "ceparityneedle", context, rerankDepth: 1, poolN: 1, ceWindows });
  for (const result of [current, frozen, evidence.searchResult]) {
    const receipt = result.ceObservations;
    assert.ok(receipt);
    assert.equal(receipt.policyId, "uniform_original_utf8_v1");
    assert.equal(receipt.uniquePairsAttempted, 1);
    assert.equal(receipt.reservedPairs, 1);
    const winner = receipt.perHit[0]!.winnerSpan;
    assert.ok(winner);
    assert.deepEqual([winner.startByte, winner.endByte], [0, Buffer.byteLength(body, "utf8")]);
    assert.equal(Buffer.from(body).subarray(winner.startByte, winner.endByte).toString("utf8"), body);
    assert.equal(receipt.complete, true);
  }
  await engine.close();
});

test("direct projected text rejects CE controls rather than silently dropping them", async () => {
  const engine = await Engine.open(freshDbPath());
  for (const options of [{ ceObservations: false }, { ceWindows: { maxWindows: 2, maxTotalPairs: 2 } }]) {
    await assert.rejects(
      () => engine.searchProjectedText("ceparityneedle", "undeclared", undefined, options as never),
      (error: unknown) => error instanceof InvalidArgumentError && error.message.includes("CE"),
    );
  }
  await engine.close();
});
