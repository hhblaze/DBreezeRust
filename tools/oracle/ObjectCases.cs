using DBreeze;
using DBreeze.Objects;
using DBreeze.Transactions;
using DBreeze.Utils;
using Item=DBreeze.Objects.DBreezeObject<string>;
using Index=DBreeze.Objects.DBreezeIndex;

// Compare keys, link suffixes, serialized fields and return values. Addresses
// are relative to each database and are compared for identity, not offset.
static class ObjectCases
{
    static readonly string[] Names=["order","suffix","fast","remove","conflict","reused","stale","empty","pending","pending-change","pending-other","pending-fast","pending-flush","pending-rollback","same-size","same-size-flush","grow","grow-flush","no-old","no-old-flush","blocks"];
    static int Flag(bool v)=>v?1:0;
    static byte[] Key(int id) => ((byte)1).ToIndex(id);
    static string Hex(byte[] data)=>Convert.ToHexString(data);
    static Item Record(string entity, string name, int id=1) => new(){
        Entity=entity, IncludeOldEntityIntoResult=true,
        Indexes = new List<Index>{new(2,name),new(1,id){PrimaryIndex=true},new(3,"unique",id){AddPrimaryToTheEnd=false}}
    };
    static Item Unique(string s,int id)=>new(){
        Entity=s,IncludeOldEntityIntoResult=true,Indexes=new List<Index>{
            new(1,id){PrimaryIndex=true},new(2,"shared"){AddPrimaryToTheEnd=false}
        }
    };
    static Item Ordered(int step){
        Index P()=>new(9,1){PrimaryIndex=true};
        Index U(byte i)=>new(i,"U"){AddPrimaryToTheEnd=false};
        return new Item {
            Entity="XYZW"[step].ToString(),IncludeOldEntityIntoResult=true,
            Indexes=step switch {
                0=>new List<Index>{U(7),new(4,"A"),P(),new(2,"B"),U(8)},
                1=>new List<Index>{P(),new(2,(object)null),new(7,(object)null),U(5),U(6)},
                2=>new List<Index>{P(),new(4,(object)null),new(8,(object)null),U(1)},
                _=>new List<Index>{P(),new(7,"C"),U(3)}
            }
        };
    }

    static void Dump(Transaction tx,string table){
        if(table=="blocks"){
            byte[] p=tx.Select<int,byte[]>(table,1).Value;
            var inner=tx.SelectDataBlock(table,p);
            Console.WriteLine($"blocks {Hex(inner[8..])} {Hex(tx.SelectDataBlockWithFixedAddress<byte[]>(table,p))}");
            return;
        }
        var rows=tx.SelectForward<byte[],byte[]>(table).ToList();
        Console.WriteLine($"{table} rows {rows.Count}");
        foreach(var row in rows){
            var ptr=row.Value[..16];
            string bytes=Hex(tx.SelectDataBlockWithFixedAddress<byte[]>(table,ptr));
            Console.WriteLine($"{Hex(row.Key)}/{Hex(row.Value[16..])} {row.ObjectGet<string>().Entity??"<null>"} {bytes}");
        }
    }
    static void Blocks(Transaction t,string table,string mode){
        if(mode=="seed"){
            var addr=t.InsertDataBlockWithFixedAddress(table,null,new byte[]{1,2,3,4,5,6});
            t.Insert(table,1,addr);
            t.Commit();
        }
        if(mode!="edit")return;
        var link=t.Select<int,byte[]>(table,1).Value;
        void Save(byte[] value){
            var before=t.SelectDataBlock(table,link);
            var fixedLink=t.InsertDataBlockWithFixedAddress(table,link,value);
            if(!link.SequenceEqual(fixedLink))throw new InvalidDataException("Fixed link moved");
            var inner=t.SelectDataBlock(table,link);
            Console.WriteLine($"reuse {Flag(inner[..8].SequenceEqual(before[..8]))}");
            Dump(t,table);
            t.Commit();
        }
        Save([10,11,12]);
        Save([1,2,3,4,5,6]);
        Save([1,2,3,4,5,6,7]);
        t.Technical_SetTable_OverwriteIsNotAllowed(table);
        Save([8,9]);
    }

