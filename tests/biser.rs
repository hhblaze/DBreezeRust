use dbreeze::{
    Result,
    data_types::{DateTime, Decimal, DecimalBits, Guid},
    utils::biser::*,
};

#[test]
fn nullable_fields_and_reference_ushort() -> Result<()> {
    for (n, raw) in [
        (0u16, vec![0, 0, 0]),
        (1, vec![1, 0, 1]),
        (2, vec![2, 0, 2]),
        (65535, vec![255, 255, 3, 0, 255, 255, 3]),
    ] {
        let mut e = Encoder::new();
        e.add(n)?.add(Some(n))?;
        assert_eq!(e.encode(), raw);
        let mut d = Decoder::new(&raw);
        assert_eq!(d.get::<u16>()?, n);
        assert_eq!(d.get::<Option<u16>>()?, Some(n));
        let mut reference = Decoder::new(&raw);
        assert_eq!(reference.get_ushort_net8()?, n);
        assert_eq!(reference.get_nullable_ushort_net8()?, Some(n));
    }
    let mut enc = Encoder::new();
    let guid = Guid([23; 16]);
    enc.add(None::<Guid>)?
        .add(Some(guid))?
        .add(Some(""))?
        .add(None::<String>)?
        .add(Some("💡"))?
        .add(Some('Ю'))?
        .add(Some(-1i64))?
        .add(None::<u32>)?
        .add(None::<DateTime>)?;
    let b = enc.encode();
    assert_eq!(&b[..3], &[1, 0, 16]);
    let mut d = Decoder::new(&b);
    assert_eq!(d.get::<Option<Guid>>()?, None);
    assert_eq!(d.get::<Option<Guid>>()?, Some(guid));
    assert_eq!(d.get::<Option<String>>()?.as_deref(), Some(""));
    assert_eq!(d.get::<Option<String>>()?, None);
    assert_eq!(d.get::<Option<String>>()?.as_deref(), Some("💡"));
    assert_eq!(d.get::<Option<char>>()?, Some('Ю'));
    assert_eq!(d.get::<Option<i64>>()?, Some(-1));
    assert_eq!(d.get::<Option<u32>>()?, None);
    assert_eq!(d.get::<Option<DateTime>>()?, None);
    assert_eq!(d.remaining(), 0);
    assert_eq!(d.get_or_default::<i32>()?, 0);
    Ok(())
}

#[test]
fn biser_streams_and_collections() -> Result<()> {
    for n in [0, 1, 127, 128, 16383, 16384, 50000] {
        let mut enc = Encoder::new();
        enc.add_collection(Some(0..n), |w, i| {
            w.add(i as u8)?;
            Ok(())
        })?
        .add(i32::MIN)?;
        let b = enc.encode();
        let mut d = Decoder::new(&b);
        let decoded = d.get_collection(|v| v.get::<u8>())?.unwrap();
        assert_eq!(decoded, (0..n).map(|i| i as u8).collect::<Vec<_>>());
        assert_eq!(d.get::<i32>()?, i32::MIN);
    }
    for n in [0, 1, -1, i64::MIN, i64::MAX] {
        assert_eq!(decode_zig_zag(encode_zig_zag(n)), n);
    }
    let mut enc = Encoder::new();
    let decimal = Decimal {
        coefficient: -((1i128 << 96) - 1),
        scale: 28,
    };
    let date = DateTime(621355967999990000);
    let nan = f64::from_bits(0x7ff8_1234_5678_9abc);
    enc.add(decimal)?
        .add(nan)?
        .add(-0.0f32)?
        .add(date)?
        .js_add_date(date)?
        .js_add_string("x猫😀")?
        .js_add_double(2.5)
        .js_add_byte_array(None)?;
    let b = enc.encode();
    let mut d = Decoder::new(&b);
    assert_eq!(d.get::<Decimal>()?, decimal);
    assert_eq!(d.get::<f64>()?.to_bits(), nan.to_bits());
    assert_eq!(d.get::<f32>()?.to_bits(), (-0.0f32).to_bits());
    assert_eq!(d.get::<DateTime>()?, date);
    assert_eq!(d.js_get_date()?, date);
    assert_eq!(d.js_get_string()?.as_deref(), Some("x猫😀"));
    assert_eq!(d.js_get_double()?, 2.5);
    assert_eq!(d.js_get_byte_array()?, None);
    assert_eq!(d.remaining(), 0);
    Ok(())
}

#[test]
fn biser_dictionary_width_and_bounds() -> Result<()> {
    for mode in [Compression::NoCompression, Compression::Gzip] {
        let sets = SetMap::from([("Ю".into(), [0, 268435455, 268435456, u32::MAX].into())]);
        let encoded = encode_sets(&sets, mode)?.unwrap();
        assert_eq!(decode_sets(&encoded, mode, 64)?, sets);
        assert!(decode_sets(&encoded, mode, 1).is_err());
        let nums = UIntMap::from([(u32::MAX, None), (268435456, Some(vec![8, 9]))]);
        let encoded = encode_uint_map(&nums, mode)?.unwrap();
        assert_eq!(decode_uint_map(&encoded, mode, 64)?, nums);
        assert_eq!(encode_blobs(&BlobMap::new(), mode)?, None);
        assert!(decode_uint_map(&[], mode, 0)?.is_empty());
    }
    let m = Compression::NoCompression;
    assert_eq!(encode_list(&[vec![], vec![255, 0]]), [10, 0, 10, 2, 255, 0]);
    assert!(decode_list(&[10, 2, 0]).is_err());
    assert!(decode_list(&[0, 0]).is_err());
    assert!(decode_sets(&[1, b'a', 1, 128], m, 4).is_err());
    assert!(decode_uint_map(&[2, 0, 2, 0], m, 32).is_err());
    assert!(decode_blobs(&[1, b'a', 1, 4, 0], m, 32).is_err());
    Ok(())
}

