using DBreeze;
using DBreeze.Storage;
using DBreeze.Storage.RemoteInstance;

static class StorageCases {
    static string Read(Func<byte[]> read){
        try{return "x"+Convert.ToHexString(read());}
        catch(Exception e) when (e.GetType()==typeof(Exception) ||
            e is NullReferenceException or ArgumentException or InvalidOperationException or FormatException or OverflowException){
            return e.GetType().Name;
        }
    }

    static string Act(Action action)=>Read(()=>{action();return [];});

    public static void Run(){
        string path=Path.Combine(MemoryIsolation.Folder,"invalid");
        var cfg=MemoryIsolation.Configuration();
        Console.WriteLine($"settings default {new TrieSettings().POINTER_LENGTH}");
        foreach(ushort w in new ushort[]{0,9,65535}){
            var invalid=new TrieSettings{POINTER_LENGTH=w};
            Console.WriteLine($"settings {w} {Act(()=>new StorageLayer(path,invalid,cfg).Table_Dispose())}");
        }
        Console.WriteLine($"settings null {Act(()=>new StorageLayer(path,null,cfg).Table_Dispose())} {Act(()=>new StorageLayer(path,new TrieSettings(),null).Table_Dispose())}");
        int number=0;
        foreach(string name in new string[]{
            "d1","0","007"," 12","12 .bin","+003","-0","-000","-3","1.2",
            "1.2.3","1.data.bin",".7","+","1e5","1,0","_DBreezeSchema","_DBreezeSchema.bin",
            "_DBreezeTranJrnl","_DBreezeTextIndexer","_DBreezeResources","_DBreezeResources.db",
            "_dbreezeschema","18446744073709551615","18446744073709551616",
            "999999999999999999999999a","  -1 .db","٠١٢٣","１２３","тест","a.bin",
            "01 2","123 +.db"
        }){
            foreach(bool disk in new[]{false,true}){
                string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,"f"+number)).FullName;
                var config=MemoryIsolation.Configuration();
                if(disk)config.Storage=DBreezeConfiguration.eStorage.DISK;
                string file=Path.Combine(folder,name);
                string result=Act(()=>new StorageLayer(file,new TrieSettings(),config).Table_Dispose());
                Console.WriteLine($"names {number} {result} {(File.Exists(file)?1:0)}");
                number++;
            }
        }
        foreach(string medium in new[]{"m","d","r"})
            for(ushort width=1;width<=8;width++){Exercise(medium,width);Lifetimes(medium,width);}
    }

    static string Outcome(Func<string> op){
        try{return op();}
        catch(Exception e){return e.GetType().Name;}
    }
    static string Apply(Action op)=>Outcome(()=>{op();return "ok";});
    static int Bit(bool flag)=>flag?1:0;

    static void Lifetimes(string medium,ushort width){
        bool remote=medium=="r";
        string id=medium+width;
        string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,"life-"+id)).FullName;
        using var handler=remote?new RemoteTablesHandler(folder):null;
        string path=remote?"db/10000001":Path.Combine(folder,"10000001");
        var cfg=new DBreezeConfiguration{
            Storage=remote?DBreezeConfiguration.eStorage.RemoteInstance:
                medium=="m"?DBreezeConfiguration.eStorage.MEMORY:DBreezeConfiguration.eStorage.DISK,
            RICommunicator=remote?new LocalRemote(handler):null,
            DBreezeDataFolderName=folder,
            NotifyAhead_WhenWriteTablePossibleDeadlock=false
        };
        var settings=new TrieSettings{POINTER_LENGTH=width};
        string Open(string file)=>Outcome(()=>{
            var t=new StorageLayer(file,settings,cfg);
            try{return $"{Bit(t.Table_FileName==file)}/{t.Length}";}
            finally{t.Table_Dispose();}
        });
        foreach(string file in new string[]{null,"","invalid","1.2.3","-1","bad.file"}){
            string input=file==null||file.Length==0?file:remote?"db/"+file:Path.Combine(folder,file);
            Console.WriteLine($"constructor {id} {file??"-"} {Open(input)}");
        }
        var mode=cfg.Storage;
        foreach(int invalid in new[]{-1,3,255,65536}){
            cfg.Storage=(DBreezeConfiguration.eStorage)invalid;
            Console.WriteLine($"constructor {id} {invalid} {Open(path)}");
        }
        cfg.Storage=mode;
        var s=new StorageLayer(path,settings,cfg);
        IStorage current=s;
        var stamp=s.StorageFixTime;
        string Props(){
            var now=current.StorageFixTime;
            if(now.Kind!=DateTimeKind.Utc||now.Ticks<=0||s.StorageFixTime!=now)throw new InvalidDataException("fix time");
            int same=Bit(stamp==now);
            stamp=now;
            return $"{same} {current.Length} {Bit(current.Table_FileName==path)} {Bit(ReferenceEquals(s.DbreezeConfiguration,cfg))} {Bit(ReferenceEquals(current.TrieSettings,settings))} {Bit(current.DbreezeConfiguration.NotifyAhead_WhenWriteTablePossibleDeadlock)} {Bit(current.DbreezeConfiguration.DBreezeDataFolderName==folder)}";
        }
        void Show(string phase)=>Console.WriteLine($"life {id} {phase} {Props()}");
        try {
            Show("open");
            cfg.NotifyAhead_WhenWriteTablePossibleDeadlock=true;
            cfg.DBreezeDataFolderName=folder+"2";
            Show("mutated");
            current.Table_WriteToTheEnd([4,3,2,1]);Show("append");
            current.Commit();Show("commit");
            s.Table_WriteByOffset(65,[44]);s.TransactionalCommit();Show("prepare");
            current.TransactionalRollback();Show("rollback");
            while(DateTime.UtcNow==stamp)System.Threading.Thread.Yield();
            current.RecreateFiles();Show("recreate");
            s.Table_WriteToTheEnd([1,2,3]);s.Commit();
            void Restore(string phase,string source,bool direct){
                string result=Apply(()=>{
                    if(direct)s.RestoreTableFromTheOtherTable(source);
                    else current.RestoreTableFromTheOtherTable(source);
                });
                Console.WriteLine($"restore {id} {phase} {result} {Props()} {Read(()=>current.Table_Read(true,64,6))} {Bit(File.Exists(source))}");
            }
            Restore("null",null,false);
            Restore("empty","",true);
            Restore("self",path,false);
            Restore("missing",Path.Combine(folder,"10000002"),true);
            string other=Path.Combine(folder,"10000003");
            if(medium=="d"){
                var donor=new StorageLayer(other,settings,cfg);
                donor.Table_WriteToTheEnd([7,6,5,4]);donor.Commit();donor.Table_Dispose();
            }
            Restore("donor",other,false);
            if(medium=="d"){
                File.WriteAllBytes(other,new byte[64].Concat(new byte[]{8,9}).ToArray());
                Restore("data",other,true);
            }
            s.Table_WriteByOffset(64,[42]);
            s.TransactionalCommit();Show("pending");
        }finally{current.Table_Dispose();}
        Show("close");
        string again=Apply(s.Table_Dispose);
        Show("closed");
        foreach(bool cache in new[]{false,true})foreach(long p in new long[]{-1,0,1,63,64,65,66,67,68,100,long.MaxValue})
        foreach(int n in new int[]{-1,0,1,8}){
            string read=Outcome(()=>"x"+Convert.ToHexString(s.Table_Read(cache,p,n)));
            Console.WriteLine($"closed {id} {again} {Bit(cache)} {p} {n} {read}");
        }
        var next=new StorageLayer(path,settings,cfg);
        try{
            Console.WriteLine($"life {id} reopen {next.Length} {Read(()=>next.Table_Read(true,64,6))} {Bit(stamp==next.StorageFixTime)}");
        }finally{next.Table_Dispose();}
    }
    static void Exercise(string medium,ushort width){
        bool remote=medium=="r";
        string id=medium+width;
        string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,id)).FullName;
        using var handler=remote?new RemoteTablesHandler(folder):null;
        string path=remote?"db/10000001":Path.Combine(folder,"10000001");
        var cfg=new DBreezeConfiguration{
            Storage=remote?DBreezeConfiguration.eStorage.RemoteInstance:
                medium=="m"?DBreezeConfiguration.eStorage.MEMORY:DBreezeConfiguration.eStorage.DISK,
            RICommunicator=remote?new LocalRemote(handler):null,
            DBreezeDataFolderName=folder,
        };
        var settings=new TrieSettings{POINTER_LENGTH=width};
        var s=new StorageLayer(path,settings,cfg);
        IStorage current=s;
        try{
            if(s.Table_FileName!=path||s.DbreezeConfiguration!=cfg||s.TrieSettings!=settings||
                current.Table_FileName!=path||current.DbreezeConfiguration!=cfg||current.TrieSettings!=settings||
                s.StorageFixTime.Ticks==0||current.StorageFixTime!=s.StorageFixTime)throw new InvalidDataException(id);
            DateTime stamp=s.StorageFixTime;
            settings.POINTER_LENGTH=0;
            Console.WriteLine($"settings {id} {current.Length} {current.TrieSettings.POINTER_LENGTH} {Read(()=>current.Table_WriteToTheEnd([]))}");
            settings.POINTER_LENGTH=width;

            void View(string group,string phase,int p=64,int n=5){
                Console.WriteLine($"{group} {id} {phase} {s.Length} {Read(()=>s.Table_Read(false,p,n))} {Read(()=>current.Table_Read(true,p,n))}");
            }
            byte[] x=[1,2,3,4,5];
            var pointer=s.Table_WriteToTheEnd(x);
            x[0]=6;
            byte[] y=[7,8,9];
            current.Table_WriteByOffset(65,y);
            y[1]=0xAA;
            View("alias","tail");
            s.Commit();
            View("alias","committed");
            s.Table_WriteByOffset(pointer,y);
            current.Table_WriteByOffset(65,[0xBB]);
            y[0]=0xCC;y[1]=0xDD;y[2]=0xEE;
            View("alias","pending");
            current.TransactionalCommit();
            y[0]=0;
            View("alias","prepared");
            s.TransactionalCommitIsFinished();
            View("alias","finished");

            foreach(bool cache in new[]{false,true}){
                foreach(long p in new long[]{long.MinValue,-1,0,1,62,63,64,65,68,69,70,int.MaxValue,long.MaxValue})
                    foreach(int n in new[]{int.MinValue,-1,0,1,2,5,11,71,int.MaxValue})
                        Console.WriteLine($"reads {id} {(cache?1:0)} {p} {n} {Read(()=>s.Table_Read(cache,p,n))}");
                for(int len=0;len<=24;len++)foreach(byte k in new byte[]{0,1,63,64,68,128,255}){
                    var addr=new byte[len];
                    if(len>0){addr[0]=1;addr[^1]=k;}
                    Console.WriteLine($"pointers {id} {(cache?1:0)} {len} {k} {Read(()=>current.Table_Read(cache,addr,6))}");
                }
                Console.WriteLine($"pointers {id} {(cache?1:0)} null {Read(()=>s.Table_Read(cache,null,1))}");
            }
            Console.WriteLine($"input {id} append {Read(()=>s.Table_WriteToTheEnd(null))}");
            foreach(long p in new long[]{-1,0,65,68,69,70,int.MaxValue,long.MaxValue})
                foreach(byte[] data in new byte[][]{null,[],[1],[1,2]}){
                    Console.WriteLine($"input {id} {p} {data?.Length??-1} {Act(()=>s.Table_WriteByOffset(p,data))}");
                }
            foreach(byte[] addr in new byte[][]{null,[],[0],[1,0,0,0,0,0,0,0,63],[255,255,255,255,255,255,255,255]})
                Console.WriteLine($"input {id} ptr {Act(()=>current.Table_WriteByOffset(addr,[99]))}");
            View("input","after");
            current.Rollback();
            View("input","before");

            current.Table_WriteToTheEnd([77,78,79]);
            current.Table_WriteByOffset(pointer,[88]);
            s.TransactionalCommit();
            View("phases","prepare");
            s.Rollback();
            View("phases","eof",69);
            View("phases","beyond",70);
            current.TransactionalRollback();
            View("phases","reset",70);
            s.Table_WriteByOffset(64,[1]);current.TransactionalCommit();
            current.Table_WriteByOffset(64,[2]);current.TransactionalCommitIsFinished();
            View("phases","late");
            current.Rollback();
            View("phases","discard");
            current.TransactionalCommitIsFinished();
            View("phases","empty",69);
            current.Commit();

            var edit=new byte[]{0};
            s.Table_WriteByOffset(64,edit);
            for(int i=1;i<=502;i++){
                if(i>1)s.Table_WriteByOffset(1,[unchecked((byte)i)]);
                edit[0]=unchecked((byte)i);
                if(i>=499)View("flush",i.ToString());
            }
            s.Rollback();
            View("flush","rollback");
            for(int i=0;i<1100;i++){
                int p=(i*313)%63;
                byte[] data=Enumerable.Range(0,i%9+1).Select(j=>(byte)(i+17*j)).ToArray();
                if(i%2==0)s.Table_WriteByOffset(p,data);
                else current.Table_WriteByOffset([(byte)p],data);
                data[^1]^=85;
                if(i%5==0)View("overlay",i.ToString(),p-1<0?0:p-1,12);
            }
            s.TransactionalCommit();
            View("overlay","staged",0,72);
            s.TransactionalRollback();
            View("overlay","undone",0,72);
            if(s.StorageFixTime!=stamp)throw new InvalidDataException("fix time changed during ordinary writes");
            current.RecreateFiles();
            View("reset","clean",0,72);
            if(width==1){
                current.Table_WriteToTheEnd(new byte[191]);
                Console.WriteLine($"limit {id} {Read(()=>s.Table_WriteToTheEnd([42]))} {Read(()=>s.Table_WriteToTheEnd([]))}");
                View("limit","end",255);
            }
            s.RecreateFiles();
            s.Table_WriteToTheEnd([1,2,3]);
            s.Commit();
            s.Table_WriteByOffset(65,[9]);
            s.TransactionalCommit();
        }finally{current.Table_Dispose();}
        var reopened=new StorageLayer(path,settings,cfg);
        try{
            Console.WriteLine($"reset {id} reopen {reopened.Length} {Read(()=>reopened.Table_Read(false,64,3))}");
        }finally{reopened.Table_Dispose();}
    }
}
