//! Compare CLR resource values, exception kinds, iteration and disk handoff.
use dbreeze::{
    DBreezeEngine, ResourceSettings as Settings, Resources, ResourcesDisposed, Result,
    exceptions::DBreezeException, utils::FieldError,
};
use std::error::Error;

fn options(i: i32) -> Settings {
    Settings {
        hold_in_memory: i & 1 != 0,
        hold_on_disk: i & 2 != 0,
        fast_updates: i & 4 != 0,
        insert_with_verification: i & 8 != 0,
        sorting_ascending: i & 16 != 0,
    }
}
fn bits(s: Settings) -> u8 {
    u8::from(s.hold_in_memory)
        | u8::from(s.hold_on_disk) << 1
        | u8::from(s.fast_updates) << 2
        | u8::from(s.insert_with_verification) << 3
        | u8::from(s.sorting_ascending) << 4
}
fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02X}")).collect()
}
fn bytes(data: Option<Vec<u8>>) -> String {
    data.as_deref().map_or_else(|| "-".into(), hex)
}
fn pairs(rows: Vec<(String, i32)>) -> String {
    rows.into_iter()
        .map(|(k, v)| format!("{}={v}", hex(k.as_bytes())))
        .collect::<Vec<_>>()
        .join(",")
}
fn error<T>(result: Result<T>) -> String {
    let Err(e) = result else {
        return "ok".to_owned();
    };
    if e.get_ref()
        .is_some_and(|inner| inner.is::<ResourcesDisposed>())
    {
        return "ObjectDisposedException".to_owned();
    }
    if let Some(db) = DBreezeException::from_io(&e) {
        let cause = db
            .source()
            .unwrap()
            .downcast_ref::<std::io::Error>()
            .unwrap();
        return format!(
            "{db} {}",
            FieldError::from_io(cause).unwrap().exception_name()
        );
    }
    FieldError::from_io(&e).unwrap().exception_name().to_owned()
}

thread_local! {
    static LOG: std::cell::RefCell<Vec<u8>> = const {std::cell::RefCell::new(Vec::new())};
    static FAIL: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
}
fn reset(fail: usize) {
    LOG.with_borrow_mut(Vec::clear);
    FAIL.set(fail);
}
fn log(value: u8) -> Result<usize> {
    let call = LOG.with_borrow_mut(|values| {
        values.push(value);
        values.len()
    });
    if FAIL.get() == call {
        return Err(FieldError::IndexOutOfRange.into());
    }
    Ok(call)
}
fn calls() -> String {
    LOG.with_borrow(|v| v.iter().map(u8::to_string).collect::<Vec<_>>().join(","))
}
struct Token(u8, usize);
impl dbreeze::Encode for Token {
    fn encode(&self) -> Result<Vec<u8>> {
        log(self.0)?;
        Ok(vec![self.0])
    }
}
impl dbreeze::Decode for Token {
    fn decode(b: &[u8]) -> Result<Self> {
        let &value = b.first().ok_or(FieldError::IndexOutOfRange)?;
        Ok(Self(value, log(value)?))
    }
}
impl dbreeze::data_types::FromDbValue for Token {
    type Output = Option<Self>;
    fn from_db_value(b: Option<&[u8]>) -> Result<Self::Output> {
        b.map(<Self as dbreeze::Decode>::decode).transpose()
    }
}
fn conversion(r: &Resources) -> Result<()> {
    for i in 0..32 {
        let s = options(i);
        for trial in 0..=6 {
            let p = format!("converter/{i}/{trial}/");
            let [a, b, c, absent] = ["a", "b", "c", "?"].map(|k| format!("{p}{k}"));
            let mut data = [2];
            r.insert_bytes_many_net8(
                Some([(&a, Some(&[1][..])), (&b, Some(&data[..]))]),
                options(2),
            )?;
            r.insert_net8(c.as_str(), Token(3, 0), options(3))?;
            data.fill(255);
            if i & 4 != 0 {
                r.select::<Vec<u8>>(&b)?;
            }
            if i & 8 != 0 {
                r.select::<Vec<u8>>(&a)?;
            }
            let keys = [
                Some(b.as_str()),
                Some(&c),
                Some(""),
                Some(&a),
                Some(&b),
                Some(&absent),
                Some(&c),
                None,
                Some(&a),
            ];
            reset(trial);
            let mut result = String::new();
            let err = error(r.select_many_net8::<Token>(keys, s).map(|pairs| {
                result = pairs
                    .into_iter()
                    .map(|(key, value)| {
                        let v = value.map_or_else(|| "-".into(), |t| format!("{}.{}", t.0, t.1));
                        format!("{}={v}", key.chars().last().unwrap())
                    })
                    .collect::<Vec<_>>()
                    .join(",");
            }));
            println!("repeat {i} {trial} {err} {result} {}", calls());
            reset(0);
        }
        for trial in 0..4 {
            let [a, b, c] = ["a", "b", "c"].map(|k| format!("write/{i}/{trial}/{k}"));
            reset(trial);
            let err = error(r.insert_many_net8(
                Some([
                    (c.as_str(), Token(3, 0)),
                    ("", Token(9, 0)),
                    (&b, Token(2, 0)),
                    (&a, Token(1, 0)),
                ]),
                s,
            ));
            let read = |k: &str| r.select_net8::<Vec<u8>>(k, Settings::default()).map(bytes);
            println!(
                "encode {i} {trial} {err} {} {} {} {}",
                calls(),
                read(&a)?,
                read(&b)?,
                read(&c)?
            );
        }
        reset(1);
        let name = format!("null/{i}");
        let blank = error(r.insert_net8(None, Token(9, 0), s));
        let failed = error(r.insert_net8(name.as_str(), Token(7, 0), s));
        println!(
            "encode {i} single {blank} {failed} {} {}",
            calls(),
            bytes(r.select::<Vec<u8>>(&name)?)
        );
        reset(0);
    }
    Ok(())
}

