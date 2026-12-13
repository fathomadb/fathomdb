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
    pub(crate) fn new() -> Self {
        Self { used: 4096 }
    }
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), EngineError> {
        self.used = self
            .used
            .checked_add(bytes)
            .filter(|used| *used <= 16 * 1024 * 1024)
            .ok_or_else(bound_error)?;
        Ok(())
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
        1 => "SELECT 'edge_fact',body,logical_id,source_id,properties FROM canonical_edges WHERE write_cursor=?1",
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
                            .checked_mul(64)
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
                let branch = if descriptor.vector_rank > 0 {
                    SoftFallbackBranch::Vector
                } else if descriptor.identity.class == 1 {
                    SoftFallbackBranch::TextEdge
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
