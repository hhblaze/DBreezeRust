using DBreeze;
using DBreeze.SchemeInternal;
using DBreeze.Exceptions;
using System.Collections.Concurrent;

static class TransactionProbe
{
    public static void CheckStaleHandle() {
        using var e=Open("memory",true);
        using var failed=e.GetTransaction();
        failed.Insert("a",1,1);
        bool rejected=!Attempt(()=>failed.Insert("b",1,1));
        using var successor=e.GetTransaction();
        successor.Insert("c",1,2);
        failed.Dispose();
        bool committed=Attempt(()=>successor.Commit());
        successor.Dispose();
        using var reader=e.GetTransaction();
        Console.WriteLine($"stale-handle rejected={rejected} successor-commit={committed} successor-count={reader.Count("c")}");
    }

    static bool Attempt(Action action) {
        try { action(); return true; }
        catch (DBreezeException) { return false; }
    }

    static void Patterns() {
        string[] probes = {"","users","users/alice","users/","users/alice/a","users/alice/b","users/*","users/#/a","users/#/b","users/$","users/*/more","a#","a#/","a#x","a#/b#/c","a#/b#/d","a1/b22/c","a1/b22/d","a#/b$","a#/b*","a$foo","a/","a/*","a*","a","*","$","#/a","*/#","t@","α/猫","α/#/😀","α/猫/😀","α/$","a\\b","a^","~","´"};
        var valid = new List<string>();
        foreach(var name in probes){
            var real=Attempt(()=>DbUserTables.UserTableNameIsOk(name));
            string pattern="!";
            if(Attempt(()=>pattern=DbUserTables.UserTablePatternIsOk(name)))valid.Add(pattern);
            Console.WriteLine($"pattern {name} {real} {pattern}");
        }
        foreach (var group in valid.Chunk(5)){
            var list=group.ToList();
            var contains=String.Concat(valid.Select(b=>DbUserTables.TableNamesContains(list,b)?"1":"0"));
            var overlap=String.Concat(valid.Chunk(3).Select(b=>DbUserTables.TableNamesIntersect(list,b.ToList())?"1":"0"));
            Console.WriteLine($"groups {contains} {overlap}");
        }
        foreach(var a in valid){
            Console.WriteLine($"intersect {a} "+String.Concat(valid.Select(b=>DbUserTables.PatternsIntersect(a,b)?"1":"0")));
        }
    }

    static DBreezeEngine Open(string path, bool notify) => new(new DBreezeConfiguration{
        Storage=path=="memory"? DBreezeConfiguration.eStorage.MEMORY : DBreezeConfiguration.eStorage.DISK,
        DBreezeDataFolderName=path=="memory"? MemoryIsolation.Folder : path, NotifyAhead_WhenWriteTablePossibleDeadlock=notify
    });

