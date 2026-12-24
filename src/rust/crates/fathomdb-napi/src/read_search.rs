use super::*;

// ===== read.* (G2/G3) =================================================
//
// Slice 30 — the governed `read.*` namespace native fns. `read.get` /
// `read.getMany` are active-only point lookups by `logicalId` (not-found is a
// normal `null`, never a thrown error — a typed NotFound class is reserved-gap
// Slice 31). `read.collection` / `read.mutations` are the paginated op-store
// read-back with a MANDATORY limit + after-id cursor. All four ride the engine's
// ReaderWorkerPool DEFERRED-tx path; the binding only marshals.

/// Slice 30 (G3) — options for `read.collection` / `read.mutations`. `limit` is
/// MANDATORY (no default — the engine clamps it to the ~1M cap); `afterId` is
/// the exclusive cursor.
/// 0.8.20 Slice 10b (R-20-RV / R-20-NV) — the TypeScript face of `ReadView`.
///
/// Idiomatic `camelCase`; every field is optional and every one defaults to the
/// STRICT view, so omitting `view` entirely reproduces the shipped read
/// behaviour exactly.
///
/// World-time only — there is deliberately no `historyAsOf`.
#[napi(object)]
pub struct PropertyEntry {
    pub key: String,
    /// `"string"` | `"int"` | `"float"` | `"bool"`
    pub value_type: String,
    pub string_val: Option<String>,
    /// Exact decimal text for 64-bit signed integer (`i64`).
    pub int_val: Option<String>,
    pub float_val: Option<f64>,
    pub bool_val: Option<bool>,
}

#[napi(object)]
pub struct PropertyScalarInput {
    /// `"string"` | `"int"` | `"float"` | `"bool"`
    pub value_type: String,
    pub string_val: Option<String>,
    /// Exact decimal text for 64-bit signed integer (`i64`).
    pub int_val: Option<String>,
    pub float_val: Option<f64>,
    pub bool_val: Option<bool>,
}

#[napi(object)]
pub struct PropertyPredicateInput {
    pub key: Option<String>,
    pub op: String,
    /// `"string"` | `"int"` | `"float"` | `"bool"` (for `Compare` leaves).
    pub value_type: Option<String>,
    pub string_val: Option<String>,
    pub int_val: Option<String>,
    pub float_val: Option<f64>,
    pub bool_val: Option<bool>,
    /// Homogeneous scalar list for `In` (`op == "in"`).
    pub values: Option<Vec<PropertyScalarInput>>,
    /// Recursive child predicates for `And`/`Or` (`op == "and" | "or"`).
    pub predicates: Option<Vec<PropertyPredicateInput>>,
}

pub(crate) fn property_map_to_napi(props: Option<&RustPropertyMap>) -> Option<Vec<PropertyEntry>> {
    let map = props?;
    if map.is_empty() {
        return None;
    }
    Some(
        map.iter()
            .map(|(k, v)| match v {
                RustPropertyValue::String(s) => PropertyEntry {
                    key: k.clone(),
                    value_type: "string".to_string(),
                    string_val: Some(s.clone()),
                    int_val: None,
                    float_val: None,
                    bool_val: None,
                },
                RustPropertyValue::Int(i) => PropertyEntry {
                    key: k.clone(),
                    value_type: "int".to_string(),
                    string_val: None,
                    int_val: Some(i.to_string()),
                    float_val: None,
                    bool_val: None,
                },
                RustPropertyValue::Float(f) => PropertyEntry {
                    key: k.clone(),
                    value_type: "float".to_string(),
                    string_val: None,
                    int_val: None,
                    float_val: Some(if *f == 0.0 { 0.0 } else { *f }),
                    bool_val: None,
                },
                RustPropertyValue::Bool(b) => PropertyEntry {
                    key: k.clone(),
                    value_type: "bool".to_string(),
                    string_val: None,
                    int_val: None,
                    float_val: None,
                    bool_val: Some(*b),
                },
            })
            .collect(),
    )
}

fn property_scalar_from_rust(v: &RustPropertyValue) -> PropertyScalarInput {
    match v {
        RustPropertyValue::String(s) => PropertyScalarInput {
            value_type: "string".to_string(),
            string_val: Some(s.clone()),
            int_val: None,
            float_val: None,
            bool_val: None,
        },
        RustPropertyValue::Int(i) => PropertyScalarInput {
            value_type: "int".to_string(),
            string_val: None,
            int_val: Some(i.to_string()),
            float_val: None,
            bool_val: None,
        },
        RustPropertyValue::Float(f) => PropertyScalarInput {
            value_type: "float".to_string(),
            string_val: None,
            int_val: None,
            float_val: Some(if *f == 0.0 { 0.0 } else { *f }),
            bool_val: None,
        },
        RustPropertyValue::Bool(b) => PropertyScalarInput {
            value_type: "bool".to_string(),
            string_val: None,
            int_val: None,
            float_val: None,
            bool_val: Some(*b),
        },
    }
}

fn property_predicate_from_rust(p: &RustPropertyPredicate) -> PropertyPredicateInput {
    match p {
        RustPropertyPredicate::Compare { key, op, value } => {
            let scalar = property_scalar_from_rust(value);
            PropertyPredicateInput {
                key: Some(key.clone()),
                op: op.as_str().to_string(),
                value_type: Some(scalar.value_type),
                string_val: scalar.string_val,
                int_val: scalar.int_val,
                float_val: scalar.float_val,
                bool_val: scalar.bool_val,
                values: None,
                predicates: None,
            }
        }
        RustPropertyPredicate::In { key, values } => PropertyPredicateInput {
            key: Some(key.clone()),
            op: "in".to_string(),
            value_type: None,
            string_val: None,
            int_val: None,
            float_val: None,
            bool_val: None,
            values: Some(values.iter().map(property_scalar_from_rust).collect()),
            predicates: None,
        },
        RustPropertyPredicate::And(children) => PropertyPredicateInput {
            key: None,
            op: "and".to_string(),
            value_type: None,
            string_val: None,
            int_val: None,
            float_val: None,
            bool_val: None,
            values: None,
            predicates: Some(children.iter().map(property_predicate_from_rust).collect()),
        },
        RustPropertyPredicate::Or(children) => PropertyPredicateInput {
            key: None,
            op: "or".to_string(),
            value_type: None,
            string_val: None,
            int_val: None,
            float_val: None,
            bool_val: None,
            values: None,
            predicates: Some(children.iter().map(property_predicate_from_rust).collect()),
        },
    }
}

pub(crate) fn property_predicates_from_rust(
    preds: &[RustPropertyPredicate],
) -> Option<Vec<PropertyPredicateInput>> {
    if preds.is_empty() {
        return None;
    }
    Some(preds.iter().map(property_predicate_from_rust).collect())
}

fn rust_property_value_tag_napi(val: &RustPropertyValue) -> u8 {
    match val {
        RustPropertyValue::String(_) => 1,
        RustPropertyValue::Int(_) => 2,
        RustPropertyValue::Float(_) => 3,
        RustPropertyValue::Bool(_) => 4,
    }
}

fn property_scalar_input_to_rust(
    value_type: &str,
    string_val: Option<String>,
    int_val: Option<String>,
    float_val: Option<f64>,
    bool_val: Option<bool>,
) -> Result<RustPropertyValue> {
    match value_type {
        "string" => {
            let s = string_val.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "string property predicate requires stringVal",
                    JsonValue::Null,
                )
            })?;
            validate_ffi_string_napi(&s)?;
            if s.contains('\x1e') {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate string value must not contain record separator bytes",
                    JsonValue::Null,
                ));
            }
            Ok(RustPropertyValue::String(s))
        }
        "int" => {
            let text = int_val.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "int property predicate requires intVal",
                    JsonValue::Null,
                )
            })?;
            let i = text.parse::<i64>().map_err(|_| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "integer property predicate out of signed 64-bit range",
                    JsonValue::Null,
                )
            })?;
            Ok(RustPropertyValue::Int(i))
        }
        "float" => {
            let f = float_val.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "float property predicate requires floatVal",
                    JsonValue::Null,
                )
            })?;
            if !f.is_finite() {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "float property predicate must be finite",
                    JsonValue::Null,
                ));
            }
            Ok(RustPropertyValue::Float(if f == 0.0 { 0.0 } else { f }))
        }
        "bool" => {
            let b = bool_val.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "bool property predicate requires boolVal",
                    JsonValue::Null,
                )
            })?;
            Ok(RustPropertyValue::Bool(b))
        }
        other => Err(typed_error(
            CODE_INVALID_FILTER,
            format!("unknown property value type {other:?}"),
            JsonValue::Null,
        )),
    }
}

