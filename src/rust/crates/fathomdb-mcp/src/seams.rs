//! Adapter-only test seams (feature `test-seams`): hold a store's open or
//! its engine calls on the blocking thread, panic inside a tool handler, or
//! send a burst of progress notifications from one.
//! They live in the adapter's bridge and need no engine hook (MR-003.1,
//! MR-033.1, MR-002.2).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Default)]
struct State {
    open_blocked: BTreeSet<String>,
    calls_blocked: BTreeSet<String>,
    /// Calls held by `block_calls`, per store, oldest first.
    held: BTreeMap<String, VecDeque<u64>>,
    /// Held calls let through one at a time by `release_one_call`.
    released: BTreeSet<u64>,
    next_call: u64,
    panicking_tools: BTreeSet<String>,
    panicking_calls: BTreeSet<String>,
    panicking_waiters: BTreeSet<String>,
    admitted_blocked: BTreeSet<String>,
    arrivals_blocked: BTreeSet<String>,
    admitted_held: BTreeMap<String, usize>,
    progress_bursts: BTreeMap<String, u32>,
    search_routes: [usize; 2],
    grouped_output_allocations: usize,
    evidence_resolver_calls: usize,
    pre_enqueue: BTreeMap<String, (u64, Arc<PreEnqueueState>)>,
    next_pre_enqueue: u64,
}

/// Injectable delays and faults, shared by every clone.
#[derive(Clone, Default)]
pub struct Seams {
    inner: Arc<(Mutex<State>, Condvar)>,
}

