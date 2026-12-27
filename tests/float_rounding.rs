use dbreeze::{
    Encode, Result,
    utils::{FieldError, FromDbBytes},
};

#[test]
fn midpoint_rounding_uses_an_even_last_significant_digit() -> Result<()> {
    for sign in [1.0_f32, -1.0] {
        let even = sign * 1_000_000.0;
        let odd = sign * 1_000_001.0;
        let after = sign * 1_000_002.0;
        let midpoint = even + 0.5 * sign;
        assert_eq!(midpoint.encode()?, even.encode()?);
        assert_eq!(
            f32::from_bits(midpoint.to_bits() + 1).encode()?,
            odd.encode()?
        );
        assert_eq!((odd + 0.5 * sign).encode()?, after.encode()?);
    }
    for sign in [1.0_f64, -1.0] {
        let even = sign * 100_000_000_000_000.0;
        let odd = sign * 100_000_000_000_001.0;
        let after = sign * 100_000_000_000_002.0;
        let midpoint = even + 0.5 * sign;
        assert_eq!(midpoint.encode()?, even.encode()?);
        assert_eq!(
            f64::from_bits(midpoint.to_bits() + 1).encode()?,
            odd.encode()?
        );
        assert_eq!((odd + 0.5 * sign).encode()?, after.encode()?);
    }
    Ok(())
}

#[test]
fn finite_double_endpoints_retain_their_nine_byte_keys() -> Result<()> {
    for (limit, mut bytes) in [
        (
            f64::MAX,
            [0x82, 0x78, 0x06, 0x62, 0xfe, 0x0c, 0xb7, 0xf7, 0xf0],
        ),
        (f64::MIN, [0, 0, 0xf9, 0x9d, 0x01, 0xf3, 0x48, 0x08, 0x0f]),
    ] {
        for delta in 0..4 {
            let original = f64::from_bits(limit.to_bits() - delta);
            assert_eq!(original.encode()?, bytes);
            assert_eq!(f64::from_db_bytes(&bytes)?, limit);
            assert_eq!(
                Option::<f64>::from_db_bytes(&Some(original).encode()?)?,
                Some(limit)
            );
        }
        let next = f64::from_bits(limit.to_bits() - 4).encode()?;
        assert_ne!(next, bytes);
        assert_eq!(f64::from_db_bytes(&next)?.encode()?, next);
        bytes[8] ^= 1;
        let overflow = f64::from_db_bytes(&bytes)?;
        assert!(overflow.is_infinite());
        assert_eq!(overflow.is_sign_negative(), limit.is_sign_negative());
        assert!(overflow.encode().is_err());
    }
    Ok(())
}

#[test]
fn raw_mantissas_and_service_fields_preserve_reference_signs() -> Result<()> {
    assert_eq!(
        f32::from_db_bytes(&[0x53, 0xff, 0xff, 0xff])?.to_bits(),
        (-0.0_f32).to_bits()
    );
    assert_eq!(
        f64::from_db_bytes(&[0, 0, 255, 255, 255, 255, 255, 255, 255])?.to_bits(),
        0
    );
    for marker in 0..=255u8 {
        let mut bytes = [marker, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 1];
        assert_eq!(
            Option::<f64>::from_db_bytes(&bytes)?,
            (marker != 0).then_some(f64::INFINITY)
        );
        // A very small negative nonzero value rounds to negative zero.
        bytes[1..].copy_from_slice(&[0x7f, 0xff, 255, 255, 255, 255, 255, 255, 254]);
        assert_eq!(
            Option::<f64>::from_db_bytes(&bytes)?.map(f64::to_bits),
            (marker != 0).then_some(1 << 63)
        );
    }
    assert!(Option::<f64>::from_db_bytes(&[1; 11])?.is_none());
    assert!(Option::<f32>::from_db_bytes(&[1; 4])?.is_none());
    assert_eq!(
        FieldError::from_io(&f64::from_db_bytes(&[0; 8]).unwrap_err()),
        Some(FieldError::IndexOutOfRange)
    );
    Ok(())
}