fn property_predicate_node_input_to_rust(
    pred: PropertyPredicateInput,
    depth: usize,
    total_terms: &mut usize,
    total_binds: &mut usize,
) -> Result<RustPropertyPredicate> {
    validate_ffi_string_napi(&pred.op)?;
    match pred.op.as_str() {
        "and" | "or" => {
            let next_depth = depth + 1;
            if next_depth > fathomdb_engine::MAX_PREDICATE_DEPTH {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate group exceeds maximum nesting depth of 2",
                    JsonValue::Null,
                ));
            }
            let children_in = pred.predicates.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate boolean group requires predicates",
                    JsonValue::Null,
                )
            })?;
            if children_in.is_empty() {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate boolean group must be non-empty",
                    JsonValue::Null,
                ));
            }
            if children_in.len() > fathomdb_engine::MAX_GROUP_BRANCHES {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate boolean group exceeds maximum of 8 branches",
                    JsonValue::Null,
                ));
            }
            let mut children = Vec::with_capacity(children_in.len());
            for child in children_in {
                children.push(property_predicate_node_input_to_rust(
                    child,
                    next_depth,
                    total_terms,
                    total_binds,
                )?);
            }
            if pred.op == "and" {
                Ok(RustPropertyPredicate::And(children))
            } else {
                Ok(RustPropertyPredicate::Or(children))
            }
        }
        "in" => {
            *total_terms += 1;
            if *total_terms > fathomdb_engine::MAX_TOTAL_PREDICATE_TERMS {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate expression exceeds maximum of 64 leaf terms",
                    JsonValue::Null,
                ));
            }
            let key = pred.key.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "property `in` predicate requires key",
                    JsonValue::Null,
                )
            })?;
            validate_ffi_string_napi(&key)?;
            if key.is_empty() || key.contains('\x1e') {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate key must be non-empty and contain no record separator bytes",
                    JsonValue::Null,
                ));
            }
            let raw_vals = pred.values.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "property `in` predicate requires values",
                    JsonValue::Null,
                )
            })?;
            if raw_vals.is_empty() {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property `in` predicate values must be non-empty",
                    JsonValue::Null,
                ));
            }
            if raw_vals.len() > fathomdb_engine::MAX_IN_LIST_CARDINALITY {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property `in` predicate exceeds maximum cardinality of 64 items",
                    JsonValue::Null,
                ));
            }
            *total_binds += raw_vals.len();
            if *total_binds > fathomdb_engine::MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate expression exceeds maximum of 512 bind values",
                    JsonValue::Null,
                ));
            }
            let mut values = Vec::with_capacity(raw_vals.len());
            for sv in raw_vals {
                values.push(property_scalar_input_to_rust(
                    &sv.value_type,
                    sv.string_val,
                    sv.int_val,
                    sv.float_val,
                    sv.bool_val,
                )?);
            }
            let first_tag = rust_property_value_tag_napi(&values[0]);
            for v in &values[1..] {
                if rust_property_value_tag_napi(v) != first_tag {
                    return Err(typed_error(
                        CODE_INVALID_FILTER,
                        "property `in` predicate values must be homogeneous scalar types",
                        JsonValue::Null,
                    ));
                }
            }
            Ok(RustPropertyPredicate::In { key, values })
        }
        other => {
            *total_terms += 1;
            if *total_terms > fathomdb_engine::MAX_TOTAL_PREDICATE_TERMS {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate expression exceeds maximum of 64 leaf terms",
                    JsonValue::Null,
                ));
            }
            *total_binds += 1;
            if *total_binds > fathomdb_engine::MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate expression exceeds maximum of 512 bind values",
                    JsonValue::Null,
                ));
            }
            let key = pred.key.ok_or_else(|| {
                typed_error(CODE_INVALID_FILTER, "property predicate requires key", JsonValue::Null)
            })?;
            validate_ffi_string_napi(&key)?;
            if key.is_empty() || key.contains('\x1e') {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate key must be non-empty and contain no record separator bytes",
                    JsonValue::Null,
                ));
            }
            let op = RustPropertyComparisonOp::parse(other).ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    format!(
                        "unknown property predicate op {other:?}; expected eq/ne/lt/lte/gt/gte/in/and/or"
                    ),
                    JsonValue::Null,
                )
            })?;
            let value_type = pred.value_type.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "property predicate requires valueType",
                    JsonValue::Null,
                )
            })?;
            let value = property_scalar_input_to_rust(
                &value_type,
                pred.string_val,
                pred.int_val,
                pred.float_val,
                pred.bool_val,
            )?;
            if matches!(value, RustPropertyValue::Bool(_))
                && matches!(
                    op,
                    RustPropertyComparisonOp::Lt
                        | RustPropertyComparisonOp::Lte
                        | RustPropertyComparisonOp::Gt
                        | RustPropertyComparisonOp::Gte
                )
            {
                return Err(typed_error(
                    CODE_INVALID_FILTER,
                    "ordering operators are invalid for boolean properties",
                    JsonValue::Null,
                ));
            }
            Ok(RustPropertyPredicate::Compare { key, op, value })
        }
    }
}

pub(crate) fn property_predicate_input_to_rust(
    pred: PropertyPredicateInput,
) -> Result<RustPropertyPredicate> {
    let mut terms = 0usize;
    let mut binds = 0usize;
    property_predicate_node_input_to_rust(pred, 0, &mut terms, &mut binds)
}

pub(crate) fn property_predicates_input_to_rust(
    preds: Vec<PropertyPredicateInput>,
) -> Result<Vec<RustPropertyPredicate>> {
    let mut out = Vec::with_capacity(preds.len());
    let mut terms = 0usize;
    let mut binds = 0usize;
    for pred in preds {
        out.push(property_predicate_node_input_to_rust(pred, 0, &mut terms, &mut binds)?);
    }
    Ok(out)
}

#[napi(object)]
pub struct OperationalCollectionInfo {
    pub name: String,
    pub kind: String,
    pub schema_json: String,
    pub retention_json: String,
    pub format_version: i64,
    pub created_at: i64,
}

impl OperationalCollectionInfo {
    pub(crate) fn from_rust(c: &RustOperationalCollectionInfo) -> Self {
        Self {
            name: c.name.clone(),
            kind: c.kind.clone(),
            schema_json: c.schema_json.clone(),
            retention_json: c.retention_json.clone(),
            format_version: c.format_version,
            created_at: c.created_at,
        }
    }
}

fn u64_to_safe_js_i64(value: u64) -> Result<i64> {
    const JS_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
    if value > JS_MAX_SAFE_INTEGER {
        return Err(typed_error(
            CODE_STORAGE,
            format!("catalog integer {value} exceeds JS Number.MAX_SAFE_INTEGER"),
            JsonValue::Null,
        ));
    }
    Ok(value as i64)
}

#[napi(object)]
pub struct CatalogBoundsV1 {
    pub section_item_cap: u32,
    pub row_scan_cap: i64,
    pub response_byte_cap: i64,
    pub name_preview_bytes: u32,
    pub work_deadline_ms: i64,
    pub examined: i64,
    pub metadata_bytes: i64,
    pub reserved_envelope_bytes: i64,
}

impl CatalogBoundsV1 {
    pub(crate) fn from_rust(b: &RustCatalogBoundsV1) -> Result<Self> {
        Ok(Self {
            section_item_cap: b.section_item_cap,
            row_scan_cap: u64_to_safe_js_i64(b.row_scan_cap)?,
            response_byte_cap: u64_to_safe_js_i64(b.response_byte_cap)?,
            name_preview_bytes: b.name_preview_bytes,
            work_deadline_ms: u64_to_safe_js_i64(b.work_deadline_ms)?,
            examined: u64_to_safe_js_i64(b.examined)?,
            metadata_bytes: u64_to_safe_js_i64(b.metadata_bytes)?,
            reserved_envelope_bytes: u64_to_safe_js_i64(b.reserved_envelope_bytes)?,
        })
    }
}

#[napi(object)]
pub struct CatalogKindCountV1 {
    pub kind: String,
    pub name_complete: bool,
    pub count: i64,
    pub exact: bool,
}

impl CatalogKindCountV1 {
    pub(crate) fn from_rust(k: &RustCatalogKindCountV1) -> Result<Self> {
        Ok(Self {
            kind: k.kind.clone(),
            name_complete: k.name_complete,
            count: u64_to_safe_js_i64(k.count)?,
            exact: k.exact,
        })
    }
}

#[napi(object)]
pub struct CatalogPropertyKeyV1 {
    pub entity_class: String,
    pub key: String,
    pub name_complete: bool,
    pub declared_filterable: bool,
    pub declared_searchable: bool,
}

