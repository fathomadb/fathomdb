//! Pure exact-source rendering. Caller-supplied resolved values are not authenticated here.

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    CeHitObservation, CeScoreStatus, EngineError, EvidenceRefV1, EvidenceSidecarEntryV1,
    ResolvedEvidenceV1, SearchHit, SourceLocator,
};

mod codec;
pub use codec::{map_ce_winner_to_evidence_json, pack_evidence_json};

const MAX_SLOTS: usize = 50;
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_IDENTITY_BYTES: usize = 256 * 1024;
const MAX_MAP_BYTES: usize = 512 * 1024;
const MAX_TRANSPORT_BYTES: usize = 128 * 1024 * 1024;

/// One previously resolved caller value and an optional canonical-source selection.
/// These values establish structural consistency, never current authorization.
#[derive(Clone, Debug, PartialEq)]
pub struct EvidencePackInput {
    /// Opaque reference retained unchanged; not authenticated by this helper.
    pub evidence_ref: EvidenceRefV1,
    /// Caller-supplied output of an authorized evidence resolver.
    pub resolved: ResolvedEvidenceV1,
    /// Optional range contained within the resolved locator; UTF-8 bytes, not characters.
    pub selection: Option<SourceLocator>,
}

/// Required rendering envelope; no model, storage access or default prompt budget.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidencePackOptions {
    /// Entire rendered UTF-8 string, including framing (`1..=65,536`).
    pub budget_bytes: u32,
}

/// Exact rendered text plus one positional outcome per supplied slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EvidencePack {
    /// Generated label framing and unchanged source excerpts.
    pub text: String,
    /// UTF-8 byte length of `text`, including all framing and separators.
    pub bytes_used: u32,
    /// Input-order outcomes; omitted slots retain their index and consume no label text.
    pub entries: Vec<EvidencePackEntry>,
}

/// Closed outcome. Source and rendered ranges are half-open UTF-8 byte coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EvidencePackEntry {
    /// A whole selected span was rendered and maps exactly back to its source.
    Emitted {
        /// Zero-based input position.
        input_index: u32,
        /// Safe presentation label `e{input_index+1}`; not authority.
        label: String,
        /// Original opaque reference.
        evidence_ref: String,
        /// Resolved artifact revision, distinct from a CE record-version locator.
        artifact_revision_id: String,
        /// Resolved canonical source identity.
        source_id: String,
        /// Resolved canonical source version.
        source_version_id: String,
        /// Resolved immutable canonical source revision.
        source_revision_id: String,
        /// SHA-256 of the entire canonical source body.
        canonical_source_hash: String,
        /// Inclusive canonical-source byte coordinate.
        #[serde(serialize_with = "decimal")]
        source_start_byte: u64,
        /// Exclusive canonical-source byte coordinate.
        #[serde(serialize_with = "decimal")]
        source_end_byte: u64,
        /// Inclusive rendered coordinate of source text, excluding label framing.
        rendered_start_byte: u32,
        /// Exclusive rendered coordinate of source text.
        rendered_end_byte: u32,
    },
    /// This whole span did not fit; later slots were still considered.
    BudgetExceeded {
        /// Zero-based input position.
        input_index: u32,
    },
    /// The selected span was empty and emitted no framing.
    EmptySpan {
        /// Zero-based input position.
        input_index: u32,
    },
}

/// Structural CE-to-source mapping; never an authenticated provenance assertion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CeEvidenceMapping {
    /// The exact winning artifact-body bytes map to this canonical-source range.
    Mapped {
        /// Inclusive canonical-source byte coordinate.
        #[serde(serialize_with = "decimal")]
        source_start_byte: u64,
        /// Exclusive canonical-source byte coordinate.
        #[serde(serialize_with = "decimal")]
        source_end_byte: u64,
    },
    /// No selection is substituted. Reason is `winner_unavailable`,
    /// `identity_mismatch`, `body_hash_mismatch`, `body_mismatch`, or `invalid_winner_span`.
    Unmappable {
        /// Closed structural mismatch reason; contains no source content.
        reason: String,
    },
}

