//! Response shaping: pure functions from governed results to agent-shaped
//! output — snippets, the budget estimator, completeness, deterministic
//! handles and text rendering. No I/O, no clock, no rmcp.

use std::collections::BTreeMap;

use fathomdb_sdk::{PropertyMap, PropertyValue, QueryVectorInput, QueryVectorRepresentation};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::SearchMode;
use crate::error::ToolError;
use crate::output::{Completeness, Degradation};
use crate::predicates::CanonicalPropertyPredicate;

/// Cut `body` to at most `cap` characters on a character boundary. Returns
/// the text and whether anything was cut.
#[must_use]
pub fn snippet(body: &str, cap: usize) -> (String, bool) {
    match body.char_indices().nth(cap) {
        None => (body.to_string(), false),
        Some((end, _)) => (body[..end].to_string(), true),
    }
}

/// The budget estimator (MR-041): ceil(bytes / 4).
#[must_use]
pub fn estimate_tokens(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4)
}

/// Insert `budget` into `structured` and return it with the estimate of the
/// whole response (structured content including `budget`, plus `text`).
///
/// `used_tokens` is computed before `budget` is inserted, as the interface
/// defines it, so it is stable; the returned whole-response estimate is what
/// a caller compares with `max_tokens` (MR-041.1).
#[cfg(test)]
#[must_use]
pub fn with_budget(mut structured: Value, text: &str, max_tokens: u32, cut: bool) -> (Value, u64) {
    if let Value::Object(object) = &mut structured {
        object.remove("budget");
    }
    let without = serde_json::to_string(&structured).expect("serializable").len();
    let used = estimate_tokens(without + text.len());
    let whole = if let Value::Object(object) = &mut structured {
        let budget = serde_json::json!({"max_tokens": max_tokens, "used_tokens": used, "cut": cut});
        // Inserting one fixed ASCII key into an object adds its value, key and
        // colon, plus a comma exactly when another field is already present.
        let whole = without
            + usize::from(!object.is_empty())
            + "\"budget\":".len()
            + serde_json::to_string(&budget).expect("budget serializes").len();
        object.insert("budget".to_string(), budget);
        whole
    } else {
        without
    };
    (structured, estimate_tokens(whole + text.len()))
}

/// Search completeness (MR-030, MR-032.3), from the page actually returned.
#[must_use]
pub fn completeness(
    returned: usize,
    page_hits: usize,
    page_limit: usize,
    cut_by_budget: bool,
    degraded: bool,
) -> Completeness {
    if cut_by_budget {
        return Completeness::CutByBudget;
    }
    if returned == 0 {
        return if degraded { Completeness::EmptyNotReady } else { Completeness::Empty };
    }
    if page_hits >= page_limit {
        Completeness::LimitReached
    } else if degraded {
        Completeness::Partial
    } else {
        Completeness::Complete
    }
}

/// The engine call that serves the page starting at `offset`: returns
/// `(run_limit, page_limit)` — how many ranked hits to request (never more
/// than `ranked_cap`) and how many of them belong to this page.
#[must_use]
pub fn page_window(offset: usize, limit: usize, ranked_cap: usize) -> (usize, usize) {
    let run_limit = (offset + limit).min(ranked_cap);
    (run_limit, run_limit.saturating_sub(offset))
}

/// Where the next page starts, or `None` when there is no next page: the
/// page kept `kept` of its `page_hits` hits (fewer when the budget cut it)
/// out of a window of `page_limit`.
#[must_use]
pub fn next_offset(
    offset: usize,
    kept: usize,
    page_hits: usize,
    page_limit: usize,
    ranked_cap: usize,
) -> Option<usize> {
    // A page that kept nothing offers no continuation: repeating it under
    // the same budget would never advance.
    let more = kept < page_hits || page_hits >= page_limit;
    let next = offset + kept;
    (more && kept > 0 && next < ranked_cap).then_some(next)
}

