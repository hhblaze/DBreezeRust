//! Deterministic CLR utility vectors. Keep string hashing in utility.rs.
use dbreeze::{
    Result,
    utils::{
        BloomFilter, FastRandom as Generator, FieldError, MurmurHash as Hash,
        bloom::{HashFunction, MissingSecondaryHash},
    },
};
use std::{
    io::{Error, ErrorKind, Read},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

fn error<T>(result: Result<T>) -> &'static str {
    let Err(err) = result else {
        return "ok";
    };
    if let Some(e) = FieldError::from_io(&err) {
        return e.exception_name();
    }
    if err
        .get_ref()
        .is_some_and(|e| e.is::<MissingSecondaryHash>())
    {
        return "InvalidOperationException";
    }
    match err.kind() {
        ErrorKind::Unsupported => "PlatformNotSupportedException",
        ErrorKind::Other => "IOException",
        _ => panic!("{err}"),
    }
}
fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        write!(s, "{b:02X}").unwrap();
    }
    s
}
fn show(value: bool) -> &'static str {
    if value { "True" } else { "False" }
}
fn generators() -> Result<()> {
    let edge = [
        -1473712547,
        212627165,
        57513698,
        481193629,
        877957597,
        873765340,
        -1865412259,
        i32::MIN,
        i32::MAX,
    ];
    for seed in edge.into_iter().chain(-32768..32768) {
        let mut r = Generator::new(seed);
        let word = r.next_uint();
        r.reinitialise(seed);
        let next = r.next_exclusive();
        let after = r.next_uint();
        r.reinitialise(seed);
        let single = r.next_float().to_bits();
        r.reinitialise(seed);
        let real = r.next_double().to_bits();
        r.reinitialise(seed);
        println!(
            "random {seed} {word} {next} {after} {single:08X} {real:016X} {} {} {} {} {} {}",
            r.next_int(),
            r.next_below(0)?,
            r.next_below(i32::MAX)?,
            r.next_range(i32::MIN, i32::MAX)?,
            r.next_range(-20, -20)?,
            r.next_range(-2000000000, 500000000)?
        );
    }
    for seed in edge {
        let mut r = Generator::new(seed);
        println!(
            "invalid {seed} {} {} {} {}",
            error(r.next_bytes_net8(None)),
            error(r.next_below(i32::MIN)),
            error(r.next_range(1, 0)),
            r.next_uint()
        );
        for len in 0..=128 {
            let mut data = vec![0; len];
            r.next_bytes_net8(Some(&mut data))?;
            let bits: String = (0..len % 34)
                .map(|_| if r.next_bool() { '1' } else { '0' })
                .collect();
            r.reinitialise(len as i32);
            println!(
                "bits {seed} {len} {} {bits} {} {}",
                hex(&data),
                show(r.next_bool()),
                r.next_uint()
            );
        }
    }
    for i in 0..4096 {
        let mut generator = Generator::default();
        println!(
            "clock {i} {} {}",
            generator.next_uint(),
            generator.next_uint()
        );
    }
    let mut fresh = Generator::default();
    fresh.reinitialise(1729);
    println!("default {}", fresh.next_uint());
    Ok(())
}

struct Pieces<'a> {
    data: &'a [u8],
    offset: usize,
    limit: usize,
    fail: bool,
}
impl Read for Pieces<'_> {
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        let n = self.limit.min(out.len()).min(self.data.len() - self.offset);
        if n == 0 && self.fail {
            return Err(Error::other("test error"));
        }
        out[..n].copy_from_slice(&self.data[self.offset..self.offset + n]);
        self.offset += n;
        Ok(n)
    }
}
fn registry(initialized: bool) -> Result<()> {
    use dbreeze::{
        data_types::Net8DataTypesConvertor,
        exceptions::{DBreezeErrorCode, DBreezeException},
    };
    struct Meter<'a> {
        input: &'a [u8],
        smallest: usize,
        largest: usize,
        requests: usize,
    }
    impl Read for Meter<'_> {
        fn read(&mut self, out: &mut [u8]) -> Result<usize> {
            self.requests += 1;
            self.smallest = self.smallest.min(out.len());
            self.largest = self.largest.max(out.len());
            self.input.read(out)
        }
    }
    let pattern: Vec<_> = (0..1048583).map(|i| (i * 151 + 19) as u8).collect();
    let mut converter = Net8DataTypesConvertor::default();
    if initialized {
        converter.initialize()?;
    }
    for mode in 0..6 {
        for n in [
            0, 1, 2, 3, 7, 10, 15, 16, 17, 16383, 16384, 16385, 1048575, 1048576, 1048577, 1048583,
        ] {
            let mut reader = Meter {
                input: &pattern[n.min(2)..n],
                smallest: usize::MAX,
                largest: 0,
                requests: 0,
            };
            let mut calls = Vec::new();
            let mut emit = |number: u64| -> Result<Option<Vec<u8>>> {
                calls.push(format!("{number:016X}"));
                if mode == 2 || mode == 3 && calls.len() == 1 {
                    return Ok(None);
                }
                if mode == 4 || mode == 5 && calls.len() == 2 {
                    return Err(FieldError::Format.into());
                }
                Ok(Some(vec![
                    calls.len() as u8,
                    (number >> 32) as u8,
                    number as u8,
                ]))
            };
            let output = Hash::mixed_128_stream_with_converter(
                Some(&mut reader),
                &converter,
                if mode == 0 { None } else { Some(&mut emit) },
            );
            let (kind, bytes) = match output {
                Ok(data) => ("ok", hex(&data)),
                Err(e)
                    if DBreezeException::from_io(&e)
                        .is_some_and(|x| x.code == DBreezeErrorCode::UnsupportedType) =>
                {
                    ("DBreezeException", "-".to_owned())
                }
                Err(e) => (error::<()>(Err(e)), "-".to_owned()),
            };
            println!(
                "registry {} {mode} {n} {kind} [{bytes}] {} {} {} {} [{}]",
                show(initialized),
                n - reader.input.len(),
                reader.requests,
                reader.smallest,
                reader.largest,
                calls.join(",")
            );
        }
    }
    Ok(())
}
fn hashes() -> Result<()> {
    println!(
        "null {} {} {} {}",
        error(Hash::murmur_hash3_net8(None, 42)),
        error(Hash::mixed_64_net8(None)),
        error(Hash::mixed_128_net8(None)),
        error(Hash::mixed_128_stream_net8(None))
    );
    let data: Vec<_> = (0..1048583).map(|i| ((i * 101) ^ (i >> 3)) as u8).collect();
    let print = |bytes: &[u8], seed: u32| -> Result<()> {
        println!(
            "hash {} {seed} {:08X} {:016X} {}",
            bytes.len(),
            Hash::murmur_hash3_net8(Some(bytes), seed)?,
            Hash::mixed_64_net8(Some(bytes))?,
            hex(&Hash::mixed_128_net8(Some(bytes))?)
        );
        Ok(())
    };
    for i in 0..=u16::MAX {
        print(&i.to_le_bytes(), u32::from(i).wrapping_mul(0x9E3779B9))?;
    }
    for n in (0..513).chain([16383, 16384, 16385, 1048575, 1048576, 1048577, 1048583]) {
        print(&data[..n], 42)?;
    }
    for size in [1, 2, 3, 4, 5, 7, 17, 16383, 16384, 16385, 1048576] {
        for offset in 0..5 {
            let n = if size < 100 { 263 } else { data.len() };
            let mut stream = Pieces {
                data: &data[..n],
                offset,
                limit: size,
                fail: false,
            };
            let hash = Hash::mixed_128_stream_net8(Some(&mut stream))?;
            assert_eq!(Hash::mixed_128(&data[offset..n]), hash);
            println!("stream {size} {offset} {} {}", hex(&hash), stream.offset);
        }
        let mut broken = Pieces {
            data: &data[..263],
            offset: 2,
            limit: size,
            fail: true,
        };
        println!(
            "stream {size} {} {}",
            error(Hash::mixed_128_stream(&mut broken)),
            broken.offset
        );
    }
    Ok(())
}