impl Seams {
    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn wait_while(&self, blocked: impl Fn(&State) -> bool) {
        let (lock, condvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        while blocked(&state) {
            state = condvar.wait(state).unwrap_or_else(|poison| poison.into_inner());
        }
    }

    /// Hold every open of `store` before `Engine::open` until released.
    pub fn block_open(&self, store: &str) {
        self.state().open_blocked.insert(store.to_string());
    }

    /// Let held and future opens of `store` proceed.
    pub fn release_open(&self, store: &str) {
        self.state().open_blocked.remove(store);
        self.inner.1.notify_all();
    }

    /// Hold every engine call on `store` (on its blocking thread) until released.
    pub fn block_calls(&self, store: &str) {
        self.state().calls_blocked.insert(store.to_string());
    }

    /// Let held and future engine calls on `store` proceed.
    pub fn release_calls(&self, store: &str) {
        self.state().calls_blocked.remove(store);
        self.inner.1.notify_all();
    }

    /// Let the oldest call held on `store` proceed; later calls stay held.
    /// Returns false when no call is held.
    pub fn release_one_call(&self, store: &str) -> bool {
        let mut state = self.state();
        let Some(call) = state.held.get_mut(store).and_then(VecDeque::pop_front) else {
            return false;
        };
        state.released.insert(call);
        drop(state);
        self.inner.1.notify_all();
        true
    }

    /// How many calls on `store` are held by `block_calls` right now.
    pub fn held_calls(&self, store: &str) -> usize {
        self.state().held.get(store).map_or(0, VecDeque::len)
    }

    /// Release every held open and call, including calls held after admission.
    pub fn release_all(&self) {
        let mut state = self.state();
        state.open_blocked.clear();
        state.calls_blocked.clear();
        state.admitted_blocked.clear();
        state.arrivals_blocked.clear();
        for (_, observation) in state.pre_enqueue.values() {
            observation.release();
        }
        drop(state);
        self.inner.1.notify_all();
    }

    /// Make every later call to `tool` panic inside its handler.
    pub fn panic_in_tool(&self, tool: &str) {
        self.state().panicking_tools.insert(tool.to_string());
    }

    /// Make every later engine call on `store` panic on its blocking thread.
    pub fn panic_calls(&self, store: &str) {
        self.state().panicking_calls.insert(store.to_string());
    }

    /// Undo [`Seams::panic_calls`].
    pub fn stop_panicking_calls(&self, store: &str) {
        self.state().panicking_calls.remove(store);
    }

    /// Make every later call on `store` that has to wait for an admission
    /// permit panic in its handler task, after joining the queue and before
    /// the wait.
    pub fn panic_queued_calls(&self, store: &str) {
        self.state().panicking_waiters.insert(store.to_string());
    }

    /// Undo [`Seams::panic_queued_calls`].
    pub fn stop_panicking_queued_calls(&self, store: &str) {
        self.state().panicking_waiters.remove(store);
    }

    /// Hold every call on `store` that has to wait for a permit right after
    /// it passed the arrival check (`queue_limit`), until released.
    pub fn hold_arrivals(&self, store: &str) {
        self.state().arrivals_blocked.insert(store.to_string());
    }

    /// Let calls held by [`Seams::hold_arrivals`] proceed.
    pub fn release_arrivals(&self, store: &str) {
        self.state().arrivals_blocked.remove(store);
    }

    /// Hold every call on `store` right after it gets its admission permit,
    /// before its store guard exists, until released.
    pub fn hold_admitted_calls(&self, store: &str) {
        self.state().admitted_blocked.insert(store.to_string());
    }

    /// Let calls held by [`Seams::hold_admitted_calls`] proceed.
    pub fn release_admitted_calls(&self, store: &str) {
        self.state().admitted_blocked.remove(store);
    }

    /// How many calls on `store` are held between permit and guard.
    pub fn admitted_held(&self, store: &str) -> usize {
        self.state().admitted_held.get(store).copied().unwrap_or(0)
    }

    /// Make every later call to `tool` that carries a progress token send `n`
    /// progress notifications (values 1..=n) before the tool body runs.
    pub fn burst_progress(&self, tool: &str, n: u32) {
        self.state().progress_bursts.insert(tool.to_string(), n);
    }

    /// Counts actual adapter dispatches to the direct-text and hybrid SDK APIs.
    /// This witnesses routing only, not internal inference operations.
    pub fn search_route_calls(&self) -> (usize, usize) {
        let state = self.state();
        (state.search_routes[0], state.search_routes[1])
    }

    /// Counts how many times grouped shaping entered owned output/DOM/text allocation
    /// (after passing count-first `max_tokens` and shared 16 MiB ledger admission).
    pub fn grouped_output_allocations(&self) -> usize {
        self.state().grouped_output_allocations
    }

    /// Counts calls into the evidence full-body resolver (`resolve_evidence_many` /
    /// `resolve_graph_evidence`). Grouped continuation replay must never increment this.
    pub fn evidence_resolver_calls(&self) -> usize {
        self.state().evidence_resolver_calls
    }

    /// Observe one ready-to-admit attempt before permit or queue accounting.
    ///
    /// Panics if this store already has an outstanding observation. Dropping
    /// the returned handle releases its hold; a later arm has a distinct token.
    pub fn observe_pre_enqueue(&self, store: &str) -> PreEnqueueObservation {
        let mut state = self.state();
        assert!(!state.pre_enqueue.contains_key(store), "store already observed");
        let token = state.next_pre_enqueue;
        state.next_pre_enqueue = token.checked_add(1).expect("test observation token overflow");
        let observation = Arc::new(PreEnqueueState::default());
        state.pre_enqueue.insert(store.to_string(), (token, observation.clone()));
        PreEnqueueObservation { seams: self.clone(), store: store.to_string(), token, observation }
    }

    pub(crate) async fn before_enqueue(
        &self,
        store: &str,
        epoch: u64,
        queued: usize,
        in_flight: usize,
        wait_until: Option<std::time::Instant>,
    ) -> Option<PreEnqueueLease> {
        let (token, observation) = self.state().pre_enqueue.get(store)?.clone();
        {
            let mut facts = observation.facts.lock().unwrap_or_else(|p| p.into_inner());
            if facts.reached.is_some() {
                return None;
            }
            facts.reached = Some(PreEnqueueReached { epoch, queued, in_flight });
        }
        let lease = PreEnqueueLease {
            seams: self.clone(),
            store: store.to_string(),
            token,
            observation: observation.clone(),
        };
        let safety_bound = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let deadline = wait_until.map_or(safety_bound, |deadline| deadline.min(safety_bound));
        loop {
            let released = observation.released.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            if !observation.facts.lock().unwrap_or_else(|p| p.into_inner()).held {
                break;
            }
            if tokio::time::timeout_at(deadline.into(), released).await.is_err() {
                observation.release();
                break;
            }
        }
        Some(lease)
    }

    fn finish_pre_enqueue(&self, store: &str, token: u64, observation: &PreEnqueueState) {
        let mut state = self.state();
        if state.pre_enqueue.get(store).is_some_and(|(current, _)| *current == token) {
            state.pre_enqueue.remove(store);
        }
        drop(state);
        observation.release();
    }

    pub(crate) fn before_search(&self, hybrid: bool) {
        self.state().search_routes[usize::from(hybrid)] += 1;
    }

    pub(crate) fn on_grouped_output_alloc(&self) {
        self.state().grouped_output_allocations += 1;
    }

    pub(crate) fn on_evidence_resolver_call(&self) {
        self.state().evidence_resolver_calls += 1;
    }

    pub(crate) fn before_open(&self, store: &str) {
        self.wait_while(|state| state.open_blocked.contains(store));
    }

    pub(crate) fn before_call(&self, store: &str) {
        self.hold_call(store);
        if self.state().panicking_calls.contains(store) {
            panic!("test seam: forced panic in an engine call on {store}");
        }
    }

    fn hold_call(&self, store: &str) {
        let (lock, condvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if !state.calls_blocked.contains(store) {
            return;
        }
        let call = state.next_call;
        state.next_call += 1;
        state.held.entry(store.to_string()).or_default().push_back(call);
        while state.calls_blocked.contains(store) && !state.released.contains(&call) {
            state = condvar.wait(state).unwrap_or_else(|poison| poison.into_inner());
        }
        state.released.remove(&call);
        if let Some(held) = state.held.get_mut(store) {
            held.retain(|other| *other != call);
        }
    }

    pub(crate) fn after_queued(&self, store: &str) {
        if self.state().panicking_waiters.contains(store) {
            panic!("test seam: forced panic in a queued call on {store}");
        }
    }

    // Runs on the async handler task, so it polls instead of parking the
    // thread on the condition variable.
    pub(crate) async fn after_arrival_check(&self, store: &str) {
        while self.state().arrivals_blocked.contains(store) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    // Runs on the async handler task, so it polls instead of parking the
    // thread on the condition variable.
    pub(crate) async fn after_permit(&self, store: &str) {
        if !self.state().admitted_blocked.contains(store) {
            return;
        }
        *self.state().admitted_held.entry(store.to_string()).or_default() += 1;
        while self.state().admitted_blocked.contains(store) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        *self.state().admitted_held.entry(store.to_string()).or_default() -= 1;
    }

    pub(crate) fn tool_panics(&self, tool: &str) -> bool {
        self.state().panicking_tools.contains(tool)
    }

    pub(crate) fn progress_burst(&self, tool: &str) -> u32 {
        self.state().progress_bursts.get(tool).copied().unwrap_or(0)
    }
}

/// Facts captured after Ready selection, before any permit or queue ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreEnqueueReached {
    /// The selected ready epoch.
    pub epoch: u64,
    /// Calls already waiting for a permit at this point.
    pub queued: usize,
    /// Permits already owned at this point.
    pub in_flight: usize,
}

/// Bounded history of one observed attempt, including its eventual bridge call.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PreEnqueueSnapshot {
    /// The reached gap, if the armed attempt has arrived.
    pub reached: Option<PreEnqueueReached>,
    /// Epochs rejected by the actual admission phase/epoch predicate.
    pub stale_epochs: Vec<u64>,
    /// Epochs entering the bridge with a real store guard.
    pub bridge_epochs: Vec<u64>,
}

struct PreEnqueueFacts {
    held: bool,
    history: PreEnqueueSnapshot,
}

impl std::ops::Deref for PreEnqueueFacts {
    type Target = PreEnqueueSnapshot;
    fn deref(&self) -> &Self::Target {
        &self.history
    }
}
impl std::ops::DerefMut for PreEnqueueFacts {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.history
    }
}

