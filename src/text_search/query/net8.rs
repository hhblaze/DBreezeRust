//! Stateful .NET search blocks share the table's dictionary and prepared bitmaps.
use super::super::{bitmap, reference};
use super::{
    NestedRead, Op, Result, Scan, Step, Term, TextBlock, TextSearchTable, Transaction, invalid,
};
use crate::utils::{BytesProcessing, FieldError};
use std::{
    cell::RefCell,
    collections::{BTreeMap, btree_map::Entry},
    rc::{Rc, Weak},
};

type Words = BTreeMap<Vec<u16>, bool>;
struct Origin {
    prefix: bool,
    pending: bool,
    echoes: Vec<Vec<u16>>,
}
enum Clause {
    Terms(Words, bool),
    Join(usize, usize, Op),
}
struct Node {
    clause: Clause,
    has_terms: bool,
    ignored: bool,
    bits: Option<Rc<[u8]>>,
}
enum Handle {
    Detached(Option<TextBlock>),
    Bound(Weak<()>, usize),
}

/// A detached BlockAnd or BlockOr binds on its first use as a right operand.
/// Cloning a block retains the binding and identity.
#[derive(Clone)]
pub struct Net8TextBlock(Rc<RefCell<Handle>>);
impl Net8TextBlock {
    fn detached(prefix: Option<&str>, exact: Option<&str>, all: bool) -> Self {
        let block = prefix.zip(exact).map(|(p, e)| TextBlock::block(p, e, all));
        Self(Rc::new(RefCell::new(Handle::Detached(block))))
    }
    pub fn block_and(prefix: Option<&str>, exact: Option<&str>) -> Self {
        Self::detached(prefix, exact, true)
    }
    pub fn block_or(prefix: Option<&str>, exact: Option<&str>) -> Self {
        Self::detached(prefix, exact, false)
    }
    fn bound(owner: &Rc<()>, id: usize) -> Self {
        Self(Rc::new(RefCell::new(Handle::Bound(
            Rc::downgrade(owner),
            id,
        ))))
    }
    fn id(&self, owner: &Rc<()>) -> Result<usize> {
        match &*self.0.borrow() {
            Handle::Detached(_) => Err(FieldError::InvalidOperation.into()),
            Handle::Bound(other, id) if Weak::ptr_eq(other, &Rc::downgrade(owner)) => Ok(*id),
            _ => Err(FieldError::Argument.into()),
        }
    }
}

/// A table-scoped builder for replaying TextSearchTable and SBlock calls.
/// Use a new builder to clear cached prefix results and the noisy flag.
pub struct Net8TextSearchTable<'a, 'engine> {
    tx: &'a Transaction<'engine>,
    table: String,
    pub descending: bool,
    pub external_document_id_start: Option<Vec<u8>>,
    pub external_document_id_stop: Option<Vec<u8>>,
    pub noisy_quantity: i32,
    pub search_criteria_is_noisy: bool,
    owner: Rc<()>,
    nodes: Vec<Node>,
    pending: bool,
    origins: BTreeMap<Vec<u16>, Origin>,
    words: BTreeMap<Vec<u16>, Rc<[u8]>>,
    casing: crate::TextCasing,
}

impl<'engine> Transaction<'engine> {
    pub fn text_search_table_net8(&self, name: &str) -> Result<Net8TextSearchTable<'_, 'engine>> {
        Net8TextSearchTable::new(Some(self), Some(name))
    }
}

macro_rules! combine {
    ($method:ident,$words:ident,$op:ident) => {
        pub fn $method(
            &mut self,
            left: &Net8TextBlock,
            right: Option<&Net8TextBlock>,
            ignore_empty: bool,
        ) -> Result<Net8TextBlock> {
            self.join(left, right, Op::$op, ignore_empty)
        }
        pub fn $words(
            &mut self,
            left: &Net8TextBlock,
            prefix: Option<&str>,
            exact: Option<&str>,
            all: bool,
            ignore_empty: bool,
        ) -> Result<Net8TextBlock> {
            let right = Net8TextBlock::detached(prefix, exact, all);
            self.$method(left, Some(&right), ignore_empty)
        }
    };
}

