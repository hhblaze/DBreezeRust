use dbreeze::{
    Configuration, DBreezeEngine, Result, Scan, Transaction,
    text_search::{Document, TextBlock, TextSearchConfiguration, WabiStreamCrypto},
    utils::BytesProcessing,
};
use std::sync::Arc;
const T: &str = "words";

fn dump(tx: &Transaction<'_>, tag: &str) -> Result<()> {
    dump_table(tx, tag, T)
}

// Inspect the stored bytes after all writers and query readers have closed
// the same database. Skip only the clock and the physical trie addresses.
fn dump_layout(tx: &Transaction<'_>, name: &str) -> Result<()> {
    let counter = |key: i32| -> Result<u32> {
        Ok(tx
            .select::<_, u32>(name, key)?
            .value()?
            .expect("WABI counter"))
    };
    println!("counters {} {}", counter(11)?, counter(12)?);
    for key in [1u8, 2, 3, 10, 20] {
        let nested = tx.select_table(name, key, 0)?;
        let mut count = 0;
        for item in nested.scan::<Vec<u8>, Vec<u8>>(Scan::default()) {
            let row = item?;
            let value = row
                .value()?
                .map_or_else(|| "null".into(), |v| BytesProcessing::to_hex(&v));
            println!("{key} {} {value}", BytesProcessing::to_hex(&row.key));
            count += 1;
        }
        assert!(count > 0);
        assert_eq!(count, nested.count());
    }
    Ok(())
}

fn dump_table(tx: &Transaction<'_>, tag: &str, name: &str) -> Result<()> {
    let q = |label: &str,
             block: TextBlock,
             desc: bool,
             first: Option<u8>,
             last: Option<u8>,
             limit: i32|
     -> Result<()> {
        let mut table = if label == "and-list" {
            dbreeze::text_search::TextSearchTable::new(tx, name)?
        } else {
            tx.text_search_table(name)?
        };
        table.descending = desc;
        table.noisy_quantity = limit;
        table.external_document_id_start = first.map(|id| vec![id]);
        table.external_document_id_stop = last.map(|id| vec![id]);
        let ids = table
            .search(&block)?
            .document_ids()
            .map(|id| BytesProcessing::to_hex(&id))
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "{tag} {label} {ids} {}",
            u8::from(table.search_criteria_is_noisy)
        );
        Ok(())
    };
    let a = TextBlock::block_and;
    let o = TextBlock::block_or;
    q("all", a("", "all"), true, None, None, 1000)?;
    q("ascending", a("", "all"), false, None, None, 1000)?;
    for (name, expr) in [
        ("contains", a("pha", "")),
        ("substring", a("pha", "red")),
        ("partial", o("pha", "red")),
        ("long", o("abc cde fgh", "")),
        ("unicode", a("оро", "")),
        ("missing", a("missing", "red")),
        ("short", a("pa", "red")),
        ("same", a("alp", "alp")),
        (
            "list",
            TextBlock::from_words(["alp", "A", "two words"], ["RED"], false),
        ),
        ("and", a("pha", "").and(a("", "red"))),
        ("or", a("pha", "").or(o("", "red"))),
        ("xor", a("pha", "").xor(a("", "red"))),
        ("exclude", a("pha", "").exclude(a("", "red"))),
        (
            "chain",
            a("pha", "")
                .or(a("", "red"))
                .and(a("", "blue").or(a("", "red")))
                .exclude(a("", "green")),
        ),
        ("empty", a("x", "").and(a("", "red"))),
        ("ignore", a("x", "").ignore_if_empty().and(a("", "red"))),
        ("rhs", a("", "red").and(a("x", "").ignore_if_empty())),
    ] {
        q(name, expr, true, None, None, 1000)?;
    }
    for n in [-1, 0, 1, 2, 3, 100] {
        q(&format!("limit{n}"), a("alp", ""), true, None, None, n)?;
    }
    for (name, expr) in [
        (
            "and-list",
            TextBlock::from_words(["alp", "A", "two words"], ["RED"], true),
        ),
        ("xor-string", a("pha", "").xor(a("", "red"))),
        ("xor-mixed", a("", "blue").xor(o("pha", "red"))),
        (
            "xor-ignore",
            a("", "blue").xor(a("x", "").ignore_if_empty()),
        ),
    ] {
        q(name, expr, true, None, None, 1000)?;
    }
    for f in [
        None,
        Some(0),
        Some(11),
        Some(20),
        Some(50),
        Some(90),
        Some(120),
    ] {
        for l in [None, Some(1), Some(20), Some(45), Some(95), Some(120)] {
            for d in [true, false] {
                let b = |v: Option<u8>| v.map(|n| n.to_string()).unwrap_or_default();
                q(
                    &format!("range{}-{}-{}", b(f), b(l), u8::from(d)),
                    a("", "all"),
                    d,
                    f,
                    l,
                    1000,
                )?;
            }
        }
    }
    for row in tx
        .select_table(name, 2u8, 0)?
        .scan::<i32, Vec<u8>>(Scan::default())
    {
        let row = row?;
        println!(
            "{tag} id {} {}",
            row.key,
            BytesProcessing::to_hex(&row.value()?.unwrap())
        );
    }
    let ids = [[10u8], [20], [30], [40], [50], [90]];
    for (key, words) in tx.text_get_documents_searchables(name, ids.iter().map(|n| n.as_slice()))? {
        println!(
            "{tag} words {} {}",
            key[0],
            words.into_iter().collect::<Vec<_>>().join(",")
        );
    }
    Ok(())
}