struct PreEnqueueState {
    facts: Mutex<PreEnqueueFacts>,
    released: tokio::sync::Notify,
}

impl Default for PreEnqueueState {
    fn default() -> Self {
        Self {
            facts: Mutex::new(PreEnqueueFacts {
                held: true,
                history: PreEnqueueSnapshot::default(),
            }),
            released: tokio::sync::Notify::new(),
        }
    }
}

impl PreEnqueueState {
    fn release(&self) {
        self.facts.lock().unwrap_or_else(|p| p.into_inner()).held = false;
        self.released.notify_waiters();
    }
}

/// Owned one-shot pre-enqueue rendezvous; dropping it releases only its token.
///
/// Snapshot history remains available after completion. The live registry arm
/// is removed when the attempt/guard is dropped, aborted or unwinds. This test
/// observation owns no permit or queue ticket and never extends the wait deadline.
#[must_use]
pub struct PreEnqueueObservation {
    seams: Seams,
    store: String,
    token: u64,
    observation: Arc<PreEnqueueState>,
}

impl PreEnqueueObservation {
    /// Copy this observation's bounded reached/stale/bridge history.
    pub fn snapshot(&self) -> PreEnqueueSnapshot {
        self.observation.facts.lock().unwrap_or_else(|p| p.into_inner()).history.clone()
    }
    /// Release this observation's hold without clearing its eventual history.
    pub fn release(&self) {
        self.observation.release();
    }
    /// Whether this exact token is still the store's active observation.
    pub fn is_active(&self) -> bool {
        self.seams
            .state()
            .pre_enqueue
            .get(&self.store)
            .is_some_and(|(token, _)| *token == self.token)
    }
}

