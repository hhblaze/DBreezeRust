use dbreeze::{
    Result,
    utils::{BytesProcessing as B, FieldError, StringProcessing as S, Utf16Replacement},
};
use std::io::{BufWriter, Write};
const BUFFERS: [Option<&[u8]>; 12] = [
    None,
    Some(b""),
    Some(&[0]),
    Some(&[255]),
    Some(&[0, 0]),
    Some(&[255, 255]),
    Some(&[0, 1, 65]),
    Some(&[1, 2, 3, 99, 100, 127, 128, 255]),
    Some("λ🚀".as_bytes()),
    Some(&[0, 216, 1]),
    Some(&[0, 216, 0, 220]),
    Some(&[255, 254, 0]),
];

fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[derive(Default)]
struct Group {
    bytes: Vec<u8>,
    count: usize,
}
impl Group {
    fn length(&mut self, n: i16) {
        self.count += 1;
        self.bytes.extend_from_slice(&n.to_le_bytes());
    }
    fn error(&mut self, e: std::io::Error) {
        self.length(match FieldError::from_io(&e).unwrap() {
            FieldError::NullReference => -2,
            FieldError::ArgumentNull => -3,
            FieldError::Format => -4,
            FieldError::FixedSizeAscii => -5,
            FieldError::FixedSizeUtf8 => -6,
            _ => panic!("{e}"),
        })
    }
    fn unit(&mut self, s: &[u16]) {
        self.length(i16::try_from(s.len() * 2).unwrap());
        for v in s {
            self.bytes.extend_from_slice(&v.to_le_bytes())
        }
    }
    fn string(&mut self, s: String) {
        self.length(i16::try_from(s.encode_utf16().count() * 2).unwrap());
        for v in s.encode_utf16() {
            self.bytes.extend_from_slice(&v.to_le_bytes())
        }
    }
    fn bytes(&mut self, r: Result<Vec<u8>>) {
        match r {
            Ok(data) => {
                self.length(i16::try_from(data.len()).unwrap());
                self.bytes.extend_from_slice(&data)
            }
            Err(e) => self.error(e),
        }
    }
    fn encode(&mut self, s: Option<&[u16]>) {
        self.bytes(S::ascii_bytes_utf16(s));
        self.bytes(S::utf8_bytes_utf16(s));
        self.bytes(S::unicode_bytes_utf16(s));
        match S::reverse_units(s) {
            Ok(data) => self.unit(&data),
            Err(e) => self.error(e),
        }
        if let Some(raw) = s
            && let Ok(text) = String::from_utf16(raw)
        {
            assert_eq!(S::ascii_bytes_utf16(s).unwrap(), S::ascii_bytes(&text));
            assert_eq!(S::utf8_bytes_utf16(s).unwrap(), S::utf8_bytes(&text));
            assert_eq!(S::unicode_bytes_utf16(s).unwrap(), S::unicode_bytes(&text));
            assert_eq!(S::reverse_units(s).unwrap(), S::reverse_utf16(&text));
        }
    }
    fn decode(&mut self, data: Option<&[u8]>) {
        let b = data.unwrap_or_default();
        self.string(S::ascii_string(b));
        self.string(S::utf8_string(b));
        self.string(S::unicode_string(b));
        for value in [
            data.map(S::ascii_string),
            data.map(S::utf8_string),
            data.map(S::unicode_string),
        ] {
            if let Some(s) = value {
                self.string(s)
            } else {
                self.length(-1)
            }
        }
    }
    fn format(&mut self, data: Option<&[u8]>) {
        for _ in 0..2 {
            self.string(B::to_hex(data.unwrap_or_default()));
        }
        match B::to_base64_from_array(data) {
            Ok(s) => self.string(s),
            Err(e) => self.error(e),
        }
    }
    fn separate(&mut self, data: Option<&[u8]>, sep: Option<&[u16]>) {
        let a = B::hex_separated_utf16(data, sep);
        let b = B::decimal_separated_utf16(data, sep);
        if let Ok(s) = String::from_utf16(sep.unwrap_or_default()) {
            assert_eq!(a, u(&B::hex_separated(data.unwrap_or_default(), &s)));
            assert_eq!(b, u(&B::decimal_separated(data.unwrap_or_default(), &s)));
        }
        self.unit(&a);
        self.unit(&b);
    }
    fn parse(&mut self, s: Option<&[u16]>) {
        let result = B::from_hex_utf16(s);
        if let Some(s) = s
            && let Ok(text) = String::from_utf16(s)
        {
            let inspect =
                |r: Result<Option<Vec<u8>>>| r.map_err(|e| FieldError::from_io(&e).unwrap());
            assert_eq!(
                inspect(B::from_hex(&text)),
                inspect(B::from_hex_utf16(Some(s)))
            );
        }
        match result {
            Ok(Some(b)) => self.bytes(Ok(b)),
            Ok(None) => self.length(-1),
            Err(e) => self.error(e),
        }
    }
    fn column(&mut self, text: Option<&[u16]>, width: i16, ascii: bool) {
        let result = B::fixed_size_column_utf16(text, width, ascii);
        if let Some(raw) = text
            && let Ok(s) = String::from_utf16(raw)
        {
            let r = B::fixed_size_column(Some(&s), width, ascii);
            assert_eq!(
                r.as_ref().map_err(|e| e.to_string()),
                result.as_ref().map_err(|e| e.to_string())
            );
        }
        self.bytes(result);
    }
    fn read(&mut self, data: Option<&[u8]>) {
        for ascii in [false, true] {
            match B::read_fixed_size_column_from_array(data, ascii) {
                Ok(Some(s)) => self.string(s),
                Ok(None) => self.length(-1),
                Err(e) => self.error(e),
            }
        }
    }
    fn replace(&mut self, s: Option<&[u16]>, rules: Option<&[Utf16Replacement<'_>]>) {
        if let Some(out) = S::replace_multiple_utf16(s, rules) {
            self.unit(&out)
        } else {
            self.length(-1)
        }
    }
    fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.bytes.len())?;
        out.write_all(&self.bytes)?;
        self.bytes.clear();
        self.count = 0;
        Ok(())
    }
}

