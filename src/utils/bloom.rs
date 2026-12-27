use crate::{Result, data_types::Utf16String, utils::FieldError};
use std::any::{Any, TypeId};

/// The non-generic CLR BloomFilter has a public constructor and no
/// instance state. Each `Filter<T>` stores its own bits independently.
#[derive(Default)]
pub struct Net8BloomFilter;
impl Net8BloomFilter {
    pub fn new() -> Self {
        Self
    }
    /// Construct the nested `Filter<T>` using its default error rate.
    pub fn filter<T: BloomKey>(&self, capacity: i32) -> Result<BloomFilter<T>> {
        BloomFilter::new(capacity)
    }
}

/// A custom BloomKey did not supply a secondary hash.
#[derive(Debug)]
pub struct MissingSecondaryHash;
impl std::fmt::Display for MissingSecondaryHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DBreeze bloom filter requires a secondary hash")
    }
}
impl std::error::Error for MissingSecondaryHash {}
use std::hash::{BuildHasher, RandomState};

/// Hash callback for the DBreeze double-hashing scheme.
pub type BloomHash<T> = Box<dyn Fn(&T) -> i32 + Send + Sync>;

/// The DBreeze hash delegate. The asynchronous delegate entry points on
/// .NET 8 report PlatformNotSupportedException before invoking a callback.
pub struct HashFunction<T>(BloomHash<T>);
impl<T> HashFunction<T> {
    pub fn new(f: impl Fn(&T) -> i32 + Send + Sync + 'static) -> Self {
        Self(Box::new(f))
    }
    pub fn invoke(&self, input: &T) -> i32 {
        (self.0)(input)
    }
    pub fn into_hash(self) -> BloomHash<T> {
        self.0
    }
    pub fn begin_invoke(
        &self,
        _input: &T,
        _callback: Option<fn(&dyn std::any::Any)>,
        _state: Option<&dyn std::any::Any>,
    ) -> Result<Box<dyn std::any::Any>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "asynchronous delegate invocation is unsupported on .NET 8",
        ))
    }
    pub fn end_invoke(&self, _result: Option<&dyn std::any::Any>) -> Result<i32> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "asynchronous delegate invocation is unsupported on .NET 8",
        ))
    }
}

/// Default hashes supplied by the library. Custom keys can instead pass
/// both callbacks directly to BloomFilter::with_hashes.
pub trait BloomKey: Sized + 'static {
    fn primary() -> BloomHash<Self>;
    fn secondary() -> Option<BloomHash<Self>>;
}
impl BloomKey for i32 {
    fn primary() -> BloomHash<Self> {
        Box::new(|v| *v)
    }
    fn secondary() -> Option<BloomHash<Self>> {
        Some(Box::new(|v| bloom_int_hash(*v)))
    }
}
fn bloom_int_hash(value: i32) -> i32 {
    let mut x = value as u32;
    x = (!x).wrapping_add(x << 15);
    x = (x ^ (x >> 12)).wrapping_mul(5);
    x = (x ^ (x >> 4)).wrapping_mul(2057);
    (x ^ (x >> 16)) as i32
}

fn default_rate(capacity: i32) -> f32 {
    if capacity == 1 {
        0.5
    } else {
        (1.0 / f64::from(capacity)) as f32
    }
}
impl BloomKey for String {
    fn primary() -> BloomHash<Self> {
        // String.GetHashCode is process-specific. Use an explicit primary
        // callback to reproduce one particular .NET process.
        static STATE: std::sync::LazyLock<RandomState> = std::sync::LazyLock::new(RandomState::new);
        Box::new(|s| STATE.hash_one(s) as i32)
    }
    fn secondary() -> Option<BloomHash<Self>> {
        Some(Box::new(|s| bloom_string_hash(s)))
    }
}

/// Jenkins one-at-a-time over UTF-16 code units with signed shifts.
pub fn bloom_string_hash(s: &str) -> i32 {
    hash_units(s.encode_utf16())
}

