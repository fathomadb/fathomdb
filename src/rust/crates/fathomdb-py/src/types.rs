use super::*;

// Shared native carriers and conversions.

fn prop_err(
    as_filter: bool,
    field: Option<&'static str>,
    reason: &'static str,
    filter_msg: &'static str,
) -> PyErr {
    if as_filter {
        InvalidFilterError::new_err(filter_msg)
    } else {
        write_validation_py_err(field, reason)
    }
}

pub(super) fn py_property_value_to_rust(
    value: &Bound<'_, PyAny>,
    as_filter: bool,
) -> PyResult<RustPropertyValue> {
    // Check `PyBool` BEFORE `PyInt` because Python `bool` subclasses `int`.
    if value.is_instance_of::<PyBool>() {
        return Ok(RustPropertyValue::Bool(value.extract::<bool>()?));
    }
    if value.is_instance_of::<PyInt>() {
        return value.extract::<i64>().map(RustPropertyValue::Int).map_err(|_| {
            prop_err(
                as_filter,
                Some("properties"),
                "int_out_of_range",
                "integer property value out of signed 64-bit range",
            )
        });
    }
    if value.is_instance_of::<pyo3::types::PyFloat>() {
        let f = value.extract::<f64>()?;
        if !f.is_finite() {
            return Err(prop_err(
                as_filter,
                Some("properties"),
                "non_finite_float",
                "float property value must be finite",
            ));
        }
        let f = if f == 0.0 { 0.0 } else { f };
        return Ok(RustPropertyValue::Float(f));
    }
    if value.is_instance_of::<pyo3::types::PyString>() {
        let s = extract_validated_str(value)?;
        if s.contains('\x1e') {
            return Err(prop_err(
                as_filter,
                Some("properties"),
                "record_separator_in_value",
                "property string value must not contain record separator bytes",
            ));
        }
        return Ok(RustPropertyValue::String(s));
    }
    Err(prop_err(
        as_filter,
        Some("properties"),
        "invalid_property_value_type",
        "property value must be str, int, float, or bool",
    ))
}

pub(super) fn py_property_map_to_rust(
    value: Option<Bound<'_, PyAny>>,
) -> PyResult<Option<RustPropertyMap>> {
    let Some(val) = value else {
        return Ok(None);
    };
    if val.is_none() {
        return Ok(None);
    }
    let dict = val
        .cast::<PyDict>()
        .map_err(|_| write_validation_py_err(Some("properties"), "expected_dict_or_none"))?;
    let mut map = RustPropertyMap::new();
    for (k, v) in dict.iter() {
        if !k.is_instance_of::<pyo3::types::PyString>() {
            return Err(write_validation_py_err(Some("properties"), "key_must_be_str"));
        }
        let key = extract_validated_str(&k)?;
        if key.is_empty() {
            return Err(write_validation_py_err(Some("properties"), "empty_property_key"));
        }
        if key.contains('\x1e') {
            return Err(write_validation_py_err(Some("properties"), "record_separator_in_key"));
        }
        let prop_val = py_property_value_to_rust(&v, false)?;
        map.insert(key, prop_val);
    }
    if map.is_empty() {
        Ok(None)
    } else {
        Ok(Some(map))
    }
}

pub(super) fn rust_property_map_to_py<'py>(
    py: Python<'py>,
    props: Option<&RustPropertyMap>,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some(map) = props else {
        return Ok(None);
    };
    if map.is_empty() {
        return Ok(None);
    }
    let dict = PyDict::new(py);
    for (k, v) in map {
        match v {
            RustPropertyValue::String(s) => dict.set_item(k, s)?,
            RustPropertyValue::Int(i) => dict.set_item(k, *i)?,
            RustPropertyValue::Float(f) => {
                let norm = if *f == 0.0 { 0.0 } else { *f };
                dict.set_item(k, norm)?;
            }
            RustPropertyValue::Bool(b) => dict.set_item(k, *b)?,
        }
    }
    Ok(Some(dict))
}

fn rust_property_value_tag(val: &RustPropertyValue) -> u8 {
    match val {
        RustPropertyValue::String(_) => 1,
        RustPropertyValue::Int(_) => 2,
        RustPropertyValue::Float(_) => 3,
        RustPropertyValue::Bool(_) => 4,
    }
}

fn check_closed_dict_keys(dict: &Bound<'_, PyDict>, allowed: &[&str]) -> PyResult<()> {
    for (k, _) in dict.iter() {
        let key_str = k
            .extract::<String>()
            .map_err(|_| InvalidFilterError::new_err("property predicate keys must be str"))?;
        if !allowed.contains(&key_str.as_str()) {
            return Err(InvalidFilterError::new_err(format!(
                "unexpected key {key_str:?} in property predicate"
            )));
        }
    }
    Ok(())
}

