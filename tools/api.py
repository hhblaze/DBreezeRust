"""Reproduce the audited API inventory. Coverage labels describe correspondence, not certification."""
import re
import collections
import hashlib
import json
import sys
from pathlib import Path
from subprocess import check_output, check_call
from functools import lru_cache
sys.dont_write_bytecode = True
import type_contracts
import api_evidence

root = Path(__file__).resolve().parents[1]
def summary(root):
    """Describe the saved inventory without starting the compatibility probes."""
    from itertools import zip_longest

    path = root / "_docs/api-map.tsv"
    rows = path.read_text(encoding="utf-8").splitlines()
    exports = (root / "tools/api.tsv").read_text(encoding="utf-8").splitlines()
    names = ["status", "rust", "kind", "declaring_type", "signature", "parameters"]
    if not rows or rows[0].split("\t")[:6] != names:
        sys.exit("Unexpected API catalog header")
    counts = collections.Counter()
    types = collections.Counter()
    partial = collections.defaultdict(collections.Counter)
    for i, (row, export) in enumerate(zip_longest(rows[1:], exports), 1):
        if not row or not export:
            sys.exit(f"Inventory length mismatch at export {i}")
        fields = row.split("\t", 6)
        reference = export.rstrip("\t").split("\t")
        if len(reference) == 3:
            reference.append("-")
        if fields[2:6] != reference or not fields[1]:
            sys.exit(f"Review API mapping at export {i}")
        status, _, kind, owner, signature = fields[:5]
        if owner == "DBreeze.Transactions.Transaction" and signature.startswith("Void RestoreTableFromTheOtherFile("):
            for name in ("restore_table_from_the_other_file_net8", "restore_table_from_the_other_file_replay_net8",
                         "read_replaced_table_net8"):
                if "Transaction::"+name not in fields[1].split(" / "):
                    sys.exit(f"Missing replacement mapping {name} at export {i}")
        if owner == "DBreeze.Transactions.Transaction" and signature.startswith("Void VectorsInsert("):
            if "Transaction::vectors_insert_repeated_net8" not in fields[1].split(" / "):
                sys.exit(f"Missing duplicate-ID mapping at export {i}")
        if owner == "DBreeze.Transactions.Transaction" and (
            signature == "Void Rollback()" or signature.startswith("Void VectorsInsert(")
        ):
            if "Transaction::enable_vector_cache_replay_net8" not in fields[1].split(" / "):
                sys.exit(f"Missing vector cache mapping at export {i}")
        if owner == "DBreeze.Transactions.Transaction" and signature.startswith((
            "Void Commit()", "Void Rollback()", "Void TextInsert(", "Void TextAppend(",
            "Void TextRemove(", "Void TextRemoveAll("
        )):
            if "Transaction::enable_text_cache_replay_net8" not in fields[1].split(" / "):
                sys.exit(f"Missing text cache mapping at export {i}")
            if "DBreezeEngine::with_text_queue_replay_net8" not in fields[1].split(" / "):
                sys.exit(f"Missing deferred text replay mapping at export {i}")
        if owner == "DBreeze.Transactions.TransactionsJournal" and kind == "Constructor":
            for operation in ("from_remote_replay_net8","recover_standalone_net8","recover_in_order_net8","recover_remote_in_order_net8"):
                if f"Net8TransactionsJournal::{operation}" not in fields[1].split(" / "):
                    sys.exit(f"Missing journal mapping for {operation} at export {i}")
        if status not in {"verified", "partial", "constant", "idiom", "pending", "field"}:
            sys.exit(f"Unknown status at export {i}")
        counts[status] += 1
        if kind == "Type":
            types[status] += 1
        elif status == "partial":
            method = signature.partition("(")[0].split()[-1].partition("[")[0]
            partial[owner][method] += 1
    type_contracts.check_saved(rows, root / "tools/api-types.tsv")
    print("Historical _docs/api-map.tsv, no new probes")
    print(f"{len(exports)} exports  " + "  ".join(f"{key} {counts[key]}" for key in sorted(counts)))
    print(f"{sum(types.values())} types  " + "  ".join(f"{key} {types[key]}" for key in sorted(types)))
    if partial:
        print("Partial members grouped by declaring type")
        for owner, members in sorted(partial.items()):
            print(f"  {owner}  " + ", ".join(name if n == 1 else f"{name} ({n})"
                                              for name, n in sorted(members.items())))
    raw = [line.rsplit("\t", len(type_contracts.TYPE_COLUMNS))[0] for line in rows]
    api_evidence.projected_rows(raw)


args = sys.argv[1:]
if "--help" in args or "-h" in args:
    print("Usage: python -B tools/api.py [options]")
    print("  --summary  Read the historical catalog without running probes.")
    print("  --surface  Check the public API without running behavioral probes.")
    print("  Select one or more probe groups to check only those groups:")
    print("   ", " ".join(flag for flag in api_evidence.PROBES if flag != "--surface"))
    print("  With no group selected, run all checks. Full-run options:")
    print("  --mapped   Require a Rust mapping for every export.")
    print("  --complete Also reject partial and field entries.")
    print("  --write    Save the live report in .artifacts even if unchanged.")
    sys.exit(0)
if "--summary" in args:
    if sys.argv[1:] != ["--summary"]:
        sys.exit("Use --summary alone. It never runs tests or updates the catalog.")
    summary(root)
    sys.exit(0)

short_run = any(flag in api_evidence.PROBES for flag in args)
if short_run:
    selected = list(dict.fromkeys(args))
    if set(selected) - api_evidence.PROBES.keys():
        sys.exit(f"Choose only from {', '.join(api_evidence.PROBES)}. Historical scores are read-only.")
elif set(args) - {"--mapped", "--complete", "--write"}:
    sys.exit("Unknown option. Run tools/api.py --help for the list of checks.")

oracle = root / ".artifacts/oracle-1.149/bin/Oracle/release/Oracle.dll"
temp = root / ".artifacts/reference-api.tsv"
probe_file = root / ".artifacts/reference-sites.tsv"
constant_file = root / ".artifacts/reference-constants.tsv"
access_file = root / ".artifacts/reference-accessors.tsv"
type_file = root / ".artifacts/reference-types.tsv"
identity = check_output(["dotnet", str(oracle), "reference"], timeout=30).decode("ascii").strip()
if identity != "1.149.2026.1227 1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A release":
    sys.exit(f"Unexpected public API reference: {identity}")
print(identity, flush=True)
check_output(["dotnet", str(oracle), "api", str(temp), str(probe_file), str(constant_file), str(access_file), str(type_file)])
# A property reference in IL could be just a getter or just a setter.
# Check every public accessor independently, including event removal.
access = collections.defaultdict(dict)
operations = collections.Counter()
for row in access_file.read_text(encoding="utf-8").splitlines():
    owner, signature, op, sites = row.split("\t")
    entry = access[owner, signature]
    if op in entry or not sites or sites == "-":
        sys.exit(f"Missing or duplicate reference to {owner} {op} {signature}")
    entry[op] = sites
    operations[op] += 1
if operations != {"get": 81, "set": 45, "add": 1, "remove": 1} or len(access) != 82:
    sys.exit(f"Review public accessor inventory: {operations}")
constants = {}
for row in constant_file.read_text(encoding="utf-8").splitlines():
    owner, field, value = row.split("\t")
    if (owner, field) in constants:
        sys.exit("Duplicate enum field: " + row)
    constants[owner, field] = int(value)
if len(constants) != 68 or len({o for o, _ in constants}) != 8:
    sys.exit("Incomplete DBreeze.Net8 enum inventory")
lines = temp.read_text(encoding="utf-8").splitlines()
probes = probe_file.read_text(encoding="utf-8").splitlines()
if len(probes) != len(lines) or any(not p for p in probes):
    sys.exit("Incomplete .NET call site inventory")
if lines != (root / "tools/api.tsv").read_text(encoding="utf-8").splitlines():
    sys.exit("Reference assembly differs from tools/api.tsv")
# Use rustdoc's public index from this exact build. A name in a comment,
# another impl or an old file in target/doc must never satisfy an API entry.
# Keep the lightweight structural check available while other Windows
# tests use the main build directory.
contract_target = root / ".artifacts" / ("api-surface" if short_run else "target")
docs = type_contracts.build_public_index(root, contract_target)
public={}
for href, module, kind, name in re.findall(
        r'href="(((?:\w+/)*)(struct|enum|trait|type|fn)\.(\w+)\.html)"',
        (docs/"all.html").read_text(encoding="utf-8")):
    public.setdefault(name,[]).append((module.replace("/", "::")+name,kind,href))

type_metadata, type_checks = type_contracts.declarations(type_file, root/"tools/api-types.tsv", public)

@lru_cache(maxsize=None)
def item(name, free=False):
    found=[entry for entry in public.get(name,[]) if (entry[1]=="fn")==free]
    if len(found)!=1:
        sys.exit(f"Missing or ambiguous public Rust item {name}: {found}")
    return found[0]

@lru_cache(maxsize=None)
def signatures(name):
    page=docs/item(name)[2]
    if name=="MultiKeySortedDictionary":
        # rustdoc puts method anchors on the underlying const-generic type.
        declaration=page.read_text(encoding="utf-8")
        if not re.search(r'href="struct.MultiKeyDictionary.html"[^>]*>MultiKeyDictionary</a>&lt;K, V, true&gt;',declaration):
            sys.exit("Unexpected MultiKeySortedDictionary alias")
        return signatures("MultiKeyDictionary")
    return set(re.findall(r'id="(?:method|tymethod|structfield|variant)\.(\w+)"',
                          page.read_text(encoding="utf-8")))

def member_path(name,member):
    if member not in signatures(name):
        sys.exit(f"Missing public member {name}::{member}")
    return "partial",item(name)[0]+"::"+member

def free_path(name):
    return "partial",item(name, True)[0]

types = {
    "Utils.DbReaderWriterLock":"DbReaderWriterLock","Utils.DbReaderWriterSpinLock":"DbReaderWriterSpinLock",
    "Diagnostic.SpeedStatistic":"SpeedStatistic","Diagnostic.SpeedStatistic+Counter":"Counter",
    "Utils.CompressionBrotli":"CompressionBrotli",
    "DBreezeConfiguration+eStorage":"StorageMode",
    "DBreezeConfiguration+VectorlayerConfiguration":"VectorLayerConfiguration",
    "Storage.Backup":"Backup","Storage.BackupRestorer":"BackupRestorer",
    "Storage.BackupRestorer+BackupRestorationProcess":"BackupRestorationProcess",
    "Exceptions.DBreezeException":"DBreezeException",
    "Exceptions.DBreezeException+eDBreezeExceptions":"DBreezeErrorCode",
    "Exceptions.TableNotOperableException":"TableNotOperableException",
    "DataTypes.DataTypesConvertor":"DataTypesConvertor",
    "DataTypes.DbXML`1":"DbXml", "DataTypes.DbMJSON`1":"DbMJson",
    "DataTypes.DbCustomSerializer`1":"DbCustomSerializer",
    "Utils.XmlSerializator":"XmlSerializator","Utils.JsonSerializator":"JsonSerializator",
    "Utils.CustomSerializator":"CustomSerializator",
    "DataStructures.DataAsTree":"DataAsTree",
    "LianaTrie.Iterations.Forward":"Forward","LianaTrie.Iterations.Backward":"Backward",
    "Transactions.TransactionsJournal":"TransactionsJournal",
    "Transactions.ITransactable":"Transactable","SchemeInternal.OpenTable":"OpenTable",
    "LianaTrie.LTrieSetupKidResult":"LTrieSetupKidResult",
    "LianaTrie.LTrie":"LTrie","LianaTrie.LTrieRootNode":"LTrieRootNode","LianaTrie.LTrieRow":"LTrieRow",
    "Tries.ITrie":"LTrie","Tries.ITrieRootNode":"TrieRootNode",
    "Storage.IStorage":"Storage","Storage.StorageLayer":"StorageLayer","Storage.TrieSettings":"TrieSettings",
    "Utils.ByteListComparer":"ByteListComparer","Utils.BytesProcessing":"BytesProcessing",
    "Utils.StringProcessing":"StringProcessing",
    "DBreezeResources+Settings":"ResourceSettings",
    "DBreezeRemoteEngine":"DBreezeRemoteEngine",
    "Storage.RemoteInstance.RemoteTablesHandler":"RemoteTablesHandler",
    "Storage.RemoteInstance.IRemoteInstanceCommander":"RemoteInstanceCommander",
    "Utils.FastRandom":"FastRandom","Utils.Hash.MurMurHash":"MurmurHash",
    "Utils.BloomFilter":"Net8BloomFilter", "Utils.BloomFilter+Filter`1":"BloomFilter",
    "Utils.BloomFilter+Filter`1+HashFunction":"HashFunction",
    "Utils.DeepCopyByExpressionTrees":"DeepCopyByExpressionTrees",
    "Utils.MultiKeyDictionary":"MultiKeyCodec",
    "Utils.MultiKeyDictionary`2":"MultiKeyDictionary",
    "Utils.MultiKeySortedDictionary`2":"MultiKeySortedDictionary",
    "Utils.MultiKeyConcurrentSortedDictionary`2":"MultiKeyConcurrentSortedDictionary",
    "Utils.Biser+JsonEncoder":"JsonEncoder","Utils.Biser+JsonDecoder":"JsonDecoder",
    "Utils.Biser+IJsonEncoder":"JsonEncode","Utils.Biser+JsonSettings":"JsonSettings",
    "Utils.Biser+JsonSettings+DateTimeStyle":"DateTimeStyle",
    "Utils.Biser+JsonSettings+JsonStringStyle":"JsonStringStyle",
    "Utils.Biser+Encoder":"Encoder","Utils.Biser+Decoder":"Decoder",
    "Utils.Biser+IEncoder":"BiserEncode","Utils.Biser+IJSEncoder":"JsEncode",
    "Utils.Compression+eCompressionMethod":"Compression",
    "DBreezeEngine":"DBreezeEngine","DBreezeConfiguration":"Configuration",
    "Transactions.Transaction":"Transaction","DataTypes.Row`2":"Row",
    "DataTypes.NestedTable":"NestedTable","Scheme":"Scheme","DBreezeResources":"Resources",
    "Objects.DBreezeIndex":"ObjectIndex","Objects.DBreezeObject`1":"ObjectWrite",
    "Objects.DBreezeObjectInsertResult`1":"ObjectInsertResult","Transactions.RandomKeySorter":"RandomKeySorter",
    "DataTypes.DbAscii":"DbAscii","DataTypes.DbUnicode":"DbUnicode","DataTypes.DbUTF8":"DbUtf8",
    "eTransactionTablesLockTypes":"LockMode", "TextSearch.SBlock":"TextBlock",
    "TextSearch.BlockAnd":"TextBlock","TextSearch.BlockOr":"TextBlock","TextSearch.TextSearchTable":"TextSearchTable",
    "TextSearch.ITextStreamCrypto":"TextStreamCrypto","TextSearch.WabiStreamCrypto+AesKeyInfo":"AesKeyInfo",
    "DBreezeConfiguration+TextSearchConfiguration":"TextSearchConfiguration",
    "Storage.RemoteInstance.IRemoteInstanceCommunicator":"Communicator",
    "TextSearch.WabiStreamCrypto":"WabiStreamCrypto",
    "Transactions.Transaction+VectorTableParameters`1":"VectorTableParameters",
    "Transactions.Transaction+VectorTableParameters`1+eNeighbourSelectionHeuristic":"NeighbourSelection",
    "HNSW.TurboQuantParams":"TurboQuantParams","HNSW.eTurboQuantMode":"TurboQuantMode",
}
tx = "Transactions.Transaction"
functions = {
    "SchemeInternal.DbUserTables":"UserTableNameIsOk UserTablePatternIsOk PatternsIntersect TableNamesContains TableNamesIntersect",
    tx: """Commit Rollback SynchronizeTables Insert InsertPart RemoveKey RemoveAllKeys ChangeKey
    RestoreTableFromTheOtherFile InsertDataBlock InsertDataBlockWithFixedAddress SelectDataBlock SelectDataBlockWithFixedAddress
    InsertRandomKeySorter RemoveRandomKeySorter
    ObjectGetByFixedAddress InsertTable SelectTable InsertDictionary SelectDictionary InsertHashSet
    SelectHashSet Count Min Max Select SelectDirect TextInsert VectorsCount
    VectorsGetAll VectorsGetByExternalId VectorsInsert VectorsRemove VectorsSearchSimilar""",
    "Scheme":"GetTablePathFromTableName IfUserTableExists GetUserTableNamesStartingWith RenameTable DeleteTable",
    "DataTypes.NestedTable":"""Insert InsertDataBlock SelectDataBlock InsertPart Select RemoveKey Count
    InsertDictionary SelectDictionary InsertHashSet SelectHashSet SelectDirect ChangeKey
    GetTable RemoveAllKeys Min Max""",
    "DataTypes.Row`2":"GetValuePart GetDataBlock GetDataBlockWithFixedAddress ObjectGet GetTable PrintOut",
    "TextSearch.SBlock":"And Or Exclude Xor",
}
aliases = {
    ("DataTypes.NestedTable","Technical_SetTable_OverwriteIsNotAllowed"):"technical_set_table_overwrite_is_not_allowed",
    (tx,"Technical_SetTable_OverwriteIsNotAllowed"):"technical_set_table_overwrite_is_not_allowed",
    (tx,"Support_Migration_EncryptTextSearchTable"):"migrate_encrypted_text",
    (tx,"TextGetDocumentsSearchables"):"text_get_documents_searchables",
    (tx,"TextAppend"):"text_append",(tx,"TextRemove"):"text_remove",(tx,"TextRemoveAll"):"text_remove_all",
    ("Storage.RemoteInstance.IRemoteInstanceCommunicator","Send"):"send",
    ("Utils.Biser","Encode_DICT_PROTO_UINT_BYTEARRAY"):"encode_uint_map",
    ("Utils.Biser","Decode_DICT_PROTO_UINT_BYTEARRAY"):"decode_uint_map",
    ("Utils.Biser","Encode_DICT_PROTO_STRING_BYTEARRAYHASHSET"):"encode_blobs",
    ("Utils.Biser","Decode_DICT_PROTO_STRING_BYTEARRAYHASHSET"):"decode_blobs",
    ("Utils.Biser","Encode_DICT_PROTO_STRING_UINTHASHSET"):"encode_sets",
    ("Utils.Biser","Decode_DICT_PROTO_STRING_UINTHASHSET"):"decode_sets",
    ("Utils.Biser","Encode_PROTO_ListByteArray"):"encode_list",
    ("Utils.Biser","Decode_PROTO_ListByteArray"):"decode_list",
    ("Utils.Biser","EncodeZigZag"):"encode_zig_zag_bits",("Utils.Biser","DecodeZigZag"):"decode_zig_zag",
    ("Utils.Biser","ToTarget"):"to_target",
    ("Utils.Compression","GZip_Compress"):"gzip",("Utils.Compression","GZip_Decompress"):"gzip_decompress",
    ("Utils.Biser+IEncoder","BiserEncoder"):"write",
    ("Utils.Biser+IJSEncoder","BiserJSEncoder"):"write_js",
    ("Utils.BytesProcessing","ToIndex"):"to_index",
    ("Transactions.RandomKeySorter","Insert"):"insert",
    ("Transactions.RandomKeySorter","Remove"):"remove",
    ("Transactions.RandomKeySorter","Flush"):"flush",
    (tx,"ObjectRemove"):"object_remove_with_options",
    (tx,"ObjectGetNewIdentity"):"object_get_new_identity_as"
}
db_types = {
    "BOOL":"bool", "BYTE":"u8", "BYTE_ARRAY":"Vec<u8>", "CHAR":"char", "DATETIME":"DateTime",
    "DB_ASCII":"DbAscii", "DB_UNICODE":"DbUnicode", "DB_UTF8":"DbUtf8", "DECIMAL":"Decimal",
    "DOUBLE":"f64", "FLOAT":"f32", "GUID":"Guid", "INT":"i32", "LONG":"i64", "SBYTE":"i8",
    "SHORT":"i16", "STRING":"String", "UINT":"u32", "ULONG":"u64", "USHORT":"u16",
}
members = {
    "Utils.MultiKeyDictionary":{"ByteArraySerializator":"byte_array_serializator",
                                "ByteArrayDeSerializator":"byte_array_de_serializator"},
    "Utils.Biser+JsonSettings":{"DateFormat":"date_format","JsonStringFormat":"json_string_format"},
    tx:{"ValuesLazyLoadingIsOn":"values_lazy_loading_is_on","RandomKeySorter":"random_key_sorter",
        "ReadVisibilityScopeModifier_GenerateNewTableForRead":"read_visibility_scope_modifier_generate_new_table_for_read",
        "ReadVisibilityScopeModifier_DirtyRead":"read_visibility_scope_modifier_dirty_read",
        "ManagedThreadId":"managed_thread_id","CreatedUdt":"created_udt"},
    "eTransactionTablesLockTypes":{"EXCLUSIVE":"Exclusive","SHARED":"Shared"},
    "DBreezeConfiguration":{"NotifyAhead_WhenWriteTablePossibleDeadlock":"notify_ahead_when_write_table_possible_deadlock",
        "AlternativeTablesLocations":"alternative_locations","DBreezeDataFolderName":"folder","RICommunicator":"remote"},
    "DataTypes.NestedTable":{"ValuesLazyLoadingIsOn":"values_lazy_loading_is_on"},
    "DBreezeEngine":{"Resources":"resources","Scheme":"scheme","DBisOperable":"is_operable"},
    "DBreezeResources+Settings":{"HoldInMemory":"hold_in_memory","HoldOnDisk":"hold_on_disk",
        "FastUpdates":"fast_updates","InsertWithVerification":"insert_with_verification",
        "SortingAscending":"sorting_ascending"},
    "DataTypes.Row`2":{"Key":"key","Value":"value","LinkToValue":"link_to_value","TableName":"table_name","Exists":"exists"},
    "Objects.DBreezeIndex":{"AddPrimaryToTheEnd":"append_primary","PrimaryIndex":"primary_index"},
    "Objects.DBreezeObject`1":{"Entity":"entity","Indexes":"indexes","NewEntity":"new_entity",
        "IncludeOldEntityIntoResult":"include_old_entity_into_result"},
    "Objects.DBreezeObjectInsertResult`1":{"OldEntity":"old_entity","OldEntityWasFound":"old_entity_was_found",
        "EntityWasInserted":"entity_was_inserted","PtrToObject":"ptr_to_object"},
    "Transactions.RandomKeySorter":{"AutomaticFlushLimitQuantityPerTable":"automatic_flush_limit_quantity_per_table"},
    "HNSW.TurboQuantParams":{"BitWidth":"bit_width","Mode":"mode","RandomSeed":"random_seed","IsEnabled":"is_enabled"},
}
byte_methods = {
    "EnlargeByteArray_BigEndian":"enlarge_big_endian","EnlargeByteArray_LittleEndian":"enlarge_little_endian",
    "Substring":"substring","CloneArray":"clone_array","CopyInside":"copy_inside","CopyInsideArrayCanGrow":"copy_inside_growing",
    "RemoveLeadingElement":"remove_leading","Reverse":"reverse","Concat":"concat","ConcatMany":"concat",
    "IndexOfByteArray":"index_of","IndexOfStringInByteArray":"index_of_string","indexOfStringInByteArray":"index_of_string",
    "To_DateTime_zCompatibility":"decode_legacy_date","To_8_bytes_array_zCompatibility":"encode_legacy_date",
    "DynamicLength_To_UInt64_BigEndian":"dynamic_u64","DoubleArrayToByteArray":"doubles_to_bytes",
    "ByteArrayToDoubleArray":"bytes_to_doubles","To_FixedSizeColumn":"fixed_size_column",
    "From_FixedSizeColumn":"read_fixed_size_column","ToBase64String":"to_base64","ToByteArrayFromHex":"from_hex",
    "ToHexFromByteArray":"to_hex","ToHex":"to_hex","ToBytesStringDec":"decimal_separated",
    "ToBitArray":"bits","Get_CRC16_AsByteArray":"crc16","_IfPointerIsEmpty":"pointer_empty",
    "_IfDynamicDataPointerIsEmpty":"dynamic_pointer_empty","_Equals":"equals","_ByteArrayEquals":"equals",
    "_ByteArrayEquals_EqualityBrokenIndex":"equality_broken_index","IfStringArrayStartsWith":"starts_with",
    "IfStringArraySmallerThen":"compare","IfStringArrayBiggerThen":"compare",
    "IfStringArrayBiggerOrEqualThen":"compare","IfStringArraySmallerOrEqualThen":"compare",
    "BytesAction_GoUpNextByteStart_NoArrayGrow_BigEndian":"step_prefix",
    "BytesAction_GoDownNextByteStart_NoArrayGrow_BigEndian":"step_prefix",
    "BytesAction_GoOneBitDown_NoArrayGrow_BigEndian":"decrement",
    "BytesAction_GoOneBitUp_NoArrayGrow_BigEndian":"increment",
    "BytesAction_GoOneBitUp_ArrayGrows_BigEndian":"increment",
}
string_methods = {
    "To_AsciiBytes":"ascii_bytes","To_UTF8Bytes":"utf8_bytes","To_UnicodeBytes":"unicode_bytes",
    "Ascii_GetString":"ascii_string","UTF8_GetString":"utf8_string","Unicode_GetString":"unicode_string",
    "ToAsciiString":"ascii_string","ToUTF8String":"utf8_string","ToUnicodeString":"unicode_string",
    "ReverseString":"reverse_utf16","ReplaceMultiple":"replace_multiple",
}

error_codes={
    name:variant for variant,name in re.findall(
        r'\d+\s*=>\s*(\w+)\s*,\s*"([A-Z_]+)"', (root/"src/exceptions.rs").read_text(encoding="utf-8"))
}
if len(error_codes)!=50:sys.exit("Invalid DBreeze error code registry")

# Resolve every scan overload, including the order-sensitive backward flag
# and the difference between Skip and SkipFrom. Type-check a concrete call
# using the same builder steps we record in the catalog.
scan_calls = []
scan_overloads = collections.Counter()
scan_labels = []

def scan_mapping(owner, method, parameters):
    match = re.fullmatch(r"(Multi_)?Select(Backward|Forward)(.*)",method)
    if not match:
        sys.exit(f"Unknown scan method {method}")
    multi, direction, suffix = match.groups()
    grouped = bool(multi)
    nested = owner == "DataTypes.NestedTable"
    operation = "multi_scan" if grouped else "scan"
    scan_overloads[owner, operation] += 1
    targets = [("Transaction","tx",'"table", ' if not grouped else '&["a","b"], ',"?")]
    if nested:
        targets = [("NestedTable","writer","",""),("NestedRead","reader","","")]
    steps = []
    if direction == "Backward":
        steps.append("backward()")
    first = 'b"z".as_slice()' if direction == "Backward" else 'b"a".as_slice()'
    last = 'b"a".as_slice()' if direction == "Backward" else 'b"z".as_slice()'
    variants = {
        "": [],
        "FromTo": [f"start({first}, true)?",f"stop({last}, false)?"],
        "StartFrom": [f"start({first}, true)?"],
        "Skip": ["skip(2)"],
        "SkipFrom": [f"start({first}, false)?","skip(2)"],
        "StartsWith": [f"prefix({first})?"],
        "StartsWithClosestToPrefix": [f"closest_prefix({first})?"],
    }
    if suffix not in variants or (grouped and (nested or suffix!="FromTo")):
        sys.exit(f"Unexpected scan kind {method}")
    label = "merge" if grouped else suffix or "all"
    if not nested and "grabSomeLeadingRecords" in parameters:
        label += "Leading"
    scope = ("1" if "AsReadVisibilityScope" in parameters else "0") if nested else "*"
    scan_labels.append(("child" if nested else "main",label+direction[0],scope))
    steps.extend(variants[suffix])
    if "grabSomeLeadingRecords" in parameters:
        if suffix!="FromTo":
            sys.exit(f"Unexpected leading records parameter in {method}")
        steps.append("leading(2)")
    if "AsReadVisibilityScope" in parameters:
        steps.append("with_read_visibility_scope()")
    paths = []
    builder = "dbreeze::Scan::default()" + "".join("."+step for step in steps)
    for typ, receiver, table, result in targets:
        paths.append(member_path(typ,operation)[1])
        scan_calls.append(f"    for item in {receiver}.{operation}::<Vec<u8>, Vec<u8>>({table}{builder}){result} {{ let _ = item?.value()?; }}")
    paths += [member_path("Scan",step.partition("(")[0])[1] for step in steps]
    return "partial", " / ".join(paths)

