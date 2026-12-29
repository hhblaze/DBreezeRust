//! One published head and a sparse, transaction-local overlay. The engine
//! journal commits the new pages, pool metadata and the user's writes together.
use super::{pages, *};
use crate::Transaction;
use std::sync::{Arc, LazyLock, Mutex};

const HEAD: &[u8] = b"\0DBreeze.BM25";
const OWNER: &str = "DBreeze.BM25.Pages";
pub(super) const WIDTH: u64 = 128;
pub(super) const DOC: u8 = 1;
const DF: u8 = 2;
pub(super) const POST: u8 = 3;
pub(super) const DELTA: u8 = 4;
const FACET: u8 = 5;
const LENGTH: u8 = 6;
const QUEUED: u8 = 7;
const CHUNK: usize = 4096;
const CHUNK_BYTES: usize = 1024 * 1024;
const NOW: u8 = 0;
const LATER: u8 = 1;
// Only used in a worker's private input, never a persisted record.
const CONSUME: u8 = 2;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Head {
    owner: String,
    pub schema: Definition,
    pub revision: u64,
    pub count: u64,
    pub lengths: Vec<u64>,
    pub graph: Option<String>,
    pub indexed: u64,
    pub vectors: u64,
    pub delta: u64,
    #[serde(default)]
    pub pending: u64,
    pub root: Option<pages::Link>,
    pub depth: u8,
    pub free: [u64; pages::CLASSES],
    #[serde(skip)]
    pub changes: pages::Changes,
    #[serde(skip)]
    pub overlay: Option<Arc<runs::Runs>>,
    #[serde(skip)]
    lease: Option<Arc<Lease>>,
}

type Pins = BTreeMap<(usize, String, u64), usize>;
static PINS: LazyLock<Mutex<Pins>> = LazyLock::new(Default::default);
fn pins() -> std::sync::MutexGuard<'static, Pins> {
    PINS.lock().unwrap_or_else(|e| e.into_inner())
}
struct Lease((usize, String, u64));
impl Drop for Lease {
    fn drop(&mut self) {
        let mut map = pins();
        if let Some(n) = map.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.0);
            }
        }
    }
}
fn active(tx: &Transaction<'_>, name: &str) -> BTreeSet<u64> {
    let id = Arc::as_ptr(&tx.engine.state) as usize;
    pins()
        .range((id, name.to_string(), 0)..=(id, name.to_string(), u64::MAX))
        .map(|(k, _)| k.2)
        .collect()
}
fn persisted(t: &Transaction<'_>, name: &str) -> Result<Head> {
    let bytes = t
        .select_snapshot::<_, Vec<u8>>(name, HEAD)?
        .value()?
        .ok_or_else(|| invalid("IndexNotReady"))?;
    let h: Head = parse(&bytes)?;
    require(h.owner == OWNER, "IncompatibleFormat")?;
    h.schema.validate().map_err(|_| invalid(CORRUPT))?;
    require(
        h.depth <= 32
            && h.indexed <= h.revision
            && h.delta <= h.vectors
            && h.vectors <= h.count
            && h.lengths.len() == h.schema.fields.len(),
        CORRUPT,
    )?;
    Ok(h)
}
pub(super) fn head(t: &Transaction<'_>, name: &str) -> Result<Head> {
    t.require_owner()?;
    if let Some(d) = t.bm25.as_ref().and_then(|p| p.get(name)) {
        let mut h = d.base.clone();
        let rev = h.revision.checked_add(1).ok_or_else(|| invalid(CORRUPT))?;
        if d.docs.needs_overlay(CHUNK, CHUNK_BYTES) {
            h.overlay = Some(Arc::new(d.docs.overlay()));
        }
        let mut rows = d.docs.rows()?.peekable();
        while rows.peek().is_some() {
            apply(t, name, &mut h, chunk(&mut rows), rev, d.base.count == 0)?;
            if let Some(overlay) = h.overlay.as_mut() {
                let store = Arc::get_mut(overlay).ok_or_else(|| invalid(CORRUPT))?;
                for (k, v) in std::mem::take(&mut h.changes) {
                    store.put(k, v)?;
                }
            }
        }
        return Ok(h);
    }
    // Register before dereferencing any page. If a commit intervened
    // between root selection and registration, start with the newer root.
    loop {
        let mut h = persisted(t, name)?;
        let key = (
            Arc::as_ptr(&t.engine.state) as usize,
            name.to_owned(),
            h.revision,
        );
        *pins().entry(key.clone()).or_default() += 1;
        h.lease = Some(Arc::new(Lease(key)));
        let current = persisted(t, name)?;
        if current.revision == h.revision && current.root == h.root {
            return Ok(h);
        }
    }
}
fn save(t: &mut Transaction<'_>, name: &str, h: &Head) -> Result<()> {
    let mut bytes = serde_json::to_vec(h)?;
    bytes.resize(bytes.len().next_multiple_of(1024), b' ');
    t.insert(name, HEAD, bytes)?;
    Ok(())
}

