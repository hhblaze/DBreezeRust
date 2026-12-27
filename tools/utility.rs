use dbreeze::{
    Result,
    utils::{BloomFilter, FastRandom, MurmurHash as Hash, bloom_string_hash},
};
use std::fmt::Write;
fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut s, "{b:02X}").unwrap();
    }
    s
}
fn flag(b: bool) -> char {
    if b { '1' } else { '0' }
}
fn hash(k: &i32) -> i32 {
    k.wrapping_mul(196613).wrapping_add(1)
}
fn main() -> Result<()> {
    for n in (0..68usize).chain([
        4095, 4096, 4097, 1048575, 1048576, 1048577, 1048578, 1048579,
    ]) {
        let data: Vec<_> = (0..n).map(|i| (i * 127 + 13 + (i >> 6)) as u8).collect();
        let both = Hash::mixed_128(&data);
        assert_eq!(Hash::mixed_128_stream(&data[..])?, both);
        println!(
            "hash {n} {:08X} {:08X} {:08X} {:016X} {}",
            Hash::murmur_hash3(&data, Hash::DEFAULT_SEED),
            Hash::murmur_hash3(&data, 0),
            Hash::murmur_hash3(&data, u32::MAX),
            Hash::mixed_64(&data),
            hex(&both)
        );
    }
    for seed in [0, 1, -1, 42, i32::MAX, i32::MIN, 1337] {
        let mut r = FastRandom::new(seed);
        for i in 0..64 {
            let mut buf = vec![0; i % 17];
            r.next_bytes(&mut buf);
            let bits: String = (0..7).map(|_| flag(r.next_bool())).collect();
            if i == 17 {
                r.reinitialise(-42);
            }
            println!(
                "rng {seed} {i} {} {bits} {} {} {} {} {} {} {} {:08X} {:016X}",
                hex(&buf),
                r.next_uint(),
                r.next_int(),
                r.next_exclusive(),
                r.next_below(0)?,
                r.next_below(i32::MAX)?,
                r.next_range(-512, 173)?,
                r.next_range(i32::MIN, i32::MAX)?,
                r.next_float().to_bits(),
                r.next_double().to_bits()
            );
        }
    }
    let filters = [
        BloomFilter::<i32>::with_secondary(64, hash)?,
        BloomFilter::with_hashes(64, 0.013, Box::new(|x: &i32| *x), Box::new(hash))?,
        BloomFilter::with_parameters(64, 0.025, Box::new(|x: &i32| *x), Box::new(hash), 191, 9)?,
    ];
    for (i, mut filter) in filters.into_iter().enumerate() {
        for k in [i32::MIN, i32::MAX, -1, 0, 1, 1, 1234567, -7654321]
            .into_iter()
            .chain(-24..26)
        {
            filter.add(&k)?;
            let flags = (-40..40)
                .map(|v| filter.contains(&v).map(flag))
                .collect::<Result<String>>()?;
            println!(
                "bloom {i} {k} {:016X} {flags}",
                filter.truthiness().to_bits()
            );
        }
    }
    let primary: Vec<i32> = std::fs::read_to_string(std::env::args().nth(1).unwrap())?
        .lines()
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(primary.len(), 100);
    let strings: Vec<_> = (0..100).map(|i| format!("test-Привет-🌊-{i}")).collect();
    let codes: std::collections::BTreeMap<_, _> = strings
        .iter()
        .cloned()
        .zip(primary.iter().copied())
        .collect();
    let mut typed = BloomFilter::with_rate_net8(
        29,
        0.07,
        Box::new(move |word: &String| Ok(codes[word])),
        None,
    )?;
    let mut f = BloomFilter::with_hashes(
        29,
        0.07,
        Box::new(move |i: &usize| primary[*i]),
        Box::new(move |i| bloom_string_hash(&strings[*i])),
    )?;
    for i in 0..40 {
        f.add(&i)?;
        let word = format!("test-Привет-🌊-{i}");
        typed.add_net8(Some(&word))?;
        assert_eq!(typed.truthiness(), f.truthiness());
        let flags = (0..100)
            .map(|j| {
                let found = f.contains(&j)?;
                assert_eq!(
                    typed.contains_net8(Some(&format!("test-Привет-🌊-{j}")))?,
                    found
                );
                Ok(flag(found))
            })
            .collect::<Result<String>>()?;
        println!("text {:016X} {flags}", f.truthiness().to_bits());
    }
    Ok(())
}
