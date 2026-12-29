use dbreeze::{DBreezeEngine, Result, text_bm25::*};
use serde_json::json;

fn doc(id: i64, text: &str, vector: [f64; 2]) -> Document {
    Document {
        id,
        text: [("body".into(), text.into())].into(),
        meta: [("age".into(), json!(id))].into(),
        vector: Some(vector.into()),
        space: "test".into(),
        ..Default::default()
    }
}
fn schema() -> Definition {
    Definition {
        dimension: 2,
        space: "test".into(),
        metadata: [("age".into(), Kind::Int64)].into(),
        ..Default::default()
    }
}
#[test]
fn sort_buffer_is_local_to_the_configuration() -> Result<()> {
    use dbreeze::{Configuration, Net8Configuration};
    assert_eq!(DEFAULT_SORT_BUFFER_SIZE, 40 * 1024 * 1024);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".artifacts")
        .join(format!(
            "bm25-buffer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    let has_scratch = || -> Result<bool> {
        for entry in std::fs::read_dir(&path)? {
            if entry?
                .file_name()
                .to_string_lossy()
                .starts_with(".dbreeze-bm25-")
            {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let config = Configuration {
        folder: Some(path.clone()),
        ..Default::default()
    };
    assert!(config.clone().with_bm25_sort_buffer_size(0).open().is_err());
    assert!(!path.exists());
    let body = "x".repeat(38000);
    let docs = || (0..64).map(|id| doc(id, &body, [1., 0.]));
    {
        let db = DBreezeEngine::with_config(config.clone())?;
        let mut tx = db.get_transaction()?;
        tx.text_bm25_create("s", &schema())?;
        tx.text_bm25_insert_batch("s", docs())?;
        assert!(!has_scratch()?);
        tx.rollback();
    }
    {
        let db = config.with_bm25_sort_buffer_size(64 * 1024).open()?;
        let mut tx = db.get_transaction()?;
        tx.text_bm25_create("s", &schema())?;
        tx.text_bm25_insert_batch("s", docs())?;
        assert!(has_scratch()?);
        assert_eq!(tx.text_bm25_verify_summary("s")?.count, 64);
        tx.rollback();
        assert!(!has_scratch()?);
        tx.text_bm25_create("s", &schema())?;
        tx.text_bm25_insert_batch("s", docs())?;
        tx.commit()?;
        tx.text_bm25_rebuild("s", None)?;
        tx.commit()?;
        assert!(!has_scratch()?);
    }
    {
        let config = Net8Configuration {
            dbreeze_data_folder_name: Some(path.clone()),
            ..Default::default()
        };
        let db = config.with_bm25_sort_buffer_size(1024).open()?;
        let mut tx = db.get_transaction()?;
        assert_eq!(tx.text_bm25_verify("s")?.df[&body], 64);
        tx.text_bm25_insert_deferred("s", doc(65, &body, [0., 1.]))?;
        assert!(has_scratch()?);
        tx.commit()?;
        drop(tx);
        db.wait_for_text_indexing()?;
        assert!(!has_scratch()?);
    }
    {
        let db = DBreezeEngine::open(&path)?;
        assert_eq!(db.get_transaction()?.text_bm25_verify("s")?.df[&body], 65);
    }
    std::fs::remove_dir_all(path)
}

#[test]
fn deferred_edits_and_wabi_use_independent_queues() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.synchronize_tables(&["s", "legacy", "source"])?;
        tx.text_bm25_create("s", &schema())?;
        tx.text_bm25_insert("s", doc(1, "initial", [1., 0.]))?;
        tx.commit()?;
        tx.text_bm25_remove_deferred("s", 1)?;
        tx.rollback();
        tx.commit()?;
        assert_eq!(db.pending_index_tasks()?, 0);
        tx.text_insert_net8(Some("legacy"), Some(&[3]), None, Some("blue"), true, 3)?;
        tx.insert("source", 1i64, "ok")?;
        tx.text_bm25_insert_deferred("s", doc(1, "stale", [1., 1.]))?;
        tx.text_bm25_insert_batch_deferred(
            "s",
            [doc(128, "first", [1., 2.]), doc(128, "final", [1., 3.])],
        )?;
        assert!(
            tx.text_bm25_insert_batch_deferred(
                "s",
                [doc(3, "bad", [1., 1.]), doc(-1, "invalid", [1., 1.])]
            )
            .is_err()
        );
        assert_eq!(tx.text_bm25_pending("s")?, 2);
        assert_eq!(tx.text_bm25_verify("s")?.df["initial"], 1);
        tx.commit()?;
        assert_eq!(db.pending_index_tasks()?, 2); // WABI row and BM25 marker
        tx.text_bm25_insert_deferred("s", doc(128, "final", [1., 3.]))?;
        tx.commit()?;
        assert_eq!(db.pending_index_tasks()?, 2);
        // The worker is waiting for the writer. Cancel queued ID 1 even
        // though its immediate replacement equals the indexed document.
        tx.text_bm25_insert("s", doc(1, "initial", [1., 0.]))?;
        tx.commit()?;
        assert_eq!(tx.text_bm25_pending("s")?, 1);
    }
    db.wait_for_text_indexing()?;
    assert_eq!(db.pending_index_tasks()?, 0);
    {
        let mut tx = db.get_transaction()?;
        assert_eq!(
            tx.text_search("legacy", "", "blue", false)?
                .document_ids()
                .next(),
            Some(vec![3])
        );
        assert_eq!(tx.text_bm25_pending("s")?, 0);
        let stats = tx.text_bm25_verify("s")?;
        assert_eq!(stats.count, 2);
        assert_eq!(stats.df["final"], 1);
        assert_eq!(stats.df["initial"], 1);
        assert_eq!(tx.text_bm25_verify_summary("s")?.terms, 2);
        tx.text_bm25_remove_batch_deferred("s", &[128, 1])?;
        tx.commit()?;
    }
    db.wait_for_text_indexing()?;
    assert_eq!(
        db.get_transaction()?.text_bm25_verify_summary("s")?.count,
        0
    );
    Ok(())
}

#[test]
fn updates_and_graph_overlay() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.synchronize_tables(&["articles", "s", "graph"])?;
    t.text_bm25_create("s", &schema())?;
    t.insert("articles", 3i64, "abc")?;
    let a = doc(3, "GF GF", [3., 4.]);
    let b = doc(7, "GF", [4., 3.]);
    t.text_bm25_insert_batch("s", [a.clone(), b.clone()])?;
    t.commit()?;
    let mut q = Query {
        text: "gf".into(),
        vector: vec![1., 0.],
        space: "test".into(),
        explain: true,
        ..Default::default()
    };
    assert_eq!(t.text_bm25_search("s", &q)?.items[0].id, 3);
    assert_eq!(t.text_bm25_verify("s")?.df["gf"], 2);
    t.text_bm25_insert("s", a.clone())?;
    assert_eq!(t.text_bm25_stats("s")?.revision, 1);
    t.text_bm25_remove("s", 3)?;
    t.text_bm25_insert("s", doc(7, "", [-1., 0.]))?;
    assert!(t.text_bm25_search("s", &q)?.items.is_empty());
    t.rollback();
    t.text_bm25_rebuild("s", Some("graph"))?;
    t.commit()?;
    q.hnsw = true;
    q.exact_fallback = false;
    assert_eq!(t.text_vector_search("s", &q)?.items[0].id, 7);
    t.text_bm25_insert("s", doc(7, "other", [-1., 0.]))?;
    t.commit()?;
    assert_eq!(t.text_vector_search("s", &q)?.items[0].id, 3);
    q.filter.ranges.insert(
        "age".into(),
        Range {
            min: Some(3),
            exclude_min: true,
            ..Default::default()
        },
    );
    assert_eq!(t.text_hybrid_rrf_search("s", &q)?.items[0].id, 7);
    t.text_bm25_compact("s")?;
    t.commit()?;
    t.text_bm25_verify("s")?;
    Ok(())
}
#[test]
fn unicode_profile_is_durable_and_create_does_not_reset_it() -> Result<()> {
    assert_eq!(Definition::default().analyzer, Analyzer::Unicode1);
    assert_eq!(
        tokenize("MÜNCHEN Straße STRASSE Café Cafe\u{301} Київ 東京 한 한 𝟡"),
        [
            "münchen", "strasse", "strasse", "café", "café", "київ", "東京", "한", "한", "𝟡"
        ]
    );
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_bm25_create("index", &schema())?;
        tx.commit()?;
    }
    {
        let mut tx = db.get_transaction()?;
        tx.text_bm25_insert("index", doc(1, "München Straße", [1., 0.]))?;
        tx.text_bm25_insert("index", doc(2, "M", [1., 0.]))?;
        tx.commit()?;
    }
    let mut tx = db.get_transaction()?;
    let revision = tx.text_bm25_verify_summary("index")?.revision;
    tx.text_bm25_create("index", &schema())?;
    tx.commit()?;
    assert_eq!(tx.text_bm25_verify_summary("index")?.revision, revision);
    for term in ["MU\u{308}NCHEN", "STRASSE"] {
        let q = Query {
            text: term.into(),
            ..Default::default()
        };
        let result = tx.text_bm25_search("index", &q)?;
        assert!(result.items.iter().map(|hit| hit.id).eq([1]));
    }
    let mut other = schema();
    other.analyzer = Analyzer::PretokenizedV1;
    assert_eq!(
        tx.text_bm25_create("index", &other)
            .unwrap_err()
            .to_string(),
        "SchemaMismatch"
    );
    Ok(())
}

