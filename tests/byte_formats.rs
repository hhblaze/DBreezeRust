use dbreeze::{
    Result,
    data_types::DateTime,
    utils::{BytesProcessing as B, LittleEndian, StringProcessing as S},
};

#[test]
fn bytes_processing_uses_field_rules_independently_of_strict_row_decoding() -> Result<()> {
    use dbreeze::{Decode, utils::FromDbBytes};
    for marker in 0..=u8::MAX {
        assert_eq!(bool::from_db_bytes(&[marker])?, marker == 1);
        assert_eq!(
            Option::<bool>::from_db_bytes(&[marker])?,
            (marker != 2).then_some(marker == 1)
        );
        assert_eq!(
            Option::<i32>::from_db_bytes(&[marker, 128, 0, 0, 1])?,
            (marker != 0).then_some(1)
        );
    }
    assert!(bool::decode(&[9]).is_err());
    assert!(Option::<i32>::decode(&[2, 128, 0, 0, 1]).is_err());
    assert!(i64::from_db_bytes(&[0; 7]).is_err());
    assert_eq!(i16::from_db_bytes(&[128, 0, 1])?, 0);
    assert!(i16::decode(&[128, 0, 1]).is_err());
    assert!(Option::<i16>::from_db_bytes(&[1, 128, 0, 1])?.is_none());
    assert!(B::first_utf16_unit(&[]).is_err());
    assert_eq!(B::first_utf16_unit(&[1])?, 0xfffd);
    assert_eq!(B::first_utf16_unit(&[0x3d, 0xd8, 0x1d, 0xdc])?, 0xd83d);
    assert!(char::from_db_bytes(&[0x3d, 0xd8, 0x1d, 0xdc]).is_err());
    assert_eq!(
        Option::<char>::from_db_bytes(&[3, 0, 0xd8])?,
        Some(char::REPLACEMENT_CHARACTER)
    );
    assert_eq!(B::to_bytes(&[])?, None);
    assert_eq!(B::to_bytes(&[&""])?, Some(vec![]));
    Ok(())
}

#[test]
fn decimal_bits_keep_negative_zero_and_validate_flags() -> Result<()> {
    use dbreeze::{
        Decode, Encode,
        data_types::{Decimal, DecimalBits},
    };
    for scale in 0..=28 {
        let positive = DecimalBits([0, 0, 0, scale << 16]);
        let negative = DecimalBits([0, 0, 0, (scale << 16) | 0x80000000]);
        assert_ne!(positive.encode()?, negative.encode()?);
        assert_eq!(Decimal::try_from(positive)?, Decimal::try_from(negative)?);
        assert_eq!(DecimalBits::decode(&negative.encode()?)?, negative);
        assert_eq!(
            Option::<DecimalBits>::decode(&Some(negative).encode()?)?,
            Some(negative)
        );
    }
    for flags in [1, 0x1000000, 29 << 16, u32::MAX] {
        assert!(DecimalBits([0, 0, 0, flags]).encode().is_err());
    }
    assert!(
        DecimalBits::try_from(Decimal {
            coefficient: i128::MIN,
            scale: 0
        })
        .is_err()
    );
    Ok(())
}
#[test]
fn normalized_short_mantissas_match_the_public_readers() -> Result<()> {
    use dbreeze::Decode;
    let mut field = [0x81u8, 0x44, 0, 0, 0, 0, 0, 0, 1];
    assert_eq!(f64::decode(&field)?, 1.0);
    field[8] = 25;
    assert_eq!(f64::decode(&field)?, 2.5);
    assert_eq!(f32::decode(&[0xad, 0, 0, 1])?, 0.000001);
    let mut field = 10000000u32.to_be_bytes();
    field[0] = 0xad;
    assert_eq!(f32::decode(&field)?, 1.0);
    Ok(())
}

