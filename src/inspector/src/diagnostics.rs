use super::*;
use fathomdb_engine::{
    check_integrity_bounded_on_connection, CheckIntegrityOpts, CorruptionLocator,
    DataPlaneIntegrityCheckV1, DataPlaneIntegrityErrorReasonV1, DataPlaneIntegrityFindingCodeV1,
    DataPlaneIntegrityFindingV1, DataPlaneIntegrityRequestV1, EngineError, Finding, Section,
};
use std::collections::{BTreeSet, HashMap};

const INTEGRITY_SECTION_CAP: usize = 200;
const INTEGRITY_ENGINE_CAP: usize = 201;

fn map_sql_err(err: rusqlite::Error) -> &'static str {
    if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
        "budget_exhausted"
    } else {
        "storage"
    }
}

fn map_dpi_reason(reason: DataPlaneIntegrityErrorReasonV1) -> &'static str {
    match reason {
        DataPlaneIntegrityErrorReasonV1::IntegrityBoundExceeded => "budget_exhausted",
        DataPlaneIntegrityErrorReasonV1::SnapshotDrifted
        | DataPlaneIntegrityErrorReasonV1::CursorMalformed => "reference_expired",
        DataPlaneIntegrityErrorReasonV1::ChecksEmpty
        | DataPlaneIntegrityErrorReasonV1::DuplicateCheck
        | DataPlaneIntegrityErrorReasonV1::IntegrityLimitInvalid
        | DataPlaneIntegrityErrorReasonV1::IntegrityCheckInvalid => "invalid_range",
        DataPlaneIntegrityErrorReasonV1::UnsupportedSchemaVersion
        | DataPlaneIntegrityErrorReasonV1::DatabaseSchemaMismatch => "unsupported_constraint",
        DataPlaneIntegrityErrorReasonV1::InspectionUnavailable
        | DataPlaneIntegrityErrorReasonV1::InspectionLockMissing
        | DataPlaneIntegrityErrorReasonV1::InspectionNotQuiescent => "unavailable",
        DataPlaneIntegrityErrorReasonV1::IntegrityCorrupt
        | DataPlaneIntegrityErrorReasonV1::UnknownField
        | DataPlaneIntegrityErrorReasonV1::RuntimeConfiguration => "storage",
    }
}

fn parse_dpi_check(name: &str) -> Option<DataPlaneIntegrityCheckV1> {
    match name {
        "dependency_chain" => Some(DataPlaneIntegrityCheckV1::DependencyChain),
        "active_searchable_orphans" => Some(DataPlaneIntegrityCheckV1::ActiveSearchableOrphans),
        "projection_generation" => Some(DataPlaneIntegrityCheckV1::ProjectionGeneration),
        "mutation_readiness" => Some(DataPlaneIntegrityCheckV1::MutationReadiness),
        "edge_endpoint_integrity" => Some(DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity),
        _ => None,
    }
}

fn has_active_erasure_or_sanitation(
    c: &crate::session::ReadConnection,
) -> Result<bool, &'static str> {
    let non_terminal_req: bool = c
        .query_row(
            "SELECT EXISTS(\
                SELECT 1 FROM _fathomdb_erasure_requests \
                WHERE phase NOT IN ('complete','withdrawn_before_removal')\
            )",
            [],
            |r| r.get(0),
        )
        .map_err(map_sql_err)?;
    if non_terminal_req {
        return Ok(true);
    }
    let active_open_state: bool = c
        .query_row(
            "SELECT EXISTS(\
                SELECT 1 FROM _fathomdb_open_state \
                WHERE key='_fathomdb_physical_erasure' \
                   OR (key='_fathomdb_fts_sanitation' \
                       AND json_extract(value,'$.phase') IN ('cleaning','finalizing'))\
            )",
            [],
            |r| r.get(0),
        )
        .map_err(map_sql_err)?;
    Ok(active_open_state)
}

fn check_closure_root(
    c: &crate::session::ReadConnection,
    scope: &str,
    root_kind: &str,
    root_value: &str,
) -> Result<Classification, &'static str> {
    let mut stmt = c
        .prepare_cached(
            "SELECT cause FROM _fathomdb_dependency_closures \
             WHERE scope=?1 AND phase!='complete' AND root_kind=?2 AND root_value=?3 LIMIT 1001",
        )
        .map_err(map_sql_err)?;
    let mut cls = Classification { inactive: false, erased: false, telemetry: false, known: true };
    let mut count = 0usize;
    let mut rows = stmt.query(params![scope, root_kind, root_value]).map_err(map_sql_err)?;
    while let Some(row) = rows.next().map_err(map_sql_err)? {
        count += 1;
        if count > 1000 {
            cls.known = false;
            break;
        }
        let cause: String = row.get(0).map_err(map_sql_err)?;
        match cause.as_str() {
            "purged" | "source_erased" => cls.erased = true,
            "soft_deleted" | "superseded" => cls.inactive = true,
            _ => cls.known = false,
        }
    }
    Ok(cls)
}

