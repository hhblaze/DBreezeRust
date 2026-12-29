# DBreezeRust for LLM agents

Use the Rust 2024 crate `dbreeze` 0.118.0. It runs without a .NET runtime.
Keep one engine per directory, close it before handing the database to another
process, and use matching table placement, codecs and vector component types.
For ranked search use DBreeze .NET 1.150 or a matching DBreezeRust client.
For ordinary tables the minimum file exchange target is DBreeze.Net8 1.144.
Use [ranked search](#ranked-text-and-hybrid-search) for BM25F and RRF.

[Quick start](#quick-start) · [API map](#transaction-and-scheme-api-map) ·
[Locking](#reservations-and-visibility) · [Ranges](#ordered-reads) ·
[Bulk writes](#ordered-writes-and-randomkeysorter) · [Memory](#large-local-disk-transactions) ·
[Types](#typed-values-and-error-handling) · [Key bytes](#ordering-and-batches) ·
[Resources](#resources) · [Text](#text-and-vectors) · [Vectors](#vector-table-configuration) ·
[Backups](#backups-constraints-and-verification) · [High load](#high-load-checklist)

## Quick start

Open one long-lived `DBreezeEngine::open(path)?` per database directory.
The example uses a private in-memory database so it can run repeatedly.
Share the engine across threads. Create and drop each transaction on one
thread, outside any `await`. Use the same key and value types on each access.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("users", 1_i32, "Alice")?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let row = tx.select::<i32, String>("users", 1)?;
    assert!(row.exists());
    assert_eq!(row.value()?.as_deref(), Some("Alice"));
    Ok(())
}
```

`dbreeze::Result<T>` is `std::io::Result<T>`. Propagate errors from each
operation, iterator item and commit. Check `exists()` to distinguish a
missing row from a stored null. Both return `None` from `value()?`.

## Transaction and Scheme API map

The counts include overloads and `Dispose` in DBreeze.Net8 1.147. Rust
combines overloads through typed arguments, options and return values.
The following groups cover the 79 `Transaction` methods. Use the linked
sections for examples and the more specialized CLR adapters.

| .NET operation group | Methods | Rust entry points |
|---|---:|---|
| [Lifetime and synchronization](#reservations-and-visibility) | 5 | `synchronize_tables`, `commit`, `rollback`, drop the transaction |
| [Row mutations](#engine-transactions-and-rows) | 14 | `insert`, `insert_or_skip`, `insert_part`, `remove_key`, `remove_returning`, `change_key`, `remove_all_keys`, `remove_all_keys_with_recreation` |
| [Data blocks](#composite-data) | 4 | `insert_data_block`, `update_data_block`, `select_data_block`, `insert_data_block_with_fixed_address`, `select_data_block_with_fixed_address` |
| [Batch writes](#ordered-writes-and-randomkeysorter) | 3 | `insert_random_key_sorter`, `remove_random_key_sorter`, `technical_set_table_overwrite_is_not_allowed` |
| [Objects](#object-indexes) | 4 | `object_get_new_identity_as`, `object_insert_with_options`, `object_remove_with_options`, `object_get_by_fixed_address` |
| [Nested tables](#composite-data) and [collections](#top-level-and-nested-collections) | 10 | `insert_table`, `select_table`, `insert_dictionary`, `select_dictionary`, `insert_hash_set`, `select_hash_set` |
| [Aggregates](#ordered-reads) | 3 | `count`, `min`, `max` |
| [Point reads](#lazy-values-across-commits) | 2 | `select`, `select_direct` |
| [Forward, backward and merged traversal](#ordered-reads) | 18 | `select_forward`, `select_backward`, `scan` with `Scan`, `multi_scan` |
| [Table replacement](#table-replacement) | 1 | `restore_table_from_the_other_file` |
| [Text search](#text-and-vectors) | 7 | `text_insert`, `text_append`, `text_remove`, `text_remove_all`, `text_get_documents_searchables`, `text_search_table`, `migrate_encrypted_text` |
| [HNSW](#vector-table-configuration) | 8 | `vectors_insert`, `vectors_search_similar`, `vectors_count`, `vectors_get_by_external_id`, `vectors_get_all`, `vectors_remove` |

For the six [Scheme operations](#table-maintenance-and-collection-updates)
use `db.scheme()` with `if_user_table_exists`, `get_user_table_names_starting_with`,
`get_table_path_from_table_name`, `rename_table`, `delete_table` and `dispose`.
Normally let the handle drop. Disposing a borrowed handle leaves the engine
and other handles usable. A rename can replace an existing destination.

## Typed values and error handling

Use DbUtf8, DbAscii and DbUnicode for the DBreeze text wrappers. DbUtf8 is
a distinct type as of 0.16.0. Convert a String with DbUtf8::from(value) and
read the text with get(). The wrappers replace malformed input in the same
way as .NET. Starting with 0.27.0, String also replaces malformed UTF-8.
For strict validation, read Vec<u8> and call std::str::from_utf8. DbAscii
replaces each non-ASCII UTF-16 code unit with a question mark.

### CLR defaults, key and value conversion

In 0.42.0 `DataTypesConvertor::convert_back_net8::<T>` uses the .NET
default of T for a null input and the DBreeze field reader for a
non-null array. `FromDbValue::Output` is T for value types, Option<T> for
references, and Option<U> for nullable U. Use `Utf16Unit`, `Utf16String`,
`DbText<E>` and `DecimalBits` for the full CLR representations.
`DataTypesConvertor::type_int()` and the other type marker methods
return TypeId values local to this process. Never persist TypeId.

```rust
use dbreeze::data_types::{DataTypesConvertor as C, Utf16Unit};
use std::any::TypeId;
fn main() -> dbreeze::Result<()> {
    assert_eq!(C::type_char(), TypeId::of::<Utf16Unit>());
    assert_eq!(C::convert_back_net8::<i32>(None)?, 0);
    assert_eq!(C::convert_back_net8::<Option<i32>>(None)?, None);
    assert_eq!(C::convert_back_net8::<String>(None)?, None);
    assert_eq!(C::convert_back_net8::<u32>(Some(&[0,0,0,7,8]))?, 7);
    assert_eq!(C::convert_back_net8::<Option<u32>>(Some(&[2,0,0,0,7]))?, Some(7));
    assert!(C::convert_back::<u32>(Some(&[0,0,0,7,8])).is_err());
    Ok(())
}
```

DBreeze.Net8 1.144 selects built-in converters by the concrete type.
Use `Net8DataTypesConvertor` to access the public type markers. Assigning
or clearing a marker affects only that field on the local instance.
Built-in conversions work before opening any database. Calling
`initialize()` repeatedly preserves the same behavior.

```rust
use dbreeze::data_types::{DataTypesConvertor as C, Net8DataTypesConvertor};
fn main() -> dbreeze::Result<()> {
    let mut types = Net8DataTypesConvertor::default();
    assert_eq!(types.convert_key(Some(&7_i32))?, Some(vec![128, 0, 0, 7]));
    types.initialize()?;
    let encoded = types.convert_value(Some(&7_i32))?;
    types.type_int = None;
    // Clearing the public marker preserves the built-in i32 codec.
    assert_eq!(types.convert_back::<i32>(encoded.as_deref())?, 7);
    types.type_int = Some(C::type_int());
    Ok(())
}
```

Use the canonical marker types. Pass a missing reference as `None` and
a populated nullable integer as `Some(&Some(7_i32))`. The two methods
`convert_value_with` and `convert_back_with` take a fallback for a custom
binary delegate. The declared `DbObject` type always rejects this fallback.
Identity generation checks the full width of the pending or stored
counter before updating it. A width mismatch returns
`FieldError::InvalidOperation` and leaves the original bytes intact.

For a point lookup `Row.key` keeps the supplied key. `key_net8()`
reads the key stored in the table or returns its type's default on a
miss. A lossy key conversion can change the result. `value_net8()`
uses the same payload cache as `value()` on transaction rows. Call
`exists()` and `value_bytes()` if a missing row, a null payload and a
stored default must be distinguished. These rules also apply to
`select_row` on a nested table. A DirectRow can read its payload again.

```rust
use dbreeze::{DBreezeEngine, data_types::DbAscii};
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert_null("cities", DbAscii::new("東京"))?;
    tx.commit()?;
    let city = tx.select::<DbAscii, i32>("cities", DbAscii::new("東京"))?;
    assert!(city.exists());
    assert_eq!(city.key.get(), "東京");
    assert_eq!(city.key_net8()?.unwrap().get(), "??");
    assert_eq!(city.value()?, None);
    assert_eq!(city.value_net8()?, 0);
    let absent = tx.select::<DbAscii, i32>("cities", DbAscii::new("X"))?;
    assert!(!absent.exists());
    assert_eq!(absent.key_net8()?, None);
    assert_eq!(absent.value_net8()?, 0);
    Ok(())
}
```

### CLR text and nullable wrappers

For a well-formed string use `DbAscii`, `DbUtf8` or `DbUnicode` as above.
Use `DbText<E>` with one of those encodings to preserve the original
UTF-16 units of Get and ToString, including an isolated surrogate or
a null value. `new` and `set` take `Option<Vec<u16>>`. `from_bytes` decodes
the input with the chosen encoding. `get` borrows the units, and
`get_bytes` returns the optional encoded result. A null value stored in
a row gives `None` on read. Check `exists()` separately.

```rust
use dbreeze::{DBreezeEngine, data_types::{DataTypesConvertor, DbText, DbUtf8}};
fn main() -> dbreeze::Result<()> {
    let mut value = DbText::<DbUtf8>::new(None);
    assert_eq!(DataTypesConvertor::convert_optional_key(Some(&value))?, None);
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.insert("values", 1, &value)?;
    value.set(Some(vec![0xd800, 65]));
    tx.insert("values", 2, &value)?;
    tx.commit()?;
    assert_eq!(value.get().unwrap(), [0xd800, 65]);
    let first = tx.select::<_, DbText<DbUtf8>>("values", 1)?;
    assert!(first.exists() && first.value()?.is_none());
    let saved = tx.select::<_, DbText<DbUtf8>>("values", 2)?.value()?.unwrap();
    assert_eq!(saved.get().unwrap(), [0xfffd, 65]);
    Ok(())
}
```

`Utf16String` represents a CLR string stored in UTF-8. `Utf16Unit`
represents System.Char. The key and value codecs use the same Rust types
as Biser. On disk, a single unmatched surrogate in a UTF-8 string or
a System.Char field becomes U+FFFD. Several distinct inputs can replace
the same key. Check the original units before writing if collisions
are unacceptable.

```rust
use dbreeze::{DBreezeEngine, Encode, data_types::{Utf16String, Utf16Unit}};
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("chars", Utf16Unit(0xd800), Utf16String(vec![0x41]))?;
    tx.insert("chars", Utf16Unit(0xfffd), "updated")?;
    tx.commit()?;
    assert_eq!(tx.count("chars")?, 1);
    assert_eq!(Some(Utf16Unit(65)).encode()?, [1, 65, 0]);
    Ok(())
}
```

### Null keys and renames

Use `Option<&str>` or `Option<&[u8]>` for nullable reference keys.
A missing key and an empty key are distinct. A populated nullable
integer is unsupported as a standalone key. A null insert key or either
null operand of `change_key` or `change_key_net8` yields `NullKey`.
The original record and earlier writes remain intact. Renaming a key
to itself issues a fresh pointer.

```rust
use dbreeze::{DBreezeEngine, exceptions::{DBreezeErrorCode, DBreezeException}};

fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("codes", Some(""), 42)?;
    tx.commit()?;
    assert!(!tx.select::<_, i32>("codes", None::<&str>)?.exists());
    assert!(!tx.remove_key("codes", None::<&str>)?);
    let error = tx.change_key("codes", Some(""), None).unwrap_err();
    assert_eq!(DBreezeException::from_io(&error).unwrap().code, DBreezeErrorCode::NullKey);
    tx.rollback();
    assert_eq!(tx.select::<_, i32>("codes", "")?.value()?, Some(42));
    Ok(())
}
```

### Enum keys and values

Use an exported enum such as `StorageMode` directly for known variants.
To preserve future variants or flags, use `EnumValue<E>` for both keys and
values. Implement `DbEnum` on an application type with the same signedness
and width as its .NET underlying integer. The raw integer is authoritative.
`variant()` returns None for numbers without a name. The CLR default is
zero even if no variant has that number.

```rust
use dbreeze::{DBreezeEngine, LockMode, StorageMode, data_types::{DbEnum, EnumValue}};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Code { Ok, Failed }

impl DbEnum for Code {
    type Repr = i16;
    fn to_repr(self) -> i16 {
        match self { Self::Ok => 7, Self::Failed => -3 }
    }
    fn from_repr(n: i16) -> Option<Self> {
        match n { 7 => Some(Self::Ok), -3 => Some(Self::Failed), _ => None }
    }
    fn clr_type_name() -> &'static str { "App.Code" }
}

fn main() -> dbreeze::Result<()> {
    type V = EnumValue<Code>;
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.synchronize_tables(&["codes", "modes"])?;
    tx.insert("codes", V::new(Code::Failed), V::from_raw(-1))?;
    tx.insert("modes", StorageMode::Memory, LockMode::Shared)?;
    tx.commit()?;
    let row = tx.select::<V, V>("codes", V::from_raw(-3))?;
    assert_eq!(row.key_net8()?.variant(), Some(Code::Failed));
    let value = row.value_net8()?;
    assert_eq!(value.variant(), None);
    assert_eq!(value.raw(), -1);
    Ok(())
}
```

With DBreeze.Net8 1.144, a populated `Option<EnumValue<E>>` has the
same key and default value bytes as `EnumValue<E>`. A missing value maps
to null. Reading a populated nullable field requires exactly the underlying
integer width. For an existing custom value format, configure both binary
delegates on `Net8CustomSerializator` and use the converter's
`*_with_codec` methods. Keys always use the underlying integer format.

### Enum fields in serialized data

`DbMJson` uses numeric enum values in fields and arrays. Use
`EnumProperty<E>` for dictionary keys that contain .NET enum names
or unknown numeric values. A bare integer key always spells the number.
The built-in XML types require exact CLR names. Use `NeighbourSelection`
for the Single XML tag and `XmlNeighbourSelection64` for Double.

```rust
use dbreeze::{StorageMode, data_types::{DbMJson, DbXml, EnumProperty, EnumValue}};
use std::collections::BTreeMap;

fn main() -> dbreeze::Result<()> {
    type Mode = EnumValue<StorageMode>;
    let fields = BTreeMap::from([(EnumProperty::from(StorageMode::Disk), Mode::from_raw(-1))]);
    let wrapped = DbMJson::new(fields)?;
    assert_eq!(wrapped.serialized_object(), r#"{"DISK":-1}"#);
    let read = wrapped.get()?.unwrap();
    assert_eq!(read[&EnumProperty::from(StorageMode::Disk)].raw(), -1);
    let xml = DbXml::new(StorageMode::Memory)?;
    assert_eq!(xml.serialized_object(), "<eStorage>MEMORY</eStorage>");
    assert!(DbXml::new(Mode::from_raw(-1)).is_err());
    Ok(())
}
```

### Object arrays and composite keys

`BytesProcessing::to_bytes`, `to_bytes_with_first`, `to_index` and
`ObjectIndex::from_parts` use the .NET object array conventions. A boxed
`Some(8_i16)` contributes the two bytes of the i16. A null element
causes an error in ToBytes and ToIndex and drops a secondary object
index. A present `DbText` with a null string contributes zero bytes and
keeps the index. This can produce a key containing only the index number.
Before 0.42.0 Rust could drop such an index. Check old data by its primary
key. Explicitly rewrite any missing secondary indexes after checking for
collisions. Component lengths are absent from this format. Use fixed
widths or include your own length fields for adjacent variable parts.

```rust
use dbreeze::{Encode, data_types::{to_index, DbAscii, DbText}, utils::BytesProcessing};
fn main() -> dbreeze::Result<()> {
    let absent = None::<u8>;
    let wrapper = DbText::<DbAscii>::new(None);
    let parts: &[&dyn Encode] = &[&7_u8, &wrapper, &Some(8_i16)];
    assert_eq!(to_index(4, parts)?, [4, 7, 128, 8]);
    assert_eq!(BytesProcessing::to_bytes(parts)?, Some(vec![7, 128, 8]));
    assert_eq!(BytesProcessing::to_bytes_with_first(&absent, parts)?, None);
    assert!(to_index(4, &[&absent]).is_err());
    Ok(())
}
```

For erased elements of an object array, `DbObject` recognizes the standard
scalars, their nullable forms, named text wrappers, byte vectors and DBreeze
enums. Use `DataTypesConvertor::box_encoded` to retain the Encode
implementation of a generic or application-specific type. An ordinary
slice of `&dyn Encode` already contains the codec for each element.

Bind a custom serializer with `DataTypesConvertor::custom_value` for
a nullable byte result or `CustomSerializator::binary_value` for a stored
binary delegate. These are local bindings. An existing object whose
serializer returns null contributes zero bytes to a composite key.

```rust
use dbreeze::{Result, data_types::{DataTypesConvertor as C, DbObject, to_index}};
fn main() -> Result<()> {
    let id: DbObject = Box::new(1_i32);
    assert!(C::convert_value(&id).is_err());
    let skip = C::custom_value(7_u8, |_| Ok(None));
    let tag = C::box_encoded(C::custom_value(2_u8, |n| Ok(Some(vec![0xa5, *n]))));
    assert_eq!(C::convert_value(&skip)?, None);
    assert_eq!(to_index(4, &[&id, &skip, &tag])?, [4,128,0,0,1,0xa5,2]);
    Ok(())
}
```

For custom codecs, `Encode::boxed_bytes` defaults to the owned result
of `encode_boxed`. Override it only if the optional bytes and errors stay
identical. The scratch buffer lives for one component. The Rust helper
`data_types::to_bytes` joins explicit encoded fields, including nullable
markers. Use `utils::BytesProcessing::to_bytes` for the boxed form.

### Serialized values

DbMJson, DbXml and DbCustomSerializer are value types. Each stores the
serialized UTF-8 string and deserializes on get(). serialized_object() gives
access to the text even when the schema is unknown. A default wrapper has
an empty payload and get() returns None. This differs from a missing row.

```rust
use dbreeze::{DBreezeEngine, data_types::{DbMJson, DbXml, DbUnicode}};

fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.synchronize_tables(&["people-json", "tags-xml"])?;
    tx.insert("people-json", DbUnicode::new("person"), DbMJson::new(vec![1_i32, 2])?)?;
    tx.insert("tags-xml", DbUnicode::new("tags"), DbXml::new(vec!["A&B".to_owned()])?)?;
    tx.commit()?;
    let row = tx.select::<_, DbMJson<Vec<i32>>>("people-json", DbUnicode::new("person"))?;
    assert_eq!(row.value()?.unwrap().get()?, Some(vec![1,2]));
    let row = tx.select::<_, DbXml<Vec<String>>>("tags-xml", DbUnicode::new("tags"))?;
    assert_eq!(row.value()?.unwrap().get()?, Some(vec!["A&B".to_owned()]));
    Ok(())
}
```

For a nullable byte array use `Option<Vec<u8>>`. A default wrapper has
no serialized text. A JSON null contains the four characters `null`.

```rust
use dbreeze::{Result, data_types::DbMJson};

fn main() -> Result<()> {
    type Payload = DbMJson<Option<Vec<u8>>>;
    assert_eq!(Payload::default().get()?, None);
    assert_eq!(Payload::new(None)?.get()?, Some(None));
    let bytes = Payload::new(Some(vec![251, 252, 253]))?;
    assert_eq!(bytes.serialized_object(), r#""+/z9""#);
    Ok(())
}
```

For MJSON, implement serde Serialize and Deserialize with the .NET property
names and order. The reader matches Unicode struct field names without
regard to case. Dictionary keys keep their case. A top-level Vec<u8> is
Base64. Use DbByteArray for byte[] inside a DTO or collection. A nested
Vec<u8> writes JSON numbers. Use the actual enum representation of the
other application. Non-finite f32 and f64 values cause an MJSON error,
including inside dictionaries and collections.

```rust
use dbreeze::data_types::{DbMJson, DbByteArray, DbXml, Decimal};

fn main() -> dbreeze::Result<()> {
    let binary = vec![None, Some(DbByteArray(vec![251, 252, 253]))];
    let j = DbMJson::new(binary.clone())?;
    assert_eq!(j.serialized_object(), r#"[null,"+/z9"]"#);
    assert_eq!(DbXml::new(binary.clone())?.get()?, Some(binary));
    let price = Decimal { coefficient: -123400, scale: 4 };
    let prices = DbMJson::new(vec![Some(price), None])?;
    assert_eq!(prices.serialized_object(), "[-12.3400,null]");
    assert_eq!(prices.get()?, Some(vec![Some(price), None]));
    Ok(())
}
```

For an empty wrapper, `get_net8` returns the Rust default for T. Use
`Option<T>` to model a CLR reference. A direct call to
`JsonSerializator::deserialize_mjson_net8` reports a parse error for
empty input. DBreeze.Net8 1.144 preserves whitespace-only XML strings.
Use `serialized_object` when you need the exact original markup.

```rust
use dbreeze::data_types::{DbMJson, DbXml, JsonSerializator};

fn main() -> dbreeze::Result<()> {
    assert_eq!(DbMJson::<i32>::default().get_net8()?, 0);
    assert_eq!(DbXml::<Option<String>>::default().get_net8()?, None);
    assert_eq!(DbMJson::from_utf16(None)?.serialized_object(), "null");
    let empty = DbXml::from_utf16(Some(&[]))?;
    assert_eq!(empty.get_net8()?.as_deref(), Some(""));
    let doc: Vec<_> = "42".encode_utf16().collect();
    assert_eq!(JsonSerializator::deserialize_mjson_net8::<i32>(Some(&doc))?, 42);
    Ok(())
}
```

For XML and MJSON, DateTime means Unspecified. Use DbDateTime to preserve
the UTC flag. DateTimeOffset carries wall-clock ticks and an explicit zone
offset in minutes. Local DateTime conversion depends on the application's
time zone. For TimeSpan use signed 100 ns ticks. Both DbXml and DbMJson
support DateOnly (zero-based day number) and TimeOnly (ticks since midnight).
XML writes YYYY-MM-DD or HH:mm:ss.fffffff with seven fractional digits.
In XML a historical empty date or time element returns the minimum value.
Read `xsi:nil` as None with `Option<T>`. Preserve the model's default for a
missing field in `XmlValue::read_element`. A historical empty element carries
no original calendar value. Use `serialized_object()` to inspect the markup.

```rust
use dbreeze::data_types::{DateOnly, DbXml, TimeOnly};

fn main() -> dbreeze::Result<()> {
    let days = vec![Some(DateOnly(737483)), None];
    let row = DbXml::new(days.clone())?;
    assert!(row.serialized_object().contains("<DateOnly>2020-02-29</DateOnly>"));
    assert_eq!(row.get()?, Some(days));
    let clock = DbXml::new(TimeOnly(1))?;
    assert!(clock.serialized_object().contains("00:00:00.0000001"));
    let old = DbXml::<Option<DateOnly>>::from_serialized("<DateOnly />");
    assert_eq!(old.get_net8()?, Some(DateOnly(0)));
    let text = DbXml::new(" \t\r\n".to_string())?;
    assert_eq!(text.get()?.as_deref(), Some(" \t\r\n"));
    Ok(())
}
```

```rust
use dbreeze::data_types::{DateTime, DbDateTime, DateTimeOffset, DbMJson, DbXml};
use dbreeze::utils::biser::TimeSpan;

fn main() -> dbreeze::Result<()> {
    let value = DateTime(621_355_968_000_000_001);
    let stamp = DbDateTime { value, utc: true };
    assert_eq!(DbMJson::new(stamp)?.serialized_object(), r#""1970-01-01T00:00:00.0000001Z""#);
    let local = DateTimeOffset { local: value, offset_minutes: 330 };
    assert_eq!(DbXml::new(local)?.get()?, Some(local));
    let interval = DbXml::new(TimeSpan(-1))?;
    assert_eq!(interval.serialized_object(), "<TimeSpan>-PT0.0000001S</TimeSpan>");
    Ok(())
}
```

Implement XmlValue for custom schemas. Write attributes with XmlAttributes
and child elements with XmlSerializator::element. Keep the .NET spelling
and declaration order. The order model in tools/wrappers.rs demonstrates
nested elements, decimal prices and empty item lists.

```rust
use dbreeze::{Result, data_types::{DbXml, XmlAttributes, XmlElement, XmlValue}};

#[derive(PartialEq, Debug)]
struct Item(String);

impl XmlValue for Item {
    const ROOT: &'static str = "Item";
    fn write_attributes(&self, out: &mut XmlAttributes<'_>) -> Result<()> {
        out.write("sku", &self.0)
    }
    fn write_content(&self, _: &mut String) -> Result<()> { Ok(()) }
    fn read_element(node: XmlElement<'_, '_>) -> Result<Self> {
        let sku = node.attribute("sku").ok_or_else(|| std::io::Error::other("missing sku"))?;
        Ok(Item(sku.to_owned()))
    }
}

fn main() -> Result<()> {
    let xml = DbXml::new(Item("A&B".into()))?;
    assert!(xml.serialized_object().ends_with(r#" sku="A&amp;B" />"#));
    assert_eq!(xml.get()?, Some(Item("A&B".into())));
    Ok(())
}
```

Pass a typed CustomSerializator with your own string or byte callbacks.
The string wrapper uses UTF-8. For binary records call serialize_bytes and
deserialize_bytes explicitly. Callbacks are local to the codec instance.

```rust
use dbreeze::data_types::{CustomSerializator, DbCustomSerializer};
use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};

fn main() -> dbreeze::Result<()> {
    let codec = CustomSerializator::<i32> {
        serializator: Some(|v| Ok(v.to_string())),
        deserializator: Some(|s| s.parse().map_err(std::io::Error::other)),
        ..Default::default()
    };
    let wrapped = DbCustomSerializer::new(42, &codec)?;
    assert_eq!(wrapped.get(&codec)?, Some(42));
    let err = codec.deserialize_custom("bad").unwrap_err();
    let detail = DBreezeException::from_io(&err).unwrap();
    assert_eq!(detail.code, DBreezeErrorCode::CustomDeserialization);
    Ok(())
}
```

For CLR callback behavior, pass a `Net8CustomSerializator` explicitly.
The encoder sees boxed values. A decoder receives the declared TypeId.
For a boxed enum use `Net8CustomSerializator::box_enum`. Pass the same
codec to `Net8DataTypesConvertor::convert_value_with_codec` and
`convert_back_with_codec` for binary fallback. Binary errors propagate
directly. The UTF-16 wrapper below captures the original text at creation.
Each call to get uses the current decoder. An empty string returns the CLR
default. A null string reaches the decoder but fails UTF-8 encoding.

```rust
use dbreeze::data_types::{Net8CustomSerializator, Net8DbCustomSerializer, Utf16String};
use std::any::TypeId;

fn main() -> dbreeze::Result<()> {
    let mut codec = Net8CustomSerializator {
        serializator: Some(Box::new(|v| {
            let n = *v.unwrap().downcast_ref::<i32>().unwrap();
            Ok(Some(Utf16String(n.to_string().encode_utf16().collect())))
        })),
        deserializator: Some(Box::new(|s, ty| {
            assert_eq!(ty, TypeId::of::<i32>());
            let n = String::from_utf16_lossy(s.unwrap()).parse::<i32>()
                .map_err(std::io::Error::other)?;
            Ok(Some(Box::new(n)))
        })),
        ..Default::default()
    };
    let w = Net8DbCustomSerializer::new(Some(&31_i32), &codec)?;
    assert_eq!(w.get(&codec)?, 31);
    codec.deserializator = Some(Box::new(|_, _| Ok(Some(Box::new(72_i32)))));
    assert_eq!(w.get(&codec)?, 72);
    assert_eq!(Net8DbCustomSerializer::<i32>::default().get(&codec)?, 0);
    Ok(())
}
```

Library calls return std::io::Result. DBreezeException::from_io is optional.
Only classified errors carry a DBreeze code. Native filesystem errors can
be inspected with kind() and raw_os_error(). Use with_source to retain a cause
when constructing an error yourself. The compatibility factory `throw()`
preserves the source for every code, including unknown codes.

### CLR exceptions and malformed UTF-16

Use `from_utf16` on either exception class to retain every CLR code unit.
`None` supplies the class default message. An empty slice supplies an empty
message. Read `message_utf16()` for exact comparisons. Display substitutes
U+FFFD for isolated surrogates.

For the reference factory, pass `throw_net8` a named code or an
`EnumValue<DBreezeErrorCode>`. A Rust error supplies its Display text.
For a rendered CLR cause, pass `ClrExceptionText` with the original
exception's ToString result. RegisterTableWrite preserves literal
braces. A missing cause produces the registration message alone.

```rust
use dbreeze::exceptions::{ClrExceptionText, DBreezeErrorCode as Code, DBreezeException};
use std::error::Error;

fn main() -> dbreeze::Result<()> {
    let source = [0x0041, 0xd800];
    let direct = DBreezeException::from_utf16(Some(&source), None);
    assert_eq!(direct.message_utf16().as_ref(), source);
    let rendered = ClrExceptionText("message {0}".encode_utf16().collect());
    let failure = DBreezeException::throw_net8(
        Code::RegisterTableWrite, None, Some(Box::new(rendered))
    )?;
    assert!(failure.to_string().ends_with(" message {0}"));
    assert!(failure.source().unwrap().is::<ClrExceptionText>());
    Ok(())
}
```

## Read cache configuration

```rust
use dbreeze::{CacheOptions, Configuration, DBreezeEngine};
fn open_with_limits(folder: std::path::PathBuf) -> dbreeze::Result<DBreezeEngine> {
    let options = CacheOptions { page_slots: 2048, node_slots: 512 };
    let config = Configuration { folder: Some(folder), ..Default::default() };
    let engine = DBreezeEngine::with_cache(config, options)?;
    engine.set_draft_node_budget(16 * 1024 * 1024)?;
    let usage = engine.cache_usage()?;
    assert!(usage.pages <= options.page_slots && usage.nodes <= options.node_slots);
    Ok(engine)
}
```

## Large local disk transactions

The engine shares a soft 16 MiB budget for decoded primary write nodes.
Call `engine.set_draft_node_budget(bytes)?` to tune it (minimum 1 MiB).
Random writes to many branches benefit from a larger budget. Each active
local table may retain a small working set, one key path and a 1 MiB
append buffer. Ordinary local inserts can append full buffers directly to
the table before commit. Committed readers still see the previous root
and file boundary. File length alone does not indicate a successful commit.
After a crash, unreachable bytes may remain at the end of the file.

Large individual writes, evicted nodes, backup logging, edits to streamed
pages and retained dirty snapshots can still require private temporary
files beside the table. Allow space for both the draft and the growing
table. The directory must permit temporary file creation.

The budget excludes node IDs, overwritten ranges, snapshots, read caches,
RKS queues and application values. It does not bound process memory.
Use explicit RKS flushes for large queued loads. A spill never commits a
transaction. The writer still sees its changes and can roll them all back.

## Direct byte storage

Use the `Storage` trait with `StorageLayer` for direct access to an isolated
storage file. Database applications should use the engine and transactions.
Do not open an active engine's table separately. The storage layer has no
schema or multi-table journal. The first 64 bytes are reserved for a root.

```rust
use dbreeze::{Configuration, Result, storage::{Storage, StorageLayer, TrieSettings}};

fn main() -> Result<()> {
    let mut store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let pointer = store.table_write_to_the_end(b"base")?;
    assert_eq!(pointer, [0, 0, 0, 0, 64]);
    store.commit()?;
    store.table_write_by_offset(&pointer, b"edit")?;
    store.transactional_commit()?;
    assert_eq!(store.table_read(false, &pointer, 4)?, b"edit");
    assert_eq!(store.table_read(true, &pointer, 4)?, b"base");
    store.transactional_rollback()?;
    assert_eq!(store.table_read(false, &pointer, 4)?, b"base");
    Ok(())
}
```

Default configuration selects memory. For disk, set `Configuration::folder`
to a directory and pass the actual file path to `StorageLayer::new`.
Use an identical pointer width (1 to 8, default 5) when reopening the file.
The offset may be numeric or a borrowed big-endian byte slice. The first
argument to `table_read` requests the committed view when true. The raw
storage API preserves appended space during rollback. Restore the root to
control logical visibility. For repeated reads, reuse the destination
with `table_read_into` and consume only the returned prefix.

```rust
use dbreeze::{Configuration, storage::{Storage, StorageLayer, TrieSettings}};
fn main() -> dbreeze::Result<()> {
    let mut store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let ptr = store.table_write_to_the_end(b"word")?;
    let mut out = [0xFF; 8];
    let len = store.table_read_into(false, &ptr, &mut out)?;
    assert_eq!(&out[..len], b"word");
    assert_eq!(&out[len..], &[0xFF; 4]);
    Ok(())
}
```

A prepared write must be finished with
`transactional_commit_is_finished` or undone with `transactional_rollback`
before the next write. Recreating files discards all data. Replacing a
local table consumes its source files.

### CLR storage buffers

Both `StorageLayer` and `Net8StorageLayer` take a snapshot of the input
before a storage write returns. A caller can reuse a `StorageBuffer`
immediately after `table_write_shared`, even for overlapping random
writes. This rule applies to direct storage. A queued RandomKeySorter
entry can still retain a shared buffer until flush.

Without active incremental backup you can use a dedicated local or
remote file such as `orders.2026.data`. Its companions are
`orders.2026.data.rol` and `orders.2026.data.rhp`. With active backup,
use a canonical decimal table number with no extension. Restore uses
the recorded number. Each store captures the backup mode when opened.

```rust
use dbreeze::{Configuration, storage::{Net8StorageLayer, StorageBuffer, TrieSettings}};
fn main() -> dbreeze::Result<()> {
    let mut store = Net8StorageLayer::new(
        "memory", Some(TrieSettings::default()), Some(Configuration::default())
    )?;
    let ptr = store.table_write_to_the_end(Some(&[1, 2, 3]))?;
    store.commit()?;
    let data = StorageBuffer::new(vec![4, 5, 6]);
    store.table_write_shared(&ptr[..], &data)?;
    store.table_write_by_offset(65, Some(&[9]))?;
    data.overwrite(0, &[7, 7, 7])?;
    assert_eq!(store.table_read(false, 64, 3)?, [4, 9, 6]);
    store.transactional_commit()?;
    assert_eq!(store.table_read(true, 64, 3)?, [1, 2, 3]);
    store.transactional_rollback()?;
    assert_eq!(store.table_read(false, 64, 3)?, [1, 2, 3]);
    Ok(())
}
```

With this interface, validate pointer lengths before writing. The CLR
array decoder masks shift distances modulo 64, so oversized pointers
can alias valid offsets. Use the matching two-phase finish or rollback
after prepare. A successful ordinary commit or rollback also ends the
prepared phase in 1.144. Rollback hides an appended tail from committed
reads. Raw draft reads can still return those physical bytes.

## Direct LianaTrie access

Use `LTrieRow::from_link(&root, link)` for a new lazy read of a raw
record address. It leaves the key empty. Calling `set_link_to_value` on an
existing row keeps its key and discards the previous value, address and
length, even when assigning the same link. A positive signed 64-bit offset
can have any number of leading zero bytes. A valid offset alone does not
establish that a record belongs to a given key.

On a mutable raw row, call `LTrieRow::read_partial_value` or
`read_full_value` to update the value pointer and length as in .NET.
The immutable `get_*` variants leave the metadata unchanged. A zero-byte
committed read initializes the address even for an empty or null value.
A fresh draft read initializes the address only for a nonempty result.

For .NET code that manually changes fields, call `row.into_net8()` on a
lookup result or construct a `Net8LTrieRow` with a null key. Public field
writes can redirect reads within the physical table. Use only valid offsets.
Assigning `None`, an empty or zero link, or an out-of-range address makes
the raw row absent. After editing bytes through `link_to_value_mut()`,
`exists()` reflects the new address. The next mutable value read or
`detach()` refreshes the cached fields. Use the setter when you need the
public fields cleared immediately. A typed wrapper keeps the key and
existence captured at construction.

```rust
use dbreeze::{Configuration, Result, liana_trie::{LTrie, Net8LTrieRow},
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(store)?;
    let (link, _) = trie.add(b"id", Some(b"1234"), false)?;
    trie.commit()?;
    let root = trie.get_trie_read_node();
    let mut raw = Net8LTrieRow::new(&root);
    raw.set_link_to_value(Some(link))?;
    assert!(raw.exists() && raw.key.is_none());
    assert_eq!(raw.read_partial_value(0, 0, true)?, Some(vec![]));
    assert!(raw.value_start_pointer >= 64);
    assert_eq!(raw.value_full_length, 4);
    assert_eq!(raw.read_partial_value(2, 8, true)?, Some(b"34".to_vec()));
    Ok(())
}
```

To keep a physical row across changes to its tree, call `detach()` after
`into_net8()`. Each access takes the original tree. A saved link can still
point to old bytes when an update relocates a record. Look up the key again
for current data. An eager row can return its cached value after recreation.
Its root, link and existence checks fail with `StaleTableLinks`.

```rust
use dbreeze::{Configuration, Result, liana_trie::{LTrie, Net8LTrieRootNode},
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut tree = LTrie::new(store)?;
    tree.add(b"id", Some(b"1234"), false)?;
    tree.commit()?;
    let mut saved = tree.get_key(b"id", true, true)?.into_net8().detach();
    let mut view = Net8LTrieRootNode::new(Some(&tree))?;
    view.records_count = 73;
    assert_eq!(view.count(), 73);
    assert_eq!(tree.count(true), 1);
    tree.add(b"id", Some(b"5678"), false)?;
    tree.itr_commit()?;
    assert_eq!(saved.read_full_value(&tree, true)?, Some(b"1234".to_vec()));
    tree.itr_commit_finished()?;
    assert_eq!(saved.read_partial_value(&tree, 1, 2, true)?, Some(b"67".to_vec()));
    tree.remove_all(false)?;
    tree.commit()?;
    assert_eq!(saved.root(&tree)?.records_count, 1);
    assert_eq!(tree.count(true), 0);
    tree.remove_all(true)?;
    assert!(saved.exists(&tree).is_err());
    Ok(())
}
```

`Net8LTrieRootNode` holds editable fields for a single view. Its arrays are
owned copies. `new_row()` copies the current empty pointer without recomputing
existence. Pass the original view to `row.root_with_fields(&view)` after edits.
Use `edit_root()` for writes to the tree.

For a CLR `ITrieRootNode` argument, pass a borrowed `TrieRootNode`
to `count_root_net8` or `resolve_root_net8`. Passing `None` selects
the draft. Only the count operation uses an edited count field.

```rust
use dbreeze::{Configuration, Result, liana_trie::{LTrie, TrieRootNode},
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(store)?;
    trie.add(b"id", Some(b"1234"), false)?;
    let saved = trie.get_trie_read_node();
    let view: &dyn TrieRootNode = &saved;
    assert_eq!(trie.count_root_net8(Some(view))?, 0);
    assert_eq!(trie.count_root_net8(None)?, 1);
    assert!(!trie.resolve_root_net8(Some(view))?.get_key(b"id", true)?.exists());
    Ok(())
}
```

After saving level zero, `trie.draft_root().link_to_zero_node()` exposes
the prepared link. Readers see the committed link until publication.

For interchangeable incremental backups, use a canonical numeric file
name such as `10000001`. In 1.144, local and remote stores parse the name
when backup is active at open time. In memory the name is an identifier.

Use `new_net8` when the filename itself may be null or when checking a raw
numeric storage mode. Pass `None` for the mode to use the configuration.
`dbreeze_configuration_mut()` changes the public view. The open handles,
backup association and transport stay with the original backend.
`table_dispose_net8()` releases handles while keeping the metadata readable.
Use `try_table_dispose_net8()?` to receive a remote close error. Either call
consumes the opening once, even when the server reply is lost.
Reopen the table to resume work. Normal `table_dispose()` consumes the owner.

```rust
use dbreeze::{Configuration, storage::{Net8StorageLayer, TrieSettings}};
fn main() -> dbreeze::Result<()> {
    let mut store = Net8StorageLayer::new_net8(
        None, Some(TrieSettings::default()), Some(Configuration::default()), None
    )?;
    assert!(store.table_file_name_net8().is_none());
    store.table_write_to_the_end(Some(b"abc"))?;
    store.commit()?;
    let time = store.storage_fix_time();
    store.try_table_dispose_net8()?;
    store.table_dispose_net8();
    assert_eq!(store.storage_fix_time(), time);
    assert_eq!(store.length(), 67);
    assert!(store.table_read(false, 0, 1).is_err());
    Ok(())
}
```

`restore_table_from_the_other_table_net8(Some(path))` consumes a closed
local donor, including any rollback and marker files. Ensure exclusive
access to both sets of files. Rust rejects short headers, overlapping paths
and invalid active logs before replacing the destination.
Complete pending writes first. This low-level operation accepts raw storage.
Use the transaction method to validate the reachable trie as well.

Use `liana_trie::LTrie` to own one isolated trie. Opening the file loads keys
and record locations into memory. For larger databases, prefer DBreezeEngine
and its on-demand primary index. A root or row borrows the trie until its
last use. Finish reading before the next mutation.

```rust
use dbreeze::{Configuration, Result, Scan, liana_trie::LTrie,
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(store)?;
    let (ptr, existed) = trie.add(b"abc", Some(b"123"), false)?;
    assert!(!existed && ptr.len() == 5);
    trie.commit()?;
    trie.add_partially(b"abc", b"X", 1)?;
    trie.itr_commit()?;
    let root = trie.get_trie_read_node();
    let old = root.get_key(b"abc", true)?;
    assert_eq!(old.get_full_value(true)?.unwrap(), b"123");
    trie.itr_commit_finished()?;
    let scan = Scan::default().committed().prefix(&b"a"[..])?;
    let row = trie.iterate(scan).next().unwrap()?;
    assert_eq!(row.get_partial_value(1, 2, true)?.unwrap(), b"X3");
    Ok(())
}
```

For a directional walk over a raw trie, pass the lazy flag to the constructor.
Each operation takes a final committed flag. The closest-prefix depth is a
zero-based branch index. A leaf may match at the first byte even if several
leading bytes are identical. An empty search key returns no rows.

```rust
use dbreeze::{Configuration, Result, liana_trie::{LTrie, Transactable, iterations::Forward},
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(store)?;
    trie.modification_thread_id(42);
    trie.add(b"abc", Some(b"1"), false)?;
    trie.add(b"abd", Some(b"2"), false)?;
    trie.single_commit()?;
    let mut walk = Forward::new(&trie.get_trie_read_node(), true);
    let rows = walk.closest_prefix(b"abe", true)?.collect::<Result<Vec<_>>>()?;
    assert_eq!(walk.prefix_deep, 1);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].get_full_value(true)?.unwrap(), b"2");
    trie.transaction_is_finished(42)?;
    Ok(())
}
```

During a lazy raw scan, the initial value address and length are -1 and 0,
including at the first and last row. Call `key_bytes()` to distinguish a
missing extreme from an existing empty key. A failed point lookup retains
the requested key.

Use `iterations::Iteration` with `iterate_net8` for nullable CLR bounds.
A null closest-prefix argument fails at the call. A null start on a
range fails on the first iterator step. A null stop is checked only if
the initial branch of the scan exists.

```rust
use dbreeze::{Configuration, Result, liana_trie::{LTrie, iterations::Iteration},
              storage::{StorageLayer, TrieSettings}, utils::FieldError};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(store)?;
    assert!(trie.iterate_forward_for_minimal(true, true)?.key_bytes().is_none());
    trie.add(&[], Some(b"first"), false)?;
    trie.commit()?;
    let root = trie.get_trie_read_node();
    let mut first = root.iterate_forward_for_minimal(true)?;
    assert_eq!(first.key_bytes(), Some(&[][..]));
    assert_eq!(first.value_start_pointer, -1);
    assert_eq!(first.read_full_value(true)?, Some(b"first".to_vec()));
    let mut rows = root.iterate_net8(Iteration::StartFrom(None, true), false, true)?;
    let error = rows.next().unwrap().err().unwrap();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::NullReference));
    assert!(rows.next().is_none());
    Ok(())
}
```

`transaction_is_finished` discards unfinished edits even if the argument
differs from the last modification thread. It does not enforce thread
ownership. Use engine transactions to coordinate concurrent writers.

For a manual participant, `get_trie_read_node_with_version()` returns the
root and the matching `dt_table_fixed`. Use `table_name_net8()` and
`set_table_name_net8()` for a nullable table name. On both
`StorageLayer` and `Net8StorageLayer`, finishing a modified trie without
preparing it returns an error and preserves the draft. Repeating a
successful prepare is safe. Until finish or rollback, the committed
reader keeps the old root and the trie rejects edits, including edits
to nested tables and calls to `single_commit()`.

Roll back a failed prepare. If a local finish fails, retry
`itr_commit_finished()` on that trie. The rollback marker may already
have reached disk, so the trie rejects rollback at this point. Reopen
the storage after a remote error with an uncertain outcome.

```rust
use dbreeze::{Configuration, Result,
              liana_trie::{LTrie, Transactable},
              storage::{Net8StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = Net8StorageLayer::new("memory", Some(TrieSettings::default()),
                                      Some(Configuration::default()))?;
    let mut trie = LTrie::new(store)?;
    trie.set_table_name_net8(Some(String::new()));
    assert_eq!(trie.table_name_net8(), Some(""));
    trie.add(b"id", Some(b"record"), false)?;
    assert!(trie.itr_commit_finished().is_err());
    trie.itr_commit()?;
    trie.itr_commit()?;
    assert!(trie.add(b"late", Some(b"edit"), false).is_err());
    assert!(trie.single_commit().is_err());
    assert_eq!(trie.count(true), 0);
    trie.itr_commit_finished()?;
    let (root, version) = trie.get_trie_read_node_with_version();
    assert_eq!(version, trie.dt_table_fixed);
    assert_eq!(root.records_count(), 1);
    trie.transaction_is_finished(1)?;
    Ok(())
}
```

Use `OpenTable` for ownership of a single raw trie. For .NET code that
replaces or clears the public reference, `Net8OpenTable` holds an
optional `SharedTrie`. Its first `dispose()` closes the current trie for
all aliases. The usage count is independent. A `SharedTrie::with` callback
has exclusive access. Do not acquire or close the same handle inside it.

Raw child roots and nodes use five-byte pointers even when the master
uses a different width (1 to 8 bytes). The writable child exclusively
borrows its master. Commit and roll back on the master after releasing
the child. `save_gm_nodes_starting_from` writes draft nodes at or below
the specified depth without publishing the root.

```rust
use dbreeze::{Configuration, Result, liana_trie::LTrie,
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(store)?;
    let mut orders = trie.insert_table(b"account", 2)?;
    orders.insert(10_i32, "paid")?;
    orders.get_table(20_i32, 0)?.insert(1_i32, "item")?;
    trie.save_gm_nodes_starting_from(0)?;
    trie.commit()?;
    let parent = trie.get_key(b"account", true, true)?.typed::<String, Vec<u8>>()?;
    let orders = parent.get_table(2)?;
    let row = orders.select::<i32, String>(10)?;
    assert_eq!(row.value()?.as_deref(), Some("paid"));
    let items = orders.get_table(20_i32, 0)?;
    assert_eq!(items.select::<i32, String>(1)?.value()?.unwrap(), "item");
    Ok(())
}
```

`LTrie::get_table_net8` takes a mutable raw row from the same tree.
DBreeze.Net8 1.143 could write a child root using the master's width
while its nodes used five-byte links. Rust and 1.144 reject such a
mixed root before changing the draft. Preserve the file for diagnosis.

```rust
use dbreeze::{Configuration, Result, liana_trie::LTrie,
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new_net8(Some(store))?;
    assert!(trie.insert_table_net8(b"account", 1 << 26).is_err());
    trie.insert_table_net8(b"account", 0)?.insert(7_i32, "one")?;
    trie.commit()?;
    let mut raw = trie.get_key(b"account", true, true)?.into_net8();
    let child = trie.get_table_net8(&mut raw, 0, true)?;
    assert_eq!(child.select::<i32, String>(7)?.value()?.as_deref(), Some("one"));
    Ok(())
}
```

With `get_key(key, committed, lazy)`, use the same committed flag when
reading the value. Check `exists()` separately because an existing key can
hold null. Keep the entire 16-byte address returned by `insert_data_block`
on every update. To clear a trie transactionally call `remove_all(false)`.
Passing true immediately recreates the files. Use the engine for nested
tables, schema operations and transactions spanning multiple tries.

## Byte and string helpers

For a typed table value use `Decode::decode`. For an individual scalar field
read by .NET BytesProcessing use `FromDbBytes::from_db_bytes`. It can read
the first field from a longer buffer. An optional field must have exactly
the expected length. For a UTF-16 code unit use `first_utf16_unit`.
`DecimalBits` matches the four unsigned words of Decimal.GetBits and
preserves the sign of zero.

```rust
use dbreeze::{Decode, Encode, Result, data_types::DecimalBits,
    utils::{BytesProcessing, FromDbBytes}};

fn main() -> Result<()> {
    let n = DecimalBits([0, 0, 0, 0x8003_0000]);
    assert_eq!(DecimalBits::decode(&n.encode()?)?, n);
    let data = BytesProcessing::to_bytes(&[&Some(-1_i32), &"hi"])?.unwrap();
    // Boxing Some(-1) contributes four bytes without a nullable marker.
    assert_eq!(i32::from_db_bytes(&data)?, -1);
    assert_eq!(&data[4..], b"hi");
    assert_eq!(Option::<i32>::from_db_bytes(&data)?, None);
    Ok(())
}
```

A nullable input array and a nullable field are independent. In 0.39.0
pass `Option<&[u8]>` to `from_optional_db_bytes` or
`from_optional_db_le`. The output is `Result<T>` or `Result<Option<T>>`
depending on the field. For a raw UTF-16 unit use
`BytesProcessing::first_utf16_unit_from_array`. A valid pair returns the
high surrogate. The legacy DateTime reader uses the first eight bytes of
longer inputs. For malformed Decimal fields use `DecimalBits` to preserve
the decoded sign and scale. Preserve the byte array itself if you need to
keep ignored service bits. Different byte sequences may decode identically.

```rust
use dbreeze::{Result, utils::{BytesProcessing, FieldError, FromDbBytes, LittleEndian}};

fn main() -> Result<()> {
    assert_eq!(Option::<u16>::from_optional_db_le(None)?, None);
    assert_eq!(Option::<u16>::from_optional_db_le(Some(&[1, 2, 0]))?, Some(2));
    assert_eq!(u16::from_optional_db_bytes(Some(&[0, 2, 3]))?, 2);
    let absent = u8::from_optional_db_bytes(None).unwrap_err();
    let empty = u8::from_optional_db_bytes(Some(&[])).unwrap_err();
    assert_eq!(FieldError::from_io(&absent), Some(FieldError::NullReference));
    assert_eq!(FieldError::from_io(&empty), Some(FieldError::IndexOutOfRange));
    let bytes = [0x3D, 0xD8, 0x1D, 0xDC];
    assert_eq!(BytesProcessing::first_utf16_unit_from_array(Some(&bytes))?, 0xD83D);
    Ok(())
}
```

### Decimal keys from older databases

As of 0.41.0 decimal keys use the exact coefficient thresholds measured
on the pinned Windows .NET 8 build. Previous Rust builds may have stored
different bytes near powers of ten. Both engines can iterate those rows
and select by the original bytes. A typed point lookup can miss them.
A new typed insert may create a second row. Scan decimal-only tables
on an offline copy before updating keys. Treat a noncanonical key
as a candidate for review. It does not identify a particular writer.

```rust
use dbreeze::{DBreezeEngine, Decode, Result, data_types::DecimalBits, utils::BytesProcessing};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let raw = BytesProcessing::from_hex("F1033B2E3C9FD07C9B18D9E1000014")?.unwrap();
    tx.insert("prices", &raw, 71_i32)?;
    tx.commit()?;
    let mut mismatches = 0;
    for row in tx.select_forward::<Vec<u8>, i32>("prices")? {
        let row = row?;
        if !DecimalBits::is_canonical_key(&row.key)? {
            mismatches += 1;
            let number = DecimalBits::decode(&row.key)?;
            assert_eq!(tx.select::<_, i32>("prices", &row.key)?.value()?, Some(71));
            assert!(!tx.select::<_, i32>("prices", number)?.exists());
        }
    }
    assert_eq!(mismatches, 1);
    Ok(())
}
```

The .NET format orders some decimal keys of different scales in reverse
numeric order. An inclusive range from 999999999999993.9 to 999999999999994
is empty in the reference implementation even if both endpoints exist.
For a new schema with fixed units use an integer key if those numeric
ranges matter.

### Numeric conversions

Use finite numbers for sorted float keys. For NaN or infinity the reference
single-precision encoder fails with ArgumentOutOfRangeException, while
the double-precision encoder fails with ArgumentException. Inspect
`FieldError::from_io` if you need that distinction. For repeated lookups,
`Key::key_bytes` borrows a 16-byte scratch buffer for floats, Decimal,
DecimalBits, DateTime, char and integers. The borrowed bytes are valid
until the buffer is reused. Call `encode()` to keep an owned byte array.

Use the standard `Encode` and `Decode` traits for normal keys and values.
For explicitly little-endian DBreeze integer fields use `LittleEndian`.
Signed integers flip their sign bit before writing. A nullable integer adds
a leading tag byte. The little-endian fields use fixed widths.

```rust
use dbreeze::{Result, utils::{BytesProcessing as Bytes, LittleEndian, StringProcessing}};

fn main() -> Result<()> {
    let b = Some(-2_i16).to_db_le();
    assert_eq!(b, [1, 254, 127]);
    assert_eq!(Option::<i16>::from_db_le(&b)?, Some(-2));
    let col = Bytes::fixed_size_column(Some("ab周"), 4, false)?;
    assert_eq!(col, [0, 2, 97, 98, 0, 0]);
    assert_eq!(Bytes::read_fixed_size_column(&col, false)?.as_deref(), Some("ab"));
    assert_eq!(Bytes::to_hex(&Bytes::crc16(b"123456789")), "BB3D");
    let text = StringProcessing::replace_multiple("x.y", &[("x", "y"), ("y", "x")])?;
    assert_eq!(text, "y.x");
    Ok(())
}
```

Column width excludes the two-byte length. The reference rejects widths
below four even for ASCII. UTF-8 truncation preserves complete characters.
Use `Bytes::doubles_to_bytes` for contiguous little-endian IEEE 754 arrays.
Each sortable DBreeze double uses nine bytes, so use `Encode` for those.
Use `StringProcessing::reverse_utf16` to preserve the raw .NET code units
when reversing text with surrogate pairs. The string-returning variant
reports invalid reversed UTF-16 as an error. Decrement preserves the
key width. `BytesProcessing::decrement(&[0, 2])` returns `Some(vec![0, 1])`.

Use `ByteListComparer.compare` to sort borrowed bytes. To reproduce the
exact .NET integer result use `compare_arrays` for two byte arrays or
`compare_lists` if either source is a list. A missing input produces
`FieldError::NullReference`. `BytesProcessing::equals`
distinguishes a missing array from an empty one. The ordering operation
treats both as empty.

```rust
use dbreeze::{Result, utils::{ByteListComparer, BytesProcessing as Bytes}};
fn main() -> Result<()> {
    let a: &[u8] = &[1, 2];
    let b: &[u8] = &[1, 2, 3, 4, 5, 6];
    assert_eq!(ByteListComparer.compare_arrays(Some(a), Some(b))?, -4);
    assert_eq!(ByteListComparer.compare_lists(Some(a), Some(b))?, -1);
    assert_eq!(Bytes::equality_broken_index(Some(a), Some(b)), -2);
    assert_eq!(Bytes::equality_broken_index(Some(b), Some(a)), 2);
    assert_eq!(Bytes::index_of_in_array(None, Some(b)), None);
    assert_eq!(Bytes::index_of(a, &[]), None);
    // A nonempty string can encode to an empty pattern.
    assert_eq!(Bytes::index_of_string(a, "ф", |_| vec![]), None);
    // A raw UTF-16 input can include an unpaired surrogate.
    let ascii = |s: &[u16]| Ok(s.iter().map(|&u| if u < 128 { u as u8 } else { b'?' }).collect());
    assert_eq!(Bytes::index_of_string_from_array(
        Some(b"a?"), Some(&[0xD800]), Some(ascii))?, Some(1));
    Ok(())
}
```

For `pointer_empty_from_array`, pass the exact pointer slice when possible.
A null or short array counts as empty. Widths 1 through 8 ignore any
trailing bytes. Other widths require equal lengths for a zero match.
A dynamic pointer must have 16 bytes, of which the first eight store
its address. The empty-pointer helper only checks shape and zero address.
Block operations also validate the offset, capacity and length.

Use the signed offset variants when a .NET call can receive a negative
offset or a missing array. `copy_inside_array` takes an optional source
range as `(start, count)`. `copy_inside_self` also accepts overlapping
ranges. Invalid ranges leave the destination unchanged. The growing
variant creates an independent buffer with a zero-filled gap if needed.

```rust
use dbreeze::{Result, utils::{BytesProcessing as Bytes, FieldError}};

fn main() -> Result<()> {
    let mut dst = *b"abcdef";
    Bytes::copy_inside_self(&mut dst, 1, Some((0, 5)))?;
    assert_eq!(&dst, b"aabcde");
    Bytes::copy_inside_array(Some(&mut dst), 0, Some(b"123"), Some((1, 2)))?;
    assert_eq!(&dst, b"23bcde");
    let err = Bytes::copy_inside_self(&mut dst, 2, Some((0, 6))).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
    assert_eq!(Bytes::substring_from_array(Some(&dst), 2, Some(99))?, Some(&dst[2..]));
    let parts: &[Option<&[u8]>] = &[Some(b"ab"), None, Some(b"cd")];
    assert_eq!(Bytes::concat_many(Some(b"*"), Some(parts))?, b"*abcd");
    assert_eq!(Bytes::concat_list(None, Some(parts))?, b"abcd");
    Ok(())
}
```

`concat_many` mirrors the params overload. `concat_list` mirrors both IList
overloads. Both check the combined length against Array.MaxLength.
`doubles_to_bytes_from_array` and `doubles_to_bytes_net8` also check that the
whole output fits. Use the count helper to validate large inputs without
allocating an array.

```rust
use dbreeze::{Result, utils::{BytesProcessing as Bytes, FieldError}};
fn main() -> Result<()> {
    let count = Bytes::double_array_byte_count_net8;
    assert_eq!(count(268_435_448)?, 2_147_483_584);
    for n in [268_435_449, 1 << 29, (1 << 29) + 3] {
        assert_eq!(FieldError::from_io(&count(n).unwrap_err()),
                   Some(FieldError::ArgumentOutOfRange));
    }
    let sample = [1.25, -0.0, f64::from_bits(0x7ff8_0000_0000_0035)];
    let bytes = Bytes::doubles_to_bytes_from_array(Some(&sample))?;
    assert_eq!(Bytes::doubles_to_bytes_net8(Some(&sample))?, bytes);
    Ok(())
}
```

### Raw .NET strings

Rust strings contain valid Unicode scalars. A .NET string can also hold
unpaired surrogate code units. Use the UTF-16 overloads with `&[u16]`
for lossless input. Encoding applies .NET replacement rules. Reversing
and literal replacement operate on the original code units.

```rust
use dbreeze::{Result, utils::{BytesProcessing as Bytes, StringProcessing as Text,
                             Utf16Replacement}};
fn main() -> Result<()> {
    let source = [0xD800, 97, 0xD83D, 0xDE80];
    assert_eq!(Text::utf8_bytes_utf16(Some(&source))?, "�a🚀".as_bytes());
    assert_eq!(Text::reverse_units(Some(&source))?, [0xDE80, 0xD83D, 97, 0xD800]);
    let rules: &[Utf16Replacement<'_>] = &[
        (&[97], None),
        (&[0xD83D, 0xDE80], Some(&[98])),
    ];
    assert_eq!(Text::replace_multiple_utf16(Some(&source), Some(rules)),
               Some(vec![0xD800, 98]));
    let col = Bytes::fixed_size_column_utf16(Some(&source), 4, false)?;
    assert_eq!(Bytes::read_fixed_size_column(&col, false)?.as_deref(), Some("�a"));
    Ok(())
}
```

For the nullable byte input `data: Option<&[u8]>`, use
`data.map(Text::utf8_string)` for StringProcessing.UTF8_GetString or
`Text::utf8_string(data.unwrap_or_default())` for BytesProcessing.ToUTF8String.
The same null rules apply to ASCII and Unicode. Use `hex_separated_utf16`
and `decimal_separated_utf16` for raw separators. For hex input,
`from_hex_utf16` returns `None` on an empty string and a format error on a
non-hexadecimal character or an odd number of digits.

## Background notifications

Read the current callback with `background_tasks_external_notifier()`.
The native setter runs it on the indexing worker. Use
`set_background_tasks_external_notifier_net8` for independent dispatch.
Each event captures the current callback. A callback can outlive indexing.
Use a channel and a timeout to observe it. Avoid capturing a strong reference
to the engine in its own callback.

```rust
use dbreeze::{DBreezeEngine, Result};
use std::sync::{Arc, mpsc};
use std::time::Duration;
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let (send, receive) = mpsc::channel();
    db.set_background_tasks_external_notifier_net8(Some(Arc::new(move |name, error| {
        let _ = send.send((name.to_owned(), error.is_some()));
    })))?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_deferred("docs", &[1], "", "apple")?;
        tx.commit()?;
    }
    db.wait_for_text_indexing()?;
    let mut names = Vec::new();
    for _ in 0..2 {
        let (name, failed) = receive.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!failed);
        names.push(name);
    }
    names.sort();
    assert_eq!(names, ["TextDefferedIndexingHasFinished", "TextDefferedIndexingHasStarted"]);
    db.set_background_tasks_external_notifier_net8(None)?;
    Ok(())
}
```

## Resources

To port assignments to the public Resources field, move an engine into
`Net8Engine`. Its `resources()` returns an optional handle. It borrows
the replacement's engine. **Closing the receiving engine closes the
currently assigned store**, even on another engine. Restore the original
field before drop to keep the other store open.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let other = DBreezeEngine::memory()?;
    let mut owner = DBreezeEngine::memory()?.into_net8_engine()?;
    owner.set_resources(None);
    assert!(owner.resources().is_none());
    owner.set_resources(Some(other.resources_net8()?));
    owner.resources().unwrap().insert("marker", 42_i32)?;
    owner.restore_resources();
    owner.dispose()?;
    assert_eq!(other.resources().select::<i32>("marker")?, Some(42));
    Ok(())
}
```

