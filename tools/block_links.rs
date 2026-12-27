use dbreeze::{
    BlockAddress, DBreezeEngine, NestedTable, Result, Transaction,
    utils::{BytesProcessing, FieldError},
};
use std::time::{SystemTime, UNIX_EPOCH};
#[allow(dead_code)]
#[path = "support/scan_store.rs"]
mod scan_store;

const SEED: &[u8] = &[10, 20, 30, 40, 50, 60];
const VALUES: [Option<&[u8]>; 5] = [
    None,
    Some(&[]),
    Some(&[1, 2]),
    Some(&[9, 8, 7, 6, 5, 4]),
    Some(&[33, 11, 99, 77, 2, 4, 255]),
];
fn flag(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}
fn hex(value: Option<&[u8]>) -> String {
    value.map_or_else(
        || "-".into(),
        |v| format!("x{}", BytesProcessing::to_hex(v)),
    )
}
fn describe(value: Result<String>) -> Result<String> {
    match value {
        Ok(v) => Ok(v),
        Err(e) if e.to_string() == "FSR.WriteByOffset: data == null || data.Length == 0" => {
            Ok("Exception".into())
        }
        Err(e) => {
            if let Some(field) = FieldError::from_io(&e) {
                Ok(field.exception_name().into())
            } else {
                Err(e)
            }
        }
    }
}
fn addr(ptr: &[u8], old: &BlockAddress) -> String {
    if ptr.len() != 16 {
        return hex(Some(ptr));
    }
    let tag = if ptr[..8] == [0; 8] {
        "z"
    } else if ptr[3..8] == old[3..8] {
        "s"
    } else {
        "n"
    };
    format!("{tag}{}{}", hex(Some(&ptr[..3])), hex(Some(&ptr[8..])))
}
fn shapes(original: BlockAddress) -> Vec<Option<Vec<u8>>> {
    let change = |i: usize, v| {
        let mut p = original;
        p[i] = v;
        Some(p.to_vec())
    };
    let mut nil = original;
    nil[12] = 128;
    nil[15] = 0;
    vec![
        None,
        Some(vec![]),
        Some(vec![1]),
        Some(original[..8].to_vec()),
        Some(original[..15].to_vec()),
        Some([original.as_slice(), &[1]].concat()),
        Some(vec![0; 16]),
        Some(original.to_vec()),
        change(0, 1),
        change(1, 255),
        change(2, 128),
        Some(nil.to_vec()),
        change(12, 128),
        change(15, 0),
        change(15, 2),
        change(11, 0),
        change(11, 2),
        change(8, 128),
    ]
}
enum Writer<'t, 'a> {
    Main(&'t mut Transaction<'a>, &'t str),
    Child(NestedTable<'t>),
}
impl<'t, 'a> Writer<'t, 'a> {
    fn new(tx: &'t mut Transaction<'a>, name: &'t str, nested: bool) -> Result<Self> {
        if nested {
            Ok(Self::Child(tx.insert_table(name, 0, 0)?))
        } else {
            Ok(Self::Main(tx, name))
        }
    }
    fn put(&mut self, initial: Option<&[u8]>, data: Option<&[u8]>) -> Result<BlockAddress> {
        match self {
            Self::Main(tx, name) => tx.insert_data_block_net8(name, initial, data),
            Self::Child(sub) => sub.insert_data_block_net8(initial, data),
        }
    }
    fn close(self) {
        if let Self::Child(t) = self {
            t.close_table();
        }
    }
    fn read(&self, p: &BlockAddress) -> Result<String> {
        let value = match self {
            Self::Main(tx, name) => tx.select_data_block_net8(name, Some(p))?,
            Self::Child(sub) => sub.select_data_block_net8(Some(p))?,
        };
        Ok(hex(value.as_deref()))
    }
}
fn dynamic(db: &DBreezeEngine, m: &str, nested: bool, append: bool) -> Result<()> {
    let group = if nested { "child" } else { "main" };
    let name = format!("blocks-{group}-{}", flag(append));
    let label = format!("{group} {m} {}", flag(append));
    let first = {
        let mut tx = db.get_transaction()?;
        let p = {
            let mut t = Writer::new(&mut tx, &name, nested)?;
            let p = t.put(None, Some(SEED))?;
            match &mut t {
                Writer::Main(t, n) => {
                    t.insert(n, 1, p)?;
                }
                Writer::Child(t) => {
                    t.insert(1, p)?;
                }
            }
            t.close();
            p
        };
        tx.commit()?;
        p
    };
    let shapes = shapes(first);
    {
        let tx = db.get_transaction()?;
        let sub = nested.then(|| tx.select_table(&name, 0, 0)).transpose()?;
        for (i, input) in shapes.iter().enumerate() {
            let v = if let Some(t) = &sub {
                t.select_data_block_net8(input.as_deref())
            } else {
                tx.select_data_block_net8(&name, input.as_deref())
            };
            println!(
                "{label} read {i} {}",
                describe(v.map(|v| hex(v.as_deref())))?
            );
        }
    }
    {
        let mut tx = db.get_transaction()?;
        for (i, input) in shapes.iter().enumerate() {
            for (v, data) in VALUES.into_iter().enumerate() {
                let after = {
                    let mut t = Writer::new(&mut tx, &name, nested)?;
                    if append {
                        match &mut t {
                            Writer::Child(t) => t.technical_set_table_overwrite_is_not_allowed(),
                            Writer::Main(t, n) => {
                                t.technical_set_table_overwrite_is_not_allowed(n)?
                            }
                        }
                    }
                    let value = describe((|| {
                        let p = t.put(input.as_deref(), data)?;
                        Ok(format!(
                            "{} {} {}",
                            addr(&p, &first),
                            t.read(&p)?,
                            t.read(&first)?
                        ))
                    })())?;
                    t.close();
                    value
                };
                println!("{label} edit {i} {v} {after}");
                tx.rollback();
            }
        }
    }
    {
        let mut tx = db.get_transaction()?;
        {
            let mut t = Writer::new(&mut tx, &name, nested)?;
            let p = t.put(Some(&first), VALUES[3])?;
            let q = t.put(Some(&p), VALUES[2])?;
            println!(
                "{label} repeated {} {} {}",
                t.read(&first)?,
                t.read(&p)?,
                t.read(&q)?
            );
            t.close();
        }
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let final_value = if nested {
        tx.select_table(&name, 0, 0)?
            .select_data_block_net8(Some(&first))?
    } else {
        tx.select_data_block_net8(&name, Some(&first))?
    };
    println!("{label} final {}", hex(final_value.as_deref()));
    Ok(())
}
fn fixed(db: &DBreezeEngine, m: &str, append: bool) -> Result<()> {
    let name = format!("blocks-fixed-{}", flag(append));
    let label = format!("fixed {m} {}", flag(append));
    let first: BlockAddress = {
        let mut tx = db.get_transaction()?;
        let p = tx.insert_data_block_with_fixed_address_net8(&name, None, SEED)?;
        tx.insert(&name, 1, &p)?;
        tx.commit()?;
        p.try_into().unwrap()
    };
    let mut tx = db.get_transaction()?;
    for (i, input) in shapes(first).iter().enumerate() {
        let input = input.as_deref();
        let value = tx.select_data_block_with_fixed_address_net8::<Vec<u8>>(&name, input);
        println!(
            "{label} read {i} {}",
            describe(value.map(|v| hex(v.as_deref())))?
        );
        for (v, data) in VALUES.into_iter().enumerate() {
            if append {
                tx.technical_set_table_overwrite_is_not_allowed(&name)?;
            }
            let after = describe((|| {
                let p = tx.insert_data_block_with_fixed_address_net8(&name, input, data)?;
                let current =
                    tx.select_data_block_with_fixed_address_net8::<Vec<u8>>(&name, Some(&p))?;
                let stored =
                    tx.select_data_block_with_fixed_address_net8::<Vec<u8>>(&name, Some(&first))?;
                Ok(format!(
                    "{} {} {}",
                    addr(&p, &first),
                    hex(current.as_deref()),
                    hex(stored.as_deref())
                ))
            })())?;
            println!("{label} edit {i} {v} {after}");
            tx.rollback();
        }
    }
    Ok(())
}
fn sentinel(db: &DBreezeEngine, m: &str) -> Result<()> {
    let offset = |p: BlockAddress| u64::from_be_bytes(p[..8].try_into().unwrap());
    for (i, input) in [None, Some(&[][..]), Some(&[0; 16]), Some(&[0; 15])]
        .into_iter()
        .enumerate()
    {
        let table = format!("fixed-sentinel-{i}");
        let mut tx = db.get_transaction()?;
        let start = offset(tx.insert_data_block_net8(&table, None, Some(&[77]))?);
        let null_descriptor;
        let input = if input.is_some_and(|p| p.len() == 15) {
            let err = tx
                .insert_data_block_with_fixed_address_net8(&table, input, SEED)
                .unwrap_err();
            assert_eq!(FieldError::from_io(&err), Some(FieldError::Argument));
            null_descriptor = tx.insert_data_block_net8(&table, None, None)?;
            Some(null_descriptor.as_slice())
        } else {
            input
        };
        let returned = tx.insert_data_block_with_fixed_address_net8(&table, input, SEED)?;
        let end = offset(tx.insert_data_block_net8(&table, None, Some(&[78]))?);
        tx.commit()?;
        drop(tx);
        let mut expected = [0; 16];
        expected[..8].copy_from_slice(&(start + 1 + SEED.len() as u64).to_be_bytes());
        expected[11] = 16;
        expected[15] = 16;
        let tx = db.get_transaction()?;
        let value =
            tx.select_data_block_with_fixed_address_net8::<Vec<u8>>(&table, Some(&returned))?;
        let actual =
            tx.select_data_block_with_fixed_address_net8::<Vec<u8>>(&table, Some(&expected))?;
        println!(
            "sentinel {m} {i} {} {} {} {}",
            end - start,
            flag(returned == expected),
            hex(value.as_deref()),
            hex(actual.as_deref())
        );
    }
    Ok(())
}
fn typed(db: &DBreezeEngine, m: &str, append: bool) -> Result<()> {
    use dbreeze::data_types::FromDbValue;
    let table = format!("fixed-typed-{}", flag(append));
    struct Series<'a> {
        db: &'a DBreezeEngine,
        table: &'a str,
        m: &'a str,
        append: bool,
    }
    impl Series<'_> {
        fn run<T: FromDbValue + dbreeze::Encode>(
            &self,
            kind: &str,
            values: &[T],
            render: impl Fn(T::Output) -> String,
        ) -> Result<()> {
            let table = self.table;
            for (i, value) in values.iter().enumerate() {
                let prefix = format!("typed {} {} {kind} {i}", self.m, flag(self.append));
                let check = |tx: &Transaction<'_>, stage: &str, p: &[u8]| -> Result<()> {
                    let value =
                        render(tx.select_data_block_with_fixed_address_net8::<T>(table, Some(p))?);
                    let inner = tx.select_data_block_net8(table, Some(p))?;
                    let bytes = tx.select_data_block_net8(table, inner.as_deref())?;
                    println!("{prefix} {stage} {value} {}", hex(bytes.as_deref()));
                    Ok(())
                };
                let p = {
                    let mut tx = self.db.get_transaction()?;
                    if self.append {
                        tx.technical_set_table_overwrite_is_not_allowed(table)?;
                    }
                    let p = tx.insert_data_block_with_fixed_address_net8(table, None, value)?;
                    check(&tx, "first", &p)?;
                    tx.commit()?;
                    let next = tx.insert_data_block_with_fixed_address_net8(
                        table,
                        Some(&p),
                        values.last().unwrap(),
                    )?;
                    assert_eq!(next, p);
                    check(&tx, "pending", &p)?;
                    tx.rollback();
                    check(&tx, "rollback", &p)?;
                    tx.insert_data_block_with_fixed_address_net8(
                        table,
                        Some(&p),
                        values.last().unwrap(),
                    )?;
                    tx.commit()?;
                    p
                };
                check(&self.db.get_transaction()?, "final", &p)?;
            }
            Ok(())
        }
    }
    let series = Series {
        db,
        table: &table,
        m,
        append,
    };
    series.run(
        "nullable",
        &[
            None,
            Some(i32::MIN),
            Some(-1),
            Some(0),
            Some(1),
            Some(i32::MAX),
        ],
        |x| x.map_or_else(|| "-".into(), |x| x.to_string()),
    )?;
    series.run("long", &[i64::MIN, -1, 0, 1, i64::MAX], |x| x.to_string())?;
    series.run("bool", &[Some(true), Some(false), None], |x| {
        x.map_or("-", flag).into()
    })?;
    let strings = [
        None,
        Some(""),
        Some("Я"),
        Some("🧊"),
        Some("a\\b\0C"),
        Some("0123456789"),
    ]
    .map(|s| s.map(str::to_owned));
    series.run("text", &strings, |x| hex(x.as_ref().map(String::as_bytes)))?;
    series.run(
        "double",
        &[-123.5f64, -0.0, 0.0, 0.25, 1.0, 65535.75],
        |x| format!("{:016X}", x.to_bits()),
    )?;
    Ok(())
}
fn main() -> Result<()> {
    let folder = format!(
        ".artifacts/block-cases/{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    for (m, path) in [
        ("m", "memory".into()),
        ("d", format!("{folder}/d")),
        ("r", format!("remote={folder}/r")),
    ] {
        let db = scan_store::open(&path)?;
        sentinel(&db, m)?;
        for append in [false, true] {
            dynamic(&db, m, false, append)?;
            dynamic(&db, m, true, append)?;
            fixed(&db, m, append)?;
            typed(&db, m, append)?;
        }
        let tx = db.get_transaction()?;
        let sub = tx.select_table("missing", 1, 0)?;
        for input in shapes([0; 16]) {
            let input = input.as_deref();
            let a = describe(
                tx.select_data_block_net8("missing", input)
                    .map(|p| hex(p.as_deref())),
            )?;
            let b = describe(sub.select_data_block_net8(input).map(|p| hex(p.as_deref())))?;
            let c = describe(
                tx.select_data_block_with_fixed_address_net8::<i32>("missing", input)
                    .map(|n| n.to_string()),
            )?;
            println!("missing {m} {a} {b} {c}");
        }
    }
    Ok(())
}
