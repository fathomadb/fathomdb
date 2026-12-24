//! `sdk.driver.v2` parsing, validation, outside-timer setup, and 20-op execution.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use fathomdb_sdk::{
    admin, graph, read, ActuationBatchV1, ActuationOperationV1, ActuationOutcomeV1,
    ArtifactRevisionId, CanonicalHash, Engine, EvidenceResolveManyItemV1,
    EvidenceResolveManyRequestV1, EvidenceResolveRequestV1, EvidenceSearchRequestV1,
    FrozenReadContextV1, FrozenSearchOptions, GraphEvidenceResolveRequestV1, GraphExpandRequestV1,
    GraphReadContextV1, GraphSeedV1, IdSpace, InitialState, LatestStateActuationV1,
    LifecycleActuationV1, LifecycleState, NeighborsOptions, OpenOptions, PreparedWrite,
    ProjectedTextSearchOptions, PropertyComparisonOp, PropertyMap, PropertyPredicate,
    PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1, ReadView,
    RuntimeSqliteMode, ScopePolicy, SearchExpandOptions, SearchFilter, SearchOptions,
    SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId, SourceVersionId,
    TextSearchOptions, TraversalDirection, WriteOptions, WriteProvenanceV1,
    EVIDENCE_RESOLVE_MANY_MAX,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    binary_sha256, branch_name, identity, peak_rss_bytes, valid_query_id, DriverError, SCHEMA_V2,
};

pub const OPERATIONS_V2: [&str; 20] = [
    "engine.search_text_only",
    "engine.search_projected_text",
    "engine.search",
    "read.get",
    "graph.neighbors",
    "engine.open",
    "engine.write",
    "engine.write_with_options",
    "engine.actuate",
    "engine.erase_source",
    "engine.purge",
    "engine.freeze_read_context",
    "graph.expand",
    "graph.search_expand",
    "engine.search_frozen",
    "engine.search_expand_frozen",
    "engine.search_with_evidence",
    "engine.resolve_evidence",
    "engine.resolve_evidence_many",
    "engine.resolve_graph_evidence",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRequestV2 {
    pub schema_version: String,
    pub mode: String,
    pub sdk: String,
    pub operation_id: String,
    pub operation_version: u32,
    pub database_path: String,
    pub queries: Vec<QueryV2>,
    pub arguments: Value,
    pub warmup_per_query: u32,
    pub timeout_ms: u64,
    pub expected_native_sha256: String,
    #[serde(default)]
    pub normalizer: Option<String>,
    #[serde(default)]
    pub scope_policy: Option<Value>,
    #[serde(default)]
    pub query_database_paths: Option<HashMap<String, String>>,
    #[serde(default)]
    pub warmup_database_paths: Option<HashMap<String, Vec<String>>>,
    #[serde(default)]
    pub per_query_open: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryV2 {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub seed_id: Option<String>,
    #[serde(default)]
    pub op_payload: Option<Value>,
}

pub fn parse_neutral_u64(value: &Value, field: &str) -> Result<u64, String> {
    if let Some(n) = value.as_u64() {
        return Ok(n);
    }
    if let Some(s) = value.as_str() {
        if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
            return s.parse::<u64>().map_err(|_| format!("{field} out of u64 range"));
        }
    }
    Err(format!("{field} must be a u64 integer or canonical decimal string"))
}

fn parse_neutral_i64(value: &Value, field: &str) -> Result<i64, String> {
    if let Some(n) = value.as_i64() {
        return Ok(n);
    }
    if let Some(s) = value.as_str() {
        let digits = s.strip_prefix('-').unwrap_or(s);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return s.parse::<i64>().map_err(|_| format!("{field} out of i64 range"));
        }
    }
    Err(format!("{field} must be an i64 integer or decimal string"))
}

fn parse_scope_policy(value: Option<&Value>) -> Result<ScopePolicy, String> {
    let Some(val) = value else {
        return Ok(ScopePolicy::Unscoped);
    };
    if let Some(s) = val.as_str() {
        if s == "unscoped" {
            return Ok(ScopePolicy::Unscoped);
        }
        return Err("scope_policy must be 'unscoped' or {'scoped': '<scope>'}".into());
    }
    if let Some(obj) = val.as_object() {
        if obj.len() == 1 {
            if let Some(scope) = obj.get("scoped").and_then(Value::as_str) {
                if !scope.is_empty() {
                    return Ok(ScopePolicy::single(scope));
                }
            }
        }
    }
    Err("scope_policy must be 'unscoped' or {'scoped': '<scope>'}".into())
}

fn parse_view(args: &serde_json::Map<String, Value>) -> Result<ReadView, String> {
    let view_obj =
        args.get("view").and_then(Value::as_object).ok_or("arguments.view must be an object")?;
    if view_obj.len() != 1 || !view_obj.contains_key("valid_as_of") {
        return Err("arguments.view must contain only valid_as_of".into());
    }
    let valid_as_of = parse_neutral_i64(&view_obj["valid_as_of"], "arguments.view.valid_as_of")?;
    if valid_as_of < 0 {
        return Err("arguments.view.valid_as_of must be non-negative".into());
    }
    Ok(ReadView { valid_as_of: Some(valid_as_of), ..ReadView::default() })
}

fn parse_direction(value: Option<&Value>) -> Result<TraversalDirection, String> {
    match value.and_then(Value::as_str) {
        None | Some("both") => Ok(TraversalDirection::Both),
        Some("outgoing") => Ok(TraversalDirection::Outgoing),
        Some("incoming") => Ok(TraversalDirection::Incoming),
        Some(_) => Err("arguments.direction must be outgoing, incoming, or both".into()),
    }
}