/// Sort and deduplicate degradation entries so output order is canonical.
#[must_use]
pub fn canonical_degradation(mut entries: Vec<Degradation>) -> Vec<Degradation> {
    entries.sort();
    entries.dedup();
    entries
}

/// Default stored embedder profile key targeted by precomputed query vectors.
pub(crate) const DEFAULT_QUERY_VECTOR_PROFILE: &str = "default";
/// Default supported stored embedder identity name.
pub(crate) const DEFAULT_EMBEDDER_NAME: &str = "fathomdb-bge-small-en-v1.5";
/// Default supported stored embedder identity revision.
pub(crate) const DEFAULT_EMBEDDER_REVISION: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
/// Default supported vector dimension.
pub(crate) const DEFAULT_EMBEDDER_DIMENSION: u32 = 384;
/// Maximum allowed deviation of the `f64`-computed L2 norm from `1.0`.
pub(crate) const QUERY_VECTOR_L2_NORM_TOLERANCE: f64 = 1e-4_f64;
const MAX_QUERY_VECTOR_STRING_BYTES: usize = 4096;
const QUERY_VECTOR_HASH_DOMAIN: &[u8] = b"fathomdb.query_vector.v1\0";

/// Validated, canonicalized precomputed query vector stored with a search request.
///
/// Negative zero (`-0.0_f32`) is cleared to `+0.0_f32` before hashing and storing
/// `value_bits` so semantically equal vectors share identical commitments and
/// handles. Only metadata plus `vector_sha256` are serialized into `CanonicalSearch`
/// handle digests; `value_bits` is retained in memory for continuation replay and
/// accounted in `ledger::canonical_search_owned_bytes`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CanonicalQueryVector {
    pub profile: String,
    pub embedder_name: String,
    pub embedder_revision: String,
    pub dimension: u32,
    pub representation: String,
    pub vector_sha256: String,
    #[serde(skip_serializing)]
    pub vector_digest: [u8; 32],
    #[serde(skip_serializing)]
    pub value_bits: Vec<u32>,
}

fn validate_qv_metadata_string(value: &str) -> Result<(), ToolError> {
    if value.is_empty()
        || value.len() > MAX_QUERY_VECTOR_STRING_BYTES
        || value.as_bytes().contains(&0)
        || value.as_bytes().contains(&0x1e)
    {
        return Err(ToolError::bad_argument(
            "query_vector metadata strings must be non-empty, <= 4096 bytes, and contain no NUL or record-separator bytes",
        ));
    }
    Ok(())
}

fn update_qv_str(hasher: &mut Sha256, value: &str) {
    let len = u32::try_from(value.len()).unwrap_or(u32::MAX);
    hasher.update(len.to_be_bytes());
    hasher.update(value.as_bytes());
}

fn compute_query_vector_digest(
    profile: &str,
    embedder_name: &str,
    embedder_revision: &str,
    dimension: u32,
    representation: &str,
    value_bits: &[u32],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(QUERY_VECTOR_HASH_DOMAIN);
    update_qv_str(&mut hasher, profile);
    update_qv_str(&mut hasher, embedder_name);
    update_qv_str(&mut hasher, embedder_revision);
    hasher.update(dimension.to_be_bytes());
    update_qv_str(&mut hasher, representation);
    let byte_len = u32::try_from(value_bits.len().saturating_mul(4)).unwrap_or(u32::MAX);
    hasher.update(byte_len.to_be_bytes());
    for &bits in value_bits {
        hasher.update(bits.to_le_bytes());
    }
    hasher.finalize().into()
}

