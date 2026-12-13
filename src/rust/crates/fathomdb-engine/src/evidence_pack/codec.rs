use super::*;
use serde::{de, Deserialize, Deserializer};
use std::fmt;

fn bounded_string<'de, D: Deserializer<'de>>(
    deserializer: D,
    cap: usize,
) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    if value.len() > cap {
        return Err(de::Error::custom("evidence pack string admission"));
    }
    Ok(value)
}
fn body<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    bounded_string(deserializer, MAX_BODY_BYTES)
}
fn identity<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    bounded_string(deserializer, MAX_IDENTITY_BYTES)
}
fn optional_identity<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    if value.as_ref().is_some_and(|text| text.len() > MAX_IDENTITY_BYTES) {
        return Err(de::Error::custom("evidence pack identity admission"));
    }
    Ok(value)
}
fn coordinate<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let value = String::deserialize(deserializer)?;
    if value.is_empty()
        || value.len() > 20
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return Err(de::Error::custom("canonical decimal u64 required"));
    }
    value.parse().map_err(de::Error::custom)
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Locator {
    WholeBody,
    Utf8Bytes {
        #[serde(deserialize_with = "coordinate")]
        start_inclusive: u64,
        #[serde(deserialize_with = "coordinate")]
        end_exclusive: u64,
    },
}
impl From<Locator> for SourceLocator {
    fn from(value: Locator) -> Self {
        match value {
            Locator::WholeBody => Self::WholeBody,
            Locator::Utf8Bytes { start_inclusive, end_exclusive } => {
                Self::Utf8Bytes { start_inclusive, end_exclusive }
            }
        }
    }
}
fn locator<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceLocator, D::Error> {
    Locator::deserialize(deserializer).map(Into::into)
}
fn selection<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SourceLocator>, D::Error> {
    Option::<Locator>::deserialize(deserializer).map(|value| value.map(Into::into))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resolved {
    schema_version: u32,
    #[serde(default, deserialize_with = "optional_identity")]
    logical_id: Option<String>,
    #[serde(deserialize_with = "identity")]
    artifact_revision_id: String,
    #[serde(deserialize_with = "identity")]
    source_id: String,
    #[serde(deserialize_with = "identity")]
    source_version_id: String,
    #[serde(deserialize_with = "identity")]
    source_revision_id: String,
    #[serde(deserialize_with = "identity")]
    canonical_source_hash: String,
    #[serde(deserialize_with = "body")]
    canonical_source_body: String,
    #[serde(deserialize_with = "body")]
    evidence_text: String,
    #[serde(deserialize_with = "locator")]
    locator: SourceLocator,
    #[serde(deserialize_with = "identity")]
    artifact_class: String,
}
impl Resolved {
    fn source(&self) -> Source<'_> {
        Source {
            schema_version: self.schema_version,
            logical_id: self.logical_id.as_deref(),
            artifact_revision_id: &self.artifact_revision_id,
            source_id: &self.source_id,
            source_version_id: &self.source_version_id,
            source_revision_id: &self.source_revision_id,
            canonical_source_hash: &self.canonical_source_hash,
            body: &self.canonical_source_body,
            evidence_text: &self.evidence_text,
            locator: &self.locator,
            artifact_class: &self.artifact_class,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    #[serde(deserialize_with = "identity")]
    evidence_ref: String,
    resolved: Resolved,
    #[serde(default, deserialize_with = "selection")]
    selection: Option<SourceLocator>,
}
struct Inputs(Vec<Input>);
impl<'de> Deserialize<'de> for Inputs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Slots;
        impl<'de> de::Visitor<'de> for Slots {
            type Value = Inputs;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("at most 50 evidence pack inputs")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut sequence: A) -> Result<Inputs, A::Error> {
                let mut inputs = Vec::new();
                let mut admission = Admission::default();
                for _ in 0..MAX_SLOTS {
                    let Some(input) = sequence.next_element::<Input>()? else {
                        return Ok(Inputs(inputs));
                    };
                    admission
                        .source(input.resolved.source(), &input.evidence_ref)
                        .map_err(|_| de::Error::custom("evidence pack decoded admission"))?;
                    inputs.push(input);
                }
                if sequence.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("at most 50 evidence pack inputs"));
                }
                Ok(Inputs(inputs))
            }
        }
        deserializer.deserialize_seq(Slots)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    inputs: Inputs,
    options: EvidencePackOptions,
}
#[derive(Clone, Copy)]
enum Field {
    Body,
    Text,
    Identity,
    Reference,
    Class,
    Entity,
    Kind,
    Status,
    Coordinate,
    Number,
    Structure,
}

