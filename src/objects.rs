//! Object records use a fixed address and Biser field zero for the serialized entity.
use crate::{
    BlockAddress, Decode, Encode, Key, Result, Transaction, check,
    data_types::{FromDbValue, Net8DataTypesConvertor, RegistryField},
    invalid,
    storage::StorageBuffer,
    transactions::block_net8,
    utils::{FieldError, decode_dict, decode_dict_with_order, varint},
};
use std::collections::BTreeMap;

/// Identity counters are stored in the same sorted batch as object indexes.
pub trait Identity: Encode + Decode + Copy {
    /// Width of a fixed counter. Custom encodings can validate in Decode.
    const ENCODED_WIDTH: Option<usize> = None;
    fn advance(self, seed: u32) -> Self;
    fn first(seed: u32) -> Self;
}
macro_rules! identity {
    ($($t:ty),*) => { $(impl Identity for $t{
        const ENCODED_WIDTH: Option<usize> = Some(std::mem::size_of::<Self>());
        fn advance(self,seed:u32)->Self{self.wrapping_add(seed as Self)}
        fn first(seed:u32)->Self{seed as Self}
    })* }
}
identity!(i16, u16, i32, u32, i64, u64);

#[derive(Clone, Debug)]
pub struct ObjectIndex {
    pub number: u8,
    pub key: Vec<u8>,
    pub append_primary: bool,
    pub primary_index: bool,
    removed: bool,
    buffers: Option<Box<[StorageBuffer]>>,
}
impl ObjectIndex {
    pub fn new(number: u8, key: impl Encode) -> Result<Self> {
        Self::from_parts(number, &[&key])
    }
    /// A null component drops the entire index. An empty encoded key is valid.
    pub fn from_parts(number: u8, parts: &[&dyn Encode]) -> Result<Self> {
        check(number != 0, "index zero reserved")?;
        if parts.is_empty() {
            return Self::remove(number);
        }
        Self::from_parts_net8(number, Some(parts))
    }
    /// Field zero stores the serialized entity and cannot name an index.
    pub fn from_parts_net8(number: u8, parts: Option<&[&dyn Encode]>) -> Result<Self> {
        check(number != 0, "index zero reserved")?;
        let key = match parts {
            None => None,
            Some(parts) => crate::utils::BytesProcessing::append_objects(&[], parts)?,
        };
        Ok(Self {
            number,
            buffers: None,
            append_primary: key.is_some(),
            primary_index: false,
            removed: key.is_none() || parts.is_some_and(<[_]>::is_empty),
            key: key.unwrap_or_default(),
        })
    }
    /// Retain the component arrays until each ObjectInsert call. The public
    /// key contains just the latest component bytes. Suffixes are temporary.
    pub fn from_buffers_net8(number: u8, parts: &[StorageBuffer]) -> Result<Self> {
        let mut index = Self::from_parts_net8(number, Some(&[]))?;
        if !parts.is_empty() {
            index.removed = false;
            index.buffers = Some(parts.into());
            index.refresh_buffers()?;
        }
        Ok(index)
    }
    fn refresh_buffers(&mut self) -> Result<()> {
        let Some(parts) = self.buffers.as_deref() else {
            return Ok(());
        };
        let mut offset = 0;
        for part in parts {
            let bytes = part.snapshot_bytes()?;
            let end = offset + bytes.len();
            if end > self.key.len() {
                self.key.resize(end, 0);
            }
            self.key[offset..end].copy_from_slice(&bytes);
            offset = end;
        }
        self.key.truncate(offset);
        Ok(())
    }
    pub fn remove(number: u8) -> Result<Self> {
        check(number != 0, "index zero reserved")?;
        Ok(Self {
            number,
            key: Vec::new(),
            append_primary: false,
            primary_index: false,
            removed: true,
            buffers: None,
        })
    }
    pub fn primary(mut self) -> Self {
        self.primary_index = true;
        self
    }
    pub fn unique(mut self) -> Self {
        self.append_primary = false;
        self
    }
    pub fn bytes(&self) -> Vec<u8> {
        let mut k = Vec::with_capacity(self.key.len() + 1);
        k.push(self.number);
        k.extend(&self.key);
        k
    }
}

