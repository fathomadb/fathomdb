use super::*;

// ===== read/search and pages ==========================================

#[pyfunction]
#[pyo3(signature = (engine, logical_id, view = None))]
pub(super) fn read_get(
    py: Python<'_>,
    engine: &PyEngine,
    logical_id: &Bound<'_, PyAny>,
    view: Option<&PyReadView>,
) -> PyResult<Option<PyNodeRecord>> {
    let logical_id = extract_validated_str(logical_id)?;
    let view = read_view_or_default(view);
    let inner = Arc::clone(&engine.inner);
    let record = call_engine(py, move || inner.read_get(&logical_id, &view))?;
    Ok(record.as_ref().map(PyNodeRecord::from_rust))
}

#[pyfunction]
#[pyo3(signature = (engine, logical_ids, view = None))]
pub(super) fn read_get_many(
    py: Python<'_>,
    engine: &PyEngine,
    logical_ids: &Bound<'_, PyList>,
    view: Option<&PyReadView>,
) -> PyResult<Vec<Option<PyNodeRecord>>> {
    let mut ids = Vec::with_capacity(logical_ids.len());
    for item in logical_ids.iter() {
        ids.push(extract_validated_str(&item)?);
    }
    let view = read_view_or_default(view);
    let inner = Arc::clone(&engine.inner);
    let rows = call_engine(py, move || inner.read_get_many(&ids, &view))?;
    Ok(rows.iter().map(|r| r.as_ref().map(PyNodeRecord::from_rust)).collect())
}

#[pyfunction]
#[pyo3(signature = (engine, collection, after_id=None, limit=0))]
pub(super) fn read_collection(
    py: Python<'_>,
    engine: &PyEngine,
    collection: &Bound<'_, PyAny>,
    after_id: Option<i64>,
    limit: u64,
) -> PyResult<Vec<PyOpStoreRow>> {
    read_collection_impl(py, engine, collection, after_id, limit)
}

#[pyfunction]
#[pyo3(signature = (engine, collection, after_id=None, limit=0))]
pub(super) fn read_mutations(
    py: Python<'_>,
    engine: &PyEngine,
    collection: &Bound<'_, PyAny>,
    after_id: Option<i64>,
    limit: u64,
) -> PyResult<Vec<PyOpStoreRow>> {
    read_collection_impl(py, engine, collection, after_id, limit)
}

pub(super) fn read_collection_impl(
    py: Python<'_>,
    engine: &PyEngine,
    collection: &Bound<'_, PyAny>,
    after_id: Option<i64>,
    limit: u64,
) -> PyResult<Vec<PyOpStoreRow>> {
    let collection = extract_validated_str(collection)?;
    let limit = limit as usize;
    let inner = Arc::clone(&engine.inner);
    let rows = call_engine(py, move || inner.read_collection(&collection, after_id, limit))?;
    Ok(rows.iter().map(PyOpStoreRow::from_rust).collect())
}

// ===== read.list (G4 / Slice 35) ======================================
//
// `read.list(engine, kind, predicates?, limit)` — list active canonical nodes
// of a given `kind`, optionally filtered by a list of `Predicate` dicts.
// Each predicate dict has the shape:
//   { "type": "eq"|"gt"|"gte"|"lt"|"lte", "path": str, "value": str|int|bool }
// Path validation happens in Rust (InvalidFilterError on non-allowlisted path).

