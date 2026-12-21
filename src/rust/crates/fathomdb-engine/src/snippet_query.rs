//! EP-17 match spans from the live FTS index, for the final hits of one
//! search (`dev/design/agent-access/match-centred-snippets.md` §§ 6.1, 7.2).
//!
//! Runs on the search's reader transaction after truncation and the identity
//! pass, with read-only point queries only, each constrained to the hit's FTS
//! rowid: one combined `highlight()` per hit and, from a second pool, one per
//! term for the rule-3 exact-identity pass.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};

use crate::collapse::hydrate::TextLedger;
use crate::errors::EngineError;
use crate::fusion::{FusionHit, RecordKey};
use crate::snippet::{snippet_for, snippet_for_terms, SnippetOptions, SnippetV1};

/// Error returned by [`snippets_for_hits`].
#[derive(Debug)]
pub(crate) enum SnippetQueryError {
    Sqlite(rusqlite::Error),
    Bound(EngineError),
}

impl From<rusqlite::Error> for SnippetQueryError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

impl From<EngineError> for SnippetQueryError {
    fn from(value: EngineError) -> Self {
        Self::Bound(value)
    }
}

/// The FTS table a text hit came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FtsTable {
    Nodes,
    Edges,
}

impl FtsTable {
    fn highlight_sql(self) -> &'static str {
        match self {
            Self::Nodes => {
                "SELECT highlight(search_index, 0, ?1, ?2) FROM search_index \
                 WHERE search_index MATCH ?3 AND rowid = ?4"
            }
            Self::Edges => {
                "SELECT highlight(search_index_edges, 0, ?1, ?2) FROM search_index_edges \
                 WHERE search_index_edges MATCH ?3 AND rowid = ?4"
            }
        }
    }
}

/// The search-local map from a selected record key to its FTS row.
pub(crate) type FtsRows = HashMap<RecordKey, (FtsTable, i64)>;

/// Marker pairs in preference order (§ 6.1): private use, then the last
/// private-use pair, then noncharacters. Private-use glyphs occur in real
/// text (Nerd Fonts, Powerline), hence a list rather than one pair.
const MARKERS: [(char, char); 3] =
    [('\u{E000}', '\u{E001}'), ('\u{F8FE}', '\u{F8FF}'), ('\u{FDD0}', '\u{FDD1}')];

/// One snippet per hit, in order.
///
/// When `ledger` is `Some`, each FTS5 `highlight()` response and its parsed
/// `(u32, u32)` span vectors are checked transiently against the `16 MiB`
/// [`TextLedger`] cap so repeated-term highlight expansions fail closed.
pub(crate) fn snippets_for_hits(
    tx: &Connection,
    hits: &[FusionHit],
    rows: &FtsRows,
    match_expression: &str,
    terms: &[String],
    options: &SnippetOptions,
    ledger: Option<&TextLedger>,
) -> Result<Vec<SnippetV1>, SnippetQueryError> {
    // `max_point_queries` caps the hits that get a combined span query, in
    // rank order; a hit cap, not a time cap, keeps the output deterministic
    // (§ 6.5). The rule-3 per-term pass draws on a second pool of the same
    // size, so a search issues at most 2 × `max_point_queries` point queries
    // whatever the number of terms.
    let mut budget = usize::from(options.max_point_queries);
    let mut term_pool = usize::from(options.max_point_queries);
    hits.iter()
        .map(|hit| {
            // Rule 0: spans are needed only to cut the body or to highlight.
            let needs_spans = hit.body.len() > options.max_bytes as usize || options.highlights;
            let row = rows.get(&hit.key()).filter(|_| needs_spans && budget > 0);
            let Some(&(table, rowid)) = row else {
                return Ok(snippet_for(&hit.body, &[], options));
            };
            budget -= 1;
            let spans = match_spans(tx, table, rowid, match_expression, &hit.body, ledger, 0)?
                .unwrap_or_default();
            let approximate = snippet_for(&hit.body, &spans, options);
            // Rule 3: exact identity only where it can change the choice — a
            // body over budget, more than one term, and a span outside every
            // window. It costs one query per term from the per-term pool, all
            // or nothing: a hit the pool cannot cover keeps the approximate
            // snippet.
            let misses_a_span = approximate
                .spans
                .iter()
                .any(|&(a, b)| !approximate.windows.iter().any(|&(wa, wb)| wa <= a && b <= wb));
            if hit.body.len() <= options.max_bytes as usize
                || terms.len() < 2
                || !misses_a_span
                || term_pool < terms.len()
            {
                return Ok(approximate);
            }
            term_pool -= terms.len();
            let mut live_spans_bytes =
                spans.len().saturating_mul(std::mem::size_of::<(u32, u32)>());
            let mut term_spans = Vec::with_capacity(terms.len());
            for term in terms {
                let ts = match_spans(tx, table, rowid, term, &hit.body, ledger, live_spans_bytes)?
                    .unwrap_or_default();
                live_spans_bytes = live_spans_bytes
                    .saturating_add(ts.len().saturating_mul(std::mem::size_of::<(u32, u32)>()));
                if let Some(ledger) = ledger {
                    ledger.check_transient(live_spans_bytes)?;
                }
                term_spans.push(ts);
            }
            Ok(snippet_for_terms(&hit.body, &spans, &term_spans, options))
        })
        .collect()
}