Use the engine's synchronized resource store for small independent values.
Writes commit immediately, even when a transaction on a user table rolls back.
The defaults keep a disk copy, allow caching and skip identical writes.
Set `fast_updates` to append replacement records. Memory-only writes can
override existing values until the engine closes. Reads always check memory
first, even with `hold_in_memory` disabled. This flag controls cache fills.

```rust
use dbreeze::{DBreezeEngine, ResourceSettings, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let store = db.resources();
    let options = ResourceSettings::default();
    store.insert_many([("cfg/a", 1), ("cfg/b", 2)], options)?;
    let local = ResourceSettings { hold_on_disk: false, ..options };
    store.insert_many([("cfg/a", 3), ("cfg/tmp", 4)], local)?;
    let rows = store.select_starts_with::<i32>("cfg/", options)?;
    assert_eq!(rows, [("cfg/a".into(), Some(3)), ("cfg/b".into(), Some(2))]);
    let by_name = store.select_many::<i32>(["cfg/tmp", "absent"], options)?;
    assert_eq!(by_name["cfg/tmp"], Some(4));
    assert_eq!(by_name["absent"], None);
    store.remove_many(["cfg/a", "cfg/tmp"])?;
    Ok(())
}
```

For nullable names and dictionaries use the `_net8` insert methods. A null
name skips conversion. A null dictionary is an empty batch. Each persisted
name may occupy up to 65,534 UTF-8 bytes.

```rust
use dbreeze::{DBreezeEngine, ResourceSettings, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let store = db.resources_net8()?;
    let s = ResourceSettings::default();
    store.insert_net8(None, 1, s)?;
    store.insert_many_net8(Some([("x", 7), ("y", 8)]), s)?;
    store.insert_bytes_many_net8(Some([("empty", Some(&[][..]))]), s)?;
    let rows = store.select_many_net8::<i32>(["y", "x", "y"], s)?;
    assert_eq!(rows, [("y".into(), 8), ("x".into(), 7)]);
    assert_eq!(store.select_net8::<Vec<u8>>("empty", s)?, Some(vec![]));
    Ok(())
}
```

Prefix scans return an owned snapshot of persisted names with any memory
overrides applied. Set `sorting_ascending` to false for reverse UTF-8 byte
order. Empty prefixes return no rows. Point reads map both absent and null
values to `None`. A prefix scan includes a stored null and omits a missing
name. Empty bytes decode as `Some(Vec::new())` when reading `Vec<u8>`.

Call `resources_net8()` before first use to retain the names of evicted hits
and misses across handles. Value payloads remain bounded. Name tracking can
grow with the number of distinct lookups, including absent names. The default
`resources()` alone bounds both and eviction can change batch order.

For CLR defaults, use `select_net8` or `select_many_net8`. The latter returns
unique nonempty names, cached names in request order and uncached names
in UTF-16 ordinal order. Duplicate names trigger conversion each time and
the last result replaces the first in place. The lazy
`select_starts_with_net8` starts reading on the first step. Set the direction
through `settings_mut()` before that step. Changes to `hold_in_memory` can
affect caching on subsequent steps. If a commit changes the tree, the
cursor resumes strictly past its last key in the original direction.
It can see new keys ahead and skips keys removed ahead. It honors the
current in-memory override for each persisted key. Use
`select_starts_with` for a consistent snapshot.

Point, batch and prefix reads report conversion errors as
`DBreezeException` with code `Resources` and preserve the original cause,
including on cache hits. A user converter's existing `DBreezeException`
passes through unchanged.

```rust
use dbreeze::{DBreezeEngine, ResourceSettings, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let store = db.resources_net8()?;
    let s = ResourceSettings::default();
    store.insert_bytes_many([("raw/a", None), ("raw/b", Some(&[][..]))], s)?;
    assert_eq!(store.select_net8::<i32>("missing", s)?, 0);
    assert_eq!(store.select_net8::<Option<i32>>("missing", s)?, None);
    let mut rows = store.select_starts_with_net8::<Vec<u8>>("raw/", s);
    rows.settings_mut().sorting_ascending = true;
    assert_eq!(rows.next().transpose()?, Some(("raw/a".into(), None)));
    rows.settings_mut().sorting_ascending = false;
    store.remove("raw/a")?;
    store.insert("raw/ab", vec![7_u8])?;
    assert_eq!(rows.next().transpose()?, Some(("raw/ab".into(), Some(vec![7]))));
    assert_eq!(rows.next().transpose()?, Some(("raw/b".into(), Some(vec![]))));
    let names = store.select_many_net8::<i32>(["b", "a", "b"], s)?;
    assert_eq!(names, [("a".into(), 0), ("b".into(), 0)]);
    Ok(())
}
```

Dropping a borrowed handle leaves other handles usable. Calling
`store.dispose()?` closes the shared store for the lifetime of the engine.
User tables remain available.

## RemoteInstance v1

On remote storage, `scheme().delete_table(name)` removes the name and preserves
the server files. Replacing a destination with `rename_table` also retains its
previous server files. Restoring an incremental backup retires the old numbers.
Explicit file recreation is destructive. If a schema change reports a lost
Close reply, reopen the table and inspect its state before retrying.

`RemoteTablesHandler::new_net8(Some(root))` resolves the base directory
immediately and creates it at the first table open. An absent or empty path
selects the working directory. Use a private, explicit directory in production.
The handler accepts a complete v1 request via `parse_protocol` or an optional
packet via `parse_protocol_net8`. A single FF byte reports a rejected call.
`dispose()` closes every remaining table and disables all connections through
the same handler. Drop a single connection to release only its own opens.

```rust
use dbreeze::remote::RemoteTablesHandler;
fn main() -> dbreeze::Result<()> {
    let handler = RemoteTablesHandler::new_net8(None)?;
    assert_eq!(handler.parse_protocol_net8(None), [255]);
    handler.dispose();
    assert_eq!(handler.parse_protocol(&[1, 1, 1, 0, 0, 0, b'x']), [255]);
    Ok(())
}
```

```rust
use dbreeze::{Configuration, DBreezeRemoteEngine, Result};
use dbreeze::remote::{Remote, RemoteTablesHandler};
use std::sync::Arc;

fn store(root: &std::path::Path) -> Result<()> {
    let server = Arc::new(RemoteTablesHandler::new(root)?);
    let db = DBreezeRemoteEngine::new(Configuration {
        folder: Some("tenant/db".into()),
        remote: Some(Remote(server)),
        ..Default::default()
    });
    let mut tx = db.get_transaction()?;
    tx.insert("users", 42_i32, "Ada")?;
    tx.commit()?;
    drop(tx);
    assert!(db.scheme()?.if_user_table_exists("users")?);
    Ok(())
}
```

The example uses a local call to the protocol handler. To reach a peer,
implement `remote::Communicator::send` on your transport and pass an Arc
of it to Remote. The server calls `parse_protocol` once per complete
request and returns the complete response, including a single 0xFF byte
for rejected messages. Supply authentication and transport protection
in your application. Only use trusted peers and a private directory with
no external changes to files or parent directories during operation.
Use one database engine per database. A shared file ID does not coordinate
separate engines or their caches.

`DBreezeRemoteEngine::new` defers opening until the first call to engine,
get_transaction, get_transaction_with_lock or scheme. The result is shared
across threads, including the original initialization error. Inspect a
DBreeze exception using `DBreezeException::from_io`. Calling `status()`
leaves the connection unopened. A failure during opening sets the reason
to `InitDb`. Create another instance to retry. Leaving folder unset with a remote transport selects the server
root. The eager `DBreezeEngine::with_config` expects an explicit relative
folder for remote storage.

For low-level use, `remote::RemoteInstanceCommander` opens one table at
a time. Select Data, Rollback or RollbackHelper with `remote::FileKind`.
The commander sends the UTF-8 table path exactly as supplied, including
backslashes. Paths built by the engine use forward slashes.
Pass a slice for the byte offset and count. Read returns the actual number
of bytes. Each stream has its own cursor and locally tracked length.
Flush the helper during write. Closing on drop is best effort. Call
close_remote_table explicitly to handle errors. Keep low-level commands
separate from files in use by an engine.

### CLR position and argument semantics

Use `Net8RemoteInstanceCommander` to port a caller of the low-level .NET
interface. It accepts signed positions and separate array offsets and counts.
`None` supplies a null array. `open_remote_table_utf16` compares the original
UTF-16 units on a second open even when the UTF-8 bytes contain replacements.
Use `CommanderError::from_io` to identify local validation errors.
Transport errors propagate unchanged.

```rust
use dbreeze::{Result, remote::{CommanderError, FileKind::Data, Net8RemoteInstanceCommander, Remote}};

fn write_part(remote: Remote) -> Result<()> {
    let mut c = Net8RemoteInstanceCommander::new(remote);
    c.open_remote_table(Some("scratch/raw"))?;
    let result = (|| -> Result<()> {
        c.set_position(Data, 3);
        let err = c.write(Data, None, 1, 2, true).unwrap_err();
        assert_eq!(CommanderError::from_io(&err),
                   Some(CommanderError::ArgumentNull("array")));
        c.write(Data, Some(&[9, 5, 6]), 1, 2, true)?;
        assert_eq!(c.position(Data), 5);
        Ok(())
    })();
    let closed = c.close_remote_table();
    result.and(closed)
}
```

This client sends no request on drop. Open validates all three file lengths
before publishing the table. Negative lengths and a read that would advance
past i64::MAX raise `CommanderError::InvalidData`. The client checks the
actual payload before copying it. An empty read at i64::MAX is valid.

### Transport errors and active connections

Give each transport connection one server endpoint. Keep the handler
alive across connections. Pass complete v1 frames to the endpoint and
drop it on disconnect so outstanding opens can be released. Direct calls
on the handler share a global owner count.

```rust
use dbreeze::{Result, remote::{FileKind, Remote, RemoteInstanceCommander, RemoteTablesHandler}};
use std::{path::Path, sync::Arc};

fn use_table(root: &Path) -> Result<()> {
    let handler = Arc::new(RemoteTablesHandler::new(root)?);
    let mut a = RemoteInstanceCommander::new(Remote(Arc::new(handler.connection())));
    let mut b = RemoteInstanceCommander::new(Remote(Arc::new(handler.connection())));
    a.open_remote_table("objects")?;
    b.open_remote_table("objects")?;
    a.close_remote_table()?;
    b.write(FileKind::Data, b"abc", true)?;
    b.close_remote_table()
}
```

After an unconfirmed open, close or delete, both commanders reject further
table operations. Repeated close succeeds locally without sending another
packet. Disconnect that transport and create a fresh commander. A bare v1
handler can retain an opening after a lost response. A successful delete still
invalidates all owners of that table. If commit fails during a remote
write, release the engine, restore the transport and reopen the database.
Check the recorded operation before deciding whether to repeat it.
A missing or truncated participant file prevents Rust from completing
recovery of a journal decision. Keep the entire file set intact for
recovery. A 1.144 server can check and open existing participants with
commands 13 and 14. A legacy server using OpenOrCreate can create an
empty table on an incomplete copy.

Recovery follows the durable decision. Losing the request for the final
zero marker leaves the earlier state. Losing its successful response
preserves the new state. For multiple tables the journal decides the group,
even when a later participant or journal cleanup fails.

## Hashes, random data and Bloom filters

```rust
use dbreeze::utils::{BloomFilter, FastRandom, MurmurHash};
fn main() -> dbreeze::Result<()> {
    let mut random = FastRandom::new(42);
    let mut data = [0; 31];
    random.next_bytes(&mut data);
    let digest = MurmurHash::mixed_128_stream(&data[..])?;
    assert_eq!(digest, MurmurHash::mixed_128(&data));
    let mut filter = BloomFilter::<i32>::with_secondary(128, |v| {
        MurmurHash::murmur_hash3(&v.to_be_bytes(), 42) as i32
    })?;
    filter.add(&12)?;
    assert!(filter.contains(&12)?);
    assert!(filter.truthiness() > 0.0);
    Ok(())
}
```

Use an explicit FastRandom seed for reproducibility. The default uses the
low 32 bits of the system millisecond counter on Windows and Linux x64 and
ARM64. Creating several generators in one tick can repeat the sequence.
HNSW starts FastRandom with seed 42 and uses `next_double()` to choose
node levels. The .NET Next overloads correspond to `next_exclusive`,
`next_below` and `next_range`. Wide ranges use a 32-bit sample.
`reinitialise` resets buffered boolean bits. A single-precision draw
stays below 1.0. Use `next_below(len)` to choose an index for a nonempty
array whose length fits in an i32. Use a cryptographic generator for secrets.

