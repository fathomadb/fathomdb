//! Closed bounded `F3` property predicates for MCP `search` and `expand`
//! (`ADR-0.8.39 #111` §4.4, `seq-457`).
//!
//! Pure, I/O-free, and `rmcp`-free. Reuses the exact closed JSON wire grammar
//! of `fathomdb-engine/src/graph_expand/codec.rs` and mirrors all engine
//! validation bounds and `v2` canonical byte ordering fail-closed without
//! echoing caller data in error messages.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::mem::size_of;

use fathomdb_sdk::{PropertyComparisonOp, PropertyPredicate, PropertyValue};
use schemars::JsonSchema;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::error::ToolError;

/// Maximum raw item count in one `in` predicate list (checked before dedup).
pub(crate) const MAX_IN_LIST_CARDINALITY: usize = 64;
/// Maximum boolean group nesting depth (top-level implicit AND = depth `0`).
pub(crate) const MAX_PREDICATE_DEPTH: usize = 2;
/// Maximum raw branch count per `and` or `or` group (checked before dedup).
pub(crate) const MAX_GROUP_BRANCHES: usize = 8;
/// Maximum total leaf (`Compare` + `In`) terms across one expression tree.
pub(crate) const MAX_TOTAL_PREDICATE_TERMS: usize = 64;
/// Maximum total raw scalar bind values across all leaf terms in one expression.
pub(crate) const MAX_TOTAL_PREDICATE_BIND_VALUES: usize = 512;
/// Defense-in-depth maximum UTF-8 byte length for a predicate property key.
pub(crate) const MAX_PREDICATE_KEY_BYTES: usize = 65_536;
/// Stack-safety recursion cap during JSON deserialization before semantic depth checks.
const DESERIALIZE_MAX_DEPTH: usize = 16;

const GRAPH_CURSOR_PREDICATES_DOMAIN: &[u8] = b"fathomdb.mcp.graph-cursor-preds.v1\0";

/// Closed scalar comparison operator for `Compare` leaf predicates.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum CanonicalComparisonOp {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
}

impl CanonicalComparisonOp {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "eq" => Some(Self::Eq),
            "ne" => Some(Self::Ne),
            "lt" => Some(Self::Lt),
            "lte" => Some(Self::Lte),
            "gt" => Some(Self::Gt),
            "gte" => Some(Self::Gte),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::Gt => "gt",
            Self::Gte => "gte",
        }
    }

    const fn v2_byte(self) -> u8 {
        match self {
            Self::Eq => 1,
            Self::Ne => 2,
            Self::Lt => 3,
            Self::Lte => 4,
            Self::Gt => 5,
            Self::Gte => 6,
        }
    }

    const fn is_ordering(self) -> bool {
        matches!(self, Self::Lt | Self::Lte | Self::Gt | Self::Gte)
    }

    const fn to_sdk(self) -> PropertyComparisonOp {
        match self {
            Self::Eq => PropertyComparisonOp::Eq,
            Self::Ne => PropertyComparisonOp::Ne,
            Self::Lt => PropertyComparisonOp::Lt,
            Self::Lte => PropertyComparisonOp::Lte,
            Self::Gt => PropertyComparisonOp::Gt,
            Self::Gte => PropertyComparisonOp::Gte,
        }
    }
}

/// Raw deserialized scalar value prior to semantic validation and canonicalization.
#[derive(Clone, Debug, PartialEq)]
pub enum RawPropertyValue {
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

fn parse_raw_scalar_value(value: serde_json::Value) -> Result<RawPropertyValue, &'static str> {
    match value {
        serde_json::Value::String(s) => Ok(RawPropertyValue::String(s)),
        serde_json::Value::Bool(b) => Ok(RawPropertyValue::Bool(b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(RawPropertyValue::Int(i))
            } else if n.is_f64() {
                match n.as_f64() {
                    Some(f) if f.is_finite() => Ok(RawPropertyValue::Float(f)),
                    _ => Err("property predicate float value must be finite"),
                }
            } else {
                // Reject `u64 > i64::MAX` fail-closed instead of silently rounding to f64.
                Err("property predicate integer is out of signed 64-bit range")
            }
        }
        serde_json::Value::Null | serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            Err("property predicate scalar value must be a string, number, or boolean")
        }
    }
}

/// Closed wire argument for one `F3` property predicate node.
///
/// Matches `fathomdb-engine/src/graph_expand/codec.rs` (`PropertyPredicateWire`):
/// - Compare: `{"key": ..., "op": "eq"|"ne"|"lt"|"lte"|"gt"|"gte", "value": <scalar>}`
/// - In: `{"key": ..., "op": "in", "values": [<scalar>, ...]}`
/// - Group: `{"op": "and"|"or", "predicates": [<predicate>, ...]}`
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyPredicateArg {
    Compare { key: String, op: CanonicalComparisonOp, value: RawPropertyValue },
    In { key: String, values: Vec<RawPropertyValue> },
    And(Vec<PropertyPredicateArg>),
    Or(Vec<PropertyPredicateArg>),
}

