use dbreeze::{
    DBreezeEngine, Key, Result,
    data_types::{
        DataTypesConvertor as C, DateTime, DbAscii, DbText, DbUnicode, DbUtf8, Decimal, Guid,
    },
    exceptions::{DBreezeErrorCode, DBreezeException},
    utils::{BytesProcessing as B, FieldError},
};

fn hex(value: Option<&[u8]>) -> String {
    value.map_or_else(|| "null".into(), B::to_hex)
}
fn failure<T>(result: Result<T>) -> String {
    let err = result.err().expect("expected failed operation");
    if let Some(code) = FieldError::from_io(&err) {
        return code.exception_name().into();
    }
    DBreezeException::from_io(&err).unwrap().to_string()
}

fn keys() -> Result<()> {
    fn scalar<T: Copy>(v: T) -> Result<()>
    where
        Option<T>: Key,
    {
        assert_eq!(C::convert_optional_key(Some(&None::<T>))?, None);
        assert_eq!(C::convert_value(&None::<T>)?, None);
        let key = failure(C::convert_optional_key(Some(&Some(v))));
        let data = match C::convert_value(&Some(v)) {
            Ok(value) => hex(value.as_deref()),
            err => failure(err),
        };
        let boxed = B::to_bytes(&[&Some(v)])?;
        println!("field {key} {data} {}", hex(boxed.as_deref()));
        Ok(())
    }
    scalar(i8::MIN)?;
    scalar(u8::MAX)?;
    scalar(i16::MIN)?;
    scalar(u16::MAX)?;
    scalar(i32::MIN)?;
    scalar(u32::MAX)?;
    scalar(i64::MIN)?;
    scalar(u64::MAX)?;
    scalar(1.25f32)?;
    scalar(-3.75f64)?;
    scalar(false)?;
    scalar('A')?;
    scalar(DateTime(123))?;
    scalar(Decimal {
        coefficient: -125,
        scale: 2,
    })?;
    scalar(Guid([0; 16]))?;
    assert_eq!(C::convert_back_net8::<Option<Guid>>(None)?, None);
    assert!(failure(C::convert_back_net8::<Option<Guid>>(Some(&[1; 16]))).contains("System.Guid"));
    Ok(())
}
const OLD: [&str; 4] = ["", "x", "foo", "other"];
fn create(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["t0", "t1", "t2", "t3", "main", "other"])?;
    for table in ["t0", "t1", "t2", "t3"] {
        tx.insert(table, "", 15)?;
        tx.insert(table, "x", 16)?;
        tx.insert(table, "foo", 17)?;
        tx.insert(table, "foo.other", 18)?;
    }
    tx.insert("main", "", 21)?;
    tx.insert("main", "draft", 22)?;
    tx.insert_table("main", "nested", 0)?.insert("", 23)?;
    tx.insert("other", 1, 24)?;
    tx.commit()
}
fn trials(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["main", "other"])?;
    macro_rules! miss {
        ($k:expr) => {{
            let key = $k;
            assert!(!tx.select::<_, i32>("main", &key)?.exists());
            assert_eq!(tx.remove_returning("main", &key)?, None);
            assert_eq!(tx.select::<_, i32>("main", "")?.value()?, Some(21));
            let mut nested = tx.insert_table("main", "nested", 0)?;
            assert!(!nested.select_row::<_, i32>(&key)?.exists());
            assert!(!nested.remove_key(&key)?);
            assert_eq!(nested.select::<i32>("")?, Some(23));
        }};
    }
    miss!(None::<i32>);
    miss!(None::<Guid>);
    miss!(None::<Vec<u8>>);
    miss!(None::<String>);
    miss!(DbText::<DbUtf8>::new(None));
    miss!(DbText::<DbUnicode>::new(None));
    miss!(DbText::<DbAscii>::new(None));
    assert!(!tx.select::<_, i32>("absent", Some(1))?.exists());
    let e = tx.change_key_net8("main", None, Some("other")).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&e).unwrap().code,
        DBreezeErrorCode::NullKey
    );
    tx.rollback();
    for n in 0..6 {
        tx.insert("main", "draft", 30)?;
        tx.insert("other", 1, 31)?;
        let key = None::<String>;
        let status = match n {
            0 => failure(tx.insert("main", key, 1)),
            1 => failure(tx.insert_part("main", key, 1, 0)),
            2 => failure(tx.insert_or_skip("main", key, 1, true)),
            3 => failure(tx.insert("main", Some(1), 1)),
            4 => failure(tx.insert_table("main", "nested", 0)?.insert(key, 123)),
            _ => failure(
                tx.insert_table("main", "nested", 0)?
                    .insert_part(key, 123, 0),
            ),
        };
        let draft = tx.select::<_, i32>("main", "draft")?.value_net8()?;
        let side = tx.select::<_, i32>("other", 1)?.value_net8()?;
        println!("draft {n} {status} {draft} {side}");
        tx.rollback();
    }
    Ok(())
}
fn edit(db: &DBreezeEngine) -> Result<()> {
    let mut tx = db.get_transaction()?;
    tx.synchronize_tables(&["t0", "t1", "t2", "t3"])?;
    for (i, key) in OLD.into_iter().enumerate() {
        let status = failure(tx.change_key_net8(&format!("t{i}"), Some(key), None));
        println!("change {i} {status}");
    }
    tx.commit()
}
fn read(db: &DBreezeEngine) -> Result<()> {
    let tx = db.get_transaction()?;
    for i in 0..4 {
        let table = format!("t{i}");
        let mut rows = Vec::new();
        for row in tx.select_forward::<Vec<u8>, i32>(&table)? {
            let row = row?;
            rows.push(format!("{}={}", B::to_hex(&row.key), row.value_net8()?));
        }
        println!("rows {i} {} {}", tx.count(&table)?, rows.join(","));
    }
    assert_eq!(tx.select::<_, i32>("main", "")?.value()?, Some(21));
    assert_eq!(tx.select::<_, i32>("main", "draft")?.value()?, Some(22));
    assert_eq!(
        tx.select_table("main", "nested", 0)?.select::<i32>("")?,
        Some(23)
    );
    assert_eq!(tx.select::<_, i32>("other", 1)?.value()?, Some(24));
    Ok(())
}
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap();
    let db = if mode == "memory" {
        DBreezeEngine::memory()?
    } else {
        DBreezeEngine::open(args.next().unwrap())?
    };
    if matches!(mode.as_str(), "create" | "memory") {
        create(&db)?
    }
    if mode == "memory" {
        keys()?;
        read(&db)?
    }
    if matches!(mode.as_str(), "edit" | "memory") {
        trials(&db)?;
        edit(&db)?
    }
    read(&db)
}
