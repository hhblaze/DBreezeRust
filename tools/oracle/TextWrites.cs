using DBreeze;
using DBreeze.TextSearch;
using DBreeze.Transactions;
using System.Text;
using Config = DBreeze.DBreezeConfiguration.TextSearchConfiguration;

static class TextWrites {
    static bool sequential;
    static int Bit(bool b)=>b?1:0;
    static string Try(Func<string> call){
        try{return call();}catch(Exception e){return e.GetType().Name;}
    }
    static string Call(Action call)=>Try(()=>{call();return "ok";});
    static string Hex(string word)=>Convert.ToHexString(Encoding.UTF8.GetBytes(word));
    static string Read(Transaction tx,string table,HashSet<byte[]> ids)=>Try(()=>{
        var result=tx.TextGetDocumentsSearchables(table,ids);
        if(result.Keys.Any(k=>!ids.Contains(k)))throw new InvalidDataException("key identity");
        return "["+string.Join("|",result.Select(pair=>Convert.ToHexString(pair.Key)+"="+string.Join(",",pair.Value.Select(Hex).Order(StringComparer.Ordinal))))+"]";
    });
    static string State(Transaction t,string table){
        string query=Try(()=>string.Join(",",t.TextSearch(table).BlockOr("alp","red green blue").GetDocumentIDs().Select(k=>Convert.ToHexString(k))));
        return $"{Read(t,table,new HashSet<byte[]>{new byte[]{2},new byte[]{1},new byte[]{2},new byte[]{3}})} [{query}] {t.Select<byte,int>(table,14).Value} {t.SelectTable<byte>(table,1,0).Count()} {t.SelectTable<byte>(table,3,0).Count()}";
    }
    static DBreezeEngine Open(Config c){
        var cfg=MemoryIsolation.Configuration();
        cfg.TextSearchConfig=c;
        return new DBreezeEngine(cfg);
    }
    static Config Settings(bool encrypted)=>new Config {
        UseTextEncryptor=encrypted,TextEncryptor=new WabiStreamCrypto(new byte[16],new byte[16]),
        MaximalWordSize=5,QuantityOfWordsInBlock=3,MinimalBlockReservInBytes=128
    };
    public static void Utf8(){
        using var db=Open(Settings(false));
        Seed(db);
        foreach(string hex in new[]{"61FF62","C080","E282","EDA080","F4908080","F09F9880","E2822041","E228A1"}){
            using(var t=db.GetTransaction()){
                byte[] key=[128,0,0,1,0];
                byte[] data=DBreeze.Utils.Compression.GZip_Compress(Convert.FromHexString(hex));
                t.InsertTable<byte>("s",3,0).Insert<byte[],byte[]>(key,data);
                t.Commit();
            }
            using var read=db.GetTransaction();
            Console.WriteLine(hex+" "+Read(read,"s",new HashSet<byte[]>{new byte[]{1}}));
        }
    }
    static void Seed(DBreezeEngine db){
        using var tx=db.GetTransaction();
        tx.TextInsert("s",[1],"","red alpha");
        tx.TextInsert("s",[3],"","green");
        tx.Commit();
    }
    static Task<Exception> Observe(DBreezeEngine db,bool later){
        // The worker catches the exception and sends it asynchronously.
        // Preserve the original failure if its queue is still nonempty.
        var failure=new TaskCompletionSource<Exception>();
        if(later)db.BackgroundTasksExternalNotifier=(name,payload)=>{
            if(name=="TextDefferedIndexingHasFailed" && payload is Exception error)
                failure.TrySetResult(error);
        };
        return failure.Task;
    }
    static void Cases(bool encrypted,bool later){
        string m=$"{Bit(encrypted)}{Bit(later)}";
        using var db=Open(Settings(encrypted));
        var failure=Observe(db,later);
        string name="s";
        using(var tx=db.GetTransaction()){
            tx.TextInsert(name,[1],"","red alpha");
            tx.TextInsert(name,[3],"","green");
            Console.WriteLine($"fresh {m} {State(tx,name)}");
            tx.Commit();
        }
        byte id=1;
        string[] names={"insert","append","remove","clear","flag"};
        foreach(int op in Enumerable.Range(0,names.Length)){
            int seq=0;
            foreach(int min in new[]{int.MinValue,0,3,4,6,int.MaxValue})
            foreach(string text in new string[]{null,"","  ","red","alpine","Blue RED","alp\t  ёжик","green 🌍sky","abcdefghijkl","αβγ ab"}){
                string prefix=seq%3==0?"bravo":seq%3==1?null:"";
                id=(byte)(1+seq%2);
                string tag=$"{names[op]} {m} {seq++}";
                using(SearchProbe.SequentialWrite(db,sequential && later))
                using(var tx=db.GetTransaction()){
                    switch(op){
                    case 0:tx.TextInsert(name,[id],prefix,text,later,min);break;
                    case 1:case 4:tx.TextAppend(name,[id],prefix,text,later,min,op==4);break;
                    case 2:tx.TextRemove(name,[id],text,later,min);break;
                    case 3:tx.TextRemoveAll(name,[id],later);break;
                    }
                    Console.Write($"{tag} {State(tx,name)} ");
                    tx.Commit();
                }
                if(later)SearchProbe.WaitForIndex(db,failure,tag);
                using(var tx=db.GetTransaction())Console.WriteLine(State(tx,name));
            }
        }
        using(var tx=db.GetTransaction()){
            Console.WriteLine($"read {m} {Read(tx,name,null)} {Read(tx,name,new())} {Read(tx,name,new(){null})} {Read(tx,name,new(){Array.Empty<byte>()})} {Read(tx,"unknown",new(){new byte[]{1}})} {Read(tx,null,new())} {Read(tx,"",new())}");
            tx.TextInsert(name,[1],"","blue");
            tx.TextAppend(name,[1],"","green");
            tx.TextRemoveAll(name,[3]);
            Console.WriteLine($"undo {m} before {State(tx,name)}");
            tx.Rollback();
        }
        using(var tx=db.GetTransaction())Console.WriteLine($"undo {m} after {State(tx,name)}");
    }
    static void Controls(bool encrypted){
        foreach(int op in Enumerable.Range(0,4))
        foreach(string name in new string[]{null,"","s"})
        foreach(byte[] id in new byte[][]{null,Array.Empty<byte>(),[1]}){
            using var db=Open(Settings(encrypted));
            using var tx=db.GetTransaction();
            string write=Call(()=>{
                switch(op){
                case 0:tx.TextInsert(name,id,null,"red");break;
                case 1:tx.TextAppend(name,id,null,"red",false,-4,true);break;
                case 2:tx.TextRemove(name,id,"red");break;
                case 3:tx.TextRemoveAll(name,id);break;
                }
            });
            string commit=Call(tx.Commit);
            Console.WriteLine($"empty {Bit(encrypted)} {op} {name?.Length??-1} {id?.Length??-1} {write} {commit} {Read(tx,"s",new(){Array.Empty<byte>(),new byte[]{1}})} {tx.Select<byte,int>("s",14).Value}");
        }
    }
    static void Options(){
        var c=new Config();
        void Dump(string tag){
            Console.WriteLine($"settings {tag} {c.MaximalWordSize} {c.QuantityOfWordsInBlock} {c.MinimalBlockReservInBytes} {Bit(c.UseTextEncryptor)} {Bit(c.TextEncryptor!=null)}");
        }
        Dump("initial");
        foreach(int n in new[]{int.MinValue,-1,0,1,3,8,90,1000,int.MaxValue}){
            c=new Config{MaximalWordSize=n,QuantityOfWordsInBlock=n,MinimalBlockReservInBytes=n,UseTextEncryptor=true};
            c.TextEncryptor=Settings(true).TextEncryptor;
            Dump(n.ToString());
            foreach(int k in Enumerable.Range(0,3)){
                if(n==int.MaxValue && k==2)continue;
                c=Settings(false);
                if(k==0)c.MaximalWordSize=n;
                if(k==1)c.QuantityOfWordsInBlock=n;
                if(k==2)c.MinimalBlockReservInBytes=n;
                using var db=Open(c);
                string stage,commit="-";
                using(var tx=db.GetTransaction()){
                    stage=Call(()=>tx.TextInsert("s",[1],"abcdefghijklmn","red blue"));
                    if(stage=="ok")commit=Call(tx.Commit);
                }
                using(var tx=db.GetTransaction()){
                    var blocks=tx.SelectTable<byte>("s",10,0);
                    string data=Read(tx,"s",new(){new byte[]{1}});
                    Console.WriteLine($"limit {k} {n} {stage} {commit} {data} {blocks.Count()} {Bit(blocks.SelectForward<uint,byte[]>().All(row=>row.Value.Length>=c.MinimalBlockReservInBytes))}");
                }
            }
        }
    }
    static void Migrate(){
        foreach(bool encrypt in new[]{false,true})
        foreach(bool cipher in new[]{false,true})
        foreach(string from in new string[]{null,"","s","empty"})
        foreach(string to in new string[]{null,"","s","dest","full"}){
            var cfg=Settings(encrypt);
            if(!cipher)cfg.TextEncryptor=null;
            using var db=Open(cfg);
            if(cipher)Seed(db);
            using(var t=db.GetTransaction()){t.Insert("full",1,2);t.Commit();}
            string status;
            using(var tx=db.GetTransaction()){
                status=Call(()=>tx.Support_Migration_EncryptTextSearchTable(from,to));
                if(status=="ok")tx.Commit();
            }
            using(var tx=db.GetTransaction())Console.WriteLine($"migrate {Bit(encrypt)} {Bit(cipher)} {from??"-"} {to??"-"} {status} {State(tx,"dest")}");
        }
    }
    // Separate diagnostic. Each case gets its own database so a failed
    // transaction cannot affect the following case.
    public static void DraftClear(string action, string path) {
        var mode = action.Split('-');
        bool single = mode.Length == 2 && mode[0] is "exit" or "resume" or "extend";
        if (!single && action != "read" && action != "write") throw new ArgumentException(action);
        int start = single ? int.Parse(mode[1]) : 0;
        if (single && (start < 32 || start > 35)) throw new ArgumentOutOfRangeException(nameof(action));
        for (int i = start; i < (single ? start+1 : 48); ++i) {
            var cfg = new DBreezeConfiguration {DBreezeDataFolderName=Path.Combine(path, $"db{i}")};
            using var db = new DBreezeEngine(cfg);
            if (mode[0] == "extend") {
                SearchProbe.WaitForIndex(db);
                using var writer = db.GetTransaction();
                writer.RemoveAllKeys("s",(i & 2) != 0);
                writer.TextInsert("s",[3],"","blue");
                writer.Commit();
                Console.WriteLine($"{i} extended");
                continue;
            }
            if (action == "read" || mode[0] == "resume") {
                SearchProbe.WaitForIndex(db);
                using var t = db.GetTransaction();
                int Hits(string word) => t.TextSearch("s").BlockOr("",word).GetDocumentIDs().Count();
                var root = t.Select<byte,byte[]>("s",3);
                Console.WriteLine($"{i} {t.Count("s")} {t.SelectTable<byte>("s",1,0).Count()} {t.SelectTable<byte>("s",3,0).Count()} {Hits("red")} {Hits("green")} {Hits("blue")} {(root.Exists ? root.Value.Length : 0)}");
                continue;
            }

            // Initial document, recreation, second insert, rollback or new
            // transaction, and commit before clearing use successive bits.
            if ((i & 1) != 0) {
                using var seed = db.GetTransaction();
                seed.TextInsert("s",[1],"","red");
                seed.Commit();
            }
            bool committed = (i & 16) != 0, separate = committed && (i & 8) != 0;
            if (separate) {
                using var writer = db.GetTransaction();
                writer.TextInsert("s",[2],"","green");
                writer.Commit();
            }
            bool later = (i & 32) != 0;
            var failure = Observe(db,later);
            using (SearchProbe.SequentialWrite(db,later)) {
                using var tx = db.GetTransaction();
                if (!separate) {
                    tx.TextInsert("s",[2],"","green",later);
                    if (committed) tx.Commit();
                }
                string clear = Call(() => tx.RemoveAllKeys("s",(i & 2) != 0));
                string phase = "insert";
                string result = Call(() => {
                    if ((i & 4) != 0) tx.TextInsert("s",[3],"","blue");
                    if (!committed && (i & 8) != 0) {
                        phase = "rollback";
                        tx.Rollback();
                    } else {
                        phase = "commit";
                        tx.Commit();
                    }
                });
                string queued = later ? $" queued={SearchProbe.PendingTasks(db)}" : "";
                Console.WriteLine($"{i} {clear} {phase} {result}{queued}");
                if (mode[0] == "exit") {
                    Console.Out.Flush();
                    Environment.Exit(86);
                }
            }
            if (later) SearchProbe.WaitForIndex(db,failure,$"draft-clear {i}");
        }
    }
    static void CycleDump(Transaction t,string name,string phase){
        string Rows(byte k)=>string.Join("|",t.SelectTable<byte>(name,k,0)
            .SelectForward<byte[],byte[]>().Select(r=>Convert.ToHexString(r.Key)+"="+
            (r.Value==null?"-":Convert.ToHexString(r.Value))));
        var roots=string.Concat(new byte[]{1,2,3,10,20,14,4}.Select(k=>Bit(t.Select<byte,byte[]>(name,k).Exists)));
        var meta=$"{t.Count(name)} {roots} {t.Select<int,uint>(name,11).Value} {t.Select<int,uint>(name,12).Value}";
        string Hits(string word)=>string.Join(",",t.TextSearch(name).BlockOr("",word).GetDocumentIDs().Select(k=>Convert.ToHexString(k)));
        var exact=string.Join("/",new[]{"alpha","red","blue","green"}.Select(Hits));
        Console.WriteLine($"{name} {phase} {State(t,name)} {meta} [{Rows(1)}] [{Rows(2)}] [{Rows(3)}] [{Rows(20)}] [{Rows(10)}] [{exact}]");
    }
    // The first worker round takes ten tasks. Place successive writes
    // to the same ID at positions 9/10, 10/11 and 11/12.
    public static void Boundary(string mode,bool encrypted,string path){
        var cfg=path==null ? MemoryIsolation.Configuration()
            : new DBreezeConfiguration {DBreezeDataFolderName=path};
        cfg.TextSearchConfig=Settings(encrypted);
        using var db=new DBreezeEngine(cfg);
        var failure=Observe(db,true);
        string[] names={"left","middle","right"};
        void Dump(string phase){
            using var t=db.GetTransaction();
            foreach(var name in names)CycleDump(t,name,phase);
        }
        if(mode!="read"){
            using(SearchProbe.SequentialWrite(db,true)){
                for(byte i=1;i<=12;i++){
                    using var t=db.GetTransaction();
                    if(i>=9)t.SynchronizeTables(names);
                    if(i<=8)t.TextInsert("pad",[i],"","alpha",true);
                    if(i>=10)t.TextInsert(names[i-10],[1],"","green",true);
                    if(i>=9 && i<=11)t.TextInsert(names[i-9],[1],"","blue",true);
                    t.Commit();
                }
                Dump("queued"+SearchProbe.PendingTasks(db));
                if(mode=="exit"){
                    Console.Out.Flush();
                    Environment.Exit(86);
                }
            }
        }
        SearchProbe.WaitForIndex(db,failure,"boundary");
        Dump("fresh");
    }