fn parse_string_list(value: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    let Some(val) = value else {
        return Ok(Vec::new());
    };
    let arr = val.as_array().ok_or_else(|| format!("{field} must be an array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| format!("{field} entries must be strings"))?;
        if s.is_empty() {
            return Err(format!("{field} entries must be non-empty"));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

fn parse_property_value(val: &Value, field: &str) -> Result<PropertyValue, String> {
    if let Some(s) = val.as_str() {
        Ok(PropertyValue::String(s.to_string()))
    } else if let Some(b) = val.as_bool() {
        Ok(PropertyValue::Bool(b))
    } else if let Some(i) = val.as_i64() {
        Ok(PropertyValue::Int(i))
    } else if let Some(f) = val.as_f64() {
        Ok(PropertyValue::Float(f))
    } else {
        Err(format!("{field} must be a scalar property value"))
    }
}

fn parse_property_map(val: Option<&Value>, field: &str) -> Result<Option<PropertyMap>, String> {
    let Some(val) = val else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let obj = val.as_object().ok_or_else(|| format!("{field} must be an object"))?;
    let mut map = BTreeMap::new();
    for (k, v) in obj {
        map.insert(k.clone(), parse_property_value(v, &format!("{field}.{k}"))?);
    }
    Ok(Some(map))
}

fn parse_property_predicates(
    val: Option<&Value>,
    field: &str,
) -> Result<Vec<PropertyPredicate>, String> {
    let Some(val) = val else {
        return Ok(Vec::new());
    };
    let arr = val.as_array().ok_or_else(|| format!("{field} must be an array"))?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| format!("{field}[{i}] must be an object"))?;
        let key = obj
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{field}[{i}].key must be a string"))?
            .to_string();
        let op_str = obj
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{field}[{i}].op must be a string"))?;
        let op = match op_str {
            "eq" => PropertyComparisonOp::Eq,
            "ne" => PropertyComparisonOp::Ne,
            "lt" => PropertyComparisonOp::Lt,
            "lte" => PropertyComparisonOp::Lte,
            "gt" => PropertyComparisonOp::Gt,
            "gte" => PropertyComparisonOp::Gte,
            _ => return Err(format!("{field}[{i}].op unsupported")),
        };
        let v = obj.get("value").ok_or_else(|| format!("{field}[{i}].value missing"))?;
        let prop_val = parse_property_value(v, &format!("{field}[{i}].value"))?;
        out.push(PropertyPredicate::Compare { key, op, value: prop_val });
    }
    Ok(out)
}

fn validate_arguments(op: &str, args: &Value) -> Result<(), String> {
    let obj = args.as_object().ok_or("arguments must be an object")?;
    let _ = parse_view(obj)?;

    let (required, optional): (&[&str], &[&str]) = match op {
        "engine.search_text_only" => (&["limit", "view"], &[]),
        "engine.search_projected_text" => (&["limit", "view", "name", "filter"], &[]),
        "engine.search" | "engine.search_frozen" | "engine.search_with_evidence" => {
            (&["limit", "view"], &["use_default_embedder"])
        }
        "read.get"
        | "engine.write"
        | "engine.write_with_options"
        | "engine.actuate"
        | "engine.erase_source"
        | "engine.purge"
        | "engine.freeze_read_context"
        | "engine.resolve_evidence"
        | "engine.resolve_evidence_many" => (&["view"], &[]),
        "engine.open" => (&["view"], &["use_default_embedder"]),
        "graph.neighbors" => (&["depth", "view"], &[]),
        "graph.expand" | "engine.resolve_graph_evidence" => (
            &["depth", "view"],
            &[
                "direction",
                "edge_kinds",
                "target_kinds",
                "limit",
                "include_evidence",
                "edge_predicates",
                "target_predicates",
            ],
        ),
        "graph.search_expand" | "engine.search_expand_frozen" => {
            (&["limit", "depth", "view"], &["use_default_embedder"])
        }
        _ => return Err("unsupported SDK operation".into()),
    };

    for &req in required {
        if !obj.contains_key(req) {
            return Err("invalid operation arguments".into());
        }
    }
    for key in obj.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err("invalid operation arguments".into());
        }
    }

    if let Some(limit_val) = obj.get("limit") {
        let limit = parse_neutral_u64(limit_val, "arguments.limit")?;
        if !(1..=100).contains(&limit) {
            return Err("arguments.limit out of range".into());
        }
    }
    if let Some(depth_val) = obj.get("depth") {
        let depth = parse_neutral_u64(depth_val, "arguments.depth")?;
        let min_depth = if op == "graph.neighbors" { 1 } else { 0 };
        if !(min_depth..=3).contains(&depth) {
            return Err("arguments.depth out of range".into());
        }
    }
    if op == "engine.search_projected_text" {
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or("arguments.name must be a non-empty string")?;
        if name.is_empty() {
            return Err("arguments.name must be non-empty".into());
        }
        let filter = obj.get("filter").ok_or("arguments.filter missing")?;
        if !filter.is_null() {
            let f_obj = filter.as_object().ok_or("arguments.filter must be object or null")?;
            let attrs = f_obj
                .get("attributes")
                .and_then(Value::as_array)
                .ok_or("arguments.filter.attributes must be array")?;
            for item in attrs {
                let pair = item.as_array().ok_or("filter attribute must be [key, val]")?;
                if pair.len() != 2 || pair[0].as_str().is_none() || pair[1].as_str().is_none() {
                    return Err("filter attribute must be [string, string]".into());
                }
            }
        }
    }
    if let Some(ude) = obj.get("use_default_embedder") {
        if ude.as_bool().is_none() {
            return Err("arguments.use_default_embedder must be boolean".into());
        }
    }
    if let Some(ie) = obj.get("include_evidence") {
        if ie.as_bool().is_none() {
            return Err("arguments.include_evidence must be boolean".into());
        }
    }
    let _ = parse_direction(obj.get("direction"))?;
    let _ = parse_string_list(obj.get("edge_kinds"), "arguments.edge_kinds")?;
    let _ = parse_string_list(obj.get("target_kinds"), "arguments.target_kinds")?;
    let _ = parse_property_predicates(obj.get("edge_predicates"), "arguments.edge_predicates")?;
    let _ = parse_property_predicates(obj.get("target_predicates"), "arguments.target_predicates")?;
    Ok(())
}

pub fn parse_run_request_v2(value: Value) -> Result<RunRequestV2, String> {
    let request: RunRequestV2 =
        serde_json::from_value(value).map_err(|_| "invalid repetition request")?;
    if request.schema_version != SCHEMA_V2 || request.mode != "run-repetition" {
        return Err("unsupported protocol version".into());
    }
    if request.sdk != "rust"
        || !OPERATIONS_V2.contains(&request.operation_id.as_str())
        || request.operation_version != 1
    {
        return Err("unsupported SDK operation".into());
    }
    validate_arguments(&request.operation_id, &request.arguments)?;
    let _ = parse_scope_policy(request.scope_policy.as_ref())?;

    if request.database_path.is_empty() || !Path::new(&request.database_path).is_absolute() {
        return Err("database_path must be absolute".into());
    }
    if request.queries.is_empty()
        || request.queries.iter().any(|q| !valid_query_id(&q.id) || q.text.is_empty())
    {
        return Err("queries require valid IDs and nonempty text".into());
    }
    let mut seen = HashSet::new();
    if request.queries.iter().any(|q| !seen.insert(&q.id)) {
        return Err("query IDs must be unique".into());
    }
    if request.timeout_ms == 0 || request.warmup_per_query > 1000 {
        return Err("invalid timeout or warmup count".into());
    }
    if !matches!(request.normalizer.as_deref(), None | Some("ordered_ids" | "ordered_hits")) {
        return Err("unsupported normalizer".into());
    }
    if request.expected_native_sha256.len() != 64
        || !request.expected_native_sha256.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err("expected_native_sha256 must be a SHA-256 hex digest".into());
    }
    if let Some(ref q_paths) = request.query_database_paths {
        for q in &request.queries {
            let p = q_paths
                .get(&q.id)
                .ok_or_else(|| format!("missing query_database_paths entry for {}", q.id))?;
            if p.is_empty() || !Path::new(p).is_absolute() {
                return Err("query_database_paths entries must be absolute".into());
            }
        }
    }
    if let Some(ref w_paths) = request.warmup_database_paths {
        for (qid, list) in w_paths {
            for p in list {
                if p.is_empty() || !Path::new(p).is_absolute() {
                    return Err("warmup_database_paths entries must be absolute".into());
                }
            }
            if request.warmup_per_query > 0
                && request.queries.iter().any(|q| &q.id == qid)
                && list.len() < request.warmup_per_query as usize
            {
                return Err(format!("insufficient warmup_database_paths for {qid}"));
            }
        }
    }
    Ok(request)
}

fn blocked_v2(
    error: DriverError,
    native_sha256: Option<&str>,
    request: Option<&RunRequestV2>,
) -> Value {
    json!({
        "schema_version": SCHEMA_V2,
        "status": "blocked",
        "sdk": "rust",
        "operation_id": request.map(|r| r.operation_id.as_str()),
        "operation_version": request.map(|r| r.operation_version),
        "identity": identity(native_sha256),
        "effective_options": Value::Null,
        "samples": [],
        "error": error.json(),
        "closed": false
    })
}

