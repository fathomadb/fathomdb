// Slice 56 (`M56-4`) — Zero-dep seeded PRNG (`mulberry32`) stateful + boundary
// suite covering both `(standard + autonomous)` and `(external_litestream +
// explicit_maintenance)` erasure lifecycles, `Engine.openReadonly`, `actuate`
// replay/conflict, `write`, `backup`, `status`, and `ReadOnlyError` enforcement.

import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  ActuationError,
  Engine,
  InvalidArgumentError,
  MaintenanceError,
  ReadOnlyError,
  read,
  type ActuationBatchV1,
  type ActuationReceiptV1,
  type WalReplicationMode,
} from "../src/index.js";

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function randInt(rng: () => number, maxExclusive: number): number {
  return Math.floor(rng() * maxExclusive);
}

function makeActuation(
  operationId: string,
  logicalId: string,
  body: string,
  sourceId: string,
  revId: string,
): ActuationBatchV1 {
  return {
    schemaVersion: 1,
    operationId,
    operations: [
      {
        type: "put_canonical_node",
        record: {
          kind: "doc",
          body,
          sourceId,
          logicalId,
          provenance: {
            schemaVersion: 1,
            role: "canonical",
            artifactRevisionId: revId,
            sourceVersionId: `sv-${revId}`,
          },
        },
      },
    ],
  };
}

const TOTAL_CASES = Math.max(50, Number.parseInt(process.env.FATHOMDB_S56_TS_CASES ?? "60", 10));

