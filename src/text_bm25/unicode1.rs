//! Unicode1 uses the same pinned Unicode 17.0 scalar properties and full
//! default case folding as DBreeze .NET. See tools/unicode1/generate.py.
use unicode_normalization::UnicodeNormalization;

const DATA: &[u8] = include_bytes!("unicode1.bin");
const PAGES: usize = 16 + 0x1100 * 2;
const WORD: u8 = 1;
const MARK: u8 = 2;
const JOIN: u8 = 3;
const NORMALIZE: u8 = 4;
const FOLD: u8 = 8;

#[inline]
fn u16_at(offset: usize) -> usize {
    u16::from_le_bytes([DATA[offset], DATA[offset + 1]]) as usize
}

#[inline]
fn u32_at(offset: usize) -> u32 {
    u32::from_le_bytes(DATA[offset..offset + 4].try_into().unwrap())
}

#[inline]
fn record(c: char) -> usize {
    let cp = c as usize;
    let page = u16_at(16 + (cp >> 8) * 2);
    u32_at(4) as usize + u16_at(PAGES + (page * 256 + (cp & 255)) * 2) * 6
}

#[inline]
fn properties(c: char) -> u8 {
    match c {
        'A'..='Z' => WORD | FOLD,
        'a'..='z' | '0'..='9' => WORD,
        '.' | '-' | '_' => JOIN,
        _ if c.is_ascii() => 0,
        _ => DATA[record(c)],
    }
}

#[inline]
fn append_folded(result: &mut String, c: char) -> u8 {
    if c.is_ascii() {
        result.push(c.to_ascii_lowercase());
        return if c.is_ascii_uppercase() { FOLD } else { 0 };
    }
    let slot = record(c);
    let index = u16_at(slot + 2);
    if index == 0 {
        result.push(c);
    } else {
        let offset = u32_at(8) as usize + index * 4;
        for i in 1..=u32_at(offset) as usize {
            result.push(char::from_u32(u32_at(offset + i * 4)).unwrap());
        }
    }
    // The generator also marks expanding and non-NFC-safe substitutions.
    DATA[slot]
}

fn term(word: &str, flags: u8) -> String {
    if flags & (FOLD | NORMALIZE) == 0 {
        return word.to_owned();
    }
    if word.is_ascii() {
        return word.to_ascii_lowercase();
    }
    let mut result = String::with_capacity(word.len());
    if flags & NORMALIZE != 0 {
        let mut normalized_flags = 0;
        for c in word.nfc() {
            normalized_flags |= append_folded(&mut result, c);
        }
        // An unchanged NFC string stays NFC. Simple substitutions also
        // preserve NFC when no combining or expansion context is present.
        if normalized_flags & FOLD != 0 && normalized_flags & NORMALIZE != 0 {
            return result.nfc().collect();
        }
    } else {
        for c in word.chars() {
            append_folded(&mut result, c);
        }
    }
    result
}

/// Split raw text with Unicode1. Letters and decimal digits start terms.
/// Combining marks attach to a base. A single internal dot, underscore or
/// supported hyphen joins adjacent groups. Repetitions are preserved.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let (mut start, mut end, mut flags) = (0, 0, 0);
    for (pos, c) in text.char_indices() {
        let attr = properties(c);
        let attached = start < end && end == pos;
        match attr & 3 {
            WORD => {
                if start == end {
                    start = pos;
                }
                end = pos + c.len_utf8();
                flags |= attr;
            }
            MARK if attached => {
                end += c.len_utf8();
                flags |= attr;
            }
            // Leave end at the last accepted character until a base follows.
            JOIN if attached => flags |= attr,
            _ if start < end => {
                result.push(term(&text[start..end], flags));
                start = end;
                flags = 0;
            }
            _ => {}
        }
    }
    if start < end {
        result.push(term(&text[start..end], flags));
    }
    result
}