fn parse_provenance(
    prov: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<WriteProvenanceV1, String> {
    let role = prov.get("role").and_then(Value::as_str).unwrap_or("canonical");
    let art_id = prov
        .get("artifact_revision_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{field}.artifact_revision_id missing"))?;
    let src_ver = prov
        .get("source_version_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{field}.source_version_id missing"))?;
    let artifact_revision_id =
        ArtifactRevisionId::new(art_id).map_err(|e| format!("{field}: {e:?}"))?;
    let source_version_id = SourceVersionId::new(src_ver).map_err(|e| format!("{field}: {e:?}"))?;
    if role == "derived" {
        let src_rev = prov
            .get("source_revision_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{field}.source_revision_id missing"))?;
        let source_revision_id =
            SourceRevisionId::new(src_rev).map_err(|e| format!("{field}: {e:?}"))?;
        let hash_val = prov
            .get("canonical_source_hash")
            .ok_or_else(|| format!("{field}.canonical_source_hash missing"))?;
        let hash_hex = if let Some(s) = hash_val.as_str() {
            s
        } else if let Some(hobj) = hash_val.as_object() {
            if let Some(alg) = hobj.get("algorithm").and_then(Value::as_str) {
                if alg != "sha256" {
                    return Err(format!("{field}.canonical_source_hash.algorithm must be sha256"));
                }
            }
            hobj.get("digest_hex")
                .or_else(|| hobj.get("digestHex"))
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{field}.canonical_source_hash.digest_hex missing"))?
        } else {
            return Err(format!("{field}.canonical_source_hash invalid"));
        };
        let canonical_source_hash =
            CanonicalHash::sha256(hash_hex).map_err(|e| format!("{field}: {e:?}"))?;
        let locator = match prov.get("source_locator").or_else(|| prov.get("locator")) {
            Some(loc) if loc.is_object() => {
                let obj = loc.as_object().unwrap();
                let kind = obj.get("kind").or_else(|| obj.get("type")).and_then(Value::as_str);
                match kind {
                    Some("utf8_bytes") => {
                        let s = obj
                            .get("start_inclusive")
                            .or_else(|| obj.get("startInclusive"))
                            .ok_or("locator.start_inclusive missing")?;
                        let e = obj
                            .get("end_exclusive")
                            .or_else(|| obj.get("endExclusive"))
                            .ok_or("locator.end_exclusive missing")?;
                        let start = parse_neutral_u64(s, "locator.start_inclusive")?;
                        let end = parse_neutral_u64(e, "locator.end_exclusive")?;
                        SourceLocator::utf8_bytes(start, end)
                    }
                    None if obj.contains_key("start_inclusive")
                        || obj.contains_key("startInclusive") =>
                    {
                        let s = obj
                            .get("start_inclusive")
                            .or_else(|| obj.get("startInclusive"))
                            .ok_or("locator.start_inclusive missing")?;
                        let e = obj
                            .get("end_exclusive")
                            .or_else(|| obj.get("endExclusive"))
                            .ok_or("locator.end_exclusive missing")?;
                        let start = parse_neutral_u64(s, "locator.start_inclusive")?;
                        let end = parse_neutral_u64(e, "locator.end_exclusive")?;
                        SourceLocator::utf8_bytes(start, end)
                    }
                    Some("whole_body") | None => SourceLocator::whole_body(),
                    Some(other) => return Err(format!("{field}.locator kind invalid: {other}")),
                }
            }
            _ => SourceLocator::whole_body(),
        };
        Ok(WriteProvenanceV1::derived(
            artifact_revision_id,
            source_version_id,
            source_revision_id,
            locator,
            canonical_source_hash,
        ))
    } else {
        Ok(WriteProvenanceV1::canonical(artifact_revision_id, source_version_id))
    }
}

fn parse_prepared_writes(query: &QueryV2) -> Result<Vec<PreparedWrite>, String> {
    let payload = query
        .op_payload
        .as_ref()
        .and_then(Value::as_object)
        .ok_or("op_payload object required for write")?;
    let arr = payload
        .get("writes")
        .and_then(Value::as_array)
        .ok_or("op_payload.writes must be an array")?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let item_obj = item.as_object().ok_or_else(|| format!("writes[{i}] must be an object"))?;
        let (is_edge, obj, prov_val) =
            if let Some(edge_obj) = item_obj.get("edge").and_then(Value::as_object) {
                (true, edge_obj, item_obj.get("provenance").or_else(|| edge_obj.get("provenance")))
            } else if let Some(node_obj) = item_obj.get("node").and_then(Value::as_object) {
                (false, node_obj, item_obj.get("provenance").or_else(|| node_obj.get("provenance")))
            } else {
                (
                    item_obj.contains_key("from") && item_obj.contains_key("to"),
                    item_obj,
                    item_obj.get("provenance"),
                )
            };

        let source_id_str = obj
            .get("source_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("writes[{i}].source_id missing"))?;
        let source_id = SourceId::new(source_id_str)
            .map_err(|e| format!("writes[{i}].source_id invalid: {e:?}"))?;
        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("doc").to_string();
        let logical_id = obj.get("logical_id").and_then(Value::as_str).map(str::to_string);
        let properties =
            parse_property_map(obj.get("properties"), &format!("writes[{i}].properties"))?;
        let prov_opt = prov_val
            .and_then(Value::as_object)
            .map(|p| parse_provenance(p, &format!("writes[{i}].provenance")))
            .transpose()?;

        if is_edge {
            let from = obj["from"].as_str().ok_or("edge.from must be string")?.to_string();
            let to = obj["to"].as_str().ok_or("edge.to must be string")?.to_string();
            let body = obj.get("body").and_then(Value::as_str).map(str::to_string);
            let t_valid =
                obj.get("t_valid").map(|v| parse_neutral_i64(v, "t_valid")).transpose()?;
            let t_invalid =
                obj.get("t_invalid").map(|v| parse_neutral_i64(v, "t_invalid")).transpose()?;
            let confidence = obj.get("confidence").and_then(Value::as_f64);
            let extractor_model_id =
                obj.get("extractor_model_id").and_then(Value::as_str).map(str::to_string);
            let temporal_fallback = obj.get("temporal_fallback").and_then(Value::as_bool);
            if let Some(provenance) = prov_opt {
                out.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                    kind,
                    from,
                    to,
                    source_id,
                    logical_id,
                    body,
                    t_valid,
                    t_invalid,
                    confidence,
                    extractor_model_id,
                    temporal_fallback,
                    properties,
                    provenance,
                }));
            } else {
                out.push(PreparedWrite::Edge {
                    kind,
                    from,
                    to,
                    source_id,
                    logical_id,
                    body,
                    t_valid,
                    t_invalid,
                    confidence,
                    extractor_model_id,
                    temporal_fallback,
                    properties,
                });
            }
        } else {
            let body = obj
                .get("body")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("writes[{i}].body missing"))?
                .to_string();
            let state = match obj.get("state").and_then(Value::as_str) {
                None | Some("active") => InitialState::Active,
                Some("pending") => InitialState::Pending,
                Some(_) => return Err(format!("writes[{i}].state invalid")),
            };
            let reason = obj.get("reason").and_then(Value::as_str).map(str::to_string);
            let valid_from =
                obj.get("valid_from").map(|v| parse_neutral_i64(v, "valid_from")).transpose()?;
            let valid_until =
                obj.get("valid_until").map(|v| parse_neutral_i64(v, "valid_until")).transpose()?;
            if let Some(provenance) = prov_opt {
                out.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind,
                    body,
                    source_id,
                    logical_id,
                    state,
                    reason,
                    valid_from,
                    valid_until,
                    properties,
                    provenance,
                }));
            } else {
                out.push(PreparedWrite::Node {
                    kind,
                    body,
                    source_id,
                    logical_id,
                    state,
                    reason,
                    valid_from,
                    valid_until,
                    properties,
                });
            }
        }
    }
    Ok(out)
}

fn parse_write_options(query: &QueryV2) -> Result<WriteOptions, String> {
    let Some(wo) = query
        .op_payload
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|p| p.get("write_options"))
        .and_then(Value::as_object)
    else {
        return Ok(WriteOptions::strict());
    };
    match wo.get("endpoint_validation").and_then(Value::as_str) {
        None | Some("strict") => Ok(WriteOptions::strict()),
        Some("bulk_non_strict") => Ok(WriteOptions::bulk_non_strict()),
        Some(_) => {
            Err("write_options.endpoint_validation must be strict or bulk_non_strict".into())
        }
    }
}