pub(super) struct Record {
    pub key: Vec<u8>,
    pub data: Vec<u8>,
}
impl Record {
    pub fn id(&self) -> Result<u64> {
        number(&self.key[self.key.len().saturating_sub(8)..])
    }
    pub fn revision(&self) -> Result<u64> {
        number(self.data.get(..8).ok_or_else(|| invalid(CORRUPT))?)
    }
    pub fn document(&self) -> Result<Document> {
        let d: Document = parse(self.data.get(8..).ok_or_else(|| invalid(CORRUPT))?)?;
        require(
            self.key.len() == 9 && d.id >= 0 && self.id()? == d.id as u64,
            CORRUPT,
        )?;
        Ok(d)
    }
}
pub(super) struct Records<'a> {
    cursor: pages::Cursor<'a>,
    next: Option<(Vec<u8>, Vec<u8>)>,
    overlay: std::iter::Peekable<runs::Stream<'a>>,
}
impl Iterator for Records<'_> {
    type Item = Result<Record>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.next.is_none() {
                match self.cursor.advance() {
                    Ok(entry) => self.next = entry,
                    Err(e) => return Some(Err(e)),
                }
            }
            if matches!(self.overlay.peek(), Some(Err(_))) {
                return Some(Err(self.overlay.next().unwrap().unwrap_err()));
            }
            if let Some(Ok((k, _))) = self.overlay.peek()
                && self.next.as_ref().is_none_or(|(p, _)| k <= p)
            {
                if self.next.as_ref().is_some_and(|(p, _)| k == p) {
                    self.next = None;
                }
                let (key, data) = self.overlay.next().unwrap().unwrap();
                if data.is_empty() {
                    continue;
                }
                return Some(Ok(Record { key, data }));
            }
            return self.next.take().map(|(key, data)| Ok(Record { key, data }));
        }
    }
}
pub(super) fn records<'a>(
    tx: &'a Transaction<'a>,
    table: &'a str,
    prefix: &[u8],
    h: &'a Head,
) -> Result<Records<'a>> {
    let overlay: runs::Stream<'a> = if let Some(store) = &h.overlay {
        store.prefix(prefix)?
    } else {
        let from = prefix.to_vec();
        Box::new(
            h.changes
                .range(from.clone()..)
                .take_while(move |(k, _)| k.starts_with(&from))
                .map(|(k, v)| Ok((k.clone(), v.clone()))),
        )
    };
    Ok(Records {
        cursor: pages::Cursor::new(tx, table, h, prefix)?,
        next: None,
        overlay: overlay.peekable(),
    })
}
fn latest(t: &Transaction<'_>, name: &str, key: &[u8], h: &Head) -> Result<Option<Record>> {
    Ok(pages::get(t, name, h, key)?.map(|data| Record {
        key: key.to_vec(),
        data,
    }))
}
pub(super) fn get_doc(
    t: &Transaction<'_>,
    name: &str,
    id: i64,
    h: &Head,
) -> Result<Option<(u64, Document)>> {
    latest(t, name, &suffix(&[DOC], id as u64), h)?
        .map(|r| Ok((r.revision()?, r.document()?)))
        .transpose()
}
pub(super) fn df(t: &Transaction<'_>, name: &str, word: &str, h: &Head) -> Result<u64> {
    pages::get(t, name, h, &term(DF, word))?.map_or(Ok(0), |d| number(&d))
}
pub(super) type Posting = Vec<u32>;
pub(super) type Block = BTreeMap<i64, Posting>;
pub(super) fn unpack(record: &Record, n: usize) -> Result<Block> {
    let width = 1 + 4 * n;
    require(
        record.data.len().is_multiple_of(width) && record.data.len() / width <= WIDTH as usize,
        CORRUPT,
    )?;
    let bucket = record.id()?;
    require(bucket <= i64::MAX as u64 / WIDTH, CORRUPT)?;
    let mut map = Block::new();
    for row in record.data.chunks_exact(width) {
        require((row[0] as u64) < WIDTH, CORRUPT)?;
        let id = (bucket * WIDTH + row[0] as u64) as i64;
        let values = row[1..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| u32::from_be_bytes(*x))
            .collect();
        require(map.insert(id, values).is_none(), CORRUPT)?;
    }
    Ok(map)
}
fn pack(block: &Block) -> Vec<u8> {
    let mut bytes = vec![];
    for (id, tf) in block {
        bytes.push((*id as u64 % WIDTH) as u8);
        for n in tf {
            bytes.extend(n.to_be_bytes());
        }
    }
    bytes
}
pub(super) fn frequencies(s: &Definition, d: &Document) -> BTreeMap<String, Posting> {
    let mut map = BTreeMap::new();
    for (i, f) in s.fields.iter().enumerate() {
        if let Some(ts) = d.fields.get(&f.name) {
            for word in ts {
                map.entry(word.clone())
                    .or_insert_with(|| vec![0; s.fields.len()])[i] += 1;
            }
        }
    }
    map
}
pub(super) fn lengths(t: &Transaction<'_>, name: &str, h: &Head, bucket: u64) -> Result<Vec<u8>> {
    let size = WIDTH as usize * h.lengths.len() * 4;
    let bytes =
        pages::get(t, name, h, &suffix(&[LENGTH], bucket))?.unwrap_or_else(|| vec![0; size]);
    require(bytes.len() == size, CORRUPT)?;
    Ok(bytes)
}
fn set_lengths(data: &mut [u8], s: &Definition, id: i64, doc: Option<&Document>) {
    let pos = (id as usize % 128) * s.fields.len();
    for (i, f) in s.fields.iter().enumerate() {
        let n = doc
            .and_then(|d| d.fields.get(&f.name))
            .map_or(0, |ts| ts.len() as u32);
        data[(pos + i) * 4..][..4].copy_from_slice(&n.to_be_bytes());
    }
}
pub(super) fn suffix(prefix: &[u8], n: u64) -> Vec<u8> {
    let mut k = Vec::with_capacity(prefix.len() + 8);
    k.extend_from_slice(prefix);
    k.extend_from_slice(&n.to_be_bytes());
    k
}
pub(super) fn term(tag: u8, t: &str) -> Vec<u8> {
    let mut k = vec![tag];
    k.extend_from_slice(&(t.len() as u16).to_be_bytes());
    k.extend_from_slice(t.as_bytes());
    k
}
fn number(b: &[u8]) -> Result<u64> {
    Ok(u64::from_be_bytes(
        b.try_into().map_err(|_| invalid(CORRUPT))?,
    ))
}
fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| invalid(CORRUPT))
}
fn adjust(value: &mut u64, old: u64, new: u64) -> Result<()> {
    *value = value
        .checked_sub(old)
        .and_then(|v| v.checked_add(new))
        .ok_or_else(|| invalid(CORRUPT))?;
    Ok(())
}

