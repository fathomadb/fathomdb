//! Zero-drift prefix pre-truncation for BERT WordPiece tokenizers.
//!
//! HuggingFace `tokenizers` runs full normalization (`BertNormalizer`),
//! pre-tokenization (`BertPreTokenizer`), and greedy `WordPiece` lookup across
//! the **entire** input string *before* `TruncationParams { max_length: 512 }`
//! discards tokens beyond the 512-slot window. On a reranker batch of 40
//! passages of 50–100 KB each (~1M tokens), tokenizing the discarded tail
//! dominates query latency even on GPU.
//!
//! [`pretruncate_for_bert`] returns a UTF-8 prefix `&text[..cut]` guaranteed to
//! produce **at least** `min_tokens` BERT WordPiece tokens (or the full string
//! if shorter), without splitting a word or special token in half. Because
//! every counted unit is strictly preserved by `BertNormalizer` and emits at
//! least one WordPiece token (never zero), downstream BERT truncation produces
//! bit-identical token IDs, type IDs, and attention masks.

/// Exact CJK ideograph ranges padded with spaces by `tokenizers`' `BertNormalizer`
/// (`is_chinese_char`). Note that `0x2B920..=0x2CEAF` (not `0x2B820`) matches
/// `tokenizers::normalizers::bert::is_chinese_char` (inherited from Google BERT).
/// Each matching scalar value becomes its own pre-token and therefore emits at
/// least one WordPiece token.
#[inline]
fn is_bert_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B920..=0x2CEAF
            | 0xF900..=0xFAFF
            | 0x2F800..=0x2FA1F
    )
}

/// Exact whitespace predicate matching `tokenizers`' `BertNormalizer`:
/// `BertNormalizer::do_clean_text` strips control characters (`Cc`, including
/// `\x0B` VT, `\x0C` FF, and `\u{0085}` NEL) *before* replacing whitespace with
/// `' '`, only exempting `'\t' | '\n' | '\r'`. Treating `\x0B`/`\x0C`/`\u{0085}`
/// as non-whitespace prevents splitting words or over-counting tokens when
/// `BertNormalizer` removes them.
#[inline]
fn is_bert_whitespace(c: char) -> bool {
    match c {
        ' ' | '\t' | '\n' | '\r' => true,
        '\x0B' | '\x0C' | '\u{0085}' => false,
        _ => c.is_whitespace(),
    }
}

/// ASCII punctuation delimiters that `BertPreTokenizer` always isolates into
/// standalone single-character tokens and that never occur inside BERT special
/// tokens (`[CLS]`, `[SEP]`, `[UNK]`, `[PAD]`, `[MASK]`, `[unused*]`, `<s>`,
/// `</s>`, `<pad>`). Counting these lets dense minified JSON/CSV without
/// spaces pre-truncate safely as well.
#[inline]
fn is_safe_split_punct(c: char) -> bool {
    matches!(c, ',' | ';' | '{' | '}' | '(' | ')')
}

/// Return a UTF-8 prefix of `text` guaranteed to yield at least `min_tokens`
/// BERT WordPiece tokens (or `text` unchanged when shorter).
///
/// Safety invariants:
/// 1. Only whitespace-delimited segments containing at least one ASCII graphic
///    character (`'!'..='~'`), isolated safe split punctuation (`is_safe_split_punct`),
///    and BERT CJK ideographs (`is_bert_cjk_char`) increment the guaranteed token
///    counter — control chars, whitespace, and Unicode combining marks never
///    inflate the count.
/// 2. Cuts happen strictly at a whitespace boundary or immediately after a CJK
///    character or safe split punctuation delimiter, so neither a WordPiece
///    word nor a bracketed/angle-bracketed special token is ever split mid-token.
#[must_use]
pub(crate) fn pretruncate_for_bert(text: &str, min_tokens: usize) -> &str {
    // Fast path: even at 2 bytes/token (e.g. single-letter space-separated words),
    // strings shorter than `min_tokens * 2` rarely exceed the window; skip scan.
    if min_tokens == 0 || text.len() <= min_tokens.saturating_mul(2) {
        return text;
    }

    let mut units = 0usize;
    let mut in_graphic_segment = false;

    for (byte_idx, ch) in text.char_indices() {
        if is_bert_whitespace(ch) {
            if in_graphic_segment {
                units += 1;
                in_graphic_segment = false;
            }
            if units >= min_tokens {
                return &text[..byte_idx];
            }
        } else if is_bert_cjk_char(ch) {
            if in_graphic_segment {
                units += 1;
                in_graphic_segment = false;
            }
            units += 1;
            if units >= min_tokens {
                return &text[..byte_idx + ch.len_utf8()];
            }
        } else if is_safe_split_punct(ch) {
            if in_graphic_segment {
                units += 1;
                in_graphic_segment = false;
            }
            units += 1;
            if units >= min_tokens {
                return &text[..byte_idx + 1];
            }
        } else if ch.is_ascii_graphic() {
            in_graphic_segment = true;
        }
    }

    text
}

