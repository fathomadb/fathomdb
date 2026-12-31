//! Option structs standing in for the Python keyword / TypeScript options
//! arguments. Each `Default` equals the documented Python/TypeScript defaults.

use std::path::PathBuf;

use fathomdb_engine::{
    CeWindowOptions, EngineConfig, Filter, GraphSeedMode, Predicate, PropertyPredicate,
    QueryVectorInput, ReadView, ScopePolicy, SearchFilter, SnippetOptions, SyncMode,
    TraversalDirection, WalReplicationMode, DEFAULT_GRAPH_SEED_K,
};

use crate::error::Result;
use crate::guard;

/// `Engine::open` and `Engine::open_readonly` options: `config`,
/// `use_default_embedder` (default `false`), `create_if_missing` (default `true`
/// for `Engine::open`; ignored unless explicitly opted into via
/// [`Self::with_create_if_missing`] on `Engine::open_readonly`), `migrate`
/// (default `false`), and `migrate_backup_dir` (default `None`).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct OpenOptions {
    pub config: EngineConfig,
    /// Open with the pinned default embedder. Requires the `default-embedder`
    /// feature; without it the open fails with an `Embedder` error.
    pub use_default_embedder: bool,
    /// Create a fresh database if `path` does not exist or is zero-length
    /// (default `true` for [`crate::Engine::open`]). When `false`, opening a
    /// missing or zero-length path fails with `ErrorKind::DatabaseNotFound`
    /// without creating database or lock files.
    ///
    /// [`crate::Engine::open_readonly`] never creates files and returns
    /// `ErrorKind::DatabaseNotFound` with zero sidecars when `path` is absent;
    /// explicitly opting into creation via [`Self::with_create_if_missing(true)`]
    /// fails closed with `ErrorKind::InvalidArgument`.
    pub create_if_missing: bool,
    /// Opt-in offline schema migration before opening (`HITL-1`; default `false`).
    /// When `true`, [`Self::migrate_backup_dir`] must also be set or open fails
    /// closed without mutating the database. Rejected by
    /// [`crate::Engine::open_readonly`] with `ErrorKind::InvalidArgument`.
    ///
    /// Under the 0.8.36 `H2` carve-out (ADR-0.8.36 #105), default SDK builds do
    /// not link `sqlite-vec`, so `< 41` legacy `vec0` stores fail closed with
    /// `ErrorKind::IncompatibleSchemaVersion` and must be upgraded once via
    /// `fathomdb migrate`; already-current Schema `42` stores succeed as a no-op.
    pub migrate: bool,
    /// Explicit backup directory required when [`Self::migrate`] is `true`.
    /// Must not equal the live database's parent directory. Rejected by
    /// [`crate::Engine::open_readonly`] with `ErrorKind::InvalidArgument`.
    pub migrate_backup_dir: Option<PathBuf>,
    /// Tracks explicit opt-in via [`Self::with_create_if_missing(true)`] so
    /// [`crate::Engine::open_readonly`] accepts `OpenOptions::default()` while
    /// failing closed on explicit creation opt-in.
    pub(crate) explicit_create_if_missing: bool,
}

impl PartialEq for OpenOptions {
    fn eq(&self, other: &Self) -> bool {
        self.config == other.config
            && self.use_default_embedder == other.use_default_embedder
            && self.create_if_missing == other.create_if_missing
            && self.migrate == other.migrate
            && self.migrate_backup_dir == other.migrate_backup_dir
    }
}

impl Eq for OpenOptions {}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            config: EngineConfig::default(),
            use_default_embedder: false,
            create_if_missing: true,
            migrate: false,
            migrate_backup_dir: None,
            explicit_create_if_missing: false,
        }
    }
}

impl OpenOptions {
    /// Set the full [`EngineConfig`] on these open options.
    #[must_use]
    pub fn with_config(mut self, config: EngineConfig) -> Self {
        self.config = config;
        self
    }

