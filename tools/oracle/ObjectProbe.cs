using DBreeze;
using DBreeze.Objects;
using DBreeze.Transactions;
using DBreeze.Utils;
using Item=DBreeze.Objects.DBreezeObject<string>;
using Index=DBreeze.Objects.DBreezeIndex;

static class ObjectProbe
{
    const string Table="objects";
    static Item Record(string entity, int id, string name, bool create=false) => new(){
        Entity=entity, NewEntity=create, IncludeOldEntityIntoResult=true,
        Indexes = new List<Index>{new(2,name),new(1,id){PrimaryIndex=true},new(3,"unique",id){AddPrimaryToTheEnd=false}}
    };
    static int Flag(bool v)=>v?1:0;
    static byte[] Key(int id) => ((byte)1).ToIndex(id);
    static string Read(Transaction tx, byte[] key){
        var row=tx.Select<byte[],byte[]>(Table,key);
        return row.Exists?row.ObjectGet<string>().Entity:"-";
    }

    static void Dump(Transaction tx, string state) {
        Console.WriteLine(state+" "+string.Join(",",tx.SelectForward<byte[],byte[]>(Table).Select(row=>Convert.ToHexString(row.Key)+"="+row.ObjectGet<string>().Entity)));
    }
    static byte[] Write(Transaction tx,Item item,bool fast=false,byte[] old=null){
        var r=tx.ObjectInsert(Table,item,fast);
        string relation=r.PtrToObject==null?"null":old==null?"new":old.SequenceEqual(r.PtrToObject)?"same":"moved";
        Console.WriteLine($"write {item.Entity} {Flag(r.EntityWasInserted)} {Flag(r.OldEntityWasFound)} {r.OldEntity??"-"} {relation}");
        return r.PtrToObject;
    }
    static void Id<T>(Transaction t,byte tag,uint initial) {
        byte[] address=[tag];
        var first=t.ObjectGetNewIdentity<T>("ids",address,initial);
        var second=t.ObjectGetNewIdentity<T>("ids",address,0);
        Console.WriteLine($"id {tag} {first} {second} {Flag(t.Select<byte[],byte[]>("ids",address).Exists)}");
    }
    public static void Run(string mode,string path){
        if(mode.StartsWith("cases-",StringComparison.Ordinal)){ObjectCases.Run(mode[6..],path);return;}
        var empty=new DBreezeObjectInsertResult<string>();
        if(empty.OldEntityWasFound || !empty.EntityWasInserted || empty.PtrToObject!=null || empty.OldEntity!=null)
            throw new InvalidDataException("Object insert result defaults");
        var sorter=new RandomKeySorter();
        if(sorter.AutomaticFlushLimitQuantityPerTable!=1_000_000)throw new InvalidDataException("Sorter default limit");
        using var e=new DBreezeEngine(path);
        using var t=e.GetTransaction();
        if(mode=="repeat"){
            Write(t,Record("draft",1,"alpha",true));
            Write(t,Record("second",1,"beta"));
            Write(t,Record("transient",2,"alpha",true));
            t.ObjectRemove(Table,Key(2));
            t.Commit();
            Dump(t,"replaced");
            Write(t,Record("rolled",1,"gamma"));
            t.RandomKeySorter.Flush();
            Dump(t,"dirty");
            t.Rollback();
            Dump(t,"reset");
            var edit=t.Select<byte[],byte[]>(Table,Key(1)).ObjectGet<string>();
            edit.Entity="third";
            edit.IncludeOldEntityIntoResult=true;
            edit.Indexes=new List<Index>{new(1,1){PrimaryIndex=true}};
            Write(t,edit);
            t.Commit();
            Dump(t,"preserved");
            return;
        }
        if(mode=="sorter"){
            t.SynchronizeTables("sort-*","ids");
            var s=t.RandomKeySorter;
            Console.WriteLine($"limit {s.AutomaticFlushLimitQuantityPerTable}");
            s.AutomaticFlushLimitQuantityPerTable=1;
            s.Insert("sort-a",1,"a");
            s.Insert("sort-a",2,"b");
            s.Insert("sort-b",1,"x");
            Console.WriteLine($"queued {Flag(e.Scheme.IfUserTableExists("sort-a"))} {Flag(e.Scheme.IfUserTableExists("sort-b"))} {t.Count("sort-a")}");
            s.Remove("sort-a",2);
            s.Insert("sort-a",1,"c");
            s.Flush("sort-a");
            Console.WriteLine($"flush {t.Count("sort-a")} {t.Select<int,string>("sort-a",1).Value} {t.Count("sort-b")}");
            s.Flush();
            Console.WriteLine($"all {t.Count("sort-b")}");
            t.Rollback();
            Console.WriteLine($"rollback {t.Count("sort-a")} {t.Count("sort-b")}");
            Id<short>(t,1,32767);Id<ushort>(t,2,65535);Id<int>(t,3,2147483647);
            Id<uint>(t,4,uint.MaxValue);Id<long>(t,5,0);Id<ulong>(t,6,uint.MaxValue);
            t.Commit();
            foreach(var r in t.SelectForward<byte[],byte[]>("ids")) Console.WriteLine($"counter {r.Key[0]} {Convert.ToHexString(r.Value)}");
            return;
        }
        if(mode=="create"){
            var addr=Write(t,Record("one",1,"alice",true));
            Write(t,Record("two",2,"alice",true));
            Console.WriteLine($"before {Read(t,Key(1))} {t.ObjectGetByFixedAddress<string>(Table,addr).Entity}");
            t.RandomKeySorter.Flush(Table);
            Dump(t,"flushed");
            t.Commit();
            Dump(t,"base");
            return;
        }
        if(mode=="extend"){
            Dump(t,"base");
            byte[] old=t.Select<byte[],byte[]>(Table,Key(1)).Value;
            Write(t,Record("one",1,"alice"),false,old);
            var modified=Record("ONE",1,"bob");
            modified.Indexes[2]=new Index(3,(object)null);
            Write(t,modified,false,old);
            Console.WriteLine("before "+Read(t,Key(1)));
            t.Commit();
            Dump(t,"changed");
            var moved=Write(t,Record("fast",1,"bob"),true,old);
            t.Commit();
            Console.WriteLine($"links {t.ObjectGetByFixedAddress<string>(Table,old).Entity} {t.ObjectGetByFixedAddress<string>(Table,moved).Entity}");
            Dump(t,"fast");
            t.ObjectRemove(Table,((byte)2).ToIndex("alice",2),true);
            Dump(t,"buffered");
            t.Commit();
            Dump(t,"extended");
            return;
        }
        if(mode=="verify"){
            Dump(t,"extended");
            if(Read(t,Key(1))!="fast" || Read(t,Key(2))!="-" || t.Count(Table)!=3)throw new InvalidDataException();
            return;
        }
        throw new ArgumentException(mode);
    }
}
