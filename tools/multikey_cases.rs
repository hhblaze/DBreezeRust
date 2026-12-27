//! Multi-key dictionaries, state after each mutation, and CLR overloads.
use dbreeze::{
    Result,
    utils::{
        FieldError, MultiKeyConcurrentSortedDictionary as Shared, MultiKeyDictionary as Tree,
        multi_key::{DictionaryError, KeyPart, MultiKey},
    },
};
use std::io;

type Key = (i32, i32, i32);
type Value = Option<String>;
type Pair = (Key, Value);
type Decoded = Option<Vec<Result<Pair>>>;

fn status(e: io::Error) -> &'static str {
    if let Some(err) = dbreeze::utils::LockError::from_io(&e) {
        return err.exception_name();
    }
    if let Some(err) = FieldError::from_io(&e) {
        return err.exception_name();
    }
    if let Some(err) = e
        .get_ref()
        .and_then(|v| v.downcast_ref::<DictionaryError>())
    {
        return match err {
            DictionaryError::Disposed => "ObjectDisposedException",
            _ => "Exception",
        };
    }
    if e.kind() == io::ErrorKind::Unsupported {
        return "NotSupportedException";
    }
    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    "InvalidDataException"
}
fn outcome<T>(r: Result<T>) -> &'static str {
    match r {
        Ok(_) => "ok",
        Err(e) => status(e),
    }
}
fn show(value: bool) -> &'static str {
    if value { "True" } else { "False" }
}
fn view(value: &Value) -> &str {
    value.as_deref().unwrap_or("~")
}
fn values(rows: Vec<Pair>) -> String {
    rows.into_iter()
        .map(|((a, b, c), v)| format!("{a},{b},{c}={}", view(&v)))
        .collect::<Vec<_>>()
        .join("|")
}
fn arity<K: MultiKey + Clone>(key: K) -> Result<()> {
    fn check<K: MultiKey>(k: &K) -> bool {
        (0..K::WIDTH).all(|i| k.part(i).any().downcast_ref::<i32>() == Some(&(i as i32 + 1)))
    }
    fn ordinary<K: MultiKey + Clone, const SORTED: bool>(key: &K) -> Result<i32> {
        let mut m = Tree::<K, i32, SORTED>::new_net8()?;
        m.add(key.clone(), 42);
        assert!(check(m.get_all().next().unwrap().0));
        Ok(m.get_or_default(key))
    }
    let concurrent = || -> Result<i32> {
        let m = Shared::<K, i32>::new_net8()?;
        m.add(key.clone(), 42)?;
        assert!(check(&m.get_all()?[0].0));
        m.get_or_default(&key)
    };
    for (name, result) in [
        ("plain", ordinary::<_, false>(&key)),
        ("sorted", ordinary::<_, true>(&key)),
        ("concurrent", concurrent()),
    ] {
        let v = result.map_or_else(|e| status(e).to_owned(), |v| v.to_string());
        println!("{name}-arity {} {v}", K::WIDTH);
    }
    Ok(())
}

