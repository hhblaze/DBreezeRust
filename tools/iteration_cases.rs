use dbreeze::{
    Configuration, Result, Scan,
    liana_trie::{
        LTrie, LTrieRow,
        iterations::{Backward, Forward, Iteration},
    },
    storage::{StorageLayer, TrieSettings},
    utils::{BytesProcessing, FieldError},
};
use std::{
    fmt::Write,
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

fn hex(value: Option<&[u8]>) -> String {
    value.map_or_else(
        || "-".into(),
        |v| format!("x{}", BytesProcessing::to_hex(v)),
    )
}
fn show(mut r: LTrieRow<'_>, cache: bool) -> Result<String> {
    let mut output = format!(
        "{}:{}:{}:{}:{}:{}",
        hex(r.key_bytes()),
        u8::from(r.exists()),
        u8::from(r.value_is_read_out),
        hex(r.value.as_deref()),
        r.value_start_pointer.signum(),
        r.value_full_length
    );
    let part = r.read_partial_value(0, 0, cache)?;
    write!(
        output,
        ":{}:{}:{}",
        hex(part.as_deref()),
        r.value_start_pointer.signum(),
        r.value_full_length
    )
    .unwrap();
    let value = r.read_full_value(cache)?;
    write!(
        output,
        ":{}:{}:{}",
        hex(value.as_deref()),
        r.value_start_pointer.signum(),
        r.value_full_length
    )
    .unwrap();
    Ok(output)
}
fn collect<'a>(rows: impl Iterator<Item = Result<LTrieRow<'a>>>, cache: bool) -> Result<String> {
    let mut output = String::from("CI");
    for r in rows {
        match r {
            Err(e)
                if e.kind() == std::io::ErrorKind::InvalidInput
                    && e.to_string() == "empty start key" =>
            {
                output.push_str("!IndexOutOfRangeException");
                return Ok(output);
            }
            Err(e) if FieldError::from_io(&e).is_some() => {
                write!(
                    output,
                    "!{}",
                    FieldError::from_io(&e).unwrap().exception_name()
                )
                .unwrap();
                return Ok(output);
            }
            row => write!(output, "/{}", show(row?, cache)?).unwrap(),
        }
    }
    output.push('.');
    Ok(output)
}

