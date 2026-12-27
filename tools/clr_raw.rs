//! Observe the CLR-equivalent value without re-encoding a possibly lossy database key.
use dbreeze::data_types::{
    DateTime, DbObject, DbText, DbTextEncoding, DecimalBits, Guid, Utf16String, Utf16Unit,
};

pub trait Raw {
    fn raw(self) -> Option<Vec<u8>>;
}
impl<T: Raw> Raw for Option<T> {
    fn raw(self) -> Option<Vec<u8>> {
        self.and_then(Raw::raw)
    }
}
macro_rules! numbers{
    ($($t:ty),+) => {$(
        impl Raw for $t{
            fn raw(self)->Option<Vec<u8>>{Some(self.to_le_bytes().to_vec())}
        }
    )+};
}
numbers!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64);
impl Raw for bool {
    fn raw(self) -> Option<Vec<u8>> {
        u8::from(self).raw()
    }
}
impl Raw for DateTime {
    fn raw(self) -> Option<Vec<u8>> {
        self.0.raw()
    }
}
impl Raw for DecimalBits {
    fn raw(self) -> Option<Vec<u8>> {
        Some(self.0.into_iter().flat_map(u32::to_le_bytes).collect())
    }
}
impl Raw for Guid {
    fn raw(self) -> Option<Vec<u8>> {
        Some(self.0.to_vec())
    }
}
impl Raw for Utf16Unit {
    fn raw(self) -> Option<Vec<u8>> {
        self.0.raw()
    }
}
impl Raw for Utf16String {
    fn raw(self) -> Option<Vec<u8>> {
        Some(self.0.into_iter().flat_map(u16::to_le_bytes).collect())
    }
}
impl Raw for Vec<u8> {
    fn raw(self) -> Option<Vec<u8>> {
        Some(self)
    }
}
impl<E: DbTextEncoding> Raw for DbText<E> {
    fn raw(self) -> Option<Vec<u8>> {
        Some(
            self.get()?
                .iter()
                .copied()
                .flat_map(u16::to_le_bytes)
                .collect(),
        )
    }
}
impl Raw for DbObject {
    fn raw(self) -> Option<Vec<u8>> {
        unreachable!()
    }
}
