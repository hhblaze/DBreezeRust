use dbreeze::{
    Result,
    utils::{FieldError, biser::*},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufWriter, Write},
};
#[derive(Default)]
struct Group {
    count: u32,
    data: Vec<u8>,
}
impl Group {
    fn record(&mut self, bytes: &[u8]) {
        self.count += 1;
        self.data
            .extend(i16::try_from(bytes.len()).unwrap().to_le_bytes());
        self.data.extend_from_slice(bytes);
    }
    fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.data.len())?;
        out.write_all(&self.data)?;
        self.count = 0;
        self.data.clear();
        Ok(())
    }
}
fn inputs() -> impl Iterator<Item = i32> {
    (0..4096u32).map(|i| i.wrapping_mul(2654435761) as i32)
}
fn lengths() -> impl Iterator<Item = i32> {
    (0..256).chain([256, 257, 4096, 16383, 16384, 16385])
}
struct Message(i32);
impl BiserEncode for Message {
    fn write(&self, w: &mut Encoder) -> Result<()> {
        w.add(self.0)?.add((self.0 >> 8) as u8)?;
        Ok(())
    }
}
impl Net8Encode for Message {
    fn encode_to(&self, w: &mut Net8Encoder<'_>) -> Result<()> {
        w.nested()?.add(self)?;
        Ok(())
    }
}
impl JsEncode for Message {
    fn write_js(&self, w: &mut Encoder) -> Result<()> {
        w.js_add_long(i64::from(self.0))?.add(self.0 & 1 != 0)?;
        Ok(())
    }
}
impl Group {
    fn samples(
        &mut self,
        out: &mut impl Write,
        label: &str,
        mut write: impl FnMut(i32) -> Result<Vec<u8>>,
    ) -> Result<()> {
        for i in inputs() {
            self.record(&write(i)?);
        }
        self.flush(out, label)
    }
    fn decoder(&mut self, input: Option<&[u8]>) -> Result<()> {
        let mut d = Net8Decoder::new(input);
        match d.check_null() {
            Ok(marker) => self.record(&[u8::from(marker), d.get()?, d.get()?]),
            Err(e) if FieldError::from_io(&e) == Some(FieldError::Format) => {
                self.record(&[3, d.get()?, d.get()?])
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }
}
fn sequence(n: i32, label: &str) -> Result<Vec<u8>> {
    let mut w = Net8Encoder::new();
    w.add_collection((n >= 0).then(|| (0..n as u32).map(Some)), |w, i| {
        match label {
            "collection-iter" => w.add((i + 11) as u8)?,
            "collection-map" => w.add(i % 64)?.add((i + 15) % 128)?,
            _ => w.add(i % 111)?,
        };
        Ok(())
    })?;
    Ok(w.add(165u8)?.add(90u8)?.encode().unwrap())
}
fn read_case(label: &str, n: i32, precheck: bool) -> Result<Vec<u8>> {
    let src = sequence(n, label)?;
    let mut d = Net8Decoder::new(Some(&src));
    let mut items = vec![250u8];
    let mut calls = 0i32;
    let mut step = || {
        calls += 1;
        assert!(calls <= n);
    };
    let mut status = 0;
    if !precheck || !d.check_null()? {
        match label {
            "collection-iter" => {
                d.visit_collection(precheck, |r| {
                    step();
                    items.push(r.get()?);
                    Ok(())
                })?;
            }
            "collection-list" => {
                d.get_list_into(precheck, &mut items, |r| {
                    step();
                    Ok(r.get::<u32>()? as u8)
                })?;
            }
            "collection-set" => {
                let mut set = BTreeSet::from([250u8]);
                d.get_set_into(precheck, &mut set, |r| {
                    step();
                    Ok(r.get::<u32>()? as u8)
                })?;
                items = set.into_iter().collect();
            }
            "collection-map" => {
                let mut dict = BTreeMap::<u32, u32>::new();
                if let Err(e) = d.get_dictionary_into(
                    precheck,
                    &mut dict,
                    |r| {
                        step();
                        r.get()
                    },
                    |r| r.get(),
                ) {
                    assert_eq!(FieldError::from_io(&e), Some(FieldError::Argument));
                    status = 1;
                }
                for (k, v) in dict {
                    items.extend([k as u8, v as u8]);
                }
            }
            _ => unreachable!(),
        }
    }
    let mut result = vec![status, d.get()?, d.get()?];
    result.extend(calls.to_le_bytes());
    result.extend(items);
    Ok(result)
}
fn main() -> Result<()> {
    let out = &mut BufWriter::new(std::io::stdout().lock());
    let mut group = Group::default();
    group.samples(out, "encoder-ctor", |i| {
        let mut root = Net8Encoder::new();
        root.add(165u8)?;
        let mut child = root.nested()?;
        child.add(i)?;
        assert!(child.encode().is_none());
        child.nested()?.add(90u8)?;
        child.add(7u8)?;
        Ok(root.encode().unwrap())
    })?;
    group.record(&Net8Encoder::from_object(None)?.encode().unwrap());
    group.samples(out, "object-ctor", |i| {
        Ok(Net8Encoder::from_object(Some(&Message(i)))?
            .encode()
            .unwrap())
    })?;
    group.samples(out, "add-object", |i| {
        Ok(Net8Encoder::new()
            .add_object(None)?
            .add_object(Some(&Message(i)))?
            .add(90u8)?
            .encode()
            .unwrap())
    })?;
    group.samples(out, "binary-interface", |i| {
        let mut w = Encoder::new();
        Message(i).write(&mut w)?;
        Ok(w.encode())
    })?;
    group.samples(out, "js-interface", |i| {
        let mut w = Encoder::new();
        Message(i).write_js(&mut w)?;
        Ok(w.encode())
    })?;
    group.samples(out, "encode", |i| {
        let mut w = Net8Encoder::new();
        w.add(i)?;
        let mut copy = w.encode().unwrap();
        copy[0] ^= 255;
        let error = w.add(7u8).err().unwrap();
        assert_eq!(
            FieldError::from_io(&error),
            Some(FieldError::ObjectDisposed)
        );
        let next = w.encode().unwrap();
        assert_ne!(copy, next);
        Ok(next)
    })?;
    group.decoder(None)?;
    group.decoder(Some(&[]))?;
    for n in 0..=u8::MAX {
        group.decoder(Some(&[n]))?;
    }
    for i in inputs() {
        let mut input = i.to_le_bytes().to_vec();
        input.extend([165, 90]);
        group.decoder(Some(&input))?;
    }
    group.flush(out, "decoder-ctor")?;
    for n in std::iter::once(-1).chain(lengths()) {
        group.record(&sequence(n, "collection-write")?);
    }
    for n in 0..256 {
        let mut w = Net8Encoder::new();
        let mut calls = 0u8;
        let items = (0..n).map(|i| match i % 3 {
            0 => None,
            1 => Some(""),
            _ => Some("🐝"),
        });
        w.add_collection(Some(items), |w, s| {
            calls += 1;
            w.add(s)?;
            Ok(())
        })?;
        let mut data = vec![calls];
        data.extend(w.encode().unwrap());
        group.record(&data);
    }
    let mut w = Net8Encoder::new();
    assert!(
        w.add_collection(Some([Some(8u8), Some(9)]), |w, x| {
            if x == 9 {
                return Err(std::io::Error::other("writer"));
            }
            w.add(x)?;
            Ok(())
        })
        .is_err()
    );
    group.record(&w.encode().unwrap());
    group.flush(out, "collection-write")?;
    for label in [
        "collection-iter",
        "collection-list",
        "collection-set",
        "collection-map",
    ] {
        for precheck in [false, true] {
            for n in std::iter::once(-1).chain(lengths()) {
                group.record(&read_case(label, n, precheck)?);
            }
        }
        if label == "collection-list" {
            for n in 0..256 {
                let mut w = Net8Encoder::new();
                w.add_collection(Some((0..n).map(Some)), |w, i| {
                    w.add((i + 33) as u8)?.add((i % 128) as u32)?;
                    Ok(())
                })?
                .add(165u8)?;
                let data = w.encode().unwrap();
                let mut d = Net8Decoder::new(Some(&data));
                let items = d
                    .get_collection(false, |r| Ok((r.get::<u8>()?, r.get::<u32>()?)))?
                    .unwrap();
                let mut result = vec![d.get::<u8>()?];
                for (a, b) in items {
                    result.extend([a, b as u8]);
                }
                group.record(&result);
            }
            for n in lengths() {
                let mut w = Net8Encoder::new();
                w.add_collection(Some([Some(n), Some(1)]), |w, k| {
                    w.add_collection(Some((0..k).map(Some)), |w, i| {
                        w.add((i % 128) as u32)?;
                        Ok(())
                    })?;
                    Ok(())
                })?
                .add(165u8)?;
                let data = w.encode().unwrap();
                let mut d = Net8Decoder::new(Some(&data));
                let lists = d
                    .get_collection(false, |r| {
                        Ok(r.get_collection(false, |x| Ok(x.get::<u32>()? as u8))?
                            .unwrap())
                    })?
                    .unwrap();
                assert_eq!(lists.len(), 2);
                assert_eq!(lists[0].len(), n as usize);
                assert_eq!(lists[1].len(), 1);
                let mut result = vec![d.get::<u8>()?];
                result.extend(lists.into_iter().flatten());
                group.record(&result);
            }
        }
        if label == "collection-iter" {
            for n in lengths() {
                let src = sequence(n, label)?;
                let mut d = Net8Decoder::new(Some(&src));
                let mut status = 0u8;
                let stopped = d.visit_collection(false, |r| {
                    status = r.get()?;
                    Err(std::io::Error::other("break"))
                });
                assert_eq!(stopped.is_err(), n > 0);
                let mut result = vec![status, d.get()?];
                result.extend(d.get::<u32>()?.to_le_bytes());
                result.push(d.get()?);
                group.record(&result);
            }
        }
        group.flush(out, label)?;
    }
    out.flush()
}
