//! Slice 40B grouped request/output/owned-stdio byte ledger and server-private
//! streaming stable material commitment (`40b-binding-byte-ledger.md`,
//! `40b-continuation-lock.md`).
//!
//! Pure accounting and hashing: no I/O, no clock, and no `rmcp` dependency
//! (enforced by `tests/manifest.rs`).

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::mem::size_of;

use fathomdb_sdk::{
    ArmDegradation, CeObservations, CePhase, CeScoreStatus, EvidenceSidecarEntryV1, Explanation,
    FrozenReadContextV1, GraphArmSeedSource, GroupingDiagnostics, IdSpaceKind, PerHitExplain,
    PropertyMap, PropertyValue, QueryTrace, SearchHit, SnippetV1, SoftFallbackBranch,
    StructuralDegradationCodeV1, StructuralDependencyStateV1, StructuralInclusionStateV1,
    StructuralLifecycleStateV1, StructuralProjectionOriginV1, VisibilityStateV1,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::ToolError;
use crate::hints::PageHit;
use crate::output::Degradation;
use crate::shape::CanonicalSearch;

/// Shared 16 MiB grouped request / output / owned-stdio phase envelope.
pub(crate) const GROUPED_ENVELOPE_BYTES: usize = 16 * 1024 * 1024;
/// Tokio 1.54.1 blocking stdout chunk cap (`min(F, 2 MiB)`).
pub(crate) const STDOUT_CHUNK_CAP: usize = 2 * 1024 * 1024;
/// Exact `rmcp =3.9.0` stdio framing bytes for `JsonRpcResponse` + `\n`:
/// `{"jsonrpc":"2.0","id":` (22) + `,"result":` (10) + `}\n` (2) = 34.
pub(crate) const STDIO_FRAME_OVERHEAD: usize = 34;
/// Reserved transient scratch during grouped output shaping/rendering.
pub(crate) const GROUPED_OUTPUT_SCRATCH_BYTES: usize = 64 * 1024;
/// Maximum owned bytes for any single grouped continuation entry (`1 MiB`).
pub(crate) const MAX_GROUPED_ENTRY_BYTES: usize = 1024 * 1024;
/// Maximum aggregate grouped continuation bytes across the entire session (`16 MiB`).
pub(crate) const MAX_GROUPED_SESSION_BYTES: usize = 16 * 1024 * 1024;
/// Fixed SHA-256 streaming scratch charged alongside stored digests.
pub(crate) const DIGEST_SCRATCH_BYTES: usize = 256;

/// `{"resultType":"complete","content":[{"type":"text","text":` (58) + `}],"isError":false}` (19).
const CALL_TOOL_RESULT_TEXT_FIXED: usize = 77;
/// `{"resultType":"complete","content":[{"type":"text","text":` (58)
/// + `}],"structuredContent":` (23) + `,"isError":false}` (17).
const CALL_TOOL_RESULT_STRUCTURED_FIXED: usize = 98;

/// Bounded count-only `std::io::Write` sink (zero heap allocation).
pub(crate) struct CountingWriter {
    count: usize,
    limit: usize,
}

impl CountingWriter {
    #[must_use]
    pub(crate) const fn new(limit: usize) -> Self {
        Self { count: 0, limit }
    }

    #[must_use]
    pub(crate) const fn count(&self) -> usize {
        self.count
    }
}

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let next = self
            .count
            .checked_add(buf.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "byte count overflow"))?;
        if next > self.limit {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "byte limit exceeded"));
        }
        self.count = next;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Streaming writer that JSON-string-escapes every byte written to it (matching
/// `serde_json::ser::CompactFormatter`), without allocating an intermediate `String`.
pub(crate) struct JsonStringEscapingWriter<W: Write> {
    inner: W,
}

impl<W: Write> JsonStringEscapingWriter<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self { inner }
    }

    pub(crate) fn into_inner(self) -> W {
        self.inner
    }
}

