using DBreeze;
using DBreeze.DataStructures;
using System.Globalization;
using DBreeze.TextSearch;
using DBreeze.Transactions;
static class SearchProbe {
    // Sequential layout probes compare the state after the writer closes.
    // Keep the worker outside ReadNextBatch until Dispose has finished.
    // Enqueue and StartDefferedIndexing use this same reentrant monitor.
    // Never use this gate in live, competing-writer or crash scenarios.
    sealed class QueueGate(object monitor):IDisposable {
        public void Dispose()=>Monitor.Exit(monitor);
    }
    internal static IDisposable SequentialWrite(DBreezeEngine db,bool deferred){
        if(!deferred)return null;
        const System.Reflection.BindingFlags f=System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Instance;
        var index=typeof(DBreezeEngine).GetField("DeferredIndexer",f)!.GetValue(db)!;
        var monitor=index.GetType().GetField("_sync",f)!.GetValue(index)!;
        var gate=new QueueGate(monitor);
        Monitor.Enter(monitor);
        return gate;
    }
    // Queue the successor while the first owner is active. Only the historical
    // probe freezes cleanup after removal from the coordinator.
    public static void WriteHandoff(bool disk=false){
        string id=Guid.NewGuid().ToString("N");
        foreach(string mode in new[]{"main","nested","remove"})
        foreach(bool overlap in new[]{false,true}){
            var cfg=disk?DiskConfig(id,mode,overlap,false):MemoryIsolation.Configuration();
            bool reserved;
            using(var db=new DBreezeEngine(cfg)){
                reserved=RunHandoff(db,mode,overlap);
                if(!disk)ReadPair(db,mode,overlap,reserved,false);
            }
            if(disk){
                using var reopened=new DBreezeEngine(DiskConfig(id,mode,overlap,false));
                ReadPair(reopened,mode,overlap,reserved,false);
            }
        }
        if(disk)Console.WriteLine($"directory={id}");
    }
    static DBreezeConfiguration DiskConfig(string id,string mode,bool overlap,bool rust){
        string dir=Guid.ParseExact(id,"N").ToString("N");
        string source=rust?"rust":"net";
        string path=Path.GetFullPath(Path.Combine(".artifacts","handoff",dir,$"{source}-{mode}-{(overlap?1:0)}"));
        if(rust && !Directory.Exists(path))throw new DirectoryNotFoundException();
        return new DBreezeConfiguration {DBreezeDataFolderName=path};
    }
    public static void ReadHandoff(string id){
        foreach(string mode in new[]{"main","nested","remove"})
        foreach(bool overlap in new[]{false,true}){
            var config=DiskConfig(id,mode,overlap,true);
            using var db=new DBreezeEngine(config);
            ReadPair(db,mode,overlap,false,true);
        }
    }
    static void ReadPair(DBreezeEngine db,string mode,bool overlap,bool reserved,bool rust){
        using var read=db.GetTransaction();
        int? Value(int key){
            var row=mode=="main"?read.Select<int,int>("handoff",key)
                :read.SelectTable<byte>("handoff",3,0).Select<int,int>(key);
            return row.Exists?row.Value:null;
        }
        int? one=Value(1), two=Value(2);
        Console.WriteLine($"mode={mode} overlap={overlap} reserved={reserved} first={one.HasValue} second={two.HasValue}");
        if((rust || ReferenceIdentity.HasV1Fixes) && (one!=(mode=="remove"?null:(int?)11) || two!=22))
            throw new InvalidDataException("Writer handoff lost a committed update");
    }
    static bool RunHandoff(DBreezeEngine db,string mode,bool overlap){
        const System.Reflection.BindingFlags f=System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Instance;
        const string table="handoff";
        var limit=TimeSpan.FromSeconds(30);
        static object Field(object obj,string name)=>obj.GetType().GetField(name,f)!.GetValue(obj)!;
        using var release=new ManualResetEventSlim();
        using var opened=new ManualResetEventSlim();
        var ready=new TaskCompletionSource<Transaction>();
        var first=Task.Factory.StartNew(()=>{
            using var tx=db.GetTransaction();
            if(mode=="main")tx.Insert<int,int>(table,1,11);
            else tx.InsertTable<byte>(table,3,0).Insert<int,int>(1,11);
            tx.Commit();
            ready.SetResult(tx);
            if(!release.Wait(limit)) throw new TimeoutException("release");
        },TaskCreationOptions.LongRunning);
        var prior=ready.Task.WaitAsync(limit).GetAwaiter().GetResult();
        object unit=Field(prior,"_transactionUnit");
        object coordinator=Field(unit,"_transactionsCoordinator");
        var next=new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
        bool reserved=false;
        Task successor=null;
        void Write(){
            using var tx=db.GetTransaction();
            next.SetResult(tx.ManagedThreadId);
            tx.SynchronizeTables(table);
            var child=mode=="main"?null:tx.InsertTable<byte>(table,3,0);
            if(child==null)tx.Insert<int,int>(table,2,22);
            else child.Insert<int,int>(2,22);
            opened.Set();
            first.WaitAsync(limit).GetAwaiter().GetResult();
            if(mode=="remove"){
                try{child.RemoveKey<int>(1); Console.WriteLine($"mode={mode} overlap={overlap} removal=ok");}
                catch(DBreeze.Exceptions.DBreezeException e){Console.WriteLine($"mode={mode} overlap={overlap} removal={e.Message}");}
            }
            tx.Commit();
            Console.WriteLine($"mode={mode} overlap={overlap} commit=ok");
        }
        if(overlap && ReferenceIdentity.HasV1Fixes){
            // Wait for the actual reservation attempt rather than a scheduler delay.
            var sync=Field(coordinator,"_sync_dl");
            var waiters=(System.Collections.IDictionary)Field(coordinator,"_writeWaiters");
            successor=Task.Factory.StartNew(Write,TaskCreationOptions.LongRunning);
            try{
                int thread=next.Task.WaitAsync(limit).GetAwaiter().GetResult();
                bool Queued(){
                    if(!Monitor.TryEnter(sync))return false;
                    try{return waiters.Contains(thread) || opened.IsSet || successor.IsCompleted;}
                    finally{Monitor.Exit(sync);}
                }
                if(!SpinWait.SpinUntil(Queued,limit))throw new TimeoutException("queue");
                reserved=opened.IsSet;
            }finally{release.Set();}
        }else if(overlap){
            var get=coordinator.GetType().GetMethod("GetTransactionUnit",f)!;
            var gate=(DBreeze.Utils.DbReaderWriterLock)Field(unit,"_sync_transactionWriteTables");
            int id=prior.ManagedThreadId;
            gate.EnterWriteLock();
            try{
                release.Set();
                if(!SpinWait.SpinUntil(()=>get.Invoke(coordinator,[id])==null,limit))
                    throw new TimeoutException("unregister");
                successor=Task.Factory.StartNew(Write,TaskCreationOptions.LongRunning);
                reserved=opened.Wait(TimeSpan.FromSeconds(8));
            }finally{gate.ExitWriteLock();}
        }else{
            release.Set();
            first.WaitAsync(limit).GetAwaiter().GetResult();
            successor=Task.Factory.StartNew(Write,TaskCreationOptions.LongRunning);
        }
        successor.WaitAsync(limit).GetAwaiter().GetResult();
        return reserved;
    }
    public static void Observations(){
        using var db=new DBreezeEngine(MemoryIsolation.Configuration());
        using var t=db.GetTransaction();
        foreach(byte n in new byte[]{50,90,60}) t.TextInsert("s",[n],"","all");
        t.Commit();
        void Dump(byte? first,byte? last,bool desc){
            var s=t.TextSearch("s");
            s.Descending=desc;
            if(first!=null)s.ExternalDocumentIdStart=[first.Value];
            if(last!=null)s.ExternalDocumentIdStop=[last.Value];
            Console.WriteLine($"{first}..{last} desc={desc} => {string.Join(",",s.BlockAnd("","all").GetDocumentIDs().Select(k=>k[0]))}");
        }
        Dump(null,null,false);Dump(50,null,false);Dump(50,90,false);Dump(50,60,false);Dump(60,90,false);Dump(90,50,true);
        t.TextInsert("s",[50],"","first");
        t.TextAppend("s",[50],"","second");
        t.Commit();
        foreach(var q in new[]{"all","first","second"}) Console.WriteLine($"{q} => {string.Join(",",t.TextSearch("s").BlockAnd("",q).GetDocumentIDs().Select(k=>k[0]))}");
    }

