using DBreeze;
using DBreeze.Storage.RemoteInstance;
using System.Reflection;
using System.Text;

// Keep the handler alive through reopen so disposal cannot hide a leaked ID.
internal static class SchemaCompatibility
{
    private sealed class Channel(RemoteTablesHandler host) : IRemoteInstanceCommunicator
    {
        public int Calls, Opens;
        public Action AfterSchema, AfterFirst;
        public byte[] Send(byte[] packet)
        {
            Interlocked.Increment(ref Calls);
            byte[] reply = host.ParseProtocol(packet);
            if (packet[1] == 1 && Path.GetFileName(Encoding.UTF8.GetString(packet, 6, packet.Length-6)) == "_DBreezeSchema")
                Interlocked.Exchange(ref AfterSchema, null)?.Invoke();
            if (packet[1] == 14 && Interlocked.Increment(ref Opens) == 1)
                Interlocked.Exchange(ref AfterFirst, null)?.Invoke();
            return reply;
        }
    }

    public static void Names(string folder, string placement, string stage)
    {
        var cfg = new DBreezeConfiguration {DBreezeDataFolderName=Path.Combine(folder,"db")};
        if (placement == "alt") cfg.AlternativeTablesLocations["x*"]=Path.Combine(folder,"alt");
        using var db = new DBreezeEngine(cfg);
        const string literal="x\uFFFD", pair="x\U00010400", other="xother";
        if (stage=="open") return;
        string[] broken = ["x\uD801","x\uDC00"];
        if (stage is "seed" or "high" or "low") {
            string name = stage == "seed" ? literal : broken[stage == "high" ? 0 : 1];
            // Legacy single-table transactions admit an unpaired name.
            // Commit alone retains it in the write set for the next cycle.
            using (var single = db.GetTransaction()) {
                single.Insert(name,1,71);
                single.Commit();
            }
            using var seed = db.GetTransaction();
            seed.SynchronizeTables("x*");
            seed.Insert(pair,1,31);
            seed.Insert(other,1,55);
            seed.Commit();
            return;
        }
        if (stage=="reject") {
            foreach (string bad in broken) {
                try {
                    db.Scheme.DeleteTable(bad);
                    throw new InvalidDataException("Delete succeeded");
                } catch (DBreeze.Exceptions.DBreezeException e) when (e.InnerException is EncoderFallbackException) {}
                foreach (var (from,to) in new[]{ (other,bad), (bad,other) }) {
                    try {
                        db.Scheme.RenameTable(from,to);
                        throw new InvalidDataException("Rename succeeded");
                    } catch (EncoderFallbackException) {}
                }
            }
            return;
        }
        using var tx=db.GetTransaction();
        if (stage=="edit") {
            tx.Insert(literal,2,99);
            foreach (string bad in broken) {
                try {
                    tx.Insert(bad,1,92);
                    throw new InvalidDataException("Insert succeeded");
                } catch (EncoderFallbackException) {}
            }
            tx.Commit();
        }
        foreach (var (name,key) in new[]{ (literal,1), (pair,1), (other,1), (literal,2) })
            Console.WriteLine(tx.Select<int,int>(name,key).Value);
    }

