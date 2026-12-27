//! Synchronous and deferred DBreeze text tables. Word references address WABI bitmap blocks.
use crate::{
    Decode, Encode, Result, Scan, Transaction, check, invalid,
    utils::{
        compression::gzip_compress_net8, decode_dict_with_order, encode_dict, encode_dict_entries,
        gunzip,
    },
};
use aes::cipher::{Block as CipherBlock, BlockEncrypt, KeyInit};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
/// DBreeze's deterministic prefix-preserving transform. The fixed IV leaks
/// shared prefixes and provides no authentication. Only for file compatibility.
pub struct WabiStreamCrypto {
    key: Vec<u8>,
    iv: [u8; 16],
}
impl std::fmt::Debug for WabiStreamCrypto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WabiStreamCrypto(redacted)")
    }
}
impl WabiStreamCrypto {
    pub fn new(key: &[u8], iv: [u8; 16]) -> Result<Self> {
        check(matches!(key.len(), 16 | 24 | 32), "AES key length")?;
        Ok(Self {
            key: key.to_owned(),
            iv,
        })
    }
    fn crypt<
        C: BlockEncrypt + KeyInit + aes::cipher::BlockSizeUser<BlockSize = aes::cipher::consts::U16>,
    >(
        &self,
        bytes: &mut [u8],
    ) {
        let cipher = C::new_from_slice(&self.key).expect("validated AES key");
        let mut ctr = u128::from_be_bytes(self.iv);
        for chunk in bytes.chunks_mut(16) {
            let mut ks = CipherBlock::<C>::from(ctr.to_be_bytes());
            cipher.encrypt_block(&mut ks);
            for (a, b) in chunk.iter_mut().zip(ks) {
                *a ^= b;
            }
            ctr = ctr.wrapping_add(1);
        }
    }
    pub fn transform(&self, data: &[u8]) -> Vec<u8> {
        let mut out = data.to_vec();
        match self.key.len() {
            16 => self.crypt::<aes::Aes128>(&mut out),
            24 => self.crypt::<aes::Aes192>(&mut out),
            _ => self.crypt::<aes::Aes256>(&mut out),
        }
        out
    }
}
mod crypto;
mod query;
mod replay;
mod writes;
pub use crypto::Net8AesKeyInfo;
pub use query::{Net8TextBlock, Net8TextSearchTable, TextBlock, TextSearchTable};
pub use writes::{Net8Searchables, Net8TextSearchConfiguration};

/// Implementations must preserve byte prefixes to support substring searches.
pub trait TextStreamCrypto: Send + Sync + std::fmt::Debug {
    fn text_encrypt(&self, text: &str) -> Result<Vec<u8>>;
    fn text_decrypt(&self, data: &[u8]) -> Result<String>;
    /// Match WabiStreamCrypto's null check and UTF-8 replacement fallback.
    fn text_encrypt_net8(&self, text: Option<&[u16]>) -> Result<Vec<u8>> {
        self.text_encrypt(&String::from_utf16_lossy(
            text.ok_or(crate::utils::FieldError::ArgumentNull)?,
        ))
    }
    fn text_decrypt_net8(&self, data: Option<&[u8]>) -> Result<Option<String>> {
        data.map(|bytes| self.text_decrypt(bytes)).transpose()
    }
}

#[derive(Clone, Debug)]
pub struct TextSearchConfiguration {
    pub maximal_word_size: usize,
    pub minimal_block_reserve_in_bytes: usize,
    pub quantity_of_words_in_block: u32,
    pub use_text_encryptor: bool,
    pub text_encryptor: Option<Arc<dyn TextStreamCrypto>>,
}
impl Default for TextSearchConfiguration {
    fn default() -> Self {
        Self {
            maximal_word_size: 50,
            minimal_block_reserve_in_bytes: 100000,
            quantity_of_words_in_block: 1000,
            use_text_encryptor: false,
            text_encryptor: None,
        }
    }
}
impl crate::engine::State {
    /// Capture one set of parameters, releasing the configuration guard
    /// before invoking a user encryptor or working on the table.
    fn text_options(&self) -> Result<TextSearchConfiguration> {
        if let Some(config) = self.net8_settings()? {
            return Ok(config
                .text_search_config
                .clone()
                .ok_or(crate::utils::FieldError::NullReference)?
                .into());
        }
        let mut settings = self.config.text_search_config.clone();
        settings.use_text_encryptor |= self.config.encrypt_new_text_tables;
        if settings.text_encryptor.is_none() {
            settings.text_encryptor = self
                .config
                .text_encryptor
                .clone()
                .map(|v| v as Arc<dyn TextStreamCrypto>);
        }
        Ok(settings)
    }
}
/// Hexadecimal key and counter for the legacy WABI stream transform.
#[derive(Clone, Default)]
pub struct AesKeyInfo {
    pub key: String,
    pub iv: String,
}

impl WabiStreamCrypto {
    pub fn from_hex(key: &str, iv: &str) -> Result<Self> {
        use crate::utils::BytesProcessing;
        let key = BytesProcessing::from_hex(key)?.ok_or_else(|| invalid("missing AES key"))?;
        let iv = BytesProcessing::from_hex(iv)?.ok_or_else(|| invalid("missing IV"))?;
        Self::new(&key, crate::array(&iv)?)
    }
    pub fn helper_text_encryptor_hex(&self, input: &str, encrypt: bool) -> Result<String> {
        use crate::utils::BytesProcessing;
        if input.trim().is_empty() {
            return Ok(input.to_owned());
        }
        if encrypt {
            Ok(BytesProcessing::to_hex(&self.text_encrypt(input)?))
        } else {
            self.text_decrypt(
                &BytesProcessing::from_hex(input)?.ok_or_else(|| invalid("missing ciphertext"))?,
            )
        }
    }
    pub fn generate_key() -> Result<AesKeyInfo> {
        use crate::utils::BytesProcessing;
        let mut bytes = [0u8; 48];
        getrandom::getrandom(&mut bytes)
            .map_err(|_| std::io::Error::other("operating system randomness unavailable"))?;
        Ok(AesKeyInfo {
            key: BytesProcessing::to_hex(&bytes[..32]),
            iv: BytesProcessing::to_hex(&bytes[32..]),
        })
    }
}
impl TextStreamCrypto for WabiStreamCrypto {
    fn text_encrypt(&self, text: &str) -> Result<Vec<u8>> {
        Ok(self.transform(text.as_bytes()))
    }
    fn text_decrypt(&self, data: &[u8]) -> Result<String> {
        Ok(searchable_utf8(self.transform(data)))
    }
}
fn block_capacity(current: usize, required: usize, reserve: usize) -> Result<usize> {
    let minimum = reserve.max(4);
    let twice = |n: usize| if n > i32::MAX as usize / 2 { n } else { n * 2 };
    let size = if current < required {
        required.max(twice(current))
    } else if current > minimum && required <= current / 4 {
        twice(required)
    } else {
        current
    }
    .max(minimum);
    check(size <= i32::MAX as usize, "text block too large")?;
    Ok(size)
}
type Block = BTreeMap<u32, Vec<u8>>;
type Changes = BTreeMap<Vec<u8>, Option<Vec<u8>>>;
#[derive(Default)]
struct Delta {
    // The CLR assigns new slots while scanning the changed document IDs
    // in ascending order, then the words in the stored marker's order.
    first_add: Option<(i32, usize)>,
    updates: Vec<(usize, bool)>,
}
type Deltas = BTreeMap<String, Delta>;
const LIMIT: usize = 256 * 1024 * 1024;
#[derive(Clone, Copy, Debug)]
pub enum TextOperation {
    Replace,
    Append,
    Remove,
    RemoveAll,
}
#[derive(Default)]
struct SearchWords {
    terms: BTreeSet<String>,
}
impl SearchWords {
    fn insert_units(&mut self, units: &[u16]) {
        // DBreeze 1.144 StoredWord repairs split pairs before set operations.
        self.terms.insert(String::from_utf16_lossy(units));
    }