type Filter = BloomFilter<i32>;
fn owners() -> Result<()> {
    use dbreeze::utils::bloom::Net8BloomFilter;
    for (i, key) in ["", "key", "ключ", "🧊"].into_iter().enumerate() {
        let owner = Net8BloomFilter::new();
        let mut a = owner.filter::<String>(64)?;
        let b = owner.filter::<String>(64)?;
        let key = key.to_owned();
        let before = a.contains(&key)?;
        a.add(&key)?;
        println!(
            "bloom-owner {i} {} {} {}",
            u8::from(before),
            u8::from(a.contains(&key)?),
            u8::from(b.contains(&key)?)
        );
    }
    Ok(())
}
fn filters() -> Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let make = || {
        let count = calls.clone();
        move |i: &i32| {
            count.fetch_add(1, Ordering::Relaxed);
            i.wrapping_mul(196613).wrapping_add(1)
        }
    };
    let h = HashFunction::new(make());
    println!(
        "delegate {} {} {} {}",
        h.invoke(&17),
        error(h.begin_invoke(&18, None, None)),
        error(h.end_invoke(None)),
        calls.load(Ordering::Relaxed)
    );
    for cap in [i32::MIN, -1, 0, 1, 2, 3, 5, 17, 31, 64, 200, 1024, i32::MAX] {
        println!(
            "capacity {cap} {} {}",
            error(Filter::new(cap)),
            error(Filter::with_secondary(cap, make()))
        );
        for rate in [i32::MIN, -1, 0, 1, 2, i32::MAX] {
            println!(
                "integer {cap} {rate} {}",
                error(Filter::with_integer_rate(cap, rate))
            );
        }
    }
    let mut empty = Filter::new(100)?;
    println!(
        "capacity {} {}",
        error(empty.add(&19)),
        error(empty.contains(&19))
    );
    let test = |result: Result<Filter>| -> Result<()> {
        let mut f = match result {
            Ok(f) => f,
            Err(e) => {
                println!("shape {}", error::<()>(Err(e)));
                return Ok(());
            }
        };
        calls.store(0, Ordering::Relaxed);
        use std::fmt::Write;
        let mut line = format!("shape ok {}", show(f.contains(&19)?));
        for value in [i32::MIN, -1, 0, 1, 2, 19, 19, i32::MAX] {
            f.add(&value)?;
            assert!(f.contains(&value)?);
            write!(
                line,
                " {:016X} {}",
                f.truthiness().to_bits(),
                show(f.contains(&(value ^ 12345))?)
            )
            .unwrap();
        }
        println!("{line} {}", calls.load(Ordering::Relaxed));
        Ok(())
    };
    for cap in [0, 1, 2, 3, 17, 64, 1000] {
        test(Filter::with_secondary(cap, make()))?;
        for rate in [
            f32::NAN,
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            f32::from_bits(1),
            1e-20,
            0.001,
            0.025,
            0.5,
            0.999,
            1.0,
            f32::INFINITY,
        ] {
            test(Filter::with_hashes(
                cap,
                rate,
                Box::new(|v| *v),
                Box::new(make()),
            ))?;
            for m in [-1, 0, 1, 31, 32, 63, 64, 65, 191] {
                for k in [-1, 0, 1, 2, 7, 33] {
                    test(Filter::with_parameters(
                        cap,
                        rate,
                        Box::new(|v| *v),
                        Box::new(make()),
                        m,
                        k,
                    ))?;
                }
            }
        }
    }
    Ok(())
}

