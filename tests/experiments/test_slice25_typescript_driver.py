"""Slice 25 WS-3 tests for the 20-op sdk.driver.v2 TypeScript SDK driver."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest


def _node_supported() -> Path | None:
    candidate = os.environ.get("FATHOMDB_BENCH_NODE") or shutil.which("node")
    if candidate is None:
        return None
    node = Path(candidate).resolve()
    version = subprocess.run(
        [str(node), "--version"], capture_output=True, text=True, check=False
    )
    return (
        node
        if version.returncode == 0
        and (version.stdout.startswith("v24.") or version.stdout.startswith("v26."))
        else None
    )


NODE = _node_supported()
pytestmark = pytest.mark.skipif(
    NODE is None, reason="Node >=24 <25 || >=26 <27 is required"
)
ROOT = Path(__file__).resolve().parents[2]
DRIVER = ROOT / "experiments/sdk_drivers/typescript_driver.mjs"

ALL_20_OPS = [
    "engine.search_text_only",
    "engine.search_projected_text",
    "engine.search",
    "read.get",
    "graph.neighbors",
    "engine.open",
    "engine.write",
    "engine.write_with_options",
    "engine.actuate",
    "engine.erase_source",
    "engine.purge",
    "engine.freeze_read_context",
    "engine.search_frozen",
    "engine.search_expand_frozen",
    "engine.search_with_evidence",
    "engine.resolve_evidence",
    "engine.resolve_evidence_many",
    "engine.resolve_graph_evidence",
    "graph.expand",
    "graph.search_expand",
]


@pytest.fixture
def sandbox_v2(tmp_path: Path) -> tuple[Path, str, Path]:
    driver = tmp_path / "experiments/sdk_drivers/typescript_driver.mjs"
    driver.parent.mkdir(parents=True)
    shutil.copyfile(DRIVER, driver)
    package = tmp_path / "src/ts"
    (package / "dist").mkdir(parents=True)
    (package / "package.json").write_text(
        '{"name":"fathomdb","version":"0.8.35","type":"module"}',
        encoding="utf-8",
    )
    native = package / "fathomdb.linux-x64-gnu.node"
    native.write_bytes(b"selected native fixture v2")
    log_path = tmp_path / "sdk_calls.jsonl"
    (package / "dist/index.js").write_text(
        f"""
import {{ appendFileSync }} from 'node:fs';
import {{ createRequire }} from 'node:module';
const require = createRequire(import.meta.url);
require.extensions['.node'] = (module) => {{ module.exports = {{}}; }};
require('../fathomdb.linux-x64-gnu.node');
const LOG = {json.dumps(str(log_path))};
function logCall(event) {{ appendFileSync(LOG, JSON.stringify(event) + '\\n'); }}

export const ScopePolicy = {{
  unscoped: () => ({{ mode: 'unscoped' }}),
  single: (scope) => ({{ mode: 'scoped', readScopes: [scope], writeScope: scope }}),
}};

export const admin = {{ configureRuntime: (options) => {{
  if (options.sqliteMode !== 'performance') throw Error('wrong runtime');
}}}};

export const read = {{ async get(engine, logicalId, view) {{
  logCall({{ fn: 'read.get', logicalId, view }});
  if (logicalId === 'still-present') return {{ logicalId }};
  if (logicalId === 'purged-doc' && view?.includeInactive) return null;
  return logicalId === 'missing' ? null : {{ logicalId }};
}}}};

