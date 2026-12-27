using DBreeze;
using DBreeze.TextSearch;
using DBreeze.Utils;
using System.Reflection;

// V2-002. Only a public cipher callback delays the worker. Reflection observes
// queue length and completion, never changes a lock, task or database field.
internal static class QueuedTables
{
    sealed class Delay : ITextStreamCrypto
    {
        readonly WabiStreamCrypto cipher = new(Enumerable.Range(0,32).Select(i => (byte)i).ToArray(),
            Enumerable.Repeat((byte)255,16).ToArray());
        internal readonly ManualResetEventSlim Ready = new(false), Go = new(false);
        public byte[] TextEncrypt(string value) => cipher.TextEncrypt(value);
        public string TextDecrypt(byte[] data)
        {
            string value = cipher.TextDecrypt(data);
            if (value?.Trim() == "sentinel") {
                Ready.Set();
                if (!Go.Wait(TimeSpan.FromSeconds(30))) throw new TimeoutException("release");
            }
            return value;
        }
    }

    static void Change(DBreezeEngine db, string op, string home)
    {
        if (op is "clear" or "recreate") {
            using var tx = db.GetTransaction();
            tx.RemoveAllKeys("s", op == "recreate");
            tx.Commit();
            return;
        }
        if (op is "remove" or "reuse") db.Scheme.DeleteTable("s");
        if (op is "rename" or "move-reuse") db.Scheme.RenameTable("s", "moved");
        if (op is "remove" or "rename") return;

        if (op is "reuse" or "move-reuse") {
            Put(db,"s");
            return;
        }
        string source = "donor";
        if (op == "file") {
            using var donor = new DBreezeEngine(Path.Combine(home, "external"));
            if (!donor.Scheme.IfUserTableExists("donor")) Put(donor, "donor");
            source = donor.Scheme.GetTablePathFromTableName("donor");
        } else {
            if (!db.Scheme.IfUserTableExists("donor")) Put(db, "donor");
            if (op == "replace") {
                db.Scheme.RenameTable("donor","s");
                return;
            }
            if (op != "restore") throw new ArgumentException(op);
        }
        using var writer = db.GetTransaction();
        writer.SynchronizeTables("s", "donor");
        writer.RestoreTableFromTheOtherFile("s", source, op == "restore");
        writer.Commit();
    }

    static void Put(DBreezeEngine owner, string name)
    {
        using var tx = owner.GetTransaction();
        tx.Insert<byte,byte[]>(name, 3, [10,20,30]);
        tx.Insert<byte,byte[]>(name, 10, [21,22]);
        tx.Insert<byte,byte[]>(name, 20, [23,24,25,26]);
        tx.Insert<byte,byte[]>(name, 99, [1,2,3]);
        tx.Commit();
    }

    // Create the legacy name-only queue with the release DLL on an offline fixture.
    static void SeedLegacy(string path, DBreezeConfiguration config)
    {
        using (var seed = new DBreezeEngine(config)) {
            Put(seed, "s");
            using var tx = seed.GetTransaction();
            tx.SynchronizeTables("held", "same", "forward", "marker", "short10", "short20");
            tx.TextInsert("held", [90], "", "amber", false);
            tx.TextInsert("same", [91], "", "local", false);
            foreach (var name in new[] {"forward", "marker", "short10", "short20"}) {
                tx.InsertTable<byte>(name, 1, 0).Insert<byte[],int>([7], name == "forward" ? 2 : 1);
                tx.InsertTable<byte>(name, 2, 0).Insert<int,byte[]>(1, [7]);
                if (name != "marker")
                    tx.InsertTable<byte>(name, 3, 0).Insert<byte[],byte[]>([128,0,0,1,1], [9]);
                if (name.StartsWith("short", StringComparison.Ordinal)) {
                    byte slot = name == "short10" ? (byte)10 : (byte)20;
                    tx.Insert<byte,byte[]>(name, slot, Enumerable.Repeat(slot, 63).ToArray());
                }
            }
            tx.Commit();
        }
        using var settings = new DBreezeConfiguration { DBreezeDataFolderName = path };
        var trie = new DBreeze.Storage.TrieSettings();
        typeof(DBreeze.Storage.TrieSettings).GetField("InternalTable",
            BindingFlags.Instance | BindingFlags.NonPublic)!.SetValue(trie, true);
        using var queue = new DBreeze.LianaTrie.LTrie(new DBreeze.Storage.StorageLayer(
            Path.Combine(path, "_DBreezeTextIndexer"), trie, settings)) { TableName = "DBreeze.TextIndexer" };
        long sequence = 0;
        foreach (var names in new[] { new[] {"held","s"}, new[] {"gone"}, new[] {"forward"},
                new[] {"marker"}, new[] {"short10"}, new[] {"short20"}, new[] {"same"} }) {
            var tasks = names.ToDictionary(x => x, _ => new HashSet<uint> { 1 });
            queue.Add((++sequence).To_8_bytes_array_BigEndian(), tasks.Encode_DICT_PROTO_STRING_UINTHASHSET());
        }
        queue.Commit();
    }