```rust
use dbreeze::utils::{BloomFilter, FastRandom, FieldError, MurmurHash};
fn main() -> dbreeze::Result<()> {
    let mut random = FastRandom::new(212627165);
    let error = random.next_bytes_net8(None).unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::NullReference));
    assert_eq!(random.next_float().to_bits(), 0x3f7f_ffff);
    assert!(MurmurHash::mixed_64_net8(None).is_err());
    assert_eq!(MurmurHash::mixed_64_net8(Some(&[]))?, MurmurHash::mixed_64(&[]));
    assert!(BloomFilter::<String>::with_integer_rate(16, 1).is_err());
    let mut filter = BloomFilter::<String>::with_error_rate(16, 0.1)?;
    let name = String::from("cache");
    filter.add(&name)?;
    assert!(filter.contains(&name)?);
    Ok(())
}
```

The CLR outer BloomFilter class maps to `utils::bloom::Net8BloomFilter`.
It has no shared bit array. For the nested generic class use
`utils::BloomFilter<T>` directly. Each filter holds its own bits.

```rust
use dbreeze::utils::bloom::Net8BloomFilter;
fn main() -> dbreeze::Result<()> {
    let outer = Net8BloomFilter::new();
    let mut a = outer.filter::<String>(64)?;
    let b = outer.filter::<String>(64)?;
    let word = "word".to_owned();
    a.add(&word)?;
    assert!(a.contains(&word)?);
    assert!(!b.contains(&word)?);
    Ok(())
}
```

The CLR constructor taking two integers rejects every integer error
rate. Use a finite fractional rate strictly between zero and one.
Explicit bit counts and rounds must be positive. Automatic sizing uses
at least one round and a default error rate of 0.5 for capacity one.

The 128-bit hash concatenates four big-endian MurmurHash3 x86_32 results
with seeds 42, 37, 26 and 7. The 64-bit hash uses the first two. The Rust
stream version works before opening the database. Use `mixed_128_stream`
for a 16 KiB read buffer and automatic retries of interrupted reads. The
`mixed_128_stream_net8` variant issues 16 KiB requests and propagates errors.

The `mixed_128_stream_with_converter` overload writes all four hash
lanes directly. It produces the same 16 bytes before and after opening
an engine. A custom fallback stays unused.

```rust
use dbreeze::{Result, data_types::Net8DataTypesConvertor, utils::MurmurHash};

fn main() -> Result<()> {
    let mut registry = Net8DataTypesConvertor::default();
    let data = b"stream";
    let mut input = data.as_slice();
    let early = MurmurHash::mixed_128_stream_with_converter(
        Some(&mut input), &registry, Some(&mut |n| Ok(Some(vec![n as u8]))),
    )?;
    assert_eq!(early, MurmurHash::mixed_128(data));
    assert!(input.is_empty());
    registry.initialize()?;
    let digest = MurmurHash::mixed_128_stream_with_converter(
        Some(&mut data.as_slice()), &registry, None,
    )?;
    assert_eq!(digest, MurmurHash::mixed_128(data));
    Ok(())
}
```

A positive Bloom lookup can be a false positive. Integer keys use a
built-in secondary hash. Rust and .NET use different randomized primary
hashes for strings.
Use with_hashes or with_parameters with identical primary callbacks and
the public bloom_string_hash secondary for comparable bit positions.
For fallible callbacks use `new_net8`, `with_rate_net8` or
`with_parameters_net8`. The primary callback represents GetHashCode.
A custom key needs a secondary callback. The first failing callback
stops the operation before any bits change. Null keys fail before
either callback.

```rust
use dbreeze::{Result, utils::{BloomFilter, FieldError}};

fn main() -> Result<()> {
    struct Id(i32);
    let mut filter = BloomFilter::with_rate_net8(
        32, 0.05, Box::new(|id: &Id| Ok(id.0)),
        Some(Box::new(|id| id.0.checked_mul(37).ok_or_else(|| FieldError::Overflow.into()))),
    )?;
    filter.add_net8(Some(&Id(42)))?;
    let used = filter.truthiness();
    assert!(filter.add_net8(Some(&Id(i32::MAX))).is_err());
    assert_eq!(filter.truthiness(), used);
    assert!(filter.contains_net8(Some(&Id(42)))?);
    Ok(())
}
```

## Engine, transactions and rows

```rust
use dbreeze::{DBreezeEngine, Scan};
fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.synchronize_tables(&["users", "events"])?;
    let link = tx.insert("users", 42_i32, "Ada")?.pointer;
    tx.insert("events", 900_i64, 42_i32)?;
    tx.commit()?;
    assert_eq!(tx.select_direct::<i32, String>("users", link)?.value()?.as_deref(), Some("Ada"));
    let q = Scan::default().start(10_i32, true)?.stop(50_i32, false)?;
    for item in tx.scan::<i32, String>("users", q)? {
        let row = item?;
        println!("{} {:?}", row.key, row.value()?);
    }
    Ok(())
}
```

- Use nonempty table names. The characters `*`, `#`, `$`, `@`, `\`, `^`,
  `~` and `´` are reserved. A slash is valid in a name such as `orders/2026`.
  Keep the exact spelling when listing, reopening and reserving tables.
- Open disk storage with `DBreezeEngine::open(path)?`. Configure disk and memory
  placement through `Configuration { folder, alternative_locations, ..Default::default() }` and
  `DBreezeEngine::with_config`. Each location is a pattern and optional directory.
  The first match wins. None selects memory. For a database registered
  by the DBreeze.Net8 deployment helper, supply the original home and
  ordered rules. Rust checks the existing `@@@@DiskPlacement` record
  before opening the journal and keeps the approved paths for the life
  of the engine. A registered local database cannot open through
  RemoteInstance. Ordinary open accepts an unregistered database and
  does not check externally pinned Windows file IDs.
- On first access to a named local disk table, ordinary open can create
  missing files. An absent or zero-byte data file gets a 64-byte empty
  root before rollback processing, even if the log or marker exists.
  The table number stays the same. A successful open can therefore hide
  external file loss. A rollback log may contain only part of the table.
  Preserve the full database before opening a suspect copy.
- For a deployment that requires registration, call
  `DBreezeEngine::open_registered(config)` with the approved absolute
  home, absolute local destinations and ordered masks. It requires the
  schema and journal file sets at startup. Existing user tables require
  the data file, `.rol` and `.rhp` on first access. A completely absent
  queue or resources set is allowed for first use. A partial set blocks
  startup. On Windows, an existing file opened in this mode must have one
  hard link. A different complete set at the same path can still pass.
  Never retry a failed registered open with an ordinary constructor.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result};
use std::path::PathBuf;

fn open_orders(home: PathBuf, archive: PathBuf) -> Result<DBreezeEngine> {
    DBreezeEngine::open_registered(Configuration {
        folder: Some(home),
        alternative_locations: vec![("cold".into(), Some(archive)), ("cache".into(), None)],
        ..Default::default()
    })
}
```

- On a registered Windows database, `open_pinned` also checks an independent
  reference from DBreeze.Net8 1.144 or Rust. Capture it only on a known-good,
  idle database after independently checking every placement. Store it
  separately from the database. Version 1 covers schema and disk table data,
  2 includes their rollback files, 3 adds the journal, and 4 also covers the
  deferred queue and resources. File IDs do not verify contents. Reassess
  approval after copying, restoring, creating, renaming, deleting or
  recreating a table. Never automatically recapture after a failed open.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result};

fn capture_verified_database(config: Configuration) -> Result<Vec<u8>> {
    DBreezeEngine::open_registered(config)?.capture_windows_file_set(4)
}

fn open_approved(config: Configuration, approved: &[u8]) -> Result<DBreezeEngine> {
    DBreezeEngine::open_pinned(config, approved)
}
```

- Use `VerifiedDiskPlacement` with independently approved absolute paths and
  ordered rules. Its open methods check the supplied configuration before I/O.
  `create_registered()` provisions a new directory. Never use it to recover
  from an open error. For maintenance, shut down all clients cleanly, verify
  a separate backup and keep both locations offline. `register` records an
  independently verified legacy location. `unregister` removes its binding.
  Neither operation authenticates the files.

```rust
use dbreeze::{Result, VerifiedDiskPlacement, backup::Backup};
use std::path::PathBuf;

fn placement(home: PathBuf, archive_tables: PathBuf) -> Result<VerifiedDiskPlacement> {
    VerifiedDiskPlacement::new(home, vec![
        ("archive*".into(), Some(archive_tables)),
        ("cache*".into(), None),
    ])
}

fn confirm_independent_copy(
    source: &VerifiedDiskPlacement,
    destination: &VerifiedDiskPlacement,
    backup: Option<&Backup>,
) -> Result<()> {
    destination.register_copy_of(source, backup)
}
```

- Copy the physical files separately. When the original will be unavailable,
  call `source.capture_closed_file_set()?` **before** moving anything. Store
  the 33 bytes and the original placement independently. Keep the source
  closed. After moving all files, use
  `destination.register_moved_file_set(&source, &snapshot, backup)?`.
  This reference covers bytes, including rollback files. It differs from
  an OpenPinned reference. `replace_registration` requires an existing
  registration and independent verification of the contents. It checks
  completeness and storage modes without comparing file contents.
- Disk and remote files share a per-engine read cache. By default it holds
  8192 pages of up to 4096 bytes and 8192 decoded trie nodes. Pass
  `CacheOptions` to `DBreezeEngine::with_cache` to override these limits.
  Zero disables that part of the cache. Each limit accepts up to 2^24.
  `cache_usage()` samples resident entries, including any older entries
  awaiting eviction. Counts can change during the sample. Page and edge byte
  counts exclude allocator overhead, drafts, pinned rows outside the cache
  and old pages retained for active readers. Budget separately for these.
- On Windows x64 an exclusively opened local file can also use a read-only
  mapping. Its virtual address limits are 64 GiB per file and 256 GiB per
  engine. Windows may keep mapped pages resident outside the engine page
  cache. Check both the working set and private commit when sizing a service.
  Reads fall back to ordinary file I/O when a mapping is unavailable. A scan
  over adjacent records may keep a read window of up to 64 KiB per cursor.
- Point queries can reuse the previous lookup path within one immutable
  table version. With node caching enabled, each active reader can retain
  references to up to 16 shared parent nodes (up to 32 KiB of edges) and
  one 4 KiB page for a recent value. These references can outlive eviction
  from the shared cache. Lazy values still check for a newer committed
  version on first access unless the lookup requested a snapshot.
- Ordinary committed point rows do not retain their table version. A
  snapshot, cursor, nested view or draft row can retain its original version
  even after `value()` succeeds.
  On local disk, readers of the same version share saved 4 KiB pages.
  The engine keeps up to 1 MiB of these pages per version and 4 MiB across
  local tables. When either limit would be exceeded, it moves that version's
  saved pages into a private temporary file beside the table. The file lasts
  until the last reader of that version releases it. Rewriting the same page
  does not add another copy for that version. Each distinct version can need
  space for every page overwritten since it was captured. Allow free disk
  space for these files. The limits exclude indexes, ordinary caches, writer
  buffers, memory tables and remote storage. See the [measurements and
  failure tests](okf/snapshot-retention-1.148.md).
- Keep transactions short. For work outside the transaction, extract an owned
  result such as `let data = tx.select::<_, Vec<u8>>("t", key)?.value()?;`.
  Drop the row, any iterators or nested views and the transaction before
  long computations, network calls or asynchronous waits. Use
  `select_snapshot` when later access must see the original version.
- Use `select` for ordinary point reads. A missed lookup retains no table.
  See the [measurements and .NET comparison](okf/point-select-1.148.md).
- Ordinary rows read a block or object using one committed table version
  for the whole operation. A loaded row keeps its original descriptor.
  When that address is overwritten in place, the block can change even
  though the descriptor bytes are cached. Use `select_snapshot` to retain
  the original block as well. If a dynamic block moved, select the row
  again to obtain its current descriptor.
- For a trusted .NET RemoteTablesHandler, supply a relative folder and
  `Configuration.remote = Some(remote::Remote(Arc::new(transport)))`.
  Implement remote::Communicator::send for a complete request and response.
  Supply transport security externally. Local and in-memory table overrides
  use the client's storage. Keep the same placement rules on recovery.
- Share the engine through Arc. Create one transaction per thread per engine.
  Do not hold it across async boundaries. Drop releases the transaction.
  Drop or rollback discards uncommitted transactional edits. Physical table
  recreation and file replacement take effect immediately. Scheme changes
  and engine resources have their own lifetime outside the transaction.
  Check `engine.is_operable()` after a commit error. A group that failed
  during preparation can roll back and leave this transaction usable.
  Reapply the changes before retrying. If rollback failed or the decision
  might already be durable, close the failed engine and reopen it. Verify
  the committed state before repeating an operation.
- Reserve the complete write set before a dependent read. Reservations remain
  until drop, including across commit and rollback. The first unreserved write implicitly reserves one table.
  Use `get_transaction_with_lock(LockMode::Exclusive, &["users"])` for session locks.
  The .NET numeric values are Exclusive 0 and Shared 1 as of 0.27.0.
  Session locks coordinate only callers that request intersecting session locks.
  They are independent of write reservations.
- `select::<K,V>` returns a row. Check `exists()` for presence. A stored null and
  a missing row both yield `None` from `value()?`. Passing `None::<i32>`
  to `insert` stores a null record. Passing `Some(42i32)` stores a present
  marker followed by four encoded bytes. Read it with `select::<_, Option<i32>>`.
  An empty byte array has a present payload of zero bytes. For a full value
  use `Encode::encode_value`. The lower-level `Encode::encode` instead produces
  a fixed-width field even for a missing number. A row caches bytes
  on the first `value_bytes()?` or `value()?` call. Inspect `is_value_loaded()`
  or set `tx.values_lazy_loading_is_on = false` for eager loading.
  `Scan::default().eager()` applies to a single scan.
- Drop rows, cursors and nested views before reopening the database.
  They can keep file handles and old versions of modified pages alive.
  A short value can borrow bytes from a pinned page. Long-lived rows can
  keep evicted pages in memory.
- `select_committed` and `Scan::committed()` bypass pending changes. No
  transaction-wide snapshot is promised. Iterate without concurrent mutation.
- Use `insert_or_skip`, `insert_part`, `change_key`, `remove_key`,
  `remove_returning`, and transactional `remove_all_keys` for updates.
  With `insert_or_skip(table, key, value, true)?`, `was_updated` means
  the key already existed. The existing value and pointer are retained.
  Physical record addresses may change. Store logical identifiers.
  Finish edits to both tables before calling `restore_table_from_the_other_file`.
  This consumes the source files immediately, even on rollback.

## Reservations and visibility

Share a single engine across threads. Start and finish each transaction on
its own thread. Writers on disjoint local tables may prepare their files at
the same time. The engine serializes journal decisions and publication.
A new read of a participant waits for publication or failure. A point
lookup can request a pinned version with `select_snapshot`. Remote storage and live backups keep serialized
preparation. Local rollback keeps the transaction's reservations.

### Choosing when to reserve tables

| Workload | Reservation |
|---|---|
| Independent writes to one table | The first direct write reserves it automatically. |
| Read a value, then update it or act on its absence | Call `synchronize_tables` before the first dependent read, even for one table. |
| Writes to several tables | Reserve the entire write set once, including queued writes, before any dependent read or write. |

Two writers can both read zero and then each store one. Automatic write
reservation serializes the stores too late to protect either read. The
default deadlock guard catches an unreserved second table and cannot
detect this lost update. Every competing increment must follow the same
reservation rule.

```rust
use dbreeze::{DBreezeEngine, Result};

fn increment(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["counters"])?;
    let count = tx.select::<_, u64>("counters", "orders")?.value()?.unwrap_or(0);
    let next = count.checked_add(1).ok_or_else(|| std::io::Error::other("counter overflow"))?;
    tx.insert("counters", "orders", next)?;
    tx.commit()
}

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    std::thread::scope(|scope| -> Result<()> {
        let other = scope.spawn(|| increment(&db));
        increment(&db)?;
        other.join().unwrap()
    })?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<_, u64>("counters", "orders")?.value()?, Some(2));
    Ok(())
}
```

### Multiple tables and repeated commits

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    std::thread::scope(|s| -> Result<()> {
        let engine = &db;
        let workers = ["north", "south"].map(|region| s.spawn(move || -> Result<()> {
            let events = format!("{region}/events");
            let totals = format!("{region}/totals");
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&[&events, &totals])?;
            tx.insert(&events, 1i32, "paid")?;
            tx.insert(&totals, 1i32, 25i64)?;
            tx.commit()?;
            tx.insert(&totals, 1i32, 0i64)?;
            tx.rollback();
            Ok(())
        }));
        for worker in workers {
            worker.join().unwrap()?;
        }
        Ok(())
    })?;
    let tx = db.get_transaction()?;
    for region in ["north", "south"] {
        let name = format!("{region}/totals");
        assert_eq!(tx.select::<i32, i64>(&name, 1)?.value()?, Some(25));
    }
    Ok(())
}
```

An explicit reservation covers all commit and rollback cycles until the
transaction ends. An invalid or empty reservation request consumes the
single call to `synchronize_tables`. Patterns use `*` for a nonempty
suffix including slashes, `$` for a nonempty suffix without slashes and
`#/` for a nonempty segment followed by a slash and a further pattern.
The first `*` or `$` ends the reservation mask. Use the functions in
`dbreeze::user_tables` to validate names, normalize masks and test intersections.
An earlier conflicting waiter has priority over later requests.
Session locks validate and copy normalized masks before waiting. Use
`get_transaction_with_lock_net8` for raw mode codes (0 exclusive, 1 shared).
Other codes, a null array, null entries and malformed masks fail in the
caller. An empty array is allowed. The UTC timestamp in `created_udt` is
sampled before waiting. Only `get_transaction_with_lock_replay_net8` on
isolated 1.143 fixtures permits unchecked masks.

`synchronize_tables_net8` corresponds to params string[]. A missing array
fails before consuming the single attempt. The IList overload
`synchronize_tables_list_net8` consumes it even when the list is null.

```rust
use dbreeze::{DBreezeEngine, LockMode, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let masks = [Some("tenant/*")];
    let mut tx = db.get_transaction_with_lock_net8(LockMode::Exclusive as i32, Some(&masks))?;
    assert!(tx.synchronize_tables_net8(None).is_err());
    tx.synchronize_tables_list_net8(Some(&masks))?;
    tx.insert("tenant/a", 1, 2)?;
    tx.insert("tenant/b", 1, 3)?;
    tx.commit()
}
```

For CLR callers, the five `user_tables` functions with a `_net8` suffix
accept nullable UTF-16 slices. With 1.144, `user_table_name_is_ok_net8`
and the Scheme adapters reject unpaired surrogates before accessing a
schema key. The I/O error carries `user_tables::TableNameEncodingError`.
Deletion wraps this cause in `SchemeDeleteTable`. Renaming a name to
itself returns early. Literal U+FFFD and valid pairs remain distinct.
Use the stored spelling with U+FFFD for names written with replacement
by older engines. Raw reservation masks still compare UTF-16 units.
Pass a slice of optional strings for a non-null list. Normalize each pattern first.
The reference compares raw inputs without validation. Two malformed
hash masks may yield an IndexOutOfRange error. An empty list skips the
name and a match stops the search before later null entries.

```rust
use dbreeze::{Result, user_tables::*};

fn main() -> Result<()> {
    let source = "store/#/b*ignored".encode_utf16().collect::<Vec<_>>();
    let mask = user_table_pattern_is_ok_net8(Some(&source))?;
    let name = "store/東京/b7".encode_utf16().collect::<Vec<_>>();
    user_table_name_is_ok_net8(Some(&name))?;
    let err = user_table_name_is_ok_net8(Some(&[120, 0xd801])).unwrap_err();
    assert!(err.get_ref().unwrap().is::<TableNameEncodingError>());
    user_table_name_is_ok_net8(Some(&[120, 0xfffd]))?;
    assert!(table_names_contains_net8(Some(&[Some(mask), None]), Some(&name))?);
    Ok(())
}
```

The default configuration terminates the transaction on an unreserved write
to a second table. Pending changes are discarded and write reservations
are released. Check `is_terminated()` after a write error. Explicit session
locks survive termination until the original handle is dropped. An ordinary
transaction may already start on that thread. A second request for a
session lock fails until the old handle is dropped. A late drop of that
handle leaves the new transaction intact.
With a shared configuration, the coordinator reads the guard
when a writer requests an additional table. RegisterTableWrite preserves
the CLR message before the stack trace and exposes the cause via Error::source.
If `Configuration::notify_ahead_when_write_table_possible_deadlock`
is false, a writer may wait for additional tables. A request that closes a
wait cycle receives `std::io::ErrorKind::Deadlock`. Retry the complete unit of
work after rereading the data. Use `managed_thread_id` and `created_udt` for
diagnostics only. The thread identifier is a Rust ThreadId and creation time
is in UTC ticks. For CLR-style integer comparisons, use the process-local
`managed_thread_id_net8`. Changing either ID leaves ownership, visibility,
commit, rollback and cleanup with the creating thread. Safe Rust prevents
moving the transaction to another thread. Only `replay_owner_fields_net8()`
on a disposable 1.143 fixture enables checks against the mutable fields.

```rust
use dbreeze::{DBreezeEngine, Transaction};
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    assert_eq!(tx.managed_thread_id_net8, Transaction::current_managed_thread_id_net8());
    tx.managed_thread_id_net8 = -1;
    tx.insert("users", 7, "Alice")?;
    tx.rollback_net8()?;
    assert!(!tx.select::<i32, String>("users", 7)?.exists());
    Ok(())
}
```

```rust
use dbreeze::{DBreezeEngine, Scan};
fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.synchronize_tables(&["orders/#/lines", "audit/$"])?;
    tx.insert("orders/42/lines", 1, "tea")?;
    tx.insert("audit/42", 1, "created")?;
    tx.commit()?;
    tx.insert("orders/42/lines", 1, "coffee")?;
    let row = tx.select_with_read_visibility_scope::<_, String>("orders/42/lines", 1)?;
    assert_eq!(row.value()?.as_deref(), Some("tea"));
    let pending = tx.select::<_, String>("orders/42/lines", 1)?;
    assert_eq!(pending.value()?.as_deref(), Some("coffee"));
    let scan = Scan::default().committed();
    assert_eq!(tx.scan::<i32, String>("orders/42/lines", scan)?.count(), 1);
    tx.rollback();
    Ok(())
}
```

`select_with_read_visibility_scope` and `Scan::with_read_visibility_scope()`
correspond to .NET's AsReadVisibilityScope flag. With default settings they
read committed data. Setting both
`read_visibility_scope_modifier_generate_new_table_for_read` and
`read_visibility_scope_modifier_dirty_read` to true permits these queries to
see uncommitted changes, including another thread's draft. A subsequent
rollback can discard that data. Use `select_committed` and `Scan::committed()`
to force committed reads regardless of the modifiers. Only use dirty reads
when the application can tolerate such observations.

## Ordering and batches

Keys are ordered lexicographically by encoded bytes. Implement `Encode`,
`Decode` and `Key` for custom key formats. For custom values implement
`Encode` and `Decode`. A .NET consumer must use matching serializer bytes.

| .NET table key | Rust type | Encoded bytes |
|---|---|---|
| `byte` / `sbyte` | `u8` / `i8` | 1, sign bit flipped for `i8` |
| `short` / `ushort`, `int` / `uint`, `long` / `ulong` | `i16` / `u16`, `i32` / `u32`, `i64` / `u64` | 2, 4 or 8, big-endian with the sign bit flipped for signed types |
| `char` | `Utf16Unit` or a single-unit Rust `char` | 2, little-endian |
| `float` / `double` | `f32` / `f64` | 4 / 9, rounded |
| `decimal` | `Decimal` or `DecimalBits` | 15, scale matters |
| `DateTime` | `DateTime` | 8, ticks without `Kind` |
| `Guid` | `Guid` | 16 in `Guid.ToByteArray()` order |
| `string` / `DbUTF8` | `String` / `DbUtf8` | UTF-8 |
| `DbAscii` / `DbUnicode` | `DbAscii` / `DbUnicode` | ASCII / UTF-16LE |
| `byte[]` | `Vec<u8>` or `&[u8]` | Unchanged |

`bool` works as a value and an index component. A standalone `bool` key
is rejected. The same restriction applies to populated nullable scalar
keys such as `Some(1_i32)`. See [nullable keys](#null-keys-and-renames)
and [enum keys](#enum-keys-and-values) for the distinct rules.

For [composite keys](#object-arrays-and-composite-keys), `to_index` writes
the index number as a single byte. `to_bytes` preserves the specified
integer width. For example, `5.ToIndex(100L)` occupies nine bytes and
`5.ToBytes(100L)` occupies twelve.

```rust
use dbreeze::{Key, data_types::{to_bytes, to_index}};

fn main() -> dbreeze::Result<()> {
    let indexed = to_index(5, &[&100_i64])?;
    let fields = to_bytes(&[&5_i32, &100_i64])?;
    assert_eq!((indexed.len(), fields.len()), (9, 12));
    assert_eq!(&indexed[1..], &fields[4..]);
    assert_eq!(to_index(5, &[&true])?, [5, 1]);
    assert!(true.encode_key().is_err());
    assert!(Some(1_i32).encode_key().is_err());
    Ok(())
}
```

### Lazy values across commits

In 0.32.0 a committed row from `select` or a scan keeps the selected key
and the original record address. The first full read observes the committed
value at that address. An in-place overwrite by another transaction can
change it. A move to a new address leaves the old bytes visible through
that row. Call `select` again to resolve the current key. Partial reads alone
do not cache the entire value. `Transaction::select_direct` loads the value
immediately. A nested direct row follows the original address until the first
full value read only when lazy loading is enabled on that nested handle.

For a normal point lookup, use `select`. It sees the transaction's own
draft if present. For committed rows it retains no table snapshot. Use
`select_committed` to exclude your draft, or `select_with_read_visibility_scope`
to honor the .NET visibility modifiers. The existing `select_live_value`
method uses the same committed lookup and returns a value-only
`LiveValue` tied to the transaction. It offers `exists()`, `is_value_loaded()`,
`value_bytes()` and `value()`. It excludes all drafts, including the caller's.
Existence is decided at lookup. The first full read uses the original
address and caches the result, including a stored null. Eager loading
performs that read during lookup. A delete followed by reinsertion at
another address requires a new lookup. Replacing the table invalidates
unread addresses. For nested tables, objects, blocks or a snapshot, use
a full `Row` instead.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("users", 7u32, "Ada")?;
    tx.commit()?;
    let result = tx.select_live_value::<_, String>("users", 7u32)?;
    assert!(result.exists() && !result.is_value_loaded());
    assert_eq!(result.value()?.as_deref(), Some("Ada"));
    assert!(result.is_value_loaded());
    Ok(())
}
```

Use `tx.select_snapshot::<_, V>(table, key)?` for an explicitly stable
point lookup. It sees the same data as `select`, including your own draft,
and retains the chosen version during the lookup. For all rows
of an iterator, use `Scan::default().pin_snapshot()`. These methods retain
the selected version without loading all its payloads. Release long-lived
rows and iterators promptly. They can keep old pages in memory.

**Migration from earlier previews.** A separate `row.pin_snapshot()`
can race a concurrent commit. If the selected table version has already
changed, the resulting row rejects subsequent storage reads. An already
loaded value and its slices remain cached. Choose `select_snapshot` at
lookup time to avoid this race. For a committed snapshot that must ignore
your own draft, use a committed pinned scan. Pinning separate lookups
does not give them a common version.
Use one pinned scan when a range must come from the same table version.

```rust
use dbreeze::{DBreezeEngine, Result, Scan};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut writer = db.get_transaction()?;
        writer.insert("prices", 1, 222)?;
        writer.commit()?;
    }
    let reader = db.get_transaction()?;
    let lazy = reader.select::<_, i32>("prices", 1)?;
    let pinned = reader.select_snapshot::<_, i32>("prices", 1)?;
    let mut scan = reader.scan::<i32, i32>("prices", Scan::default().pin_snapshot())?;
    std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut writer = db.get_transaction()?;
            writer.insert("prices", 1, 444)?;
            writer.commit()
        }).join().unwrap()
    })?;
    assert_eq!(lazy.value()?, Some(444));
    assert_eq!(pinned.value()?, Some(222));
    assert_eq!(scan.next().unwrap()?.value()?, Some(222));
    Ok(())
}
```

### Numeric keys and ranges

The public DBreeze binary key format rounds f32 and f64. Two distinct
inputs can identify the same record. Positive fractions smaller than one
can sort before zero. A range from 0.0 to 1.0 misses 0.5. Decimal keys
preserve scale, so 1 and 1.0 can be different keys. For new tables that
need exact ordering in fixed units, use a scaled integer.

DBreeze 1.144 returns the finite endpoints for the two stored keys
representing `f64::MIN` and `f64::MAX`. A decoded number can still have
multiple physical keys. Use `row.copy_stored_numeric_key()?` to target the
selected record exactly for a lookup, update or removal. It returns an
independent fixed-size byte array for f32, f64, Decimal and DecimalBits.
Reserve the table before reading a row you plan to change.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("price", f64::MAX, 42)?;
    tx.commit()?;
    let row = tx.select_forward::<f64, i32>("price")?.next().unwrap()?;
    assert_eq!(row.key, f64::MAX);
    let bytes = row.copy_stored_numeric_key()?;
    assert_eq!(bytes.len(), 9);
    assert_eq!(tx.select::<_, i32>("price", bytes)?.value()?, Some(42));
    tx.insert("price", bytes, 43)?;
    tx.commit()?;
    assert_eq!(tx.select::<_, i32>("price", f64::MAX)?.value()?, Some(43));
    Ok(())
}
```

### Key conversion and write errors

Use `Key::encode_key` for standalone table keys. For lookups, `Key::key_bytes`
can borrow the key or a 16-byte scratch buffer. Its default implementation calls
`encode_key`. Keep both representations and errors identical when overriding it. DBreeze rejects bool keys
on existing tables. A missing table returns an empty row before conversion.
A failed insert can still create an empty table in the schema. Bool values
and bool components of object indexes are supported. Index numbers range
from 1 through 255. Boxing a present nullable index component removes the
presence byte. A missing component is an error in `to_index` and requests
removal in `ObjectIndex::from_parts`.

For inserts, `Encode::borrowed_bytes` optionally supplies the encoded bytes
from the input or a 16-byte scratch buffer. Its default returns `None`, so
custom types keep their existing value and optional-key conversions. Only
return `Some(bytes)` for a non-null representation that matches both
`encode_value()` and, for key types, `encode_optional_key()`. The engine
copies the bytes it needs before the call returns. An empty slice stores
an empty value. Use `insert_null` to store a null record.

```rust
use dbreeze::{DBreezeEngine, Result, data_types::to_index, objects::ObjectIndex,
              utils::BytesProcessing};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let key = to_index(2, &[&true, &Some(7_i16)])?;
    assert_eq!(key, [2, 1, 0x80, 7]);
    assert_eq!(ObjectIndex::from_parts(2, &[&true, &7_i16])?.bytes(), key);
    assert_eq!(BytesProcessing::nullable_utf16_unit_bytes(Some(0xD800)),
               [1, 0xFD, 0xFF]);
    tx.insert("flags", &key, true)?;
    tx.commit()?;
    assert_eq!(tx.select::<_, bool>("flags", key)?.value()?, Some(true));
    Ok(())
}
```

After a rejected write argument, earlier writes to the table, its nested
tables and other tables remain pending. Retry with a valid argument or
call `rollback()` to discard the entire transaction. Check for termination
after a reservation failure.
The largest supported key is 65,535 bytes. To write the bytes of a null
field at an offset, encode the field explicitly with `Encode::encode`.

### Ordered reads

Use `min`, `max` and `count` for aggregates. For the 18 traversal overloads,
start with `Scan::default()` and call `tx.scan::<K, V>(table, scan)?`.
For each backward variant call `.backward()` **before** setting the bounds,
then pass the higher start key and the lower stop key.

| .NET forward or backward operation | Rust scan settings |
|---|---|
| Full traversal | Default scan or `select_forward` / `select_backward` |
| `StartFrom` | `.start(key, inclusive)?` |
| `FromTo` | `.start(first, include_first)?.stop(last, include_last)?` |
| `FromTo` with `grabSomeLeadingRecords` | Add `.leading(n)` to the range |
| `StartsWith` | `.prefix(prefix)?` |
| `StartsWithClosestToPrefix` | `.closest_prefix(prefix)?` |
| `Skip` | `.skip(n)` |
| `SkipFrom` | `.start(key, false)?.skip(n)` |
| `Multi_Select…FromTo` | Pass the range to `tx.multi_scan::<K, V>(&tables, scan)?` with fixed-width keys |

For `AsReadVisibilityScope: true` use `.with_read_visibility_scope()`
or `select_with_read_visibility_scope` for a point lookup. Use
`.committed()` or `select_committed` to request committed data explicitly.

For a merged row, `row.table_name.as_deref()` is the source name.
Point reads and single-table scans have `None` in this field. In 0.26.0
the type changed to `Option<Arc<str>>`. Read a suffix with
`get_value_from` or request a bounded part with `get_value_part`.

```rust
use dbreeze::{DBreezeEngine, Result, Scan};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1_i32, [1_u8, 2, 3])?;
    tx.insert("b", 2_i32, [4_u8])?;
    tx.commit()?;
    let row = tx.select::<_, Vec<u8>>("a", 1_i32)?;
    assert!(row.table_name.is_none());
    assert_eq!(row.get_value_from(1)?, Some(vec![2, 3]));
    assert_eq!(row.get_value_from(3)?, Some(vec![]));
    assert_eq!(row.get_value_from(4)?, None);
    let mut rows = tx.multi_scan::<i32, Vec<u8>>(&["a", "b"], Scan::default())?;
    assert_eq!(rows.next().unwrap()?.table_name.as_deref(), Some("a"));
    assert_eq!(rows.next().unwrap()?.table_name.as_deref(), Some("b"));
    Ok(())
}
```

Since 0.38.0 a regular scan resolves its source on the first `next()`.
Handle open errors there as well as when constructing the query. A writer
that commits between these two calls may change the set of keys. After the
first step, remaining keys follow the opened traversal. Later reads can see
new bytes at a reused record address. `eager()` preloads a row as it is
yielded. Use `pin_snapshot()` to capture a version immediately. Keep scan
iterators on the transaction's thread.

In 0.38.0, repeated table names are ignored. Equal keys keep the order of
the source tables, even for a backward scan. Supply a consistent key type
across the entire range. Merge compares the encoded form of the decoded
key. For a custom decoder that normalizes keys, override
`Decode::decode_merge_key` to replace the byte buffer with the normalized
encoding. Use `Vec<u8>` to compare raw bytes. The iterator may return
valid rows before a width mismatch. Check each result and handle
`DBreezeErrorCode::DifferentKeySizes` before committing dependent writes.

An empty start key is a real bound for StartFrom, SkipFrom and ranges.
In reverse order an inclusive empty start can return only the empty key.
Missing tables and empty prefix searches yield no rows. Omit the start
bound for a full scan.

```rust
use dbreeze::{DBreezeEngine, Result, Scan, exceptions::{DBreezeException, DBreezeErrorCode}};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["west", "east"])?;
    tx.insert("west", "a", 1)?;
    tx.insert("east", "a", 2)?;
    tx.insert("east", "bc", 3)?;
    tx.commit()?;

    let mut rows = tx.multi_scan::<String, i32>(&["west", "east"], Scan::default())?;
    assert_eq!(rows.next().unwrap()?.value()?, Some(1));
    assert_eq!(rows.next().unwrap()?.value()?, Some(2));
    let err = rows.next().unwrap().err().unwrap();
    assert_eq!(DBreezeException::from_io(&err).unwrap().code,
               DBreezeErrorCode::DifferentKeySizes);
    assert!(rows.next().is_none());

    let query = Scan::default().start("", true)?;
    let mut rows = tx.scan::<String, i32>("west", query)?;
    assert_eq!(rows.next().unwrap()?.key, "a");
    Ok(())
}
```

### Ordered writes and RandomKeySorter

For a stream in ascending **encoded key** order, use `insert` and
`remove_key` directly. If you already own an unordered batch, consider
sorting it once. Preserve the order of changes to each key. Coalesce only
when intermediate values, pointers and per-operation results are irrelevant.

RandomKeySorter (RKS) keeps one pending change per table and serialized key.
The last queued change wins within a batch. The ordinary Rust calls encode
the key and value when queued. Each flush applies removals first, then
inserts, each group in ascending key order. The `tx.random_key_sorter()`
view exposes the short names `insert`, `remove` and `flush`.

- Queuing alone does not reserve a table. Reserve the full write set up
  front for multiple tables or a dependent read.
- `tx.flush(Some("users"))?` applies just that table. `tx.flush(None)?`
  applies all pending tables. Flush before reading a queued change or
  mixing it with direct writes to the same key.