    public static void Transport(string folder, string action)
    {
        using var first = new RemoteTablesHandler(Path.Combine(folder, "A"));
        using var second = new RemoteTablesHandler(Path.Combine(folder, "B"));
        var a = new Channel(first);
        var b = new Channel(second);
        DBreezeConfiguration Config(Channel link) => new() {
            Storage=DBreezeConfiguration.eStorage.RemoteInstance, DBreezeDataFolderName="db", RICommunicator=link
        };
        if (action is "seed" or "read") {
            foreach (var (link, initial) in new[]{ (a,10), (b,20) }) {
                using var owner = new DBreezeRemoteEngine(Config(link));
                using var tx = owner.GetTransaction();
                if (action == "seed") {
                    tx.SynchronizeTables("a","b");
                    tx.Insert("a",1,initial+1);
                    tx.Insert("b",1,initial+2);
                    tx.Commit();
                }
                Console.WriteLine($"{tx.Select<int,int>("a",1).Value} {tx.Select<int,int>("b",1).Value}");
            }
            return;
        }
        var cfg = Config(b);
        using var db = new DBreezeRemoteEngine(cfg);
        cfg.RICommunicator = a;
        if (action == "commit") {
            using var tx = db.GetTransaction();
            tx.SynchronizeTables("a","b");
            tx.Insert("a",1,101);
            cfg.RICommunicator = b;
            tx.Insert("b",1,102);
            tx.Commit();
        } else if (action == "schema") a.AfterSchema = () => cfg.RICommunicator = b;
        else if (action == "recover") {
            a.AfterSchema = () => Task.Run(() => Volatile.Write(ref cfg.AlternativeTablesLocations,
                new Dictionary<string,string> { ["b"]="" })).GetAwaiter().GetResult();
            a.AfterFirst = () => cfg.RICommunicator = b;
        }
        else throw new ArgumentException(action);
#if DBREEZE_144
        try {
            using var rejected = db.GetTransaction();
            throw new InvalidDataException("Channel changed");
        } catch (DBreeze.Exceptions.DBreezeException e) when (e.InnerException is InvalidOperationException) {}
        cfg.RICommunicator = a;
        using var read = db.GetTransaction();
        Console.WriteLine($"{b.Calls} {a.Opens} {read.Select<int,int>("a",1).Value} {read.Select<int,int>("b",1).Value}");
#else
        Console.WriteLine(b.Calls > 0 ? "split" : "same");
#endif
    }

#if DBREEZE_144
    internal static void Rules(string root)
    {
        foreach (bool memory in new[]{ false, true })
        foreach (bool late in new[]{ false, true })
        foreach (var (label,mask,path) in new (string,string,string)[]{
            ("missing",null,null), ("null","orders*",null), ("space","orders*"," \t"),
            ("empty","",""), ("hash","orders#",""), ("slash","orders#/",""),
            ("segment","orders#/id",""), ("star","orders*#",""), ("dollar","orders$#",""),
            ("unrelated","other",null), ("disk","orders*","disk"), ("shadow","orders#","")
        }) {
            string key=$"{(memory?1:0)}{(late?1:0)}-{label}";
            string home=Path.Combine(root,key);
            string alt=home+"-disk";
            var cfg=new DBreezeConfiguration {DBreezeDataFolderName=home,Storage=memory?
                DBreezeConfiguration.eStorage.MEMORY:DBreezeConfiguration.eStorage.DISK};
            void Set() {
                if(mask==null){cfg.AlternativeTablesLocations=null;return;}
                var rules=new Dictionary<string,string>();
                if(label=="shadow")rules.Add("orders*","");
                rules.Add(mask,path=="disk"?alt:path);
                cfg.AlternativeTablesLocations=rules;
            }
            if(!late)Set();
            string result="ok";
            try {
                using var owner=new DBreezeEngine(cfg);
                if(late)Set();
                try {
                    using var tx=owner.GetTransaction();
                    tx.Insert("orders1/id",1,22);
                    tx.Commit();
                } catch(Exception e) {
                    if(owner.Scheme.IfUserTableExists("orders1/id") || !owner.DBisOperable)
                        throw new InvalidDataException(key);
                    cfg.AlternativeTablesLocations=new();
                    using var retry=owner.GetTransaction();
                    retry.Insert("orders1/id",1,23);
                    retry.Commit();
                    if(!DBreeze.Deployment.TableNumbers.TryGetTableNumber(owner.Scheme,"orders1/id",out var n)
                        || n!=10000001)throw new InvalidDataException("Consumed number");
                    result=e.GetBaseException().GetType().Name;
                }
            } catch(Exception e) when(!late && !Directory.Exists(home)) {
                result=e.GetBaseException().GetType().Name;
            }
            Console.WriteLine($"{key} {result} {(Directory.Exists(home)?1:0)} {(Directory.Exists(alt)?1:0)}");
        }
    }