    fn extend_contains(&mut self, units: &[u16], min: usize) {
        for start in 0..units.len().saturating_sub(min - 1) {
            self.insert_units(&units[start..]);
        }
    }

    // The .NET writer visits additions in ordinal UTF-16 order. Sorting is
    // only necessary for words containing supplementary characters.
    fn additions(&self, old: Option<&BTreeSet<String>>, mut push: impl FnMut(&str)) {
        let additions = self
            .terms
            .iter()
            .filter(|w| old.is_none_or(|s| !s.contains(*w)));
        if additions
            .clone()
            .any(|w| w.as_bytes().iter().any(|&b| b >= 0xf0))
        {
            let mut ordered: Vec<_> = additions.collect();
            ordered.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            for word in ordered {
                push(word);
            }
        } else {
            for word in additions {
                push(word);
            }
        }
    }

    fn encode_payload(
        &self,
        old: &BTreeSet<String>,
        retained: &[&str],
        cipher: Option<&dyn TextStreamCrypto>,
        on_plain: impl FnOnce(&str),
    ) -> Result<Vec<u8>> {
        let mut text = String::new();
        let mut push = |word: &str| {
            text.push_str(word);
            text.push(' ');
        };
        // Reading either marker reconstructs the original insertion order.
        let mut kept = 0;
        for &word in retained {
            if self.terms.contains(word) {
                push(word);
                kept += 1;
            }
        }
        if kept < self.terms.len() {
            self.additions((kept != 0).then_some(old), push);
        }
        on_plain(&text);
        match cipher {
            Some(c) => c.text_encrypt(&text),
            None => Ok(text.into_bytes()),
        }
    }
}
/// Edits to one document compose in call order, including pending words.
pub struct Document<'a> {
    pub id: &'a [u8],
    pub contains: &'a str,
    pub exact: &'a str,
    pub minimum: usize,
    pub op: TextOperation,
}
impl<'a> Document<'a> {
    pub fn new(id: &'a [u8], contains: &'a str, exact: &'a str) -> Self {
        Self {
            id,
            contains,
            exact,
            minimum: 3,
            op: TextOperation::Replace,
        }
    }
    fn words(&self, maximal_word_size: usize, casing: crate::TextCasing) -> SearchWords {
        let min = self.minimum.max(3);
        let mut words = SearchWords::default();
        for word in self
            .exact
            .split(' ')
            .filter(|s| s.encode_utf16().count() >= min)
        {
            words.terms.insert(casing.lowercase(word));
        }
        for word in self.contains.split(' ') {
            if word.is_empty() {
                continue;
            }
            let units = casing.lowercase(word).encode_utf16().collect::<Vec<_>>();
            // CLR slices before casing. Only a split pair can change the
            // result because all supported mappings preserve UTF-16 length.
            if units
                .chunks(maximal_word_size)
                .any(|c| matches!(c.last(), Some(0xd800..=0xdbff)))
            {
                let raw: Vec<_> = word.encode_utf16().collect();
                for chunk in raw.chunks(maximal_word_size) {
                    if chunk.len() >= min {
                        words.extend_contains(&casing.lowercase_utf16(chunk), min);
                    }
                }
            } else {
                for chunk in units.chunks(maximal_word_size) {
                    words.extend_contains(chunk, min);
                }
            }
        }
        words
    }
}
fn add_changes(
    deltas: &mut Deltas,
    n: i32,
    old: &BTreeSet<String>,
    plain: &str,
    prepared: Option<&SearchWords>,
) {
    let words = plain.split(' ').filter(|w| !w.is_empty());
    if !old.is_empty() {
        let mut remove = |word: &String| {
            let delta = match deltas.get_mut(word) {
                Some(delta) => delta,
                None => deltas.entry(word.clone()).or_default(),
            };
            delta.updates.push((n as usize, false));
        };
        // Pending markers have no prepared set. Decode them once for removals.
        if let Some(new) = prepared {
            for word in old.difference(&new.terms) {
                remove(word);
            }
        } else {
            let decoded: BTreeSet<&str> = words.clone().collect();
            for word in old {
                if !decoded.contains(word.as_str()) {
                    remove(word);
                }
            }
        }
    }
    for (rank, word) in words.enumerate() {
        if old.contains(word) {
            continue;
        }
        let delta = match deltas.get_mut(word) {
            Some(delta) => delta,
            None => deltas.entry(word.to_owned()).or_default(),
        };
        // Distinct lone surrogates may decode to the same word. A document
        // contributes at most one update to a given term per invocation.
        if delta
            .updates
            .last()
            .is_some_and(|&(id, _)| id == n as usize)
        {
            continue;
        }
        let position = (n, rank);
        if delta.first_add.is_none_or(|first| position < first) {
            delta.first_add = Some(position);
        }
        delta.updates.push((n as usize, true));
    }
}
fn text_key(id: i32) -> Result<Vec<u8>> {
    let mut b = id.encode()?;
    b.push(0);
    Ok(b)
}
fn parse_words(
    value: Option<Vec<u8>>,
    cipher: Option<&dyn TextStreamCrypto>,
) -> Result<BTreeSet<String>> {
    parse_word_bytes(value.as_deref().unwrap_or_default(), cipher)
}
// Encoding.UTF8.GetString uses replacement fallback for malformed input.
// Reuse the decompressed allocation for well-formed lists.
fn searchable_utf8(raw: Vec<u8>) -> String {
    String::from_utf8(raw).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn decode_searchables(v: &[u8], cipher: Option<&dyn TextStreamCrypto>) -> Result<String> {
    if v.is_empty() {
        return Ok(String::new());
    }
    let raw = gunzip(v, LIMIT)?;
    let plain = match cipher {
        Some(c) => c.text_decrypt(&raw)?,
        None => searchable_utf8(raw),
    };
    Ok(plain)
}
fn parse_word_bytes(v: &[u8], cipher: Option<&dyn TextStreamCrypto>) -> Result<BTreeSet<String>> {
    Ok(decode_searchables(v, cipher)?
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect())
}
fn block_bytes(v: Option<&[u8]>) -> Result<&[u8]> {
    let Some(b) = v else { return Ok(&[]) };
    check(b.len() >= 4, "invalid block header")?;
    let len = i32::decode(&b[..4])? as usize;
    check(len <= b.len() - 4, "short block")?;
    Ok(&b[4..4 + len])
}

fn parse_ordered_block(v: Option<&[u8]>, on_key: impl FnMut(u32)) -> Result<Block> {
    let bytes = block_bytes(v)?;
    if bytes.is_empty() {
        return Ok(Block::new());
    }
    decode_dict_with_order(&gunzip(bytes, LIMIT)?, on_key)
}

mod read_block;
pub(crate) use read_block::BlockReader;

// The CLR edits a Dictionary in ascending word number order. The numbers
// themselves are never recycled, but the next insertion takes the most
// recently vacated position in the serialized dictionary. A reload compacts
// the remaining holes and preserves the order of the surviving entries.
fn encode_block(map: &Block, mut order: Vec<u32>, mut added: Vec<u32>) -> Vec<u8> {
    if order.is_empty() {
        return encode_dict(map);
    }
    if !added.is_empty() {
        added.sort_unstable();
        if order.len() + added.len() == map.len() {
            order.extend(added);
        } else {
            let mut removed: Vec<_> = order
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, key)| !map.contains_key(key))
                .collect();
            removed.sort_unstable_by_key(|&(_, key)| key);
            let mut removed = removed.into_iter().peekable();
            let mut free = Vec::new();
            for key in added {
                while let Some((pos, _)) = removed.next_if(|&(_, old)| old < key) {
                    free.push(pos);
                }
                if let Some(pos) = free.pop() {
                    order[pos] = key;
                } else {
                    order.push(key);
                }
            }
        }
    }
    encode_dict_entries(
        order
            .into_iter()
            .filter_map(|k| map.get(&k).map(|v| (k, v.as_slice()))),
    )
}
fn bitmap(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>> {
    use std::borrow::Cow;
    match bytes {
        // A present slot can contain a historical empty bitmap.
        [] => Ok(Cow::Borrowed(&[])),
        [1, 0, payload @ ..] => Ok(Cow::Borrowed(payload)),
        [1, 1, payload @ ..] => gunzip(payload, LIMIT).map(Cow::Owned),
        _ => Err(invalid("unsupported WABI header")),
    }
}
fn reference(b: &[u8]) -> Result<(u32, u32)> {
    // Historical files can have a suffix. Keep the full row on updates.
    check(b.len() >= 8, "short word reference")?;
    let position = (u32::decode(&b[..4])?, u32::decode(&b[4..8])?);
    check(position.0 != 0 && position.1 != 0, "zero word reference")?;
    Ok(position)
}
/// A .NET document in its original UTF-16 representation. Lone surrogates
/// are replaced by U+FFFD before matching words, including during removal.
pub struct Utf16Document<'a> {
    pub id: &'a [u8],
    pub contains: &'a [u16],
    pub exact: &'a [u16],
    pub minimum: usize,
    pub op: TextOperation,
}
impl<'a> Utf16Document<'a> {
    pub fn new(id: &'a [u8], contains: &'a [u16], exact: &'a [u16]) -> Self {
        Self {
            id,
            contains,
            exact,
            minimum: 3,
            op: TextOperation::Replace,
        }
    }
}
enum PendingContent {
    Text(String, String),
    Units(Vec<u16>, Vec<u16>),
}