pub struct Object<V> {
    pub entity: V,
    pub address: BlockAddress,
    pub indexes: BTreeMap<u32, Vec<u8>>,
}
impl<V> Object<V> {
    pub(crate) fn load_with(
        table: &crate::liana_trie::Table,
        address: BlockAddress,
        decode: impl FnOnce(&[u8]) -> Result<V>,
    ) -> Result<Self> {
        let mut indexes = decode_dict(&table.fixed(&address)?)?;
        let entity = decode(
            &indexes
                .remove(&0)
                .ok_or_else(|| invalid("missing object data"))?,
        )?;
        Ok(Self {
            entity,
            address,
            indexes,
        })
    }
}

impl<V: Decode> Object<V> {
    pub(crate) fn load(table: &crate::liana_trie::Table, address: BlockAddress) -> Result<Self> {
        Self::load_with(table, address, V::decode)
    }
}
impl<V: Decode> Object<Option<V>> {
    pub(crate) fn load_nullable(
        table: &crate::liana_trie::Table,
        address: BlockAddress,
    ) -> Result<Self> {
        Self::load_with(table, address, |b| {
            (!b.is_empty()).then(|| V::decode(b)).transpose()
        })
    }
}

/// Options for ObjectInsert. Unmentioned secondary indexes survive updates.
#[derive(Clone, Debug)]
pub struct ObjectWrite<V> {
    pub entity: V,
    pub indexes: Vec<ObjectIndex>,
    pub new_entity: bool,
    pub include_old_entity_into_result: bool,
    pub existing_address: Option<BlockAddress>,
}
impl<V> ObjectWrite<V> {
    pub fn new(entity: V, indexes: Vec<ObjectIndex>) -> Self {
        Self {
            entity,
            indexes,
            new_entity: false,
            include_old_entity_into_result: false,
            existing_address: None,
        }
    }
}
impl<V> Object<V> {
    pub fn into_write(self, indexes: Vec<ObjectIndex>) -> ObjectWrite<V> {
        ObjectWrite {
            existing_address: Some(self.address),
            ..ObjectWrite::new(self.entity, indexes)
        }
    }
}

#[derive(Clone, Debug)]
pub struct ObjectInsertResult<V> {
    pub old_entity_was_found: bool,
    pub old_entity: Option<V>,
    pub entity_was_inserted: bool,
    pub ptr_to_object: Option<BlockAddress>,
}
impl<V> Default for ObjectInsertResult<V> {
    fn default() -> Self {
        Self {
            old_entity_was_found: false,
            old_entity: None,
            entity_was_inserted: true,
            ptr_to_object: None,
        }
    }
}

/// CLR result fields. For nullable references use `Option<T>` as V. The CLR
/// pointer property can hold any byte array, including a non-address.
#[derive(Clone, Debug)]
pub struct Net8ObjectInsertResult<V> {
    pub old_entity_was_found: bool,
    pub old_entity: V,
    pub entity_was_inserted: bool,
    pub ptr_to_object: Option<Vec<u8>>,
}
impl<V: Default> Default for Net8ObjectInsertResult<V> {
    fn default() -> Self {
        ObjectInsertResult::default().into()
    }
}
impl<V: Default> From<ObjectInsertResult<V>> for Net8ObjectInsertResult<V> {
    fn from(result: ObjectInsertResult<V>) -> Self {
        Self {
            old_entity_was_found: result.old_entity_was_found,
            old_entity: result.old_entity.unwrap_or_default(),
            entity_was_inserted: result.entity_was_inserted,
            ptr_to_object: result.ptr_to_object.map(|p| p.to_vec()),
        }
    }
}

