use super::*;
use serde::{Deserialize, Serialize};

/// Exact selector whose committed cut is frozen on queue acceptance.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhysicalErasureSelector {
    /// All retained canonical roots belonging to this governed source.
    SourceAllAtCut { source_id: String },
    /// All retained versions of a deleted logical node and its touching edges.
    DeletedLogicalAllAtCut { logical_id: String },
}
impl std::fmt::Debug for PhysicalErasureSelector {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhysicalErasureSelector(<redacted>)")
    }
}
/// Logical effect of this request, independently of preexisting visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErasureLogicalState {
    /// This request has not committed logical removal.
    UnchangedByThisRequest,
    /// Atomic native deletion committed; physical work may remain.
    Removed,
}
/// Durable progress of one keyed request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErasurePhase {
    /// Immutable intent exists, with existing read eligibility unchanged.
    Queued,
    /// Native deletion committed and its executing root remains owed.
    Executing,
    /// Registered-copy sanitation has committed at least one continuation unit.
    Sanitizing,
    /// Identity-free debt remains until actual WAL truncation and final commit.
    Finalizing,
    /// All required registered-copy, original-sink and WAL obligations completed.
    Complete,
    /// Queued intent was withdrawn without logical removal or physical success.
    WithdrawnBeforeRemoval,
}
/// Inspectable expected blocker, never a success or deadline estimate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErasureBlocker {
    /// Unrelated growth exceeded the revalidated resource envelope.
    ResourceEnvelopeChanged,
    /// At least one recorded original sink is not authenticated and available.
    OriginalSinkUnavailable,
    /// Actual WAL truncation remains blocked.
    WalCheckpoint,
    /// Existing owned readers prevented cooperative drain.
    OwnedReaders,
}
/// Identity-free status under the Engine's existing access authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureStatus {
    /// Durable physical progress, independent of the orthogonal blocker.
    pub phase: ErasurePhase,
    /// Whether this request committed canonical/projection removal.
    pub logical_state: ErasureLogicalState,
    /// Known impediment, with no estimated completion time.
    pub blocker: Option<ErasureBlocker>,
    /// Current ownership/fence availability represented by this observation.
    pub service_state: ErasureServiceState,
    /// Safe count of the accepted exact root/dependency cursor scope.
    pub target_count: u64,
}
/// Queue acceptance never means removal; heavy admission requires a handle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum QueueResult {
    /// Durable acceptance with an opaque store-bound ticket and no new removal.
    Accepted {
        /// Opaque reference requiring the Engine's existing access authority.
        ticket: String,
        /// Acceptance leaves this request's logical state unchanged.
        logical_state: ErasureLogicalState,
    },
    /// Exact bounded admission cannot be established on the ordinary path.
    NeedsMaintenanceAdmission,
}
/// Withdrawal cannot cancel activated physical obligations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WithdrawResult {
    /// Queued intent was withdrawn without logical removal or physical success.
    WithdrawnBeforeRemoval,
    /// Activation won; no executing work, receipt or fence was cleared.
    AlreadyActivated,
    /// No request exists for this well-formed store-bound ticket.
    Unknown,
}
/// Actual physical completion or retained, inspectable unfinished work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CleanupResult {
    /// Actual physical completion, scoped to this immutable request.
    Complete {
        /// Identity-free terminal outcome.
        receipt: ErasureStatus,
    },
    /// Work or an admission blocker remains; no physical success is claimed.
    Incomplete {
        /// Durable effects and current blocker/fence state.
        status: ErasureStatus,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    pub(crate) cursors: Vec<i64>,
    sources: Vec<String>,
    identities: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    version: u32,
    metadata_budget: u64,
    pub(crate) ticket: String,
    key: String,
    pub(crate) selector: Option<PhysicalErasureSelector>,
    cut: u64,
    scope: Scope,
    pub(crate) originals: Vec<String>,
    pub(crate) status: ErasureStatus,
}

fn error(reason: MaintenanceError) -> EngineError {
    EngineError::Maintenance(reason)
}
fn valid_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate_key(key: &str) -> Result<(), EngineError> {
    if valid_hex(key, 32) {
        Ok(())
    } else {
        Err(error(MaintenanceError::InvalidKey))
    }
}
fn validate_ticket(ticket: &str) -> Result<(), EngineError> {
    if ticket.len() == 65
        && ticket.as_bytes()[32] == b':'
        && valid_hex(&ticket[..32], 32)
        && valid_hex(&ticket[33..], 32)
    {
        Ok(())
    } else {
        Err(error(MaintenanceError::InvalidTicket))
    }
}
fn validate_selector(selector: &PhysicalErasureSelector) -> Result<(), EngineError> {
    match selector {
        PhysicalErasureSelector::SourceAllAtCut { source_id } => {
            SourceId::new(source_id)?;
        }
        PhysicalErasureSelector::DeletedLogicalAllAtCut { logical_id } => {
            if logical_id.is_empty() || logical_id.contains(':') || logical_id.len() > 1024 {
                return Err(EngineError::write_validation(
                    Some("selector"),
                    "invalid_erasure_selector",
                ));
            }
        }
    }
    Ok(())
}
fn hash(domain: &str, scope: &str, value: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"fathomdb.queued-scope.v1\0");
    digest.update(domain.as_bytes());
    digest.update([0]);
    digest.update((scope.len() as u64).to_le_bytes());
    digest.update(scope.as_bytes());
    digest.update([0]);
    digest.update(value.as_bytes());
    identity::hex_encode(&digest.finalize())
}
pub(crate) fn load_with_scope(
    c: &Connection,
    ticket: &str,
) -> Result<Option<(String, Request)>, EngineError> {
    let raw: Option<(String, String, String, String, String)> = c
        .query_row(
            "SELECT ticket,idempotency_key,phase,payload,scope FROM _fathomdb_erasure_requests WHERE ticket=?1",
            [ticket],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|_| EngineError::Storage)?;
    raw.map(|(ticket, key, phase, raw, scope)| Ok((scope, decode_row(c, ticket, key, phase, raw)?)))
        .transpose()
}