root_edits = {
    "Boolean ChangeKey(Byte[] ByRef, Byte[] ByRef)": ("change_key", "rename"),
    "Boolean ChangeKey(Byte[] ByRef, Byte[] ByRef, Byte[] ByRef)": ("change_key", "move"),
    "Byte[] AddKey(Byte[] ByRef, Byte[] ByRef, Boolean ByRef, Boolean)": ("add_key", "add"),
    "Byte[] AddKeyPartially(Byte[] ByRef, Byte[] ByRef, UInt32, Int64 ByRef, Boolean ByRef)": ("add_key_partially", "part"),
    "Void Commit()": ("commit", "commit"),
    "Void RemoveAll(Boolean)": ("remove_all", "clear"),
    "Void RemoveKey(Byte[] ByRef, Boolean ByRef, Boolean, Byte[] ByRef)": ("remove_key", "remove"),
    "Void RollBack()": ("rollback", "rollback"),
    "Void Save_GM_nodes_Starting_From(Int32)": ("save_gm_nodes_starting_from", "save"),
    "Void TransactionalCommit()": ("transactional_commit", "prepare"),
    "Void TransactionalRollBack()": ("transactional_rollback", "abort")
}

def mapping(line):
    kind,owner,sig,*rest=line.split("\t")
    owner=owner[len("DBreeze."): ]
    modules={"Utils.Compression":"utils::compression",
             "Utils.Biser":"utils::biser","SchemeInternal.DbUserTables":"user_tables"}
    if owner=="Utils.BloomFilter" and kind=="Constructor":
        return member_path("Net8BloomFilter","new")
    if owner in modules and kind=="Type":
        path=modules[owner]
        parent,_,leaf=path.rpartition("::")
        parent_doc=docs.joinpath(*parent.split("::"),"index.html").read_text(encoding="utf-8")
        if f'href="{leaf}/index.html"' not in parent_doc:
            sys.exit(f"Missing public module {path}")
        return "partial",path
    if owner in ("Utils.BloomFilter+Filter`1+HashFunction","Utils.DeepCopyByExpressionTrees"):
        name=sig.partition("(")[0].split()[-1].partition("[")[0]
        copies={".ctor":"new","Invoke":"invoke","BeginInvoke":"begin_invoke","EndInvoke":"end_invoke",
                "DeepCopyByExpressionTree":"deep_copy_by_expression_tree","CloneByExpressionTree":"clone_by_expression_tree"}
        if name in copies:return member_path(types[owner],copies[name])
    if kind=="Type" and owner in types:
        typ=types[owner]
        return "partial",item(typ)[0]
    if owner in ("Utils.DbReaderWriterLock","Utils.DbReaderWriterSpinLock"):
        if kind=="Constructor":return member_path(types[owner],"new")
        lock_operation=sig.partition("(")[0].split()[-1]
        if lock_operation=="Dispose":return member_path(types[owner],"dispose")
        for stem,rust_stem in (("Read","read"),("Write","write"),("UpgradeableRead","upgradeable_read")):
            if lock_operation=="Enter"+stem+"Lock":
                return member_path(types[owner],"enter_"+rust_stem+"_lock")
            if lock_operation=="Exit"+stem+"Lock":
                return member_path(stem+"LockGuard","exit_"+rust_stem+"_lock")
    if owner in ("Utils.MultiKeyDictionary`2","Utils.MultiKeySortedDictionary`2") and sig.endswith(" Sync"):
        return member_path(types[owner],"sync")
    if owner in ("Diagnostic.SpeedStatistic","Diagnostic.SpeedStatistic+Counter"):
        if kind=="Constructor":return member_path("Counter","new")
        statistic=sig.partition("(")[0].split()[-1]
        if statistic=="ToConsole":
            return "partial"," / ".join(member_path("SpeedStatistic",m)[1] for m in ("to_console","set_to_console"))
        stats={"StartCounter":"start_counter","StopCounter":"stop_counter","ClearAll":"clear_all","GetCounter":"get_counter",
               "Start":"start","Stop":"stop","Clear":"clear","ElapsedMs":"elapsed_ms","ElapsedTicks":"elapsed_ticks",
               "QuantityRuns":"quantity_runs","PrintOut":"print_out"}
        if statistic in stats:return member_path(types[owner],stats[statistic])
    if owner=="Utils.CompressionBrotli" and kind=="Method":
        op=sig.partition("(")[0].split()[-1].replace("BrotliDBreeze","")
        return member_path("CompressionBrotli",re.sub(r"(?<!^)(?=[A-Z])","_",op).lower())
    if owner=="DBreezeConfiguration" and sig.endswith(" Backup"):
        return "partial", " / ".join(member_path("Configuration",m)[1] for m in ("backup","set_backup"))
    if owner=="DBreezeConfiguration" and sig.endswith(" DBreezeDataFolderName"):
        return "partial", " / ".join(member_path("Configuration",m)[1] for m in ("database_folder","set_database_folder"))
    if owner.startswith("Storage.Backup") and owner in types:
        typ=types[owner]
        if kind=="Constructor":return member_path(typ,"default" if ".ctor()" in sig else "new")
        name=sig.partition("(")[0].split()[-1]
        backup_members={"Flush":"flush","Dispose":"dispose","StartRestoration":"start_restoration",
                 "DataBaseFolder":"data_base_folder",
                 "BackupFolder":"backup_folder","BackupFolderName":"backup_folder_name",
                 "IncrementalBackupFileIntervalMin":"incremental_backup_file_interval_min",
                 "ReadinessInProcent":"readiness_in_procent","Finished":"finished"}
        if name=="OnRestore":
            return "partial"," / ".join([member_path(typ,"restore_with_progress")[1],
                member_path(typ,"on_restore")[1],member_path("RestoreEvents","subscribe")[1],
                member_path("RestoreEvents","unsubscribe")[1]])
        if name in ("BackupFolderName","IncrementalBackupFileIntervalMin"):
            return "partial"," / ".join(member_path(typ,p+backup_members[name])[1] for p in ("","set_"))
        if name in backup_members:return member_path(typ,backup_members[name])
    if owner=="Exceptions.DBreezeException+eDBreezeExceptions" and kind=="Field":
        return member_path("DBreezeErrorCode",error_codes[sig.split()[-1]])
    if owner in ("Exceptions.DBreezeException","Exceptions.TableNotOperableException"):
        if kind=="Constructor":
            return member_path(types[owner],"default" if ".ctor()" in sig else "with_source" if "System.Exception" in sig else "new")
        if " Throw(" in sig:
            operation="from_cause" if "Throw(System.Exception)" in sig else "from_code" if "Throw(eDBreezeExceptions)" in sig else "throw"
            return member_path(types[owner],operation)
    if owner in ("DataTypes.DbAscii","DataTypes.DbUTF8","DataTypes.DbUnicode"):
        typ=types[owner]
        if kind=="Constructor":return member_path(typ,"from_bytes" if "Byte[]" in sig else "new")
        if kind=="Operator":return member_path(typ,"new")
        operation=sig.partition("(")[0].split()[-1]
        if operation=="Get":return "partial",member_path(typ,"get")[1]+" / "+member_path(typ,"set")[1]
        if operation=="GetBytes":return member_path(typ,"get_bytes")
        if operation=="ToString":return member_path(typ,"get")
    if owner in ("DataTypes.DbXML`1","DataTypes.DbMJSON`1","DataTypes.DbCustomSerializer`1"):
        typ=types[owner]
        if kind in ("Constructor","Operator"):return member_path(typ,"default" if ".ctor()" in sig else "new")
        if kind=="Property":return member_path(typ,"serialized_object" if sig.endswith(" SerializedObject") else "get")
    if owner in ("Utils.CustomSerializator","Utils.JsonSerializator"):
        method=sig.partition("(")[0].split()[-1].partition("[")[0]
        names={"SerializeCustom":"serialize_custom","DeserializeCustom":"deserialize_custom",
               "SerializeMJSON":"serialize_mjson","DeserializeMJSON":"deserialize_mjson",
               "ByteArraySerializator":"byte_array_serializator","ByteArrayDeSerializator":"byte_array_deserializator",
               "Serializator":"serializator","Deserializator":"deserializator"}
        if method in names:return member_path(types[owner],names[method])
    if owner in ("LianaTrie.Iterations.Forward","LianaTrie.Iterations.Backward"):
        name=sig.partition("(")[0].split()[-1]
        prefix="Iterate"+types[owner]
        if name.startswith(prefix):name=name[len(prefix):]
        iterator_fields={".ctor":"new","PrefixDeep":"prefix_deep","ReturnKeyValuePair":"return_key_value_pair",
                         "ForMinimal":"for_minimal","ForMaximal":"for_maximal","":"iterate",
                         "StartFrom":"start_from","FromTo":"from_to","Skip":"skip","SkipFrom":"skip_from",
                         "StartsWith":"starts_with","StartsWithClosestToPrefix":"closest_prefix",
                         "StartsWith_Prefix_Helper":"prefix_helper"}
        if name in iterator_fields:return member_path(types[owner],iterator_fields[name])
    if owner=="Transactions.TransactionsJournal":
        name=sig.partition("(")[0].split()[-1]
        operations={".ctor":"new","Dispose":"dispose","GetTransactionNumber":"get_transaction_number",
                    "AddTableForTransaction":"add_table_for_transaction","FinishTransaction":"finish_transaction",
                    "RemoveTransactionFromDictionary":"remove_transaction_from_dictionary"}
        if name in operations:return member_path(types[owner],operations[name])
    if owner in ("Transactions.ITransactable","SchemeInternal.OpenTable","LianaTrie.LTrieSetupKidResult"):
        name=sig.partition("(")[0].split()[-1]
        lifecycle={".ctor":"default" if owner=="LianaTrie.LTrieSetupKidResult" else "new",
                   "TableName":"table_name","SingleCommit":"single_commit","SingleRollback":"single_rollback",
                   "ITRRollBack":"itr_rollback","ITRCommit":"itr_commit","ITRCommitFinished":"itr_commit_finished",
                   "ModificationThreadId":"modification_thread_id","TransactionIsFinished":"transaction_is_finished",
                   "Trie":"trie","Add":"add","Remove":"remove","Dispose":"dispose",
                   "IterateFurther":"iterate_further","KeyOldKid":"key_old_kid",
                   "ValPtrOldKid":"val_ptr_old_kid","ValueLink":"value_link"}
        if owner=="Transactions.ITransactable" and name=="TableName":
            return "partial"," / ".join(member_path("Transactable",p)[1] for p in ("table_name","set_table_name"))
        if name in lifecycle:return member_path(types[owner],lifecycle[name])
    if owner=="DataTypes.Row`2" and sig=="Byte[] GetValuePart(UInt32)":
        return member_path("Row","get_value_from")
    if owner=="DataTypes.Row`2" and kind=="Constructor":
        return member_path("DirectRow","from_raw")
    if owner=="LianaTrie.LTrie" and sig.startswith("DBreeze.DataTypes.NestedTable GetTable("):
        return "partial"," / ".join(member_path("LTrie",op)[1] for op in ("get_table","insert_table"))
    if owner=="LianaTrie.LTrieRootNode" and kind=="Method":
        if sig in root_edits:
            return member_path("LTrieRootEditor",root_edits[sig][0])
        if sig=="DBreeze.LianaTrie.LTrieRow GetKey(Byte[], Boolean, Boolean)":
            return member_path("LTrieRootNode","get_key_core")
    if owner in ("LianaTrie.LTrie","LianaTrie.LTrieRootNode","LianaTrie.LTrieRow","Tries.ITrie"):
        name=sig.partition("(")[0].split()[-1]
        if kind=="Constructor":return member_path(types[owner],"new")
        if owner=="LianaTrie.LTrieRow":
            row={"ValueIsReadOut":"value_is_read_out","Key":"key","Value":"value",
                 "ValueStartPointer":"value_start_pointer","ValueFullLength":"value_full_length",
                 "Exists":"exists","Root":"root",
                 "GetFullValue":"read_full_value","GetPartialValue":"read_partial_value"}
            if name=="LinkToValue":
                return "partial"," / ".join(member_path("LTrieRow",op)[1]
                                             for op in ("link_to_value","set_link_to_value"))
            if name in row:return member_path("LTrieRow",row[name])
        else:
            root_node=owner=="LianaTrie.LTrieRootNode"
            on_root=root_node or "DBreeze.Tries.ITrieRootNode," in sig
            handle="LTrieRootNode" if on_root else "LTrie"
            if root_node:
                root_fields={"EmptyPointer":"empty_pointer","LinkToZeroNode":"link_to_zero_node",
                             "RecordsCount":"records_count","Tree":"tree"}
                if name in root_fields:return member_path(handle,root_fields[name])
            reads={"IterateForwardForMinimal":"iterate_forward_for_minimal",
                   "IterateBackwardForMaximal":"iterate_backward_for_maximal","GetKey":"get_key",
                   "Count":"records_count" if "ITrieRootNode" in sig else "count"}
            if name in reads:return member_path("LTrieRootNode" if reads[name]=="records_count" else handle,reads[name])
            if name.startswith(("IterateBackward","IterateForward")):
                paths=[member_path(handle,"iterate")[1]]
                if name.startswith("IterateBackward"):paths.append(member_path("Scan","backward")[1])
                for suffix,methods in {"FromTo":["start","stop"],"Skip":["skip"],"SkipFrom":["start","skip"],
                       "StartFrom":["start"],"StartsWith":["prefix"],"StartsWithClosestToPrefix":["closest_prefix"]}.items():
                    if name.endswith(suffix):paths.extend(member_path("Scan",m)[1] for m in methods)
                return "partial"," / ".join(paths)
            methods={"ModificationThreadId":"modification_thread_id","TransactionIsFinished":"transaction_is_finished",
                     "GetTrieReadNode":"get_trie_read_node","DtTableFixed":"dt_table_fixed","TableName":"table_name",
                     "Add":"add","AddKey":"add","AddPartially":"add_partially","AddKeyPartially":"add_partially",
                     "ChangeKey":"change_key","Remove":"remove","RemoveKey":"remove","RemoveAll":"remove_all",
                     "InsertDataBlock":"insert_data_block","SelectDataBlock":"select_data_block",
                     "Commit":"commit","SingleCommit":"commit","RollBack":"rollback","SingleRollback":"rollback",
                     "ITRRollBack":"rollback","ITRCommit":"itr_commit","ITRCommitFinished":"itr_commit_finished",
                     "TransactionalCommit":"itr_commit","TransactionalRollBack":"rollback"}
            if name in methods:return member_path("LTrie",methods[name])
    if owner=="Transactions.Transaction+VectorTableParameters`1" and kind=="Constructor":
        return member_path("VectorTableParameters","default")
    if owner=="Transactions.Transaction+VectorTableParameters`1" and kind=="Field":
        if sig.endswith(" GetItem"):
            return "partial"," / ".join(member_path("Transaction",m)[1] for m in ("set_vector_loader","set_nullable_vector_loader"))
        option={"BucketSize":"bucket_size","QuantityOfLogicalProcessorToCompute":"quantity_of_logical_processors_to_compute",
                "NeighbourSelection":"neighbour_selection","TurboQuant":"turbo_quant"}.get(sig.split()[-1])
        if option:return member_path("VectorTableParameters",option)
    if owner=="Transactions.Transaction+VectorTableParameters`1+eNeighbourSelectionHeuristic" and kind=="Field":
        return member_path("NeighbourSelection","Simple" if sig.endswith(" NeighbourSelectSimple") else "Heuristic")
    if owner=="DBreezeEngine" and sig.endswith(" Disposed"):
        return "partial",member_path("DBreezeEngine","status")[1]+" / "+member_path("EngineStatus","disposed")[1]
    if owner=="DBreezeEngine" and sig.endswith(" DBisOperableReason"):
        return member_path("DBreezeEngine","db_is_operable_reason")
    if owner=="DBreezeConfiguration" and sig.endswith(" VectorLayerConfig"):
        return member_path("Configuration","vector_layer_config")
    if owner=="DBreezeConfiguration" and sig.endswith(" Storage"):
        return "partial"," / ".join(member_path("Configuration",m)[1] for m in ("storage","set_storage"))
    if owner=="DBreezeConfiguration+VectorlayerConfiguration":
        if kind=="Constructor":return member_path("VectorLayerConfiguration","default")
        if sig.endswith(" Dense"):return member_path("VectorLayerConfiguration","dense")
    if owner=="DBreezeConfiguration+eStorage" and kind=="Field":
        return member_path("StorageMode",{"DISK":"Disk","MEMORY":"Memory","RemoteInstance":"RemoteInstance"}[sig.split()[-1]])
    if owner=="DBreezeEngine" and sig.endswith(" BackgroundTasksExternalNotifier"):
        return member_path("DBreezeEngine","set_background_tasks_external_notifier")
    if kind=="Method" and owner in (tx,"DataTypes.Row`2","DataTypes.NestedTable"):
        operation=sig.partition("(")[0].split()[-1].partition("[")[0]
        paths={
            (tx,"VectorsGetByExternalId"):("vectors_get_by_external_id","vectors_get_by_external_id_nullable"),
            (tx,"VectorsGetAll"):("vectors_get_all","vectors_get_all_nullable"),
            (tx,"ObjectInsert"):("object_insert_with_options","object_insert_net8"),
            (tx,"InsertDataBlock"):("insert_data_block","update_data_block","insert_nullable_data_block"),
            (tx,"InsertDataBlockWithFixedAddress"):("insert_data_block_with_fixed_address","insert_nullable_data_block_with_fixed_address"),
            (tx,"SelectDataBlock"):("select_data_block","select_nullable_data_block"),
            (tx,"SelectDataBlockWithFixedAddress"):("select_data_block_with_fixed_address","select_nullable_data_block_with_fixed_address"),
            ("DataTypes.NestedTable","InsertDataBlock"):("insert_data_block","insert_nullable_data_block"),
            ("DataTypes.NestedTable","SelectDataBlock"):("select_data_block","select_nullable_data_block"),
            (tx,"ObjectGetByFixedAddress"):("object_get_by_fixed_address","object_get_nullable_by_fixed_address","object_get_by_fixed_address_net8"),
            ("DataTypes.Row`2","ObjectGet"):("object_get","object_get_nullable","object_get_net8"),
        }.get((owner,operation))
        if paths:
            targets={tx:["Transaction"],"DataTypes.Row`2":["Row"],"DataTypes.NestedTable":["NestedTable"]}[owner]
            if owner=="DataTypes.NestedTable" and operation=="SelectDataBlock":targets.append("NestedRead")
            return "partial"," / ".join(member_path(typ,method)[1] for typ in targets for method in paths)
    if owner==tx and "deferredIndexing" in line:
        method=sig.partition("(")[0].split()[-1]
        text_operations={"TextAppend":"text_append","TextInsert":"text_insert","TextRemove":"text_remove","TextRemoveAll":"text_remove_all"}
        if method in text_operations:
            f=text_operations[method]
            paths=[f,f+"_deferred"]
            if method!="TextRemoveAll":
                paths.extend(("text_stage","text_stage_deferred","text_stage_utf16","text_stage_utf16_deferred"))
            return "partial"," / ".join(member_path("Transaction",m)[1] for m in paths)
    if owner==tx and " TextSearch(" in sig:return member_path("Transaction","text_search_table")
    if owner=="DBreezeConfiguration" and sig.endswith(" TextSearchConfig"):
        return member_path("Configuration","text_search_config")
    if owner=="DBreezeConfiguration+TextSearchConfiguration" or owner.startswith("TextSearch."):
        name=sig.partition("(")[0].split()[-1]
        if owner in ("TextSearch.BlockAnd","TextSearch.BlockOr") and kind=="Constructor":
            method="block_and" if owner.endswith("And") else "block_or"
            return "partial"," / ".join(member_path("TextBlock",m)[1] for m in (method,"block_utf16"))
        if owner=="TextSearch.TextSearchTable" and name in ("BlockAnd","BlockOr","Block"):
            if "IEnumerable" in sig:
                return "partial"," / ".join(member_path("TextBlock",m)[1] for m in ("from_words","from_words_utf16"))
            method={"Block":"block","BlockAnd":"block_and","BlockOr":"block_or"}[name]
            return "partial"," / ".join(member_path("TextBlock",m)[1] for m in (method,"block_utf16"))
        if owner=="TextSearch.SBlock" and name=="GetDocumentIDs":
            return "partial",member_path("TextSearchTable","search")[1]+" / "+member_path("TextHits","document_ids")[1]
        if kind=="Constructor" and owner in ("DBreezeConfiguration+TextSearchConfiguration","TextSearch.WabiStreamCrypto+AesKeyInfo"):
            return member_path(types[owner],"default")
        if kind=="Constructor" and owner in ("TextSearch.TextSearchTable","TextSearch.WabiStreamCrypto"):
            return member_path(types[owner],"from_hex" if owner.endswith("Crypto") and "System.String" in sig else "new")
        text_members={
            "UseTextEncryptor":"use_text_encryptor","TextEncryptor":"text_encryptor",
            "MaximalWordSize":"maximal_word_size","MinimalBlockReservInBytes":"minimal_block_reserve_in_bytes",
            "QuantityOfWordsInBlock":"quantity_of_words_in_block","Descending":"descending",
            "SearchCriteriaIsNoisy":"search_criteria_is_noisy","ExternalDocumentIdStart":"external_document_id_start",
            "ExternalDocumentIdStop":"external_document_id_stop","NoisyQuantity":"noisy_quantity",
            "Key":"key","IV":"iv","GenerateKey":"generate_key","Helper_TextEncryptor_HEX":"helper_text_encryptor_hex",
            "TextEncrypt":"text_encrypt","TextDecrypt":"text_decrypt",
        }
        if name in text_members:return member_path(types[owner],text_members[name])
    if owner=="DataStructures.DataAsTree":
        if kind=="Constructor":return member_path("DataAsTree" if "Transactions.Transaction" in sig else "TreeNode","new")
        name=sig.partition("(")[0].split()[-1]
        fields={"NodeId":"node_id","ParentNodeId":"parent_node_id","NodeName":"node_name","NodeContent":"node_content"}
        if name in fields:return member_path("TreeNode",fields[name])
        methods={"AddNode":"add_node","AddNodes":"add_nodes","GetContent":"get_content",
                 "GetNodeByParentIdAndNodeId":"get_node_by_parent_id_and_node_id","GetChildren":"get_children",
                 "GetFirstLevelChildrenNodesByParentId":"get_children","GetNodesByName":"get_nodes_by_name",
                 "ReadOutAllChildrenNodesFromCurrentRecursively":"read_out_all_children_nodes_from_current_recursively",
                 "RemoveNode":"remove_node"}
        if name=="RemoveNode" and "(DBreeze.DataStructures.DataAsTree)" in sig:return member_path("DataAsTree","remove")
        if name in methods:return member_path("DataAsTree",methods[name])
    if owner=="Storage.TrieSettings":
        if kind=="Constructor":return member_path("TrieSettings","default")
        if kind=="Field" and sig.endswith(" POINTER_LENGTH"):return member_path("TrieSettings","pointer_length")
    if owner in ("Storage.IStorage","Storage.StorageLayer"):
        if kind=="Constructor":return member_path(types[owner],"new")
        name=sig.partition("(")[0].split()[-1]
        members_storage={
            "Table_Read":"table_read","Table_WriteByOffset":"table_write_by_offset","Table_WriteToTheEnd":"table_write_to_the_end",
            "Commit":"commit","Rollback":"rollback","TransactionalCommit":"transactional_commit",
            "TransactionalRollback":"transactional_rollback","TransactionalCommitIsFinished":"transactional_commit_is_finished",
            "RecreateFiles":"recreate_files","RestoreTableFromTheOtherTable":"restore_table_from_the_other_table",
            "Table_Dispose":"table_dispose","Table_FileName":"table_file_name","TrieSettings":"trie_settings",
            "StorageFixTime":"storage_fix_time","Length":"length","DbreezeConfiguration":"dbreeze_configuration",
        }
        if name in members_storage:return member_path(types[owner],members_storage[name])
    if kind=="Constructor" and owner=="DBreezeResources+Settings":
        return member_path("ResourceSettings","default")
    if kind=="Method" and owner=="DBreezeResources":
        if sig=="Void Dispose()":return member_path("Resources","dispose")
        if " Insert(" in sig and "System.Byte[]" in sig:return member_path("Resources","insert_bytes_many")
        if " SelectStartsWith[" in sig:return member_path("Resources","select_starts_with")
        if " Select[" in sig:return member_path("Resources","select_many" if "IList" in sig else "select_with_settings")
        if " Insert" in sig:return member_path("Resources","insert_many" if "IDictionary" in sig else "insert_with_settings")
        if " Remove(" in sig:return member_path("Resources","remove_many" if "IList" in sig else "remove")
    if owner=="DBreezeRemoteEngine":
        if kind=="Constructor":return member_path("DBreezeRemoteEngine","new")
        if kind=="Property" and sig.endswith(" Scheme"):return member_path("DBreezeRemoteEngine","scheme")
        if kind=="Method" and " GetTransaction(" in sig:
            return member_path("DBreezeRemoteEngine","get_transaction" if "GetTransaction()" in sig else "get_transaction_with_lock")
    if owner=="Storage.RemoteInstance.RemoteTablesHandler":
        if kind=="Constructor":return member_path("RemoteTablesHandler","new")
        if kind=="Method" and " ParseProtocol(" in sig:return member_path("RemoteTablesHandler","parse_protocol")
    if owner=="Storage.RemoteInstance.IRemoteInstanceCommander":
        name=sig.partition("(")[0].split()[-1]
        methods={"OpenRemoteTable":"open_remote_table","CloseRemoteTable":"close_remote_table",
                 "DeleteRemoteTable":"delete_remote_table","RollbackFileRecreate":"rollback_file_recreate"}
        if name in methods:return member_path("RemoteInstanceCommander",methods[name])
        m=re.fullmatch(r"(Data|Rollback|RollbackHelper)File(Read|Write|Flush|Length|Position)",name)
        if m:
            stream=member_path("FileKind",m[1])[1]
            method=member_path("RemoteInstanceCommander",m[2].lower())[1]
            if m[2]=="Position":method+=" / "+member_path("RemoteInstanceCommander","set_position")[1]
            return "partial",method+" ("+stream+")"
    if owner=="Utils.FastRandom":
        if kind=="Constructor":return member_path("FastRandom","new" if "Int32" in sig else "default")
        if kind=="Method":
            method=sig.partition("(")[0].split()[-1]
            if method=="Next":
                return member_path("FastRandom",["next_exclusive","next_below","next_range"][sig.count("Int32")-1])
            names={"NextInt":"next_int","NextUInt":"next_uint","NextFloat":"next_float",
                   "NextDouble":"next_double","NextBool":"next_bool","NextBytes":"next_bytes",
                   "Reinitialise":"reinitialise"}
            if method in names:return member_path("FastRandom",names[method])
    if owner=="Utils.Hash.MurMurHash" and kind=="Method":
        method=sig.partition("(")[0].split()[-1]
        names={"MurmurHash3":"murmur_hash3","MixedMurMurHash3_64":"mixed_64",
               "MixedMurMurHash3_128":"mixed_128","MixedMurMurHash3_128_Stream":"mixed_128_stream"}
        if method in names:return member_path("MurmurHash",names[method])
    if owner=="Utils.BloomFilter+Filter`1":
        if kind=="Constructor":
            return member_path("BloomFilter",{"capacity":"new","capacity,hashFunction":"with_secondary",
                "capacity,errorRate":"with_integer_rate","capacity,errorRate,hashFunction":"with_hashes",
                "capacity,errorRate,hashFunction,m,k":"with_parameters"}[rest[0]])
        if kind=="Property" and sig.endswith(" Truthiness"):return member_path("BloomFilter","truthiness")
        if kind=="Method":
            method=sig.partition("(")[0].split()[-1]
            if method in ("Add","Contains"):return member_path("BloomFilter",method.lower())
    if owner.startswith("Utils.MultiKey") and owner.endswith("`2") and owner in types:
        typ=types[owner]
        if kind=="Constructor":return member_path(typ,"new")
        if kind in ("Field","Property") and sig.endswith(" Count"):return member_path(typ,"count")
        if kind=="Property" and " Item " in sig:
            return "partial",member_path(typ,"get")[1]+" + "+member_path(typ,"add")[1]
        if kind=="Method":
            method=sig.partition("(")[0].split()[-1]
            if method=="Dispose" and typ=="MultiKeyConcurrentSortedDictionary":
                return member_path(typ,"dispose")
            target={"Contains":"contains","TryGetValue":"get","Get":"get","Add":"add",
                    "GetAll":"get_all","GetByKeyStart":"get_by_key_start","Serialize":"serialize",
                    "Deserialize":"deserialize","Clear":"clear","CloneMultiKeyDictionary":"clone_net8",
                    "CloneMultiKeySortedDictionary":"clone_net8","Remove":"remove_prefix" if "Object[]" in sig else "remove"}
            if method in target:return member_path(typ,target[method])
    if kind=="Constructor" and owner=="DBreezeEngine":
        return member_path("DBreezeEngine","open" if "String" in sig else "with_config")
    if kind=="Constructor" and owner=="DBreezeConfiguration":
        return member_path("Configuration","net8")
    if kind=="Constructor" and owner in ("Utils.Biser+Encoder","Utils.Biser+Decoder"):
        return member_path(types[owner],"add" if "IEncoder" in sig else "new")
    if kind=="Constructor" and owner=="Utils.Biser+JsonDecoder":
        return "partial",member_path("JsonDecoder","with_settings")[1]+" / "+member_path("Utf16Json","decoder")[1]
    if kind=="Constructor" and owner=="Utils.Biser+JsonEncoder":
        return member_path(types[owner],"from_object" if "IJsonEncoder" in sig else "with_settings")
    if kind=="Constructor" and owner=="Utils.Biser+JsonSettings":
        return member_path("JsonSettings","default")
    if kind=="Constructor" and owner=="Utils.ByteListComparer":
        return member_path("ByteListComparer","default")
    if kind=="Field" and owner=="DataTypes.DataTypesConvertor":
        name=sig.split()[-1][len("TYPE_"):]
        if name=="OBJECT":return member_path("DataTypesConvertor","type_object")
        rust=db_types.get(name[:-5] if name.endswith("_NULL") else name)
        if rust:
            return "partial",f"Option<{rust}>" if name.endswith("_NULL") else rust
    if kind in ("Field","Property"):
        name=sig.split()[-1]
        if owner in ("Utils.Biser+JsonSettings+DateTimeStyle","Utils.Biser+JsonSettings+JsonStringStyle"):
            return member_path(types[owner],"Iso" if name=="ISO" else name)
        if owner=="Utils.Compression+eCompressionMethod":
            return member_path("Compression",name)
        if owner=="HNSW.eTurboQuantMode":
            variant="Mse" if name=="MSE" else name
            return member_path("TurboQuantMode",variant)
        member=members.get(owner,{}).get(name)
        if member:
            typ="Transaction" if owner.startswith(tx+"+") else types[owner]
            return member_path(typ,member)
    if owner=="HNSW.TurboQuantParams" and kind=="Constructor":return member_path("TurboQuantParams","default")
    if kind=="Constructor" and owner=="Objects.DBreezeIndex":return member_path("ObjectIndex","from_parts")
    if kind=="Constructor" and owner=="Objects.DBreezeObject`1":return member_path("ObjectWrite","new")
    if kind=="Constructor" and owner=="Objects.DBreezeObjectInsertResult`1":return member_path("ObjectInsertResult","default")
    if kind=="Constructor" and owner=="Transactions.RandomKeySorter":return member_path("RandomKeySorter","new")
    if owner=="Scheme" and kind=="Constructor":return member_path("Scheme","new")
    if kind!="Method":return "pending",""
    method=sig.partition("(")[0].split()[-1].partition("[")[0]
    if owner=="Utils.ByteListComparer" and method=="Compare":
        return "partial"," / ".join(member_path("ByteListComparer",m)[1] for m in
                                    ("compare","compare_arrays","compare_lists"))
    if owner in ("Utils.StringProcessing","Utils.BytesProcessing") and method in string_methods:
        primary = member_path("StringProcessing",string_methods[method])
        alternate = {"To_AsciiBytes":"ascii_bytes_utf16","To_UTF8Bytes":"utf8_bytes_utf16",
                     "To_UnicodeBytes":"unicode_bytes_utf16","ReverseString":"reverse_units",
                     "ReplaceMultiple":"replace_multiple_utf16"}.get(method)
        if alternate:
            return "partial",primary[1]+" / "+member_path("StringProcessing",alternate)[1]
        return primary
    if owner=="Utils.BytesProcessing":
        if sig=="Byte[] To_2_byte_array(Char)":return member_path("BytesProcessing","utf16_unit_bytes")
        if sig=="Byte[] To_3_byte_array(System.Nullable`1[System.Char])":return member_path("BytesProcessing","nullable_utf16_unit_bytes")
        if sig=="Char To_Char(Byte[])":return member_path("BytesProcessing","first_utf16_unit")
        if method=="ToBytes":return member_path("BytesProcessing","to_bytes_with_first" if "(System.Object, " in sig else "to_bytes")
        if method in byte_methods:
            if method == "ConcatMany" or (method == "Concat" and "IList" in sig):
                return member_path("BytesProcessing", "concat_list" if "IList" in sig else "concat_many")
            if method == "CopyInside":
                return "partial", " / ".join(member_path("BytesProcessing", m)[1] for m in
                                              ("copy_inside","copy_inside_array","copy_inside_self"))
            primary = member_path("BytesProcessing",byte_methods[method])
            alternate = {
                "ToByteArrayFromHex": "from_hex_utf16",
                "ToBase64String": "to_base64_from_array",
                "To_FixedSizeColumn": "fixed_size_column_utf16",
                "From_FixedSizeColumn": "read_fixed_size_column_from_array",
                "ToBytesStringDec": "decimal_separated_utf16",
                "EnlargeByteArray_BigEndian": "enlarge_big_endian_from_array",
                "EnlargeByteArray_LittleEndian": "enlarge_little_endian_from_array",
                "Substring": "substring_from_array",
                "CopyInsideArrayCanGrow": "copy_inside_growing_from_array",
                "ByteArrayToDoubleArray": "bytes_to_doubles_from_array",
                "DoubleArrayToByteArray": "doubles_to_bytes_from_array",
                "IndexOfByteArray": "index_of_in_array" if "(Byte[]" in sig else None,
                "IndexOfStringInByteArray": "index_of_string_from_array",
                "indexOfStringInByteArray": "index_of_string_from_array",
                "_IfDynamicDataPointerIsEmpty": "dynamic_pointer_empty_from_array",
                "_IfPointerIsEmpty": "pointer_empty_from_array",
            }.get(method)
            if alternate:
                return "partial",primary[1]+" / "+member_path("BytesProcessing",alternate)[1]
            return primary
        if method=="ToBytesString":
            if ", System.String" in sig:
                return "partial"," / ".join(member_path("BytesProcessing",m)[1] for m in
                                             ("hex_separated","hex_separated_utf16"))
            return member_path("BytesProcessing","to_hex")
        if "LittleEndian" in method:return member_path("LittleEndian","to_db_le" if sig.startswith("Byte[] ") else "from_db_le")
    if owner=="HNSW.TurboQuantParams" and method=="Clone":return member_path("TurboQuantParams","clone")
    if owner=="Utils.Biser" and method=="GetVarintBytes":
        return free_path("get_signed_varint_bytes" if "(Int64)" in sig else "get_varint_bytes")
    if owner=="Utils.Biser+IJsonEncoder" and method=="BiserJsonEncode":
        return member_path("JsonEncode","write_json")
    if owner in ("Utils.Biser+JsonEncoder","Utils.Biser+Encoder") and method=="Add" and "Char" in sig:
        typ = "JsonEncoder" if "JsonEncoder" in owner else "Encoder"
        op = "push" if typ=="JsonEncoder" and "(System.String, " not in sig else "add"
        return "partial",member_path(typ,op)[1]+" + "+item("Utf16Unit")[0]
    if owner in ("Utils.Biser+JsonDecoder","Utils.Biser+Decoder") and method in ("GetChar","GetChar_NULL"):
        typ = "JsonDecoder" if "JsonDecoder" in owner else "Decoder"
        return "partial",member_path(typ,"get")[1]+" + "+item("Utf16Unit")[0]
    if owner=="Utils.Biser+JsonEncoder":
        if method=="GetJSON":
            targets = ["get_json", "get_json_utf16"] if "GetJSON()" in sig else ["get_json_with_style", "get_json_utf16_with_style"]
            targets += ["get_json_net8", "get_json_utf16_net8"]
            return "partial"," / ".join(member_path("JsonEncoder",name)[1] for name in targets)
        if method=="Add":
            named="(System.String, " in sig
            target="add" if named else "push"
            if sig in ("JsonEncoder Add(System.String)", "JsonEncoder Add(System.String, System.String)"):
                return "partial",member_path("JsonEncoder",target)[1]+" + "+item("Utf16String")[0]
            if "IDictionary" in sig:target+="_dictionary"
            elif "IEnumerable" in sig:target+="_list"
            elif "Dictionary" in sig:target+="_object"
            elif "List" in sig:target+="_array"
            return member_path("JsonEncoder",target)
    if owner=="Utils.Biser+JsonDecoder":
        target={"GetList":"get_list","GetDictionary":"get_dictionary",
                "CheckNull":"check_null","SkipValue":"skip_value"}
        if method in target:return member_path("JsonDecoder",target[method])
        if method=="GetString":
            return "partial",member_path("JsonDecoder","get")[1]+" + "+item("Utf16String")[0]
        if method.startswith("Get"):return member_path("JsonDecoder","get")
    if owner=="Utils.Biser+Encoder":
        if method=="Encode":return member_path("Encoder","encode")
        if method=="Add":
            return member_path("Encoder","add_collection" if "Add[T]" in sig else "add")
        if method=="JSAdd":
            kind=sig.partition("(")[2].rstrip(")")
            target={"Boolean":"add","Byte[]":"js_add_byte_array",
                    "IJSEncoder":"js_add_object","System.Decimal":"js_add_decimal",
                    "System.DateTime":"js_add_date","Double":"js_add_double","Single":"js_add_double",
                    "Int32":"js_add_long","Int64":"js_add_long","UInt32":"js_add_long","UInt64":"js_add_ulong_net8"}
            if kind=="System.String":
                return "partial"," / ".join(member_path("Encoder",name)[1] for name in ("js_add_string","js_add_utf16"))
            if kind in target:return member_path("Encoder",target[kind])
    if owner=="Utils.Biser+Decoder":
        if method=="JSGetString":
            return "partial"," / ".join(member_path("Decoder",name)[1] for name in ("js_get_string","js_get_utf16"))
        if method=="GetString":
            return member_path("Decoder","get_string_net8")
        if method=="GetCollection" and "IDictionary" not in sig:
            primary="get_collection" if "IList" in sig else "visit_collection"
            return "partial"," / ".join(member_path("Decoder",name)[1] for name in (primary,"get_octet_collection_net8"))
        target={"GetBool":"get_bool_net8","GetBool_NULL":"get_nullable_bool_net8",
                "GetUShort":"get_ushort_net8","GetUShort_NULL":"get_nullable_ushort_net8",
                "GetCollection":"get_collection" if "IList" in sig else "visit_collection",
                "CheckNull":"check_null","JSGetDouble":"js_get_double",
                "JSGetLong":"js_get_long","JSGetBool":"js_get_bool_net8","JSGetDate":"js_get_date",
                "JSGetByteArray":"js_get_byte_array"}
        if method in target:return member_path("Decoder",target[method])
        if method.startswith("Get"):return member_path("Decoder","get")
    if owner=="DataTypes.DataTypesConvertor" and method in ("ConvertKey","ConvertValue","ConvertBack"):
        return member_path("DataTypesConvertor",{"ConvertValue":"convert_value","ConvertBack":"convert_back","ConvertKey":"convert_key"}[method])
    if (owner=="Utils.BytesProcessing" and method.startswith("To_")
        and not any(x in method for x in ("LittleEndian","zCompatibility","FixedSizeColumn"))):
        return member_path("Encode","encode") if sig.startswith("Byte[] ") else member_path("FromDbBytes","from_db_bytes")
    if method=="Dispose" and owner in types:return "idiom","Drop"
    func=aliases.get((owner,method))
    if owner=="DataTypes.NestedTable" and method=="CloseTable":return "idiom","Drop"
    if owner in (tx,"DataTypes.NestedTable") and method.startswith(("SelectForward","SelectBackward","Multi_Select")):
        return scan_mapping(owner,method,rest[0])
    if owner=="DBreezeEngine" and method=="GetTransaction":
        func="get_transaction" if sig.endswith("()") else "get_transaction_with_lock"
    if method in functions.get(owner,"").split():
        func=re.sub(r"(?<!^)(?=[A-Z])","_",method).lower()
    if owner in (tx,"DataTypes.NestedTable") and method=="Insert" and "dontUpdateIfExists" in line:func="insert_or_skip"
    if owner=="DataTypes.NestedTable" and method=="Insert" and "refToInsertedValue" in line:func="insert_or_skip"
    if owner=="DataTypes.NestedTable" and method=="Select":func="select_row"
    if owner in (tx,"DataTypes.NestedTable") and method=="RemoveKey" and "deletedValue" in line:func="remove_returning"
    if func:
        if owner in ("Utils.BytesProcessing","Utils.Biser","Utils.Compression","SchemeInternal.DbUserTables"):
            return free_path(func)
        if owner==tx and "AsReadVisibilityScope" in line:
            path=member_path("Transaction",func)[1]
            option=member_path("Transaction","select_with_read_visibility_scope") if method=="Select" else member_path("Scan","with_read_visibility_scope")
            return "partial",path+" / "+option[1]
        if owner == tx and method == "RemoveAllKeys":
            logical = member_path("Transaction", "remove_all_keys")[1]
            recreate = member_path("Transaction", "remove_all_keys_with_recreation")[1]
            return "partial", logical + " / " + recreate
        if owner == "DataTypes.NestedTable":
            path = member_path("NestedTable", func)[1]
            if method == "Select" and "AsReadVisibilityScope" in line:
                return "partial", " / ".join(member_path(t,f)[1] for t,f in (
                    ("NestedTable","as_read"),("NestedRead","committed"),("NestedRead","select_row")))
            if "tableIndex" in line and method.endswith(("Dictionary", "HashSet")):
                path = member_path("NestedTable","get_table")[1] + " / " + path
                if method.startswith("Select"):
                    path += " / " + member_path("NestedRead","get_table")[1]
            if method.startswith("Select") or method in ("GetTable","Count","Min","Max"):
                path += " / " + member_path("NestedRead",func)[1]
                if method == "Count":
                    path += " / " + member_path("NestedRead","try_count")[1]
            return "partial",path
        return member_path(types[owner],func)
    return "pending",""

