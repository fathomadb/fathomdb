import hashlib
import sqlite3
import tempfile
import time
from pathlib import Path
from fathomdb import Engine


def seed(e, key):
    canonical = {
        "kind": "doc",
        "logical_id": "s-" + key,
        "body": key,
        "source_id": key,
        "provenance": {
            "schema_version": 1,
            "role": "canonical",
            "artifact_revision_id": "s-" + key,
            "source_version_id": "v-" + key,
        },
    }
    derived = {
        "kind": "fact",
        "logical_id": "d-" + key,
        "body": "derived " + key,
        "source_id": key,
        "provenance": {
            "schema_version": 1,
            "role": "derived",
            "artifact_revision_id": "d-" + key,
            "source_version_id": "v-" + key,
            "source_revision_id": "s-" + key,
            "source_locator": {"kind": "whole_body"},
            "canonical_source_hash": {
                "algorithm": "sha256",
                "digest_hex": hashlib.sha256(key.encode()).hexdigest(),
            },
        },
    }
    e.write([canonical, derived])
    return e.register_source_dependency(
        {
            "schema_version": 1,
            "dependency_id": "dep-" + key,
            "source_revision_id": "s-" + key,
            "derived_revision_id": "d-" + key,
        }
    )


def measure_unrelated_closures():
    for n in [1, 32, 256]:
        with tempfile.TemporaryDirectory() as temp:
            db = Path(temp) / "f.db"
            e = Engine.open(str(db), use_default_embedder=False)
            ids = []
            for i in range(n):
                key = f"unrelated-{i}"
                dep = seed(e, key)
                receipt = e.actuate(
                    {
                        "schema_version": 1,
                        "operation_id": "op-" + key,
                        "operations": [
                            {
                                "type": "transition_lifecycle",
                                "logical_id": "s-" + key,
                                "expected_current_revision_id": "s-" + key,
                                "to_state": "deleted",
                            }
                        ],
                    }
                )
                assert (
                    receipt.outcome == "committed_closure_pending"
                    and len(receipt.closure_operation_ids) == 1
                )
                oid = receipt.closure_operation_ids[0]
                status = e.read_dependency_closure(
                    {"schema_version": 1, "closure_operation_id": oid}
                )
                assert (
                    status.phase == "complete"
                    and status.admitted_dependency_generation
                    == dep.registered_dependency_generation
                )
                ids.append((oid, status))
            target_keys = ["target-a", "target-b"]
            for key in [*target_keys, "live-control"]:
                seed(e, key)
            t = time.monotonic()
            erased = e.erase_sources(target_keys)
            dt = time.monotonic() - t
            assert erased.nodes_excised == 4 and erased.source_ref.startswith(
                "batch:2:"
            )
            e.close()
            with sqlite3.connect(db) as conn:
                target_ids = conn.execute(
                    "SELECT closure_operation_id FROM _fathomdb_dependency_closures WHERE cause='source_erased' AND phase='complete'"
                ).fetchall()
                assert len(target_ids) == 2
                survivors = set(
                    r[0] for r in conn.execute("SELECT logical_id FROM canonical_nodes")
                )
                assert survivors == {
                    prefix + key
                    for prefix in ["s-", "d-"]
                    for key in [*(f"unrelated-{i}" for i in range(n)), "live-control"]
                }
                deps = set(
                    r[0]
                    for r in conn.execute(
                        "SELECT dependency_id FROM _fathomdb_source_dependencies"
                    )
                )
                assert deps == {
                    "dep-live-control",
                    *(f"dep-unrelated-{i}" for i in range(n)),
                }
            e = Engine.open(str(db), use_default_embedder=False)
            for oid, before in ids:
                assert (
                    e.read_dependency_closure(
                        {"schema_version": 1, "closure_operation_id": oid}
                    )
                    == before
                )
            for (oid,) in target_ids:
                status = e.read_dependency_closure(
                    {"schema_version": 1, "closure_operation_id": oid}
                )
                assert (
                    status.phase == "complete"
                    and status.admitted_dependency_generation == str(n + 3)
                )
                proof = status.proof
                assert all(
                    getattr(proof, f) == "0"
                    for f in [
                        "remaining_dependency_rows",
                        "remaining_canonical_rows",
                        "remaining_projection_rows",
                        "remaining_receipt_reference_rows",
                        "post_admission_registrations",
                    ]
                )
            e.close()
            print(
                f"PASS unrelated={n} generation={n + 3} erased=4 surviving_nodes={len(survivors)} surviving_dependencies={len(deps)} unrelated_statuses_unchanged={len(ids)} completed_zero_proofs=2 erase_seconds={dt:.6f}",
                flush=True,
            )


def check_changed_generation():
    for parity in (0, 1):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "f.db"
            e = Engine.open(str(db), use_default_embedder=False)
            for key in ("target-a", "target-b", "live-control"):
                seed(e, key)
            with sqlite3.connect(db) as conn:
                conn.execute(
                    f"""CREATE TRIGGER earlier_generation AFTER INSERT ON _fathomdb_dependency_closures WHEN NEW.cause='source_erased' AND NEW.closure_sequence % 2={parity} BEGIN UPDATE _fathomdb_dependency_closures SET admitted_dependency_generation=2 WHERE closure_operation_id=NEW.closure_operation_id; END"""
                )
            try:
                e.erase_sources(["target-a", "target-b"])
            except Exception as error:
                assert (
                    getattr(error, "category", None) == "storage"
                    or "storage" in str(error).lower()
                ), repr(error)
            else:
                raise AssertionError(
                    "completed closure despite newer live registered dependency"
                )
            e.close()
            with sqlite3.connect(db) as conn:
                assert conn.execute(
                    "select count(*) from canonical_nodes"
                ).fetchone() == (6,)
                assert conn.execute(
                    "select count(*) from _fathomdb_source_dependencies"
                ).fetchone() == (3,)
                assert conn.execute(
                    "select count(*) from _fathomdb_dependency_closures"
                ).fetchone() == (0,)
                conn.execute("DROP TRIGGER earlier_generation")
            e = Engine.open(str(db), use_default_embedder=False)
            assert e.erase_sources(["target-a", "target-b"]).nodes_excised == 4
            e.close()
            print(
                f"PASS changed_generation_parity={parity} expected=2+3 newest_live_registration=3 storage_refusal=true rolled_back=6nodes/3deps/0closures retry_erased=4"
            )


if __name__ == "__main__":
    measure_unrelated_closures()
    check_changed_generation()
