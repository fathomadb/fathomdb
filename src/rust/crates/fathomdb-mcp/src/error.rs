//! Tool errors (`dev/interfaces/mcp.md` §6). Messages are the adapter's own
//! templates; SDK message text is never copied into them because it may
//! quote record content (MR-012.2).

use fathomdb_sdk::{
    ActuationErrorReason, EngineError, Error as SdkError, ErrorKind, EvidenceErrorReasonV1,
    FrozenReadErrorReason, GraphExpansionErrorReasonV1,
};
use schemars::JsonSchema;
use serde::Serialize;

/// The closed error-class set of interface §6.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    InvalidRequest,
    NotFound,
    Conflict,
    NotReady,
    Unavailable,
    Timeout,
    Busy,
    Internal,
}

/// Static-only zero-echo payload for SDK `EngineError::WriteValidation`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
pub struct WriteValidationDetail {
    /// Static schema/contract field name, when attributed (`Option<&'static str>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'static str>,
    /// Static machine-readable constraint identifier (`&'static str`).
    pub reason: &'static str,
}

/// Boxed SDK-originated error metadata flattened onto [`ToolError`] to keep
/// `size_of::<ToolError>()` compact (`<= 128 B`, zero `result_large_err`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, JsonSchema)]
pub struct SdkErrorMeta {
    /// The SDK error class name when the error came from the SDK.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<&'static str>,
    /// SDK error category (`transient | caller | capacity | fatal`) when mapped from the SDK.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'static str>,
    /// Whether retrying the SDK error may succeed (`category` is `transient` or `capacity`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_retryable: Option<bool>,
    /// Static zero-echo field/reason details for `WriteValidationError` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<WriteValidationDetail>,
}

/// A typed tool error: `{class, code, message, remedy, candidates?, detail?, category?, is_retryable?, validation?}`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, JsonSchema)]
pub struct ToolError {
    pub class: ErrorClass,
    /// Stable code within the class, e.g. `unknown_store`.
    pub code: &'static str,
    /// One-line adapter template; never contains record content.
    pub message: String,
    /// One-line corrective action.
    pub remedy: &'static str,
    /// Nearest addressable store names; present only for `unknown_store`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidates: Option<Vec<String>>,
    /// SDK-originated metadata (`detail`, `category`, `is_retryable`, `validation`),
    /// absent on adapter-synthesized errors.
    #[serde(flatten)]
    pub sdk_meta: Option<Box<SdkErrorMeta>>,
    /// Why the call was refused and the store's load; present only for
    /// `busy/admission`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy: Option<Box<Busy>>,
    /// Bounded caller correction data, absent on unrelated errors.
    #[serde(flatten)]
    pub correction: Option<Box<Correction>>,
}

/// Bounded corrective fields for invalid tool arguments and feedback references.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, JsonSchema)]
pub struct Correction {
    /// Original unknown key, bounded to 64 UTF-8 bytes including ellipsis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument: Option<String>,
    /// Complete sorted top-level schema property names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted: Option<Vec<String>>,
    /// Offending feedback occurrences, preserving request order and duplicates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs_not_in_response: Option<Vec<String>>,
    /// Number of omitted offending occurrences; absent at zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs_omitted: Option<u64>,
    /// Observed canonical write boundary on `stale_write_boundary` conflicts (content-free).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_write_boundary: Option<u64>,
}

/// Why an admission was refused (`busy.reason`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BusyReason {
    /// The waiting line was full on arrival (`queue_limit`).
    QueueFull,
    /// No permit came before the call's wait deadline.
    Deadline,
    /// The engine refused the work as overloaded (SDK `Overloaded`).
    EngineOverloaded,
}

impl BusyReason {
    /// The wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::QueueFull => "queue_full",
            Self::Deadline => "deadline",
            Self::EngineOverloaded => "engine_overloaded",
        }
    }
}

