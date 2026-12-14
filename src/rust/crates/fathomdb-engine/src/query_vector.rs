//! Compatible precomputed query-vector input, numerical validation, and
//! snapshot profile/mean hashing (0.8.37 Slice 50).
//!
//! Leaf module: MUST NOT depend on `crate::search` so `frozen_read` can hash
//! raw `_fathomdb_embedder_profiles` snapshot state without violating
//! `forbid-dependency frozen_read search`.

use fathomdb_embedder_api::EmbedderIdentity;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::errors::EngineError;
use crate::mean::{identity_requires_mean_centering, MEAN_VEC_PIN_THRESHOLD};
use crate::open::{DEFAULT_EMBEDDER_DIMENSION, DEFAULT_EMBEDDER_NAME, DEFAULT_EMBEDDER_REVISION};
use crate::packed_vector::{QuantMode, MAX_CHUNK_ROWS, MAX_PROFILE_DIMENSION};

/// Default stored profile key targeted by precomputed query vectors.
pub(crate) const DEFAULT_QUERY_VECTOR_PROFILE: &str = "default";

/// Maximum allowed deviation of the `f64`-computed L2 norm from `1.0`.
///
/// Caller-supplied vectors must already be unit-normalized; FathomDB never
/// silently renormalizes or subtracts `mean_vec` at the input boundary.
pub(crate) const QUERY_VECTOR_L2_NORM_TOLERANCE: f64 = 1e-4_f64;

const MAX_METADATA_STRING_BYTES: usize = 4096;
const VECTOR_HASH_DOMAIN: &[u8] = b"fathomdb.query_vector.v1\0";
const PROFILE_MEAN_HASH_DOMAIN: &[u8] = b"fathomdb.query_profile_mean.v1\0";
const PROFILE_ABSENT_SENTINEL: &[u8] = b"fathomdb.query_profile_mean.absent.v1\0";
const SERVING_PROFILE_HASH_DOMAIN: &[u8] = b"fathomdb.serving_profile_state.v1\0";

/// Closed declaration of centering and normalization applied to a
/// caller-supplied query vector.
///
/// Encodes both centering and normalization in one closed enum so callers
/// cannot pass ambiguous partial flags.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum QueryVectorRepresentation {
    /// Uncentered, L2-normalized `f32` vector matching the built-in default
    /// embedding provider (`wire: "uncentered_normalized_f32"`).
    #[default]
    #[serde(rename = "uncentered_normalized_f32")]
    UncenteredNormalizedF32,
}

impl QueryVectorRepresentation {
    /// Stable lower-snake-case wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UncenteredNormalizedF32 => "uncentered_normalized_f32",
        }
    }

    /// Parse a wire string into a supported representation, returning `None`
    /// for unrecognized spellings.
    #[must_use]
    pub fn from_str_opt(value: &str) -> Option<Self> {
        match value {
            "uncentered_normalized_f32" => Some(Self::UncenteredNormalizedF32),
            _ => None,
        }
    }
}

/// Caller-supplied precomputed query vector targeting an existing supported
/// stored embedder profile.
///
/// # Contract
///
/// - `profile`, `embedder_name`, `embedder_revision`, and `dimension` select
///   and check an existing stored profile (`"default"` in the current default
///   supported cohort). They are compatibility metadata, **not** cryptographic
///   provenance of how `values` were computed.
/// - `values` must be uncentered, finite, and L2-normalized (`||v||_2` within
///   `1.0 ± 1e-4` in `f64`). FathomDB never silently renormalizes or subtracts
///   `mean_vec` at the input boundary.
/// - Unknown JSON fields are rejected fail-closed (`deny_unknown_fields`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct QueryVectorInput {
    /// Stored profile key (`"default"`).
    pub profile: String,
    /// Expected stored embedder identity name.
    pub embedder_name: String,
    /// Expected stored embedder identity revision.
    pub embedder_revision: String,
    /// Expected stored vector dimension.
    pub dimension: u32,
    /// Declared centering and normalization representation for `values`.
    pub representation: QueryVectorRepresentation,
    /// Uncentered, L2-normalized `f32` query vector components.
    pub values: Vec<f32>,
}

