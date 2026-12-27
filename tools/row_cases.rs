use dbreeze::{
    Configuration, Result,
    liana_trie::{LTrie, LTrieSetupKidResult, Net8LTrieRow as Row},
    remote::{Remote, RemoteTablesHandler},
    storage::{StorageLayer, TrieSettings},
    utils::{BytesProcessing, FieldError},
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn hex(value: Option<&[u8]>) -> String {
    match value {
        None => "-".into(),
        Some(v) if v.len() > 32 => format!("#{}:{}:{}", v.len(), v[0], v[v.len() - 1]),
        Some(v) => format!("x{}", BytesProcessing::to_hex(v)),
    }
}
fn show(r: &Row<'_>) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        u8::from(r.exists()),
        hex(r.key.as_deref()),
        hex(r.link_to_value()),
        u8::from(r.value_is_read_out),
        hex(r.value.as_deref()),
        r.value_start_pointer,
        r.value_full_length
    )
}
fn read(value: Result<Option<Vec<u8>>>) -> String {
    match value {
        Ok(v) => hex(v.as_deref()),
        Err(e) => FieldError::from_io(&e)
            .unwrap_or_else(|| panic!("{e:?}"))
            .exception_name()
            .into(),
    }
}
fn slots(medium: &str, engine: dbreeze::DBreezeEngine) -> Result<()> {
    const WRAP: u32 = 1 << 26;
    let write = |slot, value: &str| -> Result<()> {
        let mut tx = engine.get_transaction()?;
        let mut t = tx.insert_table_net8("slots", 1_i32, slot)?;
        t.insert(3_i32, value)?;
        t.get_table_net8(7_i32, slot)?
            .insert(4_i32, format!("{value}-deep"))?;
        tx.commit()
    };
    write(0, "original")?;
    write(2, "other")?;
    for edit in [false, true] {
        if edit {
            for index in [WRAP, 2 * WRAP + 2] {
                let e = write(index, "invalid").unwrap_err();
                assert_eq!(
                    FieldError::from_io(&e),
                    Some(FieldError::ArgumentOutOfRange)
                );
            }
            write(0, "edited")?;
            write(2, "third")?;
        }
        for lazy in [false, true] {
            let mut tx = engine.get_transaction()?;
            tx.values_lazy_loading_is_on = lazy;
            for index in [
                0,
                1,
                2,
                3,
                WRAP - 1,
                WRAP,
                WRAP + 2,
                WRAP * 2,
                WRAP * 3 + 2,
                WRAP * 63,
                WRAP * 63 + 2,
                u32::MAX,
            ] {
                let row = tx.select::<_, Vec<u8>>("slots", 1_i32)?;
                let loaded = row.is_value_loaded();
                row.print_out("")?;
                row.print_out_net8(None);
                assert_eq!(loaded, row.is_value_loaded());
                let slot = index;
                let via_row = row.get_table_net8(slot)?;
                let first = tx.select_table_net8("slots", 1_i32, slot)?;
                let deep = first.get_table_net8(7_i32, slot)?;
                let item = first.select_row::<_, Vec<u8>>(7_i32)?;
                let last = item.get_table_net8(slot)?;
                let show_child = |t: &dbreeze::NestedRead<'_>, k: i32| -> Result<String> {
                    Ok(format!(
                        "{}/{}",
                        t.try_count()?,
                        t.select::<String>(k)?.as_deref().unwrap_or("-")
                    ))
                };
                println!(
                    "slots {medium}{}{} {index} {} {} {} {}",
                    u8::from(edit),
                    u8::from(lazy),
                    show_child(&via_row, 3)?,
                    show_child(&first, 3)?,
                    show_child(&deep, 4)?,
                    show_child(&last, 4)?
                );
            }
        }
    }
    Ok(())
}

