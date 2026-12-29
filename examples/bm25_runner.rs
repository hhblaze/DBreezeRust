//! Line-oriented JSON harness for independent cross-engine checks.
//! Each line is a separate transaction: {"ops":[...],"commit":true}.
use dbreeze::{DBreezeEngine, Transaction, text_bm25::*};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead};

type Output<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    reserve: Vec<String>,
    ops: Vec<Op>,
    #[serde(default)]
    commit: bool,
}
#[derive(Deserialize)]
struct Op {
    op: String,
    #[serde(default)]
    table: String,
    #[serde(default)]
    data: Value,
}
fn execute(t: &mut Transaction<'_>, cmd: Op) -> Output<Value> {
    let name = &cmd.table;
    let d = cmd.data;
    match cmd.op.as_str() {
        "tokenize" => return Ok(json!(tokenize(d.as_str().ok_or("text")?))),
        "rrf" => {
            return Ok(json!(fuse_rrf(
                &serde_json::from_value::<Vec<Channel>>(d["lists"].clone())?,
                serde_json::from_value::<Option<std::collections::BTreeSet<i64>>>(
                    d["allowed"].clone()
                )?
                .as_ref(),
                serde_json::from_value(d["c"].clone())?,
                serde_json::from_value(d["limit"].clone())?
            )?));
        }
        "create" => t.text_bm25_create(name, &serde_json::from_value(d)?)?,
        "put" => t.text_bm25_insert_batch(name, serde_json::from_value::<Vec<Document>>(d)?)?,
        "delete" => t.text_bm25_remove_batch(name, &serde_json::from_value::<Vec<i64>>(d)?)?,
        "put_deferred" => {
            t.text_bm25_insert_batch_deferred(name, serde_json::from_value::<Vec<Document>>(d)?)?
        }
        "delete_deferred" => {
            t.text_bm25_remove_batch_deferred(name, &serde_json::from_value::<Vec<i64>>(d)?)?
        }
        "wabi_put" => t.text_insert_deferred(name, &[7], "", "known")?,
        "wabi_count" => {
            return Ok(json!(
                t.text_search(name, "", "known", false)?
                    .document_ids()
                    .count()
            ));
        }
        "pending" => return Ok(json!(t.text_bm25_pending(name)?)),
        "stats" => return Ok(json!(t.text_bm25_stats(name)?)),
        "summary" => return Ok(json!(t.text_bm25_verify_summary(name)?)),
        "verify" => return Ok(json!(t.text_bm25_verify(name)?)),
        "rebuild" => t.text_bm25_rebuild(name, d.as_str())?,
        "compact" => return Ok(json!(t.text_bm25_compact(name)?)),
        "text" => {
            return Ok(json!(
                t.text_bm25_search(name, &serde_json::from_value(d)?)?
            ));
        }
        "vector" => {
            return Ok(json!(
                t.text_vector_search(name, &serde_json::from_value(d)?)?
            ));
        }
        "hybrid" => {
            return Ok(json!(
                t.text_hybrid_rrf_search(name, &serde_json::from_value(d)?)?
            ));
        }
        "insert" => {
            t.insert(
                name,
                d["key"].as_i64().ok_or("key")?,
                d["value"].as_str().ok_or("value")?,
            )?;
        }
        "select" => {
            return Ok(json!(
                t.select::<i64, String>(name, d.as_i64().ok_or("key")?)?
                    .value()?
            ));
        }
        _ => return Err("unknown operation".into()),
    }
    Ok(Value::Null)
}
fn run(db: &DBreezeEngine, input: &str) -> Output<Vec<Value>> {
    let request: Request = serde_json::from_str(input)?;
    let mut t = db.get_transaction()?;
    if !request.reserve.is_empty() {
        t.synchronize_tables(
            &request
                .reserve
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )?;
    }
    let mut result = vec![];
    for cmd in request.ops {
        result.push(execute(&mut t, cmd)?);
    }
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--exit-before-decision"))
    {
        std::process::exit(81);
    }
    if request.commit {
        t.commit()?;
        if std::env::args_os().nth(2).as_deref()
            == Some(std::ffi::OsStr::new("--exit-after-decision"))
        {
            std::process::exit(82);
        }
    } else {
        t.rollback();
    }
    Ok(result)
}
fn main() -> Output<()> {
    let db = match std::env::args_os().nth(1) {
        Some(path) if std::env::var_os("BM25_AUDIT_SORT_BYTES").is_some() => {
            dbreeze::Configuration {
                folder: Some(path.into()),
                ..Default::default()
            }
            .with_bm25_sort_buffer_size(std::env::var("BM25_AUDIT_SORT_BYTES")?.parse()?)
            .open()?
        }
        Some(path) => DBreezeEngine::open(path)?,
        None => DBreezeEngine::memory()?,
    };
    for line in io::stdin().lock().lines() {
        let result = match run(&db, &line?) {
            Ok(v) => json!(v),
            Err(e) => json!({"error":e.to_string()}),
        };
        println!("{result}");
    }
    Ok(())
}
