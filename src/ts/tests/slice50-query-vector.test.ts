import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";

import {
  ClosingError,
  Engine,
  EvidenceError,
  FrozenReadError,
  InvalidArgumentError,
  StorageError,
  WriteValidationError,
  read,
  type QueryVectorInput,
} from "../src/index.js";
import { validateQueryVector } from "../src/search.js";
import { freshDbPath } from "./helpers.js";

const DEFAULT_NAME = "fathomdb-bge-small-en-v1.5";
const DEFAULT_REVISION = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
const DEFAULT_DIM = 384;

function unitVec384(activeIdx = 0, sign = 1): number[] {
  const values = new Array<number>(DEFAULT_DIM).fill(0);
  values[activeIdx] = sign;
  return values;
}

function validQv(overrides: Partial<QueryVectorInput> = {}): QueryVectorInput {
  return {
    embedderName: DEFAULT_NAME,
    embedderRevision: DEFAULT_REVISION,
    dimension: DEFAULT_DIM,
    values: unitVec384(),
    ...overrides,
  };
}

function provenancedNode(
  logicalId: string,
  body: string,
  revId: string,
  groupId?: string,
): Record<string, unknown> {
  return {
    kind: "note",
    body,
    logicalId,
    sourceId: `src:${logicalId}`,
    validFrom: 100,
    validUntil: 4_000_000_000,
    ...(groupId === undefined ? {} : { properties: { group_id: groupId } }),
    provenance: {
      schemaVersion: 1,
      role: "canonical",
      artifactRevisionId: revId,
      sourceVersionId: `sv:${logicalId}`,
    },
  };
}

test("slice50 validateQueryVector canonicalizes -0 and rejects malformed inputs", () => {
  assert.equal(validateQueryVector(undefined), undefined);

  // -0.0 canonicalizes to +0.0 and preserves exact f32 values inside norm tolerance (no renormalization).
  const withNegZero = unitVec384(7, -1);
  withNegZero[0] = -0;
  withNegZero[13] = -0;
  withNegZero[7] = -1.00005;
  const encodedNeg = validateQueryVector(validQv({ values: withNegZero }));
  assert.ok(encodedNeg !== undefined);

  const withPosZero = unitVec384(7, -1);
  withPosZero[7] = -1.00005;
  const encodedPos = validateQueryVector(validQv({ values: withPosZero }));
  assert.equal(encodedNeg, encodedPos);

  const parsed = JSON.parse(encodedNeg) as { values: number[]; profile: string; representation: string };
  assert.equal(parsed.profile, "default");
  assert.equal(parsed.representation, "uncentered_normalized_f32");
  assert.equal(Object.is(parsed.values[0], -0), false);
  assert.equal(parsed.values[7], Math.fround(-1.00005));

  const nanVec = unitVec384();
  nanVec[5] = Number.NaN;
  const infVec = unitVec384();
  infVec[5] = Number.POSITIVE_INFINITY;
  const negInfVec = unitVec384();
  negInfVec[5] = Number.NEGATIVE_INFINITY;
  const overflowVec = unitVec384();
  overflowVec[5] = 1e39;
  const boolVec = unitVec384() as unknown[];
  boolVec[1] = true;
  const highNorm = unitVec384();
  highNorm[0] = 1.0002;
  const lowNorm = unitVec384();
  lowNorm[0] = 0.9998;

  const invalidCases: unknown[] = [
    null,
    [],
    "vec",
    { ...validQv(), unknownField: 1 },
    { ...validQv(), profile: null },
    { ...validQv(), profile: "alt" },
    { ...validQv(), profile: "" },
    { ...validQv(), profile: "default\u0000" },
    { ...validQv(), embedderName: "" },
    { ...validQv(), embedderName: "bad\u001ename" },
    { ...validQv(), embedderRevision: "\ud800" },
    { ...validQv(), representation: null },
    { ...validQv(), representation: "centered_normalized_f32" },
    { ...validQv(), dimension: 768 },
    { ...validQv(), dimension: true },
    { ...validQv(), dimension: 384.5 },
    { ...validQv(), values: new Float32Array(DEFAULT_DIM) },
    { ...validQv(), values: "not-an-array" },
    { ...validQv(), values: unitVec384().slice(0, 16) },
    { ...validQv(), values: new Array(DEFAULT_DIM).fill(0) },
    { ...validQv(), values: nanVec },
    { ...validQv(), values: infVec },
    { ...validQv(), values: negInfVec },
    { ...validQv(), values: overflowVec },
    { ...validQv(), values: boolVec },
    { ...validQv(), values: highNorm },
    { ...validQv(), values: lowNorm },
  ];
  for (const candidate of invalidCases) {
    assert.throws(
      () => validateQueryVector(candidate as QueryVectorInput),
      InvalidArgumentError,
    );
  }
});