mod clr_raw;
use clr_raw::Raw;
fn constructor() -> Result<()> {
    use dbreeze::data_types::{
        DbObject, Net8CustomSerializator, Net8DataTypesConvertor, RegistryField, Utf16String,
    };
    use dbreeze::liana_trie::Net8DirectRow;
    use std::{any::TypeId, cell::Cell};
    let mut tree = LTrie::new(StorageLayer::new(
        "memory",
        TrieSettings::default(),
        Configuration::default(),
    )?)?;
    tree.add(&[1], Some(&[10]), false)?;
    tree.add(&[2], None, false)?;
    tree.add(&[3], Some(&[]), false)?;
    tree.add(&[4], Some(&[128, 0, 0, 5]), false)?;
    tree.commit()?;
    let mut types = Net8DataTypesConvertor::default();
    // CLR type initialization in 1.144 runs before the first conversion.
    types.initialize()?;
    for phase in ["cold", "open"] {
        if phase == "open" {
            types.initialize()?;
        }
        for mode in 0..4 {
            let calls = Cell::new(0);
            let convert = |b: Option<&[u8]>, t: TypeId| -> Result<Option<DbObject>> {
                calls.set(calls.get() + 1);
                if mode == 2 {
                    return Ok(None);
                }
                let obj: DbObject = if mode == 3 {
                    Box::new(())
                } else if t == TypeId::of::<u8>() {
                    Box::new(42u8)
                } else if t == TypeId::of::<i32>() || t == TypeId::of::<Option<i32>>() {
                    Box::new(42i32)
                } else if t == TypeId::of::<Utf16String>() {
                    Box::new(Utf16String(vec![111, 107]))
                } else if t == TypeId::of::<i64>() {
                    Box::new(42i64)
                } else {
                    Box::new(b.unwrap().to_vec())
                };
                Ok(Some(obj))
            };
            let mut codec = Net8CustomSerializator::default();
            if mode != 0 {
                codec.byte_array_deserializator = Some(Box::new(convert));
            }
            for cache in [false, true] {
                for lazy in [false, true] {
                    for i in 0u8..=5 {
                        fn attempt(value: Result<String>) -> String {
                            value.unwrap_or_else(|e| {
                                if dbreeze::exceptions::DBreezeException::from_io(&e).is_some() {
                                    return "DBreezeException".to_owned();
                                }
                                FieldError::from_io(&e)
                                    .unwrap_or_else(|| panic!("{e:?}"))
                                    .exception_name()
                                    .to_owned()
                            })
                        }
                        fn inspect<T: RegistryField>(
                            raw: Option<Row<'_>>,
                            cache: bool,
                            types: &Net8DataTypesConvertor,
                            codec: &Net8CustomSerializator,
                            calls: &Cell<i32>,
                        ) -> Result<String>
                        where
                            T::Output: Raw + Clone,
                        {
                            let mut row = Net8DirectRow::<T, T>::from_raw_with_registry(
                                raw, cache, types, codec,
                            )?;
                            let prefix = format!(
                                "{} {} {}",
                                u8::from(row.exists()),
                                hex(row.key().clone().raw().as_deref()),
                                calls.get()
                            );
                            let first = attempt(
                                row.value_with_registry(types, codec)
                                    .map(|v| hex(v.raw().as_deref())),
                            );
                            let again = attempt(
                                row.value_with_registry(types, &Net8CustomSerializator::default())
                                    .map(|v| hex(v.raw().as_deref())),
                            );
                            let loaded = row.raw().is_some_and(|r| r.value_is_read_out);
                            Ok(format!("{prefix} {first} {again} {}", u8::from(loaded)))
                        }
                        macro_rules! test {
                            ($t:ty,$name:literal) => {{
                                calls.set(0);
                                let raw = if i == 0 {
                                    None
                                } else {
                                    let mut r = tree.get_key(&[i], cache, lazy)?.into_net8();
                                    match i {
                                        2 => r.key = None,
                                        3 => r.key = Some(vec![]),
                                        4 => r.key = Some(vec![128, 0, 0, 12]),
                                        _ => {}
                                    }
                                    Some(r)
                                };
                                let result =
                                    attempt(inspect::<$t>(raw, cache, &types, &codec, &calls));
                                println!(
                                    "typed-registry {phase} {mode} {}{}{i} {} {result} {}",
                                    u8::from(cache),
                                    u8::from(lazy),
                                    $name,
                                    calls.get()
                                );
                            }};
                        }
                        test!(i32, "int");
                        test!(u8, "byte");
                        test!(Utf16String, "string");
                        test!(Option<i32>, "nullable");
                        test!(i64, "long");
                        test!(Vec<u8>, "bytes");
                    }
                }
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    constructor()?;
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "rows-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    slots("m", dbreeze::DBreezeEngine::memory()?)?;
    slots("d", dbreeze::DBreezeEngine::open(dir.join("slots"))?)?;
    slots(
        "r",
        dbreeze::DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(
                dir.join("remote"),
            )?))),
            folder: Some("slotdb".into()),
            ..Configuration::default()
        })?,
    )?;
    let mut kid = LTrieSetupKidResult::default();
    let dump = |k: &LTrieSetupKidResult| {
        println!(
            "kid {} {} {} {}",
            u8::from(k.iterate_further),
            hex(k.key_old_kid.as_deref()),
            hex(k.val_ptr_old_kid.as_deref()),
            hex(k.value_link.as_deref())
        )
    };
    dump(&kid);
    for bytes in [Some(vec![]), Some(vec![0]), Some(vec![1, 2]), None] {
        kid.iterate_further = !kid.iterate_further;
        kid.val_ptr_old_kid = bytes.as_ref().map(|b| b.iter().rev().copied().collect());
        kid.value_link = bytes.clone().map(|mut v| {
            v.push(255);
            v
        });
        kid.key_old_kid = bytes;
        dump(&kid);
    }
    for medium in ["m", "d", "r"] {
        for width in 1..=8 {
            exercise(&dir, medium, width)?
        }
    }
    Ok(())
}

