use rusqlite::types::Value;
use rusqlite::{Connection, ToSql};

use crate::dependency_closure;
use crate::filter::{self, SearchFilter};
use crate::scope::ScopePredicate;
use crate::search::SearchReaderError;
use crate::temporal::{edge_validity_sql_for_view, FrozenView};
use crate::{GroupingSourceDiagnostics, GroupingStageDiagnostics};

use super::arena::{Arena, PhysicalIdentity};
use super::keys::Declarations;
use super::{bound_error, CollapseOptions};

const OBSERVATIONS: u64 = 100_000;

pub(crate) struct LexicalInput<'a> {
    pub(crate) expression: &'a str,
    pub(crate) filter: Option<&'a SearchFilter>,
    pub(crate) view: FrozenView,
    pub(crate) scope: &'a ScopePredicate,
    pub(crate) options: &'a CollapseOptions,
}

pub(crate) fn body_sources(
    connection: &Connection,
    input: &LexicalInput<'_>,
    declarations: &Declarations,
    arena: &mut Arena,
    sources: &mut Vec<GroupingSourceDiagnostics>,
    stages: &mut Vec<GroupingStageDiagnostics>,
) -> Result<(), SearchReaderError> {
    preflight(input)?;
    let mut params = vec![Value::Null, Value::Integer(input.view.edge_now())];
    let mut scope = String::new();
    input.scope.append_sql_values("+cn.scope", &mut scope, &mut params);
    let scope = if input.scope.is_unscoped() {
        format!(" AND ({scope} OR cn.write_cursor IS NULL)")
    } else {
        format!(" AND {scope} AND cn.source_id IS NOT NULL")
    };
    let filter = filter::append_node_eligibility_sql_view(
        connection,
        input.filter,
        "cn",
        &mut params,
        &input.view.view,
    )?;
    let existence = input.view.view.ownerless_existence_sql("cn");
    let validity = input.view.validity_sql("cn", 2);
    let dependency = dependency_closure::read_eligibility_sql(
        "cn",
        false,
        false,
        input.view.view.include_out_of_window,
        2,
    );
    let owned = "cn.write_cursor IS NOT NULL";
    let sql = format!(
        "SELECT search_index.write_cursor,search_index.rowid,bm25(search_index),{owned} AS owned, \
         search_index.body,search_index.kind,cn.write_cursor IS NULL OR search_index.body IS cn.body, \
         cn.write_cursor IS NULL OR search_index.kind IS cn.kind \
         FROM search_index LEFT JOIN canonical_nodes cn ON cn.write_cursor=search_index.write_cursor \
         WHERE search_index MATCH ?1 AND ?2 IS NOT NULL {scope}{existence}{validity}{dependency}{filter} \
         ORDER BY bm25(search_index),COALESCE(cn.scope,''),CASE WHEN {owned} THEN 0 ELSE 2 END, \
         CASE WHEN {owned} THEN search_index.write_cursor ELSE search_index.rowid END"
    );
    drop(scope);
    drop(filter);
    drop(existence);
    drop(validity);
    drop(dependency);
    collect(
        connection,
        input,
        declarations,
        arena,
        1,
        "node_fts",
        0,
        &sql,
        sql.capacity(),
        &params,
        params.capacity(),
        sources,
        stages,
    )?;
    drop(sql);
    drop(params);

    let mut params = vec![Value::Null, Value::Integer(input.view.edge_now())];
    let mut scope = String::new();
    input.scope.append_sql_values("+ce.scope", &mut scope, &mut params);
    let filter = filter::append_edge_eligibility_sql(input.filter, "ce", &mut params);
    let existence = input.view.view.edge_existence_sql("ce");
    let validity = edge_validity_sql_for_view("ce", 2, &input.view.view);
    let dependency = dependency_closure::read_eligibility_sql(
        "ce",
        false,
        false,
        input.view.view.include_out_of_window,
        2,
    );
    let sql = format!(
        "SELECT sei.write_cursor,sei.rowid,bm25(search_index_edges),1,sei.body,sei.kind,sei.body IS ce.body,sei.kind IS ce.kind \
         FROM search_index_edges sei CROSS JOIN canonical_edges ce ON ce.write_cursor=sei.write_cursor \
         WHERE search_index_edges MATCH ?1 AND ?2 IS NOT NULL AND {scope}{existence}{validity}{dependency}{filter} \
         ORDER BY bm25(search_index_edges),ce.scope,sei.write_cursor"
    );
    drop(scope);
    drop(filter);
    drop(existence);
    drop(validity);
    drop(dependency);
    collect(
        connection,
        input,
        declarations,
        arena,
        2,
        "edge_fts",
        0,
        &sql,
        sql.capacity(),
        &params,
        params.capacity(),
        sources,
        stages,
    )?;
    Ok(())
}