impl Drop for PreEnqueueObservation {
    fn drop(&mut self) {
        self.seams.finish_pre_enqueue(&self.store, self.token, &self.observation);
    }
}

pub(crate) struct PreEnqueueLease {
    seams: Seams,
    store: String,
    token: u64,
    observation: Arc<PreEnqueueState>,
}

impl PreEnqueueLease {
    pub(crate) fn stale(&self, epoch: u64) {
        let mut facts = self.observation.facts.lock().unwrap_or_else(|p| p.into_inner());
        if facts.stale_epochs.len() < 8 {
            facts.stale_epochs.push(epoch);
        }
    }
    pub(crate) fn bridge(&self, epoch: u64) {
        let mut facts = self.observation.facts.lock().unwrap_or_else(|p| p.into_inner());
        if facts.bridge_epochs.len() < 8 {
            facts.bridge_epochs.push(epoch);
        }
    }
}

impl Drop for PreEnqueueLease {
    fn drop(&mut self) {
        self.seams.finish_pre_enqueue(&self.store, self.token, &self.observation);
    }
}

/// One ranked hit of a synthetic search page for [`shape_search_page`].
#[derive(Clone, Debug, Default)]
pub struct SyntheticHit {
    /// The prefixed reference, for example `l:note:1`.
    pub reference: String,
    pub kind: String,
    /// The whole body; the seam selects its snippet as `search` does, with no match spans.
    pub body: String,
    pub source_id: Option<String>,
    pub score: f64,
}

