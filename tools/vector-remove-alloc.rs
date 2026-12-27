// Allocation traffic for soft deletes. No timing is inferred from this run.
use bench_alloc::allocated;
use dbreeze::{DBreezeEngine, Result, data_types::to_index};
fn integer(mut v: u64, b: &mut Vec<u8>) {
    v <<= 1;
    while v >= 128 {
        b.push((v as u8) | 128);
        v >>= 7;
    }
    b.push(v as u8);
}
fn main() -> Result<()> {
    for width in [10000, 100, 10] {
        let engine = DBreezeEngine::memory()?;
        {
            let mut t = engine.get_transaction()?;
            for b in 0..10000_i32 / width {
                let mut meta = vec![];
                for n in [b, 0, width, 0] {
                    integer(n as u64, &mut meta);
                }
                t.insert("v", to_index(3, &[&b])?, meta)?;
                for i in 0..width {
                    let id = (b * width + i) as i64;
                    let k = to_index(2, &[&b, &i])?;
                    let mut node = vec![0u8, 2, 0, 0, 0];
                    integer(i as u64, &mut node);
                    integer(id as u64, &mut node);
                    node.extend([0, 0, 0]);
                    t.insert("v", to_index(4, &[&id])?, k[1..].to_vec())?;
                    t.insert("v", k, node)?;
                }
            }
            t.commit()?;
        }
        for clr in [false, true] {
            for take in [1, 256, 10000] {
                let ids = (0..take)
                    .rev()
                    .map(|x| (x * 769_i64) % 10000)
                    .collect::<Vec<_>>();
                for trial in 0..=5 {
                    let mut t = engine.get_transaction()?;
                    assert_eq!(t.vectors_count("v", false)?, 10000);
                    let before = allocated();
                    if clr {
                        t.vectors_remove_net8::<f32>("v", Some(&ids), None)?;
                    } else {
                        t.vectors_remove("v", &ids)?;
                    }
                    let bytes = allocated() - before;
                    assert_eq!(t.vectors_count("v", true)?, take as u64);
                    assert_eq!(t.vectors_count("v", false)?, 10000 - take as u64);
                    if take == 10000 {
                        let mut n = 0;
                        for row in t.select_forward::<Vec<u8>, Vec<u8>>("v")? {
                            let row = row?;
                            if row.key[0] == 2 {
                                let node = row.value_bytes()?.unwrap();
                                assert_eq!(node[node.len() - 3], 1);
                                n += 1;
                            }
                        }
                        assert_eq!(n, take);
                    }
                    t.rollback();
                    if trial > 0 {
                        println!("{width} {clr} {take} {trial} {bytes}");
                    }
                }
            }
        }
        assert_eq!(engine.get_transaction()?.vectors_count("v", false)?, 10000);
    }
    Ok(())
}
