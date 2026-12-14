use rusqlite::types::Value;
use rusqlite::Connection;

use super::*;
use crate::collapse::arena::Arena;
use crate::collapse::eligibility::Eligibility;
use crate::collapse::keys::Declarations;
use crate::collapse::sources::LexicalInput;
use crate::search::SearchReaderError;
use crate::{EngineError, GroupingSourceDiagnostics, GroupingStageDiagnostics};

const LIMIT: u64 = 100_000;

#[allow(clippy::too_many_arguments)]
pub(crate) fn collect(
    connection: &Connection,
    input: &LexicalInput<'_>,
    declarations: &Declarations,
    arena: &mut Arena,
    vector: &[f32],
    sources: &mut Vec<GroupingSourceDiagnostics>,
    stages: &mut Vec<GroupingStageDiagnostics>,
    explain: bool,
) -> Result<(), SearchReaderError> {
    let profile: (i64, Option<i64>, bool, bool, bool) = connection.query_row(
        "SELECT dimension, \
                CASE WHEN typeof(mean_vec)='blob' THEN length(mean_vec) WHEN mean_vec IS NULL THEN NULL ELSE -1 END, \
                model_blob IS NOT NULL, \
                typeof(quant_mode)='text' AND length(quant_mode)<=32, \
                CASE WHEN typeof(quant_mode)='text' AND length(quant_mode)<=32 THEN quant_mode ELSE NULL END \
         FROM _fathomdb_embedder_profiles WHERE profile='default'",
        [],
        |row| {
            let dim: i64 = row.get(0)?;
            let mean_len: Option<i64> = row.get(1)?;
            let has_model_blob: bool = row.get(2)?;
            let quant_bounded: bool = row.get(3)?;
            let quant_supported = if quant_bounded {
                row.get_ref(4)?.as_str_or_null()?.is_some_and(|tag| QuantMode::parse(tag).is_ok())
            } else {
                false
            };
            Ok((dim, mean_len, has_model_blob, quant_bounded, quant_supported))
        },
    )?;
    if profile.0 <= 0
        || profile.0 > MAX_PROFILE_DIMENSION as i64
        || profile.2
        || !profile.3
        || !profile.4
        || profile.1.is_some_and(|len| len < 0 || len != profile.0 * 4)
    {
        return Err(SearchReaderError::Evidence(EngineError::Storage));
    }
    if profile.0 as usize != vector.len() {
        return Err(SearchReaderError::InvalidArgument(format!(
            "vector dimension mismatch: expected {}, got {}",
            profile.0,
            vector.len()
        )));
    }
    let transient = vector
        .len()
        .checked_mul(8)
        .and_then(|bytes| bytes.checked_add(vector.len().div_ceil(8)))
        .ok_or_else(|| SearchReaderError::Evidence(crate::collapse::bound_error()))?;
    let working = crate::collapse::sources::working_bound(input)?;
    // Source buffers coexist with profile preparation and one incoming key; leave
    // an additional 8KiB for index/lookup temporaries within the shared 64KiB.
    if transient
        .checked_add(working)
        .and_then(|bytes| bytes.checked_add(8192))
        .is_none_or(|bytes| bytes > 65536)
    {
        return Err(SearchReaderError::Evidence(crate::collapse::bound_error()));
    }
    let meta = PackedVectorStore::load_meta(connection).map_err(packed)?;
    validate_vector_f32(vector, meta.dim).map_err(packed)?;
    let mut binary = vec![0u8; meta.dim.div_ceil(8)];
    quantize_with_optional_mean(vector, meta.mean_vec.as_deref(), &mut binary);
    let mut eligibility = Eligibility::new(connection, input)?;
    let mut observed = 0u64;
    let complete = if crate::filter::filter_needs_preselection(
        Some(connection),
        input.filter,
        &input.view.view,
    )? {
        let filter =
            input.filter.ok_or_else(|| SearchReaderError::Evidence(EngineError::Storage))?;
        let (sql, params) = crate::filter::build_vector_preselection_sql(
            Some(connection),
            filter,
            &input.view.view,
            input.scope,
        )?;
        let sql = format!("SELECT eligible.rowid,loc.chunk_id,loc.slot FROM ({sql}) eligible JOIN _fathomdb_vector_row_loc loc ON loc.rowid=eligible.rowid ORDER BY eligible.rowid ASC");
        if crate::collapse::sources::sql_params_working_bytes(
            sql.capacity(),
            params.capacity(),
            &params,
        )
        .is_none_or(|bytes| bytes > 16_384)
        {
            return Err(SearchReaderError::Evidence(crate::collapse::bound_error()));
        }
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
        let mut complete = false;
        let mut last_chunk = None;
        let mut last_chunk_id = None;
        let mut last_rowid = None;
        while observed < LIMIT {
            let Some(row) = rows.next()? else {
                complete = true;
                break;
            };
            let rowid: i64 = row.get(0)?;
            let chunk_id: i64 = row.get(1)?;
            let slot: usize = row.get(2)?;
            if last_rowid == Some(rowid) {
                continue;
            }
            last_rowid = Some(rowid);
            observed += 1;
            if last_chunk_id != Some(chunk_id) {
                drop(last_chunk.take());
                let (_, _, _, chunk) = PackedVectorStore::load_chunk_row_with_meta(
                    connection,
                    chunk_id,
                    meta.chunk_rows,
                    binary.len(),
                )
                .map_err(packed)?;
                last_chunk = Some(chunk);
                last_chunk_id = Some(chunk_id);
            }
            let chunk = last_chunk
                .as_ref()
                .ok_or_else(|| SearchReaderError::Evidence(EngineError::Storage))?;
            if slot >= chunk.row_count
                || (chunk.active_mask[slot >> 3] >> (slot & 7)) & 1 == 0
                || chunk.lc_blob[slot] != 0
            {
                continue;
            }
            let Some(identity) = eligibility.lookup(rowid)? else {
                continue;
            };
            let distance = hamming_distance(
                &chunk.bin_blob[slot * binary.len()..(slot + 1) * binary.len()],
                &binary,
            );
            declarations
                .with_value(connection, input.options, identity, |scope, value| {
                    arena
                        .offer_scalar(0, 256, identity, scope, value, f64::from(distance))
                        .map(|_| ())
                })
                .map_err(SearchReaderError::Evidence)?;
        }
        complete
    } else {
        let mut params = Vec::new();
        let mut scope = String::new();
        input.scope.append_sql_values("scope", &mut scope, &mut params);
        let mut sql=format!("SELECT chunk_id,row_count,rowids_blob,bin_blob,active_mask,lifecycle_blob,valid_from_blob,valid_until_blob,created_at_blob,statuses_blob FROM _fathomdb_vector_chunks WHERE live_count>0 AND {scope}");
        drop(scope);
        if let Some(filter) = input.filter {
            if let Some(kind) = &filter.kind {
                params.push(Value::Text(kind.clone()));
                sql.push_str(&format!(" AND kind=?{}", params.len()));
            }
            if let Some(source) = &filter.source_type {
                params.push(Value::Text(source.clone()));
                sql.push_str(&format!(" AND source_type=?{}", params.len()));
            }
            if let Some(after) = filter.created_after {
                params.push(Value::Integer(after));
                sql.push_str(&format!(" AND max_created_at>=?{}", params.len()));
            }
        }
        if !input.view.view.include_out_of_window {
            params.push(Value::Integer(input.view.edge_now()));
            let p = params.len();
            sql.push_str(&format!(" AND min_valid_from<=?{p} AND max_valid_until>=?{p}"));
        }
        sql.push_str(" ORDER BY chunk_id ASC");
        if crate::collapse::sources::sql_params_working_bytes(
            sql.capacity(),
            params.capacity(),
            &params,
        )
        .is_none_or(|bytes| bytes > 16_384)
        {
            return Err(SearchReaderError::Evidence(crate::collapse::bound_error()));
        }
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
        let mut complete = false;
        'chunks: while observed < LIMIT {
            let Some(row) = rows.next()? else {
                complete = true;
                break;
            };
            let chunk_id: i64 = row.get(0)?;
            let count: i64 = row.get(1)?;
            if count <= 0 || count as usize > meta.chunk_rows {
                return Err(SearchReaderError::Evidence(EngineError::Storage));
            }
            let count = count as usize;
            let rowids = blob(row, 2)?;
            let bits = blob(row, 3)?;
            let mask = blob(row, 4)?;
            let lifecycle = blob(row, 5)?;
            let from = blob(row, 6)?;
            let until = blob(row, 7)?;
            let created = blob(row, 8)?;
            let statuses = blob(row, 9)?;
            validate_chunk_blobs(
                chunk_id,
                count,
                meta.chunk_rows,
                binary.len(),
                rowids,
                bits,
                mask,
                lifecycle,
                from,
                until,
                created,
                statuses,
            )
            .map_err(packed)?;
            for slot in 0..count {
                if observed == LIMIT {
                    break 'chunks;
                }
                observed += 1;
                if (mask[slot >> 3] >> (slot & 7)) & 1 == 0 || lifecycle[slot] != 0 {
                    continue;
                }
                let rowid =
                    i64::from_le_bytes(rowids[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let Some(identity) = eligibility.lookup(rowid)? else {
                    continue;
                };
                let distance = hamming_distance(
                    &bits[slot * binary.len()..(slot + 1) * binary.len()],
                    &binary,
                );
                declarations
                    .with_value(connection, input.options, identity, |scope, value| {
                        arena
                            .offer_scalar(0, 256, identity, scope, value, f64::from(distance))
                            .map(|_| ())
                    })
                    .map_err(SearchReaderError::Evidence)?;
            }
        }
        complete
    };
    let retained = arena.records(0).count() as u32;
    let groups = arena.source_groups(0) as u32;
    sources.push(GroupingSourceDiagnostics {
        source: "vector".into(),
        eligible_observations: None,
        retained_candidates: retained,
        resident_groups: groups,
        domain_complete: complete,
        stop_reason: if complete { "domain_end".into() } else { "observation_budget".into() },
    });
    stages.push(GroupingStageDiagnostics {
        stage: "vector_hamming".into(),
        considered: None,
        retained,
        resident_groups: groups,
        pruned: None,
    });
    if meta.quant_mode == QuantMode::Bin1Sq8F32 {
        let stride = sq8_stride_for_dim(meta.dim).map_err(packed)?;
        for index in 0u16..256 {
            let Some(descriptor) = arena.descriptor(index) else {
                continue;
            };
            let distance=connection.query_row(
                "SELECT c.row_count,l.slot,s.sq8_blob FROM _fathomdb_vector_row_loc l JOIN _fathomdb_vector_chunks c ON c.chunk_id=l.chunk_id JOIN _fathomdb_vector_chunk_sq8 s ON s.chunk_id=l.chunk_id WHERE l.rowid=?1",[descriptor.identity.locator],|row| {
                    let count:usize=row.get(0)?;let slot:usize=row.get(1)?;let blob=row.get_ref(2)?.as_blob()?;
                    if slot>=count || count.checked_mul(stride)!=Some(blob.len()) {return Ok(None);}
                    Ok(l2_distance_sq8_blob(&blob[slot*stride..(slot+1)*stride],vector))
                },
            )?.ok_or_else(||SearchReaderError::Evidence(EngineError::Storage))?;
            arena
                .set_vector_metric(index, f64::from(distance), None)
                .map_err(SearchReaderError::Evidence)?;
        }
        arena.sort_source(0);
        stages.push(GroupingStageDiagnostics {
            stage: "vector_sq8".into(),
            considered: Some(u64::from(retained)),
            retained,
            resident_groups: groups,
            pruned: Some(0),
        });
    }
    for index in 0u16..256 {
        let Some(descriptor) = arena.descriptor(index) else {
            continue;
        };
        let (distance, cosine) = connection
            .query_row(
                "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid=?1",
                [descriptor.identity.locator],
                |row| {
                    let blob = row.get_ref(0)?.as_blob()?;
                    if blob.len() != meta.dim * 4
                        || blob
                            .chunks_exact(4)
                            .any(|bytes| !f32::from_le_bytes(bytes.try_into().unwrap()).is_finite())
                    {
                        return Ok(None);
                    }
                    let distance = l2_distance_f32_le_bytes(blob, vector);
                    let cosine = if explain {
                        cosine_distance_f32_le_bytes(blob, vector)
                            .map(|distance| (1.0 - distance).clamp(-1.0, 1.0))
                    } else {
                        None
                    };
                    Ok(Some((distance, cosine)))
                },
            )?
            .ok_or_else(|| SearchReaderError::Evidence(EngineError::Storage))?;
        if !distance.is_finite() {
            return Err(SearchReaderError::Evidence(EngineError::Storage));
        }
        arena
            .set_vector_metric(index, f64::from(distance), cosine)
            .map_err(SearchReaderError::Evidence)?;
    }
    arena.sort_source(0);
    stages.push(GroupingStageDiagnostics {
        stage: "vector_f32".into(),
        considered: Some(u64::from(retained)),
        retained,
        resident_groups: groups,
        pruned: Some(0),
    });
    Ok(())
}

fn packed(error: PackedVecError) -> SearchReaderError {
    match error {
        PackedVecError::Sqlite(e) => SearchReaderError::Sqlite(e),
        PackedVecError::InvalidDimension(_)
        | PackedVecError::InvalidInput(_)
        | PackedVecError::NonFiniteInput { .. }
        | PackedVecError::DimensionMismatch { .. } => {
            SearchReaderError::InvalidArgument(error.to_string())
        }
        PackedVecError::CorruptMeta(_)
        | PackedVecError::CorruptChunk { .. }
        | PackedVecError::CorruptEmbedding { .. }
        | PackedVecError::DuplicateRowId(_)
        | PackedVecError::NotFound(_) => SearchReaderError::Evidence(EngineError::Storage),
    }
}

fn blob<'a>(row: &'a rusqlite::Row<'_>, index: usize) -> Result<&'a [u8], SearchReaderError> {
    row.get_ref(index)?.as_blob().map_err(|error| {
        SearchReaderError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Blob,
            Box::new(error),
        ))
    })
}
