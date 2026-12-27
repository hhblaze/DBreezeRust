use dbreeze::{
    Result,
    utils::{BrotliFileMode, CancellationToken, CompressionBrotli as B, FieldError},
};
use std::{
    fs,
    future::Future,
    io::{self, Cursor, Read, Write},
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

fn integer(reader: &mut impl Read) -> Result<i32> {
    let mut n = [0; 4];
    reader.read_exact(&mut n)?;
    Ok(i32::from_le_bytes(n))
}
#[derive(Clone, Default)]
struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}
// Compare path validation and file contents even when the codec fails.
fn file_operation(
    op: u8,
    src: Option<PathBuf>,
    dst: Option<PathBuf>,
    level: i32,
    token: CancellationToken,
    create: bool,
) -> Result<u64> {
    let mode = BrotliFileMode::Create;
    match op {
        8 if create => B::compress_file_with_mode_net8(src.as_deref(), dst.as_deref(), level, mode),
        8 => B::compress_file_net8(src.as_deref(), dst.as_deref(), level),
        9 => B::decompress_file_net8(src.as_deref(), dst.as_deref(), LIMIT as u64),
        10 if create => wait(B::compress_file_async_with_mode_net8(
            src, dst, level, token, mode,
        )),
        10 => wait(B::compress_file_async_net8(src, dst, level, token)),
        11 if create => wait(B::decompress_file_async_with_mode_net8(
            src,
            dst,
            LIMIT as u64,
            token,
            mode,
        )),
        11 => wait(B::decompress_file_async_net8(src, dst, LIMIT as u64, token)),
        _ => panic!("unknown file mode"),
    }
}

fn file_case(
    create: bool,
    mode: u8,
    request: &[u8],
    level: i32,
    token: CancellationToken,
) -> Result<Vec<u8>> {
    let dir = root()?;
    let original = dir.join("Вход-東京.dat");
    let result = dir.join("Выход-β.dat");
    fs::write(&original, &request[2..])?;
    if request[1] != 4 {
        fs::write(&result, [1, 2, 3, 4, 5])?;
    }
    let pick = |n, path: &PathBuf| match n {
        0 | 4 => Some(path.clone()),
        1 => None,
        2 => Some(PathBuf::new()),
        3 => Some(path.with_extension("dat\0invalid")),
        5 => Some(dir.join("absent").join("entry")),
        6 => Some(dir.clone()),
        7 => Some(original.clone()),
        _ => panic!("unknown fixture"),
    };
    let src = if request[0] == 4 {
        Some(dir.join("missing"))
    } else {
        pick(request[0], &original)
    };
    let dst = pick(request[1], &result);
    let status = file_operation(mode - 8, src, dst, level, token, create);
    let code: i32 = match status {
        Ok(count) => {
            assert_eq!(count, fs::metadata(&result)?.len());
            0
        }
        Err(e) => match FieldError::from_io(&e) {
            Some(FieldError::ArgumentNull) => -3,
            Some(FieldError::InvalidOperation) => -5,
            Some(FieldError::Argument) => -7,
            Some(other) => panic!("unexpected file error {other}"),
            None => match e.kind() {
                io::ErrorKind::Interrupted => -8,
                io::ErrorKind::NotFound => -9,
                io::ErrorKind::PermissionDenied | io::ErrorKind::IsADirectory => -10,
                #[cfg(windows)]
                _ if request[1] == 7 && e.raw_os_error() == Some(32) => -11,
                #[cfg(unix)]
                io::ErrorKind::InvalidData if request[1] == 7 => -11,
                io::ErrorKind::InvalidData => -4,
                _ => return Err(e),
            },
        },
    };
    let mut report = code.to_le_bytes().to_vec();
    for file in [original, result] {
        match fs::read(file) {
            Ok(bytes) => {
                report.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
                report.extend_from_slice(&bytes);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                report.extend_from_slice(&(-1i32).to_le_bytes())
            }
            Err(e) => return Err(e),
        }
    }
    Ok(report)
}

