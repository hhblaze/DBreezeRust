use super::super::scalar;
use super::{FieldError, Net8JsonDecode, Net8JsonDecoder, Result, Utf16String};
use crate::{data_types::Guid, utils::biser::Utf16Unit};

impl Net8JsonDecode for Utf16String {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        Ok(Self(d.units()?))
    }
}
impl Net8JsonDecode for Utf16Unit {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        let units = d.units()?;
        Ok(Self(*units.first().ok_or(FieldError::IndexOutOfRange)?))
    }
}
impl Net8JsonDecode for String {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        Ok(Self::from_utf16_lossy(&d.units()?))
    }
}
impl Net8JsonDecode for Vec<u8> {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        scalar::base64(&d.get::<String>()?, false).map_err(|_| FieldError::Format.into())
    }
}
fn guid_x(text: &str) -> Result<Guid> {
    // System.Guid X accepts 32-bit hex components in the first three
    // positions, then narrows components 2 and 3 to the low 16 bits.
    let normalized: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let body = normalized
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix("}}"))
        .ok_or(FieldError::Format)?;
    let (main, tail) = body.split_once(",{").ok_or(FieldError::Format)?;
    fn hex(s: &str) -> Result<u32> {
        let value = s
            .strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .ok_or(FieldError::Format)?;
        if value.is_empty() || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(FieldError::Format.into());
        }
        u32::from_str_radix(value, 16).map_err(|_| FieldError::Overflow.into())
    }
    let mut parts = main.split(',');
    let mut word = || hex(parts.next().ok_or(FieldError::Format)?);
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(&word()?.to_le_bytes());
    bytes[4..6].copy_from_slice(&(word()? as u16).to_le_bytes());
    bytes[6..8].copy_from_slice(&(word()? as u16).to_le_bytes());
    if parts.next().is_some() {
        return Err(FieldError::Format.into());
    }
    let mut parts = tail.split(',');
    for byte in &mut bytes[8..] {
        let value = hex(parts.next().ok_or(FieldError::Format)?)?;
        *byte = u8::try_from(value).map_err(|_| FieldError::Format)?;
    }
    if parts.next().is_some() {
        return Err(FieldError::Format.into());
    }
    Ok(Guid(bytes))
}
impl Net8JsonDecode for Guid {
    fn read_json_net8(d: &mut Net8JsonDecoder<'_>) -> Result<Self> {
        let s = d.get::<String>()?;
        let text = s.trim();
        let body = if let Some(inner) = text.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            if inner.len() != 36 {
                return Err(FieldError::Format.into());
            }
            inner
        } else {
            text
        };
        if body.starts_with('{') && body.contains(',') {
            return guid_x(body);
        }
        if body.starts_with('{') && body.len() != 38 {
            return Err(FieldError::Format.into());
        }
        scalar::parse_guid(body).map_err(|_| FieldError::Format.into())
    }
}
