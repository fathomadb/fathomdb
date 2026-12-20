"""Slice 57 (E57-3, E57-4, E57-5, E57-7) — Polyglot Live Stack, Stage 1
Replication & GDPR Runbook, SIGKILL/MCP/0555 Chaos, and Sustained Soak Suite.

CI-safe default mode (`FATHOMDB_SKIP_NETWORK_TESTS=1` without `FATHOMDB_S57_FULL=1`
or `FATHOMDB_S57_SOAK_SECS`): runs self-contained Python + available CLI/MCP/TS arms
with a 10 s soak window.

Full campaign mode (`FATHOMDB_S57_FULL=1` and/or `FATHOMDB_S57_SOAK_SECS=600`):
hard-asserts all 6+ polyglot processes (Python writer, 2x release `fathomdb-mcp`
stdio servers, Python RO reader, Node/TS RO reader, release `fathomdb` CLI),
pushes Stage 1 WAL past 64 MiB for `Engine.status().wal_growth_warning == True`,
and runs the full sustained soak sampling RSS/FD/threads/WAL and p50/p95/p99 latencies.
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time
from typing import Any, cast

import pytest

from fathomdb import (
    ActuationBatchV1,
    ActuationOperationV1,
    Engine,
    EngineConfig,
    ProjectionSpec,
    ScopePolicy,
    read,
)
from fathomdb.errors import ErasureIncompleteError

FULL_MODE = os.environ.get("FATHOMDB_S57_FULL") == "1"
SOAK_SECS = int(os.environ.get("FATHOMDB_S57_SOAK_SECS", "10"))
REQUIRE_ALL_POLYGLOT = FULL_MODE or ("FATHOMDB_S57_SOAK_SECS" in os.environ)
METRICS_OUT = os.environ.get("FATHOMDB_S57_SOAK_METRICS_OUT", "")

REPO_ROOT = Path(__file__).resolve().parents[3]
CLI_BIN = Path(
    os.environ.get("FATHOMDB_S57_CLI_BIN", str(REPO_ROOT / "target" / "release" / "fathomdb"))
)
MCP_BIN = Path(
    os.environ.get("FATHOMDB_S57_MCP_BIN", str(REPO_ROOT / "target" / "release" / "fathomdb-mcp"))
)
TS_WORKER_JS = REPO_ROOT / "src" / "ts" / "dist" / "tests" / "slice57-e2e-polyglot.test.js"
NODE_BIN = shutil.which("node")

_METRICS: dict[str, Any] = {}


def _record_metric(key: str, value: Any) -> None:
    _METRICS[key] = value
    if METRICS_OUT:
        out_path = Path(METRICS_OUT)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        existing: dict[str, Any] = {}
        if out_path.is_file():
            try:
                existing = json.loads(out_path.read_text(encoding="utf-8"))
            except json.JSONDecodeError:
                existing = {}
        existing.update(_METRICS)
        out_path.write_text(json.dumps(existing, indent=2) + "\n", encoding="utf-8")


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _pct(samples: list[float], p: float) -> float:
    if not samples:
        return 0.0
    ordered = sorted(samples)
    idx = min(len(ordered) - 1, int((len(ordered) - 1) * p))
    return round(ordered[idx], 3)


def _proc_stats(pid: int) -> dict[str, Any]:
    rss_mib = 0.0
    threads = 0
    fds = 0
    try:
        for line in Path(f"/proc/{pid}/status").read_text(encoding="utf-8").splitlines():
            if line.startswith("VmRSS:"):
                rss_mib = int(line.split()[1]) / 1024.0
            elif line.startswith("Threads:"):
                threads = int(line.split()[1])
    except OSError:
        pass
    try:
        fds = len(list(Path(f"/proc/{pid}/fd").iterdir()))
    except OSError:
        pass
    return {"rss_mib": round(rss_mib, 2), "fds": fds, "threads": threads}


def _canonical_op(
    logical_id: str,
    kind: str,
    body: str,
    source_id: str,
    rev_id: str,
    sv_id: str,
) -> ActuationOperationV1:
    return cast(
        ActuationOperationV1,
        {
            "type": "put_canonical_node",
            "record": {
                "kind": kind,
                "body": body,
                "source_id": source_id,
                "logical_id": logical_id,
                "provenance": {
                    "schema_version": 1,
                    "role": "canonical",
                    "artifact_revision_id": rev_id,
                    "source_version_id": sv_id,
                },
            },
        },
    )


def _run_cli_json(args: list[str]) -> tuple[int, dict[str, Any]]:
    proc = subprocess.run([str(CLI_BIN), *args], capture_output=True, text=True, check=False)
    try:
        payload = json.loads(proc.stdout.strip()) if proc.stdout.strip() else {}
    except json.JSONDecodeError as exc:
        raise AssertionError(
            f"CLI JSON parse failed rc={proc.returncode} stdout={proc.stdout!r} stderr={proc.stderr!r}"
        ) from exc
    return proc.returncode, payload


class _McpStdioClient:
    """Line-oriented JSON-RPC 2.0 client over stdio to a spawned `fathomdb-mcp` process."""

    def __init__(self, bin_path: Path, config_path: Path) -> None:
        self.proc = subprocess.Popen(
            [str(bin_path), "--config", str(config_path)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        self._next_id = 1
        self._lock = threading.Lock()
        self.pid = self.proc.pid

    def _send(self, obj: dict[str, Any]) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(obj) + "\n")
        self.proc.stdin.flush()

    def request(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        with self._lock:
            req_id = self._next_id
            self._next_id += 1
            self._send({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
            assert self.proc.stdout is not None
            while True:
                line = self.proc.stdout.readline()
                if not line:
                    err = self.proc.stderr.read() if self.proc.stderr else ""
                    raise RuntimeError(f"fathomdb-mcp exited prematurely during {method}: {err}")
                msg = json.loads(line)
                if msg.get("id") == req_id:
                    return msg

    def initialize(self) -> None:
        resp = self.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "s57-polyglot", "version": "0"},
            },
        )
        assert "result" in resp, resp
        with self._lock:
            self._send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})

    def call(self, tool: str, arguments: dict[str, Any]) -> dict[str, Any]:
        token = f"s57-{self.pid}-{self._next_id}"
        resp = self.request(
            "tools/call",
            {"name": tool, "arguments": arguments, "_meta": {"progressToken": token}},
        )
        assert "result" in resp, f"protocol error on {tool}: {resp}"
        return resp["result"]

    def close(self) -> int:
        try:
            if self.proc.stdin is not None:
                self.proc.stdin.close()
        except OSError:
            pass
        try:
            rc = self.proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            rc = self.proc.wait(timeout=5)
        return rc


_PY_RO_WORKER_CODE = r"""
import json, os, sys, time
from pathlib import Path
from fathomdb import Engine, read