    static void CheckDocument(DBreezeEngine db, bool pending)
    {
        if (db.Scheme.IfUserTableExists("moved")) throw new InvalidDataException("premature rename");
        using var tx = db.GetTransaction();
        if (tx.SelectTable<byte>("s",1,0).Select<byte[],int>([7]).Value != 1 ||
            !tx.SelectTable<byte>("s",2,0).Select<int,byte[]>(1).Value.SequenceEqual(new byte[]{7}))
            throw new InvalidDataException("changed WABI binding");
        var markers = tx.SelectTable<byte>("s",3,0).SelectForward<byte[],byte[]>();
        var ids = tx.TextSearch("s").BlockOr("", "green").GetDocumentIDs();
        if (Convert.ToHexString(markers.Single().Key) != (pending ? "8000000101" : "8000000100") ||
            !ids.Select(id => Convert.ToHexString(id)).SequenceEqual(pending ? Array.Empty<string>() : new[]{"07"}))
            throw new InvalidDataException("changed WABI words or marker");
    }

    static string Snapshot(DBreezeEngine db)
    {
        string rows = "-";
        if (db.Scheme.IfUserTableExists("s")) {
            using var tx = db.GetTransaction();
            string Field(byte[] value) => value.SequenceEqual(new byte[64]) ? "zero" : Convert.ToHexString(value);
            rows = tx.Count("s") + ":" + string.Join(",", tx.SelectForward<byte[],byte[]>("s")
                .Select(r => $"{Convert.ToHexString(r.Key)}={Field(r.Value)}"));
        }
        string moved = "-";
        if (db.Scheme.IfUserTableExists("moved")) {
            using var tx = db.GetTransaction();
            var markers = tx.SelectTable<byte>("moved",3,0).SelectForward<byte[],byte[]>();
            var ids = tx.TextSearch("moved").BlockOr("", "green").GetDocumentIDs();
            moved = string.Join(",", markers.Select(r => Convert.ToHexString(r.Key))) + "/" +
                string.Join(",", ids.Select(id => Convert.ToHexString(id)));
        }
        return $"{rows} {moved}";
    }

