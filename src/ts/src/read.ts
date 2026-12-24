import { decodeStoredHeadCoverage } from "./coverage.js";
// The governed `read.*` namespace (Slice 30 — G2 / G3; Slice 35 — G4).
//
// Per `dev/adr/ADR-0.8.0-supersede-five-verb-surface-cap.md` (B1 `read.*`), this
// module exposes the governed read verbs beside `admin`:
//
//   * read.get / read.getMany — active-only point lookup by `logicalId`
//     (active = `superseded_at IS NULL`). Not-found is a normal `null` (a typed
//     NotFound class is reserved for a later slice), never a thrown error.
//   * read.collection / read.mutations — paginated op-store read-back over
//     `operational_mutations` with a MANDATORY `limit` + `afterId` cursor.
//   * read.list (G4 / Slice 35) — list active canonical nodes of a given `kind`,
//     optionally filtered by typed predicates (AND-combined), up to `limit` rows.
//     Injection-safe: values are bound parameters; paths must be from the allowlist.
//   * read.projectionStatus (0.8.22 Slice 22) — pure current dense-runtime
//     status for declared projections, distinct from `read.projections`.
//
// The retrieval verbs ride the ReaderWorkerPool DEFERRED-tx path. The pure
// `read.projections` and `read.projectionStatus` introspection queries instead
// use the ordinarily opened engine and may briefly take its connection lock;
// they neither write, configure, nor schedule work, and promise no separately
// opened read-only SQLite mode. This module funnels every native error through
// `rethrowTyped` and converts native rows into the public SDK shapes.

import {
  native,
  type NativeFilterTermInput,
  type NativeNodeRecord,
  type NativeOpStoreRow,
  type NativeOperationalCollectionInfo,
  type NativeVisibilityStateV1,
  type NativeCatalogV1,
  type NativeNodePageV1,
  type NativeOperationalStatePageV1,
  type NativeOperationalStateRecordV1,
  type NativePageRequestV1,
  type NativePredicateInput,
  type NativeProjectionRuntimeStatus,
  type NativeEmbeddingReadiness,
} from "./binding.js";
import {
  InvalidArgumentError,
  PageError,
  ProjectionGenerationError,
  rethrowTyped,
} from "./errors.js";
import {
  decodeNativeProperties,
  encodePropertyPredicate,
  encodePropertyPredicates,
  type PropertyEntityClass,
  type PropertyMap,
  type PropertyPredicateExpr,
} from "./properties.js";
import { validateFfiString } from "./validation.js";
import { nativeFrozenContext } from "./search.js";
import type {
  DenseReadiness,
  Engine,
  Filter,
  FilterTerm,
  ProjectionRole,
  ProjectionRuntimeStatus,
  ProjectionRuntimeUnavailabilityReason,
  ProjectionStatusDenseReadiness,
  MutationProjectionStatusRequestV1,
  MutationProjectionStatusV1,
  ProjectionGenerationStatusV1,
  EmbeddingReadiness,
  FrozenReadContextV1,
  ProjectionSpec,
} from "./index.js";

/** Slice 30 (G2) — an active canonical node row from `read.get`/`read.getMany`. */
/**
 * 0.8.20 Slice 10b (R-20-RV / R-20-NV) — the read view.
 *
 * Every field is a RELAXATION and every default is the STRICT view, so omitting
 * `view` entirely reproduces the shipped read behaviour exactly. Flags compose
 * independently: each drops exactly one predicate and no other.
 *
 * Mirrors the Python `ReadView` (cross-binding parity; `camelCase` here,
 * `snake_case` there).
 *
 * World-time only — there is deliberately no `historyAsOf`.
 */
export interface ReadView {
  /** Relax `superseded_at IS NULL` — include historical versions. */
  includeSuperseded?: boolean;
  /** Relax `state = 'active'` — include non-active lifecycle states. */
  includeInactive?: boolean;
  /** Relax the validity window entirely (ignores `validAsOf`). */
  includeOutOfWindow?: boolean;
  /** Validity instant, INTEGER epoch SECONDS. Omitted means now. */
  validAsOf?: number;
}