- `commit()?` flushes the remaining queues and publishes the transaction.
  `rollback()` discards queued changes and undoes earlier flushes since
  the last successful commit.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["users", "events"])?;
    tx.insert_random_key_sorter("users", 7, "first")?;
    tx.remove_random_key_sorter("users", 7)?;
    tx.insert_random_key_sorter("users", 7, "last")?;
    tx.insert_random_key_sorter("events", 1, 7)?;
    assert!(!tx.select::<i32, String>("users", 7)?.exists());
    tx.flush(Some("users"))?;
    assert_eq!(tx.select::<i32, String>("users", 7)?.value()?.as_deref(), Some("last"));
    assert_eq!(tx.count("events")?, 0);
    tx.rollback();
    assert_eq!(tx.count("users")?, 0);

    // One atomic load. Each chunk has its own key order.
    for (i, key) in [5, 2, 9, 1, 4].into_iter().enumerate() {
        tx.insert_random_key_sorter("events", key, key)?;
        if (i + 1) % 2 == 0 {
            tx.flush(Some("events"))?;
        }
    }
    tx.commit()?;
    assert_eq!(tx.count("events")?, 5);
    assert_eq!(tx.select::<i32, i32>("events", 1)?.value()?, Some(1));
    Ok(())
}
```

Choose a chunk size from the encoded key and value sizes plus queue
overhead. The automatic flush limit field is inactive. The
[disk draft budget](#large-local-disk-transactions) excludes RKS queues.
Flushing a chunk releases its queue while the draft remains transactional.
Committing each chunk separately allows partial completion after a failure.

For update-heavy workloads, try calling
`tx.technical_set_table_overwrite_is_not_allowed("users")?` before the
first update. It can reduce in-place writes at the cost of file growth and
relocated records. The setting persists across commits and rollbacks until
the writer is dropped. Include sorting and commit in the measured interval.
Compare elapsed time, peak memory and disk usage on representative data.

### CLR sorter buffers and ownership

Use `insert_random_key_sorter_net8` or `RandomKeySorter::insert_net8`
for a mutable CLR byte array. A shared `StorageBuffer` keeps its length.
The queue copies the key immediately. Each table sees the buffer at its
own flush. A null value is an insert. Use `remove` to queue a deletion.
A `RandomKeySorter::detached()` has the default public limit, but any
operation on that instance returns the CLR null-reference error.

To reproduce assignment to the public sorter field, use
`tx.with_random_key_sorter_net8(value)`. Pass `None`, a detached sorter,
or a sorter borrowed from another live transaction. Transaction methods,
commit, rollback and disposal always operate on the transaction's own
queue. Direct calls through `field.random_key_sorter()` use the assigned
object. Use `field.original_sorter()` to access the local queue and
`field.restore()` to recover the original transaction. Reserve
`with_random_key_sorter_replay_net8` for isolated 1.143 fixtures. That
mode can clear or flush a donor's pending writes.

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let a = DBreezeEngine::memory()?;
    let b = DBreezeEngine::memory()?;
    let mut tx = a.get_transaction()?;
    let mut donor = b.get_transaction()?;
    tx.insert_random_key_sorter("items", 1, 10)?;
    let mut field = tx.with_random_key_sorter_net8(Some(donor.random_key_sorter()));
    field.insert_random_key_sorter("items", 2, 20)?;
    field.random_key_sorter().unwrap().insert("items", 3, 30)?;
    field.commit()?;
    let tx = field.restore();
    assert_eq!(tx.count("items")?, 2);
    assert_eq!(tx.select::<i32, i32>("items", 1)?.value()?, Some(10));
    assert_eq!(tx.select::<i32, i32>("items", 2)?.value()?, Some(20));
    assert_eq!(donor.count("items")?, 0);
    donor.commit()?;
    assert_eq!(donor.select::<i32, i32>("items", 3)?.value()?, Some(30));
    Ok(())
}
```

```rust
use dbreeze::{DBreezeEngine, Result, storage::StorageBuffer};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    let bytes = StorageBuffer::new(vec![1, 2]);
    for name in ["a", "b"] {
        tx.random_key_sorter().insert_net8(Some(name), 7_i32, Some(&bytes))?;
    }
    tx.flush(Some("a"))?;
    bytes.overwrite(1, &[9])?;
    tx.commit()?;
    assert_eq!(tx.select::<i32, Vec<u8>>("a", 7)?.value()?, Some(vec![1, 2]));
    assert_eq!(tx.select::<i32, Vec<u8>>("b", 7)?.value()?, Some(vec![1, 9]));
    Ok(())
}
```

## Object indexes

The object payload is Biser field zero. Address and index entries are
updated together on commit. Use a separate table for each object schema.
Call `object_get_new_identity_as` with i16, u16, i32, u32, i64 or u64.
The default address is a single zero byte. A zero increment means one.
Counters wrap at the integer boundary, so select a wide enough type.
Use the same signedness and width at every access to an address. The
engine checks the width. The bytes do not record signedness. Keep the
generated identity for subsequent index lookups, including after commit.

```rust
use dbreeze::{BlockAddress, DBreezeEngine, Result, data_types::to_index};
use dbreeze::objects::{ObjectIndex, ObjectWrite};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let id = tx.object_get_new_identity_as::<u64>("people", None, 1)?;
    let primary = ObjectIndex::new(1, id)?.primary();
    let write = ObjectWrite::new("Alice".to_owned(), vec![
        primary.clone(), ObjectIndex::new(2, "London")?,
    ]);
    let result = tx.object_insert_with_options("people", write, false)?;
    assert!(result.entity_was_inserted);
    tx.commit()?;
    let primary_key = to_index(1, &[&id])?;
    let by_id = tx.select::<_, BlockAddress>("people", &primary_key)?;
    assert_eq!(by_id.value()?, result.ptr_to_object);
    let secondary = to_index(2, &[&"London", &id])?;
    let row = tx.select::<_, BlockAddress>("people", &secondary)?;
    let object = row.object_get::<String>()?.unwrap();
    let mut edit = object.into_write(vec![primary, ObjectIndex::remove(2)?]);
    edit.entity = "Alicia".into();
    edit.include_old_entity_into_result = true;
    let update = tx.object_insert_with_options("people", edit, false)?;
    assert_eq!(update.old_entity.as_deref(), Some("Alice"));
    assert_eq!(result.ptr_to_object, update.ptr_to_object);
    tx.commit()?;
    assert!(!tx.select::<_, BlockAddress>("people", secondary)?.exists());
    Ok(())
}
```

Inserts, index removals and counter updates queue key changes. Flush
before looking up new keys. A normal edit retains the fixed address.
A speed update writes another object and points the indexes to it on flush.
A matching address sets `old_entity_was_found` even if you leave
`include_old_entity_into_result` disabled. In that case `old_entity` is
`None`. Unchanged writes may return a result with no pointer. Omitted indexes are
preserved. Remove an existing index explicitly with `ObjectIndex::remove`.
Use `unique()` to omit the primary suffix. The caller must enforce uniqueness.
Use `new_entity = true` only for a genuinely new entity. It bypasses lookup
of an existing committed object.

### Object addresses and null fields

A row can have data after its 16-byte object address. Read it with
`object_get` or `object_get_nullable`. Use the latter for .NET reference
types whose zero-length field maps to null. A missing row returns `None`.
A present object with a null field returns `Some` with `entity == None`.
An index value shorter than 16 bytes is an error.

```rust
use dbreeze::{DBreezeEngine, Result, data_types::to_index, objects::ObjectIndex};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let addr = tx.object_insert("labels", "", ObjectIndex::new(1, 7)?, &[])?;
    tx.commit()?;
    let key = to_index(1, &[&7])?;
    let obj = tx.select::<_, Vec<u8>>("labels", &key)?
        .object_get_nullable::<String>()?.unwrap();
    assert_eq!(obj.address, addr);
    assert_eq!(obj.entity, None);
    assert!(tx.object_remove_checked("labels", &key)?);
    tx.commit()?;
    assert_eq!(tx.count("labels")?, 0);
    Ok(())
}
```

`object_remove_checked` reserves the table and checks that every index in
the stored object still points to this address, including queued updates.
If an index is missing or belongs to a different object, the call returns
an error without queuing a deletion. Both `object_remove` and
`object_remove_net8` skip indexes reassigned to another owner.

### Updating and relocating objects

Use `object_insert_with_options` for owned input or `object_insert_net8`
for a reusable `Net8Object`. Both check queued inserts and removals before
looking up the current transaction's index. An ordinary update after a
fast update sees the newly written entity even before a flush. Reusing an
index adds exactly one primary suffix. A saved object carries its fixed
address. When updating through that address, the engine verifies ownership
and reads the latest fields. Reload after a relocation. An attempt to use
an obsolete address can fail with `FieldError::InvalidOperation`.

```rust
use dbreeze::{BlockAddress, DBreezeEngine, Result, data_types::to_index};
use dbreeze::objects::{Net8Object, ObjectIndex, ObjectWrite};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let pk = ObjectIndex::new(1, 11)?.primary();
    let mut input = Net8Object::from(ObjectWrite::new("one".to_owned(), vec![pk.clone()]));
    let p = t.object_insert_net8("objects", &mut input, false)?.ptr_to_object.unwrap();
    t.commit()?;
    let mut saved = t.select::<_, BlockAddress>("objects", to_index(1, &[&11])?)?
        .object_get_net8::<String>()?.unwrap();
    saved.item.indexes = vec![pk];
    saved.item.entity = "two".into();
    saved.item.include_old_entity_into_result = true;
    let result = t.object_insert_net8("objects", &mut saved, false)?;
    assert_eq!(result.old_entity.as_deref(), Some("one"));
    t.commit()?;
    let current = t.object_get_by_fixed_address_net8::<String>("objects", p)?;
    assert_eq!(current.item.entity, "two");
    Ok(())
}
```

### CLR index inputs and result defaults

Use `Net8Object<Option<Vec<u8>>>` for DBreezeObject<byte[]> with a
nullable entity. The default list of indexes is null. Use
`set_indexes_net8(Some(Vec::new()))` to represent an empty list.
`object_insert_nullable_net8` accepts a nullable input and returns a
`Net8ObjectInsertResult`. The old entity defaults to zero for an integer
or None for a nullable byte array. Check `old_entity_was_found` separately.

```rust
use dbreeze::{DBreezeEngine, Result, storage::StorageBuffer};
use dbreeze::objects::{Net8Object, ObjectIndex};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let part = StorageBuffer::new(vec![10]);
    let pk = ObjectIndex::from_buffers_net8(1, &[part.clone()])?.primary();
    let mut item = Net8Object::<Option<Vec<u8>>>::default();
    assert!(item.indexes_net8().is_none());
    item.set_indexes_net8(Some(vec![pk]));
    item.item.entity = Some(vec![27]);
    part.overwrite(0, &[11])?;
    let result = tx.object_insert_nullable_net8("objects", Some(&mut item), false)?;
    part.overwrite(0, &[12])?;
    tx.commit()?;
    let row = tx.select::<_, Vec<u8>>("objects", [1_u8, 11])?;
    let read = row.object_get_converted_net8::<Vec<u8>>()?.unwrap();
    let link = tx.object_get_by_link_net8::<Vec<u8>>("objects", result.ptr_to_object.as_deref())?;
    assert_eq!(read.item.entity, Some(vec![27]));
    assert_eq!(link.unwrap().item.entity, read.item.entity);
    Ok(())
}
```

Shared index components are copied when forming the key in ObjectInsert.
Index numbers range from 1 through 255. Field zero stores the entity.
A null primary key raises `NullKey`. A secondary key with a null component
requests removal. The 65,535-byte limit includes the index number and
any primary suffix. A zero-length byte array is a valid component.

`object_get_converted_net8` uses the first 16 bytes of the row.
`object_get_by_link_net8` uses the entire input array. Both map an
empty entity field to the type's CLR default. To delete by primary or
secondary key use `object_remove_net8`. Use `object_remove_checked` when
the application requires all recorded indexes to have the same owner.

## Binary Biser

Use `dbreeze::utils::biser` for serialized payloads. Use the table key
traits for ordered keys. Binary Biser has no type tags for numeric
fields, so both clients must use the same schema and field order.

```rust
use dbreeze::utils::biser::{Encoder, Decoder};
fn main() -> dbreeze::Result<()> {
    let mut enc = Encoder::new();
    enc.add(-42_i64)?.add(Some("東京"))?.add(None::<i32>)?;
    enc.add_collection(Some([1_i32, 2, 3]), |out, n| {
        out.add(n)?;
        Ok(())
    })?;
    let bytes = enc.encode();
    let mut dec = Decoder::new(&bytes);
    assert_eq!(dec.get::<i64>()?, -42);
    assert_eq!(dec.get::<Option<String>>()?.as_deref(), Some("東京"));
    assert_eq!(dec.get::<Option<i32>>()?, None);
    assert_eq!(dec.get_collection(|d| d.get::<i32>())?, Some(vec![1, 2, 3]));
    assert_eq!(dec.remaining(), 0);
    Ok(())
}
```

Use `Net8Decoder` or `Decoder::get_net8` for the DBreeze.Net8 1.144
cursor rules. A null array reads like an empty root. An omitted trailing
number defaults to zero. A truncated varint, array, decimal or nullable
value reports `FieldError::Format`. Bytes already consumed stay consumed.
Use `Decoder::get` for validated reads that roll back on failure.

```rust
use dbreeze::utils::{FieldError, biser::*};
fn main() -> dbreeze::Result<()> {
    let mut input = Decoder::new(&[0, 3, 7, 8]);
    assert!(input.get::<Option<Vec<u8>>>().is_err());
    assert_eq!(input.remaining(), 4);
    let error = input.get_net8::<Option<Vec<u8>>>().unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::Format));
    assert_eq!(input.get_net8::<u8>()?, 7);
    assert_eq!(input.get_net8::<u8>()?, 8);

    let mut d = Net8Decoder::new(Some(&[0, 42, 1]));
    assert_eq!(d.get::<Option<i16>>()?, Some(21));
    assert_eq!(d.get::<Option<i16>>()?, None);
    assert_eq!(d.get::<i32>()?, 0);
    assert_eq!(d.remaining(), Some(0));
    Ok(())
}
```

Read a .NET string or byte array as `Option<String>` or
`Option<Vec<u8>>`. Use `Utf16Unit` for Char and `DecimalBits` to retain
the exact sign and scale. `Utf16String` supports ordinary binary strings
with .NET replacement of unpaired surrogates.

Use `get_signed_varint_bytes` for signed ZigZag input and
`get_varint_bytes` for a raw u64. For repeated appends use
`dbreeze::utils::varint`. CLR ToTarget limits the shift of a group.
The tenth byte must be 0 or 1. An earlier terminator leaves subsequent
bytes outside this number.

```rust
use dbreeze::utils::{FieldError, biser::*};
fn main() -> dbreeze::Result<()> {
    let encoded = get_signed_varint_bytes(-65);
    assert_eq!(encoded, [129, 1]);
    assert_eq!(decode_zig_zag(to_target(&encoded, 64)?), -65);
    assert_eq!(get_varint_bytes(129), encoded);
    let error = to_target_from_array(None, 64).unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::NullReference));
    let mut invalid = [128_u8; 10];
    invalid[9] = 2;
    let error = to_target(&invalid, 64).unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::ArgumentOutOfRange));
    assert!(Decoder::new(&invalid).get::<u64>().is_err());
    Ok(())
}
```

- `get` reports missing or malformed fields. `get_or_default` allows
  absent trailing fields. A tagged blob or string distinguishes null and empty.
  Implement `BiserEncode` and `BiserDecode` for structured values.
  Use `Option<T>` for the nested object marker.
- Use `get::<u16>()`, `get_ushort_net8()` or `get_nullable_ushort_net8()`
  for unsigned 16-bit integers. All three preserve the original value.
  The .NET adapters check the three-byte limit.
- For standalone dictionaries use `encode_uint_map`, `encode_sets` or
  `encode_blobs` with `Compression::NoCompression` or `Compression::Gzip`.
  The matching decode function takes an explicit uncompressed byte limit.
  Keys and set members support all u32 values. An empty UIntMap value
  decodes as null.
- JS fields use the separate `js_add_*` and `js_get_*` methods. Pass dates in
  UTC ticks. JS date precision is milliseconds. Use `add` and `get` for bool.
  This API handles binary streams.

Use `visit_collection` to consume elements without building a Vec. Pass
`true` only if you already consumed a non-null marker via `check_null`.
A failed callback restores the cursor. Discard any partial output yourself.

```rust
use dbreeze::{Result, utils::biser::{Encoder, Decoder}};

fn main() -> Result<()> {
    let mut e = Encoder::new();
    e.add_collection(Some(1_i32..=200), |w, v| {
        w.add(v)?;
        Ok(())
    })?;
    let bytes = e.encode();
    let mut d = Decoder::new(&bytes);
    let mut total = 0;
    assert!(d.visit_collection(false, |item| {
        total += item.get::<i32>()?;
        Ok(())
    })?);
    assert_eq!(total, 20100);
    Ok(())
}
```

Use `Net8Encoder` to append to a shared stream, keep partial output on a
callback error, or call `encode()` repeatedly. A nested writer borrows the
parent. Opening it emits the non-null marker. The nested writer returns
`None` from `encode()` and stays writable. The root returns a new copy of
the bytes and closes the stream for writing. The usual `Encoder` consumes
itself to return the bytes without a copy.

```rust
use dbreeze::{Result, utils::biser::{Net8Encode, Net8Encoder, Net8Decoder}};
struct Id(u32);
impl Net8Encode for Id {
    fn encode_to(&self, parent: &mut Net8Encoder<'_>) -> Result<()> {
        parent.nested()?.add(self.0)?;
        Ok(())
    }
}
fn main() -> Result<()> {
    let mut enc = Net8Encoder::from_object(Some(&Id(42)))?;
    enc.add_collection(Some([Some("a"), None, Some("")]), |w, text| {
        w.add(text)?;
        Ok(())
    })?;
    let data = enc.encode().unwrap();
    let mut dec = Net8Decoder::new(Some(&data));
    assert!(!dec.check_null()?);
    assert_eq!(dec.get::<u32>()?, 42);
    let list = dec.get_collection(false, |item| item.get::<Option<String>>())?;
    assert_eq!(list, Some(vec![Some("a".into()), None, Some("".into())]));
    Ok(())
}
```

The collection writer skips the callback for `None` and emits 01. For a
non-null value the callback writes the full field, including its marker if
needed. For a nullable integer write `w.add(Some(value))?` there.

`Net8Decoder::get_list_into` appends to a Vec. `get_set_into` merges
into a BTreeSet. `get_dictionary_into` inserts into a BTreeMap and fails
on a repeated key after consuming both fields. Earlier insertions remain.
Pass true only after reading the non-null marker with `check_null`.
Use `visit_collection` for custom destinations and for nested schemas.

The 1.144 reader restores the displaced prefix of every collection.
It bounds reads to that frame and resumes at the following field even
after a failed callback. The ordinary `Decoder::get_collection` rolls
back to the start of the field on error. Use `Net8Decoder::check_null`
to distinguish a malformed marker from a null collection.

Both `js_add_ulong` and `js_add_ulong_net8` reject integers above
999,999,999,999,999 before writing any bytes. Use `js_add_decimal_bits`
for signed zero in JS binary payloads.

For wall-clock dates resolve the UTC offset at that instant in minutes.
`js_add_date_with_offset` converts to UTC, saturates to the CLR range,
then rounds to milliseconds with ties to even. The upper endpoint
saturates at the last millisecond of year 9999. The legacy value one
millisecond later also reads as that endpoint. Use binary DateTime
to keep the original ticks.

```rust
use dbreeze::{Result, data_types::DateTime, utils::biser::{Encoder, Net8Decoder}};
fn main() -> Result<()> {
    let epoch = 621_355_968_000_000_000;
    let mut enc = Encoder::new();
    enc.js_add_date_with_offset(DateTime(epoch + 36_000_000_000), 60)?
       .js_add_string_net8(Some(&[65, 0xd800]))?
       .js_add_byte_array(Some(&[0, 3]))?;
    let data = enc.encode();
    let mut dec = Net8Decoder::new(Some(&data));
    assert_eq!(dec.js_get_date()?, DateTime(epoch));
    assert_eq!(dec.js_get_utf16()?, Some(vec![65, 0xd800]));
    assert_eq!(dec.js_get_byte_array()?, Some(vec![0, 3]));
    assert_eq!(dec.remaining(), Some(0));
    assert!(dec.js_get_bool()?);
    Ok(())
}
```

With `Net8Decoder`, an absent JS boolean is true. Any nonzero double
tag selects big-endian order. Negative and oversized byte array lengths
are format errors. A null JSAdd string is an error. A null byte array
has the same encoding as an empty one.

### .NET character fields

Use `Utf16Unit(u16)` for a System.Char and `Option<Utf16Unit>` for a
nullable character. In binary Biser and UTF-8 Biser JSON an isolated
surrogate is written as U+FFFD. Reading a character from a longer string
returns the first UTF-16 unit. Choose Rust `char` when you need to reject
a string containing multiple units. For binary string fields,
`get_string_net8()?` replaces invalid UTF-8 sequences, and
`get::<Option<String>>()?` checks the encoding strictly.

JS strings carry numeric units and can preserve unpaired surrogates.
Read them as UTF-16 to keep the original sequence. If strict decoding
fails, the cursor stays at the start of the field.

```rust
use dbreeze::utils::biser::{Decoder, Encoder, Utf16Unit};

fn main() -> dbreeze::Result<()> {
    let mut enc = Encoder::new();
    enc.add(Some(Utf16Unit(0xd800)))?;
    enc.js_add_utf16([0xd800, 65])?.js_add_string("🐝")?;
    let data = enc.encode();
    let mut dec = Decoder::new(&data);
    assert_eq!(dec.get::<Option<Utf16Unit>>()?, Some(Utf16Unit(0xfffd)));
    assert!(dec.js_get_string().is_err());
    assert_eq!(dec.js_get_utf16()?, Some(vec![0xd800, 65]));
    assert_eq!(dec.js_get_string()?.as_deref(), Some("🐝"));
    assert_eq!(dec.remaining(), 0);
    Ok(())
}
```

Use `Net8Decoder::get_collection` or `Decoder::get_collection` for the
complete sequence of u8, i8 or bool. A long collection can place its
first bytes at the end of the frame. The historical borrowed helper
`get_octet_collection_net8` returns just the contiguous portion.
It remains available for applications inspecting the old representation.

```rust
use dbreeze::utils::biser::{Decoder, Encoder, Net8Decoder};
fn main() -> dbreeze::Result<()> {
    let mut enc = Encoder::new();
    enc.add_collection(Some(0u8..=127), |e, byte| {
        e.add(byte)?;
        Ok(())
    })?;
    let wire = enc.encode();
    let mut d = Decoder::new(&wire);
    let all = d.get_collection(|e| e.get::<u8>())?.unwrap();
    assert_eq!(all.len(), 128);
    let mut reference = Net8Decoder::new(Some(&wire));
    assert_eq!(reference.get_collection(false, |r| r.get::<u8>())?, Some(all));
    assert!(!reference.get::<bool>()?);
    assert!(reference.js_get_bool()?);
    assert_eq!(reference.get::<Option<bool>>()?, None);
    Ok(())
}
```

### Standalone Biser collections

Use `encode_list_net8` or the three `encode_*_net8` dictionary functions
when preserving the input enumeration order and nullable CLR components.
Supply distinct keys and distinct set members in the source order.
Decoders validate the list tag, all lengths and the fifth byte of each
u32 varint. The compatibility adapters preserve complete entries added
before an error. In a blob list every zero-length element decodes as an
empty array, including the last one.

```rust
use dbreeze::utils::biser::*;
fn main() -> dbreeze::Result<()> {
    let mode = Compression::Gzip;
    let entries: &[BlobGroup<'_>] = &[
        ("z", None), ("a", Some(&[None, Some(b"ok"), Some(b"")]))
    ];
    let bytes = encode_blobs_net8(Some(entries), mode)?.unwrap();
    let mut result = NullableBlobMap::new();
    decode_blobs_net8(Some(&bytes), Some(&mut result), mode, 4096)?;
    assert_eq!(result["a"], [Some(Vec::new()), Some(b"ok".to_vec()), Some(Vec::new())]);
    assert!(result["z"].is_empty());
    assert!(decode_list_net8(Some(&[10, 3, 7])).is_err());
    assert!(decode_list(&[10, 3, 7]).is_err());
    Ok(())
}
```

## Biser JSON

`Net8JsonDecoder` accepts a nullable string or a borrowed UTF-16 slice
and advances its cursor on errors like DBreeze.Net8. Its position counts
UTF-16 units. Read `Option<Utf16String>` or `Option<Vec<u8>>` to preserve
null for string and byte-array fields. `DecimalBits` also preserves signed
zero. Decoding large decimals can round to the nearest 96-bit coefficient
with ties to even. For the standard JSON grammar use `JsonDecoder::strict`.

```rust
use dbreeze::{Result, utils::biser::{Net8JsonDecoder, Utf16String}};
fn main() -> Result<()> {
    let mut d = Net8JsonDecoder::new(Some(r#"[123,null,"abc"]"#));
    let mut seen = 0;
    let count = d.get_list(false, |signal, item| {
        assert_eq!(signal, 1);
        match seen {
            0 => assert_eq!(item.get::<u32>()?, 123),
            1 => assert!(item.check_null()),
            _ => assert_eq!(item.get::<Option<Utf16String>>()?.unwrap().0, [97, 98, 99]),
        }
        seen += 1;
        Ok(())
    })?;
    assert_eq!(count, 3);
    Ok(())
}
```

The CLR reader signals every list item with 1. Empty containers yield
zero callbacks. Visitors must consume a value. The `check_null` method
checks the initial letter. `skip_value` ignores quoted brackets and
escaped quotes inside nested structures.
Use `get_dictionary_net8` to convert names with the invariant CLR rules.
A failed conversion leaves the cursor just before the value. Preserve
lone UTF-16 units with `Utf16String` and `Utf16Unit`. Use
`get_dictionary_utf16` to supply a culture-specific key conversion.
The generic `get_dictionary` uses Rust FromStr.

```rust
use dbreeze::{Result, utils::biser::Net8JsonDecoder};
fn main() -> Result<()> {
    let mut d = Net8JsonDecoder::new(Some(r#"{" +07 ":true,"0":false}"#));
    let mut seen = Vec::new();
    d.get_dictionary_net8(false, |key: u32, d| {
        seen.push((key, d.get::<bool>()?));
        Ok(())
    })?;
    assert_eq!(seen, [(7, true), (0, false)]);
    Ok(())
}
```
 Date and time parsing targets the
invariant Biser forms. Timestamps with explicit offsets yield UTC ticks.

For a `TimeSpan` the compatibility reader accepts invariant forms such
as `"1.02:03"` and `"1:2:3:4.5"`. A three-field value such as
`"24:0:1"` means 24 days and one minute. Use the regular reader when
only constant-format intervals are expected.

For `DateTime` the compatibility reader uses the invariant calendar.
Explicit offsets yield UTC ticks. Times without a date default to the
current UTC date. To reproduce local .NET reads, supply the reference
machine's date and its offsets in minutes east of UTC on the first and
last days of the .NET calendar. The same context applies to keys read
with `get_dictionary_net8`.

```rust
use dbreeze::{Result, data_types::DateTime, utils::biser::{
    DateTimeStyle, JsonSettings, Net8JsonDecoder,
}};
use std::{cell::Cell, rc::Rc};

fn main() -> Result<()> {
    let settings = Rc::new(Cell::new(JsonSettings {
        date_format: DateTimeStyle::Iso,
        ..Default::default()
    }));
    let mut d = Net8JsonDecoder::with_settings(Some(r#""12:00",null"#), settings);
    let epoch = DateTime(621_355_968_000_000_000);
    d.set_date_context(Some(epoch), 60, 60)?;
    assert_eq!(d.get::<DateTime>()?.0, epoch.0 + 432_000_000_000);
    assert_eq!(d.get::<Option<DateTime>>()?, None);
    Ok(())
}
```

The result of `Net8JsonEncoder::get_json` or `get_json_utf16` contains
all fields written so far. Add more fields and read a new snapshot at
any time. The style argument applies to one call and leaves shared
settings unchanged.

```rust
use dbreeze::{Result, utils::biser::{Net8JsonEncoder, JsonSettings, JsonStringStyle}};
use std::{cell::Cell, rc::Rc};

fn main() -> Result<()> {
    let settings = Rc::new(Cell::new(JsonSettings::default()));
    let mut w = Net8JsonEncoder::with_settings(settings.clone());
    w.add("id", 7)?.add_list(Some("scores"), Some([Some(8), None]), |w, v| {
        w.push(v)?;
        Ok(())
    })?;
    assert_eq!(w.get_json(), r#"{"id":7,"scores":[8,null]}"#);
    w.get_json_with_style(JsonStringStyle::Prettify);
    assert_eq!(settings.get().json_string_format, JsonStringStyle::Default);
    w.add("ok", true)?;
    assert_eq!(w.get_json(), r#"{"id":7,"scores":[8,null],"ok":true}"#);
    Ok(())
}
```

For `add_list` and `add_dictionary`, pass `None` as the name to emit an
array item. Convert dictionary keys to the CLR string representation
before writing. Both `add_list` and `add_enumerable` read a source once.
A failed array callback rolls back the field, including its name.
Use `add_utf16` and `get_json_utf16` to preserve unpaired units in names.
An empty property name selects an anonymous value in this mode.
The compatibility writer can emit NaN and Infinity without quotes.
Use `JsonEncoder::strict` for standard JSON.

Use `DateTime` for UTC. For local or unspecified wall clocks supply
`JsonDate::Local` or `JsonDate::Unspecified` with a `DateTimeOffset`
containing the wall-clock ticks and the effective offset in minutes.
ISO keeps the wall time and emits the offset only for Local. Other
styles use the equivalent UTC instant.

The 1.144 reader accepts literal control characters and JSON escapes.
The default writer keeps literal control characters. Call
`set_escape_control_characters(true)` to match the .NET switch
`DBreeze.Biser.Json.EscapeControlCharacters` for subsequent writes.
For standard JSON pair `JsonEncoder::strict` with `JsonDecoder::strict`.

Use the UTF-16 forms when exchanging an in-memory System.String containing
unpaired surrogates. Normal UTF-8 output replaces each isolated unit with
U+FFFD. Choose `Utf16String` for values that may contain several units.
Property names pass through the UTF-8 representation.

```rust
use dbreeze::utils::biser::{JsonEncoder, JsonSettings, Utf16Json, Utf16String, Utf16Unit};

fn main() -> dbreeze::Result<()> {
    let mut enc = JsonEncoder::new();
    enc.add("unit", Utf16Unit(0xd800))?;
    enc.add("text", Utf16String(vec![0xfffd, 0xdfff]))?;
    let input = Utf16Json::new(&enc.get_json_utf16());
    let mut dec = input.decoder(JsonSettings::default());
    let count = dec.get_dictionary::<String>(false, |key, value| {
        match key.as_str() {
            "unit" => assert_eq!(value.get::<Utf16Unit>()?, Utf16Unit(0xd800)),
            "text" => assert_eq!(value.get::<Utf16String>()?.0, [0xfffd, 0xdfff]),
            _ => value.skip_value()?,
        }
        Ok(())
    })?;
    assert_eq!(count, 2);
    dec.finish()
}
```

The style overloads of `get_json` and `get_json_utf16` preserve
significant whitespace, including after a trailing backslash.

```rust
use dbreeze::utils::biser::{JsonEncoder, JsonDecoder};
fn main() -> dbreeze::Result<()> {
    let mut enc = JsonEncoder::new();
    enc.add("name", "Tokyo")?.add("missing", None::<u8>)?;
    enc.add_list("ids", [Some(1u32), None, Some(9)])?;
    let wire = enc.finish();
    let mut dec = JsonDecoder::new(&wire);
    let mut ids = Vec::new();
    let fields = dec.get_dictionary::<String>(false, |name, d| {
        match name.as_str() {
            "ids" => {
                d.get_list(false, |_, d| {
                    ids.push(d.get::<Option<u32>>()?);
                    Ok(())
                })?;
            }
            _ => d.skip_value()?,
        }
        Ok(())
    })?;
    dec.finish()?;
    assert_eq!(fields, 2);
    assert_eq!(ids, [Some(1), None, Some(9)]);
    Ok(())
}
```

- `add` omits null properties and DateTime.MinValue. `push` retains null
  array items. Use `add_array` or `add_object` for heterogeneous fields.
  Use `add_list` for a typed sequence and `add_dictionary` for key/value pairs.
  Byte slices and byte vectors are Base64 strings. Use `JsonEncode` with
  `JsonValue::object` and implement `JsonDecode` for application records.
- Supply matching `JsonSettings` to both ends. DateTime holds UTC ticks.
  Use ISO for exact ticks. Default and EpochTime truncate the tick delta
  from 1970 toward zero to whole milliseconds and write the resulting
  ticks as unsigned digits. The readers recognize negative deltas and
  the legacy rounded maximum.
- Each visitor consumes one value. `check_null` consumes a null token.
  `get_list(true, ...)` and `get_dictionary(true, ...)` allow null containers.
  Use `finish()` to check for trailing input. Use a maximum of 128 nested
  containers. A failed parse restores the cursor. Visitor side effects remain.

## Multi-key dictionaries

```rust
use dbreeze::utils::MultiKeySortedDictionary;
fn main() -> dbreeze::Result<()> {
    let mut prices = MultiKeySortedDictionary::<(i32, i32, u64), i32>::new();
    prices.add((2, 1, 42), 150);
    prices.add((2, 1, 43), 180);
    assert_eq!(prices.get(&(2, 1, 42)), Some(&150));
    let sum: i32 = prices.get_by_key_start(&(2i32, 1i32)).map(|(_, v)| *v).sum();
    assert_eq!(sum, 330);
    assert_eq!(prices.remove_prefix(&(2i32,))?, 2);
    Ok(())
}
```

Use `MultiKeyDictionary::<K, V>` for per-level insertion order with reused
slots. Sorted variants use Rust Ord on each component. Use the exact same
component types for prefix queries, including integer widths and String vs
string literals. Use `()` to enumerate all entries. Each part must implement
Ord, Hash, Clone, Send and Sync and own its data or have static lifetime.
`MultiKeyConcurrentSortedDictionary` returns owned snapshots. Share the
dictionary via Arc. Individual operations acquire their own lock.
To exchange serialized rows use `with_codec(Arc::new(MultiKeyCodec::new(encode,
decode)))` with the same application format on both sides. Without a codec,
`serialize()?` returns None. Without a decoder all three dictionaries keep
their existing rows. A successful empty sequence clears the dictionary.

Use `clone_net8()?` on either non-concurrent variant to deep copy the
keys and values. The tuple parts and values must implement `DeepCopy`.
One copy context preserves shared references, and a new optional Sync lock
starts unlocked. Ordinary Rust `clone()` uses the Clone implementations of
the entries, which may keep sharing the source objects.

```rust
use dbreeze::{Result, utils::MultiKeyDictionary};
use std::sync::{Arc, Mutex};
fn main() -> Result<()> {
    let source = Arc::new(Mutex::new(7_i32));
    let mut m = MultiKeyDictionary::<(i32, i32), _>::new_net8()?;
    m.add((1, 2), source.clone());
    m.add((1, 3), source.clone());
    let copy = m.clone_net8()?;
    let a = copy.get(&(1, 2)).unwrap();
    assert!(Arc::ptr_eq(a, copy.get(&(1, 3)).unwrap()));
    *a.lock().unwrap() = 9;
    assert_eq!(*source.lock().unwrap(), 7);
    assert_eq!(copy.get_all_net8()?.len(), 2);
    Ok(())
}
```

In 1.144 both clone variants can be serialized or enumerated immediately.
The plain deep copy rebuilds each level in enumeration order. Removed slots
stay with the original, so the next insertion can have a different position
in the copy. Existing empty ancestors keep their place.

Use `get` for presence, including a stored null in an `Option<String>`.
`get_or_default` models the CLR indexer and Get when the Rust default
matches the CLR default. The ordinary and sorted dictionaries expose the
signed CLR field via `count_net8` and `set_count_net8`. `count` and iterator
lengths always reflect the actual tree. On a shared concurrent dictionary
`dispose` closes access through all references. Previously returned snapshots
remain usable.

```rust
use dbreeze::utils::{MultiKeyDictionary, multi_key::KeyPart};
fn main() -> dbreeze::Result<()> {
    let mut m = MultiKeyDictionary::<(i32, i32, i32), Option<String>>::new_net8()?;
    m.add((1, 2, 3), None);
    m.add((1, 2, 4), Some("b".into()));
    assert_eq!(m.get(&(1, 2, 3)), Some(&None));
    assert_eq!(m.get(&(1, 2, 9)), None);
    let prefix: [KeyPart; 2] = [Some(&1_i32), Some(&2_i32)];
    assert_eq!(m.get_by_key_start_net8(Some(&prefix))?.len(), 2);
    assert_eq!(m.remove_prefix_net8(Some(&prefix))?, 2);
    assert_eq!(m.count_net8(), 0);
    Ok(())
}
```

Use `add_net8` to model nullable tuple components. A rejected component
leaves insertion order intact. `iter_by_key_start_net8` validates the prefix
on its first step. The concurrent dictionary takes a snapshot at the call.

For replaceable CLR delegates pass a `Net8MultiKeyCodec` by reference.
Use `serialize_snapshot_net8` on a concurrent dictionary to run the 1.144
serializer after releasing the read lock. Keys and values must implement
Clone. Arc values keep shared payloads cheap. The existing borrowed
`serialize_net8` overload also supports non-Clone values and holds the lock.
Recursive access in that overload returns `LockError::Recursion`.
All decoders build a private tree. A missing sequence or a failed row
preserves the live tree. Successful enumeration publishes the replacement.