impl CatalogPropertyKeyV1 {
    pub(crate) fn from_rust(p: &RustCatalogPropertyKeyV1) -> Self {
        Self {
            entity_class: p.entity_class.as_str().to_string(),
            key: p.key.clone(),
            name_complete: p.name_complete,
            declared_filterable: p.declared_filterable,
            declared_searchable: p.declared_searchable,
        }
    }
}

#[napi(object)]
pub struct CatalogCollectionEntryV1 {
    pub name: String,
    pub name_complete: bool,
    pub mode: String,
    pub engine_owned: bool,
    pub payload_available: bool,
    pub scoped_entry_count: Option<i64>,
    pub count_exact: bool,
}

impl CatalogCollectionEntryV1 {
    pub(crate) fn from_rust(c: &RustCatalogCollectionEntryV1) -> Result<Self> {
        Ok(Self {
            name: c.name.clone(),
            name_complete: c.name_complete,
            mode: c.mode.clone(),
            engine_owned: c.engine_owned,
            payload_available: c.payload_available,
            scoped_entry_count: c.scoped_entry_count.map(u64_to_safe_js_i64).transpose()?,
            count_exact: c.count_exact,
        })
    }
}

#[napi(object)]
pub struct CatalogProjectionEntryV1 {
    pub entity_class: String,
    pub name: String,
    pub name_complete: bool,
    pub roles: Vec<String>,
    pub fts: bool,
    pub vector: bool,
    pub dense_readiness: String,
}

impl CatalogProjectionEntryV1 {
    pub(crate) fn from_rust(p: &RustCatalogProjectionEntryV1) -> Self {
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

#[napi(object)]
pub struct CatalogEmbedderSummaryV1 {
    pub runtime_available: bool,
    pub runtime_unavailability_reason: String,
    pub profile_configured: bool,
    pub profile_name: Option<String>,
    pub profile_revision: Option<String>,
    pub dimension: Option<u32>,
    pub quant_mode: Option<String>,
}

impl CatalogEmbedderSummaryV1 {
    pub(crate) fn from_rust(e: &RustCatalogEmbedderSummaryV1) -> Self {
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

#[napi(object)]
pub struct CatalogNamespaceCountsV1 {
    pub nodes: i64,
    pub edges: i64,
    pub operational_state_entries: i64,
    pub operational_mutation_entries: i64,
    pub nodes_exact: bool,
    pub edges_exact: bool,
    pub operational_state_exact: bool,
    pub operational_mutations_exact: bool,
}

impl CatalogNamespaceCountsV1 {
    pub(crate) fn from_rust(n: &RustCatalogNamespaceCountsV1) -> Result<Self> {
        Ok(Self {
            nodes: u64_to_safe_js_i64(n.nodes)?,
            edges: u64_to_safe_js_i64(n.edges)?,
            operational_state_entries: u64_to_safe_js_i64(n.operational_state_entries)?,
            operational_mutation_entries: u64_to_safe_js_i64(n.operational_mutation_entries)?,
            nodes_exact: n.nodes_exact,
            edges_exact: n.edges_exact,
            operational_state_exact: n.operational_state_exact,
            operational_mutations_exact: n.operational_mutations_exact,
        })
    }
}

#[napi(object)]
pub struct CatalogV1 {
    pub schema_version: u32,
    pub db_schema_version: u32,
    pub exact: bool,
    pub time_capped: bool,
    pub collections_complete: bool,
    pub projections_complete: bool,
    pub kinds_complete: bool,
    pub edge_kinds_complete: bool,
    pub property_keys_complete: bool,
    pub operational_groups_complete: bool,
    pub bounds: CatalogBoundsV1,
    pub kinds: Vec<CatalogKindCountV1>,
    pub edge_kinds: Vec<CatalogKindCountV1>,
    pub property_keys: Vec<CatalogPropertyKeyV1>,
    pub operational_collections: Vec<CatalogCollectionEntryV1>,
    pub projections: Vec<CatalogProjectionEntryV1>,
    pub embedder: CatalogEmbedderSummaryV1,
    pub namespace_counts: CatalogNamespaceCountsV1,
}

impl CatalogV1 {
    pub(crate) fn from_rust(c: &RustCatalogV1) -> Result<Self> {
        Ok(Self {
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
            bounds: CatalogBoundsV1::from_rust(&c.bounds)?,
            kinds: c.kinds.iter().map(CatalogKindCountV1::from_rust).collect::<Result<Vec<_>>>()?,
            edge_kinds: c
                .edge_kinds
                .iter()
                .map(CatalogKindCountV1::from_rust)
                .collect::<Result<Vec<_>>>()?,
            property_keys: c.property_keys.iter().map(CatalogPropertyKeyV1::from_rust).collect(),
            operational_collections: c
                .operational_collections
                .iter()
                .map(CatalogCollectionEntryV1::from_rust)
                .collect::<Result<Vec<_>>>()?,
            projections: c.projections.iter().map(CatalogProjectionEntryV1::from_rust).collect(),
            embedder: CatalogEmbedderSummaryV1::from_rust(&c.embedder),
            namespace_counts: CatalogNamespaceCountsV1::from_rust(&c.namespace_counts)?,
        })
    }
}

#[napi(object)]
pub struct VisibilityStateV1 {
    pub schema_version: u32,
    pub database_id: String,
    pub generation: i64,
    pub nonce: String,
    pub canonical_write_boundary: i64,
    pub projection_cursor: i64,
}

impl VisibilityStateV1 {
    pub(crate) fn from_rust(s: &RustVisibilityStateV1) -> Self {
        Self {
            schema_version: s.schema_version,
            database_id: s.database_id.clone(),
            generation: s.generation as i64,
            nonce: s.nonce.clone(),
            canonical_write_boundary: s.canonical_write_boundary as i64,
            projection_cursor: s.projection_cursor as i64,
        }
    }
}

#[napi(object)]
pub struct ReadViewInput {
    /// Relax `superseded_at IS NULL` — include historical versions.
    pub include_superseded: Option<bool>,
    /// Relax `state = 'active'` — include non-active lifecycle states.
    pub include_inactive: Option<bool>,
    /// Relax the validity window entirely (ignores `validAsOf`).
    pub include_out_of_window: Option<bool>,
    /// Validity instant, INTEGER epoch SECONDS. Omitted = now.
    pub valid_as_of: Option<i64>,
}

/// Versioned validity and eligibility request for a frozen read context.
#[napi(object)]
pub struct ReadContextV1 {
    pub schema_version: u32,
    pub view: ReadViewInput,
    pub eligibility: SearchFilterInput,
}

/// Engine-minted database-local authenticated read context.
#[napi(object)]
pub struct FrozenReadContextV1 {
    pub schema_version: u32,
    pub effective_valid_at: i64,
    pub context: ReadContextV1,
    pub token: String,
}

pub(crate) fn search_filter_from_required_input(
    input: SearchFilterInput,
) -> Result<RustSearchFilter> {
    Ok(search_filter_input_to_rust(Some(input))?.unwrap_or_default())
}

fn is_napi_invalid_filter_error(err: &napi::Error) -> bool {
    serde_json::from_str::<serde_json::Value>(&err.reason)
        .ok()
        .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(|s| s == CODE_INVALID_FILTER))
        .unwrap_or(false)
}

pub(crate) fn read_context_to_rust(mut input: ReadContextV1) -> Result<RustReadContextV1> {
    if input.schema_version != 1 {
        return Err(typed_error(
            CODE_FROZEN_READ,
            "unsupported_schema_version at /schemaVersion",
            json!({ "reason": "unsupported_schema_version", "fieldPath": "/schemaVersion" }),
        ));
    }
    let view = read_view_or_default(Some(input.view));
    let raw_preds = input.eligibility.property_predicates.take();
    let mut eligibility = search_filter_from_required_input(input.eligibility)?;
    if let Some(preds) = raw_preds {
        eligibility.property_predicates =
            property_predicates_input_to_rust(preds).map_err(|err| {
                if is_napi_invalid_filter_error(&err) {
                    typed_error(
                        CODE_FROZEN_READ,
                        "context_invalid at /eligibility/propertyPredicates",
                        json!({
                            "reason": "context_invalid",
                            "fieldPath": "/eligibility/propertyPredicates"
                        }),
                    )
                } else {
                    err
                }
            })?;
    }
    RustReadContextV1::new(view, eligibility).map_err(engine_error_to_napi)
}

pub(crate) fn read_context_from_rust(context: &RustReadContextV1) -> ReadContextV1 {
    ReadContextV1 {
        schema_version: context.schema_version,
        view: ReadViewInput {
            include_superseded: Some(context.view.include_superseded),
            include_inactive: Some(context.view.include_inactive),
            include_out_of_window: Some(context.view.include_out_of_window),
            valid_as_of: context.view.valid_as_of,
        },
        eligibility: SearchFilterInput {
            source_type: context.eligibility.source_type.clone(),
            kind: context.eligibility.kind.clone(),
            created_after: context.eligibility.created_after,
            status: context.eligibility.status.clone(),
            attributes: Some(
                context
                    .eligibility
                    .attributes
                    .iter()
                    .map(|(name, value)| vec![name.clone(), value.clone()])
                    .collect(),
            ),
            property_predicates: property_predicates_from_rust(
                &context.eligibility.property_predicates,
            ),
        },
    }
}

pub(crate) fn frozen_context_to_rust(
    input: FrozenReadContextV1,
) -> Result<RustFrozenReadContextV1> {
    let context = input.context;
    let eligibility = context.eligibility;
    let attributes = eligibility
        .attributes
        .unwrap_or_default()
        .into_iter()
        .map(|pair| match pair.as_slice() {
            [name, value] => (name.clone(), value.clone()),
            _ => ("\0invalid-frozen-attribute-pair".to_string(), format!("{pair:?}")),
        })
        .collect();
    let property_predicates =
        property_predicates_input_to_rust(eligibility.property_predicates.unwrap_or_default())
            .map_err(|err| {
                if is_napi_invalid_filter_error(&err) {
                    typed_error(
                        CODE_FROZEN_READ,
                        "context_invalid at /context/eligibility/propertyPredicates",
                        json!({
                            "reason": "context_invalid",
                            "fieldPath": "/context/eligibility/propertyPredicates"
                        }),
                    )
                } else {
                    err
                }
            })?;
    let mut rust_eligibility = RustSearchFilter::default();
    rust_eligibility.source_type = eligibility.source_type;
    rust_eligibility.kind = eligibility.kind;
    rust_eligibility.created_after = eligibility.created_after;
    rust_eligibility.status = eligibility.status;
    rust_eligibility.attributes = attributes;
    rust_eligibility.property_predicates = property_predicates;
    Ok(RustFrozenReadContextV1 {
        schema_version: input.schema_version,
        effective_valid_at: input.effective_valid_at,
        context: RustReadContextV1 {
            schema_version: context.schema_version,
            view: read_view_or_default(Some(context.view)),
            eligibility: rust_eligibility,
        },
        token: input.token,
    })
}

pub(crate) fn frozen_context_from_rust(context: RustFrozenReadContextV1) -> FrozenReadContextV1 {
    FrozenReadContextV1 {
        schema_version: context.schema_version,
        effective_valid_at: context.effective_valid_at,
        context: read_context_from_rust(&context.context),
        token: context.token,
    }
}

/// An omitted `view` means the strict default view.
pub(crate) fn read_view_or_default(view: Option<ReadViewInput>) -> RustReadView {
    match view {
        None => RustReadView::default(),
        Some(v) => RustReadView {
            include_superseded: v.include_superseded.unwrap_or(false),
            include_inactive: v.include_inactive.unwrap_or(false),
            include_out_of_window: v.include_out_of_window.unwrap_or(false),
            valid_as_of: v.valid_as_of,
        },
    }
}

/// 0.8.20 Slice 10b (R-20-NV) — the TypeScript face of `BoundaryCrossing`.
#[napi(object)]
pub struct BoundaryCrossing {
    /// The node that crossed a validity boundary.
    pub node: NodeRecord,
    /// Set when the node BECAME VALID inside the interrogated interval.
    pub became_valid_at: Option<i64>,
    /// Set when the node BECAME INVALID inside the interrogated interval.
    pub became_invalid_at: Option<i64>,
}

impl BoundaryCrossing {
    pub(crate) fn from_rust(c: &RustBoundaryCrossing) -> Self {
        Self {
            node: NodeRecord::from_rust(&c.node),
            became_valid_at: c.became_valid_at,
            became_invalid_at: c.became_invalid_at,
        }
    }
}

#[napi(object)]
pub struct ReadCollectionOptions {
    pub after_id: Option<i64>,
    pub limit: i64,
}

#[napi(js_name = "readGet", ts_return_type = "Promise<NodeRecord | null>")]
pub fn read_get(
    env: Env,
    engine: &Engine,
    logical_id: String,
    view: Option<ReadViewInput>,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&logical_id)?;
    let view = read_view_or_default(view);
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let record = call_engine(move || inner.read_get(&logical_id, &view)).await?;
        Ok(record.as_ref().map(NodeRecord::from_rust))
    })
}