/// A synthetic search answer: the engine's ranked list and the request
/// facts the shaping step reads. Build with `..Default::default()`.
#[derive(Clone, Debug, Default)]
pub struct SearchPageInput {
    /// The ranked list as the engine returned it (at most 100 hits).
    pub ranked: Vec<SyntheticHit>,
    /// Hits already served by earlier pages.
    pub offset: usize,
    /// The request's `limit`.
    pub limit: usize,
    pub snippet_bytes: usize,
    pub max_tokens: u32,
    /// Hybrid rather than text mode.
    pub hybrid: bool,
    /// `(arm, reason)` degradation entries, in any order.
    pub degradation: Vec<(String, String)>,
    /// Whether a hybrid run could use the vector arm (§ 3.3).
    pub hybrid_available: bool,
    /// The resolved hints setting; `None` skips hint planning altogether,
    /// the no-hints baseline of the allocation test.
    pub hints: Option<bool>,
}

/// A page prepared for shaping: the snippet cut is done, so measuring
/// [`shape_search_page`] measures the budget loop alone.
pub struct PreparedSearchPage {
    page: Vec<(crate::output::Hit, u64, Option<crate::output::PerHitOut>)>,
    page_limit: usize,
    offset: usize,
    max_tokens: u32,
    degradation: Vec<crate::output::Degradation>,
    canonical: crate::shape::CanonicalSearch,
    canonical_json: String,
    hybrid: bool,
    hybrid_available: bool,
    hints: Option<bool>,
}

/// What the search tool would answer for a prepared page.
#[derive(Clone, Debug)]
pub struct ShapedSearchPage {
    pub structured: serde_json::Value,
    pub text: String,
    /// Hits kept after the budget loop.
    pub kept: usize,
    /// Times the budget loop rendered the page.
    pub iterations: usize,
    /// The offset a continuation of this page resumes at, when it has one.
    pub next_offset: Option<usize>,
}

/// Cut the page of `input` to snippets, as `search` does before its budget
/// loop.
#[must_use]
pub fn prepare_search_page(input: &SearchPageInput) -> PreparedSearchPage {
    let (run_limit, page_limit) =
        crate::shape::page_window(input.offset, input.limit, crate::tools::MAX_RANKED);
    let page = input
        .ranked
        .iter()
        .take(run_limit)
        .skip(input.offset)
        .enumerate()
        .map(|(index, hit)| {
            let bytes = u32::try_from(input.snippet_bytes).unwrap_or(u32::MAX);
            // Synthetic hits carry no match spans, as a hit the engine did
            // not anchor; the options are the ones `search` requests.
            let mut options = fathomdb_sdk::SnippetOptions::default();
            options.max_bytes = bytes;
            options.max_windows = 1;
            options.head_bytes = crate::config::snippet_head_bytes(bytes);
            let snippet = fathomdb_sdk::snippet_for(&hit.body, &[], &options);
            (
                crate::output::Hit {
                    scored_bytes: None,
                    reference: hit.reference.clone(),
                    kind: hit.kind.clone(),
                    snippet: snippet.text,
                    snippet_cut: snippet.cut,
                    snippet_anchor: snippet.anchor.as_str().to_string(),
                    highlights: None,
                    source_id: hit.source_id.clone(),
                    score: hit.score,
                    arm: "text".to_string(),
                    ce_score: None,
                    evidence_ref: None,
                    artifact_revision_id: None,
                    properties: None,
                    properties_cut: None,
                },
                index as u64,
                None,
            )
        })
        .collect();
    let canonical = crate::shape::CanonicalSearch {
        query: "synthetic".to_string(),
        mode: if input.hybrid { "hybrid" } else { "text" },
        kind: None,
        source_type: None,
        status: None,
        created_after: None,
        attributes: Vec::new(),
        as_of: Some(0),
        include_superseded: false,
        include_inactive: false,
        limit: input.limit,
        explain: false,
        collapse: None,
        query_vector: None,
        property_predicates: Vec::new(),
        include_properties: false,
    };
    let canonical_json = serde_json::to_string(&canonical).expect("serializes");
    PreparedSearchPage {
        page,
        page_limit,
        offset: input.offset,
        max_tokens: input.max_tokens,
        degradation: crate::shape::canonical_degradation(
            input
                .degradation
                .iter()
                .map(|(arm, reason)| crate::output::Degradation {
                    arm: arm.clone(),
                    reason: reason.clone(),
                })
                .collect(),
        ),
        canonical,
        canonical_json,
        hybrid: input.hybrid,
        hybrid_available: input.hybrid_available,
        hints: input.hints,
    }
}

