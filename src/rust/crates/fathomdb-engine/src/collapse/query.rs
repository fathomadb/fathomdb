use rusqlite::Connection;

use super::arena::Arena;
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
    pub(crate) observations: Option<crate::CeObservations>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    connection: &Connection,
    input: &LexicalInput<'_>,
    declarations: &Declarations,
    raw_query: &str,
    query_vector: Option<&[f32]>,
    limit: usize,
    rerank_depth: usize,
    pool_n: usize,
    alpha: f64,
    ce_options: Option<&CeSearchOptions>,
) -> Result<GroupedOutput, SearchReaderError> {
    let options: &CollapseOptions = input.options;
    let mut arena = Arena::new(options.max_per_group).map_err(SearchReaderError::Evidence)?;
    let mut sources = Vec::with_capacity(4);
    let mut stages = Vec::with_capacity(11);
    if let Some(vector) = query_vector {
        crate::packed_vector::grouped::collect(
            connection,
            input,
            declarations,
            &mut arena,
            vector,
            &mut sources,
            &mut stages,
            false,
        )?;
    }
    body_sources(connection, input, declarations, &mut arena, &mut sources, &mut stages)?;
    let text_before = arena.records(1).count() + arena.records(2).count();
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
    let mut ledger = TextLedger::new();
    let mut ranking = super::ce::Ranking::new(&arena);
    ranking
        .apply(
            connection,
            raw_query,
            &mut arena,
            rerank_depth,
            pool_n,
            alpha,
            ce_options,
            &mut ledger,
            &mut stages,
        )
        .map_err(SearchReaderError::Evidence)?;
    finish_ranked(
        connection,
        arena,
        options,
        limit,
        sources,
        stages,
        query_vector.is_some(),
        ranking,
        ledger,
        rerank_depth,
        ce_options,
    )
}

pub(crate) fn finish(
    connection: &Connection,
    arena: Arena,
    options: &CollapseOptions,
    limit: usize,
    sources: Vec<crate::GroupingSourceDiagnostics>,
    stages: Vec<GroupingStageDiagnostics>,
    vector_active: bool,
) -> Result<GroupedOutput, SearchReaderError> {
    let ranking = super::ce::Ranking::new(&arena);
    finish_ranked(
        connection,
        arena,
        options,
        limit,
        sources,
        stages,
        vector_active,
        ranking,
        TextLedger::new(),
        0,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_ranked(
    connection: &Connection,
    mut arena: Arena,
    options: &CollapseOptions,
    limit: usize,
    sources: Vec<crate::GroupingSourceDiagnostics>,
    mut stages: Vec<GroupingStageDiagnostics>,
    vector_active: bool,
    mut ranking: super::ce::Ranking,
    mut ledger: TextLedger,
    rerank_depth: usize,
    ce_options: Option<&CeSearchOptions>,
) -> Result<GroupedOutput, SearchReaderError> {
    if !(1..=100).contains(&limit) {
        return Err(SearchReaderError::Evidence(super::bound_error()));
    }
    let count = ranking.count;
    let mut selected = [0u16; 100];
    let mut selected_count = 0;
    let mut groups = 0;
    for slot in &ranking.order[..count] {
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
    ledger
        .reserve(
            selected_count
                .checked_mul(std::mem::size_of::<FusionHit>())
                .ok_or_else(|| SearchReaderError::Evidence(super::bound_error()))?,
        )
        .map_err(SearchReaderError::Evidence)?;
    let mut hits = Vec::with_capacity(selected_count);
    let mut observations = ce_options
        .filter(|options| options.is_requested())
        .map(|options| ranking.receipt(rerank_depth, options.windows.is_some()));
    for slot in &selected[..selected_count] {
        let descriptor = arena
            .descriptor(*slot)
            .ok_or_else(|| SearchReaderError::Evidence(EngineError::Storage))?;
        let hit = hydrate(connection, descriptor, &mut ledger, ranking.take_body(*slot))
            .map_err(SearchReaderError::Evidence)?;
        if let Some(observations) = observations.as_mut() {
            observations.per_hit.push(super::ce::observation(
                descriptor,
                &hit,
                hits.len(),
                rerank_depth,
            ));
        }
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
        observations,
        grouping: GroupingDiagnostics {
            schema_version: 1,
            policy_id: "grouped_v1".into(),
            max_per_group: options.max_per_group,
            sources,
            stages,
            returned_rows: selected_count as u32,
            returned_groups: groups,
            selection_pruned: if vector_active { None } else { Some(pruned) },
            source_domains_complete: complete,
        },
    })
}
