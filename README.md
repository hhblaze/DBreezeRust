<div align="center">

![DBreeze logo](https://raw.githubusercontent.com/hhblaze/DBreeze/master/Documentation/DBreezeLogo2026_K.png)

# DBreeze Rust

**An embedded key–value database with full-text and vector search for Rust.**

[![Crate version](https://img.shields.io/badge/crates.io-0.117.0-9933FF.svg)](https://crates.io/crates/dbreeze/0.117.0)
[![License](https://img.shields.io/badge/license-BSD--2--Clause-FC0574.svg)](https://github.com/hhblaze/DBreezeRust/blob/main/LICENSE)
[![API reference](https://img.shields.io/badge/docs.rs-dbreeze-1883F5.svg)](https://docs.rs/dbreeze/latest/dbreeze/)

[Crates.io](https://crates.io/crates/dbreeze) · [Developer guide (DOCX)](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/human/DBreeze%20Rust.%20Human%20Documentation..docx) · [LLM documentation](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/DBreezeRust_skill.md)

</div>

DBreeze Rust is an open-source database that runs inside your application. Build a local store for application state, search a document collection by words or embedding similarity, or open existing [DBreeze .NET](https://github.com/hhblaze/DBreeze) databases from Rust without a .NET runtime.

## Key features

- **Ordered key–value storage** with typed keys and values, point lookups, and forward, reverse, range, and prefix scans.
- **ACID transactions** across tables, with concurrent readers, rollback, and journal-based recovery.
- **Flexible data models** with nested tables, persisted dictionaries and sets, and an object API with secondary indexes.
- **WABI text search** for exact terms and substrings, with synchronous or background indexing.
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

## File compatibility with DBreeze .NET

DBreeze Rust reads and writes the DBreeze file format. File exchange targets databases from DBreeze .NET 1.144 onward. The reference build for this release is [DBreeze.Net8 1.149.2026.1227](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/okf/porting-handoff-1.149.md). Close one engine before opening the same database with the other, and use matching table placement and data codecs.

## Benchmarks

- [DBreeze Rust 0.117.0 vs. DBreeze .NET 1.149 vs. SQLite 3.55.0 on Windows x64](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/benchmarks/windows-dbreeze-rust-0.117.0-vs-sqlite-3.55.0.md)
- [DBreeze Rust 0.117.0 vs. DBreeze .NET 1.149 on Windows x64](https://github.com/hhblaze/DBreezeRust/blob/main/_docs/benchmarks/windows-dbreeze-rust-1.149.md)