#[derive(Default)]
pub(crate) struct TextEdits {
    replay: Option<Box<replay::Replay>>,
    buffered: Vec<PendingText>,
    // The last scheduled edit for each document selects the indexing mode.
    marked: Option<BTreeMap<u32, bool>>,
}

struct PendingText {
    deferred: bool,
    id: Vec<u8>,
    content: PendingContent,
    minimum: usize,
    op: TextOperation,
}

// Both immediate batches and staged changes can be processed in place.
// Avoid allocating a separate vector of borrowed views at commit.
trait IndexInput {
    fn id(&self) -> &[u8];
    fn op(&self) -> TextOperation;
    fn deferred(&self) -> bool {
        false
    }
    fn search_words(&self, maximum: usize, casing: crate::TextCasing) -> SearchWords;
}
impl IndexInput for Document<'_> {
    fn id(&self) -> &[u8] {
        self.id
    }
    fn op(&self) -> TextOperation {
        self.op
    }
    fn search_words(&self, maximum: usize, casing: crate::TextCasing) -> SearchWords {
        self.words(maximum, casing)
    }
}
impl IndexInput for PendingText {
    fn id(&self) -> &[u8] {
        &self.id
    }
    fn op(&self) -> TextOperation {
        self.op
    }
    fn deferred(&self) -> bool {
        self.deferred
    }
    fn search_words(&self, maximum: usize, casing: crate::TextCasing) -> SearchWords {
        match &self.content {
            PendingContent::Text(contains, exact) => Document {
                id: &self.id,
                contains,
                exact,
                minimum: self.minimum,
                op: self.op,
            }
            .words(maximum, casing),
            PendingContent::Units(contains, exact) => Utf16Document {
                id: &self.id,
                contains,
                exact,
                minimum: self.minimum,
                op: self.op,
            }
            .search_words(maximum, casing),
        }
    }
}

