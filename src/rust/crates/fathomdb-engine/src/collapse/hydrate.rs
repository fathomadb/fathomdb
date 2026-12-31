use rusqlite::Connection;

use super::arena::Descriptor;
use super::bound_error;
use crate::fusion::{FusionHit, FusionOwnership};
use crate::identity::derive_stable_id;
use crate::properties::decode_properties_json;
use crate::{EngineError, SearchHit, SoftFallbackBranch};

pub(crate) struct TextLedger {
    used: usize,
}
impl TextLedger {
    pub(crate) const CAP_BYTES: usize = 16 * 1024 * 1024;
    pub(crate) fn new() -> Self {
        Self { used: 4096 }
    }
    pub(crate) fn used(&self) -> usize {
        self.used
    }
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), EngineError> {
        self.used = self
            .used
            .checked_add(bytes)
            .filter(|used| *used <= Self::CAP_BYTES)
            .ok_or_else(bound_error)?;
        Ok(())
    }
    /// Verify a transient allocation fits under the `16 MiB` ledger cap alongside
    /// `self.used` without permanently charging `self.used`.
    pub(crate) fn check_transient(&self, bytes: usize) -> Result<(), EngineError> {
        self.used
            .checked_add(bytes)
            .filter(|total| *total <= Self::CAP_BYTES)
            .map(|_| ())
            .ok_or_else(bound_error)
    }
}

pub(crate) fn hydrate(
    connection: &Connection,
    descriptor: Descriptor,
    ledger: &mut TextLedger,
    cached_body: Option<String>,
) -> Result<FusionHit, EngineError> {
    let sql = match descriptor.identity.class {
        0 => "SELECT kind,body,logical_id,source_id,properties FROM canonical_nodes WHERE write_cursor=?1",
        1 if descriptor.vector_rank>0 => "SELECT 'edge_fact',body,logical_id,source_id,properties FROM canonical_edges WHERE write_cursor=?1",
        1 => "SELECT kind,body,logical_id,source_id,properties FROM canonical_edges WHERE write_cursor=?1",
        2 => "SELECT si.kind,si.body,cn.logical_id,cn.source_id,cn.properties FROM search_index si LEFT JOIN canonical_nodes cn ON cn.write_cursor=si.write_cursor WHERE si.rowid=?1",
        _ => return Err(EngineError::Storage),
    };
    connection
        .query_row(sql, [descriptor.identity.locator], |row| {
            let kind = row.get_ref(0)?.as_str()?;
            let body = row.get_ref(1)?.as_str()?;
            let logical = row.get_ref(2)?.as_str_or_null()?;
            let source = row.get_ref(3)?.as_str_or_null()?;
            let properties = row.get_ref(4)?.as_str_or_null()?;
            let outcome = (|| {
                let metadata = kind
                    .len()
                    .checked_add(logical.map_or(64, str::len))
                    .and_then(|bytes| bytes.checked_add(source.map_or(0, str::len)))
                    .ok_or_else(bound_error)?;
                // Upper reservations cover existing DOM/property normalization and one-at-a-time snippet staging.
                let reserve = body
                    .len()
                    .checked_mul(if cached_body.is_some() { 2 } else { 3 })
                    .and_then(|bytes| {
                        metadata.checked_mul(4).and_then(|metadata| bytes.checked_add(metadata))
                    })
                    .and_then(|bytes| {
                        properties
                            .map_or(0, str::len)
                            .checked_mul(10)
                            .and_then(|properties| bytes.checked_add(properties))
                    })
                    .and_then(|bytes| bytes.checked_add(2048))
                    .ok_or_else(bound_error)?;
                ledger.reserve(reserve)?;
                let properties =
                    decode_properties_json(properties).map_err(|_| EngineError::Storage)?;
                let ownership = match descriptor.identity.class {
                    0 => FusionOwnership::CanonicalNode,
                    1 => FusionOwnership::CanonicalEdge,
                    _ => FusionOwnership::OwnerlessNodeFts { rowid: descriptor.identity.locator },
                };
                let branch = if descriptor.identity.class == 1 {
                    SoftFallbackBranch::TextEdge
                } else if descriptor.vector_rank > 0 {
                    SoftFallbackBranch::Vector
                } else {
                    SoftFallbackBranch::Text
                };
                Ok(FusionHit {
                    hit: SearchHit {
                        id: derive_stable_id(logical, body),
                        kind: kind.into(),
                        body: cached_body.unwrap_or_else(|| body.into()),
                        write_cursor: if descriptor.identity.class == 2 {
                            connection
                                .query_row(
                                    "SELECT write_cursor FROM search_index WHERE rowid=?1",
                                    [descriptor.identity.locator],
                                    |row| row.get::<_, u64>(0),
                                )
                                .map_err(|_| EngineError::Storage)?
                        } else {
                            descriptor.identity.locator as u64
                        },
                        score: -descriptor.metric,
                        branch,
                        source_id: source.map(str::to_owned),
                        ce_score: descriptor.ce_score,
                        properties,
                    },
                    ownership,
                })
            })();
            Ok(outcome)
        })
        .map_err(|_| EngineError::Storage)?
}

