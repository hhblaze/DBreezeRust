//! Byte-array block references exposed by Transaction and NestedTable.
use super::{BlockAddress, Table, Transaction, write_block, write_fixed};
use crate::{Encode, Result, data_types::FromDbValue, storage::block_argument};

fn address(raw: Option<&[u8]>) -> Result<Option<BlockAddress>> {
    Ok(block_argument(raw)?.copied())
}

pub(crate) fn read(t: &Table, raw: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
    let Some(addr) = raw.and_then(|p| p.try_into().ok()) else {
        return Ok(None);
    };
    if t.is_absent() {
        return Ok(None);
    }
    t.nullable_block(addr)
}

pub(super) fn write(
    t: &mut Table,
    initial: Option<&[u8]>,
    value: Option<&[u8]>,
    append: bool,
) -> Result<BlockAddress> {
    write_block(t, address(initial)?, value, append)
}

impl Transaction<'_> {
    /// Pass a link from this table, None or an empty slice. Reject other
    /// descriptor sizes before opening a table for writing.
    pub fn insert_data_block_net8(
        &mut self,
        name: &str,
        initial: Option<&[u8]>,
        value: Option<&[u8]>,
    ) -> Result<BlockAddress> {
        self.require_owner()?;
        self.put_block(name, address(initial)?, value)
    }

    pub fn select_data_block_net8(
        &self,
        name: &str,
        addr: Option<&[u8]>,
    ) -> Result<Option<Vec<u8>>> {
        read(self.read(name)?.as_ref(), addr)
    }

    /// Missing and empty addresses allocate a new 16-byte link.
    /// Always keep the returned address, including on the first insert.
    pub fn insert_data_block_with_fixed_address_net8(
        &mut self,
        name: &str,
        initial: Option<&[u8]>,
        value: impl Encode,
    ) -> Result<Vec<u8>> {
        self.require_owner()?;
        let initial = address(initial)?;
        let draft = self.draft(name)?;
        let bytes = value.encode_value()?;
        write_fixed(draft.edit(), initial, bytes.as_deref()).map(|p| p.to_vec())
    }

    pub fn select_data_block_with_fixed_address_net8<V: FromDbValue>(
        &self,
        name: &str,
        initial: Option<&[u8]>,
    ) -> Result<V::Output> {
        let t = self.read(name)?;
        let link = read(&t, initial)?;
        V::from_db_value(read(&t, link.as_deref())?.as_deref())
    }
}
