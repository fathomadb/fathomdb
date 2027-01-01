use fathomdb_engine::{
    PropertyComparisonOp, PropertyPredicate, PropertyValue, MAX_GROUP_BRANCHES,
    MAX_IN_LIST_CARDINALITY, MAX_OR_BRANCHES, MAX_PREDICATE_DEPTH, MAX_TOTAL_PREDICATE_BIND_VALUES,
    MAX_TOTAL_PREDICATE_TERMS,
};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};
use sha2::{Digest, Sha256};

const MAX_KEY_BYTES: usize = 4096;
const MAX_STRING_BYTES: usize = 4096;
const MAX_PREDICATE_LIST_JSON_BYTES: usize = 65_536;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum PredicateWire {
    Compare(CompareWire),
    In(InWire),
    Group(GroupWire),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompareWire {
    pub(crate) key: String,
    pub(crate) op: String,
    pub(crate) value: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InWire {
    pub(crate) key: String,
    pub(crate) op: String,
    pub(crate) values: Vec<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GroupWire {
    pub(crate) op: String,
    pub(crate) predicates: Vec<PredicateWire>,
}

pub(crate) fn is_valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_BYTES && !key.contains(['\0', '\x1e'])
}

fn is_valid_string(value: &str) -> bool {
    value.len() <= MAX_STRING_BYTES && !value.contains(['\0', '\x1e'])
}

fn normalize_finite_f64(value: f64) -> Option<f64> {
    if !value.is_finite() {
        None
    } else if value == 0.0 {
        Some(0.0)
    } else {
        Some(value)
    }
}

fn value_variant_tag(value: &PropertyValue) -> u8 {
    match value {
        PropertyValue::String(_) => 1,
        PropertyValue::Int(_) => 2,
        PropertyValue::Float(_) => 3,
        PropertyValue::Bool(_) => 4,
    }
}

fn parse_scalar(value: &Value) -> Result<PropertyValue, &'static str> {
    match value {
        Value::String(s) => {
            if !is_valid_string(s) {
                return Err("invalid_range");
            }
            Ok(PropertyValue::String(s.clone()))
        }
        Value::Bool(b) => Ok(PropertyValue::Bool(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(PropertyValue::Int(i))
            } else if n.is_u64() {
                // Reject unsigned integers exceeding i64::MAX rather than silently
                // coercing to imprecise f64.
                Err("invalid_range")
            } else if let Some(f) = n.as_f64() {
                let norm = normalize_finite_f64(f).ok_or("invalid_range")?;
                Ok(PropertyValue::Float(norm))
            } else {
                Err("invalid_range")
            }
        }
        Value::Null | Value::Array(_) | Value::Object(_) => Err("invalid_range"),
    }
}

fn parse_node(
    wire: &PredicateWire,
    depth: usize,
    total_terms: &mut usize,
    total_binds: &mut usize,
) -> Result<PropertyPredicate, &'static str> {
    match wire {
        PredicateWire::Compare(c) => {
            *total_terms += 1;
            if *total_terms > MAX_TOTAL_PREDICATE_TERMS {
                return Err("invalid_range");
            }
            *total_binds += 1;
            if *total_binds > MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err("invalid_range");
            }
            if !is_valid_key(&c.key) {
                return Err("invalid_range");
            }
            let op = PropertyComparisonOp::parse(&c.op).ok_or("invalid_range")?;
            let value = parse_scalar(&c.value)?;
            if matches!(value, PropertyValue::Bool(_))
                && matches!(
                    op,
                    PropertyComparisonOp::Lt
                        | PropertyComparisonOp::Lte
                        | PropertyComparisonOp::Gt
                        | PropertyComparisonOp::Gte
                )
            {
                return Err("invalid_range");
            }
            Ok(PropertyPredicate::Compare { key: c.key.clone(), op, value })
        }
        PredicateWire::In(i) => {
            *total_terms += 1;
            if *total_terms > MAX_TOTAL_PREDICATE_TERMS {
                return Err("invalid_range");
            }
            if i.op != "in" || !is_valid_key(&i.key) {
                return Err("invalid_range");
            }
            if i.values.is_empty() || i.values.len() > MAX_IN_LIST_CARDINALITY {
                return Err("invalid_range");
            }
            *total_binds += i.values.len();
            if *total_binds > MAX_TOTAL_PREDICATE_BIND_VALUES {
                return Err("invalid_range");
            }
            let mut parsed = Vec::with_capacity(i.values.len());
            for raw in &i.values {
                parsed.push(parse_scalar(raw)?);
            }
            let first_tag = value_variant_tag(&parsed[0]);
            if parsed.iter().any(|v| value_variant_tag(v) != first_tag) {
                return Err("invalid_range");
            }
            Ok(PropertyPredicate::In { key: i.key.clone(), values: parsed })
        }
        PredicateWire::Group(g) => {
            let next_depth = depth + 1;
            if next_depth > MAX_PREDICATE_DEPTH {
                return Err("invalid_range");
            }
            if g.predicates.is_empty() {
                return Err("invalid_range");
            }
            let max_branches = match g.op.as_str() {
                "or" => MAX_OR_BRANCHES,
                "and" => MAX_GROUP_BRANCHES,
                _ => return Err("invalid_range"),
            };
            if g.predicates.len() > max_branches {
                return Err("invalid_range");
            }
            let mut children = Vec::with_capacity(g.predicates.len());
            for child in &g.predicates {
                children.push(parse_node(child, next_depth, total_terms, total_binds)?);
            }
            match g.op.as_str() {
                "and" => Ok(PropertyPredicate::And(children)),
                "or" => Ok(PropertyPredicate::Or(children)),
                _ => Err("invalid_range"),
            }
        }
    }
}