#[test]
fn signed_and_nullable_little_endian_are_biased() -> Result<()> {
    for number in i16::MIN..=i16::MAX {
        let representation = number.to_db_le();
        let [lo, hi] = number.to_le_bytes();
        assert_eq!(representation, [lo, hi ^ 128]);
        assert_eq!(i16::from_db_le(&representation)?, number);
        let nullable = Some(number).to_db_le();
        assert_eq!(nullable, [1, lo, hi ^ 128]);
        assert_eq!(Option::<i16>::from_db_le(&nullable)?, Some(number));
    }
    assert_eq!(None::<i64>.to_db_le(), [0; 9]);
    assert!(i64::from_db_le(&[1; 7]).is_err());
    assert_eq!(u16::from_db_le(&[255, 0, 9])?, 255);
    assert_eq!(Option::<i32>::from_db_le(&[1; 4])?, None);
    assert_eq!(Option::<i32>::from_db_le(&[0; 5])?, None);
    assert_eq!(Option::<i32>::from_db_le(&[2, 0, 0, 0, 0])?, Some(i32::MIN));
    assert_eq!(
        B::encode_legacy_date(DateTime(1))?,
        [128, 0, 0, 0, 0, 0, 0, 1]
    );
    assert!(B::decode_legacy_date(&[0; 8]).is_err());
    assert!(B::encode_legacy_date(DateTime(u64::MAX)).is_err());
    Ok(())
}

#[test]
fn legacy_array_arithmetic_and_pointer_rules() {
    assert_eq!(B::decrement(&[0, 2]), Some(vec![0, 1]));
    assert_eq!(B::decrement(&[0, 0, 1, 0]), Some(vec![0, 0, 0, 255]));
    assert_eq!(B::decrement(&[0, 0]), None);
    assert_eq!(B::increment(&[255; 2], true), Some(vec![1, 0, 0]));
    assert_eq!(B::increment(&[255; 2], false), None);
    assert_eq!(B::step_prefix(&[2, 255, 1], 2, true), Some(vec![3, 0, 0]));
    assert_eq!(
        B::step_prefix(&[2, 0, 1], -1, false),
        Some(vec![1, 255, 255])
    );
    assert_eq!(B::step_prefix(&[0, 1], 1, false), None);
    assert!(B::pointer_empty(&[0, 0, 0, 0, 0, 3], 5));
    assert!(B::pointer_empty(&[0, 3], 1));
    assert!(!B::pointer_empty(&[3, 0], 1));
    assert!(B::dynamic_pointer_empty(&[1; 15]));
    assert!(!B::dynamic_pointer_empty(&[1; 16]));
    assert_eq!(B::dynamic_u64(&[1, 0, 0, 0, 0, 0, 0, 0, 7]), 8);
}

#[test]
fn fixed_columns_and_utf16() -> Result<()> {
    assert!(B::fixed_size_column(Some("a"), 3, true).is_err());
    assert_eq!(
        B::fixed_size_column(Some("a🐝"), 4, false)?,
        [0, 1, 97, 0, 0, 0]
    );
    assert_eq!(
        B::fixed_size_column(None, 4, false)?,
        [255, 255, 0, 0, 0, 0]
    );
    assert_eq!(
        B::read_fixed_size_column(&[0, 0, 0], false)?,
        Some(String::new())
    );
    assert_eq!(
        B::read_fixed_size_column(&[0, 3, 97], false)?.as_deref(),
        Some("a")
    );
    assert_eq!(S::reverse_utf16("🐝"), [0xdc1d, 0xd83d]);
    assert!(S::reverse_string("🐝").is_err());
    assert_eq!(S::reverse_string("ABЖ")?, "ЖBA");
    assert_eq!(S::unicode_string(&[97, 0, 98]), "a�");
    assert_eq!(
        S::replace_multiple(
            "a.abcab",
            &[("a", "ab"), ("ab", "A"), ("abc", "B"), (".", "C")]
        )?,
        "abCBA"
    );
    assert_eq!(S::replace_multiple("Aa", &[("", "!"), ("a", "*")])?, "!A*!");
    Ok(())
}

