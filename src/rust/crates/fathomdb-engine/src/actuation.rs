use super::*;
use crate::identity::hex_encode;
use crate::record_lifecycle::is_legal_transition_move;
use crate::write_commit::load_next_cursor;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::time::Instant;

const MAX_OPERATIONS: usize = 128;
const MAX_AFFECTED_REVISIONS: usize = 256;
const MAX_PENDING_CURSORS: usize = 128;
const MAX_SOURCE_REFS: usize = 1024;
const MAX_SOURCE_REFS_PER_OPERATION: usize = 8;

fn source_ref_limit(operations_count: usize, affected_count: usize) -> usize {
    operations_count
        .saturating_mul(MAX_SOURCE_REFS_PER_OPERATION)
        .saturating_add(affected_count.saturating_mul(2))
        .min(MAX_SOURCE_REFS)
}

/// One operation in a bounded caller-decided actuation batch.
#[derive(Clone, Debug, PartialEq)]
pub enum ActuationOperationV1 {
    /// Store one complete canonical-source node revision.
    PutCanonicalNode(ProvenancedNodeV1),
    /// Store one complete derived-semantic node revision.
    PutDerivedNode(ProvenancedNodeV1),
    /// Store one complete derived-semantic edge revision.
    PutDerivedEdge(ProvenancedEdgeV1),
    /// Register one immutable source-to-derived dependency.
    RegisterSourceDependency(SourceDependencyRegistrationV1),
    /// Apply one revision-pinned lifecycle transition.
    TransitionLifecycle(LifecycleActuationV1),
    /// Atomically upsert one record in a registered `latest_state` operational collection.
    PutLatestState(LatestStateActuationV1),
    /// Atomically promote a staged `Pending` canonical source and all of its staged `Pending`
    /// derived chunks to `Active`, optionally superseding and soft-closing a live `v1` parent
    /// in the same transaction (`ADR #118`, Option B2).
    ActivateStagedSource(ActivateStagedSourceV1),
}

fn default_require_embedded() -> bool {
    true
}

/// Atomic staged parent/chunk cutover operation (`ADR #118`, Option B2).
///
/// Promotes a `Pending` canonical source revision (`staged_logical_id` /
/// `expected_staged_revision_id`) together with every staged `Pending` derived
/// child node depending on it, and optionally supersedes a live `Active` canonical
/// parent (`supersede_logical_id` / `expected_superseded_revision_id`) in one
/// atomic transaction.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivateStagedSourceV1 {
    /// Bare logical ID of the staged `Pending` canonical source parent.
    pub staged_logical_id: String,
    /// Revision ID the caller observed on the staged `Pending` parent.
    pub expected_staged_revision_id: String,
    /// Optional bare logical ID of an `Active` canonical source parent to supersede atomically.
    pub supersede_logical_id: Option<String>,
    /// Revision ID the caller observed on the superseded parent (required iff `supersede_logical_id` is `Some`).
    pub expected_superseded_revision_id: Option<String>,
    /// Optional advisory reason recorded on the superseded parent.
    pub reason: Option<String>,
    /// When `true` (default), refuse cutover if any vector-enrolled staged row is not yet embedded (`terminal = 'up_to_date'`).
    #[serde(default = "default_require_embedded")]
    pub require_embedded: bool,
}

fn normalize_logical_id(supplied: &str, field_path: &str) -> Result<String, ActuationError> {
    let bare = supplied.strip_prefix("l:").unwrap_or(supplied);
    if bare.is_empty()
        || bare.contains('\x1e')
        || supplied.starts_with("h:")
        || supplied.starts_with("p:")
    {
        return Err(ActuationError::new(ActuationErrorReason::LogicalIdInvalid, field_path));
    }
    Ok(bare.to_string())
}

impl ActivateStagedSourceV1 {
    /// Construct and validate an atomic staged-source activation operation (`require_embedded = true`).
    ///
    /// # Errors
    ///
    /// Returns `logical_id_invalid` or `revision_id_invalid` when the staged parent
    /// address or revision ID violates the closed v1 grammar.
    pub fn new(
        staged_logical_id: impl Into<String>,
        expected_staged_revision_id: impl Into<String>,
    ) -> Result<Self, ActuationError> {
        let staged_logical_id =
            normalize_logical_id(&staged_logical_id.into(), "/stagedLogicalId")?;
        let expected_staged_revision_id = expected_staged_revision_id.into();
        if !stored_artifact_revision_id_is_valid(&expected_staged_revision_id) {
            return Err(ActuationError::new(
                ActuationErrorReason::RevisionIdInvalid,
                "/expectedStagedRevisionId",
            ));
        }
        Ok(Self {
            staged_logical_id,
            expected_staged_revision_id,
            supersede_logical_id: None,
            expected_superseded_revision_id: None,
            reason: None,
            require_embedded: true,
        })
    }

    /// Attach an `Active` canonical parent to supersede atomically in the same cutover.
    ///
    /// # Errors
    ///
    /// Returns `logical_id_invalid` or `revision_id_invalid` when the target logical ID
    /// or revision ID is invalid or collides with the staged parent.
    pub fn with_supersede(
        mut self,
        supersede_logical_id: impl Into<String>,
        expected_superseded_revision_id: impl Into<String>,
    ) -> Result<Self, ActuationError> {
        let sup_lid = normalize_logical_id(&supersede_logical_id.into(), "/supersedeLogicalId")?;
        if sup_lid == self.staged_logical_id {
            return Err(ActuationError::new(
                ActuationErrorReason::LogicalIdInvalid,
                "/supersedeLogicalId",
            ));
        }
        let sup_rev = expected_superseded_revision_id.into();
        if !stored_artifact_revision_id_is_valid(&sup_rev)
            || sup_rev == self.expected_staged_revision_id
        {
            return Err(ActuationError::new(
                ActuationErrorReason::RevisionIdInvalid,
                "/expectedSupersededRevisionId",
            ));
        }
        self.supersede_logical_id = Some(sup_lid);
        self.expected_superseded_revision_id = Some(sup_rev);
        Ok(self)
    }

    /// Attach an optional advisory reason recorded on the superseded parent.
    #[must_use]
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Configure whether cutover requires all vector-enrolled staged rows to be embedded first.
    #[must_use]
    pub fn with_require_embedded(mut self, require_embedded: bool) -> Self {
        self.require_embedded = require_embedded;
        self
    }
}

fn validate_activate_staged_source_fields(
    op: &ActivateStagedSourceV1,
    prefix: &str,
) -> Result<(), ActuationError> {
    if op.staged_logical_id.is_empty()
        || op.staged_logical_id.contains('\x1e')
        || op.staged_logical_id.starts_with("l:")
        || op.staged_logical_id.starts_with("h:")
        || op.staged_logical_id.starts_with("p:")
    {
        return Err(ActuationError::new(
            ActuationErrorReason::LogicalIdInvalid,
            format!("{prefix}/stagedLogicalId"),
        ));
    }
    if !stored_artifact_revision_id_is_valid(&op.expected_staged_revision_id) {
        return Err(ActuationError::new(
            ActuationErrorReason::RevisionIdInvalid,
            format!("{prefix}/expectedStagedRevisionId"),
        ));
    }
    match (&op.supersede_logical_id, &op.expected_superseded_revision_id) {
        (Some(sup_lid), Some(sup_rev)) => {
            if sup_lid.is_empty()
                || sup_lid.contains('\x1e')
                || sup_lid.starts_with("l:")
                || sup_lid.starts_with("h:")
                || sup_lid.starts_with("p:")
                || sup_lid == &op.staged_logical_id
            {
                return Err(ActuationError::new(
                    ActuationErrorReason::LogicalIdInvalid,
                    format!("{prefix}/supersedeLogicalId"),
                ));
            }
            if !stored_artifact_revision_id_is_valid(sup_rev)
                || sup_rev == &op.expected_staged_revision_id
            {
                return Err(ActuationError::new(
                    ActuationErrorReason::RevisionIdInvalid,
                    format!("{prefix}/expectedSupersededRevisionId"),
                ));
            }
        }
        (Some(_), None) => {
            return Err(ActuationError::new(
                ActuationErrorReason::FieldMissing,
                format!("{prefix}/expectedSupersededRevisionId"),
            ));
        }
        (None, Some(_)) => {
            return Err(ActuationError::new(
                ActuationErrorReason::FieldMissing,
                format!("{prefix}/supersedeLogicalId"),
            ));
        }
        (None, None) => {}
    }
    if op.reason.as_deref().is_some_and(|r| r.contains('\0')) {
        return Err(ActuationError::new(
            ActuationErrorReason::NestedRequestInvalid,
            format!("{prefix}/reason"),
        ));
    }
    Ok(())
}

/// Atomic `latest_state` operational checkpoint upsert in an actuation batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LatestStateActuationV1 {
    /// Registered `latest_state` operational collection name.
    pub collection: String,
    /// Caller-owned record key within the collection.
    pub record_key: String,
    /// Exact JSON payload text validated against the collection's schema.
    pub payload_json: String,
}

impl LatestStateActuationV1 {
    /// Validate and construct a `latest_state` actuation operation.
    ///
    /// # Errors
    ///
    /// Returns `nested_request_invalid` at `/collection`, `/recordKey`, or
    /// `/payloadJson` if any field is empty/whitespace, contains NUL bytes, or
    /// carries invalid JSON.
    pub fn new(
        collection: impl Into<String>,
        record_key: impl Into<String>,
        payload_json: impl Into<String>,
    ) -> Result<Self, ActuationError> {
        let collection = collection.into();
        let record_key = record_key.into();
        let payload_json = payload_json.into();
        validate_latest_state_fields(&collection, &record_key, &payload_json, "")?;
        Ok(Self { collection, record_key, payload_json })
    }
}

fn validate_latest_state_fields(
    collection: &str,
    record_key: &str,
    payload_json: &str,
    prefix: &str,
) -> Result<(), ActuationError> {
    if collection.trim().is_empty() || collection.contains('\0') {
        return Err(ActuationError::new(
            ActuationErrorReason::NestedRequestInvalid,
            format!("{prefix}/collection"),
        ));
    }
    if record_key.trim().is_empty() || record_key.contains('\0') {
        return Err(ActuationError::new(
            ActuationErrorReason::NestedRequestInvalid,
            format!("{prefix}/recordKey"),
        ));
    }
    if payload_json.contains('\0')
        || serde_json::from_str::<serde_json::Value>(payload_json).is_err()
    {
        return Err(ActuationError::new(
            ActuationErrorReason::NestedRequestInvalid,
            format!("{prefix}/payloadJson"),
        ));
    }
    Ok(())
}

/// Revision-pinned lifecycle change in an actuation batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LifecycleActuationV1 {
    /// Bare logical ID after normalization.
    pub logical_id: String,
    /// Immutable revision the caller observed as current.
    pub expected_current_revision_id: ArtifactRevisionId,
    /// Target state (`active` or `deleted`).
    pub to_state: LifecycleState,
    /// Optional advisory reason for a delete-family transition.
    pub reason: Option<String>,
}

impl LifecycleActuationV1 {
    /// Validate and normalize a revision-pinned lifecycle operation.
    ///
    /// # Errors
    ///
    /// Returns `logical_id_invalid` for empty, delimiter-bearing, or non-logical
    /// addresses and `lifecycle_target_invalid` for non-transition targets.
    pub fn new(
        logical_id: impl Into<String>,
        expected_current_revision_id: ArtifactRevisionId,
        to_state: LifecycleState,
        reason: Option<String>,
    ) -> Result<Self, ActuationError> {
        let supplied = logical_id.into();
        let logical_id = supplied.strip_prefix("l:").unwrap_or(&supplied).to_string();
        if logical_id.is_empty()
            || logical_id.contains('\x1e')
            || supplied.starts_with("h:")
            || supplied.starts_with("p:")
        {
            return Err(ActuationError::new(ActuationErrorReason::LogicalIdInvalid, "/logicalId"));
        }
        if !matches!(to_state, LifecycleState::Active | LifecycleState::Deleted) {
            return Err(ActuationError::new(
                ActuationErrorReason::LifecycleTargetInvalid,
                "/toState",
            ));
        }
        Ok(Self { logical_id, expected_current_revision_id, to_state, reason })
    }
}

/// Closed schema-version-1 actuation request.
#[derive(Clone, Debug, PartialEq)]
pub struct ActuationBatchV1 {
    /// Closed schema discriminator.
    pub schema_version: u32,
    /// Caller-owned idempotency key.
    pub operation_id: String,
    /// Optional caller policy/version identity.
    pub decision_policy_id: Option<String>,
    /// Optional compare-and-set global write boundary.
    pub expected_write_boundary: Option<u64>,
    /// Ordered operations, bounded to 1–128.
    pub operations: Vec<ActuationOperationV1>,
}

impl ActuationBatchV1 {
    /// Construct a bounded actuation request.
    ///
    /// # Errors
    ///
    /// Returns a typed ID or operation-count error before any Engine call.
    pub fn new(
        operation_id: impl Into<String>,
        operations: Vec<ActuationOperationV1>,
    ) -> Result<Self, ActuationError> {
        let operation_id = operation_id.into();
        if !valid_caller_identity(&operation_id) {
            return Err(ActuationError::new(
                ActuationErrorReason::OperationIdInvalid,
                "/operationId",
            ));
        }
        if !(1..=MAX_OPERATIONS).contains(&operations.len()) {
            return Err(ActuationError::new(
                ActuationErrorReason::OperationCountInvalid,
                "/operations",
            ));
        }
        Ok(Self {
            schema_version: 1,
            operation_id,
            decision_policy_id: None,
            expected_write_boundary: None,
            operations,
        })
    }

    /// Attach a caller policy/version identity.
    ///
    /// # Errors
    ///
    /// Returns `decision_policy_id_invalid` for an ID outside the caller grammar.
    pub fn with_decision_policy_id(
        mut self,
        decision_policy_id: impl Into<String>,
    ) -> Result<Self, ActuationError> {
        let value = decision_policy_id.into();
        if !valid_caller_identity(&value) {
            return Err(ActuationError::new(
                ActuationErrorReason::DecisionPolicyIdInvalid,
                "/decisionPolicyId",
            ));
        }
        self.decision_policy_id = Some(value);
        Ok(self)
    }

    /// Attach a compare-and-set global write boundary.
    #[must_use]
    pub fn with_expected_write_boundary(mut self, boundary: u64) -> Self {
        self.expected_write_boundary = Some(boundary);
        self
    }
}

/// Terminal actuation outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActuationOutcomeV1 {
    /// Every operation committed atomically.
    Committed,
    /// Reserved for Slice 30 dependency closure.
    CommittedClosurePending,
    /// The whole request was refused without domain mutation.
    Refused,
}

impl ActuationOutcomeV1 {
    fn as_str(self) -> &'static str {
        match self {
            Self::Committed => "committed",
            Self::CommittedClosurePending => "committed_closure_pending",
            Self::Refused => "refused",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "committed" => Some(Self::Committed),
            "committed_closure_pending" => Some(Self::CommittedClosurePending),
            "refused" => Some(Self::Refused),
            _ => None,
        }
    }
}

/// Closed terminal refusal reason.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActuationRefusalReasonV1 {
    ExpectedWriteBoundaryMismatch,
    WriteRefused,
    ProvenanceRoleMismatch,
    ReferenceUnavailable,
    DependencyRefused,
    LifecycleRefused,
    DependencyClosureRequired,
    WriteCursorExhausted,
    DependencyGenerationExhausted,
}

impl ActuationRefusalReasonV1 {
    /// Stable lower-snake-case wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExpectedWriteBoundaryMismatch => "expected_write_boundary_mismatch",
            Self::WriteRefused => "write_refused",
            Self::ProvenanceRoleMismatch => "provenance_role_mismatch",
            Self::ReferenceUnavailable => "reference_unavailable",
            Self::DependencyRefused => "dependency_refused",
            Self::LifecycleRefused => "lifecycle_refused",
            Self::DependencyClosureRequired => "dependency_closure_required",
            Self::WriteCursorExhausted => "write_cursor_exhausted",
            Self::DependencyGenerationExhausted => "dependency_generation_exhausted",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "expected_write_boundary_mismatch" => Some(Self::ExpectedWriteBoundaryMismatch),
            "write_refused" => Some(Self::WriteRefused),
            "provenance_role_mismatch" => Some(Self::ProvenanceRoleMismatch),
            "reference_unavailable" => Some(Self::ReferenceUnavailable),
            "dependency_refused" => Some(Self::DependencyRefused),
            "lifecycle_refused" => Some(Self::LifecycleRefused),
            "dependency_closure_required" => Some(Self::DependencyClosureRequired),
            "write_cursor_exhausted" => Some(Self::WriteCursorExhausted),
            "dependency_generation_exhausted" => Some(Self::DependencyGenerationExhausted),
            _ => None,
        }
    }
}

/// Compact terminal receipt for one actuation operation ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActuationReceiptV1 {
    pub schema_version: u32,
    pub operation_id: String,
    pub request_sha256: String,
    pub outcome: ActuationOutcomeV1,
    pub refused_operation_index: Option<usize>,
    pub refused_field_path: Option<String>,
    pub reason_codes: Vec<ActuationRefusalReasonV1>,
    pub affected_revision_ids: Vec<String>,
    pub resulting_write_boundary: Option<u64>,
    pub resulting_dependency_generation: Option<u64>,
    pub pending_projection_write_cursors: Vec<u64>,
    pub projection_generation_id: Option<super::ProjectionGenerationId>,
    pub closure_operation_ids: Vec<String>,
}

/// Closed request/idempotency failure reason.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActuationErrorReason {
    UnsupportedSchemaVersion,
    UnknownField,
    UnknownOperationVariant,
    FieldMissing,
    FieldTypeInvalid,
    OperationIdInvalid,
    DecisionPolicyIdInvalid,
    OperationCountInvalid,
    LogicalIdInvalid,
    RevisionIdInvalid,
    LifecycleTargetInvalid,
    NestedRequestInvalid,
    OperationIdConflict,
    OperationIdErased,
}

impl ActuationErrorReason {
    /// Stable lower-snake-case wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedSchemaVersion => "unsupported_schema_version",
            Self::UnknownField => "unknown_field",
            Self::UnknownOperationVariant => "unknown_operation_variant",
            Self::FieldMissing => "field_missing",
            Self::FieldTypeInvalid => "field_type_invalid",
            Self::OperationIdInvalid => "operation_id_invalid",
            Self::DecisionPolicyIdInvalid => "decision_policy_id_invalid",
            Self::OperationCountInvalid => "operation_count_invalid",
            Self::LogicalIdInvalid => "logical_id_invalid",
            Self::RevisionIdInvalid => "revision_id_invalid",
            Self::LifecycleTargetInvalid => "lifecycle_target_invalid",
            Self::NestedRequestInvalid => "nested_request_invalid",
            Self::OperationIdConflict => "operation_id_conflict",
            Self::OperationIdErased => "operation_id_erased",
        }
    }
}

/// Typed actuation request/idempotency error.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActuationError {
    pub reason: ActuationErrorReason,
    pub field_path: String,
}

impl ActuationError {
    pub(crate) fn new(reason: ActuationErrorReason, field_path: impl Into<String>) -> Self {
        Self { reason, field_path: field_path.into() }
    }
}

impl Display for ActuationError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {}", self.reason.as_str(), self.field_path)
    }
}

impl Error for ActuationError {}

impl From<ActuationError> for EngineError {
    fn from(error: ActuationError) -> Self {
        Self::Actuation(error)
    }
}

#[derive(Clone)]
struct Refusal {
    reason: ActuationRefusalReasonV1,
    index: Option<usize>,
    path: Option<String>,
}

fn encode_u32(hasher: &mut Sha256, value: u32) {
    hasher.update(value.to_be_bytes());
}

fn encode_u64(hasher: &mut Sha256, value: u64) {
    hasher.update(value.to_be_bytes());
}