fn scope_has_non_terminal_erasure(
    c: &crate::session::ReadConnection,
    scope: &str,
    cache: &mut HashMap<String, bool>,
) -> Result<bool, &'static str> {
    if let Some(&cached) = cache.get(scope) {
        return Ok(cached);
    }
    let exists: bool = c
        .query_row(
            "SELECT EXISTS(\
                SELECT 1 FROM _fathomdb_erasure_requests \
                WHERE phase NOT IN ('complete','withdrawn_before_removal') AND scope=?1\
            )",
            [scope],
            |r| r.get(0),
        )
        .map_err(map_sql_err)?;
    cache.insert(scope.to_string(), exists);
    Ok(exists)
}

fn resolve_canonical_by_rowid(
    c: &crate::session::ReadConnection,
    class: Class,
    rowid: i64,
    policy: crate::policy::Policy,
) -> Result<Option<(Locator, Value, Classification)>, &'static str> {
    let row_info: Option<(i64, String)> = c
        .query_row(
            &format!("SELECT write_cursor, scope FROM {} WHERE rowid=?1", class.table()),
            [rowid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(map_sql_err)?;
    let Some((cursor, scope)) = row_info else {
        return Ok(None);
    };
    let revision_rowid: Option<i64> = c
        .query_row(
            "SELECT rowid FROM _fathomdb_artifact_revisions \
             WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
            params![scope, class.label(), cursor],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_sql_err)?;
    let locator = Locator { class, rowid, cursor, revision_rowid };
    let (record, cls) = Reader::summary(c, &locator, policy)?;
    Ok(Some((locator, record, cls)))
}

fn resolve_canonical_by_revision(
    c: &crate::session::ReadConnection,
    scope: &str,
    revision_id: &str,
    policy: crate::policy::Policy,
) -> Result<Option<(Locator, Value, Classification)>, &'static str> {
    let rev: Option<(String, i64, i64)> = c
        .query_row(
            "SELECT artifact_class, write_cursor, rowid FROM _fathomdb_artifact_revisions \
             WHERE scope=?1 AND revision_id=?2",
            params![scope, revision_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(map_sql_err)?;
    let Some((class_str, cursor, revision_rowid)) = rev else {
        return Ok(None);
    };
    let class = match class_str.as_str() {
        "node" => Class::Node,
        "edge" => Class::Edge,
        _ => return Ok(None),
    };
    let rowid: Option<i64> = c
        .query_row(
            &format!("SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2", class.table()),
            params![scope, cursor],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_sql_err)?;
    let Some(rowid) = rowid else {
        return Ok(None);
    };
    let locator = Locator { class, rowid, cursor, revision_rowid: Some(revision_rowid) };
    let (record, cls) = Reader::summary(c, &locator, policy)?;
    Ok(Some((locator, record, cls)))
}

type DependencyOwnersResult = Result<(bool, Vec<(Locator, Value)>), &'static str>;

fn classify_dependency_owners(
    c: &crate::session::ReadConnection,
    scope: &str,
    derived_revision_id: &str,
    policy: crate::policy::Policy,
    scope_erasure_cache: &mut HashMap<String, bool>,
) -> DependencyOwnersResult {
    if !policy.show_erased && scope_has_non_terminal_erasure(c, scope, scope_erasure_cache)? {
        return Ok((false, Vec::new()));
    }
    let fail_closed_missing = !policy.show_erased || policy.no_show_inactive;
    let mut targets = Vec::new();
    match resolve_canonical_by_revision(c, scope, derived_revision_id, policy)? {
        Some((loc, rec, cls)) => {
            if !policy.permits(cls) {
                return Ok((false, Vec::new()));
            }
            targets.push((loc, rec));
        }
        None => {
            if fail_closed_missing {
                return Ok((false, Vec::new()));
            }
        }
    }
    let derived_closure = check_closure_root(c, scope, "source_revision", derived_revision_id)?;
    if !policy.permits(derived_closure) {
        return Ok((false, Vec::new()));
    }
    let mut stmt = c
        .prepare_cached(
            "SELECT source_revision_id, source_id FROM _fathomdb_source_links \
             WHERE scope=?1 AND artifact_revision_id=?2 LIMIT 1025",
        )
        .map_err(map_sql_err)?;
    let mut rows = stmt.query(params![scope, derived_revision_id]).map_err(map_sql_err)?;
    let mut link_count = 0usize;
    while let Some(row) = rows.next().map_err(map_sql_err)? {
        link_count += 1;
        if link_count > 1024 {
            return Ok((false, Vec::new()));
        }
        let source_rev: Option<String> = row.get(0).map_err(map_sql_err)?;
        let source_id: Option<String> = row.get(1).map_err(map_sql_err)?;
        if let Some(sr) = source_rev {
            match resolve_canonical_by_revision(c, scope, &sr, policy)? {
                Some((_, _, cls)) => {
                    if !policy.permits(cls) {
                        return Ok((false, Vec::new()));
                    }
                }
                None => {
                    if fail_closed_missing {
                        return Ok((false, Vec::new()));
                    }
                }
            }
            let src_closure = check_closure_root(c, scope, "source_revision", &sr)?;
            if !policy.permits(src_closure) {
                return Ok((false, Vec::new()));
            }
        } else if fail_closed_missing {
            return Ok((false, Vec::new()));
        }
        if let Some(sid) = source_id {
            let bucket_closure = check_closure_root(c, scope, "source_bucket", &sid)?;
            if !policy.permits(bucket_closure) {
                return Ok((false, Vec::new()));
            }
        }
    }
    Ok((true, targets))
}

fn serialize_locator(locator: &CorruptionLocator) -> Value {
    match locator {
        CorruptionLocator::FileOffset { offset } => {
            json!({"kind": "file_offset", "offset": offset.to_string()})
        }
        CorruptionLocator::PageId { page } => json!({"kind": "page_id", "page": page}),
        CorruptionLocator::TableRow { table, rowid } => {
            json!({"kind": "table_row", "table": table, "rowid": rowid.to_string()})
        }
        CorruptionLocator::MigrationStep { from, to } => {
            json!({"kind": "migration_step", "from": from, "to": to})
        }
        CorruptionLocator::OpaqueSqliteError { sqlite_extended_code } => json!({
            "kind": "opaque_sqlite_error",
            "sqlite_extended_code": sqlite_extended_code
        }),
    }
}

fn is_raw_sqlite_error_finding(code: &str) -> bool {
    matches!(
        code,
        "E_CORRUPT_INTEGRITY_CHECK"
            | "E_CORRUPT_HEADER"
            | "E_CORRUPT_SCHEMA"
            | "E_CORRUPT_EMBEDDER_IDENTITY"
    )
}

impl Reader {
    fn classify_table_row_finding(
        c: &crate::session::ReadConnection,
        table: &str,
        rowid: i64,
        policy: crate::policy::Policy,
        scope_erasure_cache: &mut HashMap<String, bool>,
    ) -> Result<bool, &'static str> {
        let fail_closed_missing = !policy.show_erased || policy.no_show_inactive;
        match table {
            "canonical_nodes" => match resolve_canonical_by_rowid(c, Class::Node, rowid, policy)? {
                Some((_, _, cls)) => Ok(policy.permits(cls)),
                None => Ok(!fail_closed_missing),
            },
            "canonical_edges" => match resolve_canonical_by_rowid(c, Class::Edge, rowid, policy)? {
                Some((_, _, cls)) => Ok(policy.permits(cls)),
                None => Ok(!fail_closed_missing),
            },
            "_fathomdb_artifact_revisions" => {
                let row: Option<(String, String, i64)> = c
                    .query_row(
                        "SELECT scope, artifact_class, write_cursor \
                         FROM _fathomdb_artifact_revisions WHERE rowid=?1",
                        [rowid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(map_sql_err)?;
                let Some((scope, class_str, cursor)) = row else {
                    return Ok(!fail_closed_missing);
                };
                let class = match class_str.as_str() {
                    "node" => Class::Node,
                    "edge" => Class::Edge,
                    _ => return Ok(!fail_closed_missing),
                };
                let canon_rowid: Option<i64> = c
                    .query_row(
                        &format!(
                            "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2",
                            class.table()
                        ),
                        params![scope, cursor],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_sql_err)?;
                let Some(canon_rowid) = canon_rowid else {
                    return Ok(!fail_closed_missing);
                };
                let loc =
                    Locator { class, rowid: canon_rowid, cursor, revision_rowid: Some(rowid) };
                let (_, cls) = Self::summary(c, &loc, policy)?;
                Ok(policy.permits(cls))
            }
            "_fathomdb_source_links" => {
                type SourceLinkRow = (String, Option<String>, Option<String>, Option<String>);
                let row: Option<SourceLinkRow> = c
                    .query_row(
                        "SELECT scope, artifact_revision_id, source_revision_id, source_id \
                         FROM _fathomdb_source_links WHERE rowid=?1",
                        [rowid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()
                    .map_err(map_sql_err)?;
                let Some((scope, art_rev, src_rev, src_id)) = row else {
                    return Ok(!fail_closed_missing);
                };
                if !policy.show_erased
                    && scope_has_non_terminal_erasure(c, &scope, scope_erasure_cache)?
                {
                    return Ok(false);
                }
                if (art_rev.is_none() || src_rev.is_none()) && fail_closed_missing {
                    return Ok(false);
                }
                for rev in [art_rev, src_rev].into_iter().flatten() {
                    match resolve_canonical_by_revision(c, &scope, &rev, policy)? {
                        Some((_, _, cls)) => {
                            if !policy.permits(cls) {
                                return Ok(false);
                            }
                        }
                        None => {
                            if fail_closed_missing {
                                return Ok(false);
                            }
                        }
                    }
                    let cls = check_closure_root(c, &scope, "source_revision", &rev)?;
                    if !policy.permits(cls) {
                        return Ok(false);
                    }
                }
                if let Some(sid) = src_id {
                    let cls = check_closure_root(c, &scope, "source_bucket", &sid)?;
                    if !policy.permits(cls) {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            "_fathomdb_source_dependencies" => {
                let row: Option<(String, Option<String>)> = c
                    .query_row(
                        "SELECT scope, derived_revision_id \
                         FROM _fathomdb_source_dependencies WHERE rowid=?1",
                        [rowid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(map_sql_err)?;
                let Some((scope, Some(derived_rev))) = row else {
                    return Ok(!fail_closed_missing);
                };
                let (ok, _) = classify_dependency_owners(
                    c,
                    &scope,
                    &derived_rev,
                    policy,
                    scope_erasure_cache,
                )?;
                Ok(ok)
            }
            _ => Ok(!fail_closed_missing),
        }
    }

    fn serialize_integrity_section(
        c: &crate::session::ReadConnection,
        section: Section,
        policy: crate::policy::Policy,
        active_erasure_cache: &mut Option<bool>,
        scope_erasure_cache: &mut HashMap<String, bool>,
    ) -> Result<Value, &'static str> {
        let findings = match section {
            Section::Clean => {
                return Ok(json!({
                    "status": "clean",
                    "findings": [],
                    "finding_count": 0,
                    "redacted_count": 0,
                    "truncated": false
                }));
            }
            Section::Findings(list) => list,
        };
        let truncated = findings.len() > INTEGRITY_SECTION_CAP;
        let mut out = Vec::with_capacity(findings.len().min(INTEGRITY_SECTION_CAP));
        let mut redacted_count = 0usize;
        for f in findings.into_iter().take(INTEGRITY_SECTION_CAP) {
            let item = Self::redact_integrity_finding(
                c,
                f,
                policy,
                active_erasure_cache,
                scope_erasure_cache,
            )?;
            if item["redacted_by_policy"].as_bool() == Some(true) {
                redacted_count += 1;
            }
            out.push(item);
        }
        Ok(json!({
            "status": "findings",
            "findings": out,
            "finding_count": out.len(),
            "redacted_count": redacted_count,
            "truncated": truncated
        }))
    }

    fn redact_integrity_finding(
        c: &crate::session::ReadConnection,
        finding: Finding,
        policy: crate::policy::Policy,
        active_erasure_cache: &mut Option<bool>,
        scope_erasure_cache: &mut HashMap<String, bool>,
    ) -> Result<Value, &'static str> {
        let code = finding.code;
        let stage = finding.stage;
        let doc_anchor = finding.doc_anchor;

        // Vector projection/span aggregate findings (rowid == 0)
        if matches!(code, "E_CORRUPT_VECTOR_PROJECTION" | "E_CORRUPT_VECTOR_SPANS") {
            let active_erasure = if let Some(v) = *active_erasure_cache {
                v
            } else {
                let v = has_active_erasure_or_sanitation(c)?;
                *active_erasure_cache = Some(v);
                v
            };
            let must_redact = (!policy.show_erased && active_erasure) || !policy.show_payloads;
            if must_redact {
                return Ok(json!({
                    "code": code,
                    "stage": stage,
                    "doc_anchor": doc_anchor,
                    "locator": serialize_locator(&finding.locator),
                    "detail": "vector projection anomaly detected (detail withheld under active disclosure flags)",
                    "redacted_by_policy": true,
                }));
            }
            return Ok(json!({
                "code": code,
                "stage": stage,
                "doc_anchor": doc_anchor,
                "locator": serialize_locator(&finding.locator),
                "detail": finding.detail,
                "redacted_by_policy": false,
            }));
        }

        // Raw SQLite error strings
        if is_raw_sqlite_error_finding(code) {
            let allow_raw = policy.show_payloads && policy.show_erased && !policy.no_show_inactive;
            if !allow_raw {
                return Ok(json!({
                    "code": code,
                    "stage": stage,
                    "doc_anchor": doc_anchor,
                    "locator": serialize_locator(&finding.locator),
                    "detail": format!("{code} detected (raw SQLite detail withheld under active disclosure policy)"),
                    "redacted_by_policy": true,
                }));
            }
            return Ok(json!({
                "code": code,
                "stage": stage,
                "doc_anchor": doc_anchor,
                "locator": serialize_locator(&finding.locator),
                "detail": finding.detail,
                "redacted_by_policy": false,
            }));
        }

        // TableRow findings (including E_DANGLING_EDGE_ENDPOINT, E_CROSS_SCOPE_EDGE_ENDPOINT, E_CORRUPT_PROVENANCE_INTEGRITY)
        if let CorruptionLocator::TableRow { table, rowid } = finding.locator {
            let permitted =
                Self::classify_table_row_finding(c, table, rowid, policy, scope_erasure_cache)?;
            if !permitted {
                return Ok(json!({
                    "code": code,
                    "stage": stage,
                    "doc_anchor": doc_anchor,
                    "locator": {"kind": "redacted_table_row", "table": table},
                    "detail": "redacted by active disclosure policy",
                    "redacted_by_policy": true,
                }));
            }
            let safe_detail = if code == "E_CROSS_SCOPE_EDGE_ENDPOINT" {
                "cross-scope edge endpoint anomaly".to_string()
            } else {
                finding.detail
            };
            return Ok(json!({
                "code": code,
                "stage": stage,
                "doc_anchor": doc_anchor,
                "locator": serialize_locator(&finding.locator),
                "detail": safe_detail,
                "redacted_by_policy": false,
            }));
        }

        // Fallback for non-TableRow findings
        let allow_raw = policy.show_payloads && policy.show_erased && !policy.no_show_inactive;
        if !allow_raw {
            return Ok(json!({
                "code": code,
                "stage": stage,
                "doc_anchor": doc_anchor,
                "locator": serialize_locator(&finding.locator),
                "detail": format!("{code} detected (detail withheld under active disclosure policy)"),
                "redacted_by_policy": true,
            }));
        }
        Ok(json!({
            "code": code,
            "stage": stage,
            "doc_anchor": doc_anchor,
            "locator": serialize_locator(&finding.locator),
            "detail": finding.detail,
            "redacted_by_policy": false,
        }))
    }

    pub(crate) fn integrity_check(
        &mut self,
        full: bool,
        scope: Option<&str>,
    ) -> Result<Value, &'static str> {
        if let Some(s) = scope {
            if !crate::session::valid_engine_scope(s) {
                return Err("invalid_range");
            }
            if !s.is_empty() {
                let c = self.session.connection()?;
                let context = self.context(&c)?;
                return Self::lexical_bounded(json!({
                    "status": "complete",
                    "available": false,
                    "reason": "whole_database_check_redacted_when_scoped",
                    "physical": {"status": "skipped", "findings": [], "finding_count": 0, "redacted_count": 0, "truncated": false},
                    "logical": {"status": "skipped", "findings": [], "finding_count": 0, "redacted_count": 0, "truncated": false},
                    "semantic": {"status": "skipped", "findings": [], "finding_count": 0, "redacted_count": 0, "truncated": false},
                    "request": {"full": full, "scope": s},
                    "context": Self::finished(context),
                    "scope": {
                        "engine_scope": s,
                        "whole_database_available": false,
                        "policy": self.session.policy,
                        "advisory_note": "Any CLI command mentioned in findings is an external hint only; Inspector is strictly read-only and performs zero writes or repairs."
                    }
                }));
            }
        }

        let c = self.session.integrity_connection()?;
        let context = self.context(&c)?;
        let report = check_integrity_bounded_on_connection(
            &c,
            CheckIntegrityOpts { full },
            INTEGRITY_ENGINE_CAP,
        )
        .map_err(|err| match err {
            EngineError::DataPlaneIntegrity(dpi) => map_dpi_reason(dpi.reason),
            EngineError::InvalidArgument { .. } => "invalid_range",
            _ => "storage",
        })?;

        let policy = self.session.policy;
        let mut active_erasure_cache: Option<bool> = None;
        let mut scope_erasure_cache: HashMap<String, bool> = HashMap::new();
        let physical = Self::serialize_integrity_section(
            &c,
            report.physical,
            policy,
            &mut active_erasure_cache,
            &mut scope_erasure_cache,
        )?;
        let logical = Self::serialize_integrity_section(
            &c,
            report.logical,
            policy,
            &mut active_erasure_cache,
            &mut scope_erasure_cache,
        )?;
        let semantic = Self::serialize_integrity_section(
            &c,
            report.semantic,
            policy,
            &mut active_erasure_cache,
            &mut scope_erasure_cache,
        )?;
        let any_truncated = physical["truncated"].as_bool().unwrap_or(false)
            || logical["truncated"].as_bool().unwrap_or(false)
            || semantic["truncated"].as_bool().unwrap_or(false);

        Self::lexical_bounded(json!({
            "status": if any_truncated { "partial" } else { "complete" },
            "available": true,
            "reason": Value::Null,
            "physical": physical,
            "logical": logical,
            "semantic": semantic,
            "request": {"full": full, "scope": scope},
            "context": Self::finished(context),
            "scope": {
                "engine_scope": "",
                "whole_database_available": true,
                "section_finding_cap": INTEGRITY_SECTION_CAP,
                "policy": self.session.policy,
                "response_byte_cap": RESPONSE,
                "advisory_note": "Any CLI command mentioned in findings is an external hint only; Inspector is strictly read-only and performs zero writes or repairs."
            }
        }))
    }

    pub(crate) fn data_plane_integrity(
        &mut self,
        checks: Option<Vec<String>>,
        max_work_units: Option<u32>,
        max_findings: Option<u32>,
        cursor: Option<&str>,
        scope: Option<&str>,
    ) -> Result<Value, &'static str> {
        if let Some(s) = scope {
            if !crate::session::valid_engine_scope(s) {
                return Err("invalid_range");
            }
        }
        let max_work_units = max_work_units.unwrap_or(2_000);
        let max_findings = max_findings.unwrap_or(50);
        if !(1..=10_000).contains(&max_work_units) || !(1..=100).contains(&max_findings) {
            return Err("invalid_range");
        }
        let parsed_checks: Vec<DataPlaneIntegrityCheckV1> = match checks {
            None => vec![
                DataPlaneIntegrityCheckV1::DependencyChain,
                DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
                DataPlaneIntegrityCheckV1::ProjectionGeneration,
                DataPlaneIntegrityCheckV1::MutationReadiness,
                DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
            ],
            Some(ref names) if names.is_empty() => vec![
                DataPlaneIntegrityCheckV1::DependencyChain,
                DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
                DataPlaneIntegrityCheckV1::ProjectionGeneration,
                DataPlaneIntegrityCheckV1::MutationReadiness,
                DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
            ],
            Some(ref names) => {
                let mut seen = BTreeSet::new();
                let mut out = Vec::with_capacity(names.len());
                for name in names {
                    let parsed = parse_dpi_check(name).ok_or("invalid_range")?;
                    if !seen.insert(parsed) {
                        return Err("invalid_range");
                    }
                    out.push(parsed);
                }
                out
            }
        };
        let mut normalized_checks: Vec<String> =
            parsed_checks.iter().map(|c| c.as_str().to_string()).collect();
        normalized_checks.sort();

        if let Some(s) = scope {
            if !s.is_empty() {
                let c = self.session.connection()?;
                let context = self.context(&c)?;
                return Self::lexical_bounded(json!({
                    "status": "complete",
                    "available": false,
                    "reason": "whole_database_check_redacted_when_scoped",
                    "complete": true,
                    "checked_count": 0,
                    "check_counts": [],
                    "findings": [],
                    "redacted_count": 0,
                    "next_cursor": Value::Null,
                    "read_boundary": Value::Null,
                    "request": {
                        "checks": normalized_checks,
                        "max_work_units": max_work_units,
                        "max_findings": max_findings,
                        "cursor": cursor,
                        "scope": s
                    },
                    "context": Self::finished(context),
                    "scope": {
                        "engine_scope": s,
                        "whole_database_available": false,
                        "policy": self.session.policy,
                    }
                }));
            }
        }

        let engine_cursor: Option<String> = if let Some(handle) = cursor {
            let valid_shape = handle.len() == 33
                && handle.starts_with('i')
                && handle[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            if !valid_shape {
                return Err("reference_expired");
            }
            let entry = self.integrity_cursors.get(handle).ok_or("reference_expired")?;
            if entry.checks != normalized_checks
                || entry.max_work_units != max_work_units
                || entry.max_findings != max_findings
                || entry.policy != self.session.policy
            {
                return Err("reference_expired");
            }
            Some(entry.engine_cursor.clone())
        } else {
            None
        };

        if !self.session.engine_scope.is_empty() {
            self.switch_engine_scope("").map_err(|f| f.error)?;
        }

        let c = self.session.connection()?;
        let context = self.context(&c)?;

        let mut req = DataPlaneIntegrityRequestV1::new(parsed_checks, max_work_units, max_findings)
            .map_err(|e| map_dpi_reason(e.reason))?;
        if let Some(ec) = engine_cursor {
            req = req.with_resume_cursor(ec);
        }

        let result =
            self.session.engine()?.check_data_plane_integrity(req).map_err(|err| match err {
                EngineError::DataPlaneIntegrity(dpi) => map_dpi_reason(dpi.reason),
                EngineError::InvalidArgument { .. } => "invalid_range",
                EngineError::Closing => "attachment_expired",
                _ => "storage",
            })?;

        let pending_cursor: Option<(String, IntegrityCursorEntry)> = result.next_cursor.map(|ec| {
            (
                format!("i{}", &nonce()[..32]),
                IntegrityCursorEntry {
                    engine_cursor: ec,
                    checks: normalized_checks.clone(),
                    max_work_units,
                    max_findings,
                    policy: self.session.policy,
                },
            )
        });

        let policy = self.session.policy;
        let deadline = std::time::Instant::now() + WORK_TIME;
        let mut scope_erasure_cache: HashMap<String, bool> = HashMap::new();
        let mut serialized_findings = Vec::with_capacity(result.findings.len());
        let mut redacted_count = 0usize;

        for finding in result.findings {
            if std::time::Instant::now() >= deadline {
                return Err("budget_exhausted");
            }
            let item =
                self.redact_dpi_finding(&c, finding, policy, deadline, &mut scope_erasure_cache)?;
            if item["redacted_by_policy"].as_bool() == Some(true) {
                redacted_count += 1;
            }
            serialized_findings.push(item);
        }

        let check_counts: Vec<Value> = result
            .check_counts
            .into_iter()
            .map(|cc| {
                json!({
                    "check": cc.check.as_str(),
                    "checked_count": cc.checked_count,
                    "finding_count": cc.finding_count,
                })
            })
            .collect();

        let bounded = Self::lexical_bounded(json!({
            "status": if result.complete { "complete" } else { "partial" },
            "available": true,
            "reason": Value::Null,
            "complete": result.complete,
            "checked_count": result.checked_count,
            "check_counts": check_counts,
            "findings": serialized_findings,
            "redacted_count": redacted_count,
            "next_cursor": pending_cursor.as_ref().map(|(h, _)| h.as_str()),
            "read_boundary": {
                "effective_at_epoch_s": result.read_boundary.effective_at_epoch_s.to_string(),
                "observed_write_boundary": result.read_boundary.observed_write_boundary.to_string(),
                "dependency_generation": result.read_boundary.dependency_generation.to_string(),
                "projection_generation_id": result.read_boundary.projection_generation_id,
            },
            "request": {
                "checks": normalized_checks,
                "max_work_units": max_work_units,
                "max_findings": max_findings,
                "cursor": cursor,
                "scope": scope
            },
            "context": Self::finished(context),
            "scope": {
                "engine_scope": "",
                "whole_database_available": true,
                "bounded_only": true,
                "policy": self.session.policy,
                "response_byte_cap": RESPONSE,
            }
        }))?;

        if let Some((handle, entry)) = pending_cursor {
            self.insert_integrity_cursor_with_handle(handle, entry);
        }

        Ok(bounded)
    }

    fn redact_dpi_finding(
        &mut self,
        c: &crate::session::ReadConnection,
        finding: DataPlaneIntegrityFindingV1,
        policy: crate::policy::Policy,
        deadline: std::time::Instant,
        scope_erasure_cache: &mut HashMap<String, bool>,
    ) -> Result<Value, &'static str> {
        let code_str = finding.code.as_str();
        let severity_str = finding.severity.as_str();
        let fail_closed_missing = !policy.show_erased || policy.no_show_inactive;

        // `DenseProjectionOwnerMissing` / `DenseProjectionOutsideMembership`:
        // `write_cursor` holds a `vector_rowid` (`slot_rowid`), NOT a canonical `write_cursor`.
        // NEVER look it up in `canonical_nodes`/`canonical_edges`; fail closed whenever
        // `!show_erased || no_show_inactive`.
        if matches!(
            finding.code,
            DataPlaneIntegrityFindingCodeV1::DenseProjectionOwnerMissing
                | DataPlaneIntegrityFindingCodeV1::DenseProjectionOutsideMembership
        ) {
            if fail_closed_missing {
                return Ok(json!({
                    "code": code_str,
                    "severity": severity_str,
                    "projection_generation_id": finding.projection_generation_id,
                    "artifact_revision_ids": [],
                    "dependency_id": Value::Null,
                    "operation_id": Value::Null,
                    "write_cursor": Value::Null,
                    "targets": [],
                    "redacted_by_policy": true,
                }));
            }
            return Ok(json!({
                "code": code_str,
                "severity": severity_str,
                "projection_generation_id": finding.projection_generation_id,
                "artifact_revision_ids": finding.artifact_revision_ids,
                "dependency_id": finding.dependency_id,
                "operation_id": finding.operation_id,
                "write_cursor": finding.write_cursor.map(|v| v.to_string()),
                "write_cursor_kind": "vector_slot_rowid",
                "targets": [],
                "redacted_by_policy": false,
            }));
        }

        let mut permitted = true;
        let mut resolved_targets: Vec<(Locator, Value)> = Vec::new();
        let mut seen_targets: BTreeSet<(u8, i64)> = BTreeSet::new();
        let mut push_target = |loc: Locator, rec: Value| {
            let tag = match loc.class {
                Class::Node => 1,
                Class::Edge => 2,
                Class::Current => 3,
                Class::Log => 4,
            };
            if seen_targets.insert((tag, loc.rowid)) {
                resolved_targets.push((loc, rec));
            }
        };

        // 1. Classify ALL `artifact_revision_ids`
        for rev_id in &finding.artifact_revision_ids {
            let mut stmt = c
                .prepare_cached(
                    "SELECT scope, artifact_class, write_cursor, rowid \
                     FROM _fathomdb_artifact_revisions WHERE revision_id=?1 LIMIT 2",
                )
                .map_err(map_sql_err)?;
            let matches: Vec<(String, String, i64, i64)> = stmt
                .query_map([rev_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .map_err(map_sql_err)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(map_sql_err)?;
            if matches.len() > 1 {
                permitted = false;
                break;
            }
            if matches.is_empty() {
                if fail_closed_missing {
                    permitted = false;
                    break;
                }
                continue;
            }
            let (ref scope, _, _, _) = matches[0];
            if !policy.show_erased && scope_has_non_terminal_erasure(c, scope, scope_erasure_cache)?
            {
                permitted = false;
                break;
            }
            let dep_cls = check_closure_root(c, scope, "source_revision", rev_id)?;
            if !policy.permits(dep_cls) {
                permitted = false;
                break;
            }
            match resolve_canonical_by_revision(c, scope, rev_id, policy)? {
                Some((loc, rec, cls)) => {
                    if !policy.permits(cls) {
                        permitted = false;
                        break;
                    }
                    push_target(loc, rec);
                }
                None => {
                    if fail_closed_missing {
                        permitted = false;
                        break;
                    }
                }
            }
        }

        // 2. Classify `write_cursor` across BOTH `canonical_nodes` and `canonical_edges`
        if permitted {
            if let Some(wc_u64) = finding.write_cursor {
                let Ok(wc) = i64::try_from(wc_u64) else {
                    return Ok(Self::emit_redacted_dpi_finding(
                        code_str,
                        severity_str,
                        finding.projection_generation_id,
                    ));
                };
                let mut found: Vec<(Class, i64, String)> = Vec::new();
                for class in [Class::Node, Class::Edge] {
                    let mut stmt = c
                        .prepare_cached(&format!(
                            "SELECT rowid, scope FROM {} WHERE write_cursor=?1 LIMIT 2",
                            class.table()
                        ))
                        .map_err(map_sql_err)?;
                    let rows = stmt
                        .query_map([wc], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                        .map_err(map_sql_err)?;
                    for row in rows {
                        let (rid, sc) = row.map_err(map_sql_err)?;
                        found.push((class, rid, sc));
                    }
                }
                if found.len() > 1 {
                    permitted = false;
                } else if found.is_empty() {
                    if fail_closed_missing {
                        permitted = false;
                    }
                } else {
                    let (class, rid, ref sc) = found[0];
                    if !policy.show_erased
                        && scope_has_non_terminal_erasure(c, sc, scope_erasure_cache)?
                    {
                        permitted = false;
                    } else if let Some((loc, rec, cls)) =
                        resolve_canonical_by_rowid(c, class, rid, policy)?
                    {
                        if !policy.permits(cls) {
                            permitted = false;
                        } else {
                            push_target(loc, rec);
                        }
                    } else if fail_closed_missing {
                        permitted = false;
                    }
                }
            }
        }

        // 3. Classify `dependency_id`
        if permitted {
            if let Some(ref dep_id) = finding.dependency_id {
                let mut stmt = c
                    .prepare_cached(
                        "SELECT scope, derived_revision_id \
                         FROM _fathomdb_source_dependencies WHERE dependency_id=?1 LIMIT 2",
                    )
                    .map_err(map_sql_err)?;
                let rows: Vec<(String, Option<String>)> = stmt
                    .query_map([dep_id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(map_sql_err)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(map_sql_err)?;
                if rows.len() > 1 {
                    permitted = false;
                } else if rows.is_empty() {
                    if fail_closed_missing {
                        permitted = false;
                    }
                } else if let Some(ref derived_rev) = rows[0].1 {
                    let (ok, dep_targets) = classify_dependency_owners(
                        c,
                        &rows[0].0,
                        derived_rev,
                        policy,
                        scope_erasure_cache,
                    )?;
                    if !ok {
                        permitted = false;
                    } else {
                        for (loc, rec) in dep_targets {
                            push_target(loc, rec);
                        }
                    }
                } else if fail_closed_missing {
                    permitted = false;
                }
            }
        }

        // 4. Classify `operation_id` (reusing storage.rs receipt classifier)
        if permitted {
            if let Some(ref op_id) = finding.operation_id {
                let mut stmt = c
                    .prepare_cached(
                        "SELECT scope FROM _fathomdb_actuation_receipts WHERE operation_id=?1 LIMIT 2",
                    )
                    .map_err(map_sql_err)?;
                let scopes: Vec<String> = stmt
                    .query_map([op_id], |r| r.get(0))
                    .map_err(map_sql_err)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(map_sql_err)?;
                if scopes.len() > 1 {
                    permitted = false;
                } else if scopes.is_empty() {
                    if fail_closed_missing {
                        permitted = false;
                    }
                } else {
                    let ok = Self::classify_receipt_row(
                        c,
                        &scopes[0],
                        op_id,
                        policy,
                        deadline,
                        scope_erasure_cache,
                    )?;
                    if !ok {
                        permitted = false;
                    }
                }
            }
        }

        if !permitted {
            return Ok(Self::emit_redacted_dpi_finding(
                code_str,
                severity_str,
                finding.projection_generation_id,
            ));
        }

        let mut targets_json = Vec::with_capacity(resolved_targets.len());
        for (loc, rec) in resolved_targets {
            let handle = self.mint(loc);
            targets_json.push(json!({"handle": handle, "record": rec}));
        }

        Ok(json!({
            "code": code_str,
            "severity": severity_str,
            "projection_generation_id": finding.projection_generation_id,
            "artifact_revision_ids": finding.artifact_revision_ids,
            "dependency_id": finding.dependency_id,
            "operation_id": finding.operation_id,
            "write_cursor": finding.write_cursor.map(|v| v.to_string()),
            "targets": targets_json,
            "redacted_by_policy": false,
        }))
    }

    fn emit_redacted_dpi_finding(
        code: &str,
        severity: &str,
        projection_generation_id: Option<String>,
    ) -> Value {
        json!({
            "code": code,
            "severity": severity,
            "projection_generation_id": projection_generation_id,
            "artifact_revision_ids": [],
            "dependency_id": Value::Null,
            "operation_id": Value::Null,
            "write_cursor": Value::Null,
            "targets": [],
            "redacted_by_policy": true,
        })
    }
}