fn parse_predicate_value(
    value: serde_json::Value,
    recursion_depth: usize,
) -> Result<PropertyPredicateArg, &'static str> {
    if recursion_depth > DESERIALIZE_MAX_DEPTH {
        return Err("property predicate group exceeds maximum nesting depth");
    }
    let serde_json::Value::Object(mut obj) = value else {
        return Err("property predicate must be a JSON object");
    };
    let Some(serde_json::Value::String(op_str)) = obj.remove("op") else {
        return Err("property predicate requires a string op");
    };
    match op_str.as_str() {
        "in" => {
            let Some(serde_json::Value::String(key)) = obj.remove("key") else {
                return Err("property `in` predicate requires a string key");
            };
            let Some(serde_json::Value::Array(raw_values)) = obj.remove("values") else {
                return Err("property `in` predicate requires a values array");
            };
            if !obj.is_empty() {
                return Err("unknown field in property `in` predicate");
            }
            let mut values = Vec::with_capacity(raw_values.len());
            for item in raw_values {
                values.push(parse_raw_scalar_value(item)?);
            }
            Ok(PropertyPredicateArg::In { key, values })
        }
        "and" | "or" => {
            let Some(serde_json::Value::Array(raw_children)) = obj.remove("predicates") else {
                return Err("property boolean group requires a predicates array");
            };
            if !obj.is_empty() {
                return Err("unknown field in property boolean group");
            }
            let mut children = Vec::with_capacity(raw_children.len());
            for child in raw_children {
                children.push(parse_predicate_value(child, recursion_depth + 1)?);
            }
            if op_str == "and" {
                Ok(PropertyPredicateArg::And(children))
            } else {
                Ok(PropertyPredicateArg::Or(children))
            }
        }
        other => {
            let Some(op) = CanonicalComparisonOp::parse(other) else {
                return Err("unknown property predicate operator");
            };
            let Some(serde_json::Value::String(key)) = obj.remove("key") else {
                return Err("property comparison predicate requires a string key");
            };
            let Some(raw_val) = obj.remove("value") else {
                return Err("property comparison predicate requires a value");
            };
            if !obj.is_empty() {
                return Err("unknown field in property comparison predicate");
            }
            let value = parse_raw_scalar_value(raw_val)?;
            Ok(PropertyPredicateArg::Compare { key, op, value })
        }
    }
}

impl<'de> Deserialize<'de> for PropertyPredicateArg {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct PredicateVisitor;

        impl<'de> Visitor<'de> for PredicateVisitor {
            type Value = PropertyPredicateArg;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a closed F3 property predicate object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut obj = serde_json::Map::new();
                while let Some((k, v)) = map.next_entry::<String, serde_json::Value>()? {
                    if obj.insert(k, v).is_some() {
                        return Err(de::Error::custom("duplicate key in property predicate"));
                    }
                }
                parse_predicate_value(serde_json::Value::Object(obj), 0).map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_map(PredicateVisitor)
    }
}

impl JsonSchema for PropertyPredicateArg {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("PropertyPredicate")
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let self_ref = generator.subschema_for::<Self>();
        schemars::json_schema!({
            "oneOf": [
                {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["key", "op", "value"],
                    "properties": {
                        "key": { "type": "string", "minLength": 1 },
                        "op": { "type": "string", "enum": ["eq", "ne", "lt", "lte", "gt", "gte"] },
                        "value": { "type": ["string", "number", "boolean"] }
                    }
                },
                {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["key", "op", "values"],
                    "properties": {
                        "key": { "type": "string", "minLength": 1 },
                        "op": { "type": "string", "const": "in" },
                        "values": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 64,
                            "items": { "type": ["string", "number", "boolean"] }
                        }
                    }
                },
                {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["op", "predicates"],
                    "properties": {
                        "op": { "type": "string", "enum": ["and", "or"] },
                        "predicates": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 8,
                            "items": self_ref
                        }
                    }
                }
            ]
        })
    }
}

/// Validated, canonicalized scalar property value.
///
/// `FloatBits` stores canonical finite `f64` IEEE-754 bits with `-0.0`
/// normalized to `+0.0` (`0.0_f64.to_bits()`), guaranteeing exact `Eq`/`Ord`
/// and keeping `Int(1)` JSON-distinct from `FloatBits(1.0_f64.to_bits())`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CanonicalPropertyValue {
    String(String),
    Int(i64),
    FloatBits(u64),
    Bool(bool),
}

