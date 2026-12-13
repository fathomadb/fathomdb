"""Opt-in CE receipts and bounded controls across real ordinary/frozen/evidence reads."""

from __future__ import annotations

import pytest

from fathomdb import (
    CeWindowOptions,
    Engine,
    EvidenceSearchRequestV1,
    ReadContextV1,
)
from fathomdb.errors import InvalidArgumentError


def test_ce_observations_disabled_scores_are_not_fabricated(db_path: str) -> None:
    engine = Engine.open(db_path)
    engine.write([{"kind": "doc", "body": "ceparityneedle", "source_id": "ce-test", "provenance": {"schema_version": 1, "role": "canonical", "artifact_revision_id": "ce-r1", "source_version_id": "ce-v1"}}])
    plain = engine.search("ceparityneedle")
    assert plain.ce_observations is None
    observed = engine.search("ceparityneedle", ce_observations=True)
    receipt = observed.ce_observations
    assert receipt is not None
    assert receipt.policy_id == "head_v1"
    assert receipt.rerank_enabled is False
    assert len(receipt.per_hit) == len(observed.results) == 1
    assert receipt.per_hit[0].status == "disabled"
    assert receipt.per_hit[0].raw_logit is None
    assert receipt.per_hit[0].ce_score is None
    assert receipt.unique_pairs_attempted == receipt.scorer_batch_calls == 0
    frozen = engine.freeze_read_context(ReadContextV1())
    frozen_result = engine.search_frozen("ceparityneedle", frozen, ce_observations=True)
    assert frozen_result.ce_observations == receipt
    evidence = engine.search_with_evidence(
        EvidenceSearchRequestV1("ceparityneedle", frozen, ce_observations=True)
    )
    assert evidence.search_result.ce_observations == receipt
    engine.close()


@pytest.mark.parametrize("windows", [CeWindowOptions(0, 1), CeWindowOptions(5, 160), CeWindowOptions(2, 0), CeWindowOptions(2, 161)])
def test_ce_window_bounds_refuse_before_inference(db_path: str, windows: CeWindowOptions) -> None:
    engine = Engine.open(db_path)
    with pytest.raises(InvalidArgumentError):
        engine.search("ceparityneedle", rerank_depth=1, ce_windows=windows)
    engine.close()


def test_ce_windows_require_explicit_positive_rerank_depth(db_path: str) -> None:
    engine = Engine.open(db_path)
    with pytest.raises(InvalidArgumentError):
        engine.search("ceparityneedle", ce_windows=CeWindowOptions(2, 160))
    with pytest.raises(TypeError):
        engine.search("ceparityneedle", ce_observations=1)  # type: ignore[arg-type]
    engine.close()


def test_ce_short_fit_winner_is_exact_original_body_on_all_routes(db_path: str) -> None:
    engine = Engine.open(db_path)
    if not engine.open_report().rerank_available:
        engine.close()
        pytest.skip("requires cached pinned CE; this test must not download a model")
    body = "ceparityneedle café 中 🦀"
    engine.write([{"kind": "doc", "body": body, "source_id": "ce-test", "provenance": {"schema_version": 1, "role": "canonical", "artifact_revision_id": "ce-r1", "source_version_id": "ce-v1"}}])
    options = CeWindowOptions(2, 2)
    current = engine.search("ceparityneedle", rerank_depth=1, ce_windows=options)
    context = engine.freeze_read_context(ReadContextV1())
    frozen = engine.search_frozen("ceparityneedle", context, rerank_depth=1, ce_windows=options)
    evidence = engine.search_with_evidence(
        EvidenceSearchRequestV1("ceparityneedle", context, rerank_depth=1, pool_n=1, ce_windows=options)
    )
    for result in [current, frozen, evidence.search_result]:
        receipt = result.ce_observations
        assert receipt is not None
        assert receipt.policy_id == "uniform_original_utf8_v1"
        assert receipt.unique_pairs_attempted == receipt.reserved_pairs == 1
        assert receipt.per_hit[0].status == "measured"
        winner = receipt.per_hit[0].winner_span
        assert winner is not None
        assert (winner.start_byte, winner.end_byte) == (0, len(body.encode("utf-8")))
        assert body.encode("utf-8")[winner.start_byte:winner.end_byte].decode("utf-8") == body
        assert receipt.complete
    engine.close()