pub(crate) fn sql_params_working_bytes(
    sql_capacity: usize,
    params_capacity: usize,
    params: &[Value],
) -> Option<usize> {
    let params_vec = params_capacity.checked_mul(std::mem::size_of::<Value>())?;
    let mut heap = sql_capacity.checked_add(params_vec)?;
    for value in params {
        let extra = match value {
            Value::Text(text) => text.capacity(),
            Value::Blob(blob) => blob.capacity(),
            _ => 0,
        };
        heap = heap.checked_add(extra)?;
    }
    Some(heap)
}

#[allow(clippy::too_many_arguments)]
fn collect(
    connection: &Connection,
    input: &LexicalInput<'_>,
    declarations: &Declarations,
    arena: &mut Arena,
    source: usize,
    name: &str,
    expression_index: usize,
    sql: &str,
    sql_capacity: usize,
    params: &[Value],
    params_capacity: usize,
    sources: &mut Vec<GroupingSourceDiagnostics>,
    stages: &mut Vec<GroupingStageDiagnostics>,
) -> Result<(), SearchReaderError> {
    let working = sql_params_working_bytes(sql_capacity, params_capacity, params)
        .ok_or_else(bound_error)
        .map_err(SearchReaderError::Evidence)?;
    if working > 16_384 {
        return Err(SearchReaderError::Evidence(bound_error()));
    }
    let mut query = connection.prepare(sql)?;
    let expression: &dyn ToSql = &input.expression;
    let mut rows = query.query(rusqlite::params_from_iter(params.iter().enumerate().map(
        |(index, value)| {
            if index == expression_index {
                expression
            } else {
                value as &dyn ToSql
            }
        },
    )))?;
    let mut observations = 0;
    let mut complete = false;
    while observations < OBSERVATIONS {
        let Some(row) = rows.next()? else {
            complete = true;
            break;
        };
        observations += 1;
        let cursor: i64 = row.get(0)?;
        let rowid: i64 = row.get(1)?;
        let metric: f64 = row.get(2)?;
        let owned: bool = row.get(3)?;
        row.get_ref(4)?.as_str().map_err(|_| rusqlite::Error::InvalidQuery)?;
        row.get_ref(5)?.as_str().map_err(|_| rusqlite::Error::InvalidQuery)?;
        if !row.get::<_, bool>(6)? || !row.get::<_, bool>(7)? || (owned && cursor <= 0) {
            return Err(rusqlite::Error::InvalidQuery.into());
        }
        let identity = PhysicalIdentity {
            class: if source == 2 {
                1
            } else if owned {
                0
            } else {
                2
            },
            locator: if owned || source == 2 { cursor } else { rowid },
        };
        declarations
            .with_value(connection, input.options, identity, |scope, value| {
                arena.offer_scalar(source, 256, identity, scope, value, metric).map(|_| ())
            })
            .map_err(SearchReaderError::Evidence)?;
    }
    let retained = arena.records(source).count() as u32;
    let groups = arena.source_groups(source) as u32;
    sources.push(GroupingSourceDiagnostics {
        source: name.into(),
        eligible_observations: Some(observations),
        retained_candidates: retained,
        resident_groups: groups,
        domain_complete: complete,
        stop_reason: if complete { "domain_end".into() } else { "observation_budget".into() },
    });
    stages.push(GroupingStageDiagnostics {
        stage: name.into(),
        considered: Some(observations),
        retained,
        resident_groups: groups,
        pruned: Some(observations - u64::from(retained)),
    });
    Ok(())
}

pub(crate) fn preflight(input: &LexicalInput<'_>) -> Result<(), SearchReaderError> {
    working_bound(input).map(|_| ())
}