trait Store {
    fn count(&self) -> Result<usize>;
    fn add(&mut self, k: Key, v: Value) -> Result<()>;
    fn clear(&mut self) -> Result<()>;
    fn remove(&mut self, k: &Key) -> Result<()>;
    fn cut(&mut self, p: Option<&[KeyPart]>) -> Result<usize>;
    fn contains(&self, k: &Key) -> Result<bool>;
    fn get(&self, k: &Key) -> Result<Option<Value>>;
    fn item(&self, k: &Key) -> Result<Value>;
    fn all(&self) -> Result<Vec<Pair>>;
    fn timed_prefix<'a>(
        &'a self,
        p: Option<&'a [KeyPart<'a>]>,
    ) -> Result<Box<dyn Iterator<Item = Result<Pair>> + 'a>>;
    fn prefix(&self, p: Option<&[KeyPart]>) -> Result<Vec<Pair>>;
    fn load(&mut self, op: &str) -> Result<()>;
    fn encode(&self, codec: &Codec) -> Result<Option<Vec<u8>>>;
    fn decode(&mut self, bytes: Option<&[u8]>, codec: &Codec) -> Result<()>;
}
fn decoder(op: &str) -> Result<Decoded> {
    let error = || io::Error::from(io::ErrorKind::InvalidData);
    let first = || Ok(((3, 4, 5), Some("abc".to_owned())));
    match op {
        "throw" => Err(error()),
        "after" => Ok(Some(vec![first(), Err(error())])),
        "null" => Ok(None),
        "normal" => Ok(Some(vec![
            first(),
            Ok(((3, 4, 5), Some("again".to_owned()))),
        ])),
        _ => unreachable!(),
    }
}
impl<const SORTED: bool> Store for Tree<Key, Value, SORTED> {
    fn count(&self) -> Result<usize> {
        Ok(self.count())
    }
    fn add(&mut self, k: Key, v: Value) -> Result<()> {
        self.add(k, v);
        Ok(())
    }
    fn clear(&mut self) -> Result<()> {
        self.clear();
        Ok(())
    }
    fn remove(&mut self, k: &Key) -> Result<()> {
        self.remove(k);
        Ok(())
    }
    fn cut(&mut self, p: Option<&[KeyPart]>) -> Result<usize> {
        self.remove_prefix_net8(p)
    }
    fn contains(&self, k: &Key) -> Result<bool> {
        Ok(self.contains(k))
    }
    fn get(&self, k: &Key) -> Result<Option<Value>> {
        Ok(self.get(k).cloned())
    }
    fn item(&self, k: &Key) -> Result<Value> {
        Ok(self.get_or_default(k))
    }
    fn all(&self) -> Result<Vec<Pair>> {
        Ok(self.get_all().map(|(k, v)| (*k, v.clone())).collect())
    }
    fn prefix(&self, p: Option<&[KeyPart]>) -> Result<Vec<Pair>> {
        self.timed_prefix(p)?.collect()
    }
    fn timed_prefix<'a>(
        &'a self,
        p: Option<&'a [KeyPart<'a>]>,
    ) -> Result<Box<dyn Iterator<Item = Result<Pair>> + 'a>> {
        Ok(Box::new(
            self.iter_by_key_start_net8(p)
                .map(|row| row.map(|(k, v)| (*k, v.clone()))),
        ))
    }
    fn encode(&self, codec: &Codec) -> Result<Option<Vec<u8>>> {
        self.serialize_net8(codec)
    }
    fn decode(&mut self, bytes: Option<&[u8]>, codec: &Codec) -> Result<()> {
        self.deserialize_using_net8(bytes, codec)
    }
    fn load(&mut self, op: &str) -> Result<()> {
        if op == "none" {
            self.deserialize_net8(&[1])
        } else {
            self.deserialize_with_net8(&[1], |_| decoder(op))
        }
    }
}

