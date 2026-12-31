//! Asserts the `fathomdb` facade re-exports the **governed** typed surface owned
//! by `dev/interfaces/rust.md`. The 20
//! operator-seam re-exports are gated behind the `operator` feature and are
//! resolved by `governed_surface.rs::t_074_operator_seam_resolves_with_feature`
//! (Slice 27 fix-1).

#[test]
fn re_exports_compile() {
    let _ = std::any::type_name::<fathomdb::Engine>();
    let _ = std::any::type_name::<fathomdb::OpenedEngine>();
    let _ = std::any::type_name::<fathomdb::OpenReport>();
    let _ = std::any::type_name::<fathomdb::WriteReceipt>();
    let _ = std::any::type_name::<fathomdb::SearchResult>();
    let _ = std::any::type_name::<fathomdb::PreparedWrite>();
    let _ = std::any::type_name::<fathomdb::EngineError>();
    let _ = std::any::type_name::<fathomdb::EngineOpenError>();
    let _ = std::any::type_name::<fathomdb::ArtifactRevisionId>();
    let _ = std::any::type_name::<fathomdb::CanonicalHash>();
    let _ = std::any::type_name::<fathomdb::ProvenanceCompleteness>();
    let _ = std::any::type_name::<fathomdb::ProvenanceError>();
    let _ = std::any::type_name::<fathomdb::ProvenanceErrorReason>();
    let _ = std::any::type_name::<fathomdb::ProvenancedEdgeV1>();
    let _ = std::any::type_name::<fathomdb::ProvenancedNodeV1>();
    let _ = std::any::type_name::<fathomdb::SourceLocator>();
    let _ = std::any::type_name::<fathomdb::SourceRevisionId>();
    let _ = std::any::type_name::<fathomdb::SourceVersionId>();
    let _ = std::any::type_name::<fathomdb::WriteProvenanceV1>();
    let _ = std::any::type_name::<fathomdb::DependencyId>();
    let _ = std::any::type_name::<fathomdb::SourceDependencyRegistrationV1>();
    let _ = std::any::type_name::<fathomdb::DependencySourceLookupV1>();
    let _ = std::any::type_name::<fathomdb::DependencyDerivedLookupV1>();
    let _ = std::any::type_name::<fathomdb::SourceDependencyV1>();
    let _ = std::any::type_name::<fathomdb::DependencyListV1>();
    let _ = std::any::type_name::<fathomdb::DependencyError>();
    let _ = std::any::type_name::<fathomdb::DependencyErrorReason>();
    let _ = std::any::type_name::<fathomdb::ActuationBatchV1>();
    let _ = std::any::type_name::<fathomdb::ActuationOperationV1>();
    let _ = std::any::type_name::<fathomdb::ActivateStagedSourceV1>();
    let _ = std::any::type_name::<fathomdb::LatestStateActuationV1>();
    let _ = std::any::type_name::<fathomdb::LifecycleActuationV1>();
    let _ = std::any::type_name::<fathomdb::VisibilityStateV1>();
    let _ = std::any::type_name::<fathomdb::ActuationReceiptV1>();
    let _ = std::any::type_name::<fathomdb::ActuationOutcomeV1>();
    let _ = std::any::type_name::<fathomdb::ActuationRefusalReasonV1>();
    let _ = std::any::type_name::<fathomdb::ActuationError>();
    let _ = std::any::type_name::<fathomdb::ActuationErrorReason>();

    let _ = std::any::type_name::<fathomdb::CorruptionDetail>();
    let _ = std::any::type_name::<fathomdb::CorruptionKind>();
    let _ = std::any::type_name::<fathomdb::CorruptionLocator>();
    let _ = std::any::type_name::<fathomdb::OpenStage>();
    let _ = std::any::type_name::<fathomdb::RecoveryHint>();

    let _ = std::any::type_name::<fathomdb::SoftFallback>();
    let _ = std::any::type_name::<fathomdb::SoftFallbackBranch>();
    let _ = std::any::type_name::<fathomdb::CounterSnapshot>();
    let _ = std::any::type_name::<fathomdb::Subscription>();
    let _ = std::any::type_name::<fathomdb::ProjectionRuntimeStatus>();
    let _ = std::any::type_name::<fathomdb::ProjectionRuntimeStatusEntry>();
    let _ = std::any::type_name::<fathomdb::ProjectionRuntimeUnavailabilityReason>();
    let _ = std::any::type_name::<fathomdb::ProjectionStatusDenseReadiness>();
    let _ = std::any::type_name::<fathomdb::ProjectionTarget>();

    let _ = std::any::type_name::<fathomdb::PhysicalErasurePolicy>();
    let _ = std::any::type_name::<fathomdb::MaintenanceError>();
    let _ = std::any::type_name::<fathomdb::ErasureServiceState>();
    let _ = std::any::type_name::<fathomdb::ErasureMaintenance>();
    let _ = std::any::type_name::<fathomdb::PhysicalErasureSelector>();
    let _ = std::any::type_name::<fathomdb::ErasureLogicalState>();
    let _ = std::any::type_name::<fathomdb::ErasurePhase>();
    let _ = std::any::type_name::<fathomdb::ErasureBlocker>();
    let _ = std::any::type_name::<fathomdb::ErasureStatus>();
    let _ = std::any::type_name::<fathomdb::QueueResult>();
    let _ = std::any::type_name::<fathomdb::WithdrawResult>();
    let _ = std::any::type_name::<fathomdb::CleanupResult>();

    let _ = std::any::type_name::<fathomdb::ScopePolicy>();
    let _ = std::any::type_name::<fathomdb::ScopePolicyError>();
    let _ = fathomdb::MAX_READ_SCOPES;
    let _ = fathomdb::MAX_SCOPE_TOKEN_BYTES;

    let _ = std::any::type_name::<fathomdb::EndpointValidationMode>();
    let _ = std::any::type_name::<fathomdb::WriteOptions>();
    let _ = std::any::type_name::<fathomdb::BackupReport>();
    let _ = std::any::type_name::<fathomdb::CompactReport>();
    let _ = std::any::type_name::<fathomdb::QueryVectorInput>();
    let _ = std::any::type_name::<fathomdb::QueryVectorRepresentation>();

    let _ = |path: std::path::PathBuf| fathomdb::Engine::open_readonly(path);
    let _ = |path: std::path::PathBuf, config: fathomdb::EngineConfig| {
        fathomdb::Engine::open_readonly_with_config(path, config)
    };
    let _ = |path: std::path::PathBuf, choice, config: fathomdb::EngineConfig| {
        fathomdb::Engine::open_readonly_with_choice_and_config(path, choice, config)
    };
    let _: fn(&fathomdb::Engine) -> bool = fathomdb::Engine::is_readonly;
    let _: fathomdb::EngineError = fathomdb::EngineError::ReadOnly;
    let _ = std::any::type_name::<fathomdb::WalReplicationMode>();
    let _ = std::any::type_name::<fathomdb::VectorRetentionMode>();
    let _ = std::any::type_name::<fathomdb::EngineStatus>();
    let _ = fathomdb::DEFAULT_WAL_WARNING_THRESHOLD_BYTES;
    let _: fn(&fathomdb::Engine) -> Result<fathomdb::EngineStatus, fathomdb::EngineError> =
        fathomdb::Engine::status;
    let _: fn(&fathomdb::Engine) -> fathomdb::VectorRetentionMode =
        fathomdb::Engine::vector_retention;
}

#[test]
fn retrieval_result_shape_exports_compile() {
    use fathomdb::{IdSpace, IdSpaceKind, SearchHit, SnippetAnchor, SnippetOptions, SnippetV1};
    fn name_fields(hit: &SearchHit, snippet: &SnippetV1, _options: SnippetOptions) {
        let _: &IdSpace = &hit.id;
        let _: &IdSpaceKind = &hit.id.space;
        let _: &SnippetAnchor = &snippet.anchor;
    }
    let _: fn(&SearchHit, &SnippetV1, SnippetOptions) = name_fields;
}

#[test]
fn ce_observation_and_window_types_resolve_through_facade() {
    let _ = std::any::type_name::<fathomdb::CeSearchOptions>();
    let _ = std::any::type_name::<fathomdb::CeWindowOptions>();
    let _ = std::any::type_name::<fathomdb::CeObservations>();
    let _ = std::any::type_name::<fathomdb::CeHitObservation>();
    let _ = std::any::type_name::<fathomdb::CePoolSummary>();
    let _ = std::any::type_name::<fathomdb::CeWinnerSpan>();
    let _ = std::any::type_name::<fathomdb::CeScoreStatus>();
    let _ = std::any::type_name::<fathomdb::CePhase>();
}