impl CanonicalPropertyValue {
    #[must_use]
    const fn tag(&self) -> u8 {
        match self {
            Self::String(_) => 1,
            Self::Int(_) => 2,
            Self::FloatBits(_) => 3,
            Self::Bool(_) => 4,
        }
    }

    #[must_use]
    fn owned_heap_bytes(&self) -> usize {
        match self {
            Self::String(s) => s.capacity(),
            Self::Int(_) | Self::FloatBits(_) | Self::Bool(_) => 0,
        }
    }

    fn from_raw(raw: &RawPropertyValue) -> Result<Self, ToolError> {
        match raw {
            RawPropertyValue::String(s) => {
                if s.contains(['\0', '\x1e']) {
                    return Err(ToolError::bad_argument(
                        "property predicate string value must not contain NUL or \\x1e",
                    ));
                }
                Ok(Self::String(s.clone()))
            }
            RawPropertyValue::Int(i) => Ok(Self::Int(*i)),
            RawPropertyValue::Float(f) => {
                if !f.is_finite() {
                    return Err(ToolError::bad_argument(
                        "property predicate float value must be finite",
                    ));
                }
                let norm = if *f == 0.0 { 0.0_f64 } else { *f };
                Ok(Self::FloatBits(norm.to_bits()))
            }
            RawPropertyValue::Bool(b) => Ok(Self::Bool(*b)),
        }
    }

    fn to_sdk(&self) -> PropertyValue {
        match self {
            Self::String(s) => PropertyValue::String(s.clone()),
            Self::Int(i) => PropertyValue::Int(*i),
            Self::FloatBits(bits) => PropertyValue::Float(f64::from_bits(*bits)),
            Self::Bool(b) => PropertyValue::Bool(*b),
        }
    }
}

impl Ord for CanonicalPropertyValue {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::String(a), Self::String(b)) => a.as_bytes().cmp(b.as_bytes()),
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::FloatBits(a), Self::FloatBits(b)) => {
                f64::from_bits(*a).total_cmp(&f64::from_bits(*b))
            }
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            _ => self.tag().cmp(&other.tag()),
        }
    }
}

impl PartialOrd for CanonicalPropertyValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Serialize for CanonicalPropertyValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::String(s) => serializer.serialize_str(s),
            Self::Int(i) => serializer.serialize_i64(*i),
            Self::FloatBits(bits) => {
                let num = serde_json::Number::from_f64(f64::from_bits(*bits))
                    .ok_or_else(|| serde::ser::Error::custom("non-finite float"))?;
                num.serialize(serializer)
            }
            Self::Bool(b) => serializer.serialize_bool(*b),
        }
    }
}

/// Validated, canonically ordered `F3` property predicate node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CanonicalPropertyPredicate {
    Compare { key: String, op: CanonicalComparisonOp, value: CanonicalPropertyValue },
    In { key: String, values: Vec<CanonicalPropertyValue> },
    And(Vec<CanonicalPropertyPredicate>),
    Or(Vec<CanonicalPropertyPredicate>),
}

impl Serialize for CanonicalPropertyPredicate {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Compare { key, op, value } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("key", key)?;
                map.serialize_entry("op", op.as_str())?;
                map.serialize_entry("value", value)?;
                map.end()
            }
            Self::In { key, values } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("key", key)?;
                map.serialize_entry("op", "in")?;
                map.serialize_entry("values", values)?;
                map.end()
            }
            Self::And(predicates) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("op", "and")?;
                map.serialize_entry("predicates", predicates)?;
                map.end()
            }
            Self::Or(predicates) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("op", "or")?;
                map.serialize_entry("predicates", predicates)?;
                map.end()
            }
        }
    }
}

fn validate_key(key: &str) -> Result<(), ToolError> {
    if key.is_empty() || key.len() > MAX_PREDICATE_KEY_BYTES || key.contains(['\0', '\x1e']) {
        return Err(ToolError::bad_argument(
            "property predicate key must be non-empty, <= 65536 bytes, and contain no NUL or \\x1e",
        ));
    }
    Ok(())
}

