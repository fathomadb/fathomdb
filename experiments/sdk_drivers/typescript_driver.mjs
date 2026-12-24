#!/usr/bin/env node
// Fixed one-repetition TypeScript SDK benchmark boundary. stdout is protocol only.

import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { basename, isAbsolute } from 'node:path';

const require = createRequire(import.meta.url);
const V1_PROTOCOL = 'sdk.driver.v1';
const V2_PROTOCOL = 'sdk.driver.v2';
const v1Operations = [
  'engine.search_text_only',
  'engine.search_projected_text',
  'engine.search',
  'read.get',
  'graph.neighbors',
];
const allOperations = [
  ...v1Operations,
  'engine.open',
  'engine.write',
  'engine.write_with_options',
  'engine.actuate',
  'engine.erase_source',
  'engine.purge',
  'engine.freeze_read_context',
  'engine.search_frozen',
  'engine.search_expand_frozen',
  'engine.search_with_evidence',
  'engine.resolve_evidence',
  'engine.resolve_evidence_many',
  'engine.resolve_graph_evidence',
  'graph.expand',
  'graph.search_expand',
];
const searchOperations = [
  'engine.search_text_only',
  'engine.search_projected_text',
  'engine.search',
  'engine.search_frozen',
  'engine.search_with_evidence',
];
const hybridOperations = [
  'engine.open',
  'engine.search',
  'engine.search_frozen',
  'engine.search_expand_frozen',
  'engine.search_with_evidence',
  'graph.search_expand',
];
const mutatingOperations = [
  'engine.write',
  'engine.write_with_options',
  'engine.actuate',
  'engine.erase_source',
  'engine.purge',
];
const receiptOperations = new Set([
  'engine.open',
  'engine.write',
  'engine.write_with_options',
  'engine.actuate',
  'engine.erase_source',
  'engine.purge',
  'engine.freeze_read_context',
  'engine.resolve_evidence',
  'engine.resolve_evidence_many',
  'engine.resolve_graph_evidence',
]);
const defaultPackageRoot = new URL('../../src/ts/', import.meta.url);

function packageUrls(request) {
  // An attested arm may point at a package built from another source tree.
  const root = typeof request.package_root === 'string'
    ? new URL(`file://${request.package_root.replace(/\/?$/, '/')}`)
    : defaultPackageRoot;
  return { packageJson: new URL('package.json', root), packageEntry: new URL('dist/index.js', root) };
}

class DriverFailure extends Error {
  constructor(code) {
    super(code);
    this.name = 'DriverFailure';
    this.code = code;
  }
}