fn field(bytes: &[u8]) -> Result<Field, EngineError> {
    Ok(match bytes {
        b"canonical_source_body" => Field::Body,
        b"body" | b"evidence_text" => Field::Text,
        b"evidence_ref" => Field::Reference,
        b"artifact_class" => Field::Class,
        b"entity_class" => Field::Entity,
        b"logical_id"
        | b"artifact_revision_id"
        | b"source_id"
        | b"source_version_id"
        | b"source_revision_id"
        | b"canonical_source_hash"
        | b"record_id"
        | b"record_version"
        | b"body_sha256" => Field::Identity,
        b"kind" => Field::Kind,
        b"status" => Field::Status,
        b"start_inclusive" | b"end_exclusive" => Field::Coordinate,
        b"schema_version" | b"result_index" | b"start_byte" | b"end_byte" | b"budget_bytes"
        | b"raw_logit" | b"ce_score" => Field::Number,
        b"inputs" | b"options" | b"resolved" | b"selection" | b"locator" | b"hit"
        | b"observation" | b"sidecar" | b"winner_span" => Field::Structure,
        _ => return Err(invalid("unknown JSON field")),
    })
}
fn quote_end(bytes: &[u8], start: usize) -> Result<usize, EngineError> {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Ok(index),
            b'\\' => index += 2,
            _ => index += 1,
        }
    }
    Err(invalid("JSON string"))
}
fn hex4(bytes: &[u8], start: usize, end: usize) -> Result<u32, EngineError> {
    if start + 4 > end {
        return Err(invalid("JSON Unicode escape"));
    }
    let mut value = 0;
    for byte in &bytes[start..start + 4] {
        value = (value << 4)
            | match byte {
                b'0'..=b'9' => (byte - b'0') as u32,
                b'a'..=b'f' => (byte - b'a' + 10) as u32,
                b'A'..=b'F' => (byte - b'A' + 10) as u32,
                _ => return Err(invalid("JSON Unicode escape")),
            };
    }
    Ok(value)
}
fn decoded(
    request: &str,
    start: usize,
    end: usize,
    mut accept: impl FnMut(char) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let bytes = request.as_bytes();
    let mut index = start + 1;
    while index < end {
        let scalar = if bytes[index] == b'\\' {
            if index + 1 >= end {
                return Err(invalid("JSON escape"));
            }
            let tag = bytes[index + 1];
            index += 2;
            match tag {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    let first = hex4(bytes, index, end)?;
                    index += 4;
                    let scalar = if (0xd800..=0xdbff).contains(&first) {
                        if index + 6 > end || bytes[index] != b'\\' || bytes[index + 1] != b'u' {
                            return Err(invalid("JSON surrogate pair"));
                        }
                        let second = hex4(bytes, index + 2, end)?;
                        if !(0xdc00..=0xdfff).contains(&second) {
                            return Err(invalid("JSON surrogate pair"));
                        }
                        index += 6;
                        0x10000 + ((first - 0xd800) << 10) + second - 0xdc00
                    } else {
                        first
                    };
                    char::from_u32(scalar).ok_or_else(|| invalid("JSON Unicode scalar"))?
                }
                _ => return Err(invalid("JSON escape")),
            }
        } else {
            let scalar =
                request[index..end].chars().next().ok_or_else(|| invalid("JSON scalar"))?;
            if scalar < '\u{20}' {
                return Err(invalid("JSON control scalar"));
            }
            index += scalar.len_utf8();
            scalar
        };
        accept(scalar)?;
    }
    Ok(())
}
fn short_string(request: &str, start: usize, end: usize) -> Result<([u8; 32], usize), EngineError> {
    let mut buffer = [0u8; 32];
    let mut used = 0;
    decoded(request, start, end, |scalar| {
        let mut encoded = [0u8; 4];
        let text = scalar.encode_utf8(&mut encoded);
        if used + text.len() > buffer.len() {
            return Err(invalid("JSON field/literal bytes"));
        }
        buffer[used..used + text.len()].copy_from_slice(text.as_bytes());
        used += text.len();
        Ok(())
    })?;
    Ok((buffer, used))
}