/// Plan the hints of a prepared page, as `search` does before its budget
/// loop. `None` returns the empty plan without planning.
#[must_use]
pub fn plan_search_hints(page: &PreparedSearchPage) -> PlannedHints {
    PlannedHints(match page.hints {
        None => crate::hints::SearchPlan::default(),
        Some(enabled) => crate::hints::SearchPlan::new(
            enabled,
            &crate::hints::SearchPageFacts {
                page: &page.page,
                page_limit: page.page_limit,
                hybrid: page.hybrid,
                degradation: &page.degradation,
                hybrid_available: page.hybrid_available,
            },
        ),
    })
}

/// A planned set of hints for one page.
pub struct PlannedHints(crate::hints::SearchPlan);

/// Run the search budget loop on a prepared page with its planned hints.
#[must_use]
pub fn shape_planned_search_page(
    page: &PreparedSearchPage,
    plan: &PlannedHints,
) -> ShapedSearchPage {
    shape_with(page, &plan.0)
}

/// Plan the page's hints and run the search budget loop on it (epoch 1,
/// store `s`), as `search` does.
#[must_use]
pub fn shape_search_page(page: &PreparedSearchPage) -> ShapedSearchPage {
    shape_with(page, &plan_search_hints(page).0)
}

fn shape_with(page: &PreparedSearchPage, plan: &crate::hints::SearchPlan) -> ShapedSearchPage {
    let shaped = crate::tools::shape_search_page(&crate::tools::SearchShape {
        store: "s",
        epoch: 1,
        validity_instant: 0,
        state: None,
        degradation: &page.degradation,
        max_tokens: page.max_tokens,
        format: "structured",
        canonical: &page.canonical,
        canonical_json: &page.canonical_json,
        offset: page.offset,
        page: &page.page,
        page_limit: page.page_limit,
        trace: None,
        hosted: false,
        frozen_context: None,
        hints: plan,
    });
    ShapedSearchPage {
        next_offset: shaped.continuation.as_ref().map(|_| page.offset + shaped.kept),
        text: serde_json::to_string(&shaped.rendered.structured)
            .expect("structured output serializes"),
        structured: shaped.rendered.structured,
        kept: shaped.kept,
        iterations: shaped.iterations,
    }
}