fn decimal<S: serde::Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}
fn invalid(field: &str) -> EngineError {
    EngineError::InvalidArgument { msg: format!("invalid evidence pack {field}") }
}
#[cfg(test)]
std::thread_local! { static HASH_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
fn digest(body: &str) -> String {
    #[cfg(test)]
    HASH_CALLS.with(|count| count.set(count.get() + 1));
    Sha256::digest(body.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}
fn range(locator: &SourceLocator, body: &str) -> Result<(usize, usize), EngineError> {
    let (start, end) = match locator {
        SourceLocator::WholeBody => (0, body.len()),
        SourceLocator::Utf8Bytes { start_inclusive, end_exclusive } => (
            usize::try_from(*start_inclusive).map_err(|_| invalid("locator"))?,
            usize::try_from(*end_exclusive).map_err(|_| invalid("locator"))?,
        ),
    };
    body.get(start..end).ok_or_else(|| invalid("locator"))?;
    Ok((start, end))
}

#[derive(Clone, Copy)]
struct Source<'a> {
    schema_version: u32,
    logical_id: Option<&'a str>,
    artifact_revision_id: &'a str,
    source_id: &'a str,
    source_version_id: &'a str,
    source_revision_id: &'a str,
    canonical_source_hash: &'a str,
    body: &'a str,
    evidence_text: &'a str,
    locator: &'a SourceLocator,
    artifact_class: &'a str,
}
impl<'a> From<&'a ResolvedEvidenceV1> for Source<'a> {
    fn from(value: &'a ResolvedEvidenceV1) -> Self {
        Self {
            schema_version: value.schema_version,
            logical_id: value.logical_id.as_deref(),
            artifact_revision_id: &value.artifact_revision_id,
            source_id: &value.source_id,
            source_version_id: &value.source_version_id,
            source_revision_id: &value.source_revision_id,
            canonical_source_hash: value.canonical_source_hash.digest_hex(),
            body: &value.canonical_source_body,
            evidence_text: &value.evidence_text,
            locator: &value.locator,
            artifact_class: value.projection_origin.artifact_class.as_str(),
        }
    }
}
#[derive(Default)]
struct Admission {
    bodies: usize,
    other_text: usize,
    identity: usize,
}
impl Admission {
    fn add(total: &mut usize, count: usize, cap: usize, field: &str) -> Result<(), EngineError> {
        *total = total.checked_add(count).filter(|n| *n <= cap).ok_or_else(|| invalid(field))?;
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<(), EngineError> {
        Self::add(&mut self.other_text, text.len(), MAX_BODY_BYTES, "text bytes")
    }
    fn identity(&mut self, value: &str) -> Result<(), EngineError> {
        Self::add(&mut self.identity, value.len(), MAX_IDENTITY_BYTES, "identity bytes")
    }
    fn source(&mut self, source: Source<'_>, reference: &str) -> Result<(), EngineError> {
        Self::add(&mut self.bodies, source.body.len(), MAX_BODY_BYTES, "source bytes")?;
        self.text(source.evidence_text)?;
        if source.schema_version != 1 || reference.is_empty() || reference.len() > 2048 {
            return Err(invalid("schema/ref"));
        }
        self.identity(reference)?;
        self.identity(source.artifact_class)?;
        for value in [
            source.artifact_revision_id,
            source.source_id,
            source.source_version_id,
            source.source_revision_id,
            source.canonical_source_hash,
        ] {
            if value.is_empty() {
                return Err(invalid("identity"));
            }
            self.identity(value)?;
        }
        if let Some(id) = source.logical_id {
            self.identity(id)?;
        }
        if !matches!(source.artifact_class, "node" | "edge") {
            return Err(invalid("artifact class"));
        }
        Ok(())
    }
}
fn validate_source(source: Source<'_>) -> Result<(usize, usize), EngineError> {
    let resolved = range(source.locator, source.body)?;
    if &source.body[resolved.0..resolved.1] != source.evidence_text
        || source.canonical_source_hash != digest(source.body)
    {
        return Err(invalid("resolved source consistency"));
    }
    Ok(resolved)
}
struct PackInput<'a> {
    reference: &'a str,
    source: Source<'a>,
    selection: Option<&'a SourceLocator>,
}

