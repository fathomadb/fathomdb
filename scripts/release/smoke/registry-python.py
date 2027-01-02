"""Verify an exact installed wheel with a real store in two process phases."""

from contextlib import closing
import importlib.machinery
import importlib.metadata
import os
from pathlib import Path
import shutil
import sqlite3
import sys
import tempfile


def _find_legacy_golden_fixtures() -> list[Path]:
    resolved = Path(__file__).resolve()
    if len(resolved.parents) <= 3:
        return []
    fixtures_dir = resolved.parents[3] / "dev" / "fixtures"
    found: list[Path] = []
    for name in ("golden-0.8.32-schema39.sqlite", "golden-0.8.35-schema40.sqlite"):
        candidate = fixtures_dir / name
        if candidate.is_file():
            found.append(candidate)
    return found


def _verify_day2_ops(engine, record_id: str, body: str) -> None:
    from fathomdb import Engine, read
    from fathomdb.errors import IncompatibleSchemaVersionError

    with tempfile.TemporaryDirectory(prefix="fathomdb-pypi-day2-") as tmp:
        tmp_dir = Path(tmp)
        backup_target = tmp_dir / "snapshot.sqlite"
        backup_report = engine.backup(backup_target)
        backup_path = Path(backup_report.path)
        sha_path = Path(f"{backup_report.path}.sha256")
        if not backup_path.is_file() or not sha_path.is_file():
            raise AssertionError("backup snapshot or .sha256 receipt missing")
        if len(backup_report.sha256) != 64 or backup_report.bytes <= 0:
            raise AssertionError(f"invalid BackupReport metadata: {backup_report}")
        if backup_report.schema_version != 42:
            raise AssertionError(f"expected backup schema_version=42, got {backup_report.schema_version}")
        receipt_digest = sha_path.read_text(encoding="utf-8").strip().split()[0]
        if receipt_digest != backup_report.sha256:
            raise AssertionError("backup .sha256 receipt digest mismatch")

        reopened = Engine.open(str(backup_path), use_default_embedder=False)
        try:
            snap_rec = read.get(reopened, record_id)
            if snap_rec is None or snap_rec.body != body:
                raise AssertionError("backup snapshot missing expected record")
        finally:
            reopened.close()

        compact_report = engine.compact(64)
        if compact_report.auto_vacuum_mode != "incremental":
            raise AssertionError(
                f"expected auto_vacuum_mode='incremental', got {compact_report.auto_vacuum_mode!r}"
            )
        if compact_report.page_count_after > compact_report.page_count_before:
            raise AssertionError(f"compact grew page count: {compact_report}")
        if compact_report.pages_reclaimed < 0:
            raise AssertionError(f"negative pages_reclaimed: {compact_report}")
        if (
            type(compact_report.vector_chunks_compacted) is not int
            or compact_report.vector_chunks_compacted < 0
        ):
            raise AssertionError(
                f"invalid vector_chunks_compacted: {compact_report.vector_chunks_compacted!r}"
            )

        # 0.8.36 ADR-0.8.36 #105 (H2 carve-out): migrate=True refuses legacy < 41
        # fixtures fail-closed with IncompatibleSchemaVersionError, leaving copies
        # byte-identical with zero backup receipts written.
        bak_dir = tmp_dir / "mig-backups"
        bak_dir.mkdir()
        for idx, fixture in enumerate(_find_legacy_golden_fixtures()):
            mig_dir = tmp_dir / f"mig-{idx}"
            mig_dir.mkdir()
            mig_db = mig_dir / fixture.name
            shutil.copy2(fixture, mig_db)
            before_bytes = mig_db.read_bytes()
            try:
                opened = Engine.open(
                    str(mig_db),
                    use_default_embedder=False,
                    migrate=True,
                    migrate_backup_dir=str(bak_dir),
                )
            except IncompatibleSchemaVersionError:
                pass
            else:
                opened.close()
                raise AssertionError(f"expected IncompatibleSchemaVersionError for {fixture.name}")
            if mig_db.read_bytes() != before_bytes:
                raise AssertionError(f"refused fixture {fixture.name} was mutated")
            if list(bak_dir.glob("*.sha256")):
                raise AssertionError(f"refused fixture {fixture.name} wrote backup receipts")

        # Already-current Schema 42 store succeeds cleanly as a no-op with migrate=True.
        noop = Engine.open(
            str(backup_path),
            use_default_embedder=False,
            migrate=True,
            migrate_backup_dir=str(bak_dir),
        )
        try:
            report = noop.open_report()
            if report.schema_version_before != 42 or report.schema_version_after != 42:
                raise AssertionError(f"unexpected current-schema migrate open_report: {report}")
        finally:
            noop.close()
        with closing(sqlite3.connect(backup_path)) as conn:
            user_version = conn.execute("PRAGMA user_version").fetchone()[0]
        if user_version != 42:
            raise AssertionError(f"expected user_version=42, got {user_version}")
        if list(bak_dir.glob("*.sha256")):
            raise AssertionError("already-current Schema 42 no-op wrote unexpected backup receipts")