fn parse_actuation_op(
    obj: &serde_json::Map<String, Value>,
) -> Result<ActuationOperationV1, String> {
    let op = obj
        .get("type")
        .or_else(|| obj.get("op"))
        .and_then(Value::as_str)
        .ok_or("actuation operation missing type/op")?;
    match op {
        "put_latest_state" => {
            let collection = obj
                .get("collection")
                .and_then(Value::as_str)
                .ok_or("put_latest_state.collection missing")?;
            let record_key = obj
                .get("record_key")
                .or_else(|| obj.get("recordKey"))
                .and_then(Value::as_str)
                .ok_or("put_latest_state.record_key missing")?;
            let payload_json = if let Some(s) =
                obj.get("payload_json").or_else(|| obj.get("payloadJson")).and_then(Value::as_str)
            {
                s.to_string()
            } else if let Some(v) = obj.get("payload") {
                serde_json::to_string(v).map_err(|_| "invalid put_latest_state.payload")?
            } else {
                return Err("put_latest_state.payload_json missing".into());
            };
            let act = LatestStateActuationV1::new(collection, record_key, payload_json)
                .map_err(|e| format!("invalid put_latest_state: {e:?}"))?;
            Ok(ActuationOperationV1::PutLatestState(act))
        }
        "transition_lifecycle" => {
            let logical_id = obj
                .get("logical_id")
                .or_else(|| obj.get("logicalId"))
                .and_then(Value::as_str)
                .ok_or("transition_lifecycle.logical_id missing")?;
            let expected_rev = obj
                .get("expected_current_revision_id")
                .or_else(|| obj.get("expectedCurrentRevisionId"))
                .and_then(Value::as_str)
                .ok_or("transition_lifecycle.expected_current_revision_id missing")?;
            let rev = ArtifactRevisionId::new(expected_rev)
                .map_err(|e| format!("invalid revision id: {e:?}"))?;
            let to_state =
                match obj.get("to_state").or_else(|| obj.get("toState")).and_then(Value::as_str) {
                    Some("active") => LifecycleState::Active,
                    Some("deleted") => LifecycleState::Deleted,
                    _ => {
                        return Err("transition_lifecycle.to_state must be active or deleted".into())
                    }
                };
            let reason = obj.get("reason").and_then(Value::as_str).map(str::to_string);
            let act = LifecycleActuationV1::new(logical_id, rev, to_state, reason)
                .map_err(|e| format!("invalid transition_lifecycle: {e:?}"))?;
            Ok(ActuationOperationV1::TransitionLifecycle(act))
        }
        "put_canonical_node" | "put_derived_node" => {
            let rec = obj.get("record").and_then(Value::as_object).unwrap_or(obj);
            let source_id_str =
                rec.get("source_id").and_then(Value::as_str).ok_or("node.source_id missing")?;
            let source_id =
                SourceId::new(source_id_str).map_err(|e| format!("invalid source_id: {e:?}"))?;
            let kind = rec.get("kind").and_then(Value::as_str).unwrap_or("doc").to_string();
            let body =
                rec.get("body").and_then(Value::as_str).ok_or("node.body missing")?.to_string();
            let logical_id = rec.get("logical_id").and_then(Value::as_str).map(str::to_string);
            let state = match rec.get("state").and_then(Value::as_str) {
                None | Some("active") => InitialState::Active,
                Some("pending") => InitialState::Pending,
                Some(_) => return Err("node.state invalid".into()),
            };
            let reason = rec.get("reason").and_then(Value::as_str).map(str::to_string);
            let valid_from =
                rec.get("valid_from").map(|v| parse_neutral_i64(v, "valid_from")).transpose()?;
            let valid_until =
                rec.get("valid_until").map(|v| parse_neutral_i64(v, "valid_until")).transpose()?;
            let properties = parse_property_map(rec.get("properties"), "node.properties")?;
            let prov_obj = rec
                .get("provenance")
                .and_then(Value::as_object)
                .ok_or("node.provenance object missing")?;
            let provenance = parse_provenance(prov_obj, "node.provenance")?;
            let node = ProvenancedNodeV1 {
                kind,
                body,
                source_id,
                logical_id,
                state,
                reason,
                valid_from,
                valid_until,
                properties,
                provenance,
            };
            if op == "put_canonical_node" {
                Ok(ActuationOperationV1::PutCanonicalNode(node))
            } else {
                Ok(ActuationOperationV1::PutDerivedNode(node))
            }
        }
        "put_derived_edge" => {
            let rec = obj
                .get("record")
                .or_else(|| obj.get("edge"))
                .and_then(Value::as_object)
                .unwrap_or(obj);
            let source_id_str =
                rec.get("source_id").and_then(Value::as_str).ok_or("edge.source_id missing")?;
            let source_id =
                SourceId::new(source_id_str).map_err(|e| format!("invalid source_id: {e:?}"))?;
            let kind =
                rec.get("kind").and_then(Value::as_str).ok_or("edge.kind missing")?.to_string();
            let from =
                rec.get("from").and_then(Value::as_str).ok_or("edge.from missing")?.to_string();
            let to = rec.get("to").and_then(Value::as_str).ok_or("edge.to missing")?.to_string();
            let logical_id = rec.get("logical_id").and_then(Value::as_str).map(str::to_string);
            let body = rec.get("body").and_then(Value::as_str).map(str::to_string);
            let t_valid =
                rec.get("t_valid").map(|v| parse_neutral_i64(v, "t_valid")).transpose()?;
            let t_invalid =
                rec.get("t_invalid").map(|v| parse_neutral_i64(v, "t_invalid")).transpose()?;
            let confidence = rec.get("confidence").and_then(Value::as_f64);
            let extractor_model_id =
                rec.get("extractor_model_id").and_then(Value::as_str).map(str::to_string);
            let temporal_fallback = rec.get("temporal_fallback").and_then(Value::as_bool);
            let properties = parse_property_map(rec.get("properties"), "edge.properties")?;
            let prov_obj = rec
                .get("provenance")
                .and_then(Value::as_object)
                .ok_or("edge.provenance object missing")?;
            let provenance = parse_provenance(prov_obj, "edge.provenance")?;
            Ok(ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                kind,
                from,
                to,
                source_id,
                logical_id,
                body,
                t_valid,
                t_invalid,
                confidence,
                extractor_model_id,
                temporal_fallback,
                properties,
                provenance,
            }))
        }
        "register_source_dependency" => {
            let dep = obj.get("dependency").and_then(Value::as_object).unwrap_or(obj);
            let src_rev = dep
                .get("source_revision_id")
                .and_then(Value::as_str)
                .ok_or("source_revision_id missing")?;
            let der_rev = dep
                .get("derived_revision_id")
                .or_else(|| dep.get("derived_artifact_revision_id"))
                .and_then(Value::as_str)
                .ok_or("derived_revision_id missing")?;
            let dep_id =
                dep.get("dependency_id").and_then(Value::as_str).ok_or("dependency_id missing")?;
            let reg = SourceDependencyRegistrationV1::new(dep_id, src_rev, der_rev)
                .map_err(|e| format!("invalid register_source_dependency: {e:?}"))?;
            Ok(ActuationOperationV1::RegisterSourceDependency(reg))
        }
        _ => Err(format!("unsupported actuation op: {op}")),
    }
}

fn parse_actuation_batch(query: &QueryV2, iter_tag: &str) -> Result<ActuationBatchV1, String> {
    let act_obj = query
        .op_payload
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|p| p.get("actuation"))
        .and_then(Value::as_object)
        .ok_or("op_payload.actuation object required")?;

    let op_id = act_obj
        .get("operation_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("bench-{}-{iter_tag}", query.id));

    let ops = if let Some(arr) = act_obj.get("operations").and_then(Value::as_array) {
        arr.iter()
            .map(|v| {
                let o = v.as_object().ok_or("actuation operation must be an object")?;
                parse_actuation_op(o)
            })
            .collect::<Result<Vec<_>, _>>()?
    } else if act_obj.contains_key("op") || act_obj.contains_key("type") {
        vec![parse_actuation_op(act_obj)?]
    } else {
        return Err("op_payload.actuation requires operations array or op".into());
    };

    let mut batch = ActuationBatchV1::new(op_id, ops)
        .map_err(|e| format!("invalid ActuationBatchV1: {e:?}"))?;
    if let Some(policy_id) = act_obj.get("decision_policy_id").and_then(Value::as_str) {
        batch = batch
            .with_decision_policy_id(policy_id)
            .map_err(|e| format!("invalid decision_policy_id: {e:?}"))?;
    }
    if let Some(boundary_val) = act_obj.get("expected_write_boundary") {
        let boundary = parse_neutral_u64(boundary_val, "expected_write_boundary")?;
        batch = batch.with_expected_write_boundary(boundary);
    }
    Ok(batch)
}

fn dedupe_ids(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        if seen.insert(id.clone()) {
            out.push(id);
        }
    }
    out
}

fn canonical_eligibility(filter: &SearchFilter) -> Value {
    let attrs: Vec<[&str; 2]> =
        filter.attributes.iter().map(|(k, v)| [k.as_str(), v.as_str()]).collect();
    json!({
        "source_type": filter.source_type,
        "kind": filter.kind,
        "created_after": filter.created_after,
        "status": filter.status,
        "attributes": attrs,
    })
}

