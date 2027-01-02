# Compatibility

Supported platforms, toolchains, and version-alignment policy for FathomDB
**0.8.40** (prepared on `dev/0.8.40`; newest published release: `0.8.39`).

> **Pre-1.0 = beta.** FathomDB is on a pre-1.0 line. The surface may
> change between micro releases; consult the
> [CHANGELOG](https://github.com/fathomadb/fathomdb/blob/main/CHANGELOG.md)
> for published-version detail.
> "GA" in earlier release notes referred to release *engineering* — a
> tagged, published artifact — not to an API-stability promise.

## Supported Python versions

`3.10`, `3.11`, `3.12`. `requires-python = ">=3.10"`; the wheel build
targets those three interpreters explicitly.

## Supported Node versions

The `0.8.40` package supports Node **24 LTS** (`24.x`) and **26 LTS** (`26.x`)
and declares `engines.node = ">=24 <25 || >=26 <27"` (`ADR #114`).
Target-native installed qualification targets all five generic native targets
plus classic Jetson Orin Tegra CUDA. CI, release, Tegra, and npm OIDC promotion
lanes standardize on **npm 11.21.0** with Node **24.19.0** and **26.13.1**; EOL
Node `25.x` is retired.

Newest published release: `0.8.39`. The older
0.8.29 package retains its Node 25-only contract; a newer development runtime
does not extend that older package's support.

## Supported Rust toolchain

Rust **1.95.0**. This is the declared MSRV and the exact compiler used by CI
and release jobs.

## Prebuilt artifacts — five native targets

⚠ **The 0.8.40 wheel, npm platform binaries, and prebuilt GitHub Release
`fathomdb` CLI / `fathomdb-mcp` archives target Linux `x86_64-unknown-linux-gnu`
and `aarch64-unknown-linux-gnu` glibc, macOS x64 and arm64, and Windows x64.**
Linux musl and other targets remain source-build-only.

**Measured glibc floor (manylinux): 2.28**, for the Python wheel on both
architectures and the `linux-arm64-gnu` npm platform binary. As of Slice 80.1
the `linux-arm64-gnu` npm binding is built inside the same digest-pinned
`manylinux_2_28` container as the Python wheel (`scripts/release/
Dockerfile.napi-manylinux`), rather than on the bare CI runner, so this
number is enforced by `scripts/check-glibc-floor.sh` against the built artifact
before publication.

**Measured glibc floor (cuda-napi-host): 2.39**, for the
`linux-x64-gnu` CUDA npm platform binary. It is built host-natively with the
CUDA toolchain on the release runner, rather than in the manylinux container,
and its higher ABI floor is therefore a distinct, checked publication
contract.

**Measured glibc floor (tegra): 2.35**, for the Jetson/Tegra CUDA Python
wheel and the `fathomdb-linux-arm64-gnu-tegra` Node addon.
Both use the Tegra Pages distribution route; the table below covers the
generic native packages. Each is built host-natively on a Jetson Orin against
JetPack's
CUDA 12.6 (`scripts/release/build-python-cuda-tegra.sh` and
`scripts/release/build-napi-cuda-tegra.sh`), because the Tegra CUDA runtime
is host-bound and no manylinux image carries it. Each therefore inherits JetPack's own glibc — Ubuntu 22.04's 2.35 — rather than the
`manylinux_2_28` floor. This higher floor is *declared and asserted* by the
same gate, not exempted from it: both numbers come from
`scripts/release/glibc-floor-contract.sh`, and
`scripts/check-glibc-floor-doc-truth.sh` fails if either claim on this page
drifts from it.

The `0.8.40+tegra` Python wheel and matching `0.8.40` Node addon target
first-party GitHub Pages for classic Jetson Orin once published (newest
published release: `0.8.39`). Verify the exact retained version and digest in
`scripts/release/tegra-pages-retained.json` before installing. Generic `0.8.40`
AArch64 packages remain CPU-only, including on Jetson. CUDA 13 artifact
delivery is deferred beyond `0.8.40` (`0.8.40` retains the CUDA 12.6 + classic
Jetson Orin stack).

For a confirmed classic Jetson Orin only, the `0.8.40` distribution route for
the exact `fathomdb==0.8.40+tegra` wheel is the interim first-party PEP 503
index. Install it only after the retained manifest lists the exact wheel and
digest:

```bash
python -m pip install --isolated --no-cache-dir --only-binary=:all: \
  --index-url https://fathomadb.github.io/fathomdb/tegra/simple/ \
  'fathomdb==0.8.40+tegra'
```

Do not use a floating requirement or `--extra-index-url`: pip merges candidate
sets and does not prioritize indexes. The Pages route is interim `0.8.40`
hosting, not a durable multi-version distribution decision. Use
`fathomdb doctor platform --json` to distinguish classic Tegra from ARM64 SBSA
before diagnosing an incompatible CUDA provider.

For Node.js, the generic `linux-arm64-gnu` npm package stays CPU-only on every
AArch64 host, including Jetson. In `0.8.40`, a
confirmed classic Jetson Orin can add the CUDA-capable
`fathomdb-linux-arm64-gnu-tegra` package once published. It is distributed only as an
exact-version tarball from the Tegra Pages site, never from the npm registry,
and must match the `fathomdb` version exactly. Keep the main package at
`0.8.40` for this addon; do not combine different main/addon versions. Without an
installed Tegra addon, the loader uses the generic CPU package. Check its SHA-256 against the release's retained artifact manifest before
installation; follow the [verification procedure](../install/typescript.md#classic-jetson-orin-with-cuda):

The install procedure verifies the retained digest, records the exact Pages
URL as an optional dependency, compares lockfile integrity before execution,
and then installs from the verified lockfile. Use that complete procedure.

As an optional dependency it is skipped on hosts whose os, cpu or libc do not
match, and the loader selects it only on a confirmed classic Jetson Orin;
Thor and SBSA hosts keep the generic package. Unlike the Linux x86_64
package, this addon calls `cuInit` at import unless every CUDA-built component
is set to `cpu` at load time or `FATHOMDB_CUDA_EARLY_INIT=off`. See
[TypeScript install](../install/typescript.md#classic-jetson-orin-with-cuda)
for the SHA-256 check and the `package.json` form.

| OS | Architecture | Prebuilt package? | Linux glibc floor (Python / N-API) | Embedder & cross-encoder runtime |
| --- | --- | --- | --- | --- |
| Linux | `x86_64-unknown-linux-gnu` | **yes** | `2.28` (`manylinux_2_28`) / `2.39` (CUDA N-API host) | CPU + CUDA (`embed-cuda`, `rerank-cuda`; driverless CPU mode) |
| Linux | `aarch64-unknown-linux-gnu` | **yes** (manylinux 2_28) | `2.28` (`manylinux_2_28`) / `2.28` (`manylinux_2_28`) | CPU only (classic Jetson Orin CUDA + `rerank-cuda` via Tegra Pages, glibc `2.35`) |
| macOS | `x86_64-apple-darwin` | **yes** | N/A | CPU only |
| macOS | `aarch64-apple-darwin` | **yes** | N/A | CPU only |
| Windows | `x86_64-pc-windows-msvc` | **yes** | N/A | CPU only |

Platforms outside these five native targets are unsupported for the generic
Python and npm native packages in this release.

Non-Tegra ARM hosts with NVIDIA GPUs are not in the known-working CUDA
environment set. This configuration is unqualified and is excluded from the
`0.8.40` release qualification scope. Generic AArch64 CPU support and the separately
qualified classic Jetson route keep their existing scope.

## SQLite and Path A vector storage

- Engine uses SQLite **FTS5** plus FathomDB's Schema `42` Path A normal SQLite
  packed-BLOB vector tables (`_fathomdb_vector_*`, with `active_head_count`
  chunk zone maps and persisted `vector_retention`) and pure-Rust AVX2/NEON
  SIMD kernels (`fathomdb-vector-simd`).
- Official SDK wheels, npm `.node` binaries, `fathomdb-sdk`, `fathomdb-mcp`,
  and `fathomdb-inspector` ship **zero `sqlite-vec`**. Only `fathomdb-cli`
  enables optional `legacy-vec0-migrate` (`sqlite-vec` `0.1.9`) so offline
  `fathomdb migrate` can read legacy pre-Schema-`41` `vec0` stores during
  `37..=40 -> 41 -> 42` upgrades (`ADR-0.8.36` `H2`).
- Rust/source builds use bundled SQLite through `rusqlite` 0.41.1 /
  `libsqlite3-sys` 0.39.1 (SQLite 3.54.1). Ordinary builds do not require
  system SQLite headers or a separately installed extension. CUDA source builds
  retain toolkit/linker requirements described in the installation guides.

## On-disk schema

The **0.8.40** release sets `SCHEMA_VERSION` to **42** Path A packed-BLOB
vector storage (`0.8.36`–`0.8.39` used **41**; `0.8.34`/`0.8.35` used **40**;
`0.8.32` used **39**). A
missing or zero-length path bootstraps directly at the release's current schema
with `PRAGMA auto_vacuum = INCREMENTAL`. Existing Schema 37–39 stores upgraded
in place retain `PRAGMA auto_vacuum = NONE` until rebuilt via `fathomdb export`
and `fathomdb import` (which defaults to `--auto-vacuum incremental`). By
default (`CurrentOnly`), a non-empty database opens only when its effective
committed `PRAGMA user_version` matches the build's `SCHEMA_VERSION`; older,
future, and non-empty zero-version databases are rejected before product
mutation. There is no default automatic migration on `Engine::open` (and
`fathomdb-mcp` remains strictly `CurrentOnly`):

- Upgrading legacy pre-Schema-`41` (`37..=40`) `vec0` stores to Schema `42`
  requires offline `fathomdb migrate --backup-dir <dir> <db_path>` (followed by
  `fathomdb doctor check-integrity --full`), because only `fathomdb-cli` carries
  `legacy-vec0-migrate`.
- Under `ADR-0.8.36` (`H2`), opt-in SDK `Engine.open(..., migrate=True, migrate_backup_dir=...)`
  / `OpenOptions::with_migrate` upgrades committed Schema `41 -> 42` in-process
  (creating a SHA-256-verified backup first), refuses `< 41` `vec0` stores
  fail-closed with `IncompatibleSchemaVersionError`, and acts as a clean no-op
  on already-current Schema `42` stores (see the
  [CLI reference](../reference/cli.md)). Pre-37 formats have no in-place
  upgrade path.

## Storage stack and durability boundary (0.8.40)

Automatic `Engine::open` WAL recovery assumes a **local POSIX filesystem**
(e.g. `ext4` with barriers / `data=ordered`) over a block device that honors
`fsync` / `FLUSH` / `FUA` write barriers, with dual-lockfile coordination
(`ADR #108`): exclusive writer `<db>.lock` paired with never-unlinked shared
reader `<db>.rlock` (symlink and reparse-point `.lock`/`.rlock` sidecars are
refused):

- **Cross-process read-only coexistence (`0.8.38`):** Concurrent processes can
  open a live store via `Engine::open_readonly` / `openReadonly`, read-only
  `fathomdb-mcp` (`SC-10`/`SC-11`), live `fathomdb doctor safe-export` / RO
  `doctor` verbs, or `fathomdb-inspector` while a single writer holds
  `<db>.lock`. Read-only directories (`0555`) fall back cleanly to SQLite
  `immutable=1`. Offline exclusive maintenance acquires `.lock -> .rlock` and
  exits `71` when any writer or reader is active.
- **Stage 1 replication & coordinated WAL checkpoints (`ADR #109`):** Default
  `Standard` mode sets explicit `PRAGMA wal_autocheckpoint = 1000` and runs
  coordinated post-`drain()` / bulk-ingest checkpoints (non-blocking `PASSIVE`
  and unpinned-only `busy_timeout(0)` `RESTART`) without blocking concurrent
  readers. Opt-in `WalReplicationMode::ExternalLitestream` disables autonomous
  checkpoints (`wal_autocheckpoint = 0`, `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`),
  reconciles fail-closed with `ExplicitMaintenance` GDPR physical erasure, and
  exposes `-wal` health telemetry via `Engine::status`.
- `SyncMode::Normal` (default, `PRAGMA synchronous = NORMAL`) guarantees zero
  corruption and checkpoint-bounded atomic prefix recovery (un-checkpointed
  volatile-cache commits may roll back atomically as a contiguous suffix on
  power loss).
- `SyncMode::Full` (opt-in, `PRAGMA synchronous = FULL`) issues per-commit WAL
  `fsync` on writer and projection/runtime connections for strict zero loss of
  client-acknowledged commits on compliant storage.
- **Excluded from automatic open recovery:** Network filesystems without
  reliable `flock`/`fsync`, flush-ignoring write-back caches, silent hardware
  media corruption, in-process coexistence with a separate stdlib `sqlite3`
  connection to the same file (separate-process inspection is safe), and
  processes bypassing `.lock`/`.rlock` (see
  [Operations — concurrency and durability limits](../operations/index.md#concurrency-and-durability-limits)).
- **Empirical verification (`0.8.32`, `0.8.34`, & `0.8.38`):** Both
  `SyncMode::Normal` and `SyncMode::Full` passed all `11 / 11` live user-mode
  QEMU/KVM `dm-flakey` power-loss scenarios (`cache=none`, QMP `quit`,
  two-phase `INFLIGHT`/`ACK`/`ERR` external oracle, `ext4`, stale `.lock`
  reclamation, and fail-closed `EIO`), `0.8.34` mid-migrate power-loss fault
  injection, and `0.8.38` live `4 / 4` QEMU/KVM `dm-flakey` mid-`INFLIGHT` +
  `RESTART` WAL-checkpoint / replication proofs.

## Versioning — two axes

Release `0.8.40` uses two-axis versioning (`W = 0.8.40`, `E = 0.8.0`):

- **Axis W (workspace lockstep)** — the runtime / binding / CLI / MCP crates
  plus the Python and TypeScript packages all carry the same workspace
  version. `scripts/set-version.sh --check-files` enforces this before tag
  publication; the pre-push hook runs the check.
- **Axis E (`fathomdb-embedder-api`)** — the embedder-trait crate is
  versioned independently per `ADR-0.6.0-embedder-protocol`. Bumping a
  binding does not force an embedder-api bump.

This decouples embedder-protocol stability from binding cadence.

## Breaking changes since 0.8.9

| Change | What to do |
| ------ | ---------- |
| `SearchHit.id` is a typed `IdSpace` (`{space, value}`), not an integer row cursor | read `hit.id.space` / `hit.id.value`; the prefixed form reproduces the old `stable_id` |
| `source_id` is **mandatory** on every canonical node/edge write | add a provenance id to every write item |
| `write_cursor` is no longer surfaced as a hit id | key on `SearchHit.id` or `logical_id` |
| Search results are ordered by **RRF fusion**, not union-dedup | re-baseline any pinned result ordering |
| `valid_from >= valid_until` is refused with a **message-less** `WriteValidationError` (was `InvalidArgumentError` carrying both bounds) | validate the pair before calling |
| A projection spec with `fts` / `vector` but no `searchable` role is refused | add the role, or name the projection in `drop` |
| Default open does not auto-migrate older non-empty databases | upgrade committed Schema `41 -> 42` via opt-in SDK `migrate=True, migrate_backup_dir=...` or offline `fathomdb migrate --backup-dir <dir> <db_path>`, upgrade pre-Schema-`41` (`37..=40`) `vec0` stores offline via `fathomdb migrate --backup-dir <dir> <db_path>` (SDK `migrate=True` refuses `< 41` fail-closed under `ADR-0.8.36` `H2`), or create a fresh database and re-ingest for `< 37` |

The [CHANGELOG](https://github.com/fathomadb/fathomdb/blob/main/CHANGELOG.md)
is the authoritative list.

## 0.5.x / 0.6.x compatibility

**No 0.5.x compatibility shims or public migrations.** Do not point `0.8.40`
binaries at a pre-Schema-37 non-empty database. Create a fresh schema-42
database (`0.8.40`) and re-ingest through the public write surface.

## Performance posture

Release qualification validates concrete workloads on named machines; it is
not a general latency SLA. Current qualification and its limits are recorded
in the [0.8.40 release status](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/dev/plans/runs/STATUS-0.8.40.md).

Clients evaluating FathomDB for performance-sensitive workloads should still
measure on their own corpus and hardware rather than treating a release-gate
number as a service-level objective.

Vector retrieval is a **full scan** over Path A packed-BLOB SQLite tables via
pure-Rust AVX2/NEON SIMD (`fathomdb-vector-simd`: 1-bit sign-quantized bit-KNN
followed by an exact `f32` rerank of the shortlist) — **there is no ANN
index**, so latency grows with corpus size rather than staying flat.
See `dev/test-plan.md` and the release status for the maintained acceptance and
attribution records.

## SDK maturity posture

Python, TypeScript, and the Rust SDK share the governed operation surface
and error categories. Their runtime and package requirements differ; choose
the language route that matches your application and deployment. See
[SDK parity](../positions/sdk-parity.md).

## API surface gaps

- **Caller-supplied engine embedders** are unsupported before 1.x in every SDK;
  the choice is the pinned built-in default provider or none.
- **`SearchFilter.status`** has no nonempty population source. Projected rows
  carry the empty-string sentinel, so `status=""` can match them; a nonempty
  status cannot. Missing vector/projection metadata does not match status/time
  predicates. `created_after` means inclusive projection time, not a JSON field.
- **No restore verb.** `purge` is irreversible by design; there is no
  `restore_logical_id` on any surface.
