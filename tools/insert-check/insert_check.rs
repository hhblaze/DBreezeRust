use dbreeze::{DBreezeEngine, Result};
use std::time::{Duration, Instant};
const N: usize = 100000;
const CASES: [&str; 4] = ["seq", "kv", "local", "batch"];
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = &args[1];
    let path = &args[2];
    let data: Vec<_> = (0..4096)
        .map(|k| {
            (0..256)
                .map(|j| (k * 31 + j * 17 + (k >> 8)) as u8)
                .collect::<Vec<_>>()
        })
        .collect();
    let value = |k: usize, edited: bool| {
        data[(k + usize::from(edited && k.is_multiple_of(100))) & 4095].as_slice()
    };
    if mode == "write" {
        let bytes = std::fs::read(&args[3])?;
        let mut words = bytes
            .chunks_exact(4)
            .map(|n| i32::from_le_bytes(n.try_into().unwrap()));
        assert_eq!(words.next(), Some(N as i32));
        let random = words.take(N).collect::<Vec<_>>();
        let seq = (0..N as i32).collect::<Vec<_>>();
        let mut local = random.clone();
        local.sort_by_key(|k| k >> 8);
        for measured in [false, true] {
            let folder = if measured {
                path.clone()
            } else {
                format!("{path}-warmup")
            };
            let db = DBreezeEngine::open(folder)?;
            for (name, keys) in CASES.into_iter().zip([&seq, &random, &local, &random]) {
                let warm;
                let order = if measured {
                    keys
                } else {
                    warm = keys
                        .iter()
                        .copied()
                        .filter(|&k| k < 4000)
                        .collect::<Vec<_>>();
                    &warm
                };
                let mut tx = db.get_transaction()?;
                if measured {
                    println!("READY {name}");
                    let mut line = String::new();
                    std::io::stdin().read_line(&mut line)?;
                    assert_eq!(line.trim(), "GO");
                }
                let mut insert = Duration::ZERO;
                let mut commit = Duration::ZERO;
                for chunk in order.chunks(if name == "batch" { 1000 } else { N }) {
                    let begin = Instant::now();
                    for &k in chunk {
                        tx.insert(name, k as i64, data[k as usize & 4095].as_slice())?;
                    }
                    let boundary = Instant::now();
                    tx.commit()?;
                    let stop = Instant::now();
                    insert += boundary - begin;
                    commit += stop - boundary;
                }
                if !measured {
                    continue;
                }
                println!("{name} {} {}", insert.as_nanos(), commit.as_nanos());
                if name == "batch" {
                    use std::io::Write;
                    std::io::stdout().flush()?;
                    // Wait for the controller to terminate us without Drop.
                    loop {
                        std::thread::park();
                    }
                }
            }
        }
        unreachable!();
    }
    assert!(mode == "edit" || mode == "verify");
    let edited = mode == "verify";
    let db = DBreezeEngine::open(path)?;
    for name in CASES {
        let mut tx = db.get_transaction()?;
        tx.values_lazy_loading_is_on = false;
        let mut count = 0;
        for row in tx.select_forward::<i64, Vec<u8>>(name)? {
            let row = row?;
            assert_eq!(row.key, count as i64);
            assert_eq!(row.value()?.unwrap(), value(count, edited));
            count += 1;
        }
        assert_eq!(count, N);
        assert_eq!(tx.count(name)?, N as u64);
        if !edited {
            for i in (0..N).step_by(100) {
                tx.insert(name, i as i64, value(i, true))?;
            }
            tx.commit()?;
            tx.insert(name, 0i64, [1u8])?;
            tx.insert(name, N as i64, [2u8])?;
            tx.rollback();
        }
    }
    println!("PASS {mode}");
    Ok(())
}
