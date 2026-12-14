use std::io::{self, Write};
use std::mem::size_of;

use fathomdb_engine::{EngineError, EvidenceSearchResultV1, PropertyValue, SearchResult};
use serde::Serialize;

pub(crate) const LIMIT: usize = 16 * 1024 * 1024;
/// Proved allocation-capacity upper bound for `EvidenceRefV1` (matches engine `TOKEN_MAX_BYTES`).
pub(crate) const EVIDENCE_REF_TOKEN_MAX_BYTES: usize = 2_048;

#[cfg(test)]
thread_local! {
    static ENCODE_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn encode_entries() -> usize {
    ENCODE_ENTRIES.get()
}

fn refused() -> EngineError {
    EngineError::InvalidArgument {
        msg: "grouped binding output exceeds controlled 16MiB envelope".into(),
    }
}

struct Counter {
    count: usize,
    limit: usize,
}
impl Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let next = self
            .count
            .checked_add(bytes.len())
            .filter(|next| *next <= self.limit)
            .ok_or_else(|| io::Error::other("grouped JSON limit"))?;
        self.count = next;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn count_json<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<usize, EngineError> {
    let mut writer = Counter { count: 0, limit };
    serde_json::to_writer(&mut writer, value).map_err(|_| refused())?;
    Ok(writer.count)
}

struct Output {
    bytes: Vec<u8>,
    limit: usize,
}
impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.bytes.len().checked_add(bytes.len()).is_none_or(|next| next > self.limit) {
            return Err(io::Error::other("grouped JSON limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn encode_json<T: Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<String, EngineError> {
    let length = count_json(value, limit)?;
    #[cfg(test)]
    ENCODE_ENTRIES.set(ENCODE_ENTRIES.get() + 1);
    let mut writer = Output { bytes: Vec::with_capacity(length), limit: length };
    serde_json::to_writer(&mut writer, value).map_err(|_| refused())?;
    String::from_utf8(writer.bytes).map_err(|_| refused())
}

struct Plan {
    peak: usize,
}
impl Plan {
    fn add(&mut self, bytes: usize) -> Result<(), EngineError> {
        self.peak =
            self.peak.checked_add(bytes).filter(|next| *next <= LIMIT).ok_or_else(refused)?;
        Ok(())
    }
    fn repeated(&mut self, count: usize, bytes: usize) -> Result<(), EngineError> {
        self.add(count.checked_mul(bytes).ok_or_else(refused)?)
    }
    fn text(&mut self, text: &str, capacity: usize) -> Result<(), EngineError> {
        // One original UTF-8 allocation, native/getter copies, and the larger Python
        // scalar+UTF-8-cache representation; JS UTF-16 is covered by this upper bound.
        self.add(capacity)?;
        self.repeated(text.len(), 7)?;
        self.add(5 * 256)
    }
    fn string(&mut self, text: &String) -> Result<(), EngineError> {
        self.text(text, text.capacity())
    }
    fn vector<T>(&mut self, values: &Vec<T>) -> Result<(), EngineError> {
        // Original capacity plus native/getter carriers, host list slots and typed objects.
        self.repeated(values.capacity(), size_of::<T>())?;
        self.repeated(values.len(), 3 * size_of::<T>() + 1024)
    }
    fn json<T: Serialize>(&mut self, value: &T) -> Result<(), EngineError> {
        let length = count_json(value, LIMIT)?;
        // Encoded native/getter/host text, parsed DOM and typed mapping coexist.
        self.repeated(length, 16)
    }
}

fn plan_search(result: &SearchResult) -> Result<Plan, EngineError> {
    let mut plan = Plan { peak: 64 * 1024 + size_of::<SearchResult>() };
    plan.vector(&result.results)?;
    for hit in &result.results {
        plan.string(&hit.id.value)?;
        plan.string(&hit.kind)?;
        plan.string(&hit.body)?;
        if let Some(source) = &hit.source_id {
            plan.string(source)?;
        }
        if let Some(properties) = &hit.properties {
            // BTree nodes, map entries, native tagged-property carriers and host map slots.
            plan.repeated(properties.len(), 2048)?;
            for (key, value) in properties {
                plan.string(key)?;
                if let PropertyValue::String(value) = value {
                    plan.string(value)?;
                }
            }
        }
    }
    plan.vector(&result.degradations)?;
    if let Some(hints) = &result.hints {
        plan.vector(hints)?;
    }
    if let Some(explain) = &result.explanation {
        plan.string(&explain.correlation_id)?;
        plan.string(&explain.trace.embedder_id)?;
        plan.string(&explain.trace.stop_words_sha256)?;
        plan.vector(&explain.per_hit)?;
        for hit in &explain.per_hit {
            plan.vector(&hit.structural.degradation_codes)?;
        }
    }
    if let Some(snippets) = &result.snippets {
        plan.vector(snippets)?;
        for snippet in snippets {
            plan.string(&snippet.text)?;
            plan.vector(&snippet.windows)?;
            plan.vector(&snippet.spans)?;
            plan.vector(&snippet.highlights)?;
        }
    }
    if let Some(receipt) = &result.ce_observations {
        plan.string(&receipt.policy_id)?;
        plan.vector(&receipt.per_hit)?;
        plan.vector(&receipt.pools)?;
        for hit in &receipt.per_hit {
            plan.string(&hit.record_id)?;
            plan.string(&hit.record_version)?;
            plan.string(&hit.entity_class)?;
            if let Some(span) = &hit.winner_span {
                plan.string(&span.body_sha256)?;
            }
        }
        plan.json(receipt)?;
    }
    if let Some(receipt) = &result.grouping {
        plan.string(&receipt.policy_id)?;
        plan.vector(&receipt.sources)?;
        plan.vector(&receipt.stages)?;
        for source in &receipt.sources {
            plan.string(&source.source)?;
            plan.string(&source.stop_reason)?;
        }
        for stage in &receipt.stages {
            plan.string(&stage.stage)?;
        }
        plan.json(receipt)?;
    }
    Ok(plan)
}

fn plan_evidence(result: &EvidenceSearchResultV1) -> Result<Plan, EngineError> {
    let mut plan = plan_search(&result.search_result)?;
    plan.vector(&result.evidence)?;
    for entry in &result.evidence {
        plan.string(&entry.artifact_revision_id)?;
        let token = entry.evidence_ref.as_str();
        plan.text(token, token.len().max(EVIDENCE_REF_TOKEN_MAX_BYTES))?;
    }
    Ok(plan)
}

pub(crate) fn admit_search(result: &SearchResult) -> Result<(), EngineError> {
    if result.grouping.is_none() {
        return Ok(());
    }
    plan_search(result).map(|_| ())
}

pub(crate) fn admit_evidence(result: &EvidenceSearchResultV1) -> Result<(), EngineError> {
    if result.search_result.grouping.is_none() {
        return Ok(());
    }
    plan_evidence(result).map(|_| ())
}

#[cfg(test)]
pub(crate) fn plan_search_peak(result: &SearchResult) -> Result<usize, EngineError> {
    plan_search(result).map(|plan| plan.peak)
}

#[cfg(test)]
pub(crate) fn plan_evidence_peak(result: &EvidenceSearchResultV1) -> Result<usize, EngineError> {
    plan_evidence(result).map(|plan| plan.peak)
}

#[cfg(test)]
pub(crate) fn checked_plan_overflow_for_test() -> Result<(), EngineError> {
    let mut plan = Plan { peak: LIMIT };
    if plan.add(1).is_ok() {
        return Ok(());
    }
    if plan.add(usize::MAX).is_ok() {
        return Ok(());
    }
    plan.repeated(usize::MAX, 2)
}