/// The `busy` sub-object of a `busy/admission` error. It carries no advised
/// wait: agents re-issue a call in a later turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Busy {
    pub reason: BusyReason,
    /// Permits held: running calls, including abandoned ones.
    pub in_flight: usize,
    /// Calls waiting for a permit.
    pub queued: usize,
    /// Calls past their deadline whose engine work still holds a permit.
    pub abandoned: usize,
    /// Every permit is held by abandoned work.
    pub stuck: bool,
}

impl ToolError {
    fn new(class: ErrorClass, code: &'static str, message: String, remedy: &'static str) -> Self {
        Self {
            class,
            code,
            message,
            remedy,
            candidates: None,
            sdk_meta: None,
            busy: None,
            correction: None,
        }
    }

    fn with_sdk_meta(mut self, error: &SdkError) -> Self {
        let validation = match error {
            SdkError::Engine(EngineError::WriteValidation { field, reason }) => {
                Some(WriteValidationDetail { field: *field, reason })
            }
            _ => None,
        };
        self.sdk_meta = Some(Box::new(SdkErrorMeta {
            detail: Some(error.kind().name()),
            category: Some(error.category().as_str()),
            is_retryable: Some(error.is_retryable()),
            validation,
        }));
        self
    }

    pub(crate) fn bad_argument(message: impl Into<String>) -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "bad_argument",
            message.into(),
            "fix the argument and retry; see the tool's input schema",
        )
    }

    pub(crate) fn unknown_argument(key: &str, accepted: &[String], remedy: &'static str) -> Self {
        let argument = if key.len() <= 64 {
            key.to_string()
        } else {
            let mut end = 61;
            while !key.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}…", &key[..end])
        };
        let mut error = Self::new(
            ErrorClass::InvalidRequest,
            "unknown_argument",
            "unknown tool argument".into(),
            remedy,
        );
        error.correction = Some(Box::new(Correction {
            argument: Some(argument),
            accepted: Some(accepted.to_vec()),
            ..Correction::default()
        }));
        error
    }

    pub(crate) fn foreign_references<'a>(references: impl Iterator<Item = &'a str>) -> Self {
        let mut included = Vec::new();
        let mut omitted = 0_u64;
        for reference in references {
            if reference.len() <= 128 && included.len() < 50 {
                included.push(reference.to_string());
            } else if let Some(count) = omitted.checked_add(1) {
                omitted = count;
            } else {
                return Self::internal();
            }
        }
        let mut error = Self::new(
            ErrorClass::InvalidRequest,
            "refs_not_in_response",
            "used and unused may only name references from that response".into(),
            "pass only refs from the named response in used and unused",
        );
        error.correction = Some(Box::new(Correction {
            refs_not_in_response: Some(included),
            refs_omitted: (omitted != 0).then_some(omitted),
            ..Correction::default()
        }));
        error
    }

    pub(crate) fn no_store() -> Self {
        Self::bad_argument(
            "no store named: pass `store`, call use_store, or configure default_store",
        )
    }

    pub(crate) fn bad_store_name(store: &str) -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "bad_store_name",
            format!(
                "{} is not a store name; names match ^[A-Za-z0-9][A-Za-z0-9._-]{{0,63}}$ and are never paths",
                quoted_name(store)
            ),
            "call list_stores and use one of the listed names",
        )
    }

    pub(crate) fn unknown_store(store: &str, candidates: Vec<String>) -> Self {
        let mut error = Self::new(
            ErrorClass::InvalidRequest,
            "unknown_store",
            format!("store {store:?} is not addressable"),
            "call list_stores and use one of the listed names",
        );
        error.candidates = Some(candidates);
        error
    }

    pub(crate) fn unsupported_ref() -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "unsupported_ref",
            "only l: (logical id) references are accepted in this release".to_string(),
            "pass the l: reference of a search hit or fetch result",
        )
    }

    pub(crate) fn malformed_ref() -> Self {
        Self::bad_argument("reference is malformed; expected l:<logical id>")
    }

    pub(crate) fn stale_handle(what: &str) -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "stale_handle",
            format!("this {what} is unknown, expired, from another store, or from an earlier open"),
            "re-run the search",
        )
    }

    pub(crate) fn wrong_store(store: &str) -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "wrong_store",
            format!("the response was issued by another store, not {store:?}"),
            "send feedback to the store that answered the search",
        )
    }

    pub(crate) fn not_found() -> Self {
        Self::new(
            ErrorClass::NotFound,
            "not_found",
            "no record is visible for this reference under the requested view".to_string(),
            "check the reference, as_of, include_superseded and include_inactive",
        )
    }

    pub(crate) fn writes_disabled(store: Option<&str>) -> Self {
        let message = match store {
            Some(store) => format!("store {store:?} is read-only (allow_writes is false)"),
            None => "writes are disabled on this server (allow_writes is false)".to_string(),
        };
        Self::new(
            ErrorClass::InvalidRequest,
            "writes_disabled",
            message,
            "enable per-store allow_writes with a bound writable scope in the server configuration",
        )
    }

    pub(crate) fn kind_not_allowed() -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "kind_not_allowed",
            "this kind or collection is not permitted by the store's write allowlist".to_string(),
            "use an allowed kind or collection configured for this store",
        )
    }

    pub(crate) fn forbidden_operation() -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "forbidden_operation",
            "this operation or flag is forbidden on the MCP surface".to_string(),
            "use only strict governed MCP operations listed by tools/list",
        )
    }

    pub(crate) fn scope_violation() -> Self {
        Self::new(
            ErrorClass::InvalidRequest,
            "scope_violation",
            "the active scope policy denies this operation".to_string(),
            "remove spoofed scope fields and ensure the store's bound scope policy permits this operation",
        )
    }

    pub(crate) fn stale_write_boundary(observed: Option<u64>) -> Self {
        let mut error = Self::new(
            ErrorClass::Conflict,
            "stale_write_boundary",
            "expected_write_boundary does not match the store's current write boundary".to_string(),
            "re-read the store state and retry with the observed_write_boundary",
        );
        if observed.is_some() {
            error.correction = Some(Box::new(Correction {
                observed_write_boundary: observed,
                ..Correction::default()
            }));
        }
        error
    }

    pub(crate) fn operation_id_conflict() -> Self {
        Self::new(
            ErrorClass::Conflict,
            "operation_id_conflict",
            "operation_id was already committed or refused with a different request payload"
                .to_string(),
            "use a fresh operation_id for a distinct request, or replay the exact original payload",
        )
    }

    pub(crate) fn state_drift() -> Self {
        Self::new(
            ErrorClass::Conflict,
            "state_drift",
            "the store state changed since the frozen context was created".to_string(),
            "re-run search with freeze: true to obtain a fresh frozen_context",
        )
    }

    pub(crate) fn lifecycle_conflict() -> Self {
        Self::new(
            ErrorClass::Conflict,
            "lifecycle_conflict",
            "the target record's current revision or lifecycle state conflicts with this transition"
                .to_string(),
            "re-read the current revision and retry the lifecycle transition",
        )
    }

    pub(crate) fn staged_not_embedded() -> Self {
        Self::new(
            ErrorClass::Conflict,
            "lifecycle_conflict",
            "staged vector-enrolled chunks are not yet embedded; cutover refused because require_embedded is true"
                .to_string(),
            "drain pending embeddings so all staged chunks finish embedding before activating, or set require_embedded: false to allow async post-cutover catch-up",
        )
    }

    pub(crate) fn evidence_incomplete() -> Self {
        Self::new(
            ErrorClass::Unavailable,
            "unavailable",
            "exact source provenance is incomplete for this evidence reference".to_string(),
            "inspect the record directly or re-ingest with complete provenance",
        )
    }

    pub(crate) fn not_ready(store: &str, phase: &'static str) -> Self {
        Self::new(
            ErrorClass::NotReady,
            phase,
            format!("store {store:?} is not ready: {phase}"),
            "retry shortly; the call waited until its deadline",
        )
    }

    pub(crate) fn embedder_not_ready() -> Self {
        Self::new(
            ErrorClass::NotReady,
            "embedder_not_ready",
            "the requested search needs an embedder this store does not have".to_string(),
            "use mode \"text\", or have the operator enable the default embedder",
        )
    }

    pub(crate) fn vector_disabled() -> Self {
        Self::new(
            ErrorClass::NotReady,
            "vector_disabled",
            "the dense side of this store is disabled: its embedder failed the open-time \
             vector-equivalence check"
                .to_string(),
            "use mode \"text\", or ask the operator to check the store's embedder",
        )
    }

    pub(crate) fn missing_file(store: &str) -> Self {
        Self::new(
            ErrorClass::Unavailable,
            "missing_file",
            format!(
                "store {store:?}: its database file does not exist and creation is not allowed"
            ),
            "ask the operator to create the file or set create: true for this store",
        )
    }

    pub(crate) fn deadline(store: Option<&str>) -> Self {
        let message = match store {
            Some(store) => {
                format!("the call to store {store:?} did not finish within its deadline")
            }
            None => "the call did not finish within its deadline".to_string(),
        };
        Self::new(
            ErrorClass::Timeout,
            "deadline",
            message,
            "narrow the request (lower limit, max_depth or refs) or retry later",
        )
    }

    /// Another store is open with calls in flight, or mid-open, so `store`
    /// cannot open (one open store at a time, MR-005.7).
    pub(crate) fn store_switch(store: &str) -> Self {
        Self::new(
            ErrorClass::Busy,
            "store_switch",
            format!("store {store:?} cannot open while another store is in use"),
            "use the open store, or retry in a later turn",
        )
    }

    /// The client cancelled the call. rmcp discards the response of a
    /// cancelled request, so no client sees this result.
    pub(crate) fn cancelled() -> Self {
        Self::new(
            ErrorClass::Timeout,
            "cancelled",
            "the client cancelled this call".to_string(),
            "none; the call was cancelled by the client",
        )
    }

    pub(crate) fn admission(store: &str, busy: Busy) -> Self {
        let message = match busy.reason {
            BusyReason::QueueFull => {
                format!("store {store:?} has as many calls waiting as its queue_limit allows")
            }
            BusyReason::Deadline => {
                format!("store {store:?} could not start this call before its deadline")
            }
            BusyReason::EngineOverloaded => {
                format!("store {store:?}: the engine is overloaded")
            }
        };
        let mut error = Self::new(
            ErrorClass::Busy,
            "admission",
            message,
            "retry in a later turn, or issue fewer calls at once",
        );
        error.busy = Some(Box::new(busy));
        error
    }

    pub(crate) fn internal() -> Self {
        Self::new(
            ErrorClass::Internal,
            "internal",
            "internal error".to_string(),
            "retry; if it persists, report it with the server's stderr log",
        )
    }

    pub(crate) fn panic() -> Self {
        Self::new(
            ErrorClass::Internal,
            "panic",
            "the engine call panicked".to_string(),
            "retry; if it persists, report it with the server's stderr log",
        )
    }

    /// Map an SDK failure from an open (`Engine::open` and the apply-on-open
    /// list) to the `unavailable` class (MR-003.3).
    pub(crate) fn from_open(store: &str, error: &SdkError) -> Self {
        let kind = error.kind();
        if kind == ErrorKind::DatabaseNotFound {
            return Self::missing_file(store).with_sdk_meta(error);
        }
        let (code, remedy) = match kind {
            ErrorKind::DatabaseLocked => (
                "database_locked",
                "another process holds this database; close it there or retry later",
            ),
            ErrorKind::Corruption => {
                ("corrupt", "the database file is damaged; ask the operator to run fathomdb doctor")
            }
            ErrorKind::Migration | ErrorKind::IncompatibleSchemaVersion => (
                "migration_refused",
                "the database schema cannot be opened by this build; ask the operator to run fathomdb migrate",
            ),
            _ => ("open_failed", "ask the operator to check the server's stderr log"),
        };
        Self::new(
            ErrorClass::Unavailable,
            code,
            format!("store {store:?} could not be opened: {code}"),
            remedy,
        )
        .with_sdk_meta(error)
    }

    /// Map an SDK failure from a read or governed actuation call.
    pub(crate) fn from_sdk(store: &str, error: &SdkError) -> Self {
        let kind = error.kind();
        let mapped = match kind {
            ErrorKind::InvalidArgument
            | ErrorKind::WriteValidation
            | ErrorKind::SchemaValidation
            | ErrorKind::InvalidFilter
            | ErrorKind::Page => Self::bad_argument(
                "the engine rejected the request arguments (empty query, bad filter, schema or bounds)",
            ),
            ErrorKind::OpStore => Self::bad_argument(
                "the operational collection is not registered or does not support this operation",
            ),
            ErrorKind::Provenance | ErrorKind::Dependency => Self::bad_argument(
                "the engine rejected the provenance or source-dependency metadata",
            ),
            ErrorKind::Actuation => actuation_error(error),
            ErrorKind::FrozenRead => frozen_read_error(error),
            ErrorKind::Evidence => evidence_error(error),
            ErrorKind::IllegalTransition | ErrorKind::NotLifecycleAddressable => {
                Self::lifecycle_conflict()
            }
            ErrorKind::EmbedderNotConfigured | ErrorKind::KindNotVectorIndexed => {
                Self::embedder_not_ready()
            }
            ErrorKind::VectorEquivalenceMismatch => Self::vector_disabled(),
            ErrorKind::GraphExpansion => graph_error(error),
            // The load fields are the bridge's to fill in.
            ErrorKind::Overloaded => Self::admission(
                store,
                Busy {
                    reason: BusyReason::EngineOverloaded,
                    in_flight: 0,
                    queued: 0,
                    abandoned: 0,
                    stuck: false,
                },
            ),
            ErrorKind::Closing => Self::not_ready(store, "draining"),
            ErrorKind::ScopeViolation => Self::scope_violation(),
            ErrorKind::ReadOnly => Self::writes_disabled(Some(store)),
            _ => Self::internal(),
        };
        mapped.with_sdk_meta(error)
    }

    fn render_fields(&self) -> String {
        let mut text = format!(
            "{}/{} message={} remedy={}",
            self.class_str(),
            self.code,
            serde_json::to_string(&self.message).expect("strings serialize"),
            serde_json::to_string(self.remedy).expect("strings serialize")
        );
        if let Some(candidates) = &self.candidates {
            text.push_str(&format!(
                " candidates={}",
                serde_json::to_string(candidates).expect("strings serialize")
            ));
        }
        if let Some(meta) = &self.sdk_meta {
            if let Some(detail) = meta.detail {
                text.push_str(&format!(
                    " detail={}",
                    serde_json::to_string(detail).expect("strings serialize")
                ));
            }
            if let Some(category) = meta.category {
                text.push_str(&format!(
                    " category={}",
                    serde_json::to_string(category).expect("strings serialize")
                ));
            }
            if let Some(is_retryable) = meta.is_retryable {
                text.push_str(&format!(" is_retryable={is_retryable}"));
            }
            if let Some(validation) = &meta.validation {
                text.push_str(&format!(
                    " validation={}",
                    serde_json::to_string(validation).expect("validation serializes")
                ));
            }
        }
        if let Some(busy) = &self.busy {
            text.push_str(&format!(
                " busy={}",
                serde_json::to_string(busy).expect("busy serializes")
            ));
        }
        if let Some(correction) = &self.correction {
            if let Some(argument) = &correction.argument {
                text.push_str(&format!(
                    " argument={}",
                    serde_json::to_string(argument).expect("key serializes")
                ));
            }
            if let Some(accepted) = &correction.accepted {
                text.push_str(&format!(
                    " accepted={}",
                    serde_json::to_string(accepted).expect("names serialize")
                ));
            }
            if let Some(references) = &correction.refs_not_in_response {
                text.push_str(&format!(
                    " refs_not_in_response={}",
                    serde_json::to_string(references).expect("refs serialize")
                ));
            }
            if let Some(omitted) = correction.refs_omitted {
                text.push_str(&format!(" refs_omitted={omitted}"));
            }
            if let Some(observed) = correction.observed_write_boundary {
                text.push_str(&format!(" observed_write_boundary={observed}"));
            }
        }
        text
    }

    pub(crate) fn render(&self) -> String {
        format!("error {}", self.render_fields())
    }

    pub(crate) fn render_item(&self, reference: &str) -> String {
        format!(
            "error {} {}",
            serde_json::to_string(reference).expect("strings serialize"),
            self.render_fields()
        )
    }

    pub(crate) fn class_str(&self) -> &'static str {
        match self.class {
            ErrorClass::InvalidRequest => "invalid_request",
            ErrorClass::NotFound => "not_found",
            ErrorClass::Conflict => "conflict",
            ErrorClass::NotReady => "not_ready",
            ErrorClass::Unavailable => "unavailable",
            ErrorClass::Timeout => "timeout",
            ErrorClass::Busy => "busy",
            ErrorClass::Internal => "internal",
        }
    }
}

