use super::*;

/// Maximum canonical cursors admitted in a single physical erasure operation
/// (`ADR-0.8.28` + `0.8.36` Slice 52 per-operation work bound).
pub(crate) const MAX_TARGET_CURSORS: usize = 16_384;

pub(crate) fn refused_reason(reason: &'static str) -> EngineError {
    EngineError::ErasureIncomplete {
        stage: "physical_admission".into(),
        detail: format!("physical_admission refused: reason={reason}"),
    }
}

pub(crate) fn refused_limit(limit: &'static str, measured: usize, cap: usize) -> EngineError {
    EngineError::ErasureIncomplete {
        stage: "physical_admission".into(),
        detail: format!("physical_admission refused: limit={limit} measured={measured} cap={cap}"),
    }
}

pub(crate) fn check_target_cursor_count(measured: usize) -> Result<(), EngineError> {
    if measured > MAX_TARGET_CURSORS {
        return Err(refused_limit("target_cursors", measured, MAX_TARGET_CURSORS));
    }
    Ok(())
}

/// Per-operation physical-erasure admission seam (`0.8.36` Slice 52).
///
/// Whole-database arbitrary size/row/metadata ceilings (retired in Slice 52)
/// previously ran a 10-table full scan on every erasure and created a catch-22
/// that bricked all erasures once internal provenance/receipt tables exceeded
/// 64 MiB or any single canonical row exceeded 2 MiB. Per-operation memory and
/// work are bounded directly by [`MAX_TARGET_CURSORS`] (`16_384`), incremental
/// 64-page FTS sanitation units, and the 8 MiB `_fathomdb_erasure_requests`
/// queue budget.
pub(crate) fn envelope(c: &Connection) -> Result<(), EngineError> {
    let _total = physical_metrics::stage("envelope");
    let _ = c;
    faultpoint("physical_admission_envelope")?;
    Ok(())
}

pub(super) fn deny_hash(domain: &str, scope: &str, value: &str) -> String {
    fingerprint_scoped(Some(scope), domain, value)
}

pub(super) fn capture_denial(c: &Connection, debt: &mut RootDebt) -> Result<(), EngineError> {
    let cursors = serde_json::to_string(&debt.cursors).map_err(|_| EngineError::Storage)?;
    for table in ["canonical_nodes", "canonical_edges"] {
        let mut statement = c.prepare(&format!("SELECT scope,source_id,logical_id,body FROM {table} WHERE write_cursor IN (SELECT value FROM json_each(?1))")).map_err(|_| EngineError::Storage)?;
        let rows = statement
            .query_map([&cursors], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|_| EngineError::Storage)?;
        for row in rows {
            let (row_scope, source, logical, body) = row.map_err(|_| EngineError::Storage)?;
            if let Some(source) = source {
                debt.denied_sources.push(deny_hash("source", &row_scope, &source));
            }
            debt.denied_identities.push(deny_hash(
                "identity",
                &row_scope,
                &derive_stable_id(logical.as_deref(), body.as_deref().unwrap_or("")).to_prefixed(),
            ));
        }
    }
    debt.denied_sources.sort_unstable();
    debt.denied_sources.dedup();
    debt.denied_identities.sort_unstable();
    debt.denied_identities.dedup();
    Ok(())
}

pub(super) fn set_prospective_policy(c: &Connection, enabled: bool) -> Result<(), EngineError> {
    for table in families() {
        c.execute(
            &format!("INSERT INTO {table}({table},rank) VALUES('secure-delete',?1)"),
            [i32::from(enabled)],
        )
        .map_err(|_| EngineError::Storage)?;
    }
    Ok(())
}

fn check_identity(
    debt: &RootDebt,
    scope: &str,
    source: &str,
    logical: Option<&str>,
    body: &str,
) -> Result<(), EngineError> {
    if debt.denied_sources.contains(&deny_hash("source", scope, source))
        || debt.denied_identities.contains(&deny_hash(
            "identity",
            scope,
            &derive_stable_id(logical, body).to_prefixed(),
        ))
    {
        return Err(refused_reason("denied_source_or_identity"));
    }
    Ok(())
}

pub(crate) fn guard_plain_write(
    c: &Connection,
    scope: &str,
    batch: &[PreparedWrite],
) -> Result<bool, EngineError> {
    match guard_plain_write_inner(c, scope, batch) {
        Err(error @ EngineError::ErasureIncomplete { .. }) => {
            dependency_closure::guard_no_pending_physical(c)?;
            Err(error)
        }
        result => result,
    }
}

