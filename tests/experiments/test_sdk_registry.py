"""A new shared SDK operation must receive an explicit benchmark disposition."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from experiments import sdk_registry


ROOT = Path(__file__).resolve().parents[2]


def test_registry_covers_each_live_governed_operation():
    parity = json.loads(
        (ROOT / "src/conformance/governed-operation-parity.json").read_text()
    )
    live = {
        operation["id"]
        for operation in parity["operations"]
        if operation["state"] == "live"
    }
    registry = sdk_registry.load_registry()
    assert len(live) == 66
    assert registry["engine.metrics_snapshot"]["disposition"] == "observe"
    assert registry["read.catalog"]["disposition"] == "observe"
    assert registry["engine.erase_sources"]["disposition"] == "excluded_with_reason"
    assert registry["engine.open_readonly"]["disposition"] == "excluded_with_reason"
    assert live <= set(registry)
    for operation_id in live:
        entry = registry[operation_id]
        assert entry["semantic_version"] == 1
        assert entry["disposition"] in {
            "measure",
            "setup",
            "observe",
            "excluded_with_reason",
        }
        assert set(entry["bindings"]) == {"python", "typescript", "rust"}
        assert (
            entry["reason"] if entry["disposition"] == "excluded_with_reason" else True
        )


def test_registry_rejects_new_operation_without_descriptor(tmp_path: Path):
    parity = json.loads(
        (ROOT / "src/conformance/governed-operation-parity.json").read_text()
    )
    new = dict(parity["operations"][0])
    new["id"] = "engine.future_feature"
    parity["operations"].append(new)
    path = tmp_path / "parity.json"
    path.write_text(json.dumps(parity))
    with pytest.raises(ValueError, match="registry.*drift"):
        sdk_registry.load_registry(path)


@pytest.mark.parametrize("operation_id", ("pack_evidence", "map_ce_winner_to_evidence"))
def test_pure_evidence_helpers_are_explicitly_not_database_measurements(operation_id: str):
    entry = sdk_registry.load_registry()[operation_id]
    assert entry["disposition"] == "excluded_with_reason"
    assert entry["reason"] == "pure client helper; not a database query benchmark"
    for field in ("input_schema", "supported_input_schemas", "timing_boundary", "normalizer", "readiness"):
        assert entry[field] is None