#[test]
fn check_inputs_and_short_terms() -> Result<()> {
    assert_eq!(
        tokenize("C‑02 Е\u{308}лка 3D 58° ф A--3"),
        ["c-02", "ёлка", "3d", "58", "ф", "a", "3"]
    );
    let db = DBreezeEngine::memory()?;
    let mut t = db.get_transaction()?;
    t.text_bm25_create("t", &schema())?;
    assert!(
        t.text_bm25_insert_batch("t", [doc(0, "ok", [1., 0.]), doc(1, "bad", [0., 0.])])
            .is_err()
    );
    assert_eq!(t.text_bm25_verify("t")?.count, 0);
    t.text_bm25_insert_batch("t", [doc(0, "X", [1., 0.]), doc(i64::MAX, "X", [1., 0.])])?;
    let q = Query {
        text: "X X".into(),
        ..Default::default()
    };
    assert_eq!(
        t.text_bm25_search("t", &q)?
            .items
            .iter()
            .map(|h| h.id)
            .collect::<Vec<_>>(),
        [0, i64::MAX]
    );
    Ok(())
}

#[test]
fn rejects_foreign_tables_and_cancelled_queries() -> Result<()> {
    use std::sync::{Arc, atomic::AtomicBool};
    let db = DBreezeEngine::memory()?;
    {
        let mut t = db.get_transaction()?;
        t.insert("user", 1i64, "original")?;
        t.commit()?;
        assert!(t.text_bm25_create("user", &schema()).is_err());
        assert_eq!(
            t.select::<_, String>("user", 1i64)?.value()?.as_deref(),
            Some("original")
        );
    }
    let mut t = db.get_transaction()?;
    t.text_bm25_create("s", &schema())?;
    t.text_bm25_insert("s", doc(10, "GF", [1., 0.]))?;
    t.commit()?;
    let q = Query {
        text: "gf".into(),
        vector: vec![1., 0.],
        space: "test".into(),
        cancellation: Some(Arc::new(AtomicBool::new(true))),
        ..Default::default()
    };
    assert_eq!(
        t.text_hybrid_rrf_search("s", &q).unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    let next = Query {
        cancellation: None,
        ..q
    };
    assert_eq!(t.text_hybrid_rrf_search("s", &next)?.items[0].id, 10);
    Ok(())
}

#[test]
fn single_calls_are_one_change_and_draft_is_visible() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_bm25_create("s", &schema())?;
    let original = doc(1, "alpha", [1., 0.]);
    tx.text_bm25_insert("s", original.clone())?;
    assert_eq!(tx.text_bm25_verify("s")?.count, 1);
    tx.commit()?;
    let rev = tx.text_bm25_stats("s")?.revision;
    for _ in 0..50 {
        tx.text_bm25_insert("s", doc(1, "beta", [0., 1.]))?;
        assert_eq!(tx.text_bm25_stats("s")?.df["beta"], 1);
        tx.text_bm25_insert("s", original.clone())?;
    }
    tx.commit()?;
    assert_eq!(tx.text_bm25_verify("s")?.revision, rev);
    tx.text_bm25_remove("s", 1)?;
    assert_eq!(tx.text_bm25_stats("s")?.count, 0);
    assert!(tx.remove_all_keys("s").is_err());
    tx.rollback();
    assert_eq!(tx.text_bm25_stats("s")?.df["alpha"], 1);
    Ok(())
}

