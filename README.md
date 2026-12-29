<div align="center">

![DBreeze logo](https://raw.githubusercontent.com/hhblaze/DBreeze/master/Documentation/DBreezeLogo2026_K.png)

# DBreeze Rust 

**An embedded key–value database with full-text and vector search for Rust.**

[![Crate version](https://img.shields.io/badge/crates.io-0.118.0-9933FF.svg)](https://crates.io/crates/dbreeze/0.118.0)
[![License](https://img.shields.io/badge/license-BSD--2--Clause-FC0574.svg)](https://github.com/hhblaze/DBreezeRust/blob/main/LICENSE)
[![API reference](https://img.shields.io/badge/docs.rs-dbreeze-1883F5.svg)](https://docs.rs/dbreeze/latest/dbreeze/)

[Crates.io](https://crates.io/crates/dbreeze) · [Developer guide (DOCX)](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/human/DBreeze%20Rust.%20Human%20Documentation.docx) · [LLM documentation](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/DBreezeRust_skill.md)

</div>

DBreeze Rust is an open-source database that runs inside your application. Build a local store for application state, search a document collection by words or embedding similarity, or open existing [DBreeze .NET](https://github.com/hhblaze/DBreeze) databases from Rust without a .NET runtime.

## Key features

- **Ordered key–value storage** with typed keys and values, point lookups, and forward, reverse, range, and prefix scans.
- **ACID transactions** across tables, with concurrent readers, rollback, and journal-based recovery.
- **Flexible data models** with nested tables, persisted dictionaries and sets, and an object API with secondary indexes.
- **WABI text search** for exact terms and substrings, with synchronous or background indexing.
- **Ranked text and hybrid search** with BM25, weighted BM25F fields, metadata filters, vector similarity and reciprocal rank fusion. See the [batch import example](examples/bm25_migration.rs).
- **HNSW vector search** for `f32` and `f64` embeddings, with TurboQuant compression.
- **Flexible storage placement** on disk, in memory, or both, with incremental backup and restore for file-backed data.

## Quick start

Add the crate to your Rust project. DBreeze Rust uses the 2024 edition and requires Rust 1.89 or later.

```sh
cargo add dbreeze
```

Open a database, write a record, and read it back in a new transaction.

```rust
use dbreeze::{DBreezeEngine, Result};

fn main() -> Result<()> {
    let db = DBreezeEngine::open("./example-db")?;

    {
        let mut tx = db.get_transaction()?;
        tx.insert("users", 1_i32, "Ada")?;
        tx.commit()?;
    }

    let tx = db.get_transaction()?;
    let row = tx.select::<_, String>("users", 1_i32)?;
    assert_eq!(row.value()?.as_deref(), Some("Ada"));
    Ok(())
}
```

Use `DBreezeEngine::memory()?` to run the same example entirely in memory. Release builds have been checked on Windows x64, Linux x64, and Linux ARM64.

## Ranked search

Call `text_bm25_create` once for a dedicated index and commit. A matching call at startup checks the profile and preserves the documents. Ordinary writes use `text_bm25_insert` directly. The default `Analyzer::Unicode1` is built into the crate. For a dictionary or a language-specific segmenter, choose `Analyzer::PretokenizedV1` and supply the same analysis on both writes and queries. See the [complete examples](_docs/DBreezeRust_skill.md#ranked-text-and-hybrid-search).

## File compatibility with DBreeze .NET

DBreeze Rust reads and writes the DBreeze file format. File exchange targets databases from DBreeze .NET 1.144 onward. Use DBreeze .NET 1.150 or a matching Rust client for databases with ranked indexes. The [Python connector](PythonCnnector/README.md) embeds the Rust engine. Close one engine before opening the same database with the other, and use matching table placement and data codecs.

## Benchmarks

- [Latest Windows x64 comparison of DBreeze .NET, DBreeze Rust and SQLite](https://github.com/hhblaze/DBreeze/blob/master/Documentation/benchmarks/DBreezeVsSQLite.md)
- [DBreeze Rust 0.117.0 vs. DBreeze .NET 1.149 on Windows x64](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/benchmarks/windows-dbreeze-rust-1.149.md)
