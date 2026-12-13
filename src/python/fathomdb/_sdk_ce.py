"""Private CE controls and receipt codec shared by search entry points."""

from __future__ import annotations

import json
from dataclasses import asdict
from typing import Any

from fathomdb.errors import InvalidArgumentError
from fathomdb.types import CeHitObservation, CeObservations, CePoolSummary, CeWindowOptions, CeWinnerSpan


def validate_ce_options(observations: bool, windows: CeWindowOptions | None, depth: int) -> str | None:
    """Validate closed bounded controls and encode the private native bridge.

    Raise TypeError for wrong Python types and InvalidArgumentError for bounds
    or nonpositive depth. None preserves the ordinary head-only path.
    """
    if not isinstance(observations, bool):
        raise TypeError("ce_observations must be a bool")
    if windows is None:
        return None
    if not isinstance(windows, CeWindowOptions):
        raise TypeError("ce_windows must be a CeWindowOptions or None")
    for name, value, upper in (("max_windows", windows.max_windows, 4), ("max_total_pairs", windows.max_total_pairs, 160)):
        if isinstance(value, bool) or not isinstance(value, int):
            raise TypeError(f"{name} must be an integer")
        if value < 1 or value > upper:
            raise InvalidArgumentError(f"{name} must be in 1..={upper}")
    if depth < 1:
        raise InvalidArgumentError("ce_windows requires positive rerank_depth")
    return json.dumps(asdict(windows), separators=(",", ":"))


def map_native_ce_observations(result: Any) -> CeObservations | None:
    """Map the engine-produced receipt to public immutable typed carriers."""
    encoded = getattr(result, "ce_observations_json", None)
    if encoded is None:
        return None
    raw = json.loads(encoded)
    hits = []
    for hit in raw.pop("per_hit"):
        span = hit.pop("winner_span")
        hits.append(CeHitObservation(**hit, winner_span=None if span is None else CeWinnerSpan(**span)))
    return CeObservations(**{**raw, "pools": [CePoolSummary(**pool) for pool in raw["pools"]]}, per_hit=hits)
