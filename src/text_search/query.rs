//! Logical search blocks and DBreeze's mapping from external bounds to WABI bits.
mod net8;
use super::{TextHits, bitmap, reference};
use crate::{NestedRead, Result, Scan, Transaction, check, invalid};
pub use net8::{Net8TextBlock, Net8TextSearchTable};
use std::collections::{BTreeMap, btree_map::Entry};

#[derive(Debug, Clone, Copy)]
enum Op {
    And,
    Or,
    Xor,
    Exclude,
}
impl Op {
    fn apply(self, left: &mut Vec<u8>, right: &[u8]) {
        match self {
            Self::And => left.truncate(right.len()),
            Self::Or | Self::Xor => left.resize(left.len().max(right.len()), 0),
            Self::Exclude => {}
        }
        for (a, &b) in left.iter_mut().zip(right) {
            match self {
                Self::And => *a &= b,
                Self::Or => *a |= b,
                Self::Xor => *a ^= b,
                Self::Exclude => *a &= !b,
            }
        }
        while left.last() == Some(&0) {
            left.pop();
        }
    }
}

// .NET combines duplicate terms before UTF-8 conversion. A malformed
// prefix and a literal U+FFFD exact term can share one on-disk key but
// both must still participate in the AND/OR evaluation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Term {
    Text(String),
    Units(Vec<u16>),
}
impl Term {
    fn lowercase(&self, casing: crate::TextCasing) -> Self {
        match self {
            Self::Text(s) => Self::Text(casing.lowercase(s)),
            Self::Units(u) => Self::Units(casing.lowercase_utf16(u)),
        }
    }
    fn storage_key(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Units(u) => String::from_utf16_lossy(&u),
        }
    }
}

#[derive(Debug, Clone)]
enum Step {
    Words { terms: Vec<(Term, bool)>, any: bool },
    Combine(Op),
}

/// A table-independent expression. The table is bound once at evaluation,
/// so a single expression cannot mix internal document IDs from different tables.
#[derive(Debug, Clone)]
pub struct TextBlock {
    steps: Vec<Step>,
    ignored: bool,
}

impl TextBlock {
    pub fn block(contains: &str, exact: &str, all: bool) -> Self {
        Self::from_words(contains.split(' '), exact.split(' '), all)
    }
    /// UTF-16 form of BlockAnd (all=true) and BlockOr (all=false).
    /// Word lookup uses the UTF-8 replacement fallback of the storage key.
    pub fn block_utf16(contains: &[u16], exact: &[u16], all: bool) -> Self {
        Self::from_words_utf16(contains.split(|&v| v == 32), exact.split(|&v| v == 32), all)
    }
    /// UTF-16 counterpart to the IEnumerable overloads of BlockAnd/BlockOr.
    pub fn from_words_utf16<A: AsRef<[u16]>, B: AsRef<[u16]>>(
        contains: impl IntoIterator<Item = A>,
        exact: impl IntoIterator<Item = B>,
        all: bool,
    ) -> Self {
        fn make(word: &[u16], prefix: bool) -> Option<(Term, bool)> {
            if word.len() < 3 || word.contains(&32) {
                return None;
            }
            // Trim only for the length check. Preserve the actual word,
            // including tabs and any unmatched UTF-16 code units.
            let blank = |&v: &u16| char::from_u32(u32::from(v)).is_some_and(char::is_whitespace);
            let start = word.iter().position(|v| !blank(v))?;
            let end = word.iter().rposition(|v| !blank(v))?;
            (end + 1 - start >= 3).then(|| (Term::Units(word.to_vec()), prefix))
        }
        let terms = exact
            .into_iter()
            .filter_map(|s| make(s.as_ref(), false))
            .chain(contains.into_iter().filter_map(|s| make(s.as_ref(), true)))
            .collect();
        Self {
            steps: vec![Step::Words { terms, any: !all }],
            ignored: false,
        }
    }
    pub fn block_and(contains: &str, exact: &str) -> Self {
        Self::block(contains, exact, true)
    }
    pub fn block_or(contains: &str, exact: &str) -> Self {
        Self::block(contains, exact, false)
    }
    pub fn from_words<A, B>(
        contains: impl IntoIterator<Item = A>,
        exact: impl IntoIterator<Item = B>,
        all: bool,
    ) -> Self
    where
        A: AsRef<str>,
        B: AsRef<str>,
    {
        let mut terms = Vec::new();
        let mut add = |word: &str, prefix| {
            if !word.contains(' ') && word.trim().encode_utf16().count() >= 3 {
                terms.push((Term::Text(word.to_owned()), prefix));
            }
        };
        for s in exact {
            add(s.as_ref(), false);
        }
        for s in contains {
            add(s.as_ref(), true);
        }
        Self {
            steps: vec![Step::Words { terms, any: !all }],
            ignored: false,
        }
    }
    pub fn ignore_if_empty(mut self) -> Self {
        self.ignored = matches!(&self.steps[..],[Step::Words{terms,..}] if terms.is_empty());
        self
    }
    fn join(mut self, mut other: Self, op: Op) -> Self {
        if other.ignored {
            return self;
        }
        if self.ignored {
            return other;
        }
        self.steps.append(&mut other.steps);
        self.steps.push(Step::Combine(op));
        self
    }
    pub fn and(self, other: Self) -> Self {
        self.join(other, Op::And)
    }
    pub fn or(self, other: Self) -> Self {
        self.join(other, Op::Or)
    }
    pub fn xor(self, other: Self) -> Self {
        self.join(other, Op::Xor)
    }
    pub fn exclude(self, other: Self) -> Self {
        self.join(other, Op::Exclude)
    }
}

