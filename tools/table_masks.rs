//! Exhaustive short masks, all UTF-16 single units and nullable list members.
use dbreeze::{Result, exceptions::DBreezeException, user_tables::*, utils::FieldError};
use std::io::{self, Write};

fn samples() -> Vec<Option<Vec<u16>>> {
    let mut all = vec![
        None,
        Some(vec![0xd800]),
        Some(vec![0xd801]),
        Some(vec![0xd800, 42]),
        Some(vec![0xd800, 35, 47, 120]),
        Some(vec![0xdc00]),
    ];
    all.extend(
        [
            "😀", "😀/я", "😀/#/x", "я/$", "a#/b#/c", "a1/b22/c", "*/#", "\0",
        ]
        .into_iter()
        .map(|s| Some(s.encode_utf16().collect())),
    );
    let mut layer = vec![Vec::new()];
    for _ in 0..=4 {
        all.extend(layer.iter().cloned().map(Some));
        layer = layer
            .iter()
            .flat_map(|prefix| {
                b"ab/#*$".iter().map(move |&c| {
                    let mut s = prefix.clone();
                    s.push(u16::from(c));
                    s
                })
            })
            .collect();
    }
    all
}
#[derive(Default)]
struct Block {
    bytes: Vec<u8>,
    count: usize,
}
impl Block {
    fn emit(&mut self, tag: u8, units: &[u16]) {
        let n = i16::try_from(1 + units.len() * 2).unwrap();
        self.bytes.extend(n.to_le_bytes());
        self.bytes.push(tag);
        for unit in units {
            self.bytes.extend(unit.to_le_bytes());
        }
        self.count += 1;
    }
    fn error(&mut self, error: io::Error) {
        let tag = match FieldError::from_io(&error) {
            Some(FieldError::NullReference) => 2,
            Some(FieldError::IndexOutOfRange) => 3,
            Some(FieldError::ArgumentNull) => 4,
            _ if error
                .get_ref()
                .is_some_and(|e| e.is::<TableNameEncodingError>()) =>
            {
                5
            }
            _ => DBreezeException::from_io(&error).unwrap().code as u8,
        };
        self.emit(tag, &[]);
    }
    fn add(&mut self, result: Result<bool>) {
        match result {
            Ok(value) => self.emit(value.into(), &[]),
            Err(error) => self.error(error),
        }
    }
    fn validate(&mut self, s: Option<&[u16]>, pattern: bool) {
        if pattern {
            match user_table_pattern_is_ok_net8(s) {
                Ok(value) => self.emit(1, value),
                Err(error) => self.error(error),
            }
        } else {
            self.add(user_table_name_is_ok_net8(s).map(|_| true));
        }
    }
    fn send(&mut self, label: &str, out: &mut impl Write) -> Result<()> {
        writeln!(out, "{label}\t{}\t{}", self.count, self.bytes.len())?;
        out.write_all(&self.bytes)?;
        self.bytes.clear();
        self.count = 0;
        Ok(())
    }
}
fn main() -> Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    let values = samples();
    let samples: Vec<_> = values.iter().map(Option::as_deref).collect();
    let mut block = Block::default();
    for pattern in [false, true] {
        for unit in 0..=u16::MAX {
            block.validate(Some(&[unit]), pattern);
        }
        for &s in &samples {
            block.validate(s, pattern);
        }
        block.send(if pattern { "pattern" } else { "name" }, &mut output)?;
    }
    for &a in &samples {
        for &b in &samples {
            block.add(patterns_intersect_net8(a, b));
        }
    }
    block.send("pair", &mut output)?;
    let star = Some(&[42u16][..]);
    let mut lists = vec![
        None,
        Some(vec![]),
        Some(vec![None]),
        Some(vec![star, None]),
        Some(vec![None, star]),
    ];
    for i in (0..samples.len()).step_by(4) {
        lists.push(Some(
            (0..=i % 5)
                .map(|j| samples[(i + 17 * j) % samples.len()])
                .collect(),
        ));
    }
    for list in &lists {
        for &s in &samples {
            block.add(table_names_contains_net8(list.as_deref(), s));
        }
    }
    block.send("contains", &mut output)?;
    for a in &lists {
        for b in &lists {
            block.add(table_names_intersect_net8(a.as_deref(), b.as_deref()));
        }
    }
    block.send("lists", &mut output)?;
    output.flush()
}