// Keep the probe bounded while allowing an entire quality-11 fixture
// to cross the second 8 MiB ring boundary. See brotli_quality.py.
const LIMIT: usize = 17 << 20;
fn main() -> Result<()> {
    let create = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--create") => true,
        Some(_) => panic!("unknown mode"),
    };
    let mut input = io::stdin().lock();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut folder = None;
    for _ in 0..integer(&mut input)? {
        let mut op = [0];
        input.read_exact(&mut op)?;
        let level = integer(&mut input)?;
        let mut cancel = [0];
        input.read_exact(&mut cancel)?;
        let token = CancellationToken::default();
        if cancel[0] != 0 {
            token.cancel();
        }
        let n = integer(&mut input)?;
        let mut bytes = vec![0; n.max(0) as usize];
        input.read_exact(&mut bytes)?;
        let data = (n >= 0).then_some(bytes);
        let mut opened = 0;
        let result = match op[0] {
            0 => B::compress_bytes_net8(data.as_deref(), level),
            1 => B::decompress_bytes_net8(data.as_deref(), LIMIT),
            2 => wait(B::compress_bytes_async_net8(data, level, token)),
            3 => wait(B::decompress_bytes_async_net8(data, LIMIT, token)),
            4..=7 => {
                let mut src = data.map(Cursor::new);
                let bytes = Sink::default();
                let mut dst = Some(bytes.clone());
                let value = match op[0] {
                    4 => B::compress_memory_stream_net8(&mut src, &mut dst, level),
                    5 => B::decompress_stream_net8(&mut src, &mut dst, LIMIT as u64),
                    6 => wait(B::compress_memory_stream_async_net8(
                        &mut src, &mut dst, level, token,
                    )),
                    _ => wait(B::decompress_stream_async_net8(
                        &mut src,
                        &mut dst,
                        LIMIT as u64,
                        token,
                    )),
                };
                opened = (src.is_some() as u8) | (dst.is_some() as u8) << 1;
                value.map(|count| {
                    let data = std::mem::take(&mut *bytes.0.lock().unwrap());
                    assert_eq!(count as usize, data.len());
                    data
                })
            }
            8..=11 => {
                let dir = folder.get_or_insert_with(|| root().unwrap());
                let src = data.as_ref().map(|_| dir.join("src"));
                if let Some(path) = &src {
                    fs::write(path, data.as_deref().unwrap())?;
                }
                let dst = dir.join("dst");
                fs::write(&dst, [1, 2, 3, 4, 5])?;
                let value = file_operation(op[0], src, Some(dst.clone()), level, token, create);
                if value.is_err() && fs::read(&dst)? != [1, 2, 3, 4, 5] {
                    opened |= 4;
                }
                value.and_then(|_| fs::read(&dst))
            }
            12..=15 => {
                struct Pieces(Cursor<Vec<u8>>, usize);
                impl Read for Pieces {
                    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
                        let n = buf.len().min(self.1);
                        self.0.read(&mut buf[..n])
                    }
                }
                let mut payload = data.unwrap();
                let param = i32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
                let input = payload.split_off(4);
                let len = input.len();
                let bytes = Sink::default();
                let mut dst = Some(bytes.clone());
                let (result, position) = if op[0] < 14 {
                    let mut src = Some(Pieces(Cursor::new(input), param));
                    let value = if op[0] == 12 {
                        B::compress_stream_net8(&mut src, &mut dst, level)
                    } else {
                        wait(B::compress_stream_async_net8(
                            &mut src, &mut dst, level, token,
                        ))
                    };
                    (value, src.unwrap().0.position())
                } else {
                    let mut cursor = Cursor::new(input);
                    cursor.set_position(param as u64);
                    let mut src = Some(cursor);
                    let value = if op[0] == 14 {
                        B::compress_memory_stream_net8(&mut src, &mut dst, level)
                    } else {
                        wait(B::compress_memory_stream_async_net8(
                            &mut src, &mut dst, level, token,
                        ))
                    };
                    (value, src.unwrap().position())
                };
                assert_eq!(
                    position,
                    if op[0] < 14 { len } else { param.max(len) } as u64
                );
                opened = 1 | (dst.is_some() as u8) << 1;
                result.map(|count| {
                    let data = std::mem::take(&mut *bytes.0.lock().unwrap());
                    assert_eq!(count as usize, data.len());
                    data
                })
            }
            16..=19 => file_case(create, op[0], data.as_deref().unwrap(), level, token),
            _ => panic!("unknown operation"),
        };
        let code = match &result {
            Ok(data) => data.len() as i32,
            Err(e) => match FieldError::from_io(e) {
                Some(FieldError::NullReference) => -2,
                Some(FieldError::ArgumentNull) => -3,
                Some(FieldError::InvalidOperation) => -5,
                Some(FieldError::ArgumentOutOfRange) => -6,
                Some(FieldError::Argument) => -7,
                _ if e.kind() == io::ErrorKind::Interrupted => -8,
                _ if e.kind() == io::ErrorKind::InvalidData => -4,
                _ => panic!("unexpected Brotli error {e}"),
            },
        };
        out.write_all(&[opened])?;
        out.write_all(&code.to_le_bytes())?;
        if let Ok(bytes) = result {
            out.write_all(&bytes)?;
        }
    }
    out.flush()
}
