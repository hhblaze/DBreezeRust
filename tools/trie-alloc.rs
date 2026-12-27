//! Allocation traffic and storage growth for one replacement plus Commit.
//! Setup and post-commit verification are outside the measured region.
use bench_alloc::allocated;
use dbreeze::{
    Configuration, Result,
    liana_trie::LTrie,
    storage::{Storage, StorageLayer, TrieSettings},
};

fn main() -> Result<()> {
    for count in [10_000_u32, 100_000, 1_000_000] {
        let mut tree = LTrie::new(StorageLayer::new(
            "memory",
            TrieSettings::default(),
            Configuration::default(),
        )?)?;
        let seed = [7u8; 32];
        for i in 0..count {
            tree.add(&i.to_be_bytes(), Some(&seed), false)?;
        }
        tree.commit()?;
        for (i, op) in ["full", "part", "growth"].into_iter().enumerate() {
            let key = (count / 2 + i as u32).to_be_bytes();
            for run in 0..6 {
                let size = if op == "growth" { 33 + run } else { 32 };
                let data = vec![run as u8; size];
                let end = tree.storage().length();
                let before = allocated();
                let (link, updated) = if op == "part" {
                    let (p, _, u) = tree.add_partially(&key, &data, 0)?;
                    (p, u)
                } else {
                    tree.add(&key, Some(&data), false)?
                };
                tree.commit()?;
                let bytes = allocated() - before;
                let growth = tree.storage().length() - end;
                assert!(updated);
                assert_eq!(tree.count(true), u64::from(count));
                let row = tree.get_key(&key, true, false)?;
                assert_eq!(row.link_to_value(), link);
                assert_eq!(row.value.as_ref(), Some(&data));
                if run > 0 {
                    println!("{count},{op},{},{bytes},{growth}", run - 1);
                }
            }
        }
        let other = tree.get_key(&(count / 2 + 3).to_be_bytes(), true, false)?;
        assert_eq!(other.value.as_deref(), Some(&seed[..]));
    }
    Ok(())
}