# Map generic vector methods to both numeric specializations. Verify
# each concrete insert/search overload as well as both nullable readers.
vector_checks=['#[allow(dead_code)]',"fn vectors(t:&mut dbreeze::Transaction<'_>)->dbreeze::Result<()>{"]
vector_inventory=collections.Counter()
def vector_method(signature):
    method=signature.partition("(")[0].split()[-1].partition("[")[0]
    if not method.startswith("Vectors"):return
    if "[TVector](" in signature:
        vector_types=["f32","f64"]
    elif "Single[]" in signature:
        vector_types=["f32"]
    elif "Double[]" in signature:
        vector_types=["f64"]
    else:
        sys.exit("Unexpected vector signature "+signature)
    for num in vector_types:
        vector_inventory[method,num]+=1
        calls={
            "VectorsCount": 'let _:u64=t.vectors_count("v",true)?;',
            "VectorsRemove": 't.vectors_remove("v",&[2_i64])?;',
            "VectorsInsert": 't.vectors_insert("v",&[(2_i64,vec![1.0_NUM])])?;',
            "VectorsSearchSimilar": 'let _:Vec<(i64,NUM)>=t.vectors_search_similar("v",&[1.0_NUM],10,true)?;',
            "VectorsGetAll": 'for r in t.vectors_get_all::<NUM>("v",true)?{let _:(i64,Vec<NUM>)=r?;} '+
                'for r in t.vectors_get_all_nullable::<NUM>("v",true)?{let _:dbreeze::vector::VectorEntry<NUM>=r?;}',
            "VectorsGetByExternalId": 'let _:Vec<(i64,Vec<NUM>)>=t.vectors_get_by_external_id("v",&[2_i64],true)?; '+
                'for r in t.vectors_get_by_external_id_nullable::<NUM>("v",&[2_i64],true)?{let _:dbreeze::vector::VectorEntry<NUM>=r?;}',
        }
        vector_checks.append(calls[method].replace("NUM",num))
        bound_calls={
            "VectorsCount": 'let _:i64=t.vectors_count_net8::<NUM>("v",None,true)?;',
            "VectorsRemove": 't.vectors_remove_net8::<NUM>("v",Some(&[2_i64]),None)?;',
            "VectorsInsert": 't.vectors_insert_net8("v",Some(&mut [(2_i64,vec![1.0_NUM])]),None)?;',
            "VectorsSearchSimilar": 'let _:Vec<(i64,NUM)>=t.vectors_search_similar_net8("v",&mut [1.0_NUM],-1,None,true)?;for r in t.vectors_search_similar_iter_net8("v",&mut [1.0_NUM],-1,None,true){let _:(i64,NUM)=r?;}',
            "VectorsGetAll": 'for r in t.vectors_get_all_net8::<NUM>("v",None,true)?{let _:dbreeze::vector::VectorEntry<NUM>=r?;}for r in t.vectors_get_all_iter_net8::<NUM>("v",None,true){let _:dbreeze::vector::VectorEntry<NUM>=r?;}',
            "VectorsGetByExternalId": 'for r in t.vectors_get_by_external_id_net8::<NUM>("v",&[2_i64],None,true)?{let _:dbreeze::vector::VectorEntry<NUM>=r?;}for r in t.vectors_get_by_external_id_iter_net8::<NUM>("v",&[2_i64],None,true){let _:dbreeze::vector::VectorEntry<NUM>=r?;}',
        }
        vector_checks.append(bound_calls[method].replace("NUM",num))
        if method=="VectorsInsert":
            vector_checks.append('t.enable_vector_cache_replay_net8::<NUM>("v",None)?;'.replace("NUM",num))
            vector_checks.append('t.vectors_insert_nullable_net8::<NUM>("v",Some(&mut [(2,None)]),None)?;'.replace("NUM",num))
            vector_checks.append('t.vectors_insert_ieee_net8::<NUM>("v",Some(&mut [(2,Some(vec![NUM::INFINITY]))]),None)?;'.replace("NUM",num))
            vector_checks.append('t.vectors_insert_repeated_net8::<NUM>("v",&mut [(2,vec![1.0,0.0]),(2,vec![0.0,1.0])],None)?;'.replace("NUM",num))
        if method=="VectorsSearchSimilar":
            vector_checks.append(('let _:Vec<(i64,NUM)>=t.vectors_search_similar_nullable_net8("v",None,-1,None,true)?;'
                                  'for r in t.vectors_search_similar_nullable_iter_net8::<NUM>("v",None,-1,None,true){let _:(i64,NUM)=r?;}').replace("NUM",num))

enum_checks = []
enum_counts = collections.Counter()

@lru_cache(maxsize=None)
def rust_dependencies(profile):
    """Resolve the exact build paths, including Cargo's per-package directories."""
    command = ["cargo", "build", "--lib", "--locked", "--offline",
               "--target-dir", str(profile.parent), "--message-format=json-render-diagnostics"]
    if profile.name == "release":
        command.append("--release")
    messages = check_output(command, cwd=root).splitlines()
    dirs = {Path(file).parent for item in map(json.loads, messages)
            if item["reason"] == "compiler-artifact" and item["target"]["name"] != "dbreeze"
            for file in item["filenames"] if file.endswith((".rlib", ".dll", ".so", ".dylib"))}
    if not dirs:
        sys.exit("No Cargo dependencies for the API checks")
    return [f"-Ldependency={path}" for path in sorted(dirs)]


def compile_public_checks():
    # Ask rustc to evaluate the public discriminants, including generic .NET
    # owner types. Avoid scraping Rust declarations or relying on variant order.
    debug = contract_target / "debug"
    deps = rust_dependencies(debug)
    if scan_overloads != {(tx,"scan"):16,(tx,"multi_scan"):2,("DataTypes.NestedTable","scan"):28}:
        sys.exit(f"Review scan inventory {scan_overloads}")
    scan_checks = [
        "#[allow(dead_code)]",
        "fn check_scans(tx: &dbreeze::Transaction<'_>, writer: &dbreeze::NestedTable<'_>,",
        "               reader: &dbreeze::NestedRead<'_>) -> dbreeze::Result<()> {",
        *scan_calls,
        "    Ok(())",
        "}"
    ]
    if vector_inventory != {(method,n):1 for method in ("VectorsInsert","VectorsRemove","VectorsCount","VectorsSearchSimilar","VectorsGetAll","VectorsGetByExternalId") for n in ("f32","f64")}:
        sys.exit(f"Review vector inventory {vector_inventory}")
    for n in ("f32","f64"):
        vector_checks.append(f't.set_vector_loader("v",|_|Ok(vec![1.0_{n}]));')
        vector_checks.append(f't.set_nullable_vector_loader::<{n}>("v",|_|Ok(None));')
    vector_checks.extend(["Ok(())","}"])
    checks = root / ".artifacts/public_checks.rs"
    checks.write_text("\n".join(enum_checks+scan_checks+vector_checks+type_checks)+"\n", encoding="utf-8")
    check_call(["rustc", "--edition=2024", "--crate-type=lib", "--emit=metadata",
                "--extern", f"dbreeze={debug/'libdbreeze.rlib'}", *deps,
                "--out-dir", str(checks.parent), str(checks)],cwd=root)
    print(f"Type-checked {sum(scan_overloads.values())} scan overloads via {len(scan_calls)} calls")
    print("Type-checked eight vector method signatures, both loader forms and nullable retrieval for f32 and f64")
    print(f"Verified {len(enum_checks)} enum constants against DBreeze.Net8")
    type_contracts.check_static_type(root, debug, deps)

def verify_surface():
    """Verify live signatures and Rust entry points without inheriting historical scores."""
    saved = (root / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
    if len(lines) != 1271 or len(saved) != len(lines) + 1:
        sys.exit("Review number of public exports")
    counts = collections.Counter()
    for i, (line, entry) in enumerate(zip(lines, saved[1:]), 1):
        fields = line.rstrip("\t").split("\t")
        if len(fields) == 3:
            fields.append("-")
        recorded = entry.split("\t", 8)
        if len(fields) != 4 or len(recorded) != 9 or fields != recorded[2:6]:
            sys.exit(f"Review public signature at export {i}: {line}")
        kind, owner, signature, _ = fields
        counts[kind] += 1
        status, path = mapping(line)
        # One overload can require several operations and adapter types.
        targets = set(re.split(r" / | \+ ", recorded[1]))
        if status == "pending" or not path or any(
            part not in targets for part in re.split(r" / | \+ ", path)
        ):
            sys.exit(f"Review Rust mapping for {line}: {path} vs {recorded[1]}")
        if kind == "Method" and owner == "DBreeze.Transactions.Transaction":
            vector_method(signature)
        if kind == "Field":
            value = constants.pop((owner, signature.split()[-1]), None)
            if value is not None:
                if recorded[7] != str(value):
                    sys.exit(f"Review enum value at export {i}: {value} vs {recorded[7]}")
                enum_checks.append(f'const _: () = assert!(dbreeze::{path} as i64 == {value}, "{path}");')
    if constants or len(enum_checks) != 68:
        sys.exit("Incomplete enum mapping")
    # The live mapping can add a reentrant adapter. Still check every
    # historical public method independently, including serialize_net8.
    historical = type_contracts.check_rust_paths(saved, public, signatures)
    targets = type_contracts.check_rust_paths(expected_rows, public, signatures)
    compile_public_checks()
    print(f"Checked {targets} distinct Rust targets including primitive types and adapters "
          f"and {historical} historical targets")
    print(f"PASS 1.149 structural checks for {len(lines)} exports and {sum(operations.values())} accessors")
    print(dict(counts))

def compare_binary(name, library, output, **options):
    import runpy
    binary = output / (name + (".exe" if sys.platform == "win32" else ""))
    check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={library/'libdbreeze.rlib'}",
                *rust_dependencies(library), "-o", str(binary),
                str(root/"tools"/(name+".rs"))], cwd=root)
    results = runpy.run_path(str(root/"tools"/(name+".py")))["compare"](oracle, binary, **options)
    if name in api_evidence.DOMAINS:
        evidence = {**results[0], **results[1]} if name == "commander_cases" else results
        api_evidence.check(api_evidence.DOMAINS[name], evidence)
    if name == "brotli_cases" and not short_run:
        # Keep the separate large quality-11 sweep in the full check only.
        from brotli_quality import compare as compare_quality
        compare_quality(oracle, binary, prefix=[], observe=False)
    return results


call_site_access = dict(access)


def expected_inventory():
    # Keep historical observations intact. Validate the original type digests
    # before replacing the counts and hashes of groups checked on 1.147.
    saved = (root / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
    type_contracts.check_saved(saved, root / "tools/api-types.tsv")
    raw = [line.rsplit("\t", len(type_contracts.TYPE_COLUMNS))[0] for line in saved]
    current = api_evidence.apply_call_sites(raw, probes, call_site_access)
    return type_contracts.attach(api_evidence.projected_rows(current), type_metadata)


expected_rows = expected_inventory()
if short_run:
    verify_surface()
    optimized = {"--gzip", "--formats", "--rows", "--objects", "--nested",
                 "--engine", "--backup", "--converters", "--encoding", "--optional"}
    for flag in selected:
        library = root / ".artifacts/target/release" if flag in optimized else contract_target / "debug"
        for name in api_evidence.PROBES[flag]:
            options = {"release": True} if name == "row_cases" else {}
            compare_binary(name, library, contract_target, **options)
    sys.exit(0)

def virtual_observations(release):
    # The IL token names Object.ToString, not the override. Keep the static
    # inventory intact and store the separate runtime evidence on its row.
    exe = root / ".artifacts" / ("dispatch.exe" if sys.platform=="win32" else "dispatch")
    check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={release/'libdbreeze.rlib'}",
                *rust_dependencies(release), "-o", str(exe), str(root/"tools/dispatch.rs")],cwd=root)
    net = check_output(["dotnet", str(oracle), "wrappers", "dispatch", "-"], cwd=root)
    rust = check_output([str(exe)],cwd=root)
    if net != rust:
        for i,(a,b) in enumerate(zip(net.splitlines(),rust.splitlines())):
            if a!=b:sys.exit(f"ToString mismatch at line {i+1}: {a!r} vs {b!r}")
        sys.exit(f"ToString size mismatch: {len(net)} vs {len(rust)}")
    rows = {}
    for block in net.split(b"@")[1:]:
        name, stream = block.split(b"\n",1)
        owner = name.decode("ascii")
        count = stream.count(b"\n")
        if count != 65799 or not stream.startswith(b"null\n\n"):
            sys.exit(f"Review dispatch stream {owner}: {count}")
        rows[owner,"System.String ToString()"] = [str(count),hashlib.sha256(stream).hexdigest()]
    print(f"Verified {len(rows)} virtual ToString overrides with 65799 cases each")
    return rows