impl<W: Write> Write for JsonStringEscapingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut start = 0;
        for (idx, &byte) in buf.iter().enumerate() {
            let escaped: &[u8] = match byte {
                b'"' => b"\\\"",
                b'\\' => b"\\\\",
                0x08 => b"\\b",
                0x0c => b"\\f",
                b'\n' => b"\\n",
                b'\r' => b"\\r",
                b'\t' => b"\\t",
                b if b < 0x20 => {
                    if start < idx {
                        self.inner.write_all(&buf[start..idx])?;
                    }
                    const HEX: &[u8; 16] = b"0123456789abcdef";
                    let seq =
                        [b'\\', b'u', b'0', b'0', HEX[(b >> 4) as usize], HEX[(b & 0x0f) as usize]];
                    self.inner.write_all(&seq)?;
                    start = idx + 1;
                    continue;
                }
                _ => continue,
            };
            if start < idx {
                self.inner.write_all(&buf[start..idx])?;
            }
            self.inner.write_all(escaped)?;
            start = idx + 1;
        }
        if start < buf.len() {
            self.inner.write_all(&buf[start..])?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Exact compact JSON encoded byte length of `value`, stopping early if it exceeds `limit`.
#[must_use]
pub(crate) fn count_json_bytes_bounded<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Option<usize> {
    let mut writer = CountingWriter::new(limit);
    serde_json::to_writer(&mut writer, value).ok()?;
    Some(writer.count())
}

/// Exact byte length of JSON-escaping the compact JSON encoding of `value`
/// (including the outer quotes `"..."`), stopping early if it exceeds `limit`.
#[must_use]
pub(crate) fn count_json_escaped_bytes<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Option<usize> {
    let mut writer = CountingWriter::new(limit);
    writer.write_all(b"\"").ok()?;
    let mut esc = JsonStringEscapingWriter::new(writer);
    serde_json::to_writer(&mut esc, value).ok()?;
    let mut writer = esc.into_inner();
    writer.write_all(b"\"").ok()?;
    Some(writer.count())
}

/// Exact byte length of JSON-escaping a UTF-8 string (including outer quotes),
/// stopping early if it exceeds `limit`.
#[cfg(test)]
#[must_use]
pub(crate) fn count_str_json_escaped_bytes(text: &str, limit: usize) -> Option<usize> {
    let mut writer = CountingWriter::new(limit);
    writer.write_all(b"\"").ok()?;
    let mut esc = JsonStringEscapingWriter::new(writer);
    esc.write_all(text.as_bytes()).ok()?;
    let mut writer = esc.into_inner();
    writer.write_all(b"\"").ok()?;
    Some(writer.count())
}

/// Exact compact-text `CallToolResult` JSON byte length `P`, given the already
/// JSON-escaped length of `content[0].text` (including outer quotes).
#[must_use]
pub(crate) fn call_tool_result_text_bytes(escaped_text_len: usize) -> Option<usize> {
    CALL_TOOL_RESULT_TEXT_FIXED.checked_add(escaped_text_len)
}

/// Exact structured `CallToolResult` JSON byte length `P`, given the escaped
/// length of `content[0].text` (including outer quotes) and the raw compact JSON
/// length of `structuredContent`.
#[must_use]
pub(crate) fn call_tool_result_structured_bytes(
    escaped_json_len: usize,
    structured_json_len: usize,
) -> Option<usize> {
    CALL_TOOL_RESULT_STRUCTURED_FIXED
        .checked_add(escaped_json_len)?
        .checked_add(structured_json_len)
}

/// Complete successful owned-stdio JSON-RPC frame size `F = I + P + 34`.
#[must_use]
pub(crate) fn stdio_frame_bytes(id_json_bytes: usize, payload_json_bytes: usize) -> Option<usize> {
    id_json_bytes.checked_add(payload_json_bytes)?.checked_add(STDIO_FRAME_OVERHEAD)
}

/// Conservative owned-stdio transport construction/growth/copy peak:
/// `3*F + 3*min(F, 2 MiB)`.
#[must_use]
pub(crate) fn stdio_transport_peak(frame_bytes: usize) -> Option<usize> {
    let frame_part = frame_bytes.checked_mul(3)?;
    let stdout_part = frame_bytes.min(STDOUT_CHUNK_CAP).checked_mul(3)?;
    frame_part.checked_add(stdout_part)
}

/// Checked shared 16 MiB grouped phase admission rule:
/// `retained + owned_output + 3*F + 3*min(F, 2 MiB) + scratch <= 16 MiB`.
#[must_use]
pub(crate) fn check_grouped_stdio_phase(
    retained: usize,
    owned_output: usize,
    frame_bytes: usize,
    scratch: usize,
) -> bool {
    let Some(transport) = stdio_transport_peak(frame_bytes) else {
        return false;
    };
    let Some(total) = retained
        .checked_add(owned_output)
        .and_then(|v| v.checked_add(transport))
        .and_then(|v| v.checked_add(scratch))
    else {
        return false;
    };
    total <= GROUPED_ENVELOPE_BYTES
}

/// Checked shared 16 MiB intermediate phase rule: `retained + planned + scratch <= 16 MiB`.
#[must_use]
pub(crate) fn check_grouped_intermediate_phase(
    retained: usize,
    planned: usize,
    scratch: usize,
) -> bool {
    retained
        .checked_add(planned)
        .and_then(|v| v.checked_add(scratch))
        .is_some_and(|total| total <= GROUPED_ENVELOPE_BYTES)
}

// ------------------------------------------------------------ owned byte accounting

#[must_use]
pub(crate) fn opt_string_cap_bytes(s: &Option<String>) -> usize {
    s.as_ref().map_or(0, String::capacity)
}

#[must_use]
pub(crate) fn visibility_owned_bytes(v: &VisibilityStateV1) -> usize {
    size_of::<VisibilityStateV1>()
        .saturating_add(v.database_id.capacity())
        .saturating_add(v.nonce.capacity())
}

#[must_use]
pub(crate) fn grouping_diag_owned_bytes(g: &GroupingDiagnostics) -> usize {
    let mut bytes = size_of::<GroupingDiagnostics>()
        .saturating_add(g.policy_id.capacity())
        .saturating_add(
            g.sources
                .capacity()
                .saturating_mul(size_of::<fathomdb_sdk::GroupingSourceDiagnostics>()),
        )
        .saturating_add(
            g.stages.capacity().saturating_mul(size_of::<fathomdb_sdk::GroupingStageDiagnostics>()),
        );
    for src in &g.sources {
        bytes =
            bytes.saturating_add(src.source.capacity()).saturating_add(src.stop_reason.capacity());
    }
    for stage in &g.stages {
        bytes = bytes.saturating_add(stage.stage.capacity());
    }
    bytes
}

#[must_use]
pub(crate) fn canonical_search_owned_bytes(c: &CanonicalSearch) -> usize {
    let mut bytes = size_of::<CanonicalSearch>()
        .saturating_add(c.query.capacity())
        .saturating_add(opt_string_cap_bytes(&c.kind))
        .saturating_add(opt_string_cap_bytes(&c.source_type))
        .saturating_add(opt_string_cap_bytes(&c.status))
        .saturating_add(c.attributes.capacity().saturating_mul(size_of::<(String, String)>()));
    for (k, v) in &c.attributes {
        bytes = bytes.saturating_add(k.capacity()).saturating_add(v.capacity());
    }
    if let Some(collapse) = &c.collapse {
        bytes = bytes.saturating_add(collapse.collapse_by.capacity());
    }
    if let Some(qv) = &c.query_vector {
        bytes = bytes
            .saturating_add(qv.profile.capacity())
            .saturating_add(qv.embedder_name.capacity())
            .saturating_add(qv.embedder_revision.capacity())
            .saturating_add(qv.representation.capacity())
            .saturating_add(qv.vector_sha256.capacity())
            .saturating_add(qv.value_bits.capacity().saturating_mul(size_of::<u32>()));
    }
    bytes = bytes.saturating_add(
        c.property_predicates
            .capacity()
            .saturating_mul(size_of::<crate::predicates::CanonicalPropertyPredicate>()),
    );
    for pred in &c.property_predicates {
        bytes = bytes.saturating_add(crate::predicates::property_predicate_owned_bytes(pred));
    }
    bytes
}

fn property_map_owned_bytes(props: &PropertyMap) -> usize {
    // BTreeMap node overhead is bounded conservatively by 64 B per entry plus key/value heap.
    let mut bytes = props.len().saturating_mul(size_of::<(String, PropertyValue)>() + 64);
    for (k, v) in props {
        bytes = bytes.saturating_add(k.capacity());
        if let PropertyValue::String(s) = v {
            bytes = bytes.saturating_add(s.capacity());
        }
    }
    bytes
}

const BTREE_JSON_NODE_BYTES: usize = 736;
const BTREE_MIN_ENTRIES_PER_NODE: usize = 5;

fn json_value_owned_bytes(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => 0,
        serde_json::Value::String(s) => s.capacity(),
        serde_json::Value::Array(items) => {
            let mut bytes = items.capacity().saturating_mul(size_of::<serde_json::Value>());
            for item in items {
                bytes = bytes.saturating_add(json_value_owned_bytes(item));
            }
            bytes
        }
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                return 0;
            }
            let mut bytes = map
                .len()
                .div_ceil(BTREE_MIN_ENTRIES_PER_NODE)
                .saturating_mul(BTREE_JSON_NODE_BYTES);
            for (k, v) in map {
                bytes =
                    bytes.saturating_add(k.capacity()).saturating_add(json_value_owned_bytes(v));
            }
            bytes
        }
    }
}