pub(crate) fn load(c: &Connection, ticket: &str) -> Result<Option<Request>, EngineError> {
    load_with_scope(c, ticket).map(|entry| entry.map(|(_, request)| request))
}

fn decode(raw: &str) -> Result<Request, EngineError> {
    let r: Request = serde_json::from_str(raw).map_err(|_| EngineError::Storage)?;
    let queued = r.status.phase == ErasurePhase::Queued;
    let terminal =
        matches!(r.status.phase, ErasurePhase::Complete | ErasurePhase::WithdrawnBeforeRemoval);
    let identity_free = terminal || r.status.phase == ErasurePhase::Finalizing;
    if (identity_free
        && (r.selector.is_some()
            || r.scope != Scope::default()
            || r.cut != 0
            || !r.originals.is_empty()))
        || (!identity_free
            && r.selector.as_ref().is_none_or(|selector| validate_selector(selector).is_err()))
        || (!identity_free && r.status.target_count != r.scope.cursors.len() as u64)
        || r.status.target_count > physical_erasure::MAX_TARGET_CURSORS as u64
        || (matches!(r.status.phase, ErasurePhase::Queued | ErasurePhase::WithdrawnBeforeRemoval)
            != (r.status.logical_state == ErasureLogicalState::UnchangedByThisRequest))
    {
        return Err(EngineError::Storage);
    }

    if r.version != 1
        || validate_ticket(&r.ticket).is_err()
        || validate_key(&r.key).is_err()
        || (queued
            && (r.selector.is_none()
                || r.status.logical_state != ErasureLogicalState::UnchangedByThisRequest))
        || (terminal
            && (r.selector.is_some()
                || r.scope != Scope::default()
                || r.cut != 0
                || !r.originals.is_empty()))
        || r.scope.cursors.len() > physical_erasure::MAX_TARGET_CURSORS
        || !r.scope.cursors.windows(2).all(|v| v[0] < v[1])
        || r.scope
            .sources
            .iter()
            .chain(&r.scope.identities)
            .chain(&r.originals)
            .any(|v| !valid_hex(v, 64))
        || r.scope.cursors.iter().any(|v| *v <= 0)
    {
        return Err(EngineError::Storage);
    }
    Ok(r)
}
const METADATA_LIMIT: u64 = 8 << 20;
// Against the normalized admission status, phase growth is at most 18 bytes,
// a quoted blocker replacing null adds at most 23, and a <=8MiB allocation
// replacing zero adds six decimal digits: 47 < 256. Logical/service lexemes
// cannot grow beyond the baseline. Target count is immutable (<=16384); cut
// is immutable then cleared, so even its full u64 width cannot grow. Inputs,
// scope and originals grow only through explicit checked reallocation.
const PENDING_RESERVE: u64 = 256;
// Terminal fields are immutable and encoded at their actual final values;
// only the allocation placeholder can grow, by at most six digits: 6 < 64.
const TERMINAL_RESERVE: u64 = 64;

fn allocated_size(request: &Request, terminal: bool) -> Result<u64, EngineError> {
    let mut baseline = request.clone();
    baseline.metadata_budget = 0;
    if !terminal {
        baseline.status.phase = ErasurePhase::Queued;
        baseline.status.logical_state = ErasureLogicalState::UnchangedByThisRequest;
        baseline.status.blocker = None;
        baseline.status.service_state = ErasureServiceState::NormalWithQueuedRestrictions;
    }
    let bytes =
        u64::try_from(serde_json::to_vec(&baseline).map_err(|_| EngineError::Storage)?.len())
            .map_err(|_| EngineError::Storage)?;
    bytes
        .checked_add(if terminal { TERMINAL_RESERVE } else { PENDING_RESERVE })
        .ok_or(EngineError::Storage)
}

fn validate_sizes(c: &Connection) -> Result<(), EngineError> {
    let (invalid,bytes,allocated,count):(bool,u64,u64,u64)=c.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_erasure_requests WHERE json_type(payload,'$.metadata_budget') IS NOT 'integer' OR json_extract(payload,'$.metadata_budget')<length(CAST(payload AS BLOB)) OR json_extract(payload,'$.metadata_budget')>8388608),COALESCE(SUM(length(CAST(payload AS BLOB))),0),COALESCE(SUM(json_extract(payload,'$.metadata_budget')),0),COUNT(*) FROM _fathomdb_erasure_requests",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(|_|EngineError::Storage)?;
    if invalid || bytes > METADATA_LIMIT || allocated > METADATA_LIMIT || count > 4096 {
        return Err(EngineError::Storage);
    }
    Ok(())
}

pub(crate) fn store_in_scope(
    c: &Connection,
    scope: &str,
    request: &Request,
) -> Result<(), EngineError> {
    validate_sizes(c)?;
    let previous = load_with_scope(c, &request.ticket)?;
    if let Some((existing_scope, _)) = &previous {
        if existing_scope != scope {
            return Err(EngineError::Storage);
        }
    }
    let previous = previous.map(|(_, req)| req);
    let mut candidate = request.clone();
    let terminal = matches!(
        candidate.status.phase,
        ErasurePhase::Complete | ErasurePhase::WithdrawnBeforeRemoval
    );
    let identity_free = terminal || candidate.status.phase == ErasurePhase::Finalizing;
    let expanding = previous
        .as_ref()
        .is_none_or(|old| candidate.originals.iter().any(|sink| !old.originals.contains(sink)));
    candidate.metadata_budget = if terminal {
        allocated_size(&candidate, true)?
    } else if expanding || identity_free {
        allocated_size(&candidate, false)?
    } else {
        previous.as_ref().ok_or(EngineError::Storage)?.metadata_budget
    };
    if identity_free
        && previous.as_ref().is_some_and(|old| candidate.metadata_budget > old.metadata_budget)
    {
        return Err(EngineError::Storage);
    }
    if expanding && !identity_free {
        let occupied:u64=c.query_row("SELECT COALESCE(SUM(json_extract(payload,'$.metadata_budget')),0) FROM _fathomdb_erasure_requests WHERE ticket!=?1",[&candidate.ticket],|r|r.get(0)).map_err(|_|EngineError::Storage)?;
        if occupied
            .checked_add(candidate.metadata_budget)
            .is_none_or(|bytes| bytes > METADATA_LIMIT)
        {
            return Err(error(MaintenanceError::Capacity));
        }
    }
    let raw = serde_json::to_string(&candidate).map_err(|_| EngineError::Storage)?;
    if u64::try_from(raw.len()).map_err(|_| EngineError::Storage)? > candidate.metadata_budget {
        return Err(EngineError::Storage);
    }
    c.execute(
        "INSERT INTO _fathomdb_erasure_requests(ticket,idempotency_key,payload,scope) VALUES(?1,?2,?3,?4) ON CONFLICT(ticket) DO UPDATE SET payload=excluded.payload",
        params![candidate.ticket, candidate.key, raw, scope],
    )
    .map_err(|_| EngineError::Storage)?;
    Ok(())
}