    /// Set whether to open with the pinned default embedder.
    #[must_use]
    pub fn with_default_embedder(mut self, use_default_embedder: bool) -> Self {
        self.use_default_embedder = use_default_embedder;
        self
    }

    /// Set the caller-scope isolation policy on [`Self::config`].
    #[must_use]
    pub fn with_scope_policy(mut self, scope_policy: ScopePolicy) -> Self {
        self.config.scope_policy = scope_policy;
        self
    }

    /// Set whether `Engine::open` creates a fresh database when `path` is missing.
    ///
    /// `Engine::open_readonly` never creates files and returns
    /// `ErrorKind::DatabaseNotFound` with zero sidecars when `path` is absent;
    /// calling `with_create_if_missing(true)` and passing the options to
    /// `Engine::open_readonly` fails closed with `ErrorKind::InvalidArgument`.
    #[must_use]
    pub fn with_create_if_missing(mut self, create_if_missing: bool) -> Self {
        self.create_if_missing = create_if_missing;
        self.explicit_create_if_missing = create_if_missing;
        self
    }

    /// Set the WAL durability sync mode on [`Self::config`].
    #[must_use]
    pub fn with_sync_mode(mut self, sync_mode: SyncMode) -> Self {
        self.config.sync_mode = Some(sync_mode);
        self
    }

    /// Set the WAL replication coordination mode on [`Self::config`] (`ADR-0.8.38 #109`).
    #[must_use]
    pub fn with_wal_replication_mode(mut self, mode: WalReplicationMode) -> Self {
        self.config.wal_replication_mode = Some(mode);
        self
    }

    /// Set the persisted vector retention mode on [`Self::config`] (`ADR-0.8.40 #116`).
    ///
    /// On fresh store creation, `None` persists [`fathomdb_engine::VectorRetentionMode::AllRevisions`];
    /// passing [`fathomdb_engine::VectorRetentionMode::ActiveOnly`] opts into inline superseded
    /// vector slot retirement under `PRAGMA secure_delete = ON` (degrading `include_superseded`
    /// dense searches via `SoftFallback { branch: Vector }`). On reopen, `None` honors the
    /// persisted store mode, whereas an explicit mismatch fails closed before CUDA pool claims
    /// or embedder initialization with `ErrorKind::InvalidArgument`
    /// (`EngineConfigurationError::VectorRetentionMismatch`).
    #[must_use]
    pub fn with_vector_retention(mut self, mode: fathomdb_engine::VectorRetentionMode) -> Self {
        self.config.vector_retention = Some(mode);
        self
    }

    /// Opt in to standing offline migration before opening, writing the single
    /// verified pre-chain backup into `backup_dir` (`HITL-1`). Pre-41 legacy
    /// `vec0` stores still require offline `fathomdb migrate` (ADR-0.8.36 #105
    /// `H2` carve-out).
    #[must_use]
    pub fn with_migrate(mut self, backup_dir: impl Into<PathBuf>) -> Self {
        self.migrate = true;
        self.migrate_backup_dir = Some(backup_dir.into());
        self
    }
}

/// Either filter form `search` accepts, as Python and TypeScript do.
#[derive(Clone, Debug, PartialEq)]
pub enum SearchFilterArg {
    Search(SearchFilter),
    /// Lowered with `Filter::to_search_filter`; a `Json` term is `InvalidFilter`.
    Unified(Filter),
}

impl From<SearchFilter> for SearchFilterArg {
    fn from(filter: SearchFilter) -> Self {
        Self::Search(filter)
    }
}

impl From<Filter> for SearchFilterArg {
    fn from(filter: Filter) -> Self {
        Self::Unified(filter)
    }
}

impl SearchFilterArg {
    pub(crate) fn lower(self) -> Result<SearchFilter> {
        let filter = match self {
            Self::Search(filter) => filter,
            Self::Unified(filter) => {
                guard::filter(&filter)?;
                filter.to_search_filter()?
            }
        };
        guard::search_filter(&filter)?;
        Ok(filter)
    }
}