pub struct TextSearchTable<'a, 'engine> {
    tx: &'a Transaction<'engine>,
    table: String,
    pub descending: bool,
    pub external_document_id_start: Option<Vec<u8>>,
    pub external_document_id_stop: Option<Vec<u8>>,
    pub noisy_quantity: i32,
    pub search_criteria_is_noisy: bool,
}

impl<'engine> Transaction<'engine> {
    pub fn text_search_table(&self, name: &str) -> Result<TextSearchTable<'_, 'engine>> {
        TextSearchTable::new(self, name)
    }
}

// WABI bit positions follow insertion order. The external keys need not
// follow it, even when both endpoint keys are present.
#[derive(Clone, Copy)]
struct DocumentRange<'a> {
    lower: Option<&'a [u8]>,
    upper: Option<&'a [u8]>,
}

fn document_bounds<'a>(
    start: Option<&'a [u8]>,
    stop: Option<&'a [u8]>,
    descending: bool,
) -> DocumentRange<'a> {
    let (lower, upper) = if descending {
        (stop, start)
    } else {
        (start, stop)
    };
    DocumentRange { lower, upper }
}

impl DocumentRange<'_> {
    fn contains(self, id: &[u8]) -> bool {
        self.lower.is_none_or(|lo| id >= lo) && self.upper.is_none_or(|hi| id <= hi)
    }

    // A small external interval on a dense bitmap is cheaper to scan than
    // thousands of primary lookups. Keep the temporary map bounded, and
    // discard it if the interval turns out to be wide.
    fn narrow(
        self,
        tx: &Transaction<'_>,
        name: &str,
        bits: &[u8],
    ) -> Result<Option<BTreeMap<i32, Vec<u8>>>> {
        if self.lower.is_none() && self.upper.is_none() {
            return Ok(None);
        }
        if self.lower.zip(self.upper).is_some_and(|(lo, hi)| lo > hi) {
            return Ok(Some(BTreeMap::new()));
        }
        let mut count = 0usize;
        for byte in bits {
            count += byte.count_ones() as usize;
            if count >= 16384 {
                break;
            }
        }
        if count < 32 {
            return Ok(None);
        }
        let mut scan = Scan::default();
        if let Some(lo) = self.lower {
            scan = scan.start(lo, true)?;
        }
        if let Some(hi) = self.upper {
            scan = scan.stop(hi, true)?;
        }
        let ext = tx.select_table(name, 1u8, 0)?;
        let mut rows = BTreeMap::new();
        for (i, row) in ext.scan::<Vec<u8>, i32>(scan).enumerate() {
            if i == (count / 4).min(4096) {
                return Ok(None);
            }
            let row = row?;
            if let Some(id) = row.value()?
                && id > 0
                && bits
                    .get(id as usize / 8)
                    .is_some_and(|byte| byte & (1 << (id % 8)) != 0)
            {
                rows.insert(id, row.key);
            }
        }
        Ok(Some(rows))
    }
}

