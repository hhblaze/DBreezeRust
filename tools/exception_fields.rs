use dbreeze::{
    Result,
    data_types::EnumValue,
    exceptions::{
        Cause, ClrExceptionText, DBreezeErrorCode as Code, DBreezeException as Db,
        TableNotOperableException as Table,
    },
    utils::FieldError,
};
use std::{
    borrow::Cow,
    error::Error,
    io::{BufWriter, Write},
};

type Units = Vec<u16>;
type Identity = Option<*const ()>;
fn units(text: &str) -> Units {
    text.encode_utf16().collect()
}
fn messages() -> impl Iterator<Item = Option<Units>> {
    [
        None,
        Some(vec![]),
        Some(units("name {0} {{1}}")),
        Some(units("a\0b\n\r\t")),
        Some(vec![0xd800, 88, 0xdc00]),
        Some(units("стол Ж 𐐷")),
    ]
    .into_iter()
    .chain((0..=u16::MAX).map(|c| Some(vec![c])))
}
fn sources() -> impl Iterator<Item = Option<Units>> {
    let mut unmatched = units("Ж😀");
    unmatched.push(0xd800);
    [
        None,
        Some(units("System.InvalidOperationException: test")),
        Some(unmatched),
        Some(units("JSON {\"k\":2}")),
        Some(units("T{1}Ж")),
        Some(units("{{{0}}}")),
        Some(units("{0,3}")),
        Some(units("a\0b\r\n")),
    ]
    .into_iter()
    .chain((0..=8).flat_map(|len| {
        (0..3_usize.pow(len)).map(move |mut n| {
            Some(
                (0..len)
                    .map(|_| {
                        let x = b"x{}"[n % 3];
                        n /= 3;
                        u16::from(x)
                    })
                    .collect(),
            )
        })
    }))
}
fn cause(text: Option<Units>) -> (Option<Cause>, Identity) {
    let error: Option<Cause> = text.map(|s| ClrExceptionText(s).into());
    let id = error.as_deref().map(|e| std::ptr::from_ref(e).cast());
    (error, id)
}
#[derive(Default)]
struct Output {
    data: Vec<u8>,
    count: usize,
}
impl Output {
    fn message(&mut self, tag: u8, e: &dyn Error, id: Identity, msg: Cow<'_, [u16]>) {
        let source = e.source().map(|e| std::ptr::from_ref(e).cast());
        if source.is_some() {
            assert_eq!(source, id)
        }
        self.data
            .extend_from_slice(&i16::try_from(2 + 2 * msg.len()).unwrap().to_le_bytes());
        self.data.extend([tag, u8::from(source.is_some())]);
        for unit in msg.as_ref() {
            self.data.extend_from_slice(&unit.to_le_bytes());
        }
        self.count += 1;
    }
    fn db(&mut self, result: Result<Db>, id: Identity) {
        match result {
            Ok(e) => self.message(1, &e, id, e.message_utf16()),
            Err(e) => {
                let status: i16 = match FieldError::from_io(&e) {
                    Some(FieldError::NullReference) => -1,
                    Some(FieldError::Format) => -2,
                    _ => panic!("unexpected factory error {e}"),
                };
                self.data.extend_from_slice(&status.to_le_bytes());
                self.count += 1;
            }
        }
    }
    fn table(&mut self, e: Table, id: Identity) {
        self.message(2, &e, id, e.message_utf16())
    }
    fn flush(&mut self, group: &str, out: &mut impl Write) -> Result<()> {
        writeln!(out, "{group}\t{}\t{}", self.count, self.data.len())?;
        out.write_all(&self.data)?;
        self.count = 0;
        self.data.clear();
        Ok(())
    }
}
fn main() -> Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut b = Output::default();
    b.db(Ok(Db::default()), None);
    b.flush("db", &mut out)?;
    b.table(Table::default(), None);
    b.flush("table", &mut out)?;
    for v in messages() {
        b.db(Ok(Db::from_utf16(v.as_deref(), None)), None)
    }
    b.flush("db-message", &mut out)?;
    for v in messages() {
        b.table(Table::from_utf16(v.as_deref(), None), None)
    }
    b.flush("table-message", &mut out)?;
    for v in messages() {
        b.db(Ok(Db::from_utf16(v.as_deref(), None)), None);
        let (source, id) = cause(Some(units("cause")));
        b.db(Ok(Db::from_utf16(v.as_deref(), source)), id);
    }
    b.flush("db-inner", &mut out)?;
    for v in messages() {
        b.table(Table::from_utf16(v.as_deref(), None), None);
        let (source, id) = cause(Some(units("cause")));
        b.table(Table::from_utf16(v.as_deref(), source), id);
    }
    b.flush("table-inner", &mut out)?;
    for text in sources() {
        let (source, id) = cause(text);
        let result = source.map_or_else(
            || Db::throw_net8(Code::DatabaseOperable, None, None),
            Db::from_cause,
        );
        b.db(result, id);
    }
    b.flush("cause", &mut out)?;
    let codes: Vec<_> = Code::ALL
        .iter()
        .copied()
        .map(EnumValue::from)
        .chain([i32::MIN, -1, 50, i32::MAX].map(EnumValue::from_raw))
        .collect();
    for &code in &codes {
        b.db(
            code.variant()
                .map_or_else(|| Db::throw_net8(code, None, None), Db::from_code),
            None,
        );
    }
    b.flush("code", &mut out)?;
    for &code in &codes {
        let n = if code.variant() == Some(Code::RegisterTableWrite) {
            usize::MAX
        } else {
            8
        };
        for text in sources().take(n) {
            let (source, id) = cause(text);
            b.db(Db::throw_net8(code, None, source), id);
        }
    }
    b.flush("code-inner", &mut out)?;
    for &code in &codes {
        for detail in messages().take(6) {
            for text in sources().take(8) {
                let (source, id) = cause(text);
                b.db(Db::throw_net8(code, detail.as_deref(), source), id);
            }
        }
    }
    for text in sources() {
        let (source, id) = cause(text);
        b.db(Db::throw(Code::RegisterTableWrite, "ignored", source), id);
    }
    for detail in messages() {
        let (source, id) = cause(Some(units("cause")));
        b.db(Db::throw_net8(Code::Commit, detail.as_deref(), source), id);
    }
    b.flush("code-message", &mut out)?;
    out.flush()
}
