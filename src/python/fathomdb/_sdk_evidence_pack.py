"""Exact-source SDK rendering over the shared pure Rust kernel.

Inputs are caller-supplied resolved data, not newly authenticated authority.
Resolve under the desired frozen context before packing; later erasure cannot
be detected by a stateless helper. Existing context-pack semantics are separate.
"""

from __future__ import annotations

import json
import math
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from typing import Any, Literal

from fathomdb import _fathomdb as _native
from fathomdb.errors import InvalidArgumentError
from fathomdb.types import (
    CeHitObservation,
    CeWinnerSpan,
    EvidenceProjectionOriginV1,
    IdSpace,
    EvidenceSidecarEntryV1,
    ResolvedEvidenceV1,
    SearchHit,
    SourceLocator,
)


@dataclass(frozen=True)
class EvidencePackInput:
    """Previously resolved data, opaque ref, and optional contained source-byte selection."""

    evidence_ref: str
    resolved: ResolvedEvidenceV1
    selection: SourceLocator | None = None


@dataclass(frozen=True)
class EvidencePackOptions:
    """Required entire-rendered UTF-8 budget, including labels and separators (1..65536)."""

    budget_bytes: int


@dataclass(frozen=True)
class EvidencePackEntry:
    """One positional outcome; emitted ranges are half-open UTF-8 bytes.

    Omitted entries contain only status/index; optional emitted fields are None.
    Labels and copied identity fields are presentation metadata, not authority.
    """

    status: Literal["emitted", "budget_exceeded", "empty_span"]
    input_index: int
    label: str | None = None
    evidence_ref: str | None = None
    artifact_revision_id: str | None = None
    source_id: str | None = None
    source_version_id: str | None = None
    source_revision_id: str | None = None
    canonical_source_hash: str | None = None
    source_start_byte: int | None = None
    source_end_byte: int | None = None
    rendered_start_byte: int | None = None
    rendered_end_byte: int | None = None


@dataclass(frozen=True)
class EvidencePack:
    """Exact rendered text/byte count and an input-order map, preserving duplicate arity."""

    text: str
    bytes_used: int
    entries: tuple[EvidencePackEntry, ...]


@dataclass(frozen=True)
class CeEvidenceMapping:
    """Exact structural mapping or an explicit reason without a substituted span.

    Reasons: winner_unavailable, identity_mismatch, body_hash_mismatch,
    body_mismatch, invalid_winner_span. Output coordinates are integers; existing
    SourceLocator inputs require explicit canonical decimal-string conversion.
    This value does not authenticate caller-created data or detect revocation.
    """

    status: Literal["mapped", "unmappable"]
    source_start_byte: int | None = None
    source_end_byte: int | None = None
    reason: str | None = None


def _count(value: Any, field: str, upper: int) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= upper:
        raise InvalidArgumentError(f"{field} must be an integer in 0..{upper}")
    return value


class _Admission:
    def __init__(self) -> None:
        self.bodies = 0
        self.text = 0
        self.identity = 0

    def add(self, value: Any, category: str) -> str:
        cap = 256 * 1024 if category == "identity" else 8 * 1024 * 1024
        total = getattr(self, category)
        if not isinstance(value, str) or len(value) > cap - total:
            raise InvalidArgumentError(f"evidence pack {category} admission")
        # Bound temporary UTF-8 copies to4096 scalars (at most16KiB), before wire copies.
        for start in range(0, len(value), 4096):
            try:
                size = len(value[start:start + 4096].encode("utf-8"))
            except UnicodeEncodeError as error:
                raise InvalidArgumentError("evidence pack requires valid Unicode scalars") from error
            total += size
            if total > cap:
                raise InvalidArgumentError(f"evidence pack {category} admission")
        setattr(self, category, total)
        return value


def _literal(value: Any, allowed: tuple[str, ...], field: str) -> str:
    if not isinstance(value, str) or len(value) > max(map(len, allowed)) or value not in allowed:
        raise InvalidArgumentError(f"invalid {field}")
    return value