function object(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function keys(value, allowed) {
  if (!object(value) || Object.keys(value).some((key) => !allowed.includes(key))) {
    throw new DriverFailure('invalid_request');
  }
}

function safeInteger(value, low, high) {
  if (!Number.isSafeInteger(value) || value < low || value > high) {
    throw new DriverFailure('invalid_request');
  }
  return value;
}

function u64String(value) {
  if (typeof value === 'number') {
    if (!Number.isSafeInteger(value) || value < 0) {
      throw new DriverFailure('invalid_request');
    }
    return String(value);
  }
  if (typeof value === 'string' && /^(?:0|[1-9][0-9]*)$/.test(value)) {
    const parsed = BigInt(value);
    if (parsed >= 0n && parsed <= 0xffff_ffff_ffff_ffffn) {
      return value;
    }
  }
  throw new DriverFailure('invalid_request');
}

function validateScopePolicy(policy) {
  if (policy === undefined || policy === 'unscoped') return;
  if (object(policy)) {
    const policyKeys = Object.keys(policy);
    if (policyKeys.length === 1 && policyKeys[0] === 'scoped' &&
        typeof policy.scoped === 'string' && policy.scoped.length > 0) {
      return;
    }
  }
  throw new DriverFailure('invalid_request');
}

function validateDatabasePathMap(value, queryIds, expectList) {
  if (!object(value)) throw new DriverFailure('invalid_request');
  for (const [qid, entry] of Object.entries(value)) {
    if (!queryIds.has(qid)) throw new DriverFailure('invalid_request');
    if (expectList) {
      if (!Array.isArray(entry) || entry.some((p) => typeof p !== 'string' || !isAbsolute(p))) {
        throw new DriverFailure('invalid_request');
      }
    } else if (typeof entry !== 'string' || !isAbsolute(entry)) {
      throw new DriverFailure('invalid_request');
    }
  }
}

function argumentSpec(operationId, isV2) {
  switch (operationId) {
    case 'engine.search_text_only':
      return { required: ['limit', 'view'], optional: [] };
    case 'engine.search_projected_text':
      return { required: ['limit', 'view', 'name', 'filter'], optional: [] };
    case 'engine.search':
      return isV2
        ? { required: ['limit', 'view'], optional: ['use_default_embedder'] }
        : { required: ['limit', 'view', 'use_default_embedder'], optional: [] };
    case 'read.get':
      return { required: ['view'], optional: [] };
    case 'graph.neighbors':
      return { required: ['depth', 'view'], optional: [] };
    case 'engine.open':
      return { required: ['view'], optional: ['use_default_embedder'] };
    case 'engine.write':
    case 'engine.write_with_options':
    case 'engine.actuate':
    case 'engine.erase_source':
    case 'engine.purge':
    case 'engine.freeze_read_context':
    case 'engine.resolve_evidence':
    case 'engine.resolve_evidence_many':
      return { required: ['view'], optional: [] };
    case 'engine.search_frozen':
    case 'engine.search_with_evidence':
      return { required: ['limit', 'view'], optional: ['use_default_embedder'] };
    case 'engine.search_expand_frozen':
    case 'graph.search_expand':
      return {
        required: ['limit', 'depth', 'view'],
        optional: ['use_default_embedder'],
      };
    case 'graph.expand':
    case 'engine.resolve_graph_evidence':
      return {
        required: ['depth', 'view'],
        optional: [
          'direction', 'edge_kinds', 'target_kinds', 'limit',
          'include_evidence', 'edge_predicates', 'target_predicates',
        ],
      };
    default:
      throw new DriverFailure('unsupported_operation');
  }
}

function validate(request) {
  if (!object(request)) throw new DriverFailure('invalid_request');
  const schemaVersion = request.schema_version;
  if (schemaVersion !== V1_PROTOCOL && schemaVersion !== V2_PROTOCOL) {
    throw new DriverFailure('unsupported_operation');
  }
  const isV2 = schemaVersion === V2_PROTOCOL;
  const allowedTop = [
    'schema_version', 'mode', 'sdk', 'operation_id', 'operation_version',
    'database_path', 'queries', 'arguments', 'warmup_per_query', 'timeout_ms',
    'expected_native_sha256', 'normalizer', 'package_root',
  ];
  if (isV2) {
    allowedTop.push('scope_policy', 'query_database_paths', 'warmup_database_paths', 'per_query_open');
  }
  keys(request, allowedTop);

  if (request.normalizer !== undefined && !['ordered_ids', 'ordered_hits'].includes(request.normalizer)) {
    throw new DriverFailure('invalid_request');
  }
  if (request.package_root !== undefined &&
      (typeof request.package_root !== 'string' || !isAbsolute(request.package_root))) {
    throw new DriverFailure('invalid_request');
  }
  const supportedOps = isV2 ? allOperations : v1Operations;
  if (request.mode !== 'run-repetition' || request.sdk !== 'typescript' ||
      !supportedOps.includes(request.operation_id) || request.operation_version !== 1) {
    throw new DriverFailure('unsupported_operation');
  }
  if (typeof request.database_path !== 'string' || !isAbsolute(request.database_path)) {
    throw new DriverFailure('invalid_request');
  }

  const { required, optional } = argumentSpec(request.operation_id, isV2);
  keys(request.arguments, [...required, ...optional]);
  if (required.some((key) => !Object.hasOwn(request.arguments, key))) {
    throw new DriverFailure('invalid_request');
  }
  keys(request.arguments.view, ['valid_as_of']);
  safeInteger(request.arguments.view.valid_as_of, 0, Number.MAX_SAFE_INTEGER);

  if (Object.hasOwn(request.arguments, 'limit')) {
    safeInteger(request.arguments.limit, 1, 100);
  }
  if (request.operation_id === 'engine.search_projected_text') {
    if (typeof request.arguments.name !== 'string' || request.arguments.name.length === 0) {
      throw new DriverFailure('invalid_request');
    }
    const filter = request.arguments.filter;
    if (filter !== null) {
      keys(filter, ['attributes']);
      if (!Array.isArray(filter.attributes) || filter.attributes.some((pair) =>
        !Array.isArray(pair) || pair.length !== 2 || pair.some((v) => typeof v !== 'string'))) {
        throw new DriverFailure('invalid_request');
      }
    }
  }
  if (Object.hasOwn(request.arguments, 'use_default_embedder') &&
      typeof request.arguments.use_default_embedder !== 'boolean') {
    throw new DriverFailure('invalid_request');
  }
  if (request.operation_id === 'graph.neighbors') {
    safeInteger(request.arguments.depth, 1, 3);
  } else if (Object.hasOwn(request.arguments, 'depth')) {
    safeInteger(request.arguments.depth, 0, 3);
  }
  if (Object.hasOwn(request.arguments, 'direction') &&
      !['outgoing', 'incoming', 'both'].includes(request.arguments.direction)) {
    throw new DriverFailure('invalid_request');
  }
  for (const listKey of ['edge_kinds', 'target_kinds']) {
    if (Object.hasOwn(request.arguments, listKey)) {
      const list = request.arguments[listKey];
      if (!Array.isArray(list) || list.some((k) => typeof k !== 'string' || k.length === 0)) {
        throw new DriverFailure('invalid_request');
      }
    }
  }
  if (Object.hasOwn(request.arguments, 'include_evidence') &&
      typeof request.arguments.include_evidence !== 'boolean') {
    throw new DriverFailure('invalid_request');
  }
  for (const predKey of ['edge_predicates', 'target_predicates']) {
    if (Object.hasOwn(request.arguments, predKey)) {
      const preds = request.arguments[predKey];
      if (!Array.isArray(preds) || preds.some((p) => !object(p))) {
        throw new DriverFailure('invalid_request');
      }
    }
  }

  safeInteger(request.warmup_per_query, 0, 1000);
  safeInteger(request.timeout_ms, 1, 3600000);
  if (typeof request.expected_native_sha256 !== 'string' ||
      !/^[0-9a-f]{64}$/.test(request.expected_native_sha256)) {
    throw new DriverFailure('invalid_request');
  }
  if (!Array.isArray(request.queries) || request.queries.length === 0 || request.queries.length > 10000) {
    throw new DriverFailure('invalid_request');
  }
  const ids = new Set();
  const allowedQueryKeys = isV2 ? ['id', 'text', 'seed_id', 'op_payload'] : ['id', 'text'];
  for (const query of request.queries) {
    keys(query, allowedQueryKeys);
    if (typeof query.id !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/.test(query.id) ||
        ids.has(query.id) || typeof query.text !== 'string' || query.text.length === 0) {
      throw new DriverFailure('invalid_request');
    }
    if (isV2 && query.seed_id !== undefined && query.seed_id !== null &&
        (typeof query.seed_id !== 'string' || query.seed_id.length === 0)) {
      throw new DriverFailure('invalid_request');
    }
    if (isV2 && query.op_payload !== undefined && query.op_payload !== null && !object(query.op_payload)) {
      throw new DriverFailure('invalid_request');
    }
    ids.add(query.id);
  }

  if (isV2) {
    validateScopePolicy(request.scope_policy);
    if (request.per_query_open !== undefined && typeof request.per_query_open !== 'boolean') {
      throw new DriverFailure('invalid_request');
    }
    if (request.query_database_paths !== undefined) {
      validateDatabasePathMap(request.query_database_paths, ids, false);
    }
    if (request.warmup_database_paths !== undefined) {
      validateDatabasePathMap(request.warmup_database_paths, ids, true);
    }
    if (mutatingOperations.includes(request.operation_id) && request.warmup_per_query > 0) {
      if (!object(request.warmup_database_paths)) {
        throw new DriverFailure('invalid_request');
      }
      for (const qid of ids) {
        const wPaths = request.warmup_database_paths[qid];
        if (!Array.isArray(wPaths) || wPaths.length < request.warmup_per_query) {
          throw new DriverFailure('invalid_request');
        }
      }
    }
  }
}

function loadedNative() {
  const paths = Object.keys(require.cache).filter((path) => /^fathomdb\.[a-z0-9-]+\.node$/.test(basename(path)));
  if (paths.length !== 1) {
    throw new DriverFailure('native_binding_ambiguous');
  }
  return createHash('sha256').update(readFileSync(paths[0])).digest('hex');
}

function dedupeIds(ids) {
  return [...new Set(ids)];
}

function normalizeIds(result) {
  if (!object(result) || !Array.isArray(result.results)) {
    throw new DriverFailure('invalid_sdk_result');
  }
  const prefix = { logical: 'l:', content: 'h:', passage: 'p:' };
  return result.results.map((hit) => {
    if (!object(hit) || !object(hit.id) || !Object.hasOwn(prefix, hit.id.space) ||
        typeof hit.id.value !== 'string') {
      throw new DriverFailure('invalid_sdk_result');
    }
    return prefix[hit.id.space] + hit.id.value;
  });
}

function normalizeHits(result) {
  const prefix = { logical: 'l:', content: 'h:', passage: 'p:' };
  return result.results.map((hit) => {
    if (typeof hit.score !== 'number' || typeof hit.branch !== 'string') {
      throw new DriverFailure('invalid_sdk_result');
    }
    return { id: prefix[hit.id.space] + hit.id.value, score: hit.score, branch: hit.branch };
  });
}

function normalizeNode(node) {
  if (!object(node) || typeof node.logicalId !== 'string' || node.logicalId.length === 0) {
    throw new DriverFailure('invalid_sdk_result');
  }
  return `l:${node.logicalId}`;
}

function prefixLogicalId(id) {
  if (typeof id !== 'string' || id.length === 0) {
    throw new DriverFailure('invalid_sdk_result');
  }
  return id.startsWith('l:') ? id : `l:${id}`;
}

function normalizeResult(operationId, result) {
  if (receiptOperations.has(operationId)) return [];
  if (operationId === 'engine.search_with_evidence') {
    if (!object(result) || !object(result.searchResult)) {
      throw new DriverFailure('invalid_sdk_result');
    }
    return normalizeIds(result.searchResult);
  }
  if (searchOperations.includes(operationId)) return normalizeIds(result);
  if (operationId === 'read.get') return result === null ? [] : [normalizeNode(result)];
  if (operationId === 'graph.neighbors') {
    if (!object(result) || !Array.isArray(result.nodes)) {
      throw new DriverFailure('invalid_sdk_result');
    }
    return result.nodes.map(normalizeNode);
  }
  if (operationId === 'graph.search_expand' || operationId === 'engine.search_expand_frozen') {
    if (!object(result) || !Array.isArray(result.allLogicalIds)) {
      throw new DriverFailure('invalid_sdk_result');
    }
    return dedupeIds(result.allLogicalIds.map(prefixLogicalId));
  }
  if (operationId === 'graph.expand') {
    if (!object(result) || !Array.isArray(result.targets)) {
      throw new DriverFailure('invalid_sdk_result');
    }
    return dedupeIds(result.targets.map((target) => prefixLogicalId(target.logicalId)));
  }
  throw new DriverFailure('unsupported_operation');
}

function projectedFilter(request) {
  const filter = request.arguments.filter;
  return filter === null ? undefined : { attributes: filter.attributes.map((pair) => [pair[0], pair[1]]) };
}

function toCamelSearchFilter(raw) {
  if (!object(raw)) return {};
  const filter = {};
  if (raw.source_type !== undefined || raw.sourceType !== undefined) {
    filter.sourceType = raw.source_type ?? raw.sourceType;
  }
  if (raw.kind !== undefined) filter.kind = raw.kind;
  if (raw.created_after !== undefined || raw.createdAfter !== undefined) {
    filter.createdAfter = raw.created_after ?? raw.createdAfter;
  }
  if (raw.status !== undefined) filter.status = raw.status;
  if (raw.attributes !== undefined) {
    filter.attributes = raw.attributes.map((pair) => [pair[0], pair[1]]);
  }
  if (raw.property_predicates !== undefined || raw.propertyPredicates !== undefined) {
    filter.propertyPredicates = raw.property_predicates ?? raw.propertyPredicates;
  }
  return filter;
}

function canonicalEligibility(raw) {
  const r = object(raw) ? raw : {};
  const rawAttrs = r.attributes;
  const attributes = Array.isArray(rawAttrs)
    ? rawAttrs.map((pair) => [String(pair[0]), String(pair[1])])
    : [];
  return {
    source_type: r.source_type ?? r.sourceType ?? null,
    kind: r.kind ?? null,
    created_after: r.created_after ?? r.createdAfter ?? null,
    status: r.status ?? null,
    attributes,
  };
}

function buildReadContext(request, query) {
  const payload = query.op_payload ?? {};
  const rc = object(payload.read_context) ? payload.read_context : {};
  const viewObj = object(rc.view) ? rc.view : request.arguments.view;
  return {
    schemaVersion: 1,
    view: { validAsOf: viewObj.valid_as_of ?? viewObj.validAsOf ?? request.arguments.view.valid_as_of },
    eligibility: toCamelSearchFilter(rc.eligibility ?? {}),
  };
}

function toCamelSourceLocator(loc) {
  if (!object(loc)) return { kind: 'whole_body' };
  const kind = loc.kind ?? loc.type;
  if (kind === 'utf8_bytes' || loc.start_inclusive !== undefined || loc.startInclusive !== undefined) {
    return {
      kind: 'utf8_bytes',
      startInclusive: u64String(loc.start_inclusive ?? loc.startInclusive),
      endExclusive: u64String(loc.end_exclusive ?? loc.endExclusive),
    };
  }
  return { kind: 'whole_body' };
}

function toCamelCanonicalHash(hash) {
  if (typeof hash === 'string') {
    return { algorithm: 'sha256', digestHex: hash };
  }
  if (!object(hash)) return hash;
  return {
    algorithm: hash.algorithm ?? 'sha256',
    digestHex: hash.digest_hex ?? hash.digestHex,
  };
}

function toCamelProvenance(prov) {
  if (!object(prov)) return prov;
  const role = prov.role ?? 'canonical';
  const out = {
    schemaVersion: prov.schema_version ?? prov.schemaVersion ?? 1,
    role,
    artifactRevisionId: prov.artifact_revision_id ?? prov.artifactRevisionId,
    sourceVersionId: prov.source_version_id ?? prov.sourceVersionId,
  };
  if (role === 'derived') {
    out.sourceRevisionId = prov.source_revision_id ?? prov.sourceRevisionId;
    const rawLoc = prov.source_locator ?? prov.sourceLocator ?? prov.locator;
    out.sourceLocator = toCamelSourceLocator(rawLoc);
    const rawHash = prov.canonical_source_hash ?? prov.canonicalSourceHash;
    out.canonicalSourceHash = toCamelCanonicalHash(rawHash);
  }
  return out;
}

function toCamelNodeRecord(n, extraProv) {
  const node = {
    kind: n.kind ?? 'doc',
    body: n.body,
    sourceId: n.source_id ?? n.sourceId,
  };
  if (n.logical_id !== undefined || n.logicalId !== undefined) {
    node.logicalId = n.logical_id ?? n.logicalId;
  }
  if (n.properties !== undefined) node.properties = n.properties;
  if (n.valid_from !== undefined || n.validFrom !== undefined) {
    node.validFrom = n.valid_from ?? n.validFrom;
  }
  if (n.valid_until !== undefined || n.validUntil !== undefined) {
    node.validUntil = n.valid_until ?? n.validUntil;
  }
  if (n.state !== undefined) node.state = n.state;
  if (n.reason !== undefined) node.reason = n.reason;
  const rawProv = extraProv ?? n.provenance;
  if (object(rawProv)) node.provenance = toCamelProvenance(rawProv);
  return node;
}

function toCamelEdgeRecord(e, extraProv) {
  const edge = {
    kind: e.kind,
    from: e.from,
    to: e.to,
    sourceId: e.source_id ?? e.sourceId,
  };
  if (e.logical_id !== undefined || e.logicalId !== undefined) edge.logicalId = e.logical_id ?? e.logicalId;
  if (e.body !== undefined) edge.body = e.body;
  if (e.properties !== undefined) edge.properties = e.properties;
  if (e.t_valid !== undefined || e.tValid !== undefined) edge.tValid = e.t_valid ?? e.tValid;
  if (e.t_invalid !== undefined || e.tInvalid !== undefined) edge.tInvalid = e.t_invalid ?? e.tInvalid;
  const rawProv = extraProv ?? e.provenance;
  if (object(rawProv)) edge.provenance = toCamelProvenance(rawProv);
  return edge;
}

function toCamelWriteItem(item) {
  if (!object(item)) return item;
  if (object(item.edge)) {
    return { edge: toCamelEdgeRecord(item.edge, item.provenance) };
  }
  if (object(item.node)) {
    return toCamelNodeRecord(item.node, item.provenance);
  }
  return toCamelNodeRecord(item, undefined);
}

function buildWriteBatch(query) {
  const payload = query.op_payload ?? {};
  if (Array.isArray(payload.writes) && payload.writes.length > 0) {
    return payload.writes.map(toCamelWriteItem);
  }
  return [
    {
      kind: 'doc',
      body: query.text,
      logicalId: query.seed_id ?? `bench-${query.id}`,
      sourceId: payload.source_id ?? 'sdk-bench',
    },
  ];
}

function toCamelActuationOp(op) {
  if (!object(op)) throw new DriverFailure('invalid_fixture');
  const opType = op.type ?? op.op;
  switch (opType) {
    case 'put_canonical_node':
    case 'put_derived_node': {
      const rec = object(op.record) ? op.record : op;
      return { type: opType, record: toCamelNodeRecord(rec, undefined) };
    }
    case 'put_derived_edge': {
      const rec = object(op.record) ? op.record : (object(op.edge) ? op.edge : op);
      return { type: opType, record: toCamelEdgeRecord(rec, undefined) };
    }
    case 'register_source_dependency': {
      const dep = object(op.dependency) ? op.dependency : op;
      return {
        type: opType,
        dependency: {
          schemaVersion: 1,
          dependencyId: dep.dependency_id ?? dep.dependencyId,
          sourceRevisionId: dep.source_revision_id ?? dep.sourceRevisionId,
          derivedRevisionId:
            dep.derived_revision_id ?? dep.derivedRevisionId ?? dep.derived_artifact_revision_id,
        },
      };
    }
    case 'transition_lifecycle':
      return {
        type: opType,
        logicalId: op.logical_id ?? op.logicalId,
        expectedCurrentRevisionId: op.expected_current_revision_id ?? op.expectedCurrentRevisionId,
        toState: op.to_state ?? op.toState,
        ...(op.reason !== undefined ? { reason: op.reason } : {}),
      };
    case 'put_latest_state':
      return {
        type: opType,
        collection: op.collection,
        recordKey: op.record_key ?? op.recordKey,
        payloadJson:
          op.payload_json ??
          op.payloadJson ??
          (op.payload !== undefined ? JSON.stringify(op.payload) : undefined),
      };
    default:
      throw new DriverFailure('invalid_fixture');
  }
}

function buildActuationBatch(query, iterationSuffix) {
  const payload = query.op_payload ?? {};
  const act = payload.actuation;
  if (!object(act)) throw new DriverFailure('invalid_fixture');
  const rawId = act.operation_id ?? act.operationId ?? `act-${query.id}`;
  const batch = {
    schemaVersion: 1,
    operationId: iterationSuffix ? `${rawId}-${iterationSuffix}` : rawId,
    operations: (act.operations ?? []).map(toCamelActuationOp),
  };
  const policyId = act.decision_policy_id ?? act.decisionPolicyId;
  if (policyId !== undefined && policyId !== null) batch.decisionPolicyId = policyId;
  const boundary = act.expected_write_boundary ?? act.expectedWriteBoundary;
  if (boundary !== undefined && boundary !== null) batch.expectedWriteBoundary = u64String(boundary);
  return batch;
}

function buildGraphExpandRequest(request, query, graphReadContext) {
  const args = request.arguments;
  const payload = query.op_payload ?? {};
  const ge = object(payload.graph_expand) ? payload.graph_expand : {};
  const seed = query.seed_id
    ? { schemaVersion: 1, type: 'explicit', logicalIds: [{ space: 'logical', value: query.seed_id }] }
    : { schemaVersion: 1, type: 'query', text: query.text, rankedLimit: args.limit ?? 10 };
  const req = {
    schemaVersion: 1,
    seed,
    direction: args.direction ?? ge.direction ?? 'both',
    edgeKinds: args.edge_kinds ?? ge.edge_kinds ?? [],
    targetKinds: args.target_kinds ?? ge.target_kinds ?? [],
    context: graphReadContext,
    maxDepth: args.depth,
    resultLimit: args.limit ?? ge.result_limit ?? ge.resultLimit ?? 50,
    maxWorkUnits: u64String(ge.max_work_units ?? ge.maxWorkUnits ?? '1000'),
    includeExplanation: Boolean(ge.include_explanation ?? ge.includeExplanation ?? false),
  };
  const edgePredicates = args.edge_predicates ?? ge.edge_predicates ?? ge.edgePredicates;
  if (edgePredicates !== undefined) req.edgePredicates = edgePredicates;
  const targetPredicates = args.target_predicates ?? ge.target_predicates ?? ge.targetPredicates;
  if (targetPredicates !== undefined) req.targetPredicates = targetPredicates;
  const includeEvidence = args.include_evidence ?? ge.include_evidence ?? ge.includeEvidence;
  if (includeEvidence !== undefined) req.includeEvidence = includeEvidence;
  const cursor = ge.as_of_write_cursor ?? ge.asOfWriteCursor;
  if (cursor !== undefined && cursor !== null) req.asOfWriteCursor = u64String(cursor);
  const epochMs = ge.as_of_epoch_ms ?? ge.asOfEpochMs;
  if (epochMs !== undefined && epochMs !== null) req.asOfEpochMs = epochMs;
  return req;
}

async function prepareQuerySetup(sdk, engine, request, query, deadline) {
  const op = request.operation_id;
  if (op !== 'engine.search_frozen' && op !== 'engine.search_expand_frozen' &&
      op !== 'engine.search_with_evidence' && op !== 'engine.resolve_evidence' &&
      op !== 'engine.resolve_evidence_many' && op !== 'engine.resolve_graph_evidence') {
    return null;
  }
  const readContext = buildReadContext(request, query);
  const frozenContext = await bounded(() => engine.freezeReadContext(readContext), deadline);
  const payload = query.op_payload ?? {};

  if (op === 'engine.resolve_evidence' || op === 'engine.resolve_evidence_many') {
    let refs = Array.isArray(payload.resolve_refs) ? payload.resolve_refs : null;
    if (!refs || refs.length === 0) {
      const evSearch = await bounded(
        () => engine.searchWithEvidence({
          schemaVersion: 1,
          query: query.text,
          context: frozenContext,
          limit: 10,
        }),
        deadline,
      );
      if (!object(evSearch) || !Array.isArray(evSearch.evidence) || evSearch.evidence.length === 0) {
        throw new DriverFailure('invalid_fixture');
      }
      refs = evSearch.evidence.map((entry) => entry.evidenceRef);
    }
    if (refs.length === 0) throw new DriverFailure('invalid_fixture');
    return { frozenContext, evidenceRefs: refs };
  }

  if (op === 'engine.resolve_graph_evidence') {
    let refs = Array.isArray(payload.resolve_refs) ? payload.resolve_refs : null;
    if (!refs || refs.length === 0) {
      const expandReq = buildGraphExpandRequest(request, query, {
        schemaVersion: 1,
        type: 'frozen',
        context: frozenContext,
      });
      expandReq.includeEvidence = true;
      const expanded = await bounded(() => sdk.graph.expand(engine, expandReq), deadline);
      const entries = expanded?.evidence?.entries;
      if (!Array.isArray(entries) || entries.length === 0) {
        throw new DriverFailure('invalid_fixture');
      }
      refs = entries.map((e) => e.targetEvidenceRef).filter((r) => typeof r === 'string' && r.length > 0);
    }
    if (refs.length === 0) throw new DriverFailure('invalid_fixture');
    return { frozenContext, evidenceRefs: refs };
  }

  return { frozenContext };
}

function publicCall(sdk, engine, request, options, query, setupCtx, iterationSuffix) {
  const payload = query.op_payload ?? {};
  switch (request.operation_id) {
    case 'engine.search_text_only':
      return engine.searchTextOnly(query.text, options);
    case 'engine.search_projected_text':
      return engine.searchProjectedText(query.text, request.arguments.name, projectedFilter(request), options);
    case 'engine.search':
      return engine.search(query.text, undefined, 0, false, undefined, undefined, false, options);
    case 'read.get':
      return sdk.read.get(engine, query.text, options);
    case 'graph.neighbors':
      return sdk.graph.neighbors(engine, query.text, options.depth, 'both', options.view);
    case 'engine.write':
      return engine.write(buildWriteBatch(query));
    case 'engine.write_with_options': {
      const wo = payload.write_options;
      const writeOpts = object(wo)
        ? { endpointValidation: wo.endpoint_validation ?? wo.endpointValidation ?? 'strict' }
        : undefined;
      return engine.writeWithOptions(buildWriteBatch(query), writeOpts);
    }
    case 'engine.actuate':
      return engine.actuate(buildActuationBatch(query, iterationSuffix));
    case 'engine.erase_source':
      return engine.eraseSource(payload.source_id ?? query.seed_id ?? query.text);
    case 'engine.purge':
      return engine.purge(payload.logical_id ?? query.seed_id ?? query.text);
    case 'engine.freeze_read_context':
      return engine.freezeReadContext(buildReadContext(request, query));
    case 'engine.search_frozen':
      return engine.searchFrozen(query.text, setupCtx.frozenContext, { limit: request.arguments.limit });
    case 'engine.search_expand_frozen':
      return engine.searchExpandFrozen(
        query.text,
        setupCtx.frozenContext,
        request.arguments.depth,
        { searchLimit: request.arguments.limit },
      );
    case 'engine.search_with_evidence':
      return engine.searchWithEvidence({
        schemaVersion: 1,
        query: query.text,
        context: setupCtx.frozenContext,
        limit: request.arguments.limit,
      });
    case 'engine.resolve_evidence':
      return engine.resolveEvidence({
        schemaVersion: 1,
        evidenceRef: setupCtx.evidenceRefs[0],
        context: setupCtx.frozenContext,
      });
    case 'engine.resolve_evidence_many':
      return engine.resolveEvidenceMany({
        schemaVersion: 1,
        evidenceRefs: setupCtx.evidenceRefs,
        context: setupCtx.frozenContext,
      });
    case 'engine.resolve_graph_evidence':
      return engine.resolveGraphEvidence({
        schemaVersion: 1,
        evidenceRef: setupCtx.evidenceRefs[0],
        context: setupCtx.frozenContext,
      });
    case 'graph.expand':
      return sdk.graph.expand(engine, buildGraphExpandRequest(request, query, {
        schemaVersion: 1,
        type: 'current',
        context: buildReadContext(request, query),
      }));
    case 'graph.search_expand':
      return sdk.graph.searchExpand(
        engine,
        query.text,
        request.arguments.depth,
        undefined,
        { searchLimit: request.arguments.limit, view: options.view },
      );
    default:
      throw new DriverFailure('unsupported_operation');
  }
}

function canonicalReceipt(operationId, result, request, query) {
  switch (operationId) {
    case 'engine.open':
      return { opened: true };
    case 'engine.write':
    case 'engine.write_with_options':
      if (!object(result) || !Array.isArray(result.rowCursors)) {
        throw new DriverFailure('invalid_sdk_result');
      }
      return {
        row_count: result.rowCursors.length,
        dangling_edge_endpoints: Number(result.danglingEdgeEndpoints ?? 0),
        has_cursor: Number(result.cursor ?? 0) > 0,
      };
    case 'engine.actuate':
      if (!object(result) || typeof result.outcome !== 'string' || !Array.isArray(result.affectedRevisionIds)) {
        throw new DriverFailure('invalid_sdk_result');
      }
      return {
        outcome: result.outcome,
        affected_revision_count: result.affectedRevisionIds.length,
      };
    case 'engine.erase_source':
      if (!object(result)) throw new DriverFailure('invalid_sdk_result');
      return {
        nodes_excised: Number(result.nodesExcised ?? 0),
        edges_excised: Number(result.edgesExcised ?? 0),
      };
    case 'engine.purge': {
      const logicalId = (query.op_payload ?? {}).logical_id ?? query.seed_id ?? query.text;
      return { purged: true, logical_id: logicalId };
    }
    case 'engine.freeze_read_context': {
      if (!object(result) || typeof result.token !== 'string' || !result.token.startsWith('fdbfr1.')) {
        throw new DriverFailure('invalid_sdk_result');
      }
      const rc = object(query.op_payload?.read_context) ? query.op_payload.read_context : {};
      const rcView = object(rc.view) ? rc.view : request.arguments.view;
      return {
        schema_version: 1,
        view: { valid_as_of: rcView.valid_as_of ?? rcView.validAsOf ?? request.arguments.view.valid_as_of },
        eligibility: canonicalEligibility(rc.eligibility),
        token_prefix: 'fdbfr1.',
      };
    }
    case 'engine.resolve_evidence':
    case 'engine.resolve_graph_evidence':
      if (!object(result) || typeof result.artifactRevisionId !== 'string' || typeof result.sourceId !== 'string') {
        throw new DriverFailure('invalid_sdk_result');
      }
      return { pairs: [[result.artifactRevisionId, result.sourceId]] };
    case 'engine.resolve_evidence_many': {
      if (!Array.isArray(result)) throw new DriverFailure('invalid_sdk_result');
      const pairs = result
        .filter((item) => object(item) && item.status === 'resolved' && object(item.resolved))
        .map((item) => [item.resolved.artifactRevisionId, item.resolved.sourceId])
        .sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : a[1].localeCompare(b[1])));
      return { pairs };
    }
    default:
      return undefined;
  }
}