#[napi(js_name = "readGetMany", ts_return_type = "Promise<Array<NodeRecord | null>>")]
pub fn read_get_many(
    env: Env,
    engine: &Engine,
    logical_ids: Vec<String>,
    view: Option<ReadViewInput>,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    for id in &logical_ids {
        validate_ffi_string_napi(id)?;
    }
    let view = read_view_or_default(view);
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let rows = call_engine(move || inner.read_get_many(&logical_ids, &view)).await?;
        Ok(rows.iter().map(|r| r.as_ref().map(NodeRecord::from_rust)).collect::<Vec<_>>())
    })
}

#[napi(js_name = "readCollection", ts_return_type = "Promise<Array<OpStoreRow>>")]
pub fn read_collection(
    env: Env,
    engine: &Engine,
    collection: String,
    options: ReadCollectionOptions,
) -> Result<JsObject> {
    read_collection_napi(env, engine, collection, options)
}

#[napi(js_name = "readMutations", ts_return_type = "Promise<Array<OpStoreRow>>")]
pub fn read_mutations(
    env: Env,
    engine: &Engine,
    collection: String,
    options: ReadCollectionOptions,
) -> Result<JsObject> {
    read_collection_napi(env, engine, collection, options)
}

fn read_collection_napi(
    env: Env,
    engine: &Engine,
    collection: String,
    options: ReadCollectionOptions,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&collection)?;
    let after_id = options.after_id;
    // A negative limit is meaningless; clamp the floor to 0 (empty read). The
    // engine clamps the ceiling to the ~1M cap.
    let limit = options.limit.max(0) as usize;
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let rows = call_engine(move || inner.read_collection(&collection, after_id, limit)).await?;
        Ok(rows.iter().map(OpStoreRow::from_rust).collect::<Vec<_>>())
    })
}

// ===== read.list (G4 / Slice 35) ======================================

/// G4 (Slice 35) — predicate input for `readList`. Shape mirrors the TS
/// `Predicate` interface: `type` ∈ `{"eq","gt","gte","lt","lte"}`, `path`,
/// `value` (JS `string | number | boolean` — carried as `f64` for numbers).
#[napi(object)]
pub struct PredicateInput {
    /// Comparison type: "eq" | "gt" | "gte" | "lt" | "lte".
    pub r#type: String,
    /// JSON path from the allowlist (e.g. "$.status", "$.priority").
    pub path: String,
    /// String value for eq/gt/gte/lt/lte string comparisons.
    pub value_str: Option<String>,
    /// Integer value for numeric comparisons.
    pub value_int: Option<i64>,
    /// Boolean value for bool comparisons.
    pub value_bool: Option<bool>,
}

pub(crate) fn napi_predicate_to_rust(pred: PredicateInput) -> Result<RustPredicate> {
    // Determine the scalar value: bool > int > str (bool is also "truthy" int in JS).
    let scalar = if let Some(b) = pred.value_bool {
        RustScalarValue::Bool(b)
    } else if let Some(i) = pred.value_int {
        RustScalarValue::Integer(i)
    } else if let Some(s) = pred.value_str {
        RustScalarValue::Text(s)
    } else {
        return Err(typed_error(
            CODE_INVALID_FILTER,
            "predicate must have one of value_str, value_int, or value_bool",
            JsonValue::Null,
        ));
    };
    match pred.r#type.as_str() {
        "eq" => RustPredicate::json_path_eq(pred.path, scalar).map_err(engine_error_to_napi),
        "gt" => RustPredicate::json_path_compare(pred.path, RustComparisonOp::Gt, scalar)
            .map_err(engine_error_to_napi),
        "gte" => RustPredicate::json_path_compare(pred.path, RustComparisonOp::Gte, scalar)
            .map_err(engine_error_to_napi),
        "lt" => RustPredicate::json_path_compare(pred.path, RustComparisonOp::Lt, scalar)
            .map_err(engine_error_to_napi),
        "lte" => RustPredicate::json_path_compare(pred.path, RustComparisonOp::Lte, scalar)
            .map_err(engine_error_to_napi),
        other => Err(typed_error(
            CODE_INVALID_FILTER,
            format!("unknown predicate type '{other}'; expected eq/gt/gte/lt/lte"),
            JsonValue::Null,
        )),
    }
}