/// Conservative owned-byte count for a bounded MCP JSON `properties` map,
/// accounting for stdlib `BTreeMap` `LeafNode`/`InternalNode` allocations
/// (`ceil(len / 5) * 736 B`) plus key and nested value heap capacities.
#[must_use]
pub(crate) fn json_properties_owned_bytes(props: &BTreeMap<String, serde_json::Value>) -> usize {
    if props.is_empty() {
        return 0;
    }
    let mut bytes =
        props.len().div_ceil(BTREE_MIN_ENTRIES_PER_NODE).saturating_mul(BTREE_JSON_NODE_BYTES);
    for (k, v) in props {
        bytes = bytes.saturating_add(k.capacity()).saturating_add(json_value_owned_bytes(v));
    }
    bytes
}

fn search_hit_owned_bytes(hit: &SearchHit) -> usize {
    let mut bytes = hit
        .id
        .value
        .capacity()
        .saturating_add(hit.kind.capacity())
        .saturating_add(hit.body.capacity())
        .saturating_add(opt_string_cap_bytes(&hit.source_id));
    if let Some(props) = &hit.properties {
        bytes = bytes.saturating_add(property_map_owned_bytes(props));
    }
    bytes
}

fn snippet_owned_bytes(snippet: &SnippetV1) -> usize {
    snippet
        .text
        .capacity()
        .saturating_add(snippet.windows.capacity().saturating_mul(size_of::<(u32, u32)>()))
        .saturating_add(snippet.spans.capacity().saturating_mul(size_of::<(u32, u32)>()))
        .saturating_add(snippet.highlights.capacity().saturating_mul(size_of::<(u32, u32)>()))
}

fn explanation_owned_bytes(expl: &Explanation) -> usize {
    let mut bytes = size_of::<Explanation>()
        .saturating_add(expl.correlation_id.capacity())
        .saturating_add(expl.trace.embedder_id.capacity())
        .saturating_add(expl.trace.stop_words_sha256.capacity())
        .saturating_add(expl.per_hit.capacity().saturating_mul(size_of::<PerHitExplain>()));
    for ph in &expl.per_hit {
        bytes = bytes.saturating_add(
            ph.structural
                .degradation_codes
                .capacity()
                .saturating_mul(size_of::<StructuralDegradationCodeV1>()),
        );
    }
    bytes
}

fn ce_observations_owned_bytes(obs: &CeObservations) -> usize {
    let mut bytes = size_of::<CeObservations>()
        .saturating_add(obs.policy_id.capacity())
        .saturating_add(
            obs.pools.capacity().saturating_mul(size_of::<fathomdb_sdk::CePoolSummary>()),
        )
        .saturating_add(
            obs.per_hit.capacity().saturating_mul(size_of::<fathomdb_sdk::CeHitObservation>()),
        );
    for hit in &obs.per_hit {
        bytes = bytes
            .saturating_add(hit.record_id.capacity())
            .saturating_add(hit.record_version.capacity())
            .saturating_add(hit.entity_class.capacity());
        if let Some(span) = &hit.winner_span {
            bytes = bytes.saturating_add(span.body_sha256.capacity());
        }
    }
    bytes
}

/// Measure all owned bytes of a live search run and optional evidence sidecar.
#[must_use]
pub(crate) fn search_run_owned_bytes(
    hits: &[SearchHit],
    snippets: &[SnippetV1],
    explanation: Option<&Explanation>,
    degradations: &[ArmDegradation],
    grouping: Option<&GroupingDiagnostics>,
    ce_observations: Option<&CeObservations>,
    evidence: Option<&[EvidenceSidecarEntryV1]>,
) -> usize {
    let mut bytes = hits
        .len()
        .saturating_mul(size_of::<SearchHit>())
        .saturating_add(snippets.len().saturating_mul(size_of::<SnippetV1>()))
        .saturating_add(degradations.len().saturating_mul(size_of::<ArmDegradation>()));
    for hit in hits {
        bytes = bytes.saturating_add(search_hit_owned_bytes(hit));
    }
    for snippet in snippets {
        bytes = bytes.saturating_add(snippet_owned_bytes(snippet));
    }
    if let Some(expl) = explanation {
        bytes = bytes.saturating_add(explanation_owned_bytes(expl));
    }
    if let Some(g) = grouping {
        bytes = bytes.saturating_add(grouping_diag_owned_bytes(g));
    }
    if let Some(obs) = ce_observations {
        bytes = bytes.saturating_add(ce_observations_owned_bytes(obs));
    }
    if let Some(entries) = evidence {
        bytes =
            bytes.saturating_add(entries.len().saturating_mul(size_of::<EvidenceSidecarEntryV1>()));
        for entry in entries {
            bytes = bytes
                .saturating_add(entry.artifact_revision_id.capacity())
                .saturating_add(entry.evidence_ref.as_str().len());
        }
    }
    bytes
}

/// Measure exact planned heap + struct bytes for cloning `original_evidence_refs`
/// (`Vec<String>`) from `&[EvidenceSidecarEntryV1]` BEFORE allocating it.
#[must_use]
pub(crate) fn planned_original_evidence_refs_bytes(
    entries: &[EvidenceSidecarEntryV1],
) -> Option<usize> {
    let mut bytes = entries.len().checked_mul(size_of::<String>())?;
    for entry in entries {
        bytes = bytes.checked_add(entry.evidence_ref.as_str().len())?;
    }
    Some(bytes)
}

/// Compute exact planned bytes for constructing the `Vec<PageHit>` slice
/// `offset..page_end` from `run.hits`, `run.snippets`, `run.explanation`, and
/// optional evidence entries / replayed original refs BEFORE allocating `page`.
///
/// Accounts for `size_of::<PageHit>()`, `Hit.reference` (`to_prefixed`),
/// `Hit.snippet_anchor`, `Hit.arm`, `PerHitOut.reference` & `PerHitOut.arm`
/// (when `explanation.is_some()`), and cloned/copied `evidence_ref` strings.
/// Moved fields (`kind`, `source_id`, `snippet.text`, `snippet.highlights`,
/// `artifact_revision_id`) are already charged in `retained_run_bytes`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub(crate) fn planned_grouped_page_bytes(
    hits: &[SearchHit],
    snippets: &[SnippetV1],
    explanation: Option<&Explanation>,
    fresh_evidence: Option<&[EvidenceSidecarEntryV1]>,
    replay_original_refs: Option<&[String]>,
    offset: usize,
    page_end: usize,
    include_properties: bool,
) -> Option<usize> {
    let count = page_end.saturating_sub(offset);
    let mut bytes = count.checked_mul(size_of::<PageHit>())?;
    let max_props_per_hit = crate::shape::MAX_MCP_PROPERTIES_KEYS
        .saturating_mul(size_of::<(String, serde_json::Value)>() + 64)
        .saturating_add(crate::shape::MAX_MCP_PROPERTIES_BYTES);
    for idx in offset..page_end {
        let hit = hits.get(idx)?;
        let snippet = snippets.get(idx)?;
        // `IdSpace::to_prefixed()` produces `<tag>:<value>` (2 ASCII prefix bytes + value).
        let ref_len = hit.id.value.len().checked_add(2)?;
        bytes = bytes
            .checked_add(ref_len)?
            .checked_add(snippet.anchor.as_str().len())?
            .checked_add(branch_wire_len(hit.branch))?;
        if include_properties && hit.properties.as_ref().is_some_and(|p| !p.is_empty()) {
            bytes = bytes.checked_add(max_props_per_hit)?;
        }
        if let Some(ex) = explanation.and_then(|e| e.per_hit.get(idx)) {
            bytes = bytes.checked_add(ref_len)?.checked_add(branch_wire_len(ex.arm))?;
        }
        if fresh_evidence.is_some() {
            let ev_ref_len = match replay_original_refs {
                Some(orig) => orig.get(idx)?.len(),
                None => fresh_evidence?.get(idx)?.evidence_ref.as_str().len(),
            };
            bytes = bytes.checked_add(ev_ref_len)?;
        }
    }
    Some(bytes)
}

