//! Slice 30 (`ADR-0.8.39 #110`) — Exhaustive 50-class `ErrorKind::category()`,
//! instance-level `Error::category()` / `Error::is_retryable()` refinements,
//! and static zero-echo `WriteValidationError` verification.

use fathomdb_engine::{
    EngineError, FrozenReadError, FrozenReadErrorReason, InitialState, MaintenanceError,
    PreparedWrite, SourceId,
};
use fathomdb_sdk::{Engine, Error, ErrorCategory, ErrorKind, OpenOptions};

#[test]
fn all_50_error_kinds_classify_exhaustively_and_match_retryability() {
    let all_kinds = [
        ErrorKind::Engine,
        ErrorKind::RuntimeConfiguration,
        ErrorKind::Storage,
        ErrorKind::Projection,
        ErrorKind::ProjectionGeneration,
        ErrorKind::Vector,
        ErrorKind::KindNotVectorIndexed,
        ErrorKind::Embedder,
        ErrorKind::EmbedDevicePolicy,
        ErrorKind::RerankerDevicePolicy,
        ErrorKind::EmbedderNotConfigured,
        ErrorKind::EmbedderRequired,
        ErrorKind::Scheduler,
        ErrorKind::OpStore,
        ErrorKind::WriteValidation,
        ErrorKind::SchemaValidation,
        ErrorKind::Provenance,
        ErrorKind::Dependency,
        ErrorKind::DependencyClosure,
        ErrorKind::Actuation,
        ErrorKind::Overloaded,
        ErrorKind::Closing,
        ErrorKind::DatabaseLocked,
        ErrorKind::DatabaseNotFound,
        ErrorKind::Corruption,
        ErrorKind::IncompatibleSchemaVersion,
        ErrorKind::Migration,
        ErrorKind::EmbedderIdentityMismatch,
        ErrorKind::EmbedderDimensionMismatch,
        ErrorKind::Extractor,
        ErrorKind::Consolidator,
        ErrorKind::InvalidFilter,
        ErrorKind::FrozenRead,
        ErrorKind::Evidence,
        ErrorKind::Page,
        ErrorKind::DependencyTrace,
        ErrorKind::GraphExpansion,
        ErrorKind::VectorEquivalenceMismatch,
        ErrorKind::VectorVerification,
        ErrorKind::InvalidArgument,
        ErrorKind::IllegalTransition,
        ErrorKind::NotLifecycleAddressable,
        ErrorKind::ErasureIncomplete,
        ErrorKind::Maintenance,
        ErrorKind::ProjectionDestructive,
        ErrorKind::CudaPoolExhausted,
        ErrorKind::CudaContextLost,
        ErrorKind::CudaPrivateBuildRefused,
        ErrorKind::ScopeViolation,
        ErrorKind::ReadOnly,
    ];
    assert_eq!(all_kinds.len(), 50);

    let (mut cap, mut trans, mut caller, mut fatal) = (0usize, 0usize, 0usize, 0usize);
    for kind in all_kinds {
        // Exhaustive match guarantees compile-time coverage if a 51st variant is added.
        let expected = match kind {
            ErrorKind::Overloaded | ErrorKind::CudaPoolExhausted => ErrorCategory::Capacity,
            ErrorKind::DatabaseLocked | ErrorKind::ErasureIncomplete | ErrorKind::Scheduler => {
                ErrorCategory::Transient
            }
            ErrorKind::RuntimeConfiguration
            | ErrorKind::KindNotVectorIndexed
            | ErrorKind::EmbedDevicePolicy
            | ErrorKind::RerankerDevicePolicy
            | ErrorKind::EmbedderNotConfigured
            | ErrorKind::EmbedderRequired
            | ErrorKind::OpStore
            | ErrorKind::WriteValidation
            | ErrorKind::SchemaValidation
            | ErrorKind::Provenance
            | ErrorKind::Dependency
            | ErrorKind::DependencyClosure
            | ErrorKind::Actuation
            | ErrorKind::DatabaseNotFound
            | ErrorKind::EmbedderIdentityMismatch
            | ErrorKind::EmbedderDimensionMismatch
            | ErrorKind::InvalidFilter
            | ErrorKind::FrozenRead
            | ErrorKind::Evidence
            | ErrorKind::Page
            | ErrorKind::DependencyTrace
            | ErrorKind::GraphExpansion
            | ErrorKind::InvalidArgument
            | ErrorKind::IllegalTransition
            | ErrorKind::NotLifecycleAddressable
            | ErrorKind::Maintenance
            | ErrorKind::ProjectionDestructive
            | ErrorKind::ScopeViolation
            | ErrorKind::ReadOnly => ErrorCategory::Caller,
            ErrorKind::Engine
            | ErrorKind::Storage
            | ErrorKind::Projection
            | ErrorKind::ProjectionGeneration
            | ErrorKind::Vector
            | ErrorKind::Embedder
            | ErrorKind::Closing
            | ErrorKind::Corruption
            | ErrorKind::IncompatibleSchemaVersion
            | ErrorKind::Migration
            | ErrorKind::Extractor
            | ErrorKind::Consolidator
            | ErrorKind::VectorEquivalenceMismatch
            | ErrorKind::VectorVerification
            | ErrorKind::CudaContextLost
            | ErrorKind::CudaPrivateBuildRefused => ErrorCategory::Fatal,
            other => panic!("unexpected ErrorKind variant outside 50-class contract: {other:?}"),
        };
        assert_eq!(kind.category(), expected, "kind {kind:?}");
        assert_eq!(
            kind.is_retryable(),
            matches!(expected, ErrorCategory::Transient | ErrorCategory::Capacity),
            "retryability for {kind:?}"
        );
        match expected {
            ErrorCategory::Capacity => cap += 1,
            ErrorCategory::Transient => trans += 1,
            ErrorCategory::Caller => caller += 1,
            ErrorCategory::Fatal => fatal += 1,
        }
    }
    assert_eq!((cap, trans, caller, fatal), (2, 3, 29, 16));
}