def field_observations():
    # Build from this checkout. Decode 24-bit domains with optimizations
    # enabled and compare buffered pipe streams without intermediate dumps.
    import runpy
    release = root / ".artifacts/target/release"
    deps = rust_dependencies(release)
    executable = root / ".artifacts" / ("small_fields.exe" if sys.platform=="win32" else "small_fields")
    check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={release/'libdbreeze.rlib'}",
                *deps, "-o", str(executable),
                str(root/"tools/small_fields.rs")],cwd=root)
    compare = runpy.run_path(str(root / "tools/field_domains.py"))["compare"]
    arrays = executable.with_name("scalar_arrays" + executable.suffix)
    check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={release/'libdbreeze.rlib'}",
                *deps, "-o", str(arrays),
                str(root/"tools/scalar_arrays.rs")],cwd=root)
    floats = executable.with_name("float_fields" + executable.suffix)
    check_call(["rustc", "-O", "--edition=2024", "--extern", f"dbreeze={release/'libdbreeze.rlib'}",
                *deps, "-o", str(floats),
                str(root/"tools/float_fields.rs")],cwd=root)
    def compare_tool(name, **options):
        return compare_binary(name, release, executable.parent, **options)

    scalar_checks = runpy.run_path(str(root / "tools/scalar_arrays.py"))
    verify_units = runpy.run_path(str(root / "tools/biser_units.py"))["compare"]
    verify_scans = runpy.run_path(str(root / "tools/scan_units.py"))["compare"]
    return (compare(oracle, executable), verify_units(root, oracle, release),
            virtual_observations(release), verify_scans(root, oracle, release),
            scalar_checks["compare_arrays"](oracle, arrays), scalar_checks["compare_floats"](oracle, floats),
            compare_tool("byte_relations"), compare_tool("wide_fields"), compare_tool("byte_actions"),
            compare_tool("text_fields"),compare_tool("clr_text"),compare_tool("decimal_fields"),compare_tool("convert_back"),compare_tool("boxed_fields"),compare_tool("enum_fields"),compare_tool("exception_fields"),compare_tool("varint_fields"),compare_tool("proto_fields"),compare_tool("binary_fields"),compare_tool("js_fields"),compare_tool("frames"),compare_tool("json_writes"),compare_tool("json_reads"),compare_tool("engine_status"),compare_tool("table_masks"),compare_tool("resource_cases"),compare_tool("utility_cases"),compare_tool("multikey_cases"),compare_tool("sync_cases"),compare_tool("marker_cases"),compare_tool("storage_cases"),compare_tool("row_cases",release=True),compare_tool("iteration_cases"),compare_tool("participant_cases"),compare_tool("crud_cases"),compare_tool("commander_cases"),compare_tool("partial_cases"),compare_tool("mutation_cases"),compare_tool("collection_cases"),compare_tool("sorter_cases"),compare_tool("journal_cases"),compare_tool("block_links"),compare_tool("identity_cases"),compare_tool("object_members"),compare_tool("tree_cases"),compare_tool("nested_members"),compare_tool("vector_members"),compare_tool("wabi_cases"),compare_tool("query_blocks"),compare_tool("text_writes"),compare_tool("gzip_cases"),compare_tool("brotli_cases"),compare_tool("backup_cases"),compare_tool("scheme_cases"),compare_tool("serialized_cases"))


domain, units, dispatched, (views, visibility_flags), array_results, float_results, relations, wide, actions, text_fields, clr_fields, decimal_fields, back_fields, boxed_fields, enum_fields, exception_fields, varint_fields, proto_fields, binary_fields, js_fields, frames, json_writes, json_reads, engine_results, masks, resource_results, utility_results, tuple_results, sync_results, marker_results, storage_results, row_results, iteration_results, participant_results, crud_results, (commander_results, server_results), partial_results, mutation_results, collection_results, sorter_results, journal_results, block_results, identity_results, object_results, tree_results, nested_results, vector_results, wabi_results, query_results, edit_results, gzip_results, br_results, ibp_results, scheme_results, serialized_results = field_observations()
virtual_methods = set(dispatched)
out=["status\trust\tkind\tdeclaring_type\tsignature\tparameters\tstatic_net_probes\tenum_value\tfield_type\tfield_cases\tfield_sha256\tfield_edge_cases\tfield_edge_sha256\tnet_accessors\tbiser_type\tbiser_cases\tbiser_files\tbiser_sha256\tvirtual_cases\tvirtual_sha256\tscan_cases\tscan_sha256\tarray_rust\tarray_type\tarray_cases\tarray_sha256\tarray_null\tfloat_cases\tfloat_sha256\tfloat_round_cases\tfloat_round_sha256\tfloat_raw_cases\tfloat_raw_sha256\twide_group\twide_cases\twide_sha256\trelation_group\trelation_cases\trelation_sha256\taction_group\taction_records\taction_sha256\ttext_group\ttext_records\ttext_sha256\tclr_groups\tclr_records\tclr_sha256\tdecimal_groups\tdecimal_records\tdecimal_sha256\tback_group\tback_records\tback_sha256\tboxed_group\tboxed_records\tboxed_sha256\tenum_group\tenum_records\tenum_sha256\texception_group\texception_records\texception_sha256\tvarint_group\tvarint_records\tvarint_sha256\tproto_group\tproto_records\tproto_sha256\tbinary_group\tbinary_records\tbinary_sha256\tjs_group\tjs_records\tjs_sha256\tframe_group\tframe_records\tframe_sha256\tjson_write_group\tjson_write_records\tjson_write_sha256\tjson_read_group\tjson_read_records\tjson_read_sha256\tengine_groups\tengine_records\tengine_sha256\tmask_group\tmask_records\tmask_sha256\tresource_groups\tresource_records\tresource_sha256\tutility_groups\tutility_records\tutility_sha256\ttuple_groups\ttuple_records\ttuple_sha256\tsync_groups\tsync_records\tsync_sha256\tmarker_groups\tmarker_records\tmarker_sha256\tstorage_groups\tstorage_records\tstorage_sha256\trow_groups\trow_records\trow_sha256\titeration_groups\titeration_records\titeration_sha256\tparticipant_groups\tparticipant_records\tparticipant_sha256\tcrud_groups\tcrud_records\tcrud_sha256\tcommander_groups\tcommander_records\tcommander_sha256\tpartial_groups\tpartial_records\tpartial_sha256\tmutation_groups\tmutation_records\tmutation_sha256\tcollection_group\tcollection_records\tcollection_sha256\tsorter_groups\tsorter_records\tsorter_sha256\tjournal_groups\tjournal_records\tjournal_sha256\tblock_groups\tblock_records\tblock_sha256\tidentity_groups\tidentity_records\tidentity_sha256\tobject_groups\tobject_records\tobject_sha256\ttree_groups\ttree_records\ttree_sha256\tnested_groups\tnested_records\tnested_sha256\tvector_groups\tvector_records\tvector_sha256\twabi_groups\twabi_records\twabi_sha256\tquery_groups\tquery_records\tquery_sha256\tedit_groups\tedit_records\tedit_sha256\tgzip_groups\tgzip_records\tgzip_sha256\tbr_groups\tbr_records\tbr_sha256\tibp_groups\tibp_records\tibp_sha256\tscheme_groups\tscheme_records\tscheme_sha256\tserialized_groups\tserialized_records\tserialized_sha256"]
decimal_checks = collections.Counter()
seen_markers = set()
marker_names = set()
crud_methods = {
    "Byte[] InsertDataBlock(Byte[] ByRef, Byte[] ByRef)": "insert-block",
    "Byte[] SelectDataBlock(Byte[] ByRef, Boolean)": "select-block",
    "Byte[] Add(Byte[] ByRef, Byte[] ByRef)": "add1",
    "Byte[] Add(Byte[] ByRef, Byte[] ByRef, Boolean ByRef)": "add2",
    "Byte[] Add(Byte[] ByRef, Byte[] ByRef, Boolean ByRef, Boolean)": "add3",
    "Byte[] Add(Byte[], Byte[])": "add0",
    "Byte[] AddPartially(Byte[] ByRef, Byte[] ByRef, UInt32, Int64 ByRef)": "part1",
    "Byte[] AddPartially(Byte[] ByRef, Byte[] ByRef, UInt32, Int64 ByRef, Boolean ByRef)": "part2",
    "Byte[] AddPartially(Byte[], Byte[], UInt32, Int64 ByRef)": "part0",
    "DBreeze.LianaTrie.LTrieRow GetKey(Byte[] ByRef, DBreeze.Tries.ITrieRootNode, Boolean)": "view",
    "DBreeze.LianaTrie.LTrieRow GetKey(Byte[], Boolean, Boolean)": "get",
    "Void ChangeKey(Byte[] ByRef, Byte[] ByRef)": "rename0",
    "Void ChangeKey(Byte[] ByRef, Byte[] ByRef, Byte[] ByRef, Boolean ByRef)": "rename1",
    "Void Remove(Byte[] ByRef)": "remove0",
    "Void Remove(Byte[] ByRef, Boolean ByRef, Boolean, Byte[] ByRef)": "remove1",
    "Void RemoveAll(Boolean)": "clear"
}
crud_names = set()
commander_counts=collections.Counter()
sorter_counts=collections.Counter()
sorter_names=set()
journal_names=set()
block_names=set()
identity_count=0
nested_count=collections.Counter()
nested_groups=set()
vector_count=collections.Counter()
vector_groups=set()
wabi_count=collections.Counter()
wabi_groups=set()
query_count=collections.Counter()
query_groups=set()
edit_count=collections.Counter()
edit_groups=set()
gzip_count=collections.Counter()
gzip_groups=set()
scheme_counts=collections.Counter()
scheme_groups=set()
serialized_counts=collections.Counter()
serialized_groups=set()
ibp_counts=collections.Counter()
ibp_groups=set()
br_count=collections.Counter()
br_groups=set()
tree_count=collections.Counter()
tree_groups=set()
object_count=collections.Counter()
object_groups=set()
block_counts=collections.Counter()
journal_counts=collections.Counter()
collection_counts=collections.Counter()
mutation_names=set()
mutation_counts=collections.Counter()
partial_names=set()
partial_counts=collections.Counter()
commander_methods=set()
participant_names = set()
iteration_names = set()
row_names = set()
storage_names = set()
storage_ops = {
    ".ctor":"settings names constructor", "DbreezeConfiguration":"settings life restore","StorageFixTime":"settings overlay life restore",
    "Table_FileName":"settings constructor life","Length":"settings alias phases reset life restore",
    "TrieSettings":"settings","Table_Read":"reads pointers phases overlay closed",
    "Table_WriteByOffset":"input pointers alias overlay flush", "Table_WriteToTheEnd":"alias input limit",
    "Commit":"alias phases flush", "Rollback":"input phases flush",
    "TransactionalCommit":"phases alias overlay reset","TransactionalCommitIsFinished":"phases alias",
    "TransactionalRollback":"phases overlay", "Table_Dispose":"reset life closed", "RecreateFiles":"reset limit life",
    "RestoreTableFromTheOtherTable":"restore",
}
marker_page = (docs/item("Net8DataTypesConvertor")[2]).read_text(encoding="utf-8")
def marker_info(*names):
    marker_names.update(names)
    return [",".join(names), *[",".join(marker_results[n][k] for n in names) for k in (0,1)]]
seen_rows = set()
boxed_checks = collections.Counter()
clr_checks = collections.Counter()
float_checks = collections.Counter()
relation_checks = collections.Counter()
action_checks = collections.Counter()
text_checks = collections.Counter()
text_groups = {
    "To_AsciiBytes":"encode","To_UTF8Bytes":"encode","To_UnicodeBytes":"encode","ReverseString":"encode",
    "Ascii_GetString":"decode","UTF8_GetString":"decode","Unicode_GetString":"decode",
    "ToAsciiString":"decode","ToUTF8String":"decode","ToUnicodeString":"decode",
    "ToHex":"format","ToHexFromByteArray":"format","ToBytesString":"format","ToBase64String":"format",
    "ToBytesStringDec":"separator","ToByteArrayFromHex":"parse","To_FixedSizeColumn":"column",
    "From_FixedSizeColumn":"read","ReplaceMultiple":"replace",
}
action_groups = {
    "EnlargeByteArray_BigEndian":"slice", "EnlargeByteArray_LittleEndian":"slice", "Substring":"slice",
    "CopyInside":"move", "CopyInsideArrayCanGrow":"grow", "Concat":"join", "ConcatMany":"many",
    "CloneArray":"number", "Reverse":"number", "RemoveLeadingElement":"number",
    "ToBitArray":"number", "Get_CRC16_AsByteArray":"number",
    "BytesAction_GoUpNextByteStart_NoArrayGrow_BigEndian":"number",
    "BytesAction_GoDownNextByteStart_NoArrayGrow_BigEndian":"number",
    "BytesAction_GoOneBitDown_NoArrayGrow_BigEndian":"number",
    "BytesAction_GoOneBitUp_NoArrayGrow_BigEndian":"number",
    "BytesAction_GoOneBitUp_ArrayGrows_BigEndian":"number",
    "DoubleArrayToByteArray":"double", "ByteArrayToDoubleArray":"double",
}
relation_paths = {
    "_Equals": "equals", "_ByteArrayEquals": "equals", "IfStringArrayStartsWith": "starts_with",
    "_ByteArrayEquals_EqualityBrokenIndex": "equality_broken_index",
    "IfStringArraySmallerThen": "compare", "IfStringArraySmallerOrEqualThen": "compare",
    "IfStringArrayBiggerThen": "compare", "IfStringArrayBiggerOrEqualThen": "compare",
    "IndexOfByteArray": "index_of",
    "_IfPointerIsEmpty": "pointer_empty / pointer_empty_from_array",
    "_IfDynamicDataPointerIsEmpty": "dynamic_pointer_empty / dynamic_pointer_empty_from_array",
    "IndexOfStringInByteArray": "index_of_string / index_of_string_from_array",
    "indexOfStringInByteArray": "index_of_string / index_of_string_from_array",
}
# Only operations exercised against the current DLL receive results.
# Keep the grouped observations for partially covered members as well.
sync_cases = {}
sync_blocks = set()
def bind_sync(owner, signature, sections, alt=None, verified=True):
    key = ("DBreeze."+owner, signature)
    assert key not in sync_cases
    sync_cases[key] = (sections.split(),alt,verified)

for suffix, groups in (("Lock", "lock foreign"), ("SpinLock", "spin")):
    owner = "Utils.DbReaderWriter" + suffix
    raw = "Net8ReaderWriter" + suffix
    bind_sync(owner,"Void .ctor()",groups,(raw,"new"))
    for stem, snake in (("Read","read"), ("Write","write"), ("UpgradeableRead","upgradeable_read")):
        if stem=="UpgradeableRead" and suffix=="SpinLock":
            continue
        for op in ("Enter","Exit"):
            bind_sync(owner,"Void "+op+stem+"Lock()",groups,(raw,op.lower()+"_"+snake+"_lock"))
    if suffix=="Lock":
        bind_sync(owner,"Void Dispose()",groups,(raw,"dispose"))

stat = "Diagnostic.SpeedStatistic"
counter = stat+"+Counter"
bind_sync(counter,"Void .ctor(System.String)","counter",("Counter","new_net8"))
for signature in ("Void Start()", "Void Stop()", "Void Clear()", "UInt64 QuantityRuns",
                  "Int64 ElapsedMs","Int64 ElapsedTicks","Void PrintOut()"):
    bind_sync(counter,signature,"counter registry format" if "PrintOut" in signature else "counter registry")
bind_sync(stat,"Boolean ToConsole","registry")
bind_sync(stat,"Void ClearAll()","registry")
for sig, method in (("Void StartCounter(System.String)","start_counter_net8"),
                    ("Void StopCounter(System.String)","stop_counter_net8"),
                    ("Counter GetCounter(System.String)","get_counter_net8"),
                    ("Void PrintOut(System.String)","print_named_net8"),
                    ("Void PrintOut(System.String, Boolean)","print_named_net8")):
    bind_sync(stat,sig,"null registry format" if "PrintOut" in sig else "null registry",("SpeedStatistic",method))
for sig in ("Void PrintOut()","Void PrintOut(Boolean)"):
    bind_sync(stat,sig,"registry format",("SpeedStatistic","print_all_net8"))

tuple_cases = {}
tuple_blocks = set()
for typ, label in (("MultiKeyDictionary","plain"), ("MultiKeySortedDictionary","sorted"),
                   ("MultiKeyConcurrentSortedDictionary","concurrent")):
    def bind_tuple(signature, sections, methods=(), verified=True):
        key = ("DBreeze.Utils."+typ+"`2", signature)
        assert key not in tuple_cases
        groups = [label+"-"+s if s not in ("dispose","reentry") else s for s in sections.split()]
        tuple_cases[key] = (typ,groups,methods,verified)

    bind_tuple("Void .ctor()", "arity", ("new_net8",))
    if label=="concurrent":
        bind_tuple("Int64 Count", "rows part decode dispose")
        bind_tuple("Void Dispose()", "dispose")
    else:
        bind_tuple("Int64 Count", "rows part decode fields", ("count_net8","set_count_net8"))
        bind_tuple("System.Threading.ReaderWriterLockSlim Sync", "fields")
        bind_tuple(f"DBreeze.Utils.{typ}`2[TKey,TValue] Clone{typ}()", "clone clone-walk",
                   ("get_all_net8","get_by_key_start_net8","serialize_net8"))
    bind_tuple("TValue Item [TKey]","rows arity",("get_or_default",))
    bind_tuple("TValue Get(TKey)","rows",("get_or_default",))
    bind_tuple("Boolean TryGetValue(TKey, TValue ByRef)","rows")
    bind_tuple("Boolean Contains(TKey)","rows")
    bind_tuple("Void Clear()", "rows part decode")
    bind_tuple("Void Remove(TKey)", "rows part")
    bind_tuple("Void Remove(System.Object[])", "rows part", ("remove_prefix_net8",))
    extra=" reentry" if label=="concurrent" else ""
    bind_tuple("Void Add(TKey, TValue)", "rows part insert", ("add_net8",))
    serializer = "serialize_snapshot_net8" if label == "concurrent" else "serialize_net8"
    bind_tuple("Byte[] Serialize()", "encode"+extra, (serializer,))
    bind_tuple("Void Deserialize(Byte[])", "decode load"+extra,
               ("deserialize_net8","deserialize_with_net8","deserialize_using_net8"))
    seq="System.Collections.Generic."+("IReadOnlyList" if label=="concurrent" else "IEnumerable")
    seq+="`1[System.ValueTuple`2[TKey,TValue]] "
    bind_tuple(seq+"GetAll()", "rows arity decode insert encode load")
    prefix_methods=("get_by_key_start_net8",)
    if label!="concurrent":
        prefix_methods+=("iter_by_key_start_net8",)
    bind_tuple(seq+"GetByKeyStart(System.Object[])", "prefix part insert timing", prefix_methods)

for sig, method, group in (
        ("System.Func`2[System.Object,System.Byte[]] ByteArraySerializator","byte_array_serializator","encode"),
        ("System.Func`3[System.Byte[],System.Type,System.Object] ByteArrayDeSerializator","byte_array_de_serializator","load")):
    groups=[kind+"-"+group for kind in ("plain","sorted","concurrent")]+["reentry"]
    tuple_cases[("DBreeze.Utils.MultiKeyDictionary",sig)]=("Net8MultiKeyCodec",groups,(method,),True)

utility_cases = {}
def bind_utility(owner, signature, blocks, verified=True, extra=None):
    key = ("DBreeze.Utils." + owner, signature)
    assert key not in utility_cases
    utility_cases[key] = (blocks.split(), verified, extra)

bind_utility("BloomFilter","Void .ctor()", "bloom-owner", extra=("Net8BloomFilter","filter"))
bind_utility("FastRandom","Void .ctor()", "default clock")
for method in ("CloneByExpressionTree","DeepCopyByExpressionTree"):
    bind_utility("DeepCopyByExpressionTrees", "T "+method+"[T](T, System.Collections.Generic.Dictionary`2[System.Object,System.Object])",
                 "",False,extra=("DeepCopyByExpressionTrees","bind_arc"))
for sig in ("Void .ctor(Int32)", "Void Reinitialise(Int32)"):
    bind_utility("FastRandom", sig, "random bits")
for sig in ("Double NextDouble()", "Single NextFloat()", "Int32 Next()", "UInt32 NextUInt()", "Int32 NextInt()"):
    bind_utility("FastRandom", sig, "random")
for sig in ("Int32 Next(Int32)", "Int32 Next(Int32, Int32)"):
    bind_utility("FastRandom", sig, "random invalid")
bind_utility("FastRandom","Boolean NextBool()", "bits")
bind_utility("FastRandom","Void NextBytes(Byte[])", "bits invalid", extra=("FastRandom","next_bytes_net8"))
for sig, name in (("UInt32 MurmurHash3(Byte[], UInt32)","murmur_hash3"),
                  ("UInt64 MixedMurMurHash3_64(Byte[])","mixed_64"),
                  ("Byte[] MixedMurMurHash3_128(Byte[])","mixed_128")):
    bind_utility("Hash.MurMurHash",sig,"hash null", extra=("MurmurHash",name+"_net8"))
bind_utility("Hash.MurMurHash","Byte[] MixedMurMurHash3_128_Stream(System.IO.Stream)", "stream null registry",
             True, ("MurmurHash","mixed_128_stream_net8"))
filter_name = "BloomFilter+Filter`1"
for sig in ("Void .ctor(System.Object, IntPtr)", "Int32 Invoke(T)", "Int32 EndInvoke(System.IAsyncResult)",
            "System.IAsyncResult BeginInvoke(T, System.AsyncCallback, System.Object)"):
    bind_utility(filter_name+"+HashFunction",sig,"delegate")
bind_utility(filter_name,"Void .ctor(Int32, Int32)","integer")
bind_utility(filter_name,"Void .ctor(Int32)","capacity custom callback utf16",extra=("BloomFilter","new_net8"))
bind_utility(filter_name,"Void .ctor(Int32, HashFunction)","capacity shape custom callback",extra=("BloomFilter","new_net8"))
bind_utility(filter_name,"Void .ctor(Int32, Single, HashFunction)","shape custom callback",extra=("BloomFilter","with_rate_net8"))
bind_utility(filter_name,"Void .ctor(Int32, Single, HashFunction, Int32, Int32)","shape custom callback",extra=("BloomFilter","with_parameters_net8"))
for sig,op in (("Boolean Contains(T)","contains_net8"), ("Void Add(T)","add_net8")):
    bind_utility(filter_name,sig,"capacity shape callback utf16",extra=("BloomFilter",op))
bind_utility(filter_name,"Double Truthiness","shape callback")
utility_blocks=set()

resource_cases = {}
def bind_resource(signature, blocks, verified=False, extra=None, settings=False):
    key = ("DBreeze.DBreezeResources" + ("+Settings" if settings else ""), signature)
    assert key not in resource_cases
    resource_cases[key] = (blocks.split(), verified, extra)

for sig in ("Void .ctor()", "Boolean FastUpdates", "Boolean HoldInMemory", "Boolean HoldOnDisk",
            "Boolean InsertWithVerification", "Boolean SortingAscending"):
    bind_resource(sig, "flags point bytes batch prefix", True, settings=True)
bind_resource("Void Dispose()", "dispose", True)
bind_resource("Void Remove(System.String)", "remove prefix history dispose", True)
bind_resource("Void Remove(System.Collections.Generic.IList`1[System.String])", "remove prefix dispose", True)
bind_resource("Void Insert(System.Collections.Generic.IDictionary`2[System.String,System.Byte[]], Settings)",
              "bytes dispose repeat pressure boundary", True, "insert_bytes_many_net8")
bind_resource("Void Insert[TValue](System.Collections.Generic.IDictionary`2[System.String,TValue], Settings)",
              "batch prefix history dispose encode pressure boundary", True, "insert_many_net8")
bind_resource("Void Insert[TValue](System.String, TValue, Settings)", "point errors prefix history dispose encode pressure boundary", True, "insert_net8")
bind_resource("TValue Select[TValue](System.String, Settings)", "point bytes errors prefix dispose encode pressure boundary", True, "select_net8")
bind_resource("System.Collections.Generic.IDictionary`2[System.String,TValue] Select[TValue](System.Collections.Generic.IList`1[System.String], Settings)",
              "batch remove errors dispose repeat pressure", True, "select_many_net8")
bind_resource("System.Collections.Generic.IEnumerable`1[System.Collections.Generic.KeyValuePair`2[System.String,TValue]] SelectStartsWith[TValue](System.String, Settings)",
              "prefix history errors dispose live mutable", True, "select_starts_with_net8")
resource_blocks=set()

engine_cases = {}
def bind_engine(owner, signature, blocks, verified=False):
    key = ("DBreeze." + owner, signature)
    assert key not in engine_cases
    engine_cases[key] = (blocks.split(), verified)

cfg = "DBreezeConfiguration"
vec_cfg = cfg+"+VectorlayerConfiguration"
text_cfg = cfg+"+TextSearchConfiguration"
for owner in (cfg, vec_cfg, text_cfg):
    bind_engine(owner,"Void .ctor()", "default backup" if owner == cfg else "default", True)
bind_engine(cfg, "Boolean NotifyAhead_WhenWriteTablePossibleDeadlock", "default settings write-guard", True)
bind_engine(cfg, "DBreeze.Storage.Backup Backup", "backup interval", True)
bind_engine(cfg, "System.String DBreezeDataFolderName", "default settings path folder changed init mode-binding", True)
bind_engine(cfg, "eStorage Storage", "default settings open fields folder changed init placement mode-binding", True)
bind_engine(cfg, "VectorlayerConfiguration VectorLayerConfig", "dense fields init dense-binding",True)
bind_engine(cfg, "TextSearchConfiguration TextSearchConfig", "default settings fields init text-binding",True)
bind_engine(cfg, "DBreeze.Storage.RemoteInstance.IRemoteInstanceCommunicator RICommunicator", "default fields init remote-binding remote-idle remote-fixed mode-binding",True)
bind_engine(cfg, "System.Collections.Generic.Dictionary`2[System.String,System.String] AlternativeTablesLocations", "default placement location-binding mixed-route", True)
bind_engine(vec_cfg, "Int32 Dense", "dense", True)
bind_engine(text_cfg, "Boolean UseTextEncryptor", "default settings", True)
for prop in ("DBreeze.TextSearch.ITextStreamCrypto TextEncryptor", "Int32 MaximalWordSize",
             "Int32 MinimalBlockReservInBytes", "Int32 QuantityOfWordsInBlock"):
    bind_engine(text_cfg, prop, "default")
bind_engine("Storage.Backup", "UInt32 IncrementalBackupFileIntervalMin", "interval", True)
bind_engine("Storage.Backup", "System.String BackupFolderName", "backup")
bind_engine("DBreezeEngine", "Void .ctor(System.String)", "path open init", True)
bind_engine("DBreezeEngine", "DBreeze.DBreezeResources Resources", "read binding",True)
bind_engine("DBreezeEngine", "System.Action`2[System.String,System.Object] BackgroundTasksExternalNotifier", "notify",True)
for prop in ("Boolean DBisOperable","Boolean Disposed","System.String DBisOperableReason"):
    bind_engine("DBreezeEngine",prop,"status",True)
for owner in ("DBreezeEngine","DBreezeRemoteEngine"):
    more = " failure remote-binding remote-idle remote-fixed mixed-route" if owner=="DBreezeRemoteEngine" else ""
    bind_engine(owner, "Void .ctor(DBreeze.DBreezeConfiguration)", "status open init changed placement location-binding dense-binding text-binding write-guard mode-binding"+more, True)
    bind_engine(owner, "DBreeze.Scheme Scheme", "open read"+more,True)
    for args in ("","DBreeze.eTransactionTablesLockTypes, System.String[]"):
        groups="read session peer" if args else "read session reserve"
        bind_engine(owner, f"DBreeze.Transactions.Transaction GetTransaction({args})", groups+more, True)
bind_engine("Transactions.Transaction","Int32 ManagedThreadId","session owner",True)
bind_engine("Transactions.Transaction","Void Commit()","owner write-guard cycles")
bind_engine("Transactions.Transaction","Void Rollback()","owner write-guard cycles")
bind_engine("Transactions.Transaction","Int64 CreatedUdt","session",True)
bind_engine("Transactions.Transaction","Void SynchronizeTables(System.String[])","reserve placement owner write-guard",True)
bind_engine("Transactions.Transaction","Void SynchronizeTables(System.Collections.Generic.IList`1[System.String])","reserve",True)
engine_blocks = set()
mask_methods = {
    "UserTableNameIsOk": ("name","user_table_name_is_ok"),
    "UserTablePatternIsOk": ("pattern","user_table_pattern_is_ok"),
    "PatternsIntersect": ("pair","patterns_intersect"),
    "TableNamesContains": ("contains","table_names_contains"),
    "TableNamesIntersect": ("lists","table_names_intersect"),
}
json_read_groups = collections.Counter()
json_read_map = {
    "Void .ctor(System.String, JsonSettings)": ("constructor","with_settings"),
    "Boolean CheckNull()": ("check-null","check_null"),
    "Void SkipValue()": ("skip-value","skip_value"),
    "System.Collections.Generic.IEnumerable`1[System.Int32] GetList(Boolean)": ("list","get_list"),
    "System.Collections.Generic.IEnumerable`1[K] GetDictionary[K](Boolean)": ("dictionary","get_dictionary_utf16"),
    "System.TimeSpan GetTimeSpan()": ("TimeSpan","get"),
}
for name, clr in (
        ("Bool","Boolean"),("Byte","Byte"),("SByte","SByte"),("Short","Int16"),("UShort","UInt16"),
        ("Int","Int32"),("UInt","UInt32"),("Long","Int64"),("ULong","UInt64"),
        ("Float","Single"),("Double","Double"),("DateTime","System.DateTime"),
        ("Decimal","System.Decimal"),("Guid","System.Guid"),("Char","Char"),("String","System.String"),
        ("ByteArray","Byte[]")):
    kind = "ByteArray" if name=="ByteArray" else clr.replace("System.","",1)
    json_read_map[f"{clr} Get{name}()"]=(kind,"get")
    if name not in ("String","ByteArray"):
        nullable = "System.Nullable`1[System."+kind+"]"
        json_read_map[f"{nullable} Get{name}_NULL()"]=(kind+"-nullable","get")