db_path = sys.argv[1]
max_secs = float(sys.argv[2])
out_path = Path(sys.argv[3])
stop_file = Path(sys.argv[4])

ro = Engine.open_readonly(db_path, use_default_embedder=False)
deadline = time.monotonic() + max_secs
reads = 0
searches = 0
max_b = -1
max_g = -1
min_b = 10**18
non_mono = 0
drop_samples = []
errors = []
lat_ms = []
t_worker_start = time.monotonic()

try:
    while time.monotonic() < deadline and not stop_file.exists():
        t0 = time.perf_counter()
        try:
            vis = read.visibility_state(ro)
            b = int(vis.canonical_write_boundary)
            g = int(vis.generation)
            if b < max_b:
                non_mono += 1
                if len(drop_samples) < 10:
                    sample = (
                        round(time.monotonic() - t_worker_start, 2),
                        max_b,
                        b,
                        max_g,
                        g,
                        int(vis.projection_cursor),
                    )
                    drop_samples.append(sample)
            if b > max_b:
                max_b = b
            if g > max_g:
                max_g = g
            if b < min_b:
                min_b = b
            reads += 1
            res = ro.search_text_only("polyglot", limit=10)
            searches += 1
            if res.results:
                read.get(ro, res.results[0].id.value)
            lat_ms.append((time.perf_counter() - t0) * 1000.0)
        except Exception as exc:
            errors.append(f"{type(exc).__name__}: {exc}")
            if len(errors) >= 20:
                break
        time.sleep(0.04)
finally:
    ro.close()

lat_ms.sort()
def pct(p):
    if not lat_ms:
        return 0.0
    return round(lat_ms[min(len(lat_ms) - 1, int((len(lat_ms) - 1) * p))], 3)