#[test]
fn copies_checksums_and_text_formats() -> Result<()> {
    let mut dst = [1, 2, 3];
    B::copy_inside(&mut dst, 1, &[4, 5])?;
    assert_eq!(dst, [1, 4, 5]);
    assert!(B::copy_inside(&mut dst, 1, &[7, 8, 9]).is_err());
    assert_eq!(dst, [1, 4, 5]);
    assert!(B::copy_inside_growing(&dst, usize::MAX, &[9]).is_err());
    assert_eq!(B::substring(&dst, 3, None), None);
    assert_eq!(B::substring(&[], 3, None), Some([].as_slice()));
    assert_eq!(B::hex_separated(&dst, ":"), ":01:04:05");
    assert_eq!(B::from_hex("fF0a")?, Some(vec![255, 10]));
    assert_eq!(B::from_hex("")?, None);
    for invalid in ["a", "00fe0", "00🐝", "z0", "FF-F1"] {
        assert!(B::from_hex(invalid).is_err());
    }
    assert_eq!(B::crc16(b"123456789"), [0xbb, 0x3d]);
    assert_eq!(B::to_base64(b"testing"), "dGVzdGluZw==");
    assert!(B::bytes_to_doubles(&[0; 9]).is_err());
    assert_eq!(B::equality_broken_index(Some(&[1]), Some(&[1, 2])), -2);
    assert_eq!(B::equality_broken_index(None, None), -1);
    assert!(B::starts_with(None, None));
    assert!(!B::equals(None, Some(&[])));
    assert!(B::compare(Some(&[]), None).is_eq());
    Ok(())
}

#[test]
fn nullable_utf16_fields_cover_all_code_units_and_surrogate_pairs() -> Result<()> {
    use dbreeze::utils::FromDbBytes;
    assert_eq!(B::nullable_utf16_unit_bytes(None), [0; 3]);
    for unit in 0..=u16::MAX {
        let scalar = char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER);
        let [lo, hi] = (scalar as u16).to_le_bytes();
        assert_eq!(B::nullable_utf16_unit_bytes(Some(unit)), [1, lo, hi]);
        let [a, b] = unit.to_le_bytes();
        assert_eq!(Option::<char>::from_db_bytes(&[255, a, b])?, Some(scalar));
        assert_eq!(Option::<char>::from_db_bytes(&[0, a, b])?, None);
        assert_eq!(Option::<char>::from_db_bytes(&[1, a, b, 0])?, None);
        if (0xd800..=0xdbff).contains(&unit) {
            for second in 0xdc00u16..=0xdfff {
                let [c, d] = second.to_le_bytes();
                assert_eq!(B::first_utf16_unit(&[a, b, c, d])?, unit);
            }
        }
    }
    Ok(())
}

#[test]
fn scalar_array_errors_preserve_null_and_short_input_classes() -> Result<()> {
    use dbreeze::utils::{FieldError as Error, FromDbBytes};
    let class = |e: std::io::Error| Error::from_io(&e).unwrap();
    assert_eq!(
        class(bool::from_optional_db_bytes(None).unwrap_err()),
        Error::NullReference
    );
    assert_eq!(
        class(bool::from_optional_db_bytes(Some(&[])).unwrap_err()),
        Error::IndexOutOfRange
    );
    assert_eq!(
        class(i8::from_optional_db_bytes(None).unwrap_err()),
        Error::IndexOutOfRange
    );
    assert_eq!(
        class(f64::from_optional_db_bytes(None).unwrap_err()),
        Error::IndexOutOfRange
    );
    assert_eq!(
        class(B::first_utf16_unit_from_array(None).unwrap_err()),
        Error::ArgumentNull
    );
    assert_eq!(
        class(u16::from_optional_db_le(None).unwrap_err()),
        Error::NullReference
    );
    assert_eq!(
        class(u16::from_optional_db_le(Some(&[1])).unwrap_err()),
        Error::IndexOutOfRange
    );
    assert_eq!(
        class(DateTime::from_db_bytes(&[255; 8]).unwrap_err()),
        Error::ArgumentOutOfRange
    );
    assert_eq!(
        class(B::dynamic_u64_from_array(None).unwrap_err()),
        Error::NullReference
    );
    assert_eq!(B::dynamic_u64_from_array(Some(&[]))?, 0);
    assert_eq!(Option::<u16>::from_optional_db_le(None)?, None);
    assert_eq!(Option::<u16>::from_optional_db_bytes(None)?, None);
    assert_eq!(
        Option::<i32>::from_optional_db_bytes(Some(&[1, 128, 0, 0, 1]))?,
        Some(1)
    );
    let mut legacy = B::encode_legacy_date(DateTime(7))?.to_vec();
    legacy.push(9);
    assert_eq!(B::decode_legacy_date(&legacy)?, DateTime(7));
    Ok(())
}