    public static void Mixed(string mode,string path){
        foreach(bool encrypted in new[]{false,true}){
            var cfg=path==null ? MemoryIsolation.Configuration()
                : new DBreezeConfiguration {DBreezeDataFolderName=Path.Combine(path,Bit(encrypted).ToString())};
            cfg.TextSearchConfig=Settings(encrypted);
            using var db=new DBreezeEngine(cfg);
            var failure=Observe(db,true);
            foreach(bool seeded in new[]{false,true})
            foreach(bool first in new[]{false,true})
            foreach(bool second in new[]{false,true})
            for(int op=0;op<6;op++)
            for(byte next=1;next<=5;next++){
                if(next==4 && (op<4 || second) || next==5 && op!=5)continue;
                string name=$"m{Bit(encrypted)}{Bit(seeded)}{Bit(first)}{Bit(second)}{op}{next}";
                if(mode=="write"){
                    if(seeded){
                        using var seed=db.GetTransaction();
                        seed.TextInsert(name,[1],"","red alpha");
                        seed.TextInsert(name,[3],"","green");
                        seed.Commit();
                    }
                    using(SearchProbe.SequentialWrite(db,true))
                    using(var t=db.GetTransaction()){
                        switch(op){
                            case 0:t.TextInsert(name,[1],"","blue",first);break;
                            case 1:t.TextAppend(name,[1],"","blue",first);break;
                            case 2:t.TextRemove(name,[1],"red",first);break;
                            case 3:t.TextRemoveAll(name,[1],first);break;
                            case 4:case 5:
                                t.TextInsert(name,[next==5?(byte)2:(byte)1],"","blue",first);
                                if(op==4)t.Commit();else t.Rollback();
                                break;
                        }
                        if(next==3)t.TextInsert(name,[1],"","red alpha",second);
                        else if(next!=4)t.TextInsert(name,[next==5?(byte)1:next],"","green",second);
                        CycleDump(t,name,"draft");
                        t.Commit();
                        CycleDump(t,name,"queued"+SearchProbe.PendingTasks(db));
                    }
                    SearchProbe.WaitForIndex(db,failure,name);
                }
                using var fresh=db.GetTransaction();
                CycleDump(fresh,name,"fresh");
            }
        }
    }
    // Reuse a single Transaction. A fresh reader must see the same rows
    // on disk even when the previous transaction cached a nested table.
    public static void Cycles(string mode,string path){
        foreach(bool encrypted in new[]{false,true}){
            var cfg=path==null ? MemoryIsolation.Configuration()
                : new DBreezeConfiguration {DBreezeDataFolderName=Path.Combine(path,Bit(encrypted).ToString())};
            cfg.TextSearchConfig=Settings(encrypted);
            using var db=new DBreezeEngine(cfg);
            foreach(bool seeded in new[]{false,true})
            foreach(bool undo in new[]{false,true})
            for(int first=0;first<4;first++)
            for(int next=0;next<10;next++){
                string name=$"w{Bit(encrypted)}{Bit(seeded)}{Bit(undo)}{first}{next}";
                void Edit(Transaction t,int op){
                    switch(op){
                        case 0:t.TextInsert(name,[1],"","blue");break;
                        case 1:t.TextAppend(name,[1],"","blue");break;
                        case 2:t.TextRemove(name,[1],"red");break;
                        case 3:t.TextRemoveAll(name,[1]);break;
                        case 4:t.TextInsert(name,[2],"","green");break;
                        case 5:break;
                        case 6:t.TextInsert(name,[2],"","blue");break;
                        case 7:t.TextAppend(name,[1],"","alpha");break;
                        case 8:t.TextInsert(name,[1],"","red alpha");break;
                        case 9:t.TextInsert(name,[3],"","red");break;
                    }
                }
                if(mode=="write"){
                    if(seeded){
                        using var seed=db.GetTransaction();
                        seed.TextInsert(name,[1],"","red alpha");
                        seed.TextInsert(name,[3],"","green");
                        seed.Commit();
                    }
                    using var t=db.GetTransaction();
                    Edit(t,first);
                    if(undo)t.Rollback();else t.Commit();
                    CycleDump(t,name,"before");
                    Edit(t,next);
                    CycleDump(t,name,"draft");
                    t.Commit();
                    CycleDump(t,name,"done");
                }
                using var fresh=db.GetTransaction();
                CycleDump(fresh,name,"fresh");
            }
        }
    }

