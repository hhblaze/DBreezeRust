//! Query execution.
use super::{storage::*, *};
use crate::Transaction;
use serde_json::json;
use std::cmp::Ordering;

impl Query {
    fn check_cancelled(&self) -> Result<()> {
        if self
            .cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "Cancelled",
            ));
        }
        Ok(())
    }
}

fn order(a: &Hit, b: &Hit) -> Ordering {
    b.score
        .partial_cmp(&a.score)
        .unwrap_or(Ordering::Equal)
        .then(a.id.cmp(&b.id))
}
fn finish(mut hits: Vec<Hit>, limit: usize) -> Vec<Hit> {
    hits.sort_unstable_by(order);
    hits.truncate(limit);
    hits
}
fn add(hits: &mut Vec<Hit>, hit: Hit, limit: usize) -> Result<()> {
    require(hit.score.is_finite(), INVALID)?;
    hits.push(hit);
    if hits.len() > limit.saturating_mul(2) {
        hits.select_nth_unstable_by(limit, order);
        hits.truncate(limit);
    }
    Ok(())
}
/// Ranks start at one after eligibility and deduplication.
pub fn fuse_rrf(
    lists: &[Channel],
    allowed: Option<&BTreeSet<i64>>,
    c: u32,
    limit: usize,
) -> Result<Vec<Hit>> {
    require(c > 0, INVALID)?;
    let mut scores = BTreeMap::new();
    for stream in lists {
        require(stream.weight.is_finite() && stream.weight >= 0.0, INVALID)?;
        if stream.weight == 0.0 {
            continue;
        }
        let mut seen = BTreeSet::new();
        for &id in &stream.ids {
            if seen.len() >= stream.window {
                break;
            }
            if id < 0 || allowed.is_some_and(|s| !s.contains(&id)) || !seen.insert(id) {
                continue;
            }
            let score = scores.entry(id).or_insert(0.0);
            *score += stream.weight / (c as f64 + seen.len() as f64);
            require(score.is_finite(), INVALID)?;
        }
    }
    Ok(finish(
        scores
            .into_iter()
            .map(|(id, score)| Hit {
                id,
                score,
                ..Hit::default()
            })
            .collect(),
        limit,
    ))
}