json_write_groups = collections.Counter()
json_write_map = {
    ("JsonSettings","Void .ctor()"): ("settings-ctor",None),
    ("JsonSettings","DateTimeStyle DateFormat"): ("date-format",None),
    ("JsonSettings","JsonStringStyle JsonStringFormat"): ("json-style",None),
    ("JsonEncoder","Void .ctor(JsonSettings)"): ("writer-ctor","with_settings"),
    ("JsonEncoder","Void .ctor(IJsonEncoder, JsonSettings)"): ("writer-object","from_object"),
    ("IJsonEncoder","Void BiserJsonEncode(JsonEncoder)"): ("json-interface","encode_properties"),
    ("JsonEncoder","System.String GetJSON()"): ("get-json","get_json"),
    ("JsonEncoder","System.String GetJSON(JsonStringStyle)"): ("get-style","get_json_with_style"),
}
for named, variant in (("System.String, ","-property"),("","-item")):
    method = "add_utf16" if named else "push"
    for name in "Boolean Byte Char DateTime Decimal Double Guid Int16 Int32 Int64 SByte Single UInt16 UInt32 UInt64 TimeSpan String ByteArray".split():
        clr = {"ByteArray":"Byte[]"}.get(name,name)
        if name in ("DateTime","Decimal","Guid","String","TimeSpan"):
            clr = "System."+name
        json_write_map[("JsonEncoder",f"JsonEncoder Add({named}{clr})")] = (name+variant,method)
        if name not in ("TimeSpan","String","ByteArray"):
            nullable = "System.Nullable`1[System."+name+"]"
            json_write_map[("JsonEncoder",f"JsonEncoder Add({named}{nullable})")] = (name+"-nullable"+variant,method)
    for name, signature, target in (
            ("Actions","Add({}System.Collections.Generic.List`1[System.Action])","add_list"),
            ("Members","Add({}System.Collections.Generic.Dictionary`2[System.String,System.Action])","add_dictionary"),
            ("Object","Add({}IJsonEncoder)","add_object"),
            ("List","Add[T]({}System.Collections.Generic.IEnumerable`1[T], System.Action`1[T])","add_list"),
            ("Dictionary","Add[K,V]({}System.Collections.Generic.IDictionary`2[K,V], System.Action`1[V])","add_dictionary")):
        json_write_map[("JsonEncoder","JsonEncoder "+signature.format(named))]=(name+variant,target)
frame_groups = collections.Counter()
frame_map = {
    ("Encoder","Void .ctor(Encoder)"): ("encoder-ctor","Net8Encoder","nested"),
    ("Encoder","Void .ctor(IEncoder)"): ("object-ctor","Net8Encoder","from_object"),
    ("Encoder","Encoder Add(IEncoder)"): ("add-object","Net8Encoder","add_object"),
    ("IEncoder","Encoder BiserEncoder(Encoder)"): ("binary-interface","Net8Encode","encode_to"),
    ("IJSEncoder","Encoder BiserJSEncoder(Encoder)"): ("js-interface","JsEncode","write_js"),
    ("Encoder","Byte[] Encode()"): ("encode","Net8Encoder","encode"),
    ("Decoder","Void .ctor(Byte[])"): ("decoder-ctor","Net8Decoder","new"),
    ("Encoder","Encoder Add[T](System.Collections.Generic.IEnumerable`1[T], System.Action`1[T])"):
        ("collection-write","Net8Encoder","add_collection"),
    ("Decoder","System.Collections.Generic.IEnumerable`1[DBreeze.Utils.Biser+Decoder] GetCollection(Boolean)"):
        ("collection-iter","Net8Decoder","visit_collection"),
    ("Decoder","Void GetCollection[K](System.Func`1[K], System.Collections.Generic.IList`1[K], Boolean)"):
        ("collection-list","Net8Decoder","get_list_into"),
    ("Decoder","Void GetCollection[K](System.Func`1[K], System.Collections.Generic.ISet`1[K], Boolean)"):
        ("collection-set","Net8Decoder","get_set_into"),
    ("Decoder","Void GetCollection[K,V](System.Func`1[K], System.Func`1[V], System.Collections.Generic.IDictionary`2[K,V], Boolean)"):
        ("collection-map","Net8Decoder","get_dictionary_into")
}
js_groups = collections.Counter()
js_map = {}
for name, clr in (
        ("Int32","Int32"),("UInt32","UInt32"),("Int64","Int64"),("UInt64","UInt64"),
        ("Boolean","Boolean"),("Single","Single"),("Double","Double"),
        ("Decimal","System.Decimal"),("Object","IJSEncoder"),("ByteArray","Byte[]"),
        ("String","System.String"),("DateTime","System.DateTime")):
    js_map[("Encoder",f"Encoder JSAdd({clr})")]=name+"-write"
for name, clr in (("Long","Int64"),("Bool","Boolean"),("Double","Double"),
                  ("ByteArray","Byte[]"),("Date","System.DateTime"),("String","System.String")):
    js_map[("Decoder",f"{clr} JSGet{name}()")]=name+"-read"
binary_groups = collections.Counter()
binary_map = {}
for name, clr in (
        ("Bool","Boolean"),("Byte","Byte"),("SByte","SByte"),
        ("Short","Int16"),("UShort","UInt16"),("Int","Int32"),("UInt","UInt32"),
        ("Long","Int64"),("ULong","UInt64"),("Float","Single"),("Double","Double"),
        ("DateTime","System.DateTime"),("Decimal","System.Decimal"),("Guid","System.Guid"),
        ("Char","Char"),("String","System.String"),("ByteArray","Byte[]")):
    binary_map[("Encoder",f"Encoder Add({clr})")]=name+"-write"
    binary_map[("Decoder",f"{clr} Get{name}()")]=name+"-read"
    if name not in ("String","ByteArray"):
        nullable = "System.Nullable`1[System."+clr.replace("System.","",1)+"]"
        binary_map[("Encoder",f"Encoder Add({nullable})")]=name+"-nullable-write"
        binary_map[("Decoder",f"{nullable} Get{name}_NULL()")]=name+"-nullable-read"
binary_map[("Decoder","Boolean CheckNull()")]="CheckNull-read"
proto_groups = collections.Counter()
proto_map = {
    prefix+"_"+wire: (label+"-"+direction, prefix.lower()+"_"+function)
    for prefix, direction in (("Encode","write"),("Decode","read"))
    for wire, label, function in (
        ("PROTO_ListByteArray","list","list"),
        ("DICT_PROTO_UINT_BYTEARRAY","uint","uint_map"),
        ("DICT_PROTO_STRING_BYTEARRAYHASHSET","blobs","blobs"),
        ("DICT_PROTO_STRING_UINTHASHSET","sets","sets"),
    )
}
varint_groups = collections.Counter()
varint_map = {
    "Byte[] GetVarintBytes(Int64)":("signed","get_signed_varint_bytes"),
    "Byte[] GetVarintBytes(UInt64)":("unsigned","get_varint_bytes"),
    "Int64 EncodeZigZag(Int64, Int32)":("zig","encode_zig_zag_bits"),
    "Int64 DecodeZigZag(UInt64)":("unzig","decode_zig_zag"),
    "UInt64 ToTarget(Byte[], Int32)":("target","to_target"),
}
exception_groups = collections.Counter()
def exception_mapping(kind, owner, signature):
    if kind == "Constructor":
        prefix = {"DBreezeException":"db","TableNotOperableException":"table"}[owner]
        return prefix + {"Void .ctor()":"",
                         "Void .ctor(System.String)":"-message",
                         "Void .ctor(System.String, System.Exception)":"-inner"}[signature]
    if owner != "DBreezeException" or kind != "Method":
        sys.exit(f"Review exception member {kind} {owner} {signature}")
    return {"System.Exception Throw(System.Exception)":"cause",
            "System.Exception Throw(eDBreezeExceptions)":"code",
            "System.Exception Throw(eDBreezeExceptions, System.Exception)":"code-inner",
            "System.Exception Throw(eDBreezeExceptions, System.String, System.Exception)":"code-message"}[signature]