    public static int Run(string mode, string op, string timing, string encryption, string home)
    {
        if (ReferenceIdentity.Baseline is not ("1.148" or "1.149") || mode is not ("live" or "exit" or "read" or "retry" or "legacy-seed" or "legacy-visit")
            || timing is not ("sync" or "queue") || encryption is not ("plain" or "encrypted"))
            throw new ArgumentException("Expected DBreeze 1.148 or 1.149 queue diagnostic");
        string path = Path.Combine(home, "db");
        var gate = new Delay();
        DBreezeConfiguration Config(bool encrypted) => new() {
            DBreezeDataFolderName = path,
            TextSearchConfig = new DBreezeConfiguration.TextSearchConfiguration {
                UseTextEncryptor = encrypted, TextEncryptor = gate
            }
        };
        if (mode == "legacy-seed") {
            if (Directory.Exists(home)) throw new IOException("Expected a fresh diagnostic directory");
            SeedLegacy(path, Config(encryption == "encrypted"));
            return 0;
        }
        if (mode is "read" or "retry" or "legacy-visit") {
            if (!Directory.Exists(path)) throw new DirectoryNotFoundException(path);
            gate.Go.Set();
        } else {
            if (Directory.Exists(home)) throw new IOException("Expected a fresh diagnostic directory");
            using var seed = new DBreezeEngine(Config(true));
            using var tx = seed.GetTransaction();
            tx.TextInsert("other",[2],"","warmseed",false);
            tx.Commit();
        }
        using var db = new DBreezeEngine(Config(encryption == "encrypted"));
        const BindingFlags flags = BindingFlags.NonPublic | BindingFlags.Instance;
        var index = typeof(DBreezeEngine).GetField("DeferredIndexer",flags)!.GetValue(db)!;
        var monitor = index.GetType().GetField("_sync",flags)!.GetValue(index)!;
        var running = index.GetType().GetField("_workerRunning",flags)!;
        var queue = (DBreeze.LianaTrie.LTrie)index.GetType().GetField("_lTrie",flags)!.GetValue(index)!;
        if (mode is "live" or "exit") {
            try {
                using (var tx = db.GetTransaction()) {
                    tx.TextInsert("other",[1],"","sentinel",true);
                    tx.Commit();
                }
                if (!gate.Ready.Wait(TimeSpan.FromSeconds(10))) throw new TimeoutException("worker entry");
                using (var tx = db.GetTransaction()) {
                    tx.TextInsert("s",[7],"","green", timing == "queue");
                    tx.Commit();
                }
                if (timing == "queue") {
                    try {
                        Change(db, op, home);
                        throw new InvalidDataException("accepted maintenance with a pending task");
                    } catch (Exception ex) when (ex.GetBaseException() is InvalidOperationException reason &&
                                                  reason.Message.Contains("WABI",StringComparison.Ordinal)) {
                        CheckDocument(db,true);
                        Console.WriteLine($"before {queue.Count(true)} refused 8000000101");
                    }
                } else {
                    Change(db, op, home);
                    Console.WriteLine($"before {queue.Count(true)} {Snapshot(db)}");
                }
                if (mode == "exit") {
                    Console.Out.Flush();
                    Environment.Exit(86);
                }
            } finally { gate.Go.Set(); }
        }
        void WaitForWorker() {
            if (!SpinWait.SpinUntil(() => { lock (monitor) return !(bool)running.GetValue(index)!; },
                TimeSpan.FromSeconds(20))) throw new TimeoutException("queue drain");
        }
        WaitForWorker();
        if (mode == "legacy-visit") {
            void Refused(Action act) {
                try { act(); }
                catch (Exception ex) when (ex.GetBaseException() is InvalidOperationException) { return; }
                throw new InvalidDataException("legacy name released");
            }
            if (queue.Count(true) != 6 || db.Scheme.IfUserTableExists("gone"))
                throw new InvalidDataException("legacy queue");
            Refused(() => db.Scheme.RenameTable("same", "gone"));
            Refused(() => db.Scheme.DeleteTable("held"));
            Refused(() => db.Scheme.DeleteTable("s"));
            foreach (var name in new[] {"forward", "marker", "short10", "short20"})
                Refused(() => db.Scheme.DeleteTable(name));
            using (var tx = db.GetTransaction()) {
                tx.TextInsert("healthy", [42], "", op, true);
                tx.Commit();
            }
            WaitForWorker();
            using (var tx = db.GetTransaction()) {
                foreach (byte slot in new byte[] {10, 20}) {
                    string name = "short" + slot;
                    if (!tx.Select<byte,byte[]>(name, slot).Value.SequenceEqual(Enumerable.Repeat(slot, 63)) ||
                        !tx.SelectTable<byte>(name, 3, 0).Select<byte[],byte[]>([128,0,0,1,1]).Value.SequenceEqual(new byte[] {9}))
                        throw new InvalidDataException(name);
                }
                foreach (var (name, word, id) in new[] { ("healthy", op, 42), ("held", "amber", 90), ("same", "local", 91) })
                    if (!tx.TextSearch(name).BlockOr("",word).GetDocumentIDs().Single().SequenceEqual(new byte[] { (byte)id }))
                        throw new InvalidDataException(name);
            }
            Console.WriteLine($"legacy {queue.Count(true)} {op} {Snapshot(db)}");
            return 0;
        }
        using (var tx = db.GetTransaction()) {
            var id = tx.TextSearch("other").BlockOr("", "sentinel").GetDocumentIDs().Single();
            if (!id.SequenceEqual(new byte[]{1})) throw new InvalidDataException("missing sentinel");
        }
        if (timing == "queue" && mode is "live" or "retry") {
            CheckDocument(db,false);
            Change(db, op, home);
        }
        Console.WriteLine($"after {queue.Count(true)} {Snapshot(db)}");
        return 0;
    }
}