    internal static void WorkingDirectory(string root, string mode, string stage)
    {
        string home = Path.Combine(root, "first");
        Environment.CurrentDirectory = home;
        using var server = mode=="remote" ? new RemoteTablesHandler(Path.Combine(root,"server")) : null;
        var cfg = new DBreezeConfiguration {DBreezeDataFolderName="base"};
        if (mode == "remote") {
            cfg.Storage=DBreezeConfiguration.eStorage.RemoteInstance;
            cfg.RICommunicator=new LocalRemote(server);
        } else if (mode == "memory") {
            cfg.Storage=DBreezeConfiguration.eStorage.MEMORY;
            cfg.Backup=new DBreeze.Storage.Backup(Path.Combine(root,"archive"));
        }
        cfg.AlternativeTablesLocations["ram"]="";
        cfg.AlternativeTablesLocations["local"]="alt";
        using DBreezeEngine db = server==null ? new DBreezeEngine(cfg) : new DBreezeRemoteEngine(cfg);
        var scheme = db.Scheme;
        Environment.CurrentDirectory=Path.Combine(root,"second");
        cfg.AlternativeTablesLocations["late"]="later";
        using var tx=db.GetTransaction();
        string[] names = ["заказы-甲","local","late","ram"];
        if (stage=="write") {
            tx.SynchronizeTables(names);
            for(int i=0;i<names.Length;i++) tx.Insert(names[i], 1, 21+i);
            tx.Commit();
        }
        foreach (var name in names) {
            var row=tx.Select<int,int>(name,1);
            if (!DBreeze.Deployment.TableNumbers.TryGetTableNumber(scheme,name,out ulong n))
                throw new InvalidDataException(name);
            cfg.AlternativeTablesLocations[name]="wrong";
            string path=scheme.GetTablePathFromTableName(name);
            if(Path.IsPathFullyQualified(path)) path="abs/"+Path.GetRelativePath(home,path);
            Console.WriteLine($"{name} {n} {path.Replace('\\','/')} {(row.Exists?row.Value:0)}");
        }
        if (scheme.GetTablePathFromTableName("absent")!="" ||
            DBreeze.Deployment.TableNumbers.TryGetTableNumber(scheme,"absent",out _))
            throw new InvalidDataException("Unexpected registration");
    }

    internal static void Transfer(string folder, string action)
    {
#if DBREEZE_HOOKS
        bool cleanWriter = action is "clean-file" or "clean-table";
        if (cleanWriter) action = action.Substring("clean-".Length);
#endif
        var config = new DBreezeConfiguration {DBreezeDataFolderName=Path.Combine(folder, "db")};
        if (action is "seed" or "file" or "table" or "collision")
            config.Backup = new DBreeze.Storage.Backup(Path.Combine(folder,"archive"));
        using var db = new DBreezeEngine(config);
        using var tx = db.GetTransaction();
        if (action.StartsWith("log-")) {
            if (action == "log-read") {
                Console.WriteLine($"{tx.Select<string,string>("RestoreLog","orders").Value} {tx.Select<int,int>("orders",1).Value}");
                return;
            }
            tx.SynchronizeTables("RestoreLog","orders","stage");
            tx.Insert("RestoreLog","orders","Started");
            tx.Commit();
            if (action == "log-start") return;
            tx.RestoreTableFromTheOtherFile("orders","stage",true);
            tx.Insert("RestoreLog","orders","Done");
            if (action == "log-done") tx.Commit();
            else tx.Rollback();
            return;
        }
        if (action == "read") {
            Console.WriteLine(tx.Select<int,int>("orders",1).Value);
            return;
        }
        if (action == "read-pair") {
            string State(string name) {
                var first = tx.Select<int,int>(name, 1);
                var second = tx.Select<int,byte[]>(name, 2);
                return $"{(first.Exists ? first.Value : -1)} {(second.Exists ? second.Value.Length : 0)}";
            }
            Console.WriteLine($"{State("orders")} {State("stage")}");
            return;
        }
        tx.SynchronizeTables("orders", "stage");
        if (action == "reuse") {
            tx.Insert("stage", 1, 93);
            tx.Commit();
            return;
        }
        if (action == "seed") {
            tx.Insert("orders",1,41);
            tx.Insert("stage",1,71);
            tx.Insert("stage",2,new byte[150000]);
            tx.Commit();
            Console.WriteLine(Path.GetFileName(db.Scheme.GetTablePathFromTableName("orders")) + " " +
                Path.GetFileName(db.Scheme.GetTablePathFromTableName("stage")));
            return;
        }
        if (action == "edit") {
            if (tx.Select<int,int>("orders",1).Value != 71 ||
                tx.Select<int,byte[]>("orders",2).Value.Length != 150000) throw new Exception("Lost transferred data");
            tx.Insert("orders",1,92);
            tx.Commit();
            return;
        }
        if (Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string point) {
            var hooks=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
            hooks.GetField("Handler", BindingFlags.Static|BindingFlags.NonPublic)!
                .SetValue(null,(Action<string>)(phase=>{if(phase==point)Environment.Exit(86);}));
        }
#if DBREEZE_HOOKS
        if (cleanWriter) {
            tx.RemoveKey("orders", 987654, out bool removed);
            if (removed) throw new Exception("Clean transfer unexpectedly removed a key");
        }
#endif
        if (action == "collision") _ = tx.Count("orders");
        try {
            tx.RestoreTableFromTheOtherFile("orders", action == "table" ? "stage" : Path.Combine(folder,"external"), action == "table");
        } catch (ArgumentException) when (action=="collision") {
            if (tx.Select<int,int>("orders",1).Value!=41) throw;
            return;
        }
        if (action=="collision" || tx.Count("orders")!=2 || tx.Select<int,int>("orders",1).Value!=71)
            throw new Exception("Unexpected transfer result");
    }