struct Cursor<'a> {
    word: String,
    df: u64,
    idf: f64,
    rows: Records<'a>,
    next: Option<Record>,
}
// Explanations use the winner's stored tokens and length page.
// Keep JSON construction entirely off the ordinary scoring path.
fn part(
    h: &Head,
    cur: &Cursor<'_>,
    id: i64,
    values: &[u32],
    lens: &[u8],
    explain: Option<&mut Vec<Value>>,
) -> Result<f64> {
    let s = &h.schema;
    let mut u = 0.0;
    let mut fields = Vec::new();
    for (i, &tf) in values.iter().enumerate() {
        if tf == 0 {
            continue;
        }
        let pos = ((id as usize % 128) * s.fields.len() + i) * 4;
        let len = u32::from_be_bytes(lens[pos..pos + 4].try_into().unwrap());
        require(tf <= len, CORRUPT)?;
        let f = &s.fields[i];
        let avg = h.lengths[i] as f64 / h.count as f64;
        require(avg > 0.0, CORRUPT)?;
        let normalized = f.weight * tf as f64 / (1.0 - f.b + f.b * len as f64 / avg);
        u += normalized;
        if explain.is_some() {
            fields.push(json!({"field":f.name,"tf":tf,"length":len,"average":avg,"weight":f.weight,"b":f.b,"normalized":normalized}));
        }
    }
    require(u > 0.0 && u.is_finite(), INVALID)?;
    let score = if s.k1 == 0.0 {
        cur.idf
    } else {
        cur.idf * ((s.k1 + 1.0) * u / (s.k1 + u))
    };
    if let Some(to) = explain {
        to.push(json!({"term":cur.word,"n":h.count,"df":cur.df,"idf":cur.idf,"profile":s.idf,"fields":fields,"contribution":score}));
    }
    Ok(score)
}
fn lexical(
    tx: &Transaction<'_>,
    table: &str,
    h: &Head,
    q: &Query,
    limit: usize,
) -> Result<SearchResult> {
    let s = &h.schema;
    let mut out = SearchResult {
        revision: h.revision,
        method: if s.fields.len() == 1 { "BM25" } else { "BM25F" }.into(),
        ..Default::default()
    };
    q.check_cancelled()?;
    q.filter.validate(s)?;
    let terms = match s.analyzer {
        Analyzer::Unicode1 => {
            require(q.tokens.is_empty(), INVALID)?;
            tokenize(&q.text)
        }
        Analyzer::PretokenizedV1 => {
            require(q.text.is_empty(), INVALID)?;
            q.tokens.clone()
        }
    };
    require(terms.iter().all(|t| valid_term(t)), INVALID)?;
    if limit == 0 || h.count == 0 {
        return Ok(out);
    }
    let mut seen = BTreeSet::new();
    let mut cursors = vec![];
    for word in terms {
        q.check_cancelled()?;
        if !seen.insert(word.clone()) {
            continue;
        }
        let n = df(tx, table, &word, h)?;
        if n == 0 {
            if q.all {
                return Ok(out);
            }
            continue;
        }
        require(n <= h.count, CORRUPT)?;
        let r = ((h.count - n) as f64 + 0.5) / (n as f64 + 0.5);
        let idf = match s.idf {
            Idf::Positive => r.ln_1p(),
            Idf::Fts5Compat if r > 1.0 => r.ln(),
            _ => 1e-6,
        };
        let mut rows = records(tx, table, &term(POST, &word), h)?;
        let next = rows.next().transpose()?;
        cursors.push(Cursor {
            word,
            df: n,
            idf,
            rows,
            next,
        });
    }
    let mut hits = vec![];
    // Merge the term streams one ID range at a time. No N-sized score array.
    loop {
        let mut bucket = None;
        q.check_cancelled()?;
        for cur in &cursors {
            if let Some(row) = &cur.next {
                let b = row.id()?;
                bucket = Some(bucket.map_or(b, |x: u64| x.min(b)));
            }
        }
        let Some(bucket) = bucket else {
            break;
        };
        let eligible = allowed(tx, table, h, &q.filter, bucket)?;
        let lens = lengths(tx, table, h, bucket)?;
        let mut scores: BTreeMap<i64, (Hit, usize)> = BTreeMap::new();
        for cur in &mut cursors {
            if cur.next.as_ref().map(Record::id).transpose()? != Some(bucket) {
                continue;
            }
            let row = cur.next.take().unwrap();
            cur.next = cur.rows.next().transpose()?;
            if eligible == 0 {
                continue;
            }
            for (id, values) in unpack(&row, s.fields.len())? {
                if eligible & (1u128 << (id as u64 % WIDTH)) == 0 {
                    continue;
                }
                let (hit, count) = scores.entry(id).or_default();
                hit.id = id;
                hit.score += part(h, cur, id, &values, &lens, None)?;
                *count += 1;
            }
        }
        for (id, (hit, count)) in scores {
            if q.all && count < cursors.len() {
                continue;
            }
            if !q.filter.ranges.is_empty() {
                let (_, d) = get_doc(tx, table, id, h)?.ok_or_else(|| invalid(CORRUPT))?;
                if !q.filter.matches(&d.meta) {
                    continue;
                }
            }
            out.candidates += 1;
            add(&mut hits, hit, limit)?;
        }
    }
    out.items = finish(hits, limit);
    if q.explain {
        for hit in &mut out.items {
            q.check_cancelled()?;
            let (_, doc) = get_doc(tx, table, hit.id, h)?.ok_or_else(|| invalid(CORRUPT))?;
            let tf = frequencies(s, &doc);
            let lens = lengths(tx, table, h, hit.id as u64 / WIDTH)?;
            for cur in &cursors {
                if let Some(values) = tf.get(&cur.word) {
                    part(h, cur, hit.id, values, &lens, Some(&mut hit.explanation))?;
                }
            }
        }
    }
    Ok(out)
}