fn encode_u32_be(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn encode_string_v2(out: &mut Vec<u8>, value: &str) {
    encode_u32_be(out, u32::try_from(value.len()).unwrap_or(u32::MAX));
    out.extend_from_slice(value.as_bytes());
}

fn encode_scalar_payload_v2(value: &CanonicalPropertyValue, out: &mut Vec<u8>) {
    match value {
        CanonicalPropertyValue::String(s) => encode_string_v2(out, s),
        CanonicalPropertyValue::Int(i) => out.extend_from_slice(&i.to_le_bytes()),
        CanonicalPropertyValue::FloatBits(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        CanonicalPropertyValue::Bool(b) => out.push(u8::from(*b)),
    }
}

/// Encode one canonical predicate node into unwrapped prefix-free `v2` bytes
/// (matching `fathomdb-engine/src/properties.rs::encode_predicate_node_v2`).
fn encode_predicate_node_v2(node: &CanonicalPropertyPredicate, out: &mut Vec<u8>) {
    match node {
        CanonicalPropertyPredicate::Compare { key, op, value } => {
            out.push(0x01);
            encode_string_v2(out, key);
            out.push(op.v2_byte());
            out.push(value.tag());
            encode_scalar_payload_v2(value, out);
        }
        CanonicalPropertyPredicate::In { key, values } => {
            out.push(0x02);
            encode_string_v2(out, key);
            let tag = values.first().map(CanonicalPropertyValue::tag).unwrap_or(0);
            out.push(tag);
            encode_u32_be(out, u32::try_from(values.len()).unwrap_or(u32::MAX));
            for val in values {
                encode_scalar_payload_v2(val, out);
            }
        }
        CanonicalPropertyPredicate::And(children) => {
            out.push(0x03);
            encode_predicate_list_v2(children, out);
        }
        CanonicalPropertyPredicate::Or(children) => {
            out.push(0x04);
            encode_predicate_list_v2(children, out);
        }
    }
}

fn encode_predicate_list_v2(predicates: &[CanonicalPropertyPredicate], out: &mut Vec<u8>) {
    let mut encoded: Vec<Vec<u8>> = predicates
        .iter()
        .map(|node| {
            let mut buf = Vec::new();
            encode_predicate_node_v2(node, &mut buf);
            buf
        })
        .collect();
    encoded.sort();
    encoded.dedup();
    encode_u32_be(out, u32::try_from(encoded.len()).unwrap_or(u32::MAX));
    for item in encoded {
        out.extend_from_slice(&item);
    }
}

fn canonicalize_sibling_nodes(
    nodes: Vec<CanonicalPropertyPredicate>,
) -> Vec<CanonicalPropertyPredicate> {
    let mut keyed: Vec<(Vec<u8>, CanonicalPropertyPredicate)> = nodes
        .into_iter()
        .map(|node| {
            let mut buf = Vec::new();
            encode_predicate_node_v2(&node, &mut buf);
            (buf, node)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.dedup_by(|a, b| a.0 == b.0);
    keyed.into_iter().map(|(_, node)| node).collect()
}

fn validate_and_canonicalize_node(
    arg: &PropertyPredicateArg,
    depth: usize,
    total_terms: &mut usize,
    total_binds: &mut usize,
) -> Result<CanonicalPropertyPredicate, ToolError> {
    match arg {
        PropertyPredicateArg::Compare { key, op, value } => {
            *total_terms += 1;
            if *total_terms > MAX_TOTAL_PREDICATE_TERMS {
                return Err(ToolError::bad_argument(
                    "property predicate expression exceeds maximum of 64 leaf terms",
                ));
            }
            *total_binds += 1;
            if *total_binds > MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err(ToolError::bad_argument(
                    "property predicate expression exceeds maximum of 512 bind values",
                ));
            }
            validate_key(key)?;
            let canonical_value = CanonicalPropertyValue::from_raw(value)?;
            if matches!(canonical_value, CanonicalPropertyValue::Bool(_)) && op.is_ordering() {
                return Err(ToolError::bad_argument(
                    "ordering operators (lt, lte, gt, gte) are invalid for boolean properties",
                ));
            }
            Ok(CanonicalPropertyPredicate::Compare {
                key: key.clone(),
                op: *op,
                value: canonical_value,
            })
        }
        PropertyPredicateArg::In { key, values } => {
            *total_terms += 1;
            if *total_terms > MAX_TOTAL_PREDICATE_TERMS {
                return Err(ToolError::bad_argument(
                    "property predicate expression exceeds maximum of 64 leaf terms",
                ));
            }
            validate_key(key)?;
            if values.is_empty() {
                return Err(ToolError::bad_argument(
                    "property `in` predicate values must be non-empty",
                ));
            }
            // Check raw cardinality BEFORE deduplication.
            if values.len() > MAX_IN_LIST_CARDINALITY {
                return Err(ToolError::bad_argument(
                    "property `in` predicate exceeds maximum cardinality of 64 items",
                ));
            }
            // Charge raw bind count BEFORE deduplication.
            *total_binds += values.len();
            if *total_binds > MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err(ToolError::bad_argument(
                    "property predicate expression exceeds maximum of 512 bind values",
                ));
            }
            let mut canonical_values = Vec::with_capacity(values.len());
            let mut expected_tag: Option<u8> = None;
            for raw in values {
                let cv = CanonicalPropertyValue::from_raw(raw)?;
                match expected_tag {
                    None => expected_tag = Some(cv.tag()),
                    Some(tag) if tag != cv.tag() => {
                        return Err(ToolError::bad_argument(
                            "property `in` predicate values must be homogeneous scalar types",
                        ));
                    }
                    Some(_) => {}
                }
                canonical_values.push(cv);
            }
            canonical_values.sort();
            canonical_values.dedup();
            Ok(CanonicalPropertyPredicate::In { key: key.clone(), values: canonical_values })
        }
        PropertyPredicateArg::And(children) | PropertyPredicateArg::Or(children) => {
            let next_depth = depth + 1;
            if next_depth > MAX_PREDICATE_DEPTH {
                return Err(ToolError::bad_argument(
                    "property predicate group exceeds maximum nesting depth of 2",
                ));
            }
            if children.is_empty() {
                return Err(ToolError::bad_argument(
                    "property predicate boolean group must be non-empty",
                ));
            }
            // Check raw branch count BEFORE deduplication.
            if children.len() > MAX_GROUP_BRANCHES {
                return Err(ToolError::bad_argument(
                    "property predicate boolean group exceeds maximum of 8 branches",
                ));
            }
            let mut canonical_children = Vec::with_capacity(children.len());
            for child in children {
                canonical_children.push(validate_and_canonicalize_node(
                    child,
                    next_depth,
                    total_terms,
                    total_binds,
                )?);
            }
            let canonical_children = canonicalize_sibling_nodes(canonical_children);
            if matches!(arg, PropertyPredicateArg::And(_)) {
                Ok(CanonicalPropertyPredicate::And(canonical_children))
            } else {
                Ok(CanonicalPropertyPredicate::Or(canonical_children))
            }
        }
    }
}

/// Validate and canonicalize a top-level list of `F3` property predicates
/// (implicit AND at depth `0`).
///
/// Enforces every bound fail-closed BEFORE store acquisition, never echoing
/// caller data into error messages.
pub(crate) fn validate_property_predicate_list(
    predicates: &[PropertyPredicateArg],
) -> Result<Vec<CanonicalPropertyPredicate>, ToolError> {
    if predicates.is_empty() {
        return Ok(Vec::new());
    }
    let mut total_terms = 0_usize;
    let mut total_binds = 0_usize;
    let mut out = Vec::with_capacity(predicates.len());
    for arg in predicates {
        out.push(validate_and_canonicalize_node(arg, 0, &mut total_terms, &mut total_binds)?);
    }
    Ok(canonicalize_sibling_nodes(out))
}

/// Convert canonical MCP property predicates 1:1 into `fathomdb_sdk::PropertyPredicate`.
#[must_use]
pub(crate) fn to_sdk_predicates(
    predicates: &[CanonicalPropertyPredicate],
) -> Vec<PropertyPredicate> {
    predicates.iter().map(to_sdk_node).collect()
}

fn to_sdk_node(node: &CanonicalPropertyPredicate) -> PropertyPredicate {
    match node {
        CanonicalPropertyPredicate::Compare { key, op, value } => {
            PropertyPredicate::compare(key.clone(), op.to_sdk(), value.to_sdk())
        }
        CanonicalPropertyPredicate::In { key, values } => PropertyPredicate::in_list(
            key.clone(),
            values.iter().map(CanonicalPropertyValue::to_sdk).collect(),
        ),
        CanonicalPropertyPredicate::And(children) => {
            PropertyPredicate::and(children.iter().map(to_sdk_node).collect())
        }
        CanonicalPropertyPredicate::Or(children) => {
            PropertyPredicate::or(children.iter().map(to_sdk_node).collect())
        }
    }
}

/// Domain-separated SHA-256 commitment over a canonical predicate list for
/// fixed-size `GraphCursorEntry` binding (`32 B`).
#[must_use]
pub(crate) fn canonical_predicates_sha256(predicates: &[CanonicalPropertyPredicate]) -> [u8; 32] {
    let mut bytes = Vec::new();
    encode_predicate_list_v2(predicates, &mut bytes);
    let mut hasher = Sha256::new();
    hasher.update(GRAPH_CURSOR_PREDICATES_DOMAIN);
    hasher.update(&bytes);
    hasher.finalize().into()
}

/// Recursive owned heap-byte accounting for one [`CanonicalPropertyPredicate`]
/// node (charged in `ledger::canonical_search_owned_bytes` under the `1 MiB` /
/// `16 MiB` grouped continuation envelopes).
#[must_use]
pub(crate) fn property_predicate_owned_bytes(pred: &CanonicalPropertyPredicate) -> usize {
    match pred {
        CanonicalPropertyPredicate::Compare { key, value, .. } => {
            key.capacity().saturating_add(value.owned_heap_bytes())
        }
        CanonicalPropertyPredicate::In { key, values } => {
            let mut bytes = key.capacity().saturating_add(
                values.capacity().saturating_mul(size_of::<CanonicalPropertyValue>()),
            );
            for v in values {
                bytes = bytes.saturating_add(v.owned_heap_bytes());
            }
            bytes
        }
        CanonicalPropertyPredicate::And(children) | CanonicalPropertyPredicate::Or(children) => {
            let mut bytes =
                children.capacity().saturating_mul(size_of::<CanonicalPropertyPredicate>());
            for child in children {
                bytes = bytes.saturating_add(property_predicate_owned_bytes(child));
            }
            bytes
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn parse_list(val: serde_json::Value) -> Result<Vec<CanonicalPropertyPredicate>, ToolError> {
        let args: Vec<PropertyPredicateArg> =
            serde_json::from_value(val).map_err(|_| ToolError::bad_argument("invalid"))?;
        validate_property_predicate_list(&args)
    }

    #[test]
    fn closed_deserialization_rejects_malformed_shapes_and_u64_overflow() {
        let bad_cases = [
            json!(null),
            json!([null]),
            json!([123]),
            json!([{"key": "a", "op": "eq", "value": "x", "extra": 1}]),
            json!([{"key": "a", "op": "in", "values": ["x"], "extra": 1}]),
            json!([{"op": "or", "predicates": [{"key": "a", "op": "eq", "value": 1}], "extra": 1}]),
            json!([{"key": "a", "op": "eq"}]),
            json!([{"op": "eq", "value": "x"}]),
            json!([{"key": "a", "op": "unknown", "value": "x"}]),
            json!([{"key": "a", "op": "eq", "value": null}]),
            json!([{"key": "a", "op": "eq", "value": [1, 2]}]),
            json!([{"key": "a", "op": "eq", "value": {"nested": true}}]),
            // u64 > i64::MAX (9223372036854775808) must fail closed, never round to f64
            json!([{"key": "a", "op": "eq", "value": 9223372036854775808_u64}]),
            json!([{"key": "a", "op": "eq", "value": u64::MAX}]),
            json!([{"key": "a", "op": "in", "values": [u64::MAX]}]),
            json!([{"key": "a", "op": "in", "values": [null]}]),
            json!([{"key": 123, "op": "eq", "value": "x"}]),
            json!([{"op": "and", "predicates": "not-array"}]),
        ];
        for case in bad_cases {
            assert!(
                serde_json::from_value::<Vec<PropertyPredicateArg>>(case.clone()).is_err(),
                "expected deserialization failure for {case}"
            );
        }
    }

    #[test]
    fn validation_enforces_all_f3_bounds_and_never_echoes_caller_sentinels() {
        const SENTINEL: &str = "SUPER_SECRET_SENTINEL_99123";
        // Bool ordering rejected
        for op in ["lt", "lte", "gt", "gte"] {
            let err = parse_list(json!([{"key": SENTINEL, "op": op, "value": true}])).unwrap_err();
            assert_eq!(err.code, "bad_argument");
            assert!(!err.message.contains(SENTINEL));
        }
        // Empty in / and / or rejected
        for bad in [
            json!([{"key": SENTINEL, "op": "in", "values": []}]),
            json!([{"op": "and", "predicates": []}]),
            json!([{"op": "or", "predicates": []}]),
        ] {
            let err = parse_list(bad).unwrap_err();
            assert_eq!(err.code, "bad_argument");
            assert!(!err.message.contains(SENTINEL));
        }
        // Heterogeneous `in` including Int(1) vs Float(1.0) rejected
        for bad in [
            json!([{"key": SENTINEL, "op": "in", "values": [1, 1.0]}]),
            json!([{"key": SENTINEL, "op": "in", "values": ["a", 1]}]),
            json!([{"key": SENTINEL, "op": "in", "values": [true, 1]}]),
            json!([{"key": SENTINEL, "op": "in", "values": ["true", true]}]),
        ] {
            let err = parse_list(bad).unwrap_err();
            assert_eq!(err.code, "bad_argument");
            assert!(!err.message.contains(SENTINEL));
        }
        // > 64 `in` items rejected RAW before dedup (even if all duplicates!)
        let dup65: Vec<&str> = vec![SENTINEL; 65];
        let err = parse_list(json!([{"key": "k", "op": "in", "values": dup65}])).unwrap_err();
        assert_eq!(err.code, "bad_argument");
        assert!(!err.message.contains(SENTINEL));
        // Exactly 64 items succeeds
        let ok64: Vec<i64> = (0..64).collect();
        assert!(parse_list(json!([{"key": "k", "op": "in", "values": ok64}])).is_ok());

        // > 8 group branches rejected RAW before dedup (even if all identical!)
        let dup9: Vec<serde_json::Value> =
            (0..9).map(|_| json!({"key": SENTINEL, "op": "eq", "value": "v"})).collect();
        for group_op in ["and", "or"] {
            let err = parse_list(json!([{"op": group_op, "predicates": dup9}])).unwrap_err();
            assert_eq!(err.code, "bad_argument");
            assert!(!err.message.contains(SENTINEL));
        }

        // Nesting depth 2 succeeds; depth 3 fails
        let depth2 = json!([{
            "op": "or",
            "predicates": [{
                "op": "and",
                "predicates": [{"key": "a", "op": "eq", "value": 1}]
            }]
        }]);
        assert!(parse_list(depth2).is_ok());
        let depth3 = json!([{
            "op": "or",
            "predicates": [{
                "op": "and",
                "predicates": [{
                    "op": "or",
                    "predicates": [{"key": SENTINEL, "op": "eq", "value": 1}]
                }]
            }]
        }]);
        let err = parse_list(depth3).unwrap_err();
        assert_eq!(err.code, "bad_argument");
        assert!(!err.message.contains(SENTINEL));

        // > 64 total leaf terms fails
        let leaves65: Vec<serde_json::Value> =
            (0..65).map(|i| json!({"key": format!("k{i}"), "op": "eq", "value": i})).collect();
        let err = parse_list(serde_json::Value::Array(leaves65)).unwrap_err();
        assert_eq!(err.code, "bad_argument");

        // > 512 raw bind values fails even if duplicates would collapse below 512
        let mut nine_ins = Vec::new();
        for i in 0..9 {
            let vals: Vec<&str> = vec!["dup"; 60]; // 9 * 60 = 540 > 512
            nine_ins.push(json!({"key": format!("k{i}"), "op": "in", "values": vals}));
        }
        let err = parse_list(serde_json::Value::Array(nine_ins)).unwrap_err();
        assert_eq!(err.code, "bad_argument");

        // Key / string guards: empty, NUL, \x1e, oversized key (> 65_536)
        let huge_key = "a".repeat(MAX_PREDICATE_KEY_BYTES + 1);
        for bad in [
            json!([{"key": "", "op": "eq", "value": SENTINEL}]),
            json!([{"key": format!("{SENTINEL}\0x"), "op": "eq", "value": "v"}]),
            json!([{"key": format!("{SENTINEL}\x1ex"), "op": "eq", "value": "v"}]),
            json!([{"key": huge_key, "op": "eq", "value": "v"}]),
            json!([{"key": "k", "op": "eq", "value": format!("{SENTINEL}\0v")}]),
            json!([{"key": "k", "op": "eq", "value": format!("{SENTINEL}\x1ev")}]),
            json!([{"key": "k", "op": "in", "values": [format!("{SENTINEL}\0v")]}]),
        ] {
            let err = parse_list(bad).unwrap_err();
            assert_eq!(err.code, "bad_argument");
            assert!(!err.message.contains(SENTINEL));
        }

        // Non-finite float rejected via direct arg construction
        let nan_arg = PropertyPredicateArg::Compare {
            key: SENTINEL.into(),
            op: CanonicalComparisonOp::Eq,
            value: RawPropertyValue::Float(f64::NAN),
        };
        let err = validate_property_predicate_list(&[nan_arg]).unwrap_err();
        assert_eq!(err.code, "bad_argument");
        assert!(!err.message.contains(SENTINEL));
    }

    #[test]
    fn canonicalization_equates_reordered_and_neg_zero_while_separating_distinct_trees() {
        let a = parse_list(json!([
            {"key": "tag", "op": "in", "values": ["b", "a", "b"]},
            {"key": "score", "op": "eq", "value": -0.0}
        ]))
        .unwrap();
        let b = parse_list(json!([
            {"key": "score", "op": "eq", "value": 0.0},
            {"key": "tag", "op": "in", "values": ["a", "b"]}
        ]))
        .unwrap();
        assert_eq!(a, b);
        assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
        assert_eq!(canonical_predicates_sha256(&a), canonical_predicates_sha256(&b));

        // Reordered OR branches yield identical JSON & SHA-256
        let or1 = parse_list(json!([{
            "op": "or",
            "predicates": [
                {"key": "k", "op": "eq", "value": 2},
                {"key": "k", "op": "eq", "value": 1}
            ]
        }]))
        .unwrap();
        let or2 = parse_list(json!([{
            "op": "or",
            "predicates": [
                {"key": "k", "op": "eq", "value": 1},
                {"key": "k", "op": "eq", "value": 2},
                {"key": "k", "op": "eq", "value": 1}
            ]
        }]))
        .unwrap();
        assert_eq!(or1, or2);
        assert_eq!(canonical_predicates_sha256(&or1), canonical_predicates_sha256(&or2));

        // Distinct trees produce distinct hashes and JSON
        let and_tree = parse_list(json!([{
            "op": "and",
            "predicates": [
                {"key": "k", "op": "eq", "value": 1},
                {"key": "k", "op": "eq", "value": 2}
            ]
        }]))
        .unwrap();
        assert_ne!(canonical_predicates_sha256(&or1), canonical_predicates_sha256(&and_tree));

        let int_one = parse_list(json!([{"key": "k", "op": "eq", "value": 1}])).unwrap();
        let float_one = parse_list(json!([{"key": "k", "op": "eq", "value": 1.0}])).unwrap();
        assert_ne!(int_one, float_one);
        assert_ne!(
            serde_json::to_string(&int_one).unwrap(),
            serde_json::to_string(&float_one).unwrap()
        );
        assert_ne!(canonical_predicates_sha256(&int_one), canonical_predicates_sha256(&float_one));

        let eq_v = parse_list(json!([{"key": "k", "op": "eq", "value": "v"}])).unwrap();
        let in_v = parse_list(json!([{"key": "k", "op": "in", "values": ["v"]}])).unwrap();
        assert_ne!(canonical_predicates_sha256(&eq_v), canonical_predicates_sha256(&in_v));
    }

    #[test]
    fn json_schema_compiles_draft_2020_12_and_validates_closed_variants() {
        let root_schema = schemars::schema_for!(Vec<PropertyPredicateArg>);
        let schema_val = serde_json::to_value(&root_schema).unwrap();
        let compiled = jsonschema::JSONSchema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .compile(&schema_val)
            .expect("PropertyPredicate Draft 2020-12 schema must compile");

        assert!(compiled.is_valid(&json!([])));
        assert!(compiled.is_valid(&json!([
            {"key": "tier", "op": "eq", "value": "gold"},
            {"key": "rank", "op": "in", "values": [1, 2, 3]},
            {"op": "or", "predicates": [
                {"key": "active", "op": "eq", "value": true},
                {"op": "and", "predicates": [{"key": "score", "op": "gte", "value": 1.5}]}
            ]}
        ])));
        assert!(!compiled.is_valid(&json!(null)));
        assert!(!compiled.is_valid(&json!([{"key": "a", "op": "eq", "value": 1, "extra": true}])));
        assert!(!compiled.is_valid(&json!([{"key": "a", "op": "like", "value": "x"}])));
        assert!(!compiled.is_valid(&json!([{"key": "a", "op": "in", "values": []}])));
        assert!(!compiled.is_valid(&json!([{"op": "or", "predicates": []}])));
        assert!(!compiled.is_valid(&json!([{"key": "a", "op": "eq", "value": null}])));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn in_list_permutation_and_duplication_preserves_canonical_json_and_sha256(
            vals in proptest::collection::vec("[a-z0-9_-]{1,12}", 1..=16),
        ) {
            let mut rev = vals.clone();
            rev.reverse();
            let a = parse_list(json!([{"key": "tag", "op": "in", "values": vals}])).unwrap();
            let b = parse_list(json!([{"key": "tag", "op": "in", "values": rev}])).unwrap();
            prop_assert_eq!(&a, &b);
            prop_assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
            prop_assert_eq!(canonical_predicates_sha256(&a), canonical_predicates_sha256(&b));
            // Round-trip through canonical JSON back through PropertyPredicateArg
            let serialized = serde_json::to_value(&a).unwrap();
            let roundtripped = parse_list(serialized).unwrap();
            prop_assert_eq!(&a, &roundtripped);
        }

        #[test]
        fn top_level_predicate_order_invariance_holds(
            k1 in "[a-z]{1,8}",
            k2 in "[a-z]{1,8}",
            v1 in -1000_i64..1000,
            v2 in -1000_i64..1000,
        ) {
            let p1 = json!({"key": k1, "op": "eq", "value": v1});
            let p2 = json!({"key": k2, "op": "ne", "value": v2});
            let a = parse_list(json!([p1, p2])).unwrap();
            let b = parse_list(json!([p2, p1])).unwrap();
            prop_assert_eq!(&a, &b);
            prop_assert_eq!(canonical_predicates_sha256(&a), canonical_predicates_sha256(&b));
        }
    }
}