/**
 * 0.8.20 Slice 10b (R-20-NV) — one node that crossed a validity boundary.
 *
 * A node whose window opened AND closed inside the interrogated interval
 * carries both fields, so they are independent nullables rather than an enum.
 *
 * Both boundary fields are ALWAYS PRESENT on this PUBLIC type and are
 * `number | null` — `null` means "this boundary was not crossed in the
 * interrogated interval".
 *
 * That `null` is manufactured HERE, not by napi. The native layer OMITS the
 * property when the Rust `Option<i64>` is `None` (see `NativeBoundaryCrossing`
 * in binding.ts for the napi-derive codegen that proves it), so the mapper
 * below normalises `undefined → null` with `?? null` — the same normalisation
 * `index.ts` already applies to `ceScore`. Public consumers therefore see one
 * shape, and it mirrors the Python `BoundaryCrossing`, whose fields are
 * `int | None` (cross-binding parity; `camelCase` here, `snake_case` there).
 */
export interface BoundaryCrossing {
  node: NodeRecord;
  becameValidAt: number | null;
  becameInvalidAt: number | null;
}

export interface NodeRecord {
  logicalId: string;
  kind: string;
  body: string;
  /** Interim id carrier (parity with `SearchHit.id`). */
  writeCursor: number;
  properties?: PropertyMap | null;
}

/** Registered operational-collection schema and retention metadata. */
export interface OperationalCollectionInfo {
  name: string;
  kind: string;
  schemaJson: string;
  retentionJson: string;
  formatVersion: number;
  createdAt: number;
}

/** Content-free visibility snapshot of the database (`EP-01`). */
export interface VisibilityStateV1 {
  schemaVersion: number;
  databaseId: string;
  generation: number;
  nonce: string;
  canonicalWriteBoundary: number;
  projectionCursor: number;
}

/** Hard work/size caps and observed consumption for `read.catalog()` (`ADR #112`). */
export interface CatalogBoundsV1 {
  sectionItemCap: number;
  rowScanCap: number;
  responseByteCap: number;
  namePreviewBytes: number;
  workDeadlineMs: number;
  examined: number;
  metadataBytes: number;
  reservedEnvelopeBytes: number;
}

/** One active canonical node or edge kind summary from `read.catalog()`. */
export interface CatalogKindCountV1 {
  kind: string;
  nameComplete: boolean;
  count: number;
  exact: boolean;
}

/** One declared or observed property key summary from `read.catalog()`. */
export interface CatalogPropertyKeyV1 {
  entityClass: PropertyEntityClass;
  key: string;
  nameComplete: boolean;
  declaredFilterable: boolean;
  declaredSearchable: boolean;
}

/** One operational collection summary from `read.catalog()`. */
export interface CatalogCollectionEntryV1 {
  name: string;
  nameComplete: boolean;
  mode: string;
  engineOwned: boolean;
  payloadAvailable: boolean;
  scopedEntryCount: number | null;
  countExact: boolean;
}

/** One declared projection summary from `read.catalog()`. */
export interface CatalogProjectionEntryV1 {
  entityClass: PropertyEntityClass;
  name: string;
  nameComplete: boolean;
  roles: ProjectionRole[];
  fts: boolean;
  vector: boolean;
  denseReadiness: ProjectionStatusDenseReadiness;
}

/** Content-free embedder runtime and profile summary from `read.catalog()`. */
export interface CatalogEmbedderSummaryV1 {
  runtimeAvailable: boolean;
  runtimeUnavailabilityReason: ProjectionRuntimeUnavailabilityReason;
  profileConfigured: boolean;
  profileName: string | null;
  profileRevision: string | null;
  dimension: number | null;
  quantMode: string | null;
}

/** Top-level namespace entry counts from `read.catalog()`. */
export interface CatalogNamespaceCountsV1 {
  nodes: number;
  edges: number;
  operationalStateEntries: number;
  operationalMutationEntries: number;
  nodesExact: boolean;
  edgesExact: boolean;
  operationalStateExact: boolean;
  operationalMutationsExact: boolean;
}

