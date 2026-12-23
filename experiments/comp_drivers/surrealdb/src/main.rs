//! Line-oriented embedded SurrealDB server for the COMP side-plan harness.
//!
//! Supported stdin JSON requests:
//! - `{"op":"open","endpoint":"rocksdb:<path>"|"surrealkv://<path>?versioned=true"}`
//! - `{"op":"query","sql":"...","vars":{...}}` (supports numbers, booleans, strings, datetimes, arrays, objects)
//! - `{"op":"batch_ingest","nodes":[...],"edges":[...]}`
//! - `{"op":"graph-traverse","seed_ids":[...],"hops":1..3,"as_of":...,"version":...,"mode":"world_time"|"transaction_time"}`
//! - `{"op":"stats"}`
//! - `{"op":"close"}`
//!
//! Each reply is one JSON line `{"ok":bool,"ns":u128,"result":...,"error":...}`.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{BufRead, Write};
use std::time::Instant;

use anyhow::{Result, anyhow};
use serde_json::{Value as Json, json};
use surrealdb::Surreal;
use surrealdb::engine::any::{Any, connect};
use surrealdb::types::{Datetime, Number, Object, Value};

fn looks_like_rfc3339(text: &str) -> bool {
    text.len() >= 20
        && text.as_bytes().get(4) == Some(&b'-')
        && text.as_bytes().get(7) == Some(&b'-')
        && (text.as_bytes().get(10) == Some(&b'T') || text.as_bytes().get(10) == Some(&b't'))
        && (text.ends_with('Z') || text.contains('+') || text[11..].contains('-'))
}

fn json_to_surreal_value(value: &Json) -> Result<Value> {
    match value {
        Json::Null => Ok(Value::None),
        Json::Bool(b) => Ok(Value::Bool(*b)),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Value::Number(Number::Int(i)))
            } else if let Some(u) = n.as_u64() {
                let i = i64::try_from(u).map_err(|_| anyhow!("u64 var out of i64 range"))?;
                Ok(Value::Number(Number::Int(i)))
            } else if let Some(f) = n.as_f64() {
                Ok(Value::Number(Number::Float(f)))
            } else {
                Err(anyhow!("unsupported JSON number: {n}"))
            }
        }
        Json::String(s) => {
            if looks_like_rfc3339(s)
                && let Ok(dt) = s.parse::<Datetime>()
            {
                return Ok(Value::Datetime(dt));
            }
            Ok(Value::String(s.clone()))
        }
        Json::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_surreal_value(item)?);
            }
            Ok(Value::Array(out.into()))
        }
        Json::Object(map) => {
            if map.len() == 1
                && let Some(raw_dt) = map.get("$datetime")
            {
                let dt_str = raw_dt
                    .as_str()
                    .ok_or_else(|| anyhow!("$datetime value must be a string"))?;
                let dt = dt_str
                    .parse::<Datetime>()
                    .map_err(|e| anyhow!("invalid $datetime '{dt_str}': {e}"))?;
                return Ok(Value::Datetime(dt));
            }
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_surreal_value(v)?);
            }
            Ok(Value::Object(Object::from(out)))
        }
    }
}

#[cfg(target_os = "linux")]
fn peak_rss_mib() -> f64 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmHWM:") {
                let kib_str = rest.split_whitespace().next().unwrap_or("0");
                if let Ok(kib) = kib_str.parse::<f64>() {
                    return kib / 1024.0;
                }
            }
        }
    }
    0.0
}

#[cfg(target_os = "macos")]
fn peak_rss_mib() -> f64 {
    #[repr(C)]
    struct Rusage {
        ru_utime: [i64; 2],
        ru_stime: [i64; 2],
        ru_maxrss: i64,
        _pad: [i64; 13],
    }
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut usage = std::mem::MaybeUninit::<Rusage>::zeroed();
    let rc = unsafe { getrusage(0, usage.as_mut_ptr()) };
    if rc == 0 {
        let u = unsafe { usage.assume_init() };
        return (u.ru_maxrss as f64) / (1024.0 * 1024.0);
    }
    0.0
}

