use crate::errors::EngineError;
use crate::projection_registry::{
    extract_typed_node_property, load_projection_registry, ProjectionRole, StoredProjection,
};
use crate::properties::{
    canonicalize_in_values, collect_property_predicate_keys, eval_property_value,
    normalize_finite_f64, validate_property_predicate_tree, PropertyComparisonOp,
    PropertyEntityClass, PropertyPredicate, PropertyValue,
};
use crate::temporal::ReadView;
#[cfg(any(test, feature = "test-hooks"))]
use crate::vector_storage::resolve_builtin_source_type;
use crate::vector_storage::resolve_source_type_on;
use rusqlite::{params, Connection, OptionalExtension};

// ===== G4 filter grammar types (Slice 35) ===============================

/// G4 (Slice 35) — scalar value for [`Predicate`] comparisons.
///
/// Shared vocabulary with G10 — defined once at the `fathomdb-engine` crate
/// root so reserved-gap 37 (full G4↔G10 unification) can import it without a
/// path change. Derives `Clone, Debug, PartialEq` per the ADR contract
/// (D-F1 exhaustiveness: exactly `{Text, Integer, Bool}`).
#[derive(Clone, Debug, PartialEq)]
pub enum ScalarValue {
    Text(String),
    Integer(i64),
    Bool(bool),
}

/// G4 (Slice 35) — comparison operator for [`Predicate::JsonPathCompare`].
///
/// Shared vocabulary (same crate-root export as `ScalarValue`). Closed
/// enum: `{Gt, Gte, Lt, Lte}` per D-F1. Derives `Clone, Debug, PartialEq`.
#[derive(Clone, Debug, PartialEq)]
pub enum ComparisonOp {
    Gt,
    Gte,
    Lt,
    Lte,
}

/// Allowed JSON paths for [`Predicate`] constructors. The SQL compilation in
/// [`Engine::read_list`] uses the **allowlist constant** (a server-side literal),
/// never the caller-supplied string, so only paths in this set reach
/// `json_extract`. Callers receive [`EngineError::InvalidFilter`] for any
/// non-allowlisted path — no passthrough, no panic.
///
/// To extend: add an entry here. No API change is needed; the constructor
/// accepts the new path string once it appears in this array.
pub(crate) const PREDICATE_PATH_ALLOWLIST: &[&str] =
    &["$.status", "$.priority", "$.tags", "$.kind", "$.created_at", "$.action_kind"];

/// G4 (Slice 35) — closed typed predicate for [`Engine::read_list`] filter.
///
/// Exactly two variants per ADR D-F1 (`{JsonPathEq, JsonPathCompare}`).
/// The fused variants (`JsonPathFused*`) and all `*_unchecked` builders are
/// explicitly EXCLUDED (ADR D-F2). Use the validated constructors
/// [`Predicate::json_path_eq`] / [`Predicate::json_path_compare`]; they
/// enforce the path allowlist at construction time.
///
/// Multiple predicates in [`Engine::read_list`] are combined by implicit AND
/// (D-F5). Compilation target: `json_extract(body, '$.field') <op> ?` with
/// a bound parameter (never interpolated — injection-safe per D-F4).
#[derive(Clone, Debug, PartialEq)]
pub enum Predicate {
    /// `json_extract(body, path) = ?` (equality).
    JsonPathEq { path: String, value: ScalarValue },
    /// `json_extract(body, path) <op> ?` (inequality).
    JsonPathCompare { path: String, op: ComparisonOp, value: ScalarValue },
}

/// G10 — closed metadata filter for [`Engine::search_filtered`] (Slice 10).
///
/// All fields are optional; a `None` field imposes no constraint, and an
/// all-`None` filter (or `None` filter) is the unfiltered path whose phase-1 SQL
/// is byte-identical to 0.7.2. This is a **closed struct**, not an open filter
/// DSL (ADR-0.8.0-agent-memory-retrieval-and-identity Q1); the filter-grammar /
/// `list` decision stays a later-slice concern.
///
/// `created_after` is a `created_at >= bound` lower bound in unix seconds.
/// `status` is wired through to the vec0 `status` metadata column. vec0 TEXT
/// metadata columns are **NOT NULL-able**, so the "no real population yet" state
/// is an **empty-string sentinel** `''` (a forced deviation from the planned
/// "NULL plumbing"; a real population source is reserved-gap candidate 13). A
/// `status = Some("open")`-style filter therefore prunes every row until that
/// population slice lands.
// 0.8.20 Slice 15e fix-2 (Finding 2) — `#[non_exhaustive]`: the `attributes`
// field was added additively in 0.8.20. Marking the struct non-exhaustive means
// EXTERNAL crates cannot use a struct expression, `..Default::default()`
// included; they start from `SearchFilter::default()` and assign fields, so a
// FUTURE field add is not a source break for them. Construction inside
// `fathomdb-engine` is unaffected: `#[non_exhaustive]` only constrains other
// crates. Governed-surface status: PROPOSED / NOT SIGNED.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SearchFilter {
    pub source_type: Option<String>,
    pub kind: Option<String>,
    pub created_after: Option<i64>,
    pub status: Option<String>,
    /// 0.8.20 Slice 15e (R-20-PR, ADR-0.8.11 D3) — declared-`filterable`-attribute
    /// equality predicates, each `(attribute_name, value)`. Lowered into the
    /// **indexed pre-KNN** vec0 metadata column `attr_<hex>` by
    /// [`vector_filter_clause`] (NOT a post-KNN `json_extract`). Empty ⇒ the
    /// byte-identical unfiltered path is preserved. `attribute_name` is the
    /// registry projection name; the encoded column is derived by
    /// [`attr_vec0_column`].
    pub attributes: Vec<(String, String)>,
    /// Typed scalar predicates evaluated against declared `Filterable` node properties.
    pub property_predicates: Vec<PropertyPredicate>,
}

// ===== 0.8.11 Slice 40 (#17) — unified filter grammar (G4 + G10) =========

/// 0.8.11 Slice 40 (#17) — a single closed `FilterTerm` of the **unified**
/// filter grammar (ADR-0.8.11-filter-grammar-unification, Option A; closes
/// reserved-gap 37). Exactly **five** variants: the four G10 shorthand metadata
/// fields (`SourceType`/`Kind`/`CreatedAfter`/`Status`) plus the general G4
/// json-path [`Predicate`] (`Json`). The shorthand fields are dedicated typed
/// variants — NOT `Json(Predicate)` over `$.source_type` etc. — precisely so the
/// vec0 search backend can lower them to the *indexed* pre-KNN metadata columns
/// while typed-rejecting an arbitrary `Json` term (D3: no demotion to post-KNN
/// `json_extract`).
///
/// The grammar stays **closed** (inherits ADR-0.8.0 D-F1/D-F2/D-F4/D-F5): no
/// DSL, no caller SQL, no `JsonPathFused*`, no `*_unchecked`, no OR/nesting
/// (implicit AND only); `Json` terms are built ONLY via the validated
/// [`Predicate::json_path_eq`] / [`Predicate::json_path_compare`] constructors
/// (path allowlist enforced at construction). The shipped `ScalarValue` /
/// `ComparisonOp` / `Predicate` vocabulary is reused verbatim — no new grammar.
#[derive(Clone, Debug, PartialEq)]
pub enum FilterTerm {
    /// vec0 partition-key metadata column `source_type` (pre-KNN). On
    /// `read.list` it **constant-folds** against `resolve_source_type(kind)`
    /// (the column does not exist in `canonical_nodes`).
    SourceType(String),
    /// `kind` — the vec0 metadata column (pre-KNN). On `read.list` it
    /// constant-folds against the partition `kind` argument (D1 impl decision:
    /// constant-fold, the simpler total option vs a redundant column clause).
    Kind(String),
    /// `created_at >= bound` (unix seconds). vec0 metadata column (pre-KNN);
    /// lowers to `json_extract(body,'$.created_at') >= ?` on `read.list`.
    CreatedAfter(i64),
    /// vec0 metadata column `status` (pre-KNN); lowers to
    /// `json_extract(body,'$.status') = ?` on `read.list`.
    Status(String),
    /// The general G4 json-path predicate (unchanged shipped grammar). Resolves
    /// **only** on the `read.list` (canonical_nodes) backend; **typed-rejected**
    /// on `search_filtered` because it would require a post-KNN `json_extract`
    /// that defeats the indexed pre-KNN filter (D3 no-demotion guarantee).
    Json(Predicate),
    /// Typed scalar predicate evaluated against declared `Filterable` node properties.
    Property(PropertyPredicate),
}

/// 0.8.11 Slice 40 (#17) — the unified closed `Filter` contract. ONE superset
/// type with implicit-AND [`FilterTerm`]s, dispatched to one of **two** internal
/// compilation backends (Option A — the TYPE unifies, the COMPILATION
/// dispatches): the vec0-metadata indexed pre-KNN `WHERE` for `search_filtered`,
/// and `json_extract` over `canonical_nodes.body` for `read.list`. The shipped
/// `SearchFilter` (G10) and `Predicate` lists (G4) re-express as sugar that
/// lowers into this type (D4); the `filter=None` byte-identical-0.7.2-SQL pin is
/// preserved because the vec0 lowering routes back through the shipped
/// `vector_filter_clause` compilation verbatim.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// AND-combined terms (implicit AND, inherits D-F5). Empty = unfiltered.
    pub terms: Vec<FilterTerm>,
}

impl Predicate {
    /// Construct a `JsonPathEq` predicate with allowlist validation.
    ///
    /// Returns [`EngineError::InvalidFilter`] if `path` is not in
    /// [`PREDICATE_PATH_ALLOWLIST`]; never panics on bad input.
    pub fn json_path_eq(path: impl Into<String>, value: ScalarValue) -> Result<Self, EngineError> {
        let path = path.into();
        if !PREDICATE_PATH_ALLOWLIST.contains(&path.as_str()) {
            return Err(EngineError::InvalidFilter {
                reason: format!("path '{path}' is not in the predicate path allowlist"),
            });
        }
        Ok(Self::JsonPathEq { path, value })
    }

    /// Construct a `JsonPathCompare` predicate with allowlist validation.
    ///
    /// Returns [`EngineError::InvalidFilter`] if `path` is not in
    /// [`PREDICATE_PATH_ALLOWLIST`]; never panics on bad input.
    pub fn json_path_compare(
        path: impl Into<String>,
        op: ComparisonOp,
        value: ScalarValue,
    ) -> Result<Self, EngineError> {
        let path = path.into();
        if !PREDICATE_PATH_ALLOWLIST.contains(&path.as_str()) {
            return Err(EngineError::InvalidFilter {
                reason: format!("path '{path}' is not in the predicate path allowlist"),
            });
        }
        Ok(Self::JsonPathCompare { path, op, value })
    }

    /// Return the validated path string for use in SQL compilation.
    /// This always returns a path that is in `PREDICATE_PATH_ALLOWLIST`.
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::JsonPathEq { path, .. } => path.as_str(),
            Self::JsonPathCompare { path, .. } => path.as_str(),
        }
    }

    /// Compile this predicate to a SQL WHERE clause fragment.
    /// The path is validated at construction time and is always an allowlist
    /// constant — never the raw caller-supplied string.
    pub(crate) fn to_sql_clause(&self, param_idx: usize) -> String {
        // The path is already validated against the allowlist at construction.
        // We use the allowlist entry (the stored path) directly as a SQL literal.
        // The VALUE is always a bound `?` parameter (injection-safe).
        //
        // Type guards prevent cross-type matches caused by SQLite's json_extract
        // coercing JSON booleans to integer 1/0:
        //   - Bool predicates: AND json_type IN ('true', 'false') — exclude integers
        //   - Integer predicates: AND json_type = 'integer' — exclude booleans
        // Text predicates need no guard: json_extract returns TEXT for strings and
        // the coercion never conflates TEXT with integer/bool.
        let path = Predicate::path(self);
        match self {
            Self::JsonPathEq { value, .. } => match value {
                ScalarValue::Bool(_) => format!(
                    "json_extract(body, '{path}') = ?{param_idx} \
                     AND json_type(body, '{path}') IN ('true', 'false')"
                ),
                ScalarValue::Integer(_) => format!(
                    "json_extract(body, '{path}') = ?{param_idx} \
                     AND json_type(body, '{path}') = 'integer'"
                ),
                ScalarValue::Text(_) => {
                    format!("json_extract(body, '{path}') = ?{param_idx}")
                }
            },
            Self::JsonPathCompare { op, value, .. } => {
                let op_str = match op {
                    ComparisonOp::Gt => ">",
                    ComparisonOp::Gte => ">=",
                    ComparisonOp::Lt => "<",
                    ComparisonOp::Lte => "<=",
                };
                match value {
                    ScalarValue::Bool(_) => format!(
                        "json_extract(body, '{path}') {op_str} ?{param_idx} \
                         AND json_type(body, '{path}') IN ('true', 'false')"
                    ),
                    ScalarValue::Integer(_) => format!(
                        "json_extract(body, '{path}') {op_str} ?{param_idx} \
                         AND json_type(body, '{path}') = 'integer'"
                    ),
                    ScalarValue::Text(_) => format!(
                        "json_extract(body, '{path}') {op_str} ?{param_idx} \
                         AND json_type(body, '{path}') = 'text'"
                    ),
                }
            }
        }
    }

    /// Bind the value of this predicate as a rusqlite parameter.
    pub(crate) fn bind_value(&self) -> rusqlite::types::Value {
        let value = match self {
            Self::JsonPathEq { value, .. } => value,
            Self::JsonPathCompare { value, .. } => value,
        };
        match value {
            ScalarValue::Text(s) => rusqlite::types::Value::Text(s.clone()),
            ScalarValue::Integer(i) => rusqlite::types::Value::Integer(*i),
            ScalarValue::Bool(b) => rusqlite::types::Value::Integer(i64::from(*b)),
        }
    }
}

