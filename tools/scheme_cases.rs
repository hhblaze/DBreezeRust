use dbreeze::{
    Configuration, DBreezeEngine, Result, Scheme,
    exceptions::{DBreezeErrorCode, DBreezeException},
    remote::{Remote, RemoteTablesHandler},
    utils::FieldError,
};
use std::{io::BufWriter, path::PathBuf, sync::Arc};
#[allow(dead_code)]
mod json_samples;
use json_samples::Group;

const INITIAL: [&str; 32] = [
    "a",
    "ab",
    "a/z",
    "A",
    "á",
    "á",
    "Å",
    "Б",
    "Я",
    "e",
    "é",
    "ê",
    "中",
    "文",
    "☔",
    "🌫",
    "🎼",
    "𐐀",
    "𐐀/Ⅰ",
    "𐐀/Ⅱ",
    "a/🌎",
    "x/y/z",
    "mem/a",
    "mem/b",
    "mem/Я",
    "Зима/декабрь",
    "a b",
    "a.b",
    "a🦊",
    "ghost/1",
    "/",
    "//",
];
const MOVES: [(&str, &str); 17] = [
    ("a", "ab"),
    ("unknown", "ab"),
    ("unknown", "mem/a"),
    ("mem/a", "mem/b"),
    ("ab", "mem/other"),
    ("ab", "a"),
    ("a", "a\u{1}"),
    ("a\u{1}", "a"),
    ("a", "a\0"),
    ("a\0", "a"),
    ("e", "🌲"),
    ("🌲", "🌲/e"),
    ("🌲/e", "𐐀/Ⅲ"),
    ("x/y/z", "x"),
    ("𐐀/Ⅰ", "𐐀/Ⅱ"),
    ("mem/Я", "mem/я"),
    ("ghost/1", "ghost/2"),
];
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn names() -> Vec<Option<Vec<u16>>> {
    let mut keys = INITIAL.iter().map(|s| Some(units(s))).collect::<Vec<_>>();
    keys.push(None);
    keys.extend(
        [
            "", "*", "a/*", "a$", "#", "\\", "^", "@", "@ut", "~", "´", "𐐀/", "mem/", "Ж",
            "missing", "?", " ", "é/", "a/", "a\u{1}", "😀", "冬", "a/b", "a\0", "/a",
        ]
        .iter()
        .map(|s| Some(units(s))),
    );
    keys.extend([Some(vec![0xd800]), Some(vec![0xdfff]), Some(units("�"))]);
    keys
}
fn record(group: &mut Group, result: Result<String>) {
    let out = match result {
        Ok(value) => format!("={value}"),
        Err(e) if FieldError::from_io(&e) == Some(FieldError::NullReference) => "!null".into(),
        Err(e)
            if DBreezeException::from_io(&e)
                .is_some_and(|x| x.code == DBreezeErrorCode::DatabaseUnavailable)
                && e.to_string().ends_with("_DBreezeSchema") =>
        {
            "!locked".into()
        }
        Err(e) => format!("!{e}"),
    };
    group.record(out.as_bytes());
}
fn status(group: &mut Group, result: Result<()>) {
    record(group, result.map(|_| String::new()));
}
fn observe(group: &mut Group, s: &Scheme<'_>, name: Option<&[u16]>) {
    record(
        group,
        s.if_user_table_exists_net8(name)
            .map(|v| u8::from(v).to_string()),
    );
    record(
        group,
        s.get_user_table_names_starting_with_net8(name)
            .map(|v| v.join("|")),
    );
    record(
        group,
        s.get_table_path_from_table_name_net8(name).map(|p| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        }),
    );
}
fn main() -> Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut group = Group::default();
    let mut fresh = PathBuf::from(".artifacts/scheme-cases");
    fresh.push(format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&fresh)?;
    status(&mut group, Scheme::new_net8(None).map(drop));
    group.flush(&mut out, "null")?;
    for mode in ["memory", "disk", "remote"] {
        let mut cfg = Configuration::default();
        if mode == "remote" {
            cfg.folder = Some("test".into());
            cfg.remote = Some(Remote(Arc::new(RemoteTablesHandler::new(
                fresh.join("remote"),
            )?)));
        } else {
            if mode == "disk" {
                cfg.folder = Some(fresh.join("disk"));
            }
            cfg.alternative_locations.push(("mem/*".into(), None));
        }
        let engine = DBreezeEngine::with_config(cfg)?;
        for (i, name) in INITIAL.iter().enumerate() {
            let mut tx = engine.get_transaction()?;
            tx.insert(name, i as i32, 100 + i as i32)?;
            tx.commit()?;
        }
        let scheme = engine.scheme();
        let all = names();
        let a = units("a");
        match Scheme::new_net8(Some(&engine)) {
            Ok(mut second) => {
                status(&mut group, Ok(()));
                observe(&mut group, &second, Some(&a));
                observe(&mut group, &second, None);
                second.dispose();
                second.dispose();
                observe(&mut group, &second, Some(&a));
                status(&mut group, second.rename_table("a", "b"));
                status(&mut group, second.delete_table("a"));
                status(&mut group, second.rename_table("#", "b"));
            }
            Err(error) => status(&mut group, Err(error)),
        }
        observe(&mut group, &scheme, Some(&a));
        group.flush(&mut out, &format!("{mode}-constructor"))?;
        for name in &all {
            observe(&mut group, &scheme, name.as_deref());
        }
        group.flush(&mut out, &format!("{mode}-lookup"))?;
        for name in &all {
            let name = name.as_deref();
            status(&mut group, scheme.rename_table_net8(name, name));
            status(
                &mut group,
                scheme.rename_table_net8(Some(&units("never-created")), name),
            );
            status(
                &mut group,
                scheme.rename_table_net8(name, Some(&units("@"))),
            );
        }
        group.flush(&mut out, &format!("{mode}-validation"))?;
        for (old, next) in MOVES {
            let (old, next) = (units(old), units(next));
            status(
                &mut group,
                scheme.rename_table_net8(Some(&old), Some(&next)),
            );
            observe(&mut group, &scheme, Some(&old));
            observe(&mut group, &scheme, Some(&next));
            observe(&mut group, &scheme, None);
        }
        group.flush(&mut out, &format!("{mode}-rename"))?;
        for name in all
            .into_iter()
            .chain(MOVES.map(|(_, next)| Some(units(next))))
        {
            let name = name.as_deref();
            status(&mut group, scheme.delete_table_net8(name));
            observe(&mut group, &scheme, name);
            observe(&mut group, &scheme, None);
            status(&mut group, scheme.delete_table_net8(name));
        }
        group.flush(&mut out, &format!("{mode}-delete"))?;

        let protected = ["guard/\u{fffd}", "guard/\u{10400}", "guard/other"];
        for (i, name) in protected.into_iter().enumerate() {
            let mut tx = engine.get_transaction()?;
            tx.insert(name, 1, 71 + i as i32)?;
            tx.commit()?;
        }
        let paths = protected
            .iter()
            .map(|name| scheme.get_table_path_from_table_name(name))
            .collect::<Result<Vec<_>>>()?;
        let other = units(protected[2]);
        for unit in [0xd801, 0xdc00] {
            let mut raw = units("guard/");
            raw.push(unit);
            let broken = Some(raw.as_slice());
            observe(&mut group, &scheme, broken);
            status(&mut group, scheme.rename_table_net8(broken, Some(&other)));
            status(&mut group, scheme.rename_table_net8(Some(&other), broken));
            status(&mut group, scheme.delete_table_net8(broken));
            let tx = engine.get_transaction()?;
            for (i, name) in protected.into_iter().enumerate() {
                observe(&mut group, &scheme, Some(&units(name)));
                assert_eq!(scheme.get_table_path_from_table_name(name)?, paths[i]);
                assert_eq!(tx.count(name)?, 1);
                assert_eq!(
                    tx.select::<i32, i32>(name, 1)?.value()?,
                    Some(71 + i as i32)
                );
            }
        }
        group.flush(&mut out, &format!("{mode}-utf16"))?;
    }
    Ok(())
}