impl QueryVectorInput {
    /// Construct a precomputed query vector targeting the `"default"` stored
    /// profile with [`QueryVectorRepresentation::UncenteredNormalizedF32`].
    #[must_use]
    pub fn new(
        embedder_name: impl Into<String>,
        embedder_revision: impl Into<String>,
        dimension: u32,
        values: Vec<f32>,
    ) -> Self {
        Self {
            profile: DEFAULT_QUERY_VECTOR_PROFILE.to_string(),
            embedder_name: embedder_name.into(),
            embedder_revision: embedder_revision.into(),
            dimension,
            representation: QueryVectorRepresentation::UncenteredNormalizedF32,
            values,
        }
    }

    /// Override the targeted stored profile key.
    #[must_use]
    pub fn with_profile(mut self, profile: impl Into<String>) -> Self {
        self.profile = profile.into();
        self
    }

    /// Override the declared vector representation.
    #[must_use]
    pub fn with_representation(mut self, representation: QueryVectorRepresentation) -> Self {
        self.representation = representation;
        self
    }
}

/// Validated, canonicalized query vector carried across the reader pool.
///
/// Negative zero (`-0.0_f32`) is canonicalized to `+0.0_f32` before hashing
/// and scoring so semantically equal vectors share identical commitments.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CanonicalQueryVector {
    profile: String,
    embedder_name: String,
    embedder_revision: String,
    dimension: u32,
    representation: QueryVectorRepresentation,
    values: Vec<f32>,
    vector_hash: [u8; 32],
}

impl CanonicalQueryVector {
    /// Validate caller-supplied `QueryVectorInput` fail-closed.
    ///
    /// Rejects invalid profile/string bounds, unsupported representation or
    /// dimension, non-finite values, zero norm, and L2 norm outside
    /// `1.0 ± 1e-4` (computed in `f64`). Never renormalizes or mean-centers.
    pub(crate) fn validate(input: &QueryVectorInput) -> Result<Self, EngineError> {
        validate_metadata_string("query_vector.profile", &input.profile)?;
        validate_metadata_string("query_vector.embedder_name", &input.embedder_name)?;
        validate_metadata_string("query_vector.embedder_revision", &input.embedder_revision)?;

        if input.profile != DEFAULT_QUERY_VECTOR_PROFILE {
            return Err(EngineError::InvalidArgument {
                msg: format!(
                    "query_vector.profile must be {:?}, got {:?}",
                    DEFAULT_QUERY_VECTOR_PROFILE, input.profile
                ),
            });
        }
        match input.representation {
            QueryVectorRepresentation::UncenteredNormalizedF32 => {}
        }
        if input.dimension != DEFAULT_EMBEDDER_DIMENSION {
            return Err(EngineError::InvalidArgument {
                msg: format!(
                    "query_vector.dimension must be {}, got {}",
                    DEFAULT_EMBEDDER_DIMENSION, input.dimension
                ),
            });
        }
        let expected_len = DEFAULT_EMBEDDER_DIMENSION as usize;
        if input.values.len() != expected_len {
            return Err(EngineError::InvalidArgument {
                msg: format!(
                    "query_vector.values length {} does not match dimension {}",
                    input.values.len(),
                    input.dimension
                ),
            });
        }

        let mut canonical = Vec::with_capacity(expected_len);
        let mut sum_sq: f64 = 0.0;
        for (idx, &raw) in input.values.iter().enumerate() {
            if !raw.is_finite() {
                return Err(EngineError::InvalidArgument {
                    msg: format!("query_vector.values[{idx}] must be finite, got {raw}"),
                });
            }
            // Clear IEEE-754 sign bit on -0.0 without altering any other bit pattern.
            let c = if raw == 0.0 { 0.0_f32 } else { raw };
            let cf = f64::from(c);
            sum_sq += cf * cf;
            canonical.push(c);
        }

        let norm = sum_sq.sqrt();
        if norm == 0.0 || !norm.is_finite() {
            return Err(EngineError::InvalidArgument {
                msg: "query_vector.values must have positive finite L2 norm".to_string(),
            });
        }
        if (norm - 1.0_f64).abs() > QUERY_VECTOR_L2_NORM_TOLERANCE {
            return Err(EngineError::InvalidArgument {
                msg: format!(
                    "query_vector.values L2 norm {norm:.8} is outside 1.0 ± {QUERY_VECTOR_L2_NORM_TOLERANCE}"
                ),
            });
        }

        let vector_hash = compute_vector_hash(
            &input.profile,
            &input.embedder_name,
            &input.embedder_revision,
            input.dimension,
            input.representation,
            &canonical,
        );

        Ok(Self {
            profile: input.profile.clone(),
            embedder_name: input.embedder_name.clone(),
            embedder_revision: input.embedder_revision.clone(),
            dimension: input.dimension,
            representation: input.representation,
            values: canonical,
            vector_hash,
        })
    }

