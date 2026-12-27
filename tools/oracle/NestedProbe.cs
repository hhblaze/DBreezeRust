using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;

static class NestedProbe
{
    const string Name="nested-range";
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Nested table contract mismatch");
    }
    static void Ranges(NestedTable t){
        void Print(IEnumerable<Row<string,int>> rows){
            Console.WriteLine("range "+string.Join("|",rows.Select(r=>$"{r.Key}={r.Value}")));
        }
        var min=t.Min<string,int>();
        var max=t.Max<string,int>();
        Console.WriteLine($"bounds {t.Count()} {min.Key}={min.Value} {max.Key}={max.Value}");
        var current=t.Select<string,int>("car",false);
        var previous=t.Select<string,int>("car",true);
        Console.WriteLine($"read {current.Value} {previous.Value}");
        {
            const string start="b", stop="d";
            Print(t.SelectForward<string,int>());
            Print(t.SelectForward<string,int>(true));
            Print(t.SelectForwardStartFrom<string,int>(start,false));
            Print(t.SelectForwardStartFrom<string,int>(start,false,true));
            Print(t.SelectForwardFromTo<string,int>(start,true,stop,false,2));
            Print(t.SelectForwardFromTo<string,int>(start,true,stop,false,true,2));
            Print(t.SelectForwardSkip<string,int>(2));
            Print(t.SelectForwardSkip<string,int>(2,true));
            Print(t.SelectForwardSkipFrom<string,int>(start,2));
            Print(t.SelectForwardSkipFrom<string,int>(start,2,true));
            Print(t.SelectForwardStartsWith<string,int>("ca"));
            Print(t.SelectForwardStartsWith<string,int>("ca",true));
            Print(t.SelectForwardStartsWithClosestToPrefix<string,int>("caz"));
            Print(t.SelectForwardStartsWithClosestToPrefix<string,int>("caz",true));
        }
        {
            const string start="d", stop="b";
            Print(t.SelectBackward<string,int>());
            Print(t.SelectBackward<string,int>(true));
            Print(t.SelectBackwardStartFrom<string,int>(start,false));
            Print(t.SelectBackwardStartFrom<string,int>(start,false,true));
            Print(t.SelectBackwardFromTo<string,int>(start,true,stop,false,2));
            Print(t.SelectBackwardFromTo<string,int>(start,true,stop,false,true,2));
            Print(t.SelectBackwardSkip<string,int>(2));
            Print(t.SelectBackwardSkip<string,int>(2,true));
            Print(t.SelectBackwardSkipFrom<string,int>(start,2));
            Print(t.SelectBackwardSkipFrom<string,int>(start,2,true));
            Print(t.SelectBackwardStartsWith<string,int>("ca"));
            Print(t.SelectBackwardStartsWith<string,int>("ca",true));
            Print(t.SelectBackwardStartsWithClosestToPrefix<string,int>("caz"));
            Print(t.SelectBackwardStartsWithClosestToPrefix<string,int>("caz",true));
        }
    }
    static void WriteCollections(NestedTable root,bool replace){
        Dictionary<int,string> map=replace?new(){[2]="TWO",[3]="three"}:new(){[1]="one",[2]="two"};
        var set=new HashSet<int>(map.Keys);
        root.InsertDictionary(8,map,0,replace);
        root.InsertHashSet(8,set,2,replace);
        root.GetTable(9,0).InsertDictionary(map,replace);
        root.GetTable(9,2).InsertHashSet(set,replace);
    }
    static void Collections(NestedTable root){
        string Map(Dictionary<int,string> map)=>string.Join("|",map.OrderBy(x=>x.Key).Select(x=>$"{x.Key}={x.Value}"));
        string Set(HashSet<int> set)=>string.Join("|",set.Order());
        string map=Map(root.SelectDictionary<int,int,string>(8,0));
        string set=Set(root.SelectHashSet<int,int>(8,2));
        Check(map==Map(root.GetTable(9,0).SelectDictionary<int,string>()));
        Check(set==Set(root.GetTable(9,2).SelectHashSet<int>()));
        Console.WriteLine($"collections {map} {set}");
    }
    static void Rows(NestedTable t){
        t.Insert(1,new byte[]{1,2,3,4},out var first);
        t.Insert(2,new byte[]{2,3,4},out var second,out bool exists);
        Check(first.Length==8&&second.Length==8&&!exists);
        t.Insert(1,new byte[]{7},out var same,out bool duplicate,true);
        Check(duplicate&&same.SequenceEqual(first));
        t.InsertPart(1,new byte[]{5,6},1,out var part,out bool updated);
        Check(part.Length==8);
        var value=t.SelectDirect<int,byte[]>(part).Value;
        Console.WriteLine($"partial {updated} {Convert.ToHexString(value)}");
        t.InsertPart(3,new byte[]{0xAA},3,out var other);
        Check(other.Length==8);
        t.ChangeKey(1,7,out var moved,out bool renamed);
        t.ChangeKey(3,8,out var movedAgain);
        t.ChangeKey(-99,10,out var absent,out bool missing);
        Console.WriteLine($"moved {renamed} {moved?.Length??0} {movedAgain?.Length??0} {missing} {absent?.Length??0}");
        t.RemoveKey(8,out bool removed,out var deleted);
        Check(removed);
        t.RemoveKey(2,out bool found);
        Check(found);
        Console.WriteLine("deleted "+Convert.ToHexString(deleted));
        var address=t.InsertDataBlock(null,[1,2,3,4,5]);
        var next=t.InsertDataBlock(address,[7,8,9]);
        t.Insert(11,next);
    }
    static void Read(Transaction tx){
        using var ranges=tx.SelectTable<byte>(Name,42,0);
        ranges.ValuesLazyLoadingIsOn=false;
        Check(!ranges.ValuesLazyLoadingIsOn);
        Ranges(ranges);
        ranges.ValuesLazyLoadingIsOn=true;
        Ranges(ranges);
        Collections(tx.SelectTable<byte>(Name,42,1));
        var rows=tx.SelectTable<byte>(Name,42,2);
        var data=rows.SelectDataBlock(rows.Select<int,byte[]>(11).Value);
        var row=rows.Select<int,byte[]>(7);
        var direct=rows.SelectDirect<int,byte[]>(row.LinkToValue);
        Check(direct.Key==7&&direct.Value.SequenceEqual(row.Value));
        Console.WriteLine($"readback {rows.Count()} {Convert.ToHexString(direct.Value)} {Convert.ToHexString(data)} {tx.SelectTable<byte>(Name,42,3).Count()}");
        rows.CloseTable();
        rows.Dispose();
    }
    // Start from a genuinely absent slot. The pinned engine can acknowledge
    // a later insert without publishing its contents after the first rollback.
    static void InitialSlot(DBreezeEngine db,string mode){
        if(mode=="slot-existing"){
            using var seed=db.GetTransaction();
            seed.InsertTable<byte>(Name,1,0).Insert<byte,int>(3,33);
            seed.Commit();
        }
        if(mode=="slot-prior"){
            using var prior=db.GetTransaction();
            prior.InsertTable<byte>(Name,1,0).Insert<byte,int>(1,11);
            prior.Rollback();
        }
        if(mode!="slot-read"){
            using var owner=db.GetTransaction();
            if(mode is "slot-existing" or "slot-first" or "slot-close-before" or "slot-close-after"
                    or "slot-dispose-before" or "slot-dispose-after"){
                var slot=owner.InsertTable<byte>(Name,1,0);
                slot.Insert<byte,int>(1,11);
                if(mode=="slot-close-before")slot.CloseTable();
                if(mode=="slot-dispose-before")slot.Dispose();
                owner.Rollback();
                if(mode=="slot-close-after")slot.CloseTable();
                if(mode=="slot-dispose-after")slot.Dispose();
            }
            owner.InsertTable<byte>(Name,1,0).Insert<byte,int>(2,22);
            owner.Commit();
        }
        using var tx=db.GetTransaction();
        var rows=tx.SelectTable<byte>(Name,1,0).SelectForward<byte,int>().Select(v=>$"{v.Key}={v.Value}");
        Console.WriteLine($"top {tx.Count(Name)} rows={string.Join(",",rows)}");
    }
    // Read only. The epoch starts from the reference process's clock.
    // The final node may lose admission to an earlier node in this path.
    static string Admission(NestedTable view){
        const System.Reflection.BindingFlags flags=System.Reflection.BindingFlags.Instance|
            System.Reflection.BindingFlags.NonPublic|System.Reflection.BindingFlags.Public;
        object Get(object obj,string field)=>obj.GetType().GetField(field,flags)!.GetValue(obj)!;
        var root=Get(view,"readRootNode");
        var epoch=(long)Get(root,"_committedReadEpoch");
        ulong[] addresses;
        if(root.GetType().GetField("_committedReadPathPointers",flags)!=null){
            int length=(int)Get(root,"_committedReadPathCount");
            addresses=((ulong[])Get(root,"_committedReadPathPointers")).Take(length).ToArray();
        }else{
            // This probe uses only the same four-level branch before Admission.
            // Newer roots keep the address on the immutable node itself.
            var nodes=(object[])Get(root,"_committedReadPathNodes");
            addresses=nodes.TakeWhile(n=>n!=null).Select(n=>(ulong)Get(n,"Pointer")).ToArray();
        }
        Check(addresses.Length==4);
        var keyType=root.GetType().Assembly.GetTypes().Single(t=>t.Name=="CommittedReadNodeCacheKey");
        var create=keyType.GetConstructor(flags,null,[typeof(long),typeof(ulong)],null)!;
        var property=keyType.GetProperty("AdmissionTag",flags)!;
        var slots=addresses.Select(p=>(long)property.GetValue(create.Invoke([epoch,p]))!&4095).ToArray();
        bool collision=slots.SkipLast(1).Contains(slots.Last());
        return $"admission {epoch} {string.Join(',',addresses)} {string.Join(',',slots)} {collision}";
    }
    static void CheckAdmission(){
        using var db=new DBreezeEngine(MemoryIsolation.Configuration());
        var target=Console.Out;
        int collisions=0;
        for(int i=1;i<=4096;i++){
            using var buffer=new StringWriter();
            Console.SetOut(buffer);
            try{LiveRows(db,false,"live-diagnose-twice-same-memory");}
            finally{Console.SetOut(target);}
            var lines=buffer.ToString().Split(Environment.NewLine);
            var diag=lines.Single(l=>l.StartsWith("admission "));
            var same=lines.Single(l=>l.StartsWith("same "));
            bool collision=diag.EndsWith("True");
            Check(same==(collision?"same x,b,-,c,-,-,x,-,d,longer,e":"same x,b,-,c,-,-,x,b,-,c,-"));
            if(collision)collisions++;
            if(collision||i==1)Console.WriteLine($"{i} {diag} {same}");
            db.Scheme.DeleteTable(Name);
        }
        Console.WriteLine($"PASS 4096 nested paths with {collisions} last-node admission collisions");
    }
    static void LiveRows(DBreezeEngine engine,bool grow,string mode) {
        using (var tx=engine.GetTransaction()){
            tx.InsertTable<byte>(Name,42,0).Insert(1,"a").Insert(2,"b").Insert(7,"c");
            tx.InsertTable<byte>(Name,42,1).GetTable(12,0).Insert(5,"five");
            tx.Commit();
        }
        using var reader=engine.GetTransaction();
        var parent=reader.Select<byte,byte[]>(Name,42);
        var child=reader.SelectTable<byte>(Name,42,0);
        var same=reader.SelectTable<byte>(Name,42,0);
        if(mode.Contains("-twice"))_=same.Select<int,string>(1).Exists;
        if(mode.Contains("-other"))_=same.Select<int,string>(-1).Exists;
        var cold=reader.SelectTable<byte>(Name,42,0);
        var counted=reader.SelectTable<byte>(Name,42,0);
        var scanned=reader.SelectTable<byte>(Name,42,0);
        var missing=reader.SelectTable<byte>(Name,42,2);
        var deepParent=reader.SelectTable<byte>(Name,42,1);
        var deepRow=deepParent.Select<int,byte[]>(12);
        var deep=deepParent.GetTable(12,0);
        var lazy=child.Select<int,string>(1);
        var moved=child.Select<int,string>(7);
        var direct=child.SelectDirect<int,string>(lazy.LinkToValue);
        var rows=child.SelectForward<int,string>().ToArray();
        var loaded=child.Select<int,string>(1);
        _=loaded.Value;
        var min=child.Min<int,string>();
        var max=child.Max<int,string>();
        Console.WriteLine($"before {counted.Count()} {scanned.SelectForward<int,string>().Count()} {missing.Count()} {deep.Select<int,string>(5).Value}");
#if !DBREEZE_144
        if(mode.Contains("-twice")&&!mode.Contains("-fresh")){
            var admission=Admission(child);
            if(mode.Contains("-diagnose")||admission.EndsWith("True"))Console.WriteLine(admission);
        }
#endif
        var writer=Task.Run(()=>{
            using var tx=engine.GetTransaction();
            var sub=tx.InsertTable<byte>(Name,42,0);
            sub.Insert(1,"x").RemoveKey(2);
            sub.Insert(3,"d").Insert(7,"longer").Insert(8,"e").Insert(-1,"f");
            tx.InsertTable<byte>(Name,42,1).GetTable(12,0).Insert(5,"next").Insert(6,"six");
            if(grow)tx.InsertTable<byte>(Name,42,2).Insert(14,"created");
            tx.Commit();
        });
        if(!writer.Wait(TimeSpan.FromSeconds(20)))Environment.Exit(96);
        string Contents(IEnumerable<Row<int,string>> data)=>string.Join(",",data.Select(v=>$"{v.Key}={v.Value}"));
        string Point(NestedTable t,bool scoped)=>string.Join(",",new[]{-1,1,2,3,7,8}.Select(k=>t.Select<int,string>(k,scoped).Value??"-"));
        Console.WriteLine($"held {lazy.Value} moved {moved.Value} direct {direct.Value} scan {Contents(rows)} loaded {loaded.Value} bounds {min.Value} {max.Value}");
        void Display(string label,NestedTable view){
            Console.WriteLine($"{label} count {view.Count()} values {Point(view,false)} scoped {Point(view,true)} bounds {view.Min<int,string>().Key} {view.Max<int,string>().Key} scan {Contents(view.SelectForward<int,string>())} reverse {Contents(view.SelectBackward<int,string>(true))}");
        }
        if(mode.Contains("-fresh"))_=cold.Select<int,string>(1).Exists;
        if(mode.Contains("-same"))Console.WriteLine("same "+string.Join(",",new[]{1,2,3,7,8,-1,1,2,3,7,8}.Select(k=>child.Select<int,string>(k).Value??"-")));
        Display("child",child);
        Display("cold",cold);
        Display("counted",counted);
        Display("scanned",scanned);
        Display("fresh",reader.SelectTable<byte>(Name,42,0));
        Display("parent",parent.GetTable(0));
        Console.WriteLine($"created {missing.Count()} {missing.Select<int,string>(14).Value??"-"} {Contents(missing.SelectForward<int,string>())} new={reader.SelectTable<byte>(Name,42,2).Count()}");
        Console.WriteLine($"deep {deep.Count()} {deep.Select<int,string>(6).Value??"-"} {Contents(deep.SelectForward<int,string>())} {deepRow.GetTable(0).Count()} {deepParent.GetTable(12,0).Count()}");
    }
    // Exercise multiple full nodes, a relocated parent, sibling slots,
    // a committed reduction in key count and both kinds of value resize.
    static void Bulk(DBreezeEngine db,string mode){
        const string witness="nested-witness";
        bool paired=mode.StartsWith("bulk-pair-");
        mode=mode.Replace("bulk-pair-","bulk-");
        Check(mode is "bulk-create" or "bulk-base" or "bulk-edit" or "bulk-verify");
        const int n=4096;
        static int Key(int i)=>(i*7919)%n;
        static string Value(int i,bool edited)=>edited&&i%3==0
            ?(i%2==0?"x":new string('w',96)+i)
            :"value-"+i;
        static NestedTable Items(Transaction tx)=>tx.InsertTable<byte>(Name,42,0).GetTable(12,3);
        static NestedTable View(Transaction tx)=>tx.SelectTable<byte>(Name,42,0).GetTable(12,3);
        if(mode=="bulk-create"){
            using var seed=db.GetTransaction();
            if(paired)seed.SynchronizeTables(Name,witness);
            var items=Items(seed);
            for(int i=0;i<n;++i)items.Insert(Key(i),Value(i,false));
            seed.InsertTable<byte>(Name,42,0).GetTable(12,1).Insert(9,"sibling");
            seed.InsertTable<byte>(Name,42,31).Insert(7,77);
            if(paired)seed.InsertTable(witness,5,0).Insert(10,0);
            seed.Commit();
        }
        if(mode=="bulk-edit"){
            using var writer=db.GetTransaction();
            if(paired)writer.SynchronizeTables(Name,witness);
            var items=Items(writer);
            items.RemoveKey(0);
            items.Insert(-1,"undone");
            writer.Rollback();
            Check(View(writer).Select<int,string>(0).Value==Value(0,false));
            items=Items(writer);
            for(int i=0;i<n;++i){
                var k=Key(i);
                if(i%7==0){items.RemoveKey(k);continue;}
                if(i%3==0)items.Insert(k,Value(i,true));
                if(i%17==0)items.ChangeKey(k,k+n,out var _);
            }
            writer.InsertTable<byte>(Name,42,0).GetTable(12,48).Insert(-1,23);
            if(paired){
                writer.InsertTable(witness,5,0).Insert(10,1);
                if(Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string checkpoint){
                    var target=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!
                        .GetField("Handler",System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.NonPublic)!;
                    target.SetValue(null,(Action<string>)(phase=>{if(phase==checkpoint)Environment.Exit(86);}));
                }
            }
            writer.Commit();
        }
        using var tx=db.GetTransaction();
        bool edited=mode is "bulk-edit" or "bulk-verify";
        if(paired){
            var other=tx.SelectTable(witness,5,0);
            Check(other.Count()==1 && other.Select<int,int>(10).Exists && other.Select<int,int>(10).Value==(edited?1:0));
        }
        var expected=new SortedDictionary<int,string>();
        for(int i=0;i<n;++i){
            if(edited && i%7==0)continue;
            expected[Key(i)+(edited&&i%17==0?n:0)]=Value(i,edited);
        }
        var view=View(tx);
        Check(view.Count()==(ulong)expected.Count);
        Check(tx.SelectTable<byte>(Name,42,31).Select<int,int>(7).Value==77);
        var parent=tx.SelectTable<byte>(Name,42,0);
        Check(parent.GetTable(12,1).Select<int,string>(9).Value=="sibling");
        if(edited)Check(parent.GetTable(12,48).Select<int,int>(-1).Value==23);
        else if(paired)Check(parent.GetTable(12,48).Count()==0);
        long total=0;
        var ordered=view.SelectForward<int,string>();
        int seen=0;
        foreach(var pair in ordered.Zip(expected,(r,e)=>(r,e))){
            Check(pair.r.Key==pair.e.Key&&pair.r.Value==pair.e.Value);
            if(seen%127==0){
                Check(view.Select<int,string>(pair.e.Key).Value==pair.e.Value);
                Check(view.SelectDirect<int,string>(pair.r.LinkToValue).Value==pair.e.Value);
            }
            total+=pair.r.Value.Length;
            seen++;
        }
        Check(seen==expected.Count);
        Check(view.SelectBackward<int,string>().Select(r=>r.Key).SequenceEqual(expected.Keys.Reverse()));
        Console.WriteLine($"bulk {view.Count()} {view.Min<int,string>().Key} {view.Max<int,string>().Key} {total}");
    }

    static void RecreateParents(DBreezeEngine db, string mode) {
        static string Read(NestedTable t) {
            try { return $"{t.Count()}/{t.Select<int,int>(1).Value}/{t.Select<int,int>(2).Value}/{t.Select<int,int>(-1).Value}"; }
            catch (InvalidOperationException ex) when (ex is not ObjectDisposedException) { return "stale"; }
        }
        foreach (bool rollback in new[] {false,true})
        foreach (bool held in new[] {false,true})
        foreach (string op in new[] {"delete","clear","twice","twice-closed","replace","expand"}) {
            string table = $"unlink-{rollback}-{held}-{op}";
            if (mode is "unlink-seed" or "unlink-memory") {
                using var seed = db.GetTransaction();
                using var a = seed.InsertTable(table, 4, 0);
                using var b = seed.InsertTable(table, 4, 1);
                a.Insert(1,111);
                b.Insert(1,112);
                seed.Commit();
                if (mode == "unlink-seed") continue;
            }
            if (mode is "unlink-edit" or "unlink-memory") {
                using var tx = db.GetTransaction();
                using var original = held ? tx.InsertTable(table,4,0) : null;
                using var extra = op == "expand" ? tx.InsertTable(table,4,2) : null;
                if (extra != null) extra.Insert(2,224);
                else if (op == "clear") tx.RemoveAllKeys(table,false);
                else if (op == "replace") tx.Insert(table,4,Array.Empty<byte>());
                else tx.RemoveKey(table,4);
                using var temporary = op == "twice" ? tx.InsertTable(table,4,0) : null;
                if (temporary != null || op == "twice-closed") {
                    if (temporary != null) temporary.Insert(9,99);
                    else {
                        using var closed = tx.InsertTable(table,4,0);
                        closed.Insert(9,99);
                    }
                    tx.RemoveKey(table,4);
                }
                using var next = tx.InsertTable(table,4,0);
                next.Insert(2,222);
                using var opened = new ManualResetEventSlim();
                using var finished = new ManualResetEventSlim();
                var reader = Task.Factory.StartNew(() => {
                    using var r = db.GetTransaction();
                    using var low = r.SelectTable(table,4,0);
                    using var high = r.SelectTable(table,4,1);
                    using var row = r.Select<int,byte[]>(table,4).GetTable(0);
                    void Report(string phase) => Console.WriteLine($"{table} {phase} {Read(low)} {Read(high)} {Read(row)}");
                    try { Report("before"); }
                    finally { opened.Set(); }
                    if (!finished.Wait(TimeSpan.FromSeconds(15))) throw new TimeoutException();
                    Report("after");
                    using var fresh = r.SelectTable(table,4,0);
                    Console.WriteLine($"{table} fresh {Read(fresh)}");
                }, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
                try {
                    if (!opened.Wait(TimeSpan.FromSeconds(15))) throw new TimeoutException();
                    if (rollback) {
                        tx.Rollback();
                        if (original != null) original.Insert(-1,99);
                        else {
                            using var again = tx.InsertTable(table,4,0);
                            again.Insert(-1,99);
                        }
                    }
                    tx.Commit();
                } finally {
                    finished.Set();
                    reader.GetAwaiter().GetResult();
                }
            }
            using var check = db.GetTransaction();
            using var first = check.SelectTable(table,4,0);
            using var second = check.SelectTable(table,4,1);
            using var third = check.SelectTable(table,4,2);
            Console.WriteLine($"{table} reopen {check.Select<int,byte[]>(table,4).Value.Length} {Read(first)} {Read(second)} {Read(third)}");
        }
    }

    static void RenameParents(DBreezeEngine db, string mode) {
        foreach (bool rollback in new[] {false,true})
        foreach (string variant in new[] {"cold","held","edit"})
        foreach (string target in new[] {"b","prefix",""}) {
            bool edit = variant == "edit";
            string table = $"swap-{rollback}-{variant}-{target}";
            if (mode is "rename-seed" or "rename-memory") {
                using var seed = db.GetTransaction();
                foreach (uint slot in new uint[] {0, 3}) {
                    using var a = seed.InsertTable(table, "from", slot);
                    using var b = seed.InsertTable(table, target, slot);
                    a.Insert(1, 11 + (int)slot);
                    b.Insert(1, 22 + (int)slot);
                }
                seed.Insert(table, "prefix-more", 33);
                seed.Commit();
                if (mode == "rename-seed") continue;
            }
            if (mode is "rename-edit" or "rename-memory") {
                using var tx = db.GetTransaction();
                using var source = variant == "cold" ? null : tx.InsertTable(table, "from", 0);
                using var dest = variant == "cold" ? null : tx.InsertTable(table, target, 0);
                if (edit) {
                    source.Insert(2, 111);
                    dest.Insert(2, 222);
                }
                tx.ChangeKey(table, "from", target, out var address, out bool changed);
                Check(changed && tx.Select<string,byte[]>(table,target).LinkToValue.SequenceEqual(address));
                if (dest != null) try { dest.Insert(4,444); throw new Exception("Stale target writable"); }
                catch (InvalidOperationException) {}
                using var opened = new ManualResetEventSlim();
                using var finished = new ManualResetEventSlim();
                var reader = Task.Factory.StartNew(() => {
                    using var r = db.GetTransaction();
                    using var a = r.SelectTable(table, "from", 0);
                    using var b = r.SelectTable(table, target, 0);
                    static string Read(NestedTable t) {
                        try { return t.Select<int,int>(1).Value.ToString(); }
                        catch (InvalidOperationException) { return "stale"; }
                    }
                    using var rowA = r.Select<string,byte[]>(table, "from").GetTable(0);
                    using var rowB = r.Select<string,byte[]>(table, target).GetTable(0);
                    using var lateA = r.SelectTable(table, "from", 3);
                    using var lateB = r.SelectTable(table, target, 3);
                    Console.WriteLine($"{table} before {Read(a)} {Read(b)} {Read(rowA)} {Read(rowB)} {Read(lateA)} {Read(lateB)}");
                    opened.Set();
                    if (!finished.Wait(TimeSpan.FromSeconds(15))) throw new TimeoutException();
                    Console.WriteLine($"{table} after {Read(a)} {Read(b)} {Read(rowA)} {Read(rowB)} {Read(lateA)} {Read(lateB)}");
                }, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
                try {
                    if (!opened.Wait(TimeSpan.FromSeconds(15))) throw new TimeoutException();
                    if (rollback) tx.Rollback();
                    else tx.Commit();
                } finally {
                    finished.Set();
                    reader.GetAwaiter().GetResult();
                }
                if (source != null) source.Insert(3,13);
                else tx.InsertTable(table, rollback ? "from" : target, 0).Insert(3,13);
                if (rollback) (dest ?? tx.InsertTable(table, target, 0)).Insert(3,23);
                tx.Commit();
            }
            using var check = db.GetTransaction();
            foreach (string key in new[] {"from",target})
            foreach (uint slot in new uint[] {0,3}) {
                using var row = check.SelectTable(table,key,slot);
                Console.WriteLine($"{table} {key} {slot} {check.Select<string,byte[]>(table,key).Exists} {row.Select<int,int>(1).Value} {row.Select<int,int>(2).Value} {row.Select<int,int>(3).Value} {row.Select<int,int>(4).Value} {check.Select<string,int>(table,"prefix-more").Value}");
            }
        }
    }

    public static void Run(string mode,string folder){
        if(mode=="admission"){CheckAdmission();return;}
        if(mode.StartsWith("bench-")||mode.StartsWith("check-")||mode.StartsWith("seed-")||mode.StartsWith("read-")){NestedBench.Run(mode,folder);return;}
        bool memory=mode.EndsWith("memory");
        using var engine=memory?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(folder);
        if(mode.StartsWith("unlink-")){RecreateParents(engine,mode);return;}
        if(mode.StartsWith("rename-")){RenameParents(engine,mode);return;}
        if(mode.StartsWith("live-")){LiveRows(engine,mode.Contains("grow"),mode);return;}
        if(mode.StartsWith("bulk-")){Bulk(engine,mode);return;}
        if(mode.StartsWith("slot-")){InitialSlot(engine,mode);return;}
        using var tx=engine.GetTransaction();
        if(mode is "create" or "memory"){
            var t=tx.InsertTable<byte>(Name,42,0);
            int i=0;
            foreach(string k in new[]{"a","abc","abd","b","c","ca","car","cat","d","e","f","f2","z"})t.Insert(k,++i);
            WriteCollections(tx.InsertTable<byte>(Name,42,1),false);
            Rows(tx.InsertTable<byte>(Name,42,2));
            tx.InsertTable<byte>(Name,42,3).Insert(1,10).Insert(2,20);
            tx.Commit();
            Read(tx);
            if(!memory)return;
        }
        if(mode is "edit" or "memory"){
            var t=tx.InsertTable<byte>(Name,42,0);
            t.Insert("car",700).Insert("cap",500).RemoveKey("abc");
            Ranges(t);
            WriteCollections(tx.InsertTable<byte>(Name,42,1),true);
            tx.InsertTable<byte>(Name,42,3).RemoveAllKeys();
            tx.Rollback();
            Read(tx);
            t=tx.InsertTable<byte>(Name,42,0);
            t.Insert("car",700).Insert("cap",500).RemoveKey("abc");
            WriteCollections(tx.InsertTable<byte>(Name,42,1),true);
            var rows=tx.InsertTable<byte>(Name,42,2);
            var before=rows.Select<int,byte[]>(7).LinkToValue;
            rows.Technical_SetTable_OverwriteIsNotAllowed();
            rows.Insert(7,new byte[]{9,9,9,9},out var after,out bool again);
            Check(again);
            Console.WriteLine($"append {!before.SequenceEqual(after)}");
            tx.InsertTable<byte>(Name,42,3).RemoveAllKeys();
            tx.Commit();
        }
        Read(tx);
    }
}
