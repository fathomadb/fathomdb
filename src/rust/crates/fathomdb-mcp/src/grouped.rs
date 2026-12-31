//! Count-first grouped search output shaping, streaming handle derivation, and
//! owned-stdio 16 MiB phase admission (`40b-binding-byte-ledger.md`).
//!
//! Pure over borrowed page views: chooses the kept prefix and verifies BOTH
//! `max_tokens` and `retained + owned_output + 3F + 3*min(F, 2MiB) + scratch <= 16MiB`
//! BEFORE constructing any owned `SearchOutput`, `serde_json::Value` DOM, or
//! rendered text string. Zero `rmcp` imports.

use std::io::{self, Write};
use std::mem::size_of;

use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::config::SearchMode;
use crate::error::ToolError;
use crate::hints::{self, PageHit, SearchPlan};
use crate::hooks::Hooks;
use crate::ledger::{
    call_tool_result_structured_bytes, call_tool_result_text_bytes, check_grouped_stdio_phase,
    count_json_bytes_bounded, count_json_escaped_bytes, serde_value_dom_upper_bound,
    stdio_frame_bytes, CountingWriter, JsonStringEscapingWriter, GROUPED_ENVELOPE_BYTES,
    GROUPED_OUTPUT_SCRATCH_BYTES, MAX_GROUPED_ENTRY_BYTES,
};
use crate::output::{
    Budget, Completeness, Degradation, GroupingOut, Hint, ModeWord, StoreStateOut, TraceOut,
    UnavailableWord,
};
use crate::session::continuation_handle_bytes_for_len;
use crate::shape::{self, CanonicalSearch};
use crate::tools::{Rendered, MAX_RANKED};

/// Fixed struct overhead for `CallToolResult` + `Vec<ContentBlock>` + `ContentBlock::Text`.
const CALL_TOOL_RESULT_STRUCT_OVERHEAD: usize = 256;

/// Everything needed to shape one validated grouped search page.
pub(crate) struct GroupedShapeInput<'a> {
    pub(crate) store: &'a str,
    pub(crate) epoch: u64,
    pub(crate) validity_instant: i64,
    pub(crate) state: Option<&'a StoreStateOut>,
    pub(crate) degradation: &'a [Degradation],
    pub(crate) max_tokens: u32,
    pub(crate) structured: bool,
    pub(crate) canonical: &'a CanonicalSearch,
    pub(crate) canonical_json: &'a str,
    pub(crate) offset: usize,
    pub(crate) total_hits: usize,
    pub(crate) page: &'a [PageHit],
    pub(crate) trace: Option<&'a TraceOut>,
    pub(crate) grouping: &'a GroupingOut,
    pub(crate) hosted: bool,
    pub(crate) frozen_context: Option<&'a str>,
    pub(crate) hints: &'a SearchPlan,
    /// Exact JSON-encoded byte length `I` of borrowed `context.id`, or `None` if it
    /// already exceeded 16 MiB at dispatch time.
    pub(crate) request_id_json_bytes: Option<usize>,
    /// Currently retained live owned bytes during shaping (page + state + grouping
    /// + live `canonical` + live `canonical_json`).
    pub(crate) retained_bytes: usize,
    /// Owned bytes of live `canonical: CanonicalSearch`, used to pre-check full
    /// continuation entry size (`<= 1 MiB`) before allocating output.
    pub(crate) canonical_bytes: usize,
    /// Owned bytes of the grouped shared state (`GroupedState::owned_bytes()` or
    /// `GroupedStateLease::charged_bytes()`), or `None` if the shared state alone
    /// already exceeded `MAX_GROUPED_ENTRY_BYTES` before construction.
    pub(crate) grouped_state_entry_bytes: Option<usize>,
    pub(crate) hooks: &'a Hooks,
}

/// The shaped grouped response and handles (constructed ONCE after all budgets pass).
pub(crate) struct GroupedShaped {
    pub(crate) rendered: Rendered,
    pub(crate) response_id: String,
    pub(crate) continuation: Option<String>,
    pub(crate) kept: usize,
}

/// Next offset for a fixed-100 grouped list: only advances when more hits exist
/// in the validated fixed list and below `MAX_RANKED`.
#[must_use]
pub(crate) fn grouped_next_offset(offset: usize, kept: usize, total_hits: usize) -> Option<usize> {
    let next = offset.checked_add(kept)?;
    (kept > 0 && next < total_hits && next < MAX_RANKED).then_some(next)
}

/// Completeness for a fixed-100 grouped list.
#[must_use]
pub(crate) fn grouped_completeness(
    kept: usize,
    offset: usize,
    total_hits: usize,
    cut_by_budget: bool,
    degraded: bool,
) -> Completeness {
    if cut_by_budget {
        return Completeness::CutByBudget;
    }
    if kept == 0 {
        return if degraded { Completeness::EmptyNotReady } else { Completeness::Empty };
    }
    if offset + kept < total_hits || total_hits >= MAX_RANKED {
        Completeness::LimitReached
    } else if degraded {
        Completeness::Partial
    } else {
        Completeness::Complete
    }
}

/// Compute continuation handle for grouped search. Includes `frozen_context` when
/// present so frozen and non-frozen grouped queries never share a handle.
#[must_use]
pub(crate) fn grouped_continuation_handle(
    epoch: u64,
    store: &str,
    canonical_json: &str,
    next_offset: usize,
    frozen_context: Option<&str>,
) -> String {
    let next_str = next_offset.to_string();
    match frozen_context {
        Some(fh) => shape::handle('c', epoch, &[store, canonical_json, &next_str, fh]),
        None => shape::handle('c', epoch, &[store, canonical_json, &next_str]),
    }
}

// -------------------------------------------------- zero-copy streaming response_id

struct Sha256Writer<'a>(&'a mut Sha256);