#[test]
fn variable_pages_and_term_ranges_survive_reuse() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.text_bm25_create("s", &schema())?;
    let large = "k".repeat(9000);
    let initial = tx.text_bm25_stats("s")?.revision;
    for pass in 0..5 {
        for offset in 0..4 {
            let ids = (0..180).map(|i| i * 4 + offset);
            let docs = ids.map(|i| {
                doc(
                    i,
                    &format!(
                        "common g{} {}",
                        i % 7,
                        if i == 400 { &large } else { "simple" }
                    ),
                    [1., 2.],
                )
            });
            tx.text_bm25_insert_batch("s", docs)?;
            tx.commit()?;
        }
        let query = Query {
            text: large.clone(),
            explain: true,
            ..Default::default()
        };
        let result = tx.text_bm25_search("s", &query)?;
        assert_eq!(result.items[0].id, 400);
        assert_eq!(result.items[0].explanation.len(), 1);
        assert_eq!(tx.text_bm25_verify("s")?.count, 720);
        tx.text_bm25_remove_batch("s", &(0..720).collect::<Vec<_>>())?;
        tx.commit()?;
        let stats = tx.text_bm25_verify("s")?;
        assert_eq!(stats.count, 0);
        assert!(stats.df.is_empty());
        assert_eq!(stats.revision, initial + 5 * (pass + 1));
    }
    Ok(())
}