// The same 128-ID ranges as the postings. Presence is distinct from "".
fn facet(field: &str, value: Option<&Value>, bucket: u64) -> Result<Vec<u8>> {
    let text = match value {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    };
    require(field.len() + text.len() <= 65513, INVALID)?;
    let mut key = term(FACET, field);
    key.extend(term(value.is_some() as u8, &text));
    Ok(suffix(&key, bucket))
}
fn facets(d: &Document) -> Result<BTreeSet<Vec<u8>>> {
    let mut keys = BTreeSet::new();
    for (field, v) in &d.meta {
        for value in [None, Some(v)] {
            keys.insert(facet(field, value, d.id as u64 / WIDTH)?);
        }
    }
    Ok(keys)
}
fn mask(tx: &Transaction<'_>, table: &str, key: &[u8], rev: &Head) -> Result<u128> {
    let Some(row) = latest(tx, table, key, rev)? else {
        return Ok(0);
    };
    Ok(u128::from_le_bytes(
        row.data.try_into().map_err(|_| invalid(CORRUPT))?,
    ))
}
pub(super) fn allowed(
    tx: &Transaction<'_>,
    table: &str,
    rev: &Head,
    f: &Filter,
    bucket: u64,
) -> Result<u128> {
    let get = |k: &str, v: Option<&Value>| mask(tx, table, &facet(k, v, bucket)?, rev);
    let mut bits = u128::MAX;
    for k in &f.exists {
        bits &= get(k, None)?;
    }
    for (k, v) in &f.eq {
        bits &= get(k, Some(v))?;
    }
    for (k, vs) in &f.one_of {
        let mut union = 0;
        for v in vs {
            union |= get(k, Some(v))?;
        }
        bits &= union;
    }
    Ok(bits)
}