#[test]
fn malformed_streams_do_not_consume_following_fields() -> Result<()> {
    let mut d = Decoder::new(&[0, 4, 1]);
    assert!(d.get::<Option<String>>().is_err());
    assert_eq!(d.remaining(), 3);
    assert!(d.get_collection(|v| v.get::<u8>()).is_err());
    assert_eq!(d.remaining(), 3);
    assert!(Decoder::new(&[0, 1, 3]).get_collection(|_| Ok(())).is_err());
    assert!(Decoder::new(&[255; 10]).get::<i64>().is_err());
    assert!(Decoder::new(&[128]).get_or_default::<i32>().is_err());
    assert!(Decoder::new(&[0, 0, 0, 2]).get::<Decimal>().is_err());
    let mut e = Encoder::new();
    e.add(1u8)?;
    assert!(e.add(Some('😀')).is_err());
    assert!(e.add(DateTime(u64::MAX)).is_err());
    assert!(e.js_add_long(1_000_000_000_000_000).is_err());
    assert_eq!(e.encode(), [1]);
    Ok(())
}

#[test]
fn public_varint_helpers_and_js_integer_boundaries() -> Result<()> {
    for v in [i64::MIN, -128, -1, 0, 1, 1000, i64::MAX] {
        assert_eq!(encode_zig_zag_bits(v, 64) as u64, encode_zig_zag(v));
        assert_eq!(encode_zig_zag_bits(v, 0), encode_zig_zag_bits(v, 64));
    }
    assert_eq!(encode_zig_zag_bits(128, 8), 257);
    assert_eq!(to_target(&[0xff, 0x7f, 25], 7)?, 16383);
    assert_eq!(to_target(&[0x80, 0], 7)?, 0);
    assert_eq!(
        to_target(&[0xff; 9].into_iter().chain([1]).collect::<Vec<_>>(), 70)?,
        u64::MAX
    );
    assert!(to_target(&[0x80, 1], 6).is_err());
    assert!(to_target(&[0x80], 32).is_err());
    assert!(to_target(&[1], -1).is_err());
    assert!(to_target(&[], 64).is_err());
    let mut enc = Encoder::new();
    const LIMIT: u64 = 999_999_999_999_999;
    enc.js_add_long(-(LIMIT as i64))?;
    for n in [
        LIMIT + 1,
        i64::MAX as u64,
        1 << 63,
        u64::MAX - LIMIT,
        u64::MAX - LIMIT + 1,
        u64::MAX - 1,
        u64::MAX,
    ] {
        assert!(enc.js_add_ulong(n).is_err());
        assert!(enc.js_add_ulong_net8(n).is_err());
    }
    enc.js_add_ulong_net8(LIMIT)?.add(u64::MAX)?;
    let bytes = enc.encode();
    let mut reader = Decoder::new(&bytes);
    assert_eq!(reader.js_get_long()?, -(LIMIT as i64));
    assert_eq!(reader.js_get_long()?, LIMIT as i64);
    assert_eq!(reader.get::<u64>()?, u64::MAX);
    assert_eq!(reader.remaining(), 0);
    // The historical JS encoding of ulong.MaxValue was indistinguishable from -1.
    assert_eq!(Decoder::new(&[1]).js_get_long()?, -1);
    Ok(())
}

#[test]
fn visitor_distinguishes_null_and_rewinds_failed_nested_reads() -> Result<()> {
    let mut enc = Encoder::new();
    enc.add_collection(None::<[u8; 0]>, |_, _| Ok(()))?
        .add_collection(Some(0..0), |_, _| Ok(()))?
        .add_collection(Some([2, 170, 17000]), |w, n| {
            w.add_collection(Some(0..n), |inner, i| {
                inner.add(i as u8)?;
                Ok(())
            })?;
            Ok(())
        })?
        .add(-1i16)?;
    let bytes = enc.encode();
    let mut d = Decoder::new(&bytes);
    assert!(!d.visit_collection(false, |_| panic!())?);
    assert!(d.visit_collection(false, |_| panic!())?);
    assert!(!d.check_null()?);
    let remaining = d.remaining();
    assert!(d.visit_collection(true, |_| Ok(())).is_err());
    assert!(
        d.visit_collection(true, |v| {
            v.get::<u8>()?;
            Err(std::io::Error::other("stop"))
        })
        .is_err()
    );
    assert_eq!(d.remaining(), remaining);
    let mut counts = vec![];
    assert!(d.visit_collection(true, |inner| {
        let mut n = 0;
        inner.visit_collection(false, |element| {
            assert_eq!(element.get::<u8>()?, n as u8);
            n += 1;
            Ok(())
        })?;
        counts.push(n);
        Ok(())
    })?);
    assert_eq!(counts, [2, 170, 17000]);
    assert_eq!(d.get::<i16>()?, -1);
    assert_eq!(d.remaining(), 0);
    Ok(())
}

#[test]
fn decimal_bits_preserve_sign_and_validate_the_flags() -> Result<()> {
    for scale in 0..=28 {
        for sign in [0, 1u32 << 31] {
            let bits = DecimalBits([0, 0, 0, sign | (scale << 16)]);
            let mut enc = Encoder::new();
            enc.add(bits)?.add(Some(bits))?.js_add_decimal_bits(bits)?;
            let bytes = enc.encode();
            let mut dec = Decoder::new(&bytes);
            assert_eq!(dec.get::<DecimalBits>()?, bits);
            assert_eq!(dec.get::<Option<DecimalBits>>()?, Some(bits));
            assert_eq!(dec.js_get_double()?.to_bits(), (sign as u64) << 32);
            assert_eq!(dec.remaining(), 0);
        }
    }
    for flags in [1, 29 << 16, 1 << 24] {
        let mut enc = Encoder::new();
        let invalid = DecimalBits([0, 0, 0, flags]);
        assert!(enc.add(invalid).is_err());
        assert!(enc.js_add_decimal_bits(invalid).is_err());
        assert!(enc.encode().is_empty());
    }
    Ok(())
}