direct_methods_missing = set()
stats=collections.Counter()
references=collections.Counter()
for line,probe in zip(lines,probes):
    before = len(scan_labels)
    status,rust=mapping(line)
    fields = line.rstrip("\t").split("\t")
    if len(fields) == 3:
        fields.append("-")
    if len(fields) != 4:
        sys.exit("Unexpected reference fields: " + line)
    if fields[:2]==["Method","DBreeze.Transactions.Transaction"]:vector_method(fields[2])
    if probe != "-":
        references[fields[0]] += 1
    elif fields[0] == "Method":
        direct_methods_missing.add((fields[1], fields[2]))
    constant = constants.pop((fields[1],fields[2].split()[-1]), None) if fields[0]=="Field" else None
    enum_data=["-"]*3
    if constant is not None:
        if not re.fullmatch(r"(?:\w+::)+\w+",rust):
            sys.exit("Invalid enum mapping for " + line)
        enum_checks.append(f'const _: () = assert!(dbreeze::{rust} as i64 == {constant}, "{rust}");')
        owner=rust.rsplit("::",2)[-2]
        enum_counts[owner]+=1
        enum_data=[owner,*enum_fields[owner]]
        status = "constant"
    proto_data=["-"]*3
    if fields[:2]==["Method","DBreeze.Utils.Biser"] and "_PROTO_" in fields[2]:
        method=fields[2].split("(",1)[0].split()[-1]
        group, name = proto_map[method]
        if "ProtoFields" not in probe.split(",") or status!="partial" or rust!=free_path(name)[1]:
            sys.exit(f"Review standalone Biser collection {line} {rust} {probe}")
        rust+=" / "+free_path(name+"_net8")[1]
        proto_groups[group]+=1
        proto_data=[group,*proto_fields[group]]
        status="verified"
    varint_data=["-"]*3
    if fields[:2]==["Method","DBreeze.Utils.Biser"] and fields[2] in varint_map:
        group, name = varint_map[fields[2]]
        if "VarintFields" not in probe.split(",") or status!="partial" or rust!=free_path(name)[1]:
            sys.exit(f"Review Biser integer conversion {line} {rust} {probe}")
        if group=="target":
            rust+=" / "+free_path("to_target_from_array")[1]
        varint_groups[group]+=1
        varint_data=[group,*varint_fields[group]]
        status="verified"
    exc_data=["-"]*3
    if fields[0] != "Type" and fields[1] in ("DBreeze.Exceptions.DBreezeException","DBreeze.Exceptions.TableNotOperableException"):
        owner = fields[1].rsplit(".",1)[-1]
        group = exception_mapping(fields[0],owner,fields[2])
        if status != "partial" or "ExceptionFields" not in probe.split(","):
            sys.exit(f"Missing exception probe {line}")
        if group not in ("db","table"):
            method = "from_utf16" if fields[0]=="Constructor" else "throw_net8"
            rust += " / "+member_path(owner,method)[1]
        rust += " / "+member_path(owner,"message_utf16")[1]
        exception_groups[group]+=1
        exc_data=[group,*exception_fields[group]]
        status="verified"
    observations = ["-"]*5
    if fields[:2]==["Method","DBreeze.Utils.BytesProcessing"] and fields[2] in domain:
        expected, *observations = domain.pop(fields[2])
        if status!="partial" or rust!=expected or probe=="-":
            sys.exit(f"Review field correspondence {fields[2]}: {rust} vs {expected}")
        # There are no additional input lengths for the scalar writers.
        # All values, including null and all UTF-16 code units, were compared.
        status="verified" if fields[2].startswith("Byte[] ") else "field"
    array_data = ["-"]*5
    if fields[:2]==["Method","DBreeze.Utils.BytesProcessing"] and fields[2] in array_results:
        array_data = array_results.pop(fields[2])
        typ, member = rust.split("::")[-2:]
        expected = {
            "from_db_bytes": "from_optional_db_bytes",
            "from_db_le": "from_optional_db_le",
            "first_utf16_unit": "first_utf16_unit_from_array",
            "decode_legacy_date": "decode_legacy_date_from_array",
            "dynamic_u64": "dynamic_u64_from_array",
        }.get(member)
        if not expected or member_path(typ, expected)[1] != array_data[0] or "ScalarArrays" not in probe.split(","):
            sys.exit(f"Review scalar array correspondence {fields[2]}: {rust}, {array_data}")
        if status=="field":
            if observations[0] != array_data[1] and (observations[0],array_data[1]) != ("u16","utf16"):
                sys.exit(f"Review scalar types {fields[2]}")
            # See bytes.md for the partition by length, marker and consumed
            # prefix. None of these readers inspects the remaining suffix.
            status="verified"
    accessor_refs = "-"
    if fields[0] in ("Property","Event"):
        entry = access.pop((fields[1], fields[2]), {})
        expected = ({"add", "remove"},) if fields[0]=="Event" else ({"get"}, {"get","set"})
        if set(entry) not in expected:
            sys.exit(f"Unexpected accessors for {line}: {entry}")
        if "set" in entry:
            # One mapping for a writable property must be a public field.
            # Methods need a separate write operation, including indexers.
            targets = re.split(r" / | \+ ", rust.partition(" (")[0])
            if len(targets) == 1:
                typ, field = rust.split("::")[-2:]
                page = (docs/item(typ)[2]).read_text(encoding="utf-8")
                if f'id="structfield.{field}"' not in page:
                    sys.exit(f"Missing writable Rust field or setter for {line}: {rust}")
            elif len(targets) == 2:
                read, write = (target.rsplit("::", 1) for target in targets)
                if read[0] != write[0] or write[1] not in ("set_"+read[1], "set", "add"):
                    sys.exit(f"Review setter for {line}: {rust}")
            else:
                sys.exit(f"Unexpected getter/setter mapping for {line}: {rust}")
        callers = {s for names in entry.values() for s in names.split(",")}
        if callers != set(probe.split(",")):
            sys.exit(f"Inconsistent accessor references for {line}")
        accessor_refs = " / ".join(f"{op}={entry[op]}" for op in sorted(entry))
    evidence = ["-"]*4
    if fields[0]=="Method" and (fields[1],fields[2]) in units:
        expected, *evidence = units.pop((fields[1],fields[2]))
        if status!="partial" or rust!=expected or "BiserProbe" not in probe.split(","):
            sys.exit(f"Review Biser correspondence for {line}: {rust}, {probe}")
    sync_data=["-"]*3
    case = sync_cases.pop((fields[1], fields[2]), None)
    if case is not None:
        groups, alt, checked = case
        if status!="partial" or "SyncCases" not in probe.split(","):
            sys.exit(f"Review synchronization probe {line}: {rust}, {probe}")
        if alt:
            rust+=" / "+member_path(*alt)[1]
        if alt==("SpeedStatistic","print_named_net8"):
            rust+=" / "+member_path("SpeedStatistic","print_counter_net8")[1]
        sync_blocks.update(groups)
        sync_data=[",".join(groups), *[",".join(sync_results[g][pos] for g in groups) for pos in (0,1)]]
        if checked:
            status="verified"
    tuple_data=["-"]*3
    case = tuple_cases.pop((fields[1], fields[2]), None)
    if case is not None:
        typ, groups, methods, checked = case
        if status!="partial" or "MultiKeyProbe" not in probe.split(","):
            sys.exit(f"Review multi-key probe {line}: {rust}, {probe}")
        for method in methods:
            rust+=" / "+member_path(typ,method)[1]
        tuple_blocks.update(groups)
        tuple_data=[",".join(groups), *[",".join(tuple_results[g][pos] for g in groups) for pos in (0,1)]]
        if checked:
            status="verified"
    utility_data=["-"]*3
    case = utility_cases.pop((fields[1], fields[2]), None)
    if case is not None:
        groups, checked, extra = case
        if status!="partial" or "UtilityCases" not in probe.split(","):
            sys.exit(f"Review utility probe {line}: {rust}, {probe}")
        if extra:
            rust+=" / "+member_path(*extra)[1]
        if fields[1] == "DBreeze.Utils.DeepCopyByExpressionTrees":
            # Keep the exported mapping partial. The historical CLR array
            # emulation is outside the engine compatibility checks.
            rust+=" / "+member_path("DeepCopyByExpressionTrees","bind_rc")[1]
            rust+=" / "+member_path("DeepCopyByExpressionTrees","register_object_type")[1]
            rust+=" / "+member_path("DeepCopyByExpressionTrees","register_reference_array_net8")[1]
            rust+=" / "+member_path("DeepCopyByExpressionTrees","register_plain_object_net8")[1]
        if "registry" in groups:
            rust+=" / "+member_path("MurmurHash","mixed_128_stream_with_converter")[1]
        utility_blocks.update(groups)
        if groups:
            utility_data=[",".join(groups), *[",".join(utility_results[g][pos] for g in groups) for pos in (0,1)]]
        if checked:
            status="verified"
    resource_data=["-"]*3
    case = resource_cases.pop((fields[1], fields[2]), None)
    if case is not None:
        groups, checked, extra = case
        if status!="partial" or "ResourceCases" not in probe.split(","):
            sys.exit(f"Review resource probe {line}: {rust}, {probe}")
        if extra:
            rust+=" / "+member_path("Resources",extra)[1]
        if extra=="select_starts_with_net8":
            rust+=" / "+member_path("ResourcePrefix","settings_mut")[1]
        resource_blocks.update(groups)
        resource_data=[",".join(groups), *[",".join(resource_results[g][pos] for g in groups) for pos in (0,1)]]
        if checked:
            status="verified"
    mask_data=["-"]*3
    if fields[:2]==["Method","DBreeze.SchemeInternal.DbUserTables"]:
        name=fields[2].split("(",1)[0].split()[-1]
        group, function = mask_methods.pop(name)
        if "TablePatterns" not in probe.split(",") or status!="partial" or rust!=free_path(function)[1]:
            sys.exit(f"Review mask handling {line} {rust} {probe}")
        rust+=" / "+free_path(function+"_net8")[1]
        mask_data=[group,*masks.pop(group)]
        status="verified"
    engine_data=["-"]*3
    if fields[1]=="DBreeze.DBreezeEngine" and fields[0]=="Type":
        rust+=" / "+item("Net8Engine")[0]
    case = engine_cases.pop((fields[1], fields[2]), None)
    if case is not None:
        groups, checked = case
        if status!="partial" or "EngineStatusProbe" not in probe.split(","):
            sys.exit(f"Review engine probe {line}: {rust}, {probe}")
        if fields[2] in ("Boolean DBisOperable","System.String DBisOperableReason"):
            op = "is_operable" if fields[2].startswith("Boolean") else "db_is_operable_reason"
            rust += " / " + member_path("EngineStatus", op)[1]
            rust += " / " + member_path("DBreezeRemoteEngine", op)[1]
        if " GetTransaction(DBreeze.eTransactionTablesLockTypes" in fields[2]:
            rust+=" / "+member_path(fields[1].split(".")[-1],"get_transaction_with_lock_net8")[1]
        if fields[2].startswith("Void SynchronizeTables("):
            method="synchronize_tables_list_net8" if "IList" in fields[2] else "synchronize_tables_net8"
            rust+=" / "+member_path("Transaction",method)[1]
        if fields[1]=="DBreeze.DBreezeConfiguration":
            option={"Void .ctor()":"default", "DBreeze.Storage.Backup Backup":"set_backup",
                    "System.String DBreezeDataFolderName":"dbreeze_data_folder_name",
                    "Boolean NotifyAhead_WhenWriteTablePossibleDeadlock":"notify_ahead_when_write_table_possible_deadlock",
                    "eStorage Storage":"storage", "VectorlayerConfiguration VectorLayerConfig":"vector_layer_config",
                    "TextSearchConfiguration TextSearchConfig":"text_search_config",
                    "DBreeze.Storage.RemoteInstance.IRemoteInstanceCommunicator RICommunicator":"ri_communicator",
                    "System.Collections.Generic.Dictionary`2[System.String,System.String] AlternativeTablesLocations":"alternative_tables_locations"}
            rust+=" / "+member_path("Net8Configuration",option[fields[2]])[1]
        if fields[0]=="Constructor" and fields[1] in ("DBreeze.DBreezeEngine","DBreeze.DBreezeRemoteEngine"):
            ctor="new_net8" if fields[1].endswith("RemoteEngine") else ("open_net8" if "String" in fields[2] else "with_config_net8")
            rust+=" / "+member_path(fields[1].split(".")[-1],ctor)[1]
        if fields[2] in ("eStorage Storage","System.String DBreezeDataFolderName","Boolean NotifyAhead_WhenWriteTablePossibleDeadlock","TextSearchConfiguration TextSearchConfig","VectorlayerConfiguration VectorLayerConfig",
                "System.Collections.Generic.Dictionary`2[System.String,System.String] AlternativeTablesLocations") or (
                fields[1]=="DBreeze.DBreezeEngine" and fields[2]=="Void .ctor(DBreeze.DBreezeConfiguration)"):
            rust+=" / "+member_path("DBreezeEngine","with_shared_config_net8")[1]
        if fields[2].endswith(" RICommunicator") or fields[2].endswith(" AlternativeTablesLocations"):
            rust+=" / "+member_path("DBreezeRemoteEngine","new_net8")[1]
        if fields[2]=="Int32 ManagedThreadId":
            for op in ("managed_thread_id_net8","current_managed_thread_id_net8"):
                rust+=" / "+member_path("Transaction",op)[1]
        if fields[2]=="Void Rollback()":
            rust+=" / "+member_path("Transaction","rollback_net8")[1]
            rust+=" / "+member_path("Transaction","enable_vector_cache_replay_net8")[1]
        if fields[2] in ("Void Commit()","Void Rollback()"):
            rust+=" / "+member_path("Transaction","enable_text_cache_replay_net8")[1]
            rust+=" / "+member_path("DBreezeEngine","with_text_queue_replay_net8")[1]
        if fields[2].endswith(" BackgroundTasksExternalNotifier"):
            for op in ("background_tasks_external_notifier","set_background_tasks_external_notifier_net8"):
                rust+=" / "+member_path("DBreezeEngine",op)[1]
        if fields[2]=="DBreeze.DBreezeResources Resources":
            rust+=" / "+member_path("DBreezeEngine","into_net8_engine")[1]
            for op in ("resources","original_resources","set_resources","restore_resources","dispose"):
                rust+=" / "+member_path("Net8Engine",op)[1]
            if "ResourceCases" not in probe.split(","):
                sys.exit(f"Review resources field {probe}")
            rust+=" / "+member_path("DBreezeEngine","resources_net8")[1]
            groups_resource=["dispose","repeat","pressure","boundary"]
            resource_data=[",".join(groups_resource), *[",".join(resource_results[g][pos] for g in groups_resource) for pos in (0,1)]]
        if fields[2]=="Boolean Disposed":
            rust += " / " + member_path("DBreezeRemoteEngine","status")[1]
        groups = api_evidence.engine_groups((fields[1], fields[2]), groups)
        engine_blocks.update(groups)
        engine_data=[",".join(groups), *[",".join(engine_results[g][pos] for g in groups) for pos in (0,1)]]
        if checked:
            status="verified"
    json_read_data=["-"]*3
    if fields[0] in ("Constructor","Method") and fields[1]=="DBreeze.Utils.Biser+JsonDecoder":
        reader=json_read_map.get(fields[2])
        if reader is None or "JsonReads" not in probe.split(",") or status!="partial":
            sys.exit(f"Review JSON reader {line} {rust} {probe}")
        group,method=reader
        rust+=" / "+member_path("Net8JsonDecoder",method)[1]
        if group=="constructor":
            rust+=" / "+member_path("Net8JsonDecoder","with_utf16_settings")[1]
        if group=="dictionary":
            rust+=" / "+member_path("Net8JsonDecoder","get_dictionary")[1]
            rust+=" / "+member_path("Net8JsonDecoder","get_dictionary_net8")[1]
        groups=[group]
        if group=="dictionary":
            groups.append("dictionary-keys")
        if group=="TimeSpan":
            groups.append("duration")
        if group in ("DateTime","DateTime-nullable"):
            groups.append("dates"+group[len("DateTime"):])
            rust+=" / "+member_path("Net8JsonDecoder","set_date_context")[1]
        json_read_groups.update(groups)
        json_read_data=[",".join(groups), *[",".join(json_reads[g][k] for g in groups) for k in (0,1)]]
        status="verified"
    json_write_data=["-"]*3
    if fields[0] in ("Constructor","Method","Property") and fields[1].startswith("DBreeze.Utils.Biser+"):
        writer=json_write_map.get((fields[1].partition("+")[2],fields[2]))
        if writer is not None:
            group,method=writer
            if "JsonWrites" not in probe.split(",") or status!="partial":
                sys.exit(f"Review JSON writer {line} {rust} {probe}")
            if method:
                cls="Net8JsonEncode" if group=="json-interface" else "Net8JsonEncoder"
                rust+=" / "+member_path(cls,method)[1]
                extra={"List-property":"add_enumerable","get-json":"get_json_utf16",
                       "get-style":"get_json_utf16_with_style","writer-ctor":"new"}.get(group)
                if extra:
                    rust+=" / "+member_path(cls,extra)[1]
            json_write_groups[group]+=1
            json_write_data=[group,*json_writes[group]]
            status="verified"
    frame_data=["-"]*3
    if fields[0] in ("Constructor","Method") and fields[1].startswith("DBreeze.Utils.Biser+"):
        frame=frame_map.get((fields[1].partition("+")[2],fields[2]))
        if frame is not None:
            group,cls,method=frame
            if "Frames" not in probe.split(",") or status!="partial":
                sys.exit(f"Review Biser frame {line} {rust} {probe}")
            path=member_path(cls,method)[1]
            if path not in rust.split(" / "):
                rust+=" / "+path
            if group=="encoder-ctor":
                rust+=" / "+member_path("Net8Encoder","new")[1]
            if group=="collection-list":
                rust+=" / "+member_path("Net8Decoder","get_collection")[1]
            frame_groups[group]+=1
            frame_data=[group,*frames[group]]
            status="verified"
    js_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.Utils.Biser+Decoder","DBreeze.Utils.Biser+Encoder"):
        group=js_map.get((fields[1].split("+")[-1], fields[2]))
        if group is not None:
            if "JsFields" not in probe.split(",") or status!="partial":
                sys.exit(f"Review JS Biser {line} {rust} {probe}")
            if group.endswith("-read"):
                name=group.split("-")[0]
                target={"String":"utf16","ByteArray":"byte_array"}.get(name,name.lower())
                rust+=" / "+member_path("Net8Decoder","js_get_"+target)[1]
            elif group in ("DateTime-write","String-write","Decimal-write"):
                method={"DateTime-write":"js_add_date_with_offset","String-write":"js_add_string_net8",
                        "Decimal-write":"js_add_decimal_bits"}[group]
                rust+=" / "+member_path("Encoder",method)[1]
            js_groups[group]+=1
            js_data=[group,*js_fields[group]]
            status="verified"
    binary_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.Utils.Biser+Decoder","DBreeze.Utils.Biser+Encoder"):
        group=binary_map.get((fields[1].split("+")[-1],fields[2]))
        if group is not None:
            if "BinaryFields" not in probe.split(",") or status!="partial":
                sys.exit(f"Review binary scalar {line} {rust} {probe}")
            if group.endswith("-read"):
                name = "check_null" if group=="CheckNull-read" else "get"
                rust+=" / "+member_path("Decoder",name+"_net8")[1]
                rust+=" / "+member_path("Net8Decoder",name)[1]
            elif member_path("Encoder","add")[1] not in rust:
                sys.exit(f"Review binary writer {line} {rust}")
            if group.startswith("String-"):
                rust+=" + "+item("Utf16String")[0]
            binary_groups[group]+=1
            binary_data=[group,*binary_fields[group]]
            status="verified"
    runtime = ["-"]*2
    if fields[0]=="Method" and (fields[1], fields[2]) in dispatched:
        runtime = dispatched.pop((fields[1], fields[2]))
        if probe!="-" or status!="partial" or not rust.endswith("::get"):
            sys.exit(f"Review virtual method mapping for {line}: {rust}, {probe}")
    scan_data = ["-"]*2
    if fields[:2]==["Field","DBreeze.Transactions.Transaction"] and fields[2].startswith("Boolean ReadVisibilityScopeModifier_"):
        if "VisibilityProbe" not in probe.split(",") or status!="partial" or visibility_flags[0]!="780":
            sys.exit(f"Review visibility flags {line} {probe}")
        scan_data=visibility_flags
        status="verified"
    if len(scan_labels)!=before:
        tag = scan_labels[-1]
        if len(scan_labels)!=before+1 or tag not in views or "VisibilityProbe" not in probe.split(","):
            sys.exit(f"Review scan evidence for {line}: {tag}")
        scan_data = views.pop(tag)
        if status!="partial" or scan_data[0]!=("80" if tag[2]=="0" else "160"):
            sys.exit(f"Review scan comparison count for {line}: {scan_data}")
        status="verified"
    float_data = ["-"]*6
    if fields[:2]==["Method","DBreeze.Utils.BytesProcessing"] and "FloatFields" in probe.split(","):
        signature = fields[2]
        if "To_Float_BigEndian(" in signature or "Single" in signature:
            scalar = "f32"
        elif "To_Double_BigEndian(" in signature or "Double" in signature:
            scalar = "f64"
        else:
            sys.exit(f"Unexpected float overload {signature}")
        if rust not in {"data_types::Encode::encode", "utils::FromDbBytes::from_db_bytes"}:
            sys.exit(f"Review floating point path {rust}")
        reader = rust.endswith("::from_db_bytes")
        if status!="partial" or reader!=(array_data[0]!="-"):
            sys.exit(f"Review floating point conversion {line}")
        float_data = float_results[scalar]+float_results["ties"+scalar[1:]]
        float_data+=float_results["raw"+scalar[1:]] if reader else ["-","-"]
        float_checks[scalar]+=1
        status="verified"
    wide_data = ["-"]*3
    if fields[:2]==["Method","DBreeze.Utils.BytesProcessing"] and fields[2] in wide:
        expected, *wide_data = wide.pop(fields[2])
        if status!="partial" or rust!=expected or "WideFields" not in probe.split(","):
            sys.exit(f"Review wide field correspondence {line}: {rust}, {expected}")
        if fields[2].endswith("(Byte[])") and array_data[0]=="-":
            sys.exit(f"No nullable array result for {line}")
        status="verified"
    relation_data = ["-"]*3
    if fields[:3]==["Constructor","DBreeze.Utils.ByteListComparer","Void .ctor()"]:
        if status!="partial" or "ByteRelations" not in probe.split(",") or rust!="utils::ByteListComparer::default":
            sys.exit(f"Review comparer constructor {rust} {probe}")
        relation_data=relations["Compare"]
        status="verified"
    if "ByteRelations" in probe.split(",") and fields[0]=="Method":
        method = fields[2].split("(", 1)[0].split()[-1]
        if fields[1]=="DBreeze.Utils.ByteListComparer" and method=="Compare":
            expected = " / ".join("utils::ByteListComparer::"+m for m in ("compare","compare_arrays","compare_lists"))
        elif fields[1]=="DBreeze.Utils.BytesProcessing" and method in relation_paths:
            methods = relation_paths[method]
            if method=="IndexOfByteArray" and "(Byte[]" in fields[2]:
                methods += " / index_of_in_array"
            expected = " / ".join("utils::BytesProcessing::"+m for m in methods.split(" / "))
        else:
            sys.exit(f"Unexpected byte comparison reference {line}")
        if status!="partial" or expected!=rust or method not in relations:
            sys.exit(f"Review byte comparison {line}: {rust}, {expected}")
        relation_data = relations[method]
        relation_checks[method]+=1
        status="verified"
    action_data = ["-"]*3
    if "ByteActions" in probe.split(",") and fields[0]=="Method":
        method = fields[2].split("(", 1)[0].split()[-1]
        if fields[1]!="DBreeze.Utils.BytesProcessing" or method not in action_groups or status!="partial":
            sys.exit(f"Review byte action {line}: {rust}, {probe}")
        group = action_groups[method]
        if method == "Concat" and "IList" in fields[2]:
            group = "many"
        if group=="many" and rust!="utils::BytesProcessing::"+("concat_list" if "IList" in fields[2] else "concat_many"):
            sys.exit(f"Review concat variant {line}")
        labels = [group, "oversize"] if group=="many" else [group]
        if method=="DoubleArrayToByteArray":
            labels.append("double-length")
            for name in ("doubles_to_bytes_net8","double_array_byte_count_net8"):
                rust+=" / "+member_path("BytesProcessing",name)[1]
        action_data = [",".join(labels)] + [",".join(actions[label][k] for label in labels) for k in (0, 1)]
        action_checks[group]+=1
        status="verified"
    text_data = ["-"]*3
    if "TextFields" in probe.split(",") and fields[0]=="Method":
        method = fields[2].split("(", 1)[0].split()[-1]
        if fields[1] not in ("DBreeze.Utils.BytesProcessing", "DBreeze.Utils.StringProcessing") or \
                method not in text_groups or status!="partial":
            sys.exit(f"Review text conversion {line}: {rust}, {probe}")
        group = text_groups[method]
        if method=="ToBytesString" and ", System.String" in fields[2]:
            group = "separator"
        if group in ("encode","separator","parse","replace","column","read") and " / " not in rust:
            sys.exit(f"Review additional overload {line}")
        text_data = [group, *text_fields[group]]
        text_checks[group]+=1
        status="verified"
    clr_data = ["-"]*3
    if fields[1] in ("DBreeze.DataTypes.DbAscii","DBreeze.DataTypes.DbUTF8","DBreeze.DataTypes.DbUnicode") and fields[0]!="Type":
        name = fields[1].split(".")[-1]
        typ = types["DataTypes."+name]
        wrapper_cases = {
            "Void .ctor(Byte[])": ("bytes", ("from_bytes",)),
            "Void .ctor(System.String)": ("text", ("new",)),
            "System.String Get": ("both", ("get","set")),
            "Byte[] GetBytes()": ("both", ("get_bytes",)),
            "System.String ToString()": ("both", ("get",)),
            f"{fields[1]} op_Implicit(System.String)": ("text", ("new",)),
        }
        part, methods = wrapper_cases[fields[2]]
        expected = " / ".join(member_path(typ, m)[1] for m in methods)
        if expected!=rust or status!="partial" or ("ClrTextProbe" not in probe.split(",") and runtime[0]=="-"):
            sys.exit(f"Review CLR text evidence for {line}")
        groups = [name+suffix for suffix in ("Bytes","Text") if part in ("both",suffix.lower())]
        clr_data = [",".join(groups), *[",".join(clr_fields[g][pos] for g in groups) for pos in (0,1)]]
        raw = " / ".join(member_path("DbText",m)[1].replace("DbText::", f"DbText<{typ}>::") for m in methods)
        rust += " / "+raw
        clr_checks[name]+=1
        status="verified"
    if fields[:2]==["Method","DBreeze.Transactions.Transaction"] and " ChangeKey[" in fields[2]:
        rust+=" / "+member_path("Transaction","change_key_net8")[1]
        if "WasChanged" in line and "NullKeyProbe" not in probe.split(","):
            sys.exit("Review ChangeKey compatibility probe")
    block_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.Transactions.Transaction","DBreeze.DataTypes.NestedTable"):
        operation=fields[2].partition("(")[0].split()[-1].partition("[")[0]
        if operation in ("InsertDataBlock","SelectDataBlock","InsertDataBlockWithFixedAddress","SelectDataBlockWithFixedAddress"):
            nested=fields[1]=="DBreeze.DataTypes.NestedTable"
            fixed=operation.endswith("WithFixedAddress")
            reader=operation.startswith("Select")
            target=("select" if reader else "insert")+"_data_block"+("_with_fixed_address" if fixed else "")+"_net8"
            if "BlockCases" not in probe.split(",") or status!="partial" or nested and fixed:
                sys.exit(f"Review block link {line} {status} {probe}")
            owners=("NestedRead","NestedTable") if nested and reader else ("NestedTable",) if nested else ("Transaction",)
            for owner in owners:
                rust+=" / "+member_path(owner,target)[1]
            groups=["fixed","sentinel","typed"] if fixed else ["child" if nested else "main"]
            if reader:
                groups.append("missing")
            block_names.update(groups)
            block_counts["child" if nested else "main"]+=1
            block_data=[",".join(groups), *[",".join(block_results[g][k] for g in groups) for k in (0,1)]]
            status="verified"
    journal_data=["-"]*3
    if (fields[1], fields[2]) in api_evidence.JOURNAL_OPEN:
        groups=["recover","order"]
        journal_names.update(groups)
        journal_data=[",".join(groups), *[",".join(journal_results[g][k] for g in groups) for k in (0,1)]]
    if fields[1]=="DBreeze.Transactions.TransactionsJournal":
        if fields[0]=="Type":
            rust+=" / "+item("Net8TransactionsJournal")[0]
        else:
            method=fields[2].partition("(")[0].split()[-1]
            groups=api_evidence.JOURNAL[method]
            target={
                ".ctor": "new",
                "GetTransactionNumber": "get_transaction_number",
                "AddTableForTransaction": "add_table_for_transaction",
                "FinishTransaction": "finish_transaction",
                "RemoveTransactionFromDictionary": "remove_transaction_from_dictionary",
                "Dispose": "dispose",
            }[method]
            if "JournalCases" not in probe.split(",") or status!="partial":
                sys.exit(f"Review standalone journal {line} {status} {probe}")
            rust+=" / "+member_path("Net8TransactionsJournal",target)[1]
            if method==".ctor":
                for group,expected in (("open",5),("shared",28),("redirect",12),("live-failure",12)):
                    if journal_results[group][0]!=str(expected):
                        sys.exit(f"Review standalone journal open coverage {group}")
                if any(journal_results[g][0]!="36" for g in ("remote-reset","remote-reopen")):
                    sys.exit("Review remote journal reset coverage")
                if journal_results["recover"][0]!="16" or journal_results["order"][0]!="44":
                    sys.exit("Review engine journal recovery coverage")
                if any(journal_results[g][0]!="28" for g in ("reset-error","reset-redirect")):
                    sys.exit("Review remote journal reset failures")
                if journal_results["route"][0]!="15":
                    sys.exit("Review journal participant routing")
                for target in ("new_net8","from_remote","from_remote_replay_net8","recover_standalone_net8","recover_in_order_net8","recover_remote_in_order_net8"):
                    rust+=" / "+member_path("Net8TransactionsJournal",target)[1]
            status="verified"
            journal_names.update(groups)
            journal_counts[fields[0]]+=1
            journal_data=[",".join(groups), *[",".join(journal_results[g][k] for g in groups) for k in (0,1)]]
    sorter_data=["-"]*3
    if fields[1] in ("DBreeze.Transactions.RandomKeySorter","DBreeze.Transactions.Transaction"):
        is_sorter=fields[1].endswith(".RandomKeySorter")
        groups=[]
        if is_sorter and fields[0]!="Type":
            method=fields[2].partition("(")[0].split()[-1].partition("[")[0]
            groups=["invalid","batch0","repeat0","owner","field"]
            if fields[0] in ("Constructor","Field"):
                groups.insert(0,"limit")
            target={".ctor":"detached","Insert":"insert_net8","Remove":"remove_net8"}.get(method)
            if fields[2]=="Void Flush(System.String)":
                target="flush_table_net8"
            if target:
                rust+=" / "+member_path("RandomKeySorter",target)[1]
        elif not is_sorter and fields[0]=="Field" and fields[2].endswith(" RandomKeySorter"):
            groups=["field","owner","batch0","batch1"]
            rust+=" / "+member_path("Transaction","with_random_key_sorter_net8")[1]
            for op in ("random_key_sorter","set_random_key_sorter","original_sorter","restore","commit","rollback_net8","dispose"):
                rust+=" / "+member_path("Net8SorterField",op)[1]
        elif not is_sorter and fields[0]=="Method":
            method=fields[2].partition("(")[0].split()[-1].partition("[")[0]
            if method in ("InsertRandomKeySorter","RemoveRandomKeySorter"):
                groups=["batch1","repeat1","owner","field"]
                rust+=" / "+member_path("Net8SorterField", "insert_random_key_sorter" if method.startswith("Insert") else "remove_random_key_sorter")[1]
                rust+=" / "+member_path("Transaction", "insert_random_key_sorter_net8" if method.startswith("Insert") else "remove_random_key_sorter_net8")[1]
        if groups:
            if "SorterCases" not in probe.split(",") or status!="partial":
                sys.exit(f"Review sorter {line} {status} {probe}")
            sorter_names.update(groups)
            sorter_counts[fields[0]]+=1
            sorter_data=[",".join(groups), *[",".join(sorter_results[g][k] for g in groups) for k in (0,1)]]
            status="verified"
    collection_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.Transactions.Transaction","DBreeze.DataTypes.NestedTable"):
        operation=fields[2].partition("(")[0].split()[-1].partition("[")[0]
        if operation in ("InsertDictionary","InsertHashSet","SelectDictionary","SelectHashSet"):
            nested=fields[1]=="DBreeze.DataTypes.NestedTable"
            index=2*int(nested)+int("tableIndex" in line)
            group=("map" if operation.endswith("Dictionary") else "set")+str(index)
            if status!="partial" or "CollectionCases" not in probe.split(","):
                sys.exit(f"Review collection probe {line} {probe} {status}")
            if operation.startswith("Select"):
                reader="select_dictionary_net8" if group.startswith("map") else "select_hash_set_net8"
                for owner in (("NestedRead","NestedTable") if nested else ("Transaction",)):
                    rust+=" / "+member_path(owner,reader)[1]
            elif operation=="InsertDictionary" and not nested:
                rust+=" / "+member_path("Transaction","insert_dictionary_net8")[1]
            collection_counts[group,operation[:6]]+=1
            collection_data=[group,*collection_results[group]]
            status="verified"
    mutation_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.Transactions.Transaction","DBreeze.DataTypes.NestedTable"):
        operation=fields[2].partition("(")[0].split()[-1].partition("[")[0]
        nested=fields[1]=="DBreeze.DataTypes.NestedTable"
        label="child" if nested else "main"
        groups=[]
        if operation in ("Insert","ChangeKey","RemoveKey"):
            suffix={"Insert":"add","ChangeKey":"rename","RemoveKey":"remove"}[operation]
            index=fields[2].count(" ByRef")
            if operation=="Insert" and fields[2].endswith("ByRef, Boolean)"):
                index=3
            groups=[f"{label}-{suffix}{index}",f"{label}-point"]
            if nested and operation=="ChangeKey":
                rust+=" / "+member_path("NestedTable","change_key_net8")[1]
        elif not nested and operation=="RestoreTableFromTheOtherFile":
            groups=api_evidence.RESTORE
            rust+=" / "+member_path("Transaction","restore_table_from_the_other_file_net8")[1]
            rust+=" / "+member_path("Transaction","restore_table_from_the_other_file_replay_net8")[1]
            rust+=" / "+member_path("Transaction","read_replaced_table_net8")[1]
            if sum(int(mutation_results[group][0]) for group in groups) != 268:
                sys.exit("Review replacement and reopen observations")
        elif not nested and operation=="Dispose":
            if status!="idiom" or rust!="Drop":sys.exit(f"Review transaction handle {line} {rust}")
            rust+=" / "+member_path("Transaction","dispose_net8")[1]
        elif operation in ("Count","Max","Min","RemoveAllKeys"):
            groups=[f"{label}-bounds",f"{label}-timing"]
            if not nested and operation=="RemoveAllKeys":
                groups.extend(("main-clear","main-clear-null"))
                rust+=" / "+member_path("Transaction","remove_all_keys_net8")[1]
        elif operation in ("Select","SelectDirect"):
            groups=[f"{label}-point",f"{label}-timing",f"{label}-rename2"]
            if operation=="SelectDirect":
                groups.extend((f"{label}-link",f"{label}-end",f"{label}-header",f"{label}-interior",f"{label}-memory"))
                if not nested:groups.extend(("main-root","main-history"))
                groups.append(f"{label}-prefix")
                if mutation_results[groups[-1]][0]!="50":
                    sys.exit(f"Review direct prefix depth {label}")
                groups.append(f"{label}-runs")
                if mutation_results[groups[-1]][0]!="90":
                    sys.exit(f"Review direct removal histories {label}")
                if not nested:
                    groups.append("main-reservation")
                    if mutation_results[groups[-1]][0]!="216":
                        sys.exit("Review direct write reservations")
                groups.append(f"{label}-sibling")
                if mutation_results[groups[-1]][0]!=("1120" if nested else "485"):
                    sys.exit(f"Review direct sibling roots {label}")
                groups.append(f"{label}-sibling-edits")
                if mutation_results[groups[-1]][0]!=("4775" if nested else "2245"):
                    sys.exit(f"Review direct sibling updates {label}")
                for owner in (("NestedRead","NestedTable") if nested else ("Transaction",)):
                    rust+=" / "+member_path(owner,"select_direct_net8")[1]
        elif operation=="Technical_SetTable_OverwriteIsNotAllowed":
            groups=[f"{label}-add3",f"{label}-rename2"]
            if nested:groups.append("handle")
        elif nested and operation in ("CloseTable","Dispose"):
            if status!="idiom" or rust!="Drop":sys.exit(f"Review nested handle {line} {rust}")
            groups=["handle"]
            rust+=" / "+member_path("NestedTable","close_table")[1]+" / "+member_path("NestedTable","into_handle")[1]
            status="partial"
        if groups:
            if "MutationCases" not in probe.split(",") or status!="partial":
                sys.exit(f"Review mutation {line} {probe} {status}")
            if operation not in ("SelectDirect","CloseTable","Dispose","RestoreTableFromTheOtherFile"):
                status="verified"
            mutation_names.update(groups)
            mutation_counts[label]+=1
            mutation_data=[",".join(groups), *[",".join(mutation_results[g][k] for g in groups) for k in (0,1)]]
    partial_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.Transactions.Transaction","DBreeze.DataTypes.NestedTable"):
        operation=fields[2].partition("(")[0].split()[-1]
        if operation=="InsertPart[TKey,TValue]":
            nested=fields[1]=="DBreeze.DataTypes.NestedTable"
            owner="NestedTable" if nested else "Transaction"
            label="child" if nested else "main"
            overload=fields[2].count(" ByRef")
            if status!="partial" or rust!=member_path(owner,"insert_part")[1] or "PartialCases" not in probe.split(","):
                sys.exit(f"Review InsertPart {line} {rust} {probe}")
            groups=[f"{label}{overload}",f"commit-{label}"]
            partial_names.update(groups)
            partial_counts[owner]+=1
            partial_data=[",".join(groups), *[",".join(partial_results[g][k] for g in groups) for k in (0,1)]]
            status="verified"
    commander_data=["-"]*3
    if fields[1]=="DBreeze.Storage.RemoteInstance.RemoteTablesHandler" and fields[0]!="Type":
        name=fields[2].partition("(")[0].split()[-1]
        method,groups={
            ".ctor":("new_net8",["server-init","server-open","server-reopen"]),
            "ParseProtocol":("parse_protocol_net8",sorted(server_results)),
            "Dispose":("dispose",["server-dispose"]),
        }[name]
        if "CommanderCases" not in probe.split(",") or status!=("idiom" if name=="Dispose" else "partial"):
            sys.exit(f"Review remote handler calls {line} {status} {probe}")
        rust+=" / "+member_path("RemoteTablesHandler",method)[1]
        commander_data=[",".join(groups), *[",".join(server_results[g][k] for g in groups) for k in (0,1)]]
        status="verified"
    if fields[1] in ("DBreeze.Storage.RemoteInstance.IRemoteInstanceCommander",
                     "DBreeze.Storage.RemoteInstance.IRemoteInstanceCommunicator"):
        client=fields[1].endswith("Commander")
        alias="Net8RemoteInstanceCommander"
        if fields[0]=="Type":
            if client:
                rust+=" / "+item(alias)[0]
        else:
            required="CommanderCases" if client else "CommanderProbe"
            if status!="partial" or required not in probe.split(","):
                sys.exit(f"Review remote client calls {line} {probe}")
            name=fields[2].partition("(")[0].split()[-1]
            if not client:
                if fields[2]!="Byte[] Send(Byte[])":
                    sys.exit(f"Review communicator {line}")
                groups=sorted(commander_results)
            else:
                mapped={"OpenRemoteTable":("open","open_remote_table"),
                        "CloseRemoteTable":("close","close_remote_table"),
                        "DeleteRemoteTable":("delete","delete_remote_table"),
                        "RollbackFileRecreate":("recreate","rollback_file_recreate")}
                if name in mapped:
                    group,method=mapped[name]
                    groups=[group]
                    alternate=member_path(alias,method)[1]
                    if name=="OpenRemoteTable":
                        alternate+=" / "+member_path(alias,"open_remote_table_utf16")[1]
                else:
                    match=re.fullmatch(r"(Data|Rollback|RollbackHelper)File(Read|Write|Length|Position|Flush)",name)
                    if match is None:
                        sys.exit(f"Review remote file stream {line}")
                    i=str(("Data","Rollback","RollbackHelper").index(match[1]))
                    method=match[2].lower()
                    alternate=member_path(alias,method)[1]
                    if method=="position":
                        alternate+=" / "+member_path(alias,"set_position")[1]
                    alternate+=" ("+member_path("FileKind",match[1])[1]+")"
                    if fields[0]=="Property":
                        if not all("CommanderCases" in names.split(",") for names in entry.values()):
                            sys.exit(f"Missing remote accessor {line} {entry}")
                        groups=["open","read"+i,"write"+i,"close","delete"]
                        if i=="1":
                            groups.append("recreate")
                    else:
                        groups=[method+i]
                rust+=" / "+alternate
            if fields[0]=="Method" and client:
                commander_methods.update(groups)
            commander_counts[fields[0]]+=1
            commander_data=[",".join(groups), *[",".join(commander_results[g][k] for g in groups) for k in (0,1)]]
            status="verified"
    crud_data=["-"]*3
    if fields[0]=="Method" and fields[1] in ("DBreeze.LianaTrie.LTrie","DBreeze.LianaTrie.LTrieRootNode"):
        group=crud_methods.get(fields[2]) if fields[1]=="DBreeze.LianaTrie.LTrie" else (
            "core" if fields[2]=="DBreeze.LianaTrie.LTrieRow GetKey(Byte[], Boolean, Boolean)" else None)
        if group:
            cls="LTrieRootNode" if group in ("view","core") else "LTrie"
            name={"add":"add_net8","part":"add_partially_net8","remove":"remove_net8",
                  "rename":"change_key_net8","view":"get_key_net8","get":"get_key_net8",
                  "core":"get_key_core","clear":"remove_all",
                  "insert-block":"insert_data_block_net8","select-block":"select_data_block_net8"}[group.rstrip("0123")]
            if status!="partial" or "CrudCases" not in probe.split(","):
                sys.exit(f"Review CRUD coverage {line} {probe}")
            if group!="clear":
                alt=member_path(cls,name)[1]
                rust=alt if group=="core" else rust+" / "+alt
            groups=[group,"tiny"] if group in ("add0","get") else [group]
            if group=="insert-block":
                groups+=["block-header","select-block"]
            status="verified"
            crud_names.update(groups)
            crud_data=[",".join(groups), *[",".join(crud_results[g][k] for g in groups) for k in (0,1)]]
    if fields[1]=="DBreeze.LianaTrie.LTrieRootNode":
        if fields[0]=="Type":
            rust+=" / "+item("LTrieRootEditor")[0]
        elif fields[0]=="Constructor":
            rust+=" / "+member_path("LTrieRootEditor","new")[1]+" / "+member_path("LTrie","edit_root")[1]
        elif fields[0]=="Field":
            rust+=" / "+member_path("LTrieRootEditor",rust.split("::")[-1])[1]
        elif fields[0]=="Method" and fields[2] in root_edits:
            if "CrudCases" not in probe.split(",") or status!="partial":
                sys.exit(f"Review root operation {line} {probe}")
            method,group=root_edits[fields[2]]
            rust=member_path("LTrieRootEditor",method)[1]
            groups=["root-"+group,"root-edit"]
            if group in ("add","part","remove","rename"):
                groups+=["root-error"]
            crud_names.update(groups)
            crud_data=[",".join(groups), *[",".join(crud_results[g][k] for g in groups) for k in (0,1)]]
            status="verified"
        elif fields[0]=="Method" and " GetKey(" in fields[2]:
            rust+=" / "+member_path("LTrieRootEditor","get_key")[1]
    participant_data=["-"]*3
    if fields[1]=="DBreeze.Tries.ITrieRootNode" and fields[0]=="Type":
        groups=["interface"]
        for op in ("resolve_root_net8","count_root_net8"):
            rust+=" / "+member_path("LTrie",op)[1]
        participant_names.update(groups)
        participant_data=[",".join(groups), *[",".join(participant_results[g][k] for g in groups) for k in (0,1)]]
    if fields[1] in ("DBreeze.Transactions.ITransactable","DBreeze.SchemeInternal.OpenTable",
                     "DBreeze.Tries.ITrie","DBreeze.LianaTrie.LTrie"):
        name=fields[2].partition("(")[0].split()[-1]
        groups=[]
        if fields[1]=="DBreeze.SchemeInternal.OpenTable":
            groups=["open","usage","closed","swap"]
            if fields[0]=="Type":
                rust+=" / "+item("Net8OpenTable")[0]+" / "+item("SharedTrie")[0]
            else:
                rust+=" / "+member_path("Net8OpenTable",rust.split("::")[-1])[1]
        elif name=="TableName":
            groups=["name"]
            owner="Transactable" if fields[1]=="DBreeze.Transactions.ITransactable" else "LTrie"
            for op in ("table_name_net8","set_table_name_net8"):
                rust+=" / "+member_path(owner,op)[1]
        elif fields[1]=="DBreeze.LianaTrie.LTrie" and name in ("Commit","RollBack"):
            groups=["phase2","reopen2"]
            rust+=" / "+item("Net8StorageLayer")[0]
        elif name in ("ModificationThreadId","TransactionIsFinished","ITRCommit","ITRCommitFinished",
                      "ITRRollBack","SingleCommit","SingleRollback"):
            suffix="0" if fields[1]=="DBreeze.Transactions.ITransactable" else "1"
            groups=["phase"+suffix,"reopen"+suffix]
            if name in ("ModificationThreadId","TransactionIsFinished"):
                groups+=["session"]
                rust+=" / "+member_path("LTrie","modification_session_id")[1]
            else:
                rust+=" / "+item("Net8StorageLayer")[0]
        elif name in ("DtTableFixed","GetTrieReadNode"):
            groups=["root","phase0","phase1"]
            if name=="GetTrieReadNode":
                groups.append("interface")
                rust+=" / "+member_path("LTrie","get_trie_read_node_with_version")[1]
        elif name=="Count":
            groups=["count"]
            if "ITrieRootNode" in fields[2]:
                groups.append("interface")
                rust+=" / "+member_path("LTrie","count_root_net8")[1]
        if groups:
            if "ParticipantCases" not in probe.split(","):
                sys.exit(f"Review participant coverage {line} {probe}")
            if fields[0]!="Type":status="verified"
            participant_names.update(groups)
            participant_data=[",".join(groups), *[",".join(participant_results[g][k] for g in groups) for k in (0,1)]]
    iteration_data=["-"]*3
    if fields[1] in ("DBreeze.LianaTrie.Iterations.Forward","DBreeze.LianaTrie.Iterations.Backward") or (
            fields[1]=="DBreeze.LianaTrie.LTrie" and fields[0]=="Method" and " Iterate" in fields[2]):
        if "IterationCases" not in probe.split(","):
            sys.exit(f"Review iteration coverage {line} {probe}")
        name=fields[2].partition("(")[0].split()[-1]
        on_tree=fields[1]=="DBreeze.LianaTrie.LTrie"
        route=("2" if "ITrieRootNode" in fields[2] else "1") if on_tree else "0"
        backward="Backward" in fields[1] or "IterateBackward" in name
        suffix=route+("b" if backward else "f")
        owner=("Backward" if backward else "Forward") if not on_tree else ("LTrieRootNode" if route=="2" else "LTrie")
        op=re.sub(r"^Iterate(?:Forward|Backward)", "", name)
        if fields[0] in ("Type","Constructor"):
            groups=["all"+suffix,"edge"+suffix]
            if not backward:groups+=["flags","toggle","helper"]
        elif op=="ReturnKeyValuePair":groups=["flags","toggle"]
        elif op=="PrefixDeep":groups=["helper","closest0f"]
        elif op=="StartsWith_Prefix_Helper":
            groups=["helper"]
            rust+=" / "+member_path("Forward","prefix_helper_net8")[1]
        else:
            group={"":"all","ForMinimal":"edge","ForMaximal":"edge","FromTo":"range",
                   "StartFrom":"start","SkipFrom":"after","Skip":"skip",
                   "StartsWith":"prefix","StartsWithClosestToPrefix":"closest"}.get(op)
            if not group:sys.exit(f"Review iteration operation {line}")
            groups=[group+suffix]
            if group=="edge":rust+=" / "+member_path("LTrieRow","key_bytes")[1]
            if group in ("start","range","after","prefix","closest"):
                rust+=" / "+member_path(owner,"iterate_net8")[1]+" / "+item("Iteration")[0]
        if fields[0]!="Type":
            status="verified"
        iteration_names.update(groups)
        iteration_data=[",".join(groups), *[",".join(iteration_results[g][k] for g in groups) for k in (0,1)]]
    row_data=["-"]*3
    if fields[1]=="DBreeze.LianaTrie.LTrie" and (fields[0]=="Constructor" or
            (fields[0]=="Method" and " GetTable(" in fields[2])):
        if "RowCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review raw tree initialization and nested access {line} {status} {probe}")
        if fields[0]=="Constructor":
            groups=["raw-init"]
            rust+=" / "+member_path("LTrie","new_net8")[1]
        else:
            groups=["raw-get","raw-insert","raw-limit","typed-child"]
            for method in ("get_table_net8","insert_table_net8"):
                rust+=" / "+member_path("LTrie",method)[1]
        status="verified"
        row_names.update(groups)
        row_data=[",".join(groups), *[",".join(row_results[g][k] for g in groups) for k in (0,1)]]
    if fields[1]=="DBreeze.LianaTrie.LTrieRootNode" and fields[0] in ("Constructor","Field","Type"):
        if "RowCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review root fields {line} {status} {probe}")
        groups=["root-fields","root-changes","lifetime"]
        if fields[0]=="Type":
            rust+=" / "+item("Net8LTrieRootNode")[0]
        else:
            method="new" if fields[0]=="Constructor" else rust.split("::")[-1]
            rust+=" / "+member_path("Net8LTrieRootNode",method)[1]
            if method=="new":
                rust+=" / "+member_path("LTrieRootNode","into_net8")[1]
            if method=="empty_pointer":rust+=" / "+member_path("Net8LTrieRootNode","new_row")[1]
            if method=="records_count":rust+=" / "+member_path("Net8LTrieRootNode","count")[1]
            status="verified"
        row_names.update(groups)
        row_data=[",".join(groups), *[",".join(row_results[g][k] for g in groups) for k in (0,1)]]
    if fields[1] in ("DBreeze.LianaTrie.LTrieRow","DBreeze.LianaTrie.LTrieSetupKidResult"):
        if "RowCases" not in probe.split(","):
            sys.exit(f"Review mutable row coverage {line} {probe}")
        name=fields[2].partition("(")[0].split()[-1]
        if fields[1]=="DBreeze.LianaTrie.LTrieSetupKidResult":
            groups=["kid"]
            status="verified"
        else:
            if fields[0]=="Type":
                rust+=" / "+item("Net8LTrieRow")[0]+" / "+member_path("LTrieRow","into_net8")[1]
                groups=sorted(g for g in row_results if g not in ("kid","slots","raw-init","raw-limit","raw-insert") and not g.startswith("typed"))
            elif name=="LinkToValue":
                for method in ("link_to_value","link_to_value_mut","set_link_to_value"):
                    rust+=" / "+member_path("Net8LTrieRow",method)[1]
                groups=["init","links","alias","replace","epoch"]
            else:
                rust+=" / "+member_path("Net8LTrieRow",rust.split("::")[-1])[1]
                if name=="Root":groups=["init"]
                elif name=="Exists":groups=["init","point","links","alias","replace"]
                elif name==".ctor":groups=["init","fresh","loaded"]
                else:groups=["point","fresh","large","loaded","replace","redirect","epoch"]
            if fields[0]=="Type":
                rust+=" / "+item("DetachedLTrieRow")[0]+" / "+member_path("Net8LTrieRow","detach")[1]
            else:
                if name in ("LinkToValue","Exists","Root","GetFullValue","GetPartialValue"):
                    method={"LinkToValue":"link_to_value","Exists":"exists","Root":"root",
                            "GetFullValue":"read_full_value","GetPartialValue":"read_partial_value"}[name]
                    rust+=" / "+member_path("DetachedLTrieRow",method)[1]
                    groups.append("lifetime")
                    if name=="Root":
                        rust+=" / "+member_path("Net8LTrieRow","root_with_fields")[1]
                        groups.append("root-changes")
                elif fields[0] not in ("Constructor","Field"):
                    sys.exit(f"Review unrecognized row member {line}")
                status="verified"
        row_names.update(groups)
        row_data=[",".join(groups), *[",".join(row_results[g][k] for g in groups) for k in (0,1)]]
    if fields[1]=="DBreeze.DataTypes.Row`2":
        name=fields[2].partition("(")[0].split()[-1]
        if fields[0]=="Type":
            rust+=" / "+item("Net8DirectRow")[0]
        else:
            if "RowCases" not in probe.split(",") or status!="partial":
                sys.exit(f"Review typed row coverage {line} {probe}")
            method,groups={
                ".ctor":("from_raw","typed typed-convert"),
                "Key":("key","typed typed-convert"),
                "Value":("value","typed-part typed-suffix typed-convert"),
                "TableName":("table_name","typed typed-convert"),
                "Exists":("exists","typed typed-link"),
                "LinkToValue":("link_to_value","typed typed-link"),
                "GetValuePart":(("get_value_from","typed-suffix") if fields[2].count("UInt32")==1 else
                                ("get_value_part","typed-part")),
                "PrintOut":("print_out","typed-print"),
                "GetDataBlock":("get_data_block","typed-block"),
                "GetDataBlockWithFixedAddress[TVal]":("get_data_block_with_fixed_address","typed-block"),
                "ObjectGet[TVal]":("object_get","typed-object"),
                "GetTable":("get_table","typed-child slots"),
            }[name]
            if name=="GetTable":
                rust+=" / "+member_path("Row","get_table_net8")[1]
            if name in (".ctor","Value","Key","Exists"):
                groups+=" typed-registry"
                op="value_with_registry" if name=="Value" else "from_raw_with_registry"
                rust+=" / "+member_path("Net8DirectRow",op)[1]
            if name=="PrintOut":
                rust+=" / "+member_path("Row","print_out_net8")[1]
                groups+=" slots"
            rust+=" / "+member_path("Net8DirectRow",method)[1]
            groups=groups.split()
            row_names.update(groups)
            row_data=[",".join(groups), *[",".join(row_results[g][k] for g in groups) for k in (0,1)]]
            # The CLR constructor can be called before InitDict.
            if name!="ObjectGet[TVal]":
                status="verified"
    if fields[0]=="Method" and fields[1] in ("DBreeze.Transactions.Transaction","DBreeze.DataTypes.NestedTable"):
        name=fields[2].partition("(")[0].split()[-1]
        slot_members={
            ("DBreeze.Transactions.Transaction","SelectTable[TKey]"):[("Transaction","select_table_net8")],
            ("DBreeze.Transactions.Transaction","InsertTable[TKey]"):[("Transaction","insert_table_net8")],
            ("DBreeze.DataTypes.NestedTable","GetTable[TKey]"):[("NestedTable","get_table_net8"),("NestedRead","get_table_net8")],
        }.get((fields[1],name))
        if slot_members:
            if "RowCases" not in probe.split(","):
                sys.exit(f"Review slot coverage {line} {probe}")
            rust+=" / "+" / ".join(member_path(owner,method)[1] for owner,method in slot_members)
            row_data=["slots",*row_results["slots"]]
    storage_data=["-"]*3
    if fields[1] in ("DBreeze.Storage.TrieSettings","DBreeze.Storage.IStorage","DBreeze.Storage.StorageLayer"):
        name=fields[2].partition("(")[0].split()[-1]
        groups=[]
        if fields[1]=="DBreeze.Storage.TrieSettings":
            groups=["settings","limit"]
            status="verified"
        elif name in storage_ops:
            groups=storage_ops[name].split()
            method=rust.split("::")[-1]
            rust+=" / "+member_path("Net8StorageLayer",method)[1]
            if name in ("Table_Read","Table_WriteByOffset"):
                rust+=" / "+item("Net8StorageOffset")[0]
            if name=="Table_Read":
                rust+=" / "+member_path("Storage","table_read_into")[1]
                rust+=" / "+member_path("Net8StorageLayer","table_read_into")[1]
            if name=="Table_WriteByOffset":
                rust+=" / "+member_path("Net8StorageLayer","table_write_shared")[1]
                rust+=" / "+member_path("StorageBuffer","overwrite")[1]
            if name=="TrieSettings":
                rust+=" / "+member_path("Net8StorageLayer","trie_settings_mut")[1]
            extra={".ctor":"new_net8","DbreezeConfiguration":"dbreeze_configuration_mut",
                   "Table_Dispose":"table_dispose_net8","Table_FileName":"table_file_name_net8",
                   "RestoreTableFromTheOtherTable":"restore_table_from_the_other_table_net8"}
            if name in extra:
                rust+=" / "+member_path("Net8StorageLayer",extra[name])[1]
            status="verified"
        elif fields[0]!="Type":
            sys.exit(f"Review storage mapping {line}")
        if groups:
            if "StorageCases" not in probe.split(","):
                sys.exit(f"Review storage coverage {line} {probe}")
            storage_names.update(groups)
            storage_data=[",".join(groups), *[",".join(storage_results[g][k] for g in groups) for k in (0,1)]]
    gzip_data=["-"]*3
    if fields[0]=="Method" and fields[1]=="DBreeze.Utils.Compression":
        if "GzipCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review GZip coverage {line} {status} {probe}")
        if fields[2]=="Byte[] GZip_Compress(Byte[])":
            rust+=" / "+free_path("gzip_compress_net8")[1]
            groups=["pack"]
            status="verified"
        elif fields[2]=="Byte[] GZip_Decompress(Byte[])":
            rust+=" / "+free_path("gzip_decompress_net8")[1]
            groups=["decode","null","short","corrupt","header","tail","members"]
            status="verified"
        else:
            sys.exit(f"Review GZip method {line}")
        gzip_data=[",".join(groups), *[",".join(gzip_results[g][k] for g in groups) for k in (0,1)]]
        gzip_count[fields[0]]+=1
        gzip_groups.update(groups)
    serialized_data=["-"]*3
    if fields[0]!="Type" and fields[1] in ("DBreeze.DataTypes.DbMJSON`1","DBreeze.DataTypes.DbXML`1","DBreeze.Utils.JsonSerializator"):
        if status!="partial" or "SerializedCases" not in probe.split(","):
            sys.exit(f"Review serialized cases {line} {status} {probe}")
        name=rust.rsplit("::",1)[1]
        owner=types[fields[1][8:]]
        prefix="xml" if owner=="DbXml" else "json"
        groups=[prefix+"-string",prefix+"-value"]
        if name in ("default","get","serialized_object","deserialize_mjson"):
            groups.append(prefix+"-load")
        if name=="get" and prefix=="xml":
            groups.append("xml-content")
        if name=="deserialize_mjson":
            groups.append("json-direct")
        if name in ("new","get","deserialize_mjson") and not (owner=="DbMJson" and name=="new"):
            rust+=" / "+member_path(owner,name+"_net8")[1]
        if name=="serialize_mjson":
            rust+=" / "+member_path(owner,"serialize_mjson_string")[1]
        if name=="new":
            rust+=" / "+member_path(owner,"from_utf16")[1]
        serialized_data=[",".join(groups), *[",".join(serialized_results[g][k] for g in groups) for k in (0,1)]]
        serialized_groups.update(groups)
        serialized_counts[fields[0]]+=1
        status="verified"
    scheme_data=["-"]*3
    if fields[1]=="DBreeze.Scheme" and fields[0]!="Type":
        name=fields[2].partition("(")[0].split()[-1]
        expected="idiom" if name=="Dispose" else "partial"
        if status!=expected or "SchemeCases" not in probe.split(","):
            sys.exit(f"Review Scheme coverage {line} {status} {probe}")
        method=api_evidence.SCHEME[name][0]
        groups=api_evidence.scheme_groups(name)
        rust+=" / "+member_path("Scheme",method)[1]
        scheme_data=[",".join(groups), *[",".join(scheme_results[g][k] for g in groups) for k in (0,1)]]
        scheme_groups.update(groups)
        scheme_counts[fields[0]]+=1
        if status=="partial":
            status="verified"
    ibp_data=["-"]*3
    if fields[0]!="Type" and fields[1].startswith("DBreeze.Storage.Backup"):
        expected = "verified" if fields[2]=="UInt32 IncrementalBackupFileIntervalMin" else "partial"
        if status!=expected or "BackupCases" not in probe.split(","):
            sys.exit(f"Review backup coverage {line} {status} {probe}")
        name=fields[2].partition("(")[0].split()[-1]
        if fields[1]=="DBreeze.Storage.Backup":
            groups={"Flush":"folder active","Dispose":"init folder active",
                    "IncrementalBackupFileIntervalMin":"init folder",
                    "BackupFolderName":"init folder active",".ctor":"init folder"}[name]
            if name=="BackupFolderName":
                for m in ("backup_folder_name_net8","set_backup_folder_name_net8"):
                    rust+=" / "+member_path("Backup",m)[1]
            if fields[2]=="Void .ctor(System.String)":
                rust+=" / "+member_path("Backup","new_net8")[1]
        elif fields[1]=="DBreeze.Storage.BackupRestorer":
            groups={".ctor":"paths","BackupFolder":"paths replay","DataBaseFolder":"paths replay",
                    "OnRestore":"event progress","StartRestoration":"paths progress replay files event"}[name]
            other={".ctor":"default","BackupFolder":"backup_folder","DataBaseFolder":"data_base_folder",
                   "OnRestore":"on_restore","StartRestoration":"start_restoration"}[name]
            rust+=" / "+member_path("Net8BackupRestorer",other)[1]
            if name=="OnRestore":
                for m in ("subscribe","unsubscribe","start_restoration"):
                    rust+=" / "+member_path("Net8RestoreEvents",m)[1]
        else:
            groups="state progress event"
        groups=groups.split()
        ibp_data=[",".join(groups), *[",".join(ibp_results[g][k] for g in groups) for k in (0,1)]]
        ibp_counts[fields[0]]+=1
        ibp_groups.update(groups)
        status="verified"
    br_data=["-"]*3
    if fields[0]=="Method" and fields[1]=="DBreeze.Utils.CompressionBrotli":
        if "BrotliCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review Brotli coverage {line} {status} {probe}")
        br_method=fields[2].partition("(")[0].split()[-1].replace("BrotliDBreeze","")
        br_rust=re.sub(r"(?<!^)(?=[A-Z])","_",br_method).lower()
        rust+=" / "+member_path("CompressionBrotli",br_rust+"_net8")[1]
        if br_method in ("CompressFile","CompressFileAsync","DecompressFileAsync"):
            rust+=" / "+member_path("CompressionBrotli",br_rust+"_with_mode_net8")[1]
        br_group={"CompressBytes":"pack","DecompressBytes":"unpack",
                  "CompressStream":"writer","DecompressStream":"reader",
                  "CompressFile":"save","DecompressFile":"load"}[br_method.replace("Async","")]
        # File.Create matches early cancellation as well as successful decoding.
        # Check the cursor overloads as well as arrays, streams and files.
        if br_group=="writer":
            method="compress_memory_stream"+("_async" if br_method.endswith("Async") else "")+"_net8"
            rust+=" / "+member_path("CompressionBrotli",method)[1]
        status="verified"
        if br_method.endswith("Async"):
            br_group+="_async"
        br_data=[br_group,*br_results[br_group]]
        br_count[fields[0]]+=1
        br_groups.add(br_group)
    edit_data=["-"]*3
    if fields[0]!="Type" and fields[1] in ("DBreeze.DBreezeConfiguration+TextSearchConfiguration","DBreeze.Transactions.Transaction"):
        edit_name=fields[2].partition("(")[0].split()[-1]
        edit_ops={
            "TextInsert":("text_insert_net8","insert undo empty fresh limit migrate wire-insert refs bitmap framing metadata indicator-insert"),
            "TextAppend":("text_append_net8","append flag undo empty wire-append refs bitmap metadata indicator-append indicator-missing"),
            "TextRemove":("text_remove_net8","remove empty wire-remove refs bitmap metadata indicator-remove"),
            "TextRemoveAll":("text_remove_all_net8","clear undo empty wire-clear refs bitmap metadata indicator-clear"),
            "TextGetDocumentsSearchables":("text_get_documents_searchables_net8","read undo fresh insert append flag clear remove empty limit migrate indicator-read indicator-missing"),
            "Support_Migration_EncryptTextSearchTable":("support_migration_encrypt_text_search_table","migrate"),
        }
        edit_config=fields[1].endswith("+TextSearchConfiguration")
        if not edit_config and fields[2] in ("Void Commit()","Void Rollback()"):
            group="mixed-"+edit_name.lower()
            expected={"Commit":"168","Rollback":"216"}[edit_name]
            if "TextWrites" not in probe.split(",") or status!="partial" or edit_results[group][0]!=expected:
                sys.exit(f"Review deferred text cycle coverage {group} {status} {probe}")
            groups=[group]
            if edit_name=="Commit":
                if edit_results["mixed-boundary"][0]!="12":
                    sys.exit("Review WABI queue boundary coverage")
                groups.append("mixed-boundary")
            edit_data=[",".join(groups), *[",".join(edit_results[g][k] for g in groups) for k in (0,1)]]
            edit_count[fields[0]]+=1
            edit_groups.update(groups)
        elif edit_config or edit_name in edit_ops:
            expected="verified" if edit_config and edit_name in (".ctor","UseTextEncryptor") else "partial"
            if "TextWrites" not in probe.split(",") or status!=expected:
                sys.exit(f"Review text write coverage {line} {status} {probe}")
            if edit_config:
                edit_method,names={
                    ".ctor": ("default","settings"),
                    "UseTextEncryptor":("use_text_encryptor","settings empty fresh flag"),
                    "TextEncryptor":("text_encryptor","settings migrate fresh insert append remove clear"),
                    "MaximalWordSize":("maximal_word_size","settings limit insert append"),
                    "MinimalBlockReservInBytes":("minimal_block_reserve_in_bytes","settings limit bitmap"),
                    "QuantityOfWordsInBlock":("quantity_of_words_in_block","settings limit refs bitmap"),
                }[edit_name]
                rust+=" / "+member_path("Net8TextSearchConfiguration",edit_method)[1]
            else:
                edit_method,names=edit_ops[edit_name]
                rust+=" / "+member_path("Transaction",edit_method)[1]
            groups=names.split()
            if edit_name in ("TextInsert","TextAppend","TextRemove","TextRemoveAll"):
                rust+=" / "+member_path("Transaction","enable_text_cache_replay_net8")[1]
                rust+=" / "+member_path("DBreezeEngine","with_text_queue_replay_net8")[1]
                for group_prefix, samples in (("cycle-", "320"), ("mixed-", "144")):
                    cycle_group=group_prefix+groups[0]
                    if edit_results[cycle_group][0]!=samples:
                        sys.exit(f"Review text cycle coverage {cycle_group}")
                    groups.append(cycle_group)
                if edit_name=="TextInsert":
                    groups.append("mixed-boundary")
            edit_data=[",".join(groups), *[",".join(edit_results[g][k] for g in groups) for k in (0,1)]]
            edit_count[fields[0]]+=1
            edit_groups.update(groups)
            # Replay is explicit. Longer mixed sequences and other worker
            # schedules still need independent coverage.
            if edit_config or edit_name in ("TextGetDocumentsSearchables","Support_Migration_EncryptTextSearchTable"):
                status="verified"
    query_data=["-"]*3
    if fields[0]!="Type" and (fields[1] in ("DBreeze.TextSearch.BlockAnd","DBreeze.TextSearch.BlockOr","DBreeze.TextSearch.SBlock","DBreeze.TextSearch.TextSearchTable") or (fields[1]=="DBreeze.Transactions.Transaction" and " TextSearch(" in fields[2])):
        if "QueryBlocks" not in probe.split(",") or status!="partial":
            sys.exit(f"Review text query coverage {line} {status} {probe}")
        query_name=fields[2].partition("(")[0].split()[-1]
        query_owner="Net8TextSearchTable"
        if fields[1].endswith((".BlockAnd",".BlockOr")):
            query_owner="Net8TextBlock"
            query_method="block_and" if fields[1].endswith(".BlockAnd") else "block_or"
            groups=["ownership","join"]
        elif fields[0]=="Field":
            query_method,names={
                "Descending": ("descending","initial ascending range"),
                "NoisyQuantity": ("noisy_quantity","initial origin repeat promote"),
                "SearchCriteriaIsNoisy": ("search_criteria_is_noisy","initial origin late repeat ascending promote"),
                "ExternalDocumentIdStart": ("external_document_id_start","initial late repeat ascending range"),
                "ExternalDocumentIdStop": ("external_document_id_stop","initial late repeat ascending range"),
            }[query_name]
            groups=names.split()
        elif query_name=="TextSearch":
            query_owner="Transaction"
            query_method="text_search_table_net8"
            groups=["initial","origin","absent","ownership"]
        elif query_name==".ctor":
            query_method="new"
            groups=["initial","origin","absent","late","repeat","ascending"]
        elif query_name.startswith("Block"):
            query_method={"Block":"block","BlockAnd":"block_and","BlockOr":"block_or"}[query_name]
            groups=["group"]
            if "IEnumerable" in fields[2]:
                query_method+="_words"
            elif query_name=="Block":
                groups.extend(["ownership","join","absent"])
            else:
                groups.extend(["origin","late","repeat","ascending","promote","range"])
        elif query_name=="GetDocumentIDs":
            query_method="document_ids"
            groups=["origin","late","repeat","ascending","promote","range","absent","ownership","group","join"]
        else:
            query_method=query_name.lower()+("_words" if "System.String" in fields[2] else "")
            groups=["join"]
            if query_method in ("and","or"):
                groups.append("ownership")
        rust+=" / "+member_path(query_owner,query_method)[1]
        query_data=[",".join(groups), *[",".join(query_results[g][k] for g in groups) for k in (0,1)]]
        query_count[fields[0]]+=1
        query_groups.update(groups)
        status="verified"
    wabi_data=["-"]*3
    if fields[0]!="Type" and fields[1] in ("DBreeze.TextSearch.ITextStreamCrypto","DBreeze.TextSearch.WabiStreamCrypto","DBreeze.TextSearch.WabiStreamCrypto+AesKeyInfo"):
        wabi_name=fields[2].partition("(")[0].split()[-1]
        if "WabiCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review WABI coverage {line} {status} {probe}")
        if fields[0]=="Property" and (set(entry)!={"get","set"} or any("WabiCases" not in v.split(",") for v in entry.values())):
            sys.exit(f"Review WABI key properties {line} {entry}")
        if fields[1].endswith("+AesKeyInfo"):
            wabi_method="default" if wabi_name==".ctor" else wabi_name.lower()
            rust+=" / "+member_path("Net8AesKeyInfo",wabi_method)[1]
            groups=["blank","hex","random"]
        else:
            wabi_method,names={
                ".ctor": ("from_hex_net8","hex") if "System.String" in fields[2] else ("new_net8","raw"),
                "TextEncrypt":("text_encrypt_net8","encode"),
                "TextDecrypt":("text_decrypt_net8","decode octet"),
                "Helper_TextEncryptor_HEX":("helper_text_encryptor_hex_net8","encode"),
                "GenerateKey":("generate_key_net8","random"),
            }[wabi_name]
            wabi_owner="TextStreamCrypto" if fields[1].endswith(".ITextStreamCrypto") else "WabiStreamCrypto"
            rust+=" / "+member_path(wabi_owner,wabi_method)[1]
            groups=names.split()
        wabi_data=[",".join(groups), *[",".join(wabi_results[g][k] for g in groups) for k in (0,1)]]
        wabi_count[fields[0]]+=1
        wabi_groups.update(groups)
        status="verified"
    vector_data=["-"]*3
    if fields[0]!="Type" and fields[1] in ("DBreeze.HNSW.TurboQuantParams","DBreeze.Transactions.Transaction+VectorTableParameters`1","DBreeze.Transactions.Transaction"):
        vector_name=fields[2].partition("(")[0].split()[-1].partition("[")[0]
        vector_paths={
            "VectorsCount":("vectors_count_net8","bind counts entry fresh defer3 life meta visible directory entry-check failed-write failed-read batches-write batches-read retry-write retry-read retry-remove retry-removed marks-write marks-read marks-address marks-empty chain-write chain-read"),
            "VectorsInsert":("vectors_insert_net8","insert quant boundary after counts defer4 life visible empty-point null-point coordinate-bytes ieee-insert ieee-edges ieee-quant width-try width-file failed-write failed-read batches-write batches-read retry-write retry-read chain-write chain-read"),
            "VectorsRemove":("vectors_remove_net8","counts all ids entry fresh defer5 life meta visible empty-point coordinate-bytes stored-special remove-batch entry-check retry-remove retry-removed marks-write marks-read marks-address marks-empty chain-write chain-read"),
            "VectorsGetAll":("vectors_get_all_net8","all entry bind after defer0 read-all empty-point stored-special ieee-extend ieee-quant width-file failed-read batches-read retry-read retry-removed marks-write marks-read marks-address chain-read"),
            "VectorsGetByExternalId":("vectors_get_by_external_id_net8","ids bind defer1 read-ids empty-point coordinate-bytes ieee-quant retry-read retry-removed marks-write marks-read"),
            "VectorsSearchSimilar":("vectors_search_similar_net8","query entry fresh defer2 read-query dimensions query-norm query-special empty-point null-query stored-special ieee-extend ieee-edges ieee-quant width-file failed-read batches-read retry-read marks-write marks-read"),
        }
        vector_owner="Transaction"
        if fields[1]=="DBreeze.HNSW.TurboQuantParams":
            vector_owner="Net8TurboQuantParams"
            vector_paths={
                ".ctor":("default","defaults clone"),
                "BitWidth":("bit_width","clone quant boundary after"),
                "Mode":("mode","clone quant boundary after"),
                "RandomSeed":("random_seed","clone quant"),
                "IsEnabled":("is_enabled","clone quant"),
                "Clone":("clone","clone"),
            }
        elif fields[1].endswith("VectorTableParameters`1"):
            vector_owner="Net8VectorTableParameters"
            vector_paths={
                ".ctor":("default","defaults params"),
                "GetItem":("get_item","defaults params bind defer0 defer1 defer2"),
                "QuantityOfLogicalProcessorToCompute":("quantity_of_logical_processors_to_compute","defaults params"),
                "BucketSize":("bucket_size","defaults params boundary after"),
                "NeighbourSelection":("neighbour_selection","defaults params"),
                "TurboQuant":("turbo_quant","defaults quant after"),
            }
        if vector_name in vector_paths:
            if "VectorMembers" not in probe.split(",") or status!="partial":
                sys.exit(f"Review vector coverage {line} {status} {probe}")
            if fields[0]=="Property" and "VectorMembers" not in entry.get("get","").split(","):
                sys.exit(f"Review vector property coverage {line} {entry}")
            vector_rust, names=vector_paths[vector_name]
            rust+=" / "+member_path(vector_owner,vector_rust)[1]
            if vector_name=="VectorsRemove":
                rust+=" / "+member_path(vector_owner,"enable_vector_cache_replay_net8")[1]
            if vector_name in ("VectorsGetAll","VectorsGetByExternalId","VectorsSearchSimilar"):
                rust+=" / "+member_path(vector_owner,vector_rust.rpartition("_net8")[0]+"_iter_net8")[1]
            if vector_name in ("VectorsInsert","VectorsSearchSimilar"):
                base=vector_rust.rpartition("_net8")[0]+"_nullable"
                rust+=" / "+member_path(vector_owner,base+"_net8")[1]
                if vector_name=="VectorsInsert":
                    rust+=" / "+member_path(vector_owner,"vectors_insert_ieee_net8")[1]
                    rust+=" / "+member_path(vector_owner,"vectors_insert_repeated_net8")[1]
                    rust+=" / "+member_path(vector_owner,"enable_vector_cache_replay_net8")[1]
                if vector_name=="VectorsSearchSimilar":
                    rust+=" / "+member_path(vector_owner,base+"_iter_net8")[1]
            groups=names.split()
            if "ieee-quant" in groups and "Double[]" in fields[2]:
                groups.remove("ieee-quant")
            groups=api_evidence.vector_groups(fields[2], groups)
            vector_data=[",".join(groups), *[",".join(vector_results[g][k] for g in groups) for k in (0,1)]]
            vector_count[fields[0]]+=1
            vector_groups.update(groups)
            # Keep the original inventory's completion flags separate from
            # the evidence collected against the accepted DLL.
            if vector_name=="VectorsCount":
                for group, records in (("life",768),("meta",540),("visible",144),("directory",192),("entry-check",1536)):
                    if group not in groups or vector_results[group][0]!=str(records):
                        sys.exit(f"Review vector count coverage {group}")
                status="verified"
            if vector_owner!="Transaction" or vector_name in ("VectorsGetAll","VectorsGetByExternalId"):
                status="verified"
    nested_data=["-"]*3
    if fields[0] in ("Method","Property") and fields[1] in ("DBreeze.Transactions.Transaction","DBreeze.DataTypes.NestedTable"):
        name=fields[2].partition("(")[0].split()[-1]
        child=fields[1]=="DBreeze.DataTypes.NestedTable"
        nested_cases={
            "ValuesLazyLoadingIsOn":["absent","open","slot","add","depth","writekey"],
            "InsertTable[TKey]":["open","add","writekey","fail","stored","scope","result","lease"],
            "SelectTable[TKey]":["absent","slot","invalid","depth","stored","scope","result","lease"],
            "GetTable[TKey]":["open","slot","invalid","add","depth","writekey","fail","stored","scope","result","lease"],
            "Dispose":["slot","depth","lease"],"CloseTable":["lease"],
            "Technical_SetTable_OverwriteIsNotAllowed":["scope","result","lease"],
        }
        groups=nested_cases.get(name) if child or name in ("ValuesLazyLoadingIsOn","InsertTable[TKey]","SelectTable[TKey]") else None
        if groups:
            expected="verified" if name=="Technical_SetTable_OverwriteIsNotAllowed" else "partial"
            if "NestedMembers" not in probe.split(",") or status!=expected:
                sys.exit(f"Review nested coverage {line} {status} {probe}")
            if name in ("InsertTable[TKey]","SelectTable[TKey]","GetTable[TKey]") and row_data[0]!="slots":
                sys.exit(f"Lost slot observations {line}")
            if name=="ValuesLazyLoadingIsOn":
                if set(entry)!={"get","set"} or any("NestedMembers" not in v.split(",") for v in entry.values()):
                    sys.exit(f"Review nested accessors {line} {entry}")
                if child:rust+=" / "+member_path("NestedRead","values_lazy_loading_is_on")[1]
            if name in ("CloseTable","Dispose"):
                for ty,method in [("NestedRead","into_handle"),("NestedRead","close_table"),("Net8NestedHandle","close_table")]:
                    rust+=" / "+member_path(ty,method)[1]
            if name=="Technical_SetTable_OverwriteIsNotAllowed":
                rust+=" / "+member_path("NestedRead","technical_set_table_overwrite_is_not_allowed")[1]
            nested_data=[",".join(groups), *[",".join(nested_results[g][k] for g in groups) for k in (0,1)]]
            nested_count[fields[0]]+=1
            nested_groups.update(groups)
            status="verified"
    tree_data=["-"]*3
    if fields[1]=="DBreeze.DataStructures.DataAsTree" and fields[0]!="Type":
        name=fields[2].split("(",1)[0].split()[-1]
        if "TreeCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review tree coverage {line} {status} {probe}")
        if fields[0]=="Constructor":
            if "Transactions.Transaction" in fields[2]:
                groups=["root","empty","draft","reopen"]
                rust+=" / "+member_path("Net8DataAsTree","new")[1]
            else:
                groups=["ctor","write","before"]
                rust+=" / "+member_path("TreeNode","new_net8")[1]
        elif fields[0]=="Field":
            groups=["ctor","root","write","before","edit","after"]
            rust+=" / "+member_path("Net8DataAsTree","root")[1]
        else:
            group_map={
                "GetContent":["write","draft","reopen","before","edit","after"],
                "GetFirstLevelChildrenNodesByParentId":["range"],
                "GetNodesByName":["empty","draft","reopen","before","edit","after"],
                "GetChildren":["empty","draft","reopen","before","edit","after"],
                "GetNodeByParentIdAndNodeId":["empty","draft","reopen","before","edit","after"],
                "ReadOutAllChildrenNodesFromCurrentRecursively":["empty","draft","reopen","before","edit","after"],
                "AddNode":["write","draft","reopen","edit","after","overflow"],
                "AddNodes":["passes","write","draft","reopen","edit","after"],
                "RemoveNode":["before","edit","after"],
            }
            groups=group_map[name]
            method=rust.split("::")[-1]
            if name=="GetFirstLevelChildrenNodesByParentId":
                method="get_first_level_children_nodes_by_parent_id"
            rust+=" / "+member_path("Net8DataAsTree",method)[1]
            if name=="AddNodes":
                rust+=" / "+member_path("Net8DataAsTree","add_nodes_enumerable")[1]
                rust+=" / "+member_path("Net8DataAsTree","try_add_nodes_with")[1]
        tree_data=[",".join(groups), *[",".join(tree_results[g][k] for g in groups) for k in (0,1)]]
        tree_count[fields[0]]+=1
        tree_groups.update(groups)
        status="verified"
    object_data=["-"]*3
    if fields[0] in ("Constructor","Property","Method"):
        name=fields[2].split()[1].split("(")[0].split("[")[0]
        groups=[]
        extra=[]
        if fields[1]=="DBreeze.Objects.DBreezeIndex":
            groups=["index","input","alias","zero","change"]
            if name==".ctor":extra=[("ObjectIndex","from_parts_net8"),("ObjectIndex","from_buffers_net8")]
        elif fields[1]=="DBreeze.Objects.DBreezeObject`1":
            groups=["default","fields","input","create","change","final"]
            if name==".ctor":extra=[("Net8Object","default")]
            elif name=="Indexes":extra=[("Net8Object","indexes_net8"),("Net8Object","set_indexes_net8")]
            else:extra=[("Net8Object","item")]
        elif fields[1]=="DBreeze.Objects.DBreezeObjectInsertResult`1":
            groups=["default","fields","zero","create","change"]
            member={".ctor":"default","PtrToObject":"ptr_to_object","OldEntity":"old_entity",
                    "OldEntityWasFound":"old_entity_was_found","EntityWasInserted":"entity_was_inserted"}
            extra=[("Net8ObjectInsertResult",member[name])]
        elif fields[1]=="DBreeze.DataTypes.Row`2" and name=="ObjectGet":
            if row_data[0]=="-":sys.exit("Lost ObjectGet row coverage")
            extra=[("Row","object_get_converted_net8")]
            groups=["zero","lookup","before","change","flushed","final","removed"]
        elif fields[1]=="DBreeze.Transactions.Transaction":
            if name=="ObjectInsert":
                groups=["input","alias","zero","create","before","change","flushed","final"]
                extra=[("Transaction","object_insert_nullable_net8")]
            elif name=="ObjectRemove":
                groups=["change","flushed","final","removed"]
                extra=[("Transaction","object_remove_net8"),("Transaction","object_remove_checked")]
            elif name=="ObjectGetByFixedAddress":
                groups=["zero","lookup","before","change","flushed","final","removed"]
                extra=[("Transaction","object_get_by_link_net8")]
        if groups:
            if "ObjectMembers" not in probe.split(",") or status!="partial":
                sys.exit(f"Review object coverage {line} {status} {probe}")
            if fields[0]=="Property" and (set(entry)!={"get","set"} or
                    any("ObjectMembers" not in v.split(",") for v in entry.values())):
                sys.exit(f"Review object accessors {line} {entry}")
            for receiver,method in extra:
                rust+=" / "+member_path(receiver,method)[1]
            object_data=[",".join(groups), *[",".join(object_results[g][k] for g in groups) for k in (0,1)]]
            object_count[fields[0]]+=1
            object_groups.update(groups)
            status="verified"
    identity_data=["-"]*3
    marker_data=["-"]*3
    if fields[:2]==["Method","DBreeze.Transactions.Transaction"] and " ObjectGetNewIdentity[" in fields[2]:
        if "MarkerCases" not in probe.split(","):
            sys.exit("Review live identity marker coverage")
        marker_data=marker_info("identities")
        groups=["seed","source","alias","reject","after"]
        if "IdentityCases" not in probe.split(",") or set(groups)!=set(identity_results) or status!="partial":
            sys.exit(f"Review identity coverage {line} {status} {probe}")
        identity_data=[",".join(groups), *[",".join(identity_results[g][k] for g in groups) for k in (0,1)]]
        identity_count+=1
        status="verified"
        rust+=" / "+member_path("Transaction","object_get_new_identity_net8")[1]
    if fields[0]!="Type" and fields[1] in ("DBreeze.Utils.CustomSerializator","DBreeze.DataTypes.DbCustomSerializer`1"):
        if "MarkerCases" not in probe.split(",") or status!="partial":
            sys.exit(f"Review custom callbacks {line} {probe}")
        owner = "Net8CustomSerializator" if fields[1].startswith("DBreeze.Utils.") else "Net8DbCustomSerializer"
        method = rust.rsplit("::",1)[1]
        rust+=" / "+member_path(owner,method)[1]
        if method in ("deserialize_custom","byte_array_deserializator"):
            rust+=" / "+member_path("Net8CustomSerializator","box_enum")[1]
        marker_data=marker_info("handlers","boxing")
        status="verified"
    if fields[:2]==["Method","DBreeze.DataTypes.DataTypesConvertor"]:
        if "MarkerCases" not in probe.split(","):
            sys.exit(f"Review converter coverage {line}")
        marker_data=marker_info("normal","duplicate","swap","nullable","custom","handlers","boxing")
        name=fields[2].split()[1].split("[")[0]
        method={"ConvertKey":"convert_key","ConvertValue":"convert_value","ConvertBack":"convert_back"}[name]
        rust+=" / "+member_path("Net8DataTypesConvertor",method)[1]
        if method!="convert_key":
            rust+=" / "+member_path("Net8DataTypesConvertor",method+"_with")[1]
            rust+=" / "+member_path("Net8DataTypesConvertor",method+"_with_codec")[1]
        if status!="partial":sys.exit(f"Review registry conversion {line}")
        status="verified"
        if "ClrTextProbe" not in probe.split(","):
            sys.exit(f"Missing typed CLR text conversion {line}")
        if "EnumProbe" not in probe.split(","):
            sys.exit(f"Missing enum conversion {line}")
        groups=("i8","u8","i16","u16","i32","u32","i64","u64")
        enum_data=[",".join(groups), *[",".join(enum_fields[g][pos] for g in groups) for pos in (0,1)]]
        if " ConvertKey[" in fields[2]:
            rust += " / "+member_path("DataTypesConvertor","convert_optional_key")[1]
        if " ConvertBack[" in fields[2]:
            if "ConvertBackProbe" not in probe.split(","):
                sys.exit("Missing direct ConvertBack call")
            rust += " / "+member_path("DataTypesConvertor","convert_back_net8")[1]
        clr_data=["Char",*clr_fields["Char"]]
        clr_checks["Char"]+=1
    boxed_data=["-"]*3
    if fields[:2]==["Method","DBreeze.Utils.BytesProcessing"] and "BoxedProbe" in probe.split(","):
        signature = fields[2]
        operation = {
            "Byte[] ToBytes(System.Object[])":("parts",member_path("BytesProcessing","to_bytes")),
            "Byte[] ToBytes(System.Object, System.Object[])":("receiver",member_path("BytesProcessing","to_bytes_with_first")),
            "Byte[] ToIndex(Byte, System.Object[])":("byte",free_path("to_index")),
            "Byte[] ToIndex(Int32, System.Object[])":("int",free_path("to_index")),
        }.get(signature)
        if not operation or operation[1][1]!=rust:
            sys.exit(f"Review composition overload {signature} {rust}")
        group=operation[0]
        rust+=" / "+member_path("Encode","boxed_bytes")[1]
        rust+=" / "+member_path("DataTypesConvertor","box_encoded")[1]
        rust+=" / "+member_path("DataTypesConvertor","custom_value")[1]
        if status!="partial" or set(boxed_fields)!={"parts","receiver","int","byte"}:
            sys.exit(f"Review composition coverage {signature} {status}")
        status="verified"
        boxed_data=[group,*boxed_fields[group]]
        boxed_checks[group]+=1
    back_data=["-"]*3
    if fields[:2]==["Property","DBreeze.DataTypes.Row`2"]:
        prop=fields[2].split()[-1]
        if prop in ("Key","Value"):
            if "ConvertBackProbe" not in probe.split(","):
                sys.exit(f"Review CLR row property {prop}")
            for owner in ("Row","DirectRow"):
                rust+=" / "+member_path(owner,prop.lower()+"_net8")[1]
            seen_rows.add(prop)
    if fields[:2]==["Field","DBreeze.DataTypes.DataTypesConvertor"]:
        marker = fields[2].split()[-1]
        if marker not in back_fields or "ConvertBackProbe" not in probe.split(","):
            sys.exit(f"Review CLR marker {marker}")
        if "MarkerCases" not in probe.split(",") or f'id="structfield.{marker.lower()}"' not in marker_page:
            sys.exit(f"Review mutable field {marker}")
        rust+=" / "+member_path("Net8DataTypesConvertor",marker.lower())[1]
        rust+=" / "+member_path("Net8DataTypesConvertor","initialize")[1]
        marker_data=marker_info(marker,"normal")
        status="verified"
        seen_markers.add(marker)
        back_data=[marker,*back_fields[marker]]
        if marker!="TYPE_OBJECT":
            rust+=" / "+member_path("DataTypesConvertor",marker.lower())[1]
        if marker in ("TYPE_DECIMAL","TYPE_DECIMAL_NULL"):
            companion=item("DecimalBits")[0]
            rust+=" / "+(f"Option<{companion}>" if marker.endswith("_NULL") else companion)
        if marker in ("TYPE_DB_ASCII","TYPE_DB_UNICODE","TYPE_DB_UTF8"):
            rust+=" / "+item("DbText")[0]+"<"+db_types[marker[5:]]+">"
        if marker in ("TYPE_CHAR","TYPE_CHAR_NULL","TYPE_STRING"):
            companion=item("Utf16String" if marker=="TYPE_STRING" else "Utf16Unit")[0]
            rust+=" / "+(f"Option<{companion}>" if marker.endswith("_NULL") else companion)
    decimal_data = ["-"]*3
    if fields[:2]==["Method","DBreeze.Utils.BytesProcessing"] and "DecimalFields" in probe.split(","):
        signature = fields[2]
        decimal_groups = {
            "Byte[] To_15_bytes_array_BigEndian(System.Decimal)": ["thresholds","decimal-write"],
            "Byte[] To_16_bytes_array_BigEndian(System.Nullable`1[System.Decimal])": ["thresholds","decimal-write"],
            "System.Decimal To_Decimal_BigEndian(Byte[])": ["decimal-read"],
            "System.Nullable`1[System.Decimal] To_Decimal_BigEndian_NULL(Byte[])": ["decimal-null"],
        }
        groups = decimal_groups.get(signature)
        if not groups or status!="partial":
            sys.exit(f"Review decimal signature {signature}")
        if len(groups)==1:
            if array_data[0]=="-" or rust!=member_path("FromDbBytes","from_db_bytes")[1]:
                sys.exit(f"Review decimal reader {signature}")
            codec=member_path("DecimalBits","decode")[1]
        else:
            if rust!=member_path("Encode","encode")[1]:
                sys.exit(f"Review decimal encoder {signature}")
            codec=member_path("DecimalBits","encode")[1]
        rust+=" / "+codec
        decimal_data=[",".join(groups), *[",".join(decimal_fields[g][pos] for g in groups) for pos in (0,1)]]
        decimal_checks.update(groups)
        status="verified"
    stats[status]+=1
    out.append("\t".join([status,rust]+fields+[probe, str(constant) if constant is not None else "-"]+observations+[accessor_refs]+evidence+runtime+scan_data+array_data+float_data+wide_data+relation_data+action_data+text_data+clr_data+decimal_data+back_data+boxed_data+enum_data+exc_data+varint_data+proto_data+binary_data+js_data+frame_data+json_write_data+json_read_data+engine_data+mask_data+resource_data+utility_data+tuple_data+sync_data+marker_data+storage_data+row_data+iteration_data+participant_data+crud_data+commander_data+partial_data+mutation_data+collection_data+sorter_data+journal_data+block_data+identity_data+object_data+tree_data+nested_data+vector_data+wabi_data+query_data+edit_data+gzip_data+br_data+ibp_data+scheme_data+serialized_data))