fn set(id: &str, row: &mut Row<'_>, bytes: Option<Vec<u8>>) {
    let result = read(row.set_link_to_value(bytes).map(|_| Some(vec![])));
    println!("links {id} {result} {}", show(row));
}
struct Case {
    tag: String,
    cache: bool,
}
impl Case {
    fn value(&self, group: &str, action: &str, row: &mut Row<'_>) {
        let initial = show(row);
        let value = read(row.read_full_value(self.cache));
        println!(
            "{group} {} {action} {initial} {value} {}",
            self.tag,
            show(row)
        );
    }
    fn parts<'a>(
        &self,
        group: &str,
        action: &str,
        make: impl Fn() -> Result<Row<'a>>,
    ) -> Result<()> {
        self.value(group, action, &mut make()?);
        for start in [0, 1, 2, 3, 4, u32::MAX] {
            for length in [0, 1, 2, u32::MAX] {
                let mut row = make()?;
                let initial = show(&row);
                let part = read(row.read_partial_value(start, length, self.cache));
                let next = show(&row);
                let full = read(row.read_full_value(self.cache));
                println!(
                    "{group} {} {action}/{start}/{length} {initial} {part} {next} {full} {}",
                    self.tag,
                    show(&row)
                );
            }
        }
        Ok(())
    }
}

fn children(id: &str, mut tree: LTrie) -> Result<()> {
    use dbreeze::liana_trie::Net8DirectRow as Typed;
    tree.table_name = "parent".into();
    tree.add(&[1], Some(&[0; 192]), false)?;
    tree.add(&[2], None, false)?;
    tree.add(&[3], Some(&[0; 3]), false)?;
    for slot in [0, 2] {
        tree.insert_table(&[1], slot)?
            .insert(3_i32, if slot == 0 { "one" } else { "three" })?;
    }
    tree.commit()?;
    for cache in [false, true] {
        for lazy in [false, true] {
            for key in 0..=3 {
                for slot in [0, 1, 2, 3, 1u32 << 26, (1u32 << 26) + 2, u32::MAX] {
                    let mut row = Typed::<u8, Vec<u8>>::from_raw(
                        Some(tree.get_key(&[key], cache, lazy)?.into_net8()),
                        cache,
                    )?;
                    let get = |row: &mut Typed<'_, u8, Vec<u8>>| -> Result<String> {
                        let Some(child) = row.get_table(slot)? else {
                            return Ok("0/-".into());
                        };
                        let value = child.select::<_, String>(3_i32)?.value()?;
                        Ok(format!(
                            "{}/{}",
                            child.count(),
                            value.as_deref().unwrap_or("-")
                        ))
                    };
                    let state = |r: &Row<'_>| {
                        format!(
                            "{}/{}/{}",
                            u8::from(r.value_is_read_out),
                            r.value_start_pointer.signum(),
                            r.value_full_length
                        )
                    };
                    let first = get(&mut row)?;
                    let saved = state(row.raw().unwrap());
                    let loaded = row.value()?.map_or(-1, |b| b.len() as i32);
                    let next = get(&mut row)?;
                    println!(
                        "typed-child {id}{}{}{key} {slot} {first} {saved} {loaded} {next} {}",
                        u8::from(cache),
                        u8::from(lazy),
                        state(row.raw().unwrap())
                    );
                }
            }
        }
    }
    Ok(())
}