/// The spans `match_expression` marks in the row's body, or `None` when the
/// marked text does not strip back to `body`.
fn match_spans(
    tx: &Connection,
    table: FtsTable,
    rowid: i64,
    match_expression: &str,
    body: &str,
    ledger: Option<&TextLedger>,
    held_transient_bytes: usize,
) -> Result<Option<Vec<(u32, u32)>>, SnippetQueryError> {
    // The first pair whose code points are both absent from the body; none
    // free means no highlighting, so the hit gets the record start.
    let Some((open, close)) =
        MARKERS.into_iter().find(|&(open, close)| !body.contains(open) && !body.contains(close))
    else {
        return Ok(None);
    };
    let marked: Option<String> = tx
        .prepare_cached(table.highlight_sql())?
        .query_row(
            rusqlite::params![open.to_string(), close.to_string(), match_expression, rowid],
            |row| row.get(0),
        )
        .optional()?;
    let Some(marked) = marked else {
        return Ok(None);
    };
    let max_spans_bytes = if let Some(ledger) = ledger {
        let base = held_transient_bytes.saturating_add(marked.len());
        ledger.check_transient(base)?;
        Some(TextLedger::CAP_BYTES.saturating_sub(ledger.used()).saturating_sub(base))
    } else {
        None
    };
    let Some(spans) = parse_marked_bounded(body, &marked, open, close, max_spans_bytes)? else {
        return Ok(None);
    };
    if let Some(ledger) = ledger {
        let spans_bytes = spans.len().saturating_mul(std::mem::size_of::<(u32, u32)>());
        ledger.check_transient(
            held_transient_bytes.saturating_add(marked.len()).saturating_add(spans_bytes),
        )?;
    }
    Ok(Some(spans))
}

/// Parses `marked` once, left to right, without allocating a stripped copy of
/// `body`: each non-marker character is verified directly against a byte cursor
/// into `body`, and each marker's cursor offset is a span boundary in `body`.
fn parse_marked_bounded(
    body: &str,
    marked: &str,
    open: char,
    close: char,
    max_spans_bytes: Option<usize>,
) -> Result<Option<Vec<(u32, u32)>>, EngineError> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut body_offset = 0usize;
    let body_bytes = body.as_bytes();
    let mut utf8_buf = [0u8; 4];
    for c in marked.chars() {
        if c == open {
            if start.replace(body_offset).is_some() {
                return Ok(None);
            }
        } else if c == close {
            let Some(s) = start.take() else {
                return Ok(None);
            };
            let (Ok(s_u32), Ok(e_u32)) = (u32::try_from(s), u32::try_from(body_offset)) else {
                return Ok(None);
            };
            if let Some(cap) = max_spans_bytes {
                let next_bytes =
                    spans.len().saturating_add(1).saturating_mul(std::mem::size_of::<(u32, u32)>());
                if next_bytes > cap {
                    return Err(crate::collapse::bound_error());
                }
            }
            spans.push((s_u32, e_u32));
        } else {
            let encoded = c.encode_utf8(&mut utf8_buf).as_bytes();
            let Some(end) = body_offset.checked_add(encoded.len()) else {
                return Ok(None);
            };
            if body_bytes.get(body_offset..end) != Some(encoded) {
                return Ok(None);
            }
            body_offset = end;
        }
    }
    Ok((start.is_none() && body_offset == body_bytes.len()).then_some(spans))
}

#[cfg(test)]
#[test]
fn s58_ext_p2_06_parse_marked_zero_stripped_and_transient_ledger_cap() {
    use crate::fusion::FusionOwnership;
    use crate::identity::derive_stable_id;
    use crate::runtime_configuration::{configure_runtime, RuntimeSqliteMode};
    use crate::search_types::{SearchHit, SoftFallbackBranch};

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