export const graph = {{
  async neighbors(engine, logicalId, depth, direction, view) {{
    return {{
      schemaVersion: 1,
      nodes: [{{ logicalId: logicalId + '-nbr' }}],
      complete: true,
      truncationReason: null,
      nextCursor: null,
    }};
  }},
  async expand(engine, req) {{
    logCall({{ fn: 'graph.expand', req }});
    if (typeof req.maxWorkUnits !== 'string') throw TypeError('maxWorkUnits must be string');
    if (req.asOfWriteCursor !== undefined && typeof req.asOfWriteCursor !== 'string') {{
      throw TypeError('asOfWriteCursor must be string');
    }}
    const emptyEvidence = req.seed?.type === 'explicit' &&
      req.seed.logicalIds?.[0]?.value === 'no-evidence';
    return {{
      schemaVersion: 1,
      seeds: [{{ schemaVersion: 1, logicalId: 'doc-1', seedOrdinal: 0, queryScore: null }}],
      targets: [{{ schemaVersion: 1, logicalId: 'doc-2', kind: 'doc', body: 'b', writeCursor: '1', origin: {{}} }}],
      complete: true,
      workUnits: '1',
      degradationCodes: [],
      explanation: null,
      ...(req.includeEvidence && !emptyEvidence ? {{
        evidence: {{
          schemaVersion: 1,
          entries: [{{
            schemaVersion: 1,
            targetIndex: 0,
            targetArtifactRevisionId: 'rev-target-1',
            targetEvidenceRef: 'fdbgev1.target',
            terminalEdgeArtifactRevisionId: 'rev-edge-1',
            terminalEdgeEvidenceRef: 'fdbgev1.edge',
          }}],
        }},
      }} : {{}}),
    }};
  }},
  async searchExpand(engine, query, depth, filter, options) {{
    logCall({{ fn: 'graph.searchExpand', query, depth, options }});
    return {{
      searchHits: [{{ id: {{ space: 'logical', value: 'doc-1' }}, score: 1.0, branch: 'text' }}],
      expanded: [],
      allLogicalIds: ['doc-1', 'doc-2'],
    }};
  }},
}};

