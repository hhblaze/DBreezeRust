using DBreeze;
using DBreeze.Utils;
using System.Reflection;
using System.Diagnostics;
using System.Globalization;
CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
var asm = typeof(DBreezeEngine).Assembly;
var (baseline, version, sha, hooks) = ReferenceIdentity.Check(asm);
if (args[0] == "reference") {
    Console.WriteLine($"{version} {sha} {(hooks ? "hooks" : "release")}");
    return;
}
#if DBREEZE_HOOKS
// paired-crash.ps1 uses the instrumented assembly for this scenario.
if (args is ["clean", var cleanAction, var cleanPath]) {
    using var cleanDb = new DBreezeEngine(cleanPath);
    if (cleanAction == "clean-create") {
        using var first = cleanDb.GetTransaction();
        first.Insert("aClean", 1, 11);
        first.Commit();
    }
    using var writer = cleanDb.GetTransaction();
    if (cleanAction is "clean-create" or "clean-edit" or "clean-edit-commit" or "clean-edit-rollback") {
        if (cleanAction == "clean-create") {
            writer.Insert("zDirty", 1, 33);
        } else {
            writer.SynchronizeTables("aClean", "zDirty");
            writer.RemoveKey("aClean", 99);
            if (cleanAction == "clean-edit-commit") writer.Commit();
            if (cleanAction == "clean-edit-rollback") writer.Rollback();
            writer.Insert("zDirty", 1, 77);
            if (Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string stopAt) {
                var handler = asm.GetType("DBreeze.Storage.DurabilityTestHooks", true)!
                    .GetField("Handler", BindingFlags.Static | BindingFlags.NonPublic)!;
                handler.SetValue(null, (Action<string>)(point => { if (point == stopAt) Environment.Exit(86); }));
            }
        }
        writer.Commit();
    }
    Console.WriteLine($"clean {writer.Select<int, int>("aClean", 1).Value} {writer.Select<int, int>("zDirty", 1).Value}");
    return;
}
#endif
if (args[0] == "schema-remote") { SchemaCompatibility.Remote(args[1], args[2]); return; }
if (args[0] == "transport") { SchemaCompatibility.Transport(args[1], args[2]); return; }
if (args[0] == "clear-only") { MutationCases.ClearOnly(); return; }
#if DBREEZE_144
if (args[0] == "write-ranges") { WriteRanges.Run(args[1], args[2]); return; }
if (args[0] == "range-contract") {
    Environment.SetEnvironmentVariable("DBREEZE_TEST_ROOT", Path.GetFullPath(args[1]));
    StorageRegressionTests.DiskFlushCountsPendingRanges();
    StorageRegressionTests.MemoryRollbackRanges();
    StorageRegressionTests.RandomMemoryUpdatesKeepCommittedRows();
    Console.WriteLine($"PASS {baseline} storage ranges, memory rollback and random updates");
    return;
}
if (args[0] == "buffer-contract") { BufferAllocationTests.Run(); Console.WriteLine($"PASS {baseline} BufferAllocationTests"); return; }
if (args[0] == "boxed-allocations") { BoxedAllocations.Run(args[1]); return; }
if (args[0] == "buffer-allocations") { BoxedAllocations.Buffers(args[1]); return; }
if (args[0] == "partial-range-contract") { PartialRangeTests.Run(args[1]); Console.WriteLine($"PASS {baseline} PartialRangeTests"); return; }
if (args[0] == "turbo-cache-contract") { TurboCacheTests.Run(args[1]); Console.WriteLine($"PASS {baseline} TurboCacheTests"); return; }
if (args[0] == "turbo-cache-bench") { TurboCacheProbe.Run(); return; }
if (args[0] == "memory-growth") { MemoryGrowth.Run(args[1] == "held", int.Parse(args[2])); return; }
if (args[0] == "point-reads") { PointReads.Run(args[1], args[2]); return; }
if (args[0] == "vector-neighbor-contract") { NeighborTests.Run(args[1]); Console.WriteLine($"PASS {baseline} NeighborTests"); return; }
if (args[0] == "vector-neighbors") { NeighborProbe.Run(args[1],args[2]); return; }
if (args[0] == "vector-counts") { VectorMembers.SharedCounts(args[1], args[2]); return; }
if (args[0] == "vector-count-contract") {
    VectorCountTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} VectorCountTests");
    VectorRemoveTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} VectorRemoveTests");
    VectorSettingsTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} VectorSettingsTests");
    VectorSourceTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} VectorSourceTests");
    VectorIdTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} VectorIdTests");
    VectorCycleTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} VectorCycleTests");
    return;
}
if (args[0] == "xml-contract") {
    DbXmlTests.Run(args[1]);
    DbXmlMemberTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} DbXmlTests and DbXmlMemberTests");
    return;
}
if (args[0] == "compression-contract") {
    StreamEndTests.Run(args[1]);
    BrotliFileTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} StreamEndTests and BrotliFileTests");
    return;
}
if (args[0] == "tree-contract") {
    DataAsTreeTests.Run(args[1]);
    Console.WriteLine($"PASS {baseline} DataAsTreeTests");
    return;
}
if (args[0] == "biser-json-contract") {
    bool escape = bool.Parse(args[1]);
    AppContext.SetSwitch("DBreeze.Biser.Json.EscapeControlCharacters", escape);
    BiserJsonTests.Run();
    Console.WriteLine($"PASS {baseline} BiserJsonTests (escape={escape})");
    return;
}
if (args[0] == "biser-boundaries") {
    BiserDateTests.Run();
    BiserUnsignedTests.Run();
    BiserCursorTests.Run();
    Console.WriteLine($"PASS {baseline} BiserDateTests, BiserUnsignedTests, BiserCursorTests");
    return;
}
if (args[0] == "multikey-contract") {
    MultiKeyCopyTests.Run();
    MultiKeyLoadTests.Run();
    DeepCopyGraphTests.Published();
    Console.WriteLine($"PASS {baseline} MultiKeyCopyTests, MultiKeyLoadTests, DeepCopyGraphTests.Published");
    return;
}
if (args[0] == "remote-contract") {
    var root = Path.GetFullPath(args[1]);
    RemoteCloseTests.Run(root);
    RemoteReadBoundsTests.Run(root);
    RemoteCommitTests.RecoverCommitDecision(root);
    Console.WriteLine($"PASS {baseline} RemoteCloseTests, RemoteReadBoundsTests, RemoteCommitTests");
    return;
}
if (args[0] == "sync-contract") {
    ReaderWriterLockDisposeTests.Run();
    SpeedStatisticTests.Run();
    Console.WriteLine($"PASS {baseline} lock disposal retry, counters and redirected output");
    return;
}
if (args[0] == "resource-cursor") {
    ResourceCursorTests.Run(Path.GetFullPath(args[1]));
    Console.WriteLine($"PASS {baseline} resource cursor, resume and conversion in MEMORY, DISK and RemoteInstance");
    return;
}
if (args[0] == "participant-files") {
    ParticipantFiles.Run(Path.GetFullPath(args[1]), args[2]);
    return;
}
if (args[0] == "transaction-order") {
    var hook = asm.GetType("DBreeze.Storage.DurabilityTestHooks")!
        .GetField("Handler", BindingFlags.Static | BindingFlags.NonPublic);
    if (hooks != (hook != null)) throw new InvalidOperationException("Unexpected durability callbacks");
    TransactionalCommitOrderTests.Run(Path.GetFullPath(args[1]));
    Console.WriteLine($"PASS {baseline} TransactionalCommitOrderTests hooks={hooks}");
    return;
}
if (args[0] == "storage-contract") {
    StorageFileNameTests.Run(MemoryIsolation.Folder);
    WriteBufferOwnershipTests.Run(MemoryIsolation.Folder);
    StoragePhaseTests.Run(MemoryIsolation.Folder);
    Console.WriteLine($"PASS {baseline} StorageFileNameTests, WriteBufferOwnershipTests, StoragePhaseTests");
    return;
}
if (args[0] == "closed") { ClosedPlacement.Run(args[1], args[2], args[3]); return; }
if (args[0] == "backup-actions") { BackupActionTests.Run(args[1]); return; }
if (args[0] == "row-links") { RowLinkReassignmentTests.Run(args[1]); return; }
if (args[0] == "partial-overwrite") { PartialOverwriteTests.Run(args[1]); return; }
if (args[0] == "empty-blocks") { DynamicEmptyBlockTests.Run(args[1]); return; }
if (args[0] == "block-address") { DynamicBlockAddressTests.Run(args[1]); return; }
if (args[0] == "object-index") { ObjectIndexTests.Run(args[1]); return; }
if (args[0] == "write-validation") { WriteValidationTests.Run(args[1]); return; }
if (args[0] == "empty-keys") { EmptyKeyTraversalTests.Run(args[1]); return; }
if (args[0] == "exception-factory") { ExceptionFactoryTests.Run(); return; }
if (args[0] == "numeric-keys") { NumericKeyTests.Run(args[1]); return; }
if (args[0] == "numeric-limits") { NumericLimitTests.Run(args[1]); ByteOrderTests.Run(args[1]); return; }
if (args[0] == "converter-lifetime") { ConverterLifetimeTests.Run(args[1]); return; }
if (args[0] == "nullable-enums") { NullableEnumTests.Run(args[1]); return; }
if (args[0] == "utility-bounds") { UtilityBoundsTests.Run(); return; }
if (args[0] == "utility-hnsw") { UtilityCases.HnswLevels(); return; }
if (args[0] == "table-opening") { TableOpening.Run(args[1], args[2]); return; }
if (args[0] == "read-cache") {
    Environment.SetEnvironmentVariable("DBREEZE_TEST_ROOT", Path.GetFullPath(args[1]));
    CommittedReadCacheLifetimeTests.NestedReadCacheAllocatesOnDemand();
    CommittedReadCacheLifetimeTests.PrimaryCacheAllocatesOnDemand();
    CommittedReadCacheLifetimeTests.IntrusiveRemovalPreservesBothOrders();
    CommittedReadCacheLifetimeTests.EngineDisposeReleasesNodes();
    return;
}
if (args[0] == "nested-reopen") {
    NestedReopenTests.Run(args[1]);
    ReadVisibilityTests.RollbackRestoresNestedAddress(args[1]);
    ReadVisibilityTests.RollbackRestoresLateNestedAddress(args[1]);
    return;
}
if (args[0] == "nested-inputs") {
    NestedWriteKeyTests.Run(args[1]);
    NestedSlotIndexTests.Run(args[1]);
    return;
}
if (args[0] == "nested-width") {
    if (args.Length == 2) NestedPointerWidthTests.Run(args[1]);
    else NestedPointerWidthTests.DiskExchange(args[1], args[2], ushort.Parse(args[3]));
    return;
}
if (args[0] == "owner-files") {
    OwnerFiles.Run(Path.GetFullPath(args[1]), args[2]);
    return;
}
if (args[0] == "writer-handoff") {
    WriterHandoffTests.Run(args[1]);
    return;
}
if (args[0] == "owners") {
    TransactionOwnerTests.OwnerAndSessions();
    TransactionOwnerTests.SorterOwnership();
    TransactionOwnerTests.CommitParticipants(args[1]);
    TransactionOwnerTests.SessionArguments();
    TransactionOwnerTests.StaleTransaction(args[1]);
    TransactionOwnerTests.FailedSession();
    ReservationPatternTests.Run(args[1]);
    WriterHandoffTests.Run(args[1]);
    MaintenanceProbe.Run(args[1]);
    return;
}
if (args[0] == "owner-maintenance" && hooks) {
    ActiveTableTests.ReadDuringMaintenance(args[1]);
    return;
}
if (args[0] == "live-reads") {
    ReadVisibilityTests.LiveNestedReads(args[1]);
    ReadVisibilityTests.FreshSelectAfterRecreation(args[1]);
    ReadVisibilityTests.WriterPointReads(args[1]);
    return;
}
if (args[0] == "direct-reads") {
    ReadVisibilityTests.DirectReadContracts(args[1]);
    ReadVisibilityTests.DirectTruncatedValue(args[1]);
    DirectReadProbe.Run(args[1]);
    return;
}
if (args[0] == "restore-current") { MutationCases.RestoreCases(); return; }
if (args[0] == "transfer") { SchemaCompatibility.Transfer(args[1], args[2]); return; }
if (args[0] == "restore-paths") { RestorePathTests.Run(Path.GetFullPath(args[1])); return; }
if (args[0] == "restore-table") { RestoreTableTests.Run(Path.GetFullPath(args[1])); return; }
if (args[0] == "restore-names") { RestoreNameTests.Run(args[1]); return; }
if (args[0] == "restore-sources") { RestoreSourceTests.Run(args[1]); RestorePathTests.Run(args[1]); return; }
if (args[0] == "placement") { SchemaCompatibility.Placement(args[1], args[2]); return; }
if (args[0] == "table-numbers") { TableNumberTests.Run(args[1]); return; }
if (args[0] == "location-rules") { SchemaCompatibility.Rules(args[1]); return; }
if (args[0] == "configuration-lifetime") { ConfigurationLifetimeTests.Run(args[1]); return; }
if (args[0] == "working-directory") { SchemaCompatibility.WorkingDirectory(args[1], args[2], args[3]); return; }
#endif
if (args[0] == "schema-backup") { SchemaCompatibility.Backup(args[1]); return; }
if (args[0] == "schema-verify") { SchemaCompatibility.Verify(args[1]); return; }
if (args[0] == "schema-create") { SchemaCompatibility.Create(args[1], args[2]); return; }
if (args[0] == "schema-utf16") { SchemaCompatibility.Names(args[1], args[2], args[3]); return; }
if (args[0] == "journal-routes") { SchemaCompatibility.Routes(args[1], args[2]=="remote", args[3]); return; }
if (args[0] == "bound-routes") { SchemaCompatibility.BoundRoutes(args[1], args[2]=="alt", args[3]); return; }
if (args[0] == "journal-upper") {
    for (int scalar=0; scalar<=0x10ffff; scalar++) {
        if (scalar is >=0xd800 and <=0xdfff) continue;
        var source=char.ConvertFromUtf32(scalar);
        var upper=source.ToUpperInvariant();
        if (source!=upper) {
            int mapped=char.ConvertToUtf32(upper,0);
            Check(char.ConvertFromUtf32(mapped)==upper,"Expanding invariant casing");
            Console.WriteLine($"{scalar:X} {mapped:X}");
        }
    }
    return;
}
void Check(bool ok, string detail) { if (!ok) throw new Exception(detail); }
if (args[0] == "api") {
    var types = asm.GetExportedTypes();
    var lines = new List<string>();
    var sites = args.Length > 2 ? new ApiReferences(asm) : null;
    var probes = new Dictionary<string, string>(StringComparer.Ordinal);
    var accessors = new List<string>();
    foreach (var t in types) {
        lines.Add($"Type\t{t.FullName}\t{t}");
        if (sites != null) probes.Add(lines[^1], sites.Sites(t));
        foreach (var m in t.GetMembers(BindingFlags.Public|BindingFlags.DeclaredOnly|BindingFlags.Static|BindingFlags.Instance)) {
            if (m is Type || m is FieldInfo {IsSpecialName:true}) continue;
            if (m is MethodInfo {IsSpecialName:true} && !m.Name.StartsWith("op_")) continue;
            var kind = m is MethodInfo {IsSpecialName:true} ? "Operator" : m.MemberType.ToString();
            string parameters = m is MethodBase b ? string.Join(",", b.GetParameters().Select(p =>
                (p.IsOut ? "out " : "") + p.Name + (p.HasDefaultValue ? "=" + (p.DefaultValue ?? "null") : ""))) : "";
            lines.Add($"{kind}\t{t.FullName}\t{m}\t{parameters}");
            if (sites != null) probes.Add(lines[^1], sites.Sites(m));
            if (args.Length > 4 && m is PropertyInfo or EventInfo) {
                IEnumerable<MethodInfo> methods = m switch {
                    PropertyInfo prop => prop.GetAccessors(),
                    EventInfo evt => new[]{evt.AddMethod,evt.RemoveMethod,evt.RaiseMethod}
                        .OfType<MethodInfo>().Where(a=>a.IsPublic),
                    _ => throw new InvalidOperationException()
                };
                foreach(var accessor in methods) {
                    var op=accessor.Name.Split('_')[0];
                    accessors.Add($"{t.FullName}\t{m}\t{op}\t{sites.Sites(accessor)}");
                }
            }
        }
    }
    int expectedMethods = baseline == "1.138" ? 842 : 843;
    Check(types.Length==94 && lines.Count(l=>l.StartsWith("Method\t"))==expectedMethods,"API drift");
    File.WriteAllLines(args[1],lines.Order(StringComparer.Ordinal));
    if(args.Length>4)File.WriteAllLines(args[4],accessors.Order(StringComparer.Ordinal));
    if(args.Length>5) {
        static string Kind(Type t) => t.IsInterface ? "interface"
            : t.IsEnum ? "enum" : t.IsValueType ? "struct"
            : t.IsAbstract && t.IsSealed ? "static"
            : typeof(MulticastDelegate).IsAssignableFrom(t) ? "delegate"
            : t.IsAbstract ? "abstract" : t.IsSealed ? "sealed" : "class";
        static string Constraints(Type p) => string.Join("/",new[]{p.Name,p.GenericParameterAttributes.ToString()}
            .Concat(p.GetGenericParameterConstraints().Select(c=>c.ToString()).Order(StringComparer.Ordinal)));
        File.WriteAllLines(args[5],types.Select(t=>string.Join("\t",t.FullName,Kind(t),
            t.IsEnum?Enum.GetUnderlyingType(t).ToString():t.BaseType?.ToString()??"-",
            string.Join("|",t.GetInterfaces().Select(i=>i.ToString()).Order(StringComparer.Ordinal)),
            string.Join("|",t.GetGenericArguments().Select(Constraints)))).Order(StringComparer.Ordinal));
    }
    if (sites != null) File.WriteAllLines(args[2], lines.Order(StringComparer.Ordinal).Select(l => probes[l]));
    // C# inlines enum literals in IL, so a call-site check cannot verify their values.
    if(args.Length>3)File.WriteAllLines(args[3],types.Where(t=>t.IsEnum)
        .SelectMany(t=>t.GetFields(BindingFlags.Public|BindingFlags.Static|BindingFlags.DeclaredOnly)
            .Select(f=>$"{t.FullName}\t{f.Name}\t{f.GetRawConstantValue()}")).Order(StringComparer.Ordinal));
    return;
}
if(args[0]=="writer-flushes"){WriterFlushes.Run(args[1]);return;}
if(args[0]=="cache-bench"){CacheBench.Run(args[1],int.Parse(args[2]),int.Parse(args[3]));return;}
if(args[0]=="merge-bench"){MergeBench.Run(args[1],args[2],int.Parse(args[3]),int.Parse(args[4]));return;}
if(args[0]=="scan-timing"){ScanTiming.Run(args[1]);return;}
if(args[0]=="boundaries"){BoundaryProbe.Run(args[1]);return;}
if(args[0]=="merge-width"){VisibilityProbe.Widths(args[1]);return;}
if(args[0]=="visibility-flags"){VisibilityProbe.Transitions(args[1]);return;}
if(args[0]=="visibility"){VisibilityProbe.Run(args[1]);return;}
if(args[0]=="transactions"){TransactionProbe.Run(args[1]);return;}
if(args[0]=="numeric"){NumericProbe.Run(args[1],args[2]);return;}
if(args[0]=="boxed-allocations"){BoxedProbe.Allocations();return;}
if(args[0]=="null-keys"){NullKeyProbe.Run(args[1],args[2]);return;}
if(args[0]=="enum-fields"){EnumProbe.Fields();return;}
if(args[0]=="enum-rows"){EnumProbe.Disk(args[1],args[2]);return;}
if(args[0]=="boxed-fields"){BoxedProbe.Run();return;}
if(args[0]=="boxed-rows"){BoxedProbe.Disk(args[1],args[2]);return;}
if(args[0]=="convert-rows"){ConvertBackProbe.Disk(args[1],args[2]);return;}
if(args[0]=="serialized-cases"){SerializedCases.Run();return;}
if(args[0]=="markers"){MarkerCases.Run(args[1]);return;}
if(args[0]=="convert-back"){ConvertBackProbe.Run();return;}
if(args[0]=="scalars"){ScalarProbe.Run();return;}
if(args[0]=="biser"){BiserProbe.Exchange(args[1],args[2]);return;}
if(args[0]=="json"){JsonProbe.Exchange(args[1],args[2]);return;}
if(args[0]=="multikey"){MultiKeyProbe.Exchange(args[1],args[2]);return;}
if(args[0]=="utilities"){UtilityProbe.Run(args[1]);return;}
if(args[0]=="utility-allocations"){UtilityCases.Allocations();return;}
#if !DBREEZE_138
if(args[0]=="sync-cases"){SyncCases.Run();return;}
if(args[0]=="counter-race"){SyncCases.Race();return;}
if(args[0]=="sync"){SyncProbe.Run();return;}
#else
if(args[0] is "sync" or "sync-cases" or "counter-race")
    throw new NotSupportedException("DBreeze 1.138 has no DbReaderWriterLock.Dispose");
