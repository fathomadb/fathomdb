use rusqlite::Connection;

use crate::collapse::hydrate::TextLedger;
use crate::fusion::{FusionHit, FusionOwnership};
use crate::identity::derive_stable_id;
use crate::runtime_configuration::{configure_runtime, RuntimeSqliteMode};
use crate::search_types::{SearchHit, SoftFallbackBranch};
use crate::snippet::SnippetOptions;
use crate::snippet_query::{
    parse_marked_bounded, snippets_for_hits, FtsRows, FtsTable, SnippetQueryError,
};

#[test]
fn s58_ext_p2_06_parse_marked_zero_stripped_and_transient_ledger_cap() {
    // 1. Direct cursor verification handles ASCII, multi-byte UTF-8, and corrupt markers.
    let body = "café αβγ delta café";
    let open = '\u{E000}';
    let close = '\u{E001}';
    let marked = format!("{open}café{close} αβγ delta {open}café{close}");
    let spans = parse_marked_bounded(body, &marked, open, close, None).unwrap().unwrap();
    assert_eq!(spans.len(), 2);
    assert_eq!(&body[spans[0].0 as usize..spans[0].1 as usize], "café");
    assert_eq!(&body[spans[1].0 as usize..spans[1].1 as usize], "café");
    assert!(parse_marked_bounded(body, "wrong", open, close, None).unwrap().is_none());
    assert!(parse_marked_bounded(body, &format!("{open}café"), open, close, None)
        .unwrap()
        .is_none());

    // 2. Real SQLite FTS5 repeated-term body verifies transient highlight + spans ledger cap.
    let _ = configure_runtime(RuntimeSqliteMode::Performance);
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE VIRTUAL TABLE search_index USING fts5(body, kind UNINDEXED, write_cursor UNINDEXED);",
    )
    .unwrap();
    // 20,000 occurrences of "alpha ": body is ~120 KiB, highlight adds 6 bytes per match
    // (~240 KiB marked) + 20,000 * 8 bytes (~160 KiB spans) => ~400 KiB transient!
    let repeated_body = "alpha ".repeat(20_000);
    conn.execute(
        "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES(1, ?1, 'note', 1)",
        [&repeated_body],
    )
    .unwrap();

    let hit = FusionHit {
        hit: SearchHit {
            id: derive_stable_id(Some("n:1"), &repeated_body),
            kind: "note".to_string(),
            body: repeated_body,
            score: 1.0,
            branch: SoftFallbackBranch::Text,
            write_cursor: 1,
            source_id: None,
            properties: Default::default(),
            ce_score: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    let mut rows = FtsRows::new();
    rows.insert(hit.key(), (FtsTable::Nodes, 1));
    let opts = SnippetOptions::default();

    // Within cap: succeeds.
    let ok_ledger = TextLedger::new();
    let snips = snippets_for_hits(
        &conn,
        std::slice::from_ref(&hit),
        &rows,
        "alpha",
        &["alpha".to_string()],
        &opts,
        Some(&ok_ledger),
    )
    .expect("transient highlight within 16 MiB ledger cap must succeed");
    assert_eq!(snips.len(), 1);
    assert_eq!(ok_ledger.used(), 4096, "transient check must not permanently charge ledger");

    // Tight ledger (16 MiB - 250 KiB remaining): marked (~240 KiB) fits alone,
    // marked + spans (~400 KiB) exceeds 16 MiB -> MUST fail closed!
    let mut tight_ledger = TextLedger::new();
    tight_ledger.reserve(TextLedger::CAP_BYTES - tight_ledger.used() - 250 * 1024).unwrap();
    let err = snippets_for_hits(
        &conn,
        &[hit],
        &rows,
        "alpha",
        &["alpha".to_string()],
        &opts,
        Some(&tight_ledger),
    )
    .expect_err("EXT-P2-06: transient marked + spans exceeding 16 MiB cap must fail closed");
    assert!(matches!(err, SnippetQueryError::Bound(_)), "expected Bound error, got {err:?}");
}

#[test]
fn s20_ext_p2_06_parse_marked_exact_capacity_boundary_and_one_byte_over() {
    let open = '\u{E000}';
    let close = '\u{E001}';
    let span_size = std::mem::size_of::<(u32, u32)>();

    // Exact boundary at cap_elems = 5 (40 bytes): unclamped doubling from 4 -> 8
    // would allocate 64 bytes and exceed 40; clamped try_reserve_exact must succeed
    // with capacity() * 8 <= 40.
    let body5 = "fox fox fox fox fox";
    let marked5 = format!(
        "{open}fox{close} {open}fox{close} {open}fox{close} {open}fox{close} {open}fox{close}"
    );
    let spans5 = parse_marked_bounded(body5, &marked5, open, close, Some(5 * span_size))
        .expect("exact 5-span capacity boundary must succeed")
        .expect("valid marked text");
    assert_eq!(spans5.len(), 5);
    assert!(
        spans5.capacity() * span_size <= 5 * span_size,
        "EXT-P2-06: Vec::capacity() bytes ({}) must not exceed max_spans_bytes ({})",
        spans5.capacity() * span_size,
        5 * span_size
    );

    // 1 byte under exact boundary (39 bytes) MUST fail closed.
    let err_under = parse_marked_bounded(body5, &marked5, open, close, Some(5 * span_size - 1))
        .expect_err("1 byte under 5-span budget must fail closed");
    assert!(matches!(err_under, crate::errors::EngineError::InvalidArgument { .. }));

    // 6 spans against 5-span budget MUST fail closed.
    let body6 = "fox fox fox fox fox fox";
    let marked6 = format!("{marked5} {open}fox{close}");
    let err_over = parse_marked_bounded(body6, &marked6, open, close, Some(5 * span_size))
        .expect_err("6 spans against 5-span budget must fail closed");
    assert!(matches!(err_over, crate::errors::EngineError::InvalidArgument { .. }));

    // Verify Vec::capacity() never overshoots max_spans_bytes across 1..=20 spans,
    // including powers of two (2, 4, 8, 16) and power-of-two + 1 (3, 5, 9, 17).
    for n in 1..=20usize {
        let body = vec!["a"; n].join(" ");
        let marked = vec![format!("{open}a{close}"); n].join(" ");
        let cap_bytes = n * span_size;
        let spans = parse_marked_bounded(&body, &marked, open, close, Some(cap_bytes))
            .expect("exact n-span budget must succeed")
            .expect("valid marked text");
        assert_eq!(spans.len(), n);
        assert!(
            spans.capacity() * span_size <= cap_bytes,
            "EXT-P2-06: capacity overshoot at n={n}: cap={} ({} bytes) > budget {cap_bytes}",
            spans.capacity(),
            spans.capacity() * span_size
        );
        // 1 byte less must fail closed.
        let err = parse_marked_bounded(&body, &marked, open, close, Some(cap_bytes - 1))
            .expect_err("1 byte under exact n-span budget must fail closed");
        assert!(matches!(err, crate::errors::EngineError::InvalidArgument { .. }));
    }

    // Zero-span budget succeeds for 0 matches, fails for 1 match.
    assert_eq!(
        parse_marked_bounded("plain text", "plain text", open, close, Some(0)).unwrap(),
        Some(Vec::new())
    );
    assert!(
        parse_marked_bounded("fox", &format!("{open}fox{close}"), open, close, Some(0)).is_err()
    );

    // Multibyte Unicode (emoji + accented + CJK) exact byte offsets under tight cap.
    let uni_body = "🦀 café 日本語 🦀";
    let uni_marked = format!("{open}🦀{close} {open}café{close} 日本語 {open}🦀{close}");
    let uni_spans = parse_marked_bounded(uni_body, &uni_marked, open, close, Some(3 * span_size))
        .unwrap()
        .unwrap();
    assert_eq!(uni_spans.len(), 3);
    assert!(uni_spans.capacity() * span_size <= 3 * span_size);
    assert_eq!(&uni_body[uni_spans[0].0 as usize..uni_spans[0].1 as usize], "🦀");
    assert_eq!(&uni_body[uni_spans[1].0 as usize..uni_spans[1].1 as usize], "café");
    assert_eq!(&uni_body[uni_spans[2].0 as usize..uni_spans[2].1 as usize], "🦀");
}

#[test]
fn s20_ext_p2_06_high_density_fox_expansion_and_multi_hit_and_multi_term_refinement() {
    let _ = configure_runtime(RuntimeSqliteMode::Performance);
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE VIRTUAL TABLE search_index USING fts5(body, kind UNINDEXED, write_cursor UNINDEXED);",
    )
    .unwrap();

    // 1a. High-density repeated "fox " (20,000 occurrences = 80 KiB body -> 200 KiB highlighted,
    //     exact 2.5x marker expansion): fits hydration budget (150 KiB left), fails after highlight.
    let dense_fox = "fox ".repeat(20_000);
    assert_eq!(dense_fox.len(), 80_000);
    conn.execute(
        "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES(1, ?1, 'note', 1)",
        [&dense_fox],
    )
    .unwrap();

    let fox_hit = FusionHit {
        hit: SearchHit {
            id: derive_stable_id(Some("n:fox"), &dense_fox),
            kind: "note".to_string(),
            body: dense_fox,
            score: 1.0,
            branch: SoftFallbackBranch::Text,
            write_cursor: 1,
            source_id: None,
            properties: Default::default(),
            ce_score: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    let mut rows = FtsRows::new();
    rows.insert(fox_hit.key(), (FtsTable::Nodes, 1));
    let mut fox_ledger = TextLedger::new();
    // Leave 150 KiB remaining: 80 KiB body fits, 200 KiB 2.5x highlighted string exceeds cap.
    fox_ledger.reserve(TextLedger::CAP_BYTES - fox_ledger.used() - 150_000).unwrap();
    let err = snippets_for_hits(
        &conn,
        &[fox_hit],
        &rows,
        "fox",
        &["fox".to_string()],
        &SnippetOptions::default(),
        Some(&fox_ledger),
    )
    .expect_err("2.5x fox highlight expansion exceeding remaining ledger must fail closed");
    match err {
        SnippetQueryError::Bound(crate::errors::EngineError::InvalidArgument { msg }) => {
            assert!(!msg.contains("fox"), "bound error must be content-free, got: {msg}");
        }
        other => panic!("expected content-free Bound(InvalidArgument), got {other:?}"),
    }

    // 1b. Large 5 MiB body (fits 11.5 MiB retained hydration, fails when highlight adds > 4.5 MiB).
    const FIVE_MIB: usize = 5 * 1024 * 1024;
    let mut five_mib_body = "fox ".repeat(8_192);
    let filler = "paddingtext ";
    while five_mib_body.len() + filler.len() <= FIVE_MIB {
        five_mib_body.push_str(filler);
    }
    while five_mib_body.len() < FIVE_MIB {
        five_mib_body.push('x');
    }
    conn.execute(
        "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES(4, ?1, 'note', 4)",
        [&five_mib_body],
    )
    .unwrap();
    let five_mib_hit = FusionHit {
        hit: SearchHit {
            id: derive_stable_id(Some("n:5mib"), &five_mib_body),
            kind: "note".to_string(),
            body: five_mib_body,
            score: 1.0,
            branch: SoftFallbackBranch::Text,
            write_cursor: 4,
            source_id: None,
            properties: Default::default(),
            ce_score: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    rows.insert(five_mib_hit.key(), (FtsTable::Nodes, 4));
    let mut five_mib_ledger = TextLedger::new();
    five_mib_ledger.reserve(11 * 1024 * 1024 + 512 * 1024).unwrap();
    let err_5m = snippets_for_hits(
        &conn,
        &[five_mib_hit],
        &rows,
        "fox",
        &["fox".to_string()],
        &SnippetOptions::default(),
        Some(&five_mib_ledger),
    )
    .expect_err("5 MiB highlight exceeding 16 MiB cap must fail closed");
    assert!(matches!(err_5m, SnippetQueryError::Bound(_)));

    // 2. Multiple grouped hits sharing one TextLedger + multi-term Rule 3 refinement
    //    accounting for spans.capacity() and outer term_spans Vec capacity.
    let pad = "filler ".repeat(120); // ~840 bytes > default max_bytes (256)
    let multi_body = format!("alpha {pad} café {pad} beta");
    conn.execute(
        "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES(2, ?1, 'note', 2)",
        [&multi_body],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES(3, ?1, 'note', 3)",
        [&multi_body],
    )
    .unwrap();

    let hit2 = FusionHit {
        hit: SearchHit {
            id: derive_stable_id(Some("n:2"), &multi_body),
            kind: "note".to_string(),
            body: multi_body.clone(),
            score: 1.0,
            branch: SoftFallbackBranch::Text,
            write_cursor: 2,
            source_id: None,
            properties: Default::default(),
            ce_score: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    let hit3 = FusionHit {
        hit: SearchHit {
            id: derive_stable_id(Some("n:3"), &multi_body),
            kind: "note".to_string(),
            body: multi_body.clone(),
            score: 0.9,
            branch: SoftFallbackBranch::Text,
            write_cursor: 3,
            source_id: None,
            properties: Default::default(),
            ce_score: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    let mut rows2 = FtsRows::new();
    rows2.insert(hit2.key(), (FtsTable::Nodes, 2));
    rows2.insert(hit3.key(), (FtsTable::Nodes, 3));

    let terms = vec!["alpha".to_string(), "beta".to_string()];
    let opts = SnippetOptions { max_bytes: 64, max_windows: 2, ..Default::default() };

    // Shared ledger with enough room for both hits (each transient check releases after hit).
    let shared_ok = TextLedger::new();
    let snips = snippets_for_hits(
        &conn,
        &[hit2.clone(), hit3.clone()],
        &rows2,
        "alpha OR beta",
        &terms,
        &opts,
        Some(&shared_ok),
    )
    .expect("two multi-term hits within cap must succeed");
    assert_eq!(snips.len(), 2);
    assert_eq!(shared_ok.used(), 4096);

    // Exact tight budget where combined match_spans succeeds (marked_len + 2*8),
    // AND per-term pass without outer term_spans Vec capacity would falsely fit
    // (16 + term_marked + 8), but accounting for outer Vec<Vec<(u32, u32)>> capacity
    // (2 * 24 = 48 bytes) MUST fail closed!
    let combined_marked_len = multi_body.len() + 12;
    let combined_spans_bytes = 2 * std::mem::size_of::<(u32, u32)>();
    let term_marked_len = multi_body.len() + 6;
    let outer_vec_bytes = terms.len() * std::mem::size_of::<Vec<(u32, u32)>>();
    let without_outer =
        combined_spans_bytes + terms.len() * std::mem::size_of::<(u32, u32)>() + term_marked_len;
    let with_outer = without_outer + outer_vec_bytes;
    // Pick allow strictly between max(combined, without_outer) and with_outer.
    let allow = (combined_marked_len + combined_spans_bytes).max(without_outer) + 4;
    assert!(
        allow < with_outer,
        "test setup invariant: allow={allow} must be < with_outer={with_outer}"
    );
    let mut tight = TextLedger::new();
    tight.reserve(TextLedger::CAP_BYTES - tight.used() - allow).unwrap();
    let err =
        snippets_for_hits(&conn, &[hit2], &rows2, "alpha OR beta", &terms, &opts, Some(&tight))
            .expect_err(
                "Rule 3 multi-term refinement must account for outer term_spans Vec capacity",
            );
    assert!(matches!(err, SnippetQueryError::Bound(_)));
}
