use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::arena::{Arena, Descriptor, SLOTS};
use super::bound_error;
use super::hydrate::TextLedger;
use crate::fusion::FusionHit;
use crate::{
    CeHitObservation, CeObservations, CeScoreStatus, CeSearchOptions, CeWinnerSpan, EngineError,
    GroupingStageDiagnostics,
};

pub(crate) struct Ranking {
    pub(crate) order: [u16; SLOTS],
    pub(crate) count: usize,
    slots: [u16; 160],
    bodies: [Option<String>; 160],
    admitted: usize,
    scores: Option<crate::rerank::grouped::Scores>,
}

impl Ranking {
    pub(crate) fn new(arena: &Arena) -> Self {
        let mut order = [0; SLOTS];
        let count = arena.order(&mut order);
        Self {
            order,
            count,
            slots: [0; 160],
            bodies: std::array::from_fn(|_| None),
            admitted: 0,
            scores: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply(
        &mut self,
        connection: &Connection,
        query: &str,
        arena: &mut Arena,
        depth: usize,
        pool_n: usize,
        alpha: f64,
        options: Option<&CeSearchOptions>,
        ledger: &mut TextLedger,
        stages: &mut Vec<GroupingStageDiagnostics>,
    ) -> Result<(), EngineError> {
        if let Some(windows) = options.and_then(|options| options.windows.as_ref()) {
            windows.validate()?;
            if query.len() > 4096
                || (depth > 0
                    && pool_n > 0
                    && pool_n.min(self.count) > windows.max_total_pairs as usize)
            {
                return Err(bound_error());
            }
        }
        if depth == 0 || pool_n == 0 || self.count == 0 {
            return Ok(());
        }
        let n = pool_n.min(self.count);
        if n > 160 {
            return Err(bound_error());
        }
        let mut diverse = self.order;
        diverse[..self.count].sort_unstable_by(|a, b| {
            let layer = |slot| {
                self.order[..self.count]
                    .iter()
                    .take_while(|other| **other != slot)
                    .filter(|other| arena.same_group(**other, slot))
                    .count()
            };
            layer(*a).cmp(&layer(*b)).then_with(|| {
                let position =
                    |slot| self.order[..self.count].iter().position(|old| *old == slot).unwrap();
                position(*a).cmp(&position(*b))
            })
        });
        self.slots[..n].copy_from_slice(&diverse[..n]);
        // Admission membership is fixed once, then returned to its original fused order.
        self.slots[..n].sort_unstable_by_key(|slot| {
            self.order[..self.count].iter().position(|old| old == slot).unwrap()
        });
        self.admitted = n;
        for (index, slot) in self.slots[..n].iter().enumerate() {
            let descriptor = arena.descriptor(*slot).ok_or(EngineError::Storage)?;
            let sql = match descriptor.identity.class {
                0 => "SELECT body FROM canonical_nodes WHERE write_cursor=?1",
                1 => "SELECT body FROM canonical_edges WHERE write_cursor=?1",
                2 => "SELECT body FROM search_index WHERE rowid=?1",
                _ => return Err(EngineError::Storage),
            };
            self.bodies[index] = Some(
                connection
                    .query_row(sql, [descriptor.identity.locator], |row| {
                        let body = row.get_ref(0)?.as_str()?;
                        Ok((|| {
                            if options.and_then(|options| options.windows.as_ref()).is_some()
                                && body.len() > 65536
                            {
                                return Err(bound_error());
                            }
                            ledger.reserve(body.len())?;
                            Ok(body.to_owned())
                        })())
                    })
                    .map_err(|_| EngineError::Storage)??,
            );
        }
        let bodies: Vec<&str> =
            self.bodies[..n].iter().map(|body| body.as_deref().unwrap()).collect();
        let mut scores = crate::rerank::grouped::score(
            query,
            &bodies,
            options.and_then(|options| options.windows.as_ref()),
        )?;
        stages.push(GroupingStageDiagnostics {
            stage: "ce_admission".into(),
            considered: Some(self.count as u64),
            retained: n as u32,
            resident_groups: self.slots[..n]
                .iter()
                .enumerate()
                .filter(|(index, slot)| {
                    !self.slots[..*index].iter().any(|old| arena.same_group(*old, **slot))
                })
                .count() as u32,
            pruned: Some((self.count - n) as u64),
        });
        for slot in &self.slots[..n] {
            arena.descriptor_mut(*slot).ok_or(EngineError::Storage)?.ce_status =
                Some(CeScoreStatus::ModelUnavailable);
        }
        if let Some(values) = scores.values.take() {
            let min = self.slots[..n]
                .iter()
                .map(|slot| -arena.descriptor(*slot).unwrap().metric)
                .fold(f64::INFINITY, f64::min);
            let max = self.slots[..n]
                .iter()
                .map(|slot| -arena.descriptor(*slot).unwrap().metric)
                .fold(f64::NEG_INFINITY, f64::max);
            let alpha = if alpha.is_finite() { alpha.clamp(0., 1.) } else { 0.3 };
            for (slot, score) in self.slots[..n].iter().zip(values) {
                let descriptor = arena.descriptor_mut(*slot).ok_or(EngineError::Storage)?;
                let norm = if max > min { (-descriptor.metric - min) / (max - min) } else { 1. };
                descriptor.metric = -(alpha * score.ce_score + (1. - alpha) * norm);
                descriptor.raw_logit = score.raw_logit;
                descriptor.ce_score = Some(score.ce_score);
                descriptor.ce_status = Some(score.status);
                descriptor.winner_span =
                    score.winner_span.map(|span| (span.start_byte, span.end_byte));
            }
            let mut head = self.slots;
            head[..n].sort_unstable_by(|a, b| arena.compare_ce(*a, *b));
            let mut next = [0u16; SLOTS];
            next[..n].copy_from_slice(&head[..n]);
            let mut count = n;
            for slot in &self.order[..self.count] {
                if !self.slots[..n].contains(slot) {
                    next[count] = *slot;
                    count += 1;
                }
            }
            self.order = next;
        }
        self.scores = Some(scores);
        Ok(())
    }
    pub(crate) fn take_body(&mut self, slot: u16) -> Option<String> {
        let index = self.slots[..self.admitted].iter().position(|old| *old == slot)?;
        self.bodies[index].take()
    }
    pub(crate) fn receipt(&self, depth: usize, windows: bool) -> CeObservations {
        let scores = self.scores.as_ref();
        CeObservations {
            schema_version: 1,
            policy_id: if windows { "uniform_original_utf8_v1" } else { "head_v1" }.into(),
            rerank_enabled: depth > 0,
            per_hit: Vec::new(),
            pools: scores.map(|scores| vec![scores.pool.clone()]).unwrap_or_default(),
            unique_pairs_attempted: scores.map_or(0, |scores| scores.pairs),
            scorer_batch_calls: scores.map_or(0, |scores| scores.batches),
            scorer_pair_calls: scores.map_or(0, |scores| scores.pair_calls),
            reserved_pairs: scores.map_or(0, |scores| scores.reserved),
            complete: depth > 0 && scores.is_some_and(|scores| scores.pool.complete),
        }
    }
}

pub(crate) fn observation(
    descriptor: Descriptor,
    hit: &FusionHit,
    index: usize,
    depth: usize,
) -> CeHitObservation {
    let class = match descriptor.identity.class {
        0 => "node",
        1 => "edge",
        _ => "ownerless_node_fts",
    };
    CeHitObservation {
        result_index: index as u32,
        record_id: hit.id.to_prefixed(),
        record_version: format!("{class}:{}", descriptor.identity.locator),
        entity_class: class.into(),
        raw_logit: descriptor.raw_logit,
        ce_score: descriptor.ce_score,
        status: if depth == 0 {
            CeScoreStatus::Disabled
        } else {
            descriptor.ce_status.unwrap_or(CeScoreStatus::OutOfPool)
        },
        winner_span: descriptor.winner_span.map(|(start_byte, end_byte)| CeWinnerSpan {
            start_byte,
            end_byte,
            body_sha256: crate::identity::hex_encode(&Sha256::digest(hit.body.as_bytes())),
        }),
    }
}