def _score(value: Any) -> float | None:
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise InvalidArgumentError("CE observations must be finite f64 numbers or None")
    try:
        converted = float(value)
    except OverflowError as error:
        raise InvalidArgumentError("CE observation exceeds finite f64") from error
    if not math.isfinite(converted):
        raise InvalidArgumentError("CE observations must be finite f64 numbers or None")
    return converted


def _locator(value: SourceLocator | None) -> dict[str, Any] | None:
    if value is None:
        return None
    if not isinstance(value, dict) or value.get("kind") not in ("whole_body", "utf8_bytes"):
        raise InvalidArgumentError("invalid evidence pack locator")
    if value["kind"] == "whole_body":
        if set(value) != {"kind"}:
            raise InvalidArgumentError("unknown evidence pack locator field")
        return {"kind": "whole_body"}
    if set(value) != {"kind", "start_inclusive", "end_exclusive"}:
        raise InvalidArgumentError("invalid evidence pack locator fields")
    out: dict[str, Any] = {"kind": "utf8_bytes"}
    for name in ("start_inclusive", "end_exclusive"):
        coordinate = value.get(name)
        if not isinstance(coordinate, str) or len(coordinate) > 20 or not coordinate.isascii() or not coordinate.isdecimal() or (len(coordinate) > 1 and coordinate[0] == "0") or int(coordinate) > 2**64 - 1:
            raise InvalidArgumentError("locator coordinate must be a canonical decimal u64 string")
        out[name] = coordinate
    return out


def _resolved(value: ResolvedEvidenceV1, admission: _Admission) -> dict[str, Any]:
    if not isinstance(value, ResolvedEvidenceV1):
        raise InvalidArgumentError("resolved must be ResolvedEvidenceV1")
    if not isinstance(value.projection_origin, EvidenceProjectionOriginV1):
        raise InvalidArgumentError("invalid resolved projection_origin carrier")
    _literal(value.projection_origin.artifact_class, ("node", "edge"), "artifact_class")
    admission.add(value.canonical_source_body, "bodies")
    admission.add(value.evidence_text, "text")
    identities = {
        name: admission.add(getattr(value, name), "identity")
        for name in ("artifact_revision_id", "source_id", "source_version_id", "source_revision_id", "canonical_source_hash")
    }
    if value.logical_id is not None:
        admission.add(value.logical_id, "identity")
    return {
        **identities,
        "schema_version": _count(value.schema_version, "schema_version", 2**32 - 1),
        "logical_id": value.logical_id,
        "canonical_source_body": value.canonical_source_body,
        "evidence_text": value.evidence_text,
        "locator": _locator(value.locator),
        "artifact_class": admission.add(value.projection_origin.artifact_class, "identity"),
    }


def _encode(value: Any) -> str:
    try:
        encoded = json.dumps(value, ensure_ascii=True, allow_nan=False, separators=(",", ":"))
    except (ValueError, TypeError) as error:
        raise InvalidArgumentError("invalid evidence pack transport value") from error
    if len(encoded) > 128 * 1024 * 1024:
        raise InvalidArgumentError("evidence pack transport admission")
    return encoded


def pack_evidence(inputs: Iterable[EvidencePackInput], options: EvidencePackOptions) -> EvidencePack:
    """Render complete source selections or omit them within an exact total byte cap.

    Preserves order/duplicate arity and continues after an oversized span. No
    clipping, normalization, model or engine access. Raises InvalidArgumentError
    for malformed/inconsistent input or fixed arity/text/metadata admission.
    """
    if not isinstance(options, EvidencePackOptions):
        raise InvalidArgumentError("options must be EvidencePackOptions")
    budget = _count(options.budget_bytes, "budget_bytes", 65536)
    if budget == 0:
        raise InvalidArgumentError("budget_bytes must be positive")
    if isinstance(inputs, (str, bytes, bytearray, memoryview, Mapping)) or not isinstance(
        inputs, Iterable
    ):
        raise InvalidArgumentError("inputs must be an iterable of EvidencePackInput")
    admission = _Admission()
    items = []
    for index, item in enumerate(inputs):
        if index >= 50:
            raise InvalidArgumentError("at most 50 evidence pack inputs")
        if not isinstance(item, EvidencePackInput):
            raise InvalidArgumentError("inputs must contain EvidencePackInput")
        reference = admission.add(item.evidence_ref, "identity")
        if not 1 <= len(reference.encode("utf-8")) <= 2048:
            raise InvalidArgumentError("invalid evidence reference carrier")
        items.append({"evidence_ref": reference, "resolved": _resolved(item.resolved, admission), "selection": _locator(item.selection)})
    value = json.loads(_native._pack_evidence_json(_encode({"inputs": items, "options": {"budget_bytes": budget}})))
    entries = []
    for entry in value["entries"]:
        if entry["status"] == "emitted":
            entry["source_start_byte"] = int(entry["source_start_byte"])
            entry["source_end_byte"] = int(entry["source_end_byte"])
        entries.append(EvidencePackEntry(**entry))
    return EvidencePack(text=value["text"], bytes_used=value["bytes_used"], entries=tuple(entries))