#[napi(js_name = "readList", ts_return_type = "Promise<Array<NodeRecord>>")]
pub fn read_list(
    env: Env,
    engine: &Engine,
    kind: String,
    predicates: Option<Vec<PredicateInput>>,
    limit: Option<i64>,
    view: Option<ReadViewInput>,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&kind)?;
    let mut rust_predicates: Vec<RustPredicate> = Vec::new();
    if let Some(plist) = predicates {
        for pred in plist {
            rust_predicates.push(napi_predicate_to_rust(pred)?);
        }
    }
    let limit = limit.unwrap_or(100).max(0) as usize;
    let view = read_view_or_default(view);
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let rows =
            call_engine(move || inner.read_list(&kind, &rust_predicates, limit, &view)).await?;
        Ok(rows.iter().map(NodeRecord::from_rust).collect::<Vec<_>>())
    })
}

/// 0.8.11 Slice 40 (#17) — one term of the unified `Filter` grammar. `term` ∈
/// `{"source_type","kind","created_after","status","json","property"}`. For
/// the four shorthand terms set `valueStr`/`valueInt`; for `json` set
/// `predicate`; for `property` set `propertyPredicate`.
#[napi(object)]
pub struct FilterTermInput {
    /// Discriminator: source_type | kind | created_after | status | json | property.
    pub term: String,
    /// String value for source_type/kind/status terms.
    pub value_str: Option<String>,
    /// Integer value for the created_after term (unix seconds).
    pub value_int: Option<i64>,
    /// The G4 predicate for a `json` term.
    pub predicate: Option<PredicateInput>,
    /// Typed inline-property predicate for a `property` term.
    pub property_predicate: Option<PropertyPredicateInput>,
}

pub(crate) fn napi_filter_term_to_rust(term: FilterTermInput) -> Result<RustFilterTerm> {
    match term.term.as_str() {
        "source_type" => term.value_str.map(RustFilterTerm::SourceType).ok_or_else(|| {
            typed_error(CODE_INVALID_FILTER, "source_type term requires valueStr", JsonValue::Null)
        }),
        "kind" => term.value_str.map(RustFilterTerm::Kind).ok_or_else(|| {
            typed_error(CODE_INVALID_FILTER, "kind term requires valueStr", JsonValue::Null)
        }),
        "created_after" => term.value_int.map(RustFilterTerm::CreatedAfter).ok_or_else(|| {
            typed_error(CODE_INVALID_FILTER, "created_after term requires valueInt", JsonValue::Null)
        }),
        "status" => term.value_str.map(RustFilterTerm::Status).ok_or_else(|| {
            typed_error(CODE_INVALID_FILTER, "status term requires valueStr", JsonValue::Null)
        }),
        "json" => {
            let pred = term.predicate.ok_or_else(|| {
                typed_error(CODE_INVALID_FILTER, "json term requires predicate", JsonValue::Null)
            })?;
            Ok(RustFilterTerm::Json(napi_predicate_to_rust(pred)?))
        }
        "property" => {
            let pred = term.property_predicate.ok_or_else(|| {
                typed_error(
                    CODE_INVALID_FILTER,
                    "property term requires propertyPredicate",
                    JsonValue::Null,
                )
            })?;
            Ok(RustFilterTerm::Property(property_predicate_input_to_rust(pred)?))
        }
        other => Err(typed_error(
            CODE_INVALID_FILTER,
            format!("unknown filter term '{other}'; expected source_type/kind/created_after/status/json/property"),
            JsonValue::Null,
        )),
    }
}

/// 0.8.11 Slice 40 (#17) — unified `Filter` → `read.list` backend. The engine
/// performs the authoritative total dispatch (Json `json_extract`;
/// SourceType/Kind constant-fold vs the partition kind).
#[napi(js_name = "readListFilter", ts_return_type = "Promise<Array<NodeRecord>>")]
pub fn read_list_filter(
    env: Env,
    engine: &Engine,
    kind: String,
    terms: Option<Vec<FilterTermInput>>,
    limit: Option<i64>,
    view: Option<ReadViewInput>,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&kind)?;
    let mut rust_terms: Vec<RustFilterTerm> = Vec::new();
    if let Some(tlist) = terms {
        for t in tlist {
            rust_terms.push(napi_filter_term_to_rust(t)?);
        }
    }
    let filter = RustFilter { terms: rust_terms };
    let limit = limit.unwrap_or(100).max(0) as usize;
    let inner = Arc::clone(&engine.inner);
    let view = read_view_or_default(view);
    spawn_napi_future(env, async move {
        let rows =
            call_engine(move || inner.read_list_filter(&kind, &filter, limit, &view)).await?;
        Ok(rows.iter().map(NodeRecord::from_rust).collect::<Vec<_>>())
    })
}

#[napi(js_name = "readCanonicalPage", ts_return_type = "Promise<NodePageV1>")]
pub fn read_canonical_page(
    env: Env,
    engine: &Engine,
    kind: String,
    context: FrozenReadContextV1,
    page: PageRequestV1,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&kind)?;
    let frozen = frozen_context_to_rust(context)?;
    let page = page.into_rust()?;
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        call_engine(move || inner.read_canonical_page(&kind, &frozen, &page))
            .await
            .map(NodePageV1::from_rust)
    })
}

#[napi(
    js_name = "readOperationalCollections",
    ts_return_type = "Promise<Array<OperationalCollectionInfo>>"
)]
pub fn read_operational_collections(env: Env, engine: &Engine) -> Result<JsObject> {
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let rows = call_engine(move || inner.read_operational_collections()).await?;
        Ok(rows.iter().map(OperationalCollectionInfo::from_rust).collect::<Vec<_>>())
    })
}

#[napi(js_name = "readVisibilityState", ts_return_type = "Promise<VisibilityStateV1>")]
pub fn read_visibility_state(env: Env, engine: &Engine) -> Result<JsObject> {
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let state = call_engine(move || inner.read_visibility_state()).await?;
        Ok(VisibilityStateV1::from_rust(&state))
    })
}

#[napi(js_name = "readCatalog", ts_return_type = "Promise<CatalogV1>")]
pub fn read_catalog(env: Env, engine: &Engine) -> Result<JsObject> {
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let catalog = call_engine(move || inner.read_catalog()).await?;
        CatalogV1::from_rust(&catalog)
    })
}

#[napi(
    js_name = "readOperationalCollectionInfo",
    ts_return_type = "Promise<OperationalCollectionInfo | null>"
)]
pub fn read_operational_collection_info(
    env: Env,
    engine: &Engine,
    name: String,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&name)?;
    if name.trim().is_empty() {
        return Err(typed_error(
            CODE_INVALID_ARGUMENT,
            "collection name must not be empty",
            JsonValue::Null,
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(typed_error(
            CODE_INVALID_ARGUMENT,
            "collection name must not contain control characters",
            JsonValue::Null,
        ));
    }
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let row = call_engine(move || inner.read_operational_collection_info(&name)).await?;
        Ok(row.as_ref().map(OperationalCollectionInfo::from_rust))
    })
}

#[napi(
    js_name = "readOperationalState",
    ts_return_type = "Promise<OperationalStateRecordV1 | null>"
)]
pub fn read_operational_state(
    env: Env,
    engine: &Engine,
    collection: String,
    record_key: String,
    context: Option<FrozenReadContextV1>,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&collection)?;
    validate_ffi_string_napi(&record_key)?;
    let frozen = context.map(frozen_context_to_rust).transpose()?;
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        let record = call_engine(move || {
            inner.read_operational_state(&collection, &record_key, frozen.as_ref())
        })
        .await?;
        Ok(record.as_ref().map(OperationalStateRecordV1::from_rust))
    })
}

#[napi(js_name = "readOperationalStatePage", ts_return_type = "Promise<OperationalStatePageV1>")]
pub fn read_operational_state_page(
    env: Env,
    engine: &Engine,
    collection: String,
    context: FrozenReadContextV1,
    page: PageRequestV1,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&collection)?;
    let frozen = frozen_context_to_rust(context)?;
    let page = page.into_rust()?;
    let inner = Arc::clone(&engine.inner);
    spawn_napi_future(env, async move {
        call_engine(move || inner.read_operational_state_page(&collection, &frozen, &page))
            .await
            .map(OperationalStatePageV1::from_rust)
    })
}