test("slice50 real-DB provider-free search, precedence, lexical refusals, and tamper/corrupt checks", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  const qv = validQv();
  const fixedView = { validAsOf: 1_700_000_000 };
  let freshFrozen: Awaited<ReturnType<Engine["freezeReadContext"]>>;
  let evRef: string;

  try {
    await engine.write([provenancedNode("doc-1", "alpha glacier beacon", "rev-1")]);

    const res = await engine.search("alpha", undefined, 0, false, undefined, undefined, true, {
      ...fixedView,
      queryVector: qv,
    });
    assert.equal(res.degradations, undefined);
    assert.ok(res.explanation !== null);
    assert.ok(res.explanation.trace.embedderId.includes(DEFAULT_NAME));

    // Lexical-only routes reject queryVector.
    await assert.rejects(
      engine.searchTextOnly("alpha", { queryVector: qv } as never),
      InvalidArgumentError,
    );
    await assert.rejects(
      engine.searchProjectedText("alpha", "body", undefined, { queryVector: qv } as never),
      InvalidArgumentError,
    );

    // Wrong cohort identity rejects with InvalidArgumentError.
    await assert.rejects(
      engine.search("alpha", undefined, 0, false, undefined, undefined, false, {
        queryVector: validQv({ embedderName: "other-embedder" }),
      }),
      InvalidArgumentError,
    );

    // Empty query with valid queryVector rejects with WriteValidationError.
    await assert.rejects(
      engine.search("", undefined, 0, false, undefined, undefined, false, { queryVector: qv }),
      WriteValidationError,
    );

    const frozen = await engine.freezeReadContext({
      schemaVersion: 1,
      view: fixedView,
      eligibility: {},
    });

    const fres = await engine.searchFrozen("alpha", frozen, { queryVector: qv });
    assert.equal(fres.degradations, undefined);

    const evRes = await engine.searchWithEvidence({
      schemaVersion: 1,
      query: "alpha",
      context: frozen,
      queryVector: qv,
    });
    assert.equal(evRes.searchResult.degradations, undefined);
    assert.ok(evRes.evidence.length > 0);
    const resolved = await engine.resolveEvidence({
      schemaVersion: 1,
      evidenceRef: evRes.evidence[0]!.evidenceRef,
      context: frozen,
    });
    assert.equal(resolved.artifactRevisionId, evRes.evidence[0]!.artifactRevisionId);

    // Empty query on frozen & evidence routes -> WriteValidationError.
    await assert.rejects(
      engine.searchFrozen("", frozen, { queryVector: qv }),
      WriteValidationError,
    );
    await assert.rejects(
      engine.searchWithEvidence({ schemaVersion: 1, query: "", context: frozen, queryVector: qv }),
      WriteValidationError,
    );

    // Forged frozen context precedence BEFORE option & queryVector validation.
    const forged = {
      ...frozen,
      token: `${frozen.token.slice(0, -4)}0000`,
    };
    const badQv = validQv({ values: new Array(DEFAULT_DIM).fill(0) });

    await assert.rejects(
      engine.searchFrozen("", forged, { limit: 0, queryVector: badQv }),
      FrozenReadError,
    );
    await assert.rejects(
      engine.searchWithEvidence({
        schemaVersion: 7,
        query: "",
        context: forged,
        limit: 0,
        queryVector: badQv,
      } as never),
      (err: unknown) =>
        err instanceof EvidenceError &&
        err.reason === "unsupported_schema_version" &&
        err.fieldPath === "/schemaVersion",
    );
    await assert.rejects(
      engine.searchWithEvidence({
        schemaVersion: 1,
        query: "",
        context: forged,
        limit: 0,
        queryVector: badQv,
      }),
      (err: unknown) =>
        err instanceof EvidenceError &&
        err.reason === "evidence_unavailable" &&
        err.fieldPath === "/evidenceRef",
    );

    // Malformed nested ReadContextV1(schemaVersion: 99), invalid nested
    // propertyPredicates, and null nested containers must all map to
    // EvidenceError(evidence_unavailable) BEFORE option/queryVector validation.
    for (const malformedContext of [
      {
        ...frozen,
        context: { ...frozen.context, schemaVersion: 99 },
      },
      {
        ...frozen,
        context: {
          ...frozen.context,
          eligibility: {
            ...frozen.context.eligibility,
            propertyPredicates: [{ key: "", op: "eq", value: 1 }],
          },
        },
      },
      {
        ...frozen,
        context: null,
      },
      {
        ...frozen,
        context: {
          ...frozen.context,
          eligibility: null,
        },
      },
    ]) {
      await assert.rejects(
        engine.searchWithEvidence({
          schemaVersion: 1,
          query: "",
          context: malformedContext,
          limit: 0,
          queryVector: badQv,
        } as never),
        (err: unknown) =>
          err instanceof EvidenceError &&
          err.reason === "evidence_unavailable" &&
          err.fieldPath === "/evidenceRef",
      );
    }

    // Drifted frozen context precedence BEFORE option & queryVector validation.
    await engine.write([provenancedNode("doc-drift", "drift trigger note", "rev-drift")]);
    await assert.rejects(
      engine.searchFrozen("", frozen, { limit: 0, queryVector: badQv }),
      FrozenReadError,
    );
    await assert.rejects(
      engine.searchWithEvidence({
        schemaVersion: 1,
        query: "",
        context: frozen,
        limit: 0,
        queryVector: badQv,
      }),
      (err: unknown) =>
        err instanceof EvidenceError &&
        err.reason === "evidence_unavailable" &&
        err.fieldPath === "/evidenceRef",
    );

    freshFrozen = await engine.freezeReadContext({
      schemaVersion: 1,
      view: fixedView,
      eligibility: {},
    });
    const freshEv = await engine.searchWithEvidence({
      schemaVersion: 1,
      query: "alpha",
      context: freshFrozen,
      queryVector: qv,
    });
    evRef = freshEv.evidence[0]!.evidenceRef;
  } finally {
    await engine.close();
  }

  // Closed engine preserves ClosingError on searchFrozen and searchWithEvidence.
  await assert.rejects(
    engine.searchFrozen("alpha", freshFrozen!, { queryVector: qv }),
    ClosingError,
  );
  await assert.rejects(
    engine.searchWithEvidence({
      schemaVersion: 1,
      query: "alpha",
      context: freshFrozen!,
      queryVector: qv,
    }),
    ClosingError,
  );

  // Raw-SQL mean_vec tamper is caught on BOTH searchFrozen and resolveEvidence.
  const fakeMean = new Float32Array(DEFAULT_DIM).fill(0.01);
  const fakeMeanBytes = new Uint8Array(fakeMean.buffer, fakeMean.byteOffset, fakeMean.byteLength);
  {
    const sql = new DatabaseSync(dbPath);
    try {
      sql
        .prepare("UPDATE _fathomdb_embedder_profiles SET mean_vec = ? WHERE profile = 'default'")
        .run(fakeMeanBytes);
    } finally {
      sql.close();
    }
  }
  const reopened = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await assert.rejects(
      reopened.searchFrozen("alpha", freshFrozen!, { queryVector: qv }),
      FrozenReadError,
    );
    await assert.rejects(
      reopened.resolveEvidence({ schemaVersion: 1, evidenceRef: evRef!, context: freshFrozen! }),
      (err: unknown) => err instanceof EvidenceError && err.reason === "evidence_unavailable",
    );

    // Post-open corrupt stored profile (truncated mean_vec blob) -> StorageError.
    const python = process.env.PYTHON ?? (process.platform === "win32" ? "python" : "python3");
    execFileSync(python, [
      "-c",
      "import sqlite3, sys; c = sqlite3.connect(sys.argv[1]); c.execute(\"UPDATE _fathomdb_embedder_profiles SET mean_vec = X'010203' WHERE profile = 'default'\"); c.commit(); c.close()",
      dbPath,
    ]);
    await assert.rejects(
      reopened.search("alpha", undefined, 0, false, undefined, undefined, false, { queryVector: qv }),
      StorageError,
    );
  } finally {
    await reopened.close();
  }
});