impl Write for Sha256Writer<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct HybridMembership<'a>(&'a [PageHit]);

impl Serialize for HybridMembership<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (hit, cursor, _) in self.0 {
            seq.serialize_element(&(hit.reference.as_str(), *cursor))?;
        }
        seq.end()
    }
}

/// Streaming zero-allocation `response_id` matching `shape::handle('r', epoch, ...)`
/// byte-for-byte.
fn streaming_response_id(
    epoch: u64,
    store: &str,
    canonical_json: &str,
    offset: usize,
    mode: SearchMode,
    kept_slice: &[PageHit],
) -> String {
    let mut hasher = Sha256::new();
    let offset_str = offset.to_string();
    for part in [store, canonical_json, offset_str.as_str()] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    match mode {
        SearchMode::Hybrid => {
            let mem = HybridMembership(kept_slice);
            let len =
                count_json_bytes_bounded(&mem, usize::MAX).expect("hybrid membership serializes");
            hasher.update((len as u64).to_be_bytes());
            serde_json::to_writer(Sha256Writer(&mut hasher), &mem)
                .expect("hybrid membership serializes");
        }
        SearchMode::Text => {
            let len: usize = kept_slice.iter().map(|(h, _, _)| h.reference.len()).sum::<usize>()
                + kept_slice.len().saturating_sub(1);
            hasher.update((len as u64).to_be_bytes());
            for (idx, (hit, _, _)) in kept_slice.iter().enumerate() {
                if idx > 0 {
                    hasher.update(b"\n");
                }
                hasher.update(hit.reference.as_bytes());
            }
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    format!("r{epoch}-{hex}")
}

// -------------------------------------------------- borrowed Serialize output views

struct HitsSliceView<'a>(&'a [PageHit]);

impl Serialize for HitsSliceView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (hit, _, _) in self.0 {
            seq.serialize_element(hit)?;
        }
        seq.end()
    }
}

struct PerHitSliceView<'a>(&'a [PageHit]);

impl Serialize for PerHitSliceView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let count = self.0.iter().filter(|(_, _, ex)| ex.is_some()).count();
        let mut seq = serializer.serialize_seq(Some(count))?;
        for (_, _, ex) in self.0 {
            if let Some(explain) = ex {
                seq.serialize_element(explain)?;
            }
        }
        seq.end()
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum ExplanationView<'a> {
    Detail { trace: &'a TraceOut, per_hit: PerHitSliceView<'a> },
    Unavailable { status: UnavailableWord, reason: &'static str },
}

#[derive(Serialize)]
struct SearchOutputView<'a> {
    store: &'a str,
    epoch: u64,
    validity_instant: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'a StoreStateOut>,
    degradation: &'a [Degradation],
    #[serde(skip_serializing_if = "Option::is_none")]
    budget: Option<Budget>,
    mode: ModeWord,
    response_id: &'a str,
    results: HitsSliceView<'a>,
    completeness: Completeness,
    continuation: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continuation_exact: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frozen_context: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    explanation: Option<ExplanationView<'a>>,
    grouping: &'a GroupingOut,
    #[serde(skip_serializing_if = "<[Hint]>::is_empty")]
    hints: &'a [Hint],
}