impl Utf16Document<'_> {
    fn search_words(&self, maximum: usize, casing: crate::TextCasing) -> SearchWords {
        let min = self.minimum.max(3);
        let mut words = SearchWords::default();
        for exact in self.exact.split(|&v| v == 32).filter(|w| w.len() >= min) {
            words.insert_units(&casing.lowercase_utf16(exact));
        }
        for term in self.contains.split(|&v| v == 32) {
            for chunk in term.chunks(maximum) {
                if chunk.len() >= min {
                    words.extend_contains(&casing.lowercase_utf16(chunk), min);
                }
            }
        }
        words
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApplyMode {
    CheckEdits,
    Batch,
    Flush,
    Commit,
    Mark,
}

enum IndexSource<'a> {
    Current,
    Replay(&'a mut replay::WordScope),
}

enum MarkerPolicy<'a> {
    SkipMissing,
    Net8Worker,
    Net8Writer(&'a mut replay::Replay),
}

// DoIndexing stamps all registered tables, including those with no
// changes. If no edit was effective, the whole pass is skipped. Never
// carry this state to the next commit or another deferred batch.
#[derive(Default)]
struct IndexPass {
    ticks: Option<i64>,
    unchanged: Vec<String>,
}

impl IndexPass {
    fn stamp(&mut self) -> i64 {
        *self.ticks.get_or_insert_with(|| {
            let ticks = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                / 100;
            ticks as i64 + 621355968000000000
        })
    }
}
impl Transaction<'_> {
    pub fn text_append(
        &mut self,
        table: &str,
        id: &[u8],
        contains: &str,
        exact: &str,
    ) -> Result<()> {
        self.text_stage(
            table,
            Document {
                op: TextOperation::Append,
                ..Document::new(id, contains, exact)
            },
        )
    }
    pub fn text_remove(&mut self, table: &str, id: &[u8], exact: &str) -> Result<()> {
        self.text_stage(
            table,
            Document {
                op: TextOperation::Remove,
                ..Document::new(id, "", exact)
            },
        )
    }
    pub fn text_remove_all(&mut self, table: &str, id: &[u8]) -> Result<()> {
        self.text_stage(
            table,
            Document {
                op: TextOperation::RemoveAll,
                ..Document::new(id, "", "")
            },
        )
    }
    /// Reserve the table immediately and apply word changes during commit.
    /// Append and remove use the last pending version for that ID.
    pub fn text_stage(&mut self, table: &str, doc: Document<'_>) -> Result<()> {
        self.stage_document(table, doc, false)
    }
    /// Persist the requested document change at commit. A background worker
    /// updates WABI after this transaction releases its table reservations.
    pub fn text_stage_deferred(&mut self, table: &str, doc: Document<'_>) -> Result<()> {
        self.stage_document(table, doc, true)
    }
    pub fn text_insert_deferred(
        &mut self,
        table: &str,
        id: &[u8],
        contains: &str,
        exact: &str,
    ) -> Result<()> {
        self.text_stage_deferred(table, Document::new(id, contains, exact))
    }
    pub fn text_append_deferred(
        &mut self,
        table: &str,
        id: &[u8],
        contains: &str,
        exact: &str,
    ) -> Result<()> {
        self.text_stage_deferred(
            table,
            Document {
                op: TextOperation::Append,
                ..Document::new(id, contains, exact)
            },
        )
    }
    pub fn text_remove_deferred(&mut self, table: &str, id: &[u8], exact: &str) -> Result<()> {
        self.text_stage_deferred(
            table,
            Document {
                op: TextOperation::Remove,
                ..Document::new(id, "", exact)
            },
        )
    }
    pub fn text_remove_all_deferred(&mut self, table: &str, id: &[u8]) -> Result<()> {
        self.text_stage_deferred(
            table,
            Document {
                op: TextOperation::RemoveAll,
                ..Document::new(id, "", "")
            },
        )
    }
    /// Stage a document from CLR code units for synchronous indexing.
    pub fn text_stage_utf16(&mut self, table: &str, doc: Utf16Document<'_>) -> Result<()> {
        self.stage_units(table, doc, false)
    }
    /// Stage raw CLR code units for deferred indexing.
    pub fn text_stage_utf16_deferred(&mut self, table: &str, doc: Utf16Document<'_>) -> Result<()> {
        self.stage_units(table, doc, true)
    }
    fn stage_units(&mut self, table: &str, doc: Utf16Document<'_>, deferred: bool) -> Result<()> {
        if table.is_empty()
            || (matches!(doc.op, TextOperation::Append | TextOperation::Remove)
                && doc.contains.is_empty()
                && doc.exact.is_empty())
        {
            return Ok(());
        }
        self.reserve_text(table, doc.id, false)?;
        self.queue_edit(
            table,
            PendingText {
                deferred,
                id: doc.id.to_owned(),
                content: PendingContent::Units(doc.contains.to_vec(), doc.exact.to_vec()),
                minimum: doc.minimum,
                op: doc.op,
            },
        )
    }
    fn stage_document(&mut self, table: &str, doc: Document<'_>, deferred: bool) -> Result<()> {
        if table.is_empty()
            || (matches!(doc.op, TextOperation::Append | TextOperation::Remove)
                && doc.contains.is_empty()
                && doc.exact.is_empty())
        {
            return Ok(());
        }
        self.reserve_text(table, doc.id, false)?;
        self.queue_edit(
            table,
            PendingText {
                deferred,
                id: doc.id.to_owned(),
                content: PendingContent::Text(doc.contains.to_owned(), doc.exact.to_owned()),
                minimum: doc.minimum,
                op: doc.op,
            },
        )
    }
    fn reserve_text(&mut self, table: &str, id: &[u8], net8: bool) -> Result<()> {
        check(id.len() <= u16::MAX as usize, "document ID too large")?;
        if let Some(edits) = self.pending_text.get(table) {
            // Switching back to a normal writer must not inherit the CLR
            // interpretation of an unknown marker from an earlier edit.
            if !net8 && edits.marked.is_some() {
                self.text_cipher(table)?;
            }
        } else {
            self.write(table)?;
            let empty = self.count(table)? == 0;
            if !empty {
                self.resolve_text_cipher(table, net8)?;
            }
            let config = self.engine.lock()?.text_options()?;
            check(config.maximal_word_size > 0, "invalid maximal word size")?;
            if empty && config.use_text_encryptor && config.text_encryptor.is_none() {
                return Err(invalid("missing text encryptor"));
            }
            self.pending_text
                .insert(table.to_owned(), TextEdits::default());
        }
        Ok(())
    }
    // The buffered API may have registered a no-op. Use the same ID and
    // word comparison as commit but stop before compression or any writes.
    pub(crate) fn require_text_idle(&mut self, table: &str) -> Result<()> {
        self.require_owner()?;
        self.ensure_active()?;
        self.net8_vectors.ensure_usable()?;
        if let Some(edits) = self.pending_text.get_mut(table) {
            if edits.marked.as_ref().is_some_and(|ids| !ids.is_empty()) {
                return Err(crate::utils::FieldError::InvalidOperation.into());
            }
            if !edits.buffered.is_empty() {
                let docs = std::mem::take(&mut edits.buffered);
                let result = self.apply_text(
                    table,
                    &docs,
                    ApplyMode::CheckEdits,
                    &mut IndexPass::default(),
                );
                if let Some(edits) = self.pending_text.get_mut(table) {
                    edits.buffered = docs;
                }
                result?;
            }
        }
        self.engine.lock()?.require_index_idle(table)
    }

    pub(crate) fn apply_pending_text(&mut self) -> Result<crate::utils::biser::SetMap> {
        let mut tasks = crate::utils::biser::SetMap::new();
        let mut pass = IndexPass::default();
        for (table, mut changes) in std::mem::take(&mut self.pending_text) {
            if changes.replay.is_some() {
                let ids = self.commit_replayed_text(&table, &mut changes, &mut pass)?;
                if !ids.is_empty() {
                    tasks.insert(table.clone(), ids);
                }
                self.pending_text.insert(table, changes);
                continue;
            }
            let ids = self.finish_text(&table, changes, ApplyMode::Commit, &mut pass)?;
            if !ids.is_empty() {
                tasks.insert(table, ids);
            }
        }
        if let Some(ticks) = pass.ticks {
            for table in pass.unchanged {
                self.touch_text_index(&table, ticks)?;
            }
        }
        Ok(tasks)
    }
}

