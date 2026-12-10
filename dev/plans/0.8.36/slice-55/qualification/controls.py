"""Check scope, scanner and packed-slot oracles against one independent fault per fixture."""

import argparse
import json
from pathlib import Path
from shutil import copyfile
import sqlite3
import subprocess

import fathomdb as f
from mixed import verify_canonical_page_resume, verify_page_batch
from summarize import run_offline_doctors, verify_canonical_scopes


def doctor(cli, path, check):
    process = subprocess.run(
        [
            cli,
            "doctor",
            "data-plane-integrity",
            "--json",
            "--unbounded",
            "--check",
            check,
            str(path),
        ],
        capture_output=True,
        text=True,
    )
    report = json.loads(process.stdout)["report"]
    return process.returncode, report["findings"]


def expect_red(name, check):
    try:
        check()
    except AssertionError as exc:
        return {"case": name, "detected": True, "assertion": str(exc)}
    raise RuntimeError(f"{name} did not detect the injected fault")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("fixture", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("cli")
    a = p.parse_args()
    a.out.mkdir(exist_ok=True, parents=True)
    receipts = []

    baseline_doctors = run_offline_doctors(a.cli, a.fixture)
    assert (
        baseline_doctors["offline_dpi_clean"] and baseline_doctors["offline_dpi_exit"] == 0
    ), baseline_doctors["offline_dpi"]
    assert (
        baseline_doctors["offline_doctor"]["physical"]["status"] == "clean"
        and baseline_doctors["offline_doctor"]["semantic"]["status"] == "clean"
    ), baseline_doctors["offline_doctor"]

    # 1. Wrong-scope oracle control: invoke the real `mixed.verify_page_batch` against a
    #    live Engine opened on the wrong scope, and `summarize.verify_canonical_scopes`
    #    against a disposable copy whose scope counts were perturbed in SQLite.
    eng_red = f.Engine.open(str(a.fixture), scope_policy=f.ScopePolicy.single("red"))
    try:
        verify_page_batch(eng_red, expected_scope="red")
    finally:
        eng_red.close()

    eng_blue = f.Engine.open(str(a.fixture), scope_policy=f.ScopePolicy.single("blue"))
    try:
        receipts.append(
            expect_red(
                "wrong-scope reader via mixed.verify_page_batch",
                lambda: verify_page_batch(eng_blue, expected_scope="red"),
            )
        )
    finally:
        eng_blue.close()

    with sqlite3.connect(f"file:{a.fixture}?mode=ro", uri=True) as observer:
        expected_scopes = dict(
            observer.execute("SELECT scope,count(*) FROM canonical_nodes GROUP BY scope")
        )
        expected_manifest = [
            r[0]
            for r in observer.execute(
                "SELECT logical_id FROM canonical_nodes "
                "WHERE kind='chunk' AND scope='red' AND state='active' "
                "AND superseded_at IS NULL ORDER BY write_cursor LIMIT 15"
            )
        ]
    assert len(expected_manifest) == 15, len(expected_manifest)
    verify_canonical_scopes(a.fixture, expected_scopes)

    wrong_scope_db = a.out / "wrong_scope.sqlite"
    copyfile(a.fixture, wrong_scope_db)
    with sqlite3.connect(wrong_scope_db) as c:
        moved = c.execute(
            "UPDATE canonical_nodes SET scope='blue' WHERE logical_id='red:base0'"
        ).rowcount
        assert moved == 1, moved
    receipts.append(
        expect_red(
            "perturbed scope count via summarize.verify_canonical_scopes",
            lambda: verify_canonical_scopes(wrong_scope_db, expected_scopes),
        )
    )

    # 2. Omitted page-boundary row control: verify the real `mixed.verify_canonical_page_resume`
    #    passes on the intact fixture and rejects a disposable copy with the 5th (page-1/page-2
    #    boundary) row removed from active eligibility in SQLite.
    eng_clean = f.Engine.open(str(a.fixture), scope_policy=f.ScopePolicy.single("red"))
    try:
        verify_canonical_page_resume(eng_clean, expected_manifest, page_size=5, pages=3)
    finally:
        eng_clean.close()

    boundary_db = a.out / "omitted_boundary.sqlite"
    copyfile(a.fixture, boundary_db)
    with sqlite3.connect(boundary_db) as c:
        updated = c.execute(
            "UPDATE canonical_nodes SET superseded_at=1 WHERE scope='red' AND logical_id=?",
            (expected_manifest[4],),
        ).rowcount
        assert updated == 1, updated
    eng_boundary = f.Engine.open(str(boundary_db), scope_policy=f.ScopePolicy.single("red"))
    try:
        receipts.append(
            expect_red(
                "omitted page-boundary row via mixed.verify_canonical_page_resume",
                lambda: verify_canonical_page_resume(
                    eng_boundary, expected_manifest, page_size=5, pages=3
                ),
            )
        )
    finally:
        eng_boundary.close()

    # 3. Missing FTS row control: verified by both `summarize.run_offline_doctors` (DPI gate)
    #    and targeted `doctor data-plane-integrity --check active_searchable_orphans`.
    missing = a.out / "missing.sqlite"
    copyfile(a.fixture, missing)
    with sqlite3.connect(missing) as c:
        cursor = c.execute(
            "SELECT write_cursor FROM canonical_nodes WHERE logical_id='red:base0'"
        ).fetchone()[0]
        assert (
            c.execute("DELETE FROM search_index WHERE write_cursor=?", (cursor,)).rowcount
            == 1
        )
    missing_doctors = run_offline_doctors(a.cli, missing)
    outcome, findings = doctor(a.cli, missing, "active_searchable_orphans")
    assert outcome == 65 and any(
        int(i.get("writeCursor", -1)) == cursor for i in findings
    ), (outcome, findings)

    def assert_missing_clean():
        assert (
            missing_doctors["offline_dpi_clean"]
            and missing_doctors["offline_dpi_exit"] == 0
        ), f"offline DPI failed closed: exit={missing_doctors['offline_dpi_exit']}"

    receipts.append(expect_red("missing FTS row via summarize.run_offline_doctors", assert_missing_clean))
    receipts[-1].update(cli_exit=outcome, findings=findings)

    # 4. Cleared live control slot control: verified by both `summarize.run_offline_doctors`
    #    and targeted `doctor data-plane-integrity --check projection_generation`.
    broken = a.out / "dead.sqlite"
    copyfile(a.fixture, broken)
    with sqlite3.connect(broken) as c:
        cid, slot = c.execute(
            "SELECT chunk_id,slot FROM _fathomdb_vector_row_loc WHERE rowid=?",
            (cursor,),
        ).fetchone()
        mask = bytearray(
            c.execute(
                "SELECT active_mask FROM _fathomdb_vector_chunks WHERE chunk_id=?",
                (cid,),
            ).fetchone()[0]
        )
        assert mask[slot // 8] & (1 << (slot % 8))
        mask[slot // 8] &= ~(1 << (slot % 8))
        c.execute(
            "UPDATE _fathomdb_vector_chunks SET active_mask=?,live_count=live_count-1 WHERE chunk_id=?",
            (mask, cid),
        )
    broken_doctors = run_offline_doctors(a.cli, broken)
    outcome, findings = doctor(a.cli, broken, "projection_generation")
    assert outcome == 65 and findings, (outcome, findings)

    def assert_broken_clean():
        assert (
            broken_doctors["offline_doctor_clean"]
            and broken_doctors["offline_dpi_clean"]
            and broken_doctors["offline_dpi_exit"] == 0
        ), (
            f"offline doctors failed closed: check_exit={broken_doctors['offline_doctor_exit']} "
            f"dpi_exit={broken_doctors['offline_dpi_exit']}"
        )

    receipts.append(
        expect_red("cleared live control slot via summarize.run_offline_doctors", assert_broken_clean)
    )
    receipts[-1].update(cli_exit=outcome, findings=findings, target_cursor=cursor)
    print(json.dumps(receipts, indent=2))


if __name__ == "__main__":
    main()
