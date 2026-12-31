use super::*;

// ===== Test hooks =====================================================

/// EU-6 — test-hooks-gated vector write seam. Lets TS tests exercise
/// the 0.5/§7 mean-vec pin transition end-to-end through the binding
/// (the public TS surface does not yet expose typed vector writes; that
/// is its own multi-slice campaign). Compiled out of release npm builds
/// by the `test-hooks` cfg. Kept in a separate `#[napi] impl` block
/// because napi-derive's per-method `#[cfg]` gating inside the
/// production-surface impl block does not compose with the impl-level
/// `#[napi]` glue table.
#[cfg(any(test, feature = "test-hooks"))]
#[napi]
impl Engine {
    #[napi]
    pub fn requested_engine_config_for_test(&self) -> Result<EngineConfig> {
        let engine = Arc::clone(&self.inner);
        call_engine_sync(move || {
            let requested = engine.config();
            Ok(EngineConfig {
                physical_erasure_policy: requested.physical_erasure_policy.map(
                    |value| match value {
                        fathomdb_engine::PhysicalErasurePolicy::Autonomous => {
                            "autonomous".to_string()
                        }
                        fathomdb_engine::PhysicalErasurePolicy::ExplicitMaintenance => {
                            "explicit_maintenance".to_string()
                        }
                    },
                ),
                vector_retention: requested.vector_retention.map(|mode| mode.as_str().to_string()),
                sync_mode: requested.sync_mode.map(|mode| mode.as_str().to_string()),
                wal_replication_mode: requested
                    .wal_replication_mode
                    .map(|mode| mode.as_str().to_string()),
                embedder_pool_size: requested.embedder_pool_size.map(|value| value as f64),
                scheduler_runtime_threads: requested
                    .scheduler_runtime_threads
                    .map(|value| value as f64),
                provenance_row_cap: requested.provenance_row_cap.map(|value| value as f64),
                embedder_call_timeout_ms: requested
                    .embedder_call_timeout_ms
                    .map(|value| value as f64),
                slow_threshold_ms: requested.slow_threshold_ms.map(|value| value as f64),
                cuda_pool: requested.cuda_pool.map(|mode| mode.as_str().to_string()),
                cuda_pool_max_size: requested.cuda_pool_max_size.map(|value| value as f64),
                cuda_pool_release_threshold: requested
                    .cuda_pool_release_threshold
                    .map(|threshold| threshold.as_str().to_string()),
                query_stop_words: requested
                    .query_stop_words
                    .as_ref()
                    .map(crate::admin::QueryStopWordsConfig::from_rust),
                scope_policy: (!requested.scope_policy.is_unscoped())
                    .then(|| crate::admin::ScopePolicyConfig::from_rust(&requested.scope_policy)),
            })
        })
    }

    #[napi(ts_return_type = "Promise<void>")]
    pub fn configure_vector_kind_for_test(&self, env: Env, kind: String) -> Result<JsObject> {
        subscriber::reject_reentry()?;
        validate_ffi_string_napi(&kind)?;
        let engine = Arc::clone(&self.inner);
        spawn_napi_future(env, async move {
            call_engine(move || engine.configure_vector_kind_for_test(&kind)).await
        })
    }

    #[napi(ts_return_type = "Promise<void>")]
    pub fn write_vector_for_test(&self, env: Env, kind: String, text: String) -> Result<JsObject> {
        subscriber::reject_reentry()?;
        validate_ffi_string_napi(&kind)?;
        validate_ffi_string_napi(&text)?;
        let engine = Arc::clone(&self.inner);
        spawn_napi_future(env, async move {
            call_engine(move || engine.write_vector_for_test(&kind, &text).map(|_| ())).await
        })
    }
}

#[cfg(feature = "test-hooks")]
#[napi]
impl Engine {
    /// Return private managed-connection facts for installed-binding tests.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn binding_connection_inventory_for_test(&self, env: Env) -> Result<JsObject> {
        let engine = Arc::clone(&self.inner);
        spawn_napi_future(env, async move {
            call_engine(move || engine.binding_connection_inventory_for_test()).await
        })
    }
}

#[cfg(all(any(test, feature = "test-hooks"), any(debug_assertions, feature = "test-hooks")))]
#[napi]
impl Engine {
    #[napi(ts_return_type = "Promise<void>")]
    pub fn set_legacy_projection_search_subobjects_for_test(
        &self,
        env: Env,
        name: String,
    ) -> Result<JsObject> {
        subscriber::reject_reentry()?;
        validate_ffi_string_napi(&name)?;
        let engine = Arc::clone(&self.inner);
        spawn_napi_future(env, async move {
            call_engine(move || engine.set_legacy_projection_search_subobjects_for_test(&name))
                .await
        })
    }
}

/// AC-067 force-panic probe. Gated by `cfg(any(test, feature =
/// "test-hooks"))` so release npm builds without the feature flag do
/// not expose it.
#[cfg(any(test, feature = "test-hooks"))]
#[napi(js_name = "forcePanicForTest")]
pub fn force_panic_for_test() -> Result<()> {
    call_panicking_engine_for_test()
}

