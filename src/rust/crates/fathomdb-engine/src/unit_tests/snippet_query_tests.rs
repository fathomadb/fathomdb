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