impl<'a, 'engine> Net8TextSearchTable<'a, 'engine> {
    pub fn new(tx: Option<&'a Transaction<'engine>>, name: Option<&str>) -> Result<Self> {
        let (Some(tx), Some(name)) = (tx, name.filter(|v| !v.is_empty())) else {
            return Err(invalid(
                "DBreeze.TextSearch.TextSearchTable constructor: transaction or tableName is not supplied",
            ));
        };
        let table = TextSearchTable::new(tx, name)?;
        let casing = tx.engine.lock()?.config.text_casing;
        Ok(Self {
            tx,
            table: table.table,
            descending: table.descending,
            external_document_id_start: table.external_document_id_start,
            external_document_id_stop: table.external_document_id_stop,
            noisy_quantity: table.noisy_quantity,
            search_criteria_is_noisy: table.search_criteria_is_noisy,
            owner: Rc::new(()),
            nodes: Vec::new(),
            pending: false,
            origins: BTreeMap::new(),
            words: BTreeMap::new(),
            casing,
        })
    }
    pub fn block(
        &mut self,
        prefix: Option<&str>,
        exact: Option<&str>,
        all: bool,
        ignore_empty: bool,
    ) -> Net8TextBlock {
        self.add(
            TextBlock::block(prefix.unwrap_or_default(), exact.unwrap_or_default(), all),
            ignore_empty,
        )
    }
    pub fn block_and(
        &mut self,
        prefix: Option<&str>,
        exact: Option<&str>,
        ignore_empty: bool,
    ) -> Net8TextBlock {
        self.block(prefix, exact, true, ignore_empty)
    }
    pub fn block_or(
        &mut self,
        prefix: Option<&str>,
        exact: Option<&str>,
        ignore_empty: bool,
    ) -> Net8TextBlock {
        self.block(prefix, exact, false, ignore_empty)
    }
    pub fn block_and_words<'w>(
        &mut self,
        prefix: impl IntoIterator<Item = Option<&'w str>>,
        exact: impl IntoIterator<Item = Option<&'w str>>,
        ignore_empty: bool,
    ) -> Net8TextBlock {
        self.add(
            TextBlock::from_words(
                prefix.into_iter().flatten(),
                exact.into_iter().flatten(),
                true,
            ),
            ignore_empty,
        )
    }
    pub fn block_or_words<'w>(
        &mut self,
        prefix: impl IntoIterator<Item = Option<&'w str>>,
        exact: impl IntoIterator<Item = Option<&'w str>>,
        ignore_empty: bool,
    ) -> Net8TextBlock {
        self.add(
            TextBlock::from_words(
                prefix.into_iter().flatten(),
                exact.into_iter().flatten(),
                false,
            ),
            ignore_empty,
        )
    }
    pub fn block_utf16(
        &mut self,
        prefix: &[u16],
        exact: &[u16],
        all: bool,
        ignore_empty: bool,
    ) -> Net8TextBlock {
        self.add(TextBlock::block_utf16(prefix, exact, all), ignore_empty)
    }
    fn add(&mut self, mut block: TextBlock, ignore_empty: bool) -> Net8TextBlock {
        let id = self.nodes.len();
        self.attach(block.steps.pop().expect("single group"), ignore_empty);
        Net8TextBlock::bound(&self.owner, id)
    }
    fn attach(&mut self, group: Step, ignore_empty: bool) {
        let Step::Words { terms, any } = group else {
            unreachable!("single word group")
        };
        let mut words = Words::new();
        for (term, prefix) in terms {
            let key = match term.lowercase(self.casing) {
                Term::Text(s) => s.encode_utf16().collect(),
                Term::Units(u) => u,
            };
            let origin = self.origins.entry(key.clone()).or_insert_with(|| Origin {
                prefix,
                pending: true,
                echoes: vec![],
            });
            if prefix && !origin.prefix {
                origin.prefix = true;
                origin.pending = true;
            }
            words.insert(key, prefix);
        }
        self.nodes.push(Node {
            ignored: ignore_empty && words.is_empty(),
            has_terms: !words.is_empty(),
            clause: Clause::Terms(words, any),
            bits: None,
        });
        self.pending = true;
    }
    fn join(
        &mut self,
        left: &Net8TextBlock,
        right: Option<&Net8TextBlock>,
        op: Op,
        ignore_empty: bool,
    ) -> Result<Net8TextBlock> {
        let a = left.id(&self.owner)?;
        let right = right.ok_or(FieldError::ArgumentNull)?;
        let b = match &mut *right.0.borrow_mut() {
            Handle::Bound(owner, id) => {
                if !Weak::ptr_eq(owner, &Rc::downgrade(&self.owner)) {
                    return Err(FieldError::Argument.into());
                }
                *id
            }
            state @ Handle::Detached(_) => {
                let id = self.nodes.len();
                let Handle::Detached(Some(mut block)) =
                    std::mem::replace(state, Handle::Bound(Rc::downgrade(&self.owner), id))
                else {
                    self.attach(
                        Step::Words {
                            terms: vec![],
                            any: false,
                        },
                        false,
                    );
                    return Err(FieldError::NullReference.into());
                };
                self.attach(block.steps.pop().expect("single group"), false);
                id
            }
        };
        // A composite has no direct terms. Keep the aggregate property
        // from both children, including terms that matched no documents.
        if ignore_empty && !self.nodes[b].has_terms {
            return Ok(left.clone());
        }
        let op = if self.nodes[a].ignored { Op::Or } else { op };
        let id = self.nodes.len();
        self.nodes.push(Node {
            ignored: false,
            has_terms: self.nodes[a].has_terms || self.nodes[b].has_terms,
            bits: None,
            clause: Clause::Join(a, b, op),
        });
        Ok(Net8TextBlock::bound(&self.owner, id))
    }
    combine!(and, and_words, And);
    combine!(or, or_words, Or);
    combine!(xor, xor_words, Xor);
    combine!(exclude, exclude_words, Exclude);

    fn prepare(&mut self) -> Result<()> {
        if !self.pending {
            return Ok(());
        }
        let tx = self.tx;
        let name = &self.table;
        let cipher = tx.resolve_text_cipher(name, true)?;
        let words = tx.select_table(name, 20u8, 0)?;
        let data = tx.select_table(name, 10u8, 0)?;
        let mut cache = BTreeMap::new();
        for (key, origin) in self.origins.iter_mut().filter(|(_, o)| o.pending) {
            let text = String::from_utf16_lossy(key);
            let encoded = match cipher.as_deref() {
                Some(c) => c.text_encrypt(&text)?,
                None => text.into_bytes(),
            };
            let (scan, limit) = if origin.prefix {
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
            let mut count = 0;
            let mut echoes = Vec::new();
            for row in words.scan::<Vec<u8>, Vec<u8>>(scan).take(limit) {
                let row = row?;
                count += 1;
                let spelling = if !origin.prefix || (cipher.is_some() && row.key == encoded) {
                    key.clone()
                } else if cipher.is_some() {
                    BytesProcessing::to_hex(&row.key).encode_utf16().collect()
                } else {
                    String::from_utf8_lossy(&row.key).encode_utf16().collect()
                };
                if spelling != *key {
                    echoes.push(spelling.clone());
                }
                if let Entry::Vacant(slot) = self.words.entry(spelling) {
                    let link = row
                        .value_bytes()?
                        .ok_or_else(|| invalid("missing word link"))?;
                    let (block, num) = reference(link)?;
                    if let Entry::Vacant(e) = cache.entry(block) {
                        e.insert(tx.text_blocks.read(data.select(block)?)?);
                    }
                    let stored = cache[&block]
                        .get(&num)
                        .ok_or_else(|| invalid("missing word bitmap"))?;
                    slot.insert(bitmap(stored)?.into_owned().into());
                }
            }
            if origin.prefix && count == self.noisy_quantity {
                self.search_criteria_is_noisy = true;
            }
            origin.echoes = echoes;
            origin.pending = false;
        }
        self.pending = false;
        Ok(())
    }

    fn merged(&self, words: &Words, any: bool) -> Vec<u8> {
        let mut group: Option<Vec<u8>> = None;
        for (word, prefix) in words {
            let mut term = self.words.get(word).map(|v| v.to_vec()).unwrap_or_default();
            if *prefix {
                for echo in &self.origins[word].echoes {
                    if let Some(bits) = self.words.get(echo) {
                        Op::Or.apply(&mut term, bits)
                    }
                }
            }
            if let Some(bits) = &mut group {
                (if any { Op::Or } else { Op::And }).apply(bits, &term)
            } else {
                group = Some(term);
            }
        }
        group.unwrap_or_default()
    }

    fn evaluate(&mut self, id: usize) -> Rc<[u8]> {
        let mut pending = vec![id];
        while let Some(&next) = pending.last() {
            let node = &self.nodes[next];
            if node.bits.is_some() {
                pending.pop();
                continue;
            }
            let values = match &node.clause {
                Clause::Terms(words, any) => self.merged(words, *any),
                Clause::Join(a, b, op) => {
                    let Some(left) = self.nodes[*a].bits.as_ref() else {
                        pending.push(*a);
                        continue;
                    };
                    let Some(right) = self.nodes[*b].bits.as_ref() else {
                        pending.push(*b);
                        continue;
                    };
                    let mut merged = left.to_vec();
                    op.apply(&mut merged, right);
                    merged
                }
            };
            self.nodes[next].bits = Some(values.into());
            pending.pop();
        }
        self.nodes[id]
            .bits
            .as_ref()
            .expect("evaluated block")
            .clone()
    }

    /// Prepare all pending words, then read external IDs only as requested.
    pub fn document_ids(
        &mut self,
        block: &Net8TextBlock,
    ) -> Result<impl Iterator<Item = Result<Vec<u8>>> + '_> {
        let id = block.id(&self.owner)?;
        self.prepare()?;
        let bits = self.evaluate(id);
        let range = super::document_bounds(
            self.external_document_id_start.as_deref(),
            self.external_document_id_stop.as_deref(),
            self.descending,
        );
        let narrow = range
            .narrow(self.tx, &self.table, &bits)?
            .map(BTreeMap::into_values);
        Ok(Documents {
            ids: self.tx.select_table(&self.table, 2u8, 0)?,
            lo: 1,
            hi: bits.len().saturating_mul(8).min(i32::MAX as usize + 1),
            bits,
            descending: self.descending,
            range,
            narrow,
        })
    }
}