fn parse_read_context(query: &QueryV2, fallback_view: ReadView) -> Result<ReadContextV1, String> {
    let rc_opt = query
        .op_payload
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|p| p.get("read_context"))
        .and_then(Value::as_object);
    let Some(rc) = rc_opt else {
        return ReadContextV1::new(fallback_view, SearchFilter::default())
            .map_err(|e| format!("invalid read_context: {e:?}"));
    };
    let view = if let Some(v) = rc.get("view").and_then(Value::as_object) {
        let valid_as_of = v
            .get("valid_as_of")
            .ok_or_else(|| "op_payload.read_context.view.valid_as_of missing".to_string())
            .and_then(|val| parse_neutral_i64(val, "read_context.view.valid_as_of"))?;
        ReadView { valid_as_of: Some(valid_as_of), ..ReadView::default() }
    } else {
        fallback_view
    };
    let mut sf = SearchFilter::default();
    if let Some(elig) = rc.get("eligibility").and_then(Value::as_object) {
        sf.source_type = elig
            .get("source_type")
            .or_else(|| elig.get("sourceType"))
            .and_then(Value::as_str)
            .map(str::to_string);
        sf.kind = elig.get("kind").and_then(Value::as_str).map(str::to_string);
        sf.created_after = elig
            .get("created_after")
            .or_else(|| elig.get("createdAfter"))
            .filter(|v| !v.is_null())
            .map(|v| parse_neutral_i64(v, "read_context.eligibility.created_after"))
            .transpose()?;
        sf.status = elig.get("status").and_then(Value::as_str).map(str::to_string);
        if let Some(attrs) = elig.get("attributes").and_then(Value::as_array) {
            let mut parsed = Vec::with_capacity(attrs.len());
            for (i, pair) in attrs.iter().enumerate() {
                let arr = pair.as_array().filter(|a| a.len() == 2).ok_or_else(|| {
                    format!("eligibility.attributes[{i}] must be 2-element array")
                })?;
                let k = arr[0]
                    .as_str()
                    .ok_or_else(|| format!("eligibility.attributes[{i}][0] must be string"))?;
                let v = arr[1]
                    .as_str()
                    .ok_or_else(|| format!("eligibility.attributes[{i}][1] must be string"))?;
                parsed.push((k.to_string(), v.to_string()));
            }
            sf.attributes = parsed;
        }
        sf.property_predicates = parse_property_predicates(
            elig.get("property_predicates").or_else(|| elig.get("propertyPredicates")),
            "read_context.eligibility.property_predicates",
        )?;
    }
    ReadContextV1::new(view, sf).map_err(|e| format!("invalid read_context: {e:?}"))
}

fn build_graph_expand_request(
    query: &QueryV2,
    args: &serde_json::Map<String, Value>,
    context: GraphReadContextV1,
    force_evidence: bool,
) -> Result<GraphExpandRequestV1, String> {
    let depth = parse_neutral_u64(&args["depth"], "arguments.depth")? as u32;
    let limit = match args.get("limit") {
        Some(v) => parse_neutral_u64(v, "arguments.limit")? as u32,
        None => 20,
    };
    let direction = parse_direction(args.get("direction"))?;
    let edge_kinds = parse_string_list(args.get("edge_kinds"), "arguments.edge_kinds")?;
    let target_kinds = parse_string_list(args.get("target_kinds"), "arguments.target_kinds")?;
    let edge_predicates =
        parse_property_predicates(args.get("edge_predicates"), "arguments.edge_predicates")?;
    let target_predicates =
        parse_property_predicates(args.get("target_predicates"), "arguments.target_predicates")?;
    let include_evidence =
        force_evidence || args.get("include_evidence").and_then(Value::as_bool).unwrap_or(false);

    let ge_payload = query
        .op_payload
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|p| p.get("graph_expand"))
        .and_then(Value::as_object);
    let max_work_units = match ge_payload.and_then(|g| g.get("max_work_units")) {
        Some(v) => parse_neutral_u64(v, "op_payload.graph_expand.max_work_units")?,
        None => 500,
    };

    let seed = if let Some(ref sid) = query.seed_id {
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical(sid)] }
    } else {
        GraphSeedV1::Query { schema_version: 1, text: query.text.clone(), ranked_limit: limit }
    };

    let mut req = GraphExpandRequestV1::new(seed, direction, context, depth, limit, max_work_units)
        .with_edge_kinds(edge_kinds)
        .with_target_kinds(target_kinds)
        .with_edge_predicates(edge_predicates)
        .with_target_predicates(target_predicates)
        .with_evidence(include_evidence);

    if let Some(ge) = ge_payload {
        if let Some(ie) = ge.get("include_explanation").and_then(Value::as_bool) {
            req = req.with_explanation(ie);
        }
        if let Some(cursor_val) = ge.get("as_of_write_cursor") {
            let cursor = parse_neutral_u64(cursor_val, "as_of_write_cursor")?;
            req = req.with_as_of_write_cursor(cursor);
        }
        if let Some(epoch_val) = ge.get("as_of_epoch_ms") {
            let epoch = parse_neutral_i64(epoch_val, "as_of_epoch_ms")?;
            req = req.with_as_of_epoch_ms(epoch);
        }
    }
    Ok(req)
}

fn open_options_for_v2(request: &RunRequestV2) -> Result<OpenOptions, String> {
    let scope_policy = parse_scope_policy(request.scope_policy.as_ref())?;
    let use_default_embedder =
        request.arguments.get("use_default_embedder").and_then(Value::as_bool).unwrap_or(false);
    let mut open_options = OpenOptions::default();
    open_options.use_default_embedder = use_default_embedder;
    Ok(open_options.with_scope_policy(scope_policy))
}

fn execute_mutating_op_on_engine(
    engine: &Engine,
    op: &str,
    query: &QueryV2,
    iter_tag: &str,
) -> Result<(u128, Value), DriverError> {
    match op {
        "engine.write" => {
            let writes = parse_prepared_writes(query).map_err(|m| DriverError::protocol(&m))?;
            let start = Instant::now();
            let receipt = engine.write(&writes).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let canonical = json!({
                "row_count": receipt.row_cursors.len(),
                "dangling_edge_endpoints": receipt.dangling_edge_endpoints,
                "has_cursor": receipt.cursor > 0,
            });
            Ok((elapsed_ns, canonical))
        }
        "engine.write_with_options" => {
            let writes = parse_prepared_writes(query).map_err(|m| DriverError::protocol(&m))?;
            let opts = parse_write_options(query).map_err(|m| DriverError::protocol(&m))?;
            let start = Instant::now();
            let receipt =
                engine.write_with_options(&writes, &opts).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let canonical = json!({
                "row_count": receipt.row_cursors.len(),
                "dangling_edge_endpoints": receipt.dangling_edge_endpoints,
                "has_cursor": receipt.cursor > 0,
            });
            Ok((elapsed_ns, canonical))
        }
        "engine.actuate" => {
            let batch =
                parse_actuation_batch(query, iter_tag).map_err(|m| DriverError::protocol(&m))?;
            let start = Instant::now();
            let receipt = engine.actuate(batch).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let outcome = match receipt.outcome {
                ActuationOutcomeV1::Committed => "committed",
                ActuationOutcomeV1::CommittedClosurePending => "committed_closure_pending",
                ActuationOutcomeV1::Refused => "refused",
            };
            let canonical = json!({
                "outcome": outcome,
                "affected_revision_count": receipt.affected_revision_ids.len(),
            });
            Ok((elapsed_ns, canonical))
        }
        "engine.erase_source" => {
            let source_id = query
                .op_payload
                .as_ref()
                .and_then(Value::as_object)
                .and_then(|p| p.get("source_id"))
                .and_then(Value::as_str)
                .unwrap_or(&query.text);
            let start = Instant::now();
            let report = engine.erase_source(source_id).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let canonical = json!({
                "nodes_excised": report.nodes_excised,
                "edges_excised": report.edges_excised,
            });
            Ok((elapsed_ns, canonical))
        }
        "engine.purge" => {
            let logical_id = query
                .op_payload
                .as_ref()
                .and_then(Value::as_object)
                .and_then(|p| p.get("logical_id"))
                .and_then(Value::as_str)
                .or(query.seed_id.as_deref())
                .unwrap_or(&query.text);
            let start = Instant::now();
            engine.purge(logical_id).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let check_view = ReadView { include_inactive: true, ..ReadView::default() };
            let remaining = read::get(engine, logical_id, Some(&check_view))
                .map_err(|e| DriverError::sdk(&e))?;
            if remaining.is_some() {
                return Err(DriverError::protocol(
                    "purge verification failed: record still present",
                ));
            }
            let canonical = json!({
                "purged": true,
                "logical_id": logical_id,
            });
            Ok((elapsed_ns, canonical))
        }
        _ => Err(DriverError::protocol("unexpected mutating op")),
    }
}

