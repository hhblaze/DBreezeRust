use dbreeze::{
    Result,
    utils::{BloomFilter, FastRandom, MurmurHash},
};
use std::io::{Error, ErrorKind, Read};

struct Fragments<'a> {
    data: &'a [u8],
    width: usize,
    interrupt: bool,
    fail_at_end: bool,
}
impl Read for Fragments<'_> {
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        self.interrupt = !self.interrupt;
        if self.interrupt {
            return Err(ErrorKind::Interrupted.into());
        }
        let n = self.width.min(out.len()).min(self.data.len());
        if n == 0 && self.fail_at_end {
            return Err(Error::other("read failed"));
        }
        self.data.read(&mut out[..n])
    }
}
#[test]
fn murmur_handles_fragments_interrupts_and_short_tails() -> Result<()> {
    let data: Vec<_> = (0..257).map(|i| (i * 127 + 13 + (i >> 6)) as u8).collect();
    assert_eq!(MurmurHash::murmur_hash3(&data[..3], 0), 0x1d84d3be);
    assert_eq!(MurmurHash::mixed_64(&data[..7]), 0xa0a724cbe3f0d36d);
    assert_eq!(
        MurmurHash::mixed_128(&data[..5]),
        0x957788c12218a8b0a045e6ab93ecc585u128.to_be_bytes()
    );
    for width in 1..13 {
        for n in [0, 1, 2, 3, 4, 5, 129, 254, 255, 256, 257] {
            let stream = Fragments {
                data: &data[..n],
                width,
                interrupt: false,
                fail_at_end: false,
            };
            assert_eq!(
                MurmurHash::mixed_128_stream(stream)?,
                MurmurHash::mixed_128(&data[..n])
            );
        }
    }
    let stream = Fragments {
        data: &data,
        width: 3,
        interrupt: false,
        fail_at_end: true,
    };
    assert_eq!(
        MurmurHash::mixed_128_stream(stream).unwrap_err().kind(),
        ErrorKind::Other
    );
    Ok(())
}

#[test]
fn fast_random_restarts_buffered_bits_and_covers_wide_intervals() -> Result<()> {
    for used in 1..=65 {
        let mut r = FastRandom::new(10);
        for _ in 0..used {
            r.next_bool();
        }
        r.reinitialise(-42);
        let mut control = FastRandom::new(-42);
        for _ in 0..66 {
            assert_eq!(r.next_bool(), control.next_bool());
        }
        assert_eq!(r.next_uint(), control.next_uint());
    }
    for (lo, hi) in [
        (i32::MIN, i32::MAX),
        (-1, i32::MAX),
        (i32::MIN, 0),
        (i32::MIN, -1),
        (-512, 173),
        (4, 4),
    ] {
        let mut r = FastRandom::new(7);
        let mut control = FastRandom::new(7);
        let width = i64::from(hi) - i64::from(lo);
        for _ in 0..4096 {
            let word = control.next_uint();
            let delta = if width > i64::from(i32::MAX) {
                i128::from(word) * i128::from(width) / (1_i128 << 32)
            } else {
                (f64::from(word & 0x7fff_ffff) / 2147483648.0 * width as f64) as i128
            };
            assert_eq!(i128::from(r.next_range(lo, hi)?), i128::from(lo) + delta);
        }
        assert_eq!(r.next_uint(), control.next_uint());
    }
    let mut r = FastRandom::new(42);
    let mut copy = r.clone();
    let mut bytes = [0u8; 5];
    r.next_bytes(&mut bytes);
    assert_eq!(bytes[..4], copy.next_uint().to_le_bytes());
    assert_eq!(bytes[4], copy.next_uint() as u8);
    assert_eq!(r.next_uint(), copy.next_uint());
    Ok(())
}

#[test]
fn bloom_counts_only_new_bits_and_propagates_reference_errors() -> Result<()> {
    assert!(BloomFilter::<i32>::new(0).is_err());
    let mut one = BloomFilter::<String>::new(1)?;
    let key = "Москва".to_owned();
    assert!(!one.contains(&key)?);
    one.add(&key)?;
    assert!(one.contains(&key)?);
    for rate in [-1.0, 0.0, 1.0, f32::NAN] {
        assert!(BloomFilter::<i32>::with_error_rate(10, rate).is_err());
    }
    let mut default_int = BloomFilter::<i32>::new(100)?;
    assert!(!default_int.contains(&19)?);
    default_int.add(&19)?;
    assert!(default_int.contains(&19)?);
    let mut f = BloomFilter::<i32>::with_secondary(64, |v| v.wrapping_mul(196613).wrapping_add(1))?;
    f.add(&i32::MIN)?;
    f.add(&i32::MIN)?;
    assert_eq!(f.truthiness().to_bits(), 0x3f862e359a56dfa7);
    assert!(f.contains(&i32::MIN)?);
    for rounds in [i32::MIN, -1, 0] {
        assert!(
            BloomFilter::with_parameters(
                100,
                0.5,
                Box::new(|v: &i32| *v),
                Box::new(|v| *v),
                128,
                rounds
            )
            .is_err()
        );
    }
    let mut sparse = BloomFilter::<i32>::with_error_rate(100, 0.999)?;
    assert!(!sparse.contains(&1)?);
    sparse.add(&1)?;
    assert!(sparse.truthiness() > 0.0);
    let mut text = BloomFilter::<String>::new(100)?;
    for s in ["", "🌊", "Привет", "a\0b"] {
        let key = s.to_owned();
        text.add(&key)?;
        assert!(text.contains(&key)?);
    }
    Ok(())
}

