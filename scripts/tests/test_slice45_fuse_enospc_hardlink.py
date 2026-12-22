#!/usr/bin/env python3
"""Slice 45 Items 2 & 4: Unprivileged userspace /dev/fuse ENOSPC & non-hard_link harness.

Zero external dependencies: uses Python stdlib + ctypes + /usr/bin/fusermount3
over _FUSE_COMMFD to mount a passthrough FUSE v7 filesystem with per-subpath
fault injection:
  - Item 2 (ENOSPC):
      * fathomdb migrate statvfs preflight rejection
      * fathomdb migrate mid-write/DDL ENOSPC (statvfs passes, write fails)
      * Engine::backup() ENOSPC fail-closed cleanup (via slice45_hardening_fuse)
      * fathomdb export ENOSPC fail-closed cleanup
      * fathomdb import ENOSPC fail-closed cleanup
  - Item 4 (Non-hard_link fallback):
      * FUSE_LINK -> EPERM during Engine::backup()
      * FUSE_LINK -> EOPNOTSUPP during Engine::backup()
"""

from __future__ import annotations

import errno
import json
import os
import platform
import shutil
import socket
import sqlite3
import stat
import struct
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
FUSERMOUNT3 = Path("/usr/bin/fusermount3")
DEV_FUSE = Path("/dev/fuse")
GOLDEN_V39 = REPO_ROOT / "dev/fixtures/golden-0.8.32-schema39.sqlite"

# Linux FUSE v7 constants & opcodes
FUSE_KERNEL_VERSION = 7
FUSE_KERNEL_MINOR_VERSION = 31

FUSE_LOOKUP = 1
FUSE_FORGET = 2
FUSE_GETATTR = 3
FUSE_SETATTR = 4
FUSE_READLINK = 5
FUSE_SYMLINK = 6
FUSE_MKNOD = 8
FUSE_MKDIR = 9
FUSE_UNLINK = 10
FUSE_RMDIR = 11
FUSE_RENAME = 12
FUSE_LINK = 13
FUSE_OPEN = 14
FUSE_READ = 15
FUSE_WRITE = 16
FUSE_STATFS = 17
FUSE_RELEASE = 18
FUSE_FSYNC = 20
FUSE_SETXATTR = 21
FUSE_GETXATTR = 22
FUSE_LISTXATTR = 23
FUSE_REMOVEXATTR = 24
FUSE_FLUSH = 25
FUSE_INIT = 26
FUSE_OPENDIR = 27
FUSE_READDIR = 28
FUSE_RELEASEDIR = 29
FUSE_FSYNCDIR = 30
FUSE_ACCESS = 34
FUSE_CREATE = 35
FUSE_DESTROY = 38
FUSE_IOCTL = 39
FUSE_BATCH_FORGET = 42
FUSE_FALLOCATE = 43
FUSE_RENAME2 = 45
FUSE_LSEEK = 46

FATTR_MODE = 1 << 0
FATTR_UID = 1 << 1
FATTR_GID = 1 << 2
FATTR_SIZE = 1 << 3
FATTR_ATIME = 1 << 4
FATTR_MTIME = 1 << 5

# Struct formats (little-endian 64-bit Linux)
IN_HEADER_FMT = "<IIQQIIII"
IN_HEADER_SIZE = struct.calcsize(IN_HEADER_FMT)  # 40
OUT_HEADER_FMT = "<IiQ"
ATTR_FMT = "<QQQQQQIIIIIIIIII"  # 88 bytes
ENTRY_OUT_FMT = "<QQQQII" + ATTR_FMT[1:]  # 128 bytes
ATTR_OUT_FMT = "<QII" + ATTR_FMT[1:]  # 104 bytes
OPEN_OUT_FMT = "<QII"  # 16 bytes
WRITE_OUT_FMT = "<II"  # 8 bytes
STATFS_OUT_FMT = "<QQQQQIIIIIIIIII"  # 80 bytes
INIT_IN_FMT = "<IIII"
INIT_OUT_FMT = "<IIIIHHIIHHIIIIIIII"  # 64 bytes
DIRENT_HDR_FMT = "<QQII"  # 24 bytes