// This lexical pass bounds decoded strings before serde allocates owned fields.
// Serde remains the authority for JSON grammar, object shape, duplicates and arity.
fn preflight(request: &str) -> Result<(), EngineError> {
    let bytes = request.as_bytes();
    let mut index = 0;
    let mut pending = None;
    let mut bodies = 0usize;
    let mut text = 0usize;
    let mut identity = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let end = quote_end(bytes, index)?;
        let mut after = end + 1;
        while after < bytes.len() && matches!(bytes[after], b' ' | b'\n' | b'\t' | b'\r') {
            after += 1;
        }
        if bytes.get(after) == Some(&b':') {
            let (key, used) = short_string(request, index, end)?;
            pending = Some(field(&key[..used])?);
        } else {
            let category = pending.take().ok_or_else(|| invalid("unkeyed JSON string"))?;
            match category {
                Field::Body | Field::Text | Field::Identity | Field::Reference => {
                    let mut individual = 0;
                    decoded(request, index, end, |scalar| {
                        individual += scalar.len_utf8();
                        if matches!(category, Field::Reference) && individual > 2048 {
                            return Err(invalid("ref bytes"));
                        }
                        let (total, cap) = match category {
                            Field::Body => (&mut bodies, MAX_BODY_BYTES),
                            Field::Text => (&mut text, MAX_BODY_BYTES),
                            _ => (&mut identity, MAX_IDENTITY_BYTES),
                        };
                        Admission::add(total, scalar.len_utf8(), cap, "decoded JSON bytes")
                    })?;
                }
                Field::Kind | Field::Status | Field::Coordinate | Field::Class | Field::Entity => {
                    let (literal, used) = short_string(request, index, end)?;
                    let value = &literal[..used];
                    let valid = match category {
                        Field::Kind => matches!(value, b"whole_body" | b"utf8_bytes"),
                        Field::Status => matches!(
                            value,
                            b"measured"
                                | b"failed_fallback"
                                | b"model_unavailable"
                                | b"disabled"
                                | b"out_of_pool"
                        ),
                        Field::Class => matches!(value, b"node" | b"edge"),
                        Field::Entity => matches!(value, b"node" | b"edge" | b"ownerless_node_fts"),
                        Field::Coordinate => {
                            !value.is_empty()
                                && value.len() <= 20
                                && value.iter().all(u8::is_ascii_digit)
                                && (value.len() == 1 || value[0] != b'0')
                                && std::str::from_utf8(value)
                                    .ok()
                                    .and_then(|n| n.parse::<u64>().ok())
                                    .is_some()
                        }
                        _ => unreachable!(),
                    };
                    if !valid {
                        return Err(invalid("JSON literal"));
                    }
                    if matches!(category, Field::Class | Field::Entity) {
                        Admission::add(
                            &mut identity,
                            used,
                            MAX_IDENTITY_BYTES,
                            "decoded identity bytes",
                        )?;
                    }
                }
                Field::Number | Field::Structure => return Err(invalid("JSON value type")),
            }
        }
        index = end + 1;
    }
    Ok(())
}