summary = {
    "ok": len(errors) == 0 and non_mono == 0 and searches > 0,
    "reads": reads,
    "searches": searches,
    "minBoundary": 0 if min_b == 10**18 else min_b,
    "maxBoundary": max(0, max_b),
    "nonMonotonic": non_mono,
    "dropSamples": drop_samples,
    "p50Ms": pct(0.5),
    "p95Ms": pct(0.95),
    "p99Ms": pct(0.99),
    "errors": errors,
}
out_path.write_text(json.dumps(summary) + "\n", encoding="utf-8")
sys.exit(0 if summary["ok"] else 1)
"""


def _spawn_py_ro_worker(
    db_path: Path, max_secs: float, out_path: Path, stop_file: Path
) -> subprocess.Popen[str]:
    return subprocess.Popen(
        [sys.executable, "-c", _PY_RO_WORKER_CODE, str(db_path), str(max_secs), str(out_path), str(stop_file)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )


def _spawn_ts_ro_worker(
    db_path: Path, max_secs: float, out_path: Path, stop_file: Path
) -> subprocess.Popen[str] | None:
    if not TS_WORKER_JS.is_file() or NODE_BIN is None:
        assert not REQUIRE_ALL_POLYGLOT, (
            f"Full/soak mode requires compiled TS worker {TS_WORKER_JS} and node binary"
        )
        return None
    env = dict(os.environ)
    env["FATHOMDB_S57_TS_WORKER_DB"] = str(db_path)
    env["FATHOMDB_S57_TS_WORKER_SECS"] = str(max_secs)
    env["FATHOMDB_S57_TS_WORKER_OUT"] = str(out_path)
    env["FATHOMDB_S57_TS_WORKER_STOP_FILE"] = str(stop_file)
    env["FATHOMDB_S57_TS_WORKER_QUERY"] = "polyglot"
    return subprocess.Popen(
        [NODE_BIN, str(TS_WORKER_JS)],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )


def _run_polyglot_workload(
    tmp_path: Path, duration_secs: float, *, sample_interval_secs: float, metric_label: str
) -> None:
    if REQUIRE_ALL_POLYGLOT:
        assert CLI_BIN.is_file(), f"Missing release CLI binary: {CLI_BIN}"
        assert MCP_BIN.is_file(), f"Missing release MCP binary: {MCP_BIN}"
        assert TS_WORKER_JS.is_file(), f"Missing compiled TS worker: {TS_WORKER_JS}"
        assert NODE_BIN is not None, "Missing node binary"

    db_path = tmp_path / "polyglot.sqlite"
    stop_file = tmp_path / "stop.flag"
    py_out = tmp_path / "py_ro.json"
    ts_out = tmp_path / "ts_ro.json"
    exports_dir = tmp_path / "exports"
    backups_dir = tmp_path / "backups"
    exports_dir.mkdir(parents=True, exist_ok=True)
    backups_dir.mkdir(parents=True, exist_ok=True)

    writer = Engine.open(str(db_path), use_default_embedder=False)
    mcp_clients: list[_McpStdioClient] = []
    py_proc: subprocess.Popen[str] | None = None
    ts_proc: subprocess.Popen[str] | None = None
    mcp_errors: list[str] = []
    mcp_lat_ms: list[float] = []
    write_lat_ms: list[float] = []
    search_lat_ms: list[float] = []
    export_lat_ms: list[float] = []
    samples: list[dict[str, Any]] = []
    stop_ev = threading.Event()

    try:
        writer.configure_projections(
            [ProjectionSpec(name="body", roles=frozenset({"searchable"}), fts=True)]
        )
        writer.write(
            [
                {
                    "admin_schema": {
                        "name": "poly_state",
                        "kind": "append_only_log",
                        "schema_json": '{"type":"object","properties":{"step":{"type":"integer"}},"required":["step"]}',
                        "retention_json": "{}",
                    }
                }
            ]
        )
        seed_ops = [
            _canonical_op(
                f"poly-seed-{i:03d}",
                "note",
                f"polyglot alpine watershed baseline anchor {i:03d}",
                f"src:poly-seed-{i:03d}",
                f"rev-pseed-{i:03d}",
                f"sv-pseed-{i:03d}",
            )
            for i in range(10)
        ]
        rcpt = writer.actuate(
            cast(ActuationBatchV1, {"schema_version": 1, "operation_id": "op-poly-seed", "operations": seed_ops})
        )
        assert rcpt.outcome == "committed"
        writer.drain(timeout_s=15)

        # Spawn 2 release fathomdb-mcp RO stdio servers (when MCP_BIN available; hard-required in full/soak).
        mcp_threads: list[threading.Thread] = []
        if MCP_BIN.is_file():
            for idx in range(2):
                cfg_p = tmp_path / f"mcp_ro_{idx}.json"
                cfg_p.write_text(
                    json.dumps(
                        {
                            "stores": {"main": {"path": str(db_path)}},
                            "default_store": "main",
                            "result_format": "structured",
                            "search_mode": "text",
                            "use_default_embedder": False,
                            "idle_timeout_secs": 0,
                        }
                    ),
                    encoding="utf-8",
                )
                client = _McpStdioClient(MCP_BIN, cfg_p)
                client.initialize()
                mcp_clients.append(client)

                def _mcp_loop(c: _McpStdioClient = client, mid: int = idx) -> None:
                    turn = 0
                    while not stop_ev.is_set():
                        t0 = time.perf_counter()
                        try:
                            if turn % 5 == 0:
                                r = c.call("orient", {})
                                assert r.get("isError") is not True, f"orient error: {r}"
                            s = c.call(
                                "search",
                                {
                                    "query": "polyglot",
                                    "kind": "note",
                                    "mode": "text",
                                    "limit": 5,
                                    "freeze": (turn % 2 == 0),
                                },
                            )
                            if s.get("isError") is True:
                                err_code = (
                                    s.get("structuredContent", {})
                                    .get("error", {})
                                    .get("code")
                                )
                                if err_code == "state_drift":
                                    # Expected conflict when concurrent writer commits mid-freeze.
                                    turn += 1
                                    continue
                                raise AssertionError(f"search error: {s}")
                            if turn % 3 == 0:
                                f = c.call("fetch", {"refs": ["l:poly-seed-000"]})
                                assert f.get("isError") is not True, f"fetch error: {f}"
                            if turn % 4 == 0:
                                e = c.call("expand", {"refs": ["l:poly-seed-000"]})
                                assert e.get("isError") is not True, f"expand error: {e}"
                            mcp_lat_ms.append((time.perf_counter() - t0) * 1000.0)
                            turn += 1
                        except Exception as exc:
                            mcp_errors.append(f"mcp-{mid}: {type(exc).__name__}: {exc}")
                            return
                        time.sleep(0.05)

                t = threading.Thread(target=_mcp_loop, daemon=True)
                t.start()
                mcp_threads.append(t)

        # Spawn Python RO child process + Node/TS RO child process.
        py_proc = _spawn_py_ro_worker(db_path, duration_secs + 15.0, py_out, stop_file)
        ts_proc = _spawn_ts_ro_worker(db_path, duration_secs + 15.0, ts_out, stop_file)

        # Continuous writer + periodic erase + periodic backup + periodic CLI safe-export / status / dump-mutations.
        t_start = time.monotonic()
        next_sample = t_start + min(sample_interval_secs, max(1.0, duration_secs / 4.0))
        step = 0
        export_idx = 0
        backup_idx = 0
        erasure_incomplete_retries = 0
        recent_backups: list[Path] = []
        recent_exports: list[Path] = []

        while time.monotonic() - t_start < duration_secs:
            step += 1
            t_w0 = time.perf_counter()
            if step % 3 == 0:
                b_rcpt = writer.actuate(
                    cast(
                        ActuationBatchV1,
                        {
                            "schema_version": 1,
                            "operation_id": f"op-poly-step-{step}",
                            "operations": [
                                _canonical_op(
                                    f"poly-act-{step:05d}",
                                    "note",
                                    f"polyglot live actuated step {step:05d} telemetry",
                                    f"src:poly-act-{step:05d}",
                                    f"rev-pact-{step:05d}",
                                    f"sv-pact-{step:05d}",
                                )
                            ],
                        },
                    )
                )
                assert b_rcpt.outcome == "committed"
            else:
                writer.write(
                    [
                        {
                            "kind": "app_note",
                            "logical_id": f"poly-wr-{step:05d}",
                            "body": f"polyglot live write step {step:05d} telemetry",
                            "source_id": f"src:poly-wr-{step:05d}",
                        },
                        {
                            "op_store": {
                                "collection": "poly_state",
                                "record_key": f"k-{step % 16}",
                                "body": json.dumps({"step": step}),
                            }
                        },
                    ]
                )
            write_lat_ms.append((time.perf_counter() - t_w0) * 1000.0)

            t_s0 = time.perf_counter()
            w_res = writer.search_text_only("polyglot", limit=5)
            assert len(w_res.results) > 0
            search_lat_ms.append((time.perf_counter() - t_s0) * 1000.0)

            if step % 20 == 0:
                writer.drain(timeout_s=15)
                # Periodic erase of an older transient write source.
                # Under 4 concurrent external RO processes, wal_checkpoint(TRUNCATE) may
                # transiently report ErasureIncompleteError (unclassified_external); retry
                # cleanly until external snapshots release and verify completion.
                old_src = f"src:poly-wr-{step - 15:05d}"
                if (step - 15) % 3 != 0 and step > 15:
                    for attempt in range(50):
                        try:
                            writer.erase_source(old_src)
                            break
                        except ErasureIncompleteError as exc:
                            msg = str(exc)
                            assert ("wal_checkpoint" in msg) or ("physical_admission" in msg), (
                                f"unexpected erasure error: {exc}"
                            )
                            erasure_incomplete_retries += 1
                            if attempt == 49:
                                raise
                            time.sleep(0.05)

            if step % 35 == 0 and duration_secs >= 20:
                backup_idx += 1
                bk_file = backups_dir / f"b-{backup_idx:04d}.sqlite"
                writer.backup(bk_file)
                recent_backups.append(bk_file)
                if len(recent_backups) > 2:
                    old_bk = recent_backups.pop(0)
                    old_bk.unlink(missing_ok=True)
                    Path(f"{old_bk}.sha256").unlink(missing_ok=True)

            if CLI_BIN.is_file() and (step == 5 or step % 40 == 0):
                export_idx += 1
                exp_file = exports_dir / f"e-{export_idx:04d}.sqlite"
                t_e0 = time.perf_counter()
                rc_exp, _ = _run_cli_json(["doctor", "safe-export", str(exp_file), "--json", str(db_path)])
                export_lat_ms.append((time.perf_counter() - t_e0) * 1000.0)
                assert rc_exp == 0, f"safe-export failed rc={rc_exp}"
                rc_ver, ver_json = _run_cli_json(["doctor", "verify-export", "--json", str(exp_file)])
                assert rc_ver == 0 and ver_json.get("status") == "ok", ver_json
                recent_exports.append(exp_file)
                if len(recent_exports) > 2:
                    old_exp = recent_exports.pop(0)
                    old_exp.unlink(missing_ok=True)
                    Path(f"{old_exp}.manifest.json").unlink(missing_ok=True)

                rc_st, st_json = _run_cli_json(["doctor", "status", "--json", str(db_path)])
                assert rc_st == 0 and "wal_bytes" in st_json, st_json

                rc_dm, dm_json = _run_cli_json(
                    ["doctor", "dump-mutations", "--json", "poly_state", str(db_path)]
                )
                assert rc_dm == 0 and dm_json.get("verb") == "dump-mutations", dm_json

            now = time.monotonic()
            if now >= next_sample:
                wal_path = Path(f"{db_path}-wal")
                wal_bytes = wal_path.stat().st_size if wal_path.exists() else 0
                sample: dict[str, Any] = {
                    "elapsed_s": round(now - t_start, 1),
                    "step": step,
                    "wal_bytes": wal_bytes,
                    "writer": _proc_stats(os.getpid()),
                    "mcp": [_proc_stats(c.pid) for c in mcp_clients],
                }
                samples.append(sample)
                assert wal_bytes < 64 * 1024 * 1024, f"WAL exceeded 64 MiB during soak: {wal_bytes}"
                for m_idx, ms in enumerate(sample["mcp"]):
                    assert ms["fds"] <= 128, f"MCP-{m_idx} FD leak: {ms}"
                assert sample["writer"]["fds"] <= 128, f"Writer FD leak: {sample['writer']}"
                next_sample = now + sample_interval_secs

            time.sleep(0.02)

        # Signal all readers to stop cleanly.
        stop_ev.set()
        stop_file.write_text("stop\n", encoding="utf-8")

        for t in mcp_threads:
            t.join(timeout=20)
        for c in mcp_clients:
            rc = c.close()
            assert rc == 0, f"fathomdb-mcp exited non-zero: {rc}"
        mcp_clients.clear()

        assert not mcp_errors, f"MCP errors during polyglot run: {mcp_errors}"

        py_rc = py_proc.wait(timeout=30)
        py_stderr = py_proc.stderr.read() if py_proc.stderr else ""
        py_summary = json.loads(py_out.read_text(encoding="utf-8")) if py_out.is_file() else None
        assert py_rc == 0, f"Python RO worker failed rc={py_rc} summary={py_summary} stderr={py_stderr}"
        assert py_summary is not None and py_summary["ok"] is True, py_summary
        assert py_summary["maxBoundary"] >= py_summary["minBoundary"]

        ts_summary: dict[str, Any] | None = None
        if ts_proc is not None:
            ts_rc = ts_proc.wait(timeout=30)
            ts_stderr = ts_proc.stderr.read() if ts_proc.stderr else ""
            ts_summary = (
                cast(dict[str, Any], json.loads(ts_out.read_text(encoding="utf-8")))
                if ts_out.is_file()
                else None
            )
            assert ts_rc == 0, f"TS RO worker failed rc={ts_rc} summary={ts_summary} stderr={ts_stderr}"
            assert ts_summary is not None
            assert ts_summary["ok"] is True, ts_summary
            assert ts_summary["maxBoundary"] >= ts_summary["minBoundary"]

        writer.drain(timeout_s=30)

        # RSS stability bound check (when >= 3 samples collected).
        if len(samples) >= 3:
            baseline_writer_rss = samples[0]["writer"]["rss_mib"]
            final_third = samples[-(max(1, len(samples) // 3)):]
            med_final_writer = statistics.median(s["writer"]["rss_mib"] for s in final_third)
            assert med_final_writer <= baseline_writer_rss * 2.0 + 128.0, (
                f"Writer RSS drift: baseline={baseline_writer_rss} MiB, final_third_med={med_final_writer} MiB"
            )
            for m_idx in range(len(samples[0]["mcp"])):
                base_m = samples[0]["mcp"][m_idx]["rss_mib"]
                med_m = statistics.median(s["mcp"][m_idx]["rss_mib"] for s in final_third)
                assert med_m <= base_m * 2.0 + 128.0, (
                    f"MCP-{m_idx} RSS drift: baseline={base_m} MiB, final_third_med={med_m} MiB"
                )

        _record_metric(
            metric_label,
            {
                "duration_secs": round(time.monotonic() - t_start, 2),
                "writer_steps": step,
                "exports_verified": export_idx,
                "backups_created": backup_idx,
                "erasure_incomplete_retries": erasure_incomplete_retries,
                "write_latency_ms": {
                    "p50": _pct(write_lat_ms, 0.5),
                    "p95": _pct(write_lat_ms, 0.95),
                    "p99": _pct(write_lat_ms, 0.99),
                },
                "search_latency_ms": {
                    "p50": _pct(search_lat_ms, 0.5),
                    "p95": _pct(search_lat_ms, 0.95),
                    "p99": _pct(search_lat_ms, 0.99),
                },
                "mcp_stdio_latency_ms": {
                    "p50": _pct(mcp_lat_ms, 0.5),
                    "p95": _pct(mcp_lat_ms, 0.95),
                    "p99": _pct(mcp_lat_ms, 0.99),
                    "calls": len(mcp_lat_ms),
                },
                "safe_export_latency_ms": {
                    "p50": _pct(export_lat_ms, 0.5),
                    "p95": _pct(export_lat_ms, 0.95),
                    "p99": _pct(export_lat_ms, 0.99),
                },
                "py_ro": py_summary,
                "ts_ro": ts_summary,
                "samples": samples,
            },
        )
    finally:
        stop_ev.set()
        stop_file.write_text("stop\n", encoding="utf-8")
        for c in mcp_clients:
            c.close()
        for p in (py_proc, ts_proc):
            if p is not None and p.poll() is None:
                p.kill()
                p.wait(timeout=5)
        writer.close()

    # Post-run offline unbounded DPI verification on live DB and last safe-export.
    if CLI_BIN.is_file():
        rc_dpi, dpi_json = _run_cli_json(
            ["doctor", "data-plane-integrity", "--unbounded", "--json", str(db_path)]
        )
        assert rc_dpi == 0 and dpi_json["status"] == "clean", dpi_json
        assert len(dpi_json["report"]["findings"]) == 0
        for exp_file in sorted(exports_dir.glob("*.sqlite")):
            rc_e, e_json = _run_cli_json(
                ["doctor", "data-plane-integrity", "--unbounded", "--json", str(exp_file)]
            )
            assert rc_e == 0 and e_json["status"] == "clean", e_json


def test_e57_3_polyglot_live_stack(tmp_path: Path) -> None:
    """E57-3: 6+ simultaneous OS processes against one live database."""
    _run_polyglot_workload(
        tmp_path,
        duration_secs=15.0 if FULL_MODE else 6.0,
        sample_interval_secs=5.0 if FULL_MODE else 3.0,
        metric_label="e57_3_polyglot_live_stack",
    )


_SHIPPER_CODE = r"""
import sqlite3, sys, time
from pathlib import Path

