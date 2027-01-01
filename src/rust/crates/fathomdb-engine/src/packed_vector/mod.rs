//! Path A packed-BLOB SQLite vector storage primitives (`ADR-0.8.36`).
//!
//! Stores 1-bit binary codes, pre-KNN eligibility metadata, optional sibling
//! chunk-packed SQ8 codes (`_fathomdb_vector_chunk_sq8`, `TC-1664aac6`), and
//! dynamic `Filterable` attributes (`_fathomdb_vector_chunk_attrs`) in normal
//! SQLite tables alongside `_fathomdb_embedder_profiles`, `_fathomdb_vector_row_loc`,
//! and `_fathomdb_vector_f32`.
//!
//! All distance and quantization math delegates to `fathomdb-vector-simd` so
//! `fathomdb-engine` carries zero `#[cfg(target_arch)]` or `unsafe` SIMD code.

pub(crate) mod grouped;

use fathomdb_vector_simd::{
    cosine_distance_f32_le_bytes, hamming_distance, l2_distance_f32_le_bytes, l2_distance_sq8_blob,
    quantize_binary_centered_f32, quantize_binary_f32, quantize_sq8,
};
use rusqlite::{Connection, OptionalExtension, Transaction};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fmt;

pub(crate) const DEFAULT_CHUNK_ROWS: usize = 256;
pub(crate) const MAX_INTEGRITY_WORK_UNITS: usize = 10_000;

/// Schema-41 Path A vector tables DDL, single-sourced from `fathomdb-schema`.
pub(crate) const PATH_A_TABLES_DDL: &str = fathomdb_schema::PATH_A_VECTOR_TABLES_SQL;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum QuantMode {
    #[default]
    Bin1F32,
    Bin1Sq8F32,
}

impl QuantMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bin1F32 => "bin1_f32",
            Self::Bin1Sq8F32 => "bin1_sq8_f32",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self, PackedVecError> {
        match s {
            "bin1_f32" => Ok(Self::Bin1F32),
            "bin1_sq8_f32" => Ok(Self::Bin1Sq8F32),
            other => Err(PackedVecError::CorruptMeta(format!("unknown quant_mode {other:?}"))),
        }
    }
}

#[derive(Debug)]
pub(crate) enum PackedVecError {
    InvalidDimension(usize),
    InvalidInput(String),
    NonFiniteInput { index: usize, value: f32 },
    DimensionMismatch { expected: usize, actual: usize },
    DuplicateRowId(i64),
    NotFound(i64),
    CorruptMeta(String),
    CorruptChunk { chunk_id: i64, reason: String },
    CorruptEmbedding { rowid: i64, reason: String },
    Sqlite(rusqlite::Error),
}

impl fmt::Display for PackedVecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimension(d) => write!(f, "invalid vector dimension {d}"),
            Self::InvalidInput(msg) => write!(f, "invalid vector input: {msg}"),
            Self::NonFiniteInput { index, value } => {
                write!(f, "non-finite float at index {index}: {value}")
            }
            Self::DimensionMismatch { expected, actual } => {
                write!(f, "vector dimension mismatch: expected {expected}, got {actual}")
            }
            Self::DuplicateRowId(id) => write!(f, "duplicate rowid in batch: {id}"),
            Self::NotFound(id) => write!(f, "vector rowid not found: {id}"),
            Self::CorruptMeta(msg) => write!(f, "corrupt vector metadata: {msg}"),
            Self::CorruptChunk { chunk_id, reason } => {
                write!(f, "corrupt vector chunk {chunk_id}: {reason}")
            }
            Self::CorruptEmbedding { rowid, reason } => {
                write!(f, "corrupt vector embedding rowid={rowid}: {reason}")
            }
            Self::Sqlite(err) => write!(f, "sqlite error: {err}"),
        }
    }
}

impl std::error::Error for PackedVecError {}

impl From<rusqlite::Error> for PackedVecError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

impl From<rusqlite::types::FromSqlError> for PackedVecError {
    fn from(err: rusqlite::types::FromSqlError) -> Self {
        Self::Sqlite(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            Box::new(err),
        ))
    }
}

/// Phase-1 Hamming candidate.
///
/// `Ord`/`Eq` compare strictly `(dist, rowid)` so Phase-1 tie-breaking is
/// deterministic and independent of physical chunk layout, while carrying
/// `(chunk_id, slot, chunk_row_count)` for chunk-grouped `_fathomdb_vector_chunk_sq8`
/// Phase-2 rerank without per-rowid `_fathomdb_vector_row_loc` probes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BitCandidate {
    pub(crate) dist: u32,
    pub(crate) rowid: i64,
    pub(crate) chunk_id: i64,
    pub(crate) slot: usize,
    pub(crate) chunk_row_count: usize,
}

impl PartialEq for BitCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.dist == other.dist && self.rowid == other.rowid
    }
}

impl Eq for BitCandidate {}

impl Ord for BitCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.dist.cmp(&other.dist).then_with(|| self.rowid.cmp(&other.rowid))
    }
}

impl PartialOrd for BitCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PackedAttrOp<'a> {
    /// Slot must be present and byte-equal to the given encoded value.
    Eq(&'a str),
    /// Slot must be present, start with `required_prefix` (e.g., `"\u{1}"` for `String`),
    /// and NOT be byte-equal to `excluded_value`.
    NeWithPrefix { required_prefix: &'a str, excluded_value: &'a str },
    /// Slot must be present and byte-equal to one of the given encoded values.
    InSet(&'a [&'a str]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PackedAttrPredicate<'a> {
    pub(crate) key: &'a str,
    pub(crate) op: PackedAttrOp<'a>,
}

impl<'a> PackedAttrPredicate<'a> {
    pub(crate) const fn eq(key: &'a str, value: &'a str) -> Self {
        Self { key, op: PackedAttrOp::Eq(value) }
    }

    pub(crate) const fn ne_with_prefix(
        key: &'a str,
        required_prefix: &'a str,
        excluded_value: &'a str,
    ) -> Self {
        Self { key, op: PackedAttrOp::NeWithPrefix { required_prefix, excluded_value } }
    }

    pub(crate) const fn in_set(key: &'a str, values: &'a [&'a str]) -> Self {
        Self { key, op: PackedAttrOp::InSet(values) }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PackedSearchFilter<'a> {
    pub(crate) scopes: Option<&'a [&'a str]>,
    pub(crate) kind: Option<&'a str>,
    pub(crate) source_type: Option<&'a str>,
    pub(crate) status: Option<&'a str>,
    pub(crate) attr_predicates: &'a [PackedAttrPredicate<'a>],
    pub(crate) edge_now: i64,
    pub(crate) include_out_of_window: bool,
    pub(crate) include_inactive: bool,
    pub(crate) include_superseded: bool,
    pub(crate) created_after: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PackedVecItem<'a> {
    pub(crate) rowid: i64,
    pub(crate) vector: &'a [f32],
    pub(crate) lifecycle: u8,
    pub(crate) valid_from: i64,
    pub(crate) valid_until: i64,
    pub(crate) created_at: i64,
    pub(crate) status: &'a str,
    pub(crate) attrs: &'a [(&'a str, &'a str)],
}

impl<'a> PackedVecItem<'a> {
    pub(crate) fn active(rowid: i64, vector: &'a [f32]) -> Self {
        Self {
            rowid,
            vector,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 0,
            status: "",
            attrs: &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PackedSearchHit {
    pub(crate) rowid: i64,
    pub(crate) l2_distance: f32,
    pub(crate) cosine_distance: Option<f64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct IntegrityReport {
    pub(crate) chunk_count: usize,
    pub(crate) live_rows: usize,
    pub(crate) dead_slots: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(any(feature = "operator", feature = "integrity-check"))]
pub(crate) struct VerifiedChunkSlots {
    pub(crate) source_type: String,
    pub(crate) active_slots: Vec<(usize, i64)>,
    pub(crate) chunk_attrs: std::collections::BTreeMap<String, Vec<Option<String>>>,
}

pub(crate) struct ChunkedIntegrityPage {
    pub(crate) report: IntegrityReport,
    pub(crate) next_after_chunk_id: Option<i64>,
}

/// Convert half-open `[valid_from, valid_until)` bounds into closed inclusive
/// `[lower, upper]` bounds matching `vector_storage.rs`.
pub(crate) fn vector_validity_bounds(
    valid_from: Option<i64>,
    valid_until: Option<i64>,
) -> (i64, i64) {
    let lower = valid_from.unwrap_or(i64::MIN);
    match valid_until {
        Some(i64::MIN) => (i64::MAX, i64::MIN),
        Some(until) => (lower, until - 1),
        None => (lower, i64::MAX),
    }
}

pub(crate) fn validate_vector_f32(vec: &[f32], expected_dim: usize) -> Result<(), PackedVecError> {
    if expected_dim == 0 {
        return Err(PackedVecError::InvalidDimension(expected_dim));
    }
    if vec.len() != expected_dim {
        return Err(PackedVecError::DimensionMismatch {
            expected: expected_dim,
            actual: vec.len(),
        });
    }
    for (index, &value) in vec.iter().enumerate() {
        if !value.is_finite() {
            return Err(PackedVecError::NonFiniteInput { index, value });
        }
    }
    Ok(())
}

/// Maximum accepted vector dimension in `_fathomdb_embedder_profiles` (matches `LOGICAL_EXPORT_MAX_VECTOR_DIM`).
pub(crate) const MAX_PROFILE_DIMENSION: usize = 65_536;
/// Maximum accepted `chunk_rows` in `_fathomdb_embedder_profiles`.
pub(crate) const MAX_CHUNK_ROWS: usize = 4_096;

fn validate_attrs_input(attrs: &[(&str, &str)]) -> Result<(), PackedVecError> {
    let mut seen = HashSet::with_capacity(attrs.len());
    for &(key, val) in attrs {
        if key.is_empty() {
            return Err(PackedVecError::InvalidInput("attr_key cannot be empty".into()));
        }
        if u32::try_from(val.len()).is_err() {
            return Err(PackedVecError::InvalidInput(format!(
                "attr {key:?} value exceeds u32::MAX bytes: {}",
                val.len()
            )));
        }
        if !seen.insert(key) {
            return Err(PackedVecError::InvalidInput(format!(
                "duplicate attr_key {key:?} in item"
            )));
        }
    }
    Ok(())
}

#[inline]
fn push_candidate(heap: &mut BinaryHeap<BitCandidate>, top_k: usize, cand: BitCandidate) {
    if heap.len() < top_k {
        heap.push(cand);
    } else if let Some(&worst) = heap.peek() {
        if cand.dist < worst.dist || (cand.dist == worst.dist && cand.rowid < worst.rowid) {
            heap.pop();
            heap.push(cand);
        }
    }
}

fn checked_mul_bytes(
    chunk_id: i64,
    count: usize,
    elem_bytes: usize,
    field: &str,
) -> Result<usize, PackedVecError> {
    count.checked_mul(elem_bytes).ok_or_else(|| PackedVecError::CorruptChunk {
        chunk_id,
        reason: format!("{field} byte size overflow for row_count={count}"),
    })
}

fn sq8_stride_for_dim(dim: usize) -> Result<usize, PackedVecError> {
    dim.checked_add(8).ok_or_else(|| PackedVecError::CorruptMeta("dim + 8 overflow".into()))
}

fn append_len_prefixed_str(
    buf: &mut Vec<u8>,
    value: &str,
    label: &str,
) -> Result<(), PackedVecError> {
    let bytes = value.as_bytes();
    let len = u16::try_from(bytes.len()).map_err(|_| {
        PackedVecError::InvalidInput(format!("{label} exceeds u16::MAX bytes: {}", bytes.len()))
    })?;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(bytes);
    Ok(())
}

fn parse_status_ranges(
    chunk_id: i64,
    row_count: usize,
    statuses_blob: &[u8],
) -> Result<Vec<(usize, usize)>, PackedVecError> {
    let mut ranges = Vec::with_capacity(row_count);
    let mut off = 0usize;
    for slot in 0..row_count {
        if off + 2 > statuses_blob.len() {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("statuses_blob truncated at header for slot {slot}"),
            });
        }
        let len = u16::from_le_bytes([statuses_blob[off], statuses_blob[off + 1]]) as usize;
        off += 2;
        if off + len > statuses_blob.len() {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("statuses_blob truncated at payload for slot {slot}"),
            });
        }
        if std::str::from_utf8(&statuses_blob[off..off + len]).is_err() {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("non-UTF8 status at slot {slot}"),
            });
        }
        ranges.push((off, off + len));
        off += len;
    }
    if off != statuses_blob.len() {
        return Err(PackedVecError::CorruptChunk {
            chunk_id,
            reason: format!(
                "statuses_blob trailing bytes: parsed {off}, total {}",
                statuses_blob.len()
            ),
        });
    }
    Ok(ranges)
}

fn append_u32_len_prefixed_str(
    buf: &mut Vec<u8>,
    value: &str,
    label: &str,
) -> Result<(), PackedVecError> {
    let bytes = value.as_bytes();
    let len = u32::try_from(bytes.len()).map_err(|_| {
        PackedVecError::InvalidInput(format!("{label} exceeds u32::MAX bytes: {}", bytes.len()))
    })?;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(bytes);
    Ok(())
}

/// Parse `_fathomdb_vector_chunk_attrs.values_blob`:
/// `[presence_mask: row_count.div_ceil(8) bytes] + row_count * [u32 LE len, utf8 bytes]`.
fn parse_attr_values_blob(
    chunk_id: i64,
    attr_key: &str,
    row_count: usize,
    blob: &[u8],
) -> Result<Vec<Option<(usize, usize)>>, PackedVecError> {
    let mask_len = row_count.div_ceil(8);
    if blob.len() < mask_len {
        return Err(PackedVecError::CorruptChunk {
            chunk_id,
            reason: format!("attr {attr_key:?} values_blob shorter than presence_mask"),
        });
    }
    let rem = row_count & 7;
    if rem != 0 && (blob[mask_len - 1] >> rem) != 0 {
        return Err(PackedVecError::CorruptChunk {
            chunk_id,
            reason: format!("attr {attr_key:?} presence_mask has non-zero trailing padding bits"),
        });
    }
    let mut out = Vec::with_capacity(row_count);
    let mut off = mask_len;
    for slot in 0..row_count {
        if off.checked_add(4).is_none_or(|end| end > blob.len()) {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("attr {attr_key:?} truncated at header for slot {slot}"),
            });
        }
        let len =
            u32::from_le_bytes([blob[off], blob[off + 1], blob[off + 2], blob[off + 3]]) as usize;
        off += 4;
        let Some(end) = off.checked_add(len) else {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("attr {attr_key:?} payload offset overflow at slot {slot}"),
            });
        };
        if end > blob.len() {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("attr {attr_key:?} truncated at payload for slot {slot}"),
            });
        }
        let present = (blob[slot >> 3] >> (slot & 7)) & 1 != 0;
        if !present {
            if len != 0 {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("attr {attr_key:?} absent slot {slot} has non-zero len {len}"),
                });
            }
            out.push(None);
        } else {
            if std::str::from_utf8(&blob[off..end]).is_err() {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("attr {attr_key:?} non-UTF8 payload at slot {slot}"),
                });
            }
            out.push(Some((off, end)));
            off = end;
        }
    }
    if off != blob.len() {
        return Err(PackedVecError::CorruptChunk {
            chunk_id,
            reason: format!("attr {attr_key:?} trailing bytes: parsed {off}, total {}", blob.len()),
        });
    }
    Ok(out)
}

fn decode_attr_slots(
    chunk_id: i64,
    attr_key: &str,
    row_count: usize,
    blob: &[u8],
) -> Result<Vec<Option<String>>, PackedVecError> {
    let ranges = parse_attr_values_blob(chunk_id, attr_key, row_count, blob)?;
    let mut out = Vec::with_capacity(row_count);
    for range in ranges {
        match range {
            Some((s, e)) => out.push(Some(std::str::from_utf8(&blob[s..e]).unwrap().to_string())),
            None => out.push(None),
        }
    }
    Ok(out)
}

fn encode_attr_slots<S: AsRef<str>>(slots: &[Option<S>]) -> Result<Vec<u8>, PackedVecError> {
    let row_count = slots.len();
    let mask_len = row_count.div_ceil(8);
    let mut out = vec![0u8; mask_len];
    for (slot, val) in slots.iter().enumerate() {
        match val {
            Some(s) => {
                out[slot >> 3] |= 1u8 << (slot & 7);
                append_u32_len_prefixed_str(&mut out, s.as_ref(), "attr value")?;
            }
            None => {
                out.extend_from_slice(&0u32.to_le_bytes());
            }
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn validate_chunk_blobs(
    chunk_id: i64,
    row_count: usize,
    chunk_rows: usize,
    bin_bytes: usize,
    rowids_blob: &[u8],
    bin_blob: &[u8],
    active_mask: &[u8],
    lifecycle_blob: &[u8],
    valid_from_blob: &[u8],
    valid_until_blob: &[u8],
    created_at_blob: &[u8],
    statuses_blob: &[u8],
) -> Result<Vec<(usize, usize)>, PackedVecError> {
    if row_count == 0 || row_count > chunk_rows {
        return Err(PackedVecError::CorruptChunk {
            chunk_id,
            reason: format!("row_count {row_count} outside 1..={chunk_rows}"),
        });
    }
    let check = |name: &str, actual: usize, expected: usize| -> Result<(), PackedVecError> {
        if actual != expected {
            Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("{name} byte len {actual} != expected {expected}"),
            })
        } else {
            Ok(())
        }
    };
    check(
        "rowids_blob",
        rowids_blob.len(),
        checked_mul_bytes(chunk_id, row_count, 8, "rowids_blob")?,
    )?;
    check(
        "bin_blob",
        bin_blob.len(),
        checked_mul_bytes(chunk_id, row_count, bin_bytes, "bin_blob")?,
    )?;
    check("active_mask", active_mask.len(), row_count.div_ceil(8))?;
    let rem = row_count & 7;
    if rem != 0 {
        let trailing = active_mask[active_mask.len() - 1] >> rem;
        if trailing != 0 {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: "active_mask has non-zero trailing padding bits".into(),
            });
        }
    }
    check("lifecycle_blob", lifecycle_blob.len(), row_count)?;
    check(
        "valid_from_blob",
        valid_from_blob.len(),
        checked_mul_bytes(chunk_id, row_count, 8, "valid_from_blob")?,
    )?;
    check(
        "valid_until_blob",
        valid_until_blob.len(),
        checked_mul_bytes(chunk_id, row_count, 8, "valid_until_blob")?,
    )?;
    check(
        "created_at_blob",
        created_at_blob.len(),
        checked_mul_bytes(chunk_id, row_count, 8, "created_at_blob")?,
    )?;
    parse_status_ranges(chunk_id, row_count, statuses_blob)
}

#[derive(Clone, Debug)]
enum CompiledKeyAttrMatcher<'a> {
    Exact(&'a [u8]),
    InSet(Vec<&'a [u8]>),
    PrefixExcluding { required_prefix: &'a [u8], excluded: Vec<&'a [u8]> },
}

impl CompiledKeyAttrMatcher<'_> {
    #[inline]
    fn matches(&self, value: &[u8]) -> bool {
        match self {
            Self::Exact(target) => value == *target,
            Self::InSet(targets) => targets.contains(&value),
            Self::PrefixExcluding { required_prefix, excluded } => {
                value.starts_with(required_prefix) && !excluded.contains(&value)
            }
        }
    }
}