#[test]
fn clr_char_nullable_and_binary_prefix_are_one_utf16_unit() -> Result<()> {
    for value in 0..=u16::MAX {
        let c = Utf16Unit(value);
        let mut encoded = Encoder::new();
        encoded.add(c)?.add(Some(c))?.add(None::<Utf16Unit>)?;
        let bytes = encoded.encode();
        let scalar = char::from_u32(u32::from(value)).unwrap_or('\u{fffd}');
        let expected = scalar.encode_utf8(&mut [0u8; 4]).as_bytes().to_vec();
        let mut field = vec![0, expected.len() as u8];
        field.extend(expected);
        assert_eq!(bytes, [field.as_slice(), &[0], &field, &[1]].concat());
        let mut d = Decoder::new(&bytes);
        let result = Utf16Unit(scalar as u16);
        assert_eq!(d.get::<Utf16Unit>()?, result);
        assert_eq!(d.get::<Option<Utf16Unit>>()?, Some(result));
        assert_eq!(d.get::<Option<Utf16Unit>>()?, None);
        assert_eq!(d.remaining(), 0);
    }
    let mut enc = Encoder::new();
    enc.add("🐝")?.add("qr")?.add("")?.add('€')?;
    let data = enc.encode();
    let mut d = Decoder::new(&data);
    assert!(d.get::<char>().is_err());
    assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xd83d));
    assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(113));
    assert!(d.get::<Utf16Unit>().is_err());
    assert_eq!(d.get_string_net8()?, Some(String::new()));
    assert_eq!(d.get::<char>()?, '€');
    assert_eq!(d.remaining(), 0);
    Ok(())
}

#[test]
fn js_utf16_preserves_every_unit_and_allows_retrying_failed_string_reads() -> Result<()> {
    let mut e = Encoder::new();
    e.js_add_utf16(0..=u16::MAX)?
        .js_add_utf16([])?
        .js_add_string("🐝")?;
    e.add_collection(Some([65536i64, -1, -65537]), |d, x| {
        d.js_add_long(x)?;
        Ok(())
    })?;
    e.add(None::<String>)?.add(42i32)?;
    let wire = e.encode();
    let mut d = Decoder::new(&wire);
    assert!(d.js_get_string().is_err());
    assert_eq!(d.remaining(), wire.len());
    assert!(d.js_get_utf16()?.unwrap().into_iter().eq(0..=u16::MAX));
    assert_eq!(d.js_get_utf16()?, Some(Vec::new()));
    assert_eq!(d.js_get_utf16()?, Some(vec![0xd83d, 0xdc1d]));
    assert!(d.js_get_string().is_err());
    assert_eq!(d.js_get_utf16()?, Some(vec![0, 0xffff, 0xffff]));
    assert_eq!(d.js_get_utf16()?, None);
    assert_eq!(d.get::<i32>()?, 42);
    assert_eq!(d.remaining(), 0);
    for input in [&[0, 1, 128][..], &[0, 5, 0], &[0, 128], &[2], &[]] {
        let mut d = Decoder::new(input);
        assert!(d.js_get_utf16().is_err());
        assert_eq!(d.remaining(), input.len());
    }
    Ok(())
}

#[test]
fn net8_utf8_fallback_accepts_invalid_bytes_but_rejects_bad_framing() -> Result<()> {
    let mut d = Decoder::new(&[0, 3, 0xed, 0xa0, 0x80, 1, 2, 0, 1, 0xff]);
    assert!(d.get::<String>().is_err());
    assert_eq!(d.get_string_net8()?.as_deref(), Some("���"));
    assert_eq!(d.get_string_net8()?, None);
    assert_eq!(d.get_string_net8()?.as_deref(), Some(""));
    assert_eq!(d.get::<Utf16Unit>()?, Utf16Unit(0xfffd));
    assert_eq!(d.remaining(), 0);
    for input in [&[0, 4, 0xff][..], &[0, 128], &[3], &[]] {
        let mut d = Decoder::new(input);
        assert!(d.get_string_net8().is_err());
        assert!(d.get::<Utf16Unit>().is_err());
        assert_eq!(d.remaining(), input.len());
    }
    Ok(())
}

#[test]
fn legacy_octet_consumers_skip_the_rotated_prefix_only() -> Result<()> {
    for (n, skipped) in [
        (0, 0),
        (1, 0),
        (127, 0),
        (128, 1),
        (129, 1),
        (16383, 1),
        (16384, 2),
        (16385, 2),
        (2097152, 3),
    ] {
        let items: Vec<_> = (0..n).map(|i| (i + 11) as u8).collect();
        let mut e = Encoder::new();
        e.add_collection(Some(&items), |e, v| {
            e.add(v)?;
            Ok(())
        })?
        .add(4321)?
        .add_collection(None::<Vec<u8>>, |_, _| unreachable!())?;
        let wire = e.encode();
        let mut d = Decoder::new(&wire);
        let read = d.get_collection(|d| d.get::<u8>())?.unwrap();
        assert_eq!(read, items);
        assert_eq!(d.get::<i32>()?, 4321);
        assert_eq!(d.get_octet_collection_net8(false)?, None);
        for checked in [false, true] {
            let mut d = Decoder::new(&wire);
            if checked {
                assert!(!d.check_null()?);
            }
            assert_eq!(
                d.get_octet_collection_net8(checked)?,
                Some(&items[skipped..])
            );
            assert_eq!(d.get::<i32>()?, 4321);
            assert!(d.check_null()?);
            assert_eq!(d.remaining(), 0);
        }
    }
    for bad in [
        &[][..],
        &[0],
        &[0, 128],
        &[0, 128, 1, 1],
        &[0, 128, 128, 0],
        &[2],
    ] {
        let mut d = Decoder::new(bad);
        assert!(d.get_octet_collection_net8(false).is_err());
        assert_eq!(d.remaining(), bad.len());
    }
    Ok(())
}