impl SearchFilter {
    /// True when no field constrains the search — equivalent to `None`. Used to
    /// keep the unfiltered code path (and its byte-identical SQL) on the
    /// all-`None` struct.
    pub(crate) fn is_unfiltered(&self) -> bool {
        self.source_type.is_none()
            && self.kind.is_none()
            && self.created_after.is_none()
            && self.status.is_none()
            && self.attributes.is_empty()
            && self.property_predicates.is_empty()
    }
}

impl TryFrom<&SearchFilter> for Filter {
    type Error = EngineError;

    /// D4 sugar lowering — the shipped G10 [`SearchFilter`] re-expressed as the
    /// unified [`Filter`]. Attribute equality is intentionally not part of the
    /// unified grammar, so it is refused rather than silently discarded. Field
    /// → term uses canonical order (`source_type`, `kind`, `created_after`,
    /// `status`, `property_predicates`) so an attribute-free round-trip stays byte-identical.
    fn try_from(sf: &SearchFilter) -> Result<Self, Self::Error> {
        if !sf.attributes.is_empty() {
            return Err(EngineError::InvalidFilter {
                reason:
                    "projected attribute predicates are not supported by the unified Filter grammar"
                        .to_string(),
            });
        }
        let mut terms = Vec::new();
        if let Some(s) = &sf.source_type {
            terms.push(FilterTerm::SourceType(s.clone()));
        }
        if let Some(k) = &sf.kind {
            terms.push(FilterTerm::Kind(k.clone()));
        }
        if let Some(c) = sf.created_after {
            terms.push(FilterTerm::CreatedAfter(c));
        }
        if let Some(s) = &sf.status {
            terms.push(FilterTerm::Status(s.clone()));
        }
        for pred in &sf.property_predicates {
            terms.push(FilterTerm::Property(pred.clone()));
        }
        Ok(Filter { terms })
    }
}

pub(crate) type DecomposedReadListFilter = (Vec<Predicate>, Vec<String>, Vec<PropertyPredicate>);

impl Filter {
    /// Backend dispatch for `search_filtered` (vec0 — indexed pre-KNN). Lowers
    /// the metadata subset `{SourceType, Kind, CreatedAfter, Status, Property}` back into a
    /// [`SearchFilter`] (which the shipped `vector_filter_clause` compiles to the
    /// pre-KNN `WHERE`), and **typed-rejects** a [`FilterTerm::Json`] term with
    /// [`EngineError::InvalidFilter`] — the explicit no-demotion guarantee (D3).
    /// Field-by-variant assignment makes the output canonical-order-independent
    /// of `terms` ordering (hand-built router filters included). A later
    /// duplicate metadata term overwrites the earlier (last-wins).
    pub fn to_search_filter(&self) -> Result<SearchFilter, EngineError> {
        let mut sf = SearchFilter::default();
        for term in &self.terms {
            match term {
                FilterTerm::SourceType(s) => sf.source_type = Some(s.clone()),
                FilterTerm::Kind(k) => sf.kind = Some(k.clone()),
                FilterTerm::CreatedAfter(c) => sf.created_after = Some(*c),
                FilterTerm::Status(s) => sf.status = Some(s.clone()),
                FilterTerm::Property(pred) => sf.property_predicates.push(pred.clone()),
                FilterTerm::Json(_) => {
                    return Err(EngineError::InvalidFilter {
                        reason: "arbitrary json-path predicate not supported on search_filtered; \
                                 it would require a post-KNN json_extract that defeats the \
                                 indexed pre-KNN filter (ADR-0.8.11 D3 no-demotion guarantee)"
                            .to_string(),
                    });
                }
            }
        }
        Ok(sf)
    }

    /// Backend dispatch for `read.list` (canonical_nodes — `json_extract`). The
    /// full set resolves here. Returns:
    /// - `Ok(Some(preds))` — the implicit-AND [`Predicate`] list to run; or
    /// - `Ok(None)` — a constant-folded **guaranteed-empty** result (a `Kind` or
    ///   `SourceType` term that cannot match this partition), so the caller
    ///   returns an empty `Vec` without touching SQL; or
    /// - `Err(InvalidFilter)` — a non-allowlisted path (defense-in-depth; the
    ///   shorthand lowerings only ever use allowlisted paths).
    ///
    /// Lowering (D3): `Json(p)` → `p`; `Status(s)` →
    /// `json_path_eq("$.status", Text(s))`; `CreatedAfter(b)` →
    /// `json_path_compare("$.created_at", Gte, Integer(b))`; `Kind(k)` →
    /// constant-fold vs the partition `kind` arg (no-op if equal, empty if not);
    /// `SourceType(s)` → constant-fold vs `resolve_source_type(kind)` (no-op if
    /// equal, empty otherwise — the column does not exist in `body`).
    pub(crate) fn decompose_for_read_list(
        &self,
        kind: &str,
    ) -> Result<Option<DecomposedReadListFilter>, EngineError> {
        let mut preds = Vec::new();
        let mut source_types = Vec::new();
        let mut property_predicates = Vec::new();
        for term in &self.terms {
            match term {
                FilterTerm::Json(p) => preds.push(p.clone()),
                FilterTerm::Status(s) => {
                    preds.push(Predicate::json_path_eq("$.status", ScalarValue::Text(s.clone()))?);
                }
                FilterTerm::CreatedAfter(b) => {
                    preds.push(Predicate::json_path_compare(
                        "$.created_at",
                        ComparisonOp::Gte,
                        ScalarValue::Integer(*b),
                    )?);
                }
                FilterTerm::Kind(k) => {
                    // Constant-fold vs the partition argument (D1 impl decision).
                    if k != kind {
                        return Ok(None);
                    }
                }
                FilterTerm::SourceType(s) => {
                    // Checked against snapshot (`resolve_source_type_on`) in `read_list_in_tx`
                    // so explicitly enrolled R1 custom vector kinds match too.
                    source_types.push(s.clone());
                }
                FilterTerm::Property(pred) => {
                    property_predicates.push(pred.clone());
                }
            }
        }
        Ok(Some((preds, source_types, property_predicates)))
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn lower_for_read_list(
        &self,
        kind: &str,
    ) -> Result<Option<Vec<Predicate>>, EngineError> {
        let Some((preds, source_types, property_predicates)) =
            self.decompose_for_read_list(kind)?
        else {
            return Ok(None);
        };
        for s in source_types {
            match resolve_builtin_source_type(kind) {
                Some(resolved) if resolved == s.as_str() => {}
                _ => return Ok(None),
            }
        }
        if !property_predicates.is_empty() {
            return Err(EngineError::InvalidFilter {
                reason: "property predicates require reader snapshot validation".to_string(),
            });
        }
        Ok(Some(preds))
    }

    /// 0.8.11 Slice 40 — test seam: expose the vec0 backend dispatch so the
    /// unification suite can pin the typed-rejection (RED→GREEN) and that a
    /// metadata-only Filter lowers losslessly. Returns the lowered
    /// [`SearchFilter`] (or `InvalidFilter` for a `Json` term).
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn to_search_filter_for_test(&self) -> Result<SearchFilter, EngineError> {
        self.to_search_filter()
    }

    /// 0.8.11 Slice 40 — test seam: expose the `read.list` backend lowering so
    /// the unification suite can pin total dispatch incl. the `SourceType`/`Kind`
    /// constant-folds. `Ok(None)` == constant-folded-empty.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn lower_for_read_list_for_test(
        &self,
        kind: &str,
    ) -> Result<Option<Vec<Predicate>>, EngineError> {
        self.lower_for_read_list(kind)
    }
}

