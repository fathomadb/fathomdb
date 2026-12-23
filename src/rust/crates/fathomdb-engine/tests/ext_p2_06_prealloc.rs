//! `EXT-P2-06` non-vacuous pre-allocation refusal proof for grouped FTS5 `highlight()`.
//!
//! Uses an isolated process-wide `#[global_allocator]` meter (matching
//! `slice50_lightweight_hydration.rs`) to prove that `match_spans` inspects the
//! borrowed SQLite FTS5 `highlight()` slice via `row.get_ref(0)` and rejects
//! oversized highlight expansions *before* allocating an owned Rust `String`.
//!
//! Run single-threaded:
//! `cargo nextest run --no-pager --offline -p fathomdb-engine --test ext_p2_06_prealloc --test-threads 1`

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use fathomdb_engine::{
    CeSearchOptions, CollapseOptions, Engine, EngineError, GraphArmOptions, InitialState,
    PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass, PropertyValue, ReadView,
    SnippetOptions, SourceId,
};
use fathomdb_schema::SQLITE_SUFFIX;

struct Meter;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static REQUESTED: AtomicUsize = AtomicUsize::new(0);

fn count(size: usize) {
    if ACTIVE.load(Ordering::SeqCst) {
        REQUESTED.fetch_add(size, Ordering::SeqCst);
    }
}

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        unsafe { System.realloc(pointer, layout, size) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Meter = Meter;

struct StopMeter;
impl Drop for StopMeter {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

fn allocated<T>(operation: impl FnOnce() -> T) -> (T, usize) {
    assert!(!ACTIVE.load(Ordering::SeqCst));
    REQUESTED.store(0, Ordering::SeqCst);
    ACTIVE.store(true, Ordering::SeqCst);
    let stop = StopMeter;
    let output = operation();
    drop(stop);
    (output, REQUESTED.load(Ordering::SeqCst))
}

#[test]
fn ext_p2_06_grouped_highlight_refuses_before_owned_string_allocation() {
    // Calibrate the process-wide allocator meter on a worker thread.
    let (cal_len, cal_bytes) = allocated(|| {
        std::thread::spawn(|| {
            let v = vec![0u8; 256 * 1024];
            std::hint::black_box(&v);
            v.len()
        })
        .join()
        .unwrap()
    });
    assert_eq!(cal_len, 256 * 1024);
    assert!(cal_bytes >= 256 * 1024);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("ext_p2_06{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).unwrap();
    let engine = &opened.engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "group_key".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();

    // 4.5 MiB body with 16,384 repeated "fox " occurrences + non-matching filler:
    // - Grouped hydration reserves ~3 * 4.5 MiB = ~13.5 MiB (< 16 MiB TextLedger cap), so
    //   grouped search WITHOUT snippets succeeds.
    // - FTS5 highlight() expands each "fox " by +6 UTF-8 marker bytes, yielding ~4.6 MiB
    //   highlighted text (~18.1 MiB concurrent total > 16 MiB cap).
    // - Keeping match count at 16,384 avoids SQLite FTS5's debug-mode quadratic slowdown
    //   on 1M+ single-term postings while still forcing a >= 4.5 MiB owned String in RED.
    const BODY_BYTES: usize = 4 * 1024 * 1024 + 512 * 1024;
    let mut big_body = "fox ".repeat(16_384);
    let filler = "barbazqux ";
    while big_body.len() + filler.len() <= BODY_BYTES {
        big_body.push_str(filler);
    }
    while big_body.len() < BODY_BYTES {
        big_body.push('z');
    }
    assert_eq!(big_body.len(), BODY_BYTES);

    // Also insert a small matching record in a different group to verify valid snippets still work.
    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".into(),
                body: big_body,
                logical_id: Some("big-fox".into()),
                source_id: SourceId::new("src:big-fox").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(BTreeMap::from([(
                    "group_key".into(),
                    PropertyValue::String("g-fox".into()),
                )])),
            },
            PreparedWrite::Node {
                kind: "note".into(),
                body: "quick brown wolf in café".into(),
                logical_id: Some("small-wolf".into()),
                source_id: SourceId::new("src:small-wolf").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(BTreeMap::from([(
                    "group_key".into(),
                    PropertyValue::String("g-wolf".into()),
                )])),
            },
        ])
        .unwrap();
    engine.drain(10_000).unwrap();

    let collapse = CollapseOptions::new("group_key").unwrap();
    let view = ReadView::default();
    let graph = GraphArmOptions::default();
    let ce = CeSearchOptions::default();
    let mut snip_opts = SnippetOptions::default();
    snip_opts.highlights = true;

    // Sanity check: small grouped query with snippets succeeds and returns highlights.
    let small_res = engine
        .search_reranked_view_with_ce_options(
            "wolf",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &view,
            10,
            Some(&snip_opts),
            &graph,
            false,
            &ce,
            Some(&collapse),
        )
        .expect("small grouped snippet search must succeed");
    assert_eq!(small_res.results.len(), 1);
    let small_snips = small_res.snippets.expect("snippets present");
    assert_eq!(small_snips.len(), 1);
    assert_eq!(small_snips[0].spans.len(), 1);

    // Warm up prepared statements once before measuring.
    let warm = engine
        .search_reranked_view_with_ce_options(
            "fox",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &view,
            10,
            None,
            &graph,
            false,
            &ce,
            Some(&collapse),
        )
        .expect("4 MiB body fits grouped hydration budget without snippets");
    assert_eq!(warm.results.len(), 1);
    assert_eq!(warm.results[0].body.len(), BODY_BYTES);

    // Baseline allocation for grouped search WITHOUT snippets (hydrates the 4 MiB body).
    let (baseline_res, baseline_bytes) = allocated(|| {
        engine.search_reranked_view_with_ce_options(
            "fox",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &view,
            10,
            None,
            &graph,
            false,
            &ce,
            Some(&collapse),
        )
    });
    assert!(baseline_res.is_ok());

    // Measured allocation for grouped search WITH highlight snippets:
    // - In RED (post-allocation row.get::<_, String>(0)), Rust allocates >= 10 MiB extra
    //   for the marked String before returning InvalidArgument.
    // - In GREEN (borrowed row.get_ref(0) pre-check), refusal occurs BEFORE any owned
    //   String copy, so extra allocation above baseline is tiny (< 64 KiB).
    let (highlight_res, highlight_bytes) = allocated(|| {
        engine.search_reranked_view_with_ce_options(
            "fox",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &view,
            10,
            Some(&snip_opts),
            &graph,
            false,
            &ce,
            Some(&collapse),
        )
    });
    match highlight_res {
        Err(EngineError::InvalidArgument { msg }) => {
            assert!(!msg.contains("fox"), "bound error must be content-free, got: {msg}");
        }
        other => panic!("expected Err(InvalidArgument), got {other:?}"),
    }

    let extra_bytes = highlight_bytes.saturating_sub(baseline_bytes);
    assert!(
        extra_bytes < 64 * 1024,
        "EXT-P2-06: highlight refusal must happen BEFORE owned String allocation \
         (baseline={baseline_bytes}, highlight={highlight_bytes}, extra={extra_bytes} >= 64 KiB)"
    );

    opened.engine.close().unwrap();
}