// Ordered records from a private transaction or a validated background batch.
// A synchronous edit also cancels a queued replacement for that ID, even
// when the indexed document itself did not change.
fn apply(
    tx: &Transaction<'_>,
    table: &str,
    h: &mut Head,
    rows: impl Iterator<Item = Result<runs::Entry>>,
    rev: u64,
    fresh: bool,
) -> Result<bool> {
    let mut wake = false;
    let had_queue = h.pending != 0;
    let mut blocks = BTreeMap::new();
    let mut counts = BTreeMap::new();
    let mut masks = BTreeMap::new();
    let mut values = Vec::new();
    let empty = h.count == 0;
    let mut sizes = BTreeMap::new();
    for row in rows {
        let (key, mut raw) = row?;
        let id = number(&key)?;
        require(id <= i64::MAX as u64 && !raw.is_empty(), CORRUPT)?;
        let id = id as i64;
        if had_queue || raw[0] == LATER {
            let k = suffix(&[QUEUED], id as u64);
            let existed =
                raw[0] == CONSUME || (had_queue && pages::get(tx, table, h, &k)?.is_some());
            if raw[0] == LATER {
                wake = true;
                adjust(&mut h.pending, existed as u64, 1)?;
                values.push((k, raw));
                continue;
            }
            if existed {
                adjust(&mut h.pending, 1, 0)?;
                values.push((k, vec![]));
            }
        }
        let doc = if raw.len() == 1 {
            None
        } else {
            Some(parse::<Document>(&raw[1..])?)
        };
        let new = doc.as_ref();
        // The sorted stream has only one record per ID, including across chunks.
        let prior = if fresh || empty {
            None
        } else {
            get_doc(tx, table, id, h)?
        };
        let old = prior.as_ref().map(|(_, d)| d);
        if old == new {
            continue;
        }
        let removed = old.map(facets).transpose()?.unwrap_or_default();
        let added = new.map(facets).transpose()?.unwrap_or_default();
        let bit = 1u128 << (id as u64 % WIDTH);
        for k in removed.symmetric_difference(&added) {
            let m = match masks.entry(k.clone()) {
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert(if empty { 0 } else { mask(tx, table, k, h)? })
                }
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            };
            require((*m & bit != 0) == removed.contains(k), CORRUPT)?;
            *m ^= bit;
        }
        let old_rev = prior.as_ref().map_or(0, |(r, _)| *r);
        let old_vector = old.and_then(|d| d.vector.as_ref());
        let next_vector = new.and_then(|d| d.vector.as_ref());
        let vector_rev = if old_vector == next_vector {
            old_rev
        } else {
            rev
        };
        adjust(
            &mut h.vectors,
            old_vector.is_some() as u64,
            next_vector.is_some() as u64,
        )?;
        if h.graph.is_some() {
            let was = old_vector.is_some() && old_rev > h.indexed;
            let now = next_vector.is_some() && vector_rev > h.indexed;
            if was != now {
                adjust(&mut h.delta, was as u64, now as u64)?;
                values.push((
                    suffix(&[DELTA], id as u64),
                    if now { vec![1] } else { vec![] },
                ));
            }
        }
        let bucket = id as u64 / WIDTH;
        if let std::collections::btree_map::Entry::Vacant(e) = sizes.entry(bucket) {
            e.insert(lengths(tx, table, h, bucket)?);
        }
        set_lengths(sizes.get_mut(&bucket).unwrap(), &h.schema, id, new);
        adjust(&mut h.count, old.is_some() as u64, new.is_some() as u64)?;
        for (i, f) in h.schema.fields.iter().enumerate() {
            let len = |d: Option<&Document>| {
                d.and_then(|d| d.fields.get(&f.name))
                    .map_or(0, |t| t.len() as u64)
            };
            adjust(&mut h.lengths[i], len(old), len(new))?;
        }
        let before = old.map(|d| frequencies(&h.schema, d)).unwrap_or_default();
        let after = new.map(|d| frequencies(&h.schema, d)).unwrap_or_default();
        for word in before
            .keys()
            .chain(after.keys().filter(|w| !before.contains_key(*w)))
        {
            if before.get(word) == after.get(word) {
                continue;
            }
            let key = suffix(&term(POST, word), id as u64 / WIDTH);
            if !blocks.contains_key(&key) {
                let block = if empty {
                    None
                } else {
                    latest(tx, table, &key, h)?
                }
                .map(|r| unpack(&r, h.lengths.len()))
                .transpose()?
                .unwrap_or_default();
                blocks.insert(key.clone(), block);
            }
            let block = blocks.get_mut(&key).unwrap();
            require(block.get(&id) == before.get(word), CORRUPT)?;
            if before.contains_key(word) != after.contains_key(word) {
                if !counts.contains_key(word) {
                    counts.insert(
                        word.clone(),
                        if empty { 0 } else { df(tx, table, word, h)? },
                    );
                }
                adjust(
                    counts.get_mut(word).unwrap(),
                    before.contains_key(word) as u64,
                    after.contains_key(word) as u64,
                )?;
            }
            if let Some(v) = after.get(word) {
                block.insert(id, v.clone());
            } else {
                block.remove(&id);
            }
        }
        values.push((
            suffix(&[DOC], id as u64),
            match new {
                Some(_) => {
                    raw.splice(..1, vector_rev.to_be_bytes());
                    raw
                }
                None => vec![],
            },
        ));
    }
    if values.is_empty() {
        return Ok(false);
    }
    for (bucket, bytes) in sizes {
        let key = suffix(&[LENGTH], bucket);
        let data = if bytes.iter().all(|b| *b == 0) {
            vec![]
        } else {
            bytes
        };
        if pages::get(tx, table, h, &key)?.unwrap_or_default() != data {
            values.push((key, data));
        }
    }
    for (key, value) in values
        .into_iter()
        .chain(masks.into_iter().map(|(k, m)| {
            (
                k,
                if m == 0 {
                    vec![]
                } else {
                    m.to_le_bytes().to_vec()
                },
            )
        }))
        .chain(blocks.into_iter().map(|(k, v)| (k, pack(&v))))
        .chain(counts.into_iter().map(|(t, n)| {
            (
                term(DF, &t),
                if n == 0 {
                    vec![]
                } else {
                    n.to_be_bytes().to_vec()
                },
            )
        }))
    {
        h.changes.insert(key, value);
    }
    h.revision = rev;
    Ok(wake)
}

