//! Public journal for manually prepared ITransactable participants.
//! The durable marker belongs to the engine. A handle owns only its registrations.
mod decision;
mod groups;
mod net8;
use super::{DBreezeEngine, State};
use crate::{Result, check, invalid, liana_trie::Transactable, storage::hit};
use groups::{DecisionKey, Groups};
pub use net8::Net8TransactionsJournal;
use std::sync::{Arc, Mutex};

/// An extra remote journal has its own table snapshot. Never let a second
/// snapshot race it on the same connection. Weak references retain neither
/// the transport nor a lock after a failed open, disposal or drop.
pub(super) struct JournalLease {
    transport: std::sync::Weak<dyn crate::remote::Communicator>,
    active: std::sync::Weak<()>,
}

impl State {
    fn reserve_journal(&mut self, remote: &crate::remote::Remote) -> Result<Arc<()>> {
        let transport = Arc::downgrade(&remote.0);
        self.journal_leases
            .retain(|entry| entry.active.strong_count() != 0);
        if self
            .journal_leases
            .iter()
            .any(|entry| entry.transport.ptr_eq(&transport))
        {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        let guard = Arc::new(());
        self.journal_leases.push(JournalLease {
            transport,
            active: Arc::downgrade(&guard),
        });
        Ok(guard)
    }
}

pub(super) fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\r' | '\n') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}
pub(super) fn payload<'a>(names: impl Iterator<Item = &'a str>) -> Result<String> {
    append_names(String::from("<ArrayOfString>\n"), names)
}
fn append_names<'a>(mut xml: String, names: impl Iterator<Item = &'a str>) -> Result<String> {
    let empty = xml.len();
    for name in names {
        check(!name.is_empty(), "empty journal table name")?;
        xml.push_str("<string>");
        for c in name.chars() {
            match c {
                '&' => xml.push_str("&amp;"),
                '<' => xml.push_str("&lt;"),
                '>' => xml.push_str("&gt;"),
                '\n' => xml.push_str("&#xA;"),
                '\r' => xml.push_str("&#xD;"),
                '\t' => xml.push_str("&#x9;"),
                c if xml_char(c) => xml.push(c),
                _ => return Err(invalid("invalid XML character in journal")),
            }
        }
        xml.push_str("</string>\n");
    }
    check(xml.len() != empty, "empty journal")?;
    xml.push_str("</ArrayOfString>");
    Ok(xml)
}
#[derive(Default)]
struct Decision {
    names: Vec<String>,
    stores: Option<String>,
    files: Option<Vec<String>>,
    queue: bool,
}

fn participants(text: &str) -> Result<Decision> {
    let mut rest = text.trim();
    let mut decision = Decision::default();
    let names = &mut decision.names;
    if rest.starts_with("<string>") {
        // Historical fragments contain literal names, including '&' and '<'.
        // Decoding entities here can select a different participant.
        while !rest.is_empty() {
            let (name, tail) = rest
                .strip_prefix("<string>")
                .and_then(|v| v.split_once("</string>"))
                .ok_or_else(|| invalid("truncated legacy journal"))?;
            check(!name.is_empty(), "empty journal table name")?;
            names.push(name.to_owned());
            rest = tail.trim_start();
        }
    } else {
        check(
            rest.starts_with("<ArrayOfString") || rest.starts_with("<?xml"),
            "invalid journal format",
        )?;
        let document =
            roxmltree::Document::parse(rest).map_err(|_| invalid("invalid journal XML"))?;
        let root = document.root_element();
        check(
            root.has_tag_name("ArrayOfString") && root.tag_name().namespace().is_none(),
            "unexpected journal root",
        )?;
        let stores = root.attribute("dbreezeStores");
        let local = root.attribute("dbreezeFiles");
        let client = root.attribute("dbreezeClientFiles");
        check(
            (client.is_none() || (stores.is_none() && local.is_none()))
                && (local.is_none() || stores.is_some()),
            "inconsistent journal file attributes",
        )?;
        decision.queue = match root.attribute("dbreezeTextQueue") {
            None => false,
            Some("1") => true,
            _ => return Err(invalid("invalid journal text queue flag")),
        };
        for node in root.children() {
            if !node.is_element() {
                check(
                    !node.is_text() || node.text().is_none_or(|v| v.trim().is_empty()),
                    "journal root text",
                )?;
                continue;
            }
            check(
                node.has_tag_name("string")
                    && node.tag_name().namespace().is_none()
                    && node.attributes().len() == 0,
                "unexpected journal element",
            )?;
            let mut name = String::new();
            for child in node.children() {
                check(!child.is_element(), "nested journal element")?;
                if child.is_text() {
                    name.push_str(child.text().unwrap_or_default());
                }
            }
            check(!name.is_empty(), "empty journal table name")?;
            names.push(name);
        }
        if let Some(stores) = stores {
            check(
                stores.len() == names.len() && stores.bytes().all(|v| matches!(v, b'D' | b'M')),
                "invalid journal storage list",
            )?;
            decision.stores = Some(stores.to_owned());
        }
        if let Some(tokens) = local.or(client) {
            check(
                tokens.split(' ').count() == names.len(),
                "invalid journal file list",
            )?;
            decision.files = Some(tokens.split(' ').map(str::to_owned).collect());
        }
    }
    check(!names.is_empty(), "empty journal")?;
    Ok(decision)
}
impl State {
    pub(super) fn next_journal_number(&mut self) -> u64 {
        loop {
            self.journal_number = self.journal_number.wrapping_add(1);
            if !self
                .journal
                .index
                .contains_key(self.journal_number.to_be_bytes().as_slice())
            {
                return self.journal_number;
            }
        }
    }
    pub(super) fn write_marker(&mut self, id: u64, text: &str) -> Result<()> {
        check(
            !self.journal.index.contains_key(id.to_be_bytes().as_slice()),
            "journal number already in use",
        )?;
        if let Err(error) = self
            .journal
            .put(id.to_be_bytes().to_vec(), Some(text.as_bytes()))
            .and_then(|_| self.journal.save())
        {
            // LTrie.Commit attempts to read the old root on rollback.
            // Only probe after a negative v1 reply. A failed transport
            // must keep its original error and receive no extra request.
            if error
                .get_ref()
                .is_some_and(|e| e.is::<crate::remote::RequestRejected>())
                && let Some(disk) = &self.journal.disk
                && let Err(read_error) = disk.check_root_readable()
            {
                return Err(crate::exceptions::TableNotOperableException::with_source(
                    "DBreeze.TranJournal",
                    read_error,
                )
                .into());
            }
            return Err(error);
        }
        hit("journal");
        Ok(())
    }
    pub(super) fn remove_marker(&mut self, id: u64) -> Result<()> {
        check(
            self.journal.remove(&id.to_be_bytes())?,
            "missing journal marker",
        )?;
        self.journal.save()?;
        self.compact_journal()
    }
    pub(super) fn compact_journal(&mut self) -> Result<()> {
        use crate::{
            liana_trie::Table,
            storage::{Storage, StorageLayer, TrieSettings},
        };
        if !self.journal.index.is_empty() {
            return Ok(());
        }
        let Some(dir) = self.config.folder.as_ref() else {
            self.journal = Table::default();
            return Ok(());
        };
        if self.journal.end() <= 10 * 1024 * 1024 {
            return Ok(());
        }
        if self.registered {
            return self.journal.reset_local_journal();
        }
        // The empty root is already durable. No other handle can publish
        // markers while the engine mutex is held. Reuse StorageLayer's
        // three-file reset, including RemoteInstance and IBP notifications.
        let path = dir.join("_DBreezeTranJrnl");
        self.journal = Table::default();
        {
            let mut store = StorageLayer::new(&path, TrieSettings::default(), self.config.clone())?;
            store.recreate_files()?;
        }
        self.journal = Table::open_internal(
            &path,
            self.config.remote.as_ref(),
            self.config.backup.as_ref(),
            &self.cache,
        )?;
        Ok(())
    }
}
type Participant<'a> = Arc<Mutex<dyn Transactable + Send + 'a>>;