fn encode_i64(hasher: &mut Sha256, value: i64) {
    hasher.update(value.to_be_bytes());
}

fn encode_string(hasher: &mut Sha256, value: &str) {
    encode_u64(hasher, value.len() as u64);
    hasher.update(value.as_bytes());
}

fn encode_optional<T>(hasher: &mut Sha256, value: Option<T>, encode: impl Fn(&mut Sha256, T)) {
    match value {
        Some(value) => {
            hasher.update([1]);
            encode(hasher, value);
        }
        None => hasher.update([0]),
    }
}

fn request_digest(request: &ActuationBatchV1) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"fathomdb.actuation.v1\0");
    hasher.update([0x01]);
    encode_u32(&mut hasher, request.schema_version);
    hasher.update([0x02]);
    encode_string(&mut hasher, &request.operation_id);
    hasher.update([0x03]);
    encode_optional(&mut hasher, request.decision_policy_id.as_deref(), encode_string);
    hasher.update([0x04]);
    encode_optional(&mut hasher, request.expected_write_boundary, encode_u64);
    hasher.update([0x05]);
    encode_u32(&mut hasher, request.operations.len() as u32);
    for operation in &request.operations {
        encode_operation(&mut hasher, operation);
    }
    hex_encode(&hasher.finalize())
}

fn validate_request(request: &ActuationBatchV1) -> Result<(), EngineError> {
    if request.schema_version != 1 {
        return Err(ActuationError::new(
            ActuationErrorReason::UnsupportedSchemaVersion,
            "/schemaVersion",
        )
        .into());
    }
    if !valid_caller_identity(&request.operation_id) {
        return Err(
            ActuationError::new(ActuationErrorReason::OperationIdInvalid, "/operationId").into()
        );
    }
    if request.decision_policy_id.as_deref().is_some_and(|value| !valid_caller_identity(value)) {
        return Err(ActuationError::new(
            ActuationErrorReason::DecisionPolicyIdInvalid,
            "/decisionPolicyId",
        )
        .into());
    }
    if !(1..=MAX_OPERATIONS).contains(&request.operations.len()) {
        return Err(ActuationError::new(
            ActuationErrorReason::OperationCountInvalid,
            "/operations",
        )
        .into());
    }
    for (index, operation) in request.operations.iter().enumerate() {
        match operation {
            ActuationOperationV1::PutCanonicalNode(node)
            | ActuationOperationV1::PutDerivedNode(node) => {
                if let Some(props) = node.properties.as_ref() {
                    crate::properties::validate_property_map(props)?;
                }
            }
            ActuationOperationV1::PutDerivedEdge(edge) => {
                if let Some(props) = edge.properties.as_ref() {
                    crate::properties::validate_property_map(props)?;
                }
            }
            ActuationOperationV1::RegisterSourceDependency(_) => {}
            ActuationOperationV1::TransitionLifecycle(lifecycle) => {
                if lifecycle.logical_id.is_empty()
                    || lifecycle.logical_id.contains('\x1e')
                    || lifecycle.logical_id.starts_with("l:")
                    || lifecycle.logical_id.starts_with("h:")
                    || lifecycle.logical_id.starts_with("p:")
                {
                    return Err(ActuationError::new(
                        ActuationErrorReason::LogicalIdInvalid,
                        format!("/operations/{index}/logicalId"),
                    )
                    .into());
                }
                if !matches!(lifecycle.to_state, LifecycleState::Active | LifecycleState::Deleted) {
                    return Err(ActuationError::new(
                        ActuationErrorReason::LifecycleTargetInvalid,
                        format!("/operations/{index}/toState"),
                    )
                    .into());
                }
            }
            ActuationOperationV1::PutLatestState(state) => {
                validate_latest_state_fields(
                    &state.collection,
                    &state.record_key,
                    &state.payload_json,
                    &format!("/operations/{index}"),
                )?;
            }
            ActuationOperationV1::ActivateStagedSource(activate) => {
                validate_activate_staged_source_fields(activate, &format!("/operations/{index}"))?;
            }
        }
    }
    Ok(())
}

fn encode_operation(hasher: &mut Sha256, operation: &ActuationOperationV1) {
    match operation {
        ActuationOperationV1::PutCanonicalNode(node) => {
            hasher.update([0x10]);
            encode_node(hasher, node);
        }
        ActuationOperationV1::PutDerivedNode(node) => {
            hasher.update([0x11]);
            encode_node(hasher, node);
        }
        ActuationOperationV1::PutDerivedEdge(edge) => {
            hasher.update([0x14]);
            encode_edge(hasher, edge);
        }
        ActuationOperationV1::RegisterSourceDependency(dependency) => {
            hasher.update([0x12, 0x40]);
            encode_u32(hasher, dependency.schema_version);
            hasher.update([0x41]);
            encode_string(hasher, dependency.dependency_id.as_str());
            hasher.update([0x42]);
            encode_string(hasher, dependency.source_revision_id.as_str());
            hasher.update([0x43]);
            encode_string(hasher, dependency.derived_revision_id.as_str());
        }
        ActuationOperationV1::TransitionLifecycle(lifecycle) => {
            hasher.update([0x13, 0x50]);
            encode_string(hasher, &lifecycle.logical_id);
            hasher.update([0x51]);
            encode_string(hasher, lifecycle.expected_current_revision_id.as_str());
            hasher.update([0x52]);
            hasher.update([match lifecycle.to_state {
                LifecycleState::Active => 0,
                LifecycleState::Deleted => 1,
                _ => unreachable!("constructor excludes other lifecycle targets"),
            }]);
            hasher.update([0x53]);
            encode_optional(hasher, lifecycle.reason.as_deref(), encode_string);
        }
        ActuationOperationV1::PutLatestState(state) => {
            hasher.update([0x15, 0x60]);
            encode_string(hasher, &state.collection);
            hasher.update([0x61]);
            encode_string(hasher, &state.record_key);
            hasher.update([0x62]);
            encode_string(hasher, &state.payload_json);
        }
        ActuationOperationV1::ActivateStagedSource(activate) => {
            hasher.update([0x16, 0x70]);
            encode_string(hasher, &activate.staged_logical_id);
            hasher.update([0x71]);
            encode_string(hasher, &activate.expected_staged_revision_id);
            hasher.update([0x72]);
            encode_optional(hasher, activate.supersede_logical_id.as_deref(), encode_string);
            hasher.update([0x73]);
            encode_optional(
                hasher,
                activate.expected_superseded_revision_id.as_deref(),
                encode_string,
            );
            hasher.update([0x74]);
            encode_optional(hasher, activate.reason.as_deref(), encode_string);
            hasher.update([0x75, u8::from(activate.require_embedded)]);
        }
    }
}

fn encode_node(hasher: &mut Sha256, node: &ProvenancedNodeV1) {
    hasher.update([0x20]);
    encode_string(hasher, &node.kind);
    hasher.update([0x21]);
    encode_string(hasher, &node.body);
    hasher.update([0x22]);
    encode_string(hasher, node.source_id.as_str());
    hasher.update([0x23]);
    encode_optional(hasher, node.logical_id.as_deref(), encode_string);
    hasher.update([0x24, if node.state == InitialState::Pending { 0 } else { 1 }]);
    hasher.update([0x25]);
    encode_optional(hasher, node.reason.as_deref(), encode_string);
    hasher.update([0x26]);
    encode_optional(hasher, node.valid_from, encode_i64);
    hasher.update([0x27]);
    encode_optional(hasher, node.valid_until, encode_i64);
    hasher.update([0x28, 0x30]);
    encode_u32(hasher, node.provenance.schema_version);
    hasher.update([0x31]);
    hasher.update([match node.provenance.role {
        ProvenanceRole::Canonical => 0,
        ProvenanceRole::Derived => 1,
    }]);
    hasher.update([0x32]);
    encode_string(hasher, node.provenance.artifact_revision_id.as_str());
    hasher.update([0x33]);
    encode_string(hasher, node.provenance.source_version_id.as_str());
    hasher.update([0x34]);
    encode_optional(
        hasher,
        node.provenance.source_revision_id.as_ref().map(SourceRevisionId::as_str),
        encode_string,
    );
    hasher.update([0x35]);
    encode_optional(hasher, node.provenance.locator.as_ref(), |hasher, locator| match locator {
        SourceLocator::WholeBody => hasher.update([0]),
        SourceLocator::Utf8Bytes { start_inclusive, end_exclusive } => {
            hasher.update([1]);
            encode_u64(hasher, *start_inclusive);
            encode_u64(hasher, *end_exclusive);
        }
    });
    hasher.update([0x36]);
    encode_optional(
        hasher,
        node.provenance.canonical_source_hash.as_ref().map(CanonicalHash::digest_hex),
        encode_string,
    );
    if let Some(props) = node.properties.as_ref().filter(|p| !p.is_empty()) {
        hasher.update([0x37]);
        encode_properties_digest(hasher, props);
    }
}

fn encode_properties_digest(hasher: &mut Sha256, props: &crate::PropertyMap) {
    encode_u32(hasher, u32::try_from(props.len()).unwrap_or(u32::MAX));
    for (k, v) in props {
        encode_string(hasher, k);
        match v {
            crate::PropertyValue::String(s) => {
                hasher.update([0x01]);
                encode_string(hasher, s);
            }
            crate::PropertyValue::Int(i) => {
                hasher.update([0x02]);
                encode_i64(hasher, *i);
            }
            crate::PropertyValue::Float(f) => {
                hasher.update([0x03]);
                let norm = if *f == 0.0 && f.is_sign_negative() { 0.0 } else { *f };
                encode_u64(hasher, norm.to_bits());
            }
            crate::PropertyValue::Bool(b) => {
                hasher.update([0x04, u8::from(*b)]);
            }
        }
    }
}

fn encode_edge(hasher: &mut Sha256, edge: &ProvenancedEdgeV1) {
    hasher.update([0x60]);
    encode_string(hasher, &edge.kind);
    hasher.update([0x61]);
    encode_string(hasher, &edge.from);
    hasher.update([0x62]);
    encode_string(hasher, &edge.to);
    hasher.update([0x63]);
    encode_string(hasher, edge.source_id.as_str());
    hasher.update([0x64]);
    encode_optional(hasher, edge.logical_id.as_deref(), encode_string);
    hasher.update([0x65]);
    encode_optional(hasher, edge.body.as_deref(), encode_string);
    hasher.update([0x66]);
    encode_optional(hasher, edge.t_valid, encode_i64);
    hasher.update([0x67]);
    encode_optional(hasher, edge.t_invalid, encode_i64);
    hasher.update([0x68]);
    encode_optional(hasher, edge.confidence, |hasher, value| encode_u64(hasher, value.to_bits()));
    hasher.update([0x69]);
    encode_optional(hasher, edge.extractor_model_id.as_deref(), encode_string);
    hasher.update([0x6a]);
    encode_optional(hasher, edge.temporal_fallback, |hasher, value| {
        hasher.update([u8::from(value)]);
    });
    hasher.update([0x6b, 0x30]);
    encode_u32(hasher, edge.provenance.schema_version);
    hasher.update([0x31]);
    hasher.update([match edge.provenance.role {
        ProvenanceRole::Canonical => 0,
        ProvenanceRole::Derived => 1,
    }]);
    hasher.update([0x32]);
    encode_string(hasher, edge.provenance.artifact_revision_id.as_str());
    hasher.update([0x33]);
    encode_string(hasher, edge.provenance.source_version_id.as_str());
    hasher.update([0x34]);
    encode_optional(
        hasher,
        edge.provenance.source_revision_id.as_ref().map(SourceRevisionId::as_str),
        encode_string,
    );
    hasher.update([0x35]);
    encode_optional(hasher, edge.provenance.locator.as_ref(), |hasher, locator| match locator {
        SourceLocator::WholeBody => hasher.update([0]),
        SourceLocator::Utf8Bytes { start_inclusive, end_exclusive } => {
            hasher.update([1]);
            encode_u64(hasher, *start_inclusive);
            encode_u64(hasher, *end_exclusive);
        }
    });
    hasher.update([0x36]);
    encode_optional(
        hasher,
        edge.provenance.canonical_source_hash.as_ref().map(CanonicalHash::digest_hex),
        encode_string,
    );
    if let Some(props) = edge.properties.as_ref().filter(|p| !p.is_empty()) {
        hasher.update([0x6c]);
        encode_properties_digest(hasher, props);
    }
}

fn receipt_for_refusal(
    request: &ActuationBatchV1,
    digest: String,
    refusal: Refusal,
) -> ActuationReceiptV1 {
    ActuationReceiptV1 {
        schema_version: 1,
        operation_id: request.operation_id.clone(),
        request_sha256: digest,
        outcome: ActuationOutcomeV1::Refused,
        refused_operation_index: refusal.index,
        refused_field_path: refusal.path,
        reason_codes: vec![refusal.reason],
        affected_revision_ids: Vec::new(),
        resulting_write_boundary: None,
        resulting_dependency_generation: None,
        pending_projection_write_cursors: Vec::new(),
        projection_generation_id: None,
        closure_operation_ids: Vec::new(),
    }
}

pub(super) fn load_receipt(
    connection: &Connection,
    scope: &str,
    operation_id: &str,
    digest: &str,
    request: Option<&ActuationBatchV1>,
) -> Result<Option<ActuationReceiptV1>, EngineError> {
    type Row = (
        i64,
        Option<String>,
        Option<i64>,
        String,
        Option<i64>,
        Option<String>,
        String,
        String,
        Option<i64>,
        Option<i64>,
        String,
        String,
        Option<String>,
    );
    let row: Option<Row> = connection
        .query_row(
            "SELECT schema_version,request_sha256,operations_count,outcome,\
                    refused_operation_index,refused_field_path,reason_codes_json,\
                    affected_revision_ids_json,resulting_write_boundary,\
                    resulting_dependency_generation,pending_projection_write_cursors_json,\
                    closure_operation_ids_json,projection_generation_id \
             FROM _fathomdb_actuation_receipts \
             WHERE scope=?1 AND operation_id=?2",
            params![scope, operation_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                ))
            },
        )
        .optional()
        .map_err(|_| EngineError::Storage)?;
    let Some((
        schema,
        stored_digest,
        operations_count,
        outcome,
        refused_index,
        refused_path,
        reasons_json,
        affected_json,
        boundary,
        generation,
        pending_json,
        closure_json,
        projection_generation_id,
    )) = row
    else {
        return Ok(None);
    };
    if outcome == "erased" {
        let erased_is_canonical = schema == 1
            && stored_digest.is_none()
            && operations_count.is_none()
            && refused_index.is_none()
            && refused_path.is_none()
            && reasons_json == "[]"
            && affected_json == "[]"
            && boundary.is_none()
            && generation.is_none()
            && pending_json == "[]"
            && closure_json == "[]"
            && projection_generation_id.is_none()
            && validate_source_refs(connection, scope, operation_id, 0)?.is_empty();
        if !erased_is_canonical {
            return Err(EngineError::Storage);
        }
        return Err(
            ActuationError::new(ActuationErrorReason::OperationIdErased, "/operationId").into()
        );
    }
    let Some(stored_digest) = stored_digest else {
        return Err(EngineError::Storage);
    };
    if stored_digest.len() != 64
        || stored_digest
            .bytes()
            .any(|byte| !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    {
        return Err(EngineError::Storage);
    }
    if stored_digest != digest {
        return Err(
            ActuationError::new(ActuationErrorReason::OperationIdConflict, "/operationId").into()
        );
    }
    if schema != 1 || !(1..=MAX_OPERATIONS as i64).contains(&operations_count.unwrap_or(0)) {
        return Err(EngineError::Storage);
    }
    let operations_count =
        usize::try_from(operations_count.unwrap_or(0)).map_err(|_| EngineError::Storage)?;
    if request.is_some_and(|value| value.operations.len() != operations_count) {
        return Err(EngineError::Storage);
    }
    let outcome = ActuationOutcomeV1::parse(&outcome).ok_or(EngineError::Storage)?;
    let reason_strings: Vec<String> =
        serde_json::from_str(&reasons_json).map_err(|_| EngineError::Storage)?;
    if serde_json::to_string(&reason_strings).map_err(|_| EngineError::Storage)? != reasons_json {
        return Err(EngineError::Storage);
    }
    let reason_codes = reason_strings
        .iter()
        .map(|value| ActuationRefusalReasonV1::parse(value).ok_or(EngineError::Storage))
        .collect::<Result<Vec<_>, _>>()?;
    let affected_revision_ids: Vec<String> =
        serde_json::from_str(&affected_json).map_err(|_| EngineError::Storage)?;
    if serde_json::to_string(&affected_revision_ids).map_err(|_| EngineError::Storage)?
        != affected_json
    {
        return Err(EngineError::Storage);
    }
    if affected_revision_ids.len() > MAX_AFFECTED_REVISIONS
        || affected_revision_ids.iter().any(|id| !receipt_artifact_revision_id_is_valid(id))
        || affected_revision_ids.iter().collect::<BTreeSet<_>>().len()
            != affected_revision_ids.len()
    {
        return Err(EngineError::Storage);
    }
    let mut affected_exists = connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_artifact_revisions WHERE scope=?1 AND revision_id=?2)",
        )
        .map_err(|_| EngineError::Storage)?;
    for revision_id in &affected_revision_ids {
        let exists: bool = affected_exists
            .query_row(params![scope, revision_id], |row| row.get(0))
            .map_err(|_| EngineError::Storage)?;
        if !exists {
            return Err(EngineError::Storage);
        }
    }
    let pending_strings: Vec<String> =
        serde_json::from_str(&pending_json).map_err(|_| EngineError::Storage)?;
    if serde_json::to_string(&pending_strings).map_err(|_| EngineError::Storage)? != pending_json
        || pending_strings.len() > MAX_PENDING_CURSORS
        || pending_strings.len() > operations_count
    {
        return Err(EngineError::Storage);
    }
    let pending_projection_write_cursors = pending_strings
        .iter()
        .map(|value| {
            let parsed = value.parse::<u64>().map_err(|_| EngineError::Storage)?;
            if parsed == 0 || parsed.to_string() != *value {
                return Err(EngineError::Storage);
            }
            Ok(parsed)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if pending_projection_write_cursors.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(EngineError::Storage);
    }
    let projection_generation_id = projection_generation_id
        .map(super::projection_generation::parse_persisted_generation_id)
        .transpose()?;
    if pending_projection_write_cursors.is_empty() && projection_generation_id.is_some() {
        return Err(EngineError::Storage);
    }
    if !pending_projection_write_cursors.is_empty() && projection_generation_id.is_none() {
        return Err(EngineError::Storage);
    }
    if let Some(generation_id) = projection_generation_id.as_ref() {
        let Some(receipt_boundary) = boundary else {
            return Err(EngineError::Storage);
        };
        let receipt_boundary = u64::try_from(receipt_boundary).map_err(|_| EngineError::Storage)?;
        let bounds: Option<(u64, Option<u64>)> = connection
            .query_row(
                "SELECT transition_boundary,retired_boundary \
                 FROM _fathomdb_projection_generations WHERE generation_id=?1",
                [generation_id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((transition_boundary, retired_boundary)) = bounds else {
            return Err(EngineError::Storage);
        };
        if receipt_boundary < transition_boundary
            || retired_boundary.is_some_and(|boundary| receipt_boundary > boundary)
        {
            return Err(EngineError::Storage);
        }
    }
    let closure_operation_ids: Vec<String> =
        serde_json::from_str(&closure_json).map_err(|_| EngineError::Storage)?;
    if serde_json::to_string(&closure_operation_ids).map_err(|_| EngineError::Storage)?
        != closure_json
        || closure_operation_ids.len() > operations_count
        || closure_operation_ids.iter().any(|id| !id.starts_with("_fdb:c:") || id.len() != 71)
        || closure_operation_ids.iter().collect::<BTreeSet<_>>().len()
            != closure_operation_ids.len()
    {
        return Err(EngineError::Storage);
    }
    let refused_index = refused_index
        .map(|value| usize::try_from(value).map_err(|_| EngineError::Storage))
        .transpose()?;
    let resulting_write_boundary =
        boundary.map(|value| u64::try_from(value).map_err(|_| EngineError::Storage)).transpose()?;
    let resulting_dependency_generation = generation
        .map(|value| u64::try_from(value).map_err(|_| EngineError::Storage))
        .transpose()?;
    match outcome {
        ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending => {
            if refused_index.is_some()
                || refused_path.is_some()
                || !reason_codes.is_empty()
                || resulting_write_boundary.is_none()
                || resulting_dependency_generation == Some(0)
                || (outcome == ActuationOutcomeV1::Committed && !closure_operation_ids.is_empty())
                || (outcome == ActuationOutcomeV1::CommittedClosurePending
                    && closure_operation_ids.is_empty())
            {
                return Err(EngineError::Storage);
            }
            let boundary = resulting_write_boundary.ok_or(EngineError::Storage)?;
            if pending_projection_write_cursors.iter().any(|cursor| *cursor > boundary) {
                return Err(EngineError::Storage);
            }
            for cursor in &pending_projection_write_cursors {
                let cursor = i64::try_from(*cursor).map_err(|_| EngineError::Storage)?;
                let revision_id: Option<String> = connection
                    .query_row(
                        "SELECT revision_id FROM _fathomdb_artifact_revisions \
                         WHERE scope=?1 AND write_cursor=?2",
                        params![scope, cursor],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|_| EngineError::Storage)?;
                let Some(revision_id) = revision_id else {
                    return Err(EngineError::Storage);
                };
                if !affected_revision_ids.contains(&revision_id) {
                    return Err(EngineError::Storage);
                }
                if let Some(request) = request {
                    let created_by_request = request.operations.iter().any(|operation| {
                        matches!(
                            operation,
                            ActuationOperationV1::PutCanonicalNode(node)
                                | ActuationOperationV1::PutDerivedNode(node)
                                if node.provenance.artifact_revision_id.as_str() == revision_id
                        ) || matches!(
                            operation,
                            ActuationOperationV1::PutDerivedEdge(edge)
                                if edge.provenance.artifact_revision_id.as_str() == revision_id
                        ) || matches!(
                            operation,
                            ActuationOperationV1::ActivateStagedSource(activate)
                                if activate.expected_staged_revision_id == revision_id
                        )
                    });
                    if !created_by_request {
                        return Err(EngineError::Storage);
                    }
                }
            }
            for closure_id in &closure_operation_ids {
                let exists: bool = connection
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM _fathomdb_dependency_closures \
                         WHERE scope=?1 AND closure_operation_id=?2)",
                        params![scope, closure_id],
                        |row| row.get(0),
                    )
                    .map_err(|_| EngineError::Storage)?;
                if !exists {
                    return Err(EngineError::Storage);
                }
            }
        }
        ActuationOutcomeV1::Refused => {
            if reason_codes.len() != 1
                || !affected_revision_ids.is_empty()
                || resulting_write_boundary.is_some()
                || resulting_dependency_generation.is_some()
                || !pending_projection_write_cursors.is_empty()
            {
                return Err(EngineError::Storage);
            }
            validate_refusal_shape(
                reason_codes[0],
                refused_index,
                refused_path.as_deref(),
                operations_count,
            )?;
        }
    }
    if let Some(request) = request {
        let expected_affected = expected_affected_revisions(connection, scope, request, outcome)?;
        if affected_revision_ids != expected_affected {
            return Err(EngineError::Storage);
        }
    }
    let stored_source_refs = validate_source_refs(
        connection,
        scope,
        operation_id,
        source_ref_limit(operations_count, affected_revision_ids.len()),
    )?;
    if let Some(request) = request {
        let mut expected_source_refs = collect_source_refs(request);
        if outcome != ActuationOutcomeV1::Refused {
            enrich_affected_refs(
                connection,
                scope,
                &affected_revision_ids,
                &mut expected_source_refs,
            )?;
        }
        if stored_source_refs != expected_source_refs {
            return Err(EngineError::Storage);
        }
    }
    Ok(Some(ActuationReceiptV1 {
        schema_version: 1,
        operation_id: operation_id.to_string(),
        request_sha256: stored_digest,
        outcome,
        refused_operation_index: refused_index,
        refused_field_path: refused_path,
        reason_codes,
        affected_revision_ids,
        resulting_write_boundary,
        resulting_dependency_generation,
        pending_projection_write_cursors,
        projection_generation_id,
        closure_operation_ids,
    }))
}