    static readonly byte[] Key=Enumerable.Range(0,32).Select(i=>(byte)i).ToArray();
    static readonly byte[] IV=Enumerable.Repeat((byte)255,16).ToArray();
    static byte[] Id(int n)=>[(byte)n];
    static void Dump(Transaction tx,string tag,string t="words"){
        void Q(string label, Func<TextSearchTable,SBlock> block,bool desc=true,int? first=null,int? last=null,int limit=1000){
            var table=label=="and-list" ? new TextSearchTable(tx,t) : tx.TextSearch(t);
            table.Descending=desc;
            table.NoisyQuantity=limit;
            table.ExternalDocumentIdStart=first is int a?Id(a):null;
            table.ExternalDocumentIdStop=last is int b?Id(b):null;
            var ids=string.Join(",",block(table).GetDocumentIDs().Select(v=>Convert.ToHexString(v)));
            Console.WriteLine($"{tag} {label} {ids} {(table.SearchCriteriaIsNoisy?1:0)}");
        }
        Q("all",s=>s.BlockAnd("","all"));
        Q("ascending",s=>s.BlockAnd("","all"),false);
        Q("contains",s=>s.BlockAnd("pha"));
        Q("substring",s=>s.BlockAnd("pha","red"));
        Q("partial",s=>s.BlockOr("pha","red"));
        Q("long",s=>s.BlockOr("abc cde fgh",""));
        Q("unicode",s=>s.BlockAnd("оро",""));
        Q("missing",s=>s.BlockAnd("missing","red"));
        Q("short",s=>s.BlockAnd("pa","red"));
        Q("same",s=>s.BlockAnd("alp","alp"));
        Q("list",s=>s.BlockOr(new[]{"alp","A","two words"},new[]{"RED"}));
        Q("and",s=>s.BlockAnd("pha").And("","red"));
        Q("or",s=>s.BlockAnd("pha").Or(new BlockOr("","red")));
        Q("xor",s=>s.BlockAnd("pha").Xor(s.BlockAnd("","red")));
        Q("exclude",s=>s.BlockAnd("pha").Exclude("","red"));
        Q("chain",s=>s.BlockAnd("pha").Or("","red").And(s.Block("","blue").Or("","red")).Exclude(new BlockAnd("","green")));
        Q("empty",s=>s.BlockAnd("x").And("","red"));
        Q("ignore",s=>s.BlockAnd("x","",true).And("","red"));
        Q("rhs",s=>s.BlockAnd("","red").And("x","",true,true));
        foreach(int n in new[]{-1,0,1,2,3,100})Q("limit"+n,s=>s.BlockAnd("alp"),limit:n);
        Q("and-list",s=>s.BlockAnd(new[]{"alp","A","two words"},new[]{"RED"}));
        Q("xor-string",s=>s.BlockAnd("pha").Xor("","red"));
        Q("xor-mixed",s=>s.BlockAnd("","blue").Xor("pha","red",false));
        Q("xor-ignore",s=>s.BlockAnd("","blue").Xor("x","",true,true));
        foreach(var f in new int?[]{null,0,11,20,50,90,120})
        foreach(var l in new int?[]{null,1,20,45,95,120})
        foreach(bool desc in new[]{true,false})Q($"range{f}-{l}-{(desc?1:0)}",s=>s.BlockAnd("","all"),desc,f,l);
        foreach(var r in tx.SelectTable<byte>(t,2,0).SelectForward<int,byte[]>())
            Console.WriteLine($"{tag} id {r.Key} {Convert.ToHexString(r.Value)}");
        var words=tx.TextGetDocumentsSearchables(t,new HashSet<byte[]>{Id(10),Id(20),Id(30),Id(40),Id(50),Id(90)});
        foreach(var row in words.OrderBy(r=>r.Key[0]))
            Console.WriteLine($"{tag} words {row.Key[0]} {string.Join(",",row.Value.OrderBy(s=>s,StringComparer.Ordinal))}");
    }
    internal static void WaitForIndex(DBreezeEngine db,Task<Exception> failure,string tag){
        try{WaitForIndex(db);}
        catch(Exception error) when(error is InvalidDataException or TimeoutException){
            // The notifier runs asynchronously after the worker catches the
            // failure. Do not retry the operation or accept a nonempty queue.
            Exception cause=failure.Wait(TimeSpan.FromSeconds(2))
                ? new AggregateException(error,failure.Result) : error;
            throw new InvalidDataException($"Deferred index failed at {tag}",cause);
        }
    }
    // Inspect only the pinned DLL's private worker status so the probe can
    // distinguish completed work from a racy search during startup.
    internal static void WaitForIndex(DBreezeEngine db) {
        const System.Reflection.BindingFlags f=System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Instance;
        var index=typeof(DBreezeEngine).GetField("DeferredIndexer",f)!.GetValue(db)!;
        var monitor=index.GetType().GetField("_sync",f)!.GetValue(index)!;
        var running=index.GetType().GetField("_workerRunning",f)!;
        if(!SpinWait.SpinUntil(()=>{lock(monitor)return !(bool)running.GetValue(index)!;},TimeSpan.FromSeconds(30)))
            throw new TimeoutException("deferred indexing");
        if(PendingTasks(db)!=0)throw new InvalidDataException("deferred queue did not drain");
    }
    internal static ulong PendingTasks(DBreezeEngine db){
        const System.Reflection.BindingFlags f=System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Instance;
        var index=typeof(DBreezeEngine).GetField("DeferredIndexer",f)!.GetValue(db)!;
        var trie=(DBreeze.LianaTrie.LTrie)index.GetType().GetField("_lTrie",f)!.GetValue(index)!;
        return trie.Count(true);
    }
    static void CheckCasing(DBreezeEngine engine, string action) {
        const string t="words";
        using var tx=engine.GetTransaction();
        if(action is "rename" or "check"){
            if(action=="rename"){
                var root=new DataAsTree("names",tx);
                root.AddNode(new DataAsTree("Istanbul"));
                tx.Commit();
                root=new DataAsTree("names",tx);
                var node=root.GetNodeByParentIdAndNodeId(0,1);
                node.NodeName="istanbul";
                root.AddNode(node);
                tx.Commit();
            }
            var table=new DataAsTree("names",tx);
            var stored=table.GetNodeByParentIdAndNodeId(0,1);
            Console.WriteLine($"stored={stored.NodeName} old={table.GetNodesByName("ıstanbul").Count()} new={table.GetNodesByName("istanbul").Count()}");
            return;
        }
        if(action=="create"){
            tx.SynchronizeTables("names",t);
            tx.TextInsert(t,Id(1),"İZMİR IĞDIR 𐐀BC","ΟΣΟΣ ИЗБА ẞTRAẞE");
            tx.TextInsert(t,Id(2),"🐝ABC ABCD🐝TXYZ","IZMIR \u1C89AB");
            var names=new DataAsTree("names",tx);
            foreach(string name in new[]{"İZMİR","IĞDIR","𐐀BC","ΟΣΟΣ"}) names.AddNode(new DataAsTree(name));
            tx.Commit();
        }else if(action=="extend"){
            tx.SynchronizeTables("names",t);
            tx.TextRemove(t,Id(1),"İZMİR");
            tx.TextAppend(t,Id(2),"","ISTANBUL İZMİR");
            var names=new DataAsTree("names",tx);
            names.RemoveNode(0,1);
            names.AddNode(new DataAsTree("ИЗБА"));
            tx.Commit();
        }else if(action!="read") throw new ArgumentException(action);
        static string Hex(string s)=>Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(s));
        var words=tx.TextGetDocumentsSearchables(t,new HashSet<byte[]>{Id(1),Id(2)});
        foreach(var row in words.OrderBy(r=>r.Key[0]))
            Console.WriteLine($"words {row.Key[0]} {string.Join(",",row.Value.Select(Hex).OrderBy(s=>s,StringComparer.Ordinal))}");
        foreach(var q in new[]{"İZMİR","IZMIR","izmir","ızmır","İzmİr","ΟΣΟΣ","οσοσ","οσος","IĞDIR","ığdır","iğdir","ẞTRAẞE","ßtraße","ИЗБА","🐝ABC","�abc","𐐀BC","𐐨bc","abc","abcd�","�txyz","\u1C89ab","\u1C8Aab"}){
            foreach(var prefix in new[]{false,true}){
                var table=tx.TextSearch(t);
                var block=prefix?table.BlockAnd(q,""):table.BlockAnd("",q);
                var hits=block.GetDocumentIDs().Select(id=>id[0]);
                Console.WriteLine($"hits {Hex(q)} {(prefix?1:0)} {string.Join(",", hits)}");
            }
        }
        var tree=new DataAsTree("names",tx);
        foreach(var s in new[]{"i","ı","İ","οσοσ","ος","𐐨","из","𐐀"})
            Console.WriteLine($"tree {Hex(s)} {string.Join(",",tree.GetNodesByName(s).Select(n=>n.NodeId))}");
    }
    // Two distinct UTF-16 suffixes can produce identical UTF-8 bytes.
    // Test both the stored terms and the decision to replace an earlier edit.
    static void CheckSuffixes(DBreezeEngine engine,string mode){
        const string t="words";
        string[] input=["🐝ABC","🐞ABC","aaaa🐝bb","🐝ABC 🐞ABC �ABC","plain","�ABC","ABC🐝","aaaa�bb","aaaa🐝bb","🐝ABC 🐞ABC","🐝AB","🐞AB"];
        bool later=mode.EndsWith("-later");
        if(mode!="suffix-read"){
            using(var tx=engine.GetTransaction()){
                tx.SynchronizeTables(t);
                for(byte id=1;id<=input.Length;id++){
                    string word=input[id-1];
                    if(mode.StartsWith("suffix-create")){
                        tx.TextInsert(t,Id(id),word,"",later);
                    }else if(mode.StartsWith("suffix-edit")){
                        if(id==9){tx.TextRemove(t,Id(id),"�bb",later);continue;}
                        if(id==10){tx.TextRemoveAll(t,Id(id),later);continue;}
                        tx.TextInsert(t,Id(id),"","marker",later);
                        if(id==3)word="aaaa🐞bb";
                        if((id&1)==0)tx.TextAppend(t,Id(id),word,"",later);
                        else tx.TextInsert(t,Id(id),word,"",later);
                    }else throw new ArgumentException(mode);
                }
                tx.Commit();
            }
            if(later)WaitForIndex(engine);
        }
        using var reader=engine.GetTransaction();
        static string Hex(string s)=>Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(s));
        var ids=Enumerable.Range(1,input.Length).Select(i=>Id((byte)i)).ToHashSet();
        var terms=reader.TextGetDocumentsSearchables(t,ids);
        foreach(var id in ids.OrderBy(k=>k[0])){
            var words=terms.FirstOrDefault(e=>e.Key[0]==id[0]).Value;
            Console.WriteLine($"suffix {id[0]} {string.Join(",",(words??new HashSet<string>()).Select(Hex).OrderBy(s=>s,StringComparer.Ordinal))}");
        }
        foreach(string q in new string[]{"marker","🐝abc","🐞abc","�abc","abc","aaaa�","aaaa","�bb","�ab","plain","abc🐝","🐝ab"}){
            foreach(bool prefix in new[]{false,true}){
                var table=reader.TextSearch(t);
                var block=prefix?table.BlockAnd(q,""):table.BlockAnd("",q);
                var hits=block.GetDocumentIDs().Select(id=>id[0]);
                Console.WriteLine($"hits {Hex(q)} {(prefix?1:0)} {string.Join(",",hits)}");
            }
        }
    }
    // Hold the worker while it reads one unrelated encrypted document.
    // Neither writer uses this sentinel. The timer only bounds a stuck probe.
    sealed class PauseWorker : ITextStreamCrypto
    {
        readonly WabiStreamCrypto cipher=new(Key,IV);
        internal readonly ManualResetEventSlim Ready=new(false), Release=new(false);
        public byte[] TextEncrypt(string value)=>cipher.TextEncrypt(value);
        public string TextDecrypt(byte[] data){
            string value=cipher.TextDecrypt(data);
            if(value?.Trim()=="sentinel"){
                Ready.Set();
                if(!Release.Wait(TimeSpan.FromSeconds(45)))throw new TimeoutException("worker release");
            }
            return value;
        }
    }

    static void CheckWriters(DBreezeEngine engine,string mode,PauseWorker pause){
        const string table="words";
        static void Print(DBreezeEngine db,string phase){
            using var tx=db.GetTransaction();
            var docs=tx.TextGetDocumentsSearchables(table,Enumerable.Range(1,10).Select(Id).ToHashSet());
            for(int i=1;i<=10;i++){
                var words=docs.FirstOrDefault(e=>e.Key[0]==i).Value;
                Console.WriteLine($"{phase} {i} {string.Join(",",(words??new()).OrderBy(s=>s,StringComparer.Ordinal))}");
            }
            foreach(string word in new[]{"fresh","keep","old","rollback"}){
                var ids=tx.TextSearch(table).BlockAnd("",word).GetDocumentIDs().Select(k=>k[0]);
                Console.WriteLine($"{phase} {word} {string.Join(",",ids)}");
            }
        }
        static void Edit(Transaction tx,bool first){
            for(int id=1;id<=10;id++){
                bool deferred=first?id<=4||id>=9:(id-1)%4<2;
                if(!first && id>8)continue;
                if((id%2==1)==first)tx.TextAppend(table,Id(id),"","fresh",deferred);
                else tx.TextRemove(table,Id(id),"old",deferred);
            }
            tx.Commit();
        }
        if(mode=="writers-create"){
            using(var tx=engine.GetTransaction()){
                for(int id=1;id<=10;id++)tx.TextInsert(table,Id(id),"","old keep",false);
                tx.Commit();
            }
            Print(engine,"base");
            return;
        }
        if(mode=="writers-base"){Print(engine,"base");return;}
        if(mode=="writers-read"){pause.Release.Set();WaitForIndex(engine);Print(engine,"done");return;}
        if(mode=="writers-queue"){
            // Keep the worker's entire first batch on an unrelated table,
            // including when either engine reopens the existing queue.
            for(int id=1;id<=10;id++){
                using(var tx=engine.GetTransaction()){
                    tx.TextInsert(id==1?"other":"filler",Id(id),"","sentinel",true);
                    tx.Commit();
                }
                if(id==1&&!pause.Ready.Wait(TimeSpan.FromSeconds(30)))throw new TimeoutException("queue barrier");
            }
            using var first=engine.GetTransaction();
            Edit(first,true);
            Environment.Exit(86);
        }
        if(mode is "writers-resume" or "writers-interrupt"){
            try{
                if(!pause.Ready.Wait(TimeSpan.FromSeconds(30)))throw new TimeoutException("reopen barrier");
                using(var tx=engine.GetTransaction()){
                    Edit(tx,false);
                    tx.TextInsert(table,Id(9),"","rollback",false);
                    tx.TextInsert(table,Id(10),"","rollback",true);
                    tx.Rollback();
                }
                Print(engine,"pending");
                if(mode=="writers-interrupt"){
                    Console.Out.Flush();
                    Environment.Exit(86);
                }
            }finally{
                pause.Release.Set();
            }
            WaitForIndex(engine);
            Print(engine,"done");
            return;
        }
        if(mode!="writers-edit")throw new ArgumentException(mode);
        try{
            using(var tx=engine.GetTransaction()){
                tx.TextInsert("other",Id(1),"","sentinel",true);
                tx.Commit();
            }
            if(!pause.Ready.Wait(TimeSpan.FromSeconds(30)))throw new TimeoutException("worker entry");
            using var secondStarted=new ManualResetEventSlim();
            Task second;
            using(var first=engine.GetTransaction()){
                first.SynchronizeTables(table);
                second=Task.Factory.StartNew(()=>{
                    using var tx=engine.GetTransaction();
                    secondStarted.Set();
                    tx.SynchronizeTables(table);
                    Edit(tx,false);
                    tx.TextInsert(table,Id(9),"","rollback",false);
                    tx.TextInsert(table,Id(10),"","rollback",true);
                    tx.Rollback();
                },TaskCreationOptions.LongRunning);
                if(!secondStarted.Wait(TimeSpan.FromSeconds(10)))throw new TimeoutException("second writer");
                Edit(first,true);
            }
            if(!second.Wait(TimeSpan.FromSeconds(30)))throw new TimeoutException("writer blocked");
            Print(engine,"pending");
        }finally{
            pause.Release.Set();
        }
        WaitForIndex(engine);
        Print(engine,"done");
    }
    static void CheckUnits(DBreezeEngine engine,string mode)
    {
        const string t="words";
        string[] words={
            "\uD800ABC","\uDC00ABC","�ABC","A\uD800BC","AA\uDC00BC",
            "\uD800ABC","\uDC00ABC","�ABC","\uD800ABC","�ABC",
            "x\uD800yz","x�yz","x\uDC00yz x�yz","x\uDC00yz","x\uDC00yz",
            "aaaa🐞bb","aaa\uD800\uD800bbb","\uDC00\uD800\uD800\uDFFFZ","𐐀XY","aaaa𐐀ABC",
            "\uD800","a\uDC00","ab\uDC00","ab�","only","x\uDC00yz","\uDBFFabc \uDFFFABC �ABC",
            "\uD800a😀\uDC00B","𐐀\uD800abc","\uDC00ABC","�abcEXT","\uD800abcTWO"
        };
        bool later=mode.EndsWith("-later");
        if(mode!="units-read"){
            var failure=new TaskCompletionSource<Exception>();
            if(later)engine.BackgroundTasksExternalNotifier=(name,payload)=>{
                if(name=="TextDefferedIndexingHasFailed" && payload is Exception error)
                    failure.TrySetResult(error);
            };
            using(SequentialWrite(engine,later))
            using(var tx=engine.GetTransaction()){
                tx.SynchronizeTables(t);
                for(byte id=1;id<=words.Length;id++){
                    string word=words[id-1];
                    bool exact=id<=5 || id is 9 or 10 or 14 or 15 or 26 or 30 or 31 or 32;
                    string suffix=exact?"":word, whole=exact?word:"";
                    if(mode.StartsWith("units-create")){
                        tx.TextInsert(t,Id(id),suffix,whole,later);
                    }else if(mode.StartsWith("units-edit")){
                        if(id>=31)continue;
                        if(id is 1 or 2 or 3 or 9 or 10 or 14 or 15 or 26 or 30){
                            if(id is 9 or 10)tx.TextInsert(t,Id(id),"","marker",later);
                            string remove=id switch{
                                1 or 3 or 9=>"\uD800ABC",2 or 10=>"�ABC",14=>"x\uDC00yz",
                                15=>"x�yz",26=>"x\uDC00yz x�yz",_=>"\uD800ABC �ABC"
                            };
                            tx.TextRemove(t,Id(id),remove,later);
                        }else{
                            tx.TextInsert(t,Id(id),"","marker",later);
                            if(id%2==0)tx.TextAppend(t,Id(id),suffix,whole,later);
                            else tx.TextInsert(t,Id(id),suffix,whole,later);
                        }
                    }else throw new ArgumentException(mode);
                }
                tx.Commit();
            }
            if(later)WaitForIndex(engine,failure.Task,mode);
        }
        using var reader=engine.GetTransaction();
        static string Hex(string s)=>Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(s));
        var ids=Enumerable.Range(1,words.Length).Select(i=>Id((byte)i)).ToHashSet();
        var terms=reader.TextGetDocumentsSearchables(t,ids);
        foreach(var id in ids.OrderBy(k=>k[0])){
            var value=terms.FirstOrDefault(e=>e.Key[0]==id[0]).Value;
            Console.WriteLine($"units {id[0]} {string.Join(",",(value??new HashSet<string>()).Select(Hex).OrderBy(s=>s,StringComparer.Ordinal))}");
        }
        int index=0;
        foreach(var q in words.Take(30).Concat(new[]{"marker","abc","�ABC","x�yz","𐐨xy","x\uD800yz","�bb","aaaa�","��bbb","A\uD800B"})){
            foreach(bool prefix in new[]{false,true}){
                var table=reader.TextSearch(t);
                var block=prefix?table.BlockAnd(q,""):table.BlockAnd("",q);
                var hits=block.GetDocumentIDs().Select(id=>id[0]);
                Console.WriteLine($"match {index++} {string.Join(",",hits)}");
            }
        }
        // Different ordinal terms can address exactly the same bytes on disk.
        string[] variants={"\uD800abc","\uDC00abc","�ABC"};
        foreach(string prefix in variants)foreach(string exact in variants){
            foreach(bool both in new[]{true,false}){
                foreach(bool list in new[]{false,true}){
                    var table=reader.TextSearch(t);
                    var block=list
                        ? both ? table.BlockAnd(new[]{prefix},new[]{exact}):table.BlockOr(new[]{prefix},new[]{exact})
                        : table.Block(prefix,exact,both);
                    var hits=block.GetDocumentIDs().Select(id=>id[0]);
                    Console.WriteLine($"match {index++} {string.Join(",",hits)}");
                }
            }
        }
    }

    static void CheckCultures(){
        var cultures=CultureInfo.GetCultures(CultureTypes.AllCultures)
            .OrderBy(c=>c.Name,StringComparer.Ordinal).ToArray();
        // Keep pairs intact at each boundary, include unassigned scalars
        // and noncharacters. Compare the full result, including unchanged text.
        var text=new System.Text.StringBuilder();
        var parts=new List<string>();
        for(int cp=0;cp<=0x10ffff;cp++){
            if(cp>=0xd800 && cp<=0xdfff)continue;
            text.Append(char.ConvertFromUtf32(cp));
            if(text.Length>=16384){parts.Add(text.ToString());text.Clear();}
        }
        if(text.Length>0)parts.Add(text.ToString());
        // Also check word boundaries, combining marks, contextual Greek
        // sigma, supplementary letters and malformed CLR strings.
        parts.Add("I İ ı i I\u0307 ΣΣ ΣΣΣ \ud800ABC\udc00\ud801\udc04\u0130 İI");
        string[] Lower(CultureInfo c)=>parts.Select(s=>s.ToLower(c)).ToArray();
        var profiles=new Dictionary<string,string[]>{
            ["Iİ".ToLowerInvariant()]=Lower(CultureInfo.InvariantCulture),
            ["ii"]=Lower(CultureInfo.GetCultureInfo("en-US")),
            ["ıi"]=Lower(CultureInfo.GetCultureInfo("tr-TR")),
        };
        char[] result=new char[parts.Max(x=>x.Length)];
        foreach(var c in cultures){
            string key="Iİ".ToLower(c);
            if(!profiles.TryGetValue(key,out var expected))
                throw new InvalidDataException($"unclassified culture {c.Name}");
            for(int i=0;i<parts.Count;i++){
                int length=parts[i].AsSpan().ToLower(result,c);
                if(length!=expected[i].Length || !result.AsSpan(0,length).SequenceEqual(expected[i]))
                    throw new InvalidDataException($"culture {c.Name} differs on chunk {i}");
            }
            string group=key switch{"iİ"=>"Invariant","ii"=>"Standard","ıi"=>"Turkic",_=>throw new InvalidDataException()};
            Console.WriteLine($"{group} {c.Name}");
        }
    }
    static void CheckUtf8(DBreezeEngine db,string mode){
        const string source="words";
        bool migrated=mode.EndsWith("-encrypted",StringComparison.Ordinal);
        string table=migrated?"encrypted_words":source;
        if(migrated) mode=mode[..^10];
        const string damaged="a\uFFFDb";
        if(mode=="utf8-key"){
            using var raw=db.GetTransaction();
            var words=raw.InsertTable<byte>(source,20,0);
            byte[] link=words.Select<string,byte[]>(damaged).Value;
            words.RemoveKey<string>(damaged);
            words.Insert<byte[],byte[]>([97,255,98],link);
            raw.Commit();
            return;
        }else if(mode=="utf8-migrate"){
            using var t=db.GetTransaction();
            t.Support_Migration_EncryptTextSearchTable(source,table);
            t.Commit();
        }else if(mode=="utf8-create"){
            using(var t=db.GetTransaction()){
                for(byte id=1;id<=3;id++) t.TextInsert(table,[id],"","red "+damaged);
                t.Commit();
            }
            using var raw=db.GetTransaction();
            var lists=raw.InsertTable<byte>(table,3,0);
            for(byte id=1;id<=3;id++)
                lists.Insert<byte[],byte[]>([128,0,0,id,0],DBreeze.Utils.Compression.GZip_Compress([97,255,98,32,114,101,100]));
            raw.Commit();
        }else if(mode=="utf8-edit"){
            using var t=db.GetTransaction();
            t.TextAppend(table,[1],"","blue");
            t.TextRemove(table,[2],damaged);
            t.TextInsert(table,[3],"","green");
            t.Commit();
        }else if(mode!="utf8-read") throw new ArgumentException(mode);
        using var r=db.GetTransaction();
        if(migrated && (r.Select<byte,int>(table,14).Value!=1 || r.Select<byte,int>(source,14).Value!=0))
            throw new InvalidDataException("migration indicators");
        for(byte id=1;id<=3;id++){
            var words=r.TextGetDocumentsSearchables(table,new HashSet<byte[]>{new byte[]{id}}).Single().Value;
            Console.WriteLine(id+" "+string.Join(",",words.Order(StringComparer.Ordinal)));
        }
        foreach(string term in new[]{damaged,"red","blue","green"}){
            var hits=r.TextSearch(table).BlockOr("",term).GetDocumentIDs().Select(k=>k.Single()).Order();
            Console.WriteLine(term+" "+string.Join(",",hits));
        }
    }
    public static void Run(string mode,string path,bool encrypted){
        if(mode=="cultures"){CheckCultures();return;}
        if(mode.StartsWith("units-",StringComparison.Ordinal))CultureInfo.CurrentCulture=CultureInfo.InvariantCulture;
        if(mode.StartsWith("case-",StringComparison.Ordinal)){
            string culture=mode.Split('-',3)[2];
            CultureInfo.CurrentCulture=culture=="inv" ? CultureInfo.InvariantCulture : CultureInfo.GetCultureInfo(culture);
            if(mode.StartsWith("case-map-",StringComparison.Ordinal)){
                for(int cp=0;cp<=0x10ffff;cp++){
                    if(cp>=0xd800 && cp<=0xdfff)continue;
                    string s=char.ConvertFromUtf32(cp), lower=s.ToLower();
                    if(lower==s)continue;
                    int result=char.ConvertToUtf32(lower,0);
                    if(lower!=char.ConvertFromUtf32(result) || lower.Length!=s.Length) throw new InvalidDataException("expanding mapping");
                    Console.WriteLine($"{cp:X} {result:X}");
                }
                return;
            }
        }
        if(mode=="crypto"){
            var generated=WabiStreamCrypto.GenerateKey();
            var info=new WabiStreamCrypto.AesKeyInfo { Key=generated.Key, IV=generated.IV };
            if(info.Key.Length!=64||info.IV.Length!=32)throw new InvalidDataException("WABI key size");
            ITextStreamCrypto service=new WabiStreamCrypto(info.Key,info.IV);
            const string sample="🐝 Москва";
            if(service.TextDecrypt(service.TextEncrypt(sample))!=sample || service.TextDecrypt(null)!=null)
                throw new InvalidDataException("WABI generated key roundtrip");
            foreach(int n in new[]{16,24,32}){
                var cipher=new WabiStreamCrypto(Convert.ToHexString(Key[..n]),Convert.ToHexString(IV));
                foreach(var value in new[]{""," ","hello","1234567890123456","12345678901234567","Текст 😀 München 東京 abcdefghijklmnopqrstuvwxyz"}){
                    var data=cipher.TextEncrypt(value);
                    ITextStreamCrypto api=cipher;
                    if(api.TextDecrypt(data)!=value || !api.TextEncrypt(value).SequenceEqual(data))
                        throw new InvalidDataException("WABI interface mismatch");
                    var hex=cipher.Helper_TextEncryptor_HEX(value);
                    if(cipher.TextDecrypt(data)!=value||cipher.Helper_TextEncryptor_HEX(hex,false)!=value)throw new InvalidDataException("WABI encryption roundtrip");
                    Console.WriteLine($"{n} {Convert.ToHexString(data)} {hex}");
                }
            }
            return;
        }
        const string t="words";
        var pause=mode.StartsWith("writers-",StringComparison.Ordinal)?new PauseWorker():null;
        var config=new DBreezeConfiguration{
            DBreezeDataFolderName=path,
            TextSearchConfig=new DBreezeConfiguration.TextSearchConfiguration{
                MaximalWordSize=5,QuantityOfWordsInBlock=4,MinimalBlockReservInBytes=192,
                UseTextEncryptor=encrypted,TextEncryptor=pause is null?new WabiStreamCrypto(Key,IV):pause
            }
        };
        using var engine=new DBreezeEngine(config);
        if(mode.StartsWith("utf8-")){CheckUtf8(engine,mode);return;}
        if(pause!=null){
            CheckWriters(engine,mode,pause);
            return;
        }
        if(mode.StartsWith("units-")){
            CheckUnits(engine,mode);
            return;
        }
        if(mode.StartsWith("suffix-")){
            CheckSuffixes(engine,mode);
            return;
        }
        if(mode.StartsWith("case-",StringComparison.Ordinal)){
            CheckCasing(engine,mode.Split('-',3)[1]);
            return;
        }
        if(mode=="admission"){
            const string peer="DBreeze.TextIndexer";
            const System.Reflection.BindingFlags f=System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Instance;
            var index=typeof(DBreezeEngine).GetField("DeferredIndexer",f)!.GetValue(engine)!;
            var sequence=index.GetType().GetField("_sequence",f)!;
            using(var writer=engine.GetTransaction()){
                writer.SynchronizeTables(t,peer);
                writer.TextInsert(t,Id(1),"","red");
                writer.Insert(peer,1,1);
                writer.Commit();
                var saved=sequence.GetValue(index);
                sequence.SetValue(index,long.MaxValue);
                try {
                    writer.TextInsert(t,Id(1),"","blue",true);
                    writer.Insert(peer,1,2);
                    writer.Commit();
                    throw new InvalidDataException("Sequence exhaustion ignored");
                } catch(InvalidOperationException ex) when(ex.Message.Contains("sequence")) {
                } finally { sequence.SetValue(index,saved); }
                writer.Commit();
                if(writer.Select<int,int>(peer,1).Value!=1 || PendingTasks(engine)!=0 ||
                    writer.TextSearch(t).BlockOr("","red").GetDocumentIDs().Count()!=1)
                    throw new InvalidDataException("Uncommitted group is visible");
                writer.TextInsert(t,Id(1),"","green",true);
                writer.Insert(peer,1,3);
                writer.Commit();
                writer.Commit();
            }
            WaitForIndex(engine);
            return;
        }
        if(mode.StartsWith("queue-overlap-") || mode=="crash-backlog"){
            using var writer=engine.GetTransaction();
            writer.SynchronizeTables(t);
            writer.TextInsert(t,Id(1),"","older",true);
            writer.Commit();
            // The writer holds the table while the worker waits to index it.
            // Separate the two edits by a complete ten-task batch.
            for(int j=2;j<=10;j++){
                writer.TextInsert(t,Id(j),"","other",true);
                writer.Commit();
            }
            if(mode=="crash-backlog"){
                if(PendingTasks(engine)!=10)throw new InvalidDataException("Incomplete WABI backlog");
                var point=Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT")!;
                var hooks=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
                var field=hooks.GetField("Handler",System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Static)!;
                field.SetValue(null,(Action<string>)(phase=>{if(phase==point)Environment.Exit(86);}));
                writer.TextInsert(t,Id(11),"","latest",true);
                writer.Commit();
                throw new InvalidDataException("Missed WABI backlog checkpoint");
            }
            writer.TextInsert(t,Id(1),"","latest",mode=="queue-overlap-later");
            writer.Commit();
            Environment.Exit(86);
        }
        if(mode=="overlap-read"){
            WaitForIndex(engine);
            using var reader=engine.GetTransaction();
            foreach(var term in new[]{"older","latest","other"})
                Console.WriteLine($"{term}={reader.TextSearch(t).BlockAnd("",term).GetDocumentIDs().Count()}");
            return;
        }
        if(mode=="read-notify"){
            using var observer=engine.GetTransaction();
            var ids=observer.TextSearch(t).BlockAnd("","green").GetDocumentIDs();
            Console.WriteLine("indexed="+string.Join(",",ids.Select(id=>Convert.ToHexString(id))));
            return;
        }
        if(mode is "notify" or "notify-rollback" or "notify-sync-rollback"){
            bool laterNotification=mode!="notify-sync-rollback";
            if(mode=="notify"){
                using var seed=engine.GetTransaction();
                seed.TextInsert(t,Id(3),"","blue");
                seed.Commit();
            }
            // .NET dispatches callbacks independently. Compare the multiset,
            // not scheduler-dependent arrival order.
            var seen=new System.Collections.Concurrent.ConcurrentQueue<string>();
            engine.BackgroundTasksExternalNotifier=(name,error)=>seen.Enqueue($"{name} {(error==null?0:1)}");
            using(var owner=engine.GetTransaction()){
                owner.TextInsert(t,Id(1),"","green",laterNotification);
                owner.Rollback();
                owner.TextInsert(t,Id(2),"","green",laterNotification);
                owner.Commit();
            }
            WaitForIndex(engine);
            if(laterNotification && !SpinWait.SpinUntil(()=>seen.Count>=2,TimeSpan.FromSeconds(30)))
                throw new TimeoutException("background callbacks");
            foreach(var item in seen.Order(StringComparer.Ordinal)) Console.WriteLine(item);
            using var observer=engine.GetTransaction();
            var ids=observer.TextSearch(t).BlockAnd("","green").GetDocumentIDs();
            Console.WriteLine("indexed="+string.Join(",",ids.Select(id=>Convert.ToHexString(id))));
            return;
        }
        if(mode.StartsWith("drain-")) WaitForIndex(engine);
        using var tx=engine.GetTransaction();
        if(mode.StartsWith("drain-")){
            Dump(tx,mode=="drain-base"?"base":"after");
            return;
        }
        const string migrated="encrypted_words";
        if(mode is "migrate" or "migrate-pending" or "migrate-empty"){
            if(mode=="migrate-pending"){
                tx.SynchronizeTables(t,migrated);
                var texts=tx.InsertTable<byte>(t,3,0);
                var current=texts.Select<byte[],byte[]>([128,0,0,1,0]);
                if(!current.Exists)throw new InvalidDataException("missing searchables");
                texts.Insert<byte[],byte[]>([128,0,0,2,1],current.Value);
                tx.Commit();
            }
            tx.Support_Migration_EncryptTextSearchTable(t,migrated);
            tx.Commit();
            if(mode=="migrate-empty"){
                Console.WriteLine($"empty {tx.Count(migrated)} {Convert.ToHexString(tx.Select<byte,byte[]>(migrated,4).Value)} {tx.Select<int,uint>(migrated,11).Value} {tx.Select<int,uint>(migrated,12).Value} {tx.Select<byte,int>(migrated,14).Value}");
            }
            return;
        }
        if(mode is "edit-migrated" or "check-migrated"){
            if(tx.Select<byte,int>(migrated,14).Value!=1 || tx.Select<byte,int>(t,14).Value!=0)
                throw new InvalidDataException("invalid migration flag");
            if(tx.SelectTable<byte>(migrated,3,0).Select<byte[],byte[]>([128,0,0,2,1]).Exists)
                throw new InvalidDataException("pending update was not consumed");
            if(mode=="edit-migrated"){
                Dump(tx,"base",migrated);
                tx.TextAppend(migrated,Id(20),"alpha","extra");
                tx.TextRemoveAll(migrated,Id(40));
                tx.Commit();
            }
            Dump(tx,"new",migrated);
            Dump(tx,"original",t);
            return;
        }
        bool crash=mode.StartsWith("orphan-") || mode.StartsWith("crash-");
        if(mode.StartsWith("crash-")){
            string point=Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") ?? throw new Exception("Missing WABI crash point");
            var hooks=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
            var field=hooks.GetField("Handler",System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Static)!;
            field.SetValue(null,(Action<string>)(phase=>{if(phase==point)Environment.Exit(86);}));
            mode="queue-"+mode.Substring("crash-".Length);
        }
        if(mode.StartsWith("orphan-")){
            var hooks=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!;
            var field=hooks.GetField("Handler",System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Static)!;
            field.SetValue(null,(Action<string>)(phase=>{
                if(phase=="storage.write-admission" && new System.Diagnostics.StackTrace().GetFrames()
                    .Any(frame=>frame.GetMethod() is { Name: "Enqueue", DeclaringType.Name: "TextDeferredIndexer" }))
                    Environment.Exit(86);
            }));
            mode="queue-"+mode.Substring("orphan-".Length);
        }
        bool later=mode.StartsWith("queue-");
        if(later) {
            mode=mode.Substring(6);
            tx.SynchronizeTables(t);
        }
        if(mode=="create"){
            tx.TextInsert(t,Id(10),"alpha","all red",later);
            tx.TextInsert(t,Id(20),"alps город","all blue",later);
            tx.TextInsert(t,Id(30),"alpine","all green red",later);
            tx.TextInsert(t,Id(40),"alpha alphabet","all blue green",later);
            tx.TextInsert(t,Id(50),"abcdefghij","all red",later);
            tx.TextInsert(t,Id(90),"alpen","all",later);
            tx.Commit();
            if(crash)throw new InvalidDataException("Missed the queue write hook");
            if(later) Environment.Exit(86);
        }
        if(!later && (mode is "create" or "extend"))Dump(tx,"base");
        if(mode=="extend"){
            tx.TextAppend(t,Id(20),"alpha","extra",later);
            tx.TextRemove(t,Id(30),"green red",later);
            tx.TextRemoveAll(t,Id(40),later);
            tx.TextInsert(t,Id(50),"alps","all blue",later);
            tx.TextInsert(t,Id(60),"alpha","all green",later);
            tx.Commit();
            if(crash)throw new InvalidDataException("Missed the queue write hook");
            if(later) Environment.Exit(86);
        }
        if(mode is "extend" or "verify")Dump(tx,"after");
    }
}
