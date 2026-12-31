---
title: Bindings Subsystem Design
date: 2026-12-30
target_release: 0.8.39
desc: Cross-language binding strategy (Python, TypeScript, CLI) — concerns that span all bindings collectively, distinct from per-surface signatures owned by interfaces/{python,ts,cli}.md
blast_radius: src/rust/crates/fathomdb (Rust facade); src/rust/crates/fathomdb-embedder-api (semver-pinned trait crate; REQ-047 link-time check); src/python/ (PyO3 cdylib); src/ts/ (napi-rs cdylib); src/rust/crates/fathomdb-cli (binary); interfaces/{python,ts,cli,rust,wire}.md (per-surface signatures); design/errors.md (variant→class matrix owner); design/release.md (CI smoke gate owner); ADR-error-taxonomy + ADR-async-surface + ADR-python-api-shape + ADR-typescript-api-shape + ADR-cli-scope + ADR-embedder-protocol + ADR-prepared-write-shape + ADR-corruption-open-behavior; design/lifecycle.md (event and profile payload authority); build pipelines (pip + npm)
status: locked
---

# Bindings — Design

## Current profile (0.8.39)

Rust, Python, and TypeScript expose one changed-in-place V1 actuation grammar
with the same six operation capabilities (`0.8.32` added `PutLatestState`) and
compact receipt semantics. Thin bindings normalize field spelling and validate
conversion coherence; they do not reinterpret prospective endpoint validation,
digest/replay, lifecycle, erasure, or projection behavior owned by
`design/actuation.md`.

Graph evidence is an opt-in sidecar on the existing graph operation. Binding
conversion preserves distinct target and terminal-edge selectors and rejects
incoherent resolved identity fields. It does not turn point resolution into
ranked search or add a parallel graph API.

All bindings apply the current Schema `41` (`CurrentOnly` default) admission
rule and map a noncurrent nonempty database to their typed incompatible-schema
open error unless opt-in SDK `OpenOptions { migrate, migrate_backup_dir }`
(`ADR-0.8.34 #104` / `ADR-0.8.36 #105` H2 `< 41` CLI-only carve-out) is
requested. `data-plane-integrity` remains CLI-only and is absent from governed
Python and TypeScript surfaces.

The `0.8.28`–`0.8.39` additions preserve three-SDK spelling/default parity for
context pack, query stop words, independent historical-view flags,
metadata/property filters (including `0.8.39` `F3` `in`/`and`/`or` per `ADR #111`),
filtered direct body FTS, explicit erasure maintenance, bounded CE
observations/windows (`0.8.37` Slice 20), stateless exact evidence packaging
(`0.8.37` Slice 40A), group-aware bounded grouping (`0.8.37` Slice 40B),
compatible provider-free `QueryVectorInput` (`0.8.37` Slice 50), cross-process
read-only coexistence `Engine::open_readonly` / `openReadonly` + Stage 1
`WalReplicationMode` + `Engine::status` (`0.8.38`, `ADR #108`/`ADR #109`), and
`engine.metrics_snapshot()` + `read.catalog()` + `1F` `fdbgc1.` graph pagination
(`0.8.39`, `ADR #110`/`#112`/`#113`). Detailed contracts remain in the interfaces and maintained
retrieval/maintenance owners. Rust's application SDK is distinct from the
lower-level facade; PyO3/NAPI remain native transport bindings, not three
interchangeable ABI implementations.

This file is **cross-cutting**. It commits to invariants that hold _across_ every public binding (Python, TypeScript, CLI) collectively, plus the protocol that connects each binding to the underlying Rust engine. Per-binding signatures, examples, and error cases live in `interfaces/{python,ts,cli}.md`; this file does not duplicate those.

## 0. Value-test against `interfaces/`

Per `plan.md` Phase 3 step 4, `design/bindings.md` is written first to test whether it fills a role distinct from per-surface `interfaces/*.md`. Verdict: **distinct role; KEEP**. The following concerns are _properties of bindings collectively_, not statements about a single binding's surface, and have no clean home in any per-language interface file:

| Cross-cutting concern                                                                                                                   | Why not in `interfaces/<lang>.md`                                                                                                                                                                                                                    |
| --------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Canonical-operation parity (every live operation is present across the three application SDKs, with idiomatic spelling)                            | Per-surface files would each enumerate their own symbols; a parity claim across bindings cannot be expressed by any single file.                                                                                                                     |
| Error-mapping _protocol_ (one class per variant; typed attrs not stringified args; single rooted hierarchy; no string-pattern dispatch) | The protocol commitments are properties OF the bindings collectively. The mapping _matrix itself_ lives in `design/errors.md` (architecture.md § 2) and is cited from interfaces/\*.md; this file commits the protocol that any matrix must satisfy. |
| Async dispatch model and where Invariants A–D land per binding                                                                          | A property of the engine boundary expressed differently per language; the _protocol_ (e.g. "Promise edges live in TS only; Python is sync") is shared.                                                                                               |
| Embedder identity + cross-language consistency (same DB opened from Python and TS resolves the same `EmbedderIdentity`)                 | Multi-binding invariant; not a per-language signature.                                                                                                                                                                                               |
| Lock + process-exclusivity contract spanning bindings                                                                                   | Same DB file opened from Python in process A and TS in process B must observe the engine's exclusive WAL lock identically.                                                                                                                           |
| Build/packaging contracts (`scripts/setup-python-owned.sh --provision`; `npm install` against napi-rs `src/ts/`; CLI binary release)                   | Operations on the binding _shipping path_, not on the binding's runtime surface.                                                                                                                                                                     |
| Recovery-surface unreachability across all SDK bindings (REQ-037 / REQ-054 / REQ-031d)                                                  | A _non-presence_ claim that holds across every SDK; awkward to assert in any single per-language file.                                                                                                                                               |

