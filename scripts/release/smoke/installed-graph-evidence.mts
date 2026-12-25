import {
  Engine,
  WriteValidationError,
  graph,
  histogramPercentileUpperUs,
  read,
  type CatalogV1,
  type ErrorCategory,
  type FrozenReadContextV1,
  type GraphEvidenceResolveRequestV1,
  type GraphExpandRequestV1,
  type GraphExpandResultV1,
  type GraphNeighborsPageV1,
  type GraphTruncationReasonV1,
  type HistogramSnapshot,
  type MetricsSnapshot,
  type NeighborsOptions,
  type PropertyInPredicate,
  type PropertyOrGroup,
  type PropertyPredicateExpr,
} from "fathomdb";

function resolveInstalledEvidence(engine: Engine, context: FrozenReadContextV1) {
  const request: GraphEvidenceResolveRequestV1 = {
    schemaVersion: 1,
    evidenceRef: "installed-public-evidence-reference",
    context,
  };
  return engine.resolveGraphEvidence(request);
}

async function checkInstalled0839Surface(path: string, engine: Engine) {
  const metrics: MetricsSnapshot = await engine.metricsSnapshot();
  const hist: HistogramSnapshot = metrics.writeCommit;
  const p50: number | null = histogramPercentileUpperUs(hist, 0.5);

  const err = new WriteValidationError("invalid batch", { field: "batch", reason: "empty_batch" });
  const field: string | null = err.field;
  const reason: string = err.reason;
  const catKind: ErrorCategory = err.category;
  const retryable: boolean = err.isRetryable();

  const catalog: CatalogV1 = await read.catalog(engine);
  const inPred: PropertyInPredicate = { key: "tag", op: "in", values: ["a"] };
  const orPred: PropertyOrGroup = {
    op: "or",
    predicates: [inPred, { key: "n", op: "eq", value: 1 }],
  };
  const exprs: PropertyPredicateExpr[] = [orPred];
  const f3Search = await engine.searchTextOnly("needle", {
    filter: { propertyPredicates: exprs },
  });

  const nbrOpts: NeighborsOptions = { limit: 50, cursor: "fdbgc1.example" };
  const nbrPage: GraphNeighborsPageV1 = await graph.neighbors(
    engine,
    "root",
    1,
    "outgoing",
    undefined,
    nbrOpts,
  );
  const trunc: GraphTruncationReasonV1 | null = nbrPage.truncationReason;

  const expandReq: GraphExpandRequestV1 = {
    schemaVersion: 1,
    seed: { schemaVersion: 1, type: "explicit", logicalIds: [{ space: "logical", value: "root" }] },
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
    cursor: nbrPage.nextCursor ?? undefined,
  };
  const expandRes: GraphExpandResultV1 = await graph.expand(engine, expandReq);
  const expandVersion: 2 = expandRes.schemaVersion;

  const ro: Engine = await Engine.openReadonly(path, { useDefaultEmbedder: false });
  const isRo: boolean = ro.isReadonly;
  return { p50, field, reason, catKind, retryable, catalog, f3Search, trunc, expandVersion, isRo };
}

void resolveInstalledEvidence;
void checkInstalled0839Surface;