/** Bounded, snapshot-consistent, scope-isolated store catalog (`ADR #112`). */
export interface CatalogV1 {
  schemaVersion: number;
  dbSchemaVersion: number;
  exact: boolean;
  timeCapped: boolean;
  collectionsComplete: boolean;
  projectionsComplete: boolean;
  kindsComplete: boolean;
  edgeKindsComplete: boolean;
  propertyKeysComplete: boolean;
  operationalGroupsComplete: boolean;
  bounds: CatalogBoundsV1;
  kinds: CatalogKindCountV1[];
  edgeKinds: CatalogKindCountV1[];
  propertyKeys: CatalogPropertyKeyV1[];
  operationalCollections: CatalogCollectionEntryV1[];
  projections: CatalogProjectionEntryV1[];
  embedder: CatalogEmbedderSummaryV1;
  namespaceCounts: CatalogNamespaceCountsV1;
}

/** Slice 30 (G3) — one `operational_mutations` row from `read.collection`/`read.mutations`. */
export interface OpStoreRow {
  /** Autoincrement PK and the `afterId` cursor key. */
  id: number;
  collection: string;
  recordKey: string;
  opKind: string;
  /** The stored `payload_json`. */
  payload: string;
  schemaId: string | null;
  writeCursor: number;
}

/** Opaque authenticated continuation. Its contents are not a public contract. */
export type PageCursor = string;

/** Versioned bounded page request. */
export interface PageRequestV1 {
  schemaVersion: 1;
  limit: number;
  cursor?: PageCursor | null;
}

/** Stable keyset page under one frozen read context. */
export interface PageV1<T> {
  schemaVersion: 1;
  items: T[];
  nextCursor: PageCursor | null;
}

/** Current record from a governed `latest_state` collection. */
export interface OperationalStateRecordV1 {
  schemaVersion: 1;
  collection: string;
  recordKey: string;
  payload: string;
  schemaId: string | null;
  writeCursor: number;
}

/** Options for `read.collection` / `read.mutations`. `limit` is MANDATORY. */
export interface ReadCollectionOptions {
  /** Exclusive after-id cursor for the next page. */
  afterId?: number;
  /** Required page cap; the engine clamps it to the ~1M cap (no unbounded read). */
  limit: number;
}

/**
 * G4 (Slice 35) — closed predicate for `read.list` filter.
 *
 * `type` ∈ `{"eq","gt","gte","lt","lte"}` (exactly, per ADR D-F1).
 * `path` must be from the engine allowlist (`$.status`, `$.priority`, `$.tags`,
 * `$.kind`, `$.created_at`); non-allowlisted paths throw `InvalidFilterError`.
 * `value` is `string | number | boolean` — mapped to the Rust `ScalarValue`.
 */
export interface Predicate {
  type: "eq" | "gt" | "gte" | "lt" | "lte";
  path: string;
  value: string | number | boolean;
}

async function intercept<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return await fn();
  } catch (err) {
    rethrowTyped(err);
  }
}

function projectionResponseEnum<T extends string>(
  value: string,
  allowed: readonly T[],
  fieldPath: string,
): T {
  if (!allowed.includes(value as T)) {
    throw new ProjectionGenerationError(
      `projection generation projection_generation_corrupt at ${fieldPath}`,
      "projection_generation_corrupt",
      fieldPath,
    );
  }
  return value as T;
}

export function toNodeRecord(n: NativeNodeRecord): NodeRecord {
  return {
    logicalId: n.logicalId,
    kind: n.kind,
    body: n.body,
    writeCursor: n.writeCursor,
    properties: decodeNativeProperties(n.properties),
  };
}

function toOperationalCollectionInfo(
  c: NativeOperationalCollectionInfo,
): OperationalCollectionInfo {
  return {
    name: c.name,
    kind: c.kind,
    schemaJson: c.schemaJson,
    retentionJson: c.retentionJson,
    formatVersion: c.formatVersion,
    createdAt: c.createdAt,
  };
}

function toOpStoreRow(n: NativeOpStoreRow): OpStoreRow {
  return {
    id: n.id,
    collection: n.collection,
    recordKey: n.recordKey,
    opKind: n.opKind,
    payload: n.payload,
    schemaId: n.schemaId,
    writeCursor: n.writeCursor,
  };
}

