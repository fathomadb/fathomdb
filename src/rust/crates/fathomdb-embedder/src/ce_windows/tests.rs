use super::*;
use proptest::prelude::*;
use tokenizers::models::wordpiece::WordPiece;
use tokenizers::normalizers::BertNormalizer;
use tokenizers::pre_tokenizers::bert::BertPreTokenizer;
use tokenizers::processors::bert::BertProcessing;
use tokenizers::{AddedToken, Tokenizer, TruncationParams};

fn tokenizer() -> Tokenizer {
    let tokens =
        ["[UNK]", "[CLS]", "[SEP]", "query", "alpha", "beta", "cafe", "中", "文", "un", "##able"];
    let vocab = tokens.iter().enumerate().map(|(i, token)| (token.to_string(), i as u32)).collect();
    let mut tokenizer = Tokenizer::new(
        WordPiece::builder().vocab(vocab).unk_token("[UNK]".into()).build().unwrap(),
    );
    tokenizer.with_normalizer(Some(BertNormalizer::new(true, true, Some(true), true)));
    tokenizer.with_pre_tokenizer(Some(BertPreTokenizer));
    tokenizer
        .with_post_processor(Some(BertProcessing::new(("[SEP]".into(), 2), ("[CLS]".into(), 1))));
    tokenizer
        .add_special_tokens(&[AddedToken::from("[CLS]", true), AddedToken::from("[SEP]", true)]);
    tokenizer
        .with_truncation(Some(TruncationParams { max_length: 512, ..Default::default() }))
        .unwrap();
    tokenizer
}

#[test]
fn ce_windows_sample_uniform_original_spans_and_do_not_mutate_head_tokenizer() {
    let tokenizer = tokenizer();
    let body = "alpha ".repeat(1000);
    let spans = prepare_windows(&tokenizer, "query", &body, 4).unwrap();
    assert_eq!(spans, vec![(0, 3047), (984, 4031), (1968, 5015), (2952, 6000)]);
    assert_eq!(tokenizer.get_truncation().unwrap().max_length, 512);
    assert_eq!(
        prepare_windows(&tokenizer, "query", "cafe\u{301} 中 😀", 4).unwrap(),
        vec![(0, "cafe\u{301} 中 😀".len() as u32)]
    );
    assert_eq!(prepare_windows(&tokenizer, "query", "", 4).unwrap(), vec![(0, 0)]);
}

#[test]
fn ce_windows_terminal_start_snaps_forward_when_desired_tail_splits_a_word() {
    let tokenizer = tokenizer();
    let body = format!("unable {}", "alpha ".repeat(507));
    let spans = prepare_windows(&tokenizer, "query", &body, 2).unwrap();
    let &(start, end) = spans.last().unwrap();
    assert_eq!(start, 7);
    assert_eq!(end as usize, body.len());
    assert!(body[start as usize..end as usize].ends_with("alpha "));
    let mut full = tokenizer.clone();
    full.with_truncation(None).unwrap();
    assert!(
        full.encode(("query", &body[start as usize..end as usize]), true).unwrap().len() <= 512
    );
}

#[test]
fn ce_windows_refuse_query_bytes_before_tokenizer_clone_or_encoding() {
    for query in [" ".repeat(4097), "\u{2003}".repeat(1366), "\u{200d}".repeat(1366)] {
        let result =
            prepare_windows_with(&query, "alpha", 2, || panic!("oversize query reached tokenizer"));
        assert!(matches!(result, Err(WindowPreparationError::QueryTooLarge)));
    }
    let exact = format!("{} ", "\u{2003}".repeat(1365));
    assert_eq!(exact.len(), 4096);
    assert_eq!(prepare_windows(&tokenizer(), &exact, "alpha", 2).unwrap(), vec![(0, 5)]);
}

#[test]
fn ce_windows_added_special_tokens_are_independent_word_boundaries() {
    let tokenizer = tokenizer();
    let body = "[CLS] ".repeat(1000);
    let spans = prepare_windows(&tokenizer, "query", &body, 4).unwrap();
    assert_eq!(spans.len(), 4);
    assert_eq!(spans.last().unwrap().1 as usize, body.len());
    let mut full = tokenizer.clone();
    full.with_truncation(None).unwrap();
    for (start, end) in spans {
        assert!(
            full.encode(("query", &body[start as usize..end as usize]), true).unwrap().len() <= 512
        );
    }
}

#[test]
fn ce_windows_refuse_every_declared_preparation_bound() {
    let tokenizer = tokenizer();
    assert!(matches!(
        prepare_windows(&tokenizer, &"query ".repeat(129), "alpha", 2),
        Err(WindowPreparationError::QueryTooLong)
    ));
    assert!(matches!(
        prepare_windows(&tokenizer, "query", &"x".repeat(65_537), 2),
        Err(WindowPreparationError::BodyTooLarge)
    ));
    assert!(matches!(
        prepare_windows(&tokenizer, "query", &"中".repeat(16_385), 2),
        Err(WindowPreparationError::BodyTooManyTokens)
    ));
    assert!(matches!(
        prepare_windows(&tokenizer, "query", "alpha", 0),
        Err(WindowPreparationError::InvalidOptions)
    ));
    assert!(matches!(
        prepare_windows(&tokenizer, "query", "alpha", 5),
        Err(WindowPreparationError::InvalidOptions)
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn ce_windows_unicode_spans_recover_original_substrings_with_full_packed_fit(
        prefix in ".{0,40}", suffix in ".{0,40}", count in 600usize..900, cap in 1u32..5,
    ) {
        let tokenizer = tokenizer();
        let body = format!("{prefix} {} {suffix}", "alpha ".repeat(count));
        let spans = prepare_windows(&tokenizer, "query", &body, cap).unwrap();
        prop_assert!(!spans.is_empty() && spans.len() <= cap as usize);
        let mut full = tokenizer.clone();
        full.with_truncation(None).unwrap();
        for &(start, end) in &spans {
            prop_assert!(start <= end && end as usize <= body.len());
            prop_assert!(body.is_char_boundary(start as usize) && body.is_char_boundary(end as usize));
            let original = &body[start as usize..end as usize];
            let pair = full.encode(("query", original), true).unwrap();
            prop_assert!(pair.len() <= 512);
        }
        let unique: std::collections::HashSet<_> = spans.iter().copied().collect();
        prop_assert_eq!(unique.len(), spans.len());
    }
}

#[test]
fn ce_windows_prepared_pairs_match_actual_head_scorer_fast_token_ids_without_precut() {
    let source = tokenizer();
    let bodies = [
        format!("  café e\u{301} 中 😀 \u{0000} {} café 中🦀  ", "alpha ".repeat(900)),
        format!("[CLS] {} [SEP] \u{200d} ", "alpha ".repeat(900)),
        " \u{2003} café e\u{301} 中 🦀 \u{0000}  ".into(),
    ];
    let mut untruncated = source.clone();
    untruncated.with_truncation(None).unwrap();
    for body in bodies {
        for (start, end) in prepare_windows(&source, "query", &body, 4).unwrap() {
            let original = &body[start as usize..end as usize];
            let offered = crate::bert_pretruncate::pretruncate_for_bert(original, 520);
            assert_eq!(offered, original);
            let fast = source.encode_fast(("query", offered), true).unwrap();
            let checked = untruncated.encode(("query", original), true).unwrap();
            assert_eq!(fast.get_ids(), checked.get_ids());
            assert_eq!(fast.get_type_ids(), checked.get_type_ids());
            assert_eq!(fast.get_attention_mask(), checked.get_attention_mask());
            assert!(checked.len() <= 512);
        }
    }
}