/// 0.8.20 Slice 15e fix-2 finding 1 [P2] + keystone closeout fix-3 (codex §9 [P2],
/// TOCTOU) — reject a search filter that names an attribute with NO declared
/// `filterable` projection, ON THE READER'S OWN SNAPSHOT, before the vec0 SQL is
/// built.
///
/// The vector arm lowers each `filter.attributes` term to `AND attr_<hex>=?`
/// against a vec0 metadata column that exists ONLY for a declared `filterable`
/// projection (the reshape in [`reconcile_vector_attr_columns`] tracks exactly the
/// registry's `filterable` set; see `desired_vector_attr_columns`). A name that
/// is not a declared `filterable` projection therefore has no column: the vec0 KNN
/// would fail with `no such column` (surfacing as an opaque `Storage` error),
/// while the FTS arm ([`hit_attributes_pass_filter`]) would silently no-match. That
/// divergence violates ADR-0.8.11 D3 (every filter term has a DEFINED, arm-uniform
/// outcome).
///
/// fix-3 snapshot contract: this is called from [`read_search_in_tx`] INSIDE the
/// reader's `DEFERRED` transaction, so the `_fathomdb_projection_registry` it reads
/// and the `vector_default` columns [`vector_filter_clause`] compiles against are
/// the SAME WAL snapshot. A concurrent `configure_projections` DROP either commits
/// before this snapshot is pinned (then BOTH the registry and the vec0 columns show
/// the attribute gone ⇒ a consistent `InvalidFilter`) or after (then it is invisible
/// to this transaction and BOTH still show it declared ⇒ the query runs against the
/// column it validated). The registry's `filterable` set is the arm-INDEPENDENT
/// authority (correct even with no embedder / no `vector_default`, where a
/// declared-`filterable` term still filters legitimately via the row-owned
/// `canonical_attributes` EAV store). The caller re-raises
/// [`SnapshotFilterError::InvalidFilter`] as the EXISTING typed
/// [`EngineError::InvalidFilter`], so both arms see the SAME rejection because it is
/// raised before either runs.
pub(crate) fn validate_property_predicates_on_snapshot(
    conn: &Connection,
    predicates: &[PropertyPredicate],
) -> Result<(), SnapshotFilterError> {
    if predicates.is_empty() {
        return Ok(());
    }
    if let Err(EngineError::InvalidFilter { reason }) = validate_property_predicate_tree(predicates)
    {
        return Err(SnapshotFilterError::InvalidFilter(reason));
    }
    let registry = load_projection_registry(conn)?;
    let mut keys: Vec<&str> = Vec::new();
    for pred in predicates {
        collect_property_predicate_keys(pred, &mut keys);
    }
    for key in keys {
        let Some(stored) = registry.get(&(PropertyEntityClass::Node, key.to_string())) else {
            if registry.contains_key(&(PropertyEntityClass::Edge, key.to_string())) {
                return Err(SnapshotFilterError::InvalidFilter(format!(
                    "property predicate key {key:?} is edge-scoped and cannot filter node queries"
                )));
            }
            return Err(SnapshotFilterError::InvalidFilter(format!(
                "property predicate key {key:?} is not a declared `filterable` projection; \
                 declare it via configure_projections before filtering on it"
            )));
        };
        if !stored.roles.contains(&ProjectionRole::Filterable) {
            return Err(SnapshotFilterError::InvalidFilter(format!(
                "property predicate key {key:?} is not declared `filterable`"
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_filter_attributes_on_snapshot(
    conn: &Connection,
    filter: &SearchFilter,
) -> Result<(), SnapshotFilterError> {
    if filter.attributes.is_empty() && filter.property_predicates.is_empty() {
        return Ok(());
    }
    if !filter.attributes.is_empty() {
        // `?` maps a registry-read failure to `SnapshotFilterError::Sqlite` (unchanged
        // `Storage` semantics for a genuine backend fault) via the `From` impl.
        let registry = load_projection_registry(conn)?;
        for (name, _value) in &filter.attributes {
            let declared_filterable = registry
                .get(&(PropertyEntityClass::Node, name.clone()))
                .is_some_and(|s| s.roles.contains(&ProjectionRole::Filterable));
            if !declared_filterable {
                return Err(SnapshotFilterError::InvalidFilter(format!(
                    "filter attribute {name:?} is not a declared `filterable` projection; \
                     declare it via configure_projections before filtering on it"
                )));
            }
        }
    }
    validate_property_predicates_on_snapshot(conn, &filter.property_predicates)
}

pub(crate) enum SnapshotFilterError {
    Sqlite(rusqlite::Error),
    InvalidFilter(String),
}

impl From<rusqlite::Error> for SnapshotFilterError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

fn property_comparison_sql_op(op: PropertyComparisonOp) -> &'static str {
    match op {
        PropertyComparisonOp::Eq => "=",
        PropertyComparisonOp::Ne => "!=",
        PropertyComparisonOp::Lt => "<",
        PropertyComparisonOp::Lte => "<=",
        PropertyComparisonOp::Gt => ">",
        PropertyComparisonOp::Gte => ">=",
    }
}

fn is_packed_pushable_property_predicate(pred: &PropertyPredicate) -> bool {
    match pred {
        PropertyPredicate::Compare { op, value, .. } => {
            matches!(op, PropertyComparisonOp::Eq | PropertyComparisonOp::Ne)
                && matches!(value, PropertyValue::String(_) | PropertyValue::Bool(_))
        }
        PropertyPredicate::In { values, .. } => {
            !values.is_empty()
                && (values.iter().all(|v| matches!(v, PropertyValue::String(_)))
                    || values.iter().all(|v| matches!(v, PropertyValue::Bool(_))))
        }
        PropertyPredicate::And(_) | PropertyPredicate::Or(_) => false,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CpvDomain {
    Text,
    Num,
    Bool,
}

impl CpvDomain {
    fn of(value: &PropertyValue) -> Self {
        match value {
            PropertyValue::String(_) => Self::Text,
            PropertyValue::Int(_) | PropertyValue::Float(_) => Self::Num,
            PropertyValue::Bool(_) => Self::Bool,
        }
    }

    fn column(self) -> &'static str {
        match self {
            Self::Text => "text_val",
            Self::Num => "num_val",
            Self::Bool => "bool_val",
        }
    }
}

enum CpvLeaf<'a> {
    Compare { op: PropertyComparisonOp, value: &'a PropertyValue },
    In { values: &'a [PropertyValue] },
}

impl<'a> CpvLeaf<'a> {
    fn domain(&self) -> Option<CpvDomain> {
        match self {
            Self::Compare { value, .. } => Some(CpvDomain::of(value)),
            Self::In { values } => values.first().map(CpvDomain::of),
        }
    }
}

struct CpvKeyGroup<'a> {
    key: &'a str,
    preds: Vec<CpvLeaf<'a>>,
    has_domain_conflict: bool,
}

fn split_top_level_cpv_predicates<'a>(
    predicates: &'a [PropertyPredicate],
) -> (Vec<CpvKeyGroup<'a>>, Vec<&'a PropertyPredicate>) {
    let mut groups: Vec<CpvKeyGroup<'a>> = Vec::new();
    let mut complex: Vec<&'a PropertyPredicate> = Vec::new();
    let mut index_by_key: std::collections::HashMap<&'a str, usize> =
        std::collections::HashMap::with_capacity(predicates.len());
    for pred in predicates {
        let (key, leaf) = match pred {
            PropertyPredicate::Compare { key, op, value } => {
                (key.as_str(), CpvLeaf::Compare { op: *op, value })
            }
            PropertyPredicate::In { key, values } if !values.is_empty() => {
                (key.as_str(), CpvLeaf::In { values: values.as_slice() })
            }
            other => {
                complex.push(other);
                continue;
            }
        };
        let Some(domain) = leaf.domain() else {
            complex.push(pred);
            continue;
        };
        if let Some(&idx) = index_by_key.get(key) {
            let group = &mut groups[idx];
            if group.preds[0].domain() != Some(domain) {
                group.has_domain_conflict = true;
            }
            group.preds.push(leaf);
        } else {
            let idx = groups.len();
            index_by_key.insert(key, idx);
            groups.push(CpvKeyGroup { key, preds: vec![leaf], has_domain_conflict: false });
        }
    }
    (groups, complex)
}

/// Rank a same-key CPV predicate group by estimated selectivity for vector
/// preselection (`bounded range > scalar Eq > scalar In > unbounded range > bool Eq/In > Ne`).
fn rank_cpv_group_for_preselection(group: &CpvKeyGroup<'_>) -> u8 {
    if group.has_domain_conflict {
        return 6;
    }
    let mut has_eq = false;
    let mut has_in = false;
    let mut has_lower = false;
    let mut has_upper = false;
    let mut is_bool = false;
    for pred in &group.preds {
        if pred.domain() == Some(CpvDomain::Bool) {
            is_bool = true;
        }
        match pred {
            CpvLeaf::Compare { op: PropertyComparisonOp::Eq, .. } => has_eq = true,
            CpvLeaf::Compare {
                op: PropertyComparisonOp::Gt | PropertyComparisonOp::Gte, ..
            } => {
                has_lower = true;
            }
            CpvLeaf::Compare {
                op: PropertyComparisonOp::Lt | PropertyComparisonOp::Lte, ..
            } => {
                has_upper = true;
            }
            CpvLeaf::Compare { op: PropertyComparisonOp::Ne, .. } => {}
            CpvLeaf::In { .. } => has_in = true,
        }
    }
    if has_lower && has_upper {
        6
    } else if has_eq && !is_bool {
        5
    } else if has_in && !is_bool {
        4
    } else if has_lower || has_upper {
        3
    } else if has_eq || has_in {
        2
    } else {
        1
    }
}

fn bind_property_value(
    value: &PropertyValue,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
) -> usize {
    use rusqlite::types::Value;
    let sql_val = match value {
        PropertyValue::String(s) => Value::Text(s.clone()),
        PropertyValue::Int(i) => Value::Integer(*i),
        PropertyValue::Float(f) => Value::Real(normalize_finite_f64(*f).unwrap_or(0.0)),
        PropertyValue::Bool(b) => Value::Integer(i64::from(*b)),
    };
    params.push(sql_val);
    base_offset + params.len()
}

fn append_cpv_group_value_conditions(
    cpv_alias: &str,
    group: &CpvKeyGroup<'_>,
    base_offset: usize,
    disable_secondary_indexes: bool,
    params: &mut Vec<rusqlite::types::Value>,
    out: &mut String,
) {
    let col_prefix = if disable_secondary_indexes { "+" } else { "" };
    let mut emitted_text_guard = false;
    let mut emitted_num_guard = false;
    let mut emitted_bool_guard = false;
    for pred in &group.preds {
        let Some(domain) = pred.domain() else {
            out.push_str(" AND 0");
            continue;
        };
        let col = domain.column();
        let needs_guard = match domain {
            CpvDomain::Text => {
                let first = !emitted_text_guard;
                emitted_text_guard = true;
                first
            }
            CpvDomain::Num => {
                let first = !emitted_num_guard;
                emitted_num_guard = true;
                first
            }
            CpvDomain::Bool => {
                let first = !emitted_bool_guard;
                emitted_bool_guard = true;
                first
            }
        };
        if needs_guard {
            out.push_str(&format!(" AND {col_prefix}{cpv_alias}.{col} IS NOT NULL"));
        }
        match pred {
            CpvLeaf::Compare { op, value } => {
                let sql_op = property_comparison_sql_op(*op);
                let val_index = bind_property_value(value, base_offset, params);
                out.push_str(&format!(" AND {col_prefix}{cpv_alias}.{col} {sql_op} ?{val_index}"));
            }
            CpvLeaf::In { values } => {
                let canon = canonicalize_in_values(values);
                if canon.is_empty() {
                    out.push_str(" AND 0");
                } else {
                    let placeholders: Vec<String> = canon
                        .iter()
                        .map(|v| format!("?{}", bind_property_value(v, base_offset, params)))
                        .collect();
                    out.push_str(&format!(
                        " AND {col_prefix}{cpv_alias}.{col} IN ({})",
                        placeholders.join(", ")
                    ));
                }
            }
        }
    }
}

fn cpv_group_condition_sql(
    cpv_alias: &str,
    group: &CpvKeyGroup<'_>,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
) -> String {
    params.push(rusqlite::types::Value::Text(group.key.to_string()));
    let key_index = base_offset + params.len();
    let mut out =
        format!("{cpv_alias}.entity_class = 'node' AND {cpv_alias}.attr_name = ?{key_index}");
    append_cpv_group_value_conditions(cpv_alias, group, base_offset, false, params, &mut out);
    out
}

fn append_core_node_filter_sql(
    filter: &SearchFilter,
    alias: &str,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
    sql: &mut String,
) {
    use rusqlite::types::Value;
    let mut bind = |value: Value| {
        params.push(value);
        base_offset + params.len()
    };
    if let Some(value) = &filter.source_type {
        let index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(
            " AND COALESCE(\
             CASE {alias}.kind WHEN 'email' THEN 'email' WHEN 'article' THEN 'article' \
             WHEN 'paper' THEN 'paper' WHEN 'meeting' THEN 'meeting' WHEN 'note' THEN 'note' \
             WHEN 'todo' THEN 'todo' WHEN 'doc' THEN 'article' ELSE NULL END, \
             (SELECT vk.kind FROM _fathomdb_vector_kinds vk \
              WHERE vk.kind = {alias}.kind AND vk.kind <> 'edge_fact')\
             ) = ?{index}"
        ));
    }
    if let Some(value) = &filter.kind {
        let index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(" AND {alias}.kind = ?{index}"));
    }
    if let Some(value) = filter.created_after {
        let index = bind(Value::Integer(value));
        sql.push_str(&format!(
            " AND EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc vm WHERE vm.rowid = {alias}.write_cursor \
             AND vm.created_at >= ?{index})"
        ));
    }
    if let Some(value) = &filter.status {
        let index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(
            " AND EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc vm WHERE vm.rowid = {alias}.write_cursor \
             AND vm.status = ?{index})"
        ));
    }
}

/// Select the most selective top-level `property_predicates` entry to drive an
/// indexed `canonical_property_values` outer loop (`Eq` on string/number before
/// `In` on string/number before `Eq`/`In` on bool before range `Lt`/`Lte`/`Gt`/`Gte`).
/// Returns `(index, is_eq)`, or `None` when empty or `Ne`/boolean-group-only.
///
/// For `In` drivers, `is_eq` is strictly `false` so `canonical_page` emits
/// `+cpv_0.write_cursor > ?after_idx` and `ORDER BY n.write_cursor ASC`,
/// steering SQLite onto `canonical_property_values_{text,num,bool}_idx`.
pub(crate) fn select_cpv_driver_predicate(
    predicates: &[PropertyPredicate],
) -> Option<(usize, bool)> {
    let mut best: Option<(u8, usize, bool)> = None;
    for (idx, pred) in predicates.iter().enumerate() {
        let (rank, is_eq) = match pred {
            PropertyPredicate::Compare { op: PropertyComparisonOp::Eq, value, .. } => match value {
                PropertyValue::Bool(_) => (2u8, true),
                PropertyValue::String(_) | PropertyValue::Int(_) | PropertyValue::Float(_) => {
                    (4u8, true)
                }
            },
            PropertyPredicate::In { values, .. } if !values.is_empty() => match values[0] {
                PropertyValue::Bool(_) => (2u8, false),
                PropertyValue::String(_) | PropertyValue::Int(_) | PropertyValue::Float(_) => {
                    (3u8, false)
                }
            },
            PropertyPredicate::Compare {
                op:
                    PropertyComparisonOp::Lt
                    | PropertyComparisonOp::Lte
                    | PropertyComparisonOp::Gt
                    | PropertyComparisonOp::Gte,
                ..
            } => (1u8, false),
            PropertyPredicate::Compare { op: PropertyComparisonOp::Ne, .. }
            | PropertyPredicate::In { .. }
            | PropertyPredicate::And(_)
            | PropertyPredicate::Or(_) => continue,
        };
        if best.is_none_or(|(best_rank, _, _)| rank > best_rank) {
            best = Some((rank, idx, is_eq));
            if rank == 4 {
                break;
            }
        }
    }
    best.map(|(_, idx, is_eq)| (idx, is_eq))
}

pub(crate) fn cpv_property_condition_sql(
    cpv_alias: &str,
    pred: &PropertyPredicate,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
) -> String {
    use rusqlite::types::Value;
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            params.push(Value::Text(key.clone()));
            let key_index = base_offset + params.len();
            let sql_op = property_comparison_sql_op(*op);
            let col = CpvDomain::of(value).column();
            let val_index = bind_property_value(value, base_offset, params);
            format!(
                "{cpv_alias}.entity_class = 'node' \
                 AND {cpv_alias}.attr_name = ?{key_index} \
                 AND {cpv_alias}.{col} IS NOT NULL \
                 AND {cpv_alias}.{col} {sql_op} ?{val_index}"
            )
        }
        PropertyPredicate::In { key, values } => {
            let canon = canonicalize_in_values(values);
            let Some(first) = canon.first() else {
                return "0".to_string();
            };
            params.push(Value::Text(key.clone()));
            let key_index = base_offset + params.len();
            let col = CpvDomain::of(first).column();
            let placeholders: Vec<String> = canon
                .iter()
                .map(|v| format!("?{}", bind_property_value(v, base_offset, params)))
                .collect();
            format!(
                "{cpv_alias}.entity_class = 'node' \
                 AND {cpv_alias}.attr_name = ?{key_index} \
                 AND {cpv_alias}.{col} IS NOT NULL \
                 AND {cpv_alias}.{col} IN ({})",
                placeholders.join(", ")
            )
        }
        PropertyPredicate::And(_) | PropertyPredicate::Or(_) => "0".to_string(),
    }
}