if sync_cases or sync_blocks!=set(sync_results):
    sys.exit(f"Review synchronization coverage {sync_cases} {sync_blocks}")
if tuple_cases or tuple_blocks!=set(tuple_results):
    sys.exit(f"Review multi-key coverage {tuple_cases} {tuple_blocks}")
if utility_cases or utility_blocks!=set(utility_results):
    sys.exit(f"Review utility coverage {utility_cases} {utility_blocks}")
if resource_cases or resource_blocks!=set(resource_results):
    sys.exit(f"Review resource coverage {resource_cases} {resource_blocks}")
if masks or mask_methods:
    sys.exit(f"Review mask coverage {masks} {mask_methods}")
if engine_cases or engine_blocks!=set(engine_results):
    sys.exit(f"Review engine coverage {engine_cases} {engine_blocks}")
if len(json_read_groups)!=42 or json_read_groups!=dict.fromkeys(json_reads,1):
    sys.exit(f"Review Biser JSON readers {json_read_groups}")
if len(json_write_groups)!=84 or json_write_groups!=dict.fromkeys(json_writes,1):
    sys.exit(f"Review Biser JSON writers {json_write_groups}")
if len(frame_groups)!=12 or frame_groups!=dict.fromkeys(frames,1):
    sys.exit(f"Review Biser frames {frame_groups}")