    #[inline]
    pub(crate) fn values(&self) -> &[f32] {
        &self.values
    }

    #[inline]
    pub(crate) fn vector_hash(&self) -> [u8; 32] {
        self.vector_hash
    }

    #[inline]
    pub(crate) fn embedder_name(&self) -> &str {
        &self.embedder_name
    }

    #[inline]
    pub(crate) fn embedder_revision(&self) -> &str {
        &self.embedder_revision
    }

    #[inline]
    pub(crate) fn dimension(&self) -> u32 {
        self.dimension
    }
}

/// Validated stored default profile metadata and canonical profile/mean hash
/// observed on one snapshot transaction.
#[derive(Clone, Debug)]
pub(crate) struct ValidatedSnapshotProfile {
    pub(crate) identity: EmbedderIdentity,
    pub(crate) profile_mean_hash: [u8; 32],
}

/// Validate the stored `'default'` row in `_fathomdb_embedder_profiles` and its
/// mean-pin state on `connection` (before any vector scan).
///
/// Error classification:
/// - Missing `'default'` row, malformed column SQLite storage classes,
///   out-of-range `dimension`/`chunk_rows`, unknown `quant_mode`, unexpected
///   `model_blob`, wrong-length/non-finite `mean_vec`, or missing `mean_vec`
///   when `>= MEAN_VEC_PIN_THRESHOLD` (`256`) rows exist for a mean-centered
///   identity -> [`EngineError::Storage`].
/// - Well-formed stored profile outside the supported default cohort ->
///   [`EngineError::InvalidArgument`].
pub(crate) fn validate_snapshot_default_profile(
    connection: &Connection,
) -> Result<ValidatedSnapshotProfile, EngineError> {
    let raw = read_raw_default_profile(connection)?.ok_or(EngineError::Storage)?;

    if raw.dimension <= 0 || raw.dimension > MAX_PROFILE_DIMENSION as i64 {
        return Err(EngineError::Storage);
    }
    if raw.chunk_rows <= 0 || raw.chunk_rows > MAX_CHUNK_ROWS as i64 {
        return Err(EngineError::Storage);
    }
    let dim_u32 = u32::try_from(raw.dimension).map_err(|_| EngineError::Storage)?;
    let dim_usize = dim_u32 as usize;
    let chunk_rows_u32 = u32::try_from(raw.chunk_rows).map_err(|_| EngineError::Storage)?;

    let quant_mode = QuantMode::parse(&raw.quant_mode).map_err(|_| EngineError::Storage)?;
    match quant_mode {
        QuantMode::Bin1F32 | QuantMode::Bin1Sq8F32 => {
            if raw.model_blob.is_some() {
                return Err(EngineError::Storage);
            }
        }
    }

    if let Some(mean_bytes) = raw.mean_vec.as_deref() {
        let expected_bytes = dim_usize.checked_mul(4).ok_or(EngineError::Storage)?;
        if mean_bytes.len() != expected_bytes {
            return Err(EngineError::Storage);
        }
        for chunk in mean_bytes.chunks_exact(4) {
            let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if !value.is_finite() {
                return Err(EngineError::Storage);
            }
        }
    }

    let stored_id = EmbedderIdentity {
        name: raw.name.clone(),
        revision: raw.revision.clone(),
        dimension: dim_u32,
    };

    if raw.mean_vec.is_none() && identity_requires_mean_centering(&stored_id) {
        let offset = i64::try_from(MEAN_VEC_PIN_THRESHOLD.saturating_sub(1))
            .map_err(|_| EngineError::Storage)?;
        let reached_threshold: bool = connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc LIMIT 1 OFFSET ?1)",
            )
            .and_then(|mut stmt| stmt.query_row([offset], |row| row.get(0)))
            .map_err(|_| EngineError::Storage)?;
        if reached_threshold {
            return Err(EngineError::Storage);
        }
    }

    // Well-formed stored profile must belong to the current default supported cohort.
    if stored_id.name != DEFAULT_EMBEDDER_NAME
        || stored_id.revision != DEFAULT_EMBEDDER_REVISION
        || stored_id.dimension != DEFAULT_EMBEDDER_DIMENSION
    {
        return Err(EngineError::InvalidArgument {
            msg: format!(
                "stored default embedder profile '{}@{}' (dim={}) is outside the supported precomputed query cohort",
                stored_id.name, stored_id.revision, stored_id.dimension
            ),
        });
    }

    let profile_mean_hash = compute_profile_mean_hash(
        DEFAULT_QUERY_VECTOR_PROFILE,
        &raw.name,
        &raw.revision,
        dim_u32,
        chunk_rows_u32,
        quant_mode.as_str(),
        raw.mean_vec.as_deref(),
    );

    Ok(ValidatedSnapshotProfile { identity: stored_id, profile_mean_hash })
}