#[test]
fn instance_level_refinements_match_adr_110() {
    let drifted = Error::from(EngineError::FrozenRead(FrozenReadError {
        reason: FrozenReadErrorReason::StateDrifted,
        field_path: "/context".into(),
    }));
    assert_eq!(drifted.category(), ErrorCategory::Transient);
    assert!(drifted.is_retryable());

    let bad_token = Error::from(EngineError::FrozenRead(FrozenReadError {
        reason: FrozenReadErrorReason::TokenMalformed,
        field_path: "/token".into(),
    }));
    assert_eq!(bad_token.category(), ErrorCategory::Caller);
    assert!(!bad_token.is_retryable());

    let maint_busy = Error::from(EngineError::Maintenance(MaintenanceError::MaintenanceBusy));
    assert_eq!(maint_busy.category(), ErrorCategory::Transient);
    assert!(maint_busy.is_retryable());

    let maint_cap = Error::from(EngineError::Maintenance(MaintenanceError::Capacity));
    assert_eq!(maint_cap.category(), ErrorCategory::Capacity);
    assert!(maint_cap.is_retryable());

    let maint_invalid = Error::from(EngineError::Maintenance(MaintenanceError::InvalidKey));
    assert_eq!(maint_invalid.category(), ErrorCategory::Caller);
    assert!(!maint_invalid.is_retryable());

    for retryable_stage in ["wal_checkpoint", "telemetry_redaction"] {
        let err = Error::from(EngineError::ErasureIncomplete {
            stage: retryable_stage.into(),
            detail: "busy".into(),
        });
        assert_eq!(err.category(), ErrorCategory::Transient);
        assert!(err.is_retryable());
    }
    for caller_stage in ["physical_admission", "unknown_stage", ""] {
        let err = Error::from(EngineError::ErasureIncomplete {
            stage: caller_stage.into(),
            detail: "refused".into(),
        });
        assert_eq!(err.category(), ErrorCategory::Caller);
        assert!(!err.is_retryable());
    }

    let storage = Error::from(EngineError::Storage);
    assert_eq!(storage.category(), ErrorCategory::Fatal);
    assert!(!storage.is_retryable());
}

#[test]
fn sdk_write_validation_zero_echo_and_metrics_snapshot_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path().join("sdk-s30.sqlite"), OpenOptions::default()).unwrap();

    let sentinel = "SENTINEL_SECRET_VALUE_99";
    let err = engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: sentinel.into(),
            source_id: SourceId::new("src:sdk-s30").unwrap(),
            logical_id: Some(format!("{sentinel}\x1e")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::WriteValidation);
    assert_eq!(err.category(), ErrorCategory::Caller);
    assert!(!err.is_retryable());
    assert!(!err.to_string().contains(sentinel));

    let snap = engine.metrics_snapshot().unwrap();
    assert!(snap.storage_gauges_available);
    assert_eq!(snap.counters.errors_by_code.get("WriteValidationError"), Some(&1));

    engine.close().unwrap();
}

