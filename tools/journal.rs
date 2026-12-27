use dbreeze::{
    Configuration, DBreezeEngine, Net8TransactionsJournal, Result, TransactionsJournal,
    liana_trie::{LTrie, Transactable},
    remote::{Remote, RemoteTablesHandler},
    storage::{StorageLayer, TrieSettings},
};
use std::{
    env,
    path::PathBuf,
    sync::{Arc, Mutex},
};
const NAMES: [&str; 2] = ["b<&>Я\tdoc", "b&lt;&amp;&gt;Я\tdoc"];

struct Participant<F> {
    name: String,
    finish: F,
}
impl<F: FnMut() -> Result<()>> Transactable for Participant<F> {
    fn table_name(&self) -> &str {
        &self.name
    }
    fn set_table_name(&mut self, name: String) {
        self.name = name;
    }
    fn single_commit(&mut self) -> Result<()> {
        unreachable!()
    }
    fn single_rollback(&mut self) -> Result<()> {
        unreachable!()
    }
    fn itr_commit(&mut self) -> Result<()> {
        unreachable!()
    }
    fn itr_commit_finished(&mut self) -> Result<()> {
        (self.finish)()
    }
    fn itr_rollback(&mut self) -> Result<()> {
        unreachable!()
    }
    fn transaction_is_finished(&mut self, _: i32) -> Result<()> {
        unreachable!()
    }
    fn modification_thread_id(&mut self, _: i32) {
        unreachable!()
    }
}
fn events() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let j = TransactionsJournal::new(&e);
    let first = j.get_transaction_number()?;
    let second = j.get_transaction_number()?;
    let third = j.get_transaction_number()?;
    println!("ids {first} {second} {third}");
    for (id, name, text) in [
        (first, "b", "b"),
        (first, "a", "a"),
        (first, "b", "duplicate"),
        (first, "A", "A"),
        (second, "c", "removed"),
        (third, "b", "other"),
    ] {
        j.add_table_for_transaction(
            id,
            Arc::new(Mutex::new(Participant {
                name: name.into(),
                finish: move || {
                    println!("finish {text}");
                    Ok(())
                },
            })),
        )?;
    }
    j.remove_transaction_from_dictionary(second)?;
    for id in [second, third, first, first] {
        j.finish_transaction(id)?;
    }
    j.remove_transaction_from_dictionary(99)?;
    j.finish_transaction(99)?;
    println!("next {}", j.get_transaction_number()?);
    j.dispose();
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    let mode = args[1].as_str();
    if mode == "events" {
        return events();
    }
    let folder = PathBuf::from(&args[2]);
    let redirect = mode.starts_with("redirect-");
    let mode = mode.strip_prefix("redirect-").unwrap_or(mode);
    let server = || -> Result<Remote> {
        Ok(Remote(Arc::new(RemoteTablesHandler::new(
            folder.parent().unwrap(),
        )?)))
    };
    let relative = || PathBuf::from(folder.file_name().unwrap());
    // During remote recovery the very first access must go through
    // RemoteInstance. Opening the folder locally would already recover it.
    let e = if redirect && matches!(mode, "old" | "new") {
        DBreezeEngine::with_config(Configuration {
            folder: Some(relative()),
            remote: Some(server()?),
            ..Default::default()
        })?
    } else {
        DBreezeEngine::open(&folder)?
    };
    if mode == "create" {
        let mut tx = e.get_transaction()?;
        tx.synchronize_tables(&NAMES)?;
        for name in NAMES {
            tx.insert(name, 11u8, 3u8)?;
        }
        return tx.commit();
    }
    if matches!(mode, "old" | "new" | "xml" | "legacy") {
        let tx = e.get_transaction()?;
        for name in NAMES {
            let committed = mode == "new"
                || (mode == "legacy" && name == NAMES[1])
                || (mode == "xml" && name == NAMES[0]);
            assert_eq!(
                tx.select::<u8, u8>(name, 11)?.value()?,
                Some(if committed { 7 } else { 3 })
            );
        }
        println!("verified {mode}");
        return Ok(());
    }
    let paths = NAMES.map(|name| e.scheme().get_table_path_from_table_name(name));
    let prepare = |i: usize, name: &'static str, path: PathBuf| -> Result<_> {
        let storage = StorageLayer::new(
            path,
            TrieSettings::default(),
            Configuration {
                folder: Some(folder.clone()),
                ..Default::default()
            },
        )?;
        let mut trie = LTrie::new(storage)?;
        trie.table_name = name.into();
        trie.add(&[11], Some(&[7]), false)?;
        trie.itr_commit()?;
        let participant = Participant {
            name: name.into(),
            finish: move || {
                if mode == "marked" && i == 0 {
                    std::process::exit(86);
                }
                trie.itr_commit_finished()?;
                if mode == "partial" && i == 0 {
                    std::process::exit(86);
                }
                Ok(())
            },
        };
        Ok(Arc::new(Mutex::new(participant)))
    };
    if redirect {
        // Close the local owner before binding the same database to the
        // remote server. The public journal uses this active connection.
        drop(e);
        let owner = DBreezeEngine::with_config(Configuration {
            folder: Some(relative()),
            remote: Some(server()?),
            ..Default::default()
        })?;
        let journal = Net8TransactionsJournal::new(&owner)?;
        let id = journal.get_transaction_number();
        for (i, (name, path)) in NAMES.into_iter().zip(paths).enumerate() {
            journal.add_table_for_transaction(id, Some(prepare(i, name, path?.unwrap())?))?;
        }
        if mode == "prepared" {
            std::process::exit(86);
        }
        journal.finish_transaction(id)?;
    } else {
        let journal = TransactionsJournal::new(&e);
        let id = journal.get_transaction_number()?;
        for (i, (name, path)) in NAMES.into_iter().zip(paths).enumerate() {
            journal.add_table_for_transaction(id, prepare(i, name, path?.unwrap())?)?;
        }
        if mode == "prepared" {
            std::process::exit(86);
        }
        journal.finish_transaction(id)?;
    }
    assert_eq!(mode, "commit");
    Ok(())
}
