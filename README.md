# FathomDB

FathomDB is an embedded retrieval and graph data system for applications and
agents. It combines SQLite, FTS5, and pure-Rust SIMD vector search
(`fathomdb-vector-simd` over Path A packed-BLOB SQLite tables in Schema `41`,
with zero `sqlite-vec` in SDK/wheel/npm/MCP builds) in your process: open a
local database file, write records with provenance, and retrieve them through
the Python, TypeScript, or Rust application SDK.

## Release 0.8.39

FathomDB is pre-1.0 beta; public contracts can change between micro releases.
**0.8.39** is the current published release (`2026-12-26`, tag `v0.8.39`,
commit `15f0e9fdd`; newest published release: `0.8.39`).
Release `0.8.39` keeps store format **41** (pure-Rust SIMD Path A
packed-BLOB vector engine via `fathomdb-vector-simd`), expands the governed SDK
surface to `66` operations (`110` allowlist members, `78` facade types, `50`
shared error classes), and adds low-latency lock-free observability +
`metrics_snapshot()` / `metricsSnapshot()` + `is_retryable()` / `category` +
zero-echo `WriteValidationError` (`ADR #110`), bounded `read.catalog()`
(`ADR #112`), `F3` `PropertyPredicate` `in` + bounded `or`/`and` groups
(`ADR #111`), `1F` truthful graph truncation + authenticated `fdbgc1.` cursor
pagination (`ADR #113`), the Node `24 LTS + 26 LTS` support window + 5-target
prebuilt `fathomdb` CLI GitHub Release binaries (`ADR #114`), fail-closed
opt-in Candle CPU batch pacing (`enabled = false` default, `PART A: DEFERRED`,
`ADR #115`), and CLI (`23` `doctor` verbs), MCP (`F3` predicates + opt-in
timings), and `fathomdb-inspector` (`0.3.0`) `0.8.39` parity.
See the [0.8.39 release notes](docs/release-notes/0.8.39.md) and the
[changelog](CHANGELOG.md).

## What you can build

See [FathomDB Use Cases](docs/use-cases.md) for practical engineering, workflow,
business, knowledge management and personal agent examples.

- **Retrieval:** full-text and vector search fused with Reciprocal Rank Fusion,
  optional cross-encoder reranking with opt-in raw observations and bounded
  original-byte windows (`ce_observations` / `ce_windows`), opt-in group-aware
  bounded collapsing (`collapse` / `grouped_v1`), compatible precomputed
  query-vector search (`query_vector`), filters, and graph-assisted retrieval.
- **Governed records:** stable identities, lifecycle transitions, validity
  windows, and source-based erasure across records and their derived indexes.
- **Provenance and dependencies:** versioned sources, immutable dependency
  edges, bounded dependency tracing, and atomic caller-decided actuation.
- **Consistent reads:** authenticated frozen contexts with Schema 39/40
  partitioned additive stability (`ADR #103`), stable pagination, source
  evidence resolution, and constrained graph expansion.
- **Derived projections:** declarative text, vector, filter, and ranking
  configuration with readiness and runtime diagnostics.
- **Bulk loading:** strict endpoint validation remains the
  default on `write` and `actuate`; opt-in `write_with_options` /
  `writeWithOptions` (`bulk_non_strict`) supports out-of-order ingestion with
  truthful `dangling_edge_endpoints` counts and read-only integrity verification.
- **Scope isolation (Schema 39/40):** By default a FathomDB
  database is single-scope / single-agent (`scope = ""`,
  `ScopePolicy.unscoped`); multi-agent or shared-store deployments can opt into
  engine-enforced `ScopePolicy` read and write boundaries.
- **MCP server:** production stdio [`fathomdb-mcp`](docs/guides/mcp-server.md)
  server (`allow_writes: false` default using live cross-process
  `open_readonly` with `SC-10`/`SC-11` telemetry isolation, opt-in per-store
  writes with bound scope, startup conflict guards `SC-01`–`SC-11`, and bounded
  read/evidence/graph/write tools).
