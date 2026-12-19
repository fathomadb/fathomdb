// AC-060a — typed error payload coverage for the napi-rs binding.
//
// The engine returns enum variants with typed fields; the binding
// translator (`engine_error_to_napi` / `engine_open_error_to_napi`)
// encodes those fields in a JSON envelope that the TS-side
// `rethrowTyped` reconstitutes into typed leaf classes. Mirrors
// `src/python/tests/test_typed_errors.py` from Phase 11a.

import test from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";

import { Engine, ScopePolicy } from "../src/index.js";
import {
  CorruptionError,
  CudaContextLostError,
  CudaPoolExhaustedError,
  CudaPrivateBuildRefusedError,
  DatabaseLockedError,
  EmbedDevicePolicyError,
  RerankerDevicePolicyError,
  EmbedderDimensionMismatchError,
  EmbedderError,
  EmbedderIdentityMismatchError,
  EmbedderNotConfiguredError,
  EmbedderRequiredError,
  FathomDbError,
  InvalidArgumentError,
  KindNotVectorIndexedError,
  ReadOnlyError,
  rethrowTyped,
  ScopeViolationError,
  VectorError,
  WriteValidationError,
} from "../src/errors.js";
import { freshDbPath } from "./helpers.js";

test("DatabaseLockedError carries holderPid attr", () => {
  const err = new DatabaseLockedError({ holderPid: 12345 });
  assert.equal(err.holderPid, 12345);
});

test("opening the same database twice surfaces DatabaseLockedError with holderPid", async () => {
  const path = freshDbPath();
  const a = await Engine.open(path);
  try {
    await assert.rejects(
      () => Engine.open(path),
      (err: unknown) => {
        assert.ok(err instanceof DatabaseLockedError, "must be DatabaseLockedError");
        assert.ok(err instanceof FathomDbError);
        const holder = (err as DatabaseLockedError).holderPid;
        assert.ok(
          holder === undefined || typeof holder === "number",
          "holderPid must be undefined or number",
        );
        return true;
      },
    );
  } finally {
    await a.close();
  }
});

test("CorruptionError carries typed kind/stage/recoveryHintCode/docAnchor", () => {
  const err = new CorruptionError({
    kind: "HeaderMalformed",
    stage: "HeaderProbe",
    recoveryHintCode: "E_CORRUPT_HEADER",
    docAnchor: "design/recovery.md#header-malformed",
  });
  assert.equal(err.kind, "HeaderMalformed");
  assert.equal(err.stage, "HeaderProbe");
  assert.equal(err.recoveryHintCode, "E_CORRUPT_HEADER");
  assert.equal(err.docAnchor, "design/recovery.md#header-malformed");
});

test("EmbedderDimensionMismatchError carries typed stored/supplied", () => {
  const err = new EmbedderDimensionMismatchError({ stored: 384, supplied: 768 });
  assert.equal(err.stored, 384);
  assert.equal(err.supplied, 768);
  assert.equal(typeof err.stored, "number");
  assert.equal(typeof err.supplied, "number");
});

test("EmbedderIdentityMismatchError carries typed identity attrs", () => {
  const err = new EmbedderIdentityMismatchError({
    storedName: "model-a",
    storedRevision: "0",
    suppliedName: "model-b",
    suppliedRevision: "1",
  });
  assert.equal(err.storedName, "model-a");
  assert.equal(err.storedRevision, "0");
  assert.equal(err.suppliedName, "model-b");
  assert.equal(err.suppliedRevision, "1");
});

test("EmbedderNotConfiguredError is a distinct leaf under EmbedderError", () => {
  const err = new EmbedderNotConfiguredError("no embedder");
  assert.ok(err instanceof EmbedderNotConfiguredError);
  assert.ok(err instanceof EmbedderError);
  assert.ok(err instanceof FathomDbError);
  assert.notEqual(EmbedderNotConfiguredError, EmbedderError);
});

test("EmbedderRequiredError initializes its typed configuration payload", () => {
  const remediations = [
    "configure_default_embedder",
    "configure_caller_embedder",
    "submit_non_embedding_input",
  ];
  const err = new EmbedderRequiredError("embedder required", {
    operation: "graph_edge_body_projection",
    state: "blocked",
    remediations,
    documentationUrl: "https://fathomdb.dev/errors/FDB_EMBEDDER_REQUIRED",
  });

  assert.equal(err.code, "FDB_EMBEDDER_REQUIRED");
  assert.equal(err.operation, "graph_edge_body_projection");
  assert.equal(err.state, "blocked");
  assert.deepEqual(err.remediations, remediations);
  assert.equal(err.documentationUrl, "https://fathomdb.dev/errors/FDB_EMBEDDER_REQUIRED");
  assert.ok(err instanceof EmbedderError);
});

test("EmbedDevicePolicyError rehydrates the native policy envelope", () => {
  assert.throws(
    () =>
      rethrowTyped(
        new Error(
          JSON.stringify({
            code: "FDB_EMBED_DEVICE_POLICY",
            message: "CUDA support is not compiled into this executable",
            payload: { kind: "cuda_not_compiled", ordinal: 2 },
          }),
        ),
      ),
    (error: unknown) => {
      assert.ok(error instanceof EmbedDevicePolicyError);
      assert.ok(error instanceof EmbedderError);
      assert.equal(error.kind, "cuda_not_compiled");
      assert.equal(error.ordinal, 2);
      return true;
    },
  );
});