pub(crate) struct Draft {
    base: Head,
    create: bool,
    docs: runs::Runs,
    rebuild: bool,
    graph: Option<String>,
}
pub(crate) type Pending = BTreeMap<String, Draft>;
impl Transaction<'_> {
    pub(crate) fn require_bm25_idle(&self, name: &str) -> Result<()> {
        if self.bm25.as_ref().is_some_and(|pending| {
            pending.contains_key(name) || pending.values().any(|d| d.graph.as_deref() == Some(name))
        }) {
            return Err(crate::utils::FieldError::InvalidOperation.into());
        }
        Ok(())
    }
    fn bm_draft(&mut self, table: &str, create: Option<&Definition>) -> Result<&mut Draft> {
        self.require_owner()?;
        self.ensure_active()?;
        if self.bm25.as_ref().is_none_or(|m| !m.contains_key(table)) {
            self.reserve_bm25(table)?;
            let empty = self.count(table)? == 0;
            let base = if empty {
                let schema = create.ok_or_else(|| invalid("IndexNotReady"))?;
                Head {
                    owner: OWNER.into(),
                    schema: schema.clone(),
                    revision: 0,
                    count: 0,
                    lengths: vec![0; schema.fields.len()],
                    graph: None,
                    indexed: 0,
                    vectors: 0,
                    delta: 0,
                    pending: 0,
                    root: None,
                    depth: 0,
                    free: [0; pages::CLASSES],
                    changes: Default::default(),
                    overlay: None,
                    lease: None,
                }
            } else {
                persisted(self, table).map_err(|e| {
                    if e.to_string() == "IndexNotReady" {
                        invalid("IncompatibleFormat")
                    } else {
                        e
                    }
                })?
            };
            let docs = runs::Runs::new(self, table)?;
            self.bm25.get_or_insert_with(Default::default).insert(
                table.into(),
                Draft {
                    base,
                    create: empty,
                    docs,
                    graph: None,
                    rebuild: false,
                },
            );
        }
        let d = self.bm25.as_mut().unwrap().get_mut(table).unwrap();
        require(create.is_none_or(|s| *s == d.base.schema), "SchemaMismatch")?;
        Ok(d)
    }
    /// Initialize once per index and commit. A matching call on reopen validates
    /// the profile without resetting the documents or revision. Ordinary inserts
    /// use the stored definition. A different definition returns SchemaMismatch.
    pub fn text_bm25_create(&mut self, table: &str, schema: &Definition) -> Result<()> {
        schema.validate()?;
        self.bm_draft(table, Some(schema))?;
        Ok(())
    }
    pub fn text_bm25_insert(&mut self, table: &str, doc: Document) -> Result<()> {
        self.text_bm25_insert_batch(table, [doc])
    }
    /// Validate now, publish the search changes on the engine's background worker.
    pub fn text_bm25_insert_deferred(&mut self, table: &str, doc: Document) -> Result<()> {
        self.text_bm25_insert_batch_deferred(table, [doc])
    }
    pub fn text_bm25_insert_batch(
        &mut self,
        table: &str,
        docs: impl IntoIterator<Item = Document>,
    ) -> Result<()> {
        self.stage_bm25(table, docs, NOW)
    }
    pub fn text_bm25_insert_batch_deferred(
        &mut self,
        table: &str,
        docs: impl IntoIterator<Item = Document>,
    ) -> Result<()> {
        self.stage_bm25(table, docs, LATER)
    }
    fn stage_bm25(
        &mut self,
        table: &str,
        docs: impl IntoIterator<Item = Document>,
        mode: u8,
    ) -> Result<()> {
        let d = self.bm_draft(table, None)?;
        let mut batch = d.docs.empty_like();
        for doc in docs {
            let doc = d.base.schema.prepare(doc)?;
            for (name, v) in &doc.meta {
                facet(name, Some(v), 0)?;
            }
            let mut raw = vec![mode];
            serde_json::to_writer(&mut raw, &doc)?;
            batch.put(doc.id.to_be_bytes().to_vec(), raw)?;
        }
        d.docs.append(batch)
    }
    pub fn text_bm25_remove(&mut self, table: &str, id: i64) -> Result<()> {
        self.text_bm25_remove_batch(table, &[id])
    }
    pub fn text_bm25_remove_deferred(&mut self, table: &str, id: i64) -> Result<()> {
        self.text_bm25_remove_batch_deferred(table, &[id])
    }
    pub fn text_bm25_remove_batch(&mut self, table: &str, ids: &[i64]) -> Result<()> {
        self.stage_bm25_deletes(table, ids, NOW)
    }
    pub fn text_bm25_remove_batch_deferred(&mut self, table: &str, ids: &[i64]) -> Result<()> {
        self.stage_bm25_deletes(table, ids, LATER)
    }
    fn stage_bm25_deletes(&mut self, table: &str, ids: &[i64], mode: u8) -> Result<()> {
        require(ids.iter().all(|i| *i >= 0), INVALID)?;
        let d = self.bm_draft(table, None)?;
        let mut batch = d.docs.empty_like();
        for id in ids {
            batch.put(id.to_be_bytes().to_vec(), vec![mode])?;
        }
        d.docs.append(batch)
    }
    /// Number of distinct document IDs still awaiting indexing.
    pub fn text_bm25_pending(&self, table: &str) -> Result<u64> {
        Ok(head(self, table)?.pending)
    }

    pub(crate) fn apply_bm25_queue(&mut self, table: &str) -> Result<bool> {
        self.bm_draft(table, None)?;
        let d = &self.bm25.as_ref().unwrap()[table];
        let mut docs = d.docs.empty_like();
        let mut count = 0;
        let mut bytes = 0;
        let mut schema = d.base.schema.clone();
        schema.analyzer = Analyzer::PretokenizedV1;
        for row in records(self, table, &[QUEUED], &d.base)? {
            let mut row = row?;
            check_queued(&row, &schema)?;
            row.data[0] = CONSUME;
            bytes += row.data.len();
            docs.put(row.key[1..].to_vec(), row.data)?;
            count += 1;
            if count == CHUNK as u64 || bytes >= CHUNK_BYTES {
                break;
            }
        }
        require(
            count <= d.base.pending && (count > 0 || d.base.pending == 0),
            CORRUPT,
        )?;
        let more = count < d.base.pending;
        self.bm_draft(table, None)?.docs = docs;
        Ok(more)
    }
    pub fn text_bm25_stats(&self, table: &str) -> Result<Stats> {
        let h = head(self, table)?;
        let mut df = BTreeMap::new();
        for row in records(self, table, &[DF], &h)? {
            let r = row?;
            let word = std::str::from_utf8(r.key.get(3..).ok_or_else(|| invalid(CORRUPT))?)
                .map_err(|_| invalid(CORRUPT))?;
            require(valid_term(word) && r.key == term(DF, word), CORRUPT)?;
            df.insert(word.into(), number(&r.data)?);
        }
        Ok(Stats {
            revision: h.revision,
            count: h.count,
            lengths: h.lengths,
            df,
        })
    }
    pub fn text_bm25_rebuild(&mut self, table: &str, graph: Option<&str>) -> Result<()> {
        let d = self.bm_draft(table, None)?;
        if let Some(name) = graph {
            require(
                name != table && !name.is_empty() && d.base.schema.dimension > 0,
                INVALID,
            )?;
            self.reserve_bm25(name)?;
            require(
                self.count(name)? == 0 && !self.bm25.as_ref().unwrap().contains_key(name),
                "SchemaMismatch",
            )?;
        }
        let d = self.bm_draft(table, None)?;
        d.rebuild = true;
        if let Some(name) = graph {
            d.graph = Some(name.into());
        }
        Ok(())
    }
    pub fn text_bm25_compact(&mut self, table: &str) -> Result<usize> {
        self.reserve_bm25(table)?;
        let h = persisted(self, table)?;
        pages::compact(self, table, &h, &active(self, table))
    }
    pub fn text_bm25_verify(&self, table: &str) -> Result<Stats> {
        Ok(self.verify_bm25(table, true)?.0)
    }
    /// Perform the same full check without retaining the vocabulary in the result.
    pub fn text_bm25_verify_summary(&self, table: &str) -> Result<Verification> {
        let (s, terms) = self.verify_bm25(table, false)?;
        Ok(Verification {
            revision: s.revision,
            count: s.count,
            lengths: s.lengths,
            terms,
        })
    }
    fn verify_bm25(&self, table: &str, full: bool) -> Result<(Stats, u64)> {
        let h = head(self, table)?;
        pages::verify(self, table, &h)?;
        let result = reconstruct(self, table, &h, full, None, false)?;
        require(
            result.0.count == h.count && result.0.lengths == h.lengths,
            CORRUPT,
        )?;
        if let Some(name) = &h.graph {
            require(self.count(name)? > 0, CORRUPT)?;
        }
        Ok(result)
    }
}