    static void Case(Transaction t,string table,string mode){
        byte[] Save(Item item,byte[] old=null,bool fast=false){
            var r=t.ObjectInsert(table,item,fast);
            var p=r.PtrToObject;
            string relation=p==null?"null":old==null?"new":old.SequenceEqual(p)?"same":"moved";
            Console.WriteLine($"{table} {item.Entity} {Flag(r.EntityWasInserted)} {Flag(r.OldEntityWasFound)} {r.OldEntity??"-"} {relation}");
            return p;
        }
        if(table=="blocks"){Blocks(t,table,mode);return;}
        if(mode=="seed"){
            if(table=="order")Save(Ordered(0));
            else if(table=="conflict"){Save(Unique("left",1));Save(Unique("right",2));}
            else if(table=="empty")Save(Record("","base"));
            else Save(Record("old","base"));
            t.Commit();
            if(table is "suffix" or "fast" or "remove"){
                var value=t.Select<byte[],byte[]>(table,Key(1)).Value;
                t.Insert(table,Key(1),value.Concat(new byte[]{123,42,99}).ToArray());
                t.Commit();
            }
            return;
        }
        if(mode!="edit")return;
        if(table=="order"){
            var addr=t.Select<byte[],byte[]>(table,((byte)9).ToIndex(1)).Value;
            for(int step=1;step<=3;step++){
                Save(Ordered(step),addr);
                t.Commit();
                Dump(t,table);
            }
            Save(Ordered(3),addr);
            t.Commit();
            return;
        }
        var p=t.Select<byte[],byte[]>(table,Key(1)).Value[..16];
        switch(table){
            case "suffix":
            case "fast":
                Save(Record("new","branch"),p,table=="fast");
                break;
            case "remove":
                t.ObjectRemove(table,Key(1));break;
            case "conflict":
                t.ObjectRemove(table,Key(1));t.Commit();Dump(t,table);
                Save(Unique("right",2));
                break;
            case "reused":{
                var r=Record("A","leaf");
                foreach(var s in new[]{"A","B","C"}){
                    r.Entity=s;
                    Save(r,p);
                    t.Commit();
                    Dump(t,table);
                }
                return;
            }
            case "stale":{
                var stale=t.Select<byte[],byte[]>(table,Key(1)).ObjectGet<string>();
                Save(Record("changed","now"),p);
                t.Commit();
                stale.Indexes=Record("X","stale").Indexes;
                stale.Entity="stale";stale.IncludeOldEntityIntoResult=true;
                Save(stale,p);
                break;
            }
            case "empty":
                Save(Record("","base"),p);Save(Record("after","test"),p);break;
            default:
                if(table.StartsWith("pending",StringComparison.Ordinal)){
                    Save(Record("fast-first","temp"),p,true);
                    if(table=="pending-flush")t.RandomKeySorter.Flush();
                    Save(table switch {
                        "pending-change"=>Record("new","base"),
                        "pending-other"=>Record("new","next"),
                        _=>Record("old","base")
                    },p,table=="pending-fast");
                    if(table=="pending-rollback"){t.Rollback();return;}
                    t.Commit();
                    Console.WriteLine("address "+t.ObjectGetByFixedAddress<string>(table,p).Entity);
                    return;
                }
                var a=Record(table.StartsWith("same-size",StringComparison.Ordinal)?"new":"ordinary","temp");
                var b=Record("new","base");
                a.IncludeOldEntityIntoResult=b.IncludeOldEntityIntoResult=!table.StartsWith("no-old",StringComparison.Ordinal);
                Save(a,p);
                if(table.EndsWith("-flush",StringComparison.Ordinal))t.RandomKeySorter.Flush();
                Save(b,p);
                break;
        }
        t.Commit();
    }
    // Each participant owns three objects plus independent copies of their
    // initial fixed addresses and inner links. Preserve, shrink and grow.
    static void Pair(DBreezeEngine db,string action){
        string[] tables=["fixed-a","fixed-b"];
        bool changed=action is "edit" or "verify";
        string[] original=["base","larger-payload","tiny"];
        string[] updated=["next","smaller","larger-payload"];
        string[] expected=changed?updated:original;
        string label=changed?"blue":"pink";
        if(action is "create" or "edit"){
            using var tx=db.GetTransaction();
            tx.SynchronizeTables(tables);
            foreach(string table in tables){
                for(int i=0;i<3;i++){
                    var r=tx.ObjectInsert(table,Record(expected[i],label,i));
                    if(!r.EntityWasInserted || (changed && r.OldEntity!=original[i]))
                        throw new InvalidDataException("Object write result");
                    if(!changed){
                        var fixedLink=r.PtrToObject;
                        tx.Insert(table,((byte)9).ToIndex(i),fixedLink.Concat(tx.SelectDataBlock(table,fixedLink)).ToArray());
                    }
                }
            }
            if(action=="edit" && Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string checkpoint){
                var handler=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!
                    .GetField("Handler",System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.NonPublic)!;
                handler.SetValue(null,(Action<string>)(phase=>{if(phase==checkpoint)Environment.Exit(86);}));
            }
            tx.Commit();
        }
        using var t=db.GetTransaction();
        foreach(string table in tables){
            if(t.Count(table)!=12)throw new InvalidDataException("Unexpected row count");
            for(int i=0;i<3;i++){
                var baseline=t.Select<byte[],byte[]>(table,((byte)9).ToIndex(i)).Value;
                var fixedLink=baseline[..16];
                foreach(var k in new[]{Key(i),((byte)2).ToIndex(label,i),((byte)3).ToIndex("unique",i)}){
                    var row=t.Select<byte[],byte[]>(table,k);
                    if(!row.Exists || !fixedLink.SequenceEqual(row.Value) || row.ObjectGet<string>().Entity!=expected[i])
                        throw new InvalidDataException("Unexpected object or index");
                }
                var inner=t.SelectDataBlock(table,fixedLink);
                if(!changed && !inner.SequenceEqual(baseline[16..]))throw new InvalidDataException("Original link changed");
                bool reused=inner[..12].SequenceEqual(baseline[16..28]);
                if(reused!=(i<2 || !changed))throw new InvalidDataException("Unexpected capacity");
                if(t.ObjectGetByFixedAddress<string>(table,fixedLink).Entity!=expected[i])throw new InvalidDataException("Link mismatch");
            }
        }
        Console.WriteLine($"fixed 2 24 {label}");
    }
    static void Nullable(DBreezeEngine db,string mode){
        const string table="nullable-blocks";
        string Value(byte[] b)=>b==null?"null":"["+Hex(b)+"]";
        string Desc(byte[] a)=>(a[..8].All(b=>b==0)?"zero":"offset")+"-"+Hex(a[8..]);
        void DumpAll(string tag){
            using var t=db.GetTransaction();
            var row=t.Select<int,byte[]>(table,1);
            var ptr=row.Value[..16];
            var link=row.Value[16..32];
            var inner=t.SelectDataBlock(table,link);
            var sub=t.SelectTable(table,2,0);
            var child=sub.Select<int,byte[]>(3);
            Console.WriteLine($"{tag} dynamic {Desc(ptr)} {Value(t.SelectDataBlock(table,ptr))} {Value(row.GetDataBlock())}");
            Console.WriteLine($"{tag} fixed {Desc(inner)} {Value(t.SelectDataBlockWithFixedAddress<byte[]>(table,link))} {Value(row.GetDataBlockWithFixedAddress<byte[]>(16))}");
            Console.WriteLine($"{tag} child {Desc(child.Value)} {Value(sub.SelectDataBlock(child.Value))} {Value(child.GetDataBlock())}");
        }
        void WriteAll(string tag,byte[] data,bool fresh=false,bool append=false,bool childAppend=false){
            using(var t=db.GetTransaction()){
                byte[] original=fresh?null:t.Select<int,byte[]>(table,1).Value;
                var address=original?[..16];
                var fixedLink=original?[16..32];
                var inner=fresh?null:t.SelectDataBlock(table,fixedLink);
                if(append)t.Technical_SetTable_OverwriteIsNotAllowed(table);
                var ptr=t.InsertDataBlock(table,address,data);
                var link=t.InsertDataBlockWithFixedAddress<byte[]>(table,fixedLink,data);
                t.Insert(table,1,ptr.Concat(link).ToArray());
                var sub=t.InsertTable(table,2,0);
                var child=fresh?null:sub.Select<int,byte[]>(3).Value;
                if(childAppend)sub.Technical_SetTable_OverwriteIsNotAllowed();
                var updated=sub.InsertDataBlock(child,data);
                sub.Insert(3,updated);
                if(!fresh){
                    // Zero-capacity addresses can alias the next allocation.
                    string Same(byte[] a,byte[] b)=>a[8..12].All(x=>x==0)?"-":Flag(a[..8].SequenceEqual(b[..8])).ToString();
                    var target=t.SelectDataBlock(table,link);
                    Console.WriteLine($"{tag} offsets {Same(address,ptr)} {Same(inner,target)} {Same(child,updated)} {Flag(link.SequenceEqual(fixedLink))}");
                }
                t.Commit();
            }
            DumpAll(tag);
        }
        if(mode is "seed" or "memory"){
            WriteAll("missing",null,true);
            WriteAll("empty",[]);
            WriteAll("six",[1,2,3,4,5,6]);
            WriteAll("reserved",null);
        }
        if(mode is "edit" or "memory"){
            DumpAll("before");
            WriteAll("three",[7,8,9]);
            foreach(string kind in new[]{"dynamic","fixed","child"}){
                using var chk=db.GetTransaction();
                var value=chk.Select<int,byte[]>(table,1).Value;
                try{
                    byte[] zero;
                    if(kind=="dynamic")zero=chk.SelectDataBlock(table,chk.InsertDataBlock(table,value[..16],[]));
                    else if(kind=="fixed")zero=chk.SelectDataBlockWithFixedAddress<byte[]>(table,chk.InsertDataBlockWithFixedAddress<byte[]>(table,value[16..],[]));
                    else{
                        var nested=chk.InsertTable(table,2,0);
                        zero=nested.SelectDataBlock(nested.InsertDataBlock(nested.Select<int,byte[]>(3).Value,[]));
                    }
                    Console.WriteLine($"zero {kind} {Value(zero)}");
                }catch(Exception e) when(e.Message=="FSR.WriteByOffset: data == null || data.Length == 0"){
                    Console.WriteLine($"zero {kind} rejected");
                }
                chk.Rollback();
            }
            DumpAll("rollback");
            WriteAll("again",[1,2,3,4,5,6]);
            WriteAll("grow",[11,12,13,14,15,16,17]);
            WriteAll("append",null,false,true);
            WriteAll("two",[11,22]);
            WriteAll("child-append",[33],childAppend:true);
            WriteAll("final",null);
        }
        if(mode is "read" or "memory")DumpAll("reopen");
    }
    static void Policy(DBreezeEngine db,bool reopened){
        foreach(var table in new[]{"main-commit","main-rollback","child-commit","child-rollback","child-close","child-dispose","other-commit"}){
            void Seed(){
                using var t=db.GetTransaction();
                t.Insert(table,0,t.InsertDataBlock(table,null,[1,2,3]));
                for(var i=1;i<=2;++i){
                    var child=t.InsertTable(table,4,(uint)i);
                    child.Insert(1,child.InsertDataBlock(null,[1,2,3]));
                }
                t.Commit();
            }
            if(!reopened){
            Seed();
            using(var t=db.GetTransaction()){
                if(table.StartsWith("main"))t.Technical_SetTable_OverwriteIsNotAllowed(table);
                else {
                    var child=t.InsertTable(table,4,1);
                    child.Technical_SetTable_OverwriteIsNotAllowed();
                    if(table=="child-close")child.CloseTable();
                    if(table=="child-dispose")child.Dispose();
                    if(table=="other-commit")t.Insert(table,7,"other");
                }
                if(table.EndsWith("rollback"))t.Rollback();else t.Commit();
            }
            }
            for(int round=0;round<2;++round){
                using var t=db.GetTransaction();
                var a=t.Select<int,byte[]>(table,0).Value;
                int Same(byte[] x,byte[] y)=>Flag(x[..8].SequenceEqual(y[..8]));
                int TryChild(uint i){
                    var child=t.InsertTable(table,4,i);
                    var p=child.Select<int,byte[]>(1).Value;
                    return Same(p,child.InsertDataBlock(p,[9,8,7]));
                }
                Console.WriteLine($"{table} {round} {Same(a,t.InsertDataBlock(table,a,[4,5,6]))} {TryChild(1)} {TryChild(2)}");
                t.Commit();
            }
        }
    }
    static void Reopen(DBreezeEngine db,bool read){
        foreach(var action in new[]{"remove","clear","recreate","replace","remove-close","clear-close","remove-flag","clear-flag","child-only","control"}){
            string table="reopen-"+action;
            void Dump(string state){
                using var t=db.GetTransaction();
                var row=t.Select<int,byte[]>(table,4);
                var sub=t.SelectTable(table,4,1);
                Console.WriteLine($"{action} {state} row={Flag(row.Exists)} count={sub.Count()} old={Flag(sub.Select<int,int>(1).Value==111)} next={Flag(sub.Select<int,int>(2).Value==222)}");
            }
            if(read){Dump("reopened");continue;}
            using(var t=db.GetTransaction()){
                var sub=t.InsertTable(table,4,1);
                if(action.EndsWith("-flag"))sub.Technical_SetTable_OverwriteIsNotAllowed();
                sub.Insert(1,111);
                if(action.EndsWith("-close"))sub.CloseTable();
                t.Commit();
            }
            using(var t=db.GetTransaction()){
                if(action.StartsWith("remove"))t.RemoveKey(table,4);
                else if(action.StartsWith("clear"))t.RemoveAllKeys(table,false);
                else if(action=="recreate")t.RemoveAllKeys(table,true);
                else if(action=="replace")t.Insert(table,4,new byte[256]);
                else if(action=="child-only")t.InsertTable(table,4,1).RemoveAllKeys();
                t.Commit();
            }
            using(var t=db.GetTransaction()){
                var sub=t.InsertTable(table,4,1);
                sub.Insert(2,222);
                Console.WriteLine($"{action} before count={sub.Count()} old={Flag(sub.Select<int,int>(1).Value==111)} next={Flag(sub.Select<int,int>(2).Value==222)}");
                t.Commit();
            }
            Dump("after");
        }
    }
    static void Lifetimes(DBreezeEngine db){
        foreach(bool restrict in new[]{false,true}){
            string table=restrict?"dictionary-locked":"dictionary-default";
            byte[] before;
            using(var t=db.GetTransaction()){
                var sub=t.InsertTable(table,4,1);
                if(restrict)sub.Technical_SetTable_OverwriteIsNotAllowed();
                sub.Insert(100,111);
                before=sub.Select<int,int>(100).LinkToValue;
                t.Commit();
            }
            using(var t=db.GetTransaction()){
                t.InsertDictionary(table,4,new Dictionary<int,int>{{100,222}},1,false);
                t.Commit();
            }
            using(var t=db.GetTransaction()){
                var row=t.SelectTable(table,4,1).Select<int,int>(100);
                Console.WriteLine($"{table} {row.Value} {Flag(before.SequenceEqual(row.LinkToValue))}");
            }
        }
        foreach(var table in new[]{"child-replace","child-flush","child-move","child-rename","main-remove","main-clear","main-replace","main-recreate","main-rename","child-recreate","child-rolled"}){
            string current=table;
            bool child=table.StartsWith("child");
            int key=4;
            int id=0;
            void Seed(){
                using var t=db.GetTransaction();
                if(child){
                    var sub=t.InsertTable(current,key,1);
                    sub.Insert(++id,sub.InsertDataBlock(null,[1,2,3]));
                }else t.Insert(current,++id,t.InsertDataBlock(current,null,[1,2,3]));
                t.Commit();
            }
            {
                Seed();
                using(var t=db.GetTransaction()){
                    if(child)t.InsertTable(current,key,1).Technical_SetTable_OverwriteIsNotAllowed();
                    else t.Technical_SetTable_OverwriteIsNotAllowed(current);
                    t.Commit();
                }
                if(table.EndsWith("rename")){
                    db.Scheme.RenameTable(current,current+"-renamed");
                    current+="-renamed";
                }else{
                    using var t=db.GetTransaction();
                    if(table=="main-clear")t.RemoveAllKeys(current,false);
                    else if(table.EndsWith("recreate"))t.RemoveAllKeys(current,true);
                    else if(table.EndsWith("replace"))t.Insert(current,child?key:1,new byte[256]);
                    else if(table.EndsWith("flush"))t.InsertTable(current,key,1).RemoveAllKeys();
                    else if(table.EndsWith("-move")){t.ChangeKey(current,key,44);key=44;}
                    else t.RemoveKey(current,child?key:1);
                    if(table.EndsWith("rolled"))t.Rollback();else t.Commit();
                }
                Seed();
                using(var t=db.GetTransaction()){
                    byte[] a,p;
                    bool old;
                    if(child){
                        var sub=t.InsertTable(current,key,1);
                        old=sub.Select<int,byte[]>(1).Exists;
                        a=sub.Select<int,byte[]>(2).Value;
                        p=sub.InsertDataBlock(a,[4,5,6]);
                    }else{
                        old=t.Select<int,byte[]>(current,1).Exists;
                        a=t.Select<int,byte[]>(current,2).Value;
                        p=t.InsertDataBlock(current,a,[4,5,6]);
                    }
                    Console.WriteLine($"{table} {Flag(old)} {Flag(a[..8].SequenceEqual(p[..8]))}");
                    t.Commit();
                }
            }
        }
    }
    public static void Run(string mode,string path){
        if(mode=="lifetimes"){
            using var db=path=="-"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
            Lifetimes(db);return;
        }
        if(mode is "readd" or "readd-check"){
            using var db=path=="-"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
            Reopen(db,mode=="readd-check");return;
        }
        if(mode is "policy" or "policy-check"){
            using var db=path=="-"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
            Policy(db,mode=="policy-check");return;
        }
        if(mode.StartsWith("block-",StringComparison.Ordinal)){
            using var db=mode=="block-memory"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
            Nullable(db,mode[6..]);
            return;
        }
        using var e=mode=="memory"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
        if(mode.StartsWith("pair-",StringComparison.Ordinal)){Pair(e,mode[5..]);return;}
        string[] phases=mode=="memory"?["seed","edit","read"]:[mode];
        foreach(var phase in phases){
            foreach(var table in Names){
                using var t=e.GetTransaction();
                Case(t,table,phase);
                Dump(t,table);
            }
        }
    }
}