struct Documents<'a> {
    ids: NestedRead<'a>,
    bits: Rc<[u8]>,
    lo: usize,
    hi: usize,
    descending: bool,
    range: super::DocumentRange<'a>,
    narrow: Option<std::collections::btree_map::IntoValues<i32, Vec<u8>>>,
}
impl Iterator for Documents<'_> {
    type Item = Result<Vec<u8>>;
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(values) = &mut self.narrow {
            return if self.descending {
                values.next_back()
            } else {
                values.next()
            }
            .map(Ok);
        }
        while self.lo < self.hi {
            let n = if self.descending {
                self.hi -= 1;
                let byte = self.bits[self.hi / 8] & (u8::MAX >> (7 - self.hi % 8));
                if byte == 0 {
                    self.hi -= self.hi % 8;
                    continue;
                }
                self.hi = self.hi / 8 * 8 + 7 - byte.leading_zeros() as usize;
                if self.hi < self.lo {
                    return None;
                }
                self.hi
            } else {
                let byte = self.bits[self.lo / 8] & (u8::MAX << (self.lo % 8));
                if byte == 0 {
                    self.lo = self.lo / 8 * 8 + 8;
                    continue;
                }
                let n = self.lo / 8 * 8 + byte.trailing_zeros() as usize;
                self.lo = n + 1;
                if n >= self.hi {
                    return None;
                }
                n
            };
            if let Some(value) = self.ids.select::<Vec<u8>>(n as i32).transpose()
                && !matches!(&value, Ok(id) if !self.range.contains(id))
            {
                return Some(value);
            }
        }
        None
    }
}