pub(super) fn py_predicate_to_rust(pred: &Bound<'_, PyAny>) -> PyResult<RustPredicate> {
    let type_item = pred.get_item("type")?;
    let type_str = extract_validated_str(&type_item)?;
    let path_item = pred.get_item("path")?;
    let path = extract_validated_str(&path_item)?;
    let value_obj = pred.get_item("value")?;

    // Extract the value — try bool first (Python bool is a subclass of int, so
    // bool must be checked before int to avoid misclassifying True/False).
    // String values are validated through extract_validated_str for FFI safety.
    let scalar: RustScalarValue = if let Ok(b) = value_obj.extract::<bool>() {
        RustScalarValue::Bool(b)
    } else if let Ok(i) = value_obj.extract::<i64>() {
        RustScalarValue::Integer(i)
    } else {
        RustScalarValue::Text(extract_validated_str(&value_obj)?)
    };

    match type_str.as_str() {
        "eq" => RustPredicate::json_path_eq(path, scalar).map_err(engine_error_to_py),
        "gt" => RustPredicate::json_path_compare(path, RustComparisonOp::Gt, scalar)
            .map_err(engine_error_to_py),
        "gte" => RustPredicate::json_path_compare(path, RustComparisonOp::Gte, scalar)
            .map_err(engine_error_to_py),
        "lt" => RustPredicate::json_path_compare(path, RustComparisonOp::Lt, scalar)
            .map_err(engine_error_to_py),
        "lte" => RustPredicate::json_path_compare(path, RustComparisonOp::Lte, scalar)
            .map_err(engine_error_to_py),
        other => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "unknown predicate type '{other}'; expected 'eq', 'gt', 'gte', 'lt', or 'lte'"
        ))),
    }
}

#[pyfunction]
#[pyo3(signature = (engine, kind, predicates=None, limit=100, view=None))]
pub(super) fn read_list(
    py: Python<'_>,
    engine: &PyEngine,
    kind: &Bound<'_, PyAny>,
    predicates: Option<&Bound<'_, PyList>>,
    limit: u64,
    view: Option<&PyReadView>,
) -> PyResult<Vec<PyNodeRecord>> {
    let kind = extract_validated_str(kind)?;
    let mut rust_predicates: Vec<RustPredicate> = Vec::new();
    if let Some(plist) = predicates {
        for item in plist.iter() {
            rust_predicates.push(py_predicate_to_rust(&item)?);
        }
    }
    let limit = limit as usize;
    let view = read_view_or_default(view);
    let inner = Arc::clone(&engine.inner);
    let rows = call_engine(py, move || inner.read_list(&kind, &rust_predicates, limit, &view))?;
    Ok(rows.iter().map(PyNodeRecord::from_rust).collect())
}

// 0.8.11 Slice 40 (#17) — unified `Filter` → `read.list` backend. Each term dict:
//   { "term": "source_type"|"kind"|"created_after"|"status", "value": str|int }
//   { "term": "json", "predicate": { "type", "path", "value" } }
// The engine performs the authoritative total dispatch (Json json_extract;
// SourceType/Kind constant-fold vs the partition kind via resolve_source_type).
pub(super) fn py_filter_term_to_rust(term: &Bound<'_, PyAny>) -> PyResult<RustFilterTerm> {
    let term_kind_item = term.get_item("term")?;
    let term_kind = extract_validated_str(&term_kind_item)?;
    match term_kind.as_str() {
        "source_type" => {
            Ok(RustFilterTerm::SourceType(extract_validated_str(&term.get_item("value")?)?))
        }
        "kind" => Ok(RustFilterTerm::Kind(extract_validated_str(&term.get_item("value")?)?)),
        "created_after" => {
            Ok(RustFilterTerm::CreatedAfter(term.get_item("value")?.extract::<i64>()?))
        }
        "status" => Ok(RustFilterTerm::Status(extract_validated_str(&term.get_item("value")?)?)),
        "json" => Ok(RustFilterTerm::Json(py_predicate_to_rust(&term.get_item("predicate")?)?)),
        "property" => {
            if let Ok(dict) = term.cast::<PyDict>() {
                if let Some(inner_pred) = dict.get_item("predicate")? {
                    check_closed_filter_dict_keys(dict, &["term", "predicate"])?;
                    return Ok(RustFilterTerm::Property(py_property_predicate_strict_to_rust(
                        &inner_pred,
                    )?));
                }
            }
            Ok(RustFilterTerm::Property(py_property_predicate_to_rust(term)?))
        }
        other => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "unknown filter term '{other}'; expected source_type/kind/created_after/status/json/property"
        ))),
    }
}

