use std::cmp::Ordering;

use super::bound_error;
use crate::{EngineError, PropertyValue};

pub(crate) const SLOTS: usize = 1024;
const SOURCE_SLOTS: usize = 256;
const KEY_BYTES: usize = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PhysicalIdentity {
    pub(crate) class: u8,
    pub(crate) locator: i64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Descriptor {
    pub(crate) identity: PhysicalIdentity,
    pub(crate) metric: f64,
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
            slots: Box::new([None; SLOTS]),
            keys: Box::new(std::array::from_fn(|_| None)),
            key_bytes: 0,
            m: max_per_group.max(2) as u16,
        })
    }

    pub(crate) fn offer(
        &mut self,
        source: usize,
        capacity: usize,
        identity: PhysicalIdentity,
        scope: &str,
        value: Option<&PropertyValue>,
        metric: f64,
    ) -> Result<bool, EngineError> {
        if source >= 4 || capacity == 0 || capacity > SOURCE_SLOTS || !metric.is_finite() {
            return Err(bound_error());
        }
        let mut incoming = [0u8; 4096];
        let len = encode_key(&mut incoming, scope, identity, value)?;
        let bytes = &incoming[..len];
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
                            .unwrap_or(scope.as_bytes());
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
        self.slots[index] = Some(Descriptor { identity, metric, key: key as u16, layer });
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

    fn remove(&mut self, index: usize) {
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

    pub(crate) fn live_groups(&self) -> usize {
        self.keys.iter().filter(|key| key.is_some()).count()
    }
    pub(crate) fn live_descriptors(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }
    pub(crate) fn owned_key_capacity(&self) -> usize {
        self.key_bytes
    }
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
    value: Option<&PropertyValue>,
) -> Result<usize, EngineError> {
    let payload_len = match value {
        Some(PropertyValue::String(s)) => s.len() + 4,
        Some(PropertyValue::Bool(_)) => 1,
        Some(PropertyValue::Int(_) | PropertyValue::Float(_)) | None => 8,
    };
    let len = scope
        .len()
        .checked_add(payload_len)
        .and_then(|len| len.checked_add(6))
        .filter(|len| *len <= output.len())
        .ok_or_else(bound_error)?;
    if identity.class > 2 || matches!(value, Some(PropertyValue::Float(f)) if !f.is_finite()) {
        return Err(bound_error());
    }
    output[..4].copy_from_slice(&(scope.len() as u32).to_le_bytes());
    output[4..4 + scope.len()].copy_from_slice(scope.as_bytes());
    let offset = 4 + scope.len();
    output[offset] = identity.class;
    let payload = &mut output[offset + 2..len];
    output[offset + 1] = match value {
        Some(PropertyValue::String(s)) => {
            payload[..4].copy_from_slice(&(s.len() as u32).to_le_bytes());
            payload[4..].copy_from_slice(s.as_bytes());
            0
        }
        Some(PropertyValue::Int(i)) => {
            payload.copy_from_slice(&i.to_le_bytes());
            1
        }
        Some(PropertyValue::Float(f)) => {
            payload.copy_from_slice(&if *f == 0.0 { 0.0f64 } else { *f }.to_bits().to_le_bytes());
            2
        }
        Some(PropertyValue::Bool(b)) => {
            payload[0] = u8::from(*b);
            3
        }
        None => {
            payload.copy_from_slice(&identity.locator.to_le_bytes());
            4
        }
    };
    Ok(len)
}