function toProjectionRuntimeStatus(n: NativeProjectionRuntimeStatus): ProjectionRuntimeStatus {
  return {
    vectorCoverage: decodeStoredHeadCoverage(n.vectorCoverage),
    runtimeEmbedderAvailable: n.runtimeEmbedderAvailable,
    runtimeUnavailabilityReason: n.runtimeUnavailabilityReason as ProjectionRuntimeStatus["runtimeUnavailabilityReason"],
    projections: n.projections.map((entry) => ({
      name: entry.name,
      entityClass: entry.entityClass as PropertyEntityClass,
      denseReadiness: entry.denseReadiness as ProjectionRuntimeStatus["projections"][number]["denseReadiness"],
    })),
    vectorUnsupportedKinds: n.vectorUnsupportedKinds,
  };
}

function toEmbeddingReadiness(n: NativeEmbeddingReadiness): EmbeddingReadiness {
  return {
    state: n.state as EmbeddingReadiness["state"], usableEmbedder: n.usableEmbedder,
    pendingCount: n.pendingCount, affectedKinds: n.affectedKinds,
    code: (n.code ?? null) as EmbeddingReadiness["code"],
    operation: (n.operation ?? null) as EmbeddingReadiness["operation"],
    remediations: n.remediations, documentationUrl: n.documentationUrl ?? null,
  };
}

function validateLimit(limit: number): void {
  if (!Number.isInteger(limit) || limit < 0) {
    throw new RangeError("read.collection/read.mutations require a non-negative integer limit");
  }
}

function nativePageRequest(page: PageRequestV1): NativePageRequestV1 {
  const unknown = Object.keys(page).filter(
    (key) => !["schemaVersion", "limit", "cursor"].includes(key),
  );
  if (unknown.length > 0) {
    throw new InvalidArgumentError(`PageRequestV1 has unknown field ${unknown.sort()[0]}`);
  }
  if (page.schemaVersion !== 1) {
    throw new PageError(
      "unsupported_schema_version at /schemaVersion",
      "unsupported_schema_version",
      "/schemaVersion",
    );
  }
  if (!Number.isInteger(page.limit) || page.limit < 1 || page.limit > 250) {
    throw new PageError("invalid_page_limit at /limit", "invalid_page_limit", "/limit");
  }
  if (page.cursor !== undefined && page.cursor !== null) {
    validateFfiString(page.cursor);
  }
  return {
    schemaVersion: page.schemaVersion,
    limit: page.limit,
    cursor: page.cursor ?? undefined,
  };
}

function requirePageResponseV1(schemaVersion: number): 1 {
  if (schemaVersion !== 1) {
    throw new PageError(
      "unsupported_schema_version at /schemaVersion",
      "unsupported_schema_version",
      "/schemaVersion",
    );
  }
  return schemaVersion;
}

function toOperationalStateRecord(
  record: NativeOperationalStateRecordV1,
): OperationalStateRecordV1 {
  return {
    schemaVersion: requirePageResponseV1(record.schemaVersion),
    collection: record.collection,
    recordKey: record.recordKey,
    payload: record.payload,
    schemaId: record.schemaId ?? null,
    writeCursor: record.writeCursor,
  };
}

function toNodePage(page: NativeNodePageV1): PageV1<NodeRecord> {
  return {
    schemaVersion: requirePageResponseV1(page.schemaVersion),
    items: page.items.map(toNodeRecord),
    nextCursor: page.nextCursor ?? null,
  };
}

function toOperationalStatePage(
  page: NativeOperationalStatePageV1,
): PageV1<OperationalStateRecordV1> {
  return {
    schemaVersion: requirePageResponseV1(page.schemaVersion),
    items: page.items.map(toOperationalStateRecord),
    nextCursor: page.nextCursor ?? null,
  };
}

/** Convert a public `Predicate` to the native `NativePredicateInput` shape. */
function toNativePredicate(pred: Predicate): NativePredicateInput {
  const native: NativePredicateInput = { type: pred.type, path: pred.path };
  if (typeof pred.value === "boolean") {
    native.valueBool = pred.value;
  } else if (typeof pred.value === "number") {
    if (!Number.isInteger(pred.value)) {
      throw new InvalidArgumentError(
        `predicate numeric value must be an integer; got ${pred.value}`,
      );
    }
    native.valueInt = pred.value;
  } else {
    validateFfiString(pred.value);
    native.valueStr = pred.value;
  }
  return native;
}

