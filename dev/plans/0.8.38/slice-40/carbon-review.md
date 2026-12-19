---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 40
status: COMPLETE
target_release: 0.8.38
date: 2026-12-19
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 40 (`0423d4484..bc402abd9`)

## 1. Design Review (`carbon-s40-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-40/plan.md` on `dev/0.8.38` @ `45308db40` (post-Slice-30)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `3` P2, `1` Nit)
- **`FIX-1` Verdict:** `REQUEST_CHANGES` (`0` P0, `1` P1 residual pre-open admission/`0555`/`.rlock` ordering, 6/7 Round 1 items resolved)
- **`FIX-2` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit), committed at `0423d4484`
- **Key catches remediated before coding:** admission-safe pre-CUDA/pre-embedder GDPR guard ordering across `open_with_choice_config_create_and_migrate`, `migration_runner.rs`, `open_with_choice_config_and_create_pre_locked`, and `open_readonly_inner`; `HostedStorePolicy.wal_replication_mode: Option<WalReplicationMode>` resolving `SC-03`/`SC-10` catch-22 for read-only hosted `ExternalLitestream` engines; `SC-09` `create: true` + `external_litestream`; N-API saturating `u64 -> i64` `EngineStatus` fields, `!meta.file_type().is_file()` non-regular `-wal` guard, and `--wal-warn-bytes 0` rejection; `ConnectionPragmaWitness` recording `wal_autocheckpoint` without new `RuntimeProbe` call sites; and Windows CI batching (`B4` `<50` commits, `R3b(b)` single persistent child reader).

## 2. Code & Verification Review (`carbon-s40-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `0423d4484..953940c9a` (Round 1) -> `953940c9a..b42a7ab17` (`FIX-1`), merged `--no-ff` onto `dev/0.8.38` at `bc402abd9`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `0` P1, `2` P2, `0` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)

### Findings Remediated in `FIX-1` (`b42a7ab17`)

1. **`P2-1` (`open.rs:2818-2819`, `0555` RO-dir `DatabaseLocked` precedence):** Guarded `open_readonly_inner`'s `.rlock == NotFound` `ExternalLitestream` preflight with `!(is_parent_dir_or_rlock_readonly(&canonical_path) && check_ro_dir_immutable_preconditions(&canonical_path).is_err())` so `0555` read-only directories with a live `<db>.lock` holder fall through to `acquire_rlock_shared` and deterministically return `EngineOpenError::DatabaseLocked`.
2. **`P2-2` (`open.rs:1542-1547` & `migration_runner.rs:2457-2512`, `IncompatibleSchemaVersion` / `E_CORRUPT_HEADER` precedence):** Gated `preflight_external_litestream_policy_if_no_rlock` on `read_schema_version_without_shm_restore(canonical_path) == Ok(SCHEMA_VERSION)` (zero `-shm` or `.rlock` creation on non-current WAL stores or corrupt headers), reordered `run_stage2_readonly_preflights` to run `check_legacy_vec0_migrate_policy` + `resolve_chain(seen, target_version)` before policy checks when `seen != target_version`, and added multi-entry-point regression coverage in `slice40_stage1_replication_gdpr.rs::s40_p2_ro_dir_locked_and_schema_corrupt_precedence`.