/// The secondary string hash also accepts unpaired UTF-16 code units.
pub fn bloom_string_hash_utf16(units: &[u16]) -> i32 {
    hash_units(units.iter().copied())
}
fn hash_units(units: impl Iterator<Item = u16>) -> i32 {
    let mut h = 0i32;
    for c in units {
        h = h.wrapping_add(i32::from(c)).wrapping_mul(1025);
        h ^= h >> 6;
    }
    h = h.wrapping_mul(9);
    (h ^ (h >> 11)).wrapping_mul(32769)
}

/// A CLR primary (GetHashCode) or secondary delegate can throw before
/// the first bucket lookup.
pub type TryBloomHash<T> = Box<dyn Fn(&T) -> Result<i32> + Send + Sync>;

enum Hashes<T> {
    Native(BloomHash<T>, Option<BloomHash<T>>),
    Checked(TryBloomHash<T>, Option<TryBloomHash<T>>),
}
impl<T> Hashes<T> {
    fn evaluate(&self, key: &T) -> Result<(i32, i32)> {
        Ok(match self {
            Self::Native(primary, secondary) => {
                let first = primary(key);
                let step = secondary.as_ref().ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, MissingSecondaryHash)
                })?(key);
                (first, step)
            }
            Self::Checked(primary, secondary) => (
                primary(key)?,
                secondary.as_ref().expect("validated hash")(key)?,
            ),
        })
    }
}