fn validate_refusal_shape(
    reason: ActuationRefusalReasonV1,
    index: Option<usize>,
    path: Option<&str>,
    operations_count: usize,
) -> Result<(), EngineError> {
    if reason == ActuationRefusalReasonV1::ExpectedWriteBoundaryMismatch {
        return if index.is_none() && path == Some("/expectedWriteBoundary") {
            Ok(())
        } else {
            Err(EngineError::Storage)
        };
    }
    let Some(index) = index.filter(|value| *value < operations_count) else {
        return Err(EngineError::Storage);
    };
    let operation_path = |suffix: &str| format!("/operations/{index}{suffix}");
    let matches_one = |suffixes: &[&str]| {
        path.is_some_and(|value| suffixes.iter().any(|suffix| value == operation_path(suffix)))
    };
    let valid = match reason {
        ActuationRefusalReasonV1::WriteRefused => matches_one(&[
            "/record",
            "/record/provenance/sourceVersionId",
            "/record/provenance/sourceRevisionId",
            "/record/provenance/sourceLocator",
            "/record/provenance/canonicalSourceHash",
            "/collection",
            "/recordKey",
            "/payloadJson",
        ]),
        ActuationRefusalReasonV1::WriteCursorExhausted => {
            matches_one(&["/record", "/collection", "/supersedeLogicalId"])
        }
        ActuationRefusalReasonV1::ProvenanceRoleMismatch => {
            matches_one(&["/record/provenance/role"])
        }
        ActuationRefusalReasonV1::ReferenceUnavailable => matches_one(&[
            "/record/provenance/sourceRevisionId",
            "/record/from",
            "/record/to",
            "/dependency/sourceRevisionId",
            "/dependency/derivedRevisionId",
        ]),
        ActuationRefusalReasonV1::DependencyRefused
        | ActuationRefusalReasonV1::DependencyGenerationExhausted => matches_one(&["/dependency"]),
        ActuationRefusalReasonV1::LifecycleRefused => matches_one(&[
            "/expectedCurrentRevisionId",
            "/toState",
            "/requireEmbedded",
            "/stagedLogicalId",
            "/expectedStagedRevisionId",
            "/supersedeLogicalId",
            "/expectedSupersededRevisionId",
        ]),
        ActuationRefusalReasonV1::DependencyClosureRequired => matches_one(&[""]),
        ActuationRefusalReasonV1::ExpectedWriteBoundaryMismatch => unreachable!(),
    };
    valid.then_some(()).ok_or(EngineError::Storage)
}

fn stored_legacy_artifact_revision_id_is_valid(value: &str) -> bool {
    value.strip_prefix("_fdb:r:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn receipt_artifact_revision_id_is_valid(value: &str) -> bool {
    stored_artifact_revision_id_is_valid(value)
        || stored_legacy_artifact_revision_id_is_valid(value)
}

fn validate_source_refs(
    connection: &Connection,
    scope: &str,
    operation_id: &str,
    max_refs: usize,
) -> Result<BTreeSet<(&'static str, String)>, EngineError> {
    let limit = i64::try_from(max_refs.saturating_add(1)).map_err(|_| EngineError::Storage)?;
    let mut statement = connection
        .prepare(
            "SELECT schema_version,ref_kind,ref_value \
             FROM _fathomdb_actuation_receipt_source_refs \
             WHERE scope=?1 AND operation_id=?2 ORDER BY ref_kind,ref_value LIMIT ?3",
        )
        .map_err(|_| EngineError::Storage)?;
    let rows = statement
        .query_map(params![scope, operation_id, limit], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })
        .map_err(|_| EngineError::Storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| EngineError::Storage)?;
    if rows.len() > max_refs || rows.len() > MAX_SOURCE_REFS {
        return Err(EngineError::Storage);
    }
    let mut validated = BTreeSet::new();
    for (schema, kind, value) in rows {
        let kind = match kind.as_str() {
            "source_id" => {
                let valid = SourceId::new(value.clone()).is_ok()
                    || value.starts_with(SourceId::ENGINE_PREFIX)
                    || value == SourceId::LEGACY_PRE_0_8_20;
                valid.then_some("source_id")
            }
            "source_revision_id" => {
                stored_artifact_revision_id_is_valid(&value).then_some("source_revision_id")
            }
            "artifact_revision_id" => {
                receipt_artifact_revision_id_is_valid(&value).then_some("artifact_revision_id")
            }
            _ => None,
        };
        if schema != 1 || kind.is_none() {
            return Err(EngineError::Storage);
        }
        validated.insert((kind.expect("validated source-reference kind"), value));
    }
    Ok(validated)
}

fn store_receipt(
    connection: &Connection,
    scope: &str,
    receipt: &ActuationReceiptV1,
    operations: usize,
) -> Result<(), EngineError> {
    let operations = i64::try_from(operations).map_err(|_| EngineError::Storage)?;
    let refused_operation_index = receipt
        .refused_operation_index
        .map(|value| i64::try_from(value).map_err(|_| EngineError::Storage))
        .transpose()?;
    let resulting_write_boundary = receipt
        .resulting_write_boundary
        .map(|value| i64::try_from(value).map_err(|_| EngineError::Storage))
        .transpose()?;
    let resulting_dependency_generation = receipt
        .resulting_dependency_generation
        .map(|value| i64::try_from(value).map_err(|_| EngineError::Storage))
        .transpose()?;
    let reasons = receipt.reason_codes.iter().map(|reason| reason.as_str()).collect::<Vec<_>>();
    let pending =
        receipt.pending_projection_write_cursors.iter().map(u64::to_string).collect::<Vec<_>>();
    let projection_generation_id =
        receipt.projection_generation_id.as_ref().map(super::ProjectionGenerationId::as_str);
    connection
        .execute(
            "INSERT INTO _fathomdb_actuation_receipts(\
               scope,operation_id,schema_version,request_sha256,operations_count,outcome,\
               refused_operation_index,refused_field_path,reason_codes_json,\
               affected_revision_ids_json,resulting_write_boundary,\
               resulting_dependency_generation,pending_projection_write_cursors_json,\
               closure_operation_ids_json,projection_generation_id\
             ) VALUES(?1,?2,1,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                scope,
                receipt.operation_id,
                receipt.request_sha256,
                operations,
                receipt.outcome.as_str(),
                refused_operation_index,
                receipt.refused_field_path,
                serde_json::to_string(&reasons).map_err(|_| EngineError::Storage)?,
                serde_json::to_string(&receipt.affected_revision_ids)
                    .map_err(|_| EngineError::Storage)?,
                resulting_write_boundary,
                resulting_dependency_generation,
                serde_json::to_string(&pending).map_err(|_| EngineError::Storage)?,
                serde_json::to_string(&receipt.closure_operation_ids)
                    .map_err(|_| EngineError::Storage)?,
                projection_generation_id,
            ],
        )
        .map_err(|_| EngineError::Storage)?;
    Ok(())
}

fn collect_source_refs(request: &ActuationBatchV1) -> BTreeSet<(&'static str, String)> {
    let mut refs = BTreeSet::new();
    for operation in &request.operations {
        match operation {
            ActuationOperationV1::PutCanonicalNode(node)
            | ActuationOperationV1::PutDerivedNode(node) => {
                refs.insert(("source_id", node.source_id.as_str().to_string()));
                refs.insert((
                    "artifact_revision_id",
                    node.provenance.artifact_revision_id.as_str().to_string(),
                ));
                if let Some(source) = &node.provenance.source_revision_id {
                    refs.insert(("source_revision_id", source.as_str().to_string()));
                }
            }
            ActuationOperationV1::PutDerivedEdge(edge) => {
                refs.insert(("source_id", edge.source_id.as_str().to_string()));
                refs.insert((
                    "artifact_revision_id",
                    edge.provenance.artifact_revision_id.as_str().to_string(),
                ));
                if let Some(source) = &edge.provenance.source_revision_id {
                    refs.insert(("source_revision_id", source.as_str().to_string()));
                }
            }
            ActuationOperationV1::RegisterSourceDependency(dependency) => {
                refs.insert((
                    "source_revision_id",
                    dependency.source_revision_id.as_str().to_string(),
                ));
                refs.insert((
                    "artifact_revision_id",
                    dependency.derived_revision_id.as_str().to_string(),
                ));
            }
            ActuationOperationV1::TransitionLifecycle(lifecycle) => {
                refs.insert((
                    "artifact_revision_id",
                    lifecycle.expected_current_revision_id.as_str().to_string(),
                ));
            }
            ActuationOperationV1::PutLatestState(_) => {}
            ActuationOperationV1::ActivateStagedSource(activate) => {
                refs.insert(("artifact_revision_id", activate.expected_staged_revision_id.clone()));
                refs.insert(("source_revision_id", activate.expected_staged_revision_id.clone()));
                if let Some(sup_rev) = &activate.expected_superseded_revision_id {
                    refs.insert(("artifact_revision_id", sup_rev.clone()));
                    refs.insert(("source_revision_id", sup_rev.clone()));
                }
            }
        }
    }
    refs
}

fn enrich_affected_refs(
    connection: &Connection,
    scope: &str,
    affected_revision_ids: &[String],
    refs: &mut BTreeSet<(&'static str, String)>,
) -> Result<(), EngineError> {
    for revision in affected_revision_ids {
        refs.insert(("artifact_revision_id", revision.clone()));
        let row: Option<(String, i64, String, Option<String>)> = connection
            .query_row(
                "SELECT ar.artifact_class,ar.write_cursor,ar.artifact_role,link.source_id \
                 FROM _fathomdb_artifact_revisions ar \
                 LEFT JOIN _fathomdb_source_links link \
                   ON link.scope=ar.scope AND link.artifact_revision_id=ar.revision_id \
                 WHERE ar.scope=?1 AND ar.revision_id=?2",
                params![scope, revision],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((artifact_class, write_cursor, role, linked_source_id)) = row else {
            return Err(EngineError::Storage);
        };
        if role != "legacy" && linked_source_id.is_none() {
            return Err(EngineError::Storage);
        }
        if role == "canonical_source" {
            refs.insert(("source_revision_id", revision.clone()));
        }
        let source_id = match linked_source_id {
            Some(source_id) => Some(source_id),
            None => {
                let table = match artifact_class.as_str() {
                    "node" => "canonical_nodes",
                    "edge" => "canonical_edges",
                    _ => return Err(EngineError::Storage),
                };
                connection
                    .query_row(
                        &format!(
                            "SELECT source_id FROM {table} WHERE scope=?1 AND write_cursor=?2"
                        ),
                        params![scope, write_cursor],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|_| EngineError::Storage)?
                    .flatten()
            }
        };
        if let Some(source_id) = source_id {
            refs.insert(("source_id", source_id));
        }
    }
    Ok(())
}

fn store_source_refs(
    connection: &Connection,
    scope: &str,
    operation_id: &str,
    refs: &BTreeSet<(&'static str, String)>,
    operations_count: usize,
    affected_count: usize,
) -> Result<(), EngineError> {
    if refs.len() > source_ref_limit(operations_count, affected_count) {
        return Err(EngineError::Storage);
    }
    for (kind, value) in refs {
        connection
            .execute(
                "INSERT INTO _fathomdb_actuation_receipt_source_refs(\
                   scope,operation_id,schema_version,ref_kind,ref_value\
                 ) VALUES(?1,?2,1,?3,?4)",
                params![scope, operation_id, kind, value],
            )
            .map_err(|_| EngineError::Storage)?;
    }
    Ok(())
}

pub(super) fn redact_actuation_receipts_for_refs(
    connection: &Connection,
    scope: &str,
    refs: &BTreeSet<(String, String)>,
) -> Result<(), EngineError> {
    if refs.is_empty() {
        return Ok(());
    }
    let has_any_refs: bool = connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_actuation_receipt_source_refs WHERE scope=?1 LIMIT 1)",
        )
        .and_then(|mut s| s.query_row([scope], |r| r.get(0)))
        .map_err(|_| EngineError::Storage)?;
    if !has_any_refs {
        return Ok(());
    }
    for (kind, value) in refs {
        let mut after = String::new();
        loop {
            let operation_ids = {
                let mut statement = connection
                    .prepare_cached(
                        "SELECT operation_id FROM _fathomdb_actuation_receipt_source_refs \
                         WHERE scope=?1 AND ref_kind=?2 AND ref_value=?3 AND operation_id>?4 \
                         ORDER BY operation_id LIMIT 64",
                    )
                    .map_err(|_| EngineError::Storage)?;
                let rows = statement
                    .query_map(params![scope, kind, value, after], |row| row.get::<_, String>(0))
                    .map_err(|_| EngineError::Storage)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(|_| EngineError::Storage)?;
                rows
            };
            let Some(last) = operation_ids.last().cloned() else {
                break;
            };
            for operation_id in operation_ids {
                let digest: String = connection
                    .query_row(
                        "SELECT request_sha256 FROM _fathomdb_actuation_receipts \
                         WHERE scope=?1 AND operation_id=?2 AND outcome!='erased'",
                        params![scope, &operation_id],
                        |row| row.get(0),
                    )
                    .map_err(|_| EngineError::Storage)?;
                let _ = load_receipt(connection, scope, &operation_id, &digest, None)?
                    .ok_or(EngineError::Storage)?;
                connection
                    .execute(
                        "DELETE FROM _fathomdb_actuation_receipt_source_refs \
                         WHERE scope=?1 AND operation_id=?2",
                        params![scope, &operation_id],
                    )
                    .map_err(|_| EngineError::Storage)?;
                connection
                    .execute(
                        "UPDATE _fathomdb_actuation_receipts SET \
                           request_sha256=NULL,operations_count=NULL,outcome='erased', \
                           refused_operation_index=NULL,refused_field_path=NULL, \
                           reason_codes_json='[]',affected_revision_ids_json='[]', \
                           resulting_write_boundary=NULL,resulting_dependency_generation=NULL, \
                           pending_projection_write_cursors_json='[]',closure_operation_ids_json='[]', \
                           projection_generation_id=NULL \
                         WHERE scope=?1 AND operation_id=?2",
                        params![scope, &operation_id],
                    )
                    .map_err(|_| EngineError::Storage)?;
            }
            after = last;
        }
    }
    Ok(())
}

fn current_revision_for_logical(
    connection: &Connection,
    scope: &str,
    logical_id: &str,
) -> Result<Option<(String, LifecycleState, String)>, EngineError> {
    let row: Option<(String, String, String)> = connection
        .query_row(
            "SELECT ar.revision_id,n.state,ar.artifact_role \
             FROM canonical_nodes n JOIN _fathomdb_artifact_revisions ar \
               ON ar.scope=n.scope AND ar.artifact_class='node' AND ar.write_cursor=n.write_cursor \
             WHERE n.scope=?1 AND n.logical_id=?2 AND n.superseded_at IS NULL",
            params![scope, logical_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| EngineError::Storage)?;
    row.map(|(revision, state, role)| {
        Ok((revision, LifecycleState::from_str_opt(&state).ok_or(EngineError::Storage)?, role))
    })
    .transpose()
}

fn prior_edge_revisions(
    connection: &Connection,
    scope: &str,
    edge: &ProvenancedEdgeV1,
    limit: usize,
) -> Result<Vec<(String, String)>, EngineError> {
    let limit = i64::try_from(limit).map_err(|_| EngineError::Storage)?;
    let mut revisions = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(logical_id) = edge.logical_id.as_deref() {
        let mut statement = connection
            .prepare(
                "SELECT ar.revision_id,e.source_id FROM canonical_edges e \
                 JOIN _fathomdb_artifact_revisions ar \
                   ON ar.scope=e.scope AND ar.artifact_class='edge' AND ar.write_cursor=e.write_cursor \
                 WHERE e.scope=?1 AND e.logical_id=?2 AND e.superseded_at IS NULL \
                 ORDER BY e.write_cursor LIMIT ?3",
            )
            .map_err(|_| EngineError::Storage)?;
        let rows = statement
            .query_map(params![scope, logical_id, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get(1)?))
            })
            .map_err(|_| EngineError::Storage)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| EngineError::Storage)?;
        for (revision, source_id) in rows {
            if seen.insert(revision.clone()) {
                revisions.push((revision, source_id));
            }
        }
    }
    if edge.body.is_some() {
        let mut statement = connection
            .prepare(
                "SELECT ar.revision_id,e.source_id FROM canonical_edges e \
                 JOIN _fathomdb_artifact_revisions ar \
                   ON ar.scope=e.scope AND ar.artifact_class='edge' AND ar.write_cursor=e.write_cursor \
                 WHERE e.scope=?1 AND e.from_id=?2 AND e.to_id=?3 AND e.kind=?4 \
                   AND e.superseded_at IS NULL ORDER BY e.write_cursor LIMIT ?5",
            )
            .map_err(|_| EngineError::Storage)?;
        let rows = statement
            .query_map(params![scope, edge.from, edge.to, edge.kind, limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get(1)?))
            })
            .map_err(|_| EngineError::Storage)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| EngineError::Storage)?;
        for (revision, source_id) in rows {
            if seen.insert(revision.clone()) {
                revisions.push((revision, source_id));
            }
        }
    }
    Ok(revisions)
}