/// Recursively compile a [`PropertyPredicate`] tree (`Compare`, `In`, `And`, `Or`)
/// into a SQL boolean expression over `canonical_property_values`, using unary `+`
/// ONLY on the outer `{cursor_expr}` and inner value columns so SQLite always uses
/// the clustered `WITHOUT ROWID` `PRIMARY KEY (entity_class, write_cursor, attr_name)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn append_property_expr_cpv_sql(
    entity_class: &str,
    cursor_expr: &str,
    pred: &PropertyPredicate,
    base_offset: usize,
    alias_prefix: &str,
    alias_counter: &mut usize,
    params: &mut Vec<rusqlite::types::Value>,
    out: &mut String,
) {
    use rusqlite::types::Value;
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            let cpv_alias = format!("{alias_prefix}{}", *alias_counter);
            *alias_counter += 1;
            params.push(Value::Text(key.clone()));
            let key_index = base_offset + params.len();
            let col = CpvDomain::of(value).column();
            let sql_op = property_comparison_sql_op(*op);
            let val_index = bind_property_value(value, base_offset, params);
            out.push_str(&format!(
                "EXISTS(SELECT 1 FROM canonical_property_values {cpv_alias} \
                 WHERE {cpv_alias}.entity_class = '{entity_class}' \
                 AND {cpv_alias}.write_cursor = +{cursor_expr} \
                 AND {cpv_alias}.attr_name = ?{key_index} \
                 AND +{cpv_alias}.{col} IS NOT NULL \
                 AND +{cpv_alias}.{col} {sql_op} ?{val_index})"
            ));
        }
        PropertyPredicate::In { key, values } => {
            let canon = canonicalize_in_values(values);
            let Some(first) = canon.first() else {
                out.push('0');
                return;
            };
            let cpv_alias = format!("{alias_prefix}{}", *alias_counter);
            *alias_counter += 1;
            params.push(Value::Text(key.clone()));
            let key_index = base_offset + params.len();
            let col = CpvDomain::of(first).column();
            let placeholders: Vec<String> = canon
                .iter()
                .map(|v| format!("?{}", bind_property_value(v, base_offset, params)))
                .collect();
            out.push_str(&format!(
                "EXISTS(SELECT 1 FROM canonical_property_values {cpv_alias} \
                 WHERE {cpv_alias}.entity_class = '{entity_class}' \
                 AND {cpv_alias}.write_cursor = +{cursor_expr} \
                 AND {cpv_alias}.attr_name = ?{key_index} \
                 AND +{cpv_alias}.{col} IS NOT NULL \
                 AND +{cpv_alias}.{col} IN ({}))",
                placeholders.join(", ")
            ));
        }
        PropertyPredicate::And(children) => {
            if children.is_empty() {
                out.push('0');
                return;
            }
            out.push('(');
            for (i, child) in children.iter().enumerate() {
                if i > 0 {
                    out.push_str(" AND ");
                }
                append_property_expr_cpv_sql(
                    entity_class,
                    cursor_expr,
                    child,
                    base_offset,
                    alias_prefix,
                    alias_counter,
                    params,
                    out,
                );
            }
            out.push(')');
        }
        PropertyPredicate::Or(children) => {
            if children.is_empty() {
                out.push('0');
                return;
            }
            out.push('(');
            for (i, child) in children.iter().enumerate() {
                if i > 0 {
                    out.push_str(" OR ");
                }
                append_property_expr_cpv_sql(
                    entity_class,
                    cursor_expr,
                    child,
                    base_offset,
                    alias_prefix,
                    alias_counter,
                    params,
                    out,
                );
            }
            out.push(')');
        }
    }
}

fn append_cpv_group_exists_predicate(
    alias: &str,
    cpv_alias: &str,
    group: &CpvKeyGroup<'_>,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
    sql: &mut String,
) {
    params.push(rusqlite::types::Value::Text(group.key.to_string()));
    let key_index = base_offset + params.len();
    let mut cond = format!(
        "{cpv_alias}.entity_class = 'node' \
         AND {cpv_alias}.write_cursor = +{alias}.write_cursor \
         AND {cpv_alias}.attr_name = ?{key_index}"
    );
    // Unary `+` on value columns disables the partial secondary indexes
    // (`canonical_property_values_{text,num,bool}_idx`) inside this correlated
    // EXISTS subquery so SQLite always uses the clustered `WITHOUT ROWID`
    // `PRIMARY KEY (entity_class, write_cursor, attr_name)` O(log N) point lookup
    // instead of scanning a secondary index range per outer row.
    append_cpv_group_value_conditions(cpv_alias, group, base_offset, true, params, &mut cond);
    sql.push_str(&format!(
        " AND EXISTS(SELECT 1 FROM canonical_property_values {cpv_alias} WHERE {cond})"
    ));
    if group.has_domain_conflict {
        sql.push_str(" AND 0");
    }
}

fn append_inline_property_expr(
    alias: &str,
    pred: &PropertyPredicate,
    registry: &std::collections::BTreeMap<(PropertyEntityClass, String), StoredProjection>,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
    sql: &mut String,
) -> rusqlite::Result<()> {
    use rusqlite::types::Value;
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            let stored = registry
                .get(&(PropertyEntityClass::Node, key.clone()))
                .ok_or(rusqlite::Error::InvalidQuery)?;
            params.push(Value::Text(key.clone()));
            let key_index = base_offset + params.len();
            params.push(Value::Text(crate::projection_registry::projection_json_path(key, stored)));
            let path_index = base_offset + params.len();
            let sql_op = property_comparison_sql_op(*op);
            let safe_props =
                format!("CASE WHEN json_valid({alias}.properties) THEN {alias}.properties END");
            let safe_body_type = format!(
                "CASE WHEN json_valid({alias}.body) THEN json_type({alias}.body, ?{path_index}) END"
            );
            let safe_body_val = format!(
                "CASE WHEN json_valid({alias}.body) THEN json_extract({alias}.body, ?{path_index}) END"
            );
            let vi = bind_property_value(value, base_offset, params);
            let (prop_cond, body_cond) = match value {
                PropertyValue::String(_) => (
                    format!("pe.type = 'text' AND pe.value {sql_op} ?{vi}"),
                    format!("{safe_body_type} = 'text' AND {safe_body_val} {sql_op} ?{vi}"),
                ),
                PropertyValue::Int(_) | PropertyValue::Float(_) => (
                    format!("pe.type IN ('integer', 'real') AND pe.value {sql_op} ?{vi}"),
                    format!(
                        "{safe_body_type} IN ('integer', 'real') AND {safe_body_val} {sql_op} ?{vi}"
                    ),
                ),
                PropertyValue::Bool(_) => (
                    format!(
                        "pe.type IN ('true', 'false') \
                         AND (CASE pe.type WHEN 'true' THEN 1 ELSE 0 END) {sql_op} ?{vi}"
                    ),
                    format!(
                        "{safe_body_type} IN ('true', 'false') \
                         AND (CASE {safe_body_type} WHEN 'true' THEN 1 ELSE 0 END) {sql_op} ?{vi}"
                    ),
                ),
            };
            sql.push_str(&format!(
                "(EXISTS(SELECT 1 FROM json_each({safe_props}) pe \
                  WHERE pe.key = ?{key_index} AND {prop_cond}) \
                  OR (NOT EXISTS(SELECT 1 FROM json_each({safe_props}) pe \
                  WHERE pe.key = ?{key_index}) \
                  AND {body_cond}))"
            ));
            Ok(())
        }
        PropertyPredicate::In { key, values } => {
            let canon = canonicalize_in_values(values);
            let Some(first) = canon.first() else {
                sql.push('0');
                return Ok(());
            };
            let stored = registry
                .get(&(PropertyEntityClass::Node, key.clone()))
                .ok_or(rusqlite::Error::InvalidQuery)?;
            params.push(Value::Text(key.clone()));
            let key_index = base_offset + params.len();
            params.push(Value::Text(crate::projection_registry::projection_json_path(key, stored)));
            let path_index = base_offset + params.len();
            let safe_props =
                format!("CASE WHEN json_valid({alias}.properties) THEN {alias}.properties END");
            let safe_body_type = format!(
                "CASE WHEN json_valid({alias}.body) THEN json_type({alias}.body, ?{path_index}) END"
            );
            let safe_body_val = format!(
                "CASE WHEN json_valid({alias}.body) THEN json_extract({alias}.body, ?{path_index}) END"
            );
            let placeholders: Vec<String> = canon
                .iter()
                .map(|v| format!("?{}", bind_property_value(v, base_offset, params)))
                .collect();
            let in_list = placeholders.join(", ");
            let (prop_cond, body_cond) = match first {
                PropertyValue::String(_) => (
                    format!("pe.type = 'text' AND pe.value IN ({in_list})"),
                    format!("{safe_body_type} = 'text' AND {safe_body_val} IN ({in_list})"),
                ),
                PropertyValue::Int(_) | PropertyValue::Float(_) => (
                    format!("pe.type IN ('integer', 'real') AND pe.value IN ({in_list})"),
                    format!(
                        "{safe_body_type} IN ('integer', 'real') AND {safe_body_val} IN ({in_list})"
                    ),
                ),
                PropertyValue::Bool(_) => (
                    format!(
                        "pe.type IN ('true', 'false') \
                         AND (CASE pe.type WHEN 'true' THEN 1 ELSE 0 END) IN ({in_list})"
                    ),
                    format!(
                        "{safe_body_type} IN ('true', 'false') \
                         AND (CASE {safe_body_type} WHEN 'true' THEN 1 ELSE 0 END) IN ({in_list})"
                    ),
                ),
            };
            sql.push_str(&format!(
                "(EXISTS(SELECT 1 FROM json_each({safe_props}) pe \
                  WHERE pe.key = ?{key_index} AND {prop_cond}) \
                  OR (NOT EXISTS(SELECT 1 FROM json_each({safe_props}) pe \
                  WHERE pe.key = ?{key_index}) \
                  AND {body_cond}))"
            ));
            Ok(())
        }
        PropertyPredicate::And(children) => {
            if children.is_empty() {
                sql.push('0');
                return Ok(());
            }
            sql.push('(');
            for (i, child) in children.iter().enumerate() {
                if i > 0 {
                    sql.push_str(" AND ");
                }
                append_inline_property_expr(alias, child, registry, base_offset, params, sql)?;
            }
            sql.push(')');
            Ok(())
        }
        PropertyPredicate::Or(children) => {
            if children.is_empty() {
                sql.push('0');
                return Ok(());
            }
            sql.push('(');
            for (i, child) in children.iter().enumerate() {
                if i > 0 {
                    sql.push_str(" OR ");
                }
                append_inline_property_expr(alias, child, registry, base_offset, params, sql)?;
            }
            sql.push(')');
            Ok(())
        }
    }
}

fn append_inline_attr_predicate(
    alias: &str,
    name: &str,
    value: &str,
    stored: &StoredProjection,
    base_offset: usize,
    params: &mut Vec<rusqlite::types::Value>,
    sql: &mut String,
) {
    use rusqlite::types::Value;
    let mut bind = |v: Value| {
        params.push(v);
        base_offset + params.len()
    };
    let key_index = bind(Value::Text(name.to_string()));
    let path_index =
        bind(Value::Text(crate::projection_registry::projection_json_path(name, stored)));
    let val_index = bind(Value::Text(value.to_string()));
    let safe_props =
        format!("CASE WHEN json_valid({alias}.properties) THEN {alias}.properties END");
    let scalar = crate::projection_registry::scalar_attribute_sql(
        &format!("{alias}.body"),
        &format!("?{path_index}"),
    );
    sql.push_str(&format!(
        " AND (EXISTS(SELECT 1 FROM json_each({safe_props}) pe \
         WHERE pe.key = ?{key_index} \
         AND (CASE pe.type \
              WHEN 'text' THEN pe.value \
              WHEN 'true' THEN 'true' \
              WHEN 'false' THEN 'false' \
              WHEN 'integer' THEN CAST(pe.value AS TEXT) \
              WHEN 'real' THEN CAST(pe.value AS TEXT) END) = ?{val_index}) \
         OR (NOT EXISTS(SELECT 1 FROM json_each({safe_props}) pe \
         WHERE pe.key = ?{key_index}) \
         AND {scalar} = ?{val_index}))"
    ));
}

pub(crate) fn filter_needs_preselection(
    _conn: Option<&Connection>,
    filter: Option<&SearchFilter>,
    view: &ReadView,
) -> rusqlite::Result<bool> {
    let Some(filter) = filter else {
        return Ok(false);
    };
    let relaxed = view.include_superseded || view.include_inactive;
    if relaxed && (!filter.attributes.is_empty() || !filter.property_predicates.is_empty()) {
        return Ok(true);
    }
    if filter.property_predicates.iter().any(|pred| !is_packed_pushable_property_predicate(pred)) {
        return Ok(true);
    }
    if filter.attributes.iter().any(|(_, value)| {
        value == "true"
            || value == "false"
            || value.parse::<i64>().is_ok()
            || value.parse::<f64>().is_ok_and(f64::is_finite)
    }) {
        return Ok(true);
    }
    Ok(false)
}