    internal static void Placement(string folder, string action)
    {
        string home=Path.Combine(folder,"db");
        string alt=Path.Combine(folder,"зал-ƛ-ᾀ");
        KeyValuePair<string,string>[] rules = [new("cold",alt), new("cache","")];
        var placement = new DBreeze.Deployment.VerifiedDiskPlacement(home, rules);
        if (action.StartsWith("pin-")) {
            static byte[] Capture(DBreezeEngine db, int v) => v switch {
                1 => DBreeze.Deployment.VerifiedDiskPlacement.CaptureWindowsFileSet(db),
                2 => DBreeze.Deployment.VerifiedDiskPlacement.CaptureWindowsFileSetWithRollback(db),
                3 => DBreeze.Deployment.VerifiedDiskPlacement.CaptureWindowsFileSetWithJournal(db),
                4 => DBreeze.Deployment.VerifiedDiskPlacement.CaptureWindowsFileSetWithSystemTables(db),
                _ => throw new ArgumentOutOfRangeException(nameof(v))
            };
            static int Read(DBreezeEngine db, string name) {
                using var tx = db.GetTransaction();
                var row = tx.Select<int,int>(name, 1);
                if (!row.Exists) throw new Exception("Missing pinned row");
                return row.Value;
            }
            static void Put(DBreezeEngine db, string name, int value, bool recreate = false) {
                using var tx = db.GetTransaction();
                if (recreate) tx.RemoveAllKeys(name, true);
                tx.Insert(name, 1, value);
                tx.Commit();
            }
            static void Refuse(Action call) {
                try { call(); }
                catch (Exception e) when (e.GetBaseException() is InvalidDataException) { return; }
                throw new Exception("Accepted a changed pin");
            }
            if (action == "pin-capture") {
                using var db = placement.OpenRegistered(home,rules);
                for (int v = 1; v <= 4; v++) Console.WriteLine(Convert.ToHexString(Capture(db,v)));
                return;
            }
            byte[] ids = File.ReadAllBytes(Path.Combine(folder, "approved"));
            DBreezeEngine Open() => placement.OpenPinned(home, rules, ids);
            if (action == "pin-reject") {
                Refuse(() => Open().Dispose());
                Console.WriteLine("rejected");
                return;
            }
            using var owner = Open();
            int version = ids[0];
            if (action == "pin-read") {
                Console.WriteLine($"{Read(owner,"orders")} {Read(owner,"cold")}");
                return;
            }
            if (action.StartsWith("pin-late-") || action.StartsWith("pin-new-")) {
                bool create = action.StartsWith("pin-new-");
                string name = create ? "новая𐐀" : "orders";
                if (create) {
                    Put(owner, "draft", 72);
                    owner.Scheme.RenameTable("draft", name);
                }
                string file = owner.Scheme.GetTablePathFromTableName(name)
                    + new[]{"",".rol",".rhp"}[action[^1]-'0'];
                File.Move(file, file+".orig");
                File.Copy(file+".orig",file);
                Refuse(() => Read(owner,name));
                Refuse(() => Put(owner,name,95));
                Refuse(() => owner.Scheme.DeleteTable(name));
                Refuse(() => owner.Scheme.RenameTable(name,"moved"));
                Refuse(() => Capture(owner,1));
                Refuse(() => Capture(owner,version));
                if (!File.ReadAllBytes(file).AsSpan().SequenceEqual(File.ReadAllBytes(file+".orig")))
                    throw new Exception("Changed replacement file");
                File.Move(file+".orig",file,true);
                if (Read(owner,name) != 72) throw new Exception("Cannot retry original");
                if (create) owner.Scheme.DeleteTable(name);
                Console.WriteLine("6 rejected, restored");
                return;
            }
            if (action == "pin-recreate") Put(owner, "orders", 83, true);
            else if (action == "pin-add") Put(owner, "заказ𐐀", 73);
            else if (action == "pin-restore") {
                using var tx = owner.GetTransaction();
                tx.SynchronizeTables("orders", "cold");
                tx.RestoreTableFromTheOtherFile("orders", "cold", true);
                tx.Commit();
                try {
                    Capture(owner, 1);
                    throw new Exception("Captured consumed donor");
                } catch (Exception ex) when (ex.GetBaseException() is FileNotFoundException) {}
                tx.Insert("cold",1,94);
                tx.Commit();
            }
            else throw new Exception(action);
            Console.WriteLine(Convert.ToHexString(Capture(owner,version)));
            return;
        }
        if (action.StartsWith("rename-")) {
            bool strict = action.EndsWith("-strict");
            if (strict && action.StartsWith("rename-seed")) placement.CreateRegistered();
            using var db = strict ? placement.OpenRegistered(home,rules) : placement.Open(home,rules);
            var schema = db.Scheme;
            if (action.StartsWith("rename-seed")) {
                using var tx = db.GetTransaction();
                tx.SynchronizeTables("incoming","live");
                tx.Insert("incoming",1,71);
                tx.Insert("live",1,93);
                tx.Commit();
                Console.WriteLine(Path.GetFileName(schema.GetTablePathFromTableName("incoming")));
            } else if (action.StartsWith("rename-read")) {
                if (schema.IfUserTableExists("incoming")) throw new Exception("Stale source name");
                using var tx = db.GetTransaction();
                Console.WriteLine(tx.Select<int,int>("live",1).Value);
            } else {
                var src = schema.GetTablePathFromTableName("incoming");
                var dst = schema.GetTablePathFromTableName("live");
                try {
                    schema.RenameTable("incoming","live");
                    if (schema.IfUserTableExists("incoming") || schema.GetTablePathFromTableName("live") != src)
                        throw new Exception("Wrong destination");
                    Console.WriteLine("ok");
                } catch (Exception ex) when (ex.GetBaseException() is IOException or InvalidOperationException or InvalidDataException) {
                    if (schema.GetTablePathFromTableName("incoming") != src ||
                        schema.GetTablePathFromTableName("live") != dst) throw;
                    Console.WriteLine("rejected");
                }
            }
            return;
        }
        if (action.StartsWith("donor-")) {
            using var db = placement.OpenRegistered(home,rules);
            string path = db.Scheme.GetTablePathFromTableName("cold");
            if (action == "donor-read") {
                using var read = db.GetTransaction();
                Console.WriteLine($"{read.Count("orders")} {read.Select<int,int>("orders",1).Value} {read.Select<int,int>("orders",2).Value} {read.Select<int,int>("log",1).Value}");
                return;
            }
            using var session = db.GetTransaction();
            session.SynchronizeTables("orders","cold","log");
            session.Insert("log",1,35);
            session.RestoreTableFromTheOtherFile("orders","cold",true);
            if (session.Count("cold") != 0 || session.Select<int,int>("cold",1).Exists ||
                session.SelectForward<int,int>("cold").Any() || File.Exists(path) ||
                session.Select<int,int>("orders",1).Value != 91) throw new InvalidDataException("Stale donor");
            try {
                session.RestoreTableFromTheOtherFile("orders","cold",true);
                throw new InvalidDataException("Repeated move");
            } catch (FileNotFoundException) {}
            session.Insert("orders",2,92);
            session.Commit();
            if (action == "donor-reuse") {
                session.Insert("cold",1,98);
                session.Commit();
            }
            Console.WriteLine(Path.GetFileName(path));
            return;
        }
        if (action.StartsWith("strict-")) {
            if (Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string point) {
                var hooks = typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
                hooks.GetField("Handler", BindingFlags.Static|BindingFlags.NonPublic)!
                    .SetValue(null,(Action<string>)(phase=>{if(phase==point)Environment.Exit(86);}));
            }
            string phase="open";
            try {
                using var owner=placement.OpenRegistered(home,rules);
                phase="table";
                using var session=owner.GetTransaction();
                var row=session.Select<int,int>(action[7..],1);
                Console.WriteLine(row.Exists ? row.Value.ToString() : "absent");
            } catch (Exception e) when (e.GetBaseException() is InvalidDataException or IOException) {
                Console.WriteLine(phase+" "+(e.GetBaseException() is FileNotFoundException or DirectoryNotFoundException ? "missing" : "invalid"));
            }
            return;
        }
        if (action=="create") {
            Directory.CreateDirectory(alt);
            placement.CreateRegistered();
            using var seed=placement.OpenRegistered(home,rules);
            using var tx=seed.GetTransaction();
            tx.SynchronizeTables("orders","cold","cache");
            tx.Insert("orders",1,72);
            tx.Insert("cold",1,91);
            tx.Insert("cache",1,77);
            tx.Commit();
            Console.WriteLine(Path.GetFileName(seed.Scheme.GetTablePathFromTableName("orders")));
            return;
        }
        bool reject=action.StartsWith("reject-");
        try {
            using var server=action=="reject-remote"?new RemoteTablesHandler(folder):null;
            using var engine=Open();
            using var tx=engine.GetTransaction();
            int value=tx.Select<int,int>("orders",1).Value;
            if (reject || tx.Select<int,int>("cold",1).Value!=91 || tx.Select<int,int>("cache",1).Exists)
                throw new Exception($"Unexpected registration result {action} {value}");
            if(action=="changed" && tx.Select<int,int>("extra",1).Value!=45)
                throw new Exception("New table did not survive registered reopen");
            Console.WriteLine(value);

            DBreezeEngine Open() {
                if (action=="shared") {
                    var shared = new DBreezeConfiguration {DBreezeDataFolderName=home};
                    foreach(var (name,path) in rules)shared.AlternativeTablesLocations[name]=path;
                    var db = new DBreezeEngine(shared);
                    shared.AlternativeTablesLocations["cold"]="";
                    return db;
                }
                if (!reject || action=="reject-undo")return placement.OpenRegistered(home,rules);
                var config = new DBreezeConfiguration { DBreezeDataFolderName=home };
                if(server!=null) {
                    config.Storage=DBreezeConfiguration.eStorage.RemoteInstance;
                    config.DBreezeDataFolderName="db";
                    config.RICommunicator=new LocalRemote(server);
                    return new DBreezeRemoteEngine(config);
                }
                if(action=="reject-order") Array.Reverse(rules);
                if(action!="reject-default")
                    foreach(var (name,path) in rules)
                        config.AlternativeTablesLocations[name]=action=="reject-memory" && name=="cold"?"":path;
                return new DBreezeEngine(config);
            }
        } catch(Exception e) when(reject && e.GetBaseException() is InvalidDataException) {
            Console.WriteLine("rejected");
        }
    }
#endif
    private sealed class Link(RemoteTablesHandler host) : IRemoteInstanceCommunicator
    {
        private readonly Dictionary<ulong, string> names = new();
        public readonly List<string> Events = new();
        public string FailOn;
        public bool Recording;