fn run_open_op(request: &RunRequestV2, open_options: &OpenOptions, native_sha256: &str) -> Value {
    let mut samples = Vec::with_capacity(request.queries.len());
    let mut last_report: Option<Value> = None;

    for query in &request.queries {
        for w_idx in 0..request.warmup_per_query as usize {
            let w_path = request
                .warmup_database_paths
                .as_ref()
                .and_then(|m| m.get(&query.id))
                .and_then(|v| v.get(w_idx))
                .map(String::as_str)
                .unwrap_or(&request.database_path);
            if !Path::new(w_path).is_file() {
                return blocked_v2(
                    DriverError::protocol("prepared database does not exist"),
                    Some(native_sha256),
                    Some(request),
                );
            }
            match Engine::open(w_path, open_options.clone()) {
                Ok(eng) => {
                    if let Err(err) = eng.close() {
                        return blocked_v2(
                            DriverError::sdk(&err),
                            Some(native_sha256),
                            Some(request),
                        );
                    }
                }
                Err(err) => {
                    return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
                }
            }
        }

        let q_path = request
            .query_database_paths
            .as_ref()
            .and_then(|m| m.get(&query.id))
            .map(String::as_str)
            .unwrap_or(&request.database_path);
        if !Path::new(q_path).is_file() {
            return blocked_v2(
                DriverError::protocol("prepared database does not exist"),
                Some(native_sha256),
                Some(request),
            );
        }
        let start = Instant::now();
        let eng_res = Engine::open(q_path, open_options.clone());
        let elapsed_ns = start.elapsed().as_nanos();
        let eng = match eng_res {
            Ok(e) => e,
            Err(err) => {
                return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
            }
        };
        let report = eng.open_report();
        last_report = Some(json!({
            "schema_version_before": report.schema_version_before,
            "schema_version_after": report.schema_version_after,
            "query_backend": report.query_backend,
        }));
        if let Err(err) = eng.close() {
            let mut resp = blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
            if let Some(r) = last_report {
                resp["open_report"] = r;
            }
            return resp;
        }
        samples.push(json!({
            "query_id": query.id,
            "elapsed_ns": elapsed_ns,
            "ids": [],
            "receipt": {"opened": true},
        }));
    }

    let mut response = json!({
        "schema_version": SCHEMA_V2,
        "status": "complete",
        "sdk": "rust",
        "operation_id": request.operation_id,
        "operation_version": 1,
        "identity": identity(Some(native_sha256)),
        "effective_options": request.arguments,
        "samples": samples,
        "error": Value::Null,
        "open_report": last_report.unwrap_or(Value::Null),
        "readiness": {"drained": true},
        "closed": true
    });
    if let Some(bytes) = peak_rss_bytes() {
        response["resources"] = json!({"driver_peak_rss_bytes": bytes});
    }
    response
}

fn run_isolated_mutating_op(
    request: &RunRequestV2,
    open_options: &OpenOptions,
    native_sha256: &str,
) -> Value {
    let mut samples = Vec::with_capacity(request.queries.len());
    let mut last_report: Option<Value> = None;

    for query in &request.queries {
        for w_idx in 0..request.warmup_per_query as usize {
            let w_path = request
                .warmup_database_paths
                .as_ref()
                .and_then(|m| m.get(&query.id))
                .and_then(|v| v.get(w_idx))
                .map(String::as_str);
            let Some(w_path) = w_path else {
                return blocked_v2(
                    DriverError::protocol(
                        "warmup_database_paths required for isolated mutating warmup",
                    ),
                    Some(native_sha256),
                    Some(request),
                );
            };
            if !Path::new(w_path).is_file() {
                return blocked_v2(
                    DriverError::protocol("prepared database does not exist"),
                    Some(native_sha256),
                    Some(request),
                );
            }
            let eng = match Engine::open(w_path, open_options.clone()) {
                Ok(e) => e,
                Err(err) => {
                    return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
                }
            };
            if let Err(err) = eng.drain(request.timeout_ms) {
                let _ = eng.close();
                return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
            }
            let iter_tag = format!("w{w_idx}");
            let res = execute_mutating_op_on_engine(&eng, &request.operation_id, query, &iter_tag);
            let close_res = eng.close();
            if let Err(err) = res {
                return blocked_v2(err, Some(native_sha256), Some(request));
            }
            if let Err(err) = close_res {
                return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
            }
        }

        let q_path = request
            .query_database_paths
            .as_ref()
            .and_then(|m| m.get(&query.id))
            .map(String::as_str)
            .unwrap_or(&request.database_path);
        if !Path::new(q_path).is_file() {
            return blocked_v2(
                DriverError::protocol("prepared database does not exist"),
                Some(native_sha256),
                Some(request),
            );
        }
        let eng = match Engine::open(q_path, open_options.clone()) {
            Ok(e) => e,
            Err(err) => {
                return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
            }
        };
        let report = eng.open_report();
        last_report = Some(json!({
            "schema_version_before": report.schema_version_before,
            "schema_version_after": report.schema_version_after,
            "query_backend": report.query_backend,
        }));
        if let Err(err) = eng.drain(request.timeout_ms) {
            let _ = eng.close();
            return blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
        }
        let res = execute_mutating_op_on_engine(&eng, &request.operation_id, query, "timed");
        let close_res = eng.close();
        if let Err(err) = close_res {
            let mut resp = blocked_v2(DriverError::sdk(&err), Some(native_sha256), Some(request));
            if let Some(r) = last_report {
                resp["open_report"] = r;
            }
            return resp;
        }
        match res {
            Ok((elapsed_ns, receipt)) => {
                samples.push(json!({
                    "query_id": query.id,
                    "elapsed_ns": elapsed_ns,
                    "ids": [],
                    "receipt": receipt,
                }));
            }
            Err(err) => {
                let mut resp = blocked_v2(err, Some(native_sha256), Some(request));
                if let Some(r) = last_report {
                    resp["open_report"] = r;
                }
                resp["closed"] = json!(true);
                return resp;
            }
        }
    }

    let mut response = json!({
        "schema_version": SCHEMA_V2,
        "status": "complete",
        "sdk": "rust",
        "operation_id": request.operation_id,
        "operation_version": 1,
        "identity": identity(Some(native_sha256)),
        "effective_options": request.arguments,
        "samples": samples,
        "error": Value::Null,
        "open_report": last_report.unwrap_or(Value::Null),
        "readiness": {"drained": true},
        "closed": true
    });
    if let Some(bytes) = peak_rss_bytes() {
        response["resources"] = json!({"driver_peak_rss_bytes": bytes});
    }
    response
}

fn search_hits_json(result: &fathomdb_sdk::SearchResult) -> Vec<Value> {
    result
        .results
        .iter()
        .map(|hit| {
            json!({
                "id": hit.id.to_prefixed(),
                "score": hit.score,
                "branch": branch_name(hit.branch),
            })
        })
        .collect()
}