def _verify_0839_write_validation(engine) -> None:
    from fathomdb import ErrorCategory
    from fathomdb.errors import WriteValidationError

    try:
        engine.write([])
    except WriteValidationError as exc:
        if exc.field != "batch" or exc.reason != "empty_batch":
            raise AssertionError(
                f"unexpected WriteValidationError metadata: field={exc.field!r} reason={exc.reason!r}"
            ) from exc
        if exc.category is not ErrorCategory.CALLER or exc.is_retryable() is not False:
            raise AssertionError(
                f"unexpected WriteValidationError category={exc.category!r} retryable={exc.is_retryable()!r}"
            ) from exc
    else:
        raise AssertionError("empty write batch must fail with static WriteValidationError")

    sentinel = "SMOKE_ZERO_ECHO_SENTINEL_72"
    try:
        engine.write(
            [
                {
                    "kind": "doc",
                    "body": sentinel,
                    "source_id": "smoke:pypi-wheel",
                    "logical_id": f"{sentinel}\x1ebad",
                }
            ]
        )
    except WriteValidationError as exc:
        if exc.field != "logical_id" or exc.reason != "contains_record_separator":
            raise AssertionError(
                f"unexpected sentinel WriteValidationError metadata: field={exc.field!r} reason={exc.reason!r}"
            ) from exc
        if sentinel in str(exc):
            raise AssertionError("WriteValidationError echoed caller sentinel value") from exc
    else:
        raise AssertionError("record-separator logical_id must fail with zero-echo WriteValidationError")