db_path = sys.argv[1]
ready_file = Path(sys.argv[2])
release_file = Path(sys.argv[3])
wal_path = Path(f"{db_path}-wal")

def wal_salt():
    if not wal_path.is_file() or wal_path.stat().st_size < 24:
        return ""
    data = wal_path.read_bytes()[:24]
    return data[16:24].hex()

con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, isolation_level=None)
try:
    con.execute("BEGIN DEFERRED")
    con.execute("SELECT count(*) FROM canonical_nodes").fetchone()
    ready_file.write_text(wal_salt() + "\n", encoding="utf-8")
    while not release_file.exists():
        time.sleep(0.05)
    con.execute("COMMIT")
finally:
    con.close()
"""


def test_e57_4_stage1_replication_stalled_replicator_and_gdpr_runbook(tmp_path: Path) -> None:
    """E57-4: Stage 1 ExternalLitestream + ExplicitMaintenance, stalled replicator
    warning (> 64 MiB in FULL_MODE; threshold parity in CI mode), and full GDPR
    erasure runbook with external SQLite BEGIN DEFERRED shipper."""
    litestream_path = shutil.which("litestream")
    db_path = tmp_path / "stage1_gdpr.sqlite"
    cfg = EngineConfig(
        physical_erasure_policy="explicit_maintenance",
        wal_replication_mode="external_litestream",
        scope_policy=ScopePolicy.single("tenant-s1"),
    )
    engine = Engine.open(str(db_path), config=cfg, use_default_embedder=False)
    shipper_proc: subprocess.Popen[str] | None = None
    try:
        canary_marker = "CANARY_STAGE1_GDPR_PII_773419"
        survivor_body = "Stage 1 survivor canonical document verbatim checksum check"
        survivor_sha = _sha256(survivor_body)

        engine.write(
            [
                {
                    "kind": "doc",
                    "logical_id": "s1-survivor",
                    "body": survivor_body,
                    "source_id": "src:s1-keep",
                },
                {
                    "kind": "doc",
                    "logical_id": "s1-canary",
                    "body": f"Confidential record {canary_marker} " + ("c" * 4096),
                    "source_id": "src:s1-erase",
                },
            ]
        )
        engine.drain(timeout_s=15)

        # Launch external SQLite BEGIN DEFERRED WAL shipper holding a real read pin.
        ready_file = tmp_path / "shipper_ready.txt"
        release_file = tmp_path / "shipper_release.txt"
        shipper_proc = subprocess.Popen(
            [sys.executable, "-c", _SHIPPER_CODE, str(db_path), str(ready_file), str(release_file)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        deadline = time.monotonic() + 15.0
        while not ready_file.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
        assert ready_file.exists(), "external WAL shipper did not pin WAL in time"
        salt_before = ready_file.read_text(encoding="utf-8").strip()

        # Grow pinned WAL: >= 64 MiB under FULL_MODE (proving Engine.status().wal_growth_warning == True),
        # smaller under fast CI mode (proving exact wal_bytes parity + CLI --wal-warn-bytes warning).
        if FULL_MODE:
            pad_64k = "w" * (64 * 1024)
            # ~1,100 * 64 KiB ~= 70 MiB pinned in -wal!
            for batch_i in range(22):
                rows = [
                    {
                        "kind": "doc",
                        "logical_id": f"s1-walpad-{batch_i:02d}-{j:02d}",
                        "body": f"walpad {batch_i}-{j} {pad_64k}",
                        "source_id": "src:s1-walpad",
                    }
                    for j in range(50)
                ]
                engine.write(rows)
        else:
            engine.write(
                [
                    {
                        "kind": "doc",
                        "logical_id": f"s1-walpad-ci-{j:02d}",
                        "body": f"walpad ci {j} " + ("w" * 16_384),
                        "source_id": "src:s1-walpad",
                    }
                    for j in range(20)
                ]
            )

        st = engine.status()
        assert st.wal_exists is True and st.wal_bytes > 0
        assert st.wal_warning_threshold_bytes == 67_108_864
        if FULL_MODE:
            assert st.wal_bytes >= 67_108_864, f"expected pinned WAL >= 64 MiB, got {st.wal_bytes}"
            assert st.wal_growth_warning is True

        if CLI_BIN.is_file():
            custom_thresh = str(max(1024, st.wal_bytes - 1024))
            rc_st, cli_st = _run_cli_json(
                ["doctor", "status", "--json", "--wal-warn-bytes", custom_thresh, str(db_path)]
            )
            assert rc_st == 0, cli_st
            assert cli_st["wal_bytes"] == st.wal_bytes
            assert cli_st["status"] == "warning"
            assert cli_st["wal_growth_warning"] is True

        # Queue canary erasure via ExplicitMaintenance TypedDict contract.
        idem_key = hashlib.sha256(b"s57-e57-4-gdpr-canary").hexdigest()[:32]
        maint = engine.begin_erasure_maintenance(10_000)
        try:
            q = maint.queue_physical_erasure(
                {"kind": "source_all_at_cut", "source_id": "src:s1-erase"},
                idem_key,
            )
            assert q["outcome"] == "accepted", q
            ticket = q["ticket"]

            # Attempt completion while external shipper still holds WAL pin -> incomplete wal_checkpoint!
            inc = maint.complete_physical_erasure(ticket)
            assert inc["outcome"] == "incomplete", inc
            assert inc["status"]["blocker"] == "wal_checkpoint", inc

            # Positive control: canary bytes are still present in pinned -wal and WAL salt unchanged.
            wal_path = Path(f"{db_path}-wal")
            assert canary_marker.encode("utf-8") in wal_path.read_bytes()
            salt_pinned = wal_path.read_bytes()[16:24].hex()
            assert salt_pinned == salt_before

            # Pause external shipper cleanly, then re-run complete_physical_erasure -> complete!
            release_file.write_text("release\n", encoding="utf-8")
            assert shipper_proc.wait(timeout=15) == 0
            shipper_proc = None

            done = maint.complete_physical_erasure(ticket)
            assert done["outcome"] == "complete", done
        finally:
            maint.close()

        # Verify 0 canary bytes across [main, -wal, subsequent Engine.backup, CLI doctor safe-export].
        backup_path = tmp_path / "post_gdpr_backup.sqlite"
        engine.backup(backup_path)
        scan_paths = [db_path, Path(f"{db_path}-wal"), backup_path]
        if CLI_BIN.is_file():
            exp_path = tmp_path / "post_gdpr_export.sqlite"
            rc_e, _ = _run_cli_json(["doctor", "safe-export", str(exp_path), "--json", str(db_path)])
            assert rc_e == 0
            scan_paths.append(exp_path)

        for p in scan_paths:
            if p.is_file():
                assert canary_marker.encode("utf-8") not in p.read_bytes(), (
                    f"canary bytes leaked in {p} after GDPR TRUNCATE"
                )

        # Resume shipper on fresh post-erasure WAL salt and verify 100% survivor SHA-256 parity.
        engine.write(
            [
                {
                    "kind": "doc",
                    "logical_id": "s1-post-erasure-write",
                    "body": "post erasure fresh WAL salt probe",
                    "source_id": "src:s1-post",
                }
            ]
        )
        wal_after_bytes = Path(f"{db_path}-wal").read_bytes()
        salt_after = wal_after_bytes[16:24].hex() if len(wal_after_bytes) >= 24 else ""
        assert salt_after != salt_before, "post-erasure WAL salt should advance after TRUNCATE"

        ready2 = tmp_path / "shipper2_ready.txt"
        rel2 = tmp_path / "shipper2_release.txt"
        shipper2 = subprocess.Popen(
            [sys.executable, "-c", _SHIPPER_CODE, str(db_path), str(ready2), str(rel2)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        rel2.write_text("release\n", encoding="utf-8")
        assert shipper2.wait(timeout=15) == 0

        surv = read.get(engine, "s1-survivor")
        assert surv is not None and _sha256(surv.body) == survivor_sha

        _record_metric(
            "e57_4_stage1_gdpr",
            {
                "litestream_cli_present": litestream_path is not None,
                "litestream_note": (
                    str(litestream_path)
                    if litestream_path is not None
                    else "litestream CLI absent on host, covered by real external SQLite BEGIN DEFERRED shipper"
                ),
                "pinned_wal_bytes": st.wal_bytes,
                "wal_growth_warning": st.wal_growth_warning,
                "salt_before": salt_before,
                "salt_after": salt_after,
            },
        )
    finally:
        if shipper_proc is not None and shipper_proc.poll() is None:
            shipper_proc.kill()
            shipper_proc.wait(timeout=5)
        engine.close()


_SIGKILL_WRITER_CODE = r"""
import sys, time
from pathlib import Path
from fathomdb import Engine, EngineConfig