#[test]
fn bool_defaults_and_noncanonical_values_match_net8() -> Result<()> {
    for b in 0..=u8::MAX {
        let wire = [b, b, 0, b, 1, 0];
        let mut d = Decoder::new(&wire);
        if b > 1 {
            assert!(d.get::<bool>().is_err());
            assert_eq!(d.remaining(), wire.len());
        }
        assert_eq!(d.get_bool_net8(), b == 1);
        assert_eq!(d.js_get_bool_net8(), b == 1);
        assert_eq!(d.get_nullable_bool_net8()?, Some(b == 1));
        assert_eq!(d.get_nullable_bool_net8()?, None);
        assert!(d.get_nullable_bool_net8().is_err());
        assert_eq!(d.remaining(), 0);
        assert!(!d.get_bool_net8());
        assert!(d.js_get_bool_net8());
        assert_eq!(d.get_nullable_bool_net8()?, None);
        assert!(d.get::<bool>().is_err());
    }
    let mut d = Decoder::new(&[2, 1]);
    assert!(d.get_nullable_bool_net8().is_err());
    assert_eq!(d.remaining(), 1);
    assert!(d.get_bool_net8());
    Ok(())
}

#[test]
fn public_varints_handle_all_byte_widths_and_clr_shift_masks() -> Result<()> {
    use dbreeze::utils::FieldError;
    for shift in 0..64 {
        let bit = 1_u64 << shift;
        for value in [bit - 1, bit, bit + 1, !bit, u64::MAX] {
            let encoded = get_varint_bytes(value);
            let signed = get_signed_varint_bytes(value as i64);
            assert_eq!(to_target_from_array(Some(&encoded), 64)?, value);
            assert_eq!(decode_zig_zag(to_target(&signed, 64)?), value as i64);
            let mut writer = Encoder::new();
            writer.add(value)?.add(value as i64)?;
            assert_eq!(writer.encode(), [encoded, signed].concat());
        }
    }
    assert_eq!(get_varint_bytes(0), [0]);
    assert_eq!(get_signed_varint_bytes(-64), [127]);
    assert_eq!(get_signed_varint_bytes(64), [128, 1]);
    for (bytes, limit, expected) in [
        (None, 64, FieldError::NullReference),
        (Some([].as_slice()), -1, FieldError::Argument),
        (Some([0].as_slice()), -1, FieldError::ArgumentOutOfRange),
        (Some([128].as_slice()), 0, FieldError::Argument),
        (Some([128, 1].as_slice()), 6, FieldError::ArgumentOutOfRange),
    ] {
        let err = to_target_from_array(bytes, limit).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(expected));
    }
    for last in [2, 127, 128, 255] {
        let mut long = [0x80; 11];
        long[9] = last;
        long[10] = 17;
        for limit in [63, 64, 70, i32::MAX] {
            let error = to_target(&long, limit).unwrap_err();
            assert_eq!(
                FieldError::from_io(&error),
                Some(FieldError::ArgumentOutOfRange)
            );
        }
        let mut d = Decoder::new(&long);
        assert!(d.get::<u64>().is_err());
        assert_eq!(d.remaining(), 11);
        assert_eq!(
            FieldError::from_io(&d.get_net8::<u64>().unwrap_err()),
            Some(FieldError::Format)
        );
        assert_eq!(d.get_net8::<u8>()?, 17);
        long[0] = 7;
        assert_eq!(to_target(&long, 64)?, 7);
    }
    Ok(())
}

#[test]
fn proto_lists_distinguish_empty_missing_and_truncated_net8_fields() -> Result<()> {
    use dbreeze::utils::FieldError;
    assert!(decode_list_net8(None)?.is_none());
    assert_eq!(decode_list_net8(Some(&[]))?, Some(vec![]));
    assert!(encode_list_net8(None)?.is_empty());
    let encoded = encode_list_net8(Some(&[None, Some(&[]), Some(&[1, 2])]))?;
    assert_eq!(encoded, [10, 0, 10, 0, 10, 2, 1, 2]);
    assert_eq!(
        decode_list_net8(Some(&encoded))?,
        Some(vec![Some(vec![]), Some(vec![]), Some(vec![1, 2])])
    );
    for malformed in [
        &[99, 0][..],
        &[99, 0, 88, 2, 7],
        &[10, 2, 7],
        &[10, 1],
        &[10, 128],
        &[10, 128, 128, 128, 128, 1],
        &[10, 128, 128, 128, 128, 128, 0],
    ] {
        assert!(decode_list(malformed).is_err());
        let err = decode_list_net8(Some(malformed)).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
    }
    Ok(())
}