if len(js_groups)!=18 or js_groups!=dict.fromkeys(js_fields,1):
    sys.exit(f"Review JS Biser overloads {js_groups}")
if len(binary_groups)!=65 or binary_groups!=dict.fromkeys(binary_fields,1):
    sys.exit(f"Review binary scalar overloads {binary_groups}")
if len(proto_groups)!=8 or proto_groups!=dict.fromkeys(proto_fields,1):
    sys.exit(f"Review standalone Biser collections {proto_groups}")
if len(varint_groups)!=5 or varint_groups!=dict.fromkeys(varint_fields,1):
    sys.exit(f"Review Biser integer coverage {varint_groups}")
if len(exception_groups)!=10 or exception_groups!=dict.fromkeys(exception_fields,1):
    sys.exit(f"Review exception group coverage {exception_groups}")
if len(enum_counts)!=8 or any(n!=int(enum_fields[g][0]) for g,n in enum_counts.items()):
    sys.exit(f"Review enum groups {enum_counts}")
if boxed_checks!={"parts":1,"receiver":1,"byte":1,"int":1}:
    sys.exit(f"Review object[] coverage {boxed_checks}")
if serialized_counts!={"Method":2,"Constructor":4,"Operator":2,"Property":4} or serialized_groups!=set(serialized_results):
    sys.exit(f"Review serialized cases {serialized_counts} {serialized_groups}")
if scheme_counts!={"Method":6,"Constructor":1} or scheme_groups!=set(scheme_results):
    sys.exit(f"Review Scheme groups {scheme_counts} {scheme_groups}")
if ibp_counts!={"Method":3,"Constructor":4,"Event":1,"Property":6} or ibp_groups!=set(ibp_results):
    sys.exit(f"Review IBP coverage {ibp_counts} {ibp_groups}")
if br_count!={"Method":12} or br_groups!=set(br_results):
    sys.exit(f"Review Brotli coverage {br_count} {br_groups}")
if gzip_count!={"Method":2} or gzip_groups!=set(gzip_results):
    sys.exit(f"Review GZip coverage {gzip_count} {gzip_groups}")
if edit_count!={"Constructor":1,"Field":5,"Method":8} or edit_groups!=set(edit_results):
    sys.exit(f"Review WABI edit coverage {edit_count} {edit_groups}")
if query_count!={"Constructor":3,"Field":5,"Method":15} or query_groups!=set(query_results):
    sys.exit(f"Review text query coverage {query_count} {query_groups}")
if wabi_count!={"Constructor":3,"Method":6,"Property":2} or wabi_groups!=set(wabi_results):
    sys.exit(f"Review WABI coverage {wabi_count} {wabi_groups}")
if vector_count!={"Field":8,"Constructor":2,"Method":9,"Property":1} or vector_groups!=set(vector_results):
    sys.exit(f"Review vector member coverage {vector_count} {vector_groups}")
if nested_count!={"Method":6,"Property":2} or nested_groups!=set(nested_results):
    sys.exit(f"Review nested member coverage {nested_count} {nested_groups}")
if tree_count!={"Constructor":2,"Field":4,"Method":10} or tree_groups!=set(tree_results):
    sys.exit(f"Review tree member coverage {tree_count} {tree_groups}")
if object_count!={"Constructor":3,"Property":10,"Method":4} or object_groups!=set(object_results):
    sys.exit(f"Review object member coverage {object_count} {object_groups}")
if identity_count!=1:
    sys.exit(f"Review identity coverage {identity_count}")
if block_names!=set(block_results) or block_counts!={"main":4,"child":2}:
    sys.exit(f"Review block links {block_names} {block_counts}")
if journal_names!=set(journal_results) or journal_counts!={"Method":5,"Constructor":1}:
    sys.exit(f"Review journal coverage {journal_names} {journal_counts}")
if sorter_names!=set(sorter_results) or sorter_counts!={"Method":6,"Field":2,"Constructor":1}:
    sys.exit(f"Review sorter coverage {sorter_names} {sorter_counts}")
if collection_counts!={(group,op):1 for group in collection_results for op in ("Select","Insert")}:
    sys.exit(f"Review collection coverage {collection_counts}")
if mutation_names!=set(mutation_results) or mutation_counts!={"main":18,"child":20}:
    sys.exit(f"Review row mutations {mutation_names} {mutation_counts}")
if partial_names!=set(partial_results) or partial_counts!={"Transaction":3,"NestedTable":3}:
    sys.exit(f"Review InsertPart coverage {partial_names} {partial_counts}")
if commander_methods!=set(commander_results) or commander_counts!={"Method":13,"Property":6}:
    sys.exit(f"Review remote client observations {commander_methods} {commander_counts}")
if crud_names!=set(crud_results):
    sys.exit(f"Review CRUD observations {crud_names}")
if participant_names!=set(participant_results):
    sys.exit(f"Review participant observations {participant_names}")
if iteration_names!=set(iteration_results):
    sys.exit(f"Review iteration observations {iteration_names}")
if row_names!=set(row_results):
    sys.exit(f"Review row observations {row_names}")
if storage_names!=set(storage_results):
    sys.exit(f"Review storage observations {storage_names}")
if marker_names!=set(marker_results):
    sys.exit(f"Review mutable type markers {marker_names}")
if seen_markers!=set(back_fields) or len(seen_markers)!=35 or seen_rows!={"Key","Value"}:
    sys.exit(f"Review CLR markers and row properties {seen_markers}, {seen_rows}")
if decimal_checks!={"thresholds":2, "decimal-write":2, "decimal-read":1, "decimal-null":1}:
    sys.exit(f'Review decimal coverage {decimal_checks}')
if clr_checks!=dict(DbAscii=6,DbUTF8=6,DbUnicode=6,Char=3):
    sys.exit(f'Review CLR wrapper coverage {clr_checks}')
if text_checks!=dict(encode=4, decode=6, format=4, separator=2, parse=1, column=1, read=1, replace=1):
    sys.exit(f"Review text fields {text_checks}")
if action_checks != dict(slice=4, move=2, grow=1, join=4, many=3, number=10, double=2):
    sys.exit(f"Review byte actions {action_checks}")
if wide or relation_checks!={m:2 if m=="IndexOfByteArray" else 1 for m in relations}:
    sys.exit(f"Review wide fields {list(wide)} and byte relations {relation_checks}")
if float_checks != {"f32":4,"f64":4}:
    sys.exit(f"Unexpected float readers or writers {float_checks}")
if views:
    sys.exit(f"Unmatched visibility checks: {list(views)}")
if units:
    sys.exit(f"Unmatched Biser signatures: {list(units)}")
if access:
    sys.exit(f"Unmatched accessors: {list(access)}")
print("Referenced .NET public accessors", dict(operations))
if array_results or stats["verified"]!=1090 or stats["field"]:
    sys.exit(f"Review verified coverage: {list(array_results)}, {stats}")
if domain:
    sys.exit(f"Unknown field signatures: {list(domain)}")
if constants:
    sys.exit(f"Unmatched enum members: {constants}")
# These overrides are called through System.Object::ToString in the IL.
# WrapperProbe compares all three results with Get and the original bytes.
expected_overrides = {("DBreeze.DataTypes."+t,"System.String ToString()") for t in ("DbAscii","DbUTF8","DbUnicode")}
if dispatched or virtual_methods != expected_overrides:
    sys.exit(f'Incomplete runtime evidence {dispatched}, {virtual_methods}')
if direct_methods_missing != virtual_methods:
    sys.exit(f"Review method reference changes: {direct_methods_missing ^ virtual_methods}")
compile_public_checks()
out=type_contracts.attach(out, type_metadata)
stats=collections.Counter(line.partition("\t")[0] for line in out[1:])
type_stats=collections.Counter(line.partition("\t")[0] for line in out[1:] if line.split("\t", 3)[2]=="Type")
print("Checked type declarations, constraints and members", dict(type_stats))
if type_stats!={"verified":91, "partial":3} or stats!={"verified":1179,"partial":19,"constant":68,"idiom":5}:
    sys.exit(f"Review coverage after type checks {stats}")
# Keep the signed-off historical map immutable. Write only the live report.
report = root / ".artifacts/api-map-1.149.tsv"
if "--write" in sys.argv or out != expected_rows:
    report.write_text("\n".join(out)+"\n", encoding="utf-8")
if out != expected_rows:
    if len(out) != len(expected_rows) or out[0] != expected_rows[0]:
        sys.exit(f"Review 1.149 inventory shape in {report}")
    changed = collections.Counter()
    for expected, current in zip(expected_rows[1:], out[1:]):
        if current != expected:
            for column, a, b in zip(out[0].split("\t"), expected.split("\t"), current.split("\t")):
                if a != b:
                    changed[column] += 1
    sys.exit(f"Review 1.149 evidence and mappings in {report}: {dict(changed)}")
print(len(lines),dict(stats))
print("Static .NET references by kind", dict(references))
if "--mapped" in sys.argv and (stats["pending"] or any(not row.split("\t")[1] for row in out[1:])):
    sys.exit("Missing Rust API mapping")
if "--complete" in sys.argv and (stats["pending"] or stats["partial"] or stats["field"]):
    sys.exit("Port not complete")
if "--write" in sys.argv:
    print("SHA256", hashlib.sha256(report.read_bytes()).hexdigest().upper(), report.name)
