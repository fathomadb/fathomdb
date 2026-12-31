"""Slice 50 (0.8.40) real-DB Python SDK parity tests for VectorRetentionMode,
CompactReport.vector_chunks_compacted, and ActivateStagedSourceActuationV1."""

from __future__ import annotations

import hashlib
import sqlite3
import struct
from pathlib import Path
from typing import Any, cast

import pytest

from fathomdb import (
    ActivateStagedSourceActuationV1,
    ActuationBatchV1,
    Engine,
    EngineConfig,
    ProjectionSpec,
    ReadView,
    read,
)
from fathomdb.errors import ActuationError, InvalidArgumentError


def _sha256_hex(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def test_vector_retention_open_reopen_mismatch_and_invalid_values(tmp_path: Path) -> None:
    default_db = tmp_path / "default_retention.sqlite"
    with Engine.open(str(default_db)) as eng:
        assert eng.vector_retention() == "all_revisions"

    with Engine.open(str(default_db)) as eng:
        assert eng.vector_retention() == "all_revisions"

    with pytest.raises(InvalidArgumentError):
        Engine.open(str(default_db), vector_retention="active_only")

    active_db = tmp_path / "active_only.sqlite"
    with Engine.open(str(active_db), config=EngineConfig(vector_retention="active_only")) as eng:
        assert eng.vector_retention() == "active_only"
        assert eng.config.vector_retention == "active_only"

    # Omitted on reopen (rw and ro) honors persisted active_only.
    with Engine.open(str(active_db)) as eng:
        assert eng.vector_retention() == "active_only"

    with Engine.open_readonly(str(active_db)) as ro:
        assert ro.is_readonly is True
        assert ro.vector_retention() == "active_only"

    # Explicit matching active_only succeeds; explicit mismatched all_revisions fails closed.
    with Engine.open(str(active_db), vector_retention="active_only") as eng:
        assert eng.vector_retention() == "active_only"

    with pytest.raises(InvalidArgumentError):
        Engine.open(str(active_db), vector_retention="all_revisions")

    # Invalid strings / types raise ValueError before touching disk.
    bad_db = tmp_path / "never_created.sqlite"
    for bad in ("ACTIVE_ONLY", "none", 123):
        with pytest.raises(ValueError):
            Engine.open(str(bad_db), vector_retention=cast(Any, bad))
    assert not bad_db.exists()


def test_compact_reports_vector_chunks_compacted(tmp_path: Path) -> None:
    db = tmp_path / "compact_chunks.sqlite"
    with Engine.open(str(db), vector_retention="active_only") as eng:
        clean = eng.compact(64)
        assert clean.vector_chunks_compacted == 0

    # Insert one valid 4-slot chunk with 1 live / 3 dead (75% dead >= 25%) using persisted profile.
    conn = sqlite3.connect(db)
    try:
        dim = conn.execute(
            "SELECT dimension FROM _fathomdb_embedder_profiles WHERE profile = 'default'"
        ).fetchone()[0]
        bin_bytes = (dim + 7) // 8
        row_count = 4
        rowids = struct.pack("<4q", 101, 102, 103, 104)
        bin_blob = bytes([0xAA]) * (row_count * bin_bytes)
        active_mask = bytes([0x01])
        lifecycle_blob = bytes([0] * row_count)
        valid_from_blob = struct.pack("<4q", 0, 0, 0, 0)
        valid_until_blob = struct.pack("<4q", (1 << 63) - 1, (1 << 63) - 1, (1 << 63) - 1, (1 << 63) - 1)
        created_at_blob = struct.pack("<4q", 10, 20, 30, 40)
        statuses_blob = bytes(row_count * 2)
        cur = conn.execute(
            """INSERT INTO _fathomdb_vector_chunks(
                scope, kind, source_type, row_count, live_count, active_head_count,
                min_valid_from, max_valid_until, min_created_at, max_created_at,
                rowids_blob, bin_blob, active_mask,
                lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                statuses_blob, quant_factors_blob
            ) VALUES ('', 'note', 'node', 4, 1, 1, 0, ?, 10, 40, ?, ?, ?, ?, ?, ?, ?, ?, NULL)""",
            (
                (1 << 63) - 1,
                rowids,
                bin_blob,
                active_mask,
                lifecycle_blob,
                valid_from_blob,
                valid_until_blob,
                created_at_blob,
                statuses_blob,
            ),
        )
        chunk_id = cur.lastrowid
        conn.execute(
            "INSERT INTO _fathomdb_vector_row_loc(rowid, chunk_id, slot, created_at, status) VALUES (101, ?, 0, 10, '')",
            (chunk_id,),
        )
        conn.commit()
    finally:
        conn.close()

    with Engine.open(str(db)) as eng:
        assert eng.vector_retention() == "active_only"
        rep = eng.compact(64)
        assert rep.vector_chunks_compacted == 1
        rep2 = eng.compact(64)
        assert rep2.vector_chunks_compacted == 0


def test_activate_staged_source_cutover_and_validation(tmp_path: Path) -> None:
    db = tmp_path / "staged_cutover.sqlite"
    with Engine.open(str(db)) as eng:
        # Enrol `chunk` kind for vector indexing so unembedded Pending chunk triggers
        # require_embedded=True refusal when opened without an embedder.
        eng.configure_projections(
            [
                ProjectionSpec(
                    name="chunk_vec",
                    roles=frozenset({"searchable"}),
                    vector=True,
                    vector_kinds=["chunk"],
                    entity_class="node",
                )
            ]
        )
        v1_parent_body = "py parent v1 alpha overview"
        v2_parent_body = "py parent v2 beta replacement"
        eng.write(
            [
                {
                    "kind": "document",
                    "body": v1_parent_body,
                    "source_id": "src:v1",
                    "logical_id": "doc:v1",
                    "state": "active",
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "rev:doc:v1",
                        "source_version_id": "ver:v1",
                    },
                },
                {
                    "kind": "chunk",
                    "body": "py chunk v1 alpha detail",
                    "source_id": "src:v1",
                    "logical_id": "chunk:v1:0",
                    "state": "active",
                    "provenance": {
                        "schema_version": 1,
                        "role": "derived",
                        "artifact_revision_id": "rev:chunk:v1:0",
                        "source_version_id": "ver:v1",
                        "source_revision_id": "rev:doc:v1",
                        "source_locator": {"kind": "whole_body"},
                        "canonical_source_hash": {
                            "algorithm": "sha256",
                            "digest_hex": _sha256_hex(v1_parent_body),
                        },
                    },
                },
            ]
        )
        eng.register_source_dependency(
            {
                "schema_version": 1,
                "dependency_id": "dep:v1:0",
                "source_revision_id": "rev:doc:v1",
                "derived_revision_id": "rev:chunk:v1:0",
            }
        )

        # Stage v2 Pending parent + Pending derived chunk (unembedded because embedder is None).
        eng.write(
            [
                {
                    "kind": "document",
                    "body": v2_parent_body,
                    "source_id": "src:v2",
                    "logical_id": "doc:v2",
                    "state": "pending",
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "rev:doc:v2",
                        "source_version_id": "ver:v2",
                    },
                },
                {
                    "kind": "chunk",
                    "body": "py chunk v2 beta detail",
                    "source_id": "src:v2",
                    "logical_id": "chunk:v2:0",
                    "state": "pending",
                    "provenance": {
                        "schema_version": 1,
                        "role": "derived",
                        "artifact_revision_id": "rev:chunk:v2:0",
                        "source_version_id": "ver:v2",
                        "source_revision_id": "rev:doc:v2",
                        "source_locator": {"kind": "whole_body"},
                        "canonical_source_hash": {
                            "algorithm": "sha256",
                            "digest_hex": _sha256_hex(v2_parent_body),
                        },
                    },
                },
            ]
        )
        eng.register_source_dependency(
            {
                "schema_version": 1,
                "dependency_id": "dep:v2:0",
                "source_revision_id": "rev:doc:v2",
                "derived_revision_id": "rev:chunk:v2:0",
            }
        )

        # 1. Input validation errors map to ActuationError with exact reason/field_path.
        with pytest.raises(ActuationError) as exc_null:
            eng.actuate(
                cast(
                    ActuationBatchV1,
                    {
                        "schema_version": 1,
                        "operation_id": "py-act-err-null",
                        "operations": [
                            {
                                "type": "activate_staged_source",
                                "staged_logical_id": "doc:v2",
                                "expected_staged_revision_id": "rev:doc:v2",
                                "require_embedded": None,
                            }
                        ],
                    },
                )
            )
        assert exc_null.value.reason == "field_type_invalid"
        assert exc_null.value.field_path == "/operations/0/requireEmbedded"

        with pytest.raises(ActuationError) as exc_int:
            eng.actuate(
                cast(
                    ActuationBatchV1,
                    {
                        "schema_version": 1,
                        "operation_id": "py-act-err-int",
                        "operations": [
                            {
                                "type": "activate_staged_source",
                                "staged_logical_id": "doc:v2",
                                "expected_staged_revision_id": "rev:doc:v2",
                                "require_embedded": 1,
                            }
                        ],
                    },
                )
            )
        assert exc_int.value.reason == "field_type_invalid"
        assert exc_int.value.field_path == "/operations/0/requireEmbedded"

        with pytest.raises(ActuationError) as exc_pair:
            eng.actuate(
                cast(
                    ActuationBatchV1,
                    {
                        "schema_version": 1,
                        "operation_id": "py-act-err-pair",
                        "operations": [
                            {
                                "type": "activate_staged_source",
                                "staged_logical_id": "doc:v2",
                                "expected_staged_revision_id": "rev:doc:v2",
                                "supersede_logical_id": "doc:v1",
                            }
                        ],
                    },
                )
            )
        assert exc_pair.value.reason == "field_missing"
        assert exc_pair.value.field_path == "/operations/0/expectedSupersededRevisionId"

        with pytest.raises(ActuationError) as exc_unk:
            eng.actuate(
                cast(
                    ActuationBatchV1,
                    {
                        "schema_version": 1,
                        "operation_id": "py-act-err-unk",
                        "operations": [
                            {
                                "type": "activate_staged_source",
                                "staged_logical_id": "doc:v2",
                                "expected_staged_revision_id": "rev:doc:v2",
                                "unknown_knob": True,
                            }
                        ],
                    },
                )
            )
        assert exc_unk.value.reason == "unknown_field"
        assert exc_unk.value.field_path == "/operations/0/unknownKnob"

        # 2. Default require_embedded=True refuses unembedded vector-enrolled staged chunk.
        refused_op: ActivateStagedSourceActuationV1 = {
            "type": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:doc:v2",
            "supersede_logical_id": "doc:v1",
            "expected_superseded_revision_id": "rev:doc:v1",
        }
        refused = eng.actuate(
            {
                "schema_version": 1,
                "operation_id": "py-cutover-refused-unembedded",
                "operations": [refused_op],
            }
        )
        assert refused.outcome == "refused"
        assert refused.refused_operation_index == 0
        assert refused.refused_field_path == "/operations/0/requireEmbedded"
        assert "lifecycle_refused" in refused.reason_codes

        # 3. require_embedded=False commits atomic cutover & supersedes doc:v1.
        relaxed_op: ActivateStagedSourceActuationV1 = {
            "type": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:doc:v2",
            "supersede_logical_id": "doc:v1",
            "expected_superseded_revision_id": "rev:doc:v1",
            "reason": "py-sdk-cutover",
            "require_embedded": False,
        }
        committed = eng.actuate(
            {
                "schema_version": 1,
                "operation_id": "py-cutover-relaxed",
                "operations": [relaxed_op],
            }
        )
        assert committed.outcome in ("committed", "committed_closure_pending")
        assert committed.affected_revision_ids == ("rev:doc:v2", "rev:doc:v1")
        assert read.get(eng, "doc:v2") is not None
        assert read.get(eng, "chunk:v2:0") is not None
        assert read.get(eng, "doc:v1") is None
        assert read.get(eng, "doc:v1", view=ReadView(include_superseded=True)) is not None