fn main() -> Result<()> {
    let base = Path::new(".artifacts/test");
    fs::create_dir_all(base)?;
    let dir = base.join(format!(
        "iterations-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    for disk in [false, true] {
        for width in 1..=8 {
            let id = format!("{}{width}", if disk { "d" } else { "m" });
            let cfg = Configuration {
                folder: disk.then_some(dir.clone()),
                ..Configuration::default()
            };
            let path = dir.join(format!(
                "{}",
                10000000 + u32::from(width) + if disk { 100 } else { 0 }
            ));
            let mut tree = LTrie::new(StorageLayer::new(
                path,
                TrieSettings {
                    pointer_length: width,
                },
                cfg,
            )?)?;
            tree.table_name = "raw".into();
            exercise(&tree, &format!("{id}e"), false)?;
            if width == 5 {
                tree.add(&[1, 0, 1], Some(&[30]), false)?;
                tree.add(&[2, 4, 7], Some(&[40, 41]), false)?;
                tree.commit()?;
                exercise(&tree, &format!("{id}s"), false)?;
            }
            tree.add(&[], Some(&[10]), false)?;
            tree.add(&[0], Some(&[20, 21]), false)?;
            tree.add(&[0, 255], None, false)?;
            tree.add(&[1, 0, 1], Some(&[30]), false)?;
            tree.add(&[1, 0, 2], Some(&[]), false)?;
            tree.add(&[2, 4, 7], Some(&[40, 41]), false)?;
            tree.add(&[255], Some(&[50]), false)?;
            tree.add(&[255, 255], Some(&[60]), false)?;
            tree.commit()?;
            exercise(&tree, &format!("{id}f"), width == 5)?;
        }
    }
    Ok(())
}

fn exercise(tree: &LTrie, id: &str, deep: bool) -> Result<()> {
    let both = [false, true];
    let keys: &[&[u8]] = if deep {
        &[
            &[],
            &[0],
            &[0, 255],
            &[1],
            &[1, 0],
            &[1, 0, 1],
            &[1, 0, 3],
            &[2, 4, 9],
            &[3],
            &[255],
            &[255, 255],
        ]
    } else {
        &[&[], &[0], &[1, 0, 1], &[2, 4, 9], &[255]]
    };
    for cache in both {
        let root = if cache {
            tree.get_trie_read_node()
        } else {
            tree.draft_root()
        };
        for lazy in both {
            for route in 0..3 {
                for reverse in both {
                    let tag = format!(
                        "{id}{}{}{route}{}",
                        u8::from(cache),
                        u8::from(lazy),
                        if reverse { "b" } else { "f" }
                    );
                    let mut f = Forward::new(&root, lazy);
                    let b = Backward::new(&root, lazy);
                    if !reverse && route == 0 {
                        println!(
                            "flags {tag} {} {}",
                            u8::from(f.return_key_value_pair),
                            f.prefix_deep
                        );
                        for seed in [-1, 12, i32::MAX] {
                            f.prefix_deep = seed;
                            for &key in keys {
                                f.prefix_helper(key, cache)?;
                                println!(
                                    "helper {tag} {seed} {} {}",
                                    hex(Some(key)),
                                    f.prefix_deep
                                );
                            }
                        }
                        let error = f.prefix_helper_net8(None, cache).unwrap_err();
                        println!(
                            "helper {tag} null {} {}",
                            FieldError::from_io(&error).unwrap().exception_name(),
                            f.prefix_deep
                        );
                        f.return_key_value_pair = lazy;
                        println!(
                            "toggle {tag} {} {}",
                            u8::from(f.return_key_value_pair),
                            collect(f.iterate(cache), cache)?
                        );
                        f.return_key_value_pair = !lazy;
                    }
                    let edge = match (reverse, route) {
                        (false, 0) => f.for_minimal(cache),
                        (false, 1) => tree.iterate_forward_for_minimal(cache, lazy),
                        (false, _) => root.iterate_forward_for_minimal(lazy),
                        (true, 0) => b.for_maximal(cache),
                        (true, 1) => tree.iterate_backward_for_maximal(cache, lazy),
                        (true, _) => root.iterate_backward_for_maximal(lazy),
                    };
                    println!("edge {tag} {}", show(edge?, cache)?);
                    let mut run = |op: &str,
                                   key: Option<&[u8]>,
                                   stop: Option<&[u8]>,
                                   a: bool,
                                   z: bool,
                                   n: u64|
                     -> Result<()> {
                        let k = key.unwrap_or_default();
                        let j = stop.unwrap_or_default();
                        let nullable = match op {
                            "range" if key.is_none() || stop.is_none() => Some(Iteration::FromTo {
                                start: key,
                                stop,
                                include_start: a,
                                include_stop: z,
                            }),
                            "prefix" if key.is_none() => Some(Iteration::StartsWith(None)),
                            "closest" if key.is_none() => Some(Iteration::ClosestPrefix(None)),
                            "start" if key.is_none() => Some(Iteration::StartFrom(None, a)),
                            "after" if key.is_none() => Some(Iteration::SkipFrom(None, n)),
                            _ => None,
                        };
                        let result = if let Some(query) = nullable {
                            macro_rules! net8 {
                                ($rows:expr) => {
                                    match $rows {
                                        Ok(rows) => collect(rows, cache),
                                        Err(err) => Ok(format!(
                                            "!{}",
                                            FieldError::from_io(&err).unwrap().exception_name()
                                        )),
                                    }
                                };
                            }
                            match route {
                                0 if reverse => net8!(b.iterate_net8(query, cache)),
                                0 => net8!(f.iterate_net8(query, cache)),
                                1 => net8!(tree.iterate_net8(query, reverse, cache, lazy)),
                                _ => net8!(root.iterate_net8(query, reverse, lazy)),
                            }
                        } else if route == 0 {
                            macro_rules! invoke {
                                ($object:ident) => {
                                    match op {
                                        "all" => collect($object.iterate(cache), cache),
                                        "skip" => collect($object.skip(n, cache), cache),
                                        "after" => collect($object.skip_from(k, n, cache)?, cache),
                                        "start" => collect($object.start_from(k, a, cache)?, cache),
                                        "range" => {
                                            collect($object.from_to(k, j, a, z, cache)?, cache)
                                        }
                                        "prefix" => collect($object.starts_with(k, cache)?, cache),
                                        "closest" => {
                                            collect($object.closest_prefix(k, cache)?, cache)
                                        }
                                        _ => unreachable!(),
                                    }
                                };
                            }
                            if reverse { invoke!(b) } else { invoke!(f) }
                        } else {
                            let mut scan = Scan::default();
                            if reverse {
                                scan = scan.backward()
                            }
                            if cache {
                                scan = scan.committed()
                            }
                            if !lazy {
                                scan = scan.eager()
                            }
                            let scan = match op {
                                "all" => scan,
                                "skip" => scan.skip(n as usize),
                                "after" => scan.start(k, false)?.skip(n as usize),
                                "start" => scan.start(k, a)?,
                                "range" => scan.start(k, a)?.stop(j, z)?,
                                "prefix" => scan.prefix(k)?,
                                "closest" => scan.closest_prefix(k)?,
                                _ => unreachable!(),
                            };
                            if route == 1 {
                                collect(tree.iterate(scan), cache)
                            } else {
                                collect(root.iterate(scan), cache)
                            }
                        }?;
                        let depth = if op == "closest" && !reverse && route == 0 {
                            f.prefix_deep
                        } else {
                            0
                        };
                        println!(
                            "{op} {tag} {} {} {}{} {n} {depth} {result}",
                            hex(key),
                            hex(stop),
                            u8::from(a),
                            u8::from(z)
                        );
                        Ok(())
                    };
                    run("all", None, None, false, false, 0)?;
                    for op in ["start", "after", "prefix", "closest", "range"] {
                        run(op, None, None, false, false, 0)?;
                    }
                    for &key in keys {
                        run("range", None, Some(key), true, true, 0)?;
                        run("range", Some(key), None, true, true, 0)?;
                    }
                    for n in [0, 1, 7, 8, u64::MAX] {
                        run("skip", None, None, false, false, n)?;
                        for &k in keys {
                            run("after", Some(k), None, false, false, n)?
                        }
                    }
                    for &k in keys {
                        run("prefix", Some(k), None, false, false, 0)?;
                        run("closest", Some(k), None, false, false, 0)?;
                        for a in both {
                            run("start", Some(k), None, a, false, 0)?;
                            for &j in keys {
                                for z in both {
                                    run("range", Some(k), Some(j), a, z, 0)?
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