fn pressure(r: &Resources) -> Result<()> {
    r.insert_with_settings("x/a", 1, options(2))?;
    r.insert("x/z", 2)?;
    r.insert("x/error", [1])?;
    r.select::<i32>("x/hole")?;
    r.insert_many_net8(
        Some((0..4112).map(|i| (format!("x/{i:05}"), i))),
        Settings::default(),
    )?;
    let keys = ["x/hole", "x/z", "x/a", "x/00001", "x/04111", "x/00000"];
    let observe = |step: i32| -> Result<()> {
        let rows = pairs(r.select_many_net8::<i32>(keys, options(2))?);
        let first = error(r.select_net8::<i32>("x/error", Settings::default()));
        let second = error(r.select_many_net8::<i32>(["x/error"], Settings::default()));
        println!("pressure {step} {rows} {first} {second}");
        Ok(())
    };
    observe(0)?;
    r.insert_net8("x/z", 3, options(2))?;
    r.remove("x/hole")?;
    observe(1)?;
    r.insert_net8("x/00001", 77, options(1))?;
    r.insert_net8("x/hole", 88, options(1))?;
    observe(2)?;
    r.remove("x/z")?;
    r.insert_net8("x/z", 65, options(2))?;
    r.insert_net8("x/00000", 0, options(10))?;
    observe(3)?;
    let mut giant = vec![0u8; 4 * 1024 * 1024 + 1];
    giant[0] = 4;
    *giant.last_mut().unwrap() = 9;
    r.insert("giant", giant.as_slice())?;
    giant[0] = 99;
    r.insert_net8("cold", [7], options(2))?;
    let result = r.select_many_net8::<Vec<u8>>(["cold", "giant"], options(2))?;
    println!(
        "pressure 4 {}",
        result
            .into_iter()
            .map(|(key, value)| {
                let b = value.unwrap();
                format!("{key}={}/{}/{}", b.len(), b[0], b.last().unwrap())
            })
            .collect::<Vec<_>>()
            .join(",")
    );
    observe(5)?;
    for (i, c) in ['j', 'k', 'l', 'm'].into_iter().enumerate() {
        let length = 65533 + i;
        let name = c.to_string().repeat(length);
        let prior = format!("batch-{i}");
        r.insert(&prior, 1)?;
        let report = |res: Result<()>| match res {
            Err(e) => DBreezeException::from_io(&e).unwrap().to_string(),
            _ => "ok".to_owned(),
        };
        let s = Settings::default();
        let batch = report(r.insert_many_net8(Some([(&prior, 2), (&name, 3)]), s));
        let single = report(r.insert_net8(name.as_str(), 4, s));
        let raw = report(r.insert_bytes_many_net8(Some([(&name, Some(&[7][..]))]), s));
        let data = r.select_net8::<Vec<u8>>(name.as_str(), s)?;
        println!(
            "boundary {length} {batch} {single} {raw} {} {}",
            r.select_net8::<i32>(prior.as_str(), s)?,
            bytes(data)
        );
    }
    Ok(())
}