/// Build the relational preselection SQL returning candidate `write_cursor`s
/// (`SELECT cn.write_cursor AS rowid ...`) for predicates that cannot be pushed
/// directly into Path A chunk-attr scanning (ranges, numeric `Eq`/`Ne`, or
/// relaxed `ReadView` inline evaluation).
///
/// Bind parameters start at `?1`.
pub(crate) fn build_vector_preselection_sql(
    conn: Option<&Connection>,
    filter: &SearchFilter,
    view: &ReadView,
    scope: &crate::scope::ScopePredicate,
) -> rusqlite::Result<(String, Vec<rusqlite::types::Value>)> {
    use rusqlite::types::Value;
    let mut params_out: Vec<Value> = Vec::new();
    let base_offset = 0usize;
    let (scope_sql, _) = scope.sql_clause("cn.scope", base_offset + params_out.len() + 1);
    scope.push_values(&mut params_out);
    let mut candidate_from = String::from("FROM canonical_nodes cn");
    let mut candidate_joins = String::new();
    let mut candidate_where = format!(
        "WHERE {scope_sql} \
         AND EXISTS(SELECT 1 FROM _fathomdb_vector_rows vr WHERE vr.write_cursor = cn.write_cursor)"
    );
    candidate_where.push_str(&view.existence_sql("cn"));
    append_core_node_filter_sql(filter, "cn", base_offset, &mut params_out, &mut candidate_where);

    let relaxed = view.include_superseded || view.include_inactive;
    if !relaxed {
        let (mut cpv_groups, complex_preds) =
            split_top_level_cpv_predicates(&filter.property_predicates);
        cpv_groups.sort_by(|a, b| {
            rank_cpv_group_for_preselection(b).cmp(&rank_cpv_group_for_preselection(a))
        });
        let has_conflict = cpv_groups.iter().any(|g| g.has_domain_conflict);
        // Join all CPV/CA aliases via INNER JOIN so SQLite can choose the most selective
        // predicate index, then CROSS JOIN `canonical_nodes cn` last so SQLite never
        // scans `canonical_nodes` (with or without `ANALYZE`).
        let mut driver_alias: Option<String> = None;
        for (ordinal, group) in cpv_groups.iter().enumerate() {
            let cpv_alias = format!("cpv_v{ordinal}");
            let cond = cpv_group_condition_sql(&cpv_alias, group, base_offset, &mut params_out);
            if let Some(driver) = driver_alias.as_deref() {
                candidate_joins.push_str(&format!(
                    " INNER JOIN canonical_property_values {cpv_alias} \
                      ON {cpv_alias}.write_cursor = {driver}.write_cursor AND {cond}"
                ));
            } else {
                driver_alias = Some(cpv_alias.clone());
                candidate_from = format!("FROM canonical_property_values {cpv_alias}");
                candidate_where.push_str(&format!(" AND {cond}"));
            }
        }
        for (ordinal, (name, value)) in filter.attributes.iter().enumerate() {
            params_out.push(Value::Text(name.clone()));
            let name_index = base_offset + params_out.len();
            params_out.push(Value::Text(value.clone()));
            let value_index = base_offset + params_out.len();
            let ca_alias = format!("ca_v{ordinal}");
            if let Some(driver) = driver_alias.as_deref() {
                candidate_joins.push_str(&format!(
                    " INNER JOIN canonical_attributes {ca_alias} \
                      ON {ca_alias}.write_cursor = {driver}.write_cursor \
                      AND {ca_alias}.attr_name = ?{name_index} \
                      AND {ca_alias}.attr_value = ?{value_index}"
                ));
            } else {
                driver_alias = Some(ca_alias.clone());
                candidate_from = format!("FROM canonical_attributes {ca_alias}");
                candidate_where.push_str(&format!(
                    " AND {ca_alias}.attr_name = ?{name_index} \
                      AND {ca_alias}.attr_value = ?{value_index}"
                ));
            }
        }
        if let Some(driver) = driver_alias.as_deref() {
            candidate_joins.push_str(&format!(
                " CROSS JOIN canonical_nodes cn ON cn.write_cursor = {driver}.write_cursor"
            ));
        }
        let mut expr_counter = 0usize;
        for pred in complex_preds {
            candidate_where.push_str(" AND ");
            append_property_expr_cpv_sql(
                "node",
                "cn.write_cursor",
                pred,
                base_offset,
                "cpv_vx",
                &mut expr_counter,
                &mut params_out,
                &mut candidate_where,
            );
        }
        if has_conflict {
            candidate_where.push_str(" AND 0");
        }
    } else if let Some(conn) = conn {
        let registry = load_projection_registry(conn)?;
        for (name, value) in &filter.attributes {
            let stored = registry
                .get(&(PropertyEntityClass::Node, name.clone()))
                .ok_or(rusqlite::Error::InvalidQuery)?;
            append_inline_attr_predicate(
                "cn",
                name,
                value,
                stored,
                base_offset,
                &mut params_out,
                &mut candidate_where,
            );
        }
        for pred in &filter.property_predicates {
            candidate_where.push_str(" AND ");
            append_inline_property_expr(
                "cn",
                pred,
                &registry,
                base_offset,
                &mut params_out,
                &mut candidate_where,
            )?;
        }
    }

    let sql = format!(
        "SELECT cn.write_cursor AS rowid {candidate_from}{candidate_joins} {candidate_where}"
    );
    Ok((sql, params_out))
}

/// Build the Phase-1 vector SQL + `?1`-based parameters for query-plan inspection.
///
/// Pushable queries (unfiltered, core metadata, and any number of declared `String`/`Bool` `Eq`
/// or `Ne` predicates) scan `_fathomdb_vector_chunks` with partition/bounds pruning matching
/// `PackedVectorStore::search_filtered_with_explain`. Non-pushable predicates (ranges, numeric
/// `Eq`/`Ne`, or relaxed `ReadView`) return the relational preselection query from
/// [`build_vector_preselection_sql`].
#[cfg(any(test, feature = "test-hooks"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_vector_phase1_plan(
    conn: Option<&Connection>,
    filter: Option<&SearchFilter>,
    _final_limit: usize,
    view: &ReadView,
    edge_now: i64,
    scope: &crate::scope::ScopePredicate,
    _include_cosine: bool,
    elide_unscoped_filter: bool,
) -> rusqlite::Result<(String, Vec<rusqlite::types::Value>)> {
    use rusqlite::types::Value;
    if filter_needs_preselection(conn, filter, view)? {
        let filter = filter.expect("needs_preselection guarantees Some(filter)");
        return build_vector_preselection_sql(conn, filter, view, scope);
    }

    let chunk_filter = if !view.include_superseded && !view.include_inactive {
        "active_head_count > 0"
    } else {
        "live_count > 0"
    };
    let mut sql = format!(
        "SELECT chunk_id, kind, row_count, rowids_blob, bin_blob, active_mask, \
                lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob, \
                statuses_blob \
         FROM _fathomdb_vector_chunks \
         WHERE {chunk_filter}",
    );
    let mut params_out: Vec<Value> = Vec::new();
    let omit_scope = elide_unscoped_filter && scope.is_unscoped();
    if !omit_scope {
        let (clause, _) = scope.sql_clause("scope", params_out.len() + 1);
        scope.push_values(&mut params_out);
        sql.push_str(&format!(" AND {clause}"));
    }
    if let Some(f) = filter {
        if let Some(k) = &f.kind {
            params_out.push(Value::Text(k.clone()));
            sql.push_str(&format!(" AND kind = ?{}", params_out.len()));
        }
        if let Some(st) = &f.source_type {
            params_out.push(Value::Text(st.clone()));
            sql.push_str(&format!(" AND source_type = ?{}", params_out.len()));
        }
        if !view.include_out_of_window || f.kind.as_deref() == Some("edge_fact") {
            params_out.push(Value::Integer(edge_now));
            let idx = params_out.len();
            sql.push_str(&format!(" AND min_valid_from <= ?{idx} AND max_valid_until >= ?{idx}"));
        }
        if let Some(ca) = f.created_after {
            params_out.push(Value::Integer(ca));
            sql.push_str(&format!(" AND max_created_at >= ?{}", params_out.len()));
        }
    } else if !view.include_out_of_window {
        params_out.push(Value::Integer(edge_now));
        let idx = params_out.len();
        sql.push_str(&format!(" AND min_valid_from <= ?{idx} AND max_valid_until >= ?{idx}"));
    }
    Ok((sql, params_out))
}

/// Build the Phase-1 vector SQL for test inspection.
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn build_vector_phase1_sql(
    filter: Option<&SearchFilter>,
    final_limit: usize,
    view: &ReadView,
) -> String {
    let scope = crate::scope::ScopePredicate::unscoped();
    build_vector_phase1_plan(None, filter, final_limit, view, 0, &scope, false, false)
        .map(|(sql, _)| sql)
        .unwrap_or_default()
}

/// Compile node eligibility into SQL that executes before ranking or limits.
pub(crate) fn append_node_eligibility_sql(
    filter: Option<&SearchFilter>,
    alias: &str,
    params: &mut Vec<rusqlite::types::Value>,
) -> String {
    use rusqlite::types::Value;
    let Some(filter) = filter else {
        return String::new();
    };
    let mut sql = String::new();
    append_core_node_filter_sql(filter, alias, 0, params, &mut sql);
    let mut bind = |value: Value| {
        params.push(value);
        params.len()
    };
    for (ordinal, (name, value)) in filter.attributes.iter().enumerate() {
        let name_index = bind(Value::Text(name.clone()));
        let value_index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(
            " AND EXISTS(SELECT 1 FROM canonical_attributes ca{ordinal} \
             WHERE ca{ordinal}.write_cursor = {alias}.write_cursor \
             AND ca{ordinal}.attr_name = ?{name_index} \
             AND ca{ordinal}.attr_value = ?{value_index})"
        ));
    }
    let (cpv_groups, complex_preds) = split_top_level_cpv_predicates(&filter.property_predicates);
    for (ordinal, group) in cpv_groups.iter().enumerate() {
        append_cpv_group_exists_predicate(
            alias,
            &format!("cpv_p{ordinal}"),
            group,
            0,
            params,
            &mut sql,
        );
    }
    let mut expr_counter = 0usize;
    let cursor_expr = format!("{alias}.write_cursor");
    for pred in complex_preds {
        sql.push_str(" AND ");
        append_property_expr_cpv_sql(
            "node",
            &cursor_expr,
            pred,
            0,
            "cpv_x",
            &mut expr_counter,
            params,
            &mut sql,
        );
    }
    sql
}

pub(crate) fn append_node_eligibility_sql_view(
    connection: &Connection,
    filter: Option<&SearchFilter>,
    alias: &str,
    params: &mut Vec<rusqlite::types::Value>,
    view: &ReadView,
) -> rusqlite::Result<String> {
    append_node_eligibility_sql_with_inline(
        connection,
        filter,
        alias,
        params,
        view.include_superseded || view.include_inactive,
    )
}

/// Compile node eligibility into SQL evaluating BOTH `attributes` and
/// `property_predicates` inline against historical row JSON (`properties > body`)
/// rather than active-only `canonical_attributes` / `canonical_property_values`.
pub(crate) fn append_node_eligibility_sql_historical(
    connection: &Connection,
    filter: Option<&SearchFilter>,
    alias: &str,
    params: &mut Vec<rusqlite::types::Value>,
) -> rusqlite::Result<String> {
    append_node_eligibility_sql_with_inline(connection, filter, alias, params, true)
}

fn append_node_eligibility_sql_with_inline(
    connection: &Connection,
    filter: Option<&SearchFilter>,
    alias: &str,
    params: &mut Vec<rusqlite::types::Value>,
    force_inline: bool,
) -> rusqlite::Result<String> {
    if !force_inline {
        return Ok(append_node_eligibility_sql(filter, alias, params));
    }
    let Some(filter) = filter else {
        return Ok(String::new());
    };
    if filter.attributes.is_empty() && filter.property_predicates.is_empty() {
        return Ok(append_node_eligibility_sql(Some(filter), alias, params));
    }
    let mut base = filter.clone();
    base.attributes.clear();
    base.property_predicates.clear();
    let mut sql = append_node_eligibility_sql(Some(&base), alias, params);
    let registry = load_projection_registry(connection)?;
    for (name, value) in &filter.attributes {
        let stored = registry
            .get(&(PropertyEntityClass::Node, name.clone()))
            .ok_or(rusqlite::Error::InvalidQuery)?;
        append_inline_attr_predicate(alias, name, value, stored, 0, params, &mut sql);
    }
    for pred in &filter.property_predicates {
        sql.push_str(" AND ");
        append_inline_property_expr(alias, pred, &registry, 0, params, &mut sql)?;
    }
    Ok(sql)
}

/// Compile edge-hit eligibility before edge FTS ranking.
pub(crate) fn append_edge_eligibility_sql(
    filter: Option<&SearchFilter>,
    alias: &str,
    params: &mut Vec<rusqlite::types::Value>,
) -> String {
    use rusqlite::types::Value;
    let Some(filter) = filter else {
        return String::new();
    };
    let mut sql = String::new();
    let mut bind = |value: Value| {
        params.push(value);
        params.len()
    };
    if let Some(value) = &filter.source_type {
        let index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(" AND 'edge_fact' = ?{index}"));
    }
    if let Some(value) = &filter.kind {
        let index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(" AND {alias}.kind = ?{index}"));
    }
    if let Some(value) = filter.created_after {
        let index = bind(Value::Integer(value));
        sql.push_str(&format!(
            " AND EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc vm WHERE vm.rowid = {alias}.write_cursor \
             AND vm.created_at >= ?{index})"
        ));
    }
    if let Some(value) = &filter.status {
        let index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(
            " AND EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc vm WHERE vm.rowid = {alias}.write_cursor \
             AND vm.status = ?{index})"
        ));
    }
    for (ordinal, (name, value)) in filter.attributes.iter().enumerate() {
        let name_index = bind(Value::Text(name.clone()));
        let value_index = bind(Value::Text(value.clone()));
        sql.push_str(&format!(
            " AND EXISTS(SELECT 1 FROM canonical_attributes eca{ordinal} \
             WHERE eca{ordinal}.write_cursor = {alias}.write_cursor \
             AND eca{ordinal}.attr_name = ?{name_index} \
             AND eca{ordinal}.attr_value = ?{value_index})"
        ));
    }
    if !filter.property_predicates.is_empty() {
        sql.push_str(" AND 0");
    }
    sql
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn body_fts_rank_sql(
    validity: &str,
    lifecycle: &str,
    eligibility: &str,
    limit_clause: &str,
) -> String {
    body_fts_rank_sql_view("", validity, lifecycle, eligibility, limit_clause, &ReadView::default())
}