fn expected_affected_revisions(
    connection: &Connection,
    scope: &str,
    request: &ActuationBatchV1,
    outcome: ActuationOutcomeV1,
) -> Result<Vec<String>, EngineError> {
    if outcome == ActuationOutcomeV1::Refused {
        return Ok(Vec::new());
    }
    let mut revisions = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |revision: String| {
        if seen.insert(revision.clone()) {
            revisions.push(revision);
        }
    };
    for operation in &request.operations {
        match operation {
            ActuationOperationV1::PutCanonicalNode(node)
            | ActuationOperationV1::PutDerivedNode(node) => {
                let revision = node.provenance.artifact_revision_id.as_str();
                let cursor = request_revision_cursor(connection, scope, revision, "node")?;
                push(revision.to_string());
                if let Some(logical_id) = node.logical_id.as_deref() {
                    let mut statement = connection
                        .prepare(
                            "SELECT ar.revision_id FROM canonical_nodes n \
                             JOIN _fathomdb_artifact_revisions ar \
                               ON ar.scope=n.scope AND ar.artifact_class='node' AND ar.write_cursor=n.write_cursor \
                             WHERE n.scope=?1 AND n.logical_id=?2 AND n.superseded_at=?3 \
                             ORDER BY n.write_cursor",
                        )
                        .map_err(|_| EngineError::Storage)?;
                    let prior = statement
                        .query_map(params![scope, logical_id, cursor], |row| {
                            row.get::<_, String>(0)
                        })
                        .map_err(|_| EngineError::Storage)?
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .map_err(|_| EngineError::Storage)?;
                    if prior.len() > 1 {
                        return Err(EngineError::Storage);
                    }
                    for revision in prior {
                        push(revision);
                    }
                }
            }
            ActuationOperationV1::PutDerivedEdge(edge) => {
                let revision = edge.provenance.artifact_revision_id.as_str();
                let cursor = request_revision_cursor(connection, scope, revision, "edge")?;
                push(revision.to_string());
                let mut statement = connection
                    .prepare(
                        "SELECT ar.revision_id,e.logical_id,e.from_id,e.to_id,e.kind \
                         FROM canonical_edges e JOIN _fathomdb_artifact_revisions ar \
                           ON ar.scope=e.scope AND ar.artifact_class='edge' AND ar.write_cursor=e.write_cursor \
                         WHERE e.scope=?1 AND e.superseded_at=?2 ORDER BY e.write_cursor",
                    )
                    .map_err(|_| EngineError::Storage)?;
                let prior = statement
                    .query_map(params![scope, cursor], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    })
                    .map_err(|_| EngineError::Storage)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(|_| EngineError::Storage)?;
                if let Some(logical_id) = edge.logical_id.as_deref() {
                    for (revision, prior_logical, _, _, _) in &prior {
                        if prior_logical.as_deref() == Some(logical_id) {
                            push(revision.clone());
                        }
                    }
                }
                if edge.body.is_some() {
                    for (revision, _, from, to, kind) in prior {
                        if from == edge.from && to == edge.to && kind == edge.kind {
                            push(revision);
                        }
                    }
                }
            }
            ActuationOperationV1::RegisterSourceDependency(_) => {}
            ActuationOperationV1::TransitionLifecycle(lifecycle) => {
                push(lifecycle.expected_current_revision_id.as_str().to_string());
            }
            ActuationOperationV1::PutLatestState(_) => {}
            ActuationOperationV1::ActivateStagedSource(activate) => {
                push(activate.expected_staged_revision_id.clone());
                if let Some(sup_rev) = &activate.expected_superseded_revision_id {
                    push(sup_rev.clone());
                }
            }
        }
    }
    Ok(revisions)
}

fn request_revision_cursor(
    connection: &Connection,
    scope: &str,
    revision_id: &str,
    artifact_class: &str,
) -> Result<i64, EngineError> {
    connection
        .query_row(
            "SELECT write_cursor FROM _fathomdb_artifact_revisions \
             WHERE scope=?1 AND revision_id=?2 AND artifact_class=?3",
            params![scope, revision_id, artifact_class],
            |row| row.get(0),
        )
        .map_err(|_| EngineError::Storage)
}

fn simulation_cursor_base(
    connection: &Connection,
    put_count: u64,
    preferred: u64,
) -> Result<u64, EngineError> {
    if put_count == 0 {
        return Ok(preferred.min(i64::MAX as u64));
    }
    if preferred.checked_add(put_count).is_some_and(|value| value <= i64::MAX as u64) {
        return Ok(preferred);
    }
    let needed = i64::try_from(put_count).map_err(|_| EngineError::Storage)?;
    let mut ceiling = i64::MAX;
    let mut stmt = connection
        .prepare_cached(
            "SELECT MAX(write_cursor) FROM (\
               SELECT MAX(write_cursor) AS write_cursor FROM canonical_nodes WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM canonical_edges WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM _fathomdb_artifact_revisions WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM operational_mutations WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM operational_state WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM _fathomdb_projection_terminal WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM _fathomdb_commit_timestamps WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM _fathomdb_vector_rows WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM _fathomdb_vector_spans WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM canonical_attributes WHERE write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM canonical_property_values WHERE entity_class='node' AND write_cursor <= ?1 \
               UNION ALL SELECT MAX(write_cursor) FROM canonical_property_values WHERE entity_class='edge' AND write_cursor <= ?1\
             )",
        )
        .map_err(|_| EngineError::Storage)?;
    loop {
        let highest: Option<i64> =
            stmt.query_row([ceiling], |row| row.get(0)).map_err(|_| EngineError::Storage)?;
        let floor = highest.unwrap_or(0).max(0);
        if ceiling.saturating_sub(floor) >= needed {
            return u64::try_from(floor).map_err(|_| EngineError::Storage);
        }
        if floor <= needed {
            return Err(EngineError::Storage);
        }
        ceiling = floor - 1;
    }
}

fn simulate_request(
    connection: &Connection,
    scope: &str,
    request: &ActuationBatchV1,
    base_cursor: u64,
    provenance_row_cap: u64,
    enable_source_cache: bool,
) -> Result<Option<Refusal>, EngineError> {
    connection
        .execute_batch("SAVEPOINT fathomdb_actuation_validation")
        .map_err(|_| EngineError::Storage)?;
    let outcome = (|| {
        let mut next_cursor = base_cursor;
        let mut affected = BTreeSet::new();
        let mut sim_source_cache =
            enable_source_cache.then(crate::dependency::SourceBodyCache::new);
        for (index, operation) in request.operations.iter().enumerate() {
            match operation {
                ActuationOperationV1::PutCanonicalNode(node)
                | ActuationOperationV1::PutDerivedNode(node) => {
                    let expected_role =
                        matches!(operation, ActuationOperationV1::PutCanonicalNode(_));
                    if matches!(node.provenance.role, ProvenanceRole::Canonical) != expected_role {
                        return Ok(Some(Refusal {
                            reason: ActuationRefusalReasonV1::ProvenanceRoleMismatch,
                            index: Some(index),
                            path: Some(format!("/operations/{index}/record/provenance/role")),
                        }));
                    }
                    let previous = node
                        .logical_id
                        .as_deref()
                        .map(|logical| current_revision_for_logical(connection, scope, logical))
                        .transpose()?
                        .flatten()
                        .map(|(revision, _, _)| revision);
                    let write = PreparedWrite::ProvenancedNode(node.clone());
                    let plan = match validate_write(connection, &write) {
                        Ok(plan) => plan,
                        Err(error) => {
                            return map_domain_error(error, index, operation, None).map(Some);
                        }
                    };
                    match apply_batch_in_transaction(
                        connection,
                        scope,
                        &[write],
                        &[plan],
                        next_cursor,
                        provenance_row_cap,
                        &[],
                        dependency_closure::SoftClosureMode::Proving,
                        CommitEndpointValidationMode::DeferredToActuationSimulation,
                        None,
                        None,
                        None,
                        sim_source_cache.as_mut(),
                    ) {
                        Ok(_) => {
                            if let Some(cache) = sim_source_cache.as_mut() {
                                if expected_role {
                                    crate::dependency::invalidate_source_body_cache(
                                        cache,
                                        scope,
                                        Some(node.provenance.artifact_revision_id.as_str()),
                                        node.logical_id.as_deref(),
                                    );
                                    if let Some(prev) = previous.as_deref() {
                                        crate::dependency::invalidate_source_body_cache(
                                            cache,
                                            scope,
                                            Some(prev),
                                            None,
                                        );
                                    }
                                }
                            }
                            next_cursor = next_cursor.saturating_add(1);
                            affected
                                .insert(node.provenance.artifact_revision_id.as_str().to_string());
                            if let Some(previous) = previous {
                                affected.insert(previous);
                            }
                            if affected.len() > MAX_AFFECTED_REVISIONS {
                                return Ok(Some(Refusal {
                                    reason: ActuationRefusalReasonV1::WriteRefused,
                                    index: Some(index),
                                    path: Some(format!("/operations/{index}/record")),
                                }));
                            }
                        }
                        Err(CommitBatchError::Provenance(error)) => {
                            return map_domain_error(
                                EngineError::Provenance(error),
                                index,
                                operation,
                                None,
                            )
                            .map(Some);
                        }
                        Err(CommitBatchError::Sql(_)) => return Err(EngineError::Storage),
                        Err(CommitBatchError::Engine(error)) => return Err(error),
                        Err(CommitBatchError::WriterPoisoned) => return Err(EngineError::Storage),
                    }
                }
                ActuationOperationV1::PutDerivedEdge(edge) => {
                    let previous =
                        prior_edge_revisions(connection, scope, edge, MAX_AFFECTED_REVISIONS + 1)?;
                    let write = PreparedWrite::ProvenancedEdge(edge.clone());
                    let plan = match validate_write(connection, &write) {
                        Ok(plan) => plan,
                        Err(error) => {
                            return map_domain_error(error, index, operation, None).map(Some);
                        }
                    };
                    match apply_batch_in_transaction(
                        connection,
                        scope,
                        &[write],
                        &[plan],
                        next_cursor,
                        provenance_row_cap,
                        &[],
                        dependency_closure::SoftClosureMode::Proving,
                        CommitEndpointValidationMode::DeferredToActuationSimulation,
                        None,
                        None,
                        None,
                        sim_source_cache.as_mut(),
                    ) {
                        Ok(_) => {
                            next_cursor = next_cursor.saturating_add(1);
                            affected
                                .insert(edge.provenance.artifact_revision_id.as_str().to_string());
                            affected.extend(previous.into_iter().map(|(revision, _)| revision));
                            if affected.len() > MAX_AFFECTED_REVISIONS {
                                return Ok(Some(Refusal {
                                    reason: ActuationRefusalReasonV1::WriteRefused,
                                    index: Some(index),
                                    path: Some(format!("/operations/{index}/record")),
                                }));
                            }
                        }
                        Err(CommitBatchError::Provenance(error)) => {
                            return map_domain_error(
                                EngineError::Provenance(error),
                                index,
                                operation,
                                None,
                            )
                            .map(Some);
                        }
                        Err(CommitBatchError::Sql(_)) => return Err(EngineError::Storage),
                        Err(CommitBatchError::Engine(error)) => return Err(error),
                        Err(CommitBatchError::WriterPoisoned) => return Err(EngineError::Storage),
                    }
                }
                ActuationOperationV1::RegisterSourceDependency(dependency) => {
                    let prospective = DependencyProspectiveState::default();
                    let validated =
                        match crate::dependency::validate_source_dependency_registration_with_cache(
                            connection,
                            scope,
                            dependency.clone(),
                            &prospective,
                            sim_source_cache.as_mut(),
                        ) {
                            Ok(validated) => validated,
                            Err(error) => {
                                let field =
                                    missing_dependency_field(connection, scope, dependency).ok();
                                return map_domain_error(error, index, operation, field).map(Some);
                            }
                        };
                    apply_validated_source_dependency(connection, scope, &validated, 1)?;
                }
                ActuationOperationV1::TransitionLifecycle(lifecycle) => {
                    match apply_lifecycle(
                        connection,
                        scope,
                        lifecycle,
                        index,
                        dependency_closure::SoftClosureMode::Proving,
                    ) {
                        Ok(outcome) => {
                            if let Some(cache) = sim_source_cache.as_mut() {
                                crate::dependency::invalidate_source_body_cache(
                                    cache,
                                    scope,
                                    Some(&outcome.revision),
                                    Some(&lifecycle.logical_id),
                                );
                            }
                            affected.insert(outcome.revision);
                            if affected.len() > MAX_AFFECTED_REVISIONS {
                                return Ok(Some(Refusal {
                                    reason: ActuationRefusalReasonV1::WriteRefused,
                                    index: Some(index),
                                    path: Some(format!("/operations/{index}/record")),
                                }));
                            }
                        }
                        Err(error) => {
                            return match error {
                                RefusalOrInfrastructure::Refusal(refusal) => Ok(Some(refusal)),
                                RefusalOrInfrastructure::Infrastructure(error) => Err(error),
                            }
                        }
                    }
                }
                ActuationOperationV1::PutLatestState(state) => {
                    let plan = match crate::write_validation::validate_latest_state_actuation(
                        connection,
                        &state.collection,
                        &state.record_key,
                        &state.payload_json,
                    ) {
                        Ok(plan) => plan,
                        Err(error) => {
                            return map_domain_error(error, index, operation, None).map(Some);
                        }
                    };
                    let write = PreparedWrite::OpStore {
                        collection: state.collection.clone(),
                        record_key: state.record_key.clone(),
                        schema_id: Some(state.collection.clone()),
                        body: state.payload_json.clone(),
                    };
                    match apply_batch_in_transaction(
                        connection,
                        scope,
                        &[write],
                        &[plan],
                        next_cursor,
                        provenance_row_cap,
                        &[],
                        dependency_closure::SoftClosureMode::Proving,
                        CommitEndpointValidationMode::DeferredToActuationSimulation,
                        None,
                        None,
                        None,
                        None,
                    ) {
                        Ok(_) => {
                            next_cursor = next_cursor.saturating_add(1);
                        }
                        Err(CommitBatchError::Provenance(error)) => {
                            return map_domain_error(
                                EngineError::Provenance(error),
                                index,
                                operation,
                                None,
                            )
                            .map(Some);
                        }
                        Err(CommitBatchError::Sql(_)) => return Err(EngineError::Storage),
                        Err(CommitBatchError::Engine(error)) => return Err(error),
                        Err(CommitBatchError::WriterPoisoned) => return Err(EngineError::Storage),
                    }
                }
                ActuationOperationV1::ActivateStagedSource(activate) => {
                    match apply_activate_staged_source(
                        connection,
                        scope,
                        activate,
                        index,
                        &mut next_cursor,
                        dependency_closure::SoftClosureMode::Proving,
                        sim_source_cache.as_mut(),
                    ) {
                        Ok(outcome) => {
                            affected.insert(outcome.staged_revision);
                            if let Some(sup_rev) = outcome.superseded_revision {
                                affected.insert(sup_rev);
                            }
                            if affected.len() > MAX_AFFECTED_REVISIONS {
                                return Ok(Some(Refusal {
                                    reason: ActuationRefusalReasonV1::WriteRefused,
                                    index: Some(index),
                                    path: Some(format!("/operations/{index}/record")),
                                }));
                            }
                        }
                        Err(error) => {
                            return match error {
                                RefusalOrInfrastructure::Refusal(refusal) => Ok(Some(refusal)),
                                RefusalOrInfrastructure::Infrastructure(error) => Err(error),
                            }
                        }
                    }
                }
            }
        }
        validate_prospective_edge_endpoints(connection, scope, request)
    })();
    connection
        .execute_batch(
            "ROLLBACK TO fathomdb_actuation_validation; RELEASE fathomdb_actuation_validation",
        )
        .map_err(|_| EngineError::Storage)?;
    outcome
}

fn validate_prospective_edge_endpoints(
    connection: &Connection,
    scope: &str,
    request: &ActuationBatchV1,
) -> Result<Option<Refusal>, EngineError> {
    let mut exists = connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM canonical_nodes \
             WHERE scope=?1 AND logical_id=?2 AND superseded_at IS NULL AND state='active')",
        )
        .map_err(|_| EngineError::Storage)?;
    for (index, operation) in request.operations.iter().enumerate() {
        let ActuationOperationV1::PutDerivedEdge(edge) = operation else {
            continue;
        };
        for (endpoint, suffix) in [(&edge.from, "from"), (&edge.to, "to")] {
            let present: bool = exists
                .query_row(params![scope, endpoint], |row| row.get(0))
                .map_err(|_| EngineError::Storage)?;
            if !present {
                return Ok(Some(Refusal {
                    reason: ActuationRefusalReasonV1::ReferenceUnavailable,
                    index: Some(index),
                    path: Some(format!("/operations/{index}/record/{suffix}")),
                }));
            }
        }
    }
    Ok(None)
}

