"""Stage deterministic Track 2 and Track 3 benchmark fixtures and instantiate portable v3 configs."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
from pathlib import Path
from typing import Any

_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_BENCH_ROOT = Path("/mnt/data/worktrees/fathomdb-0.8.35-bench")
DEFAULT_TRACK23_PYTHON = Path("/mnt/data/fathomdb-track23-venv/bin/python")
DEFAULT_HIPPORAG_PYTHON = Path("/mnt/data/fathomdb-hipporag-venv/bin/python")

DEFAULT_LOCOMO_SOURCE = Path("/home/coreyt/projects/fathomdb/data/corpus-data/raw/locomo10.json")
DEFAULT_LONGMEMEVAL_ORACLE_SOURCE = Path(
    "/home/coreyt/projects/fathomdb/data/corpus-data/raw/longmemeval-cleaned/longmemeval_oracle.json"
)
DEFAULT_LONGMEMEVAL_S_SOURCE = Path(
    "/home/coreyt/projects/fathomdb/data/corpus-data/raw/longmemeval-cleaned/longmemeval_s_cleaned.json"
)
DEFAULT_MUSIQUE_SOURCE = Path("/home/coreyt/projects/fathomdb/data/corpus-data/raw/musique_dev.jsonl")

_LOCOMO_CAT_MAP = {
    1: "multi-hop",
    2: "temporal",
    4: "single-hop",
    5: "adversarial",
}

_TOKEN_RE = re.compile(r"[a-z0-9]{3,}")
_STOPWORDS = frozenset(
    {
        "the",
        "and",
        "for",
        "with",
        "from",
        "that",
        "this",
        "was",
        "were",
        "are",
        "his",
        "her",
        "their",
        "about",
        "into",
        "which",
        "when",
        "where",
        "who",
        "what",
    }
)


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _write_json(path: Path, payload: object) -> dict[str, str]:
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = (json.dumps(payload, indent=2, sort_keys=True, allow_nan=False) + "\n").encode("utf-8")
    path.write_bytes(raw)
    return {"path": str(path.resolve()), "sha256": hashlib.sha256(raw).hexdigest()}


def _stratified_select(
    items: list[dict[str, Any]],
    *,
    key_fn: Any,
    total_target: int,
) -> list[dict[str, Any]]:
    """Deterministically select up to total_target items balanced across groups."""
    groups: dict[str, list[dict[str, Any]]] = {}
    for item in items:
        groups.setdefault(str(key_fn(item)), []).append(item)
    ordered_keys = sorted(groups)
    selected: list[dict[str, Any]] = []
    idx = 0
    while len(selected) < total_target:
        added_any = False
        for k in ordered_keys:
            bucket = groups[k]
            if idx < len(bucket):
                selected.append(bucket[idx])
                added_any = True
                if len(selected) >= total_target:
                    break
        if not added_any:
            break
        idx += 1
    return selected


def _build_locomo_smoke(out_dir: Path) -> dict[str, Any]:
    corpus = [
        {
            "id": "locomo-smoke-0:D1:1",
            "body": "[2023-05-01] Alice: I joined the robotics club in Seattle.",
            "session_id": "locomo-smoke-0:s1",
            "timestamp": "2023-05-01T10:00:00Z",
            "scope": "locomo-smoke-0",
            "user_id": "locomo-smoke-0",
        },
        {
            "id": "locomo-smoke-0:D1:2",
            "body": "[2023-05-08] Bob: The robotics club meets every Tuesday at Building 4.",
            "session_id": "locomo-smoke-0:s1",
            "timestamp": "2023-05-08T10:00:00Z",
            "scope": "locomo-smoke-0",
            "user_id": "locomo-smoke-0",
        },
        {
            "id": "locomo-smoke-1:D1:1",
            "body": "[2023-06-12] Carol: I moved from Austin to Denver for a new lab role.",
            "session_id": "locomo-smoke-1:s1",
            "timestamp": "2023-06-12T10:00:00Z",
            "scope": "locomo-smoke-1",
            "user_id": "locomo-smoke-1",
        },
    ]
    queries = [
        {
            "id": "loc-smoke-q1",
            "text": "Which city is the robotics club in?",
            "category": "single-hop",
            "scope": "locomo-smoke-0",
            "user_id": "locomo-smoke-0",
        },
        {
            "id": "loc-smoke-q2",
            "text": "Where does Alice's club meet every Tuesday?",
            "category": "multi-hop",
            "scope": "locomo-smoke-0",
            "user_id": "locomo-smoke-0",
        },
        {
            "id": "loc-smoke-q3",
            "text": "When did Carol move from Austin to Denver?",
            "category": "temporal",
            "scope": "locomo-smoke-1",
            "user_id": "locomo-smoke-1",
        },
        {
            "id": "loc-smoke-q4",
            "text": "What color car does Carol drive?",
            "category": "adversarial",
            "scope": "locomo-smoke-1",
            "user_id": "locomo-smoke-1",
        },
    ]
    gold = {
        "loc-smoke-q1": {"answer": "Seattle", "evidence_ids": ["locomo-smoke-0:D1:1"]},
        "loc-smoke-q2": {
            "answer": "Building 4",
            "evidence_ids": ["locomo-smoke-0:D1:1", "locomo-smoke-0:D1:2"],
        },
        "loc-smoke-q3": {"answer": "June 12, 2023", "evidence_ids": ["locomo-smoke-1:D1:1"]},
        "loc-smoke-q4": {
            "answer": "Not mentioned in the conversation.",
            "evidence_ids": [],
            "abstain": True,
        },
    }
    return _finalize_fixture(out_dir, "track2.locomo.smoke.v1", corpus, queries, gold)


def _finalize_fixture(
    out_dir: Path,
    schema_version: str,
    corpus: Any,
    queries: list[dict[str, Any]],
    gold: dict[str, Any],
    *,
    extra_meta: dict[str, Any] | None = None,
) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)
    c_bind = _write_json(out_dir / "corpus.json", corpus)
    q_bind = _write_json(out_dir / "queries.json", queries)
    g_bind = _write_json(out_dir / "gold.json", gold)
    item_count = len(corpus["nodes"]) if isinstance(corpus, dict) and "nodes" in corpus else len(corpus)
    manifest: dict[str, Any] = {
        "schema_version": schema_version,
        "counts": {"items": item_count, "queries": len(queries)},
        "sha256": {
            "corpus.json": c_bind["sha256"],
            "queries.json": q_bind["sha256"],
            "gold.json": g_bind["sha256"],
        },
    }
    if extra_meta:
        manifest.update(extra_meta)
    m_bind = _write_json(out_dir / "manifest.json", manifest)
    return {
        "corpus": c_bind,
        "queries": q_bind,
        "gold": g_bind,
        "manifest": m_bind,
        "items": item_count,
        "queries_count": len(queries),
    }


def _stage_locomo_stratified(
    out_dir: Path,
    locomo_source: Path,
    *,
    num_convs: int = 2,
    target_queries: int = 120,
) -> dict[str, Any]:
    raw_convs = json.loads(locomo_source.read_text(encoding="utf-8"))
    chosen_convs = list(raw_convs[:num_convs])
    corpus: list[dict[str, Any]] = []
    candidate_qas: list[dict[str, Any]] = []

    for c_idx, conv in enumerate(chosen_convs):
        sample_id = str(conv.get("sample_id") or f"conv-{c_idx}")
        dialogue = conv.get("conversation", {})
        session_nums = sorted(
            {
                int(k.split("_")[1])
                for k in dialogue
                if k.startswith("session_") and not k.endswith("_date_time") and k.split("_")[1].isdigit()
            }
        )
        for s_num in session_nums:
            dt = str(dialogue.get(f"session_{s_num}_date_time") or "")
            turns = dialogue.get(f"session_{s_num}", [])
            for t_idx, turn in enumerate(turns):
                dia_id = str(turn.get("dia_id") or f"S{s_num}:{t_idx}")
                speaker = str(turn.get("speaker") or "speaker")
                text = str(turn.get("text") or "")
                corpus.append(
                    {
                        "id": f"{sample_id}:{dia_id}",
                        "body": f"[{dt}] {speaker}: {text}" if dt else f"{speaker}: {text}",
                        "session_id": f"{sample_id}:session_{s_num}",
                        "timestamp": dt or None,
                        "scope": sample_id,
                        "user_id": sample_id,
                    }
                )
        for q_idx, qa in enumerate(conv.get("qa", [])):
            cat_num = qa.get("category")
            if cat_num not in _LOCOMO_CAT_MAP:
                continue
            candidate_qas.append(
                {
                    "sample_id": sample_id,
                    "q_idx": q_idx,
                    "qa": qa,
                    "cat_label": _LOCOMO_CAT_MAP[cat_num],
                }
            )

    selected = _stratified_select(
        candidate_qas,
        key_fn=lambda row: row["cat_label"],
        total_target=target_queries,
    )
    queries: list[dict[str, Any]] = []
    gold: dict[str, Any] = {}
    for entry in selected:
        sample_id = entry["sample_id"]
        qa = entry["qa"]
        qid = f"{sample_id}:q{entry['q_idx']}"
        cat_label = entry["cat_label"]
        queries.append(
            {
                "id": qid,
                "text": str(qa["question"]),
                "category": cat_label,
                "scope": sample_id,
                "user_id": sample_id,
            }
        )
        ev_ids = [f"{sample_id}:{e}" for e in (qa.get("evidence") or [])]
        if cat_label == "adversarial":
            gold[qid] = {
                "answer": "Not mentioned in the conversation.",
                "evidence_ids": ev_ids,
                "abstain": True,
                "category": cat_label,
            }
        else:
            gold[qid] = {
                "answer": str(qa.get("answer") or ""),
                "evidence_ids": ev_ids,
                "abstain": False,
                "category": cat_label,
            }
    return _finalize_fixture(
        out_dir,
        "track2.locomo.stratified.v1",
        corpus,
        queries,
        gold,
        extra_meta={"conversations": [str(c.get("sample_id")) for c in chosen_convs]},
    )


def _build_longmemeval_smoke(out_dir: Path) -> dict[str, Any]:
    sample_items = [
        (
            "lme-smoke-1",
            "temporal-reasoning",
            "When did I renew my passport?",
            "March 14, 2024",
            "I renewed my passport on March 14, 2024 before the Tokyo trip.",
            "2024/03/20 (Wed) 10:00",
        ),
        (
            "lme-smoke-2",
            "multi-session",
            "Which database engine did I choose for my home server?",
            "FathomDB",
            "After testing two options, I chose FathomDB for my home server.",
            "2024/04/02 (Tue) 14:00",
        ),
        (
            "lme-smoke-3",
            "knowledge-update",
            "What is my current favorite coffee roast?",
            "Ethiopian light roast",
            "I switched from dark French roast to Ethiopian light roast last week.",
            "2024/04/10 (Wed) 09:00",
        ),
        (
            "lme-smoke-4",
            "single-session-user",
            "Which trail did I hike on Sunday?",
            "Skyline Ridge",
            "On Sunday morning I hiked Skyline Ridge with my dog.",
            "2024/04/15 (Mon) 18:00",
        ),
    ]
    corpus: list[dict[str, Any]] = []
    queries: list[dict[str, Any]] = []
    gold: dict[str, Any] = {}
    for qid, qtype, qtext, ans, body, dt in sample_items:
        doc_id = f"{qid}:s0:t0"
        corpus.append(
            {
                "id": doc_id,
                "body": f"[{dt}] user: {body}",
                "session_id": f"{qid}:s0",
                "timestamp": dt,
                "scope": qid,
                "user_id": qid,
            }
        )
        queries.append(
            {
                "id": qid,
                "text": qtext,
                "category": qtype,
                "scope": qid,
                "user_id": qid,
                "as_of": dt,
            }
        )
        gold[qid] = {
            "answer": ans,
            "evidence_ids": [doc_id],
            "question_type": qtype,
        }
    return _finalize_fixture(out_dir, "track2.longmemeval.smoke.v1", corpus, queries, gold)


def _stage_longmemeval_subset(
    out_dir: Path,
    source_path: Path,
    *,
    target_items: int,
    schema_version: str,
) -> dict[str, Any]:
    raw_items = json.loads(source_path.read_text(encoding="utf-8"))
    selected = _stratified_select(
        raw_items,
        key_fn=lambda row: row.get("question_type", "unknown"),
        total_target=target_items,
    )
    corpus: list[dict[str, Any]] = []
    queries: list[dict[str, Any]] = []
    gold: dict[str, Any] = {}

    for item in selected:
        qid = str(item["question_id"])
        qtype = str(item.get("question_type") or "unknown")
        sessions = item.get("haystack_sessions") or []
        dates = item.get("haystack_dates") or []
        sess_ids = item.get("haystack_session_ids") or []
        ans_sess_ids = set(item.get("answer_session_ids") or [])
        evidence_ids: list[str] = []

        for s_idx, turns in enumerate(sessions):
            s_id = str(sess_ids[s_idx]) if s_idx < len(sess_ids) else f"{qid}-s{s_idx}"
            dt = str(dates[s_idx]) if s_idx < len(dates) else ""
            for t_idx, turn in enumerate(turns):
                role = str(turn.get("role") or "user")
                content = str(turn.get("content") or "")
                doc_id = f"{qid}:s{s_idx}:t{t_idx}"
                corpus.append(
                    {
                        "id": doc_id,
                        "body": f"[{dt}] {role}: {content}" if dt else f"{role}: {content}",
                        "session_id": f"{qid}:{s_id}",
                        "timestamp": dt or None,
                        "scope": qid,
                        "user_id": qid,
                    }
                )
                if turn.get("has_answer") or (s_id in ans_sess_ids and role == "user"):
                    evidence_ids.append(doc_id)

        queries.append(
            {
                "id": qid,
                "text": str(item["question"]),
                "category": qtype,
                "scope": qid,
                "user_id": qid,
                "as_of": item.get("question_date"),
            }
        )
        gold[qid] = {
            "answer": str(item.get("answer") or ""),
            "evidence_ids": evidence_ids,
            "question_type": qtype,
        }

    return _finalize_fixture(
        out_dir,
        schema_version,
        corpus,
        queries,
        gold,
        extra_meta={"strict_per_item_scope": True},
    )


def stage_track2_fixtures(
    output_root: Path,
    *,
    locomo_source: Path = DEFAULT_LOCOMO_SOURCE,
    longmemeval_oracle_source: Path = DEFAULT_LONGMEMEVAL_ORACLE_SOURCE,
    longmemeval_s_source: Path = DEFAULT_LONGMEMEVAL_S_SOURCE,
    smoke: bool = False,
) -> dict[str, Any]:
    """Stage Track 2 LoCoMo and LongMemEval fixtures."""
    t2_root = output_root / "track2"
    staged: dict[str, Any] = {
        "locomo_smoke": _build_locomo_smoke(t2_root / "locomo_smoke"),
        "longmemeval_smoke": _build_longmemeval_smoke(t2_root / "longmemeval_smoke"),
    }
    if not smoke:
        if locomo_source.is_file():
            staged["locomo_stratified"] = _stage_locomo_stratified(
                t2_root / "locomo_stratified", locomo_source
            )
        if longmemeval_oracle_source.is_file():
            staged["longmemeval_oracle"] = _stage_longmemeval_subset(
                t2_root / "longmemeval_oracle",
                longmemeval_oracle_source,
                target_items=50,
                schema_version="track2.longmemeval.oracle.v1",
            )
        if longmemeval_s_source.is_file():
            staged["longmemeval_s_pilot"] = _stage_longmemeval_subset(
                t2_root / "longmemeval_s_pilot",
                longmemeval_s_source,
                target_items=3,
                schema_version="track2.longmemeval.s_pilot.v1",
            )
            staged["longmemeval_s_subset"] = _stage_longmemeval_subset(
                t2_root / "longmemeval_s_subset",
                longmemeval_s_source,
                target_items=12,
                schema_version="track2.longmemeval.s_subset.v1",
            )
    return staged


def _build_graph_temporal_smoke(out_dir: Path) -> dict[str, Any]:
    nodes = [
        {
            "id": "gt-s1-a",
            "body": "Alice leads platform engineering in scope s1.",
            "scope": "s1",
            "valid_from": 100,
            "valid_until": 500,
            "properties": {"role": "lead"},
        },
        {
            "id": "gt-s1-b",
            "body": "Bob maintains the storage kernel in scope s1.",
            "scope": "s1",
            "valid_from": 100,
            "valid_until": 500,
            "properties": {"role": "engineer"},
        },
        {
            "id": "gt-s1-c",
            "body": "Carol audits cryptographic keys in scope s1.",
            "scope": "s1",
            "valid_from": 200,
            "valid_until": 400,
            "properties": {"role": "auditor"},
        },
        {
            "id": "gt-s2-x",
            "body": "Xavier works in isolated scope s2.",
            "scope": "s2",
            "valid_from": 100,
            "valid_until": 500,
            "properties": {"role": "engineer"},
        },
    ]
    edges = [
        {
            "from": "gt-s1-a",
            "to": "gt-s1-b",
            "kind": "manages",
            "scope": "s1",
            "valid_from": 100,
            "valid_until": 500,
            "properties": {"weight": 10},
        },
        {
            "from": "gt-s1-b",
            "to": "gt-s1-c",
            "kind": "reviews",
            "scope": "s1",
            "valid_from": 200,
            "valid_until": 400,
            "properties": {"weight": 8},
        },
        {
            "from": "gt-s1-a",
            "to": "gt-s2-x",
            "kind": "manages",
            "scope": "s2",
            "valid_from": 100,
            "valid_until": 500,
            "properties": {"weight": 10},
        },
    ]
    queries = [
        {
            "id": "gt-smoke-1",
            "text": "1-hop engineer managed by Alice at t=250",
            "seed_ids": ["gt-s1-a"],
            "hops": 1,
            "as_of": 250,
            "scope": "s1",
            "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
            "target_predicates": [{"key": "role", "op": "eq", "value": "engineer"}],
        },
        {
            "id": "gt-smoke-2",
            "text": "2-hop auditor connected to Alice at t=250",
            "seed_ids": ["gt-s1-a"],
            "hops": 2,
            "as_of": 250,
            "scope": "s1",
            "target_predicates": [{"key": "role", "op": "eq", "value": "auditor"}],
        },
        {
            "id": "gt-smoke-3",
            "text": "2-hop auditor connected to Alice at t=150 (before Carol joined)",
            "seed_ids": ["gt-s1-a"],
            "hops": 2,
            "as_of": 150,
            "scope": "s1",
            "target_predicates": [{"key": "role", "op": "eq", "value": "auditor"}],
        },
    ]
    gold = {
        "gt-smoke-1": {"evidence_ids": ["gt-s1-b"], "path": ["gt-s1-a", "gt-s1-b"], "abstain": False},
        "gt-smoke-2": {
            "evidence_ids": ["gt-s1-c"],
            "path": ["gt-s1-a", "gt-s1-b", "gt-s1-c"],
            "abstain": False,
        },
        "gt-smoke-3": {"evidence_ids": [], "path": [], "abstain": True},
    }
    return _finalize_fixture(
        out_dir, "track3.graph_temporal.smoke.v1", {"nodes": nodes, "edges": edges}, queries, gold
    )


def _build_graph_1to3_hop_temporal(out_dir: Path) -> dict[str, Any]:
    """Generate a deterministic 1-3 hop temporal property graph across scopes."""
    nodes: list[dict[str, Any]] = []
    edges: list[dict[str, Any]] = []
    queries: list[dict[str, Any]] = []
    gold: dict[str, Any] = {}

    for c_idx in range(6):
        scope = f"org-{c_idx}"
        n0 = f"{scope}-root"
        n1 = f"{scope}-mid1"
        n2 = f"{scope}-mid2"
        n3 = f"{scope}-leaf"
        n_alt = f"{scope}-alt"
        nodes.extend(
            [
                {
                    "id": n0,
                    "body": f"Root controller in {scope}",
                    "scope": scope,
                    "valid_from": 100,
                    "valid_until": 1000,
                    "properties": {"role": "root", "tier": 1},
                },
                {
                    "id": n1,
                    "body": f"Service broker in {scope}",
                    "scope": scope,
                    "valid_from": 100,
                    "valid_until": 1000,
                    "properties": {"role": "broker", "tier": 2},
                },
                {
                    "id": n2,
                    "body": f"Storage shard in {scope}",
                    "scope": scope,
                    "valid_from": 200,
                    "valid_until": 800,
                    "properties": {"role": "shard", "tier": 2},
                },
                {
                    "id": n3,
                    "body": f"Vault endpoint in {scope}",
                    "scope": scope,
                    "valid_from": 300,
                    "valid_until": 700,
                    "properties": {"role": "vault", "tier": 3},
                },
                {
                    "id": n_alt,
                    "body": f"Deprecated backup in {scope}",
                    "scope": scope,
                    "valid_from": 100,
                    "valid_until": 250,
                    "properties": {"role": "vault", "tier": 1},
                },
            ]
        )
        edges.extend(
            [
                {
                    "from": n0,
                    "to": n1,
                    "kind": "routes_to",
                    "scope": scope,
                    "valid_from": 100,
                    "valid_until": 1000,
                    "properties": {"weight": 10},
                },
                {
                    "from": n1,
                    "to": n2,
                    "kind": "persists_to",
                    "scope": scope,
                    "valid_from": 200,
                    "valid_until": 800,
                    "properties": {"weight": 8},
                },
                {
                    "from": n2,
                    "to": n3,
                    "kind": "seals_with",
                    "scope": scope,
                    "valid_from": 300,
                    "valid_until": 700,
                    "properties": {"weight": 9},
                },
                {
                    "from": n0,
                    "to": n_alt,
                    "kind": "routes_to",
                    "scope": scope,
                    "valid_from": 100,
                    "valid_until": 250,
                    "properties": {"weight": 2},
                },
            ]
        )
        # 1-hop valid
        q1 = f"{scope}-q-1hop"
        queries.append(
            {
                "id": q1,
                "text": f"1-hop broker from {n0} at t=350",
                "seed_ids": [n0],
                "hops": 1,
                "as_of": 350,
                "scope": scope,
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                "target_predicates": [{"key": "role", "op": "eq", "value": "broker"}],
            }
        )
        gold[q1] = {"evidence_ids": [n1], "path": [n0, n1], "abstain": False}

        # 2-hop valid
        q2 = f"{scope}-q-2hop"
        queries.append(
            {
                "id": q2,
                "text": f"2-hop shard from {n0} at t=350",
                "seed_ids": [n0],
                "hops": 2,
                "as_of": 350,
                "scope": scope,
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                "target_predicates": [{"key": "role", "op": "eq", "value": "shard"}],
            }
        )
        gold[q2] = {"evidence_ids": [n2], "path": [n0, n1, n2], "abstain": False}

        # 3-hop valid
        q3 = f"{scope}-q-3hop"
        queries.append(
            {
                "id": q3,
                "text": f"3-hop vault from {n0} at t=500",
                "seed_ids": [n0],
                "hops": 3,
                "as_of": 500,
                "scope": scope,
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                "target_predicates": [{"key": "role", "op": "eq", "value": "vault"}],
            }
        )
        gold[q3] = {"evidence_ids": [n3], "path": [n0, n1, n2, n3], "abstain": False}

        # Negative / expired temporal query
        q4 = f"{scope}-q-expired"
        queries.append(
            {
                "id": q4,
                "text": f"3-hop vault from {n0} at t=900 (expired)",
                "seed_ids": [n0],
                "hops": 3,
                "as_of": 900,
                "scope": scope,
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                "target_predicates": [{"key": "role", "op": "eq", "value": "vault"}],
            }
        )
        gold[q4] = {"evidence_ids": [], "path": [], "abstain": True}

    return _finalize_fixture(
        out_dir, "track3.graph_temporal.1to3hop.v1", {"nodes": nodes, "edges": edges}, queries, gold
    )


def _build_musique_smoke(out_dir: Path) -> dict[str, Any]:
    nodes = [
        {
            "id": "ms-1__p0",
            "body": "Orion Lab: Orion Lab is headquartered in Zurich.",
            "scope": "ms-1",
            "kind": "passage",
        },
        {
            "id": "ms-1__p1",
            "body": "Zurich: Zurich sits on the Limmat River.",
            "scope": "ms-1",
            "kind": "passage",
        },
        {
            "id": "ms-2__p0",
            "body": "Vega Project: Vega Project uses rust kernels.",
            "scope": "ms-2",
            "kind": "passage",
        },
    ]
    edges = [
        {"from": "ms-1__p0", "to": "ms-1__p1", "kind": "related", "scope": "ms-1"}
    ]
    queries = [
        {
            "id": "ms-1",
            "text": "Which river flows through the city where Orion Lab is headquartered?",
            "hops": 2,
            "scope": "ms-1",
            "seed_ids": [],
        },
        {
            "id": "ms-2",
            "text": "Who founded the ocean observatory mentioned in Vega Project?",
            "hops": 2,
            "scope": "ms-2",
            "seed_ids": [],
        },
    ]
    gold = {
        "ms-1": {"evidence_ids": ["ms-1__p0", "ms-1__p1"], "abstain": False, "answer": "Limmat River"},
        "ms-2": {"evidence_ids": [], "abstain": True, "answer": ""},
    }
    return _finalize_fixture(
        out_dir, "track3.musique.smoke.v1", {"nodes": nodes, "edges": edges}, queries, gold
    )


def _stage_musique_100(out_dir: Path, musique_source: Path) -> dict[str, Any]:
    items: list[dict[str, Any]] = []
    with musique_source.open("r", encoding="utf-8") as fh:
        for line in fh:
            if line.strip():
                items.append(json.loads(line))
    selected = _stratified_select(
        items,
        key_fn=lambda row: f"{row.get('hop_count', 2)}:{bool(row.get('answerable', True))}",
        total_target=100,
    )
    nodes: list[dict[str, Any]] = []
    edges: list[dict[str, Any]] = []
    queries: list[dict[str, Any]] = []
    gold: dict[str, Any] = {}

    for item in selected:
        item_id = str(item["id"])
        paragraphs = list(item.get("paragraphs") or [])
        para_tokens: list[tuple[str, set[str]]] = []
        supporting_ids: list[str] = []

        for p in paragraphs:
            nid = f"{item_id}__p{p['idx']}"
            title = str(p.get("title") or "")
            text = str(p.get("text") or "")
            body = f"{title}: {text}" if title else text
            nodes.append({"id": nid, "body": body, "scope": item_id, "kind": "passage"})
            toks = {t for t in _TOKEN_RE.findall(body.lower()) if t not in _STOPWORDS}
            para_tokens.append((nid, toks))
            if p.get("is_supporting") and item.get("answerable", True):
                supporting_ids.append(nid)

        for i in range(len(para_tokens)):
            nid_a, toks_a = para_tokens[i]
            for j in range(i + 1, len(para_tokens)):
                nid_b, toks_b = para_tokens[j]
                if len(toks_a & toks_b) >= 2:
                    edges.append({"from": nid_a, "to": nid_b, "kind": "related", "scope": item_id})
                    edges.append({"from": nid_b, "to": nid_a, "kind": "related", "scope": item_id})

        answerable = bool(item.get("answerable", True))
        queries.append(
            {
                "id": item_id,
                "text": str(item["question"]),
                "hops": max(1, min(3, int(item.get("hop_count") or 2))),
                "scope": item_id,
                "seed_ids": [],
            }
        )
        gold[item_id] = {
            "evidence_ids": supporting_ids if answerable else [],
            "abstain": not answerable,
            "answer": str(item.get("answer") or "") if answerable else "",
        }

    return _finalize_fixture(
        out_dir, "track3.musique.100.v1", {"nodes": nodes, "edges": edges}, queries, gold
    )


def stage_track3_fixtures(
    output_root: Path,
    *,
    musique_source: Path = DEFAULT_MUSIQUE_SOURCE,
    smoke: bool = False,
) -> dict[str, Any]:
    """Stage Track 3 temporal property-graph and MuSiQue multi-hop reachability fixtures."""
    t3_root = output_root / "track3"
    staged: dict[str, Any] = {
        "graph_temporal_smoke": _build_graph_temporal_smoke(t3_root / "graph_temporal_smoke"),
        "graph_1to3_hop_temporal": _build_graph_1to3_hop_temporal(t3_root / "graph_1to3_hop_temporal"),
        "musique_smoke": _build_musique_smoke(t3_root / "musique_smoke"),
    }
    if not smoke and musique_source.is_file():
        staged["musique_100"] = _stage_musique_100(t3_root / "musique_100", musique_source)
    return staged


def stage_all_fixtures(
    output_root: str | Path = DEFAULT_BENCH_ROOT / "fixtures",
    *,
    locomo_source: str | Path = DEFAULT_LOCOMO_SOURCE,
    longmemeval_oracle_source: str | Path = DEFAULT_LONGMEMEVAL_ORACLE_SOURCE,
    longmemeval_s_source: str | Path = DEFAULT_LONGMEMEVAL_S_SOURCE,
    musique_source: str | Path = DEFAULT_MUSIQUE_SOURCE,
    smoke: bool = False,
) -> dict[str, Any]:
    """Stage all Track 2 and Track 3 fixtures and return their bindings."""
    root = Path(output_root)
    root.mkdir(parents=True, exist_ok=True)
    return {
        "output_root": str(root.resolve()),
        "smoke": smoke,
        "track2": stage_track2_fixtures(
            root,
            locomo_source=Path(locomo_source),
            longmemeval_oracle_source=Path(longmemeval_oracle_source),
            longmemeval_s_source=Path(longmemeval_s_source),
            smoke=smoke,
        ),
        "track3": stage_track3_fixtures(
            root,
            musique_source=Path(musique_source),
            smoke=smoke,
        ),
    }


def _apply_fixture_to_cfg(
    cfg: dict[str, Any],
    fx: dict[str, Any],
    *,
    case_id: str,
    workload_name: str,
    adapter_name: str,
    product_name: str,
    cap_usd: float,
    dry_run: bool = True,
    extra_settings: dict[str, Any] | None = None,
) -> dict[str, Any]:
    out = json.loads(json.dumps(cfg))
    adapter_path = (_ROOT / "experiments" / "adapters" / f"{adapter_name}.py").resolve()
    adapter_sha = _sha256_file(adapter_path) if adapter_path.is_file() else "0" * 64
    out["budget"]["cap_usd"] = float(cap_usd)
    out["budget"]["dry_run"] = bool(dry_run)
    out["run"]["case_id"] = case_id
    out["run"]["product"]["name"] = product_name
    out["run"]["workload"]["name"] = workload_name
    out["run"]["workload"]["items"] = fx["items"]
    out["run"]["workload"]["queries"] = fx["queries_count"]
    out["run"]["workload"]["corpus_sha256"] = fx["corpus"]["sha256"]
    out["run"]["workload"]["queries_sha256"] = fx["queries"]["sha256"]
    if extra_settings:
        out["run"]["settings"].update(extra_settings)
    out["adapter"]["id"] = adapter_name.replace("_", "-")
    out["adapter"]["path"] = str(adapter_path)
    out["adapter"]["sha256"] = adapter_sha
    out["inputs"]["corpus"] = fx["corpus"]
    out["inputs"]["queries"] = fx["queries"]
    out["inputs"]["gold"] = fx["gold"]
    return out


def instantiate_bench_configs(
    staged: dict[str, Any],
    *,
    bench_root: str | Path = DEFAULT_BENCH_ROOT,
    track23_python: str | Path = DEFAULT_TRACK23_PYTHON,
    hipporag_python: str | Path = DEFAULT_HIPPORAG_PYTHON,
    fathomdb_bin: str | Path | None = None,
    surrealdb_driver_bin: str | Path | None = None,
) -> list[Path]:
    """Instantiate portable Track 2 & Track 3 templates into bench_root/configs/competitive/."""
    bench_dir = Path(bench_root)
    cfg_dir = bench_dir / "configs" / "competitive"
    cfg_dir.mkdir(parents=True, exist_ok=True)
    tpl_dir = _ROOT / "experiments" / "configs" / "competitive"
    written: list[Path] = []

    t2_arms = [
        ("fathomdb_track2", "FathomDB", 1.25, {"embedder": "default", "drain_timeout_s": 120}),
        ("naive_rag_track2", "NaiveRAG", 1.25, {"embedder": "auto"}),
        ("mem0_track2", "Mem0", 3.0, {"mem0_embed_provider": "huggingface"}),
        ("graphiti_track2", "Graphiti", 4.0, {"embed_model": "gemini-embedding-001"}),
    ]

    t2_datasets = [
        ("locomo", "track2-locomo.template.json", "locomo_stratified", False),
        ("locomo-smoke", "track2-locomo.template.json", "locomo_smoke", True),
        ("longmemeval-oracle", "track2-longmemeval-oracle.template.json", "longmemeval_oracle", False),
        ("longmemeval-smoke", "track2-longmemeval-oracle.template.json", "longmemeval_smoke", True),
        ("longmemeval-s", "track2-longmemeval-s.template.json", "longmemeval_s_subset", False),
        ("longmemeval-s-pilot", "track2-longmemeval-s.template.json", "longmemeval_s_pilot", False),
    ]
    for ds_slug, tpl_name, fx_key, is_smoke in t2_datasets:
        fx = staged["track2"].get(fx_key)
        if fx is None:
            continue
        tpl = json.loads((tpl_dir / tpl_name).read_text(encoding="utf-8"))
        for adapter_name, product_name, live_cap, settings in t2_arms:
            cap = 0.0 if is_smoke else (min(1.25, live_cap) if "pilot" in ds_slug else live_cap)
            arm_slug = adapter_name.removesuffix("_track2").replace("_", "-")
            case_id = f"track2-{ds_slug}-{arm_slug}"
            cfg = _apply_fixture_to_cfg(
                tpl,
                fx,
                case_id=case_id,
                workload_name=ds_slug,
                adapter_name=adapter_name,
                product_name=product_name,
                cap_usd=cap,
                dry_run=(is_smoke or adapter_name != "hipporag2_track3"),
                extra_settings=settings,
            )
            out_path = cfg_dir / f"{case_id}.json"
            _write_json(out_path, cfg)
            written.append(out_path)

    t3_graph_arms = [
        ("fathomdb_track3", "FathomDB", "fathomdb", {"embedder": "none"}),
        ("kuzu_track3", "Kuzu", "kuzu", {}),
        ("surrealdb_track3", "SurrealDB", "surrealdb-rocksdb", {"kv_backend": "rocksdb"}),
        ("surrealdb_track3", "SurrealDB", "surrealdb-surrealkv", {"kv_backend": "surrealkv"}),
    ]
    for ds_slug, tpl_name, fx_key in [
        ("graph-temporal", "track3-graph-temporal.template.json", "graph_1to3_hop_temporal"),
        ("graph-temporal-smoke", "track3-graph-temporal.template.json", "graph_temporal_smoke"),
    ]:
        fx = staged["track3"].get(fx_key)
        if fx is None:
            continue
        tpl = json.loads((tpl_dir / tpl_name).read_text(encoding="utf-8"))
        for adapter_name, product_name, arm_slug, settings in t3_graph_arms:
            case_id = f"track3-{ds_slug}-{arm_slug}"
            cfg = _apply_fixture_to_cfg(
                tpl,
                fx,
                case_id=case_id,
                workload_name=ds_slug,
                adapter_name=adapter_name,
                product_name=product_name,
                cap_usd=0.0,
                dry_run=True,
                extra_settings=settings,
            )
            out_path = cfg_dir / f"{case_id}.json"
            _write_json(out_path, cfg)
            written.append(out_path)

    for ds_slug, fx_key, is_smoke in [
        ("musique", "musique_100", False),
        ("musique-smoke", "musique_smoke", True),
    ]:
        fx = staged["track3"].get(fx_key)
        if fx is None:
            continue
        tpl = json.loads((tpl_dir / "track3-musique.template.json").read_text(encoding="utf-8"))
        musique_arms = [
            *[(a, p, s, 0.0, st) for (a, p, s, st) in t3_graph_arms],
            ("hipporag2_track3", "HippoRAG2", "hipporag2", 0.0 if is_smoke else 10.0, {}),
        ]
        for adapter_name, product_name, arm_slug, cap, settings in musique_arms:
            case_id = f"track3-{ds_slug}-{arm_slug}"
            cfg = _apply_fixture_to_cfg(
                tpl,
                fx,
                case_id=case_id,
                workload_name=ds_slug,
                adapter_name=adapter_name,
                product_name=product_name,
                cap_usd=cap,
                dry_run=(is_smoke or adapter_name != "hipporag2_track3"),
                extra_settings=settings,
            )
            out_path = cfg_dir / f"{case_id}.json"
            _write_json(out_path, cfg)
            written.append(out_path)

    resolved_fathomdb = str(Path(fathomdb_bin) if fathomdb_bin else (_ROOT / "target" / "release" / "fathomdb"))
    resolved_surreal = str(
        Path(surrealdb_driver_bin)
        if surrealdb_driver_bin
        else (_ROOT / "target" / "release" / "comp-surrealdb-driver")
    )
    _write_json(
        cfg_dir / "track23-runtime-env.json",
        {
            "bench_root": str(bench_dir.resolve()),
            "artifact_root": str((bench_dir / "runs").resolve()),
            "receipts_root": str((bench_dir / "receipts").resolve()),
            "track23_python": str(track23_python),
            "hipporag_python": str(hipporag_python),
            "fathomdb_bin": resolved_fathomdb,
            "surrealdb_driver_bin": resolved_surreal,
        },
    )
    return written


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Stage Track 2 and Track 3 fixtures and instantiate bench v3 configs."
    )
    parser.add_argument(
        "--bench-root",
        type=Path,
        default=DEFAULT_BENCH_ROOT,
        help="External bench directory (default: /mnt/data/worktrees/fathomdb-0.8.35-bench)",
    )
    parser.add_argument("--locomo-source", type=Path, default=DEFAULT_LOCOMO_SOURCE)
    parser.add_argument("--longmemeval-oracle-source", type=Path, default=DEFAULT_LONGMEMEVAL_ORACLE_SOURCE)
    parser.add_argument("--longmemeval-s-source", type=Path, default=DEFAULT_LONGMEMEVAL_S_SOURCE)
    parser.add_argument("--musique-source", type=Path, default=DEFAULT_MUSIQUE_SOURCE)
    parser.add_argument("--smoke", action="store_true", help="Stage only compact $0 smoke fixtures")
    parser.add_argument("--skip-instantiate", action="store_true", help="Only stage fixtures")
    args = parser.parse_args(argv)

    staged = stage_all_fixtures(
        args.bench_root / "fixtures",
        locomo_source=args.locomo_source,
        longmemeval_oracle_source=args.longmemeval_oracle_source,
        longmemeval_s_source=args.longmemeval_s_source,
        musique_source=args.musique_source,
        smoke=args.smoke,
    )
    written: list[Path] = []
    if not args.skip_instantiate:
        written = instantiate_bench_configs(staged, bench_root=args.bench_root)
    print(
        json.dumps(
            {
                "bench_root": str(args.bench_root),
                "staged": staged,
                "instantiated_configs": [str(p) for p in written],
            },
            indent=2,
            sort_keys=True,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
