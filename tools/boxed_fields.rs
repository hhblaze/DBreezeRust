use dbreeze::{
    BlockAddress, DBreezeEngine, Encode, Result,
    data_types::{
        DataTypesConvertor as C, DateTime, DbAscii, DbObject, DbText, DbUnicode, DbUtf8,
        DecimalBits, Guid, Utf16String, Utf16Unit, to_index,
    },
    exceptions::{DBreezeErrorCode, DBreezeException},
    objects::{ObjectIndex, ObjectWrite},
    utils::{BytesProcessing as B, FieldError},
};
use std::io::{BufWriter, Write};

#[derive(Default)]
struct Body {
    records: u32,
    bytes: Vec<u8>,
}
impl Body {
    fn push(&mut self, bytes: Result<Option<Vec<u8>>>) {
        self.records += 1;
        let tag: i16 = match bytes {
            Ok(Some(bytes)) => {
                self.bytes
                    .extend_from_slice(&i16::try_from(bytes.len()).unwrap().to_le_bytes());
                self.bytes.extend_from_slice(&bytes);
                return;
            }
            Ok(None) => -1,
            Err(error) => match FieldError::from_io(&error) {
                Some(FieldError::Overflow) => -7,
                _ if error.kind() == std::io::ErrorKind::OutOfMemory => -8,
                Some(FieldError::NullReference) => -2,
                Some(FieldError::ArgumentOutOfRange) => -3,
                Some(FieldError::Argument) => -4,
                _ if DBreezeException::from_io(&error)
                    .is_some_and(|e| e.code == DBreezeErrorCode::UnsupportedType) =>
                {
                    -5
                }
                _ if error.to_string() == "DBreezeIndex: 1-255 is an allowed index region!" => -6,
                _ => panic!("{error:?}"),
            },
        };
        self.bytes.extend_from_slice(&tag.to_le_bytes());
    }
    fn flush(&mut self, label: &str, out: &mut impl Write) -> Result<()> {
        writeln!(out, "{label}\t{}\t{}", self.records, self.bytes.len())?;
        out.write_all(&self.bytes)?;
        self.records = 0;
        self.bytes.clear();
        Ok(())
    }
}
fn disk(op: &str, path: &str) -> Result<()> {
    let db = DBreezeEngine::open(path)?;
    let mut tx = db.get_transaction()?;
    if op == "create" || op == "edit" {
        let ascii = DbText::<DbAscii>::new(None);
        let utf8 = DbText::<DbUtf8>::new(None);
        let unicode = DbText::<DbUnicode>::new(None);
        let missing = None::<u8>;
        let change = op == "edit";
        let token = |id: u8| {
            C::box_encoded(C::custom_value(id, |&id| match id {
                0 => Ok(None),
                1 => Ok(Some(Vec::new())),
                2 => Ok(Some(vec![0xa5, 2])),
                _ => unreachable!(),
            }))
        };
        let i: DbObject = Box::new(1_i32);
        let j: DbObject = Box::new(Some(if change { 3_i64 } else { -3 }));
        let mut item = ObjectWrite::new(
            op.to_owned(),
            vec![
                ObjectIndex::new(1, 42)?.primary(),
                ObjectIndex::new(2, &ascii)?,
                ObjectIndex::new(3, &utf8)?.unique(),
                ObjectIndex::from_parts(4, &[&7u8, &unicode, &Some(8i16)])?,
                ObjectIndex::from_parts(5, &[if change { &missing } else { &ascii }, &"x"])?,
                ObjectIndex::from_parts(6, &[if change { &utf8 } else { &missing }, &"y"])?,
                if change {
                    ObjectIndex::new(7, &unicode)?
                } else {
                    ObjectIndex::new(7, "old")?
                }
                .unique(),
                ObjectIndex::from_parts(8, &[&token(if change { 0 } else { 2 }), &i])?,
                ObjectIndex::new(9, token(u8::from(change)))?.unique(),
                ObjectIndex::from_parts(10, &[&j, &token(2)])?.unique(),
            ],
        );
        item.new_entity = !change;
        tx.object_insert_with_options("objects", item, false)?;
        tx.commit()?;
    } else {
        assert_eq!(op, "read");
    }
    for r in tx.select_forward::<Vec<u8>, BlockAddress>("objects")? {
        let row = r?;
        println!(
            "{} {}",
            B::to_hex(&row.key),
            row.object_get::<String>()?.unwrap().entity
        );
    }
    Ok(())
}
fn additional(body: &mut Body, operation: u8) {
    use std::cell::RefCell;
    let calls = RefCell::new(Vec::new());
    let token = |id: u8| {
        C::custom_value(id, |&id| {
            calls.borrow_mut().push(id);
            match id {
                0 => Ok(None),
                1 => Ok(Some(Vec::new())),
                2 => Ok(Some(vec![0xa5, id])),
                3 => Err(FieldError::ArgumentOutOfRange.into()),
                4 => Err(FieldError::Argument.into()),
                _ => unreachable!(),
            }
        })
    };
    let mut check = |parts: &[&dyn Encode], index: i32| {
        calls.borrow_mut().clear();
        body.push(match operation {
            0 => B::to_bytes(parts),
            1 => B::to_bytes_with_first(parts[0], &parts[1..]),
            2 => to_index(index as u8, parts).map(Some),
            3 => to_index(index, parts).map(Some),
            _ => unreachable!(),
        });
        body.push(Ok(Some(calls.borrow().clone())));
    };
    let values: &[&dyn Encode] = &[
        &token(0),
        &token(1),
        &token(2),
        &token(3),
        &token(4),
        &None::<DbObject>,
        &(Box::new(()) as DbObject),
        &(Box::new(1_i32) as DbObject),
        &(Box::new(Some(42_i64)) as DbObject),
        &(Box::new("a") as DbObject),
        &(Box::new(vec![5_u8, 6]) as DbObject),
        &(Box::new(DbText::<DbAscii>::new(None)) as DbObject),
        &8_u32,
        &(Box::new(Some(Guid([0; 16]))) as DbObject),
    ];
    for &a in values {
        check(&[a], 19);
        if operation >= 2 {
            check(&[a], 0);
        }
        for &b in values {
            for &c in values {
                check(&[a, b, c], 19);
            }
        }
    }
    for n in 1..=33 {
        let tokens: Vec<_> = (0..n).map(|i| token(i % 3)).collect();
        let sequence: Vec<_> = tokens.iter().map(|t| t as &dyn Encode).collect();
        check(&sequence, 19);
    }
    let buf = vec![0u8; 65536];
    for n in [32767, 32768, 65536, 65537, 98304, 131072] {
        let mut large = vec![&buf as &dyn Encode; n + 2];
        let tail = &buf[..if n == 32767 { 65480 } else { 0 }];
        large[n] = &tail;
        for i in [0, 2, 4, 5, 6] {
            large[n + 1] = values[i];
            check(&large, 19);
        }
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    if let Some(op) = args.next() {
        return disk(&op, &args.next().unwrap());
    }
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut body = Body::default();
    let values: &[&dyn Encode] = &[
        &(None::<u8>),
        &(DbText::<DbAscii>::new(None)),
        &(DbText::<DbUtf8>::new(None)),
        &(DbText::<DbUnicode>::new(None)),
        &(""),
        &([0u8; 0]),
        &(vec![0u8, 128, 255]),
        &false,
        &(Some(true)),
        &(Utf16Unit(0xd800)),
        &(Some(Utf16Unit(0x6c34))),
        &(Utf16String(vec![0x416, 0xd83d, 0xdc1d, 0xdfff])),
        &(DbAscii::new("Ж🐝")),
        &(DbUtf8::new("Ж🐝")),
        &(DbUnicode::new("Ж🐝")),
        &("ab"),
        &("c"),
        &("a"),
        &("bc"),
        &i8::MAX,
        &(Some(1_i8)),
        &3_i8,
        &u8::MAX,
        &(Some(2_u8)),
        &4_u8,
        &i16::MAX,
        &(Some(3_i16)),
        &5_i16,
        &u16::MAX,
        &(Some(4_u16)),
        &6_u16,
        &i32::MAX,
        &(Some(5_i32)),
        &7_i32,
        &u32::MAX,
        &(Some(6_u32)),
        &8_u32,
        &i64::MAX,
        &(Some(7_i64)),
        &9_i64,
        &u64::MAX,
        &(Some(8_u64)),
        &10_u64,
        &(DateTime(3155378975999999999)),
        &(Some(DateTime(123))),
        &(Guid([
            0x33, 0x22, 0x11, 0, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
            0xff,
        ])),
        &(DecimalBits([0, 0, 0, 0x8009_0000])),
        &(Some(DecimalBits([u32::MAX, u32::MAX, u32::MAX, 0x8000_0000]))),
        &f32::MIN,
        &(Some(1.25f32)),
        &f64::MAX,
        &(Some(1.25f64)),
        &f32::NAN,
        &f64::INFINITY,
        &(Box::new(()) as DbObject),
        &(Box::new(1i32) as DbObject),
    ];
    let empty: &[&dyn Encode] = &[];
    body.push(B::to_bytes(empty));
    body.push(B::to_bytes(&[]));
    for &first in values {
        body.push(B::to_bytes(&[first]));
        for &second in values {
            body.push(B::to_bytes(&[first, second]));
            body.push(B::to_bytes(&[&7u8, first, second, &Some(8i16)]));
        }
    }
    additional(&mut body, 0);
    body.flush("parts", &mut out)?;
    for &first in values {
        body.push(B::to_bytes_with_first(first, empty));
        body.push(B::to_bytes_with_first(first, &[]));
        for &second in values {
            body.push(B::to_bytes_with_first(first, &[second]));
            body.push(B::to_bytes_with_first(first, &[&7u8, second, &Some(8i16)]));
        }
    }
    additional(&mut body, 1);
    body.flush("receiver", &mut out)?;
    for wide in [false, true] {
        let mut index = |i: i32, parts: &[&dyn Encode]| {
            let result = if wide {
                to_index(i, parts)
            } else {
                to_index(i as u8, parts)
            };
            body.push(result.map(Some));
        };
        for i in 0..=255 {
            index(i, empty);
            index(i, &[]);
            index(i, &[&None::<u8>]);
            index(i, &[&(i as u8), &"x", &Some(i as u32)]);
        }
        if wide {
            for i in [i32::MIN, -1, 256, i32::MAX] {
                index(i, empty);
                index(i, &[&None::<u8>]);
            }
        }
        for &first in values {
            index(1, &[first]);
            for &second in values {
                index(2, &[first, second]);
                index(255, &[&7u8, first, second, &Some(8i16)]);
            }
        }
        additional(&mut body, if wide { 3 } else { 2 });
        body.flush(if wide { "int" } else { "byte" }, &mut out)?;
    }
    out.flush()
}