        public byte[] Send(byte[] packet)
        {
            var reply = host.ParseProtocol(packet);
            byte command = packet[1];
            if (command is not (1 or 2 or 3)) return reply;
            lock (names)
            {
                if (reply[0] != 1) throw new IOException("Unexpected remote error");
                ulong id = command == 1 ? BitConverter.ToUInt64(reply, 1) : BitConverter.ToUInt64(packet, 2);
                if (command == 1)
                    names[id] = Path.GetFileName(Encoding.UTF8.GetString(packet, 6, packet.Length - 6));
                string name = names[id];
                if (!Recording || !long.TryParse(name, out _)) return reply;
                Events.Add($"{command}/{name}");
                if (command == 2 && name == FailOn)
                {
                    FailOn = null;
                    throw new IOException("Missing Close reply");
                }
            }
            return reply;
        }
    }

    private static string Rows(DBreezeEngine db)
    {
        using var tx = db.GetTransaction();
        string Row(string name)
        {
            if (!db.Scheme.IfUserTableExists(name)) return "-";
            var row = tx.Select<int, int>(name, 1);
            return row.Exists ? row.Value.ToString() : "missing";
        }
        return $"{Row("source")},{Row("target")}";
    }

    public static void BoundRoutes(string folder, bool alternate, string action)
    {
        string home = Path.GetFullPath(Path.Combine(folder, "db"));
        string alt = Path.GetFullPath(Path.Combine(folder, "alt"));
        string other = Path.GetFullPath(Path.Combine(folder, "other"));
        var config = new DBreezeConfiguration {DBreezeDataFolderName=home};
        if (alternate) config.AlternativeTablesLocations["b"] = alt;
        using var owner = new DBreezeEngine(config);
        static void Put(DBreezeEngine db, string name, int value) {
            using var tx = db.GetTransaction();
            tx.Insert(name,1,value);
            tx.Commit();
        }
        int Read(string name) {
            using var tx = owner.GetTransaction();
            var row = tx.Select<int,int>(name,1);
            return row.Exists ? row.Value : 0;
        }
        if (action == "write") {
            Put(owner, "a", 11);
            Put(owner, "b", 12);
            Put(owner, "later", 13);
            using (var neighbor = new DBreezeEngine(other)) {
                Put(neighbor, "a", 51);
                Put(neighbor, "b", 52);
            }
            using var tx = owner.GetTransaction();
            tx.SynchronizeTables("a","b");
            tx.Insert("a",1,111);
            tx.Insert("b",1,112);
            var hooks=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
            hooks.GetField("Handler", BindingFlags.Static|BindingFlags.NonPublic)!
                .SetValue(null,(Action<string>)(phase=>{if(phase=="journal.committed")Environment.Exit(86);}));
            tx.Commit();
            throw new Exception("Missed durable group");
        }
        if (Read("a") != 111) throw new Exception("Recovery incomplete");
        if (action.StartsWith("check-")) {
            int expected = action == "check-delete" ? 0 : action == "check-edit" ? 92 : 112;
            if (Read("b") != expected || Read("later") != 13) throw new Exception("Unexpected persisted route");
            return;
        }
        string path = Path.Combine(alternate ? alt : home, "10000002");
        config.AlternativeTablesLocations = new() { ["b"]=other, ["elsewhere"]=other, ["later"]="" };
        var schema = owner.Scheme;
        if (schema.GetTablePathFromTableName("b") != path || schema.GetTablePathFromTableName("later") != "MEMORY")
            throw new Exception("Incorrect binding after recovery");
        if (action == "delete") {
            schema.DeleteTable("b");
            if (File.Exists(path) || schema.IfUserTableExists("b")) throw new Exception("Retained old file");
            config.AlternativeTablesLocations["b"] = "";
            Put(owner, "b", 72);
            if (Read("b") != 72 || schema.GetTablePathFromTableName("b") != "MEMORY") throw new Exception("Name not released");
            return;
        }
        if (Read("b") != 112) throw new Exception("Wrong recovered b");
        if (action == "read") return;
        Put(owner, "b", 92);
        try { schema.RenameTable("b", "elsewhere"); throw new Exception("Cross-directory rename succeeded"); }
        catch (DBreeze.Exceptions.DBreezeException) {}
        if (alternate) config.AlternativeTablesLocations["renamed"] = alt;
        schema.RenameTable("b", "renamed");
        if (Read("renamed") != 92 || schema.GetTablePathFromTableName("renamed") != path)
            throw new Exception("Bad rename");
        config.AlternativeTablesLocations = new();
        if (alternate) config.AlternativeTablesLocations["b"] = alt;
        schema.RenameTable("renamed", "b");
    }