#[cfg(test)]
std::thread_local! { static DECODE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
fn decode<T: de::DeserializeOwned>(request: &str) -> Result<T, EngineError> {
    if request.len() > MAX_TRANSPORT_BYTES {
        return Err(invalid("transport bytes"));
    }
    preflight(request)?;
    #[cfg(test)]
    DECODE_CALLS.with(|count| count.set(count.get() + 1));
    serde_json::from_str(request).map_err(|_| invalid("JSON request"))
}

/// Closed private-language transport for [`pack_evidence`]. Source coordinates are decimal
/// u64 strings. Refuses more than50 slots and bounded raw/decoded bytes before hash work.
///
/// # Errors
/// `InvalidArgument` for malformed JSON, unknown fields, invalid types/ranges or packer refusal.
pub fn pack_evidence_json(request: &str) -> Result<String, EngineError> {
    let request: Request = decode(request)?;
    let inputs: Vec<_> = request
        .inputs
        .0
        .iter()
        .map(|input| PackInput {
            reference: &input.evidence_ref,
            source: input.resolved.source(),
            selection: input.selection.as_ref(),
        })
        .collect();
    serde_json::to_string(&pack(&inputs, &request.options)?).map_err(|_| invalid("JSON output"))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hit {
    #[serde(deserialize_with = "identity")]
    record_id: String,
    #[serde(deserialize_with = "body")]
    body: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sidecar {
    schema_version: u32,
    result_index: u32,
    #[serde(deserialize_with = "identity")]
    artifact_revision_id: String,
    #[serde(deserialize_with = "identity")]
    evidence_ref: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Winner {
    start_byte: u32,
    end_byte: u32,
    #[serde(deserialize_with = "identity")]
    body_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    result_index: u32,
    #[serde(deserialize_with = "identity")]
    record_id: String,
    #[serde(deserialize_with = "identity")]
    record_version: String,
    #[serde(deserialize_with = "identity")]
    entity_class: String,
    raw_logit: Option<f64>,
    ce_score: Option<f64>,
    status: CeScoreStatus,
    winner_span: Option<Winner>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MappingRequest {
    hit: Hit,
    observation: Observation,
    sidecar: Sidecar,
    resolved: Resolved,
}

/// Closed private-language transport for [`map_ce_winner_to_evidence`]. It accepts only the
/// identity/body fields used by this pure structural adapter, not arbitrary provenance authority.
///
/// # Errors
/// `InvalidArgument` for malformed/oversized JSON or structural mapping input.
pub fn map_ce_winner_to_evidence_json(request: &str) -> Result<String, EngineError> {
    let request: MappingRequest = decode(request)?;
    let observation = CeHitObservation {
        result_index: request.observation.result_index,
        record_id: request.observation.record_id,
        record_version: request.observation.record_version,
        entity_class: request.observation.entity_class,
        raw_logit: request.observation.raw_logit,
        ce_score: request.observation.ce_score,
        status: request.observation.status,
        winner_span: request.observation.winner_span.map(|winner| crate::CeWinnerSpan {
            start_byte: winner.start_byte,
            end_byte: winner.end_byte,
            body_sha256: winner.body_sha256,
        }),
    };
    let mapping = map_winner(Mapping {
        hit_id: &request.hit.record_id,
        body: &request.hit.body,
        observation: &observation,
        sidecar_index: request.sidecar.result_index,
        sidecar_schema: request.sidecar.schema_version,
        revision: &request.sidecar.artifact_revision_id,
        reference: &request.sidecar.evidence_ref,
        source: request.resolved.source(),
    })?;
    serde_json::to_string(&mapping).map_err(|_| invalid("JSON output"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reset() {
        DECODE_CALLS.with(|count| count.set(0));
        super::super::HASH_CALLS.with(|count| count.set(0));
    }
    fn no_decode_or_hash(request: &str) {
        reset();
        assert!(pack_evidence_json(request).is_err());
        DECODE_CALLS.with(|count| {
            assert_eq!(count.get(), 0, "preflight must refuse before owned serde decoding")
        });
        super::super::HASH_CALLS
            .with(|count| assert_eq!(count.get(), 0, "preflight must refuse before hashing"));
    }
    #[test]
    fn oversized_decoded_field_refuses_before_decoder_or_hash() {
        let request = format!(
            r#"{{"inputs":[{{"resolved":{{"canonical_source_\u0062ody":"{}"}}}}],"options":{{"budget_bytes":1}}}}"#,
            "\\ud83d\\ude00".repeat(2 * 1024 * 1024 + 1)
        );
        no_decode_or_hash(&request);
    }
    #[test]
    fn aggregate_decoded_bodies_refuse_before_any_input_deserialization() {
        let entry = format!(
            r#"{{"resolved":{{"canonical_source_body":"{}"}}}}"#,
            "x".repeat(3 * 1024 * 1024)
        );
        let request =
            format!(r#"{{"inputs":[{entry},{entry},{entry}],"options":{{"budget_bytes":1}}}}"#);
        no_decode_or_hash(&request);
    }
    #[test]
    fn accepted_empty_pack_enters_the_real_decoder_once() {
        reset();
        assert!(pack_evidence_json(r#"{"inputs":[],"options":{"budget_bytes":1}}"#).is_ok());
        DECODE_CALLS.with(|count| assert_eq!(count.get(), 1));
    }
    #[test]
    fn oversized_coordinate_refuses_before_owned_coordinate_decoding() {
        let request = format!(
            r#"{{"inputs":[{{"selection":{{"kind":"utf8_bytes","start_inclusive":"{}","end_exclusive":"0"}}}}],"options":{{"budget_bytes":1}}}}"#,
            "9".repeat(1024 * 1024)
        );
        no_decode_or_hash(&request);
    }
    #[test]
    fn oversized_identity_refuses_before_owned_field_decoding() {
        let request = format!(
            r#"{{"inputs":[{{"resolved":{{"source_id":"{}"}}}}],"options":{{"budget_bytes":1}}}}"#,
            "x".repeat(MAX_IDENTITY_BYTES + 1)
        );
        no_decode_or_hash(&request);
    }
    #[test]
    fn source_map_counting_writer_never_retains_an_oversized_serialization() {
        let mut writer = super::super::BoundedCount { remaining: 4 };
        assert!(serde_json::to_writer(&mut writer, "é").is_ok());
        assert_eq!(writer.remaining, 0);
        assert!(std::io::Write::write(&mut writer, b"x").is_err());
        assert_eq!(writer.remaining, 0);
        let mut writer = super::super::BoundedCount { remaining: 3 };
        assert!(serde_json::to_writer(&mut writer, "é").is_err());
        assert!(writer.remaining <= 3);
    }
}