/**
 * 0.8.11 Slice 40 (#17) — convert a unified `FilterTerm` to the native
 * `NativeFilterTermInput` shape. String values clear the FFI surrogate guard;
 * the engine performs the authoritative total dispatch (constant-folds +
 * `json_extract`).
 */
function toNativeFilterTerm(t: FilterTerm): NativeFilterTermInput {
  switch (t.term) {
    case "source_type":
      validateFfiString(t.value);
      return { term: "source_type", valueStr: t.value };
    case "kind":
      validateFfiString(t.value);
      return { term: "kind", valueStr: t.value };
    case "created_after":
      if (!Number.isInteger(t.value)) {
        throw new InvalidArgumentError(
          `created_after must be an integer (unix seconds); got ${t.value}`,
        );
      }
      return { term: "created_after", valueInt: t.value };
    case "status":
      validateFfiString(t.value);
      return { term: "status", valueStr: t.value };
    case "json":
      return { term: "json", predicate: toNativePredicate(t.predicate) };
    case "property":
      return { term: "property", propertyPredicate: encodePropertyPredicate(t.predicate) };
  }
}

export const read = {
  /**
   * `read.get` — return the ACTIVE node carrying `logicalId`, or `null` if
   * absent. Active-only (`superseded_at IS NULL`): a superseded version is never
   * returned. A missing/superseded id is a normal `null`, not a thrown error.
   */
  async get(engine: Engine, logicalId: string, view?: ReadView): Promise<NodeRecord | null> {
    validateFfiString(logicalId);
    const n = await intercept(() => native.readGet(engine._native, logicalId, view));
    return n === null ? null : toNodeRecord(n);
  },

  /**
   * `read.getMany` — return one slot per requested id, in REQUEST ORDER. A
   * missing/superseded id yields `null` in its slot (partial, never
   * all-or-nothing).
   */
  async getMany(
    engine: Engine,
    logicalIds: string[],
    view?: ReadView,
  ): Promise<(NodeRecord | null)[]> {
    for (const id of logicalIds) validateFfiString(id);
    const rows = await intercept(() => native.readGetMany(engine._native, logicalIds, view));
    return rows.map((n) => (n === null ? null : toNodeRecord(n)));
  },

  /**
   * `read.collection` — paginated op-store read-back over
   * `operational_mutations`, `ORDER BY id`. `options.limit` is MANDATORY (the
   * engine clamps it to a ~1M cap); `options.afterId` is the exclusive cursor.
   */
  async collection(
    engine: Engine,
    collection: string,
    options: ReadCollectionOptions,
  ): Promise<OpStoreRow[]> {
    validateFfiString(collection);
    validateLimit(options.limit);
    const rows = await intercept(() => native.readCollection(engine._native, collection, options));
    return rows.map(toOpStoreRow);
  },

  /**
   * `read.mutations` — mutation-log-oriented alias surface over the same
   * op-store read-back as `read.collection` (identical args + semantics).
   */
  async mutations(
    engine: Engine,
    collection: string,
    options: ReadCollectionOptions,
  ): Promise<OpStoreRow[]> {
    validateFfiString(collection);
    validateLimit(options.limit);
    const rows = await intercept(() => native.readMutations(engine._native, collection, options));
    return rows.map(toOpStoreRow);
  },

  /**
   * G4 (Slice 35) — `read.list`: list active `canonical_nodes` of a given `kind`,
   * optionally filtered by closed `Predicate` objects (AND-combined), up to `limit`
   * rows (default 100). Returns active-only nodes (`superseded_at IS NULL`).
   *
   * `predicates` must use paths from the allowlist (`$.status`, `$.priority`,
   * `$.tags`, `$.kind`, `$.created_at`); non-allowlisted paths throw `InvalidFilterError`.
   * Values are always bound as SQL parameters — injection-safe per ADR D-F4.
   * An empty or omitted `predicates` returns all active nodes of the kind (unfiltered).
   */
  async list(
    engine: Engine,
    kind: string,
    predicates?: Predicate[],
    limit = 100,
    filter?: Filter,
    view?: ReadView,
  ): Promise<NodeRecord[]> {
    validateFfiString(kind);
    validateLimit(limit);
    // 0.8.11 Slice 40 (#17): the additive unified-grammar path. Passing `filter`
    // routes to the engine's authoritative total dispatch (`json` →
    // `json_extract`; `status`/`created_after` → allowlisted json-paths;
    // `kind`/`source_type` constant-fold vs the partition `kind` — a
    // contradicting fold returns `[]` without touching SQL). `predicates` and
    // `filter` are mutually exclusive. This stays the SAME governed `read.list`
    // verb (no new surface member). Mirrors the Python `read.list(filter=...)`.
    if (filter !== undefined) {
      if (predicates !== undefined && predicates.length > 0) {
        throw new InvalidArgumentError(
          "read.list: pass either `predicates` or `filter`, not both",
        );
      }
      const propertyPredicates: PropertyPredicateExpr[] = [];
      for (const term of filter.terms) {
        if (term.term === "property") {
          propertyPredicates.push(term.predicate);
        }
      }
      if (propertyPredicates.length > 0) {
        encodePropertyPredicates(propertyPredicates);
      }
      const terms = filter.terms.map(toNativeFilterTerm);
      const rows = await intercept(() =>
        native.readListFilter(engine._native, kind, terms, limit, view),
      );
      return rows.map(toNodeRecord);
    }
    const nativePredicates = predicates?.map(toNativePredicate);
    const rows = await intercept(() =>
      native.readList(engine._native, kind, nativePredicates, limit, view),
    );
    return rows.map(toNodeRecord);
  },

  /** Read one stable page of canonical logical nodes under `context`. */
  async canonicalPage(
    engine: Engine,
    kind: string,
    context: FrozenReadContextV1,
    page: PageRequestV1,
  ): Promise<PageV1<NodeRecord>> {
    validateFfiString(kind);
    return toNodePage(
      await intercept(() =>
        native.readCanonicalPage(
          engine._native,
          kind,
          nativeFrozenContext(context),
          nativePageRequest(page),
        ),
      ),
    );
  },

  /** Return all registered operational collections ordered by `name ASC`. */
  async operationalCollections(engine: Engine): Promise<OperationalCollectionInfo[]> {
    const rows = await intercept(() => native.readOperationalCollections(engine._native));
    return rows.map(toOperationalCollectionInfo);
  },

  /** Return metadata for one registered operational collection by `name`, or `null` if absent. */
  async operationalCollection(
    engine: Engine,
    name: string,
  ): Promise<OperationalCollectionInfo | null> {
    validateFfiString(name);
    const row = await intercept(() => native.readOperationalCollectionInfo(engine._native, name));
    return row === null ? null : toOperationalCollectionInfo(row);
  },

  /** Return the database's content-free visibility state on one reader snapshot (`EP-01`). */
  async visibilityState(engine: Engine): Promise<VisibilityStateV1> {
    const state: NativeVisibilityStateV1 = await intercept(() =>
      native.readVisibilityState(engine._native),
    );
    return {
      schemaVersion: state.schemaVersion,
      databaseId: state.databaseId,
      generation: state.generation,
      nonce: state.nonce,
      canonicalWriteBoundary: state.canonicalWriteBoundary,
      projectionCursor: state.projectionCursor,
    };
  },

  /** Return a bounded, snapshot-consistent, scope-isolated store catalog (`ADR #112`). */
  async catalog(engine: Engine): Promise<CatalogV1> {
    const raw: NativeCatalogV1 = await intercept(() => native.readCatalog(engine._native));
    return {
      schemaVersion: raw.schemaVersion,
      dbSchemaVersion: raw.dbSchemaVersion,
      exact: raw.exact,
      timeCapped: raw.timeCapped,
      collectionsComplete: raw.collectionsComplete,
      projectionsComplete: raw.projectionsComplete,
      kindsComplete: raw.kindsComplete,
      edgeKindsComplete: raw.edgeKindsComplete,
      propertyKeysComplete: raw.propertyKeysComplete,
      operationalGroupsComplete: raw.operationalGroupsComplete,
      bounds: { ...raw.bounds },
      kinds: raw.kinds.map((k) => ({ ...k })),
      edgeKinds: raw.edgeKinds.map((k) => ({ ...k })),
      propertyKeys: raw.propertyKeys.map((p) => ({
        entityClass: p.entityClass as PropertyEntityClass,
        key: p.key,
        nameComplete: p.nameComplete,
        declaredFilterable: p.declaredFilterable,
        declaredSearchable: p.declaredSearchable,
      })),
      operationalCollections: raw.operationalCollections.map((c) => ({
        name: c.name,
        nameComplete: c.nameComplete,
        mode: c.mode,
        engineOwned: c.engineOwned,
        payloadAvailable: c.payloadAvailable,
        scopedEntryCount: c.scopedEntryCount ?? null,
        countExact: c.countExact,
      })),
      projections: raw.projections.map((p) => ({
        entityClass: p.entityClass as PropertyEntityClass,
        name: p.name,
        nameComplete: p.nameComplete,
        roles: [...p.roles] as ProjectionRole[],
        fts: p.fts,
        vector: p.vector,
        denseReadiness: p.denseReadiness as ProjectionStatusDenseReadiness,
      })),
      embedder: {
        runtimeAvailable: raw.embedder.runtimeAvailable,
        runtimeUnavailabilityReason: raw.embedder
          .runtimeUnavailabilityReason as ProjectionRuntimeUnavailabilityReason,
        profileConfigured: raw.embedder.profileConfigured,
        profileName: raw.embedder.profileName ?? null,
        profileRevision: raw.embedder.profileRevision ?? null,
        dimension: raw.embedder.dimension ?? null,
        quantMode: raw.embedder.quantMode ?? null,
      },
      namespaceCounts: { ...raw.namespaceCounts },
    };
  },

  /** Read one current value from a governed `latest_state` collection. */
  async operationalState(
    engine: Engine,
    collection: string,
    recordKey: string,
    context?: FrozenReadContextV1,
  ): Promise<OperationalStateRecordV1 | null> {
    validateFfiString(collection);
    validateFfiString(recordKey);
    const record = await intercept(() =>
      native.readOperationalState(
        engine._native,
        collection,
        recordKey,
        context === undefined ? undefined : nativeFrozenContext(context),
      ),
    );
    return record === null ? null : toOperationalStateRecord(record);
  },

  /** Read one stable page from a governed `latest_state` collection. */
  async operationalStatePage(
    engine: Engine,
    collection: string,
    context: FrozenReadContextV1,
    page: PageRequestV1,
  ): Promise<PageV1<OperationalStateRecordV1>> {
    validateFfiString(collection);
    return toOperationalStatePage(
      await intercept(() =>
        native.readOperationalStatePage(
          engine._native,
          collection,
          nativeFrozenContext(context),
          nativePageRequest(page),
        ),
      ),
    );
  },

  /**
   * `read.crossedBoundarySince` (R-20-NV) — nodes that crossed a validity
   * boundary in `(since, asOf]`.
   *
   * `since` is an INTEGER epoch-second instant and the upper bound is the
   * view's own `validAsOf` (defaulting to now). Both are bound parameters, so
   * the answer is deterministic for a fixed pair.
   *
   * A node whose window opened AND closed inside the interval reports both
   * boundaries. Rows with no window (every row predating schema step 22) can
   * never cross one, so they never appear.
   *
   * World-time only — this asks what was true in the world, never what the
   * database believed.
   */
  async crossedBoundarySince(
    engine: Engine,
    since: number,
    view?: ReadView,
  ): Promise<BoundaryCrossing[]> {
    if (!Number.isInteger(since)) {
      throw new InvalidArgumentError(
        `read.crossedBoundarySince requires an integer \`since\`; got ${since}`,
      );
    }
    const rows = await intercept(() =>
      native.crossedBoundarySince(engine._native, since, view),
    );
    return rows.map((c) => ({
      node: toNodeRecord(c.node),
      // napi OMITS these when the Rust `Option` is `None` → `undefined`.
      // Normalise to `null` so the public shape is total (see the doc comment
      // on `BoundaryCrossing`).
      becameValidAt: c.becameValidAt ?? null,
      becameInvalidAt: c.becameInvalidAt ?? null,
    }));
  },

  /**
   * 0.8.20 Slice 15d (R-20-PR) — `read.projections` introspection. Returns every
   * declared {@link ProjectionSpec} (sorted by name), so a caller can inspect
   * current registry state — and the destructive delta a change would cause —
   * BEFORE calling `Engine.configureProjections`. This pure introspection query
   * may briefly take the ordinarily opened engine connection lock; it is not a
   * ReaderWorkerPool request and does not promise a separate read-only SQLite
   * connection.
   */
  async projections(engine: Engine): Promise<ProjectionSpec[]> {
    const specs = await intercept(() => engine._native.readProjections());
    return specs.map((s) => ({
      name: s.name,
      roles: s.roles as ProjectionRole[],
      fts: s.fts,
      ftsTokenizer: s.ftsTokenizer ?? null,
      vector: s.vector,
      vectorEmbedder: s.vectorEmbedder ?? null,
      ...(s.source === undefined || s.source === null ? {} : { source: s.source }),
      // 0.8.20 Slice 20 (R-20-DR) — engine-set readiness read metadata
      // ("unavailable"/"embedding"/"ready"; null when there is no vector
      // sub-object).
      vectorDenseReadiness: (s.vectorDenseReadiness ?? null) as DenseReadiness | null,
      ...(s.entityClass === undefined || s.entityClass === null
        ? {}
        : { entityClass: s.entityClass as PropertyEntityClass }),
      ...(s.vectorKinds === undefined || s.vectorKinds === null
        ? {}
        : { vectorKinds: s.vectorKinds }),
    }));
  },

  /**
   * Return current dense-runtime facts without changing projection configuration
   * or scheduling work. This is distinct from the decorated declaration returned
   * by {@link projections}. It may briefly take the ordinarily opened engine
   * connection lock; it is not a ReaderWorkerPool request and does not promise a
   * separate read-only SQLite connection.
   */
  async projectionStatus(engine: Engine): Promise<ProjectionRuntimeStatus> {
    return toProjectionRuntimeStatus(
      await intercept(() => engine._native.readProjectionStatus()),
    );
  },
  async projectionGenerationStatus(engine: Engine): Promise<ProjectionGenerationStatusV1> {
    const value = await intercept(() => engine._native.readProjectionGenerationStatus());
    if (value.schemaVersion !== 1) {
      throw new ProjectionGenerationError(
        "projection generation unsupported_schema_version at /schemaVersion",
        "unsupported_schema_version",
        "/schemaVersion",
      );
    }
    return {
      ...value,
      schemaVersion: 1,
      origin: projectionResponseEnum(
        value.origin,
        ["fresh", "legacy_unverified", "configuration", "rebuild"] as const,
        "/origin",
      ),
      readiness: projectionResponseEnum(
        value.readiness,
        ["ready", "processing", "blocked", "degraded"] as const,
        "/readiness",
      ),
      runtimeState: projectionResponseEnum(
        value.runtimeState,
        ["absent", "usable"] as const,
        "/runtimeState",
      ),
    };
  },
  async mutationProjectionStatus(
    engine: Engine,
    request: MutationProjectionStatusRequestV1,
  ): Promise<MutationProjectionStatusV1> {
    const value = await intercept(() => engine._native.readMutationProjectionStatus(request));
    if (value.schemaVersion !== 1) {
      throw new ProjectionGenerationError(
        "projection generation unsupported_schema_version at /schemaVersion",
        "unsupported_schema_version",
        "/schemaVersion",
      );
    }
    return {
      ...value,
      schemaVersion: 1,
      readiness: projectionResponseEnum(
        value.readiness,
        ["ready", "processing", "blocked", "degraded"] as const,
        "/readiness",
      ),
      runtimeState: projectionResponseEnum(
        value.runtimeState,
        ["absent", "usable"] as const,
        "/runtimeState",
      ),
    };
  },
  async embeddingReadiness(engine: Engine): Promise<EmbeddingReadiness> {
    return toEmbeddingReadiness(await intercept(() => engine._native.readEmbeddingReadiness()));
  },
};
