use rusqlite::Connection;

use super::arena::{Arena, SLOTS};
use super::hydrate::{hydrate, TextLedger};
use super::keys::Declarations;
use super::sources::{body_sources, LexicalInput};
use super::CollapseOptions;
use crate::fusion::FusionHit;
use crate::search::SearchReaderError;
use crate::{CeSearchOptions, EngineError, GroupingDiagnostics, GroupingStageDiagnostics};

pub(crate) struct GroupedOutput {
    pub(crate) hits: Vec<FusionHit>,
    pub(crate) grouping: GroupingDiagnostics,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    connection: &Connection,
    input: &LexicalInput<'_>,
    declarations: &Declarations,
    query_vector: Option<&[f32]>,
    limit: usize,
    rerank_depth: usize,
    _pool_n: usize,
    _alpha: f64,
    _ce_options: Option<&CeSearchOptions>,
) -> Result<GroupedOutput, SearchReaderError> {
    let options: &CollapseOptions = input.options;
    let mut arena = Arena::new(options.max_per_group).map_err(SearchReaderError::Evidence)?;
    let mut sources = Vec::with_capacity(4);
    let mut stages = Vec::with_capacity(11);
    if query_vector.is_some() {
        return Err(SearchReaderError::Evidence(EngineError::Vector));
    }
    body_sources(connection, input, declarations, &mut arena, &mut sources, &mut stages)?;
    let text_before = arena.live_descriptors();
    arena.merge_text().map_err(SearchReaderError::Evidence)?;
    let text = arena.records(3).count();
    stages.push(GroupingStageDiagnostics {
        stage: "text_merge".into(),
        considered: Some(text_before as u64),
        retained: text as u32,
        resident_groups: arena.source_groups(3) as u32,
        pruned: Some((text_before - text) as u64),
    });
    let fused_before = arena.live_descriptors();
    arena.fuse().map_err(SearchReaderError::Evidence)?;
    let fused = arena.live_descriptors();
    stages.push(GroupingStageDiagnostics {
        stage: "fusion".into(),
        considered: Some(fused_before as u64),
        retained: fused as u32,
        resident_groups: arena.live_groups() as u32,
        pruned: Some((fused_before - fused) as u64),
    });
    if rerank_depth > 0 {
        return Err(SearchReaderError::Evidence(EngineError::Vector));
    }
    let mut order = [0u16; SLOTS];
    let count = arena.order(&mut order);
    let mut selected = [0u16; 100];
    let mut selected_count = 0;
    let mut groups = 0;
    for slot in &order[..count] {
        let siblings =
            selected[..selected_count].iter().filter(|old| arena.same_group(**old, *slot)).count();
        if siblings >= options.max_per_group as usize {
            continue;
        }
        if selected_count == limit {
            break;
        }
        selected[selected_count] = *slot;
        selected_count += 1;
        if siblings == 0 {
            groups += 1;
        }
    }
    let mut ledger = TextLedger::new();
    ledger
        .reserve(
            selected_count
                .checked_mul(std::mem::size_of::<FusionHit>())
                .ok_or_else(|| SearchReaderError::Evidence(super::bound_error()))?,
        )
        .map_err(SearchReaderError::Evidence)?;
    let mut hits = Vec::with_capacity(selected_count);
    for slot in &selected[..selected_count] {
        let descriptor = arena
            .descriptor(*slot)
            .ok_or_else(|| SearchReaderError::Evidence(EngineError::Storage))?;
        let hit =
            hydrate(connection, descriptor, &mut ledger).map_err(SearchReaderError::Evidence)?;
        arena.remove(*slot as usize);
        hits.push(hit);
    }
    stages.push(GroupingStageDiagnostics {
        stage: "output".into(),
        considered: Some(count as u64),
        retained: selected_count as u32,
        resident_groups: groups,
        pruned: Some((count - selected_count) as u64),
    });
    let complete = sources.iter().all(|source| source.domain_complete);
    let pruned = stages.iter().any(|stage| stage.pruned.is_some_and(|pruned| pruned > 0));
    Ok(GroupedOutput {
        hits,
        grouping: GroupingDiagnostics {
            schema_version: 1,
            policy_id: "grouped_v1".into(),
            max_per_group: options.max_per_group,
            sources,
            stages,
            returned_rows: selected_count as u32,
            returned_groups: groups,
            selection_pruned: Some(pruned),
            source_domains_complete: complete,
        },
    })
}
