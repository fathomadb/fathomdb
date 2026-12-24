//! Slice 60 RED oracle for the additive default-facade graph surface.

use fathomdb::{
    Engine, EngineError, EvidenceSearchRequestV1, FrozenReadContextV1, GraphArmOptions,
    GraphArmSeedSource, GraphExpandRequestV1, GraphExpandResultV1, GraphExpansionDegradationCodeV1,
    GraphExpansionErrorReasonV1, GraphExpansionErrorV1, GraphExpansionExplanationV1,
    GraphNeighborsPageV1, GraphOriginV1, GraphProjectionOriginV1, GraphProjectionReadinessV1,
    GraphReadContextV1, GraphReadModeV1, GraphSeedMode, GraphSeedSourceV1, GraphSeedV1,
    GraphTargetExplanationV1, GraphTargetV1, GraphTruncationReasonV1, ReadView,
    ResolvedGraphSeedV1, TraversalDirection,
};

#[test]
fn complete_graph_expand_contract_is_reexported_by_default_facade() {
    let _request: Option<GraphExpandRequestV1> = None;
    let _result: Option<GraphExpandResultV1> = None;
    let _seed: Option<GraphSeedV1> = None;
    let _context: Option<GraphReadContextV1> = None;
    let _resolved_seed: Option<ResolvedGraphSeedV1> = None;
    let _origin: Option<GraphOriginV1> = None;
    let _target: Option<GraphTargetV1> = None;
    let _explanation: Option<GraphExpansionExplanationV1> = None;
    let _target_explanation: Option<GraphTargetExplanationV1> = None;
    let _error: Option<GraphExpansionErrorV1> = None;
    let _codes = [
        GraphExpansionDegradationCodeV1::QuerySeedTextFallback,
        GraphExpansionDegradationCodeV1::ProjectionLegacyUnverified,
        GraphExpansionDegradationCodeV1::ProjectionProcessing,
        GraphExpansionDegradationCodeV1::ProjectionBlocked,
        GraphExpansionDegradationCodeV1::ProjectionDeferred,
        GraphExpansionDegradationCodeV1::ProjectionDegraded,
    ];
    let _origins = [
        GraphProjectionOriginV1::NotApplicable,
        GraphProjectionOriginV1::Fresh,
        GraphProjectionOriginV1::LegacyUnverified,
        GraphProjectionOriginV1::Configuration,
        GraphProjectionOriginV1::Rebuild,
    ];
    let _readiness = [
        GraphProjectionReadinessV1::NotApplicable,
        GraphProjectionReadinessV1::Ready,
        GraphProjectionReadinessV1::Processing,
        GraphProjectionReadinessV1::Blocked,
        GraphProjectionReadinessV1::Deferred,
        GraphProjectionReadinessV1::Degraded,
    ];
    let _seed_sources = [GraphSeedSourceV1::Query, GraphSeedSourceV1::Explicit];
    let _read_modes = [GraphReadModeV1::Current, GraphReadModeV1::Frozen];
    let _reasons = [
        GraphExpansionErrorReasonV1::UnsupportedSchemaVersion,
        GraphExpansionErrorReasonV1::UnknownField,
        GraphExpansionErrorReasonV1::GraphSeedInvalid,
        GraphExpansionErrorReasonV1::GraphDirectionInvalid,
        GraphExpansionErrorReasonV1::GraphEdgeKindsInvalid,
        GraphExpansionErrorReasonV1::GraphTargetKindsInvalid,
        GraphExpansionErrorReasonV1::GraphEdgePredicatesInvalid,
        GraphExpansionErrorReasonV1::GraphTargetPredicatesInvalid,
        GraphExpansionErrorReasonV1::GraphContextInvalid,
        GraphExpansionErrorReasonV1::GraphDepthInvalid,
        GraphExpansionErrorReasonV1::GraphResultLimitInvalid,
        GraphExpansionErrorReasonV1::GraphWorkLimitInvalid,
        GraphExpansionErrorReasonV1::GraphSeedUnavailable,
        GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded,
        GraphExpansionErrorReasonV1::GraphProjectionUnavailable,
        GraphExpansionErrorReasonV1::GraphCorrupt,
    ];
    let _method: fn(&Engine, &GraphExpandRequestV1) -> Result<GraphExpandResultV1, EngineError> =
        Engine::graph_expand;
    let _expand_ctor: fn(
        GraphSeedV1,
        TraversalDirection,
        GraphReadContextV1,
        u32,
        u32,
        u64,
    ) -> GraphExpandRequestV1 = GraphExpandRequestV1::new;
    let _evidence_ctor: fn(String, FrozenReadContextV1) -> EvidenceSearchRequestV1 =
        EvidenceSearchRequestV1::new;
    let _seed_modes = [GraphSeedMode::GraphFts, GraphSeedMode::FusedTopK, GraphSeedMode::Both];
    let _arm_sources =
        [GraphArmSeedSource::FusedTopK, GraphArmSeedSource::EdgeFts, GraphArmSeedSource::EntityFts];
    let _arm_opts = GraphArmOptions::default();
    let _neighbors_page: Option<GraphNeighborsPageV1> = None;
    let _truncation_reasons = [
        GraphTruncationReasonV1::ResultLimit,
        GraphTruncationReasonV1::WorkLimit,
        GraphTruncationReasonV1::CteCap,
    ];
    let _with_cursor: fn(GraphExpandRequestV1, String) -> GraphExpandRequestV1 =
        GraphExpandRequestV1::with_cursor;
    type GraphNeighborsFn = fn(
        &Engine,
        &str,
        u32,
        TraversalDirection,
        &ReadView,
        Option<usize>,
        Option<&str>,
    ) -> Result<GraphNeighborsPageV1, EngineError>;
    let _neighbors_method: GraphNeighborsFn = Engine::graph_neighbors;
}

#[test]
fn graph_expand_is_governed_not_operator_gated() {
    let source = include_str!("../src/lib.rs");
    let before_operator_boundary = source
        .split("#[cfg(feature = \"operator\")]")
        .next()
        .expect("facade has an operator boundary");
    assert!(before_operator_boundary.contains("GraphExpandRequestV1"));
    assert!(before_operator_boundary.contains("GraphExpandResultV1"));
    assert!(before_operator_boundary.contains("GraphNeighborsPageV1"));
    assert!(before_operator_boundary.contains("GraphTruncationReasonV1"));
    assert!(before_operator_boundary.contains("GraphSeedMode"));
    assert!(before_operator_boundary.contains("GraphArmSeedSource"));
    assert!(before_operator_boundary.contains("GraphArmOptions"));
}
