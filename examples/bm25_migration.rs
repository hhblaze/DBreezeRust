//! Opt-in import from an existing, quiescent i64 -> String table.
//! This example uses a separate index and never touches any WABI table.
use dbreeze::{
    DBreezeEngine, Result, Scan,
    text_bm25::{Definition, Document, Query},
};

fn article(id: i64, body: String) -> Document {
    Document {
        id,
        text: [("body".into(), body)].into(),
        ..Default::default()
    }
}

fn migrate(db: &DBreezeEngine) -> Result<()> {
    {
        let mut setup = db.get_transaction()?;
        setup.text_bm25_create("ArticlesBM25", &Definition::default())?;
        setup.commit()?;
    }
    let mut bookmark = None;
    loop {
        // Finish the source iterator before opening the writer.
        let batch = {
            let tx = db.get_transaction()?;
            let mut scan = Scan::default().committed().pin_snapshot().eager();
            if let Some(key) = bookmark {
                scan = scan.start(key, false)?;
            }
            tx.scan::<i64, String>("Articles", scan)?
                .take(1000)
                .map(|row| {
                    let row = row?;
                    Ok(article(row.key, row.value()?.unwrap_or_default()))
                })
                .collect::<Result<Vec<_>>>()?
        };
        let Some(last) = batch.last().map(|d| d.id) else {
            break;
        };
        let mut tx = db.get_transaction()?;
        tx.text_bm25_insert_batch("ArticlesBM25", batch)?;
        tx.commit()?;
        bookmark = Some(last);
    }
    let tx = db.get_transaction()?;
    assert_eq!(
        tx.text_bm25_verify("ArticlesBM25")?.count,
        tx.count("Articles")?
    );
    Ok(())
}

fn main() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        for id in 0i64..1003 {
            tx.insert("Articles", id, format!("Manual {id}"))?;
        }
        tx.commit()?;
    }
    migrate(&db)?;
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["Articles", "ArticlesBM25"])?;
        tx.insert("Articles", 42i64, "Pump GF")?;
        tx.text_bm25_insert("ArticlesBM25", article(42, "Pump GF".into()))?;
        tx.commit()?;
    }
    let tx = db.get_transaction()?;
    let result = tx.text_bm25_search(
        "ArticlesBM25",
        &Query {
            text: "GF".into(),
            ..Default::default()
        },
    )?;
    assert_eq!(result.items[0].id, 42);
    Ok(())
}