- **Operations & durability:** a separate CLI (`doctor`, `recover`, `export` /
  `import`, and offline `migrate` for `37..=40 -> 41` upgrades — `37..=39 -> 40`
  in `0.8.35`) with live out-of-process `doctor safe-export` and read-only
  `doctor` coexistence alongside an active writer, paired with governed SDK
  `open_readonly` / `backup` / `compact`, opt-in Stage 1
  `WalReplicationMode::ExternalLitestream`, coordinated post-`drain()` WAL
  checkpoints, opt-in SDK open-time migration (under `ADR-0.8.36` `H2`, legacy
  pre-Schema-`41` `vec0` stores require offline `fathomdb migrate` and are
  refused fail-closed by SDK `migrate=True`, which remains standing for future
  `41 -> 42+` upgrades), and declared `SyncMode` (`"normal"` default / `"full"`
  opt-in) WAL durability across writer and projection connections. Fresh stores
  bootstrap with `PRAGMA auto_vacuum = INCREMENTAL` (in-place migrated legacy
  stores retain `NONE` until rebuilt via `export` / `import`).

The three application SDKs share governed operations and option defaults with
language-specific naming, calling conventions, and error handling. Rust uses
one `Error` type with `ErrorKind` categories; Python and TypeScript expose
error classes. See [SDK parity](docs/positions/sdk-parity.md).

## Choose an SDK