def _pack_attr(st: os.stat_result, ino_override: int | None = None) -> tuple[int, ...]:
    ino = ino_override if ino_override is not None else st.st_ino
    atime_s = int(st.st_atime)
    mtime_s = int(st.st_mtime)
    ctime_s = int(st.st_ctime)
    atime_ns = int(st.st_atime_ns % 1_000_000_000)
    mtime_ns = int(st.st_mtime_ns % 1_000_000_000)
    ctime_ns = int(st.st_ctime_ns % 1_000_000_000)
    return (
        ino,
        st.st_size,
        st.st_blocks,
        atime_s,
        mtime_s,
        ctime_s,
        atime_ns,
        mtime_ns,
        ctime_ns,
        st.st_mode,
        st.st_nlink,
        st.st_uid,
        st.st_gid,
        st.st_rdev,
        4096,
        0,
    )


def _pack_entry_out(nodeid: int, st: os.stat_result) -> bytes:
    return struct.pack(
        ENTRY_OUT_FMT,
        nodeid,
        1,  # generation
        0,  # entry_valid (no stale cache)
        0,  # attr_valid
        0,
        0,
        *_pack_attr(st, ino_override=nodeid),
    )


def _pack_attr_out(nodeid: int, st: os.stat_result) -> bytes:
    return struct.pack(
        ATTR_OUT_FMT,
        0,  # attr_valid
        0,  # attr_valid_nsec
        0,  # dummy
        *_pack_attr(st, ino_override=nodeid),
    )


def _dirent_type(mode: int) -> int:
    if stat.S_ISDIR(mode):
        return 4  # DT_DIR
    if stat.S_ISLNK(mode):
        return 10  # DT_LNK
    return 8  # DT_REG


