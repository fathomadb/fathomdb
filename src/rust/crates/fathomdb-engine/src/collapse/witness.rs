use sha2::{Digest, Sha256};

use super::arena::PhysicalIdentity;
use crate::EngineError;

// Private v1 encoding: domain, LE-u32 count, then LE-u32 ordinal/scope length,
// scope bytes, class byte, and checked LE-u64 cursor or signed LE-i64 FTS rowid.
pub(crate) struct PhysicalSequence {
    hash: Sha256,
    count: u32,
    seen: u32,
}
impl PhysicalSequence {
    pub(crate) fn new(count: usize) -> Result<Self, EngineError> {
        let count = u32::try_from(count).map_err(|_| EngineError::Storage)?;
        let mut hash = Sha256::new();
        hash.update(b"fathomdb.grouped.physical-sequence.v1\0");
        hash.update(count.to_le_bytes());
        Ok(Self { hash, count, seen: 0 })
    }
    pub(crate) fn push(
        &mut self,
        ordinal: usize,
        scope: &[u8],
        identity: PhysicalIdentity,
    ) -> Result<(), EngineError> {
        let ordinal = u32::try_from(ordinal).map_err(|_| EngineError::Storage)?;
        let len = u32::try_from(scope.len()).map_err(|_| EngineError::Storage)?;
        if ordinal != self.seen
            || self.seen >= self.count
            || identity.class > 2
            || (identity.class < 2 && identity.locator <= 0)
        {
            return Err(EngineError::Storage);
        }
        self.hash.update(ordinal.to_le_bytes());
        self.hash.update(len.to_le_bytes());
        self.hash.update(scope);
        self.hash.update([identity.class]);
        match identity.class {
            0 | 1 => self.hash.update((identity.locator as u64).to_le_bytes()),
            _ => self.hash.update(identity.locator.to_le_bytes()),
        }
        self.seen += 1;
        Ok(())
    }
    pub(crate) fn finish(self) -> Result<[u8; 32], EngineError> {
        if self.seen != self.count {
            return Err(EngineError::Storage);
        }
        Ok(self.hash.finalize().into())
    }
}