fn encode_hex_lower(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

impl CanonicalQueryVector {
    /// Validate and canonicalize caller-supplied query vector fields fail-closed.
    ///
    /// Never echoes raw vector values or caller metadata strings in errors.
    /// Never silently renormalizes or mean-centers `values`.
    pub(crate) fn validate(
        profile: Option<&str>,
        embedder_name: &str,
        embedder_revision: &str,
        dimension: u32,
        representation: Option<&str>,
        values: &[f64],
    ) -> Result<Self, ToolError> {
        let profile = profile.unwrap_or(DEFAULT_QUERY_VECTOR_PROFILE);
        let rep_str =
            representation.unwrap_or(QueryVectorRepresentation::UncenteredNormalizedF32.as_str());

        validate_qv_metadata_string(profile)?;
        validate_qv_metadata_string(embedder_name)?;
        validate_qv_metadata_string(embedder_revision)?;
        validate_qv_metadata_string(rep_str)?;

        if profile != DEFAULT_QUERY_VECTOR_PROFILE {
            return Err(ToolError::bad_argument("query_vector.profile must be \"default\""));
        }
        let rep = QueryVectorRepresentation::from_str_opt(rep_str).ok_or_else(|| {
            ToolError::bad_argument(
                "query_vector.representation must be \"uncentered_normalized_f32\"",
            )
        })?;
        if embedder_name != DEFAULT_EMBEDDER_NAME
            || embedder_revision != DEFAULT_EMBEDDER_REVISION
            || dimension != DEFAULT_EMBEDDER_DIMENSION
        {
            return Err(ToolError::bad_argument(
                "query_vector identity or dimension is outside the supported default cohort",
            ));
        }
        let expected_len = DEFAULT_EMBEDDER_DIMENSION as usize;
        if values.len() != expected_len {
            return Err(ToolError::bad_argument(
                "query_vector.values length does not match query_vector.dimension",
            ));
        }

        let mut value_bits = Vec::with_capacity(expected_len);
        let mut sum_sq: f64 = 0.0;
        for &raw in values {
            if !raw.is_finite() {
                return Err(ToolError::bad_argument(
                    "query_vector.values must contain finite f32-representable numbers",
                ));
            }
            let narrowed = raw as f32;
            if !narrowed.is_finite() {
                return Err(ToolError::bad_argument(
                    "query_vector.values must contain finite f32-representable numbers",
                ));
            }
            let canonical = if narrowed == 0.0 { 0.0_f32 } else { narrowed };
            let cf = f64::from(canonical);
            sum_sq += cf * cf;
            value_bits.push(canonical.to_bits());
        }

        let norm = sum_sq.sqrt();
        if norm == 0.0
            || !norm.is_finite()
            || (norm - 1.0_f64).abs() > QUERY_VECTOR_L2_NORM_TOLERANCE
        {
            return Err(ToolError::bad_argument(
                "query_vector.values must have L2 norm within 1.0 +/- 1e-4",
            ));
        }

        let vector_digest = compute_query_vector_digest(
            profile,
            embedder_name,
            embedder_revision,
            dimension,
            rep.as_str(),
            &value_bits,
        );
        let vector_sha256 = encode_hex_lower(&vector_digest);

        Ok(Self {
            profile: profile.to_string(),
            embedder_name: embedder_name.to_string(),
            embedder_revision: embedder_revision.to_string(),
            dimension,
            representation: rep.as_str().to_string(),
            vector_sha256,
            vector_digest,
            value_bits,
        })
    }

    /// Construct the governed SDK [`QueryVectorInput`] from canonical validated bits.
    #[must_use]
    pub(crate) fn to_sdk_input(&self) -> QueryVectorInput {
        let rep = QueryVectorRepresentation::from_str_opt(&self.representation)
            .expect("validated query vector representation");
        let values: Vec<f32> = self.value_bits.iter().copied().map(f32::from_bits).collect();
        QueryVectorInput::new(
            self.embedder_name.clone(),
            self.embedder_revision.clone(),
            self.dimension,
            values,
        )
        .with_profile(self.profile.clone())
        .with_representation(rep)
    }
}

/// Canonical bounded grouping parameters stored with a search request.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CanonicalCollapse {
    pub collapse_by: String,
    pub max_per_group: u32,
}