db_path = sys.argv[1]
sync_mode = sys.argv[2]
ack_path = Path(sys.argv[3])

eng = Engine.open(db_path, config=EngineConfig(sync_mode=sync_mode), use_default_embedder=False)
with ack_path.open("a", encoding="utf-8") as af:
    for seq in range(1, 2000):
        eng.write([
            {
                "kind": "doc",
                "logical_id": f"sk-{seq:05d}",
                "body": f"sigkill chaos {sync_mode} payload {seq:05d}",
                "source_id": f"src:sk-{seq:05d}",
            }
        ])
        af.write(f"{seq}\n")
        af.flush()
        if seq % 15 == 0 and seq > 15:
            eng.erase_source(f"src:sk-{seq - 10:05d}")
"""


def test_e57_5_sigkill_chaos_mcp_contention_0555_and_offline_exclusion(tmp_path: Path) -> None:
    """E57-5: Repeated SIGKILL chaos under Normal & Full sync modes, MCP tight
    admission_cap/deadline/idle_timeout contention, 0555 read-only mount checks,
    and offline CLI exit-71 exclusion when .lock or .rlock is held."""
    # 1. Repeated SIGKILL chaos across Normal and Full sync modes.
    for sync_mode in ("normal", "full"):
        db_path = tmp_path / f"sigkill_{sync_mode}.sqlite"
        ack_path = tmp_path / f"acks_{sync_mode}.txt"
        seed = Engine.open(str(db_path), config=EngineConfig(sync_mode=sync_mode), use_default_embedder=False)
        seed.write([{"kind": "doc", "logical_id": "sk-base", "body": "base", "source_id": "src:base"}])
        seed.drain(timeout_s=10)
        seed.close()

        for _round in range(2):
            ack_path.write_text("", encoding="utf-8")
            proc = subprocess.Popen(
                [sys.executable, "-c", _SIGKILL_WRITER_CODE, str(db_path), sync_mode, str(ack_path)],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            deadline = time.monotonic() + 20.0
            while time.monotonic() < deadline:
                if len(ack_path.read_text(encoding="utf-8").splitlines()) >= 12:
                    break
                time.sleep(0.01)
            proc.send_signal(signal.SIGKILL)
            proc.wait(timeout=10)

            acked = [
                int(line.strip())
                for line in ack_path.read_text(encoding="utf-8").splitlines()
                if line.strip().isdigit()
            ]
            assert len(acked) >= 12

            # Verify open_readonly + writable reopen recover cleanly.
            ro = Engine.open_readonly(str(db_path), use_default_embedder=False)
            try:
                assert read.get(ro, "sk-base") is not None
            finally:
                ro.close()

            rw = Engine.open(str(db_path), config=EngineConfig(sync_mode=sync_mode), use_default_embedder=False)
            try:
                assert read.get(rw, "sk-base") is not None
                if sync_mode == "full":
                    # Check latest ACK'd non-erased rows survived SIGKILL.
                    latest = max(acked)
                    assert read.get(rw, f"sk-{latest:05d}") is not None
                rw.drain(timeout_s=15)
            finally:
                rw.close()

        if CLI_BIN.is_file():
            rc_rec, _ = _run_cli_json(
                ["recover", "--accept-data-loss", "--complete-erasures", "--json", str(db_path)]
            )
            assert rc_rec in (0, 64)
            rc_chk, chk_json = _run_cli_json(
                ["doctor", "check-integrity", "--full", "--json", str(db_path)]
            )
            assert rc_chk == 0, chk_json
            rc_dpi, dpi_json = _run_cli_json(
                ["doctor", "data-plane-integrity", "--unbounded", "--json", str(db_path)]
            )
            assert rc_dpi == 0 and dpi_json["status"] == "clean", dpi_json

    # 2. MCP tight admission_cap=2, call_deadline_ms, idle_timeout_secs=1 contention.
    if MCP_BIN.is_file():
        db_a = tmp_path / "mcp_cont_a.sqlite"
        db_b = tmp_path / "mcp_cont_b.sqlite"
        for p, tok in ((db_a, "alpha_contention"), (db_b, "beta_contention")):
            e = Engine.open(str(p), use_default_embedder=False)
            e.write([{"kind": "note", "logical_id": f"n-{tok}", "body": f"{tok} document", "source_id": "src:c"}])
            e.drain(timeout_s=10)
            e.close()

        cfg_p = tmp_path / "mcp_contention.json"
        cfg_p.write_text(
            json.dumps(
                {
                    "stores": {
                        "a": {"path": str(db_a)},
                        "b": {"path": str(db_b)},
                    },
                    "default_store": "a",
                    "result_format": "structured",
                    "search_mode": "text",
                    "use_default_embedder": False,
                    "admission_cap": 2,
                    "call_deadline_ms": 5000,
                    "idle_timeout_secs": 1,
                }
            ),
            encoding="utf-8",
        )
        client = _McpStdioClient(MCP_BIN, cfg_p)
        try:
            client.initialize()
            # Pipeline 24 requests alternating across stores a and b, then sleep > idle_timeout_secs to trigger eviction.
            for i in range(24):
                st_name = "a" if i % 2 == 0 else "b"
                q = "alpha_contention" if st_name == "a" else "beta_contention"
                res = client.call("search", {"store": st_name, "query": q, "mode": "text"})
                assert res.get("isError") is not True, res
            time.sleep(1.5)
            # Re-query after idle eviction -> clean reopen!
            post_evict = client.call("search", {"store": "a", "query": "alpha_contention", "mode": "text"})
            assert post_evict.get("isError") is not True, post_evict
            stats = _proc_stats(client.pid)
            assert stats["fds"] <= 128, f"MCP contention FD leak: {stats}"
        finally:
            assert client.close() == 0

    # 3. 0555 read-only mount checks (clean opens via immutable=1; non-empty WAL fails closed).
    ro_dir = tmp_path / "ro_mount"
    ro_dir.mkdir()
    clean_db = ro_dir / "clean.sqlite"
    dirty_wal_db = ro_dir / "dirty_wal.sqlite"

    e1 = Engine.open(str(clean_db), use_default_embedder=False)
    e1.write([{"kind": "doc", "logical_id": "ro-clean-1", "body": "immutable clean", "source_id": "src:ro1"}])
    e1.drain(timeout_s=10)
    e1.close()

    e2 = Engine.open(str(dirty_wal_db), use_default_embedder=False)
    e2.write([{"kind": "doc", "logical_id": "ro-dirty-1", "body": "x" * 4096, "source_id": "src:ro2"}])
    # Copy active DB + non-empty -wal before close to simulate uncheckpointed WAL on RO mount.
    wal_bytes_saved = Path(f"{dirty_wal_db}-wal").read_bytes() if Path(f"{dirty_wal_db}-wal").exists() else b""
    e2.close()
    if wal_bytes_saved:
        Path(f"{dirty_wal_db}-wal").write_bytes(wal_bytes_saved)

    try:
        os.chmod(clean_db, 0o444)
        os.chmod(dirty_wal_db, 0o444)
        os.chmod(ro_dir, 0o555)

        ro_clean = Engine.open_readonly(str(clean_db), use_default_embedder=False)
        try:
            got = read.get(ro_clean, "ro-clean-1")
            assert got is not None and got.body == "immutable clean"
        finally:
            ro_clean.close()

        if wal_bytes_saved:
            with pytest.raises(Exception):
                Engine.open_readonly(str(dirty_wal_db), use_default_embedder=False)
    finally:
        os.chmod(ro_dir, 0o755)
        os.chmod(clean_db, 0o644)
        os.chmod(dirty_wal_db, 0o644)

    # 4. Offline CLI exclusion (exit 71) when .lock or .rlock is held.
    if CLI_BIN.is_file():
        excl_db = tmp_path / "offline_excl.sqlite"
        backup_dir = tmp_path / "excl_backups"
        e_init = Engine.open(str(excl_db), use_default_embedder=False)
        e_init.write([{"kind": "doc", "logical_id": "ex-1", "body": "excl", "source_id": "src:ex"}])
        e_init.close()

        for holder_kind in ("writer_lock", "reader_rlock"):
            holder = (
                Engine.open(str(excl_db), use_default_embedder=False)
                if holder_kind == "writer_lock"
                else Engine.open_readonly(str(excl_db), use_default_embedder=False)
            )
            try:
                for argv in (
                    ["doctor", "compact", "--json", str(excl_db)],
                    ["migrate", "--backup-dir", str(backup_dir), "--json", str(excl_db)],
                    ["recover", "--accept-data-loss", "--complete-erasures", "--json", str(excl_db)],
                    ["doctor", "data-plane-integrity", "--json", str(excl_db)],
                    ["doctor", "check-integrity", "--json", str(excl_db)],
                ):
                    rc, payload = _run_cli_json(argv)
                    assert rc == 71, f"offline verb {argv[0:2]} under {holder_kind} expected exit 71, got {rc}: {payload}"
            finally:
                holder.close()


def test_e57_7_sustained_mixed_load_and_mcp_stdio_soak(tmp_path: Path) -> None:
    """E57-7: Sustained mixed-load + MCP stdio soak (default CI 10 s; campaign 600 s)."""
    _run_polyglot_workload(
        tmp_path,
        duration_secs=float(SOAK_SECS),
        sample_interval_secs=30.0 if SOAK_SECS >= 60 else 3.0,
        metric_label="e57_7_sustained_soak",
    )