#[cfg(target_os = "windows")]
fn peak_rss_mib() -> f64 {
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut core::ffi::c_void,
            ppsmemcounters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let mut counters = std::mem::MaybeUninit::<ProcessMemoryCounters>::zeroed();
    let cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    unsafe {
        (*counters.as_mut_ptr()).cb = cb;
        let ok = K32GetProcessMemoryInfo(GetCurrentProcess(), counters.as_mut_ptr(), cb);
        if ok != 0 {
            let c = counters.assume_init();
            return (c.peak_working_set_size as f64) / (1024.0 * 1024.0);
        }
    }
    0.0
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn peak_rss_mib() -> f64 {
    0.0
}

async fn run_query_with_vars(db: &Surreal<Any>, sql: &str, vars: Option<&Json>) -> Result<Json> {
    let mut q = db.query(sql);
    if let Some(obj) = vars.and_then(|v| v.as_object()) {
        for (name, value) in obj {
            let bound = json_to_surreal_value(value)?;
            q = q.bind((name.clone(), bound));
        }
    }
    let mut response = q.await?;
    let count = response.num_statements();
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let value: Value = response.take(index)?;
        out.push(value.into_json_value());
    }
    Ok(Json::Array(out))
}

async fn query(db: &Surreal<Any>, req: &Json) -> Result<(u128, Json)> {
    let sql = req["sql"].as_str().ok_or_else(|| anyhow!("missing sql"))?;
    let started = Instant::now();
    let out = run_query_with_vars(db, sql, req.get("vars")).await?;
    Ok((started.elapsed().as_nanos(), out))
}

async fn batch_ingest(db: &Surreal<Any>, req: &Json) -> Result<(u128, Json)> {
    let nodes = req
        .get("nodes")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let edges = req
        .get("edges")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let started = Instant::now();

    for node_chunk in nodes.chunks(500) {
        let mut sql = String::from("BEGIN TRANSACTION;\n");
        let mut vars = serde_json::Map::new();
        for (idx, node) in node_chunk.iter().enumerate() {
            let id = node["id"]
                .as_str()
                .ok_or_else(|| anyhow!("node[{idx}] missing string 'id'"))?;
            let mut data = node
                .as_object()
                .ok_or_else(|| anyhow!("node[{idx}] must be an object"))?
                .clone();
            data.insert("logical_id".to_string(), Json::String(id.to_string()));
            let id_var = format!("nid_{idx}");
            let data_var = format!("ndata_{idx}");
            vars.insert(id_var.clone(), Json::String(id.to_string()));
            vars.insert(data_var.clone(), Json::Object(data));
            sql.push_str(&format!(
                "UPSERT type::record('node', ${id_var}) CONTENT ${data_var};\n"
            ));
        }
        sql.push_str("COMMIT TRANSACTION;");
        let _ = run_query_with_vars(db, &sql, Some(&Json::Object(vars))).await?;
    }

    // Each edge expands to 3 statements (2 LETs + 1 RELATE); 166 * 3 = 498 <= 500 statements.
    for edge_chunk in edges.chunks(166) {
        let mut sql = String::from("BEGIN TRANSACTION;\n");
        let mut vars = serde_json::Map::new();
        for (idx, edge) in edge_chunk.iter().enumerate() {
            let from_id = edge["from"]
                .as_str()
                .ok_or_else(|| anyhow!("edge[{idx}] missing string 'from'"))?;
            let to_id = edge["to"]
                .as_str()
                .ok_or_else(|| anyhow!("edge[{idx}] missing string 'to'"))?;
            let data = edge
                .as_object()
                .ok_or_else(|| anyhow!("edge[{idx}] must be an object"))?
                .clone();
            let from_var = format!("efrom_{idx}");
            let to_var = format!("eto_{idx}");
            let data_var = format!("edata_{idx}");
            vars.insert(from_var.clone(), Json::String(from_id.to_string()));
            vars.insert(to_var.clone(), Json::String(to_id.to_string()));
            vars.insert(data_var.clone(), Json::Object(data));
            sql.push_str(&format!(
                "LET $f_{idx} = type::record('node', ${from_var});\n\
                 LET $t_{idx} = type::record('node', ${to_var});\n\
                 RELATE $f_{idx}->relates->$t_{idx} CONTENT ${data_var};\n"
            ));
        }
        sql.push_str("COMMIT TRANSACTION;");
        let _ = run_query_with_vars(db, &sql, Some(&Json::Object(vars))).await?;
    }

    Ok((
        started.elapsed().as_nanos(),
        json!({
            "nodes_ingested": nodes.len(),
            "edges_ingested": edges.len(),
        }),
    ))
}

