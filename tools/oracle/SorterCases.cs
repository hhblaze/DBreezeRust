using DBreeze;
using DBreeze.Transactions;

static class SorterCases{
    static string Result(Action action){
        try{action();return "ok";}
        catch(Exception ex){return ex.GetType().Name;}
    }
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);

    static void Errors(string label,RandomKeySorter sorter){
        Console.WriteLine($"limit {label} {sorter.AutomaticFlushLimitQuantityPerTable}");
        void Observe(string op,Action f)=>Console.WriteLine($"invalid {label} {op} {Result(f)}");
        Observe("insert",()=>sorter.Insert("t",1,2));
        Observe("remove",()=>sorter.Remove("t",1));
        Observe("insert-null",()=>sorter.Insert<string,int>("t",null,1));
        Observe("remove-null",()=>sorter.Remove<string>("t",null));
        Observe("insert-table",()=>sorter.Insert(null,1,1));
        Observe("remove-table",()=>sorter.Remove(null,1));
        Observe("flush-null",()=>sorter.Flush(null));
        Observe("flush-table",()=>sorter.Flush("t"));
        Observe("flush-all",()=>sorter.Flush());
    }
    static void Batch(DBreezeEngine db,string medium,int route,int limit,int mode){
        string id=$"{medium} {route} {limit} {mode}";
        string suffix=$"_{route}_{limit}_{mode}";
        string a="a"+suffix,b="b"+suffix;
        using(var tx=db.GetTransaction()){
            var sorter=tx.RandomKeySorter;
            sorter.AutomaticFlushLimitQuantityPerTable=limit;
            void Emit(string stage){
                string State(string table)=>string.Join(",",tx.SelectForward<byte[],byte[]>(table)
                    .Select(x=>$"{Hex(x.Key)}={Hex(x.Value)}"));
                Console.WriteLine($"batch{route} {id} {stage} {sorter.AutomaticFlushLimitQuantityPerTable} {db.Scheme.IfUserTableExists(a)} {db.Scheme.IfUserTableExists(b)} [{State(a)}] [{State(b)}]");
            }
            void Insert(string n,byte[] k,byte[] value){
                if(route==0)sorter.Insert(n,k,value);
                else tx.InsertRandomKeySorter(n,k,value);
            }
            void Remove(string n,byte[] k){
                if(route==0)sorter.Remove(n,k);
                else tx.RemoveRandomKeySorter(n,k);
            }
            byte[] key=[255,7],value=[10,20,30];
            Insert(b,key,value);
            Insert(a,key,value);
            key[0]=1;
            value[0]=11;
            Insert(a,key,[4]);
            Insert(a,[3],[5]);
            Remove(a,[3]);
            Insert(a,[9],[3]);
            Insert(a,[9],[]);
            Insert(b,[9],[2]);
            Remove(b,[9]);
            Insert(b,[9],null);
            Emit("queue");
            tx.SynchronizeTables(a,b);
            sorter.Flush("absent");
            Emit("missing");
            if(mode==0||mode==1)sorter.Flush(a);
            if(mode==2)sorter.Flush();
            Emit("first");
            value[1]=21;
            key[1]=9;
            Emit("change");
            Insert(a,[3],[22]);
            Remove(a,[1,7]);
            Remove(b,[3]);
            if(mode==0||mode==2)sorter.Flush();
            value[2]=31;
            Emit("second");
            if(mode==1||mode==3)tx.Rollback();else tx.Commit();
            Emit("finish");
            value[0]=44;
            Emit("late");
            Insert(b,[5],value);
            Insert(a,[5],value);
            tx.Commit();
            Emit("again");
            Remove(a,[5]);Insert(b,[5],null);
            sorter.Flush(b);
            tx.Rollback();
            Emit("rollback");
        }
        using var check=db.GetTransaction();
        Console.WriteLine($"repeat{route} {id} {check.RandomKeySorter.AutomaticFlushLimitQuantityPerTable} {check.Count(a)} {check.Count(b)} {Hex(check.Select<byte[],byte[]>(a,[5]).Value)} {Hex(check.Select<byte[],byte[]>(b,[5]).Value)}");
    }

    static void Field(DBreezeEngine db, string medium, int source, int finish, bool flush){
        using var other = new DBreezeEngine(MemoryIsolation.Configuration());
        using var donor = other.GetTransaction();
        string label=$"{medium} {source} {finish} {(flush?1:0)}";
        string name="s"+source+finish+(flush?1:0);
        string Snapshot(Transaction t)=>string.Join(",",t.SelectForward<int,int>(name).Select(r=>$"{r.Key}={r.Value}"));
        void Show(string op,string result)=>Console.WriteLine($"field {label} {op} [{result}]");
        var tx=db.GetTransaction();
        var original=tx.RandomKeySorter;
        try{
            tx.Insert(name,1,11);
            original.Insert(name,2,22);
            donor.InsertRandomKeySorter(name,3,33);
            tx.RandomKeySorter=source switch {0=>null,1=>new RandomKeySorter(),_=>donor.RandomKeySorter};
            if(tx.RandomKeySorter!=null)tx.RandomKeySorter.AutomaticFlushLimitQuantityPerTable=-7;
            Show("limits",$"{original.AutomaticFlushLimitQuantityPerTable} {tx.RandomKeySorter?.AutomaticFlushLimitQuantityPerTable} {donor.RandomKeySorter.AutomaticFlushLimitQuantityPerTable}");
            Show("insert",Result(()=>tx.InsertRandomKeySorter(name,4,44)));
            Show("remove",Result(()=>tx.RemoveRandomKeySorter(name,3)));
            Show("direct",Result(()=>tx.RandomKeySorter.Insert(name,5,55)));
            if(flush)Show("flush",Result(()=>tx.RandomKeySorter.Flush(name)));
            if(finish==2)Show("dispose",Result(tx.Dispose));
            else{
                Show("finish",Result(()=>{if(finish==0)tx.Commit();else tx.Rollback();}));
                Show("local",Snapshot(tx));
                tx.RandomKeySorter=original;
                Show("restore",Result(tx.Commit));
            }
        }finally{tx.Dispose();}
        Show("donor",Snapshot(donor));
        donor.Commit();
        Show("saved",Snapshot(donor));
        using var check=db.GetTransaction();
        Show("reopen",Snapshot(check));
    }

    static void ChangedId(DBreezeEngine db,string medium){
        using var tx=db.GetTransaction();
        var sorter=tx.RandomKeySorter;
        var id=tx.ManagedThreadId;
        try{
            tx.ManagedThreadId=-1;
            void Observe(string op,Action f)=>Console.WriteLine($"owner {medium} {op} {Result(f)}");
            Observe("insert",()=>sorter.Insert("o",1,2));
            Observe("remove",()=>sorter.Remove("o",1));
            Observe("insert-null",()=>sorter.Insert<string,int>(null,null,1));
            Observe("remove-null",()=>sorter.Remove<string>(null,null));
            Observe("flush",()=>sorter.Flush());
            Observe("flush-null",()=>sorter.Flush(null));
            Observe("flush-absent",()=>sorter.Flush("absent"));
            Observe("tx-insert",()=>tx.InsertRandomKeySorter("o",1,2));
            Observe("tx-remove",()=>tx.RemoveRandomKeySorter("o",1));
        }finally{tx.ManagedThreadId=id;}
    }

    public static void Run(){
        Errors("detached",new RandomKeySorter());
        string root=Path.Combine(MemoryIsolation.Folder,"sorter");
        foreach(var (mode,path) in new[]{("m","memory"),("d",root),("r","remote="+Path.Combine(root,"remote"))}){
            using var store=new ScanStore(path);
            using(var t=store.Engine.GetTransaction())Errors(mode,t.RandomKeySorter);
            ChangedId(store.Engine, mode);
            for(int source=0; source<3; source++)
                for(int finish=0; finish<3; finish++)
                    foreach(bool flush in new[]{false,true})Field(store.Engine,mode,source,finish,flush);
            for(int route=0;route<2;route++)
                foreach(int limit in new[]{-1,0,1,1_000_000})
                    for(int i=0;i<4;i++)Batch(store.Engine,mode,route,limit,i);
        }
    }
}