pub(crate) fn store(c: &Connection, request: &Request) -> Result<(), EngineError> {
    let scope = load_with_scope(c, &request.ticket)?.map(|(scope, _)| scope).unwrap_or_default();
    store_in_scope(c, &scope, request)
}

fn decode_row(
    c: &Connection,
    ticket: String,
    key: String,
    phase: String,
    raw: String,
) -> Result<Request, EngineError> {
    let allocated:Option<u64>=c.query_row("SELECT CASE WHEN json_type(payload,'$.metadata_budget')='integer' THEN json_extract(payload,'$.metadata_budget') ELSE NULL END FROM _fathomdb_erasure_requests WHERE ticket=?1",[&ticket],|r|r.get(0)).map_err(|_|EngineError::Storage)?;
    let allocated = allocated.ok_or(EngineError::Storage)?;
    if allocated > METADATA_LIMIT
        || u64::try_from(raw.len()).map_err(|_| EngineError::Storage)? > allocated
    {
        return Err(EngineError::Storage);
    }
    let request = decode(&raw)?;
    let terminal = matches!(
        request.status.phase,
        ErasurePhase::Complete | ErasurePhase::WithdrawnBeforeRemoval
    );
    let minimum = allocated_size(&request, terminal)?;
    if request.metadata_budget != allocated || allocated < minimum {
        return Err(EngineError::Storage);
    }
    let nonce: String = c
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_erasure_store'",
            [],
            |r| r.get(0),
        )
        .map_err(|_| EngineError::Storage)?;
    let expected = serde_json::to_value(request.status.phase).map_err(|_| EngineError::Storage)?;
    if ticket != request.ticket
        || key != request.key
        || expected.as_str() != Some(phase.as_str())
        || request.ticket.split_once(':').map(|v| v.0) != Some(nonce.as_str())
    {
        return Err(EngineError::Storage);
    }
    Ok(request)
}
fn requests(c: &Connection) -> Result<Vec<Request>, EngineError> {
    let mut statement=c.prepare("SELECT ticket,idempotency_key,phase,payload FROM _fathomdb_erasure_requests ORDER BY ticket").map_err(|_|EngineError::Storage)?;
    let rows = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| EngineError::Storage)?;
    rows.map(|row| {
        let (ticket, key, phase, raw) = row.map_err(|_| EngineError::Storage)?;
        decode_row(c, ticket, key, phase, raw)
    })
    .collect()
}

pub(crate) fn validate(c: &Connection) -> Result<(), EngineError> {
    validate_sizes(c)?;
    let rows = requests(c)?;
    if rows.len() > 4096
        || rows.iter().filter(|r| r.status.phase == ErasurePhase::Queued).count() > 16
    {
        return Err(EngineError::Storage);
    }
    validate_active(c)
}
pub(crate) fn validate_active(c: &Connection) -> Result<(), EngineError> {
    let mut statement = c
        .prepare_cached(
            "SELECT ticket,idempotency_key,phase,payload FROM _fathomdb_erasure_requests WHERE phase IN ('executing','sanitizing','finalizing')",
        )
        .map_err(|_| EngineError::Storage)?;
    let rows = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| EngineError::Storage)?;
    let mut active = Vec::new();
    for row in rows {
        let (ticket, key, phase, raw) = row.map_err(|_| EngineError::Storage)?;
        active.push(decode_row(c, ticket, key, phase, raw)?);
    }
    if active.len() > 1 {
        return Err(EngineError::Storage);
    }
    let root = physical_erasure::root(c)?;
    match (root.as_ref().and_then(|r| r.ticket.as_deref()), active.first()) {
        (Some(ticket), Some(request)) if request.ticket == ticket => {
            if physical_erasure::redacted_ids(c)?.is_some()
                != (request.status.phase == ErasurePhase::Finalizing)
            {
                return Err(EngineError::Storage);
            }
        }
        (None, None) => {}
        _ => return Err(EngineError::Storage),
    }
    if root.is_some()
        && crate::erasure_maintenance::read_policy(c)? == PhysicalErasurePolicy::ExplicitMaintenance
        && root.as_ref().and_then(|r| r.ticket.as_ref()).is_none()
    {
        return Err(EngineError::Storage);
    }
    Ok(())
}

fn queued(c: &Connection) -> Result<Vec<Request>, EngineError> {
    let mut statement=c.prepare("SELECT ticket,idempotency_key,phase,payload FROM _fathomdb_erasure_requests WHERE phase='queued' ORDER BY ticket").map_err(|_|EngineError::Storage)?;
    let rows = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| EngineError::Storage)?;
    rows.map(|row| {
        let (ticket, key, phase, raw) = row.map_err(|_| EngineError::Storage)?;
        decode_row(c, ticket, key, phase, raw)
    })
    .collect()
}

