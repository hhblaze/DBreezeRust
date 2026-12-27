//! DBreeze.Net8 1.144 scalar reads. An omitted trailing field at the
//! root defaults. Once a field starts, truncation is a format error.
use super::{Decoder, MAX_TICKS, Utf16Unit, decode_zig_zag};
use crate::{
    Result,
    data_types::{DateTime, Decimal, DecimalBits, Guid},
    utils::FieldError,
};
use std::borrow::Cow;

/// Decoder methods for reading an individual field with the CLR rules.
pub trait BiserDecodeNet8: Sized {
    fn read_net8(input: &mut Decoder<'_>) -> Result<Self>;
}

/// A null array reads like an empty root. The optional length still
/// distinguishes a null input from an empty slice.
pub struct Net8Decoder<'a> {
    pub(super) inner: Decoder<'a>,
    null_input: bool,
}
impl<'a> Net8Decoder<'a> {
    pub fn new(input: Option<&'a [u8]>) -> Self {
        Self {
            inner: Decoder::new(input.unwrap_or_default()),
            null_input: input.is_none(),
        }
    }
    pub fn get<T: BiserDecodeNet8>(&mut self) -> Result<T> {
        self.inner.get_net8()
    }
    pub fn check_null(&mut self) -> Result<bool> {
        Ok(self.inner.digit()? != Some(0))
    }
    pub fn remaining(&self) -> Option<usize> {
        (!self.null_input).then(|| self.inner.remaining())
    }
}

impl<'a> Decoder<'a> {
    /// Read one field with reference semantics. Errors can consume bytes.
    pub fn get_net8<T: BiserDecodeNet8>(&mut self) -> Result<T> {
        T::read_net8(self)
    }

    /// Infallible legacy predicate. Use Net8Decoder::check_null to
    /// distinguish a malformed marker from null.
    pub fn check_null_net8(&mut self) -> bool {
        !matches!(self.digit(), Ok(Some(0)))
    }

    pub(super) fn take_prefix(&mut self, n: usize) {
        let end = self.prefix_len as usize;
        self.prefix.copy_within(n..end, 0);
        self.prefix_len -= n as u8;
    }

    #[inline]
    pub(super) fn octet(&mut self) -> Result<Option<u8>> {
        if self.prefix_len != 0 {
            let b = self.prefix[0];
            self.take_prefix(1);
            return Ok(Some(b));
        }
        if let Some((&b, rest)) = self.bytes.split_first() {
            self.bytes = rest;
            return Ok(Some(b));
        }
        if self.bounded {
            return Err(FieldError::Format.into());
        }
        Ok(None)
    }

    pub(super) fn digit(&mut self) -> Result<Option<u64>> {
        let Some(first) = self.octet()? else {
            return Ok(None);
        };
        if first < 128 {
            return Ok(Some(u64::from(first)));
        }
        let mut result = u64::from(first & 127);
        for shift in (7..=63).step_by(7) {
            let b = self.octet()?.ok_or(FieldError::Format)?;
            if shift == 63 && b > 1 {
                return Err(FieldError::Format.into());
            }
            result |= u64::from(b & 127) << shift;
            if b < 128 {
                return Ok(Some(result));
            }
        }
        Err(FieldError::Format.into())
    }

    fn number(&mut self) -> Result<u64> {
        Ok(self.digit()?.unwrap_or_default())
    }