test("slice50 provider-free search matches provider baseline with collapse and honest Blocked backlog", async (t) => {
  if (process.env.FATHOMDB_SKIP_NETWORK_TESTS) {
    t.skip("default embedder weight loading skipped under FATHOMDB_SKIP_NETWORK_TESTS");
    return;
  }

  const dbPath = freshDbPath();
  const query = "orbital mechanics transfer trajectory";
  const fixedView = { validAsOf: 1_700_000_000 };

  let captured: number[];
  let baseRes: Awaited<ReturnType<Engine["search"]>>;
  let baseCollapse: Awaited<ReturnType<Engine["search"]>>;
  let baseEv: Awaited<ReturnType<Engine["searchWithEvidence"]>>;

  const seeded = await Engine.open(dbPath, { useDefaultEmbedder: true });
  try {
    await seeded.configureProjections([
      {
        name: "body_vec",
        roles: ["searchable"],
        fts: false,
        vector: true,
        vectorKinds: ["note"],
      },
      {
        name: "group_id",
        roles: ["filterable"],
        fts: false,
        vector: false,
      },
    ]);
    await seeded.write([
      provenancedNode(
        "orb-1",
        "hohmann transfer orbit delta-v calculation for interplanetary trajectory",
        "rev-orb-1",
        "astro",
      ),
      provenancedNode(
        "orb-2",
        "bi-elliptic orbital transfer maneuver and spacecraft propulsion trajectory",
        "rev-orb-2",
        "astro",
      ),
      provenancedNode(
        "bot-1",
        "botanical taxonomy of alpine wildflowers in rocky soil",
        "rev-bot-1",
        "botany",
      ),
    ]);
    await seeded.drain(60_000);

    captured = await seeded.embed(query);
    baseRes = await seeded.search(query, undefined, 0, false, undefined, undefined, true, fixedView);
    baseCollapse = await seeded.search(query, undefined, 0, false, undefined, undefined, true, {
      ...fixedView,
      collapse: { collapseBy: "group_id", maxPerGroup: 1 },
    });
    const seededFrozen = await seeded.freezeReadContext({
      schemaVersion: 1,
      view: fixedView,
      eligibility: {},
    });
    baseEv = await seeded.searchWithEvidence({
      schemaVersion: 1,
      query,
      context: seededFrozen,
      includeExplanation: true,
      collapse: { collapseBy: "group_id", maxPerGroup: 1 },
    });
  } finally {
    await seeded.close();
  }

  const noneEngine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    const qv = validQv({ values: captured! });
    const noneRes = await noneEngine.search(
      query,
      undefined,
      0,
      false,
      undefined,
      undefined,
      true,
      { ...fixedView, queryVector: qv },
    );
    assert.equal(noneRes.degradations, undefined);
    assert.ok(noneRes.explanation !== null);
    assert.ok(noneRes.explanation.perHit.some((h) => h.vectorRank !== null));
    assert.deepEqual(
      noneRes.results.map((h) => [h.id, h.score]),
      baseRes!.results.map((h) => [h.id, h.score]),
    );

    const noneCollapse = await noneEngine.search(
      query,
      undefined,
      0,
      false,
      undefined,
      undefined,
      true,
      { ...fixedView, collapse: { collapseBy: "group_id", maxPerGroup: 1 }, queryVector: qv },
    );
    assert.equal(noneCollapse.degradations, undefined);
    assert.ok(noneCollapse.grouping !== undefined);
    assert.deepEqual(
      noneCollapse.results.map((h) => [h.id, h.score]),
      baseCollapse!.results.map((h) => [h.id, h.score]),
    );

    const frozen = await noneEngine.freezeReadContext({
      schemaVersion: 1,
      view: fixedView,
      eligibility: {},
    });
    const frozenRes = await noneEngine.searchFrozen(query, frozen, {
      explain: true,
      queryVector: qv,
    });
    assert.equal(frozenRes.degradations, undefined);
    assert.deepEqual(
      frozenRes.results.map((h) => [h.id, h.score]),
      baseRes!.results.map((h) => [h.id, h.score]),
    );

    const evRes = await noneEngine.searchWithEvidence({
      schemaVersion: 1,
      query,
      context: frozen,
      includeExplanation: true,
      collapse: { collapseBy: "group_id", maxPerGroup: 1 },
      queryVector: qv,
    });
    assert.equal(evRes.searchResult.degradations, undefined);
    assert.ok(evRes.searchResult.grouping !== undefined);
    assert.deepEqual(
      evRes.searchResult.results.map((h) => h.id),
      baseEv!.searchResult.results.map((h) => h.id),
    );
    const resolved = await noneEngine.resolveEvidence({
      schemaVersion: 1,
      evidenceRef: evRes.evidence[0]!.evidenceRef,
      context: frozen,
    });
    assert.equal(resolved.artifactRevisionId, evRes.evidence[0]!.artifactRevisionId);

    // Preexisting Blocked backlog remains truthfully Blocked before and after queryVector search.
    await noneEngine.write([
      provenancedNode(
        "orb-blocked",
        "unembedded orbital mechanics addendum awaiting provider",
        "rev-orb-blocked",
        "astro",
      ),
    ]);
    const before = await read.embeddingReadiness(noneEngine);
    assert.equal(before.state, "blocked");
    assert.ok(before.pendingCount >= 1);

    const afterSearch = await noneEngine.search(
      query,
      undefined,
      0,
      false,
      undefined,
      undefined,
      false,
      { ...fixedView, queryVector: qv },
    );
    assert.equal(afterSearch.degradations, undefined);
    const after = await read.embeddingReadiness(noneEngine);
    assert.equal(after.state, "blocked");
    assert.equal(after.pendingCount, before.pendingCount);
  } finally {
    await noneEngine.close();
  }
});