#endif
if(args[0]=="multikey-cases"){MultiKeyProbe.Cases();return;}
if(args[0]=="utility-cases"){UtilityCases.Run();return;}
if(args[0]=="reference-arrays"){UtilityCases.ReferenceArrays();return;}
if(args[0]=="resource-cases"){ResourceCases.Run(args);return;}
if(args[0]=="resources"){ResourceProbe.Run(args[1]);return;}
if(args[0]=="bytes"){ByteProbe.Run();return;}
if(args[0]=="accessors"){AccessProbe.Run();return;}
if(args[0]=="objects"){ObjectProbe.Run(args[1],args[2]);return;}
if(args[0]=="trie"){TrieProbe.Run(args[1],args[2],ushort.Parse(args[3]));return;}
if(args[0]=="nested"){NestedProbe.Run(args[1],args[2]);return;}
if(args[0]=="collections"){CollectionsProbe.Run(args[1],args[2]);return;}
if(args[0]=="scheme-cases"){SchemeCases.Run();return;}
if(args[0]=="scheme"){SchemeProbe.Run(args[1],args[2]);return;}
if(args[0]=="journal"){JournalProbe.Run(args[1],args[2]);return;}
if(args[0]=="copies"){
    if(args.Length==1)CopyProbe.Run();
    else if(args.Length==2 && args[1]=="values")CopyProbe.Values();
    else throw new ArgumentException("Expected copies [values]");
    return;
}
if(args[0]=="raw-nested"){RawNestedProbe.Run(args[1],args[2],ushort.Parse(args[3]));return;}
if(args[0]=="trie-allocations"){TrieAllocations.Run();return;}
if(args[0]=="crud-cases"){CrudCases.Run(args.Length>1 && args[1]=="--blocks");return;}
if(args[0]=="participant-cases"){ParticipantCases.Run();return;}
if(args[0]=="iteration-cases"){IterationCases.Run();return;}
if(args[0]=="tree-exchange"){TreeCases.Exchange(args[1],args[2],bool.Parse(args[3]));return;}
if(args[0]=="tree-enumeration"){TreeCases.Enumerate();return;}
if(args[0]=="nested-persist"){NestedMembers.Persist(args[1],args[2]);return;}
if(args[0]=="vector-persist"){VectorMembers.Persist(args[1],args[2]);return;}
if(args[0]=="brotli-cases"){BrotliCases.Run();return;}
if(args[0]=="gzip-cases"){GzipCases.Run();return;}
if(args[0]=="write-handoff"){SearchProbe.WriteHandoff();return;}
if(args[0]=="write-handoff-disk"){SearchProbe.WriteHandoff(true);return;}
if(args[0]=="read-handoff-disk"){SearchProbe.ReadHandoff(args[1]);return;}
if(args[0]=="text-indicators"){TextWrites.Indicators(args.ElementAtOrDefault(1),args.ElementAtOrDefault(2));return;}
if(args[0]=="text-utf8"){TextWrites.Utf8();return;}
if(args[0]=="text-boundary"){TextWrites.Boundary(args[1],args[2]=="1",args.ElementAtOrDefault(3));return;}
if(args[0]=="text-mixed"){TextWrites.Mixed(args[1],args.ElementAtOrDefault(2));return;}
if(args[0]=="text-draft-clear"){TextWrites.DraftClear(args[1],args[2]);return;}
if(args[0]=="text-cycles"){TextWrites.Cycles(args[1],args.ElementAtOrDefault(2));return;}
if(args[0]=="text-writes"){TextWrites.Run();return;}
if(args[0]=="text-layout"){TextWrites.LayoutCases();return;}
if(args[0]=="text-frames"){TextWrites.FrameCases();return;}
if(args[0]=="text-repair"){TextWrites.Repair(args[1],args[2]=="1",args[3]);return;}
if(args[0]=="text-writes-live"){TextWrites.Run(false);return;}
if(args[0]=="query-blocks"){QueryBlocks.Run();return;}
if(args[0]=="wabi-cases"){WabiCases.Run();return;}
if(args[0]=="vector-schedule"){VectorScheduling.Run(args.Length>1 && args[1]=="dirty");return;}
if(args[0]=="vector-bounds"){VectorMembers.BoundsOnly();return;}
if(args[0]=="vector-members"){VectorScheduling.OnOwner();return;}
if(args[0]=="nested-members"){NestedMembers.Run();return;}
if(args[0]=="tree-cases"){TreeCases.Run();return;}
if(args[0]=="object-members"){ObjectMembers.Run();return;}
if(args[0]=="identity-cases"){IdentityCases.Run();return;}
if(args[0]=="block-cases"){BlockCases.Run();return;}
if(args[0]=="journal-compact"){JournalCases.Compact();return;}
if(args[0]=="journal-recover"){JournalCases.Recover(Path.GetFullPath(args[1]));return;}
if(args[0]=="journal-recheck"){JournalCases.CheckRecovered(Path.GetFullPath(args[1]));return;}
if(args[0]=="journal-cases"){JournalCases.Run();return;}
if(args[0]=="journal-groups"){JournalCases.Groups();return;}
if(args[0]=="journal-ownership"){JournalCases.Ownership();return;}
if(args[0]=="journal-reset-failures"){JournalCases.ResetFailures();return;}
if(args[0]=="journal-remote-after"){JournalCases.RemoteAfter();return;}
if(args[0]=="journal-overlap"){JournalCases.Overlap();return;}
if(args[0]=="sorter-cases"){SorterCases.Run();return;}
if(args[0]=="collection-cases"){CollectionCases.Run();return;}
if(args[0]=="mutation-batches"){MutationCases.LongBatches();return;}
if(args[0]=="mutation-runs"){MutationCases.RemovalRuns();return;}
if(args[0]=="mutation-siblings"){MutationCases.SiblingSlots();return;}
if(args[0]=="mutation-sibling-edits"){MutationCases.SiblingEdits();return;}
if(args[0]=="mutation-reservations"){MutationCases.DirectReservations(args[1]);return;}
if(args[0]=="mutation-prefixes"){MutationCases.DeepPrefixes(int.Parse(args[1]));return;}
if(args[0]=="mutation-restore"){MutationCases.RestoreOnly();return;}
if(args[0]=="mutation-restore-reads"){MutationCases.RestoreReads();return;}
if(args[0]=="mutation-restore-branches"){MutationCases.RestoreBranches();return;}
if(args[0]=="mutation-restore-widths"){MutationCases.RestoreWidths();return;}
if(args[0]=="mutation-restore-live"){MutationCases.RestoreLive();return;}
if(args[0]=="mutation-restore-counts"){MutationCases.RestoreCounts();return;}
if(args[0]=="mutation-slots"){MutationCases.NodeReservations();return;}
if(args[0]=="mutation-cases"){MutationCases.Run(args.Length>1?args[1]:null);return;}
if(args[0]=="partial-cases"){PartialCases.Samples();return;}
if(args[0]=="partial"){PartialCases.Run(args[1],args[2]);return;}
if(args[0]=="memory-allocations"){MemoryAllocations.Run();return;}
if(args[0]=="memory-batches"){MemoryAllocations.RunBatches();return;}
if(args[0]=="memory-delete-links"){MemoryAllocations.CheckDeleteLinks();return;}
if(args[0]=="partial-allocations"){PartialAllocations.Run(args[1]);return;}
if(args[0]=="row-cases"){RowCases.Run();return;}
if(args[0]=="storage-cases"){StorageCases.Run();return;}
if(args[0]=="storage"){StorageProbe.Run(args[1],args[2],ushort.Parse(args[3]));return;}
if(args[0]=="tree"){TreeExchange.Run(args[1],args[2],bool.Parse(args[3]));return;}
if(args[0]=="vector-quality"){VectorQuality.Run(args);return;}
if(args[0]=="vector"){VectorProbe.Run(args[1],args[2],bool.Parse(args[3]));return;}
if(args[0]=="wrappers"){WrapperProbe.Run(args[1],args[2]);return;}
if(args[0]=="backup-cases"){BackupCases.Run(args[1],args[2],int.Parse(args[3]));return;}
if(args[0]=="ibp"){BackupProbe.Run(args[1],args[2],args[3]);return;}
if(args[0]=="brotli"){BrotliProbe.Run(args[1],args[2]);return;}
if(args[0]=="memory-files"){MemoryIsolation.CheckReference();return;}
if(args[0]=="table-patterns"){TablePatterns.Run();return;}
if(args[0]=="maintenance-race"){MaintenanceProbe.Run();return;}
if(args[0]=="engine-status"){EngineStatusProbe.Run();return;}
if(args[0]=="engine-binding"){EngineStatusProbe.Run(true);return;}
if(args[0]=="lifecycle"){
    var configStatus=MemoryIsolation.Configuration();
    Console.WriteLine($"{(int)DBreezeConfiguration.eStorage.DISK} {(int)DBreezeConfiguration.eStorage.MEMORY} {(int)DBreezeConfiguration.eStorage.RemoteInstance} {configStatus.VectorLayerConfig.Dense}");
    var separate=new DBreezeConfiguration.VectorlayerConfiguration();
    Check(separate.Dense==configStatus.VectorLayerConfig.Dense,"initial vector density");
    separate.Dense=7;
    Check(configStatus.VectorLayerConfig.Dense==1000,"independent configuration");
    using var statusDb=new DBreezeEngine(configStatus);
    void Snapshot()=>Console.WriteLine($"{(statusDb.DBisOperable?1:0)} {(statusDb.Disposed?1:0)} [{statusDb.DBisOperableReason}]");
    Snapshot();
    statusDb.Dispose();
    Snapshot();
    configStatus.Dispose();
    return;
}
if(args[0]=="exception-fields"){ExceptionFields.Run();return;}
if(args[0]=="errors"){ErrorsProbe.Run();return;}
if(args[0]=="search"){SearchProbe.Run(args[1],args[2],bool.Parse(args[3]));return;}
if(args[0]=="vector-cycles"){VectorProbe.Cycles(args.ElementAtOrDefault(1),args.ElementAtOrDefault(2));return;}
if(args[0]=="vector-repeated"){
    VectorProbe.Repeated();
    return;
}
if(args[0]=="observations"){
    SearchProbe.Observations();
    TreeProbe.Observations();
    VectorProbe.Observations();
    UtilityProbe.Observations();
    TransactionProbe.CheckStaleHandle();
    foreach(var stamp in new[]{DateTime.UnixEpoch.AddMilliseconds(-1),DateTime.UnixEpoch.AddTicks(19999),DateTime.SpecifyKind(DateTime.MaxValue,DateTimeKind.Utc)}){
        var wire=new Biser.JsonEncoder().Add("d",stamp).GetJSON();
        var reader=new Biser.JsonDecoder(wire);
        foreach(var field in reader.GetDictionary<string>()){
            try{Console.WriteLine($"biser-json date {stamp.Ticks} {wire} ticks={reader.GetDateTime().Ticks}");}
            catch(Exception ex){Console.WriteLine($"biser-json date {stamp.Ticks} {wire} {ex.GetType().Name}");}
        }
    }
    var trailingSlash=new Biser.JsonEncoder().Add("key\\","a b");
    foreach(var style in Enum.GetValues<Biser.JsonSettings.JsonStringStyle>()){
        var source=trailingSlash.GetJSON(style);
        var read=new Biser.JsonDecoder(source);
        foreach(var k in read.GetDictionary<string>())
            Console.WriteLine($"biser-json slash {style} key={k} value={read.GetString()}");
    }
    Console.WriteLine($"biser-json empty-list-items={new Biser.JsonDecoder("[]").GetList().Count()}");
    Console.WriteLine($"biser-json empty-map-items={new Biser.JsonDecoder("{}").GetDictionary<string>().Count()}");
    // Reproduce loss of a previously committed root in a fresh test database.
    var scratch=Directory.CreateDirectory(Path.Combine(".artifacts","observations",Guid.NewGuid().ToString("N")));
    using(var db=new DBreezeEngine(scratch.FullName))
    using(var t=db.GetTransaction()){
        t.Insert("truncated",7,"preserved");
        t.Commit();
        if(t.Count("truncated")!=1)throw new InvalidDataException("Failed to seed observation");
    }
    var dataFile=scratch.GetFiles().Single(file=>ulong.TryParse(file.Name,out _));
    long before=dataFile.Length;
    long undo=new FileInfo(dataFile.FullName+".rol").Length;
    long marker=new FileInfo(dataFile.FullName+".rhp").Length;
    using(var output=dataFile.Open(FileMode.Open,FileAccess.Write))output.SetLength(0);
    try {
        using var db=new DBreezeEngine(scratch.FullName);
        using var t=db.GetTransaction();
        Console.WriteLine($"truncated data={before} rol={undo} rhp={marker} count={t.Count("truncated")}");
    } catch(Exception e){Console.WriteLine($"truncated {e.GetType().Name}");}
    Console.WriteLine($"truncated reopened-length={new FileInfo(dataFile.FullName).Length}");
    foreach(var field in new[]{("line-feed","key","a\nb"),("tab","key","a\tb"),("name","a\nb","ok"),("quote","key","a\"b")}){
        var json=new Biser.JsonEncoder().Add(field.Item2,field.Item3).GetJSON();
        bool valid;
        try {
            using var parsed=System.Text.Json.JsonDocument.Parse(json);
            valid=parsed.RootElement.GetProperty(field.Item2).GetString()==field.Item3;
        } catch(System.Text.Json.JsonException){ valid=false; }
        Console.WriteLine($"biser-json {field.Item1} valid={valid} bytes={Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(json))}");
    }
    foreach(ushort value in new ushort[]{0,1,2,65535}) {
        var wire = new Biser.Encoder().Add(value).Add((ushort?)value).Encode();
        var decoder = new Biser.Decoder(wire);
        Console.WriteLine($"ushort {value} bytes={Convert.ToHexString(wire)} decoded={decoder.GetUShort()} nullable={decoder.GetUShort_NULL()}");
    }
    using var mem = new DBreezeEngine(MemoryIsolation.Configuration());
    try { _=new DBreeze.Objects.DBreezeIndex(0,42); Console.WriteLine("index zero accepted"); }
    catch(Exception e){Console.WriteLine(e.Message);}
    foreach(var key in new uint[]{268435455,268435456,uint.MaxValue}){
        try {
            var map=new Dictionary<uint,byte[]>{{key,new byte[]{1}}};
            var target=new Dictionary<uint,byte[]>();
            map.Encode_DICT_PROTO_UINT_BYTEARRAY().Decode_DICT_PROTO_UINT_BYTEARRAY(target);
            Console.WriteLine($"{key} decoded {target.ContainsKey(key)}");
        } catch(Exception e){Console.WriteLine($"{key} {e.GetType().Name}");}
        try {
            var map=new Dictionary<string,HashSet<uint>>{{"set",new(){key}}};
            var target=new Dictionary<string,HashSet<uint>>();
            map.Encode_DICT_PROTO_STRING_UINTHASHSET().Decode_DICT_PROTO_STRING_UINTHASHSET(target);
            Console.WriteLine($"uint set {key} decoded {target["set"].Contains(key)}");
        } catch(Exception e){Console.WriteLine($"uint set {key} {e.GetType().Name}");}
    }
    Console.WriteLine($"diagnostic method present {typeof(DBreezeEngine).GetMethod("Diagnostic_GetActiveTransactionsState")!=null}");
    var cache=(System.Collections.IDictionary)asm.GetType("DBreeze.HNSW.TurboQuantMath",true)!
        .GetField("_matrixCaches",BindingFlags.Static|BindingFlags.NonPublic)!.GetValue(null)!;
    foreach(int seed in new[]{42,43,42}){
        using(var db=new DBreezeEngine(MemoryIsolation.Configuration()))
        using(var t=db.GetTransaction()){
            var param=new DBreeze.Transactions.Transaction.VectorTableParameters<float[]>{
                TurboQuant=new DBreeze.HNSW.TurboQuantParams{
                    Mode=DBreeze.HNSW.eTurboQuantMode.InnerProduct,BitWidth=3,RandomSeed=seed
                }
            };
            var vector=new float[128];
            vector[0]=1;
            t.VectorsInsert("vectors",new List<(long,float[])>{(1,vector)},param);
            t.Commit();
        }
        long total=0;
        foreach(object matrix in cache.Values){
            foreach(var field in matrix.GetType().GetFields(BindingFlags.Instance|BindingFlags.Public)){
                if(field.GetValue(matrix) is Array a)total+=Buffer.ByteLength(a);
            }
        }
        Console.WriteLine($"TurboQuant after dispose seed={seed} entries={cache.Count} array_bytes={total}");
    }
    return;
}
if(args[0]=="codecs"){
    void Emit(string name, byte[] bytes)=>Console.WriteLine($"{name} {Convert.ToHexString(bytes)}");
    foreach(var x in new[]{0d,1d,-1d,123.456d,1e-300, double.MaxValue, double.Epsilon}) Emit($"f64:{x:R}",x.To_9_bytes_array_BigEndian());
    foreach(var x in new[]{0f,1f,-1f,123.456f,float.MaxValue,float.Epsilon}) Emit($"f32:{x:R}",x.To_4_bytes_array_BigEndian());
    foreach(var x in new[]{0m,-1m,123.450m,0.001m,decimal.MaxValue,decimal.MinValue}) Emit($"decimal:{x}",x.To_15_bytes_array_BigEndian());
    return;
}
if(args[0]=="bench-search"){
    const int n=10000;
    var vectors=new List<(long,float[])>();
    var docs=new List<(byte[] id,string text)>();
    uint seed=11;
    for(int i=0;i<n;i++){
        var v=new float[16];
        for(int j=0;j<v.Length;j++){
            seed=unchecked(seed*1664525u+1013904223u);
            v[j]=(float)(seed>>16)-32768f;
        }
        vectors.Add((i,v));
        docs.Add((i.To_4_bytes_array_BigEndian(),$"category{i%100}"));
    }
    for(int run=-1;run<5;run++){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var t=e.GetTransaction();
        t.SynchronizeTables("s","v");
        // DBreeze normalizes inputs in place. Start every run with the
        // original data and keep query vectors independent of inserted items.
        var items=vectors.Select(v=>(v.Item1,(float[])v.Item2.Clone())).ToList();
        var queries=Enumerable.Range(0,100).Select(i=>(float[])vectors[i*97].Item2.Clone()).ToArray();
        var exact=new long[100];
        var nearest=new long[100];
        var sw=new Stopwatch();
        long before=GC.GetTotalAllocatedBytes(true);
        sw.Start();
        foreach(var doc in docs)t.TextInsert("s",doc.id,"",doc.text);
        t.Commit();
        long text=sw.Elapsed.Ticks/10;
        long indexed=GC.GetTotalAllocatedBytes(true);
        sw.Restart();
        int matches=0;
        for(int i=0;i<100;i++){
            long since=Stopwatch.GetTimestamp();
            int count=t.TextSearch("s").BlockAnd("",$"category{i}").GetDocumentIDs().Count();
            exact[i]=Stopwatch.GetElapsedTime(since).Ticks*100;
            Check(count==100,"text count");
            matches+=count;
        }
        long search=sw.Elapsed.Ticks/10;
        long searched=GC.GetTotalAllocatedBytes(true);
        var p=new DBreeze.Transactions.Transaction.VectorTableParameters<float[]>{QuantityOfLogicalProcessorToCompute=1};
        sw.Restart();
        t.VectorsInsert("v",items,p);
        t.Commit();
        long insert=sw.Elapsed.Ticks/10;
        long built=GC.GetTotalAllocatedBytes(true);
        sw.Restart();
        int found=0;
        for(int i=0;i<100;i++){
            int k=i*97;
            long since=Stopwatch.GetTimestamp();
            var id=t.VectorsSearchSimilar("v",queries[i],1,p).First().externalId;
            nearest[i]=Stopwatch.GetElapsedTime(since).Ticks*100;
            if(id==k)found++;
        }
        long query=sw.Elapsed.Ticks/10;
        long finished=GC.GetTotalAllocatedBytes(true);
        Array.Sort(exact);
        Array.Sort(nearest);
        if(run>=0)Console.WriteLine($"net8,{run},{text},{search},{matches},{insert},{query},{found},{exact[49]},{exact[94]},{exact[98]},{nearest[49]},{nearest[94]},{nearest[98]},{indexed-before},{searched-indexed},{built-searched},{finished-built},{Process.GetCurrentProcess().PeakWorkingSet64}");
    }
    return;
}
if(args[0]=="queries"){
    Queries.Run();
    return;
}
if(args[0]=="incremental"){
    Incremental.Run(args[1],int.Parse(args[2]));
    return;
}
if(args[0]=="workload"){
    if(args.Length>6 || (args.Length==6 && args[5]!="allocations"))
        throw new ArgumentException("Expected workload size folder [changes [order [allocations]]]");
    Workload.Run(int.Parse(args[1]),args[2],int.Parse(args.Length>3 ? args[3] : args[1]),
        args.Length>4 ? args[4] : "random",args.Length==6);
    return;
}
if(args[0]=="bench"){
    int n=int.Parse(args[1]);
    for(int run=-1;run<5;run++){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var t=e.GetTransaction();
        var sw=Stopwatch.StartNew();
        for(int i=0;i<n;i++)t.Insert("perf",i,i);
        t.Commit();
        long us=sw.Elapsed.Ticks/10;
        sw.Restart();
        long sum=0;
        for(int i=0;i<n;i++)sum+=t.Select<int,int>("perf",i).Value;
        if(run>=0)Console.WriteLine($"{n},{run},{us},{sw.Elapsed.Ticks/10},{sum}");
    }
    return;
}
if(args[0]=="bench-recover"){
    bool committed=args[2]=="journal";
    for(int run=-1;run<5;run++){
        var path=Path.Combine(args[1],run.ToString());
        var sw=Stopwatch.StartNew();
        using var db=new DBreezeEngine(path);
        using var t=db.GetTransaction();
        var first=t.Select<int,string>("users",1).Value;
        var ptr=t.Select<string,byte[]>("слова","block").Value;
        var block=t.SelectDataBlockWithFixedAddress<string>("слова",ptr);
        sw.Stop();
        Check(first==(committed?"Боб":"Alice")&&block==(committed?"updated":"hello"),"inconsistent recovery");
        if(run>=0)Console.WriteLine($"{run},{sw.Elapsed.Ticks/10}");
    }
    return;
}
if(args[0]=="key-types"){KeyTypes.Run(args[1],args[2]);return;}
if(args[0]=="scalar-allocations"){ScalarAllocations.Run();return;}
if(args[0]=="float-fields"){FloatFields.Run();return;}
if(args[0]=="pointer-allocations"){ByteRelations.Allocations();return;}
if(args[0]=="wide-fields"){WideFields.Run();return;}
if(args[0]=="json-reads-check"){JsonReads.CheckDecoder();return;}
if(args[0]=="json-reads"){JsonReads.Run();return;}
if(args[0]=="json-writes-check"){JsonWrites.CheckEncoder();return;}
if(args[0]=="json-writes"){JsonWrites.Run();return;}
if(args[0]=="frames-guard"){Frames.Guard();return;}
if(args[0]=="frames"){Frames.Run();return;}
if(args[0]=="js-fields"){JsFields.Run();return;}
if(args[0]=="binary-fields"){BinaryFields.Run();return;}
if(args[0]=="proto-fields"){ProtoFields.Run();return;}
if(args[0]=="varint-fields"){VarintFields.Run();return;}
if(args[0]=="double-limit"){ByteActions.DoubleLimit(int.Parse(args[1]));return;}
if(args[0]=="byte-actions"){ByteActions.Run();return;}
if(args[0]=="text-allocations"){TextAllocations.Run();return;}
if(args[0]=="decimal-keys"){DecimalFields.Disk(args[1],args[2]);return;}
if(args[0]=="decimal-fields"){DecimalFields.Run();return;}
if(args[0]=="decimal-edges"){DecimalFields.Edges();return;}
if(args[0]=="clr-text"){ClrTextProbe.Run();return;}
if(args[0]=="text-fields"){TextFields.Run();return;}
if(args[0]=="byte-relations"){ByteRelations.Run();return;}
if(args[0]=="scalar-arrays"){ScalarArrays.Run();return;}
if(args[0]=="small-fields"){SmallFields.Run();return;}
if(args[0]=="ordinal"){CommanderProbe.Ordinal();return;}
if(args[0]=="commander-cases"){CommanderCases.Run();return;}
if(args[0]=="commander-loss"){CommanderProbe.LostReply(args[1]);return;}
if(args[0]=="commander"){CommanderProbe.Run(args[1]);return;}
if(args[0]=="remote-failures"){RemoteFailureProbe.Run(args[1]);return;}
if(args[0]=="remote-client"){RemoteProbe.Run(args[1],args[2..]);return;}
if(args[0]=="remote"){
    using var handler=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(args[1]);
    using var reader=new BinaryReader(Console.OpenStandardInput());
    using var writer=new BinaryWriter(Console.OpenStandardOutput());
    for(;;){
        int n=reader.ReadInt32();
        if(n==0)break;
        Check(n>0&&n<=2097152,"message length");
        var response=handler.ParseProtocol(reader.ReadBytes(n));
        writer.Write(response.Length);
        writer.Write(response);
        writer.Flush();
    }
    return;
}
if(args[0]=="restore"){
    new DBreeze.Storage.BackupRestorer{DataBaseFolder=args[1],BackupFolder=args[2]}.StartRestoration();
    return;
}
using var localRemote=args.Length==3 && args[2]=="remote"?new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(args[1]):null;
using var engine=localRemote!=null?new DBreezeRemoteEngine(new DBreezeConfiguration{
    DBreezeDataFolderName="tenant/db",Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=new LocalRemote(localRemote)
}):args[0]=="backup"?new DBreezeEngine(new DBreezeConfiguration{
    DBreezeDataFolderName=args[1],Backup=new DBreeze.Storage.Backup{BackupFolderName=args[2]}
}):args[0].StartsWith("crypto")?new DBreezeEngine(new DBreezeConfiguration{
    DBreezeDataFolderName=args[1],TextSearchConfig=new DBreezeConfiguration.TextSearchConfiguration{
        UseTextEncryptor=true,TextEncryptor=new DBreeze.TextSearch.WabiStreamCrypto(new byte[32],new byte[16])}
}):new DBreezeEngine(args[1]);
if(args[0]=="reject-remote-participant"){
    try {
        using var rejected=engine.GetTransaction();
        throw new Exception("Recovery accepted an incomplete participant");
    }
    catch(DBreeze.Exceptions.DBreezeException e) when (e.InnerException is FileNotFoundException or InvalidDataException) {
        Console.WriteLine($"rejected {e.InnerException.GetType().Name}");
    }
    return;
}
using var tx=engine.GetTransaction();
void Verify(bool extended) {
    Check(tx.Count("users")==4,"users count");
    Check(tx.Select<int,string>("users",1).Value==(extended?"Боб":"Alice"),"1");
    Check(tx.Select<int,string>("users",int.MinValue).Value=="min","min");
    Check(tx.Select<int,string>("users",extended?256:-2).Value=="☃","changed");
    Check(tx.Select<int,string>("users",int.MaxValue).Value==(extended?"MAX":"max"),"max");
    Check(tx.SelectForward<int,string>("users").Select(r=>r.Key).SequenceEqual(
        extended?new[]{int.MinValue,1,256,int.MaxValue}:new[]{int.MinValue,-2,1,int.MaxValue}),"order");
    foreach(var k in new[]{"a","ab","abc","b","я"}) Check(tx.Select<string,string>("слова",k).Value==k,"prefix "+k);
    Check(tx.Select<string,byte[]>("слова","empty").Value.Length==0,"empty");
    Check(tx.Select<string,byte[]>("слова","null").Value==null,"null");
    var p=tx.Select<string,byte[]>("слова","block").Value;
    Check(tx.SelectDataBlockWithFixedAddress<string>("слова",p)==(extended?"updated":"hello"),"block");
}
switch(args[0]){
case "nullable-create":
    tx.Insert<int,int?>("nullable",1,null);
    tx.Insert<int,int?>("nullable",2,-1);
    tx.Insert<int,bool?>("nullable",3,null);
    tx.Insert("nullable",4,Array.Empty<byte>());
    tx.InsertRandomKeySorter<int,int?>("nullable",5,null);
    tx.Insert("nullable",6,10);
    tx.RemoveRandomKeySorter("nullable",6);
    tx.Insert<int,bool?>("nullable",7,false);
    using(var nestedValues=tx.InsertTable("nullable",8,0)){
        nestedValues.Insert<int,long?>(1,null);
        nestedValues.Insert<int,long?>(2,42);
    }
    tx.Commit();
    break;
case "nullable-check":
    Check(tx.Count("nullable")==7,"nullable count");
    foreach(int k in new[]{1,3,5}){
        var r=tx.Select<int,byte[]>("nullable",k);
        Check(r.Exists && r.Value==null,$"stored null {k}");
    }
    Check(tx.Select<int,int?>("nullable",2).Value==-1,"nullable int");
    Check(tx.Select<int,byte[]>("nullable",4).Value.Length==0,"empty payload");
    Check(!tx.Select<int,byte[]>("nullable",6).Exists,"sorted removal");
    Check(tx.Select<int,bool?>("nullable",7).Value==false,"nullable bool");
    using(var nestedValues=tx.Select<int,byte[]>("nullable",8).GetTable(0)){
        var r=nestedValues.Select<int,byte[]>(1);
        Check(r.Exists && r.Value==null,"nested null");
        Check(nestedValues.Select<int,long?>(2).Value==42,"nested value");
    }
    break;
case "deep-create":
    using(var top=tx.InsertTable("deep","root",1)){
        top.Insert(5,"five");
        using(var sibling=top.GetTable(7,0))sibling.Insert(1,"sibling");
        using var child=top.GetTable(7,2);
        child.Insert(1,"one");
        child.Insert(2,"two");
        using var leaf=child.GetTable(9,0);
        var link=leaf.InsertDataBlock(null,"nested data"u8.ToArray());
        leaf.Insert(42,link);
    }
    tx.Commit();
    break;
case "deep-edit":
case "deep-verify":
    bool modified=args[0]=="deep-verify";
    using(var top=tx.Select<string,byte[]>("deep","root").GetTable(1)){
        Check(top.Select<int,string>(5).Value=="five","deep top");
        using(var sibling=top.GetTable(7,0))Check(sibling.Select<int,string>(1).Value=="sibling","deep sibling");
        using var child=top.GetTable(7,2);
        Check(child.Count()==3,"deep count");
        Check(child.Select<int,string>(1).Value==(modified?"ONE":"one"),"deep partial");
        Check(child.Select<int,string>(modified?3:2).Value=="two","deep change key");
        using var leaf=child.GetTable(9,0);
        Check(leaf.Select<int,byte[]>(42).GetDataBlock().SequenceEqual("nested data"u8.ToArray()),"deep block");
    }
    if(!modified){
        using(var top=tx.InsertTable("deep","root",1)){
            using var child=top.GetTable(7,2);
            child.InsertPart(1,"ONE",0);
            child.ChangeKey(2,3);
        }
        tx.Commit();
    }
    break;
case "trie-seed":
    for(int k=0;k<4096;k++)tx.Insert("trie",k,Enumerable.Repeat((byte)k,100).ToArray());
    tx.Commit();
    break;
case "trie-edit":
    for(int k=0;k<4096;k++){
        switch(k%5){
            case 0:
                tx.RemoveKey("trie",k,out var removed);
                Check(removed,"remove");
                break;
            case 1:
                var previous=tx.Select<int,byte[]>("trie",k).LinkToValue;
                tx.Insert("trie",k,Enumerable.Repeat((byte)42,90).ToArray(),out var first);
                tx.Insert("trie",k,Enumerable.Repeat((byte)43,96).ToArray(),out var second);
                Check(first.SequenceEqual(previous)&&second.SequenceEqual(previous),"reserve");
                Check(tx.SelectDirect<int,byte[]>("trie",second).Value.SequenceEqual(Enumerable.Repeat((byte)43,96)),"direct");
                break;
            case 2: tx.Insert("trie",k,Enumerable.Repeat((byte)44,135).ToArray());break;
            case 3: tx.InsertPart("trie",k,new byte[]{1,2,3},12);break;
            case 4: tx.ChangeKey("trie",k,k+10000);break;
        }
    }
    tx.Commit();
    break;
case "trie-verify":
    Check(tx.Count("trie")==3276 && tx.SelectForward<int,byte[]>("trie").Count()==3276,"trie count");
    for(int k=0;k<4096;k++){
        var r=tx.Select<int,byte[]>("trie",k);
        switch(k%5){
            case 0: Check(!r.Exists,"deleted");break;
            case 1: Check(r.Value.SequenceEqual(Enumerable.Repeat((byte)43,96)),"reused");break;
            case 2: Check(r.Value.SequenceEqual(Enumerable.Repeat((byte)44,135)),"grown");break;
            case 3:
                var v=Enumerable.Repeat((byte)k,100).ToArray();
                new byte[]{1,2,3}.CopyTo(v,12);
                Check(r.Value.SequenceEqual(v),"partial");
                break;
            case 4: Check(!r.Exists && tx.Select<int,byte[]>("trie",k+10000).Value.SequenceEqual(Enumerable.Repeat((byte)k,100)),"moved");break;
        }
    }
    break;
case "quant":
case "check-quant":
    if(args[0]=="quant")tx.SynchronizeTables("quant*");
    foreach(int prefix in new int[]{6,7})
    for(int width=1;width<=8;width++){
        var q=new DBreeze.Transactions.Transaction.VectorTableParameters<float[]>{
            QuantityOfLogicalProcessorToCompute=1,
            TurboQuant=new DBreeze.HNSW.TurboQuantParams{
                Mode=prefix==6?DBreeze.HNSW.eTurboQuantMode.MSE:DBreeze.HNSW.eTurboQuantMode.InnerProduct,
                BitWidth=width, RandomSeed=width*13-52
            }
        };
        var original=q.TurboQuant;
        q.TurboQuant=original.Clone();
        Check(q.TurboQuant.IsEnabled && q.TurboQuant.RandomSeed==original.RandomSeed &&
            q.TurboQuant.BitWidth==width && q.TurboQuant.Mode==original.Mode,"TurboQuant clone");
        original.BitWidth=0;
        Check(!original.IsEnabled && q.TurboQuant.IsEnabled && !new DBreeze.HNSW.TurboQuantParams().IsEnabled,
            "independent TurboQuant configuration");
        string table=$"quant{prefix}_{width}";
        var v=new float[]{1,0,0,0,0};
        if(args[0]=="quant"){
            tx.VectorsInsert(table,new List<(long,float[])>{(42,v)},q);
        }else{
            var raw=tx.Select<byte[],byte[]>(table,prefix.ToIndex(42L)).Value;
            var vec=tx.VectorsGetByExternalId<float[]>(table,new List<long>{42},q).Single().Item2;
            Check(tx.VectorsSearchSimilar(table,v,1,q).First().externalId==42,"quantized search");
            Console.WriteLine($"Q {table} {Convert.ToHexString(raw)} {string.Join(" ",vec)}");
        }
    }
    if(args[0]=="quant")tx.Commit();
    break;
case "external":
case "check-external":
    var configExternal=new DBreeze.Transactions.Transaction.VectorTableParameters<float[]>{
        GetItem=id=>id==100?new float[]{1,0}:new float[]{0,1}};
    if(args[0]=="external"){
        tx.VectorsInsert("ext",new List<(long,float[])>{(100,new float[]{1,0}),(101,new float[]{0,1})},configExternal);
        tx.Commit();
    }else{
        Check(tx.VectorsSearchSimilar("ext",new float[]{1,0},1,configExternal).First().externalId==100,"external loader");
        Check(!tx.Select<byte[],byte[]>("ext",5.ToIndex(100L)).Exists,"unexpected inline vector");
    }
    break;
case "graph":
    var batch = Enumerable.Range(0,512).Select(i=>((long)i,new double[]{(double)i/512.0,1.0,0.5})).ToList();
    tx.VectorsInsert("graph",batch,new DBreeze.Transactions.Transaction.VectorTableParameters<double[]>{QuantityOfLogicalProcessorToCompute=1});
    tx.Commit();
    break;
case "check-graph":
    Check(tx.VectorsCount<double[]>("graph")==512,"graph count");
    Check(tx.VectorsGetAll<double[]>("graph").Count()==512,"graph enumeration");
    Check(tx.VectorsSearchSimilar("graph",new double[]{0.5,1.0,0.5},20).Any(x=>x.externalId==256),"graph search");
    break;
case "crypto-create":
    tx.TextInsert("secret",new byte[]{7},"brown fox","abcdefghijklmnopqrstuv");
    tx.Commit();
    break;
case "crypto-check":
    Check(tx.TextSearch("secret").BlockAnd("row","abcdefghijklmnopqrstuv").GetDocumentIDs().Single().SequenceEqual(new byte[]{7}),"encrypted text");
    break;
case "indexes":
    tx.SynchronizeTables("text","vectors","objects","nested");
    tx.TextInsert("text",new byte[]{7},"brown fox","tag1");
    tx.TextInsert("text",new byte[]{8},"green fox","tag2");
    tx.VectorsInsert("vectors",new List<(long,float[])>{(11,new float[]{1,0,0}),(12,new float[]{0,1,0}),(13,new float[]{0,0,1})});
    tx.ObjectInsert("objects",new DBreeze.Objects.DBreezeObject<string>{NewEntity=true,Entity="Alice",Indexes=new List<DBreeze.Objects.DBreezeIndex>{new(1,42){PrimaryIndex=true},new(2,"alice")}});
    using(var nested=tx.InsertTable("nested","parent",1)){nested.Insert(5,"five");nested.Insert(6,"six");}
    tx.Commit();
    break;
case "dump":
    foreach(var r in tx.SelectForward<byte[],byte[]>("vectors"))Console.WriteLine($"{Convert.ToHexString(r.Key)} {Convert.ToHexString(r.Value)}");
    foreach(var r in tx.SelectForward<byte[],byte[]>("objects"))Console.WriteLine($"{Convert.ToHexString(r.Key)} {Convert.ToHexString(r.Value)} {Convert.ToHexString(tx.SelectDataBlockWithFixedAddress<byte[]>("objects",r.Value))}");
    break;
case "check-indexes":
    Check(tx.TextSearch("text").BlockAnd("row","tag1").GetDocumentIDs().Single().SequenceEqual(new byte[]{7}),"text");
    Check(tx.VectorsCount<float[]>("vectors")==3,"count");
    Check(tx.VectorsSearchSimilar("vectors",new float[]{1,0,0},1).First().externalId==11,"search");
    Check(tx.Select<byte[],byte[]>("objects",2.ToIndex("alice",42)).ObjectGet<string>().Entity=="Alice","object");
    using(var nested=tx.SelectTable("nested","parent",1)) Check(nested.Select<int,string>(6).Value=="six","nested");
    break;
case "mutate-indexes":
    tx.SynchronizeTables("text","vectors","objects","nested");
    tx.TextInsert("text",new byte[]{7},"yellow dog","tag3");
    tx.VectorsRemove<float[]>("vectors",new List<long>{12});
    tx.ObjectInsert("objects",new DBreeze.Objects.DBreezeObject<string>{NewEntity=false,Entity="Alice2",Indexes=new List<DBreeze.Objects.DBreezeIndex>{new(1,42){PrimaryIndex=true},new(2,"alice2")}});
    using(var nested=tx.InsertTable("nested","parent",1)){nested.Insert(6,"sechs");}
    tx.Commit();
    break;
case "changed":
    Check(tx.TextSearch("text").BlockAnd("ell","tag3").GetDocumentIDs().Single().SequenceEqual(new byte[]{7}),"modified text");
    Check(!tx.TextSearch("text").BlockAnd("row","tag1").GetDocumentIDs().Any(),"old word removed");
    Check(tx.VectorsCount<float[]>("vectors")==2 && tx.VectorsCount<float[]>("vectors",null,true)==1,"deleted count");
    Check(!tx.Select<byte[],byte[]>("objects",2.ToIndex("alice",42)).Exists,"old index removed");
    Check(tx.Select<byte[],byte[]>("objects",2.ToIndex("alice2",42)).ObjectGet<string>().Entity=="Alice2","object");
    using(var nested=tx.SelectTable("nested","parent",1)) Check(nested.Select<int,string>(6).Value=="sechs","nested update");
    break;
case "backup":
case "create":
    tx.SynchronizeTables("users","слова");
    tx.Insert("users",1,"Alice");
    tx.Insert("users",-2,"☃");
    tx.Insert("users",int.MaxValue,"max");
    tx.Insert("users",int.MinValue,"min");
    foreach(var k in new[]{"a","ab","abc","b","я"})tx.Insert("слова",k,k);
    tx.Insert("слова","empty",Array.Empty<byte>());
    tx.Insert<string,byte[]>("слова","null",null);
    tx.Insert("слова","block",tx.InsertDataBlockWithFixedAddress("слова",null,"hello"));
    tx.Commit();
    break;
case "extend":
    tx.SynchronizeTables("users","слова");
    Verify(false);
    tx.Insert("users",1,"Боб");
    tx.Insert("users",int.MaxValue,"MAX");
    tx.RemoveKey("users",-2);
    tx.Insert("users",256,"☃");
    tx.InsertDataBlockWithFixedAddress("слова",tx.Select<string,byte[]>("слова","block").Value,"updated");
    if(Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string checkpoint) {
        var target = asm.GetType("DBreeze.Storage.DurabilityTestHooks",true)!
            .GetField("Handler", BindingFlags.Static|BindingFlags.NonPublic)!;
        target.SetValue(null,(Action<string>)(phase=>{if(phase==checkpoint)Environment.Exit(86);}));
    }
    tx.Commit();
    break;
case "lost-participant":
    Console.WriteLine($"rows {tx.Count("users")} {tx.Count("слова")}");
    break;
case "base": Verify(false);break;
case "verify": Verify(true);break;
default: throw new ArgumentException(args[0]);
}
Console.WriteLine($"PASS .NET {args[0]}");


