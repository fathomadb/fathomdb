use super::fts_fast_path::{prepare_search_statement, search_body_from_row};
use super::SearchReaderError;
use crate::filter::{build_vector_preselection_sql, filter_needs_preselection, SearchFilter};
use crate::fusion::{FusionHit, FusionOwnership, RecordKey};
use crate::identity::derive_stable_id;
use crate::packed_vector::{
    PackedAttrPredicate, PackedSearchFilter, PackedVecError, PackedVectorStore,
};
use crate::projection_commit::projection_physical_tuple_is_empty;
use crate::projection_generation::{member_completion, Completion, ProjectionRuntimeStateV1};
use crate::projection_registry::vector_projection_declared;
use crate::projection_registry::{encode_vector_attr_present, encode_vector_property_attr};
use crate::properties::{decode_properties_row_col, PropertyComparisonOp, PropertyValue};
use crate::search_types::{
    SearchHit, SoftFallback, SoftFallbackBranch, TOP_K_BIT_CANDIDATES, VECTOR_FUSION_POOL,
};
use crate::temporal::{edge_validity_sql_for_view, FrozenView};
use crate::vector_storage::kind_is_vector_committable_on;
use fathomdb_query::CompiledQuery;
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;

pub(super) struct VectorArmOutput {
    pub(super) hits: Vec<FusionHit>,
    pub(super) cosines: HashMap<RecordKey, Option<f64>>,
    pub(super) phase1_bit_ms: f64,
    pub(super) phase2_f32_ms: f64,
}

pub(crate) fn cosine_similarity_from_distance(distance: Option<f64>) -> Option<f64> {
    let d = distance?;
    if !d.is_finite() {
        return None;
    }
    let sim = 1.0 - d;
    if !sim.is_finite() {
        return None;
    }
    let clamped = sim.clamp(-1.0, 1.0);
    Some(if clamped == 0.0 { 0.0 } else { clamped })
}

