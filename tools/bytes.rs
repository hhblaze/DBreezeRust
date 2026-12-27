mod byte_fields;
use dbreeze::{
    Result,
    data_types::DateTime,
    utils::{ByteListComparer, BytesProcessing as B, LittleEndian, StringProcessing as S},
};

fn hex(bytes: Option<impl AsRef<[u8]>>) -> String {
    bytes.map_or_else(|| "-".into(), |v| B::to_hex(v.as_ref()))
}
fn text(s: Option<String>) -> String {
    s.map_or_else(|| "-".into(), |s| B::to_hex(s.as_bytes()))
}
fn num(n: Option<usize>) -> isize {
    n.map_or(-1, |i| i as isize)
}
fn integer<T: LittleEndian + std::fmt::Debug + PartialEq + Copy>(v: T) -> Result<()> {
    let b = v.to_db_le();
    assert_eq!(v, T::from_db_le(b.as_ref())?);
    println!("I {}", B::to_hex(b.as_ref()));
    Ok(())
}
fn main() -> Result<()> {
    byte_fields::run()?;
    for seed in [
        0,
        1,
        127,
        128,
        255,
        256,
        32767,
        32768,
        65535,
        65536,
        2147483647,
        2147483648,
        4294967295,
        0x7654321089abcdef,
        1u64 << 63,
        u64::MAX,
    ] {
        macro_rules! ints { ($($t:ty),*) => { $(integer(seed as $t)?; integer(None::<$t>)?; integer(Some(seed as $t))?;)* }; }
        ints!(i16, u16, i32, u32, i64, u64);
    }
    for ticks in [0, 1, 630822816000000000, 3155378975999999999] {
        let d = DateTime(ticks);
        let b = B::encode_legacy_date(d)?;
        assert_eq!(d, B::decode_legacy_date(&b)?);
        println!("I {}", B::to_hex(&b));
    }
    let data = [
        vec![],
        vec![0],
        vec![1],
        vec![255],
        vec![0, 2],
        vec![0, 0],
        vec![1, 0],
        vec![255, 255],
        vec![0, 255, 1, 0],
        vec![0, 0, 0, 0, 0, 3],
        vec![1, 0, 0, 0, 4, 5, 6, 7],
        vec![0, 0, 0, 0, 0, 0, 0, 0, 3, 2, 1, 0, 255, 0, 4, 0],
        vec![0, 0, 0, 0, 0, 0, 0, 1, 3, 2, 1, 0, 255, 0, 4, 0],
        S::utf8_bytes("Ж-周"),
        (0..=255).collect(),
    ];
    for b in &data {
        println!(
            "A {} {} {} {} {} {}",
            B::to_hex(&B::clone_array(b)),
            B::to_hex(&B::reverse(b)),
            B::to_hex(B::remove_leading(b, 0)),
            B::to_hex(&B::crc16(b)),
            B::dynamic_u64(b),
            B::dynamic_pointer_empty(b) as u8
        );
        println!(
            "H {} {} {} {} {} {}",
            B::to_hex(b),
            B::to_base64(b),
            B::hex_separated(b, ""),
            B::hex_separated(b, ":"),
            B::decimal_separated(b, "_"),
            hex(B::from_hex(&B::to_hex(b))?)
        );
        println!(
            "S {} {} {} {}",
            text(Some(S::ascii_string(b))),
            text(Some(S::utf8_string(b))),
            text(Some(S::unicode_string(b))),
            num(B::index_of_string(b, "周", S::utf8_bytes))
        );
        println!(
            "D {} {} {}",
            hex(B::decrement(b)),
            hex(B::increment(b, false)),
            hex(B::increment(b, true))
        );
        for i in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 16] {
            println!(
                "P {} {} {}",
                hex(B::step_prefix(b, i, true)),
                hex(B::step_prefix(b, i, false)),
                B::pointer_empty(b, i as u16) as u8
            );
            let i = i as usize;
            println!(
                "L {} {} {} {} {}",
                B::to_hex(&B::enlarge_big_endian(b, i)),
                B::to_hex(&B::enlarge_little_endian(b, i)),
                hex(B::substring(b, i, None)),
                hex(B::substring(b, i, Some(3))),
                B::to_hex(&B::copy_inside_growing(b, i, &[3, 2])?)
            );
        }
        for d in &data {
            let cmp = B::compare(Some(b), Some(d));
            println!(
                "C {} {} {} {} {} {} {} {}",
                B::to_hex(&B::concat(&[b, d])),
                num(B::index_of(b, d)),
                B::equality_broken_index(Some(b), Some(d)),
                B::equals(Some(b), Some(d)) as u8,
                B::starts_with(Some(b), Some(d)) as u8,
                cmp.is_gt() as u8,
                cmp.is_le() as u8,
                ByteListComparer.compare(b, d) as i8
            );
        }
    }
    for s in [
        None,
        Some(""),
        Some("abcd"),
        Some("汉字0123"),
        Some("éüßЖö"),
        Some("🐝ab🐝"),
        Some("D🐝ṳe"),
        Some("123456789xyz"),
        Some("\0abc\0"),
    ] {
        if let Some(s) = s {
            println!(
                "T {} {} {} {}",
                B::to_hex(&S::ascii_bytes(s)),
                B::to_hex(&S::unicode_bytes(s)),
                B::to_hex(&S::utf8_bytes(s)),
                S::reverse_utf16(s)
                    .into_iter()
                    .map(|u| format!("{u:04X}"))
                    .collect::<String>()
            );
        }
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16] {
            for ascii in [false, true] {
                match B::fixed_size_column(s, n, ascii) {
                    Ok(col) => println!(
                        "F {} {}",
                        B::to_hex(&col),
                        text(B::read_fixed_size_column(&col, ascii)?)
                    ),
                    Err(_) if n < 4 => println!("F error"),
                    Err(e) => return Err(e),
                }
            }
        }
    }
    for v in 0..=255 {
        println!("B {} {}", B::to_hex(&[v]), B::to_hex(&B::bits(v)));
    }
    let raw = B::doubles_to_bytes(&[
        0.0,
        -0.0,
        -123.5,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::from_bits(1),
        f64::from_bits(0x7ff8000000000042),
    ]);
    println!(
        "V {} {}",
        B::to_hex(&raw),
        B::to_hex(&B::doubles_to_bytes(&B::bytes_to_doubles(&raw)?))
    );
    for input in ["", "abc", "abcd.abc", "ababa.abcabc", "🐝abcd"] {
        println!(
            "R {}",
            text(Some(S::replace_multiple(
                input,
                &[
                    ("a", "abc"),
                    ("abc", "!"),
                    ("ab", "?"),
                    (".", "..."),
                    ("🐝", "Ж")
                ]
            )?))
        );
    }
    Ok(())
}
