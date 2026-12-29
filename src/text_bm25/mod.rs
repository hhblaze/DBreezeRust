//! Transactional BM25/BM25F and reciprocal rank fusion. Use a dedicated table,
//! reserve it with any application tables before reading for an update, and
//! commit or roll back the transaction on its owner thread.
mod pages;
mod rank;
mod runs;
mod storage;
mod unicode1;
pub(crate) use storage::{Pending, prepare};
pub use unicode1::tokenize;

use crate::{Result, invalid};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub use rank::fuse_rrf;

/// Estimated bytes per BM25 sort buffer before a local disk spill.
/// The buffer grows with data. MEMORY and remote tables never spill locally.
pub const DEFAULT_SORT_BUFFER_SIZE: usize = 40 * 1024 * 1024;

const INVALID: &str = "InvalidParameter";
const CORRUPT: &str = "CorruptIndex";
type Meta = BTreeMap<String, Value>;

fn require(ok: bool, error: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(invalid(error)) }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub weight: f64,
    pub b: f64,
}
impl Default for Field {
    fn default() -> Self {
        Self {
            name: "body".into(),
            weight: 1.0,
            b: 0.75,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Analyzer {
    /// Default. Use raw text for documents and queries. See [tokenize].
    Unicode1,
    /// Supply exact document fields and query tokens from the same application tokenizer.
    PretokenizedV1,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Idf {
    Positive,
    Fts5Compat,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Kind {
    Keyword,
    Boolean,
    Int64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Definition {
    pub fields: Vec<Field>,
    pub analyzer: Analyzer,
    pub idf: Idf,
    pub k1: f64,
    pub metadata: BTreeMap<String, Kind>,
    pub dimension: usize,
    pub space: String,
    pub single_precision: bool,
}
impl Default for Definition {
    fn default() -> Self {
        Self {
            fields: vec![Field::default()],
            analyzer: Analyzer::Unicode1,
            idf: Idf::Positive,
            k1: 1.2,
            metadata: BTreeMap::new(),
            dimension: 0,
            space: String::new(),
            single_precision: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Document {
    pub id: i64,
    pub text: BTreeMap<String, String>,
    pub fields: BTreeMap<String, Vec<String>>,
    pub meta: Meta,
    pub vector: Option<Vec<f64>>,
    pub space: String,
    pub source_version: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Range {
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub exclude_min: bool,
    pub exclude_max: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    pub eq: Meta,
    pub one_of: BTreeMap<String, Vec<Value>>,
    pub ranges: BTreeMap<String, Range>,
    pub exists: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    /// Optional cancellation flag checked at block boundaries.
    #[serde(skip)]
    pub cancellation: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub text: String,
    pub tokens: Vec<String>,
    pub all: bool,
    pub filter: Filter,
    pub limit: usize,
    pub explain: bool,
    pub vector: Vec<f64>,
    pub space: String,
    pub text_window: usize,
    pub vector_window: usize,
    pub text_weight: f64,
    pub vector_weight: f64,
    pub c: u32,
    pub hnsw: bool,
    pub candidate_budget: usize,
    pub exact_fallback: bool,
}
impl Default for Query {
    fn default() -> Self {
        Self {
            cancellation: None,
            text: String::new(),
            tokens: vec![],
            all: false,
            filter: Filter::default(),
            limit: 10,
            explain: false,
            vector: vec![],
            space: String::new(),
            text_window: 50,
            vector_window: 50,
            text_weight: 1.0,
            vector_weight: 1.0,
            c: 60,
            hnsw: false,
            candidate_budget: 1000,
            exact_fallback: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub ids: Vec<i64>,
    pub weight: f64,
    pub window: usize,
}
#[derive(Clone, Debug, Serialize, Default)]
pub struct Hit {
    pub id: i64,
    pub score: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub explanation: Vec<Value>,
}
#[derive(Debug, Serialize, Default)]
pub struct SearchResult {
    pub items: Vec<Hit>,
    pub revision: u64,
    pub candidates: usize,
    pub approximate: bool,
    pub partial: bool,
    pub method: String,
    pub reason: Option<String>,
    pub lexical: Vec<Hit>,
    pub vector: Vec<Hit>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stats {
    pub revision: u64,
    pub count: u64,
    pub lengths: Vec<u64>,
    pub df: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Verification {
    pub revision: u64,
    pub count: u64,
    pub lengths: Vec<u64>,
    pub terms: u64,
}

fn valid_term(s: &str) -> bool {
    !s.is_empty() && s.len() <= 65516
}

impl Definition {
    fn validate(&self) -> Result<()> {
        let mut names = BTreeSet::new();
        require(
            !self.fields.is_empty()
                && self.fields.len() <= 256
                && self.fields.iter().all(|f| {
                    !f.name.is_empty()
                        && names.insert(&f.name)
                        && (0.0..=1.0).contains(&f.b)
                        && f.weight.is_finite()
                        && f.weight > 0.0
                })
                && self.metadata.keys().all(|k| !k.is_empty())
                && self.k1.is_finite()
                && self.k1 >= 0.0
                && self.dimension <= i32::MAX as usize
                && (self.dimension == 0) == self.space.is_empty(),
            INVALID,
        )
    }
    fn check_meta(&self, k: &str, v: &Value) -> Result<()> {
        require(
            match self.metadata.get(k) {
                Some(Kind::Keyword) => v.is_string(),
                Some(Kind::Boolean) => v.is_boolean(),
                Some(Kind::Int64) => v.is_i64(),
                None => false,
            },
            INVALID,
        )
    }
    fn check_vector(&self, v: &[f64], space: &str) -> Result<f64> {
        require(
            self.dimension > 0 && self.dimension == v.len() && self.space == space,
            INVALID,
        )?;
        let norm = v.iter().fold(0.0_f64, |n, &x| n.hypot(x));
        require(norm.is_finite() && norm >= 1e-10, INVALID)?;
        Ok(norm)
    }
    fn prepare(&self, mut d: Document) -> Result<Document> {
        require(
            d.id >= 0
                && d.text
                    .keys()
                    .chain(d.fields.keys())
                    .all(|k| self.fields.iter().any(|f| f.name == *k)),
            INVALID,
        )?;
        match self.analyzer {
            Analyzer::Unicode1 => {
                require(d.fields.is_empty(), INVALID)?;
                for (k, v) in std::mem::take(&mut d.text) {
                    d.fields.insert(k, tokenize(&v));
                }
            }
            Analyzer::PretokenizedV1 => require(d.text.is_empty(), INVALID)?,
        }
        for tokens in d.fields.values() {
            require(
                tokens.len() <= i32::MAX as usize && tokens.iter().all(|s| valid_term(s)),
                INVALID,
            )?;
        }
        for (k, v) in &d.meta {
            self.check_meta(k, v)?;
        }
        if let Some(v) = &mut d.vector {
            if self.single_precision {
                for a in &mut *v {
                    *a = (*a as f32) as f64;
                }
            }
            self.check_vector(v, &d.space)?;
        }
        Ok(d)
    }
}
impl Filter {
    fn validate(&self, s: &Definition) -> Result<()> {
        for (k, v) in &self.eq {
            s.check_meta(k, v)?;
        }
        for (k, values) in &self.one_of {
            require(s.metadata.contains_key(k), INVALID)?;
            for v in values {
                s.check_meta(k, v)?;
            }
        }
        require(
            self.exists.iter().all(|k| s.metadata.contains_key(k))
                && self.ranges.iter().all(|(k, r)| {
                    s.metadata.get(k) == Some(&Kind::Int64)
                        && !matches!((r.min,r.max),(Some(a),Some(b)) if a>b)
                }),
            INVALID,
        )
    }
    fn matches(&self, m: &Meta) -> bool {
        self.eq.iter().all(|(k, v)| m.get(k) == Some(v))
            && self.exists.iter().all(|k| m.contains_key(k))
            && self
                .one_of
                .iter()
                .all(|(k, vals)| m.get(k).is_some_and(|v| vals.contains(v)))
            && self.ranges.iter().all(|(k, r)| {
                m.get(k).and_then(Value::as_i64).is_some_and(|v| {
                    r.min.is_none_or(|a| v > a || (!r.exclude_min && v == a))
                        && r.max.is_none_or(|b| v < b || (!r.exclude_max && v == b))
                })
            })
    }
}