test("slice50 graph-or-edge frozen drift precedes option and queryVector validation", async () => {
  const dbPath = freshDbPath();
  const engine = await Engine.open(dbPath, { useDefaultEmbedder: false });
  try {
    await engine.write([
      {
        kind: "Doc",
        body: "alpha glacier beacon",
        logicalId: "doc-1",
        sourceId: "src:doc-1",
        validFrom: 100,
        validUntil: 4_000_000_000,
        provenance: {
          schemaVersion: 1,
          role: "canonical",
          artifactRevisionId: "rev-doc-1",
          sourceVersionId: "sv:doc-1",
        },
      },
    ]);
    const frozen = await engine.freezeReadContext({
      schemaVersion: 1,
      view: { validAsOf: 1_700_000_000 },
      eligibility: { kind: "Doc" },
    });

    // Disjoint edge write drifts GraphOrEdge surfaces while leaving SearchNoGraph valid.
    await engine.write([
      {
        edge: {
          kind: "supports",
          from: "doc-1",
          to: "doc-1",
          sourceId: "src:edge-1",
        },
      },
    ]);

    // Positive contrast: non-graph searchFrozen succeeds.
    const ok = await engine.searchFrozen("alpha", frozen, { useGraphArm: false });
    assert.ok(ok.results.length > 0);

    // (a) searchExpandFrozen with collapse fails closed with state_drifted first.
    await assert.rejects(
      engine.searchExpandFrozen("alpha", frozen, 1, {
        collapse: { collapseBy: "doc_id" },
      }),
      (err: unknown) => err instanceof FrozenReadError && err.reason === "state_drifted",
    );

    // (b) searchFrozen with useGraphArm=true and invalid queryVector fails closed with state_drifted first.
    const badQv = validQv({ values: new Array(DEFAULT_DIM).fill(0) });
    await assert.rejects(
      engine.searchFrozen("alpha", frozen, { useGraphArm: true, queryVector: badQv }),
      (err: unknown) => err instanceof FrozenReadError && err.reason === "state_drifted",
    );

    // (c) searchWithEvidence with useGraphArm=true and collapse fails closed with evidence_unavailable first.
    await assert.rejects(
      engine.searchWithEvidence({
        schemaVersion: 1,
        query: "alpha",
        context: frozen,
        useGraphArm: true,
        collapse: { collapseBy: "doc_id" },
      }),
      (err: unknown) =>
        err instanceof EvidenceError &&
        err.reason === "evidence_unavailable" &&
        err.fieldPath === "/evidenceRef",
    );
  } finally {
    await engine.close();
  }
});