pub(crate) fn reserve_evidence(
    connection: &Connection,
    hits: &[FusionHit],
    ledger: &mut TextLedger,
) -> Result<(), EngineError> {
    use rusqlite::OptionalExtension;
    let mut seen_sources: std::collections::HashSet<(String, String)> =
        std::collections::HashSet::new();
    for hit in hits {
        let (class, table, state) = match hit.ownership {
            FusionOwnership::CanonicalNode => ("node", "canonical_nodes", "own.state"),
            FusionOwnership::CanonicalEdge => ("edge", "canonical_edges", "NULL"),
            FusionOwnership::OwnerlessNodeFts { .. } => continue,
        };
        let sql = format!(
            "SELECT sn.body,own.properties,ar.revision_id,ar.scope,ar.completeness,\
             sl.source_id,sl.source_version_id,sl.source_revision_id,sl.locator_kind,\
             sl.hash_digest,sn.kind,sn.state,own.logical_id,own.kind,{state},own.source_id \
             FROM _fathomdb_artifact_revisions ar \
             JOIN {table} own ON own.write_cursor=ar.write_cursor AND own.scope=ar.scope \
             LEFT JOIN _fathomdb_source_links sl ON sl.scope=ar.scope AND sl.artifact_revision_id=ar.revision_id \
             LEFT JOIN _fathomdb_artifact_revisions sar ON sar.scope=ar.scope AND sar.revision_id=sl.source_revision_id \
                  AND sar.artifact_class='node' AND sar.artifact_role='canonical_source' \
             LEFT JOIN canonical_nodes sn ON sn.scope=sar.scope AND sn.write_cursor=sar.write_cursor \
             WHERE ar.artifact_class=?1 AND ar.write_cursor=?2"
        );
        connection
            .query_row(&sql, rusqlite::params![class, hit.write_cursor], |row| {
                let source = row.get_ref(0)?.as_str_or_null()?.map_or(0, str::len);
                let scope_str = row.get_ref(3)?.as_str_or_null()?;
                let source_rev = row.get_ref(7)?.as_str_or_null()?;
                let charge_source = match (scope_str, source_rev) {
                    (Some(scope_val), Some(rev_val)) => {
                        seen_sources.insert((scope_val.to_string(), rev_val.to_string()))
                    }
                    _ => true,
                };
                let mut metadata = 0usize;
                for index in 2..16 {
                    metadata = metadata
                        .saturating_add(row.get_ref(index)?.as_str_or_null()?.map_or(0, str::len));
                }
                // `hydrate()` already reserved `properties`; charge each distinct
                // `(scope, source_revision_id)` parent body once (`2 * source.len()`)
                // and reserve `12x` for owned evidence metadata + bounded token staging.
                let source_bytes = if charge_source { source.checked_mul(2) } else { Some(0) };
                let bytes = source_bytes
                    .and_then(|bytes| {
                        metadata.checked_mul(12).and_then(|metadata| bytes.checked_add(metadata))
                    })
                    .and_then(|bytes| bytes.checked_add(8192));
                Ok(bytes.ok_or_else(bound_error).and_then(|bytes| ledger.reserve(bytes)))
            })
            .optional()
            .map_err(|_| EngineError::Storage)?
            .transpose()?;
    }
    Ok(())
}