fn custom() -> Result<()> {
    use dbreeze::utils::{TryBloomHash, bloom_string_hash_utf16};
    use std::sync::Mutex;
    struct Key(i32);
    let calls = Arc::new(Mutex::new(String::new()));
    let primary = || -> TryBloomHash<Key> {
        let calls = calls.clone();
        Box::new(move |key| {
            calls.lock().unwrap().push('P');
            if key.0 == -2 {
                return Err(FieldError::Format.into());
            }
            Ok(key.0.wrapping_mul(177013).wrapping_sub(192))
        })
    };
    let secondary = || -> TryBloomHash<Key> {
        let calls = calls.clone();
        Box::new(move |key| {
            calls.lock().unwrap().push('S');
            if key.0 == -3 {
                return Err(FieldError::Overflow.into());
            }
            Ok(key.0.wrapping_mul(39997).wrapping_add(11))
        })
    };
    for cap in [-1, 0, 1, 2, 17, 100, i32::MAX] {
        for mode in 0..6 {
            for custom in [false, true] {
                let step = custom.then(secondary);
                let result = match mode {
                    0 => BloomFilter::new_net8(cap, primary(), None),
                    1 => BloomFilter::new_net8(cap, primary(), step),
                    2 => BloomFilter::with_rate_net8(cap, 0.07, primary(), step),
                    3 => BloomFilter::with_parameters_net8(cap, 0.5, primary(), step, 67, 0),
                    4 => BloomFilter::with_parameters_net8(cap, f32::NAN, primary(), step, 67, 5),
                    _ => BloomFilter::with_parameters_net8(cap, 0.25, primary(), step, 0, 1),
                };
                let mut filter = match result {
                    Ok(f) => {
                        println!("custom {cap} {mode} {} ok", show(custom));
                        f
                    }
                    Err(e) => {
                        println!(
                            "custom {cap} {mode} {} {}",
                            show(custom),
                            error::<()>(Err(e))
                        );
                        continue;
                    }
                };
                for v in [
                    None,
                    Some(-2),
                    Some(-3),
                    Some(19),
                    Some(-2),
                    Some(0),
                    Some(1),
                    Some(19),
                    Some(i32::MIN),
                    Some(i32::MAX),
                    Some(-3),
                    None,
                ] {
                    calls.lock().unwrap().clear();
                    let key = v.map(Key);
                    let read = |filter: &BloomFilter<Key>| match filter.contains_net8(key.as_ref())
                    {
                        Ok(hit) => show(hit),
                        Err(e) => error::<()>(Err(e)),
                    };
                    let before = read(&filter);
                    let add = error(filter.add_net8(key.as_ref()));
                    let after = read(&filter);
                    let value = v.map_or_else(|| "null".to_owned(), |v| v.to_string());
                    println!(
                        "callback {cap} {mode} {value} {before} {add} {after} {:016X} [{}]",
                        filter.truthiness().to_bits(),
                        calls.lock().unwrap()
                    );
                }
            }
        }
    }
    let mut ints = BloomFilter::new_net8(100, Box::new(|v: &i32| Ok(*v)), None)?;
    for v in [i32::MIN, -1, 0, 1, 19, i32::MAX] {
        println!(
            "callback int {v} {} {}",
            error(ints.add_net8(Some(&v))),
            error(ints.contains_net8(Some(&v)))
        );
    }
    let mut strings =
        BloomFilter::new_net8(29, Box::new(|_: &String| panic!("null primary")), None)?;
    println!(
        "callback string {} {}",
        error(strings.add_net8(None)),
        error(strings.contains_net8(None))
    );
    for i in 0..=u16::MAX {
        println!(
            "utf16 {i} {}",
            bloom_string_hash_utf16(&[i, 88, 65535 - i, 92])
        );
    }
    Ok(())
}