/// Validate the stored `'default'` profile and mean state on `connection` and
/// verify that `canonical` matches the stored `(name, revision, dimension)`.
pub(crate) fn validate_snapshot_profile_and_mean(
    connection: &Connection,
    canonical: &CanonicalQueryVector,
) -> Result<ValidatedSnapshotProfile, EngineError> {
    let validated = validate_snapshot_default_profile(connection)?;
    if canonical.embedder_name() != validated.identity.name
        || canonical.embedder_revision() != validated.identity.revision
        || canonical.dimension() != validated.identity.dimension
    {
        return Err(EngineError::InvalidArgument {
            msg: format!(
                "query_vector identity '{}@{}' (dim={}) does not match stored default profile '{}@{}' (dim={})",
                canonical.embedder_name(),
                canonical.embedder_revision(),
                canonical.dimension(),
                validated.identity.name,
                validated.identity.revision,
                validated.identity.dimension,
            ),
        });
    }
    Ok(validated)
}

/// Hash the raw snapshot `_fathomdb_embedder_profiles` (`profile = 'default'`)
/// row for `frozen_read::serving_encoding_v4` (Schema `>= 41` only).
///
/// Fails closed with [`EngineError::Storage`] on any malformed column storage
/// class so `frozen_read::validate_snapshot` maps it to `StateUnavailable`.
/// Returns an explicit domain-tagged absent hash when no `'default'` row exists.
pub(crate) fn snapshot_default_profile_hash(
    connection: &Connection,
) -> Result<[u8; 32], EngineError> {
    let mut hasher = Sha256::new();
    hasher.update(SERVING_PROFILE_HASH_DOMAIN);
    match read_raw_default_profile(connection)? {
        None => {
            hasher.update([0_u8]);
            hasher.update(PROFILE_ABSENT_SENTINEL);
        }
        Some(raw) => {
            hasher.update([1_u8]);
            update_str(&mut hasher, DEFAULT_QUERY_VECTOR_PROFILE);
            update_str(&mut hasher, &raw.name);
            update_str(&mut hasher, &raw.revision);
            hasher.update(raw.dimension.to_be_bytes());
            hasher.update(raw.chunk_rows.to_be_bytes());
            update_str(&mut hasher, &raw.quant_mode);
            update_optional_bytes(&mut hasher, raw.mean_vec.as_deref());
            update_optional_bytes(&mut hasher, raw.model_blob.as_deref());
        }
    }
    Ok(hasher.finalize().into())
}

struct RawDefaultProfile {
    name: String,
    revision: String,
    dimension: i64,
    mean_vec: Option<Vec<u8>>,
    chunk_rows: i64,
    quant_mode: String,
    model_blob: Option<Vec<u8>>,
}