/// Strictly parse and validate MCP tool JSON arguments without opening any store
/// or touching the protocol edge (feature `test-seams`).
///
/// Covers all 9 declared MCP tools (`list_stores`, `use_store`, `orient`,
/// `search`, `fetch`, `expand`, `feedback`, `actuate`, `put_latest_state`),
/// forbidden operator/bulk tool names, `#[serde(deny_unknown_fields)]` strictness,
/// store-name grammar, and strict-only `ActuationBatchV1` operation parsing.
///
/// # Errors
/// Returns a diagnostic string when `tool_name` is forbidden/unknown or when
/// `raw_json` violates JSON syntax, strict schema fields, or argument invariants.
pub fn parse_tool_arguments_for_fuzz(tool_name: &str, raw_json: &str) -> Result<(), String> {
    if crate::actuate::is_forbidden_tool_name(tool_name) {
        return Err("forbidden tool name".to_string());
    }
    let value: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|err| format!("json parse error: {err}"))?;
    let Some(map) = value.as_object() else {
        return Err("tool arguments must be a JSON object".to_string());
    };
    let obj_value = serde_json::Value::Object(map.clone());
    match tool_name {
        "list_stores" => {
            let _: crate::tools::ListStoresArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
        }
        "use_store" => {
            let args: crate::tools::UseStoreArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            crate::names::validate_store_name(&args.store).map_err(|err| format!("{err:?}"))?;
        }
        "orient" => {
            let args: crate::tools::OrientArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
        }
        "search" => {
            let args: crate::tools::SearchArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
            if let Some(limit) = args.limit {
                if limit == 0 || limit > 100 {
                    return Err("search limit out of range 1..=100".to_string());
                }
            }
            if let Some(max_tokens) = args.max_tokens {
                if max_tokens < 256 {
                    return Err("search max_tokens below 256".to_string());
                }
            }
            if let Some(collapse) = &args.collapse {
                fathomdb_sdk::CollapseOptions::new(&collapse.collapse_by)
                    .and_then(|c| c.with_max_per_group(collapse.max_per_group))
                    .map_err(|err| err.to_string())?;
            }
            if args.continuation.is_some() && args.query_vector.is_some() {
                return Err("continuation cannot be combined with query_vector".to_string());
            }
            if matches!(args.mode, Some(crate::tools::ModeArg::Text)) && args.query_vector.is_some()
            {
                return Err("query_vector is incompatible with mode \"text\"".to_string());
            }
            if let Some(qv) = &args.query_vector {
                crate::shape::CanonicalQueryVector::validate(
                    qv.profile.as_deref(),
                    &qv.embedder_name,
                    &qv.embedder_revision,
                    qv.dimension,
                    qv.representation.as_deref(),
                    &qv.values,
                )
                .map_err(|err| err.message)?;
            }
        }
        "fetch" => {
            let args: crate::tools::FetchArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
            if args.refs.len() > 50 {
                return Err("fetch refs exceeds 50".to_string());
            }
        }
        "expand" => {
            let args: crate::tools::ExpandArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
            if args.refs.is_empty() || args.refs.len() > 10 {
                return Err("expand refs must contain 1..=10 items".to_string());
            }
        }
        "feedback" => {
            let args: crate::tools::FeedbackArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
        }
        "actuate" => {
            let args: crate::actuate::ActuateArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
            if args.operations.is_empty() || args.operations.len() > 128 {
                return Err("actuate operations must contain 1..=128 entries".to_string());
            }
            let policy = crate::registry::StorePolicy {
                allow_writes: true,
                scope: fathomdb_sdk::ScopePolicy::single("fuzz-scope"),
                scope_key: "fuzz-scope".to_string(),
                ..Default::default()
            };
            let mut ops = Vec::with_capacity(args.operations.len());
            for raw in &args.operations {
                let op =
                    crate::actuate::parse_operation(raw, &policy).map_err(|err| err.render())?;
                ops.push(op);
            }
            let mut batch = fathomdb_sdk::ActuationBatchV1::new(args.operation_id, ops)
                .map_err(|err| err.to_string())?;
            if let Some(policy_id) = args.decision_policy_id {
                batch = batch.with_decision_policy_id(policy_id).map_err(|err| err.to_string())?;
            }
            if let Some(boundary) = args.expected_write_boundary {
                let _ = batch.with_expected_write_boundary(boundary);
            }
        }
        "put_latest_state" => {
            let args: crate::actuate::PutLatestStateArgs =
                serde_json::from_value(obj_value).map_err(|err| err.to_string())?;
            if let Some(store) = &args.store {
                crate::names::validate_store_name(store).map_err(|err| format!("{err:?}"))?;
            }
            let op = fathomdb_sdk::LatestStateActuationV1::new(
                args.collection,
                args.record_key,
                args.payload_json,
            )
            .map_err(|err| err.to_string())?;
            let mut batch = fathomdb_sdk::ActuationBatchV1::new(
                args.operation_id,
                vec![fathomdb_sdk::ActuationOperationV1::PutLatestState(op)],
            )
            .map_err(|err| err.to_string())?;
            if let Some(policy_id) = args.decision_policy_id {
                batch = batch.with_decision_policy_id(policy_id).map_err(|err| err.to_string())?;
            }
            if let Some(boundary) = args.expected_write_boundary {
                let _ = batch.with_expected_write_boundary(boundary);
            }
        }
        _ => return Err("unknown tool name".to_string()),
    }
    Ok(())
}