fn copy_graphs() -> Result<()> {
    use dbreeze::utils::{DeepCopy, DeepCopyByExpressionTrees};
    use std::sync::RwLock;
    #[derive(Default)]
    struct Node {
        value: i32,
        next: Option<Arc<RwLock<Node>>>,
        notify: Option<fn()>,
    }
    impl DeepCopy for Node {
        fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self> {
            Ok(Self {
                value: self.value,
                next: self.next.copy_with(copies)?,
                notify: None,
            })
        }
    }
    for clone in 0..2 {
        for seed in 0..2 {
            for mask in 0usize..64 {
                let items = Arc::new(
                    (0..6)
                        .map(|value| {
                            Arc::new(RwLock::new(Node {
                                value,
                                next: None,
                                notify: Some(|| {}),
                            }))
                        })
                        .collect::<Vec<_>>(),
                );
                for i in 0..6 {
                    items[i].write().unwrap().next =
                        Some(items[(i + 1 + ((mask >> i) & 1)) % 6].clone());
                }
                let mut copies = DeepCopyByExpressionTrees::default();
                let prior = Arc::new(RwLock::new(Node {
                    value: 100,
                    ..Default::default()
                }));
                if seed != 0 {
                    copies.bind_arc(&items[0], prior.clone())?;
                }
                let target = if clone == 0 {
                    copies.deep_copy_by_expression_tree(&items)?
                } else {
                    copies.clone_by_expression_tree(&items)?
                };
                for (i, node) in items.iter().enumerate() {
                    node.write().unwrap().value = 200 + i as i32;
                }
                for (i, node) in target.iter().enumerate() {
                    let again = if clone == 0 {
                        copies.clone_by_expression_tree(&items[i])?
                    } else {
                        copies.deep_copy_by_expression_tree(&items[i])?
                    };
                    let row = node.read().unwrap();
                    let index = row
                        .next
                        .as_ref()
                        .and_then(|next| target.iter().position(|v| Arc::ptr_eq(v, next)))
                        .map_or(-1, |i| i as i32);
                    let flags = u8::from(items.iter().any(|v| Arc::ptr_eq(v, node)))
                        | (u8::from(Arc::ptr_eq(&again, node)) << 1)
                        | (u8::from(Arc::ptr_eq(&prior, node)) << 2)
                        | (u8::from(row.notify.is_none()) << 3);
                    println!(
                        "graph {clone} {seed} {mask} {i} {} {index} {flags} {}",
                        row.value,
                        copies.len()
                    );
                }
                copies.clear();
                let fresh = copies.deep_copy_by_expression_tree(&items)?;
                assert_eq!(fresh[0].read().unwrap().value, 200);
                for group in [&items, &target, &fresh] {
                    for node in group.iter() {
                        node.write().unwrap().next = None;
                    }
                }
            }
        }
    }
    Ok(())
}
fn copy_objects() -> Result<()> {
    use dbreeze::{
        data_types::{DbObject, Utf16String},
        utils::DeepCopyByExpressionTrees,
    };
    use std::{cell::RefCell, rc::Rc};
    type List = Rc<RefCell<Vec<Option<DbObject>>>>;
    type Root = Rc<Vec<List>>;
    type Bytes = Rc<RefCell<Vec<u8>>>;
    fn read<T: 'static>(item: &Option<DbObject>) -> &T {
        item.as_deref().unwrap().downcast_ref().unwrap()
    }
    for clone in 0..2 {
        for seed in 0..2 {
            for mask in 0..64usize {
                let items = Rc::new((0..6).map(|_| List::default()).collect::<Vec<_>>());
                let data = Rc::new(RefCell::new(vec![mask as u8, 77]));
                let prior = Rc::new(RefCell::new(vec![88u8, 99]));
                let text = Rc::new(Utf16String(vec![88, 0xd800 + mask as u16]));
                for (i, node) in items.iter().enumerate() {
                    let next = items[(i + 1 + ((mask >> i) & 1)) % 6].clone();
                    let row: Vec<Option<DbObject>> = vec![
                        Some(Box::new(next)),
                        Some(Box::new(data.clone())),
                        Some(Box::new(text.clone())),
                        Some(Box::new((i + mask) as i32)),
                        if mask >> i & 1 == 0 {
                            None
                        } else {
                            Some(Box::new(false))
                        },
                        Some(Box::new(node.clone())),
                    ];
                    *node.borrow_mut() = row;
                }
                let mut copies = DeepCopyByExpressionTrees::default();
                // The built-in array copier handles object[][] without a type hint.
                if seed != 0 {
                    copies.bind_rc(&data, prior.clone())?;
                }
                let boxed: DbObject = Box::new(items.clone());
                let copied = if clone == 0 {
                    copies.deep_copy_by_expression_tree(&boxed)?
                } else {
                    copies.clone_by_expression_tree(&boxed)?
                };
                let target = copied.downcast_ref::<Root>().unwrap();
                data.borrow_mut()[0] = 250;
                for (i, node) in target.iter().enumerate() {
                    items[i].borrow_mut()[3] = Some(Box::new(999_i32));
                    let again = if clone == 0 {
                        copies.clone_by_expression_tree(&items[i])?
                    } else {
                        copies.deep_copy_by_expression_tree(&items[i])?
                    };
                    let row = node.borrow();
                    let next = read::<List>(&row[0]);
                    let bytes = read::<Bytes>(&row[1]);
                    let flags = u8::from(items.iter().any(|v| Rc::ptr_eq(v, node)))
                        | (u8::from(Rc::ptr_eq(&again, node)) << 1)
                        | (u8::from(Rc::ptr_eq(bytes, &prior)) << 2)
                        | (u8::from(Rc::ptr_eq(read(&row[2]), &text)) << 3)
                        | (u8::from(row[4].is_none()) << 4)
                        | (u8::from(Rc::ptr_eq(read(&row[5]), node)) << 5)
                        | (u8::from(Rc::ptr_eq(bytes, read(&target[0].borrow()[1]))) << 6)
                        | (u8::from(
                            row[4].as_deref().and_then(|x| x.downcast_ref::<bool>())
                                == Some(&false),
                        ) << 7);
                    let index = target.iter().position(|v| Rc::ptr_eq(v, next)).unwrap();
                    println!(
                        "object-graph {clone} {seed} {mask} {i} {} {index} {flags} {}",
                        read::<i32>(&row[3]),
                        bytes.borrow()[0]
                    );
                }
                for node in items.iter().chain(target.iter()) {
                    node.borrow_mut().clear();
                }
            }
        }
    }
    Ok(())
}
fn copy_arrays() -> Result<()> {
    use dbreeze::{
        data_types::{DateTime, DbObject, DecimalBits, Guid, Utf16String, Utf16Unit},
        utils::{DeepCopy, DeepCopyByExpressionTrees, RectangularArray},
    };
    use std::{cell::RefCell, rc::Rc};
    type Array<T> = Rc<RefCell<Vec<T>>>;
    type Rect<T> = Rc<RefCell<RectangularArray<T>>>;
    fn rectangular<T: DeepCopy + Clone + 'static>(
        label: &str,
        values: &[T],
        format: impl Fn(&T) -> String,
        shape: &[usize],
        lower: &[i32],
        clone: u8,
        seed: u8,
    ) -> Result<()> {
        let filled = |delta: usize| -> Result<Rect<T>> {
            let entries = (0..shape.iter().product())
                .map(|j: usize| values[(j + delta) % values.len()].clone())
                .collect();
            Ok(Rc::new(RefCell::new(
                RectangularArray::from_vec_with_bounds(shape, lower, entries)?,
            )))
        };
        let src = filled(0)?;
        let ready = filled(1)?;
        let mut copies = DeepCopyByExpressionTrees::default();
        if seed == 1 {
            copies.bind_rc(&src, ready.clone())?;
        }
        let entries: Vec<Option<DbObject>> = vec![
            Some(Box::new(src.clone())),
            None,
            Some(Box::new(src.clone())),
            Some(Box::new(filled(0)?)),
        ];
        let graph: DbObject = Box::new(Rc::new(RefCell::new(RectangularArray::from_vec(
            [2, 2],
            entries,
        )?)));
        let copied = if clone == 0 {
            copies.deep_copy_by_expression_tree(&graph)?
        } else {
            copies.clone_by_expression_tree(&graph)?
        };
        if let Some(first) = src.borrow_mut().get_clr_mut(lower) {
            *first = values.last().unwrap().clone();
        }
        let repeated = if clone == 0 {
            copies.clone_by_expression_tree(&src)?
        } else {
            copies.deep_copy_by_expression_tree(&src)?
        };
        let result = copied
            .downcast_ref::<Rect<Option<DbObject>>>()
            .unwrap()
            .borrow();
        let at = |i, j| {
            result
                .get(&[i, j])
                .unwrap()
                .as_deref()
                .unwrap()
                .downcast_ref::<Rect<T>>()
                .unwrap()
        };
        let matrix = at(0, 0);
        let mask = u8::from(Rc::ptr_eq(matrix, &src))
            | (u8::from(Rc::ptr_eq(matrix, &ready)) << 1)
            | (u8::from(Rc::ptr_eq(matrix, &repeated)) << 2)
            | (u8::from(Rc::ptr_eq(matrix, at(1, 0))) << 3)
            | (u8::from(Rc::ptr_eq(matrix, at(1, 1))) << 4)
            | (u8::from(result.get(&[0, 1]).unwrap().is_none()) << 5);
        let matrix = matrix.borrow();
        let sizes = matrix
            .shape()
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join("x");
        let mut point = lower.to_vec();
        let entries = (0..matrix.as_slice().len())
            .map(|mut pos| {
                for (d, &len) in shape.iter().enumerate().rev() {
                    point[d] = lower[d] + (pos % len) as i32;
                    pos /= len;
                }
                format(matrix.get_clr(&point).unwrap())
            })
            .collect::<Vec<_>>()
            .join(",");
        let group = if lower[0] == 0 {
            assert_eq!(matrix.lower_bounds(), lower);
            "rectangular".to_owned()
        } else {
            let bounds = matrix
                .lower_bounds()
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            format!("rectangular-bounds {bounds}")
        };
        println!(
            "{group} {label} {sizes} {clone} {seed} {mask} {} [{entries}]",
            copies.len()
        );
        Ok(())
    }
    fn arrays<T: DeepCopy + Clone + 'static>(
        label: &str,
        values: &[T],
        format: impl Fn(&T) -> String,
    ) -> Result<()> {
        for n in [0, 1, 2, 7, 17] {
            for clone in 0..2 {
                for seed in 0..2 {
                    let fill = |offset: usize| {
                        Rc::new(RefCell::new(
                            (0..n)
                                .map(|i| values[(i + offset) % values.len()].clone())
                                .collect::<Vec<_>>(),
                        ))
                    };
                    let source = fill(0);
                    let equal = fill(0);
                    let prior = fill(1);
                    let mut copies = DeepCopyByExpressionTrees::default();
                    if seed == 1 {
                        copies.bind_rc(&source, prior.clone())?;
                    }
                    let row: Vec<Option<DbObject>> = vec![
                        Some(Box::new(source.clone())),
                        Some(Box::new(source.clone())),
                        Some(Box::new(equal.clone())),
                        None,
                    ];
                    let boxed: DbObject = Box::new(Rc::new(RefCell::new(row)));
                    let copied = if clone == 0 {
                        copies.deep_copy_by_expression_tree(&boxed)?
                    } else {
                        copies.clone_by_expression_tree(&boxed)?
                    };
                    if n > 0 {
                        source.borrow_mut()[0] = values.last().unwrap().clone();
                        equal.borrow_mut()[0] = values.last().unwrap().clone();
                    }
                    let again = if clone == 0 {
                        copies.clone_by_expression_tree(&source)?
                    } else {
                        copies.deep_copy_by_expression_tree(&source)?
                    };
                    let target = copied
                        .downcast_ref::<Array<Option<DbObject>>>()
                        .unwrap()
                        .borrow();
                    let at = |i: usize| {
                        target[i]
                            .as_deref()
                            .unwrap()
                            .downcast_ref::<Array<T>>()
                            .unwrap()
                    };
                    let first = at(0);
                    let other = at(2);
                    let flags = u8::from(Rc::ptr_eq(first, &source))
                        | (u8::from(Rc::ptr_eq(first, &prior)) << 1)
                        | (u8::from(Rc::ptr_eq(first, &again)) << 2)
                        | (u8::from(Rc::ptr_eq(first, at(1))) << 3)
                        | (u8::from(Rc::ptr_eq(first, other)) << 4)
                        | (u8::from(Rc::ptr_eq(other, &equal)) << 5)
                        | (u8::from(target[3].is_none()) << 6);
                    let show =
                        |a: &Array<T>| a.borrow().iter().map(&format).collect::<Vec<_>>().join(",");
                    println!(
                        "array-graph {label} {n} {clone} {seed} {flags} {} [{}] [{}]",
                        copies.len(),
                        show(first),
                        show(other)
                    );

                    let fresh = fill(1);
                    let empty: Array<T> = Rc::default();
                    let matrix = Rc::new(RefCell::new(vec![
                        Some(source.clone()),
                        Some(fresh.clone()),
                        Some(fresh.clone()),
                        None,
                        Some(equal.clone()),
                        Some(empty.clone()),
                    ]));
                    let nested: DbObject = Box::new(matrix.clone());
                    let copied = if clone == 0 {
                        copies.deep_copy_by_expression_tree(&nested)?
                    } else {
                        copies.clone_by_expression_tree(&nested)?
                    };
                    let copied = copied.downcast_ref::<Array<Option<Array<T>>>>().unwrap();
                    let another = if clone == 0 {
                        copies.clone_by_expression_tree(&matrix)?
                    } else {
                        copies.deep_copy_by_expression_tree(&matrix)?
                    };
                    matrix.borrow_mut()[0] = None;
                    if n > 0 {
                        fresh.borrow_mut()[0] = values.last().unwrap().clone();
                    }
                    let data = copied.borrow();
                    let inner = |index: usize| data[index].as_ref().unwrap();
                    let links = u8::from(Rc::ptr_eq(copied, &matrix))
                        | (u8::from(Rc::ptr_eq(copied, &another)) << 1)
                        | (u8::from(Rc::ptr_eq(inner(0), first)) << 2)
                        | (u8::from(Rc::ptr_eq(inner(1), inner(2))) << 3)
                        | (u8::from(Rc::ptr_eq(inner(1), &fresh)) << 4)
                        | (u8::from(data[3].is_none()) << 5)
                        | (u8::from(Rc::ptr_eq(inner(4), other)) << 6)
                        | (u8::from(Rc::ptr_eq(inner(5), &empty)) << 7);
                    println!(
                        "jagged {label} {n} {clone} {seed} {links} {} [{}] [{}] [{}] [{}]",
                        copies.len(),
                        show(inner(0)),
                        show(inner(1)),
                        show(inner(4)),
                        show(inner(5))
                    );
                    for lower in [[0, 0], [-2, 5], [i32::MIN + 1, i32::MAX - 2]] {
                        rectangular(label, values, &format, &[n, 3], &lower, clone, seed)?;
                    }
                    for lower in [[0, 0, 0], [4, -9, 2], [i32::MAX - 1, i32::MIN + 1, -2]] {
                        rectangular(label, values, &format, &[2, n, 3], &lower, clone, seed)?;
                    }
                }
            }
        }
        Ok(())
    }
    fn scalar<T: DeepCopy + Clone + 'static>(
        label: &str,
        values: &[T],
        format: impl Fn(&T) -> String,
    ) -> Result<()> {
        arrays(label, values, &format)?;
        let nullable = std::iter::once(None)
            .chain(values.iter().cloned().map(Some))
            .collect::<Vec<_>>();
        arrays(&format!("{label}?"), &nullable, |v| {
            v.as_ref().map(&format).unwrap_or_else(|| "_".to_string())
        })
    }
    scalar("bool", &[false, true], |v| u8::from(*v).to_string())?;
    macro_rules! ints {
        ($($ty:ty),+) => {$(scalar(stringify!($ty),&[<$ty>::MIN,if <$ty>::MIN==0{1}else{0},<$ty>::MAX],ToString::to_string)?;)+}
    }
    ints!(i8, u8, i16, u16, i32, u32, i64, u64);
    scalar("char", &[0, 0xd800, 0xdead, 0xffff].map(Utf16Unit), |x| {
        x.0.to_string()
    })?;
    scalar(
        "f32",
        &[
            -0f32,
            f32::from_bits(0xffc12345),
            f32::INFINITY,
            f32::from_bits(1),
        ],
        |x| format!("{:08X}", x.to_bits()),
    )?;
    scalar(
        "f64",
        &[
            -0f64,
            f64::from_bits(0xfff8000012345678),
            f64::NEG_INFINITY,
            f64::from_bits(1),
        ],
        |x| format!("{:016X}", x.to_bits()),
    )?;
    scalar("time", &[0, 42, 3155378975999999999].map(DateTime), |x| {
        x.0.to_string()
    })?;
    scalar(
        "guid",
        &[Guid([0; 16]), Guid(std::array::from_fn(|i| i as u8))],
        |x| x.0.iter().map(|b| format!("{b:02X}")).collect(),
    )?;
    scalar(
        "dec",
        &[
            DecimalBits([u32::MAX, u32::MAX, u32::MAX, 0]),
            DecimalBits([0, 0, 0, 0x801c0000]),
            DecimalBits([1, 2, 3, 0x80040000]),
        ],
        |d| {
            d.0.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(".")
        },
    )?;
    arrays(
        "text",
        &[
            None,
            Some(Utf16String(vec![])),
            Some(Utf16String(vec![65, 0, 0xd800])),
            Some(Utf16String("🐝".encode_utf16().collect())),
        ],
        |s| match s {
            Some(s) => {
                s.0.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(".")
            }
            None => "_".to_owned(),
        },
    )
}