fn block_rows(id: &str, mut tree: LTrie) -> Result<()> {
    use dbreeze::liana_trie::Net8DirectRow as Typed;
    tree.table_name = "blocks".into();
    let first = tree.insert_data_block_net8(None, Some(&[0, 4, 128, 0, 0, 7, 2, 1, 1]))?;
    let inner = tree.insert_data_block_net8(None, Some(&first))?;
    let empty = tree.insert_data_block_net8(None, Some(&[0, 0]))?;
    let empty = tree.insert_data_block_net8(None, Some(&empty))?;
    let block = tree.insert_data_block_net8(None, Some(&[8, 9, 10]))?;
    tree.add(&[1], Some(&inner), false)?;
    let mut prefixed = vec![8, 9, 10];
    prefixed.extend(inner);
    tree.add(&[2], Some(&prefixed), false)?;
    tree.add(&[3], None, false)?;
    tree.add(&[4], Some(&[]), false)?;
    tree.add(&[5], Some(&empty), false)?;
    tree.add(&[6], Some(&[0; 16]), false)?;
    tree.add(&[7], Some(&block), false)?;
    let null = tree.insert_data_block_net8(None, None)?;
    tree.add(&[8], Some(&null), false)?;
    tree.add(&[9], Some(&[1, 2]), false)?;
    tree.commit()?;
    for cache in [false, true] {
        for lazy in [false, true] {
            for key in 0..=9 {
                let offset = if key == 2 { 3 } else { 0 };
                let tag = format!("{id}{}{}{key}", u8::from(cache), u8::from(lazy));
                let make = || {
                    Typed::<u8, Vec<u8>>::from_raw(
                        Some(tree.get_key(&[key], cache, lazy)?.into_net8()),
                        cache,
                    )
                };
                for start in [
                    offset,
                    offset + 1,
                    offset + 15,
                    offset + 16,
                    offset + 17,
                    i32::MAX as u32,
                    u32::MAX,
                ] {
                    let mut row = make()?;
                    let dynamic = read(row.get_data_block(start));
                    let fixed = read(row.get_data_block_with_fixed_address::<Vec<u8>>(start));
                    let after = show(row.raw().unwrap());
                    let loaded = read(row.value());
                    let next = read(row.get_data_block(start));
                    let next_fixed = read(row.get_data_block_with_fixed_address::<Vec<u8>>(start));
                    println!(
                        "typed-block {tag} {start} {dynamic} {fixed} {after} {loaded} {next} {next_fixed} {}",
                        show(row.raw().unwrap())
                    );
                }
                if !matches!(key, 2 | 7) {
                    let mut row = make()?;
                    let get = |row: &Typed<'_, u8, Vec<u8>>| -> Result<String> {
                        Ok(row
                            .object_get::<Vec<u8>>()?
                            .map_or_else(|| "null".to_owned(), |v| hex(v.item.entity.as_deref())))
                    };
                    let result = get(&row)?;
                    let saved = show(row.raw().unwrap());
                    let loaded = read(row.value());
                    println!(
                        "typed-object {tag} {result} {saved} {loaded} {} {}",
                        get(&row)?,
                        show(row.raw().unwrap())
                    );
                }
            }
        }
    }
    Ok(())
}

fn typed(tree: &LTrie, tag: &str, cache: bool) -> Result<()> {
    use dbreeze::data_types::Utf16String;
    use dbreeze::liana_trie::Net8DirectRow as Typed;
    let state = |row: Option<&Row<'_>>| row.map_or_else(|| "null".to_owned(), show);
    let num = |n: Result<i32>| match n {
        Ok(n) => n.to_string(),
        Err(e) => FieldError::from_io(&e)
            .unwrap_or_else(|| panic!("{e:?}"))
            .exception_name()
            .to_owned(),
    };
    for lazy in [false, true] {
        for key in 0..=5 {
            let id = format!("{tag}{}{key}", u8::from(lazy));
            let make = || -> Result<Typed<'_, u8, Vec<u8>>> {
                let raw = if key == 0 {
                    None
                } else {
                    Some(tree.get_key(&[key], cache, lazy)?.into_net8())
                };
                Typed::from_raw(raw, cache)
            };
            let mut row = make()?;
            let original = state(row.raw());
            let link = hex(row.link_to_value()?.as_deref());
            assert!(row.table_name.is_none());
            row.table_name = Some(Utf16String("A\0🌍".encode_utf16().collect()));
            println!(
                "typed {id} {} {} {link} - {} {original}",
                u8::from(row.exists()),
                row.key(),
                row.table_name.as_ref().unwrap().0.len()
            );
            row.table_name = None;
            for start in [0, 1, 2, 3, 4, 0x80000000, u32::MAX] {
                for length in [0, 1, 2, u32::MAX] {
                    let mut r = make()?;
                    let before = read(r.get_value_part(start, length));
                    let initial = state(r.raw());
                    let full = read(r.value());
                    let loaded = state(r.raw());
                    let after = read(r.get_value_part(start, length));
                    println!(
                        "typed-part {id} {start}/{length} {before} {initial} {full} {loaded} {after} {}",
                        state(r.raw())
                    );
                }
                let mut suffix = make()?;
                let first = read(suffix.get_value_from(start));
                let saved = state(suffix.raw());
                let value = read(suffix.value());
                let next = read(suffix.get_value_from(start));
                println!(
                    "typed-suffix {id} {start} {first} {saved} {value} {next} {}",
                    state(suffix.raw())
                );
            }
            let mut number = Typed::<u8, i32>::from_raw(make()?.into_raw(), cache)?;
            let before_print = state(number.raw());
            number.print_out(Some(""));
            println!("typed-print {id} - {before_print} {}", state(number.raw()));
            for text in [None, Some(""), Some("a\0🌍")] {
                number.print_out(text);
                let len = text.map_or(-1, |s| s.encode_utf16().count() as i32);
                println!(
                    "typed-print {id} {len} {before_print} {}",
                    state(number.raw())
                );
            }
            let as_int = num(number.value());
            let changed = state(number.raw());
            for raw in [row.raw_mut(), number.raw_mut()].into_iter().flatten() {
                raw.key = Some(vec![17]);
                raw.value = Some(vec![128, 0, 0, 3]);
                raw.value_is_read_out = true;
            }
            let second = num(number.value());
            let third = read(row.value());
            println!(
                "typed-convert {id} {as_int} {changed} {second} {third} {} {} {}",
                number.key(),
                row.key(),
                u8::from(row.table_name.is_none())
            );
            if key == 0 {
                continue;
            }
            let setter = read(
                row.raw_mut()
                    .unwrap()
                    .set_link_to_value(None)
                    .map(|_| Some(vec![])),
            );
            let null_link = read(row.link_to_value());
            println!(
                "typed-link {id} - {setter} {null_link} {} {}",
                u8::from(row.exists()),
                u8::from(row.raw().unwrap().exists())
            );
            for len in [0, 1, 5, 8, 9, 16] {
                row.raw_mut()
                    .unwrap()
                    .set_link_to_value(Some(vec![0; len]))?;
                let empty = read(row.link_to_value());
                if len > 0 {
                    row.raw_mut()
                        .unwrap()
                        .set_link_to_value(Some(vec![77; len]))?;
                }
                let assigned = read(row.link_to_value());
                println!(
                    "typed-link {id} {len} {empty} {assigned} {} {}",
                    u8::from(row.exists()),
                    u8::from(row.raw().unwrap().exists())
                );
            }
        }
    }
    if tag == "m50" {
        let row =
            Typed::<u8, i32>::from_raw(Some(tree.get_key(&[2], false, true)?.into_net8()), false)?;
        row.print_out(Some(""));
        row.print_out(None);
        println!("typed-print {tag} {}", state(row.raw()));
    }
    Ok(())
}