fn map_domain_error(
    error: EngineError,
    index: usize,
    operation: &ActuationOperationV1,
    missing_dependency_field: Option<&str>,
) -> Result<Refusal, EngineError> {
    if let ActuationOperationV1::PutLatestState(state) = operation {
        let suffix = match error {
            EngineError::OpStore => "/collection",
            EngineError::SchemaValidation => "/payloadJson",
            EngineError::WriteValidation { .. } => {
                if state.collection.trim().is_empty() {
                    "/collection"
                } else if state.record_key.trim().is_empty() {
                    "/recordKey"
                } else {
                    "/payloadJson"
                }
            }
            other => return Err(other),
        };
        return Ok(Refusal {
            reason: ActuationRefusalReasonV1::WriteRefused,
            index: Some(index),
            path: Some(format!("/operations/{index}{suffix}")),
        });
    }
    let (reason, suffix) = match error {
        EngineError::WriteValidation { .. } | EngineError::SchemaValidation => {
            (ActuationRefusalReasonV1::WriteRefused, "/record")
        }
        EngineError::Provenance(ref provenance)
            if provenance.reason == ProvenanceErrorReason::RoleInvalid =>
        {
            (ActuationRefusalReasonV1::ProvenanceRoleMismatch, "/record/provenance/role")
        }
        EngineError::Provenance(ref provenance)
            if provenance.reason == ProvenanceErrorReason::SourceRevisionMissing =>
        {
            (ActuationRefusalReasonV1::ReferenceUnavailable, "/record/provenance/sourceRevisionId")
        }
        EngineError::Provenance(provenance) => {
            let suffix = format!("/record{}", provenance.field_path);
            return Ok(Refusal {
                reason: ActuationRefusalReasonV1::WriteRefused,
                index: Some(index),
                path: Some(format!("/operations/{index}{suffix}")),
            });
        }
        EngineError::Dependency(ref dependency)
            if dependency.reason == DependencyErrorReason::DependencyGenerationExhausted =>
        {
            (ActuationRefusalReasonV1::DependencyGenerationExhausted, "/dependency")
        }
        EngineError::Dependency(ref dependency)
            if dependency.reason == DependencyErrorReason::DependencyReferenceMissing =>
        {
            let field = missing_dependency_field.unwrap_or("derivedRevisionId");
            let suffix = format!("/dependency/{field}");
            return Ok(Refusal {
                reason: ActuationRefusalReasonV1::ReferenceUnavailable,
                index: Some(index),
                path: Some(format!("/operations/{index}{suffix}")),
            });
        }
        EngineError::Dependency(dependency) => {
            let suffix = if dependency.field_path.is_empty() {
                "/dependency".to_string()
            } else {
                format!("/dependency{}", dependency.field_path)
            };
            return Ok(Refusal {
                reason: ActuationRefusalReasonV1::DependencyRefused,
                index: Some(index),
                path: Some(format!("/operations/{index}{suffix}")),
            });
        }
        EngineError::IllegalTransition { .. } => {
            (ActuationRefusalReasonV1::LifecycleRefused, "/toState")
        }
        other => return Err(other),
    };
    Ok(Refusal { reason, index: Some(index), path: Some(format!("/operations/{index}{suffix}")) })
}

fn missing_dependency_field(
    connection: &Connection,
    scope: &str,
    dependency: &SourceDependencyRegistrationV1,
) -> Result<&'static str, EngineError> {
    let derived_exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_artifact_revisions WHERE scope=?1 AND revision_id=?2)",
            params![scope, dependency.derived_revision_id.as_str()],
            |row| row.get(0),
        )
        .map_err(|_| EngineError::Storage)?;
    Ok(if derived_exists { "sourceRevisionId" } else { "derivedRevisionId" })
}

struct LifecycleApplyOutcome {
    revision: String,
    kind: String,
    write_cursor: u64,
    closure_id: Option<ClosureOperationId>,
    reopened: bool,
    enrolled_vk: bool,
    vector_retired: Option<(String, String)>,
}

fn apply_lifecycle(
    connection: &Connection,
    scope: &str,
    operation: &LifecycleActuationV1,
    index: usize,
    closure_mode: dependency_closure::SoftClosureMode,
) -> Result<LifecycleApplyOutcome, RefusalOrInfrastructure> {
    let current = current_revision_for_logical(connection, scope, &operation.logical_id)
        .map_err(RefusalOrInfrastructure::Infrastructure)?;
    let Some((revision, from_state, role)) = current else {
        return Err(RefusalOrInfrastructure::Refusal(Refusal {
            reason: ActuationRefusalReasonV1::LifecycleRefused,
            index: Some(index),
            path: Some(format!("/operations/{index}/expectedCurrentRevisionId")),
        }));
    };
    if revision != operation.expected_current_revision_id.as_str() {
        return Err(RefusalOrInfrastructure::Refusal(Refusal {
            reason: ActuationRefusalReasonV1::LifecycleRefused,
            index: Some(index),
            path: Some(format!("/operations/{index}/expectedCurrentRevisionId")),
        }));
    }
    if !is_legal_transition_move(from_state, operation.to_state) {
        return Err(RefusalOrInfrastructure::Refusal(Refusal {
            reason: ActuationRefusalReasonV1::LifecycleRefused,
            index: Some(index),
            path: Some(format!("/operations/{index}/toState")),
        }));
    }
    let (write_cursor, kind, row_kind, body, props): (
        i64,
        String,
        String,
        String,
        Option<crate::PropertyMap>,
    ) = connection
        .query_row(
            "SELECT write_cursor,kind,row_kind,body,properties FROM canonical_nodes \
             WHERE scope=?1 AND logical_id=?2 AND superseded_at IS NULL",
            params![scope, &operation.logical_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    crate::properties::decode_properties_row_col(row, 4)?,
                ))
            },
        )
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    let closure_id = if operation.to_state == LifecycleState::Deleted && role == "canonical_source"
    {
        dependency_closure::admit_soft_closure(
            connection,
            scope,
            &revision,
            ClosureCauseV1::SoftDeleted,
            load_next_cursor(connection),
            closure_mode,
        )
        .map_err(RefusalOrInfrastructure::Infrastructure)?
    } else {
        None
    };
    if operation.to_state == LifecycleState::Active {
        validate_nested_projection_sources_for_body(connection, &body, props.as_ref())
            .map_err(RefusalOrInfrastructure::Infrastructure)?;
        dependency_closure::guard_derived_reactivation(connection, scope, write_cursor)
            .map_err(RefusalOrInfrastructure::Infrastructure)?;
    }
    let new_reason =
        if operation.to_state == LifecycleState::Active { None } else { operation.reason.clone() };
    connection
        .execute(
            "UPDATE canonical_nodes SET state=?1, reason=?2 \
             WHERE scope=?3 AND logical_id=?4 AND superseded_at IS NULL",
            params![operation.to_state.as_str(), new_reason, scope, operation.logical_id],
        )
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    let vector_retired =
        vector_storage::refresh_vector_eligibility_for_cursor(connection, write_cursor)
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    purge_row_projections_for_cursor_in(
        connection,
        write_cursor,
        &[ProjectionClass::Attribute, ProjectionClass::PropertyValue, ProjectionClass::PropertyFts],
    )
    .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    if operation.to_state == LifecycleState::Active {
        project_node_attributes(connection, write_cursor, &body, props.as_ref())
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        refresh_vector_attr_values_for_row(connection, write_cursor, &body, props.as_ref())
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    }
    let (reopened, enrolled_vk) = if operation.to_state == LifecycleState::Active {
        super::restore_registered_derived_projections(
            connection,
            write_cursor,
            &kind,
            &body,
            &row_kind,
            props.as_ref(),
        )
        .map_err(RefusalOrInfrastructure::Infrastructure)?
    } else {
        (false, false)
    };
    Ok(LifecycleApplyOutcome {
        revision,
        kind,
        write_cursor: u64::try_from(write_cursor).unwrap_or(0),
        closure_id,
        reopened,
        enrolled_vk,
        vector_retired,
    })
}

struct ActivateStagedSourceOutcome {
    staged_revision: String,
    staged_cursor: u64,
    staged_kind: String,
    promoted_kinds: BTreeSet<String>,
    superseded_revision: Option<String>,
    superseded_cursor: Option<u64>,
    superseded_kind: Option<String>,
    closure_id: Option<ClosureOperationId>,
    staged_parent_pending_projection: bool,
    any_promoted_pending_projection: bool,
    enrolled_vk: bool,
    vector_retired: Option<(String, String)>,
    superseded_boundary: Option<u64>,
}

struct StagedNodeRow {
    cursor: i64,
    kind: String,
    row_kind: String,
    body: String,
    props: Option<crate::PropertyMap>,
}

const ACTIVATE_STAGED_BATCH_CHUNK: usize = 4096;

fn lifecycle_refusal(index: usize, suffix: &str) -> RefusalOrInfrastructure {
    RefusalOrInfrastructure::Refusal(Refusal {
        reason: ActuationRefusalReasonV1::LifecycleRefused,
        index: Some(index),
        path: Some(format!("/operations/{index}{suffix}")),
    })
}

fn validate_nested_or_lifecycle_refusal(
    connection: &Connection,
    body: &str,
    props: Option<&crate::PropertyMap>,
    index: usize,
) -> Result<(), RefusalOrInfrastructure> {
    match validate_nested_projection_sources_for_body(connection, body, props) {
        Ok(()) => Ok(()),
        Err(EngineError::WriteValidation { .. } | EngineError::SchemaValidation) => {
            Err(lifecycle_refusal(index, "/stagedLogicalId"))
        }
        Err(error) => Err(RefusalOrInfrastructure::Infrastructure(error)),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_activate_staged_source(
    connection: &Connection,
    scope: &str,
    op: &ActivateStagedSourceV1,
    index: usize,
    next_cursor: &mut u64,
    closure_mode: dependency_closure::SoftClosureMode,
    source_cache: Option<&mut crate::dependency::SourceBodyCache>,
) -> Result<ActivateStagedSourceOutcome, RefusalOrInfrastructure> {
    // Step 1.1: Verify staged parent exists, is current Pending canonical_source,
    // matches expected_staged_revision_id, has no active barrier, and passes nested validation.
    #[allow(clippy::type_complexity)]
    let staged_row: Option<(
        i64,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        Option<crate::PropertyMap>,
        Option<i64>,
        Option<i64>,
    )> = connection
        .prepare_cached(
            "SELECT n.write_cursor, ar.revision_id, n.state, ar.artifact_role, ar.completeness, \
                    n.kind, n.row_kind, n.body, n.properties, n.valid_from, n.valid_until \
             FROM canonical_nodes n \
             JOIN _fathomdb_artifact_revisions ar \
               ON ar.scope=n.scope AND ar.artifact_class='node' AND ar.write_cursor=n.write_cursor \
             WHERE n.scope=?1 AND n.logical_id=?2 AND n.superseded_at IS NULL",
        )
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
        .query_row(params![scope, &op.staged_logical_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                crate::properties::decode_properties_row_col(row, 8)?,
                row.get(9)?,
                row.get(10)?,
            ))
        })
        .optional()
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    let Some((
        staged_cursor,
        staged_revision,
        staged_state,
        staged_role,
        staged_completeness,
        staged_kind,
        staged_row_kind,
        staged_body,
        staged_props,
        staged_valid_from,
        staged_valid_until,
    )) = staged_row
    else {
        return Err(lifecycle_refusal(index, "/stagedLogicalId"));
    };
    if staged_revision != op.expected_staged_revision_id {
        return Err(lifecycle_refusal(index, "/expectedStagedRevisionId"));
    }
    if staged_state != "pending"
        || staged_role != "canonical_source"
        || staged_completeness != "complete"
    {
        return Err(lifecycle_refusal(index, "/stagedLogicalId"));
    }
    if dependency_closure::active_barrier_for_source(connection, scope, &staged_revision)
        .map_err(RefusalOrInfrastructure::Infrastructure)?
    {
        return Err(lifecycle_refusal(index, "/stagedLogicalId"));
    }
    validate_nested_or_lifecycle_refusal(connection, &staged_body, staged_props.as_ref(), index)?;

    // Step 1.2: Load direct dependents and enforce parent validity window when non-empty.
    let staged_dependents =
        dependency_closure::direct_dependents(connection, scope, &staged_revision)
            .map_err(RefusalOrInfrastructure::Infrastructure)?;
    if !staged_dependents.is_empty() {
        let now = current_epoch_seconds();
        let in_window = staged_valid_from.is_none_or(|vf| vf <= now)
            && staged_valid_until.is_none_or(|vu| vu > now);
        if !in_window {
            return Err(lifecycle_refusal(index, "/stagedLogicalId"));
        }
    }

    // Step 1.3: Verify every staged dependent is a current Pending node, validate
    // dependency chains via hoisted VerifiedPersistedSource, and validate nested projections.
    let mut staged_child_cursors = Vec::with_capacity(staged_dependents.len());
    for dep in &staged_dependents {
        if dep.artifact_class != "node" {
            return Err(lifecycle_refusal(index, "/stagedLogicalId"));
        }
        staged_child_cursors.push(dep.write_cursor);
    }
    staged_child_cursors.sort_unstable();
    staged_child_cursors.dedup();

    let mut staged_children: Vec<StagedNodeRow> = Vec::with_capacity(staged_child_cursors.len());
    for chunk in staged_child_cursors.chunks(ACTIVATE_STAGED_BATCH_CHUNK) {
        let encoded = serde_json::to_string(chunk)
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let mut stmt = connection
            .prepare_cached(
                "SELECT write_cursor, state, superseded_at, kind, row_kind, body, properties \
                 FROM canonical_nodes \
                 WHERE scope=?1 AND write_cursor IN (SELECT value FROM json_each(?2))",
            )
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let rows = stmt
            .query_map(params![scope, &encoded], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    crate::properties::decode_properties_row_col(row, 6)?,
                ))
            })
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        for (cursor, state, superseded_at, kind, row_kind, body, props) in rows {
            if superseded_at.is_some() || state != "pending" {
                return Err(lifecycle_refusal(index, "/stagedLogicalId"));
            }
            staged_children.push(StagedNodeRow { cursor, kind, row_kind, body, props });
        }
    }
    if staged_children.len() != staged_child_cursors.len() {
        return Err(lifecycle_refusal(index, "/stagedLogicalId"));
    }

    if !staged_dependents.is_empty() {
        let cached_source = crate::dependency::try_load_verified_persisted_source(
            connection,
            scope,
            &staged_revision,
        );
        for dep in &staged_dependents {
            crate::dependency::validate_dependency_chain_with_cached_source(
                connection,
                scope,
                &staged_revision,
                &dep.revision_id,
                DependencyValidationMode::Persisted,
                cached_source.as_ref(),
            )
            .map_err(RefusalOrInfrastructure::Infrastructure)?;
        }
    }
    for child in &staged_children {
        validate_nested_or_lifecycle_refusal(connection, &child.body, child.props.as_ref(), index)?;
    }

    // Step 1.4: Determine vector-enrolled promoted rows and enforce `require_embedded` guard.
    let projection_registry = load_projection_registry(connection)
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    let vec_declared = super::vector_projection_declared(connection)
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    let declared_custom_kinds =
        crate::projection_registry::declared_custom_vector_kinds_from(&projection_registry);
    let mut enrolled_vk_set: std::collections::HashSet<String> = connection
        .prepare_cached("SELECT kind FROM _fathomdb_vector_kinds")
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;

    let is_vector_enrolled = |kind: &str, row_kind: &str| -> bool {
        matches!(row_kind, "leaf" | "coverage")
            && (enrolled_vk_set.contains(kind)
                || (vec_declared
                    && (crate::vector_storage::kind_is_builtin_vector_committable(kind)
                        || declared_custom_kinds.contains(kind))))
    };

    let parent_is_vector_enrolled = is_vector_enrolled(&staged_kind, &staged_row_kind);
    let mut vector_enrolled_cursors: Vec<i64> = Vec::new();
    if parent_is_vector_enrolled {
        vector_enrolled_cursors.push(staged_cursor);
    }
    let mut promoted_kinds = BTreeSet::new();
    promoted_kinds.insert(staged_kind.clone());
    for child in &staged_children {
        promoted_kinds.insert(child.kind.clone());
        if is_vector_enrolled(&child.kind, &child.row_kind) {
            vector_enrolled_cursors.push(child.cursor);
        }
    }
    vector_enrolled_cursors.sort_unstable();
    vector_enrolled_cursors.dedup();

    if op.require_embedded && !vector_enrolled_cursors.is_empty() {
        for chunk in vector_enrolled_cursors.chunks(ACTIVATE_STAGED_BATCH_CHUNK) {
            let encoded = serde_json::to_string(chunk)
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
            let any_unembedded: bool = connection
                .prepare_cached(
                    "SELECT EXISTS(\
                       SELECT 1 FROM json_each(?1) c \
                       WHERE NOT EXISTS(\
                         SELECT 1 FROM _fathomdb_projection_terminal pt \
                         WHERE pt.write_cursor = c.value AND pt.state = 'up_to_date'\
                       ) OR NOT EXISTS(\
                         SELECT 1 FROM _fathomdb_vector_rows vr \
                         WHERE vr.write_cursor = c.value\
                       )\
                     )",
                )
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
                .query_row([&encoded], |row| row.get(0))
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
            if any_unembedded {
                return Err(lifecycle_refusal(index, "/requireEmbedded"));
            }
        }
    }

    // Step 1.5: Validate optional supersede target before mutating any row.
    let superseded_target: Option<(i64, String, String)> = match (
        op.supersede_logical_id.as_deref(),
        op.expected_superseded_revision_id.as_deref(),
    ) {
        (Some(sup_lid), Some(exp_sup_rev)) => {
            let sup_row: Option<(i64, String, String, String, String)> = connection
                .prepare_cached(
                    "SELECT n.write_cursor, ar.revision_id, n.state, ar.artifact_role, n.kind \
                     FROM canonical_nodes n \
                     JOIN _fathomdb_artifact_revisions ar \
                       ON ar.scope=n.scope AND ar.artifact_class='node' AND ar.write_cursor=n.write_cursor \
                     WHERE n.scope=?1 AND n.logical_id=?2 AND n.superseded_at IS NULL",
                )
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
                .query_row(params![scope, sup_lid], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
                })
                .optional()
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
            let Some((sup_cursor, sup_rev, sup_state, sup_role, sup_kind)) = sup_row else {
                return Err(lifecycle_refusal(index, "/supersedeLogicalId"));
            };
            if sup_rev != exp_sup_rev {
                return Err(lifecycle_refusal(index, "/expectedSupersededRevisionId"));
            }
            if sup_state != "active" || sup_role != "canonical_source" {
                return Err(lifecycle_refusal(index, "/supersedeLogicalId"));
            }
            if dependency_closure::active_barrier_for_source(connection, scope, &sup_rev)
                .map_err(RefusalOrInfrastructure::Infrastructure)?
            {
                return Err(lifecycle_refusal(index, "/supersedeLogicalId"));
            }
            Some((sup_cursor, sup_rev, sup_kind))
        }
        (None, None) => None,
        _ => return Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage)),
    };

    // Step 2.1: Activate parent_v2 FIRST so derived children never observe a non-active parent.
    let parent_changed = connection
        .prepare_cached(
            "UPDATE canonical_nodes SET state = 'active', reason = NULL \
             WHERE scope = ?1 AND write_cursor = ?2 AND superseded_at IS NULL AND state = 'pending'",
        )
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
        .execute(params![scope, staged_cursor])
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    if parent_changed != 1 {
        return Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage));
    }

    // Step 2.2: Batch-promote staged children (`4,096`-chunked `json_each`).
    let mut children_changed = 0usize;
    for chunk in staged_child_cursors.chunks(ACTIVATE_STAGED_BATCH_CHUNK) {
        let encoded = serde_json::to_string(chunk)
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let updated = connection
            .prepare_cached(
                "UPDATE canonical_nodes SET state = 'active', reason = NULL \
                 WHERE scope = ?1 \
                   AND write_cursor IN (SELECT value FROM json_each(?2)) \
                   AND superseded_at IS NULL \
                   AND state = 'pending'",
            )
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
            .execute(params![scope, &encoded])
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        children_changed += updated;
    }
    if children_changed != staged_child_cursors.len() {
        return Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage));
    }

    // Step 2.3: Batch-update projections for parent_v2 + promoted children.
    let mut all_promoted_cursors = Vec::with_capacity(staged_child_cursors.len() + 1);
    all_promoted_cursors.push(staged_cursor);
    all_promoted_cursors.extend_from_slice(&staged_child_cursors);

    vector_storage::refresh_vector_eligibility_batch_on_conn(connection, &all_promoted_cursors)
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;

    crate::projection_registry::purge_row_projections_for_cursors_in(
        connection,
        &all_promoted_cursors,
        &[ProjectionClass::Attribute, ProjectionClass::PropertyValue, ProjectionClass::PropertyFts],
    )
    .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;

    let mut pending_attrs = crate::projection_registry::PendingNodeAttributeInserts::default();
    let mut fts_dirty = false;
    crate::projection_registry::project_node_attributes_with_batch_sink(
        connection,
        staged_cursor,
        &staged_body,
        staged_props.as_ref(),
        Some(&projection_registry),
        Some(&mut fts_dirty),
        Some(&mut pending_attrs),
    )
    .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    for child in &staged_children {
        crate::projection_registry::project_node_attributes_with_batch_sink(
            connection,
            child.cursor,
            &child.body,
            child.props.as_ref(),
            Some(&projection_registry),
            Some(&mut fts_dirty),
            Some(&mut pending_attrs),
        )
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
    }
    pending_attrs
        .flush(connection)
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;

    let mut promoted_attr_rows: Vec<(i64, &str, Option<&crate::PropertyMap>)> =
        Vec::with_capacity(staged_children.len() + 1);
    promoted_attr_rows.push((staged_cursor, staged_body.as_str(), staged_props.as_ref()));
    for child in &staged_children {
        promoted_attr_rows.push((child.cursor, child.body.as_str(), child.props.as_ref()));
    }
    vector_storage::refresh_vector_attr_values_batch_on_conn(
        connection,
        &projection_registry,
        &promoted_attr_rows,
    )
    .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;

    let mut enrolled_vk = false;
    let mut staged_parent_pending_projection = false;
    let mut any_promoted_pending_projection = false;
    if !op.require_embedded && !vector_enrolled_cursors.is_empty() {
        if vec_declared {
            for kind in &promoted_kinds {
                if !enrolled_vk_set.contains(kind)
                    && (crate::vector_storage::kind_is_builtin_vector_committable(kind)
                        || declared_custom_kinds.contains(kind))
                {
                    crate::projection_registry::register_vector_kind(connection, kind).map_err(
                        |_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage),
                    )?;
                    enrolled_vk_set.insert(kind.clone());
                    enrolled_vk = true;
                }
            }
        }
        for chunk in vector_enrolled_cursors.chunks(ACTIVATE_STAGED_BATCH_CHUNK) {
            let encoded = serde_json::to_string(chunk)
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
            let has_missing_terminal: bool = connection
                .prepare_cached(
                    "SELECT EXISTS(\
                       SELECT 1 FROM json_each(?1) c \
                       WHERE NOT EXISTS(\
                         SELECT 1 FROM _fathomdb_projection_terminal pt \
                         WHERE pt.write_cursor = c.value\
                       )\
                     )",
                )
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
                .query_row([&encoded], |row| row.get(0))
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
            if has_missing_terminal {
                any_promoted_pending_projection = true;
                break;
            }
        }
        if parent_is_vector_enrolled {
            let parent_has_terminal: bool = connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1)",
                )
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
                .query_row([staged_cursor], |row| row.get(0))
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
            if !parent_has_terminal {
                staged_parent_pending_projection = true;
            }
        }
    }

    // Step 2.4: Atomically retire parent_v1 (when supersede_logical_id is Some).
    let (
        superseded_revision,
        superseded_cursor,
        superseded_kind,
        closure_id,
        vector_retired,
        superseded_boundary,
    ) = if let Some((sup_cursor, sup_rev, sup_kind)) = superseded_target {
        let boundary = next_cursor
            .checked_add(1)
            .filter(|v| *v <= i64::MAX as u64)
            .ok_or(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        *next_cursor = boundary;
        let boundary_i64 = i64::try_from(boundary)
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let existing_reserved = connection
            .query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key=?1",
                [fathomdb_schema::RESERVED_WRITE_CURSOR_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
            .map(|raw| {
                raw.parse::<u64>().ok().filter(|value| value.to_string() == raw).ok_or_else(|| {
                    RefusalOrInfrastructure::Infrastructure(
                        crate::projection_generation::corruption_error(),
                    )
                })
            })
            .transpose()?
            .unwrap_or(0);
        let new_reserved = existing_reserved.max(boundary);
        connection
            .execute(
                "INSERT INTO _fathomdb_open_state(key, value) VALUES(?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![fathomdb_schema::RESERVED_WRITE_CURSOR_KEY, new_reserved.to_string()],
            )
            .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let sup_changed = connection
                .prepare_cached(
                    "UPDATE canonical_nodes \
                     SET superseded_at = ?1, reason = COALESCE(?2, reason) \
                     WHERE scope = ?3 AND write_cursor = ?4 AND superseded_at IS NULL AND state = 'active'",
                )
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?
                .execute(params![boundary_i64, op.reason.as_deref(), scope, sup_cursor])
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        if sup_changed != 1 {
            return Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage));
        }
        purge_row_projections_for_cursor_in(
            connection,
            sup_cursor,
            &[
                ProjectionClass::Attribute,
                ProjectionClass::PropertyValue,
                ProjectionClass::PropertyFts,
            ],
        )
        .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let vector_retired =
            vector_storage::refresh_vector_eligibility_for_cursor(connection, sup_cursor)
                .map_err(|_| RefusalOrInfrastructure::Infrastructure(EngineError::Storage))?;
        let closure_id = dependency_closure::admit_soft_closure(
            connection,
            scope,
            &sup_rev,
            ClosureCauseV1::Superseded,
            boundary,
            closure_mode,
        )
        .map_err(RefusalOrInfrastructure::Infrastructure)?;
        (
            Some(sup_rev),
            Some(u64::try_from(sup_cursor).unwrap_or(0)),
            Some(sup_kind),
            closure_id,
            vector_retired,
            Some(boundary),
        )
    } else {
        (None, None, None, None, None, None)
    };

    // Invalidate per-batch source body cache for both parents.
    if let Some(cache) = source_cache {
        crate::dependency::invalidate_source_body_cache(
            cache,
            scope,
            Some(&staged_revision),
            Some(&op.staged_logical_id),
        );
        if let Some(sup_rev) = superseded_revision.as_deref() {
            crate::dependency::invalidate_source_body_cache(
                cache,
                scope,
                Some(sup_rev),
                op.supersede_logical_id.as_deref(),
            );
        }
    }

    Ok(ActivateStagedSourceOutcome {
        staged_revision,
        staged_cursor: u64::try_from(staged_cursor).unwrap_or(0),
        staged_kind,
        promoted_kinds,
        superseded_revision,
        superseded_cursor,
        superseded_kind,
        closure_id,
        staged_parent_pending_projection,
        any_promoted_pending_projection,
        enrolled_vk,
        vector_retired,
        superseded_boundary,
    })
}

