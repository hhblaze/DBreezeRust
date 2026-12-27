use crate::{Result, utils::FieldError};

/// DBreeze FastRandom, a four-word xorshift generator for repeatable test data.
/// It is not a cryptographic generator.
#[derive(Clone, Debug)]
pub struct FastRandom {
    state: [u32; 4],
    bools: u32,
    remaining: u8,
}
impl Default for FastRandom {
    fn default() -> Self {
        Self::new(tick_count())
    }
}
// Match the origin, granularity and 32-bit wrap of Environment.TickCount.
// Rust's Instant has no public conversion to milliseconds since boot.
#[cfg(windows)]
fn tick_count() -> i32 {
    // SAFETY: kernel32 exports DWORD WINAPI GetTickCount(void). This
    // function has no parameters, memory accesses through the caller,
    // handles or preconditions. DWORD is always an unsigned 32-bit value.
    #[expect(unsafe_code, reason = "Win32 millisecond counter ABI")]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        safe fn GetTickCount() -> u32;
    }
    GetTickCount() as i32
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn tick_count() -> i32 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: time is a correctly aligned, live, writable libc timespec.
    // The syscall writes at most that struct and retains no pointer.
    #[expect(unsafe_code, reason = "Linux clock used by the .NET 8 PAL")]
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_COARSE, &mut time) };
    if status != 0 {
        return 0;
    }
    (time.tv_sec as i32)
        .wrapping_mul(1000)
        .wrapping_add((time.tv_nsec / 1_000_000) as i32)
}

#[cfg(not(any(windows, all(target_os = "linux", target_pointer_width = "64"))))]
fn tick_count() -> i32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i32
}

impl FastRandom {
    pub fn new(seed: i32) -> Self {
        let mut r = Self {
            state: [0; 4],
            bools: 0,
            remaining: 0,
        };
        r.reinitialise(seed);
        r
    }
    /// Restart every sequence, including the buffered boolean bits.
    pub fn reinitialise(&mut self, seed: i32) {
        self.state = [seed as u32, 842502087, 3579807591, 273326509];
        self.bools = 0;
        self.remaining = 0;
    }
    pub fn next_uint(&mut self) -> u32 {
        let [a, b, c, d] = self.state;
        let lo = a ^ (a << 11);
        let value = lo ^ (lo >> 8) ^ d ^ (d >> 19);
        self.state = [b, c, d, value];
        value
    }
    /// Includes i32::MAX.
    pub fn next_int(&mut self) -> i32 {
        self.next_uint() as i32 & i32::MAX
    }
    /// The parameterless .NET Next excludes i32::MAX.
    pub fn next_exclusive(&mut self) -> i32 {
        loop {
            let value = self.next_int();
            if value != i32::MAX {
                return value;
            }
        }
    }
    pub fn next_below(&mut self, upper: i32) -> Result<i32> {
        self.next_range(0, upper)
    }
    /// Use a full 32-bit sample when the interval is wider than i32::MAX.
    pub fn next_range(&mut self, lower: i32, upper: i32) -> Result<i32> {
        if upper < lower {
            return Err(FieldError::ArgumentOutOfRange.into());
        }
        let width = i64::from(upper) - i64::from(lower);
        if width <= i64::from(i32::MAX) {
            return Ok(lower + (self.next_double() * width as f64) as i32);
        }
        let offset = (u64::from(self.next_uint()) * width as u64) >> 32;
        Ok((i64::from(lower) + offset as i64) as i32)
    }
    pub fn next_double(&mut self) -> f64 {
        f64::from(self.next_int()) * (1.0 / 2147483648.0)
    }
    /// Clamp a rounded 1.0 to its predecessor without consuming another word.
    pub fn next_float(&mut self) -> f32 {
        (self.next_int() as f32 * (1.0 / 2147483648.0)).min(1.0_f32.next_down())
    }
    pub fn next_bytes(&mut self, out: &mut [u8]) {
        for chunk in out.chunks_mut(4) {
            chunk.copy_from_slice(&self.next_uint().to_le_bytes()[..chunk.len()]);
        }
    }
    /// A null CLR array fails before advancing the generator.
    pub fn next_bytes_net8(&mut self, out: Option<&mut [u8]>) -> Result<()> {
        self.next_bytes(out.ok_or(FieldError::NullReference)?);
        Ok(())
    }
    pub fn next_bool(&mut self) -> bool {
        if self.remaining == 0 {
            self.bools = self.next_uint();
            self.remaining = 32;
        }
        self.remaining -= 1;
        self.bools & (1 << self.remaining) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::{FastRandom, tick_count};

    #[test]
    fn default_seed_in_the_tick_interval() {
        for _ in 0..65536 {
            let before = tick_count() as u32;
            let mut rng = FastRandom::default();
            let after = tick_count() as u32;
            let seed = rng.state[0];
            assert!(seed.wrapping_sub(before) <= after.wrapping_sub(before));
            let mut seeded = FastRandom::new(seed as i32);
            assert_eq!(rng.next_uint(), seeded.next_uint());
            assert_eq!(rng.next_bool(), seeded.next_bool());
        }
    }
}