struct PropPredicate {
    key: String,
    op: String,
    value: Json,
}

fn parse_predicates(raw: Option<&Json>) -> Result<Vec<PropPredicate>> {
    let Some(arr) = raw.and_then(|v| v.as_array()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let key = item
            .get("key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("predicate[{idx}] missing string 'key'"))?
            .to_string();
        let op = item
            .get("op")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("predicate[{idx}] missing string 'op'"))?
            .to_string();
        let value = item
            .get("value")
            .cloned()
            .ok_or_else(|| anyhow!("predicate[{idx}] missing 'value'"))?;
        out.push(PropPredicate { key, op, value });
    }
    Ok(out)
}

fn lookup_prop<'a>(record: &'a Json, key: &str) -> Option<&'a Json> {
    record
        .get(key)
        .or_else(|| record.get("properties").and_then(|p| p.get(key)))
}

fn matches_predicate(record: &Json, pred: &PropPredicate) -> bool {
    let Some(actual) = lookup_prop(record, &pred.key) else {
        return false;
    };
    if let (Some(a), Some(b)) = (actual.as_f64(), pred.value.as_f64()) {
        return match pred.op.as_str() {
            "eq" => (a - b).abs() < f64::EPSILON,
            "ne" => (a - b).abs() >= f64::EPSILON,
            "lt" => a < b,
            "lte" => a <= b,
            "gt" => a > b,
            "gte" => a >= b,
            _ => false,
        };
    }
    if let (Some(a), Some(b)) = (actual.as_str(), pred.value.as_str()) {
        return match pred.op.as_str() {
            "eq" => a == b,
            "ne" => a != b,
            "lt" => a < b,
            "lte" => a <= b,
            "gt" => a > b,
            "gte" => a >= b,
            _ => false,
        };
    }
    if let (Some(a), Some(b)) = (actual.as_bool(), pred.value.as_bool()) {
        return match pred.op.as_str() {
            "eq" => a == b,
            "ne" => a != b,
            _ => false,
        };
    }
    match pred.op.as_str() {
        "eq" => actual == &pred.value,
        "ne" => actual != &pred.value,
        _ => false,
    }
}

fn matches_all_predicates(record: &Json, preds: &[PropPredicate]) -> bool {
    preds.iter().all(|p| matches_predicate(record, p))
}

struct ScopeCheck {
    matched: bool,
    missing_scope_defaulted: bool,
}

fn evaluate_scope(record: &Json, scope: Option<&str>) -> ScopeCheck {
    let Some(expected) = scope else {
        return ScopeCheck {
            matched: true,
            missing_scope_defaulted: false,
        };
    };
    match lookup_prop(record, "scope").and_then(|v| v.as_str()) {
        Some(actual) => ScopeCheck {
            matched: actual == expected,
            missing_scope_defaulted: false,
        },
        None => {
            let defaulted = expected == "default";
            ScopeCheck {
                matched: defaulted,
                missing_scope_defaulted: defaulted,
            }
        }
    }
}