#[test]
fn sdk_error_category_delegates_in_lockstep_with_engine_single_source() {
    use fathomdb_embedder::{RerankerDevicePolicyError, RerankerDeviceResolutionError};
    use fathomdb_embedder_api::EmbedderError as RuntimeEmbedderError;
    use fathomdb_engine::EngineOpenError;
    use std::path::PathBuf;

    let engine_cases = vec![
        EngineError::Overloaded,
        EngineError::Scheduler,
        EngineError::Storage,
        EngineError::Closing,
        EngineError::ReadOnly,
        EngineError::write_validation(Some("batch"), "empty_batch"),
        EngineError::FrozenRead(FrozenReadError {
            reason: FrozenReadErrorReason::StateDrifted,
            field_path: "/context".into(),
        }),
        EngineError::FrozenRead(FrozenReadError {
            reason: FrozenReadErrorReason::TokenMalformed,
            field_path: "/token".into(),
        }),
        EngineError::Maintenance(MaintenanceError::MaintenanceBusy),
        EngineError::Maintenance(MaintenanceError::Capacity),
        EngineError::Maintenance(MaintenanceError::InvalidKey),
        EngineError::ErasureIncomplete { stage: "wal_checkpoint".into(), detail: "busy".into() },
        EngineError::ErasureIncomplete {
            stage: "telemetry_redaction".into(),
            detail: "busy".into(),
        },
        EngineError::ErasureIncomplete {
            stage: "physical_admission".into(),
            detail: "refused".into(),
        },
        EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::ModelBusy),
        EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 64 << 20,
            message: "oom".into(),
        }),
        EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaContextLost {
            recorded_context_id: 1,
            current_context_id: None,
            driver_error: "err".into(),
            operation: "op".into(),
        }),
        EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaPrivateBuildRefused {
            ordinal: 0,
            message: "refused".into(),
        }),
        EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::Resolution(
            RerankerDeviceResolutionError::CudaNotCompiled { ordinal: 0 },
        )),
    ];

    for err in engine_cases {
        let expected_label = err.category_label();
        let expected_retryable = err.is_retryable();
        let direct = Error::Engine(err.clone());
        assert_eq!(direct.category().as_str(), expected_label, "direct Engine: {err:?}");
        assert_eq!(direct.is_retryable(), expected_retryable, "direct Engine retry: {err:?}");
        let converted = Error::from(err.clone());
        assert_eq!(converted.category().as_str(), expected_label, "from Engine: {err:?}");
        assert_eq!(converted.is_retryable(), expected_retryable, "from Engine retry: {err:?}");
    }

    let open_cases = vec![
        EngineOpenError::DatabaseLocked { holder_pid: Some(1234) },
        EngineOpenError::DatabaseNotFound { path: PathBuf::from("/missing.fdb") },
        EngineOpenError::Io { message: "io".into() },
        EngineOpenError::IncompatibleSchemaVersion { seen: 40, supported: 41 },
        EngineOpenError::Embedder(RuntimeEmbedderError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 64 << 20,
            message: "oom".into(),
        }),
        EngineOpenError::Embedder(RuntimeEmbedderError::Timeout),
        EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::ModelBusy),
        EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 64 << 20,
            message: "oom".into(),
        }),
        EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaContextLost {
            recorded_context_id: 1,
            current_context_id: None,
            driver_error: "err".into(),
            operation: "op".into(),
        }),
    ];

    for err in open_cases {
        let expected_label = err.category_label();
        let expected_retryable = err.is_retryable();
        let direct = Error::Open(err.clone());
        assert_eq!(direct.category().as_str(), expected_label, "direct Open: {err:?}");
        assert_eq!(direct.is_retryable(), expected_retryable, "direct Open retry: {err:?}");
        let converted = Error::from(err.clone());
        assert_eq!(converted.category().as_str(), expected_label, "from Open: {err:?}");
        assert_eq!(converted.is_retryable(), expected_retryable, "from Open retry: {err:?}");
    }
}