// Compare independent byte-ordered streams. A missing, extra or unequal
// record is a hard verification failure or exactly one repair operation.
fn compare(
    actual: impl Iterator<Item = Result<Record>>,
    expected: impl Iterator<Item = Result<runs::Entry>>,
    repairs: &mut Option<&mut runs::Runs>,
) -> Result<()> {
    let mut actual = actual;
    let mut current = actual.next().transpose()?;
    let mut difference = |k, v| {
        repairs
            .as_deref_mut()
            .ok_or_else(|| invalid(CORRUPT))?
            .put(k, v)
    };
    for entry in expected {
        let (k, v) = entry?;
        while current.as_ref().is_some_and(|r| r.key < k) {
            difference(current.take().unwrap().key, vec![])?;
            current = actual.next().transpose()?;
        }
        if current.as_ref().is_some_and(|r| r.key == k) {
            if current.take().unwrap().data != v {
                difference(k, v)?;
            }
            current = actual.next().transpose()?;
        } else {
            difference(k, v)?;
        }
    }
    while let Some(row) = current {
        difference(row.key, vec![])?;
        current = actual.next().transpose()?;
    }
    Ok(())
}

fn reconstruct(
    t: &Transaction<'_>,
    name: &str,
    h: &Head,
    full: bool,
    mut repairs: Option<&mut runs::Runs>,
    replace_graph: bool,
) -> Result<(Stats, u64)> {
    let mut stats = Stats {
        revision: h.revision,
        count: 0,
        lengths: vec![0; h.lengths.len()],
        df: BTreeMap::new(),
    };
    let mut expected = runs::Runs::new(t, name)?;
    let mut stored = h.schema.clone();
    stored.analyzer = Analyzer::PretokenizedV1;
    let (mut vectors, mut delta) = (0, 0);
    let mut bucket_rows = pages::Changes::new();
    let mut current = None;
    let flush = |rows: &mut pages::Changes, expected: &mut runs::Runs| -> Result<()> {
        for (k, v) in std::mem::take(rows) {
            if k[0] != LENGTH || v.iter().any(|b| *b != 0) {
                expected.put(k, v)?;
            }
        }
        Ok(())
    };
    for row in records(t, name, &[DOC], h)? {
        let r = row?;
        let d = stored
            .prepare(r.document()?)
            .map_err(|_| invalid(CORRUPT))?;
        let bucket = d.id as u64 / WIDTH;
        if current != Some(bucket) {
            require(current.is_none_or(|b| b < bucket), CORRUPT)?;
            flush(&mut bucket_rows, &mut expected)?;
            current = Some(bucket);
        }
        if d.vector.is_some() {
            vectors += 1;
            if h.graph.is_some() && r.revision()? > h.indexed {
                delta += 1;
                if !replace_graph {
                    expected.put(suffix(&[DELTA], d.id as u64), vec![1])?;
                }
            }
        }
        for key in facets(&d)? {
            let bytes = bucket_rows.entry(key).or_insert_with(|| vec![0; 16]);
            let bit = d.id as usize % 128;
            bytes[bit / 8] |= 1 << (bit % 8);
        }
        let lens = bucket_rows
            .entry(suffix(&[LENGTH], bucket))
            .or_insert_with(|| vec![0; 512 * h.lengths.len()]);
        set_lengths(lens, &stored, d.id, Some(&d));
        stats.count += 1;
        for (i, f) in stored.fields.iter().enumerate() {
            stats.lengths[i] = stats.lengths[i]
                .checked_add(d.fields.get(&f.name).map_or(0, |t| t.len() as u64))
                .ok_or_else(|| invalid(CORRUPT))?;
        }
        for (word, posting) in frequencies(&stored, &d) {
            let bytes = bucket_rows
                .entry(suffix(&term(POST, &word), bucket))
                .or_default();
            bytes.push((d.id as u64 % WIDTH) as u8);
            for tf in posting {
                bytes.extend(tf.to_be_bytes());
            }
        }
    }
    flush(&mut bucket_rows, &mut expected)?;
    require(h.vectors == vectors && h.delta == delta, CORRUPT)?;
    let mut queued = 0;
    for row in records(t, name, &[QUEUED], h)? {
        check_queued(&row?, &stored)?;
        queued += 1;
    }
    require(queued == h.pending, CORRUPT)?;

    // POST keys are term-length + term + bucket. Count IDs while streaming
    // packed blocks, retaining at most one term except for the full API.
    let mut dfs = expected.empty_like();
    let mut last = Vec::new();
    let mut count = 0u64;
    let mut terms = 0;
    let mut emit = |mut key: Vec<u8>, n: u64| -> Result<()> {
        if key.is_empty() {
            return Ok(());
        }
        if full {
            let word = std::str::from_utf8(&key[3..]).map_err(|_| invalid(CORRUPT))?;
            stats.df.insert(word.to_owned(), n);
        }
        terms += 1;
        key[0] = DF;
        dfs.put(key, n.to_be_bytes().to_vec())
    };
    let derived = expected.rows()?.map(|entry| {
        let (k, v) = entry?;
        if k[0] == POST {
            let prefix = &k[..k.len() - 8];
            if prefix != last {
                emit(std::mem::replace(&mut last, prefix.to_vec()), count)?;
                count = 0;
            }
            count += (v.len() / (1 + 4 * h.lengths.len())) as u64;
        }
        Ok((k, v))
    });
    let actual = records(t, name, &[POST], h)?
        .chain(records(t, name, &[DELTA], h)?)
        .chain(records(t, name, &[FACET], h)?)
        .chain(records(t, name, &[LENGTH], h)?);
    compare(actual, derived, &mut repairs)?;
    emit(last, count)?;
    compare(records(t, name, &[DF], h)?, dfs.rows()?, &mut repairs)?;
    Ok((stats, terms))
}
fn chunk(
    rows: &mut impl Iterator<Item = Result<runs::Entry>>,
) -> impl Iterator<Item = Result<runs::Entry>> {
    let mut bytes = 0;
    std::iter::from_fn(move || {
        if bytes >= CHUNK_BYTES {
            return None;
        }
        let row = rows.next()?;
        if let Ok((_, v)) = &row {
            bytes += v.len();
        }
        Some(row)
    })
    .take(CHUNK)
}
fn publish_part(t: &mut Transaction<'_>, table: &str, h: &mut Head, base: u64) -> Result<()> {
    let mut pins = active(t, table);
    // A reader may still acquire the old head until the transaction commits.
    pins.insert(base);
    pages::publish(t, table, h, pins)
}