fn extract_node_id(record: &Json) -> Option<String> {
    if let Some(lid) = record.get("logical_id").and_then(|v| v.as_str()) {
        return Some(lid.to_string());
    }
    if let Some(id_str) = record.get("id").and_then(|v| v.as_str()) {
        return Some(id_str.strip_prefix("node:").unwrap_or(id_str).to_string());
    }
    None
}

async fn graph_traverse(db: &Surreal<Any>, req: &Json) -> Result<(u128, Json)> {
    let seed_ids: Vec<String> = req
        .get("seed_ids")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("graph-traverse requires seed_ids array"))?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            v.as_str()
                .map(ToString::to_string)
                .ok_or_else(|| anyhow!("seed_ids[{i}] must be a string"))
        })
        .collect::<Result<Vec<_>>>()?;

    let hops = req.get("hops").and_then(|v| v.as_u64()).unwrap_or(1);
    if !(1..=3).contains(&hops) {
        return Err(anyhow!("hops must be between 1 and 3, got {hops}"));
    }

    let mode = req
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("world_time");
    if mode != "world_time" && mode != "transaction_time" {
        return Err(anyhow!("unsupported graph-traverse mode: {mode}"));
    }

    let as_of = req.get("as_of").filter(|v| !v.is_null());
    let version = req.get("version").filter(|v| !v.is_null());
    let scope = req
        .get("scope")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let edge_predicates = parse_predicates(req.get("edge_predicates"))?;
    let target_predicates = parse_predicates(req.get("target_predicates"))?;
    if mode == "transaction_time" && version.is_none() {
        return Err(anyhow!("transaction_time mode requires 'version'"));
    }

    let started = Instant::now();
    let mut visited_nodes: HashSet<String> = HashSet::new();
    let mut nodes_out: Vec<Json> = Vec::new();
    let mut edges_out: Vec<Json> = Vec::new();
    let mut paths_out: Vec<Vec<String>> = Vec::new();
    let mut raw_candidate_ids: Vec<String> = Vec::new();
    let mut post_filter_dropped_foreign_count: usize = 0;
    let mut missing_scope_defaulted_count: usize = 0;

    let mut queue: VecDeque<(String, u64, Vec<String>)> = VecDeque::new();
    for seed in &seed_ids {
        let mut vars = serde_json::Map::new();
        vars.insert("nid".to_string(), Json::String(seed.clone()));
        let sql = if mode == "transaction_time" {
            vars.insert("ver".to_string(), version.cloned().unwrap());
            "SELECT * FROM type::record('node', $nid) VERSION $ver;".to_string()
        } else if let Some(ts) = as_of {
            vars.insert("as_of".to_string(), ts.clone());
            "SELECT * FROM type::record('node', $nid) WHERE (valid_from == NONE OR valid_from <= $as_of) AND (valid_until == NONE OR valid_until > $as_of);".to_string()
        } else {
            "SELECT * FROM type::record('node', $nid);".to_string()
        };
        let res = run_query_with_vars(db, &sql, Some(&Json::Object(vars))).await?;
        if let Some(arr) = res.as_array().and_then(|a| a.first()).and_then(|v| v.as_array()) {
            for rec in arr {
                raw_candidate_ids.push(
                    extract_node_id(rec).unwrap_or_else(|| "__missing_node_id__".to_string()),
                );
                let sc = evaluate_scope(rec, scope);
                if sc.missing_scope_defaulted {
                    missing_scope_defaulted_count += 1;
                }
                if !sc.matched {
                    post_filter_dropped_foreign_count += 1;
                    continue;
                }
                if let Some(nid) = extract_node_id(rec)
                    && visited_nodes.insert(nid.clone())
                {
                    nodes_out.push(rec.clone());
                    let path = vec![nid.clone()];
                    paths_out.push(path.clone());
                    queue.push_back((nid, 0, path));
                }
            }
        }
    }

    while let Some((curr_id, depth, curr_path)) = queue.pop_front() {
        if depth >= hops {
            continue;
        }
        let mut vars = serde_json::Map::new();
        vars.insert("nid".to_string(), Json::String(curr_id.clone()));
        let edge_sql = if mode == "transaction_time" {
            vars.insert("ver".to_string(), version.cloned().unwrap());
            "SELECT * FROM relates WHERE in = type::record('node', $nid) VERSION $ver;".to_string()
        } else if let Some(ts) = as_of {
            vars.insert("as_of".to_string(), ts.clone());
            "SELECT * FROM relates WHERE in = type::record('node', $nid) AND (valid_from == NONE OR valid_from <= $as_of) AND (valid_until == NONE OR valid_until > $as_of);".to_string()
        } else {
            "SELECT * FROM relates WHERE in = type::record('node', $nid);".to_string()
        };
        let edge_res = run_query_with_vars(db, &edge_sql, Some(&Json::Object(vars))).await?;
        let Some(edge_rows) = edge_res
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.as_array())
        else {
            continue;
        };

        for edge in edge_rows {
            if !matches_all_predicates(edge, &edge_predicates) {
                continue;
            }
            let next_id = edge
                .get("to")
                .and_then(|v| v.as_str())
                .or_else(|| {
                    edge.get("out")
                        .and_then(|v| v.as_str())
                        .map(|s| s.strip_prefix("node:").unwrap_or(s))
                });
            let Some(next_id) = next_id.map(ToString::to_string) else {
                continue;
            };

            let mut nvars = serde_json::Map::new();
            nvars.insert("nid".to_string(), Json::String(next_id.clone()));
            let node_sql = if mode == "transaction_time" {
                nvars.insert("ver".to_string(), version.cloned().unwrap());
                "SELECT * FROM type::record('node', $nid) VERSION $ver;".to_string()
            } else if let Some(ts) = as_of {
                nvars.insert("as_of".to_string(), ts.clone());
                "SELECT * FROM type::record('node', $nid) WHERE (valid_from == NONE OR valid_from <= $as_of) AND (valid_until == NONE OR valid_until > $as_of);".to_string()
            } else {
                "SELECT * FROM type::record('node', $nid);".to_string()
            };
            let nres = run_query_with_vars(db, &node_sql, Some(&Json::Object(nvars))).await?;
            let Some(narr) = nres
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_array())
            else {
                continue;
            };
            if narr.is_empty() {
                continue;
            }
            for rec in narr {
                raw_candidate_ids.push(
                    extract_node_id(rec).unwrap_or_else(|| "__missing_node_id__".to_string()),
                );
                let sc = evaluate_scope(rec, scope);
                if sc.missing_scope_defaulted {
                    missing_scope_defaulted_count += 1;
                }
                if !sc.matched {
                    post_filter_dropped_foreign_count += 1;
                    continue;
                }
                edges_out.push(edge.clone());
                if visited_nodes.insert(next_id.clone()) {
                    let mut next_path = curr_path.clone();
                    next_path.push(next_id.clone());
                    if matches_all_predicates(rec, &target_predicates) {
                        nodes_out.push(rec.clone());
                        paths_out.push(next_path.clone());
                    }
                    queue.push_back((next_id.clone(), depth + 1, next_path));
                }
            }
        }
    }

    Ok((
        started.elapsed().as_nanos(),
        json!({
            "nodes": nodes_out,
            "edges": edges_out,
            "paths": paths_out,
            "raw_candidate_ids": raw_candidate_ids,
            "post_filter_dropped_foreign_count": post_filter_dropped_foreign_count,
            "missing_scope_defaulted_count": missing_scope_defaulted_count,
            "scope_observation_mode": "driver_post_filtered",
            "peak_rss_mib": peak_rss_mib(),
        }),
    ))
}