fn read_raw_default_profile(
    connection: &Connection,
) -> Result<Option<RawDefaultProfile>, EngineError> {
    let mut stmt = connection
        .prepare_cached(
            "SELECT name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob \
             FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
        )
        .map_err(|_| EngineError::Storage)?;
    let row = stmt
        .query_row([], |row| {
            let name = decode_text_strict(row.get_ref(0)?)?;
            let revision = decode_text_strict(row.get_ref(1)?)?;
            let dimension = decode_int_strict(row.get_ref(2)?)?;
            let mean_vec = decode_opt_blob_strict(row.get_ref(3)?)?;
            let chunk_rows = decode_int_strict(row.get_ref(4)?)?;
            let quant_mode = decode_text_strict(row.get_ref(5)?)?;
            let model_blob = decode_opt_blob_strict(row.get_ref(6)?)?;
            Ok(RawDefaultProfile {
                name,
                revision,
                dimension,
                mean_vec,
                chunk_rows,
                quant_mode,
                model_blob,
            })
        })
        .optional()
        .map_err(|_| EngineError::Storage)?;
    Ok(row)
}

fn decode_text_strict(value: ValueRef<'_>) -> rusqlite::Result<String> {
    match value {
        ValueRef::Text(bytes) => {
            std::str::from_utf8(bytes).map(ToString::to_string).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })
        }
        other => Err(rusqlite::Error::InvalidColumnType(0, "text".to_string(), other.data_type())),
    }
}

fn decode_int_strict(value: ValueRef<'_>) -> rusqlite::Result<i64> {
    match value {
        ValueRef::Integer(v) => Ok(v),
        other => {
            Err(rusqlite::Error::InvalidColumnType(0, "integer".to_string(), other.data_type()))
        }
    }
}

fn decode_opt_blob_strict(value: ValueRef<'_>) -> rusqlite::Result<Option<Vec<u8>>> {
    match value {
        ValueRef::Null => Ok(None),
        ValueRef::Blob(bytes) => Ok(Some(bytes.to_vec())),
        other => Err(rusqlite::Error::InvalidColumnType(0, "blob".to_string(), other.data_type())),
    }
}

fn validate_metadata_string(field: &str, value: &str) -> Result<(), EngineError> {
    if value.is_empty() {
        return Err(EngineError::InvalidArgument { msg: format!("{field} must not be empty") });
    }
    if value.len() > MAX_METADATA_STRING_BYTES {
        return Err(EngineError::InvalidArgument {
            msg: format!("{field} exceeds maximum length of {MAX_METADATA_STRING_BYTES} bytes"),
        });
    }
    if value.as_bytes().contains(&0) || value.as_bytes().contains(&0x1e) {
        return Err(EngineError::InvalidArgument {
            msg: format!("{field} must not contain NUL or record-separator bytes"),
        });
    }
    Ok(())
}

fn compute_vector_hash(
    profile: &str,
    embedder_name: &str,
    embedder_revision: &str,
    dimension: u32,
    representation: QueryVectorRepresentation,
    canonical_values: &[f32],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(VECTOR_HASH_DOMAIN);
    update_str(&mut hasher, profile);
    update_str(&mut hasher, embedder_name);
    update_str(&mut hasher, embedder_revision);
    hasher.update(dimension.to_be_bytes());
    update_str(&mut hasher, representation.as_str());
    let byte_len = u32::try_from(canonical_values.len().saturating_mul(4)).unwrap_or(u32::MAX);
    hasher.update(byte_len.to_be_bytes());
    for &value in canonical_values {
        hasher.update(value.to_bits().to_le_bytes());
    }
    hasher.finalize().into()
}

fn compute_profile_mean_hash(
    profile: &str,
    name: &str,
    revision: &str,
    dimension: u32,
    chunk_rows: u32,
    quant_mode: &str,
    mean_bytes: Option<&[u8]>,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PROFILE_MEAN_HASH_DOMAIN);
    hasher.update([1_u8]);
    update_str(&mut hasher, profile);
    update_str(&mut hasher, name);
    update_str(&mut hasher, revision);
    hasher.update(dimension.to_be_bytes());
    hasher.update(chunk_rows.to_be_bytes());
    update_str(&mut hasher, quant_mode);
    update_optional_bytes(&mut hasher, mean_bytes);
    hasher.finalize().into()
}

