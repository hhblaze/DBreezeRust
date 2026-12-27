using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Storage;
using DBreeze.Storage.RemoteInstance;

static class MutationCases {
    static readonly string[] Keys=[null,"","a","aa","b","é","🧊","lost"];
    static readonly byte[][] Values=[null,[],[1,2,3,4],[33,11,99,77],[3,4],[0,255,1]];
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);
    static string Pair(Row<string,byte[]> row)=>row?.Exists==true?$"{Array.IndexOf(Keys,row.Key)}={Hex(row.Value)}":"_";

    // A cached destination and one reopened after idle close have different
    // write paths after restore in DBreeze.Net8. Keep the requested lifetime
    // explicit even when the machine is busy for longer than the idle timer.
    sealed class RestoreReader : IDisposable {
        readonly ManualResetEventSlim release = new();
        Task reader;

        public void Hold(DBreezeEngine engine) {
            if (reader != null) throw new InvalidOperationException();
            var ready = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            reader = Task.Factory.StartNew(() => {
                try {
                    using var tx = engine.GetTransaction();
                    tx.Count("t");
                    ready.SetResult();
                    if (!release.Wait(TimeSpan.FromSeconds(60)))
                        throw new TimeoutException("Timed out while holding restore reader");
                } catch (Exception ex) {
                    if (!ready.TrySetException(ex)) throw;
                }
            }, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
            ready.Task.GetAwaiter().GetResult();
        }

        public void Release() {
            release.Set();
            var current = reader;
            reader = null;
            current?.GetAwaiter().GetResult();
        }

        public void Dispose() {
            try { Release(); }
            finally { release.Dispose(); }
        }
    }

    static void WaitForClose(string path) {
        var clock = System.Diagnostics.Stopwatch.StartNew();
        while (true) {
            try {
                using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.None);
                return;
            } catch (IOException) when (clock.Elapsed < TimeSpan.FromSeconds(15)) {
                Thread.Sleep(10);
            }
        }
    }

    // Separate the two failure modes from the control that releases the
    // table after replacement. Inspect the physical file only after disposal.
    static void RestoreLifetimes() {
        foreach (var phase in new[] { "kept", "before", "after" })
        foreach (var finish in new[] { "commit", "rollback", "dispose" }) {
            string dest = Path.Combine(MemoryIsolation.Folder, $"replacement-{phase}-{finish}");
            string path;
            using (var db = new DBreezeEngine(dest)) {
                using var hold = new RestoreReader();
                using (var seed = db.GetTransaction()) {
                    seed.Insert("t", 1, 11);
                    seed.Commit();
                    path = db.Scheme.GetTablePathFromTableName("t");
                    if (phase != "before") hold.Hold(db);
                }
                if (phase == "before") {
                    WaitForClose(path);
                    hold.Hold(db);
                }
                using (var source = db.GetTransaction()) {
                    source.Insert("donor", 2, 22);
                    source.Insert("donor", 3, 33);
                    source.Commit();
                }
                using (var tx = db.GetTransaction()) {
                    tx.SynchronizeTables("t", "donor");
                    tx.RestoreTableFromTheOtherFile("t", "donor", true);
                    if (finish == "commit") tx.Commit();
                    if (finish == "rollback") tx.Rollback();
                }
                if (phase == "after") {
                    hold.Release();
                    WaitForClose(path);
                }
                using var append = db.GetTransaction();
                append.Insert("t", 4, 44);
                append.Commit();
            }
            string hex = Convert.ToHexString(File.ReadAllBytes(path));
            using var opened = new DBreezeEngine(dest);
            using var read = opened.GetTransaction();
            var keys = read.SelectForward<int, int>("t").Select(row => $"{row.Key}={row.Value}");
            Console.WriteLine($"restore-life {phase} {finish} {read.Count("t")} {string.Join(",", keys)} {hex}");
        }
    }

    internal static void RestoreCases(){
        static string Status(Action action){
            try{action();return "ok";}
            catch(Exception e){return e.GetType().Name;}
        }
        static string Read(DBreezeEngine db){
            string value="";
            string result=Status(()=>{
                using var tx=db.GetTransaction();
                value=Snapshot(tx);
            });
            return result=="ok"?value:result;
        }
        static string Snapshot(DBreeze.Transactions.Transaction tx){
            string state="";
            string result=Status(()=>{
                state=tx.Count("t").ToString();
                for(int i=1;i<=4;i++){
                    var row=tx.Select<int,int>("t",i);
                    state+=row.Exists?$" {row.Value}":" _";
                }
            });
            return result=="ok"?state:result;
        }
        string home=Path.Combine(MemoryIsolation.Folder,"restore-transactions");
        // Keep a disjoint transaction alive for the entire transfer. The
        // worker runs on its own thread, including creation and disposal.
        for (int exists = 0; exists < 2; exists++)
        for (int peer = 0; peer < 4; peer++)
        for (int finish = 0; finish < 3; finish++) {
            string label = $"{exists}{peer}{finish}";
            string path = Path.Combine(home, "parallel" + label);
            string result;
            int during;
            using (var db = new DBreezeEngine(path)) {
                using (var tx = db.GetTransaction()) {
                    tx.SynchronizeTables("t", "donor", "other");
                    if (exists == 1) tx.Insert("t", 1, 11);
                    tx.Insert("donor", 2, 22);
                    tx.Insert("donor", 3, 33);
                    tx.Insert("other", 7, 70);
                    tx.Commit();
                }
                using var other = db.GetTransaction();
                if (other.Select<int,int>("other", 7).Value != 70) throw new InvalidDataException();
                if (peer != 0) other.Insert("other", 7, 71);
                result = Task.Factory.StartNew(() => Status(() => {
                    using var tx = db.GetTransaction();
                    tx.SynchronizeTables("t", "donor");
                    tx.RestoreTableFromTheOtherFile("t", "donor", true);
                    if (finish == 0) tx.Commit();
                    if (finish == 1) tx.Rollback();
                }), CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default)
                    .GetAwaiter().GetResult();
                during = other.Select<int,int>("other", 7).Value;
                if (peer == 1) other.Commit();
                if (peer == 2) other.Rollback();
            }
            using var reopened = new DBreezeEngine(path);
            using var read = reopened.GetTransaction();
            int after = read.Select<int,int>("other", 7).Value;
            Console.WriteLine($"restore-parallel {label} {result} {during} {after} {Snapshot(read)}");
        }
        foreach(string medium in new[]{"m","d","r"})
        for(int variant=0;variant<9;variant++){
            string path=Path.Combine(home,medium+variant);
            using var store=new ScanStore(medium=="m"?"memory":medium=="r"?"remote="+path:path);
            var db=store.Engine;
            string target=variant==0?null:"t";
            using(var t=db.GetTransaction()){
                if(variant==4||variant==7||variant==8){
                    t.Insert("t",1,11);
                    t.Commit();
                }
            }
            string input=variant switch{
                0 or 1 or 5=>null,
                2 or 6=>"",
                3=>Path.Combine(home,"missing"),
                4=>db.Scheme.GetTablePathFromTableName("t"),
                7=>"t",
                _=>"absent"
            };
            using(var tx=db.GetTransaction()){
                tx.SynchronizeTables("t","absent");
                string status=Status(()=>tx.RestoreTableFromTheOtherFile(target,input,variant>=5));
                Console.WriteLine($"restore-input {medium} {variant} {status} {db.Scheme.IfUserTableExists("t")} {db.Scheme.IfUserTableExists("absent")} {db.DBisOperable}");
            }
            if(variant==8&&medium=="d"){
                using var read=db.GetTransaction();
                Console.WriteLine($"missing-donor {read.Count("t")} {read.Select<int,int>("t",1).Exists}");
            }
        }
        for(int restart=0;restart<2;restart++)
        for(int internalTable=0;internalTable<2;internalTable++)
        for(int exists=0;exists<2;exists++)
        for(int finish=0;finish<3;finish++){
            string label=$"{restart}{internalTable}{exists}{finish}";
            string dest=Path.Combine(home,"dest"+label);
            string input="";
            string file="";
            void Seed(DBreezeEngine owner){
                using var tx=owner.GetTransaction();
                tx.Insert("donor",2,22);
                tx.Insert("donor",3,33);
                tx.Commit();
                file=owner.Scheme.GetTablePathFromTableName("donor");
            }
            if(internalTable==0){
                using var other=new DBreezeEngine(Path.Combine(home,"other"+label));
                Seed(other);
                input=file;
            }
            void Append(DBreezeEngine db){
                Console.WriteLine($"write-restore {label} {Status(()=>{
                    using var write=db.GetTransaction();
                    write.Insert("t",4,44);
                    write.Commit();
                })} {db.DBisOperable}");
            }
            using(var db=new DBreezeEngine(dest)){
                using var hold=new RestoreReader();
                if(exists==1){
                    using var t=db.GetTransaction();
                    t.Insert("t",1,11);
                    t.Commit();
                    hold.Hold(db);
                }
                if(internalTable==1){Seed(db);input="donor";}
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("t","donor");
                    string result=Status(()=>tx.RestoreTableFromTheOtherFile("t",input,internalTable==1));
                    Console.WriteLine($"main-restore {label} result {result} {File.Exists(file)} {db.Scheme.IfUserTableExists("t")} {db.Scheme.IfUserTableExists("donor")}");
                    Console.WriteLine($"restore-view {label} local {Snapshot(tx)}");
                    Console.WriteLine($"restore-check {label} {tx.Count("t")}");
                    string point=Status(()=>tx.Select<int,int>("t",2,false));
                    Console.WriteLine($"restore-probe {label} {point} {tx.Select<int,int>("t",2,true).Exists}");
                    string ended=finish==0?Status(tx.Commit):finish==1?Status(tx.Rollback):"drop";
                    Console.WriteLine($"main-restore {label} end {ended} {db.DBisOperable}");
                    Console.WriteLine($"restore-ended {label} {Snapshot(tx)}");
                    if(exists==0)hold.Hold(db);
                }
                Console.WriteLine($"restore-view {label} next {Read(db)}");
                if(restart==0)Append(db);
            }
            if(restart==1){
                using var second=new DBreezeEngine(dest);
                Append(second);
            }
            using var reopened=new DBreezeEngine(dest);
            Console.WriteLine($"main-restore {label} reopen {Read(reopened)} {File.Exists(file)}");
        }
    }

    public static void RestoreOnly(){
        RestoreLifetimes();
        RestoreCases();
        RestorePaths();
    }

    // The donor has the same offsets and key widths, but different leaf
    // labels. A one-byte write on a different branch leaves the previous
    // deeper generation map populated.
    static void RestorePaths(){
        foreach(bool reverse in new[]{false,true})
        foreach(int width in new[]{1,2,4,8,32})
        foreach(int extra in new[]{0,1}){
            var group=reverse?"restore-reverse":"restore-path";
            var home=Path.Combine(MemoryIsolation.Folder,$"{group}-{width}-{extra}");
            byte[] Key(byte end){
                var key=new byte[width];
                key[^1]=end;
                return key;
            }
            string path;
            using(var db=new DBreezeEngine(home)){
                using var hold=new RestoreReader();
                foreach(byte first in new byte[]{1,3}){
                    using var tx=db.GetTransaction();
                    string name=first==1?"t":"donor";
                    byte second=(byte)(first+1);
                    byte a=first,b=second;
                    if(reverse && name=="donor")(a,b)=(b,a);
                    tx.Insert(name,Key(a),a);
                    tx.Insert(name,Key(b),b);
                    if(extra==1)tx.Insert(name,new byte[]{200},(byte)200);
                    tx.Commit();
                    if(first==1)hold.Hold(db);
                }
                path=db.Scheme.GetTablePathFromTableName("t");
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("t","donor");
                    tx.RestoreTableFromTheOtherFile("t","donor",true);
                    tx.Commit();
                }
                using var append=db.GetTransaction();
                append.Insert("t",Key(5),(byte)5);
                append.Commit();
            }
            var bytes=File.ReadAllBytes(path);
            using var next=new DBreezeEngine(home);
            using var read=next.GetTransaction();
            var found=Enumerable.Range(1,5).Where(i=>read.Select<byte[],byte>("t",Key((byte)i)).Exists);
            var rows=read.SelectForward<byte[],byte>("t").Select(r=>$"{r.Key[^1]}={r.Value}");
            if(read.Count("t")!=(ulong)(3+extra) || !found.SequenceEqual(new[]{5}) ||
                string.Join(",",rows)!=(reverse?"4=4,3=3,5=5":"3=3,4=4,5=5")+(extra==1?",200=200":""))
                throw new InvalidDataException($"Review stale path {width} {extra}");
            Console.WriteLine($"{group} {width} {extra} {Convert.ToHexString(bytes)}");
        }
    }

    // Keep record addresses stable by moving bytes between the key and
    // value. The source branch has the same depth but different labels.
    // The intermediate file has only one record and a different root.
    public static void RestoreWidths(){
        foreach(int depth in new[]{0,1,7,31})
        foreach(var (before,after) in new[]{(0,5),(5,0),(2,6)})
        foreach(bool reverse in new[]{false,true})
        foreach(string mode in new[]{"once","same","next"}){
            int order=reverse?1:0;
            string home=Path.Combine(MemoryIsolation.Folder,$"width-{depth}-{before}-{after}-{order}-{mode}");
            byte[] Key(byte label,int suffix){
                var key=new byte[depth+1+suffix];
                key[depth]=label;
                Array.Fill(key,(byte)(label+32),depth+1,suffix);
                return key;
            }
            string path;
            var counts=new List<ulong>();
            using(var db=new DBreezeEngine(home)){
                using var hold=new RestoreReader();
                foreach(string name in new[]{"t","mid","donor"}){
                    using var tx=db.GetTransaction();
                    int suffix=name=="t"?before:after;
                    byte[] labels=name=="mid"?[9]:name=="t"?(reverse?[10,20]:[1,2]):reverse?[4,3]:[3,4];
                    foreach(byte label in labels)
                        tx.Insert(name,Key(label,suffix),Enumerable.Repeat(label,7-suffix).ToArray());
                    tx.Commit();
                    if(name=="t")hold.Hold(db);
                }
                path=db.Scheme.GetTablePathFromTableName("t");
                void Replace(DBreeze.Transactions.Transaction tx,string name){
                    tx.RestoreTableFromTheOtherFile("t",name,true);
                    counts.Add(tx.Count("t"));
                }
                if(mode=="next"){
                    using var tx=db.GetTransaction();
                    tx.SynchronizeTables("t","mid");
                    Replace(tx,"mid");
                    tx.Commit();
                }
                if(mode=="next"){
                    using var read=db.GetTransaction();
                    counts.Add(read.Count("t"));
                }
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("t","mid","donor");
                    if(mode=="next")counts.Add(tx.Count("t"));
                    if(mode=="same")Replace(tx,"mid");
                    Replace(tx,"donor");
                    tx.Commit();
                }
                using var append=db.GetTransaction();
                append.Insert("t",Key(5,after),(byte)5);
                append.Commit();
            }
            Console.WriteLine($"restore-widths {depth} {before} {after} {order} {mode} {string.Join(",",counts)} {Convert.ToHexString(File.ReadAllBytes(path))}");
        }
    }

    static void EditBeforeRestore(DBreeze.Transactions.Transaction writer, string name, string edit) {
        byte key=(byte)(name=="other"?7:name=="t"?1:3);
        switch(edit){
            case "update": writer.Insert(name,key,(byte)99); break;
            case "insert": writer.Insert(name,(byte)5,(byte)55); break;
            case "delete": writer.RemoveKey(name,key); break;
            case "partial": writer.InsertPart(name,key,new byte[]{99},0); break;
            case "clear": writer.RemoveAllKeys(name,false); break;
            case "skip": writer.Insert(name,key,(byte)99,out _,out _,true); break;
            case "missing": writer.RemoveKey(name,(byte)8); break;
            default: throw new InvalidDataException(edit);
        }
    }

    // Both donors contain one row. Only the shorter image ends within
    // the original node at offset 82, which Count attempts to flush.
    public static void RestoreCounts(){
        foreach(int size in new[]{1,17})
        foreach(string edit in new[]{"update","insert","delete","partial","clear","skip","missing"})
        foreach(string end in new[]{"rollback","close"}){
            string home=Path.Combine(MemoryIsolation.Folder,$"count-{size}-{edit}-{end}");
            using var db=new DBreezeEngine(home);
            using(var tx=db.GetTransaction()){
                tx.SynchronizeTables("t","donor");
                tx.Insert("t",(byte)1,(byte)11);
                tx.Insert("t",(byte)2,(byte)22);
                tx.Insert("donor",(byte)3,new byte[size]);
                tx.Commit();
            }
            string first,after="-";
            ulong retry;
            using(var writer=db.GetTransaction()){
                writer.SynchronizeTables("t","donor");
                EditBeforeRestore(writer,"t",edit);
                writer.RestoreTableFromTheOtherFile("t","donor",true);
                try { first=writer.Count("t").ToString(); }
                catch(Exception e) when(e.GetType()==typeof(Exception) &&
                     e.Message=="FSR.WriteByOffset: offset < _fsData.Length && offset + data.Length > _fsData.Length"){
                    first="overlap";
                }
                retry=writer.Count("t");
                if(end=="rollback"){
                    writer.Rollback();
                    after=writer.Count("t").ToString();
                }
            }
            using(var tx=db.GetTransaction()){
                if(tx.Count("t")!=1 || tx.Select<byte,byte[]>("t",3).Value.Length!=size)
                    throw new InvalidDataException("Lost donor");
            }
            using var next=db.GetTransaction();
            next.SynchronizeTables("t");
            ulong count=next.Count("t");
            try { next.Select<byte,byte[]>("t",3);throw new InvalidDataException("Expected stale links"); }
            catch(DBreeze.Exceptions.DBreezeException e) when(e.Message.Contains("links are not actual")){}
            Console.WriteLine($"restore-counts {size} {edit} {end} {first} {retry} {after} {count} stale");
        }
    }

    // Replace files after writing to the destination, the source or a
    // different table in the same transaction. Only use disposable copies.
    public static void RestoreLive(){
        static string Status(Action operation){
            try { operation(); return "ok"; }
            catch(DBreeze.Exceptions.TableNotOperableException error)
                when(error.Message=="donor" &&
                     error.InnerException is DBreeze.Exceptions.DBreezeException cause &&
                     cause.Message=="Rollback of the table \"donor\" failed!"){
                return "TableNotOperableException";
            }
            catch(Exception error) when(error.GetType()==typeof(Exception) &&
                error.Message.Contains("Transaction commit failed on table \"donor\"!") &&
                error.Message.Contains("Transaction rollback failed on the table \"donor\"!")){
                return "Exception";
            }
        }
        foreach(string name in new[]{"other","t","donor"})
        foreach(string edit in new[]{"update","insert","delete","partial","clear","skip","missing"})
        foreach(string end in new[]{"commit","rollback","close"}){
            string home=Path.Combine(MemoryIsolation.Folder,$"live-{name}-{edit}-{end}");
            string path,finish,dispose,reason;
            ulong count;
            using(var db=new DBreezeEngine(home)){
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("t","donor","other");
                    tx.Insert("t",(byte)1,(byte)11);
                    tx.Insert("t",(byte)2,(byte)22);
                    tx.Insert("donor",(byte)3,(byte)33);
                    tx.Insert("donor",(byte)4,(byte)44);
                    tx.Insert("other",(byte)7,(byte)77);
                    tx.Commit();
                }
                path=db.Scheme.GetTablePathFromTableName("t");
                var donor=db.Scheme.GetTablePathFromTableName("donor");
                var writer=db.GetTransaction();
                try {
                    writer.SynchronizeTables("t","donor","other");
                    EditBeforeRestore(writer,name,edit);
                    writer.RestoreTableFromTheOtherFile("t","donor",true);
                    if(File.Exists(donor))throw new InvalidDataException("Source not consumed");
                    count=writer.Count("t");
                    finish=end=="commit"?Status(writer.Commit):end=="rollback"?Status(writer.Rollback):"-";
                } finally { dispose=Status(writer.Dispose); }
                reason=db.DBisOperable?"-":db.DBisOperableReason;
            }
            var data=File.ReadAllBytes(path);
            using var next=new DBreezeEngine(home);
            using var read=next.GetTransaction();
            string Snapshot(string table){
                var pairs=Enumerable.Range(1,7)
                    .Select(k=>read.Select<byte,byte>(table,(byte)k))
                    .Where(r=>r.Exists).Select(r=>$"{r.Key}={r.Value}");
                return $"{read.Count(table)}:{string.Join(",",pairs)}";
            }
            Console.WriteLine($"restore-live {name} {edit} {end} {count} {finish} {dispose} {reason} {Snapshot("t")} {Snapshot("other")} {Convert.ToHexString(data)}");
        }
    }

    // Install only a table image from the other implementation. Schema and
    // inactive recovery files are produced locally, in a fresh directory.
    public static void RestoreReads(){
        static string Item(Row<byte[],byte[]> row)=>row?.Exists==true?$"{Hex(row.Key)}={Hex(row.Value)}":"_";
        int i=0;
        while(Console.ReadLine() is string line){
            var fields=line.Split(' ');
            var data=Convert.FromHexString(fields[0]);
            string home=Path.Combine(MemoryIsolation.Folder,$"restore-read-{i}");
            string path;
            using(var db=new DBreezeEngine(home)){
                using var seed=db.GetTransaction();
                seed.Insert("t",1,1);
                seed.Commit();
                path=db.Scheme.GetTablePathFromTableName("t");
            }
            File.WriteAllBytes(path,data);
            using(var db=new DBreezeEngine(home)){
                using var tx=db.GetTransaction();
                var hits=fields.Skip(1).Select(k=>Item(tx.Select<byte[],byte[]>("t",Convert.FromHexString(k))));
                var asc=tx.SelectForward<byte[],byte[]>("t").Select(Item);
                var desc=tx.SelectBackward<byte[],byte[]>("t").Select(Item);
                Console.WriteLine($"restore-read {i} {tx.Count("t")} {string.Join(",",hits)} {string.Join(",",asc)} {string.Join(",",desc)} {Item(tx.Min<byte[],byte[]>("t"))} {Item(tx.Max<byte[],byte[]>("t"))}");
            }
            if(!File.ReadAllBytes(path).SequenceEqual(data))throw new InvalidDataException("Modified table during read");
            i++;
        }
    }

    // Both branches occupy the same addresses in the two files. After
    // replacement a stale leaf label identifies the cached write path.
    public static void RestoreBranches(){
        foreach(int width in new[]{2,8})
        foreach(var edit in new[]{"none","read","skip","update","partial","twice","rollback"})
        foreach(byte branch in new byte[]{10,20}){
            var home=Path.Combine(MemoryIsolation.Folder,$"restore-branches-{width}-{edit}-{branch}");
            byte[] Key(byte first,byte last){
                var key=new byte[width];
                key[0]=first;
                key[^1]=last;
                return key;
            }
            string path;
            using(var db=new DBreezeEngine(home)){
                using var hold=new RestoreReader();
                foreach(string name in new[]{"t","donor"})
                foreach(byte first in new byte[]{10,20}){
                    using var tx=db.GetTransaction();
                    byte a=(byte)(name=="t"?1:3), b=(byte)(a+1);
                    tx.Insert(name,Key(first,a),a);
                    tx.Insert(name,Key(first,b),b);
                    tx.Commit();
                    if(name=="t" && first==10)hold.Hold(db);
                }
                path=db.Scheme.GetTablePathFromTableName("t");
                using(var tx=db.GetTransaction()){
                    var key=Key(10,1);
                    switch(edit){
                        case "read": if(tx.Select<byte[],byte>("t",key).Value!=1)throw new InvalidDataException(); break;
                        case "skip": tx.Insert("t",key,(byte)9,out _,out _,true); break;
                        case "update": case "rollback": tx.Insert("t",key,(byte)9); break;
                        case "partial": tx.InsertPart("t",key,new byte[]{9},0); break;
                        case "twice": tx.Insert("t",key,(byte)9); tx.Insert("t",Key(20,1),(byte)9); break;
                    }
                    if(edit=="rollback")tx.Rollback();else tx.Commit();
                }
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("t","donor");
                    tx.RestoreTableFromTheOtherFile("t","donor",true);
                    tx.Commit();
                }
                using var append=db.GetTransaction();
                append.Insert("t",Key(branch,5),(byte)5);
                append.Commit();
            }
            var bytes=File.ReadAllBytes(path);
            using var next=new DBreezeEngine(home);
            using var read=next.GetTransaction();
            var found=new List<string>();
            foreach(byte first in new byte[]{10,20})
            foreach(byte last in new byte[]{3,4,5}){
                var row=read.Select<byte[],byte>("t",Key(first,last));
                if(row.Exists)found.Add($"{first}.{last}={row.Value}");
            }
            var rows=read.SelectForward<byte[],byte>("t").Select(r=>$"{r.Key[0]}.{r.Key[^1]}={r.Value}");
            Console.WriteLine($"restore-branches {width} {edit} {branch} {read.Count("t")} {string.Join(",",found)} {string.Join(",",rows)} {Convert.ToHexString(bytes)}");
        }
    }

    public static void NodeReservations(){
        foreach(bool append in new[]{false,true})
        foreach(int n in new[]{0,1,2,3,4,5,8,9,16,17,32,33,64,65,128,129,255,256}){
            var home=Path.Combine(MemoryIsolation.Folder,$"reserve-{append}-{n}");
            string path;
            using(var db=new DBreezeEngine(home)){
                using var tx=db.GetTransaction();
                if(append)tx.Technical_SetTable_OverwriteIsNotAllowed("t");
                if(n==0)tx.Insert<byte[],byte>("t",[],42);
                for(int i=0;i<n;i++)tx.Insert<byte[],byte>("t",[(byte)i],(byte)i);
                tx.Commit();
                path=db.Scheme.GetTablePathFromTableName("t");
            }
            Console.WriteLine($"slots {append} {n} {Convert.ToHexString(File.ReadAllBytes(path))}");
        }
    }

    public static void Run(string rootFolder){
        if(ReferenceIdentity.HasV1Fixes)RestoreCases();
        else RestoreOnly();

        if(rootFolder!=null) {
            RootLinks(rootFolder);
            InteriorLinks(rootFolder+"-interior");
            MemoryLinks(rootFolder+"-splits.txt");
        }
        using(var db=new DBreezeEngine(MemoryIsolation.Configuration()))Series("m",db);
        string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,"mutate")).FullName;
        using(var disk=new DBreezeEngine(folder))Series("d",disk);
        using var remoteHandler=new RemoteTablesHandler(Path.Combine(folder,"remote"));
        using(var remote=new DBreezeRemoteEngine(new DBreezeConfiguration{
            Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=new LocalRemote(remoteHandler),
            DBreezeDataFolderName="mutatedb"}))Series("r",remote);
    }

    static void DirectHistory(DBreezeEngine db){
        foreach(int count in new[]{1,2,3,7,9,16,17,31,32,33,64,127})
        foreach(int length in new[]{1,27,28,29,30,31,32,64,133,242,243,244,251,260,512})
        for(int mode=0;mode<3;mode++){
            string name=$"history{count}x{length}x{mode}";
            using var tx=db.GetTransaction();
            void Probe(string phase){
                string result;
                try{result=tx.SelectDirect<byte[],byte[]>(name,[0]).Exists?"hit":"miss";}
                catch(Exception e){result=e.GetType().Name;}
                Console.WriteLine($"main-history {count} {length} {mode} {phase} {result}");
            }
            for(int i=1;i<=count;i++)tx.Insert(name,new byte[]{(byte)i},new byte[]{88});
            tx.Commit();
            Probe("seed");
            void Change(){
                if(mode==2)tx.Technical_SetTable_OverwriteIsNotAllowed(name);
                tx.Insert(name,new byte[]{mode==1?(byte)(count+1):(byte)1},new byte[length]);
            }
            Change();
            Probe("draft");
            tx.Rollback();
            Probe("rollback");
            Change();
            tx.Commit();
            Probe("write");
            for(int i=count+1;i>1;i--)tx.RemoveKey(name,new byte[]{(byte)i});
            tx.Commit();
            Probe("removed");
            tx.InsertDataBlock(name,null,new byte[256]);
            tx.Commit();
            Probe("block");
            tx.RemoveAllKeys(name,false);
            tx.Commit();
            Probe("empty");
            tx.Insert(name,new byte[]{1},new byte[]{1});
            tx.Commit();
            Probe("refill");
        }
    }

    // Each run starts with a new table. Keep the original write handle
    // rooted even after commit to distinguish close and garbage collection.
    static void HandleSeries(string medium,DBreezeEngine db){
        for(int mode=0;mode<4;mode++)for(int close=0;close<3;close++)for(int action=0;action<4;action++){
            string name=$"handle{mode}{close}{action}";
            NestedTable first;
            using(var tx=db.GetTransaction()){
                first=tx.InsertTable(name,0,0);
                first.Insert(1,111);
                if(mode==0||mode==1)first.Dispose();
                tx.Commit();
            }
            NestedTable flagged;
            using(var tx=db.GetTransaction()){
                flagged=tx.InsertTable(name,0,0);
                flagged.Technical_SetTable_OverwriteIsNotAllowed();
                if(action>1)flagged.Insert(2,222);
                if(mode==1||mode==3)first.Dispose();
                if(close==1)flagged.CloseTable();
                if(close==2)flagged.Dispose();
                if(action%2==0)tx.Commit();else tx.Rollback();
            }
            using var control=db.GetTransaction();
            using var sub=control.InsertTable(name,0,0);
            var prior=sub.Select<int,int>(1).LinkToValue;
            sub.Insert(1,333,out var p);
            Console.WriteLine($"handle {medium} {mode} {close} {action} {(p.SequenceEqual(prior)?1:0)} {(sub.Select<int,int>(2).Exists?1:0)}");
            GC.KeepAlive(first);GC.KeepAlive(flagged);
        }
    }

    // The Rust reader reopens these exact .NET files. A different
    // packing of the root can change the outcome of an invalid link.
    static void RootLinks(string folder){
        int[] counts=[1,8,16,24,32,33,37,64,128,255];
        using(var db=new DBreezeEngine(folder)){
            foreach(int n in counts){
                using var tx=db.GetTransaction();
                for(int i=1;i<=n;i++)tx.Insert("root"+n,new byte[]{(byte)i},i);
                tx.Commit();
            }
        }
        using var reader=new DBreezeEngine(folder);
        using var read=reader.GetTransaction();
        foreach(int n in counts){
            string name="root"+n;
            if(read.Count(name)!=(ulong)n)throw new Exception(name);
            foreach(byte[] input in new byte[][]{[],[0],new byte[8],new byte[17]}){
                string result;
                try{result=read.SelectDirect<byte[],int>(name,input).Exists?"hit":"miss";}
                catch(ArgumentOutOfRangeException){result="ArgumentOutOfRangeException";}
                Console.WriteLine($"main-root {n} {input.Length} {result}");
            }
        }
    }

    // Every offset is relative to the same committed file in both readers.
    // Only read locations whose value lengths are bounded for this layout.
    static void InteriorLinks(string path) {
        int[] counts = [1,8,16,24,32,33,37,64,128,255];
        var files = new List<string>();
        using (var seed = new DBreezeEngine(path)) {
            foreach (bool child in new[]{false,true}) foreach(int n in counts) {
                string name = (child ? "sub" : "top") + n;
                using var tx = seed.GetTransaction();
                using (var t = child ? tx.InsertTable(name,0,0) : null) {
                    for(int i=1;i<=n;++i) {
                        if (child) t.Insert(new byte[]{(byte)i},i);
                        else tx.Insert(name,new byte[]{(byte)i},i);
                    }
                }
                tx.Commit();
                files.Add(seed.Scheme.GetTablePathFromTableName(name));
            }
        }
        int[] offsets = [4,5,6,7,8,..Enumerable.Range(30,32)];
        foreach(string file in files) {
            var bytes = File.ReadAllBytes(file);
            foreach (int i in offsets) {
                uint size = System.Buffers.Binary.BinaryPrimitives.ReadUInt32BigEndian(bytes.AsSpan(i+3));
                if (size>65536 && size<0x80000000) throw new InvalidDataException($"Unbounded sample {i} {size}");
            }
        }
        using var db = new DBreezeEngine(path);
        foreach (bool child in new[]{false,true}) foreach(int n in counts) {
            string label = child ? "child" : "main";
            string name = (child ? "sub" : "top") + n;
            using var tx = db.GetTransaction();
            using var t = child ? tx.SelectTable(name,0,0) : null;
            foreach (int i in offsets) {
                static string Describe(Func<string> read) {
                    try{return read();}catch(Exception e){return e.GetType().Name;}
                }
                byte[] link = [(byte)i];
                string result = Describe(()=>{
                    var row = child ? t.SelectDirect<byte[],byte[]>(link) : tx.SelectDirect<byte[],byte[]>(name,link);
                    if (!row.Exists) return "miss";
                    return $"hit {Describe(()=>Hex(row.Key))} {Describe(()=>Hex(row.Value))}";
                });
                Console.WriteLine($"{label}-interior {n} {i} {result}");
            }
        }
    }

    // A noncanonical link can interpret the node offset as a value length.
    // Read the root independently before any such probe.
    static uint RootAddress(DBreezeEngine db, string name) {
        using var tx = db.GetTransaction();
        const System.Reflection.BindingFlags flags = System.Reflection.BindingFlags.Instance |
            System.Reflection.BindingFlags.NonPublic;
        var trie=tx.GetType().GetMethod("GetWriteTableFromBuffer",flags).Invoke(tx,[name]);
        var storage=(IStorage)trie.GetType().GetField("Storage",flags).GetValue(trie);
        byte[] root=storage.Table_Read(false,0L,7);
        if (root[2] != 0) throw new InvalidDataException($"Large MEMORY node for {name}");
        return System.Buffers.Binary.BinaryPrimitives.ReadUInt32BigEndian(root.AsSpan(3));
    }

    static string ReadLink(DBreeze.Transactions.Transaction tx, NestedTable t, string name, int i) =>
        ReadLink(tx,t,name,[(byte)i]);

    static string ReadLink(DBreeze.Transactions.Transaction tx, NestedTable t, string name, byte[] link) {
        static string Describe(Func<string> read) {
            try{return read();}catch(Exception e){return e.GetType().Name;}
        }
        return Describe(()=>{
            var row = t != null ? t.SelectDirect<byte[],byte[]>(link) : tx.SelectDirect<byte[],byte[]>(name,link);
            if (!row.Exists) return "miss";
            return $"hit {Describe(()=>Hex(row.Key))} {Describe(()=>Hex(row.Value))}";
        });
    }

    // Root offsets do not expose the directory in 1.145. Always read real
    // links as positive controls, including every row in the adjacent slots.
    static void CheckLink(DBreeze.Transactions.Transaction tx, NestedTable child,
                          string table, Row<byte[],byte[]> row){
        if(!row.Exists)throw new InvalidDataException("Missing positive link control");
        var link=row.LinkToValue;
        var direct=child==null ? tx.SelectDirect<byte[],byte[]>(table,link) : child.SelectDirect<byte[],byte[]>(link);
        if(direct?.Exists!=true || !direct.Key.SequenceEqual(row.Key) || !direct.Value.SequenceEqual(row.Value))
            throw new InvalidDataException($"SelectDirect disagrees with the indexed row in {table}");
    }

    static string SiblingLinks(DBreeze.Transactions.Transaction tx, NestedTable sub, string name){
        if(!ReferenceIdentity.HasV1Fixes)return "";
        if(sub==null){
            CheckLink(tx,null,name,tx.Select<byte[],byte[]>(name,[128,0,0,0]));
            return " parent";
        }
        var values=new List<string>();
        foreach(var row in sub.SelectForward<byte[],byte[]>()){
            CheckLink(tx,sub,name,row);
            values.Add($"{Hex(row.Key)}={Hex(row.Value)}");
        }
        return " ["+string.Join("|",values)+"]";
    }

    // At offset 2 the upper half of the root address becomes the key
    // length, the lower half the high word of the value length. Align
    // both halves so the read traverses the actual generation chain.
    public static void DeepPrefixes(int depth) {
        if(depth<1 || depth>65534)throw new ArgumentOutOfRangeException(nameof(depth));
        foreach(bool child in new[]{false,true})
        foreach(bool terminal in new[]{true,false}){
            using var db=new DBreezeEngine(MemoryIsolation.Configuration());
            string name=child?"child":"main";
            byte[] key=new byte[depth+1];
            for(int i=0;i<depth;i++)key[i]=(byte)(i*13+(i>>10));
            key[^1]=1;
            byte[] first=terminal?key[..^1]:key.ToArray();
            key[^1]=2;
            int fixedBytes=16*depth+(terminal?82:90)+(child?89:0);
            int target=((fixedBytes+4096)/65537+1)*65537;
            var data=Enumerable.Repeat((byte)0xab,target-fixedBytes).ToArray();
            using(var tx=db.GetTransaction()){
                using(var t=child?tx.InsertTable(name,0,0):null){
                    if(child){t.Insert(first,data);t.Insert(key,new byte[]{3,4,5});}
                    else {tx.Insert(name,first,data);tx.Insert(name,key,new byte[]{3,4,5});}
                }
                tx.Commit();
            }
            uint actual=RootAddress(db,name);
            if(actual!=target)throw new InvalidDataException($"Review {name} depth {depth}, terminal {terminal}, expected {target}, got {actual}");
            using var read=db.GetTransaction();
            using var sub=child?read.SelectTable(name,0,0):null;
            if(ReferenceIdentity.HasV1Fixes){
                foreach(var k in new[]{first,key})
                    CheckLink(read,sub,name,child?sub.Select<byte[],byte[]>(k):read.Select<byte[],byte[]>(name,k));
            }
            foreach(int offset in new[]{0,2,4,5,6})
                Console.WriteLine($"{name}-prefix {depth} {(terminal?1:0)} {offset} {ReadLink(read,sub,name,offset)}");
        }
    }

    public static void DirectReservations(string home) {
        foreach(string medium in new[]{"m","d","r"}){
            string path=Path.Combine(home,medium);
            using var store=new ScanStore(medium=="m"?"memory":medium=="r"?"remote="+path:path);
            var db=store.Engine;
            const string name="held";
            var link=new byte[8];
            using(var seed=db.GetTransaction()){
                seed.Insert(name,1,7);
                seed.Commit();
                // A guarded record declaring 256 bytes with just one byte at EOF.
                var block=seed.InsertDataBlock(name,null,Convert.FromHexString("0000000100000100EFAC"));
                System.Buffers.Binary.BinaryPrimitives.WriteUInt64BigEndian(link,
                    System.Buffers.Binary.BinaryPrimitives.ReadUInt64BigEndian(block)+1);
                seed.Commit();
            }
            foreach(string kind in new[]{"none","other","exact","mask","write","wildwrite"})
            foreach(bool commit in new[]{false,true}){
                using(var tx=db.GetTransaction()){
                    void Sample(string phase)=>Console.WriteLine($"main-reservation {medium} {kind} {commit} {phase} {ReadLink(tx,null,name,link)}");
                    Sample("before");
                    if(kind=="other")tx.SynchronizeTables("other");
                    if(kind=="exact")tx.SynchronizeTables(name);
                    if(kind is "mask" or "wildwrite")tx.SynchronizeTables("he*");
                    Sample("reserved");
                    if(kind is "write" or "wildwrite")tx.Insert(name,1,8);
                    Sample("draft");
                    if(commit)tx.Commit();else tx.Rollback();
                    Sample("finished");
                    tx.Commit();
                    Sample("empty");
                }
                using var fresh=db.GetTransaction();
                Console.WriteLine($"main-reservation {medium} {kind} {commit} released {ReadLink(fresh,null,name,link)}");
            }
        }
    }

    public static void RemovalRuns() {
        foreach (bool child in new[]{false,true})
        foreach (bool clear in new[]{false,true}) {
            using var db = new DBreezeEngine(MemoryIsolation.Configuration());
            string name=(child?"child":"main")+"-runs", kind=clear?"clear":"pairs";
            using var tx=db.GetTransaction();
            const int size=4100;
            static byte[] Key(int i)=>[(byte)(i>>8),(byte)i];
            using (var t=child?tx.InsertTable(name,0,0):null) {
                for(int i=0;i<(clear?1:size);++i) {
                    if(child)t.Insert(Key(i),i+1);
                    else tx.Insert(name,Key(i),i+1);
                }
            }
            tx.Commit();
            int done=0;
            foreach(int count in new[]{255,256,257,511,512,513,1024,1025,2049}) {
                using (var t=child?tx.InsertTable(name,0,0):null) {
                    for(;done<count;done++) {
                        if(clear) {
                            if(child){t.RemoveAllKeys();t.Insert(Key(done+1),done+2);}
                            else {tx.RemoveAllKeys(name,false);tx.Insert(name,Key(done+1),done+2);}
                        } else {
                            // Alternate ends. Successive pairs have different strides.
                            if(child){t.RemoveKey(Key(done));t.RemoveKey(Key(size-1-done));}
                            else {tx.RemoveKey(name,Key(done));tx.RemoveKey(name,Key(size-1-done));}
                        }
                    }
                }
                tx.Commit();
                using var sub=child?tx.SelectTable(name,0,0):null;
                ulong expected=(ulong)(clear?1:size-count*2);
                if ((child?sub.Count():tx.Count(name))!=expected)
                    throw new InvalidDataException($"Review {name} {kind} {count} remaining rows");
                if(ReferenceIdentity.HasV1Fixes){
                    var sample=Key(count);
                    CheckLink(tx,sub,name,child?sub.Select<byte[],byte[]>(sample):tx.Select<byte[],byte[]>(name,sample));
                }
                foreach(int offset in new[]{0,1,4,5,6})
                    Console.WriteLine($"{name} {kind} {count} {offset} {ReadLink(tx,sub,name,offset)}");
            }
        }
    }

    public static void SiblingEdits() {
        using var db = new DBreezeEngine(MemoryIsolation.Configuration());
        foreach(uint high in new uint[]{1,3,7,255})
        foreach(var (kind,plan) in new (string,string)[]{
            ("move", "A0 B0|A0x|B0x|B0y A0y|A0s B0s"),
            ("before", "A0 A0x B0|A0y B0x|A0s B0y"),
            ("low", "B0 B0x|A0 B0y|A0x"),
            ("chain", "A0 B0 A0x B0x A0y B0y|B0z A0z"),
            ("del", "A0 B0 A1 B1|B0- A1-|A0- B1-|A1 B1|B0 A0"),
            ("one", "A0 B0|A0-|A0|B0-|B0"),
            ("empty", "A0 A0- B0|A0 B0-|B0"),
            ("reuse", "B0|B0-|A0 B0|A0- B0-|B0 A0"),
            ("clear", "A0 B0 A1 B1 B2 A2|A!|B!|B3 A3|A0 B0"),
            ("both", "A0 B0 A1 B1|B! A! B0 A0|A1 B1"),
            ("turn", "A0 B0 A0- A0 B0- B0|A0- A0 B0- B0"),
            ("versions", "A0 B0 A1 B1|A0x B0x|A0- B0-|A0 B0|A! B!|A1 B1"),
            ("mix", "B0 B1|A0 A1 B0x|A1x B1-|A! B0-|B0 A0 A1 B1"),
            ("branch", "A0 B0 A1 B1 A2 B2 A3 B3|A0- B1- B2- A3-|B0x A1x|A! B!|A1 B1"),
            ("triple", "A0 C0 B0|B0x C0x A0x|C0- B! A0-|A0 B0 C0"),
            ("stages", "B0 B0x|C0 C0x B0-|A0 B0 C!|B0x C0 A!|A1 B1 C1"),
            ("clash", "A0 A1 B0 C0|C0x A0- B0y|C0- A0 B0-|C1 B1 A!|A0 B0 C0"),
            ("repeat", "B0 B0|B0 A0|B0 A0"),
            ("inplace", "A0 B0|B0 A0|A0 B0 A1 B1|B0 A0 B1 A1 B2 A2"),
            ("alternate", "A0 B0|A0+ B0|A0 B0+|A0+ B0+|A0 B0"),
            ("flags", "A0+ B0|A1+ B1|A2 B2+|B3+ A3+|A0x B0x"),
            ("flagremove", "A0 B0 A1 B1|A0-+ B0-|B1-+ A1-+|A0 B0|A!+ B!|A1 B1"),
            ("flagclear", "A0 B0 A1 B1|A!+ B!+|A1 B1|A! B!|B0+ A0"),
            ("beforeflag", "B0+|B0+|B1+ A0|A0+ B0x|B0+ A0"),
            ("flagfirst", "A0 B0|A0+ A1 B0+ B1|A2 A3+ B2+ B3|A0x B0x"),
            ("flaglast", "A0 B0|A1 A0+ B1 B0+|B0+ B2 A0 A2+|A1 B1"),
            ("flagthree", "A0 C0 B0|C0+ B0 A0|A0+ C0 B0+|B1 A1 C1+|A!+ C! B!+"),
        }){
            bool three=plan.Contains('C');
            if(three && high==1)continue;
            string name=$"sibling-edits-{high}-{kind}";
            uint Slot(char id)=>id=='A'?high:id=='B'?0:high/2;
            int pass=0;
            foreach(string batch in plan.Split('|')){
                using(var tx=db.GetTransaction()){
                    foreach(string token in batch.Split(' ')){
                        bool append=token.EndsWith('+');
                        string change=append?token[..^1]:token;
                        char id=change[0];
                        using var t=tx.InsertTable(name,0,Slot(id));
                        if(append)t.Technical_SetTable_OverwriteIsNotAllowed();
                        if(change[1]=='!'){t.RemoveAllKeys();continue;}
                        int n=change[1]-'0';
                        byte[] key=[(byte)(1+n/2),(byte)n];
                        char op=change[^1];
                        if(op=='-'){t.RemoveKey(key);continue;}
                        int length=op switch{'x'=>19,'y'=>51,'z'=>89,'s'=>5,_=>4};
                        t.Insert(key,Enumerable.Repeat((byte)(id+n),length).ToArray());
                    }
                    tx.Commit();
                }
                using var read=db.GetTransaction();
                foreach(char id in three?"PABC":"PAB"){
                    using var t=id=='P'?null:read.SelectTable(name,0,Slot(id));
                    string group=id=='P'?"main-sibling-edits":"child-sibling-edits";
                    ulong count=t==null?read.Count(name):t.Count();
                    foreach(int offset in new[]{0,1,4,5,6})
                        Console.WriteLine($"{group} {high} {kind} {pass} {id} {offset} {count} {ReadLink(read,t,name,offset)}{(offset==0?SiblingLinks(read,t,name):"")}");
                }
                pass++;
            }
        }
    }

    public static void SiblingSlots() {
        using var db=new DBreezeEngine(MemoryIsolation.Configuration());
        foreach(uint high in new uint[]{1,3,7,255,603,604,16384})
        foreach(var (kind,plan) in new (string,string)[]{
            ("pair","AB"), ("split","A B"), ("zigzag","ABABBA"), ("again","AAB"),
            ("cycles","AB BA ABAB A B"), ("grow","B A"), ("grow-once","BA"),
            ("expand","BA AB BAAB A B"), ("three","ACB BCA CABAC C B A"),
            ("steps","BCA ABC"), ("later","B C A ABC")
        }){
            bool three=plan.Contains('C');
            if(high==1 && three)continue;
            if(high>255 && kind!="grow-once")continue;
            string name=$"sibling{high}-{kind}";
            uint Slot(char id)=>id=='A'?high:id=='B'?0:high/2;
            var counts=new int[3];
            int pass=0;
            foreach(var batch in plan.Split(' ')){
                using(var tx=db.GetTransaction()){
                    foreach(var id in batch){
                        using var t=tx.InsertTable(name,0,Slot(id));
                        int n=counts[id-'A']++;
                        t.Insert(new byte[]{(byte)(1+n/2),(byte)n},(int)id*100+n);
                    }
                    tx.Commit();
                }
                if(counts[0]==0 || counts[1]==0){pass++;continue;}
                using var read=db.GetTransaction();
                foreach(char id in three?"PABC":"PAB"){
                    using var t=id=='P'?null:read.SelectTable(name,0,Slot(id));
                    if(t!=null && t.Count()!=(ulong)counts[id-'A'])
                        throw new InvalidDataException($"Review {name} {pass} {id} count");
                    string group=id=='P'?"main-sibling":"child-sibling";
                    foreach(int offset in new[]{0,1,4,5,6})
                        Console.WriteLine($"{group} {high} {kind} {pass} {id} {offset} {ReadLink(read,t,name,offset)}{(offset==0?SiblingLinks(read,t,name):"")}");
                }
                pass++;
            }
        }
    }

    public static void LongBatches() {
        using var db = new DBreezeEngine(MemoryIsolation.Configuration());
        foreach (var (child,slot) in new[]{(false,0u),(true,0u),(true,1u),(true,2u),(true,3u),(true,7u),(true,31u),(true,255u)})
        foreach (bool varied in new[]{false,true}) {
            string name = (child ? "child" : "main") + (varied ? "-varied" : "-fixed") + (slot==0 ? "" : $"-{slot}");
            byte[] first = null;
            for (int i=0; i<(slot==0 ? 1026 : 258); ++i) {
                byte[] link;
                byte[] key=[(byte)(i>>8),(byte)i];
                byte[] value=varied ? Enumerable.Repeat((byte)(65+i%26),1+i%7).ToArray() : [1,2,3,4];
                using (var tx=db.GetTransaction()) {
                    using (var t=child ? tx.InsertTable(name,0,slot) : null) {
                        if (child) {
                            if (varied && i%5==1) t.Technical_SetTable_OverwriteIsNotAllowed();
                            t.Insert(key,value,out link);
                        } else tx.Insert(name,key,value,out link);
                    }
                    tx.Commit();
                }
                if (i==0) first=link;
                int count=i+1;
                bool sample = slot==0 ? count is 256 or 257 or 258 or 513 or 514 or 1025 or 1026
                                      : count is 1 or 2 or 9 or 256 or 257 or 258;
                if (!sample && !(child && slot==0 && count<=16)) continue;
                if (RootAddress(db,name)>65536) throw new InvalidDataException(name);
                using var reader=db.GetTransaction();
                using var table=child ? reader.SelectTable(name,0,slot) : null;
                foreach (int offset in new[]{0,1,4,5,6}) {
                    if (sample) Console.WriteLine($"{name} {count} {offset} {ReadLink(reader,table,name,offset)}");
                    if (child) Console.WriteLine($"parent-{name} {count} {offset} {ReadLink(reader,null,name,offset)}");
                }
                if (sample) {
                    Console.WriteLine($"{name} {count} first {ReadLink(reader,table,name,first)}");
                    Console.WriteLine($"{name} {count} last {ReadLink(reader,table,name,link)}");
                }
            }
        }
    }

    static void MemoryLinks(string file) {
        const int splitBase = 1000, cycleBase = 2000, reserveBase = 3000;
        const int appendBase=4000, laterBase=5000, singleBase=6000, widthBase=7000;
        const int growBase=8000, moveBase=9000, repeatBase=10000;
        const int deleteBase=11000, refillBase=12000, replaceBase=13000;
        const int emptyBase=14000, restartBase=15000;
        const int clearBase=16000, reloadBase=17000;
        const int payloadBase=18000;
        var splits = File.ReadAllLines(file)
            .Select(line => line.Split(' ').Select(key => Convert.FromHexString(key)).ToArray()).ToArray();
        int[] counts = [1,8,16,24,32,33,37,64,128,255];
        var cases = counts.Select(n => (n, address:0))
            .Concat(new[]{(1,192),(1,65536),(1,256),(1,257)})
            .Concat(Enumerable.Range(splitBase,splits.Length).Select(i => (i,0)))
            .Concat(Enumerable.Range(cycleBase,splits.Length).Select(i => (i,0)))
            .Concat(Enumerable.Range(reserveBase,splits.Length).Select(i => (i,0)))
            .Concat(new[]{appendBase,laterBase,singleBase,growBase,moveBase,repeatBase,
                          deleteBase,refillBase,replaceBase,emptyBase,restartBase,clearBase,reloadBase}.SelectMany(b =>
                Enumerable.Range(0,splits.Length).Where(i=>b>=growBase || splits[i].Length<=256).Select(i=>(b+i,0))))
            .Concat(new[]{(emptyBase+999,0),(restartBase+999,0),(clearBase+999,0),(reloadBase+999,0)})
            .Concat(Enumerable.Range(payloadBase,6).Select(i=>(i,0)))
            .Concat(new[]{31,32,33,37,38,39,63,64,65,128,255}.Select(i=>(widthBase+i,0))).ToArray();
        using var db = new DBreezeEngine(MemoryIsolation.Configuration());
        {
            foreach (bool child in new[]{false,true}) foreach(var (n,address) in cases) {
                if (child && n>=widthBase && n<growBase) continue;
                string name = (child ? "sub" : "top") + n + "-" + address;
                if (address != 0) {
                    using var tx = db.GetTransaction();
                    using (var t = child ? tx.InsertTable(name,0,0) : null) {
                        // 64-byte header, one protocol-0 record, and for a child
                        // the parent record (75) and nested leaf (14).
                        byte[] payload=new byte[address - (child ? 161 : 72)];
                        if (child) t.Insert(new byte[]{1},payload);
                        else tx.Insert(name,new byte[]{1},payload);
                    }
                    tx.Commit();
                } else if (n >= payloadBase) {
                    // Offset 2 decodes the upper and lower halves of the root
                    // address as the key length and the high word of the value
                    // length. Keep both bounded and read across the split.
                    int units = ((n-payloadBase)%3) switch { 0=>16, 1=>17, _=>32 };
                    int length = units*65537 - (child ? 195 : 106);
                    int second = n>=payloadBase+3 ? length/2 : 0;
                    byte[] data = new byte[length+3];
                    for(int i=0;i<data.Length;++i) data[i]=(byte)(i*13+(i>>10));
                    using var tx = db.GetTransaction();
                    using (var t = child ? tx.InsertTable(name,0,0) : null) {
                        void Put(byte key, byte[] bytes) {
                            if(child) t.Insert(new byte[]{1,key},bytes);
                            else tx.Insert(name,new byte[]{1,key},bytes);
                        }
                        Put(1, data[..(length-second)]);
                        Put(2, data[(length-second)..]);
                    }
                    tx.Commit();
                    if (second!=0) {
                        if(child) {
                            using var t=tx.InsertTable(name,0,0);
                            t.Insert(new byte[]{1,3},new byte[]{7});
                        } else tx.Insert(name,new byte[]{1,3},new byte[]{7});
                        tx.Commit();
                    }
                } else if (n >= deleteBase) {
                    byte[][] keys = n%1000==999 ? [new byte[]{1}] : splits[n%1000];
                    using var tx = db.GetTransaction();
                    // The middle commit of refill has no appended records.
                    int rounds = n>=refillBase && n<replaceBase || n>=restartBase && n<clearBase || n>=reloadBase ? 3 : 2;
                    for (int round=0; round<rounds; round++) {
                        using (var t = child ? tx.InsertTable(name,0,0) : null) {
                            if(round==1 && n>=clearBase) {
                                if(child)t.RemoveAllKeys();
                                else tx.RemoveAllKeys(name,false);
                            } else for (int i=0; i<keys.Length; i++) {
                                if (round!=0 && n<emptyBase && i%3!=0) continue;
                                if (round==1) {
                                    if (child) t.RemoveKey(keys[i]);
                                    else tx.RemoveKey(name,keys[i]);
                                    if (n<replaceBase || n>=emptyBase) continue;
                                }
                                int value = round==0 ? i+1 : -i-1;
                                if (child) t.Insert(keys[i],value);
                                else tx.Insert(name,keys[i],value);
                            }
                        }
                        tx.Commit();
                    }
                } else if (n >= reserveBase && n < appendBase || n >= growBase) {
                    var keys = splits[n%1000];
                    using var tx = db.GetTransaction();
                    int rounds = n>=growBase ? 2 : 3;
                    for(int round=0; round<rounds; round++) {
                        using (var t = child ? tx.InsertTable(name,0,0) : null) {
                            if(n>=moveBase && n<repeatBase && round==1) {
                                if(child)t.Technical_SetTable_OverwriteIsNotAllowed();
                                else tx.Technical_SetTable_OverwriteIsNotAllowed(name);
                            }
                            for(int i=0; i<keys.Length; i++) {
                                if (round==1 && i%3==2 || round==2 && i%3!=0) continue;
                                int length = round switch {0 => 20, 1 => i%8, _ => 16};
                                if(n>=growBase && (n<moveBase || n>=repeatBase)) length = round==0 ? 1 : 16;
                                var bytes = Enumerable.Repeat((byte)(i+round+1),length).ToArray();
                                if (child) t.Insert(keys[i],bytes);
                                else tx.Insert(name,keys[i],bytes);
                                if(n>=repeatBase && round==1 && i%3==0) {
                                    if(child)t.Insert(keys[i],new byte[31]);
                                    else tx.Insert(name,keys[i],new byte[31]);
                                }
                            }
                        }
                        tx.Commit();
                    }
                } else {
                    int sequence = n % 1000;
                    byte[][] keys = n >= splitBase && n < widthBase ? splits[sequence] :
                        Enumerable.Range(1,sequence).Select(i => new byte[]{(byte)i}).ToArray();
                    int step = n >= cycleBase && n < singleBase ? Math.Min(1 + sequence%6, keys.Length-1) : keys.Length;
                    if (keys.Length > 256) step = Math.Max(step,(keys.Length+255)/256);
                    if (step < 1) throw new InvalidDataException("Empty MEMORY batch");
                    for(int start=0; start<keys.Length; start+=step) {
                        bool disable = n>=appendBase && start==(n>=laterBase && n<singleBase ? step : 0);
                        using var tx = db.GetTransaction();
                        using (var t = child ? tx.InsertTable(name,0,0) : null) {
                            if(disable){
                                if(child)t.Technical_SetTable_OverwriteIsNotAllowed();
                                else tx.Technical_SetTable_OverwriteIsNotAllowed(name);
                            }
                            for (int i=start; i<Math.Min(start+step,keys.Length); ++i) {
                                if (child) t.Insert(keys[i],i+1);
                                else tx.Insert(name,keys[i],i+1);
                            }
                        }
                        tx.Commit();
                    }
                }
                if (address != 0 || n >= cycleBase) {
                    uint actual = RootAddress(db,name);
                    uint limit = n>=payloadBase ? 32u*65537
                        : n>=moveBase && n<repeatBase && splits[n%1000].Length>256 ? 1048576u
                        : n>=growBase && n%1000!=999 && splits[n%1000].Length>256 ? 262144u
                        : n>=appendBase ? 65536u : n >= cycleBase && splits[n-(n>=reserveBase ? reserveBase : cycleBase)].Length>256
                        ? 262144u : 8192u;
                    if (n>=payloadBase && actual!=65537u*(((n-payloadBase)%3) switch {0=>16u,1=>17u,_=>32u}))
                        throw new InvalidDataException($"Unexpected large MEMORY node {name}: {actual}");
                    if (address != 0 ? actual != address : actual > limit)
                        throw new InvalidDataException($"MEMORY node address changed for {name}, offset {actual}, limit {limit}");
                }
            }
        }
        // Offsets 4..6 use part of the node address as protocol/key length.
        // At 7..8 the length uses the row count, which is at most 255.
        // At 30..57 it is taken from the zero padding following the signature.
        int[] offsets = [4,5,6,7,8,..Enumerable.Range(30,28)];
        foreach (bool child in new[]{false,true}) foreach(var (n,address) in cases) {
            if (child && n>=widthBase && n<growBase) continue;
            string label = child ? "child" : "main";
            string name = (child ? "sub" : "top") + n + "-" + address;
            using var tx = db.GetTransaction();
            using var t = child ? tx.SelectTable(name,0,0) : null;
            int[] selected = n >= payloadBase ? [0,2,4,5,6] : n >= cycleBase ? [0,1,4,5,6] : n >= splitBase ? [4,5,6] : address switch {
                192 => [1], 65536 => [2], 256 => [3], 257 => [6], _ => offsets
            };
            foreach (int i in selected) {
                string result = ReadLink(tx,t,name,i);
                Console.WriteLine($"{label}-memory {(address == 0 ? n : -address)} {i} {result}");
            }
        }
    }

    // Each address names bytes in a dynamic block with a leading guard byte.
    // Publish the index first so the next commit adds only block bytes.
    static void DirectHeaders(string medium, DBreezeEngine db){
        string[] samples=[
            "00000200000002CAFEABCD",
            "0100020000000200000002CAFEABCD",
            "0100020000000200000001CAFEABCD",
            "0100020000000200001000CAFEABCD",
            "000002FFFFFFFFCAFE",
            "0100028000000000000000CAFE",
            "00000100000000CA",
            "00000000000000AA",
            "0200020000000200000002CAFEABCD",
            "FF00020000000000000000CAFE",
            "0200028000000000000000CAFE",
            "00006800000001CACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACA0A",
            "0100650000000100000002EFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFAC",
            "0500650000000100000002EFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFEFAC",
            "00000100000100EFACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACACAC",
            "",
            "00",
            "0001",
            "00FFFF",
            "00000100",
            "0000010000",
            "000001000000",
            "0100",
            "0100F1",
            "01000000000000",
            "01000000000000000000",
            "0100000000000000000000",
            "00000000000000",
            "00000100000000",
            "00000200000000CC",
            "00000500000002CCDD",
            "00000200000001CCDD",
            "00000200000002CCDDEE",
            "00000000000001",
            "0100000000000100000001",
            "0200",
            "02",
            "00000080",
            "FFFFFFFF",
            "00008000000000AB",
            "00000100001000DEAD",
            "0100010000100000001000DEAD",
            "00006800000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
            "00006900000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
            "0100640000000200000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
            "0100650000000200000002AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFA",
            "00000100000FF8CC",
            "00000100000FF9CC",
            "01000100000FF400000FF4CC",
            "01000100000FF500000FF5CC",
            "0000020000000101",
            "0100010000000000"
        ];
        foreach(bool child in new[]{false,true}){
            string label=child?"child":"main";
            for(int i=0;i<samples.Length;i++){
                string name=$"header{label}{i}";
                byte[] address=null;
                using(var seed=db.GetTransaction()){
                    if(child){using var sub=seed.InsertTable(name,0,0);sub.Insert(1,2);}
                    else seed.Insert(name,1,2);
                    seed.Commit();
                }
                for(int phase=0;phase<2;phase++){
                    using var tx=db.GetTransaction();
                    using(var t=child?(phase==0?tx.InsertTable(name,0,0):tx.SelectTable(name,0,0)):null){
                        if(phase==0){
                            byte[] bytes=Convert.FromHexString("00"+samples[i]);
                            byte[] block=child?t.InsertDataBlock(null,bytes):tx.InsertDataBlock(name,null,bytes);
                            ulong offset=System.Buffers.Binary.BinaryPrimitives.ReadUInt64BigEndian(block)+1;
                            address=new byte[8];
                            System.Buffers.Binary.BinaryPrimitives.WriteUInt64BigEndian(address,offset);
                        }
                        static string Describe(Func<string> read){
                            try{return read();}catch(Exception e){return e.GetType().Name;}
                        }
                        string result=Describe(()=>{
                            var row=child?t.SelectDirect<byte[],byte[]>(address):tx.SelectDirect<byte[],byte[]>(name,address);
                            if(!row.Exists)return "miss";
                            return $"hit {Describe(()=>Hex(row.Key))} {Describe(()=>Hex(row.Value))}";
                        });
                        Console.WriteLine($"{label}-header {medium} {i} {phase} {result}");
                    }
                    if(phase==0)tx.Commit();
                }
            }
        }
    }

    static void DirectLimits(string medium, DBreezeEngine db){
        foreach(bool child in new[]{false,true}){
            string label=child?"child":"main";
            foreach(int count in new[]{1,8,16,24,32,38,64,96,128,255}){
                string name=$"end{label}{count}";
                foreach(int phase in new[]{0,1,2,3}){
                    using var tx=db.GetTransaction();
                    bool draft=phase is 0 or 2;
                    using(var t=child?(draft?tx.InsertTable(name,0,0):tx.SelectTable(name,0,0)):null){
                        if(phase==0){
                            for(int i=1;i<=count;i++){
                                if(child)t.Insert(new byte[]{(byte)i},i);
                                else tx.Insert(name,new byte[]{(byte)i},i);
                            }
                        }else if(phase==2){
                            if(child)t.Insert(new byte[]{1},71);
                            else tx.Insert(name,new byte[]{1},71);
                        }
                        var found=child?t.Select<byte[],int>([1]):tx.Select<byte[],int>(name,[1]);
                        var direct=child?t.SelectDirect<byte[],int>(found.LinkToValue):tx.SelectDirect<byte[],int>(name,found.LinkToValue);
                        if(!direct.Exists||!direct.LinkToValue.SequenceEqual(found.LinkToValue))throw new Exception(name);
                        Console.WriteLine($"{label}-end {medium} {count} {phase} current {Hex(direct.Key)} {direct.Value}");
                        foreach(ulong pos in new ulong[]{0,1UL<<28,1UL<<40,int.MaxValue,long.MaxValue,1UL<<63,ulong.MaxValue}){
                            byte[] input=new byte[8];
                            System.Buffers.Binary.BinaryPrimitives.WriteUInt64BigEndian(input,pos);
                            string result;
                            try{
                                var row=child?t.SelectDirect<byte[],int>(input):tx.SelectDirect<byte[],int>(name,input);
                                result=row.Exists?"hit":"miss";
                            }catch(Exception e){result=e.GetType().Name;}
                            Console.WriteLine($"{label}-end {medium} {count} {phase} {pos} {result}");
                        }
                    }
                    if(phase==0)tx.Commit();
                    if(phase==2)tx.Rollback();
                }
            }
        }
    }

    static void DirectLinks(string medium,DBreezeEngine db){
        foreach(bool child in new[]{false,true}){
            string label=child?"child":"main";
            string table="links"+label;
            byte[][] links=new byte[6][];
            using(var tx=db.GetTransaction()){
                using(var t=child?tx.InsertTable(table,0,0):null){
                    for(int i=0;i<links.Length;i++){
                        if(child)t.Insert(Keys[i+1],Values[i],out links[i]);
                        else tx.Insert(table,Keys[i+1],Values[i],out links[i]);
                    }
                }
                tx.Commit();
            }
            foreach(bool lazy in new[]{false,true})foreach(bool draft in new[]{false,true}){
                using var tx=db.GetTransaction();
                tx.ValuesLazyLoadingIsOn=lazy;
                if(draft&&!child)tx.Insert(table,"tail",Values[4]);
                using var t=child?(draft?tx.InsertTable(table,0,0):tx.SelectTable(table,0,0)):null;
                if(child){
                    t.ValuesLazyLoadingIsOn=lazy;
                    if(draft)t.Insert("tail",Values[4]);
                }
                string header=$"{medium} {(lazy?1:0)} {(draft?1:0)}";
                void Emit(int index,string tag,byte[] address){
                    try{
                    var row=child?t.SelectDirect<string,byte[]>(address):tx.SelectDirect<string,byte[]>(table,address);
                    string link=row.Exists?(row.LinkToValue.SequenceEqual(links[index])?"canonical":
                        row.LinkToValue.SequenceEqual(address)?"input":"other"):"-";
                    Console.WriteLine($"{label}-link {header} {index} {tag} {link} {Pair(row)}");
                    }catch(Exception e) when(index==-1&&address!=null){
                        Console.WriteLine($"{label}-link {header} {index} {tag} !{e.GetType().Name}");
                    }
                }
                Emit(-1,"null",null);
                Emit(-1,"empty",[]);
                Emit(-1,"zero",new byte[16]);
                for(int i=0;i<links.Length;i++){
                    var trimmed=links[i].SkipWhile(x=>x==0).ToArray();
                    Emit(i,"short",trimmed);
                    Emit(i,"five",links[i][3..]);
                    Emit(i,"eight",links[i]);
                    Emit(i,"pad",[0,0,0,..links[i]]);
                    Emit(i,"long",[..new byte[128],..trimmed]);
                    // In C# a shift by 64 applied to a UInt64 masks to zero.
                    // Subtract one from the low octets so this aliases only
                    // the valid, known address in this disposable database.
                    var lower=System.Buffers.Binary.BinaryPrimitives.ReadUInt64BigEndian(links[i])-1;
                    var extended=new byte[9];extended[0]=1;
                    System.Buffers.Binary.BinaryPrimitives.WriteUInt64BigEndian(extended.AsSpan(1),lower);
                    Emit(i,"folded",extended);
                }
            }
            using var reader=db.GetTransaction();
            using var missing=child?reader.SelectTable(table,3,7):null;
            var absent=child?missing.SelectDirect<string,byte[]>(links[0]):reader.SelectDirect<string,byte[]>("missing-links",links[0]);
            Console.WriteLine($"{label}-link {medium} missing {Pair(absent)}");
        }
    }

    static void BoundsAfterWrite(string medium,DBreezeEngine db){
        foreach(bool child in new[]{false,true})foreach(bool lazy in new[]{false,true}){
            string label=child?"child":"main";
            string table="timing"+label+(lazy?1:0);
            void Write(int a,int b){
                using var tx=db.GetTransaction();
                if(child){
                    using var t=tx.InsertTable(table,0,0);
                    t.Insert(1,a);t.Insert(9,b);
                }else{tx.Insert(table,1,a);tx.Insert(table,9,b);}
                tx.Commit();
            }
            Write(11,99);
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=lazy;
            using var t=child?tx.SelectTable(table,0,0):null;
            if(child)t.ValuesLazyLoadingIsOn=lazy;
            var lo=child?t.Min<int,int>():tx.Min<int,int>(table);
            var hi=child?t.Max<int,int>():tx.Max<int,int>(table);
            var point=child?t.Select<int,int>(1):tx.Select<int,int>(table,1);
            var direct=child?t.SelectDirect<int,int>(point.LinkToValue):tx.SelectDirect<int,int>(table,point.LinkToValue);
            Task.Run(()=>Write(12,98)).GetAwaiter().GetResult();
            Console.WriteLine($"{label}-timing {medium} {(lazy?1:0)} {lo.Value} {hi.Value} {point.Value} {direct.Value}");
        }
    }

    static void States(string medium,DBreezeEngine db){
        foreach(bool child in new[]{false,true})foreach(bool lazy in new[]{false,true}){
            string label=child?"child":"main";
            string table="range"+label+(lazy?1:0);
            void Read(string phase,DBreeze.Transactions.Transaction tx,NestedTable t){
                tx.ValuesLazyLoadingIsOn=lazy;
                if(child)t.ValuesLazyLoadingIsOn=lazy;
                var count=child?t.Count():tx.Count(table);
                var lo=child?t.Min<string,byte[]>():tx.Min<string,byte[]>(table);
                var hi=child?t.Max<string,byte[]>():tx.Max<string,byte[]>(table);
                string header=$"{medium} {(lazy?1:0)} {phase}";
                Console.WriteLine($"{label}-bounds {header} {count} {Pair(lo)} {Pair(hi)}");
                for(int i=0;i<Keys.Length;i++){
                    var k=Keys[i];
                    var one=child?t.Select<string,byte[]>(k):tx.Select<string,byte[]>(table,k);
                    var both=child?t.Select<string,byte[]>(k,false):tx.Select<string,byte[]>(table,k,false);
                    var scoped=child?t.Select<string,byte[]>(k,true):tx.Select<string,byte[]>(table,k,true);
                    Console.WriteLine($"{label}-point {header} {i} {Pair(one)} {Pair(both)} {Pair(scoped)}");
                }
            }
            void Check(string phase){
                using var tx=db.GetTransaction();
                using var t=child?tx.SelectTable(table,0,0):null;
                Read(phase,tx,t);
            }
            Check("missing");
            using(var tx=db.GetTransaction()){
                using(var t=child?tx.InsertTable(table,0,0):null){
                    for(int i=1;i<=Values.Length;i++){
                        if(child)t.Insert(Keys[i],Values[i-1]);else tx.Insert(table,Keys[i],Values[i-1]);
                    }
                    Read("insert",tx,t);
                }
                tx.Commit();
            }
            Check("base");
            foreach(bool commit in new[]{false,true}){
                using(var tx=db.GetTransaction()){
                    using(var t=child?tx.InsertTable(table,0,0):null){
                        if(child){
                            if(ReferenceIdentity.HasV1Fixes)NullKeyProbe.RejectNull(()=>t.ChangeKey<string>("",null));
                            else t.ChangeKey<string>("",null);
                            t.ChangeKey("a","a");
                            t.ChangeKey("aa","b");
                            t.RemoveKey("🧊");t.Insert("lost",Values[4]);
                        }else{
                            if(ReferenceIdentity.HasV1Fixes)NullKeyProbe.RejectNull(()=>tx.ChangeKey<string>(table,"",null));
                            else tx.ChangeKey<string>(table,"",null);
                            tx.ChangeKey(table,"a","a");
                            tx.ChangeKey(table,"aa","b");
                            tx.RemoveKey(table,"🧊");tx.Insert(table,"lost",Values[4]);
                        }
                        Read("edit",tx,t);
                    }
                    if(commit)tx.Commit();else tx.Rollback();
                }
                Check(commit?"committed":"rolled");
            }
            foreach(bool commit in new[]{false,true}){
                using(var tx=db.GetTransaction()){
                    using(var t=child?tx.InsertTable(table,0,0):null){
                        if(child)t.RemoveAllKeys();else tx.RemoveAllKeys(table,false);
                        Read("clear",tx,t);
                    }
                    if(commit)tx.Commit();else tx.Rollback();
                }
                Check(commit?"empty":"restored");
            }
        }
    }

    public static void ClearOnly() {
        string folder = MemoryIsolation.Folder;
        using (var db = new DBreezeEngine(MemoryIsolation.Configuration())) ClearSeries("m", db);
        using (var db = new DBreezeEngine(Path.Combine(folder, "disk"))) ClearSeries("d", db);
        using var remoteHandler = new RemoteTablesHandler(Path.Combine(folder, "remote"));
        using (var db = new DBreezeRemoteEngine(new DBreezeConfiguration {
            Storage=DBreezeConfiguration.eStorage.RemoteInstance, RICommunicator=new LocalRemote(remoteHandler),
            DBreezeDataFolderName="mutatedb"
        })) ClearSeries("r", db);
        var cfg = new DBreezeConfiguration {DBreezeDataFolderName=Path.Combine(folder, "home")};
        cfg.AlternativeTablesLocations["clear*"] = Path.Combine(folder,"alternative");
        using (var db = new DBreezeEngine(cfg)) ClearSeries("a", db);
    }

    static void ClearSeries(string medium, DBreezeEngine db){
        for(int recreate=0;recreate<2;recreate++){
            using(var t=db.GetTransaction()){
                string result="ok";
                try{t.RemoveAllKeys(null,recreate!=0);}
                catch(Exception e){result=e.GetType().Name;}
                Console.WriteLine($"main-clear-null {medium} {recreate} {result}");
            }
            for(int state=0;state<4;state++)
            for(int repeat=0;repeat<2;repeat++)
            for(int finish=0;finish<3;finish++){
                string name=$"clear{recreate}{state}{repeat}{finish}";
                void Emit(DBreeze.Transactions.Transaction t,string phase){
                    int flags=0;
                    for(int i=1;i<=5;i++){
                        if(t.Select<int,int>(name,i).Exists)flags|=1<<(i-1);
                        try{
                            if(t.Select<int,int>(name,i,true).Exists)flags|=1<<(i+7);
                        }catch(DBreeze.Exceptions.DBreezeException e) when (e.Message.StartsWith("Table was changed (Table Recrete,")){
                            flags|=1<<(i+15);
                        }
                        t.ReadVisibilityScopeModifier_GenerateNewTableForRead=true;
                        try{
                            if(t.Select<int,int>(name,i,true).Exists)flags|=1<<(i+23);
                        }finally{t.ReadVisibilityScopeModifier_GenerateNewTableForRead=false;}
                    }
                    Console.WriteLine($"main-clear {medium} {name} {phase} {t.Count(name)} {flags} {db.Scheme.IfUserTableExists(name)}");
                }
                if(state>0){
                    using var seed=db.GetTransaction();
                    seed.Insert(name,1,11);
                    seed.Commit();
                }
                using(var tx=db.GetTransaction()){
                    if(state==3)tx.Technical_SetTable_OverwriteIsNotAllowed(name);
                    if(state>=2)tx.Insert(name,2,22);
                    if(state==3)tx.InsertRandomKeySorter(name,3,33);
                    Emit(tx,"before");
                    tx.RemoveAllKeys(name,recreate!=0);
                    Emit(tx,"empty");
                    if(repeat!=0){
                        tx.Insert(name,4,44);
                        tx.RemoveAllKeys(name,recreate!=0);
                        Emit(tx,"again");
                    }
                    tx.Insert(name,5,55);
                    Emit(tx,"refill");
                    if(finish==0)tx.Commit();
                    if(finish==1)tx.Rollback();
                    Emit(tx,"done");
                }
                using var check=db.GetTransaction();
                Emit(check,"next");
            }
        }
    }

    static void Series(string medium,DBreezeEngine db){
        ClearSeries(medium,db);
        if(medium=="m")DirectHistory(db);
        DirectLimits(medium,db);
        DirectHeaders(medium,db);
        DirectLinks(medium,db);
        BoundsAfterWrite(medium,db);
        States(medium,db);
        HandleSeries(medium,db);
        foreach(bool child in new[]{false,true})foreach(bool append in new[]{false,true}){
            string prefix=child?"child":"main";
            string table=prefix+(append?"1":"0");
            using(var seed=db.GetTransaction()){
                using(var sub=child?seed.InsertTable(table,0,0):null){
                    for(int i=1;i<=Values.Length;i++){
                        if(child)sub.Insert(Keys[i],Values[i-1]);else seed.Insert(table,Keys[i],Values[i-1]);
                    }
                    if(append){
                        if(child)sub.Technical_SetTable_OverwriteIsNotAllowed();
                        else seed.Technical_SetTable_OverwriteIsNotAllowed(table);
                    }
                }
                seed.Commit();
            }

            void Trial(string op,int api,int src,int other,bool skip=false){
                using var tx=db.GetTransaction();
                using var sub=child?tx.InsertTable(table,0,0):null;
                if(append){
                    if(child)sub.Technical_SetTable_OverwriteIsNotAllowed();
                    else tx.Technical_SetTable_OverwriteIsNotAllowed(table);
                }
                Row<string,byte[]> Get(string key)=>child?sub.Select<string,byte[]>(key):tx.Select<string,byte[]>(table,key);
                byte[] Link(string key){
                    var row=Get(key);
                    return row.Exists?row.LinkToValue:null;
                }
                string a=Keys[src],b=op=="rename"?Keys[other]:a;
                var original=Link(a);
                var dest=Link(b);
                byte[] ptr=null,removed=null;
                bool flag=false;
                NestedTable returned=null;
                string result;
                try{
                    if(op=="rename"){
                        if(child){
                            returned=api switch{
                                0=>sub.ChangeKey(a,b),
                                1=>sub.ChangeKey(a,b,out ptr),
                                _=>sub.ChangeKey(a,b,out ptr,out flag)
                            };
                        }else{
                            switch(api){
                                case 0:tx.ChangeKey(table,a,b);break;
                                case 1:tx.ChangeKey(table,a,b,out ptr);break;
                                default:tx.ChangeKey(table,a,b,out ptr,out flag);break;
                            }
                        }
                    }else if(op=="add"){
                        var data=Values[other];
                        if(child){
                            returned=api switch{
                                0=>sub.Insert(a,data),
                                1=>sub.Insert(a,data,out ptr),
                                2=>sub.Insert(a,data,out ptr,out flag),
                                _=>sub.Insert(a,data,out ptr,out flag,skip)
                            };
                        }else{
                            switch(api){
                                case 0:tx.Insert(table,a,data);break;
                                case 1:tx.Insert(table,a,data,out ptr);break;
                                case 2:tx.Insert(table,a,data,out ptr,out flag);break;
                                default:tx.Insert(table,a,data,out ptr,out flag,skip);break;
                            }
                        }
                    }else{
                        if(child){
                            returned=api switch{
                                0=>sub.RemoveKey(a),
                                1=>sub.RemoveKey(a,out flag),
                                _=>sub.RemoveKey(a,out flag,out removed)
                            };
                        }else{
                            switch(api){
                                case 0:tx.RemoveKey(table,a);break;
                                case 1:tx.RemoveKey(table,a,out flag);break;
                                default:tx.RemoveKey(table,a,out flag,out removed);break;
                            }
                        }
                    }
                    if(child&&returned!=sub)throw new InvalidDataException("Expected same child");
                    var link=Link(b);
                    string p=ptr==null?"-":ptr.Length!=8?"bad-size":ptr.All(x=>x==0)?"zero":
                        !ptr.SequenceEqual(link??[])?"wrong":ptr.SequenceEqual(original??[])?"source":
                        ptr.SequenceEqual(dest??[])?"target":"fresh";
                    result=$"{(flag?1:0)}:{p}:{Hex(removed)}";
                }catch(ArgumentNullException){result="!ArgumentNullException";}
                 catch(DBreeze.Exceptions.DBreezeException e){result="!"+e.Message;}
                string State(){
                    var rows=new List<string>();
                    for(int i=1;i<Keys.Length;i++){
                        var row=Get(Keys[i]);
                        if(!row.Exists)continue;
                        var direct=child?sub.SelectDirect<string,byte[]>(row.LinkToValue):tx.SelectDirect<string,byte[]>(table,row.LinkToValue);
                        rows.Add(Pair(row)+(Pair(row)==Pair(direct)?"":"/"+Pair(direct)));
                    }
                    ulong n=child?sub.Count():tx.Count(table);
                    var lo=child?sub.Min<string,byte[]>():tx.Min<string,byte[]>(table);
                    var hi=child?sub.Max<string,byte[]>():tx.Max<string,byte[]>(table);
                    return $"{n} {Pair(lo)} {Pair(hi)} {string.Join(",",rows)}";
                }
                Console.WriteLine($"{prefix}-{op}{api} {medium} {(append?1:0)} {src} {other} {(skip?1:0)} {result} {State()}");
            }
            for(int i=0;i<Keys.Length;i++){
                for(int api=0;api<3;api++){
                    for(int j=0;j<Keys.Length;j++)Trial("rename",api,i,j);
                    Trial("remove",api,i,0);
                }
                for(int api=0;api<4;api++)for(int j=0;j<Values.Length;j++){
                    Trial("add",api,i,j);
                    if(api==3)Trial("add",api,i,j,true);
                }
            }
        }
    }
}