function buildOpenOptions(sdk, request) {
  const useDefaultEmbedder = hybridOperations.includes(request.operation_id) &&
    Boolean(request.arguments.use_default_embedder);
  const options = { useDefaultEmbedder };
  if (object(request.scope_policy) && typeof request.scope_policy.scoped === 'string') {
    const scope = request.scope_policy.scoped;
    options.scopePolicy = sdk.ScopePolicy
      ? sdk.ScopePolicy.single(scope)
      : { mode: 'scoped', readScopes: [scope], writeScope: scope };
  }
  return options;
}

function typedError(error) {
  if (error instanceof DriverFailure) return { code: error.code, type: error.name };
  if (error instanceof TypeError || error instanceof RangeError) return { code: error.name, type: error.name };
  if (error instanceof Error) return { code: error.name || 'sdk_error', type: 'sdk_error' };
  return { code: 'unknown_error', type: 'unknown_error' };
}

async function bounded(call, deadline) {
  const remaining = deadline - process.hrtime.bigint();
  if (remaining <= 0n) throw new DriverFailure('timeout');
  let timer;
  try {
    return await Promise.race([
      Promise.resolve().then(call),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new DriverFailure('timeout')),
          Math.max(1, Number(remaining / 1000000n)));
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

function baseResponse(request) {
  const schemaVersion = request?.schema_version === V2_PROTOCOL ? V2_PROTOCOL : V1_PROTOCOL;
  return {
    schema_version: schemaVersion,
    status: 'blocked',
    sdk: 'typescript',
    operation_id: request?.operation_id ?? null,
    operation_version: request?.operation_version ?? null,
    identity: { sdk_version: null, runtime: process.version, native_sha256: null },
    effective_options: null,
    samples: [],
    error: null,
  };
}

async function verifyPurgeIfNeeded(sdk, engine, request, query, deadline) {
  if (request.operation_id !== 'engine.purge') return;
  const logicalId = (query.op_payload ?? {}).logical_id ?? query.seed_id ?? query.text;
  const record = await bounded(() => sdk.read.get(engine, logicalId, { includeInactive: true }), deadline);
  if (record !== null) {
    throw new DriverFailure('purge_verification_failed');
  }
}

async function run(request) {
  const response = baseResponse(request);
  let activeEngine;
  try {
    validate(request);
    const nodeMajor = Number(process.versions.node.split('.')[0]);
    if (nodeMajor !== 24 && nodeMajor !== 26) {
      throw new DriverFailure('unsupported_runtime');
    }
    const { packageJson, packageEntry } = packageUrls(request);
    const manifest = JSON.parse(readFileSync(packageJson, 'utf8'));
    if (manifest.name !== 'fathomdb' || typeof manifest.version !== 'string') {
      throw new DriverFailure('package_mismatch');
    }
    response.identity.sdk_version = manifest.version;
    const deadline = process.hrtime.bigint() + BigInt(request.timeout_ms) * 1000000n;
    let sdk;
    try {
      sdk = await bounded(() => import(packageEntry.href), deadline);
    } catch (error) {
      if (error instanceof DriverFailure && error.code === 'timeout') throw error;
      throw new DriverFailure('sdk_import_failed');
    }
    const nativeSha256 = loadedNative();
    response.identity.native_sha256 = nativeSha256;
    if (nativeSha256 !== request.expected_native_sha256) {
      throw new DriverFailure('native_digest_mismatch');
    }
    const view = { validAsOf: request.arguments.view.valid_as_of };
    const options = searchOperations.includes(request.operation_id)
      ? { ...view, limit: request.arguments.limit }
      : request.operation_id === 'graph.neighbors'
        ? { view, depth: request.arguments.depth }
        : request.operation_id === 'graph.search_expand' || request.operation_id === 'engine.search_expand_frozen'
          ? { view, depth: request.arguments.depth, limit: request.arguments.limit }
          : view;
    response.effective_options = request.arguments;
    sdk.admin.configureRuntime({ sqliteMode: 'performance' });
    const openOptions = buildOpenOptions(sdk, request);
    const samples = [];

    if (request.operation_id === 'engine.open' || request.per_query_open === true) {
      for (const query of request.queries) {
        const warmupPaths = request.warmup_database_paths?.[query.id] ?? [];
        for (let i = 0; i < request.warmup_per_query; i += 1) {
          const wPath = warmupPaths[i] ?? request.query_database_paths?.[query.id] ?? request.database_path;
          activeEngine = await bounded(() => sdk.Engine.open(wPath, openOptions), deadline);
          if (!object(activeEngine.openReport())) throw new DriverFailure('invalid_open_report');
          await bounded(() => activeEngine.close(), deadline);
          activeEngine = undefined;
        }
        const qPath = request.query_database_paths?.[query.id] ?? request.database_path;
        const started = process.hrtime.bigint();
        activeEngine = await bounded(() => sdk.Engine.open(qPath, openOptions), deadline);
        const elapsed = process.hrtime.bigint() - started;
        if (!object(activeEngine.openReport())) throw new DriverFailure('invalid_open_report');
        await bounded(() => activeEngine.close(), deadline);
        activeEngine = undefined;
        samples.push({
          query_id: query.id,
          elapsed_ns: Number(elapsed),
          ids: [],
          receipt: { opened: true },
        });
      }
    } else if (mutatingOperations.includes(request.operation_id) && request.query_database_paths) {
      for (const query of request.queries) {
        const warmupPaths = request.warmup_database_paths?.[query.id] ?? [];
        for (let i = 0; i < request.warmup_per_query; i += 1) {
          const wPath = warmupPaths[i] ?? request.query_database_paths[query.id];
          activeEngine = await bounded(() => sdk.Engine.open(wPath, openOptions), deadline);
          if (!object(activeEngine.openReport())) throw new DriverFailure('invalid_open_report');
          await bounded(() => publicCall(sdk, activeEngine, request, options, query, null, `w${i}`), deadline);
          await bounded(() => activeEngine.close(), deadline);
          activeEngine = undefined;
        }
        const qPath = request.query_database_paths[query.id];
        activeEngine = await bounded(() => sdk.Engine.open(qPath, openOptions), deadline);
        if (!object(activeEngine.openReport())) throw new DriverFailure('invalid_open_report');
        const started = process.hrtime.bigint();
        const result = await bounded(() => publicCall(sdk, activeEngine, request, options, query, null, 't0'), deadline);
        const elapsed = process.hrtime.bigint() - started;
        await verifyPurgeIfNeeded(sdk, activeEngine, request, query, deadline);
        await bounded(() => activeEngine.close(), deadline);
        activeEngine = undefined;
        const sample = {
          query_id: query.id,
          elapsed_ns: Number(elapsed),
          ids: [],
          receipt: canonicalReceipt(request.operation_id, result, request, query),
        };
        samples.push(sample);
      }
    } else {
      activeEngine = await bounded(() => sdk.Engine.open(request.database_path, openOptions), deadline);
      if (!object(activeEngine.openReport())) {
        throw new DriverFailure('invalid_open_report');
      }
      for (const query of request.queries) {
        const setupCtx = await prepareQuerySetup(sdk, activeEngine, request, query, deadline);
        for (let i = 0; i < request.warmup_per_query; i += 1) {
          await bounded(() => publicCall(sdk, activeEngine, request, options, query, setupCtx, `w${i}`), deadline);
        }
        const started = process.hrtime.bigint();
        const result = await bounded(() => publicCall(sdk, activeEngine, request, options, query, setupCtx, 't0'), deadline);
        const elapsed = process.hrtime.bigint() - started;
        await verifyPurgeIfNeeded(sdk, activeEngine, request, query, deadline);
        const ids = normalizeResult(request.operation_id, result);
        const sample = { query_id: query.id, elapsed_ns: Number(elapsed), ids };
        if (request.normalizer === 'ordered_hits') sample.hits = normalizeHits(result);
        const receipt = canonicalReceipt(request.operation_id, result, request, query);
        if (receipt !== undefined) sample.receipt = receipt;
        samples.push(sample);
      }
      await bounded(() => activeEngine.close(), deadline);
      activeEngine = undefined;
    }

    response.samples = samples;
    response.status = 'complete';
    const peakRss = peakRssBytes();
    if (peakRss !== undefined) {
      response.resources = { driver_peak_rss_bytes: peakRss };
    }
  } catch (error) {
    response.error = typedError(error);
  } finally {
    if (activeEngine !== undefined) {
      try {
        await bounded(() => activeEngine.close(), process.hrtime.bigint() + 1000000000n);
      } catch (error) {
        response.error = { code: 'close_failed', type: typedError(error).code };
      }
    }
  }
  return response;
}

function peakRssBytes() {
  if (process.platform === 'linux') {
    try {
      const match = /^VmHWM:\s+(\d+)\s+kB$/m.exec(readFileSync('/proc/self/status', 'utf8'));
      if (match) return Number(match[1]) * 1024;
    } catch {
      return undefined;
    }
  }
  if (typeof process.resourceUsage === 'function') {
    const maxRss = process.resourceUsage().maxRSS;
    if (Number.isFinite(maxRss) && maxRss > 0) return Number(maxRss) * 1024;
  }
  return undefined;
}

async function main() {
  let response;
  try {
    if (process.argv.length !== 3) throw new DriverFailure('invalid_request');
    const request = JSON.parse(readFileSync(process.argv[2], 'utf8'));
    if (object(request) &&
        (request.schema_version === V1_PROTOCOL || request.schema_version === V2_PROTOCOL) &&
        request.mode === 'capabilities') {
      keys(request, ['schema_version', 'mode']);
      const ops = request.schema_version === V2_PROTOCOL ? allOperations : v1Operations;
      response = {
        schema_version: request.schema_version,
        status: 'complete',
        sdk: 'typescript',
        operations: ops.map((operation_id) => ({ operation_id, operation_version: 1 })),
        error: null,
      };
    } else {
      response = await run(request);
    }
  } catch (error) {
    response = baseResponse(null);
    response.error = typedError(error);
  }
  process.stdout.write(`${JSON.stringify(response)}\n`);
}

await main();