```rust
use dbreeze::utils::{MultiKeyDictionary, Net8MultiKeyCodec};
use std::sync::Arc;
fn main() -> dbreeze::Result<()> {
    let mut m = MultiKeyDictionary::<(i32, i32), u8>::new_net8()?;
    m.add_net8((Some(3), Some(4)), 5)?;
    let mut codec = Net8MultiKeyCodec::default();
    assert_eq!(m.serialize_net8(&codec)?, None);
    codec.byte_array_serializator = Some(Arc::new(|rows| {
        Ok(Some(rows.iter().map(|(_, v)| *v).collect()))
    }));
    assert_eq!(m.serialize_net8(&codec)?, Some(vec![5]));
    codec.byte_array_de_serializator = Some(Arc::new(|data| {
        assert!(data.is_none());
        Ok(Some(Box::new(std::iter::once(Ok(((8, 9), 10))))))
    }));
    m.deserialize_using_net8(None, &codec)?;
    assert_eq!(m.get(&(8, 9)), Some(&10));
    assert_eq!(m.get(&(3, 4)), None);
    Ok(())
}
```

Use `new_net8` for tuples of 2 to 16 components. Use `new` for a Rust
one-tuple. An overlong prefix yields no rows. Removing an overlong or
null prefix fails even on an empty dictionary. Removing `()` is a no-op.

```rust
use dbreeze::utils::{MultiKeyConcurrentSortedDictionary, Net8MultiKeyCodec};
use std::sync::Arc;
fn main() -> dbreeze::Result<()> {
    let map = Arc::new(MultiKeyConcurrentSortedDictionary::<(i32, i32), u8>::new_net8()?);
    map.add((1, 2), 3)?;
    let writer = map.clone();
    let codec = Net8MultiKeyCodec {
        byte_array_serializator: Some(Arc::new(move |rows| {
            writer.add((1, 4), 5)?;
            Ok(Some(rows.iter().map(|(_, v)| *v).collect()))
        })),
        ..Default::default()
    };
    assert_eq!(map.serialize_snapshot_net8(&codec)?, Some(vec![3]));
    assert_eq!(map.count()?, 2);
    Ok(())
}
```


## Composite data

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    {
        let mut top = tx.insert_table("orders", 42_i32, 0)?;
        let mut lines = top.get_table("items", 1)?;
        lines.insert(1_i32, "tea")?;
    }
    tx.commit()?;
    assert_eq!(tx.verify_table("orders")?, 1);
    let top = tx.select_table_committed("orders", 42_i32, 0)?;
    let row = top.get_table("items", 1)?.select_row::<_, String>(1_i32)?;
    assert!(!row.is_value_loaded());
    assert_eq!(row.value_bytes()?, Some(b"tea".as_slice()));
    assert!(row.is_value_loaded());
    Ok(())
}
```

- Dynamic and fixed data blocks use 16-byte addresses. Pass the original
  fixed address back when updating via `insert_data_block_with_fixed_address`.
- Use `insert_table(table, master, slot)` for nested writes. Drop the handle
  before commit. Use `select_table` for reads. Slot numbers start at zero.
  Descend with `get_table(key, slot)` on a nested view or `row.get_table(slot)`.
  Use `select_table_committed` to skip pending changes, including in descendants.
  A nested view obtained from a transaction also supports `committed()`.
  To preserve the opening version, select the parent with `select_snapshot`
  or call `pin_snapshot()` on the nested view.
  Use `select::<V>(key)` for the optional value or `select_row::<K,V>(key)`
  for presence checks and direct links. Rows can read blocks and objects
  with `get_data_block`, `get_data_block_with_fixed_address` and `object_get`.
- For dictionary and hash-set methods pass None for a whole table, or
  Some((encoded_master_key, slot)) for a nested collection. Replace mode
  removes absent keys and may reuse links for equal-length updates.
  An empty collection alone leaves a missing top-level table absent.
  A nested table accepts the collection directly. Use get_table first
  for another level. As in 1.144, `NestedTable::insert_part`,
  `insert_part_with_status` and `Transaction::insert_part` report
  `was_updated = true` when the key already existed.
- Use `objects::ObjectIndex::new` with a nonzero index number. Pass one
  primary index and all desired secondary indexes to `object_insert`.
  Secondary keys include the primary suffix by default. Read the resulting
  BlockAddress from the index and call `object_get_by_fixed_address`.
- Use `engine.resources()` for small independently committed resources.
  Use `engine.scheme()` or `Scheme::new(&engine)` to access the shared schema.

### Independent schema lifetime

Use `Scheme::new_net8(Some(&engine))` only to reproduce the standalone
CLR constructor. A second memory schema starts empty. A live local disk
engine already owns the schema lock. With RemoteInstance the new handle
opens its own schema view. Avoid concurrent changes through two views.
`dispose` releases this handle and is idempotent. The shared schema
returned by `engine.scheme()` remains available.

The methods ending in `_net8` on Scheme take optional UTF-16 names.
A missing table has an empty path. A null prefix lists all tables.
Keep table names valid in XML for transaction journal entries.

```rust
use dbreeze::{DBreezeEngine, Result, Scheme};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("users", 1, "Alice")?;
        tx.commit()?;
    }
    let mut second = Scheme::new_net8(Some(&db))?;
    assert!(!second.if_user_table_exists("users")?);
    second.dispose();
    assert_eq!(db.scheme().get_user_table_names_starting_with_net8(None)?, ["users"]);
    Ok(())
}
```

### CLR block references

Use `insert_data_block_net8` or `select_data_block_net8` for raw CLR byte
arrays on a transaction or nested table. Save the returned address after
each dynamic update. Read a fixed link through the same table with
`select_data_block_with_fixed_address_net8::<T>`. A missing typed value
follows CLR defaults. Request `Option<i32>` to retain absence.

To allocate a fixed link, pass `None`, an empty slice, 16 zero bytes or
a null descriptor with zero offset and capacity. Keep the returned link.
A nonempty array of any other size than 16 fails on write and reads as
missing. A nonzero address must fit the table pointer width. The capacity
must fit a signed 32-bit integer. The used length must fit the capacity
or equal the null marker 0x80000000. Only use links from the same table.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let link = tx.insert_data_block_with_fixed_address_net8("s", None, Some(7_i32))?;
    tx.commit()?;
    let updated = tx.insert_data_block_with_fixed_address_net8("s", Some(&link), None::<i32>)?;
    assert_eq!(link, updated);
    assert_eq!(tx.select_data_block_with_fixed_address_net8::<Option<i32>>("s", Some(&link))?, None);
    tx.rollback();
    assert_eq!(tx.select_data_block_with_fixed_address_net8::<Option<i32>>("s", Some(&link))?, Some(7));
    Ok(())
}
```

### Nullable blocks

Use the nullable methods to distinguish null from a zero-length payload.
When changing a dynamic block, always store its returned address. Reusing
an allocation can still change its length field. For a fixed block the
outer address stays stable. You can read either kind of block from a row
by giving the byte offset of its address.

```rust
use dbreeze::{BlockAddress, DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    let first = t.insert_nullable_data_block("notes", None, Some(b"123456"))?;
    let link = t.insert_nullable_data_block_with_fixed_address("notes", None, None)?;
    t.insert("notes", 1, [first, link].concat())?;
    t.commit()?;

    let missing = t.insert_nullable_data_block("notes", Some(first), None)?;
    assert_eq!(t.select_nullable_data_block("notes", missing)?, None);
    let next = t.insert_nullable_data_block("notes", Some(missing), Some(b"abc"))?;
    assert_eq!(&first[..12], &next[..12]);
    let same = t.insert_nullable_data_block_with_fixed_address("notes", Some(link), Some(b"x"))?;
    assert_eq!(same, link);
    t.insert("notes", 1, [next, link].concat())?;
    {
        let mut sub = t.insert_table("notes", 2, 0)?;
        let p = sub.insert_nullable_data_block(None, Some(&[]))?;
        sub.insert(3, p)?;
    }
    t.commit()?;
    let row = t.select::<_, Vec<u8>>("notes", 1)?;
    assert_eq!(row.get_data_block(0)?.as_deref(), Some(&b"abc"[..]));
    assert_eq!(row.get_data_block_with_fixed_address::<String>(16)?.as_deref(), Some("x"));
    let sub = t.select_table("notes", 2, 0)?;
    let p = sub.select::<BlockAddress>(3)?.unwrap();
    assert_eq!(sub.select_nullable_data_block(p)?, Some(vec![]));
    Ok(())
}
```

When overwrites are allowed, replacing a reserved block with an empty
slice keeps the offset and capacity on disk, in memory and on remote
storage. Its new descriptor reads as an empty value. A null value can
also retain the allocation. Previous descriptors may still expose the
old bytes.

`technical_set_table_overwrite_is_not_allowed` applies to the current
writer across commit and rollback. An ordinary physical replacement keeps
the destination writer's restriction. The incoming file carries no such
setting. Each nested table has its own switch.
Dropping the writer clears the restriction, even with a retained child.
A speed update of an object also enables this mode for its table.

**Address reuse.** The setting relocates full and partial row updates,
including extensions within reserved space. The previous address still
reads the original bytes. A fixed block keeps its outer link.

```rust
use dbreeze::DBreezeEngine;
let db = DBreezeEngine::memory()?;
let mut tx = db.get_transaction()?;
let old = tx.insert("t", 3, "abcd")?.pointer;
tx.commit()?;
tx.technical_set_table_overwrite_is_not_allowed("t")?;
let changed = tx.insert_part("t", 3, "B", 1)?;
assert!(changed.was_updated);
assert_ne!(changed.pointer, old);
tx.commit()?;
assert_eq!(tx.select_direct::<i32, String>("t", old)?.value()?.as_deref(), Some("abcd"));
assert_eq!(tx.select::<_, String>("t", 3)?.value()?.as_deref(), Some("aBcd"));
assert_ne!(tx.insert("t", 3, "aBCd")?.pointer, changed.pointer);
tx.rollback();
# Ok::<(), std::io::Error>(())
```

### Explicit nested handle lifetime

The native nested writer borrows the transaction. Releasing the borrow
normally keeps the overwrite setting cached. Call `close_table()` to
end the handle explicitly. Use `into_handle()` to retain the .NET
handle lifetime across a commit or rollback. The returned
`Net8NestedHandle` retains only the overwrite policy. It cannot read
or write data. A retained descendant keeps the policies of all its
ancestors alive even after the parents close. Closing or dropping the
last retained handle releases its restrictions. A detached handle for
a replaced record cannot affect a new slot under the same key.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut child = tx.insert_table("records", 1, 0)?;
    let address = child.insert_or_skip(7, 10_i32, false)?.pointer;
    child.technical_set_table_overwrite_is_not_allowed();
    let retained = child.into_handle();
    tx.commit()?;
    let changed = tx.insert_table("records", 1, 0)?
        .insert_or_skip(7, 20_i32, false)?;
    assert_ne!(changed.pointer, address);
    tx.rollback();
    retained.close_table();
    let updated = tx.insert_table("records", 1, 0)?
        .insert_or_skip(7, 30_i32, false)?;
    assert_eq!(updated.pointer, address);
    tx.commit()
}
```

A read view on an existing slot rejects attempts to change the policy.
It can retain the slot during the transaction with
`into_handle()?`. This returns None when no slot is associated with
the view. With `select_table_net8`, a missing main table bypasses key
conversion and uses lazy loading. The first level of an existing
table inherits the transaction setting. Deeper views default to lazy.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.values_lazy_loading_is_on = false;
    assert!(tx.select_table_net8("t", "p", 0)?.values_lazy_loading_is_on);
    tx.insert_table("t", "p", 0)?.insert(1, 10)?;
    tx.commit()?;
    let view = tx.select_table_net8("t", "p", 0)?;
    assert!(!view.values_lazy_loading_is_on);
    assert!(view.technical_set_table_overwrite_is_not_allowed().is_err());
    let handle = view.into_handle()?.unwrap();
    tx.insert_table("t", "p", 0)?.insert(1, 20)?;
    tx.commit()?;
    handle.close_table();
    Ok(())
}
```

Writable `insert_table`, `get_table` and their `_net8` counterparts
validate the slot before converting the key. A null result or a key
longer than 65,535 encoded bytes fails before opening a writer.
Earlier edits remain available for commit or rollback. Empty keys
are valid. A parent holding a null value may acquire a root on write.
On read a null key returns an absent child. For older databases use
`NestedRead::validate` to check the count and handle iterator errors.

`min` and `max` retain the selected version in both kinds of table.
Nested `select_direct` and `select_direct_net8` honor the nested handle's
`values_lazy_loading_is_on`. With eager loading the selected bytes survive
a later commit. Call `pin_snapshot()` on a lazy row to retain its version.
An empty key remains an empty byte array, including at the end of the file.

### CLR byte-array links

Use `select_direct` for the eight-byte pointer returned by an insert.
For an existing CLR link with leading zeroes removed or added, call
`select_direct_net8` on a transaction or nested table. `None` represents
a missing result, including a null, empty or zero link, an offset below 64,
more than eight significant bytes or an offset above `i64::MAX`. The result
owns an eight-byte address. Both APIs require a trusted link from the same
physical table. They bypass index traversal and cannot prove key ownership.
A complete key and incomplete value cause `FieldError::InvalidOperation`
at lookup or, for a lazy nested row, on each full value read. An explicit
partial read can still return the available prefix.

### Historical direct reads on disposable 1.143 fixtures

Only `select_direct_replay_net8` reproduces the previous behavior below.
Never use replay results to recover or change application data. In 1.143
the CLR folds excess significant bytes into the offset. It can report a hit inside the 64-byte
header. The returned bytes may be part of the database signature.
In memory the adapter reconstructs the committed count, signature
and padding starting at byte 7. Offsets 1 through 6 depend on the node
address. The adapter can replay consecutive batches of inserted records,
including one nested table in slot zero. Since 0.117.0 the single nested
root can also occupy a later slot when all preceding slots are zero.
For multiple first-level slots in one parent, the adapter can replay
interleaved inserts, replacements, removals, clears and reinsertion.
It preserves previous committed headers when the parent grows. Tests
cover two and three siblings, including the same key in different slots,
empty roots after a clear and independent overwrite restrictions. A
rewrite in place can affect which branch moves if overwrites are disabled
later in the same batch.
The value at offset 1 can end inside the parent. For example, with
a parent node at address 152 and one parent key, the decoded length
is 38,912 bytes. The returned slice can be shorter at end of file.
The parent and child see the same reconstructed bytes. A zero link
returns no row for the child. The parent can report an out-of-range
error if the span following its root is too short. A split can use
a source up to 8 MiB. A single shared prefix can span 65,534 bytes,
including two keys of the maximum 65,535-byte length. The temporary
tree allows one root plus one additional node per two source bytes
after the header, counting at most the first MiB of the source.
The view borrows records of at least 4,096 bytes from the snapshot.
For sources over 1 MiB, copied bytes and generated nodes together
with the header must fit in 1 MiB. The directory can describe up to
149,787 records, including earlier versions. A partial read can span
borrowed pages and generated nodes without loading the complete value.
Reconstruction skips intermediate native nodes between records.
Since 0.111.0 each snapshot records its own lengths for the batch
boundaries and relocated record addresses. A later commit can fill a
vacant slot without extending an older snapshot's visible history.
An abandoned draft cannot change which addresses a retry will replay.
Version 0.94.0 removes the separate 4,096-row limit. The directory
borrows current keys from the captured snapshot. Each distinct record
must fit in the source with its own header of at least seven bytes.
These bounds apply only to the temporary reconstruction.
Regular links returned by the table remain usable on larger tables.
Since 0.69.0 a memory table can replay insert batches with overwrites
disabled on the main table. Set the policy before the first insert in
the batch. The setting persists on the open table. In this mode a saved
node moves to the end and keeps at least its prior slot count.
Since 0.72.0 the CLR reader also tracks a separate policy for each
batch of a single nested table in slot zero. Call
`technical_set_table_overwrite_is_not_allowed` on the nested writer
before the first insert and `close_table` before committing its parent
to match disposal of a CLR nested handle. The next batch can enable
overwrites again. Switching modes within a batch remains unverified.
When an in-place update converts a record to protocol 1, replay uses
the full capacity of the reservation. A header probe can include bytes
left after the value shrank. Use the row value to read only current data.
Since 0.77.0 replay also handles growing values, forced relocation and
multiple replacements of the same key in one batch. Since 0.117.0 the
engine tracks up to 65,534 boundaries between 65,535 batches. It seals
full blocks of 256 boundaries and stores a constant stride when possible.
Empty commits consume no boundary. Since 0.103.0 it tracks up to
8,192 displaced addresses in groups of 32. The limits are independent.
Since 0.89.0 up to 256 individual removals can be
replayed separately. A key can be reinserted in the same batch or after
a commit containing only removals. The old bytes remain at their previous
address. Look up the key again to get the new link. Since 0.93.0 the
explicit CLR reader also reconstructs an empty generation after individual
removals of every key, including a single nested table in slot zero.
An empty index can still have readable records at previously issued links.
Since 0.100.0 the CLR reader can also reconstruct a committed
`remove_all_keys` and a later refill in MEMORY. A clear detaches
descendants and retains the root reservation. Since 0.101.0 each
nonempty clear counts as one removal entry.
Since 0.102.0 a series of individual deletions in the same commit
can also occupy one entry. Both record addresses and tail positions
must change at constant strides. The reader can replay several thousand
regular deletions, including reverse order. A stride change, a new
batch or a clear starts another entry. In 0.117.0 the history shares
completed blocks of 256 entries across snapshots. The replay directory
can hold up to 149,787 records, counting live and historical versions.
The reader reconstructs the old records on demand from a plain table's
record headers or a detached nested root. Interleaved opaque data blocks
prevent this reconstruction for a plain table. A cleared table still
supports lookups by old record links.
Reconstruction can fail after rollback with appended bytes, with deeper
nesting or when a history limit is reached. A sibling directory retains
up to 149,787 registrations of modified slots across batches and the
same number of in-place edits. The regular reader
rejects header offsets. Keep direct links from the same table and version.
A zero link can cause an error because the CLR reads the root first.
For a truncated value whose complete key fits in the initial 111-byte
probe, a transaction using the read root can return the available bytes.
An exact write reservation makes the same call fail with
`FieldError::ArgumentOutOfRange`. A wildcard alone only controls locking.
Once the transaction opens the matching table for writing it uses the
write root through subsequent commits and rollbacks. Drop the transaction
to release the reservation.
In memory the outcome can depend on earlier writes, including a rolled
back append. Never use a zero link to check whether the table is empty.
For a link past the end, `FieldError::from_io` reports `InvalidOperation`
on a transaction and `IndexOutOfRange` on a nested table. Both return
`Overflow` if the folded address exceeds the signed 64-bit range.
The replay adapters can return a short payload when the committed
record ends early. A nested lookup can report a hit and then fail on the
first value access. Use the strict native reader for regular application
code.

### Reading a shortened link with the current API

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let link = tx.insert("cities", 7_i32, "Rome")?.pointer;
    tx.commit()?;
    let found = tx.select_direct_net8::<i32, String>("cities", Some(&link[3..]))?.unwrap();
    assert_eq!(found.link_to_value.as_ref(), &link);
    assert_eq!(found.row.link_to_value(), Some(link));
    assert_eq!(found.row.key, 7);
    assert_eq!(found.row.value()?.as_deref(), Some("Rome"));
    assert!(tx.select_direct_net8::<i32, String>("cities", Some(&[8]))?.is_none());
    Ok(())
}
```

### Typed CLR rows over a raw trie

For Release diagnostics, `row.print_out_net8(None)` on a transaction row
keeps deferred values unloaded. A debug Rust library writes the key and
cached bytes to stderr. Neither build decodes the value for this call.

For the public .NET row constructor, use `Net8DirectRow` with a raw row
or None. The typed key and existence are captured immediately. The first
full read stores the bytes on the raw row before conversion. A failed
conversion still leaves them available to `value_bytes`. The table name
uses optional UTF-16 units. The tree borrow supplies the owning table.
To reproduce construction before the CLR has initialized its converters,
use `from_raw_with_registry`. It captures the key with the supplied codecs.
Use `value_with_registry` to apply current codecs to the cached bytes.

```rust
use dbreeze::{Configuration, Result, liana_trie::{LTrie, Net8DirectRow},
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let mut t = LTrie::new(StorageLayer::new(
        "raw", TrieSettings::default(), Configuration::default())?)?;
    t.add(&[1], Some(b"Ada"), false)?;
    t.commit()?;
    let raw = t.get_key(&[1], true, true)?.into_net8();
    let mut row = Net8DirectRow::<u8, String>::from_raw(Some(raw), true)?;
    assert_eq!(*row.key(), 1);
    row.print_out(None);
    assert!(!row.raw().unwrap().value_is_read_out);
    assert_eq!(row.get_value_from(1)?, Some(b"da".to_vec()));
    assert_eq!(row.value()?.as_deref(), Some("Ada"));
    assert!(row.raw().unwrap().value_is_read_out);
    use dbreeze::data_types::{Net8CustomSerializator, Net8DataTypesConvertor};
    let mut registry = Net8DataTypesConvertor::default();
    let codec = Net8CustomSerializator::default();
    registry.initialize()?;
    let mut typed = Net8DirectRow::<u8, Vec<u8>>::from_raw_with_registry(
        row.into_raw(), true, &registry, &codec)?;
    assert_eq!(typed.value_with_registry(&registry, &codec)?, Some(b"Ada".to_vec()));
    Ok(())
}
```

Use block accessors only on values containing a valid address in this
tree. `get_data_block` follows a dynamic address. For the two-hop fixed
layout use `get_data_block_with_fixed_address::<T>`. `object_get::<T>`
loads field zero from the object dictionary. `get_table` returns None
for a missing child.

Each slot occupies 64 bytes. The entire slot must fit in the signed
parent value length. Indices above 33,554,430 give an absent child on
read and an out-of-range error on write, including the `_net8` methods.
Use low indices to avoid allocating large parent values.
Only use `insert_table_replay_net8` on a transaction or raw trie and
`NestedTable::get_table_replay_net8` on disposable 1.143 test files.
Legacy arithmetic can redirect a write to another slot. A null key
can reset the draft or leave an inconsistent count in a nested root.

## Nested reads across commits

Opening a nested table reads its 64-byte slot. Point queries and bounded
scans descend into the requested branches. A full `validate()?` checks the
reachable nodes and row count for this slot. Validate deeper slots separately.
Use `try_count()?` to propagate storage errors. The convenience `count()`
falls back to the opening count if refreshing the handle fails.

When `change_key` replaces a parent, an open source slot follows the
move. A live reader of the overwritten destination gets
`FieldError::InvalidOperation` after commit. This also applies to a
source slot first opened during the pending move. Reopen using the
destination key. Rollback keeps both original bindings. In Rust, finish
the mutable child borrow before renaming its parent. Use `into_handle()`
to retain the slot's lifetime and reopen the child to write through it.

After a commit that deletes, clears or fully replaces a parent, live
readers of its old slots and descendants return
`FieldError::InvalidOperation` from fallible reads, including
`try_count()`. Reopen the slot by key to access the new parent.
During a pending removal, a reader sees the previous committed state.
Rollback preserves the original binding. Extending an existing parent
with another slot keeps the earlier slots live. Two exceptional 1.144
cases affect a late first reader during full replacement or repeated
removal. Rust preserves the committed view and rejects detached slots.
See V1-002 and V1-003 in the project audit.

For a consistent view, pin it on opening. Descendants and lazy rows inherit
the pinned version. After a concurrent commit, an existing key-based handle
refreshes the slot and discards its previous search path on the next point
lookup. A fresh scan reads the published keys too. A separate commit can
occur between two calls. A live slot opened from a current primary row
follows later moves. Opening a slot from an old row address *after* a
move can expose an older count together with updated child nodes. The
reference cache's eviction order and epoch numbers are process-specific.

Use `view.point_cache_usage()?` to sample shared node lookups for this
root. It excludes the last search path, scans and the engine page cache.
`nodes` counts both provisional and admitted entries, with a combined
limit of 4096 per cache. Provisional nodes can only serve the same table
version. Opening a new version resets the counters on first point access.
A pinned view has a separate cache.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert_table("orders", 7, 0)?.get_table("items", 1)?.insert(1, "tea")?;
        tx.commit()?;
    }
    let reader = db.get_transaction()?;
    let pinned = reader.select_table("orders", 7, 0)?.pin_snapshot();
    let writer = std::thread::scope(|s| {
        s.spawn(|| -> Result<()> {
            let mut tx = db.get_transaction()?;
            tx.insert_table("orders", 7, 0)?.get_table("items", 1)?.insert(2, "rye")?;
            tx.commit()
        }).join().unwrap()
    });
    writer?;
    assert_eq!(pinned.get_table("items", 1)?.try_count()?, 1);
    let current = reader.select_table("orders", 7, 0)?.get_table("items", 1)?;
    current.validate()?;
    assert_eq!(current.try_count()?, 2);
    assert_eq!(current.select::<String>(2)?.as_deref(), Some("rye"));
    let stats = current.point_cache_usage()?;
    assert!(stats.decodes > 0 && stats.nodes <= 4096);
    Ok(())
}
```

## Table maintenance and collection updates

With an active scheme, `delete_table_net8(None)` reports
`SchemeDeleteTable` with an `ArgumentNull` cause in 1.147. An empty UTF-16
slice represents an empty name and follows normal lookup. On a disposed
scheme, deletion returns immediately.

**Calling `rename_table` replaces an existing destination and deletes its data.**
Choose `rename_table_if_absent` to reject a collision with AlreadyExists.
An absent source or identical names leave the schema unchanged. Finish the
transaction before maintaining a table it has used. Commit and rollback
keep the transaction alive. Deleting a table in use or replacing a busy
destination returns `WouldBlock`, even from a different thread. A rename
may wait for users of the source only when the caller has no active
transaction. Otherwise a busy source also returns `WouldBlock`.
Check the inner cause for the busy name. Release the users and retry
only if the operation is still intended.

```rust
use dbreeze::{DBreezeEngine, Result, Scheme};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert_dictionary("draft", None, [(1, "one"), (2, "two")], false)?;
        tx.commit()?;
        tx.insert_dictionary("draft", None, [(2, "TWO"), (3, "new")], true)?;
        tx.commit()?;
    }
    let schema = Scheme::new(&db);
    schema.rename_table_if_absent("draft", "published")?;
    assert_eq!(schema.get_user_table_names_starting_with("pub")?, ["published"]);
    assert!(schema.get_physical_table_path("published")?.is_none());
    let tx = db.get_transaction()?;
    let map = tx.select_dictionary::<i32, String>("published", None)?;
    assert_eq!(map.len(), 2);
    assert_eq!(map[&2].as_deref(), Some("TWO"));
    Ok(())
}
```

### Top-level and nested collections

Pass `None` for a top-level collection and `Some((&encoded_key, slot))`
for a nested one. Encode the parent key with its original DBreeze type.
Reserve both tables when saving a global dictionary and a user's set together.

```rust
use dbreeze::{DBreezeEngine, Key, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let user = 42_i64.encode_key()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["global-roles", "users"])?;
    tx.insert_dictionary("global-roles", None, [(1, "admin"), (2, "reader")], true)?;
    tx.insert_hash_set("users", Some((&user, 0)), [10, 20], true)?;
    tx.commit()?;
    let roles = tx.select_dictionary::<i32, String>("global-roles", None)?;
    assert_eq!(roles[&2].as_deref(), Some("reader"));
    let flags = tx.select_hash_set::<i32>("users", Some((&user, 0)))?;
    assert_eq!(flags, [10, 20].into());
    Ok(())
}
```

For a set use `insert_hash_set` and `select_hash_set`. A final true
argument on either collection write requests replacement. Entries
absent from the input are removed first, then the input is written in
iteration order. Equal CLR byte arrays can have distinct object identities.
Replacing a collection of nonempty byte-array keys can invalidate old
links even when the new value fits. An empty slice represents the shared
empty array. Use `data_types::Net8ArrayKey(&[])` for a new empty CLR array.
Use `insert_dictionary_net8` with `Net8DictionaryComparer::Custom` if
the caller already deduplicated keys using a custom CLR comparer.

The CLR collection readers apply type defaults to null payloads.
`select_dictionary_net8` checks for null and duplicate decoded keys.
A terminal empty key with no value remains an empty key even at the
end of the file. Replacement removes it when it is absent from the
incoming collection. The first nested level inherits lazy loading
from the transaction. A further `get_table` starts with lazy loading on.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert_hash_set("users", None, [7_i32, 9_i32], true)?;
    tx.commit()?;
    let ids = tx.select_hash_set_net8::<i32>("users", None)?;
    assert_eq!(ids, [7, 9].into());
    let counts = tx.select_dictionary_net8::<i32, i32>("users", None)?;
    assert_eq!(counts[&7], 0);
    let raw = tx.select_dictionary::<i32, i32>("users", None)?;
    assert_eq!(raw[&7], None);
    Ok(())
}
```

### Table placement

`get_table_path_from_table_name` returns `None` for an unregistered
table. The CLR adapter and .NET return an empty path in that case.
After registration a memory override reports `MEMORY`. Default memory
storage can report a numeric name, optionally under the configured
`memory_folder_hint`. Use `get_physical_table_path` to distinguish a
file from a memory route. A remote path belongs to the remote store.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::with_config(Configuration {
        alternative_locations: vec![("mem_*".into(), None)],
        ..Default::default()
    })?;
    let scheme = db.scheme();
    assert_eq!(scheme.get_table_path_from_table_name("mem_sessions")?, None);
    {
        let mut tx = db.get_transaction()?;
        tx.insert("mem_sessions", 1, "active")?;
        tx.commit()?;
    }
    assert_eq!(scheme.get_table_path_from_table_name("mem_sessions")?, Some("MEMORY".into()));
    assert_eq!(scheme.get_physical_table_path("mem_sessions")?, None);
    Ok(())
}
```

`Scheme::try_get_table_number` reads the registration without opening the
table or evaluating placement rules. The number belongs to this schema.
A missing registration yields `Ok(None)`. An invalid name or a damaged
schema entry returns an error.

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let scheme = db.scheme();
    assert_eq!(scheme.try_get_table_number("orders")?, None);
    {
        let mut tx = db.get_transaction()?;
        tx.insert("orders", 1_i32, "received")?;
        tx.commit()?;
    }
    let number = scheme.try_get_table_number("orders")?.unwrap();
    scheme.rename_table("orders", "history")?;
    assert_eq!(scheme.try_get_table_number("history")?, Some(number));
    assert!(scheme.get_physical_table_path("history")?.is_none());
    Ok(())
}
```

### Table replacement

`restore_table_from_the_other_file` is immediate local maintenance.
It consumes the source files and survives rollback. Choose
`TableSource::File` for a closed external table and ensure that only
the maintenance transaction is active. For a registered donor in
the same database use `TableSource::Table` and synchronize both names.
As of 0.108.0 other sessions can keep reading and writing unrelated tables.
If another reader holds either name, the transfer returns `WouldBlock`.
Release the reader's transaction before retrying. Commit and rollback
alone retain its registration.

An internal transfer leaves the donor name registered with no source rows.
Pending writes to either participant, including nested edits, changes to
blocks, buffered sorter operations and pending WABI work, prevent a
transfer. A missing-key removal, a skipped update or an overwrite policy
change alone allows the transfer. Rewriting the same value still counts
as an edit. Finish pending edits before a planned transfer. A commit or rollback
retains the writer's overwrite policy on the destination until release.
After the transfer, use links obtained from the incoming table.

Keep the consumed name off all write paths until you intend to create
another table. Even a failed key lookup during removal can create an empty
table under that name. A subsequent successful restore from this empty
table removes all destination rows permanently.

A writer can join the next group commit after an earlier commit or
rollback in the same transaction. An unchanged participant keeps its
place in the group journal. The engine skips rewriting its rows, rollback
log and marker. Reserving a name alone does not open a write participant.

The nullable CLR overload is `restore_table_from_the_other_file_net8`.
Pass true for a donor table name, false for a file path. Both forms use
the replacement root immediately, including counts, point reads and
subsequent inserts. A memory participant returns `Unsupported`. A missing
donor name, a missing data file or a zero-byte data file returns
`NotFound` before ordinary initialization. A valid donor with zero rows
replaces all target rows, even if the caller then rolls back.
Finish pending edits on both tables first. An independent application log can have pending
writes. Its commit or rollback does not control the physical transfer.

The donor name stays registered. Within this engine, reads return an
empty table without recreating files. Writing to it requires all three
paths to be free. After a restart a strict registered open rejects missing
table files on access. An ordinary open may initialize them. Keep separate
directories for independent databases and retire the donor name after the
maintenance transaction closes. Retain a verified backup before maintenance.

Use the registered table name for an internal source. Passing its numeric
path as an external file fails. A previously unopened internal donor
completes a validated pending rollback before the destination is opened.
An external donor with a pending rollback, a shared file identity
or a cross-volume transfer may require space for one full copy near the
destination. An active incremental backup receives the whole committed
image. If publication succeeded but archive finalization or cleanup
failed, inspect the destination before doing anything else. Never retry
blindly. Start a new backup chain from a full snapshot if the archive
is incomplete.

For application-level tracking, reserve the log and both table names in
one transaction. Write and commit `Started`, perform the transfer, then
write and commit `Done`. After a crash, `Started` can accompany either
version of the destination. Check the actual data.

For example, reserve key 0 for a unique non-reused batch ID stored with
the application rows. The caller knows the expected ID independently.
Check the destination first. Verify the donor under the same reservations
and fail before replacing anything if its marker is missing or different.
Validate any application-specific counts or checksums here as well.

```rust
use dbreeze::DBreezeEngine;
fn replace(db: &DBreezeEngine, batch: u64) -> dbreeze::Result<bool> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["records", "donor"])?;
    if tx.select::<_, u64>("records", 0_i32)?.value()? == Some(batch) {
        return Ok(false); // This batch is already present.
    }
    if tx.select::<_, u64>("donor", 0_i32)?.value()? != Some(batch) {
        return Err(std::io::Error::other("unexpected or missing donor batch"));
    }
    tx.restore_table_from_the_other_file_net8(Some("records"), Some("donor"), true)?;
    tx.verify_table("records")?;
    Ok(true)
}
# fn main() -> dbreeze::Result<()> {
# let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
# let db = DBreezeEngine::open(format!(".artifacts/test/restore-batch-{}-{id}", std::process::id()))?;
# {
#     let mut tx = db.get_transaction()?;
#     tx.synchronize_tables(&["records", "donor"])?;
#     tx.insert("records", 0_i32, 41_u64)?;
#     tx.insert("donor", 0_i32, 42_u64)?;
#     tx.insert("donor", 1_i32, "payload")?;
#     tx.commit()?;
# }
# assert!(replace(&db, 43).is_err());
# assert!(replace(&db, 42)?);
# assert!(!replace(&db, 42)?);
# let tx = db.get_transaction()?;
# assert_eq!(tx.select::<_, String>("records", 1_i32)?.value()?.as_deref(), Some("payload"));
# Ok(())
# }
```

**Disposable copies only.** The historical DBreeze.Net8 1.143 operation
`restore_table_from_the_other_file_replay_net8` retains the previous
write root. It can replace the destination with an empty file when
an internal donor is missing. A later write can discard restored rows
or leave the count inconsistent with the reachable keys. Rollback
cannot undo a completed transfer. Use `verify_table` to detect a count
mismatch. Also check the expected rows, since a smaller consistent
tree can still have lost data. For keys with a common prefix a stale
branch may retain the old labels even when the new leaf records have
different keys. In .NET a full scan can then return rows missed by
point lookups. The Rust verifier rejects this malformed index.

The cached path follows write operations. An in-place update,
`insert_part`, or even `insert_or_skip` on an existing key with
`dont_update` set to true can change which branch loses point access
after a later replay. A normal `select` leaves the path unchanged.
An explicit `rollback_net8()` after the update clears the cached path.

The explicit replay also handles repeated replacement of the same
destination. Between two replacements, an ordinary reader sees the
first donor's count. A transaction that has reserved the exact name
through `synchronize_tables` can see the original write count and
`StaleTableLinks` on a point lookup. A second replacement keeps that
write count even when the first donor had fewer rows.

**Use disposable copies only.** Replaying a replacement after an insert,
update or deletion in the destination can commit the old index over the
donor's data. The old buffered values are gone. A new leaf can even
reference its own node. With a shorter file the first `count` may report
an overlapping write. Reading the count again sees the donor's root.
After a real edit, rollback discards the pending index and keeps the
physical transfer. A skipped update or removal of a missing key leaves
the old write root in place. The normal replacement APIs reject pending
edits.

If the donor has pending edits, explicit replay consumes its previously
committed data. Both `commit()` and `rollback_net8()` can fail and disable
the engine. Use `tx.dispose_net8()` to observe a failure when disposing
directly. It consumes the transaction, releases reservations and
reports `TableNotOperableException`. Rust Drop releases the transaction
without reporting an error. Reopen the database and verify the actual
records before relying on them.

For diagnostics on a copy, open a fresh transaction and call
`tx.read_replaced_table_net8(name)?`. This pins a read-only
`Net8ReplacedTable`. Its `count()` reads the header. Its
`select_forward()` and `select_backward()` follow physical edges. Its
`min()` and `max()` return the first rows of these scans. For example,
when a stale index enumerates 4, 3, 5, the minimum returned by .NET is 4.
`select(key)` compares the complete stored key and can miss a row that
appears in a scan. The view tolerates a stale final edge even if the
remaining key suffix has grown, and a header count greater than the
number of reachable rows. The prefix before this edge must still match.
It never rewrites the file. Check the original data against a known
good backup before deciding how to recover.

The following probe builds a fresh database and reproduces the cached
write root case. Reopening the engine between the transfer and the
insert would instead retain all three keys.

```rust
use dbreeze::DBreezeEngine;