impl Store for Shared<Key, Value> {
    fn count(&self) -> Result<usize> {
        Ok(self.count()?)
    }
    fn add(&mut self, k: Key, v: Value) -> Result<()> {
        Shared::add(self, k, v)?;
        Ok(())
    }
    fn clear(&mut self) -> Result<()> {
        Shared::clear(self)
    }
    fn remove(&mut self, k: &Key) -> Result<()> {
        Shared::remove(self, k)?;
        Ok(())
    }
    fn cut(&mut self, p: Option<&[KeyPart]>) -> Result<usize> {
        self.remove_prefix_net8(p)
    }
    fn contains(&self, k: &Key) -> Result<bool> {
        self.contains(k)
    }
    fn get(&self, k: &Key) -> Result<Option<Value>> {
        self.get(k)
    }
    fn item(&self, k: &Key) -> Result<Value> {
        self.get_or_default(k)
    }
    fn all(&self) -> Result<Vec<Pair>> {
        self.get_all()
    }
    fn prefix(&self, p: Option<&[KeyPart]>) -> Result<Vec<Pair>> {
        self.get_by_key_start_net8(p)
    }
    fn timed_prefix<'a>(
        &'a self,
        p: Option<&'a [KeyPart<'a>]>,
    ) -> Result<Box<dyn Iterator<Item = Result<Pair>> + 'a>> {
        Ok(Box::new(self.get_by_key_start_net8(p)?.into_iter().map(Ok)))
    }
    fn encode(&self, codec: &Codec) -> Result<Option<Vec<u8>>> {
        self.serialize_snapshot_net8(codec)
    }
    fn decode(&mut self, bytes: Option<&[u8]>, codec: &Codec) -> Result<()> {
        self.deserialize_using_net8(bytes, codec)
    }
    fn load(&mut self, op: &str) -> Result<()> {
        if op == "none" {
            self.deserialize_net8(&[1])
        } else {
            self.deserialize_with_net8(&[1], |_| decoder(op))
        }
    }
}
fn trace(label: &str, d: &mut impl Store) -> Result<()> {
    let mut state = 0x9e3779b9_u32;
    for i in 0..4096 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let (a, b, c) = (
            ((state >> 24) % 4) as i32,
            ((state >> 16) % 5) as i32,
            ((state >> 8) % 6) as i32,
        );
        let k = (a, b, c);
        let value = (i % 7 != 0).then(|| i.to_string());
        if i % 53 == 0 {
            d.clear()?;
        }
        let path: [KeyPart; 4] = [Some(&a), Some(&b), Some(&c), Some(&0)];
        match (state >> 12) % 9 {
            0 => d.remove(&k)?,
            1 => {
                d.cut(Some(&path[..2]))?;
            }
            2 => {
                d.cut(Some(&path[..1]))?;
            }
            3 => {
                d.cut(Some(&path[..3]))?;
            }
            _ => d.add(k, value)?,
        }
        let current = d.get(&k)?;
        println!(
            "{label}-rows {i} {} {} {} {} {} {} {}",
            d.count()?,
            show(d.contains(&k)?),
            show(current.is_some()),
            view(&current.unwrap_or_default()),
            view(&d.item(&k)?),
            view(&d.item(&k)?),
            values(d.all()?)
        );
        println!(
            "{label}-prefix {i} {}",
            values(d.prefix(Some(&path[..i % 5]))?)
        );
    }
    let parts: [Option<&[KeyPart]>; 15] = [
        None,
        Some(&[]),
        Some(&[Some(&1)]),
        Some(&[Some(&1), Some(&2)]),
        Some(&[Some(&1), Some(&2), Some(&3)]),
        Some(&[Some(&1), Some(&2), Some(&-99), Some(&0)]),
        Some(&[Some(&1), Some(&2), None, None]),
        Some(&[Some(&1_i64)]),
        Some(&[Some(&1), Some(&2_i64)]),
        Some(&[Some(&7), Some(&2_i64)]),
        Some(&[Some(&1), Some(&2), Some(&3_i64)]),
        Some(&[None]),
        Some(&[Some(&1), None]),
        Some(&[Some(&7), None]),
        Some(&[Some(&1), Some(&2), None]),
    ];
    for mode in 0..4 {
        for (i, p) in parts.iter().copied().enumerate() {
            d.clear()?;
            if mode != 0 {
                d.add((1, 2, 3), Some("a".into()))?;
                d.add((1, 2, 4), Some("b".into()))?;
                d.add((1, 3, 5), Some("c".into()))?;
                if mode == 2 {
                    d.cut(Some(&[Some(&1)]))?;
                }
                if mode == 3 {
                    d.remove(&(1, 2, 3))?;
                    d.remove(&(1, 2, 4))?;
                    d.remove(&(1, 3, 5))?;
                }
            }
            let mut phase = "call";
            let selection = d.timed_prefix(p).and_then(|iter| {
                phase = "iterate";
                let rows = iter.collect::<Result<Vec<_>>>()?;
                phase = "done";
                Ok(rows)
            });
            println!("{label}-timing {mode} {i} {phase}");
            let read = selection.map_or_else(|e| status(e).to_owned(), values);
            let remove = outcome(d.cut(p));
            println!(
                "{label}-part {mode} {i} {read} {remove} {} {}",
                d.count()?,
                values(d.all()?)
            );
        }
    }
    for op in ["throw", "after", "null", "none", "normal"] {
        d.clear()?;
        d.add((1, 2, 3), Some("a".into()))?;
        d.add((1, 2, 4), Some("b".into()))?;
        let result = outcome(d.load(op));
        println!(
            "{label}-decode {op} {result} {} {}",
            d.count()?,
            values(d.all()?)
        );
    }
    Ok(())
}
fn fields<const SORTED: bool>(label: &str, d: &mut Tree<Key, Value, SORTED>) -> Result<()> {
    use std::sync::Arc;
    let shared = Arc::new(dbreeze::utils::DbReaderWriterLock::new());
    let missing = d.sync.is_none();
    d.sync = Some(shared.clone());
    let _guard = shared.enter_write_lock()?;
    for count in [i64::MIN, -1, 0, 1, i64::MAX] {
        d.add((1, 2, 3), Some("first".into()));
        d.set_count_net8(count);
        d.add((1, 2, 3), Some("replace".into()));
        let replaced = d.count_net8();
        d.add((1, 2, 4), Some("second".into()));
        let added = d.count_net8();
        let rows = values(d.all()?);
        d.remove_prefix(&(1, 2))?;
        let removed = d.count_net8();
        d.clear();
        println!(
            "{label}-fields {count} {} {} {replaced} {added} {rows} {removed} {}",
            show(missing),
            show(Arc::ptr_eq(&shared, d.sync.as_ref().unwrap())),
            d.count_net8()
        );
    }
    d.sync = None;
    Ok(())
}
type NullKey = (Option<i32>, Option<i32>, Option<i32>);
trait NullableStore {
    fn insert_key(&mut self, key: NullKey, v: i32) -> Result<()>;
    fn rows(&self, parts: Option<&[KeyPart<'_>]>) -> Result<Vec<(Key, i32)>>;
    fn reset(&mut self) -> Result<()>;
    fn len(&self) -> i64;
}
impl<const SORTED: bool> NullableStore for Tree<Key, i32, SORTED> {
    fn insert_key(&mut self, k: NullKey, v: i32) -> Result<()> {
        self.add_net8(k, v).map(|_| ())
    }
    fn rows(&self, p: Option<&[KeyPart<'_>]>) -> Result<Vec<(Key, i32)>> {
        let Some(p) = p else {
            return Ok(self.get_all().map(|(k, v)| (*k, *v)).collect());
        };
        Ok(self
            .get_by_key_start_net8(Some(p))?
            .map(|(k, v)| (*k, *v))
            .collect())
    }
    fn reset(&mut self) -> Result<()> {
        self.clear();
        Ok(())
    }
    fn len(&self) -> i64 {
        self.count_net8()
    }
}
impl NullableStore for Shared<Key, i32> {
    fn insert_key(&mut self, k: NullKey, v: i32) -> Result<()> {
        self.add_net8(k, v).map(|_| ())
    }
    fn rows(&self, p: Option<&[KeyPart<'_>]>) -> Result<Vec<(Key, i32)>> {
        if p.is_none() {
            self.get_all()
        } else {
            self.get_by_key_start_net8(p)
        }
    }
    fn reset(&mut self) -> Result<()> {
        self.clear()
    }
    fn len(&self) -> i64 {
        self.count().unwrap() as i64
    }
}
fn nullable_keys(label: &str, mut store: impl NullableStore) -> Result<()> {
    for mask in 0..8 {
        for mode in 0..4 {
            store.reset()?;
            if mode == 1 || mode == 3 {
                store.insert_key((Some(2), Some(7), Some(5)), 55)?;
            }
            if mode == 2 || mode == 3 {
                store.insert_key((Some(2), Some(2), Some(4)), 66)?;
            }
            for (n, key) in [
                (
                    (mask & 1 == 0).then_some(2),
                    (mask & 2 == 0).then_some(2),
                    (mask & 4 == 0).then_some(4),
                ),
                (Some(1), Some(1), Some(1)),
                (Some(2), Some(1), Some(1)),
                (Some(2), Some(2), Some(3)),
                (Some(2), Some(2), Some(4)),
                (Some(2), Some(2), Some(4)),
            ]
            .into_iter()
            .enumerate()
            {
                let result = outcome(store.insert_key(key, n as i32 + 1));
                let text = |parts: Option<&[KeyPart<'_>]>| {
                    store.rows(parts).map_or_else(
                        |e| status(e).to_owned(),
                        |rows| {
                            rows.into_iter()
                                .map(|((a, b, c), v)| format!("{a},{b},{c}={v}"))
                                .collect::<Vec<_>>()
                                .join("|")
                        },
                    )
                };
                println!(
                    "{label}-insert {mask} {mode} {n} {result} {} [{}] [{}] [{}] [{}]",
                    store.len(),
                    text(None),
                    text(Some(&[Some(&2)])),
                    text(Some(&[Some(&2), Some(&2), Some(&4)])),
                    text(Some(&[Some(&2), None]))
                );
            }
        }
    }
    Ok(())
}
type Codec = dbreeze::utils::Net8MultiKeyCodec<Key, Value>;
fn hex(bytes: Option<&[u8]>) -> String {
    bytes.map_or("null".into(), |bytes| {
        format!(
            "x{}",
            bytes.iter().map(|b| format!("{b:02X}")).collect::<String>()
        )
    })
}
fn codecs(label: &str, mut d: impl Store) -> Result<()> {
    use std::sync::{Arc, Mutex};
    let mut codec = Codec::default();
    for n in 0..8 {
        d.clear()?;
        for i in 0..n {
            d.add((i % 3, i % 2, 7 - i), (i % 4 != 0).then(|| format!("v{i}")))?;
        }
        for op in ["none", "null", "throw", "one", "all", "twice", "empty"] {
            let record = Arc::new(Mutex::new((0, "-".to_owned())));
            let state = record.clone();
            codec.byte_array_serializator = if op == "none" {
                None
            } else {
                Some(Arc::new(move |source| {
                    let mut record = state.lock().unwrap();
                    record.0 += 1;
                    match op {
                        "throw" => return Err(io::ErrorKind::InvalidData.into()),
                        "null" => return Ok(None),
                        "empty" => return Ok(Some(Vec::new())),
                        _ => {}
                    }
                    let read = || {
                        values(
                            source
                                .iter()
                                .take(if op == "one" { 1 } else { usize::MAX })
                                .map(|(k, v)| (*k, v.clone()))
                                .collect(),
                        )
                    };
                    record.1 = read();
                    if op == "twice" {
                        record.1.push(';');
                        record.1.push_str(&read());
                    }
                    Ok(Some(record.1.as_bytes().to_vec()))
                }))
            };
            let result = d
                .encode(&codec)
                .map_or_else(|e| status(e).to_owned(), |b| hex(b.as_deref()));
            let record = record.lock().unwrap();
            println!(
                "{label}-encode {n} {op} {} [{}] {result} [{}]",
                record.0,
                record.1,
                values(d.all()?)
            );
        }
    }
    for bytes in [None, Some(&[][..]), Some(&[1, 2, 3][..])] {
        for op in ["none", "null", "throw", "zero", "one", "after", "many"] {
            d.clear()?;
            d.add((1, 2, 3), Some("old".into()))?;
            let record = Arc::new(Mutex::new((0, "-".to_owned())));
            let state = record.clone();
            codec.byte_array_de_serializator = if op == "none" {
                None
            } else {
                Some(Arc::new(move |data| {
                    let mut record = state.lock().unwrap();
                    record.0 += 1;
                    record.1 = hex(data);
                    let mut items = vec![Ok(((3, 2, 1), Some("one".into())))];
                    match op {
                        "throw" => return Err(io::ErrorKind::InvalidData.into()),
                        "null" => return Ok(None),
                        "zero" => items.clear(),
                        "after" => items.push(Err(io::ErrorKind::InvalidData.into())),
                        "many" => {
                            items.push(Ok(((2, 1, 1), None)));
                            items.push(Ok(((3, 2, 1), Some("new".into()))));
                        }
                        _ => {}
                    }
                    Ok(Some(Box::new(items.into_iter())))
                }))
            };
            let result = outcome(d.decode(bytes, &codec));
            let record = record.lock().unwrap();
            println!(
                "{label}-load {op} {} {} {} {result} {} [{}]",
                hex(bytes),
                record.0,
                record.1,
                d.count()?,
                values(d.all()?)
            );
        }
    }
    Ok(())
}

fn reentry() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let c = Arc::new(Shared::<Key, Value>::new_net8()?);
    c.add((9, 9, 9), Some("old".into()))?;
    let read = c.clone();
    let mut codec = Codec {
        byte_array_serializator: Some(Arc::new(move |_| {
            read.count()?;
            Ok(Some(vec![]))
        })),
        ..Default::default()
    };
    println!(
        "reentry read {} {}",
        outcome(c.serialize_snapshot_net8(&codec)),
        c.count()?
    );
    let load = c.clone();
    let before = Arc::new(AtomicUsize::new(usize::MAX));
    let seen = before.clone();
    codec.byte_array_de_serializator = Some(Arc::new(move |_| {
        seen.store(load.count()?, Ordering::Relaxed);
        let inner = load.clone();
        let first = std::iter::once(Ok(((7, 8, 9), Some("first".into()))));
        let next = std::iter::once_with(move || Ok(((8, 9, 0), Some(inner.count()?.to_string()))));
        Ok(Some(Box::new(first.chain(next))))
    }));
    let result = outcome(c.deserialize_using_net8(None, &codec));
    println!(
        "reentry write {} {result} {} {}",
        before.load(Ordering::Relaxed),
        c.count()?,
        values(c.get_all()?)
    );
    c.dispose();
    codec.byte_array_de_serializator = Some(Arc::new(|_| Err(io::ErrorKind::InvalidData.into())));
    println!(
        "reentry disposed {} {}",
        outcome(c.deserialize_using_net8(Some(&[]), &codec)),
        outcome(c.serialize_snapshot_net8(&codec))
    );
    Ok(())
}
#[derive(Default)]
struct SharedValue {
    value: i32,
    peer: Link,
}
type Link = Option<std::sync::Arc<std::sync::RwLock<SharedValue>>>;
impl dbreeze::utils::DeepCopy for SharedValue {
    fn copy_with(&self, copies: &mut dbreeze::utils::DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(Self {
            value: self.value,
            peer: self.peer.copy_with(copies)?,
        })
    }
}
fn clones<const SORTED: bool>(label: &str) -> Result<()> {
    use std::sync::{Arc, RwLock};
    fn same<T>(x: &Option<Arc<T>>, y: &Option<Arc<T>>) -> bool {
        match (x, y) {
            (None, None) => true,
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            _ => false,
        }
    }
    fn peer(x: &Link) -> Link {
        x.as_ref().and_then(|v| v.read().unwrap().peer.clone())
    }
    fn val(x: &Link) -> i32 {
        x.as_ref().map_or(-1, |v| v.read().unwrap().value)
    }
    for sync in [false, true] {
        for state in 0..5 {
            for count in [0, -7, i64::MAX, 3] {
                let mut d = Tree::<Key, Link, SORTED>::new_net8()?;
                let (a, b, c) = ((1, 2, 3), (1, 2, 4), (2, 2, 3));
                let first = Arc::new(RwLock::new(SharedValue {
                    value: 7,
                    peer: None,
                }));
                let second = Arc::new(RwLock::new(SharedValue {
                    value: 9,
                    peer: Some(first.clone()),
                }));
                first.write().unwrap().peer = Some(second.clone());
                if state != 0 {
                    d.add(a, Some(first.clone()));
                    d.add(b, Some(first.clone()));
                    d.add(c, Some(second));
                    match state {
                        2 => {
                            d.remove(&c);
                        }
                        3 => {
                            d.clear();
                        }
                        4 => {
                            d.add(c, None);
                        }
                        _ => {}
                    }
                }
                d.sync = sync.then(|| Arc::new(dbreeze::utils::DbReaderWriterLock::new()));
                d.set_count_net8(count);
                let copy = d.clone_net8()?;
                let fetch = |k| copy.get(&k).cloned().flatten();
                let (left, right, item) = (fetch(a), fetch(b), fetch(c));
                if let Some(node) = &left {
                    node.write().unwrap().value += 1;
                }
                let bits = u8::from(copy.sync.is_some())
                    | (u8::from(same(&d.sync, &copy.sync)) << 1)
                    | (u8::from(same(&left, &Some(first.clone()))) << 2)
                    | (u8::from(same(&left, &right)) << 3)
                    | (u8::from(same(&peer(&left), &item)) << 4)
                    | (u8::from(same(&peer(&peer(&left)), &left)) << 5)
                    | (u8::from(copy.contains(&c)) << 6);
                println!(
                    "{label}-clone {} {state} {count} {} {bits} {} {} {} {}",
                    u8::from(sync),
                    copy.count_net8(),
                    first.read().unwrap().value,
                    val(&left),
                    val(&right),
                    val(&item)
                );
                first.write().unwrap().peer = None;
                if let Some(node) = left {
                    node.write().unwrap().peer = None;
                }
            }
        }
    }
    Ok(())
}
fn clone_walk<const SORTED: bool>(label: &str) -> Result<()> {
    use std::sync::Arc;
    fn show_result(r: Result<String>) -> String {
        r.unwrap_or_else(|e| status(e).to_owned())
    }
    fn gather<'a>(rows: impl Iterator<Item = (&'a Key, &'a Value)>) -> String {
        values(rows.map(|(k, v)| (*k, v.clone())).collect())
    }
    fn serialize<const SORTED: bool>(tree: &Tree<Key, Value, SORTED>, consume: bool) -> String {
        let codec = Codec {
            byte_array_serializator: Some(Arc::new(move |source| {
                let s = if consume {
                    gather(source.iter())
                } else {
                    "-".to_owned()
                };
                Ok(Some(s.into_bytes()))
            })),
            ..Codec::default()
        };
        show_result(
            tree.serialize_net8(&codec)
                .map(|v| String::from_utf8(v.unwrap()).unwrap()),
        )
    }
    for state in 0..5 {
        for op in 0..8 {
            let mut original = Tree::<Key, Value, SORTED>::new_net8()?;
            if state > 0 {
                for (k, v) in [
                    ((2, 1, 1), Some("a")),
                    ((1, 1, 1), Some("b")),
                    ((3, 1, 2), None),
                    ((2, 1, 3), Some("c")),
                    ((2, 1, 4), Some("d")),
                ] {
                    original.add(k, v.map(str::to_owned));
                }
                if state == 2 {
                    original.remove(&(2, 1, 3));
                    original.remove(&(1, 1, 1));
                    original.remove_prefix(&(3,))?;
                }
                if state == 3 {
                    original.clear();
                }
            }
            let mut d = original.clone_net8()?;
            if state == 2 || state == 4 {
                d.add((4, 2, 2), Some("x".into()));
                d.add((2, 1, 2), Some("y".into()));
                d.add((1, 1, 5), Some("z".into()));
            }
            let before = serialize(&d, false);
            let probe = match op {
                0 => serialize(&d, true),
                1 => show_result(d.get_all_net8().map(gather)),
                2 => show_result(d.get_by_key_start_net8(Some(&[Some(&2)])).map(gather)),
                3 => show_result(d.get_by_key_start_net8(Some(&[Some(&5)])).map(gather)),
                4 => show_result(
                    d.get_by_key_start_net8(Some(&[Some(&2), Some(&1), Some(&1)]))
                        .map(gather),
                ),
                5 => show_result(d.get_by_key_start_net8(Some(&[Some(&2), None])).map(gather)),
                6 => view(&d.get_or_default(&(2, 1, 1))).to_owned(),
                _ => show(d.contains(&(2, 1, 1))).to_owned(),
            };
            let after = serialize(&d, true);
            d.clear();
            d.add((5, 2, 1), Some("new".into()));
            let again = serialize(&d, true);
            let rows = show_result(d.get_all_net8().map(gather));
            println!(
                "{label}-clone-walk {state} {op} [{before}] [{probe}] [{after}] [{again}] [{rows}] {}",
                original.count_net8()
            );
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    clone_walk::<false>("plain")?;
    clone_walk::<true>("sorted")?;
    clones::<false>("plain")?;
    clones::<true>("sorted")?;
    nullable_keys("plain", Tree::<Key, i32, false>::new_net8()?)?;
    nullable_keys("sorted", Tree::<Key, i32, true>::new_net8()?)?;
    nullable_keys("concurrent", Shared::<Key, i32>::new_net8()?)?;
    arity((1,))?;
    arity((1, 2))?;
    arity((1, 2, 3))?;
    arity((1, 2, 3, 4))?;
    arity((1, 2, 3, 4, 5))?;
    arity((1, 2, 3, 4, 5, 6))?;
    arity((1, 2, 3, 4, 5, 6, 7))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15))?;
    arity((1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16))?;
    let mut plain = Tree::<Key, Value, false>::new_net8()?;
    let mut sorted = Tree::<Key, Value, true>::new_net8()?;
    fields("plain", &mut plain)?;
    fields("sorted", &mut sorted)?;
    trace("plain", &mut plain)?;
    trace("sorted", &mut sorted)?;
    let mut c = Shared::new_net8()?;
    trace("concurrent", &mut c)?;
    codecs("plain", Tree::<Key, Value, false>::new_net8()?)?;
    codecs("sorted", Tree::<Key, Value, true>::new_net8()?)?;
    codecs("concurrent", Shared::<Key, Value>::new_net8()?)?;
    reentry()?;
    let old = c.get_all()?;
    c.dispose();
    c.dispose();
    println!(
        "dispose {} {} {} {} {}",
        values(old),
        outcome(c.count()),
        outcome(c.get_all()),
        outcome(c.add((1, 2, 3), Some("v".into()))),
        outcome(c.clear())
    );
    println!(
        "dispose {} {}",
        outcome(c.deserialize_net8(&[])),
        show(c.serialize()?.is_none())
    );
    Ok(())
}
