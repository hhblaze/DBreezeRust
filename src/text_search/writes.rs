//! Text operations with CLR parameter defaults and immediately visible ID mappings.
use super::{
    ApplyMode, Document, IndexInput, IndexPass, PendingText, TextEdits, TextOperation,
    TextSearchConfiguration, TextStreamCrypto, Transaction, parse_words, text_key,
};
use crate::{Result, invalid, utils::FieldError};
use std::{collections::BTreeSet, sync::Arc};

/// Signed DBreezeConfiguration.TextSearchConfiguration fields. Converting
/// to the engine configuration clamps negative limits to zero. This preserves
/// rejection at write or commit, and the four-byte minimum for WABI blocks.
#[derive(Clone, Debug)]
pub struct Net8TextSearchConfiguration {
    pub maximal_word_size: i32,
    pub minimal_block_reserve_in_bytes: i32,
    pub quantity_of_words_in_block: i32,
    pub use_text_encryptor: bool,
    pub text_encryptor: Option<Arc<dyn TextStreamCrypto>>,
}
impl Default for Net8TextSearchConfiguration {
    fn default() -> Self {
        let defaults = TextSearchConfiguration::default();
        Self {
            maximal_word_size: defaults.maximal_word_size as i32,
            minimal_block_reserve_in_bytes: defaults.minimal_block_reserve_in_bytes as i32,
            quantity_of_words_in_block: defaults.quantity_of_words_in_block as i32,
            use_text_encryptor: defaults.use_text_encryptor,
            text_encryptor: defaults.text_encryptor,
        }
    }
}
impl From<Net8TextSearchConfiguration> for TextSearchConfiguration {
    fn from(value: Net8TextSearchConfiguration) -> Self {
        Self {
            maximal_word_size: value.maximal_word_size.max(0) as usize,
            minimal_block_reserve_in_bytes: value.minimal_block_reserve_in_bytes.max(0) as usize,
            quantity_of_words_in_block: value.quantity_of_words_in_block.max(0) as u32,
            use_text_encryptor: value.use_text_encryptor,
            text_encryptor: value.text_encryptor,
        }
    }
}

/// Keep each requested byte-array reference in input order. Two distinct
/// CLR arrays can be different dictionary keys with the same bytes.
pub type Net8Searchables<'a> = Vec<(&'a [u8], BTreeSet<String>)>;