def map_ce_winner_to_evidence(hit: SearchHit, observation: CeHitObservation, sidecar: EvidenceSidecarEntryV1, resolved: ResolvedEvidenceV1) -> CeEvidenceMapping:
    """Map only byte-identical measured CE evidence to canonical-source coordinates.

    Joins result index, public record ID and sidecar/resolved artifact revision.
    Returns explicit unmappable reasons; never substitutes a larger source span.
    Malformed or oversized structural values raise InvalidArgumentError. This
    pure adapter does not authenticate inputs or detect later erasure.
    """
    if not isinstance(hit, SearchHit) or not isinstance(observation, CeHitObservation) or not isinstance(sidecar, EvidenceSidecarEntryV1):
        raise InvalidArgumentError("invalid CE evidence mapping input types")
    admission = _Admission()
    source = _resolved(resolved, admission)
    prefixes = {"logical": "l:", "content": "h:", "passage": "p:"}
    if not isinstance(hit.id, IdSpace):
        raise InvalidArgumentError("invalid hit id carrier")
    _literal(hit.id.space, ("logical", "content", "passage"), "hit id space")
    _literal(observation.status, ("measured", "failed_fallback", "model_unavailable", "disabled", "out_of_pool"), "CE status")
    _literal(observation.entity_class, ("node", "edge", "ownerless_node_fts"), "CE entity_class")
    if observation.winner_span is not None and not isinstance(observation.winner_span, CeWinnerSpan):
        raise InvalidArgumentError("invalid CE winner carrier")
    if not isinstance(hit.id.value, str) or len(hit.id.value) > 256 * 1024:
        raise InvalidArgumentError("invalid hit identity")
    record_id = prefixes[hit.id.space] + hit.id.value
    admission.add(record_id, "identity")
    admission.add(hit.body, "text")
    observed: dict[str, Any] = {name: admission.add(getattr(observation, name), "identity") for name in ("record_id", "record_version", "entity_class")}
    for name in ("raw_logit", "ce_score"):
        observed[name] = _score(getattr(observation, name))
    observed["result_index"] = _count(observation.result_index, "result_index", 2**32 - 1)
    observed["status"] = observation.status
    winner = observation.winner_span
    observed["winner_span"] = None if winner is None else {
        "start_byte": _count(winner.start_byte, "winner.start_byte", 2**32 - 1),
        "end_byte": _count(winner.end_byte, "winner.end_byte", 2**32 - 1),
        "body_sha256": admission.add(winner.body_sha256, "identity"),
    }
    side = {
        "schema_version": _count(sidecar.schema_version, "sidecar.schema_version", 2**32 - 1),
        "result_index": _count(sidecar.result_index, "sidecar.result_index", 2**32 - 1),
        "artifact_revision_id": admission.add(sidecar.artifact_revision_id, "identity"),
        "evidence_ref": admission.add(sidecar.evidence_ref, "identity"),
    }
    value = json.loads(_native._map_ce_winner_to_evidence_json(_encode({"hit": {"record_id": record_id, "body": hit.body}, "observation": observed, "sidecar": side, "resolved": source})))
    if value["status"] == "mapped":
        value["source_start_byte"] = int(value["source_start_byte"])
        value["source_end_byte"] = int(value["source_end_byte"])
    return CeEvidenceMapping(**value)