fn update_str(hasher: &mut Sha256, value: &str) {
    let len = u32::try_from(value.len()).unwrap_or(u32::MAX);
    hasher.update(len.to_be_bytes());
    hasher.update(value.as_bytes());
}

fn update_optional_bytes(hasher: &mut Sha256, value: Option<&[u8]>) {
    match value {
        None => hasher.update([0_u8]),
        Some(bytes) => {
            hasher.update([1_u8]);
            let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            hasher.update(len.to_be_bytes());
            hasher.update(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn unit_vec_384() -> Vec<f32> {
        let mut v = vec![0.0_f32; DEFAULT_EMBEDDER_DIMENSION as usize];
        v[0] = 1.0;
        v
    }

    fn valid_input(values: Vec<f32>) -> QueryVectorInput {
        QueryVectorInput::new(
            DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
            DEFAULT_EMBEDDER_DIMENSION,
            values,
        )
    }

    #[test]
    fn representation_wire_round_trip() {
        assert_eq!(
            QueryVectorRepresentation::UncenteredNormalizedF32.as_str(),
            "uncentered_normalized_f32"
        );
        assert_eq!(
            QueryVectorRepresentation::from_str_opt("uncentered_normalized_f32"),
            Some(QueryVectorRepresentation::UncenteredNormalizedF32)
        );
        assert_eq!(QueryVectorRepresentation::from_str_opt("centered_normalized_f32"), None);
        assert_eq!(QueryVectorRepresentation::from_str_opt(""), None);
    }

    #[test]
    fn serde_rejects_unknown_fields_and_unknown_representation() {
        let valid = valid_input(unit_vec_384());
        let json = serde_json::to_string(&valid).unwrap();
        let decoded: QueryVectorInput = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, valid);

        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value.as_object_mut().unwrap().insert("extra".into(), serde_json::json!(1));
        assert!(serde_json::from_value::<QueryVectorInput>(value).is_err());

        let mut bad_rep: serde_json::Value = serde_json::from_str(&json).unwrap();
        bad_rep
            .as_object_mut()
            .unwrap()
            .insert("representation".into(), serde_json::json!("centered_normalized_f32"));
        assert!(serde_json::from_value::<QueryVectorInput>(bad_rep).is_err());
    }

    #[test]
    fn canonical_validation_rejects_zero_nonfinite_dim_and_norm_drift() {
        let zero = valid_input(vec![0.0_f32; 384]);
        assert!(matches!(
            CanonicalQueryVector::validate(&zero),
            Err(EngineError::InvalidArgument { .. })
        ));

        let mut nan = unit_vec_384();
        nan[10] = f32::NAN;
        assert!(matches!(
            CanonicalQueryVector::validate(&valid_input(nan)),
            Err(EngineError::InvalidArgument { .. })
        ));

        let mut inf = unit_vec_384();
        inf[10] = f32::INFINITY;
        assert!(matches!(
            CanonicalQueryVector::validate(&valid_input(inf)),
            Err(EngineError::InvalidArgument { .. })
        ));

        let mut neg_inf = unit_vec_384();
        neg_inf[10] = f32::NEG_INFINITY;
        assert!(matches!(
            CanonicalQueryVector::validate(&valid_input(neg_inf)),
            Err(EngineError::InvalidArgument { .. })
        ));

        let short = valid_input(vec![1.0_f32; 16]);
        assert!(matches!(
            CanonicalQueryVector::validate(&short),
            Err(EngineError::InvalidArgument { .. })
        ));

        let wrong_dim = QueryVectorInput::new(
            DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
            768,
            unit_vec_384(),
        );
        assert!(matches!(
            CanonicalQueryVector::validate(&wrong_dim),
            Err(EngineError::InvalidArgument { .. })
        ));

        let wrong_profile = valid_input(unit_vec_384()).with_profile("alt");
        assert!(matches!(
            CanonicalQueryVector::validate(&wrong_profile),
            Err(EngineError::InvalidArgument { .. })
        ));

        let bad_nul =
            QueryVectorInput::new("bad\0name", DEFAULT_EMBEDDER_REVISION, 384, unit_vec_384());
        assert!(matches!(
            CanonicalQueryVector::validate(&bad_nul),
            Err(EngineError::InvalidArgument { .. })
        ));

        let bad_rs =
            QueryVectorInput::new("bad\x1ename", DEFAULT_EMBEDDER_REVISION, 384, unit_vec_384());
        assert!(matches!(
            CanonicalQueryVector::validate(&bad_rs),
            Err(EngineError::InvalidArgument { .. })
        ));

        // Exact tolerance boundary: 1.0 + 2e-4 fails, 1.0 + 5e-5 passes.
        let mut drift_high = unit_vec_384();
        drift_high[0] = 1.0002_f32;
        assert!(matches!(
            CanonicalQueryVector::validate(&valid_input(drift_high)),
            Err(EngineError::InvalidArgument { .. })
        ));

        let mut drift_ok = unit_vec_384();
        drift_ok[0] = 1.00005_f32;
        let canonical = CanonicalQueryVector::validate(&valid_input(drift_ok)).unwrap();
        // Never silently renormalized.
        assert_eq!(canonical.values()[0].to_bits(), 1.00005_f32.to_bits());
    }

    proptest! {
        #[test]
        fn negative_zero_canonicalization_and_hash_idempotence(
            zero_mask in prop::collection::vec(any::<bool>(), 384),
            active_idx in 0usize..384usize,
            sign in prop::bool::ANY,
        ) {
            let mut pos = vec![0.0_f32; 384];
            let mut neg = vec![0.0_f32; 384];
            for i in 0..384 {
                if zero_mask[i] {
                    neg[i] = -0.0_f32;
                }
            }
            let val = if sign { 1.0_f32 } else { -1.0_f32 };
            pos[active_idx] = val;
            neg[active_idx] = val;

            let c_pos = CanonicalQueryVector::validate(&valid_input(pos)).unwrap();
            let c_neg = CanonicalQueryVector::validate(&valid_input(neg)).unwrap();
            prop_assert_eq!(c_pos.vector_hash(), c_neg.vector_hash());
            for &v in c_neg.values() {
                prop_assert_ne!(v.to_bits(), (-0.0_f32).to_bits());
            }
            // Repeated validation is idempotent.
            let c_again = CanonicalQueryVector::validate(&valid_input(c_neg.values().to_vec())).unwrap();
            prop_assert_eq!(c_again.vector_hash(), c_neg.vector_hash());
        }

        #[test]
        fn norm_tolerance_accepts_inside_and_rejects_outside(
            inside_delta in -5e-5_f64..5e-5_f64,
            outside_delta in 2e-4_f64..0.5_f64,
            outside_neg in prop::bool::ANY,
            idx in 0usize..384usize,
        ) {
            let mut ok_vec = vec![0.0_f32; 384];
            ok_vec[idx] = (1.0_f64 + inside_delta) as f32;
            let validated = CanonicalQueryVector::validate(&valid_input(ok_vec.clone()));
            prop_assert!(validated.is_ok());
            // Verify zero silent renormalization: value bits remain unchanged.
            prop_assert_eq!(validated.unwrap().values()[idx].to_bits(), ok_vec[idx].to_bits());

            let scale = if outside_neg { 1.0_f64 - outside_delta } else { 1.0_f64 + outside_delta };
            let mut bad_vec = vec![0.0_f32; 384];
            bad_vec[idx] = scale as f32;
            let rejected = matches!(
                CanonicalQueryVector::validate(&valid_input(bad_vec)),
                Err(EngineError::InvalidArgument { .. })
            );
            prop_assert!(rejected);
        }

        #[test]
        fn json_unknown_field_rejected_for_arbitrary_key(
            extra_key in "[a-zA-Z_][a-zA-Z0-9_]{0,24}".prop_filter(
                "not a known field",
                |k| !matches!(
                    k.as_str(),
                    "profile" | "embedder_name" | "embedder_revision" | "dimension" | "representation" | "values"
                ),
            ),
        ) {
            let valid = valid_input(unit_vec_384());
            let mut value = serde_json::to_value(&valid).unwrap();
            value.as_object_mut().unwrap().insert(extra_key, serde_json::json!("unexpected"));
            prop_assert!(serde_json::from_value::<QueryVectorInput>(value).is_err());
        }
    }
}