fn check_casing(engine: &DBreezeEngine, action: &str) -> Result<()> {
    use dbreeze::data_structures::{DataAsTree, TreeNode};
    let mut tx = engine.get_transaction()?;
    if matches!(action, "rename" | "check") {
        if action == "rename" {
            DataAsTree::new("names", &mut tx, false)
                .add_node(0, TreeNode::new("Istanbul", None)?)?;
            tx.commit()?;
            let mut tree = DataAsTree::new("names", &mut tx, false);
            let mut node = tree.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
            node.node_name = "istanbul".into();
            tree.add_node(0, node)?;
            tx.commit()?;
        }
        let tree = DataAsTree::new("names", &mut tx, false);
        let stored = tree.get_node_by_parent_id_and_node_id(0, 1)?.unwrap();
        println!(
            "stored={} old={} new={}",
            stored.node_name,
            tree.get_nodes_by_name("ıstanbul")?.len(),
            tree.get_nodes_by_name("istanbul")?.len()
        );
        return Ok(());
    }
    match action {
        "create" => {
            tx.synchronize_tables(&["names", T])?;
            tx.text_insert(T, &[1], "İZMİR IĞDIR 𐐀BC", "ΟΣΟΣ ИЗБА ẞTRAẞE")?;
            tx.text_insert(T, &[2], "🐝ABC ABCD🐝TXYZ", "IZMIR \u{1C89}AB")?;
            let mut names = DataAsTree::new("names", &mut tx, false);
            for name in ["İZMİR", "IĞDIR", "𐐀BC", "ΟΣΟΣ"] {
                names.add_node(0, TreeNode::new(name, None)?)?;
            }
            tx.commit()?;
        }
        "extend" => {
            tx.synchronize_tables(&["names", T])?;
            tx.text_remove(T, &[1], "İZMİR")?;
            tx.text_append(T, &[2], "", "ISTANBUL İZMİR")?;
            let mut names = DataAsTree::new("names", &mut tx, false);
            assert!(names.remove_node(0, 1)?);
            names.add_node(0, TreeNode::new("ИЗБА", None)?)?;
            tx.commit()?;
        }
        "read" => (),
        _ => panic!("invalid casing test"),
    }
    let ids = [[1u8], [2]];
    for (key, words) in tx.text_get_documents_searchables(T, ids.iter().map(|id| id.as_slice()))? {
        let terms = words
            .iter()
            .map(|s| BytesProcessing::to_hex(s.as_bytes()))
            .collect::<Vec<_>>();
        println!("words {} {}", key[0], terms.join(","));
    }
    for q in [
        "İZMİR",
        "IZMIR",
        "izmir",
        "ızmır",
        "İzmİr",
        "ΟΣΟΣ",
        "οσοσ",
        "οσος",
        "IĞDIR",
        "ığdır",
        "iğdir",
        "ẞTRAẞE",
        "ßtraße",
        "ИЗБА",
        "🐝ABC",
        "�abc",
        "𐐀BC",
        "𐐨bc",
        "abc",
        "abcd�",
        "�txyz",
        "\u{1C89}ab",
        "\u{1C8A}ab",
    ] {
        for prefix in [false, true] {
            let block = if prefix {
                TextBlock::block_and(q, "")
            } else {
                TextBlock::block_and("", q)
            };
            let hits = tx
                .text_search_table(T)?
                .search(&block)?
                .document_ids()
                .map(|id| id[0].to_string())
                .collect::<Vec<_>>();
            println!(
                "hits {} {} {}",
                BytesProcessing::to_hex(q.as_bytes()),
                u8::from(prefix),
                hits.join(",")
            );
        }
    }
    let tree = DataAsTree::new("names", &mut tx, false);
    for s in ["i", "ı", "İ", "οσοσ", "ος", "𐐨", "из", "𐐀"] {
        let names = tree
            .get_nodes_by_name(s)?
            .iter()
            .map(|n| n.node_id.to_string())
            .collect::<Vec<_>>();
        println!(
            "tree {} {}",
            BytesProcessing::to_hex(s.as_bytes()),
            names.join(",")
        );
    }
    Ok(())
}