export class Engine {{
  constructor(dbPath, openOptions) {{
    this.dbPath = dbPath;
    this.openOptions = openOptions;
  }}
  static async open(path, options) {{
    logCall({{ fn: 'Engine.open', path, options }});
    return new Engine(path, options);
  }}
  openReport() {{ return {{ queryBackend: 'sqlite', denseDisabled: false }}; }}
  async write(batch) {{
    logCall({{ fn: 'write', dbPath: this.dbPath, batch }});
    return {{ cursor: 5, rowCursors: batch.map((_, i) => i + 1), danglingEdgeEndpoints: 0 }};
  }}
  async writeWithOptions(batch, options) {{
    logCall({{ fn: 'writeWithOptions', dbPath: this.dbPath, batch, options }});
    return {{ cursor: 6, rowCursors: batch.map((_, i) => i + 1), danglingEdgeEndpoints: 1 }};
  }}
  async actuate(batch) {{
    logCall({{ fn: 'actuate', dbPath: this.dbPath, batch }});
    if (batch.expectedWriteBoundary !== undefined && typeof batch.expectedWriteBoundary !== 'string') {{
      throw TypeError('expectedWriteBoundary must be decimal string');
    }}
    return {{
      schemaVersion: 1,
      operationId: batch.operationId,
      requestSha256: 'a'.repeat(64),
      outcome: 'committed',
      refusedOperationIndex: null,
      refusedFieldPath: null,
      reasonCodes: [],
      affectedRevisionIds: ['rev-1'],
      resultingWriteBoundary: '7',
      resultingDependencyGeneration: '1',
      pendingProjectionWriteCursors: [],
      projectionGenerationId: null,
      closureOperationIds: [],
    }};
  }}
  async eraseSource(sourceId) {{
    logCall({{ fn: 'eraseSource', dbPath: this.dbPath, sourceId }});
    return {{ nodesExcised: 2, edgesExcised: 1 }};
  }}
  async purge(logicalId) {{
    logCall({{ fn: 'purge', dbPath: this.dbPath, logicalId }});
  }}
  async freezeReadContext(ctx) {{
    logCall({{ fn: 'freezeReadContext', ctx }});
    return {{
      schemaVersion: 1,
      effectiveValidAt: ctx.view.validAsOf,
      context: ctx,
      token: 'fdbfr1.deadbeef',
    }};
  }}
  async search(query, filter, rerankDepth, useGraphArm, alpha, poolN, explain, view) {{
    return {{ results: [{{ id: {{ space: 'logical', value: 'doc-1' }}, score: 0.9, branch: 'text' }}] }};
  }}
  async searchTextOnly(query, options) {{
    return {{ results: [{{ id: {{ space: 'logical', value: 'doc-1' }} }}] }};
  }}
  async searchProjectedText(query, name, filter, options) {{
    return {{ results: [{{ id: {{ space: 'logical', value: 'doc-1' }}, score: 0.9, branch: 'text' }}] }};
  }}
  async searchFrozen(query, ctx, options) {{
    return {{ results: [{{ id: {{ space: 'logical', value: 'doc-1' }}, score: 0.8, branch: 'text' }}] }};
  }}
  async searchExpandFrozen(query, ctx, depth, options) {{
    return {{ searchHits: [], expanded: [], allLogicalIds: ['doc-1', 'doc-3'] }};
  }}
  async searchWithEvidence(req) {{
    logCall({{ fn: 'searchWithEvidence', req }});
    const empty = req.query === 'no-evidence';
    return {{
      schemaVersion: 1,
      searchResult: {{ results: empty ? [] : [{{ id: {{ space: 'logical', value: 'doc-1' }} }}] }},
      evidence: empty ? [] : [
        {{ schemaVersion: 1, resultIndex: 0, artifactRevisionId: 'rev-b', evidenceRef: 'fdbev1.b' }},
        {{ schemaVersion: 1, resultIndex: 1, artifactRevisionId: 'rev-a', evidenceRef: 'fdbev1.a' }},
      ],
    }};
  }}
  async resolveEvidence(req) {{
    return {{ schemaVersion: 1, artifactRevisionId: 'rev-a', sourceId: 'src-1' }};
  }}
  async resolveEvidenceMany(req) {{
    return [
      {{ status: 'resolved', resolved: {{ schemaVersion: 1, artifactRevisionId: 'rev-b', sourceId: 'src-2' }} }},
      {{ status: 'resolved', resolved: {{ schemaVersion: 1, artifactRevisionId: 'rev-a', sourceId: 'src-1' }} }},
    ];
  }}
  async resolveGraphEvidence(req) {{
    return {{ schemaVersion: 1, artifactRevisionId: 'rev-target-1', sourceId: 'src-g' }};
  }}
  async close() {{}}
}}
""",
        encoding="utf-8",
    )
    return driver, hashlib.sha256(native.read_bytes()).hexdigest(), log_path


def invoke(tmp_path: Path, driver: Path, payload: dict) -> dict:
    request_file = tmp_path / "request.json"
    request_file.write_text(json.dumps(payload), encoding="utf-8")
    result = subprocess.run(
        [str(NODE), str(driver), str(request_file)],
        capture_output=True,
        text=True,
        timeout=10,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    assert result.stderr == ""
    assert len(result.stdout.splitlines()) == 1
    return json.loads(result.stdout)


def base_v2_request(digest: str, op_id: str, arguments: dict | None = None) -> dict:
    return {
        "schema_version": "sdk.driver.v2",
        "mode": "run-repetition",
        "sdk": "typescript",
        "operation_id": op_id,
        "operation_version": 1,
        "database_path": "/tmp/prepared.sqlite",
        "queries": [{"id": "q_1.alpha", "text": "find alpha"}],
        "arguments": arguments or {"view": {"valid_as_of": 1700000000}},
        "warmup_per_query": 0,
        "timeout_ms": 2000,
        "expected_native_sha256": digest,
    }


def test_capabilities_v2_reports_all_20_ops(sandbox_v2, tmp_path):
    driver, _, _ = sandbox_v2
    resp = invoke(
        tmp_path, driver, {"schema_version": "sdk.driver.v2", "mode": "capabilities"}
    )
    assert resp["schema_version"] == "sdk.driver.v2"
    assert resp["status"] == "complete"
    assert [op["operation_id"] for op in resp["operations"]] == ALL_20_OPS


@pytest.mark.parametrize(
    "v2_field",
    [
        ("scope_policy", "unscoped"),
        ("query_database_paths", {"q1": "/tmp/q1.sqlite"}),
        ("warmup_database_paths", {"q1": ["/tmp/w1.sqlite"]}),
        ("per_query_open", True),
    ],
)
def test_v1_rejects_v2_top_level_fields(sandbox_v2, tmp_path, v2_field):
    driver, digest, _ = sandbox_v2
    key, val = v2_field
    payload = {
        "schema_version": "sdk.driver.v1",
        "mode": "run-repetition",
        "sdk": "typescript",
        "operation_id": "read.get",
        "operation_version": 1,
        "database_path": "/tmp/prepared.sqlite",
        "queries": [{"id": "q1", "text": "alpha"}],
        "arguments": {"view": {"valid_as_of": 1700000000}},
        "warmup_per_query": 0,
        "timeout_ms": 2000,
        "expected_native_sha256": digest,
        key: val,
    }
    resp = invoke(tmp_path, driver, payload)
    assert resp["schema_version"] == "sdk.driver.v1"
    assert resp["status"] == "blocked"
    assert resp["error"]["code"] == "invalid_request"


@pytest.mark.parametrize("query_key", ["seed_id", "op_payload"])
def test_v1_rejects_v2_query_fields(sandbox_v2, tmp_path, query_key):
    driver, digest, _ = sandbox_v2
    payload = {
        "schema_version": "sdk.driver.v1",
        "mode": "run-repetition",
        "sdk": "typescript",
        "operation_id": "read.get",
        "operation_version": 1,
        "database_path": "/tmp/prepared.sqlite",
        "queries": [{"id": "q1", "text": "alpha", query_key: {"x": 1} if query_key == "op_payload" else "doc-1"}],
        "arguments": {"view": {"valid_as_of": 1700000000}},
        "warmup_per_query": 0,
        "timeout_ms": 2000,
        "expected_native_sha256": digest,
    }
    resp = invoke(tmp_path, driver, payload)
    assert resp["status"] == "blocked"
    assert resp["error"]["code"] == "invalid_request"


def test_validation_parity_rules(sandbox_v2, tmp_path):
    driver, digest, _ = sandbox_v2

    bad_id = base_v2_request(digest, "read.get")
    bad_id["queries"][0]["id"] = "-bad"
    assert invoke(tmp_path, driver, bad_id)["error"]["code"] == "invalid_request"

    bad_warmup = base_v2_request(digest, "read.get")
    bad_warmup["warmup_per_query"] = 1001
    assert invoke(tmp_path, driver, bad_warmup)["error"]["code"] == "invalid_request"

    bad_timeout = base_v2_request(digest, "read.get")
    bad_timeout["timeout_ms"] = 0
    assert invoke(tmp_path, driver, bad_timeout)["error"]["code"] == "invalid_request"

    bad_depth = base_v2_request(
        digest, "graph.expand", {"depth": 4, "view": {"valid_as_of": 1700000000}}
    )
    assert invoke(tmp_path, driver, bad_depth)["error"]["code"] == "invalid_request"

    depth_zero = base_v2_request(
        digest, "graph.expand", {"depth": 0, "view": {"valid_as_of": 1700000000}}
    )
    assert invoke(tmp_path, driver, depth_zero)["status"] == "complete"


@pytest.mark.parametrize(
    "op_id,args",
    [
        ("engine.open", {"view": {"valid_as_of": 1}, "use_default_embedder": True}),
        ("engine.search", {"limit": 5, "view": {"valid_as_of": 1}, "use_default_embedder": True}),
        ("engine.search_frozen", {"limit": 5, "view": {"valid_as_of": 1}, "use_default_embedder": True}),
        ("engine.search_expand_frozen", {"limit": 5, "depth": 1, "view": {"valid_as_of": 1}, "use_default_embedder": True}),
        ("engine.search_with_evidence", {"limit": 5, "view": {"valid_as_of": 1}, "use_default_embedder": True}),
        ("graph.search_expand", {"limit": 5, "depth": 1, "view": {"valid_as_of": 1}, "use_default_embedder": True}),
    ],
)
def test_hybrid_ops_forward_use_default_embedder_and_scope_policy(
    sandbox_v2, tmp_path, op_id, args
):
    driver, digest, log_path = sandbox_v2
    req = base_v2_request(digest, op_id, args)
    req["scope_policy"] = {"scoped": "bench"}
    resp = invoke(tmp_path, driver, req)
    assert resp["status"] == "complete", resp
    events = [json.loads(line) for line in log_path.read_text().splitlines()]
    open_calls = [e for e in events if e["fn"] == "Engine.open"]
    assert open_calls
    assert open_calls[0]["options"]["useDefaultEmbedder"] is True
    assert open_calls[0]["options"]["scopePolicy"] == {
        "mode": "scoped",
        "readScopes": ["bench"],
        "writeScope": "bench",
    }


def test_mutating_ops_isolation_and_canonical_receipts(sandbox_v2, tmp_path):
    driver, digest, log_path = sandbox_v2

    # engine.open with per_query_open + warmup_database_paths
    open_req = base_v2_request(digest, "engine.open")
    open_req["per_query_open"] = True
    open_req["warmup_per_query"] = 1
    open_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1.sqlite"}
    open_req["warmup_database_paths"] = {"q_1.alpha": ["/tmp/w1.sqlite"]}
    open_resp = invoke(tmp_path, driver, open_req)
    assert open_resp["status"] == "complete"
    assert open_resp["samples"][0]["ids"] == []
    assert open_resp["samples"][0]["receipt"] == {"opened": True}

    # engine.write_with_options
    write_req = base_v2_request(digest, "engine.write_with_options")
    write_req["warmup_per_query"] = 1
    write_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1-w.sqlite"}
    write_req["warmup_database_paths"] = {"q_1.alpha": ["/tmp/w1-w.sqlite"]}
    write_req["queries"][0]["op_payload"] = {
        "writes": [{"kind": "doc", "body": "hello", "source_id": "s1"}],
        "write_options": {"endpoint_validation": "bulk_non_strict"},
    }
    write_resp = invoke(tmp_path, driver, write_req)
    assert write_resp["status"] == "complete"
    assert write_resp["samples"][0]["ids"] == []
    assert write_resp["samples"][0]["receipt"] == {
        "row_count": 1,
        "dangling_edge_endpoints": 1,
        "has_cursor": True,
    }

    # engine.actuate with u64 expected_write_boundary -> decimal string
    act_req = base_v2_request(digest, "engine.actuate")
    act_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1-act.sqlite"}
    act_req["queries"][0]["op_payload"] = {
        "actuation": {
            "operation_id": "act-op-1",
            "expected_write_boundary": 42,
            "operations": [
                {
                    "type": "put_latest_state",
                    "collection": "c1",
                    "record_key": "k1",
                    "payload_json": "{}",
                }
            ],
        }
    }
    act_resp = invoke(tmp_path, driver, act_req)
    assert act_resp["status"] == "complete", act_resp
    assert act_resp["samples"][0]["receipt"] == {
        "outcome": "committed",
        "affected_revision_count": 1,
    }

    # engine.erase_source
    erase_req = base_v2_request(digest, "engine.erase_source")
    erase_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1-erase.sqlite"}
    erase_req["queries"][0]["op_payload"] = {"source_id": "src-1"}
    erase_resp = invoke(tmp_path, driver, erase_req)
    assert erase_resp["status"] == "complete"
    assert erase_resp["samples"][0]["receipt"] == {
        "nodes_excised": 2,
        "edges_excised": 1,
    }

    # engine.purge success & post-timing verification failure
    purge_req = base_v2_request(digest, "engine.purge")
    purge_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1-purge.sqlite"}
    purge_req["queries"][0]["op_payload"] = {"logical_id": "purged-doc"}
    purge_resp = invoke(tmp_path, driver, purge_req)
    assert purge_resp["status"] == "complete"
    assert purge_resp["samples"][0]["receipt"] == {
        "purged": True,
        "logical_id": "purged-doc",
    }

    bad_purge = base_v2_request(digest, "engine.purge")
    bad_purge["queries"][0]["op_payload"] = {"logical_id": "still-present"}
    bad_purge_resp = invoke(tmp_path, driver, bad_purge)
    assert bad_purge_resp["status"] == "blocked"
    assert bad_purge_resp["error"]["code"] == "purge_verification_failed"
    assert log_path.is_file()


def test_frozen_evidence_and_graph_expand_ops(sandbox_v2, tmp_path):
    driver, digest, _ = sandbox_v2

    # freeze_read_context
    frc = invoke(tmp_path, driver, base_v2_request(digest, "engine.freeze_read_context"))
    assert frc["status"] == "complete"
    assert frc["samples"][0]["ids"] == []
    assert frc["samples"][0]["receipt"] == {
        "schema_version": 1,
        "view": {"valid_as_of": 1700000000},
        "eligibility": {
            "source_type": None,
            "kind": None,
            "created_after": None,
            "status": None,
            "attributes": [],
        },
        "token_prefix": "fdbfr1.",
    }

    # resolve_evidence_many sorted pairs
    rem = invoke(tmp_path, driver, base_v2_request(digest, "engine.resolve_evidence_many"))
    assert rem["status"] == "complete"
    assert rem["samples"][0]["ids"] == []
    assert rem["samples"][0]["receipt"] == {
        "pairs": [["rev-a", "src-1"], ["rev-b", "src-2"]]
    }

    # resolve_evidence fails with invalid_fixture if 0 evidence refs produced
    re_empty = base_v2_request(digest, "engine.resolve_evidence")
    re_empty["queries"][0]["text"] = "no-evidence"
    re_empty_resp = invoke(tmp_path, driver, re_empty)
    assert re_empty_resp["status"] == "blocked"
    assert re_empty_resp["error"]["code"] == "invalid_fixture"

    # resolve_graph_evidence
    rge = invoke(
        tmp_path,
        driver,
        base_v2_request(
            digest,
            "engine.resolve_graph_evidence",
            {"depth": 1, "view": {"valid_as_of": 1700000000}},
        ),
    )
    assert rge["status"] == "complete"
    assert rge["samples"][0]["receipt"] == {"pairs": [["rev-target-1", "src-g"]]}

    # resolve_graph_evidence fails with invalid_fixture if 0 graph evidence refs
    rge_empty = base_v2_request(
        digest,
        "engine.resolve_graph_evidence",
        {"depth": 1, "view": {"valid_as_of": 1700000000}},
    )
    rge_empty["queries"][0]["seed_id"] = "no-evidence"
    assert invoke(tmp_path, driver, rge_empty)["error"]["code"] == "invalid_fixture"

    # graph.expand with u64 decimal strings
    ge_req = base_v2_request(
        digest,
        "graph.expand",
        {"depth": 2, "view": {"valid_as_of": 1700000000}},
    )
    ge_req["queries"][0]["seed_id"] = "doc-1"
    ge_req["queries"][0]["op_payload"] = {
        "graph_expand": {"max_work_units": 500, "as_of_write_cursor": 12}
    }
    ge_resp = invoke(tmp_path, driver, ge_req)
    assert ge_resp["status"] == "complete"
    assert ge_resp["samples"][0]["ids"] == ["l:doc-2"]


def test_real_public_sdk_slice25_ops(tmp_path):
    ts_root = ROOT / "src/ts"
    if not (ts_root / "dist/index.js").is_file() or not list(ts_root.glob("fathomdb.*.node")):
        pytest.skip("the checkout has no local TypeScript SDK native build")
    native = next(ts_root.glob("fathomdb.*.node"))
    digest = hashlib.sha256(native.read_bytes()).hexdigest()
    database = tmp_path / "real-v2.sqlite"
    setup = """