impl State {
    // Application callbacks have no corresponding file on the next open.
    // Validate every name, but only persist schema-backed participants.
    fn public_decision<T>(
        &mut self,
        id: Option<u64>,
        tables: &[(String, T)],
    ) -> Result<DecisionKey> {
        let mut names = Vec::with_capacity(tables.len());
        for (name, _) in tables {
            check(
                !name.is_empty() && name.chars().all(xml_char),
                "invalid journal table name",
            )?;
            if self.file_number(name)?.is_some() {
                names.push(name.as_str());
            }
        }
        if names.is_empty() {
            return Ok(DecisionKey::Memory);
        }
        let text = payload(names.into_iter())?;
        let key = id.unwrap_or_else(|| self.next_journal_number());
        check(
            !self
                .journal
                .index
                .contains_key(key.to_be_bytes().as_slice()),
            "journal number already in use",
        )?;
        self.write_marker(key, &text).inspect_err(|_| fail(self))?;
        Ok(DecisionKey::Stored(key))
    }

    fn complete_public(&mut self, key: u64) -> Result<()> {
        self.remove_marker(key).inspect_err(|_| fail(self))
    }
}

/// Register externally held, prepared tables in insertion order. Use the same
/// handle for registration and completion. Ordinary engine transactions have
/// their own participants but share the durable journal and ID sequence.
///
/// The caller is responsible for prepare and for exclusive access to each
/// table. Disk recovery can only identify tables registered in the schema.
/// Never open a second writer on an already open file.
pub struct TransactionsJournal<'a> {
    engine: &'a DBreezeEngine,
    groups: Groups<Participant<'a>>,
}
impl<'a> TransactionsJournal<'a> {
    pub fn new(engine: &'a DBreezeEngine) -> Self {
        Self {
            engine,
            groups: Groups::default(),
        }
    }
    pub fn get_transaction_number(&self) -> Result<u64> {
        Ok(self.engine.lock()?.next_journal_number())
    }
    pub fn add_table_for_transaction(&self, id: u64, table: Participant<'a>) -> Result<()> {
        let name = table
            .lock()
            .map_err(|_| invalid("participant poisoned"))?
            .table_name()
            .to_owned();
        self.groups.add(id, name, table)
    }
    pub fn remove_transaction_from_dictionary(&self, id: u64) -> Result<()> {
        self.groups.cancel(id)
    }
    /// Flush the durable commit decision, then finish the participants without
    /// holding the registry or engine lock. Only this ID's marker is removed.
    pub fn finish_transaction(&self, id: u64) -> Result<()> {
        self.groups.finish(
            id,
            |group| {
                // Validation precedes both the decision and the first finish.
                // Do not call into a participant under the engine lock.
                for (_, table) in group {
                    table
                        .try_lock()
                        .map_err(net8::lock_error)?
                        .validate_commit_finish()?;
                }
                self.engine.lock()?.public_decision(Some(id), group)
            },
            |table| {
                table
                    .lock()
                    .map_err(|_| invalid("participant poisoned"))?
                    .itr_commit_finished()
            },
            |key| self.engine.lock()?.complete_public(key),
        )
    }
    pub fn dispose(self) {
        drop(self);
    }
}
pub(super) fn fail(state: &mut State) {
    state.fail("TransactionsCoordinator.Commit FinishTransaction");
}
