//! ADR107 bounded group-aware candidate ownership and public controls.

pub(crate) mod arena;
pub(crate) mod ce;
pub(crate) mod eligibility;
pub(crate) mod hydrate;
pub(crate) mod keys;
pub(crate) mod query;
pub(crate) mod sources;

use crate::EngineError;
use serde::{Deserialize, Serialize};

/// Opt-in bounded result grouping by one declared filterable property.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CollapseOptions {
    /// Property filterable on at least one reachable class; other classes are singletons.
    pub collapse_by: String,
    /// Maximum returned rows in one typed group (`1..=100`, default one).
    pub max_per_group: u32,
}

impl CollapseOptions {
    /// Construct grouping controls, refusing empty names, NUL and ASCII RS.
    pub fn new(collapse_by: impl Into<String>) -> Result<Self, EngineError> {
        let result = Self { collapse_by: collapse_by.into(), max_per_group: 1 };
        result.validate()?;
        Ok(result)
    }

    /// Set the returned-row quota, refusing values outside `1..=100`.
    pub fn with_max_per_group(mut self, max_per_group: u32) -> Result<Self, EngineError> {
        self.max_per_group = max_per_group;
        self.validate()?;
        Ok(self)
    }

    pub(crate) fn validate_view(&self, view: &crate::ReadView) -> Result<(), EngineError> {
        self.validate()?;
        if view.include_superseded || view.include_inactive {
            return Err(bound_error());
        }
        Ok(())
    }

    /// Validate syntax and the fixed quota envelope without accessing a store.
    pub fn validate(&self) -> Result<(), EngineError> {
        if self.collapse_by.is_empty()
            || self.collapse_by.as_bytes().iter().any(|b| *b == 0 || *b == 0x1e)
            || self.collapse_by.len() > 4096
            || !(1..=100).contains(&self.max_per_group)
        {
            return Err(bound_error());
        }
        Ok(())
    }
}

/// Truthful selected-result receipt for bounded grouping, never global exactness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct GroupingDiagnostics {
    /// Receipt schema version, currently one.
    pub schema_version: u32,
    /// Fixed engine-owned policy identifier, currently `grouped_v1`.
    pub policy_id: String,
    /// Requested returned-row quota per typed group.
    pub max_per_group: u32,
    /// Active source receipts in vector/node/edge/property order.
    pub sources: Vec<GroupingSourceDiagnostics>,
    /// Executed stage receipts, in execution order.
    pub stages: Vec<GroupingStageDiagnostics>,
    /// Number of returned rows.
    pub returned_rows: u32,
    /// Number of groups among returned rows, never all groups in the store.
    pub returned_groups: u32,
    /// Whether selection pruned an offer; unknown whenever vector is active.
    pub selection_pruned: Option<bool>,
    /// Conjunction of truthful traversal completion for all active sources.
    pub source_domains_complete: bool,
}

/// Authorized source observations with truthful traversal status and withheld vector counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct GroupingSourceDiagnostics {
    /// Closed source: `vector`, `node_fts`, `edge_fts` or `property_fts`.
    pub source: String,
    /// Delivered authorized lexical observations; always null for vector.
    pub eligible_observations: Option<u64>,
    /// Current retained eligible candidate population.
    pub retained_candidates: u32,
    /// Current resident groups, never distinct groups ever seen.
    pub resident_groups: u32,
    /// Whether source EOF was observed before the observation cap.
    pub domain_complete: bool,
    /// Truthful source stop: `domain_end` or `observation_budget`.
    pub stop_reason: String,
}

/// Bounded stage populations; Hamming private considered/pruned counters are null.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct GroupingStageDiagnostics {
    /// Executed stage name from ADR107's closed stage vocabulary.
    pub stage: String,
    /// Offered transitions, null for vector Hamming.
    pub considered: Option<u64>,
    /// Retained eligible candidate population.
    pub retained: u32,
    /// Current resident groups.
    pub resident_groups: u32,
    /// Losing offers/evictions, null for vector Hamming.
    pub pruned: Option<u64>,
}

pub(crate) fn bound_error() -> EngineError {
    EngineError::InvalidArgument {
        msg: "bounded grouping input or resource envelope exceeded".into(),
    }
}