enum RefusalOrInfrastructure {
    Refusal(Refusal),
    Infrastructure(EngineError),
}

#[cfg(test)]
thread_local! {
    static ACTUATE_PROJECTION_BUSY_RETRIES_FOR_TEST: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

enum ActuateTxError {
    BeginBusy(rusqlite::Error),
    Engine(EngineError),
}

impl From<EngineError> for ActuateTxError {
    fn from(error: EngineError) -> Self {
        Self::Engine(error)
    }
}

enum ActuationAttempt {
    New(ActuationReceiptV1),
    Replay(ActuationReceiptV1),
}

impl From<EngineError> for RefusalOrInfrastructure {
    fn from(error: EngineError) -> Self {
        Self::Infrastructure(error)
    }
}

impl Engine {
    /// Atomically apply a bounded, caller-decided semantic actuation batch.
    ///
    /// The Engine validates structure and lifecycle invariants but does not make
    /// semantic judgments. Exact operation-ID replay returns the stored terminal
    /// receipt without repeating domain work.
    ///
    /// # Errors
    ///
    /// Returns `Actuation` for an operation-ID conflict or erased tombstone,
    /// `Storage`/`Closing` for infrastructure failure, and a terminal refused
    /// receipt for admitted domain failure.
    pub fn actuate(&self, request: ActuationBatchV1) -> Result<ActuationReceiptV1, EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        let write_scope = self.scope_predicate().require_write_scope("actuate")?.to_string();
        validate_request(&request)?;
        let digest = request_digest(&request);
        let initial = {
            let mut connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
            let connection = connection.as_mut().ok_or(EngineError::Closing)?;
            erasure_queue::guard_admin(connection)?;
            dependency_closure::maintain_before_writer(connection)?;
            load_receipt(connection, &write_scope, &request.operation_id, &digest, Some(&request))
        };
        match initial {
            Ok(Some(receipt)) => {
                self.counters.record_actuation_idempotent_replay();
                return Ok(receipt);
            }
            Ok(None) => {}
            Err(error) => {
                self.emit_event(lifecycle::Phase::Started, lifecycle::EventCategory::Writer, None);
                let code = error.stable_code();
                self.counters.record_engine_error(&error);
                self.emit_event(
                    lifecycle::Phase::Failed,
                    lifecycle::EventCategory::Writer,
                    Some(code),
                );
                self.emit_event(
                    lifecycle::Phase::Failed,
                    lifecycle::EventCategory::Error,
                    Some(code),
                );
                return Err(error);
            }
        }

        #[cfg(any(test, feature = "test-hooks"))]
        {
            let delay = self.actuation_after_initial_lookup_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
        }
        let mut admitted_started = None;
        let result = self.actuate_new(&write_scope, &request, &digest, &mut admitted_started);
        match result {
            Ok(ActuationAttempt::Replay(receipt)) => {
                self.counters.record_actuation_idempotent_replay();
                Ok(receipt)
            }
            Ok(ActuationAttempt::New(receipt)) => {
                let started = admitted_started.expect("new actuation has an admission timestamp");
                self.counters.record_write_commit_duration(started.elapsed());
                self.detect_slow(started, lifecycle::EventCategory::Writer);
                let rows = if receipt.outcome == ActuationOutcomeV1::Committed {
                    request
                        .operations
                        .iter()
                        .filter(|operation| {
                            matches!(
                                operation,
                                ActuationOperationV1::PutCanonicalNode(_)
                                    | ActuationOperationV1::PutDerivedNode(_)
                                    | ActuationOperationV1::PutDerivedEdge(_)
                                    | ActuationOperationV1::PutLatestState(_)
                            )
                        })
                        .count() as u64
                } else {
                    0
                };
                self.counters.record_write(rows);
                self.emit_event(lifecycle::Phase::Finished, lifecycle::EventCategory::Writer, None);
                Ok(receipt)
            }
            Err(error) => {
                if let Some(started) = admitted_started {
                    self.detect_slow(started, lifecycle::EventCategory::Writer);
                } else {
                    self.emit_event(
                        lifecycle::Phase::Started,
                        lifecycle::EventCategory::Writer,
                        None,
                    );
                }
                let code = error.stable_code();
                self.counters.record_engine_error(&error);
                self.emit_event(
                    lifecycle::Phase::Failed,
                    lifecycle::EventCategory::Writer,
                    Some(code),
                );
                self.emit_event(
                    lifecycle::Phase::Failed,
                    lifecycle::EventCategory::Error,
                    Some(code),
                );
                Err(error)
            }
        }
    }

    fn projection_runtime_has_busy_work(&self) -> bool {
        self.projection_runtime
            .shared
            .state
            .lock()
            .map(|state| state.active_jobs > 0 || state.queued_jobs > 0)
            .unwrap_or(false)
    }

    fn actuate_new(
        &self,
        scope: &str,
        request: &ActuationBatchV1,
        digest: &str,
        admitted_started: &mut Option<Instant>,
    ) -> Result<ActuationAttempt, EngineError> {
        const MAX_PROJECTION_BUSY_RETRIES: usize = 3;
        const MAX_PROJECTION_BUSY_RETRY_ELAPSED: std::time::Duration =
            std::time::Duration::from_secs(15);
        if request.operations.iter().any(|operation| {
            matches!(
                operation,
                ActuationOperationV1::TransitionLifecycle(_)
                    | ActuationOperationV1::ActivateStagedSource(_)
            )
        }) {
            self.drain_for_non_embedding_mutation()?;
        }
        let mut refs = collect_source_refs(request);
        let mut connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_mut().ok_or(EngineError::Closing)?;
        let retry_started = Instant::now();
        let mut attempt = 0usize;
        loop {
            let projection_busy_before = self.projection_runtime_has_busy_work();
            match self.actuate_new_in_tx(
                connection,
                scope,
                request,
                digest,
                &mut refs,
                admitted_started,
            ) {
                Ok(outcome) => return Ok(outcome),
                Err(ActuateTxError::BeginBusy(err)) => {
                    let timeout_ms: i64 = connection
                        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                        .unwrap_or(0);
                    if attempt < MAX_PROJECTION_BUSY_RETRIES
                        && retry_started.elapsed() < MAX_PROJECTION_BUSY_RETRY_ELAPSED
                        && timeout_ms > 0
                        && (projection_busy_before || self.projection_runtime_has_busy_work())
                    {
                        attempt += 1;
                        #[cfg(test)]
                        ACTUATE_PROJECTION_BUSY_RETRIES_FOR_TEST.with(|c| c.set(c.get() + 1));
                        continue;
                    }
                    self.emit_sqlite_internal_error(&err);
                    return Err(EngineError::Storage);
                }
                Err(ActuateTxError::Engine(err)) => return Err(err),
            }
        }
    }

    fn actuate_new_in_tx(
        &self,
        connection: &mut Connection,
        scope: &str,
        request: &ActuationBatchV1,
        digest: &str,
        refs: &mut BTreeSet<(&'static str, String)>,
        admitted_started: &mut Option<Instant>,
    ) -> Result<ActuationAttempt, ActuateTxError> {
        let tx =
            match connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
                Ok(tx) => tx,
                Err(err) if err.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                    return Err(ActuateTxError::BeginBusy(err));
                }
                Err(err) => {
                    self.emit_sqlite_internal_error(&err);
                    return Err(ActuateTxError::Engine(EngineError::Storage));
                }
            };
        crate::frozen_read::require_clean_visibility(&tx)?;
        dependency_closure::guard_no_pending_physical(&tx)?;
        if let Some(receipt) =
            load_receipt(&tx, scope, &request.operation_id, digest, Some(request))?
        {
            tx.commit().map_err(|_| EngineError::Storage)?;
            return Ok(ActuationAttempt::Replay(receipt));
        }
        self.emit_event(lifecycle::Phase::Started, lifecycle::EventCategory::Writer, None);
        *admitted_started = Some(Instant::now());

        let all_ops_additive_allowlisted = request.operations.iter().all(|op| {
            matches!(
                op,
                ActuationOperationV1::PutCanonicalNode(_)
                    | ActuationOperationV1::PutDerivedNode(_)
                    | ActuationOperationV1::PutDerivedEdge(_)
                    | ActuationOperationV1::RegisterSourceDependency(_)
                    | ActuationOperationV1::PutLatestState(_)
            )
        });
        let coalesce_visibility = crate::write_commit::canonical_batch_has_no_custom_triggers(&tx)
            .map_err(|_| EngineError::Storage)?;
        // Must run BEFORE `simulate_request`, because savepoint simulation increments
        // SQLite's `total_changes()` on `&tx` even when rolled back.
        let trusted_commit_token = self.projection_generation_status_cache.prepare_trusted_commit(
            &tx,
            crate::projection_generation::TrustedCommitter::Primary,
            coalesce_visibility && all_ops_additive_allowlisted,
        );

        let base_cursor = load_next_cursor(&tx);
        if request.expected_write_boundary.is_some_and(|expected| expected != base_cursor) {
            let receipt = receipt_for_refusal(
                request,
                digest.to_string(),
                Refusal {
                    reason: ActuationRefusalReasonV1::ExpectedWriteBoundaryMismatch,
                    index: None,
                    path: Some("/expectedWriteBoundary".into()),
                },
            );
            store_receipt(&tx, scope, &receipt, request.operations.len())?;
            store_source_refs(
                &tx,
                scope,
                &request.operation_id,
                refs,
                request.operations.len(),
                receipt.affected_revision_ids.len(),
            )?;
            #[cfg(any(test, feature = "test-hooks"))]
            if self.force_next_commit_failure.swap(false, Ordering::SeqCst) {
                return Err(ActuateTxError::Engine(EngineError::Storage));
            }
            self.projection_generation_status_cache.invalidate_provenance_watermark();
            tx.commit().map_err(|_| EngineError::Storage)?;
            return Ok(ActuationAttempt::New(receipt));
        }
        let put_count = request
            .operations
            .iter()
            .filter(|operation| {
                matches!(
                    operation,
                    ActuationOperationV1::PutCanonicalNode(_)
                        | ActuationOperationV1::PutDerivedNode(_)
                        | ActuationOperationV1::PutDerivedEdge(_)
                        | ActuationOperationV1::PutLatestState(_)
                ) || matches!(
                    operation,
                    ActuationOperationV1::ActivateStagedSource(activate)
                        if activate.supersede_logical_id.is_some()
                )
            })
            .count() as u64;
        let cursor_available =
            base_cursor.checked_add(put_count).is_some_and(|value| value <= i64::MAX as u64);
        let validation_base = simulation_cursor_base(&tx, put_count, base_cursor)?;
        if let Some(refusal) = simulate_request(
            &tx,
            scope,
            request,
            validation_base,
            self.provenance_row_cap.load(Ordering::Relaxed),
            coalesce_visibility,
        )? {
            let receipt = receipt_for_refusal(request, digest.to_string(), refusal);
            store_receipt(&tx, scope, &receipt, request.operations.len())?;
            store_source_refs(
                &tx,
                scope,
                &request.operation_id,
                refs,
                request.operations.len(),
                receipt.affected_revision_ids.len(),
            )?;
            #[cfg(any(test, feature = "test-hooks"))]
            if self.force_next_commit_failure.swap(false, Ordering::SeqCst) {
                return Err(ActuateTxError::Engine(EngineError::Storage));
            }
            self.projection_generation_status_cache.invalidate_provenance_watermark();
            tx.commit().map_err(|_| EngineError::Storage)?;
            return Ok(ActuationAttempt::New(receipt));
        }
        if !cursor_available {
            let index = request
                .operations
                .iter()
                .position(|operation| {
                    matches!(
                        operation,
                        ActuationOperationV1::PutCanonicalNode(_)
                            | ActuationOperationV1::PutDerivedNode(_)
                            | ActuationOperationV1::PutDerivedEdge(_)
                            | ActuationOperationV1::PutLatestState(_)
                    ) || matches!(
                        operation,
                        ActuationOperationV1::ActivateStagedSource(activate)
                            if activate.supersede_logical_id.is_some()
                    )
                })
                .unwrap_or(0);
            let field_suffix = match request.operations.get(index) {
                Some(ActuationOperationV1::PutLatestState(_)) => "/collection",
                Some(ActuationOperationV1::ActivateStagedSource(_)) => "/supersedeLogicalId",
                _ => "/record",
            };
            let receipt = receipt_for_refusal(
                request,
                digest.to_string(),
                Refusal {
                    reason: ActuationRefusalReasonV1::WriteCursorExhausted,
                    index: Some(index),
                    path: Some(format!("/operations/{index}{field_suffix}")),
                },
            );
            store_receipt(&tx, scope, &receipt, request.operations.len())?;
            store_source_refs(
                &tx,
                scope,
                &request.operation_id,
                refs,
                request.operations.len(),
                receipt.affected_revision_ids.len(),
            )?;
            #[cfg(any(test, feature = "test-hooks"))]
            if self.force_next_commit_failure.swap(false, Ordering::SeqCst) {
                return Err(ActuateTxError::Engine(EngineError::Storage));
            }
            self.projection_generation_status_cache.invalidate_provenance_watermark();
            tx.commit().map_err(|_| EngineError::Storage)?;
            return Ok(ActuationAttempt::New(receipt));
        }
        let batch_writes = request
            .operations
            .iter()
            .filter_map(|operation| match operation {
                ActuationOperationV1::PutCanonicalNode(node)
                | ActuationOperationV1::PutDerivedNode(node) => {
                    Some(PreparedWrite::ProvenancedNode(node.clone()))
                }
                ActuationOperationV1::PutDerivedEdge(edge) => {
                    Some(PreparedWrite::ProvenancedEdge(edge.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let vector_kinds_to_enrol =
            self.batch_vector_kinds_needing_enrolment(&tx, &batch_writes)?;

        let mut trigger_guard = if coalesce_visibility {
            Some(
                crate::write_commit::VisibilityCoalescingGuard::arm(&tx)
                    .map_err(|_| EngineError::Storage)?,
            )
        } else {
            None
        };
        let mut visibility_delta = crate::write_commit::VisibilityDelta::default();

        tx.execute_batch("SAVEPOINT fathomdb_actuation_domain")
            .map_err(|_| EngineError::Storage)?;
        let mut next_cursor = base_cursor;
        let mut dependency_generation = None;
        let mut affected = Vec::new();
        let mut affected_set = BTreeSet::new();
        let mut pending = Vec::new();
        let mut closure_operation_ids = Vec::new();
        let mut refusal = None;
        let mut vector_enrolment_applied = false;
        let mut unstranded = false;
        let mut exec_source_cache =
            coalesce_visibility.then(crate::dependency::SourceBodyCache::new);

        for (index, operation) in request.operations.iter().enumerate() {
            let outcome: Result<(), RefusalOrInfrastructure> = (|| match operation {
                ActuationOperationV1::PutCanonicalNode(node)
                | ActuationOperationV1::PutDerivedNode(node) => {
                    let expected_role =
                        matches!(operation, ActuationOperationV1::PutCanonicalNode(_));
                    let role_matches =
                        matches!(node.provenance.role, ProvenanceRole::Canonical) == expected_role;
                    if !role_matches {
                        Err(RefusalOrInfrastructure::Refusal(Refusal {
                            reason: ActuationRefusalReasonV1::ProvenanceRoleMismatch,
                            index: Some(index),
                            path: Some(format!("/operations/{index}/record/provenance/role")),
                        }))
                    } else {
                        let previous = node
                            .logical_id
                            .as_deref()
                            .map(|logical| current_revision_for_logical(&tx, scope, logical))
                            .transpose()
                            .map_err(RefusalOrInfrastructure::Infrastructure)?
                            .flatten()
                            .map(|(revision, _, _)| revision);
                        let write = PreparedWrite::ProvenancedNode(node.clone());
                        let plan = validate_write(&tx, &write).map_err(|error| {
                            map_domain_error(error, index, operation, None)
                                .map(RefusalOrInfrastructure::Refusal)
                                .unwrap_or_else(RefusalOrInfrastructure::Infrastructure)
                        })?;
                        let enrol = if vector_enrolment_applied {
                            &[]
                        } else {
                            vector_enrolment_applied = true;
                            vector_kinds_to_enrol.as_slice()
                        };
                        match apply_batch_in_transaction(
                            &tx,
                            scope,
                            &[write],
                            &[plan],
                            next_cursor,
                            self.provenance_row_cap.load(Ordering::Relaxed),
                            enrol,
                            dependency_closure::SoftClosureMode::Proving,
                            CommitEndpointValidationMode::DeferredToActuationSimulation,
                            coalesce_visibility.then_some(&mut visibility_delta),
                            None,
                            None,
                            exec_source_cache.as_mut(),
                        ) {
                            Ok((_, repaired, closure_ids)) => {
                                if let Some(cache) = exec_source_cache.as_mut() {
                                    if expected_role {
                                        crate::dependency::invalidate_source_body_cache(
                                            cache,
                                            scope,
                                            Some(node.provenance.artifact_revision_id.as_str()),
                                            node.logical_id.as_deref(),
                                        );
                                        if let Some(prev) = previous.as_deref() {
                                            crate::dependency::invalidate_source_body_cache(
                                                cache,
                                                scope,
                                                Some(prev),
                                                None,
                                            );
                                        }
                                    }
                                }
                                unstranded |= repaired;
                                closure_operation_ids.extend(closure_ids);
                                next_cursor += 1;
                                let new_revision =
                                    node.provenance.artifact_revision_id.as_str().to_string();
                                if affected_set.insert(new_revision.clone()) {
                                    affected.push(new_revision);
                                }
                                if let Some(previous) = previous {
                                    if affected_set.insert(previous.clone()) {
                                        affected.push(previous);
                                    }
                                }
                                let terminal: bool = tx
                                    .query_row(
                                        "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal \
                                         WHERE write_cursor=?1)",
                                        [next_cursor],
                                        |row| row.get(0),
                                    )
                                    .map_err(|_| {
                                        RefusalOrInfrastructure::Infrastructure(EngineError::Storage)
                                    })?;
                                if !terminal {
                                    pending.push(next_cursor);
                                }
                                Ok(())
                            }
                            Err(CommitBatchError::Provenance(error)) => {
                                Err(RefusalOrInfrastructure::Refusal(map_domain_error(
                                    EngineError::Provenance(error),
                                    index,
                                    operation,
                                    None,
                                )?))
                            }
                            Err(CommitBatchError::Sql(_)) => {
                                Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))
                            }
                            Err(CommitBatchError::Engine(error)) => {
                                Err(RefusalOrInfrastructure::Infrastructure(error))
                            }
                            Err(CommitBatchError::WriterPoisoned) => {
                                Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))
                            }
                        }
                    }
                }
                ActuationOperationV1::PutDerivedEdge(edge) => {
                    let previous =
                        prior_edge_revisions(&tx, scope, edge, MAX_AFFECTED_REVISIONS + 1)
                            .map_err(RefusalOrInfrastructure::Infrastructure)?;
                    let write = PreparedWrite::ProvenancedEdge(edge.clone());
                    let plan = validate_write(&tx, &write).map_err(|error| {
                        map_domain_error(error, index, operation, None)
                            .map(RefusalOrInfrastructure::Refusal)
                            .unwrap_or_else(RefusalOrInfrastructure::Infrastructure)
                    })?;
                    match apply_batch_in_transaction(
                        &tx,
                        scope,
                        &[write],
                        &[plan],
                        next_cursor,
                        self.provenance_row_cap.load(Ordering::Relaxed),
                        &[],
                        dependency_closure::SoftClosureMode::Proving,
                        CommitEndpointValidationMode::DeferredToActuationSimulation,
                        coalesce_visibility.then_some(&mut visibility_delta),
                        None,
                        None,
                        exec_source_cache.as_mut(),
                    ) {
                        Ok((_, repaired, closure_ids)) => {
                            unstranded |= repaired;
                            closure_operation_ids.extend(closure_ids);
                            next_cursor += 1;
                            let new_revision =
                                edge.provenance.artifact_revision_id.as_str().to_string();
                            if affected_set.insert(new_revision.clone()) {
                                affected.push(new_revision);
                            }
                            for (revision, _) in previous {
                                if affected_set.insert(revision.clone()) {
                                    affected.push(revision);
                                }
                            }
                            let terminal: bool = tx
                                .query_row(
                                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal \
                                     WHERE write_cursor=?1)",
                                    [next_cursor],
                                    |row| row.get(0),
                                )
                                .map_err(|_| {
                                    RefusalOrInfrastructure::Infrastructure(EngineError::Storage)
                                })?;
                            if !terminal {
                                pending.push(next_cursor);
                            }
                            Ok(())
                        }
                        Err(CommitBatchError::Provenance(error)) => {
                            Err(RefusalOrInfrastructure::Refusal(map_domain_error(
                                EngineError::Provenance(error),
                                index,
                                operation,
                                None,
                            )?))
                        }
                        Err(CommitBatchError::Sql(_)) => {
                            Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))
                        }
                        Err(CommitBatchError::Engine(error)) => {
                            Err(RefusalOrInfrastructure::Infrastructure(error))
                        }
                        Err(CommitBatchError::WriterPoisoned) => {
                            Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))
                        }
                    }
                }
                ActuationOperationV1::RegisterSourceDependency(dependency) => {
                    let prospective = DependencyProspectiveState::default();
                    let validated =
                        crate::dependency::validate_source_dependency_registration_with_cache(
                            &tx,
                            scope,
                            dependency.clone(),
                            &prospective,
                            exec_source_cache.as_mut(),
                        )
                        .map_err(|error| {
                            let field = missing_dependency_field(&tx, scope, dependency).ok();
                            map_domain_error(error, index, operation, field)
                                .map(RefusalOrInfrastructure::Refusal)
                                .unwrap_or_else(RefusalOrInfrastructure::Infrastructure)
                        })?;
                    match validated {
                        ValidatedSourceDependencyRegistration::Replay(_)
                        | ValidatedSourceDependencyRegistration::ProspectiveReplay => Ok(()),
                        ValidatedSourceDependencyRegistration::Insert(_) => {
                            let generation = match dependency_generation {
                                Some(generation) => generation,
                                None => match reserve_dependency_generation(&tx) {
                                    Ok(generation) => {
                                        dependency_generation = Some(generation);
                                        generation
                                    }
                                    Err(error) => {
                                        return Err(
                                            match map_domain_error(error, index, operation, None) {
                                                Ok(mapped) => {
                                                    RefusalOrInfrastructure::Refusal(mapped)
                                                }
                                                Err(error) => {
                                                    RefusalOrInfrastructure::Infrastructure(error)
                                                }
                                            },
                                        );
                                    }
                                },
                            };
                            apply_validated_source_dependency(&tx, scope, &validated, generation)
                                .map_err(RefusalOrInfrastructure::Infrastructure)?;
                            // Later operations in this same atomic batch must
                            // observe the generation of the dependency just
                            // registered. A later refusal rolls this update
                            // back with the actuation-domain savepoint.
                            store_dependency_generation(&tx, generation)
                                .map_err(RefusalOrInfrastructure::Infrastructure)?;
                            if coalesce_visibility {
                                visibility_delta.record_add(scope, "scope_dependency", 0);
                            }
                            Ok(())
                        }
                    }
                }
                ActuationOperationV1::TransitionLifecycle(lifecycle) => {
                    match apply_lifecycle(
                        &tx,
                        scope,
                        lifecycle,
                        index,
                        dependency_closure::SoftClosureMode::Proving,
                    ) {
                        Ok(outcome) => {
                            if let Some(cache) = exec_source_cache.as_mut() {
                                crate::dependency::invalidate_source_body_cache(
                                    cache,
                                    scope,
                                    Some(&outcome.revision),
                                    Some(&lifecycle.logical_id),
                                );
                            }
                            unstranded |= outcome.reopened;
                            if coalesce_visibility {
                                visibility_delta.record_destructive(scope);
                                visibility_delta.record_add(
                                    scope,
                                    format!("node:{}", outcome.kind),
                                    outcome.write_cursor,
                                );
                                visibility_delta.record_add(
                                    scope,
                                    "node_all",
                                    outcome.write_cursor,
                                );
                                if outcome.closure_id.is_some() {
                                    visibility_delta.record_add(scope, "scope_dependency", 0);
                                    visibility_delta.record_add(scope, "edge_any", 0);
                                    visibility_delta.record_add(scope, "vector_ready_all", 0);
                                }
                                if outcome.reopened {
                                    visibility_delta.record_add(
                                        scope,
                                        format!("vector_ready:{}", outcome.kind),
                                        outcome.write_cursor,
                                    );
                                    visibility_delta.record_add(
                                        scope,
                                        "vector_ready_all",
                                        outcome.write_cursor,
                                    );
                                }
                                if outcome.enrolled_vk {
                                    visibility_delta.record_global_struct();
                                }
                                if let Some((ret_scope, ret_kind)) = outcome.vector_retired {
                                    visibility_delta.record_global_struct();
                                    visibility_delta.record_add(
                                        &ret_scope,
                                        format!("vector_ready:{ret_kind}"),
                                        outcome.write_cursor,
                                    );
                                    visibility_delta.record_add(
                                        &ret_scope,
                                        "vector_ready_all",
                                        outcome.write_cursor,
                                    );
                                }
                            }
                            if affected_set.insert(outcome.revision.clone()) {
                                affected.push(outcome.revision);
                            }
                            if let Some(closure_id) = outcome.closure_id {
                                closure_operation_ids.push(closure_id);
                            }
                            Ok(())
                        }
                        Err(error) => Err(error),
                    }
                }
                ActuationOperationV1::PutLatestState(state) => {
                    let plan = crate::write_validation::validate_latest_state_actuation(
                        &tx,
                        &state.collection,
                        &state.record_key,
                        &state.payload_json,
                    )
                    .map_err(|error| {
                        map_domain_error(error, index, operation, None)
                            .map(RefusalOrInfrastructure::Refusal)
                            .unwrap_or_else(RefusalOrInfrastructure::Infrastructure)
                    })?;
                    let write = PreparedWrite::OpStore {
                        collection: state.collection.clone(),
                        record_key: state.record_key.clone(),
                        schema_id: Some(state.collection.clone()),
                        body: state.payload_json.clone(),
                    };
                    match apply_batch_in_transaction(
                        &tx,
                        scope,
                        &[write],
                        &[plan],
                        next_cursor,
                        self.provenance_row_cap.load(Ordering::Relaxed),
                        &[],
                        dependency_closure::SoftClosureMode::Proving,
                        CommitEndpointValidationMode::DeferredToActuationSimulation,
                        coalesce_visibility.then_some(&mut visibility_delta),
                        None,
                        None,
                        None,
                    ) {
                        Ok((_, repaired, closure_ids)) => {
                            unstranded |= repaired;
                            closure_operation_ids.extend(closure_ids);
                            next_cursor += 1;
                            // LatestState writes mark `_fathomdb_projection_terminal` immediately;
                            // emit no pending projection write cursor.
                            Ok(())
                        }
                        Err(CommitBatchError::Provenance(error)) => {
                            Err(RefusalOrInfrastructure::Refusal(map_domain_error(
                                EngineError::Provenance(error),
                                index,
                                operation,
                                None,
                            )?))
                        }
                        Err(CommitBatchError::Sql(_)) => {
                            Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))
                        }
                        Err(CommitBatchError::Engine(error)) => {
                            Err(RefusalOrInfrastructure::Infrastructure(error))
                        }
                        Err(CommitBatchError::WriterPoisoned) => {
                            Err(RefusalOrInfrastructure::Infrastructure(EngineError::Storage))
                        }
                    }
                }
                ActuationOperationV1::ActivateStagedSource(activate) => {
                    match apply_activate_staged_source(
                        &tx,
                        scope,
                        activate,
                        index,
                        &mut next_cursor,
                        dependency_closure::SoftClosureMode::Proving,
                        exec_source_cache.as_mut(),
                    ) {
                        Ok(outcome) => {
                            unstranded |= outcome.any_promoted_pending_projection;
                            if coalesce_visibility {
                                visibility_delta.record_destructive(scope);
                                visibility_delta.record_global_struct();
                                let cursor_mark =
                                    outcome.superseded_boundary.unwrap_or(outcome.staged_cursor);
                                for kind in &outcome.promoted_kinds {
                                    visibility_delta.record_add(
                                        scope,
                                        format!("node:{kind}"),
                                        cursor_mark,
                                    );
                                    visibility_delta.record_add(
                                        scope,
                                        format!("vector_ready:{kind}"),
                                        cursor_mark,
                                    );
                                }
                                visibility_delta.record_add(
                                    scope,
                                    format!("node:{}", outcome.staged_kind),
                                    cursor_mark,
                                );
                                visibility_delta.record_add(scope, "node_all", cursor_mark);
                                visibility_delta.record_add(scope, "vector_ready_all", cursor_mark);
                                visibility_delta.record_add(scope, "scope_dependency", 0);
                                visibility_delta.record_add(scope, "edge_any", 0);
                                if let (Some(sup_kind), Some(sup_cursor)) =
                                    (outcome.superseded_kind.as_deref(), outcome.superseded_cursor)
                                {
                                    visibility_delta.record_add(
                                        scope,
                                        format!("node:{sup_kind}"),
                                        sup_cursor.max(cursor_mark),
                                    );
                                    visibility_delta.record_add(
                                        scope,
                                        format!("vector_ready:{sup_kind}"),
                                        sup_cursor.max(cursor_mark),
                                    );
                                }
                                if outcome.enrolled_vk {
                                    visibility_delta.record_global_struct();
                                }
                                if let Some((ret_scope, ret_kind)) = outcome.vector_retired {
                                    visibility_delta.record_global_struct();
                                    visibility_delta.record_add(
                                        &ret_scope,
                                        format!("vector_ready:{ret_kind}"),
                                        cursor_mark,
                                    );
                                    visibility_delta.record_add(
                                        &ret_scope,
                                        "vector_ready_all",
                                        cursor_mark,
                                    );
                                }
                            }
                            if affected_set.insert(outcome.staged_revision.clone()) {
                                affected.push(outcome.staged_revision);
                            }
                            if let Some(sup_rev) = outcome.superseded_revision {
                                if affected_set.insert(sup_rev.clone()) {
                                    affected.push(sup_rev);
                                }
                            }
                            if outcome.staged_parent_pending_projection {
                                pending.push(outcome.staged_cursor);
                            }
                            if let Some(closure_id) = outcome.closure_id {
                                closure_operation_ids.push(closure_id);
                            }
                            Ok(())
                        }
                        Err(error) => Err(error),
                    }
                }
            })();
            if let Err(error) = outcome {
                match error {
                    RefusalOrInfrastructure::Refusal(value) => {
                        refusal = Some(value);
                        break;
                    }
                    RefusalOrInfrastructure::Infrastructure(error) => {
                        return Err(ActuateTxError::Engine(error));
                    }
                }
            }
            #[cfg(any(test, feature = "test-hooks"))]
            if self.actuation_failure_after_operation.load(Ordering::SeqCst) == index {
                self.actuation_failure_after_operation.store(usize::MAX, Ordering::SeqCst);
                return Err(ActuateTxError::Engine(EngineError::Storage));
            }
        }

        if let Some(refusal) = refusal {
            tx.execute_batch(
                "ROLLBACK TO fathomdb_actuation_domain; RELEASE fathomdb_actuation_domain",
            )
            .map_err(|_| EngineError::Storage)?;
            if let Some(guard) = trigger_guard.as_mut() {
                guard.restore().map_err(|_| EngineError::Storage)?;
            }
            drop(trigger_guard);
            let receipt = receipt_for_refusal(request, digest.to_string(), refusal);
            store_receipt(&tx, scope, &receipt, request.operations.len())?;
            store_source_refs(
                &tx,
                scope,
                &request.operation_id,
                refs,
                request.operations.len(),
                receipt.affected_revision_ids.len(),
            )?;
            #[cfg(any(test, feature = "test-hooks"))]
            if self.force_next_commit_failure.swap(false, Ordering::SeqCst) {
                return Err(ActuateTxError::Engine(EngineError::Storage));
            }
            self.projection_generation_status_cache.invalidate_provenance_watermark();
            tx.commit().map_err(|_| EngineError::Storage)?;
            return Ok(ActuationAttempt::New(receipt));
        }
        if let Some(generation) = dependency_generation {
            store_dependency_generation(&tx, generation)?;
        }
        tx.execute_batch("RELEASE fathomdb_actuation_domain").map_err(|_| EngineError::Storage)?;
        if affected.len() > MAX_AFFECTED_REVISIONS {
            return Err(ActuateTxError::Engine(EngineError::Storage));
        }
        enrich_affected_refs(&tx, scope, &affected, refs)?;
        pending.sort_unstable();
        pending.dedup();
        let projection_generation_id = if pending.is_empty() {
            None
        } else {
            Some(super::projection_generation::current_generation_id(&tx)?)
        };
        let receipt = ActuationReceiptV1 {
            schema_version: 1,
            operation_id: request.operation_id.clone(),
            request_sha256: digest.to_string(),
            outcome: if closure_operation_ids.is_empty() {
                ActuationOutcomeV1::Committed
            } else {
                ActuationOutcomeV1::CommittedClosurePending
            },
            refused_operation_index: None,
            refused_field_path: None,
            reason_codes: Vec::new(),
            affected_revision_ids: affected,
            resulting_write_boundary: Some(next_cursor),
            resulting_dependency_generation: dependency_generation,
            pending_projection_write_cursors: pending,
            projection_generation_id,
            closure_operation_ids: closure_operation_ids
                .iter()
                .map(|id| id.as_str().to_string())
                .collect(),
        };
        if next_cursor > base_cursor {
            crate::temporal::record_batch_commit_timestamp(
                &tx,
                next_cursor,
                crate::temporal::current_epoch_ms(),
            )
            .map_err(|_| EngineError::Storage)?;
        }
        store_receipt(&tx, scope, &receipt, request.operations.len())?;
        store_source_refs(
            &tx,
            scope,
            &request.operation_id,
            refs,
            request.operations.len(),
            receipt.affected_revision_ids.len(),
        )?;
        #[cfg(any(test, feature = "test-hooks"))]
        if self.force_next_commit_failure.swap(false, Ordering::SeqCst) {
            return Err(ActuateTxError::Engine(EngineError::Storage));
        }
        if coalesce_visibility {
            visibility_delta.apply(&tx).map_err(|_| EngineError::Storage)?;
        }
        if let Some(guard) = trigger_guard.as_mut() {
            guard.restore().map_err(|_| EngineError::Storage)?;
        }
        drop(trigger_guard);
        let can_advance_watermark = coalesce_visibility
            && all_ops_additive_allowlisted
            && visibility_delta.destructive_scopes.is_empty()
            && closure_operation_ids.is_empty();
        let prepared_advance = if can_advance_watermark && trusted_commit_token.is_some() {
            self.projection_generation_status_cache.capture_trusted_commit_advance(&tx)
        } else {
            self.projection_generation_status_cache.invalidate_provenance_watermark();
            None
        };
        tx.commit().map_err(|err| {
            self.emit_sqlite_internal_error(&err);
            ActuateTxError::Engine(EngineError::Storage)
        })?;
        if let (Some(token), Some(advance)) = (trusted_commit_token, prepared_advance) {
            self.projection_generation_status_cache.complete_trusted_commit(token, advance);
        }
        self.next_cursor.store(next_cursor, Ordering::SeqCst);
        for closure_id in &closure_operation_ids {
            dependency_closure::finalize_soft_closure(connection, closure_id)?;
        }
        if !receipt.pending_projection_write_cursors.is_empty() || unstranded {
            self.projection_runtime.notify_new_work();
        }
        Ok(ActuationAttempt::New(receipt))
    }
}

