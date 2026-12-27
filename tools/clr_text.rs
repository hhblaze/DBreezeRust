//! Compare all CLR code units and the raw text observed before and after
//! encoding. The wire records carry a signed little-endian byte length.
use dbreeze::{
    Result,
    data_types::{
        DataTypesConvertor as C, DbAscii, DbText, DbTextEncoding, DbUnicode, DbUtf8, Utf16String,
        Utf16Unit,
    },
};
use std::io::{BufWriter, Write};

#[derive(Default)]
struct Group {
    body: Vec<u8>,
    count: usize,
}
impl Group {
    fn length(&mut self, len: Option<usize>) {
        self.count += 1;
        self.body
            .extend_from_slice(&len.map_or(-1, |v| i16::try_from(v).unwrap()).to_le_bytes());
    }
    fn text(&mut self, units: Option<&[u16]>) {
        self.length(units.map(|s| s.len() * 2));
        for &u in units.unwrap_or_default() {
            self.body.extend_from_slice(&u.to_le_bytes());
        }
    }
    fn bytes(&mut self, data: Option<Vec<u8>>) {
        self.length(data.as_ref().map(Vec::len));
        self.body
            .extend_from_slice(data.as_deref().unwrap_or_default());
    }
    fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.body.len())?;
        out.write_all(&self.body)?;
        self.body.clear();
        self.count = 0;
        Ok(())
    }
    fn observe<E: DbTextEncoding>(&mut self, value: &DbText<E>) -> Result<()> {
        let data = value.get_bytes()?;
        assert_eq!(C::convert_optional_key(Some(value))?, data);
        assert_eq!(C::convert_value(value)?, data);
        let back = C::convert_back::<DbText<E>>(data.as_deref())?;
        assert_eq!(back.is_none(), data.is_none());
        self.text(value.get());
        self.bytes(data);
        self.text(back.as_ref().and_then(DbText::get));
        Ok(())
    }
    fn wrapper<E: DbTextEncoding>(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        assert_eq!(C::convert_optional_key::<DbText<E>>(None)?, None);
        {
            let mut decode = |b: Option<&[u8]>| -> Result<()> {
                let value = DbText::<E>::from_bytes(b)?;
                let back = C::convert_back::<DbText<E>>(b)?;
                assert_eq!(back.as_ref().and_then(DbText::get), value.get());
                if let Some(bytes) = b {
                    let ordinary = E::decode(bytes)?;
                    let units = ordinary.as_ref().encode_utf16().collect::<Vec<_>>();
                    assert_eq!(Some(units.as_slice()), value.get());
                }
                self.observe(&value)
            };
            decode(None)?;
            decode(Some(&[]))?;
            for i in 0..=u8::MAX {
                decode(Some(&[i]))?;
            }
            for i in 0..=u16::MAX {
                decode(Some(&i.to_le_bytes()))?;
            }
            let edge = [
                0, 65, 127, 128, 159, 160, 191, 192, 194, 216, 220, 223, 224, 237, 239, 240, 244,
                245, 255,
            ];
            for a in edge {
                for b in edge {
                    for c in edge {
                        decode(Some(&[a, b, c]))?;
                        decode(Some(&[a, b, c, 220]))?;
                    }
                }
            }
        }
        self.flush(out, &format!("{name}Bytes"))?;
        let mut mutable = DbText::<E>::new(Some(vec![42]));
        let mut encode = |s: Option<&[u16]>| -> Result<()> {
            let value = DbText::<E>::new(s.map(<[u16]>::to_vec));
            let implicit = DbText::<E>::from(s.map(<[u16]>::to_vec));
            mutable.set(s.map(<[u16]>::to_vec));
            assert_eq!(value.get(), s);
            assert_eq!(implicit.get(), s);
            assert_eq!(mutable.get(), s);
            assert_eq!(value.get_bytes()?, implicit.get_bytes()?);
            assert_eq!(value.get_bytes()?, mutable.get_bytes()?);
            self.observe(&value)
        };
        encode(None)?;
        encode(Some(&[]))?;
        for unit in 0..=u16::MAX {
            encode(Some(&[unit]))?;
        }
        let units = [
            0, 65, 0x416, 128, 0x7ff, 0x800, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xfffd, 0xffff,
        ];
        for a in units {
            for b in units {
                for c in units {
                    encode(Some(&[a, b, c]))?;
                }
            }
        }
        self.flush(out, &format!("{name}Text"))
    }
}
fn main() -> Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut group = Group::default();
    group.wrapper::<DbAscii>(&mut out, "DbAscii")?;
    group.wrapper::<DbUtf8>(&mut out, "DbUTF8")?;
    group.wrapper::<DbUnicode>(&mut out, "DbUnicode")?;
    group.bytes(C::convert_value(&None::<Utf16Unit>)?);
    for i in 0..=u16::MAX {
        let unit = Utf16Unit(i);
        group.bytes(Some(C::convert_key(&unit)?));
        group.bytes(C::convert_value(&unit)?);
        group.bytes(C::convert_value(&Some(unit))?);
        let text = Utf16String(vec![i]);
        group.bytes(Some(C::convert_key(&text)?));
        group.bytes(C::convert_value(&text)?);
        let [lo, hi] = i.to_le_bytes();
        let a = C::convert_back::<Utf16Unit>(Some(&[lo, hi]))?.unwrap();
        let b = C::convert_back::<Option<Utf16Unit>>(Some(&[1, lo, hi]))?
            .flatten()
            .unwrap();
        let c = C::convert_back::<Utf16Unit>(Some(&[lo, hi, 0, 220]))?.unwrap();
        for v in [a, b, c] {
            group.text(Some(&[v.0]));
        }
    }
    group.flush(&mut out, "Char")?;
    out.flush()
}
