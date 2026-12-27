//! Count bytes requested from the allocator in direct memory storage.
//! Inputs, verification, rollback and printing are outside each sample.
use bench_alloc::allocated;
use dbreeze::{
    Configuration, Result,
    liana_trie::{LTrie, LTrieRow},
    storage::{Storage, StorageLayer, TrieSettings},
};
use std::hint::black_box;

fn sample(width: usize, slots: usize) -> Result<()> {
    let mut store = StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?;
    let payload = vec![0; slots * width];
    store.table_write_to_the_end(&payload)?;
    store.commit()?;
    let mut edit = vec![0; width];
    #[cfg(not(baseline))]
    let mut read = vec![0; width];
    // Exactly 400 operations between resets. The random-write flush
    // thresholds must not be crossed, even for the widest field.
    let count = 400;
    let rounds = 50;
    for trial in -1..5 {
        for op in ["overwrite", "read", "read_into"] {
            #[cfg(baseline)]
            if op == "read_into" {
                continue;
            }
            let mut total = 0;
            for _ in 0..rounds {
                // Pre-populate every slot once so an exact replacement can reuse it.
                for slot in 0..slots {
                    store.table_write_by_offset(64 + slot * width, &edit)?;
                }
                let before = allocated();
                for i in 0..count {
                    let pos = 64 + (i % slots) * width;
                    match op {
                        "overwrite" => {
                            edit[0] = i as u8;
                            store.table_write_by_offset(black_box(pos), black_box(&edit))?;
                        }
                        "read" => {
                            black_box(store.table_read(false, black_box(pos), width)?);
                        }
                        #[cfg(not(baseline))]
                        "read_into" => {
                            let n = store.table_read_into(
                                false,
                                black_box(pos),
                                black_box(&mut read),
                            )?;
                            assert_eq!(n, width);
                            black_box(&read);
                        }
                        _ => unreachable!(),
                    }
                }
                total += allocated() - before;
                if op == "overwrite" {
                    for i in count - slots..count {
                        let bytes = store.table_read(false, 64 + (i % slots) * width, width)?;
                        assert_eq!(bytes[0], i as u8);
                        assert_eq!(bytes[1..], edit[1..]);
                    }
                }
                #[cfg(not(baseline))]
                if op == "read_into" {
                    assert_eq!(read, edit)
                }
                store.rollback()?;
                assert_eq!(store.length(), 64 + payload.len() as u64);
            }
            if trial >= 0 {
                println!("{width},{slots},{op},{trial},{},{total}", count * rounds)
            }
        }
    }
    Ok(())
}
fn link_sample(reserve: bool) -> Result<()> {
    let mut store = LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?;
    if reserve {
        store.add(b"key", Some(&[1; 64]), false)?;
    }
    let (ptr, _) = store.add(b"key", Some(&[7; 16]), false)?;
    store.commit()?;
    assert_eq!(
        store.storage().table_read(true, ptr.as_slice(), 1)?,
        [u8::from(reserve)]
    );
    let root = store.get_trie_read_node();
    let row = LTrieRow::from_link(&root, ptr);
    assert_eq!(row.get_partial_value(3, 8, true)?, Some(vec![7; 8]));
    for trial in -1..5 {
        let before = allocated();
        for _ in 0..20000 {
            let value = black_box(&row).get_partial_value(3, 8, true)?;
            assert_eq!(value.as_deref(), Some(&[7; 8][..]));
            black_box(value);
        }
        let bytes = allocated() - before;
        if trial >= 0 {
            println!("8,1,link{},{trial},20000,{bytes}", u8::from(reserve))
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    link_sample(false)?;
    link_sample(true)?;
    for width in [8, 256, 4096] {
        for slots in [1, 32] {
            sample(width, slots)?
        }
    }
    Ok(())
}