/// Fuzzing seam that directly exercises MCP's streaming `DeserializeSeed`
/// `PropertyPredicateArg` parser (without collapsing duplicate JSON keys through
/// `serde_json::Value`), followed by full semantic validation, canonicalization,
/// SHA-256 digesting, owned-byte accounting, and SDK lowering.
///
/// # Errors
/// Returns a diagnostic string when `raw_json` is invalid JSON, contains
/// duplicate/escaped duplicate keys, exceeds recursion/cardinality bounds, or
/// violates any `F3` predicate invariant.
pub fn parse_property_predicates_for_fuzz(raw_json: &[u8]) -> Result<(), String> {
    let parsed: Vec<crate::predicates::PropertyPredicateArg> =
        serde_json::from_slice(raw_json).map_err(|err| format!("deserialize error: {err}"))?;
    let canonical =
        crate::predicates::validate_property_predicate_list(&parsed).map_err(|err| err.message)?;
    let _ = crate::predicates::canonical_predicates_sha256(&canonical);
    for pred in &canonical {
        let _ = crate::predicates::property_predicate_owned_bytes(pred);
    }
    let _ = crate::predicates::to_sdk_predicates(&canonical);
    Ok(())
}

#[cfg(test)]
mod pre_enqueue_tests {
    use super::*;
    use std::time::Duration;

    async fn reached(observation: &PreEnqueueObservation) {
        tokio::time::timeout(Duration::from_secs(1), async {
            while observation.snapshot().reached.is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn abort_and_unwind_release_only_the_owned_pre_enqueue_token() {
        let seams = Seams::default();
        let old = seams.observe_pre_enqueue("a");
        let actor = seams.clone();
        let task = tokio::spawn(async move { actor.before_enqueue("a", 1, 0, 0, None).await });
        reached(&old).await;
        task.abort();
        let Err(error) = task.await else { panic!("actor was not aborted") };
        assert!(error.is_cancelled());
        assert!(!old.is_active());
        let next = seams.observe_pre_enqueue("a");
        drop(old);
        assert!(next.is_active(), "old handle cannot clear a newer token");
        next.release();
        let actor = seams.clone();
        let task = tokio::spawn(async move {
            let _lease = actor.before_enqueue("a", 2, 0, 0, None).await;
            panic!("contained observation unwind");
        });
        assert!(task.await.unwrap_err().is_panic());
        assert!(!next.is_active());
        let other = seams.observe_pre_enqueue("a");
        drop(other);
    }

    #[test]
    fn parse_tool_arguments_enforces_strict_schema_and_forbidden_tools() {
        assert!(parse_tool_arguments_for_fuzz("recover", "{}").is_err());
        assert!(parse_tool_arguments_for_fuzz("sql", "{}").is_err());
        assert!(parse_tool_arguments_for_fuzz("search", r#"{"unknown_key": 1}"#).is_err());
        assert!(
            parse_tool_arguments_for_fuzz("search", r#"{"query": "hello", "limit": 5}"#).is_ok()
        );
        assert!(parse_tool_arguments_for_fuzz(
            "actuate",
            r#"{"operation_id": "op-1", "operations": [{"op": "put_canonical_node", "scope": "spoof"}]}"#,
        )
        .is_err());
        assert!(parse_tool_arguments_for_fuzz(
            "actuate",
            r#"{"operation_id": "op-1", "operations": [{"op": "put_latest_state", "collection": "c", "record_key": "k", "payload_json": "{}"}]}"#,
        )
        .is_ok());
        assert!(parse_tool_arguments_for_fuzz(
            "put_latest_state",
            r#"{"operation_id": "op-2", "collection": "c", "record_key": "k", "payload_json": "{\"a\":1}"}"#,
        )
        .is_ok());
    }
}
