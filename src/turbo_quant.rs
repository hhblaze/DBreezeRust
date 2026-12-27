//! DBreeze.Net8 local f32 vector codecs. Integers and floats within the
//! payload are little endian and bit-packed coordinates start at the LSB.
use crate::{Result, array, check};
use std::{
    cell::{Ref, RefCell},
    collections::VecDeque,
    sync::{Arc, LazyLock, Mutex, OnceLock},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurboQuantMode {
    #[default]
    None,
    Mse,
    InnerProduct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurboQuantParams {
    pub mode: TurboQuantMode,
    pub bit_width: u8,
    pub random_seed: i32,
}
impl Default for TurboQuantParams {
    fn default() -> Self {
        Self {
            mode: TurboQuantMode::None,
            bit_width: 4,
            random_seed: 42,
        }
    }
}
impl TurboQuantParams {
    pub fn is_enabled(self) -> bool {
        self.mode != TurboQuantMode::None && self.bit_width > 0
    }
    pub(crate) fn prefix(self) -> u8 {
        match self.mode {
            TurboQuantMode::Mse => 6,
            TurboQuantMode::InnerProduct => 7,
            TurboQuantMode::None => 5,
        }
    }
    fn product(self) -> bool {
        self.mode == TurboQuantMode::InnerProduct
    }
    fn bits(self) -> usize {
        (self.bit_width as usize - self.product() as usize).max(1)
    }
    pub(crate) fn validate(self, n: usize) -> Result<()> {
        check(
            self.is_enabled() && self.bits() <= 8,
            "invalid TurboQuant mode or width",
        )?;
        check(
            (1..=4096).contains(&n),
            "TurboQuant dimension outside 1..4096",
        )
    }
    /// Compress an f32 vector to a DBreeze storage value.
    pub fn encode(self, vector: &[f32]) -> Result<Vec<u8>> {
        Cache::default()
            .get(self, vector.len())?
            .encode_inner(vector, false, false)
            .map(|(bytes, _)| bytes)
    }
    /// Reconstruct an f32 vector. The seed and mode must match the writer.
    pub fn decode(self, data: &[u8]) -> Result<Vec<f32>> {
        Cache::default().decode(self, data, false)
    }
}
#[derive(Default)]
pub(crate) struct Cache(RefCell<Option<Plan>>);
impl Cache {
    pub(crate) fn get(&self, params: TurboQuantParams, n: usize) -> Result<Ref<'_, Plan>> {
        params.validate(n)?;
        if self
            .0
            .borrow()
            .as_ref()
            .is_none_or(|p| p.params != params || p.n != n)
        {
            let mut slot = self.0.borrow_mut();
            let previous = slot.take();
            *slot = Some(Plan::new(params, n, previous));
        }
        Ok(Ref::map(self.0.borrow(), |v| v.as_ref().unwrap()))
    }
    pub(crate) fn decode(
        &self,
        mut params: TurboQuantParams,
        data: &[u8],
        clr: bool,
    ) -> Result<Vec<f32>> {
        check(data.len() >= 7, "missing TurboQuant header")?;
        let n = u16::from_le_bytes(array(&data[..2])?) as usize;
        params.bit_width = data[2];
        params.validate(n)?;
        let bytes = (params.bits() * n).div_ceil(8);
        let qjl = if params.product() {
            4 + n.div_ceil(8)
        } else {
            0
        };
        check(data.len() == 7 + bytes + qjl, "wrong TurboQuant length")?;
        if clr {
            let norm = f32::from_le_bytes(array(&data[3..7])?);
            if norm.is_nan() {
                check(
                    data == nan_record(params, n, norm),
                    "invalid TurboQuant NaN record",
                )?;
                return Ok(vec![norm; n]);
            }
        }
        self.get(params, n)?.decode(data)
    }
}
struct Gaussian {
    state: u64,
    next: Option<f64>,
}
impl Gaussian {
    fn new(seed: i32) -> Self {
        Self {
            state: (seed as u64).max(1),
            next: None,
        }
    }
    fn uniform(&mut self) -> f64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        (x.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn sample(&mut self) -> f64 {
        if let Some(v) = self.next.take() {
            return v;
        }
        loop {
            let a = 2. * self.uniform() - 1.;
            let b = 2. * self.uniform() - 1.;
            let s = a * a + b * b;
            if s > 0. && s < 1. {
                let r = (-2. * s.ln() / s).sqrt();
                self.next = Some(b * r);
                return a * r;
            }
        }
    }
}

fn centers(bits: usize) -> &'static [f64] {
    static TABLES: [OnceLock<Vec<f64>>; 8] = [const { OnceLock::new() }; 8];
    match bits {
        1 => return &[-0.79788456, 0.79788456],
        2 => return &[-1.51, -0.453, 0.453, 1.51],
        3 => return &[-2.152, -1.344, -0.756, -0.245, 0.245, 0.756, 1.344, 2.152],
        _ => (),
    }
    TABLES[bits - 1].get_or_init(|| {
        let mut g = Gaussian::new(12345);
        let mut sample = (0..100_000).map(|_| g.sample()).collect::<Vec<_>>();
        sample.sort_unstable_by(f64::total_cmp);
        let k = 1 << bits;
        let mut points = (0..k)
            .map(|i| sample[sample.len() * (2 * i + 1) / (2 * k)])
            .collect::<Vec<_>>();
        for _ in 0..40 {
            let mut i = 0;
            let mut sums = vec![0.; k];
            let mut counts = vec![0; k];
            for &x in &sample {
                while i + 1 < k && (x - points[i + 1]).abs() < (x - points[i]).abs() {
                    i += 1;
                }
                sums[i] += x;
                counts[i] += 1;
            }
            for j in 0..k {
                if counts[j] > 0 {
                    points[j] = sums[j] / counts[j] as f64;
                }
            }
        }
        points
    })
}
fn dot(a: &[f32], b: &[f32]) -> f32 {
    // TurboQuantMath.DotProductSIMD reduces each Vector<float> before
    // adding the next chunk. The same order is used by HNSW on .NET 8 x64.
    <f32 as crate::vector::Component>::dot(a, b) as f32
}
fn add(a: &mut [f32], b: &[f32], s: f32) {
    for (x, y) in a.iter_mut().zip(b) {
        *x += s * y
    }
}
// A NaN contaminates every rotated coordinate. The CLR binary search
// selects centroid zero. For InnerProduct the residual norm is also
// NaN, so the positive-sign fallback fills exactly n bits, not the padding.
fn nan_record(p: TurboQuantParams, n: usize, norm: f32) -> Vec<u8> {
    let head = if p.product() { 11 } else { 7 };
    let mut row = vec![0; head + (n * p.bits()).div_ceil(8)];
    row[..2].copy_from_slice(&(n as u16).to_le_bytes());
    row[2] = p.bit_width;
    row[3..7].copy_from_slice(&norm.to_le_bytes());
    if p.product() {
        row[7..11].copy_from_slice(&norm.to_le_bytes());
        row.resize(row.len() + n / 8, 0xff);
        if !n.is_multiple_of(8) {
            row.push((1 << (n % 8)) - 1);
        }
    }
    row
}
fn unit(v: &mut [f32], allow_nan: bool) -> Result<f32> {
    let norm = dot(v, v).sqrt();
    check(
        norm.is_finite() || (allow_nan && norm.is_nan()),
        "non-finite vector norm",
    )?;
    if norm > 1e-30 {
        let f = norm.recip();
        for x in v {
            *x *= f
        }
    }
    Ok(norm)
}
// The rotation and projection depend only on the dimension and seed.
struct Matrices {
    n: usize,
    seed: i32,
    rotation: OnceLock<(Vec<f32>, Vec<f32>)>,
    projection: OnceLock<Vec<f32>>,
}
impl Matrices {
    fn bytes(n: usize) -> usize {
        (2 * n * n + n) * size_of::<f32>()
    }
    fn shared(n: usize, seed: i32) -> Arc<Self> {
        static POOL: LazyLock<Mutex<MatrixPool>> = LazyLock::new(Default::default);
        // Only the FIFO index is locked. Workers initialize each matrix once
        // after dropping the lock, independently of other dimensions.
        POOL.lock().unwrap_or_else(|e| e.into_inner()).get(n, seed)
    }
    fn rotation(&self) -> &(Vec<f32>, Vec<f32>) {
        self.rotation.get_or_init(|| {
            let n = self.n;
            let mut g = Gaussian::new(self.seed);
            let mut rotation = Vec::with_capacity(n * n);
            let mut factors = Vec::with_capacity(n);
            for _ in 0..n {
                let mut sum = 0.;
                for _ in 0..n {
                    let x = g.sample();
                    sum += x * x;
                    rotation.push(x as f32);
                }
                factors.push(if sum >= 1e-30 { (2. / sum) as f32 } else { 0. });
            }
            (rotation, factors)
        })
    }
    fn projection(&self) -> &[f32] {
        self.projection.get_or_init(|| {
            // The reference offsets the seed at both the QJL call and the matrix builder.
            let mut g = Gaussian::new(self.seed.wrapping_add(2000));
            (0..self.n * self.n).map(|_| g.sample() as f32).collect()
        })
    }
}

#[derive(Default)]
struct MatrixPool {
    entries: VecDeque<Arc<Matrices>>,
    reserved: usize,
}
impl MatrixPool {
    const CAPACITY: usize = 32;
    const BUDGET: usize = 64 * 1024 * 1024;

    fn get(&mut self, n: usize, seed: i32) -> Arc<Matrices> {
        // At most 32 entries. A hit never changes the eviction order.
        if let Some(pair) = self.entries.iter().find(|p| p.n == n && p.seed == seed) {
            return pair.clone();
        }
        let pair = Arc::new(Matrices {
            n,
            seed,
            rotation: OnceLock::new(),
            projection: OnceLock::new(),
        });
        let bytes = Matrices::bytes(n);
        // A single large pair stays local to the active plan.
        if bytes <= Self::BUDGET {
            while self.entries.len() >= Self::CAPACITY || self.reserved + bytes > Self::BUDGET {
                let oldest = self.entries.pop_front().expect("nonempty matrix pool");
                self.reserved -= Matrices::bytes(oldest.n);
            }
            self.reserved += bytes;
            self.entries.push_back(pair.clone());
        }
        pair
    }
}

#[cfg(test)]
mod tests;

pub(crate) struct Plan {
    params: TurboQuantParams,
    n: usize,
    code: Vec<f64>,
    matrices: Arc<Matrices>,
}
impl Plan {
    fn new(params: TurboQuantParams, n: usize, previous: Option<Self>) -> Self {
        let scale = (n as f64).sqrt().recip();
        let code = centers(params.bits()).iter().map(|x| x * scale).collect();
        let matrices = previous
            .filter(|p| p.n == n && p.params.random_seed == params.random_seed)
            .map(|p| p.matrices)
            .unwrap_or_else(|| Matrices::shared(n, params.random_seed));
        Self {
            params,
            n,
            code,
            matrices,
        }
    }
    fn rotate(&self, v: &mut [f32], inverse: bool) {
        let (rotation, factors) = self.matrices.rotation();
        for i in 0..self.n {
            let row = if inverse { self.n - i - 1 } else { i };
            let r = &rotation[row * self.n..(row + 1) * self.n];
            let f = -factors[row] * dot(v, r);
            add(v, r, f);
        }
    }
    pub(crate) fn encode(&self, input: &[f32], clr: bool) -> Result<Vec<u8>> {
        self.encode_inner(input, false, clr).map(|(bytes, _)| bytes)
    }
    /// The reference's MSE compression writes the reconstructed vector
    /// back into the item cache. Later batches build links using this value.
    pub(crate) fn encode_mse_for_build(
        &self,
        input: &[f32],
        clr: bool,
    ) -> Result<(Vec<u8>, Vec<f32>)> {
        debug_assert_eq!(self.params.mode, TurboQuantMode::Mse);
        self.encode_inner(input, true, clr)
    }
    fn encode_inner(&self, input: &[f32], restore: bool, clr: bool) -> Result<(Vec<u8>, Vec<f32>)> {
        let n = self.n;
        check(input.len() == n, "vector dimension mismatch")?;
        let mut v = input.to_vec();
        let norm = unit(&mut v, clr)?;
        if norm.is_nan() {
            let restored = if restore {
                v.fill(norm);
                v
            } else {
                Vec::new()
            };
            return Ok((nan_record(self.params, n, norm), restored));
        }
        let mut rotated = v.clone();
        self.rotate(&mut rotated, false);
        let bits = self.params.bits();
        let head = if self.params.product() { 11 } else { 7 };
        let mut out = vec![0u8; head + (bits * n).div_ceil(8)];
        out[..2].copy_from_slice(&(n as u16).to_le_bytes());
        out[2] = self.params.bit_width;
        out[3..7].copy_from_slice(&norm.to_le_bytes());
        for (i, x) in rotated.iter_mut().enumerate() {
            let val = *x as f64;
            let mut j = self
                .code
                .partition_point(|&c| c < val)
                .min(self.code.len() - 1);
            if j > 0 && (val - self.code[j - 1]).abs() < (val - self.code[j]).abs() {
                j -= 1;
            }
            *x = self.code[j] as f32;
            let p = head + i * bits / 8;
            let shift = i * bits % 8;
            out[p] |= (j << shift) as u8;
            if shift + bits > 8 {
                out[p + 1] |= (j >> (8 - shift)) as u8;
            }
        }
        if self.params.product() {
            self.rotate(&mut rotated, true);
            add(&mut v, &rotated, -1.);
            let residual = unit(&mut v, false)?;
            out[7..11].copy_from_slice(&residual.to_le_bytes());
            let mut signs = vec![0; n.div_ceil(8)];
            if residual <= 1e-30 {
                for i in 0..n {
                    signs[i / 8] |= 1 << (i % 8);
                }
            } else {
                for (i, row) in self.matrices.projection().chunks_exact(n).enumerate() {
                    if dot(&v, row) >= 0. {
                        signs[i / 8] |= 1 << (i % 8);
                    }
                }
            }
            out.extend(signs)
        }
        if restore {
            self.rotate(&mut rotated, true);
            for x in &mut rotated {
                *x *= norm;
            }
            return Ok((out, rotated));
        }
        Ok((out, Vec::new()))
    }
    fn decode(&self, data: &[u8]) -> Result<Vec<f32>> {
        let norm = f32::from_le_bytes(array(&data[3..7])?);
        check(norm.is_finite() && norm >= 0., "invalid TurboQuant norm")?;
        let bits = self.params.bits();
        let head = if self.params.product() { 11 } else { 7 };
        let mut v = Vec::with_capacity(self.n);
        for i in 0..self.n {
            let p = head + i * bits / 8;
            let shift = i * bits % 8;
            let mut code = (data[p] as usize) >> shift;
            if shift + bits > 8 {
                code |= (data[p + 1] as usize) << (8 - shift);
            }
            v.push(self.code[code & ((1 << bits) - 1)] as f32);
        }
        self.rotate(&mut v, true);
        for x in &mut v {
            *x *= norm;
        }
        if self.params.product() {
            let residual = f32::from_le_bytes(array(&data[7..11])?);
            check(residual.is_finite() && residual >= 0., "invalid residual")?;
            if residual > 1e-30 {
                let signs = &data[head + (self.n * bits).div_ceil(8)..];
                let mut projection = vec![0.; self.n];
                for (i, row) in self.matrices.projection().chunks_exact(self.n).enumerate() {
                    let positive = signs[i / 8] & (1 << (i % 8)) != 0;
                    add(&mut projection, row, if positive { 1. } else { -1. });
                }
                let s = ((std::f64::consts::PI / 2.).sqrt() / self.n as f64) as f32;
                for x in &mut projection {
                    *x *= s;
                }
                add(&mut v, &projection, norm * residual)
            }
        }
        check(
            v.iter().all(|x| x.is_finite()),
            "non-finite quantized vector",
        )?;
        Ok(v)
    }
}