fn queued_for_scope(c: &Connection, scope: &str) -> Result<Vec<Request>, EngineError> {
    let mut statement = c
        .prepare_cached(
            "SELECT ticket,idempotency_key,phase,payload \
             FROM _fathomdb_erasure_requests \
             WHERE scope=?1 AND phase='queued' ORDER BY ticket",
        )
        .map_err(|_| EngineError::Storage)?;
    let rows = statement
        .query_map([scope], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| EngineError::Storage)?;
    rows.map(|row| {
        let (ticket, key, phase, raw) = row.map_err(|_| EngineError::Storage)?;
        decode_row(c, ticket, key, phase, raw)
    })
    .collect()
}

fn by_key(
    c: &Connection,
    scope: &str,
    key: &str,
    selector: &PhysicalErasureSelector,
) -> Result<Option<QueueResult>, EngineError> {
    let ticket: Option<String> = c
        .query_row(
            "SELECT ticket FROM _fathomdb_erasure_requests WHERE scope=?1 AND idempotency_key=?2",
            params![scope, key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| EngineError::Storage)?;
    let Some(ticket) = ticket else { return Ok(None) };
    let r = load(c, &ticket)?.ok_or(EngineError::Storage)?;
    if matches!(
        r.status.phase,
        ErasurePhase::Complete | ErasurePhase::WithdrawnBeforeRemoval | ErasurePhase::Finalizing
    ) {
        return Err(error(MaintenanceError::KeyRetired));
    }
    if r.selector.as_ref() != Some(selector) {
        return Err(error(MaintenanceError::IdempotencyConflict));
    }
    Ok(Some(QueueResult::Accepted { ticket, logical_state: r.status.logical_state }))
}

/// Production SQL collecting touching edge cursors for `PhysicalErasureSelector::DeletedLogicalAllAtCut`.
pub const ERASURE_QUEUE_DELETED_LOGICAL_EDGES_SQL: &str =
    "SELECT write_cursor FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx \
      WHERE scope=?1 AND from_id=?2 AND superseded_at IS NULL \
     UNION ALL \
     SELECT write_cursor FROM canonical_edges INDEXED BY canonical_edges_scope_from_sup_kind_idx \
      WHERE scope=?1 AND from_id=?2 AND superseded_at IS NOT NULL \
     UNION ALL \
     SELECT write_cursor FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx \
      WHERE scope=?1 AND to_id=?2 AND from_id!=?2 AND superseded_at IS NULL \
     UNION ALL \
     SELECT write_cursor FROM canonical_edges INDEXED BY canonical_edges_scope_to_sup_kind_idx \
      WHERE scope=?1 AND to_id=?2 AND from_id!=?2 AND superseded_at IS NOT NULL";

#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn preview_deleted_logical_cursors_for_test(
    c: &Connection,
    scope_name: &str,
    logical_id: &str,
) -> Result<Vec<i64>, EngineError> {
    let scope = preview(
        c,
        scope_name,
        &PhysicalErasureSelector::DeletedLogicalAllAtCut { logical_id: logical_id.to_string() },
    )?;
    Ok(scope.cursors)
}