fn root_fields(id: &str, phase: &str, tree: &LTrie) -> Result<()> {
    use dbreeze::liana_trie::Net8LTrieRootNode as Root;
    fn show<T>(res: Result<T>, format: impl FnOnce(T) -> String) -> Result<String> {
        match res {
            Err(e) if FieldError::from_io(&e) == Some(FieldError::NullReference) => {
                Ok("null".into())
            }
            v => v.map(format),
        }
    }
    let fields = |root: &Root<'_>| {
        let link = root.link_to_zero_node.as_deref().map_or_else(
            || "-".into(),
            |v| format!("{}/{}", v.len(), u8::from(v.iter().any(|b| *b != 0))),
        );
        format!(
            "{}/{}/{}/{link}",
            u8::from(root.tree.is_some_and(|t| std::ptr::eq(t, tree))),
            root.records_count,
            hex(root.empty_pointer.as_deref())
        )
    };
    let first = Root::new(Some(tree))?;
    let missing = show(Root::new(None), |r| fields(&r))?;
    println!("root-fields {id} {phase} {missing} {}", fields(&first));
    for count in [0, 1, 1u64 << 32, u64::MAX] {
        for slot in [
            None,
            Some(vec![]),
            Some(vec![0]),
            Some(vec![1]),
            Some(vec![2, 3, 4]),
            Some(vec![0; 8]),
        ] {
            let mut root = Root::new(Some(tree))?;
            root.empty_pointer = slot.clone();
            root.link_to_zero_node = slot;
            root.records_count = count;
            let row = root.new_row()?;
            let echo = format!(
                "{} {} {} {}",
                fields(&root),
                u8::from(std::ptr::eq(row.root_with_fields(&root)?, &root)),
                u8::from(row.exists()),
                hex(row.link_to_value())
            );
            root.tree = None;
            let error = show(row.root_with_fields(&root), |r| {
                u8::from(std::ptr::eq(r, &root)).to_string()
            })?;
            root.tree = Some(tree);
            println!(
                "root-changes {id} {phase} {echo} {error} {} {}",
                root.count(),
                u8::from(std::ptr::eq(row.root_with_fields(&root)?, &root))
            );
        }
    }
    assert_eq!(fields(&first), fields(&Root::new(Some(tree))?));
    Ok(())
}
fn lifetimes(id: &str, mut tree: LTrie) -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    fn display(v: Result<String>) -> Result<String> {
        match v {
            Err(e)
                if DBreezeException::from_io(&e)
                    .is_some_and(|x| x.code == DBreezeErrorCode::StaleTableLinks) =>
            {
                Ok("stale".into())
            }
            x => x,
        }
    }
    root_fields(id, "empty", &tree)?;
    tree.add(&[1], Some(&[10, 11, 12, 13]), false)?;
    tree.add(&[2], None, false)?;
    tree.add(&[3], Some(&[]), false)?;
    tree.add(&[4], Some(&[17]), false)?;
    tree.commit()?;
    let mut rows = Vec::new();
    for source in [false, true] {
        for lazy in [false, true] {
            for cache in [false, true] {
                for key in 1..=5 {
                    for redirect in [false, true] {
                        let mut row = tree.get_key(&[key], source, lazy)?.into_net8();
                        if redirect {
                            row.set_link_to_value(Some(
                                tree.get_key(&[4], true, true)?.link_to_value(),
                            ))?;
                        }
                        let name = format!(
                            "{}{}{}{key}{}",
                            u8::from(source),
                            u8::from(lazy),
                            u8::from(cache),
                            u8::from(redirect)
                        );
                        rows.push((name, row.detach(), cache));
                    }
                }
            }
        }
    }
    let mut report = |tree: &LTrie, phase: &str| -> Result<()> {
        root_fields(id, phase, tree)?;
        for (name, row, cache) in &mut rows {
            let state = |r: &dbreeze::liana_trie::DetachedLTrieRow| {
                format!(
                    "{}/{}/{}",
                    u8::from(r.value_is_read_out),
                    r.value_full_length,
                    r.value_start_pointer.signum()
                )
            };
            let head = display(row.root(tree).map(|r| {
                format!(
                    "{}/{}/{}/{}",
                    u8::from(std::ptr::eq(r.tree.unwrap(), tree)),
                    r.records_count,
                    r.empty_pointer.unwrap().len(),
                    u8::from(r.link_to_zero_node.unwrap().iter().any(|b| *b != 0))
                )
            }))?;
            let exists = display(row.exists(tree).map(|v| u8::from(v).to_string()))?;
            let link = display(
                row.link_to_value(tree)
                    .map(|v| u8::from(v.unwrap().iter().any(|b| *b != 0)).to_string()),
            )?;
            let before = state(row);
            let part = display(
                row.read_partial_value(tree, 1, 2, *cache)
                    .map(|v| hex(v.as_deref())),
            )?;
            let mid = state(row);
            let full = display(row.read_full_value(tree, *cache).map(|v| hex(v.as_deref())))?;
            println!(
                "lifetime {id} {name} {phase} {head} {exists} {link} {before} {part} {mid} {full} {}",
                state(row)
            );
        }
        Ok(())
    };
    report(&tree, "seed")?;
    tree.add(&[1], Some(&[20, 21, 22, 23]), false)?;
    tree.add(&[4], Some(&[27]), false)?;
    report(&tree, "draft")?;
    tree.itr_commit()?;
    report(&tree, "prepare")?;
    tree.rollback()?;
    report(&tree, "rollback")?;
    tree.add(&[1], Some(&[30, 31, 32, 33]), false)?;
    tree.add(&[4], Some(&[37]), false)?;
    tree.commit()?;
    report(&tree, "commit")?;
    tree.add(&[1], Some(&[40, 41]), false)?;
    tree.add(&[4], Some(&[47]), false)?;
    tree.commit()?;
    report(&tree, "short")?;
    tree.remove_all(false)?;
    tree.commit()?;
    report(&tree, "clear")?;
    tree.remove_all(true)?;
    report(&tree, "recreate")?;
    tree.add(&[1], Some(&[50, 51, 52, 53]), false)?;
    tree.commit()?;
    report(&tree, "new")
}
fn direct_parents(
    id: &str,
    path: &Path,
    cfg: &Configuration,
    settings: TrieSettings,
) -> Result<()> {
    const WRAP: u32 = 1 << 26;
    let err = LTrie::<StorageLayer>::new_net8(None).err().unwrap();
    assert!(err.to_string().starts_with("LTrie init failed:"));
    println!("raw-init {id} null init");
    for pass in 0..2 {
        let mut tree = LTrie::new_net8(Some(StorageLayer::new(path, settings, cfg.clone())?))?;
        let (view, version) = tree.get_trie_read_node_with_version();
        println!(
            "raw-init {id} {pass} {} {} {} {} {} {}",
            u8::from(tree.table_name_net8().is_none()),
            u8::from(version > 0 && version == tree.dt_table_fixed),
            tree.count(true),
            tree.count(false),
            view.records_count(),
            u8::from(std::ptr::eq(view.tree, &tree))
        );
        if pass == 1 {
            break;
        }
        tree.add(&[1], Some(&[0; 128]), false)?;
        tree.add(&[2], None, false)?;
        tree.add(&[3], Some(&[0, 0]), false)?;
        tree.commit()?;
        let look = |tree: &LTrie, phase: &str| -> Result<()> {
            for source in [false, true] {
                for lazy in [false, true] {
                    for cache in [false, true] {
                        for master in [false, true] {
                            for k in 1..=4 {
                                for slot in [
                                    0,
                                    1,
                                    2,
                                    WRAP - 1,
                                    WRAP,
                                    WRAP + 1,
                                    2 * WRAP,
                                    63 * WRAP + 1,
                                    u32::MAX,
                                ] {
                                    let mut row = tree.get_key(&[k], source, lazy)?.into_net8();
                                    let state = |r: &Row<'_>| {
                                        format!(
                                            "{}/{}/{}",
                                            u8::from(r.value_is_read_out),
                                            r.value_full_length,
                                            r.value_start_pointer.signum()
                                        )
                                    };
                                    let before = state(&row);
                                    let owner = if master { tree } else { row.root().tree };
                                    let child = owner.get_table_net8(&mut row, slot, cache)?;
                                    let read = format!(
                                        "{}/{}/{}",
                                        u8::from(child.values_lazy_loading_is_on),
                                        child.count(),
                                        child
                                            .select::<i32, String>(3)?
                                            .value()?
                                            .as_deref()
                                            .unwrap_or("-")
                                    );
                                    println!(
                                        "raw-get {id} {phase} {}{}{}{} {k} {slot} {before} {read} {}",
                                        u8::from(source),
                                        u8::from(lazy),
                                        u8::from(cache),
                                        u8::from(master),
                                        state(&row)
                                    );
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        };
        look(&tree, "empty")?;
        if settings.pointer_length == 5 {
            for (k, index) in [
                (1, WRAP),
                (1, WRAP + 1),
                (2, 2 * WRAP + 1),
                (3, 2),
                (4, 63 * WRAP),
            ] {
                if index >= WRAP {
                    let e = tree.insert_table_net8(&[k], index).err().unwrap();
                    assert_eq!(
                        FieldError::from_io(&e),
                        Some(FieldError::ArgumentOutOfRange)
                    );
                }
                tree.insert_table_net8(&[k], index % WRAP)?
                    .insert(3i32, format!("t{k}-{index}"))?;
                println!(
                    "raw-insert {id} {k} {index} {}",
                    tree.get_key(&[k], false, true)?
                        .get_full_value(false)?
                        .unwrap()
                        .len()
                );
            }
            tree.commit()?;
            look(&tree, "insert")?;
            for slot in [(1 << 25) - 1, 1 << 25, WRAP - 1, u32::MAX] {
                tree.add(&[8], Some(&[1]), false)?;
                let error = tree.insert_table_net8(&[9], slot).err().unwrap();
                println!(
                    "raw-limit {id} {slot} {} {} {}",
                    FieldError::from_io(&error).unwrap().exception_name(),
                    u8::from(tree.get_key(&[8], false, true)?.exists()),
                    u8::from(tree.get_key(&[9], false, true)?.exists())
                );
                tree.rollback()?;
            }
        }
    }
    Ok(())
}
fn exercise(dir: &Path, medium: &str, width: u16) -> Result<()> {
    let id = format!("{medium}{width}");
    let folder = dir.join(&id);
    fs::create_dir(&folder)?;
    let remote = if medium == "r" {
        Some(Remote(Arc::new(RemoteTablesHandler::new(&folder)?)))
    } else {
        None
    };
    let path = if remote.is_some() {
        "db/10000001".into()
    } else {
        folder.join("10000001")
    };
    let cfg = Configuration {
        remote,
        folder: (medium == "d").then_some(folder),
        ..Configuration::default()
    };
    let settings = TrieSettings {
        pointer_length: width,
    };
    let mut parent = path.clone().into_os_string();
    parent.push("6");
    direct_parents(&id, Path::new(&parent), &cfg, settings)?;
    if width >= 2 {
        let mut saved = path.clone().into_os_string();
        saved.push("7");
        lifetimes(
            &id,
            LTrie::new(StorageLayer::new(
                std::path::PathBuf::from(saved),
                settings,
                cfg.clone(),
            )?)?,
        )?;
        let mut blocks = path.clone().into_os_string();
        blocks.push("8");
        block_rows(
            &id,
            LTrie::new(StorageLayer::new(
                std::path::PathBuf::from(blocks),
                settings,
                cfg.clone(),
            )?)?,
        )?;
    }
    if width == 5 {
        let mut parent = path.clone().into_os_string();
        parent.push("9");
        children(
            &id,
            LTrie::new(StorageLayer::new(
                std::path::PathBuf::from(parent),
                settings,
                cfg.clone(),
            )?)?,
        )?;
    }
    let mut tree = LTrie::new(StorageLayer::new(path, settings, cfg)?)?;
    tree.table_name = "raw".into();
    tree.add(&[1], Some(&[10, 11, 12]), false)?;
    tree.add(&[1, 1], Some(&[20]), false)?;
    tree.add(&[2], Some(&[30, 31, 32]), false)?;
    tree.add(&[3], None, false)?;
    tree.add(&[4], Some(&[]), false)?;
    let large: Vec<_> = (0..5000).map(|n| n as u8).collect();
    let shrunk: Vec<_> = (0..503).map(|n| (n * 7) as u8).collect();
    if width >= 2 {
        tree.add(&[6], Some(&large), false)?;
        tree.add(&[7], Some(&[0; 611]), false)?;
    }
    tree.commit()?;
    if width >= 2 {
        tree.add(&[7], Some(&shrunk), false)?;
        tree.commit()?;
    }
    let root = tree.get_trie_read_node();
    let link = tree.get_key(&[2], true, true)?.link_to_value();
    let empty = Row::new(&root);
    println!(
        "init {id} {} {}",
        u8::from(std::ptr::eq(root.tree, empty.root().tree)),
        show(&empty)
    );
    for mut row in [empty, tree.get_key(&[2], true, true)?.into_net8()] {
        set(&id, &mut row, None);
        for n in (0..=10).chain(65534..=65546).chain([131074]) {
            let mut tmp = vec![0; n];
            set(&id, &mut row, Some(tmp.clone()));
            if n == 0 {
                continue;
            }
            tmp[n - 1] = 1;
            set(&id, &mut row, Some(tmp.clone()));
            tmp[0] = 1;
            set(&id, &mut row, Some(tmp));
            row.link_to_value_mut().unwrap().fill(0);
            println!("alias {id} {}", show(&row));
        }
    }
    for cache in [false, true] {
        let case = Case {
            tag: format!("{id}{}", u8::from(cache)),
            cache,
        };
        typed(&tree, &case.tag, cache)?;
        for key in 1..=5 {
            let ptr = tree.get_key(&[key], true, true)?.link_to_value();
            case.parts("fresh", &key.to_string(), || {
                let mut r = Row::new(&root);
                r.set_link_to_value(Some(ptr.clone()))?;
                Ok(r)
            })?;
            for lazy in [false, true] {
                let action = format!("{key}{}", u8::from(lazy));
                let lookup = || Ok(tree.get_key(&[key], cache, lazy)?.into_net8());
                case.parts("point", &action, lookup)?;
                let mut original = lookup()?;
                original.set_link_to_value(Some(link.clone()))?;
                case.value("replace", &action, &mut original);
                original.value_is_read_out = false;
                case.value("replace", "unload", &mut original);
                original.value_start_pointer = -1;
                case.value("replace", "reset", &mut original);
            }
        }
        if width >= 2 {
            for key in [6, 7] {
                let ptr = tree.get_key(&[key], true, true)?.link_to_value();
                for start in [0, 99, 500, 502, 503, 4078, 4998, 5000, 5001] {
                    for length in [0, 1, 7, 32] {
                        let mut r = Row::new(&root);
                        r.set_link_to_value(Some(ptr.clone()))?;
                        let part = read(r.read_partial_value(start, length, cache));
                        let state = show(&r);
                        let value = r.read_full_value(cache)?.unwrap();
                        assert_eq!(&value, if key == 6 { &large } else { &shrunk });
                        println!(
                            "large {} {key}/{start}/{length} {part} {state} {} {}",
                            case.tag,
                            value.len(),
                            show(&r)
                        );
                    }
                }
            }
        }
        for bytes in [None, Some(vec![]), Some(vec![1, 2, 3])] {
            case.parts("loaded", &hex(bytes.as_deref()), || {
                let mut r = Row::new(&root);
                r.key = bytes.clone();
                r.value = bytes.clone();
                r.value_is_read_out = true;
                r.value_start_pointer = 99;
                r.value_full_length = 5;
                Ok(r)
            })?;
        }
        let other = tree.get_key(&[2], cache, true)?;
        for key in 1..=4 {
            case.parts("redirect", &key.to_string(), || {
                let mut r = tree.get_key(&[key], cache, true)?.into_net8();
                r.key = None;
                r.value = Some(vec![9]);
                r.value_start_pointer = other.value_start_pointer + 1;
                r.value_full_length = 2;
                Ok(r)
            })?;
        }
        for lookup in [false, true] {
            let mut r = tree.get_key(&[2], lookup, true)?.into_net8();
            r.set_link_to_value(Some(tree.get_key(&[1], lookup, true)?.link_to_value()))?;
            case.value("epoch", &u8::from(lookup).to_string(), &mut r);
            r.value_start_pointer = -1;
            case.value("epoch", "reset", &mut r);
            r.set_link_to_value(Some(link.clone()))?;
            case.value("epoch", "again", &mut r);
        }
    }
    Ok(())
}