fn execute_shared_op_on_engine(
    engine: &Engine,
    request: &RunRequestV2,
    args: &serde_json::Map<String, Value>,
    query: &QueryV2,
    view: ReadView,
    frozen_opt: Option<&FrozenReadContextV1>,
) -> Result<Value, DriverError> {
    let op = request.operation_id.as_str();
    let normalizer = request.normalizer.as_deref();
    let warmup_count = request.warmup_per_query;
    match op {
        "engine.search_text_only" => {
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as usize;
            let mut opts = TextSearchOptions::default();
            opts.view = view;
            opts.limit = limit;
            for _ in 0..warmup_count {
                engine
                    .search_text_only(&query.text, opts.clone())
                    .map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res =
                engine.search_text_only(&query.text, opts).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let hits = search_hits_json(&res);
            let ids: Vec<String> = res.results.into_iter().map(|h| h.id.to_prefixed()).collect();
            let mut sample = json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids});
            if normalizer == Some("ordered_hits") {
                sample["hits"] = json!(hits);
            }
            Ok(sample)
        }
        "engine.search_projected_text" => {
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as usize;
            let name = args["name"].as_str().unwrap().to_string();
            let filter = if args["filter"].is_null() {
                None
            } else {
                let attrs = args["filter"]["attributes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| {
                        (p[0].as_str().unwrap().to_string(), p[1].as_str().unwrap().to_string())
                    })
                    .collect();
                let mut sf = SearchFilter::default();
                sf.attributes = attrs;
                Some(sf)
            };
            let opts = ProjectedTextSearchOptions { collapse: None, filter, view, limit };
            for _ in 0..warmup_count {
                engine
                    .search_projected_text(&query.text, &name, opts.clone())
                    .map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = engine
                .search_projected_text(&query.text, &name, opts)
                .map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let hits = search_hits_json(&res);
            let ids: Vec<String> = res.results.into_iter().map(|h| h.id.to_prefixed()).collect();
            let mut sample = json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids});
            if normalizer == Some("ordered_hits") {
                sample["hits"] = json!(hits);
            }
            Ok(sample)
        }
        "engine.search" => {
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as usize;
            let mut opts = SearchOptions::default();
            opts.view = view;
            opts.limit = limit;
            for _ in 0..warmup_count {
                engine.search(&query.text, opts.clone()).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = engine.search(&query.text, opts).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let hits = search_hits_json(&res);
            let ids: Vec<String> = res.results.into_iter().map(|h| h.id.to_prefixed()).collect();
            let mut sample = json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids});
            if normalizer == Some("ordered_hits") {
                sample["hits"] = json!(hits);
            }
            Ok(sample)
        }
        "read.get" => {
            for _ in 0..warmup_count {
                read::get(engine, &query.text, Some(&view)).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res =
                read::get(engine, &query.text, Some(&view)).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let ids: Vec<String> = res.into_iter().map(|n| format!("l:{}", n.logical_id)).collect();
            Ok(json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids}))
        }
        "graph.neighbors" => {
            let depth = parse_neutral_u64(&args["depth"], "arguments.depth")
                .map_err(|m| DriverError::protocol(&m))? as u32;
            let opts = NeighborsOptions {
                direction: TraversalDirection::Both,
                view: Some(view),
                ..NeighborsOptions::default()
            };
            for _ in 0..warmup_count {
                graph::neighbors(engine, &query.text, depth, opts.clone())
                    .map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = graph::neighbors(engine, &query.text, depth, opts)
                .map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let ids: Vec<String> =
                res.nodes.into_iter().map(|n| format!("l:{}", n.logical_id)).collect();
            Ok(json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids}))
        }
        "engine.freeze_read_context" => {
            let ctx = parse_read_context(query, view).map_err(|m| DriverError::protocol(&m))?;
            for _ in 0..warmup_count {
                engine.freeze_read_context(&ctx).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let frozen = engine.freeze_read_context(&ctx).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let token_prefix = if frozen.token.starts_with("fdbfr1.") { "fdbfr1." } else { "" };
            let receipt = json!({
                "schema_version": frozen.schema_version,
                "view": {"valid_as_of": frozen.context.view.valid_as_of},
                "eligibility": canonical_eligibility(&frozen.context.eligibility),
                "token_prefix": token_prefix,
            });
            Ok(
                json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": [], "receipt": receipt}),
            )
        }
        "engine.search_frozen" => {
            let frozen =
                frozen_opt.ok_or_else(|| DriverError::protocol("missing frozen context"))?;
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as usize;
            let mut opts = FrozenSearchOptions::default();
            opts.limit = limit;
            for _ in 0..warmup_count {
                engine
                    .search_frozen(&query.text, frozen, opts.clone())
                    .map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = engine
                .search_frozen(&query.text, frozen, opts)
                .map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let hits = search_hits_json(&res);
            let ids: Vec<String> = res.results.into_iter().map(|h| h.id.to_prefixed()).collect();
            let mut sample = json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids});
            if normalizer == Some("ordered_hits") {
                sample["hits"] = json!(hits);
            }
            Ok(sample)
        }
        "engine.search_expand_frozen" => {
            let frozen =
                frozen_opt.ok_or_else(|| DriverError::protocol("missing frozen context"))?;
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as usize;
            let depth = parse_neutral_u64(&args["depth"], "arguments.depth")
                .map_err(|m| DriverError::protocol(&m))? as u32;
            let opts = SearchExpandOptions { collapse: None, search_limit: limit, view: None };
            for _ in 0..warmup_count {
                engine
                    .search_expand_frozen(&query.text, frozen, depth, opts.clone())
                    .map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = engine
                .search_expand_frozen(&query.text, frozen, depth, opts)
                .map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let ids = dedupe_ids(res.all_logical_ids.into_iter().map(|id| format!("l:{id}")));
            Ok(json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids}))
        }
        "engine.search_with_evidence" => {
            let frozen =
                frozen_opt.ok_or_else(|| DriverError::protocol("missing frozen context"))?;
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as u32;
            let req =
                EvidenceSearchRequestV1::new(query.text.clone(), frozen.clone()).with_limit(limit);
            for _ in 0..warmup_count {
                engine.search_with_evidence(&req).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = engine.search_with_evidence(&req).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let ids: Vec<String> =
                res.search_result.results.into_iter().map(|h| h.id.to_prefixed()).collect();
            Ok(json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids}))
        }
        "engine.resolve_evidence" => {
            let frozen =
                frozen_opt.ok_or_else(|| DriverError::protocol("missing frozen context"))?;
            let search_req =
                EvidenceSearchRequestV1::new(query.text.clone(), frozen.clone()).with_limit(10);
            let search_res =
                engine.search_with_evidence(&search_req).map_err(|e| DriverError::sdk(&e))?;
            let first = search_res.evidence.first().ok_or_else(|| {
                DriverError::invalid_fixture("search_with_evidence produced 0 evidence refs")
            })?;
            let req = EvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: first.evidence_ref.clone(),
                context: frozen.clone(),
            };
            for _ in 0..warmup_count {
                engine.resolve_evidence(&req).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let resolved = engine.resolve_evidence(&req).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let receipt = json!({
                "pairs": [[resolved.artifact_revision_id, resolved.source_id]],
            });
            Ok(
                json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": [], "receipt": receipt}),
            )
        }
        "engine.resolve_evidence_many" => {
            let frozen =
                frozen_opt.ok_or_else(|| DriverError::protocol("missing frozen context"))?;
            let search_req =
                EvidenceSearchRequestV1::new(query.text.clone(), frozen.clone()).with_limit(10);
            let search_res =
                engine.search_with_evidence(&search_req).map_err(|e| DriverError::sdk(&e))?;
            if search_res.evidence.is_empty() {
                return Err(DriverError::invalid_fixture(
                    "search_with_evidence produced 0 evidence refs",
                ));
            }
            let refs: Vec<_> = search_res
                .evidence
                .into_iter()
                .take(EVIDENCE_RESOLVE_MANY_MAX)
                .map(|e| e.evidence_ref)
                .collect();
            let req = EvidenceResolveManyRequestV1 {
                schema_version: 1,
                evidence_refs: refs,
                context: frozen.clone(),
            };
            for _ in 0..warmup_count {
                engine.resolve_evidence_many(&req).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let items = engine.resolve_evidence_many(&req).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let mut pairs: Vec<[String; 2]> = items
                .into_iter()
                .filter_map(|item| match item {
                    EvidenceResolveManyItemV1::Resolved(ev) => {
                        Some([ev.artifact_revision_id, ev.source_id])
                    }
                    EvidenceResolveManyItemV1::Refused(_) => None,
                })
                .collect();
            pairs.sort();
            let receipt = json!({ "pairs": pairs });
            Ok(
                json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": [], "receipt": receipt}),
            )
        }
        "engine.resolve_graph_evidence" => {
            let frozen =
                frozen_opt.ok_or_else(|| DriverError::protocol("missing frozen context"))?;
            let ctx = GraphReadContextV1::Frozen { schema_version: 1, context: frozen.clone() };
            let expand_req = build_graph_expand_request(query, args, ctx, true)
                .map_err(|m| DriverError::protocol(&m))?;
            let expand_res =
                graph::expand(engine, &expand_req).map_err(|e| DriverError::sdk(&e))?;
            let entry = expand_res.evidence.as_ref().and_then(|ev| ev.entries.first()).ok_or_else(
                || DriverError::invalid_fixture("graph.expand produced 0 evidence refs"),
            )?;
            let req = GraphEvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: entry.target_evidence_ref.clone(),
                context: frozen.clone(),
            };
            for _ in 0..warmup_count {
                engine.resolve_graph_evidence(&req).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let resolved = engine.resolve_graph_evidence(&req).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let receipt = json!({
                "pairs": [[resolved.artifact_revision_id.as_str(), resolved.source_id]],
            });
            Ok(
                json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": [], "receipt": receipt}),
            )
        }
        "graph.expand" => {
            let ctx = parse_read_context(query, view).map_err(|m| DriverError::protocol(&m))?;
            let g_ctx = GraphReadContextV1::Current { schema_version: 1, context: ctx };
            let req = build_graph_expand_request(query, args, g_ctx, false)
                .map_err(|m| DriverError::protocol(&m))?;
            for _ in 0..warmup_count {
                graph::expand(engine, &req).map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = graph::expand(engine, &req).map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let ids = dedupe_ids(res.targets.into_iter().map(|t| format!("l:{}", t.logical_id)));
            Ok(json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids}))
        }
        "graph.search_expand" => {
            let limit = parse_neutral_u64(&args["limit"], "arguments.limit")
                .map_err(|m| DriverError::protocol(&m))? as usize;
            let depth = parse_neutral_u64(&args["depth"], "arguments.depth")
                .map_err(|m| DriverError::protocol(&m))? as u32;
            let opts = SearchExpandOptions { collapse: None, search_limit: limit, view: Some(view) };
            for _ in 0..warmup_count {
                graph::search_expand(engine, &query.text, depth, None, opts.clone())
                    .map_err(|e| DriverError::sdk(&e))?;
            }
            let start = Instant::now();
            let res = graph::search_expand(engine, &query.text, depth, None, opts)
                .map_err(|e| DriverError::sdk(&e))?;
            let elapsed_ns = start.elapsed().as_nanos();
            let ids = dedupe_ids(res.all_logical_ids.into_iter().map(|id| format!("l:{id}")));
            Ok(json!({"query_id": query.id, "elapsed_ns": elapsed_ns, "ids": ids}))
        }
        _ => Err(DriverError::protocol("unsupported SDK operation")),
    }
}