pub(crate) fn preview(
    c: &Connection,
    scope_name: &str,
    selector: &PhysicalErasureSelector,
) -> Result<Scope, EngineError> {
    let (argument, node_sql, edge_sql) = match selector {
        PhysicalErasureSelector::SourceAllAtCut { source_id } => (
            source_id.as_str(),
            "SELECT write_cursor FROM canonical_nodes WHERE scope=?1 AND source_id=?2",
            "SELECT write_cursor FROM canonical_edges WHERE scope=?1 AND source_id=?2",
        ),
        PhysicalErasureSelector::DeletedLogicalAllAtCut { logical_id } => {
            let state: Option<String> = c
                .query_row(
                    "SELECT state FROM canonical_nodes WHERE scope=?1 AND logical_id=?2 AND superseded_at IS NULL",
                    params![scope_name, logical_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| EngineError::Storage)?;
            if let Some(raw) = state {
                if raw != "deleted" {
                    let from_state =
                        LifecycleState::from_str_opt(&raw).ok_or(EngineError::Storage)?;
                    return Err(EngineError::IllegalTransition {
                        from_state,
                        to_state: LifecycleState::Purged,
                        legal: from_state.legal_next_states(),
                    });
                }
            }
            (
                logical_id.as_str(),
                "SELECT write_cursor FROM canonical_nodes WHERE scope=?1 AND logical_id=?2",
                ERASURE_QUEUE_DELETED_LOGICAL_EDGES_SQL,
            )
        }
    };
    let mut scope = Scope::default();
    let mut node_cursors = Vec::new();
    for (is_node, sql) in [(true, node_sql), (false, edge_sql)] {
        let mut statement = c.prepare(sql).map_err(|_| EngineError::Storage)?;
        let rows = statement
            .query_map(params![scope_name, argument], |r| r.get::<_, i64>(0))
            .map_err(|_| EngineError::Storage)?;
        for cursor in rows {
            let cursor = cursor.map_err(|_| EngineError::Storage)?;
            scope.cursors.push(cursor);
            if is_node {
                node_cursors.push(cursor)
            }
        }
    }
    scope.cursors.sort_unstable();
    scope.cursors.dedup();
    if scope.cursors.len() > physical_erasure::MAX_TARGET_CURSORS {
        return Err(error(MaintenanceError::UnsupportedScope));
    }
    let revisions = node_cursors
        .iter()
        .map(|v| dependency_closure::source_revision_for_cursor(c, scope_name, *v))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    for (_, dependents) in
        dependency_closure::physical_dependents_for_sources(c, scope_name, &revisions)?
    {
        scope.cursors.extend(dependents.into_iter().map(|(_, cursor)| cursor));
    }
    scope.cursors.sort_unstable();
    scope.cursors.dedup();
    if scope.cursors.len() > physical_erasure::MAX_TARGET_CURSORS {
        return Err(error(MaintenanceError::UnsupportedScope));
    }
    let cursors = serde_json::to_string(&scope.cursors).map_err(|_| EngineError::Storage)?;
    for table in ["canonical_nodes", "canonical_edges"] {
        let mut statement=c.prepare(&format!("SELECT source_id,logical_id,body FROM {table} WHERE write_cursor IN (SELECT value FROM json_each(?1))")).map_err(|_|EngineError::Storage)?;
        let rows = statement
            .query_map([&cursors], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|_| EngineError::Storage)?;
        for row in rows {
            let (source, logical, body) = row.map_err(|_| EngineError::Storage)?;
            if let Some(source) = source {
                scope.sources.push(hash("source", scope_name, &source));
            }
            scope.identities.push(hash(
                "identity",
                scope_name,
                &derive_stable_id(logical.as_deref(), body.as_deref().unwrap_or("")).to_prefixed(),
            ));
        }
    }
    match selector {
        PhysicalErasureSelector::SourceAllAtCut { source_id } => {
            scope.sources.push(hash("source", scope_name, source_id))
        }
        PhysicalErasureSelector::DeletedLogicalAllAtCut { logical_id } => {
            scope.identities.push(hash("identity", scope_name, &format!("l:{logical_id}")))
        }
    }
    scope.sources.sort_unstable();
    scope.sources.dedup();
    scope.identities.sort_unstable();
    scope.identities.dedup();
    Ok(scope)
}
fn overlaps(a: &Scope, b: &Scope) -> bool {
    a.cursors.iter().any(|v| b.cursors.contains(v))
        || a.sources.iter().any(|v| b.sources.contains(v))
        || a.identities.iter().any(|v| b.identities.contains(v))
}
fn check_identity(
    scope: &Scope,
    row_scope: &str,
    source: Option<&str>,
    logical: Option<&str>,
    body: &str,
) -> Result<(), EngineError> {
    if source.is_some_and(|s| scope.sources.contains(&hash("source", row_scope, s)))
        || scope.identities.contains(&hash(
            "identity",
            row_scope,
            &derive_stable_id(logical, body).to_prefixed(),
        ))
    {
        return Err(error(MaintenanceError::QueuedScopeFenced));
    }
    Ok(())
}
pub(crate) fn guard_plain(
    c: &Connection,
    scope: &str,
    batch: &[PreparedWrite],
) -> Result<bool, EngineError> {
    validate_active(c)?;
    let queued = queued_for_scope(c, scope)?;
    if queued.is_empty() {
        return Ok(false);
    }
    if !write_commit::canonical_batch_has_no_custom_triggers(c).map_err(|_| EngineError::Storage)? {
        return Err(error(MaintenanceError::QueuedScopeFenced));
    }
    for request in queued {
        for write in batch {
            let (table, source, logical, body, from, to, kind) = match write {
                PreparedWrite::Node { source_id, logical_id, body, .. } => (
                    "canonical_nodes",
                    source_id.as_str(),
                    logical_id.as_deref(),
                    body.as_str(),
                    None,
                    None,
                    None,
                ),
                PreparedWrite::Edge { source_id, logical_id, body, from, to, kind, .. } => (
                    "canonical_edges",
                    source_id.as_str(),
                    logical_id.as_deref(),
                    body.as_deref().unwrap_or(""),
                    Some(from.as_str()),
                    Some(to.as_str()),
                    Some(kind.as_str()),
                ),
                _ => return Err(error(MaintenanceError::QueuedScopeFenced)),
            };
            check_identity(&request.scope, scope, Some(source), logical, body)?;
            for endpoint in [from, to].into_iter().flatten() {
                if request.scope.identities.contains(&hash(
                    "identity",
                    scope,
                    &format!("l:{endpoint}"),
                )) {
                    return Err(error(MaintenanceError::QueuedScopeFenced));
                }
            }
            let endpoints = if table == "canonical_edges" { "from_id,to_id" } else { "NULL,NULL" };
            let predicate = if table == "canonical_edges" {
                "(logical_id=?2 OR (from_id=?3 AND to_id=?4 AND kind=?5))"
            } else {
                "logical_id=?2"
            };
            let mut statement = c
                .prepare(&format!(
                    "SELECT source_id,logical_id,body,{endpoints} FROM {table} WHERE scope=?1 AND {predicate}"
                ))
                .map_err(|_| EngineError::Storage)?;
            let row = |r: &rusqlite::Row<'_>| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            };
            let rows = if table == "canonical_edges" {
                statement.query_map(params![scope, logical, from, to, kind], row)
            } else {
                statement.query_map(params![scope, logical], row)
            }
            .map_err(|_| EngineError::Storage)?;
            for row in rows {
                let (source, logical, body, from, to) = row.map_err(|_| EngineError::Storage)?;
                check_identity(
                    &request.scope,
                    scope,
                    source.as_deref(),
                    logical.as_deref(),
                    body.as_deref().unwrap_or(""),
                )?;
                for endpoint in [from, to].into_iter().flatten() {
                    if request.scope.identities.contains(&hash(
                        "identity",
                        scope,
                        &format!("l:{endpoint}"),
                    )) {
                        return Err(error(MaintenanceError::QueuedScopeFenced));
                    }
                }
            }
        }
    }
    Ok(true)
}
pub(crate) fn guard_admin(c: &Connection) -> Result<(), EngineError> {
    crate::frozen_read::require_clean_visibility(c)?;
    validate_active(c)?;
    if !queued(c)?.is_empty() {
        return Err(error(MaintenanceError::QueuedScopeFenced));
    }
    Ok(())
}

impl Engine {
    /// Queue durable intent without deleting or hiding data. First-time normal
    /// admission refuses heavy discovery; acquire a window for that preflight.
    pub fn queue_physical_erasure(
        &self,
        selector: PhysicalErasureSelector,
        key: &str,
    ) -> Result<QueueResult, EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        let write_scope =
            self.scope_predicate().require_write_scope("queue_physical_erasure")?.to_string();
        validate_key(key)?;
        validate_selector(&selector)?;
        if self.physical_policy != PhysicalErasurePolicy::ExplicitMaintenance {
            return Err(error(MaintenanceError::PolicyMismatch));
        }
        let guard = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let c = guard.as_ref().ok_or(EngineError::Closing)?;
        crate::frozen_read::require_clean_visibility(c)?;
        if let Some(result) = by_key(c, &write_scope, key, &selector)? {
            return Ok(result);
        }
        Ok(QueueResult::NeedsMaintenanceAdmission)
    }
    /// Read only a store-bound ticket. Unknown/wrong-store well-formed tickets
    /// return None; no selector or store-wide listing is disclosed.
    pub fn physical_erasure_status(
        &self,
        ticket: &str,
    ) -> Result<Option<ErasureStatus>, EngineError> {
        let _operation = self.ensure_open()?;
        validate_ticket(ticket)?;
        let guard = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let c = guard.as_ref().ok_or(EngineError::Closing)?;
        // Pin a single read snapshot so concurrent writer erasure commits cannot
        // tear `physical_erasure::active` (`root` vs `state`) against `load_with_scope`.
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Deferred)
            .map_err(|_| EngineError::Storage)?;
        let service_state = if physical_erasure::active(&tx)? {
            ErasureServiceState::ReadsAllowedWritesFenced
        } else {
            ErasureServiceState::NormalWithQueuedRestrictions
        };
        let status = load_with_scope(&tx, ticket)?
            .filter(|(row_scope, _)| self.scope_predicate().contains_scope(row_scope))
            .map(|(_, request)| {
                let mut status = request.status;
                status.service_state = service_state;
                status
            });
        tx.commit().map_err(|_| EngineError::Storage)?;
        Ok(status)
    }
    /// Withdraw only a queued request; no physical-success claim is produced.
    pub fn withdraw_queued_erasure(&self, ticket: &str) -> Result<WithdrawResult, EngineError> {
        self.require_writable()?;
        let _operation = self.ensure_open()?;
        let write_scope =
            self.scope_predicate().require_write_scope("withdraw_queued_erasure")?.to_string();
        validate_ticket(ticket)?;
        let mut guard = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let c = guard.as_mut().ok_or(EngineError::Closing)?;
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| EngineError::Storage)?;
        crate::frozen_read::require_clean_visibility(&tx)?;
        let Some((row_scope, mut request)) = load_with_scope(&tx, ticket)? else {
            return Ok(WithdrawResult::Unknown);
        };
        if row_scope != write_scope {
            return Ok(WithdrawResult::Unknown);
        }
        if request.status.phase == ErasurePhase::WithdrawnBeforeRemoval {
            return Ok(WithdrawResult::WithdrawnBeforeRemoval);
        }
        if request.status.phase != ErasurePhase::Queued {
            return Ok(WithdrawResult::AlreadyActivated);
        }
        request.selector = None;
        request.scope = Scope::default();
        request.cut = 0;
        request.originals.clear();
        request.status.phase = ErasurePhase::WithdrawnBeforeRemoval;
        store_in_scope(&tx, &write_scope, &request)?;
        physical_erasure::faultpoint("before_withdraw_commit")?;
        tx.commit().map_err(|_| EngineError::Storage)?;
        Ok(WithdrawResult::WithdrawnBeforeRemoval)
    }
}
impl ErasureMaintenance {
    /// Admit exact immutable intent using heavy resource/closure discovery in
    /// this owned window; acceptance still performs no destructive work.
    pub fn queue_physical_erasure(
        &self,
        selector: PhysicalErasureSelector,
        key: &str,
    ) -> Result<QueueResult, EngineError> {
        self.engine.require_writable()?;
        let _serial =
            self.operation.try_lock().map_err(|_| error(MaintenanceError::MaintenanceBusy))?;
        self.engine.maintenance_admission.with_permit(self.token, || {
            let _operation = self.engine.ensure_open()?;
            let write_scope = self
                .engine
                .scope_predicate()
                .require_write_scope("queue_physical_erasure")?
                .to_string();
            validate_key(key)?;
            validate_selector(&selector)?;
            let mut guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
            let c = guard.as_mut().ok_or(EngineError::Closing)?;
            let tx = c
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|_| EngineError::Storage)?;
            crate::frozen_read::require_clean_visibility(&tx)?;
            if let Some(result) = by_key(&tx, &write_scope, key, &selector)? {
                return Ok(result);
            }
            dependency_closure::guard_no_pending_physical(&tx)?;
            physical_erasure::envelope(&tx)?;
            let rows = requests(&tx)?;
            if rows.iter().filter(|r| r.status.phase == ErasurePhase::Queued).count() >= 16
                || rows.len() >= 4096
            {
                return Err(error(MaintenanceError::Capacity));
            }
            let scope = preview(&tx, &write_scope, &selector)?;
            if rows
                .iter()
                .filter(|r| r.status.phase == ErasurePhase::Queued)
                .any(|r| overlaps(&r.scope, &scope))
            {
                return Err(error(MaintenanceError::ScopeConflict));
            }
            let store_id: String = tx
                .query_row(
                    "SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_erasure_store'",
                    [],
                    |r| r.get(0),
                )
                .map_err(|_| EngineError::Storage)?;
            let nonce: String = tx
                .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
                .map_err(|_| EngineError::Storage)?;
            let ticket = format!("{store_id}:{nonce}");
            let request = Request {
                version: 1,
                metadata_budget: 0,
                ticket: ticket.clone(),
                key: key.into(),
                selector: Some(selector),
                cut: self.engine.next_cursor.load(Ordering::SeqCst),
                status: ErasureStatus {
                    phase: ErasurePhase::Queued,
                    logical_state: ErasureLogicalState::UnchangedByThisRequest,
                    blocker: None,
                    service_state: ErasureServiceState::NormalWithQueuedRestrictions,
                    target_count: scope.cursors.len() as u64,
                },
                scope,
                originals: telemetry::registered_sinks(&tx)?,
            };
            store_in_scope(&tx, &write_scope, &request)?;
            physical_erasure::faultpoint("before_queue_commit")?;
            tx.commit().map_err(|_| EngineError::Storage)?;
            physical_erasure::faultpoint("after_queue_commit")?;
            Ok(QueueResult::Accepted {
                ticket,
                logical_state: ErasureLogicalState::UnchangedByThisRequest,
            })
        })
    }
}