/// Group `attr_predicates` by key so each `(chunk_id, attr_key)` BLOB is fetched
/// and parsed at most once per chunk. Returns `None` on compile-time contradiction
/// (e.g., two conflicting `Eq` values, empty `InSet` intersection, `Eq` matching an
/// excluded `Ne` or failing its required prefix, or incompatible `Ne` prefixes).
fn compile_attr_predicates<'a>(
    preds: &'a [PackedAttrPredicate<'a>],
) -> Option<Vec<(&'a str, CompiledKeyAttrMatcher<'a>)>> {
    struct KeyAcc<'a> {
        key: &'a str,
        eq: Option<&'a [u8]>,
        in_set: Option<Vec<&'a [u8]>>,
        prefix: Option<&'a [u8]>,
        excluded: Vec<&'a [u8]>,
    }

    let mut groups: Vec<KeyAcc<'a>> = Vec::new();
    let mut by_key: HashMap<&'a str, usize> = HashMap::with_capacity(preds.len());
    for pred in preds {
        let idx = if let Some(&idx) = by_key.get(pred.key) {
            idx
        } else {
            let idx = groups.len();
            by_key.insert(pred.key, idx);
            groups.push(KeyAcc {
                key: pred.key,
                eq: None,
                in_set: None,
                prefix: None,
                excluded: Vec::new(),
            });
            idx
        };
        let acc = &mut groups[idx];
        match pred.op {
            PackedAttrOp::Eq(val) => {
                let bytes = val.as_bytes();
                if let Some(prev) = acc.eq {
                    if prev != bytes {
                        return None;
                    }
                } else {
                    acc.eq = Some(bytes);
                }
            }
            PackedAttrOp::InSet(vals) => {
                if vals.is_empty() {
                    return None;
                }
                let mut incoming: Vec<&'a [u8]> = vals.iter().map(|v| v.as_bytes()).collect();
                incoming.sort_unstable();
                incoming.dedup();
                if let Some(existing) = &mut acc.in_set {
                    existing.retain(|v| incoming.contains(v));
                    if existing.is_empty() {
                        return None;
                    }
                } else {
                    acc.in_set = Some(incoming);
                }
            }
            PackedAttrOp::NeWithPrefix { required_prefix, excluded_value } => {
                let p = required_prefix.as_bytes();
                let ex = excluded_value.as_bytes();
                if let Some(cur) = acc.prefix {
                    if cur.starts_with(p) {
                        // `cur` is already at least as strict as `p`.
                    } else if p.starts_with(cur) {
                        acc.prefix = Some(p);
                    } else {
                        return None;
                    }
                } else {
                    acc.prefix = Some(p);
                }
                if !acc.excluded.contains(&ex) {
                    acc.excluded.push(ex);
                }
            }
        }
    }

    let mut out = Vec::with_capacity(groups.len());
    for acc in groups {
        if let Some(eq) = acc.eq {
            if let Some(ref allowed) = acc.in_set {
                if !allowed.contains(&eq) {
                    return None;
                }
            }
            if let Some(p) = acc.prefix {
                if !eq.starts_with(p) {
                    return None;
                }
            }
            if acc.excluded.contains(&eq) {
                return None;
            }
            out.push((acc.key, CompiledKeyAttrMatcher::Exact(eq)));
        } else if let Some(mut allowed) = acc.in_set {
            if let Some(p) = acc.prefix {
                allowed.retain(|x| x.starts_with(p));
            }
            if !acc.excluded.is_empty() {
                allowed.retain(|x| !acc.excluded.contains(x));
            }
            if allowed.is_empty() {
                return None;
            }
            if allowed.len() == 1 {
                out.push((acc.key, CompiledKeyAttrMatcher::Exact(allowed[0])));
            } else {
                out.push((acc.key, CompiledKeyAttrMatcher::InSet(allowed)));
            }
        } else {
            out.push((
                acc.key,
                CompiledKeyAttrMatcher::PrefixExcluding {
                    required_prefix: acc.prefix.unwrap_or(&[]),
                    excluded: acc.excluded,
                },
            ));
        }
    }
    Some(out)
}

type CompiledAttrFilter<'a> =
    (Vec<u8>, Vec<Option<(usize, usize)>>, &'a CompiledKeyAttrMatcher<'a>);

#[allow(clippy::too_many_arguments)]
fn scan_validated_chunk_filtered(
    chunk_id: i64,
    row_count: usize,
    chunk_rows: usize,
    bin_bytes: usize,
    chunk_kind: &str,
    rowids_blob: &[u8],
    bin_blob: &[u8],
    active_mask: &[u8],
    lifecycle_blob: &[u8],
    valid_from_blob: &[u8],
    valid_until_blob: &[u8],
    created_at_blob: &[u8],
    statuses_blob: &[u8],
    attr_filters: &[CompiledAttrFilter<'_>],
    query_bin: &[u8],
    filter: &PackedSearchFilter<'_>,
    top_k: usize,
    heap: &mut BinaryHeap<BitCandidate>,
) -> Result<(), PackedVecError> {
    let status_ranges = validate_chunk_blobs(
        chunk_id,
        row_count,
        chunk_rows,
        bin_bytes,
        rowids_blob,
        bin_blob,
        active_mask,
        lifecycle_blob,
        valid_from_blob,
        valid_until_blob,
        created_at_blob,
        statuses_blob,
    )?;

    if top_k == 0 {
        return Ok(());
    }

    let enforce_window = !filter.include_out_of_window || chunk_kind == "edge_fact";

    'slot: for (idx, &(st_s, st_e)) in status_ranges.iter().enumerate() {
        if (active_mask[idx >> 3] >> (idx & 7)) & 1 == 0 {
            continue;
        }
        let lc = lifecycle_blob[idx];
        let lc_ok = (lc & !3 == 0)
            && (filter.include_inactive || (lc & 1) == 0)
            && (filter.include_superseded || (lc & 2) == 0);
        if !lc_ok {
            continue;
        }
        if let Some(target_status) = filter.status {
            if &statuses_blob[st_s..st_e] != target_status.as_bytes() {
                continue;
            }
        }
        if enforce_window {
            let vf =
                i64::from_le_bytes(valid_from_blob[idx * 8..(idx + 1) * 8].try_into().unwrap());
            let vu =
                i64::from_le_bytes(valid_until_blob[idx * 8..(idx + 1) * 8].try_into().unwrap());
            if vf > filter.edge_now || vu < filter.edge_now {
                continue;
            }
        }
        if let Some(ca_min) = filter.created_after {
            let ca =
                i64::from_le_bytes(created_at_blob[idx * 8..(idx + 1) * 8].try_into().unwrap());
            if ca < ca_min {
                continue;
            }
        }
        for (blob, ranges, matcher) in attr_filters {
            match ranges[idx] {
                Some((s, e)) if matcher.matches(&blob[s..e]) => {}
                _ => continue 'slot,
            }
        }

        let vec_slice = &bin_blob[idx * bin_bytes..(idx + 1) * bin_bytes];
        let dist = hamming_distance(vec_slice, query_bin);
        let rowid = i64::from_le_bytes(rowids_blob[idx * 8..(idx + 1) * 8].try_into().unwrap());
        push_candidate(
            heap,
            top_k,
            BitCandidate { dist, rowid, chunk_id, slot: idx, chunk_row_count: row_count },
        );
    }
    Ok(())
}

fn recompute_chunk_zone_maps(
    row_count: usize,
    active_mask: &[u8],
    vf_blob: &[u8],
    vu_blob: &[u8],
    ca_blob: &[u8],
) -> (i64, i64, i64, i64) {
    let mut min_vf = i64::MAX;
    let mut max_vu = i64::MIN;
    let mut min_ca = i64::MAX;
    let mut max_ca = i64::MIN;
    for slot in 0..row_count {
        if (active_mask[slot >> 3] >> (slot & 7)) & 1 == 0 {
            continue;
        }
        let vf = i64::from_le_bytes(vf_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
        let vu = i64::from_le_bytes(vu_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
        let ca = i64::from_le_bytes(ca_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
        min_vf = min_vf.min(vf);
        max_vu = max_vu.max(vu);
        min_ca = min_ca.min(ca);
        max_ca = max_ca.max(ca);
    }
    (min_vf, max_vu, min_ca, max_ca)
}

fn rebuild_statuses_blob_zeroing_slot(
    chunk_id: i64,
    row_count: usize,
    statuses_blob: &[u8],
    zero_slot: usize,
) -> Result<Vec<u8>, PackedVecError> {
    let mut zero_slots = vec![false; row_count];
    if zero_slot < row_count {
        zero_slots[zero_slot] = true;
    }
    rebuild_statuses_blob_zeroing_slots(chunk_id, row_count, statuses_blob, &zero_slots)
}

fn rebuild_statuses_blob_zeroing_slots(
    chunk_id: i64,
    row_count: usize,
    statuses_blob: &[u8],
    zero_slots: &[bool],
) -> Result<Vec<u8>, PackedVecError> {
    let ranges = parse_status_ranges(chunk_id, row_count, statuses_blob)?;
    let mut out = Vec::with_capacity(statuses_blob.len());
    for (slot, &(s, e)) in ranges.iter().enumerate() {
        if zero_slots.get(slot).copied().unwrap_or(false) {
            append_len_prefixed_str(&mut out, "", "status")?;
        } else {
            let slice = &statuses_blob[s..e];
            let len = u16::try_from(slice.len()).unwrap();
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(slice);
        }
    }
    Ok(out)
}

fn quantize_with_optional_mean(vec: &[f32], mean: Option<&[f32]>, out: &mut [u8]) {
    match mean {
        Some(m) => quantize_binary_centered_f32(vec, m, out),
        None => quantize_binary_f32(vec, out),
    }
}

pub(crate) struct MetaConfig {
    dim: usize,
    chunk_rows: usize,
    quant_mode: QuantMode,
    mean_vec: Option<Vec<f32>>,
}

type RawChunkTuple = (
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
);

struct ChunkRow {
    row_count: usize,
    live_count: usize,
    active_head_count: usize,
    min_vf: i64,
    max_vu: i64,
    min_ca: i64,
    max_ca: i64,
    rowids_blob: Vec<u8>,
    bin_blob: Vec<u8>,
    active_mask: Vec<u8>,
    lc_blob: Vec<u8>,
    vf_blob: Vec<u8>,
    vu_blob: Vec<u8>,
    ca_blob: Vec<u8>,
    statuses_blob: Vec<u8>,
    status_ranges: Vec<(usize, usize)>,
}

/// Normal-SQLite packed-BLOB vector store (Path A).
pub(crate) struct PackedVectorStore;

fn build_row_loc_batch_sql(width: usize) -> String {
    let mut sql =
        String::from("SELECT rowid, chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid IN (");
    for i in 1..=width {
        if i > 1 {
            sql.push(',');
        }
        sql.push('?');
        sql.push_str(&i.to_string());
    }
    sql.push(')');
    sql
}

static ROW_LOC_BATCH_256_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| build_row_loc_batch_sql(256));
static ROW_LOC_BATCH_64_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| build_row_loc_batch_sql(64));
static ROW_LOC_BATCH_16_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| build_row_loc_batch_sql(16));
static ROW_LOC_BATCH_4_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| build_row_loc_batch_sql(4));