/// Write compact text for a grouped search page directly to `w` (shared by BOTH
/// counting passes AND final materialization for guaranteed byte equivalence).
#[allow(clippy::too_many_arguments)]
fn write_search_text_view<W: Write>(
    w: &mut W,
    input: &GroupedShapeInput<'_>,
    kept_slice: &[PageHit],
    completeness: Completeness,
    continuation: Option<&str>,
    continuation_exact: Option<bool>,
    response_id: &str,
    hints_slice: &[Hint],
    explanation: Option<&ExplanationView<'_>>,
    used_tokens: u64,
    cut: bool,
) -> io::Result<()> {
    let mode = match input.canonical.search_mode() {
        SearchMode::Text => "text",
        SearchMode::Hybrid => "hybrid",
    };
    let common_kind = kept_slice
        .first()
        .map(|(hit, _, _)| hit.kind.as_str())
        .filter(|kind| kept_slice.iter().all(|(hit, _, _)| hit.kind == *kind));

    write!(w, "search store=")?;
    serde_json::to_writer(&mut *w, input.store).map_err(io::Error::other)?;
    write!(
        w,
        " epoch={} validity_instant={} mode={} hits={} completeness={}",
        input.epoch,
        input.validity_instant,
        mode,
        kept_slice.len(),
        completeness.as_str(),
    )?;
    if let Some(kind) = common_kind {
        write!(w, " kind=")?;
        serde_json::to_writer(&mut *w, kind).map_err(io::Error::other)?;
    }
    if let Some(handle) = continuation {
        write!(w, " continuation={handle}")?;
    }
    if let Some(exact) = continuation_exact {
        write!(w, " continuation_exact={exact}")?;
    }
    write!(w, " response_id={response_id}")?;
    if let Some(frozen) = input.frozen_context {
        write!(w, " frozen_context={frozen}")?;
    }
    if let Some(state) = input.state {
        write!(w, " state=")?;
        serde_json::to_writer(&mut *w, state).map_err(io::Error::other)?;
    }
    write!(w, " tokens={used_tokens}/{}{}", input.max_tokens, if cut { " cut" } else { "" })?;
    for entry in input.degradation {
        write!(w, "\ndegraded: {} {}", entry.arm, entry.reason)?;
    }
    if !hints_slice.is_empty() {
        // Hints are small, fixed-template advisory lines (bounded to <= 4 hints).
        let mut rendered_hints = String::new();
        hints::render(hints_slice, &mut rendered_hints);
        w.write_all(rendered_hints.as_bytes())?;
    }
    let show_per_hit = matches!(explanation, Some(ExplanationView::Detail { .. }));
    for (hit, _, explain) in kept_slice {
        writeln!(w)?;
        serde_json::to_writer(&mut *w, &hit.reference).map_err(io::Error::other)?;
        write!(w, " arm={} score={:.3}", hit.arm, hit.score)?;
        if let Some(ce) = hit.ce_score {
            write!(w, " ce={ce:.3}")?;
        }
        if hit.snippet_anchor != "whole" {
            write!(w, " anchor={}", hit.snippet_anchor)?;
        }
        if hit.snippet_cut {
            write!(w, " cut")?;
        }
        if common_kind.is_none() {
            write!(w, " kind=")?;
            serde_json::to_writer(&mut *w, &hit.kind).map_err(io::Error::other)?;
        }
        if let Some(source) = &hit.source_id {
            write!(w, " src=")?;
            serde_json::to_writer(&mut *w, source).map_err(io::Error::other)?;
        }
        if let Some(ranges) = &hit.highlights {
            write!(w, " hl=")?;
            if ranges.is_empty() {
                write!(w, "[]")?;
            } else {
                for (i, (start, end)) in ranges.iter().enumerate() {
                    if i > 0 {
                        write!(w, ",")?;
                    }
                    write!(w, "{start}-{end}")?;
                }
            }
        }
        if let Some(extent) = hit.scored_bytes {
            write!(w, " scored_bytes={extent}")?;
        }
        if let Some(rev) = &hit.artifact_revision_id {
            write!(w, " rev=")?;
            serde_json::to_writer(&mut *w, rev).map_err(io::Error::other)?;
        }
        if let Some(ev) = &hit.evidence_ref {
            write!(w, " ev=")?;
            serde_json::to_writer(&mut *w, ev).map_err(io::Error::other)?;
        }
        if let Some(props) = &hit.properties {
            write!(w, " props=")?;
            serde_json::to_writer(&mut *w, props).map_err(io::Error::other)?;
        }
        if hit.properties_cut == Some(true) {
            write!(w, " props_cut")?;
        }
        write!(w, " | ")?;
        // Stream snippet replacing CR/LF with ASCII space (zero intermediate allocation).
        let bytes = hit.snippet.as_bytes();
        let mut start = 0;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\r' || b == b'\n' {
                if start < i {
                    w.write_all(&bytes[start..i])?;
                }
                w.write_all(b" ")?;
                start = i + 1;
            }
        }
        if start < bytes.len() {
            w.write_all(&bytes[start..])?;
        }
        if show_per_hit {
            if let Some(ex) = explain {
                write!(w, "\n  explain: ")?;
                serde_json::to_writer(&mut *w, ex).map_err(io::Error::other)?;
            }
        }
    }
    if let Some(expl) = explanation {
        write!(w, "\nexplanation: ")?;
        match expl {
            ExplanationView::Detail { trace, .. } => {
                #[derive(Serialize)]
                struct TraceWrapper<'a> {
                    trace: &'a TraceOut,
                }
                serde_json::to_writer(&mut *w, &TraceWrapper { trace })
                    .map_err(io::Error::other)?;
            }
            ExplanationView::Unavailable { status, reason } => {
                #[derive(Serialize)]
                struct UnavailWrapper<'a> {
                    status: UnavailableWord,
                    reason: &'a str,
                }
                serde_json::to_writer(&mut *w, &UnavailWrapper { status: *status, reason })
                    .map_err(io::Error::other)?;
            }
        }
    }
    write!(w, "\ngrouping: ")?;
    serde_json::to_writer(&mut *w, input.grouping).map_err(io::Error::other)?;
    Ok(())
}

/// Conservative count of JSON Value DOM nodes in a grouped `SearchOutputView`.
fn estimate_dom_nodes(
    kept_slice: &[PageHit],
    degradation: &[Degradation],
    hints_slice: &[Hint],
    grouping: &GroupingOut,
    has_state: bool,
    explanation: Option<&ExplanationView<'_>>,
) -> usize {
    let mut nodes: usize = 24; // root object + envelope + budget + top-level scalars
    if has_state {
        nodes += 10;
    }
    nodes += degradation.len().saturating_mul(4);
    for hint in hints_slice {
        nodes += 12 + hint.refs.as_ref().map_or(0, Vec::len);
    }
    nodes +=
        12 + grouping.sources.len().saturating_mul(8) + grouping.stages.len().saturating_mul(7);
    for (hit, _, explain) in kept_slice {
        nodes += 16 + hit.highlights.as_ref().map_or(0, |h| h.len().saturating_mul(3));
        if let Some(props) = &hit.properties {
            nodes += 1 + props.len().saturating_mul(2);
        }
        nodes += usize::from(hit.properties_cut == Some(true));
        if explain.is_some() {
            nodes += 12;
        }
    }
    if let Some(expl) = explanation {
        nodes += 20;
        if let ExplanationView::Detail { trace, .. } = expl {
            if trace.timings_ms.is_some() {
                nodes += 12;
            }
            if trace.graph_frontier.is_some() {
                nodes += 6;
            }
        }
    }
    nodes
}

struct MeasuredCandidate {
    used_tokens: u64,
    whole_tokens: u64,
    raw_text_len: usize,
    structured_json_len: usize,
    ledger_ok: bool,
}

