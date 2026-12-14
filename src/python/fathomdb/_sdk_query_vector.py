"""Private precomputed query-vector validation and JSON transport encoding."""

from __future__ import annotations

import json
import math
import struct
from collections.abc import Sequence

from fathomdb.errors import InvalidArgumentError
from fathomdb.types import QueryVectorInput

_DEFAULT_PROFILE = "default"
_SUPPORTED_REPRESENTATION = "uncentered_normalized_f32"
_DEFAULT_DIMENSION = 384
_MAX_METADATA_BYTES = 4096
_L2_NORM_TOLERANCE = 1e-4


def _validate_metadata_string(field: str, value: object) -> str:
    if not isinstance(value, str):
        raise InvalidArgumentError(f"{field} must be a str")
    try:
        encoded = value.encode("utf-8")
    except UnicodeEncodeError as error:
        raise InvalidArgumentError(f"{field} must be valid UTF-8") from error
    if not encoded or len(encoded) > _MAX_METADATA_BYTES or "\x00" in value or "\x1e" in value:
        raise InvalidArgumentError(
            f"{field} must be nonempty, at most {_MAX_METADATA_BYTES} UTF-8 bytes, without NUL or RS"
        )
    return value


def validate_query_vector(value: QueryVectorInput | None) -> str | None:
    """Validate a caller-supplied precomputed query vector and encode closed JSON.

    Never silently renormalizes or subtracts ``mean_vec``. Rejects non-``QueryVectorInput``
    values, unknown subclass attributes, booleans, non-sequence ``values``,
    ``NaN``/``±Inf``, ``float -> f32`` overflow, zero norm, norm drift beyond
    ``1.0 ± 1e-4`` (computed in ``float64``), and unsupported profile,
    representation, or dimension.
    """
    if value is None:
        return None
    if not isinstance(value, QueryVectorInput):
        raise InvalidArgumentError("query_vector must be QueryVectorInput or None")
    if getattr(value, "__dict__", None):
        raise InvalidArgumentError("query_vector must not contain unknown fields")

    profile = _validate_metadata_string("query_vector.profile", value.profile)
    embedder_name = _validate_metadata_string("query_vector.embedder_name", value.embedder_name)
    embedder_revision = _validate_metadata_string(
        "query_vector.embedder_revision", value.embedder_revision
    )

    if profile != _DEFAULT_PROFILE:
        raise InvalidArgumentError(
            f"query_vector.profile must be {_DEFAULT_PROFILE!r}, got {profile!r}"
        )

    representation = value.representation
    if not isinstance(representation, str) or representation != _SUPPORTED_REPRESENTATION:
        raise InvalidArgumentError(
            f"query_vector.representation must be {_SUPPORTED_REPRESENTATION!r}, "
            f"got {representation!r}"
        )

    dimension = value.dimension
    if isinstance(dimension, bool) or not isinstance(dimension, int):
        raise InvalidArgumentError("query_vector.dimension must be an integer")
    if dimension != _DEFAULT_DIMENSION:
        raise InvalidArgumentError(
            f"query_vector.dimension must be {_DEFAULT_DIMENSION}, got {dimension}"
        )

    raw_values = value.values
    if isinstance(raw_values, (str, bytes, bytearray, memoryview)) or not isinstance(
        raw_values, Sequence
    ):
        raise InvalidArgumentError("query_vector.values must be a sequence of finite floats")
    if len(raw_values) != _DEFAULT_DIMENSION:
        raise InvalidArgumentError(
            f"query_vector.values length {len(raw_values)} does not match dimension {dimension}"
        )

    canonical: list[float] = []
    sum_sq = 0.0
    for idx, item in enumerate(raw_values):
        if isinstance(item, bool) or not isinstance(item, (int, float)):
            raise InvalidArgumentError(f"query_vector.values[{idx}] must be a finite float")
        try:
            as_f64 = float(item)
        except OverflowError as error:
            raise InvalidArgumentError(f"query_vector.values[{idx}] overflows f32") from error
        if not math.isfinite(as_f64):
            raise InvalidArgumentError(f"query_vector.values[{idx}] must be finite")
        try:
            packed = struct.pack("<f", as_f64)
        except OverflowError as error:
            raise InvalidArgumentError(f"query_vector.values[{idx}] overflows f32") from error
        as_f32 = struct.unpack("<f", packed)[0]
        if not math.isfinite(as_f32):
            raise InvalidArgumentError(f"query_vector.values[{idx}] overflows f32")
        # Canonicalize -0.0 -> +0.0 without altering any other bit pattern.
        c = 0.0 if as_f32 == 0.0 else as_f32
        sum_sq += c * c
        canonical.append(c)

    norm = math.sqrt(sum_sq)
    if norm == 0.0 or not math.isfinite(norm):
        raise InvalidArgumentError("query_vector.values must have positive finite L2 norm")
    if abs(norm - 1.0) > _L2_NORM_TOLERANCE:
        raise InvalidArgumentError(
            f"query_vector.values L2 norm {norm:.8f} is outside 1.0 ± {_L2_NORM_TOLERANCE}"
        )

    return json.dumps(
        {
            "profile": profile,
            "embedder_name": embedder_name,
            "embedder_revision": embedder_revision,
            "dimension": dimension,
            "representation": representation,
            "values": canonical,
        },
        ensure_ascii=False,
        allow_nan=False,
        separators=(",", ":"),
    )