/// The canonical form of a search request: the arguments with defaults
/// resolved and the validity instant left out unless the caller pinned it,
/// so no handle is derived from the clock (MR-043.2).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CanonicalSearch {
    pub query: String,
    pub mode: &'static str,
    pub kind: Option<String>,
    pub source_type: Option<String>,
    pub status: Option<String>,
    pub created_after: Option<i64>,
    pub attributes: Vec<(String, String)>,
    pub as_of: Option<i64>,
    /// Whether superseded record versions are eligible for this request.
    #[serde(skip_serializing_if = "is_false")]
    pub include_superseded: bool,
    /// Whether non-active lifecycle records are eligible for this request.
    #[serde(skip_serializing_if = "is_false")]
    pub include_inactive: bool,
    pub limit: usize,
    pub explain: bool,
    /// Optional bounded grouping parameters; omitted from serialization when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collapse: Option<CanonicalCollapse>,
    /// Optional compatible precomputed query vector; omitted from serialization when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_vector: Option<CanonicalQueryVector>,
    /// Canonicalized closed F3 property predicates; omitted when empty to preserve
    /// historical `hints_off_baseline.jsonl` handle hashes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub property_predicates: Vec<CanonicalPropertyPredicate>,
    /// Whether bounded inline typed properties are included on hits; omitted when false
    /// to preserve historical `hints_off_baseline.jsonl` handle hashes.
    #[serde(skip_serializing_if = "is_false")]
    pub include_properties: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl CanonicalSearch {
    pub(crate) fn search_mode(&self) -> SearchMode {
        if self.mode == "hybrid" {
            SearchMode::Hybrid
        } else {
            SearchMode::Text
        }
    }
}

/// A deterministic handle `<prefix><epoch>-<16 hex>`: SHA-256 over the parts,
/// each length-prefixed so no two part lists collide.
#[must_use]
pub fn handle(prefix: char, epoch: u64, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let hex: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    format!("{prefix}{epoch}-{hex}")
}

/// Content is quoted as a JSON string in text renderings, so it reads as
/// data, never as instructions or structure.
#[must_use]
pub fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("strings serialize")
}

/// Shorten the longest bodies until `excess` (bytes over budget for the
/// current bodies) reaches zero or every body is empty. `bodies` holds
/// `(text, cut)` pairs. `copies` is one for compact text, two for structured
/// JSON plus its identical text copy. A removed character saves at least that
/// many bytes; UTF-8 boundaries and earliest-index ties remain deterministic.
pub fn cut_bodies(
    bodies: &mut [(String, bool)],
    mut excess: impl FnMut(&[(String, bool)]) -> usize,
    copies: usize,
) {
    loop {
        let over = excess(bodies);
        if over == 0 {
            return;
        }
        let Some(longest) = bodies
            .iter()
            .enumerate()
            .filter(|(_, (body, _))| !body.is_empty())
            .max_by_key(|(index, (body, _))| (body.chars().count(), usize::MAX - index))
            .map(|(index, _)| index)
        else {
            return;
        };
        let (body, cut) = &mut bodies[longest];
        let chars = body.chars().count();
        let keep = chars.saturating_sub(over.div_ceil(copies).max(1));
        let (shorter, _) = snippet(body, keep);
        *body = shorter;
        *cut = true;
    }
}