#[napi(object)]
pub struct SoftFallback {
    /// "vector" | "text" | "text_edge"
    pub branch: String,
}

/// The binding form of an engine degradation list: `None` when empty.
pub(crate) fn degradations_from_rust(
    degradations: &[fathomdb_engine::ArmDegradation],
) -> Option<Vec<ArmDegradation>> {
    (!degradations.is_empty()).then(|| {
        degradations
            .iter()
            .map(|entry| ArmDegradation {
                arm: branch_word(entry.arm).to_string(),
                reason: entry.reason.as_str().to_string(),
            })
            .collect()
    })
}

fn branch_word(branch: SoftFallbackBranch) -> &'static str {
    match branch {
        SoftFallbackBranch::Vector => "vector",
        SoftFallbackBranch::Text => "text",
        SoftFallbackBranch::TextEdge => "text_edge",
        SoftFallbackBranch::GraphArm => "graph_arm",
    }
}

/// One requested search arm that did not run (`arm`, spelled like
/// `SoftFallback.branch`) and why (`reason`, e.g. `"embedder_overloaded"`).
#[napi(object)]
pub struct ArmDegradation {
    pub arm: String,
    pub reason: String,
}

/// C-2 (0.8.19 / OPP-12 Phase-1, TC-8) — the typed id-space carrier for
/// [`SearchHit::id`], surfaced to JS as `{ space, value }`. `space` is the
/// lowercase discriminant (`"logical"` | `"content"` | `"passage"`), mirroring
/// the engine's `IdSpaceKind` enum (the C-2 binding — a typed carrier, not a
/// magic-prefixed string). `value` is the bare id (id-space prefix stripped).
#[napi(object)]
pub struct IdSpace {
    /// "logical" | "content" | "passage"
    pub space: String,
    /// The bare id value (id-space prefix stripped).
    pub value: String,
}

impl IdSpace {
    pub(crate) fn from_rust(id: &RustIdSpace) -> Self {
        Self { space: id.space.as_str().to_string(), value: id.value.clone() }
    }
}

#[napi(object)]
pub struct SearchHit {
    /// C-2 (0.8.19 / TC-8) — the typed, non-null, id-space-total hit id
    /// (`{ space, value }`). Governed hits are `logical` (`"l:"`), doc-seeded hits
    /// `content` (`"h:"`), synthetic passages `passage` (`"p:"`). Its `value`
    /// equals the pre-0.8.19 `stableId` (which this subsumes) so cross-session
    /// real-gold keying continues on `id`. The pre-C-2 positional `write_cursor`
    /// id is engine-internal and no longer surfaced.
    pub id: IdSpace,
    pub kind: String,
    pub body: String,
    /// Raw per-branch relevance: `vec_distance_l2` (vector) or `bm25()`
    /// (text). Not comparable across branches raw.
    pub score: f64,
    /// "vector" | "text"
    pub branch: String,
    /// Source-document provenance (`sourceId` in JS) — the identifier
    /// `eraseSource` consumes. TC-31 (0.8.20): populated on EVERY hit path, not
    /// just the graph arm. Node hits (text/vector) carry the node's own
    /// `source_id`; edge hits (edge-FTS, vector edge-fact) carry the edge's own;
    /// graph-arm hits carry the traversed edge's (unchanged). `null` only when
    /// the stored row really has NULL provenance: written before 0.8.20, or a
    /// governed row spared by the step-21 backfill under the TC-11 pin.
    pub source_id: Option<String>,
    /// 0.8.5 (EXP-0) — per-candidate CE score `ce_norm = sigmoid(ce_logit)`
    /// (`ceScore` in JS). Set only for hits inside the reranked pool; `null`
    /// otherwise (out-of-pool, identity path, or no CE model loaded).
    pub ce_score: Option<f64>,
    pub properties: Option<Vec<PropertyEntry>>,
}

impl SearchHit {
    pub(crate) fn from_rust(h: &RustSearchHit) -> Self {
        Self {
            id: IdSpace::from_rust(&h.id),
            kind: h.kind.clone(),
            body: h.body.clone(),
            score: h.score,
            branch: match h.branch {
                SoftFallbackBranch::Vector => "vector".to_string(),
                SoftFallbackBranch::Text => "text".to_string(),
                SoftFallbackBranch::TextEdge => "text_edge".to_string(),
                SoftFallbackBranch::GraphArm => "graph_arm".to_string(),
            },
            source_id: h.source_id.clone(),
            ce_score: h.ce_score,
            properties: property_map_to_napi(h.properties.as_ref()),
        }
    }
}

/// Slice 30 (G2) — an active canonical node row from `read.get` /
/// `read.getMany`. napi maps snake_case → camelCase JS (`logicalId`,
/// `writeCursor`).
#[napi(object)]
pub struct NodeRecord {
    pub logical_id: String,
    pub kind: String,
    pub body: String,
    pub write_cursor: i64,
    pub properties: Option<Vec<PropertyEntry>>,
}

impl NodeRecord {
    pub(crate) fn from_rust(r: &RustNodeRecord) -> Self {
        Self {
            logical_id: r.logical_id.clone(),
            kind: r.kind.clone(),
            body: r.body.clone(),
            write_cursor: r.write_cursor as i64,
            properties: property_map_to_napi(r.properties.as_ref()),
        }
    }
}

/// Slice 30 (G3) — one `operational_mutations` row from `read.collection` /
/// `read.mutations`. `id` is the after-id cursor key. napi maps snake_case →
/// camelCase JS (`recordKey`, `opKind`, `schemaId`, `writeCursor`).
#[napi(object)]
pub struct OpStoreRow {
    pub id: i64,
    pub collection: String,
    pub record_key: String,
    pub op_kind: String,
    pub payload: String,
    pub schema_id: Option<String>,
    pub write_cursor: i64,
}

impl OpStoreRow {
    pub(crate) fn from_rust(r: &RustOpStoreRow) -> Self {
        Self {
            id: r.id,
            collection: r.collection.clone(),
            record_key: r.record_key.clone(),
            op_kind: r.op_kind.clone(),
            payload: r.payload.clone(),
            schema_id: r.schema_id.clone(),
            write_cursor: r.write_cursor as i64,
        }
    }
}

#[napi(object)]
pub struct OperationalStateRecordV1 {
    pub schema_version: u32,
    pub collection: String,
    pub record_key: String,
    pub payload: String,
    pub schema_id: Option<String>,
    pub write_cursor: i64,
}

impl OperationalStateRecordV1 {
    pub(crate) fn from_rust(record: &RustOperationalStateRecordV1) -> Self {
        Self {
            schema_version: record.schema_version,
            collection: record.collection.clone(),
            record_key: record.record_key.clone(),
            payload: record.payload.clone(),
            schema_id: record.schema_id.clone(),
            write_cursor: record.write_cursor as i64,
        }
    }
}

#[napi(object)]
pub struct PageRequestV1 {
    pub schema_version: u32,
    pub limit: i64,
    pub cursor: Option<String>,
}

impl PageRequestV1 {
    pub(crate) fn into_rust(self) -> Result<RustPageRequestV1> {
        if let Some(value) = &self.cursor {
            validate_ffi_string_napi(value)?;
        }
        Ok(RustPageRequestV1 {
            schema_version: self.schema_version,
            limit: usize::try_from(self.limit).unwrap_or(0),
            cursor: self.cursor.map(RustPageCursor),
        })
    }
}

#[napi(object)]
pub struct NodePageV1 {
    pub schema_version: u32,
    pub items: Vec<NodeRecord>,
    pub next_cursor: Option<String>,
}

impl NodePageV1 {
    pub(crate) fn from_rust(page: RustPageV1<RustNodeRecord>) -> Self {
        Self {
            schema_version: page.schema_version,
            items: page.items.iter().map(NodeRecord::from_rust).collect(),
            next_cursor: page.next_cursor.map(|cursor| cursor.0),
        }
    }
}

#[napi(object)]
pub struct OperationalStatePageV1 {
    pub schema_version: u32,
    pub items: Vec<OperationalStateRecordV1>,
    pub next_cursor: Option<String>,
}

impl OperationalStatePageV1 {
    pub(crate) fn from_rust(page: RustPageV1<RustOperationalStateRecordV1>) -> Self {
        Self {
            schema_version: page.schema_version,
            items: page.items.iter().map(OperationalStateRecordV1::from_rust).collect(),
            next_cursor: page.next_cursor.map(|cursor| cursor.0),
        }
    }
}