#[test]
fn first_word_limits_and_conversion_failures_preserve_sequence() -> Result<()> {
    use dbreeze::utils::FieldError;
    for (seed, word) in [
        (212627165, 0x7fff_ffff),
        (-1473712547, u32::MAX),
        (57513698, 0x7fff_ffc0),
        (481193629, 0x7fff_ffbf),
        (-1865412259, 0),
    ] {
        let mut r = FastRandom::new(seed);
        for (error, kind) in [
            (
                r.next_bytes_net8(None).unwrap_err(),
                FieldError::NullReference,
            ),
            (
                r.next_below(-1).unwrap_err(),
                FieldError::ArgumentOutOfRange,
            ),
            (
                r.next_range(5, 4).unwrap_err(),
                FieldError::ArgumentOutOfRange,
            ),
        ] {
            assert_eq!(FieldError::from_io(&error), Some(kind));
        }
        r.next_bytes_net8(Some(&mut []))?;
        assert_eq!(r.next_uint(), word);
        let mut single = FastRandom::new(seed);
        let expected = if word == 0 { 0 } else { 0x3f7f_ffff };
        assert_eq!(single.next_float().to_bits(), expected);
        assert_eq!(single.next_uint(), r.clone().next_uint());
        assert!(FastRandom::new(seed).next_double() < 1.0);
        let mut exclusive = FastRandom::new(seed);
        if word & i32::MAX as u32 == i32::MAX as u32 {
            assert_eq!(exclusive.next_exclusive(), r.next_int());
        } else {
            assert_eq!(exclusive.next_exclusive(), word as i32);
        }
        assert_eq!(exclusive.next_uint(), r.next_uint());
    }
    for error in [
        MurmurHash::murmur_hash3_net8(None, 42).unwrap_err(),
        MurmurHash::mixed_64_net8(None).unwrap_err(),
        MurmurHash::mixed_128_net8(None).unwrap_err(),
        MurmurHash::mixed_128_stream_net8(None).unwrap_err(),
    ] {
        assert_eq!(FieldError::from_io(&error), Some(FieldError::NullReference));
    }
    Ok(())
}

#[test]
fn bloom_validates_supplied_and_derived_bit_counts_separately() -> Result<()> {
    use dbreeze::utils::FieldError;
    for rate in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
        let e = BloomFilter::<i32>::with_integer_rate(123, rate)
            .err()
            .unwrap();
        assert_eq!(
            FieldError::from_io(&e),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    let mut default_filter = BloomFilter::<i32>::new(200)?;
    let mut checked = BloomFilter::<i32>::new_net8(200, Box::new(|v| Ok(*v)), None)?;
    let mut reference = BloomFilter::<i32>::with_secondary(200, |v| {
        let mut x = (*v as u32).wrapping_mul(32767).wrapping_sub(1);
        x ^= x >> 12;
        x = x.wrapping_mul(5);
        x ^= x >> 4;
        x = x.wrapping_mul(2057);
        (x ^ (x >> 16)) as i32
    })?;
    for k in [0, -1, 1, i32::MIN, i32::MAX, -5678, 87654] {
        reference.add(&k)?;
        for f in [&mut default_filter, &mut checked] {
            f.add(&k)?;
            assert_eq!(f.truthiness(), reference.truthiness());
            assert!(f.contains(&k)?);
        }
    }
    for k in -5000..5000 {
        assert_eq!(default_filter.contains(&k)?, reference.contains(&k)?);
        assert_eq!(checked.contains(&k)?, reference.contains(&k)?);
    }
    let make = |rate| {
        BloomFilter::with_parameters(12, rate, Box::new(|v: &i32| *v), Box::new(|v| *v), 17, 2)
    };
    assert!(make(f32::INFINITY).is_err());
    assert!(make(f32::NAN).is_err());
    let mut f = make(0.5)?;
    assert!(!f.contains(&1)?);
    f.add(&1)?;
    assert_eq!(f.truthiness(), 2.0 / 17.0);
    assert!(BloomFilter::<i32>::with_error_rate(12, f32::NAN).is_err());
    assert!(BloomFilter::<i32>::new(i32::MAX).is_err());
    Ok(())
}

#[test]
fn stream_packs_four_lanes_before_and_after_initialization() -> Result<()> {
    use dbreeze::{data_types::Net8DataTypesConvertor, utils::FieldError};
    let mut convert = Net8DataTypesConvertor::default();
    let input = b"early hash";
    let mut reader = &input[..];
    let hash = MurmurHash::mixed_128(input);
    let before = MurmurHash::mixed_128_stream_with_converter(Some(&mut reader), &convert, None)?;
    assert!(reader.is_empty());
    assert_eq!(before, hash);
    convert.type_ulong = None;
    convert.initialize()?;
    let packed = MurmurHash::mixed_128_stream_with_converter(
        Some(&mut &input[..]),
        &convert,
        Some(&mut |_| panic!("unexpected callback")),
    )?;
    assert_eq!(packed, hash);
    let err = MurmurHash::mixed_128_stream_with_converter(None, &convert, None).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    Ok(())
}

#[test]
fn clr_stream_requests_match_the_whole_buffer_and_propagate_interrupts() {
    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            assert_eq!(buf.len(), 16384);
            Err(ErrorKind::Interrupted.into())
        }
    }
    assert_eq!(
        MurmurHash::mixed_128_stream_net8(Some(&mut Interrupted))
            .unwrap_err()
            .kind(),
        ErrorKind::Interrupted
    );
}