#[derive(Debug)]
struct PauseWorker {
    cipher: WabiStreamCrypto,
    state: std::sync::Mutex<(bool, bool)>,
    changed: std::sync::Condvar,
}
impl PauseWorker {
    fn wait(&self, ready: impl Fn((bool, bool)) -> bool) -> Result<()> {
        let (state, _) = self
            .changed
            .wait_timeout_while(
                self.state.lock().unwrap(),
                std::time::Duration::from_secs(45),
                |v| !ready(*v),
            )
            .unwrap();
        if !ready(*state) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}
impl dbreeze::text_search::TextStreamCrypto for PauseWorker {
    fn text_encrypt(&self, word: &str) -> Result<Vec<u8>> {
        self.cipher.text_encrypt(word)
    }
    fn text_decrypt(&self, data: &[u8]) -> Result<String> {
        let value = self.cipher.text_decrypt(data)?;
        if value.trim() == "sentinel" {
            self.state.lock().unwrap().0 = true;
            self.changed.notify_all();
            self.wait(|v| v.1)?;
        }
        Ok(value)
    }
}
fn check_writers(engine: &DBreezeEngine, mode: &str, pause: &PauseWorker) -> Result<()> {
    fn show(engine: &DBreezeEngine, phase: &str) -> Result<()> {
        let tx = engine.get_transaction()?;
        for id in 1..=10 {
            let words = tx
                .text_get_searchables(T, &[id])?
                .into_iter()
                .collect::<Vec<_>>();
            println!("{phase} {id} {}", words.join(","));
        }
        for word in ["fresh", "keep", "old", "rollback"] {
            let ids = tx
                .text_search(T, "", word, false)?
                .document_ids()
                .map(|k| k[0].to_string())
                .collect::<Vec<_>>();
            println!("{phase} {word} {}", ids.join(","));
        }
        Ok(())
    }
    fn edit(tx: &mut Transaction<'_>, first: bool) -> Result<()> {
        for id in 1..=if first { 10 } else { 8 } {
            let deferred = if first {
                id <= 4 || id >= 9
            } else {
                (id - 1) % 4 < 2
            };
            match ((id % 2 == 1) == first, deferred) {
                (true, true) => tx.text_append_deferred(T, &[id], "", "fresh")?,
                (true, false) => tx.text_append(T, &[id], "", "fresh")?,
                (false, true) => tx.text_remove_deferred(T, &[id], "old")?,
                (false, false) => tx.text_remove(T, &[id], "old")?,
            }
        }
        tx.commit()
    }
    match mode {
        "writers-create" => {
            let mut tx = engine.get_transaction()?;
            for id in 1..=10 {
                tx.text_insert(T, &[id], "", "old keep")?;
            }
            tx.commit()?;
            drop(tx);
            return show(engine, "base");
        }
        "writers-base" => return show(engine, "base"),
        "writers-read" | "writers-replay" => {
            pause.state.lock().unwrap().1 = true;
            pause.changed.notify_all();
            engine.wait_for_text_indexing()?;
            return show(engine, "done");
        }
        "writers-queue" => {
            // Reserve the entire first batch for another table. When
            // either engine reopens, the worker can reach the barrier
            // without taking a write lock on the documents under test.
            for id in 1..=10 {
                let mut tx = engine.get_transaction()?;
                let table = if id == 1 { "other" } else { "filler" };
                tx.text_insert_deferred(table, &[id], "", "sentinel")?;
                tx.commit()?;
                drop(tx);
                if id == 1 {
                    pause.wait(|v| v.0)?;
                }
            }
            let mut first = engine.get_transaction()?;
            edit(&mut first, true)?;
            assert_eq!(engine.pending_index_tasks()?, 11);
            std::process::exit(86);
        }
        "writers-resume" | "writers-interrupt" => {
            pause.wait(|v| v.0)?;
            assert_eq!(engine.pending_index_tasks()?, 11);
            {
                let mut tx = engine.get_transaction()?;
                edit(&mut tx, false)?;
                tx.text_insert(T, &[9], "", "rollback")?;
                tx.text_insert_deferred(T, &[10], "", "rollback")?;
                tx.rollback();
            }
            show(engine, "pending")?;
            if mode == "writers-interrupt" {
                use std::io::Write;
                std::io::stdout().flush()?;
                std::process::exit(86);
            }
            pause.state.lock().unwrap().1 = true;
            pause.changed.notify_all();
            engine.wait_for_text_indexing()?;
            assert_eq!(engine.pending_index_tasks()?, 0);
            return show(engine, "done");
        }
        "writers-edit" => {}
        _ => panic!("invalid writers action"),
    }
    {
        struct Release<'a>(&'a PauseWorker);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.state.lock().unwrap().1 = true;
                self.0.changed.notify_all();
            }
        }
        let _release = Release(pause);
        {
            let mut tx = engine.get_transaction()?;
            tx.text_insert_deferred("other", &[1], "", "sentinel")?;
            tx.commit()?;
        }
        pause.wait(|v| v.0)?;
        std::thread::scope(|scope| -> Result<()> {
            let mut first = engine.get_transaction()?;
            first.synchronize_tables(&[T])?;
            let (start, wait) = std::sync::mpsc::sync_channel(0);
            let second = scope.spawn(move || -> Result<()> {
                let mut tx = engine.get_transaction()?;
                start.send(()).unwrap();
                tx.synchronize_tables(&[T])?;
                edit(&mut tx, false)?;
                tx.text_insert(T, &[9], "", "rollback")?;
                tx.text_insert_deferred(T, &[10], "", "rollback")?;
                tx.rollback();
                Ok(())
            });
            wait.recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            edit(&mut first, true)?;
            drop(first);
            second.join().unwrap()
        })?;
        show(engine, "pending")?;
    }
    engine.wait_for_text_indexing()?;
    assert_eq!(engine.pending_index_tasks()?, 0);
    show(engine, "done")
}
fn check_units(engine: &DBreezeEngine, mode: &str) -> Result<()> {
    use dbreeze::text_search::{TextOperation, Utf16Document};
    // Private-use characters occur only as markers in the test fixture.
    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16()
            .map(|u| match u {
                0xe000 => 0xd800,
                0xe001 => 0xdc00,
                0xe002 => 0xdbff,
                0xe003 => 0xdfff,
                _ => u,
            })
            .collect()
    }
    let input = [
        "\u{e000}ABC",
        "\u{e001}ABC",
        "�ABC",
        "A\u{e000}BC",
        "AA\u{e001}BC",
        "\u{e000}ABC",
        "\u{e001}ABC",
        "�ABC",
        "\u{e000}ABC",
        "�ABC",
        "x\u{e000}yz",
        "x�yz",
        "x\u{e001}yz x�yz",
        "x\u{e001}yz",
        "x\u{e001}yz",
        "aaaa🐞bb",
        "aaa\u{e000}\u{e000}bbb",
        "\u{e001}\u{e000}\u{e000}\u{e003}Z",
        "𐐀XY",
        "aaaa𐐀ABC",
        "\u{e000}",
        "a\u{e001}",
        "ab\u{e001}",
        "ab�",
        "only",
        "x\u{e001}yz",
        "\u{e002}abc \u{e003}ABC �ABC",
        "\u{e000}a😀\u{e001}B",
        "𐐀\u{e000}abc",
        "\u{e001}ABC",
        "�abcEXT",
        "\u{e000}abcTWO",
    ]
    .map(units);
    let later = mode.ends_with("-later");
    if mode != "units-read" {
        {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&[T])?;
            for (i, word) in input.iter().enumerate() {
                let id = (i + 1) as u8;
                let key = [id];
                let exact = matches!(id,1..=5|9|10|14|15|26|30..=32);
                let mut doc = if exact {
                    Utf16Document::new(&key, &[], word)
                } else {
                    Utf16Document::new(&key, word, &[])
                };
                if mode.starts_with("units-edit") {
                    if id >= 31 {
                        continue;
                    }
                    let remove = matches!(id, 1..=3 | 9 | 10 | 14 | 15 | 26 | 30);
                    if !remove || matches!(id, 9 | 10) {
                        if later {
                            tx.text_insert_deferred(T, &key, "", "marker")?
                        } else {
                            tx.text_insert(T, &key, "", "marker")?
                        }
                    }
                    if remove {
                        let query = units(match id {
                            1 | 3 | 9 => "\u{e000}ABC",
                            2 | 10 => "�ABC",
                            14 => "x\u{e001}yz",
                            15 => "x�yz",
                            26 => "x\u{e001}yz x�yz",
                            _ => "\u{e000}ABC �ABC",
                        });
                        let edit = Utf16Document {
                            op: TextOperation::Remove,
                            ..Utf16Document::new(&key, &[], &query)
                        };
                        if later {
                            tx.text_stage_utf16_deferred(T, edit)?
                        } else {
                            tx.text_stage_utf16(T, edit)?
                        }
                        continue;
                    }
                    if id % 2 == 0 {
                        doc.op = TextOperation::Append;
                    }
                } else {
                    assert!(mode.starts_with("units-create"));
                }
                if later {
                    tx.text_stage_utf16_deferred(T, doc)?
                } else {
                    tx.text_stage_utf16(T, doc)?
                }
            }
            tx.commit()?;
        }
        if later {
            engine.wait_for_text_indexing()?;
        }
    }
    let reader = engine.get_transaction()?;
    for id in 1..=input.len() as u8 {
        let words = reader.text_get_searchables(T, &[id])?;
        let terms = words
            .iter()
            .map(|s| BytesProcessing::to_hex(s.as_bytes()))
            .collect::<Vec<_>>();
        println!("units {id} {}", terms.join(","));
    }
    let extra = [
        "marker",
        "abc",
        "�ABC",
        "x�yz",
        "𐐨xy",
        "x\u{e000}yz",
        "�bb",
        "aaaa�",
        "��bbb",
        "A\u{e000}B",
    ]
    .map(units);
    let mut index = 0;
    for q in input.iter().take(30).chain(&extra) {
        for prefix in [false, true] {
            let block = if prefix {
                TextBlock::block_utf16(q, &[], true)
            } else {
                TextBlock::block_utf16(&[], q, true)
            };
            let hits = reader
                .text_search_table(T)?
                .search(&block)?
                .document_ids()
                .map(|id| id[0].to_string())
                .collect::<Vec<_>>();
            println!("match {index} {}", hits.join(","));
            index += 1;
        }
    }
    let variants = ["\u{e000}abc", "\u{e001}abc", "�ABC"].map(units);
    for prefix in &variants {
        for exact in &variants {
            for all in [true, false] {
                for block in [
                    TextBlock::block_utf16(prefix, exact, all),
                    TextBlock::from_words_utf16([prefix], [exact], all),
                ] {
                    let hits = reader
                        .text_search_table(T)?
                        .search(&block)?
                        .document_ids()
                        .map(|id| id[0].to_string())
                        .collect::<Vec<_>>();
                    println!("match {index} {}", hits.join(","));
                    index += 1;
                }
            }
        }
    }
    Ok(())
}