fn clr(r: Resources) -> Result<()> {
    println!("flags default {}", bits(Settings::default()));
    for i in 0..32 {
        let s = options(i);
        println!("flags {i} {}", bits(s));
        let name = |suffix: &str| format!("v{i}/{suffix}");
        r.insert_many(
            [(name("0"), 10), (name("1"), 20), (name("2"), 30)],
            options(2),
        )?;
        r.insert_with_settings(&name("1"), i, s)?;
        r.insert_with_settings(&name("m"), i + 77, s)?;
        r.insert_with_settings(&name("n"), None::<i32>, s)?;
        r.insert_with_settings(&name("i"), Some(i - 40), s)?;
        r.insert_bytes_many(
            [
                (name("a"), None),
                (name("b"), Some(&[][..])),
                (name("c"), Some(&[1, 2, 3][..])),
            ],
            s,
        )?;
        let value = r
            .select_net8::<Option<i32>>(name("i").as_str(), s)?
            .map_or_else(|| "-".into(), |v| v.to_string());
        println!(
            "point {i} {} {} {} {value} {}",
            r.select_net8::<i32>(name("1").as_str(), s)?,
            r.select_net8::<i32>(name("m").as_str(), s)?,
            r.select_net8::<i32>(name("n").as_str(), s)?,
            r.select_net8::<i32>(None, s)?
        );
        let raw = |key: &str| r.select_net8::<Vec<u8>>(name(key).as_str(), s).map(bytes);
        println!("bytes {i} {} {} {}", raw("a")?, raw("b")?, raw("c")?);
        r.insert_many(
            [(name("z"), 8), (name("\u{e000}"), 9), (name("😀"), 12)],
            options(2),
        )?;
        let names = [
            "z", "0", "<null>", "1", "", "\u{e000}", "😀", "m", "1", "absent", "0",
        ]
        .map(|v| match v {
            "" => Some(String::new()),
            "<null>" => None,
            _ => Some(name(v)),
        });
        let batch = || {
            r.select_many_net8::<i32>(names.iter().map(Option::as_deref), s)
                .map(pairs)
        };
        println!("batch {i} {}", batch()?);
        println!("batch {i} {}", batch()?);
        r.remove(&name("1"))?;
        r.remove_many([name("0"), name("0"), String::new(), name("m")])?;
        println!("remove {i} {}", batch()?);
        for mode in ["single", "batch", "prefix"] {
            let key = name(&format!("corrupt/{mode}"));
            let k = key.as_str();
            r.insert_with_settings(k, [1], s)?;
            let read = || match mode {
                "single" => error(r.select_net8::<i32>(k, Settings::default())),
                "batch" => error(r.select_many_net8::<i32>([k], Settings::default())),
                _ => error(
                    r.select_starts_with_net8::<i32>(k, Settings::default())
                        .collect::<Result<Vec<_>>>(),
                ),
            };
            println!("errors {i} {mode} {} {}", read(), read());
        }
    }
    for asc in [true, false] {
        for op in 0..10 {
            let s = Settings {
                sorting_ascending: asc,
                ..Settings::default()
            };
            let memory = options(9);
            let disk = options(10);
            r.remove_many(["p1", "p2", "p3", "p21"])?;
            let mut rows = r.select_starts_with_net8::<i32>("p", s);
            r.insert_many([("p1", 1), ("p2", 2), ("p3", 3)], disk)?;
            r.insert_with_settings("p2", 202, memory)?;
            let mut result = vec![rows.next().unwrap()?];
            match op {
                1 => r.insert_with_settings("p2", 203, disk)?,
                2 => r.insert_with_settings("p2", 203, options(14))?,
                3 => r.remove("p2")?,
                4 => r.insert_with_settings("p21", 99, disk)?,
                5 => r.insert_with_settings("p2", 202, memory)?,
                6 => r.insert_many([("p2", 202)], memory)?,
                7 => r.remove("absent")?,
                8 => r.insert_with_settings("unrelated", 7, disk)?,
                9 => r.insert_many([("p2", 99)], disk)?,
                _ => {}
            }
            result.extend(rows.collect::<Result<Vec<_>>>()?);
            println!(
                "prefix {} {op} {} {}",
                u8::from(asc),
                pairs(result),
                r.select_net8::<i32>("p2", Settings::default())?
            );
        }
    }
    for asc in [true, false] {
        for split in [true, false] {
            for op in ["p29", "p21", "p19", "p01", "delete", "fast"] {
                let p = format!("h{}{}{op}/", u8::from(asc), u8::from(split));
                let s = Settings {
                    sorting_ascending: asc,
                    ..Settings::default()
                };
                let name = |suffix: &str| format!("{p}{suffix}");
                r.insert_many([(name("1"), 1), (name("2"), 2), (name("3"), 3)], options(2))?;
                r.insert_with_settings(&name("2"), 202, options(9))?;
                if split {
                    r.insert(&name("21"), 88)?;
                    r.remove(&name("21"))?;
                }
                let mut scan = r.select_starts_with_net8::<i32>(p.as_str(), s);
                let mut result = vec![scan.next().unwrap()?];
                match op {
                    "delete" => r.remove(&name("2"))?,
                    "fast" => r.insert_with_settings(&name("2"), 203, options(14))?,
                    _ => r.insert(&name(&op[1..]), 99)?,
                }
                result.extend(scan.collect::<Result<Vec<_>>>()?);
                println!("history {p} {}", pairs(result));
            }
        }
    }
    conversion(&r)?;
    pressure(&r)?;
    r.dispose()?;
    r.dispose()?;
    let scan = |p: &str| {
        r.select_starts_with_net8::<i32>(p, Settings::default())
            .collect::<Result<Vec<_>>>()
    };
    let s = Settings::default();
    println!(
        "dispose {} {} {}",
        error(r.insert_net8(None, 123, s)),
        error(r.insert_many_net8(None::<Vec<(&str, i32)>>, s)),
        error(r.insert_bytes_many_net8(None::<Vec<(&str, Option<&[u8]>)>>, s))
    );
    println!(
        "dispose {} {} {}",
        error(r.remove_many(Vec::<&str>::new())),
        error(r.insert_many(Vec::<(&str, i32)>::new(), s)),
        error(r.select_many_net8::<i32>(Vec::<&str>::new(), s))
    );
    println!(
        "dispose {} {} {} {}",
        error(r.remove_many([""])),
        error(r.select_many_net8::<i32>([None], s)),
        error(r.insert_many([("", 1)], s)),
        error(r.insert_bytes_many([("", None)], s))
    );
    println!(
        "dispose {} {} {}",
        error(r.insert("a", 1)),
        error(r.remove("a")),
        error(r.select_net8::<i32>("a", Settings::default()))
    );
    println!(
        "dispose {} {} {}",
        error(r.remove("")),
        error(scan("a")),
        error(scan(""))
    );
    Ok(())
}