fn plain_objects() -> Result<()> {
    use dbreeze::{data_types::DbObject, utils::DeepCopyByExpressionTrees};
    use std::{cell::RefCell, rc::Rc};
    type Plain = Rc<RefCell<()>>;
    fn id(seen: &mut Vec<Plain>, value: &Plain) -> String {
        if let Some(i) = seen.iter().position(|v| Rc::ptr_eq(v, value)) {
            return i.to_string();
        }
        let i = seen.len();
        seen.push(value.clone());
        i.to_string()
    }
    fn describe(list: &[DbObject], seen: &mut Vec<Plain>) -> String {
        list.iter()
            .map(|v| id(seen, v.downcast_ref::<Plain>().unwrap()))
            .collect::<Vec<_>>()
            .join(",")
    }
    for clone in 0..=1 {
        for seed in 0..4 {
            for mask in 0..16 {
                let (x, y, replacement) = (Plain::default(), Plain::default(), Plain::default());
                let mut copies = DeepCopyByExpressionTrees::default();
                copies.register_plain_object_net8();
                if seed & 1 != 0 {
                    copies.bind_rc(&x, replacement.clone())?;
                }
                let make = || {
                    Rc::new(RefCell::new(
                        (0..4)
                            .map(|i| {
                                Box::new(if mask & (1 << i) == 0 {
                                    x.clone()
                                } else {
                                    y.clone()
                                }) as DbObject
                            })
                            .collect::<Vec<_>>(),
                    ))
                };
                let source = make();
                let first = if clone == 0 {
                    copies.deep_copy_by_expression_tree(&source)?
                } else {
                    copies.clone_by_expression_tree(&source)?
                };
                let mut seen = vec![x.clone(), y.clone(), replacement.clone()];
                let before = describe(&first.borrow(), &mut seen);
                let registered = copies.len();
                if seed & 2 != 0 {
                    copies.bind_rc(&y, replacement.clone())?;
                }
                let again = if clone == 0 {
                    copies.clone_by_expression_tree(&source)?
                } else {
                    copies.deep_copy_by_expression_tree(&source)?
                };
                assert!(Rc::ptr_eq(&first, &again) && !Rc::ptr_eq(&source, &first));
                let mut ids = Vec::new();
                for v in [&x, &y, &x, &y] {
                    let copied = if clone == 0 {
                        copies.deep_copy_by_expression_tree(v)?
                    } else {
                        copies.clone_by_expression_tree(v)?
                    };
                    ids.push(id(&mut seen, &copied));
                }
                let direct = ids.join(",");
                let other = make();
                let last = if clone == 0 {
                    copies.deep_copy_by_expression_tree(&other)?
                } else {
                    copies.clone_by_expression_tree(&other)?
                };
                let after = describe(&last.borrow(), &mut seen);
                println!(
                    "plain-object {clone} {seed} {mask} {registered} {} {before} {direct} {after}",
                    copies.len()
                );
            }
        }
    }
    Ok(())
}