fn py_property_predicate_node_to_rust(
    item: &Bound<'_, PyAny>,
    depth: usize,
    total_terms: &mut usize,
    total_binds: &mut usize,
    allow_term_key: bool,
) -> PyResult<RustPropertyPredicate> {
    let op_obj = if let Ok(dict) = item.cast::<PyDict>() {
        dict.get_item("op")?
            .ok_or_else(|| InvalidFilterError::new_err("property predicate missing 'op'"))?
    } else if let Ok((_, o, _)) =
        item.extract::<(Bound<'_, PyAny>, Bound<'_, PyAny>, Bound<'_, PyAny>)>()
    {
        o
    } else {
        item.getattr("op")
            .map_err(|_| InvalidFilterError::new_err("property predicate missing 'op'"))?
    };

    if !op_obj.is_instance_of::<pyo3::types::PyString>() {
        return Err(InvalidFilterError::new_err("property predicate op must be a str"));
    }
    let op_str = extract_validated_str(&op_obj)?;

    match op_str.as_str() {
        "and" | "or" => {
            let next_depth = depth + 1;
            if next_depth > fathomdb_engine::MAX_PREDICATE_DEPTH {
                return Err(InvalidFilterError::new_err(
                    "property predicate group exceeds maximum nesting depth of 2",
                ));
            }
            let preds_obj = if let Ok(dict) = item.cast::<PyDict>() {
                if allow_term_key {
                    check_closed_dict_keys(dict, &["term", "op", "predicates"])?;
                } else {
                    check_closed_dict_keys(dict, &["op", "predicates"])?;
                }
                dict.get_item("predicates")?.ok_or_else(|| {
                    InvalidFilterError::new_err("property predicate group missing 'predicates'")
                })?
            } else {
                item.getattr("predicates").map_err(|_| {
                    InvalidFilterError::new_err("property predicate group missing 'predicates'")
                })?
            };
            if preds_obj.is_instance_of::<pyo3::types::PyString>()
                || preds_obj.is_instance_of::<pyo3::types::PyBytes>()
                || preds_obj.is_instance_of::<pyo3::types::PyByteArray>()
                || preds_obj.is_instance_of::<PyDict>()
            {
                return Err(InvalidFilterError::new_err(
                    "property predicate group 'predicates' must be a sequence",
                ));
            }
            let iter = preds_obj.try_iter().map_err(|_| {
                InvalidFilterError::new_err(
                    "property predicate group 'predicates' must be a sequence",
                )
            })?;
            let mut children = Vec::new();
            for child in iter {
                if children.len() >= fathomdb_engine::MAX_GROUP_BRANCHES {
                    return Err(InvalidFilterError::new_err(
                        "property predicate boolean group exceeds maximum of 8 branches",
                    ));
                }
                let child = child?;
                children.push(py_property_predicate_node_to_rust(
                    &child,
                    next_depth,
                    total_terms,
                    total_binds,
                    false,
                )?);
            }
            if children.is_empty() {
                return Err(InvalidFilterError::new_err(
                    "property predicate boolean group must be non-empty",
                ));
            }
            if op_str == "and" {
                Ok(RustPropertyPredicate::And(children))
            } else {
                Ok(RustPropertyPredicate::Or(children))
            }
        }
        "in" => {
            *total_terms += 1;
            if *total_terms > fathomdb_engine::MAX_TOTAL_PREDICATE_TERMS {
                return Err(InvalidFilterError::new_err(
                    "property predicate expression exceeds maximum of 64 leaf terms",
                ));
            }
            let (key_obj, values_obj) = if let Ok(dict) = item.cast::<PyDict>() {
                if allow_term_key {
                    check_closed_dict_keys(dict, &["term", "key", "op", "values"])?;
                } else {
                    check_closed_dict_keys(dict, &["key", "op", "values"])?;
                }
                let key = dict
                    .get_item("key")?
                    .ok_or_else(|| InvalidFilterError::new_err("property `in` missing 'key'"))?;
                let vals = dict
                    .get_item("values")?
                    .ok_or_else(|| InvalidFilterError::new_err("property `in` missing 'values'"))?;
                (key, vals)
            } else {
                let key = item
                    .getattr("key")
                    .map_err(|_| InvalidFilterError::new_err("property `in` missing 'key'"))?;
                let vals = item
                    .getattr("values")
                    .map_err(|_| InvalidFilterError::new_err("property `in` missing 'values'"))?;
                (key, vals)
            };
            if !key_obj.is_instance_of::<pyo3::types::PyString>() {
                return Err(InvalidFilterError::new_err("property predicate key must be a str"));
            }
            let key = extract_validated_str(&key_obj)?;
            if key.is_empty() || key.contains('\x1e') {
                return Err(InvalidFilterError::new_err(
                    "property predicate key must be non-empty and contain no record separator bytes",
                ));
            }
            if values_obj.is_instance_of::<pyo3::types::PyString>()
                || values_obj.is_instance_of::<pyo3::types::PyBytes>()
                || values_obj.is_instance_of::<pyo3::types::PyByteArray>()
                || values_obj.is_instance_of::<PyDict>()
            {
                return Err(InvalidFilterError::new_err(
                    "property `in` predicate values must be a sequence of scalars",
                ));
            }
            let iter = values_obj.try_iter().map_err(|_| {
                InvalidFilterError::new_err(
                    "property `in` predicate values must be a sequence of scalars",
                )
            })?;
            let mut values = Vec::new();
            for val in iter {
                if values.len() >= fathomdb_engine::MAX_IN_LIST_CARDINALITY {
                    return Err(InvalidFilterError::new_err(
                        "property `in` predicate exceeds maximum cardinality of 64 items",
                    ));
                }
                let val = val?;
                values.push(py_property_value_to_rust(&val, true)?);
            }
            if values.is_empty() {
                return Err(InvalidFilterError::new_err(
                    "property `in` predicate values must be non-empty",
                ));
            }
            *total_binds += values.len();
            if *total_binds > fathomdb_engine::MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err(InvalidFilterError::new_err(
                    "property predicate expression exceeds maximum of 512 bind values",
                ));
            }
            let first_tag = rust_property_value_tag(&values[0]);
            for v in &values[1..] {
                if rust_property_value_tag(v) != first_tag {
                    return Err(InvalidFilterError::new_err(
                        "property `in` predicate values must be homogeneous scalar types",
                    ));
                }
            }
            Ok(RustPropertyPredicate::In { key, values })
        }
        other => {
            *total_terms += 1;
            if *total_terms > fathomdb_engine::MAX_TOTAL_PREDICATE_TERMS {
                return Err(InvalidFilterError::new_err(
                    "property predicate expression exceeds maximum of 64 leaf terms",
                ));
            }
            *total_binds += 1;
            if *total_binds > fathomdb_engine::MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err(InvalidFilterError::new_err(
                    "property predicate expression exceeds maximum of 512 bind values",
                ));
            }
            let op = RustPropertyComparisonOp::parse(other).ok_or_else(|| {
                InvalidFilterError::new_err(format!(
                    "unknown property predicate op {other:?}; expected eq/ne/lt/lte/gt/gte/in/and/or"
                ))
            })?;
            let (key_obj, val_obj) = if let Ok(dict) = item.cast::<PyDict>() {
                if allow_term_key {
                    check_closed_dict_keys(dict, &["term", "key", "op", "value"])?;
                } else {
                    check_closed_dict_keys(dict, &["key", "op", "value"])?;
                }
                let key = dict.get_item("key")?.ok_or_else(|| {
                    InvalidFilterError::new_err("property predicate missing 'key'")
                })?;
                let val = dict.get_item("value")?.ok_or_else(|| {
                    InvalidFilterError::new_err("property predicate missing 'value'")
                })?;
                (key, val)
            } else if let Ok((k, _, v)) =
                item.extract::<(Bound<'_, PyAny>, Bound<'_, PyAny>, Bound<'_, PyAny>)>()
            {
                (k, v)
            } else {
                let key = item
                    .getattr("key")
                    .map_err(|_| InvalidFilterError::new_err("property predicate missing 'key'"))?;
                let val = item.getattr("value").map_err(|_| {
                    InvalidFilterError::new_err("property predicate missing 'value'")
                })?;
                (key, val)
            };
            if !key_obj.is_instance_of::<pyo3::types::PyString>() {
                return Err(InvalidFilterError::new_err("property predicate key must be a str"));
            }
            let key = extract_validated_str(&key_obj)?;
            if key.is_empty() || key.contains('\x1e') {
                return Err(InvalidFilterError::new_err(
                    "property predicate key must be non-empty and contain no record separator bytes",
                ));
            }
            let value = py_property_value_to_rust(&val_obj, true)?;
            if matches!(value, RustPropertyValue::Bool(_))
                && matches!(
                    op,
                    RustPropertyComparisonOp::Lt
                        | RustPropertyComparisonOp::Lte
                        | RustPropertyComparisonOp::Gt
                        | RustPropertyComparisonOp::Gte
                )
            {
                return Err(InvalidFilterError::new_err(
                    "ordering operators are invalid for boolean properties",
                ));
            }
            Ok(RustPropertyPredicate::Compare { key, op, value })
        }
    }
}

pub(super) fn py_property_predicate_to_rust(
    item: &Bound<'_, PyAny>,
) -> PyResult<RustPropertyPredicate> {
    let mut terms = 0usize;
    let mut binds = 0usize;
    py_property_predicate_node_to_rust(item, 0, &mut terms, &mut binds, true)
}

pub(super) fn py_property_predicate_strict_to_rust(
    item: &Bound<'_, PyAny>,
) -> PyResult<RustPropertyPredicate> {
    let mut terms = 0usize;
    let mut binds = 0usize;
    py_property_predicate_node_to_rust(item, 0, &mut terms, &mut binds, false)
}

pub(super) fn check_closed_filter_dict_keys(
    dict: &Bound<'_, PyDict>,
    allowed: &[&str],
) -> PyResult<()> {
    check_closed_dict_keys(dict, allowed)
}

pub(super) fn py_property_predicates_to_rust(
    preds: Option<&Bound<'_, PyList>>,
) -> PyResult<Vec<RustPropertyPredicate>> {
    let Some(list) = preds else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(list.len());
    let mut terms = 0usize;
    let mut binds = 0usize;
    for item in list.iter() {
        out.push(py_property_predicate_node_to_rust(&item, 0, &mut terms, &mut binds, false)?);
    }
    Ok(out)
}