#[tokio::main]
async fn main() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut db: Option<Surreal<Any>> = None;
    for line in stdin.lock().lines() {
        let req: Json = serde_json::from_str(&line?)?;
        let reply = match req["op"].as_str() {
            Some("open") => {
                let endpoint = req["endpoint"].as_str().unwrap_or_default();
                let started = Instant::now();
                match connect(endpoint).await {
                    Ok(handle) => match handle.use_ns("bench").use_db("bench").await {
                        Ok(_) => {
                            db = Some(handle);
                            json!({"ok": true, "ns": started.elapsed().as_nanos(), "result": "3.3.0"})
                        }
                        Err(e) => json!({"ok": false, "error": e.to_string()}),
                    },
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            Some("query") => match db.as_ref() {
                Some(handle) => match query(handle, &req).await {
                    Ok((ns, result)) => json!({"ok": true, "ns": ns, "result": result}),
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                },
                None => json!({"ok": false, "error": "not open"}),
            },
            Some("batch_ingest") | Some("batch-ingest") => match db.as_ref() {
                Some(handle) => match batch_ingest(handle, &req).await {
                    Ok((ns, result)) => json!({"ok": true, "ns": ns, "result": result}),
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                },
                None => json!({"ok": false, "error": "not open"}),
            },
            Some("graph-traverse") | Some("graph_traverse") => match db.as_ref() {
                Some(handle) => match graph_traverse(handle, &req).await {
                    Ok((ns, result)) => json!({"ok": true, "ns": ns, "result": result}),
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                },
                None => json!({"ok": false, "error": "not open"}),
            },
            Some("stats") => json!({
                "ok": true,
                "ns": 0,
                "result": {"peak_rss_mib": peak_rss_mib()},
            }),
            Some("close") => {
                db = None;
                json!({
                    "ok": true,
                    "ns": 0,
                    "result": {"peak_rss_mib": peak_rss_mib()},
                })
            }
            _ => json!({"ok": false, "error": "unknown op"}),
        };
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "comp-surrealdb-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_json_to_surreal_value_types() {
        assert!(matches!(
            json_to_surreal_value(&json!(null)).unwrap(),
            Value::None
        ));
        assert!(matches!(
            json_to_surreal_value(&json!(true)).unwrap(),
            Value::Bool(true)
        ));
        assert!(matches!(
            json_to_surreal_value(&json!(42)).unwrap(),
            Value::Number(Number::Int(42))
        ));
        assert!(matches!(
            json_to_surreal_value(&json!(3.25)).unwrap(),
            Value::Number(Number::Float(_))
        ));
        assert!(matches!(
            json_to_surreal_value(&json!("hello")).unwrap(),
            Value::String(ref s) if s == "hello"
        ));
        assert!(matches!(
            json_to_surreal_value(&json!("2026-01-15T12:00:00Z")).unwrap(),
            Value::Datetime(_)
        ));
        assert!(matches!(
            json_to_surreal_value(&json!({"$datetime": "2026-01-15T12:00:00Z"})).unwrap(),
            Value::Datetime(_)
        ));
        assert!(matches!(
            json_to_surreal_value(&json!([1, "two", false])).unwrap(),
            Value::Array(_)
        ));
    }

    #[test]
    fn test_peak_rss_mib_positive() {
        #[cfg(target_os = "linux")]
        assert!(peak_rss_mib() > 0.0);
    }

    #[tokio::test]
    async fn test_world_time_valid_from_valid_until_rocksdb() {
        let dir = temp_db_dir("rocksdb-world");
        let endpoint = format!("rocksdb:{}", dir.display());
        let db = connect(&endpoint).await.unwrap();
        db.use_ns("bench").use_db("bench").await.unwrap();

        let ingest_req = json!({
            "op": "batch_ingest",
            "nodes": [
                {"id": "n1", "body": "seed node", "valid_from": 1, "valid_until": 100},
                {"id": "n2", "body": "hop1 node", "valid_from": 1, "valid_until": 20},
                {"id": "n3", "body": "hop2 node", "valid_from": 25, "valid_until": 100}
            ],
            "edges": [
                {"from": "n1", "to": "n2", "kind": "relates", "valid_from": 1, "valid_until": 20},
                {"from": "n1", "to": "n3", "kind": "relates", "valid_from": 25, "valid_until": 100}
            ]
        });
        let (_, ingest_res) = batch_ingest(&db, &ingest_req).await.unwrap();
        assert_eq!(ingest_res["nodes_ingested"], 3);
        assert_eq!(ingest_res["edges_ingested"], 2);

        let (_, res_t10) = graph_traverse(
            &db,
            &json!({"seed_ids": ["n1"], "hops": 2, "as_of": 10, "mode": "world_time"}),
        )
        .await
        .unwrap();
        let ids_t10: Vec<String> = res_t10["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(extract_node_id)
            .collect();
        assert_eq!(ids_t10, vec!["n1".to_string(), "n2".to_string()]);

        let (_, res_t30) = graph_traverse(
            &db,
            &json!({"seed_ids": ["n1"], "hops": 2, "as_of": 30, "mode": "world_time"}),
        )
        .await
        .unwrap();
        let ids_t30: Vec<String> = res_t30["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(extract_node_id)
            .collect();
        assert_eq!(ids_t30, vec!["n1".to_string(), "n3".to_string()]);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_transaction_time_version_surrealkv() {
        let dir = temp_db_dir("surrealkv-ver");
        let endpoint = format!("surrealkv://{}?versioned=true", dir.display());
        let db = connect(&endpoint).await.unwrap();
        db.use_ns("bench").use_db("bench").await.unwrap();

        let _ = batch_ingest(
            &db,
            &json!({
                "nodes": [
                    {"id": "n1", "body": "v1 root"},
                    {"id": "n2", "body": "v1 leaf"}
                ],
                "edges": [
                    {"from": "n1", "to": "n2", "kind": "relates"}
                ]
            }),
        )
        .await
        .unwrap();

        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let ts_v1_res = run_query_with_vars(&db, "RETURN time::now();", None)
            .await
            .unwrap();
        let ts_v1 = ts_v1_res[0].clone();
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;

        let _ = batch_ingest(
            &db,
            &json!({
                "nodes": [
                    {"id": "n1", "body": "v2 root"},
                    {"id": "n3", "body": "v2 leaf"}
                ],
                "edges": [
                    {"from": "n1", "to": "n3", "kind": "relates"}
                ]
            }),
        )
        .await
        .unwrap();

        let (_, res_v1) = graph_traverse(
            &db,
            &json!({
                "seed_ids": ["n1"],
                "hops": 2,
                "mode": "transaction_time",
                "version": ts_v1
            }),
        )
        .await
        .unwrap();
        let ids_v1: Vec<String> = res_v1["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(extract_node_id)
            .collect();
        assert_eq!(ids_v1, vec!["n1".to_string(), "n2".to_string()]);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_graph_traverse_scope_and_predicates() {
        let dir = temp_db_dir("rocksdb-preds");
        let endpoint = format!("rocksdb:{}", dir.display());
        let db = connect(&endpoint).await.unwrap();
        db.use_ns("bench").use_db("bench").await.unwrap();

        let ingest_req = json!({
            "op": "batch_ingest",
            "nodes": [
                {"id": "n1", "body": "seed", "scope": "s1"},
                {"id": "n2", "body": "match", "scope": "s1", "properties": {"role": "engineer", "rank": 5}},
                {"id": "n3", "body": "wrong_scope", "scope": "s2", "properties": {"role": "engineer", "rank": 5}},
                {"id": "n4", "body": "wrong_prop", "scope": "s1", "properties": {"role": "manager", "rank": 2}},
                {"id": "n5", "body": "edge_filtered", "scope": "s1", "properties": {"role": "engineer", "rank": 5}}
            ],
            "edges": [
                {"from": "n1", "to": "n2", "kind": "relates", "properties": {"weight": 10}},
                {"from": "n1", "to": "n3", "kind": "relates", "properties": {"weight": 10}},
                {"from": "n1", "to": "n4", "kind": "relates", "properties": {"weight": 10}},
                {"from": "n1", "to": "n5", "kind": "relates", "properties": {"weight": 1}}
            ]
        });
        let _ = batch_ingest(&db, &ingest_req).await.unwrap();

        let (_, res) = graph_traverse(
            &db,
            &json!({
                "seed_ids": ["n1"],
                "hops": 1,
                "scope": "s1",
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                "target_predicates": [{"key": "role", "op": "eq", "value": "engineer"}]
            }),
        )
        .await
        .unwrap();
        let ids: Vec<String> = res["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(extract_node_id)
            .collect();
        assert_eq!(ids, vec!["n1".to_string(), "n2".to_string()]);

        // Multi-hop (2-hop / 3-hop) traversal must traverse through intermediate nodes
        // that do not match target_predicates, and only filter output targets.
        let ingest_multihop = json!({
            "op": "batch_ingest",
            "nodes": [
                {"id": "m1", "body": "seed", "scope": "s1"},
                {"id": "m2", "body": "mid1", "scope": "s1", "properties": {"role": "manager"}},
                {"id": "m3", "body": "mid2", "scope": "s1", "properties": {"role": "analyst"}},
                {"id": "m4", "body": "target", "scope": "s1", "properties": {"role": "engineer"}}
            ],
            "edges": [
                {"from": "m1", "to": "m2", "kind": "relates", "properties": {"weight": 10}},
                {"from": "m2", "to": "m3", "kind": "relates", "properties": {"weight": 10}},
                {"from": "m3", "to": "m4", "kind": "relates", "properties": {"weight": 10}}
            ]
        });
        let _ = batch_ingest(&db, &ingest_multihop).await.unwrap();

        let (_, res3) = graph_traverse(
            &db,
            &json!({
                "seed_ids": ["m1"],
                "hops": 3,
                "scope": "s1",
                "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                "target_predicates": [{"key": "role", "op": "eq", "value": "engineer"}]
            }),
        )
        .await
        .unwrap();
        let ids3: Vec<String> = res3["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(extract_node_id)
            .collect();
        assert_eq!(ids3, vec!["m1".to_string(), "m4".to_string()]);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_batch_ingest_chunking_over_500() {
        let dir = temp_db_dir("rocksdb-chunk");
        let endpoint = format!("rocksdb:{}", dir.display());
        let db = connect(&endpoint).await.unwrap();
        db.use_ns("bench").use_db("bench").await.unwrap();

        let nodes: Vec<Json> = (0..650)
            .map(|i| json!({"id": format!("c{i}"), "body": format!("node {i}"), "scope": "bulk"}))
            .collect();
        let edges: Vec<Json> = (0..220)
            .map(|i| json!({"from": format!("c{i}"), "to": format!("c{}", i + 1), "kind": "relates"}))
            .collect();

        let (_, ingest_res) = batch_ingest(
            &db,
            &json!({"op": "batch_ingest", "nodes": nodes, "edges": edges}),
        )
        .await
        .unwrap();
        assert_eq!(ingest_res["nodes_ingested"], 650);
        assert_eq!(ingest_res["edges_ingested"], 220);

        let (_, res) = graph_traverse(
            &db,
            &json!({"seed_ids": ["c0"], "hops": 2, "scope": "bulk"}),
        )
        .await
        .unwrap();
        let ids: Vec<String> = res["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(extract_node_id)
            .collect();
        assert_eq!(ids, vec!["c0".to_string(), "c1".to_string(), "c2".to_string()]);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