fn add_predicate_working_bound(
    predicate: &crate::PropertyPredicate,
    size: &mut usize,
) -> Result<(), SearchReaderError> {
    match predicate {
        crate::PropertyPredicate::Compare { key, value, .. } => {
            let scalar = match value {
                crate::PropertyValue::String(s) => s.len(),
                _ => 32,
            };
            *size = size
                .checked_add(key.len().saturating_add(scalar).saturating_add(1024))
                .ok_or_else(bound_error)
                .map_err(SearchReaderError::Evidence)?;
        }
        crate::PropertyPredicate::In { key, values } => {
            let mut scalar_sum = 0usize;
            for value in values {
                let s = match value {
                    crate::PropertyValue::String(v) => v.len(),
                    _ => 32,
                };
                scalar_sum = scalar_sum
                    .checked_add(s)
                    .ok_or_else(bound_error)
                    .map_err(SearchReaderError::Evidence)?;
            }
            *size = size
                .checked_add(key.len().saturating_add(scalar_sum).saturating_add(1024))
                .ok_or_else(bound_error)
                .map_err(SearchReaderError::Evidence)?;
        }
        crate::PropertyPredicate::And(children) | crate::PropertyPredicate::Or(children) => {
            *size = size
                .checked_add(256)
                .ok_or_else(bound_error)
                .map_err(SearchReaderError::Evidence)?;
            for child in children {
                add_predicate_working_bound(child, size)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn working_bound(input: &LexicalInput<'_>) -> Result<usize, SearchReaderError> {
    let mut size = input.scope.read_scopes().iter().map(|scope| scope.len() + 64).sum::<usize>();
    if let Some(filter) = input.filter {
        for value in [&filter.kind, &filter.source_type, &filter.status].into_iter().flatten() {
            size = size
                .checked_add(value.len() + 256)
                .ok_or_else(bound_error)
                .map_err(SearchReaderError::Evidence)?;
        }
        for (key, value) in &filter.attributes {
            size = size
                .checked_add(key.len() + value.len() + 512)
                .ok_or_else(bound_error)
                .map_err(SearchReaderError::Evidence)?;
        }
        for predicate in &filter.property_predicates {
            add_predicate_working_bound(predicate, &mut size)?;
        }
    }
    // Eight copies cover simultaneous SQL/parameter construction, including filter-group
    // temporaries. Static clauses and parameter/header growth consume the fixed base.
    let upper = size
        .checked_mul(8)
        .and_then(|size| size.checked_add(8192))
        .ok_or_else(|| SearchReaderError::Evidence(bound_error()))?;
    if upper > 49152 {
        return Err(SearchReaderError::Evidence(bound_error()));
    }
    Ok(upper)
}

pub(crate) fn property_source(
    connection: &Connection,
    input: &LexicalInput<'_>,
    declarations: &Declarations,
    name: &str,
    arena: &mut Arena,
    sources: &mut Vec<GroupingSourceDiagnostics>,
    stages: &mut Vec<GroupingStageDiagnostics>,
) -> Result<(), SearchReaderError> {
    use rusqlite::OptionalExtension;
    preflight(input)?;
    if name.len() > 4096 {
        return Err(SearchReaderError::Evidence(bound_error()));
    }
    let declared=connection.query_row("SELECT roles,fts_tokenizer IS NOT NULL FROM _fathomdb_projection_registry WHERE entity_class='node' AND name=?1",[name],|row| {
        let roles=row.get_ref(0)?.as_str()?;
        Ok(roles.split(',').any(|role|role.trim()=="searchable") && row.get::<_,bool>(1)?)
    }).optional()?.unwrap_or(false);
    if !declared {
        return Err(SearchReaderError::InvalidFilter(
            "projected search requires a declared property FTS field".into(),
        ));
    }
    if let Some(filter) = input.filter {
        crate::filter::validate_filter_attributes_on_snapshot(connection, filter)?;
    }
    let mut params =
        vec![Value::Text(name.into()), Value::Null, Value::Integer(input.view.edge_now())];
    let mut scope = String::new();
    input.scope.append_sql_values("n.scope", &mut scope, &mut params);
    let existence = input.view.node_sql("n", 3);
    let dependency = dependency_closure::read_eligibility_sql(
        "n",
        false,
        false,
        input.view.view.include_out_of_window,
        3,
    );
    let filter = filter::append_node_eligibility_sql_view(
        connection,
        input.filter,
        "n",
        &mut params,
        &input.view.view,
    )?;
    let sql=format!("SELECT p.write_cursor,p.rowid,bm25(property_search_index),1,n.body,n.kind,1,1 FROM property_search_index p CROSS JOIN canonical_nodes n ON n.write_cursor=p.write_cursor WHERE p.attr_name=?1 AND property_search_index MATCH ?2 AND ?3 IS NOT NULL AND {scope}{existence}{dependency}{filter} ORDER BY bm25(property_search_index),n.scope,p.write_cursor,p.rowid");
    drop(scope);
    drop(existence);
    drop(dependency);
    drop(filter);
    collect(
        connection,
        input,
        declarations,
        arena,
        3,
        "property_fts",
        1,
        &sql,
        sql.capacity(),
        &params,
        params.capacity(),
        sources,
        stages,
    )
}