/// Mutable .NET-compatible input for reproducing ObjectInsert call sequences.
/// Row reads carry a fixed address. Updating resolves the current fields
/// and checks index ownership before using that address.
pub struct Net8Object<V> {
    pub item: ObjectWrite<V>,
    indexes_null: bool,
}

impl<V> From<ObjectWrite<V>> for Net8Object<V> {
    fn from(item: ObjectWrite<V>) -> Self {
        Self {
            item,
            indexes_null: false,
        }
    }
}
impl<V: Decode> Net8Object<V> {
    pub(crate) fn load(table: &crate::liana_trie::Table, addr: BlockAddress) -> Result<Self> {
        let bytes = table.fixed(&addr)?;
        let fields = decode_dict(&bytes)?;
        let entity = V::decode(
            fields
                .get(&0)
                .ok_or_else(|| invalid("missing object data"))?,
        )?;
        Ok(Self::from_snapshot(addr, entity))
    }
}
impl<V: Default> Default for Net8Object<V> {
    fn default() -> Self {
        Self {
            item: ObjectWrite::new(V::default(), Vec::new()),
            indexes_null: true,
        }
    }
}
impl<V> Net8Object<V> {
    /// Distinguish the CLR's initial null list from an explicitly empty list.
    pub fn indexes_net8(&self) -> Option<&[ObjectIndex]> {
        (!self.indexes_null || !self.item.indexes.is_empty())
            .then_some(self.item.indexes.as_slice())
    }
    pub fn set_indexes_net8(&mut self, indexes: Option<Vec<ObjectIndex>>) {
        self.indexes_null = indexes.is_none();
        self.item.indexes = indexes.unwrap_or_default();
    }
    fn from_snapshot(addr: BlockAddress, entity: V) -> Self {
        let mut item = ObjectWrite::new(entity, Vec::new());
        item.existing_address = Some(addr);
        Self {
            item,
            indexes_null: true,
        }
    }
}

fn object_fields_net8(data: &[u8], mut on_key: impl FnMut(u32)) -> Result<BTreeMap<u32, Vec<u8>>> {
    let mut fields = BTreeMap::new();
    crate::utils::biser::visit_uint_pairs_net8(data, |k, v| {
        if fields.insert(k, v.to_vec()).is_some() {
            return Err(crate::utils::FieldError::Argument.into());
        }
        on_key(k);
        Ok(())
    })?;
    Ok(fields)
}

pub(crate) fn decode_snapshot<T: FromDbValue>(
    addr: BlockAddress,
    bytes: Vec<u8>,
) -> Result<Option<Net8Object<T::Output>>> {
    let fields = object_fields_net8(&bytes, |_| {})?;
    if fields.is_empty() {
        return Ok(None);
    }
    let raw = fields
        .get(&0)
        .ok_or_else(|| invalid("missing object data"))?;
    let entity = T::from_db_value((!raw.is_empty()).then_some(raw))?;
    Ok(Some(Net8Object::from_snapshot(addr, entity)))
}

pub(crate) fn load_by_link<T: FromDbValue>(
    table: &crate::liana_trie::Table,
    raw: Option<&[u8]>,
) -> Result<Option<Net8Object<T::Output>>> {
    let Some(address) = raw.and_then(|v| BlockAddress::try_from(v).ok()) else {
        return Ok(None);
    };
    let link = block_net8::read(table, Some(&address))?;
    let Some(bytes) = block_net8::read(table, link.as_deref())? else {
        return Ok(None);
    };
    decode_snapshot::<T>(address, bytes)
}

type IndexChanges = Vec<(u32, Option<Vec<u8>>)>;

