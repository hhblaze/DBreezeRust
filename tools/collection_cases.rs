use dbreeze::{
    DBreezeEngine, Key, Pointer, Result, Transaction, data_types::Net8ArrayKey,
    utils::BytesProcessing,
};
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

const NAMES: [&str; 8] = ["", "a", "A", "ab", "b", "é", "🧊", "lost"];
const INPUTS: [&[usize]; 16] = [
    &[],
    &[6, 1, 0, 3, 7, 5],
    &[2, 4, 0],
    &[4, 2, 6, 0],
    &[2, 4, 0, 5],
    &[1, 3],
    &[],
    &[],
    &[1, 2, 3, 5, 0],
    &[4, 0, 6, 5],
    &[0, 2, 5, 6],
    &[],
    &[3, 5, 0],
    &[],
    &[2, 4, 0],
    &[1, 2],
];
fn id(key: &[u8]) -> usize {
    NAMES.iter().position(|k| k.as_bytes() == key).unwrap()
}
fn hex(value: Option<&[u8]>) -> String {
    value.map_or_else(
        || "-".into(),
        |x| format!("x{}", BytesProcessing::to_hex(x)),
    )
}

struct Series<'a> {
    group: String,
    name: String,
    medium: &'a str,
    kind: &'a str,
    level: u8,
    set: bool,
    previous: [Option<Pointer>; 8],
}

