use dbreeze::{
    Result,
    data_types::{DateTime, DecimalBits, Guid},
    utils::biser::*,
};
use std::{
    cell::Cell,
    io::{BufWriter, Write},
    rc::Rc,
};
mod json_samples;
use json_samples::{Group, settings, values};
fn name(i: usize, n: u64) -> Option<Vec<u16>> {
    let key = match i % 11 {
        0 => return None,
        1 => "",
        2 => "a\\",
        3 => "重\"👁",
        4 => "\t\n",
        5 => return Some(vec![n as u16, (n >> 16) as u16]),
        _ => "x",
    };
    Some(key.encode_utf16().collect())
}
fn pair<T: JsonEncode>(
    out: &mut impl Write,
    label: &str,
    data: impl Fn(usize, u64) -> T,
) -> Result<()> {
    let mut group = Group::default();
    for named in [true, false] {
        for (i, n) in values().enumerate() {
            let mut w = Net8JsonEncoder::with_settings(settings(i));
            let v = data(i, n);
            if named {
                w.add("a", 7)?
                    .add_utf16(name(i, n).as_deref(), v)?
                    .add("b", false)?;
            } else {
                w.add_list(Some("a"), Some(0..3), |e, index| {
                    match index {
                        0 => e.push(7)?,
                        1 => e.push(&v)?,
                        _ => e.push(false)?,
                    };
                    Ok(())
                })?;
            }
            group.record(
                &w.get_json_utf16()
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            );
        }
        let suffix = if named { "property" } else { "item" };
        group.flush(out, &format!("{label}-{suffix}"))?;
    }
    Ok(())
}
struct Message(i32);
impl Net8JsonEncode for Message {
    fn encode_properties(&self, w: &mut Net8JsonEncoder) -> Result<()> {
        w.add("id", self.0)?
            .add("k\\", "a b")?
            .add("skip", None::<i32>)?;
        Ok(())
    }
}
fn add_object(
    w: &mut Net8JsonEncoder,
    name: Option<&str>,
    kind: &str,
    i: usize,
    value: i32,
) -> Result<()> {
    let absent = i % 5 == 1;
    let empty = i % 5 == 2;
    match kind {
        "Object" => {
            w.add_object(
                name,
                (!absent).then_some(&Message(value) as &dyn Net8JsonEncode),
            )?;
        }
        "Actions" => {
            let list = (!absent).then_some(0..if empty { 0 } else { 3 });
            w.add_list(name, list, |w, index| {
                match index {
                    0 => w.push(value)?,
                    1 => w.push("x")?,
                    _ => w.push(None::<i32>)?,
                };
                Ok(())
            })?;
        }
        "Members" => {
            let pairs = (!absent).then(|| {
                if empty {
                    vec![]
                } else {
                    vec![("", 0), ("k\\", 1), ("end", 2)]
                }
            });
            w.add_dictionary(name, pairs, |w, index| {
                match index {
                    0 => w.push(value)?,
                    1 => w.push("a b")?,
                    _ => w.push(None::<i32>)?,
                };
                Ok(())
            })?;
        }
        "List" => {
            let list = (!absent).then(|| {
                if empty {
                    vec![]
                } else {
                    vec![Some(value), None, Some(-1)]
                }
            });
            w.add_list(name, list, |w, x| {
                w.push(x)?;
                Ok(())
            })?;
        }
        "Dictionary" => {
            let pairs = (!absent).then(|| {
                if empty {
                    vec![]
                } else {
                    vec![(-7, Some(value)), (8, None), (9, Some(-1))]
                }
            });
            w.add_dictionary(
                name,
                pairs.map(|p| p.into_iter().map(|(k, v)| (k.to_string(), v))),
                |w, x| {
                    w.push(x)?;
                    Ok(())
                },
            )?;
        }
        _ => unreachable!(),
    }
    Ok(())
}
fn sample(
    out: &mut impl Write,
    label: &str,
    mut write: impl FnMut(usize, i32) -> Result<String>,
) -> Result<()> {
    let mut group = Group::default();
    for (i, n) in values().enumerate() {
        group.record(
            &write(i, n as i32)?
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
    }
    group.flush(out, label)
}
fn style(i: usize) -> JsonStringStyle {
    if i % 2 == 0 {
        JsonStringStyle::Default
    } else {
        JsonStringStyle::Prettify
    }
}
fn extra(out: &mut impl Write) -> Result<()> {
    for kind in ["Object", "Actions", "Members", "List", "Dictionary"] {
        for named in [true, false] {
            let suffix = if named { "property" } else { "item" };
            sample(out, &format!("{kind}-{suffix}"), |i, n| {
                let mut w = Net8JsonEncoder::with_settings(settings(i));
                let key = match i % 7 {
                    0 => None,
                    1 => Some(""),
                    2 => Some("k\\"),
                    3 => Some("重\"👁"),
                    4 => Some("\t\n"),
                    _ => Some("x"),
                };
                if named {
                    w.add("a", 7)?;
                    add_object(&mut w, key, kind, i, n)?;
                    w.add("b", false)?;
                } else {
                    w.add_list(Some("a"), Some(0..3), |e, index| {
                        match index {
                            0 => {
                                e.push(7)?;
                            }
                            1 => add_object(e, None, kind, i, n)?,
                            _ => {
                                e.push(false)?;
                            }
                        }
                        Ok(())
                    })?;
                }
                Ok(w.get_json())
            })?;
        }
    }
    sample(out, "settings-ctor", |_, n| {
        let s = JsonSettings::default();
        Ok(format!(
            "{},{};{}",
            s.date_format as u8,
            s.json_string_format as u8,
            Net8JsonEncoder::with_settings(Rc::new(Cell::new(s)))
                .add("value", n)?
                .get_json()
        ))
    })?;
    sample(out, "date-format", |i, n| {
        let s = settings(i);
        let mut w = Net8JsonEncoder::with_settings(s.clone());
        let dt = DateTime((621355968000000000_i64 + i64::from(n)) as u64);
        w.add("before", dt)?;
        s.set(JsonSettings {
            date_format: settings(i + 1).get().date_format,
            ..s.get()
        });
        w.add("after", dt)?;
        Ok(format!("{};{}", s.get().date_format as u8, w.get_json()))
    })?;
    sample(out, "json-style", |i, n| {
        let s = settings(i);
        let mut w = Net8JsonEncoder::with_settings(s.clone());
        let mut other = Net8JsonEncoder::with_settings(s.clone());
        w.add("a", n)?;
        other.add("b", n)?;
        w.get_json_with_style(style(i));
        Ok(format!(
            "{};{}",
            s.get().json_string_format as u8,
            other.get_json()
        ))
    })?;
    sample(out, "writer-ctor", |i, n| {
        let mut w = if i % 2 == 0 {
            Net8JsonEncoder::new()
        } else {
            Net8JsonEncoder::with_settings(settings(i))
        };
        Ok(w.add("value", n)?.get_json())
    })?;
    sample(out, "writer-object", |i, n| {
        let mut w = Net8JsonEncoder::from_object(
            (i % 5 != 1).then_some(&Message(n) as &dyn Net8JsonEncode),
            settings(i),
        )?;
        Ok(w.add("end", false)?.get_json())
    })?;
    sample(out, "json-interface", |i, n| {
        let mut w = Net8JsonEncoder::with_settings(settings(i));
        Message(n).encode_properties(&mut w)?;
        Ok(w.get_json())
    })?;
    sample(out, "get-json", |i, n| {
        let mut w = Net8JsonEncoder::with_settings(settings(i));
        let first = w.add("a", n)?.get_json();
        w.add("later", -i64::from(n))?;
        Ok(format!("{first};{}", w.get_json()))
    })?;
    sample(out, "get-style", |i, n| {
        let mut w = Net8JsonEncoder::with_settings(settings(i));
        w.add("k\\", "a b")?.add("x", n)?;
        let first = w.get_json_with_style(style(i));
        let second = w.get_json_with_style(style(i + 1));
        Ok(format!("{first};{second};{}", w.get_json()))
    })?;
    Ok(())
}
fn main() -> Result<()> {
    let out = &mut BufWriter::new(std::io::stdout().lock());
    pair::<bool>(out, "Boolean", |_, n| n & 1 != 0)?;
    pair::<Option<bool>>(out, "Boolean-nullable", |i, n| {
        (i % 5 != 1).then_some(n & 1 != 0)
    })?;
    pair::<u8>(out, "Byte", |_, n| n as u8)?;
    pair::<Option<u8>>(out, "Byte-nullable", |i, n| (i % 5 != 1).then_some(n as u8))?;
    pair::<Utf16Unit>(out, "Char", |_, n| Utf16Unit(n as u16))?;
    pair::<Option<Utf16Unit>>(out, "Char-nullable", |i, n| {
        (i % 5 != 1).then_some(Utf16Unit(n as u16))
    })?;
    pair::<DateTime>(out, "DateTime", |_, n| DateTime(n % 3155378976000000000))?;
    pair::<Option<DateTime>>(out, "DateTime-nullable", |i, n| {
        (i % 5 != 1).then_some(DateTime(n % 3155378976000000000))
    })?;
    pair::<DecimalBits>(out, "Decimal", |_, n| {
        DecimalBits([
            n as u32,
            (n >> 32) as u32,
            !n as u32,
            (((n & 1) << 31) | ((n % 29) << 16)) as u32,
        ])
    })?;
    pair::<Option<DecimalBits>>(out, "Decimal-nullable", |i, n| {
        (i % 5 != 1).then_some(DecimalBits([
            n as u32,
            (n >> 32) as u32,
            !n as u32,
            (((n & 1) << 31) | ((n % 29) << 16)) as u32,
        ]))
    })?;
    pair::<f64>(out, "Double", |_, n| f64::from_bits(n))?;
    pair::<Option<f64>>(out, "Double-nullable", |i, n| {
        (i % 5 != 1).then_some(f64::from_bits(n))
    })?;
    pair::<Guid>(out, "Guid", |_, n| {
        Guid(
            [n.to_le_bytes(), (!n).to_le_bytes()]
                .concat()
                .try_into()
                .unwrap(),
        )
    })?;
    pair::<Option<Guid>>(out, "Guid-nullable", |i, n| {
        (i % 5 != 1).then_some(Guid(
            [n.to_le_bytes(), (!n).to_le_bytes()]
                .concat()
                .try_into()
                .unwrap(),
        ))
    })?;
    pair::<i16>(out, "Int16", |_, n| n as i16)?;
    pair::<Option<i16>>(out, "Int16-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i16)
    })?;
    pair::<i32>(out, "Int32", |_, n| n as i32)?;
    pair::<Option<i32>>(out, "Int32-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i32)
    })?;
    pair::<i64>(out, "Int64", |_, n| n as i64)?;
    pair::<Option<i64>>(out, "Int64-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i64)
    })?;
    pair::<i8>(out, "SByte", |_, n| n as i8)?;
    pair::<Option<i8>>(out, "SByte-nullable", |i, n| {
        (i % 5 != 1).then_some(n as i8)
    })?;
    pair::<f32>(out, "Single", |_, n| f32::from_bits(n as u32))?;
    pair::<Option<f32>>(out, "Single-nullable", |i, n| {
        (i % 5 != 1).then_some(f32::from_bits(n as u32))
    })?;
    pair::<u16>(out, "UInt16", |_, n| n as u16)?;
    pair::<Option<u16>>(out, "UInt16-nullable", |i, n| {
        (i % 5 != 1).then_some(n as u16)
    })?;
    pair::<u32>(out, "UInt32", |_, n| n as u32)?;
    pair::<Option<u32>>(out, "UInt32-nullable", |i, n| {
        (i % 5 != 1).then_some(n as u32)
    })?;
    pair::<u64>(out, "UInt64", |_, n| n)?;
    pair::<Option<u64>>(out, "UInt64-nullable", |i, n| (i % 5 != 1).then_some(n))?;
    pair::<TimeSpan>(out, "TimeSpan", |_, n| TimeSpan(n as i64))?;
    pair::<Option<Utf16String>>(out, "String", |i, n| {
        (i % 5 != 1).then(|| {
            Utf16String(if i % 5 == 2 {
                Vec::new()
            } else {
                vec![
                    n as u16,
                    (n >> 16) as u16,
                    (n >> 32) as u16,
                    (n >> 48) as u16,
                ]
            })
        })
    })?;
    pair::<Option<Vec<u8>>>(out, "ByteArray", |i, n| {
        (i % 5 != 1).then(|| n.to_le_bytes()[..i % 9].to_vec())
    })?;
    extra(out)?;
    out.flush()
}