#[test]
fn proto_maps_keep_prior_results_on_duplicates_and_truncation() -> Result<()> {
    use dbreeze::utils::FieldError;
    for mode in [Compression::NoCompression, Compression::Gzip] {
        let mut dest = UIntMap::from([(1, Some(vec![1]))]);
        let encoded =
            encode_uint_map_net8(Some(&[(5, None), (1, Some(&[99])), (2, None)]), mode)?.unwrap();
        let err = decode_uint_map_net8(Some(&encoded), Some(&mut dest), mode, 128).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        assert_eq!(dest, UIntMap::from([(1, Some(vec![1])), (5, None)]));
        assert!(decode_uint_map_net8(Some(&encoded), Some(&mut dest), mode, 2).is_err());
        let keys = [
            0,
            127,
            128,
            16383,
            16384,
            2097151,
            2097152,
            268435455,
            268435456,
            1 << 31,
            u32::MAX,
        ];
        let encoded = encode_sets_net8(Some(&[("a", Some(&keys))]), mode)?.unwrap();
        let mut values = SetMap::new();
        decode_sets_net8(Some(&encoded), Some(&mut values), mode, 128)?;
        assert_eq!(values, SetMap::from([("a".to_owned(), keys.into())]));
        let expected = UIntMap::from([
            (0, None),
            (1 << 31, Some(vec![9])),
            (u32::MAX, Some(vec![7])),
        ]);
        let encoded = encode_uint_map(&expected, mode)?.unwrap();
        let mut dest = UIntMap::new();
        decode_uint_map_net8(Some(&encoded), Some(&mut dest), mode, 128)?;
        assert_eq!(dest, expected);
        let data = encode_blobs_net8(
            Some(&[("z", None), ("a", Some(&[None, Some(&[5]), Some(&[])]))]),
            mode,
        )?
        .unwrap();
        let mut dest = NullableBlobMap::new();
        decode_blobs_net8(Some(&data), Some(&mut dest), mode, 128)?;
        assert_eq!(dest["z"], NullableBlobs::new());
        assert_eq!(dest["a"], [Some(vec![]), Some(vec![5]), Some(vec![])]);
    }
    let raw = Compression::NoCompression;
    let mut ints = UIntMap::new();
    let err = decode_uint_map_net8(Some(&[1, 0, 2, 2, 9]), Some(&mut ints), raw, 5).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
    assert_eq!(ints, UIntMap::from([(1, None)]));
    let mut blobs = NullableBlobMap::new();
    let err = decode_blobs_net8(Some(&[1, 0xff, 1, 5, 4]), Some(&mut blobs), raw, 5).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
    assert!(blobs.is_empty());
    decode_blobs_net8(Some(&[1, 0xff, 1, 1, 4]), Some(&mut blobs), raw, 5)?;
    assert_eq!(blobs["�"], [Some(vec![4])]);
    let mut sets = SetMap::new();
    decode_sets_net8(Some(&[0, 2, 3, 3]), Some(&mut sets), raw, 4)?;
    assert_eq!(sets[""], [3].into());
    for invalid in [
        &[128][..],
        &[128; 4],
        &[128, 128, 128, 128, 16],
        &[128, 128, 128, 128, 128, 0],
    ] {
        let wire = [&[0, 1][..], invalid].concat();
        assert!(decode_uint_map(invalid, raw, 128).is_err());
        let err = decode_uint_map_net8(Some(invalid), Some(&mut ints), raw, 128).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
        let err = decode_sets_net8(Some(&wire), Some(&mut SetMap::new()), raw, 128).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
    }
    assert_eq!(
        encode_uint_map_net8(Some(&[(u32::MAX, Some(&[7]))]), raw)?.unwrap(),
        [255, 255, 255, 255, 15, 1, 7]
    );
    for prefix in [1, 255] {
        assert_eq!(dbreeze::data_types::to_index(prefix, &[&0u8])?, [prefix, 0]);
    }
    for prefix in [0, 256, -1] {
        assert!(dbreeze::data_types::to_index(prefix, &[&0u8]).is_err());
    }
    Ok(())
}

#[test]
fn clr_binary_decoder_treats_incomplete_digits_and_noncanonical_tags_as_the_dll() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut null = Net8Decoder::new(None);
    assert_eq!(null.remaining(), None);
    assert_eq!(null.get::<u32>()?, 0);
    assert!(null.check_null()?);
    assert_eq!(null.remaining(), None);
    let mut empty = Net8Decoder::new(Some(&[]));
    assert_eq!(empty.get::<i32>()?, 0);
    assert_eq!(empty.get::<Option<i64>>()?, None);
    assert!(empty.check_null()?);
    let mut truncated = Decoder::new(&[129, 128]);
    assert!(truncated.get::<i32>().is_err());
    assert_eq!(truncated.remaining(), 2);
    assert_eq!(
        FieldError::from_io(&truncated.get_net8::<i32>().unwrap_err()),
        Some(FieldError::Format)
    );
    assert_eq!(truncated.remaining(), 0);
    let mut data = Net8Decoder::new(Some(&[2, 42, 128, 0, 9, 129, 0, 5]));
    assert_eq!(
        FieldError::from_io(&data.get::<Option<i16>>().unwrap_err()),
        Some(FieldError::Format)
    );
    assert_eq!(data.get::<i16>()?, 21);
    assert_eq!(data.get::<Option<u8>>()?, Some(9));
    assert_eq!(data.get::<Option<bool>>()?, None);
    assert_eq!(data.remaining(), Some(1));
    assert!(data.check_null()?);
    for wire in [&[1, 129][..], &[1, 0, 0]] {
        assert_eq!(
            FieldError::from_io(&Decoder::new(wire).get_net8::<DecimalBits>().unwrap_err()),
            Some(FieldError::Format)
        );
    }
    assert_eq!(Decoder::new(&[1]).get_net8::<u16>()?, 1);
    for wire in [&[128, 128, 4, 17][..], &[128, 128, 128, 0, 17]] {
        let mut d = Decoder::new(wire);
        assert_eq!(
            FieldError::from_io(&d.get_ushort_net8().unwrap_err()),
            Some(FieldError::Format)
        );
        assert_eq!(d.get_net8::<u8>()?, 17);
    }
    Ok(())
}

