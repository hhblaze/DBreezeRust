use dbreeze::{
    Result,
    text_search::{Net8AesKeyInfo as Info, TextStreamCrypto, WabiStreamCrypto as Crypto},
    utils::{BytesProcessing, FieldError},
};
use std::io::{BufWriter, Write};
fn hex(value: &[u8]) -> String {
    BytesProcessing::to_hex(value)
}
fn units(s: Option<&[u16]>) -> String {
    s.map(|x| x.iter().map(|u| format!("{u:04X}")).collect())
        .unwrap_or_else(|| "null".to_owned())
}
fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn plain(s: Option<String>) -> String {
    s.map_or_else(|| "null".into(), |s| units(Some(&text(&s))))
}
fn pattern(n: i32) -> Option<Vec<u8>> {
    (n >= 0).then(|| (0..n).map(|i| (i * 151 + 19) as u8).collect())
}
fn outcome<T>(v: Result<T>, show: impl FnOnce(T) -> String) -> String {
    match v {
        Ok(value) => show(value),
        Err(e) => FieldError::from_io(&e)
            .unwrap_or_else(|| panic!("unexpected error {e}"))
            .exception_name()
            .to_owned(),
    }
}
fn parameters(out: &mut impl Write) -> Result<()> {
    let values = [
        None,
        Some(vec![]),
        Some(text("0")),
        Some(text("ab")),
        Some(text("X0")),
        Some(text(&"F".repeat(30))),
        Some(text(&"a".repeat(32))),
        Some(text(&"c".repeat(48))),
        Some(text(&"d".repeat(64))),
        Some(text(" \t")),
        Some(vec![0xd800, 67]),
        Some(text("１１")),
        Some(text(&"F".repeat(34))),
    ];
    let mut info = Info::default();
    writeln!(
        out,
        "blank [{}] [{}]",
        units(info.key.as_deref()),
        units(info.iv.as_deref())
    )?;
    for key in &values {
        for iv in &values {
            info.key.clone_from(key);
            info.iv.clone_from(iv);
            let result = outcome(
                info.cipher().and_then(|c| c.text_encrypt("constant")),
                |v| hex(&v),
            );
            writeln!(
                out,
                "hex [{}] [{}] [{result}]",
                units(info.key.as_deref()),
                units(info.iv.as_deref())
            )?;
        }
    }
    for n in [-1, 0, 1, 15, 16, 17, 23, 24, 25, 31, 32, 33, 64] {
        for m in [-1, 0, 1, 15, 16, 17, 24, 32] {
            let mut key = pattern(n);
            let mut iv = pattern(m);
            let cipher = Crypto::new_net8(key.as_deref(), iv.as_deref());
            if let Some(k) = key.as_mut() {
                k.fill(0);
            }
            if let Some(i) = iv.as_mut() {
                i.fill(0);
            }
            let result = outcome(cipher.and_then(|c| c.text_encrypt("constant")), |v| hex(&v));
            writeln!(out, "raw {n} {m} [{result}]")?;
        }
    }
    let a = Crypto::generate_key_net8()?;
    let b = Crypto::generate_key_net8()?;
    assert!(a.key != b.key && a.iv != b.iv);
    for item in [a, b] {
        let c = item.cipher()?;
        assert_eq!(c.text_decrypt(&c.text_encrypt("check")?)?, "check");
        let key = String::from_utf16(&item.key.unwrap()).unwrap();
        let iv = String::from_utf16(&item.iv.unwrap()).unwrap();
        let flag = |x: bool| if x { "True" } else { "False" };
        writeln!(
            out,
            "random {} {} {} {}",
            key.len(),
            iv.len(),
            flag(key == key.to_ascii_uppercase()),
            flag(iv == iv.to_ascii_uppercase())
        )?;
    }
    Ok(())
}
fn samples() -> impl Iterator<Item = Option<Vec<u16>>> {
    [
        None,
        Some(vec![]),
        Some(vec![0]),
        Some(vec![97, 0xd800, 98]),
        Some(vec![0xdc00, 0xd800]),
        Some(vec![122, 0xd83d, 0xde00, 0xdc00, 0xd800]),
        Some(text("\t\u{a0}\u{3000}\u{85}")),
        Some(text("0f")),
        Some(text("0")),
        Some(text("GhF7")),
        Some(text("abcdE1")),
        Some(text("Жéß𐐷😀")),
    ]
    .into_iter()
    .chain([15, 16, 17, 31, 32, 33, 127, 128, 129].map(|n| Some(vec![97; n])))
    .chain((0..=u16::MAX).map(|c| Some(vec![c])))
}
fn main() -> Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    parameters(&mut out)?;
    let c = Crypto::new(&pattern(32).unwrap(), [255; 16])?;
    let service: &dyn TextStreamCrypto = &c;
    for sample in samples() {
        let value = sample.as_deref();
        let a = outcome(c.text_encrypt_net8(value), |b| hex(&b));
        assert_eq!(a, outcome(service.text_encrypt_net8(value), |b| hex(&b)));
        let b = outcome(c.helper_text_encryptor_hex_net8(value, true), plain);
        let d = outcome(c.helper_text_encryptor_hex_net8(value, false), plain);
        writeln!(out, "encode [{}] [{a}] [{b}] [{d}]", units(value))?;
    }
    for i in -1..=128 {
        let data = pattern(i);
        let bytes = data.as_deref();
        let value = service.text_decrypt_net8(bytes)?;
        assert_eq!(value, c.text_decrypt_net8(bytes)?);
        writeln!(out, "decode {i} [{}]", plain(value))?;
    }
    for i in 0..=u8::MAX {
        writeln!(
            out,
            "octet {i} [{}]",
            plain(service.text_decrypt_net8(Some(&[i]))?)
        )?;
    }
    out.flush()
}
