//! Reference-compatible nested encoders and collection callbacks.
//! The regular Encoder and Decoder are preferable for new data.
use super::{BiserEncode, Encoder, Net8Decoder};
use crate::{Result, check, utils::FieldError};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

/// Equivalent of IEncoder. Open a nested encoder for the usual non-null
/// object marker. A custom writer can also write directly to the parent.
pub trait Net8Encode {
    fn encode_to(&self, parent: &mut Net8Encoder<'_>) -> Result<()>;
}

enum Stream<'a> {
    Root(Encoder),
    Nested(&'a mut Encoder),
}
/// A nested writer borrows the parent until it goes out of scope. Its
/// encode method returns None. Only the root can close the stream.
pub struct Net8Encoder<'a> {
    stream: Stream<'a>,
    closed: bool,
}
impl Default for Net8Encoder<'_> {
    fn default() -> Self {
        Self::new()
    }
}
impl Net8Encoder<'_> {
    pub fn new() -> Self {
        Self {
            stream: Stream::Root(Encoder::new()),
            closed: false,
        }
    }
    pub fn from_object(item: Option<&dyn Net8Encode>) -> Result<Self> {
        let mut writer = Self::new();
        writer.add_object(item)?;
        Ok(writer)
    }
    fn output(&mut self) -> Result<&mut Encoder> {
        if self.closed {
            return Err(FieldError::ObjectDisposed.into());
        }
        match &mut self.stream {
            Stream::Root(writer) => Ok(writer),
            Stream::Nested(writer) => Ok(writer),
        }
    }
    pub fn nested(&mut self) -> Result<Net8Encoder<'_>> {
        let writer = self.output()?;
        writer.bytes.push(0);
        Ok(Net8Encoder {
            stream: Stream::Nested(writer),
            closed: false,
        })
    }
    /// Repeated calls on the root return independent copies of the bytes.
    pub fn encode(&mut self) -> Option<Vec<u8>> {
        match &self.stream {
            Stream::Root(writer) => {
                self.closed = true;
                Some(writer.bytes.clone())
            }
            Stream::Nested(_) => None,
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn add<T: BiserEncode>(&mut self, value: T) -> Result<&mut Self> {
        value.write(self.output()?)?;
        Ok(self)
    }
    pub fn add_object(&mut self, item: Option<&dyn Net8Encode>) -> Result<&mut Self> {
        match item {
            None => self.output()?.bytes.push(1),
            Some(value) => value.encode_to(self)?,
        }
        Ok(self)
    }
    /// Match `Add<T>(IEnumerable<T>, Action<T>)`. None items contribute
    /// one byte without invoking the callback. A failed callback leaves
    /// the unfinished length and previously written fields in the stream.
    pub fn add_collection<T, I: IntoIterator<Item = Option<T>>>(
        &mut self,
        sequence: Option<I>,
        mut write: impl FnMut(&mut Self, T) -> Result<()>,
    ) -> Result<&mut Self> {
        let bytes = &mut self.output()?.bytes;
        let Some(items) = sequence else {
            bytes.push(1);
            return Ok(self);
        };
        bytes.extend([0, 0]);
        let start = bytes.len();
        for item in items {
            if let Some(value) = item {
                write(self, value)?;
            } else {
                self.output()?.bytes.push(1);
            }
        }
        let bytes = &mut self.output()?.bytes;
        let mut len = bytes.len().checked_sub(start).ok_or(FieldError::Argument)?;
        check(len <= i32::MAX as usize, "Biser collection too large")?;
        // Reserve only the extra varint octets at the end. Move each
        // displaced byte there before patching its original position.
        let mut position = start - 1;
        while len >= 128 {
            bytes.push(bytes[position + 1]);
            bytes[position] = len as u8 | 128;
            len >>= 7;
            position += 1;
        }
        bytes[position] = len as u8;
        Ok(self)
    }
}

impl Net8Decoder<'_> {
    /// Pass true if the caller already consumed the non-null marker.
    /// Once the frame is valid the parent resumes at its next field,
    /// even if the callback fails. Completed additions are retained.
    pub fn visit_collection(
        &mut self,
        is_null_checked: bool,
        read: impl FnMut(&mut Net8Decoder<'_>) -> Result<()>,
    ) -> Result<bool> {
        self.collect_into(is_null_checked, read, Ok)
    }

    fn collect_into<T>(
        &mut self,
        is_null_checked: bool,
        mut read: impl FnMut(&mut Net8Decoder<'_>) -> Result<T>,
        mut publish: impl FnMut(T) -> Result<()>,
    ) -> Result<bool> {
        if !is_null_checked && self.check_null()? {
            return Ok(false);
        }
        let parent = &mut self.inner;
        let before = parent.remaining();
        let len = parent.digit()?.ok_or(FieldError::Format)?;
        let moved = before - parent.remaining() - 1;
        if len > parent.remaining() as u64 || moved > 4 || (moved != 0 && len < 1u64 << (7 * moved))
        {
            return Err(FieldError::Format.into());
        }
        if len == 0 {
            return Ok(true);
        }
        // The parent may still have displaced bytes of its own. Undo
        // this frame's rotation first, then consume the inherited prefix.
        let inherited = (len as usize).min(parent.prefix_len as usize);
        let contiguous = len as usize - inherited;
        if contiguous < moved || moved + inherited > parent.prefix.len() {
            return Err(FieldError::Format.into());
        }
        let (frame, tail) = parent.bytes.split_at(contiguous);
        let (body, prefix) = frame.split_at(contiguous - moved);
        let mut reader = Net8Decoder::new(Some(body));
        let child = &mut reader.inner;
        child.bounded = true;
        child.prefix[..moved].copy_from_slice(prefix);
        child.prefix[moved..moved + inherited].copy_from_slice(&parent.prefix[..inherited]);
        child.prefix_len = (moved + inherited) as u8;
        parent.take_prefix(inherited);
        parent.bytes = tail;

        while reader.inner.remaining() != 0 {
            let before = reader.inner.remaining();
            let item = read(&mut reader)?;
            if reader.inner.remaining() >= before {
                return Err(FieldError::InvalidOperation.into());
            }
            publish(item)?;
        }
        Ok(true)
    }
    pub fn get_collection<T>(
        &mut self,
        is_null_checked: bool,
        read: impl FnMut(&mut Net8Decoder<'_>) -> Result<T>,
    ) -> Result<Option<Vec<T>>> {
        let mut list = Vec::new();
        let present = self.get_list_into(is_null_checked, &mut list, read)?;
        Ok(present.then_some(list))
    }
    /// Append to an existing list. The reader runs exactly once per item.
    pub fn get_list_into<T>(
        &mut self,
        is_null_checked: bool,
        list: &mut Vec<T>,
        read: impl FnMut(&mut Net8Decoder<'_>) -> Result<T>,
    ) -> Result<bool> {
        self.collect_into(is_null_checked, read, |item| {
            list.push(item);
            Ok(())
        })
    }

    /// Duplicate set entries do not stop the reader.
    pub fn get_set_into<T: Ord>(
        &mut self,
        is_null_checked: bool,
        set: &mut BTreeSet<T>,
        read: impl FnMut(&mut Net8Decoder<'_>) -> Result<T>,
    ) -> Result<bool> {
        self.collect_into(is_null_checked, read, |item| {
            set.insert(item);
            Ok(())
        })
    }
    /// A duplicate key fails after both the key and value have been read.
    /// The original entry and all preceding additions are preserved.
    pub fn get_dictionary_into<K: Ord, V>(
        &mut self,
        is_null_checked: bool,
        map: &mut BTreeMap<K, V>,
        mut key: impl FnMut(&mut Net8Decoder<'_>) -> Result<K>,
        mut value: impl FnMut(&mut Net8Decoder<'_>) -> Result<V>,
    ) -> Result<bool> {
        self.collect_into(
            is_null_checked,
            |d| Ok((key(d)?, value(d)?)),
            |(k, v)| {
                let Entry::Vacant(slot) = map.entry(k) else {
                    return Err(FieldError::Argument.into());
                };
                slot.insert(v);
                Ok(())
            },
        )
    }
}
