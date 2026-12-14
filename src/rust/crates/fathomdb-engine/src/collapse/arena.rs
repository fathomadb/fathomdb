use std::cmp::Ordering;

use super::bound_error;
use crate::{EngineError, PropertyValue};

pub(crate) const SLOTS: usize = 1024;
const SOURCE_SLOTS: usize = 256;
const KEY_BYTES: usize = 1_048_576;

#[derive(Clone, Copy)]
pub(crate) enum ScalarRef<'a> {
    String(&'a str),
    Int(i64),
    Float(f64),
    Bool(bool),
}
impl<'a> From<&'a PropertyValue> for ScalarRef<'a> {
    fn from(value: &'a PropertyValue) -> Self {
        match value {
            PropertyValue::String(value) => Self::String(value),
            PropertyValue::Int(value) => Self::Int(*value),
            PropertyValue::Float(value) => Self::Float(*value),
            PropertyValue::Bool(value) => Self::Bool(*value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PhysicalIdentity {
    pub(crate) class: u8,
    pub(crate) locator: i64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Descriptor {
    pub(crate) identity: PhysicalIdentity,
    pub(crate) metric: f64,
    pub(crate) fused_score: f64,
    pub(crate) write_cursor: u64,
    pub(crate) importance: Option<f64>,
    pub(crate) confidence: Option<f64>,
    pub(crate) vector_rank: u16,
    pub(crate) text_rank: u16,
    pub(crate) vector_cosine: Option<f64>,
    pub(crate) ce_status: Option<crate::CeScoreStatus>,
    pub(crate) raw_logit: Option<f64>,
    pub(crate) ce_score: Option<f64>,
    pub(crate) winner_span: Option<(u32, u32)>,
    key: u16,
    layer: u16,
}

const _: () = assert!(std::mem::size_of::<Descriptor>() <= 256);

struct InternedKey {
    bytes: Vec<u8>,
    refs: u16,
}

pub(crate) struct Arena {
    slots: Box<[Option<Descriptor>; SLOTS]>,
    keys: Box<[Option<InternedKey>; SLOTS]>,
    key_bytes: usize,
    m: u16,
}

impl Arena {
    pub(crate) fn new(max_per_group: u32) -> Result<Self, EngineError> {
        if !(1..=100).contains(&max_per_group) {
            return Err(bound_error());
        }
        Ok(Self {
            slots: {
                let mut slots = Vec::with_capacity(SLOTS);
                slots.resize_with(SLOTS, || None);
                slots.into_boxed_slice().try_into().map_err(|_| bound_error())?
            },
            keys: {
                let mut keys = Vec::with_capacity(SLOTS);
                keys.resize_with(SLOTS, || None);
                keys.into_boxed_slice().try_into().map_err(|_| bound_error())?
            },
            key_bytes: 0,
            m: max_per_group.max(2) as u16,
        })
    }

    #[cfg(test)]
    pub(crate) fn offer(
        &mut self,
        source: usize,
        capacity: usize,
        identity: PhysicalIdentity,
        scope: &str,
        value: Option<&PropertyValue>,
        metric: f64,
    ) -> Result<bool, EngineError> {
        self.offer_scalar(source, capacity, identity, scope, value.map(ScalarRef::from), metric)
    }

    pub(crate) fn offer_scalar(
        &mut self,
        source: usize,
        capacity: usize,
        identity: PhysicalIdentity,
        scope: &str,
        value: Option<ScalarRef<'_>>,
        metric: f64,
    ) -> Result<bool, EngineError> {
        if source >= 4 || capacity == 0 || capacity > SOURCE_SLOTS || !metric.is_finite() {
            return Err(bound_error());
        }
        let mut incoming = [0u8; 4096];
        let len = encode_key(&mut incoming, scope, identity, value)?;
        self.offer_encoded(source, capacity, identity, &incoming[..len], metric)
    }

    fn offer_encoded(
        &mut self,
        source: usize,
        capacity: usize,
        identity: PhysicalIdentity,
        bytes: &[u8],
        metric: f64,
    ) -> Result<bool, EngineError> {
        let len = bytes.len();
        let group =
            self.keys.iter().position(|key| key.as_ref().is_some_and(|key| key.bytes == bytes));
        let start = source * SOURCE_SLOTS;
        let end = start + capacity;
        if let Some(index) =
            (start..end).find(|index| self.slots[*index].is_some_and(|d| d.identity == identity))
        {
            let old = self.slots[index].unwrap();
            if Some(old.key as usize) != group {
                return Err(EngineError::Storage);
            }
            if metric.total_cmp(&old.metric) != Ordering::Less {
                return Ok(false);
            }
            self.slots[index].as_mut().unwrap().metric = metric;
            self.relayer(start, end, old.key);
            return Ok(true);
        }
        let layer = 1
            + (start..end)
                .filter(|index| {
                    self.slots[*index].is_some_and(|d| {
                        Some(d.key as usize) == group
                            && stage_cmp(d.metric, d.identity, metric, identity).is_lt()
                    })
                })
                .count() as u16;
        if layer > self.m {
            return Ok(false);
        }
        let count = (start..end).filter(|index| self.slots[*index].is_some()).count();
        let mut victim = None;
        let mut worst_layer = layer;
        let mut worst_metric = metric;
        let mut worst_identity = identity;
        let mut worst_key = None;
        let mut incoming_loses = true;
        for index in start..end {
            if let Some(d) = self.slots[index] {
                let effective_layer =
                    d.layer + u16::from(Some(d.key as usize) == group && d.layer >= layer);
                let order = effective_layer
                    .cmp(&worst_layer)
                    .then_with(|| d.metric.total_cmp(&worst_metric))
                    .then_with(|| {
                        let d_scope = scope_of(&self.keys[d.key as usize].as_ref().unwrap().bytes);
                        let worst_scope = worst_key
                            .map(|key: u16| {
                                scope_of(&self.keys[key as usize].as_ref().unwrap().bytes)
                            })
                            .unwrap_or(scope_of(bytes));
                        d_scope.cmp(worst_scope)
                    })
                    .then_with(|| d.identity.cmp(&worst_identity));
                if order.is_gt() {
                    worst_layer = effective_layer;
                    worst_metric = d.metric;
                    worst_identity = d.identity;
                    worst_key = Some(d.key);
                    victim = Some(index);
                    incoming_loses = false;
                }
            }
        }
        let needs_eviction = count == capacity || worst_layer > self.m;
        if needs_eviction && incoming_loses {
            return Ok(false);
        }
        if !needs_eviction {
            victim = None;
        }
        let freed_key_bytes = victim
            .and_then(|index| self.slots[index])
            .and_then(|d| {
                self.keys[d.key as usize]
                    .as_ref()
                    .filter(|key| key.refs == 1)
                    .map(|key| key.bytes.capacity())
            })
            .unwrap_or(0);
        let new_key_bytes = if group.is_none() { len } else { 0 };
        if self.key_bytes - freed_key_bytes + new_key_bytes > KEY_BYTES {
            return Err(bound_error());
        }
        if let Some(index) = victim {
            self.remove(index);
        }
        let key = match group.filter(|group| self.keys[*group].is_some()) {
            Some(group) => group,
            None => {
                let index = self.keys.iter().position(Option::is_none).ok_or_else(bound_error)?;
                let mut key = Vec::with_capacity(len);
                key.extend_from_slice(bytes);
                self.key_bytes += key.capacity();
                self.keys[index] = Some(InternedKey { bytes: key, refs: 0 });
                index
            }
        };
        for index in start..end {
            if let Some(d) = self.slots[index].as_mut() {
                if d.key as usize == key && d.layer >= layer {
                    d.layer += 1;
                }
            }
        }
        let index =
            (start..end).find(|index| self.slots[*index].is_none()).ok_or_else(bound_error)?;
        self.slots[index] = Some(Descriptor {
            identity,
            metric,
            fused_score: -metric,
            write_cursor: if identity.class == 2 { 0 } else { identity.locator as u64 },
            importance: None,
            confidence: None,
            key: key as u16,
            layer,
            vector_rank: 0,
            text_rank: 0,
            vector_cosine: None,
            ce_status: None,
            raw_logit: None,
            ce_score: None,
            winner_span: None,
        });
        self.keys[key].as_mut().unwrap().refs += 1;
        Ok(true)
    }

    fn relayer(&mut self, start: usize, end: usize, key: u16) {
        for index in start..end {
            if let Some(d) = self.slots[index].filter(|d| d.key == key) {
                let rank = 1
                    + (start..end)
                        .filter(|other| {
                            self.slots[*other].is_some_and(|o| {
                                o.key == key
                                    && stage_cmp(o.metric, o.identity, d.metric, d.identity).is_lt()
                            })
                        })
                        .count();
                self.slots[index].as_mut().unwrap().layer = rank as u16;
            }
        }
    }

    pub(crate) fn remove(&mut self, index: usize) {
        if let Some(d) = self.slots[index].take() {
            let key = self.keys[d.key as usize].as_mut().unwrap();
            key.refs -= 1;
            if key.refs == 0 {
                self.key_bytes -= key.bytes.capacity();
                self.keys[d.key as usize] = None;
            }
        }
    }

    pub(crate) fn sort_source(&mut self, source: usize) {
        let start = source * SOURCE_SLOTS;
        let keys = &self.keys;
        self.slots[start..start + SOURCE_SLOTS].sort_unstable_by(|a, b| match (a, b) {
            (Some(a), Some(b)) => a
                .metric
                .total_cmp(&b.metric)
                .then_with(|| {
                    scope_of(&keys[a.key as usize].as_ref().unwrap().bytes)
                        .cmp(scope_of(&keys[b.key as usize].as_ref().unwrap().bytes))
                })
                .then_with(|| a.identity.cmp(&b.identity)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        });
    }

    pub(crate) fn records(&self, source: usize) -> impl Iterator<Item = &Descriptor> {
        self.slots[source * SOURCE_SLOTS..(source + 1) * SOURCE_SLOTS]
            .iter()
            .filter_map(Option::as_ref)
    }

    pub(crate) fn set_vector_metric(
        &mut self,
        index: u16,
        metric: f64,
        cosine: Option<f64>,
    ) -> Result<(), EngineError> {
        if !metric.is_finite() {
            return Err(bound_error());
        }
        let descriptor = self.slots[index as usize].as_mut().ok_or(EngineError::Storage)?;
        descriptor.metric = metric;
        descriptor.vector_cosine = cosine;
        let key = descriptor.key;
        let start = (index as usize / SOURCE_SLOTS) * SOURCE_SLOTS;
        self.relayer(start, start + SOURCE_SLOTS, key);
        Ok(())
    }
    pub(crate) fn scope_bytes(&self, slot: u16) -> Result<&[u8], EngineError> {
        let descriptor = self.descriptor(slot).ok_or(EngineError::Storage)?;
        let key = self.keys[descriptor.key as usize].as_ref().ok_or(EngineError::Storage)?;
        Ok(scope_of(&key.bytes))
    }

    pub(crate) fn descriptor_mut(&mut self, slot: u16) -> Option<&mut Descriptor> {
        self.slots.get_mut(slot as usize)?.as_mut()
    }

    pub(crate) fn descriptor(&self, index: u16) -> Option<Descriptor> {
        self.slots.get(index as usize).copied().flatten()
    }

    fn compare_indices(&self, a: usize, b: usize) -> Ordering {
        let a = self.slots[a].unwrap();
        let b = self.slots[b].unwrap();
        a.metric
            .total_cmp(&b.metric)
            .then_with(|| (b.vector_rank > 0).cmp(&(a.vector_rank > 0)))
            .then_with(|| {
                scope_of(&self.keys[a.key as usize].as_ref().unwrap().bytes)
                    .cmp(scope_of(&self.keys[b.key as usize].as_ref().unwrap().bytes))
            })
            .then_with(|| a.identity.cmp(&b.identity))
    }

    pub(crate) fn compare_ce(&self, a: u16, b: u16) -> Ordering {
        let a = self.slots[a as usize].unwrap();
        let b = self.slots[b as usize].unwrap();
        a.metric
            .total_cmp(&b.metric)
            .then_with(|| {
                scope_of(&self.keys[a.key as usize].as_ref().unwrap().bytes)
                    .cmp(scope_of(&self.keys[b.key as usize].as_ref().unwrap().bytes))
            })
            .then_with(|| a.identity.cmp(&b.identity))
    }

    pub(crate) fn order(&self, output: &mut [u16; SLOTS]) -> usize {
        let mut count = 0;
        for (index, descriptor) in self.slots.iter().enumerate() {
            if descriptor.is_some() {
                output[count] = index as u16;
                count += 1;
            }
        }
        output[..count].sort_unstable_by(|a, b| self.compare_indices(*a as usize, *b as usize));
        count
    }

    pub(crate) fn merge_text(&mut self) -> Result<(), EngineError> {
        if self.records(3).next().is_some() {
            return Err(EngineError::Storage);
        }
        self.sort_source(1);
        self.sort_source(2);
        let mut node = SOURCE_SLOTS;
        let mut edge = SOURCE_SLOTS * 2;
        loop {
            let n = (node < SOURCE_SLOTS * 2).then(|| self.slots[node]).flatten();
            let e = (edge < SOURCE_SLOTS * 3).then(|| self.slots[edge]).flatten();
            let next = match (n, e) {
                (None, None) => break,
                (Some(_), None) => {
                    let next = node;
                    node += 1;
                    next
                }
                (None, Some(_)) => {
                    let next = edge;
                    edge += 1;
                    next
                }
                (Some(_), Some(_)) if self.compare_indices(node, edge).is_le() => {
                    let next = node;
                    node += 1;
                    next
                }
                _ => {
                    let next = edge;
                    edge += 1;
                    next
                }
            };
            let descriptor = self.slots[next].unwrap();
            let mut bytes = [0u8; 4096];
            let key = &self.keys[descriptor.key as usize].as_ref().unwrap().bytes;
            let len = key.len();
            bytes[..len].copy_from_slice(key);
            self.remove(next);
            self.offer_encoded(
                3,
                SOURCE_SLOTS,
                descriptor.identity,
                &bytes[..len],
                descriptor.metric,
            )?;
        }
        self.sort_source(3);
        Ok(())
    }

    pub(crate) fn fuse(&mut self) -> Result<(), EngineError> {
        if self.records(1).next().is_some() || self.records(2).next().is_some() {
            return Err(EngineError::Storage);
        }
        self.sort_source(0);
        self.sort_source(3);
        for index in 0..SOURCE_SLOTS {
            if let Some(descriptor) = self.slots[index].as_mut() {
                descriptor.vector_rank = (index + 1) as u16;
            }
        }
        for index in SOURCE_SLOTS * 3..SLOTS {
            if let Some(descriptor) = self.slots[index] {
                let rank = (index - SOURCE_SLOTS * 3 + 1) as u16;
                let duplicate = (0..SOURCE_SLOTS).find(|vector| {
                    self.slots[*vector].is_some_and(|vector| vector.identity == descriptor.identity)
                });
                if let Some(vector) = duplicate {
                    if self.slots[vector].unwrap().key != descriptor.key {
                        return Err(EngineError::Storage);
                    }
                    self.slots[vector].as_mut().unwrap().text_rank = rank;
                    self.remove(index);
                } else {
                    self.slots[index].as_mut().unwrap().text_rank = rank;
                }
            }
        }
        for descriptor in self.slots.iter_mut().flatten() {
            let vector = if descriptor.vector_rank == 0 {
                0.0
            } else {
                crate::fusion::RRF_WEIGHT_VECTOR
                    / (crate::fusion::RRF_K + f64::from(descriptor.vector_rank))
            };
            let text = if descriptor.text_rank == 0 {
                0.0
            } else {
                crate::fusion::RRF_WEIGHT_TEXT
                    / (crate::fusion::RRF_K + f64::from(descriptor.text_rank))
            };
            descriptor.metric = -(vector + text);
        }
        for index in 0..SLOTS {
            if let Some(descriptor) = self.slots[index] {
                let better = self
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(other, d)| {
                        d.is_some_and(|d| d.key == descriptor.key)
                            && self.compare_indices(*other, index).is_lt()
                    })
                    .count();
                if better >= self.m as usize {
                    self.remove(index);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn same_group(&self, a: u16, b: u16) -> bool {
        self.slots[a as usize].unwrap().key == self.slots[b as usize].unwrap().key
    }

    pub(crate) fn source_groups(&self, source: usize) -> usize {
        let start = source * SOURCE_SLOTS;
        (start..start + SOURCE_SLOTS)
            .filter(|index| {
                self.slots[*index].is_some_and(|d| {
                    !(start..*index).any(|old| self.slots[old].is_some_and(|old| old.key == d.key))
                })
            })
            .count()
    }

    pub(crate) fn live_groups(&self) -> usize {
        self.keys.iter().filter(|key| key.is_some()).count()
    }
    pub(crate) fn live_descriptors(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }
    #[cfg(test)]
    pub(crate) fn owned_key_capacity(&self) -> usize {
        self.key_bytes
    }
    #[cfg(test)]
    pub(crate) fn stale_entries(&self) -> usize {
        0
    }
}

fn stage_cmp(a: f64, ai: PhysicalIdentity, b: f64, bi: PhysicalIdentity) -> Ordering {
    a.total_cmp(&b).then_with(|| ai.cmp(&bi))
}

fn scope_of(key: &[u8]) -> &[u8] {
    let len = u32::from_le_bytes(key[..4].try_into().unwrap()) as usize;
    &key[4..4 + len]
}

fn encode_key(
    output: &mut [u8; 4096],
    scope: &str,
    identity: PhysicalIdentity,
    value: Option<ScalarRef<'_>>,
) -> Result<usize, EngineError> {
    let payload_len = match value {
        Some(ScalarRef::String(s)) => s.len() + 4,
        Some(ScalarRef::Bool(_)) => 1,
        Some(ScalarRef::Int(_) | ScalarRef::Float(_)) | None => 8,
    };
    let len = scope
        .len()
        .checked_add(payload_len)
        .and_then(|len| len.checked_add(6))
        .filter(|len| *len <= output.len())
        .ok_or_else(bound_error)?;
    if identity.class > 2 || matches!(value, Some(ScalarRef::Float(f)) if !f.is_finite()) {
        return Err(bound_error());
    }
    output[..4].copy_from_slice(&(scope.len() as u32).to_le_bytes());
    output[4..4 + scope.len()].copy_from_slice(scope.as_bytes());
    let offset = 4 + scope.len();
    output[offset] = identity.class;
    let payload = &mut output[offset + 2..len];
    output[offset + 1] = match value {
        Some(ScalarRef::String(s)) => {
            payload[..4].copy_from_slice(&(s.len() as u32).to_le_bytes());
            payload[4..].copy_from_slice(s.as_bytes());
            0
        }
        Some(ScalarRef::Int(i)) => {
            payload.copy_from_slice(&i.to_le_bytes());
            1
        }
        Some(ScalarRef::Float(f)) => {
            payload.copy_from_slice(&if f == 0.0 { 0.0f64 } else { f }.to_bits().to_le_bytes());
            2
        }
        Some(ScalarRef::Bool(b)) => {
            payload[0] = u8::from(b);
            3
        }
        None => {
            payload.copy_from_slice(&identity.locator.to_le_bytes());
            4
        }
    };
    Ok(len)
}