impl<'a, 'engine> TextSearchTable<'a, 'engine> {
    pub fn new(tx: &'a Transaction<'engine>, name: &str) -> Result<Self> {
        check(!name.is_empty(), "text search table name required")?;
        Ok(Self {
            tx,
            table: name.into(),
            descending: true,
            external_document_id_start: None,
            external_document_id_stop: None,
            noisy_quantity: 1000,
            search_criteria_is_noisy: false,
        })
    }

    /// The prefix limit applies to distinct matching words, before combining bitmaps.
    /// DBreeze signals a noisy search even when the hit count equals the limit.
    pub fn search(&mut self, query: &TextBlock) -> Result<TextHits> {
        let casing = self.tx.engine.lock()?.config.text_casing;
        let cipher = self.tx.text_cipher(&self.table)?;
        let words = self.tx.select_table(&self.table, 20u8, 0)?;
        let data = self.tx.select_table(&self.table, 10u8, 0)?;
        let ids = self.tx.select_table(&self.table, 2u8, 0)?;
        self.search_criteria_is_noisy = false;
        let mut stack = Vec::<Vec<u8>>::new();
        let mut cache = BTreeMap::new();
        for step in &query.steps {
            match step {
                Step::Words { terms, any } => {
                    let mut group: Option<Vec<u8>> = None;
                    // Bind the query to this engine's culture before resolving
                    // duplicates. Prefix terms supersede equal exact terms.
                    let mut normalized = BTreeMap::new();
                    for (term, prefix) in terms {
                        normalized.insert(term.lowercase(casing), *prefix);
                    }
                    for (word, prefix) in normalized {
                        let word = word.storage_key();
                        let encoded = match cipher.as_deref() {
                            Some(c) => c.text_encrypt(&word)?,
                            None => word.into_bytes(),
                        };
                        let (scan, limit) = if prefix {
                            (
                                Scan::default().prefix(&encoded)?,
                                self.noisy_quantity.max(0) as usize,
                            )
                        } else {
                            (
                                Scan::default()
                                    .start(&encoded, true)?
                                    .stop(&encoded, true)?,
                                1,
                            )
                        };
                        let mut term = vec![];
                        let mut count = 0;
                        for row in words.scan::<Vec<u8>, Vec<u8>>(scan).take(limit) {
                            let (block, num) = reference(
                                row?.value_bytes()?
                                    .ok_or_else(|| invalid("missing word link"))?,
                            )?;
                            count += 1;
                            if let Entry::Vacant(e) = cache.entry(block) {
                                e.insert(self.tx.text_blocks.read(data.select(block)?)?);
                            }
                            let bits = cache[&block]
                                .get(&num)
                                .ok_or_else(|| invalid("missing word bitmap"))?;
                            Op::Or.apply(&mut term, &bitmap(bits)?);
                        }
                        if prefix && count == self.noisy_quantity {
                            self.search_criteria_is_noisy = true;
                        }
                        if let Some(group) = &mut group {
                            let op = if *any { Op::Or } else { Op::And };
                            op.apply(group, &term);
                        } else {
                            group = Some(term);
                        }
                    }
                    stack.push(group.unwrap_or_default());
                }
                Step::Combine(op) => {
                    let right = stack
                        .pop()
                        .ok_or_else(|| invalid("missing right operand"))?;
                    let left = stack
                        .last_mut()
                        .ok_or_else(|| invalid("missing left operand"))?;
                    op.apply(left, &right);
                }
            }
        }
        let mut hits = TextHits {
            rows: BTreeMap::new(),
            descending: self.descending,
        };
        let range = document_bounds(
            self.external_document_id_start.as_deref(),
            self.external_document_id_stop.as_deref(),
            self.descending,
        );
        let bytes = stack.pop().unwrap_or_default();
        if let Some(rows) = range.narrow(self.tx, &self.table, &bytes)? {
            hits.rows = rows;
            return Ok(hits);
        }
        for (i, &byte) in bytes.iter().enumerate() {
            let mut bits = byte;
            while bits != 0 {
                let n = i * 8 + bits.trailing_zeros() as usize;
                if (1..=i32::MAX as usize).contains(&n)
                    && let Some(id) = ids.select::<Vec<u8>>(n as i32)?
                    && range.contains(&id)
                {
                    hits.rows.insert(n as i32, id);
                }
                bits &= bits - 1;
            }
        }
        Ok(hits)
    }
}
