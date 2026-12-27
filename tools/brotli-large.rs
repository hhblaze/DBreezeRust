//! Cross-check a stream beyond the 32-bit position boundary with BrotliProbe.
use dbreeze::utils::{CompressionBrotli as B, CompressionLevel::Optimal};
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
const N: u64 = (1 << 32) + 1_234_567;
const BLOCK: usize = 1 << 16;
#[derive(Default)]
struct Pattern(u64);
impl Pattern {
    fn part(&self, size: usize) -> usize {
        size.min(BLOCK - (self.0 % BLOCK as u64) as usize)
    }
    fn symbol(&self) -> u8 {
        ((self.0 / BLOCK as u64) % 251) as u8
    }
}
impl Read for Pattern {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (self.part(buf.len()) as u64).min(N - self.0) as usize;
        buf[..n].fill(self.symbol());
        self.0 += n as u64;
        Ok(n)
    }
}
impl Write for Pattern {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.part(buf.len());
        let b = self.symbol();
        assert!(buf[..n].iter().all(|&x| x == b), "bad offset {}", self.0);
        self.0 += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn main() -> dbreeze::Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("exchange directory"));
    let mut data = Pattern::default();
    let mut out = fs::File::create(dir.join("rust.br"))?;
    let n = B::compress_stream(&mut data, &mut out, Optimal)?;
    assert_eq!(N, data.0);
    assert_eq!(out.metadata()?.len(), n);
    let mut oracle = fs::File::open(dir.join("oracle.br"))?;
    let mut verify = Pattern::default();
    assert_eq!(N, B::decompress_stream(&mut oracle, &mut verify, N)?);
    assert_eq!(N, verify.0);
    println!("PASS Rust encoded {N} into {n} bytes and checked {N} decoded bytes");
    Ok(())
}
