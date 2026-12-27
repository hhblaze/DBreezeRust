//! Byte-array overloads of LTrie.InsertDataBlock and SelectDataBlock.
use super::{BlockAddress, LTrie, Storage};
use crate::{
    Result,
    storage::{block_argument, block_descriptor},
};

impl<S: Storage> LTrie<S> {
    /// Pass a descriptor issued by this table, None or an empty slice.
    pub fn insert_data_block_net8(
        &mut self,
        initial: Option<&[u8]>,
        data: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        self.insert_data_block(block_argument(initial)?.copied(), data)
    }

    /// Wrong-sized arrays read as missing. Check a full descriptor before I/O.
    /// The underlying storage may return a short payload.
    pub fn select_data_block_net8(
        &self,
        initial: Option<&[u8]>,
        committed: bool,
    ) -> Result<Option<Vec<u8>>> {
        let Some(addr) = initial.and_then(|p| p.try_into().ok()) else {
            return Ok(None);
        };
        let Some(block) = block_descriptor(addr, self.width)? else {
            return Ok(None);
        };
        let Some(len) = block.length else {
            return Ok(None);
        };
        self.storage
            .table_read(committed, block.offset, len)
            .map(Some)
    }
}
