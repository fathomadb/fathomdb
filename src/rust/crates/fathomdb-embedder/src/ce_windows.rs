use std::sync::OnceLock;

use tokenizers::Tokenizer;

/// Refusal to prepare exact original-byte CE windows without hidden truncation.
#[derive(Clone, Debug, thiserror::Error)]
pub enum WindowPreparationError {
    /// The original query exceeds the pre-tokenization 4096-byte bound.
    #[error("CE window query exceeds 4096 UTF-8 bytes")]
    QueryTooLarge,
    /// The exact query exceeds 128 tokens.
    #[error("CE window query exceeds 128 tokens")]
    QueryTooLong,
    /// The original body exceeds the pre-tokenization 64KiB bound.
    #[error("CE window body exceeds 64KiB")]
    BodyTooLarge,
    /// The body exceeds 16,384 tokens before offset-bearing encoding.
    #[error("CE window body exceeds 16384 tokens")]
    BodyTooManyTokens,
    /// The window count is outside the fixed 1..=4 envelope.
    #[error("CE max_windows must be in 1..=4")]
    InvalidOptions,
    /// A complete sampled word cannot fit in the actual 512-position pair.
    #[error("CE sampled window does not fit 512 packed positions")]
    PackedOverflow,
    /// The tokenizer did not preserve valid original UTF-8 byte coordinates.
    #[error("CE tokenizer returned invalid original-byte offsets")]
    InvalidOffsets,
    /// The fixed tokenizer could not encode an input or configure its clone.
    #[error("CE window tokenizer: {0}")]
    Tokenizer(String),
}

#[derive(Default)]
pub(crate) struct LazyWindowTokenizer {
    prepared: OnceLock<Result<Tokenizer, WindowPreparationError>>,
}

impl LazyWindowTokenizer {
    pub(crate) fn spans(
        &self,
        source: &Tokenizer,
        query: &str,
        body: &str,
        max_windows: u32,
    ) -> Result<Vec<(u32, u32)>, WindowPreparationError> {
        prepare_windows_with(query, body, max_windows, || {
            self.prepared.get_or_init(|| clone_untruncated(source)).as_ref().map_err(Clone::clone)
        })
    }
}

fn validate_bytes(query: &str, body: &str, max_windows: u32) -> Result<(), WindowPreparationError> {
    if query.len() > 4096 {
        return Err(WindowPreparationError::QueryTooLarge);
    }
    if body.len() > 65_536 {
        return Err(WindowPreparationError::BodyTooLarge);
    }
    if !(1..=4).contains(&max_windows) {
        return Err(WindowPreparationError::InvalidOptions);
    }
    Ok(())
}

fn clone_untruncated(source: &Tokenizer) -> Result<Tokenizer, WindowPreparationError> {
    let mut tokenizer = source.clone();
    tokenizer
        .with_truncation(None)
        .map_err(|error| WindowPreparationError::Tokenizer(error.to_string()))?;
    tokenizer.with_padding(None);
    Ok(tokenizer)
}

#[cfg(test)]
fn prepare_windows(
    source: &Tokenizer,
    query: &str,
    body: &str,
    max_windows: u32,
) -> Result<Vec<(u32, u32)>, WindowPreparationError> {
    LazyWindowTokenizer::default().spans(source, query, body, max_windows)
}

fn prepare_windows_with<'a>(
    query: &str,
    body: &str,
    max_windows: u32,
    tokenizer: impl FnOnce() -> Result<&'a Tokenizer, WindowPreparationError>,
) -> Result<Vec<(u32, u32)>, WindowPreparationError> {
    validate_bytes(query, body, max_windows)?;
    let tokenizer = tokenizer()?;
    let encode_error =
        |error: tokenizers::Error| WindowPreparationError::Tokenizer(error.to_string());
    let query_count = tokenizer.encode_fast(query, false).map_err(encode_error)?.len();
    if query_count > 128 {
        return Err(WindowPreparationError::QueryTooLong);
    }
    let full_count = tokenizer.encode_fast((query, body), true).map_err(encode_error)?.len();
    if full_count <= 512 {
        return Ok(vec![(0, body.len() as u32)]);
    }
    // Bound offset storage before asking the library to materialize any offsets.
    let body_count = tokenizer.encode_fast(body, false).map_err(encode_error)?.len();
    if body_count > 16_384 {
        return Err(WindowPreparationError::BodyTooManyTokens);
    }
    let specials = tokenizer.encode_fast(("", ""), true).map_err(encode_error)?.len();
    let budget = 512usize
        .checked_sub(
            query_count.checked_add(specials).ok_or(WindowPreparationError::PackedOverflow)?,
        )
        .filter(|budget| *budget > 0)
        .ok_or(WindowPreparationError::PackedOverflow)?;
    let encoded = tokenizer.encode(body, false).map_err(encode_error)?;
    let offsets = encoded.get_offsets();
    let words = encoded.get_word_ids();
    let count = offsets.len();
    if count == 0
        || count != body_count
        || words.len() != count
        || offsets.iter().any(|&(start, end)| {
            start > end
                || end > body.len()
                || !body.is_char_boundary(start)
                || !body.is_char_boundary(end)
        })
    {
        return Err(WindowPreparationError::InvalidOffsets);
    }
    let same_word = |left: usize, right: usize| matches!((words[left], words[right]), (Some(a), Some(b)) if a == b);
    let mut spans = Vec::with_capacity(max_windows as usize);
    for index in 0..max_windows as usize {
        let terminal = max_windows > 1 && index + 1 == max_windows as usize;
        let mut start = if max_windows == 1 {
            0
        } else {
            index * count.saturating_sub(budget) / (max_windows as usize - 1)
        };
        if terminal {
            while start < count && start > 0 && same_word(start - 1, start) {
                start += 1;
            }
        } else {
            while start > 0 && same_word(start - 1, start) {
                start -= 1;
            }
        }
        if start >= count {
            return Err(WindowPreparationError::PackedOverflow);
        }
        let mut end = count.min(start + budget);
        if terminal {
            end = count;
        } else {
            while end > start && end < count && same_word(end - 1, end) {
                end -= 1;
            }
        }
        if end <= start {
            return Err(WindowPreparationError::PackedOverflow);
        }
        let start_byte = if start == 0 { 0 } else { offsets[start].0 };
        let end_byte = if terminal { body.len() } else { offsets[end - 1].1 };
        if start_byte > end_byte
            || !body.is_char_boundary(start_byte)
            || !body.is_char_boundary(end_byte)
        {
            return Err(WindowPreparationError::InvalidOffsets);
        }
        let original = &body[start_byte..end_byte];
        if tokenizer.encode_fast((query, original), true).map_err(encode_error)?.len() > 512 {
            return Err(WindowPreparationError::PackedOverflow);
        }
        spans.push((start_byte as u32, end_byte as u32));
    }
    spans.sort_unstable();
    spans.dedup();
    Ok(spans)
}

#[cfg(test)]
mod tests;