    public static void Routes(string folder, bool remote, string action)
    {
        using var host = remote ? new RemoteTablesHandler(Path.Combine(folder, "server")) : null;
        var config = new DBreezeConfiguration {DBreezeDataFolderName=remote ? "db" : Path.Combine(folder,"db")};
        if (remote) {
            config.Storage = DBreezeConfiguration.eStorage.RemoteInstance;
            config.RICommunicator = new LocalRemote(host!);
        }
        if (action!="reject-cache") config.AlternativeTablesLocations["cache"]="";
        if (action!="reject-default") config.AlternativeTablesLocations["b"]=action switch {
            "reject-other" => Path.Combine(folder,"other"),
            "reject-memory" => "",
            _ => Path.Combine(folder,"зал-ß-ı-µ-ſ-簡-ƛ-ᾀ")
        };
        try {
            using var db = remote ? new DBreezeRemoteEngine(config) : new DBreezeEngine(config);
            using var tx=db.GetTransaction();
            if(action=="write"){
                tx.SynchronizeTables("a","b","cache");
                tx.Insert("a",1,7);
                tx.Insert("b",1,9);
                tx.Insert("cache",1,11);
                var hooks = typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
                hooks.GetField("Handler", BindingFlags.Static|BindingFlags.NonPublic)!
                    .SetValue(null,(Action<string>)(phase=>{if(phase=="journal.committed")Environment.Exit(86);}));
                tx.Commit();
                throw new InvalidDataException("Missed durable decision");
            }
            if(action!="read" || tx.Select<int,int>("a",1).Value!=7 ||
                tx.Select<int,int>("b",1).Value!=9 || tx.Count("cache")!=0)
                throw new InvalidDataException("Unexpected recovery outcome");
        } catch (DBreeze.Exceptions.DBreezeException e) when (action.StartsWith("reject-") && e.InnerException is InvalidDataException) {}
    }

