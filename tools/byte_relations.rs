use dbreeze::{
    Result,
    utils::{ByteListComparer, BytesProcessing as B, FieldError},
};
use std::io::{BufWriter, Write};

fn read(value: Result<i32>) -> Result<i32> {
    match value {
        Err(e) if FieldError::from_io(&e) == Some(FieldError::NullReference) => Ok(i32::MIN),
        r => r,
    }
}
fn index(n: Option<usize>) -> i32 {
    n.map_or(-1, |i| i32::try_from(i).unwrap())
}

fn main() -> Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let c = ByteListComparer::default();
    let mut pair = |a: Option<&[u8]>, b: Option<&[u8]>| -> Result<()> {
        let order = B::compare(a, b);
        let eq = B::equals(a, b);
        for flag in [
            eq,
            eq,
            B::starts_with(a, b),
            order.is_lt(),
            order.is_le(),
            order.is_gt(),
            order.is_ge(),
        ] {
            out.write_all(&[u8::from(flag)])?;
        }
        let array = read(c.compare_arrays(a, b))?;
        let list = read(c.compare_lists(a, b))?;
        if let (Some(a), Some(b)) = (a, b) {
            assert_eq!(c.compare(a, b), order);
            assert_eq!(array.signum(), order as i32);
            assert_eq!(list.signum(), order as i32);
        }
        for n in [
            B::equality_broken_index(a, b) as i32,
            index(B::index_of_in_array(a, b)),
            index(B::index_of(a.unwrap_or_default(), b.unwrap_or_default())),
            array,
            list,
            list,
            list,
        ] {
            out.write_all(&n.to_le_bytes())?;
        }
        Ok(())
    };
    let mut samples = vec![None];
    for n in 0..=4 {
        for mut i in 0..3_usize.pow(n) {
            samples.push(Some(
                (0..n)
                    .map(|_| {
                        let x = [0, 127, 255][i % 3];
                        i /= 3;
                        x
                    })
                    .collect::<Vec<_>>(),
            ));
        }
    }
    for x in &samples {
        for y in &samples {
            pair(x.as_deref(), y.as_deref())?;
        }
    }
    for n in [0, 15, 32, 63] {
        let mut a = vec![0; n + 1];
        let mut b = vec![0; n + 1];
        for x in 0..=255 {
            for y in 0..=255 {
                a[n] = x;
                b[n] = y;
                pair(Some(&a), Some(&b))?;
            }
        }
    }
    for n in [
        0, 1, 7, 8, 15, 16, 31, 32, 63, 64, 127, 128, 255, 256, 4095, 4096,
    ] {
        let a = vec![42; n];
        let mut b = vec![42; n + 7];
        pair(Some(&a), Some(&b))?;
        pair(Some(&b), Some(&a))?;
        pair(Some(&b), Some(&b))?;
        b[n] = 99;
        pair(Some(&a), Some(&b))?;
        pair(Some(&b), Some(&a))?;
    }
    for w in 0..=u16::MAX {
        let mut pointer = |p: Option<&[u8]>| {
            out.write_all(&[
                u8::from(B::pointer_empty_from_array(p, w)),
                u8::from(B::dynamic_pointer_empty_from_array(p)),
            ])
        };
        pointer(None)?;
        pointer(Some(&[]))?;
        if !matches!(w, 0..=256 | 512 | 4096 | 65535) {
            continue;
        }
        let i = usize::from(w);
        let mut data = vec![0; i + 1];
        pointer(Some(&data[..i]))?;
        pointer(Some(&data))?;
        data[i] = 1;
        pointer(Some(&data))?;
        if i > 0 {
            pointer(Some(&data[..i - 1]))?;
            data[i - 1] = 1;
            pointer(Some(&data[..i]))?;
        }
        if i <= 16 {
            for k in 0..16 {
                for bit in 0..8 {
                    let mut p = [0; 16];
                    p[k] = 1 << bit;
                    pointer(Some(&p))?;
                }
            }
        }
    }
    let utf16 = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    let texts = [
        None,
        Some(vec![]),
        Some(utf16("a")),
        Some(utf16("aa")),
        Some(utf16("?")),
        Some(utf16("ф")),
        Some(utf16("🚀")),
        Some(vec![0xd800]),
        Some(vec![0xdc00]),
        Some(vec![97, 0xd800, 63]),
        Some(utf16("a\0b")),
    ];
    let unicode: Vec<u8> = utf16("aф🚀")
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let arrays: [Option<&[u8]>; 7] = [
        None,
        Some(b""),
        Some(b"aba?aa??"),
        Some("zzzф🚀".as_bytes()),
        Some(&unicode),
        Some("??a�?�".as_bytes()),
        Some(b"xxa\0b"),
    ];
    for mode in 0..5 {
        for text in &texts {
            for a in arrays {
                let encode = |s: &[u16]| -> Vec<u8> {
                    match mode {
                        1 => String::from_utf16_lossy(s).into_bytes(),
                        2 => String::from_utf16_lossy(s)
                            .encode_utf16()
                            .flat_map(u16::to_le_bytes)
                            .collect(),
                        3 => s
                            .iter()
                            .map(|&u| if u <= 127 { u as u8 } else { b'?' })
                            .collect(),
                        4 => s.iter().filter(|&&u| u <= 127).map(|&u| u as u8).collect(),
                        _ => unreachable!(),
                    }
                };
                let f = (mode != 0).then_some(|s: &[u16]| Ok(encode(s)));
                let result = read(B::index_of_string_from_array(a, text.as_deref(), f).map(index))?;
                if mode != 0
                    && let (Some(a), Some(t)) = (a, text)
                    && let Ok(s) = String::from_utf16(t)
                {
                    assert_eq!(
                        index(B::index_of_string(a, &s, |s| encode(&utf16(s)))),
                        result
                    );
                }
                out.write_all(&result.to_le_bytes())?;
                out.write_all(&result.to_le_bytes())?;
            }
        }
    }
    out.flush()
}
