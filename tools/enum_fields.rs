use dbreeze::data_types::{
    DbMJson, DbXml, EnumProperty, JsonSerializator, XmlNeighbourSelection64,
};
use dbreeze::{
    DBreezeEngine, Key, LockMode, Result, StorageMode,
    data_types::{DataTypesConvertor as C, DbEnum, EnumValue, FromDbValue},
    exceptions::DBreezeErrorCode,
    utils::{
        BytesProcessing as B,
        biser::{
            Compression,
            json::{DateTimeStyle, JsonStringStyle},
        },
    },
    vector::{NeighbourSelection, TurboQuantMode},
};
use std::io::{BufWriter, Write};
use std::{collections::BTreeMap, fmt::Debug};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flag<T> {
    One(std::marker::PhantomData<T>),
    Two,
}
macro_rules! flags{
    ($($t:ty),+) => {$(
        impl DbEnum for Flag<$t>{
            type Repr=$t;
            fn to_repr(self)->$t{match self{Self::One(_)=>1,Self::Two=>2}}
            fn from_repr(value:$t)->Option<Self>{match value{1=>Some(Self::One(std::marker::PhantomData)),2=>Some(Self::Two),_=>None}}
        }
    )+};
}
flags!(i8, u8, i16, u16, i32, u32, i64, u64);
#[derive(Default)]
struct Body {
    bytes: Vec<u8>,
    count: usize,
}
impl Body {
    fn record<T>(&mut self, v: T, text: &str) -> Result<()>
    where
        T: Key + FromDbValue<Output = T> + Debug + PartialEq,
    {
        let key = C::convert_key(&v)?;
        let value = C::convert_value(&v)?.unwrap();
        assert_eq!(key, value);
        assert_eq!(v, C::convert_back::<T>(Some(&value))?.unwrap());
        let mut extra = key.clone();
        extra.push(0x55);
        assert_eq!(v, C::convert_back_net8::<T>(Some(&extra))?);
        self.bytes
            .extend_from_slice(&i16::try_from(key.len() + text.len()).unwrap().to_le_bytes());
        self.bytes.extend_from_slice(&key);
        self.bytes.extend_from_slice(text.as_bytes());
        self.count += 1;
        Ok(())
    }
    fn flush(&mut self, group: &str, out: &mut impl Write) -> Result<()> {
        writeln!(out, "{group}\t{}\t{}", self.count, self.bytes.len())?;
        out.write_all(&self.bytes)?;
        self.bytes.clear();
        self.count = 0;
        Ok(())
    }
}
fn fields() -> Result<()> {
    let mut output = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut b = Body::default();
    macro_rules! builtin {
        ($t:ident,$n:literal) => {{
            for i in 0..$n {
                let v = $t::from_repr(i).unwrap();
                assert_eq!(v.to_repr(), i);
                assert_eq!(C::convert_key(&EnumValue::from(v))?, C::convert_key(&v)?);
                let json = DbMJson::new(v)?;
                let xml = DbXml::new(v)?;
                let dictionary = BTreeMap::from([(EnumProperty::from(v), 1_i32)]);
                let map = DbMJson::new(dictionary.clone())?;
                assert_eq!(json.get()?, Some(v));
                assert_eq!(xml.get()?, Some(v));
                assert_eq!(map.get()?, Some(dictionary));
                b.record(
                    v,
                    &format!(
                        "{}|{}|{}",
                        json.serialized_object(),
                        xml.serialized_object(),
                        map.serialized_object()
                    ),
                )?;
            }
            type Raw = EnumValue<$t>;
            assert!(DbXml::new(Raw::from_raw(-1)).is_err());
            assert_eq!(JsonSerializator::deserialize_mjson::<Raw>("-0")?.raw(), 0);
            for bad in ["-0.0", "-0e0", "-00", "\"0\"", "null", "2147483648"] {
                assert!(JsonSerializator::deserialize_mjson::<Raw>(bad).is_err());
            }
            b.flush(stringify!($t), &mut output)?;
        }};
    }
    builtin!(StorageMode, 3);
    builtin!(LockMode, 2);
    builtin!(DBreezeErrorCode, 50);
    builtin!(Compression, 2);
    builtin!(DateTimeStyle, 4);
    builtin!(JsonStringStyle, 2);
    builtin!(TurboQuantMode, 3);
    builtin!(NeighbourSelection, 2);
    macro_rules! block {
        ($t:ty,$width:literal) => {{
            type V = EnumValue<Flag<$t>>;
            let make = |n: u64| V::from_raw(n as $t);
            assert_eq!(C::convert_back_net8::<V>(None)?, make(0));
            assert_eq!(C::convert_back_net8::<Option<V>>(None)?, None);
            assert_eq!(C::convert_optional_key(Some(&None::<V>))?, None);
            assert_eq!(C::convert_value(&None::<V>)?, None);
            for v in [make(0), make(1), make(3), make(u64::MAX)] {
                let key = C::convert_key(&v)?;
                assert_eq!(C::convert_key(&Some(v))?, key);
                assert_eq!(C::convert_value(&Some(v))?.as_deref(), Some(key.as_slice()));
                assert_eq!(
                    C::convert_back_net8::<Option<V>>(Some(&key))?
                        .unwrap()
                        .raw(),
                    v.raw()
                );
                assert_eq!(B::to_bytes(&[&Some(v)])?, Some(C::convert_key(&v)?));
            }
            let mut record = |v: V| -> Result<()> {
                let json = DbMJson::new(v)?;
                assert_eq!(json.get()?, Some(v));
                b.record(v, json.serialized_object())
            };
            let width = $width;
            if width <= 2 {
                for n in 0..1u64.checked_shl(width * 8).unwrap() {
                    record(make(n))?;
                }
            } else {
                let sign = 1u64 << (width * 8 - 1);
                for i in 0..8 {
                    for n in [i, !i, sign + i, sign - 1 - i] {
                        record(make(n))?;
                    }
                }
                let mut state = 17u64;
                for _ in 0..8192 {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    record(make(state))?;
                }
            }
            b.flush(stringify!($t), &mut output)?;
        }};
    }
    block!(i8, 1);
    block!(u8, 1);
    block!(i16, 2);
    block!(u16, 2);
    block!(i32, 4);
    block!(u32, 4);
    block!(i64, 8);
    block!(u64, 8);
    output.flush()
}