    static void Repeat(bool encrypted){
        for(int op=0;op<6;op++){
            using var db=Open(Settings(encrypted));
            using(var t=db.GetTransaction()){
                t.TextAppend("s",[1],"","red",false,3,(op&1)!=0);
                if(op<4)t.Commit();else t.Rollback();
                var before=State(t,"s");
                string status=Call(()=>{
                    if(op>=2)t.TextInsert("s",[2],"","blue");
                    t.Commit();
                });
                Console.Write($"cycle {Bit(encrypted)} {op} {status} {before} ");
            }
            using(var t=db.GetTransaction())Console.WriteLine(State(t,"s"));
        }
    }
    static void Layout(Transaction tx,string tag,string group=""){
        string Rows(byte k)=>string.Join("|",tx.SelectTable<byte>("s",k,0)
            .SelectForward<byte[],byte[]>().Select(r=>Convert.ToHexString(r.Key)+"="+Convert.ToHexString(r.Value)));
        Console.WriteLine($"{group}refs {tag} {tx.Select<int,uint>("s",11).Value} {tx.Select<int,uint>("s",12).Value} [{Rows(20)}]");
        Console.WriteLine($"{group}bitmap {tag} [{Rows(10)}]");
    }
    static void Recycle(bool encrypted,bool later,int width){
        var settings=Settings(encrypted);
        settings.MaximalWordSize=32;
        settings.QuantityOfWordsInBlock=width;
        settings.MinimalBlockReservInBytes=4;
        using var db=Open(settings);
        var failure=Observe(db,later);
        string[] versions={"alpha beta gamma omega zulu","alpha gamma zulu newtag other",
            "alpha zulu newtag other third","alpha extra omega last third zulu","alpha"};
        for(int i=0;i<versions.Length;i++){
            using(SearchProbe.SequentialWrite(db,sequential && later))
            using(var t=db.GetTransaction()){
                t.TextInsert("s",[1],"",versions[i],later);
                t.Commit();
            }
            if(later)SearchProbe.WaitForIndex(db,failure,$"bitmap {encrypted} {width} {i}");
            using var read=db.GetTransaction();
            Layout(read,$"{Bit(encrypted)} {Bit(later)} {width} recycle-{i}");
        }
    }
    static void Frame(int kind,bool encrypted,bool later){
        using var db=Open(Settings(encrypted));
        var framingFailure=Observe(db,later);
        string tag=$"{Bit(encrypted)} {Bit(later)} {kind}";
        using(var tx=db.GetTransaction()){
            tx.TextInsert("s",[1],"","red");
            tx.Commit();
        }
        byte[] link=[0,0,0,1,0,0,0,1];
        byte[] bitmap=[1,0,2];
        if(kind<12)Array.Resize(ref link,kind);
        else switch(kind){
            case 12:bitmap=[0,0,2];break;
            case 13:bitmap=[2,0,2];break;
            case 14:bitmap=[255,0,2];break;
            case 15:bitmap=[1,2,2];break;
            case 16:bitmap=[1,255,2];break;
            case 17:bitmap=[0,255,2];break;
            case 18:bitmap=[1,1,..DBreeze.Utils.Compression.GZip_Compress([2])];break;
            case 19:bitmap=[77,1,..DBreeze.Utils.Compression.GZip_Compress([2])];break;
            case 20:bitmap=[1,0];break;
            case 21:bitmap=[1];break;
            case 22:bitmap=[];break;
            case 23:bitmap=[1,0,2,0,0];break;
            case 24:bitmap=[1,0,0,0,0];break;
            case 25:link=[..link,55,66,77,88];break;
        }
        byte[] zipped=DBreeze.Utils.Compression.GZip_Compress([1,(byte)bitmap.Length,..bitmap]);
        byte[] block=[0,0,0,0,..zipped];
        System.Buffers.Binary.BinaryPrimitives.WriteInt32BigEndian(block,zipped.Length^int.MinValue);
        using(var tx=db.GetTransaction()){
            var words=tx.InsertTable<byte>("s",20,0);
            byte[] key=words.SelectForward<byte[],byte[]>().Single().Key;
            words.Insert<byte[],byte[]>(key,link);
            tx.InsertTable<byte>("s",10,0).Insert<uint,byte[]>(1,block);
            tx.Commit();
        }
        string Hits(bool prefix)=>Try(()=>{
            using var tx=db.GetTransaction();
            var search=tx.TextSearch("s");
            SBlock query=prefix?search.BlockOr("red",""):search.BlockAnd("","red");
            return "["+string.Join(",",query.GetDocumentIDs().Select(k=>k[0]))+"]";
        });
        string first=Hits(false),second=Hits(true);
        string update=Call(()=>{
            using var gate=SearchProbe.SequentialWrite(db,sequential && later);
            using var tx=db.GetTransaction();
            tx.TextInsert("s",[2],"","red",later);
            tx.Commit();
        });
        if(later)SearchProbe.WaitForIndex(db,framingFailure,tag);
        Console.WriteLine($"framing {tag} {first} {second} {update} {Hits(false)} {Hits(true)}");
        if(update=="ok"){
            using var tx=db.GetTransaction();
            Layout(tx,tag,"framing ");
        }
    }
    static void Wire(bool encrypted,bool later,int width) {
        string[] initial={
            "zulu red","red RED green alpha red","\uE000aa 😀aa \uFFFDaa",
            "😁abc \uFFFDabc", "каша пальма арбуз", "abc xyz abc",
            "東京駅 abc abcd","𐐀park \uE000park park"};
        string[] suffixes={
            "alpha","red apple","\uE000abc 😀abc","😀abc 😁abc \uFFFDabc",
            "север южный","abcd😀abc","東京駅前 南北線","abc𐐀ab def𐐨ab"};
        string[] names={"insert","append","append","remove","insert","clear","append"};
        var settings=Settings(encrypted);
        settings.QuantityOfWordsInBlock=width;
        if(width!=3)settings.MinimalBlockReservInBytes=4;
        using var db=Open(settings);
        var failure=Observe(db,later);
        void Dump(Transaction tx,int op,string phase){
            if(phase=="done")Layout(tx,$"{Bit(encrypted)} {Bit(later)} {width} {op}");
            if(width!=3)return;
            var terms=tx.SelectTable<byte>("s",3,0);
            for(byte i=0;i<initial.Length;i++) {
                string Row(byte marker){
                    var row=terms.Select<byte[],byte[]>([128,0,0,(byte)(i+1),marker]);
                    return !row.Exists?"-":row.Value==null?"null":Convert.ToHexString(row.Value);
                }
                Console.WriteLine($"wire-{names[op]} {Bit(encrypted)} {Bit(later)} {op} {i} {phase} {Row(0)} {Row(1)}");
            }
        }
        for(int op=0;op<names.Length;op++) {
            using(SearchProbe.SequentialWrite(db,sequential && later))
            using(var tx=db.GetTransaction()){
                for(int pos=0;pos<initial.Length;pos++){
                    int i=width>=7 && op!=0 ? initial.Length-1-pos : pos;
                    byte[] id=[(byte)(i+1)];
                    switch(op){
                    case 0:tx.TextInsert("s",id,"",initial[i],later);break;
                    case 1:tx.TextAppend("s",id,"","apple blue RED",later);break;
                    case 2:tx.TextAppend("s",id,suffixes[i],"amber",later);break;
                    case 3:tx.TextRemove("s",id,"red abc amber park",later);break;
                    case 4:tx.TextInsert("s",id,suffixes[i],initial[i],later);break;
                    case 5:tx.TextRemoveAll("s",id,later);break;
                    case 6:tx.TextAppend("s",id,suffixes[i],initial[i],later);break;
                    }
                }
                Dump(tx,op,"draft");
                tx.Commit();
            }
            if(later)SearchProbe.WaitForIndex(db,failure,$"refs {encrypted} {width} {op}");
            using(var tx=db.GetTransaction())Dump(tx,op,"done");
        }
    }
    // Include a registered table with no changed terms alongside a
    // changed peer. The commit stamp is shared by a single indexing pass.
    static void Metadata(bool encrypted, bool validateSlots=false){
        using var db=Open(Settings(encrypted));
        var failure=Observe(db,true);
        foreach(bool seeded in new[]{false,true})
        for(int op=0;op<16;op++)
        for(int peer=0;peer<4;peer++){
            string name=$"m{Bit(seeded)}-{op}-{peer}", other=name+"-peer";
            if(seeded){
                using(var tx=db.GetTransaction()){
                    tx.TextInsert(name,[1],"","red");
                    tx.Commit();
                }
                using var stamp=db.GetTransaction();
                stamp.Insert(name,(byte)4,42L);
                stamp.Commit();
            }
            if(op is 12 or 13){
                using var stale=db.GetTransaction();
                if(op==12)stale.Insert(name,11,0u);
                stale.Insert(name,12,27u);
                stale.Commit();
            }
            void Dump(Transaction tx,string phase){
                string Show(string table,out long stamp){
                    var roots=string.Concat(new byte[]{1,2,3,10,20,14}.Select(k=>Bit(tx.Select<byte,byte[]>(table,k).Exists)));
                    var block=tx.Select<int,uint>(table,11);
                    var slot=tx.Select<int,uint>(table,12);
                    var mark=tx.Select<byte,long>(table,4);
                    stamp=mark.Exists?mark.Value:0;
                    string clock=!mark.Exists?"-":stamp==42?"old":stamp>=DateTime.UnixEpoch.Ticks && stamp<=DateTime.MaxValue.Ticks?"utc":"invalid";
                    return $"{tx.Count(table)} {roots} {(block.Exists?block.Value.ToString():"-")} {(slot.Exists?slot.Value.ToString():"-")} {clock}";
                }
                string left=Show(name,out long a), right=Show(other,out long b);
                Console.WriteLine($"metadata {Bit(encrypted)} {Bit(seeded)} {op} {peer} {phase} {left} {right} {Bit(a!=0 && a==b)}");
            }
            using(SearchProbe.SequentialWrite(db,sequential && op>=14))
            using(var tx=db.GetTransaction()){
                tx.SynchronizeTables(name,other);
                if(peer==1)tx.TextInsert(other,[2],"","green",op>=14);
                switch(op){
                case 0:tx.TextInsert(name,[1],"","blue");break;
                case 1:tx.TextAppend(name,[1],"","blue");break;
                case 2:tx.TextRemove(name,[1],"red");break;
                case 3:tx.TextRemoveAll(name,[1]);break;
                case 4:tx.TextInsert(name,[1],"","red");break;
                case 5:tx.TextAppend(name,[1],"","red");break;
                case 6:tx.TextRemove(name,[1],"blue");break;
                case 7:tx.TextInsert(name,[1],"","a");break;
                case 8:tx.TextRemoveAll(name,[3]);break;
                case 9:tx.TextAppend(name,[1],"","");break;
                case 10:tx.TextRemove(name,[1],"");break;
                case 11:tx.TextInsert(name,null,"","red");break;
                case 12:tx.TextInsert(name,[1],"","blue");break;
                case 13:tx.TextRemoveAll(name,[3]);break;
                case 14:tx.TextInsert(name,[1],"","blue",true);break;
                case 15:tx.TextAppend(name,[1],"","red",true);break;
                }
                if(peer>=2)tx.TextInsert(other,[2],"","green",op>=14);
                Dump(tx,"draft");
                if(peer==3)tx.Rollback();
                else if(validateSlots && seeded && op==12){
                    // A reset counter tries to allocate a slot already in use.
                    if(Call(tx.Commit)!="InvalidDataException" || Call(tx.Commit)!="InvalidOperationException")
                        throw new Exception("WABI slot collision was not rejected");
                    tx.Rollback();
                }
                else tx.Commit();
            }
            if(op>=14 && peer!=3)SearchProbe.WaitForIndex(db,failure,$"metadata {encrypted} {name}");
            using var read=db.GetTransaction();
            Dump(read,"done");
        }
    }