class PassthroughFuseDaemon:
    """Minimal single-threaded passthrough FUSE v7 daemon with subpath fault rules."""

    def __init__(self, backing_dir: Path, mount_dir: Path) -> None:
        self.backing_dir = backing_dir.resolve()
        self.mount_dir = mount_dir.resolve()
        self._lock = threading.Lock()
        self._next_nodeid = 2
        self._nodeid_to_rel: dict[int, Path] = {1: Path(".")}
        self._rel_to_nodeid: dict[Path, int] = {Path("."): 1}
        self._next_fh = 1
        self._open_files: dict[int, tuple[int, Path]] = {}
        self._open_dirs: dict[int, Path] = {}
        self._fuse_fd: int | None = None
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self.link_calls: dict[str, int] = {}

    def _get_nodeid(self, rel: Path) -> int:
        with self._lock:
            existing = self._rel_to_nodeid.get(rel)
            if existing is not None:
                return existing
            nid = self._next_nodeid
            self._next_nodeid += 1
            self._rel_to_nodeid[rel] = nid
            self._nodeid_to_rel[nid] = rel
            return nid

    def _drop_nodeid(self, rel: Path) -> None:
        with self._lock:
            nid = self._rel_to_nodeid.pop(rel, None)
            if nid is not None:
                self._nodeid_to_rel.pop(nid, None)

    def _rename_nodeid(self, old_rel: Path, new_rel: Path) -> None:
        with self._lock:
            replaced_nid = self._rel_to_nodeid.pop(new_rel, None)
            if replaced_nid is not None:
                self._nodeid_to_rel.pop(replaced_nid, None)
            moved: list[tuple[Path, Path, int]] = []
            for p, nid in list(self._rel_to_nodeid.items()):
                if p == old_rel:
                    moved.append((p, new_rel, nid))
                elif p.is_relative_to(old_rel):
                    moved.append((p, new_rel / p.relative_to(old_rel), nid))
            for src_p, _dst_p, _nid in moved:
                self._rel_to_nodeid.pop(src_p, None)
            for _src_p, dst_p, nid in moved:
                self._rel_to_nodeid[dst_p] = nid
                self._nodeid_to_rel[nid] = dst_p

    def _real_path(self, nodeid: int) -> Path:
        with self._lock:
            rel = self._nodeid_to_rel.get(nodeid)
        if rel is None:
            raise FileNotFoundError(errno.ENOENT, "unknown nodeid", str(nodeid))
        return self.backing_dir if rel == Path(".") else self.backing_dir / rel

    def _rel_path(self, nodeid: int) -> Path:
        with self._lock:
            rel = self._nodeid_to_rel.get(nodeid)
        if rel is None:
            raise FileNotFoundError(errno.ENOENT, "unknown nodeid", str(nodeid))
        return rel

    @staticmethod
    def _fault_zone(rel: Path) -> str:
        parts = rel.parts
        return parts[0] if parts else ""

    def mount(self) -> None:
        parent_sock, child_sock = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        try:
            env = dict(os.environ)
            env["_FUSE_COMMFD"] = str(child_sock.fileno())
            proc = subprocess.run(
                [str(FUSERMOUNT3), "-o", "fsname=slice45fuse", str(self.mount_dir)],
                env=env,
                pass_fds=(child_sock.fileno(),),
                capture_output=True,
                text=True,
                check=False,
            )
            if proc.returncode != 0:
                raise RuntimeError(f"fusermount3 failed ({proc.returncode}): {proc.stderr.strip()}")
            _msg, ancdata, _flags, _addr = parent_sock.recvmsg(1024, socket.CMSG_SPACE(4))
            fuse_fd: int | None = None
            for cmsg_level, cmsg_type, cmsg_data in ancdata:
                if cmsg_level == socket.SOL_SOCKET and cmsg_type == socket.SCM_RIGHTS:
                    fuse_fd = struct.unpack("i", cmsg_data[:4])[0]
                    break
            if fuse_fd is None:
                raise RuntimeError("did not receive /dev/fuse fd from fusermount3")
            self._fuse_fd = fuse_fd
        finally:
            parent_sock.close()
            child_sock.close()

        self._thread = threading.Thread(target=self._serve_loop, daemon=True)
        self._thread.start()

    def unmount(self) -> None:
        self._stop.set()
        subprocess.run(
            [str(FUSERMOUNT3), "-u", "-z", str(self.mount_dir)],
            capture_output=True,
            check=False,
        )
        if self._fuse_fd is not None:
            try:
                os.close(self._fuse_fd)
            except OSError:
                pass
            self._fuse_fd = None
        if self._thread is not None:
            self._thread.join(timeout=3.0)

    def _reply(self, unique: int, err: int, payload: bytes = b"") -> None:
        assert self._fuse_fd is not None
        header = struct.pack(OUT_HEADER_FMT, 16 + len(payload), -err if err > 0 else err, unique)
        try:
            os.write(self._fuse_fd, header + payload)
        except OSError as exc:
            if exc.errno != errno.ENOENT:
                raise

    def _serve_loop(self) -> None:
        assert self._fuse_fd is not None
        buf_size = 262144
        while not self._stop.is_set():
            try:
                data = os.read(self._fuse_fd, buf_size)
            except OSError as exc:
                if exc.errno in (errno.EINTR, errno.EAGAIN):
                    continue
                break
            if len(data) < IN_HEADER_SIZE:
                continue
            _length, opcode, unique, nodeid, _uid, _gid, _pid, _pad = struct.unpack_from(
                IN_HEADER_FMT, data, 0
            )
            body = data[IN_HEADER_SIZE:]
            try:
                self._dispatch(opcode, unique, nodeid, body)
            except OSError as exc:
                self._reply(unique, exc.errno or errno.EIO)
            except Exception:
                self._reply(unique, errno.EIO)

    def _dispatch(self, opcode: int, unique: int, nodeid: int, body: bytes) -> None:
        if opcode in (FUSE_FORGET, FUSE_BATCH_FORGET):
            return
        if opcode == FUSE_DESTROY:
            self._reply(unique, 0)
            return
        if opcode == FUSE_INIT:
            major, minor, max_readahead, flags = struct.unpack_from(INIT_IN_FMT, body, 0)
            out_minor = min(minor, FUSE_KERNEL_MINOR_VERSION)
            payload = struct.pack(
                INIT_OUT_FMT,
                FUSE_KERNEL_VERSION,
                out_minor,
                min(max_readahead, 131072),
                flags & 0,  # keep capabilities minimal/deterministic
                16,  # max_background
                12,  # congestion_threshold
                131072,  # max_write
                1,  # time_gran
                32,  # max_pages
                0,  # map_alignment
                0,  # flags2
                0, 0, 0, 0, 0, 0, 0,
            )
            self._reply(unique, 0, payload)
            return

        if opcode == FUSE_LOOKUP:
            name = body.split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            child_real = self.backing_dir / child_rel
            st = os.lstat(child_real)
            child_nid = self._get_nodeid(child_rel)
            self._reply(unique, 0, _pack_entry_out(child_nid, st))
            return

        if opcode == FUSE_GETATTR:
            real = self._real_path(nodeid)
            st = os.lstat(real)
            self._reply(unique, 0, _pack_attr_out(nodeid, st))
            return

        if opcode == FUSE_SETATTR:
            valid, _pad, fh, size, _lo, atime, mtime, _ct, atime_ns, mtime_ns, _ct_ns, mode, _u4, uid, gid, _u5 = struct.unpack_from(
                "<IIQQQQQQIIIIIIII", body, 0
            )
            real = self._real_path(nodeid)
            if valid & FATTR_SIZE:
                os.truncate(real, size)
            if valid & FATTR_MODE:
                os.chmod(real, stat.S_IMODE(mode))
            if (valid & FATTR_UID) or (valid & FATTR_GID):
                os.chown(real, uid if (valid & FATTR_UID) else -1, gid if (valid & FATTR_GID) else -1)
            if (valid & FATTR_ATIME) or (valid & FATTR_MTIME):
                st_cur = os.lstat(real)
                at_ns = atime * 1_000_000_000 + atime_ns if (valid & FATTR_ATIME) else st_cur.st_atime_ns
                mt_ns = mtime * 1_000_000_000 + mtime_ns if (valid & FATTR_MTIME) else st_cur.st_mtime_ns
                os.utime(real, ns=(at_ns, mt_ns))
            st = os.lstat(real)
            self._reply(unique, 0, _pack_attr_out(nodeid, st))
            return

        if opcode == FUSE_ACCESS:
            self._reply(unique, 0)
            return

        if opcode == FUSE_MKDIR:
            mode, _umask = struct.unpack_from("<II", body, 0)
            name = body[8:].split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            child_real = self.backing_dir / child_rel
            os.mkdir(child_real, stat.S_IMODE(mode))
            st = os.lstat(child_real)
            child_nid = self._get_nodeid(child_rel)
            self._reply(unique, 0, _pack_entry_out(child_nid, st))
            return

        if opcode == FUSE_MKNOD:
            mode, _rdev, _umask, _pad = struct.unpack_from("<IIII", body, 0)
            name = body[16:].split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            child_real = self.backing_dir / child_rel
            fd = os.open(child_real, os.O_CREAT | os.O_EXCL | os.O_WRONLY, stat.S_IMODE(mode) or 0o644)
            os.close(fd)
            st = os.lstat(child_real)
            child_nid = self._get_nodeid(child_rel)
            self._reply(unique, 0, _pack_entry_out(child_nid, st))
            return

        if opcode == FUSE_CREATE:
            flags, mode, _umask, _pad = struct.unpack_from("<IIII", body, 0)
            name = body[16:].split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            child_real = self.backing_dir / child_rel
            os_flags = (flags & ~os.O_NONBLOCK) | os.O_CREAT
            fd = os.open(child_real, os_flags, stat.S_IMODE(mode) or 0o644)
            with self._lock:
                fh = self._next_fh
                self._next_fh += 1
                self._open_files[fh] = (fd, child_rel)
            st = os.fstat(fd)
            child_nid = self._get_nodeid(child_rel)
            self._reply(
                unique,
                0,
                _pack_entry_out(child_nid, st) + struct.pack(OPEN_OUT_FMT, fh, 0, 0),
            )
            return

        if opcode == FUSE_OPEN:
            flags, _open_flags = struct.unpack_from("<II", body, 0)
            rel = self._rel_path(nodeid)
            real = self.backing_dir / rel
            os_flags = flags & ~os.O_CREAT & ~os.O_EXCL & ~os.O_NONBLOCK
            fd = os.open(real, os_flags)
            with self._lock:
                fh = self._next_fh
                self._next_fh += 1
                self._open_files[fh] = (fd, rel)
            self._reply(unique, 0, struct.pack(OPEN_OUT_FMT, fh, 0, 0))
            return

        if opcode == FUSE_READ:
            fh, offset, size, _rf, _lo, _fl, _pad = struct.unpack_from("<QQIIQII", body, 0)
            with self._lock:
                fd, _rel = self._open_files[fh]
            os.lseek(fd, offset, os.SEEK_SET)
            chunk = os.read(fd, size)
            self._reply(unique, 0, chunk)
            return

        if opcode == FUSE_WRITE:
            fh, offset, size, _wf, _lo, _fl, _pad = struct.unpack_from("<QQIIQII", body, 0)
            payload = body[40 : 40 + size]
            with self._lock:
                fd, rel = self._open_files[fh]
            zone = self._fault_zone(rel)
            if zone == "enospc_write":
                self._reply(unique, errno.ENOSPC)
                return
            if zone == "mid_write_migrate":
                # Fail writes to the migrating DB or its journal/WAL during DDL,
                # while allowing db.sqlite.lock initialization and backups in a separate directory.
                if rel.name in ("db.sqlite", "db.sqlite-wal", "db.sqlite-journal"):
                    self._reply(unique, errno.ENOSPC)
                    return
            os.lseek(fd, offset, os.SEEK_SET)
            written = os.write(fd, payload)
            self._reply(unique, 0, struct.pack(WRITE_OUT_FMT, written, 0))
            return

        if opcode == FUSE_FLUSH or opcode == FUSE_FSYNC:
            self._reply(unique, 0)
            return

        if opcode == FUSE_RELEASE:
            fh, _fl, _rfl, _lo = struct.unpack_from("<QIIQ", body, 0)
            with self._lock:
                entry = self._open_files.pop(fh, None)
            if entry is not None:
                os.close(entry[0])
            self._reply(unique, 0)
            return

        if opcode == FUSE_UNLINK:
            name = body.split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            os.unlink(self.backing_dir / child_rel)
            self._drop_nodeid(child_rel)
            self._reply(unique, 0)
            return

        if opcode == FUSE_RMDIR:
            name = body.split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            os.rmdir(self.backing_dir / child_rel)
            self._drop_nodeid(child_rel)
            self._reply(unique, 0)
            return

        if opcode == FUSE_RENAME:
            newdir_nid = struct.unpack_from("<Q", body, 0)[0]
            rest = body[8:].split(b"\x00", 2)
            old_name = rest[0].decode("utf-8", errors="surrogateescape")
            new_name = rest[1].decode("utf-8", errors="surrogateescape")
            old_rel = self._rel_path(nodeid) / old_name if self._rel_path(nodeid) != Path(".") else Path(old_name)
            new_rel = self._rel_path(newdir_nid) / new_name if self._rel_path(newdir_nid) != Path(".") else Path(new_name)
            os.replace(self.backing_dir / old_rel, self.backing_dir / new_rel)
            self._rename_nodeid(old_rel, new_rel)
            self._reply(unique, 0)
            return

        if opcode == FUSE_RENAME2:
            newdir_nid, _flags, _pad = struct.unpack_from("<QII", body, 0)
            rest = body[16:].split(b"\x00", 2)
            old_name = rest[0].decode("utf-8", errors="surrogateescape")
            new_name = rest[1].decode("utf-8", errors="surrogateescape")
            old_rel = self._rel_path(nodeid) / old_name if self._rel_path(nodeid) != Path(".") else Path(old_name)
            new_rel = self._rel_path(newdir_nid) / new_name if self._rel_path(newdir_nid) != Path(".") else Path(new_name)
            os.replace(self.backing_dir / old_rel, self.backing_dir / new_rel)
            self._rename_nodeid(old_rel, new_rel)
            self._reply(unique, 0)
            return

        if opcode == FUSE_LINK:
            _oldnodeid = struct.unpack_from("<Q", body, 0)[0]
            new_name = body[8:].split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            zone = self._fault_zone(parent_rel)
            self.link_calls[zone] = self.link_calls.get(zone, 0) + 1
            if zone == "eperm_link":
                self._reply(unique, errno.EPERM)
                return
            if zone == "eopnotsupp_link":
                self._reply(unique, errno.EOPNOTSUPP)
                return
            old_rel = self._rel_path(_oldnodeid)
            new_rel = Path(new_name) if parent_rel == Path(".") else parent_rel / new_name
            os.link(self.backing_dir / old_rel, self.backing_dir / new_rel)
            st = os.lstat(self.backing_dir / new_rel)
            new_nid = self._get_nodeid(new_rel)
            self._reply(unique, 0, _pack_entry_out(new_nid, st))
            return

        if opcode == FUSE_STATFS:
            rel = self._rel_path(nodeid)
            zone = self._fault_zone(rel)
            if zone == "low_statfs":
                # Report 4 KiB free so migrate preflight (1.2x/2.2x DB size) rejects cleanly.
                payload = struct.pack(STATFS_OUT_FMT, 1024, 1, 1, 1024, 1, 4096, 255, 4096, 0, 0, 0, 0, 0, 0, 0)
            else:
                stv = os.statvfs(self.backing_dir / rel)
                payload = struct.pack(
                    STATFS_OUT_FMT,
                    stv.f_blocks,
                    stv.f_bfree,
                    stv.f_bavail,
                    stv.f_files,
                    stv.f_ffree,
                    stv.f_bsize,
                    stv.f_namemax,
                    stv.f_frsize,
                    0, 0, 0, 0, 0, 0, 0,
                )
            self._reply(unique, 0, payload)
            return

        if opcode == FUSE_OPENDIR:
            rel = self._rel_path(nodeid)
            with self._lock:
                fh = self._next_fh
                self._next_fh += 1
                self._open_dirs[fh] = rel
            self._reply(unique, 0, struct.pack(OPEN_OUT_FMT, fh, 0, 0))
            return

        if opcode == FUSE_READDIR:
            fh, offset, size, _rf, _lo, _fl, _pad = struct.unpack_from("<QQIIQII", body, 0)
            with self._lock:
                rel = self._open_dirs[fh]
            real = self.backing_dir if rel == Path(".") else self.backing_dir / rel
            names = [".", ".."] + sorted(os.listdir(real))
            out = bytearray()
            for idx in range(offset, len(names)):
                name = names[idx]
                if name in (".", ".."):
                    st = os.lstat(real)
                    ino = 1 if rel == Path(".") else self._get_nodeid(rel)
                else:
                    child_rel = Path(name) if rel == Path(".") else rel / name
                    st = os.lstat(self.backing_dir / child_rel)
                    ino = self._get_nodeid(child_rel)
                name_b = name.encode("utf-8", errors="surrogateescape")
                rec_len = (24 + len(name_b) + 7) & ~7
                if len(out) + rec_len > size:
                    break
                hdr = struct.pack(DIRENT_HDR_FMT, ino, idx + 1, len(name_b), _dirent_type(st.st_mode))
                out.extend(hdr)
                out.extend(name_b)
                out.extend(b"\x00" * (rec_len - 24 - len(name_b)))
            self._reply(unique, 0, bytes(out))
            return

        if opcode == FUSE_RELEASEDIR:
            fh, _fl, _rfl, _lo = struct.unpack_from("<QIIQ", body, 0)
            with self._lock:
                self._open_dirs.pop(fh, None)
            self._reply(unique, 0)
            return

        if opcode == FUSE_FSYNCDIR:
            self._reply(unique, 0)
            return

        if opcode == FUSE_READLINK:
            target = os.readlink(self._real_path(nodeid))
            self._reply(unique, 0, target.encode("utf-8", errors="surrogateescape"))
            return

        if opcode == FUSE_SYMLINK:
            parts = body.split(b"\x00", 2)
            name = parts[0].decode("utf-8", errors="surrogateescape")
            target = parts[1].decode("utf-8", errors="surrogateescape")
            parent_rel = self._rel_path(nodeid)
            child_rel = Path(name) if parent_rel == Path(".") else parent_rel / name
            child_real = self.backing_dir / child_rel
            os.symlink(target, child_real)
            st = os.lstat(child_real)
            child_nid = self._get_nodeid(child_rel)
            self._reply(unique, 0, _pack_entry_out(child_nid, st))
            return

        if opcode in (FUSE_SETXATTR, FUSE_GETXATTR, FUSE_LISTXATTR, FUSE_REMOVEXATTR, FUSE_FALLOCATE, FUSE_LSEEK):
            self._reply(unique, errno.ENOSYS)
            return
        if opcode == FUSE_IOCTL:
            self._reply(unique, errno.ENOTTY)
            return

        self._reply(unique, errno.ENOSYS)