    public static void Backup(string folder)
    {
        using var host = new RemoteTablesHandler(Path.Combine(folder, "server"));
        var config = new DBreezeConfiguration {
            Storage = DBreezeConfiguration.eStorage.RemoteInstance, RICommunicator = new Link(host),
            DBreezeDataFolderName = "db"
        };
        config.Backup.BackupFolderName = Path.Combine(folder, "archive");
        using var db = new DBreezeRemoteEngine(config);
        foreach (var (name, value) in new[] { ("source", 101), ("target", 202), ("trash", 303) })
        {
            using var tx = db.GetTransaction();
            tx.Insert(name, 1, value);
            tx.Commit();
        }
        db.Scheme.RenameTable("source", "target");
        db.Scheme.DeleteTable("trash");
    }

    public static void Verify(string folder)
    {
        using var db = new DBreezeEngine(folder);
        if (Rows(db) != "-,101" || db.Scheme.IfUserTableExists("trash"))
            throw new InvalidDataException("Unexpected remote schema after maintenance");
    }

    public static void Create(string folder, string stage)
    {
        using var db = new DBreezeEngine(folder);
        const string name = "orders";
        if (stage == "reject") {
            bool failed = false;
            using (var tx = db.GetTransaction()) {
                try { tx.Insert(name, 1, 93); }
                catch (Exception ex) when (ex.GetBaseException() is IOException) { failed = true; }
            }
            if (!failed || db.Scheme.IfUserTableExists(name))
                throw new InvalidDataException("A collision must consume the number without publishing a name");
            return;
        }
        if (stage == "retry") {
            if (db.Scheme.IfUserTableExists(name)) throw new InvalidDataException("Uncommitted name");
            using var tx = db.GetTransaction();
            tx.Insert(name, 1, 93);
            tx.Commit();
            return;
        }
        if (stage != "read") throw new ArgumentException(stage);
        using var read = db.GetTransaction();
        if (Path.GetFileName(db.Scheme.GetTablePathFromTableName(name)) != "10000002" ||
            read.Select<int, int>(name, 1).Value != 93)
            throw new InvalidDataException("Incorrect number or value after retry");
    }