#[test]
fn decimal_reads_reserved_bits_scale_and_overflow_like_the_dll() -> Result<()> {
    use dbreeze::{
        Decode,
        data_types::DecimalBits,
        utils::{FieldError as Error, FromDbBytes},
    };
    let mut input = [0u8; 15];
    input[0] = 128;
    input[12] = 9;
    for digits in [28, 30, 31] {
        input[14] = digits;
        for extra in [0, 4] {
            input[13] = extra;
            let expected = DecimalBits([9, 0, 0, 0]);
            assert_eq!(DecimalBits::decode(&input)?, expected);
            assert_eq!(DecimalBits::from_db_bytes(&input)?, expected);
        }
    }
    input[13] = 3;
    input[14] = 0xff;
    assert_eq!(
        Error::from_io(&DecimalBits::decode(&input).unwrap_err()),
        Some(Error::Argument)
    );
    input[1..13].fill(0xff);
    input[14] = 0xfd;
    assert_eq!(
        Error::from_io(&DecimalBits::decode(&input).unwrap_err()),
        Some(Error::Overflow)
    );
    Ok(())
}

#[test]
fn numeric_keys_and_nullable_encodings_reuse_the_same_field_bytes() -> Result<()> {
    use dbreeze::{
        Encode, Key,
        data_types::{Decimal, DecimalBits},
        utils::FieldError,
    };
    use std::borrow::Cow;
    fn check_field<T: Copy + Key>(v: T) -> Result<()>
    where
        Option<T>: Encode,
    {
        let mut scratch = [0x5a; 16];
        let field = v.encode()?;
        let key = v.key_bytes(&mut scratch)?;
        assert!(matches!(key, Cow::Borrowed(_)));
        assert_eq!(field, key.as_ref());
        let present = Some(v).encode()?;
        assert_eq!(present[0], 1);
        assert_eq!(&present[1..], field);
        assert_eq!(None::<T>.encode()?, vec![0; field.len() + 1]);
        Ok(())
    }
    for f in [
        f32::MIN,
        f32::from_bits(1),
        -0.0,
        0.0,
        1.0,
        1.0f32.next_up(),
        f32::MAX,
    ] {
        check_field(f)?;
    }
    for f in [
        f64::MIN,
        f64::from_bits(1),
        -0.0,
        0.0,
        1.0,
        1.0f64.next_up(),
        f64::MAX,
    ] {
        check_field(f)?;
    }
    for n in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            FieldError::from_io(&n.encode().unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            FieldError::from_io(&Some(n).encode().unwrap_err()),
            Some(FieldError::Argument)
        );
    }
    for scale in 0..=28 {
        check_field(Decimal {
            coefficient: -((1i128 << 96) - 1),
            scale,
        })?;
        check_field(DecimalBits([
            0,
            0,
            0,
            0x80000000 | (u32::from(scale) << 16),
        ]))?;
    }
    check_field('本')?;
    check_field(DateTime(3155378975999999999))?;
    assert!('🐝'.key_bytes(&mut [0; 16]).is_err());
    assert!(Some(DateTime(u64::MAX)).encode().is_err());
    assert!(DecimalBits([0, 0, 0, 1]).key_bytes(&mut [0; 16]).is_err());
    Ok(())
}

#[test]
fn compare_arrays_and_lists_preserve_magnitudes_and_prefix_rules() -> Result<()> {
    use dbreeze::utils::{ByteListComparer, FieldError};
    let c = ByteListComparer;
    let a: &[u8] = &[1, 2];
    let b: &[u8] = &[1, 2, 3, 4, 5, 6];
    assert_eq!(c.compare_arrays(Some(a), Some(b))?, -4);
    assert_eq!(c.compare_lists(Some(a), Some(b))?, -1);
    assert_eq!(c.compare_arrays(Some(b), Some(a))?, 4);
    assert_eq!(c.compare_lists(Some(b), Some(a))?, 1);
    assert_eq!(B::equality_broken_index(Some(a), Some(b)), -2);
    assert_eq!(B::equality_broken_index(Some(b), Some(a)), 2);
    assert_eq!(B::compare(Some(&[]), None), std::cmp::Ordering::Equal);
    assert!(!B::equals(Some(&[]), None));
    assert!(B::starts_with(None, None));
    assert!(!B::starts_with(None, Some(&[])));
    assert_eq!(B::equality_broken_index(None, None), -1);
    for err in [c.compare_arrays(None, None), c.compare_lists(Some(a), None)] {
        assert_eq!(
            FieldError::from_io(&err.unwrap_err()),
            Some(FieldError::NullReference)
        );
    }
    let zeros = [0; 512];
    let mut other = zeros;
    for i in 0..512 {
        other[i] = 255;
        let x = Some(zeros.as_slice());
        let y = Some(other.as_slice());
        assert_eq!(c.compare_arrays(x, y)?, -255);
        assert_eq!(c.compare_lists(y, x)?, 255);
        assert_eq!(B::equality_broken_index(x, y), i as isize);
        other[i] = 0;
    }
    Ok(())
}

