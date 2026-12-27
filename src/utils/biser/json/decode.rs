use super::*;

/// A schema-directed reader. Each visitor consumes one property value or
/// array item. On error the cursor returns to the start of the operation.
pub trait JsonDecode: Sized {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self>;
}
pub struct JsonDecoder<'a> {
    input: &'a str,
    unpaired: &'a [(usize, u16)],
    pos: usize,
    pub(super) settings: JsonSettings,
    strict: bool,
    depth: usize,
}

impl<'a> JsonDecoder<'a> {
    pub fn new(input: &'a str) -> Self {
        Self::with_settings(input, JsonSettings::default())
    }
    pub fn with_settings(input: &'a str, settings: JsonSettings) -> Self {
        Self::with_units(input, settings, &[])
    }
    pub(super) fn with_units(
        input: &'a str,
        settings: JsonSettings,
        unpaired: &'a [(usize, u16)],
    ) -> Self {
        Self {
            input,
            unpaired,
            pos: 0,
            depth: 0,
            settings,
            strict: false,
        }
    }
    /// Require standard JSON escapes, paired surrogates and escaped controls.
    pub fn strict(input: &'a str, settings: JsonSettings) -> Self {
        Self {
            strict: true,
            ..Self::with_settings(input, settings)
        }
    }
    pub(super) fn source_units(&self, start: usize) -> (&'a str, &'a [(usize, u16)]) {
        let first = self.unpaired.partition_point(|(at, _)| *at < start);
        let end = self.unpaired.partition_point(|(at, _)| *at < self.pos);
        (&self.input[start..self.pos], &self.unpaired[first..end])
    }
    pub fn position(&self) -> usize {
        self.pos
    }
    pub fn finish(&mut self) -> Result<()> {
        self.ws();
        check(
            self.pos > 0
                && self.pos == self.input.len()
                && self.depth == 0
                && !self.input.trim().is_empty(),
            "missing value or trailing JSON",
        )
    }
    fn attempt<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let start = self.pos;
        f(self).inspect_err(|_| self.pos = start)
    }
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\r' | b'\n' | b'\t')) {
            self.pos += 1;
        }
    }
    fn take(&mut self, b: u8) -> bool {
        if self.peek() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, b: u8) -> Result<()> {
        check(self.take(b), "unexpected JSON token")
    }
    fn literal(&mut self, s: &str) -> bool {
        if self.input.as_bytes()[self.pos..].starts_with(s.as_bytes()) {
            let end = self.pos + s.len();
            if matches!(
                self.input.as_bytes().get(end),
                None | Some(b' ' | b'\r' | b'\n' | b'\t' | b',' | b']' | b'}')
            ) {
                self.pos = end;
                return true;
            }
        }
        false
    }
    /// Consume null only if present.
    pub fn check_null(&mut self) -> bool {
        let start = self.pos;
        self.ws();
        if self.literal("null") {
            true
        } else {
            self.pos = start;
            false
        }
    }
    pub fn get<T: JsonDecode>(&mut self) -> Result<T> {
        self.attempt(|d| {
            d.ws();
            T::read_json(d)
        })
    }
    pub fn get_list(
        &mut self,
        check_null: bool,
        mut visit: impl FnMut(usize, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        self.collection(true, check_null, |i, d| visit(i, d))
    }
    pub fn get_dictionary<K: FromStr>(
        &mut self,
        check_null: bool,
        mut visit: impl FnMut(K, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        self.collection(false, check_null, |_, d| {
            let key = d
                .string()?
                .parse::<K>()
                .map_err(|_| invalid("invalid JSON property key"))?;
            d.ws();
            d.expect(b':')?;
            d.ws();
            let start = d.pos;
            visit(key, d)?;
            check(d.pos > start, "JSON visitor did not consume property value")
        })
    }
    fn collection(
        &mut self,
        array: bool,
        nullable: bool,
        mut visit: impl FnMut(usize, &mut Self) -> Result<()>,
    ) -> Result<usize> {
        check(self.depth < LIMIT, "JSON nesting limit")?;
        self.depth += 1;
        let result = self.attempt(|d| {
            d.ws();
            if nullable && d.check_null() {
                return Ok(0);
            }
            let (open, close) = if array { (b'[', b']') } else { (b'{', b'}') };
            d.expect(open)?;
            d.ws();
            let mut n = 0;
            if d.take(close) {
                return Ok(n);
            }
            loop {
                let before = d.pos;
                visit(n, d)?;
                check(d.pos > before, "JSON visitor did not consume an item")?;
                n += 1;
                d.ws();
                if d.take(close) {
                    return Ok(n);
                }
                d.expect(b',')?;
                d.ws();
                check(d.peek() != Some(close), "trailing JSON comma")?;
            }
        });
        self.depth -= 1;
        result
    }
    /// Skip one complete value, including any nested structures.
    pub fn skip_value(&mut self) -> Result<()> {
        self.attempt(|d| {
            d.ws();
            match d.peek() {
                Some(b'{') => {
                    d.collection(false, false, |_, d| {
                        d.string()?;
                        d.ws();
                        d.expect(b':')?;
                        d.skip_value()
                    })?;
                }
                Some(b'[') => {
                    d.get_list(false, |_, d| d.skip_value())?;
                }
                Some(b'"') => {
                    d.string()?;
                }
                Some(b'n') => check(d.literal("null"), "bad JSON null")?,
                Some(b't' | b'f') => {
                    d.get::<bool>()?;
                }
                _ => {
                    d.number()?;
                }
            }
            Ok(())
        })
    }
    fn digits(&mut self) -> Result<()> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        check(self.pos > start, "expected JSON digit")
    }
    pub(super) fn number(&mut self) -> Result<&'a str> {
        let start = self.pos;
        self.take(b'-');
        if !self.take(b'0') {
            self.digits()?;
        }
        if self.take(b'.') {
            self.digits()?;
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') {
                self.take(b'-');
            }
            self.digits()?;
        }
        check(
            matches!(
                self.peek(),
                None | Some(b' ' | b'\r' | b'\n' | b'\t' | b',' | b']' | b'}')
            ),
            "bad JSON number",
        )?;
        Ok(&self.input[start..self.pos])
    }
    fn hex_unit(&mut self) -> Result<u16> {
        let mut unit = 0u16;
        for _ in 0..4 {
            let d = self
                .peek()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| invalid("bad JSON Unicode escape"))?;
            self.pos += 1;
            unit = unit * 16 + d as u16;
        }
        Ok(unit)
    }
    fn escaped_unicode(&mut self) -> Result<char> {
        let high = self.hex_unit()?;
        let code = if (0xd800..=0xdbff).contains(&high) {
            self.expect(b'\\')?;
            self.expect(b'u')?;
            let low = self.hex_unit()?;
            check((0xdc00..=0xdfff).contains(&low), "bad JSON surrogate")?;
            0x10000 + ((high as u32 - 0xd800) << 10) + low as u32 - 0xdc00
        } else {
            high as u32
        };
        char::from_u32(code).ok_or_else(|| invalid("invalid JSON scalar"))
    }
    fn biser_unicode(&mut self) -> char {
        let start = self.pos;
        if let Ok(c) = self.escaped_unicode() {
            return c;
        }
        // Literal 'u' for a malformed escape, one replacement character
        // for an isolated UTF-16 unit. The unit reader preserves its bits.
        self.pos = start;
        if self.hex_unit().is_ok() {
            char::REPLACEMENT_CHARACTER
        } else {
            self.pos = start;
            'u'
        }
    }

    pub(super) fn string(&mut self) -> Result<Cow<'a, str>> {
        self.expect(b'"')?;
        let mut start = self.pos;
        let mut output = String::new();
        loop {
            let b = self
                .peek()
                .ok_or_else(|| invalid("unterminated JSON string"))?;
            match b {
                b'"' => {
                    let tail = &self.input[start..self.pos];
                    self.pos += 1;
                    if output.is_empty() {
                        return Ok(Cow::Borrowed(tail));
                    }
                    output.push_str(tail);
                    return Ok(Cow::Owned(output));
                }
                b'\\' => {
                    output.push_str(&self.input[start..self.pos]);
                    self.pos += 1;
                    let c = self.input[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| invalid("truncated JSON escape"))?;
                    self.pos += c.len_utf8();
                    output.push(match c {
                        '"' | '\\' | '/' => c,
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' if self.strict => self.escaped_unicode()?,
                        'u' => self.biser_unicode(),
                        _ if self.strict => return Err(invalid("unknown JSON escape")),
                        _ => c,
                    });
                    start = self.pos;
                }
                0..=31 if self.strict => return Err(invalid("control byte in JSON string")),
                _ => self.pos += 1,
            }
        }
    }
}

impl<T: JsonDecode> JsonDecode for Option<T> {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        if d.check_null() {
            Ok(None)
        } else {
            d.get().map(Some)
        }
    }
}
impl JsonDecode for bool {
    fn read_json(d: &mut JsonDecoder<'_>) -> Result<Self> {
        if d.literal("true") {
            Ok(true)
        } else if d.literal("false") {
            Ok(false)
        } else {
            Err(invalid("bad JSON boolean"))
        }
    }
}