#[pyfunction]
#[pyo3(signature = (engine, kind, terms=None, limit=100, view=None))]
pub(super) fn read_list_filter(
    py: Python<'_>,
    engine: &PyEngine,
    kind: &Bound<'_, PyAny>,
    terms: Option<&Bound<'_, PyList>>,
    limit: u64,
    view: Option<&PyReadView>,
) -> PyResult<Vec<PyNodeRecord>> {
    let kind = extract_validated_str(kind)?;
    let mut rust_terms: Vec<RustFilterTerm> = Vec::new();
    if let Some(tlist) = terms {
        for item in tlist.iter() {
            rust_terms.push(py_filter_term_to_rust(&item)?);
        }
    }
    let filter = RustFilter { terms: rust_terms };
    let limit = limit as usize;
    let inner = Arc::clone(&engine.inner);
    let view = read_view_or_default(view);
    let rows = call_engine(py, move || inner.read_list_filter(&kind, &filter, limit, &view))?;
    Ok(rows.iter().map(PyNodeRecord::from_rust).collect())
}

#[pyfunction]
#[pyo3(signature = (engine, kind, context, limit, cursor=None, schema_version=1))]
pub(super) fn read_canonical_page(
    py: Python<'_>,
    engine: &PyEngine,
    kind: &Bound<'_, PyAny>,
    context: &PyFrozenReadContextV1,
    limit: i64,
    cursor: Option<String>,
    schema_version: u32,
) -> PyResult<PyNodePageV1> {
    let kind = extract_validated_str(kind)?;
    if let Some(value) = &cursor {
        validate_ffi_string_py(value)?;
    }
    let limit = usize::try_from(limit).map_err(|_| page_error("invalid_page_limit", "/limit"))?;
    let page = RustPageRequestV1 { schema_version, limit, cursor: cursor.map(RustPageCursor) };
    let frozen = context.inner.clone();
    let inner = Arc::clone(&engine.inner);
    call_engine(py, move || inner.read_canonical_page(&kind, &frozen, &page))
        .map(PyNodePageV1::from_rust)
}

#[pyfunction]
#[pyo3(signature = (engine))]
pub(super) fn read_operational_collections(
    py: Python<'_>,
    engine: &PyEngine,
) -> PyResult<Vec<PyOperationalCollectionInfo>> {
    let inner = Arc::clone(&engine.inner);
    let rows = call_engine(py, move || inner.read_operational_collections())?;
    Ok(rows.iter().map(PyOperationalCollectionInfo::from_rust).collect())
}

#[pyfunction]
#[pyo3(signature = (engine))]
pub(super) fn read_visibility_state(
    py: Python<'_>,
    engine: &PyEngine,
) -> PyResult<PyVisibilityStateV1> {
    let inner = Arc::clone(&engine.inner);
    let state = call_engine(py, move || inner.read_visibility_state())?;
    Ok(PyVisibilityStateV1::from_rust(&state))
}

#[pyfunction]
#[pyo3(signature = (engine))]
pub(super) fn read_catalog(py: Python<'_>, engine: &PyEngine) -> PyResult<PyCatalogV1> {
    let inner = Arc::clone(&engine.inner);
    let catalog = call_engine(py, move || inner.read_catalog())?;
    Ok(PyCatalogV1::from_rust(&catalog))
}

#[pyfunction]
#[pyo3(signature = (engine, name))]
pub(super) fn read_operational_collection_info(
    py: Python<'_>,
    engine: &PyEngine,
    name: &Bound<'_, PyAny>,
) -> PyResult<Option<PyOperationalCollectionInfo>> {
    let name = extract_validated_str(name)?;
    if name.trim().is_empty() {
        return Err(InvalidArgumentError::new_err("collection name must not be empty"));
    }
    if name.chars().any(char::is_control) {
        return Err(InvalidArgumentError::new_err(
            "collection name must not contain control characters",
        ));
    }
    let inner = Arc::clone(&engine.inner);
    let row = call_engine(py, move || inner.read_operational_collection_info(&name))?;
    Ok(row.as_ref().map(PyOperationalCollectionInfo::from_rust))
}

