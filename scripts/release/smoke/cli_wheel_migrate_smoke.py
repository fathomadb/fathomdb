#!/usr/bin/env python3
"""Packaged fathomdb-cli wheel golden-matrix smoke verifier (SM-AC-14).

Runs inside an isolated virtualenv with cargo/rustc stripped from PATH and
verifies end-to-end migration, doctor, export/import v2, verify-export,
restore, and future-schema refusal against the shipped golden fixtures.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def run_cli(cli: str, args: list[str], *, expect_code: int | None = 0) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        [cli, *args],
        text=True,
        capture_output=True,
        check=False,
    )
    if expect_code is not None and proc.returncode != expect_code:
        raise AssertionError(
            f"command {[cli, *args]} exited {proc.returncode}, expected {expect_code}\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )
    return proc


def run_cli_json(cli: str, args: list[str], *, expect_code: int | None = 0) -> tuple[int, dict]:
    proc = run_cli(cli, args, expect_code=expect_code)
    try:
        payload = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise AssertionError(
            f"invalid JSON from {[cli, *args]} (rc={proc.returncode}): {exc}\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        ) from exc
    if not isinstance(payload, dict):
        raise AssertionError(f"expected JSON object from {[cli, *args]}, got {type(payload)}")
    return proc.returncode, payload


def check_fixture_and_read_history(db: Path, expected_version: int) -> tuple[list[dict], set[int]]:
    conn = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)
    try:
        uv = conn.execute("PRAGMA user_version").fetchone()[0]
        assert uv == expected_version, f"{db.name}: expected user_version={expected_version}, got {uv}"
        nodes = conn.execute("SELECT count(*) FROM canonical_nodes").fetchone()[0]
        assert nodes > 0, f"{db.name}: precondition failed — canonical_nodes == 0"
        if expected_version >= 41:
            rowids = {row[0] for row in conn.execute("SELECT rowid FROM _fathomdb_vector_row_loc")}
            assert rowids, f"{db.name}: precondition failed — _fathomdb_vector_row_loc == 0"
        else:
            rowids = {row[0] for row in conn.execute("SELECT rowid FROM vector_default_rowids")}
            if expected_version >= 38:
                assert rowids, f"{db.name}: precondition failed — vector_default_rowids == 0"
        if expected_version < 40:
            return [], rowids
        conn.row_factory = sqlite3.Row
        return [
            dict(row)
            for row in conn.execute("SELECT * FROM _fathomdb_schema_migrations ORDER BY to_version")
        ], rowids
    finally:
        conn.close()


def check_path_a_vector_layout(db: Path, *, expected_rowids: set[int]) -> None:
    conn = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)
    try:
        uv = conn.execute("PRAGMA user_version").fetchone()[0]
        assert uv == 42, f"{db.name}: expected upgraded user_version=42, got {uv}"
        legacy_tables = [
            row[0]
            for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE name LIKE 'vector_default%'"
            ).fetchall()
        ]
        assert not legacy_tables, (
            f"{db.name}: upgraded Schema 42 DB still contains legacy vec0 tables: {legacy_tables}"
        )
        required_path_a = {
            "_fathomdb_vector_chunks",
            "_fathomdb_vector_chunk_sq8",
            "_fathomdb_vector_chunk_attrs",
            "_fathomdb_vector_row_loc",
            "_fathomdb_vector_f32",
        }
        present = {
            row[0]
            for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE '_fathomdb_vector_%'"
            ).fetchall()
        }
        missing = required_path_a - present
        assert not missing, f"{db.name}: missing Path A vector tables: {sorted(missing)}"
        if expected_rowids:
            chunks = conn.execute("SELECT count(*) FROM _fathomdb_vector_chunks").fetchone()[0]
            assert chunks > 0, f"{db.name}: missing vector chunks"
        for table in ("_fathomdb_vector_row_loc", "_fathomdb_vector_f32"):
            migrated = {row[0] for row in conn.execute(f"SELECT rowid FROM {table}")}
            assert migrated == expected_rowids, f"{db.name}: {table} owner mismatch {migrated ^ expected_rowids}"
    finally:
        conn.close()


def check_scopes_present(db: Path, expected_scopes: set[str]) -> None:
    conn = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)
    try:
        rows = conn.execute("SELECT DISTINCT scope FROM canonical_nodes").fetchall()
        observed = {r[0] for r in rows}
        missing = expected_scopes - observed
        assert not missing, f"{db.name}: missing expected scopes {missing} (observed={observed})"
    finally:
        conn.close()


def run_resumable_and_unbounded_dpi(cli: str, db: Path) -> None:
    cursor: str | None = None
    steps = 0
    checked = 0
    seen_cursors: set[str] = set()
    while True:
        args = ["doctor", "data-plane-integrity", "--max-work", "1", "--json"]
        if cursor is not None:
            args.extend(["--resume", cursor])
        args.append(str(db))
        _, payload = run_cli_json(cli, args, expect_code=0)
        assert payload.get("status") == "clean", f"DPI step {steps} not clean: {payload}"
        report = payload["report"]
        assert report["findings"] == [], f"DPI step {steps} findings: {report}"
        steps += 1
        assert report["checkedCount"] in (0, 1), report
        checked += report["checkedCount"]
        if report["complete"] is True:
            assert report["nextCursor"] is None
            break
        assert report["complete"] is False and report["checkedCount"] == 1, report
        cursor = report.get("nextCursor")
        assert isinstance(cursor, str) and cursor, f"incomplete DPI missing nextCursor: {payload}"
        assert cursor not in seen_cursors, f"repeated DPI resume cursor at step {steps}"
        seen_cursors.add(cursor)
        if steps > 1000:
            raise AssertionError(f"DPI resume loop exceeded 1000 steps on {db.name}")
    assert steps > 1, f"{db.name}: expected multi-step --max-work 1 cursor traversal, got {steps} step(s)"

    _, unbounded = run_cli_json(
        cli, ["doctor", "data-plane-integrity", "--unbounded", "--json", str(db)], expect_code=0
    )
    assert unbounded.get("status") == "clean", f"unbounded DPI not clean: {unbounded}"
    report = unbounded["report"]
    assert report["findings"] == [] and report["complete"] is True and report["nextCursor"] is None, report
    assert report["checkedCount"] == checked > 0, (report, checked)


def main() -> int:
    if len(sys.argv) != 2:
        print(f"usage: {sys.argv[0]} <fixtures_dir>", file=sys.stderr)
        return 2

    fixtures_dir = Path(sys.argv[1]).resolve()
    assert shutil.which("cargo") is None, f"cargo must be stripped from PATH, found {shutil.which('cargo')}"
    cli = shutil.which("fathomdb")
    assert cli is not None, "fathomdb binary not found on PATH"
    cli_path = Path(cli).resolve()
    venv_root = Path(sys.prefix).resolve()
    assert venv_root in cli_path.parents, f"fathomdb ({cli_path}) is not inside venv ({venv_root})"

    matrix = [
        ("golden-0.8.30-schema37.sqlite", 37, [38, 39, 40, 41, 42], {""}),
        ("golden-0.8.31-schema38.sqlite", 38, [39, 40, 41, 42], {""}),
        ("golden-0.8.32-schema39.sqlite", 39, [40, 41, 42], {"", "tenant-alpha"}),
        ("golden-0.8.35-schema40.sqlite", 40, [41, 42], {"", "tenant-alpha"}),
        ("golden-0.8.39-schema41.sqlite", 41, [42], {""}),
    ]

    with tempfile.TemporaryDirectory(prefix="fathomdb-cli-wheel-smoke-") as tmp:
        work = Path(tmp)
        upgraded: dict[int, tuple[Path, Path, str]] = {}

        for filename, src_ver, expected_steps, expected_scopes in matrix:
            src_fixture = fixtures_dir / filename
            assert src_fixture.is_file(), f"missing golden fixture {src_fixture}"
            db = work / f"v{src_ver}.sqlite"
            shutil.copy2(src_fixture, db)
            orig_sha = sha256_file(db)
            prior_history, old_rowids = check_fixture_and_read_history(db, src_ver)

            # 1. --plan must not mutate bytes.
            _, plan_json = run_cli_json(cli, ["migrate", "--plan", "--json", str(db)], expect_code=0)
            assert plan_json.get("mode") == "plan", f"v{src_ver} plan mode: {plan_json}"
            assert plan_json.get("status") == "plan", f"v{src_ver} plan status: {plan_json}"
            assert sha256_file(db) == orig_sha, f"v{src_ver}: --plan mutated database bytes"

            # 2. Live upgrade with separate --backup-dir.
            backup_dir = work / f"backups-v{src_ver}"
            _, mig_json = run_cli_json(
                cli,
                ["migrate", "--backup-dir", str(backup_dir), "--json", str(db)],
                expect_code=0,
            )
            assert mig_json.get("status") == "ok", f"v{src_ver} migrate status: {mig_json}"
            assert mig_json.get("to_version") == 42, f"v{src_ver} to_version: {mig_json}"
            completed_versions = [step["to_version"] for step in mig_json["completed_steps"]]
            assert completed_versions == expected_steps, f"v{src_ver}: completed {completed_versions}, expected {expected_steps}"
            backup_path = Path(mig_json["backup_path"])
            assert backup_path.is_file(), f"v{src_ver}: missing backup {backup_path}"
            assert Path(f"{backup_path}.sha256").is_file(), f"v{src_ver}: missing backup .sha256"
            check_path_a_vector_layout(db, expected_rowids=old_rowids)

            # 3. --allow-current idempotence.
            _, cur_json = run_cli_json(
                cli,
                ["migrate", "--backup-dir", str(backup_dir), "--allow-current", "--json", str(db)],
                expect_code=0,
            )
            assert cur_json.get("status") == "already_current", f"v{src_ver} allow-current: {cur_json}"

            # 4. doctor migration-history --json.
            _, hist_json = run_cli_json(
                cli, ["doctor", "migration-history", "--json", str(db)], expect_code=0
            )
            assert hist_json.get("verb") == "migration-history", f"v{src_ver} history verb: {hist_json}"
            entries = hist_json.get("entries", [])
            assert entries[:len(prior_history)] == prior_history, f"v{src_ver}: pre-existing migration history changed"
            to_versions = [e["to_version"] for e in entries[len(prior_history):]]
            assert to_versions == expected_steps, (
                f"v{src_ver}: migration-history to_versions={to_versions}, expected {expected_steps}"
            )

            # 5. doctor check-integrity --full --json.
            _, ci_json = run_cli_json(
                cli, ["doctor", "check-integrity", "--full", "--json", str(db)], expect_code=0
            )
            assert ci_json.get("verb") == "check-integrity", f"v{src_ver} check-integrity: {ci_json}"
            for section in ("physical", "logical", "semantic"):
                sec_obj = ci_json.get(section, {})
                assert sec_obj.get("status") == "clean" and sec_obj.get("findings") == [], (
                    f"v{src_ver} check-integrity {section}: {ci_json}"
                )

            # 6. doctor data-plane-integrity --max-work 1 cursor loop + --unbounded + scope check.
            run_resumable_and_unbounded_dpi(cli, db)
            check_scopes_present(db, expected_scopes)

            upgraded[src_ver] = (db, backup_path, orig_sha)

        # 7. Upgraded v39 -> 42: --restore negative & positive, HITL-3 queued export refusal, compact, safe-export/verify-export.
        v39_db, v39_backup, v39_orig_sha = upgraded[39]
        live_sha_before_bad_restore = sha256_file(v39_db)

        corrupt_backup = work / "corrupt-backup.sqlite"
        corrupt_backup.write_bytes(b"NOT_A_VALID_SQLITE_DATABASE_HEADER_0123456789" * 32)
        corrupt_sha = sha256_file(corrupt_backup)
        Path(f"{corrupt_backup}.sha256").write_text(f"{corrupt_sha}  {corrupt_backup.name}\n", encoding="utf-8")
        bad_restore = run_cli(
            cli, ["migrate", "--restore", str(corrupt_backup), "--json", str(v39_db)], expect_code=None
        )
        assert bad_restore.returncode != 0, "corrupt backup with valid .sha256 must be refused by --restore"
        assert sha256_file(v39_db) == live_sha_before_bad_restore, "failed --restore must not mutate live DB"

        run_cli_json(cli, ["migrate", "--restore", str(v39_backup), "--json", str(v39_db)], expect_code=0)
        assert sha256_file(v39_db) == v39_orig_sha, "--restore must restore exact original golden v39 bytes"

        # Re-migrate v39 -> 42 for remaining checks.
        run_cli_json(
            cli,
            ["migrate", "--backup-dir", str(work / "backups-v39-remig"), "--json", str(v39_db)],
            expect_code=0,
        )

        # HITL-3: preserved phase='queued' erasure causes fathomdb export to fail closed with exit 70.
        _, queued_export_json = run_cli_json(
            cli, ["export", "--out", str(work / "v39-export-refused"), "--json", str(v39_db)], expect_code=70
        )
        err_code = queued_export_json.get("code") or queued_export_json.get("error", {}).get("code")
        assert err_code == "E_LOGICAL_EXPORT_PENDING_ERASURE", (
            f"expected E_LOGICAL_EXPORT_PENDING_ERASURE on v39 export, got {queued_export_json}"
        )

        # doctor status (Schema 42 vector_retention parity).
        _, status_json = run_cli_json(cli, ["doctor", "status", "--json", str(v39_db)], expect_code=0)
        assert status_json.get("vector_retention") == "all_revisions", (
            f"expected vector_retention='all_revisions' in doctor status, got {status_json}"
        )

        # doctor compact.
        _, compact_json = run_cli_json(
            cli, ["doctor", "compact", "--max-pages", "64", "--json", str(v39_db)], expect_code=0
        )
        vcc = compact_json.get("vector_chunks_compacted")
        assert isinstance(vcc, int) and not isinstance(vcc, bool) and vcc >= 0, (
            f"expected non-negative int vector_chunks_compacted in doctor compact, got {compact_json}"
        )

        # doctor safe-export + verify-export (clean exit 0 + 1-byte tamper exit 65).
        safe_snap = work / "v39-safe-export.sqlite"
        run_cli_json(
            cli,
            ["doctor", "safe-export", str(safe_snap), "--json", str(v39_db)],
            expect_code=0,
        )
        run_cli_json(
            cli,
            ["doctor", "verify-export", "--json", str(safe_snap)],
            expect_code=0,
        )
        tampered_snap = work / "v39-safe-export-tampered.sqlite"
        data = bytearray(safe_snap.read_bytes())
        data[-1] ^= 0xFF
        tampered_snap.write_bytes(bytes(data))
        src_sha = Path(f"{safe_snap}.sha256")
        src_manifest = Path(f"{safe_snap}.manifest.json")
        assert src_sha.is_file() or src_manifest.is_file(), (
            "safe-export must emit a .sha256 or .manifest.json sidecar"
        )
        if src_sha.is_file():
            sha_digest = src_sha.read_text(encoding="utf-8").split()[0]
            Path(f"{tampered_snap}.sha256").write_text(
                f"{sha_digest}  {tampered_snap.name}\n", encoding="utf-8"
            )
        if src_manifest.is_file():
            shutil.copy2(src_manifest, Path(f"{tampered_snap}.manifest.json"))
        run_cli(
            cli,
            ["doctor", "verify-export", "--json", str(tampered_snap)],
            expect_code=65,
        )

        # 8. Upgraded v38 -> 42: export/import v2 (dir + .tar + pre-existing <out>.part preservation).
        v38_db, _, _ = upgraded[38]
        def canonical_contents(db_file: Path) -> dict[str, list[tuple]]:
            conn = sqlite3.connect(f"{db_file.as_uri()}?mode=ro", uri=True)
            try:
                return {
                    table: conn.execute(f"SELECT * FROM {table} ORDER BY write_cursor").fetchall()
                    for table in ("canonical_nodes", "canonical_edges", "operational_mutations")
                }
            finally:
                conn.close()

        expected_contents = canonical_contents(v38_db)
        assert expected_contents["canonical_nodes"], "v38 precondition: canonical_nodes empty"

        part_target = work / "export-with-part.tar"
        part_sidecar = Path(f"{part_target}.part")
        part_sidecar.write_bytes(b"PRESERVE_PREEXISTING_PART_BYTES")
        part_proc = run_cli(
            cli, ["export", "--out", str(part_target), "--json", str(v38_db)], expect_code=None
        )
        assert part_proc.returncode != 0, "export must refuse when pre-existing <out>.part exists"
        assert part_sidecar.read_bytes() == b"PRESERVE_PREEXISTING_PART_BYTES", (
            "refused export must preserve pre-existing <out>.part byte-for-byte"
        )

        for mode_label, export_path in [
            ("dir", work / "v38-export-dir"),
            ("tar", work / "v38-export.tar"),
        ]:
            run_cli_json(
                cli, ["export", "--out", str(export_path), "--json", str(v38_db)], expect_code=0
            )
            imported_db = work / f"v38-imported-{mode_label}.sqlite"
            run_cli_json(
                cli,
                ["import", "--in", str(export_path), "--json", str(imported_db)],
                expect_code=0,
            )
            run_cli_json(
                cli, ["doctor", "check-integrity", "--full", "--json", str(imported_db)], expect_code=0
            )
            _, imp_dpi = run_cli_json(
                cli,
                ["doctor", "data-plane-integrity", "--unbounded", "--json", str(imported_db)],
                expect_code=0,
            )
            imported_report = imp_dpi["report"]
            assert (
                imp_dpi["status"] == "clean" and imported_report["findings"] == []
                and imported_report["complete"] is True and imported_report["nextCursor"] is None
                and imported_report["checkedCount"] > 0
            ), (
                f"imported {mode_label} DPI not clean: {imp_dpi}"
            )
            imported_contents = canonical_contents(imported_db)
            for table, expected in expected_contents.items():
                assert imported_contents[table] == expected, f"imported {mode_label} content mismatch in {table}"

        # 9. Synthetic SCHEMA_VERSION + 1 (43) refusal: exit 70, byte-identical, zero .lock leaked (PR-06).
        future_db = work / "future-v43.sqlite"
        raw = bytearray(v39_db.read_bytes())
        raw[60:64] = struct.pack(">I", 43)
        future_db.write_bytes(bytes(raw))
        future_sha = sha256_file(future_db)
        future_lock = Path(f"{future_db}.lock")
        assert not future_lock.exists()
        run_cli(
            cli,
            ["migrate", "--backup-dir", str(work / "backups-v43"), "--json", str(future_db)],
            expect_code=70,
        )
        assert sha256_file(future_db) == future_sha, "future-schema refusal must leave DB byte-identical"
        assert not future_lock.exists(), "future-schema refusal must not leak a .lock file (PR-06)"

    print("PASS cli_wheel_migrate_smoke (v37/v38/v39/v40/v41 -> 42, restore, queued-export, v2 dir/tar, verify-export, v43 refusal)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
