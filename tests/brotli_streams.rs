use dbreeze::{
    Result,
    utils::{
        BrotliFileMode, CancellationToken, CompressionBrotli as B, CompressionLevel::*, FieldError,
    },
};
use std::{
    fs,
    future::Future,
    io::{self, Cursor, Read},
    path::PathBuf,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread,
};
struct Signal(thread::Thread);
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.0.unpark()
    }
}
fn wait<T>(operation: impl Future<Output = T>) -> T {
    let waker = Waker::from(Arc::new(Signal(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(operation);
    loop {
        if let Poll::Ready(value) = f.as_mut().poll(&mut cx) {
            return value;
        }
        thread::park();
    }
}
fn root() -> Result<PathBuf> {
    let d = PathBuf::from(".artifacts/test").join(format!(
        "br-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&d)?;
    Ok(d)
}

#[test]
fn rejects_partial_invalid_and_oversized_streams() -> Result<()> {
    let raw = "Hello Rust Москва 東京".repeat(12000);
    let packed = B::compress_bytes(raw.as_bytes(), Optimal)?;
    assert!(B::decompress_bytes(&packed, raw.len() - 1).is_err());
    assert!(B::decompress_bytes(&[255; 12], 100).is_err());
    assert!(B::decompress_bytes(&[], 100).is_err());
    assert!(B::decompress_bytes(&packed[..packed.len() - 1], raw.len()).is_err());
    assert_eq!(B::decompress_bytes(&packed, raw.len())?, raw.as_bytes());
    assert_eq!(
        B::decompress_bytes(&B::compress_bytes(&[], Optimal)?, 0)?,
        b""
    );
    Ok(())
}
#[test]
fn asynchronous_bytes_streams_and_files() -> Result<()> {
    let input = vec![42u8; 75000];
    let packed = wait(B::compress_bytes_async(
        input.clone(),
        Fastest,
        Default::default(),
    ))?;
    let decoded = wait(B::decompress_bytes_async(
        packed,
        input.len(),
        Default::default(),
    ))?;
    assert_eq!(decoded, input);
    let out = wait(B::compress_stream_async(
        Cursor::new(input.clone()),
        Vec::new(),
        NoCompression,
        Default::default(),
    ))?;
    let bytes = wait(B::decompress_stream_async(
        Cursor::new(out),
        Vec::new(),
        input.len() as u64,
        Default::default(),
    ))?;
    assert_eq!(bytes, input);
    let d = root()?;
    let raw = d.join("raw");
    let file = d.join("packed");
    let copy = d.join("result");
    fs::write(&raw, &input)?;
    assert!(B::compress_file(&raw, &raw, Optimal).is_err());
    assert_eq!(fs::read(&raw)?, input);
    wait(B::compress_file_async(
        &raw,
        &file,
        Optimal,
        Default::default(),
    ))?;
    assert_eq!(
        wait(B::decompress_file_async(
            &file,
            &copy,
            75000,
            Default::default()
        ))?,
        75000
    );
    assert_eq!(fs::read(copy)?, input);
    Ok(())
}
struct CancelReader(CancellationToken);
impl Read for CancelReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.cancel();
        buf.fill(1);
        Ok(buf.len())
    }
}
#[test]
fn cancellation_before_open_and_between_reads() -> Result<()> {
    let d = root()?;
    let out = d.join("out");
    fs::write(&out, b"retained")?;
    let token = CancellationToken::default();
    token.cancel();
    let err = wait(B::compress_file_async(
        d.join("absent"),
        &out,
        Optimal,
        token.clone(),
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read(out)?, b"retained");
    let token = CancellationToken::default();
    let err = wait(B::compress_stream_async(
        CancelReader(token.clone()),
        Vec::new(),
        Optimal,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    Ok(())
}
#[test]
fn compression_accepts_read_only_input() -> Result<()> {
    let d = root()?;
    let raw = d.join("readonly");
    let file = d.join("out");
    fs::write(&raw, b"bytes")?;
    let original = raw.metadata()?.permissions();
    let mut permissions = original.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&raw, permissions)?;
    let result = B::compress_file(&raw, &file, Optimal);
    fs::set_permissions(&raw, original)?;
    result?;
    assert_eq!(B::decompress_bytes(&fs::read(file)?, 5)?, b"bytes");
    Ok(())
}

#[test]
fn net8_rejects_an_incomplete_stream_even_when_all_output_is_available() -> Result<()> {
    // .NET 8 Fastest, 65537 copies of X, last byte removed.
    let fragment = [
        0x2b, 0x00, 0x80, 0x00, 0x00, 0x02, 0x8b, 0x0d, 0xe0, 0xc0, 0x35, 0x9c, 0xd4, 0x66, 0x03,
        0xb8, 0x00, 0x87, 0x65, 0xdc, 0x7b, 0x00,
    ];
    assert!(B::decompress_bytes(&fragment, 65537).is_err());
    assert!(B::decompress_bytes_net8(Some(&fragment), 65537).is_err());
    assert!(B::decompress_bytes_net8(Some(&fragment), 65536).is_err());
    assert_eq!(B::decompress_bytes_net8(Some(&[]), 0)?, b"");
    Ok(())
}

#[test]
fn net8_streams_release_one_handle_on_completion_or_failure() -> Result<()> {
    let mut src = Some(Cursor::new(b"abc"));
    let mut dst = Some(Vec::new());
    assert!(B::compress_stream_net8(&mut src, &mut dst, -1).is_err());
    assert!(src.is_some() && dst.is_some());
    B::compress_stream_net8(&mut src, &mut dst, 1)?;
    assert!(src.is_some() && dst.is_none());
    let mut src = Some(Cursor::new(B::compress_bytes_net8(Some(b"abc"), 1)?));
    let mut dst = Some(Vec::new());
    assert_eq!(B::decompress_stream_net8(&mut src, &mut dst, 3)?, 3);
    assert!(src.is_none());
    assert_eq!(dst.as_deref(), Some(b"abc".as_slice()));
    let mut src = Some(Cursor::new(vec![255; 8]));
    assert!(
        wait(B::decompress_stream_async_net8(
            &mut src,
            &mut dst,
            100,
            Default::default()
        ))
        .is_err()
    );
    assert!(src.is_none() && dst.is_some());
    let token = CancellationToken::default();
    let mut src = Some(CancelReader(token.clone()));
    let err = wait(B::decompress_stream_async_net8(
        &mut src, &mut dst, 100, token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(src.is_none() && dst.is_some());
    Ok(())
}

#[test]
fn net8_checks_source_then_level_then_cancellation_before_the_destination() -> Result<()> {
    let dir = root()?;
    let src = dir.join("Данные-東京");
    let dst = dir.join("result");
    fs::write(&src, b"ABC")?;
    let token = CancellationToken::default();
    token.cancel();

    let err = wait(B::compress_file_async_net8(
        Some(dir.join("missing")),
        None,
        -1,
        token.clone(),
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    let err = wait(B::decompress_file_async_net8(
        Some(src.clone()),
        Some(dir.join("missing").join("target")),
        123,
        token.clone(),
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    let err = B::decompress_file_net8(None, Some(&dst), 123).unwrap_err();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::ArgumentNull));

    for invalid in [PathBuf::new(), dir.join("name\0suffix")] {
        for err in [
            B::compress_file_net8(Some(&invalid), None, 0).unwrap_err(),
            B::decompress_file_net8(Some(&src), Some(&invalid), 123).unwrap_err(),
            wait(B::compress_file_async_net8(
                Some(src.clone()),
                Some(invalid.clone()),
                -1,
                token.clone(),
            ))
            .unwrap_err(),
        ] {
            assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        }
        let err = wait(B::compress_file_async_net8(
            Some(src.clone()),
            Some(invalid),
            0,
            token.clone(),
        ))
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }
    assert!(!dst.try_exists()?);
    assert_eq!(fs::read(src)?, b"ABC");
    Ok(())
}

#[test]
fn net8_cancelled_operations_preserve_files_and_do_not_create_them() -> Result<()> {
    let dir = root()?;
    let src = dir.join("src");
    let dst = dir.join("native");
    fs::write(&src, b"ABC")?;
    let token = CancellationToken::default();
    token.cancel();
    let err = wait(B::compress_file_async(&src, &dst, Optimal, token.clone())).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(!dst.try_exists()?);

    for level in 0..=4 {
        let path = dir.join(format!("level-{level}"));
        let run = || {
            wait(B::compress_file_async_net8(
                Some(src.clone()),
                Some(path.clone()),
                level,
                token.clone(),
            ))
            .unwrap_err()
        };
        let err = run();
        if level == 4 {
            assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        } else {
            assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        }
        assert!(!path.try_exists()?);
        fs::write(&path, b"retain")?;
        assert_eq!(run().kind(), err.kind());
        assert_eq!(fs::read(path)?, b"retain");
    }
    let err = wait(B::decompress_file_async_net8(
        Some(src.clone()),
        Some(dst.clone()),
        1,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(!dst.try_exists()?);
    assert_eq!(fs::read(src)?, b"ABC");
    Ok(())
}

#[test]
fn net8_file_decoder_honors_limits_and_rejects_an_alias() -> Result<()> {
    let dir = root()?;
    let src = dir.join("packed");
    let dst = dir.join("unpacked");
    let data = vec![45u8; 131_089];
    let encoded = B::compress_bytes(&data, Optimal)?;
    fs::write(&src, &encoded)?;
    assert!(B::decompress_file_net8(Some(&src), Some(&src), 100).is_err());
    assert_eq!(fs::read(&src)?, encoded);
    assert!(B::decompress_file_net8(Some(&src), Some(&dst), 65_536).is_err());
    assert!(!dst.try_exists()?);
    fs::write(&dst, b"preserve")?;
    assert!(B::decompress_file_net8(Some(&src), Some(&dst), 65_536).is_err());
    assert_eq!(fs::read(&dst)?, b"preserve");
    let len = data.len() as u64;
    assert_eq!(B::decompress_file_net8(Some(&src), Some(&dst), len)?, len);
    assert_eq!(fs::read(dst)?, data);
    Ok(())
}

#[test]
fn staged_files_publish_complete_data_and_preserve_the_old_file_after_a_late_error() -> Result<()> {
    let dir = root()?;
    let src = dir.join("input");
    let packed = dir.join("packed");
    let dst = dir.join("output");
    let data = mixed_boundary_bytes(1_572_865);
    fs::write(&src, &data)?;
    let token = CancellationToken::default();
    wait(B::compress_file_async_net8(
        Some(src.clone()),
        Some(packed.clone()),
        1,
        token.clone(),
    ))?;
    let encoded = fs::read(&packed)?;
    fs::write(&dst, vec![7; data.len() + 1])?;
    let len = data.len() as u64;
    assert_eq!(
        wait(B::decompress_file_async_net8(
            Some(packed.clone()),
            Some(dst.clone()),
            len,
            token
        ))?,
        len
    );
    assert_eq!(fs::read(&dst)?, data);
    fs::write(&dst, b"previous")?;
    fs::write(&packed, &encoded[..encoded.len() - 1])?;
    assert!(B::decompress_file_net8(Some(&packed), Some(&dst), len).is_err());
    assert_eq!(fs::read(&dst)?, b"previous");
    assert!(B::decompress_file(&packed, &dst, len).is_err());
    assert_eq!(fs::read(&dst)?, b"previous");
    assert_eq!(fs::read_dir(dir)?.count(), 3);
    Ok(())
}

#[test]
fn staged_publication_keeps_hard_links_and_rejects_input_aliases() -> Result<()> {
    let dir = root()?;
    let src = dir.join("input");
    let dst = dir.join("output");
    let alias = dir.join("link");
    fs::write(&src, B::compress_bytes(b"output", Fastest)?)?;
    fs::write(&dst, b"previous")?;
    if let Err(e) = fs::hard_link(&dst, &alias) {
        if matches!(
            e.kind(),
            io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
        ) {
            eprintln!("SKIP hard links ({e})");
            return Ok(());
        }
        return Err(e);
    }
    B::decompress_file_net8(Some(&src), Some(&alias), 6)?;
    assert_eq!(fs::read(&dst)?, b"output");
    assert!(
        wait(B::compress_file_async_net8(
            Some(dst.clone()),
            Some(alias.clone()),
            1,
            CancellationToken::default()
        ))
        .is_err()
    );
    assert_eq!(fs::read(&alias)?, b"output");
    eprintln!("PASS staged hard links");
    Ok(())
}

#[test]
fn explicit_create_matches_the_order_of_level_and_cancellation() -> Result<()> {
    use BrotliFileMode::{Create, PreserveOnEarlyError};
    assert_eq!(BrotliFileMode::default(), PreserveOnEarlyError);
    let dir = root()?;
    let src = dir.join("source");
    let dst = dir.join("destination");
    let sentinel = b"existing contents";
    fs::write(&src, b"ABC")?;
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    for mode in [PreserveOnEarlyError, Create] {
        let expected = if mode == Create {
            &[][..]
        } else {
            sentinel.as_slice()
        };
        fs::write(&dst, sentinel)?;
        let err =
            B::compress_file_with_mode_net8(Some(&src), Some(&dst), i32::MIN, mode).unwrap_err();
        assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
        assert_eq!(fs::read(&dst)?, expected);
        for level in [-1, 0, 1, 2, 3, 4, i32::MAX] {
            fs::write(&dst, sentinel)?;
            let err = wait(B::compress_file_async_with_mode_net8(
                Some(src.clone()),
                Some(dst.clone()),
                level,
                cancelled.clone(),
                mode,
            ))
            .unwrap_err();
            if (0..=3).contains(&level) {
                assert_eq!(err.kind(), io::ErrorKind::Interrupted);
                assert_eq!(
                    fs::read(&dst)?,
                    if mode == Create {
                        &[0x3b][..]
                    } else {
                        sentinel.as_slice()
                    }
                );
            } else {
                assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
                assert_eq!(fs::read(&dst)?, expected);
            }
        }
        fs::write(&dst, sentinel)?;
        let error = wait(B::decompress_file_async_with_mode_net8(
            Some(src.clone()),
            Some(dst.clone()),
            0,
            cancelled.clone(),
            mode,
        ))
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read(&dst)?, expected);
        assert_eq!(fs::read(&src)?, b"ABC");
    }
    Ok(())
}

#[test]
fn explicit_create_rejects_aliases_before_touching_either_file() -> Result<()> {
    let dir = root()?;
    let src = dir.join("src");
    let dst = dir.join("dst");
    let mode = BrotliFileMode::Create;
    fs::write(&src, b"source")?;
    fs::write(&dst, b"destination")?;
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    let err = wait(B::decompress_file_async_with_mode_net8(
        Some(dir.join("missing")),
        Some(dst.clone()),
        0,
        cancelled.clone(),
        mode,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(fs::read(&dst)?, b"destination");
    let link = dir.join("alias");
    let mut aliases = vec![src.clone(), dir.join(".").join("src")];
    match fs::hard_link(&src, &link) {
        Ok(()) => aliases.push(link),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
            ) => {}
        Err(e) => return Err(e),
    }
    for alias in aliases {
        assert!(B::compress_file_with_mode_net8(Some(&src), Some(&alias), 0, mode).is_err());
        let err = wait(B::decompress_file_async_with_mode_net8(
            Some(src.clone()),
            Some(alias.clone()),
            64,
            cancelled.clone(),
            mode,
        ))
        .unwrap_err();
        assert_ne!(err.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read(alias)?, b"source");
        assert_eq!(fs::read(&src)?, b"source");
    }
    Ok(())
}

#[test]
fn explicit_create_uses_the_decoder_limit_and_releases_handles() -> Result<()> {
    let dir = root()?;
    let src = dir.join("данные");
    let encoded = dir.join("данные.br");
    let dst = dir.join("結果");
    let original = vec![123u8; 131_089];
    fs::write(&src, &original)?;
    fs::write(&encoded, b"replace")?;
    let mode = BrotliFileMode::Create;
    let len = wait(B::compress_file_async_with_mode_net8(
        Some(src.clone()),
        Some(encoded.clone()),
        0,
        CancellationToken::default(),
        mode,
    ))?;
    assert_eq!(len, fs::metadata(&encoded)?.len());
    let decode = |limit| {
        wait(B::decompress_file_async_with_mode_net8(
            Some(encoded.clone()),
            Some(dst.clone()),
            limit,
            CancellationToken::default(),
            mode,
        ))
    };
    fs::write(&dst, b"replace")?;
    assert!(decode(65536).is_err());
    let partial = fs::read(&dst)?;
    assert!(partial.len() <= 65536 && original.starts_with(&partial));
    assert_eq!(decode(original.len() as u64)?, original.len() as u64);
    assert_eq!(fs::read(&dst)?, original);
    assert_eq!(fs::read(&src)?, original);
    Ok(())
}

#[test]
fn net8_file_validation_keeps_the_existing_target_intact() -> Result<()> {
    let dir = root()?;
    let src = dir.join("input");
    let dst = dir.join("result");
    fs::write(&src, b"ABC")?;
    fs::write(&dst, b"keep me")?;
    assert!(B::compress_file_net8(Some(&src), Some(&dst), 4).is_err());
    assert_eq!(fs::read(&dst)?, b"keep me");
    let token = CancellationToken::default();
    token.cancel();
    for err in [
        wait(B::compress_file_async_net8(
            Some(src.clone()),
            Some(dst.clone()),
            0,
            token.clone(),
        ))
        .unwrap_err(),
        wait(B::decompress_file_async_net8(
            Some(src.clone()),
            Some(dst.clone()),
            12,
            token,
        ))
        .unwrap_err(),
    ] {
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }
    assert_eq!(fs::read(&dst)?, b"keep me");
    assert!(B::compress_file_net8(Some(&src), Some(&src), 0).is_err());
    assert_eq!(fs::read(src)?, b"ABC");
    Ok(())
}

#[test]
fn clr_memory_stream_uses_the_remaining_bytes_and_preserves_input_on_cancel() -> Result<()> {
    let data = vec![42u8; 131089];
    let mut source = Some(Cursor::new(&data));
    source.as_mut().unwrap().set_position(10);
    let count = B::compress_memory_stream_net8(&mut source, &mut Some(Vec::new()), 1)?;
    assert_eq!(
        count as usize,
        B::compress_bytes_net8(Some(&data[10..]), 1)?.len()
    );
    assert_eq!(source.unwrap().position(), data.len() as u64);
    let mut source = Some(Cursor::new(data));
    source.as_mut().unwrap().set_position(300000);
    let token = CancellationToken::default();
    token.cancel();
    let mut destination = Some(Vec::new());
    let err = wait(B::compress_memory_stream_async_net8(
        &mut source,
        &mut destination,
        0,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(destination.is_none());
    assert_eq!(source.as_ref().unwrap().position(), 300000);
    let written = wait(B::compress_memory_stream_async_net8(
        &mut source,
        &mut Some(Vec::new()),
        0,
        Default::default(),
    ))?;
    assert_eq!(
        written as usize,
        B::compress_bytes_net8(Some(&[]), 0)?.len()
    );
    assert_eq!(source.unwrap().position(), 300000);
    Ok(())
}

#[test]
fn compression_reports_zero_writes_and_rejects_bad_read_counts() {
    struct Stalled;
    impl io::Write for Stalled {
        fn write(&mut self, _: &[u8]) -> Result<usize> {
            Ok(0)
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    struct Invalid;
    impl Read for Invalid {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            Ok(buf.len() + 1)
        }
    }
    let mut destination = Some(Stalled);
    let mut source = Some(Cursor::new(vec![b'x'; 131072]));
    let error = B::compress_stream_net8(&mut source, &mut destination, 1).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WriteZero);
    assert!(source.is_some() && destination.is_none());
    assert!(B::compress_stream(&mut Invalid, &mut Vec::new(), Optimal).is_err());
}

#[test]
fn cancel_during_an_interrupted_write_does_not_retry_the_sink() -> Result<()> {
    struct Interrupt(CancellationToken);
    impl io::Write for Interrupt {
        fn write(&mut self, _: &[u8]) -> Result<usize> {
            assert!(!self.0.is_cancelled(), "writer retried after cancellation");
            self.0.cancel();
            Err(io::ErrorKind::Interrupted.into())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    let token = CancellationToken::default();
    let mut source = Some(Cursor::new(vec![b'x'; 131072]));
    let mut dst = Some(Interrupt(token.clone()));
    let err = wait(B::compress_stream_async_net8(
        &mut source,
        &mut dst,
        1,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(source.is_some() && dst.is_none());
    let token = CancellationToken::default();
    let mut source = Some(Cursor::new(vec![b'x'; 131072]));
    let mut dst = Some(Interrupt(token.clone()));
    let err = wait(B::compress_memory_stream_async_net8(
        &mut source,
        &mut dst,
        1,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(source.is_some() && dst.is_none());
    let packed = B::compress_bytes_net8(Some(&[1, 2, 3]), 1)?;
    let token = CancellationToken::default();
    let mut source = Some(Cursor::new(packed));
    let mut dst = Some(Interrupt(token.clone()));
    let err = wait(B::decompress_stream_async_net8(
        &mut source,
        &mut dst,
        100,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(source.is_none() && dst.is_some());
    Ok(())
}

fn mixed_boundary_bytes(len: usize) -> Vec<u8> {
    let mut v = 135790246u32;
    (0..len)
        .map(|i| {
            v = v.wrapping_mul(1664525).wrapping_add(1013904223);
            (v >> 24) as u8 & if i / 8192 % 2 == 0 { 1 } else { 15 }
        })
        .collect()
}

fn smallest_checks_reference(data: &[u8], len: usize, hash: u32) -> Result<()> {
    let packed = B::compress_bytes(data, SmallestSize)?;
    assert_eq!(
        packed.len(),
        len,
        "compressed size for {} bytes",
        data.len()
    );
    let mut crc = flate2::Crc::new();
    crc.update(&packed);
    assert_eq!(crc.sum(), hash, "CRC for {} bytes", data.len());
    assert_eq!(B::decompress_bytes(&packed, data.len())?, data);
    Ok(())
}

#[test]
fn smallest_matches_the_reference_across_literal_contexts() -> Result<()> {
    // Compressed lengths and CRC32 from DBreeze.Net8 BrotliCases.
    let bytes: Vec<_> = (0..=262_144u64)
        .map(|i| ((i * i / 8) ^ i ^ (i >> 8)) as u8)
        .collect();
    for (n, len, hash) in [
        (543, 547, 0x11b6a3da),
        (544, 548, 0x6c6ab07a),
        (545, 549, 0x6914c69c),
        (4096, 3945, 0xa96326dd),
        (65536, 65540, 0xaab9e3c3),
        (65537, 65542, 0x79a08454),
        (131089, 61369, 0x206851de),
        (262143, 61369, 0x63c3ef2d),
        (262144, 61369, 0x6308cbf7),
        (262145, 61369, 0x4b1fd246),
    ] {
        smallest_checks_reference(&bytes[..n], len, hash)?;
    }
    Ok(())
}

#[test]
fn smallest_shifts_the_first_literal_and_the_context_candidates() -> Result<()> {
    // All four slices begin with 65,536 literals. A common match length
    // does not imply the same literal partition or a common context map.
    let bytes: Vec<_> = (0..131_089u64)
        .map(|i| ((i * i / 8) ^ i ^ (i >> 8)) as u8)
        .collect();
    for (offset, len, crc) in [
        (1, 60585, 0xd08c9f24),
        (17, 60537, 0xe48554af),
        (63, 61713, 0x73e64f17),
        (64, 61742, 0xb59a3944),
    ] {
        smallest_checks_reference(&bytes[offset..], len, crc)?;
    }
    Ok(())
}

#[test]
fn smallest_distinguishes_text_from_binary_on_short_streams() -> Result<()> {
    // The UTF-8 ratio is computed over the payload, excluding ring padding.
    smallest_checks_reference(b"xxxxxx", 10, 0xa310450a)?;
    smallest_checks_reference(b"xxxxxxx", 10, 0x4ce238f7)?;
    assert_eq!(B::compress_bytes(&[], SmallestSize)?, [0x3b]);
    Ok(())
}

#[test]
fn smallest_preserves_the_tree_across_input_blocks() -> Result<()> {
    // Sizes and compressed CRC32 from DBreeze.Net8 BrotliCases.
    for (text, n, len, hash) in [
        (
            "один два шёл спал письмо книга мир всё база портирование дом война тест индексы",
            131089,
            11175,
            0xe2421093,
        ),
        (
            "amber frost went soaring bald eagle fog night friends other fox living rain brown open",
            370000,
            47700,
            0xb3595ac5,
        ),
        (
            "夜空 月亮 ☃ 田野 春天 云 秋天 夏天 东 风 数据库 上 下 记录 速度",
            524289,
            65106,
            0x3ae5ee7b,
        ),
    ] {
        smallest_checks_reference(&smallest_text(text, n, 12345), len, hash)?;
    }
    Ok(())
}

fn smallest_text(text: &str, n: usize, mut state: u32) -> Vec<u8> {
    let words: Vec<_> = text.split_whitespace().collect();
    let mut bytes = Vec::with_capacity(n + 32);
    while bytes.len() < n {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        bytes.extend_from_slice(words[(state >> 16) as usize % words.len()].as_bytes());
        bytes.push(b' ');
    }
    bytes.truncate(n);
    bytes
}

#[test]
fn smallest_partitions_commands_across_the_history_window() -> Result<()> {
    let bytes = smallest_text(
        "amber frost went soaring bald eagle fog night friends other fox living rain brown open",
        4200000,
        84286,
    );
    smallest_checks_reference(&bytes, 502923, 0xcfb70a45)
}

#[test]
fn smallest_handles_short_distances_at_the_start_of_a_second_ring() -> Result<()> {
    // Both distance 1 and distance 4 copy the same repeated byte.
    // Check the actual code selected immediately after the wrap.
    smallest_checks_reference(&vec![b'x'; 8_900_000], 27, 0x7b25de21)?;
    let data: Vec<_> = (0..16_777_216).map(|i| (i % 251) as u8).collect();
    smallest_checks_reference(&data, 229, 0x09d7455b)
}

#[test]
fn smallest_marks_the_last_block_at_the_ring_boundary() -> Result<()> {
    let bytes: Vec<_> = (0..=8_388_608).map(|i| (i % 251) as u8).collect();
    for (n, len, hash) in [
        (8_388_607, 215, 0xe1cd3b79),
        (8_388_608, 216, 0x9f751777),
        (8_388_609, 220, 0x099dd410),
    ] {
        smallest_checks_reference(&bytes[..n], len, hash)?;
    }
    Ok(())
}

#[test]
fn optimal_has_the_reference_match_order_across_h4_blocks() -> Result<()> {
    let raw = mixed_boundary_bytes((1 << 20) - 1);
    // Sizes and compressed CRC32 from DBreeze.Net8 BrotliCases.
    for (n, len, hash) in [
        (4095, 802, 0xf011eb44),
        (65535, 22931, 0x5a833a0d),
        (65536, 22931, 0x6dcdc02b),
        (65537, 22932, 0xe7007eba),
        (131072, 46050, 0x4b1bd299),
        (131073, 46051, 0xfeabb35b),
        (262145, 93556, 0x2bcdc7e5),
        (524287, 192274, 0x856d29d0),
        (1048575, 393483, 0x6e46d4d2),
    ] {
        let data = &raw[..n];
        let packed = B::compress_bytes(data, Optimal)?;
        assert_eq!(packed.len(), len, "size at {n}");
        let mut crc = flate2::Crc::new();
        crc.update(&packed);
        assert_eq!(crc.sum(), hash, "CRC at {n}");
        assert_eq!(B::decompress_bytes(&packed, n)?, data);
    }
    Ok(())
}

#[test]
fn optimal_preserves_input_across_short_reads() -> Result<()> {
    struct Fragments<'a>(&'a [u8]);
    impl Read for Fragments<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(257);
            self.0.read(&mut out[..n])
        }
    }
    let raw = mixed_boundary_bytes((1 << 20) + 333);
    for n in [(1 << 20) - 1, 1 << 20, raw.len()] {
        let mut source = Fragments(&raw[..n]);
        let mut encoded = Vec::new();
        let size = B::compress_stream(&mut source, &mut encoded, Optimal)?;
        assert!(source.0.is_empty());
        assert_eq!(size, encoded.len() as u64);
        assert_eq!(B::decompress_bytes(&encoded, n)?, &raw[..n]);
        if n < 1 << 20 {
            assert_eq!(encoded, B::compress_bytes(&raw[..n], Optimal)?);
        }
    }
    Ok(())
}

fn fingerprint(data: &[u8]) -> (usize, u32) {
    let mut crc = flate2::Crc::new();
    crc.update(data);
    (data.len(), crc.sum())
}
#[test]
fn optimal_chooses_by_first_write_not_total_length() -> Result<()> {
    // DBreeze.Net8 uses a single write for a MemoryStream but several for a file.
    let data = mixed_boundary_bytes((1 << 20) + 1);
    for (n, array, stream) in [
        (1048576, (361689, 0x4c445171), (393484, 0xd47059ae)),
        (1048577, (361690, 0x8c52540c), (393485, 0x66bace35)),
    ] {
        let raw = &data[..n];
        let single = B::compress_bytes(raw, Optimal)?;
        assert_eq!(fingerprint(&single), array);
        let mut multiple = Vec::new();
        let mut reader = raw;
        B::compress_stream(&mut reader, &mut multiple, Optimal)?;
        assert_eq!(fingerprint(&multiple), stream);
        for encoded in [single, multiple] {
            assert_eq!(B::decompress_bytes(&encoded, n)?, raw);
        }
    }
    Ok(())
}

#[test]
fn optimal_preserves_full_width_histograms_across_blocks() -> Result<()> {
    let raw = mixed_boundary_bytes(2_097_185);
    let array = B::compress_bytes(&raw, Optimal)?;
    assert_eq!(fingerprint(&array), (723_562, 0x0136_aa23));
    let mut stream = Vec::new();
    B::compress_stream(&mut raw.as_slice(), &mut stream, Optimal)?;
    assert_eq!(fingerprint(&stream), (797_864, 0xc334_15c5));
    for data in [array, stream] {
        assert_eq!(B::decompress_bytes(&data, raw.len())?, raw);
    }
    Ok(())
}

#[test]
fn optimal_keeps_history_across_a_full_ring() -> Result<()> {
    let raw: Vec<u8> = (0..251u8).cycle().take((8 << 20) + 17).collect();
    let single = B::compress_bytes(&raw, Optimal)?;
    assert_eq!(fingerprint(&single), (280, 0x0c756788));
    let mut multiple = Vec::new();
    B::compress_stream(&mut raw.as_slice(), &mut multiple, Optimal)?;
    assert_eq!(fingerprint(&multiple), (268, 0x03f4c090));
    for encoded in [single, multiple] {
        assert_eq!(B::decompress_bytes(&encoded, raw.len())?, raw);
        assert!(B::decompress_bytes(&encoded, raw.len() - 1).is_err());
    }
    Ok(())
}

#[test]
fn optimal_checks_cancellation_past_the_prefix() {
    struct UntilCancel(usize, CancellationToken);
    impl Read for UntilCancel {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            assert!(!self.1.is_cancelled());
            if self.0 >= 1 << 20 {
                self.1.cancel();
                return Err(io::ErrorKind::Interrupted.into());
            }
            out.fill(b'A');
            self.0 += out.len();
            Ok(out.len())
        }
    }
    let token = CancellationToken::default();
    let mut source = Some(UntilCancel(0, token.clone()));
    let mut destination = Some(Vec::new());
    let err = wait(B::compress_stream_async_net8(
        &mut source,
        &mut destination,
        0,
        token,
    ))
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert_eq!(source.unwrap().0, 1 << 20);
    assert!(destination.is_none());
}
