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
    pub(crate) contributions: Option<Vec<crate::evidence::EvidenceContributionV1>>,
    pub(crate) vector_cosines: Vec<Option<f64>>,
    pub(crate) vector_membership: [bool; 100],
    pub(crate) ledger: TextLedger,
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
    recency: bool,
    importance: bool,
    contributions: bool,
    explain: bool,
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
            explain,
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
    reweight(connection, &mut arena, recency, importance, contributions)?;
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
        contributions,
        explain,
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
        false,
        false,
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
    track_contributions: bool,
    explain: bool,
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
    ledger
        .reserve(
            selected_count
                * (std::mem::size_of::<crate::evidence::EvidenceContributionV1>()
                    + std::mem::size_of::<Option<f64>>()
                    + std::mem::size_of::<crate::CeHitObservation>()
                    + 512),
        )
        .map_err(SearchReaderError::Evidence)?;
    let mut contributions = track_contributions.then(|| Vec::with_capacity(selected_count));
    let mut vector_cosines = if explain { Vec::with_capacity(selected_count) } else { Vec::new() };
    let mut vector_membership = [false; 100];
    let mut hits = Vec::with_capacity(selected_count);
    let mut observations = ce_options
        .filter(|options| options.is_requested())
        .map(|options| ranking.receipt(rerank_depth, options.windows.is_some()));
    let mut sequence = super::witness::PhysicalSequence::new(selected_count)
        .map_err(SearchReaderError::Evidence)?;
    for (ordinal, slot) in selected[..selected_count].iter().enumerate() {
        let descriptor = arena
            .descriptor(*slot)
            .ok_or_else(|| SearchReaderError::Evidence(EngineError::Storage))?;
        sequence
            .push(
                ordinal,
                arena.scope_bytes(*slot).map_err(SearchReaderError::Evidence)?,
                descriptor.identity,
            )
            .map_err(SearchReaderError::Evidence)?;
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
        if let Some(contributions) = contributions.as_mut() {
            contributions.push(crate::evidence::EvidenceContributionV1 {
                schema_version: 1,
                vector_rank: descriptor.vector_rank.checked_sub(1).map(u32::from),
                text_rank: descriptor.text_rank.checked_sub(1).map(u32::from),
                graph_rank: None,
                fused_score: descriptor.fused_score,
                ce_score: descriptor.ce_score,
                blended_score: hit.score,
                importance: descriptor.importance,
                confidence: descriptor.confidence,
            });
        }
        if explain {
            vector_cosines.push(descriptor.vector_cosine);
        }
        vector_membership[hits.len()] = descriptor.vector_rank > 0;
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
        contributions,
        vector_cosines,
        vector_membership,
        ledger,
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
            sequence_witness: Some(sequence.finish().map_err(SearchReaderError::Evidence)?),
        },
    })
}

fn reweight(
    connection: &Connection,
    arena: &mut Arena,
    recency: bool,
    importance: bool,
    capture: bool,
) -> Result<(), SearchReaderError> {
    let mut order = [0u16; super::arena::SLOTS];
    let count = arena.order(&mut order);
    let mut min = u64::MAX;
    let mut max = 0;
    for slot in &order[..count] {
        let descriptor = arena
            .descriptor_mut(*slot)
            .ok_or(crate::EngineError::Storage)
            .map_err(SearchReaderError::Evidence)?;
        if descriptor.identity.class == 2 {
            descriptor.write_cursor = connection.query_row(
                "SELECT write_cursor FROM search_index WHERE rowid=?1",
                [descriptor.identity.locator],
                |row| row.get(0),
            )?;
        }
        min = min.min(descriptor.write_cursor);
        max = max.max(descriptor.write_cursor);
        if importance || capture {
            match descriptor.identity.class {
                0 => {
                    descriptor.importance = connection.query_row(
                        "SELECT importance FROM canonical_nodes WHERE write_cursor=?1",
                        [descriptor.identity.locator],
                        |row| row.get(0),
                    )?
                }
                1 => {
                    descriptor.confidence = connection.query_row(
                        "SELECT confidence FROM canonical_edges WHERE write_cursor=?1",
                        [descriptor.identity.locator],
                        |row| row.get(0),
                    )?
                }
                _ => {}
            }
        }
    }
    for slot in &order[..count] {
        let descriptor = arena.descriptor_mut(*slot).unwrap();
        let mut score = -descriptor.metric;
        if recency && max > min {
            score += 0.002 * (descriptor.write_cursor - min) as f64 / (max - min) as f64;
        }
        if importance {
            score *= descriptor.importance.unwrap_or(1.) * descriptor.confidence.unwrap_or(1.);
        }
        if !score.is_finite() {
            return Err(SearchReaderError::Evidence(crate::EngineError::Storage));
        }
        descriptor.metric = -score;
        descriptor.fused_score = score;
    }
    Ok(())
}