fn main() -> dbreeze::Result<()> {
    let root = std::path::Path::new(".artifacts");
    std::fs::create_dir_all(root)?;
    let dir = root.join(format!("restore-replay-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir)?;
    let db = DBreezeEngine::open(&dir)?;
    {
        let mut tx = db.get_transaction()?;
        tx.insert("t", 1_i32, 11_i32)?;
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.insert("donor", 2_i32, 22_i32)?;
        tx.insert("donor", 3_i32, 33_i32)?;
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["t", "donor"])?;
        tx.restore_table_from_the_other_file_replay_net8(Some("t"), Some("donor"), true)?;
    }
    {
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("t", 3)?.value()?, Some(33));
        tx.insert("t", 4_i32, 44_i32)?;
        tx.commit()?;
    }
    drop(db);
    let db = DBreezeEngine::open(&dir)?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.verify_table("t")?, 2);
    assert!(!tx.select::<i32, i32>("t", 3)?.exists());
    assert_eq!(tx.select::<i32, i32>("t", 4)?.value()?, Some(44));
    let view = tx.read_replaced_table_net8("t")?;
    assert_eq!(view.count(), 2);
    assert_eq!(view.select::<i32, i32>(2)?.value()?, Some(22));
    let keys = view.select_backward::<i32, i32>()
        .map(|r| r.map(|row| row.key))
        .collect::<dbreeze::Result<Vec<_>>>()?;
    assert_eq!(keys, [4, 2]);
    assert_eq!(view.min::<i32, i32>()?.unwrap().key, 2);
    assert_eq!(view.max::<i32, i32>()?.unwrap().key, 4);
    tx.dispose_net8()?;
    Ok(())
}
```

Use `tx.remove_all_keys(name)` for a logical clear that can be rolled back.
**`tx.remove_all_keys_with_recreation(name)` immediately destroys all rows,
nested roots and blocks, including the contents from earlier commits.**
This matches RemoveAllKeys with withFileRecreation set to true. Rollback
does not restore the old files. Drop readers first and discard all earlier
direct pointers and block addresses. The schema entry stays in place.

Both recreation methods refresh previously cached read roots, as in
DBreeze.Net8 1.144. Scoped reads see the empty table immediately. They
see new inserts after commit. Commit even when adding no rows if you
intend to rename the empty table over an existing table later.

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("temp", 1, 42)?;
    tx.commit()?;
    assert!(tx.select_with_read_visibility_scope::<i32, i32>("temp", 1)?.exists());
    tx.remove_all_keys_net8(Some("temp"), true)?;
    assert!(!tx.select_with_read_visibility_scope::<i32, i32>("temp", 1)?.exists());
    tx.insert("temp", 2, 17)?;
    assert!(tx.select::<i32, i32>("temp", 2)?.exists());
    assert!(!tx.select_with_read_visibility_scope::<i32, i32>("temp", 2)?.exists());
    tx.rollback_net8()?;
    assert_eq!(tx.count("temp")?, 0);
    Ok(())
}
```

## Hierarchical records

Use `data_structures::DataAsTree` for the DBreeze DataAsTree nested table
format. ID zero identifies the implicit root. The tree borrows the transaction
mutably. Drop the view or let its last use pass before committing.

```rust
use dbreeze::{DBreezeEngine, Result, data_structures::{DataAsTree, TreeNode}};
fn main() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let mut tree = DataAsTree::new("files", &mut tx, false);
    let parent = tree.add_node(0, TreeNode::new("Folder", None)?)?;
    tree.add_node(parent.node_id, TreeNode::new("Item", Some(vec![42]))?)?;
    tx.commit()?;
    let tree = DataAsTree::new("files", &mut tx, false);
    let children = tree.get_children(parent.node_id)?;
    assert_eq!(tree.get_content(&children[0])?, Some(vec![42]));
    assert_eq!(tree.get_nodes_by_name("ite")?.len(), 1);
    Ok(())
}
```

Name lookup uses the exact supplied prefix against a lowercase index.
Set `Configuration.text_casing` before opening the database. If the writer's
culture has changed, a rename or removal can scan for the original key on a
miss. A content-only edit preserves the order of duplicate names.

Use names of 1 through 256 UTF-8 bytes. Protocol 1 stores a 256-byte length as
zero. Retain both IDs on update. A loaded node holds a lazy block address.
Read it with `get_content` and assign `node_content` before renaming if the
content should survive. Both `remove(&node)` and `remove_node(parent_id, node_id)`
preserve descendants. The native tree rejects stale content descriptors.

### Sequences and .NET tree operations

`DataAsTree::add_nodes` batches index changes for a slice. An automatic ID
exceeds the counter and parent ID, skipping occupied keys. Explicit IDs can
advance the counter. Invalid input or exhausted IDs leave the valid prefix
available to commit. Roll back to discard it. Roll back on storage errors.

`Net8DataAsTree` ties a mutable root to one transaction. Pass None as the
receiver for root operations and a previously attached parent for child
operations. Use nodes only with their originating tree.

```rust
use dbreeze::{DBreezeEngine, Result, data_structures::{Net8DataAsTree, TreeNode}};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut tree = Net8DataAsTree::new("files", Some(&mut tx), false)?;
    let mut folder = TreeNode::new_net8(Some("Alpha"), None)?;
    let mut file = TreeNode::new("Beta", Some(vec![7]))?;
    tree.add_node(None, Some(&mut folder))?;
    tree.add_nodes(Some(&folder), [Some(&mut file)])?;
    assert_eq!(file.parent_node_id, folder.node_id);
    tx.commit()?;
    let view = Net8DataAsTree::new("files", Some(&mut tx), false)?;
    let parent = view.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
    let children = view.get_children(Some(&parent))?;
    assert_eq!(view.get_content(&children[0])?, Some(vec![7]));
    Ok(())
}
```

The first write is visible even if the first read found no nested tables.
`get_first_level_children_nodes_by_parent_id` reads the structure in ID order.
`Net8DataAsTree::get_content` reads the saved descriptor, so a node obtained
before a change of payload length can still yield its old bytes. Fetch a
fresh node for the current value.

`add_nodes_enumerable` opens the source once. For a fallible producer or a
write between yields use `try_add_nodes_with`. Each completed node and its ID
are visible before the next call. Returning `Ok(None)` ends the sequence.

```rust
use dbreeze::{DBreezeEngine, Result, data_structures::{Net8DataAsTree, TreeNode}};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut tree = Net8DataAsTree::new("files", Some(&mut tx), false)?;
    let mut names = ["first", "second"].into_iter();
    tree.try_add_nodes_with(None, |view| {
        if let Some(name) = names.next() {
            if name == "second" {
                assert_eq!(view.get_children(None)?[0].node_id, 1);
            }
            return Ok(Some(TreeNode::new(name, None)?));
        }
        Ok(None)
    })?;
    assert_eq!(tree.get_children(None)?.len(), 2);
    tx.commit()
}
```

## Ranked text and hybrid search

Use a separate search table for each profile. Keep existing WABI indexes intact. Add the dbreeze crate to a Rust 2024 application. The text_bm25 module ships in the same crate. Import Analyzer from dbreeze::text_bm25 when selecting a profile explicitly.

### Create or validate an index at startup

`text_bm25_create` establishes the definition. `text_bm25_insert` replaces one document. Each dedicated search table stores its own profile. One successful creation and commit is enough for the lifetime of that index. The engine can open before you decide to use search. Create during initialization, deployment or lazy setup before the first insert. Ordinary inserts and queries use the stored definition.

```rust,no_run
use dbreeze::{DBreezeEngine, Result};
use dbreeze::text_bm25::Definition;

fn main() -> Result<()> {
    let db = DBreezeEngine::open("notes-db")?;
    let index = "notes-bm25";
    {
        let mut setup = db.get_transaction()?;
        setup.text_bm25_create(index, &Definition::default())?;
        setup.commit()?;
    }
    Ok(())
}
```

The default definition `Definition::default()` uses one field named `body` and the built-in analyzer. The explicit equivalent is `Definition { analyzer: Analyzer::Unicode1, ..Default::default() }`.

### Write and search in ordinary transactions

Run the following program after the setup program, in the same working directory. Opening the engine again demonstrates persistence. In a long-running application, keep the engine open and reuse it.

```rust,no_run
use dbreeze::{DBreezeEngine, Result};
use dbreeze::text_bm25::{Document, Query};

fn main() -> Result<()> {
    let db = DBreezeEngine::open("notes-db")?;
    let index = "notes-bm25";
    {
        let mut tx = db.get_transaction()?;
        tx.text_bm25_insert(index, Document {
            id: 7,
            text: [("body".into(), "Café in München".into())].into(),
            ..Default::default()
        })?;
        tx.commit()?;
    }
    let read = db.get_transaction()?;
    let q = Query { text: "MÜNCHEN".into(), ..Default::default() };
    assert_eq!(read.text_bm25_search(index, &q)?.items[0].id, 7);
    Ok(())
}
```

- Calling Create again with the same definition validates the existing index. It keeps documents, pending work and the index revision. Calling it once per application startup is convenient on disk, but optional. Avoid calling it in the write loop because validation still reserves the table for writing.
- A disk index survives closing and reopening the engine. A new in-memory engine starts empty. Create the index again after discarding its table or starting a new in-memory database.
- A first insert into an uninitialized index fails with IndexNotReady. Creating and inserting in one transaction is also valid when initial data and the profile must commit together. Rolling that transaction back leaves the index uninitialized.
- A different field order, weight, analyzer or vector profile raises SchemaMismatch. Roll back the failed write. Use a fresh name and import from the original application rows to change a profile. Do not mix WABI, ordinary rows and ranked documents in one table.

### How Unicode1 creates searchable terms

BM25 ranks documents by the terms they contain. A tokenizer turns a field or query into an ordered sequence of terms. For “pump seal pump”, the term pump occurs twice. Those repetitions affect term frequency and document length. The query uses the same analysis so that a word entered at search time can match an indexed term.

Unicode1 is built in and selected by default. It requires no language pack, dictionary, plug-in or operating-system locale setting. Both engines use the same Unicode 17.0 character and case tables. The Python connector calls the Rust implementation. Supply Document.text and Query.text. Use `dbreeze::text_bm25::tokenize` to inspect the exact output.

```rust,no_run
let terms = dbreeze::text_bm25::tokenize("MÜNCHEN Straße Café C‑02");
println!("{}", terms.join(" / "));
```

A letter or a decimal digit starts a term. Combining marks stay with their base. A single dot, underscore or supported hyphen between groups stays inside a term. Other punctuation separates terms. There is no minimum word length beyond one base character.

The analyzer uses canonical normalization (NFC), full locale-independent Unicode case folding and NFC again. It maps U+2010, U+2011, U+2013 and U+2212 to the ASCII hyphen. Canonically equivalent spellings match. Accents remain significant. In particular café and cafe are distinct, as are ё and е.

| Input | Tokens in order |
|---|---|
| `MÜNCHEN Straße STRASSE` | `münchen, strasse, strasse` |
| `français CAFÉ cafe` | `français, café, cafe` |
| `Ёлка елка Київ` | `ёлка, елка, київ` |
| `C‑02 v1.2 a_b A--3` | `c-02, v1.2, a_b, a, 3` |
| `Σςσ ١٢٣ हिन्दी` | `σσσ, ١٢٣, हिन्दी` |
| `東京 北京大学` | `東京, 北京大学` |

Unicode1 recognizes characters across scripts. It does not infer a language, remove stop words, stem inflections or split compounds. Pump and pumps remain different terms. A continuous run such as 北京大学 stays one term. A query for 北京 alone does not match it. Use application tokens when word boundaries depend on a dictionary or a model.

### Supply a custom tokenizer

Choose PretokenizedV1 to own the rules. Implement a function in the application and call it for both documents and queries. The application supplies arrays of complete, nonempty tokens. DBreeze preserves case, punctuation, order and repeated occurrences in documents. It does not call your function or store its code. Select `analyzer: Analyzer::PretokenizedV1` when creating the table. Use Document.fields and Query.tokens. Omit the raw text inputs in this mode.

The example splits on ASCII spaces, keeps C++ intact and splits one known Chinese compound using a small dictionary rule. Its document has four tokens, including C++ twice. The query requires both C++ and 北京. Lowercase c++ would be a different token.

```rust,no_run
use dbreeze::{DBreezeEngine, Result};
use dbreeze::text_bm25::{Analyzer, Definition, Document, Query};

fn terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split(' ').filter(|s| !s.is_empty()) {
        if word == "北京大学" {
            out.extend(["北京".to_owned(), "大学".to_owned()]);
        } else {
            out.push(word.to_owned());
        }
    }
    out
}

fn main() -> Result<()> {
    let db = DBreezeEngine::open("notes-db")?;
    let index = "courses-v1";
    {
        let mut setup = db.get_transaction()?;
        setup.text_bm25_create(index, &Definition {
            analyzer: Analyzer::PretokenizedV1,
            ..Default::default()
        })?;
        setup.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.text_bm25_insert(index, Document {
            id: 9,
            fields: [("body".into(), terms("C++ 北京大学 C++"))].into(),
            ..Default::default()
        })?;
        tx.commit()?;
    }
    let read = db.get_transaction()?;
    let q = Query {
        tokens: terms("C++ 北京"), all: true, ..Default::default()
    };
    assert_eq!(read.text_bm25_search(index, &q)?.items[0].id, 9);
    Ok(())
}
```

Use the same tokenizer and version in every writing or querying client. DBreeze can validate the stored mode, but cannot detect changes in an external dictionary. Version the table name and rebuild from source when your rules change. A maintenance rebuild only has the indexed tokens.

### Weight fields and combine text with vectors

Define multiple ordered `Field` values for BM25F. The defaults are `weight = 1.0`, `b = 0.75`, `k1 = 1.2`, and `Idf::Positive`. A field weight scales normalized term frequency before saturation. `Idf::Fts5Compat` selects the alternative IDF formula.

Run the following program in a fresh directory. It stores a title projection for lookup. Keep all original inputs elsewhere for recovery or changing the profile.

```rust,no_run
use dbreeze::{DBreezeEngine, Result};
use dbreeze::text_bm25::{Definition, Document, Field, Filter};
use dbreeze::text_bm25::{Kind, Query};

fn manual(id: i64, title: &str, body: &str,
          live: bool, v: [f64; 2]) -> Document {
    Document {
        id,
        text: [("title".into(), title.into()),
               ("body".into(), body.into())].into(),
        meta: [("live".into(), live.into())].into(),
        vector: Some(v.into()),
        space: "demo".into(),
        ..Default::default()
    }
}

fn main() -> Result<()> {
    let db = DBreezeEngine::open("manuals-db")?;
    let index = "manuals-bm25";
    let schema = Definition {
        fields: vec![
            Field { name: "title".into(), weight: 4.0,
                    ..Default::default() },
            Field::default(),
        ],
        metadata: [("live".into(), Kind::Boolean)].into(),
        dimension: 2,
        space: "demo".into(),
        ..Default::default()
    };
    {
        let mut setup = db.get_transaction()?;
        setup.text_bm25_create(index, &schema)?;
        setup.commit()?;
    }
    let docs = [
        manual(101, "Pump seal", "Repair kit", true, [0.8, 0.6]),
        manual(102, "Motor care", "Pump guide", true, [1., 0.]),
        manual(103, "Pump parts", "Pump draft", false, [1., 0.]),
    ];
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["titles", index])?;
        for doc in &docs {
            tx.insert("titles", doc.id, doc.text["title"].as_str())?;
        }
        tx.text_bm25_insert_batch(index, docs)?;
        tx.commit()?;
    }

    let q = Query {
        text: "pump".into(),
        vector: vec![1., 0.],
        space: "demo".into(),
        filter: Filter {
            eq: [("live".into(), true.into())].into(),
            ..Default::default()
        },
        text_weight: 2.0,
        explain: true,
        limit: 2,
        ..Default::default()
    };
    {
        let tx = db.get_transaction()?;
        let text = tx.text_bm25_search(index, &q)?;
        let vector = tx.text_vector_search(index, &q)?;
        let fused = tx.text_hybrid_rrf_search(index, &q)?;
        for hit in &fused.items {
            let row = tx.select::<i64, String>("titles", hit.id)?;
            let title = row.value()?.unwrap_or_default();
            println!("{} {title} {:.6}", hit.id, hit.score);
        }
        assert_eq!(text.items[0].id, 101);
        assert_eq!(vector.items[0].id, 102);
        assert!(fused.items.iter().map(|h| h.id).eq([101, 102]));
    }

    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["titles", index])?;
        let edit = manual(102, "Drive care", "Pump guide",
                          true, [1., 0.]);
        tx.insert("titles", edit.id, "Drive care")?;
        tx.text_bm25_insert_deferred(index, edit)?;
        tx.remove_key("titles", 103_i64)?;
        tx.text_bm25_remove_deferred(index, 103)?;
        tx.commit()?;
    }
    db.wait_for_text_indexing()?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.text_bm25_pending(index)?, 0);
    assert_eq!(tx.text_bm25_verify_summary(index)?.count, 2);
    Ok(())
}
```

The Boolean filter excludes 103 before ranking. The title weight puts 101 first for the lexical query. Exact cosine puts 102 first for the vector. The hybrid result starts with 101 because `2/61 + 1/62` exceeds `2/62 + 1/61`.

- Call `text_bm25_create` with an identical definition to validate the table. Use a new table and reimport to change its profile. IDs are nonnegative `i64`. Inserts replace entire documents, including vectors and metadata. To remove several IDs use `text_bm25_remove_batch(index, &[101, 102])?`. Both batch operations have a `_deferred` variant.
- For raw `text`, use the default `Analyzer::Unicode1` and inspect tokens with `tokenize`. With `Analyzer::PretokenizedV1` set `Document.fields` and `Query.tokens`. Keep repetitions. Set `all: true` to require all terms. Use `Kind::Keyword`, `Boolean` or `Int64` metadata and combine `eq`, `one_of`, `exists` and integer `ranges`.
- Supply nonzero finite coordinates matching `dimension` and `space`. `text_hybrid_rrf_search` merges ranks using `weight / (c + rank)` from rank one. Missing IDs contribute zero. Both windows default to 50, final limit to 10 and `c` to 60. Inspect `lexical`, `vector`, `revision`, `approximate`, `partial` and `reason`. External lists can use `fuse_rrf`.
- Synchronous writes are the default. Deferred writes publish in groups, leaving the last indexed document visible until processed. The last edit for each ID wins. Release the writer before calling `wait_for_text_indexing`, which waits for engine-wide work. For a deadline poll `text_bm25_pending` in fresh transactions. Handle errors before retrying with `resume_text_indexing`.
- To backfill a frozen source, scan with `Scan::default().committed().pin_snapshot().eager()`, use `.take(1000)`, collect owned documents, close the reader, and commit a batch. Resume with `scan.start(last_id, false)?` after success. Reconcile source changes and deletions before switching queries.
- For HNSW, reserve the index and an empty graph in the same transaction, call `text_bm25_rebuild(index, Some("manuals-graph"))?` and commit. Then set `hnsw: true`. `candidate_budget` defaults to 1,000. Keep `exact_fallback` enabled unless partial results are acceptable. For exact cosine leave `hnsw` off.
- Use `text_bm25_stats` for stored statistics. `text_bm25_verify` returns the full frequency map and `text_bm25_verify_summary` avoids returning that map. `text_bm25_rebuild(index, None)` reconstructs derived data from indexed documents. Compare with the application source separately. Commit maintenance writes including `text_bm25_compact`.
- Set `Configuration::with_bm25_sort_buffer_size(bytes)` before opening. The default 40 MiB applies separately to each growing sort buffer. Large local disk drafts can spill to temporary files. Bound input batches to control other allocations.

## Text and vectors

For a WABI table, finish all text edits before calling `remove_all_keys` or
`remove_all_keys_with_recreation`. Commit, drop the writer, and call
`engine.wait_for_text_indexing()?` if a deferred job is pending. Clear the
table in a fresh transaction. A pending text change causes the clear itself
to fail before it modifies the table. Committed jobs reserve all table names
in the queue row until the job is acknowledged. This also applies to delete,
rename, replacement and reusing a missing name. If indexing reports an
unbound legacy job, preserve the original database and queue for diagnosis.
Other independent jobs can still finish. A successful file recreation
takes effect immediately even if the transaction rolls back.

In DBreeze.Net8 1.147 and Rust, rolling back the first text insert
discards it. The next committed insert is searchable without reopening
the engine. The lost document after rollback was a 1.143 issue.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert("docs", &[1], "", "blue")?;
        tx.rollback();
        tx.text_insert("docs", &[2], "", "green")?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let blue = tx.text_search("docs", "", "blue", false)?;
    let green = tx.text_search("docs", "", "green", false)?;
    assert_eq!(blue.document_ids().count(), 0);
    assert_eq!(green.document_ids().collect::<Vec<_>>(), [vec![2]]);
    Ok(())
}
```

### Text and vector indexes in one transaction

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.synchronize_tables(&["search", "vectors"])?;
    tx.text_insert("search", b"42", "brown fox", "animal")?;
    tx.vectors_insert("vectors", &[(42, vec![1.0_f32, 0.0])])?;
    tx.commit()?;
    let ids = tx.text_search("search", "row", "animal", false)?.document_ids();
    assert_eq!(ids.collect::<Vec<_>>(), vec![b"42".to_vec()]);
    let hits = tx.vectors_search_similar("vectors", &[1.0_f32, 0.0], 1, true)?;
    assert_eq!(hits[0].0, 42);
    Ok(())
}
```

Use dedicated tables. `text_insert`, `text_append`, `text_remove` and
`text_remove_all` reserve the table and update the index during commit.
Use `text_stage` with a Document to customize minimum length. This is
synchronous commit-time indexing.

For background indexing use `text_insert_deferred`, `text_append_deferred`,
`text_remove_deferred`, `text_remove_all_deferred` or `text_stage_deferred`.
As in DBreeze.Net8 1.144, commit prepares the document and its queue entry
under one journal decision. The worker starts after the decision is applied.
Drop the transaction before waiting. A commit retains its reservations.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_deferred("docs", &[42], "database", "rust")?;
        tx.commit()?;
        assert_eq!(db.pending_index_tasks()?, 1);
    }
    db.wait_for_text_indexing()?;
    let tx = db.get_transaction()?;
    assert!(tx.text_get_searchables("docs", &[42])?.contains("rust"));
    Ok(())
}
```

Pending work on disk resumes at open. Wait before dependent edits or searches.
An older writer could stop between the document and queue commits and leave
a pending change without a task. For such a database, call
`recover_pending_text` outside a transaction
for each known text table with the original encryption and index settings.
It waits for the worker, reserves the table, checks both ID maps for pending
documents, and commits their index changes together. The return value counts
the changes applied by this call. No automatic scan occurs at open.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_deferred("docs", b"id", "", "retry")?;
        tx.commit()?;
    }
    // Normal queued work finishes before the scan. Nothing is left to repair.
    assert_eq!(db.recover_pending_text("docs")?, 0);
    assert_eq!(db.recover_pending_text("docs")?, 0);
    Ok(())
}
```

Release the writer and wait for indexing before reading results that depend
on a deferred change. Rust and DBreeze.Net8 1.144 compose appends and
removals with the pending version, even across transactions. The last
scheduled edit of each document determines when it is indexed. A synchronous
update consumes its pending marker. A worker skips a marker that another
batch or a synchronous update has already consumed.
An indexing error leaves its task in the queue. Inspect the error from
`wait_for_text_indexing` and retry with `resume_text_indexing` after correction.

**Repeated edits to the same ID** apply in input order. Replacing `old`
with `first` and then appending `second` yields `first second`. Use
`text_batch` to update the draft index immediately. Read all indexed
words with `text_get_documents_searchables`.

### Raw UTF-16 input

Use `Utf16Document` with `text_stage_utf16` or `text_stage_utf16_deferred`
to accept CLR strings containing unmatched surrogates. Set `op` to
`TextOperation::Append` or `TextOperation::Remove` to modify the indexed
set. The default is replacement. Insertion and removal both replace
isolated surrogates with U+FFFD before comparing terms.
Either spelling finds the encoded term in a search. In a combined
prefix and exact query, even different surrogate units that address the
same bytes remain distinct conditions. Use `TextBlock::from_words_utf16`
for lists of UTF-16 search words.

```rust
use dbreeze::{DBreezeEngine, Result, text_search::{TextBlock, Utf16Document}};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let units = [0xd800, 65, 66, 67];
    {
        let mut tx = db.get_transaction()?;
        tx.text_stage_utf16("docs", Utf16Document::new(b"id", &[], &units))?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let query = TextBlock::block_utf16(&[], &units, true);
    let ids = tx.text_search_table("docs")?.search(&query)?
        .document_ids().collect::<Vec<_>>();
    assert_eq!(ids, [b"id".to_vec()]);
    assert!(tx.text_get_searchables("docs", b"id")?.contains("�abc"));
    Ok(())
}
```

### Index casing

WABI splits words and suffixes at UTF-16 unit boundaries. For example,
the first suffix of 🐝abc that starts at its low surrogate becomes �abc
before deduplication. Replacing the document with the same input
reconstructs the same set of indexed terms.

Set `Configuration.text_casing` before opening WABI or DataAsTree indexes.
The .NET writer uses CurrentCulture. The files do not record this setting.
The empty CLR culture name selects `Invariant`. Use
`TextCasing::from_culture_name` with the original CultureInfo.Name.
The function returns `None` for names outside the tested set. Preserve
the same culture when moving between platforms.

```rust
use dbreeze::{Configuration, TextCasing};
let config = Configuration {
    text_casing: TextCasing::from_culture_name("az-Cyrl-AZ").unwrap(),
    ..Default::default()
};
assert_eq!(config.text_casing.lowercase("Iİ"), "ıi");
assert_eq!(config.text_casing.lowercase_utf16(&[0xd800, 73]), [0xd800, 0x131]);
assert_eq!(TextCasing::from_culture_name("unknown"), None);
```

The default is `Invariant`, matching the test oracle. Use `Standard` for
en-US, ru-RU, de-DE, lt-LT or el-GR and `Turkic` for tr-TR or az-Latn-AZ
on the reference runtime. All three profiles preserve UTF-16 length. They
are independent of the Rust compiler's Unicode data. WABI normalizes terms
at search time. Tree name lookup uses the caller's prefix as supplied.
Ordinary string keys are unchanged. If migrating an index built by an
earlier Rust version, check sigma, dotted I and newer Unicode characters
and rebuild affected entries from the original documents.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result, TextCasing};
fn main() -> Result<()> {
    let casing = TextCasing::Turkic;
    let db = DBreezeEngine::with_config(Configuration {
        text_casing: casing,
        ..Default::default()
    })?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("words", b"key", "", "IĞDIR")?;
    tx.commit()?;
    let rows = tx.text_search("words", "", "ığdır", false)?;
    assert_eq!(rows.document_ids().next().unwrap(), b"key");
    assert_eq!(casing.lowercase("İZMİR"), "izmir");
    Ok(())
}
```

### Text queries

A transaction can reuse one decoded WABI dictionary block across queries.
It checks the compressed bytes on each lookup and keeps up to 2 MiB for
the block, including its index. Commit and rollback release this cache.
Repeated queries on one block can be much faster than the first lookup.

Queries ignore terms shorter than three UTF-16 units. The last text_search
argument selects OR when true and AND when false. Results default to
descending internal document IDs. Set `descending` to false for ascending
order. Range endpoints are inclusive external byte keys. Set the lower key
first for ascending order and the higher key first for descending order.
The results retain internal ID order even when external IDs were inserted
out of order. An inverted interval is empty.

```rust
use dbreeze::{DBreezeEngine, Result, text_search::TextBlock};
fn main() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    tx.text_insert("docs", b"a", "brown fox", "red")?;
    tx.text_insert("docs", b"b", "brown bear", "blue")?;
    tx.commit()?;
    let mut search = tx.text_search_table("docs")?;
    search.descending = false;
    search.external_document_id_start = Some(b"a".to_vec());
    let query = TextBlock::block_and("row", "")
        .exclude(TextBlock::block_or("", "blue green"));
    let ids = search.search(&query)?.document_ids().collect::<Vec<_>>();
    assert_eq!(ids, [b"a".to_vec()]);
    assert!(!search.search_criteria_is_noisy);
    Ok(())
}
```

Combine TextBlock expressions with `and`, `or`, `xor` and `exclude`.
`ignore_if_empty` skips an empty term block. `noisy_quantity` limits
prefix expansion by word count, including an exact match. A prefix reaching
that limit sets `search_criteria_is_noisy`. Only combine materialized
TextHits from the same table and read view.

`Configuration.text_search_config` controls UTF-16 chunk size (50),
words per bitmap block (1000), and minimum block size (100000 bytes).
It also accepts an Arc of a prefix-preserving `TextStreamCrypto`.
Use `WabiStreamCrypto::from_hex` to load legacy keys. The text configuration
encryptor takes precedence over the earlier top-level text_encryptor.
`WabiStreamCrypto::generate_key` returns a new in-memory key and counter
using OS randomness. Keep them private and separate from release signing.

For encrypted indexes configure an Arc of text_search::WabiStreamCrypto through
Configuration.text_encryptor. Set encrypt_new_text_tables to true to encrypt new
indexes. Match the original 16, 24 or 32 byte AES key and 16 byte IV exactly.
The legacy fixed IV exposes repeated prefixes. The format is unauthenticated.
To migrate a committed plaintext index, configure an encryptor and
choose a distinct empty destination. Quiesce writers and outstanding
indexing jobs or reserve both tables for a stable source. The operation
writes the destination in the current transaction. On error roll back.
Verify the new index after commit, then perform a separate offline swap
if needed. The source remains in plaintext.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result, text_search::WabiStreamCrypto};
use std::sync::Arc;
fn main() -> Result<()> {
    // Public test bytes. Supply your own persistent secret for a real database.
    let db = DBreezeEngine::with_config(Configuration {
        text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[1; 32], [2; 16])?)),
        ..Default::default()
    })?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["plain", "encrypted"])?;
    tx.text_insert("plain", b"42", "project", "red")?;
    tx.commit()?;
    tx.migrate_encrypted_text("plain", "encrypted")?;
    tx.commit()?;
    for name in ["plain", "encrypted"] {
        assert_eq!(tx.text_search(name, "ject", "red", false)?.document_ids().count(), 1);
    }
    Ok(())
}
```

### Vector table configuration

Use one nonzero dimension and one floating point type per vector table.
Configure the table before the first operation in each transaction. The
settings are not stored in the database. Zero workers selects 70% of available
logical processors, rounded up. Set one worker for repeatable graph construction.
The bucket size is checked before assigning each partition of a 1000-item
batch, so a bucket may exceed the threshold. Fresh buckets can be built in
parallel. Extensions and loader callbacks run on the transaction owner thread.
The selection policy applies to the first bucket, later buckets and graphs
reopened for updates. Set Heuristic in every transaction that needs it.
Both directions of a protected link survive pruning after a new entry point
is promoted.

```rust
use dbreeze::{DBreezeEngine, vector::{NeighbourSelection, VectorTableParameters}};
fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.set_vector_table_parameters("v", VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        bucket_size: 100_000,
        neighbour_selection: NeighbourSelection::Simple,
        ..Default::default()
    })?;
    tx.vectors_insert("v", &[(1, vec![1.0_f64, 0.0]), (2, vec![0.0, 1.0])])?;
    tx.vectors_remove("v", &[1])?;
    tx.commit()?;
    let hits = tx.vectors_search_similar("v", &[1.0_f64, 0.0], 1, true)?;
    assert_eq!(hits, vec![(2, 1.0)]);
    Ok(())
}
```

Search treats `k = 0` as one. Traversal can use deleted nodes to reach
live neighbors. With `ignore_deleted = true` those nodes consume no result
slots. With `false` the latest deleted node for an ID remains eligible
until replacement. [Reinserting an ID](#replacing-a-vector) supersedes
the old node. Search returns the ID at most once.
The ordinary Rust methods leave your input slices intact. Magnitudes below 1e-10 are left
unchanged to match hardware-accelerated .NET 8. Other finite nonzero
vectors are normalized. Use
`vectors_remove` for soft deletion, `vectors_count` with true for deleted
history, and `vectors_get_all` or `vectors_get_by_external_id` for retrieval.
The default storage is unquantized f32 or f64. To keep vectors externally
register set_vector_loader before the first insert and in every reading transaction.
The loader must return compatible normalized vectors by external ID.

### CLR document writes and immediate ID visibility

The `_net8` text methods preserve optional strings, signed word lengths
and the reference's two stages of document visibility. Use
`Net8TextSearchConfiguration` with `.into()` to import signed fields.
For ordinary writes, `text_insert` and `text_stage` can buffer documents
until commit. Use `text_batch` for cumulative updates.

The WABI encryption marker at byte key 14 is a signed 32-bit integer.
In 0.109.0 the CLR-compatible document methods, `text_search_table_net8`
and the deferred indexer use the configured transform for any positive
marker. A negative marker keeps the index in plaintext even if encryption
is requested for new tables. An empty index with marker zero can switch
to marker one on its first edit. Ordinary Rust methods require zero,
one or an absent marker. The migration helper requires zero or an absent
marker. Keep the original marker and transform when updating an existing
index.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result, text_search::Net8TextSearchConfiguration};

fn main() -> Result<()> {
    let options = Net8TextSearchConfiguration {
        maximal_word_size: 5,
        minimal_block_reserve_in_bytes: 256,
        ..Default::default()
    };
    let db = DBreezeEngine::with_config(Configuration {
        text_search_config: options.into(), ..Default::default()
    })?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_net8(Some("docs"), Some(&[7]), None, Some("Red"), true, 3)?;
        let rows = tx.text_get_documents_searchables_net8(Some("docs"), Some(&[Some(&[7])]))?;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].1.is_empty());
        tx.commit()?;
    }
    db.wait_for_text_indexing()?;
    let tx = db.get_transaction()?;
    assert!(tx.text_get_searchables("docs", &[7])?.contains("red"));
    Ok(())
}
```

Supply one input reference per CLR HashSet entry. The returned pairs
retain the original ID references, including distinct arrays with equal
bytes. A missing ID and a zero-length byte array have different meanings.
The last argument of `text_append_net8` reproduces the CLR parameter
`encryptedTable`, which has no effect. Set the engine's text encryptor
and enable it when creating a table.

DBreeze.Net8 1.147 and Rust allow a new edit cycle after a successful
commit or rollback. If indexing fails during commit, or a migration fails
after it starts copying rows, call `rollback()` before attempting a new
commit. This also discards pending writes to other tables. Dropping
the transaction discards the draft as well.

Use `enable_text_cache_replay_net8` **only on a disposable database**.
It reserves a dedicated table for writing. Call it before the first
synchronous `*_net8` edit. In this mode `rollback_net8()` can retain
document numbers for a later commit. Ordinary `rollback()`, dropping the
transaction, native text writes and deferred edits end replay.

```rust
use dbreeze::DBreezeEngine;

fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.enable_text_cache_replay_net8("probe")?;
    tx.text_insert_net8(Some("probe"), Some(&[1]), None, Some("blue"), false, 3)?;
    tx.commit()?;
    tx.commit()?;
    drop(tx);

    let read = db.get_transaction()?;
    assert!(read.text_get_searchables("probe", &[1])?.is_empty());
    assert_eq!(read.text_search("probe", "", "blue", false)?.document_ids().count(), 1);
    Ok(())
}
```

For a disposable compatibility test of mixed synchronous and deferred
edits, select exact table names at engine startup. This affects both
the first `*_net8` text edit in each new transaction and the background
worker, including jobs already on disk. A document can appear in both
sets of changed IDs. After the synchronous pass removes the pending
marker, the worker can clear the document's words. Even an empty commit
after `rollback_net8()` can enqueue cancelled IDs. Native `rollback()`
and Drop discard unpublished changes. Use ordinary constructors for
production. Release the writer before waiting for the worker.

```rust
use dbreeze::{Configuration, DBreezeEngine};

fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::with_text_queue_replay_net8(Configuration::default(), &["probe"])?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_insert_net8(Some("probe"), Some(&[1]), None, Some("blue"), false, 3)?;
        tx.text_insert_net8(Some("probe"), Some(&[1]), None, Some("green"), true, 3)?;
        tx.commit()?;
        assert!(tx.text_get_searchables("probe", &[1])?.contains("green"));
        assert_eq!(db.pending_index_tasks()?, 1);
    }
    db.wait_for_text_indexing()?;
    let read = db.get_transaction()?;
    assert!(read.text_get_searchables("probe", &[1])?.is_empty());
    Ok(())
}
```

Since 0.81.0 the WABI searchables payload uses CLR ordinal order for
new terms. Append keeps existing slots and adds incoming terms at the
end. Remove keeps the order of survivors. In 1.144, suffixes that
normalize to the same string occupy a single slot. The custom stream
transform receives normalized text for both the list and the word key.

This example inspects the pending record of the first document in a
fresh unencrypted table. The five-byte key and marker are internal
format details. Use `text_get_searchables` for application reads.

```rust
use dbreeze::{DBreezeEngine, Result, utils::gunzip};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("docs", b"id", "", "zulu red")?;
    tx.commit()?;
    tx.text_append_net8(Some("docs"), Some(b"id"), None, Some("blue apple"), false, 3, false)?;
    let key = [128_u8, 0, 0, 1, 1];
    let pending = tx.select_table("docs", 3_u8, 0)?
        .select::<Vec<u8>>(&key[..])?.expect("pending searchables");
    assert_eq!(gunzip(&pending, 1024)?, b"red zulu apple blue ");
    tx.commit()?;
    assert_eq!(tx.text_get_searchables("docs", b"id")?.len(), 4);
    Ok(())
}
```

Since 0.95.0 an indexing pass uses one UTC timestamp for all registered
tables. A call such as removing a missing document can register a table
without changing its words. If a peer changes, the registered table gets
the bitmap roots, block counters and timestamp too. A later worker batch
can update just the queued tables. Read the internal fields below only
for diagnostics. Timestamps alone cannot tell you when the queue is empty.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["catalog", "notes"])?;
    tx.text_remove_all_net8(Some("notes"), Some(b"missing"), false)?;
    tx.text_insert_net8(Some("catalog"), Some(b"id"), None, Some("green"), false, 3)?;
    tx.commit()?;
    let stamp = tx.select::<_, i64>("catalog", 4_u8)?.value()?;
    assert!(stamp.is_some());
    assert_eq!(tx.select::<_, i64>("notes", 4_u8)?.value()?, stamp);
    assert_eq!(tx.select::<_, u32>("notes", 12_i32)?.value()?, Some(0));
    Ok(())
}
```