/// G10 — closed metadata filter input for `search(query, filter?)`. All fields
/// optional; an all-`None` filter (or omitted) is the unfiltered path. Mirrors
/// the Python `SearchFilter` (cross-binding parity). napi maps the snake_case
/// fields to camelCase JS (`sourceType`, `createdAfter`).
#[napi(object)]
pub struct SearchFilterInput {
    pub source_type: Option<String>,
    pub kind: Option<String>,
    pub created_after: Option<i64>,
    pub status: Option<String>,
    /// Ordered `[projectionName, canonicalText]` pairs.
    pub attributes: Option<Vec<Vec<String>>>,
    /// Typed property predicates over declared `filterable` node properties.
    pub property_predicates: Option<Vec<PropertyPredicateInput>>,
}

pub(crate) fn search_filter_input_to_rust(
    input: Option<SearchFilterInput>,
) -> Result<Option<RustSearchFilter>> {
    let Some(input) = input else { return Ok(None) };
    for text in [input.source_type.as_deref(), input.kind.as_deref(), input.status.as_deref()]
        .into_iter()
        .flatten()
    {
        validate_ffi_string_napi(text)?;
    }
    let mut attributes = Vec::new();
    for pair in input.attributes.unwrap_or_default() {
        if pair.len() != 2 {
            return Err(typed_error(
                CODE_INVALID_ARGUMENT,
                "each attributes entry must be a [projectionName, canonicalText] pair",
                JsonValue::Null,
            ));
        }
        validate_ffi_string_napi(&pair[0])?;
        validate_ffi_string_napi(&pair[1])?;
        attributes.push((pair[0].clone(), pair[1].clone()));
    }
    let property_predicates =
        property_predicates_input_to_rust(input.property_predicates.unwrap_or_default())?;
    let mut rust = RustSearchFilter::default();
    rust.source_type = input.source_type;
    rust.kind = input.kind;
    rust.created_after = input.created_after;
    rust.status = input.status;
    rust.attributes = attributes;
    rust.property_predicates = property_predicates;
    if rust.source_type.is_none()
        && rust.kind.is_none()
        && rust.created_after.is_none()
        && rust.status.is_none()
        && rust.attributes.is_empty()
        && rust.property_predicates.is_empty()
    {
        Ok(None)
    } else {
        Ok(Some(rust))
    }
}

#[napi(object)]
pub struct GraphArmOptionsInput {
    pub graph_seed: Option<String>,
    pub graph_seed_k: Option<i64>,
    pub graph_edge_kinds: Option<Vec<String>>,
    pub graph_edge_predicates: Option<Vec<PropertyPredicateInput>>,
}

pub(crate) fn graph_arm_options_input_to_rust(
    input: Option<GraphArmOptionsInput>,
) -> Result<RustGraphArmOptions> {
    let Some(input) = input else { return Ok(RustGraphArmOptions::default()) };
    let mut options = RustGraphArmOptions::default();
    if let Some(seed_str) = input.graph_seed {
        validate_ffi_string_napi(&seed_str)?;
        options.graph_seed = RustGraphSeedMode::from_str_opt(&seed_str).ok_or_else(|| {
            typed_error(
                CODE_INVALID_ARGUMENT,
                format!(
                    "graphSeed must be 'graph_fts', 'fused_top_k', or 'both'; got {seed_str:?}"
                ),
                JsonValue::Null,
            )
        })?;
    }
    if let Some(seed_k) = input.graph_seed_k {
        options.graph_seed_k = usize::try_from(seed_k).map_err(|_| {
            typed_error(
                CODE_INVALID_ARGUMENT,
                format!("graphSeedK must be an integer in 1..=100; got {seed_k}"),
                JsonValue::Null,
            )
        })?;
    }
    if let Some(kinds) = input.graph_edge_kinds {
        for kind in &kinds {
            validate_ffi_string_napi(kind)?;
        }
        options.graph_edge_kinds = kinds;
    }
    if let Some(preds) = input.graph_edge_predicates {
        options.graph_edge_predicates = property_predicates_input_to_rust(preds)?;
    }
    options.validate().map_err(engine_error_to_napi)?;
    Ok(options)
}

#[napi(object)]
pub struct Hint {
    pub action: String,
    pub reason: String,
    pub mode: Option<String>,
    pub limit: Option<u32>,
    pub arm: Option<String>,
    pub cause: Option<String>,
}

impl Hint {
    pub(crate) fn from_rust(hint: &RustHint) -> Self {
        Self {
            action: hint.action.as_str().to_string(),
            reason: hint.reason.as_str().to_string(),
            mode: hint.mode.map(|mode| mode.as_str().to_string()),
            limit: hint.limit.and_then(|value| u32::try_from(value).ok()),
            arm: hint.arm.map(|arm| arm.as_str().to_string()),
            cause: hint.cause.map(|cause| cause.as_str().to_string()),
        }
    }
}

#[napi(object)]
pub struct SearchResult {
    pub projection_cursor: i64,
    pub soft_fallback: Option<SoftFallback>,
    pub results: Vec<SearchHit>,
    /// 0.8.8 EXP-OBS (Slice 10) — opt-in retrieval explanation sidecar
    /// (`explanation` in JS). Present only when `search(..., explain=true)`; `null`
    /// (default) keeps the payload byte-identical to the pre-0.8.8 shape.
    pub explanation: Option<Explanation>,
    /// Requested arms that did not run; absent when no bounded cause is reported.
    pub degradations: Option<Vec<ArmDegradation>>,
    /// EP-17 snippet sidecar, one per hit in `results` order; absent unless
    /// the search asked for snippets.
    pub snippets: Option<Vec<SnippetV1>>,
    /// Opt-in agent search hints sidecar; absent unless `hints: true`.
    pub hints: Option<Vec<Hint>>,
    /// Private bridge for the typed TypeScript CE receipt.
    pub ce_observations_json: Option<String>,
    pub grouping_json: Option<String>,
}

impl SearchResult {
    pub(crate) fn from_rust(r: RustSearchResult) -> Self {
        #[cfg(test)]
        CONVERSION_ENTRIES.set(CONVERSION_ENTRIES.get() + 1);
        Self {
            ce_observations_json: r.ce_observations.as_ref().map(|receipt| {
                if r.grouping.is_some() {
                    crate::grouped_output::encode_json(receipt, crate::grouped_output::LIMIT)
                        .expect("admitted fixed CE receipt")
                } else {
                    serde_json::to_string(receipt).expect("fixed CE receipt is serializable")
                }
            }),
            grouping_json: r.grouping.as_ref().map(|receipt| {
                crate::grouped_output::encode_json(receipt, crate::grouped_output::LIMIT)
                    .expect("admitted grouping receipt")
            }),
            projection_cursor: r.projection_cursor as i64,
            soft_fallback: r
                .soft_fallback
                .as_ref()
                .map(|s| SoftFallback { branch: branch_word(s.branch).to_string() }),
            results: r.results.iter().map(SearchHit::from_rust).collect(),
            explanation: r.explanation.as_ref().map(Explanation::from_rust),
            degradations: degradations_from_rust(&r.degradations),
            snippets: snippets_from_rust(r.snippets.as_ref()),
            hints: r.hints.as_ref().map(|items| items.iter().map(Hint::from_rust).collect()),
        }
    }
}