impl Transaction<'_> {
    pub(crate) fn ensure_text_update_complete(&self) -> Result<()> {
        if self.text_update_incomplete {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        Ok(())
    }

    fn text_cipher(&self, table: &str) -> Result<Option<Arc<dyn TextStreamCrypto>>> {
        self.resolve_text_cipher(table, false)
    }

    fn resolve_text_cipher(
        &self,
        table: &str,
        net8: bool,
    ) -> Result<Option<Arc<dyn TextStreamCrypto>>> {
        let marker = self.select::<_, i32>(table, 14u8)?.value()?.unwrap_or(0);
        // TextSearchHandler and TextSearchTable test the sign. Keep the
        // original value on disk. Only zero can opt into encryption when
        // the first document is inserted. Migration tests for zero too.
        if !net8 && !matches!(marker, 0 | 1) {
            return Err(invalid("unsupported text encryption"));
        }
        if marker <= 0 {
            return Ok(None);
        }
        self.engine
            .lock()?
            .text_options()?
            .text_encryptor
            .map(Some)
            .ok_or_else(|| invalid("missing text encryptor"))
    }
    pub fn migrate_encrypted_text(&mut self, source: &str, destination: &str) -> Result<()> {
        check(
            !source.is_empty() && !destination.is_empty(),
            "missing text table name",
        )?;
        check(
            source != destination && self.count(destination)? == 0,
            "destination must be empty",
        )?;
        // Pin a single source generation across every root and metadata
        // read, even if a writer commits while the encryptor is running.
        let snapshot = self.read(source)?;
        check(
            snapshot
                .get(&[14])?
                .as_deref()
                .map(i32::decode)
                .transpose()?
                .unwrap_or(0)
                == 0,
            "text source already encrypted",
        )?;
        let cipher = self
            .engine
            .lock()?
            .text_options()?
            .text_encryptor
            .ok_or_else(|| invalid("missing encryptor"))?;
        self.write(destination)?;
        check(self.count(destination)? == 0, "destination must be empty")?;
        self.ensure_text_update_complete()?;
        self.text_update_incomplete = true;
        let mut pending = BTreeSet::new();
        let mut positions = std::collections::HashSet::new();
        for slot in [1u8, 2, 3, 10, 20] {
            let mut changes = Changes::new();
            let root =
                crate::NestedRead::from_record(snapshot.clone(), snapshot.lookup(&[slot])?, 0)?;
            for row in root.scan::<Vec<u8>, Vec<u8>>(Scan::default()) {
                let row = row?;
                let mut data = row.value()?;
                if slot == 3 {
                    check(
                        row.key.len() == 5 && row.key[4] <= 1,
                        "invalid searchables key during migration",
                    )?;
                    if row.key[4] == 1 {
                        let number = i32::decode(&row.key[..4])?;
                        check(number > 0, "invalid pending document number")?;
                        pending.insert(number as u32);
                    }
                    if let Some(value) = data.as_mut().filter(|v| !v.is_empty()) {
                        let plain = searchable_utf8(gunzip(value, LIMIT)?);
                        *value = gzip_compress_net8(Some(&cipher.text_encrypt(&plain)?))?;
                    }
                }
                if slot == 10 {
                    let block_id = u32::decode(&row.key)?;
                    check(data.is_some(), "missing source bitmap block")?;
                    // Validate one block at a time and keep only its positions.
                    for (num, stored) in parse_ordered_block(data.as_deref(), |_| {})? {
                        bitmap(&stored)?;
                        positions.insert((block_id, num));
                    }
                }
                let key = if slot == 20 {
                    let position = reference(data.as_deref().unwrap_or_default())?;
                    check(
                        positions.remove(&position),
                        "missing or duplicate source slot",
                    )?;
                    cipher.text_encrypt(&String::from_utf8_lossy(&row.key))?
                } else {
                    row.key
                };
                changes.insert(key, data);
            }
            // Collection values retain null, whereas apply(None) deletes a key.
            self.insert_table(destination, slot, 0)?
                .collection(changes, false)?;
        }
        for (k, default) in [
            (4u8.encode()?, 0i64.encode()?),
            (11i32.encode()?, 1u32.encode()?),
            (12i32.encode()?, 0u32.encode()?),
        ] {
            let value = snapshot.get(&k)?.unwrap_or(default);
            self.insert(destination, k, value)?;
        }
        self.insert(destination, 14u8, 1i32)?;
        if !pending.is_empty() {
            self.index_pending(destination, &pending)?;
        }
        self.text_update_incomplete = false;
        Ok(())
    }
    pub fn text_insert(
        &mut self,
        table: &str,
        id: &[u8],
        contains: &str,
        exact: &str,
    ) -> Result<()> {
        self.text_stage(table, Document::new(id, contains, exact))
    }
    /// Apply a batch immediately. Edits to one ID accumulate in input order.
    /// This also flushes earlier staged edits on the same table synchronously.
    pub fn text_batch(&mut self, table: &str, docs: &[Document<'_>]) -> Result<()> {
        self.ensure_text_update_complete()?;
        self.text_update_incomplete = true;
        if let Some(changes) = self.pending_text.remove(table) {
            self.finish_text(table, changes, ApplyMode::Flush, &mut IndexPass::default())?;
        }
        self.apply_text(table, docs, ApplyMode::Batch, &mut IndexPass::default())?;
        self.text_update_incomplete = false;
        Ok(())
    }
    fn apply_text(
        &mut self,
        table: &str,
        docs: &[impl IndexInput],
        mode: ApplyMode,
        pass: &mut IndexPass,
    ) -> Result<BTreeSet<u32>> {
        let queued = mode != ApplyMode::Batch;
        let checking = mode == ApplyMode::CheckEdits;
        let mut deferred = BTreeSet::new();
        if docs.is_empty() {
            return Ok(deferred);
        }
        self.write(table)?;
        let (encrypt_new, config, casing) = {
            let engine = self.engine.lock()?;
            let settings = engine.text_options()?;
            (
                settings.use_text_encryptor,
                settings,
                engine.config.text_casing,
            )
        };
        check(
            config.maximal_word_size > 0
                && (mode == ApplyMode::Mark || checking || config.quantity_of_words_in_block > 0),
            "invalid text index configuration",
        )?;
        let first = mode == ApplyMode::Mark
            && self
                .pending_text
                .get(table)
                .is_some_and(|e| e.marked.is_none());
        let fresh = if !encrypt_new || checking {
            false
        } else if first {
            self.select::<_, i32>(table, 14u8)?.value()?.unwrap_or(0) == 0
                && self.select_table(table, 1u8, 0)?.count() == 0
                && self.select_table(table, 3u8, 0)?.count() == 0
        } else {
            self.count(table)? == 0
        };
        if first {
            for key in [1u8, 2, 3] {
                self.insert_table(table, key, 0)?;
            }
        }
        if encrypt_new && fresh {
            check(config.text_encryptor.is_some(), "missing encryptor")?;
            self.insert(table, 14u8, 1i32)?;
        }
        let cipher = self.resolve_text_cipher(table, mode == ApplyMode::Mark)?;
        let mut deltas = Deltas::new();
        let mut e2i = Changes::new();
        let mut i2e = Changes::new();
        let mut tokens = Changes::new();
        {
            let ext = self.select_table(table, 1u8, 0)?;
            let ids = self.select_table(table, 2u8, 0)?;
            let srch = self.select_table(table, 3u8, 0)?;
            let mut last = ids
                .scan::<i32, Vec<u8>>(Scan::default().backward())
                .next()
                .transpose()?
                .map_or(0, |r| r.key);
            // Assign internal IDs in first-seen order. A single write to
            // an ID needs no separate list allocation.
            let mut positions = BTreeMap::<&[u8], usize>::new();
            let mut groups = Vec::<(usize, Vec<usize>)>::with_capacity(docs.len());
            for (index, doc) in docs.iter().enumerate() {
                match positions.entry(doc.id()) {
                    std::collections::btree_map::Entry::Vacant(slot) => {
                        slot.insert(groups.len());
                        groups.push((index, Vec::new()));
                    }
                    std::collections::btree_map::Entry::Occupied(slot) => {
                        groups[*slot.get()].1.push(index);
                    }
                }
            }
            drop(positions);
            let replay = self
                .pending_text
                .get(table)
                .and_then(|e| e.replay.as_deref());
            for (first, rest) in groups {
                let id = docs[first].id();
                let old_id = ext.select::<i32>(id)?;
                let incremental_first = matches!(
                    docs[first].op(),
                    TextOperation::Append | TextOperation::Remove
                );
                // The indexed words (marker 0) drive the bitmap delta. A
                // pending version (marker 1) is the baseline for edits,
                // including a previous writer's unprocessed replacement.
                let mut pending = false;
                let mut pending_text = None;
                if let Some(n) = old_id
                    && replay.is_none()
                {
                    let mut key = text_key(n)?;
                    key[4] = 1;
                    let row = srch.select_row::<_, Vec<u8>>(&key)?;
                    pending = row.exists();
                    if pending && incremental_first {
                        pending_text = Some(decode_searchables(
                            &row.value()?.unwrap_or_default(),
                            cipher.as_deref(),
                        )?);
                    }
                }
                let previous_text = if pending && mode == ApplyMode::Mark {
                    String::new()
                } else if let Some(n) = old_id {
                    let moved = replay.and_then(|r| r.moved.get(&n));
                    if let Some(bytes) = moved {
                        decode_searchables(bytes, cipher.as_deref())?
                    } else {
                        decode_searchables(
                            &srch.select::<Vec<u8>>(text_key(n)?)?.unwrap_or_default(),
                            cipher.as_deref(),
                        )?
                    }
                } else {
                    String::new()
                };
                let repeated = !rest.is_empty();
                let preserve_order = (incremental_first || repeated) && pending_text.is_none();
                let mut old = BTreeSet::new();
                let mut order = Vec::new();
                for term in previous_text.split(' ').filter(|w| !w.is_empty()) {
                    if old.insert(term.to_owned()) && preserve_order {
                        order.push(term);
                    }
                }
                let pending_words = pending_text.as_deref().map(|text| {
                    let mut terms = BTreeSet::new();
                    for term in text.split(' ').filter(|w| !w.is_empty()) {
                        if terms.insert(term.to_owned()) {
                            order.push(term);
                        }
                    }
                    terms
                });
                let basis = pending_words.as_ref().unwrap_or(&old);
                let mut new = SearchWords::default();
                let mut updated = false;
                // The buffered API writes one record for all edits to an ID.
                // Keep each edit's additions in order without recompressing
                // the intermediate versions. Single edits need no extra list.
                let mut added = Vec::<String>::new();
                let mut later = true;
                for index in std::iter::once(first).chain(rest) {
                    let doc = &docs[index];
                    let mut previous = || {
                        if updated {
                            std::mem::take(&mut new)
                        } else {
                            SearchWords {
                                terms: basis.clone(),
                            }
                        }
                    };
                    let next = match doc.op() {
                        TextOperation::Replace => {
                            doc.search_words(config.maximal_word_size, casing)
                        }
                        TextOperation::Append => {
                            let words = doc.search_words(config.maximal_word_size, casing);
                            let mut next = previous();
                            if repeated {
                                words.additions(Some(&next.terms), |w| added.push(w.to_owned()));
                            }
                            next.terms.extend(words.terms);
                            next
                        }
                        TextOperation::Remove => {
                            let mut next = previous();
                            for w in doc.search_words(config.maximal_word_size, casing).terms {
                                next.terms.remove(&w);
                            }
                            if repeated {
                                order.retain(|w| next.terms.contains(*w));
                                added.retain(|w| next.terms.contains(w));
                            }
                            next
                        }
                        TextOperation::RemoveAll => SearchWords::default(),
                    };
                    if pending || updated || !queued || next.terms != old {
                        if matches!(doc.op(), TextOperation::Replace | TextOperation::RemoveAll) {
                            order.clear();
                            added.clear();
                            if repeated {
                                next.additions(None, |w| added.push(w.to_owned()));
                            }
                        }
                        new = next;
                        updated = true;
                        later = mode == ApplyMode::Mark
                            || (mode == ApplyMode::Commit && doc.deferred());
                    }
                }
                if !updated || (!pending && !queued && old == new.terms) {
                    continue;
                }
                if checking {
                    return Err(crate::utils::FieldError::InvalidOperation.into());
                }
                let n = if let Some(n) = old_id {
                    n
                } else {
                    last = last
                        .checked_add(1)
                        .ok_or_else(|| invalid("document limit"))?;
                    e2i.insert(id.to_vec(), Some(last.encode()?));
                    i2e.insert(last.encode()?, Some(id.to_vec()));
                    last
                };
                check(n > 0, "invalid document number")?;
                let mut key = text_key(n)?;
                key[4] = 1;
                if pending && !later {
                    tokens.insert(key.clone(), None);
                }
                order.extend(added.iter().map(String::as_str));
                let payload = new.encode_payload(basis, &order, cipher.as_deref(), |plain| {
                    if !later {
                        add_changes(&mut deltas, n, &old, plain, Some(&new))
                    }
                })?;
                if later {
                    deferred.insert(n as u32);
                } else {
                    key[4] = 0;
                }
                tokens.insert(key, Some(gzip_compress_net8(Some(&payload))?));
            }
        }
        if checking {
            return Ok(deferred);
        }
        // Even a no-op registers these three roots. Only create the
        // remaining two if this commit triggers an indexing pass.
        if mode == ApplyMode::Commit && tokens.is_empty() {
            for key in [1u8, 2, 3] {
                self.insert_table(table, key, 0)?;
            }
            pass.unchanged.push(table.to_owned());
            return Ok(deferred);
        }
        for (k, changes) in [(1u8, e2i), (2, i2e), (3, tokens)] {
            if !changes.is_empty() {
                self.insert_table(table, k, 0)?.apply(changes)?;
            }
        }
        if mode != ApplyMode::Mark {
            self.update_bitmap_index(
                table,
                &config,
                cipher.as_deref(),
                deltas,
                IndexSource::Current,
                pass.stamp(),
            )?;
        }
        Ok(deferred)
    }

    pub(crate) fn pending_text_ids(&self, table: &str) -> Result<BTreeSet<u32>> {
        let mut pending = BTreeSet::new();
        if self.count(table)? == 0 {
            return Ok(pending);
        }
        {
            let srch = self.select_table(table, 3u8, 0)?;
            srch.visit_keys(|key| {
                check(key.len() == 5 && key[4] <= 1, "invalid WABI token key")?;
                if key[4] != 0 {
                    let n = i32::decode(&key[..4])?;
                    check(n > 0, "invalid pending document number")?;
                    pending.insert(n as u32);
                }
                Ok(())
            })?;
        }
        if !pending.is_empty() {
            let ids = self.select_table(table, 2u8, 0)?;
            let ext = self.select_table(table, 1u8, 0)?;
            for &n in &pending {
                let external = ids
                    .select::<Vec<u8>>(n as i32)?
                    .ok_or_else(|| invalid("missing WABI external ID"))?;
                check(
                    ext.select::<i32>(&external)? == Some(n as i32),
                    "inconsistent WABI document identifiers",
                )?;
            }
        }
        Ok(pending)
    }

    pub(crate) fn index_pending(&mut self, table: &str, ids: &BTreeSet<u32>) -> Result<()> {
        self.index_markers(
            table,
            ids,
            &mut IndexPass::default(),
            MarkerPolicy::SkipMissing,
        )
    }
    // A persisted name is not an identity. Validate the entire recovered
    // row before opening a single writable root. None means it can run.
    pub(crate) fn check_recovered_tasks(
        &self,
        tables: &mut crate::utils::biser::SetMap,
    ) -> Result<Option<String>> {
        for (name, ids) in tables.iter_mut() {
            let reverse = self.select_table(name, 2u8, 0)?;
            let forward = self.select_table(name, 1u8, 0)?;
            let words = self.select_table(name, 3u8, 0)?;
            let mut pending = false;
            for &id in ids.iter() {
                let id = id as i32;
                let Some(external) = reverse.select::<Vec<u8>>(id.encode()?)? else {
                    return Ok(Some(name.clone()));
                };
                if forward.select::<i32>(&external)? != Some(id) {
                    return Ok(Some(name.clone()));
                }
                let mut key = text_key(id)?;
                key[4] = 1;
                if words.select_row::<_, Vec<u8>>(&key)?.exists() {
                    pending = true;
                } else {
                    key[4] = 0;
                    if !words.select_row::<_, Vec<u8>>(&key)?.exists() {
                        return Ok(Some(name.clone()));
                    }
                }
            }
            if pending {
                let snapshot = self.read(name)?;
                for key in [10, 20] {
                    if snapshot
                        .lookup(&[key])?
                        .is_some_and(|r| r.size.unwrap_or_default() < 64)
                    {
                        return Ok(Some(name.clone()));
                    }
                }
            } else {
                // Commit succeeded before the crash, only acknowledgement remains.
                ids.clear();
            }
        }
        tables.retain(|_, ids| !ids.is_empty());
        Ok(None)
    }

    pub(crate) fn index_pending_batch(
        &mut self,
        tables: &crate::utils::biser::SetMap,
    ) -> Result<()> {
        let mut pass = IndexPass::default();
        for (table, ids) in tables {
            // A background pass opens fresh nested roots. Never reuse the
            // writer's cached word locations when draining a persisted job.
            let policy = if self.engine.lock()?.text_queue_replay.contains(table) {
                MarkerPolicy::Net8Worker
            } else {
                MarkerPolicy::SkipMissing
            };
            self.index_markers(table, ids, &mut pass, policy)?;
        }
        Ok(())
    }
    fn index_markers(
        &mut self,
        table: &str,
        ids: &BTreeSet<u32>,
        pass: &mut IndexPass,
        policy: MarkerPolicy<'_>,
    ) -> Result<()> {
        let skip_missing = matches!(policy, MarkerPolicy::SkipMissing);
        let mut replay = match policy {
            MarkerPolicy::Net8Writer(cache) => Some(cache),
            _ => None,
        };
        if skip_missing && self.count(table)? == 0 {
            return Ok(());
        }
        // A persisted marker can have been written by the .NET engine.
        let cipher = self.resolve_text_cipher(table, true)?;
        let config = self.engine.lock()?.text_options()?;
        check(
            config.quantity_of_words_in_block > 0,
            "invalid text index configuration",
        )?;
        let mut tokens = Changes::new();
        let mut deltas = Deltas::new();
        let mut nulls = Vec::new();
        let mut originals = Vec::new();
        {
            let srch = self.select_table(table, 3u8, 0)?;
            for &id in ids {
                let n =
                    i32::try_from(id).map_err(|_| invalid("invalid deferred document number"))?;
                check(n > 0, "invalid deferred document number")?;
                let key = text_key(n)?;
                let mut pending = key.clone();
                pending[4] = 1;
                // Queue acknowledgement may follow the data commit. Only
                // explicit CLR replay interprets a missing marker as null.
                let row = srch.select_row::<_, Vec<u8>>(&pending)?;
                let present = row.exists();
                if !present && skip_missing {
                    continue;
                }
                let raw = row.value()?.unwrap_or_default();
                let current = srch.select_row::<_, Vec<u8>>(&key)?;
                let previous = current.value()?;
                let old =
                    parse_word_bytes(previous.as_deref().unwrap_or_default(), cipher.as_deref())?;
                if let Some(cache) = replay.as_deref()
                    && let Some(data) = previous
                    && !cache.moved.contains_key(&n)
                {
                    originals.push((n, current.link_to_value(), data));
                }
                let new = decode_searchables(&raw, cipher.as_deref())?;
                add_changes(&mut deltas, n, &old, &new, None);
                tokens.insert(pending, None);
                if present {
                    tokens.insert(key, Some(raw));
                } else {
                    nulls.push(key);
                }
            }
        }
        if !tokens.is_empty() || !nulls.is_empty() {
            // After rollback on a new table the worker can receive IDs
            // from detached roots. The CLR creates an empty root 3 then.
            // Only an existing list table retains explicit null records.
            if !nulls.is_empty() && !self.select::<_, Vec<u8>>(table, 3u8)?.exists() {
                nulls.clear();
            }
            {
                let mut lists = self.insert_table(table, 3u8, 0)?;
                lists.apply(tokens)?;
                for key in nulls {
                    lists.insert(key, None::<Vec<u8>>)?;
                }
                // A shorter list can leave enough reserve for a later
                // append. Only a change of address leaves stale bytes at
                // the location visible to the original nested read scope.
                if let Some(cache) = replay.as_deref_mut() {
                    for (n, original, data) in originals {
                        let current = lists.select_row::<_, Vec<u8>>(text_key(n)?)?;
                        if current.link_to_value() != original {
                            cache.moved.insert(n, data);
                        }
                    }
                }
            }
            // Both the CLR-compatible API and deferred workers consume
            // marker 1. The files do not distinguish the original writer.
            self.update_bitmap_index(
                table,
                &config,
                cipher.as_deref(),
                deltas,
                replay.map_or(IndexSource::Current, |r| IndexSource::Replay(&mut r.words)),
                pass.stamp(),
            )?;
        }
        Ok(())
    }

    fn text_counters(&self, table: &str) -> Result<(u32, u32)> {
        let current = self
            .select::<_, u32>(table, 11i32)?
            .value()?
            .unwrap_or_default();
        let slot = self
            .select::<_, u32>(table, 12i32)?
            .value()?
            .unwrap_or_default();
        Ok(if current == 0 {
            (1, 0)
        } else {
            (current, slot)
        })
    }

    fn touch_text_index(&mut self, table: &str, ticks: i64) -> Result<()> {
        let (current, slot) = self.text_counters(table)?;
        for key in [10u8, 20] {
            self.insert_table(table, key, 0)?;
        }
        self.write_text_counters(table, current, slot, ticks)
    }

    fn update_bitmap_index(
        &mut self,
        table: &str,
        config: &TextSearchConfiguration,
        cipher: Option<&dyn TextStreamCrypto>,
        deltas: Deltas,
        mut source: IndexSource<'_>,
        ticks: i64,
    ) -> Result<()> {
        let (mut current, mut slot) = self.text_counters(table)?;
        let mut words = Changes::new();
        let mut blocks = Changes::new();
        {
            let refs = self.select_table(table, 20u8, 0)?;
            let data = self.select_table(table, 10u8, 0)?;
            let mut ordered: Vec<_> = deltas.into_iter().collect();
            ordered.sort_unstable_by_key(|(_, delta)| delta.first_add);
            let mut resolved = Vec::with_capacity(ordered.len());
            for (term, delta) in ordered {
                let encrypted = cipher.map(|c| c.text_encrypt(&term)).transpose()?;
                let word = encrypted.as_deref().unwrap_or(term.as_bytes());
                let lookup = || {
                    let row = refs.select_row::<_, Vec<u8>>(word)?;
                    if !row.exists() {
                        return Ok(None);
                    }
                    reference(
                        row.value_bytes()?
                            .ok_or_else(|| invalid("null word reference"))?,
                    )
                    .map(Some)
                };
                let location = match &mut source {
                    IndexSource::Current => lookup()?,
                    IndexSource::Replay(scope) => match scope.get(word) {
                        Some(saved) => *saved,
                        None => {
                            let location = lookup()?;
                            scope.insert(word.to_vec(), location);
                            location
                        }
                    },
                };
                let (block, num) = if let Some(location) = location {
                    location
                } else {
                    if delta.first_add.is_none() {
                        continue;
                    }
                    if slot >= config.quantity_of_words_in_block {
                        current = current
                            .checked_add(1)
                            .ok_or_else(|| invalid("text block overflow"))?;
                        slot = 0;
                    }
                    slot += 1;
                    (current, slot)
                };
                resolved.push((
                    (block, num),
                    term,
                    encrypted,
                    location.is_some(),
                    delta.updates,
                ));
            }
            // Assign addresses in document order, then edit slots in physical
            // order. A stale allocator may point at an occupied slot. The CLR
            // tie-breaker uses the unencrypted spelling even on encrypted tables.
            resolved.sort_unstable_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.encode_utf16().cmp(b.1.encode_utf16()))
            });
            let mut changes = resolved.into_iter().peekable();
            while let Some(&((id, _), ..)) = changes.peek() {
                let raw: Option<Vec<u8>> = data.select(id)?;
                let capacity = raw.as_ref().map_or(0, Vec::len);
                let mut order = Vec::new();
                let mut added = Vec::new();
                let mut map = parse_ordered_block(raw.as_deref(), |key| order.push(key))?;
                drop(raw);
                while let Some(((_, num), term, encrypted, existed, updates)) =
                    changes.next_if(|&((block, _), ..)| block == id)
                {
                    let stored = map.get(&num);
                    if matches!(source, IndexSource::Current) {
                        check(stored.is_some() == existed, "inconsistent WABI slot")?;
                    }
                    let mut b = match stored {
                        Some(bytes) => bitmap(bytes)?.into_owned(),
                        None => Vec::new(),
                    };
                    for (id, set) in updates {
                        let i = id / 8;
                        let mask = 1 << (id % 8);
                        if set {
                            if i >= b.len() {
                                b.resize(i + 1, 0);
                            }
                            b[i] |= mask;
                        } else if i < b.len() {
                            b[i] &= !mask;
                        }
                    }
                    while b.last() == Some(&0) {
                        b.pop();
                    }
                    if b.is_empty() {
                        map.remove(&num);
                        words.insert(encrypted.unwrap_or_else(|| term.into_bytes()), None);
                    } else {
                        if !existed {
                            let mut addr = Vec::with_capacity(8);
                            addr.extend(id.to_be_bytes());
                            addr.extend(num.to_be_bytes());
                            words
                                .insert(encrypted.unwrap_or_else(|| term.into_bytes()), Some(addr));
                        }
                        let mut stored = vec![1, 0];
                        stored.extend(b);
                        if map.insert(num, stored).is_none() && !order.is_empty() {
                            added.push(num);
                        }
                    }
                }
                let value = if map.is_empty() {
                    None
                } else {
                    let payload = gzip_compress_net8(Some(&encode_block(&map, order, added)))?;
                    let mut v = (payload.len() as i32).encode()?;
                    v.extend(payload);
                    v.resize(
                        block_capacity(capacity, v.len(), config.minimal_block_reserve_in_bytes)?,
                        0,
                    );
                    Some(v)
                };
                blocks.insert(id.encode()?, value);
            }
        }
        for (k, changes) in [(10u8, blocks), (20, words)] {
            let mut root = self.insert_table(table, k, 0)?;
            if !changes.is_empty() {
                root.apply(changes)?;
            }
        }
        self.write_text_counters(table, current, slot, ticks)
    }

    fn write_text_counters(
        &mut self,
        table: &str,
        current: u32,
        slot: u32,
        ticks: i64,
    ) -> Result<()> {
        self.insert(table, 11i32, current)?;
        self.insert(table, 12i32, slot)?;
        self.insert(table, 4u8, ticks)?;
        Ok(())
    }
    pub fn text_get_searchables(&self, table: &str, id: &[u8]) -> Result<BTreeSet<String>> {
        let cipher = self.text_cipher(table)?;
        let Some(n) = self.select_table(table, 1u8, 0)?.select::<i32>(id)? else {
            return Ok(BTreeSet::new());
        };
        parse_words(
            self.select_table(table, 3u8, 0)?.select(text_key(n)?)?,
            cipher.as_deref(),
        )
    }
    pub fn text_search(
        &self,
        table: &str,
        contains: &str,
        exact: &str,
        any: bool,
    ) -> Result<TextHits> {
        self.text_search_table(table)?
            .search(&TextBlock::block(contains, exact, !any))
    }
    pub fn text_get_documents_searchables<'a>(
        &self,
        table: &str,
        ids: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<BTreeMap<Vec<u8>, BTreeSet<String>>> {
        let cipher = self.text_cipher(table)?;
        let ext = self.select_table(table, 1u8, 0)?;
        let srch = self.select_table(table, 3u8, 0)?;
        let mut out = BTreeMap::new();
        for id in ids {
            if let Some(n) = ext.select::<i32>(id)? {
                out.insert(
                    id.to_vec(),
                    parse_words(srch.select(text_key(n)?)?, cipher.as_deref())?,
                );
            }
        }
        Ok(out)
    }
}
pub struct TextHits {
    rows: BTreeMap<i32, Vec<u8>>,
    descending: bool,
}
impl TextHits {
    pub fn and(mut self, other: &Self) -> Self {
        self.rows.retain(|i, _| other.rows.contains_key(i));
        self
    }
    pub fn or(mut self, other: Self) -> Self {
        self.rows.extend(other.rows);
        self
    }
    pub fn exclude(mut self, other: &Self) -> Self {
        self.rows.retain(|i, _| !other.rows.contains_key(i));
        self
    }
    pub fn xor(mut self, other: Self) -> Self {
        for (i, key) in other.rows {
            if self.rows.remove(&i).is_none() {
                self.rows.insert(i, key);
            }
        }
        self
    }
    pub fn document_ids(self) -> impl DoubleEndedIterator<Item = Vec<u8>> {
        DocumentIds {
            iter: self.rows.into_values(),
            descending: self.descending,
        }
    }
}
struct DocumentIds {
    iter: std::collections::btree_map::IntoValues<i32, Vec<u8>>,
    descending: bool,
}
impl Iterator for DocumentIds {
    type Item = Vec<u8>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.descending {
            self.iter.next_back()
        } else {
            self.iter.next()
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.iter.size_hint()
    }
}
impl DoubleEndedIterator for DocumentIds {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.descending {
            self.iter.next()
        } else {
            self.iter.next_back()
        }
    }
}