fn form_indexes(indexes: &mut [ObjectIndex]) -> Result<(Vec<u8>, IndexChanges)> {
    use crate::exceptions::DBreezeErrorCode as Code;
    check(!indexes.is_empty(), "indexes are not supplied")?;
    let mut seen = [false; 256];
    seen[0] = true;
    let mut lookup: Option<Vec<u8>> = None;
    let mut changes = IndexChanges::with_capacity(indexes.len());
    let primary_count = indexes.iter().filter(|i| i.primary_index).count();
    check(primary_count <= 1, "duplicate primary object index")?;
    // Keep component bytes separate. A reused index must receive exactly
    // one suffix, including after a failed attempt with duplicate numbers.
    for group in 0..3 {
        for index in indexes.iter_mut().filter(|i| {
            group
                == if i.primary_index {
                    0
                } else if i.append_primary {
                    1
                } else {
                    2
                }
        }) {
            if group == 1 {
                check(primary_count == 1, "missing primary object index")?;
            }
            index.refresh_buffers()?;
            let key = if index.removed {
                Code::NullKey.require(!index.primary_index)?;
                None
            } else {
                let suffix = if group == 1 {
                    &lookup
                        .as_ref()
                        .ok_or_else(|| invalid("missing primary object index"))?[1..]
                } else {
                    &[][..]
                };
                let size = 1 + index.key.len() + suffix.len();
                Code::KeyTooLong.require(size <= u16::MAX as usize)?;
                let mut key = Vec::with_capacity(size);
                key.push(index.number);
                key.extend_from_slice(&index.key);
                key.extend_from_slice(suffix);
                if lookup.is_none() {
                    lookup = Some(key.clone());
                }
                Some(key)
            };
            check(
                !std::mem::replace(&mut seen[index.number as usize], true),
                "duplicate or reserved index",
            )?;
            changes.push((index.number.into(), key));
        }
    }
    Ok((
        lookup.ok_or_else(|| invalid("missing primary object index"))?,
        changes,
    ))
}

// The encoded order also affects the comparison that skips a no-op update.
// A removal makes its slot available to the next addition in the same call.
// .NET reuses the most recently freed dictionary slot first.
#[derive(Default)]
struct FieldOrder {
    slots: Vec<Option<u32>>,
    free: Vec<usize>,
}
impl FieldOrder {
    fn add(&mut self, n: u32) {
        if let Some(i) = self.free.pop() {
            self.slots[i] = Some(n);
        } else {
            self.slots.push(Some(n));
        }
    }
    fn remove(&mut self, n: u32) -> Result<()> {
        let i = self
            .slots
            .iter()
            .position(|k| *k == Some(n))
            .ok_or_else(|| invalid("missing object index"))?;
        self.slots[i] = None;
        self.free.push(i);
        Ok(())
    }
    fn encode(&self, fields: &BTreeMap<u32, Vec<u8>>) -> Vec<u8> {
        let mut bytes = Vec::new();
        for &n in self.slots.iter().flatten() {
            let value = &fields[&n];
            varint(n.into(), &mut bytes);
            varint(value.len() as u64, &mut bytes);
            bytes.extend(value);
        }
        bytes
    }
}