/// Measure a candidate `(kept, with_hints)` WITHOUT allocating owned output / DOM / text.
#[allow(clippy::too_many_arguments)]
fn measure_candidate(
    input: &GroupedShapeInput<'_>,
    id_json_bytes: usize,
    kept_slice: &[PageHit],
    completeness: Completeness,
    continuation: Option<&str>,
    continuation_exact: Option<bool>,
    response_id: &str,
    hints_slice: &[Hint],
    explanation: Option<&ExplanationView<'_>>,
    cut: bool,
) -> Option<MeasuredCandidate> {
    if !input.structured {
        // Compact text mode: converge `tokens=U/M` using CountingWriter only.
        let mut used = 0_u64;
        let mut raw_text_len = 0_usize;
        let mut converged = false;
        for _ in 0..4 {
            let mut counter = CountingWriter::new(GROUPED_ENVELOPE_BYTES);
            if write_search_text_view(
                &mut counter,
                input,
                kept_slice,
                completeness,
                continuation,
                continuation_exact,
                response_id,
                hints_slice,
                explanation,
                used,
                cut,
            )
            .is_err()
            {
                return Some(MeasuredCandidate {
                    used_tokens: u64::MAX,
                    whole_tokens: u64::MAX,
                    raw_text_len: GROUPED_ENVELOPE_BYTES + 1,
                    structured_json_len: 0,
                    ledger_ok: false,
                });
            }
            raw_text_len = counter.count();
            let next = shape::estimate_tokens(raw_text_len);
            if next == used {
                converged = true;
                break;
            }
            used = next;
        }
        if !converged {
            return None;
        }
        // Count exact JSON-escaped text length for `CallToolResult` WITHOUT allocating.
        let mut esc_counter = CountingWriter::new(GROUPED_ENVELOPE_BYTES);
        let esc_ok = esc_counter.write_all(b"\"").is_ok() && {
            let mut esc = JsonStringEscapingWriter::new(&mut esc_counter);
            let body_ok = write_search_text_view(
                &mut esc,
                input,
                kept_slice,
                completeness,
                continuation,
                continuation_exact,
                response_id,
                hints_slice,
                explanation,
                used,
                cut,
            )
            .is_ok();
            body_ok && esc_counter.write_all(b"\"").is_ok()
        };
        let ledger_ok = if esc_ok {
            let p = call_tool_result_text_bytes(esc_counter.count());
            let f = p.and_then(|p| stdio_frame_bytes(id_json_bytes, p));
            let owned_output = raw_text_len.checked_add(CALL_TOOL_RESULT_STRUCT_OVERHEAD);
            match (f, owned_output) {
                (Some(f), Some(owned)) => check_grouped_stdio_phase(
                    input.retained_bytes,
                    owned,
                    f,
                    GROUPED_OUTPUT_SCRATCH_BYTES,
                ),
                _ => false,
            }
        } else {
            false
        };
        Some(MeasuredCandidate {
            used_tokens: used,
            whole_tokens: used,
            raw_text_len,
            structured_json_len: 0,
            ledger_ok,
        })
    } else {
        // Structured mode: count `without_budget_len` via CountingWriter (zero DOM/String).
        let mode_word = match input.canonical.search_mode() {
            SearchMode::Text => ModeWord::Text,
            SearchMode::Hybrid => ModeWord::Hybrid,
        };
        let view_without = SearchOutputView {
            store: input.store,
            epoch: input.epoch,
            validity_instant: input.validity_instant,
            state: input.state,
            degradation: input.degradation,
            budget: None,
            mode: mode_word,
            response_id,
            results: HitsSliceView(kept_slice),
            completeness,
            continuation,
            continuation_exact,
            frozen_context: input.frozen_context,
            explanation: explanation.as_ref().map(|e| match e {
                ExplanationView::Detail { trace, .. } => {
                    ExplanationView::Detail { trace, per_hit: PerHitSliceView(kept_slice) }
                }
                ExplanationView::Unavailable { status, reason } => {
                    ExplanationView::Unavailable { status: *status, reason }
                }
            }),
            grouping: input.grouping,
            hints: hints_slice,
        };
        let Some(without_len) = count_json_bytes_bounded(&view_without, GROUPED_ENVELOPE_BYTES)
        else {
            return Some(MeasuredCandidate {
                used_tokens: u64::MAX,
                whole_tokens: u64::MAX,
                raw_text_len: 0,
                structured_json_len: GROUPED_ENVELOPE_BYTES + 1,
                ledger_ok: false,
            });
        };
        // Non-empty object always has `,` + `"budget":` = 10 bytes overhead.
        let field_overhead = 1 + "\"budget\":".len();
        let mut used = 0_u64;
        let mut with_len = 0_usize;
        let mut converged = false;
        for _ in 0..4 {
            let budget = Budget { max_tokens: input.max_tokens, used_tokens: used, cut };
            let budget_len = count_json_bytes_bounded(&budget, 256)?;
            with_len = without_len.checked_add(field_overhead)?.checked_add(budget_len)?;
            let next = shape::estimate_tokens(without_len.checked_add(with_len)?);
            if next == used {
                converged = true;
                break;
            }
            used = next;
        }
        if !converged {
            return None;
        }
        let whole_tokens = shape::estimate_tokens(with_len.checked_mul(2)?);
        let view_with = SearchOutputView {
            budget: Some(Budget { max_tokens: input.max_tokens, used_tokens: used, cut }),
            ..view_without
        };
        // Count exact escaped JSON string length for `content[0].text` WITHOUT allocating.
        let esc_json_len = count_json_escaped_bytes(&view_with, GROUPED_ENVELOPE_BYTES);
        let ledger_ok = match esc_json_len {
            Some(esc_len) => {
                let p = call_tool_result_structured_bytes(esc_len, with_len);
                let f = p.and_then(|p| stdio_frame_bytes(id_json_bytes, p));
                let nodes = estimate_dom_nodes(
                    kept_slice,
                    input.degradation,
                    hints_slice,
                    input.grouping,
                    input.state.is_some(),
                    explanation,
                );
                let dom_bytes = serde_value_dom_upper_bound(with_len, nodes);
                let owned_output = dom_bytes
                    .and_then(|d| d.checked_add(with_len))
                    .and_then(|v| v.checked_add(CALL_TOOL_RESULT_STRUCT_OVERHEAD));
                match (f, owned_output) {
                    (Some(f), Some(owned)) => check_grouped_stdio_phase(
                        input.retained_bytes,
                        owned,
                        f,
                        GROUPED_OUTPUT_SCRATCH_BYTES,
                    ),
                    _ => false,
                }
            }
            None => false,
        };
        Some(MeasuredCandidate {
            used_tokens: used,
            whole_tokens,
            raw_text_len: with_len,
            structured_json_len: with_len,
            ledger_ok,
        })
    }
}