#[test]
fn search_checks_the_text_before_encoding() -> Result<()> {
    use dbreeze::utils::FieldError;
    assert_eq!(B::index_of_string(b"abc", "ф", |_| vec![]), None);
    assert_eq!(
        B::index_of_string_from_array(Some(b"abc"), Some(&[0x444]), Some(|_: &[u16]| Ok(vec![])))?,
        None
    );
    assert_eq!(B::index_of(b"abc", b""), None);
    assert_eq!(B::index_of_in_array(None, Some(b"ab")), None);
    assert_eq!(B::index_of_in_array(Some(b"abc"), None), None);
    assert_eq!(B::index_of_string(b"", "a", |_| panic!()), None);
    assert_eq!(B::index_of_string(b"a", "", |_| panic!()), None);
    type Encoder = fn(&[u16]) -> Result<Vec<u8>>;
    let no_encoding: Option<Encoder> = None;
    assert_eq!(
        B::index_of_string_from_array(Some(b"x"), Some(&[]), no_encoding)?,
        None
    );
    let err = B::index_of_string_from_array(Some(b"x"), Some(&[1]), no_encoding).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::NullReference));
    let raw = [0xd800];
    assert_eq!(
        B::index_of_string_from_array(
            Some(b"aa?"),
            Some(&raw),
            Some(|s: &[u16]| {
                assert_eq!(s, raw);
                Ok(vec![b'?'])
            })
        )?,
        Some(2)
    );
    let mut buffer = vec![b'a'; 1 << 20];
    buffer.push(b'b');
    let pattern = &buffer[buffer.len() - 16384..];
    assert_eq!(
        B::index_of(&buffer, pattern),
        Some(buffer.len() - pattern.len())
    );
    Ok(())
}

#[test]
fn pointer_checks_distinguish_field_and_whole_array() {
    assert!(B::dynamic_pointer_empty_from_array(None));
    let mut data = [0u8; 16];
    data[8] = 1;
    assert!(B::dynamic_pointer_empty_from_array(Some(&data)));
    data[7] = 1;
    assert!(!B::dynamic_pointer_empty_from_array(Some(&data)));
    assert!(B::dynamic_pointer_empty_from_array(Some(&data[..15])));
    for width in 0..=u16::MAX {
        assert!(B::pointer_empty_from_array(None, width));
        assert!(B::pointer_empty_from_array(Some(&[]), width));
    }
    for width in 0..=16 {
        let zero = [0; 17];
        assert!(B::pointer_empty(&zero[..usize::from(width)], width));
        assert_eq!(B::pointer_empty(&zero, width), (1..=8).contains(&width));
    }
}