/// In-memory Bloom filter. Use the same primary and secondary hashes to
/// compare all bits with a .NET filter, including its false positives.
pub struct BloomFilter<T> {
    words: Vec<u64>,
    bits: i32,
    rounds: i32,
    hashes: Hashes<T>,
    ones: usize,
}
impl<T: BloomKey> BloomFilter<T> {
    pub fn new(capacity: i32) -> Result<Self> {
        Self::with_error_rate(capacity, default_rate(capacity))
    }
    /// CLR overload with an integer rate. No integer is strictly between
    /// zero and one. Use with_error_rate for a fractional rate.
    pub fn with_integer_rate(capacity: i32, rate: i32) -> Result<Self> {
        Self::with_error_rate(capacity, rate as f32)
    }
    pub fn with_error_rate(capacity: i32, rate: f32) -> Result<Self> {
        Self::build(capacity, rate, T::primary(), T::secondary(), None)
    }
    pub fn with_secondary(
        capacity: i32,
        hash: impl Fn(&T) -> i32 + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::with_hashes(
            capacity,
            default_rate(capacity),
            T::primary(),
            Box::new(hash),
        )
    }
}
impl<T: 'static> BloomFilter<T> {
    /// Reproduce the CLR capacity-only and optional hash overloads.
    /// Pass the actual primary hash for a key in the reference process.
    pub fn new_net8(
        capacity: i32,
        primary: TryBloomHash<T>,
        secondary: Option<TryBloomHash<T>>,
    ) -> Result<Self> {
        Self::with_rate_net8(capacity, default_rate(capacity), primary, secondary)
    }
    pub fn with_rate_net8(
        capacity: i32,
        rate: f32,
        primary: TryBloomHash<T>,
        secondary: Option<TryBloomHash<T>>,
    ) -> Result<Self> {
        Self::checked(capacity, rate, primary, secondary, None)
    }
    pub fn with_parameters_net8(
        capacity: i32,
        rate: f32,
        primary: TryBloomHash<T>,
        secondary: Option<TryBloomHash<T>>,
        bits: i32,
        rounds: i32,
    ) -> Result<Self> {
        Self::checked(capacity, rate, primary, secondary, Some((bits, rounds)))
    }
    fn checked(
        capacity: i32,
        rate: f32,
        primary: TryBloomHash<T>,
        secondary: Option<TryBloomHash<T>>,
        shape: Option<(i32, i32)>,
    ) -> Result<Self> {
        // Match the exact CLR type tests. A user type with a string
        // representation still needs its own secondary delegate.
        let step = secondary.or_else(|| -> Option<TryBloomHash<T>> {
            let ty = TypeId::of::<T>();
            if ty == TypeId::of::<i32>() {
                Some(Box::new(|v| {
                    Ok(bloom_int_hash(
                        *(v as &dyn Any).downcast_ref::<i32>().expect("Int32"),
                    ))
                }))
            } else if ty == TypeId::of::<String>() {
                Some(Box::new(|v| {
                    Ok(bloom_string_hash(
                        (v as &dyn Any).downcast_ref::<String>().expect("String"),
                    ))
                }))
            } else if ty == TypeId::of::<Utf16String>() {
                Some(Box::new(|v| {
                    Ok(bloom_string_hash_utf16(
                        &(v as &dyn Any)
                            .downcast_ref::<Utf16String>()
                            .expect("Utf16String")
                            .0,
                    ))
                }))
            } else {
                None
            }
        });
        Self::allocate(capacity, rate, Hashes::Checked(primary, step), shape)
    }
}
impl<T> BloomFilter<T> {
    pub fn with_hashes(
        capacity: i32,
        rate: f32,
        primary: BloomHash<T>,
        secondary: BloomHash<T>,
    ) -> Result<Self> {
        Self::build(capacity, rate, primary, Some(secondary), None)
    }
    /// Explicit bit and round counts must both be positive.
    pub fn with_parameters(
        capacity: i32,
        rate: f32,
        primary: BloomHash<T>,
        secondary: BloomHash<T>,
        bits: i32,
        rounds: i32,
    ) -> Result<Self> {
        Self::build(
            capacity,
            rate,
            primary,
            Some(secondary),
            Some((bits, rounds)),
        )
    }
    fn build(
        capacity: i32,
        rate: f32,
        primary: BloomHash<T>,
        secondary: Option<BloomHash<T>>,
        shape: Option<(i32, i32)>,
    ) -> Result<Self> {
        Self::allocate(capacity, rate, Hashes::Native(primary, secondary), shape)
    }
    fn allocate(
        capacity: i32,
        rate: f32,
        hashes: Hashes<T>,
        shape: Option<(i32, i32)>,
    ) -> Result<Self> {
        if capacity < 1 || !(rate > 0.0 && rate < 1.0) {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        let (bits, rounds) = if let Some(shape) = shape {
            shape
        } else {
            let ln2 = std::f64::consts::LN_2;
            let base = 1.0 / 2f64.powf(ln2);
            let m = (f64::from(capacity) * f64::from(rate).log(base)).ceil();
            if !m.is_finite() || m > f64::from(i32::MAX) {
                return Err(FieldError::ArgumentOutOfRange.into());
            }
            (
                m as i32,
                ((ln2 * m / f64::from(capacity)).round_ties_even() as i32).max(1),
            )
        };
        if bits < 1 || rounds < 1 {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        if matches!(hashes, Hashes::Checked(_, None)) {
            return Err(FieldError::ArgumentNull.into());
        }
        Ok(Self {
            words: vec![0; (bits as usize).div_ceil(64)],
            bits,
            rounds,
            hashes,
            ones: 0,
        })
    }
    fn indices(&self, key: &T) -> Result<impl Iterator<Item = usize> + use<T>> {
        let (first, step) = self.hashes.evaluate(key)?;
        let bits = self.bits;
        Ok((0..self.rounds).map(move |i| {
            (first.wrapping_add(step.wrapping_mul(i)) % bits).unsigned_abs() as usize
        }))
    }
    pub fn add(&mut self, key: &T) -> Result<()> {
        for bit in self.indices(key)? {
            let word = &mut self.words[bit / 64];
            let flag = 1u64 << (bit % 64);
            self.ones += usize::from(*word & flag == 0);
            *word |= flag;
        }
        Ok(())
    }
    pub fn contains(&self, key: &T) -> Result<bool> {
        Ok(self
            .indices(key)?
            .all(|bit| self.words[bit / 64] & (1u64 << (bit % 64)) != 0))
    }
    pub fn add_net8(&mut self, key: Option<&T>) -> Result<()> {
        self.add(key.ok_or(FieldError::NullReference)?)
    }
    pub fn contains_net8(&self, key: Option<&T>) -> Result<bool> {
        self.contains(key.ok_or(FieldError::NullReference)?)
    }
    pub fn truthiness(&self) -> f64 {
        self.ones as f64 / f64::from(self.bits)
    }
}