fn check_queued(row: &Record, schema: &Definition) -> Result<()> {
    require(
        row.key.len() == 9 && row.id()? <= i64::MAX as u64 && row.data.first() == Some(&LATER),
        CORRUPT,
    )?;
    if row.data.len() > 1 {
        let doc: Document = parse(&row.data[1..])?;
        require(doc.id >= 0 && doc.id as u64 == row.id()?, CORRUPT)?;
        schema.prepare(doc).map_err(|_| invalid(CORRUPT))?;
    }
    Ok(())
}

pub(crate) fn prepare(
    t: &mut Transaction<'_>,
    pending: Pending,
    tasks: &mut Vec<String>,
) -> Result<()> {
    for (table, draft) in &pending {
        let mut h = draft.base.clone();
        let mut rows = draft.docs.rows()?.peekable();
        let mut wake = false;
        while rows.peek().is_some() {
            let rev = draft
                .base
                .revision
                .checked_add(1)
                .ok_or_else(|| invalid(CORRUPT))?;
            wake |= apply(
                t,
                table,
                &mut h,
                chunk(&mut rows),
                rev,
                draft.base.count == 0,
            )?;
            if rows.peek().is_some() || draft.rebuild {
                publish_part(t, table, &mut h, draft.base.revision)?;
            }
        }
        if wake {
            tasks.push(table.clone());
        }
        if draft.rebuild {
            let mut repairs = draft.docs.empty_like();
            let (stats, _) = reconstruct(
                t,
                table,
                &h,
                false,
                Some(&mut repairs),
                draft.graph.is_some(),
            )?;
            h.count = stats.count;
            h.lengths = stats.lengths;
            if h.revision == draft.base.revision {
                h.revision = h.revision.checked_add(1).ok_or_else(|| invalid(CORRUPT))?;
            }
            let mut bytes = 0;
            for row in repairs.rows()? {
                let (k, v) = row?;
                bytes += k.len() + v.len();
                h.changes.insert(k, v);
                if h.changes.len() >= CHUNK || bytes >= CHUNK_BYTES {
                    publish_part(t, table, &mut h, draft.base.revision)?;
                    bytes = 0;
                }
            }
            if let Some(graph) = &draft.graph {
                require(
                    !pending.contains_key(graph) && t.count(graph)? == 0,
                    "SchemaMismatch",
                )?;
                // The document edits were flushed above. Repairs only change
                // derived keys. Bound vector input independently of graph state.
                let mut start = 0;
                let mut inserted = 0;
                loop {
                    let mut cursor = pages::Cursor::new(t, table, &h, &[DOC])?;
                    cursor.start_at(start);
                    let mut items = vec![];
                    while let Some((key, data)) = cursor.advance()? {
                        let doc = Record { key, data }.document()?;
                        if let Some(v) = doc.vector {
                            items.push((doc.id, v));
                            if items.len() == 1000 {
                                start = doc.id as u64 + 1;
                                break;
                            }
                        }
                    }
                    if !items.is_empty() {
                        t.vectors_insert(graph, &items)?;
                        inserted += items.len() as u64;
                    }
                    if items.len() < 1000 {
                        break;
                    }
                }
                require(inserted == h.vectors, CORRUPT)?;
                h.graph = (inserted != 0).then(|| graph.clone());
                h.delta = 0;
                h.indexed = h.revision;
            }
        }
        if draft.create || h.revision != draft.base.revision {
            publish_part(t, table, &mut h, draft.base.revision)?;
            save(t, table, &h)?;
        }
    }
    Ok(())
}
