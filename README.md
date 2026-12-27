# DBreezeRust

Experimental native Rust port of DBreeze. The Windows AMD64 compatibility
reference is the pinned DBreeze.Net8 1.149.2026.1227 build. File exchange targets databases
from 1.144 onward.
The current milestone supports the file, transaction, object, text and vector
scenarios listed in the repository's OKF compatibility report. Full API parity
and production durability certification are outstanding. Use independent copies
of databases for compatibility testing. Keep a verified offline backup.

For the [minimum file version](_docs/okf/porting-results-1.147.md#файлы-минимальной-версии-1144),
run `./tools/file-history.ps1` on Windows with both reference snapshots
available. It creates a disposable 1.144 database, changes separate copies
with Rust and .NET 1.147, and checks recovery on both sides of the commit
decision. The historical reader also checks the results.

In the 0.117.0 worktree, `vectors_insert_net8` stages HNSW nodes and bucket
headers until a search, removal or commit flushes that graph. Vector reads
see pending edits. Raw table reads see the new addresses and coordinates
immediately. A successful clear of a vector table drops its staged nodes
and cached graph state. See [V2-001](_docs/okf/net8-audit-v2/V2-001-vector-clear.md).

DBreeze.Net8 1.147 fixes a case where parallel insertion after a search in
the same transaction could assign two IDs to one HNSW node. Earlier
damage persists. Verify affected graphs on a consistent copy with
`tx.verify_vector_table(name)?` and compare against your source data. See
[V2-003](_docs/okf/net8-audit-v2/V2-003-vector-search-insert.md).

For [WABI text tables](_docs/okf/porting-results-1.147.md#защита-имён-wabi),
commit text edits, release the transaction, and call
`engine.wait_for_text_indexing()?` before clearing the table. Pending edits
can make the clear fail immediately. Committed jobs reserve affected names
until acknowledged, including during rename and restore. Back up the entire
database before investigating a legacy queue that fails validation.

A successful table replacement takes effect immediately and survives
rollback. Use a disposable donor. Pending changes to either table,
queued sorter operations and WABI jobs prevent replacement. As in .NET
1.147, a skipped update, a missing-key removal or the overwrite policy
alone allows the transfer to proceed. See the
[restore cases](_docs/okf/porting-results-1.147.md#замена-после-обращения-к-отсутствующему-ключу).
On Windows, `./tools/check.ps1 -TableMaintenanceOnly` checks WABI queue
protection, draft edits, HNSW ownership, clearing, retry after a missing or
empty source, block edits, the destination's overwrite policy, unchanged
commit participants and successive transfers. A write to a consumed donor
name can create an empty table even when the requested key is absent.
Before retrying, verify the destination and the donor's expected contents
under the same reservations. See the [batch marker example](_docs/DBreezeRust_skill.md).
The [restore checks](tools/restore-guard.ps1) run together with `-All`.

The public GZip decoder reuses a per-thread DEFLATE workspace for plain
headers. On Windows AMD64 the measured cost is 47,552 bytes per active
decoder thread until thread exit. Output size limits still apply across
all members. See the [allocation measurements](_docs/okf/benchmarks.md#временные-буферы-и-слияние).

After a crash, reopen the original database with its original storage
configuration. The engine validates all participants before clearing
rollback markers. Normal startup recycles the transaction journal after
recovery. Registered databases retain the identities of their system
files. See [journal recovery](_docs/okf/journal.md).

Disk tables load primary trie nodes on demand. Call `tx.verify_table(name)?`
for a full primary index walk. Scope rows, iterators and nested table views
so they release file handles before the next engine opens the same directory.

Since 0.5.0, all files of one engine share a read cache. The default limits
are 8192 pages of up to 4096 bytes each and 8192 decoded trie nodes.
Use `DBreezeEngine::with_cache(config, options)` to tune either limit and
`engine.cache_usage()?` to sample resident entries. These limits exclude
transaction drafts, old versions retained by readers and pinned results.

Use `tx.select::<_, V>("t", key)?` for a normal point lookup. A committed
row retains the record address without keeping a snapshot of the table.
The first full read caches the value at that address. Repeat the lookup
if the key moves. To retain the exact version found during lookup, use
`tx.select_snapshot::<_, V>("t", key)?`. Both calls see your own edits.

On local disk, an explicit snapshot or cursor can keep a table version alive. Saved
pages for old readers have a separate allowance of 1 MiB per version and
4 MiB per engine. When either allowance runs out, that version's saved
pages move to a private temporary file beside the table. Reserve disk
space for the pages overwritten during each retained version's lifetime.
The last reader releases the file. Release the transaction promptly once
you have an owned value. See the [point lookup tests](_docs/okf/point-select-1.148.md).

**Preview migration.** Replace `tx.select(...)?.pin_snapshot()` with
`tx.select_snapshot(...)?` when you need the original version. If another
writer has already replaced the selected version, late pinning of a
committed point row makes subsequent storage reads fail. Already cached
value bytes remain available.

Local disk writes use a 1 MiB append buffer per table. Primary write nodes
share a soft 16 MiB budget across the engine. Large random loads may benefit
from a larger budget, e.g. `engine.set_draft_node_budget(96 * 1024 * 1024)?;`.
This budget excludes draft metadata, already committed ranges being
overwritten, RKS queues and snapshots. Allow temporary files in the table
directory and enough disk space for the draft and the growing table during
commit. Spilling does not publish changes or prevent a full rollback.
See the [Windows measurements](_docs/okf/disk-draft-1.147.md).

Reserve every table in a multi-table write before reading values that will
affect that write. By default, attempting to extend the write set terminates
the transaction and rolls back its pending changes. Since 0.3.0, use
`Configuration { ..Default::default() }` to pick up the new default for
`notify_ahead_when_write_table_possible_deadlock`. Disabling it permits
incremental reservations with deadlock detection.

Version 0.4.0 adds Biser JSON and tuple dictionaries. The default Biser
dialect preserves the escaping used by DBreeze.Net8. For standard JSON
strings use the strict encoder and decoder together. Choose ISO dates
for pre-1970 values and sub-millisecond precision. Tuple dictionaries
take an application codec when serializing entries.

Version 0.6.0 adds seeded FastRandom, DBreeze's combined MurmurHash3
outputs and in-memory Bloom filters under `dbreeze::utils`. For integer
Bloom filters specify a secondary hash with `BloomFilter::with_secondary`.
The default integer callback reproduces the reference error on first use.

Version 0.7.0 adds the RemoteInstance v1 handler, low-level file commands
and lazy initialization through `DBreezeRemoteEngine`. Use a private data
directory and a trusted transport. The handler implements the request and
response protocol. It does not open a network listener. The pipe example
in `examples/remote_handler.rs` adds length framing for the test client.

Version 0.8.0 adds `ResourceSettings`, batch resource operations, and
ordered prefix scans. A memory-only value can override a durable value.
Prefix scans enumerate durable names, while point reads also see names
held only in memory. Each resource write commits independently.

Version 0.9.0 adds `utils::BytesProcessing`, `utils::StringProcessing`,
`utils::ByteListComparer` and the `utils::LittleEndian` trait. Use
`Encode` and `Decode` for standard database values. The utilities cover
legacy dates, fixed columns, raw double arrays and explicit byte order.

Version 0.10.0 defers table creation and reservation for RandomKeySorter
until flush. Object indexes and identity counters use the same buffer.
Flush explicitly before looking up a new index in the current transaction.
Use `objects::ObjectWrite` and `object_insert_with_options` for selective
index updates, old values, and replacement addresses.

Version 0.11.0 exposes the byte-level `storage::StorageLayer` with
one- through eight-byte pointers, prepared writes, rollback and recovery.
Use it only for dedicated storage files. For DBreeze databases open the
engine, which owns the schema, trie roots and transaction journal.

Version 0.12.0 adds `liana_trie::LTrie` for direct use of an isolated trie
on top of `Storage`. It supports byte keys, partial reads and writes,
dynamic blocks, ordered scans and two-phase commit. This interface keeps
all keys in memory. Use the engine for large tables and nested databases.

Version 0.13.0 adds configurable WABI blocks, logical query expressions,
document ranges and commit-time text indexing. Results default to descending
internal document IDs. When editing the same document multiple times in one
transaction, use `text_batch` for cumulative updates. The individual .NET-style
methods can supersede an earlier pending edit to the same ID.

**Avoid null destinations in ChangeKey.** The .NET 8 reference can report
success with an all-zero pointer while deleting the old row. The Rust
`change_key` method rejects a null destination. Only use
`Transaction::change_key_net8` when you intend to reproduce that deletion.
A zero-length byte array is a valid, distinct key.

For CLR double arrays use `BytesProcessing::doubles_to_bytes_from_array`.
The reference silently returns zero bytes for 536,870,912 doubles. The
explicit `doubles_to_bytes_net8` method reproduces this loss. Check the
size with `double_array_byte_count_net8` before using that method.

Use `Net8JsonDecoder` for the .NET reader's cursor behavior, UTF-16
names and Decimal rounding. The reference can stop inside a string when
skipping an array or object. Use `JsonDecoder` for reliable skipping.
Time parsing is limited to tested invariant forms.

For Biser JSON the 0.44.0 `Net8JsonEncoder` preserves UTF-16 names,
the first GetJSON snapshot and shared style settings. It can produce
invalid JSON for empty property names or non-finite numbers. Use
`JsonEncoder::strict` for standard JSON. Pass a one-shot iterator to
`add_list` to avoid the DLL's double enumeration.

In 0.44.0 `Net8Encoder` supports nested writers and repeated copies of
the encoded bytes. `Net8Decoder` can append to a list, a set or a map.
Use `Decoder::get_collection` to restore all displaced bytes. The .NET
reader can swap fields or skip the end of a collection of byte pairs.
Rust rejects attempts to read past this boundary.

Version 0.44.0 extends `Net8Decoder` to JavaScript Biser fields. It
preserves the DLL's defaults for missing values and its byte order
markers. Prefer `Decoder` for validating JS data. When writing a date,
pass UTC ticks or the resolved offset at that instant. Rounding the last
fraction of a millisecond of year 9999 can produce an unreadable date.

In 0.43.0 the exception constructors accept unpaired UTF-16 units through
`from_utf16`. Use `message_utf16()` to retrieve them. For the registration
error, both reference-compatible factories report a format error if the
cause text contains unescaped braces. Use `with_source` to retain the
original error independently of these factory rules.

Version 0.42.0 adds `Row::key_net8()`, `Row::value_net8()` and
`DataTypesConvertor::convert_back_net8` for CLR defaults, nullable fields
and stored key conversions. A missing row and a null i32 payload both
produce 0 through value_net8. Check exists() for presence and value_bytes()
for a null payload. Point lookups retain the requested key in Row.key.
Use key_net8() for the decoded key, which can differ after rounding or
character replacement. The 35 type_* methods return local Rust TypeId
values. Reassigning the public CLR type markers is unsupported.

Use the eight public enum types directly for named values, or
`data_types::EnumValue<E>` for CLR flags and unnamed numbers. Applications
can implement `DbEnum` with the exact underlying integer type. The default
.NET converter rejects populated nullable enums in standalone fields.

For binary Biser fields, `Decoder::get_net8` matches the .NET getters for
truncated numbers, default values and cursor movement. Use `Decoder::get`
to reject malformed fields and preserve the cursor on errors. Standalone
collection codecs with the `_net8` suffix also preserve partial results and
the reference's final null blob in a string-keyed dictionary.

The 0.43.0 object array helpers dispatch on boxed scalar types and keep
custom callbacks local. Use `DataTypesConvertor::custom_value` for a binary
serializer that may return a null byte array. `box_encoded` preserves an
application codec when erasing its type. See the [examples](_docs/DBreezeRust_skill.md).

In 0.42.0, a non-null CLR text wrapper with a null string contributes zero
bytes to an object array and retains the index. Earlier Rust builds could
drop a secondary index built from that wrapper. Review primary records and
check for conflicting keys before repairing missing secondary indexes.
A null object still drops the index. Variable-width components have no
automatic separators.

**Decimal key compatibility in 0.41.0.** Older Rust builds can produce
different bytes from the .NET reference near powers of ten. Before updating
a decimal-key table, scan a copy with `select_forward::<Vec<u8>, _>`
using the original value type and check each raw key with
`DecimalBits::is_canonical_key`. A typed lookup may miss a legacy key.
Review duplicate numeric values before considering any rewrite.

For CLR text that contains unmatched surrogates, use `Utf16String` or
`DbText<E>` with `DbAscii`, `DbUtf8` or `DbUnicode`. The latter preserves
a null value independently of an empty string. `Utf16Unit` represents
one CLR char. Distinct raw inputs can produce identical keys when the
encoding replaces unsupported characters.

Version 0.41.0 supports WABI input from .NET UTF-16 code units through
`Utf16Document`, `text_stage_utf16`, `text_stage_utf16_deferred` and
`TextBlock::block_utf16`. Use `TextCasing::from_culture_name` with the
original CultureInfo.Name when opening an index. Unknown names return
`None`. Wait for deferred changes before editing the same document again.
Even with table reservations, a second update can read the prior index.

Version 0.40.0 adds exact integer results for byte array and list
comparisons, optional array inputs for pointer and search operations,
overlapping copies via `copy_inside_self`, and string search with a
fallible encoder over raw UTF-16 code units.
Use `BytesProcessing::index_of` to find a nonempty binary pattern.
Use `StringProcessing::replace_multiple_utf16` when replacements can
split a surrogate pair. `BytesProcessing::fixed_size_column_utf16`
encodes into a fixed buffer and preserves complete UTF-8 characters.

Version 0.39.0 distinguishes absent CLR byte arrays, empty slices and
null scalar fields. Use `FromDbBytes::from_optional_db_bytes` and
`LittleEndian::from_optional_db_le`. Use `FieldError::from_io`
to inspect the corresponding exception class on invalid field input.

In version 0.38.0, ordinary scans open on the first iterator step. Call
`Scan::pin_snapshot()` to capture the version at creation. Merged scans
use a heap. Equal keys follow source
order in both directions. Width is checked on the encoded form of each
decoded key. Handle errors on every iterator step. An empty start key for
StartFrom, SkipFrom or a range with leading rows on an existing table
returns InvalidInput on the first step. Omit the start bound to read from
the beginning of the scan.

Version 0.37.0 supports MJSON and XML for Guid, Decimal, DateTime, UTC
timestamps, DateTimeOffset, TimeSpan and nullable arrays. Use DbByteArray
for nested byte[] fields. Use MJSON for DateOnly and TimeOnly because
the reference XML serializer writes empty tags for both. In .NET XML,
ordinary whitespace-only string content can read back as an empty string.
Inspect serialized_object() before rewriting an existing record.

Version 0.36.0 refreshes external coordinates on each HNSW query. The
new [nullable vector readers](_docs/okf/vector.md) distinguish absent
IDs, missing payloads and corrupt links. Use `tx.verify_vector_table(name)?`
to inspect the graph and count ID keys with conflicting coordinate formats.
Keep one mode and seed per
table. See the [DBreeze.Net8 report](_docs/okf/net8-observations.md)
before changing quantization or writing external ID 4294967295.

Version 0.35.0 preserves [.NET object field order](_docs/okf/objects.md)
and reuses fixed block capacity. The [nullable block methods](_docs/okf/storage.md)
distinguish null from an empty payload. The overwrite restriction stays
active on its open table across transactions. Use `object_get_nullable` for null entity
fields and `object_remove_checked` to validate ownership before deletion.
For replaying `ObjectInsert` call sequences, see the documented
[risks of .NET index loss](_docs/okf/net8-observations.md) before using
`object_insert_net8`.

Version 0.34.0 adds UTF-16 code units to binary Biser, JS streams and
[Biser JSON](_docs/okf/biser-json.md). The default collection reader restores
all items. To reproduce the loss of leading bytes in DBreeze.Net8 collections
use `get_octet_collection_net8`. For byte payloads choose a byte array field.
[Text indexing](_docs/okf/text-search.md) now considers UTF-16 boundaries
when comparing a second edit with the last committed words. For repeated
lookups on a nested root, inspect `view.point_cache_usage()?`. Up to 4096
decoded nodes share the cache for that root.

Version 0.33.0 reads [nested tables](_docs/okf/nested.md) one branch at a
time. Single-record edits also update a branch and can patch the 64-byte
parent slot in place. Use `view.validate()?` to check a complete slot.
Use `view.pin_snapshot()` to retain the opening version across commits.
Open a fresh view to see newly committed keys. A previous point lookup
can retain nodes even when a new scan sees different keys.

Version 0.32.0 follows DBreeze.Net8 when an existing record is overwritten
before its first lazy value read. To keep the earlier Rust behavior, call
`tx.select_snapshot(table, key)?` or `Scan::default().pin_snapshot()`. The first full
read still caches the value. Top-level direct reads preserve the selected bytes.
For numeric keys, review the [observed ordering and precision limits](_docs/okf/net8-observations.md).
See [transaction visibility](_docs/okf/transactions.md) and the
[executable Rust examples](_docs/DBreezeRust_skill.md).

Version 0.31.0 matches the key converter and object index boxing rules
of DBreeze.Net8. Use 0u8 or 1u8 to read old standalone bool keys.
To find a nullable component written by an older Rust version, pass
its full encoded bytes explicitly. Propagate write errors or roll back
the transaction. A null partial value or an oversized key during a write
can undo earlier edits to that table alone. See the [rollback tests](_docs/okf/transactions.md).
The [API inventory](_docs/api-map.tsv) now records input counts and digests
for 32 byte conversion overloads.

Version 0.30.0 adds connection-scoped ownership to RemoteTablesHandler.
Use one `handler.connection()` per transport connection. A failed close
or delete consumes the local handle. Check the recovered state after a
commit error. See the [transport failure tests](_docs/okf/remote-failures.md)
for both clients. Recovery now checks committed participant roots before
clearing their rollback markers. Windows table paths and MJSON struct fields now use
the Unicode case comparisons of the reference runtime.

Version 0.29.0 aligns TurboQuant arithmetic, HNSW batch construction,
replacement of external IDs and ties in single-worker results with the
reference runtime. Run `./tools/vector-quality.ps1` for exchanges and
recall against exhaustive search. Use separate transactions for deletion
and reinsertion when working with the .NET engine. A second commit on the
same .NET transaction can leave the entry node unchanged.

Version 0.28.0 adds explicit recovery of pending text changes after an
interrupted queue write. Call `engine.recover_pending_text(table)?` outside
a transaction for known text indexes. Match `Configuration.text_casing`
to the original .NET writer. The Invariant (default), Standard and Turkic
profiles affect WABI and DataAsTree. Files do not contain a culture tag.
Use `..Default::default()` for configuration literals or specify the new
field explicitly. Check affected Unicode terms when upgrading old indexes.

Version 0.27.0 aligns the numeric LockMode values with .NET (Exclusive 0,
Shared 1). Reading a String now replaces malformed UTF-8. For strict input,
read Vec<u8> and validate it with std::str::from_utf8. The API checker
compares 68 enum constants against the pinned DLL. New tests cover nullable
MJSON byte arrays, concatenated GZip streams, WABI callbacks and rollback
of the first insert into a nested table.

Version 0.26.0 changes `Row.table_name` to `Option<Arc<str>>`. Only merged
scans supply a source table. It adds suffix reads, mutable raw row reads,
and cross-engine checks of prepared root links, file replacement and
the exact bytes sent by a remote client.

Version 0.25.0 adds scalar field conversions, DecimalBits for signed zero
and Biser collection visitors. Use `js_add_ulong` for range checking.
The explicit `js_add_ulong_net8` reproduces the unchecked .NET cast.

Version 0.24.0 checks schema changes, nested queries, collection updates,
file replacement and WABI migration against DBreeze.Net8. **Renaming a
table replaces an existing destination.** Use `rename_table_if_absent`
to reject a collision. `get_physical_table_path` returns None for memory
tables even when schema metadata displays a numeric name.

Version 0.23.0 allows local writers on disjoint tables to prepare data in
parallel. Journal decisions and publication remain serialized. Rollback no
longer waits for another writer's disk flush. Run `tools/journal.ps1` for
recovery tests and `tools/writers.ps1` for Windows Release measurements.

Version 0.22.0 adds raw nested roots, typed raw rows, staged trie nodes,
reference-aware graph copying and Bloom delegate compatibility. The API
inventory records Rust equivalents and remaining behavioral limitations.

Version 0.21.0 adds the public TransactionsJournal, marker isolation across
concurrent commits and literal legacy journal names. Run `tools/journal.ps1`
for cross-engine recovery before and after the commit decision.

Version 0.20.0 adds directional LianaTrie iterators, prefix depth, standalone
transaction participants and checked usage counts for open tables.
Run `tools/trie.ps1` to compare them with the reference assembly.

Version 0.19.0 adds DBreeze reader/writer locks, named diagnostic counters
and synchronous and asynchronous Brotli exchanges. Limit decompression output
explicitly. Run `tools/sync.ps1` and `tools/brotli.ps1` to check the pinned DLL.

Version 0.18.0 adds a persistent deferred WABI queue and background indexing.
After committing, drop the transaction before calling
`wait_for_text_indexing()`. The user table and queue use separate commits.
See `tools/search.ps1` for queue replay tests.

In 0.45.0, status observers read the first failure and the beginning of
disposal without acquiring the storage lock. A remote transport can read
`EngineStatus` inside a request. Reading status on a lazy engine leaves
the connection unopened. Wait for drop to finish before reopening files.
Use `Configuration::net8()` for disk storage with an initially empty
directory and an inactive backup. Supply a directory before opening.
The Rust default remains in-memory storage. The string constructor
rejects empty and whitespace-only paths. See `tools/transactions.ps1`
for configuration and lifecycle comparisons with DBreeze.Net8.

For synchronized resources, `select_net8` and `select_many_net8` provide
CLR defaults and batch ordering. `select_starts_with_net8` reads lazily.
Changes between steps can expose a mix of old and new values. Use
`select_starts_with` for a consistent snapshot. `Resources::dispose` closes
the shared resource store independently of transactions on user tables.

The reference `FastRandom::next_float` can round to 1.0. Use
`next_below(len)` for a nonempty array when its length fits in i32.
Bloom filters with explicit dimensions accept NaN in the reference
constructor. Validate fractional rates before passing them to the filter.

In 0.47.0, use `Net8LTrieRow` to port code that changes public row fields
or nullable links. Calling `row.into_net8()` preserves the payload address.
For ordinary reads, prefer `get_key` and avoid manually editing offsets.
The raw trie accepts `Net8StorageLayer` for .NET commit ordering. Always
prepare before finishing a two-phase commit. Writes made between prepare
and finish can disappear on reopen in this mode.
Use `add_net8` and `add_partially_net8` when porting raw calls with nullable
keys. Both can roll back earlier writes on invalid input. A null destination
in `change_key_net8` deletes the source. Store dynamic block addresses in the
same table. The CLR array overloads use only the table's pointer width and
can treat different byte arrays as the same address. `tree.edit_root()`
provides exclusive LTrieRootNode writes. Call `rollback()` explicitly after
an error in that editor, especially after renaming a key. The direct trie can
replace existing values without rebuilding the key index. Use
`./tools/trie-alloc.ps1` to measure a single update and commit.

In 0.46.0, tuple dictionaries expose the CLR prefix overloads via
`get_by_key_start_net8` and `remove_prefix_net8`. Use the typed prefix
methods for ordinary lookups. The reference can ignore trailing parts of
an overlong prefix. Keep `deserialize` for atomic replacement. Explicit
`deserialize_net8` can lose earlier data on a decoder error.

For mutable CLR type registrations, pass a dedicated
`data_types::Net8DataTypesConvertor` to `object_get_new_identity_net8`.
A bad redirect can change the pending counter before returning an error.
See [type registration](_docs/okf/data-types.md) for initialization,
nullable boxing and rollback.

For direct byte operations, `Net8StorageLayer` accepts signed lengths
and can retain a `StorageBuffer` until flush. Only use shared buffers
when their later edits must affect pending writes. The standard
`StorageLayer` copies borrowed input and checks pointer widths.
See [direct storage](_docs/okf/storage-layer.md).

Use the default lock types for scope-based release. For clients that
explicitly pair each Enter and Exit, `Net8ReaderWriterLock` and
`Net8ReaderWriterSpinLock` reproduce the reference ownership errors.

Version 0.17.0 adds continuous IBP recording through `Configuration.backup`,
ordered restoration and progress callbacks. Start with a new database or
an offline baseline. Replay into a dedicated folder. See `tools/backup.ps1`
for cross-engine recovery tests.

Version 0.16.0 adds typed XML, MJSON and custom serializer wrappers, named
DBreeze errors and the three text encodings. `DbUtf8` is now a distinct
type. Use `DbUtf8::from(text)` for existing String values. Validate custom
schemas against the .NET application before using shared files.

Version 0.15.0 adds `vector::VectorTableParameters` and `NeighbourSelection`.
Set one worker for reproducible graph construction. HNSW now extends
existing buckets and stores protected links in the .NET node format.
The first graph uses the simple rule even when the heuristic is requested.
Filtering happens after choosing candidates, so deleted nodes can leave
fewer results than requested. See `tools/vector.ps1` for cross-engine tests.

Version 0.14.0 adds `data_structures::DataAsTree` and `TreeNode` for
hierarchical records, name indexes and lazy payloads. Use automatic IDs
and UTF-8 names up to 255 bytes for reliable interchange.

```rust
use dbreeze::DBreezeEngine;
fn main() -> dbreeze::Result<()> {
    let engine = DBreezeEngine::memory()?;
    let mut tx = engine.get_transaction()?;
    tx.insert("users", 1_i32, "Alice")?;
    tx.commit()?;
    let row = tx.select::<_, String>("users", 1_i32)?;
    assert_eq!(row.value()?.as_deref(), Some("Alice"));
    Ok(())
}
```

Build from source with Cargo (edition 2024). Run `cargo test --locked` and
`cargo clippy --all-targets -- -D warnings`. Only test binaries should enable
the optional crash-tests feature. Release archives include compiler and target
information, the library, dependencies, and a sample consumer. Use the same
Rust compiler and target as the package.

```text
rustc --edition 2024 -O --extern dbreeze=libdbreeze.rlib -L dependency=deps interop.rs
```

The example accepts create, extend and verify followed by a disposable database
directory. Use a fresh directory for create. The release tooling verifies raw
Ed25519 signatures against the original trusted public key. Unsigned archives
are development builds.

In 0.48.0, `remote::Net8RemoteInstanceCommander` exposes CLR file positions,
array offsets, counts and explicit close. It preserves the original UTF-16
name for comparison. Drop sends nothing. After an ambiguous close or delete,
end the connection to avoid releasing another owner's handle. The engine
continues to use the checked transport. See the [v1 protocol](_docs/okf/remote.md).

Use `liana_trie::Net8DirectRow` for direct construction over a mutable
raw row. See [typed rows](_docs/okf/direct-trie.md). The explicit
`insert_table_net8`, `select_table_net8` and `get_table_net8` methods
reproduce wrapping slot offsets. Oversized indices can overwrite another
slot. Use the checked methods for normal reads and writes.

For an in-place `insert_part` within an existing non-null value, the
transaction tracks the changed ranges and retains the original pointer.
The overwrite setting can force full inserts to append. It does not prevent
`insert_part` from reusing an address, including growth within reserved
space. Growth still assembles the whole value. Run
`./tools/partial-alloc.ps1` for the disk allocation comparison.

Both `Transaction::change_key_net8` and `NestedTable::change_key_net8`
delete the source for a null destination. Use `change_key` to reject it.
A self-rename allocates a fresh address. For explicit control over
the overwrite setting across transactions see
[nested table handles](_docs/okf/nested.md).

Version 0.49.0 adds CLR collection replacement semantics and explicit
reference identity for empty byte-array keys. See [nested collections](_docs/okf/nested.md).
The [sorter](_docs/okf/objects.md) can retain a shared `StorageBuffer`
value until the corresponding table is flushed. The ordinary insert
methods take a snapshot at insertion.

Use `Net8TransactionsJournal` for a [standalone journal](_docs/okf/journal.md)
with its own sequence. A retry can repeat callbacks that already succeeded. Rust
preserves the engine's active remote journal when a second instance opens.
In .NET a second instance can prevent a later two-table commit.

For [block storage](_docs/okf/storage.md), pass `None` on first allocation.
The CLR fixed-address method can return an unusable input array even
when it allocated a new link. The explicit `_net8` methods accept byte
arrays for compatibility. The checked methods accept a `BlockAddress`.

For CLR object inputs, use `Net8Object` and `object_insert_nullable_net8`.
The [object tests](_docs/okf/objects.md) compare null fields, mutable keys,
identity counters, index removal and fixed addresses. Keep index numbers
in 1..=255 and rebuild secondary indexes after an error. CLR replay can
reproduce orphaned keys when deleting an updated object. Use
`object_remove_checked` to verify ownership of all indexes.

Use `DataAsTree` for hierarchical records. `Net8DataAsTree` replays the
[CLR tree behavior](_docs/okf/data-tree.md), including records left by
a failed single child insert. Roll back on any write error. Use
`get_children` for the structural child list.

For [nested table access](_docs/okf/nested.md), explicit read handles
can retain a slot's overwrite policy. Always roll back after a failed
`get_table_net8` call on a writer. With a null key the CLR may reset
only the nested root, leaving more keys than the stored count. Use
`get_table` for normal access and `NestedRead::validate` to check the index.

Version 0.50.0 adds [CLR vector options and calls](_docs/okf/vector.md).
Use `Net8VectorTableParameters<T>` and the `vectors_*_net8` methods for
first-use binding and in-place normalization. Local MSE writes reconstructed
coordinates into the input arrays. The ordinary methods preserve your
arrays and use the deletion flags in the current snapshot.

Use `verify_vector_table` to check the node directory after a failed
write. When using the .NET engine, dispose the transaction after a vector
rollback. A later commit in that transaction can persist an incomplete
graph. The [reference report](_docs/okf/net8-observations.md) includes
the affected operations and the results after reopening.

For [CLR text queries](_docs/okf/text-search.md) use
`tx.text_search_table_net8(name)?`. Set the external ID bounds before
reading the first result and pass `false` for `ignore_empty` when joining
a composite expression. Create a fresh builder to reset the word cache.
Use `WabiStreamCrypto::from_hex_net8` for UTF-16 key parameters.

For CLR write visibility use `text_insert_net8`, `text_append_net8`,
`text_remove_net8` and `text_remove_all_net8`. A new ID is visible before
commit with an empty set of indexed words. In the .NET reference dispose
the transaction after a text commit or rollback. Reusing the transaction
can lose word lists or subsequent writes. The Rust engine clears the
pending document IDs after each cycle.

Use the strict GZip and Brotli decoders to detect incomplete input.
The [CLR-compatible Brotli methods](_docs/okf/utility-compatibility.md)
can return a prefix on EOF and take ownership of one stream. File calls
preserve existing output on invalid levels and pre-cancellation.

For [resource batch ordering](_docs/okf/resources.md) across cache eviction
call `engine.resources_net8()?` before the first access. The engine then
retains names, including misses, while limiting the value cache. Use
`resources()` alone to bound the normal hit and miss caches.

The [type inventory](tools/api-types.tsv) pairs .NET reflection data with
Rust type arguments checked by rustc. A type's coverage in the
[API map](_docs/api-map.tsv) depends on all its declared public members.
See the [verification rules](_docs/okf/compatibility.md) for limitations.

Version 0.111.0 shares the last page of the MEMORY address history
across commits. Each snapshot reads its own prefix. Writers that need
different offsets at the same position keep separate pages.

Version 0.110.0 can replay MEMORY header links over large values without
copying entire records. The CLR reader can take a partial slice across
pages, a record boundary and a reconstructed node. See the [limits on
private views](_docs/okf/transactions.md) before using noncanonical links.

Version 0.109.0 reads and updates WABI tables with signed encryption
markers through the CLR-compatible methods. Positive markers require
a configured transform. See [the file format](_docs/okf/text-search.md)
before using an index created with a nonstandard marker.

Version 0.108.0 allows an internal table transfer while other transactions
read or write unrelated tables. Reserve the donor and destination together.
File paths still require an exclusive maintenance window. See the
[transfer rules](_docs/okf/scheme.md) before opening a restored file in .NET.

Version 0.107.0 checks the active transport when opening an additional
remote transaction journal. Failed opens leave the engine's original
journal available. Successful handles share its writer and release
their own remote references on disposal.

Version 0.106.0 validates edge lists without constructing a graph
for soft deletions. The allocation benchmark in
[`tools/vector-remove-alloc.ps1`](tools/vector-remove-alloc.ps1)
uses a fixed 10,000-node MEMORY table.

Version 0.105.0 checks every bucket entry when opening a CLR vector
graph. Native counts still read just the bucket directory. Avoid
mixing raw node deletions with graph operations in one transaction.

Version 0.104.0 groups vector removals by bucket and upgrades missing
or null protected-edge dictionaries when rewriting legacy nodes.
The native method validates the batch first. With `vectors_remove_net8`,
roll back on a missing-node error to avoid committing earlier deletions.

Version 0.103.0 reconstructs MEMORY updates across up to 8,192
relocations. A single append-only nested table may use a larger source
when the reconstructed CLR image still fits in 1 MiB.

Version 0.102.0 stores runs of individual MEMORY deletions when record
addresses and tail positions advance at a constant stride. The 256 history
entries are shared between runs and nonempty clears. Tests cover forward
and reverse deletion, including reinsertion, with up to 5,000 rows.

Version 0.101.0 stores a single history entry for a logical clear of a
plain MEMORY table or a nested table in slot zero. CLR direct reads now
cover clears and refills of up to 5,000 rows in the compatibility tests.
The history has room for 256 operations, including individual deletions.

Version 0.100.0 reconstructs [MEMORY root addresses](_docs/okf/transactions.md)
after a committed logical clear and refill, including a nested table in slot
zero. This version covered up to 256 removed records, shared with individual
deletions. Regular record links work independently of this limit.

Version 0.99.0 extends `vectors_insert_ieee_net8` to local f32
[TurboQuant](_docs/okf/vector.md) tables. The CLR readers preserve NaN
payloads written by both codecs. Ordinary Rust methods reject NaN norms.

Version 0.98.0 adds `vectors_insert_ieee_net8` for reproducing .NET 8
normalization of raw inline coordinates. It can persist NaNs and signed
zeros when the norm overflows. [HNSW compatibility](_docs/okf/vector.md)
covers writing, extending, deleting and searching these graphs.

Version 0.97.0 reads graphs containing [NaN coordinates written by
DBreeze.Net8](_docs/okf/net8-observations.md). CLR-compatible HNSW
queries use the same ordering for mixed NaN and finite distances during
traversal and final ranking. The ordinary Rust search rejects NaN.

Version 0.96.0 distinguishes [empty and null HNSW arrays](_docs/okf/vector.md).
The CLR adapters accept zero-dimensional coordinates. Raw vector rows use
the Windows .NET 8 Fastest GZip encoding. The ordinary Rust insertion API
still rejects empty vectors and non-finite norms.

Version 0.95.0 shares the [WABI update timestamp](_docs/okf/text-search.md)
across registered tables during an indexing pass. An edit that leaves all
search terms unchanged only creates the document roots on a fresh table.
The bitmap roots and counters appear when a table in the transaction
actually changes. A deferred batch has its own update timestamp.

Version 0.94.0 reads [MEMORY header offsets](_docs/okf/transactions.md)
in split trees with more than 4,096 records. The replay borrows current
keys in one pass over the directory. The 1 MiB source limit and the
4,096-node limit still apply to this reconstruction.

Version 0.93.0 reconstructs [MEMORY header reads](_docs/okf/transactions.md)
after the last key is removed individually. The CLR reader preserves the
empty leaf and its slots through a refill, including a single nested root.

Version 0.92.0 reads extended [WABI word references](_docs/okf/text-search.md)
and legacy bitmap headers through the CLR query API and the pending
marker reader. Ordinary Rust queries and direct batches retain strict
validation.

Version 0.91.0 assigns [WABI word references](_docs/okf/text-search.md)
in document and marker order. Bitmap updates preserve the serialized order
of existing dictionary entries and reuse vacated positions as in .NET 8.

Version 0.90.0 adds signed CLR lower bounds to
[rectangular array copies](_docs/okf/deep-copy.md). Coordinates, empty
dimensions and aliases survive the copy.

Version 0.89.0 preserves [MEMORY node positions](_docs/okf/transactions.md)
for CLR header reads after key removal and reinsertion. A commit containing
only removals can share its end offset with the previous commit.

Version 0.88.0 adds [table replacement checks](_docs/okf/net8-observations.md)
that cover idle close, stale counts and the first write after replacement.

Version 0.87.0 carries the [SmallestSize](_docs/okf/brotli-experiments.md)
parser and distance cache across automatic flushes. Regression tests include
repeated bytes and multilingual text at buffer boundaries.

Version 0.86.0 extends [SmallestSize](_docs/okf/brotli-experiments.md) to a sliding
4 MiB history and partitions literals, commands and distances in double precision.

Version 0.85.0 adds two-pass [Brotli command selection](_docs/okf/brotli-experiments.md)
and maintains the match history across 256 KiB input blocks in the first window.

Version 0.84.0 refines the [SmallestSize literal partition](_docs/okf/brotli-experiments.md)
and histogram costs for Brotli streams starting at nonzero offsets.

Version 0.83.0 adds zero-based rectangular arrays to [deep copy](_docs/okf/deep-copy.md).
The copier preserves empty dimensions, shared references and CLR traversal order.

Version 0.82.0 reuses bounded per-thread buffers for the CLR GZip
encoder. Each call writes an independent member and returns an owned
byte vector. See [compression and allocation checks](_docs/okf/compression.md).

Version 0.81.0 preserves [WABI searchables](_docs/okf/text-search.md)
in CLR order, including appended words, split surrogate pairs and the
compressed pending and committed records.

Version 0.80.0 handles NaN and infinity in CLR vector queries, including
the updated coordinates and the ordering of tied hits. Ordinary Rust
search and insertion still require finite coordinates.

Version 0.79.0 matches the CLR vector search for queries shorter or
longer than a stored point, including in-place normalization, SIMD
load errors and empty graphs. See [HNSW queries](_docs/okf/vector.md).

Version 0.78.0 lets the CLR vector adapters search and enumerate stored
buckets with nonpositive insertion capacity. A subsequent CLR insert
still checks the original setting before normalizing the input.

Version 0.77.0 reconstructs [MEMORY header reads](_docs/okf/transactions.md)
after a value moves, including repeated replacements in one batch.
Regular and nested direct links continue to use native addresses.

Version 0.76.0 adds boxed jagged arrays to [deep copy](_docs/okf/deep-copy.md).
The shared array forms preserve repeated row references across both
typed and boxed roots, including rows supplied in the copy dictionary.

Version 0.75.0 validates HNSW bucket numbers in storage order and counts
live or deleted nodes without collecting the bucket metadata in a list.
An internal gap is an error. For a full integrity check, including missing
or unindexed nodes, use `verify_vector_table`.

Version 0.74.0 checks HNSW metadata separately from coordinate storage.
Counting or marking a node as deleted never calls the vector loader. A
second CLR graph opened before a search, removal or commit still sees
the previous bucket totals. See [vector compatibility](_docs/okf/vector.md).

Version 0.73.0 keeps [CLR vector counts](_docs/okf/vector.md) per
transaction, table and component type. After rollback, use `vectors_count`
or a fresh transaction to read the restored totals. The cached numbers
from `vectors_count_net8` cannot be written back by a later commit.

Version 0.72.0 tracks the nested overwrite policy for each memory insert
batch. The CLR direct reader reproduces a closed nested handle's exact
node capacity while keeping existing native row links valid.

Version 0.71.0 also releases idle server handles for native Configuration,
including remote tables with backup enabled. Local override files and
in-memory tables stay outside the remote queue.

Version 0.70.0 releases [idle remote tables](_docs/okf/remote.md)
in shared .NET configurations. An active transaction keeps its channel
across commits. After the handle closes, reopening uses the current
transport. All replacement channels must serve the same database.

Version 0.69.0 reconstructs [memory node addresses](_docs/okf/transactions.md)
after disabling overwrites between insert batches on a main table.
The compatibility reader accounts for relocated nodes and exact label
counts. Native row links keep their original addresses.

Version 0.68.0 recognises typed and nullable arrays inside DbObject
without manual registration. The [graph copier](_docs/okf/deep-copy.md)
preserves shared mutable arrays across boxed and typed references.

Version 0.67.0 adds separate RemoteInstance connections to the
[standalone transaction journal](_docs/okf/journal.md). A new handle
uses the current communicator and the original relative folder. An
existing handle keeps its connection. Use a distinct database for
each replacement communicator.

Version 0.66.0 extends CLR-compatible MEMORY header probes to split
tables with up to 4,096 records. The replay limits apply only when
reconstructing a private header image. Regular direct links continue
to work on larger tables. See [direct reads](_docs/okf/transactions.md).

Version 0.65.0 uses ten block split iterations for buffered SmallestSize
data and scores literal contexts in double precision. The main 350 pairs
now have identical bytes. A separate [quality-11 corpus](tools/brotli_quality.py)
includes mixed binary data and English and Russian text with remaining
[encoding differences](_docs/okf/brotli-experiments.md). Both runtimes
can read these streams.

Version 0.64.0 adds explicit `BrotliFileMode::Create` for CLR file
adapters. This mode can clear an existing destination before checking the
compression level or cancellation. The default preserves existing output
on these early failures. See [file semantics](_docs/okf/utility-compatibility.md).

Version 0.63.0 preserves the original record extent when replaying
in-place updates in MEMORY. The explicit CLR reader uses the protocol 1
capacity after a value shrinks or grows back within its reservation.
See [direct read tests](_docs/okf/transactions.md).

Version 0.62.0 reduces allocation traffic for small consecutive MEMORY
commits. Published snapshots share completed groups of offsets and can
keep the previous rightmost leaf during an append. The [allocation
benchmark](_docs/okf/benchmarks.md) checks row counts and values after each trial.

Version 0.61.0 tracks the ends of consecutive insert batches in small
memory tables. Explicit CLR reads can reconstruct reused nodes across
commits and measure whether an offset-zero lookup fits. Ordinary direct
links still use the original row addresses. See [coverage](_docs/okf/transactions.md).

Version 0.60.0 reconstructs shared prefixes for explicit CLR direct reads
of the initial in-memory root. The temporary view replays branch splits
and relocation in insertion order. See [bounds and tests](_docs/okf/transactions.md).

Version 0.59.0 extends [direct read compatibility](_docs/okf/transactions.md)
for simple in-memory tables. An explicit CLR lookup inside the root can
read an isolated representation of the first leaf. Ordinary lookups keep
their existing address checks.

Version 0.58.0 checks the order of file errors in the Brotli adapters.
The [file tests](_docs/okf/utility-compatibility.md) compare both files
after each operation. Rust preserves existing output on early cancellation
or an invalid compression level. The .NET methods overwrite it.

Version 0.57.0 uses full-width counts and double precision for splitting
large Brotli Optimal blocks. The [compatibility tests](_docs/okf/utility-compatibility.md)
compare arrays, files and streams with .NET including the 1 MiB boundary
and mixed data crossing the 8 MiB history buffer.

Version 0.56.0 extends [Brotli Optimal](_docs/okf/utility-compatibility.md)
to large inputs. Arrays and MemoryStream adapters select H54 at 1 MiB.
Files and ordinary readers keep H4 across successive blocks. All 347
streams decode in each direction. Compressed bytes agree for 336 pairs.
Five Optimal and six SmallestSize pairs have different encodings.

Version 0.55.0 aligns the [Brotli Optimal](_docs/okf/utility-compatibility.md)
match search with the reference for inputs smaller than 1 MiB. Streams can
buffer up to 1 MiB of input before writing. Both engines read all 326 test
streams in each direction. Compressed bytes agree for 320 pairs, with six
differences in SmallestSize. Larger Optimal inputs can also differ.

Version 0.54.0 extends the explicit CLR direct-link reader for offsets
inside table headers on disk and in memory. Even a successful lookup at an arbitrary
address can decode unrelated bytes. Use `select_direct` with links returned
by the database to keep the root address check. [Deep copying](_docs/okf/deep-copy.md)
supports heterogeneous arrays of `DbObject` values. Register custom types in
the copy context to preserve shared nodes across erased and typed fields.

Version 0.53.0 adds copy-on-write data pages and an ordered index for
[in-memory user tables](_docs/okf/transactions.md). Readers that retain
snapshots also retain older versions of the affected pages. See the
[allocation measurements](_docs/okf/benchmarks.md) for updates and growth
at 10,000, 100,000 and one million rows.

The [GZip encoder](_docs/okf/compression.md) matches all 282 tested .NET
streams byte for byte. All 272 [Brotli streams](_docs/okf/utility-compatibility.md)
can be exchanged, with 12 compressed representations still differing.
The [vector iterators](_docs/okf/vector.md) defer execution until first use.
The FastRandom constructor uses the [system tick counter](_docs/okf/utilities.md)
on Windows and 64-bit Linux. Use an explicit seed for a repeatable sequence.

Run `python tools/api.py --summary` from the repository root to inspect
the saved coverage map and list operations with known gaps. This command
does not run the probes again.

Version 0.52.0 adds [detached LTrie rows](_docs/okf/direct-trie.md) and
editable root fields. Detached links address physical records. Re-read the
key to follow a value moved to a new address.

Shared settings can change [table placement](_docs/okf/engine.md) for
future opens. An existing table keeps its files and transport. For mixed
remote and local storage, preserve both sides when recovering a database.
When testing the .NET client, use a private working directory to avoid
[accidental deletion of local files](_docs/okf/net8-observations.md).

Version 0.51.0 adds mutable [backup progress events](_docs/okf/backup.md)
and UTF-16 ordinal archive ordering. A failed backup folder assignment
disables recording and retains the rejected path for inspection. Export
a fresh baseline after any gap in recording.

For [tuple dictionaries](_docs/okf/multikey.md) use `add_net8` with
one Option per key element and `Net8MultiKeyCodec` for late-bound
serialization. Its concurrent callbacks follow the lock boundaries of
the .NET release. Use the snapshot serializer for reentrant callbacks.
