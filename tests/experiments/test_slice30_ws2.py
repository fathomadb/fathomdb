"""Tests for Slice 30 WS-2: Track 1 & Track 4 portable configs, scale fixtures, and instantiation."""

from __future__ import annotations

import json
from pathlib import Path

from experiments import competitive_runner, prepare_track1_track4_fixtures, sdk_benchmark

_ROOT = Path(__file__).resolve().parents[2]

_TRACK1_TEMPLATES = (
    "track1-nfcorpus-retrieval.template.json",
    "track1-nfcorpus-latency.template.json",
    "track1-scale-latency.template.json",
    "track1-design-controls-retrieval.template.json",
    "track1-design-controls-answer.template.json",
)

_TRACK4_TEMPLATES = (
    "track4-scale-latency.template.json",
    "track4-ops-parity.template.json",
    "track4-ops-mutating.template.json",
    "track4-retrieval-answer.template.json",
)


def test_prepare_track1_track4_fixtures_smoke_and_instantiation(tmp_path: Path):
    fx_root = tmp_path / "fixtures"
    bench_root = tmp_path / "bench"
    rc = prepare_track1_track4_fixtures.main(
        [
            "--output-root",
            str(fx_root),
            "--smoke",
            "--instantiate-bench-root",
            str(bench_root),
        ]
    )
    assert rc == 0

    # Track 1 NFCorpus & scale tiers with derived_fixture disclosure on 50k/100k
    nf_manifest = json.loads(
        (fx_root / "track1/nfcorpus/manifest.json").read_text(encoding="utf-8")
    )
    assert nf_manifest["counts"]["documents"] > 0
    for tier in ("10k", "50k", "100k"):
        manifest = json.loads(
            (fx_root / f"track1/{tier}/manifest.json").read_text(encoding="utf-8")
        )
        if tier in {"50k", "100k"}:
            assert manifest["origin"] == "derived_fixture"

    # Track 1 5-class Design-Controls smoke fixture
    dc_dir = fx_root / "track1/design_controls_smoke"
    dc_queries = json.loads((dc_dir / "queries.json").read_text(encoding="utf-8"))
    dc_gold = json.loads((dc_dir / "gold.json").read_text(encoding="utf-8"))
    dc_edges = json.loads((dc_dir / "edges.json").read_text(encoding="utf-8"))
    assert {q["query_class"] for q in dc_queries} == {
        "exact-ID",
        "paraphrase",
        "conflicting-revision",
        "missing-evidence abstention",
        "graph-hop",
    }
    assert len(dc_edges) >= 2
    assert dc_gold["dc-q-abstain"]["abstain"] is True

    # Track 4 sdk.fixture.v2 scale tiers & ops_parity pass _load_fixture
    for tier in ("1k", "10k", "50k", "100k"):
        fx_path = fx_root / f"track4/scale-{tier}.json"
        loaded = sdk_benchmark._load_fixture({"path": str(fx_path), "sha256": prepare_track1_track4_fixtures._sha256_file(fx_path)})
        assert loaded["schema_version"] == "sdk.fixture.v2"
        assert "engine.search_text_only" in loaded["oracles"]
        assert "engine.search" in loaded["oracles"]

    ops_path = fx_root / "track4/ops-parity.json"
    ops_loaded = sdk_benchmark._load_fixture(
        {"path": str(ops_path), "sha256": prepare_track1_track4_fixtures._sha256_file(ops_path)}
    )
    assert ops_loaded["provenance_mode"] is True
    assert len(ops_loaded["edges"]) >= 2
    assert "graph.expand" in ops_loaded["oracles"]

    mut_path = fx_root / "track4/ops-mutating.json"
    mut_loaded = sdk_benchmark._load_fixture(
        {"path": str(mut_path), "sha256": prepare_track1_track4_fixtures._sha256_file(mut_path)}
    )
    assert mut_loaded["oracle_mode"] == "receipt"
    assert "receipt" not in mut_loaded["gold"]["q_mut_1"]
    assert "engine.actuate" in mut_loaded["gold"]["q_mut_1"]["receipt_by_op"]
    assert (
        sdk_benchmark._check_oracle(
            {"operation_id": "engine.actuate", "family": "latency_capacity"},
            mut_loaded,
            {},
            {
                q["id"]: mut_loaded["gold"][q["id"]]["receipt_by_op"]["engine.actuate"]
                for q in mut_loaded["queries"]
            },
        )
        == "verified"
    )

    # Instantiated configs validate cleanly (including per-tier Track 1 & Track 4 scale configs)
    for name in _TRACK1_TEMPLATES:
        inst_path = bench_root / "configs/competitive" / name.replace(".template.json", ".json")
        assert inst_path.is_file()
        plan, _ = competitive_runner.load_plan(inst_path)
        assert plan["schema_version"] == "competitive.experiment.v3"
    for tier in ("10k", "50k", "100k"):
        t1_tier = bench_root / "configs/competitive" / f"track1-scale-latency-{tier}.json"
        assert t1_tier.is_file()
        t1_plan, _ = competitive_runner.load_plan(t1_tier)
        assert f"/{tier}/" in t1_plan["inputs"]["corpus"]["path"]

    for name in _TRACK4_TEMPLATES:
        inst_path = bench_root / "configs/sdk" / name.replace(".template.json", ".json")
        assert inst_path.is_file()
        plan, _ = sdk_benchmark.load_plan(inst_path)
        assert plan["schema_version"] == "sdk.experiment.v2"
    for tier in ("1k", "10k", "50k", "100k"):
        t4_tier = bench_root / "configs/sdk" / f"track4-scale-latency-{tier}.json"
        assert t4_tier.is_file()
        t4_plan, _ = sdk_benchmark.load_plan(t4_tier)
        assert t4_plan["fixtures"]["manifest"]["path"].endswith(f"scale-{tier}.json")
        assert [c["scale_tier"] for c in t4_plan["cases"]] == [f"tier-{tier}"]


def test_portable_templates_have_no_host_paths_and_validate():
    for name in _TRACK1_TEMPLATES:
        path = _ROOT / "experiments/configs/competitive" / name
        raw = path.read_text(encoding="utf-8")
        assert "/mnt/data/" not in raw
        assert "/home/" not in raw
        data = json.loads(raw)
        assert data["schema_version"] == "competitive.experiment.v3"
        competitive_runner.load_plan(path)

    for name in _TRACK4_TEMPLATES:
        path = _ROOT / "experiments/configs/sdk" / name
        raw = path.read_text(encoding="utf-8")
        assert "/mnt/data/" not in raw
        assert "/home/" not in raw
        data = json.loads(raw)
        assert data["schema_version"] == "sdk.experiment.v2"
        sdk_benchmark.load_plan(path)