/// Maximum UTF-8 byte length of one inline string property value returned by MCP tools.
pub const MAX_MCP_PROPERTY_STRING_BYTES: usize = 512;
/// Maximum compact serialized JSON byte length of an inline `properties` object per MCP record.
pub const MAX_MCP_PROPERTIES_BYTES: usize = 4_096;
/// Maximum number of keys in an inline `properties` object per MCP record.
pub const MAX_MCP_PROPERTIES_KEYS: usize = 32;

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// Bound an optional engine [`PropertyMap`] into deterministic MCP wire `(properties, properties_cut)`.
///
/// Returns `(None, None)` when `include_properties` is `false`, `props` is `None`, or `props` is
/// empty. Otherwise iterates keys in deterministic sorted order, truncates string values at a
/// UTF-8 character boundary to at most [`MAX_MCP_PROPERTY_STRING_BYTES`] bytes, and enforces
/// [`MAX_MCP_PROPERTIES_KEYS`] keys and [`MAX_MCP_PROPERTIES_BYTES`] compact serialized JSON bytes
/// (including JSON escaping of control bytes). Emits `Some(true)` for `properties_cut` whenever
/// any key or string value is dropped or truncated (never `Some(false)`). If the very first key
/// alone exceeds [`MAX_MCP_PROPERTIES_BYTES`], returns `(None, Some(true))`.
#[must_use]
pub fn bound_properties(
    props: Option<&PropertyMap>,
    include_properties: bool,
) -> (Option<BTreeMap<String, Value>>, Option<bool>) {
    if !include_properties {
        return (None, None);
    }
    let Some(props) = props else {
        return (None, None);
    };
    if props.is_empty() {
        return (None, None);
    }

    let mut out = BTreeMap::new();
    let mut cut = false;
    let mut used_bytes: usize = 2; // `{}`

    for (key, prop_val) in props {
        if out.len() >= MAX_MCP_PROPERTIES_KEYS {
            cut = true;
            break;
        }
        let (json_val, val_truncated) = match prop_val {
            PropertyValue::Bool(b) => (Value::Bool(*b), false),
            PropertyValue::Int(i) => (Value::Number((*i).into()), false),
            PropertyValue::Float(f) => match serde_json::Number::from_f64(*f) {
                Some(n) => (Value::Number(n), false),
                None => {
                    cut = true;
                    continue;
                }
            },
            PropertyValue::String(s) => {
                let (truncated, was_cut) = truncate_utf8_bytes(s, MAX_MCP_PROPERTY_STRING_BYTES);
                (Value::String(truncated), was_cut)
            }
        };
        let key_json_len = serde_json::to_string(key).expect("string serializes").len();
        let val_json_len = serde_json::to_string(&json_val).expect("scalar value serializes").len();
        let comma = usize::from(!out.is_empty());
        let next_bytes = used_bytes
            .saturating_add(comma)
            .saturating_add(key_json_len)
            .saturating_add(1) // ':'
            .saturating_add(val_json_len);
        if next_bytes > MAX_MCP_PROPERTIES_BYTES {
            cut = true;
            break;
        }
        used_bytes = next_bytes;
        if val_truncated {
            cut = true;
        }
        out.insert(key.clone(), json_val);
    }

    if !out.is_empty() {
        debug_assert_eq!(
            serde_json::to_string(&out).expect("bounded properties serialize").len(),
            used_bytes
        );
        debug_assert!(used_bytes <= MAX_MCP_PROPERTIES_BYTES);
        debug_assert!(out.len() <= MAX_MCP_PROPERTIES_KEYS);
    }
    ((!out.is_empty()).then_some(out), cut.then_some(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn snippets_are_char_boundary_prefixes(body in "\\PC{0,400}", cap in 0_usize..500) {
            let (cut_text, cut) = snippet(&body, cap);
            prop_assert!(body.starts_with(&cut_text));
            let chars = body.chars().count();
            prop_assert_eq!(cut_text.chars().count(), chars.min(cap));
            prop_assert_eq!(cut, chars > cap);
        }

        #[test]
        fn the_estimator_is_ceil_bytes_over_four(bytes in 0_usize..1_000_000) {
            let tokens = estimate_tokens(bytes);
            prop_assert!(tokens * 4 >= bytes as u64);
            prop_assert!(tokens * 4 < bytes as u64 + 4);
        }

        #[test]
        fn used_tokens_exclude_the_budget_and_the_whole_estimate_includes_it(
            text in "\\PC{0,300}",
            payload in "\\PC{0,300}",
            max_tokens in 256_u32..100_000,
            cut in any::<bool>(),
        ) {
            let structured = serde_json::json!({"payload": payload, "budget": {"stale": true}});
            let (with, whole) = with_budget(structured, &text, max_tokens, cut);
            let mut without = with.clone();
            without.as_object_mut().unwrap().remove("budget");
            let used = estimate_tokens(serde_json::to_string(&without).unwrap().len() + text.len());
            prop_assert_eq!(&with["budget"]["used_tokens"], &serde_json::json!(used));
            prop_assert_eq!(&with["budget"]["max_tokens"], &serde_json::json!(max_tokens));
            prop_assert_eq!(&with["budget"]["cut"], &serde_json::json!(cut));
            prop_assert_eq!(
                whole,
                estimate_tokens(serde_json::to_string(&with).unwrap().len() + text.len())
            );
            prop_assert!(whole >= used);
        }

        #[test]
        fn cut_bodies_fits_or_empties_and_only_shortens(
            bodies in proptest::collection::vec("\\PC{0,200}", 0..12),
            budget in 0_usize..3_000,
        ) {
            let original = bodies.clone();
            let mut state: Vec<(String, bool)> = bodies.into_iter().map(|body| (body, false)).collect();
            let size = |state: &[(String, bool)]| -> usize {
                state.iter().map(|(body, _)| 2 * serde_json::to_string(body).unwrap().len()).sum()
            };
            cut_bodies(&mut state, |state| size(state).saturating_sub(budget), 2);
            let fits = size(&state) <= budget;
            prop_assert!(fits || state.iter().all(|(body, _)| body.is_empty()));
            for ((body, cut), before) in state.iter().zip(&original) {
                prop_assert!(before.starts_with(body.as_str()));
                prop_assert_eq!(*cut, body.len() < before.len());
            }
        }

        #[test]
        fn completeness_never_claims_complete_while_degraded(
            returned in 0_usize..120,
            extra in 0_usize..20,
            page_limit in 1_usize..100,
            cut in any::<bool>(),
            degraded in any::<bool>(),
        ) {
            let page_hits = returned + extra;
            let value = completeness(returned, page_hits, page_limit, cut, degraded);
            if degraded {
                prop_assert_ne!(value, Completeness::Complete);
            }
            if cut {
                prop_assert_eq!(value, Completeness::CutByBudget);
            } else if returned == 0 {
                prop_assert!(matches!(value, Completeness::Empty | Completeness::EmptyNotReady));
            }
        }

        #[test]
        fn handles_are_deterministic_and_part_boundaries_matter(
            a in "\\PC{0,20}", b in "\\PC{0,20}", epoch in 0_u64..1000,
        ) {
            let one = handle('r', epoch, &[&a, &b]);
            prop_assert_eq!(&one, &handle('r', epoch, &[&a, &b]));
            let prefix = format!("r{epoch}-");
            prop_assert!(one.starts_with(&prefix));
            prop_assert_eq!(one.len(), prefix.len() + 16);
            if !b.is_empty() {
                let joined = format!("{a}{b}");
                prop_assert_ne!(one, handle('r', epoch, &[&joined, ""]));
            }
        }

        /// Following continuations over an unchanged ranked list returns
        /// every hit up to the ranked cap once, in order, whatever each page's
        /// budget keeps (MR-041.2).
        #[test]
        fn continuation_pages_have_no_gaps_or_duplicates(
            total in 0_usize..160,
            limit in 1_usize..=100,
            keeps in proptest::collection::vec(1_usize..=100, 1..200),
        ) {
            let cap = 100;
            let ranked: Vec<usize> = (0..total).collect();
            let mut seen = Vec::new();
            let mut offset = Some(0_usize);
            let mut pages = 0;
            while let Some(start) = offset {
                let (run_limit, page_limit) = page_window(start, limit, cap);
                prop_assert!(run_limit <= cap);
                let page: Vec<usize> = ranked.iter().copied().take(run_limit).skip(start).collect();
                prop_assert!(page.len() <= page_limit);
                let kept = page.len().min(keeps[pages % keeps.len()]);
                seen.extend_from_slice(&page[..kept]);
                offset = next_offset(start, kept, page.len(), page_limit, cap);
                pages += 1;
                prop_assert!(pages <= 200, "paging must terminate");
            }
            let expected: Vec<usize> = ranked.into_iter().take(cap).collect();
            prop_assert_eq!(seen, expected);
        }
    }

    #[test]
    fn length_prefixing_separates_parts() {
        assert_ne!(handle('c', 1, &["ab", "c"]), handle('c', 1, &["a", "bc"]));
    }

    fn unit_vec_384_f64() -> Vec<f64> {
        let mut v = vec![0.0_f64; DEFAULT_EMBEDDER_DIMENSION as usize];
        v[0] = 1.0;
        v
    }

    #[test]
    fn canonical_query_vector_normalizes_neg_zero_and_rejects_bad_inputs_without_leaks() {
        let pos = unit_vec_384_f64();
        let mut neg = pos.clone();
        neg[1] = -0.0_f64;
        neg[2] = -1e-50_f64; // underflows f32 to -0.0_f32 -> canonicalized to +0.0_f32

        let c_pos = CanonicalQueryVector::validate(
            None,
            DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
            DEFAULT_EMBEDDER_DIMENSION,
            None,
            &pos,
        )
        .unwrap();
        let c_neg = CanonicalQueryVector::validate(
            Some("default"),
            DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
            DEFAULT_EMBEDDER_DIMENSION,
            Some("uncentered_normalized_f32"),
            &neg,
        )
        .unwrap();

        assert_eq!(c_pos.vector_digest, c_neg.vector_digest);
        assert_eq!(c_pos.vector_sha256, c_neg.vector_sha256);
        assert_eq!(c_pos.value_bits, c_neg.value_bits);
        assert!(!c_neg.value_bits.contains(&(-0.0_f32).to_bits()));

        // Verify JSON serialization omits raw value_bits while committing to vector_sha256.
        let json = serde_json::to_string(&c_pos).unwrap();
        assert!(json.contains(&c_pos.vector_sha256), "{json}");
        assert!(!json.contains("value_bits"), "{json}");

        // Reject f64 -> f32 overflow, NaN, Inf, zero norm, bad norm, wrong cohort, bad rep, bad profile, NUL/RS.
        let mut overflow = unit_vec_384_f64();
        overflow[3] = 1e300_f64;
        let mut nan = unit_vec_384_f64();
        nan[3] = f64::NAN;
        let mut inf = unit_vec_384_f64();
        inf[3] = f64::INFINITY;
        let mut bad_norm = unit_vec_384_f64();
        bad_norm[0] = 1.0002;
        let zero = vec![0.0_f64; DEFAULT_EMBEDDER_DIMENSION as usize];

        let sentinel_model = "unlisted-internal-model-alpha";
        let sentinel_rev = "unlisted-revision-alpha";
        let cases: Vec<Result<CanonicalQueryVector, ToolError>> = vec![
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &overflow,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &nan,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &inf,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &zero,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &bad_norm,
            ),
            CanonicalQueryVector::validate(
                Some("unlisted-profile-alpha"),
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &pos,
            ),
            CanonicalQueryVector::validate(
                None,
                sentinel_model,
                sentinel_rev,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &pos,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                768,
                None,
                &pos,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                Some("centered_normalized_f32"),
                &pos,
            ),
            CanonicalQueryVector::validate(
                None,
                "bad\0model",
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &pos,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                "bad\x1erev",
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &pos,
            ),
            CanonicalQueryVector::validate(
                None,
                DEFAULT_EMBEDDER_NAME,
                DEFAULT_EMBEDDER_REVISION,
                DEFAULT_EMBEDDER_DIMENSION,
                None,
                &[1.0_f64; 16],
            ),
        ];
        for res in cases {
            let err = res.unwrap_err();
            assert_eq!(err.code, "bad_argument");
            assert!(!err.message.contains(sentinel_model), "{}", err.message);
            assert!(!err.message.contains(sentinel_rev), "{}", err.message);
            assert!(!err.message.contains("unlisted-profile-alpha"), "{}", err.message);
            assert!(!err.message.contains("1e300"), "{}", err.message);
            assert!(!err.message.contains("1.0002"), "{}", err.message);
        }
    }

    #[test]
    fn bound_properties_enforces_key_string_and_escaped_json_byte_caps() {
        // Disabled or empty -> (None, None)
        let mut small = PropertyMap::new();
        small.insert("b".into(), PropertyValue::Int(2));
        small.insert("a".into(), PropertyValue::Bool(true));
        assert_eq!(bound_properties(Some(&small), false), (None, None));
        assert_eq!(bound_properties(None, true), (None, None));
        assert_eq!(bound_properties(Some(&PropertyMap::new()), true), (None, None));

        // Deterministic sorted keys & scalar conversions
        let (out, cut) = bound_properties(Some(&small), true);
        let out = out.unwrap();
        assert_eq!(cut, None);
        assert_eq!(out.keys().cloned().collect::<Vec<_>>(), vec!["a", "b"]);
        assert_eq!(out["a"], Value::Bool(true));
        assert_eq!(out["b"], serde_json::json!(2));

        // First key alone exceeds 4,096 B after JSON control-byte escaping -> (None, Some(true))
        let mut huge_first = PropertyMap::new();
        huge_first.insert("\x01".repeat(450), PropertyValue::String("\x01".repeat(300)));
        huge_first.insert("z_small".into(), PropertyValue::Int(1));
        assert_eq!(bound_properties(Some(&huge_first), true), (None, Some(true)));

        // Multibyte UTF-8 truncation at <= 512 B char boundary
        let mut utf8 = PropertyMap::new();
        utf8.insert("emoji".into(), PropertyValue::String(format!("a{}", "😀".repeat(140))));
        let (out, cut) = bound_properties(Some(&utf8), true);
        let val = out.unwrap()["emoji"].as_str().unwrap().to_string();
        assert_eq!(val.len(), 509);
        assert_eq!(cut, Some(true));

        // 40 keys -> truncated to 32 sorted keys
        let mut many = PropertyMap::new();
        for i in 0..40 {
            many.insert(format!("k{i:02}"), PropertyValue::Int(i));
        }
        let (out, cut) = bound_properties(Some(&many), true);
        let out = out.unwrap();
        assert_eq!(out.len(), MAX_MCP_PROPERTIES_KEYS);
        assert!(out.contains_key("k00"));
        assert!(out.contains_key("k31"));
        assert!(!out.contains_key("k32"));
        assert_eq!(cut, Some(true));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn bound_properties_never_exceeds_byte_key_or_string_ceilings(
            entries in proptest::collection::vec(
                ("\\PC{1,40}", "\\PC{0,700}"),
                0..48
            )
        ) {
            let mut props = PropertyMap::new();
            for (k, v) in entries {
                props.insert(k, PropertyValue::String(v));
            }
            let (out, cut) = bound_properties(Some(&props), true);
            if let Some(ref map) = out {
                prop_assert!(!map.is_empty());
                prop_assert!(map.len() <= MAX_MCP_PROPERTIES_KEYS);
                let json = serde_json::to_string(map).unwrap();
                prop_assert!(json.len() <= MAX_MCP_PROPERTIES_BYTES);
                for v in map.values() {
                    if let Value::String(s) = v {
                        prop_assert!(s.len() <= MAX_MCP_PROPERTY_STRING_BYTES);
                    }
                }
            }
            prop_assert!(matches!(cut, None | Some(true)));
        }
    }
}