fn main() -> Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut g = Group::default();
    let text = [
        None,
        Some(u("")),
        Some(u("a")),
        Some(u("aa")),
        Some(u("?")),
        Some(u("A中🚀B")),
        Some(u("ф")),
        Some(u("🚀")),
        Some(vec![0xd800]),
        Some(vec![0xdc00]),
        Some(vec![97, 0xd800, 63]),
        Some(u("a\0b")),
        Some(vec![0xd800, 0xd800, 0xdc00]),
        Some(vec![0xdc00, 0xd800]),
        Some(vec![0xfffd]),
        Some(u("a.b$[a]?")),
        Some(u("a🚀a")),
    ];
    for s in &text {
        g.encode(s.as_deref());
    }
    for i in 0..=u16::MAX {
        g.encode(Some(&[i]));
    }
    for a in [
        0, 97, 0xd7ff, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xe000, 0xffff,
    ] {
        for b in (0..=u16::MAX).step_by(17) {
            g.encode(Some(&[a, b]));
        }
    }
    g.flush(&mut out, "encode")?;
    for b in BUFFERS {
        g.decode(b);
    }
    for i in 0..=255 {
        g.decode(Some(&[i]));
    }
    for i in 0..=u16::MAX {
        g.decode(Some(&i.to_le_bytes()));
    }
    let boundary = [
        0, 65, 127, 128, 143, 144, 159, 160, 191, 192, 193, 194, 223, 224, 237, 239, 240, 244, 245,
        255,
    ];
    for a in boundary {
        for b in boundary {
            for c in boundary {
                g.decode(Some(&[a, b, c]));
                for d in boundary {
                    g.decode(Some(&[a, b, c, d]));
                }
            }
        }
    }
    g.flush(&mut out, "decode")?;
    for b in BUFFERS {
        g.format(b);
    }
    for i in 0..=255 {
        g.string(B::to_hex(&[i]));
        g.format(Some(&[i]));
    }
    for i in 0..=u16::MAX {
        g.format(Some(&i.to_le_bytes()));
    }
    for i in (0..=u16::MAX).step_by(17) {
        g.format(Some(&[i as u8, (i >> 8) as u8, !i as u8]));
    }
    g.flush(&mut out, "format")?;
    let extra = [
        " ",
        " - ",
        "\t \u{a0}",
        "\u{feff}",
        "\u{2000}\u{2001}!",
        "\u{85}-",
    ]
    .map(|s| Some(u(s)));
    for sep in text.iter().chain(&extra) {
        for b in BUFFERS {
            g.separate(b, sep.as_deref());
        }
    }
    for i in 0..=u16::MAX {
        g.separate(Some(&i.to_le_bytes()), Some(&[i]));
    }
    g.flush(&mut out, "separator")?;
    let extra = [
        "00", "FF", "010203", "0aFf", "aAa", "0102 0", "FZ", "0x99", "-\n",
    ]
    .map(|s| Some(u(s)));
    for s in text.iter().chain(&extra) {
        g.parse(s.as_deref());
    }
    for i in 0..128 {
        for j in 0..128 {
            g.parse(Some(&[i, j]));
        }
    }
    g.flush(&mut out, "parse")?;
    for s in &text {
        for ascii in [false, true] {
            for width in [i16::MIN, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 11, 15, 32] {
                g.column(s.as_deref(), width, ascii);
            }
        }
    }
    for i in 0..=u16::MAX {
        let units = [97, 98, 99, i, 33];
        g.column(Some(&units), 4, false);
        g.column(Some(&units), 5, false);
        g.column(Some(&units), 4, true);
    }
    g.flush(&mut out, "column")?;
    for data in BUFFERS {
        g.read(data);
    }
    for i in 0..=u16::MAX {
        g.read(Some(&[
            (i >> 8) as u8,
            i as u8,
            65,
            0,
            240,
            159,
            154,
            128,
            255,
        ]));
    }
    g.flush(&mut out, "read")?;
    let dictionaries: [Option<&[Utf16Replacement<'_>]>; 8] = [
        None,
        Some(&[]),
        Some(&[(&[], Some(&[33]))]),
        Some(&[
            (&[97], Some(&[97, 97, 98])),
            (&[97, 97], Some(&[65])),
            (&[0xd83d, 0xde80], Some(&[122])),
            (&[], Some(&[63])),
        ]),
        Some(&[
            (&[0xd800], Some(&[36, 49])),
            (&[0xdc00], Some(&[121])),
            (&[0xd83d], Some(&[120])),
            (&[0xde80], Some(&[122])),
        ]),
        Some(&[
            (&[0xd83d, 0xde80], Some(&[98])),
            (&[0xd83d], Some(&[99])),
            (&[63], Some(&[63])),
            (&[97], Some(&[97])),
        ]),
        Some(&[
            (&[63], Some(&[97, 97])),
            (&[97], Some(&[63])),
            (&[97, 97], Some(&[97])),
            (&[], Some(&[])),
        ]),
        Some(&[
            (&[46], Some(&[36, 38])),
            (&[91, 97, 93], Some(&[92])),
            (&[97], None),
            (&[98], Some(&[0xd800])),
            (&[], Some(&[46])),
        ]),
    ];
    for dict in dictionaries {
        for s in &text {
            g.replace(s.as_deref(), dict);
        }
        for mut i in 0..1296 {
            let value: [u16; 4] = std::array::from_fn(|_| {
                let x = [97, 98, 0xd83d, 0xde80, 63, 46][i % 6];
                i /= 6;
                x
            });
            g.replace(Some(&value), dict);
        }
    }
    g.flush(&mut out, "replace")?;
    out.flush()
}