fn reference_parents() -> Result<()> {
    use dbreeze::{
        data_types::DbObject,
        utils::{DeepCopyByExpressionTrees, RectangularArray},
    };
    use std::{cell::RefCell, rc::Rc};
    type Cell = Rc<RefCell<Vec<i32>>>;
    type Grid = Rc<RefCell<RectangularArray<DbObject>>>;
    type List = Rc<RefCell<Vec<DbObject>>>;
    for rank in [1, 2] {
        for clone in 0..=1 {
            for low in [-1, 0, 1] {
                for target in 0..4 {
                    for seed in 0..=2 {
                        let first = Rc::new(RefCell::new(vec![7]));
                        let next = Rc::new(RefCell::new(vec![8]));
                        let cell = |i: usize| -> DbObject {
                            Box::new(if i % 2 == 0 {
                                first.clone()
                            } else {
                                next.clone()
                            })
                        };
                        let grid = || -> Result<Grid> {
                            Ok(Rc::new(RefCell::new(
                                RectangularArray::from_vec_with_bounds(
                                    [2, 2],
                                    &[low, 0],
                                    (0..4).map(cell).collect(),
                                )?,
                            )))
                        };
                        let child = grid()?;
                        let entries: Vec<DbObject> = (0..4)
                            .map(|i| {
                                if i == target {
                                    Box::new(child.clone()) as DbObject
                                } else {
                                    cell(i)
                                }
                            })
                            .collect();
                        let source: DbObject = if rank == 1 {
                            Box::new(Rc::new(RefCell::new(entries)))
                        } else {
                            Box::new(Rc::new(RefCell::new(RectangularArray::from_vec(
                                [2, 2],
                                entries,
                            )?)))
                        };
                        let mut copies = DeepCopyByExpressionTrees::default();
                        copies.register_reference_array_net8::<DbObject>();
                        if seed == 1 {
                            copies.bind_rc(&first, Rc::new(RefCell::new(vec![777])))?;
                        }
                        if seed == 2 {
                            copies.bind_rc(&child, grid()?)?;
                        }
                        let status = error(if clone == 0 {
                            copies.deep_copy_by_expression_tree(&source)
                        } else {
                            copies.clone_by_expression_tree(&source)
                        });
                        first.borrow_mut()[0] += 100;
                        next.borrow_mut()[0] += 100;
                        let again = if clone == 0 {
                            copies.clone_by_expression_tree(&source)?
                        } else {
                            copies.deep_copy_by_expression_tree(&source)?
                        };
                        let partial = copies.deep_copy_by_expression_tree(&child)?;
                        assert!(!Rc::ptr_eq(&partial, &child));
                        let mut seen: Vec<Cell> = Vec::new();
                        let mut describe = |items: &[DbObject]| {
                            items
                                .iter()
                                .map(|item| {
                                    if let Some(matrix) = item.downcast_ref::<Grid>() {
                                        if Rc::ptr_eq(matrix, &child) {
                                            return "original".to_owned();
                                        }
                                        assert!(Rc::ptr_eq(matrix, &partial));
                                        return "partial".to_owned();
                                    }
                                    let a = item.downcast_ref::<Cell>().unwrap();
                                    let id = seen
                                        .iter()
                                        .position(|v| Rc::ptr_eq(v, a))
                                        .unwrap_or_else(|| {
                                            seen.push(a.clone());
                                            seen.len() - 1
                                        });
                                    format!("{id}={}", a.borrow()[0])
                                })
                                .collect::<Vec<_>>()
                                .join(",")
                        };
                        let entries = if rank == 1 {
                            let a = again.downcast_ref::<List>().unwrap();
                            assert!(!Rc::ptr_eq(a, source.downcast_ref::<List>().unwrap()));
                            describe(&a.borrow())
                        } else {
                            let a = again.downcast_ref::<Grid>().unwrap();
                            assert!(!Rc::ptr_eq(a, source.downcast_ref::<Grid>().unwrap()));
                            describe(a.borrow().as_slice())
                        };
                        let elements = describe(partial.borrow().as_slice());
                        println!(
                            "reference-parents {rank} {clone} {low} {target} {seed} {status} {} [{entries}] [{elements}]",
                            copies.len()
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn reference_arrays() -> Result<()> {
    use dbreeze::{
        data_types::DbObject,
        utils::{DeepCopy, DeepCopyByExpressionTrees, RectangularArray},
    };
    use std::{cell::RefCell, rc::Rc};
    type Cell = Rc<RefCell<Vec<i32>>>;
    type Grid<T> = Rc<RefCell<RectangularArray<Option<T>>>>;
    struct Case<'a> {
        index: usize,
        shape: &'a [usize],
        lower: &'a [i32],
        clone: u8,
        boxed: u8,
        seed: u8,
        layout: u8,
    }
    fn check<T: DeepCopy + 'static>(
        case: Case<'_>,
        pack: fn(Cell) -> T,
        unpack: fn(&T) -> &Cell,
    ) -> Result<()> {
        let Case {
            index,
            shape,
            lower,
            clone,
            boxed,
            seed,
            layout,
        } = case;
        let cells: Vec<_> = (0..shape.iter().product::<usize>())
            .map(|i| Rc::new(RefCell::new(vec![10 + i as i32])))
            .collect();
        let create = || -> Result<Grid<T>> {
            let data = (0..cells.len())
                .map(|i| {
                    if layout == 2 && i % 4 == 0 {
                        None
                    } else {
                        Some(pack(cells[if layout == 0 { i } else { i % 3 }].clone()))
                    }
                })
                .collect();
            Ok(Rc::new(RefCell::new(
                RectangularArray::from_vec_with_bounds(shape, lower, data)?,
            )))
        };
        let source = create()?;
        let mut copies = DeepCopyByExpressionTrees::default();
        copies.register_reference_array_net8::<Option<T>>();
        let replacement = Rc::new(RefCell::new(vec![777]));
        if seed == 1 && !cells.is_empty() {
            copies.bind_rc(&cells[0], replacement.clone())?;
        }
        if seed == 2 {
            copies.bind_rc(&source, create()?)?;
        }
        let first = if boxed == 0 {
            if clone == 0 {
                copies.deep_copy_by_expression_tree(&source)
            } else {
                copies.clone_by_expression_tree(&source)
            }
        } else {
            let erased: DbObject = Box::new(source.clone());
            let result = if clone == 0 {
                copies.deep_copy_by_expression_tree(&erased)
            } else {
                copies.clone_by_expression_tree(&erased)
            };
            result.map(|v| *v.downcast::<Grid<T>>().unwrap())
        };
        let registered = copies.len();
        for cell in &cells {
            cell.borrow_mut()[0] += 100;
        }
        let again = if clone == 0 {
            copies.clone_by_expression_tree(&source)?
        } else {
            copies.deep_copy_by_expression_tree(&source)?
        };
        let third = if clone == 0 {
            copies.deep_copy_by_expression_tree(&source)?
        } else {
            copies.clone_by_expression_tree(&source)?
        };
        assert!(Rc::ptr_eq(&again, &third) && !Rc::ptr_eq(&source, &again));
        if let Ok(ref value) = first {
            assert!(Rc::ptr_eq(value, &again));
        }
        assert_eq!(copies.len(), registered);
        let source = source.borrow();
        let result = again.borrow();
        assert_eq!(result.shape(), shape);
        assert_eq!(result.lower_bounds(), lower);
        let mut seen: Vec<Cell> = Vec::new();
        let values = result
            .as_slice()
            .iter()
            .zip(source.as_slice())
            .map(|(copied, original)| {
                let Some(b) = copied.as_ref().map(unpack) else {
                    return "_".to_owned();
                };
                let id = seen
                    .iter()
                    .position(|v| Rc::ptr_eq(v, b))
                    .unwrap_or_else(|| {
                        seen.push(b.clone());
                        seen.len() - 1
                    });
                let kind = if Rc::ptr_eq(b, &replacement) {
                    "p"
                } else if Rc::ptr_eq(b, unpack(original.as_ref().unwrap())) {
                    "s"
                } else {
                    "d"
                };
                format!("{kind}{id}={}", b.borrow()[0])
            })
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "reference-bounds {index} {clone} {boxed} {seed} {layout} {} {registered} [{values}]",
            error(first)
        );
        Ok(())
    }
    let grids: &[(&[usize], &[i32])] = &[
        (&[0], &[-1]),
        (&[3], &[0]),
        (&[3], &[-1]),
        (&[3], &[-3]),
        (&[3], &[1]),
        (&[2, 2], &[0, 0]),
        (&[2, 2], &[-1, 0]),
        (&[2, 2], &[1, 0]),
        (&[2, 2], &[0, -1]),
        (&[2, 2], &[0, 1]),
        (&[2, 2], &[-1, -1]),
        (&[2, 2], &[1, -1]),
        (&[3, 4], &[-2, 0]),
        (&[3, 4], &[0, -2]),
        (&[3, 4], &[-1, -1]),
        (&[3, 4], &[0, 0]),
        (&[0, 2], &[1, 0]),
        (&[2, 0], &[-1, 1]),
        (&[2, 3, 2], &[0, 0, 0]),
        (&[2, 3, 2], &[0, 0, -1]),
        (&[2, 3, 2], &[0, -1, 0]),
        (&[2, 3, 2], &[-1, 0, 0]),
        (&[2, 0, 2], &[0, 1, 1]),
        (&[2, 2], &[-2147483648, 0]),
        (&[2, 2], &[0, 2147483646]),
        (&[2, 2, 2, 2], &[0, 0, -1, 0]),
        (&[2, 2, 2, 2], &[0, 0, 0, -1]),
        (&[2, 2, 2, 2], &[0, 1, 0, 0]),
    ];
    for (index, &(shape, lower)) in grids.iter().enumerate() {
        for clone in 0..=1 {
            for boxed in 0..=1 {
                for seed in 0..=2 {
                    for layout in 0..=2 {
                        let case = Case {
                            index,
                            shape,
                            lower,
                            clone,
                            boxed,
                            seed,
                            layout,
                        };
                        if boxed == 0 {
                            check::<Cell>(case, |c| c, |c| c)?;
                        } else {
                            check::<DbObject>(
                                case,
                                |c| Box::new(c),
                                |v| v.downcast_ref().unwrap(),
                            )?;
                        }
                    }
                }
            }
        }
    }
    reference_parents()?;
    plain_objects()
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--hnsw") => {
            let mut rng = Generator::new(42);
            let lambda = 1.0 / 15_f64.ln();
            for i in 0..4096 {
                let sample = rng.next_double();
                let level = (-sample.ln() * lambda) as usize;
                println!("hnsw {i} {:016X} {level}", sample.to_bits());
            }
            return Ok(());
        }
        Some("--reference-arrays") => return reference_arrays(),
        Some("--clr-graphs") => {
            copy_graphs()?;
            copy_objects()?;
            reference_arrays()?;
            return copy_arrays();
        }
        None => (),
        _ => return Err(ErrorKind::InvalidInput.into()),
    }
    registry(false)?;
    registry(true)?;
    generators()?;
    hashes()?;
    owners()?;
    filters()?;
    custom()
}