impl Engine {
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn set_actuation_after_initial_lookup_delay_ms_for_test(&self, value: u64) {
        self.actuation_after_initial_lookup_delay_ms.store(value, Ordering::SeqCst);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn force_actuation_failure_after_operation_for_test(&self, index: usize) {
        self.actuation_failure_after_operation.store(index, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn canonical(revision: &str) -> ProvenancedNodeV1 {
        ProvenancedNodeV1 {
            kind: "doc".into(),
            body: "body".into(),
            source_id: SourceId::new("source-a").unwrap(),
            logical_id: Some(revision.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new(revision).unwrap(),
                SourceVersionId::new(format!("version-{revision}")).unwrap(),
            ),
        }
    }

    fn derived_edge(body: String, t_valid: i64) -> ProvenancedEdgeV1 {
        ProvenancedEdgeV1 {
            kind: "supports".into(),
            from: "source".into(),
            to: "target".into(),
            source_id: SourceId::new("source-a").unwrap(),
            logical_id: Some("edge-logical".into()),
            body: Some(body),
            t_valid: Some(t_valid),
            t_invalid: None,
            confidence: Some(0.5),
            extractor_model_id: Some("model-a".into()),
            temporal_fallback: Some(false),
            properties: None,
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new("edge-r1").unwrap(),
                SourceVersionId::new("source-v1").unwrap(),
                SourceRevisionId::new("source-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(
                    "0000000000000000000000000000000000000000000000000000000000000000",
                )
                .unwrap(),
            ),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn request_digest_is_deterministic_and_operation_order_sensitive(
            left in "[a-z][a-z0-9]{0,15}",
            right in "[a-z][a-z0-9]{0,15}",
        ) {
            prop_assume!(left != right);
            let forward = ActuationBatchV1::new(
                "property-operation",
                vec![
                    ActuationOperationV1::PutCanonicalNode(canonical(&left)),
                    ActuationOperationV1::PutCanonicalNode(canonical(&right)),
                ],
            ).unwrap();
            let reverse = ActuationBatchV1::new(
                "property-operation",
                vec![
                    ActuationOperationV1::PutCanonicalNode(canonical(&right)),
                    ActuationOperationV1::PutCanonicalNode(canonical(&left)),
                ],
            ).unwrap();

            prop_assert_eq!(request_digest(&forward), request_digest(&forward));
            prop_assert_ne!(request_digest(&forward), request_digest(&reverse));
        }

        #[test]
        fn request_digest_is_sensitive_to_derived_edge_payload(
            body in ".{0,64}",
            other_body in ".{0,64}",
            t_valid in any::<i64>(),
        ) {
            prop_assume!(body != other_body);
            let request = |body| ActuationBatchV1::new(
                "edge-property-operation",
                vec![ActuationOperationV1::PutDerivedEdge(derived_edge(body, t_valid))],
            ).unwrap();
            let first = request(body);
            let second = request(other_body);
            prop_assert_eq!(request_digest(&first), request_digest(&first));
            prop_assert_ne!(request_digest(&first), request_digest(&second));
        }

        #[test]
        fn persisted_receipt_round_trip_and_replay_are_equivalent(
            suffix in "[a-z][a-z0-9]{0,15}",
            body in ".{0,64}",
        ) {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join(format!("property{}", fathomdb_schema::SQLITE_SUFFIX));
            let revision = format!("revision-{suffix}");
            let mut node = canonical(&revision);
            node.body = body;
            let request = ActuationBatchV1::new(
                format!("operation-{suffix}"),
                vec![ActuationOperationV1::PutCanonicalNode(node)],
            ).unwrap();
            let first = {
                let opened = Engine::open(&path).unwrap();
                opened.engine.actuate(request.clone()).unwrap()
            };
            let reopened = Engine::open(&path).unwrap();
            prop_assert_eq!(reopened.engine.actuate(request).unwrap(), first);
        }

        #[test]
        fn committed_receipt_collection_formulas_hold_for_bounded_batches(
            count in 1_usize..16,
            suffix in "[a-z][a-z0-9]{0,8}",
        ) {
            let dir = tempfile::TempDir::new().unwrap();
            let path = dir.path().join(format!("collections{}", fathomdb_schema::SQLITE_SUFFIX));
            let revisions = (0..count)
                .map(|index| format!("revision-{suffix}-{index}"))
                .collect::<Vec<_>>();
            let operations = revisions
                .iter()
                .map(|revision| ActuationOperationV1::PutCanonicalNode(canonical(revision)))
                .collect();
            let request = ActuationBatchV1::new(
                format!("collections-{suffix}"),
                operations,
            ).unwrap();
            let opened = Engine::open(&path).unwrap();
            let receipt = opened.engine.actuate(request.clone()).unwrap();
            prop_assert_eq!(&receipt.affected_revision_ids, &revisions);
            prop_assert_eq!(receipt.resulting_write_boundary, Some(count as u64));
            prop_assert!(receipt.pending_projection_write_cursors.len() <= count);
            prop_assert_eq!(opened.engine.actuate(request).unwrap(), receipt);
        }
    }

    #[test]
    fn refusal_path_grammar_is_exact_and_complete() {
        let admitted = [
            (ActuationRefusalReasonV1::WriteRefused, "/operations/0/record"),
            (
                ActuationRefusalReasonV1::WriteRefused,
                "/operations/0/record/provenance/sourceVersionId",
            ),
            (
                ActuationRefusalReasonV1::WriteRefused,
                "/operations/0/record/provenance/sourceRevisionId",
            ),
            (
                ActuationRefusalReasonV1::WriteRefused,
                "/operations/0/record/provenance/sourceLocator",
            ),
            (
                ActuationRefusalReasonV1::WriteRefused,
                "/operations/0/record/provenance/canonicalSourceHash",
            ),
            (ActuationRefusalReasonV1::WriteRefused, "/operations/0/collection"),
            (ActuationRefusalReasonV1::WriteRefused, "/operations/0/recordKey"),
            (ActuationRefusalReasonV1::WriteRefused, "/operations/0/payloadJson"),
            (ActuationRefusalReasonV1::WriteCursorExhausted, "/operations/0/record"),
            (ActuationRefusalReasonV1::WriteCursorExhausted, "/operations/0/collection"),
            (ActuationRefusalReasonV1::WriteCursorExhausted, "/operations/0/supersedeLogicalId"),
            (
                ActuationRefusalReasonV1::ProvenanceRoleMismatch,
                "/operations/0/record/provenance/role",
            ),
            (
                ActuationRefusalReasonV1::ReferenceUnavailable,
                "/operations/0/record/provenance/sourceRevisionId",
            ),
            (
                ActuationRefusalReasonV1::ReferenceUnavailable,
                "/operations/0/dependency/sourceRevisionId",
            ),
            (
                ActuationRefusalReasonV1::ReferenceUnavailable,
                "/operations/0/dependency/derivedRevisionId",
            ),
            (ActuationRefusalReasonV1::DependencyRefused, "/operations/0/dependency"),
            (ActuationRefusalReasonV1::DependencyGenerationExhausted, "/operations/0/dependency"),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/expectedCurrentRevisionId"),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/toState"),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/requireEmbedded"),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/stagedLogicalId"),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/expectedStagedRevisionId"),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/supersedeLogicalId"),
            (
                ActuationRefusalReasonV1::LifecycleRefused,
                "/operations/0/expectedSupersededRevisionId",
            ),
            (ActuationRefusalReasonV1::DependencyClosureRequired, "/operations/0"),
        ];
        for (reason, path) in admitted {
            assert_eq!(validate_refusal_shape(reason, Some(0), Some(path), 1), Ok(()));
        }
        assert_eq!(
            validate_refusal_shape(
                ActuationRefusalReasonV1::ExpectedWriteBoundaryMismatch,
                None,
                Some("/expectedWriteBoundary"),
                1,
            ),
            Ok(())
        );

        let rejected = [
            (ActuationRefusalReasonV1::WriteRefused, "/operations/0/record/provenance"),
            (
                ActuationRefusalReasonV1::ReferenceUnavailable,
                "/operations/0/unowned/sourceRevisionId",
            ),
            (ActuationRefusalReasonV1::LifecycleRefused, "/operations/0/logicalId"),
            (ActuationRefusalReasonV1::DependencyRefused, "/operations/0/dependency/id"),
        ];
        for (reason, path) in rejected {
            assert!(matches!(
                validate_refusal_shape(reason, Some(0), Some(path), 1),
                Err(EngineError::Storage)
            ));
        }
    }