    pub(super) fn block(&mut self, n: usize) -> Result<Cow<'a, [u8]>> {
        if n > self.remaining() {
            return Err(FieldError::Format.into());
        }
        let displaced = n.min(self.prefix_len as usize);
        let (body, rest) = self.bytes.split_at(n - displaced);
        self.bytes = rest;
        if displaced == 0 {
            return Ok(Cow::Borrowed(body));
        }
        let mut data = Vec::with_capacity(n);
        data.extend_from_slice(&self.prefix[..displaced]);
        self.take_prefix(displaced);
        data.extend_from_slice(body);
        Ok(Cow::Owned(data))
    }

    fn array_net8(&mut self) -> Result<Option<Cow<'a, [u8]>>> {
        match self.digit()? {
            None | Some(1) => Ok(None),
            Some(2) => Ok(Some(Cow::Borrowed(&[]))),
            Some(0) => {
                let n = self.digit()?.ok_or(FieldError::Format)?;
                if n > i32::MAX as u64 {
                    return Err(FieldError::Format.into());
                }
                self.block(n as usize).map(Some)
            }
            _ => Err(FieldError::Format.into()),
        }
    }
}
macro_rules! scalar {
    ($t:ty,$input:ident,$expr:expr) => {
        impl BiserDecodeNet8 for $t {
            fn read_net8($input: &mut Decoder<'_>) -> Result<Self> {
                $expr
            }
        }
        impl BiserDecodeNet8 for Option<$t> {
            fn read_net8(input: &mut Decoder<'_>) -> Result<Self> {
                match input.digit()? {
                    None | Some(1) => Ok(None),
                    Some(0) if input.remaining() != 0 => input.get_net8().map(Some),
                    _ => Err(FieldError::Format.into()),
                }
            }
        }
    };
}
scalar!(i8, d, Ok(d.octet()?.unwrap_or_default() as i8));
scalar!(u8, d, Ok(d.octet()?.unwrap_or_default()));
scalar!(bool, d, Ok(d.octet()?.unwrap_or_default() == 1));
scalar!(i16, d, Ok(decode_zig_zag(d.number()?) as i16));
scalar!(u16, d, {
    let before = d.remaining();
    let value = d.number()?;
    if before - d.remaining() > 3 || value > u16::MAX as u64 {
        return Err(FieldError::Format.into());
    }
    Ok(value as u16)
});
scalar!(i32, d, Ok(decode_zig_zag(d.number()?) as i32));
scalar!(u32, d, Ok(d.number()? as u32));
scalar!(i64, d, Ok(decode_zig_zag(d.number()?)));
scalar!(u64, d, d.number());
scalar!(f32, d, Ok(f32::from_bits(d.number()? as u32)));
scalar!(f64, d, Ok(f64::from_bits(d.number()?)));
scalar!(DateTime, d, {
    let ticks = decode_zig_zag(d.number()?) as u64;
    if ticks > MAX_TICKS {
        return Err(FieldError::ArgumentOutOfRange.into());
    }
    Ok(DateTime(ticks))
});
scalar!(DecimalBits, d, {
    let Some(lo) = d.digit()? else {
        return Ok(DecimalBits([0; 4]));
    };
    let mut bits = [0_u32; 4];
    bits[0] = decode_zig_zag(lo) as u32;
    for word in &mut bits[1..] {
        *word = decode_zig_zag(d.digit()?.ok_or(FieldError::Format)?) as u32;
    }
    let raw = DecimalBits(bits);
    Decimal::try_from(raw).map_err(|_| FieldError::Argument)?;
    Ok(raw)
});
scalar!(Decimal, d, Decimal::try_from(d.get_net8::<DecimalBits>()?));
scalar!(Utf16Unit, d, {
    let bytes = d.array_net8()?.ok_or(FieldError::NullReference)?;
    let first = String::from_utf8_lossy(&bytes)
        .encode_utf16()
        .next()
        .ok_or(FieldError::IndexOutOfRange)?;
    Ok(Utf16Unit(first))
});
impl BiserDecodeNet8 for Option<Vec<u8>> {
    fn read_net8(d: &mut Decoder<'_>) -> Result<Self> {
        Ok(d.array_net8()?.map(Cow::into_owned))
    }
}
impl BiserDecodeNet8 for Option<String> {
    fn read_net8(d: &mut Decoder<'_>) -> Result<Self> {
        Ok(d.array_net8()?
            .map(|s| String::from_utf8_lossy(&s).into_owned()))
    }
}
impl BiserDecodeNet8 for Option<Guid> {
    fn read_net8(d: &mut Decoder<'_>) -> Result<Self> {
        d.array_net8()?
            .map(|b| {
                b.as_ref()
                    .try_into()
                    .map(Guid)
                    .map_err(|_| FieldError::Argument.into())
            })
            .transpose()
    }
}
impl BiserDecodeNet8 for Guid {
    fn read_net8(d: &mut Decoder<'_>) -> Result<Self> {
        d.get_net8::<Option<Guid>>()?
            .ok_or_else(|| FieldError::ArgumentNull.into())
    }
}
impl BiserDecodeNet8 for Option<super::Utf16String> {
    fn read_net8(d: &mut Decoder<'_>) -> Result<Self> {
        Ok(d.get_net8::<Option<String>>()?
            .map(|s| super::Utf16String(s.encode_utf16().collect())))
    }
}