fn lookup_row_locs_batched(
    conn: &Connection,
    rowids: &[i64],
) -> Result<BTreeMap<i64, Vec<(i64, i64)>>, PackedVecError> {
    let mut unique: Vec<i64> = Vec::with_capacity(rowids.len());
    let mut seen = HashSet::with_capacity(rowids.len());
    for &rowid in rowids {
        if seen.insert(rowid) {
            unique.push(rowid);
        }
    }

    let mut by_chunk: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
    let mut run_batch = |sql: &str, slice: &[i64]| -> Result<(), PackedVecError> {
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(slice.iter()))?;
        while let Some(row) = rows.next()? {
            let rid: i64 = row.get(0)?;
            let cid: i64 = row.get(1)?;
            let slot: i64 = row.get(2)?;
            by_chunk.entry(cid).or_default().push((rid, slot));
        }
        Ok(())
    };

    let mut offset = 0usize;
    while offset < unique.len() {
        let rem = unique.len() - offset;
        if rem >= 256 {
            run_batch(&ROW_LOC_BATCH_256_SQL, &unique[offset..offset + 256])?;
            offset += 256;
        } else if rem >= 64 {
            run_batch(&ROW_LOC_BATCH_64_SQL, &unique[offset..offset + 64])?;
            offset += 64;
        } else if rem >= 16 {
            run_batch(&ROW_LOC_BATCH_16_SQL, &unique[offset..offset + 16])?;
            offset += 16;
        } else if rem >= 4 {
            run_batch(&ROW_LOC_BATCH_4_SQL, &unique[offset..offset + 4])?;
            offset += 4;
        } else {
            let mut single_stmt = conn.prepare_cached(
                "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
            )?;
            for &rid in &unique[offset..] {
                if let Some((cid, slot)) =
                    single_stmt.query_row([rid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?
                {
                    by_chunk.entry(cid).or_default().push((rid, slot));
                }
            }
            break;
        }
    }

    Ok(by_chunk)
}

impl PackedVectorStore {
    /// Test-only Schema-41 bootstrap helper creating `_fathomdb_embedder_profiles`
    /// with Path A columns + all 5 `_fathomdb_vector_*` tables in standalone
    /// in-memory test connections.
    #[cfg(test)]
    pub(crate) fn init_test_schema(
        conn: &Connection,
        dim: usize,
        chunk_rows: usize,
        quant_mode: QuantMode,
    ) -> Result<(), PackedVecError> {
        if dim == 0 {
            return Err(PackedVecError::InvalidDimension(dim));
        }
        if chunk_rows == 0 {
            return Err(PackedVecError::CorruptMeta("chunk_rows must be > 0".into()));
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS _fathomdb_embedder_profiles (
                profile TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                revision TEXT NOT NULL,
                dimension INTEGER NOT NULL,
                mean_vec BLOB,
                chunk_rows INTEGER NOT NULL DEFAULT 256,
                quant_mode TEXT NOT NULL DEFAULT 'bin1_f32',
                model_blob BLOB,
                vector_retention TEXT NOT NULL DEFAULT 'all_revisions' CHECK(vector_retention IN ('all_revisions', 'active_only'))
            );",
        )?;
        conn.execute_batch(PATH_A_TABLES_DDL)?;
        let has_active_head_col: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_vector_chunks') WHERE name = 'active_head_count')",
            [],
            |r| r.get(0),
        )?;
        if !has_active_head_col {
            conn.execute_batch(
                "ALTER TABLE _fathomdb_vector_chunks ADD COLUMN active_head_count INTEGER NOT NULL DEFAULT 0 CHECK(active_head_count >= 0);",
            )?;
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS _fathomdb_vector_chunks_active_head_idx ON _fathomdb_vector_chunks(scope, kind, source_type) WHERE active_head_count > 0;",
        )?;
        let existing: Option<(i64, i64, String)> = conn
            .query_row(
                "SELECT dimension, chunk_rows, quant_mode
                 FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match existing {
            Some((edim, echunk, eqmode)) => {
                if edim <= 0 || echunk <= 0 {
                    return Err(PackedVecError::CorruptMeta(format!(
                        "invalid existing meta dim={edim} chunk_rows={echunk}"
                    )));
                }
                if edim as usize != dim {
                    return Err(PackedVecError::DimensionMismatch {
                        expected: edim as usize,
                        actual: dim,
                    });
                }
                if echunk as usize != chunk_rows || eqmode != quant_mode.as_str() {
                    return Err(PackedVecError::CorruptMeta(format!(
                        "config mismatch: existing ({echunk}, {eqmode}) vs ({chunk_rows}, {})",
                        quant_mode.as_str()
                    )));
                }
            }
            None => {
                conn.execute(
                    "INSERT INTO _fathomdb_embedder_profiles(
                        profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob
                     ) VALUES ('default', 'test-embedder', 'rev-0', ?1, NULL, ?2, ?3, NULL)",
                    rusqlite::params![dim as i64, chunk_rows as i64, quant_mode.as_str()],
                )?;
            }
        }
        Ok(())
    }

    pub(crate) fn load_meta(conn: &Connection) -> Result<MetaConfig, PackedVecError> {
        #[cfg(test)]
        record_load_meta_entry_for_test(conn);
        let row = conn
            .query_row(
                "SELECT dimension, chunk_rows, quant_mode, mean_vec, model_blob
                 FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<Vec<u8>>>(3)?,
                        r.get::<_, Option<Vec<u8>>>(4)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| PackedVecError::CorruptMeta("missing default vector profile".into()))?;
        if row.0 <= 0
            || row.0 > MAX_PROFILE_DIMENSION as i64
            || row.1 <= 0
            || row.1 > MAX_CHUNK_ROWS as i64
        {
            return Err(PackedVecError::CorruptMeta(format!(
                "invalid meta dimension={} chunk_rows={}",
                row.0, row.1
            )));
        }
        let dim = row.0 as usize;
        let chunk_rows = row.1 as usize;
        let quant_mode = QuantMode::parse(&row.2)?;
        match quant_mode {
            QuantMode::Bin1F32 | QuantMode::Bin1Sq8F32 => {
                if row.4.is_some() {
                    return Err(PackedVecError::CorruptMeta(format!(
                        "unexpected non-null model_blob under quant_mode={:?}",
                        quant_mode.as_str()
                    )));
                }
            }
        }
        let mean_vec = if let Some(bytes) = row.3 {
            let expected = dim
                .checked_mul(4)
                .ok_or_else(|| PackedVecError::CorruptMeta("dim * 4 overflow".into()))?;
            if bytes.len() != expected {
                return Err(PackedVecError::CorruptMeta(format!(
                    "mean_vec len {} != expected {expected}",
                    bytes.len()
                )));
            }
            let mut mean = Vec::with_capacity(dim);
            for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
                let v = f32::from_le_bytes(chunk.try_into().unwrap());
                if !v.is_finite() {
                    return Err(PackedVecError::CorruptMeta(format!(
                        "non-finite mean_vec at index {idx}"
                    )));
                }
                mean.push(v);
            }
            Some(mean)
        } else {
            None
        };
        Ok(MetaConfig { dim, chunk_rows, quant_mode, mean_vec })
    }

    /// Determine whether `_fathomdb_vector_chunks.active_head_count` is present.
    ///
    /// On Schema >= 42, absence of `active_head_count` is corruption and fails
    /// closed with [`PackedVecError::CorruptMeta`]. The legacy `!has_ahc` fallback
    /// is permitted strictly on `PRAGMA user_version < 42` (intermediate `40 -> 41`
    /// migration steps before `STEP_42` adds the column).
    fn chunks_table_has_active_head_count(conn: &Connection) -> Result<bool, PackedVecError> {
        let has: bool = conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_vector_chunks') \
                 WHERE name = 'active_head_count')",
            )?
            .query_row([], |r| r.get(0))?;
        if has {
            return Ok(true);
        }
        let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version >= 42 {
            return Err(PackedVecError::CorruptMeta(
                "schema >= 42 missing _fathomdb_vector_chunks.active_head_count".into(),
            ));
        }
        Ok(false)
    }

    fn compute_active_head_count_from_blobs(
        row_count: usize,
        active_mask: &[u8],
        lc_blob: &[u8],
    ) -> usize {
        let mut active_heads = 0usize;
        for s in 0..row_count {
            if ((active_mask[s >> 3] >> (s & 7)) & 1) == 1 && lc_blob[s] == 0 {
                active_heads += 1;
            }
        }
        active_heads
    }

    /// Load a single chunk's `(scope, kind, source_type)` plus all 15 packed columns
    /// using one `prepare_cached` primary-key seek, failing closed with `CorruptChunk`
    /// if the chunk row is missing or malformed.
    fn load_chunk_row_with_meta(
        conn: &Connection,
        chunk_id: i64,
        chunk_rows: usize,
        bin_bytes: usize,
    ) -> Result<(String, String, String, ChunkRow), PackedVecError> {
        let has_ahc = Self::chunks_table_has_active_head_count(conn)?;
        Self::load_chunk_row_with_meta_inner(conn, chunk_id, chunk_rows, bin_bytes, has_ahc)
    }

    fn load_chunk_row_with_meta_inner(
        conn: &Connection,
        chunk_id: i64,
        chunk_rows: usize,
        bin_bytes: usize,
        has_ahc: bool,
    ) -> Result<(String, String, String, ChunkRow), PackedVecError> {
        let sql = if has_ahc {
            "SELECT scope, kind, source_type,
                    row_count, live_count, active_head_count, min_valid_from, max_valid_until,
                    min_created_at, max_created_at,
                    rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob
             FROM _fathomdb_vector_chunks WHERE chunk_id = ?1"
        } else {
            "SELECT scope, kind, source_type,
                    row_count, live_count, 0, min_valid_from, max_valid_until,
                    min_created_at, max_created_at,
                    rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob
             FROM _fathomdb_vector_chunks WHERE chunk_id = ?1"
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let fetched: Option<(String, String, String, RawChunkTuple)> = stmt
            .query_row([chunk_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    (
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                        r.get(12)?,
                        r.get(13)?,
                        r.get(14)?,
                        r.get(15)?,
                        r.get(16)?,
                        r.get(17)?,
                    ),
                ))
            })
            .optional()?;
        let (scope, kind, source_type, raw) =
            fetched.ok_or_else(|| PackedVecError::CorruptChunk {
                chunk_id,
                reason: "row_loc references missing _fathomdb_vector_chunks row".into(),
            })?;
        let mut chunk = Self::validate_raw_chunk(chunk_id, chunk_rows, bin_bytes, raw)?;
        if !has_ahc {
            chunk.active_head_count = Self::compute_active_head_count_from_blobs(
                chunk.row_count,
                &chunk.active_mask,
                &chunk.lc_blob,
            );
        }
        Ok((scope, kind, source_type, chunk))
    }

    fn load_chunk_row(
        conn: &Connection,
        chunk_id: i64,
        chunk_rows: usize,
        bin_bytes: usize,
    ) -> Result<ChunkRow, PackedVecError> {
        let has_ahc = Self::chunks_table_has_active_head_count(conn)?;
        Self::load_chunk_row_inner(conn, chunk_id, chunk_rows, bin_bytes, has_ahc)
    }

    fn load_chunk_row_inner(
        conn: &Connection,
        chunk_id: i64,
        chunk_rows: usize,
        bin_bytes: usize,
        has_ahc: bool,
    ) -> Result<ChunkRow, PackedVecError> {
        let sql = if has_ahc {
            "SELECT row_count, live_count, active_head_count, min_valid_from, max_valid_until,
                    min_created_at, max_created_at,
                    rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob
             FROM _fathomdb_vector_chunks WHERE chunk_id = ?1"
        } else {
            "SELECT row_count, live_count, 0, min_valid_from, max_valid_until,
                    min_created_at, max_created_at,
                    rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob
             FROM _fathomdb_vector_chunks WHERE chunk_id = ?1"
        };
        let raw: RawChunkTuple = conn.prepare_cached(sql)?.query_row([chunk_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
                r.get(13)?,
                r.get(14)?,
            ))
        })?;
        let mut chunk = Self::validate_raw_chunk(chunk_id, chunk_rows, bin_bytes, raw)?;
        if !has_ahc {
            chunk.active_head_count = Self::compute_active_head_count_from_blobs(
                chunk.row_count,
                &chunk.active_mask,
                &chunk.lc_blob,
            );
        }
        Ok(chunk)
    }

    fn validate_raw_chunk(
        chunk_id: i64,
        chunk_rows: usize,
        bin_bytes: usize,
        raw: RawChunkTuple,
    ) -> Result<ChunkRow, PackedVecError> {
        let (
            rc_i64,
            lc_i64,
            ahc_i64,
            min_vf,
            max_vu,
            min_ca,
            max_ca,
            rowids_blob,
            bin_blob,
            active_mask,
            lc_blob,
            vf_blob,
            vu_blob,
            ca_blob,
            statuses_blob,
        ) = raw;
        if rc_i64 <= 0 || rc_i64 > chunk_rows as i64 {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("row_count {rc_i64} outside 1..={chunk_rows}"),
            });
        }
        if lc_i64 <= 0 || lc_i64 > rc_i64 {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("live_count {lc_i64} outside 1..={rc_i64}"),
            });
        }
        if ahc_i64 < 0 || ahc_i64 > lc_i64 {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("active_head_count {ahc_i64} outside 0..={lc_i64}"),
            });
        }
        let row_count = rc_i64 as usize;
        let live_count = lc_i64 as usize;
        let active_head_count = ahc_i64 as usize;
        let status_ranges = validate_chunk_blobs(
            chunk_id,
            row_count,
            chunk_rows,
            bin_bytes,
            &rowids_blob,
            &bin_blob,
            &active_mask,
            &lc_blob,
            &vf_blob,
            &vu_blob,
            &ca_blob,
            &statuses_blob,
        )?;
        Ok(ChunkRow {
            row_count,
            live_count,
            active_head_count,
            min_vf,
            max_vu,
            min_ca,
            max_ca,
            rowids_blob,
            bin_blob,
            active_mask,
            lc_blob,
            vf_blob,
            vu_blob,
            ca_blob,
            statuses_blob,
            status_ranges,
        })
    }

    fn load_chunk_sq8_blob(
        conn: &Connection,
        chunk_id: i64,
        row_count: usize,
        sq8_stride: usize,
    ) -> Result<Vec<u8>, PackedVecError> {
        let expected_len = checked_mul_bytes(chunk_id, row_count, sq8_stride, "sq8_blob")?;
        let blob: Option<Vec<u8>> = conn
            .query_row(
                "SELECT sq8_blob FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = ?1",
                [chunk_id],
                |r| r.get(0),
            )
            .optional()?;
        let blob = blob.ok_or_else(|| PackedVecError::CorruptChunk {
            chunk_id,
            reason: "missing _fathomdb_vector_chunk_sq8 row under bin1_sq8_f32 mode".into(),
        })?;
        if blob.len() != expected_len {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("sq8_blob len {} != expected {expected_len}", blob.len()),
            });
        }
        Ok(blob)
    }

    fn load_all_chunk_attrs(
        conn: &Connection,
        chunk_id: i64,
        row_count: usize,
    ) -> Result<BTreeMap<String, Vec<Option<String>>>, PackedVecError> {
        let mut stmt = conn.prepare_cached(
            "SELECT attr_key, values_blob
             FROM _fathomdb_vector_chunk_attrs
             WHERE chunk_id = ?1
             ORDER BY attr_key ASC",
        )?;
        let rows = stmt
            .query_map([chunk_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut map = BTreeMap::new();
        for (key, blob) in rows {
            let slots = decode_attr_slots(chunk_id, &key, row_count, &blob)?;
            map.insert(key, slots);
        }
        Ok(map)
    }

    /// Point metadata lookup `(created_at, status)` for relational/text hit filtering.
    pub(crate) fn get_point_metadata(
        conn: &Connection,
        rowid: i64,
    ) -> Result<Option<(i64, String)>, PackedVecError> {
        conn.query_row(
            "SELECT created_at, status FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
            [rowid],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(Into::into)
    }

    /// Pin or clear `mean_vec` in `_fathomdb_embedder_profiles` and atomically
    /// re-quantize every live chunk slot's `bin_blob` from `_fathomdb_vector_f32`
    /// inside a SAVEPOINT. Leaves `_fathomdb_vector_chunk_sq8` untouched because
    /// SQ8 reranking is uncentered.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn set_mean_and_requantize(
        tx: &mut Transaction<'_>,
        mean: Option<&[f32]>,
    ) -> Result<(), PackedVecError> {
        Self::set_mean_and_requantize_on_conn(tx, mean).map(|_| ())
    }

    pub(crate) fn set_mean_and_requantize_on_conn(
        conn: &Connection,
        mean: Option<&[f32]>,
    ) -> Result<usize, PackedVecError> {
        let meta = Self::load_meta(conn)?;
        if let Some(m) = mean {
            validate_vector_f32(m, meta.dim)?;
        }
        let mean_blob: Option<Vec<u8>> = mean.map(|m| {
            let mut b = Vec::with_capacity(m.len() * 4);
            for &v in m {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b
        });
        Self::with_savepoint(conn, "fathomdb_packed_mean", |sp| {
            sp.execute(
                "UPDATE _fathomdb_embedder_profiles SET mean_vec = ?1 WHERE profile = 'default'",
                [mean_blob],
            )?;
            Self::requantize_bins_inner(sp, &meta, mean)
        })
    }

    /// Re-quantize every live chunk slot's `bin_blob` from `_fathomdb_vector_f32`
    /// using `mean` inside a SAVEPOINT without modifying `_fathomdb_embedder_profiles`.
    /// Returns the number of live vector rows re-quantized.
    pub(crate) fn requantize_bins_with_mean_on_conn(
        conn: &Connection,
        mean: Option<&[f32]>,
    ) -> Result<usize, PackedVecError> {
        let meta = Self::load_meta(conn)?;
        if let Some(m) = mean {
            validate_vector_f32(m, meta.dim)?;
        }
        Self::with_savepoint(conn, "fathomdb_packed_requantize", |sp| {
            Self::requantize_bins_inner(sp, &meta, mean)
        })
    }

    fn requantize_bins_inner(
        sp: &Connection,
        meta: &MetaConfig,
        mean: Option<&[f32]>,
    ) -> Result<usize, PackedVecError> {
        let expected_emb_bytes = meta
            .dim
            .checked_mul(4)
            .ok_or_else(|| PackedVecError::CorruptMeta("dim * 4 overflow".into()))?;
        let bin_bytes = meta.dim.div_ceil(8);

        let chunk_ids: Vec<i64> = {
            let mut stmt = sp.prepare("SELECT chunk_id FROM _fathomdb_vector_chunks")?;
            let ids = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()?;
            ids
        };

        let mut f32_stmt =
            sp.prepare_cached("SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1")?;
        let mut f32_vec = vec![0.0f32; meta.dim];
        let mut bin_one = vec![0u8; bin_bytes];
        let mut requantized_rows = 0usize;

        for chunk_id in chunk_ids {
            let mut c = Self::load_chunk_row(sp, chunk_id, meta.chunk_rows, bin_bytes)?;
            Self::validate_active_mask_popcount(chunk_id, &c, "mean requantization")?;
            for slot in 0..c.row_count {
                if (c.active_mask[slot >> 3] >> (slot & 7)) & 1 == 0 {
                    continue;
                }
                let rowid =
                    i64::from_le_bytes(c.rowids_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let mut rows = f32_stmt.query([rowid])?;
                let row = rows.next()?.ok_or_else(|| PackedVecError::CorruptEmbedding {
                    rowid,
                    reason: "missing _fathomdb_vector_f32 during mean requantization".into(),
                })?;
                let emb = row.get_ref(0)?.as_blob()?;
                if emb.len() != expected_emb_bytes {
                    return Err(PackedVecError::CorruptEmbedding {
                        rowid,
                        reason: format!("embedding len {} != {expected_emb_bytes}", emb.len()),
                    });
                }
                for (i, ch) in emb.chunks_exact(4).enumerate() {
                    let v = f32::from_le_bytes(ch.try_into().unwrap());
                    if !v.is_finite() {
                        return Err(PackedVecError::CorruptEmbedding {
                            rowid,
                            reason: format!("non-finite f32 at dim {i}"),
                        });
                    }
                    f32_vec[i] = v;
                }
                quantize_with_optional_mean(&f32_vec, mean, &mut bin_one);
                c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes].copy_from_slice(&bin_one);
                requantized_rows += 1;
            }
            sp.execute(
                "UPDATE _fathomdb_vector_chunks SET bin_blob = ?2 WHERE chunk_id = ?1",
                rusqlite::params![chunk_id, c.bin_blob.as_slice()],
            )?;
        }
        Ok(requantized_rows)
    }

    /// Execute `f` inside a named SQLite `SAVEPOINT` directly on `&Connection`
    /// (safe inside both `&mut Transaction` and outer `BEGIN IMMEDIATE` migration
    /// transactions; never uses `Connection::unchecked_transaction`).
    fn with_savepoint<T>(
        conn: &Connection,
        name: &str,
        f: impl FnOnce(&Connection) -> Result<T, PackedVecError>,
    ) -> Result<T, PackedVecError> {
        conn.execute_batch(&format!("SAVEPOINT {name};"))?;
        match f(conn) {
            Ok(val) => {
                if let Err(release_err) = conn.execute_batch(&format!("RELEASE SAVEPOINT {name};"))
                {
                    let _ = conn.execute_batch(&format!(
                        "ROLLBACK TO SAVEPOINT {name}; RELEASE SAVEPOINT {name};"
                    ));
                    return Err(PackedVecError::from(release_err));
                }
                Ok(val)
            }
            Err(err) => {
                let _ = conn.execute_batch(&format!(
                    "ROLLBACK TO SAVEPOINT {name}; RELEASE SAVEPOINT {name};"
                ));
                Err(err)
            }
        }
    }

    pub(crate) fn upsert_batch_with_source_type(
        tx: &mut Transaction<'_>,
        scope: &str,
        kind: &str,
        source_type: &str,
        items: &[PackedVecItem<'_>],
    ) -> Result<(), PackedVecError> {
        Self::upsert_batch_with_source_type_on_conn(tx, scope, kind, source_type, items)
    }

    /// `&Connection`-callable Path A batch upsert using an explicit SQLite
    /// `SAVEPOINT` so both `&mut Transaction` callers and Stage-5 `BEGIN IMMEDIATE`
    /// migrations share one single implementation.
    pub(crate) fn upsert_batch_with_source_type_on_conn(
        conn: &Connection,
        scope: &str,
        kind: &str,
        source_type: &str,
        items: &[PackedVecItem<'_>],
    ) -> Result<(), PackedVecError> {
        if items.is_empty() {
            return Ok(());
        }
        let meta = Self::load_meta(conn)?;
        let sq8_stride = sq8_stride_for_dim(meta.dim)?;
        let mut seen = HashSet::with_capacity(items.len());
        for item in items {
            validate_vector_f32(item.vector, meta.dim)?;
            if item.lifecycle & !3 != 0 {
                return Err(PackedVecError::InvalidInput(format!(
                    "invalid lifecycle {} for rowid {}",
                    item.lifecycle, item.rowid
                )));
            }
            if item.status.len() > u16::MAX as usize {
                return Err(PackedVecError::InvalidInput(format!(
                    "status exceeds u16::MAX bytes for rowid {}",
                    item.rowid
                )));
            }
            validate_attrs_input(item.attrs)?;
            if !seen.insert(item.rowid) {
                return Err(PackedVecError::DuplicateRowId(item.rowid));
            }
        }

        Self::with_savepoint(conn, "fathomdb_packed_upsert", |sp| {
            let has_ahc = Self::chunks_table_has_active_head_count(sp)?;
            for item in items {
                Self::delete_rowid_on_conn_inner(
                    sp,
                    item.rowid,
                    meta.dim,
                    meta.chunk_rows,
                    meta.quant_mode,
                    has_ahc,
                )?;
            }

            let bin_bytes = meta.dim.div_ceil(8);
            let mut idx = 0usize;

            let open_chunk_id: Option<i64> = sp.query_row(
                "SELECT MAX(chunk_id)
                 FROM _fathomdb_vector_chunks
                 WHERE scope = ?1 AND kind = ?2 AND source_type = ?3 AND row_count < ?4",
                rusqlite::params![scope, kind, source_type, meta.chunk_rows as i64],
                |r| r.get(0),
            )?;

            let mut f32_stmt = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_f32(rowid, embedding) VALUES (?1, ?2)",
            )?;
            let mut loc_stmt = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_row_loc(rowid, chunk_id, slot, created_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut attr_upsert_stmt = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(chunk_id, attr_key) DO UPDATE SET values_blob = excluded.values_blob",
            )?;

            let mut f32_buf = vec![0u8; meta.dim * 4];
            let mut sq8_one = Vec::with_capacity(sq8_stride);
            let mut bin_one = vec![0u8; bin_bytes];
            let mean_ref = meta.mean_vec.as_deref();

            if let Some(chunk_id) = open_chunk_id {
                let mut c =
                    Self::load_chunk_row_inner(sp, chunk_id, meta.chunk_rows, bin_bytes, has_ahc)?;
                Self::validate_active_mask_popcount(chunk_id, &c, "upsert append")?;
                let old_row_count = c.row_count;
                let space = meta.chunk_rows - old_row_count;
                let take = space.min(items.len());
                let new_total = old_row_count + take;
                c.active_mask.resize(new_total.div_ceil(8), 0);

                let mut sq8_chunk_blob = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                    let mut b = Self::load_chunk_sq8_blob(sp, chunk_id, old_row_count, sq8_stride)?;
                    b.reserve(take * sq8_stride);
                    Some(b)
                } else {
                    None
                };

                let mut chunk_attrs = Self::load_all_chunk_attrs(sp, chunk_id, old_row_count)?;
                for item in &items[..take] {
                    for &(k, _) in item.attrs {
                        // Late-appearing attr_key backfills all prior `old_row_count` slots as absent.
                        chunk_attrs
                            .entry(k.to_string())
                            .or_insert_with(|| vec![None; old_row_count]);
                    }
                }

                for item in &items[..take] {
                    let slot = c.row_count;
                    c.active_mask[slot >> 3] |= 1u8 << (slot & 7);
                    c.rowids_blob.extend_from_slice(&item.rowid.to_le_bytes());
                    quantize_with_optional_mean(item.vector, mean_ref, &mut bin_one);
                    c.bin_blob.extend_from_slice(&bin_one);
                    c.lc_blob.push(item.lifecycle);
                    c.vf_blob.extend_from_slice(&item.valid_from.to_le_bytes());
                    c.vu_blob.extend_from_slice(&item.valid_until.to_le_bytes());
                    c.ca_blob.extend_from_slice(&item.created_at.to_le_bytes());
                    append_len_prefixed_str(&mut c.statuses_blob, item.status, "status")?;

                    c.min_vf = c.min_vf.min(item.valid_from);
                    c.max_vu = c.max_vu.max(item.valid_until);
                    c.min_ca = c.min_ca.min(item.created_at);
                    c.max_ca = c.max_ca.max(item.created_at);

                    for (i, &val) in item.vector.iter().enumerate() {
                        f32_buf[i * 4..(i + 1) * 4].copy_from_slice(&val.to_le_bytes());
                    }
                    if let Some(ref mut sq8_blob) = sq8_chunk_blob {
                        quantize_sq8(item.vector, &mut sq8_one);
                        sq8_blob.extend_from_slice(&sq8_one);
                    }
                    f32_stmt.execute(rusqlite::params![item.rowid, f32_buf.as_slice()])?;
                    loc_stmt.execute(rusqlite::params![
                        item.rowid,
                        chunk_id,
                        slot as i64,
                        item.created_at,
                        item.status
                    ])?;

                    // Extend every existing/late attr key for this slot (None if omitted).
                    for (k, slots) in chunk_attrs.iter_mut() {
                        let found = item
                            .attrs
                            .iter()
                            .find(|&&(ik, _)| ik == k.as_str())
                            .map(|&(_, v)| v.to_string());
                        slots.push(found);
                    }

                    c.row_count += 1;
                    c.live_count += 1;
                    if item.lifecycle == 0 {
                        c.active_head_count += 1;
                    }
                }

                if has_ahc {
                    sp.execute(
                        "UPDATE _fathomdb_vector_chunks
                     SET row_count = ?2, live_count = ?3, active_head_count = ?4,
                         min_valid_from = ?5, max_valid_until = ?6,
                         min_created_at = ?7, max_created_at = ?8,
                         rowids_blob = ?9, bin_blob = ?10, active_mask = ?11,
                         lifecycle_blob = ?12, valid_from_blob = ?13, valid_until_blob = ?14,
                         created_at_blob = ?15, statuses_blob = ?16
                     WHERE chunk_id = ?1",
                        rusqlite::params![
                            chunk_id,
                            c.row_count as i64,
                            c.live_count as i64,
                            c.active_head_count as i64,
                            c.min_vf,
                            c.max_vu,
                            c.min_ca,
                            c.max_ca,
                            c.rowids_blob.as_slice(),
                            c.bin_blob.as_slice(),
                            c.active_mask.as_slice(),
                            c.lc_blob.as_slice(),
                            c.vf_blob.as_slice(),
                            c.vu_blob.as_slice(),
                            c.ca_blob.as_slice(),
                            c.statuses_blob.as_slice(),
                        ],
                    )?;
                } else {
                    sp.execute(
                        "UPDATE _fathomdb_vector_chunks
                     SET row_count = ?2, live_count = ?3,
                         min_valid_from = ?4, max_valid_until = ?5,
                         min_created_at = ?6, max_created_at = ?7,
                         rowids_blob = ?8, bin_blob = ?9, active_mask = ?10,
                         lifecycle_blob = ?11, valid_from_blob = ?12, valid_until_blob = ?13,
                         created_at_blob = ?14, statuses_blob = ?15
                     WHERE chunk_id = ?1",
                        rusqlite::params![
                            chunk_id,
                            c.row_count as i64,
                            c.live_count as i64,
                            c.min_vf,
                            c.max_vu,
                            c.min_ca,
                            c.max_ca,
                            c.rowids_blob.as_slice(),
                            c.bin_blob.as_slice(),
                            c.active_mask.as_slice(),
                            c.lc_blob.as_slice(),
                            c.vf_blob.as_slice(),
                            c.vu_blob.as_slice(),
                            c.ca_blob.as_slice(),
                            c.statuses_blob.as_slice(),
                        ],
                    )?;
                }
                if let Some(ref sq8_blob) = sq8_chunk_blob {
                    sp.execute(
                        "UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = ?2 WHERE chunk_id = ?1",
                        rusqlite::params![chunk_id, sq8_blob.as_slice()],
                    )?;
                }
                for (k, slots) in &chunk_attrs {
                    let encoded = encode_attr_slots(slots)?;
                    attr_upsert_stmt.execute(rusqlite::params![chunk_id, k, encoded.as_slice()])?;
                }
                idx = take;
            }

            let mut chunk_stmt = sp.prepare_cached(if has_ahc {
                "INSERT INTO _fathomdb_vector_chunks(
                scope, kind, source_type, row_count, live_count, active_head_count,
                min_valid_from, max_valid_until, min_created_at, max_created_at,
                rowids_blob, bin_blob, active_mask,
                lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                statuses_blob, quant_factors_blob
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, NULL)
             RETURNING chunk_id"
            } else {
                "INSERT INTO _fathomdb_vector_chunks(
                scope, kind, source_type, row_count, live_count,
                min_valid_from, max_valid_until, min_created_at, max_created_at,
                rowids_blob, bin_blob, active_mask,
                lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                statuses_blob, quant_factors_blob
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, NULL)
             RETURNING chunk_id"
            })?;
            let mut sq8_ins_stmt = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_chunk_sq8(chunk_id, sq8_blob) VALUES (?1, ?2)",
            )?;

            let mut rowids_buf = Vec::with_capacity(meta.chunk_rows * 8);
            let mut bin_buf = Vec::with_capacity(meta.chunk_rows * bin_bytes);
            let mut lc_buf = Vec::with_capacity(meta.chunk_rows);
            let mut vf_buf = Vec::with_capacity(meta.chunk_rows * 8);
            let mut vu_buf = Vec::with_capacity(meta.chunk_rows * 8);
            let mut ca_buf = Vec::with_capacity(meta.chunk_rows * 8);
            let mut st_buf = Vec::with_capacity(meta.chunk_rows * 2);
            let mut sq8_chunk_buf = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                Vec::with_capacity(meta.chunk_rows * sq8_stride)
            } else {
                Vec::new()
            };

            for chunk in items[idx..].chunks(meta.chunk_rows) {
                rowids_buf.clear();
                bin_buf.clear();
                lc_buf.clear();
                vf_buf.clear();
                vu_buf.clear();
                ca_buf.clear();
                st_buf.clear();
                sq8_chunk_buf.clear();

                let count = chunk.len();
                let mask_len = count.div_ceil(8);
                let mut active_mask = vec![0xffu8; mask_len];
                let rem = count & 7;
                if rem != 0 {
                    active_mask[mask_len - 1] = (1u8 << rem) - 1;
                }

                let mut min_vf = i64::MAX;
                let mut max_vu = i64::MIN;
                let mut min_ca = i64::MAX;
                let mut max_ca = i64::MIN;
                let mut chunk_keys: BTreeSet<&str> = BTreeSet::new();

                for item in chunk {
                    rowids_buf.extend_from_slice(&item.rowid.to_le_bytes());
                    quantize_with_optional_mean(item.vector, mean_ref, &mut bin_one);
                    bin_buf.extend_from_slice(&bin_one);
                    lc_buf.push(item.lifecycle);
                    vf_buf.extend_from_slice(&item.valid_from.to_le_bytes());
                    vu_buf.extend_from_slice(&item.valid_until.to_le_bytes());
                    ca_buf.extend_from_slice(&item.created_at.to_le_bytes());
                    append_len_prefixed_str(&mut st_buf, item.status, "status")?;

                    min_vf = min_vf.min(item.valid_from);
                    max_vu = max_vu.max(item.valid_until);
                    min_ca = min_ca.min(item.created_at);
                    max_ca = max_ca.max(item.created_at);

                    for (i, &val) in item.vector.iter().enumerate() {
                        f32_buf[i * 4..(i + 1) * 4].copy_from_slice(&val.to_le_bytes());
                    }
                    if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                        quantize_sq8(item.vector, &mut sq8_one);
                        sq8_chunk_buf.extend_from_slice(&sq8_one);
                    }
                    f32_stmt.execute(rusqlite::params![item.rowid, f32_buf.as_slice()])?;
                    for &(k, _) in item.attrs {
                        chunk_keys.insert(k);
                    }
                }

                let active_head_count = chunk.iter().filter(|item| item.lifecycle == 0).count();
                let chunk_id: i64 = if has_ahc {
                    chunk_stmt.query_row(
                        rusqlite::params![
                            scope,
                            kind,
                            source_type,
                            count as i64,
                            count as i64,
                            active_head_count as i64,
                            min_vf,
                            max_vu,
                            min_ca,
                            max_ca,
                            rowids_buf.as_slice(),
                            bin_buf.as_slice(),
                            active_mask.as_slice(),
                            lc_buf.as_slice(),
                            vf_buf.as_slice(),
                            vu_buf.as_slice(),
                            ca_buf.as_slice(),
                            st_buf.as_slice(),
                        ],
                        |r| r.get(0),
                    )?
                } else {
                    chunk_stmt.query_row(
                        rusqlite::params![
                            scope,
                            kind,
                            source_type,
                            count as i64,
                            count as i64,
                            min_vf,
                            max_vu,
                            min_ca,
                            max_ca,
                            rowids_buf.as_slice(),
                            bin_buf.as_slice(),
                            active_mask.as_slice(),
                            lc_buf.as_slice(),
                            vf_buf.as_slice(),
                            vu_buf.as_slice(),
                            ca_buf.as_slice(),
                            st_buf.as_slice(),
                        ],
                        |r| r.get(0),
                    )?
                };
                if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                    sq8_ins_stmt.execute(rusqlite::params![chunk_id, sq8_chunk_buf.as_slice()])?;
                }
                for k in chunk_keys {
                    let slots: Vec<Option<&str>> = chunk
                        .iter()
                        .map(|item| item.attrs.iter().find(|&&(ik, _)| ik == k).map(|&(_, v)| v))
                        .collect();
                    let encoded = encode_attr_slots(&slots)?;
                    attr_upsert_stmt.execute(rusqlite::params![chunk_id, k, encoded.as_slice()])?;
                }
                for (slot, item) in chunk.iter().enumerate() {
                    loc_stmt.execute(rusqlite::params![
                        item.rowid,
                        chunk_id,
                        slot as i64,
                        item.created_at,
                        item.status
                    ])?;
                }
            }
            drop(f32_stmt);
            drop(loc_stmt);
            drop(attr_upsert_stmt);
            drop(chunk_stmt);
            drop(sq8_ins_stmt);
            Ok(())
        })
    }

    #[cfg(test)]
    pub(crate) fn read_attr_for_slot_for_test(
        conn: &Connection,
        chunk_id: i64,
        attr_key: &str,
        slot: usize,
    ) -> Result<Option<String>, PackedVecError> {
        let row_count: i64 = conn.query_row(
            "SELECT row_count FROM _fathomdb_vector_chunks WHERE chunk_id = ?1",
            [chunk_id],
            |r| r.get(0),
        )?;
        let blob: Option<Vec<u8>> = conn
            .query_row(
                "SELECT values_blob FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1 AND attr_key = ?2",
                rusqlite::params![chunk_id, attr_key],
                |r| r.get(0),
            )
            .optional()?;
        let Some(blob) = blob else {
            return Ok(None);
        };
        let slots = decode_attr_slots(chunk_id, attr_key, row_count as usize, &blob)?;
        Ok(slots.get(slot).cloned().flatten())
    }

    pub(crate) fn upsert_batch(
        tx: &mut Transaction<'_>,
        scope: &str,
        kind: &str,
        items: &[PackedVecItem<'_>],
    ) -> Result<(), PackedVecError> {
        let source_type = if kind == "edge_fact" { "edge_fact" } else { "article" };
        Self::upsert_batch_with_source_type(tx, scope, kind, source_type, items)
    }

    fn validate_row_loc_slot(
        chunk_id: i64,
        c: &ChunkRow,
        slot_i64: i64,
        expected_rowid: i64,
    ) -> Result<usize, PackedVecError> {
        if slot_i64 < 0 || slot_i64 >= c.row_count as i64 {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!("slot {slot_i64} out of range 0..{}", c.row_count),
            });
        }
        let slot = slot_i64 as usize;
        if (c.active_mask[slot >> 3] >> (slot & 7)) & 1 == 0 {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "row_loc points to inactive slot {slot} for rowid={expected_rowid}"
                ),
            });
        }
        let stored_rowid =
            i64::from_le_bytes(c.rowids_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
        if stored_rowid != expected_rowid {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "row_loc slot {slot} rowid mismatch: expected {expected_rowid}, found {stored_rowid}"
                ),
            });
        }
        Ok(slot)
    }

    fn validate_active_mask_popcount(
        chunk_id: i64,
        c: &ChunkRow,
        op: &str,
    ) -> Result<usize, PackedVecError> {
        let mut active_popcount = 0usize;
        let mut active_head_popcount = 0usize;
        for s in 0..c.row_count {
            if (c.active_mask[s >> 3] & (1u8 << (s & 7))) != 0 {
                active_popcount += 1;
                if c.lc_blob[s] == 0 {
                    active_head_popcount += 1;
                }
            }
        }
        if active_popcount != c.live_count {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "active_mask popcount {active_popcount} != live_count {} before {op}",
                    c.live_count
                ),
            });
        }
        if active_head_popcount != c.active_head_count {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "active_head popcount {active_head_popcount} != active_head_count {} before {op}",
                    c.active_head_count
                ),
            });
        }
        Ok(active_popcount)
    }

    /// O(1) in-place lifecycle & validity update without rewriting `f32` or `sq8`
    /// payloads or fragmenting chunks.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn update_eligibility_for_rowid(
        tx: &mut Transaction<'_>,
        rowid: i64,
        lifecycle: u8,
        valid_from: i64,
        valid_until: i64,
    ) -> Result<(), PackedVecError> {
        Self::update_eligibility_for_rowid_on_conn(tx, rowid, lifecycle, valid_from, valid_until)
    }

    pub(crate) fn update_eligibility_for_rowid_on_conn(
        conn: &Connection,
        rowid: i64,
        lifecycle: u8,
        valid_from: i64,
        valid_until: i64,
    ) -> Result<(), PackedVecError> {
        if lifecycle & !3 != 0 {
            return Err(PackedVecError::InvalidInput(format!("invalid lifecycle {lifecycle}")));
        }
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        Self::with_savepoint(conn, "fathomdb_packed_elig", |sp| {
            let has_ahc = Self::chunks_table_has_active_head_count(sp)?;
            let loc: Option<(i64, i64)> = sp
                .query_row(
                    "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
                    [rowid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((chunk_id, slot_i64)) = loc else {
                return Err(PackedVecError::NotFound(rowid));
            };
            let mut c =
                Self::load_chunk_row_inner(sp, chunk_id, meta.chunk_rows, bin_bytes, has_ahc)?;
            Self::validate_active_mask_popcount(chunk_id, &c, "eligibility update")?;
            let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;
            let old_lc = c.lc_blob[slot];
            let new_active_head_count = match (old_lc == 0, lifecycle == 0) {
                (true, false) => c.active_head_count.checked_sub(1).ok_or_else(|| {
                    PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!(
                            "eligibility update of rowid={rowid} underflows active_head_count"
                        ),
                    }
                })?,
                (false, true) => c.active_head_count + 1,
                _ => c.active_head_count,
            };
            c.lc_blob[slot] = lifecycle;
            c.vf_blob[slot * 8..(slot + 1) * 8].copy_from_slice(&valid_from.to_le_bytes());
            c.vu_blob[slot * 8..(slot + 1) * 8].copy_from_slice(&valid_until.to_le_bytes());
            let (min_vf, max_vu, min_ca, max_ca) = recompute_chunk_zone_maps(
                c.row_count,
                &c.active_mask,
                &c.vf_blob,
                &c.vu_blob,
                &c.ca_blob,
            );
            if has_ahc {
                sp.execute(
                    "UPDATE _fathomdb_vector_chunks
                     SET active_head_count = ?2,
                         min_valid_from = ?3, max_valid_until = ?4,
                         min_created_at = ?5, max_created_at = ?6,
                         lifecycle_blob = ?7, valid_from_blob = ?8, valid_until_blob = ?9
                     WHERE chunk_id = ?1",
                    rusqlite::params![
                        chunk_id,
                        new_active_head_count as i64,
                        min_vf,
                        max_vu,
                        min_ca,
                        max_ca,
                        c.lc_blob.as_slice(),
                        c.vf_blob.as_slice(),
                        c.vu_blob.as_slice(),
                    ],
                )?;
            } else {
                sp.execute(
                    "UPDATE _fathomdb_vector_chunks
                     SET min_valid_from = ?2, max_valid_until = ?3,
                         min_created_at = ?4, max_created_at = ?5,
                         lifecycle_blob = ?6, valid_from_blob = ?7, valid_until_blob = ?8
                     WHERE chunk_id = ?1",
                    rusqlite::params![
                        chunk_id,
                        min_vf,
                        max_vu,
                        min_ca,
                        max_ca,
                        c.lc_blob.as_slice(),
                        c.vf_blob.as_slice(),
                        c.vu_blob.as_slice(),
                    ],
                )?;
            }
            Ok(())
        })
    }

    /// Batch in-place lifecycle & validity update across multiple rowids inside one
    /// SAVEPOINT, grouping by `chunk_id` so each affected chunk's `lifecycle_blob`,
    /// `valid_from_blob`, `valid_until_blob`, zone maps, and `active_head_count`
    /// are loaded, validated, and written at most once per chunk.
    ///
    /// Missing rowids (`_fathomdb_vector_row_loc` absent) are skipped so callers can
    /// pass batches that include unembedded rows without spurious failures.
    pub(crate) fn update_eligibility_for_rowids_batch_on_conn(
        conn: &Connection,
        entries: &[(i64, u8, i64, i64)],
    ) -> Result<usize, PackedVecError> {
        if entries.is_empty() {
            return Ok(0);
        }
        for &(_, lifecycle, _, _) in entries {
            if lifecycle & !3 != 0 {
                return Err(PackedVecError::InvalidInput(format!("invalid lifecycle {lifecycle}")));
            }
        }
        type ChunkEligibilityUpdates = Vec<(i64, i64, u8, i64, i64)>;
        let mut by_chunk: std::collections::BTreeMap<i64, ChunkEligibilityUpdates> =
            std::collections::BTreeMap::new();
        {
            let mut loc_stmt = conn.prepare_cached(
                "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
            )?;
            for &(rowid, lifecycle, valid_from, valid_until) in entries {
                let loc: Option<(i64, i64)> =
                    loc_stmt.query_row([rowid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                if let Some((chunk_id, slot_i64)) = loc {
                    by_chunk.entry(chunk_id).or_default().push((
                        rowid,
                        slot_i64,
                        lifecycle,
                        valid_from,
                        valid_until,
                    ));
                }
            }
        }
        if by_chunk.is_empty() {
            return Ok(0);
        }
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        Self::with_savepoint(conn, "fathomdb_packed_elig_batch", |sp| {
            let has_ahc = Self::chunks_table_has_active_head_count(sp)?;
            let mut updated = 0usize;
            for (chunk_id, chunk_entries) in by_chunk {
                let mut c =
                    Self::load_chunk_row_inner(sp, chunk_id, meta.chunk_rows, bin_bytes, has_ahc)?;
                let active_popcount =
                    Self::validate_active_mask_popcount(chunk_id, &c, "batch eligibility update")?;
                let mut new_active_head_count = c.active_head_count;
                for (rowid, slot_i64, lifecycle, valid_from, valid_until) in chunk_entries {
                    let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;
                    let old_lc = c.lc_blob[slot];
                    new_active_head_count = match (old_lc == 0, lifecycle == 0) {
                        (true, false) => new_active_head_count.checked_sub(1).ok_or_else(|| {
                            PackedVecError::CorruptChunk {
                                chunk_id,
                                reason: format!(
                                    "batch eligibility update of rowid={rowid} underflows active_head_count"
                                ),
                            }
                        })?,
                        (false, true) => {
                            let next = new_active_head_count.checked_add(1).ok_or_else(|| {
                                PackedVecError::CorruptChunk {
                                    chunk_id,
                                    reason: format!(
                                        "batch eligibility update of rowid={rowid} overflows active_head_count"
                                    ),
                                }
                            })?;
                            if next > active_popcount {
                                return Err(PackedVecError::CorruptChunk {
                                    chunk_id,
                                    reason: format!(
                                        "batch eligibility update of rowid={rowid} exceeds active_mask popcount {active_popcount}"
                                    ),
                                });
                            }
                            next
                        }
                        _ => new_active_head_count,
                    };
                    c.lc_blob[slot] = lifecycle;
                    c.vf_blob[slot * 8..(slot + 1) * 8].copy_from_slice(&valid_from.to_le_bytes());
                    c.vu_blob[slot * 8..(slot + 1) * 8].copy_from_slice(&valid_until.to_le_bytes());
                    updated += 1;
                }
                let (min_vf, max_vu, min_ca, max_ca) = recompute_chunk_zone_maps(
                    c.row_count,
                    &c.active_mask,
                    &c.vf_blob,
                    &c.vu_blob,
                    &c.ca_blob,
                );
                if has_ahc {
                    sp.prepare_cached(
                        "UPDATE _fathomdb_vector_chunks
                         SET active_head_count = ?2,
                             min_valid_from = ?3, max_valid_until = ?4,
                             min_created_at = ?5, max_created_at = ?6,
                             lifecycle_blob = ?7, valid_from_blob = ?8, valid_until_blob = ?9
                         WHERE chunk_id = ?1",
                    )?
                    .execute(rusqlite::params![
                        chunk_id,
                        new_active_head_count as i64,
                        min_vf,
                        max_vu,
                        min_ca,
                        max_ca,
                        c.lc_blob.as_slice(),
                        c.vf_blob.as_slice(),
                        c.vu_blob.as_slice(),
                    ])?;
                } else {
                    sp.prepare_cached(
                        "UPDATE _fathomdb_vector_chunks
                         SET min_valid_from = ?2, max_valid_until = ?3,
                             min_created_at = ?4, max_created_at = ?5,
                             lifecycle_blob = ?6, valid_from_blob = ?7, valid_until_blob = ?8
                         WHERE chunk_id = ?1",
                    )?
                    .execute(rusqlite::params![
                        chunk_id,
                        min_vf,
                        max_vu,
                        min_ca,
                        max_ca,
                        c.lc_blob.as_slice(),
                        c.vf_blob.as_slice(),
                        c.vu_blob.as_slice(),
                    ])?;
                }
            }
            Ok(updated)
        })
    }

    /// Replace one live row's `_fathomdb_vector_chunk_attrs` values in place
    /// (backfilling late-appearing keys across prior chunk slots and pruning keys
    /// that have zero remaining present slots in the chunk).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn update_attrs_for_rowid(
        tx: &mut Transaction<'_>,
        rowid: i64,
        attrs: &[(&str, &str)],
    ) -> Result<(), PackedVecError> {
        Self::update_attrs_for_rowid_on_conn(tx, rowid, attrs)
    }

    pub(crate) fn update_attrs_for_rowid_on_conn(
        conn: &Connection,
        rowid: i64,
        attrs: &[(&str, &str)],
    ) -> Result<(), PackedVecError> {
        validate_attrs_input(attrs)?;
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        Self::with_savepoint(conn, "fathomdb_packed_attrs", |sp| {
            let loc: Option<(i64, i64)> = sp
                .query_row(
                    "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
                    [rowid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((chunk_id, slot_i64)) = loc else {
                return Err(PackedVecError::NotFound(rowid));
            };
            let c = Self::load_chunk_row(sp, chunk_id, meta.chunk_rows, bin_bytes)?;
            Self::validate_active_mask_popcount(chunk_id, &c, "attrs update")?;
            let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;

            let mut chunk_attrs = Self::load_all_chunk_attrs(sp, chunk_id, c.row_count)?;
            let new_map: HashMap<&str, &str> = attrs.iter().copied().collect();
            for &k in new_map.keys() {
                // Late-appearing attr_key backfills all slots as absent first.
                chunk_attrs.entry(k.to_string()).or_insert_with(|| vec![None; c.row_count]);
            }

            let mut upsert_stmt = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(chunk_id, attr_key) DO UPDATE SET values_blob = excluded.values_blob",
            )?;
            let mut delete_stmt = sp.prepare_cached(
                "DELETE FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1 AND attr_key = ?2",
            )?;

            for (k, mut slots) in chunk_attrs {
                slots[slot] = new_map.get(k.as_str()).map(|v| (*v).to_string());
                if slots.iter().any(Option::is_some) {
                    let encoded = encode_attr_slots(&slots)?;
                    upsert_stmt.execute(rusqlite::params![chunk_id, k, encoded.as_slice()])?;
                } else {
                    delete_stmt.execute(rusqlite::params![chunk_id, k])?;
                }
            }
            Ok(())
        })
    }

    /// Replace multiple live slots' `_fathomdb_vector_chunk_attrs` values in a single
    /// chunk inside one SAVEPOINT, loading and writing each touched attr row once per
    /// chunk and pruning any `(chunk_id, attr_key)` row whose slots become all `None`.
    pub(crate) fn update_attrs_for_chunk_batch_on_conn(
        conn: &Connection,
        chunk_id: i64,
        updates: &[(usize, &[(&str, &str)])],
    ) -> Result<(), PackedVecError> {
        if updates.is_empty() {
            return Ok(());
        }
        for &(_, attrs) in updates {
            validate_attrs_input(attrs)?;
        }
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        Self::with_savepoint(conn, "fathomdb_packed_attrs_batch", |sp| {
            let c = Self::load_chunk_row(sp, chunk_id, meta.chunk_rows, bin_bytes)?;
            Self::validate_active_mask_popcount(chunk_id, &c, "attrs batch update")?;
            for &(slot, _) in updates {
                if slot >= c.row_count {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("batch attr slot {slot} out of range 0..{}", c.row_count),
                    });
                }
                if (c.active_mask[slot >> 3] >> (slot & 7)) & 1 == 0 {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("batch attr update targets inactive slot {slot}"),
                    });
                }
            }

            let mut chunk_attrs = Self::load_all_chunk_attrs(sp, chunk_id, c.row_count)?;
            for &(_, attrs) in updates {
                for &(k, _) in attrs {
                    chunk_attrs.entry(k.to_string()).or_insert_with(|| vec![None; c.row_count]);
                }
            }

            for &(slot, attrs) in updates {
                let new_map: HashMap<&str, &str> = attrs.iter().copied().collect();
                for (k, slots) in chunk_attrs.iter_mut() {
                    slots[slot] = new_map.get(k.as_str()).map(|v| (*v).to_string());
                }
            }

            let mut upsert_stmt = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(chunk_id, attr_key) DO UPDATE SET values_blob = excluded.values_blob",
            )?;
            let mut delete_stmt = sp.prepare_cached(
                "DELETE FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1 AND attr_key = ?2",
            )?;

            for (k, slots) in chunk_attrs {
                if slots.iter().any(Option::is_some) {
                    let encoded = encode_attr_slots(&slots)?;
                    upsert_stmt.execute(rusqlite::params![chunk_id, k, encoded.as_slice()])?;
                } else {
                    delete_stmt.execute(rusqlite::params![chunk_id, k])?;
                }
            }
            Ok(())
        })
    }

    /// Delete any `_fathomdb_vector_chunk_attrs` rows whose `attr_key` is not in `active_keys`.
    pub(crate) fn prune_unregistered_chunk_attrs_on_conn(
        conn: &Connection,
        active_keys: &[String],
    ) -> Result<usize, PackedVecError> {
        let keep: BTreeSet<&str> = active_keys.iter().map(String::as_str).collect();
        let existing_keys: Vec<String> = {
            let mut stmt =
                conn.prepare("SELECT DISTINCT attr_key FROM _fathomdb_vector_chunk_attrs")?;
            let rows = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
            rows
        };
        let mut deleted = 0usize;
        for key in existing_keys {
            if !keep.contains(key.as_str()) {
                deleted += conn.execute(
                    "DELETE FROM _fathomdb_vector_chunk_attrs WHERE attr_key = ?1",
                    [key.as_str()],
                )?;
            }
        }
        Ok(deleted)
    }

    /// Delete a vector by rowid inside a SAVEPOINT, zeroing its binary, metadata,
    /// status, sibling SQ8, and dynamic attr slots for GDPR erasure (`PRAGMA secure_delete = ON`),
    /// recomputing tight zone maps, and dropping empty chunks + sibling rows.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn delete_rowid(
        tx: &mut Transaction<'_>,
        rowid: i64,
    ) -> Result<bool, PackedVecError> {
        Self::delete_rowid_by_conn(tx, rowid)
    }

    pub(crate) fn delete_rowid_by_conn(
        conn: &Connection,
        rowid: i64,
    ) -> Result<bool, PackedVecError> {
        let loc_exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc WHERE rowid = ?1)",
            [rowid],
            |r| r.get(0),
        )?;
        if !loc_exists {
            let stray =
                conn.execute("DELETE FROM _fathomdb_vector_f32 WHERE rowid = ?1", [rowid])?;
            return Ok(stray > 0);
        }
        let meta = Self::load_meta(conn)?;
        Self::with_savepoint(conn, "fathomdb_packed_delete", |sp| {
            Self::delete_rowid_on_conn(sp, rowid, meta.dim, meta.chunk_rows, meta.quant_mode)
        })
    }

    /// Delete a batch of vectors by `rowid` inside one SAVEPOINT, grouping by
    /// `chunk_id` so each affected chunk + sibling SQ8/attr row is rewritten or
    /// dropped at most once instead of once per deleted slot.
    pub(crate) fn delete_rowids_batch_by_conn(
        conn: &Connection,
        rowids: &[i64],
    ) -> Result<usize, PackedVecError> {
        if rowids.is_empty() {
            return Ok(0);
        }
        if rowids.len() == 1 {
            return Ok(usize::from(Self::delete_rowid_by_conn(conn, rowids[0])?));
        }

        let mut unique_rowids = rowids.to_vec();
        unique_rowids.sort_unstable();
        unique_rowids.dedup();

        let mut by_chunk: std::collections::BTreeMap<i64, Vec<(i64, i64)>> =
            std::collections::BTreeMap::new();
        let mut unlocated: Vec<i64> = Vec::new();
        {
            let mut loc_stmt = conn.prepare_cached(
                "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
            )?;
            for &rowid in &unique_rowids {
                let loc: Option<(i64, i64)> =
                    loc_stmt.query_row([rowid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                match loc {
                    Some((chunk_id, slot)) => {
                        by_chunk.entry(chunk_id).or_default().push((rowid, slot))
                    }
                    None => unlocated.push(rowid),
                }
            }
        }

        if by_chunk.is_empty() && unlocated.is_empty() {
            return Ok(0);
        }

        let meta = if by_chunk.is_empty() { None } else { Some(Self::load_meta(conn)?) };
        let (chunk_rows, quant_mode, bin_bytes, sq8_stride) = match meta {
            Some(m) => (m.chunk_rows, m.quant_mode, m.dim.div_ceil(8), sq8_stride_for_dim(m.dim)?),
            None => (0, QuantMode::Bin1Sq8F32, 0, 0),
        };

        Self::with_savepoint(conn, "fathomdb_packed_delete_batch", |sp| {
            let has_ahc = Self::chunks_table_has_active_head_count(sp)?;
            // Phase 1: load and validate every target chunk before mutating any table
            // (including unlocated _fathomdb_vector_f32 rows).
            let mut validated_chunks = Vec::with_capacity(by_chunk.len());
            for (&chunk_id, entries) in &by_chunk {
                let c = Self::load_chunk_row_inner(sp, chunk_id, chunk_rows, bin_bytes, has_ahc)?;
                let active_popcount =
                    Self::validate_active_mask_popcount(chunk_id, &c, "batch delete")?;
                let mut slots = Vec::with_capacity(entries.len());
                for &(rowid, slot_i64) in entries {
                    let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;
                    slots.push((rowid, slot));
                }
                let new_live = active_popcount.checked_sub(slots.len()).ok_or_else(|| {
                    PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!(
                            "batch delete count {} exceeds active_mask popcount {active_popcount}",
                            slots.len()
                        ),
                    }
                })?;
                let deleted_active_heads =
                    slots.iter().filter(|&&(_, slot)| c.lc_blob[slot] == 0).count();
                let new_active_heads =
                    c.active_head_count.checked_sub(deleted_active_heads).ok_or_else(|| {
                        PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!(
                                "batch delete active_heads {deleted_active_heads} exceeds active_head_count {}",
                                c.active_head_count
                            ),
                        }
                    })?;
                validated_chunks.push((chunk_id, c, slots, new_live, new_active_heads));
            }

            // Phase 2: apply all deletions atomically inside the savepoint.
            let mut count = 0usize;
            if !unlocated.is_empty() {
                let mut f32_del =
                    sp.prepare_cached("DELETE FROM _fathomdb_vector_f32 WHERE rowid = ?1")?;
                for &rowid in &unlocated {
                    if f32_del.execute([rowid])? > 0 {
                        count += 1;
                    }
                }
            }
            for (chunk_id, mut c, slots, new_live, new_active_heads) in validated_chunks {
                {
                    let mut loc_del =
                        sp.prepare_cached("DELETE FROM _fathomdb_vector_row_loc WHERE rowid = ?1")?;
                    let mut f32_del =
                        sp.prepare_cached("DELETE FROM _fathomdb_vector_f32 WHERE rowid = ?1")?;
                    for &(rowid, _) in &slots {
                        loc_del.execute([rowid])?;
                        f32_del.execute([rowid])?;
                        count += 1;
                    }
                }

                if new_live == 0 {
                    sp.prepare_cached("DELETE FROM _fathomdb_vector_chunks WHERE chunk_id = ?1")?
                        .execute([chunk_id])?;
                    sp.prepare_cached(
                        "DELETE FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = ?1",
                    )?
                    .execute([chunk_id])?;
                    sp.prepare_cached(
                        "DELETE FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1",
                    )?
                    .execute([chunk_id])?;
                } else {
                    let mut zero_slots = vec![false; c.row_count];
                    for &(_, slot) in &slots {
                        zero_slots[slot] = true;
                        c.active_mask[slot >> 3] &= !(1u8 << (slot & 7));
                        c.rowids_blob[slot * 8..(slot + 1) * 8].fill(0);
                        c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes].fill(0);
                        c.lc_blob[slot] = 0;
                        c.vf_blob[slot * 8..(slot + 1) * 8].fill(0);
                        c.vu_blob[slot * 8..(slot + 1) * 8].fill(0);
                        c.ca_blob[slot * 8..(slot + 1) * 8].fill(0);
                    }
                    let new_statuses = rebuild_statuses_blob_zeroing_slots(
                        chunk_id,
                        c.row_count,
                        &c.statuses_blob,
                        &zero_slots,
                    )?;
                    let (min_vf, max_vu, min_ca, max_ca) = recompute_chunk_zone_maps(
                        c.row_count,
                        &c.active_mask,
                        &c.vf_blob,
                        &c.vu_blob,
                        &c.ca_blob,
                    );
                    if has_ahc {
                        sp.prepare_cached(
                            "UPDATE _fathomdb_vector_chunks
                             SET live_count = ?2, active_head_count = ?3,
                                 min_valid_from = ?4, max_valid_until = ?5,
                                 min_created_at = ?6, max_created_at = ?7,
                                 rowids_blob = ?8, bin_blob = ?9, active_mask = ?10,
                                 lifecycle_blob = ?11, valid_from_blob = ?12, valid_until_blob = ?13,
                                 created_at_blob = ?14, statuses_blob = ?15
                             WHERE chunk_id = ?1",
                        )?
                        .execute(rusqlite::params![
                            chunk_id,
                            new_live as i64,
                            new_active_heads as i64,
                            min_vf,
                            max_vu,
                            min_ca,
                            max_ca,
                            c.rowids_blob.as_slice(),
                            c.bin_blob.as_slice(),
                            c.active_mask.as_slice(),
                            c.lc_blob.as_slice(),
                            c.vf_blob.as_slice(),
                            c.vu_blob.as_slice(),
                            c.ca_blob.as_slice(),
                            new_statuses.as_slice(),
                        ])?;
                    } else {
                        sp.prepare_cached(
                            "UPDATE _fathomdb_vector_chunks
                             SET live_count = ?2,
                                 min_valid_from = ?3, max_valid_until = ?4,
                                 min_created_at = ?5, max_created_at = ?6,
                                 rowids_blob = ?7, bin_blob = ?8, active_mask = ?9,
                                 lifecycle_blob = ?10, valid_from_blob = ?11, valid_until_blob = ?12,
                                 created_at_blob = ?13, statuses_blob = ?14
                             WHERE chunk_id = ?1",
                        )?
                        .execute(rusqlite::params![
                            chunk_id,
                            new_live as i64,
                            min_vf,
                            max_vu,
                            min_ca,
                            max_ca,
                            c.rowids_blob.as_slice(),
                            c.bin_blob.as_slice(),
                            c.active_mask.as_slice(),
                            c.lc_blob.as_slice(),
                            c.vf_blob.as_slice(),
                            c.vu_blob.as_slice(),
                            c.ca_blob.as_slice(),
                            new_statuses.as_slice(),
                        ])?;
                    }
                    if quant_mode == QuantMode::Bin1Sq8F32 {
                        let mut sq8_blob =
                            Self::load_chunk_sq8_blob(sp, chunk_id, c.row_count, sq8_stride)?;
                        for &(_, slot) in &slots {
                            sq8_blob[slot * sq8_stride..(slot + 1) * sq8_stride].fill(0);
                        }
                        sp.prepare_cached(
                            "UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = ?2 WHERE chunk_id = ?1",
                        )?
                        .execute(rusqlite::params![chunk_id, sq8_blob.as_slice()])?;
                    }
                    let chunk_attrs = Self::load_all_chunk_attrs(sp, chunk_id, c.row_count)?;
                    for (k, mut attr_slots) in chunk_attrs {
                        for &(_, slot) in &slots {
                            attr_slots[slot] = None;
                        }
                        if attr_slots.iter().any(Option::is_some) {
                            let encoded = encode_attr_slots(&attr_slots)?;
                            sp.prepare_cached(
                                "UPDATE _fathomdb_vector_chunk_attrs SET values_blob = ?3
                                 WHERE chunk_id = ?1 AND attr_key = ?2",
                            )?
                            .execute(rusqlite::params![
                                chunk_id,
                                k,
                                encoded.as_slice()
                            ])?;
                        } else {
                            sp.prepare_cached(
                                "DELETE FROM _fathomdb_vector_chunk_attrs
                                 WHERE chunk_id = ?1 AND attr_key = ?2",
                            )?
                            .execute(rusqlite::params![chunk_id, k])?;
                        }
                    }
                }
            }
            Ok(count)
        })
    }

    fn delete_rowid_on_conn(
        conn: &Connection,
        rowid: i64,
        dim: usize,
        chunk_rows: usize,
        quant_mode: QuantMode,
    ) -> Result<bool, PackedVecError> {
        let has_ahc = Self::chunks_table_has_active_head_count(conn)?;
        Self::delete_rowid_on_conn_inner(conn, rowid, dim, chunk_rows, quant_mode, has_ahc)
    }

    fn delete_rowid_on_conn_inner(
        conn: &Connection,
        rowid: i64,
        dim: usize,
        chunk_rows: usize,
        quant_mode: QuantMode,
        has_ahc: bool,
    ) -> Result<bool, PackedVecError> {
        let loc: Option<(i64, i64)> = conn
            .query_row(
                "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
                [rowid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((chunk_id, slot_i64)) = loc else {
            return Ok(false);
        };
        let bin_bytes = dim.div_ceil(8);
        let sq8_stride = sq8_stride_for_dim(dim)?;
        let mut c = Self::load_chunk_row_inner(conn, chunk_id, chunk_rows, bin_bytes, has_ahc)?;
        let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;
        let active_popcount =
            Self::validate_active_mask_popcount(chunk_id, &c, &format!("delete of rowid={rowid}"))?;

        let new_live =
            active_popcount.checked_sub(1).ok_or_else(|| PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "delete of rowid={rowid} underflows active_mask popcount {active_popcount}"
                ),
            })?;
        let was_active_head = c.lc_blob[slot] == 0;
        let new_active_heads = if was_active_head {
            c.active_head_count.checked_sub(1).ok_or_else(|| PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "delete of rowid={rowid} underflows active_head_count {}",
                    c.active_head_count
                ),
            })?
        } else {
            c.active_head_count
        };

        c.active_mask[slot >> 3] &= !(1u8 << (slot & 7));
        c.rowids_blob[slot * 8..(slot + 1) * 8].fill(0);
        c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes].fill(0);
        c.lc_blob[slot] = 0;
        c.vf_blob[slot * 8..(slot + 1) * 8].fill(0);
        c.vu_blob[slot * 8..(slot + 1) * 8].fill(0);
        c.ca_blob[slot * 8..(slot + 1) * 8].fill(0);
        let new_statuses =
            rebuild_statuses_blob_zeroing_slot(chunk_id, c.row_count, &c.statuses_blob, slot)?;

        conn.execute("DELETE FROM _fathomdb_vector_row_loc WHERE rowid = ?1", [rowid])?;
        conn.execute("DELETE FROM _fathomdb_vector_f32 WHERE rowid = ?1", [rowid])?;

        if new_live == 0 {
            conn.execute("DELETE FROM _fathomdb_vector_chunks WHERE chunk_id = ?1", [chunk_id])?;
            conn.execute("DELETE FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = ?1", [chunk_id])?;
            conn.execute(
                "DELETE FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1",
                [chunk_id],
            )?;
        } else {
            let (min_vf, max_vu, min_ca, max_ca) = recompute_chunk_zone_maps(
                c.row_count,
                &c.active_mask,
                &c.vf_blob,
                &c.vu_blob,
                &c.ca_blob,
            );
            if has_ahc {
                conn.execute(
                    "UPDATE _fathomdb_vector_chunks
                     SET live_count = ?2, active_head_count = ?3,
                         min_valid_from = ?4, max_valid_until = ?5,
                         min_created_at = ?6, max_created_at = ?7,
                         rowids_blob = ?8, bin_blob = ?9, active_mask = ?10,
                         lifecycle_blob = ?11, valid_from_blob = ?12, valid_until_blob = ?13,
                         created_at_blob = ?14, statuses_blob = ?15
                     WHERE chunk_id = ?1",
                    rusqlite::params![
                        chunk_id,
                        new_live as i64,
                        new_active_heads as i64,
                        min_vf,
                        max_vu,
                        min_ca,
                        max_ca,
                        c.rowids_blob.as_slice(),
                        c.bin_blob.as_slice(),
                        c.active_mask.as_slice(),
                        c.lc_blob.as_slice(),
                        c.vf_blob.as_slice(),
                        c.vu_blob.as_slice(),
                        c.ca_blob.as_slice(),
                        new_statuses.as_slice(),
                    ],
                )?;
            } else {
                conn.execute(
                    "UPDATE _fathomdb_vector_chunks
                     SET live_count = ?2,
                         min_valid_from = ?3, max_valid_until = ?4,
                         min_created_at = ?5, max_created_at = ?6,
                         rowids_blob = ?7, bin_blob = ?8, active_mask = ?9,
                         lifecycle_blob = ?10, valid_from_blob = ?11, valid_until_blob = ?12,
                         created_at_blob = ?13, statuses_blob = ?14
                     WHERE chunk_id = ?1",
                    rusqlite::params![
                        chunk_id,
                        new_live as i64,
                        min_vf,
                        max_vu,
                        min_ca,
                        max_ca,
                        c.rowids_blob.as_slice(),
                        c.bin_blob.as_slice(),
                        c.active_mask.as_slice(),
                        c.lc_blob.as_slice(),
                        c.vf_blob.as_slice(),
                        c.vu_blob.as_slice(),
                        c.ca_blob.as_slice(),
                        new_statuses.as_slice(),
                    ],
                )?;
            }
            if quant_mode == QuantMode::Bin1Sq8F32 {
                let mut sq8_blob =
                    Self::load_chunk_sq8_blob(conn, chunk_id, c.row_count, sq8_stride)?;
                sq8_blob[slot * sq8_stride..(slot + 1) * sq8_stride].fill(0);
                conn.execute(
                    "UPDATE _fathomdb_vector_chunk_sq8 SET sq8_blob = ?2 WHERE chunk_id = ?1",
                    rusqlite::params![chunk_id, sq8_blob.as_slice()],
                )?;
            }
            let chunk_attrs = Self::load_all_chunk_attrs(conn, chunk_id, c.row_count)?;
            for (k, mut slots) in chunk_attrs {
                slots[slot] = None;
                if slots.iter().any(Option::is_some) {
                    let encoded = encode_attr_slots(&slots)?;
                    conn.execute(
                        "UPDATE _fathomdb_vector_chunk_attrs SET values_blob = ?3
                         WHERE chunk_id = ?1 AND attr_key = ?2",
                        rusqlite::params![chunk_id, k, encoded.as_slice()],
                    )?;
                } else {
                    conn.execute(
                        "DELETE FROM _fathomdb_vector_chunk_attrs
                         WHERE chunk_id = ?1 AND attr_key = ?2",
                        rusqlite::params![chunk_id, k],
                    )?;
                }
            }
        }
        Ok(true)
    }

    /// Repack sparse chunks where `dead_slots * den >= row_count * num` into
    /// dense chunks and delete old sparse rows (including sibling `_fathomdb_vector_chunk_sq8`
    /// and `_fathomdb_vector_chunk_attrs` rows).
    ///
    /// Pass `max_chunks = Some(n)` to bound WAL churn per maintenance pass.
    /// Fails closed (rolling back the SAVEPOINT) if any live slot lacks a matching
    /// `_fathomdb_vector_row_loc` entry.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn compact_dead_chunks(
        tx: &mut Transaction<'_>,
        min_dead_num: usize,
        min_dead_den: usize,
        max_chunks: Option<usize>,
    ) -> Result<usize, PackedVecError> {
        Self::compact_dead_chunks_on_conn(tx, min_dead_num, min_dead_den, max_chunks)
    }

    pub(crate) fn compact_dead_chunks_on_conn(
        conn: &Connection,
        min_dead_num: usize,
        min_dead_den: usize,
        max_chunks: Option<usize>,
    ) -> Result<usize, PackedVecError> {
        if min_dead_den == 0 {
            return Err(PackedVecError::InvalidInput("compaction denom cannot be 0".into()));
        }
        if max_chunks == Some(0) {
            return Ok(0);
        }
        let has_chunks: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_chunks LIMIT 1)",
            [],
            |r| r.get(0),
        )?;
        if !has_chunks {
            return Ok(0);
        }
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        let sq8_stride = sq8_stride_for_dim(meta.dim)?;
        Self::with_savepoint(conn, "fathomdb_packed_compact", |sp| {
            // Compaction runs post-open on Schema >= 42 (where `active_head_count` is mandatory;
            // `chunks_table_has_active_head_count` fails closed if Schema >= 42 is missing it).
            let has_ahc = Self::chunks_table_has_active_head_count(sp)?;
            let mut sparse_by_group: BTreeMap<(String, String, String), Vec<i64>> = BTreeMap::new();
            let mut selected = 0usize;
            {
                let mut stmt = sp.prepare(
                    "SELECT chunk_id, scope, kind, source_type, row_count, live_count
                     FROM _fathomdb_vector_chunks
                     ORDER BY chunk_id ASC",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    let chunk_id: i64 = r.get(0)?;
                    let scope: String = r.get(1)?;
                    let kind: String = r.get(2)?;
                    let st: String = r.get(3)?;
                    let rc: i64 = r.get(4)?;
                    let lc: i64 = r.get(5)?;
                    if rc <= 0 || lc <= 0 || lc > rc || rc as usize > meta.chunk_rows {
                        return Err(PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!("invalid counts rc={rc} lc={lc}"),
                        });
                    }
                    let dead = (rc - lc) as usize;
                    if dead * min_dead_den >= (rc as usize) * min_dead_num {
                        sparse_by_group.entry((scope, kind, st)).or_default().push(chunk_id);
                        selected += 1;
                        if max_chunks.is_some_and(|limit| selected >= limit) {
                            break;
                        }
                    }
                }
            }

            let mut retired = 0usize;
            let mut loc_check = sp.prepare_cached(
                "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
            )?;
            let mut chunk_ins = sp.prepare_cached(if has_ahc {
                "INSERT INTO _fathomdb_vector_chunks(
                    scope, kind, source_type, row_count, live_count, active_head_count,
                    min_valid_from, max_valid_until, min_created_at, max_created_at,
                    rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob, quant_factors_blob
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, NULL)
                 RETURNING chunk_id"
            } else {
                "INSERT INTO _fathomdb_vector_chunks(
                    scope, kind, source_type, row_count, live_count,
                    min_valid_from, max_valid_until, min_created_at, max_created_at,
                    rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob, quant_factors_blob
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, NULL)
                 RETURNING chunk_id"
            })?;
            let mut sq8_ins = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_chunk_sq8(chunk_id, sq8_blob) VALUES (?1, ?2)",
            )?;
            let mut attr_ins = sp.prepare_cached(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob)
                 VALUES (?1, ?2, ?3)",
            )?;
            let mut loc_upd = sp.prepare_cached(
                "UPDATE _fathomdb_vector_row_loc SET chunk_id = ?2, slot = ?3 WHERE rowid = ?1",
            )?;

            struct LiveSlot {
                rowid: i64,
                bin: Vec<u8>,
                sq8: Option<Vec<u8>>,
                lc: u8,
                vf: i64,
                vu: i64,
                ca: i64,
                status: String,
                attrs: BTreeMap<String, String>,
            }

            for ((scope, kind, st), chunk_ids) in sparse_by_group {
                let mut live_slots: Vec<LiveSlot> = Vec::new();
                for &cid in &chunk_ids {
                    let c =
                        Self::load_chunk_row_inner(sp, cid, meta.chunk_rows, bin_bytes, has_ahc)?;
                    Self::validate_active_mask_popcount(cid, &c, "compaction")?;
                    let sq8_blob = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                        Some(Self::load_chunk_sq8_blob(sp, cid, c.row_count, sq8_stride)?)
                    } else {
                        None
                    };
                    let chunk_attrs = Self::load_all_chunk_attrs(sp, cid, c.row_count)?;
                    for slot in 0..c.row_count {
                        if (c.active_mask[slot >> 3] >> (slot & 7)) & 1 == 0 {
                            continue;
                        }
                        let rowid = i64::from_le_bytes(
                            c.rowids_blob[slot * 8..(slot + 1) * 8].try_into().unwrap(),
                        );
                        let loc: Option<(i64, i64)> = loc_check
                            .query_row([rowid], |r| Ok((r.get(0)?, r.get(1)?)))
                            .optional()?;
                        if loc != Some((cid, slot as i64)) {
                            return Err(PackedVecError::CorruptChunk {
                                chunk_id: cid,
                                reason: format!(
                                    "missing or mismatched _fathomdb_vector_row_loc for rowid={rowid} during compaction"
                                ),
                            });
                        }
                        let (st_s, st_e) = c.status_ranges[slot];
                        let status = std::str::from_utf8(&c.statuses_blob[st_s..st_e])
                            .map_err(|_| PackedVecError::CorruptChunk {
                                chunk_id: cid,
                                reason: format!("invalid utf8 status at slot {slot}"),
                            })?
                            .to_string();
                        let mut attrs = BTreeMap::new();
                        for (k, slots) in &chunk_attrs {
                            if let Some(ref val) = slots[slot] {
                                attrs.insert(k.clone(), val.clone());
                            }
                        }
                        live_slots.push(LiveSlot {
                            rowid,
                            bin: c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes].to_vec(),
                            sq8: sq8_blob
                                .as_ref()
                                .map(|b| b[slot * sq8_stride..(slot + 1) * sq8_stride].to_vec()),
                            lc: c.lc_blob[slot],
                            vf: i64::from_le_bytes(
                                c.vf_blob[slot * 8..(slot + 1) * 8].try_into().unwrap(),
                            ),
                            vu: i64::from_le_bytes(
                                c.vu_blob[slot * 8..(slot + 1) * 8].try_into().unwrap(),
                            ),
                            ca: i64::from_le_bytes(
                                c.ca_blob[slot * 8..(slot + 1) * 8].try_into().unwrap(),
                            ),
                            status,
                            attrs,
                        });
                    }
                    sp.execute("DELETE FROM _fathomdb_vector_chunks WHERE chunk_id = ?1", [cid])?;
                    sp.execute(
                        "DELETE FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = ?1",
                        [cid],
                    )?;
                    sp.execute(
                        "DELETE FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1",
                        [cid],
                    )?;
                    retired += 1;
                }

                for group in live_slots.chunks(meta.chunk_rows) {
                    let count = group.len();
                    let mut rowids_buf = Vec::with_capacity(count * 8);
                    let mut bin_buf = Vec::with_capacity(count * bin_bytes);
                    let mut sq8_buf = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                        Vec::with_capacity(count * sq8_stride)
                    } else {
                        Vec::new()
                    };
                    let mut lc_buf = Vec::with_capacity(count);
                    let mut vf_buf = Vec::with_capacity(count * 8);
                    let mut vu_buf = Vec::with_capacity(count * 8);
                    let mut ca_buf = Vec::with_capacity(count * 8);
                    let mut st_buf = Vec::with_capacity(count * 2);
                    let mask_len = count.div_ceil(8);
                    let mut mask = vec![0xffu8; mask_len];
                    let rem = count & 7;
                    if rem != 0 {
                        mask[mask_len - 1] = (1u8 << rem) - 1;
                    }
                    let mut min_vf = i64::MAX;
                    let mut max_vu = i64::MIN;
                    let mut min_ca = i64::MAX;
                    let mut max_ca = i64::MIN;
                    let mut group_keys: BTreeSet<&str> = BTreeSet::new();

                    for item in group {
                        rowids_buf.extend_from_slice(&item.rowid.to_le_bytes());
                        bin_buf.extend_from_slice(&item.bin);
                        if let Some(ref sq8) = item.sq8 {
                            sq8_buf.extend_from_slice(sq8);
                        }
                        lc_buf.push(item.lc);
                        vf_buf.extend_from_slice(&item.vf.to_le_bytes());
                        vu_buf.extend_from_slice(&item.vu.to_le_bytes());
                        ca_buf.extend_from_slice(&item.ca.to_le_bytes());
                        append_len_prefixed_str(&mut st_buf, &item.status, "status")?;
                        min_vf = min_vf.min(item.vf);
                        max_vu = max_vu.max(item.vu);
                        min_ca = min_ca.min(item.ca);
                        max_ca = max_ca.max(item.ca);
                        for k in item.attrs.keys() {
                            group_keys.insert(k.as_str());
                        }
                    }
                    let active_head_count = group.iter().filter(|item| item.lc == 0).count();
                    let new_cid: i64 = if has_ahc {
                        chunk_ins.query_row(
                            rusqlite::params![
                                scope,
                                kind,
                                st,
                                count as i64,
                                count as i64,
                                active_head_count as i64,
                                min_vf,
                                max_vu,
                                min_ca,
                                max_ca,
                                rowids_buf.as_slice(),
                                bin_buf.as_slice(),
                                mask.as_slice(),
                                lc_buf.as_slice(),
                                vf_buf.as_slice(),
                                vu_buf.as_slice(),
                                ca_buf.as_slice(),
                                st_buf.as_slice(),
                            ],
                            |r| r.get(0),
                        )?
                    } else {
                        chunk_ins.query_row(
                            rusqlite::params![
                                scope,
                                kind,
                                st,
                                count as i64,
                                count as i64,
                                min_vf,
                                max_vu,
                                min_ca,
                                max_ca,
                                rowids_buf.as_slice(),
                                bin_buf.as_slice(),
                                mask.as_slice(),
                                lc_buf.as_slice(),
                                vf_buf.as_slice(),
                                vu_buf.as_slice(),
                                ca_buf.as_slice(),
                                st_buf.as_slice(),
                            ],
                            |r| r.get(0),
                        )?
                    };
                    if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                        sq8_ins.execute(rusqlite::params![new_cid, sq8_buf.as_slice()])?;
                    }
                    for k in group_keys {
                        let slots: Vec<Option<&str>> = group
                            .iter()
                            .map(|item| item.attrs.get(k).map(String::as_str))
                            .collect();
                        let encoded = encode_attr_slots(&slots)?;
                        attr_ins.execute(rusqlite::params![new_cid, k, encoded.as_slice()])?;
                    }
                    for (slot, item) in group.iter().enumerate() {
                        let updated =
                            loc_upd.execute(rusqlite::params![item.rowid, new_cid, slot as i64])?;
                        if updated != 1 {
                            return Err(PackedVecError::CorruptChunk {
                                chunk_id: new_cid,
                                reason: format!(
                                    "loc_upd affected {updated} rows for rowid={}",
                                    item.rowid
                                ),
                            });
                        }
                    }
                }
            }
            Ok(retired)
        })
    }

    /// Internal `&[f32]` vector query seam (`S8-P1`): reads vector metadata directly
    /// from `_fathomdb_embedder_profiles` without requiring a live `EmbedDispatcher`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn search_filtered_with_explain(
        conn: &Connection,
        filter: &PackedSearchFilter<'_>,
        query_f32: &[f32],
        top_k_bit: usize,
        final_limit: usize,
        explain_cosine: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        Self::search_filtered_with_explain_inner(
            conn,
            filter,
            query_f32,
            top_k_bit,
            final_limit,
            explain_cosine,
            true,
        )
    }

    /// Vector-arm search seam (`EXT-P2-05`): prunes SQ8 shortlist using `hydration_target`
    /// (`sq8_keep = hydration_target.saturating_mul(4).max(32).min(heap.len())`) before
    /// `_fathomdb_vector_f32` lookups, returning all already-rescored sorted hits without
    /// truncating to `hydration_target` so post-hydration eligibility filtering retains headroom.
    pub(crate) fn search_filtered_for_vector_arm(
        conn: &Connection,
        filter: &PackedSearchFilter<'_>,
        query_f32: &[f32],
        top_k_bit: usize,
        hydration_target: usize,
        explain_cosine: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        Self::search_filtered_with_explain_inner(
            conn,
            filter,
            query_f32,
            top_k_bit,
            hydration_target,
            explain_cosine,
            false,
        )
    }

    fn search_filtered_with_explain_inner(
        conn: &Connection,
        filter: &PackedSearchFilter<'_>,
        query_f32: &[f32],
        top_k_bit: usize,
        final_limit: usize,
        explain_cosine: bool,
        truncate_to_final_limit: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        let meta = Self::load_meta(conn)?;
        validate_vector_f32(query_f32, meta.dim)?;
        if top_k_bit == 0 || final_limit == 0 {
            return Ok(Vec::new());
        }

        let Some(required_attrs) = compile_attr_predicates(filter.attr_predicates) else {
            return Ok(Vec::new());
        };

        let bin_bytes = meta.dim.div_ceil(8);
        let mut query_bin = vec![0u8; bin_bytes];
        quantize_with_optional_mean(query_f32, meta.mean_vec.as_deref(), &mut query_bin);

        let mut heap: BinaryHeap<BitCandidate> = BinaryHeap::with_capacity(top_k_bit.min(1024));

        let chunk_filter = if !filter.include_superseded && !filter.include_inactive {
            "active_head_count > 0"
        } else {
            "live_count > 0"
        };
        let mut sql = format!(
            "SELECT chunk_id, kind, row_count, rowids_blob, bin_blob, active_mask,
                    lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                    statuses_blob
             FROM _fathomdb_vector_chunks
             WHERE {chunk_filter}",
        );
        let mut params: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(scopes) = filter.scopes {
            if scopes.is_empty() {
                return Ok(Vec::new());
            }
            if scopes.len() == 1 {
                params.push(rusqlite::types::Value::Text(scopes[0].to_string()));
                sql.push_str(&format!(" AND scope = ?{}", params.len()));
            } else {
                let mut placeholders = Vec::with_capacity(scopes.len());
                for s in scopes {
                    params.push(rusqlite::types::Value::Text((*s).to_string()));
                    placeholders.push(format!("?{}", params.len()));
                }
                sql.push_str(&format!(" AND scope IN ({})", placeholders.join(",")));
            }
        }
        if let Some(k) = filter.kind {
            params.push(rusqlite::types::Value::Text(k.to_string()));
            sql.push_str(&format!(" AND kind = ?{}", params.len()));
        }
        if let Some(st) = filter.source_type {
            params.push(rusqlite::types::Value::Text(st.to_string()));
            sql.push_str(&format!(" AND source_type = ?{}", params.len()));
        }
        if !filter.include_out_of_window || filter.kind == Some("edge_fact") {
            params.push(rusqlite::types::Value::Integer(filter.edge_now));
            let idx = params.len();
            sql.push_str(&format!(" AND min_valid_from <= ?{idx} AND max_valid_until >= ?{idx}"));
        }
        if let Some(ca) = filter.created_after {
            params.push(rusqlite::types::Value::Integer(ca));
            sql.push_str(&format!(" AND max_created_at >= ?{}", params.len()));
        }

        let mut attr_stmt = if !required_attrs.is_empty() {
            Some(conn.prepare_cached(
                "SELECT values_blob FROM _fathomdb_vector_chunk_attrs
                 WHERE chunk_id = ?1 AND attr_key = ?2",
            )?)
        } else {
            None
        };

        let mut stmt = conn.prepare_cached(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
        while let Some(row) = rows.next()? {
            let chunk_id = row.get::<_, i64>(0)?;
            let chunk_kind: String = row.get(1)?;
            let row_count_i64 = row.get::<_, i64>(2)?;
            if row_count_i64 <= 0 || row_count_i64 > meta.chunk_rows as i64 {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("row_count {row_count_i64} outside 1..={}", meta.chunk_rows),
                });
            }
            let row_count = row_count_i64 as usize;

            let mut chunk_attr_filters: Vec<CompiledAttrFilter<'_>> =
                Vec::with_capacity(required_attrs.len());
            let mut missing_required_attr = false;
            if let Some(ref mut a_stmt) = attr_stmt {
                for (attr_key, matcher) in &required_attrs {
                    let blob: Option<Vec<u8>> = a_stmt
                        .query_row(rusqlite::params![chunk_id, attr_key], |r| r.get(0))
                        .optional()?;
                    let Some(blob) = blob else {
                        missing_required_attr = true;
                        break;
                    };
                    let ranges = parse_attr_values_blob(chunk_id, attr_key, row_count, &blob)?;
                    chunk_attr_filters.push((blob, ranges, matcher));
                }
            }
            if missing_required_attr {
                continue;
            }

            let rowids_ref = row.get_ref(3)?.as_blob()?;
            let bin_ref = row.get_ref(4)?.as_blob()?;
            let mask_ref = row.get_ref(5)?.as_blob()?;
            let lc_ref = row.get_ref(6)?.as_blob()?;
            let vf_ref = row.get_ref(7)?.as_blob()?;
            let vu_ref = row.get_ref(8)?.as_blob()?;
            let ca_ref = row.get_ref(9)?.as_blob()?;
            let st_ref = row.get_ref(10)?.as_blob()?;

            scan_validated_chunk_filtered(
                chunk_id,
                row_count,
                meta.chunk_rows,
                bin_bytes,
                &chunk_kind,
                rowids_ref,
                bin_ref,
                mask_ref,
                lc_ref,
                vf_ref,
                vu_ref,
                ca_ref,
                st_ref,
                &chunk_attr_filters,
                &query_bin,
                filter,
                top_k_bit,
                &mut heap,
            )?;
        }

        Self::finalize_bit_candidates(
            conn,
            &meta,
            heap,
            query_f32,
            final_limit,
            explain_cosine,
            truncate_to_final_limit,
        )
    }

    fn finalize_bit_candidates(
        conn: &Connection,
        meta: &MetaConfig,
        heap: BinaryHeap<BitCandidate>,
        query_f32: &[f32],
        final_limit: usize,
        explain_cosine: bool,
        truncate_to_final_limit: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        if heap.is_empty() {
            return Ok(Vec::new());
        }
        let mut candidates: Vec<i64> = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
            let sq8_stride = sq8_stride_for_dim(meta.dim)?;
            let sq8_keep = final_limit.saturating_mul(4).max(32).min(heap.len());
            let mut by_chunk: BTreeMap<i64, Vec<BitCandidate>> = BTreeMap::new();
            for cand in heap {
                by_chunk.entry(cand.chunk_id).or_default().push(cand);
            }
            let mut sq8_stmt = conn.prepare_cached(
                "SELECT sq8_blob FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = ?1",
            )?;
            let mut sq8_scored: Vec<(i64, f32)> = Vec::new();
            for (chunk_id, cands) in by_chunk {
                let chunk_row_count = cands[0].chunk_row_count;
                let expected_len =
                    checked_mul_bytes(chunk_id, chunk_row_count, sq8_stride, "sq8_blob")?;
                let mut r = sq8_stmt.query([chunk_id])?;
                let row = r.next()?.ok_or_else(|| PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: "missing _fathomdb_vector_chunk_sq8 row under bin1_sq8_f32 mode".into(),
                })?;
                let sq8_blob = row.get_ref(0)?.as_blob()?;
                if sq8_blob.len() != expected_len {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!(
                            "sq8_blob len {} != expected {expected_len}",
                            sq8_blob.len()
                        ),
                    });
                }
                for cand in cands {
                    let start = cand.slot * sq8_stride;
                    let end = start + sq8_stride;
                    let slot_sq8 = &sq8_blob[start..end];
                    let d = l2_distance_sq8_blob(slot_sq8, query_f32).ok_or_else(|| {
                        PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!(
                                "corrupt sq8 header/payload at slot {} (rowid={})",
                                cand.slot, cand.rowid
                            ),
                        }
                    })?;
                    sq8_scored.push((cand.rowid, d));
                }
            }
            sq8_scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            sq8_scored.truncate(sq8_keep);
            sq8_scored.into_iter().map(|(id, _)| id).collect()
        } else {
            heap.into_iter().map(|c| c.rowid).collect()
        };

        // Sequential B-tree leaf locality when probing `_fathomdb_vector_f32 WHERE rowid = ?1`.
        candidates.sort_unstable();

        Self::score_candidate_rowids(
            conn,
            meta,
            &candidates,
            query_f32,
            if truncate_to_final_limit { Some(final_limit) } else { None },
            explain_cosine,
        )
    }

    /// Exact `f32` L2 (+ optional cosine) scoring over preselected `rowid`s.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn score_preselected_rowids(
        conn: &Connection,
        rowids: &[i64],
        query_f32: &[f32],
        final_limit: usize,
        explain_cosine: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        let meta = Self::load_meta(conn)?;
        validate_vector_f32(query_f32, meta.dim)?;
        if final_limit == 0 || rowids.is_empty() {
            return Ok(Vec::new());
        }
        Self::score_candidate_rowids(
            conn,
            &meta,
            rowids,
            query_f32,
            Some(final_limit),
            explain_cosine,
        )
    }

    /// Filter preselected `rowid`s against chunk metadata (`scope`, `kind`,
    /// `source_type`, `lifecycle`, validity window, `created_after`, `status`,
    /// and `attr_predicates`), shortlist survivors via Path A 1-bit Hamming
    /// (+ optional SQ8 under `Bin1Sq8F32`), and rescore with exact `f32` L2
    /// (+ optional cosine).
    ///
    /// When surviving candidates `<= top_k_bit.max(final_limit)`, no candidate is
    /// evicted by Phase-1 Hamming (exact `f32` under `Bin1F32`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn score_preselected_rowids_filtered(
        conn: &Connection,
        rowids: &[i64],
        filter: &PackedSearchFilter<'_>,
        query_f32: &[f32],
        top_k_bit: usize,
        final_limit: usize,
        explain_cosine: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        Self::score_preselected_rowids_filtered_inner(
            conn,
            rowids,
            filter,
            query_f32,
            top_k_bit,
            final_limit,
            explain_cosine,
            true,
        )
    }

    /// Vector-arm preselected-rowid search seam (`EXT-P2-05`): prunes SQ8 shortlist
    /// using `hydration_target` before `_fathomdb_vector_f32` lookups and returns all
    /// already-rescored sorted hits for post-hydration eligibility headroom.
    pub(crate) fn score_preselected_rowids_filtered_for_vector_arm(
        conn: &Connection,
        rowids: &[i64],
        filter: &PackedSearchFilter<'_>,
        query_f32: &[f32],
        top_k_bit: usize,
        hydration_target: usize,
        explain_cosine: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        Self::score_preselected_rowids_filtered_inner(
            conn,
            rowids,
            filter,
            query_f32,
            top_k_bit,
            hydration_target,
            explain_cosine,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn score_preselected_rowids_filtered_inner(
        conn: &Connection,
        rowids: &[i64],
        filter: &PackedSearchFilter<'_>,
        query_f32: &[f32],
        top_k_bit: usize,
        final_limit: usize,
        explain_cosine: bool,
        truncate_to_final_limit: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        let meta = Self::load_meta(conn)?;
        validate_vector_f32(query_f32, meta.dim)?;
        if top_k_bit == 0 || final_limit == 0 || rowids.is_empty() {
            return Ok(Vec::new());
        }
        let Some(required_attrs) = compile_attr_predicates(filter.attr_predicates) else {
            return Ok(Vec::new());
        };
        let bin_bytes = meta.dim.div_ceil(8);
        let by_chunk = lookup_row_locs_batched(conn, rowids)?;
        if by_chunk.is_empty() {
            return Ok(Vec::new());
        }

        let mut query_bin = vec![0u8; bin_bytes];
        quantize_with_optional_mean(query_f32, meta.mean_vec.as_deref(), &mut query_bin);

        let oversample_k = top_k_bit.max(final_limit);
        let mut heap: BinaryHeap<BitCandidate> = BinaryHeap::with_capacity(oversample_k.min(1024));

        let mut attr_stmt = if !required_attrs.is_empty() {
            Some(conn.prepare_cached(
                "SELECT values_blob FROM _fathomdb_vector_chunk_attrs WHERE chunk_id = ?1 AND attr_key = ?2",
            )?)
        } else {
            None
        };
        let mut allowed_lc = 1u8;
        if filter.include_inactive {
            allowed_lc |= 1u8 << 1;
        }
        if filter.include_superseded {
            allowed_lc |= 1u8 << 2;
        }
        if filter.include_inactive && filter.include_superseded {
            allowed_lc |= 1u8 << 3;
        }

        'chunk: for (chunk_id, entries) in by_chunk {
            let (scope, kind, source_type, c) =
                Self::load_chunk_row_with_meta(conn, chunk_id, meta.chunk_rows, bin_bytes)?;
            // Validate every preselected `row_loc` slot before skipping on chunk-level filters
            // so cross-chunk corrupt `row_loc` pointers still fail closed.
            let mut validated_slots = Vec::with_capacity(entries.len());
            for (rowid, slot_i64) in entries {
                let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;
                validated_slots.push((rowid, slot));
            }
            if let Some(scopes) = filter.scopes {
                if !scopes.contains(&scope.as_str()) {
                    continue;
                }
            }
            if let Some(k) = filter.kind {
                if kind != k {
                    continue;
                }
            }
            if let Some(st) = filter.source_type {
                if source_type != st {
                    continue;
                }
            }

            let mut chunk_attr_filters: Vec<CompiledAttrFilter<'_>> =
                Vec::with_capacity(required_attrs.len());
            if let Some(ref mut a_stmt) = attr_stmt {
                for (attr_key, matcher) in &required_attrs {
                    let blob: Option<Vec<u8>> = a_stmt
                        .query_row(rusqlite::params![chunk_id, attr_key], |r| r.get(0))
                        .optional()?;
                    let Some(blob) = blob else {
                        continue 'chunk;
                    };
                    let ranges = parse_attr_values_blob(chunk_id, attr_key, c.row_count, &blob)?;
                    chunk_attr_filters.push((blob, ranges, matcher));
                }
            }

            let enforce_window = !filter.include_out_of_window || kind == "edge_fact";
            'slot: for (rowid, slot) in validated_slots {
                let lc = c.lc_blob[slot];
                if lc > 3 || (allowed_lc & (1u8 << lc)) == 0 {
                    continue;
                }
                if enforce_window {
                    let vf =
                        i64::from_le_bytes(c.vf_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                    let vu =
                        i64::from_le_bytes(c.vu_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                    if vf > filter.edge_now || vu < filter.edge_now {
                        continue;
                    }
                }
                if let Some(after) = filter.created_after {
                    let ca =
                        i64::from_le_bytes(c.ca_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                    if ca < after {
                        continue;
                    }
                }
                if let Some(expected_status) = filter.status {
                    let (s, e) = c.status_ranges[slot];
                    if &c.statuses_blob[s..e] != expected_status.as_bytes() {
                        continue;
                    }
                }
                for (blob, ranges, matcher) in &chunk_attr_filters {
                    match ranges[slot] {
                        Some((s, e)) if matcher.matches(&blob[s..e]) => {}
                        _ => continue 'slot,
                    }
                }
                let vec_slice = &c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes];
                let dist = hamming_distance(vec_slice, &query_bin);
                push_candidate(
                    &mut heap,
                    oversample_k,
                    BitCandidate { dist, rowid, chunk_id, slot, chunk_row_count: c.row_count },
                );
            }
        }

        Self::finalize_bit_candidates(
            conn,
            &meta,
            heap,
            query_f32,
            final_limit,
            explain_cosine,
            truncate_to_final_limit,
        )
    }

    /// Read the 1-bit quantized `bin_blob` slice for one live `rowid` (test/verification seam).
    #[cfg_attr(not(any(test, feature = "test-hooks")), allow(dead_code))]
    pub(crate) fn read_bin_for_rowid(
        conn: &Connection,
        rowid: i64,
    ) -> Result<Option<Vec<u8>>, PackedVecError> {
        let loc: Option<(i64, i64)> = conn
            .query_row(
                "SELECT chunk_id, slot FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
                [rowid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((chunk_id, slot_i64)) = loc else {
            return Ok(None);
        };
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        let c = Self::load_chunk_row(conn, chunk_id, meta.chunk_rows, bin_bytes)?;
        let slot = Self::validate_row_loc_slot(chunk_id, &c, slot_i64, rowid)?;
        Ok(Some(c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes].to_vec()))
    }

    fn score_candidate_rowids(
        conn: &Connection,
        meta: &MetaConfig,
        rowids: &[i64],
        query_f32: &[f32],
        truncate_limit: Option<usize>,
        explain_cosine: bool,
    ) -> Result<Vec<PackedSearchHit>, PackedVecError> {
        let mut reranked = Vec::with_capacity(rowids.len());
        let mut f32_stmt =
            conn.prepare_cached("SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1")?;
        for &rowid in rowids {
            let mut r = f32_stmt.query([rowid])?;
            let row = r.next()?.ok_or_else(|| PackedVecError::CorruptEmbedding {
                rowid,
                reason: "missing _fathomdb_vector_f32 row for candidate".into(),
            })?;
            let emb_bytes = row.get_ref(0)?.as_blob()?;
            if emb_bytes.len() != meta.dim * 4 {
                return Err(PackedVecError::CorruptEmbedding {
                    rowid,
                    reason: format!("embedding len {} != {}", emb_bytes.len(), meta.dim * 4),
                });
            }
            for (idx, chunk) in emb_bytes.chunks_exact(4).enumerate() {
                let v = f32::from_le_bytes(chunk.try_into().unwrap());
                if !v.is_finite() {
                    return Err(PackedVecError::CorruptEmbedding {
                        rowid,
                        reason: format!("non-finite f32 at dim {idx}"),
                    });
                }
            }
            let l2_distance = l2_distance_f32_le_bytes(emb_bytes, query_f32);
            let cosine_distance = if explain_cosine {
                cosine_distance_f32_le_bytes(emb_bytes, query_f32)
            } else {
                None
            };
            reranked.push(PackedSearchHit { rowid, l2_distance, cosine_distance });
        }
        reranked.sort_by(|a, b| {
            a.l2_distance.total_cmp(&b.l2_distance).then_with(|| a.rowid.cmp(&b.rowid))
        });
        if let Some(limit) = truncate_limit {
            reranked.truncate(limit);
        }
        Ok(reranked)
    }

    /// Full single-pass integrity check across all 5 Path A tables.
    pub(crate) fn verify_integrity(conn: &Connection) -> Result<IntegrityReport, PackedVecError> {
        let mut total_chunks = 0usize;
        let mut total_live = 0usize;
        let mut total_dead = 0usize;
        let mut after: Option<i64> = None;
        loop {
            let page = Self::verify_integrity_chunked(conn, after, MAX_INTEGRITY_WORK_UNITS)?;
            total_chunks += page.report.chunk_count;
            total_live += page.report.live_rows;
            total_dead += page.report.dead_slots;
            match page.next_after_chunk_id {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        Ok(IntegrityReport {
            chunk_count: total_chunks,
            live_rows: total_live,
            dead_slots: total_dead,
        })
    }

    /// Bounded resumable integrity check (`<= 10_000` work units per call).
    /// Pass `after_chunk_id = None` to start from `i64::MIN` (never skips `chunk_id <= 0`).
    /// Verify a single Path A chunk (`chunk_id`) in bounded O(chunk_rows) work
    /// without running any full-table `COUNT(*)` tail. Validates chunk blob
    /// shapes, tight zone maps, dead-slot GDPR zeroing, sibling SQ8/attr rows,
    /// `bin_blob` / `sq8_blob` quantization parity, and active-slot parity with
    /// `_fathomdb_vector_row_loc` + `_fathomdb_vector_f32`.
    ///
    /// Returns the verified `(slot, rowid)` entries, `source_type`, and decoded
    /// `_fathomdb_vector_chunk_attrs` so callers (e.g. resumable
    /// `data_plane_integrity`) can verify canonical/sidecar ownership and attribute parity.
    #[cfg(any(feature = "operator", feature = "integrity-check"))]
    pub(crate) fn verify_single_chunk_on_conn(
        conn: &Connection,
        chunk_id: i64,
    ) -> Result<VerifiedChunkSlots, PackedVecError> {
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        let sq8_stride = sq8_stride_for_dim(meta.dim)?;
        let mut bin_expected = vec![0u8; bin_bytes];
        let mut f32_vec = vec![0.0f32; meta.dim];
        let mut sq8_expected = Vec::with_capacity(sq8_stride);
        let mean_ref = meta.mean_vec.as_deref();

        let mut loc_stmt = conn.prepare_cached(
            "SELECT chunk_id, slot, created_at, status FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
        )?;
        let mut f32_stmt =
            conn.prepare_cached("SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1")?;

        let has_ahc = Self::chunks_table_has_active_head_count(conn)?;
        let (raw, chunk_kind, chunk_source_type, quant_factors_blob): (
            RawChunkTuple,
            String,
            String,
            Option<Vec<u8>>,
        ) = conn
            .prepare_cached(if has_ahc {
                "SELECT row_count, live_count, active_head_count, min_valid_from, max_valid_until,
                        min_created_at, max_created_at,
                        rowids_blob, bin_blob, active_mask,
                        lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                        statuses_blob, kind, source_type, quant_factors_blob
                 FROM _fathomdb_vector_chunks
                 WHERE chunk_id = ?1"
            } else {
                "SELECT row_count, live_count, 0, min_valid_from, max_valid_until,
                        min_created_at, max_created_at,
                        rowids_blob, bin_blob, active_mask,
                        lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                        statuses_blob, kind, source_type, quant_factors_blob
                 FROM _fathomdb_vector_chunks
                 WHERE chunk_id = ?1"
            })?
            .query_row([chunk_id], |row| {
                Ok((
                    (
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                        row.get(8)?,
                        row.get(9)?,
                        row.get(10)?,
                        row.get(11)?,
                        row.get(12)?,
                        row.get(13)?,
                        row.get(14)?,
                    ),
                    row.get(15)?,
                    row.get(16)?,
                    row.get(17)?,
                ))
            })?;

        if chunk_kind.is_empty() || chunk_source_type.is_empty() {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "empty chunk partition key: kind={chunk_kind:?} source_type={chunk_source_type:?}"
                ),
            });
        }
        match meta.quant_mode {
            QuantMode::Bin1F32 | QuantMode::Bin1Sq8F32 => {
                if quant_factors_blob.is_some() {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!(
                            "unexpected non-NULL quant_factors_blob under {:?}",
                            meta.quant_mode
                        ),
                    });
                }
            }
        }
        let c = Self::validate_raw_chunk(chunk_id, meta.chunk_rows, bin_bytes, raw)?;

        let expected_zones = recompute_chunk_zone_maps(
            c.row_count,
            &c.active_mask,
            &c.vf_blob,
            &c.vu_blob,
            &c.ca_blob,
        );
        if (c.min_vf, c.max_vu, c.min_ca, c.max_ca) != expected_zones {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "zone-map mismatch: stored {:?} != tight {:?}",
                    (c.min_vf, c.max_vu, c.min_ca, c.max_ca),
                    expected_zones
                ),
            });
        }

        let sq8_blob = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
            Some(Self::load_chunk_sq8_blob(conn, chunk_id, c.row_count, sq8_stride)?)
        } else {
            None
        };
        let chunk_attrs = Self::load_all_chunk_attrs(conn, chunk_id, c.row_count)?;
        for (attr_key, slots) in &chunk_attrs {
            if slots.iter().all(Option::is_none) {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("unpruned all-absent attr row for {attr_key:?}"),
                });
            }
        }

        let mut active_slots = Vec::with_capacity(c.live_count);
        let mut expected_active_heads = 0usize;
        for slot in 0..c.row_count {
            let is_live = (c.active_mask[slot >> 3] >> (slot & 7)) & 1 != 0;
            let slot_bin = &c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes];
            let slot_rowid =
                i64::from_le_bytes(c.rowids_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
            let slot_lc = c.lc_blob[slot];
            let slot_vf =
                i64::from_le_bytes(c.vf_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
            let slot_vu =
                i64::from_le_bytes(c.vu_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
            let slot_ca =
                i64::from_le_bytes(c.ca_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
            let (st_s, st_e) = c.status_ranges[slot];
            let slot_status = std::str::from_utf8(&c.statuses_blob[st_s..st_e]).map_err(|_| {
                PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("invalid utf8 status at slot {slot}"),
                }
            })?;

            if !is_live {
                if slot_rowid != 0
                    || slot_bin.iter().any(|&b| b != 0)
                    || slot_lc != 0
                    || slot_vf != 0
                    || slot_vu != 0
                    || slot_ca != 0
                    || !slot_status.is_empty()
                {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("dead slot {slot} not zeroed"),
                    });
                }
                if let Some(ref sb) = sq8_blob {
                    if sb[slot * sq8_stride..(slot + 1) * sq8_stride].iter().any(|&b| b != 0) {
                        return Err(PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!("dead sq8 slot {slot} not zeroed"),
                        });
                    }
                }
                for (attr_key, slots) in &chunk_attrs {
                    if slots[slot].is_some() {
                        return Err(PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!("dead slot {slot} still present in attr {attr_key:?}"),
                        });
                    }
                }
                continue;
            }
            active_slots.push((slot, slot_rowid));
            if slot_lc == 0 {
                expected_active_heads += 1;
            }

            if slot_lc & !3 != 0 {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("invalid live lifecycle {slot_lc} at slot {slot}"),
                });
            }

            let loc: Option<(i64, i64, i64, String)> = loc_stmt
                .query_row([slot_rowid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .optional()?;
            if loc.as_ref().map(|(cid, sl, ca, st)| (*cid, *sl, *ca, st.as_str()))
                != Some((chunk_id, slot as i64, slot_ca, slot_status))
            {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("row_loc mismatch for rowid={slot_rowid} slot={slot}"),
                });
            }

            let mut f32_rows = f32_stmt.query([slot_rowid])?;
            let f32_row = f32_rows.next()?.ok_or_else(|| PackedVecError::CorruptEmbedding {
                rowid: slot_rowid,
                reason: "missing _fathomdb_vector_f32 row".into(),
            })?;
            let emb = f32_row.get_ref(0)?.as_blob()?;
            if emb.len() != meta.dim * 4 {
                return Err(PackedVecError::CorruptEmbedding {
                    rowid: slot_rowid,
                    reason: format!("embedding len {} != {}", emb.len(), meta.dim * 4),
                });
            }
            for (i, ch) in emb.chunks_exact(4).enumerate() {
                let v = f32::from_le_bytes(ch.try_into().unwrap());
                if !v.is_finite() {
                    return Err(PackedVecError::CorruptEmbedding {
                        rowid: slot_rowid,
                        reason: format!("non-finite f32 at dim {i}"),
                    });
                }
                f32_vec[i] = v;
            }
            quantize_with_optional_mean(&f32_vec, mean_ref, &mut bin_expected);
            if slot_bin != bin_expected.as_slice() {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("bin_blob mismatch for rowid={slot_rowid} slot={slot}"),
                });
            }

            if let Some(ref sb) = sq8_blob {
                let slot_sq8 = &sb[slot * sq8_stride..(slot + 1) * sq8_stride];
                quantize_sq8(&f32_vec, &mut sq8_expected);
                if slot_sq8 != sq8_expected.as_slice() {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("sq8_blob mismatch at slot {slot} (rowid={slot_rowid})"),
                    });
                }
            }
        }
        if active_slots.len() != c.live_count {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "live_count {} != active popcount {}",
                    c.live_count,
                    active_slots.len()
                ),
            });
        }
        if has_ahc && expected_active_heads != c.active_head_count {
            return Err(PackedVecError::CorruptChunk {
                chunk_id,
                reason: format!(
                    "active_head_count {} != expected active heads {expected_active_heads}",
                    c.active_head_count
                ),
            });
        }
        Ok(VerifiedChunkSlots { source_type: chunk_source_type, active_slots, chunk_attrs })
    }

    pub(crate) fn verify_integrity_chunked(
        conn: &Connection,
        after_chunk_id: Option<i64>,
        max_work_units: usize,
    ) -> Result<ChunkedIntegrityPage, PackedVecError> {
        let budget = max_work_units.clamp(1, MAX_INTEGRITY_WORK_UNITS);
        let meta = Self::load_meta(conn)?;
        let bin_bytes = meta.dim.div_ceil(8);
        let sq8_stride = sq8_stride_for_dim(meta.dim)?;
        let mut bin_expected = vec![0u8; bin_bytes];
        let mut f32_vec = vec![0.0f32; meta.dim];
        let mut sq8_expected = Vec::with_capacity(sq8_stride);
        let mean_ref = meta.mean_vec.as_deref();

        let mut chunk_count = 0usize;
        let mut live_rows = 0usize;
        let mut dead_slots = 0usize;
        let mut work_units = 0usize;
        let mut last_chunk_id = after_chunk_id.unwrap_or(i64::MIN);
        let mut has_more = false;

        let mut loc_stmt = conn.prepare_cached(
            "SELECT chunk_id, slot, created_at, status FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
        )?;
        let mut f32_stmt =
            conn.prepare_cached("SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1")?;

        let has_ahc = Self::chunks_table_has_active_head_count(conn)?;
        let (sql, bound_id) = match (after_chunk_id, has_ahc) {
            (Some(id), true) => (
                "SELECT chunk_id, row_count, live_count, active_head_count, min_valid_from, max_valid_until,
                        min_created_at, max_created_at,
                        rowids_blob, bin_blob, active_mask,
                        lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                        statuses_blob, kind, source_type, quant_factors_blob
                 FROM _fathomdb_vector_chunks
                 WHERE chunk_id > ?1
                 ORDER BY chunk_id ASC",
                id,
            ),
            (Some(id), false) => (
                "SELECT chunk_id, row_count, live_count, 0, min_valid_from, max_valid_until,
                        min_created_at, max_created_at,
                        rowids_blob, bin_blob, active_mask,
                        lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                        statuses_blob, kind, source_type, quant_factors_blob
                 FROM _fathomdb_vector_chunks
                 WHERE chunk_id > ?1
                 ORDER BY chunk_id ASC",
                id,
            ),
            (None, true) => (
                "SELECT chunk_id, row_count, live_count, active_head_count, min_valid_from, max_valid_until,
                        min_created_at, max_created_at,
                        rowids_blob, bin_blob, active_mask,
                        lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                        statuses_blob, kind, source_type, quant_factors_blob
                 FROM _fathomdb_vector_chunks
                 WHERE chunk_id >= ?1
                 ORDER BY chunk_id ASC",
                i64::MIN,
            ),
            (None, false) => (
                "SELECT chunk_id, row_count, live_count, 0, min_valid_from, max_valid_until,
                        min_created_at, max_created_at,
                        rowids_blob, bin_blob, active_mask,
                        lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                        statuses_blob, kind, source_type, quant_factors_blob
                 FROM _fathomdb_vector_chunks
                 WHERE chunk_id >= ?1
                 ORDER BY chunk_id ASC",
                i64::MIN,
            ),
        };
        let mut chunk_stmt = conn.prepare_cached(sql)?;
        let mut rows = chunk_stmt.query([bound_id])?;
        while let Some(row) = rows.next()? {
            if chunk_count > 0 && work_units >= budget {
                has_more = true;
                break;
            }
            let chunk_id = row.get::<_, i64>(0)?;
            let raw: RawChunkTuple = (
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
                row.get(11)?,
                row.get(12)?,
                row.get(13)?,
                row.get(14)?,
                row.get(15)?,
            );
            let chunk_kind: String = row.get(16)?;
            let chunk_source_type: String = row.get(17)?;
            let quant_factors_blob: Option<Vec<u8>> = row.get(18)?;
            if chunk_kind.is_empty() || chunk_source_type.is_empty() {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!(
                        "empty chunk partition key: kind={chunk_kind:?} source_type={chunk_source_type:?}"
                    ),
                });
            }
            match meta.quant_mode {
                QuantMode::Bin1F32 | QuantMode::Bin1Sq8F32 => {
                    if quant_factors_blob.is_some() {
                        return Err(PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!(
                                "unexpected non-NULL quant_factors_blob under {:?}",
                                meta.quant_mode
                            ),
                        });
                    }
                }
            }
            let c = Self::validate_raw_chunk(chunk_id, meta.chunk_rows, bin_bytes, raw)?;
            chunk_count += 1;
            last_chunk_id = chunk_id;
            work_units += c.row_count.max(1);

            let expected_zones = recompute_chunk_zone_maps(
                c.row_count,
                &c.active_mask,
                &c.vf_blob,
                &c.vu_blob,
                &c.ca_blob,
            );
            if (c.min_vf, c.max_vu, c.min_ca, c.max_ca) != expected_zones {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!(
                        "zone-map mismatch: stored {:?} != tight {:?}",
                        (c.min_vf, c.max_vu, c.min_ca, c.max_ca),
                        expected_zones
                    ),
                });
            }

            let sq8_blob = if meta.quant_mode == QuantMode::Bin1Sq8F32 {
                Some(Self::load_chunk_sq8_blob(conn, chunk_id, c.row_count, sq8_stride)?)
            } else {
                None
            };
            let chunk_attrs = Self::load_all_chunk_attrs(conn, chunk_id, c.row_count)?;
            for (attr_key, slots) in &chunk_attrs {
                if slots.iter().all(Option::is_none) {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("unpruned all-absent attr row for {attr_key:?}"),
                    });
                }
            }

            let mut chunk_live = 0usize;
            let mut chunk_active_heads = 0usize;
            for slot in 0..c.row_count {
                let is_live = (c.active_mask[slot >> 3] >> (slot & 7)) & 1 != 0;
                let slot_bin = &c.bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes];
                let slot_rowid =
                    i64::from_le_bytes(c.rowids_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let slot_lc = c.lc_blob[slot];
                let slot_vf =
                    i64::from_le_bytes(c.vf_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let slot_vu =
                    i64::from_le_bytes(c.vu_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let slot_ca =
                    i64::from_le_bytes(c.ca_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let (st_s, st_e) = c.status_ranges[slot];
                let slot_status =
                    std::str::from_utf8(&c.statuses_blob[st_s..st_e]).map_err(|_| {
                        PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!("invalid utf8 status at slot {slot}"),
                        }
                    })?;

                if !is_live {
                    dead_slots += 1;
                    if slot_rowid != 0
                        || slot_bin.iter().any(|&b| b != 0)
                        || slot_lc != 0
                        || slot_vf != 0
                        || slot_vu != 0
                        || slot_ca != 0
                        || !slot_status.is_empty()
                    {
                        return Err(PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!("dead slot {slot} not zeroed"),
                        });
                    }
                    if let Some(ref sb) = sq8_blob {
                        if sb[slot * sq8_stride..(slot + 1) * sq8_stride].iter().any(|&b| b != 0) {
                            return Err(PackedVecError::CorruptChunk {
                                chunk_id,
                                reason: format!("dead sq8 slot {slot} not zeroed"),
                            });
                        }
                    }
                    for (attr_key, slots) in &chunk_attrs {
                        if slots[slot].is_some() {
                            return Err(PackedVecError::CorruptChunk {
                                chunk_id,
                                reason: format!(
                                    "dead slot {slot} still present in attr {attr_key:?}"
                                ),
                            });
                        }
                    }
                    continue;
                }
                chunk_live += 1;
                live_rows += 1;
                if slot_lc == 0 {
                    chunk_active_heads += 1;
                }

                if slot_lc & !3 != 0 {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("invalid live lifecycle {slot_lc} at slot {slot}"),
                    });
                }

                let loc: Option<(i64, i64, i64, String)> = loc_stmt
                    .query_row([slot_rowid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                    .optional()?;
                if loc.as_ref().map(|(cid, sl, ca, st)| (*cid, *sl, *ca, st.as_str()))
                    != Some((chunk_id, slot as i64, slot_ca, slot_status))
                {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("row_loc mismatch for rowid={slot_rowid} slot={slot}"),
                    });
                }

                let mut f32_rows = f32_stmt.query([slot_rowid])?;
                let f32_row = f32_rows.next()?.ok_or_else(|| PackedVecError::CorruptEmbedding {
                    rowid: slot_rowid,
                    reason: "missing _fathomdb_vector_f32 row".into(),
                })?;
                let emb = f32_row.get_ref(0)?.as_blob()?;
                if emb.len() != meta.dim * 4 {
                    return Err(PackedVecError::CorruptEmbedding {
                        rowid: slot_rowid,
                        reason: format!("embedding len {} != {}", emb.len(), meta.dim * 4),
                    });
                }
                for (i, ch) in emb.chunks_exact(4).enumerate() {
                    let v = f32::from_le_bytes(ch.try_into().unwrap());
                    if !v.is_finite() {
                        return Err(PackedVecError::CorruptEmbedding {
                            rowid: slot_rowid,
                            reason: format!("non-finite f32 at dim {i}"),
                        });
                    }
                    f32_vec[i] = v;
                }
                quantize_with_optional_mean(&f32_vec, mean_ref, &mut bin_expected);
                if slot_bin != bin_expected.as_slice() {
                    return Err(PackedVecError::CorruptChunk {
                        chunk_id,
                        reason: format!("bin_blob mismatch for rowid={slot_rowid} slot={slot}"),
                    });
                }

                if let Some(ref sb) = sq8_blob {
                    let slot_sq8 = &sb[slot * sq8_stride..(slot + 1) * sq8_stride];
                    quantize_sq8(&f32_vec, &mut sq8_expected);
                    if slot_sq8 != sq8_expected.as_slice() {
                        return Err(PackedVecError::CorruptChunk {
                            chunk_id,
                            reason: format!(
                                "sq8_blob mismatch at slot {slot} (rowid={slot_rowid})"
                            ),
                        });
                    }
                }
            }
            if chunk_live != c.live_count {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!("live_count {} != active popcount {chunk_live}", c.live_count),
                });
            }
            if has_ahc && chunk_active_heads != c.active_head_count {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id,
                    reason: format!(
                        "active_head_count {} != expected active heads {chunk_active_heads}",
                        c.active_head_count
                    ),
                });
            }
        }

        if !has_more {
            let total_chunks_db: i64 =
                conn.query_row("SELECT count(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0))?;
            let total_live: i64 = conn.query_row(
                "SELECT COALESCE(SUM(live_count), 0) FROM _fathomdb_vector_chunks",
                [],
                |r| r.get(0),
            )?;
            let loc_total: i64 =
                conn.query_row("SELECT count(*) FROM _fathomdb_vector_row_loc", [], |r| r.get(0))?;
            let f32_total: i64 =
                conn.query_row("SELECT count(*) FROM _fathomdb_vector_f32", [], |r| r.get(0))?;
            if total_live != loc_total || total_live != f32_total {
                return Err(PackedVecError::CorruptMeta(format!(
                    "bijection failed: sum(live_count)={total_live} row_loc={loc_total} f32={f32_total}"
                )));
            }
            let sq8_total: i64 =
                conn.query_row("SELECT count(*) FROM _fathomdb_vector_chunk_sq8", [], |r| {
                    r.get(0)
                })?;
            match meta.quant_mode {
                QuantMode::Bin1F32 => {
                    if sq8_total != 0 {
                        return Err(PackedVecError::CorruptMeta(format!(
                            "unexpected _fathomdb_vector_chunk_sq8 rows under bin1_f32: {sq8_total}"
                        )));
                    }
                }
                QuantMode::Bin1Sq8F32 => {
                    if sq8_total != total_chunks_db {
                        return Err(PackedVecError::CorruptMeta(format!(
                            "chunk_sq8 bijection failed: chunks={total_chunks_db} sq8={sq8_total}"
                        )));
                    }
                }
            }
            let orphan_attr_chunk: Option<i64> = conn
                .query_row(
                    "SELECT a.chunk_id FROM _fathomdb_vector_chunk_attrs a
                     WHERE NOT EXISTS (
                         SELECT 1 FROM _fathomdb_vector_chunks c WHERE c.chunk_id = a.chunk_id
                     )
                     LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(orphan_cid) = orphan_attr_chunk {
                return Err(PackedVecError::CorruptChunk {
                    chunk_id: orphan_cid,
                    reason: "orphan _fathomdb_vector_chunk_attrs row".into(),
                });
            }
        }

        Ok(ChunkedIntegrityPage {
            report: IntegrityReport { chunk_count, live_rows, dead_slots },
            next_after_chunk_id: if has_more { Some(last_chunk_id) } else { None },
        })
    }
}

#[cfg(test)]
fn load_meta_counter_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, usize>> {
    static MAP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, usize>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(test)]
fn record_load_meta_entry_for_test(conn: &Connection) {
    let key = conn.path().unwrap_or("").to_string();
    if let Ok(mut map) = load_meta_counter_map().lock() {
        *map.entry(key).or_insert(0) += 1;
    }
}

#[cfg(test)]
pub(crate) fn reset_load_meta_entries_for_test(db_path: &str) {
    if let Ok(mut map) = load_meta_counter_map().lock() {
        map.remove(db_path);
    }
}

#[cfg(test)]
pub(crate) fn load_meta_entries_for_test(db_path: &str) -> usize {
    load_meta_counter_map().lock().ok().and_then(|map| map.get(db_path).copied()).unwrap_or(0)
}

#[cfg(test)]
mod tests;