| Language | Package and installation | Import | Documentation |
| --- | --- | --- | --- |
| Python | `python -m pip install fathomdb==0.8.39` | `from fathomdb import Engine, read, graph, admin` | [Install](docs/install/python.md) · [API](docs/reference/python-api.md) |
| TypeScript / Node.js | `npm install --save-exact fathomdb@0.8.39` | `import { Engine, read, graph, admin } from "fathomdb"` | [Install](docs/install/typescript.md) · [API](docs/reference/typescript-api.md) |
| Rust application SDK | `cargo add fathomdb-sdk@=0.8.39` | `use fathomdb_sdk::{Engine, read, graph, admin};` | [Install](docs/install/rust.md#install-the-application-sdk) · [API](docs/reference/rust-sdk.md) |

The [`fathomdb` Rust crate](docs/reference/rust-api.md) is the
lower-level engine facade. The application SDK is `fathomdb-sdk`.

## Quickstart: write and retrieve a note

Install the Python SDK, save this as `quickstart.py`, and run
`python quickstart.py`. It uses a fresh temporary database and full-text
retrieval, so no model download is needed.

```python
from pathlib import Path
from tempfile import TemporaryDirectory
from fathomdb import Engine

with TemporaryDirectory() as directory:
    engine = Engine.open(str(Path(directory) / "notes.sqlite"))
    try:
        engine.write([{
            "kind": "note",
            "body": "The quick brown fox crosses the river.",
            "source_id": "demo-source",
            "logical_id": "note:1",
        }])
        for hit in engine.search_text_only("brown fox").results:
            print(hit.id, hit.body)
    finally:
        engine.close()
```

For hybrid retrieval, enable the pinned default embedder and configure vector
projections for your data. The [quickstart](docs/getting-started/quickstart.md)
and [embedder guide](docs/embedder.md) explain the options, model cache,
CPU/GPU policy, and typed failures.

## Platforms and operators

Python and Node native artifacts cover Linux x86_64/glibc, Linux
AArch64/glibc, macOS x64/arm64, and Windows x64. Linux x86_64 artifacts contain
CPU and CUDA paths for embedding and reranking; generic Linux AArch64, macOS,
and Windows artifacts are CPU-only. The default `auto` policy uses CPU when
no usable GPU is available. Retrieval, fusion, graph traversal, and SQLite
vector stages run on CPU. See the [compatibility matrix](docs/compatibility/index.md)
for exact versions, ABI floors, and the Node 24 LTS + 26 LTS contract. Classic
Jetson Orin uses a separate `0.8.39+tegra` Python wheel and matching `0.8.39`
Node addon target through first-party GitHub Pages (newest published release:
`0.8.39`, with verified `0.8.39+tegra` / `0.8.39` URLs and digests in the
[retained manifest](scripts/release/tegra-pages-retained.json)).
Keep the Node main/addon versions matched; omit the addon to use the generic
ARM64 CPU package. Earlier verified Tegra artifacts remain available.
CUDA 13 artifact delivery is deferred beyond `0.8.39` (`0.8.39` retains the
CUDA 12.6 + classic Jetson Orin stack).
See [Python installation](docs/install/python.md#jetson-tegra-cuda) and
[Node installation](docs/install/typescript.md#classic-jetson-orin-with-cuda).

On CUDA-capable artifacts, `FATHOMDB_EMBED_DEVICE` and
`FATHOMDB_RERANK_DEVICE` independently accept `auto`, `cpu`, or `cuda:N`
(for example, `cuda:0`). The [embedder guide](docs/embedder.md) describes
device selection, shared-GPU limits, and
[`release_models()` / `releaseModels()`](docs/embedder.md#release-module-models).
Explicit release drops cached standalone CLS and cross-encoder models while
engine-owned Mean providers retain their own close lifecycle.

Install the operator CLI from 5-target prebuilt GitHub Release binaries
(`fathomdb-<version>-<target>.{tar.gz,zip}` with `.sha256`, built with
`--features default-embedder`), from crates.io, or via the lockstep
`fathomdb-cli` PyPI binary wheel (`pip install 'fathomdb[cli]==0.8.39'`, keeping
the base `fathomdb` SDK wheel free of console scripts):

```bash
cargo install fathomdb-cli --version '=0.8.39' --locked
```

Install the `fathomdb-mcp` stdio server via `pip install 'fathomdb[mcp]==0.8.39'`,
`cargo install fathomdb-mcp --version '=0.8.39' --locked`, or the 5-target
GitHub Releases binaries.

Use the [CLI reference](docs/reference/cli.md) and
[integrity inspection guide](docs/operations/integrity-inspection.md) before
operating on a store (including offline `fathomdb migrate --backup-dir <dir> <db_path>`,
required for pre-Schema-`41` `vec0` -> Schema `41` upgrades under `ADR-0.8.36`
`H2`). Application SDKs do not expose lossy recovery or raw SQL (opt-in
open-time migration requires an explicit `migrate_backup_dir`, refuses `< 41`
stores fail-closed on Schema `41` builds, and restore remains CLI-only).

## Develop and contribute

Use the [SDK operation map](docs/generated/sdk-operation-map.md) to find
matching governed names across the three languages.

- [Contributor guide](docs/contributing/index.md) and generated
  [source map](docs/generated/contributor-map.md): workflow and current owners.
- [Public documentation](docs/index.md): installation, concepts, references,
  and operations; built with `mkdocs build --strict`.
- [Engineering index](dev/README.md): requirements, architecture, accepted
  ADRs, interface contracts, and release plans.
- [Agent/contributor instructions](AGENTS.md): setup, TDD, isolated worktrees,
  and required verification. Find the live release with
  `python3 scripts/release-current.py`.
- Implementation: 14 Rust workspace members ([core crates](src/rust/crates/) and
  [inspector](src/inspector/)), [Python SDK](src/python/),
  [TypeScript SDK](src/ts/). [Corpus and experiment tests](tests/) complement
  package-local tests.

Each checkout owns its Python environment and npm installs; use
`bash scripts/setup-python-owned.sh --provision` for a noneditable native Python
build and pinned developer tools. Use `./scripts/agent-verify.sh` for source,
test, or executable-script changes; Markdown-only work uses the scoped checks
in the contributor guide. `./scripts/check.sh` adds the broader checks and
documentation build.

Licensed [MIT](LICENSE).