#[test]
fn signed_offsets_and_overlapping_copies_preserve_source_bytes() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::borrow::Cow;
    let x = b"abcdef";
    assert!(matches!(
        B::enlarge_big_endian_from_array(Some(x), -1)?,
        Cow::Borrowed(_)
    ));
    assert_eq!(&*B::enlarge_little_endian_from_array(None, 2)?, [0, 0]);
    assert_eq!(
        FieldError::from_io(&B::enlarge_big_endian_from_array(None, -1).unwrap_err()),
        Some(FieldError::Overflow)
    );
    assert_eq!(
        B::substring_from_array(Some(b""), -1, Some(-1))?,
        Some(&[][..])
    );
    assert_eq!(B::substring_from_array(Some(x), 6, Some(-1))?, None);
    assert_eq!(
        B::substring_from_array(Some(x), 0, Some(i32::MAX))?,
        Some(&x[..])
    );
    assert_eq!(
        FieldError::from_io(&B::substring_from_array(Some(x), 1, Some(i32::MAX)).unwrap_err()),
        Some(FieldError::ArgumentOutOfRange)
    );
    let mut dst = *x;
    B::copy_inside_self(&mut dst, 1, Some((0, 5)))?;
    assert_eq!(&dst, b"aabcde");
    B::copy_inside_self(&mut dst, 0, Some((1, 5)))?;
    assert_eq!(&dst, b"abcdee");
    let e = B::copy_inside_self(&mut dst, 2, Some((1, 5))).unwrap_err();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::Argument));
    assert_eq!(&dst, b"abcdee");
    B::copy_inside_array(None, 0, None, Some((0, 0)))?;
    let e = B::copy_inside_array(Some(&mut dst), 0, None, Some((0, 1))).unwrap_err();
    assert_eq!(
        FieldError::from_io(&e),
        Some(FieldError::ArgumentOutOfRange)
    );
    assert_eq!(&dst, b"abcdee");
    assert_eq!(
        B::copy_inside_growing_from_array(Some(x), 8, Some(b"!"))?,
        b"abcdef\0\0!"
    );
    assert_eq!(
        B::copy_inside_growing_from_array(Some(x), 1, Some(b"xyz"))?,
        b"axyzef"
    );
    assert!(B::copy_inside_growing_from_array(Some(x), i32::MAX, Some(b"!")).is_err());
    Ok(())
}