#[test]
fn clr_binary_array_error_preserves_the_payload() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut d = Decoder::new(&[0, 3, 7, 8]);
    assert!(d.get::<Option<Vec<u8>>>().is_err());
    assert_eq!(d.remaining(), 4);
    let err = d.get_net8::<Option<Vec<u8>>>().unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
    assert_eq!(d.get_net8::<u8>()?, 7);
    assert_eq!(d.get_net8::<u8>()?, 8);
    assert_eq!(
        Decoder::new(&[0, 0]).get_net8::<Option<Vec<u8>>>()?,
        Some(Vec::new())
    );
    assert_eq!(
        Decoder::new(&[0, 0, 7]).get_net8::<Option<Vec<u8>>>()?,
        Some(Vec::new())
    );
    assert_eq!(
        Decoder::new(&[0, 4, 240, 159, 144, 157]).get_net8::<Utf16Unit>()?,
        Utf16Unit(0xd83d)
    );
    let err = Decoder::new(&[1]).get_net8::<Guid>().unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));
    assert_eq!(Decoder::new(&[1]).get_net8::<Option<Guid>>()?, None);
    Ok(())
}

#[test]
fn clr_js_cursor_preserves_reader_defaults_and_endian_flags() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut empty = Net8Decoder::new(Some(&[]));
    assert_eq!(empty.js_get_long()?, 0);
    assert_eq!(empty.js_get_double()?.to_bits(), 0);
    assert_eq!(empty.js_get_date()?, DateTime(621_355_968_000_000_000));
    assert!(empty.js_get_bool()?);
    assert_eq!(empty.js_get_utf16()?, None);
    assert_eq!(empty.js_get_byte_array()?, None);
    let mut tag = vec![255];
    tag.extend_from_slice(&(-0.25f64).to_be_bytes());
    assert_eq!(Net8Decoder::new(Some(&tag)).js_get_double()?, -0.25);
    assert!(Decoder::new(&tag).js_get_double().is_err());
    let mut bytes = Net8Decoder::new(Some(&[1, 6, 42, 99]));
    for _ in 0..2 {
        assert_eq!(
            FieldError::from_io(&bytes.js_get_byte_array().unwrap_err()),
            Some(FieldError::Format)
        );
    }
    assert_eq!(bytes.get::<u8>()?, 42);
    assert_eq!(bytes.get::<u8>()?, 99);
    assert!(Net8Decoder::new(Some(&[0])).js_get_utf16().is_err());
    assert_eq!(
        Net8Decoder::new(Some(&[0, 0])).js_get_utf16()?,
        Some(vec![])
    );
    assert!(Net8Decoder::new(Some(&[0, 1, 128])).js_get_utf16().is_err());
    assert!(Net8Decoder::new(Some(&[0, 127])).js_get_utf16().is_err());
    Ok(())
}

#[test]
fn js_utc_offsets_and_date_rounding_boundaries() -> Result<()> {
    use dbreeze::utils::FieldError;
    let mut out = Encoder::new();
    assert!(out.js_add_string_net8(None).is_err());
    assert!(out.js_add_date_with_offset(DateTime(0), 841).is_err());
    out.js_add_date_with_offset(DateTime(621_355_968_000_000_000 + 600_000_000), 1)?
        .js_add_date_with_offset(DateTime(1), 840)?
        .js_add_date(DateTime(3155378975999999999))?
        .js_add_string_net8(Some(&[0xd800, 0, 65]))?;
    let encoded = out.encode();
    let mut d = Net8Decoder::new(Some(&encoded));
    assert_eq!(d.js_get_date()?, DateTime(621_355_968_000_000_000));
    assert_eq!(d.js_get_date()?, DateTime(0));
    assert_eq!(d.js_get_date()?, DateTime(3_155_378_975_999_990_000));
    assert_eq!(d.js_get_utf16()?, Some(vec![0xd800, 0, 65]));
    assert_eq!(d.remaining(), Some(0));
    let legacy = [0x80, 0xF0, 0xFE, 0xA1, 0xFA, 0x9D, 0x73];
    assert_eq!(
        Decoder::new(&legacy).js_get_date()?,
        DateTime(3_155_378_975_999_990_000)
    );
    assert_eq!(
        Net8Decoder::new(Some(&legacy)).js_get_date()?,
        DateTime(3_155_378_975_999_990_000)
    );
    for ms in [
        -62135596800001,
        253402300800001,
        i64::MIN,
        i64::MAX,
        1 << 60,
    ] {
        let mut writer = Encoder::new();
        writer.add(ms)?.js_add_long(7)?;
        let bytes = writer.encode();
        let mut d = Net8Decoder::new(Some(&bytes));
        assert_eq!(
            FieldError::from_io(&d.js_get_date().unwrap_err()),
            Some(FieldError::ArgumentOutOfRange)
        );
        assert_eq!(d.js_get_long()?, 7);
        assert!(Decoder::new(&bytes).js_get_date().is_err());
    }
    Ok(())
}