fn cosine_hit(s: &Definition, d: Document, query: &[f64], filter: &Filter) -> Result<Option<Hit>> {
    let Some(v) = d.vector else { return Ok(None) };
    if !filter.matches(&d.meta) {
        return Ok(None);
    }
    let norm = s.check_vector(&v, &d.space).map_err(|_| invalid(CORRUPT))?;
    let score: f64 = v.iter().zip(query).map(|(a, b)| (a / norm) * b).sum();
    Ok(Some(Hit {
        id: d.id,
        score: score.clamp(-1.0, 1.0),
        ..Default::default()
    }))
}
fn vectors(
    tx: &Transaction<'_>,
    table: &str,
    h: &Head,
    q: &Query,
    limit: usize,
) -> Result<SearchResult> {
    let mut out = SearchResult {
        revision: h.revision,
        method: "Exact".into(),
        ..Default::default()
    };
    q.check_cancelled()?;
    q.filter.validate(&h.schema)?;
    let mut input = q.vector.clone();
    if h.schema.single_precision {
        for x in &mut input {
            *x = (*x as f32) as f64;
        }
    }
    let norm = h.schema.check_vector(&input, &q.space)?;
    if limit == 0 || h.vectors == 0 {
        return Ok(out);
    }
    let query: Vec<_> = input.iter().map(|x| x / norm).collect();
    let mut hits = vec![];
    if q.hnsw
        && (h.delta < h.vectors || !q.exact_fallback)
        && let Some(graph) = &h.graph
    {
        require(
            q.candidate_budget > 0 && q.candidate_budget <= i32::MAX as usize,
            INVALID,
        )?;
        let mut k = limit.min(q.candidate_budget);
        let mut examined = BTreeSet::new();
        if h.delta < h.vectors {
            loop {
                q.check_cancelled()?;
                let ids = tx.vectors_search_similar(graph, &input, k, true)?;

                for (id, _) in &ids {
                    if examined.insert(*id)
                        && let Some((rev, d)) = get_doc(tx, table, *id, h)?
                        && rev <= h.indexed
                        && let Some(hit) = cosine_hit(&h.schema, d, &query, &q.filter)?
                    {
                        hits.push(hit);
                    }
                }
                if hits.len() >= limit || k >= q.candidate_budget || ids.len() < k {
                    break;
                }
                k = k.saturating_mul(2).min(q.candidate_budget);
            }
        }
        out.method = "Hnsw".into();
        out.approximate = true;
    } else if q.hnsw && !q.exact_fallback {
        return Err(invalid("IndexNotReady"));
    }
    out.candidates = hits.len();
    if out.approximate && h.delta > 0 {
        for entry in records(tx, table, &[DELTA], h)? {
            q.check_cancelled()?;
            let entry = entry?;
            let (version, d) =
                get_doc(tx, table, entry.id()? as i64, h)?.ok_or_else(|| invalid(CORRUPT))?;
            require(version > h.indexed && d.vector.is_some(), CORRUPT)?;
            if let Some(hit) = cosine_hit(&h.schema, d, &query, &q.filter)? {
                out.candidates += 1;
                add(&mut hits, hit, limit)?;
            }
        }
    } else if !out.approximate {
        for row in records(tx, table, &[DOC], h)? {
            q.check_cancelled()?;
            let row = row?;
            if let Some(hit) = cosine_hit(&h.schema, row.document()?, &query, &q.filter)? {
                out.candidates += 1;
                add(&mut hits, hit, limit)?;
            }
        }
    }
    if out.approximate && hits.len() < limit {
        if q.exact_fallback {
            return vectors(
                tx,
                table,
                h,
                &Query {
                    hnsw: false,
                    ..q.clone()
                },
                limit,
            );
        }
        out.partial = true;
        out.reason = Some("InsufficientCandidates".into());
    }
    out.items = finish(hits, limit);
    Ok(out)
}
impl Transaction<'_> {
    pub fn text_bm25_search(&self, table: &str, q: &Query) -> Result<SearchResult> {
        lexical(self, table, &head(self, table)?, q, q.limit)
    }
    pub fn text_vector_search(&self, table: &str, q: &Query) -> Result<SearchResult> {
        vectors(self, table, &head(self, table)?, q, q.limit)
    }
    pub fn text_hybrid_rrf_search(&self, table: &str, q: &Query) -> Result<SearchResult> {
        let h = head(self, table)?;
        require(
            q.c > 0
                && [q.text_weight, q.vector_weight]
                    .iter()
                    .all(|w| w.is_finite() && *w >= 0.0),
            INVALID,
        )?;
        let mut out = SearchResult {
            revision: h.revision,
            method: "RRF".into(),
            ..Default::default()
        };
        if q.limit == 0 {
            return Ok(out);
        }
        if q.text_weight > 0.0 && q.text_window > 0 {
            out.lexical = lexical(self, table, &h, q, q.text_window)?.items;
        }
        if q.vector_weight > 0.0 && q.vector_window > 0 {
            let v = vectors(self, table, &h, q, q.vector_window)?;
            out.vector = v.items;
            out.partial = v.partial;
            out.approximate = v.approximate;
            out.reason = v.reason;
        }
        let channels = [
            (&out.lexical, q.text_weight),
            (&out.vector, q.vector_weight),
        ];
        let lists = channels.map(|(hits, weight)| Channel {
            ids: hits.iter().map(|h| h.id).collect(),
            weight,
            window: hits.len(),
        });
        out.candidates = lists
            .iter()
            .flat_map(|l| &l.ids)
            .collect::<BTreeSet<_>>()
            .len();
        out.items = fuse_rrf(&lists, None, q.c, q.limit)?;
        if q.explain {
            for hit in &mut out.items {
                for (i, (hits, w)) in channels.iter().enumerate() {
                    if let Some((rank, original)) =
                        hits.iter().enumerate().find(|(_, x)| x.id == hit.id)
                    {
                        hit.explanation.push(
                            json!({"channel":if i==0{"text"}else{"vector"},"rank":rank+1,
                            "score":original.score,"contribution":w/(q.c as f64+rank as f64+1.0)}),
                        );
                    }
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DBreezeEngine;
    use std::{sync::mpsc, thread, time::Duration};

    fn document(id: i64) -> Document {
        Document {
            id,
            text: [("body".into(), format!("term v{id}"))].into(),
            space: "test".into(),
            vector: Some(vec![id as f64, 1.0]),
            ..Default::default()
        }
    }

    fn paused_reader(db: &DBreezeEngine) -> Result<()> {
        {
            let mut t = db.get_transaction()?;
            t.text_bm25_create(
                "index",
                &Definition {
                    dimension: 2,
                    space: "test".into(),
                    ..Default::default()
                },
            )?;
            t.text_bm25_insert("index", document(1))?;
            t.commit()?;
        }
        let reader = db.get_transaction()?;
        let snapshot = head(&reader, "index")?;
        let (send, recv) = mpsc::channel();
        thread::scope(|scope| -> Result<()> {
            scope.spawn(move || {
                let result = (|| -> Result<()> {
                    let mut w = db.get_transaction()?;
                    w.synchronize_tables(&["index", "graph"])?;
                    w.text_bm25_remove("index", 1)?;
                    w.text_bm25_insert("index", document(2))?;
                    w.commit()?;
                    w.text_bm25_insert("index", document(3))?;
                    w.rollback();
                    w.text_bm25_rebuild("index", Some("graph"))?;
                    w.commit()?;
                    w.text_bm25_compact("index")?;
                    w.commit()?;
                    // The worker has a different engine handle but must use
                    // the very same revision pins as the foreground writer.
                    for id in 4..=6 {
                        w.text_bm25_insert_deferred("index", document(id))?;
                        w.commit()?;
                        drop(w);
                        db.wait_for_text_indexing()?;
                        w = db.get_transaction()?;
                        w.text_bm25_remove_deferred("index", id)?;
                        w.commit()?;
                        drop(w);
                        db.wait_for_text_indexing()?;
                        w = db.get_transaction()?;
                    }
                    Ok(())
                })();
                send.send(result).unwrap();
            });
            recv.recv_timeout(Duration::from_secs(15))
                .expect("writer waited on reader")
        })?;
        let query = Query {
            text: "term".into(),
            vector: vec![1.0, 0.0],
            space: "test".into(),
            ..Default::default()
        };
        assert_eq!(
            lexical(&reader, "index", &snapshot, &query, 5)?.items[0].id,
            1
        );
        assert_eq!(
            vectors(&reader, "index", &snapshot, &query, 5)?.items[0].id,
            1
        );
        drop(snapshot);
        assert_eq!(
            reader.text_hybrid_rrf_search("index", &query)?.items[0].id,
            2
        );
        Ok(())
    }

    #[test]
    fn writer_finishes_before_reader_resumes() -> Result<()> {
        paused_reader(&DBreezeEngine::memory()?)?;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".artifacts")
            .join(format!(
                "bm25-reader-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&path)?;
        paused_reader(&DBreezeEngine::open(&path)?)?;
        std::fs::remove_dir_all(path)
    }
}
