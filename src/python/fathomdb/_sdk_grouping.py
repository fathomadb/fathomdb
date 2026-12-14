"""Private bounded grouping validation and redacted receipt mapping."""

from __future__ import annotations

import json
from typing import Any

from fathomdb.errors import InvalidArgumentError
from fathomdb.types import CollapseOptions, GroupingDiagnostics, GroupingSourceDiagnostics, GroupingStageDiagnostics


def validate_collapse(value: CollapseOptions | None) -> str | None:
    """Encode closed controls; reject invalid types, names and quotas before native work."""
    if value is None:
        return None
    if not isinstance(value, CollapseOptions):
        raise TypeError("collapse must be CollapseOptions or None")
    name = value.collapse_by
    if not isinstance(name, str):
        raise TypeError("collapse_by must be a string")
    try:
        encoded = name.encode("utf-8")
    except UnicodeEncodeError as error:
        raise InvalidArgumentError("collapse_by must be valid UTF-8") from error
    if not encoded or len(encoded) > 4096 or "\x00" in name or "\x1e" in name:
        raise InvalidArgumentError("collapse_by must be nonempty, at most 4096 UTF-8 bytes, without NUL or RS")
    quota = value.max_per_group
    if isinstance(quota, bool) or not isinstance(quota, int):
        raise TypeError("max_per_group must be an integer")
    if not 1 <= quota <= 100:
        raise InvalidArgumentError("max_per_group must be in 1..=100")
    return json.dumps({"collapse_by": name, "max_per_group": quota}, ensure_ascii=False, separators=(",", ":"))


def map_native_grouping(result: Any) -> GroupingDiagnostics | None:
    """Map the engine's redacted fields without introducing physical witness state."""
    encoded = getattr(result, "grouping_json", None)
    if encoded is None:
        return None
    raw = json.loads(encoded)
    sources = [GroupingSourceDiagnostics(**source) for source in raw.pop("sources")]
    stages = [GroupingStageDiagnostics(**stage) for stage in raw.pop("stages")]
    return GroupingDiagnostics(**raw, sources=sources, stages=stages)