test("RerankerDevicePolicyError rehydrates a forced runtime failure envelope", () => {
  assert.throws(
    () =>
      rethrowTyped(
        new Error(
          JSON.stringify({
            code: "FDB_RERANKER_DEVICE_POLICY",
            message: "forced CUDA device 1 became unavailable during reranking",
            payload: { kind: "cuda_probe_failed", ordinal: 1 },
          }),
        ),
      ),
    (error: unknown) => {
      assert.ok(error instanceof RerankerDevicePolicyError);
      assert.ok(error instanceof EmbedderError);
      assert.equal(error.kind, "cuda_probe_failed");
      assert.equal(error.ordinal, 1);
      return true;
    },
  );
});

test("KindNotVectorIndexedError is a distinct leaf under VectorError", () => {
  const err = new KindNotVectorIndexedError("kind X not vector indexed");
  assert.ok(err instanceof KindNotVectorIndexedError);
  assert.ok(err instanceof VectorError);
  assert.ok(err instanceof FathomDbError);
  assert.notEqual(KindNotVectorIndexedError, VectorError);
});

// ---------------------------------------------------------------------------
// 0.8.20 Slice 22 (R-20-VC) — decision #18: the PAYLOAD cost of one family
// ---------------------------------------------------------------------------

test("decision #18: an unsatisfiable window crosses the napi envelope as FDB_WRITE_VALIDATION", async () => {
  // BREAKING BEHAVIOUR CHANGE. It used to cross as `FDB_INVALID_ARGUMENT` with
  // the offending bounds in `message`. `EngineError::WriteValidation` is a UNIT
  // variant, so the napi translator emits a fixed message-less envelope
  // (`CODE_WRITE_VALIDATION`, "write validation error", `data: null`) — the
  // bounds are no longer recoverable from the error. Recorded in the CHANGELOG.
  const engine = await Engine.open(freshDbPath(), { useDefaultEmbedder: false });
  try {
    await assert.rejects(
      () =>
        engine.write([
          {
            kind: "doc",
            body: "ok",
            logicalId: "W1",
            sourceId: "ts-test:decision-18",
            validFrom: 2000,
            validUntil: 1000,
          },
        ]),
      (err: unknown) => {
        assert.ok(err instanceof WriteValidationError, "must be WriteValidationError");
        assert.ok(!(err instanceof InvalidArgumentError), "must not be InvalidArgumentError");
        // The accepted diagnostic loss, asserted so it cannot regress silently.
        assert.ok(
          !/2000/.test((err as Error).message) && !/1000/.test((err as Error).message),
          `the bounds are NOT carried any more; got ${JSON.stringify((err as Error).message)}`,
        );
        return true;
      },
    );
  } finally {
    await engine.close();
  }
});

// ---------------------------------------------------------------------------
// 0.8.28 Slice 30 (R30-04) — the three CUDA pool kinds
// ---------------------------------------------------------------------------

function rehydrate(code: string, message: string, payload: Record<string, unknown>): unknown {
  try {
    rethrowTyped(new Error(JSON.stringify({ code, message, payload })));
  } catch (error) {
    return error;
  }
  throw new Error("rethrowTyped must throw");
}

test("CudaPoolExhaustedError rehydrates with its typed payload", () => {
  const error = rehydrate("FDB_CUDA_POOL_EXHAUSTED", "rerank forward: out of memory", {
    ordinal: 0,
    maxSizeBytes: 3 * 2 ** 30,
    message: "rerank forward: out of memory",
  });
  assert.ok(error instanceof CudaPoolExhaustedError);
  assert.ok(error instanceof EmbedderError);
  assert.ok(error instanceof FathomDbError);
  assert.equal(error.code, "FDB_CUDA_POOL_EXHAUSTED");
  assert.equal(error.ordinal, 0);
  assert.equal(error.maxSizeBytes, 3 * 2 ** 30);
  assert.equal(error.message, "rerank forward: out of memory");
  assert.equal(error.name, "CudaPoolExhaustedError");
});

test("CudaContextLostError keeps 64-bit context ids exact as strings", () => {
  const error = rehydrate("FDB_CUDA_CONTEXT_LOST", "CUDA context lost", {
    recordedContextId: "18446744073709551615",
    currentContextId: null,
    driverError: "CUDA_ERROR_CONTEXT_IS_DESTROYED",
    operation: "embed forward",
  });
  assert.ok(error instanceof CudaContextLostError);
  assert.ok(error instanceof EmbedderError);
  assert.equal(error.code, "FDB_CUDA_CONTEXT_LOST");
  assert.equal(error.recordedContextId, "18446744073709551615");
  assert.equal(error.currentContextId, null);
  assert.equal(error.driverError, "CUDA_ERROR_CONTEXT_IS_DESTROYED");
  assert.equal(error.operation, "embed forward");

  const replaced = rehydrate("FDB_CUDA_CONTEXT_LOST", "CUDA context replaced", {
    recordedContextId: "1",
    currentContextId: "2",
    driverError: "d",
    operation: "o",
  });
  assert.ok(replaced instanceof CudaContextLostError);
  assert.equal(replaced.currentContextId, "2");
});