fn branches(r: &Resources, op: &str) -> Result<()> {
    for reverse in [false, true] {
        for fast in [false, true] {
            let p = format!("branches/{}/{}/", u8::from(reverse), u8::from(fast));
            if op == "create" {
                let keys = ["", "A", "A0", "A1", "B", "B0", "B1", "B2", "C", "C0", "z"];
                r.insert_many(
                    keys.iter()
                        .enumerate()
                        .map(|(i, k)| (format!("{p}{k}"), i as i32)),
                    options(if fast { 6 } else { 2 }),
                )?;
                r.remove(&format!("{p}C0"))?;
            }
            let mut scan =
                r.select_starts_with_net8::<i32>(p.as_str(), options(if reverse { 18 } else { 2 }));
            scan.settings_mut().sorting_ascending = !reverse;
            let mut result = vec![scan.next().unwrap()?];
            scan.settings_mut().sorting_ascending = reverse;
            scan.settings_mut().hold_in_memory = true;
            if op == "edit" {
                r.insert(&format!("{p}A~"), 11)?;
                r.insert(&format!("{p}B~"), 12)?;
                r.insert(&format!("{p}C~"), 13)?;
            }
            result.extend(scan.collect::<Result<Vec<_>>>()?);
            println!("branches {}", pairs(result));
        }
    }
    Ok(())
}