impl Transaction<'_> {
    pub fn object_get_new_identity(
        &mut self,
        table: &str,
        address: Option<&[u8]>,
        seed: u32,
    ) -> Result<i64> {
        self.object_get_new_identity_as(table, address, seed)
    }
    pub fn object_get_new_identity_as<T: Identity>(
        &mut self,
        table: &str,
        address: Option<&[u8]>,
        seed: u32,
    ) -> Result<T> {
        self.write(table)?;
        self.advance_identity(table, address.unwrap_or(&[0]), seed)
    }

    /// 1.144 selects the counter width by the actual integer type, independently
    /// of the mutable conversion markers. Keep the registry argument for callers.
    pub fn object_get_new_identity_net8<T: RegistryField>(
        &mut self,
        table: &str,
        address: Option<&[u8]>,
        seed: u32,
        _types: &Net8DataTypesConvertor,
    ) -> Result<T::Output> {
        self.require_owner()?;
        let id = std::any::TypeId::of::<T>();
        macro_rules! counter {
            ($($t:ty),+) => {$(
                if id == std::any::TypeId::of::<$t>() {
                    let n = self.object_get_new_identity_as::<$t>(table, address, seed)?;
                    return T::cast(Some(Box::new(n)))
                }
            )+}
        }
        counter!(i64, i32, u64, u32, i16, u16);
        Err(invalid(
            "DBreeze.Transaction.ObjectGetNewIdentity: not acceptable identity type. (Only (long,ulong,int,uint,short,ushort))",
        ))
    }

    // Both callers reserve the table before reading pending and committed data.
    fn advance_identity<T: Identity>(&mut self, table: &str, key: &[u8], seed: u32) -> Result<T> {
        let decode = |bytes: &[u8]| -> Result<T> {
            if T::ENCODED_WIDTH.is_some_and(|width| bytes.len() != width) {
                return Err(FieldError::InvalidOperation.into());
            }
            T::decode(bytes)
        };
        let seed = seed.max(1);
        let old = match self.buffered_value(table, key)?.as_deref() {
            Some(v) => Some(decode(v)?),
            None => self
                .read(table)?
                .get(key)?
                .as_deref()
                .map(decode)
                .transpose()?,
        };
        let next = old.map_or_else(|| T::first(seed), |value| value.advance(seed));
        self.queue_insert(table, key.to_vec(), Some(next.encode()?));
        Ok(next)
    }
    pub fn object_insert(
        &mut self,
        table: &str,
        entity: impl Encode,
        primary: ObjectIndex,
        secondary: &[ObjectIndex],
    ) -> Result<BlockAddress> {
        let indexes = std::iter::once(primary.primary())
            .chain(secondary.iter().cloned())
            .collect();
        let mut write = ObjectWrite::new(entity, indexes);
        self.write_object(table, &mut write, false, false, |_| Ok(()))
            .map(|(_, ptr)| ptr)
    }
    pub fn object_insert_with_options<V: Encode + Decode>(
        &mut self,
        table: &str,
        mut write: ObjectWrite<V>,
        speed_update: bool,
    ) -> Result<ObjectInsertResult<V>> {
        self.write_object(table, &mut write, speed_update, false, V::decode)
            .map(|(result, _)| result)
    }

    /// Resolve pending writes and validate a previously loaded object's address.
    /// The caller can change the entity or reuse the same index definitions.
    pub fn object_insert_net8<V: Encode + Decode>(
        &mut self,
        table: &str,
        write: &mut Net8Object<V>,
        speed_update: bool,
    ) -> Result<ObjectInsertResult<V>> {
        self.write_object(table, &mut write.item, speed_update, true, V::decode)
            .map(|(r, _)| r)
    }
    /// CLR argument validation and default values of an insertion result.
    pub fn object_insert_nullable_net8<V: Encode + Decode + Default>(
        &mut self,
        table: &str,
        write: Option<&mut Net8Object<V>>,
        speed_update: bool,
    ) -> Result<Net8ObjectInsertResult<V>> {
        let write = write.ok_or_else(|| invalid("indexes are not supplied"))?;
        self.object_insert_net8(table, write, speed_update)
            .map(Into::into)
    }
    pub fn object_get_by_fixed_address_net8<V: Decode>(
        &self,
        table: &str,
        address: BlockAddress,
    ) -> Result<Net8Object<V>> {
        Net8Object::load(&*self.read(table)?, address)
    }

    /// Interpret a CLR byte array as the complete fixed address.
    /// Unlike a row, this call does not strip a value suffix.
    pub fn object_get_by_link_net8<T: FromDbValue>(
        &self,
        table: &str,
        address: Option<&[u8]>,
    ) -> Result<Option<Net8Object<T::Output>>> {
        if address.is_none() {
            return Ok(None);
        }
        load_by_link::<T>(self.read(table)?.as_ref(), address)
    }

    fn write_object<V: Encode, Old>(
        &mut self,
        table: &str,
        input: &mut ObjectWrite<V>,
        fast: bool,
        net8: bool,
        decode: impl FnOnce(&[u8]) -> Result<Old>,
    ) -> Result<(ObjectInsertResult<Old>, BlockAddress)> {
        self.require_owner()?;
        let (lookup, changes) = form_indexes(&mut input.indexes)?;
        let entity = input.entity.encode_value()?.unwrap_or_default();
        self.write(table)?;
        let previous = if input.new_entity {
            // NewEntity skips the stored index but may replace a queued insert.
            self.buffered_value(table, &lookup)?
                .as_deref()
                .map(BlockAddress::decode)
                .transpose()?
        } else if let Some(addr) = input.existing_address {
            Some(addr)
        } else {
            self.pending_address(table, &lookup)?
        };
        let relocate = fast || input.new_entity || previous.is_none();
        let mut order = FieldOrder::default();
        let mut result = ObjectInsertResult::default();
        let mut remove = Vec::new();
        let mut add = Vec::new();
        let mut fields = BTreeMap::new();
        let mut saved = None;
        if let Some(address) = previous {
            let bytes = self.read(table)?.fixed(&address)?;
            let mut old = if net8 {
                object_fields_net8(&bytes, |k| order.add(k))?
            } else {
                decode_dict_with_order(&bytes, |k| order.add(k))?
            };
            let old_data = old.get(&0).ok_or(FieldError::InvalidOperation)?;
            if input.new_entity {
                // Match by index number without rescanning the entire input
                // for each queued field. Zero means absent (reserved for data).
                let mut positions = [0u8; 256];
                for (i, (number, _)) in changes.iter().enumerate() {
                    positions[*number as usize] = (i + 1) as u8;
                }
                for (n, key) in old {
                    let replacement = positions
                        .get(n as usize)
                        .and_then(|i| i.checked_sub(1))
                        .and_then(|i| changes[usize::from(i)].1.as_ref());
                    if n != 0
                        && replacement != Some(&key)
                        && self.pending_address(table, &key)? == Some(address)
                    {
                        remove.push(key);
                    }
                }
                order = FieldOrder::default();
            } else {
                if input.existing_address.is_some() {
                    let original = old
                        .get(&u32::from(lookup[0]))
                        .ok_or(FieldError::InvalidOperation)?;
                    if self.pending_address(table, original)? != Some(address)
                        || (*original != lookup && self.pending_address(table, &lookup)?.is_some())
                    {
                        return Err(FieldError::InvalidOperation.into());
                    }
                }
                result.old_entity_was_found = true;
                if input.include_old_entity_into_result && !old_data.is_empty() {
                    result.old_entity = Some(decode(old_data)?);
                }
                if relocate {
                    // A previously shared key may have a different owner now.
                    // Relocating must not reclaim it through an omitted field.
                    let mut supplied = [false; 256];
                    for (n, _) in &changes {
                        supplied[*n as usize] = true;
                    }
                    let mut foreign = Vec::new();
                    for (&n, key) in &old {
                        if n != 0
                            && !supplied.get(n as usize).copied().unwrap_or(false)
                            && self.pending_address(table, key)? != Some(address)
                        {
                            foreign.push(n);
                        }
                    }
                    if !foreign.is_empty() {
                        for n in foreign {
                            old.remove(&n);
                        }
                        order
                            .slots
                            .retain(|slot| slot.is_some_and(|n| old.contains_key(&n)));
                    }
                } else {
                    saved = Some(bytes);
                }
                fields = old;
            }
        }
        if fields.is_empty() {
            order.add(0);
        }
        fields.insert(0, entity);
        for (index, key) in changes {
            if fields.get(&index) == key.as_ref() {
                continue;
            }
            if let Some(old) = fields.remove(&index) {
                if self.pending_address(table, &old)? == previous {
                    remove.push(old);
                }
                if key.is_none() {
                    order.remove(index)?;
                }
            } else {
                order.add(index);
            }
            if let Some(k) = key {
                if !relocate {
                    add.push(k.clone());
                }
                fields.insert(index, k);
            }
        }
        let bytes = order.encode(&fields);
        if let Some(ptr) = previous
            && saved.as_ref() == Some(&bytes)
        {
            result.entity_was_inserted = false;
            return Ok((result, ptr));
        }
        let target = if relocate { None } else { previous };
        let ptr = crate::transactions::write_fixed(self.write(table)?, target, Some(&bytes))?;
        // Never enqueue a partial index delta if validation or writing fails.
        for key in remove {
            self.queue_remove(table, key);
        }
        if relocate {
            for (n, key) in fields {
                if n != 0 {
                    self.queue_insert(table, key, Some(ptr.to_vec()));
                }
            }
        } else {
            for key in add {
                self.queue_insert(table, key, Some(ptr.to_vec()));
            }
        }
        if fast {
            self.technical_set_table_overwrite_is_not_allowed(table)?;
        }
        result.ptr_to_object = Some(ptr);
        Ok((result, ptr))
    }

    pub fn object_get_by_fixed_address<V: Decode>(
        &self,
        table: &str,
        address: BlockAddress,
    ) -> Result<Object<V>> {
        Object::load(&*self.read(table)?, address)
    }
    /// Biser maps a zero-length object field to null in the .NET decoder.
    pub fn object_get_nullable_by_fixed_address<V: Decode>(
        &self,
        table: &str,
        address: BlockAddress,
    ) -> Result<Object<Option<V>>> {
        Object::load_nullable(&*self.read(table)?, address)
    }
    /// Check every index against the current draft and pending sorter operations
    /// before scheduling any deletions. A shared, missing or obsolete key
    /// returns an error and does not enqueue a partial deletion.
    pub fn object_remove_checked(&mut self, table: &str, key: impl Key) -> Result<bool> {
        let key = key.encode_key()?;
        self.write(table)?;
        let Some(address) = self.pending_address(table, &key)? else {
            return Ok(false);
        };
        let mut fields = decode_dict(&self.read(table)?.fixed(&address)?)?;
        check(fields.remove(&0).is_some(), "missing object data")?;
        check(
            fields.values().any(|k| *k == key),
            "object does not own lookup key",
        )?;
        for k in fields.values() {
            check(
                self.pending_address(table, k)? == Some(address),
                "object index ownership conflict",
            )?;
        }
        for k in fields.into_values() {
            self.queue_remove(table, k);
        }
        Ok(true)
    }
    /// Resolve every owner against the same draft before scheduling removals.
    pub fn object_remove_net8(
        &mut self,
        table: &str,
        key: Option<&[u8]>,
        speed_update: bool,
    ) -> Result<()> {
        let Some(key) = key else { return Ok(()) };
        self.remove_owned(table, key, speed_update, true)
            .map(|_| ())
    }
    pub fn object_remove(&mut self, table: &str, key: impl Key) -> Result<bool> {
        self.object_remove_with_options(table, key, false)
    }
    pub fn object_remove_with_options(
        &mut self,
        table: &str,
        key: impl Key,
        speed_update: bool,
    ) -> Result<bool> {
        self.remove_owned(table, &key.encode_key()?, speed_update, false)
    }
    fn remove_owned(
        &mut self,
        table: &str,
        key: &[u8],
        speed_update: bool,
        net8: bool,
    ) -> Result<bool> {
        self.require_owner()?;
        if self.read(table)?.is_absent() {
            return Ok(false);
        }
        self.write(table)?;
        let Some(address) = self.pending_address(table, key)? else {
            return Ok(false);
        };
        let data = self.read(table)?.fixed(&address)?;
        let mut fields = if net8 {
            object_fields_net8(&data, |_| {})?
        } else {
            decode_dict(&data)?
        };
        fields.remove(&0).ok_or(FieldError::InvalidOperation)?;
        let mut owned = Vec::with_capacity(fields.len());
        for index in fields.into_values() {
            if index == key || self.pending_address(table, &index)? == Some(address) {
                owned.push(index);
            }
        }
        if speed_update {
            self.technical_set_table_overwrite_is_not_allowed(table)?;
        }
        for index in owned {
            self.queue_remove(table, index);
        }
        Ok(true)
    }
}
