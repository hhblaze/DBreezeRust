//! Keep dictionary values in their original decompression buffer. A search
//! still resolves words and reads the block through the current nested view.
use super::{LIMIT, block_bytes};
use crate::{
    Result, check,
    utils::{dict_entry, gunzip},
};
use std::{cell::RefCell, rc::Rc};

const RETAIN: usize = 2 * 1024 * 1024;
// LIMIT bounds the end of every decoded value well below u32::MAX.
const _: () = assert!(LIMIT < u32::MAX as usize);

type Slot = (u32, u32, u32);
pub(super) struct ReadBlock {
    bytes: Box<[u8]>,
    slots: Box<[Slot]>,
}

impl ReadBlock {
    fn decode(encoded: &[u8]) -> Result<Self> {
        let bytes = if encoded.is_empty() {
            Vec::new()
        } else {
            gunzip(encoded, LIMIT)?
        };
        let mut input = bytes.as_slice();
        let mut slots = Vec::new();
        while !input.is_empty() {
            let (key, value) = dict_entry(&mut input)?;
            let end = bytes.len() - input.len();
            slots.push((key, (end - value.len()) as u32, end as u32));
        }
        slots.sort_unstable_by_key(|s| s.0);
        check(
            slots.windows(2).all(|pair| pair[0].0 != pair[1].0),
            "duplicate dictionary key",
        )?;
        Ok(Self {
            bytes: bytes.into_boxed_slice(),
            slots: slots.into_boxed_slice(),
        })
    }

    pub(super) fn get(&self, key: &u32) -> Option<&[u8]> {
        let i = self.slots.binary_search_by_key(key, |s| s.0).ok()?;
        let (_, start, end) = self.slots[i];
        Some(&self.bytes[start as usize..end as usize])
    }
}

struct Recent {
    compressed: Box<[u8]>,
    block: Rc<ReadBlock>,
}

#[derive(Default)]
pub(crate) struct BlockReader(RefCell<Option<Recent>>);

impl BlockReader {
    // Neither block numbers nor pointers identify a version. Compare all
    // compressed bytes after validating the length, ignoring only padding.
    // At most one block is retained across queries in this transaction.
    pub(super) fn read(&self, value: Option<Vec<u8>>) -> Result<Rc<ReadBlock>> {
        let bytes = block_bytes(value.as_deref())?;
        if let Some(last) = self.0.borrow().as_ref()
            && last.compressed.as_ref() == bytes
        {
            return Ok(last.block.clone());
        }
        let block = Rc::new(ReadBlock::decode(bytes)?);
        let size = bytes.len() + block.bytes.len() + std::mem::size_of_val(&*block.slots);
        if size <= RETAIN && !bytes.is_empty() {
            self.0.replace(Some(Recent {
                compressed: bytes.into(),
                block: block.clone(),
            }));
        }
        Ok(block)
    }

    pub(crate) fn clear(&mut self) {
        *self.0.get_mut() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Encode,
        utils::{encode_dict, gzip},
    };
    use std::collections::BTreeMap;

    fn packed(bytes: &[u8]) -> Result<Vec<u8>> {
        let body = gzip(bytes)?;
        let mut encoded = (body.len() as i32).encode()?;
        encoded.extend(body);
        Ok(encoded)
    }

    #[test]
    fn reuse_requires_matching_content_and_a_valid_dictionary() -> Result<()> {
        let mut reader = BlockReader::default();
        let value = packed(&[8, 1, 21, 2, 0])?;
        let first = reader.read(Some(value.clone()))?;
        assert_eq!(first.get(&2), Some([].as_slice()));
        assert_eq!(first.get(&8), Some([21].as_slice()));
        let mut padded = value.clone();
        padded.extend([0, 3, 0]);
        assert!(Rc::ptr_eq(&first, &reader.read(Some(padded))?));
        assert!(
            reader
                .read(Some(value[..value.len() - 1].to_vec()))
                .is_err()
        );
        assert!(reader.read(Some(packed(&[8, 0, 8, 1, 1])?)).is_err());
        assert!(reader.read(Some(packed(&[8, 2, 1])?)).is_err());
        assert!(reader.read(None)?.get(&8).is_none());
        let second = reader.read(Some(packed(&[8, 1, 22, 2, 0])?))?;
        assert_eq!(second.get(&8), Some([22].as_slice()));
        assert_eq!(first.get(&8), Some([21].as_slice()));
        reader.clear();
        assert_eq!(Rc::strong_count(&second), 1);
        let big = encode_dict(&BTreeMap::from([(1, vec![4; RETAIN])]));
        assert_eq!(
            reader.read(Some(packed(&big)?))?.get(&1).unwrap().len(),
            RETAIN
        );
        assert!(reader.0.get_mut().is_none());
        Ok(())
    }
}