def _check_fuse_prerequisites() -> None:
    if platform.system() != "Linux":
        raise RuntimeError("FUSE harness requires Linux")
    if not DEV_FUSE.exists():
        raise RuntimeError("/dev/fuse not found")
    if not FUSERMOUNT3.exists():
        raise RuntimeError("/usr/bin/fusermount3 not found")
    status_text = Path("/proc/self/status").read_text(encoding="utf-8")
    for line in status_text.splitlines():
        if line.startswith("NoNewPrivs:"):
            val = line.split(":", 1)[1].strip()
            if val != "0":
                raise RuntimeError(
                    f"NoNewPrivs={val} prevents setuid /usr/bin/fusermount3; run bare-metal (NoNewPrivs=0)"
                )
            break


def _build_fathomdb_cli(target_dir: Path) -> Path:
    override = os.environ.get("FATHOMDB_CLI_BIN")
    if override:
        p = Path(override)
        if not p.is_file():
            raise RuntimeError(f"FATHOMDB_CLI_BIN does not exist: {p}")
        return p
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(target_dir)
    subprocess.run(
        ["cargo", "build", "--locked", "-p", "fathomdb-cli", "--bin", "fathomdb"],
        cwd=REPO_ROOT,
        env=env,
        check=True,
    )
    cli_bin = target_dir / "debug" / "fathomdb"
    if not cli_bin.is_file():
        raise RuntimeError(f"expected built CLI binary at {cli_bin}")
    return cli_bin