#[test]
fn nested_net8_writers_share_the_root_and_encode_is_repeatable() -> Result<()> {
    use dbreeze::utils::FieldError;
    struct Example(u32);
    impl Net8Encode for Example {
        fn encode_to(&self, parent: &mut Net8Encoder<'_>) -> Result<()> {
            let mut child = parent.nested()?;
            child.add(self.0)?;
            assert!(child.encode().is_none());
            child.add(7_u8)?;
            Ok(())
        }
    }
    let mut e = Net8Encoder::from_object(Some(&Example(128)))?;
    e.add_object(None)?.add_object(Some(&Example(1)))?;
    let expected = [0, 128, 1, 7, 1, 0, 1, 7];
    let mut first = e.encode().unwrap();
    assert_eq!(first, expected);
    first[0] = 42;
    assert_eq!(e.encode().unwrap(), expected);
    assert_eq!(
        FieldError::from_io(&e.add(99_u8).err().unwrap()),
        Some(FieldError::ObjectDisposed)
    );
    Ok(())
}

#[test]
fn collection_callbacks_retain_nullable_items_and_failure_state() -> Result<()> {
    let mut e = Net8Encoder::new();
    let mut visits = Vec::new();
    e.add_collection(Some([Some("a"), None, Some("")]), |w, x| {
        visits.push(x);
        w.add(x)?;
        Ok(())
    })?;
    assert_eq!(visits, ["a", ""]);
    assert!(
        e.add_collection(Some([Some(8u8), Some(9)]), |w, x| {
            if x == 9 {
                return Err(std::io::Error::other("writer"));
            }
            w.add(x)?;
            Ok(())
        })
        .is_err()
    );
    let bytes = e.encode().unwrap();
    assert_eq!(&bytes, [0, 5, 0, 1, 97, 1, 2, 0, 0, 8].as_slice());
    let mut d = Net8Decoder::new(Some(&bytes));
    assert_eq!(
        d.get_collection(false, |x| x.get::<Option<String>>())?,
        Some(vec![Some("a".into()), None, Some("".into())])
    );
    assert_eq!(d.get_collection(false, |x| x.get::<u8>())?, Some(vec![]));
    assert_eq!(d.get::<u8>()?, 8);
    Ok(())
}