Both search interfaces, deferred indexing and migration read a word
address from the first eight bytes of the reference. Updates keep any
trailing bytes. A present empty bitmap has no hits. A nonempty bitmap
starts with version 1 and a flag of 0 (plain) or 1 (GZip). A missing
slot, an invalid header or a zero address is an error. Migration checks
each source block and rejects duplicate references to a single slot.
If a worker encounters a damaged block, the task remains queued.
After restoring that block, reopen the database or call
`resume_text_indexing()` and then `wait_for_text_indexing()`.

Since 0.91.0 new WABI words receive addresses in ascending internal
document ID order, then in the order of the stored terms. A reference
holds two big-endian unsigned integers. Both the block and the word
number start at one. In a single update a dictionary entry may occupy
a vacated position while the word receives a new number. Treat the
reference as internal data and use text search for lookups.

```rust
use dbreeze::{DBreezeEngine, Result, text_search::Document};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_batch("docs", &[
        Document::new(b"z", "", "zulu red"),
        Document::new(b"a", "", "red alpha"),
    ])?;
    tx.commit()?;
    let words = tx.select_table("docs", 20_u8, 0)?;
    let addr = words.select::<Vec<u8>>("alpha")?.unwrap();
    assert_eq!(addr, [0, 0, 0, 1, 0, 0, 0, 3]);
    Ok(())
}
```

Release the writer before waiting for a deferred indexing task.
When using .NET 8 version 1.143.2026.1203, dispose the transaction after
a text commit or rollback. A second commit can erase searchable terms
while leaving their bitmaps intact. Reusing the transaction after rollback
can lose later writes. Rust clears the pending IDs each time.

### Reuse a CLR search table

Use `text_search_table_net8` to preserve the state of a .NET TextSearchTable.
Each enumeration takes the current external ID bounds. The table prepares
all pending terms together. A prefix can set `search_criteria_is_noisy`
even while you enumerate another block. Use a fresh table for a new limit.
With `ignore_empty`, a composite right operand is skipped only when both
subtrees lack terms. A real term with zero hits still filters the results.

```rust
use dbreeze::{DBreezeEngine, Result, text_search::Net8TextBlock};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_insert("docs", &[1], "", "red alpine")?;
    tx.text_insert("docs", &[2], "", "blue alps")?;
    tx.commit()?;
    let mut search = tx.text_search_table_net8("docs")?;
    search.descending = false;
    search.external_document_id_start = Some(vec![1]);
    let mountains = search.block_and(Some("alp"), None, false);
    let red = Net8TextBlock::block_or(Some(""), Some("red"));
    let selected = search.and(&mountains, Some(&red), false)?;
    let ids = search.document_ids(&selected)?.collect::<Result<Vec<_>>>()?;
    assert_eq!(ids, [vec![1]]);
    assert_eq!(search.document_ids(&red)?.next().transpose()?, Some(vec![1]));
    Ok(())
}
```

Blocks created on the table belong to it. A detached `Net8TextBlock`
and its clones bind on the first use as a right operand. For a reusable
expression across tables use `TextBlock` and `text_search_table`.

### CLR text transform inputs

The WABI transform is a deterministic legacy format. Use it for existing
DBreeze indexes. Shared prefixes remain visible and the format does not
authenticate ciphertext. Supply secrets locally and never log key material.

```rust
use dbreeze::{Result, text_search::{TextStreamCrypto, WabiStreamCrypto}};

fn main() -> Result<()> {
    let params = WabiStreamCrypto::generate_key_net8()?;
    let stream = params.cipher()?;
    let text = [0x0041, 0xD800, 0x0042];
    let ciphertext = stream.text_encrypt_net8(Some(&text))?;
    assert_eq!(stream.text_decrypt_net8(Some(&ciphertext))?.as_deref(), Some("A�B"));
    assert_eq!(stream.text_decrypt_net8(None)?, None);
    assert!(stream.text_encrypt_net8(None).is_err());
    Ok(())
}
```

`Net8AesKeyInfo::default()` contains two absent UTF-16 strings. Use
`new_net8` with byte slices or `from_hex_net8` with UTF-16 hex strings.
The hex helper returns absent, empty and whitespace-only input unchanged.
For ordinary Rust strings use `text_encrypt` and `text_decrypt`.

### External coordinates and nullable retrieval

Use one storage mode and seed per table. Record them with your application's
configuration. A successful replacement removes the other local f32
representations for that ID. A soft deletion leaves the coordinates intact.
For historical files that contain several encodings, the selected mode has
priority, followed by GZip and the remaining MSE or InnerProduct payload.
Keep the seed available because the payload omits it.

For an external source, make normalized coordinates available before
inserting the graph. The loader supplies coordinates even for newly inserted
nodes when the builder evaluates distances. Component types must be `Copy + 'static`. The supported numeric types
are `f32` and `f64`. A search fetches coordinates again on
the next call. Keep the source stable for the duration of a call. Mutating
coordinates does not update the graph topology. Reinsert changed IDs to
build links for the new vectors. External data has its own durability
requirements and is outside DBreeze transaction recovery.

```rust
use dbreeze::{DBreezeEngine, Result, vector::VectorTableParameters};
fn load(id: i64) -> Result<Vec<f32>> {
    match id {
        7 => Ok(vec![1., 0.]),
        8 => Ok(vec![0., 1.]),
        _ => Err(std::io::Error::other("unknown vector")),
    }
}
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut t = db.get_transaction()?;
        t.set_vector_table_parameters("emb", VectorTableParameters {
            quantity_of_logical_processors_to_compute: 1,
            ..Default::default()
        })?;
        t.set_vector_loader("emb", load);
        t.vectors_insert("emb", &[(7, load(7)?), (8, load(8)?)])?;
        t.commit()?;
    }
    let mut t = db.get_transaction()?;
    t.set_vector_loader("emb", load);
    let hits = t.vectors_search_similar("emb", &[0f32, 1.], 1, true)?;
    assert_eq!(hits, [(8, 0.)]);
    Ok(())
}
```

A missing ID is omitted. A present ID with a null payload yields
`(id, None)` in the nullable iterators. An invalid address, an I/O failure
or a missing node is an error. The strict readers and similarity search
require coordinates. A missing inline f32 payload is nullable. A missing
inline f64 payload raises an error, matching this DLL. Callbacks returning
`None` work for either component type. Enumeration reads the graph and
addresses from one snapshot. The external source remains under your control.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.set_vector_loader("v", |_| Ok(vec![1f64, 0.]));
    tx.vectors_insert("v", &[(4, vec![1f64, 0.])])?;
    tx.commit()?;
    tx.set_nullable_vector_loader::<f64>("v", |_| Ok(None));
    let ids = [4, 99, 4];
    let by_id = tx.vectors_get_by_external_id_nullable::<f64>("v", &ids, true)?
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(by_id, [(4, None), (4, None)]);
    let all = tx.vectors_get_all_nullable::<f64>("v", true)?
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(all, [(4, None)]);
    Ok(())
}
```

### Diagnosing graph records

Use `verify_vector_table` on a dedicated vector table before relying on
metadata counts from a database of uncertain origin. It checks node
numbering, link targets and levels, external ID addresses and deletion
counts. This read-only scan makes two passes over the nodes and retains
a small record for each one. The check never calls the loader. It reports
counts of ID keys with zero or multiple payload keys. Zero is expected for
external storage. Multiple formats can indicate stale coordinates. Check
the original data before rebuilding. Graph connectivity, search quality
and coordinate validity require separate tests.

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("points", &[(7, vec![1f32, 0.]), (8, vec![0., 1.])])?;
    tx.vectors_remove("points", &[8])?;
    tx.commit()?;
    let info = tx.verify_vector_table("points")?;
    assert_eq!((info.nodes, info.ids, info.deleted), (2, 2, 1));
    assert_eq!((info.ids_without_payload, info.ids_with_multiple_payloads), (0, 0));
    Ok(())
}
```

### Local quantization

Configure local f32 quantization before inserting, reading or searching in
each transaction. Store the mode and seed outside the DB. Width is in the
stored record. Use widths 1 through 8. InnerProduct also accepts 9, including one sign bit. Zero disables quantization.
Use TurboQuantMode::Mse or TurboQuantMode::InnerProduct. Each transaction
retains one plan for up to 4096 dimensions. Plans share matrix data by
dimension and seed. The process cache reserves up to 64 MiB across at most
32 entries. Active plans can retain evicted or larger matrices beyond that
budget. Memory grows quadratically with dimension. Quantization is lossy
and may change nearest-neighbor order.

```rust
use dbreeze::{DBreezeEngine, vector::{TurboQuantMode, TurboQuantParams}};
fn main() -> dbreeze::Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    let p = TurboQuantParams { mode: TurboQuantMode::InnerProduct, ..Default::default() };
    tx.set_turbo_quant("q", p)?;
    tx.vectors_insert("q", &[(1, vec![1.0_f32, 0.0, 0.0])])?;
    tx.commit()?;
    assert_eq!(tx.vectors_search_similar("q", &[1.0_f32, 0.0, 0.0], 1, true)?[0].0, 1);
    Ok(())
}
```

### CLR vector calls with a persistent options object

Use `Net8VectorTableParameters<f32>` or `Net8VectorTableParameters<f64>`
when replaying an application that passes options on every vector call.
The first call for each table and scalar type in a transaction captures
the loader, bucket size and neighbour policy. With local f32 compression
the graph also keeps the initially enabled quantizer by reference.
Commit keeps the binding. Rollback and a new transaction require a fresh
binding. Deferred `*_iter_net8` methods bind on the first `next()`.

`vectors_insert_net8` writes ID addresses and local coordinates into the
transaction's table draft. Changed HNSW nodes and bucket headers remain
private to the graph until a search runs, a removal succeeds or the
transaction commits. Vector readers, including `verify_vector_table`, see
the pending graph. Ordinary scans, point reads and raw row counts see
only records already written to the table. `flush(None)` processes the
random key sorter. It leaves pending HNSW edits private. Rollback discards
both sets of edits. Native `vectors_insert` still writes all rows directly.

DBreeze.Net8 1.147 fixes a conflict in 1.146 where a search followed by
parallel insertion in the same transaction could persist two IDs at one
node address. The upgrade leaves existing damage untouched. Check a
consistent copy with `tx.verify_vector_table(name)?` and compare IDs and
coordinates with the original application data before relying on a suspect graph.
See [V2-003](okf/net8-audit-v2/V2-003-vector-search-insert.md).

In DBreeze.Net8 1.147 and Rust a successful clear discards the table's
pending nodes and cached graph state for both precisions. Finish using any
Rust search iterator before mutating the transaction. Clearing one graph
does not flush or discard pending inserts in other tables. There is no
automatic repair for a graph damaged by a 1.145 clear. See [V2-001](okf/net8-audit-v2/V2-001-vector-clear.md).

```rust
use dbreeze::{DBreezeEngine, Result, vector::{Net8TurboQuantParams, Net8VectorTableParameters}};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let options = Net8VectorTableParameters::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    options.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
        mode: 1, bit_width: 4, random_seed: 42,
    });
    let mut points = [(101, vec![3.0, 4.0]), (102, vec![0.0, 2.0])];
    {
        let mut t = db.get_transaction()?;
        t.vectors_insert_net8("emb", Some(&mut points), Some(&options))?;
        t.commit()?;
    }
    let mut t = db.get_transaction()?;
    assert_eq!(t.vectors_count_net8("emb", Some(&options), false)?, 2);
    let entry = t.vectors_get_by_external_id_net8::<f32>("emb", &[101], None, true)?
        .next().unwrap()?;
    assert_eq!(points[0].1, [3.0, 4.0]);
    assert_eq!(entry.1.unwrap().len(), 2);
    let mut query = [3_f32, 4.0];
    let hits = t.vectors_search_similar_net8("emb", &mut query, 2, None, true)?;
    assert_eq!(hits.len(), 2);
    assert_eq!(query, [3.0, 4.0]);
    t.vectors_remove_net8::<f32>("emb", Some(&[102, 102]), None)?;
    assert_eq!(t.vectors_count_net8::<f64>("emb", None, true)?, 1);
    t.rollback();
    assert_eq!(t.vectors_count_net8::<f32>("emb", Some(&options), true)?, 0);
    assert_eq!(t.vectors_count("emb", true)?, 0);
    drop(t);
    assert_eq!(db.get_transaction()?.vectors_count_net8::<f32>("emb", None, false)?, 2);
    Ok(())
}
```

Since 0.106.0, both removal methods validate edge lists without
materializing the neighbors. Corrupt indices and protected-edge
levels still fail validation. This optimization does not change
the on-disk format or the order of writes within a bucket.

DBreeze.Net8 1.144 keeps one bucket directory per table. Both precisions
see the same live and deleted counts immediately, including after a
replacement or a deletion through the other precision. The last argument
of `vectors_count_net8` selects deleted nodes when true and live nodes
when false. On first access the adapter checks each bucket's entry node.
Native `vectors_count` reads only the directory.

Each precision keeps its own loader and settings. To read local coordinates,
use the type that wrote them. For external coordinates, a new reader can
take over after the previous iterator has been dropped. After a successful
nonempty insert, changing coordinate type is rejected until rollback or a
new transaction, including after commit. Counting and removal through
either type are still available.

Both removal methods ignore unknown IDs, duplicates and already deleted
nodes. Removing unknown IDs leaves an absent table out of the schema.
An address must be eight bytes long and identify an existing bucket and
node owned by the requested external ID. A cached entry cannot restore
a physically missing node. After a failed `vectors_remove_net8` mutation
or interrupted graph write, call `rollback()` before further vector
operations or commit. This protects other tables in the transaction too.
After rollback, supply the loader and settings again on the first call.

Only `enable_vector_cache_replay_net8` on a disposable test database
can retain historical pending marks and independent counts across
`rollback_net8()`. Do not enable replay on application data.

Counting and soft deletion do not load coordinates. Since 0.74.0 both
can bind options that are invalid for insertion, including a nonpositive
bucket size. The first call still captures the options. Use valid settings
up front if the transaction will write coordinates. A missing TurboQuant
object is rejected for local f32 data. External loaders and f64 ignore it.

Since 0.78.0 the CLR adapters for enumeration, ID lookup and search
can read an existing graph with a nonpositive bucket size. They use
the bounds stored in each bucket and preserve the ordinary Rust writer's
capacity. A later CLR insert still checks the size captured on first
use, even if passed new options. An invalid size prevents insertion
before the caller's coordinates are normalized.

Bucket numbers may have gaps. New numbers follow the highest stored ID.
A count alone cannot detect orphan nodes or a stale deletion flag.
Run `verify_vector_table` to validate the stored graph.

### Vector inserts and queries

When building a fresh graph with simple neighbor selection, a worker can
reuse distance rankings for up to 4,096 neighbor lists. The ranking cache
is temporary. Equal distances still use the original priority queue.

Ordinary Rust and `*_net8` calls preserve the original coordinate arrays.
The mutable signatures remain available for existing clients. Each insert
validates every array before deduplicating by external ID. The last occurrence
wins and determines the order, even across a 1,000-point boundary. Use one
nonzero dimension per graph and finite coordinates. A null list binds metadata.
A null array returns `FieldError::ArgumentNull`. An empty or inconsistent
array returns `FieldError::Argument`.

A local MSE writer stores the quantized representation. For InnerProduct the
compatibility API uses the normalized point in the draft until a search,
removal or commit flushes the graph. Subsequent reads use the stored payload.

```rust
use dbreeze::{DBreezeEngine, Result, utils::FieldError};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut points = [(17, Some(Vec::<f32>::new()))];
    let err = tx.vectors_insert_nullable_net8("empty", Some(&mut points), None).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
    assert_eq!(tx.count("empty")?, 0);
    let mut missing = tx.vectors_search_similar_nullable_iter_net8::<f32>(
        "empty", None, 1, None, true,
    );
    let err = missing.next().unwrap().unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
    assert!(missing.next().is_none());
    Ok(())
}
```

A query must have the same dimension as each point it visits. A null,
empty or non-finite query fails before binding. When the norm of a finite
vector overflows, the normalizer scales by the largest absolute component
before computing the norm. This preserves the direction.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("items", &[(17, vec![1_f64, 0.0])])?;
    tx.commit()?;
    let mut q = [3_f64, 0.0, 4.0];
    assert!(tx.vectors_search_similar_net8("items", &mut q, 1, None, true).is_err());
    assert_eq!(q, [3.0, 0.0, 4.0]);
    let hits = tx.vectors_search_similar_net8("items", &mut [f64::MAX, 0.0], 1, None, true)?;
    assert_eq!(hits, [(17, 0.0)]);
    Ok(())
}
```

If a request fails input validation, earlier valid changes remain available.
If a mutation fails during graph construction or while applying a removal,
roll back before committing or using the vector API again. Rollback releases
the graph and both precision bindings. Supply the settings again on retry.

A stale external address that points to another ID or an unallocated node
cannot be used to replace that node. Check suspect graphs with
`verify_vector_table`. The historical cache replay mode can reproduce
interrupted writes on disposable data.

```rust
use dbreeze::{DBreezeEngine, vector::Net8VectorTableParameters};

fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = Net8VectorTableParameters::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let mut tx = db.get_transaction()?;
    tx.vectors_insert_net8("v", Some(&mut [(1, vec![1., 3.])]), Some(&p))?;
    tx.commit()?;
    drop(tx);

    let mut tx = db.get_transaction()?;
    assert!(tx.vectors_insert_net8("v", Some(&mut [(6, vec![8.])]), Some(&p)).is_err());
    tx.rollback();
    drop(tx);

    let mut retry = db.get_transaction()?;
    retry.vectors_insert_net8("v", Some(&mut [(7, vec![5., 12.])]), Some(&p))?;
    retry.commit()?;
    drop(retry);
    let reader = db.get_transaction()?;
    assert_eq!(reader.verify_vector_table("v")?.nodes, 2);
    let points = reader.vectors_get_by_external_id::<f32>("v", &[6, 7], true)?;
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].0, 7);
    Ok(())
}
```

A rejected query leaves no partial distances for the next search.
The following example retries in the same transaction.

```rust
use dbreeze::{DBreezeEngine, Result, vector::Net8VectorTableParameters};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let options = Net8VectorTableParameters::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    let mut tx = db.get_transaction()?;
    let mut input = [(1, vec![1.0, 0.0]), (2, vec![0.0, 1.0])];
    tx.vectors_insert_net8("points", Some(&mut input), Some(&options))?;
    tx.commit()?;
    let short = tx.vectors_search_similar_net8(
        "points", &mut [1.0], 2, Some(&options), true);
    assert!(short.is_err());
    let hits = tx.vectors_search_similar_net8(
        "points", &mut [-1.0, 0.0], 2, Some(&options), true)?;
    assert_eq!(hits, [(2, 1.0), (1, 2.0)]);
    Ok(())
}
```

Stored or externally supplied non-finite coordinates can make a distance
invalid. A search fails before admitting such a distance into its candidate
queue. Check legacy data before extending the graph.

For inline storage, a failed CLR-compatible search can identify the
missing coordinate record without parsing the error message. The inner
cause corresponds to the CLR worker exception inside AggregateException.

```rust
use dbreeze::vector::Net8MissingCoordinates;
fn missing_id(error: &std::io::Error) -> Option<i64> {
    let detail = error.get_ref()?.downcast_ref::<Net8MissingCoordinates>()?;
    Some(detail.external_id)
}
```

When a CLR search follows an edge to a missing node, the compatible Rust
search returns `InvalidData` with `dbreeze::vector::Net8MissingVectorNode`.
Its `bucket` and `index` identify the missing graph record. Historical
versions could retain a live entry or cancelled coordinates after rollback
and could persist more deletions than nodes. On such a table,
`vectors_count_net8` returns the signed difference, which can be negative.
Check `verify_vector_table` before relying on the graph. The 1.144 counter
contract discards cancelled work on rollback. It leaves inconsistent
counters from earlier writers unchanged.

Use `enable_vector_cache_replay_net8` **only on a disposable database**
to reproduce these CLR cache defects. Enable it before the first operation
on the dedicated table for the chosen precision. Use the same parameters
for subsequent `*_net8` calls. A commit after `rollback_net8` can publish
nodes and counters without coordinates or external IDs. Ordinary
`rollback()` and dropping the transaction discard pending graph writes.

```rust
use dbreeze::{DBreezeEngine, vector::Net8VectorTableParameters};

fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let settings = Net8VectorTableParameters::<f32> {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    tx.enable_vector_cache_replay_net8("probe", Some(&settings))?;
    tx.vectors_insert_net8("probe", Some(&mut [(1, vec![1.0, 0.0])]), Some(&settings))?;
    tx.rollback_net8()?;
    assert_eq!(tx.count("probe")?, 0);
    tx.commit()?;
    drop(tx);

    let mut fresh = db.get_transaction()?;
    assert_eq!(fresh.vectors_count_net8("probe", Some(&settings), false)?, 1);
    assert_eq!(fresh.vectors_get_all_net8("probe", Some(&settings), true)?.count(), 0);
    Ok(())
}
```

When opening one of these files, `vectors_insert_net8` and
`vectors_remove_net8` preserve the existing counter discrepancy. They use
the node's deletion flag to decide whether to increment the deletion count.
Successful writes do not repair an inconsistent graph. The native API
keeps its stricter counter checks.

The `vectors_insert_repeated_net8` method implements the same last-ID
rule as `vectors_insert_net8`. Explicit cache replay retains historical
per-batch behavior for regression testing.

### Historical IEEE input tests

Use `vectors_insert_ieee_net8` only with disposable data. This explicit
writer normalizes inline arrays in place and can persist NaNs. External
loaders retain the finite input checks.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut points = [(1, Some(vec![f64::INFINITY, -2.0]))];
    tx.vectors_insert_ieee_net8("special", Some(&mut points), None)?;
    let point = points[0].1.as_ref().unwrap();
    assert!(point[0].is_nan());
    assert_eq!(point[1].to_bits(), (-0.0_f64).to_bits());
    tx.commit()?;
    assert!(tx.vectors_search_similar_net8(
        "special", &mut [3.0_f64, 4.0], 1, None, true,
    ).is_err());
    Ok(())
}
```

In 0.99.0, local f32 TurboQuant tables also support this explicit writer.
MSE replaces the caller's coordinates with reconstructed values. For a
NaN norm, every component becomes NaN. InnerProduct keeps the normalized
array in the caller and stores a NaN norm and residual. Read both formats
with the `_net8` adapters. The regular reader and `TurboQuantParams::decode`
reject NaN norms. Use finite points for a meaningful similarity ranking.

```rust
use dbreeze::{DBreezeEngine, Result};
use dbreeze::vector::{Net8TurboQuantParams, Net8VectorTableParameters};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let p = Net8VectorTableParameters::<f32>::default();
    p.turbo_quant.as_ref().unwrap().set(Net8TurboQuantParams {
        mode: 1, bit_width: 4, random_seed: 42,
    });
    let mut points = [(1, Some(vec![f32::INFINITY, 1.0, -2.0]))];
    {
        let mut tx = db.get_transaction()?;
        tx.vectors_insert_ieee_net8("q", Some(&mut points), Some(&p))?;
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    let (_, values) = tx.vectors_get_all_net8("q", Some(&p), true)?
        .next().unwrap()?;
    assert!(values.unwrap().iter().all(|v| v.is_nan()));
    assert!(tx.vectors_get_all::<f32>("q", true)?.next().unwrap().is_err());
    Ok(())
}
```

Reading a historical NaN for inspection is separate from using it in a search.
`verify_vector_table` checks the graph structure without reading the
coordinates. To audit values, enumerate the actual points.

```rust
use dbreeze::{Result, Transaction};

fn nonfinite_ids(tx: &Transaction<'_>, name: &str) -> Result<Vec<i64>> {
    let mut ids = Vec::new();
    for row in tx.vectors_get_all::<f32>(name, false)? {
        let (id, point) = row?;
        if point.iter().any(|x| !x.is_finite()) {
            ids.push(id);
        }
    }
    Ok(ids)
}
```

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.vectors_insert("items", &[(17, vec![1_f32, 0.0])])?;
    let mut q = [3_f32, -4.0, f32::INFINITY];
    assert!(tx.vectors_search_similar_net8("items", &mut q, 1, None, true).is_err());
    assert!(q[2].is_infinite());
    let mut q = [f32::INFINITY, -3.0];
    assert!(tx.vectors_search_similar("items", &q, 1, true).is_err());
    assert!(tx.vectors_search_similar_net8("items", &mut q, 1, None, true).is_err());
    Ok(())
}
```

The CLR starts enumeration on the first `MoveNext`. For the same timing
use `vectors_get_all_iter_net8`, `vectors_get_by_external_id_iter_net8`
or `vectors_search_similar_iter_net8`. The first `next()` binds the table
settings and checks ownership. An error is returned as one iterator item.
Dropping an unstarted search leaves the caller's coordinates untouched.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    let mut points = [(17, vec![1_f64, 0.0])];
    tx.vectors_insert_net8("items", Some(&mut points), None)?;
    let mut q = [3_f64, 4.0];
    drop(tx.vectors_search_similar_iter_net8("items", &mut q, 1, None, true));
    assert_eq!(q, [3.0, 4.0]);
    let first = tx.vectors_search_similar_iter_net8("items", &mut q, 1, None, true)
        .next().transpose()?.unwrap();
    assert_eq!(first.0, 17);
    assert_eq!(q, [3.0, 4.0]);
    Ok(())
}
```

Keep bucket sizes positive and specify a supported mode. Check table
integrity with `verify_vector_table` after importing a legacy index.

### Replacing a vector

Set the parameters on every transaction. Soft deletion hides the old graph
node from filtered queries. A subsequent insert for that ID adds a node
and updates the coordinate lookup. The history count is a count of nodes.
A removed node can still lead to live neighbors. When `ignore_deleted`
is true only live nodes consume result slots. With the flag off, only
the most recent address of a deleted ID can appear in the results.

```rust
use dbreeze::{DBreezeEngine, Result, vector::VectorTableParameters};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let params = VectorTableParameters {
        quantity_of_logical_processors_to_compute: 1,
        ..Default::default()
    };
    {
        let mut tx = db.get_transaction()?;
        tx.set_vector_table_parameters("v", params)?;
        tx.vectors_insert("v", &[(7, vec![1.0_f32, 0.0])])?;
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.set_vector_table_parameters("v", params)?;
        tx.vectors_remove("v", &[7])?;
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    tx.set_vector_table_parameters("v", params)?;
    tx.vectors_insert("v", &[(7, vec![0.0_f32, 1.0])])?;
    tx.commit()?;
    assert_eq!(tx.vectors_count("v", false)?, 1);
    assert_eq!(tx.vectors_count("v", true)?, 1);
    assert_eq!(tx.vectors_get_by_external_id::<f32>("v", &[7], true)?,
               [(7, vec![0.0, 1.0])]);
    let hits = tx.vectors_search_similar("v", &[0.0_f32, 1.0], 10, false)?;
    assert_eq!(hits, [(7, 0.0)]);
    Ok(())
}
```

Search is approximate. Test recall on held-out queries against a full scan.
With equal distances, the order follows the reference priority queues for
a single worker. Avoid assuming that the lower ID sorts first. Parallel
writers may assign the same IDs to different physical buckets.

## Synchronization and diagnostics

The default reader/writer locks are non-recursive and return thread-bound guards.
An upgradeable reader may request a write lock after releasing any additional
ordinary read guard. Only DbReaderWriterLock supports upgradeable reads.
The optional MultiKeyDictionary sync field is caller-managed.

```rust
use dbreeze::{Result, diagnostic::SpeedStatistic, utils::DbReaderWriterLock};
fn main() -> Result<()> {
    let lock = DbReaderWriterLock::new();
    let reader = lock.enter_upgradeable_read_lock()?;
    {
        let _writer = lock.enter_write_lock()?;
        SpeedStatistic::start_counter("index");
        SpeedStatistic::stop_counter("index");
    }
    reader.exit_upgradeable_read_lock();
    assert_eq!(SpeedStatistic::get_counter("index").unwrap().quantity_runs(), 1);
    let lines = SpeedStatistic::print_out(Some("index"), true);
    assert_eq!(lines.len(), 1);
    SpeedStatistic::print_counter_net8(Some("index"), true)?;
    assert_eq!(SpeedStatistic::get_counter("index").unwrap().quantity_runs(), 0);
    SpeedStatistic::print_all_net8(true);
    assert!(SpeedStatistic::get_counter("index").is_none());
    Ok(())
}
```

Counter handles are shared. Clearing the entire registry stops all counters
and detaches the entries. A named reset keeps its entry. The methods
`print_counter_net8` and `print_all_net8` write to stdout only when
`SpeedStatistic::set_to_console(true)` is in effect. They take the sample
and apply the requested reset before output. The default is silent.
Use `print_out` or `print_named_net8` to return formatted text directly.
Use `same_counter` to check if two handles share the same stopwatch.
`SpeedStatistic::print_named_net8(None, false)` reports a null name.
`SpeedStatistic::print_out(None, false)` reports all counters.

`Net8ReaderWriterLock` and `Net8ReaderWriterSpinLock` pair each entry
with an explicit exit on the same thread. If disposal fails because you
still hold the lock or there are waiters, release the lock and retry.
Successful disposal rejects new entries. Use the guard-based locks for
automatic cleanup.

```rust
use dbreeze::{Result, utils::{LockError, Net8ReaderWriterLock}};
fn main() -> Result<()> {
    let lock = Net8ReaderWriterLock::new();
    lock.enter_read_lock()?;
    let retry = lock.enter_read_lock();
    lock.exit_read_lock()?;
    assert_eq!(LockError::from_io(&retry.unwrap_err()), Some(LockError::Recursion));
    lock.dispose()?;
    Ok(())
}
```

## GZip

Use `gzip_decompress` for strict validation of concatenated GZip data. Its size bound
covers all members together. An empty result is None. For a single
DBreeze record, `utils::gunzip` reads only the first member.

```rust
use dbreeze::{Result, utils::compression::{gzip, gzip_decompress}};

fn main() -> Result<()> {
    let mut stream = gzip(b"one")?;
    stream.extend(gzip(b"two")?);
    assert_eq!(gzip_decompress(&stream, 6)?, Some(b"onetwo".to_vec()));
    assert!(gzip_decompress(&stream, 5).is_err());
    assert_eq!(gzip_decompress(&gzip(b"")?, 0)?, None);
    Ok(())
}
```

Use `gzip_compress_net8` for the Windows x64 .NET 8 GZip representation
on all supported targets. The test corpus compares full members, including
the DEFLATE bit stream. Other .NET runtimes may use a different encoder.
The internal storage codec remains independent.
`gzip_decompress_net8` also accepts an optional argument and reports
`FieldError::ArgumentNull` for None. Both decoders require a complete
trailer for each member. Ordinary trailing bytes are ignored. A lone 1F
starts an incomplete header and is rejected.

```rust
use dbreeze::{Result, utils::compression::{gzip_compress_net8, gzip_decompress_net8, gzip_decompress}};

fn main() -> Result<()> {
    let stream = gzip_compress_net8(Some(b"ABC"))?;
    let partial = &stream[..stream.len()-2];
    assert!(gzip_decompress(partial, 3).is_err());
    assert!(gzip_decompress_net8(Some(partial), 3).is_err());
    Ok(())
}
```

## Brotli

Optimal selects H54 for arrays and the explicit MemoryStream adapters
when the remaining input is at least 1 MiB. Files and generic readers use
H4 regardless of the total length. They may buffer up to 1 MiB before
encoding. Large inputs use an 8 MiB history buffer per operation. The same
input can compress differently through the array and stream APIs.
Optimal retains full histogram counts for large blocks. SmallestSize uses
a 256 KiB input block. Since 0.84.0 it partitions literals and scores
histograms with mixed-precision logarithms and 64-bit accumulated costs
for a buffered meta-block. Since 0.85.0 SmallestSize selects commands in
two passes and tracks the preceding 127 unfinished
tree positions at input block boundaries. Since 0.86.0 the first buffered
meta-block supports a sliding 4 MiB history and separate partitions for
literals, command codes and distance codes. Since 0.87.0 these choices
also apply after automatic flushes. The encoder carries the pending bits,
search index and recent distances across blocks. Streams start at the
current cursor.
The level targets compression ratio. Inputs beyond the test corpus may
produce different output bytes from .NET even when both streams decode
to the same original data.

Pass a maximum output length for decompression. Compressed bytes can differ
across implementations. Use a separate destination and discard partial output
on error. Synchronous streams stay open. The asynchronous methods offload
work to a thread and accept a cloneable CancellationToken. Limit concurrency
and request cancellation explicitly before abandoning a task.

```rust
use dbreeze::{Result, utils::{CompressionBrotli, CompressionLevel}};
fn main() -> Result<()> {
    let raw = b"example data";
    let packed = CompressionBrotli::compress_bytes(raw, CompressionLevel::Optimal)?;
    assert_eq!(CompressionBrotli::decompress_bytes(&packed, raw.len())?, raw);
    Ok(())
}
```

The `*_net8` methods accept nullable inputs and signed compression levels.
Use 0 for Optimal, 1 for Fastest, 2 for NoCompression and 3 for SmallestSize.
The .NET 1.144 adapter treats an empty input as empty output. A nonempty
input must contain a complete Brotli stream. It stops after the first stream.
Stream compression takes the writer and decompression takes the reader,
even on a codec error. Await the asynchronous call to recover the other
handle. Discard any bytes already delivered to a stream on error.

File adapters open the source for reading and writing, then validate the
compression level, cancellation and destination in order. The default
`BrotliFileMode::PreserveOnEarlyError` follows DBreeze.Net8 1.144. Both
decompression and cancellable compression stage up to nine 128 KiB pages.
Additional output goes into a private file beside the destination.
Cancellation before publication or an incomplete stream keeps the previous
file intact and leaves a missing destination absent. Once publication starts,
cancellation is ignored. Publication writes through the original file handle
to preserve hard links. An I/O failure during that write can leave partial
output. Use distinct source and destination files.

The explicit `BrotliFileMode::Create` option replays historical destructive
file creation on disposable outputs. It can erase a file even on failure.

```rust
use dbreeze::{Result, utils::{CancellationToken, CompressionBrotli}};
use std::path::PathBuf;

async fn decode_file(
    compressed: PathBuf,
    output: PathBuf,
    token: CancellationToken,
) -> Result<u64> {
    CompressionBrotli::decompress_file_async_net8(
        Some(compressed), Some(output), 8 * 1024 * 1024, token,
    ).await
}
```

```rust
use dbreeze::{Result, utils::CompressionBrotli as B};
fn main() -> Result<()> {
    let encoded = B::compress_bytes_net8(Some(b"abc"), 1)?;
    let mut source = Some(encoded.as_slice());
    let mut dest = Some(Vec::new());
    assert_eq!(B::decompress_stream_net8(&mut source, &mut dest, 3)?, 3);
    assert!(source.is_none());
    assert_eq!(dest.unwrap(), b"abc");
    Ok(())
}
```

Use `compress_memory_stream_net8` or `compress_memory_stream_async_net8`
for a .NET MemoryStream. They encode the remaining bytes from the current
Cursor position in a single input operation. Generic stream methods
preserve short read boundaries. File input uses 128 KiB reads. These
differences affect Fastest and NoCompression output.

```rust
use dbreeze::{Result, utils::CompressionBrotli as B};
use std::io::Cursor;
fn main() -> Result<()> {
    let mut cursor = Cursor::new(b"skip-data".to_vec());
    cursor.set_position(5);
    let mut input = Some(cursor);
    let mut output = Some(Vec::new());
    let bytes = B::compress_memory_stream_net8(&mut input, &mut output, 1)?;
    assert_eq!(bytes as usize, B::compress_bytes_net8(Some(b"data"), 1)?.len());
    assert_eq!(input.unwrap().position(), 9);
    assert!(output.is_none());
    Ok(())
}
```

### Direct writes and nullable raw keys

Use `add` for ordinary byte keys. The raw `*_net8` methods take nullable
keys. A null key passed to `add_net8` or either null key passed to
`change_key_net8` fails with `NullKey`. Earlier writes and the original
key survive invalid arguments, including an out-of-range partial offset.
`root.get_key_core` follows the generation map. It can return a terminal
link without the value even when eager reads are requested.
Use `row.key_bytes()` to distinguish a null field from an empty key.
A lazy scan preserves an empty terminal key at end of file.

```rust
use dbreeze::{Configuration, Result, liana_trie::LTrie,
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut tree = LTrie::new(store)?;
    let (link, replaced) = tree.add_net8(Some(b"a"), Some(b"value"), false)?;
    assert!(!replaced);
    tree.add(b"ab", None, false)?;
    tree.commit()?;
    let root = tree.get_trie_read_node();
    let mut row = root.get_key_core(Some(b"a"), false)?;
    assert_eq!(row.link_to_value(), link);
    assert_eq!(row.read_full_value(true)?.as_deref(), Some(&b"value"[..]));
    tree.add_net8(Some(b"draft"), None, false)?;
    assert!(tree.add_partially_net8(Some(b"a"), Some(b"!"), u32::MAX).is_err());
    assert_eq!(tree.count(false), 3);
    assert!(tree.add_net8(None, None, false).is_err());
    assert_eq!(tree.count(false), 3);
    Ok(())
}
```