fn guard_plain_write_inner(
    c: &Connection,
    scope: &str,
    batch: &[PreparedWrite],
) -> Result<bool, EngineError> {
    let _timer = physical_metrics::stage("plain_write_eligibility");
    if !active(c)? {
        return Ok(false);
    }
    if crate::erasure_maintenance::read_policy(c)? == PhysicalErasurePolicy::ExplicitMaintenance {
        return Err(refused_reason("explicit_maintenance_policy"));
    }
    // The managed commit path suppresses all triggers. Its fallback can mutate
    // identities outside this submitted batch, so it cannot certify scope.
    if !crate::write_commit::canonical_batch_has_no_custom_triggers(c)
        .map_err(|_| EngineError::Storage)?
    {
        return Err(refused_reason("custom_triggers_present"));
    }
    let debt = root(c)?.ok_or_else(|| refused_reason("missing_root_debt"))?;
    if debt.version != 2
        || debt.redacted
        || !matches!(state(c)?.phase.as_str(), "cleaning" | "finalizing")
    {
        return Err(refused_reason("root_debt_not_writable_phase"));
    }
    if load_dependency_generation(c)? != debt.generation {
        return Err(EngineError::Storage);
    }
    for write in batch {
        let (table, source, logical, body, prior_sql, extra) = match write {
            PreparedWrite::Node { source_id, logical_id, body, .. } => (
                "canonical_nodes",
                source_id.as_str(),
                logical_id.as_deref(),
                body.as_str(),
                "logical_id=?2",
                None,
            ),
            PreparedWrite::Edge { source_id, logical_id, body, from, to, kind, .. } => {
                for endpoint in [from, to] {
                    if debt.denied_identities.contains(&deny_hash(
                        "identity",
                        scope,
                        &format!("l:{endpoint}"),
                    )) {
                        return Err(refused_reason("denied_source_or_identity"));
                    }
                }
                (
                    "canonical_edges",
                    source_id.as_str(),
                    logical_id.as_deref(),
                    body.as_deref().unwrap_or(""),
                    "(logical_id=?2 OR (from_id=?3 AND to_id=?4 AND kind=?5))",
                    Some((from, to, kind)),
                )
            }
            _ => return Err(refused_reason("unsupported_write_variant_during_erasure")),
        };
        check_identity(&debt, scope, source, logical, body)?;
        let endpoints = if table == "canonical_edges" { "n.from_id,n.to_id" } else { "NULL,NULL" };
        let sql = format!("SELECT n.source_id,n.logical_id,n.body,r.revision_id,r.artifact_role,{endpoints} FROM {table} n LEFT JOIN _fathomdb_artifact_revisions r ON r.scope=n.scope AND r.write_cursor=n.write_cursor WHERE n.scope=?1 AND ({prior_sql})");
        let mut statement = c.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let read = |r: &rusqlite::Row<'_>| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        };
        let rows = if let Some((from, to, kind)) = extra {
            statement.query_map(params![scope, logical, from, to, kind], read)
        } else {
            statement.query_map(params![scope, logical], read)
        }
        .map_err(|_| EngineError::Storage)?;
        for row in rows {
            let (source, logical, body, revision, role, from, to) =
                row.map_err(|_| EngineError::Storage)?;
            for endpoint in [from, to].into_iter().flatten() {
                if debt.denied_identities.contains(&deny_hash(
                    "identity",
                    scope,
                    &format!("l:{endpoint}"),
                )) {
                    return Err(refused_reason("denied_source_or_identity"));
                }
            }
            check_identity(
                &debt,
                scope,
                source.as_deref().unwrap_or(""),
                logical.as_deref(),
                body.as_deref().unwrap_or(""),
            )?;
            if role.as_deref() != Some("legacy") {
                return Err(refused_reason("non_legacy_artifact_role"));
            }
            let protected: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_source_links WHERE scope=?1 AND (artifact_revision_id=?2 OR source_revision_id=?2)) OR EXISTS(SELECT 1 FROM _fathomdb_source_dependencies WHERE scope=?1 AND derived_revision_id=?2) OR EXISTS(SELECT 1 FROM _fathomdb_dependency_closures WHERE scope=?1 AND root_value=?2) OR EXISTS(SELECT 1 FROM _fathomdb_actuation_receipt_source_refs WHERE scope=?1 AND (ref_value=?2 OR (ref_kind='source_id' AND ref_value=?3)))", params![scope, revision, source], |r| r.get(0)).map_err(|_| EngineError::Storage)?;
            if protected {
                return Err(refused_reason("protected_provenance_row"));
            }
        }
    }
    Ok(true)
}

pub(crate) fn certify_plain_write(c: &Connection, boundary: u64) -> Result<(), EngineError> {
    let _timer = physical_metrics::stage("plain_write_certification");
    if let Some(mut debt) = root(c)? {
        if debt.version != 2 || debt.redacted {
            return Err(refused_reason("root_debt_redacted_or_legacy"));
        }
        envelope(c)?;
        debt.safe_boundary = debt.safe_boundary.max(boundary);
        store(c, ROOT_KEY, &debt)?;
        validate_zero(c, &debt)?;
    }
    Ok(())
}

pub(crate) struct ClosureSafeBoundaryCache {
    boundary: u64,
    generation: u64,
    safe_boundary: u64,
    closures: std::collections::HashSet<String>,
}

impl ClosureSafeBoundaryCache {
    pub(crate) fn load(c: &Connection) -> Result<Option<Self>, EngineError> {
        let Some(debt) = root(c)? else {
            return Ok(None);
        };
        if debt.version != 2 {
            return Ok(None);
        }
        Ok(Some(Self {
            boundary: debt.boundary,
            generation: debt.generation,
            safe_boundary: debt.safe_boundary,
            closures: debt.closures.into_iter().collect(),
        }))
    }

    pub(crate) fn safe_boundary_for(
        &self,
        id: &ClosureOperationId,
        boundary: u64,
        generation: u64,
    ) -> u64 {
        if self.boundary == boundary
            && self.generation == generation
            && self.closures.contains(id.as_str())
        {
            self.safe_boundary
        } else {
            boundary
        }
    }
}
