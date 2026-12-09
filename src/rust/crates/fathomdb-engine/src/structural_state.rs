use rusqlite::{Connection, OptionalExtension};

use crate::dependency_trace;
use crate::search_types::StructuralDependencyStateV1;

pub(crate) fn structural_dependency_state(
    tx: &Connection,
    write_cursor: u64,
    effective_at: i64,
) -> rusqlite::Result<StructuralDependencyStateV1> {
    structural_dependency_state_inner(tx, write_cursor, effective_at, None, false)
}

pub(crate) fn structural_dependency_state_as_of(
    tx: &Connection,
    write_cursor: u64,
    effective_at: i64,
    as_of_cursor: u64,
    include_out_of_window: bool,
) -> rusqlite::Result<StructuralDependencyStateV1> {
    structural_dependency_state_inner(
        tx,
        write_cursor,
        effective_at,
        Some(as_of_cursor),
        include_out_of_window,
    )
}

fn lookup_artifact_revision_owner(
    tx: &Connection,
    cursor: i64,
) -> rusqlite::Result<Option<(String, String, String, String)>> {
    // Resolve `scope` via O(log N) canonical PK lookup so the subsequent
    // `_fathomdb_artifact_revisions` lookup uses `_fathomdb_artifact_revisions_scope_write_cursor_idx`
    // instead of full-scanning `_fathomdb_artifact_revisions`.
    let scope: Option<String> = match tx
        .prepare_cached("SELECT scope FROM canonical_nodes WHERE write_cursor=?1")?
        .query_row([cursor], |row| row.get(0))
        .optional()?
    {
        Some(scope) => Some(scope),
        None => tx
            .prepare_cached("SELECT scope FROM canonical_edges WHERE write_cursor=?1")?
            .query_row([cursor], |row| row.get(0))
            .optional()?,
    };
    if let Some(scope) = scope {
        tx.prepare_cached(
            "SELECT scope, revision_id, artifact_role, completeness \
             FROM _fathomdb_artifact_revisions \
             WHERE scope=?1 AND write_cursor=?2 AND schema_version=1",
        )?
        .query_row(rusqlite::params![scope, cursor], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .optional()
    } else {
        tx.prepare_cached(
            "SELECT scope, revision_id, artifact_role, completeness \
             FROM _fathomdb_artifact_revisions \
             WHERE write_cursor=?1 AND schema_version=1",
        )?
        .query_row([cursor], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
        .optional()
    }
}

fn structural_dependency_state_inner(
    tx: &Connection,
    write_cursor: u64,
    effective_at: i64,
    as_of_cursor: Option<u64>,
    include_out_of_window: bool,
) -> rusqlite::Result<StructuralDependencyStateV1> {
    let cursor = i64::try_from(write_cursor).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let Some((row_scope, derived_revision_id, role, completeness)) =
        lookup_artifact_revision_owner(tx, cursor)?
    else {
        return Ok(StructuralDependencyStateV1::NotApplicable);
    };
    if role != "derived_semantic" || completeness != "complete" {
        return Ok(StructuralDependencyStateV1::NotApplicable);
    }
    let registered = dependency_trace::registered_dependency_for_owner(
        tx,
        &row_scope,
        &derived_revision_id,
        effective_at,
        as_of_cursor,
        include_out_of_window,
    )
    .map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(if registered {
        StructuralDependencyStateV1::Registered
    } else {
        StructuralDependencyStateV1::NotRegistered
    })
}