def _sqlite_integrity_ok(db_path: Path) -> None:
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        row = conn.execute("PRAGMA integrity_check").fetchone()
        assert row is not None and row[0] == "ok", f"integrity_check failed for {db_path}: {row}"
    finally:
        conn.close()


def _sqlite_user_version(db_path: Path) -> int:
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        row = conn.execute("PRAGMA user_version").fetchone()
        assert row is not None, f"missing PRAGMA user_version for {db_path}"
        return int(row[0])
    finally:
        conn.close()


def _run_cli(cli_bin: Path, args: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [str(cli_bin), *args],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )


def main() -> int:
    _check_fuse_prerequisites()
    if not GOLDEN_V39.is_file():
        raise RuntimeError(f"missing golden fixture: {GOLDEN_V39}")

    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", str(REPO_ROOT / "target/slice45-fuse")))
    cli_bin = _build_fathomdb_cli(target_dir)

    with tempfile.TemporaryDirectory(prefix="slice45-fuse-") as tmp_str:
        tmp = Path(tmp_str)
        backing = tmp / "backing"
        mount = tmp / "mnt"
        backing.mkdir()
        mount.mkdir()

        for sub in ("low_statfs", "mid_write_migrate", "enospc_write", "eperm_link", "eopnotsupp_link"):
            (backing / sub).mkdir()

        daemon = PassthroughFuseDaemon(backing, mount)
        daemon.mount()
        try:
            # 1. Item 2a: fathomdb migrate statvfs preflight rejection
            low_db = mount / "low_statfs" / "db.sqlite"
            shutil.copyfile(GOLDEN_V39, low_db)
            low_backup_dir = mount / "low_statfs" / "backups"
            low_backup_dir.mkdir()
            res_low = _run_cli(cli_bin, ["migrate", "--backup-dir", str(low_backup_dir), "--json", str(low_db)])
            assert res_low.returncode != 0, f"expected statvfs preflight failure, got 0: {res_low.stdout}"
            assert not any(low_backup_dir.iterdir()), f"unexpected backup artifacts after preflight refusal: {list(low_backup_dir.iterdir())}"
            _sqlite_integrity_ok(backing / "low_statfs" / "db.sqlite")
            print("PASS  migrate statvfs preflight ENOSPC rejection")

            # 2. Item 2b: fathomdb migrate mid-write/DDL ENOSPC (statvfs passes, write fails)
            shutil.copyfile(GOLDEN_V39, backing / "mid_write_migrate" / "db.sqlite")
            mid_db = mount / "mid_write_migrate" / "db.sqlite"
            mid_backup_dir = tmp / "mid_backups_ok"
            mid_backup_dir.mkdir()
            res_mid = _run_cli(cli_bin, ["migrate", "--backup-dir", str(mid_backup_dir), "--json", str(mid_db)])
            assert res_mid.returncode != 0, f"expected mid-write ENOSPC failure, got 0: {res_mid.stdout}"
            mid_json = json.loads(res_mid.stdout)
            mid_err = mid_json.get("error") or mid_json
            mid_code = mid_err.get("code")
            assert mid_code == "E_MIGRATE_DDL_ABORTED", f"expected E_MIGRATE_DDL_ABORTED, got {mid_json}"
            mid_backups = list(mid_backup_dir.iterdir())
            assert any(p.name.endswith(".sqlite") for p in mid_backups), (
                f"expected Stage 4 backup artifact in {mid_backup_dir}, got {mid_backups}"
            )
            _sqlite_integrity_ok(backing / "mid_write_migrate" / "db.sqlite")
            assert _sqlite_user_version(backing / "mid_write_migrate" / "db.sqlite") == 39, (
                "expected PRAGMA user_version == 39 after Stage 5 DDL abort"
            )
            # Copy source DB off FUSE and verify it still migrates cleanly
            recovered_db = tmp / "recovered_v39.sqlite"
            shutil.copyfile(backing / "mid_write_migrate" / "db.sqlite", recovered_db)
            rec_backup_dir = tmp / "rec_backups"
            rec_backup_dir.mkdir()
            res_rec = _run_cli(cli_bin, ["migrate", "--backup-dir", str(rec_backup_dir), "--json", str(recovered_db)])
            assert res_rec.returncode == 0, f"expected recovery migrate to succeed: {res_rec.stdout}\n{res_rec.stderr}"
            print("PASS  migrate mid-write ENOSPC rollback & source preservation")

            # 3. Item 2c & Item 4: Engine::backup ENOSPC + EPERM/EOPNOTSUPP hard_link fallback
            # `slice45_hardening_fuse` seeds `src_v40.sqlite` cleanly (no pending erasure).
            src_db = tmp / "src_v40.sqlite"

            rust_env = dict(os.environ)
            rust_env["CARGO_TARGET_DIR"] = str(target_dir)
            rust_env["FATHOMDB_SLICE45_FUSE_SRC_DB"] = str(src_db)
            rust_env["FATHOMDB_SLICE45_FUSE_ENOSPC_DIR"] = str(mount / "enospc_write")
            rust_env["FATHOMDB_SLICE45_FUSE_EPERM_DIR"] = str(mount / "eperm_link")
            rust_env["FATHOMDB_SLICE45_FUSE_EOPNOTSUPP_DIR"] = str(mount / "eopnotsupp_link")

            res_rust = subprocess.run(
                [
                    "cargo",
                    "test",
                    "--locked",
                    "-p",
                    "fathomdb-engine",
                    "--features",
                    "operator",
                    "--test",
                    "slice45_hardening_fuse",
                    "--",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ],
                cwd=REPO_ROOT,
                env=rust_env,
                check=False,
            )
            assert res_rust.returncode == 0, f"slice45_hardening_fuse failed with rc={res_rust.returncode}"
            assert daemon.link_calls.get("eperm_link", 0) >= 1, "expected FUSE_LINK EPERM call"
            assert daemon.link_calls.get("eopnotsupp_link", 0) >= 1, "expected FUSE_LINK EOPNOTSUPP call"
            print("PASS  Engine::backup ENOSPC + EPERM/EOPNOTSUPP hard_link fallback")

            # 4. Item 2d: fathomdb export ENOSPC fail-closed cleanup
            export_fail_tar = mount / "enospc_write" / "export_fail.tar"
            res_exp_fail = _run_cli(cli_bin, ["export", "--out", str(export_fail_tar), "--json", str(src_db)])
            assert res_exp_fail.returncode != 0, f"expected export ENOSPC failure, got 0: {res_exp_fail.stdout}"
            assert not any((backing / "enospc_write").iterdir()), (
                f"export ENOSPC left partial artifacts: {list((backing / 'enospc_write').iterdir())}"
            )
            _sqlite_integrity_ok(src_db)
            print("PASS  fathomdb export ENOSPC fail-closed cleanup")

            # 5. Item 2e: fathomdb import ENOSPC fail-closed cleanup
            good_tar = tmp / "good_export.tar"
            res_exp_ok = _run_cli(cli_bin, ["export", "--out", str(good_tar), "--json", str(src_db)])
            assert res_exp_ok.returncode == 0, f"good export failed: {res_exp_ok.stderr}"

            import_fail_db = mount / "enospc_write" / "imported.sqlite"
            res_imp_fail = _run_cli(cli_bin, ["import", "--in", str(good_tar), "--json", str(import_fail_db)])
            assert res_imp_fail.returncode != 0, f"expected import ENOSPC failure, got 0: {res_imp_fail.stdout}"
            imp_json = json.loads(res_imp_fail.stdout)
            imp_err = imp_json.get("error") or imp_json
            assert imp_err.get("code") == "E_LOGICAL_EXPORT_STORAGE", (
                f"expected E_LOGICAL_EXPORT_STORAGE for import ENOSPC, got {imp_json}"
            )
            assert not (backing / "enospc_write" / "imported.sqlite").exists(), "imported.sqlite must not be promoted on ENOSPC"
            leftovers = [
                p
                for p in (backing / "enospc_write").iterdir()
                if not (p.name == "imported.sqlite.rlock" and p.is_file() and p.stat().st_size == 0)
            ]
            assert not leftovers, f"import ENOSPC left partial/lock artifacts: {leftovers}"
            print("PASS  fathomdb import ENOSPC fail-closed cleanup")
        finally:
            daemon.unmount()

    print("ALL Slice 45 FUSE ENOSPC & hard_link fallback checks PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