/// Count-first grouped page shaper (`40b-binding-byte-ledger.md`).
///
/// Chooses the kept prefix using borrowed views and exact byte counting,
/// verifying BOTH `max_tokens` AND the shared 16 MiB owned-stdio phase ledger
/// BEFORE constructing any owned output, `serde_json::Value` DOM, or text.
pub(crate) fn shape_grouped_page(
    input: &GroupedShapeInput<'_>,
) -> Result<GroupedShaped, ToolError> {
    let Some(id_json_bytes) = input.request_id_json_bytes else {
        // Request ID alone exceeded 16 MiB at dispatch; refuse without echoing it!
        return Err(ToolError::bad_argument(
            "the grouped search response exceeds the 16 MiB request envelope",
        ));
    };
    let mode = input.canonical.search_mode();
    let mode_word = match mode {
        SearchMode::Text => ModeWord::Text,
        SearchMode::Hybrid => ModeWord::Hybrid,
    };
    let continuation_exact = input.hosted.then_some(false);
    let page_hits = input.page.len();
    let mut kept = page_hits;
    let mut with_hints = true;

    loop {
        let kept_slice = &input.page[..kept];
        let cut = kept < page_hits;
        let continuation = grouped_next_offset(input.offset, kept, input.total_hits).map(|next| {
            grouped_continuation_handle(
                input.epoch,
                input.store,
                input.canonical_json,
                next,
                input.frozen_context,
            )
        });
        let response_id = streaming_response_id(
            input.epoch,
            input.store,
            input.canonical_json,
            input.offset,
            mode,
            kept_slice,
        );
        let completeness = grouped_completeness(
            kept,
            input.offset,
            input.total_hits,
            cut,
            !input.degradation.is_empty(),
        );
        let hints_vec = if with_hints {
            input.hints.emit(input.page, kept, continuation.as_deref(), cut, input.max_tokens)
        } else {
            Vec::new()
        };
        let explanation = input.canonical.explain.then(|| match (input.trace, mode) {
            (Some(trace), SearchMode::Hybrid) => {
                ExplanationView::Detail { trace, per_hit: PerHitSliceView(kept_slice) }
            }
            _ => ExplanationView::Unavailable {
                status: UnavailableWord::Unavailable,
                reason: if mode == SearchMode::Text { "text_mode" } else { "not_returned" },
            },
        });

        let measured = measure_candidate(
            input,
            id_json_bytes,
            kept_slice,
            completeness,
            continuation.as_deref(),
            continuation_exact,
            &response_id,
            &hints_vec,
            explanation.as_ref(),
            cut,
        )
        .ok_or_else(ToolError::internal)?;

        let tokens_fit = measured.whole_tokens <= u64::from(input.max_tokens);
        let both_fit = tokens_fit && measured.ledger_ok;

        if kept == 0
            && with_hints
            && input.hints.is_enabled()
            && (!both_fit || !input.page.is_empty())
        {
            // Hints are advisory: retry without hints before dropping all hits or failing.
            with_hints = false;
            kept = page_hits;
            continue;
        }

        if both_fit {
            // If this page emits a continuation, pre-check the full `1 MiB` grouped
            // continuation entry limit (`handle_bytes + shared_state_bytes <= 1 MiB`)
            // BEFORE firing `on_grouped_output_alloc()` or allocating any output!
            if let Some(ref handle) = continuation {
                let handle_bytes =
                    continuation_handle_bytes_for_len(handle.capacity(), input.canonical_bytes);
                let fits_entry = input
                    .grouped_state_entry_bytes
                    .and_then(|shared| handle_bytes.checked_add(shared))
                    .is_some_and(|total| total <= MAX_GROUPED_ENTRY_BYTES);
                if !fits_entry {
                    return Err(ToolError::bad_argument(
                        "grouped continuation state exceeds the 1 MiB entry limit",
                    ));
                }
            }
            // ONLY NOW — after max_tokens, shared 16 MiB owned-stdio ledger, and
            // continuation 1 MiB entry cap have ALL been verified — allocate owned
            // output ONCE with pre-reserved capacity!
            input.hooks.on_grouped_output_alloc();
            let rendered = if !input.structured {
                let mut buf = Vec::with_capacity(measured.raw_text_len);
                write_search_text_view(
                    &mut buf,
                    input,
                    kept_slice,
                    completeness,
                    continuation.as_deref(),
                    continuation_exact,
                    &response_id,
                    &hints_vec,
                    explanation.as_ref(),
                    measured.used_tokens,
                    cut,
                )
                .map_err(|_| ToolError::internal())?;
                debug_assert_eq!(buf.len(), measured.raw_text_len);
                let text = String::from_utf8(buf).map_err(|_| ToolError::internal())?;
                Rendered {
                    structured: serde_json::Value::Null,
                    text,
                    enforce_max_tokens: false,
                    pre_serialized_structured: false,
                }
            } else {
                // Serialize directly from borrowed `SearchOutputView` into `serde_json::Value`
                // without constructing or cloning an owned `SearchOutput`!
                let view_with = SearchOutputView {
                    store: input.store,
                    epoch: input.epoch,
                    validity_instant: input.validity_instant,
                    state: input.state,
                    degradation: input.degradation,
                    budget: Some(Budget {
                        max_tokens: input.max_tokens,
                        used_tokens: measured.used_tokens,
                        cut,
                    }),
                    mode: mode_word,
                    response_id: &response_id,
                    results: HitsSliceView(kept_slice),
                    completeness,
                    continuation: continuation.as_deref(),
                    continuation_exact,
                    frozen_context: input.frozen_context,
                    explanation,
                    grouping: input.grouping,
                    hints: &hints_vec,
                };
                let structured = serde_json::to_value(&view_with).expect("tool outputs serialize");
                let mut text_buf = Vec::with_capacity(measured.structured_json_len);
                serde_json::to_writer(&mut text_buf, &structured).expect("tool outputs serialize");
                debug_assert_eq!(text_buf.len(), measured.structured_json_len);
                let text = String::from_utf8(text_buf).map_err(|_| ToolError::internal())?;
                Rendered {
                    structured,
                    text,
                    enforce_max_tokens: false,
                    pre_serialized_structured: true,
                }
            };
            return Ok(GroupedShaped { rendered, response_id, continuation, kept });
        }

        if kept == 0 {
            // Mandatory metadata alone cannot fit — refuse BEFORE any owned output allocation!
            if !measured.ledger_ok {
                return Err(ToolError::bad_argument(
                    "the grouped search response exceeds the 16 MiB request envelope",
                ));
            }
            return Err(ToolError::bad_argument(
                "the mandatory result metadata cannot fit max_tokens; raise max_tokens or request fewer items",
            ));
        }
        kept -= 1;
    }
}

