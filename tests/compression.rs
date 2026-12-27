use dbreeze::utils::{gunzip, gzip};

#[test]
fn golden_member_and_optional_header_fields() {
    // Produced with the original 0.13.0 GzEncoder.
    let bytes = [
        0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 4, 255, 0x4b, 0x4e, 0x2c, 0x49, 0x4d, 0xcf, 0x2f, 0xaa, 0x34,
        0x34, 0x54, 0, 0, 0x1d, 0x29, 0xdc, 0x53, 11, 0, 0, 0,
    ];
    assert_eq!(gzip(b"category11 ").unwrap(), bytes);
    let mut extended = bytes[..10].to_vec();
    extended[3] = 4 | 8 | 16;
    extended.extend_from_slice(b"\x03\0abcname\0comment\0");
    extended.extend_from_slice(&bytes[10..]);
    for data in [&bytes[..], &extended] {
        assert_eq!(gunzip(data, 11).unwrap(), b"category11 ");
        assert!(gunzip(data, 10).is_err());
        assert_eq!(
            gunzip(&[data, &bytes].concat(), 100).unwrap(),
            b"category11 "
        );
    }
}

#[test]
fn resets_after_bad_members_and_never_uses_isize_for_allocation() {
    let source = vec![0x42; 256 * 1024];
    let valid = gzip(&source).unwrap();
    let empty = gzip(&[]).unwrap();
    for end in 0..valid.len() {
        assert!(gunzip(&valid[..end], source.len()).is_err());
    }
    for n in [0, 1, 8191, 8192, 8193, source.len() - 1] {
        assert!(gunzip(&valid, n).is_err());
        assert_eq!(gunzip(&valid, source.len()).unwrap(), source);
    }
    for p in (valid.len() - 8..valid.len()).chain([0, 1, 2, 3, 10]) {
        let mut damaged = valid.clone();
        damaged[p] ^= 0xff;
        assert!(gunzip(&damaged, source.len()).is_err());
        assert!(gunzip(&empty, 0).unwrap().is_empty());
    }
    let mut forged = valid;
    let offset = forged.len() - 4;
    forged[offset..].fill(0xff);
    assert!(gunzip(&forged, usize::MAX).is_err());
}

#[test]
fn concurrent_independent_members() {
    std::thread::scope(|scope| {
        for worker in 0..4 {
            scope.spawn(move || {
                for n in [0, 10, 1024, 16384, 8191, 64000, 1] {
                    let bytes = vec![worker; n];
                    let zip = gzip(&bytes).unwrap();
                    assert_eq!(gunzip(&zip, n).unwrap(), bytes);
                }
            });
        }
    })
}

#[test]
fn clr_gzip_distinguishes_null_empty_and_partial_members() -> dbreeze::Result<()> {
    use dbreeze::utils::{
        FieldError,
        compression::{gzip_compress_net8, gzip_decompress, gzip_decompress_net8},
    };
    assert_eq!(
        FieldError::from_io(&gzip_compress_net8(None).unwrap_err()),
        Some(FieldError::NullReference)
    );
    assert_eq!(
        FieldError::from_io(&gzip_decompress_net8(None, 0).unwrap_err()),
        Some(FieldError::ArgumentNull)
    );
    let empty = gzip_compress_net8(Some(&[]))?;
    assert_eq!(gzip_decompress_net8(Some(&empty), 0)?, None);
    let mut member = gzip_compress_net8(Some(b"ABC"))?;
    assert_eq!(
        member,
        [
            31, 139, 8, 0, 0, 0, 0, 0, 0, 10, 115, 116, 114, 6, 0, 72, 3, 131, 163, 3, 0, 0, 0
        ]
    );
    for end in 1..member.len() {
        assert!(gzip_decompress_net8(Some(&member[..end]), 3).is_err());
        let pair = [&member[..], &member[..end]].concat();
        assert!(gzip_decompress(&pair, 6).is_err());
    }
    let tail = [&member[..], b"tail"].concat();
    assert_eq!(gzip_decompress(&tail, 3)?, Some(b"ABC".to_vec()));
    assert!(gzip_decompress(&member[..21], 3).is_err());
    assert!(gunzip(&member[..21], 3).is_err());
    member[15] ^= 1;
    assert!(gzip_decompress_net8(Some(&member), 3).is_err());
    Ok(())
}