#[cfg(test)]
mod unit_tests {
    use super::pretruncate_for_bert;

    #[test]
    fn pretruncate_preserves_short_strings_and_respects_utf8_boundaries() {
        assert_eq!(pretruncate_for_bert("", 512), "");
        assert_eq!(pretruncate_for_bert("hello world", 512), "hello world");
        let long = "alpha beta gamma ".repeat(600);
        let cut = pretruncate_for_bert(&long, 520);
        assert!(cut.len() < long.len());
        assert!(long.is_char_boundary(cut.len()));
    }
}

#[cfg(all(test, any(feature = "default-embedder", feature = "default-reranker")))]
mod tests {
    use super::pretruncate_for_bert;
    use tokenizers::models::wordpiece::WordPiece;
    use tokenizers::normalizers::BertNormalizer;
    use tokenizers::pre_tokenizers::bert::BertPreTokenizer;
    use tokenizers::processors::bert::BertProcessing;
    use tokenizers::{AddedToken, Tokenizer, TruncationParams};

    const MAX_LEN: usize = 512;

    fn synthetic_bert_tokenizer() -> Tokenizer {
        let tokens = [
            "[PAD]", "[UNK]", "[CLS]", "[SEP]", "[MASK]", "the", "quick", "brown", "fox", "jumps",
            "over", "lazy", "dog", "cafe", "resume", "naive", "hello", "world", ",", ";", "{", "}",
            "(", ")", ":", "\"", "key", "val", "中", "文", "测", "试", "query", "term", "alpha",
            "beta", "gamma", "delta", "##s", "##ing", "##ed",
        ];
        let vocab =
            tokens.iter().enumerate().map(|(idx, tok)| ((*tok).to_string(), idx as u32)).collect();
        let wp = WordPiece::builder().vocab(vocab).unk_token("[UNK]".to_string()).build().unwrap();
        let mut tok = Tokenizer::new(wp);
        tok.with_normalizer(Some(BertNormalizer::new(true, true, Some(true), true)));
        tok.with_pre_tokenizer(Some(BertPreTokenizer));
        tok.with_post_processor(Some(BertProcessing::new(
            ("[SEP]".to_string(), 3),
            ("[CLS]".to_string(), 2),
        )));
        tok.add_special_tokens(&[
            AddedToken::from("[PAD]", true),
            AddedToken::from("[UNK]", true),
            AddedToken::from("[CLS]", true),
            AddedToken::from("[SEP]", true),
            AddedToken::from("[MASK]", true),
        ]);
        tok.with_truncation(Some(TruncationParams { max_length: MAX_LEN, ..Default::default() }))
            .unwrap();
        tok
    }

    fn assert_single_identical(tok: &Tokenizer, text: &str) {
        let full = tok.encode(text, true).unwrap();
        let pre = pretruncate_for_bert(text, MAX_LEN + 8);
        let fast = tok.encode(pre, true).unwrap();
        assert_eq!(full.get_ids(), fast.get_ids(), "ids diverged");
        assert_eq!(full.get_type_ids(), fast.get_type_ids(), "type_ids diverged");
        assert_eq!(full.get_attention_mask(), fast.get_attention_mask(), "attn diverged");
    }

    fn assert_pair_identical(tok: &Tokenizer, query: &str, passage: &str) {
        let full = tok.encode((query, passage), true).unwrap();
        let q_enc = tok.encode(query, false).unwrap();
        let pre = if q_enc.get_overflowing().is_empty() {
            let budget = MAX_LEN.max(q_enc.len().saturating_add(2)).saturating_add(8);
            pretruncate_for_bert(passage, budget)
        } else {
            passage
        };
        let fast = tok.encode((query, pre), true).unwrap();
        assert_eq!(full.get_ids(), fast.get_ids(), "pair ids diverged");
        assert_eq!(full.get_type_ids(), fast.get_type_ids(), "pair type_ids diverged");
        assert_eq!(full.get_attention_mask(), fast.get_attention_mask(), "pair attn diverged");
    }