#[test]
fn clr_bloom_callbacks_run_in_order_without_changing_bits_on_failure() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::sync::{Arc, Mutex};
    struct Key(i32);
    let events = Arc::new(Mutex::new(String::new()));
    let first = events.clone();
    let step = events.clone();
    let mut filter = BloomFilter::with_parameters_net8(
        32,
        0.25,
        Box::new(move |k: &Key| {
            first.lock().unwrap().push('P');
            if k.0 == 1 {
                return Err(FieldError::Format.into());
            }
            Ok(k.0)
        }),
        Some(Box::new(move |k| {
            step.lock().unwrap().push('S');
            if k.0 == 2 {
                return Err(FieldError::Overflow.into());
            }
            Ok(9)
        })),
        31,
        4,
    )?;
    assert_eq!(
        FieldError::from_io(&filter.add_net8(None).unwrap_err()),
        Some(FieldError::NullReference)
    );
    assert!(events.lock().unwrap().is_empty());
    assert!(filter.add_net8(Some(&Key(1))).is_err());
    assert!(filter.add_net8(Some(&Key(2))).is_err());
    assert_eq!(events.lock().unwrap().as_str(), "PPS");
    assert_eq!(filter.truthiness(), 0.0);
    filter.add_net8(Some(&Key(9)))?;
    assert!(filter.contains_net8(Some(&Key(9)))?);
    assert_eq!(filter.truthiness(), 4.0 / 31.0);
    assert_eq!(events.lock().unwrap().as_str(), "PPSPSPS");
    Ok(())
}

#[test]
fn clr_bloom_preserves_the_unpaired_utf16_secondary_hash() -> Result<()> {
    use dbreeze::{
        data_types::Utf16String,
        utils::{bloom_string_hash, bloom_string_hash_utf16},
    };
    let mut f = BloomFilter::with_parameters_net8(
        17,
        0.15,
        Box::new(|_: &Utf16String| Ok(43)),
        None,
        1021,
        7,
    )?;
    let bad = Utf16String(vec![0xd800, 88, 89]);
    let replacement = Utf16String(vec![0xfffd, 88, 89]);
    assert_ne!(bloom_string_hash_utf16(&bad.0), bloom_string_hash("�XY"));
    assert_eq!(
        bloom_string_hash_utf16(&replacement.0),
        bloom_string_hash("�XY")
    );
    f.add_net8(Some(&bad))?;
    assert!(f.contains_net8(Some(&bad))?);
    assert!(!f.contains_net8(Some(&replacement))?);
    Ok(())
}

#[test]
fn clr_bloom_filter_owner_shares_no_bit_state() -> dbreeze::Result<()> {
    use dbreeze::utils::bloom::Net8BloomFilter;
    let owner = Net8BloomFilter::new();
    let mut a = owner.filter::<String>(64)?;
    let b = owner.filter::<String>(64)?;
    let k = "word".to_owned();
    assert!(!a.contains(&k)?);
    a.add(&k)?;
    assert!(a.contains(&k)?);
    assert!(!b.contains(&k)?);
    Ok(())
}