    static void Reservations(string path) {
        using var e=Open(path,true);
        using(var tx=e.GetTransaction()){
            Console.WriteLine($"empty {Attempt(()=>tx.SynchronizeTables(Array.Empty<string>()))} {Attempt(()=>tx.SynchronizeTables("t"))}");
        }
        using(var tx=e.GetTransaction()){
            Console.WriteLine($"bad {Attempt(()=>tx.SynchronizeTables("a#"))} {Attempt(()=>tx.SynchronizeTables("t"))}");
        }
        using(var tx=e.GetTransaction()){
            tx.SynchronizeTables("a#/b#/c","family$trailing","users/*more");
            tx.Insert("a1/b2/c",1,1);
            tx.Insert("family1",1,2);
            tx.Insert("users/1/child",1,3);
            tx.Commit();
            Console.WriteLine($"reserved {tx.Count("a1/b2/c")} {tx.Count("family1")} {tx.Count("users/1/child")} {Attempt(()=>tx.SynchronizeTables("x"))}");
        }
        using(var tx=e.GetTransaction()){
            tx.Insert("first",1,1);
            tx.Commit();
            tx.Insert("first",1,2);
            var extension=Attempt(()=>tx.Insert("second",1,3));
            Console.WriteLine($"extension {extension} commit {Attempt(()=>tx.Commit())}");
        }
        foreach(var mode in new[]{eTransactionTablesLockTypes.SHARED,eTransactionTablesLockTypes.EXCLUSIVE}){
            using var tx=e.GetTransaction(mode,new[]{"first","second"});
            Console.WriteLine($"locked {mode} {tx.Select<int,int>("first",1).Value} {tx.Count("second")}");
        }
        using(var tx=e.GetTransaction()){
            Console.WriteLine($"rollback {tx.Select<int,int>("first",1).Value} {tx.Count("second")}");
        }
    }

    static void Visibility(string path) {
        using var e=Open(path,true);
        using var w=e.GetTransaction();
        w.Insert("vis",1,1);
        w.Commit();
        w.Insert("vis",1,2);
        w.Insert("vis",2,3);
        foreach(var generate in new[]{false,true}){
            foreach(var dirty in new[]{false,true}){
                void Read(DBreeze.Transactions.Transaction t,string name){
                    t.ReadVisibilityScopeModifier_GenerateNewTableForRead=generate;
                    t.ReadVisibilityScopeModifier_DirtyRead=dirty;
                    var plain=t.Select<int,int>("vis",1).Value;
                    var scoped=t.Select<int,int>("vis",1,true).Value;
                    var sum=t.SelectForward<int,int>("vis",true).Sum(r=>r.Value);
                    Console.WriteLine($"visibility {name} {generate} {dirty} {plain} {scoped} {sum}");
                }
                Read(w,"own");
                Task.Run(()=>{using var tx=e.GetTransaction();Read(tx,"other");}).GetAwaiter().GetResult();
            }
        }
        w.Rollback();
    }

    static void Repeat(string path) {
        using var e=Open(path,true);
        using (var seed=e.GetTransaction()){
            seed.SynchronizeTables("warm/a","warm/b");
            seed.Insert("warm/a",1,111);
            seed.Insert("warm/b",1,222);
            seed.Commit();
        }
        using var t=e.GetTransaction();
        void Read(string label) {
            var a=t.Select<int,int>("warm/a",1);
            var b=t.Select<int,int>("warm/b",1);
            Console.WriteLine($"repeat {label} {a.Exists} {a.Value} {b.Exists} {b.Value} {t.Count("warm/a")} {t.Count("warm/b")}");
        }
        Read("seed");
        var oldA=t.Select<int,int>("warm/a",1);
        var oldB=t.Select<int,int>("warm/b",1);
        var loaded=t.Select<int,int>("warm/b",1);
        _=loaded.Value;
        Task.Run(()=>{
            using var w=e.GetTransaction();
            w.SynchronizeTables("warm/a","warm/b");
            w.Insert("warm/a",1,333);
            w.Insert("warm/b",1,444);
            w.Insert("warm/b",2,123);
            w.Commit();
            w.Insert("warm/a",1,555);
            w.RemoveKey<int>("warm/b",1);
            w.Rollback();
        }).GetAwaiter().GetResult();
        Read("commit");
        Console.WriteLine($"repeat retained {oldA.Value} {oldB.Value} {loaded.Value}");
        Task.Run(()=>{
            using var w=e.GetTransaction();
            w.SynchronizeTables("warm/a","warm/b");
            w.RemoveKey<int>("warm/a",1);
            w.Insert("warm/b",1,666);
            w.Commit();
        }).GetAwaiter().GetResult();
        Read("remove");
        Console.WriteLine($"repeat cached {oldA.Value} {oldB.Value} {loaded.Value}");
    }

    static void Moved(string path) {
        const string table="hot-pointers";
        using var e=Open(path,true);
        const int count=10;
        using (var seed=e.GetTransaction()){
            for(int i=0;i<count;i++)
                seed.Insert<int,byte[]>(table,i,i switch{7=>null,8=>[],_=>Enumerable.Repeat((byte)(i+1),12).ToArray()});
            seed.Commit();
        }
        using var t=e.GetTransaction();
        var old=Enumerable.Range(0,count).Select(i=>t.Select<int,byte[]>(table,i)).ToArray();
        var direct=old.Select(r=>t.SelectDirect<int,byte[]>(table,r.LinkToValue)).ToArray();
        var scanned=t.SelectForward<int,byte[]>(table).ToArray();
        var partial=Enumerable.Range(0,count).Select(i=>t.Select<int,byte[]>(table,i)).ToArray();
        foreach(var r in partial)_=r.GetValuePart(3,5);
        var loaded=Enumerable.Range(0,count).Select(i=>t.Select<int,byte[]>(table,i)).ToArray();
        foreach(var r in loaded)_=r.Value;
        Task.Run(()=>{
            using var w=e.GetTransaction();
            for(int i=0;i<count;i++){
                if(i==6){w.RemoveKey<int>(table,i);continue;}
                int n=i switch{1=>8,2=>9,3=>13,4=>0,7=>4,8=>4,9=>17,_=>12};
                w.Insert<int,byte[]>(table,i,i==5?null:Enumerable.Repeat((byte)(i+32),n).ToArray());
            }
            w.Commit();
        }).GetAwaiter().GetResult();
        static string Hex(byte[] bytes)=>bytes==null?"null":bytes.Length==0?"empty":Convert.ToHexString(bytes);
        for(int i=0;i<count;i++){
            var fresh=t.Select<int,byte[]>(table,i);
            bool same=fresh.Exists&&fresh.LinkToValue.SequenceEqual(old[i].LinkToValue);
            Console.WriteLine($"moved {i} {same} {Hex(fresh.Value)} {Hex(old[i].Value)} {Hex(direct[i].Value)} {Hex(scanned[i].Value)} {Hex(partial[i].GetValuePart(3,5))} {Hex(partial[i].Value)} {Hex(loaded[i].Value)}");
        }
    }

    static void Cycle(string path,int n) {
        using var e=Open(path,false);
        using var barrier=new Barrier(n);
        var errors=new ConcurrentQueue<Exception>();
        int aborted=0;
        var threads=Enumerable.Range(0,n).Select(i=>new Thread(()=>{
            try{
                using var tx=e.GetTransaction();
                tx.Insert($"cycle{n}/{i}",i,i);
                if(!barrier.SignalAndWait(10000))throw new TimeoutException("barrier");
                try{
                    tx.Insert($"cycle{n}/{(i+1)%n}",n+i,i);
                    tx.Commit();
                }catch(DBreezeException ex) when(ex.Message.Contains("deadlock")){
                    Interlocked.Increment(ref aborted);
                }
            }catch(Exception ex){errors.Enqueue(ex);}
        }){IsBackground=true}).ToArray();
        foreach(var t in threads)t.Start();
        foreach(var t in threads)if(!t.Join(15000))throw new TimeoutException("cycle");
        if(!errors.IsEmpty)throw new AggregateException(errors);
        using var read=e.GetTransaction();
        ulong count=0;
        for(int i=0;i<n;i++)count+=read.Count($"cycle{n}/{i}");
        Console.WriteLine($"cycle {n} {aborted} {count}");
    }

    public static void Run(string path) {
        Patterns();
        Reservations(path);
        Visibility(path);
        Repeat(path);
        Moved(path);
        Cycle(path,2);
        Cycle(path,3);
    }
}