#[pyfunction]
#[pyo3(signature = (engine, collection, record_key, context=None))]
pub(super) fn read_operational_state(
    py: Python<'_>,
    engine: &PyEngine,
    collection: &Bound<'_, PyAny>,
    record_key: &Bound<'_, PyAny>,
    context: Option<&PyFrozenReadContextV1>,
) -> PyResult<Option<PyOperationalStateRecordV1>> {
    let collection = extract_validated_str(collection)?;
    let record_key = extract_validated_str(record_key)?;
    let frozen = context.map(|value| value.inner.clone());
    let inner = Arc::clone(&engine.inner);
    call_engine(py, move || inner.read_operational_state(&collection, &record_key, frozen.as_ref()))
        .map(|value| value.as_ref().map(PyOperationalStateRecordV1::from_rust))
}

#[pyfunction]
#[pyo3(signature = (engine, collection, context, limit, cursor=None, schema_version=1))]
pub(super) fn read_operational_state_page(
    py: Python<'_>,
    engine: &PyEngine,
    collection: &Bound<'_, PyAny>,
    context: &PyFrozenReadContextV1,
    limit: i64,
    cursor: Option<String>,
    schema_version: u32,
) -> PyResult<PyOperationalStatePageV1> {
    let collection = extract_validated_str(collection)?;
    if let Some(value) = &cursor {
        validate_ffi_string_py(value)?;
    }
    let limit = usize::try_from(limit).map_err(|_| page_error("invalid_page_limit", "/limit"))?;
    let page = RustPageRequestV1 { schema_version, limit, cursor: cursor.map(RustPageCursor) };
    let frozen = context.inner.clone();
    let inner = Arc::clone(&engine.inner);
    call_engine(py, move || inner.read_operational_state_page(&collection, &frozen, &page))
        .map(PyOperationalStatePageV1::from_rust)
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "SoftFallback",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PySoftFallback {
    branch: String,
}

impl PySoftFallback {
    pub(super) fn from_rust(s: &RustSoftFallback) -> Self {
        Self { branch: branch_word(s.branch).to_string() }
    }
}

/// The binding form of an engine degradation list: `None` when empty.
pub(super) fn degradations_from_rust(
    degradations: &[fathomdb_engine::ArmDegradation],
) -> Option<Vec<PyArmDegradation>> {
    (!degradations.is_empty()).then(|| {
        degradations
            .iter()
            .map(|entry| PyArmDegradation {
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
#[pyclass(
    module = "fathomdb._fathomdb",
    name = "ArmDegradation",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyArmDegradation {
    arm: String,
    reason: String,
}

/// C-2 (0.8.19 / OPP-12 Phase-1, TC-8) — the typed id-space carrier for
/// [`PySearchHit::id`], surfaced to Python as an `IdSpace` with `space` +
/// `value` attributes. `space` is the lowercase discriminant (`"logical"` |
/// `"content"` | `"passage"`), mirroring the engine's `IdSpaceKind` enum (the
/// C-2 binding — a typed carrier, not a magic-prefixed string). `value` is the
/// bare id (id-space prefix stripped).
#[pyclass(module = "fathomdb._fathomdb", name = "IdSpace", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyIdSpace {
    space: String,
    value: String,
}

impl PyIdSpace {
    pub(super) fn from_rust(id: &RustIdSpace) -> Self {
        Self { space: id.space.as_str().to_string(), value: id.value.clone() }
    }
}

#[pyclass(module = "fathomdb._fathomdb", name = "SearchHit", frozen, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PySearchHit {
    /// C-2 (0.8.19 / TC-8) — the typed, non-null, id-space-total hit id
    /// (`IdSpace` with `space` + `value`). Governed hits are `logical` (`"l:"`),
    /// doc-seeded hits `content` (`"h:"`), synthetic passages `passage`
    /// (`"p:"`). Its `value` equals the pre-0.8.19 `stable_id` (which this
    /// subsumes) so cross-session real-gold keying continues on `id`. The pre-C-2
    /// positional `write_cursor` id is engine-internal and no longer surfaced.
    #[pyo3(get)]
    id: PyIdSpace,
    #[pyo3(get)]
    kind: String,
    #[pyo3(get)]
    body: String,
    #[pyo3(get)]
    score: f64,
    #[pyo3(get)]
    branch: String,
    /// Source-document provenance — the identifier `erase_source` consumes.
    /// TC-31 (0.8.20): populated on EVERY hit path, not just the graph arm.
    /// Node hits (text/vector) carry the node's own `source_id`; edge hits
    /// (edge-FTS, vector edge-fact) carry the edge's own; graph-arm hits carry
    /// the traversed edge's (unchanged). `None` only when the stored row really
    /// has NULL provenance: written before 0.8.20, or a governed row spared by
    /// the step-21 backfill under the TC-11 pin.
    #[pyo3(get)]
    source_id: Option<String>,
    /// 0.8.5 (EXP-0) — per-candidate CE score `ce_norm = sigmoid(ce_logit)`.
    /// `Some` only for hits inside the reranked pool; `None` otherwise.
    #[pyo3(get)]
    ce_score: Option<f64>,
    properties: Option<RustPropertyMap>,
}

#[pymethods]
impl PySearchHit {
    #[getter]
    fn properties<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        rust_property_map_to_py(py, self.properties.as_ref())
    }
}

impl PySearchHit {
    pub(super) fn from_rust(h: &RustSearchHit) -> Self {
        Self {
            id: PyIdSpace::from_rust(&h.id),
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
            properties: h.properties.clone(),
        }
    }
}

#[pyclass(module = "fathomdb._fathomdb", name = "Hint", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyHint {
    action: String,
    reason: String,
    mode: Option<String>,
    limit: Option<usize>,
    arm: Option<String>,
    cause: Option<String>,
}

impl PyHint {
    pub(super) fn from_rust(hint: &RustHint) -> Self {
        Self {
            action: hint.action.as_str().to_string(),
            reason: hint.reason.as_str().to_string(),
            mode: hint.mode.map(|mode| mode.as_str().to_string()),
            limit: hint.limit,
            arm: hint.arm.map(|arm| arm.as_str().to_string()),
            cause: hint.cause.map(|cause| cause.as_str().to_string()),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "SearchResult",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PySearchResult {
    projection_cursor: u64,
    soft_fallback: Option<PySoftFallback>,
    results: Vec<PySearchHit>,
    /// 0.8.8 EXP-OBS (Slice 10) — opt-in retrieval explanation sidecar. `Some`
    /// only when `search(..., explain=True)`; `None` (default) keeps the payload
    /// byte-identical to the pre-0.8.8 shape.
    explanation: Option<PyExplanation>,
    /// Requested arms that did not run; `None` when no bounded cause is reported.
    degradations: Option<Vec<PyArmDegradation>>,
    /// EP-17 snippet sidecar, one per hit in `results` order; `None` unless
    /// the search asked for snippets.
    snippets: Option<Vec<PySnippetV1>>,
    /// Opt-in agent search hints sidecar; `None` unless `hints=True`.
    hints: Option<Vec<PyHint>>,
    /// Private bridge for the typed Python CE receipt.
    ce_observations_json: Option<String>,
    grouping_json: Option<String>,
}

impl PySearchResult {
    pub(super) fn from_rust(r: RustSearchResult) -> Self {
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
            projection_cursor: r.projection_cursor,
            soft_fallback: r.soft_fallback.as_ref().map(PySoftFallback::from_rust),
            results: r.results.iter().map(PySearchHit::from_rust).collect(),
            explanation: r.explanation.as_ref().map(PyExplanation::from_rust),
            degradations: degradations_from_rust(&r.degradations),
            snippets: snippets_from_rust(r.snippets.as_ref()),
            hints: r.hints.as_ref().map(|items| items.iter().map(PyHint::from_rust).collect()),
        }
    }
}

#[pyclass(module = "fathomdb._fathomdb", name = "OpStoreRow", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyOpStoreRow {
    id: i64,
    collection: String,
    record_key: String,
    op_kind: String,
    payload: String,
    schema_id: Option<String>,
    write_cursor: u64,
}

impl PyOpStoreRow {
    pub(super) fn from_rust(r: &RustOpStoreRow) -> Self {
        Self {
            id: r.id,
            collection: r.collection.clone(),
            record_key: r.record_key.clone(),
            op_kind: r.op_kind.clone(),
            payload: r.payload.clone(),
            schema_id: r.schema_id.clone(),
            write_cursor: r.write_cursor,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "OperationalCollectionInfo",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyOperationalCollectionInfo {
    name: String,
    kind: String,
    schema_json: String,
    retention_json: String,
    format_version: i64,
    created_at: i64,
}

impl PyOperationalCollectionInfo {
    pub(super) fn from_rust(c: &RustOperationalCollectionInfo) -> Self {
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

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "VisibilityStateV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone, Debug)]
pub(super) struct PyVisibilityStateV1 {
    schema_version: u32,
    database_id: String,
    generation: u64,
    nonce: String,
    canonical_write_boundary: u64,
    projection_cursor: u64,
}

impl PyVisibilityStateV1 {
    pub(super) fn from_rust(s: &RustVisibilityStateV1) -> Self {
        Self {
            schema_version: s.schema_version,
            database_id: s.database_id.clone(),
            generation: s.generation,
            nonce: s.nonce.clone(),
            canonical_write_boundary: s.canonical_write_boundary,
            projection_cursor: s.projection_cursor,
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "OperationalStateRecordV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyOperationalStateRecordV1 {
    schema_version: u32,
    collection: String,
    record_key: String,
    payload: String,
    schema_id: Option<String>,
    write_cursor: u64,
}

impl PyOperationalStateRecordV1 {
    pub(super) fn from_rust(record: &RustOperationalStateRecordV1) -> Self {
        Self {
            schema_version: record.schema_version,
            collection: record.collection.clone(),
            record_key: record.record_key.clone(),
            payload: record.payload.clone(),
            schema_id: record.schema_id.clone(),
            write_cursor: record.write_cursor,
        }
    }
}

#[pyclass(module = "fathomdb._fathomdb", name = "NodePageV1", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(super) struct PyNodePageV1 {
    schema_version: u32,
    items: Vec<PyNodeRecord>,
    next_cursor: Option<String>,
}

impl PyNodePageV1 {
    pub(super) fn from_rust(page: RustPageV1<RustNodeRecord>) -> Self {
        Self {
            schema_version: page.schema_version,
            items: page.items.iter().map(PyNodeRecord::from_rust).collect(),
            next_cursor: page.next_cursor.map(|cursor| cursor.0),
        }
    }
}

#[pyclass(
    module = "fathomdb._fathomdb",
    name = "OperationalStatePageV1",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(super) struct PyOperationalStatePageV1 {
    schema_version: u32,
    items: Vec<PyOperationalStateRecordV1>,
    next_cursor: Option<String>,
}

impl PyOperationalStatePageV1 {
    pub(super) fn from_rust(page: RustPageV1<RustOperationalStateRecordV1>) -> Self {
        Self {
            schema_version: page.schema_version,
            items: page.items.iter().map(PyOperationalStateRecordV1::from_rust).collect(),
            next_cursor: page.next_cursor.map(|cursor| cursor.0),
        }
    }
}

#[cfg(test)]
mod degradation_tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    use fathomdb_embedder_api::{Embedder, EmbedderError, Vector};
    use fathomdb_engine::{EngineConfig, PreparedWrite, SourceId, TestEmbedderChoice};

    /// Blocks in `embed` while closed, so one held call occupies the only
    /// provider worker and a queued query embedding expires (QueuedExpired).
    #[derive(Debug, Default)]
    struct Gate {
        closed: Mutex<bool>,
        changed: Condvar,
        blocked: std::sync::atomic::AtomicUsize,
    }

    impl Embedder for Gate {
        fn identity(&self) -> RustEmbedderIdentity {
            RustEmbedderIdentity::new("py-ep03-gate", "rev-a", 8)
        }

        fn embed(&self, _text: &str) -> Result<Vector, EmbedderError> {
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
        overloaded_and_healthy(|engine| engine.search("pyep03needle").unwrap())
    }

    /// Runs `op` once while the only provider worker is held (its query
    /// embedding expires in the queue) and once on a healthy dispatcher.
    fn overloaded_and_healthy<T>(op: fn(&fathomdb_engine::Engine) -> T) -> (T, T) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join(format!("py_ep03{}", fathomdb_schema::SQLITE_SUFFIX));
        let gate = Arc::new(Gate::default());
        let engine = Arc::new(
            fathomdb_engine::Engine::open_with_test_choice_and_config_for_test(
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
                body: "pyep03needle note".to_string(),
                source_id: SourceId::new("test:py-ep03").unwrap(),
                logical_id: Some("py-ep03".to_string()),
                state: fathomdb_engine::InitialState::Active,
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
    fn python_search_result_reports_embedder_overloaded() {
        let (overloaded, healthy) = overloaded_and_healthy_results();
        assert_eq!(overloaded.degradations.len(), 1, "precondition: a real overloaded result");

        let converted = PySearchResult::from_rust(overloaded);
        let words: Option<Vec<(String, String)>> = converted
            .degradations
            .map(|entries| entries.into_iter().map(|entry| (entry.arm, entry.reason)).collect());
        assert_eq!(words, Some(vec![("vector".to_string(), "embedder_overloaded".to_string())]));
        assert!(PySearchResult::from_rust(healthy).degradations.is_none());
    }

    #[test]
    fn search_expand_result_reports_embedder_overloaded() {
        let (overloaded, healthy) = overloaded_and_healthy(|engine| {
            engine.search_expand("pyep03needle", None, 1, None).unwrap()
        });
        assert_eq!(overloaded.degradations.len(), 1, "precondition: a real overloaded result");

        let converted = PySearchExpandResult::from_rust(overloaded);
        let words: Option<Vec<(String, String)>> = converted
            .degradations
            .map(|entries| entries.into_iter().map(|entry| (entry.arm, entry.reason)).collect());
        assert_eq!(words, Some(vec![("vector".to_string(), "embedder_overloaded".to_string())]));
        assert!(PySearchExpandResult::from_rust(healthy).degradations.is_none());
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
        let text =
            PySearchResult::from_rust(engine.search_text_only("sliceseventyneedle").unwrap());
        let converted = PySearchResult::from_rust(engine.search("sliceseventyneedle").unwrap());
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
        let result = engine.search_expand("sliceseventyneedle", None, 1, None).unwrap();
        assert_eq!(result.search_hits.len(), 1);
        assert_eq!(result.search_hits[0].id.value, "s70-native-note");
        assert_eq!(result.search_hits[0].branch, SoftFallbackBranch::Text);
        let converted = PySearchExpandResult::from_rust(result);
        engine.close().unwrap();
        let words = converted
            .degradations
            .map(|entries| entries.into_iter().map(|e| (e.arm, e.reason)).collect::<Vec<_>>());
        assert_eq!(words, Some(vec![("vector".into(), "embedder_absent".into())]));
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
        let converted = PySearchResult::from_rust(result);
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
        let converted = PySearchExpandResult::from_rust(result);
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

pub(super) fn convert_search_result(result: RustSearchResult) -> PyResult<PySearchResult> {
    crate::grouped_output::admit_search(&result).map_err(engine_error_to_py)?;
    Ok(PySearchResult::from_rust(result))
}

pub(super) fn convert_evidence_result(
    result: RustEvidenceSearchResultV1,
) -> PyResult<PyEvidenceSearchResultV1> {
    crate::grouped_output::admit_evidence(&result).map_err(engine_error_to_py)?;
    Ok(result.into())
}