test(`Slice 56 (M56-4): ${TOTAL_CASES} randomized stateful Stage 1 & boundary sequences`, async () => {
  const rng = mulberry32(0x56_75_0838);

  for (let caseIdx = 0; caseIdx < TOTAL_CASES; caseIdx++) {
    const dir = mkdtempSync(join(tmpdir(), `fathomdb-s56-ts-${caseIdx}-`));
    const dbPath = join(dir, "store.sqlite");
    const useLitestream = caseIdx % 2 === 1;
    const mode: WalReplicationMode = useLitestream ? "external_litestream" : "standard";
    const policy = useLitestream ? "explicit_maintenance" : "autonomous";

    let engine: Engine | null = null;
    let ro: Engine | null = null;

    try {
      if (useLitestream) {
        // Fail-closed guard: external_litestream with autonomous/unspecified must reject with zero files.
        await assert.rejects(
          Engine.open(dbPath, { engineConfig: { walReplicationMode: "external_litestream" } }),
          InvalidArgumentError,
        );
        assert.equal(existsSync(dbPath), false);
      }

      const dbEngine = await Engine.open(dbPath, {
        engineConfig: {
          physicalErasurePolicy: policy,
          walReplicationMode: mode,
          schedulerRuntimeThreads: 1,
        },
      });
      engine = dbEngine;

      const live = new Map<string, { sourceId: string; body: string }>();
      const sourceCanaries = new Map<string, string[]>();
      const erasedCanaries = new Set<string>();
      let keySeq = 1;
      let backupSeq = 0;

      const steps = 6 + randInt(rng, 6);
      for (let step = 0; step < steps; step++) {
        const op = randInt(rng, 6);

        if (op === 0) {
          // write node (plain or canary)
          const slot = randInt(rng, 4);
          const srcSlot = randInt(rng, 3);
          const lid = `n-${slot}`;
          const sid = `src-${srcSlot}`;
          const isCanary = rng() < 0.5;
          let body: string;
          if (isCanary) {
            const canary = `TS_S56_CANARY_${caseIdx}_${step}_${srcSlot}`;
            const list = sourceCanaries.get(sid) ?? [];
            list.push(canary);
            sourceCanaries.set(sid, list);
            body = `record ${canary} content`;
          } else {
            body = `plain node c=${caseIdx} s=${step}`;
          }
          await dbEngine.write([{ kind: "doc", body, sourceId: sid, logicalId: lid }]);
          live.set(lid, { sourceId: sid, body });
        } else if (op === 1) {
          // actuate + byte-identical replay + altered-payload conflict refusal
          const slot = randInt(rng, 4);
          const srcSlot = randInt(rng, 3);
          const lid = `act-${slot}`;
          const sid = `src-${srcSlot}`;
          const opId = `ts-op-${caseIdx}-${step}`;
          const revId = `ts-rev-${caseIdx}-${step}`;
          const body = `actuated payload c=${caseIdx} s=${step}`;
          const batch = makeActuation(opId, lid, body, sid, revId);
          const r1: ActuationReceiptV1 = await dbEngine.actuate(batch);
          const r2: ActuationReceiptV1 = await dbEngine.actuate(batch);
          assert.deepEqual(r2, r1);
          const conflict = makeActuation(opId, lid, `${body} altered`, sid, revId);
          await assert.rejects(() => dbEngine.actuate(conflict), ActuationError);
          live.set(lid, { sourceId: sid, body });
        } else if (op === 2) {
          // toggle openReadonly + verify ReadOnlyError on mutating calls
          if (ro === null) {
            const roHandle = await Engine.openReadonly(dbPath, {
              engineConfig: { walReplicationMode: mode },
            });
            ro = roHandle;
            assert.equal(roHandle.isReadonly, true);
            await assert.rejects(
              () => roHandle.write([{ kind: "doc", body: "denied", sourceId: "ro-src" }]),
              ReadOnlyError,
            );
          } else {
            await ro.close();
            ro = null;
          }
        } else if (op === 3) {
          // policy-accurate erasure + raw-byte canary scan
          const srcSlot = randInt(rng, 3);
          const sid = `src-${srcSlot}`;
          if (ro !== null) {
            await ro.close();
            ro = null;
          }
          if (policy === "autonomous") {
            await dbEngine.eraseSource(sid);
          } else {
            await assert.rejects(() => dbEngine.eraseSource(sid), MaintenanceError);
            const key = keySeq.toString(16).padStart(32, "0");
            keySeq += 1;
            const handle = await dbEngine.beginErasureMaintenance(2000);
            try {
              const accepted = await handle.queuePhysicalErasure(
                { kind: "source_all_at_cut", sourceId: sid },
                key,
              );
              assert.equal(accepted.outcome, "accepted");
              if (accepted.outcome !== "accepted") throw new Error("unexpected queue outcome");
              const completed = await handle.completePhysicalErasure(accepted.ticket);
              assert.equal(completed.outcome, "complete");
            } finally {
              await handle.close();
            }
          }
          for (const [k, v] of live.entries()) {
            if (v.sourceId === sid) live.delete(k);
          }
          for (const c of sourceCanaries.get(sid) ?? []) {
            erasedCanaries.add(c);
          }
          sourceCanaries.delete(sid);
          for (const artifact of [dbPath, `${dbPath}-wal`]) {
            if (existsSync(artifact)) {
              const raw = readFileSync(artifact);
              for (const c of erasedCanaries) {
                assert.equal(raw.includes(Buffer.from(c)), false, `canary ${c} leaked in ${artifact}`);
              }
            }
          }
        } else if (op === 4) {
          // status WAL gauge + backup canary scan
          const st = await dbEngine.status();
          const expectedWal = existsSync(`${dbPath}-wal`) ? statSync(`${dbPath}-wal`).size : 0;
          assert.equal(st.walBytes, expectedWal);
          assert.equal(st.walReplicationMode, mode);
          assert.equal(st.isReadonly, false);

          backupSeq += 1;
          const snap = join(dir, `bak-${backupSeq}.sqlite`);
          await dbEngine.backup(snap);
          const snapBuf = readFileSync(snap);
          for (const c of erasedCanaries) {
            assert.equal(snapBuf.includes(Buffer.from(c)), false, `canary ${c} leaked in backup`);
          }
          unlinkSync(snap);
          if (existsSync(`${snap}.sha256`)) unlinkSync(`${snap}.sha256`);
        } else {
          // half-open [validFrom, validUntil) boundary check
          const t0 = 1_700_000_000 + randInt(rng, 100_000);
          const t1 = t0 + 1 + randInt(rng, 3600);
          const wlid = `win-${step}`;
          await dbEngine.write([
            {
              kind: "doc",
              body: `window-${caseIdx}-${step}`,
              sourceId: "src-win",
              logicalId: wlid,
              validFrom: t0,
              validUntil: t1,
            },
          ]);
          assert.equal(await read.get(dbEngine, wlid, { validAsOf: t0 - 1 }), null);
          assert.notEqual(await read.get(dbEngine, wlid, { validAsOf: t0 }), null);
          assert.notEqual(await read.get(dbEngine, wlid, { validAsOf: t1 - 1 }), null);
          assert.equal(await read.get(dbEngine, wlid, { validAsOf: t1 }), null);
        }

        // Oracle equivalence check across writer and openReadonly handle
        for (const [lid, expected] of live.entries()) {
          const wRow = await read.get(dbEngine, lid);
          assert.ok(wRow !== null && wRow.body === expected.body);
          if (ro !== null) {
            const rRow = await read.get(ro, lid);
            assert.ok(rRow !== null && rRow.body === expected.body);
          }
        }
      }
    } finally {
      if (ro !== null) await ro.close();
      if (engine !== null) await engine.close();
      rmSync(dir, { recursive: true, force: true });
    }
  }
});