fn actuation_error(error: &SdkError) -> ToolError {
    match error {
        SdkError::Engine(EngineError::Actuation(inner)) => match inner.reason {
            ActuationErrorReason::OperationIdConflict | ActuationErrorReason::OperationIdErased => {
                ToolError::operation_id_conflict()
            }
            _ => ToolError::bad_argument(
                "the engine rejected the actuation request fields or bounds",
            ),
        },
        _ => ToolError::bad_argument("the engine rejected the actuation request"),
    }
}

fn frozen_read_error(error: &SdkError) -> ToolError {
    match error {
        SdkError::Engine(EngineError::FrozenRead(inner)) => match inner.reason {
            FrozenReadErrorReason::StateDrifted => ToolError::state_drift(),
            _ => ToolError::bad_argument("the frozen read context is invalid or unavailable"),
        },
        _ => ToolError::bad_argument("the frozen read context is invalid or unavailable"),
    }
}

fn evidence_error(error: &SdkError) -> ToolError {
    match error {
        SdkError::Engine(EngineError::Evidence(inner)) => match inner.reason {
            EvidenceErrorReasonV1::EvidenceUnavailable => ToolError::not_found(),
            EvidenceErrorReasonV1::EvidenceIncomplete => ToolError::evidence_incomplete(),
            EvidenceErrorReasonV1::EvidenceCorrupt => ToolError::internal(),
            _ => ToolError::bad_argument("the evidence request is invalid"),
        },
        _ => ToolError::bad_argument("the evidence request is invalid"),
    }
}