const { Engine, admin } = await import(process.argv[2]);
admin.configureRuntime({ sqliteMode: 'performance' });
const engine = await Engine.open(process.argv[1], { useDefaultEmbedder: false });
try {
  await engine.write([
    { kind: 'doc', body: 'slice25 alpha body', logicalId: 'doc-1', sourceId: 'src-1' },
    { kind: 'doc', body: 'slice25 beta body', logicalId: 'doc-2', sourceId: 'src-2' },
  ]);
  await engine.drain(30000);
} finally { await engine.close(); }
"""
    prepared = subprocess.run(
        [str(NODE), "--input-type=module", "-e", setup, str(database), (ts_root / "dist/index.js").as_uri()],
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert prepared.returncode == 0, prepared.stderr
    req = base_v2_request(digest, "engine.freeze_read_context")
    req["database_path"] = str(database)
    resp = invoke(tmp_path, DRIVER, req)
    assert resp["status"] == "complete"
    assert resp["samples"][0]["receipt"]["token_prefix"] == "fdbfr1."


def test_ts_driver_canonical_writes_actuation_and_parity_guards(sandbox_v2, tmp_path):
    driver, digest, log_path = sandbox_v2

    # 1. graph.search_expand rejects expand-only options
    bad_gse = base_v2_request(
        digest,
        "graph.search_expand",
        {"limit": 5, "depth": 1, "direction": "outgoing", "view": {"valid_as_of": 1700000000}},
    )
    assert invoke(tmp_path, driver, bad_gse)["error"]["code"] == "invalid_request"

    # 2. mutating op with warmup_per_query > 0 without warmup_database_paths refused
    bad_wu = base_v2_request(digest, "engine.write")
    bad_wu["warmup_per_query"] = 1
    bad_wu["queries"][0]["op_payload"] = {"writes": [{"kind": "doc", "body": "x", "source_id": "s"}]}
    assert invoke(tmp_path, driver, bad_wu)["error"]["code"] == "invalid_request"

    # 3. canonical op_payload.writes with provenance on node & edge
    digest_hex = "b" * 64
    w_req = base_v2_request(digest, "engine.write")
    w_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1-w2.sqlite"}
    w_req["queries"][0]["op_payload"] = {
        "writes": [
            {
                "node": {"kind": "doc", "body": "n1", "source_id": "s1", "logical_id": "doc-1"},
                "provenance": {
                    "schema_version": 1,
                    "role": "canonical",
                    "artifact_revision_id": "art:1",
                    "source_version_id": "sv:1",
                },
            },
            {
                "edge": {"kind": "links", "from": "doc-1", "to": "doc-2", "source_id": "s1"},
                "provenance": {
                    "schema_version": 1,
                    "role": "derived",
                    "artifact_revision_id": "art:e1",
                    "source_version_id": "sv:1",
                    "source_revision_id": "art:1",
                    "source_locator": {"kind": "utf8_bytes", "start_inclusive": 0, "end_exclusive": 2},
                    "canonical_source_hash": {"algorithm": "sha256", "digest_hex": digest_hex},
                },
            },
        ]
    }
    w_resp = invoke(tmp_path, driver, w_req)
    assert w_resp["status"] == "complete", w_resp

    # 4. canonical op_payload.actuation with put_canonical_node, put_derived_node, put_derived_edge, register_source_dependency
    act_req = base_v2_request(digest, "engine.actuate")
    act_req["query_database_paths"] = {"q_1.alpha": "/tmp/q1-a2.sqlite"}
    act_req["queries"][0]["op_payload"] = {
        "actuation": {
            "operation_id": "op-canon",
            "operations": [
                {
                    "type": "put_canonical_node",
                    "record": {
                        "kind": "doc",
                        "body": "c",
                        "source_id": "s1",
                        "logical_id": "doc-c",
                        "provenance": {
                            "schema_version": 1,
                            "role": "canonical",
                            "artifact_revision_id": "art:c1",
                            "source_version_id": "sv:1",
                        },
                    },
                },
                {
                    "type": "put_derived_node",
                    "record": {
                        "kind": "doc",
                        "body": "d",
                        "source_id": "s1",
                        "logical_id": "doc-d",
                        "provenance": {
                            "schema_version": 1,
                            "role": "derived",
                            "artifact_revision_id": "art:d1",
                            "source_version_id": "sv:1",
                            "source_revision_id": "art:c1",
                            "source_locator": {"kind": "whole_body"},
                            "canonical_source_hash": {"algorithm": "sha256", "digest_hex": digest_hex},
                        },
                    },
                },
                {
                    "type": "put_derived_edge",
                    "record": {
                        "kind": "links",
                        "from": "doc-c",
                        "to": "doc-d",
                        "source_id": "s1",
                        "provenance": {
                            "schema_version": 1,
                            "role": "derived",
                            "artifact_revision_id": "art:e2",
                            "source_version_id": "sv:1",
                            "source_revision_id": "art:c1",
                            "source_locator": {"kind": "utf8_bytes", "start_inclusive": "0", "end_exclusive": "1"},
                            "canonical_source_hash": {"algorithm": "sha256", "digest_hex": digest_hex},
                        },
                    },
                },
                {
                    "type": "register_source_dependency",
                    "dependency": {
                        "schema_version": 1,
                        "dependency_id": "dep-1",
                        "source_revision_id": "art:c1",
                        "derived_revision_id": "art:d1",
                    },
                },
            ],
        }
    }
    act_resp = invoke(tmp_path, driver, act_req)
    assert act_resp["status"] == "complete", act_resp

    calls = [json.loads(line) for line in log_path.read_text(encoding="utf-8").splitlines()]
    write_call = [c for c in calls if c["fn"] == "write"][-1]
    assert write_call["batch"][0]["provenance"] == {
        "schemaVersion": 1,
        "role": "canonical",
        "artifactRevisionId": "art:1",
        "sourceVersionId": "sv:1",
    }
    assert write_call["batch"][1]["edge"]["provenance"] == {
        "schemaVersion": 1,
        "role": "derived",
        "artifactRevisionId": "art:e1",
        "sourceVersionId": "sv:1",
        "sourceRevisionId": "art:1",
        "sourceLocator": {"kind": "utf8_bytes", "startInclusive": "0", "endExclusive": "2"},
        "canonicalSourceHash": {"algorithm": "sha256", "digestHex": digest_hex},
    }

    act_call = [c for c in calls if c["fn"] == "actuate"][-1]
    ops = act_call["batch"]["operations"]
    assert ops[0]["record"]["sourceId"] == "s1"
    assert ops[1]["record"]["provenance"]["sourceLocator"] == {"kind": "whole_body"}
    assert ops[2]["record"]["provenance"]["sourceLocator"] == {
        "kind": "utf8_bytes",
        "startInclusive": "0",
        "endExclusive": "1",
    }
    assert ops[3]["dependency"] == {
        "schemaVersion": 1,
        "dependencyId": "dep-1",
        "sourceRevisionId": "art:c1",
        "derivedRevisionId": "art:d1",
    }