#[cfg(test)]
mod degradation_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use fathomdb_engine::{
        Engine as EngEngine, EngineConfig, InitialState, PreparedWrite, SourceId,
        TestEmbedderChoice,
    };

    /// Blocks in `embed` while closed, so one held call occupies the only
    /// provider worker and a queued query embedding expires (QueuedExpired).
    #[derive(Debug, Default)]
    struct Gate {
        closed: Mutex<bool>,
        changed: Condvar,
        blocked: AtomicUsize,
    }

    impl Embedder for Gate {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("napi-ep03-gate", "rev-a", 8)
        }

        fn embed(&self, _text: &str) -> std::result::Result<Vector, EmbedderError> {
            let closed = self.closed.lock().unwrap();
            if *closed {
                self.blocked.fetch_add(1, Ordering::SeqCst);
                let _open = self
                    .changed
                    .wait_timeout_while(closed, Duration::from_secs(10), |closed| *closed)
                    .unwrap();
            }
            Ok(vec![1.0; 8])
        }
    }

    /// One real overloaded hybrid search and one healthy one, from a real store.
    fn overloaded_and_healthy_results() -> (RustSearchResult, RustSearchResult) {
        overloaded_and_healthy(|engine| engine.search("napiep03needle").unwrap())
    }

    /// Runs `op` once while the only provider worker is held (its query
    /// embedding expires in the queue) and once on a healthy dispatcher.
    fn overloaded_and_healthy<T>(op: fn(&EngEngine) -> T) -> (T, T) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join(format!("napi_ep03{}", fathomdb_schema::SQLITE_SUFFIX));
        let gate = Arc::new(Gate::default());
        let engine = Arc::new(
            EngEngine::open_with_test_choice_and_config_for_test(
                &path,
                TestEmbedderChoice::Caller(gate.clone()),
                EngineConfig {
                    embedder_pool_size: Some(1),
                    embedder_call_timeout_ms: Some(300),
                    ..EngineConfig::default()
                },
            )
            .unwrap()
            .engine,
        );
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".to_string(),
                body: "napiep03needle note".to_string(),
                source_id: SourceId::new("test:napi-ep03").unwrap(),
                logical_id: Some("napi-ep03".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine.drain(30_000).unwrap();
        *gate.closed.lock().unwrap() = true;
        let holder = {
            let engine = Arc::clone(&engine);
            std::thread::spawn(move || engine.embed_text("hold"))
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while gate.blocked.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "the held embed never started");
            std::thread::sleep(Duration::from_millis(2));
        }
        let overloaded = op(&engine);
        *gate.closed.lock().unwrap() = false;
        gate.changed.notify_all();
        let _ = holder.join().unwrap();
        let healthy = op(&engine);
        Arc::try_unwrap(engine).ok().unwrap().close().unwrap();
        (overloaded, healthy)
    }

    #[test]
    fn typescript_search_result_reports_embedder_overloaded() {
        let (overloaded, healthy) = overloaded_and_healthy_results();
        assert_eq!(overloaded.degradations.len(), 1, "precondition: a real overloaded result");

        let converted = SearchResult::from_rust(overloaded);
        let words: Option<Vec<(String, String)>> = converted
            .degradations
            .map(|entries| entries.into_iter().map(|entry| (entry.arm, entry.reason)).collect());
        assert_eq!(words, Some(vec![("vector".to_string(), "embedder_overloaded".to_string())]));
        assert!(SearchResult::from_rust(healthy).degradations.is_none());
    }

    #[test]
    fn search_expand_result_reports_embedder_overloaded() {
        let (overloaded, healthy) = overloaded_and_healthy(|engine| {
            engine.search_expand("napiep03needle", None, 1, None).unwrap()
        });
        assert_eq!(overloaded.degradations.len(), 1, "precondition: a real overloaded result");

        let converted = SearchExpandResult::from_rust(overloaded);
        let words: Option<Vec<(String, String)>> = converted
            .degradations
            .map(|entries| entries.into_iter().map(|entry| (entry.arm, entry.reason)).collect());
        assert_eq!(words, Some(vec![("vector".to_string(), "embedder_overloaded".to_string())]));
        assert!(SearchExpandResult::from_rust(healthy).degradations.is_none());
    }
    fn absent_engine(dir: &tempfile::TempDir) -> fathomdb_engine::Engine {
        let engine = fathomdb_engine::Engine::open_with_choice(
            dir.path().join("s70-absence.sqlite"),
            fathomdb_engine::EmbedderChoice::None,
        )
        .unwrap()
        .engine;
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "sliceseventyneedle note".into(),
                source_id: SourceId::new("s70-native").unwrap(),
                logical_id: Some("s70-native-note".into()),
                state: fathomdb_engine::InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine
    }

    #[test]
    fn search_result_reports_per_call_absence() {
        let dir = tempfile::tempdir().unwrap();
        let engine = absent_engine(&dir);
        let text = SearchResult::from_rust(engine.search_text_only("sliceseventyneedle").unwrap());
        let converted = SearchResult::from_rust(engine.search("sliceseventyneedle").unwrap());
        engine.close().unwrap();
        assert!(text.degradations.is_none());
        let words = converted
            .degradations
            .map(|entries| entries.into_iter().map(|e| (e.arm, e.reason)).collect::<Vec<_>>());
        assert_eq!(words, Some(vec![("vector".into(), "embedder_absent".into())]));
        assert_eq!(converted.results.len(), 1);
        assert_eq!(converted.results[0].id.value, "s70-native-note");
        assert_eq!(converted.results[0].branch, "text");
    }

    #[test]
    fn search_expand_result_reports_per_call_absence() {
        let dir = tempfile::tempdir().unwrap();
        let engine = absent_engine(&dir);
        let converted = SearchExpandResult::from_rust(
            engine.search_expand("sliceseventyneedle", None, 1, None).unwrap(),
        );
        engine.close().unwrap();
        let words = converted
            .degradations
            .map(|entries| entries.into_iter().map(|e| (e.arm, e.reason)).collect::<Vec<_>>());
        assert_eq!(words, Some(vec![("vector".into(), "embedder_absent".into())]));
        assert_eq!(converted.search_hits.len(), 1);
        assert_eq!(converted.search_hits[0].id.value, "s70-native-note");
        assert_eq!(converted.search_hits[0].branch, "text");
    }
    struct OpenGateOnDrop(Arc<Gate>);
    impl Drop for OpenGateOnDrop {
        fn drop(&mut self) {
            *self.0.closed.lock().unwrap() = false;
            self.0.changed.notify_all();
        }
    }

    fn started_timeout_result<T>(op: fn(&fathomdb_engine::Engine) -> T) -> T {
        let dir = tempfile::tempdir().unwrap();
        let gate = Arc::new(Gate::default());
        let engine = fathomdb_engine::Engine::open_with_test_choice_and_config_for_test(
            dir.path().join("s70-native-timeout.sqlite"),
            TestEmbedderChoice::Caller(gate.clone()),
            EngineConfig {
                embedder_pool_size: Some(1),
                embedder_call_timeout_ms: Some(300),
                ..EngineConfig::default()
            },
        )
        .unwrap()
        .engine;
        let release = OpenGateOnDrop(gate.clone());
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "sliceseventyneedle note".into(),
                source_id: SourceId::new("s70-native-timeout").unwrap(),
                logical_id: Some("s70-native-timeout-note".into()),
                state: fathomdb_engine::InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine.drain(30_000).unwrap();
        engine.begin_d27_observation_for_test(Instant::now());
        *gate.closed.lock().unwrap() = true;
        let result = op(&engine);
        let events = engine.d27_observation_for_test().unwrap().embed_dispatch_events;
        let blocked = gate.blocked.load(Ordering::SeqCst);
        drop(release);
        let healthy = engine.embed_text("released worker reused");
        engine.close().unwrap();
        assert_eq!(blocked, 1, "the converted request itself reached its held provider");
        assert_eq!(events.len(), 1);
        assert!(events[0].started_ns.is_some() && events[0].terminal_ns.is_some());
        assert_eq!(healthy.unwrap(), vec![1.0; 8]);
        result
    }

    #[test]
    fn search_result_reports_started_timeout() {
        let result = started_timeout_result(|engine| engine.search("sliceseventyneedle").unwrap());
        assert_eq!(result.results.len(), 1);
        assert_eq!(result.results[0].id.value, "s70-native-timeout-note");
        assert_eq!(result.results[0].branch, SoftFallbackBranch::Text);
        let converted = SearchResult::from_rust(result);
        let words = converted
            .degradations
            .map(|entries| entries.into_iter().map(|e| (e.arm, e.reason)).collect::<Vec<_>>());
        assert_eq!(words, Some(vec![("vector".into(), "embedder_timeout".into())]));
    }

    #[test]
    fn search_expand_result_reports_started_timeout() {
        let result = started_timeout_result(|engine| {
            engine.search_expand("sliceseventyneedle", None, 1, None).unwrap()
        });
        assert_eq!(result.search_hits.len(), 1);
        assert_eq!(result.search_hits[0].id.value, "s70-native-timeout-note");
        assert_eq!(result.search_hits[0].branch, SoftFallbackBranch::Text);
        let converted = SearchExpandResult::from_rust(result);
        let words = converted
            .degradations
            .map(|entries| entries.into_iter().map(|e| (e.arm, e.reason)).collect::<Vec<_>>());
        assert_eq!(words, Some(vec![("vector".into(), "embedder_timeout".into())]));
    }
}

#[cfg(test)]
thread_local! { static CONVERSION_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
pub(crate) fn conversion_entries() -> usize {
    CONVERSION_ENTRIES.get()
}

pub(crate) fn convert_search_result(result: RustSearchResult) -> Result<SearchResult> {
    crate::grouped_output::admit_search(&result).map_err(engine_error_to_napi)?;
    Ok(SearchResult::from_rust(result))
}

pub(crate) fn convert_evidence_result(
    result: RustEvidenceSearchResultV1,
) -> Result<EvidenceSearchResultV1> {
    crate::grouped_output::admit_evidence(&result).map_err(engine_error_to_napi)?;
    Ok(result.into())
}