fn graph_error(error: &SdkError) -> ToolError {
    let reason = match error {
        SdkError::Engine(fathomdb_sdk::EngineError::GraphExpansion(inner)) => Some(inner.reason),
        _ => None,
    };
    match reason {
        Some(GraphExpansionErrorReasonV1::GraphSeedUnavailable) => ToolError::not_found(),
        Some(GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded) => ToolError::new(
            ErrorClass::InvalidRequest,
            "bound_exceeded",
            format!(
                "the expansion exceeded its work bound ({} edges examined)",
                crate::tools::EXPAND_WORK_UNITS
            ),
            "reduce max_depth or choose a less-connected seed",
        ),
        Some(GraphExpansionErrorReasonV1::GraphProjectionUnavailable) => ToolError::new(
            ErrorClass::NotReady,
            "projection_unavailable",
            "the graph projection is not available".to_string(),
            "retry later",
        ),
        Some(GraphExpansionErrorReasonV1::GraphCorrupt) | None => ToolError::internal(),
        Some(_) => ToolError::bad_argument("the engine rejected the expansion bounds or kinds"),
    }
}

// Names that fail the grammar can contain anything the agent typed, so only
// a bounded, escaped prefix is echoed.
fn quoted_name(name: &str) -> String {
    let prefix: String = name.chars().take(64).collect();
    format!("{prefix:?}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fathomdb_sdk::EngineError;

    // No read path the adapter calls can produce these without an engine
    // change (the engine raises them from embed and operator verbs), so the
    // mapping is checked directly.
    #[test]
    fn embedder_errors_map_to_not_ready_embedder_not_ready() {
        for (error, detail) in [
            (EngineError::EmbedderNotConfigured, "EmbedderNotConfiguredError"),
            (EngineError::KindNotVectorIndexed, "KindNotVectorIndexedError"),
        ] {
            let mapped = ToolError::from_sdk("notes", &SdkError::Engine(error));
            assert_eq!(mapped.class, ErrorClass::NotReady);
            assert_eq!(mapped.code, "embedder_not_ready");
            assert_eq!(mapped.sdk_meta.as_deref().and_then(|m| m.detail), Some(detail));
        }
    }

    // `Overloaded` comes only from the engine's embed queue, which no read
    // path the adapter calls reports, so the mapping is checked directly.
    #[test]
    fn sdk_overloaded_maps_to_admission_engine_overloaded() {
        let mapped = ToolError::from_sdk("notes", &SdkError::Engine(EngineError::Overloaded));
        assert_eq!(mapped.class, ErrorClass::Busy);
        assert_eq!(mapped.code, "admission");
        assert_eq!(mapped.sdk_meta.as_deref().and_then(|m| m.detail), Some("OverloadedError"));
        let json = serde_json::to_value(&mapped).unwrap();
        assert_eq!(json["busy"]["reason"], "engine_overloaded", "{json}");
    }

    #[test]
    fn scope_violation_maps_to_invalid_request_scope_violation_without_echoing_detail() {
        let mapped = ToolError::from_sdk(
            "notes",
            &SdkError::Engine(EngineError::ScopeViolation {
                detail: "secret-id-should-not-leak".to_owned(),
            }),
        );
        assert_eq!(mapped.class, ErrorClass::InvalidRequest);
        assert_eq!(mapped.code, "scope_violation");
        assert_eq!(mapped.sdk_meta.as_deref().and_then(|m| m.detail), Some("ScopeViolationError"));
        assert!(!mapped.message.contains("secret-id-should-not-leak"));
    }

    #[test]
    fn readonly_error_maps_to_invalid_request_writes_disabled() {
        let mapped = ToolError::from_sdk("notes", &SdkError::Engine(EngineError::ReadOnly));
        assert_eq!(mapped.class, ErrorClass::InvalidRequest);
        assert_ne!(mapped.class, ErrorClass::Internal);
        assert_eq!(mapped.code, "writes_disabled");
        let meta = mapped.sdk_meta.as_deref().expect("sdk_meta");
        assert_eq!(meta.detail, Some("ReadOnlyError"));
        assert_eq!(meta.category, Some("caller"));
        assert_eq!(meta.is_retryable, Some(false));
        assert_eq!(meta.validation, None);
    }

    #[test]
    fn write_validation_and_sdk_categories_are_static_zero_echo_and_absent_on_adapter_errors() {
        use fathomdb_sdk::EngineOpenError;

        let with_field = ToolError::from_sdk(
            "notes",
            &SdkError::Engine(EngineError::WriteValidation {
                field: Some("properties"),
                reason: "invalid_property_key",
            }),
        );
        assert_eq!(with_field.class, ErrorClass::InvalidRequest);
        assert_eq!(with_field.code, "bad_argument");
        let meta = with_field.sdk_meta.as_deref().expect("sdk_meta");
        assert_eq!(meta.detail, Some("WriteValidationError"));
        assert_eq!(meta.category, Some("caller"));
        assert_eq!(meta.is_retryable, Some(false));
        assert_eq!(
            meta.validation,
            Some(WriteValidationDetail {
                field: Some("properties"),
                reason: "invalid_property_key",
            })
        );
        let rendered = with_field.render();
        assert!(rendered.contains(r#"category="caller""#), "{rendered}");
        assert!(rendered.contains("is_retryable=false"), "{rendered}");
        assert!(
            rendered
                .contains(r#"validation={"field":"properties","reason":"invalid_property_key"}"#),
            "{rendered}"
        );

        let without_field = ToolError::from_sdk(
            "notes",
            &SdkError::Engine(EngineError::WriteValidation {
                field: None,
                reason: "invalid_batch",
            }),
        );
        assert_eq!(
            without_field.sdk_meta.as_deref().and_then(|m| m.validation),
            Some(WriteValidationDetail { field: None, reason: "invalid_batch" })
        );
        let without_field_json = serde_json::to_value(&without_field).unwrap();
        assert!(without_field_json["validation"].get("field").is_none());
        assert_eq!(without_field_json["validation"]["reason"], "invalid_batch");

        let overloaded = ToolError::from_sdk("notes", &SdkError::Engine(EngineError::Overloaded));
        let ov_meta = overloaded.sdk_meta.as_deref().expect("sdk_meta");
        assert_eq!(ov_meta.category, Some("capacity"));
        assert_eq!(ov_meta.is_retryable, Some(true));
        assert_eq!(ov_meta.validation, None);

        let scope = ToolError::from_sdk(
            "notes",
            &SdkError::Engine(EngineError::ScopeViolation {
                detail: "secret-tenant-leak".to_owned(),
            }),
        );
        let sc_meta = scope.sdk_meta.as_deref().expect("sdk_meta");
        assert_eq!(sc_meta.category, Some("caller"));
        assert_eq!(sc_meta.is_retryable, Some(false));
        assert!(!scope.render().contains("secret-tenant-leak"));

        let locked = ToolError::from_open(
            "notes",
            &SdkError::Open(EngineOpenError::DatabaseLocked { holder_pid: Some(12345) }),
        );
        assert_eq!(locked.code, "database_locked");
        let lk_meta = locked.sdk_meta.as_deref().expect("sdk_meta");
        assert_eq!(lk_meta.category, Some("transient"));
        assert_eq!(lk_meta.is_retryable, Some(true));
        assert!(!locked.render().contains("12345"));

        let missing = ToolError::from_open(
            "notes",
            &SdkError::Open(EngineOpenError::DatabaseNotFound {
                path: std::path::PathBuf::from("/secret/path/nope.sqlite"),
            }),
        );
        assert_eq!(missing.code, "missing_file");
        let ms_meta = missing.sdk_meta.as_deref().expect("sdk_meta");
        assert_eq!(ms_meta.detail, Some("DatabaseNotFoundError"));
        assert_eq!(ms_meta.category, Some("caller"));
        assert_eq!(ms_meta.is_retryable, Some(false));
        assert!(!missing.render().contains("/secret/path"));

        // Adapter-synthesized errors keep `category`, `is_retryable`, `validation` absent
        // so `fixtures/hints_off_baseline.jsonl` line 8 stays byte-identical.
        for adapter_err in [ToolError::not_found(), ToolError::unsupported_ref()] {
            assert_eq!(adapter_err.sdk_meta, None);
            let json = serde_json::to_value(&adapter_err).unwrap();
            assert!(json.get("detail").is_none());
            assert!(json.get("category").is_none());
            assert!(json.get("is_retryable").is_none());
            assert!(json.get("validation").is_none());
        }
    }
}