def _verify_0839_f3_and_graph(engine, seed: bool) -> None:
    from fathomdb import (
        CurrentGraphReadContextV1,
        GraphExpandRequestV1,
        GraphExplicitSeedV1,
        IdSpace,
        ProjectionSpec,
        PropertyInPredicate,
        PropertyOrGroup,
        PropertyPredicate,
        ReadContextV1,
        ReadView,
        SearchFilter,
        graph,
    )

    root_id = "registry-smoke:graph-root"
    neighbor_count = 55
    if seed:
        engine.configure_projections(
            [
                ProjectionSpec(name="tag", roles=frozenset({"filterable"}), entity_class="node"),
                ProjectionSpec(name="n", roles=frozenset({"filterable"}), entity_class="node"),
            ]
        )
        f3_writes = [
            {
                "kind": "doc",
                "body": "f3-smoke-needle tag match",
                "source_id": "smoke:pypi-wheel",
                "logical_id": "registry-smoke:f3-tag",
                "properties": {"tag": "a", "n": 0},
            },
            {
                "kind": "doc",
                "body": "f3-smoke-needle int match",
                "source_id": "smoke:pypi-wheel",
                "logical_id": "registry-smoke:f3-num",
                "properties": {"tag": "b", "n": 1},
            },
            {
                "kind": "doc",
                "body": "f3-smoke-needle non-match",
                "source_id": "smoke:pypi-wheel",
                "logical_id": "registry-smoke:f3-miss",
                "properties": {"tag": "c", "n": 2},
            },
        ]
        graph_writes: list[dict[str, object]] = [
            {
                "kind": "doc",
                "body": "graph pagination smoke root",
                "source_id": "smoke:pypi-wheel",
                "logical_id": root_id,
            }
        ]
        for idx in range(neighbor_count):
            nbr_id = f"registry-smoke:nbr-{idx:03d}"
            graph_writes.append(
                {
                    "kind": "doc",
                    "body": f"graph pagination neighbor {idx}",
                    "source_id": "smoke:pypi-wheel",
                    "logical_id": nbr_id,
                }
            )
            graph_writes.append(
                {
                    "edge": {
                        "kind": "rel",
                        "from": root_id,
                        "to": nbr_id,
                        "source_id": "smoke:pypi-wheel",
                        "logical_id": f"registry-smoke:e-{idx:03d}",
                    }
                }
            )
        engine.write(f3_writes + graph_writes)

    f3_filter = SearchFilter(
        property_predicates=[
            PropertyOrGroup(
                predicates=(
                    PropertyInPredicate(key="tag", values=("a",)),
                    PropertyPredicate(key="n", op="eq", value=1),
                )
            )
        ]
    )
    f3_hits = engine.search_text_only("f3-smoke-needle", filter=f3_filter)
    got_f3 = {hit.id.value for hit in f3_hits.results}
    expected_f3 = {"registry-smoke:f3-tag", "registry-smoke:f3-num"}
    if got_f3 != expected_f3:
        raise AssertionError(f"F3 predicate mismatch: got={got_f3!r} expected={expected_f3!r}")

    nbr_ids: list[str] = []
    cursor: str | None = None
    nbr_pages = 0
    while True:
        if nbr_pages >= 10:
            raise AssertionError("graph.neighbors pagination exceeded safety bound (10 pages)")
        page = graph.neighbors(engine, root_id, 1, "outgoing", limit=50, cursor=cursor)
        nbr_pages += 1
        nbr_ids.extend(n.logical_id for n in page.nodes)
        if page.complete:
            if page.truncation_reason is not None or page.next_cursor is not None:
                raise AssertionError(f"unexpected final neighbors page metadata: {page}")
            break
        if page.truncation_reason != "result_limit":
            raise AssertionError(f"expected result_limit truncation_reason, got {page.truncation_reason!r}")
        if not isinstance(page.next_cursor, str) or not page.next_cursor.startswith("fdbgc1."):
            raise AssertionError(f"expected fdbgc1. next_cursor, got {page.next_cursor!r}")
        cursor = page.next_cursor
    if nbr_pages != 2 or len(nbr_ids) != neighbor_count or len(set(nbr_ids)) != neighbor_count:
        raise AssertionError(
            f"expected 2 neighbor pages / {neighbor_count} distinct ids, got {nbr_pages} / {len(nbr_ids)} ({len(set(nbr_ids))} distinct)"
        )

    def _expand_req(expand_cursor: str | None = None):
        return GraphExpandRequestV1(
            schema_version=1,
            seed=GraphExplicitSeedV1(
                schema_version=1,
                type="explicit",
                logical_ids=(IdSpace(space="logical", value=root_id),),
            ),
            direction="outgoing",
            edge_kinds=(),
            target_kinds=(),
            context=CurrentGraphReadContextV1(
                schema_version=1,
                type="current",
                context=ReadContextV1(view=ReadView()),
            ),
            max_depth=1,
            result_limit=50,
            max_work_units="1000",
            include_explanation=False,
            cursor=expand_cursor,
        )

    page1 = graph.expand(engine, _expand_req())
    if page1.schema_version != 2 or page1.complete is not False or page1.truncation_reason != "result_limit":
        raise AssertionError(f"unexpected graph.expand page1: {page1}")
    if not isinstance(page1.next_cursor, str) or not page1.next_cursor.startswith("fdbgc1."):
        raise AssertionError(f"expected graph.expand fdbgc1. next_cursor, got {page1.next_cursor!r}")
    page2 = graph.expand(engine, _expand_req(page1.next_cursor))
    if page2.schema_version != 2 or page2.complete is not True or page2.truncation_reason is not None or page2.next_cursor is not None:
        raise AssertionError(f"unexpected graph.expand page2: {page2}")
    expand_ids = [t.logical_id for t in page1.targets] + [t.logical_id for t in page2.targets]
    if len(expand_ids) != neighbor_count or len(set(expand_ids)) != neighbor_count:
        raise AssertionError(
            f"expected {neighbor_count} distinct expanded targets, got {len(expand_ids)} ({len(set(expand_ids))} distinct)"
        )