#[test]
fn concat_checks_the_logical_size_before_allocating() -> Result<()> {
    use dbreeze::utils::FieldError;
    let parts: &[Option<&[u8]>] = &[Some(b"abc"), None, Some(b""), Some(b"d")];
    assert_eq!(B::concat_list(None, Some(parts))?, b"abcd");
    assert_eq!(B::concat_many(Some(b"0"), Some(parts))?, b"0abcd");
    let bytes = vec![42; 65536];
    let refs = vec![Some(bytes.as_slice()); 65536];
    for count in [32768, 65536] {
        let parts = Some(&refs[..count]);
        assert_eq!(
            FieldError::from_io(&B::concat_many(None, parts).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
        assert_eq!(
            FieldError::from_io(&B::concat_list(None, parts).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    // Cross Array.MaxLength by a single byte with a shared input block.
    let tail = &bytes[..0xffc8];
    for concat in [B::concat_list, B::concat_many] {
        let err = concat(Some(tail), Some(&refs[..32767])).unwrap_err();
        assert_eq!(
            FieldError::from_io(&err),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    Ok(())
}

#[test]
fn raw_double_arrays_keep_binary_payloads() -> Result<()> {
    use dbreeze::utils::FieldError;
    let values = [
        -0.0,
        0.0,
        f64::INFINITY,
        f64::from_bits(0xfff00000_00000042),
    ];
    let bytes = B::doubles_to_bytes_from_array(Some(&values))?;
    let decoded = B::bytes_to_doubles_from_array(Some(&bytes))?;
    assert_eq!(
        values.map(f64::to_bits),
        decoded
            .into_iter()
            .map(f64::to_bits)
            .collect::<Vec<_>>()
            .as_slice()
    );
    for n in 1..8 {
        assert_eq!(
            FieldError::from_io(&B::bytes_to_doubles(&bytes[..n]).unwrap_err()),
            Some(FieldError::Argument)
        );
    }
    Ok(())
}

#[test]
fn raw_text_units_get_replaced_only_at_encoding_boundaries() -> Result<()> {
    use dbreeze::utils::{FieldError, Utf16Replacement};
    let raw = [0xd800, 97, 0xd83d, 0xde80, 0xdc00];
    assert_eq!(S::ascii_bytes_utf16(Some(&raw))?, b"?a???");
    assert_eq!(S::utf8_bytes_utf16(Some(&raw))?, "�a🚀�".as_bytes());
    assert_eq!(
        S::unicode_bytes_utf16(Some(&raw))?,
        S::unicode_bytes("�a🚀�")
    );
    assert_eq!(
        S::reverse_units(Some(&raw))?,
        [0xdc00, 0xde80, 0xd83d, 97, 0xd800]
    );
    assert_eq!(
        FieldError::from_io(&S::reverse_units(None).unwrap_err()),
        Some(FieldError::NullReference)
    );
    let rules: &[Utf16Replacement<'_>] = &[
        (&[0xd83d], Some(&[1])),
        (&[0xd83d, 0xde80], Some(&[2])),
        (&[], Some(&[3])),
        (&[97], None),
    ];
    assert_eq!(
        S::replace_multiple_utf16(Some(&raw), Some(rules)),
        Some(vec![3, 0xd800, 2, 3, 0xdc00, 3])
    );
    assert_eq!(S::replace_multiple_utf16(None, Some(rules)), None);
    assert_eq!(
        S::replace_multiple_utf16(Some(&raw), None),
        Some(raw.to_vec())
    );
    Ok(())
}

#[test]
fn limited_columns_stop_before_a_partial_unicode_scalar() -> Result<()> {
    use dbreeze::utils::FieldError;
    let data = [97, 0xd83d, 0xde80, 0xd800, 98];
    for (width, expected) in [
        (4, "a"),
        (5, "a🚀"),
        (6, "a🚀"),
        (7, "a🚀"),
        (8, "a🚀�"),
        (9, "a🚀�b"),
    ] {
        let col = B::fixed_size_column_utf16(Some(&data), width, false)?;
        assert_eq!(col.len(), width as usize + 2);
        assert_eq!(
            B::read_fixed_size_column_from_array(Some(&col), false)?.as_deref(),
            Some(expected)
        );
    }
    let long = vec![97; 1 << 20];
    assert_eq!(
        B::fixed_size_column_utf16(Some(&long), 4, false)?,
        [0, 4, 97, 97, 97, 97]
    );
    assert_eq!(
        B::fixed_size_column_utf16(None, 4, true)?,
        [255, 255, 0, 0, 0, 0]
    );
    assert_eq!(B::read_fixed_size_column_from_array(None, false)?, None);
    assert_eq!(
        FieldError::from_io(&B::read_fixed_size_column(&[0, 0], false).unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    assert_eq!(
        B::fixed_size_column(Some("a"), 0, true)
            .unwrap_err()
            .to_string(),
        "Fixed Size must be minimum 1"
    );
    assert_eq!(
        B::fixed_size_column_utf16(None, 1, true)
            .unwrap_err()
            .to_string(),
        "Fixed Size must be minimum 4 for UTF-8 text"
    );
    Ok(())
}

#[test]
fn hex_trims_a_leading_separator_without_losing_raw_units() -> Result<()> {
    use dbreeze::utils::FieldError;
    let a = [0xab, 0];
    assert_eq!(
        B::hex_separated_utf16(Some(&a), Some(&[32, 0xd800])),
        [0xd800, 65, 66, 32, 0xd800, 48, 48]
    );
    assert_eq!(
        B::decimal_separated_utf16(Some(&a), Some(&[0xdc00])),
        [49, 55, 49, 0xdc00, 48]
    );
    assert_eq!(B::hex_separated(&a, " \t!"), "!AB \t!00");
    assert_eq!(
        B::from_hex_utf16(Some(&[97, 66, 48, 48]))?,
        Some(a.to_vec())
    );
    assert_eq!(B::from_hex_utf16(None)?, None);
    assert_eq!(
        FieldError::from_io(&B::to_base64_from_array(None).unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    for e in [
        B::from_hex("Z0"),
        B::from_hex_utf16(Some(&[97, 0xd800])),
        B::from_hex("F"),
    ] {
        assert_eq!(
            FieldError::from_io(&e.unwrap_err()),
            Some(FieldError::Format)
        );
    }
    Ok(())
}

#[test]
fn clr_double_array_length_rejects_truncation_before_allocation() {
    use dbreeze::utils::{BytesProcessing as B, FieldError};
    let size = B::double_array_byte_count_net8;
    assert_eq!(size(0).unwrap(), 0);
    assert_eq!(size(3).unwrap(), 24);
    assert_eq!(size(268435448).unwrap(), 2147483584);
    for n in [
        268435449,
        268435455,
        268435456,
        536870911,
        536870912,
        536870915,
        usize::MAX,
    ] {
        assert_eq!(
            FieldError::from_io(&size(n).unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
    }
    let input = [1.25, -0.0, f64::from_bits(0x7ff8_0000_0000_0035)];
    let bytes = B::doubles_to_bytes_net8(Some(&input)).unwrap();
    assert_eq!(bytes, B::doubles_to_bytes_from_array(Some(&input)).unwrap());
    assert_eq!(
        B::to_hex(&bytes),
        "000000000000F43F0000000000000080350000000000F87F"
    );
}