thread_local! { static ACTIVATION: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; }
fn with_activation<T>(
    ticket: &str,
    operation: impl FnOnce() -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    struct Restore(Option<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVATION.with(|v| *v.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(ACTIVATION.with(|v| v.borrow_mut().replace(ticket.into())));
    operation()
}
pub(crate) fn activate_in(
    c: &Connection,
    verb: &str,
    argument: &str,
) -> Result<Option<String>, EngineError> {
    let ticket = ACTIVATION.with(|v| v.borrow().clone());
    let Some(ticket) = ticket else { return Ok(None) };
    let mut request = load(c, &ticket)?.ok_or(EngineError::Storage)?;
    let matches = match request.selector.as_ref() {
        Some(PhysicalErasureSelector::SourceAllAtCut { source_id }) => {
            verb == "erase_source" && source_id == argument
        }
        Some(PhysicalErasureSelector::DeletedLogicalAllAtCut { logical_id }) => {
            verb == "purge" && logical_id == argument
        }
        _ => false,
    };
    if request.status.phase != ErasurePhase::Queued || !matches {
        return Err(EngineError::Storage);
    }
    request.status.phase = ErasurePhase::Executing;
    request.status.logical_state = ErasureLogicalState::Removed;
    request.status.service_state = ErasureServiceState::ReadsAllowedWritesFenced;
    store(c, &request)?;
    Ok(Some(ticket))
}
pub(crate) fn mark_sanitizing_in(c: &Connection) -> Result<(), EngineError> {
    if let Some(ticket) = physical_erasure::root(c)?.and_then(|root| root.ticket) {
        let mut request = load(c, &ticket)?.ok_or(EngineError::Storage)?;
        if request.status.phase == ErasurePhase::Executing {
            request.status.phase = ErasurePhase::Sanitizing;
            store(c, &request)?;
        }
    }
    Ok(())
}
pub(crate) fn scrub_in(c: &Connection, ticket: &str) -> Result<(), EngineError> {
    let mut request = load(c, ticket)?.ok_or(EngineError::Storage)?;
    if request.status.logical_state != ErasureLogicalState::Removed {
        return Err(EngineError::Storage);
    }
    request.selector = None;
    request.cut = 0;
    request.scope = Scope::default();
    request.originals.clear();
    request.status.phase = ErasurePhase::Finalizing;
    store(c, &request)
}
pub(crate) fn complete_in(c: &Connection, ticket: &str) -> Result<(), EngineError> {
    let mut request = load(c, ticket)?.ok_or(EngineError::Storage)?;
    if request.status.phase != ErasurePhase::Finalizing
        || request.selector.is_some()
        || request.scope != Scope::default()
    {
        return Err(EngineError::Storage);
    }
    request.status.phase = ErasurePhase::Complete;
    request.status.blocker = None;
    request.status.service_state = ErasureServiceState::NormalWithQueuedRestrictions;
    store(c, &request)
}

impl ErasureMaintenance {
    /// Authenticate an existing recorded original sink without registry writes,
    /// path creation, capture enablement, or substitution of another sink.
    pub fn reattach_original_erasure_sink(
        &self,
        ticket: &str,
        path: &str,
    ) -> Result<(), EngineError> {
        self.engine.require_writable()?;
        let _serial =
            self.operation.try_lock().map_err(|_| error(MaintenanceError::MaintenanceBusy))?;
        self.engine.maintenance_admission.with_permit(self.token, || {
            let _operation = self.engine.ensure_open()?;
            let write_scope = self
                .engine
                .scope_predicate()
                .require_write_scope("reattach_original_erasure_sink")?
                .to_string();
            validate_ticket(ticket)?;
            let path = std::fs::canonicalize(path)
                .map_err(|_| error(MaintenanceError::OriginalSinkMismatch))?;
            if !path.is_file() {
                return Err(error(MaintenanceError::OriginalSinkMismatch));
            }
            let fingerprint = telemetry::sink_fingerprint(&path)?;
            let guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
            let c = guard.as_ref().ok_or(EngineError::Closing)?;
            crate::frozen_read::require_clean_visibility(c)?;
            let (row_scope, mut request) = load_with_scope(c, ticket)?
                .filter(|(row_scope, _)| row_scope == &write_scope)
                .ok_or_else(|| error(MaintenanceError::UnknownTicket))?;
            if request.status.phase == ErasurePhase::Queued {
                request.originals.extend(telemetry::registered_sinks(c)?);
                request.originals.sort_unstable();
                request.originals.dedup();
                physical_erasure::transaction(c, || store_in_scope(c, &row_scope, &request))?;
            }
            if !request.originals.contains(&fingerprint)
                || !telemetry::registered_sinks(c)?.contains(&fingerprint)
            {
                return Err(error(MaintenanceError::OriginalSinkMismatch));
            }
            self.original_sinks.lock().map_err(|_| EngineError::Storage)?.insert(fingerprint, path);
            Ok(())
        })
    }

    /// Complete exactly one accepted ticket through the existing physical proof,
    /// original-sink and WAL authority. Errors after commit retain owed work;
    /// callers inspect status rather than infer rollback from an error.
    pub fn complete_physical_erasure(&self, ticket: &str) -> Result<CleanupResult, EngineError> {
        self.engine.require_writable()?;
        let _serial =
            self.operation.try_lock().map_err(|_| error(MaintenanceError::MaintenanceBusy))?;
        self.engine.maintenance_admission.with_permit(self.token, || {
            let _operation = self.engine.ensure_open()?;
            let write_scope = self
                .engine
                .scope_predicate()
                .require_write_scope("complete_physical_erasure")?
                .to_string();
            validate_ticket(ticket)?;
            let _service = self
                .engine
                .physical_service_gate
                .try_lock()
                .map_err(|_| error(MaintenanceError::MaintenanceBusy))?;
            {
                let guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
                crate::frozen_read::require_clean_visibility(
                    guard.as_ref().ok_or(EngineError::Closing)?,
                )?;
                validate_active(guard.as_ref().ok_or(EngineError::Closing)?)?;
            }
            let result = self.complete_ticket_inner(&write_scope, ticket);
            let guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
            let c = guard.as_ref().ok_or(EngineError::Closing)?;
            crate::frozen_read::require_clean_visibility(c)?;
            let active = match physical_erasure::active(c) {
                Ok(active) => active,
                Err(error) => {
                    self.engine.explicit_debt.store(true, Ordering::Release);
                    return Err(error);
                }
            };
            self.engine.explicit_debt.store(active, Ordering::Release);
            match result {
                Ok(()) => {
                    let mut status = load(c, ticket)?.ok_or(EngineError::Storage)?.status;
                    status.service_state = ErasureServiceState::MaintenanceOwned;
                    Ok(if status.phase == ErasurePhase::Complete {
                        CleanupResult::Complete { receipt: status }
                    } else {
                        CleanupResult::Incomplete { status }
                    })
                }
                Err(EngineError::ErasureIncomplete { stage, .. }) => {
                    self.engine.counters.record_erasure_incomplete(&stage);
                    let mut request = load(c, ticket)?.ok_or(EngineError::Storage)?;
                    request.status.blocker = Some(match stage.as_str() {
                        "physical_admission" => ErasureBlocker::ResourceEnvelopeChanged,
                        "telemetry_redaction" => ErasureBlocker::OriginalSinkUnavailable,
                        _ => ErasureBlocker::WalCheckpoint,
                    });
                    physical_erasure::transaction(c, || store(c, &request))?;
                    let mut status = request.status;
                    status.service_state = ErasureServiceState::MaintenanceOwned;
                    Ok(CleanupResult::Incomplete { status })
                }
                Err(error) => Err(error),
            }
        })
    }

    fn complete_ticket_inner(&self, write_scope: &str, ticket: &str) -> Result<(), EngineError> {
        let (row_scope, mut request) = {
            let guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
            load_with_scope(guard.as_ref().ok_or(EngineError::Closing)?, ticket)?
                .filter(|(row_scope, _)| row_scope == write_scope)
                .ok_or_else(|| error(MaintenanceError::UnknownTicket))?
        };
        if request.status.phase == ErasurePhase::Complete {
            return Ok(());
        }
        if request.status.phase == ErasurePhase::WithdrawnBeforeRemoval {
            return Err(error(MaintenanceError::KeyRetired));
        }
        let mut sinks = self.original_sinks.lock().map_err(|_| EngineError::Storage)?.clone();
        if let Some(sink) = self.engine.telemetry.lock().map_err(|_| EngineError::Storage)?.as_ref()
        {
            let path = sink.path().to_owned();
            sinks.insert(telemetry::sink_fingerprint(&path)?, path);
        }
        {
            let guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
            let c = guard.as_ref().ok_or(EngineError::Closing)?;
            crate::frozen_read::require_clean_visibility(c)?;
            let originals = if request.status.phase == ErasurePhase::Queued {
                request.originals.extend(telemetry::registered_sinks(c)?);
                request.originals.sort_unstable();
                request.originals.dedup();
                match physical_erasure::transaction(c, || store_in_scope(c, &row_scope, &request)) {
                    Ok(()) => {}
                    Err(EngineError::Maintenance(MaintenanceError::Capacity)) => {
                        let mut retained = load(c, ticket)?.ok_or(EngineError::Storage)?;
                        retained.status.blocker = Some(ErasureBlocker::ResourceEnvelopeChanged);
                        physical_erasure::transaction(c, || {
                            store_in_scope(c, &row_scope, &retained)
                        })?;
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
                match physical_erasure::envelope(c) {
                    Ok(()) => {}
                    Err(EngineError::ErasureIncomplete { stage, .. }) => {
                        self.engine.counters.record_erasure_incomplete(&stage);
                        request.status.blocker = Some(ErasureBlocker::ResourceEnvelopeChanged);
                        physical_erasure::transaction(c, || {
                            store_in_scope(c, &row_scope, &request)
                        })?;
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
                let selector = request.selector.as_ref().ok_or(EngineError::Storage)?;
                if preview(c, &row_scope, selector)? != request.scope {
                    return Err(EngineError::Storage);
                }
                physical_erasure::transaction(c, || store_in_scope(c, &row_scope, &request))?;
                request.originals.clone()
            } else {
                erasure::pending_original_fingerprints(c)?
            };
            if originals.iter().any(|fingerprint| {
                sinks.get(fingerprint).is_none_or(|path| {
                    !path.is_file()
                        || telemetry::sink_fingerprint(path).ok().as_ref() != Some(fingerprint)
                })
            }) {
                request.status.blocker = Some(ErasureBlocker::OriginalSinkUnavailable);
                physical_erasure::transaction(c, || store_in_scope(c, &row_scope, &request))?;
                return Ok(());
            }
            if request.status.phase != ErasurePhase::Queued
                && physical_erasure::root(c)?.and_then(|d| d.ticket).as_deref() != Some(ticket)
            {
                return Err(EngineError::Storage);
            }
        }
        if request.status.phase == ErasurePhase::Queued {
            with_activation(ticket, || {
                match request.selector.as_ref().ok_or(EngineError::Storage)? {
                    PhysicalErasureSelector::SourceAllAtCut { source_id } => self
                        .engine
                        .excise_source_inner_for_scope("erase_source", Some(&row_scope), source_id)
                        .map(|_| ()),
                    PhysicalErasureSelector::DeletedLogicalAllAtCut { logical_id } => {
                        self.engine.purge_inner(&row_scope, logical_id).map(|_| ())
                    }
                }
            })?;
        }
        let ids = {
            let guard = self.engine.connection.lock().map_err(|_| EngineError::Storage)?;
            physical_erasure::pending_ids(guard.as_ref().ok_or(EngineError::Closing)?)?
        };
        self.engine.finish_physical_dependency_closures_with_sinks(
            "erase_source",
            &ids,
            Some(&sinks),
        )
    }
}