const fn branch_wire_len(branch: SoftFallbackBranch) -> usize {
    match branch {
        SoftFallbackBranch::Vector => "vector".len(),
        SoftFallbackBranch::Text => "text".len(),
        SoftFallbackBranch::TextEdge => "text_edge".len(),
        SoftFallbackBranch::GraphArm => "graph_arm".len(),
    }
}

/// Conservative upper bound on the heap bytes of a `serde_json::Value` DOM
/// serialized from a JSON byte payload of `json_bytes` with `node_count` leaf/container
/// values: each `serde_json::Value` is 32 B plus BTreeMap/Vec slot overhead (~64 B)
/// plus all string bytes (bounded by `json_bytes`).
#[must_use]
pub(crate) fn serde_value_dom_upper_bound(
    json_bytes: usize,
    estimated_nodes: usize,
) -> Option<usize> {
    let per_node = size_of::<serde_json::Value>().checked_add(64)?;
    let nodes_bytes = estimated_nodes.checked_mul(per_node)?;
    json_bytes.checked_add(nodes_bytes)
}

// ------------------------------------------------ visibility & stable material

/// Exact comparison over all 6 fields of `VisibilityStateV1`.
#[must_use]
pub(crate) fn visibility_exact_eq(left: &VisibilityStateV1, right: &VisibilityStateV1) -> bool {
    left.schema_version == right.schema_version
        && left.database_id == right.database_id
        && left.generation == right.generation
        && left.nonce == right.nonce
        && left.canonical_write_boundary == right.canonical_write_boundary
        && left.projection_cursor == right.projection_cursor
}

/// SHA-256 commitment to a `FrozenReadContextV1` token and effective validity instant.
#[must_use]
pub(crate) fn compute_frozen_token_digest(context: &FrozenReadContextV1) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"fathomdb.mcp.grouped.frozen-authority.v1\0");
    h.update(context.effective_valid_at.to_le_bytes());
    h.update((context.token.len() as u64).to_le_bytes());
    h.update(context.token.as_bytes());
    h.finalize().into()
}

/// SHA-256 commitment binding original immutable engine-minted evidence refs and positions
/// to `(store, scope_key, epoch, frozen_handle)`.
#[must_use]
pub(crate) fn compute_evidence_authority_digest(
    store: &str,
    scope_key: &str,
    epoch: u64,
    frozen_handle: &str,
    refs: &[String],
) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"fathomdb.mcp.grouped.evidence-ref-authority.v1\0");
    update_str(&mut h, store);
    update_str(&mut h, scope_key);
    h.update(epoch.to_le_bytes());
    update_str(&mut h, frozen_handle);
    h.update((refs.len() as u64).to_le_bytes());
    for (idx, token) in refs.iter().enumerate() {
        h.update((idx as u64).to_le_bytes());
        update_str(&mut h, token);
    }
    h.finalize().into()
}