pub(crate) fn parse_predicates(
    list: &[PredicateWire],
) -> Result<Vec<PropertyPredicate>, &'static str> {
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let serialized = serde_json::to_vec(list).map_err(|_| "invalid_range")?;
    if serialized.len() > MAX_PREDICATE_LIST_JSON_BYTES {
        return Err("invalid_range");
    }
    let mut total_terms = 0usize;
    let mut total_binds = 0usize;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        out.push(parse_node(item, 0, &mut total_terms, &mut total_binds)?);
    }
    Ok(out)
}

fn scalar_to_json(value: &PropertyValue) -> Value {
    match value {
        PropertyValue::String(s) => Value::String(s.clone()),
        PropertyValue::Int(i) => Value::Number(Number::from(*i)),
        PropertyValue::Float(f) => {
            let norm = normalize_finite_f64(*f).unwrap_or(0.0);
            Number::from_f64(norm).map(Value::Number).unwrap_or(Value::Null)
        }
        PropertyValue::Bool(b) => Value::Bool(*b),
    }
}

fn node_to_wire(pred: &PropertyPredicate) -> PredicateWire {
    match pred {
        PropertyPredicate::Compare { key, op, value } => PredicateWire::Compare(CompareWire {
            key: key.clone(),
            op: op.as_str().to_string(),
            value: scalar_to_json(value),
        }),
        PropertyPredicate::In { key, values } => PredicateWire::In(InWire {
            key: key.clone(),
            op: "in".to_string(),
            values: values.iter().map(scalar_to_json).collect(),
        }),
        PropertyPredicate::And(children) => PredicateWire::Group(GroupWire {
            op: "and".to_string(),
            predicates: children.iter().map(node_to_wire).collect(),
        }),
        PropertyPredicate::Or(children) => PredicateWire::Group(GroupWire {
            op: "or".to_string(),
            predicates: children.iter().map(node_to_wire).collect(),
        }),
    }
}

pub(crate) fn to_wire(predicates: &[PropertyPredicate]) -> Vec<PredicateWire> {
    predicates.iter().map(node_to_wire).collect()
}

fn hash_bytes(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn hash_scalar(hasher: &mut Sha256, value: &PropertyValue) {
    hasher.update([value_variant_tag(value)]);
    match value {
        PropertyValue::String(s) => hash_bytes(hasher, s.as_bytes()),
        PropertyValue::Int(i) => hasher.update(i.to_be_bytes()),
        PropertyValue::Float(f) => {
            let norm = normalize_finite_f64(*f).unwrap_or(0.0);
            hasher.update(norm.to_bits().to_be_bytes());
        }
        PropertyValue::Bool(b) => hasher.update([u8::from(*b)]),
    }
}

fn hash_node(hasher: &mut Sha256, pred: &PropertyPredicate) {
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            hasher.update([1u8]);
            hash_bytes(hasher, key.as_bytes());
            hash_bytes(hasher, op.as_str().as_bytes());
            hash_scalar(hasher, value);
        }
        PropertyPredicate::In { key, values } => {
            hasher.update([2u8]);
            hash_bytes(hasher, key.as_bytes());
            hasher.update((values.len() as u64).to_be_bytes());
            for v in values {
                hash_scalar(hasher, v);
            }
        }
        PropertyPredicate::And(children) => {
            hasher.update([3u8]);
            hasher.update((children.len() as u64).to_be_bytes());
            for child in children {
                hash_node(hasher, child);
            }
        }
        PropertyPredicate::Or(children) => {
            hasher.update([4u8]);
            hasher.update((children.len() as u64).to_be_bytes());
            for child in children {
                hash_node(hasher, child);
            }
        }
    }
}