    public static void Remote(string folder, string operation)
    {
        using var host = new RemoteTablesHandler(folder);
        var link = new Link(host);
        DBreezeRemoteEngine Open() => new(new DBreezeConfiguration {
            Storage = DBreezeConfiguration.eStorage.RemoteInstance, RICommunicator = link,
            DBreezeDataFolderName = "db"
        });
        var db = Open();
        var autoClose = typeof(Scheme).GetField("AutoCloseOpenTables", BindingFlags.Instance | BindingFlags.NonPublic);
        autoClose?.SetValue(db.Scheme, false);
        using (var tx = db.GetTransaction())
        {
            tx.SynchronizeTables("source", "target");
            tx.Insert("source", 1, 101);
            tx.Insert("target", 1, 202);
            tx.Commit();
        }
        if (operation.EndsWith("-cold"))
        {
            db.Dispose();
            db = Open();
            _ = db.Scheme;
        }
        string status = "ok";
        string live;
        using (db)
        {
            link.FailOn = operation switch {
                "delete-fail" or "rename-source" => "10000001",
                "rename-target" => "10000002",
                _ => null
            };
            link.Recording = true;
            try
            {
                if (operation.StartsWith("delete"))
                {
                    db.Scheme.DeleteTable("source");
                    db.Scheme.DeleteTable("source");
                }
                else db.Scheme.RenameTable("source", "target");
            }
            catch (Exception ex) when (ex.GetBaseException().Message == "Missing Close reply")
            {
                status = "close-error";
            }
            link.Recording = false;
            live = Rows(db);
        }
        string reopened;
        using (var second = Open()) reopened = Rows(second);
        var files = new List<int>();
        foreach (string name in new[] { "10000001", "10000002" })
        {
            int count = 0;
            foreach (string suffix in new[] { "", ".rol", ".rhp" })
            {
                string path = Path.Combine(folder, "db", name + suffix);
                if (!File.Exists(path)) continue;
                using var file = File.Open(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
                count++;
            }
            files.Add(count);
        }
        Console.WriteLine($"{operation} {status} {live} {reopened} {string.Join(',', files)} [{string.Join(',', link.Events)}]");
    }
}