fn check_suffixes(engine: &DBreezeEngine, mode: &str) -> Result<()> {
    use dbreeze::text_search::TextOperation;
    let input = [
        "🐝ABC",
        "🐞ABC",
        "aaaa🐝bb",
        "🐝ABC 🐞ABC �ABC",
        "plain",
        "�ABC",
        "ABC🐝",
        "aaaa�bb",
        "aaaa🐝bb",
        "🐝ABC 🐞ABC",
        "🐝AB",
        "🐞AB",
    ];
    let later = mode.ends_with("-later");
    if mode != "suffix-read" {
        {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&[T])?;
            let mut stage = |doc: Document<'_>| {
                if later {
                    tx.text_stage_deferred(T, doc)
                } else {
                    tx.text_stage(T, doc)
                }
            };
            for (i, &word) in input.iter().enumerate() {
                let id = [(i + 1) as u8];
                if mode.starts_with("suffix-create") {
                    stage(Document::new(&id, word, ""))?;
                } else if mode.starts_with("suffix-edit") {
                    if id[0] == 9 {
                        stage(Document {
                            op: TextOperation::Remove,
                            ..Document::new(&id, "", "�bb")
                        })?;
                        continue;
                    }
                    if id[0] == 10 {
                        stage(Document {
                            op: TextOperation::RemoveAll,
                            ..Document::new(&id, "", "")
                        })?;
                        continue;
                    }
                    stage(Document::new(&id, "", "marker"))?;
                    let word = if id[0] == 3 { "aaaa🐞bb" } else { word };
                    let mut doc = Document::new(&id, word, "");
                    if id[0] % 2 == 0 {
                        doc.op = TextOperation::Append
                    }
                    stage(doc)?;
                } else {
                    panic!("invalid suffix action")
                }
            }
            tx.commit()?;
        }
        if later {
            engine.wait_for_text_indexing()?;
        }
    }
    let reader = engine.get_transaction()?;
    for id in 1..=input.len() as u8 {
        let words = reader.text_get_searchables(T, &[id])?;
        let terms = words
            .iter()
            .map(|s| BytesProcessing::to_hex(s.as_bytes()))
            .collect::<Vec<_>>();
        println!("suffix {id} {}", terms.join(","));
    }
    for q in [
        "marker", "🐝abc", "🐞abc", "�abc", "abc", "aaaa�", "aaaa", "�bb", "�ab", "plain", "abc🐝",
        "🐝ab",
    ] {
        for prefix in [false, true] {
            let block = if prefix {
                TextBlock::block_and(q, "")
            } else {
                TextBlock::block_and("", q)
            };
            let hits = reader
                .text_search_table(T)?
                .search(&block)?
                .document_ids()
                .map(|id| id[0].to_string())
                .collect::<Vec<_>>();
            println!(
                "hits {} {} {}",
                BytesProcessing::to_hex(q.as_bytes()),
                u8::from(prefix),
                hits.join(",")
            );
        }
    }
    Ok(())
}
// The separate .NET fixture intentionally reproduces a race. Check its
// committed bytes after reopen, then exercise the same edits on Rust files.
fn disk_handoff(directory: &str, historical: bool) -> Result<()> {
    use std::{path::Path, sync::mpsc, thread};
    let root = Path::new(".artifacts").join("handoff").join(directory);
    assert!(
        directory.len() == 32 && directory.bytes().all(|b| b.is_ascii_hexdigit()) && root.is_dir()
    );
    const TABLE: &str = "handoff";
    for mode in ["main", "nested", "remove"] {
        for overlap in [false, true] {
            let path = |source: &str| root.join(format!("{source}-{mode}-{}", u8::from(overlap)));
            let check = |source: &str| -> Result<()> {
                let folder = path(source);
                assert!(folder.is_dir());
                let db = DBreezeEngine::open(folder)?;
                let tx = db.get_transaction()?;
                let get = |key: i32| -> Result<Option<i32>> {
                    if mode == "main" {
                        tx.select::<_, i32>(TABLE, key)?.value()
                    } else {
                        tx.select_table(TABLE, 3u8, 0)?.select::<i32>(key)
                    }
                };
                let lost = historical && source == "net" && overlap;
                assert_eq!(get(1)?, (mode != "remove" || lost).then_some(11));
                assert_eq!(get(2)?, (!lost).then_some(22));
                Ok(())
            };
            check("net")?;
            {
                let folder = path("rust");
                std::fs::create_dir(&folder)?;
                let db = DBreezeEngine::open(folder)?;
                let mut first = db.get_transaction()?;
                if mode == "main" {
                    first.insert(TABLE, 1i32, 11i32)?;
                } else {
                    first.insert_table(TABLE, 3u8, 0)?.insert(1i32, 11i32)?;
                }
                first.commit()?;
                let mut first = Some(first);
                if !overlap {
                    drop(first.take());
                }
                thread::scope(|s| -> Result<()> {
                    let (ready, start) = mpsc::sync_channel(0);
                    let engine = &db;
                    let writer = s.spawn(move || -> Result<()> {
                        let mut tx = engine.get_transaction()?;
                        ready.send(()).unwrap();
                        tx.synchronize_tables(&[TABLE])?;
                        if mode == "main" {
                            tx.insert(TABLE, 2i32, 22i32)?;
                        } else {
                            let mut child = tx.insert_table(TABLE, 3u8, 0)?;
                            child.insert(2i32, 22i32)?;
                            if mode == "remove" {
                                assert!(child.remove_key(1i32)?);
                            }
                        }
                        tx.commit()
                    });
                    start.recv().unwrap();
                    drop(first);
                    writer.join().unwrap()
                })?;
            }
            check("rust")?;
        }
    }
    Ok(())
}