test("CudaPrivateBuildRefusedError rehydrates with its typed payload", () => {
  const error = rehydrate("FDB_CUDA_PRIVATE_BUILD_REFUSED", "refused", {
    ordinal: 1,
    message: "refused",
  });
  assert.ok(error instanceof CudaPrivateBuildRefusedError);
  assert.ok(error instanceof EmbedderError);
  assert.equal(error.code, "FDB_CUDA_PRIVATE_BUILD_REFUSED");
  assert.equal(error.ordinal, 1);
  assert.equal(error.message, "refused");
});

test("the CUDA pool classes are distinct leaves", () => {
  assert.notEqual(CudaPoolExhaustedError, EmbedderError);
  assert.ok(!(Object.create(CudaPoolExhaustedError.prototype) instanceof CudaContextLostError));
  assert.ok(
    !(Object.create(CudaPrivateBuildRefusedError.prototype) instanceof CudaPoolExhaustedError),
  );
});


for (const [field, update] of [
  ["name", "UPDATE _fathomdb_embedder_profiles SET name=X'00' WHERE profile='default'"],
  ["revision", "UPDATE _fathomdb_embedder_profiles SET revision=X'00' WHERE profile='default'"],
  ["dimension", "UPDATE _fathomdb_embedder_profiles SET dimension=-1 WHERE profile='default'"],
] as const) {
  test(`installed ${field} profile corruption preserves typed admission and reopen`, async () => {
    const path = freshDbPath();
    const engine = await Engine.open(path, { useDefaultEmbedder: false });
    try {
      await engine.write([{ kind: "note", logicalId: "persisted", body: "typedopen persisted", sourceId: "qualification:profile" }]);
    } finally {
      await engine.close();
    }
    const connection = new DatabaseSync(path);
    const original = connection.prepare("SELECT name,revision,dimension FROM _fathomdb_embedder_profiles WHERE profile='default'").get();
    assert.ok(original);
    try {
      connection.exec(update);
    } finally {
      connection.close();
    }
    for (let attempt = 0; attempt < 2; attempt++) {
      await assert.rejects(() => Engine.open(path, { useDefaultEmbedder: false }), (error: unknown) => {
        assert.ok(error instanceof CorruptionError);
        assert.equal(error.kind, "EmbedderIdentityDrift");
        assert.equal(error.stage, "EmbedderIdentity");
        assert.equal(error.recoveryHintCode, "E_CORRUPT_EMBEDDER_IDENTITY");
        assert.equal(error.docAnchor, "design/recovery.md#embedder-identity-drift");
        return true;
      });
    }
    const restored = new DatabaseSync(path);
    try {
      restored.prepare("UPDATE _fathomdb_embedder_profiles SET name=?,revision=?,dimension=? WHERE profile='default'").run(original["name"]!, original["revision"]!, original["dimension"]!);
    } finally {
      restored.close();
    }
    const reopened = await Engine.open(path, { useDefaultEmbedder: false });
    try {
      assert.equal((await reopened.searchTextOnly("typedopen")).results[0]!.body, "typedopen persisted");
    } finally {
      await reopened.close();
    }
  });
}

test("ScopeViolationError rehydrates and rejects read-only scoped writes", async () => {
  const rehydrated = rehydrate("FDB_SCOPE_VIOLATION", "write scope denied", {});
  assert.ok(rehydrated instanceof ScopeViolationError);
  assert.ok(rehydrated instanceof FathomDbError);
  assert.ok(!(rehydrated instanceof InvalidArgumentError));
  assert.equal(rehydrated.code, "FDB_SCOPE_VIOLATION");
  assert.equal(rehydrated.message, "write scope denied");

  const engine = await Engine.open(freshDbPath(), {
    useDefaultEmbedder: false,
    scopePolicy: ScopePolicy.readOnly(["agent-a"]),
  });
  try {
    await assert.rejects(
      engine.write([{ kind: "note", body: "denied", sourceId: "typed-scope" }]),
      (error: unknown) => {
        assert.ok(error instanceof ScopeViolationError);
        assert.ok(error instanceof FathomDbError);
        assert.equal(error.code, "FDB_SCOPE_VIOLATION");
        return true;
      },
    );
  } finally {
    await engine.close();
  }
});

test("ReadOnlyError rehydrates from FDB_READ_ONLY envelope", () => {
  const rehydrated = rehydrate(
    "FDB_READ_ONLY",
    "engine was opened read-only; mutations are forbidden",
    {},
  );
  assert.ok(rehydrated instanceof ReadOnlyError);
  assert.ok(rehydrated instanceof FathomDbError);
  assert.ok(!(rehydrated instanceof ScopeViolationError));
  assert.equal(rehydrated.code, "FDB_READ_ONLY");
  assert.equal(rehydrated.message, "engine was opened read-only; mutations are forbidden");
});
