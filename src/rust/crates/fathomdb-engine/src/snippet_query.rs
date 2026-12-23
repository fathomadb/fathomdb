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
            drop(approximate);
            term_pool -= terms.len();
            let spans_bytes = spans
                .capacity()
                .checked_mul(std::mem::size_of::<(u32, u32)>())
                .ok_or_else(crate::collapse::bound_error)?;
            let outer_min_bytes = terms
                .len()
                .checked_mul(std::mem::size_of::<Vec<(u32, u32)>>())
                .ok_or_else(crate::collapse::bound_error)?;
            let mut live_spans_bytes = spans_bytes
                .checked_add(outer_min_bytes)
                .ok_or_else(crate::collapse::bound_error)?;
            if let Some(ledger) = ledger {
                ledger.check_transient(live_spans_bytes)?;
            }
            let mut term_spans: Vec<Vec<(u32, u32)>> = Vec::new();
            term_spans
                .try_reserve_exact(terms.len())
                .map_err(|_| crate::collapse::bound_error())?;
            let outer_bytes = term_spans
                .capacity()
                .checked_mul(std::mem::size_of::<Vec<(u32, u32)>>())
                .ok_or_else(crate::collapse::bound_error)?;
            live_spans_bytes =
                spans_bytes.checked_add(outer_bytes).ok_or_else(crate::collapse::bound_error)?;
            if let Some(ledger) = ledger {
                ledger.check_transient(live_spans_bytes)?;
            }
            for term in terms {
                let ts = match_spans(tx, table, rowid, term, &hit.body, ledger, live_spans_bytes)?
                    .unwrap_or_default();
                let ts_bytes = ts
                    .capacity()
                    .checked_mul(std::mem::size_of::<(u32, u32)>())
                    .ok_or_else(crate::collapse::bound_error)?;
                live_spans_bytes = live_spans_bytes
                    .checked_add(ts_bytes)
                    .ok_or_else(crate::collapse::bound_error)?;
                if let Some(ledger) = ledger {
                    ledger.check_transient(live_spans_bytes)?;
                }
                term_spans.push(ts);
            }
            Ok(snippet_for_terms(&hit.body, &spans, &term_spans, options))
        })
        .collect()
}

type MatchSpansOutcome = Result<Option<Vec<(u32, u32)>>, SnippetQueryError>;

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
) -> MatchSpansOutcome {
    // The first pair whose code points are both absent from the body; none
    // free means no highlighting, so the hit gets the record start.
    let Some((open, close)) =
        MARKERS.into_iter().find(|&(open, close)| !body.contains(open) && !body.contains(close))
    else {
        return Ok(None);
    };
    let mut open_buf = [0u8; 4];
    let mut close_buf = [0u8; 4];
    let open_str: &str = open.encode_utf8(&mut open_buf);
    let close_str: &str = close.encode_utf8(&mut close_buf);

    let outcome: Option<MatchSpansOutcome> = tx
        .prepare_cached(table.highlight_sql())?
        .query_row(rusqlite::params![open_str, close_str, match_expression, rowid], |row| {
            let bytes = match row.get_ref(0)? {
                rusqlite::types::ValueRef::Null => return Ok(Ok(None)),
                rusqlite::types::ValueRef::Text(bytes) => bytes,
                other => {
                    return Err(rusqlite::Error::InvalidColumnType(
                        0,
                        "highlight".to_string(),
                        other.data_type(),
                    ));
                }
            };
            let marked_len = bytes.len();
            let max_spans_bytes = if let Some(ledger) = ledger {
                let Some(base) = held_transient_bytes.checked_add(marked_len) else {
                    return Ok(Err(SnippetQueryError::Bound(crate::collapse::bound_error())));
                };
                if let Err(err) = ledger.check_transient(base) {
                    return Ok(Err(SnippetQueryError::Bound(err)));
                }
                let Some(used_plus_base) =
                    ledger.used().checked_add(base).filter(|total| *total <= TextLedger::CAP_BYTES)
                else {
                    return Ok(Err(SnippetQueryError::Bound(crate::collapse::bound_error())));
                };
                Some(TextLedger::CAP_BYTES - used_plus_base)
            } else {
                None
            };
            let marked = std::str::from_utf8(bytes).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })?;
            let spans = match parse_marked_bounded(body, marked, open, close, max_spans_bytes) {
                Ok(Some(spans)) => spans,
                Ok(None) => return Ok(Ok(None)),
                Err(err) => return Ok(Err(SnippetQueryError::Bound(err))),
            };
            if let Some(ledger) = ledger {
                let Some(total_transient) = spans
                    .capacity()
                    .checked_mul(std::mem::size_of::<(u32, u32)>())
                    .and_then(|spans_bytes| {
                        held_transient_bytes.checked_add(marked_len)?.checked_add(spans_bytes)
                    })
                else {
                    return Ok(Err(SnippetQueryError::Bound(crate::collapse::bound_error())));
                };
                if let Err(err) = ledger.check_transient(total_transient) {
                    return Ok(Err(SnippetQueryError::Bound(err)));
                }
            }
            Ok(Ok(Some(spans)))
        })
        .optional()?;
    match outcome {
        Some(res) => res,
        None => Ok(None),
    }
}

/// Parses `marked` once, left to right, without allocating a stripped copy of
/// `body`: each non-marker character is verified directly against a byte cursor
/// into `body`, and each marker's cursor offset is a span boundary in `body`.
pub(crate) fn parse_marked_bounded(
    body: &str,
    marked: &str,
    open: char,
    close: char,
    max_spans_bytes: Option<usize>,
) -> Result<Option<Vec<(u32, u32)>>, EngineError> {
    const SPAN_BYTES: usize = std::mem::size_of::<(u32, u32)>();
    let cap_elems = max_spans_bytes.map(|cap| cap / SPAN_BYTES);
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
            if let (Some(cap_bytes), Some(max_elems)) = (max_spans_bytes, cap_elems) {
                if spans.len() >= max_elems {
                    return Err(crate::collapse::bound_error());
                }
                if spans.len() == spans.capacity() {
                    let target_cap = spans.capacity().max(2).saturating_mul(2).min(max_elems);
                    let additional = target_cap - spans.len();
                    spans
                        .try_reserve_exact(additional)
                        .map_err(|_| crate::collapse::bound_error())?;
                    let reserved_bytes = spans
                        .capacity()
                        .checked_mul(SPAN_BYTES)
                        .ok_or_else(crate::collapse::bound_error)?;
                    if reserved_bytes > cap_bytes {
                        return Err(crate::collapse::bound_error());
                    }
                }
            } else if spans.len() == spans.capacity() {
                spans.try_reserve(1).map_err(|_| crate::collapse::bound_error())?;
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
