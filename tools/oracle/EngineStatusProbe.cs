using DBreeze;
using DBreeze.Exceptions;
using DBreeze.Storage;
using Config = DBreeze.DBreezeConfiguration;
using Mode = DBreeze.DBreezeConfiguration.eStorage;
using Lock = DBreeze.eTransactionTablesLockTypes;

static class EngineStatusProbe
{
    static int Bit(bool flag) => flag ? 1 : 0;
    static void Status(string label, DBreezeEngine engine) =>
        Console.WriteLine($"status {label} {Bit(engine.DBisOperable)} {Bit(engine.Disposed)} [{engine.DBisOperableReason}]");

    static void TransactionCalls(bool lazy)
    {
        using DBreezeEngine db=lazy?new DBreezeRemoteEngine(MemoryIsolation.Configuration()):new DBreezeEngine(MemoryIsolation.Configuration());
        string Error(Action action) {
            try{action();return "ok";}
            catch(DBreezeException e){return e.Message+"/"+Bit(e.InnerException!=null);}
            catch(Exception e){return e.GetType().Name;}
        }
        DBreeze.Transactions.Transaction Get()=>lazy?((DBreezeRemoteEngine)db).GetTransaction():db.GetTransaction();
        DBreeze.Transactions.Transaction Locked(int mode,string[] names)=>lazy?
            ((DBreezeRemoteEngine)db).GetTransaction((Lock)mode,names):db.GetTransaction((Lock)mode,names);
        string[][] masks=[null,[],[null],[""],["a"],["a","a","#"],["a*","b$"],["#"],["z",null],["#/x"],["users/*more"],["a#"],["*/test",null]];
        foreach(int mode in new[]{int.MinValue,-1,0,1,2,int.MaxValue}){
            for(int i=0;i<masks.Length;i++){
                string observed="-";
                var before=DateTime.UtcNow.Ticks;
                string result=Error(()=>{
                    using var tx=Locked(mode,masks[i]);
                    long now=DateTime.UtcNow.Ticks;
                    int id=tx.ManagedThreadId;
                    tx.CreatedUdt=tx.CreatedUdt>=before && tx.CreatedUdt<=now ? 9 : 0;
                    tx.ManagedThreadId=id;
                    string nested=Error(()=>Get().Dispose());
                    string again=Error(()=>Locked(mode,null).Dispose());
                    observed=$"{Bit(id==Environment.CurrentManagedThreadId)} {tx.CreatedUdt} {nested} {again}";
                });
                Console.WriteLine($"session {Bit(lazy)} {mode} {i} {result} {observed}");
            }
        }
        foreach(bool array in new[]{false,true})
        for(int state=0;state<6;state++)
        for(int i=0;i<masks.Length;i++){
            using var tx=Get();
            if(state>=1 && state<=3)tx.Insert("prior",1,1);
            if(state==2||state==4)tx.Commit();
            if(state==3)tx.Rollback();
            if(state==5)tx.SynchronizeTables("prior");
            string Call(string[] names)=>Error(()=>{
                if(array)tx.SynchronizeTables(names);
                else tx.SynchronizeTables((IList<string>)names);
            });
            string first=Call(masks[i]);
            string second=Call(new[]{"a"});
            Console.WriteLine($"reserve {Bit(lazy)} {Bit(array)} {state} {i} {first} {second}");
        }
        foreach(int mode in new[]{-1,1,2})
        foreach(int outer in new[]{2,4,5,7,8})
        foreach(int inner in new[]{2,4,7,8}){
            string result="-";
            string first=Error(()=>{
                using var tx=Locked(mode,masks[outer]);
                var peer=new Thread(()=>result=Error(()=>Locked(1,masks[inner]).Dispose())){IsBackground=true};
                peer.Start();
                if(!peer.Join(10000))throw new TimeoutException("session comparison");
            });
            if(first=="TimeoutException")throw new TimeoutException("session comparison");
            Console.WriteLine($"peer {Bit(lazy)} {mode} {outer} {inner} {(first=="ok"?result:first)}");
        }
    }