    // The marker is a signed Int32 under the byte key 14. Preserve the
    // stored number, including when a later writer uses another default.
    public static void Indicators(string action = null, string path = null) {
        string[] names = ["insert", "append", "remove", "clear"];
        foreach (bool use in path == null ? new[]{false,true} : new[]{false})
        foreach (bool later in path == null ? new[]{false,true} : new[]{false}) {
            var cfg = path == null ? MemoryIsolation.Configuration()
                : new DBreezeConfiguration { DBreezeDataFolderName=path };
            cfg.TextSearchConfig = Settings(use);
            if (action == "missing") cfg.TextSearchConfig.TextEncryptor = null;
            using var db = new DBreezeEngine(cfg);
            var failure = Observe(db, later);
            foreach (int flag in new[]{int.MinValue,-1,0,1,2,int.MaxValue})
            for (int op = 0; op < names.Length; op++) {
                string name = $"s{(uint)flag}-{op}";
                string tag = $"{flag} {Bit(use)} {Bit(later)} {op}";
                foreach (string phase in action == null ? new[]{"create","extend","verify"} : new[]{action}) {
                    if (phase == "missing") {
                        using var t = db.GetTransaction();
                        string state = State(t,name);
                        string write = Call(()=>t.TextAppend(name,[1],"","extra"));
                        t.Rollback();
                        Console.WriteLine($"indicator-missing {tag} {state} {write}");
                        continue;
                    }
                    if (phase == "create") {
                        using var seed = db.GetTransaction();
                        seed.Insert(name,(byte)14,flag);
                        seed.Commit();
                    }
                    if (phase != "verify") {
                        using (SearchProbe.SequentialWrite(db, later))
                        using (var t = db.GetTransaction()) {
                            if (phase == "create") t.TextInsert(name,[1],"","red green",later);
                            else switch (op) {
                                case 0: t.TextInsert(name,[1],"","blue",later); break;
                                case 1: t.TextAppend(name,[1],"","blue",later); break;
                                case 2: t.TextRemove(name,[1],"red",later); break;
                                case 3: t.TextRemoveAll(name,[1],later); break;
                            }
                            t.Commit();
                        }
                        if (later) SearchProbe.WaitForIndex(db,failure,$"indicator {tag} {phase}");
                    }
                    using var read = db.GetTransaction();
                    string group = phase == "create" ? "insert" : phase == "verify" ? "read" : names[op];
                    string Rows(byte k)=>string.Join("|",read.SelectTable<byte>(name,k,0)
                        .SelectForward<byte[],byte[]>().Select(r=>Convert.ToHexString(r.Key)+"="+(r.Value==null?"-":Convert.ToHexString(r.Value))));
                    Console.WriteLine($"indicator-{group} {tag} {phase} {State(read,name)} [{Rows(3)}] [{Rows(20)}]");
                }
            }
        }
    }

