#![deny(unsafe_code)]
#![deny(unfulfilled_lint_expectations)]
//! Native access to DBreeze files. See the compatibility matrix for supported features.
pub mod backup;
mod cache;
mod casing;
pub use cache::{CacheOptions, CacheUsage};
pub use casing::TextCasing;
pub mod data_structures;
pub mod data_types;
pub mod diagnostic;
mod disk_trie;
pub use disk_trie::NestedCacheUsage;
mod engine;
pub mod exceptions;
pub mod liana_trie;
pub mod objects;
pub mod remote;
pub use remote::DBreezeRemoteEngine;
pub mod storage;
pub mod text_bm25;
pub mod text_search;
mod transactions;
mod turbo_quant;
pub mod user_tables;
pub mod utils;
pub mod vector;
pub use data_types::{Decode, Encode, Key};
pub use engine::*;
pub use transactions::*;
pub type Result<T> = std::io::Result<T>;
fn invalid(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}
fn check(ok: bool, message: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(invalid(message)) }
}
fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N]> {
    bytes
        .try_into()
        .map_err(|_| invalid("incorrect field width"))
}