    #[test]
    fn lifecycle_digest_encodes_reason_exactly_once() {
        fn push_string(bytes: &mut Vec<u8>, value: &str) {
            bytes.extend_from_slice(&(value.len() as u64).to_be_bytes());
            bytes.extend_from_slice(value.as_bytes());
        }

        let lifecycle = LifecycleActuationV1::new(
            "subject",
            ArtifactRevisionId::new("revision-r1").unwrap(),
            LifecycleState::Deleted,
            Some("expired".into()),
        )
        .unwrap();
        let request = ActuationBatchV1::new(
            "digest-operation",
            vec![ActuationOperationV1::TransitionLifecycle(lifecycle)],
        )
        .unwrap();

        let mut bytes = b"fathomdb.actuation.v1\0".to_vec();
        bytes.push(0x01);
        bytes.extend_from_slice(&1_u32.to_be_bytes());
        bytes.push(0x02);
        push_string(&mut bytes, "digest-operation");
        bytes.extend_from_slice(&[0x03, 0x00, 0x04, 0x00, 0x05]);
        bytes.extend_from_slice(&1_u32.to_be_bytes());
        bytes.extend_from_slice(&[0x13, 0x50]);
        push_string(&mut bytes, "subject");
        bytes.push(0x51);
        push_string(&mut bytes, "revision-r1");
        bytes.extend_from_slice(&[0x52, 0x01, 0x53, 0x01]);
        push_string(&mut bytes, "expired");
        let expected = hex_encode(&Sha256::digest(bytes));

        assert_eq!(request_digest(&request), expected);
    }

    #[test]
    fn actuate_returns_write_cursor_exhausted_when_high_artifact_revisions_occupy_i64_max_tail() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join(format!("exhausted-tail{}", fathomdb_schema::SQLITE_SUFFIX));
        let opened = Engine::open(&path).unwrap();
        opened
            .engine
            .write(&[PreparedWrite::AdminSchema {
                name: "checkpoints".to_string(),
                kind: "latest_state".to_string(),
                schema_json: r#"{"type":"object"}"#.to_string(),
                retention_json: "{}".to_string(),
            }])
            .unwrap();
        opened.engine.close().unwrap();

        // Seed canonical_nodes + _fathomdb_artifact_revisions at i64::MAX - 2, i64::MAX - 1,
        // and i64::MAX (leaving next_cursor = i64::MAX). A 2-op batch hits !cursor_available
        // AND the old simulation_cursor_base clamped ceiling = i64::MAX - 2, causing
        // simulate_request to allocate i64::MAX - 1 and collide with UNIQUE(scope, artifact_class, write_cursor).
        {
            let conn = Connection::open(&path).unwrap();
            for (cursor, rev, lid) in [
                (i64::MAX - 2, "seed-rev-m2", "seed-lid-m2"),
                (i64::MAX - 1, "seed-rev-m1", "seed-lid-m1"),
                (i64::MAX, "seed-rev-max", "seed-lid-max"),
            ] {
                conn.execute(
                    "INSERT INTO canonical_nodes(write_cursor, kind, body, source_id, logical_id, row_kind, state, scope) \
                     VALUES(?1, 'note', 'seeded body', 'seed-source', ?2, 'leaf', 'active', '')",
                    params![cursor, lid],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO _fathomdb_artifact_revisions(schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness, scope) \
                     VALUES(1, ?1, 'node', ?2, 'canonical_source', 'complete', '')",
                    params![rev, cursor],
                )
                .unwrap();
            }
        }

        let reopened = Engine::open(&path).unwrap();

        // 1. Valid 2-op mixed batch must return Ok(Refused(WriteCursorExhausted)), NOT Err(Storage).
        let mixed = ActuationBatchV1::new(
            "exhausted-mixed-2op",
            vec![
                ActuationOperationV1::PutCanonicalNode(canonical("fresh-rev-1")),
                ActuationOperationV1::PutLatestState(
                    LatestStateActuationV1::new("checkpoints", "k1", r#"{"step":1}"#).unwrap(),
                ),
            ],
        )
        .unwrap();
        let receipt = reopened
            .engine
            .actuate(mixed)
            .expect("2-op batch near i64::MAX must refuse cleanly, not fail with Storage");
        assert_eq!(receipt.outcome, ActuationOutcomeV1::Refused);
        assert_eq!(receipt.reason_codes, vec![ActuationRefusalReasonV1::WriteCursorExhausted]);
        assert_eq!(receipt.refused_operation_index, Some(0));

        // 2. Domain validation refusal still takes precedence over WriteCursorExhausted.
        let bad_role = ActuationBatchV1::new(
            "exhausted-bad-role-precedence",
            vec![
                ActuationOperationV1::PutDerivedNode(canonical("fresh-rev-bad-role")),
                ActuationOperationV1::PutCanonicalNode(canonical("fresh-rev-2")),
            ],
        )
        .unwrap();
        let role_receipt = reopened
            .engine
            .actuate(bad_role)
            .expect("domain refusal must still take precedence over WriteCursorExhausted");
        assert_eq!(role_receipt.outcome, ActuationOutcomeV1::Refused);
        assert_eq!(
            role_receipt.reason_codes,
            vec![ActuationRefusalReasonV1::ProvenanceRoleMismatch]
        );
        assert_eq!(role_receipt.refused_operation_index, Some(0));

        // 3. Committed high-cursor rows must remain completely intact.
        reopened.engine.close().unwrap();
        let conn = Connection::open(&path).unwrap();
        let seeded_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_artifact_revisions WHERE write_cursor >= ?1",
                [i64::MAX - 2],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(seeded_count, 3);
    }

    #[test]
    fn actuate_retries_begin_immediate_while_projection_worker_holds_write_lock() {
        struct BusyTestEmbedder;
        impl fathomdb_embedder_api::Embedder for BusyTestEmbedder {
            fn identity(&self) -> fathomdb_embedder_api::EmbedderIdentity {
                fathomdb_embedder_api::EmbedderIdentity::new("actuate-busy-test", "v1", 8)
            }
            fn embed(
                &self,
                _text: &str,
            ) -> Result<fathomdb_embedder_api::Vector, fathomdb_embedder_api::EmbedderError>
            {
                Ok(vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("actuate-proj-busy.sqlite");
        let opened =
            Engine::open_with_embedder_for_test(&path, Arc::new(BusyTestEmbedder)).unwrap();
        let engine = Arc::new(opened.engine);
        engine.configure_vector_kind_for_test("doc").unwrap();

        let make_batch = |op_id: &str, rev: &str| {
            ActuationBatchV1::new(
                op_id,
                vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "doc".into(),
                    body: format!("body-{rev}"),
                    source_id: SourceId::new("src-busy-test").unwrap(),
                    logical_id: Some(format!("lid-{rev}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new(rev).unwrap(),
                        SourceVersionId::new(format!("ver-{rev}")).unwrap(),
                    ),
                })],
            )
            .unwrap()
        };

        // 1. Hold the WAL write lock in the projection worker longer than a single 100 ms
        //    `busy_timeout` window (180 ms), while `busy_timeout = 100 > 0`.
        let mut pause = engine.pause_projection_worker_after_wal_transaction_for_test();
        engine.actuate(make_batch("op-seed-1", "rev-seed-1")).unwrap();
        pause
            .wait_ready(std::time::Duration::from_secs(10))
            .expect("projection worker acquires WAL write lock");
        {
            let guard = engine.connection.lock().unwrap();
            guard.as_ref().unwrap().busy_timeout(std::time::Duration::from_millis(100)).unwrap();
        }
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(180));
            drop(pause);
        });
        ACTUATE_PROJECTION_BUSY_RETRIES_FOR_TEST.with(|c| c.set(0));
        let receipt = engine
            .actuate(make_batch("op-under-proj-busy", "rev-under-proj-busy"))
            .expect("actuate must survive bounded SQLITE_BUSY from active projection worker");
        assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
        let positive_retries = ACTUATE_PROJECTION_BUSY_RETRIES_FOR_TEST.with(|c| c.get());
        assert!(
            positive_retries >= 1,
            "expected >= 1 BeginBusy retry while projection worker held lock, got {positive_retries}"
        );
        releaser.join().unwrap();

        // 2. Negative control: explicit `busy_timeout = 0` must fail immediately with 0 retries.
        engine.drain(10_000).unwrap();
        let mut pause2 = engine.pause_projection_worker_after_wal_transaction_for_test();
        engine.actuate(make_batch("op-seed-2", "rev-seed-2")).unwrap();
        pause2
            .wait_ready(std::time::Duration::from_secs(10))
            .expect("projection worker acquires WAL write lock for zero-timeout check");
        {
            let guard = engine.connection.lock().unwrap();
            guard.as_ref().unwrap().busy_timeout(std::time::Duration::ZERO).unwrap();
        }
        ACTUATE_PROJECTION_BUSY_RETRIES_FOR_TEST.with(|c| c.set(0));
        let zero_err = engine
            .actuate(make_batch("op-zero-timeout", "rev-zero-timeout"))
            .expect_err("explicit busy_timeout=0 must fail closed immediately");
        assert!(matches!(zero_err, EngineError::Storage), "expected Storage, got {zero_err:?}");
        assert_eq!(
            ACTUATE_PROJECTION_BUSY_RETRIES_FOR_TEST.with(|c| c.get()),
            0,
            "explicit busy_timeout=0 must perform 0 BeginBusy retries"
        );
        drop(pause2);
        {
            let guard = engine.connection.lock().unwrap();
            guard.as_ref().unwrap().busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        }
        engine.drain(10_000).unwrap();
        engine.close().unwrap();
    }
}