#[test]
fn parallel_bm25_writers_reactivate_one_marker_without_losing_edits() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    {
        let mut tx = db.get_transaction()?;
        tx.text_bm25_create("shared", &schema())?;
        tx.commit()?;
    }
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for writer in 0..4 {
            let db = &db;
            workers.push(scope.spawn(move || -> Result<()> {
                for i in 0..32 {
                    let mut tx = db.get_transaction()?;
                    tx.synchronize_tables(&["shared"])?;
                    let id = writer * 32 + i;
                    tx.text_bm25_insert_deferred("shared", doc(id, "old", [1., 0.]))?;
                    tx.commit()?;
                    tx.text_bm25_insert_deferred("shared", doc(id, "final", [1., 0.]))?;
                    tx.commit()?;
                    assert_eq!(db.pending_index_tasks()?, 1);
                }
                Ok(())
            }));
        }
        for worker in workers {
            worker.join().unwrap()?;
        }
        Ok::<_, std::io::Error>(())
    })?;
    db.wait_for_text_indexing()?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.text_bm25_pending("shared")?, 0);
    let summary = tx.text_bm25_verify("shared")?;
    assert_eq!(summary.count, 128);
    assert_eq!(summary.df["final"], 128);
    assert!(!summary.df.contains_key("old"));
    Ok(())
}