pub fn run_v2(request: &RunRequestV2) -> Value {
    let native_sha256 = match binary_sha256() {
        Ok(hash) => hash,
        Err(error) => return blocked_v2(error, None, Some(request)),
    };
    if !native_sha256.eq_ignore_ascii_case(&request.expected_native_sha256) {
        return blocked_v2(
            DriverError::protocol("driver binary SHA-256 mismatch"),
            Some(&native_sha256),
            Some(request),
        );
    }
    if let Err(error) = admin::configure_runtime(RuntimeSqliteMode::Performance) {
        return blocked_v2(DriverError::sdk(&error), Some(&native_sha256), Some(request));
    }
    let open_options = match open_options_for_v2(request) {
        Ok(opts) => opts,
        Err(msg) => {
            return blocked_v2(DriverError::protocol(&msg), Some(&native_sha256), Some(request));
        }
    };

    if request.operation_id == "engine.open" || request.per_query_open.unwrap_or(false) {
        return run_open_op(request, &open_options, &native_sha256);
    }

    let is_mutating = matches!(
        request.operation_id.as_str(),
        "engine.write"
            | "engine.write_with_options"
            | "engine.actuate"
            | "engine.erase_source"
            | "engine.purge"
    );
    if is_mutating && request.query_database_paths.is_some() {
        return run_isolated_mutating_op(request, &open_options, &native_sha256);
    }

    if !Path::new(&request.database_path).is_file() {
        return blocked_v2(
            DriverError::protocol("prepared database does not exist"),
            Some(&native_sha256),
            Some(request),
        );
    }
    let engine = match Engine::open(&request.database_path, open_options) {
        Ok(engine) => engine,
        Err(error) => {
            return blocked_v2(DriverError::sdk(&error), Some(&native_sha256), Some(request));
        }
    };
    let report = engine.open_report();
    let open_report = json!({
        "schema_version_before": report.schema_version_before,
        "schema_version_after": report.schema_version_after,
        "query_backend": report.query_backend,
    });
    let args = request.arguments.as_object().unwrap();
    let view = parse_view(args).unwrap();
    let needs_frozen = matches!(
        request.operation_id.as_str(),
        "engine.search_frozen"
            | "engine.search_expand_frozen"
            | "engine.search_with_evidence"
            | "engine.resolve_evidence"
            | "engine.resolve_evidence_many"
            | "engine.resolve_graph_evidence"
    );

    let mut samples = Vec::with_capacity(request.queries.len());
    let mut failure: Option<DriverError> = None;
    if let Err(error) = engine.drain(request.timeout_ms) {
        failure = Some(DriverError::sdk(&error));
    }

    let frozen_ctx = if failure.is_none() && needs_frozen {
        match ReadContextV1::new(view, SearchFilter::default())
            .map_err(fathomdb_sdk::Error::from)
            .and_then(|ctx| engine.freeze_read_context(&ctx))
        {
            Ok(f) => Some(f),
            Err(err) => {
                failure = Some(DriverError::sdk(&err));
                None
            }
        }
    } else {
        None
    };

    if failure.is_none() {
        for query in &request.queries {
            if is_mutating {
                for w_idx in 0..request.warmup_per_query {
                    if let Err(err) = execute_mutating_op_on_engine(
                        &engine,
                        &request.operation_id,
                        query,
                        &format!("w{w_idx}"),
                    ) {
                        failure = Some(err);
                        break;
                    }
                }
                if failure.is_some() {
                    break;
                }
                match execute_mutating_op_on_engine(&engine, &request.operation_id, query, "timed")
                {
                    Ok((elapsed_ns, receipt)) => {
                        samples.push(json!({
                            "query_id": query.id,
                            "elapsed_ns": elapsed_ns,
                            "ids": [],
                            "receipt": receipt,
                        }));
                    }
                    Err(err) => {
                        failure = Some(err);
                        break;
                    }
                }
            } else {
                let query_frozen = if needs_frozen
                    && query
                        .op_payload
                        .as_ref()
                        .and_then(Value::as_object)
                        .and_then(|p| p.get("read_context"))
                        .is_some()
                {
                    match parse_read_context(query, view) {
                        Ok(ctx) => match engine.freeze_read_context(&ctx) {
                            Ok(f) => Some(f),
                            Err(err) => {
                                failure = Some(DriverError::sdk(&err));
                                break;
                            }
                        },
                        Err(msg) => {
                            failure = Some(DriverError::protocol(&msg));
                            break;
                        }
                    }
                } else {
                    None
                };
                match execute_shared_op_on_engine(
                    &engine,
                    request,
                    args,
                    query,
                    view,
                    query_frozen.as_ref().or(frozen_ctx.as_ref()),
                ) {
                    Ok(sample) => samples.push(sample),
                    Err(err) => {
                        failure = Some(err);
                        break;
                    }
                }
            }
        }
    }

    let close_result = engine.close();
    let closed = close_result.is_ok();
    if let Err(error) = close_result {
        failure = Some(DriverError::sdk(&error));
    }
    if let Some(error) = failure {
        let mut response = blocked_v2(error, Some(&native_sha256), Some(request));
        response["closed"] = json!(closed);
        response["open_report"] = open_report;
        return response;
    }

    let mut response = json!({
        "schema_version": SCHEMA_V2,
        "status": "complete",
        "sdk": "rust",
        "operation_id": request.operation_id,
        "operation_version": 1,
        "identity": identity(Some(&native_sha256)),
        "effective_options": request.arguments,
        "samples": samples,
        "error": Value::Null,
        "open_report": open_report,
        "readiness": {"drained": true},
        "closed": true
    });
    if let Some(bytes) = peak_rss_bytes() {
        response["resources"] = json!({"driver_peak_rss_bytes": bytes});
    }
    response
}