/// `Engine::search` options. `alpha` defaults to 0.3 and `pool_n` to
/// `rerank_depth`; `limit` must be in `1..=100`. `snippet: Some(..)` fills
/// `SearchResult::snippets` (EP-17); `None` is the plain search.
///
/// Another crate cannot build it with a struct expression:
///
/// ```compile_fail,E0639
/// let _ = fathomdb_sdk::SearchOptions { limit: 5, ..Default::default() };
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SearchOptions {
    /// Optional bounded grouping; graph expansion refuses a present value.
    pub collapse: Option<crate::CollapseOptions>,
    pub filter: Option<SearchFilterArg>,
    pub rerank_depth: usize,
    pub use_graph_arm: bool,
    pub alpha: Option<f64>,
    pub pool_n: Option<usize>,
    pub explain: bool,
    pub view: ReadView,
    pub limit: usize,
    pub snippet: Option<SnippetOptions>,
    pub graph_seed: GraphSeedMode,
    pub graph_seed_k: usize,
    pub graph_edge_kinds: Vec<String>,
    pub graph_edge_predicates: Vec<PropertyPredicate>,
    /// Return actual raw CE scores and full admitted-pool summaries (default `false`).
    pub ce_observations: bool,
    /// Opt-in bounded Best-Window CE; implies observations and requires reranking.
    pub ce_windows: Option<CeWindowOptions>,
    /// Opt-in agent search hints attached to `SearchResult.hints` (default `false`).
    pub hints: bool,
    /// Optional compatible caller-supplied precomputed query vector (default `None`).
    pub query_vector: Option<QueryVectorInput>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            collapse: None,
            filter: None,
            rerank_depth: 0,
            use_graph_arm: false,
            alpha: None,
            pool_n: None,
            explain: false,
            view: ReadView::default(),
            limit: 10,
            snippet: None,
            graph_seed: GraphSeedMode::GraphFts,
            graph_seed_k: DEFAULT_GRAPH_SEED_K,
            graph_edge_kinds: Vec::new(),
            graph_edge_predicates: Vec::new(),
            hints: false,
            ce_observations: false,
            ce_windows: None,
            query_vector: None,
        }
    }
}

/// `Engine::search_text_only` options; `snippet` as in [`SearchOptions`].
///
/// Another crate cannot build it with a struct expression:
///
/// ```compile_fail,E0639
/// let _ = fathomdb_sdk::TextSearchOptions { limit: 5, ..Default::default() };
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextSearchOptions {
    /// Optional bounded grouping; graph expansion refuses a present value.
    pub collapse: Option<crate::CollapseOptions>,
    /// Closed metadata predicates, applied before candidate collection.
    pub filter: Option<SearchFilter>,
    pub view: ReadView,
    pub limit: usize,
    pub snippet: Option<SnippetOptions>,
}

impl Default for TextSearchOptions {
    fn default() -> Self {
        Self { collapse: None, filter: None, view: ReadView::default(), limit: 10, snippet: None }
    }
}

/// `Engine::search_projected_text` options.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedTextSearchOptions {
    /// Optional bounded grouping; graph expansion refuses a present value.
    pub collapse: Option<crate::CollapseOptions>,
    pub filter: Option<SearchFilter>,
    pub view: ReadView,
    pub limit: usize,
}

impl Default for ProjectedTextSearchOptions {
    fn default() -> Self {
        Self { collapse: None, filter: None, view: ReadView::default(), limit: 10 }
    }
}

