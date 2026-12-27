//! Match virtual System.Object.ToString calls on text wrappers.
use dbreeze::{
    data_types::{DbAscii, DbText, DbTextEncoding, DbUnicode, DbUtf8},
    utils::BytesProcessing,
};
use std::fmt::{Display, Write as _};
use std::io::{self, Write};

fn emit(out: &mut String, v: Option<&impl Display>) {
    if let Some(value) = v {
        writeln!(
            out,
            "{}",
            BytesProcessing::to_hex(value.to_string().as_bytes())
        )
        .unwrap();
    } else {
        out.push_str("null\n")
    }
}

fn probe<T: Display + DbTextEncoding>(
    name: &str,
    make: fn(&[u8]) -> T,
    set: impl Fn(&mut T, &str),
) -> io::Result<()> {
    let mut out = format!("@DBreeze.DataTypes.{name}\n");
    let mut raw = DbText::<T>::from_bytes(None)?;
    emit(&mut out, raw.get().map(String::from_utf16_lossy).as_ref());
    emit(&mut out, Some(&make(&[])));
    for b in 0..=u8::MAX {
        emit(&mut out, Some(&make(&[b])));
    }
    for n in 0..=u16::MAX {
        emit(&mut out, Some(&make(&n.to_be_bytes())));
    }
    let mut value = make(&[]);
    raw.set(Some(vec![65]));
    raw.set(None);
    emit(&mut out, raw.get().map(String::from_utf16_lossy).as_ref());
    for s in ["", "\0", "Å🐝", "Ж<>+\r\n"] {
        set(&mut value, s);
        emit(&mut out, Some(&value));
    }
    io::stdout().write_all(out.as_bytes())
}
fn main() -> io::Result<()> {
    probe("DbAscii", DbAscii::from_bytes, |x, s| x.set(s))?;
    probe("DbUTF8", DbUtf8::from_bytes, |x, s| x.set(s))?;
    probe("DbUnicode", DbUnicode::from_bytes, |x, s| x.set(s))
}
