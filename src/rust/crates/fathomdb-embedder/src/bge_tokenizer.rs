use std::path::Path;

use sha2::{Digest, Sha256};
use tokenizers::{Encoding, Tokenizer, TruncationParams};

use crate::bert_pretruncate::pretruncate_for_bert;

/// SHA-256 of the qualified BGE tokenizer JSON, including normalizer and added-token rules.
pub(crate) const TOKENIZER_JSON_SHA256: &str =
    "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66";
/// BGE position slots, including the special tokens inserted by the tokenizer.
pub(crate) const MAX_SEQUENCE_TOKENS: usize = 512;

pub(crate) struct BgeTokenizer {
    inner: Tokenizer,
    pinned: bool,
}

impl BgeTokenizer {
    pub(crate) fn from_file(path: &Path) -> tokenizers::Result<Self> {
        let bytes = std::fs::read(path)?;
        // Bind the optimization to the exact bytes parsed. Other valid BERT
        // configurations may merge whitespace or a long CJK run into one token.
        let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        let pinned = digest == TOKENIZER_JSON_SHA256;
        let mut inner = Tokenizer::from_bytes(bytes)?;
        inner.with_truncation(Some(TruncationParams {
            max_length: MAX_SEQUENCE_TOKENS,
            ..Default::default()
        }))?;
        Ok(Self { inner, pinned })
    }

    fn input<'a>(&self, text: &'a str) -> &'a str {
        if self.pinned {
            pretruncate_for_bert(text, MAX_SEQUENCE_TOKENS + 8)
        } else {
            text
        }
    }

    pub(crate) fn encode_fast(&self, text: &str) -> tokenizers::Result<Encoding> {
        self.inner.encode_fast(self.input(text), true)
    }

    #[cfg(feature = "default-embedder")]
    pub(crate) fn encode_batch_fast(&self, texts: &[&str]) -> tokenizers::Result<Vec<Encoding>> {
        self.inner.encode_batch_fast(texts.iter().map(|text| self.input(text)).collect(), true)
    }

    #[cfg(feature = "default-embedder")]
    pub(crate) fn encode_with_offsets(&self, text: &str) -> tokenizers::Result<Encoding> {
        let prefix = self.input(text);
        let encoding = self.inner.encode(prefix, true)?;
        if prefix.len() < text.len() && encoding.get_overflowing().is_empty() {
            return self.inner.encode(text, true);
        }
        Ok(encoding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokenizers::processors::bert::BertProcessing;
    use tokenizers::{
        models::wordpiece::WordPiece, normalizers::BertNormalizer,
        pre_tokenizers::bert::BertPreTokenizer, AddedToken,
    };

    #[test]
    fn custom_bert_rules_preserve_full_encoding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokenizer.json");
        let vocab = [("[UNK]", 0), ("[CLS]", 1), ("[SEP]", 2), ("alpha", 3), ("beta", 4)]
            .into_iter()
            .map(|(word, id)| (word.to_owned(), id))
            .collect();
        let mut reference = Tokenizer::new(WordPiece::builder().vocab(vocab).build().unwrap());
        reference.with_normalizer(Some(BertNormalizer::new(true, false, None, true)));
        reference.with_pre_tokenizer(Some(BertPreTokenizer));
        reference.with_post_processor(Some(BertProcessing::new(
            ("[SEP]".into(), 2),
            ("[CLS]".into(), 1),
        )));
        reference.add_tokens(&[AddedToken::from("alpha beta", false)]);
        reference
            .with_truncation(Some(TruncationParams {
                max_length: MAX_SEQUENCE_TOKENS,
                ..Default::default()
            }))
            .unwrap();
        reference.save(&path, false).unwrap();
        let loaded = BgeTokenizer::from_file(&path).unwrap();

        let cjk = format!("{} {}", "中".repeat(600), "alpha ".repeat(600));
        let added = "alpha beta ".repeat(600);
        for text in [&cjk, &added] {
            let expected = reference.encode(text.as_str(), true).unwrap();
            assert_eq!(expected.len(), MAX_SEQUENCE_TOKENS);
            let actual = loaded.encode_fast(text).unwrap();
            assert_eq!(actual.get_ids(), expected.get_ids());
            assert_eq!(actual.get_attention_mask(), expected.get_attention_mask());
            assert_eq!(actual.get_type_ids(), expected.get_type_ids());
            #[cfg(feature = "default-embedder")]
            {
                let offset = loaded.encode_with_offsets(text).unwrap();
                assert_eq!(offset.get_offsets(), expected.get_offsets());
                let batch = loaded.encode_batch_fast(&[text]).unwrap();
                assert_eq!(batch[0].get_ids(), expected.get_ids());
            }
        }
    }
}