fn disk(op: &str, path: &str) -> Result<()> {
    let db = DBreezeEngine::open(path)?;
    let mut tx = db.get_transaction()?;
    macro_rules! table {
        ($t:ty,$width:literal,$write:expr) => {{
            type V = EnumValue<Flag<$t>>;
            let make = |n: u64| V::from_raw(n as $t);
            let name = stringify!($t);
            if $write {
                let sign = 1u64 << ($width * 8 - 1);
                for (i, n) in [
                    0,
                    1,
                    2,
                    3,
                    4,
                    42,
                    sign - 1,
                    sign,
                    sign + 1,
                    u64::MAX - 1,
                    u64::MAX,
                ]
                .into_iter()
                .enumerate()
                {
                    if op == "create" && i % 2 == 0 {
                        tx.insert(name, make(n), make(!n))?;
                    } else if op == "create" {
                        tx.insert(name, Some(make(n)), Some(make(!n)))?;
                    } else if i % 3 == 0 {
                        tx.remove_key(name, Some(make(n)))?;
                    } else if i % 3 == 1 {
                        tx.insert(name, Some(make(n)), Some(make(n.wrapping_add(5))))?;
                    }
                }
            } else {
                for entry in tx.select_forward::<V, V>(name)? {
                    let entry = entry?;
                    let key = entry.key;
                    let value = entry.value_net8()?;
                    let point = tx.select::<V, V>(name, key)?;
                    assert!(point.exists());
                    assert_eq!(point.key_net8()?, key);
                    assert_eq!(point.value()?, Some(value));
                    let optional = tx.select::<Option<V>, Option<V>>(name, Some(key))?;
                    assert!(optional.exists());
                    assert_eq!(optional.key_net8()?, Some(key));
                    assert_eq!(optional.value_net8()?, Some(value));
                    println!(
                        "{name} {} {}",
                        B::to_hex(&C::convert_key(&key)?),
                        B::to_hex(&C::convert_value(&value)?.unwrap())
                    );
                }
            }
        }};
    }
    macro_rules! wrapped {
        ($write:expr,$id:expr,$ty:ty,$value:expr) => {
            if $write {
                tx.insert("serializers", $id, <$ty>::new($value)?)?;
            } else {
                let stored = tx.select::<i32, $ty>("serializers", $id)?.value()?.unwrap();
                let decoded = stored.get()?.unwrap();
                let rebuilt = <$ty>::new(decoded)?;
                println!(
                    "wrapper {} {} {}",
                    $id,
                    B::to_hex(&C::convert_value(&stored)?.unwrap()),
                    B::to_hex(&C::convert_value(&rebuilt)?.unwrap())
                );
            }
        };
    }
    macro_rules! wrap_type {
        ($write:expr,$index:literal,$t:ty,$n:literal,$xml:ty,$convert:expr) => {{
            let id = $index * 10;
            let edit = op == "edit";
            let mut members: Vec<$t> = (0..$n).map(|i| <$t>::from_repr(i).unwrap()).collect();
            if edit {
                members.reverse();
            }
            let first = members[0];
            let last = *members.last().unwrap();
            let unknown = EnumValue::<$t>::from_raw(if edit { 123 } else { -1 });
            type Map = BTreeMap<EnumProperty<$t>, EnumValue<$t>>;
            wrapped!(
                $write,
                id,
                DbXml<Vec<$xml>>,
                members.iter().copied().map($convert).collect()
            );
            wrapped!(
                $write,
                id + 1,
                DbXml<Vec<Option<$xml>>>,
                vec![Some(($convert)(first)), None, Some(($convert)(last))]
            );
            wrapped!(
                $write,
                id + 2,
                DbMJson<Vec<Option<EnumValue<$t>>>>,
                vec![None, Some(first.into()), Some(unknown), Some(last.into())]
            );
            wrapped!(
                $write,
                id + 3,
                DbMJson<Map>,
                Map::from([(EnumProperty(unknown), first.into())])
            );
            wrapped!(
                $write,
                id + 4,
                DbMJson<Map>,
                Map::from([(last.into(), unknown)])
            );
        }};
    }
    macro_rules! wrappers {
        ($write:expr) => {{
            wrap_type!(
                $write,
                0,
                StorageMode,
                3,
                StorageMode,
                std::convert::identity
            );
            wrap_type!($write, 1, LockMode, 2, LockMode, std::convert::identity);
            wrap_type!(
                $write,
                2,
                DBreezeErrorCode,
                50,
                DBreezeErrorCode,
                std::convert::identity
            );
            wrap_type!(
                $write,
                3,
                Compression,
                2,
                Compression,
                std::convert::identity
            );
            wrap_type!(
                $write,
                4,
                DateTimeStyle,
                4,
                DateTimeStyle,
                std::convert::identity
            );
            wrap_type!(
                $write,
                5,
                JsonStringStyle,
                2,
                JsonStringStyle,
                std::convert::identity
            );
            wrap_type!(
                $write,
                6,
                TurboQuantMode,
                3,
                TurboQuantMode,
                std::convert::identity
            );
            wrap_type!(
                $write,
                7,
                NeighbourSelection,
                2,
                NeighbourSelection,
                std::convert::identity
            );
            wrap_type!(
                $write,
                8,
                NeighbourSelection,
                2,
                XmlNeighbourSelection64,
                XmlNeighbourSelection64
            );
        }};
    }
    if op != "read" {
        assert!(op == "create" || op == "edit");
        tx.synchronize_tables(&[
            "i8",
            "u8",
            "i16",
            "u16",
            "i32",
            "u32",
            "i64",
            "u64",
            "serializers",
        ])?;
        wrappers!(true);
        table!(i8, 1, true);
        table!(u8, 1, true);
        table!(i16, 2, true);
        table!(u16, 2, true);
        table!(i32, 4, true);
        table!(u32, 4, true);
        table!(i64, 8, true);
        table!(u64, 8, true);
        tx.commit()?;
    }
    table!(i8, 1, false);
    table!(u8, 1, false);
    table!(i16, 2, false);
    table!(u16, 2, false);
    table!(i32, 4, false);
    table!(u32, 4, false);
    table!(i64, 8, false);
    table!(u64, 8, false);
    wrappers!(false);
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    if let Some(op) = args.next() {
        return disk(&op, &args.next().unwrap());
    }
    fields()
}