    #[test]
    fn pretruncate_is_bit_identical_across_adversarial_corpus() {
        let tok = synthetic_bert_tokenizer();

        let cases = [
            String::new(),
            "   \t\n\r   ".to_string(),
            "\0\u{FFFD}\u{200B}".repeat(2000) + " the quick brown fox " + &"jumps ".repeat(2000),
            "The quick brown fox jumps over the lazy dog. ".repeat(2_000), // ~90 KB ASCII
            "Café résumé naïve über façade! ".repeat(2_500),               // ~85 KB accented
            "中文测试中文测试中文测试".repeat(3_000),                      // ~108 KB spaceless CJK
            format!("{{{}}}", "\"key\":\"val\",".repeat(6_000)),           // ~72 KB minified JSON
            "[CLS] [SEP] [UNK] [MASK] [PAD] alpha beta ".repeat(1_500),    // special tokens
            "a".repeat(200) + &" word".repeat(1_000), // long single UNK + words
            "a\x0C".repeat(600) + " the quick brown fox " + &"jumps ".repeat(600), // PDF FF (Cc)
            "a\x0Bb\u{0085}".repeat(400) + " alpha beta " + &"gamma ".repeat(600), // VT + NEL (Cc)
            format!("{}word1\x0Cword2 {}", "alpha ".repeat(519), "beta ".repeat(200)), // FF at cut
            "\u{2B820}".repeat(600) + " alpha beta gamma " + &"delta ".repeat(600), // CJK Ext E excluded
        ];

        for text in &cases {
            assert_single_identical(&tok, text);
            assert_pair_identical(&tok, "query term alpha beta", text);
            // Medium query (~180 tokens)
            assert_pair_identical(&tok, &"query term alpha ".repeat(60), text);
            // Long query (~360 tokens > 254, exercises LongestFirst alternating trim!)
            assert_pair_identical(&tok, &"query term beta ".repeat(120), text);
            // Exact boundary length query (~510 tokens)
            assert_pair_identical(&tok, &"query ".repeat(510), text);
            // Overflowing query (> 512 tokens)
            assert_pair_identical(&tok, &"query ".repeat(600), text);
        }
    }

    #[test]
    fn pretruncate_matches_cached_real_tokenizers_when_present_and_cuts_100kb_latency() {
        let home = std::env::var("HOME").unwrap_or_default();
        let candidates = [
            format!("{home}/.cache/fathomdb/reranker/0290849b0459/tokenizer.json"),
            format!("{home}/.cache/fathomdb/embedders/0b2926f8a9b1/tokenizer.json"),
        ];
        let long_passage = "Quarterly architecture telemetry review covering hybrid retrieval, \
                            packed binary vector quantization, cross-encoder reranking latency, \
                            and provenance verification across multi-tenant documents. "
            .repeat(400); // ~78 KB
        assert!(long_passage.len() > 70_000);

        for path in candidates {
            if !std::path::Path::new(&path).is_file() {
                continue;
            }
            let mut tok = Tokenizer::from_file(&path).unwrap();
            tok.with_truncation(Some(TruncationParams {
                max_length: MAX_LEN,
                ..Default::default()
            }))
            .unwrap();

            assert_single_identical(&tok, &long_passage);
            assert_pair_identical(&tok, "hybrid retrieval cross encoder latency", &long_passage);
            assert_pair_identical(&tok, &"telemetry review ".repeat(180), &long_passage);

            let t0 = std::time::Instant::now();
            for _ in 0..40 {
                let _ =
                    tok.encode(("hybrid retrieval latency", long_passage.as_str()), true).unwrap();
            }
            let full_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let t1 = std::time::Instant::now();
            let q_enc = tok.encode_fast("hybrid retrieval latency", false).unwrap();
            let budget = MAX_LEN.max(q_enc.len().saturating_add(2)).saturating_add(8);
            let pairs: Vec<(&str, &str)> = (0..40)
                .map(|_| ("hybrid retrieval latency", pretruncate_for_bert(&long_passage, budget)))
                .collect();
            let batch = tok.encode_batch_fast(pairs, true).unwrap();
            let fast_ms = t1.elapsed().as_secs_f64() * 1000.0;
            let ref_enc =
                tok.encode(("hybrid retrieval latency", long_passage.as_str()), true).unwrap();
            assert_eq!(batch[0].get_ids(), ref_enc.get_ids());
            eprintln!(
                "tokenizer bench ({path}): 40x78KB full={full_ms:.2}ms vs pretruncated+batch={fast_ms:.2}ms ({:.1}x faster)",
                full_ms / fast_ms.max(0.001)
            );
            assert!(
                fast_ms < full_ms,
                "expected pretruncation ({fast_ms:.2}ms) to beat full ({full_ms:.2}ms)"
            );
        }
    }
}