/// Render complete selected source spans or omit them, preserving order and duplicate arity.
///
/// The byte budget includes labels and separators. No clipping or normalization occurs.
/// Resolve under the desired authority before calling: this pure function cannot authenticate
/// references or detect later erasure/revocation. Caller-constructed values remain untrusted.
///
/// # Errors
/// `InvalidArgument` for inconsistent source bytes/hash/locator/selection, invalid budget,
/// more than 50 slots, or fixed source/text/identity/map admission limits.
pub fn pack_evidence(
    inputs: &[EvidencePackInput],
    options: &EvidencePackOptions,
) -> Result<EvidencePack, EngineError> {
    if inputs.len() > MAX_SLOTS {
        return Err(invalid("input count"));
    }
    let inputs: Vec<_> = inputs
        .iter()
        .map(|input| PackInput {
            reference: input.evidence_ref.as_str(),
            source: Source::from(&input.resolved),
            selection: input.selection.as_ref(),
        })
        .collect();
    pack(&inputs, options)
}
struct BoundedCount {
    remaining: usize,
}
impl std::io::Write for BoundedCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.remaining = self
            .remaining
            .checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other("source-map byte admission"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn pack(
    inputs: &[PackInput<'_>],
    options: &EvidencePackOptions,
) -> Result<EvidencePack, EngineError> {
    if !(1..=65_536).contains(&options.budget_bytes) || inputs.len() > MAX_SLOTS {
        return Err(invalid("budget/input count"));
    }
    let mut admission = Admission::default();
    for input in inputs {
        admission.source(input.source, input.reference)?;
    }
    let mut selected = Vec::with_capacity(inputs.len());
    for input in inputs {
        let available = validate_source(input.source)?;
        let selected_range = input
            .selection
            .map(|locator| range(locator, input.source.body))
            .transpose()?
            .unwrap_or(available);
        if selected_range.0 < available.0 || selected_range.1 > available.1 {
            return Err(invalid("selection outside resolved locator"));
        }
        selected.push(selected_range);
    }
    let mut text = String::new();
    let mut entries = Vec::with_capacity(inputs.len());
    for (index, (input, (start, end))) in inputs.iter().zip(selected).enumerate() {
        let input_index = index as u32;
        if start == end {
            entries.push(EvidencePackEntry::EmptySpan { input_index });
            continue;
        }
        let label = format!("e{}", index + 1);
        let prefix = format!("[{label}]\n");
        let separator = if text.is_empty() { "" } else { "\n\n" };
        if text.len() + separator.len() + prefix.len() + end - start > options.budget_bytes as usize
        {
            entries.push(EvidencePackEntry::BudgetExceeded { input_index });
            continue;
        }
        text.push_str(separator);
        text.push_str(&prefix);
        let rendered_start_byte = text.len() as u32;
        text.push_str(&input.source.body[start..end]);
        let source = input.source;
        entries.push(EvidencePackEntry::Emitted {
            input_index,
            label,
            evidence_ref: input.reference.into(),
            artifact_revision_id: source.artifact_revision_id.into(),
            source_id: source.source_id.into(),
            source_version_id: source.source_version_id.into(),
            source_revision_id: source.source_revision_id.into(),
            canonical_source_hash: source.canonical_source_hash.into(),
            source_start_byte: start as u64,
            source_end_byte: end as u64,
            rendered_start_byte,
            rendered_end_byte: text.len() as u32,
        });
    }
    serde_json::to_writer(&mut BoundedCount { remaining: MAX_MAP_BYTES }, &entries)
        .map_err(|_| invalid("source map bytes"))?;
    Ok(EvidencePack { bytes_used: text.len() as u32, text, entries })
}

struct Mapping<'a> {
    hit_id: &'a str,
    body: &'a str,
    observation: &'a CeHitObservation,
    sidecar_index: u32,
    sidecar_schema: u32,
    revision: &'a str,
    reference: &'a str,
    source: Source<'a>,
}
fn unmappable(reason: &str) -> CeEvidenceMapping {
    CeEvidenceMapping::Unmappable { reason: reason.into() }
}

/// Map measured winning artifact-body bytes only when they equal resolved evidence bytes.
///
/// Joins result index, public record identity and sidecar/resolved revision; opaque CE
/// `record_version` is not an artifact revision. No authorization or heuristic substring
/// search occurs. A mismatch returns an explicit unmappable outcome without a fallback span.
///
/// # Errors
/// `InvalidArgument` for malformed/oversized source input, nonfinite supplied observations,
/// or an unsupported sidecar schema. Other mapping mismatches return `Unmappable`.
pub fn map_ce_winner_to_evidence(
    hit: &SearchHit,
    observation: &CeHitObservation,
    sidecar: &EvidenceSidecarEntryV1,
    resolved: &ResolvedEvidenceV1,
) -> Result<CeEvidenceMapping, EngineError> {
    if hit.id.value.len() > MAX_IDENTITY_BYTES {
        return Err(invalid("hit identity bytes"));
    }
    map_winner(Mapping {
        hit_id: &hit.id.to_prefixed(),
        body: &hit.body,
        observation,
        sidecar_index: sidecar.result_index,
        sidecar_schema: sidecar.schema_version,
        revision: &sidecar.artifact_revision_id,
        reference: sidecar.evidence_ref.as_str(),
        source: Source::from(resolved),
    })
}
fn map_winner(input: Mapping<'_>) -> Result<CeEvidenceMapping, EngineError> {
    let mut admission = Admission::default();
    admission.source(input.source, input.reference)?;
    admission.text(input.body)?;
    for text in [
        input.hit_id,
        &input.observation.record_id,
        &input.observation.record_version,
        &input.observation.entity_class,
        input.revision,
    ] {
        admission.identity(text)?;
    }
    if let Some(winner) = &input.observation.winner_span {
        admission.identity(&winner.body_sha256)?;
    }
    let (base, _) = validate_source(input.source)?;
    let observation = input.observation;
    if input.sidecar_schema != 1
        || observation.raw_logit.is_some_and(|n| !n.is_finite())
        || observation.ce_score.is_some_and(|n| !n.is_finite())
    {
        return Err(invalid("CE observation/sidecar"));
    }
    if observation.status != CeScoreStatus::Measured
        || observation.raw_logit.is_none()
        || observation.ce_score.is_none()
        || observation.winner_span.is_none()
    {
        return Ok(unmappable("winner_unavailable"));
    }
    if observation.result_index != input.sidecar_index
        || observation.record_id != input.hit_id
        || input.revision != input.source.artifact_revision_id
        || observation.entity_class != input.source.artifact_class
        || input.source.logical_id.is_some_and(|id| input.hit_id != format!("l:{id}"))
    {
        return Ok(unmappable("identity_mismatch"));
    }
    let winner = observation.winner_span.as_ref().expect("checked winner");
    if winner.body_sha256 != digest(input.body) {
        return Ok(unmappable("body_hash_mismatch"));
    }
    let Some(excerpt) = input.body.get(winner.start_byte as usize..winner.end_byte as usize) else {
        return Ok(unmappable("invalid_winner_span"));
    };
    if input.body != input.source.evidence_text {
        return Ok(unmappable("body_mismatch"));
    }
    let start =
        base.checked_add(winner.start_byte as usize).ok_or_else(|| invalid("winner coordinate"))?;
    let end =
        base.checked_add(winner.end_byte as usize).ok_or_else(|| invalid("winner coordinate"))?;
    if input.source.body.get(start..end) != Some(excerpt) {
        return Ok(unmappable("body_mismatch"));
    }
    Ok(CeEvidenceMapping::Mapped { source_start_byte: start as u64, source_end_byte: end as u64 })
}