def main() -> None:
    """Check native identity, exact content, missing lookup, 0.8.40 surfaces, day-2 ops, and close."""
    expected, store, phase, *expected_native = sys.argv[1:]
    if phase not in {"write", "reopen"}:
        raise SystemExit("expected write or reopen phase")
    if phase == "reopen" and not Path(store).is_file():
        raise SystemExit("persisted store is missing")

    actual = importlib.metadata.version("fathomdb")
    if actual != expected:
        raise SystemExit(f"wheel version mismatch: expected={expected} resolved={actual}")
    from fathomdb import Engine, _fathomdb, read

    native = Path(_fathomdb.__file__).resolve()
    prefix = Path(sys.prefix).resolve()
    if not native.is_relative_to(prefix) or not any(
        native.name.endswith(suffix) for suffix in importlib.machinery.EXTENSION_SUFFIXES
    ):
        raise SystemExit(f"unexpected installed native module {native} for {prefix}")
    if expected_native and native != Path(expected_native[0]).resolve():
        raise SystemExit(f"loaded native module {native} differs from checked binary {expected_native[0]}")

    record_id = "registry-smoke:record"
    body = "registry Python persisted café"
    engine = Engine.open(store, use_default_embedder=False)
    try:
        if engine.vector_retention() != "all_revisions":
            raise AssertionError(
                f"expected default vector_retention() == 'all_revisions', got {engine.vector_retention()!r}"
            )
        if phase == "reopen":
            reopen_metrics = engine.metrics_snapshot()
            if len(reopen_metrics.write_commit.buckets) != 24 or reopen_metrics.storage_gauges_available is not True:
                raise AssertionError(f"unexpected reopen metrics_snapshot: {reopen_metrics}")
            if reopen_metrics.write_commit.percentile_upper_us(0.5) is not None:
                raise AssertionError("expected empty write_commit percentile_upper_us(0.5) is None on fresh reopen")
        _verify_0839_write_validation(engine)
        if phase == "write":
            engine.write([{
                "kind": "doc", "body": body, "source_id": "smoke:pypi-wheel", "logical_id": record_id,
            }])
        found = read.get(engine, record_id)
        if found is None or found.body != body:
            raise AssertionError("persisted body is absent or wrong")
        if read.get(engine, "registry-smoke:missing") is not None:
            raise AssertionError("missing lookup resolved a record")
        _verify_0839_f3_and_graph(engine, seed=(phase == "write"))
        cat = read.catalog(engine)
        if cat.schema_version != 1 or cat.db_schema_version != 42 or cat.exact is not True:
            raise AssertionError(f"unexpected read.catalog result: {cat}")
        if phase == "write":
            write_metrics = engine.metrics_snapshot()
            if len(write_metrics.write_commit.buckets) != 24 or write_metrics.storage_gauges_available is not True:
                raise AssertionError(f"unexpected write metrics_snapshot: {write_metrics}")
            p50 = write_metrics.write_commit.percentile_upper_us(0.5)
            if type(p50) is not int or p50 < 32:
                raise AssertionError(
                    f"expected int write_commit.percentile_upper_us(0.5) >= 32 after writes, got {p50!r}"
                )
            if write_metrics.write_commit.percentile_upper_us(float("nan")) is not None:
                raise AssertionError("expected None for percentile_upper_us(nan)")
        if phase == "reopen":
            ro = Engine.open_readonly(store, use_default_embedder=False)
            try:
                if ro.is_readonly is not True:
                    raise AssertionError("open_readonly handle must report is_readonly is True")
                if ro.vector_retention() != "all_revisions":
                    raise AssertionError(
                        f"expected ro.vector_retention() == 'all_revisions', got {ro.vector_retention()!r}"
                    )
                ro_found = read.get(ro, record_id)
                if ro_found is None or ro_found.body != body:
                    raise AssertionError("open_readonly handle missing persisted record")
                ro_cat = read.catalog(ro)
                if (
                    ro_cat.db_schema_version != 42
                    or ro_cat.exact is not True
                    or ro_cat.namespace_counts.nodes != cat.namespace_counts.nodes
                ):
                    raise AssertionError(f"open_readonly catalog mismatch: ro={ro_cat} rw={cat}")
            finally:
                ro.close()
            _verify_day2_ops(engine, record_id, body)
    finally:
        engine.close()
    print(f"wheel {phase}: pid={os.getpid()} exact body and missing record verified; native={native}")


if __name__ == "__main__":
    main()