Per-binding _signatures_ still belong in `interfaces/{python,ts,cli}.md`. This file commits to _protocol_, not to syntax.

## 1. Governed SDK surface invariant (allowlist + parity)

Both Python and TypeScript SDK public application-command surfaces MUST equal
the live canonical-operation set. The raw-byte-pinned signed source remains
`src/conformance/governed-surface-allowlist.json` (`110` signed allowlist
spellings, `5` core, `5` `recovery_denylist`, `2` `runtime_controls`, pinned in
`scripts/governed-surface-pin.json`). `src/conformance/governed-operation-parity.json`
is the executable companion map that groups those tokens into canonical
operation identities and records each binding's locator and idiomatic runtime
spelling. The companion currently defines **`66` live canonical operations**
(alongside `50` shared error classes and `78` governed `fathomdb` Rust facade
types).

The executable oracle introspects all governed command locations: package
exports, `Engine` static and instance methods, and the `admin`, `read`, and
`graph` namespaces. For each binding, the observed locator/spelling set MUST
equal the companion's live set: extra and missing commands both fail. A
`reserved` operation MUST be absent from both runtime surfaces. The companion's
flattened `signed_members` MUST exactly equal the signed allowlist, preserving
the signed bytes while removing aliases and casing differences from parity
comparison. The invariant has three permanent clauses:

- **Cross-binding parity.** The claim is symmetric across the Rust application
  SDK, Python and TypeScript. Adding a governed operation requires updating the
  three application SDKs and the canonical companion map
  together. Runtime spelling may differ only through the explicit per-binding
  mapping (`read.get_many` / `read.getMany`, for example).
- **Recovery-name denylist** (see below) — preserved verbatim.
- **Typed / no-raw-SQL boundary** — reads take typed args + a small fixed filter
  grammar (equality + range over body-JSON), never raw SQL or a query DSL.

Rust application code uses the dedicated `fathomdb-sdk` crate (0.8.28,
`ADR-0.8.27-rust-sdk-parity.md`), a third governed binding checked against the
same operation map as Python and TypeScript; see `interfaces/rust-sdk.md`.
The `fathomdb` crate below remains the lower-level facade.

Rust is a stable public facade contract. Under the signed Q5 = BIND-RUST it is
**also bound** by the governed-surface AC (AC-074); the Rust-facade
positive-allowlist/parity pin executes at reserved-gap Slice 27.
`interfaces/rust.md` owns the Rust facade shape.

CLI is a separate, non-SDK surface (per ADR-0.6.0-cli-scope, architecture.md § 1: "Does NOT mirror full SDK 5-verb surface"). CLI exposes a structurally distinct operator command set (`fathomdb doctor <verb>`, `fathomdb recover`, `fathomdb migrate`, `fathomdb export`, and `fathomdb import`). CLI parity with SDK is NOT required and NOT promised; adding an SDK verb does not imply adding a CLI command.

The SDK surface MUST NOT contain any name in `{recover, restore, repair, fix, rebuild}` (REQ-037, REQ-054, REQ-031d). These verbs exist exclusively on the CLI surface. (The `doctor` CLI namespace is likewise SDK-absent, but by virtue of the positive verb allowlist — it is never added to the SDK surface — not via this recovery-name denylist, so it is not a member of this set.)

REQ-030's bounded-completion surface is **not** a top-level SDK application verb.
It is an `Engine` instance method. The per-language method spelling is owned by
`interfaces/{rust,python,typescript}.md`; this file commits only that it must
not widen the governed application-command allowlist with an undocumented verb.

## 2. Lifecycle dispatch model

Each binding owns the dispatch model for its language. The protocol that connects them to the engine is shared.

| Binding    | Dispatch model                                                                   | Engine call shape                                                                                                                                                                                                                                                                              | Owning ADR                                                                |
| ---------- | -------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| Python     | Sync surface (Path 1)                                                            | Direct PyO3 call into Rust; engine is sync; Python `asyncio` users wrap with `run_in_executor` (documented pattern, not first-party API).                                                                                                                                                      | ADR-0.6.0-python-api-shape; ADR-0.6.0-async-surface (Path 1 + Invariants) |
| TypeScript | Promise surface (Path 2) | NAPI moves blocking engine calls to Tokio `spawn_blocking`; the TypeScript wrapper returns Promises. This binding handoff is separate from the engine-owned projection and embed executors. | ADR-0.6.0-typescript-api-shape; ADR-0.8.27-engine-owned-runtime-topology |
| CLI        | Sync subcommand entry; binary returns process exit code per ADR-0.6.0-cli-scope. | Direct sync call into Rust; same engine as SDK.                                                                                                                                                                                                                                                | ADR-0.6.0-cli-scope                                                       |

For TypeScript, the engine Arc outlives each scheduled blocking call, and
typed engine errors and caught panics cross back through the Promise. This
keeps SQLite work off the JavaScript thread without making the binding's
executor a second engine scheduler. Synchronous N-API conversion errors and
accessors retain their immediate-throw behavior. Subscriber callbacks use the
separate transport in § 8 because they must run on the JavaScript thread.

Async invariants A–D from ADR-0.6.0-async-surface manifest in every binding. The invariants themselves are owned by that ADR; this file commits only the _binding-side_ assertion that no binding exposes an escape hatch:

- **Invariant A (scheduler post-commit).** Cite ADR-async-surface § Decision. Bindings expose no escape hatch: bindings do not introduce additional locking around `write`, do not pre-dispatch scheduler work from the caller thread, and do not provide a "skip-scheduler" path.
- **Invariant B (engine-owned embedder thread).** Production Engine inference (open-time equivalence probes, projection, ordinary and frozen search, and direct `embed_text`) runs on the engine-owned embed dispatcher, never on the binding's caller thread. Provider warmup and standalone SDK embedding utilities are outside this dispatch contract.
- **Invariant C (embedder-protocol no-reentrancy).** The Rust provider trait forbids re-entering the same engine. Python and TypeScript currently offer default-or-none engine embedder selection, not custom provider injection or a reentrancy flag.
- **Invariant D (eager model warmup + per-call deadline).** Model warmup remains synchronous during `Engine.open`. Production inference uses the engine's configured absolute queue-plus-service deadline (default 30s); bindings offer no bypass. `OpenReport` records warmup duration as specified by `design/engine.md`.

## 3. Error-mapping protocol

The Rust error variant set is owned by **`ADR-0.6.0-error-taxonomy`** (BEHAVIOR commitment). The variant→class mapping matrix (Rust variant → Python exception → TS error class) is owned by **`design/errors.md`** per architecture.md § 2 (which assigns the `errors` module to that file). This file commits only the _protocol_ claims that the mapping must satisfy.

Protocol commitments (apply to every binding):