impl Transaction<'_> {
    pub fn text_insert_net8(
        &mut self,
        table: Option<&str>,
        id: Option<&[u8]>,
        contains: Option<&str>,
        exact: Option<&str>,
        deferred: bool,
        minimum: i32,
    ) -> Result<()> {
        self.edit_net8(
            table,
            id.map(|id| document(id, contains, exact, minimum, TextOperation::Replace)),
            deferred,
        )
    }

    /// The reference accepts encryptedTable but consults the table marker
    /// and engine configuration for the actual text transform.
    #[allow(clippy::too_many_arguments)]
    pub fn text_append_net8(
        &mut self,
        table: Option<&str>,
        id: Option<&[u8]>,
        contains: Option<&str>,
        exact: Option<&str>,
        deferred: bool,
        minimum: i32,
        _encrypted_table: bool,
    ) -> Result<()> {
        self.edit_net8(
            table,
            id.map(|id| document(id, contains, exact, minimum, TextOperation::Append)),
            deferred,
        )
    }

    pub fn text_remove_net8(
        &mut self,
        table: Option<&str>,
        id: Option<&[u8]>,
        exact: Option<&str>,
        deferred: bool,
        minimum: i32,
    ) -> Result<()> {
        self.edit_net8(
            table,
            id.map(|id| document(id, None, exact, minimum, TextOperation::Remove)),
            deferred,
        )
    }

    pub fn text_remove_all_net8(
        &mut self,
        table: Option<&str>,
        id: Option<&[u8]>,
        deferred: bool,
    ) -> Result<()> {
        self.edit_net8(
            table,
            id.map(|id| document(id, None, None, 3, TextOperation::RemoveAll)),
            deferred,
        )
    }

    fn edit_net8(
        &mut self,
        table: Option<&str>,
        doc: Option<Document<'_>>,
        deferred: bool,
    ) -> Result<()> {
        let (Some(table), Some(doc)) = (table.filter(|s| !s.is_empty()), doc) else {
            return Ok(());
        };
        if matches!(doc.op, TextOperation::Append | TextOperation::Remove)
            && doc.contains.is_empty()
            && doc.exact.is_empty()
        {
            return Ok(());
        }
        let replay_queue = {
            let engine = self.engine.lock()?;
            if engine.text_options()?.maximal_word_size == 0 {
                return Err(FieldError::ArgumentOutOfRange.into());
            }
            engine.text_queue_replay.contains(table)
        };
        let first = replay_queue && !self.pending_text.contains_key(table);
        self.reserve_text(table, doc.id, true)?;
        if first {
            self.start_text_replay(table)?;
        } else if deferred && !replay_queue {
            self.pending_text
                .get_mut(table)
                .expect("reserved")
                .end_replay();
        }
        // Once the caller requests CLR visibility, materialize any earlier
        // buffered changes for this table in their original order.
        let buffered =
            std::mem::take(&mut self.pending_text.get_mut(table).expect("reserved").buffered);
        for pending in buffered {
            self.mark_text(table, &pending, pending.deferred)?;
        }
        self.mark_text(table, &doc, deferred)
    }

    pub(super) fn queue_edit(&mut self, table: &str, change: PendingText) -> Result<()> {
        let edits = self.pending_text.get_mut(table).expect("reserved");
        edits.end_replay();
        if edits.marked.is_some() {
            return self.mark_text(table, &change, change.deferred);
        }
        edits.buffered.push(change);
        Ok(())
    }

    fn mark_text(&mut self, table: &str, change: &impl IndexInput, deferred: bool) -> Result<()> {
        if self.pending_text[table]
            .replay
            .as_ref()
            .is_some_and(|r| r.detached())
        {
            return self.mark_detached_text(table, change, deferred);
        }
        let touched = match self.apply_text(
            table,
            std::slice::from_ref(change),
            ApplyMode::Mark,
            &mut IndexPass::default(),
        ) {
            Ok(ids) => ids,
            Err(e) => {
                self.rollback();
                return Err(e);
            }
        };
        self.pending_text
            .get_mut(table)
            .expect("reserved")
            .mark_ids(touched, deferred);
        Ok(())
    }

    pub(super) fn finish_text(
        &mut self,
        table: &str,
        edits: TextEdits,
        mode: ApplyMode,
        pass: &mut IndexPass,
    ) -> Result<BTreeSet<u32>> {
        let Some(marked) = edits.marked else {
            return self.apply_text(table, &edits.buffered, mode, pass);
        };
        if marked.is_empty() {
            if mode == ApplyMode::Commit {
                pass.unchanged.push(table.to_owned());
            }
            return Ok(BTreeSet::new());
        }
        if self
            .engine
            .lock()?
            .text_options()?
            .quantity_of_words_in_block
            == 0
        {
            return Err(FieldError::InvalidOperation.into());
        }
        let mut now = BTreeSet::new();
        let mut later = BTreeSet::new();
        for (id, defer) in marked {
            if defer && mode == ApplyMode::Commit {
                later.insert(id);
            } else {
                now.insert(id);
            }
        }
        if now.is_empty() {
            self.touch_text_index(table, pass.stamp())?;
        } else {
            self.index_markers(table, &now, pass, super::MarkerPolicy::SkipMissing)?;
        }
        Ok(later)
    }

    /// Supply one entry per element of the CLR input HashSet. Missing
    /// documents are omitted. Existing IDs without indexed words stay present.
    pub fn text_get_documents_searchables_net8<'a>(
        &self,
        table: Option<&str>,
        ids: Option<&[Option<&'a [u8]>]>,
    ) -> Result<Net8Searchables<'a>> {
        let table = table.ok_or(FieldError::ArgumentNull)?;
        let ids = ids.ok_or(FieldError::NullReference)?;
        if table.is_empty() {
            return Ok(vec![]);
        }
        let cipher = self.resolve_text_cipher(table, true)?;
        let ext = self.select_table(table, 1u8, 0)?;
        let srch = self.select_table(table, 3u8, 0)?;
        let mut out = Vec::new();
        for &id in ids.iter().flatten() {
            if let Some(n) = ext.select::<i32>(id)? {
                out.push((
                    id,
                    parse_words(srch.select(text_key(n)?)?, cipher.as_deref())?,
                ));
            }
        }
        Ok(out)
    }

    pub fn support_migration_encrypt_text_search_table(
        &mut self,
        source: Option<&str>,
        destination: Option<&str>,
    ) -> Result<()> {
        let (Some(old), Some(new)) = (
            source.filter(|s| !s.is_empty()),
            destination.filter(|s| !s.is_empty()),
        ) else {
            return Err(FieldError::Argument.into());
        };
        if old == new {
            return Err(FieldError::Argument.into());
        }
        if self.engine.lock()?.text_options()?.text_encryptor.is_none() {
            return Err(invalid("missing encryptor"));
        }
        if self
            .select::<_, i32>(old, 14u8)?
            .value()?
            .unwrap_or_default()
            != 0
            || self.count(new)? != 0
        {
            return Err(FieldError::InvalidOperation.into());
        }
        self.migrate_encrypted_text(old, new)
    }
}
fn document<'a>(
    id: &'a [u8],
    contains: Option<&'a str>,
    exact: Option<&'a str>,
    minimum: i32,
    op: TextOperation,
) -> Document<'a> {
    Document {
        id,
        contains: contains.unwrap_or_default(),
        exact: exact.unwrap_or_default(),
        minimum: minimum.max(3) as usize,
        op,
    }
}