fn mutable() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let r = db.resources_net8()?;
    for reverse in [true, false] {
        for bits in 0..8 {
            let p = format!("mutable/{bits}/{}/", u8::from(reverse));
            r.insert_many((0..4).map(|i| (format!("{p}{i}"), i + 1)), options(2))?;
            let mut scan =
                r.select_starts_with_net8::<i32>(p.as_str(), options(if reverse { 18 } else { 2 }));
            scan.settings_mut().sorting_ascending = !reverse;
            let mut result = Vec::new();
            for step in 0..4 {
                scan.settings_mut().hold_in_memory = bits & (1 << step) != 0;
                result.push(scan.next().unwrap()?);
                let opt = scan.settings_mut();
                opt.sorting_ascending = !opt.sorting_ascending;
            }
            let names: Vec<_> = (0..4).rev().map(|i| format!("{p}{i}")).collect();
            let batch = r.select_many_net8::<i32>(names.iter().map(String::as_str), options(2))?;
            println!("mutable {} {}", pairs(result), pairs(batch));
        }
    }
    Ok(())
}
fn files(r: Resources, op: &str) -> Result<()> {
    branches(&r, op)?;
    for i in 0..32 {
        let s = options(i);
        let p = format!("files/{i}/");
        let name = |suffix: &str| format!("{p}{suffix}");
        match op {
            "create" => {
                r.insert_bytes_many(
                    [
                        (name("a"), Some(&[1, 2][..])),
                        (name("b"), None),
                        (name("c"), Some(&[][..])),
                        (name("Я"), Some(&[255][..])),
                    ],
                    Settings::default(),
                )?;
                r.insert_many([(name("d"), 7), (name("e"), 8)], s)?;
                r.insert_with_settings(&name("a"), i, s)?;
            }
            "edit" => {
                r.insert_bytes_many(
                    [
                        (name("b"), Some(&[][..])),
                        (name("c"), None),
                        (name("Я"), Some(&[254][..])),
                    ],
                    s,
                )?;
                r.remove_many([name("d"), name("d"), name("a")])?;
                r.insert_with_settings(&name("e"), i * 10, s)?;
            }
            "read" => {}
            _ => panic!("unknown operation"),
        }
        let rows = r
            .select_starts_with_net8::<Vec<u8>>(p.as_str(), s)
            .collect::<Result<Vec<_>>>()?;
        println!(
            "{i} {}",
            rows.into_iter()
                .map(|(k, v)| format!("{}={}", hex(k.as_bytes()), bytes(v)))
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    Ok(())
}
fn live(folder: Option<&str>) -> Result<()> {
    let mut id = 0;
    for ascending in [true, false] {
        for width in [1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64] {
            for init in 0..3 {
                for op in [
                    "", "A+", "FA+", "A-", "B+", "FB+", "B-", "Fa+", "Fa+ A+", "Fa+ A-", "FA+ A-",
                    "FA+ B+", "A+ FA-", "A+ FB-", "A- FA+", "A+ A-", "A- A+", "A~", "F~", "F~ A-",
                    "F~ B+", "F~ A~", "A- F~", "F~ B-", "B+ F~", "AB+", "AB-", "ABF", "erase",
                    "cut",
                ] {
                    if folder.is_some()
                        && (!(2..=3).contains(&width)
                            || init != 0
                            || !matches!(op, "A+" | "FA+ B+" | "erase" | "A- FA+" | "F~ A~"))
                    {
                        continue;
                    }
                    id += 1;
                    let db = if let Some(root) = folder {
                        DBreezeEngine::open(std::path::Path::new(root).join(format!("case-{id}")))?
                    } else {
                        DBreezeEngine::memory()?
                    };
                    let r = db.resources_net8()?;
                    let mut initial = vec![
                        ("p".to_owned(), 1),
                        ("pz".into(), 2),
                        ("pA".into(), 3),
                        ("pB".into(), 4),
                    ];
                    for i in 0..width {
                        let key = char::from(48 + i as u8);
                        initial.push((format!("pA{key}"), 100 + i));
                        initial.push((format!("pB{key}"), 200 + i));
                    }
                    if init == 1 {
                        initial.push(("pA~".into(), 8));
                        initial.push(("pB~".into(), 9));
                    }
                    r.insert_many(initial.clone(), options(if init == 2 { 6 } else { 2 }))?;
                    if init == 1 {
                        r.remove_many(["pA~", "pB~"])?;
                    }
                    r.insert_with_settings("pA", 203, options(1))?;
                    let mut scan = r.select_starts_with_net8::<i32>(
                        "p",
                        Settings {
                            sorting_ascending: ascending,
                            ..Default::default()
                        },
                    );
                    let mut result = vec![scan.next().unwrap()?];
                    for token in op.split_whitespace() {
                        match token {
                            "Fa+" => r.insert_with_settings("unrelated", 301, options(6))?,
                            "A+" | "FA+" => r.insert_with_settings(
                                "pA~",
                                302,
                                options(if token.len() == 3 { 6 } else { 2 }),
                            )?,
                            "B+" | "FB+" => r.insert_with_settings(
                                "pB~",
                                303,
                                options(if token.len() == 3 { 6 } else { 2 }),
                            )?,
                            "A-" => r.remove("pA0")?,
                            "B-" => r.remove("pB0")?,
                            "FA-" => r.insert_with_settings("pA0", 305, options(6))?,
                            "FB-" => r.insert_with_settings("pB0", 306, options(6))?,
                            "A~" | "F~" => r.insert_with_settings(
                                "pA",
                                307,
                                options(if token == "F~" { 6 } else { 2 }),
                            )?,
                            "AB+" | "ABF" => r.insert_many(
                                [("pA~", 308), ("pB~", 309)],
                                options(if token == "ABF" { 6 } else { 2 }),
                            )?,
                            "AB-" => r.remove_many(["pA0", "pB0"])?,
                            "erase" => r.remove_many(initial.iter().map(|(name, _)| name))?,
                            "cut" => r.remove_many(["p", "pz", "pA", "pB"])?,
                            _ => unreachable!(),
                        }
                    }
                    result.extend(scan.collect::<Result<Vec<_>>>()?);
                    println!(
                        "live {} {width} {init} [{op}] {}",
                        u8::from(ascending),
                        pairs(result)
                    );
                }
            }
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|s| s == "live") {
        live(args.get(2).map(String::as_str))?;
        if args.len() == 2 {
            mutable()?;
        }
        Ok(())
    } else if args.len() == 1 {
        clr(DBreezeEngine::memory()?.resources_net8()?)
    } else if args[1] == "clr" {
        clr(DBreezeEngine::open(&args[2])?.resources_net8()?)
    } else {
        files(DBreezeEngine::open(&args[2])?.resources_net8()?, &args[1])
    }
}
