//! Validation and intersection of DBreeze user table names and reservation masks.
use crate::{Result, exceptions::DBreezeErrorCode as Code, utils::FieldError};

/// The characters reserved by DBreeze for masks and system tables.
pub fn user_table_name_is_ok(name: &str) -> Result<()> {
    Code::EmptyTableName.require(!name.is_empty())?;
    Code::ReservedTableName.require(!name.contains(['*', '#', '$', '@', '\\', '^', '~', '´']))
}

/// SynchronizeTables ignores everything after the first '*' or '$'.
/// A '#' must be followed by a slash and another character.
pub fn user_table_pattern_is_ok(pattern: &str) -> Result<&str> {
    Code::EmptyTablePattern.require(!pattern.is_empty())?;
    for (i, c) in pattern.char_indices() {
        match c {
            '*' | '$' => return Ok(&pattern[..=i]),
            '#' => Code::InvalidTablePattern
                .require(pattern[i + 1..].starts_with('/') && i + 2 < pattern.len())?,
            _ => {}
        }
    }
    Ok(pattern)
}

/// Compare two normalized patterns. A wildcard must match at least one
/// character. The wildcard tokens and the path separator are all ASCII,
/// so non-ASCII names can be compared byte by byte.
pub fn patterns_intersect(left: &str, right: &str) -> bool {
    // Reservation masks have already been validated. A malformed raw
    // pair without a slash has no match in this infallible interface.
    intersect(left.as_bytes(), right.as_bytes()).unwrap_or(false)
}

pub(crate) fn intersect<T: Copy + Eq + From<u8>>(mut a: &[T], mut b: &[T]) -> Result<bool> {
    let slash = T::from(b'/');
    let star = T::from(b'*');
    let dollar = T::from(b'$');
    let hash = T::from(b'#');
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        if x == star || y == star {
            return Ok(true);
        }
        if x == hash {
            if y == slash || y == dollar {
                return Ok(false);
            }
            if y == hash {
                // Both arguments to the public method can be unnormalized.
                // The DLL advances both cursors to their first slash here.
                let i = a
                    .iter()
                    .position(|&v| v == slash)
                    .ok_or(FieldError::IndexOutOfRange)?;
                let j = b
                    .iter()
                    .position(|&v| v == slash)
                    .ok_or(FieldError::IndexOutOfRange)?;
                a = &a[i + 1..];
                b = &b[j + 1..];
                continue;
            }
            let Some(j) = b.iter().position(|&v| v == slash) else {
                return Ok(false);
            };
            a = &a[1..];
            b = &b[j..];
        } else if x == dollar {
            return Ok(!b.contains(&slash));
        } else if x == slash {
            if y != slash {
                return Ok(false);
            }
            a = &a[1..];
            b = &b[1..];
        } else if y == hash {
            let Some(i) = a.iter().position(|&v| v == slash) else {
                return Ok(false);
            };
            a = &a[i..];
            b = &b[1..];
        } else if y == dollar {
            return Ok(!a.contains(&slash));
        } else if x == y {
            a = &a[1..];
            b = &b[1..];
        } else {
            return Ok(false);
        }
    }
    Ok(a.is_empty() && b.is_empty())
}

pub fn table_names_contains<S: AsRef<str>>(patterns: &[S], name: &str) -> bool {
    patterns
        .iter()
        .any(|p| patterns_intersect(p.as_ref(), name))
}

pub fn table_names_intersect<A: AsRef<str>, B: AsRef<str>>(a: &[A], b: &[B]) -> bool {
    if a.len() <= b.len() {
        a.iter()
            .any(|x| b.iter().any(|y| patterns_intersect(x.as_ref(), y.as_ref())))
    } else {
        b.iter()
            .any(|x| a.iter().any(|y| patterns_intersect(x.as_ref(), y.as_ref())))
    }
}

/// A CLR table name contains an unpaired UTF-16 surrogate. Substituting
/// U+FFFD here could address a different, valid registration.
#[derive(Debug)]
pub struct TableNameEncodingError;

impl std::fmt::Display for TableNameEncodingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EncoderFallbackException")
    }
}
impl std::error::Error for TableNameEncodingError {}
impl From<TableNameEncodingError> for std::io::Error {
    fn from(error: TableNameEncodingError) -> Self {
        Self::new(std::io::ErrorKind::InvalidInput, error)
    }
}

/// DbUserTables.UserTableNameIsOk validates encoding before reserved characters.
pub fn user_table_name_is_ok_net8(name: Option<&[u16]>) -> Result<()> {
    let name = name.ok_or(FieldError::NullReference)?;
    Code::EmptyTableName.require(!name.is_empty())?;
    let mut reserved = false;
    for ch in char::decode_utf16(name.iter().copied()) {
        reserved |= matches!(
            ch.map_err(|_| TableNameEncodingError)?,
            '*' | '#' | '$' | '@' | '\\' | '^' | '~' | '´'
        );
    }
    Code::ReservedTableName.require(!reserved)
}

/// Return a subslice of the original UTF-16 input through the first
/// terminal wildcard, preserving every code unit.
pub fn user_table_pattern_is_ok_net8(pattern: Option<&[u16]>) -> Result<&[u16]> {
    let pattern = pattern.ok_or(FieldError::NullReference)?;
    Code::EmptyTablePattern.require(!pattern.is_empty())?;
    for (i, &unit) in pattern.iter().enumerate() {
        if unit == u16::from(b'*') || unit == u16::from(b'$') {
            return Ok(&pattern[..=i]);
        }
        if unit == u16::from(b'#') {
            Code::InvalidTablePattern
                .require(pattern.len() - i >= 3 && pattern[i + 1] == u16::from(b'/'))?;
        }
    }
    Ok(pattern)
}

/// Compare raw CLR patterns without first validating or trimming them.
pub fn patterns_intersect_net8(left: Option<&[u16]>, right: Option<&[u16]>) -> Result<bool> {
    intersect(
        left.ok_or(FieldError::NullReference)?,
        right.ok_or(FieldError::NullReference)?,
    )
}

/// A null list is invalid. The method inspects nullable entries only up
/// to the first match, just like TableNamesContains.
pub fn table_names_contains_net8(
    patterns: Option<&[Option<&[u16]>]>,
    name: Option<&[u16]>,
) -> Result<bool> {
    for &pattern in patterns.ok_or(FieldError::ArgumentNull)? {
        if patterns_intersect_net8(pattern, name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The shorter list is the outer loop. This can affect both the returned
/// result and the first exception for invalid or null patterns.
pub fn table_names_intersect_net8(
    left: Option<&[Option<&[u16]>]>,
    right: Option<&[Option<&[u16]>]>,
) -> Result<bool> {
    let left = left.ok_or(FieldError::ArgumentNull)?;
    let right = right.ok_or(FieldError::ArgumentNull)?;
    let (outer, inner) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    for &a in outer {
        for &b in inner {
            if patterns_intersect_net8(a, b)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