fn check_utf8(db: &DBreezeEngine, mode: &str) -> Result<()> {
    let damaged = "a\u{fffd}b";
    let (mode, table) = match mode.strip_suffix("-encrypted") {
        Some(action) => (action, "encrypted_words"),
        None => (mode, T),
    };
    match mode {
        "utf8-key" => {
            let mut raw = db.get_transaction()?;
            {
                let mut words = raw.insert_table(T, 20u8, 0)?;
                let link = words.select::<Vec<u8>>(damaged)?.unwrap();
                assert!(words.remove_key(damaged)?);
                words.insert(b"a\xffb".to_vec(), link)?;
            }
            return raw.commit();
        }
        "utf8-migrate" => {
            let mut tx = db.get_transaction()?;
            tx.support_migration_encrypt_text_search_table(Some(T), Some(table))?;
            tx.commit()?;
        }
        "utf8-create" => {
            {
                let mut tx = db.get_transaction()?;
                for id in 1..=3 {
                    tx.text_insert_net8(
                        Some(T),
                        Some(&[id]),
                        None,
                        Some("red a\u{fffd}b"),
                        false,
                        3,
                    )?;
                }
                tx.commit()?;
            }
            let mut raw = db.get_transaction()?;
            for id in 1..=3 {
                raw.insert_table(T, 3u8, 0)?.insert(
                    vec![128u8, 0, 0, id, 0],
                    dbreeze::utils::gzip(b"a\xffb red")?,
                )?;
            }
            raw.commit()?;
        }
        "utf8-edit" => {
            let mut tx = db.get_transaction()?;
            tx.text_append_net8(Some(table), Some(&[1]), None, Some("blue"), false, 3, false)?;
            tx.text_remove_net8(Some(table), Some(&[2]), Some(damaged), false, 3)?;
            tx.text_insert_net8(Some(table), Some(&[3]), None, Some("green"), false, 3)?;
            tx.commit()?;
        }
        "utf8-read" => (),
        _ => panic!("unexpected mode {mode}"),
    }
    let r = db.get_transaction()?;
    if table != T {
        assert_eq!(r.select::<_, i32>(table, 14u8)?.value()?, Some(1));
        assert_eq!(r.select::<_, i32>(T, 14u8)?.value()?.unwrap_or_default(), 0);
    }
    for id in 1..=3 {
        let key = [id];
        let words = r.text_get_documents_searchables_net8(Some(table), Some(&[Some(&key)]))?;
        println!(
            "{id} {}",
            words[0].1.iter().cloned().collect::<Vec<_>>().join(",")
        );
    }
    for term in [damaged, "red", "blue", "green"] {
        let mut hits = r
            .text_search(table, "", term, false)?
            .document_ids()
            .map(|k| {
                assert_eq!(k.len(), 1);
                k[0].to_string()
            })
            .collect::<Vec<_>>();
        hits.sort();
        println!("{term} {}", hits.join(","));
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if matches!(args[1].as_str(), "disk-handoff" | "disk-handoff-history") {
        return disk_handoff(&args[2], args[1] == "disk-handoff-history");
    }
    let clr = args[1].starts_with("clr-");
    let mode = args[1].strip_prefix("clr-").unwrap_or(&args[1]);
    if mode == "crypto" {
        let generated = WabiStreamCrypto::generate_key()?;
        assert_eq!((generated.key.len(), generated.iv.len()), (64, 32));
        let cipher = WabiStreamCrypto::from_hex(&generated.key, &generated.iv)?;
        let service: &dyn dbreeze::text_search::TextStreamCrypto = &cipher;
        let sample = "🐝 Москва";
        assert_eq!(
            service.text_decrypt(&service.text_encrypt(sample)?)?,
            sample
        );
        for n in [16u8, 24, 32] {
            let key = BytesProcessing::to_hex(&(0..n).collect::<Vec<_>>());
            let cipher = WabiStreamCrypto::from_hex(&key, &BytesProcessing::to_hex(&[255; 16]))?;
            for value in [
                "",
                " ",
                "hello",
                "1234567890123456",
                "12345678901234567",
                "Текст 😀 München 東京 abcdefghijklmnopqrstuvwxyz",
            ] {
                use dbreeze::text_search::TextStreamCrypto;
                let data = cipher.text_encrypt(value)?;
                let hex = cipher.helper_text_encryptor_hex(value, true)?;
                assert_eq!(cipher.text_decrypt(&data)?, value);
                assert_eq!(cipher.helper_text_encryptor_hex(&hex, false)?, value);
                println!("{n} {} {hex}", BytesProcessing::to_hex(&data));
            }
        }
        return Ok(());
    }
    let encrypted = args[3].parse::<bool>().unwrap();
    use dbreeze::TextCasing;
    if mode == "cultures" {
        let text = std::fs::read_to_string(std::path::Path::new(&args[2]).join("cultures.txt"))?;
        for line in text.lines() {
            let (_, name) = line.split_once(' ').unwrap();
            let casing = TextCasing::from_culture_name(name)
                .unwrap_or_else(|| panic!("unrecognized culture {name}"));
            println!("{casing:?} {name}");
        }
        return Ok(());
    }
    let case = mode
        .strip_prefix("case-")
        .map(|s| s.split_once('-').unwrap());
    let text_casing = match case.map(|(_, name)| name) {
        None | Some("inv") => TextCasing::Invariant,
        Some(name) => TextCasing::from_culture_name(name).expect("unknown test culture"),
    };
    if let Some(("map", _)) = case {
        for c in char::MIN..=char::MAX {
            let lower = text_casing.lowercase_char(c);
            if lower != c {
                println!("{:X} {:X}", c as u32, lower as u32);
            }
        }
        return Ok(());
    }
    let cipher = WabiStreamCrypto::new(&(0..32).collect::<Vec<_>>(), [255; 16])?;
    let pause = if mode.starts_with("writers-") {
        Some(Arc::new(PauseWorker {
            cipher: WabiStreamCrypto::new(&(0..32).collect::<Vec<_>>(), [255; 16])?,
            state: std::sync::Mutex::new((false, false)),
            changed: std::sync::Condvar::new(),
        }))
    } else {
        None
    };
    let config = Configuration {
        text_casing,
        folder: Some(args[2].clone().into()),
        text_search_config: TextSearchConfiguration {
            maximal_word_size: 5,
            quantity_of_words_in_block: 4,
            minimal_block_reserve_in_bytes: 192,
            use_text_encryptor: encrypted,
            text_encryptor: Some(match &pause {
                Some(p) => p.clone(),
                None => Arc::new(cipher),
            }),
        },
        ..Default::default()
    };
    let engine = if mode == "writers-replay" {
        DBreezeEngine::with_text_queue_replay_net8(config, &[T])?
    } else {
        DBreezeEngine::with_config(config)?
    };
    if mode.starts_with("utf8-") {
        return check_utf8(&engine, mode);
    }
    if let Some(pause) = pause {
        return check_writers(&engine, mode, &pause);
    }
    if mode.starts_with("units-") {
        return check_units(&engine, mode);
    }
    if mode.starts_with("suffix-") {
        return check_suffixes(&engine, mode);
    }
    if mode == "read-admission" {
        engine.wait_for_text_indexing()?;
        let reader = engine.get_transaction()?;
        assert_eq!(
            reader.select::<_, i32>("DBreeze.TextIndexer", 1)?.value()?,
            Some(3)
        );
        for (term, expected) in [("red", 0), ("blue", 0), ("green", 1)] {
            assert_eq!(
                reader
                    .text_search(T, "", term, false)?
                    .document_ids()
                    .count(),
                expected
            );
        }
        return Ok(());
    }
    if mode.starts_with("queue-overlap-") || mode == "crash-backlog" {
        let mut writer = engine.get_transaction()?;
        writer.synchronize_tables(&[T])?;
        writer.text_insert_deferred(T, &[1], "", "older")?;
        writer.commit()?;
        for id in 2u8..=10 {
            writer.text_insert_deferred(T, &[id], "", "other")?;
            writer.commit()?;
        }
        if mode == "crash-backlog" {
            assert_eq!(engine.pending_index_tasks()?, 10);
            writer.text_insert_deferred(T, &[11], "", "latest")?;
            writer.commit()?;
            panic!("Missed WABI backlog checkpoint");
        }
        if mode == "queue-overlap-later" {
            writer.text_insert_deferred(T, &[1], "", "latest")?;
        } else {
            writer.text_insert(T, &[1], "", "latest")?;
        }
        writer.commit()?;
        assert_eq!(
            engine.pending_index_tasks()?,
            if mode == "queue-overlap-later" {
                11
            } else {
                10
            }
        );
        std::process::exit(86);
    }
    if mode == "overlap-read" {
        engine.wait_for_text_indexing()?;
        let reader = engine.get_transaction()?;
        for term in ["older", "latest", "other"] {
            println!(
                "{term}={}",
                reader
                    .text_search(T, "", term, false)?
                    .document_ids()
                    .count()
            );
        }
        return Ok(());
    }
    if let Some((action, _)) = case {
        return check_casing(&engine, action);
    }
    if matches!(
        mode,
        "notify" | "notify-rollback" | "notify-sync-rollback" | "read-notify"
    ) {
        if mode == "notify" {
            let mut tx = engine.get_transaction()?;
            tx.text_insert(T, &[3], "", "blue")?;
            tx.commit()?;
        }
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let target = Arc::clone(&events);
        engine.set_background_tasks_external_notifier(Some(Arc::new(move |name, error| {
            target
                .lock()
                .unwrap()
                .push(format!("{name} {}", u8::from(error.is_some())));
        })))?;
        if mode != "read-notify" {
            let mut tx = engine.get_transaction()?;
            for id in [1, 2] {
                if mode == "notify-sync-rollback" {
                    tx.text_insert(T, &[id], "", "green")?;
                } else {
                    tx.text_insert_deferred(T, &[id], "", "green")?;
                }
                if id == 1 {
                    tx.rollback();
                } else {
                    tx.commit()?;
                }
            }
        }
        engine.wait_for_text_indexing()?;
        let mut events = events.lock().unwrap();
        events.sort();
        for message in events.iter() {
            println!("{message}");
        }
        drop(events);
        let tx = engine.get_transaction()?;
        let hits = tx
            .text_search_table(T)?
            .search(&TextBlock::block_and("", "green"))?
            .document_ids()
            .collect::<Vec<_>>();
        println!(
            "indexed={}",
            hits.iter()
                .map(|id| BytesProcessing::to_hex(id))
                .collect::<Vec<_>>()
                .join(",")
        );
        return Ok(());
    }
    if mode == "recover-pending" {
        let count = engine.recover_pending_text(T)?;
        assert_eq!(engine.pending_index_tasks()?, 0);
        assert_eq!(engine.recover_pending_text(T)?, 0);
        println!("recovered {count}");
        return Ok(());
    }
    let crash = mode
        .strip_prefix("orphan-")
        .or_else(|| mode.strip_prefix("crash-"));
    if mode.starts_with("drain-") {
        engine.wait_for_text_indexing()?;
        assert_eq!(engine.pending_index_tasks()?, 0);
        return dump(
            &engine.get_transaction()?,
            if mode == "drain-base" {
                "base"
            } else {
                "after"
            },
        );
    }
    let mut tx = engine.get_transaction()?;
    let doc = Document::new;
    const DEST: &str = "encrypted_words";
    if matches!(mode, "layout" | "layout-migrated") {
        return dump_layout(&tx, if mode == "layout" { T } else { DEST });
    }
    if matches!(mode, "migrate" | "migrate-pending" | "migrate-empty") {
        if mode == "migrate-pending" {
            tx.synchronize_tables(&[T, DEST])?;
            let mut docs = tx.insert_table(T, 3u8, 0)?;
            let data = docs.select::<Vec<u8>>(vec![128u8, 0, 0, 1, 0])?.unwrap();
            docs.insert(vec![128u8, 0, 0, 2, 1], data)?;
            drop(docs);
            tx.commit()?;
        }
        tx.support_migration_encrypt_text_search_table(Some(T), Some(DEST))?;
        tx.commit()?;
        if mode == "migrate-empty" {
            println!(
                "empty {} {} {} {} {}",
                tx.count(DEST)?,
                BytesProcessing::to_hex(&tx.select::<_, Vec<u8>>(DEST, 4u8)?.value()?.unwrap()),
                tx.select::<_, u32>(DEST, 11i32)?.value()?.unwrap(),
                tx.select::<_, u32>(DEST, 12i32)?.value()?.unwrap(),
                tx.select::<_, i32>(DEST, 14u8)?.value()?.unwrap()
            );
        }
        return Ok(());
    }
    if matches!(mode, "edit-migrated" | "check-migrated") {
        assert_eq!(tx.select::<_, i32>(DEST, 14u8)?.value()?, Some(1));
        assert_eq!(tx.select::<_, i32>(T, 14u8)?.value()?.unwrap_or(0), 0);
        assert!(
            !tx.select_table(DEST, 3u8, 0)?
                .select_row::<_, Vec<u8>>(vec![128u8, 0, 0, 2, 1])?
                .exists()
        );
        if mode == "edit-migrated" {
            dump_table(&tx, "base", DEST)?;
            tx.text_append(DEST, &[20], "alpha", "extra")?;
            tx.text_remove_all(DEST, &[40])?;
            tx.commit()?;
        }
        dump_table(&tx, "new", DEST)?;
        dump_table(&tx, "original", T)?;
        return Ok(());
    }
    if clr {
        let later = mode.starts_with("queue-");
        if later {
            tx.synchronize_tables(&[T])?;
        }
        match mode.strip_prefix("queue-").unwrap_or(mode) {
            "create" => {
                for (id, prefix, exact) in [
                    (10, "alpha", "all red"),
                    (20, "alps город", "all blue"),
                    (30, "alpine", "all green red"),
                    (40, "alpha alphabet", "all blue green"),
                    (50, "abcdefghij", "all red"),
                    (90, "alpen", "all"),
                ] {
                    tx.text_insert_net8(Some(T), Some(&[id]), Some(prefix), Some(exact), later, 3)?;
                }
                let keys = tx.text_get_documents_searchables_net8(
                    Some(T),
                    Some(&[Some(&[10]), Some(&[90])]),
                )?;
                assert_eq!(keys.len(), 2);
                assert!(keys.iter().all(|(_, words)| words.is_empty()));
            }
            "extend" => {
                if !later {
                    dump(&tx, "base")?;
                }
                tx.text_append_net8(
                    Some(T),
                    Some(&[20]),
                    Some("alpha"),
                    Some("extra"),
                    later,
                    3,
                    !encrypted,
                )?;
                tx.text_remove_net8(Some(T), Some(&[30]), Some("green red"), later, 3)?;
                tx.text_remove_all_net8(Some(T), Some(&[40]), later)?;
                tx.text_insert_net8(
                    Some(T),
                    Some(&[50]),
                    Some("alps"),
                    Some("all blue"),
                    later,
                    3,
                )?;
                tx.text_insert_net8(
                    Some(T),
                    Some(&[60]),
                    Some("alpha"),
                    Some("all green"),
                    later,
                    3,
                )?;
            }
            _ => panic!("unexpected CLR operation {mode}"),
        }
        tx.commit()?;
        if later {
            assert_eq!(engine.pending_index_tasks()?, 1);
            std::process::exit(86);
        }
        return dump(&tx, if mode == "create" { "base" } else { "after" });
    }
    if let Some(action) = mode.strip_prefix("queue-").or(crash) {
        tx.synchronize_tables(&[T])?;
        if action == "create" {
            tx.text_insert_deferred(T, &[10], "alpha", "all red")?;
            tx.text_insert_deferred(T, &[20], "alps город", "all blue")?;
            tx.text_insert_deferred(T, &[30], "alpine", "all green red")?;
            tx.text_insert_deferred(T, &[40], "alpha alphabet", "all blue green")?;
            tx.text_insert_deferred(T, &[50], "abcdefghij", "all red")?;
            tx.text_insert_deferred(T, &[90], "alpen", "all")?;
        } else {
            tx.text_append_deferred(T, &[20], "alpha", "extra")?;
            tx.text_remove_deferred(T, &[30], "green red")?;
            tx.text_remove_all_deferred(T, &[40])?;
            tx.text_insert_deferred(T, &[50], "alps", "all blue")?;
            tx.text_insert_deferred(T, &[60], "alpha", "all green")?;
        }
        tx.commit()?;
        assert!(crash.is_none(), "missed the pre-enqueue crash");
        assert_eq!(engine.pending_index_tasks()?, 1);
        std::process::exit(86);
    }
    if mode == "create" {
        tx.text_batch(
            T,
            &[
                doc(&[10], "alpha", "all red"),
                doc(&[20], "alps город", "all blue"),
                doc(&[30], "alpine", "all green red"),
                doc(&[40], "alpha alphabet", "all blue green"),
                doc(&[50], "abcdefghij", "all red"),
                doc(&[90], "alpen", "all"),
            ],
        )?;
        tx.commit()?;
    }
    if matches!(mode, "create" | "extend") {
        dump(&tx, "base")?;
    }
    if mode == "extend" {
        tx.text_append(T, &[20], "alpha", "extra")?;
        tx.text_remove(T, &[30], "green red")?;
        tx.text_remove_all(T, &[40])?;
        tx.text_insert(T, &[50], "alps", "all blue")?;
        tx.text_insert(T, &[60], "alpha", "all green")?;
        tx.commit()?;
    }
    if matches!(mode, "extend" | "verify") {
        dump(&tx, "after")?;
    }
    Ok(())
}