#[test]
fn shifted_collection_mixed_fields_and_bounded_reads() -> Result<()> {
    let mut w = Net8Encoder::new();
    w.add_collection(Some((0..64u32).map(Some)), |w, i| {
        w.add((i + 33) as u8)?.add(i)?;
        Ok(())
    })?
    .add(165u8)?;
    let fields = w.encode().unwrap();
    let correct = Decoder::new(&fields)
        .get_collection(|item| Ok((item.get::<u8>()?, item.get::<u32>()?)))?
        .unwrap();
    assert_eq!(correct[0], (33, 0));
    let mut d = Net8Decoder::new(Some(&fields));
    let pairs = d
        .get_collection(false, |r| Ok((r.get::<u8>()?, r.get::<u32>()?)))?
        .unwrap();
    assert_eq!(pairs, correct);
    assert_eq!(d.get::<u8>()?, 165);

    let mut d = Net8Decoder::new(Some(&fields));
    let mut count = 0;
    d.visit_collection(false, |r| {
        assert_eq!(r.get::<u8>()?, 33 + count);
        assert_eq!(r.get::<u8>()?, count);
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 64);
    assert_eq!(d.get::<u8>()?, 165);
    let mut d = Net8Decoder::new(Some(&fields));
    assert!(d.visit_collection(false, |_| Ok(())).is_err());
    assert!(
        Net8Decoder::new(Some(&[0, 128, 1, 0]))
            .visit_collection(false, |_| Ok(()))
            .is_err()
    );
    Ok(())
}

#[test]
fn date_ticks_round_trip_and_js_rounds_ties_to_even() -> Result<()> {
    let epoch = 621_355_968_000_000_000;
    let last = 3_155_378_975_999_999_999;
    for (ticks, ms) in [
        (0, -62_135_596_800_000_i64),
        (epoch - 15_000, -2),
        (epoch - 5_000, 0),
        (epoch - 1, 0),
        (epoch, 0),
        (epoch + 5_000, 0),
        (epoch + 15_000, 2),
        (last - 9_999, 253_402_300_799_999),
        (last, 253_402_300_799_999),
    ] {
        let mut e = Encoder::new();
        let date = DateTime(ticks);
        e.add(date)?
            .add(Some(date))?
            .add(None::<DateTime>)?
            .js_add_date(date)?
            .js_add_long(7)?;
        let bytes = e.encode();
        let mut d = Net8Decoder::new(Some(&bytes));
        assert_eq!(d.get::<DateTime>()?, date);
        assert_eq!(d.get::<Option<DateTime>>()?, Some(date));
        assert_eq!(d.get::<Option<DateTime>>()?, None);
        assert_eq!(d.js_get_long()?, ms);
        assert_eq!(d.js_get_long()?, 7);
    }
    Ok(())
}

#[test]
fn collection_failures_resume_at_next_field_and_publish_only_complete_items() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::collections::BTreeMap;
    let mut list = vec![99];
    let mut d = Net8Decoder::new(Some(&[0, 2, 1, 2, 7]));
    let err = d.get_list_into(false, &mut list, |_| Ok(1)).unwrap_err();
    assert_eq!(
        FieldError::from_io(&err),
        Some(FieldError::InvalidOperation)
    );
    assert_eq!(list, [99]);
    assert_eq!(d.get::<u8>()?, 7);
    let mut d = Net8Decoder::new(Some(&[0, 2, 1, 2, 7]));
    let err = d
        .visit_collection(false, |_| Err(std::io::Error::other("callback")))
        .unwrap_err();
    assert_eq!(err.to_string(), "callback");
    assert_eq!(d.get::<u8>()?, 7);
    let mut map = BTreeMap::<u8, u8>::new();
    let mut d = Net8Decoder::new(Some(&[0, 3, 1, 2, 3, 7]));
    let err = d
        .get_dictionary_into(false, &mut map, |d| d.get(), |d| d.get())
        .unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
    assert_eq!(map, BTreeMap::from([(1, 2)]));
    assert_eq!(d.get::<u8>()?, 7);
    for wire in [&[0, 1, 128, 7][..], &[0, 3, 0, 2, 1, 7]] {
        let mut d = Net8Decoder::new(Some(wire));
        let err = d
            .visit_collection(false, |item| {
                if wire[1] == 1 {
                    item.get::<u64>()?;
                } else {
                    item.get::<Option<Vec<u8>>>()?;
                }
                Ok(())
            })
            .unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Format));
        assert_eq!(d.get::<u8>()?, 7);
    }
    for wire in [&[0][..], &[0, 128, 0], &[0, 129, 0, 1]] {
        assert!(
            Net8Decoder::new(Some(wire))
                .get_collection(false, |r| r.get::<u8>())
                .is_err()
        );
        assert!(
            Decoder::new(wire)
                .get_collection(|r| r.get::<u8>())
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn nested_prefix_can_contain_an_entire_child_and_part_of_a_raw_block() -> Result<()> {
    // At 2^21 bytes the outer encoder moves three bytes. The first
    // nested frame (marker, size, one byte) is entirely in that prefix.
    let tail = vec![37u8; 1 << 21];
    let mut out = Net8Encoder::new();
    out.add_collection(Some([Some(&[9u8][..]), Some(&tail)]), |outer, data| {
        outer.add_collection(Some([Some(data)]), |inner, bytes| {
            for &b in bytes {
                inner.add(b)?;
            }
            Ok(())
        })?;
        Ok(())
    })?
    .add(77u8)?;
    let bytes = out.encode().unwrap();
    let mut d = Net8Decoder::new(Some(&bytes));
    let mut count = 0;
    d.visit_collection(false, |outer| {
        let expected = if count == 0 {
            &[9u8][..]
        } else {
            tail.as_slice()
        };
        let mut i = 0;
        outer.visit_collection(false, |inner| {
            assert_eq!(inner.get::<u8>()?, expected[i]);
            i += 1;
            Ok(())
        })?;
        assert_eq!(i, expected.len());
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 2);
    assert_eq!(d.get::<u8>()?, 77);

    let mut out = Net8Encoder::new();
    out.add_collection(Some([Some(&[9u8, 8, 7][..]), Some(&tail)]), |w, data| {
        w.add(data)?;
        Ok(())
    })?
    .add(78u8)?;
    let bytes = out.encode().unwrap();
    let mut d = Net8Decoder::new(Some(&bytes));
    let rows = d
        .get_collection(false, |r| r.get::<Option<Vec<u8>>>())?
        .unwrap();
    assert_eq!(rows, [Some(vec![9, 8, 7]), Some(tail)]);
    assert_eq!(d.get::<u8>()?, 78);
    Ok(())
}

#[test]
fn shifted_collection_boundaries_and_nested_prefixes() -> Result<()> {
    for n in [0, 1, 127, 128, 129, 16383, 16384, 16385, 2097151, 2097152] {
        let mut out = Net8Encoder::new();
        out.add_collection(Some((0..n).map(Some)), |w, x| {
            w.add((x % 128) as u32)?;
            Ok(())
        })?
        .add(165u8)?;
        let bytes = out.encode().unwrap();
        let mut strict = Encoder::new();
        strict
            .add_collection(Some(0..n), |w, x| {
                w.add((x % 128) as u32)?;
                Ok(())
            })?
            .add(165u8)?;
        assert_eq!(bytes, strict.encode());
        let mut d = Net8Decoder::new(Some(&bytes));
        let mut i = 0;
        assert!(d.visit_collection(false, |item| {
            assert_eq!(item.get::<u32>()?, (i % 128) as u32);
            i += 1;
            Ok(())
        })?);
        assert_eq!(i, n);
        assert_eq!(d.get::<u8>()?, 165);
    }
    let mut out = Net8Encoder::new();
    out.add_collection(Some([Some(300), Some(16384)]), |outer, n| {
        outer.add_collection(Some((0..n).map(Some)), |inner, i| {
            inner.add((i % 128) as u32)?;
            Ok(())
        })?;
        Ok(())
    })?
    .add(42u8)?;
    let bytes = out.encode().unwrap();
    let mut d = Net8Decoder::new(Some(&bytes));
    let lengths = d.get_collection(false, |outer| {
        Ok(outer
            .get_collection(false, |inner| inner.get::<u32>())?
            .unwrap()
            .len())
    })?;
    assert_eq!(lengths, Some(vec![300, 16384]));
    assert_eq!(d.get::<u8>()?, 42);
    Ok(())
}

#[test]
fn set_dedup_and_dictionary_collision_leave_cursor_after_frame() -> Result<()> {
    use dbreeze::utils::FieldError;
    use std::collections::{BTreeMap, BTreeSet};
    let bytes = [0, 4, 1, 1, 2, 3, 0, 6, 1, 2, 1, 3, 2, 4, 99];
    let mut d = Net8Decoder::new(Some(&bytes));
    let mut set = BTreeSet::from([5u32]);
    assert!(!d.check_null()?);
    assert!(d.get_set_into(true, &mut set, |d| d.get())?);
    assert_eq!(set, BTreeSet::from([1, 2, 3, 5]));
    let mut map = BTreeMap::<u32, u32>::new();
    let error = d
        .get_dictionary_into(false, &mut map, |d| d.get(), |d| d.get())
        .unwrap_err();
    assert_eq!(FieldError::from_io(&error), Some(FieldError::Argument));
    assert_eq!(map, BTreeMap::from([(1, 2)]));
    assert_eq!(d.get::<u8>()?, 99);
    Ok(())
}