/// AC-067 sync-path probe: exercises [`call_engine_sync`] so the
/// TS-side test asserts that panics on a sync `#[napi]` accessor land
/// as `FathomDbPanicError` (code `FDB_PANIC`) too, not just the async
/// path covered by [`force_panic_for_test`].
#[cfg(any(test, feature = "test-hooks"))]
#[napi(js_name = "forcePanicInAccessorForTest")]
pub fn force_panic_in_accessor_for_test() -> Result<()> {
    call_engine_sync(|| -> Result<()> {
        panic!("force_panic_in_accessor_for_test: AC-067 sync probe");
    })
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn call_panicking_engine_for_test() -> Result<()> {
    // Run the panic through the same catch_unwind path that real
    // engine calls use so the TS-side test exercises the production
    // panic-translation seam.
    let join_result = std::panic::catch_unwind(AssertUnwindSafe(
        || -> std::result::Result<(), RustEngineError> {
            panic!("force_panic_for_test: AC-067 probe");
        },
    ));
    match join_result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(err)) => Err(engine_error_to_napi(err)),
        Err(_) => Err(panic_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fathomdb_engine::TestEmbedderChoice;
    use proptest::prelude::*;

    fn rewrite_schema_header(path: &std::path::Path, version: u32) {
        let mut bytes = std::fs::read(path).unwrap();
        bytes[60..64].copy_from_slice(&version.to_be_bytes());
        std::fs::write(path, bytes).unwrap();
    }

    fn derived_edge_actuation_request() -> JsonValue {
        json!({
            "schemaVersion": 1,
            "operationId": "slice35-napi-edge",
            "operations": [{
                "type": "put_derived_edge",
                "record": {
                    "kind": "supports",
                    "from": "source",
                    "to": "target",
                    "sourceId": "source\u{0}bucket",
                    "logicalId": "edge-1",
                    "body": "edge λ",
                    "tValid": -7,
                    "tInvalid": null,
                    "provenance": {
                        "schemaVersion": 1,
                        "role": "derived",
                        "artifactRevisionId": "edge-r1",
                        "sourceVersionId": "source-v1",
                        "sourceRevisionId": "source-r1",
                        "sourceLocator": { "kind": "whole_body" },
                        "canonicalSourceHash": {
                            "algorithm": "sha256",
                            "digestHex": "0000000000000000000000000000000000000000000000000000000000000000"
                        }
                    }
                }
            }]
        })
    }

    #[test]
    fn derived_edge_actuation_translation_preserves_current_v1_shape() {
        let translated = translate_actuation_request(&derived_edge_actuation_request()).unwrap();
        let ActuationOperationV1::PutDerivedEdge(edge) = &translated.operations[0] else {
            panic!("derived edge discriminator translated to a different variant")
        };
        assert_eq!(edge.source_id.as_str().as_bytes(), b"source\0bucket");
        assert_eq!(edge.body.as_deref(), Some("edge λ"));
        assert_eq!(edge.t_valid, Some(-7));
    }

    fn assert_actuation_input_error(request: &JsonValue, reason: &str, path: &str) {
        let error = translate_actuation_request(request).unwrap_err();
        let envelope: JsonValue = serde_json::from_str(&error.reason).unwrap();
        assert_eq!(envelope["payload"]["reason"], reason);
        assert_eq!(envelope["payload"]["fieldPath"], path);
    }

    fn malformed_edge_actuation_request() -> JsonValue {
        let mut request = derived_edge_actuation_request();
        request["operations"][0]["record"]["zUnknown"] = json!(true);
        request
    }

    #[test]
    fn malformed_edge_preserves_every_earlier_top_level_precedence_family() {
        let mut request = malformed_edge_actuation_request();
        request["schemaVersion"] = json!(2);
        assert_actuation_input_error(&request, "unsupported_schema_version", "/schemaVersion");

        let mut request = malformed_edge_actuation_request();
        request["aUnknown"] = json!(true);
        assert_actuation_input_error(&request, "unknown_field", "/aUnknown");

        let mut request = malformed_edge_actuation_request();
        request.as_object_mut().unwrap().remove("operationId");
        assert_actuation_input_error(&request, "field_missing", "/operationId");

        let mut request = malformed_edge_actuation_request();
        request["operationId"] = json!(true);
        assert_actuation_input_error(&request, "field_type_invalid", "/operationId");

        let mut request = malformed_edge_actuation_request();
        request["decisionPolicyId"] = json!(true);
        assert_actuation_input_error(&request, "field_type_invalid", "/decisionPolicyId");

        let mut request = malformed_edge_actuation_request();
        request["expectedWriteBoundary"] = json!(true);
        assert_actuation_input_error(&request, "field_type_invalid", "/expectedWriteBoundary");

        let mut request = malformed_edge_actuation_request();
        request.as_object_mut().unwrap().remove("operations");
        assert_actuation_input_error(&request, "field_missing", "/operations");

        let mut request = malformed_edge_actuation_request();
        request["operations"] = json!({});
        assert_actuation_input_error(&request, "field_type_invalid", "/operations");

        let mut request = malformed_edge_actuation_request();
        request["operationId"] = json!("bad id");
        assert_actuation_input_error(&request, "operation_id_invalid", "/operationId");

        let mut request = malformed_edge_actuation_request();
        request["decisionPolicyId"] = json!("bad id");
        assert_actuation_input_error(&request, "decision_policy_id_invalid", "/decisionPolicyId");

        let mut request = malformed_edge_actuation_request();
        let operation = request["operations"][0].clone();
        request["operations"] = JsonValue::Array(vec![operation; 129]);
        assert_actuation_input_error(&request, "operation_count_invalid", "/operations");

        assert_actuation_input_error(
            &malformed_edge_actuation_request(),
            "unknown_field",
            "/operations/0/record/zUnknown",
        );
    }

    proptest! {
        #[test]
        fn mutation_projection_cursor_canonical_decimal_round_trips(write_cursor in 1_u64..) {
            let request = json!({
                "schemaVersion": 1,
                "operationId": "slice40-property",
                "writeCursor": write_cursor.to_string(),
                "expectedGenerationId": "pgen1:000102030405060708090a0b0c0d0e0f",
            });
            let translated = translate_mutation_projection_status_request(&request).unwrap();
            prop_assert_eq!(translated.write_cursor, write_cursor);
        }
    }

    #[test]
    fn mutation_projection_request_preserves_u64_max() {
        let request = json!({
            "schemaVersion": 1,
            "operationId": "slice40-max",
            "writeCursor": u64::MAX.to_string(),
            "expectedGenerationId": "pgen1:000102030405060708090a0b0c0d0e0f",
        });
        let translated = translate_mutation_projection_status_request(&request).unwrap();
        assert_eq!(translated.write_cursor, u64::MAX);
    }

    #[test]
    fn mutation_projection_request_rejects_noncanonical_cursor() {
        let request = json!({
            "schemaVersion": 1,
            "operationId": "slice40-zero",
            "writeCursor": "00",
            "expectedGenerationId": "pgen1:000102030405060708090a0b0c0d0e0f",
        });
        let error = translate_mutation_projection_status_request(&request).unwrap_err();
        let envelope: JsonValue = serde_json::from_str(&error.reason).unwrap();
        assert_eq!(envelope["payload"]["reason"], "invalid_write_cursor");
        assert_eq!(envelope["payload"]["fieldPath"], "/writeCursor");
    }

    #[test]
    fn mutation_projection_request_checks_schema_before_unknown_fields() {
        let request = json!({"schemaVersion": 2, "zzz": true});
        let error = translate_mutation_projection_status_request(&request).unwrap_err();
        let envelope: JsonValue = serde_json::from_str(&error.reason).unwrap();
        assert_eq!(envelope["payload"]["reason"], "unsupported_schema_version");
        assert_eq!(envelope["payload"]["fieldPath"], "/schemaVersion");
    }

    #[test]
    fn validate_ffi_string_accepts_plain_ascii() {
        assert!(validate_ffi_string("hello").is_ok());
    }

    #[test]
    fn validate_ffi_string_accepts_non_ascii_utf8() {
        assert!(validate_ffi_string("héllo 🦀 文字").is_ok());
    }

    #[test]
    fn validate_ffi_string_rejects_embedded_nul() {
        let err = validate_ffi_string("a\0b").unwrap_err();
        assert_eq!(err, "embedded_nul", "expected static embedded_nul reason, got {err:?}");
    }

    #[test]
    fn validate_ffi_string_accepts_replacement_codepoint() {
        // U+FFFD is the only "high unicode" codepoint a Rust &str can
        // hold near the surrogate range; the codepoints U+D800..U+DFFF
        // themselves cannot appear in valid UTF-8, so the runtime
        // guard is exercised when JS surrogates round-trip through
        // napi-rs string conversion (covered by ffi-safety.test.ts).
        assert!(validate_ffi_string("\u{FFFD}").is_ok());
    }

    #[test]
    fn embed_device_policy_open_error_uses_a_typed_napi_envelope() {
        let error = engine_open_error_to_napi(EngineOpenError::EmbedDevicePolicy(
            fathomdb_embedder::EmbedDevicePolicyError::Resolution(
                fathomdb_embedder::DeviceResolutionError::CudaNotCompiled { ordinal: 2 },
            ),
        ));
        let envelope: JsonValue = serde_json::from_str(&error.reason).expect("typed envelope");

        assert_eq!(envelope["code"], "FDB_EMBED_DEVICE_POLICY");
        assert_eq!(envelope["payload"]["kind"], "cuda_not_compiled");
        assert_eq!(envelope["payload"]["ordinal"], 2);
    }

    #[test]
    fn napi_open_maps_schema_33_refusal_to_the_typed_envelope() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("schema-33.sqlite");
        RustEngine::open(&path).unwrap().engine.close().unwrap();
        rewrite_schema_header(&path, 33);

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let error =
            match runtime.block_on(Engine::open_async(path.to_string_lossy().into_owned(), None)) {
                Ok(_) => panic!("N-API open must refuse schema 33"),
                Err(error) => error,
            };
        let envelope: JsonValue = serde_json::from_str(&error.reason).unwrap();
        assert_eq!(envelope["code"], CODE_INCOMPATIBLE_SCHEMA_VERSION);
        assert_eq!(envelope["payload"]["seen"], 33);
        assert_eq!(envelope["payload"]["supported"], fathomdb_schema::SCHEMA_VERSION);
    }

    #[test]
    fn reranker_device_policy_open_error_uses_a_typed_napi_envelope() {
        let error = engine_open_error_to_napi(EngineOpenError::RerankerDevicePolicy(
            fathomdb_embedder::RerankerDevicePolicyError::Resolution(
                fathomdb_embedder::RerankerDeviceResolutionError::CudaNotCompiled { ordinal: 2 },
            ),
        ));
        let envelope: JsonValue = serde_json::from_str(&error.reason).expect("typed envelope");
        assert_eq!(envelope["code"], "FDB_RERANKER_DEVICE_POLICY");
        assert_eq!(envelope["payload"]["kind"], "cuda_not_compiled");
    }

    #[test]
    fn reranker_device_policy_query_error_uses_the_same_typed_napi_envelope() {
        let error = engine_error_to_napi(RustEngineError::RerankerDevicePolicy(
            fathomdb_embedder::RerankerDevicePolicyError::Resolution(
                fathomdb_embedder::RerankerDeviceResolutionError::ForcedCudaUnavailable {
                    ordinal: 1,
                    reason: fathomdb_embedder::RerankerDeviceResolutionReason::CudaProbeFailed,
                },
            ),
        ));
        let envelope: JsonValue = serde_json::from_str(&error.reason).expect("typed envelope");
        assert_eq!(envelope["code"], "FDB_RERANKER_DEVICE_POLICY");
        assert_eq!(envelope["payload"]["ordinal"], 1);
    }

    #[test]
    fn open_report_preserves_caller_device_resolution() {
        let directory = tempfile::tempdir().expect("temporary database directory");
        let resolution = fathomdb_embedder::DeviceResolution {
            requested_policy: fathomdb_embedder::EmbedDevicePolicy::Cuda(3),
            cuda_compiled: true,
            effective_device: fathomdb_embedder::EffectiveEmbedDevice::Cuda(
                fathomdb_embedder::CudaDeviceInfo::new(
                    3,
                    Some("GPU-test".to_string()),
                    Some("test CUDA".to_string()),
                    Some("555.42".to_string()),
                    Some("8.6".to_string()),
                    Some("12.8".to_string()),
                ),
            ),
            visible_cuda_devices: vec![fathomdb_embedder::CudaVisibleDevice {
                visible_ordinal: 3,
                uuid: "GPU-test".to_string(),
                name: "test CUDA".to_string(),
                compute_capability: Some("8.6".to_string()),
            }],
            selected_cuda_uuid: Some("GPU-test".to_string()),
            reason: None,
        };
        let opened = RustEngine::open_with_test_choice_for_test(
            directory.path().join("napi-device-resolution.sqlite"),
            TestEmbedderChoice::CallerWithDeviceResolution {
                embedder: Arc::new(fathomdb_embedder::NoopEmbedder::default()),
                device_resolution: resolution,
            },
        )
        .expect("caller resolution opens");

        let report = OpenReport::from_rust(&opened.report);
        let resolution = report
            .embedder_device_resolution
            .expect("caller resolution must reach the N-API open report");
        assert_eq!(resolution.requested_policy, "cuda:3");
        assert!(resolution.cuda_compiled);
        assert_eq!(resolution.effective_device.kind, "cuda");
        let cuda = resolution
            .effective_device
            .cuda_device
            .expect("CUDA selection must retain its safe provider facts");
        assert_eq!(cuda.ordinal, 3);
        assert_eq!(cuda.uuid.as_deref(), Some("GPU-test"));
        assert_eq!(cuda.name.as_deref(), Some("test CUDA"));
        assert_eq!(cuda.driver_version.as_deref(), Some("555.42"));
        assert_eq!(cuda.compute_capability.as_deref(), Some("8.6"));
        assert_eq!(cuda.cuda_toolkit_version.as_deref(), Some("12.8"));
        assert_eq!(resolution.visible_cuda_devices.len(), 1);
        assert_eq!(resolution.visible_cuda_devices[0].visible_ordinal, 3);
        assert_eq!(resolution.selected_cuda_uuid.as_deref(), Some("GPU-test"));
        assert_eq!(resolution.reason, None);
        // D-80.6-6 — a CUDA *policy outcome* is not a measurement. The witness
        // stays absent unless one was actually taken.
        assert!(report.embedder_gpu_allocation_witness.is_none());
    }

    /// 0.8.28 Slice 30 (AC30-06) — the CUDA allocator report reaches JS as
    /// the stable `as_str()` names, and stays absent when the core has none.
    #[test]
    fn cuda_allocator_report_crosses_the_napi_boundary() {
        let base = fathomdb_embedder::CudaDeviceInfo::new(
            0,
            Some("GPU-orin".to_string()),
            Some("Orin".to_string()),
            None,
            Some("8.7".to_string()),
            None,
        );
        let private =
            base.clone().with_cuda_allocator(Some(fathomdb_embedder::CudaAllocatorReport::new(
                Some(fathomdb_embedder::CudaAllocatorPath::Private),
                fathomdb_embedder::CudaAllocatorReason::PrivatePool,
                Some(3 * (1 << 30)),
                Some(fathomdb_embedder::ReleaseThreshold::Max),
                fathomdb_embedder::ModuleLoadInit::Ran,
                Some(fathomdb_embedder::PoolMode::On),
                Some(fathomdb_embedder::PoolSettingSource::Sdk),
                Some(fathomdb_embedder::PoolSettingSource::Default),
                Some(fathomdb_embedder::PoolSettingSource::Env),
            )));
        let mapped = CudaDeviceInfo::from_rust(&private)
            .cuda_allocator
            .expect("a core report must reach the N-API device info");
        assert_eq!(mapped.path.as_deref(), Some("private"));
        assert_eq!(mapped.reason, "private_pool");
        assert_eq!(mapped.pool_max_size_bytes, Some(3 * (1 << 30)));
        assert_eq!(mapped.release_threshold.as_deref(), Some("max"));
        assert_eq!(mapped.module_load_init, "ran");
        assert_eq!(mapped.pool_mode.as_deref(), Some("on"));
        assert_eq!(mapped.pool_mode_source.as_deref(), Some("sdk"));
        assert_eq!(mapped.pool_max_size_source.as_deref(), Some("default"));
        assert_eq!(mapped.pool_release_threshold_source.as_deref(), Some("env"));

        let not_built =
            base.clone().with_cuda_allocator(Some(fathomdb_embedder::CudaAllocatorReport::new(
                None,
                fathomdb_embedder::CudaAllocatorReason::NotBuilt,
                None,
                None,
                fathomdb_embedder::ModuleLoadInit::Failed(100),
                None,
                Some(fathomdb_embedder::PoolSettingSource::Env),
                Some(fathomdb_embedder::PoolSettingSource::Default),
                Some(fathomdb_embedder::PoolSettingSource::Default),
            )));
        let mapped = CudaDeviceInfo::from_rust(&not_built)
            .cuda_allocator
            .expect("a not_built report must reach the N-API device info");
        assert_eq!(mapped.path, None);
        assert_eq!(mapped.reason, "not_built");
        assert_eq!(mapped.pool_max_size_bytes, None);
        assert_eq!(mapped.release_threshold, None);
        assert_eq!(mapped.module_load_init, "failed");

        assert!(CudaDeviceInfo::from_rust(&base).cuda_allocator.is_none());
    }

    /// 0.8.23 Slice 80.6 (D-80.6-6, R80-13) — the witness crosses the N-API
    /// boundary with every number the verdict used still present, so a JS
    /// consumer can re-derive the verdict instead of trusting it.
    #[test]
    fn gpu_allocation_witness_crosses_the_napi_boundary_intact() {
        for context_id in [None, Some("0"), Some("18446744073709551615")] {
            let integrated = context_id.is_some();
            let measurement = match context_id {
                None => fathomdb_embedder::GpuAllocationMeasurement::GlobalFree {
                    control_allocation_request_bytes: 1_073_741_824,
                    control_block_count: 8,
                    control_free_before_bytes: 42_000_000_000,
                    control_free_after_bytes: 40_800_000_000,
                    control_delta_bytes: 1_200_000_000,
                    sole_gpu_consumer_precondition: "the witness process must be the sole GPU consumer of the selected discrete device".into(),
                },
                Some(context_id) => fathomdb_embedder::GpuAllocationMeasurement::PrivatePoolUsed {
                    context_id: context_id.into(), pool_identity: "0x1234".into(),
                    used_before_bytes: 0, used_after_bytes: 132_848_640, delta_bytes: 132_848_640,
                    control_request_bytes: 67_108_864, control_before_bytes: 132_848_640,
                    control_live_bytes: 199_957_504, control_released_bytes: 132_848_640,
                    pool_exclusivity_precondition: "no competing allocations or frees may occur in the witnessed private pool during model and control observation".into(),
                },
            };
            let witness = RustGpuAllocationWitness {
                process_id: 4242,
                device_integrated: integrated,
                device_ordinal_requested: 0,
                device_ordinal_actual: 0,
                device_uuid: "GPU-11111111-2222-3333-4444-555555555555".into(),
                device_name: "Orin".into(),
                compute_capability: "8.7".into(),
                free_before_bytes: 40_000_000_000,
                free_after_bytes: if integrated { 40_374_050_816 } else { 39_856_635_904 },
                total_bytes: 65_000_000_000,
                delta_bytes: if integrated { -374_050_816 } else { 143_364_096 },
                delta_floor_bytes: 67_108_864,
                embedded_vector_dim: 384,
                measurement,
            };

            let mapped = GpuAllocationWitness::from_rust(&witness);
            assert_eq!(mapped.schema, "fathomdb.tegra-gpu-allocation-witness/v2");
            assert_eq!(mapped.process_id, 4242);
            assert_eq!(mapped.device_integrated, integrated);
            assert_eq!(mapped.device_ordinal_requested, 0);
            assert_eq!(mapped.device_ordinal_actual, 0);
            assert_eq!(mapped.device_uuid, "GPU-11111111-2222-3333-4444-555555555555");
            assert_eq!(mapped.device_name, "Orin");
            assert_eq!(mapped.compute_capability, "8.7");
            assert_eq!(mapped.free_before_bytes, 40_000_000_000);
            assert_eq!(
                mapped.free_after_bytes,
                if integrated { 40_374_050_816 } else { 39_856_635_904 }
            );
            assert_eq!(mapped.total_bytes, 65_000_000_000);
            assert_eq!(mapped.delta_bytes, if integrated { -374_050_816 } else { 143_364_096 });
            assert_eq!(mapped.delta_floor_bytes, 67_108_864);
            assert_eq!(mapped.embedded_vector_dim, 384);
            match mapped.measurement {
                napi::bindgen_prelude::Either::A(proof) => {
                    assert!(!integrated);
                    assert_eq!(proof.kind, "global_free");
                    assert_eq!(proof.control_allocation_request_bytes, 1_073_741_824);
                    assert_eq!(proof.control_block_count, 8);
                    assert_eq!(proof.control_free_before_bytes, 42_000_000_000);
                    assert_eq!(proof.control_free_after_bytes, 40_800_000_000);
                    assert_eq!(proof.control_delta_bytes, 1_200_000_000);
                    assert_eq!(proof.sole_gpu_consumer_precondition, "the witness process must be the sole GPU consumer of the selected discrete device");
                }
                napi::bindgen_prelude::Either::B(proof) => {
                    assert!(integrated);
                    assert_eq!(proof.kind, "private_pool_used");
                    assert_eq!(proof.context_id, context_id.unwrap());
                    assert_eq!(proof.pool_identity, "0x1234");
                    assert_eq!(proof.used_before_bytes, 0);
                    assert_eq!(proof.used_after_bytes, 132_848_640);
                    assert_eq!(proof.delta_bytes, 132_848_640);
                    assert_eq!(proof.control_request_bytes, 67_108_864);
                    assert_eq!(proof.control_before_bytes, 132_848_640);
                    assert_eq!(proof.control_live_bytes, 199_957_504);
                    assert_eq!(proof.control_released_bytes, 132_848_640);
                    assert_eq!(proof.pool_exclusivity_precondition, "no competing allocations or frees may occur in the witnessed private pool during model and control observation");
                }
            }
        }
    }

    // ----- 0.8.28 Slice 30 (R30-04): the three CUDA pool kinds ---------------

    fn envelope(error: &Error) -> JsonValue {
        serde_json::from_str(&error.reason).expect("typed envelope")
    }

    fn assert_pool_exhausted(error: &Error) {
        let envelope = envelope(error);
        assert_eq!(envelope["code"], "FDB_CUDA_POOL_EXHAUSTED", "{envelope}");
        assert_eq!(envelope["message"], "oom", "{envelope}");
        assert_eq!(envelope["payload"]["ordinal"], 0);
        assert_eq!(envelope["payload"]["maxSizeBytes"], 3_u64 << 30);
        assert_eq!(envelope["payload"]["message"], "oom");
    }

    fn assert_context_lost(error: &Error) {
        let envelope = envelope(error);
        assert_eq!(envelope["code"], "FDB_CUDA_CONTEXT_LOST", "{envelope}");
        // u64 context ids can exceed 2^53, so they cross as decimal strings.
        assert_eq!(envelope["payload"]["recordedContextId"], u64::MAX.to_string());
        assert_eq!(envelope["payload"]["currentContextId"], JsonValue::Null);
        assert_eq!(envelope["payload"]["driverError"], "CUDA_ERROR_CONTEXT_IS_DESTROYED");
        assert_eq!(envelope["payload"]["operation"], "forward");
    }

    fn assert_build_refused(error: &Error) {
        let envelope = envelope(error);
        assert_eq!(envelope["code"], "FDB_CUDA_PRIVATE_BUILD_REFUSED", "{envelope}");
        assert_eq!(envelope["message"], "refused", "{envelope}");
        assert_eq!(envelope["payload"]["ordinal"], 1);
        assert_eq!(envelope["payload"]["message"], "refused");
    }

    fn api_exhausted() -> fathomdb_embedder_api::EmbedderError {
        fathomdb_embedder_api::EmbedderError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 3 << 30,
            message: "oom".to_owned(),
        }
    }

    fn api_context_lost() -> fathomdb_embedder_api::EmbedderError {
        fathomdb_embedder_api::EmbedderError::CudaContextLost {
            recorded_context_id: u64::MAX,
            current_context_id: None,
            driver_error: "CUDA_ERROR_CONTEXT_IS_DESTROYED".to_owned(),
            operation: "forward".to_owned(),
        }
    }

    fn api_refused() -> fathomdb_embedder_api::EmbedderError {
        fathomdb_embedder_api::EmbedderError::CudaPrivateBuildRefused {
            ordinal: 1,
            message: "refused".to_owned(),
        }
    }

    fn policy_exhausted() -> fathomdb_embedder::RerankerDevicePolicyError {
        fathomdb_embedder::RerankerDevicePolicyError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 3 << 30,
            message: "oom".to_owned(),
        }
    }

    fn policy_context_lost() -> fathomdb_embedder::RerankerDevicePolicyError {
        fathomdb_embedder::RerankerDevicePolicyError::CudaContextLost {
            recorded_context_id: u64::MAX,
            current_context_id: None,
            driver_error: "CUDA_ERROR_CONTEXT_IS_DESTROYED".to_owned(),
            operation: "forward".to_owned(),
        }
    }

    fn policy_refused() -> fathomdb_embedder::RerankerDevicePolicyError {
        fathomdb_embedder::RerankerDevicePolicyError::CudaPrivateBuildRefused {
            ordinal: 1,
            message: "refused".to_owned(),
        }
    }

    #[test]
    fn engine_cuda_kinds_use_their_own_typed_envelopes() {
        assert_pool_exhausted(&engine_error_to_napi(RustEngineError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 3 << 30,
            message: "oom".to_owned(),
        }));
        assert_context_lost(&engine_error_to_napi(RustEngineError::CudaContextLost {
            recorded_context_id: u64::MAX,
            current_context_id: None,
            driver_error: "CUDA_ERROR_CONTEXT_IS_DESTROYED".to_owned(),
            operation: "forward".to_owned(),
        }));
        assert_build_refused(&engine_error_to_napi(RustEngineError::CudaPrivateBuildRefused {
            ordinal: 1,
            message: "refused".to_owned(),
        }));
    }

    #[test]
    fn a_replacing_context_id_crosses_as_a_string() {
        let envelope = envelope(&engine_error_to_napi(RustEngineError::CudaContextLost {
            recorded_context_id: 1,
            current_context_id: Some(u64::MAX - 7),
            driver_error: "d".to_owned(),
            operation: "o".to_owned(),
        }));
        assert_eq!(envelope["payload"]["recordedContextId"], "1");
        assert_eq!(envelope["payload"]["currentContextId"], (u64::MAX - 7).to_string());
    }

    #[test]
    fn engine_reranker_cuda_kinds_are_not_swallowed_by_the_policy_class() {
        assert_pool_exhausted(&engine_error_to_napi(RustEngineError::RerankerDevicePolicy(
            policy_exhausted(),
        )));
        assert_context_lost(&engine_error_to_napi(RustEngineError::RerankerDevicePolicy(
            policy_context_lost(),
        )));
        assert_build_refused(&engine_error_to_napi(RustEngineError::RerankerDevicePolicy(
            policy_refused(),
        )));
    }

    #[test]
    fn open_cuda_kinds_use_their_own_typed_envelopes() {
        assert_pool_exhausted(&engine_open_error_to_napi(EngineOpenError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 3 << 30,
            message: "oom".to_owned(),
        }));
        assert_context_lost(&engine_open_error_to_napi(EngineOpenError::CudaContextLost {
            recorded_context_id: u64::MAX,
            current_context_id: None,
            driver_error: "CUDA_ERROR_CONTEXT_IS_DESTROYED".to_owned(),
            operation: "forward".to_owned(),
        }));
        assert_build_refused(&engine_open_error_to_napi(
            EngineOpenError::CudaPrivateBuildRefused { ordinal: 1, message: "refused".to_owned() },
        ));
        assert_pool_exhausted(&engine_open_error_to_napi(EngineOpenError::Embedder(
            api_exhausted(),
        )));
        assert_context_lost(&engine_open_error_to_napi(EngineOpenError::Embedder(
            api_context_lost(),
        )));
        assert_build_refused(&engine_open_error_to_napi(EngineOpenError::Embedder(api_refused())));
        assert_pool_exhausted(&engine_open_error_to_napi(EngineOpenError::RerankerDevicePolicy(
            policy_exhausted(),
        )));
    }

    #[test]
    fn embed_batch_cls_forward_cuda_kinds_are_typed() {
        assert_pool_exhausted(&cls_forward_error_to_napi(api_exhausted()));
        assert_context_lost(&cls_forward_error_to_napi(api_context_lost()));
        assert_build_refused(&cls_forward_error_to_napi(api_refused()));
        let other =
            envelope(&cls_forward_error_to_napi(fathomdb_embedder_api::EmbedderError::Failed {
                message: "boom".to_owned(),
            }));
        assert_eq!(other["code"], "FDB_EMBEDDER");
    }

    #[cfg(feature = "default-embedder")]
    #[test]
    fn embed_batch_cls_load_cuda_kinds_are_typed() {
        use fathomdb_embedder::loader::EmbedderLoadError;
        assert_pool_exhausted(&cls_load_error_to_napi(EmbedderLoadError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 3 << 30,
            message: "oom".to_owned(),
        }));
        assert_context_lost(&cls_load_error_to_napi(EmbedderLoadError::CudaContextLost {
            recorded_context_id: u64::MAX,
            current_context_id: None,
            driver_error: "CUDA_ERROR_CONTEXT_IS_DESTROYED".to_owned(),
            operation: "forward".to_owned(),
        }));
        assert_build_refused(&cls_load_error_to_napi(EmbedderLoadError::CudaPrivateBuildRefused {
            ordinal: 1,
            message: "refused".to_owned(),
        }));
        let other = envelope(&cls_load_error_to_napi(EmbedderLoadError::DeviceInitialization {
            message: "no device".to_owned(),
        }));
        assert_eq!(other["code"], "FDB_EMBEDDER_NOT_CONFIGURED");
    }

    #[test]
    fn rerank_errors_keep_their_typed_classes() {
        use fathomdb_engine::RerankPassagesError;
        assert_pool_exhausted(&rerank_passages_error_to_napi(RerankPassagesError::Reranker(
            policy_exhausted(),
        )));
        assert_context_lost(&rerank_passages_error_to_napi(RerankPassagesError::Reranker(
            policy_context_lost(),
        )));
        assert_build_refused(&rerank_passages_error_to_napi(RerankPassagesError::Reranker(
            policy_refused(),
        )));
        let policy = envelope(&rerank_passages_error_to_napi(RerankPassagesError::Reranker(
            fathomdb_embedder::RerankerDevicePolicyError::Resolution(
                fathomdb_embedder::RerankerDeviceResolutionError::CudaNotCompiled { ordinal: 0 },
            ),
        )));
        assert_eq!(policy["code"], "FDB_RERANKER_DEVICE_POLICY");
        assert_eq!(policy["payload"]["kind"], "cuda_not_compiled");
        let invalid =
            envelope(&rerank_passages_error_to_napi(RerankPassagesError::WriteValidation {
                message: "non-finite".to_owned(),
            }));
        assert_eq!(invalid["code"], "FDB_WRITE_VALIDATION");
        assert_eq!(invalid["message"], "write validation error: score: non_finite");
        assert_eq!(invalid["payload"]["field"], "score");
        assert_eq!(invalid["payload"]["reason"], "non_finite");
    }

    /// 0.8.28 Slice 31 (D-18) — the loaded CUDA libraries reach the binding
    /// with their file, version and built major, and stay empty when the
    /// core has none.
    #[test]
    fn cuda_library_report_crosses_the_napi_boundary() {
        let base = fathomdb_embedder::CudaDeviceInfo::new(0, None, None, None, None, None);
        let loaded = base.clone().with_cuda_libraries(vec![
            fathomdb_embedder::CudaLibraryReport::new(
                "cublas",
                "libcublas.so.12",
                Some("/opt/cuda/libcublas.so.12.6.1.4".to_string()),
                Some("12.6.1".to_string()),
                12,
            ),
            fathomdb_embedder::CudaLibraryReport::new("curand", "libcurand.so.10", None, None, 12),
        ]);
        let mapped = CudaDeviceInfo::from_rust(&loaded).cuda_libraries;
        assert_eq!(mapped.len(), 2);
        assert_eq!(mapped[0].library, "cublas");
        assert_eq!(mapped[0].opened_as, "libcublas.so.12");
        assert_eq!(mapped[0].path.as_deref(), Some("/opt/cuda/libcublas.so.12.6.1.4"));
        assert_eq!(mapped[0].version.as_deref(), Some("12.6.1"));
        assert_eq!(mapped[0].built_major, 12);
        assert_eq!(mapped[1].path, None);
        assert!(CudaDeviceInfo::from_rust(&base).cuda_libraries.is_empty());
    }

    #[test]
    fn slice50_vector_retention_and_activate_staged_source_translation() {
        // 1. EngineConfig vector_retention parsing & rejection.
        let mut cfg = EngineConfig {
            physical_erasure_policy: None,
            vector_retention: Some("active_only".to_string()),
            sync_mode: None,
            wal_replication_mode: None,
            embedder_pool_size: None,
            scheduler_runtime_threads: None,
            provenance_row_cap: None,
            embedder_call_timeout_ms: None,
            slow_threshold_ms: None,
            cuda_pool: None,
            cuda_pool_max_size: None,
            cuda_pool_release_threshold: None,
            query_stop_words: None,
            scope_policy: None,
        };
        assert_eq!(
            cfg.into_rust().unwrap().vector_retention,
            Some(fathomdb_engine::VectorRetentionMode::ActiveOnly)
        );
        cfg = EngineConfig {
            physical_erasure_policy: None,
            vector_retention: Some("bogus".to_string()),
            sync_mode: None,
            wal_replication_mode: None,
            embedder_pool_size: None,
            scheduler_runtime_threads: None,
            provenance_row_cap: None,
            embedder_call_timeout_ms: None,
            slow_threshold_ms: None,
            cuda_pool: None,
            cuda_pool_max_size: None,
            cuda_pool_release_threshold: None,
            query_stop_words: None,
            scope_policy: None,
        };
        let bad_err = cfg.into_rust().unwrap_err();
        let envelope: JsonValue = serde_json::from_str(&bad_err.reason).unwrap();
        assert_eq!(envelope["code"], CODE_INVALID_ARGUMENT);

        // 2. activate_staged_source translation: defaults, supersede, strict bool/key validation.
        let req_default = json!({
            "schemaVersion": 1,
            "operationId": "s50-napi-act-1",
            "operations": [{
                "type": "activate_staged_source",
                "stagedLogicalId": "doc:v2",
                "expectedStagedRevisionId": "rev:v2"
            }]
        });
        let translated = translate_actuation_request(&req_default).unwrap();
        let ActuationOperationV1::ActivateStagedSource(op) = &translated.operations[0] else {
            panic!("expected ActivateStagedSource");
        };
        assert_eq!(op.staged_logical_id, "doc:v2");
        assert_eq!(op.expected_staged_revision_id, "rev:v2");
        assert_eq!(op.supersede_logical_id, None);
        assert_eq!(op.expected_superseded_revision_id, None);
        assert_eq!(op.reason, None);
        assert!(op.require_embedded);

        let req_full = json!({
            "schemaVersion": 1,
            "operationId": "s50-napi-act-2",
            "operations": [{
                "type": "activate_staged_source",
                "stagedLogicalId": "doc:v2",
                "expectedStagedRevisionId": "rev:v2",
                "supersedeLogicalId": "doc:v1",
                "expectedSupersededRevisionId": "rev:v1",
                "reason": "cutover",
                "requireEmbedded": false
            }]
        });
        let translated_full = translate_actuation_request(&req_full).unwrap();
        let ActuationOperationV1::ActivateStagedSource(op2) = &translated_full.operations[0] else {
            panic!("expected ActivateStagedSource");
        };
        assert_eq!(op2.supersede_logical_id.as_deref(), Some("doc:v1"));
        assert_eq!(op2.expected_superseded_revision_id.as_deref(), Some("rev:v1"));
        assert_eq!(op2.reason.as_deref(), Some("cutover"));
        assert!(!op2.require_embedded);

        // Explicit null / non-bool on requireEmbedded -> ActuationError
        assert_actuation_input_error(
            &json!({
                "schemaVersion": 1,
                "operationId": "op-1",
                "operations": [{
                    "type": "activate_staged_source",
                    "stagedLogicalId": "doc:v2",
                    "expectedStagedRevisionId": "rev:v2",
                    "requireEmbedded": null
                }]
            }),
            "field_type_invalid",
            "/operations/0/requireEmbedded",
        );
        assert_actuation_input_error(
            &json!({
                "schemaVersion": 1,
                "operationId": "op-2",
                "operations": [{
                    "type": "activate_staged_source",
                    "stagedLogicalId": "doc:v2",
                    "expectedStagedRevisionId": "rev:v2",
                    "requireEmbedded": 1
                }]
            }),
            "field_type_invalid",
            "/operations/0/requireEmbedded",
        );
        // Unpaired supersede fields -> field_missing
        assert_actuation_input_error(
            &json!({
                "schemaVersion": 1,
                "operationId": "op-3",
                "operations": [{
                    "type": "activate_staged_source",
                    "stagedLogicalId": "doc:v2",
                    "expectedStagedRevisionId": "rev:v2",
                    "supersedeLogicalId": "doc:v1"
                }]
            }),
            "field_missing",
            "/operations/0/expectedSupersededRevisionId",
        );
        assert_actuation_input_error(
            &json!({
                "schemaVersion": 1,
                "operationId": "op-4",
                "operations": [{
                    "type": "activate_staged_source",
                    "stagedLogicalId": "doc:v2",
                    "expectedStagedRevisionId": "rev:v2",
                    "expectedSupersededRevisionId": "rev:v1"
                }]
            }),
            "field_missing",
            "/operations/0/supersedeLogicalId",
        );
        // Unknown key -> unknown_field
        assert_actuation_input_error(
            &json!({
                "schemaVersion": 1,
                "operationId": "op-5",
                "operations": [{
                    "type": "activate_staged_source",
                    "stagedLogicalId": "doc:v2",
                    "expectedStagedRevisionId": "rev:v2",
                    "bogusKey": true
                }]
            }),
            "unknown_field",
            "/operations/0/bogusKey",
        );
    }
}