/// Measure owned bytes retained by the lightweight grouped page + grouping + trace + state
/// + live `canonical` + live `canonical_json` AFTER dropping full `SearchRun` bodies and properties.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub(crate) fn retained_grouped_page_bytes(
    page: &[PageHit],
    grouping: &GroupingOut,
    degradation: &[Degradation],
    state: Option<&StoreStateOut>,
    trace: Option<&TraceOut>,
    frozen_handle: Option<&str>,
    grouped_state_bytes: usize,
    canonical_bytes: usize,
    canonical_json_bytes: usize,
) -> usize {
    let mut bytes = grouped_state_bytes
        .saturating_add(canonical_bytes)
        .saturating_add(canonical_json_bytes)
        .saturating_add(page.len().saturating_mul(size_of::<PageHit>()))
        .saturating_add(size_of::<GroupingOut>())
        .saturating_add(grouping.policy_id.capacity())
        .saturating_add(degradation.len().saturating_mul(size_of::<Degradation>()));
    for (hit, _, ex) in page {
        bytes = bytes
            .saturating_add(hit.reference.capacity())
            .saturating_add(hit.kind.capacity())
            .saturating_add(hit.snippet.capacity())
            .saturating_add(hit.snippet_anchor.capacity())
            .saturating_add(hit.arm.capacity())
            .saturating_add(hit.source_id.as_ref().map_or(0, String::capacity))
            .saturating_add(hit.evidence_ref.as_ref().map_or(0, String::capacity))
            .saturating_add(hit.artifact_revision_id.as_ref().map_or(0, String::capacity))
            .saturating_add(
                hit.highlights
                    .as_ref()
                    .map_or(0, |v| v.capacity().saturating_mul(size_of::<(u32, u32)>())),
            )
            .saturating_add(
                hit.properties.as_ref().map_or(0, crate::ledger::json_properties_owned_bytes),
            );
        if let Some(ph) = ex {
            bytes = bytes.saturating_add(ph.reference.capacity()).saturating_add(ph.arm.capacity());
        }
    }
    for src in &grouping.sources {
        bytes = bytes
            .saturating_add(size_of::<crate::output::GroupingSourceOut>())
            .saturating_add(src.source.capacity())
            .saturating_add(src.stop_reason.capacity());
    }
    for st in &grouping.stages {
        bytes = bytes
            .saturating_add(size_of::<crate::output::GroupingStageOut>())
            .saturating_add(st.stage.capacity());
    }
    for d in degradation {
        bytes = bytes.saturating_add(d.arm.capacity()).saturating_add(d.reason.capacity());
    }
    if let Some(s) = state {
        bytes = bytes
            .saturating_add(size_of::<StoreStateOut>())
            .saturating_add(s.database_id.capacity())
            .saturating_add(s.nonce.capacity());
    }
    if let Some(t) = trace {
        bytes =
            bytes.saturating_add(size_of::<TraceOut>()).saturating_add(t.embedder_id.capacity());
    }
    if let Some(fh) = frozen_handle {
        bytes = bytes.saturating_add(fh.len());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::{GroupingSourceOut, GroupingStageOut, Hit};
    use crate::shape::CanonicalCollapse;

    fn sample_hit(i: usize, snippet: &str) -> PageHit {
        (
            Hit {
                scored_bytes: Some(128),
                reference: format!("l:doc:{i}"),
                kind: "note".into(),
                snippet: snippet.into(),
                snippet_cut: false,
                snippet_anchor: "whole".into(),
                highlights: Some(vec![(0, 4)]),
                source_id: Some("src:1".into()),
                score: 0.75,
                arm: "text".into(),
                ce_score: None,
                evidence_ref: None,
                artifact_revision_id: None,
                properties: None,
                properties_cut: None,
            },
            i as u64 + 1,
            None,
        )
    }

    fn sample_grouping() -> GroupingOut {
        GroupingOut {
            schema_version: 1,
            policy_id: "grouped_v1".into(),
            max_per_group: 1,
            sources: vec![GroupingSourceOut {
                source: "node_fts".into(),
                eligible_observations: Some(10),
                retained_candidates: 3,
                resident_groups: 3,
                domain_complete: true,
                stop_reason: "domain_end".into(),
            }],
            stages: vec![GroupingStageOut {
                stage: "output".into(),
                considered: Some(3),
                retained: 3,
                resident_groups: 3,
                pruned: Some(0),
            }],
            returned_rows: 3,
            returned_groups: 3,
            selection_pruned: Some(false),
            source_domains_complete: true,
        }
    }

    #[test]
    fn grouped_low_max_tokens_refuses_before_any_output_allocation() {
        let canonical = CanonicalSearch {
            query: "river".into(),
            mode: "text",
            kind: None,
            source_type: None,
            status: None,
            created_after: None,
            attributes: Vec::new(),
            as_of: Some(0),
            include_superseded: false,
            include_inactive: false,
            limit: 10,
            explain: false,
            collapse: Some(CanonicalCollapse { collapse_by: "doc_id".into(), max_per_group: 1 }),
            query_vector: None,
            property_predicates: Vec::new(),
            include_properties: false,
        };
        let canonical_json = serde_json::to_string(&canonical).unwrap();
        let page = vec![sample_hit(0, "river crossing")];
        let mut grouping = sample_grouping();
        // Inflate grouping metadata so mandatory response exceeds max_tokens=256 (1024 bytes).
        for i in 0..30 {
            grouping.stages.push(GroupingStageOut {
                stage: format!("stage_{i:02}"),
                considered: Some(100),
                retained: 10,
                resident_groups: 5,
                pruned: Some(90),
            });
        }
        let hooks = Hooks::default();
        let plan = SearchPlan::default();
        for structured in [false, true] {
            let input = GroupedShapeInput {
                store: "a",
                epoch: 1,
                validity_instant: 0,
                state: None,
                degradation: &[],
                max_tokens: 256,
                structured,
                canonical: &canonical,
                canonical_json: &canonical_json,
                offset: 0,
                total_hits: 1,
                page: &page,
                trace: None,
                grouping: &grouping,
                hosted: false,
                frozen_context: None,
                hints: &plan,
                request_id_json_bytes: Some(1),
                retained_bytes: 4096,
                canonical_bytes: 256,
                grouped_state_entry_bytes: Some(1024),
                hooks: &hooks,
            };
            let err = shape_grouped_page(&input).err().expect("must refuse low max_tokens");
            assert_eq!(err.code, "bad_argument");
            #[cfg(feature = "test-seams")]
            assert_eq!(
                hooks.seams.grouped_output_allocations(),
                0,
                "structured={structured}: must refuse BEFORE allocating owned output/DOM/text"
            );
        }
    }

    #[test]
    fn grouped_exact_cap_plus_one_request_id_refuses_before_output_allocation() {
        let canonical = CanonicalSearch {
            query: "river".into(),
            mode: "text",
            kind: None,
            source_type: None,
            status: None,
            created_after: None,
            attributes: Vec::new(),
            as_of: Some(0),
            include_superseded: false,
            include_inactive: false,
            limit: 10,
            explain: false,
            collapse: Some(CanonicalCollapse { collapse_by: "doc_id".into(), max_per_group: 1 }),
            query_vector: None,
            property_predicates: Vec::new(),
            include_properties: false,
        };
        let canonical_json = serde_json::to_string(&canonical).unwrap();
        let page = vec![sample_hit(0, "river")];
        let grouping = sample_grouping();
        let hooks = Hooks::default();
        let plan = SearchPlan::default();

        // Request ID of 3.5 MiB => F > 3.5 MiB => 3F + 3*min(F, 2MiB) > 16.5 MiB > 16 MiB!
        let input = GroupedShapeInput {
            store: "a",
            epoch: 1,
            validity_instant: 0,
            state: None,
            degradation: &[],
            max_tokens: 1_000_000,
            structured: true,
            canonical: &canonical,
            canonical_json: &canonical_json,
            offset: 0,
            total_hits: 1,
            page: &page,
            trace: None,
            grouping: &grouping,
            hosted: false,
            frozen_context: None,
            hints: &plan,
            request_id_json_bytes: Some(3_500_000),
            retained_bytes: 1024,
            canonical_bytes: 256,
            grouped_state_entry_bytes: Some(1024),
            hooks: &hooks,
        };
        let err = shape_grouped_page(&input).err().expect("oversized ID must refuse");
        assert_eq!(err.code, "bad_argument");
        #[cfg(feature = "test-seams")]
        assert_eq!(hooks.seams.grouped_output_allocations(), 0);
    }

    #[test]
    fn streaming_response_id_matches_materialized_handle_for_text_and_hybrid() {
        let page = vec![sample_hit(0, "a"), sample_hit(1, "b")];
        let cj = r#"{"query":"river"}"#;
        // Hybrid
        let records: Vec<_> = page.iter().map(|(h, c, _)| (h.reference.as_str(), c)).collect();
        let mem_h = serde_json::to_string(&records).unwrap();
        assert_eq!(
            streaming_response_id(3, "s", cj, 4, SearchMode::Hybrid, &page),
            shape::handle('r', 3, &["s", cj, "4", &mem_h])
        );
        // Text
        let mem_t =
            page.iter().map(|(h, _, _)| h.reference.as_str()).collect::<Vec<_>>().join("\n");
        assert_eq!(
            streaming_response_id(3, "s", cj, 4, SearchMode::Text, &page),
            shape::handle('r', 3, &["s", cj, "4", &mem_t])
        );
    }

    #[test]
    fn search_output_view_matches_owned_search_output_json_exactly() {
        use crate::output::{
            DriftLabel, Envelope, ExplanationOut, HintAction, HintReason, PerHitOut, SearchOutput,
            StateStatusWord,
        };
        let mut page = vec![sample_hit(0, "river crossing")];
        page[0].2 = Some(PerHitOut {
            reference: "l:doc:0".into(),
            arm: "text".into(),
            vector_rank: None,
            text_rank: Some(0),
            graph_rank: None,
            fused_score: 0.75,
            ce_score: None,
            blended: 0.75,
        });
        let grouping = sample_grouping();
        let state = StoreStateOut {
            status: StateStatusWord::Available,
            database_id: "0".repeat(32),
            generation: 4,
            nonce: "a".repeat(64),
            canonical_write_boundary: 7,
            projection_cursor: 7,
            drift: DriftLabel::Unchanged,
        };
        let trace = TraceOut {
            query_chars: 5,
            k: 100,
            rerank_depth: 0,
            pool_n: 0,
            alpha: 0.3,
            use_graph_arm: false,
            recency: false,
            embedder_id: String::new(),
            ce_active: false,
            vector_hits: 0,
            text_hits: 1,
            graph_hits: 0,
            dropped_edge_hits: 0,
            timings_ms: None,
            graph_frontier: None,
        };
        let degradation =
            vec![Degradation { arm: "vector".into(), reason: "embedder_absent".into() }];
        let hints = vec![Hint::new(HintAction::Search, HintReason::MoreResults)];
        let budget = Budget { max_tokens: 4000, used_tokens: 123, cut: false };

        let view = SearchOutputView {
            store: "s",
            epoch: 2,
            validity_instant: 1_900_000_000,
            state: Some(&state),
            degradation: &degradation,
            budget: Some(budget.clone()),
            mode: ModeWord::Hybrid,
            response_id: "r2-0000000000000000",
            results: HitsSliceView(&page),
            completeness: Completeness::LimitReached,
            continuation: Some("c2-1111111111111111"),
            continuation_exact: Some(false),
            frozen_context: Some("f2-2222222222222222"),
            explanation: Some(ExplanationView::Detail {
                trace: &trace,
                per_hit: PerHitSliceView(&page),
            }),
            grouping: &grouping,
            hints: &hints,
        };
        let view_json = serde_json::to_value(&view).unwrap();
        let owned = SearchOutput {
            envelope: Envelope {
                store: "s".into(),
                epoch: 2,
                validity_instant: 1_900_000_000,
                state: Some(state),
                degradation,
                budget,
            },
            mode: ModeWord::Hybrid,
            response_id: "r2-0000000000000000".into(),
            results: vec![page[0].0.clone()],
            completeness: Completeness::LimitReached,
            verdict: None,
            continuation: Some("c2-1111111111111111".into()),
            continuation_exact: Some(false),
            frozen_context: Some("f2-2222222222222222".into()),
            explanation: Some(ExplanationOut::Detail {
                trace,
                per_hit: vec![page[0].2.clone().unwrap()],
            }),
            grouping: Some(grouping),
            hints,
        };
        assert_eq!(view_json, serde_json::to_value(&owned).unwrap());
    }

    #[test]
    fn search_output_view_matches_owned_search_output_with_timings_and_graph_frontier() {
        use crate::output::{
            Envelope, ExplanationOut, GraphFrontierStatsOut, PerHitOut, QueryTimingsOut,
            SearchOutput,
        };
        let mut page = vec![sample_hit(0, "river crossing")];
        page[0].2 = Some(PerHitOut {
            reference: "l:doc:0".into(),
            arm: "text".into(),
            vector_rank: None,
            text_rank: Some(0),
            graph_rank: None,
            fused_score: 0.75,
            ce_score: None,
            blended: 0.75,
        });
        let grouping = sample_grouping();
        let trace = TraceOut {
            query_chars: 5,
            k: 100,
            rerank_depth: 0,
            pool_n: 0,
            alpha: 0.3,
            use_graph_arm: true,
            recency: false,
            embedder_id: String::new(),
            ce_active: false,
            vector_hits: 0,
            text_hits: 1,
            graph_hits: 2,
            dropped_edge_hits: 0,
            timings_ms: Some(QueryTimingsOut {
                embed_wait_ms: 0.1,
                embed_compute_ms: 0.2,
                fts_node_ms: 0.3,
                fts_edge_ms: 0.4,
                vec_phase1_bit_ms: 0.5,
                vec_phase2_f32_ms: 0.6,
                graph_arm_ms: 0.7,
                fusion_ms: 0.8,
                rerank_ms: 0.9,
                snapshot_wait_ms: 1.0,
                total_tx_ms: 5.5,
            }),
            graph_frontier: Some(GraphFrontierStatsOut {
                seeds_considered: 4,
                seeds_resolved: 2,
                frontier_nonempty: true,
                graph_candidates_emitted: 2,
                bound_reached: false,
            }),
        };
        let budget = Budget { max_tokens: 4000, used_tokens: 200, cut: false };
        let view = SearchOutputView {
            store: "s",
            epoch: 2,
            validity_instant: 1_900_000_000,
            state: None,
            degradation: &[],
            budget: Some(budget.clone()),
            mode: ModeWord::Hybrid,
            response_id: "r2-0000000000000000",
            results: HitsSliceView(&page),
            completeness: Completeness::Complete,
            continuation: None,
            continuation_exact: None,
            frozen_context: None,
            explanation: Some(ExplanationView::Detail {
                trace: &trace,
                per_hit: PerHitSliceView(&page),
            }),
            grouping: &grouping,
            hints: &[],
        };
        let view_str = serde_json::to_string(&view).unwrap();
        let owned = SearchOutput {
            envelope: Envelope {
                store: "s".into(),
                epoch: 2,
                validity_instant: 1_900_000_000,
                state: None,
                degradation: Vec::new(),
                budget,
            },
            mode: ModeWord::Hybrid,
            response_id: "r2-0000000000000000".into(),
            results: vec![page[0].0.clone()],
            completeness: Completeness::Complete,
            verdict: None,
            continuation: None,
            continuation_exact: None,
            frozen_context: None,
            explanation: Some(ExplanationOut::Detail {
                trace,
                per_hit: vec![page[0].2.clone().unwrap()],
            }),
            grouping: Some(grouping),
            hints: Vec::new(),
        };
        let owned_str = serde_json::to_string(&owned).unwrap();
        assert_eq!(view_str, owned_str);
        assert!(view_str.contains("\"timings_ms\":{"));
        assert!(view_str.contains("\"graph_frontier\":{"));
    }
}
