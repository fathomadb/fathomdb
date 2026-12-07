"""Tests for Slice 40 WS-2: Track 2 & Track 3 fixture staging, isolation, and v3 templates."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from experiments import competitive_runner, prepare_track2_track3_fixtures as prep


_ROOT = Path(__file__).resolve().parents[2]
_TEMPLATES_DIR = _ROOT / "experiments" / "configs" / "competitive"


def _write_synthetic_locomo_source(path: Path) -> Path:
    convs = []
    for c_idx in range(2):
        sid = f"conv-{c_idx}"
        qa = []
        for cat in (1, 2, 4, 5):
            for q_i in range(20):
                item: dict[str, Any] = {
                    "question": f"Q {sid} cat{cat} #{q_i}?",
                    "evidence": [f"D1:{(q_i % 4) + 1}"],
                    "category": cat,
                }
                if cat == 5:
                    item["adversarial_answer"] = f"wrong-{q_i}"
                else:
                    item["answer"] = f"ans-{sid}-c{cat}-{q_i}"
                qa.append(item)
        convs.append(
            {
                "sample_id": sid,
                "qa": qa,
                "conversation": {
                    "speaker_a": "Alice",
                    "speaker_b": "Bob",
                    "session_1_date_time": "1:00 pm on 8 May, 2023",
                    "session_1": [
                        {"speaker": "Alice", "dia_id": "D1:1", "text": "Hello Bob, I joined the robotics club."},
                        {"speaker": "Bob", "dia_id": "D1:2", "text": "Nice! I visited Seattle in May 2023."},
                        {"speaker": "Alice", "dia_id": "D1:3", "text": "We have a meetup next Friday."},
                        {"speaker": "Bob", "dia_id": "D1:4", "text": "Let us bring the prototype."},
                    ],
                },
            }
        )
    path.write_text(json.dumps(convs) + "\n", encoding="utf-8")
    return path


def _write_synthetic_longmemeval_source(path: Path, count: int) -> Path:
    qtypes = [
        "temporal-reasoning",
        "multi-session",
        "knowledge-update",
        "single-session-preference",
        "single-session-assistant",
        "single-session-user",
    ]
    items = []
    for idx in range(count):
        qt = qtypes[idx % len(qtypes)]
        qid = f"lme-{idx:03d}"
        items.append(
            {
                "question_id": qid,
                "question_type": qt,
                "question": f"What happened for {qid}?",
                "answer": f"answer-{qid}",
                "question_date": "2023/06/01 (Thu) 10:00",
                "haystack_dates": ["2023/05/01 (Mon) 09:00", "2023/05/10 (Wed) 11:00"],
                "haystack_session_ids": [f"{qid}-s0", f"{qid}-s1"],
                "haystack_sessions": [
                    [{"role": "user", "content": f"Context A for {qid}.", "has_answer": True}],
                    [{"role": "assistant", "content": f"Context B for {qid}.", "has_answer": False}],
                ],
                "answer_session_ids": [f"{qid}-s0"],
            }
        )
    path.write_text(json.dumps(items) + "\n", encoding="utf-8")
    return path


def _write_synthetic_musique_source(path: Path, count: int) -> Path:
    lines = []
    for idx in range(count):
        hop = 2 + (idx % 3)
        answerable = (idx % 5) != 0
        lines.append(
            json.dumps(
                {
                    "id": f"mus-{idx:04d}",
                    "question": f"Multi-hop question {idx} about Entity{idx}?",
                    "answer": f"Target{idx}",
                    "answer_aliases": [],
                    "answerable": answerable,
                    "hop_count": hop,
                    "paragraphs": [
                        {
                            "idx": 0,
                            "title": f"Entity{idx}",
                            "text": f"Entity{idx} connects to Bridge{idx}.",
                            "is_supporting": True,
                        },
                        {
                            "idx": 1,
                            "title": f"Bridge{idx}",
                            "text": f"Bridge{idx} leads to Target{idx}.",
                            "is_supporting": answerable,
                        },
                        {
                            "idx": 2,
                            "title": f"Distractor{idx}",
                            "text": f"Unrelated fact {idx}.",
                            "is_supporting": False,
                        },
                    ],
                }
            )
        )
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def test_track2_smoke_and_per_item_scope_isolation(tmp_path: Path) -> None:
    staged = prep.stage_track2_fixtures(tmp_path / "fixtures", smoke=True)
    assert "locomo_smoke" in staged
    assert "longmemeval_smoke" in staged

    loc_dir = Path(staged["locomo_smoke"]["corpus"]["path"]).parent
    loc_corpus = json.loads((loc_dir / "corpus.json").read_text(encoding="utf-8"))
    loc_queries = json.loads((loc_dir / "queries.json").read_text(encoding="utf-8"))
    loc_gold = json.loads((loc_dir / "gold.json").read_text(encoding="utf-8"))
    assert {q["category"] for q in loc_queries} == {
        "single-hop",
        "multi-hop",
        "temporal",
        "adversarial",
    }
    corpus_scopes = {d["scope"] for d in loc_corpus}
    for q in loc_queries:
        assert q["scope"] in corpus_scopes
        assert q["id"] in loc_gold

    lme_dir = Path(staged["longmemeval_smoke"]["corpus"]["path"]).parent
    lme_corpus = json.loads((lme_dir / "corpus.json").read_text(encoding="utf-8"))
    lme_queries = json.loads((lme_dir / "queries.json").read_text(encoding="utf-8"))
    lme_gold = json.loads((lme_dir / "gold.json").read_text(encoding="utf-8"))
    q_scopes = [q["scope"] for q in lme_queries]
    assert len(q_scopes) == len(set(q_scopes)), "LongMemEval queries must have unique per-item scope"
    for q in lme_queries:
        matching_docs = [d for d in lme_corpus if d["scope"] == q["scope"]]
        assert matching_docs, f"No isolated haystack docs for {q['id']}"
        assert all(d["user_id"] == q["scope"] for d in matching_docs)
        assert q["id"] in lme_gold


def test_track2_stratified_staging_from_sources(tmp_path: Path) -> None:
    loc_src = _write_synthetic_locomo_source(tmp_path / "locomo10.json")
    lme_o_src = _write_synthetic_longmemeval_source(tmp_path / "longmemeval_oracle.json", 60)
    lme_s_src = _write_synthetic_longmemeval_source(tmp_path / "longmemeval_s_cleaned.json", 24)

    staged = prep.stage_track2_fixtures(
        tmp_path / "fixtures",
        locomo_source=loc_src,
        longmemeval_oracle_source=lme_o_src,
        longmemeval_s_source=lme_s_src,
        smoke=False,
    )
    assert staged["locomo_stratified"]["queries_count"] == 120
    assert staged["longmemeval_oracle"]["queries_count"] == 50
    assert staged["longmemeval_s_pilot"]["queries_count"] == 3
    assert staged["longmemeval_s_subset"]["queries_count"] == 12

    for key in ("longmemeval_oracle", "longmemeval_s_pilot", "longmemeval_s_subset"):
        q_path = Path(staged[key]["queries"]["path"])
        c_path = Path(staged[key]["corpus"]["path"])
        queries = json.loads(q_path.read_text(encoding="utf-8"))
        corpus = json.loads(c_path.read_text(encoding="utf-8"))
        q_scopes = {q["scope"] for q in queries}
        assert len(q_scopes) == len(queries)
        assert all(d["scope"] in q_scopes for d in corpus)


def test_track3_temporal_and_musique_staging(tmp_path: Path) -> None:
    mus_src = _write_synthetic_musique_source(tmp_path / "musique_dev.jsonl", 120)
    staged = prep.stage_track3_fixtures(
        tmp_path / "fixtures",
        musique_source=mus_src,
        smoke=False,
    )
    assert {"graph_temporal_smoke", "graph_1to3_hop_temporal", "musique_smoke", "musique_100"} <= set(staged)

    gt_corpus = json.loads(Path(staged["graph_1to3_hop_temporal"]["corpus"]["path"]).read_text(encoding="utf-8"))
    gt_queries = json.loads(Path(staged["graph_1to3_hop_temporal"]["queries"]["path"]).read_text(encoding="utf-8"))
    gt_gold = json.loads(Path(staged["graph_1to3_hop_temporal"]["gold"]["path"]).read_text(encoding="utf-8"))
    assert {q["hops"] for q in gt_queries} >= {1, 2, 3}
    assert any(q.get("as_of") is not None for q in gt_queries)
    assert any(q.get("edge_predicates") for q in gt_queries)
    assert any(q.get("target_predicates") for q in gt_queries)
    assert all(n.get("valid_from") is not None for n in gt_corpus["nodes"])
    for q in gt_queries:
        assert q["id"] in gt_gold
        assert "evidence_ids" in gt_gold[q["id"]]

    m_queries = json.loads(Path(staged["musique_100"]["queries"]["path"]).read_text(encoding="utf-8"))
    m_gold = json.loads(Path(staged["musique_100"]["gold"]["path"]).read_text(encoding="utf-8"))
    assert len(m_queries) == 100
    assert any(m_gold[q["id"]].get("abstain") for q in m_queries)
    assert any(m_gold[q["id"]].get("evidence_ids") for q in m_queries)


def test_portable_v3_templates_are_valid() -> None:
    expected_templates = [
        "track2-locomo.template.json",
        "track2-longmemeval-oracle.template.json",
        "track2-longmemeval-s.template.json",
        "track3-graph-temporal.template.json",
        "track3-musique.template.json",
    ]
    for name in expected_templates:
        tpl_path = _TEMPLATES_DIR / name
        assert tpl_path.is_file(), f"Missing template {tpl_path}"
        plan, _ = competitive_runner.load_plan(tpl_path)
        assert plan["schema_version"] == "competitive.experiment.v3"
        assert plan["budget"]["reader_judge_model"] == "gemini-hydrogen"
        assert plan["budget"]["dry_run"] is True


def test_instantiate_track2_track3_configs_and_budget_caps(tmp_path: Path) -> None:
    loc_src = _write_synthetic_locomo_source(tmp_path / "locomo10.json")
    lme_o_src = _write_synthetic_longmemeval_source(tmp_path / "longmemeval_oracle.json", 60)
    lme_s_src = _write_synthetic_longmemeval_source(tmp_path / "longmemeval_s_cleaned.json", 24)
    mus_src = _write_synthetic_musique_source(tmp_path / "musique_dev.jsonl", 120)

    bench_root = tmp_path / "bench"
    staged = prep.stage_all_fixtures(
        bench_root / "fixtures",
        locomo_source=loc_src,
        longmemeval_oracle_source=lme_o_src,
        longmemeval_s_source=lme_s_src,
        musique_source=mus_src,
        smoke=False,
    )
    written = prep.instantiate_bench_configs(staged, bench_root=bench_root)
    assert written

    t2_live_cap_sum = 0.0
    hippo_caps: list[float] = []
    for cfg_path in written:
        plan, _ = competitive_runner.load_plan(cfg_path)
        out_probe = tmp_path / "preflight-probe" / cfg_path.stem
        competitive_runner.preflight(cfg_path, out_probe)
        if cfg_path.name.startswith("track2-"):
            if "smoke" in cfg_path.name:
                assert plan["budget"]["dry_run"] is True
            else:
                assert plan["budget"]["dry_run"] is False
                if "pilot" not in cfg_path.name:
                    t2_live_cap_sum += float(plan["budget"]["cap_usd"])
        elif cfg_path.name.startswith("track3-"):
            if "hipporag2" in cfg_path.name and "smoke" not in cfg_path.name:
                assert plan["budget"]["dry_run"] is False
            else:
                assert plan["budget"]["dry_run"] is True
        if "hipporag2" in cfg_path.name:
            hippo_caps.append(float(plan["budget"]["cap_usd"]))

    assert t2_live_cap_sum <= 36.0
    assert hippo_caps and all(c <= 10.0 for c in hippo_caps)
    assert t2_live_cap_sum + sum(hippo_caps) <= 45.0