fn update_str(h: &mut Sha256, s: &str) {
    h.update((s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

fn update_opt_str(h: &mut Sha256, s: Option<&str>) {
    match s {
        None => h.update([0]),
        Some(val) => {
            h.update([1]);
            update_str(h, val);
        }
    }
}

fn update_opt_u32(h: &mut Sha256, v: Option<u32>) {
    match v {
        None => h.update([0]),
        Some(n) => {
            h.update([1]);
            h.update(n.to_le_bytes());
        }
    }
}

fn update_opt_u64(h: &mut Sha256, v: Option<u64>) {
    match v {
        None => h.update([0]),
        Some(n) => {
            h.update([1]);
            h.update(n.to_le_bytes());
        }
    }
}

fn update_opt_bool(h: &mut Sha256, v: Option<bool>) {
    match v {
        None => h.update([0]),
        Some(b) => h.update([1, u8::from(b)]),
    }
}

fn update_opt_f64_bits(h: &mut Sha256, v: Option<f64>) {
    match v {
        None => h.update([0]),
        Some(f) => {
            h.update([1]);
            h.update(f.to_bits().to_le_bytes());
        }
    }
}

fn branch_tag(branch: SoftFallbackBranch) -> u8 {
    match branch {
        SoftFallbackBranch::Vector => 0,
        SoftFallbackBranch::Text => 1,
        SoftFallbackBranch::TextEdge => 2,
        SoftFallbackBranch::GraphArm => 3,
    }
}

fn id_space_tag(space: IdSpaceKind) -> u8 {
    match space {
        IdSpaceKind::Logical => 0,
        IdSpaceKind::Content => 1,
        IdSpaceKind::Passage => 2,
    }
}

fn update_pairs(h: &mut Sha256, pairs: &[(u32, u32)]) {
    h.update((pairs.len() as u64).to_le_bytes());
    for &(a, b) in pairs {
        h.update(a.to_le_bytes());
        h.update(b.to_le_bytes());
    }
}

// Intentionally excludes run-varying `trace.timings_ms` so grouped continuation
// replay never drifts on wall-clock variance (`MR-043`, Slice 64).
fn update_trace(h: &mut Sha256, trace: &QueryTrace) {
    h.update(trace.query_chars.to_le_bytes());
    h.update(trace.k.to_le_bytes());
    h.update(trace.rerank_depth.to_le_bytes());
    h.update(trace.pool_n.to_le_bytes());
    h.update(trace.alpha.to_bits().to_le_bytes());
    h.update([u8::from(trace.use_graph_arm), u8::from(trace.recency)]);
    update_str(h, &trace.embedder_id);
    h.update([u8::from(trace.ce_active)]);
    h.update(trace.vector_hits.to_le_bytes());
    h.update(trace.text_hits.to_le_bytes());
    h.update(trace.graph_hits.to_le_bytes());
    h.update(trace.dropped_edge_hits.to_le_bytes());
    update_str(h, &trace.stop_words_sha256);
}

fn update_per_hit_explain(h: &mut Sha256, ph: &PerHitExplain) {
    h.update(ph.id.to_le_bytes());
    h.update([branch_tag(ph.arm)]);
    update_opt_u32(h, ph.vector_rank);
    update_opt_u32(h, ph.text_rank);
    update_opt_u32(h, ph.graph_rank);
    h.update(ph.fused_score.to_bits().to_le_bytes());
    update_opt_f64_bits(h, ph.ce_score);
    h.update(ph.blended.to_bits().to_le_bytes());
    update_opt_f64_bits(h, ph.importance);
    update_opt_f64_bits(h, ph.confidence);
    match ph.graph_seed_source {
        None => h.update([0]),
        Some(GraphArmSeedSource::FusedTopK) => h.update([1, 0]),
        Some(GraphArmSeedSource::EdgeFts) => h.update([1, 1]),
        Some(GraphArmSeedSource::EntityFts) => h.update([1, 2]),
    }
    update_opt_u32(h, ph.graph_hop_depth);
    update_opt_f64_bits(h, ph.vector_cosine);
    let s = &ph.structural;
    h.update(s.schema_version.to_le_bytes());
    h.update([match s.inclusion_state {
        StructuralInclusionStateV1::Included => 0,
        StructuralInclusionStateV1::Degraded => 1,
    }]);
    h.update([match s.projection_origin {
        StructuralProjectionOriginV1::SynchronousBodyFts => 0,
        StructuralProjectionOriginV1::CurrentDenseGeneration => 1,
        StructuralProjectionOriginV1::GraphTraversal => 2,
    }]);
    h.update([match s.dependency_state {
        StructuralDependencyStateV1::NotApplicable => 0,
        StructuralDependencyStateV1::NotRegistered => 1,
        StructuralDependencyStateV1::Registered => 2,
    }]);
    h.update([match s.lifecycle_state {
        StructuralLifecycleStateV1::NodePending => 0,
        StructuralLifecycleStateV1::NodeActive => 1,
        StructuralLifecycleStateV1::NodeDeleted => 2,
        StructuralLifecycleStateV1::EdgeValid => 3,
    }]);
    h.update((s.degradation_codes.len() as u64).to_le_bytes());
    for code in &s.degradation_codes {
        h.update([match code {
            StructuralDegradationCodeV1::SoftFallbackText => 0,
            StructuralDegradationCodeV1::SoftFallbackTextEdge => 1,
            StructuralDegradationCodeV1::ProjectionLegacyUnverified => 2,
            StructuralDegradationCodeV1::ProjectionBlocked => 3,
            StructuralDegradationCodeV1::ProjectionDeferred => 4,
            StructuralDegradationCodeV1::GraphBoundReached => 5,
        }]);
    }
}

fn update_ce_observations(h: &mut Sha256, obs: &CeObservations) {
    h.update(obs.schema_version.to_le_bytes());
    update_str(h, &obs.policy_id);
    h.update([u8::from(obs.rerank_enabled)]);
    h.update(obs.unique_pairs_attempted.to_le_bytes());
    h.update(obs.scorer_batch_calls.to_le_bytes());
    h.update(obs.scorer_pair_calls.to_le_bytes());
    h.update(obs.reserved_pairs.to_le_bytes());
    h.update([u8::from(obs.complete)]);
    h.update((obs.pools.len() as u64).to_le_bytes());
    for pool in &obs.pools {
        h.update([match pool.phase {
            CePhase::GraphSeed => 0,
            CePhase::Final => 1,
        }]);
        h.update(pool.population.to_le_bytes());
        h.update(pool.attempted.to_le_bytes());
        h.update(pool.measured.to_le_bytes());
        h.update(pool.failed.to_le_bytes());
        h.update(pool.unscored.to_le_bytes());
        h.update(pool.cache_hits.to_le_bytes());
        update_opt_f64_bits(h, pool.raw_min);
        update_opt_f64_bits(h, pool.raw_max);
        update_opt_f64_bits(h, pool.raw_mean);
        h.update([u8::from(pool.complete)]);
    }
    h.update((obs.per_hit.len() as u64).to_le_bytes());
    for hit in &obs.per_hit {
        h.update(hit.result_index.to_le_bytes());
        update_str(h, &hit.record_id);
        update_str(h, &hit.record_version);
        update_str(h, &hit.entity_class);
        update_opt_f64_bits(h, hit.raw_logit);
        update_opt_f64_bits(h, hit.ce_score);
        h.update([match hit.status {
            CeScoreStatus::Measured => 0,
            CeScoreStatus::FailedFallback => 1,
            CeScoreStatus::ModelUnavailable => 2,
            CeScoreStatus::Disabled => 3,
            CeScoreStatus::OutOfPool => 4,
        }]);
        match &hit.winner_span {
            None => h.update([0]),
            Some(span) => {
                h.update([1]);
                h.update(span.start_byte.to_le_bytes());
                h.update(span.end_byte.to_le_bytes());
                update_str(h, &span.body_sha256);
            }
        }
    }
}

/// Server-private streaming commitment to all stable material of a grouped
/// fixed-100 run (`40b-continuation-lock.md` §2).
///
/// Pre-validates sidecar arity and positional `result_index` invariants before
/// hashing. Excludes ONLY ephemeral correlation IDs, wall timings, page
/// presentation, and randomized evidence token nonces.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_stable_material(
    hits: &[SearchHit],
    snippets: &[SnippetV1],
    grouping: &GroupingDiagnostics,
    projection_cursor: u64,
    soft_fallback: Option<SoftFallbackBranch>,
    engine_degradations: &[ArmDegradation],
    canonical_degradations: &[Degradation],
    explanation: Option<&Explanation>,
    ce_observations: Option<&CeObservations>,
    evidence: Option<&[EvidenceSidecarEntryV1]>,
) -> Result<[u8; 32], ToolError> {
    // 1. Validate sidecar arity and positional indices BEFORE hashing.
    if snippets.len() != hits.len() {
        return Err(ToolError::internal());
    }
    if let Some(expl) = explanation {
        if expl.per_hit.len() != hits.len() {
            return Err(ToolError::internal());
        }
    }
    if let Some(obs) = ce_observations {
        if obs.per_hit.len() != hits.len() {
            return Err(ToolError::internal());
        }
        for (idx, item) in obs.per_hit.iter().enumerate() {
            if item.result_index as usize != idx {
                return Err(ToolError::internal());
            }
        }
    }
    if let Some(entries) = evidence {
        if entries.len() != hits.len() {
            return Err(ToolError::internal());
        }
        for (idx, entry) in entries.iter().enumerate() {
            if entry.result_index as usize != idx {
                return Err(ToolError::internal());
            }
        }
    }

    let mut h = Sha256::new();
    h.update(b"fathomdb.mcp.grouped.stable-material.v1\0");

    // 2. Grouping public fields.
    h.update(grouping.schema_version.to_le_bytes());
    update_str(&mut h, &grouping.policy_id);
    h.update(grouping.max_per_group.to_le_bytes());
    h.update((grouping.sources.len() as u64).to_le_bytes());
    for src in &grouping.sources {
        update_str(&mut h, &src.source);
        update_opt_u64(&mut h, src.eligible_observations);
        h.update(src.retained_candidates.to_le_bytes());
        h.update(src.resident_groups.to_le_bytes());
        h.update([u8::from(src.domain_complete)]);
        update_str(&mut h, &src.stop_reason);
    }
    h.update((grouping.stages.len() as u64).to_le_bytes());
    for stage in &grouping.stages {
        update_str(&mut h, &stage.stage);
        update_opt_u64(&mut h, stage.considered);
        h.update(stage.retained.to_le_bytes());
        h.update(stage.resident_groups.to_le_bytes());
        update_opt_u64(&mut h, stage.pruned);
    }
    h.update(grouping.returned_rows.to_le_bytes());
    h.update(grouping.returned_groups.to_le_bytes());
    update_opt_bool(&mut h, grouping.selection_pruned);
    h.update([u8::from(grouping.source_domains_complete)]);

    // 3. Projection cursor, soft_fallback, and degradations.
    h.update(projection_cursor.to_le_bytes());
    match soft_fallback {
        None => h.update([0]),
        Some(branch) => h.update([1, branch_tag(branch)]),
    }
    h.update((engine_degradations.len() as u64).to_le_bytes());
    for entry in engine_degradations {
        h.update([branch_tag(entry.arm)]);
        update_str(&mut h, entry.reason.as_str());
    }
    h.update((canonical_degradations.len() as u64).to_le_bytes());
    for entry in canonical_degradations {
        update_str(&mut h, &entry.arm);
        update_str(&mut h, &entry.reason);
    }

    // 4. Hits and 1:1 snippets.
    h.update((hits.len() as u64).to_le_bytes());
    for (idx, (hit, snippet)) in hits.iter().zip(snippets.iter()).enumerate() {
        h.update((idx as u64).to_le_bytes());
        h.update([id_space_tag(hit.id.space)]);
        update_str(&mut h, &hit.id.value);
        h.update(hit.write_cursor.to_le_bytes());
        update_str(&mut h, &hit.kind);
        // Full body length + exact body bytes (streamed directly, zero copy).
        update_str(&mut h, &hit.body);
        h.update(hit.score.to_bits().to_le_bytes());
        h.update([branch_tag(hit.branch)]);
        update_opt_str(&mut h, hit.source_id.as_deref());
        update_opt_f64_bits(&mut h, hit.ce_score);
        // Deterministically ordered typed properties (BTreeMap iteration).
        match &hit.properties {
            None => h.update([0]),
            Some(props) => {
                h.update([1]);
                h.update((props.len() as u64).to_le_bytes());
                for (k, v) in props {
                    update_str(&mut h, k);
                    match v {
                        PropertyValue::String(s) => {
                            h.update([0]);
                            update_str(&mut h, s);
                        }
                        PropertyValue::Int(n) => {
                            h.update([1]);
                            h.update(n.to_le_bytes());
                        }
                        PropertyValue::Float(f) => {
                            h.update([2]);
                            h.update(f.to_bits().to_le_bytes());
                        }
                        PropertyValue::Bool(b) => {
                            h.update([3, u8::from(*b)]);
                        }
                    }
                }
            }
        }
        // Snippet sidecar.
        update_opt_u32(&mut h, snippet.scored_bytes);
        update_str(&mut h, &snippet.text);
        update_str(&mut h, snippet.anchor.as_str());
        h.update([u8::from(snippet.cut)]);
        update_pairs(&mut h, &snippet.windows);
        update_pairs(&mut h, &snippet.spans);
        update_pairs(&mut h, &snippet.highlights);
    }

    // 5. Explanation sidecar (excluding ephemeral `correlation_id`).
    match explanation {
        None => h.update([0]),
        Some(expl) => {
            h.update([1]);
            update_trace(&mut h, &expl.trace);
            h.update((expl.per_hit.len() as u64).to_le_bytes());
            for ph in &expl.per_hit {
                update_per_hit_explain(&mut h, ph);
            }
        }
    }

    // 6. CE observations sidecar (if present).
    match ce_observations {
        None => h.update([0]),
        Some(obs) => {
            h.update([1]);
            update_ce_observations(&mut h, obs);
        }
    }

    // 7. Evidence sidecar stable fields (excluding randomized `evidence_ref` nonce).
    match evidence {
        None => h.update([0]),
        Some(entries) => {
            h.update([1]);
            h.update((entries.len() as u64).to_le_bytes());
            for entry in entries {
                h.update(entry.schema_version.to_le_bytes());
                h.update(entry.result_index.to_le_bytes());
                update_str(&mut h, &entry.artifact_revision_id);
            }
        }
    }

    Ok(h.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fathomdb_sdk::{
        Engine, EvidenceRefV1, InitialState, OpenOptions, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, SearchOptions, SnippetOptions, SourceId,
    };

    #[test]
    fn json_string_escaping_writer_matches_serde_json_byte_for_byte() {
        let mut corpus = String::new();
        for b in 0u8..=0x7f {
            corpus.push(b as char);
        }
        corpus.push_str("é😀\u{0001}\"\\\r\n\t\u{0008}\u{000c}");
        let expected = serde_json::to_string(&corpus).unwrap();
        let counted = count_str_json_escaped_bytes(&corpus, usize::MAX).unwrap();
        assert_eq!(counted, expected.len());

        let mut actual = Vec::new();
        actual.push(b'"');
        let mut esc = JsonStringEscapingWriter::new(&mut actual);
        esc.write_all(corpus.as_bytes()).unwrap();
        actual.push(b'"');
        assert_eq!(String::from_utf8(actual).unwrap(), expected);

        let obj = serde_json::json!({"k": corpus, "n": [1, -1, 0, true, null]});
        let inner = serde_json::to_string(&obj).unwrap();
        let expected_nested = serde_json::to_string(&inner).unwrap();
        assert_eq!(count_json_escaped_bytes(&obj, usize::MAX).unwrap(), expected_nested.len());
    }

    #[test]
    fn grouped_phase_ledger_enforces_exact_cap_cap_plus_one_and_checked_overflow() {
        // Choose F = 1 MiB <= 2 MiB => transport_peak = 3F + 3F = 6F = 6 MiB.
        let f = 1024 * 1024;
        let peak = stdio_transport_peak(f).unwrap();
        assert_eq!(peak, 6 * 1024 * 1024);
        let remaining = GROUPED_ENVELOPE_BYTES - peak;
        assert!(check_grouped_stdio_phase(remaining, 0, f, 0), "exact cap must pass");
        assert!(!check_grouped_stdio_phase(remaining + 1, 0, f, 0), "cap+1 must refuse");

        // Choose F = 3 MiB > 2 MiB => transport_peak = 9 MiB + 6 MiB = 15 MiB.
        let f_big = 3 * 1024 * 1024;
        let peak_big = stdio_transport_peak(f_big).unwrap();
        assert_eq!(peak_big, 15 * 1024 * 1024);
        let rem_big = GROUPED_ENVELOPE_BYTES - peak_big;
        assert!(check_grouped_stdio_phase(0, rem_big, f_big, 0), "exact cap >2MiB passes");
        assert!(!check_grouped_stdio_phase(0, rem_big + 1, f_big, 0), "cap+1 >2MiB refuses");

        // Checked arithmetic overflow refuses safely without panic.
        assert!(stdio_frame_bytes(usize::MAX, 1).is_none());
        assert!(stdio_transport_peak(usize::MAX).is_none());
        assert!(!check_grouped_stdio_phase(usize::MAX, 1, 100, 0));
    }

    #[test]
    fn stable_material_catches_every_material_mutation_and_ignores_ephemeral_fields() {
        let dir = tempfile::TempDir::new().unwrap();
        let engine = Engine::open(dir.path().join("mat.sqlite"), OpenOptions::default()).unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "doc_id".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: [ProjectionRole::Filterable].into(),
                    fts: None,
                    vector: None,
                    source: None,
                }],
                &[],
            )
            .unwrap();
        let mut props = PropertyMap::new();
        props.insert("doc_id".into(), PropertyValue::String("d1".into()));
        props.insert("n".into(), PropertyValue::Int(42));
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "alpha river crossing body".into(),
                source_id: SourceId::new("src:1").unwrap(),
                logical_id: Some("n:1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            }])
            .unwrap();
        let mut opts = SearchOptions::default();
        opts.collapse = Some(fathomdb_sdk::CollapseOptions::new("doc_id").unwrap());
        opts.explain = true;
        let mut snip = SnippetOptions::default();
        snip.highlights = true;
        opts.snippet = Some(snip);
        let res = engine.search("river", opts).unwrap();
        engine.close().unwrap();

        let grouping = res.grouping.clone().unwrap();
        let hits = res.results;
        let snippets = res.snippets.unwrap();
        let expl = res.explanation.unwrap();
        let evidence = vec![EvidenceSidecarEntryV1 {
            schema_version: 1,
            result_index: 0,
            artifact_revision_id: "rev-1".into(),
            evidence_ref: EvidenceRefV1::new("e1-token-aaa").unwrap(),
        }];
        let base = compute_stable_material(
            &hits,
            &snippets,
            &grouping,
            res.projection_cursor,
            None,
            &res.degradations,
            &[],
            Some(&expl),
            None,
            Some(&evidence),
        )
        .unwrap();

        // Ephemeral correlation_id and randomized evidence_ref MUST NOT change the commitment.
        let mut expl_corr = expl.clone();
        expl_corr.correlation_id = "q-different-ephemeral-id".into();
        let mut ev_remint = evidence.clone();
        ev_remint[0].evidence_ref = EvidenceRefV1::new("e1-token-zzz-different-nonce").unwrap();
        let same = compute_stable_material(
            &hits,
            &snippets,
            &grouping,
            res.projection_cursor,
            None,
            &res.degradations,
            &[],
            Some(&expl_corr),
            None,
            Some(&ev_remint),
        )
        .unwrap();
        assert_eq!(base, same, "correlation_id and randomized evidence_ref nonce must be excluded");

        // Body mutation.
        let mut h_body = hits.clone();
        h_body[0].body.push('!');
        assert_ne!(
            base,
            compute_stable_material(
                &h_body,
                &snippets,
                &grouping,
                res.projection_cursor,
                None,
                &res.degradations,
                &[],
                Some(&expl),
                None,
                Some(&evidence),
            )
            .unwrap()
        );

        // Exact score f64 1-ULP mutation.
        let mut h_score = hits.clone();
        h_score[0].score = f64::from_bits(h_score[0].score.to_bits() + 1);
        assert_ne!(
            base,
            compute_stable_material(
                &h_score,
                &snippets,
                &grouping,
                res.projection_cursor,
                None,
                &res.degradations,
                &[],
                Some(&expl),
                None,
                Some(&evidence),
            )
            .unwrap()
        );

        // Property mutation.
        let mut h_prop = hits.clone();
        h_prop[0].properties.as_mut().unwrap().insert("n".into(), PropertyValue::Float(42.0));
        assert_ne!(
            base,
            compute_stable_material(
                &h_prop,
                &snippets,
                &grouping,
                res.projection_cursor,
                None,
                &res.degradations,
                &[],
                Some(&expl),
                None,
                Some(&evidence),
            )
            .unwrap()
        );

        // Snippet mutation (highlights / text / scored_bytes).
        let mut s_hl = snippets.clone();
        s_hl[0].highlights.push((0, 1));
        assert_ne!(
            base,
            compute_stable_material(
                &hits,
                &s_hl,
                &grouping,
                res.projection_cursor,
                None,
                &res.degradations,
                &[],
                Some(&expl),
                None,
                Some(&evidence),
            )
            .unwrap()
        );

        // Explanation mutation.
        let mut e_mut = expl.clone();
        e_mut.per_hit[0].fused_score = f64::from_bits(e_mut.per_hit[0].fused_score.to_bits() + 1);
        assert_ne!(
            base,
            compute_stable_material(
                &hits,
                &snippets,
                &grouping,
                res.projection_cursor,
                None,
                &res.degradations,
                &[],
                Some(&e_mut),
                None,
                Some(&evidence),
            )
            .unwrap()
        );

        // Evidence artifact_revision_id mutation.
        let mut ev_rev = evidence.clone();
        ev_rev[0].artifact_revision_id = "rev-2".into();
        assert_ne!(
            base,
            compute_stable_material(
                &hits,
                &snippets,
                &grouping,
                res.projection_cursor,
                None,
                &res.degradations,
                &[],
                Some(&expl),
                None,
                Some(&ev_rev),
            )
            .unwrap()
        );

        // Evidence result_index mismatch refuses with error.
        let mut ev_bad_idx = evidence.clone();
        ev_bad_idx[0].result_index = 1;
        assert!(compute_stable_material(
            &hits,
            &snippets,
            &grouping,
            res.projection_cursor,
            None,
            &res.degradations,
            &[],
            Some(&expl),
            None,
            Some(&ev_bad_idx),
        )
        .is_err());
    }

    #[test]
    fn planned_grouped_page_bytes_and_orig_refs_accurately_charge_large_ids_explain_and_freeze() {
        let dir = tempfile::TempDir::new().unwrap();
        let engine = Engine::open(dir.path().join("plan.sqlite"), OpenOptions::default()).unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "doc_id".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: [ProjectionRole::Filterable].into(),
                    fts: None,
                    vector: None,
                    source: None,
                }],
                &[],
            )
            .unwrap();
        let long_id = format!("big:{}", "x".repeat(8192));
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "alpha river planned page test".into(),
                source_id: SourceId::new("src:1").unwrap(),
                logical_id: Some(long_id.clone()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        let mut opts = SearchOptions::default();
        opts.collapse = Some(fathomdb_sdk::CollapseOptions::new("doc_id").unwrap());
        opts.explain = true;
        opts.snippet = Some(SnippetOptions::default());
        let res = engine.search("river", opts).unwrap();
        engine.close().unwrap();

        let big_token = format!("fdbev1.{}", "a".repeat(1000));
        let evidence = vec![EvidenceSidecarEntryV1 {
            schema_version: 1,
            result_index: 0,
            artifact_revision_id: "rev-1".into(),
            evidence_ref: EvidenceRefV1::new(big_token.clone()).unwrap(),
        }];
        let orig_refs_bytes = planned_original_evidence_refs_bytes(&evidence).unwrap();
        assert_eq!(orig_refs_bytes, size_of::<String>() + big_token.len());

        let planned = planned_grouped_page_bytes(
            &res.results,
            res.snippets.as_ref().unwrap(),
            res.explanation.as_ref(),
            Some(&evidence),
            None,
            0,
            1,
            false,
        )
        .unwrap();
        // Must accurately charge Hit.reference (>8 KiB) + PerHitOut.reference (>8 KiB)
        // + evidence_ref (4 KiB) + PageHit struct size (> 20 KiB total, far above 512 B!).
        assert!(
            planned >= 2 * (long_id.len() + 2) + big_token.len() + size_of::<PageHit>(),
            "planned={planned}"
        );
        // When retained + planned + scratch exceeds 16 MiB, intermediate phase refuses BEFORE allocation.
        let retained = GROUPED_ENVELOPE_BYTES - planned - GROUPED_OUTPUT_SCRATCH_BYTES;
        assert!(check_grouped_intermediate_phase(retained, planned, GROUPED_OUTPUT_SCRATCH_BYTES));
        assert!(!check_grouped_intermediate_phase(
            retained + 1,
            planned,
            GROUPED_OUTPUT_SCRATCH_BYTES
        ));
    }

    #[test]
    fn canonical_search_owned_bytes_charges_query_vector_buffer_and_strings() {
        use crate::shape::{
            CanonicalQueryVector, DEFAULT_EMBEDDER_DIMENSION, DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
        };

        let mut base = CanonicalSearch {
            query: "river".into(),
            mode: "hybrid",
            kind: None,
            source_type: None,
            status: None,
            created_after: None,
            attributes: Vec::new(),
            as_of: None,
            include_superseded: false,
            include_inactive: false,
            limit: 10,
            explain: false,
            collapse: None,
            query_vector: None,
            property_predicates: Vec::new(),
            include_properties: false,
        };
        let without_qv = canonical_search_owned_bytes(&base);

        let mut values = vec![0.0_f64; DEFAULT_EMBEDDER_DIMENSION as usize];
        values[0] = 1.0;
        let qv = CanonicalQueryVector::validate(
            None,
            DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
            DEFAULT_EMBEDDER_DIMENSION,
            None,
            &values,
        )
        .unwrap();
        let expected_added = qv.profile.capacity()
            + qv.embedder_name.capacity()
            + qv.embedder_revision.capacity()
            + qv.representation.capacity()
            + qv.vector_sha256.capacity()
            + qv.value_bits.capacity() * size_of::<u32>();
        assert!(expected_added >= 384 * 4 + 150, "expected ~1.6 KiB+, got {expected_added}");
        base.query_vector = Some(qv);
        let with_qv = canonical_search_owned_bytes(&base);
        assert_eq!(with_qv - without_qv, expected_added);
    }

    #[test]
    fn canonical_search_owned_bytes_charges_nested_property_predicates_and_preserves_empty_baseline(
    ) {
        use crate::predicates::{validate_property_predicate_list, PropertyPredicateArg};

        let mut base = CanonicalSearch {
            query: "story".into(),
            mode: "hybrid",
            kind: None,
            source_type: None,
            status: None,
            created_after: None,
            attributes: Vec::new(),
            as_of: Some(1_900_000_000),
            include_superseded: false,
            include_inactive: false,
            limit: 6,
            explain: true,
            collapse: None,
            query_vector: None,
            property_predicates: Vec::new(),
            include_properties: false,
        };
        // Exact pre-Slice-64 serialized JSON string pinned by `tests/hints_baseline.rs:114`.
        assert_eq!(
            serde_json::to_string(&base).unwrap(),
            r#"{"query":"story","mode":"hybrid","kind":null,"source_type":null,"status":null,"created_after":null,"attributes":[],"as_of":1900000000,"limit":6,"explain":true}"#
        );

        let before = canonical_search_owned_bytes(&base);
        let raw: Vec<PropertyPredicateArg> = serde_json::from_value(serde_json::json!([
            {
                "op": "or",
                "predicates": [
                    {"key": "tag", "op": "in", "values": ["x".repeat(4096), "y".repeat(4096)]},
                    {
                        "op": "and",
                        "predicates": [
                            {"key": "note", "op": "eq", "value": "z".repeat(8192)}
                        ]
                    }
                ]
            }
        ]))
        .unwrap();
        let preds = validate_property_predicate_list(&raw).unwrap();
        base.property_predicates = preds;
        let after = canonical_search_owned_bytes(&base);
        assert!(
            after - before >= 4096 + 4096 + 8192,
            "nested predicate string/vec capacities must be fully charged: delta={}",
            after - before
        );
    }

    #[test]
    fn json_properties_owned_bytes_charges_btreemap_nodes_and_nested_heap() {
        let empty: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        assert_eq!(json_properties_owned_bytes(&empty), 0);

        let mut single = BTreeMap::new();
        single.insert("k".to_string(), serde_json::json!(1));
        assert!(
            json_properties_owned_bytes(&single) >= 736,
            "1-key BTreeMap must charge at least one 736 B node allocation, got {}",
            json_properties_owned_bytes(&single)
        );

        let mut thirty_two = BTreeMap::new();
        for i in 0..32_usize {
            thirty_two.insert(format!("k{i:02}"), serde_json::json!(i));
        }
        assert!(
            json_properties_owned_bytes(&thirty_two) >= 7 * 736,
            "32-key BTreeMap must charge at least ceil(32/5)*736 = 5152 B, got {}",
            json_properties_owned_bytes(&thirty_two)
        );

        let mut nested = BTreeMap::new();
        let big_str = "x".repeat(512);
        nested
            .insert("nested".to_string(), serde_json::json!({"inner": [big_str.clone(), big_str]}));
        assert!(
            json_properties_owned_bytes(&nested) >= 2 * 736 + 1024,
            "nested JSON object/array strings must be conservatively charged, got {}",
            json_properties_owned_bytes(&nested)
        );
    }
}