- **One concrete class per variant.** Never a generic `EngineError` with a `kind` discriminator string. Tests dispatch on `except <Specific>` (Python) and `instanceof <Specific>` (TS) without inspecting messages. (REQ-056; AC-060a.)
- **Single rooted hierarchy.** Every binding's exception/error hierarchy roots at one base class (Python: `fathomdb.EngineError`; TS: `FathomDbError`) so callers can catch broad failures while still narrowing per variant.
- **Typed attributes, not stringified payloads.** Variant fields surface as typed attributes on the exception/error object, not as `args[0]` tuples or stringified blobs. The exact attribute spelling (idiomatic per binding) is owned by `interfaces/{python,ts}.md`; this file commits that the attribute exists and is structurally typed.
- **Programmatic classification & zero-echo `WriteValidationError` (`0.8.39`, `ADR #110`):** Every SDK exposes closed `ErrorCategory` (`Transient` / `Caller` / `Capacity` / `Fatal`) and `is_retryable()` / `isRetryable()` with identical class defaults across all `50` classes plus locked instance-level refinements for `FrozenRead`, `Maintenance`, and `ErasureIncomplete` ([`dev/interfaces/contracts/errors.md`](../interfaces/contracts/errors.md#3-programmatic-error-classification--zero-echo-writevalidationerror-0839-adr-110)). Every engine, PyO3, NAPI, and host TS `WriteValidationError` raise carries static `(field, reason)` with zero caller-value echo.
- **Stable dispatch key for `CorruptionError`.** `recovery_hint.code` (idiomatic casing per binding) is the stable dispatch key per ADR-0.6.0-corruption-open-behavior § 2; `recovery_hint.doc_anchor` is the doc pointer. Bindings do not flatten or stringify `recovery_hint`.
- **CLI is structural.** Each variant maps to a stable exit code + a structured stderr line carrying the variant's stable code (e.g. `recovery_hint.code` for `Corruption`). The exit-code table itself lives in `interfaces/cli.md`; the variant→exit-code authority is in `design/errors.md`.
- **Top-level Rust error type plurality.** The Rust surface exposes more than one top-level error type (`EngineError` for runtime ops, `EngineOpenError` for `Engine.open` per ADR-0.6.0-corruption-open-behavior). `design/errors.md` enumerates which top-level Rust types exist and how each variant routes to a binding class; Python and TypeScript expose one catch-all base while preserving distinct leaf classes.

Decision note:

- 0.6.0 uses one exported catch-all base type across Python and TypeScript.
- TypeScript's catch-all base is `FathomDbError`; every concrete leaf class in
  `design/errors.md` extends it.

This file does NOT enumerate the variant→class matrix; that authority lives in `design/errors.md` and is cited by `interfaces/{python,ts,cli}.md`. Per-language interface files do not duplicate the matrix.

## 4. Marshalling strategy

`PreparedWrite` (per ADR-0.6.0-prepared-write-shape) is the only typed shape the engine accepts. Bindings construct `Vec<PreparedWrite>` from idiomatic per-language inputs and never touch raw SQL.

| Direction                                                                                  | Boundary                                                                                                                                                                                                                                                                                                                            | Owning ADR                                                        |
| ------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| Caller → engine: `PreparedWrite::Node` / `Edge` / `OpStore(OpStoreInsert)` / `AdminSchema` | Per-binding builder constructs the variant. No raw SQL accepted.                                                                                                                                                                                                                                                                    | ADR-0.6.0-typed-write-boundary; ADR-0.6.0-prepared-write-shape    |
| Caller → engine: vector input                                                              | Bindings accept idiomatic typed arrays. When the input is already LE-f32 contiguous (NumPy `ndarray[float32]`, TS `Float32Array`), the binding zerocopy-casts to `&[u8]` per ADR-0.6.0-zerocopy-blob (no copy). Non-contiguous inputs (e.g. Python `list[float]`) are converted once into an LE-f32 buffer at the binding boundary. | ADR-0.6.0-zerocopy-blob; ADR-0.6.0-vector-identity-embedder-owned |
| Caller → engine: op-store payload                                                          | Bindings accept idiomatic dict / object; bindings serialize to JSON; engine validates against `schema_id` save-time before commit.                                                                                                                                                                                                  | ADR-0.6.0-json-schema-policy; AC-060b                             |
| Engine → caller: search results                                                            | Engine returns owned typed result rows; bindings expose them as idiomatic types (Python `list[dict]`/dataclass; TS object). No lazy cursors crossing the FFI boundary.                                                                                                                                                              | ADR-0.6.0-retrieval-pipeline-shape                                |
| Engine → caller: errors                                                                    | Per § 3.                                                                                                                                                                                                                                                                                                                            | ADR-0.6.0-error-taxonomy                                          |

JSON-Schema validation behavior (AC-060b) is invariant across bindings:
validation fires save-time, pre-commit, on the primary writer path; failure surfaces
as `SchemaValidationError`; no open-time re-validation; bindings do _not_ run
their own pre-engine validation pass (single source of truth).

## 5. Embedder identity invariant

Per ADR-0.6.0-vector-identity-embedder-owned + ADR-0.6.0-embedder-protocol, vector identity is owned by the embedder, not by per-DB config. Cross-binding consequence:

- A DB written by Python with embedder identity `E` and re-opened by TypeScript MUST resolve the same `EmbedderIdentity`. Bindings do not pin or override identity at open.
- Identity-mismatch surfaces uniformly as `EmbedderIdentityMismatch` (per § 3 mapping). Bindings do not auto-rebuild on mismatch (consistent with ADR-0.6.0-corruption-open-behavior's no-auto-recover posture for open failures).
- Per `ADR-0.8.28-vector-compatibility-open-policy.md` (`#67`), production admission across Rust, Python, and TypeScript accepts the pinned built-in default embedder (`EmbedderChoice::Default`) or `EmbedderChoice::None` (with `0.8.37` Slice 50 adding compatible provider-free `QueryVectorInput` under `None`); custom caller-supplied production embedders are closed. Bindings do _not_ synthesize identity from binding metadata.
- REQ-047 (embedder version-skew detection) is satisfied at link/resolution time by the semver-pinned `fathomdb-embedder-api` trait crate (architecture.md § 1) plus the embedder-owned `EmbedderIdentity` carried in stored vectors. Bindings do NOT perform runtime version-skew checks; they consume the typed mismatch error surfaced by the engine.

## 6. SDK symmetry, CLI boundary, and config classes

Two different symmetry rules exist and must not be conflated:

- **SDK surface symmetry.** Python and TypeScript expose the same canonical SDK
  verb set. This is the hard parity rule from § 1.
- **Engine-config symmetry.** Engine-owned knobs named in `design/engine.md`
  must be reachable from every SDK binding in idiomatic form.

CLI is outside both parity claims. It is a separate operator surface and does
not promise flag-for-flag mirroring of SDK verbs or SDK config.

The engine-config symmetry rule applies only to knobs that change engine
behavior after the binding boundary. It does **not** apply to binding-runtime
mechanics that exist only to bridge one host runtime into the engine.

Examples:

- `embedder_pool_size` — engine-owned runtime knob; symmetry required across
  SDK bindings.
- `scheduler_runtime_threads` — engine-owned runtime knob; symmetry required
  across SDK bindings.
- Python `run_in_executor` usage — caller-side runtime pattern, not an engine
  knob.
- NAPI's Tokio `spawn_blocking` handoff — a binding implementation detail,
  separate from the canonical engine settings (`embedder_pool_size`,
  `scheduler_runtime_threads`, `embedder_call_timeout_ms`,
  `provenance_row_cap`, `slow_threshold_ms`, `sync_mode`, and open-time policy
  knobs).

CLI inherits engine defaults unless `interfaces/cli.md` explicitly grants a
flag. That inheritance posture does not weaken the SDK symmetry rule because
CLI is not an SDK binding.

## 7. Lock + process-exclusivity contract

Per `architecture.md` § 5, `ADR-0.6.0-database-lock-mechanism-reader-pool-revision` (#31, supersedes #30), and `ADR-0.8.38-cross-process-readonly-lock-coexistence` (#108), at most **one writable `Engine` instance** per database file may be open at a time, while **multiple concurrent read-only handles** (`Engine::open_readonly` / `openReadonly`) may coexist across processes alongside zero or one live writer. The dual-lockfile protocol uses `{database_path}.lock` (exclusive writer flock, Rust std `File::try_lock`, per-OFD exclusion semantics) paired with `{database_path}.rlock` (never unlinked; shared lock held by live read-only openers, acquired exclusively after `.lock` in `.lock -> .rlock` order during fresh bootstrap and offline exclusive maintenance). Sidecar `.lock` = pre-open fail-fast + operator-diagnostic PID + load-bearing layer for both cross-process and same-process two-writer exclusion. The writer connection runs WAL with default (NORMAL) locking_mode; `PRAGMA locking_mode=EXCLUSIVE` is NOT applied — it is incompatible with the Phase 8 reader pool and cross-process WAL readers because EXCLUSIVE causes SQLite to skip the WAL shared-memory wal-index. Reader connections use default (NORMAL) locking_mode and benefit from WAL multi-reader concurrency (REQ-018). `-shm` is created as a normal WAL artifact (and `open_readonly` supports an `immutable=1` fallback on `0555` read-only directories).

Cross-binding consequences:

- Python in process A holding writable `Engine.open(path)` → TS in process B calling writable `Engine.open(path)` MUST fail with `DatabaseLocked { holder_pid }` regardless of binding identity, while calling `Engine.openReadonly(path)` / `Engine.open_readonly(path)` acquires shared `.rlock` and serves mutation-free reads (mutating verbs fail closed with `ReadOnlyError`). The sidecar flock is the load-bearing layer for cross-process exclusion; it surfaces BEFORE SQLite I/O begins, so `Engine.open` does not pay migration / embedder warmup cost on a doomed open.
- The lock's lifetime is bound to the `Engine` instance; closing or dropping the engine releases it (drops the sidecar lock fd + closes SQLite connections). `Engine.close` is required (REQ-020a; AC-022a).
- Same-process two-writer `Engine` (Python `Engine` and TS `Engine` in the _same_ process targeting the _same_ path) is also forbidden. The second writable `Engine.open` opens a NEW `File` handle for `{database_path}.lock`; per-OFD `flock` semantics return `WouldBlock`, surfacing as `DatabaseLocked`. Bindings do NOT maintain an in-process registry of held paths.
- Path canonicalization: for an existing database, `Engine.open` and `Engine.open_readonly` resolve the
  complete path before deriving `{...}.lock` and `{...}.rlock`, so a final-component symlink and
  its target share one product-lock and recovery-sidecar namespace. A genuinely
  missing fresh path retains normalized-parent-plus-leaf identity; a dangling
  final-component symlink is refused rather than bootstrapped. Bindings do not
  perform their own canonicalization.

The corruption-on-open path (ADR-0.6.0-corruption-open-behavior § 5; AC-035c) MUST release the sidecar lock + close any opened SQLite connection before returning `CorruptionError`. Bindings inherit this guarantee; no binding-level workaround is permitted.

## 8. Logging / tracing subscriber attachment

The engine emits structured lifecycle and diagnostic events (payload authority
in [`lifecycle.md`](lifecycle.md)). Binding adapters attach a host subscriber:

- Python: caller registers a `logging`-backed adapter via a binding-provided helper that maps tracing events into Python `LogRecord`s. The adapter is bounded and best-effort under overload per `ADR-0.8.27-python-subscriber-delivery`; it reports dropped records when delivery resumes. It never calls Python from an engine or SQLite callback thread.
- TypeScript: `attachSubscriber(callback)` installs one replaceable host
  listener. The N-API adapter keeps a bounded owned record queue and sends
  coalesced wakeups to the JavaScript thread. Its callback, overload,
  replacement, close, and process-exit behavior is specified by
  `ADR-0.8.27-typescript-subscriber-delivery`.

- CLI: a console subscriber in human-facing mode remains the intended design,
  but the current CLI has no engine subscriber attachment. Machine-facing
  `--json` output uses the verb-owned shape from `interfaces/cli.md` and
  `design/recovery.md`. `doctor check-integrity` is a single JSON object;
  other verbs own their own machine-readable contract.

The TypeScript queue separates collection from delivery because engine events
can arise while SQLite owns a connection, including inside a C profile
callback. An arbitrary JavaScript listener must not run or block there.
Coalesced data-free wakeups avoid owning a record in N-API's queue; the pinned
napi-rs helper does not reclaim a boxed record on failed enqueue. A bounded
Rust queue and per-turn drain cap bound queued record count and each
event-loop turn, while cumulative loss reporting makes overload visible.
Diagnostic payload bytes have no separate cap. Close detaches at
call entry before scheduling engine shutdown, preserving the public
`Promise<void>` shape and preventing new listener calls after close begins.
Per `ADR-0.8.39 #110`, both the Python and TypeScript drop-on-full paths also
increment the single engine-wide `dropped_events` atomic counter, and the
TypeScript adapter refuses re-entrant `Engine` calls synchronously via an
`IN_SUBSCRIBER` thread-local guard before spawning async tasks.
No binding heartbeat timer is installed: the current engine provides no
operation-scoped progress signal for one to report truthfully.

Python `attach_logging_subscriber` delivers diagnostics through its bounded
native transport and dedicated consumer. It does not add a database mutation
hook, a user-defined SQLite function, or a general callback framework. Rust `Subscriber` remains the engine-owned collection
interface; the Python logger is only a diagnostic consumer.

On a profiled statement, the call path is `rusqlite` connection execution →
SQLite `sqlite3_profile` C callback → engine subscriber registry → Python
adapter queue. The callback may run before the connection, reader worker, or
writer path has released its owned resources. The registry snapshots the
subscriber list, invokes it without the registry mutex, and catches Rust
subscriber panics so they cannot unwind across SQLite's C frame. The Python
adapter only copies an owned record and attempts a short queue insertion on
that producer thread. It never acquires the GIL or calls a Python handler
there. A dedicated delivery worker resolves a weak logger reference and calls
`logger.log(level, message, extra={"fathomdb": payload})`.

The queue holds at most 4096 records per attachment. A full queue drops a
new record and increments a saturating loss count; the worker reports it with
a warning record and then permits normal records to proceed. Consumer
bookkeeping contention is not overload: producer admission uses the bounded
channel independently of that mutex. Exact delivery and phase pairing hold
while capacity is available and the logger is live and functioning.
This is the required tradeoff for a bounded adapter that cannot wait for an
arbitrarily slow handler. Capacity bounds record count, not payload bytes:
the copied SQL text and debug error context have no separate byte cap.
Logging filters, formatting, I/O and exceptions
remain caller-controlled. Handler exceptions are contained and later records
are attempted. A handler that calls back into a FathomDB database operation
on the delivery thread receives `InvalidArgumentError` before engine dispatch;
this blocks recursive search/profile cycles. The worker holds no engine or
queue lock while invoking Python.

Each Python Engine has one active logger attachment. Replacement disables and
clears the old queue before installing the new attachment; an already running
old callback may finish. The subscription is detached through its RAII handle.
Close and logger collection stop new delivery without waiting for a blocked
handler. At most one retiring worker may coexist with the active worker;
further replacement while it is blocked raises `OverloadedError` and leaves
the active logger intact. Before the first attachment, there is no Python
delivery worker or queue. A detached worker may outlive replacement or close
until its already running handler returns; close never waits for it.

Engine events do not currently carry a public operation ID or an
operation-scoped heartbeat producer. A binding timer would establish only
that its worker is alive, not that SQLite, projection or a provider operation
is progressing. The former Python interval argument is therefore removed by
the accepted successor ADR. Durable actuation operation IDs are idempotency
keys, not diagnostic correlation IDs. A future progress/heartbeat API needs
an engine-owned producer and a separately reviewed event contract.

Across bindings, the _engine event payload_ is wire-stable: same field names,
same types, same lifecycle phase tag enum (AC-001). The host adapter MAY
translate or derive **host-native required fields** from the engine event when
the host logger backend requires them. Engine event fields appear under a
stable `fathomdb` payload key in the host record so downstream filters can
target them precisely; the engine never emits a host-named field directly.

### `fathomdb` payload envelope

Within the host record, the stable `fathomdb` payload key carries one of these
surface shapes:

- engine event: `phase`, `source`, `category`, and optional `code`; no current
  operation identity field
- counter snapshot: `counter_snapshot`
- profile record: `profile_record`
- slow-statement signal: `slow_statement`
- stress-failure payload: `stress_failure`
- migration step event: `migration_step`
- Python adapter overload: `dropped_records`

The current Python adapter delivers engine events, profiles, slow-statement
signals, debug stress failures, and overload warnings. Counter snapshots are
pulled through `Engine.counters`; the adapter does not fabricate a counter or
migration-step LogRecord when the engine has not supplied one. The envelope
list above names cross-surface payload families, not a guarantee that every
producer emits every family on every operation.

Ownership split:

- `design/lifecycle.md` owns `phase`, `source`, `category`,
  `counter_snapshot`, `profile_record`, and `stress_failure`
- `design/migrations.md` owns `migration_step`
- binding adapters own how these are embedded into host-native logger records

Acceptance note: current ACs lock the typed payload members more directly than
the outer `fathomdb` envelope key. Do not rename the envelope key without
updating both this file and the interface docs.

Default subscriber posture: when no subscriber is registered, the engine writes nothing — no log files, no stderr noise (AC-002).

## 9. Build / packaging strategy

Binding-shipping protocol — the canonical build entry point per binding. (CI smoke gates and post-publish verification are owned by `design/release.md` per architecture.md § 2; this file commits only the per-binding build path.)

| Binding    | Build path                                                                                | Authoritative source                                       |
| ---------- | ----------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| Python     | `scripts/setup-python-owned.sh --provision` (PyO3 cdylib package `fathomdb` under `src/python/`)         | architecture.md § 1; `src/python/README.md` |
| TypeScript | `npm install` against `src/ts/` (napi-rs cdylib package `fathomdb` under `src/ts/`)       | architecture.md § 1; ADR-0.6.0-typescript-api-shape        |
| CLI        | `cargo build --release -p fathomdb-cli` (crates.io + PyPI `fathomdb-cli` wheel); 5-target GitHub Release archives built with `--features default-embedder` (`fathomdb-<ver>-<target>.{tar.gz,zip}` + `.sha256`) | ADR-0.6.0-cli-scope; ADR-0.6.0-tier1-ci-platforms; ADR-0.8.39 |

CI build, per-binding smoke testing, and post-publish verification (memory `feedback_release_verification`; AC-056) are owned by `design/release.md`. Developer ergonomics (e.g. "do not manually `cargo build && cp`") are out of scope here and live in `src/python/README.md` / contributor docs.

### Owned Python feature selection

`scripts/setup-python-owned.sh` keeps the checkout-owned noneditable build,
install, native probe and existing receipt as one path. No arguments still means
`--build` with the Pyproject Maturin features and its normal compatibility policy.
`--build` and `--provision` additionally accept `--features LIST` and
`--compatibility linux`, each at most once. `LIST` is a nonempty comma-separated
list of distinct exact feature names from the Python crate's Cargo `[features]`,
plus the required `pyo3/extension-module`. An explicit list replaces the selected
Pyproject list; Cargo remains responsible for implied features. No arbitrary
dependency-feature paths, whitespace, empty elements or unknown names are accepted.
The compatibility override deliberately supports only the host-local `linux`
recipe; it does not introduce a release artifact or portability guarantee.

Parse all arguments and validate feature names before package installation or
wheel building. Reject missing/empty values, repeated options, unknown options,
extra mode arguments and build options with `--check-ownership`. Pass selected
features and optional compatibility as separate subprocess argv entries, never
shell text. The existing receipt records the selected feature string and
`compatibility` (`null` when omitted), matching the actual build argv. Preserve
all current ownership, pinned-tool, wheel installation and native identity checks.

For the Slice30 F embedding artifact, source the existing CUDA artifact contract
and use `--build --features "$CUDA_PYTHON_FEATURES" --compatibility linux`.
Installed healthy qualification that exercises both GPU components instead uses
`--features pyo3/extension-module,embed-cuda,rerank-cuda`; its separate instrumented
counterpart adds `cuda-pool-observer`. The observer stays absent from shipping
artifacts. Host-local builds retain the existing CUDA12.6 `PATH`, `CUDA_PATH`,
`LIBRARY_PATH` and owned `CARGO_TARGET_DIR` recipe; setup changes no toolkit,
driver, runtime policy or qualification scope. Fixture tests in
`scripts/tests/test_setup_python_owned.sh` prove defaults, explicit argv/receipt
selection and refusal before build/install using fake tools; they need no native
build, GPU or model execution.

## 10. Recovery surface unreachability

The bindings collectively MUST NOT expose any recovery verb on the SDK surface. (REQ-037, REQ-054, REQ-031d; gated by AC-057a + AC-035d.) Recovery is invoked exclusively via the CLI binary `fathomdb recover` and `fathomdb doctor <verb>`. The application SDK contains no path that mutates a corruption-marked database.

This is a _non-presence_ claim, not a per-binding signature, and is therefore owned here rather than in `interfaces/{python,ts}.md`.

## 11. Failure modes + recovery

| Failure mode                            | Surfacing                                                                                                          | Bindings contract                                                                                                                                                                                                                                                                                                           |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Lock contention on open                 | `DatabaseLocked` per § 3 + § 7                                                                                     | Every binding maps identically; no retry loop in the binding.                                                                                                                                                                                                                                                               |
| Corruption on open                      | `CorruptionError` carrying `detail` per § 3 + ADR-0.6.0-corruption-open-behavior                                   | Every binding surfaces `detail` as a structurally-typed object (not a stringified blob) exposing `recovery_hint.code` (idiomatic casing per binding) as the stable dispatch key, per ADR-corruption-open-behavior § 2. Exact attribute spelling owned by `interfaces/{python,ts}.md`. Bindings do NOT auto-invoke recovery. |
| Embedder identity mismatch              | `EmbedderIdentityMismatchError` per § 3                                                                            | Bindings do NOT auto-rebuild and 0.6.0 provides no open-time bypass. Caller must resolve the mismatch outside the SDK surface.                                                                                                                                                                                              |
| Schema migration failure                | `MigrationError` per § 3                                                                                           | Bindings surface per-step duration + failure reason from the engine's structured open result (REQ-042).                                                                                                                                                                                                                     |
| Write validation failure (JSON Schema)  | `SchemaValidationError` per § 3                                                                                    | Surfaces save-time, pre-commit (AC-060b); engine state is unchanged after rejection. Bindings do NOT pre-validate.                                                                                                                                                                                                          |
| Engine.close while writes in flight     | `ClosingError` per § 3 (variant per ADR-0.6.0-error-taxonomy § Consequences)                                       | Bindings surface as a typed close-race error; `Engine.close` itself is required (REQ-020a; AC-022a) and bindings do not auto-retry.                                                                                                                                                                                         |
| Backpressure exhaustion / overload      | `OverloadedError` per § 3 (variant per ADR-0.6.0-error-taxonomy + ADR-0.6.0-projection-model layer-4 backpressure) | Bindings surface as a typed overload error; do NOT auto-retry; caller decides retry policy.                                                                                                                                                                                                                                 |
| Provider call blocks or fails | The engine enforces one queue-plus-service deadline (default 30 s); a started failure/timeout follows the operation's error or fallback rule. | Python and TypeScript currently expose default-or-none engine embedder selection, not a custom callback bridge. |

## 12. Boundaries with `interfaces/*.md`

| Lives here (`design/bindings.md`)                                           | Lives there (`interfaces/{python,ts,cli}.md`)                                  |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| Surface-set parity claim across all bindings                                | The exact public symbol list per binding                                       |
| Error-mapping protocol (the matrix itself lives in `design/errors.md`)      | Per-language stability posture, deprecation notes, exception hierarchy diagram |
| Async dispatch model + how Invariants A–D manifest per binding              | Per-symbol async/sync signature, parameter types, return types                 |
| Marshalling protocol (typed boundary; vector encoding; JSON-Schema cadence) | Per-language type names, type aliases, idiomatic accessors                     |
| Embedder identity invariant across bindings                                 | Per-binding `Embedder` trait/protocol shape and impl examples                  |
| Config knob parity claim                                                    | Per-language config object shape, kwargs spelling, CLI flag name               |
| Lock contract across bindings                                               | (Not duplicated; cite this file.)                                              |
| Logging schema invariance                                                   | Per-binding subscriber registration call signature                             |
| Build/packaging strategy across bindings                                    | (Not duplicated; cite this file.)                                              |
| Recovery non-presence claim                                                 | Per-binding surface enumeration that incidentally satisfies it                 |

## 13. ADR + REQ + AC trace

**ADRs owned/cross-cited by this design doc:**

- ADR-0.6.0-async-surface (Invariants A–D; Path 1 / Path 2)
- ADR-0.6.0-python-api-shape
- ADR-0.6.0-typescript-api-shape
- ADR-0.6.0-cli-scope
- ADR-0.6.0-error-taxonomy (variant table = canonical mapping source)
- ADR-0.6.0-prepared-write-shape (typed write boundary materialization in bindings)
- ADR-0.6.0-typed-write-boundary
- ADR-0.6.0-zerocopy-blob (vector encoding boundary)
- ADR-0.6.0-vector-identity-embedder-owned + ADR-0.6.0-embedder-protocol (cross-binding identity invariant)
- ADR-0.6.0-json-schema-policy (save-time validation behavior)
- ADR-0.6.0-corruption-open-behavior (cross-binding corruption surface)
- ADR-0.6.0-tier1-ci-platforms (per-binding smoke gate)
- ADR-0.6.0-deprecation-policy-0-5-names

**REQs covered:**

- REQ-053 (governed SDK surface — allowlist + parity) — § 1
- REQ-054 (recovery CLI-only) — § 10
- REQ-037 (SDK unreachability of recovery) — § 10
- REQ-056 (typed errors) — § 3
- REQ-020a (close releases lock) — § 7
- REQ-031d (refuse-on-corruption) — § 11 + § 3
- REQ-042 (open reports migration progress) — § 11
- REQ-046a/b (deprecation discipline at the bindings facade) — delegated to `interfaces/{python,ts,cli}.md` for messaging shape; this file commits no deprecation contract
- REQ-047 (embedder version-skew detection at resolution) — § 5 (via ADR-0.6.0-vector-identity-embedder-owned + the `fathomdb-embedder-api` semver-pinned trait crate per architecture.md § 1; skew detected at link/resolution time, not by bindings at runtime)

**ACs cited:**

- AC-001 (lifecycle phase tag enum) — § 8
- AC-002 (no log files without subscriber) — § 8
- AC-022a (close releases lock) — § 7
- AC-035a/b/c/d (corruption refuse + shape + lock release + recovery CLI-only) — § 7, § 10, § 11
- AC-056 (registry-installed wheel smoke gate) — § 9
- AC-074 (governed SDK surface set — allowlist + parity + recovery-denylist + typed boundary) — § 1
- AC-057a (superseded by AC-074; its recovery-non-presence clause still gated in the byte-frozen § 10) — § 10
- AC-060a (typed errors per variant) — § 3
- AC-060b (JSON-Schema save-time cadence) — § 4

## 14. Invariants summary (no speculative knobs)

The bindings layer is normative on:

1. Governed SDK surface — a curated, parity-locked application-command allowlist (a verb appears in every SDK binding or none; no recovery on SDK).
2. Error-mapping _protocol_ (one class per variant; typed attrs; single rooted hierarchy; no string-pattern dispatch). The matrix itself lives in `design/errors.md`.
3. Dispatch model and Invariant A–D no-escape-hatch posture.
4. Typed write boundary across bindings.
5. JSON-Schema save-time validation cadence (no binding-side pre-validation).
6. Cross-binding embedder identity.
7. Engine-config knob symmetry across SDK bindings; binding-runtime mechanics
   like the TS dispatch pool are not canonical engine knobs.
8. Lock contract uniformity (sidecar flock per ADR #31, supersedes #30; writer connection uses default (NORMAL) locking_mode in WAL — EXCLUSIVE was dropped to admit the reader pool).
9. Logging engine-event payload wire-stability (host-native fields derived by adapter).
10. Recovery non-presence on SDK surface.

The bindings layer is _non-normative_ on (delegated to per-language `interfaces/*.md`): exact symbol names, parameter spellings, idiomatic casing, deprecation messaging, per-language documentation tone, hierarchy diagram presentation, ergonomic shortcuts that do not change semantics.

This file commits no knobs that are not already committed by an upstream ADR. It does not introduce a new `BindingsConfig` struct, a new dispatch model, or a new error class.

## 15. Followups out of scope here

- Subprocess bridge wire format (FU-WIRE15; ADR-0.6.0-subprocess-bridge-deferral; revisit 0.8.0).
- Embedder cancellation semantics (cited under ADR-0.6.0-async-surface followups).
- Asyncio-first Python API (not 0.6.0; sync is settled).
- Streaming result cursors across the FFI boundary (rejected for 0.6.0; results are owned/materialized per § 4).

## 16. Critic + lock protocol

Per `plan.md` Phase 3 step 4, this draft is critic-passed by `architecture-inspector` (cross-cutting design with strong ADR coupling). Findings applied; HITL gate before status flip to `locked`.

## 0.8.37 Cross-Binding Contracts (Slices 20, 40A, 40B, 50)

- **Bounded CE observations & windows (Slice 20, `ADR #106`):** Rust (`fathomdb`
  facade + `fathomdb-sdk`), Python (`_sdk_search.py`), and TypeScript
  (`search.ts`) expose `CeWindowOptions` / `CeSearchOptions` / `CeObservations`
  with exact UTF-8 winning spans, finite raw logits, and fail-closed validation;
  `fathomdb-mcp` explicitly refuses CE window/observation controls before search.
- **Stateless exact evidence packaging (Slice 40A):** The shared pure engine
  kernel in `evidence_pack.rs` owns UTF-8 source extraction, structural
  SHA/locator validation, framing-inclusive rendering, and CE-source mapping
  (`pack_evidence`, `map_ce_winner_to_evidence`). The Rust application SDK wraps
  errors; Python (`_sdk_evidence_pack.py`) and TypeScript (`evidence-pack.ts`)
  convert only reviewed identity/body fields over two closed bounded JSON
  bridges without cloning unrelated resolved properties/dependencies/explanations.
  `context_pack` and the curated lower-level facade are unchanged; the governed
  manifest adds two package operations (`63` live, `105` signed spellings, pin
  `468744b8f`) without an Engine method, and `fathomdb-mcp` intentionally
  excludes these stateless helpers. Each language preflights raw arity and
  text/identity size before additional wire copies.
- **Group-aware bounded grouping (Slice 40B, `ADR #107`):** `CollapseOptions`
  and `GroupingDiagnostics` (`GroupingSourceDiagnostics`,
  `GroupingStageDiagnostics`) marshal across Rust (`4` facade allowlist types
  `55 -> 59`), Python (`fathomdb-py/src/grouped_output.rs`), TypeScript
  (`src/ts/src/search.ts`), and MCP (`fathomdb-mcp/src/grouped.rs`, `ledger.rs`
  shared 16 MiB output byte ledger) with active-only CPV authority, truthful
  `domain_complete`/`stop_reason`/`source_domains_complete`, and reusable frozen
  eligibility.
- **Compatible precomputed query vectors (Slice 50, `ADR #67` amendment):**
  `QueryVectorInput` and `QueryVectorRepresentation` (`2` facade allowlist types
  `59 -> 61`, `0` governed-op/pin delta) marshal across Rust, Python
  (`_sdk_search.py` / `_sdk_evidence.py`), TypeScript (`search.ts` /
  `evidence.ts`), and MCP (`fathomdb-mcp/src/tools.rs`, `grouped.rs`) under
  `EmbedderChoice::None` with fail-closed validation, `-0.0 -> +0.0`
  canonicalization, `SERVING_DOMAIN_V4` profile hashing, `0x51` 65-byte
  `EvidenceRefV1` commitment binding, and strict frozen/evidence context-auth
  precedence.