/// `Engine::search_frozen` options; defaults as [`SearchOptions`]. Snippet
/// options are presentation, not part of the frozen context.
///
/// Another crate cannot build it with a struct expression:
///
/// ```compile_fail,E0639
/// let _ = fathomdb_sdk::FrozenSearchOptions { limit: 5, ..Default::default() };
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FrozenSearchOptions {
    /// Optional bounded grouping; graph expansion refuses a present value.
    pub collapse: Option<crate::CollapseOptions>,
    pub rerank_depth: usize,
    pub use_graph_arm: bool,
    pub alpha: Option<f64>,
    pub pool_n: Option<usize>,
    pub explain: bool,
    pub limit: usize,
    pub snippet: Option<SnippetOptions>,
    pub graph_seed: GraphSeedMode,
    pub graph_seed_k: usize,
    pub graph_edge_kinds: Vec<String>,
    pub graph_edge_predicates: Vec<PropertyPredicate>,
    /// Return actual raw CE scores and full admitted-pool summaries (default `false`).
    pub ce_observations: bool,
    /// Opt-in bounded Best-Window CE; implies observations and requires reranking.
    pub ce_windows: Option<CeWindowOptions>,
    /// Opt-in agent search hints attached to `SearchResult.hints` (default `false`).
    pub hints: bool,
    /// Optional compatible caller-supplied precomputed query vector (default `None`).
    pub query_vector: Option<QueryVectorInput>,
}

impl Default for FrozenSearchOptions {
    fn default() -> Self {
        Self {
            collapse: None,
            rerank_depth: 0,
            use_graph_arm: false,
            alpha: None,
            pool_n: None,
            explain: false,
            limit: 10,
            snippet: None,
            graph_seed: GraphSeedMode::GraphFts,
            graph_seed_k: DEFAULT_GRAPH_SEED_K,
            graph_edge_kinds: Vec::new(),
            graph_edge_predicates: Vec::new(),
            hints: false,
            ce_observations: false,
            ce_windows: None,
            query_vector: None,
        }
    }
}

/// `graph::search_expand` / `Engine::search_expand_frozen` options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchExpandOptions {
    /// Optional bounded grouping; graph expansion refuses a present value.
    pub collapse: Option<crate::CollapseOptions>,
    pub search_limit: usize,
    /// Optional lifecycle and validity view (`None` = strict default view).
    /// Accepted by `graph::search_expand`; `Engine::search_expand_frozen` takes
    /// its view from `FrozenReadContextV1` and rejects a non-`None` override.
    pub view: Option<ReadView>,
}

impl Default for SearchExpandOptions {
    fn default() -> Self {
        Self { collapse: None, search_limit: 10, view: None }
    }
}

impl SearchExpandOptions {
    /// Set the lifecycle and validity [`ReadView`] for [`crate::graph::search_expand`].
    #[must_use]
    pub fn with_view(mut self, view: ReadView) -> Self {
        self.view = Some(view);
        self
    }
}

/// `read::list` options. `predicates` and `filter` are mutually exclusive.
#[derive(Clone, Debug, PartialEq)]
pub struct ListOptions {
    pub predicates: Vec<Predicate>,
    pub filter: Option<Filter>,
    pub limit: usize,
    pub view: Option<ReadView>,
}

impl Default for ListOptions {
    fn default() -> Self {
        Self { predicates: Vec::new(), filter: None, limit: 100, view: None }
    }
}

/// `graph::neighbors` options; `direction` defaults to `Both`, `limit` defaults to `None` (50), `cursor` defaults to `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeighborsOptions {
    pub direction: TraversalDirection,
    pub view: Option<ReadView>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

impl Default for NeighborsOptions {
    fn default() -> Self {
        Self { direction: TraversalDirection::Both, view: None, limit: None, cursor: None }
    }
}

/// [`crate::rerank`] options: `alpha` defaults to 0.3, `pool_n` to `rerank_depth`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RerankOptions {
    pub alpha: Option<f64>,
    pub pool_n: Option<usize>,
}

#[cfg(test)]
mod ce_options_tests {
    use super::*;

    #[test]
    fn ce_observation_controls_default_off_in_ordinary_and_frozen_search() {
        let ordinary = SearchOptions::default();
        let frozen = FrozenSearchOptions::default();
        assert!(!ordinary.ce_observations);
        assert!(ordinary.ce_windows.is_none());
        assert!(!frozen.ce_observations);
        assert!(frozen.ce_windows.is_none());
    }
}