    static void CheckFailedCreation()
    {
        foreach(string variant in new[]{"file","location","locations"}){
            string folder=Path.Combine(MemoryIsolation.Folder,"ghost-"+variant);
            string file=folder+".data";
            File.WriteAllBytes(file,[99]);
            var c=new Config{DBreezeDataFolderName=folder};
#if DBREEZE_144
            // Invalid placement at startup is a different test. Here the
            // rules change on the shared config after a successful open.
            using(var db=new DBreezeEngine(c)){
                if(variant=="locations") c.AlternativeTablesLocations=null;
                else c.AlternativeTablesLocations["engine"]=variant=="file"?file:null;
                const bool published=false;
#else
            if(variant=="locations") c.AlternativeTablesLocations=null;
            else c.AlternativeTablesLocations["engine"]=variant=="file"?file:null;
            using(var db=new DBreezeEngine(c)){
                const bool published=true;
#endif
                using(var tx=db.GetTransaction()){
                    try{tx.Insert("engine",1,12);throw new InvalidDataException("Expected a route failure");}
                    catch(DBreezeException ex) when (ex.Message.Contains("@utengine") &&
                        ex.InnerException?.GetType().Name==(variant=="file"?"IOException":
#if DBREEZE_144
                            "ArgumentNullException")){}
#else
                            variant=="location"?"ArgumentNullException":"NullReferenceException")){}
#endif
                    try{tx.Rollback();throw new InvalidDataException("Expected a missing transaction");}
                    catch(DBreezeException e) when (e.Message=="Transaction doesn't exist anymore!"){}
                }
                if(db.Scheme.IfUserTableExists("engine")!=published || !db.DBisOperable || !File.ReadAllBytes(file).SequenceEqual(new byte[]{99}))
                    throw new InvalidDataException("Changed behavior on route failure");
            }
            using var next=new DBreezeEngine(folder);
            Console.WriteLine($"route {variant} {Bit(next.Scheme.IfUserTableExists("engine"))} {next.Scheme.GetUserTableNamesStartingWith("en").Count()}");
        }
    }
    static void ClrSettings()
    {
        using var remoteHandler=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(Path.Combine(MemoryIsolation.Folder,"srv"));
        var transport=new LocalRemote(remoteHandler);
        using var shared=new Config();
        shared.RICommunicator=transport;
        foreach(var n in Enumerable.Range(short.MinValue,65536).Concat(new[]{int.MinValue,int.MaxValue})){
            shared.Storage=(Mode)n;
            shared.TextSearchConfig.QuantityOfWordsInBlock=n;
            shared.TextSearchConfig.MinimalBlockReservInBytes=~n;
            shared.TextSearchConfig.MaximalWordSize=n;
            shared.VectorLayerConfig.Dense=n;
            Console.WriteLine($"fields {(int)shared.Storage} {shared.TextSearchConfig.QuantityOfWordsInBlock} {shared.TextSearchConfig.MinimalBlockReservInBytes} {shared.TextSearchConfig.MaximalWordSize} {shared.VectorLayerConfig.Dense} {Bit(ReferenceEquals(transport,shared.RICommunicator))}");
        }
        foreach(string path in new[]{null,""," ","\t","D:relative","tmp/../x","Москва/ä","\u0000"}){
            shared.DBreezeDataFolderName=path;
            foreach(var mode in new[]{Mode.MEMORY,Mode.DISK,Mode.RemoteInstance}) {
                shared.Storage=mode;
                var text=shared.DBreezeDataFolderName;
                Console.WriteLine($"folder {(int)shared.Storage} {(text==null?"-":Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(text)))}");
            }
        }
        foreach(bool useMemory in new[]{false,true}){
            string path=Path.Combine(MemoryIsolation.Folder,"changed-"+Bit(useMemory));
            var cfg=new Config();
            using var lazy=new DBreezeRemoteEngine(cfg);
            cfg.DBreezeDataFolderName=path;
            if(useMemory)cfg.Storage=Mode.MEMORY;
            using var tx=lazy.GetTransaction();
            tx.Insert("lazy",1,16);tx.Commit();
            Console.WriteLine($"changed {Bit(useMemory)} {Bit(File.Exists(Path.Combine(path,"_DBreezeSchema")))} {tx.Select<int,int>("lazy",1).Value}");
        }
        foreach(bool lazy in new[]{false,true})
        foreach(bool first in new[]{false,true}){
            var label=$"{Bit(lazy)}{Bit(first)}";
            string folder=Path.Combine(MemoryIsolation.Folder,"locations-"+label);
            var alt=Path.Combine(MemoryIsolation.Folder,"alt-"+label);
            var c=new Config{DBreezeDataFolderName=folder};
            c.AlternativeTablesLocations.Add(first?"item":"item*",first?"":alt);
            c.AlternativeTablesLocations.Add(first?"item*":"item",first?alt:"");
            using DBreezeEngine db=lazy?new DBreezeRemoteEngine(c):new DBreezeEngine(c);
            using(var tx=db.GetTransaction()){
                tx.SynchronizeTables("item","items","base");
                tx.Insert("item",7,81);
                tx.Insert("items",7,82);
                tx.Insert("base",7,83);
                tx.Commit();
            }
            foreach(string name in new[]{"item","items","base"}){
                string path=db.Scheme.GetTablePathFromTableName(name);
                var route=path=="MEMORY"?"memory":Path.GetDirectoryName(path)==alt?"alt":"main";
                Console.WriteLine($"placement {label} {name} {route} {Bit(File.Exists(path))}");
            }
        }
        string Code(Exception e) => e is DBreezeException ? e.Message+" "+Bit(e.InnerException!=null):e.GetType().Name;
        void Local(string label, Func<DBreezeEngine> open)
        {
            string phase="new";
            try {
                using var db=open();
                phase="ready";
                using var tx=db.GetTransaction();
                phase="tx";
                tx.Insert("engine",1,12);
                tx.Commit();
                phase="ok";
                Console.WriteLine($"init {label} {phase} {tx.Select<int,int>("engine",1).Value}");
            }catch(Exception e){Console.WriteLine($"init {label} {phase} {Code(e)}");}
        }
        Local("null",()=>new DBreezeEngine((Config)null));
        Local("null-string",()=>new DBreezeEngine((string)null));
        Local("null-remote",()=>new DBreezeRemoteEngine(null));
        foreach(bool lazy in new[]{false,true}){
            foreach(string label in new[]{"null-path","null-hint","missing","remote","memory","disk","vector","text","mode","negative","empty","space","hint"}){
                string key=label+"-"+Bit(lazy);
                Config c=MemoryIsolation.Configuration();
                c.DBreezeDataFolderName=Path.Combine(MemoryIsolation.Folder,key);
                switch(label){
                    case "null-path":c.Storage=Mode.DISK;c.DBreezeDataFolderName=null;break;
                    case "null-hint":c.DBreezeDataFolderName=null;break;
                    case "missing":c.Storage=Mode.RemoteInstance;c.DBreezeDataFolderName=key;break;
                    case "remote":c.Storage=Mode.RemoteInstance;c.DBreezeDataFolderName=key;c.RICommunicator=transport;break;
                    case "memory":c.RICommunicator=transport;break;
                    case "disk":c.Storage=Mode.DISK;c.RICommunicator=transport;break;
                    case "vector":c.VectorLayerConfig=null;break;
                    case "text":c.TextSearchConfig=null;break;
                    case "mode":c.Storage=(Mode)3;break;
                    case "negative":c.Storage=(Mode)(-1);break;
                    case "empty":c.Storage=Mode.DISK;c.DBreezeDataFolderName="";break;
                    case "space":c.Storage=Mode.DISK;c.DBreezeDataFolderName=" ";break;
                    case "hint":c.DBreezeDataFolderName="";break;
                }
                Local(key,()=>lazy?new DBreezeRemoteEngine(c):new DBreezeEngine(c));
            }
        }
    }

    static void Settings()
    {
        using var config = new Config();
        var text = new Config.TextSearchConfiguration();
        var vector = new Config.VectorlayerConfiguration();
        Console.WriteLine($"default {(int)config.Storage} [{config.DBreezeDataFolderName}] {Bit(config.NotifyAhead_WhenWriteTablePossibleDeadlock)} {config.AlternativeTablesLocations.Count} {Bit(config.RICommunicator == null)}");
        Console.WriteLine($"default {text.QuantityOfWordsInBlock} {text.MinimalBlockReservInBytes} {text.MaximalWordSize} {Bit(text.UseTextEncryptor)} {Bit(text.TextEncryptor == null)} {vector.Dense}");
        text.UseTextEncryptor = true;
        text.QuantityOfWordsInBlock = 7;
        config.TextSearchConfig = text;
        config.VectorLayerConfig = vector;
        using var other = new Config();
        Console.WriteLine($"settings {other.TextSearchConfig.QuantityOfWordsInBlock} {config.TextSearchConfig.QuantityOfWordsInBlock} {Bit(other.TextSearchConfig.UseTextEncryptor)} {Bit(config.TextSearchConfig.UseTextEncryptor)}");
        foreach (string path in new[] { "one", "table-Л", "α❄", "a b" })
        {
            config.DBreezeDataFolderName = path;
            foreach (var storage in new[] { Mode.MEMORY, Mode.DISK })
            {
                config.Storage = storage;
                config.NotifyAhead_WhenWriteTablePossibleDeadlock = storage == Mode.DISK;
                Console.WriteLine($"settings {(int)config.Storage} {Bit(config.DBreezeDataFolderName == path)} {Bit(config.NotifyAhead_WhenWriteTablePossibleDeadlock)}");
            }
        }
        foreach (var n in Enumerable.Range(short.MinValue, 65536).Concat(new[] { int.MinValue, int.MaxValue }))
        {
            config.VectorLayerConfig.Dense = n;
            Console.WriteLine($"dense {config.VectorLayerConfig.Dense} {other.VectorLayerConfig.Dense}");
        }
        using var first = config.Backup;
        Console.WriteLine($"backup [{first.BackupFolderName}] {first.IncrementalBackupFileIntervalMin}");
        first.IncrementalBackupFileIntervalMin = 6;
        config.Backup = null;
        Console.WriteLine($"backup {config.Backup.IncrementalBackupFileIntervalMin} {first.IncrementalBackupFileIntervalMin}");
        config.Backup = first;
        Console.WriteLine($"backup {config.Backup.IncrementalBackupFileIntervalMin}");
        foreach (uint value in Enumerable.Range(0, 65537).Select(i => (uint)i).Concat(new uint[] { int.MaxValue, 1u << 31, uint.MaxValue }))
        {
            first.IncrementalBackupFileIntervalMin = value;
            Console.WriteLine($"interval {value} {config.Backup.IncrementalBackupFileIntervalMin}");
        }
    }

    static void Reject(string name, Func<DBreezeEngine> open)
    {
        try
        {
            using var unexpected = open();
            throw new InvalidDataException($"Accepted invalid folder {name}");
        }
        catch (ArgumentException ex) { Console.WriteLine($"path {name} {ex.GetType().Name}"); }
        catch (DBreezeException ex) { Console.WriteLine($"path {name} {ex.Message} {Bit(ex.InnerException != null)}"); }
    }

    static void InvalidPaths()
    {
        Reject("empty", () => new DBreezeEngine(""));
        for (int i = 0; i <= char.MaxValue; i++)
            if (char.IsWhiteSpace((char)i))
                Reject(i.ToString(), () => new DBreezeEngine($" {(char)i}\t"));
        Reject("config", () => new DBreezeEngine(new Config()));
        const string file = "occupied";
        File.WriteAllText(file, "preserve");
        Reject("file", () => new DBreezeEngine(file));
        Reject("child", () => new DBreezeEngine(Path.Combine(file, "child")));
        using var failed = new DBreezeRemoteEngine(new Config { DBreezeDataFolderName = file });
        Status("pending", failed);
        Exception previous = null;
        for (int i = 0; i < 3; i++)
        {
            try
            {
                if (i == 0) _ = failed.Scheme;
                else if (i == 1) failed.GetTransaction().Dispose();
                else failed.GetTransaction(Lock.EXCLUSIVE, "table").Dispose();
                throw new InvalidDataException("Unexpected recovery");
            }
            catch (DBreezeException error)
            {
                previous ??= error;
                Console.WriteLine($"failure {i} {error.Message} {Bit(ReferenceEquals(previous, error))} {Bit(error.InnerException != null)}");
            }
            Status("failed", failed);
        }
        failed.Dispose();
        Status("disposed", failed);
        if (File.ReadAllText(file) != "preserve") throw new IOException("Folder probe changed the file");
    }

    static void Use(string name)
    {
        string path = Path.Combine(MemoryIsolation.Folder, name);
        var config = name.EndsWith("memory", StringComparison.Ordinal)
            ? MemoryIsolation.Configuration()
            : new Config { DBreezeDataFolderName = path };
        using var db = name switch
        {
            "string" => new DBreezeEngine(path),
            "lazy-disk" or "lazy-memory" => new DBreezeRemoteEngine(config),
            _ => new DBreezeEngine(config)
        };
        Status("start", db);
        bool lazy = db is DBreezeRemoteEngine;
        bool Exists() => File.Exists(Path.Combine(path, "_DBreezeSchema"));
        int Count() => new[] { "_DBreezeSchema", "_DBreezeResources", "_DBreezeTranJrnl", "_DBreezeTextIndexer" }
            .Count(f => File.Exists(Path.Combine(path, f)));
        int before = Bit(Exists());
        bool absent = lazy ? !((DBreezeRemoteEngine)db).Scheme.IfUserTableExists("t") : !db.Scheme.IfUserTableExists("t");
        Console.WriteLine($"open {name} {before} {Count()} {Bit(absent)}");
        using (var tx = lazy ? ((DBreezeRemoteEngine)db).GetTransaction() : db.GetTransaction())
        {
            tx.Insert("t", 7, 42);
            tx.Commit();
            tx.Insert("t", 7, -1);
            tx.Rollback();
        }
        db.Resources.Insert("resource", 17);
        foreach (var mode in new[] { Lock.EXCLUSIVE, Lock.SHARED })
        {
            using var reader = lazy ? ((DBreezeRemoteEngine)db).GetTransaction(mode, "t") : db.GetTransaction(mode, "t");
            Console.WriteLine($"read {name} {(int)mode} {reader.Select<int, int>("t", 7).Value} {db.Resources.Select<int>("resource")} {Bit(db.Scheme.IfUserTableExists("t"))}");
        }
        Status("open", db);
        db.Dispose();
        Status("closed", db);
        db.Dispose();
        Status("again", db);
    }

    static void ResourceFields(){
        foreach(bool disk in new[]{false,true})foreach(int final in new[]{0,1,2})foreach(bool explicitClose in new[]{false,true}){
            string id=$"{Bit(disk)}{final}{Bit(explicitClose)}";
            DBreezeEngine Open(string suffix){
                var cfg=MemoryIsolation.Configuration();
                if(disk){
                    cfg.Storage=Mode.DISK;
                    cfg.DBreezeDataFolderName=Path.Combine(MemoryIsolation.Folder,"binding-"+id+suffix);
                }
                return new DBreezeEngine(cfg);
            }
            using var donor=Open("other");
            using var engine=Open("own");
            var original=engine.Resources;
            original.Insert("marker",15);
            donor.Resources.Insert("marker",26);
            string Read(DBreezeResources resources){
                if(resources==null)return "-";
                try{return resources.Select<int>("marker").ToString();}
                catch(ObjectDisposedException){return "closed";}
            }
            void Show(string op)=>Console.WriteLine($"binding {id} {op} {Read(engine.Resources)} {Read(original)} {Read(donor.Resources)}");
            Show("initial");
            engine.Resources=null;
            Show("null");
            engine.Resources=donor.Resources;
            Show("redirect");
            engine.Resources.Insert("marker",37);
            Show("edit");
            engine.Resources=original;
            Show("restore");
            if(final==1)engine.Resources=null;
            if(final==2)engine.Resources=donor.Resources;
            Show("final");
            if(explicitClose)engine.Dispose();
            engine.Dispose();
            using(var tx=donor.GetTransaction()){
                tx.Insert("active",1,9);
                tx.Commit();
                Console.WriteLine($"binding {id} closed {Read(donor.Resources)} {tx.Select<int,int>("active",1).Value}");
            }
            original.Dispose();
        }
    }

    static void Notifications(){
        foreach(var mode in new[]{"memory","disk","lazy","remote"}){
            var cfg=MemoryIsolation.Configuration();
            cfg.DBreezeDataFolderName=Path.Combine(MemoryIsolation.Folder,"notifications-"+mode);
            using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(Path.Combine(MemoryIsolation.Folder,"notify-server-"+mode));
            if(mode=="disk")cfg.Storage=Mode.DISK;
            if(mode=="remote"){
                cfg.Storage=Mode.RemoteInstance;
                cfg.DBreezeDataFolderName="notify";
                cfg.RICommunicator=new LocalRemote(server);
            }
            using DBreezeEngine engine=mode is "lazy" or "remote"?new DBreezeRemoteEngine(cfg):new DBreezeEngine(cfg);
            if(engine is DBreezeRemoteEngine remote)using(remote.GetTransaction()){}
            var timeout=TimeSpan.FromSeconds(20);
            var events=new System.Collections.Concurrent.BlockingCollection<string>();
            var ready=new ManualResetEventSlim(false);
            var done=new ManualResetEventSlim(false);
            int caller=Environment.CurrentManagedThreadId;
            Action<string,object> Observer(int index)=>(name,error)=>{
                events.Add($"{index} {name} {Bit(error!=null)} {Bit(caller==Environment.CurrentManagedThreadId)}");
                if(index==1){
                    try{if(!ready.Wait(timeout))throw new TimeoutException();}
                    finally{done.Set();}
                }
                if(index==2)throw new ApplicationException("ignored callback");
            };
            var first=Observer(1);
            var second=Observer(2);
            Console.WriteLine($"notify {mode} default {Bit(engine.BackgroundTasksExternalNotifier==null)}");
            engine.BackgroundTasksExternalNotifier=first;
            string Next()=>events.TryTake(out string value,timeout)?value:throw new TimeoutException("background event");
            try{
                using(var tx=engine.GetTransaction()){
                    tx.TextInsert("work",[1],"","apple",true);
                    tx.Commit();
                    Console.WriteLine($"notify {mode} start {Bit(ReferenceEquals(engine.BackgroundTasksExternalNotifier,first))} {Next()}");
                    engine.BackgroundTasksExternalNotifier=second;
                }
                Console.WriteLine($"notify {mode} end {Bit(ReferenceEquals(engine.BackgroundTasksExternalNotifier,second))} {Next()} {Bit(done.IsSet)}");
            }finally{ready.Set();}
            if(!done.Wait(timeout))throw new TimeoutException("callback did not return");
            engine.BackgroundTasksExternalNotifier=null;
            using var reader=engine.GetTransaction();
            Console.WriteLine($"notify {mode} clear {Bit(engine.BackgroundTasksExternalNotifier==null)} {reader.TextSearch("work").BlockAnd("","apple").GetDocumentIDs().Count()}");
        }
    }

    static void OwnerField(bool lazy){
        using DBreezeEngine engine=lazy?new DBreezeRemoteEngine(MemoryIsolation.Configuration()):new DBreezeEngine(MemoryIsolation.Configuration());
        DBreeze.Transactions.Transaction Get()=>lazy?((DBreezeRemoteEngine)engine).GetTransaction():engine.GetTransaction();
        using(var setup=Get()){
            setup.Insert("active",1,11);
            setup.Commit();
        }
        using var release=new ManualResetEventSlim(false);
        using var ready=new ManualResetEventSlim(false);
        int peerId=0;
        var peer=new Thread(()=>{
            using var observer=Get();
            peerId=observer.ManagedThreadId;
            ready.Set();
            release.Wait(TimeSpan.FromSeconds(30));
        }){IsBackground=true};
        peer.Start();
        try{
            if(!ready.Wait(TimeSpan.FromSeconds(10)))throw new TimeoutException("peer");
            for(int choice=0;choice<5;choice++)foreach(bool draft in new[]{false,true})
            foreach(bool dirty in new[]{false,true})foreach(bool fresh in new[]{false,true}){
                using var tx=Get();
                var owner=tx.ManagedThreadId;
                if(draft)tx.Insert("active",1,23);
                tx.ReadVisibilityScopeModifier_GenerateNewTableForRead=fresh;
                tx.ReadVisibilityScopeModifier_DirtyRead=dirty;
                int changed=new[]{0,-1,int.MinValue,int.MaxValue,peerId}[choice];
                tx.ManagedThreadId=changed;
                try{
                    string prefix=$"owner {Bit(lazy)} {choice} {Bit(draft)}{Bit(dirty)}{Bit(fresh)}";
                    void Show(string name,Func<string> action){
                        string status;
                        try{status=action();}
                        catch(DBreezeException e){status=e.Message+"/"+Bit(e.InnerException!=null);}
                        catch(Exception e){status=e.GetType().Name;}
                        Console.WriteLine($"{prefix} {name} {status}");
                    }
                    Show("id",()=>Bit(tx.ManagedThreadId==changed&&changed!=owner).ToString());
                    Show("point",()=>tx.Select<int,int>("active",1).Value.ToString());
                    Show("scope",()=>tx.Select<int,int>("active",1,true).Value.ToString());
                    Show("count",()=>tx.Count("active").ToString());
                    Show("rows",()=>string.Join(",",tx.SelectForward<int,int>("active").Select(r=>r.Value)));
                    Show("empty",()=>Bit(tx.Select<int,int>("absent",1).Exists).ToString());
                    Show("write",()=>{tx.Insert("active",1,9);return "ok";});
                    Show("commit",()=>{tx.Commit();return "ok";});
                    Show("rollback",()=>{tx.Rollback();return "ok";});
                    Show("sync",()=>{tx.SynchronizeTables("active");return "ok";});
                    Show("null",()=>{tx.SynchronizeTables((string[])null);return "ok";});
                    tx.ManagedThreadId=owner;
                    Show("restored",()=>tx.Select<int,int>("active",1).Value.ToString());
                    Show("reserve",()=>{tx.SynchronizeTables("active");return "ok";});
                    tx.Rollback();
                }finally{tx.ManagedThreadId=owner;}
            }
        }finally{
            release.Set();
            if(!peer.Join(10000))throw new TimeoutException("peer exit");
        }
    }

    static void ReleasedOwner(){
        using var engine=new DBreezeEngine(MemoryIsolation.Configuration());
        using(var tx=engine.GetTransaction()){
            tx.ManagedThreadId=-1;
        }
        try{using var next=engine.GetTransaction();Console.WriteLine("released opened");}
        catch(DBreezeException e){Console.WriteLine($"released {e.Message}");}
    }
    sealed class Route(DBreeze.Storage.RemoteInstance.RemoteTablesHandler server): DBreeze.Storage.RemoteInstance.IRemoteInstanceCommunicator
    {
        readonly System.Collections.Concurrent.ConcurrentDictionary<ulong,string> names = new();
        public readonly ManualResetEventSlim Closed = new(false);
        public readonly SortedSet<string> Traffic = new(StringComparer.Ordinal);
        public byte[] Send(byte[] packet){
            var reply=server.ParseProtocol(packet);
            if(packet[1]==1){
                string name=Path.GetFileName(System.Text.Encoding.UTF8.GetString(packet,6,packet.Length-6).Replace('\\','/'));
                names[BitConverter.ToUInt64(reply,1)]=name;
                if(ulong.TryParse(name,out _))Traffic.Add("open"+name);
            }
            if(packet[1]==2 && names.TryRemove(BitConverter.ToUInt64(packet,2),out var closed) && ulong.TryParse(closed,out _))
                Closed.Set();
            if(packet[1] is 4 or 5 or 6){
                var name=names[BitConverter.ToUInt64(packet,2)];
                if(ulong.TryParse(name,out _)||name=="_DBreezeSchema")Traffic.Add("write"+name);
            }
            return reply;
        }
        public string Take(){
            string s=String.Join(",",Traffic);
            Traffic.Clear();
            return "["+s+"]";
        }
    }

    static void CommitCycles(){
        foreach(string mode in new[]{"memory","disk","mixed","remote"}){
            var cfg=MemoryIsolation.Configuration();
            cfg.DBreezeDataFolderName=Path.Combine(MemoryIsolation.Folder,"cycles-"+mode);
            if(mode is "disk" or "mixed")cfg.Storage=Mode.DISK;
            if(mode=="mixed")cfg.AlternativeTablesLocations["right*"]="";
            using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(Path.Combine(MemoryIsolation.Folder,"cycle-server"));
            if(mode=="remote"){
                cfg.Storage=Mode.RemoteInstance;
                cfg.DBreezeDataFolderName="cycles";
                cfg.RICommunicator=new LocalRemote(server);
            }
            using DBreezeEngine db=mode=="remote"?new DBreezeRemoteEngine(cfg):new DBreezeEngine(cfg);
            DBreeze.Transactions.Transaction Get()=>db is DBreezeRemoteEngine lazy?lazy.GetTransaction():db.GetTransaction();
            foreach(int width in new[]{1,2})
            foreach(bool queued in new[]{false,true})
            foreach(int mask in Enumerable.Range(0,8)){
                var label=$"{mode} {width} {Bit(queued)} {mask}";
                string id=$"{width}{Bit(queued)}{mask}";
                string[] names=width==1?["left"+id]:["left"+id,"right"+id];
                void State(DBreeze.Transactions.Transaction t,string phase){
                    foreach(var name in names){
                        string Read(int key,bool scope){
                            var row=t.Select<int,int>(name,key,scope);
                            return row.Exists?row.Value.ToString():"-";
                        }
                        Console.WriteLine($"cycles {label} {phase} {name} {t.Count(name)} {Read(1,false)} {Read(2,false)} {Read(1,true)} {Read(2,true)}");
                    }
                }
                using(var tx=Get()){
                    if(width>1)tx.SynchronizeTables(names);
                    tx.Commit();
                    tx.Rollback();
                    for(int i=0;i<3;i++){
                        foreach(var name in names){
                            int value=(name.StartsWith("left",StringComparison.Ordinal)?40:70)+i;
                            if(queued)tx.InsertRandomKeySorter(name,1,value);
                            else tx.Insert(name,1,value);
                            if(i==1){
                                if(queued)tx.RemoveRandomKeySorter(name,2);
                                else tx.RemoveKey(name,2);
                            }else{
                                if(queued)tx.InsertRandomKeySorter(name,2,value+20);
                                else tx.Insert(name,2,value+20);
                            }
                        }
                        State(tx,"draft"+i);
                        if((mask&(1<<i))!=0)tx.Commit();else tx.Rollback();
                        State(tx,"done"+i);
                        if(i==0)tx.Commit();else tx.Rollback();
                        State(tx,"empty"+i);
                    }
                    tx.Insert(names[0],1,99);
                }
                using var read=Get();
                State(read,"released");
            }
        }
    }

    // Each run uses a private working directory and a separate server root.
    static void RemoteShadow(){
        string folder="shadow-client";
        string serverPath=Path.Combine(MemoryIsolation.Folder,"shadow-server");
        string[] local=["10000001","10000001.rol","10000001.rhp"];
        string Local(string file)=>Path.Combine(MemoryIsolation.Folder,folder,file);
        string Remote(string file)=>Path.Combine(serverPath,folder,file);
        void Seed(){
            foreach(var name in local){
                if(!File.Exists(Local(name)))File.WriteAllText(Local(name),"keep");
            }
        }
        Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,folder));
        using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(serverPath);
        var config=new Config { Storage=Mode.RemoteInstance,DBreezeDataFolderName=folder,RICommunicator=new LocalRemote(server) };
        using var engine=new DBreezeRemoteEngine(config);
        void Report(string label){
            int unchanged=local.Count(name=>File.Exists(Local(name))&&File.ReadAllText(Local(name))=="keep");
            Console.WriteLine($"shadow {label} {unchanged} {Bit(File.Exists(Remote(local[0])))} {Bit(engine.Scheme.IfUserTableExists("orders"))}");
        }
        Seed();
        using(var tx=engine.GetTransaction()){
            tx.Insert("orders",1,7);
            tx.Commit();
        }
        Report("create");
        Seed();
        engine.Scheme.DeleteTable("orders");
        Report("delete");
        engine.Dispose();
        server.Dispose();
        Console.WriteLine($"shadow close {Bit(File.Exists(Remote(local[0])))}");
    }

    static void ModeBinding(){
        foreach(bool lazy in new[]{false,true})
        foreach(int start in Enumerable.Range(0,lazy?3:2)){
            string label=$"{Bit(lazy)}{start}";
            string folder="mode-root-"+label;
            string serverPath=Path.Combine(MemoryIsolation.Folder,"mode-server-"+label);
            Directory.CreateDirectory(folder);
            using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(serverPath);
            var config=new Config { Storage=(Mode)start,DBreezeDataFolderName=folder,RICommunicator=new LocalRemote(server) };
            using DBreezeEngine db=lazy?new DBreezeRemoteEngine(config):new DBreezeEngine(config);
            using var tx=lazy?((DBreezeRemoteEngine)db).GetTransaction():db.GetTransaction();
            string[] names=["m0","m1","m2","m3"];
            tx.SynchronizeTables(names);
            for(int i=0;i<4;i++){
                int mode=(i+start)%3;
#if DBREEZE_144
                try {
                    config.Storage=(Mode)mode;
                    if(mode!=start)throw new InvalidDataException("Changed storage");
                } catch(InvalidOperationException) when(mode!=start) {}
                try {
                    config.DBreezeDataFolderName="moved-"+label+"-"+i;
                    throw new InvalidDataException("Changed folder");
                } catch(InvalidOperationException) {}
                config.DBreezeDataFolderName=folder;
                if(config.Storage!=(Mode)start||config.DBreezeDataFolderName!=folder)
                    throw new InvalidDataException("Failed assignment changed placement");
#else
                config.Storage=(Mode)mode;
                config.DBreezeDataFolderName="moved-"+label+"-"+i;
#endif
                for(int j=0;j<=i;j++)tx.Insert(names[j],i,j+10*i);
                tx.Commit();
                for(int j=0;j<=i;j++){
                    var name=names[j];
                    string path=db.Scheme.GetTablePathFromTableName(name);
#if DBREEZE_144
                    string original=start==0?Path.GetFullPath(folder):folder;
#else
                    string original=folder;
#endif
                    string reported=Path.GetDirectoryName(path)==original?"original":"changed";
                    string file=(10000001+j).ToString();
                    string physical=File.Exists(Path.Combine(folder,file))?"disk":File.Exists(Path.Combine(serverPath,folder,file))?"remote":"memory";
                    Console.WriteLine($"mode-binding {label} {i} {j} {mode} {reported} {physical} {tx.Count(name)} {tx.Select<int,int>(name,i).Value}");
                }
            }
        }
    }

    static void WriteGuard(){
        static string Show(Action f){
            try{f();return "ok";}
            catch(Exception e){
                var message=e.Message.Split('\r','\n')[0];
                return e.GetType().Name+"|"+message+"|"+e.InnerException?.Message;
            }
        }
        foreach(bool lazy in new[]{false,true})
        foreach(bool start in new[]{false,true})
        foreach(bool notify in new[]{false,true})
        foreach(bool reserve in new[]{false,true})
        foreach(int finish in Enumerable.Range(0,3)){
            var config=MemoryIsolation.Configuration();
            config.NotifyAhead_WhenWriteTablePossibleDeadlock=start;
            using DBreezeEngine db=lazy?new DBreezeRemoteEngine(config):new DBreezeEngine(config);
            DBreeze.Transactions.Transaction Get()=>lazy?((DBreezeRemoteEngine)db).GetTransaction():db.GetTransaction();
            string label=$"{Bit(lazy)}{Bit(start)}{Bit(notify)}{Bit(reserve)}{finish}";
            using(var tx=Get()){
                if(reserve)tx.SynchronizeTables("first");
                tx.Insert("first",1,12);
                if(finish==1)tx.Commit();
                if(finish==2)tx.Rollback();
                config.NotifyAhead_WhenWriteTablePossibleDeadlock=notify;
                Console.WriteLine($"write-guard {label} insert {Show(()=>tx.Insert("next",1,14))}");
                Console.WriteLine($"write-guard {label} commit {Show(tx.Commit)}");
                Console.WriteLine($"write-guard {label} rollback {Show(tx.Rollback)}");
            }
            using var check=Get();
            Console.WriteLine($"write-guard {label} rows {check.Count("first")} {check.Count("next")}");
        }
    }

    static void MixedRoutes(){
        foreach(bool late in new[]{false,true}){
            string label=Bit(late).ToString();
            string folder="mixed-"+label;
            string serverPath=Path.Combine(MemoryIsolation.Folder,"mixed-server-"+label);
            string alt=Path.Combine(MemoryIsolation.Folder,"mixed-alt-"+label);
            using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(serverPath);
            var transport=new LocalRemote(server);
            string[] names=["base","cached","local"];
            for(int phase=0;phase<2;phase++){
                var c=new Config{Storage=Mode.RemoteInstance, DBreezeDataFolderName=folder,RICommunicator=transport};
                using var db=new DBreezeRemoteEngine(c);
                if(late)using(db.GetTransaction()){}
                c.AlternativeTablesLocations.Add("cached","");
                c.AlternativeTablesLocations.Add("local",alt);
                using var tx=db.GetTransaction();
                void Observe(string op){
                    for(int i=0;i<names.Length;i++){
                        string name=names[i];
                        string file=(10000001+i).ToString();
                        var row=tx.Select<int,int>(name,1);
                        string path=db.Scheme.GetTablePathFromTableName(name);
                        string route=path=="MEMORY"?"memory":Path.GetDirectoryName(path)==alt?"alt":"remote";
                        Console.WriteLine($"mixed-route {label} {phase} {op} {name} {route} {Bit(File.Exists(Path.Combine(alt,file)))} {Bit(File.Exists(Path.Combine(serverPath,folder,file)))} {tx.Count(name)} {Bit(row.Exists)} {row.Value}");
                    }
                }
                if(phase==0){
                    tx.SynchronizeTables(names);
                    foreach(var name in names)tx.Insert(name,1,7);
                    tx.Commit();
                    Observe("commit");
                    foreach(var name in names)tx.Insert(name,1,9);
                    tx.Rollback();
                    Observe("rollback");
                }else{
                    Observe("reopen");
                }
            }
        }
    }

    static void PlacementBinding(){
        foreach(bool lazy in new[]{false,true})
        foreach(bool memory in new[]{false,true}){
            string label=$"{Bit(lazy)}{Bit(memory)}";
            string folder=Path.Combine(MemoryIsolation.Folder,"locations-binding-"+label);
            string alt=folder+"-alternate";
            string second=folder+"-other";
            var c=new Config{DBreezeDataFolderName=folder,Storage=memory?Mode.MEMORY:Mode.DISK};
#if DBREEZE_144
            if(memory)c.Backup=new DBreeze.Storage.Backup(folder+"-backup");
#endif
            string[] names=["data-a","data-b","data-c","data-d","data-e"];
            using DBreezeEngine db=lazy?new DBreezeRemoteEngine(c):new DBreezeEngine(c);
            using var tx=lazy?((DBreezeRemoteEngine)db).GetTransaction():db.GetTransaction();
            for(int i=0;i<names.Length;i++){
                if(i==1)c.AlternativeTablesLocations.Add("data-*",alt);
                if(i==2)c.AlternativeTablesLocations=new(){{"other",null},{"data-c",""},{"data-*",second}};
                if(i==3)c.AlternativeTablesLocations["data-*"]=alt;
                if(i==4)c.AlternativeTablesLocations.Clear();
                if(i==0)tx.SynchronizeTables(names);
                for(int j=0;j<=i;j++)tx.Insert(names[j],i,j+10*i);
                tx.Commit();
                for(int j=0;j<=i;j++){
                    var name=names[j];
                    string path=db.Scheme.GetTablePathFromTableName(name);
                    string reported=path=="MEMORY"?"memory":Path.GetDirectoryName(path)==alt?"alt":
                        Path.GetDirectoryName(path)==second?"second":"main";
                    string file=(10000001+j).ToString();
                    string physical=File.Exists(Path.Combine(alt,file))?"alt":
                        File.Exists(Path.Combine(second,file))?"second":File.Exists(Path.Combine(folder,file))?"main":"memory";
                    Console.WriteLine($"location-binding {label} {i} {j} {reported} {physical} {tx.Count(name)} {tx.Select<int,int>(name,i).Value}");
                }
            }
        }
    }

    static void RemoteBinding(){
        using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(Path.Combine(MemoryIsolation.Folder,"channel"));
        Route a=new(server), b=new(server);
        var config=new Config { Storage=Mode.RemoteInstance, DBreezeDataFolderName="routes", RICommunicator=b };
        using var engine=new DBreezeRemoteEngine(config);
        config.RICommunicator=a;
        using(engine.GetTransaction()){}
        a.Take();
        b.Take();
        // Keep the table in use across commits. A disposed transaction may
        // cause the next operation to choose a different communicator.
        using(var tx=engine.GetTransaction()){
            tx.SynchronizeTables("r0","r1","r3","r7");
            for(int i=0;i<9;i++){
                config.RICommunicator=i%3==0?b:i%3==1?a:null;
                string table="r"+(i is 2 or 4 or 6?0:i is 5 or 8?1:i);
                if(i==2)Thread.Sleep(400);
                tx.Insert(table,i,i+62);
                tx.Commit();
                Console.WriteLine($"remote-binding {i} {table} {tx.Select<int,int>(table,i).Value} {tx.Count(table)} {a.Take()} {b.Take()}");
            }
            for(int i=0;i<2;++i){
                config.RICommunicator=i==0?a:b;
                tx.RemoveAllKeys("r"+i,true);
                tx.Insert("r"+i,1,7);
                tx.Commit();
                Console.WriteLine($"remote-binding recreate {i} {tx.Count("r"+i)} {a.Take()} {b.Take()}");
            }
        }
        config.RICommunicator=null;
        try {using var bad=engine.GetTransaction();bad.Insert("missing",1,1);throw new InvalidDataException();}
        catch(DBreezeException e){
#if DBREEZE_144
            if(e.InnerException is not InvalidOperationException)throw;
#else
            if(e.InnerException?.GetType()!=typeof(Exception))throw;
#endif
            Console.WriteLine($"remote-binding missing {e.Message} {Bit(e.InnerException!=null)} {Bit(engine.DBisOperable)}");
            Console.WriteLine($"channel-name {Bit(engine.Scheme.IfUserTableExists("missing"))}");
        }
    }

    static void RemoteIdle(){
        using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(Path.Combine(MemoryIsolation.Folder,"channel-idle"));
        Route a=new(server), b=new(server);
        var config=new Config { Storage=Mode.RemoteInstance, DBreezeDataFolderName="idle", RICommunicator=a };
        using var engine=new DBreezeRemoteEngine(config);
        for(int i=0;i<3;i++){
#if DBREEZE_144
            Route current=a;
#else
            Route current=i==1?b:a;
#endif
            current.Closed.Reset();
            config.RICommunicator=current;
            using(var tx=engine.GetTransaction()){
                if(i==1)config.RICommunicator=b;
                tx.Insert("r0",i,i+40);
                tx.Commit();
                Console.WriteLine($"remote-idle {i} {tx.Select<int,int>("r0",0).Value} {tx.Count("r0")} {a.Take()} {b.Take()}");
            }
            if(!current.Closed.Wait(10000))throw new TimeoutException("Remote table did not close");
            config.RICommunicator=null;
            try {using var bad=engine.GetTransaction();bad.Insert("r0",10,10);throw new InvalidDataException();}
            catch(DBreezeException e){
#if DBREEZE_144
                if(e.InnerException is not InvalidOperationException)throw;
#else
                if(e.InnerException?.GetType()!=typeof(Exception))throw;
#endif
                Console.WriteLine($"remote-idle missing {i} {e.Message} {Bit(engine.DBisOperable)} {Bit(engine.Scheme.IfUserTableExists("r0"))}");
            }
        }
    }

    static void RemoteFixed(){
        using var server=new DBreeze.Storage.RemoteInstance.RemoteTablesHandler(Path.Combine(MemoryIsolation.Folder,"channel-fixed"));
        Route a=new(server);
        var config=new Config { Storage=Mode.RemoteInstance, DBreezeDataFolderName="fixed", RICommunicator=a };
        config.AlternativeTablesLocations.Add("ram","");
        config.AlternativeTablesLocations.Add("client",Path.Combine(MemoryIsolation.Folder,"channel-client"));
        using var engine=new DBreezeRemoteEngine(config);
        for(int i=0;i<4;i++){
            a.Closed.Reset();
            using(var tx=engine.GetTransaction()){
                tx.SynchronizeTables("r","ram","client");
                tx.Insert("r",i,i+40);
                tx.Insert("ram",i,i+50);
                tx.Insert("client",i,i+60);
                if(i==1)tx.Rollback();
                else tx.Commit();
                Console.WriteLine($"remote-fixed {i} {tx.Select<int,int>("r",0).Value} {tx.Count("r")} {tx.Count("ram")} {tx.Count("client")} {a.Take()}");
            }
            if(!a.Closed.Wait(10000))throw new TimeoutException("Mixed remote table did not close");
        }
    }

    // The exported Dense setting belongs to the old VectorLayer. The
    // HNSW implementation in the .NET 8 binary has its own parameters.
    static void DenseBinding(){
        int?[] choices=[null,int.MinValue,-1,0,1,1000,int.MaxValue];
        foreach(bool lazy in new[]{false,true}){
            for(int i=0;i<choices.Length;i++){
                using var cfg=MemoryIsolation.Configuration();
                Config.VectorlayerConfiguration Setting(int n)=>choices[n] is int value?
                    new Config.VectorlayerConfiguration{Dense=value}:null;
                cfg.VectorLayerConfig=Setting(i);
                using DBreezeEngine engine=lazy?new DBreezeRemoteEngine(cfg):new DBreezeEngine(cfg);
                for(int phase=0;phase<3;phase++){
                    if(phase==1)cfg.VectorLayerConfig=Setting((i+1)%choices.Length);
                    if(phase==2)cfg.VectorLayerConfig=Setting((i+2)%choices.Length);
                    foreach(bool single in new[]{false,true}){
                        string name=single?"single":"double";
                        string prefix=$"dense-binding {Bit(lazy)} {i} {phase} {Bit(single)}";
                        var f=new DBreeze.Transactions.Transaction.VectorTableParameters<float[]>{QuantityOfLogicalProcessorToCompute=1};
                        var d=new DBreeze.Transactions.Transaction.VectorTableParameters<double[]>{QuantityOfLogicalProcessorToCompute=1};
                        if(phase<2){
                            using var tx=engine.GetTransaction();
                            if(single)tx.VectorsInsert(name,new List<(long,float[])>{(phase+1,phase==0?[1f,0f]:[0f,1f])},f);
                            else tx.VectorsInsert(name,new List<(long,double[])>{(phase+1,phase==0?[1d,0d]:[0d,1d])},d);
                            tx.Commit();
                        }
                        using var read=engine.GetTransaction();
                        long count=single?read.VectorsCount<float[]>(name,f):read.VectorsCount<double[]>(name,d);
                        var ids=single?read.VectorsSearchSimilar(name,[1f,0f],8,f).Select(x=>x.externalId):
                            read.VectorsSearchSimilar(name,[1d,0d],8,d).Select(x=>x.externalId);
                        Console.WriteLine($"{prefix} {cfg.VectorLayerConfig?.Dense} {count} [{string.Join(",",ids)}]");
                    }
                }
            }
        }
    }

    static void TextBinding(){
        static string Show(Func<string> read){
            try{return read();}catch(Exception e){return e.GetType().Name;}
        }
        static string Call(Action f)=>Show(()=>{f();return "ok";});
        static Config.TextSearchConfiguration Settings(int width,bool encrypted)=>new(){
            MaximalWordSize=width,QuantityOfWordsInBlock=4,MinimalBlockReservInBytes=128,
            UseTextEncryptor=encrypted,
            TextEncryptor=new DBreeze.TextSearch.WabiStreamCrypto(new byte[16],new byte[16])
        };
        foreach(bool lazy in new[]{false,true}){
            for(int start=0;start<3;start++){
                using var cfg=MemoryIsolation.Configuration();
                cfg.TextSearchConfig=start==0?null:Settings(5,start==2);
                using DBreezeEngine engine=lazy?new DBreezeRemoteEngine(cfg):new DBreezeEngine(cfg);
                for(int phase=0;phase<5;phase++){
                    if(phase==1)cfg.TextSearchConfig=Settings(4,false);
                    if(phase==2)cfg.TextSearchConfig.MaximalWordSize=8;
                    if(phase==3)cfg.TextSearchConfig=Settings(6,true);
                    if(phase==4)cfg.TextSearchConfig=null;
                    string tag=$"text-binding {Bit(lazy)} {start} {phase}";
                    void ShowResult(string key,string value)=>Console.WriteLine($"{tag} {key} {value}");
                    string table=$"words{phase}";
                    using(var tx=engine.GetTransaction()){
                        ShowResult("null-key",Call(()=>tx.TextInsert(table,null,"alpha")));
                        ShowResult("empty-append",Call(()=>tx.TextAppend(table,[1])));
                        ShowResult("empty-remove",Call(()=>tx.TextRemove(table,[1],"")));
                        ShowResult("insert",Call(()=>tx.TextInsert(table,[1],"abcdefghijk","red")));
                        if(cfg.TextSearchConfig==null){
                            ShowResult("append",Call(()=>tx.TextAppend(table,[1],"alpha")));
                            ShowResult("remove",Call(()=>tx.TextRemove(table,[1],"alpha")));
                            ShowResult("clear",Call(()=>tx.TextRemoveAll(table,[1])));
                            ShowResult("migrate",Call(()=>tx.Support_Migration_EncryptTextSearchTable("words2","target")));
                        }
                        ShowResult("finish",Call(tx.Commit));
                    }
                    using var read=engine.GetTransaction();
                    ShowResult("table",Bit(engine.Scheme.IfUserTableExists(table)).ToString());
                    ShowResult("marker",read.Select<byte,int>(table,14).Value.ToString());
                    for(int j=0;j<=phase;j++){
                        string n="words"+j;
                        ShowResult("get"+j,Show(()=>string.Join(",",read.TextGetDocumentsSearchables(n,new HashSet<byte[]>{new byte[]{1}}).Values.SelectMany(v=>v).Order(StringComparer.Ordinal))));
                        ShowResult("query"+j,Show(()=>read.TextSearch(n).BlockAnd("","red").GetDocumentIDs().Count().ToString()));
                    }
                }
            }
        }
    }

    public static void Run(bool bindingOnly=false)
    {
        string saved = Environment.CurrentDirectory;
        try
        {
            Environment.CurrentDirectory = MemoryIsolation.Folder;
            if(bindingOnly){
                ModeBinding();
                PlacementBinding();
                RemoteBinding();
                RemoteIdle();
                RemoteFixed();
                return;
            }
            CheckFailedCreation();
            ReleasedOwner();
            OwnerField(false);
            OwnerField(true);
            ResourceFields();
            Notifications();
            TextBinding();
            RemoteShadow();
            CommitCycles();
            ModeBinding();
            WriteGuard();
            MixedRoutes();
            PlacementBinding();
            RemoteBinding();
            RemoteIdle();
            RemoteFixed();
            DenseBinding();
            ClrSettings();
            TransactionCalls(false);
            TransactionCalls(true);
            Settings();
            InvalidPaths();
            using var unopened = new DBreezeRemoteEngine(MemoryIsolation.Configuration());
            unopened.Dispose();
            Status("unopened", unopened);
            foreach (var n in new[] { "memory", "disk", "string", "lazy-memory", "lazy-disk" }) Use(n);
        }
        finally { Environment.CurrentDirectory = saved; }
    }
}