#[test]
fn clr_gzip_enforces_the_combined_limit_even_on_short_input() -> dbreeze::Result<()> {
    use dbreeze::utils::compression::{gzip_compress_net8, gzip_decompress_net8};
    for n in [1, 8191, 8192, 8193, 100000, 100001] {
        let plain = vec![42; n];
        let mut data = gzip_compress_net8(Some(&plain))?;
        data.extend(gzip_compress_net8(Some(&[]))?);
        data.extend(gzip_compress_net8(Some(&plain))?);
        assert!(gzip_decompress_net8(Some(&data), n * 2 - 1).is_err());
        assert_eq!(
            gzip_decompress_net8(Some(&data), n * 2)?,
            Some(vec![42; n * 2])
        );
        assert!(gzip_decompress_net8(Some(&data[..data.len() - 1]), n * 2).is_err());
    }
    Ok(())
}

#[test]
fn windows_gzip_block_choices_are_stable_across_resets() -> dbreeze::Result<()> {
    use dbreeze::utils::compression::gzip_compress_net8;
    // Full-member CRCs and sizes from GzipCases on DBreeze.Net8 1.143.2026.1203.
    fn verify(plain: &[u8], size: usize, hash: u32) -> dbreeze::Result<()> {
        let member = gzip_compress_net8(Some(plain))?;
        let mut crc = flate2::Crc::new();
        crc.update(&member);
        assert_eq!((member.len(), crc.sum()), (size, hash));
        assert_eq!(gunzip(&member, plain.len())?, plain);
        Ok(())
    }
    let periodic: Vec<u8> = (0..251u8).cycle().take(200003).collect();
    let mut state = 7981u32;
    let noise: Vec<u8> = (0..200003)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8
        })
        .collect();
    verify(&periodic[..4095], 327, 0x4c8fa799)?;
    verify(&periodic, 1842, 0x6b8acfff)?;
    verify(&noise, 200086, 0xaac5865b)?;
    verify(&[0; 4095], 38, 0x85f63b8a)?;
    verify(&periodic, 1842, 0x6b8acfff)?;
    Ok(())
}

#[test]
fn windows_gzip_parallel_encoders_have_separate_match_tables() {
    std::thread::scope(|scope| {
        for shift in 0..4 {
            scope.spawn(move || {
                use dbreeze::utils::compression::gzip_compress_net8;
                let data: Vec<_> = (0..70000)
                    .map(|i| ((i % 223) as u8).wrapping_shl(shift))
                    .collect();
                let first = gzip_compress_net8(Some(&data)).unwrap();
                assert_eq!(gunzip(&first, data.len()).unwrap(), data);
                let _ = gzip_compress_net8(Some(&[1, 2, 3]));
                assert_eq!(gzip_compress_net8(Some(&data)).unwrap(), first);
            });
        }
    });
}

#[test]
fn public_gzip_resets_after_errors_and_mixed_headers() -> dbreeze::Result<()> {
    use dbreeze::utils::compression::gzip_decompress_net8;

    let plain = vec![b'x'; 65_537];
    let member = gzip(&plain)?;
    let mut named = gzip(b"test")?;
    named[3] = 8; // FNAME
    named.splice(10..10, b"example\0".iter().copied());
    let stream = [&member[..], &named, &member].concat();
    let expected = [&plain[..], b"test", &plain].concat();
    for offset in [10, member.len() - 8, member.len() - 4] {
        let mut bad = member.clone();
        bad[offset] ^= 0xff;
        assert!(gzip_decompress_net8(Some(&bad), plain.len()).is_err());
        assert_eq!(
            gzip_decompress_net8(Some(&stream), expected.len())?.as_deref(),
            Some(expected.as_slice())
        );
        assert!(gzip_decompress_net8(Some(&stream), expected.len() - 1).is_err());
        assert_eq!(
            gzip_decompress_net8(Some(&member), plain.len())?.unwrap(),
            plain
        );
    }
    Ok(())
}

#[test]
fn public_gzip_keeps_independent_streams_on_each_thread() {
    std::thread::scope(|scope| {
        for byte in 0..4u8 {
            scope.spawn(move || {
                use dbreeze::utils::compression::gzip_decompress_net8;
                let data = vec![byte; 32_769];
                let member = gzip(&data).unwrap();
                for _ in 0..8 {
                    assert!(gzip_decompress_net8(Some(&member), 8192).is_err());
                    let decoded = gzip_decompress_net8(Some(&member), data.len()).unwrap();
                    assert_eq!(decoded.as_deref(), Some(data.as_slice()));
                }
            });
        }
    });
}