### Direct root changes

Use `tree.edit_root()` for LTrieRootNode writes. This editor borrows the
table's single active draft exclusively. A direct root operation leaves
earlier edits in the draft on error. Even a failed rename to an oversized
destination can remove the source. Call `rollback` before continuing.
Dropping the editor returns the draft to its owner. After `remove_all(true)`,
acquire another editor before accessing rows. The old view rejects stale
links. Use an ordinary table transaction when version changes must be
published to other readers.

```rust
use dbreeze::{Configuration, Result, liana_trie::LTrie,
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut tree = LTrie::new(store)?;
    let mut root = tree.edit_root();
    root.add_key(Some(b"old"), Some(b"value"), false)?;
    root.commit()?;
    root.change_key(Some(b"old"), Some(b"new"))?;
    root.transactional_commit()?;
    root.transactional_rollback()?;
    assert!(root.get_key(Some(b"old"), true)?.exists());
    assert_eq!(tree.count(true), 1);
    Ok(())
}
```

### Dynamic blocks in a direct trie

Keep the latest 16-byte address returned by `insert_data_block` in the
same table. A shorter update can leave bytes accessible at the old length.
Use `insert_data_block_net8` and `select_data_block_net8` for the CLR array
overloads. The entire address must fit the pointer width. For a nested
table, the limit is the smaller of five bytes and the master width.
Only use addresses issued by the same table. Empty updates retain
existing capacity when overwrites are allowed.

```rust
use dbreeze::{Configuration, Result, liana_trie::LTrie,
              storage::{StorageLayer, TrieSettings}};
fn main() -> Result<()> {
    let store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut tree = LTrie::new(store)?;
    let address = tree.insert_data_block_net8(None, Some(b"data"))?;
    tree.commit()?;
    let short = tree.insert_data_block_net8(Some(&address), Some(b"hi"))?;
    assert_eq!(tree.select_data_block_net8(Some(&short), false)?, Some(b"hi".to_vec()));
    tree.rollback()?;
    assert_eq!(tree.select_data_block(&address, true)?, Some(b"data".to_vec()));
    Ok(())
}
```

### Manually prepared participants

Use an engine transaction for ordinary writes. `TransactionsJournal` also
accepts prepared `Transactable` instances held in an `Arc<Mutex<_>>`.
Register and finish a number on the same journal handle. Release the
participant lock before calling either method. The caller coordinates
exclusive access, preparation and any rollback before the commit decision.
The journal checks all built-in tries before recording a decision or
finishing the first participant. If one still needs preparation, prepare
it and retry the group, or cancel the group and roll back the drafts.
Only tables registered in the schema can be recovered automatically.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result, TransactionsJournal,
              liana_trie::LTrie, storage::{StorageLayer, TrieSettings}};
use std::sync::{Arc, Mutex};
fn main() -> Result<()> {
    let engine = DBreezeEngine::memory()?;
    let journal = TransactionsJournal::new(&engine);
    let id = journal.get_transaction_number()?;
    let storage = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let mut trie = LTrie::new(storage)?;
    trie.table_name = "events".into();
    trie.add(b"event", Some(b"ok"), false)?;
    trie.itr_commit()?;
    let table = Arc::new(Mutex::new(trie));
    journal.add_table_for_transaction(id, table.clone())?;
    journal.finish_transaction(id)?;
    assert_eq!(table.lock().unwrap().count(true), 1);
    Ok(())
}
```

Use `Net8TransactionsJournal` for the standalone .NET constructor. In
memory it owns a separate counter and a separate marker table. It rejects a
second disk writer. `from_remote` requires a connected remote engine. Rust
shares the remote storage and allocates marker IDs from the engine's
sequence. Each handle can use its own transaction numbers independently.
Only schema-backed participants enter this shared recovery journal.
DBreeze.Net8 1.145 and Rust reuse the engine's active journal without
opening additional remote files. Disposing either handle leaves the owner
connected. A new handle rejects a missing or replacement communicator
before contacting the server. Identity is checked using the same `Arc`.
Existing handles keep their original owner. The journal always uses the
engine's original folder. A different storage mode in the shared Rust
configuration fails when the journal constructor reads that field. In
.NET 1.145 the setter rejects the change immediately.

After an interruption, open the owning database with the original
storage settings. Recovery validates the complete set of decisions
before clearing any participant marker. Preserve all three files of
each table and the journal until recovery succeeds. When a committed
participant has a nonempty helper, recovery also recycles rollback logs
of 131072 bytes or larger. Ordinary startup resets the system journal
to a 64-byte root and two empty companion files. Registered storage
retains its approved file identities and can reuse an empty journal.

Use `Net8TransactionsJournal::open_standalone_replay_net8(&db)`
**only on disposable copies** to reproduce the earlier Rust storage
selection and test historical 1.143 handles. It may create or open a
separate journal under the original folder. A replacement transport
must point to an independent database. This probe leaves an existing
remote journal intact. Open the owning database for actual recovery.

For .NET compatibility experiments on **disposable copies only**,
`Net8TransactionsJournal::recover_standalone_net8(&mut db)` reproduces
constructor recovery after a switch to an independent disk or remote
journal. It resolves file numbers through the engine's existing schema
and uses the placement settings captured at the start of the call.
Unknown names and MEMORY overrides are skipped. The constructor can then
erase the entire decision even if some participants still need it. A
schema mismatch can lose committed writes. Keep the engine idle, close
persistent user tables and use a single owner. A recovery error disables
the engine with `TransactionsCoordinator.RestoreNotFinishedTransaction`.

This historical test creates its own empty directory. A failed callback
leaves a marker for a name missing from the in-memory schema. The ordinary
constructor rejects the storage switch. Only explicit recovery on this
disposable copy discards the marker.

```rust
use dbreeze::{DBreezeEngine, Net8Configuration, Net8TransactionsJournal, StorageMode};
use std::sync::{Arc, RwLock};

fn main() -> dbreeze::Result<()> {
    let root = std::path::Path::new(".artifacts");
    std::fs::create_dir_all(root)?;
    let dir = root.join(format!("journal-recovery-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir)?;
    let config = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        dbreeze_data_folder_name: Some(dir),
        ..Default::default()
    }));
    let mut db = DBreezeEngine::with_shared_config_net8(Some(config.clone()))?;
    config.write().unwrap().storage = StorageMode::Disk as i32;
    {
        let log = Net8TransactionsJournal::open_standalone_replay_net8(&db)?;
        log.add_callback(1, "unknown".into(), || Err(std::io::Error::other("interrupted")))?;
        assert!(log.finish_transaction(1).is_err());
    }
    assert!(Net8TransactionsJournal::new(&db).is_err());
    drop(Net8TransactionsJournal::recover_standalone_net8(&mut db)?);
    drop(Net8TransactionsJournal::recover_in_order_net8(&mut db)?);
    let reopened = Net8TransactionsJournal::open_standalone_replay_net8(&db)?;
    assert_eq!(reopened.get_transaction_number(), 1);
    Ok(())
}
```

On a disposable copy with a single owner, use
`Net8TransactionsJournal::recover_in_order_net8(&mut db)` to reproduce
the historical 1.143 order for a redirected journal. The call
above runs on the empty journal left by the preceding recovery. With
pending decisions, this mode parses one decision at a time in key
order and visits repeated names again. A later error can leave earlier
rollback markers cleared. If the schema names a missing file, this
mode can create an empty table and erase the decision. For a check of
all known persistent roots before changing markers, use
`recover_standalone_net8`. For normal recovery open the database through
its own engine.

For a connected `DBreezeRemoteEngine` use
`Net8TransactionsJournal::recover_remote_in_order_net8(&mut remote)`
after switching the shared configuration to a separate server or disk.
It refuses the original server and does not start a lazy connection.

An independent standalone journal larger than 10 MiB can shrink to a
64-byte root when the last physical decision is removed. Registering
a callback alone does not create a durable decision. If a reset fails, discard
the handle. A failed reset can occur after callbacks have finished.
Check the durable decision before retrying external work. For a remote
server, release the connection to reclaim references after a lost
delete request.

Only for an isolated, disposable RemoteInstance server, use
`Net8TransactionsJournal::from_remote_replay_net8(&mut remote)` to
reproduce the .NET 1.143 constructor's reset of the empty journal. It requires
an established connection and exclusive access. On the original
transport it recreates the empty journal, invalidating the engine's
current handle. A write to one table can still succeed. A subsequent
two-table commit can fail with `TableNotOperableException` and disable
the engine. Even a rejected delete request during construction disables
the owner with `TransactionsCoordinator.RestoreNotFinishedTransaction`.
A successful return from disposal does not confirm that the server
closed the handle. Drop the failed engine and reopen the database to
recover. Use `from_remote` in normal code.

```rust
use dbreeze::{Configuration, DBreezeRemoteEngine, Net8TransactionsJournal};
use dbreeze::remote::{Remote, RemoteTablesHandler};
use dbreeze::exceptions::TableNotOperableException;
use std::sync::Arc;

fn main() -> dbreeze::Result<()> {
    let path = std::path::Path::new(".artifacts").join(format!(
        "journal-example-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let mut remote = DBreezeRemoteEngine::new(Configuration {
        remote: Some(Remote(Arc::new(RemoteTablesHandler::new(path)?))),
        ..Default::default()
    });
    assert!(Net8TransactionsJournal::recover_remote_in_order_net8(&mut remote).is_err());
    drop(remote.get_transaction()?);
    drop(Net8TransactionsJournal::from_remote_replay_net8(&mut remote)?);
    let mut tx = remote.get_transaction()?;
    tx.synchronize_tables(&["a", "b"])?;
    tx.insert("a", 1_i32, 2_i32)?;
    tx.insert("b", 1_i32, 3_i32)?;
    let error = tx.commit().unwrap_err();
    assert!(error.get_ref().unwrap().is::<TableNotOperableException>());
    assert!(!remote.is_operable());
    Ok(())
}
```

For normal use, bind the remote transport before opening the engine.
The existing handle retains that owner if the shared field changes.

```rust
use dbreeze::{DBreezeRemoteEngine, Net8Configuration, Net8TransactionsJournal, Result,
              StorageMode, remote::{Remote, RemoteTablesHandler}};
use std::sync::{Arc, RwLock};
fn main() -> Result<()> {
    let root = format!(".artifacts/example/journal-{}", std::process::id());
    let endpoint = Arc::new(RemoteTablesHandler::new(root)?);
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::RemoteInstance as i32,
        dbreeze_data_folder_name: Some("events".into()),
        ri_communicator: Some(Remote(endpoint)),
        ..Default::default()
    }));
    let db = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
    drop(db.get_transaction()?);
    let log = Net8TransactionsJournal::from_remote(&db)?;
    settings.write().unwrap().ri_communicator = None;
    assert!(Net8TransactionsJournal::from_remote(&db).is_err());
    let id = log.get_transaction_number();
    log.add_callback(id, "events".into(), || Ok(()))?;
    log.finish_transaction(id)?;
    log.dispose()
}
```

A callback error keeps the group. Retry on the same handle to resume with
the first callback that failed. A callback can have side effects before
returning an error, so make that callback safe to retry. Concurrent or
recursive completion of the same number is rejected. Adding or removing
participants after the decision is rejected as well. The cursor is local
to the handle. Release participant locks before registration and completion.

```rust
use dbreeze::{DBreezeEngine, Net8TransactionsJournal, Result};
use std::sync::atomic::{AtomicUsize, Ordering};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let calls = AtomicUsize::new(0);
    let journal = Net8TransactionsJournal::new(&db)?;
    let id = journal.get_transaction_number();
    journal.add_callback(id, "events".to_owned(), || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })?;
    journal.finish_transaction(id)?;
    journal.finish_transaction(id)?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    journal.dispose()
}
```

### Shared references and copying

Use `DeepCopy` for supported owned types. Custom structs implement
`copy_with` explicitly. Describe which fields to copy and omit callbacks
as appropriate. Reuse a `DeepCopyByExpressionTrees` context across roots to
preserve shared references. A fresh context reads the latest source data.
Busy cells or mutexes return an error. Break strong cycles before dropping
the graph to avoid reference-count leaks.

```rust
use dbreeze::{Result, utils::DeepCopyByExpressionTrees};
use std::sync::{Arc, Mutex};
fn main() -> Result<()> {
    let shared = Arc::new(Mutex::new(vec![10_i32, 20]));
    let mut copies = DeepCopyByExpressionTrees::default();
    let first = copies.deep_copy_by_expression_tree(&shared)?;
    let second = copies.clone_by_expression_tree(&shared)?;
    assert!(Arc::ptr_eq(&first, &second));
    assert!(!Arc::ptr_eq(&first, &shared));
    first.lock().unwrap().push(30);
    assert_eq!(shared.lock().unwrap().len(), 2);
    Ok(())
}
```

A `DbObject` erases its concrete type. The copier recognises primitive
numbers, text wrappers, bytes and nested `Vec<Option<DbObject>>` values
at runtime. Use `register_object_type` for another concrete type that
implements `DeepCopy`. Register the full type, including smart pointers.
The registration stays in this context when you call `clear`. Unknown
types return `ErrorKind::Unsupported` and unwind the current copy.

Since 0.83.0 use `utils::RectangularArray<T>` for a zero-based CLR array
with a fixed length per dimension. The flat slice uses row-major order.
The copier visits the first dimension in the inner loop, as the CLR
expression does. The shape can have 1–32 dimensions. A zero dimension
keeps the shape even when the data slice is empty. The constructor checks
the rank, dimension lengths, product and element count before indexing.

```rust
use dbreeze::{Result, data_types::DbObject, utils::{DeepCopy, RectangularArray}};

fn main() -> Result<()> {
    let source = RectangularArray::from_vec([2, 3], vec![1_i32, 2, 3, 4, 5, 6])?;
    let boxed: DbObject = Box::new(source);
    let cloned = boxed.deep_copy()?;
    let mut grid = cloned.downcast::<RectangularArray<i32>>().unwrap();
    assert_eq!(grid.shape(), [2, 3]);
    *grid.get_mut(&[1, 0]).unwrap() = 99;
    assert_eq!(grid.as_slice(), [1, 2, 3, 99, 5, 6]);
    assert_eq!(grid.get(&[0, 3]), None);
    assert_eq!(boxed.downcast_ref::<RectangularArray<i32>>().unwrap().get(&[1, 0]), Some(&4));
    Ok(())
}
```

For shared arrays inside `DbObject`, wrap the grid in `Rc<RefCell<_>>`
or, for typed scalar elements, `Arc<Mutex<_>>`. Use `Option<T>` for
nullable values. Clear any strong back edges when releasing cyclic grids.

Since 0.90.0 use `from_vec_with_bounds` to keep signed CLR coordinates.
Pass lengths, lower bounds and elements in row-major order. Use `get_clr`
and `get_clr_mut` for the original coordinates. The existing `get` and
`get_mut` methods take zero-based offsets relative to the first element.
Bounds survive copying, including empty dimensions.

```rust
use dbreeze::{Result, utils::{DeepCopy, RectangularArray}};

fn main() -> Result<()> {
    let a = RectangularArray::from_vec_with_bounds([2, 2], &[-1, 5], vec![1, 2, 3, 4])?;
    let mut b = a.deep_copy()?;
    assert_eq!(b.lower_bounds(), [-1, 5]);
    *b.get_clr_mut(&[0, 6]).unwrap() = 99;
    assert_eq!(b.get(&[1, 1]), Some(&99));
    assert_eq!(a.get_clr(&[0, 6]), Some(&4));
    Ok(())
}
```

In DBreeze.Net8, copying an array of mutable references with nonzero
lower bounds can fail and leave a partial copy in the caller's dictionary.
Discard that dictionary on error. By default Rust walks the actual
elements and undoes registrations made by a failed call.

Use `register_reference_array_net8::<T>()` in a separate context when
reproducing this CLR behavior. T is the cell type, including any Option.
Wrap a `RectangularArray<T>` or a `Vec<T>` in `Rc<RefCell<_>>`,
`Arc<Mutex<_>>` or `Arc<RwLock<_>>`. Use shared handles for mutable
objects stored in the cells. Register each reference cell type used
by the parent and child arrays. Leave scalar and string arrays alone.

```rust
use dbreeze::{Result, utils::{DeepCopyByExpressionTrees, FieldError, RectangularArray}};
use std::{cell::RefCell, rc::Rc};

fn main() -> Result<()> {
    type Cell = Rc<RefCell<Vec<i32>>>;
    let value = Rc::new(RefCell::new(vec![7]));
    let array = Rc::new(RefCell::new(RectangularArray::from_vec_with_bounds(
        [2], &[-1], vec![value.clone(), value.clone()],
    )?));
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_reference_array_net8::<Cell>();
    let error = copies.deep_copy_by_expression_tree(&array).unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::IndexOutOfRange));
    // Index 0 was copied. The next index, 1, fell outside [-1, 0].
    let partial = copies.clone_by_expression_tree(&array)?;
    let data = partial.borrow();
    assert!(Rc::ptr_eq(data.get_clr(&[-1]).unwrap(), &value));
    assert!(!Rc::ptr_eq(data.get_clr(&[0]).unwrap(), &value));
    Ok(())
}
```

In this replay context a retry can expose the original mutable cells.
If a child copy fails, its parent keeps the original child at the failed
assignment. Retrying the child itself retrieves the partial copy.
`clear()` releases registry entries and keeps type registrations.
Use a new default context to return to ordinary copying.

Use `register_plain_object_net8()` to model the exact CLR type
`System.Object` with `Rc<()>`, `Arc<()>`, `Rc<RefCell<()>>`,
`Arc<Mutex<()>>` or `Arc<RwLock<()>>`. An unbound reference produces
a fresh object on every visit. Explicit bindings take precedence.
Adding a binding later leaves existing copies of containers unchanged.
The default context preserves shared references.

```rust
use dbreeze::utils::DeepCopyByExpressionTrees;
use std::rc::Rc;

fn main() -> dbreeze::Result<()> {
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_plain_object_net8();
    let x = Rc::new(());
    let first = copies.deep_copy_by_expression_tree(&x)?;
    let second = copies.clone_by_expression_tree(&x)?;
    assert!(!Rc::ptr_eq(&first, &second));
    assert_eq!(copies.len(), 0);
    copies.bind_rc(&x, first.clone())?;
    assert!(Rc::ptr_eq(&first, &copies.clone_by_expression_tree(&x)?));
    Ok(())
}
```

Since 0.76.0 the built-in copier recognises jagged arrays in `DbObject`.
Use `Vec<Vec<T>>` for owned rows or `Vec<Option<Vec<T>>>` when a row
can be null. Wrap T in Option separately for nullable elements.
Use a shared wrapper at both levels to preserve row identity.
Since 0.112.0 the built-in jagged array types include `DbObject` and
`Option<DbObject>`. With `Array<T> = Rc<RefCell<Vec<T>>>`, use
`Array<Option<Array<Option<DbObject>>>>` for a heterogeneous grid with
nullable rows and cells. Break strong cycles before dropping the graph.

```rust
use dbreeze::{Result, data_types::DbObject, utils::DeepCopy};
use std::{cell::RefCell, rc::Rc};

fn main() -> Result<()> {
    type Array<T> = Rc<RefCell<Vec<T>>>;
    type Grid = Array<Option<Array<u8>>>;
    let row = Rc::new(RefCell::new(vec![7u8, 8]));
    let grid: Grid = Rc::new(RefCell::new(vec![Some(row.clone()), None, Some(row.clone())]));
    let boxed: DbObject = Box::new(grid);
    let copied = boxed.deep_copy()?;
    let rows = copied.downcast_ref::<Grid>().unwrap().borrow();
    let first = rows[0].as_ref().unwrap();
    assert!(Rc::ptr_eq(first, rows[2].as_ref().unwrap()));
    assert!(rows[1].is_none());
    row.borrow_mut().clear();
    assert_eq!(&*first.borrow(), &[7, 8]);
    Ok(())
}
```

Since 0.68.0 the built-in copier also recognises typed arrays inside
`DbObject`. Use `Vec<T>` or `Vec<Option<T>>` for bool, char, 8 to 64 bit
integers, f32, f64, String, Utf16Unit, Utf16String, Guid, DateTime, Decimal
and DecimalBits. Use `Utf16Unit` for CLR char values, including unpaired
surrogates. For shared mutable arrays wrap the vector in `Rc<RefCell<_>>`
or `Arc<Mutex<_>>`. A copy reached through a typed handle has the same
identity as the copy reached through the boxed handle in the same context.

```rust
use dbreeze::{Result, data_types::DbObject, utils::DeepCopyByExpressionTrees};
use std::sync::{Arc, Mutex};
fn main() -> Result<()> {
    type Column = Arc<Mutex<Vec<Option<i64>>>>;
    let numbers = Arc::new(Mutex::new(vec![Some(17_i64), None]));
    let boxed: DbObject = Box::new(numbers.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    let result = copies.clone_by_expression_tree(&boxed)?;
    let column = result.downcast_ref::<Column>().unwrap();
    numbers.lock().unwrap().clear();
    assert_eq!(*column.lock().unwrap(), [Some(17), None]);
    assert!(Arc::ptr_eq(column, &copies.deep_copy_by_expression_tree(&numbers)?));
    Ok(())
}
```

```rust
use dbreeze::{Result, data_types::DbObject, utils::DeepCopyByExpressionTrees};
use std::{cell::RefCell, rc::Rc};
fn main() -> Result<()> {
    type Record = Rc<RefCell<(i32, String)>>;
    let item = Rc::new(RefCell::new((7, String::from("first"))));
    let fields: Vec<Option<DbObject>> = vec![
        Some(Box::new(item.clone())), None, Some(Box::new(42_u32)),
    ];
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_object_type::<Record>();
    let result = copies.clone_by_expression_tree(&fields)?;
    let record = result[0].as_ref().unwrap().downcast_ref::<Record>().unwrap();
    item.borrow_mut().1.clear();
    assert_eq!(record.borrow().1, "first");
    assert!(Rc::ptr_eq(record, &copies.deep_copy_by_expression_tree(&item)?));
    assert!(result[1].is_none());
    Ok(())
}
```

Use `bind_rc` or `bind_arc` before the first traversal to supply an
existing destination. Mutable nodes behind `RefCell`, `Mutex` or
`RwLock` support back edges with a default value during construction.
Shared immutable owners are copied once, except for strings which keep
their identity. Start a cycle at a mutable node. A back edge to an
unfinished immutable owner returns an error. On error the context removes
new bindings and breaks cycles in newly created mutable nodes.

```rust
use dbreeze::{Result, utils::DeepCopyByExpressionTrees};
use std::sync::{Arc, RwLock};
fn main() -> Result<()> {
    let source = Arc::new(RwLock::new(1_i32));
    let target = Arc::new(RwLock::new(5_i32));
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_arc(&source, target.clone())?;
    let pair = copies.deep_copy_by_expression_tree(&(source.clone(), source.clone()))?;
    assert!(Arc::ptr_eq(&pair.0, &target));
    assert!(Arc::ptr_eq(&pair.0, &pair.1));
    copies.clear();
    assert_eq!(*copies.clone_by_expression_tree(&source)?.read().unwrap(), 1);
    Ok(())
}
```

Use a concrete key or value type. The erased `data_types::DbObject`
matches the System.Object rejection for a standalone field. Inside an
object array, conversion uses the runtime type of the element.
For caller-defined Bloom
hashes, `utils::bloom::HashFunction::new` accepts a synchronous closure.
Async delegate calls return an unsupported-operation error on .NET 8.

## Backups, constraints and verification

For an offline copy, complete recovery at the original location, stop all
clients and close the engine. Copy the full database and all alternative
directories together, including the schema, journal, resources, deferred
queue and each table's `.rol` and `.rhp` files. Check that the copy's
placement rules cannot redirect writes to the original files. Verify the
copy independently before retiring the original.

When continuing an existing physical backup chain through offline registration
changes, supply `Some(&backup)` with the original settings and an existing
absolute archive directory. Close the previous writer first. Passing `None`
omits that change from the archive. A restore writes numbered files to one
directory. Verify the destination rules and registration before opening it.
Keep MEMORY tables in memory even if the disk files now use a single folder.

### Restore listeners

Relative archive paths bind when configured. Restore resolves both directories
at the start of each run, before callbacks. Use a fresh, isolated destination.
Concurrent or recursive restoration through the same instance fails. A failed
run releases the instance. Discard its incomplete destination before retrying.

For one listener use `restore_with_progress`. Use `on_restore()` to register
several handlers in order and unsubscribe individual registrations.
Keep each returned token if you need to remove that registration. The
scoped event list can borrow local variables. Drop the list to release
its listeners. Start the restore through the same list.

```rust
use dbreeze::{Result, backup::BackupRestorer};

fn restore(input: &str, output: &str) -> Result<bool> {
    let restorer = BackupRestorer::new(input, output);
    let mut finished = false;
    {
        let mut events = restorer.on_restore();
        let log = events.subscribe(|p| println!("{}%", p.readiness_in_procent));
        events.subscribe(|p| finished = p.finished);
        assert!(events.unsubscribe(&log));
        events.start_restoration()?;
    }
    Ok(finished)
}
# fn main() { let _ = restore; }
```

Use `Net8BackupRestorer` for nullable paths and mutable progress events.
A notification takes a snapshot of the subscription list. Each listener
can change the progress object for later listeners in that notification.
Returning an error stops replay. Discard the destination on failure.

```rust
use dbreeze::{Result, backup::Net8BackupRestorer};
use std::cell::Cell;

fn main() -> Result<()> {
    let dir = std::path::PathBuf::from(".artifacts/test")
        .join(format!("backup-event-{}",std::process::id()));
    let mut r = Net8BackupRestorer::default();
    assert!(r.start_restoration().is_err());
    r.data_base_folder = Some(dir.join("restored"));
    r.backup_folder = Some(dir.join("empty"));
    let done = Cell::new(false);
    let events = r.on_restore();
    let token = events.subscribe(|p,_| {
        assert!(p.finished);
        p.readiness_in_procent = 99;
        Ok(())
    });
    events.subscribe(|p,_| {
        done.set(p.finished && p.readiness_in_procent == 99);
        Ok(())
    });
    events.start_restoration()?;
    assert!(done.get());
    assert!(events.unsubscribe(&token));
    Ok(())
}
```

A failed call to `set_backup_folder_name_net8` disables the writer and
retains the rejected path for inspection, including None. After a gap
in recording, export a fresh baseline into a separate directory.

### Continuous incremental backup

For continuous IBP, configure a new database before opening it. Use one
directory per backup chain. To start recording an existing database, export
a closed baseline first with an earlier archive name. Keep the UTC interval
constant. A new archive does not copy previous writes. Only file-backed
tables are recorded. The archive is local even with a remote transport.

```rust
use dbreeze::{Configuration, DBreezeEngine, Result, backup::{Backup, BackupRestorer}};
fn main() -> Result<()> {
    let dir = std::path::PathBuf::from(".artifacts/test")
        .join(format!("ibp-example-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let archive = dir.join("archive");
    let backup = Backup::new(&archive)?;
    backup.set_incremental_backup_file_interval_min(60)?;
    {
        let engine = DBreezeEngine::with_config(Configuration {
            folder: Some(dir.join("db")),
            backup: Some(backup.clone()),
            ..Default::default()
        })?;
        let mut tx = engine.get_transaction()?;
        tx.insert("users", 1, "Alice")?;
        tx.commit()?;
    }
    backup.dispose()?;
    let out = dir.join("restored");
    let mut finished = false;
    BackupRestorer::new(&archive, &out)
        .restore_with_progress(|progress| finished = progress.finished)?;
    assert!(finished);
    let engine = DBreezeEngine::open(out)?;
    assert_eq!(engine.get_transaction()?.count("users")?, 1);
    Ok(())
}
```

Close the archive writer and use a dedicated destination for restoration.
BackupRestorer can modify existing files. Discard the destination if replay
fails. For a strict new-directory requirement use the free restore function.

Close all engines before `backup::write_changes`. Supply a new archive path
named dbreeze_ibp_YYYYMMDDHHMMSS.ibp. Pass None for a baseline or a directory
with the prior closed snapshot for a delta. Restore an ordered chain into
a new directory with `backup::restore`. Use a database with default placement.

No production guarantee for legacy files, crash recovery under power loss,
remote server hosting, unqueued changes from older writers, arbitrary vector dimensions
or arbitrary .NET object serializers. Disk reads traverse primary nodes on demand.
Errors on unrelated branches may surface later. Use `tx.verify_table(name)?`
to walk every primary key and validate record boundaries and the root count.
This does not validate application data or all embedded indexes.

Use `Configuration::storage` to inspect the effective StorageMode. A default
Rust configuration without a folder uses memory. Set the folder and remote
transport before selecting RemoteInstance. The legacy vector_layer_config.dense
field defaults to 1000 and does not change HNSW bucket size.

In 0.45.0, use `Configuration::net8()` for the defaults of the .NET
constructor. Select memory or supply a directory before opening. The
`set_database_folder` method retains the selected storage mode. For
memory tables it sets only the path reported by Scheme. Switching back
to disk restores the path. Use `set_backup(None)` to install a fresh
inactive backup. An empty disk directory in the configuration reports
`CreateDatabaseFolder`. The string constructor `DBreezeEngine::open`
rejects empty or whitespace-only paths with `FieldError::Argument`.

```rust
use dbreeze::{Configuration, DBreezeEngine, StorageMode, Result};
fn main() -> Result<()> {
    let mut config = Configuration::net8();
    assert_eq!(config.storage(), StorageMode::Disk);
    config.set_storage(StorageMode::Memory)?;
    config.set_database_folder("test-tenant");
    config.set_backup(None);
    let engine = DBreezeEngine::with_config(config)?;
    assert!(engine.is_operable());
    Ok(())
}
```

Use `Net8Configuration` for signed fields, nullable paths, or a separately
assigned transport. It accepts a storage code of 0 for disk, 1 for memory
or 2 for RemoteInstance. Use `DBreezeEngine::with_config_net8` for local
storage. For the lazy constructor, edit the shared configuration before the
first access and drop the write guard before calling the engine. First
access captures storage settings. The constructors enable resource name tracking.

The engine captures its primary storage and folder at startup. Rust
permits direct writes to the shared configuration fields. The running
engine retains its original settings even for newly created tables.
Relative local folders use the working directory at startup. Keep the
placement rules with your deployment and supply them again on reopen.

Two MEMORY engines can share one `Arc<RwLock<Net8Configuration>>`
and still hold independent tables. With an active backup, use a separate
configuration for each live engine. Starting a second engine with the
same shared object fails with `InvalidOperation`. After the last owner
closes its files and archive, the configuration can be reused. A failed
lazy engine retains its own error. Create another engine to retry.

A remote engine may place selected user tables on the client disk or
in memory. A nonempty override is a client path, resolved separately
from the relative server root. Configure the same paths on recovery.
A copy of the server folder alone cannot restore the local participants.

For a lazy remote engine, first access binds all server files to one
`ri_communicator`. Existing transactions keep using that object after a
replacement or removal. New transactions fail with `GetTransaction`
until you restore the original Arc. Open a new engine to switch servers.
Since 0.70.0, shared .NET configurations release idle remote handles.
Since 0.71.0, the same policy applies to native Configuration with
remote storage, including a remote file wrapped by the backup writer.
Memory and local override tables stay outside this queue.
The last transaction using a table holds the channel through commit
and rollback. After it drops, the engine can close an unused handle
after 250 ms or sooner when more than eight handles are idle. A row
that still needs the file can defer closing. Reopening uses the original
transport. Keep it available for the lifetime of the engine, including
the time between transactions. The server may receive Close on a worker
thread. Do not wait for another operation on that table from a callback.
Use a single transaction across repeated commits to retain open tables.

```rust
use dbreeze::{DBreezeRemoteEngine, Result};

fn store_batches(db: &DBreezeRemoteEngine, batches: &[Vec<(i32, String)>]) -> Result<u64> {
    let mut tx = db.get_transaction()?;
    for batch in batches {
        for (id, name) in batch {
            tx.insert("users", *id, name.as_str())?;
        }
        tx.commit()?;
    }
    tx.count("users")
}
```

Set the channel before the first transaction or schema access.
Release the settings guard before accessing the engine. A busy settings
writer can cause WouldBlock, including on the first attempt to initialize.

Use `with_shared_config_net8` or `DBreezeRemoteEngine::new_net8` to
change text parameters after opening. Release the configuration write
guard before a text operation. A conflicting writer can produce WouldBlock.
Set the text configuration to Some before indexing. A null configuration
still allows plain key/value operations and unencrypted searches. Existing
terms retain their original segmentation, so changing the maximum word
size can affect searches until documents are reindexed. HNSW uses vector
table parameters independently of the legacy Dense setting.

```rust
use dbreeze::{DBreezeEngine, Net8Configuration, StorageMode};
use std::sync::{Arc, RwLock};
fn main() -> dbreeze::Result<()> {
    let settings = Arc::new(RwLock::new(Net8Configuration {
        storage: StorageMode::Memory as i32,
        ..Default::default()
    }));
    let db = DBreezeEngine::with_shared_config_net8(Some(settings.clone()))?;
    settings.write().unwrap().text_search_config.as_mut().unwrap().maximal_word_size = 8;
    let mut tx = db.get_transaction()?;
    tx.text_insert_net8(Some("notes"), Some(&[1]), Some("abcdefghijk"), None, false, 3)?;
    tx.commit()?;
    let docs = tx.text_get_documents_searchables_net8(Some("notes"), Some(&[Some(&[1])]))?;
    assert!(docs[0].1.contains("abcdefgh"));
    Ok(())
}
```

```rust
use dbreeze::{DBreezeRemoteEngine, Net8Configuration, Result, StorageMode};
use std::sync::{Arc, RwLock};
fn main() -> Result<()> {
    let settings = Arc::new(RwLock::new(Net8Configuration::default()));
    let db = DBreezeRemoteEngine::new_net8(Some(settings.clone()))?;
    settings.write().unwrap().storage = StorageMode::Memory as i32;
    let mut tx = db.get_transaction()?;
    tx.insert("users", 7, "Alice")?;
    tx.commit()?;
    assert_eq!(tx.select::<i32, String>("users", 7)?.value()?.as_deref(), Some("Alice"));
    Ok(())
}
```

Use one reservation for the entire transaction, including all of its
commit and rollback cycles. A pending sorter entry becomes a table update
when flushed. Commit flushes the sorter automatically.

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["stock", "audit"])?;
    tx.insert("stock", 1_i32, 7_i32)?;
    tx.insert_random_key_sorter("audit", 1_i32, "received")?;
    tx.commit()?;
    tx.insert("stock", 1_i32, 0_i32)?;
    tx.remove_random_key_sorter("audit", 1_i32)?;
    tx.rollback_net8()?;
    tx.commit()?;
    assert_eq!(tx.select::<i32, i32>("stock", 1)?.value()?, Some(7));
    assert_eq!(tx.select::<i32, String>("audit", 1)?.value()?.as_deref(), Some("received"));
    Ok(())
}
```

Alternative locations are matched in order. An empty path selects memory.
Startup validates all rules before creating the database directory. Use
a non-null collection, valid masks and non-null paths. A whitespace-only
path is invalid. A MEMORY database requires active backup at startup to
use a disk override. For rules supplied later, validation covers each
mask visited and the first matching destination. Changing masks affects
unbound names. A bound table retains its route and the path reported
by `get_table_path_from_table_name` even after an idle close.
Use `get_physical_table_path` for the file actually bound to an open
table. Keep placement stable when reopening a database, including during
recovery. Updating the dictionary does not move any existing files.

Status reads do not wait for storage operations. A remote transport can
consult a saved observer from its send callback. Other engine methods
can still take the engine lock. The observer reports disposal from the
start of shutdown. Wait for the owning engine to finish dropping before
reopening the database. A status value alone cannot prove that the file
handles have closed.

```rust
use dbreeze::{DBreezeEngine, Result};
fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let status = db.status();
    assert!(status.is_operable());
    drop(db);
    assert!(status.disposed());
    assert_eq!(status.db_is_operable_reason(), "DBreezeEngine.Dispose");
    Ok(())
}
```

Updates can reuse record capacity and replace changed nodes in place.
System indexes and in-memory primary indexes materialize keys. Transactional
nested roots load nodes on demand. A nested writer keeps up to 4096 decoded
nodes and releases its buffers on clear or drop. These buffers and the
per-view paths and point caches are separate from the shared engine cache.
Long-lived readers may retain old versions. Moving records and disabling
overwrites can grow the file.

## High-load checklist

- Share one engine. Keep transactions short and [reserve tables](#choosing-when-to-reserve-tables)
  before dependent reads. Drop the writer promptly to release reservations.
- Prefer [bounded or prefix scans](#ordered-reads). Load values lazily when
  skipping most of them. Try `Scan::default().eager()` when reading every value.
- Measure direct ordered writes and [RKS](#ordered-writes-and-randomkeysorter)
  through commit. Budget separately for queued payloads, [write nodes](#large-local-disk-transactions),
  [read caches](#read-cache-configuration) and temporary disk space.
- Keep serializers, text settings, vector precision and quantization parameters
  consistent across processes. Use stable application IDs for external links.
- Before maintenance, finish readers and writers and drain deferred indexing.
  After a failed commit, check engine status and verify the durable outcome
  before retrying.
