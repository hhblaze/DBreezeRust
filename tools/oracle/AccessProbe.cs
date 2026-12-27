using DBreeze;
using DBreeze.Storage;
using DBreeze.LianaTrie;
using DBreeze.Objects;
using ProgressState=DBreeze.Storage.BackupRestorer.BackupRestorationProcess;

static class AccessProbe {
    static int Bit(bool b)=>b?1:0;
    static string Hex(byte[] data)=>data==null?"null":Convert.ToHexString(data);
    public static void Run(){
        string path=Path.Combine(AppContext.BaseDirectory,"access",Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(path);
        string archives=Path.Combine(path,"ibp"), replay=Path.Combine(path,"replay");
        var backup=new Backup(archives);
        try {
            var cfg=MemoryIsolation.Configuration();
            cfg.Backup=backup;
            Console.WriteLine($"configuration {(int)cfg.Storage} {Bit(cfg.Backup==backup)} {Bit(backup.BackupFolderName==archives)}");
        }finally{backup.Dispose();}
        var restore=new BackupRestorer{BackupFolder=archives,DataBaseFolder=replay};
        var progress=new ProgressState{ReadinessInProcent=137,Finished=true};
        Console.WriteLine($"restore {Bit(restore.BackupFolder==archives)} {Bit(restore.DataBaseFolder==replay)} {progress.ReadinessInProcent} {Bit(progress.Finished)}");
        int removed=0,live=0;
        Action<ProgressState> first=_=>removed++;
        restore.OnRestore+=first;
        restore.OnRestore+=_=>live++;
        restore.OnRestore-=first;
        restore.StartRestoration();
        Console.WriteLine($"events {removed} {live}");
        var listeners=new BackupRestorer{BackupFolder=archives,DataBaseFolder=replay};
        var order=new List<int>();
        Action<ProgressState> left=_=>order.Add(1), right=_=>order.Add(2);
        listeners.OnRestore+=left;
        listeners.OnRestore+=right;
        listeners.OnRestore+=left;
        listeners.StartRestoration();
        listeners.OnRestore-=left;
        listeners.StartRestoration();
        listeners.OnRestore-=left;
        listeners.OnRestore-=left;
        listeners.StartRestoration();
        Console.WriteLine($"order {string.Join(",",order)}");
        using(var db=new DBreezeEngine(MemoryIsolation.Configuration())){
            using var tx=db.GetTransaction();
            tx.Insert("rows",1,2);
            var row=tx.Select<int,int>("rows",1);
            row.TableName="alias";
            Console.WriteLine($"row {row.TableName} {row.Key} {row.Value}");
        }
        for(int i=-1;i<32;i++){
            var s=new DBreezeResources.Settings();
            if(i>=0){
                s.HoldInMemory=(i&1)!=0;
                s.HoldOnDisk=(i&2)!=0;
                s.FastUpdates=(i&4)!=0;
                s.InsertWithVerification=(i&8)!=0;
                s.SortingAscending=(i&16)!=0;
            }
            Console.WriteLine($"options {i} {Bit(s.HoldInMemory)}{Bit(s.HoldOnDisk)}{Bit(s.FastUpdates)}{Bit(s.InsertWithVerification)}{Bit(s.SortingAscending)}");
        }
        var primary=new DBreezeIndex(1,1){PrimaryIndex=true};
        var index=new DBreezeIndex(2,"alice"){AddPrimaryToTheEnd=false};
        var item=new DBreezeObject<string>{Entity="x",NewEntity=true,IncludeOldEntityIntoResult=true,Indexes=new List<DBreezeIndex>{primary,index}};
        var result=new DBreezeObjectInsertResult<string>{OldEntity="prev",OldEntityWasFound=true,EntityWasInserted=false,PtrToObject=new byte[16]};
        Console.WriteLine($"indexes {Bit(primary.PrimaryIndex)}{Bit(primary.AddPrimaryToTheEnd)}{Bit(index.PrimaryIndex)}{Bit(index.AddPrimaryToTheEnd)} {Bit(item.NewEntity)}{Bit(item.IncludeOldEntityIntoResult)}");
        Console.WriteLine($"result {result.OldEntity} {Bit(result.OldEntityWasFound)} {Bit(result.EntityWasInserted)} {result.PtrToObject.Length}");
        for(ushort width=1;width<=8;width++) Links(path,width);
    }
    static void Links(string path,ushort width){
        var config=new DBreezeConfiguration {DBreezeDataFolderName=path};
        var storage=new StorageLayer(Path.Combine(path,(10000000+width).ToString()),new TrieSettings {POINTER_LENGTH=width},config);
        using var trie=new LTrie(storage);
        trie.Add([1],[10,11,12]);
        trie.Add([2],[20,21,22,23]);
        trie.Commit();
        DBreeze.Tries.ITrie handle=trie;
        long saved=trie.DtTableFixed;
        handle.DtTableFixed=long.MinValue;
        long changed=trie.DtTableFixed;
        trie.DtTableFixed=saved;
        Console.WriteLine($"trie {width} {changed} {Bit(handle.DtTableFixed==saved)}");
        var a=trie.GetKey([1],true,true).LinkToValue;
        var b=trie.GetKey([2],true,true).LinkToValue;
        var root=new LTrieRootNode(trie);
        foreach(bool cache in new[]{false,true}){
            var row=new LTrieRow(root){LinkToValue=a};
            Console.WriteLine($"first {Bit(cache)} {Bit(row.Exists)} {Bit(row.LinkToValue.SequenceEqual(a))} {Hex(row.GetFullValue(cache))} {row.ValueFullLength}");
            row.LinkToValue=b;
            Console.WriteLine($"again {Bit(cache)} {Bit(row.Exists)} {Bit(row.LinkToValue.SequenceEqual(b))} {Hex(row.GetFullValue(cache))} {row.ValueFullLength}");
            row.LinkToValue=new byte[width];
            Console.WriteLine($"zero {Bit(cache)} {Bit(row.Exists)} {Hex(row.GetFullValue(cache))}");
            var fresh=new LTrieRow(root){LinkToValue=b};
            Console.WriteLine($"other {Bit(cache)} {Hex(fresh.GetPartialValue(1,2,cache))} {Hex(fresh.GetFullValue(cache))}");
            foreach(bool lazy in new[]{false,true}){
                var edited=trie.GetKey([1],cache,lazy);
                edited.LinkToValue=b;
                Console.WriteLine($"edited {Bit(cache)} {Bit(lazy)} {Bit(edited.Exists)} {Hex(edited.GetFullValue(cache))} {Hex(edited.Key)}");
            }
        }
        foreach(int n in new[]{0,1,2,3,4,5,6,7,8,9}){
            byte[] link=new byte[n];
            if(n!=0)link[n-1]=1;
            try {
                var row=new LTrieRow(root){LinkToValue=link};
                Console.WriteLine($"size {n} {Bit(row.Exists)} {row.LinkToValue.Length}");
            }catch(Exception e){Console.WriteLine($"size {n} {e.GetType().Name}");}
        }
    }
}
