use crate::{Result, data_types::Net8DataTypesConvertor, utils::FieldError};

/// Legacy callback signature retained for callers of mixed_128_stream_with_converter.
pub type HashPartSerializer<'a> = dyn FnMut(u64) -> Result<Option<Vec<u8>>> + 'a;
use std::io::{ErrorKind, Read};

// MurmurHash3 x86_32 processes little-endian words. DBreeze combines
// independent x86_32 lanes, in big-endian order, for its longer outputs.
struct Mixer<const N: usize> {
    lanes: [u32; N],
    len: u32,
    pending: [u8; 4],
}
impl<const N: usize> Mixer<N> {
    fn new(seeds: [u32; N]) -> Self {
        Self {
            lanes: seeds,
            len: 0,
            pending: [0; 4],
        }
    }
    fn word(bytes: [u8; 4]) -> u32 {
        u32::from_le_bytes(bytes)
            .wrapping_mul(0xcc9e2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b873593)
    }
    fn block(&mut self, bytes: [u8; 4]) {
        let k = Self::word(bytes);
        for lane in &mut self.lanes {
            *lane = (*lane ^ k)
                .rotate_left(13)
                .wrapping_mul(5)
                .wrapping_add(0xe6546b64);
        }
    }
    fn push(&mut self, mut data: &[u8]) {
        let offset = self.len as usize % 4;
        self.len = self.len.wrapping_add(data.len() as u32);
        if offset > 0 {
            let take = (4 - offset).min(data.len());
            self.pending[offset..offset + take].copy_from_slice(&data[..take]);
            if offset + take < 4 {
                return;
            }
            self.block(self.pending);
            self.pending = [0; 4];
            data = &data[take..];
        }
        let (words, tail) = data.as_chunks::<4>();
        for &word in words {
            self.block(word);
        }
        self.pending[..tail.len()].copy_from_slice(tail);
    }
    fn finish(self) -> [u32; N] {
        let tail = Self::word(self.pending) ^ self.len;
        self.lanes.map(|lane| {
            let x = lane ^ tail;
            let x = (x ^ (x >> 16)).wrapping_mul(0x85ebca6b);
            let x = (x ^ (x >> 13)).wrapping_mul(0xc2b2ae35);
            x ^ (x >> 16)
        })
    }
}

/// DBreeze's seeded MurmurHash3 and combined hashes.
pub struct MurmurHash;
impl MurmurHash {
    pub const DEFAULT_SEED: u32 = 42;
    const SEEDS: [u32; 4] = [42, 37, 26, 7];
    pub fn murmur_hash3(data: &[u8], seed: u32) -> u32 {
        let mut m = Mixer::new([seed]);
        m.push(data);
        m.finish()[0]
    }
    pub fn mixed_64(data: &[u8]) -> u64 {
        let mut m = Mixer::new([42, 37]);
        m.push(data);
        let [a, b] = m.finish();
        (u64::from(a) << 32) | u64::from(b)
    }
    fn pack(lanes: [u32; 4]) -> [u8; 16] {
        lanes
            .into_iter()
            .fold(0u128, |out, word| (out << 32) | u128::from(word))
            .to_be_bytes()
    }
    pub fn mixed_128(data: &[u8]) -> [u8; 16] {
        let mut m = Mixer::new(Self::SEEDS);
        m.push(data);
        Self::pack(m.finish())
    }
    /// CLR overloads distinguish a null reference from zero input bytes.
    pub fn murmur_hash3_net8(data: Option<&[u8]>, seed: u32) -> Result<u32> {
        Ok(Self::murmur_hash3(
            data.ok_or(FieldError::NullReference)?,
            seed,
        ))
    }
    pub fn mixed_64_net8(data: Option<&[u8]>) -> Result<u64> {
        Ok(Self::mixed_64(data.ok_or(FieldError::NullReference)?))
    }
    pub fn mixed_128_net8(data: Option<&[u8]>) -> Result<[u8; 16]> {
        Ok(Self::mixed_128(data.ok_or(FieldError::NullReference)?))
    }
    pub fn mixed_128_stream_net8(source: Option<&mut dyn Read>) -> Result<[u8; 16]> {
        Self::read_net8(source)
    }
    fn read_net8(source: Option<&mut dyn Read>) -> Result<[u8; 16]> {
        let source = source.ok_or(FieldError::NullReference)?;
        // Stream.Read sees the whole CLR request on each call, including EOF.
        Self::hash_reader(source, &mut [0; 16384], false)
    }
    /// DBreeze.Net8 1.144 writes the four lanes directly, independent of codecs.
    pub fn mixed_128_stream_with_converter(
        source: Option<&mut dyn Read>,
        _converter: &Net8DataTypesConvertor,
        _fallback: Option<&mut HashPartSerializer<'_>>,
    ) -> Result<Vec<u8>> {
        Ok(Self::read_net8(source)?.to_vec())
    }
    /// Consume bytes from the current stream position up to EOF.
    pub fn mixed_128_stream(mut source: impl Read) -> Result<[u8; 16]> {
        Self::hash_reader(&mut source, &mut [0; 16384], true)
    }
    fn hash_reader(source: &mut dyn Read, buf: &mut [u8], retry: bool) -> Result<[u8; 16]> {
        let mut m = Mixer::new(Self::SEEDS);
        loop {
            match source.read(buf) {
                Ok(0) => break,
                Ok(n) => m.push(
                    buf.get(..n)
                        .ok_or_else(|| crate::invalid("invalid hash stream read count"))?,
                ),
                Err(e) if retry && e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(Self::pack(m.finish()))
    }
}