impl Series<'_> {
    fn write<K: Key>(
        &self,
        tx: &mut Transaction<'_>,
        items: Vec<(K, Option<Vec<u8>>)>,
        replace: bool,
    ) -> Result<()> {
        if self.level < 2 {
            let parent = (self.level == 1).then_some(([13u8].as_slice(), 2));
            if self.set {
                tx.insert_hash_set(
                    &self.name,
                    parent,
                    items.into_iter().map(|(k, _)| k),
                    replace,
                )
            } else if self.kind == "fold" {
                tx.insert_dictionary_net8(
                    &self.name,
                    parent,
                    items,
                    replace,
                    dbreeze::Net8DictionaryComparer::Custom,
                )
            } else {
                tx.insert_dictionary(&self.name, parent, items, replace)
            }
        } else {
            let mut outer = tx.insert_table(&self.name, 13u8, 2)?;
            let mut inner;
            let target = if self.level == 3 {
                inner = outer.get_table(19u8, 1)?;
                &mut inner
            } else {
                &mut outer
            };
            if self.set {
                target.insert_hash_set(items.into_iter().map(|(k, _)| k), replace)
            } else {
                target.insert_dictionary(items, replace)
            }
        }
    }

    fn snapshot(&mut self, tx: &Transaction<'_>, n: usize, stage: &str) -> Result<()> {
        let name = &self.name;
        let slot = (self.level == 1).then_some(([13u8].as_slice(), 2));
        let target = if self.level == 0 {
            None
        } else {
            let t = tx.select_table(name, 13u8, 2)?;
            Some(if self.level == 3 {
                t.get_table(19u8, 1)?
            } else {
                t
            })
        };
        let payload = if self.set {
            let keys = if self.level < 2 {
                tx.select_hash_set_net8::<Vec<u8>>(name, slot)?
            } else {
                target.as_ref().unwrap().select_hash_set_net8::<Vec<u8>>()?
            };
            let mut ids = keys
                .iter()
                .map(|k| k.as_deref().map_or(-1, |b| id(b) as i32))
                .collect::<Vec<_>>();
            ids.sort_unstable();
            ids.iter().map(i32::to_string).collect::<Vec<_>>().join(",")
        } else {
            let pairs = if self.level < 2 {
                tx.select_dictionary_net8::<Vec<u8>, Vec<u8>>(name, slot)
            } else {
                target
                    .as_ref()
                    .unwrap()
                    .select_dictionary_net8::<Vec<u8>, Vec<u8>>()
            };
            match pairs {
                Err(e) => {
                    if let Some(field) = dbreeze::utils::FieldError::from_io(&e) {
                        format!("!{}", field.exception_name())
                    } else {
                        return Err(e);
                    }
                }
                Ok(pairs) => {
                    let mut sorted = pairs
                        .into_iter()
                        .map(|(k, v)| (id(&k.unwrap()), hex(v.as_deref())))
                        .collect::<Vec<_>>();
                    sorted.sort();
                    sorted
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(",")
                }
            }
        };
        let mut state = Vec::new();
        for (i, key) in NAMES.iter().enumerate() {
            let row = if let Some(view) = &target {
                view.select_row::<_, Vec<u8>>(key.as_bytes())?
            } else {
                tx.select::<_, Vec<u8>>(name, key.as_bytes())?
            };
            let addr = row.link_to_value();
            if addr.is_some() {
                let mark = if addr == self.previous[i] { '=' } else { '+' };
                state.push(format!("{i}{mark}{}", hex(row.value_bytes()?)));
            }
            if stage == "final" {
                self.previous[i] = addr;
            }
        }
        println!(
            "{} {} {} {n} {stage} [{payload}] [{}]",
            self.group,
            self.medium,
            self.kind,
            state.join(",")
        );
        Ok(())
    }

    fn run(&mut self, db: &DBreezeEngine) -> Result<()> {
        for (n, input) in INPUTS.iter().enumerate() {
            let mut tx = db.get_transaction()?;
            tx.values_lazy_loading_is_on = n % 2 == 0 || n >= 12;
            let replace = !matches!(n, 1 | 2 | 6 | 8);
            let mut values = Vec::new();
            for &i in *input {
                let key = NAMES[i];
                if self.kind == "fold"
                    && values
                        .iter()
                        .any(|&(s, _): &(&str, _)| s.eq_ignore_ascii_case(key))
                {
                    continue;
                }
                let data = match i {
                    0 if n >= 12 => None,
                    5 => None,
                    3 => Some(vec![]),
                    _ => Some(vec![i as u8, n as u8]),
                };
                values.push((key, data));
            }
            let outcome = match self.kind {
                "utf" => self.write(
                    &mut tx,
                    values
                        .into_iter()
                        .map(|(k, v)| (dbreeze::data_types::DbUtf8(k.to_owned()), v))
                        .collect(),
                    replace,
                ),
                "bin" => {
                    if n == 9 {
                        values.push(("b", Some(vec![98, 99])))
                    }
                    self.write(
                        &mut tx,
                        values.into_iter().map(|(k, v)| (k.as_bytes(), v)).collect(),
                        replace,
                    )
                }
                "new" => self.write(
                    &mut tx,
                    values
                        .into_iter()
                        .map(|(k, v)| (Net8ArrayKey(k.as_bytes()), v))
                        .collect(),
                    replace,
                ),
                _ => self.write(&mut tx, values, replace),
            };
            let draft = match outcome {
                Ok(()) => "draft",
                Err(e)
                    if dbreeze::utils::FieldError::from_io(&e)
                        == Some(dbreeze::utils::FieldError::ArgumentNull) =>
                {
                    "!ArgumentNullException"
                }
                Err(e) => return Err(e),
            };
            self.snapshot(&tx, n, draft)?;
            if n == 3 || n == 5 {
                tx.rollback()
            } else {
                tx.commit()?
            }
            self.snapshot(&tx, n, "final")?;
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let base = format!(
        ".artifacts/test/collections-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (medium, path) in [
        ("m", "memory".to_owned()),
        ("d", base.clone()),
        ("r", format!("remote={base}/remote")),
    ] {
        let db = scan_store::open(&path)?;
        for level in 0..4 {
            for set in [false, true] {
                for kind in ["txt", "utf", "fold", "bin", "new"] {
                    let group = format!("{}{level}", if set { "set" } else { "map" });
                    let name = format!("{group}{kind}");
                    Series {
                        group,
                        name,
                        kind,
                        medium,
                        level,
                        set,
                        previous: [None; 8],
                    }
                    .run(&db)?;
                }
            }
        }
    }
    Ok(())
}