// ===== 0.8.39 Slice 40 (`ADR #112`) — CatalogV1 DTOs ==================

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogBoundsV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogBoundsV1 {
    section_item_cap: u32,
    row_scan_cap: u64,
    response_byte_cap: u64,
    name_preview_bytes: u32,
    work_deadline_ms: u64,
    examined: u64,
    metadata_bytes: u64,
    reserved_envelope_bytes: u64,
}

impl PyCatalogBoundsV1 {
    pub(super) fn from_rust(b: &RustCatalogBoundsV1) -> Self {
        Self {
            section_item_cap: b.section_item_cap,
            row_scan_cap: b.row_scan_cap,
            response_byte_cap: b.response_byte_cap,
            name_preview_bytes: b.name_preview_bytes,
            work_deadline_ms: b.work_deadline_ms,
            examined: b.examined,
            metadata_bytes: b.metadata_bytes,
            reserved_envelope_bytes: b.reserved_envelope_bytes,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogKindCountV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogKindCountV1 {
    kind: String,
    name_complete: bool,
    count: u64,
    exact: bool,
}

impl PyCatalogKindCountV1 {
    pub(super) fn from_rust(k: &RustCatalogKindCountV1) -> Self {
        Self {
            kind: k.kind.clone(),
            name_complete: k.name_complete,
            count: k.count,
            exact: k.exact,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogPropertyKeyV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogPropertyKeyV1 {
    entity_class: String,
    key: String,
    name_complete: bool,
    declared_filterable: bool,
    declared_searchable: bool,
}

impl PyCatalogPropertyKeyV1 {
    pub(super) fn from_rust(p: &RustCatalogPropertyKeyV1) -> Self {
        Self {
            entity_class: p.entity_class.as_str().to_string(),
            key: p.key.clone(),
            name_complete: p.name_complete,
            declared_filterable: p.declared_filterable,
            declared_searchable: p.declared_searchable,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogCollectionEntryV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogCollectionEntryV1 {
    name: String,
    name_complete: bool,
    mode: String,
    engine_owned: bool,
    payload_available: bool,
    scoped_entry_count: Option<u64>,
    count_exact: bool,
}

impl PyCatalogCollectionEntryV1 {
    pub(super) fn from_rust(c: &RustCatalogCollectionEntryV1) -> Self {
        Self {
            name: c.name.clone(),
            name_complete: c.name_complete,
            mode: c.mode.clone(),
            engine_owned: c.engine_owned,
            payload_available: c.payload_available,
            scoped_entry_count: c.scoped_entry_count,
            count_exact: c.count_exact,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogProjectionEntryV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogProjectionEntryV1 {
    entity_class: String,
    name: String,
    name_complete: bool,
    roles: Vec<String>,
    fts: bool,
    vector: bool,
    dense_readiness: String,
}

impl PyCatalogProjectionEntryV1 {
    pub(super) fn from_rust(p: &RustCatalogProjectionEntryV1) -> Self {
        Self {
            entity_class: p.entity_class.as_str().to_string(),
            name: p.name.clone(),
            name_complete: p.name_complete,
            roles: p.roles.iter().map(|r| r.as_str().to_string()).collect(),
            fts: p.fts,
            vector: p.vector,
            dense_readiness: p.dense_readiness.as_str().to_string(),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogEmbedderSummaryV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogEmbedderSummaryV1 {
    runtime_available: bool,
    runtime_unavailability_reason: String,
    profile_configured: bool,
    profile_name: Option<String>,
    profile_revision: Option<String>,
    dimension: Option<u32>,
    quant_mode: Option<String>,
}

impl PyCatalogEmbedderSummaryV1 {
    pub(super) fn from_rust(e: &RustCatalogEmbedderSummaryV1) -> Self {
        Self {
            runtime_available: e.runtime_available,
            runtime_unavailability_reason: e.runtime_unavailability_reason.as_str().to_string(),
            profile_configured: e.profile_configured,
            profile_name: e.profile_name.clone(),
            profile_revision: e.profile_revision.clone(),
            dimension: e.dimension,
            quant_mode: e.quant_mode.clone(),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CatalogNamespaceCountsV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCatalogNamespaceCountsV1 {
    nodes: u64,
    edges: u64,
    operational_state_entries: u64,
    operational_mutation_entries: u64,
    nodes_exact: bool,
    edges_exact: bool,
    operational_state_exact: bool,
    operational_mutations_exact: bool,
}

impl PyCatalogNamespaceCountsV1 {
    pub(super) fn from_rust(n: &RustCatalogNamespaceCountsV1) -> Self {
        Self {
            nodes: n.nodes,
            edges: n.edges,
            operational_state_entries: n.operational_state_entries,
            operational_mutation_entries: n.operational_mutation_entries,
            nodes_exact: n.nodes_exact,
            edges_exact: n.edges_exact,
            operational_state_exact: n.operational_state_exact,
            operational_mutations_exact: n.operational_mutations_exact,
        }
    }
}

#[pyclass(module = "fathomdb._fathomdb", name = "CatalogV1", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyCatalogV1 {
    schema_version: u32,
    db_schema_version: u32,
    exact: bool,
    time_capped: bool,
    collections_complete: bool,
    projections_complete: bool,
    kinds_complete: bool,
    edge_kinds_complete: bool,
    property_keys_complete: bool,
    operational_groups_complete: bool,
    bounds: PyCatalogBoundsV1,
    kinds: Vec<PyCatalogKindCountV1>,
    edge_kinds: Vec<PyCatalogKindCountV1>,
    property_keys: Vec<PyCatalogPropertyKeyV1>,
    operational_collections: Vec<PyCatalogCollectionEntryV1>,
    projections: Vec<PyCatalogProjectionEntryV1>,
    embedder: PyCatalogEmbedderSummaryV1,
    namespace_counts: PyCatalogNamespaceCountsV1,
}

impl PyCatalogV1 {
    pub(super) fn from_rust(c: &RustCatalogV1) -> Self {
        Self {
            schema_version: c.schema_version,
            db_schema_version: c.db_schema_version,
            exact: c.exact,
            time_capped: c.time_capped,
            collections_complete: c.collections_complete,
            projections_complete: c.projections_complete,
            kinds_complete: c.kinds_complete,
            edge_kinds_complete: c.edge_kinds_complete,
            property_keys_complete: c.property_keys_complete,
            operational_groups_complete: c.operational_groups_complete,
            bounds: PyCatalogBoundsV1::from_rust(&c.bounds),
            kinds: c.kinds.iter().map(PyCatalogKindCountV1::from_rust).collect(),
            edge_kinds: c.edge_kinds.iter().map(PyCatalogKindCountV1::from_rust).collect(),
            property_keys: c.property_keys.iter().map(PyCatalogPropertyKeyV1::from_rust).collect(),
            operational_collections: c
                .operational_collections
                .iter()
                .map(PyCatalogCollectionEntryV1::from_rust)
                .collect(),
            projections: c.projections.iter().map(PyCatalogProjectionEntryV1::from_rust).collect(),
            embedder: PyCatalogEmbedderSummaryV1::from_rust(&c.embedder),
            namespace_counts: PyCatalogNamespaceCountsV1::from_rust(&c.namespace_counts),
        }
    }
}

pub(super) fn py_graph_arm_options_to_rust(
    graph_seed: &str,
    graph_seed_k: i64,
    graph_edge_kinds: Option<Vec<String>>,
    graph_edge_predicates: Option<&Bound<'_, PyList>>,
) -> PyResult<RustGraphArmOptions> {
    validate_ffi_string_py(graph_seed)?;
    let seed = RustGraphSeedMode::from_str_opt(graph_seed).ok_or_else(|| {
        InvalidArgumentError::new_err(format!(
            "graph_seed must be 'graph_fts', 'fused_top_k', or 'both'; got {graph_seed:?}"
        ))
    })?;
    let seed_k = usize::try_from(graph_seed_k).map_err(|_| {
        InvalidArgumentError::new_err(format!(
            "graph_seed_k must be an integer in 1..=100; got {graph_seed_k}"
        ))
    })?;
    let edge_kinds = graph_edge_kinds.unwrap_or_default();
    for kind in &edge_kinds {
        validate_ffi_string_py(kind)?;
    }
    let edge_predicates = py_property_predicates_to_rust(graph_edge_predicates)?;
    let mut options = RustGraphArmOptions::default();
    options.graph_seed = seed;
    options.graph_seed_k = seed_k;
    options.graph_edge_kinds = edge_kinds;
    options.graph_edge_predicates = edge_predicates;
    options.validate().map_err(engine_error_to_py)?;
    Ok(options)
}

#[pyclass(module = "fathomdb._fathomdb", name = "NodeRecord", frozen, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyNodeRecord {
    #[pyo3(get)]
    logical_id: String,
    #[pyo3(get)]
    kind: String,
    #[pyo3(get)]
    body: String,
    #[pyo3(get)]
    write_cursor: u64,
    properties: Option<RustPropertyMap>,
}

#[pymethods]
impl PyNodeRecord {
    #[getter]
    fn properties<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        rust_property_map_to_py(py, self.properties.as_ref())
    }
}

impl PyNodeRecord {
    pub(super) fn from_rust(r: &RustNodeRecord) -> Self {
        Self {
            logical_id: r.logical_id.clone(),
            kind: r.kind.clone(),
            body: r.body.clone(),
            write_cursor: r.write_cursor,
            properties: r.properties.clone(),
        }
    }
}

/// 0.8.20 Slice 10b (R-20-RV / R-20-NV) — the Python face of `ReadView`.
///
/// Idiomatic `snake_case` keyword arguments; every one defaults to the STRICT
/// view, so `ReadView()` (and passing no `view=` at all) reproduces the shipped
/// read behaviour exactly.
///
/// World-time only — there is deliberately no `history_as_of`.
#[pyclass(module = "fathomdb._fathomdb", name = "ReadView", frozen, get_all, skip_from_py_object)]
#[derive(Clone, Default)]
pub(super) struct PyReadView {
    /// Relax `superseded_at IS NULL` — include historical versions.
    include_superseded: bool,
    /// Relax `state = 'active'` — include non-active lifecycle states.
    include_inactive: bool,
    /// Relax the validity window entirely (ignores `valid_as_of`).
    include_out_of_window: bool,
    /// Validity instant, INTEGER epoch SECONDS. `None` = now.
    valid_as_of: Option<i64>,
}

#[pymethods]
impl PyReadView {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (
        include_superseded = false,
        include_inactive = false,
        include_out_of_window = false,
        valid_as_of = None,
    ))]
    fn new(
        include_superseded: bool,
        include_inactive: bool,
        include_out_of_window: bool,
        valid_as_of: Option<i64>,
    ) -> Self {
        Self { include_superseded, include_inactive, include_out_of_window, valid_as_of }
    }
}

impl PyReadView {
    pub(super) fn to_rust(&self) -> RustReadView {
        RustReadView {
            include_superseded: self.include_superseded,
            include_inactive: self.include_inactive,
            include_out_of_window: self.include_out_of_window,
            valid_as_of: self.valid_as_of,
        }
    }
}

/// `view=None` means the strict default view.
pub(super) fn read_view_or_default(view: Option<&PyReadView>) -> RustReadView {
    view.map(PyReadView::to_rust).unwrap_or_default()
}

/// Versioned eligibility and validity context for frozen search.
#[pyclass(module = "fathomdb._fathomdb", name = "ReadContextV1", frozen, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyReadContextV1 {
    pub(super) inner: RustReadContextV1,
}

#[pymethods]
impl PyReadContextV1 {
    #[new]
    #[pyo3(signature = (
        view=None, source_type=None, kind=None, created_after=None, status=None,
        attributes=None, schema_version=1, property_predicates=None
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        view: Option<&PyReadView>,
        source_type: Option<String>,
        kind: Option<String>,
        created_after: Option<i64>,
        status: Option<String>,
        attributes: Option<Vec<(String, String)>>,
        schema_version: u32,
        property_predicates: Option<&Bound<'_, PyList>>,
    ) -> PyResult<Self> {
        if schema_version != 1 {
            return Err(frozen_read_error_to_py(&fathomdb_engine::FrozenReadError {
                reason: fathomdb_engine::FrozenReadErrorReason::UnsupportedSchemaVersion,
                field_path: "/schemaVersion".into(),
            }));
        }
        let mut eligibility = RustSearchFilter::default();
        eligibility.source_type = source_type;
        eligibility.kind = kind;
        eligibility.created_after = created_after;
        eligibility.status = status;
        eligibility.attributes = attributes.unwrap_or_default();
        eligibility.property_predicates = py_property_predicates_to_rust(property_predicates)
            .map_err(|err| {
                if err.is_instance_of::<InvalidFilterError>(py) {
                    frozen_read_error_to_py(&fathomdb_engine::FrozenReadError {
                        reason: fathomdb_engine::FrozenReadErrorReason::ContextInvalid,
                        field_path: "/eligibility/propertyPredicates".into(),
                    })
                } else {
                    err
                }
            })?;
        let inner = RustReadContextV1::new(read_view_or_default(view), eligibility)
            .map_err(engine_error_to_py)?;
        Ok(Self { inner })
    }

    #[getter]
    fn schema_version(&self) -> u32 {
        self.inner.schema_version
    }
}

/// Engine-minted authenticated read context.
#[pyclass(module = "fathomdb._fathomdb", name = "FrozenReadContextV1", frozen, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyFrozenReadContextV1 {
    pub(super) inner: RustFrozenReadContextV1,
}

#[pymethods]
impl PyFrozenReadContextV1 {
    #[new]
    #[pyo3(signature = (effective_valid_at, context, token, schema_version=1))]
    fn new(
        effective_valid_at: i64,
        context: &PyReadContextV1,
        token: String,
        schema_version: u32,
    ) -> Self {
        Self {
            inner: RustFrozenReadContextV1 {
                schema_version,
                effective_valid_at,
                context: context.inner.clone(),
                token,
            },
        }
    }

    #[getter]
    fn schema_version(&self) -> u32 {
        self.inner.schema_version
    }

    #[getter]
    fn effective_valid_at(&self) -> i64 {
        self.inner.effective_valid_at
    }

    #[getter]
    fn token(&self) -> &str {
        &self.inner.token
    }

    #[getter]
    fn context(&self) -> PyReadContextV1 {
        PyReadContextV1 { inner: self.inner.context.clone() }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CounterSnapshot",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCounterSnapshot {
    pub(super) queries: u64,
    pub(super) writes: u64,
    pub(super) write_rows: u64,
    pub(super) admin_ops: u64,
    pub(super) cache_hit: u64,
    pub(super) cache_miss: u64,
    pub(super) errors_by_code: std::collections::BTreeMap<String, u64>,
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "HistogramSnapshot",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyHistogramSnapshot {
    pub(super) count: u64,
    pub(super) sum_us: u64,
    pub(super) max_us: u64,
    pub(super) buckets: Vec<u64>,
}

impl PyHistogramSnapshot {
    pub(super) fn from_rust(h: &RustHistogramSnapshot) -> Self {
        Self { count: h.count, sum_us: h.sum_us, max_us: h.max_us, buckets: h.buckets.to_vec() }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "MetricsSnapshot",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyMetricsSnapshot {
    pub(super) status: PyEngineStatus,
    pub(super) counters: PyCounterSnapshot,
    pub(super) degradations_by_reason: std::collections::BTreeMap<String, u64>,
    pub(super) soft_fallback_count: u64,
    pub(super) rerank_fallback_count: u64,
    pub(super) frozen_read_state_drifted_count: u64,
    pub(super) projection_lag_rows: Option<u64>,
    pub(super) projection_queue_depth: u64,
    pub(super) projection_commit_failures: u64,
    pub(super) embed_dispatch_queue_depth: u64,
    pub(super) embed_dispatch_active: u64,
    pub(super) overloaded_rejections: u64,
    pub(super) storage_gauges_available: bool,
    pub(super) db_bytes: Option<u64>,
    pub(super) page_count: Option<u64>,
    pub(super) freelist_count: Option<u64>,
    pub(super) page_size: Option<u64>,
    pub(super) fragmentation_ratio: Option<f64>,
    pub(super) wal_checkpoint_busy_count: u64,
    pub(super) incremental_vacuum_pages_reclaimed: u64,
    pub(super) reader_pool_busy_count: u64,
    pub(super) dropped_events: u64,
    pub(super) write_commit: PyHistogramSnapshot,
    pub(super) writer_lock_wait: PyHistogramSnapshot,
    pub(super) embed_dispatch_wait: PyHistogramSnapshot,
    pub(super) reader_pool_wait: PyHistogramSnapshot,
    pub(super) mean_device: String,
    pub(super) cls_device: String,
    pub(super) reranker_device: String,
    pub(super) models_loaded_bitmap: u8,
    pub(super) release_models_calls: u64,
    pub(super) release_models_busy_rejections: u64,
    pub(super) tegra_pool_used_bytes: Option<u64>,
    pub(super) tegra_pool_reserved_bytes: Option<u64>,
    pub(super) cuda_pool_exhausted_count: u64,
    pub(super) cuda_context_lost_count: u64,
    pub(super) owed_physical_erasures_count: Option<u64>,
    pub(super) erasure_incomplete_by_stage: std::collections::BTreeMap<String, u64>,
    pub(super) actuation_idempotent_replay_count: u64,
}

impl PyMetricsSnapshot {
    pub(super) fn from_rust(m: RustMetricsSnapshot) -> Self {
        Self {
            status: PyEngineStatus::from_rust(m.status),
            counters: PyCounterSnapshot {
                queries: m.counters.queries,
                writes: m.counters.writes,
                write_rows: m.counters.write_rows,
                admin_ops: m.counters.admin_ops,
                cache_hit: m.counters.cache_hit,
                cache_miss: m.counters.cache_miss,
                errors_by_code: m.counters.errors_by_code,
            },
            degradations_by_reason: m.degradations_by_reason,
            soft_fallback_count: m.soft_fallback_count,
            rerank_fallback_count: m.rerank_fallback_count,
            frozen_read_state_drifted_count: m.frozen_read_state_drifted_count,
            projection_lag_rows: m.projection_lag_rows,
            projection_queue_depth: m.projection_queue_depth,
            projection_commit_failures: m.projection_commit_failures,
            embed_dispatch_queue_depth: m.embed_dispatch_queue_depth,
            embed_dispatch_active: m.embed_dispatch_active,
            overloaded_rejections: m.overloaded_rejections,
            storage_gauges_available: m.storage_gauges_available,
            db_bytes: m.db_bytes,
            page_count: m.page_count,
            freelist_count: m.freelist_count,
            page_size: m.page_size,
            fragmentation_ratio: m.fragmentation_ratio,
            wal_checkpoint_busy_count: m.wal_checkpoint_busy_count,
            incremental_vacuum_pages_reclaimed: m.incremental_vacuum_pages_reclaimed,
            reader_pool_busy_count: m.reader_pool_busy_count,
            dropped_events: m.dropped_events,
            write_commit: PyHistogramSnapshot::from_rust(&m.write_commit),
            writer_lock_wait: PyHistogramSnapshot::from_rust(&m.writer_lock_wait),
            embed_dispatch_wait: PyHistogramSnapshot::from_rust(&m.embed_dispatch_wait),
            reader_pool_wait: PyHistogramSnapshot::from_rust(&m.reader_pool_wait),
            mean_device: m.mean_device.as_label(),
            cls_device: m.cls_device.as_label(),
            reranker_device: m.reranker_device.as_label(),
            models_loaded_bitmap: m.models_loaded_bitmap,
            release_models_calls: m.release_models_calls,
            release_models_busy_rejections: m.release_models_busy_rejections,
            tegra_pool_used_bytes: m.tegra_pool_used_bytes,
            tegra_pool_reserved_bytes: m.tegra_pool_reserved_bytes,
            cuda_pool_exhausted_count: m.cuda_pool_exhausted_count,
            cuda_context_lost_count: m.cuda_context_lost_count,
            owed_physical_erasures_count: m.owed_physical_erasures_count,
            erasure_incomplete_by_stage: m.erasure_incomplete_by_stage,
            actuation_idempotent_replay_count: m.actuation_idempotent_replay_count,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "QueryTimings",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyQueryTimings {
    pub(super) embed_wait_ms: f64,
    pub(super) embed_compute_ms: f64,
    pub(super) fts_node_ms: f64,
    pub(super) fts_edge_ms: f64,
    pub(super) vec_phase1_bit_ms: f64,
    pub(super) vec_phase2_f32_ms: f64,
    pub(super) graph_arm_ms: f64,
    pub(super) fusion_ms: f64,
    pub(super) rerank_ms: f64,
    pub(super) snapshot_wait_ms: f64,
    pub(super) total_tx_ms: f64,
}

impl PyQueryTimings {
    pub(super) fn from_rust(t: &RustQueryTimings) -> Self {
        Self {
            embed_wait_ms: t.embed_wait_ms,
            embed_compute_ms: t.embed_compute_ms,
            fts_node_ms: t.fts_node_ms,
            fts_edge_ms: t.fts_edge_ms,
            vec_phase1_bit_ms: t.vec_phase1_bit_ms,
            vec_phase2_f32_ms: t.vec_phase2_f32_ms,
            graph_arm_ms: t.graph_arm_ms,
            fusion_ms: t.fusion_ms,
            rerank_ms: t.rerank_ms,
            snapshot_wait_ms: t.snapshot_wait_ms,
            total_tx_ms: t.total_tx_ms,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "GraphFrontierStats",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyGraphFrontierStats {
    pub(super) seeds_considered: u32,
    pub(super) seeds_resolved: u32,
    pub(super) frontier_nonempty: bool,
    pub(super) graph_candidates_emitted: u32,
    pub(super) bound_reached: bool,
}

impl PyGraphFrontierStats {
    pub(super) fn from_rust(g: &RustGraphFrontierStats) -> Self {
        Self {
            seeds_considered: g.seeds_considered,
            seeds_resolved: g.seeds_resolved,
            frontier_nonempty: g.frontier_nonempty,
            graph_candidates_emitted: g.graph_candidates_emitted,
            bound_reached: g.bound_reached,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "MigrationStepReport",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyMigrationStepReport {
    step_id: u32,
    duration_ms: Option<u64>,
    failed: bool,
}

impl PyMigrationStepReport {
    pub(super) fn from_rust(r: &RustMigrationStepReport) -> Self {
        Self { step_id: r.step_id, duration_ms: r.duration_ms, failed: r.failed }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "EmbedderIdentity",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyEmbedderIdentity {
    name: String,
    revision: String,
    dimension: u32,
}

impl PyEmbedderIdentity {
    pub(super) fn from_rust(id: &RustEmbedderIdentity) -> Self {
        Self { name: id.name.clone(), revision: id.revision.clone(), dimension: id.dimension }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CudaAllocatorReport",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCudaAllocatorReport {
    pub(super) path: Option<String>,
    pub(super) reason: String,
    pub(super) pool_max_size_bytes: Option<u64>,
    pub(super) release_threshold: Option<String>,
    pub(super) module_load_init: String,
    pub(super) pool_mode: Option<String>,
    pub(super) pool_mode_source: Option<String>,
    pub(super) pool_max_size_source: Option<String>,
    pub(super) pool_release_threshold_source: Option<String>,
}

impl PyCudaAllocatorReport {
    pub(super) fn from_rust(report: &RustCudaAllocatorReport) -> Self {
        Self {
            path: report.path.map(|path| path.as_str().to_string()),
            reason: report.reason.as_str().to_string(),
            pool_max_size_bytes: report.pool_max_size_bytes,
            release_threshold: report.release_threshold.map(|t| t.as_str().to_string()),
            module_load_init: report.module_load_init.as_str().to_string(),
            pool_mode: report.pool_mode.map(|mode| mode.as_str().to_string()),
            pool_mode_source: report.pool_mode_source.map(|source| source.as_str().to_string()),
            pool_max_size_source: report
                .pool_max_size_source
                .map(|source| source.as_str().to_string()),
            pool_release_threshold_source: report
                .pool_release_threshold_source
                .map(|source| source.as_str().to_string()),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CudaLibraryReport",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCudaLibraryReport {
    pub(super) library: String,
    pub(super) opened_as: String,
    pub(super) path: Option<String>,
    pub(super) version: Option<String>,
    pub(super) built_major: u32,
}

impl PyCudaLibraryReport {
    pub(super) fn from_rust(report: &RustCudaLibraryReport) -> Self {
        Self {
            library: report.library.clone(),
            opened_as: report.opened_as.clone(),
            path: report.path.clone(),
            version: report.version.clone(),
            built_major: report.built_major,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CudaDeviceInfo",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCudaDeviceInfo {
    pub(super) ordinal: usize,
    pub(super) uuid: Option<String>,
    pub(super) name: Option<String>,
    pub(super) driver_version: Option<String>,
    pub(super) compute_capability: Option<String>,
    pub(super) cuda_toolkit_version: Option<String>,
    pub(super) cuda_allocator: Option<PyCudaAllocatorReport>,
    pub(super) cuda_libraries: Vec<PyCudaLibraryReport>,
}

impl PyCudaDeviceInfo {
    pub(super) fn from_rust(info: &RustCudaDeviceInfo) -> Self {
        Self {
            ordinal: info.ordinal,
            uuid: info.uuid.clone(),
            name: info.name.clone(),
            driver_version: info.driver_version.clone(),
            compute_capability: info.compute_capability.clone(),
            cuda_toolkit_version: info.cuda_toolkit_version.clone(),
            cuda_allocator: info.cuda_allocator.as_ref().map(PyCudaAllocatorReport::from_rust),
            cuda_libraries: info
                .cuda_libraries
                .iter()
                .map(PyCudaLibraryReport::from_rust)
                .collect(),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "CudaVisibleDevice",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyCudaVisibleDevice {
    pub(super) visible_ordinal: usize,
    pub(super) uuid: String,
    pub(super) name: String,
    pub(super) compute_capability: Option<String>,
}

impl PyCudaVisibleDevice {
    pub(super) fn from_rust(device: &RustCudaVisibleDevice) -> Self {
        Self {
            visible_ordinal: device.visible_ordinal,
            uuid: device.uuid.clone(),
            name: device.name.clone(),
            compute_capability: device.compute_capability.clone(),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "EffectiveEmbedDevice",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyEffectiveEmbedDevice {
    pub(super) kind: String,
    pub(super) cuda_device: Option<PyCudaDeviceInfo>,
}

impl PyEffectiveEmbedDevice {
    pub(super) fn from_rust(device: &RustEffectiveEmbedDevice) -> Self {
        match device {
            RustEffectiveEmbedDevice::Cpu => Self { kind: "cpu".to_string(), cuda_device: None },
            RustEffectiveEmbedDevice::Cuda(info) => Self {
                kind: "cuda".to_string(),
                cuda_device: Some(PyCudaDeviceInfo::from_rust(info)),
            },
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "DeviceResolution",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyDeviceResolution {
    pub(super) requested_policy: String,
    pub(super) cuda_compiled: bool,
    pub(super) effective_device: PyEffectiveEmbedDevice,
    pub(super) visible_cuda_devices: Vec<PyCudaVisibleDevice>,
    pub(super) selected_cuda_uuid: Option<String>,
    pub(super) reason: Option<String>,
}

impl PyDeviceResolution {
    pub(super) fn from_rust(resolution: &RustDeviceResolution) -> Self {
        let requested_policy = match resolution.requested_policy {
            RustEmbedDevicePolicy::Auto => "auto".to_string(),
            RustEmbedDevicePolicy::Cpu => "cpu".to_string(),
            RustEmbedDevicePolicy::Cuda(ordinal) => format!("cuda:{ordinal}"),
        };
        Self {
            requested_policy,
            cuda_compiled: resolution.cuda_compiled,
            effective_device: PyEffectiveEmbedDevice::from_rust(&resolution.effective_device),
            visible_cuda_devices: resolution
                .visible_cuda_devices
                .iter()
                .map(PyCudaVisibleDevice::from_rust)
                .collect(),
            selected_cuda_uuid: resolution.selected_cuda_uuid.clone(),
            reason: resolution.reason.map(|reason| reason.as_str().to_string()),
        }
    }

    fn from_reranker(resolution: &RustRerankerDeviceResolution) -> Self {
        let requested_policy = match resolution.requested_policy {
            RustRerankerDevicePolicy::Auto => "auto".to_string(),
            RustRerankerDevicePolicy::Cpu => "cpu".to_string(),
            RustRerankerDevicePolicy::Cuda(ordinal) => format!("cuda:{ordinal}"),
        };
        let effective_device = match &resolution.effective_device {
            RustEffectiveRerankerDevice::Cpu => {
                PyEffectiveEmbedDevice { kind: "cpu".to_string(), cuda_device: None }
            }
            RustEffectiveRerankerDevice::Cuda(info) => PyEffectiveEmbedDevice {
                kind: "cuda".to_string(),
                cuda_device: Some(PyCudaDeviceInfo::from_rust(info)),
            },
        };
        Self {
            requested_policy,
            cuda_compiled: resolution.cuda_compiled,
            effective_device,
            visible_cuda_devices: resolution
                .visible_cuda_devices
                .iter()
                .map(PyCudaVisibleDevice::from_rust)
                .collect(),
            selected_cuda_uuid: resolution.selected_cuda_uuid.clone(),
            reason: resolution.reason.map(|reason| reason.as_str().to_string()),
        }
    }
}

/// Discrete-device global counter and raw control.
#[pyclass(
    module = "fathomdb._fathomdb",
    name = "GpuGlobalFreeMeasurement",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyGpuGlobalFreeMeasurement {
    /// Exact global_free discriminant.
    pub(super) kind: String,
    /// Requested raw bytes per control block.
    pub(super) control_allocation_request_bytes: u64,
    /// Number of resident raw blocks.
    pub(super) control_block_count: usize,
    /// Free bytes before the decisive block.
    pub(super) control_free_before_bytes: u64,
    /// Free bytes while that block is live.
    pub(super) control_free_after_bytes: u64,
    /// Signed raw-control before-minus-after delta.
    pub(super) control_delta_bytes: i128,
    /// Canonical selected-device consumer precondition.
    pub(super) sole_gpu_consumer_precondition: String,
}

/// Integrated-device private USED model and control proof.
#[pyclass(
    module = "fathomdb._fathomdb",
    name = "GpuPrivatePoolUsedMeasurement",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyGpuPrivatePoolUsedMeasurement {
    /// Exact private_pool_used discriminant.
    pub(super) kind: String,
    /// Checked uint64 context ID as lossless decimal text.
    pub(super) context_id: String,
    /// Opaque retained private-pool identity.
    pub(super) pool_identity: String,
    /// Current USED before model load.
    pub(super) used_before_bytes: u64,
    /// Current USED after checked model load.
    pub(super) used_after_bytes: u64,
    /// Signed USED after-minus-before model delta.
    pub(super) delta_bytes: i128,
    /// Exact same-pool control request.
    pub(super) control_request_bytes: u64,
    /// Post-forward USED control baseline.
    pub(super) control_before_bytes: u64,
    /// USED while the completed control is live.
    pub(super) control_live_bytes: u64,
    /// USED after checked control release.
    pub(super) control_released_bytes: u64,
    /// Canonical same-pool exclusivity precondition.
    pub(super) pool_exclusivity_precondition: String,
}

#[derive(Clone)]
pub(super) enum PyGpuAllocationMeasurement {
    GlobalFree(PyGpuGlobalFreeMeasurement),
    PrivatePoolUsed(PyGpuPrivatePoolUsedMeasurement),
}

impl<'py> IntoPyObject<'py> for PyGpuAllocationMeasurement {
    type Target = PyAny;
    type Output = Bound<'py, PyAny>;
    type Error = PyErr;

    fn into_pyobject(self, py: Python<'py>) -> Result<Self::Output, Self::Error> {
        Ok(match self {
            Self::GlobalFree(value) => Py::new(py, value)?.into_bound(py).into_any(),
            Self::PrivatePoolUsed(value) => Py::new(py, value)?.into_bound(py).into_any(),
        })
    }
}

/// Current witness with exactly one frozen method-specific Python object.
#[pyclass(
    module = "fathomdb._fathomdb",
    name = "GpuAllocationWitness",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyGpuAllocationWitness {
    /// Current v2 schema.
    pub(super) schema: String,
    /// PID of the witness process.
    pub(super) process_id: u32,
    /// Checked actual INTEGRATED attribute.
    pub(super) device_integrated: bool,
    /// Ordinal requested by policy.
    pub(super) device_ordinal_requested: usize,
    /// Ordinal retained by the model device.
    pub(super) device_ordinal_actual: usize,
    /// Driver UUID of the witnessed device.
    pub(super) device_uuid: String,
    /// Driver device name.
    pub(super) device_name: String,
    /// Driver compute capability.
    pub(super) compute_capability: String,
    /// Actual global diagnostic free bytes before load.
    pub(super) free_before_bytes: u64,
    /// Actual global diagnostic free bytes after load.
    pub(super) free_after_bytes: u64,
    /// Actual global total bytes.
    pub(super) total_bytes: u64,
    /// Signed global before-minus-after diagnostic delta.
    pub(super) delta_bytes: i128,
    /// Declared method-specific model floor.
    pub(super) delta_floor_bytes: u64,
    /// Dimension of the actual model forward.
    pub(super) embedded_vector_dim: usize,
    /// Exact tagged measurement; no irrelevant optional fields.
    pub(super) measurement: PyGpuAllocationMeasurement,
}

impl PyGpuAllocationWitness {
    pub(super) fn from_rust(witness: &RustGpuAllocationWitness) -> Self {
        let measurement = match &witness.measurement {
            fathomdb_embedder::GpuAllocationMeasurement::GlobalFree {
                control_allocation_request_bytes,
                control_block_count,
                control_free_before_bytes,
                control_free_after_bytes,
                control_delta_bytes,
                sole_gpu_consumer_precondition,
            } => PyGpuAllocationMeasurement::GlobalFree(PyGpuGlobalFreeMeasurement {
                kind: "global_free".into(),
                control_allocation_request_bytes: *control_allocation_request_bytes,
                control_block_count: *control_block_count,
                control_free_before_bytes: *control_free_before_bytes,
                control_free_after_bytes: *control_free_after_bytes,
                control_delta_bytes: *control_delta_bytes,
                sole_gpu_consumer_precondition: sole_gpu_consumer_precondition.clone(),
            }),
            fathomdb_embedder::GpuAllocationMeasurement::PrivatePoolUsed {
                context_id,
                pool_identity,
                used_before_bytes,
                used_after_bytes,
                delta_bytes,
                control_request_bytes,
                control_before_bytes,
                control_live_bytes,
                control_released_bytes,
                pool_exclusivity_precondition,
            } => PyGpuAllocationMeasurement::PrivatePoolUsed(PyGpuPrivatePoolUsedMeasurement {
                kind: "private_pool_used".into(),
                context_id: context_id.clone(),
                pool_identity: pool_identity.clone(),
                used_before_bytes: *used_before_bytes,
                used_after_bytes: *used_after_bytes,
                delta_bytes: *delta_bytes,
                control_request_bytes: *control_request_bytes,
                control_before_bytes: *control_before_bytes,
                control_live_bytes: *control_live_bytes,
                control_released_bytes: *control_released_bytes,
                pool_exclusivity_precondition: pool_exclusivity_precondition.clone(),
            }),
        };
        Self {
            schema: TEGRA_GPU_ALLOCATION_WITNESS_SCHEMA.to_owned(),
            process_id: witness.process_id,
            device_integrated: witness.device_integrated,
            device_ordinal_requested: witness.device_ordinal_requested,
            device_ordinal_actual: witness.device_ordinal_actual,
            device_uuid: witness.device_uuid.clone(),
            device_name: witness.device_name.clone(),
            compute_capability: witness.compute_capability.clone(),
            free_before_bytes: witness.free_before_bytes,
            free_after_bytes: witness.free_after_bytes,
            total_bytes: witness.total_bytes,
            delta_bytes: witness.delta_bytes,
            delta_floor_bytes: witness.delta_floor_bytes,
            embedded_vector_dim: witness.embedded_vector_dim,
            measurement,
        }
    }
}

#[pyclass(module = "fathomdb._fathomdb", name = "OpenReport", frozen, get_all)]
pub(super) struct PyOpenReport {
    pub(super) schema_version_before: u32,
    pub(super) schema_version_after: u32,
    pub(super) migration_steps: Vec<PyMigrationStepReport>,
    pub(super) embedder_warmup_ms: u64,
    pub(super) query_backend: String,
    pub(super) default_embedder: PyEmbedderIdentity,
    // EU-5a1/5a2/5b — surfaced to Python verbatim (snake_case).
    /// Wall-time milliseconds the EU-3 loader spent fetching default-
    /// embedder weights, or `None` on full cache hit / caller-supplied
    /// embedder. See `dev/design/embedder.md` §7.
    pub(super) embedder_download_ms: Option<u64>,
    /// Structured loader events (downloads, cache hits, mean-vec pin).
    /// Each item is a `dict` keyed by `"kind"` with variant-specific
    /// payload keys. See [`embedder_event_to_py`] for the per-variant
    /// shape.
    pub(super) embedder_events: Vec<Py<PyAny>>,
    /// Static identity capability — true when the configured default
    /// embedder requires mean-centering (e.g. bge-small).
    pub(super) embedder_mean_centering_required: bool,
    /// Dynamic workspace state — true iff
    /// `_fathomdb_embedder_profiles.mean_vec IS NOT NULL`.
    pub(super) embedder_mean_vec_pinned: bool,
    /// Strict CPU/CUDA selection used to construct the embedder, or `None` when
    /// no embedder was configured.
    pub(super) embedder_device_resolution: Option<PyDeviceResolution>,
    pub(super) reranker_device_resolution: Option<PyDeviceResolution>,
    /// 0.8.23 Slice 80.6 (D-80.6-6, AC80-6) — the in-process GPU allocation
    /// witness, or `None` when this open measured none.
    ///
    /// `None` means **no witness was taken**, never "a witness measured
    /// nothing": a zero, negative, or below-floor allocation delta is a typed
    /// failure inside the witness and fails the open, so a zero-valued record
    /// is not reachable here.
    pub(super) embedder_gpu_allocation_witness: Option<PyGpuAllocationWitness>,
    /// SHA-256 (lowercase hex) of the engine's effective query stop words.
    pub(super) stop_words_sha256: String,
    /// True when this binary was compiled with the `default-reranker` feature.
    pub(super) reranker_compiled: bool,
    /// True when this binary was compiled with CUDA support (`embed-cuda` or `rerank-cuda`).
    pub(super) cuda_compiled: bool,
    /// True when local reranking is ready without network download or GPU allocation.
    pub(super) rerank_available: bool,
}

impl PyOpenReport {
    pub(super) fn from_rust(py: Python<'_>, r: &RustOpenReport) -> Self {
        let embedder_events =
            r.embedder_events.iter().map(|ev| embedder_event_to_py(py, ev)).collect();
        Self {
            schema_version_before: r.schema_version_before,
            schema_version_after: r.schema_version_after,
            migration_steps: r
                .migration_steps
                .iter()
                .map(PyMigrationStepReport::from_rust)
                .collect(),
            embedder_warmup_ms: r.embedder_warmup_ms,
            query_backend: r.query_backend.to_string(),
            default_embedder: PyEmbedderIdentity::from_rust(&r.default_embedder),
            embedder_download_ms: r.embedder_download_ms,
            embedder_events,
            embedder_mean_centering_required: r.embedder_mean_centering_required,
            embedder_mean_vec_pinned: r.embedder_mean_vec_pinned,
            embedder_device_resolution: r
                .embedder_device_resolution
                .as_ref()
                .map(PyDeviceResolution::from_rust),
            reranker_device_resolution: r
                .reranker_device_resolution
                .as_ref()
                .map(PyDeviceResolution::from_reranker),
            embedder_gpu_allocation_witness: r
                .embedder_gpu_allocation_witness
                .as_ref()
                .map(PyGpuAllocationWitness::from_rust),
            stop_words_sha256: r.stop_words_sha256.clone(),
            reranker_compiled: r.reranker_compiled,
            cuda_compiled: r.cuda_compiled,
            rerank_available: r.rerank_available,
        }
    }
}

/// Serialise one [`RustEmbedderEvent`] as a Python `dict`. The `kind`
/// key carries the variant name (`"DefaultEmbedderDownload"`,
/// `"DefaultEmbedderCacheHit"`, `"MeanVecPinned"`); the remaining keys
/// carry the variant payload in snake_case. We pick a dict (rather than
/// a per-variant `#[pyclass]`) so callers can pattern-match on the
/// `"kind"` discriminant without importing leaf classes.
pub(super) fn embedder_event_to_py(py: Python<'_>, ev: &RustEmbedderEvent) -> Py<PyAny> {
    let dict = PyDict::new(py);
    match ev {
        RustEmbedderEvent::DefaultEmbedderDownload {
            file,
            url,
            bytes,
            sha256,
            cache_path,
            duration_ms,
        } => {
            let _ = dict.set_item("kind", "DefaultEmbedderDownload");
            let _ = dict.set_item("file", file);
            let _ = dict.set_item("url", url);
            let _ = dict.set_item("bytes", *bytes);
            let _ = dict.set_item("sha256", sha256);
            let _ = dict.set_item("cache_path", cache_path.display().to_string());
            let _ = dict.set_item("duration_ms", *duration_ms);
        }
        RustEmbedderEvent::DefaultEmbedderCacheHit { file, sha256, cache_path } => {
            let _ = dict.set_item("kind", "DefaultEmbedderCacheHit");
            let _ = dict.set_item("file", file);
            let _ = dict.set_item("sha256", sha256);
            let _ = dict.set_item("cache_path", cache_path.display().to_string());
        }
        RustEmbedderEvent::MeanVecPinned { dim, doc_count } => {
            let _ = dict.set_item("kind", "MeanVecPinned");
            let _ = dict.set_item("dim", *dim);
            let _ = dict.set_item("doc_count", *doc_count);
        }
        RustEmbedderEvent::MeanVecRecomputed { dim, doc_count, trigger } => {
            let _ = dict.set_item("kind", "MeanVecRecomputed");
            let _ = dict.set_item("dim", *dim);
            let _ = dict.set_item("doc_count", *doc_count);
            let _ = dict.set_item("trigger", trigger.as_str());
        }
    }
    dict.into()
}

#[pyclass(name = "BackupReport", get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyBackupReport {
    pub(super) path: String,
    pub(super) sha256: String,
    pub(super) bytes: u64,
    pub(super) schema_version: u32,
}

impl PyBackupReport {
    pub(super) fn from_rust(r: RustBackupReport) -> Self {
        Self {
            path: r.path.to_string_lossy().into_owned(),
            sha256: r.sha256,
            bytes: r.bytes,
            schema_version: r.schema_version,
        }
    }
}

#[pyclass(name = "CompactReport", get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyCompactReport {
    pub(super) auto_vacuum_mode: String,
    pub(super) page_count_before: u64,
    pub(super) page_count_after: u64,
    pub(super) freelist_before: u64,
    pub(super) freelist_after: u64,
    pub(super) pages_reclaimed: u64,
    pub(super) wal_busy: u32,
    pub(super) wal_log: u32,
    pub(super) wal_checkpointed: u32,
    pub(super) vector_chunks_compacted: u64,
}

impl PyCompactReport {
    pub(super) fn from_rust(r: RustCompactReport) -> Self {
        Self {
            auto_vacuum_mode: r.auto_vacuum_mode,
            page_count_before: r.page_count_before,
            page_count_after: r.page_count_after,
            freelist_before: r.freelist_before,
            freelist_after: r.freelist_after,
            pages_reclaimed: r.pages_reclaimed,
            wal_busy: r.wal_busy,
            wal_log: r.wal_log,
            wal_checkpointed: r.wal_checkpointed,
            vector_chunks_compacted: r.vector_chunks_compacted,
        }
    }
}

#[pyclass(name = "EngineStatus", get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyEngineStatus {
    pub(super) wal_bytes: u64,
    pub(super) wal_exists: bool,
    pub(super) wal_warning_threshold_bytes: u64,
    pub(super) wal_growth_warning: bool,
    pub(super) wal_replication_mode: String,
    pub(super) is_readonly: bool,
}

impl PyEngineStatus {
    pub(super) fn from_rust(s: RustEngineStatus) -> Self {
        Self {
            wal_bytes: s.wal_bytes,
            wal_exists: s.wal_exists,
            wal_warning_threshold_bytes: s.wal_warning_threshold_bytes,
            wal_growth_warning: s.wal_growth_warning,
            wal_replication_mode: s.wal_replication_mode.as_str().to_string(),
            is_readonly: s.is_readonly,
        }
    }
}