    public static void Run(bool serialize=true){
        sequential=serialize;
        Repeat(false);Repeat(true);
        if(ReferenceIdentity.HasV1Fixes)FrameCases(serialize);
        else{
            Metadata(false);Metadata(true);
            foreach(bool encrypted in new[]{false,true}){
                for(int i=0;i<26;i++){
                    Frame(i,encrypted,false);
                    // Keep invalid short records out of the deferred retry queue.
                    if(i>=8 && i!=21)Frame(i,encrypted,true);
                }
            }
        }
        Options();
        Migrate();
        foreach(bool encrypted in new[]{false,true}){
            Controls(encrypted);
            Cases(encrypted,false);
            Cases(encrypted,true);
            LayoutCases(encrypted);
        }
    }

    // Keep the worker's failed job on disk and repair only the broken block.
    public static void Repair(string action, bool encrypted, string path){
        using var db=new DBreezeEngine(new DBreezeConfiguration{
            DBreezeDataFolderName=path, TextSearchConfig=Settings(encrypted)
        });
        byte[] marker=[128,0,0,2,1];
        if(action=="write"){
            using(var tx=db.GetTransaction()){
                tx.TextInsert("s",[1],"","red");
                tx.Commit();
            }
            byte[] saved;
            using(var tx=db.GetTransaction()){
                var blocks=tx.InsertTable<byte>("s",10,0);
                saved=blocks.Select<uint,byte[]>(1).Value;
                blocks.Insert<uint,byte[]>(1,saved[..3]);
                tx.Commit();
            }
            var failure=Observe(db,true);
            using(var tx=db.GetTransaction()){
                tx.TextInsert("s",[2],"","red",true);
                tx.Commit();
            }
            if(!failure.Wait(TimeSpan.FromSeconds(30)) || failure.Result is not InvalidDataException)
                throw new InvalidDataException("missing WABI frame failure");
            using(var tx=db.GetTransaction()){
                var blocks=tx.InsertTable<byte>("s",10,0);
                if(blocks.Select<uint,byte[]>(1).Value.Length!=3 || SearchProbe.PendingTasks(db)!=1 ||
                   !tx.SelectTable<byte>("s",3,0).Select<byte[],byte[]>(marker).Exists)
                    throw new InvalidDataException("lost pending WABI document");
                blocks.Insert<uint,byte[]>(1,saved);
                tx.Commit();
            }
            Console.WriteLine("pending=1 marker=1");
        }else{
            SearchProbe.WaitForIndex(db);
            using var tx=db.GetTransaction();
            if(tx.SelectTable<byte>("s",3,0).Select<byte[],byte[]>(marker).Exists)
                throw new InvalidDataException("unconsumed WABI marker");
            var hits=tx.TextSearch("s").BlockAnd("","red").GetDocumentIDs().Select(k=>k[0]);
            Console.WriteLine("pending=0 hits="+string.Join(",",hits));
        }
    }

    public static void FrameCases(bool serialize=true){
        sequential=serialize;
        Metadata(false,true);
        Metadata(true,true);
        foreach(bool encrypted in new[]{false,true}){
            for(int i=0;i<26;i++){
                Frame(i,encrypted,false);
                // Broken frames stay queued until repaired. Test that separately.
                if(i is >=8 and <=11 or 18 or 20 or >=22)
                    Frame(i,encrypted,true);
            }
        }
    }

    // Isolate valid word lists and bitmap slots from legacy corruption fixtures.
    public static void LayoutCases(){
        sequential=true;
        LayoutCases(false);
        LayoutCases(true);
    }
    static void LayoutCases(bool encrypted){
        foreach(int width in new[]{3,1,7,128}){
            Wire(encrypted,false,width);
            Wire(encrypted,true,width);
        }
        foreach(int width in new[]{8,32}){
            Recycle(encrypted,false,width);
            Recycle(encrypted,true,width);
        }
    }
}