pub(crate) fn hash_predicates(hasher: &mut Sha256, predicates: &[PropertyPredicate]) {
    hasher.update((predicates.len() as u64).to_be_bytes());
    for pred in predicates {
        hash_node(hasher, pred);
    }
}

fn apply_ordering(ord: std::cmp::Ordering, op: PropertyComparisonOp) -> bool {
    use std::cmp::Ordering;
    match op {
        PropertyComparisonOp::Eq => ord == Ordering::Equal,
        PropertyComparisonOp::Ne => ord != Ordering::Equal,
        PropertyComparisonOp::Lt => ord == Ordering::Less,
        PropertyComparisonOp::Lte => ord != Ordering::Greater,
        PropertyComparisonOp::Gt => ord == Ordering::Greater,
        PropertyComparisonOp::Gte => ord != Ordering::Less,
    }
}

fn cmp_i64_f64(i: i64, f: f64) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    if !f.is_finite() {
        return None;
    }
    const TWO_POW_63_F64: f64 = 9_223_372_036_854_775_808.0;
    if f >= TWO_POW_63_F64 {
        return Some(Ordering::Less);
    }
    if f < -TWO_POW_63_F64 {
        return Some(Ordering::Greater);
    }
    if f == -TWO_POW_63_F64 {
        return Some(i.cmp(&i64::MIN));
    }
    let trunc = f.trunc();
    let t = trunc as i64;
    if f == trunc {
        Some(i.cmp(&t))
    } else if f > trunc {
        Some(if i <= t { Ordering::Less } else { Ordering::Greater })
    } else {
        Some(if i < t { Ordering::Less } else { Ordering::Greater })
    }
}

pub(crate) fn eval_property_value(
    lhs: Option<&PropertyValue>,
    op: PropertyComparisonOp,
    rhs: &PropertyValue,
) -> bool {
    let Some(lhs) = lhs else {
        return false;
    };
    match (lhs, rhs) {
        (PropertyValue::String(a), PropertyValue::String(b)) => apply_ordering(a.cmp(b), op),
        (PropertyValue::Bool(a), PropertyValue::Bool(b)) => match op {
            PropertyComparisonOp::Eq => a == b,
            PropertyComparisonOp::Ne => a != b,
            PropertyComparisonOp::Lt
            | PropertyComparisonOp::Lte
            | PropertyComparisonOp::Gt
            | PropertyComparisonOp::Gte => false,
        },
        (PropertyValue::Int(a), PropertyValue::Int(b)) => apply_ordering(a.cmp(b), op),
        (PropertyValue::Float(a), PropertyValue::Float(b)) => {
            if !a.is_finite() || !b.is_finite() {
                false
            } else {
                a.partial_cmp(b).is_some_and(|ord| apply_ordering(ord, op))
            }
        }
        (PropertyValue::Int(i), PropertyValue::Float(f)) => {
            cmp_i64_f64(*i, *f).is_some_and(|ord| apply_ordering(ord, op))
        }
        (PropertyValue::Float(f), PropertyValue::Int(i)) => cmp_i64_f64(*i, *f)
            .map(std::cmp::Ordering::reverse)
            .is_some_and(|ord| apply_ordering(ord, op)),
        _ => false,
    }
}

pub(crate) fn eval_property_predicate(
    props: &std::collections::BTreeMap<String, PropertyValue>,
    pred: &PropertyPredicate,
) -> bool {
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            eval_property_value(props.get(key), *op, value)
        }
        PropertyPredicate::In { key, values } => {
            let Some(lhs) = props.get(key) else {
                return false;
            };
            values.iter().any(|rhs| eval_property_value(Some(lhs), PropertyComparisonOp::Eq, rhs))
        }
        PropertyPredicate::And(children) => {
            !children.is_empty() && children.iter().all(|c| eval_property_predicate(props, c))
        }
        PropertyPredicate::Or(children) => {
            children.iter().any(|c| eval_property_predicate(props, c))
        }
    }
}
