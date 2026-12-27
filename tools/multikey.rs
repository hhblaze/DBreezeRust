use dbreeze::{
    Result,
    utils::{
        MultiKeyCodec, MultiKeyConcurrentSortedDictionary, MultiKeyDictionary,
        biser::{Decoder, Encoder},
    },
};
use std::{fs, path::Path, sync::Arc};
type Key = (i32, i32, i32);
type Value = Option<String>;
type Pair = (Key, Value);

fn codec() -> Arc<MultiKeyCodec<Key, Value>> {
    Arc::new(MultiKeyCodec::<Key, Value>::new(
        |rows| {
            let mut out = Encoder::new();
            out.add(rows.len() as i32)?;
            for (&(a, b, c), v) in rows {
                out.add(a)?.add(b)?.add(c)?.add(v.as_deref())?;
            }
            Ok(out.encode())
        },
        |data| {
            let mut d = Decoder::new(data);
            let mut rows = Vec::new();
            let n = d.get::<i32>()?;
            assert!(n >= 0);
            for _ in 0..n {
                rows.push(((d.get()?, d.get()?, d.get()?), d.get()?));
            }
            assert_eq!(d.remaining(), 0);
            Ok(rows)
        },
    ))
}
fn format_rows(rows: &[Pair]) -> String {
    rows.iter()
        .map(|((a, b, c), v)| format!("{a},{b},{c}={}", v.as_deref().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("|")
}
fn sample(path: &Path, name: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let file = format!("{name}.bin");
    let other = fs::read(path.join("net").join(&file))?;
    fs::write(path.join("rust").join(&file), bytes)?;
    assert_eq!(other, bytes, "{name}");
    Ok(other)
}
macro_rules! op {
    (shared,$e:expr) => {
        $e?
    };
    (local,$e:expr) => {
        $e
    };
}
macro_rules! rows {
    (shared,$e:expr) => {
        $e?
    };
    (local,$e:expr) => {
        $e.map(|(k, v)| (*k, v.clone())).collect::<Vec<Pair>>()
    };
}
macro_rules! exercise {
    ($mode:ident,$d:ident,$path:ident,$name:expr) => {
        let mut log = vec![];
        let dump = |label: &str, rows: Vec<Pair>, count: usize| {
            assert_eq!(rows.len(), count);
            format!("{label} {count} {}", format_rows(&rows))
        };
        for (k, v) in [
            ((2, 3, 1), "first"),
            ((1, 1, 1), "one"),
            ((2, 1, 1), "old"),
            ((2, 3, -7), "negative"),
            ((2, 3, 0), "zero"),
            ((-1, 7, 9), "last"),
            ((2, 1, 1), "two"),
        ] {
            op!($mode, $d.add(k, Some(v.to_owned())));
        }
        log.push(dump(
            "seed",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        assert!(op!($mode, $d.contains(&(2, 1, 1))));
        assert!(!op!($mode, $d.contains(&(2, 1, 2))));
        assert_eq!(
            op!($mode, $d.get(&(2, 1, 1))).unwrap().as_deref(),
            Some("two")
        );
        assert!(op!($mode, $d.get(&(1, 1, 2))).is_none());
        for (n, rows) in [
            (0, rows!($mode, $d.get_by_key_start(&()))),
            (1, rows!($mode, $d.get_by_key_start(&(2,)))),
            (2, rows!($mode, $d.get_by_key_start(&(2, 3)))),
            (3, rows!($mode, $d.get_by_key_start(&(2, 3, 1)))),
            (1, rows!($mode, $d.get_by_key_start(&(9,)))),
            (2, rows!($mode, $d.get_by_key_start(&(2, -1)))),
        ] {
            log.push(format!("prefix {n} {}", format_rows(&rows)))
        }
        assert!(op!($mode, $d.remove(&(2, 3, -7))));
        assert_eq!($d.remove_prefix(&(1,))?, 1);
        assert_eq!($d.remove_prefix(&(9, 9))?, 0);
        op!($mode, $d.add((3, 4, 0), Some("new".to_owned())));
        op!($mode, $d.add((2, 3, 4), Some("日本".to_owned())));
        log.push(dump(
            "reuse",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        assert_eq!($d.remove_prefix(&(2, 1))?, 1);
        log.push(dump(
            "cut",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        let data = sample($path, $name, &$d.serialize()?.unwrap())?;
        op!($mode, $d.clear());
        assert_eq!(op!($mode, $d.count()), 0);
        $d.deserialize(&data)?;
        log.push(dump(
            "restored",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        op!($mode, $d.add((7, 8, 9), None));
        assert!(op!($mode, $d.contains(&(7, 8, 9))));
        assert!(op!($mode, $d.get(&(7, 8, 9))).unwrap().is_none());
        assert!(op!($mode, $d.get(&(7, 8, 10))).is_none());
        log.push(dump(
            "null",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        assert_eq!($d.remove_prefix(&())?, 0);
        log.push(dump(
            "empty-prefix",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        assert_eq!($d.remove_prefix(&(7, 8, 9))?, 1);
        log.push(dump(
            "full-prefix",
            rows!($mode, $d.get_all()),
            op!($mode, $d.count()),
        ));
        sample($path, &format!("{}-log", $name), log.join("\n").as_bytes())?;
    };
}
fn local<const SORTED: bool>(path: &Path, name: &str) -> Result<()> {
    let mut bare = MultiKeyDictionary::<Key, Value, SORTED>::new();
    bare.add((7, 8, 9), Some("temp".to_owned()));
    assert!(bare.serialize()?.is_none());
    bare.deserialize(&[1])?;
    assert_eq!(bare.count(), 1);
    let mut d = MultiKeyDictionary::<Key, Value, SORTED>::with_codec(codec());
    exercise!(local, d, path, name);
    let mut copy = d.clone();
    assert_eq!(copy.count(), d.count());
    assert!(copy.get_all().eq(d.get_all()));
    assert_eq!(copy.serialize()?, d.serialize()?);
    copy.clear();
    assert_eq!(d.count(), 5);
    Ok(())
}
fn main() -> Result<()> {
    let arg = std::env::args_os().nth(1).unwrap();
    let path = Path::new(&arg);
    fs::create_dir_all(path.join("rust"))?;
    local::<false>(path, "plain")?;
    local::<true>(path, "sorted")?;
    let bare = MultiKeyConcurrentSortedDictionary::<Key, Value>::new();
    bare.add((7, 8, 9), Some("temp".to_owned()))?;
    assert!(bare.serialize()?.is_none());
    bare.deserialize(&[1])?;
    assert_eq!(bare.count()?, 1);
    let d = MultiKeyConcurrentSortedDictionary::with_codec(codec());
    exercise!(shared, d, path, "concurrent");
    println!("PASS Rust multi-key dictionaries, iteration order and serialized bytes");
    Ok(())
}
