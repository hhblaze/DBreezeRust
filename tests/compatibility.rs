use dbreeze::{text_search::WabiStreamCrypto, *};
use std::sync::Arc;
#[test]
fn replacement_and_blocks() -> Result<()> {
    let path = std::path::PathBuf::from(".artifacts/test").join(format!(
        "replace-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let e = DBreezeEngine::open(&path)?;
    {
        let mut t = e.get_transaction()?;
        t.synchronize_tables(&["dest", "src"])?;
        t.insert("dest", 1, 10)?;
        t.insert("src", 1, 11)?;
        let a = t.insert_data_block("src", "long-value")?;
        let b = t.update_data_block("src", a, "test")?;
        assert_eq!(&a[..8], &b[..8]);
        t.insert("src", 2, b)?;
        t.commit()?;
    }
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["dest", "src"])?;
    t.restore_table_from_the_other_file("dest", TableSource::Table("src"))?;
    assert_eq!(t.select::<_, i32>("dest", 1)?.value()?, Some(11));
    let ptr = t.select::<_, BlockAddress>("dest", 2)?.value()?.unwrap();
    assert_eq!(t.select_data_block("dest", ptr)?, b"test");
    t.technical_set_table_overwrite_is_not_allowed("dest")?;
    assert_ne!(ptr, t.update_data_block("dest", ptr, "tiny")?);
    t.rollback();
    Ok(())
}
#[test]
fn reservations_live_until_dispose() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    {
        let mut t = e.get_transaction()?;
        t.insert("a", 1, 2)?;
        t.commit()?;
        t.insert("a", 1, 3)?;
        t.rollback();
        assert_eq!(t.select::<_, i32>("a", 1)?.value()?, Some(2));
        t.insert("a", 2, 3)?;
        t.commit()?;
        assert!(t.insert("b", 1, 4).is_err());
        assert!(t.is_terminated());
        assert!(t.insert("a", 2, 4).is_err());
        assert!(t.commit().is_err());
    }
    let mut t = e.get_transaction()?;
    assert_eq!(t.select::<_, i32>("a", 2)?.value()?, Some(3));
    t.insert("b", 1, 3)?;
    t.commit()?;
    Ok(())
}
#[test]
fn migration_and_invalidation() -> Result<()> {
    let e = DBreezeEngine::with_config(Configuration {
        text_encryptor: Some(Arc::new(WabiStreamCrypto::new(&[5; 24], [1; 16])?)),
        ..Default::default()
    })?;
    let mut t = e.get_transaction()?;
    t.synchronize_tables(&["old", "new"])?;
    t.text_insert("old", b"id", "brown fox", "alphabet")?;
    t.commit()?;
    t.migrate_encrypted_text("old", "new")?;
    t.commit()?;
    for n in ["old", "new"] {
        assert_eq!(
            t.text_search(n, "row", "alphabet", false)?
                .document_ids()
                .count(),
            1
        );
    }
    t.text_insert("new", b"id", "yellow dog", "other")?;
    t.commit()?;
    assert_eq!(
        t.text_search("new", "row", "", false)?
            .document_ids()
            .count(),
        0
    );
    assert_eq!(
        t.text_search("old", "row", "", false)?
            .document_ids()
            .count(),
        1
    );
    assert!(t.text_get_searchables("new", b"id")?.contains("other"));
    Ok(())
}
#[test]
fn vector_cache_replacement() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut t = e.get_transaction()?;
    t.vectors_insert("v", &[(1, vec![1f32, 0.]), (2, vec![0., 1.])])?;
    t.commit()?;
    assert_eq!(t.vectors_search_similar("v", &[1f32, 0.], 1, true)?[0].0, 1);
    t.vectors_remove("v", &[1])?;
    t.commit()?;
    assert_eq!(t.vectors_search_similar("v", &[1f32, 0.], 2, true)?[0].0, 2);
    Ok(())
}