pub(super) fn historical_dense_incomplete(
    tx: &Connection,
    scope: &crate::scope::ScopePredicate,
    view: FrozenView,
) -> rusqlite::Result<bool> {
    let node_predicate = view.node_sql("n", 1);
    let edge_predicate = format!(
        "{}{}",
        view.view.edge_existence_sql("e"),
        edge_validity_sql_for_view("e", 1, &view.view)
    );
    let declared = vector_projection_declared(tx)?;
    let mut binds = vec![
        rusqlite::types::Value::Integer(view.edge_now()),
        rusqlite::types::Value::Integer(i64::from(declared)),
    ];
    let mut node_scope_sql = String::new();
    scope.append_sql_values("n.scope", &mut node_scope_sql, &mut binds);
    let mut edge_scope_sql = String::new();
    scope.append_sql_values("e.scope", &mut edge_scope_sql, &mut binds);
    let mut stmt = tx.prepare(&format!(
        "SELECT n.write_cursor,n.kind,0 FROM canonical_nodes n
        WHERE n.row_kind IN ('leaf','coverage') AND ({node_scope_sql}){node_predicate}
        AND (?2 OR EXISTS(SELECT 1 FROM _fathomdb_vector_kinds vk WHERE vk.kind=n.kind))
        UNION ALL SELECT e.write_cursor,'edge_fact',1 FROM canonical_edges e
        WHERE e.body IS NOT NULL AND ({edge_scope_sql}){edge_predicate}"
    ))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(binds.iter()), |r| {
        Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?))
    })?;
    let mut incomplete = false;
    for row in rows {
        let (cursor, kind, edge) = row?;
        if !edge && !kind_is_vector_committable_on(tx, &kind) {
            continue;
        }
        if projection_physical_tuple_is_empty(tx, cursor)? {
            incomplete = true;
            continue;
        }
        let completion =
            member_completion(tx, cursor, &kind, edge, ProjectionRuntimeStateV1::Usable)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if completion != Completion::Complete {
            incomplete = true;
        }
    }
    Ok(incomplete)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn execute_vector_arm(
    tx: &rusqlite::Transaction<'_>,
    query_vector: Option<&[f32]>,
    vector_eligibility_degraded: bool,
    final_limit: usize,
    candidate_limit: usize,
    filter: Option<&SearchFilter>,
    view: FrozenView,
    now_param: Option<i64>,
    scope: &crate::scope::ScopePredicate,
    store_only_default_scope: bool,
    read_dependency_eligibility: &dyn Fn(&str, usize) -> String,
    explain: bool,
    stage_clock: crate::search_types::StageClock,
) -> Result<VectorArmOutput, SearchReaderError> {
    let Some(query_vector) = query_vector.filter(|_| !vector_eligibility_degraded) else {
        #[cfg(any(test, feature = "slice30-observer"))]
        crate::slice30_observer::not_run("vector_retrieval", "vector_unavailable_or_ineligible");
        return Ok(VectorArmOutput {
            hits: Vec::new(),
            cosines: HashMap::new(),
            phase1_bit_ms: 0.0,
            phase2_f32_ms: 0.0,
        });
    };
    #[cfg(test)]
    let rank_probe = crate::slice30_observer::rank_probe_route();
    #[cfg(any(test, feature = "slice30-observer"))]
    let vector_observation = crate::slice30_observer::span("vector_retrieval");
    let phase1_mark = stage_clock.start();
    let rowids: Vec<(i64, f64, Option<f64>)>;
    {
        #[cfg(any(test, feature = "slice30-observer"))]
        let sql_observation = crate::slice30_observer::span("vector_phase1_f32_sql");
        let candidate_limit = candidate_limit.max(final_limit).max(TOP_K_BIT_CANDIDATES);
        let hydration_target = final_limit.max(VECTOR_FUSION_POOL);
        let map_packed_err = |err: PackedVecError| match err {
            PackedVecError::Sqlite(e) => SearchReaderError::Sqlite(e),
            PackedVecError::InvalidDimension(_)
            | PackedVecError::InvalidInput(_)
            | PackedVecError::NonFiniteInput { .. }
            | PackedVecError::DimensionMismatch { .. } => {
                SearchReaderError::InvalidArgument(err.to_string())
            }
            PackedVecError::CorruptMeta(_)
            | PackedVecError::CorruptChunk { .. }
            | PackedVecError::CorruptEmbedding { .. }
            | PackedVecError::DuplicateRowId(_)
            | PackedVecError::NotFound(_) => {
                SearchReaderError::Evidence(crate::errors::EngineError::Storage)
            }
        };
        let needs_preselection = filter_needs_preselection(Some(tx), filter, &view.view)?;
        let scope_owned: Vec<&str> = if store_only_default_scope && scope.is_unscoped() {
            Vec::new()
        } else {
            scope.read_scopes().iter().map(String::as_str).collect()
        };
        let scopes_slice = if store_only_default_scope && scope.is_unscoped() {
            None
        } else {
            Some(scope_owned.as_slice())
        };

        let hits = if needs_preselection {
            let filter_ref = filter.expect("needs_preselection guarantees Some(filter)");
            let (pre_sql, pre_params) =
                build_vector_preselection_sql(Some(tx), filter_ref, &view.view, scope)?;
            let mut stmt = prepare_search_statement(tx, &pre_sql)?;
            let pre_rowids: Vec<i64> = stmt
                .query_map(rusqlite::params_from_iter(pre_params.iter()), |row| {
                    row.get::<_, i64>(0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let packed_filter = PackedSearchFilter {
                scopes: scopes_slice,
                kind: filter_ref.kind.as_deref(),
                source_type: filter_ref.source_type.as_deref(),
                created_after: filter_ref.created_after,
                status: filter_ref.status.as_deref(),
                include_superseded: view.view.include_superseded,
                include_inactive: view.view.include_inactive,
                include_out_of_window: view.view.include_out_of_window,
                edge_now: view.edge_now(),
                attr_predicates: &[],
            };
            PackedVectorStore::score_preselected_rowids_filtered_for_vector_arm(
                tx,
                &pre_rowids,
                &packed_filter,
                query_vector,
                candidate_limit,
                hydration_target,
                explain,
            )
            .map_err(map_packed_err)?
        } else {
            enum OwnedPackedAttr {
                Eq { key: String, val: String },
                NeString { key: String, excluded: String },
                InSet { key: String, values: Vec<String> },
            }
            let mut attr_owned: Vec<OwnedPackedAttr> = Vec::new();
            if let Some(f) = filter {
                for (name, value) in &f.attributes {
                    attr_owned.push(OwnedPackedAttr::Eq {
                        key: name.clone(),
                        val: encode_vector_attr_present(value),
                    });
                }
                for pred in &f.property_predicates {
                    match pred {
                        crate::properties::PropertyPredicate::Compare {
                            key,
                            op: PropertyComparisonOp::Eq,
                            value: value @ (PropertyValue::String(_) | PropertyValue::Bool(_)),
                        } => {
                            attr_owned.push(OwnedPackedAttr::Eq {
                                key: key.clone(),
                                val: encode_vector_property_attr(Some(value)),
                            });
                        }
                        crate::properties::PropertyPredicate::Compare {
                            key,
                            op: PropertyComparisonOp::Ne,
                            value: PropertyValue::Bool(b),
                        } => {
                            attr_owned.push(OwnedPackedAttr::Eq {
                                key: key.clone(),
                                val: encode_vector_property_attr(Some(&PropertyValue::Bool(!*b))),
                            });
                        }
                        crate::properties::PropertyPredicate::Compare {
                            key,
                            op: PropertyComparisonOp::Ne,
                            value: PropertyValue::String(s),
                        } => {
                            attr_owned.push(OwnedPackedAttr::NeString {
                                key: key.clone(),
                                excluded: encode_vector_attr_present(s),
                            });
                        }
                        crate::properties::PropertyPredicate::In { key, values }
                            if !values.is_empty()
                                && matches!(
                                    values[0],
                                    PropertyValue::String(_) | PropertyValue::Bool(_)
                                ) =>
                        {
                            let canon = crate::properties::canonicalize_in_values(values);
                            if canon.len() == 1 {
                                attr_owned.push(OwnedPackedAttr::Eq {
                                    key: key.clone(),
                                    val: encode_vector_property_attr(Some(&canon[0])),
                                });
                            } else {
                                let encoded: Vec<String> = canon
                                    .iter()
                                    .map(|v| encode_vector_property_attr(Some(v)))
                                    .collect();
                                attr_owned.push(OwnedPackedAttr::InSet {
                                    key: key.clone(),
                                    values: encoded,
                                });
                            }
                        }
                        _ => unreachable!(
                            "non-pushable property predicate must route through preselection"
                        ),
                    }
                }
            }
            let in_set_slices: Vec<Option<Vec<&str>>> = attr_owned
                .iter()
                .map(|item| match item {
                    OwnedPackedAttr::InSet { values, .. } => {
                        Some(values.iter().map(String::as_str).collect())
                    }
                    _ => None,
                })
                .collect();
            let attr_preds: Vec<PackedAttrPredicate<'_>> = attr_owned
                .iter()
                .enumerate()
                .map(|(idx, item)| match item {
                    OwnedPackedAttr::Eq { key, val } => {
                        PackedAttrPredicate::eq(key.as_str(), val.as_str())
                    }
                    OwnedPackedAttr::NeString { key, excluded } => {
                        PackedAttrPredicate::ne_with_prefix(
                            key.as_str(),
                            "\u{1}",
                            excluded.as_str(),
                        )
                    }
                    OwnedPackedAttr::InSet { key, .. } => PackedAttrPredicate::in_set(
                        key.as_str(),
                        in_set_slices[idx].as_deref().unwrap_or(&[]),
                    ),
                })
                .collect();
            let packed_filter = PackedSearchFilter {
                scopes: scopes_slice,
                kind: filter.and_then(|f| f.kind.as_deref()),
                source_type: filter.and_then(|f| f.source_type.as_deref()),
                created_after: filter.and_then(|f| f.created_after),
                status: filter.and_then(|f| f.status.as_deref()),
                include_superseded: view.view.include_superseded,
                include_inactive: view.view.include_inactive,
                include_out_of_window: view.view.include_out_of_window,
                edge_now: view.edge_now(),
                attr_predicates: attr_preds.as_slice(),
            };
            PackedVectorStore::search_filtered_for_vector_arm(
                tx,
                &packed_filter,
                query_vector,
                candidate_limit,
                hydration_target,
                explain,
            )
            .map_err(map_packed_err)?
        };
        rowids = hits
            .into_iter()
            .map(|h| (h.rowid, f64::from(h.l2_distance), h.cosine_distance))
            .collect();
        #[cfg(test)]
        if rank_probe.is_some() {
            let candidates: Vec<_> =
                rowids.iter().map(|(rowid, distance, _)| (rowid, distance.to_bits())).collect();
            crate::slice30_observer::record_rank_probe(
                "s50_vector_candidates",
                serde_json::json!(candidates),
            );
        }
        #[cfg(any(test, feature = "slice30-observer"))]
        sql_observation.counted_success(rowids.len());
    }
    let phase1_bit_ms = crate::search_types::StageClock::elapsed_ms(phase1_mark);
    let phase2_mark = stage_clock.start();
    #[cfg(any(test, feature = "slice30-observer"))]
    let hydration_observation = crate::slice30_observer::span("vector_hydration");
    let mut results = Vec::new();
    let mut cosines: HashMap<RecordKey, Option<f64>> = HashMap::new();
    let node_existence = view.view.existence_sql("canonical_nodes");
    let node_validity = view.validity_sql("canonical_nodes", 2);
    let node_eligibility = read_dependency_eligibility("canonical_nodes", 2);
    let node_scope_start = if now_param.is_some() { 3 } else { 2 };
    let (node_scope_sql, _) = scope.sql_clause("scope", node_scope_start);
    let mut node_stmt = prepare_search_statement(
        tx,
        &format!(
            "SELECT kind, body, logical_id, source_id, properties FROM canonical_nodes \
         WHERE write_cursor = ?1 AND {node_scope_sql}{node_existence}\
         {node_validity}{node_eligibility} LIMIT 1"
        ),
    )?;
    let mut edge_stmt = None;
    let single_scope = scope.single_read_scope();
    let read_node_row = |row: &rusqlite::Row<'_>| {
        Ok((
            row.get::<_, String>(0)?,
            search_body_from_row(row, 1, true)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            decode_properties_row_col(row, 4)?,
        ))
    };
    let read_edge_row = |row: &rusqlite::Row<'_>| {
        Ok((
            search_body_from_row(row, 0, true)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            decode_properties_row_col(row, 3)?,
        ))
    };
    for (rowid, score, cos_dist) in rowids {
        if results.len() >= final_limit.max(VECTOR_FUSION_POOL) {
            break;
        }
        let node_row = if let Some(scope_str) = single_scope {
            if let Some(now) = now_param {
                node_stmt
                    .query_row(rusqlite::params![rowid, now, scope_str], read_node_row)
                    .optional()?
            } else {
                node_stmt
                    .query_row(rusqlite::params![rowid, scope_str], read_node_row)
                    .optional()?
            }
        } else {
            let mut p = Vec::with_capacity(
                1 + usize::from(now_param.is_some()) + scope.read_scopes().len(),
            );
            p.push(rusqlite::types::Value::Integer(rowid));
            if let Some(now) = now_param {
                p.push(rusqlite::types::Value::Integer(now));
            }
            scope.push_values(&mut p);
            node_stmt.query_row(rusqlite::params_from_iter(p.iter()), read_node_row).optional()?
        };
        if let Some((kind, body, logical_id, source_id, properties)) = node_row {
            let id = derive_stable_id(logical_id.as_deref(), &body);
            let hit = FusionHit {
                ownership: FusionOwnership::CanonicalNode,
                hit: SearchHit {
                    id,
                    write_cursor: rowid as u64,
                    kind,
                    body,
                    score,
                    branch: SoftFallbackBranch::Vector,
                    source_id,
                    ce_score: None,
                    properties,
                },
            };
            if explain {
                cosines
                    .entry(hit.key())
                    .or_insert_with(|| cosine_similarity_from_distance(cos_dist));
            }
            results.push(hit);
        } else {
            let stmt = match edge_stmt.as_mut() {
                Some(stmt) => stmt,
                None => {
                    let edge_existence = view.view.edge_existence_sql("canonical_edges");
                    let edge_validity =
                        edge_validity_sql_for_view("canonical_edges", 2, &view.view);
                    let edge_eligibility = read_dependency_eligibility("canonical_edges", 2);
                    let (edge_scope_sql, _) = scope.sql_clause("scope", 3);
                    let prepared = prepare_search_statement(
                        tx,
                        &format!(
                            "SELECT body, logical_id, source_id, properties FROM canonical_edges \
                             WHERE write_cursor = ?1 AND {edge_scope_sql} AND body IS NOT NULL{edge_existence}\
                             {edge_validity}{edge_eligibility} LIMIT 1"
                        ),
                    )?;
                    edge_stmt.insert(prepared)
                }
            };
            let edge_row = if let Some(scope_str) = single_scope {
                stmt.query_row(rusqlite::params![rowid, view.edge_now(), scope_str], read_edge_row)
                    .optional()?
            } else {
                let mut edge_params = vec![
                    rusqlite::types::Value::Integer(rowid),
                    rusqlite::types::Value::Integer(view.edge_now()),
                ];
                scope.push_values(&mut edge_params);
                stmt.query_row(rusqlite::params_from_iter(edge_params.iter()), read_edge_row)
                    .optional()?
            };
            if let Some((body, logical_id, source_id, properties)) = edge_row {
                let id = derive_stable_id(logical_id.as_deref(), &body);
                let hit = FusionHit {
                    ownership: FusionOwnership::CanonicalEdge,
                    hit: SearchHit {
                        id,
                        write_cursor: rowid as u64,
                        kind: "edge_fact".to_string(),
                        body,
                        score,
                        branch: SoftFallbackBranch::TextEdge,
                        source_id,
                        ce_score: None,
                        properties,
                    },
                };
                if explain {
                    cosines
                        .entry(hit.key())
                        .or_insert_with(|| cosine_similarity_from_distance(cos_dist));
                }
                results.push(hit);
            }
        }
    }
    #[cfg(any(test, feature = "slice30-observer"))]
    {
        hydration_observation.counted_success(results.len());
        vector_observation.counted_success(results.len());
    }
    let phase2_f32_ms = crate::search_types::StageClock::elapsed_ms(phase2_mark);
    Ok(VectorArmOutput { hits: results, cosines, phase1_bit_ms, phase2_f32_ms })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn detect_vector_soft_fallback(
    tx: &Connection,
    compiled: &CompiledQuery,
    query_vector: Option<&[f32]>,
    vector_eligibility_degraded: bool,
    vector_rows_visible: bool,
    has_vector_kinds: bool,
    include_superseded: bool,
    include_inactive: bool,
    scope: &crate::scope::ScopePredicate,
) -> rusqlite::Result<Option<SoftFallback>> {
    #[cfg(any(test, feature = "slice30-observer"))]
    let observation = crate::slice30_observer::span("source_fallback_selection");
    #[cfg(any(test, feature = "slice30-observer"))]
    let mut probe_attempted = false;
    let selected = if vector_eligibility_degraded {
        Some(SoftFallback { branch: SoftFallbackBranch::Vector })
    } else if query_vector.is_some() && !vector_rows_visible && has_vector_kinds {
        #[cfg(any(test, feature = "slice30-observer"))]
        {
            probe_attempted = true;
        }
        let mut params = vec![rusqlite::types::Value::Text(compiled.match_expression.clone())];
        let mut scope_sql = String::new();
        scope.append_sql_values("cn.scope", &mut scope_sql, &mut params);
        let mut visibility_sql = String::new();
        if !include_superseded {
            visibility_sql.push_str(" AND cn.superseded_at IS NULL");
        }
        if !include_inactive {
            visibility_sql.push_str(" AND cn.state = 'active'");
        }
        let sql = format!(
            "SELECT 1
             FROM search_index
             JOIN canonical_nodes cn ON cn.write_cursor = search_index.write_cursor
             JOIN _fathomdb_vector_kinds ON _fathomdb_vector_kinds.kind = search_index.kind
             LEFT JOIN _fathomdb_projection_terminal
               ON _fathomdb_projection_terminal.write_cursor = search_index.write_cursor
             WHERE search_index MATCH ?1
              AND {scope_sql}{visibility_sql}
              AND _fathomdb_projection_terminal.write_cursor IS NULL
             LIMIT 1"
        );
        tx.query_row(&sql, rusqlite::params_from_iter(params.iter()), |_row| {
            Ok(SoftFallback { branch: SoftFallbackBranch::Vector })
        })
        .optional()?
    } else {
        None
    };
    #[cfg(any(test, feature = "slice30-observer"))]
    observation.boolean_result(&Ok::<bool, rusqlite::Error>(selected.is_some()), probe_attempted);
    Ok(selected)
}

#[cfg(test)]
#[test]
fn cosine_similarity_from_distance_contract_and_sqlite_vec_truth_table() {
    // 1. Pure helper edge cases
    assert_eq!(cosine_similarity_from_distance(Some(0.0)), Some(1.0));
    let zero = cosine_similarity_from_distance(Some(1.0)).unwrap();
    assert_eq!(zero, 0.0);
    assert!(!zero.is_sign_negative(), "1.0 - 1.0 must normalize to +0.0");
    assert_eq!(cosine_similarity_from_distance(Some(2.0)), Some(-1.0));
    assert_eq!(cosine_similarity_from_distance(Some(-0.0001)), Some(1.0));
    assert_eq!(cosine_similarity_from_distance(Some(2.0001)), Some(-1.0));
    assert_eq!(cosine_similarity_from_distance(None), None);
    assert_eq!(cosine_similarity_from_distance(Some(f64::NAN)), None);
    assert_eq!(cosine_similarity_from_distance(Some(f64::INFINITY)), None);
    assert_eq!(cosine_similarity_from_distance(Some(f64::NEG_INFINITY)), None);

    // 2. Direct fathomdb-vector-simd cosine_distance_f32_le_bytes truth table
    let query_cos = |a: &[f32], b: &[f32]| -> Option<f64> {
        let a_bytes = crate::vector_storage::encode_vector_blob(a);
        let raw = fathomdb_vector_simd::cosine_distance_f32_le_bytes(&a_bytes, b);
        cosine_similarity_from_distance(raw)
    };

    // Identical unit vectors -> ~1.0
    let ident = query_cos(
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )
    .unwrap();
    assert!((ident - 1.0).abs() < 1e-6, "identical: {ident}");

    // Orthogonal vectors -> +0.0 (never -0.0)
    let ortho = query_cos(
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )
    .unwrap();
    assert!(ortho.abs() < 1e-6, "orthogonal: {ortho}");
    if ortho == 0.0 {
        assert!(!ortho.is_sign_negative(), "orthogonal zero must be +0.0");
    }

    // Opposite vectors -> ~-1.0
    let opp = query_cos(
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[-1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )
    .unwrap();
    assert!((opp + 1.0).abs() < 1e-6, "opposite: {opp}");

    // Non-unit-norm scaled vectors -> ~1.0
    let scaled = query_cos(
        &[3.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[6.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    )
    .unwrap();
    assert!((scaled - 1.0).abs() < 1e-6, "scaled non-unit: {scaled}");

    // Zero-norm stored or query vector -> None (never NaN, never 0.0)
    assert_eq!(query_cos(&[0.0; 8], &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]), None);
    assert_eq!(query_cos(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], &[0.0; 8]), None);
    assert_eq!(query_cos(&[0.0; 8], &[0.0; 8]), None);
}

#[test]
fn vector_arm_phase1_respects_candidate_limit_above_top_k_bit_candidates() {
    use crate::packed_vector::PackedVecItem;
    use crate::scope::ScopePredicate;
    use crate::temporal::ReadView;

    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut conn = Connection::open_in_memory().unwrap();
    fathomdb_schema::migrate(&conn).unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob)
         VALUES('default', 'test-embed', 'rev1', 4, NULL, 256, 'bin1_f32', NULL)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_vector_kinds(kind, profile, created_at) VALUES('note', 'default', 1000)",
        [],
    )
    .unwrap();

    let count = TOP_K_BIT_CANDIDATES + 28; // 220 > 192
    let mut vecs: Vec<[f32; 4]> = Vec::with_capacity(count);
    for i in 0..count {
        let cursor = (i + 1) as i64;
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, scope, kind, row_kind, logical_id, body, state)
             VALUES(?1, '', 'note', 'leaf', ?2, ?3, 'active')",
            rusqlite::params![cursor, format!("n-{cursor}"), format!("body {cursor}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES(?1, 'note', ?1)",
            [cursor],
        )
        .unwrap();
        vecs.push([1.0, (i as f32) * 0.001, 0.0, 0.0]);
    }
    let items: Vec<PackedVecItem<'_>> = (0..count)
        .map(|i| PackedVecItem {
            rowid: (i + 1) as i64,
            vector: &vecs[i],
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 1000,
            status: "",
            attrs: &[],
        })
        .collect();
    PackedVectorStore::upsert_batch_with_source_type_on_conn(&conn, "", "note", "article", &items)
        .unwrap();

    let tx = conn.transaction().unwrap();
    let out = match execute_vector_arm(
        &tx,
        Some(&[1.0, 0.0, 0.0, 0.0]),
        false,
        count,
        count,
        None,
        FrozenView { view: ReadView::default(), now: Some(1000), edge_now: 1000 },
        Some(1000),
        &ScopePredicate::unscoped(),
        true,
        &|_, _| String::new(),
        false,
        crate::search_types::StageClock::new(false),
    ) {
        Ok(out) => out,
        Err(_) => panic!("execute_vector_arm failed"),
    };
    assert_eq!(
        out.hits.len(),
        count,
        "Phase-1 shortlist must honor candidate_limit ({count}) > TOP_K_BIT_CANDIDATES ({TOP_K_BIT_CANDIDATES})"
    );
}

#[cfg(test)]
#[test]
fn s58_ext_p2_05_sq8_prunes_f32_lookups_and_preserves_fusion_pool_prefix() {
    use crate::packed_vector::{PackedVecItem, QuantMode};
    use crate::scope::ScopePredicate;
    use crate::temporal::ReadView;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE canonical_nodes(
            write_cursor INTEGER PRIMARY KEY,
            scope TEXT NOT NULL,
            kind TEXT NOT NULL,
            body TEXT NOT NULL,
            logical_id TEXT,
            source_id TEXT,
            properties TEXT,
            state TEXT NOT NULL DEFAULT 'active',
            superseded_at INTEGER,
            valid_from INTEGER,
            valid_until INTEGER
         );
         CREATE TABLE canonical_edges(
            write_cursor INTEGER PRIMARY KEY,
            scope TEXT NOT NULL,
            kind TEXT NOT NULL,
            body TEXT,
            logical_id TEXT,
            source_id TEXT,
            properties TEXT,
            state TEXT NOT NULL DEFAULT 'active',
            superseded_at INTEGER,
            valid_from INTEGER,
            valid_until INTEGER
         );
         CREATE TABLE _fathomdb_vector_rows(rowid INTEGER PRIMARY KEY, kind TEXT, write_cursor INTEGER);",
    )
    .unwrap();
    PackedVectorStore::init_test_schema(&conn, 8, 64, QuantMode::Bin1Sq8F32).unwrap();

    let count = 220usize;
    let mut vecs = Vec::with_capacity(count);
    for i in 0..count {
        let cursor = (i + 1) as i64;
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, scope, kind, body) VALUES(?1, '', 'note', ?2)",
            rusqlite::params![cursor, format!("body-{i}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES(?1, 'note', ?1)",
            [cursor],
        )
        .unwrap();
        vecs.push([1.0, (i as f32) * 0.01, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }
    let items: Vec<PackedVecItem<'_>> = (0..count)
        .map(|i| PackedVecItem {
            rowid: (i + 1) as i64,
            vector: &vecs[i],
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 1000,
            status: "",
            attrs: &[],
        })
        .collect();
    PackedVectorStore::upsert_batch_with_source_type_on_conn(&conn, "", "note", "article", &items)
        .unwrap();

    let f32_lookups = Arc::new(AtomicUsize::new(0));
    let f32_lookups_cb = Arc::clone(&f32_lookups);
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
        Some(move |event: rusqlite::trace::TraceEvent<'_>| {
            if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event {
                if sql.contains("_fathomdb_vector_f32") {
                    f32_lookups_cb.fetch_add(1, Ordering::Relaxed);
                }
            }
        }),
    )
    .unwrap();

    let query = [1.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let mut run_arm = |final_limit: usize| {
        f32_lookups.store(0, Ordering::Relaxed);
        let tx = conn.transaction().unwrap();
        let out = execute_vector_arm(
            &tx,
            Some(&query),
            false,
            final_limit,
            TOP_K_BIT_CANDIDATES,
            None,
            FrozenView { view: ReadView::default(), now: Some(1000), edge_now: 1000 },
            Some(1000),
            &ScopePredicate::unscoped(),
            true,
            &|_, _| String::new(),
            false,
            crate::search_types::StageClock::new(false),
        )
        .unwrap_or_else(|_| panic!("execute_vector_arm failed"));
        let lookups = f32_lookups.load(Ordering::Relaxed);
        (out.hits.into_iter().map(|h| h.write_cursor).collect::<Vec<_>>(), lookups)
    };

    let (hits_5, lookups_5) = run_arm(5);
    let (hits_10, lookups_10) = run_arm(10);

    let expected_sq8_keep = VECTOR_FUSION_POOL * 4;
    assert!(
        lookups_5 <= expected_sq8_keep,
        "EXT-P2-05: Bin1Sq8F32 full-precision _fathomdb_vector_f32 lookups ({lookups_5}) must be bounded by sq8_keep ({expected_sq8_keep} << {TOP_K_BIT_CANDIDATES})"
    );
    assert_eq!(
        lookups_5, lookups_10,
        "EXT-P2-05: limit=5 and limit=10 must share identical VECTOR_FUSION_POOL={VECTOR_FUSION_POOL} hydration target"
    );
    assert_eq!(hits_5.len(), VECTOR_FUSION_POOL);
    assert_eq!(
        hits_5, hits_10,
        "EXT-P2-05: limit=5 must preserve strict prefix stability with limit=10"
    );
    assert_eq!(&hits_5[..5], &[1, 2, 3, 4, 5], "EXT-P2-05: top-5 exactness must hold");
}

#[cfg(test)]
#[test]
fn slice75_whitebox_path_a_inset_pushdown_fires_without_cpv_fallback() {
    use crate::packed_vector::PackedVecItem;
    use crate::properties::{PropertyPredicate, PropertyValue};
    use crate::scope::ScopePredicate;
    use crate::temporal::ReadView;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let _ = crate::runtime_configuration::configure_runtime(
        crate::runtime_configuration::RuntimeSqliteMode::Performance,
    );
    let mut conn = Connection::open_in_memory().unwrap();
    fathomdb_schema::migrate(&conn).unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob)
         VALUES('default', 'test-embed', 'rev1', 4, NULL, 256, 'bin1_f32', NULL)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_vector_kinds(kind, profile, created_at) VALUES('note', 'default', 1000)",
        [],
    )
    .unwrap();

    // Seed 6 rows covering Schema 41 typed-attr sentinels:
    // 1: String(""), 2: String("alpha"), 3: String("beta"), 4: Int(0), 5: Bool(false), 6: missing.
    let attr_values: [Option<PropertyValue>; 6] = [
        Some(PropertyValue::String(String::new())),
        Some(PropertyValue::String("alpha".into())),
        Some(PropertyValue::String("beta".into())),
        Some(PropertyValue::Int(0)),
        Some(PropertyValue::Bool(false)),
        None,
    ];
    let encoded_attrs: Vec<Option<String>> = attr_values
        .iter()
        .map(|opt| opt.as_ref().map(|v| encode_vector_property_attr(Some(v))))
        .collect();
    let vecs: Vec<[f32; 4]> = (0..6).map(|i| [1.0, (i as f32) * 0.01, 0.0, 0.0]).collect();
    for i in 0..6usize {
        let cursor = (i + 1) as i64;
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, scope, kind, row_kind, logical_id, body, state)
             VALUES(?1, '', 'note', 'leaf', ?2, ?3, 'active')",
            rusqlite::params![cursor, format!("n-{cursor}"), format!("body {cursor}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES(?1, 'note', ?1)",
            [cursor],
        )
        .unwrap();
    }
    let attr_slices: Vec<Vec<(&str, &str)>> = encoded_attrs
        .iter()
        .map(|enc| enc.as_deref().map(|s| vec![("tag", s)]).unwrap_or_default())
        .collect();
    let items: Vec<PackedVecItem<'_>> = (0..6usize)
        .map(|i| PackedVecItem {
            rowid: (i + 1) as i64,
            vector: &vecs[i],
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 1000,
            status: "",
            attrs: attr_slices[i].as_slice(),
        })
        .collect();
    PackedVectorStore::upsert_batch_with_source_type_on_conn(&conn, "", "note", "article", &items)
        .unwrap();

    let packed_attr_queries = Arc::new(AtomicUsize::new(0));
    let cpv_queries = Arc::new(AtomicUsize::new(0));
    let pa_cb = Arc::clone(&packed_attr_queries);
    let cpv_cb = Arc::clone(&cpv_queries);
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
        Some(move |event: rusqlite::trace::TraceEvent<'_>| {
            if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event {
                if sql.contains("_fathomdb_vector_chunk_attrs") {
                    pa_cb.fetch_add(1, Ordering::Relaxed);
                }
                if sql.contains("canonical_property_values") {
                    cpv_cb.fetch_add(1, Ordering::Relaxed);
                }
            }
        }),
    )
    .unwrap();

    let filter = SearchFilter {
        kind: Some("note".into()),
        property_predicates: vec![PropertyPredicate::in_list(
            "tag",
            vec![PropertyValue::String(String::new()), PropertyValue::String("alpha".into())],
        )],
        ..SearchFilter::default()
    };
    let tx = conn.transaction().unwrap();
    let out = execute_vector_arm(
        &tx,
        Some(&[1.0, 0.0, 0.0, 0.0]),
        false,
        10,
        TOP_K_BIT_CANDIDATES,
        Some(&filter),
        FrozenView { view: ReadView::default(), now: Some(1000), edge_now: 1000 },
        Some(1000),
        &ScopePredicate::unscoped(),
        true,
        &|_, _| String::new(),
        false,
        crate::search_types::StageClock::new(false),
    )
    .unwrap_or_else(|_| panic!("execute_vector_arm failed"));

    let mut matched: Vec<u64> = out.hits.into_iter().map(|h| h.write_cursor).collect();
    matched.sort_unstable();
    assert_eq!(
        matched,
        vec![1, 2],
        "Path A PackedAttrOp::InSet must match exact String('') and String('alpha') rows and reject Int(0)/Bool(false)/missing"
    );
    assert!(
        packed_attr_queries.load(Ordering::Relaxed) > 0,
        "white-box proof: Path A _fathomdb_vector_chunk_attrs pushdown must have fired"
    );
    assert_eq!(
        cpv_queries.load(Ordering::Relaxed),
        0,
        "white-box proof: Path A pushdown must NOT fall back to canonical_property_values SQL"
    );
}