pub(crate) fn body_fts_rank_sql_view(
    fts_prefilter: &str,
    validity: &str,
    lifecycle: &str,
    eligibility: &str,
    limit_clause: &str,
    view: &ReadView,
) -> String {
    let existence = view.ownerless_existence_sql("cn");
    format!(
        "SELECT search_index.body, search_index.kind, search_index.write_cursor, \
         bm25(search_index), cn.logical_id, cn.source_id, search_index.rowid, cn.write_cursor, \
         search_index.body IS cn.body, search_index.kind IS cn.kind, cn.properties FROM search_index \
         LEFT JOIN canonical_nodes cn ON cn.write_cursor = search_index.write_cursor \
         WHERE search_index MATCH ?1{fts_prefilter} {existence}{validity}{lifecycle}{eligibility} \
         ORDER BY bm25(search_index), search_index.write_cursor{limit_clause}"
    )
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn edge_fts_rank_sql(validity: &str, eligibility: &str) -> String {
    edge_fts_rank_sql_view(validity, eligibility, &ReadView::default())
}

pub(crate) fn edge_fts_rank_sql_view(validity: &str, eligibility: &str, view: &ReadView) -> String {
    let existence = view.edge_existence_sql("ce");
    format!(
        "SELECT sei.body, sei.kind, sei.write_cursor, bm25(search_index_edges), \
         ce.logical_id, ce.source_id, sei.rowid, sei.body IS ce.body, sei.kind IS ce.kind, \
         ce.properties \
         FROM search_index_edges sei \
         CROSS JOIN canonical_edges ce ON ce.write_cursor = sei.write_cursor \
         WHERE search_index_edges MATCH ?1 {existence}{validity}{eligibility} \
         ORDER BY bm25(search_index_edges), sei.write_cursor"
    )
}

pub(crate) fn property_fts_rank_sql(validity: &str, eligibility: &str) -> String {
    format!(
        "SELECT p.write_cursor, bm25(property_search_index), n.kind, n.body, n.logical_id, n.source_id, n.properties
         FROM property_search_index p CROSS JOIN canonical_nodes n ON n.write_cursor = p.write_cursor
         WHERE p.attr_name = ?1 AND property_search_index MATCH ?2
           {validity}{eligibility}
         ORDER BY bm25(property_search_index) ASC, p.write_cursor ASC"
    )
}

/// Rank-stream form of [`property_fts_rank_sql`]: the same predicate, read in
/// FTS5 rank order with no SQL sort. The select list follows the body path's
/// column order so the rows feed `collect_complete_rank_boundary`.
pub(crate) fn property_fts_rank_stream_sql(
    validity: &str,
    eligibility: &str,
    rank_mapping: &str,
) -> String {
    format!(
        "SELECT n.body, n.kind, p.write_cursor, bm25(property_search_index), n.logical_id, n.source_id,
                p.rowid, n.properties
         FROM property_search_index p CROSS JOIN canonical_nodes n ON n.write_cursor = p.write_cursor
         WHERE p.attr_name = ?1 AND property_search_index MATCH ?2
           {validity}{eligibility}
           AND rank MATCH '{rank_mapping}'
         ORDER BY rank"
    )
}

/// Cohort-prefiltered form of [`property_fts_rank_stream_sql`]: the same
/// statement plus `p.write_cursor IN (cohort)` for one attribute pair, bound at
/// `?{name_index}` / `?{value_index}`. The attribute `EXISTS` in `eligibility`
/// already implies the conjunct, so the rows and their order are unchanged;
/// the conjunct only lets SQLite skip ranked rows outside the cohort before the
/// node join. `attributes_table` is `canonical_attributes` outside fault tests.
pub(crate) fn property_fts_cohort_stream_sql(
    validity: &str,
    eligibility: &str,
    rank_mapping: &str,
    attributes_table: &str,
    name_index: usize,
    value_index: usize,
) -> String {
    format!(
        "SELECT n.body, n.kind, p.write_cursor, bm25(property_search_index), n.logical_id, n.source_id,
                p.rowid, n.properties
         FROM property_search_index p CROSS JOIN canonical_nodes n ON n.write_cursor = p.write_cursor
         WHERE p.attr_name = ?1 AND property_search_index MATCH ?2
           {validity}{eligibility}
           AND p.write_cursor IN (SELECT write_cursor FROM {attributes_table}
                                  WHERE attr_name = ?{name_index} AND attr_value = ?{value_index})
           AND rank MATCH '{rank_mapping}'
         ORDER BY rank"
    )
}

pub(crate) fn text_hit_passes_filter_view(
    tx: &Connection,
    id: u64,
    kind: &str,
    filter: Option<&SearchFilter>,
    view: &ReadView,
) -> rusqlite::Result<bool> {
    text_hit_passes_filter_with_inline(
        tx,
        id,
        kind,
        filter,
        view.include_superseded || view.include_inactive,
    )
}

/// Evaluate node filter eligibility inline against historical row JSON
/// (`properties > body`) for BOTH `attributes` and `property_predicates`,
/// bypassing active-only `canonical_attributes` / `canonical_property_values`.
pub(crate) fn text_hit_passes_filter_historical(
    tx: &Connection,
    id: u64,
    kind: &str,
    filter: Option<&SearchFilter>,
) -> rusqlite::Result<bool> {
    text_hit_passes_filter_with_inline(tx, id, kind, filter, true)
}

fn text_hit_passes_filter_with_inline(
    tx: &Connection,
    id: u64,
    kind: &str,
    filter: Option<&SearchFilter>,
    force_inline: bool,
) -> rusqlite::Result<bool> {
    let Some(filter) = filter else { return Ok(true) };
    if !force_inline || (filter.attributes.is_empty() && filter.property_predicates.is_empty()) {
        return text_hit_passes_filter(tx, id, kind, Some(filter));
    }
    let mut base = filter.clone();
    base.attributes.clear();
    base.property_predicates.clear();
    if !text_hit_passes_filter(tx, id, kind, Some(&base))? {
        return Ok(false);
    }
    let row: Option<(String, Option<crate::properties::PropertyMap>)> = tx
        .query_row(
            "SELECT body, properties FROM canonical_nodes WHERE write_cursor=?1",
            [id],
            |r| Ok((r.get(0)?, crate::properties::decode_properties_row_col(r, 1)?)),
        )
        .optional()?;
    let Some((body, props)) = row else { return Ok(false) };
    let registry = load_projection_registry(tx)?;
    for (name, wanted) in &filter.attributes {
        let stored = registry
            .get(&(PropertyEntityClass::Node, name.clone()))
            .ok_or(rusqlite::Error::InvalidQuery)?;
        if crate::projection_registry::extract_scalar_attribute_with_properties(
            tx,
            &body,
            props.as_ref(),
            name,
            stored,
        )?
        .as_ref()
            != Some(wanted)
        {
            return Ok(false);
        }
    }
    for pred in &filter.property_predicates {
        if !eval_inline_node_property_predicate(tx, &body, props.as_ref(), &registry, pred)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn eval_inline_node_property_predicate(
    tx: &Connection,
    body: &str,
    props: Option<&crate::properties::PropertyMap>,
    registry: &std::collections::BTreeMap<(PropertyEntityClass, String), StoredProjection>,
    pred: &PropertyPredicate,
) -> rusqlite::Result<bool> {
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            let stored = registry
                .get(&(PropertyEntityClass::Node, key.clone()))
                .ok_or(rusqlite::Error::InvalidQuery)?;
            let val = extract_typed_node_property(tx, body, props, key, stored)?;
            Ok(eval_property_value(val.as_ref(), *op, value))
        }
        PropertyPredicate::In { key, values } => {
            let stored = registry
                .get(&(PropertyEntityClass::Node, key.clone()))
                .ok_or(rusqlite::Error::InvalidQuery)?;
            let val = extract_typed_node_property(tx, body, props, key, stored)?;
            Ok(values
                .iter()
                .any(|rhs| eval_property_value(val.as_ref(), PropertyComparisonOp::Eq, rhs)))
        }
        PropertyPredicate::And(children) => {
            if children.is_empty() {
                return Ok(false);
            }
            for child in children {
                if !eval_inline_node_property_predicate(tx, body, props, registry, child)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        PropertyPredicate::Or(children) => {
            for child in children {
                if eval_inline_node_property_predicate(tx, body, props, registry, child)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

/// G10 — does a text-branch hit satisfy the filter? The vector branch is
/// pruned in-SQL; the text branch is constrained here against the same metadata:
/// `kind` directly, `source_type` via [`resolve_source_type`], and
/// `created_after`/`status` from `vector_default` by `rowid == write_cursor`. A
/// text-only row absent from the vector partition cannot satisfy a
/// `created_after`/`status` predicate, so it is excluded — filtered semantic
/// search is a vector-metadata capability.
#[allow(dead_code)]
pub(crate) fn text_hit_passes_filter(
    tx: &Connection,
    id: u64,
    kind: &str,
    filter: Option<&SearchFilter>,
) -> rusqlite::Result<bool> {
    let Some(filter) = filter else {
        return Ok(true);
    };
    if filter.is_unfiltered() {
        return Ok(true);
    }
    if let Some(k) = &filter.kind {
        if kind != k {
            return Ok(false);
        }
    }
    if let Some(st) = &filter.source_type {
        match resolve_source_type_on(tx, kind) {
            Ok(resolved) if resolved == st.as_str() => {}
            _ => return Ok(false),
        }
    }
    if filter.created_after.is_some() || filter.status.is_some() {
        let meta: Option<(i64, Option<String>)> = tx
            .query_row(
                "SELECT created_at, status FROM _fathomdb_vector_row_loc WHERE rowid = ?1 LIMIT 1",
                [id as i64],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let Some((created_at, status)) = meta else {
            // No vector-partition row: cannot satisfy a vec-metadata predicate.
            return Ok(false);
        };
        if let Some(bound) = filter.created_after {
            if created_at < bound {
                return Ok(false);
            }
        }
        if let Some(want) = &filter.status {
            if status.as_deref() != Some(want.as_str()) {
                return Ok(false);
            }
        }
    }
    // 0.8.20 Slice 15e fix-1 finding 1 [P2] — enforce the declared-`filterable`
    // attribute-equality predicates on the TEXT/FTS arm too (D3 total dispatch).
    if !hit_attributes_pass_filter(tx, id, filter)? {
        return Ok(false);
    }
    if !hit_property_predicates_pass_filter(tx, id, filter)? {
        return Ok(false);
    }
    Ok(true)
}

struct StoredCpvRow {
    value_type: String,
    text_val: Option<String>,
    num_val: Option<rusqlite::types::Value>,
    bool_val: Option<i64>,
}

fn load_cpv_property_value(
    tx: &Connection,
    id: u64,
    key: &str,
    cache: &mut std::collections::HashMap<String, Option<PropertyValue>>,
) -> rusqlite::Result<Option<PropertyValue>> {
    if let Some(cached) = cache.get(key) {
        return Ok(cached.clone());
    }
    let stored: Option<StoredCpvRow> = tx
        .query_row(
            "SELECT value_type, text_val, num_val, bool_val FROM canonical_property_values \
             WHERE entity_class = 'node' AND write_cursor = ?1 AND attr_name = ?2 LIMIT 1",
            params![id as i64, key],
            |row| {
                Ok(StoredCpvRow {
                    value_type: row.get(0)?,
                    text_val: row.get(1)?,
                    num_val: row.get(2)?,
                    bool_val: row.get(3)?,
                })
            },
        )
        .optional()?;
    let decoded = match stored {
        None => None,
        Some(StoredCpvRow { value_type, text_val, num_val, bool_val }) => match value_type.as_str()
        {
            "string" => text_val.map(PropertyValue::String),
            "integer" => match num_val {
                Some(rusqlite::types::Value::Integer(i)) => Some(PropertyValue::Int(i)),
                _ => None,
            },
            "float" => match num_val {
                Some(rusqlite::types::Value::Real(f)) => {
                    normalize_finite_f64(f).map(PropertyValue::Float)
                }
                Some(rusqlite::types::Value::Integer(i)) => {
                    normalize_finite_f64(i as f64).map(PropertyValue::Float)
                }
                _ => None,
            },
            "boolean" => bool_val.map(|b| PropertyValue::Bool(b != 0)),
            _ => None,
        },
    };
    cache.insert(key.to_string(), decoded.clone());
    Ok(decoded)
}

fn eval_cpv_property_predicate(
    tx: &Connection,
    id: u64,
    pred: &PropertyPredicate,
    cache: &mut std::collections::HashMap<String, Option<PropertyValue>>,
) -> rusqlite::Result<bool> {
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            let decoded = load_cpv_property_value(tx, id, key, cache)?;
            Ok(eval_property_value(decoded.as_ref(), *op, value))
        }
        PropertyPredicate::In { key, values } => {
            let decoded = load_cpv_property_value(tx, id, key, cache)?;
            Ok(values
                .iter()
                .any(|rhs| eval_property_value(decoded.as_ref(), PropertyComparisonOp::Eq, rhs)))
        }
        PropertyPredicate::And(children) => {
            if children.is_empty() {
                return Ok(false);
            }
            for child in children {
                if !eval_cpv_property_predicate(tx, id, child, cache)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        PropertyPredicate::Or(children) => {
            for child in children {
                if eval_cpv_property_predicate(tx, id, child, cache)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

fn hit_property_predicates_pass_filter(
    tx: &Connection,
    id: u64,
    filter: &SearchFilter,
) -> rusqlite::Result<bool> {
    if filter.property_predicates.is_empty() {
        return Ok(true);
    }
    let mut cache = std::collections::HashMap::new();
    for pred in &filter.property_predicates {
        if !eval_cpv_property_predicate(tx, id, pred, &mut cache)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 0.8.20 Slice 15e fix-1 finding 1 [P2] — do a TEXT/FTS hit's `filterable`
/// attributes satisfy `filter.attributes`?
///
/// The vector arm enforces each `(attr_name, value)` pre-KNN as `attr_<hex>=?`
/// against the vec0 metadata column. The FTS/text arm must enforce the SAME
/// equality so a hybrid RRF fusion is coherent (ADR-0.8.11 D3 — every filter term
/// has a defined outcome on EVERY surface; no arm silently ignores it). Without
/// this, a doc returned by the FTS arm that FAILS the attribute filter still
/// surfaces in a hybrid search — a false positive.
///
/// The value is read from the row-owned `canonical_attributes` EAV table (keyed
/// by the hit's `write_cursor` + `attr_name`), which Slice 15d keeps active-only
/// and populates via the SAME `extract_scalar_attribute` that fills the vec0
/// `attr_<hex>` column — so the two arms see IDENTICAL values by construction.
///
/// # fix-3 [P2]: ABSENT vs PRESENT-EMPTY
///
/// A real empty-string value (`{"status":""}`) is DISTINCT from an absent
/// attribute. On this (FTS/text) arm the distinction is ROW EXISTENCE: a present
/// attribute (even value `''`) has a `canonical_attributes` row; an absent one has
/// NONE. So a filter `("status","")` matches present-empty (row exists, RAW value
/// `''`) but NOT absent (no row), and `("status","open")` matches only the
/// `open` row. The vec0 arm reaches the SAME verdict via its `\x01`-marker
/// encoding (see `ATTR_VEC0_PRESENT_MARKER`): present-empty is the bare marker,
/// absent is `''`, so `attr_<hex> = enc("")` matches present-empty but never
/// absent. `canonical_attributes.attr_value` and `property_search_index` stay RAW.
///
/// # 0.8.20 semantics (Finding 1 → HITL ruling (A)): attribute filters are NODE-scoped
///
/// Attribute projection is `PreparedWrite::Node`-gated (see `collect_projection_jobs`
/// / `project_one_attribute`): an EDGE is never projected into
/// `canonical_attributes`, and its `vector_default` row (kind `edge_fact`) carries
/// the `''` sentinel in every `attr_<hex>` column (the async worker reads the body
/// from `canonical_nodes`, which has no row for an edge cursor). Therefore an
/// attribute filter **excludes every edge hit** — on BOTH the edge-FTS arm (this
/// helper, keyed by the edge's write_cursor, reads `''`) and the edge-vector arm
/// (the pre-KNN `attr_<hex>='…'` predicate prunes the `''`-sentinel edge row) —
/// even when the edge body itself names the attribute. This is the intended
/// 0.8.20 behaviour, pinned by `attribute_filter_excludes_edge_hits_on_both_arms`.
///
/// The reserved widening is **(D) endpoint-node filtering** (an edge passes iff its
/// endpoint node(s) satisfy the attribute predicate): **(A) is (D) with an empty
/// endpoint rule.** (B) edges-pass-through and (C) project-edge-attributes are the
/// other reserved options. None are implemented in 0.8.20 — do not add a per-query
/// flag; a widening is a deliberate, separately-governed later slice.
pub(crate) fn hit_attributes_pass_filter(
    tx: &Connection,
    id: u64,
    filter: &SearchFilter,
) -> rusqlite::Result<bool> {
    for (name, want) in &filter.attributes {
        // fix-3 [P2] — distinguish ABSENT from PRESENT-EMPTY by ROW EXISTENCE: a
        // present attribute (including one whose value is a real empty string `''`)
        // has a `canonical_attributes` row; an absent one has NONE. The outer
        // `Option` is row existence; the RAW `attr_value` is compared verbatim.
        // This mirrors the vec0 arm exactly (present-empty matches `("k","")`;
        // absent matches nothing, including `""`), so a fused hybrid search is
        // coherent. `canonical_attributes.attr_value` stays RAW (unencoded).
        let stored: Option<Option<String>> = tx
            .query_row(
                "SELECT attr_value FROM canonical_attributes \
                 WHERE write_cursor = ?1 AND attr_name = ?2 LIMIT 1",
                params![id as i64, name],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        match stored {
            // Present (row exists) and the RAW value equals the filter value.
            Some(Some(v)) if v.as_str() == want.as_str() => {}
            // Absent (no row), present-but-NULL, or present-but-different ⇒ fail.
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// G11 (Slice 15) — does an edge FTS hit satisfy the filter?
///
/// Edge FTS hits always have `source_type = "edge_fact"` (the partition
/// discriminant). Their `row.kind` is the **relation** kind (e.g. `"owns"`,
/// `"works_for"`), not a node kind, so [`text_hit_passes_filter`] MUST NOT be
/// used for edge hits: `resolve_source_type(relation_kind)` returns `Err` for
/// unknown kinds, causing every edge hit to be silently rejected when a
/// `source_type` filter is set — the exact inverse of correct behaviour.
///
/// Edge bodies ARE projected into `vector_default` (rowid = `write_cursor`),
/// so `created_after` / `status` are satisfied by querying `vector_default`
/// exactly as [`text_hit_passes_filter`] does for node hits.
///
/// Rules:
/// - `source_type`: pass iff `None` **or** `== "edge_fact"`.
/// - `kind`: filter on the relation kind (`row.kind`) if specified.
/// - `created_after` / `status`: query `vector_default WHERE rowid = write_cursor`;
///   if absent from the vector partition the hit cannot satisfy a vec-metadata
///   predicate and is excluded.
#[allow(dead_code)]
pub(crate) fn edge_fts_hit_passes_filter(
    tx: &Connection,
    write_cursor: u64,
    row_kind: &str,
    filter: Option<&SearchFilter>,
) -> rusqlite::Result<bool> {
    let Some(filter) = filter else {
        return Ok(true);
    };
    if filter.is_unfiltered() {
        return Ok(true);
    }
    if let Some(ref st) = filter.source_type {
        if st != "edge_fact" {
            return Ok(false); // filter targets a specific non-edge source_type
        }
    }
    if let Some(ref k) = filter.kind {
        if k != row_kind {
            return Ok(false); // kind filter applies to the relation kind
        }
    }
    // Edge bodies are projected into vector_default; check created_after/status
    // there, the same way text_hit_passes_filter does for node hits.
    if filter.created_after.is_some() || filter.status.is_some() {
        let meta: Option<(i64, Option<String>)> = tx
            .query_row(
                "SELECT created_at, status FROM _fathomdb_vector_row_loc WHERE rowid = ?1 LIMIT 1",
                [write_cursor as i64],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let Some((created_at, status)) = meta else {
            // No vector-partition row: cannot satisfy a vec-metadata predicate.
            return Ok(false);
        };
        if let Some(bound) = filter.created_after {
            if created_at < bound {
                return Ok(false);
            }
        }
        if let Some(want) = &filter.status {
            if status.as_deref() != Some(want.as_str()) {
                return Ok(false);
            }
        }
    }
    // 0.8.20 Slice 15e fix-1 finding 1 [P2] — an edge body is projected into
    // vector_default (rowid = write_cursor) with the same `attr_<hex>` pre-KNN
    // columns as a node, and Slice 15d projects an edge's `filterable` attributes
    // into `canonical_attributes` keyed by its write_cursor. Enforce the same
    // attribute equality here so the edge-FTS arm matches the vector arm (D3 total
    // dispatch). An edge that carries no such attribute reads the `''` sentinel and
    // fails a non-empty equality, exactly as on the vector arm.
    if !hit_attributes_pass_filter(tx, write_cursor, filter)? {
        return Ok(false);
    }
    if !filter.property_predicates.is_empty() {
        return Ok(false);
    }
    Ok(true)
}

/// Apply every edge filter except declared projection attributes. This isolates
/// the explanatory count from edge candidates rejected for an independent
/// source-type, relation-kind, or vec-metadata predicate.
#[allow(dead_code)]
fn edge_fts_hit_passes_non_attribute_filter(
    tx: &rusqlite::Transaction<'_>,
    write_cursor: u64,
    row_kind: &str,
    filter: Option<&SearchFilter>,
) -> rusqlite::Result<bool> {
    let Some(filter) = filter else {
        return Ok(true);
    };
    let mut non_attribute_filter = filter.clone();
    non_attribute_filter.attributes.clear();
    non_attribute_filter.property_predicates.clear();
    edge_fts_hit_passes_filter(tx, write_cursor, row_kind, Some(&non_attribute_filter))
}

#[cfg(test)]
mod slice85_boundary_tests {
    use super::{validate_filter_attributes_on_snapshot, SearchFilter, SnapshotFilterError};

    #[test]
    fn snapshot_filter_error_is_narrow_and_preserves_its_payload() {
        crate::configure_runtime_for_open().unwrap();
        let storage = SnapshotFilterError::from(rusqlite::Error::InvalidQuery);
        assert!(matches!(storage, SnapshotFilterError::Sqlite(rusqlite::Error::InvalidQuery)));

        // A connection without the registry table declares no projection, so
        // the validator itself must raise the narrow InvalidFilter with its reason.
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory connection");
        let filter = SearchFilter {
            attributes: vec![("slice85_undeclared".to_string(), "x".to_string())],
            ..SearchFilter::default()
        };
        match validate_filter_attributes_on_snapshot(&conn, &filter) {
            Err(SnapshotFilterError::InvalidFilter(reason)) => assert_eq!(
                reason,
                "filter attribute \"slice85_undeclared\" is not a declared `filterable` \
                 projection; declare it via configure_projections before filtering on it"
            ),
            Err(SnapshotFilterError::Sqlite(error)) => {
                panic!("expected InvalidFilter, got {error}")
            }
            Ok(()) => panic!("an undeclared attribute must be rejected"),
        }
        assert!(validate_filter_attributes_on_snapshot(&conn, &SearchFilter::default()).is_ok());
    }
}

#[cfg(test)]
#[test]
fn slice70_relaxed_node_windows_still_filter_expired_edges() {
    use crate::packed_vector::{PackedSearchFilter, PackedVecItem, PackedVectorStore};
    let conn = crate::vector_storage::slice70_mapping_fixture(false);
    PackedVectorStore::update_eligibility_for_rowid_on_conn(&conn, 101, 0, i64::MAX, i64::MAX)
        .unwrap();
    let vector = vec![1.0f32; 8];
    let edge_items: Vec<PackedVecItem<'_>> = (1000..1201i64)
        .map(|id| PackedVecItem {
            rowid: id,
            vector: &vector,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: 0,
            created_at: 0,
            status: "",
            attrs: &[],
        })
        .collect();
    PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &conn,
        "",
        "edge_fact",
        "edge_fact",
        &edge_items,
    )
    .unwrap();
    let default_scopes = [""];
    let filter = PackedSearchFilter {
        scopes: Some(&default_scopes),
        kind: None,
        source_type: None,
        created_after: None,
        status: None,
        include_superseded: false,
        include_inactive: false,
        include_out_of_window: true,
        edge_now: 1,
        attr_predicates: &[],
    };
    let hits =
        PackedVectorStore::search_filtered_with_explain(&conn, &filter, &vector, 200, 192, false)
            .unwrap();
    let mut ids: Vec<i64> = hits.into_iter().map(|h| h.rowid).collect();
    ids.sort_unstable();
    assert_eq!(ids, [101, 102]);
}

#[cfg(test)]
#[test]
fn slice70_native_view_matrix_and_endpoint_bounds() {
    use crate::packed_vector::{PackedSearchFilter, PackedVectorStore};
    let conn = crate::vector_storage::slice70_mapping_fixture(false);
    let vector = vec![1.0f32; 8];
    let default_scopes = [""];
    for code in 0..4u8 {
        for id in [101i64, 102] {
            PackedVectorStore::update_eligibility_for_rowid_on_conn(
                &conn,
                id,
                code,
                i64::MIN,
                i64::MAX,
            )
            .unwrap();
        }
        for superseded in [false, true] {
            for inactive in [false, true] {
                let filter = PackedSearchFilter {
                    scopes: Some(&default_scopes),
                    kind: Some("doc"),
                    source_type: Some("article"),
                    created_after: Some(0),
                    status: Some(""),
                    include_superseded: superseded,
                    include_inactive: inactive,
                    include_out_of_window: superseded ^ inactive,
                    edge_now: 1,
                    attr_predicates: &[],
                };
                let hits = PackedVectorStore::search_filtered_with_explain(
                    &conn, &filter, &vector, 200, 192, false,
                )
                .unwrap();
                let expected = (superseded || code & 2 == 0) && (inactive || code & 1 == 0);
                assert_eq!(
                    hits.len(),
                    if expected { 2 } else { 0 },
                    "code={code} superseded={superseded} inactive={inactive}"
                );
            }
        }
    }
    for (from, until) in
        [(None, None), (None, Some(i64::MIN)), (None, Some(i64::MAX)), (Some(i64::MAX), None)]
    {
        let (lower, upper) = crate::vector_storage::vector_validity_bounds(from, until);
        for id in [101i64, 102] {
            PackedVectorStore::update_eligibility_for_rowid_on_conn(&conn, id, 0, lower, upper)
                .unwrap();
        }
        for now in [i64::MIN, -1, 0, i64::MAX] {
            let filter = PackedSearchFilter {
                scopes: Some(&default_scopes),
                kind: None,
                source_type: None,
                created_after: None,
                status: None,
                include_superseded: false,
                include_inactive: false,
                include_out_of_window: false,
                edge_now: now,
                attr_predicates: &[],
            };
            let hits = PackedVectorStore::search_filtered_with_explain(
                &conn, &filter, &vector, 200, 192, false,
            )
            .unwrap();
            let expected = from.is_none_or(|v| v <= now) && until.is_none_or(|v| v > now);
            assert_eq!(hits.len(), if expected { 2 } else { 0 }, "{from:?} {until:?} at{now}");
        }
    }
}

#[cfg(test)]
#[test]
fn wp40d_vector_phase1_plan_path_a_fast_vs_preselection() {
    let scope = crate::scope::ScopePredicate::unscoped();
    let default_view = ReadView::default();

    // 1. Fast path scans `_fathomdb_vector_chunks` with zero `vector_default` / `vec0`.
    let (sql_fast, _) =
        build_vector_phase1_plan(None, None, 10, &default_view, 0, &scope, false, false).unwrap();
    assert!(sql_fast.contains("FROM _fathomdb_vector_chunks"));
    assert!(!sql_fast.contains("vector_default"));
    assert!(!sql_fast.contains("vec_distance_cosine"));

    // 2. Pushable Eq string/bool predicates (even >8) stay on the Path A fast path.
    let many_attrs_filter = SearchFilter {
        attributes: (0..12).map(|i| (format!("attr_{i}"), format!("v{i}"))).collect(),
        ..SearchFilter::default()
    };
    assert!(!filter_needs_preselection(None, Some(&many_attrs_filter), &default_view).unwrap());

    // 3. Preselection path (Ne predicate) uses `canonical_property_values` with zero `vector_default`.
    let preselect_filter = SearchFilter {
        property_predicates: vec![crate::properties::PropertyPredicate::Compare {
            key: "score".into(),
            op: crate::properties::PropertyComparisonOp::Ne,
            value: crate::properties::PropertyValue::Int(0),
        }],
        ..SearchFilter::default()
    };
    assert!(filter_needs_preselection(None, Some(&preselect_filter), &default_view).unwrap());
    let (pre_sql, _) = build_vector_phase1_plan(
        None,
        Some(&preselect_filter),
        10,
        &default_view,
        0,
        &scope,
        false,
        false,
    )
    .unwrap();
    assert!(pre_sql.contains("FROM canonical_property_values"));
    assert!(!pre_sql.contains("vector_default"));
}

#[cfg(test)]
#[test]
fn path_a_phase1_scope_elision_is_strictly_gated_on_unscoped_policy() {
    let unscoped = crate::scope::ScopePredicate::unscoped();
    let scoped = crate::scope::ScopePredicate::single_for_query("team-a");
    let default_view = ReadView::default();

    // Unscoped + elide=true omits `AND scope =` and drops the scope bind param.
    let (unscoped_elided_sql, unscoped_elided_params) =
        build_vector_phase1_plan(None, None, 10, &default_view, 42, &unscoped, false, true)
            .unwrap();
    assert!(
        !unscoped_elided_sql.contains("AND scope"),
        "elided unscoped SQL must omit scope filter: {unscoped_elided_sql}"
    );
    assert_eq!(unscoped_elided_params, vec![rusqlite::types::Value::Integer(42)]);

    // Unscoped + elide=false retains `AND scope = ?1` and binds `""`.
    let (unscoped_kept_sql, unscoped_kept_params) =
        build_vector_phase1_plan(None, None, 10, &default_view, 42, &unscoped, false, false)
            .unwrap();
    assert!(
        unscoped_kept_sql.contains("AND scope = ?1"),
        "non-elided unscoped SQL must keep scope filter: {unscoped_kept_sql}"
    );
    assert_eq!(
        unscoped_kept_params,
        vec![rusqlite::types::Value::Text(String::new()), rusqlite::types::Value::Integer(42)]
    );

    // Scoped + elide=true MUST STILL fail closed and keep `AND scope = ?1`!
    let (scoped_sql, scoped_params) =
        build_vector_phase1_plan(None, None, 10, &default_view, 42, &scoped, false, true).unwrap();
    assert!(
        scoped_sql.contains("AND scope = ?1"),
        "scoped policy must NEVER elide scope filter even when elide=true: {scoped_sql}"
    );
    assert_eq!(
        scoped_params,
        vec![
            rusqlite::types::Value::Text("team-a".to_string()),
            rusqlite::types::Value::Integer(42),
        ]
    );
}

#[cfg(test)]
#[test]
fn fvp_path_a_pushes_string_and_bool_ne_natively_and_keeps_relaxed_preselected() {
    let default_view = ReadView::default();
    let relaxed_sup = ReadView { include_superseded: true, ..ReadView::default() };
    let relaxed_inact = ReadView { include_inactive: true, ..ReadView::default() };

    let str_ne = SearchFilter {
        property_predicates: vec![PropertyPredicate::Compare {
            key: "state".into(),
            op: PropertyComparisonOp::Ne,
            value: PropertyValue::String("transient".into()),
        }],
        ..SearchFilter::default()
    };
    let bool_ne = SearchFilter {
        property_predicates: vec![PropertyPredicate::Compare {
            key: "archived".into(),
            op: PropertyComparisonOp::Ne,
            value: PropertyValue::Bool(true),
        }],
        ..SearchFilter::default()
    };
    let combo_pushable = SearchFilter {
        attributes: vec![("tag".into(), "work".into())],
        property_predicates: vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("transient".into()),
            },
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("archived".into()),
            },
            PropertyPredicate::Compare {
                key: "archived".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::Bool(true),
            },
        ],
        ..SearchFilter::default()
    };

    assert!(!filter_needs_preselection(None, Some(&str_ne), &default_view).unwrap());
    assert!(!filter_needs_preselection(None, Some(&bool_ne), &default_view).unwrap());
    assert!(!filter_needs_preselection(None, Some(&combo_pushable), &default_view).unwrap());

    // Relaxed views MUST still route through preselection (inline JSON evaluation).
    assert!(filter_needs_preselection(None, Some(&str_ne), &relaxed_sup).unwrap());
    assert!(filter_needs_preselection(None, Some(&bool_ne), &relaxed_inact).unwrap());

    // Numeric Eq/Ne/range and String range MUST still route through preselection.
    for pred in [
        PropertyPredicate::Compare {
            key: "score".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::Int(42),
        },
        PropertyPredicate::Compare {
            key: "score".into(),
            op: PropertyComparisonOp::Ne,
            value: PropertyValue::Int(0),
        },
        PropertyPredicate::Compare {
            key: "ts".into(),
            op: PropertyComparisonOp::Gte,
            value: PropertyValue::Int(100),
        },
        PropertyPredicate::Compare {
            key: "iso".into(),
            op: PropertyComparisonOp::Gt,
            value: PropertyValue::String("2026-01-01".into()),
        },
    ] {
        let f = SearchFilter { property_predicates: vec![pred], ..SearchFilter::default() };
        assert!(filter_needs_preselection(None, Some(&f), &default_view).unwrap());
    }
}

#[cfg(test)]
#[test]
fn fvp_preselection_merges_same_key_range_pushes_metadata_and_merges_lexical_cpv() {
    let scope = crate::scope::ScopePredicate::unscoped();
    let default_view = ReadView::default();

    // 1. Same-key bounded range (mixed Int + Float) must merge onto ONE `cpv_v0` alias (no `cpv_v1`),
    //    and `kind` / `source_type` / `created_after` / `status` must be pushed into preselection SQL.
    let range_filter = SearchFilter {
        kind: Some("note".into()),
        source_type: Some("note".into()),
        created_after: Some(1_000),
        status: Some("ready".into()),
        property_predicates: vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("transient".into()),
            },
            PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Gte,
                value: PropertyValue::Int(100),
            },
            PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Lte,
                value: PropertyValue::Float(200.5),
            },
        ],
        ..SearchFilter::default()
    };
    let (sql, _) = build_vector_preselection_sql(None, &range_filter, &default_view, &scope)
        .expect("preselection sql");
    assert!(sql.contains("cpv_v0"), "expected cpv_v0: {sql}");
    assert!(sql.contains("cpv_v1"), "expected cpv_v1 for second distinct key: {sql}");
    assert!(
        !sql.contains("cpv_v2"),
        "same-key bounds (ts >= 100, ts <= 200.5) must merge onto one cpv alias (no cpv_v2): {sql}"
    );
    assert!(sql.contains("AND cn.kind = ?"), "preselection must push filter.kind: {sql}");
    assert!(
        sql.contains("CROSS JOIN canonical_nodes cn ON cn.write_cursor = cpv_v0.write_cursor"),
        "CROSS JOIN canonical_nodes must follow the CPV join chain: {sql}"
    );
    assert!(
        sql.contains("INNER JOIN canonical_property_values cpv_v1 ON cpv_v1.write_cursor = cpv_v0.write_cursor"),
        "secondary CPV alias must INNER JOIN cpv_v0 before CROSS JOIN canonical_nodes: {sql}"
    );
    assert!(sql.contains("vm.created_at >="), "preselection must push created_after: {sql}");
    assert!(sql.contains("vm.status ="), "preselection must push status: {sql}");

    // 2. Relaxed view (`include_superseded = true, include_inactive = false`) must still push
    //    `cn.state = 'active'` and `cn.kind = ?` even when `conn` is `None`.
    let relaxed_sup = ReadView { include_superseded: true, ..ReadView::default() };
    let (relaxed_sql, _) =
        build_vector_preselection_sql(None, &range_filter, &relaxed_sup, &scope).unwrap();
    assert!(
        relaxed_sql.contains("AND cn.state = 'active'")
            && !relaxed_sql.contains("cn.superseded_at IS NULL"),
        "relaxed include_superseded must push view.existence_sql: {relaxed_sql}"
    );
    assert!(
        relaxed_sql.contains("AND cn.kind = ?"),
        "relaxed preselection must push filter.kind: {relaxed_sql}"
    );

    // 3. Lexical arm (`append_node_eligibility_sql`) must merge same-key bounds into ONE EXISTS.
    let mut lex_params = Vec::new();
    let lex_sql = append_node_eligibility_sql(Some(&range_filter), "cn", &mut lex_params);
    assert!(lex_sql.contains("cpv_p0"), "expected cpv_p0: {lex_sql}");
    assert!(lex_sql.contains("cpv_p1"), "expected cpv_p1 for second key: {lex_sql}");
    assert!(
        !lex_sql.contains("cpv_p2"),
        "lexical arm must merge same-key bounds into one EXISTS (no cpv_p2): {lex_sql}"
    );
    assert!(
        lex_sql.contains("write_cursor = +cn.write_cursor"),
        "lexical arm must preserve unary +cn.write_cursor guard: {lex_sql}"
    );
}

#[cfg(test)]
#[test]
fn s58_ext_p2_01_numeric_and_bool_attr_values_route_to_preselection() {
    let default_view = ReadView::default();

    for (key, val) in
        [("n", "1"), ("neg", "-42"), ("x", "1.5"), ("flag", "true"), ("flag", "false")]
    {
        let mut attrs: Vec<(String, String)> =
            (0..9).map(|i| (format!("extra_{i}"), format!("v{i}"))).collect();
        attrs.push((key.to_string(), val.to_string()));
        let filter = SearchFilter { attributes: attrs, ..SearchFilter::default() };
        assert!(
            filter_needs_preselection(None, Some(&filter), &default_view).unwrap(),
            "EXT-P2-01: canonical-text attr {key}={val:?} must route through preselection"
        );
    }

    let pure_strings = SearchFilter {
        attributes: (0..12)
            .map(|i| (format!("attr_{i}"), format!("v{i}")))
            .chain([
                ("nan_str".to_string(), "NaN".to_string()),
                ("inf_str".to_string(), "inf".to_string()),
            ])
            .collect(),
        ..SearchFilter::default()
    };
    assert!(
        !filter_needs_preselection(None, Some(&pure_strings), &default_view).unwrap(),
        "EXT-P2-01: pure non-numeric/non-boolean strings must remain on packed fast path"
    );
}
