//! Null arrays and UTF-16 inputs of the public .NET text transform.
use super::{AesKeyInfo, WabiStreamCrypto};
use crate::{
    Result,
    utils::{BytesProcessing, FieldError},
};

/// CLR key metadata. A new instance has two null strings. The fields
/// retain arbitrary code units until the key is used to create a cipher.
#[derive(Clone, Default)]
pub struct Net8AesKeyInfo {
    pub key: Option<Vec<u16>>,
    pub iv: Option<Vec<u16>>,
}
impl From<AesKeyInfo> for Net8AesKeyInfo {
    fn from(value: AesKeyInfo) -> Self {
        Self {
            key: Some(value.key.encode_utf16().collect()),
            iv: Some(value.iv.encode_utf16().collect()),
        }
    }
}
impl Net8AesKeyInfo {
    pub fn cipher(&self) -> Result<WabiStreamCrypto> {
        WabiStreamCrypto::from_hex_net8(self.key.as_deref(), self.iv.as_deref())
    }
}
impl WabiStreamCrypto {
    /// Copy the key and counter after validating both references and lengths.
    pub fn new_net8(key: Option<&[u8]>, iv: Option<&[u8]>) -> Result<Self> {
        let key = key.ok_or(FieldError::ArgumentNull)?;
        let iv = iv.ok_or(FieldError::ArgumentNull)?;
        if !matches!(key.len(), 16 | 24 | 32) || iv.len() != 16 {
            return Err(FieldError::Argument.into());
        }
        Self::new(key, crate::array(iv)?)
    }
    pub fn from_hex_net8(key: Option<&[u16]>, iv: Option<&[u16]>) -> Result<Self> {
        if key.is_none() || iv.is_none() {
            return Err(FieldError::ArgumentNull.into());
        }
        let key = BytesProcessing::from_hex_utf16(key)?;
        let iv = BytesProcessing::from_hex_utf16(iv)?;
        Self::new_net8(key.as_deref(), iv.as_deref())
    }
    pub fn generate_key_net8() -> Result<Net8AesKeyInfo> {
        Self::generate_key().map(Into::into)
    }
    /// The helper passes null, empty and whitespace-only strings through
    /// unchanged in both directions. The direct methods do not.
    pub fn helper_text_encryptor_hex_net8(
        &self,
        input: Option<&[u16]>,
        encrypt: bool,
    ) -> Result<Option<String>> {
        let Some(units) = input else { return Ok(None) };
        let value = String::from_utf16_lossy(units);
        self.helper_text_encryptor_hex(&value, encrypt).map(Some)
    }
}
