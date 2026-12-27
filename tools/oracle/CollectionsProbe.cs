using DBreeze;
using DBreeze.Transactions;

static class CollectionsProbe
{
    static readonly string[] Names=["dict","set","nested","rows","blocks","clear","unused"];
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Transaction contract mismatch");
    }
    static void Write(Transaction t,int stage){
        Dictionary<int,string> map=stage switch{
            0=>new(){[-2]="negative",[2]="two",[31]="end"},
            1=>new(){[2]="new",[4]="more"},
            _=>new(){[2]="yes",[9]="nine"}
        };
        bool replace=stage==2;
        HashSet<int> set=new(map.Keys);
        t.InsertDictionary("dict",map,replace);
        t.InsertHashSet("set",set,replace);
        t.InsertDictionary("nested",(byte)19,map,0,replace);
        t.InsertHashSet("nested",(byte)19,set,2,replace);
    }
    static void Read(Transaction t){
        string Map(Dictionary<int,string> input)=>string.Join("|",input.OrderBy(x=>x.Key).Select(x=>$"{x.Key}={x.Value}"));
        string Set(HashSet<int> input)=>string.Join("|",input.Order());
        string map=Map(t.SelectDictionary<int,string>("dict"));
        string set=Set(t.SelectHashSet<int>("set"));
        Check(map==Map(t.SelectDictionary<byte,int,string>("nested",19,0)));
        Check(set==Set(t.SelectHashSet<byte,int>("nested",19,2)));
        Console.WriteLine($"collections {map} {set}");
        var min=t.Min<int,string>("dict");
        var max=t.Max<int,string>("dict");
        Check(min.Exists&&max.Exists);
        Console.WriteLine($"bounds {min.Key} {min.Value} {max.Key} {max.Value}");
    }
    static void Rows(Transaction t){
        const string n="rows";
        t.Insert(n,1,new byte[]{1,2,3,4},out var first,out bool updated);
        Check(!updated&&first.Length==8);
        t.Insert(n,1,new byte[]{7},out var cached,out bool existed,true);
        Console.WriteLine($"skip {existed} {cached?.Length??0} {Convert.ToHexString(t.Select<int,byte[]>(n,1).Value)}");
        t.InsertPart(n,1,new byte[]{5,6},1,out var part,out var changed);
        Check(part.Length==8&&changed);
        t.InsertPart(n,2,new byte[]{0xAA},3,out var other);
        Check(other.Length==8);
        t.ChangeKey(n,1,7,out var moved,out bool renamed);
        t.ChangeKey(n,2,8,out var movedAgain);
        t.ChangeKey(n,-99,10,out var absent,out bool missing);
        Console.WriteLine($"moved {renamed} {moved?.Length??0} {movedAgain?.Length??0} {missing} {absent?.Length??0}");
        t.RemoveKey<int>(n,8,out bool removed,out var deleted);
        Check(removed);
        Console.WriteLine("deleted "+Convert.ToHexString(deleted));
        var address=t.InsertDataBlock("blocks",null,[1,2,3,4,5]);
        var next=t.InsertDataBlock("blocks",address,[7,8,9]);
        Check(address.Length==16&&next.Length==16);
        t.Insert("blocks",1,next);
        var fixedLink=t.InsertDataBlockWithFixedAddress("blocks",null,"block Я");
        t.Insert("blocks",2,new byte[]{0,1}.Concat(fixedLink).ToArray());
        t.Insert("blocks",3,Array.Empty<byte>());
        t.Insert<int,byte[]>("blocks",4,null);
        t.Insert("clear",1,22);
        t.Commit();
        byte[] before=t.Select<int,byte[]>(n,7).LinkToValue;
        t.Technical_SetTable_OverwriteIsNotAllowed(n);
        t.Insert(n,7,new byte[]{9,9,9,9},out var after,out bool again);
        Check(again);
        Console.WriteLine($"append {!before.SequenceEqual(after)}");
        t.RemoveAllKeys("clear",false);
        t.Commit();
    }
    static void CheckRows(Transaction t){
        static string Describe(byte[] bytes)=>bytes==null?"null":"["+Convert.ToHexString(bytes)+"]";
        foreach(bool lazy in new[]{true,false}){
            t.ValuesLazyLoadingIsOn=lazy;
            var target=t.Select<int,byte[]>("blocks",2);
            Check(target.GetDataBlockWithFixedAddress<string>(2)=="block Я");
            var point=t.Select<int,byte[]>("rows",7);
            var missing=t.Select<int,byte[]>("rows",90);
            var empty=t.Select<int,byte[]>("blocks",3);
            var nil=t.Select<int,byte[]>("blocks",4);
            var parts=new[]{point.GetValuePart(2),point.GetValuePart(4),point.GetValuePart(5),
                point.GetValuePart(5,0),point.GetValuePart(uint.MaxValue,2),empty.GetValuePart(1),
                nil.GetValuePart(1),missing.GetValuePart(1)};
            Console.WriteLine($"parts {lazy} {point.TableName??"null"} {string.Join(",",parts.Select(Describe))}");
            point.PrintOut("row");
            missing.PrintOut();
        }
        var at=t.Select<int,byte[]>("blocks",1).Value;
        var data=t.SelectDataBlock("blocks",at);
        var row=t.Select<int,byte[]>("rows",7);
        var direct=t.SelectDirect<int,byte[]>("rows",row.LinkToValue);
        Check(row.Exists&&direct.Exists&&direct.Key==7&&direct.Value.SequenceEqual(row.Value));
        Console.WriteLine($"rows {t.Count("rows")} {Convert.ToHexString(row.Value)} {Convert.ToHexString(data)} {t.Count("clear")}");
    }
    static void Recreate(string mode,string folder){
        const string n="reset";
        bool memory=mode=="memory-reset";
        using var db=memory?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(folder);
        using var tx=db.GetTransaction();
        if(mode=="create-reset"||memory){
            tx.Insert(n,1,new byte[32768]);
            tx.InsertTable<int>(n,2,1).Insert(17,"nested");
            tx.Commit();
            if(!memory)return;
        }
        string path=db.Scheme.GetTablePathFromTableName(n);
        if(mode=="apply-reset"||memory){
            Check(tx.Count(n)==2);
            Check(tx.SelectTable<int>(n,2,1).Select<int,string>(17).Value=="nested");
            tx.RemoveAllKeys(n,false);
            Check(tx.Count(n)==0);
            tx.Rollback();
            Check(tx.Count(n)==2);
            tx.Insert(n,3,"draft");
            tx.RemoveAllKeys(n,true);
            Check(tx.Count(n)==0);
            tx.Insert(n,4,"after");
            tx.Rollback();
            Check(db.Scheme.GetTablePathFromTableName(n)==path);
            Check(tx.Count(n)==0);
            tx.Insert(n,5,"new");
            tx.Commit();
            if(!memory)return;
        }
        Check(tx.Count(n)==1&&tx.Select<int,string>(n,5).Value=="new");
        Check(!tx.Select<int,byte[]>(n,1).Exists);
        Check(tx.SelectTable<int>(n,2,1).Count()==0);
        if(!memory)Check(new FileInfo(path).Length<32768);
        Console.WriteLine("reset 1 new");
    }
    static void Replacement(string mode,string folder){
        string path=Path.GetFullPath(folder);
        string external=Path.Combine(path,"donor");
        string source=Path.Combine(external,"10000001");
        if(mode=="create-replace"){
            Check(!Directory.Exists(path));
            using(var donor=new DBreezeEngine(external)){
                using var tx=donor.GetTransaction();
                tx.Insert("archive",3,"external");
                tx.Commit();
                Check(donor.Scheme.GetTablePathFromTableName("archive")==source);
            }
            using var db=new DBreezeEngine(path);
            using var seed=db.GetTransaction();
            seed.SynchronizeTables("left","right","source");
            seed.Insert("left",1,"before");
            seed.Insert("right",1,"before");
            seed.Insert("source",2,"internal");
            seed.Insert("source",3,seed.InsertDataBlock("source",null,[0,1,2,255]));
            seed.Commit();
            return;
        }
        using var engine=new DBreezeEngine(path);
        string local=engine.Scheme.GetTablePathFromTableName("source");
        Check(!string.IsNullOrEmpty(local));
        if(mode=="apply-replace"){
            using(var tx=engine.GetTransaction()){
                tx.SynchronizeTables("right");
                tx.RestoreTableFromTheOtherFile("right",source);
                tx.Rollback();
            }
            using(var tx=engine.GetTransaction()){
                tx.SynchronizeTables("left","source");
                tx.RestoreTableFromTheOtherFile("left","source",true);
                tx.Rollback();
            }
            return;
        }
        Check(mode=="check-replace");
        foreach(var file in new[]{local,source})foreach(string suffix in new[]{"",".rol",".rhp"})Check(!File.Exists(file+suffix));
        using var read=engine.GetTransaction();
        Check(read.Count("left")==2&&read.Count("right")==1);
        Check(read.Select<int,string>("left",2).Value=="internal"&&read.Select<int,string>("right",3).Value=="external");
        var block=read.SelectDataBlock("left",read.Select<int,byte[]>("left",3).Value);
        Check(block.SequenceEqual(new byte[]{0,1,2,255}));
        Console.WriteLine("replacement internal external "+Convert.ToHexString(block));
    }
    static void EmptySet(DBreezeEngine engine,string mode){
        foreach(bool nested in new[]{false,true}){
            string name=nested?"child-set":"main-set";
            void Replace(HashSet<string> keys,bool rollback=false){
                using var tx=engine.GetTransaction();
                if(nested)tx.InsertHashSet(name,(byte)1,keys,0,true);
                else tx.InsertHashSet(name,keys,true);
                if(rollback)tx.Rollback();
                else tx.Commit();
            }
            void Verify(params string[] expected){
                foreach(bool lazy in new[]{true,false}){
                    using var tx=engine.GetTransaction();
                    tx.ValuesLazyLoadingIsOn=lazy;
                    using var child=nested?tx.SelectTable(name,(byte)1,0):null;
                    var set=nested?child.SelectHashSet<string>():tx.SelectHashSet<string>(name);
                    var count=nested?child.Count():tx.Count(name);
                    var row=nested?child.Select<string,byte[]>(""):tx.Select<string,byte[]>(name,"");
                    Check(set.SetEquals(expected)&&count==(ulong)expected.Length);
                    Check(row.Exists==expected.Contains("")&&(!row.Exists||row.Value==null));
                }
            }
            switch(mode){
                case "seed-empty-set":
                    Replace(["a","A","ab","é"]); Replace([]); Replace(["ab","é",""]);
                    Verify("ab","é","");
                    break;
                case "edit-empty-set":
                    Verify("ab","é",""); Replace([]); Verify();
                    Replace([""]); Replace([],true); Verify("");
                    break;
                case "clear-empty-set":
                    Verify(""); Replace([]); Verify();
                    break;
                case "read-empty-set": Verify(); break;
                default: throw new InvalidDataException(mode);
            }
        }
        Console.WriteLine(mode+" ok");
    }
    public static void Run(string mode,string folder){
        if(mode.EndsWith("-replace",StringComparison.Ordinal)){Replacement(mode,folder);return;}
        if(mode.EndsWith("-reset",StringComparison.Ordinal)){Recreate(mode,folder);return;}
        bool memory=mode=="memory";
        using var e=memory?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(folder);
        if(mode.EndsWith("-empty-set",StringComparison.Ordinal)){EmptySet(e,mode);return;}
        using var t=e.GetTransaction();
        Check(t.ManagedThreadId==Environment.CurrentManagedThreadId&&t.CreatedUdt>0&&t.ValuesLazyLoadingIsOn);
        t.ValuesLazyLoadingIsOn=false;
        if(mode!="verify")t.SynchronizeTables((IList<string>)Names);
        if(mode is "create" or "memory"){
            t.InsertDictionary("unused",new Dictionary<int,string>(),true);
            t.InsertHashSet("unused",new HashSet<int>(),false);
            Console.WriteLine($"empty {e.Scheme.IfUserTableExists("unused")}");
            Write(t,0);
            t.Commit();
            Rows(t);
            Read(t);
            CheckRows(t);
            if(!memory)return;
        }
        if(mode is "edit" or "memory"){
            Write(t,1);
            t.Commit();
            Read(t);
            Write(t,2);
            t.Rollback();
            Read(t);
            var held=t.Select<int,string>("dict",2).LinkToValue;
            var nested=t.SelectTable<byte>("nested",19,0).Select<int,string>(2).LinkToValue;
            Write(t,2);
            t.Commit();
            Console.WriteLine($"preserved {held.SequenceEqual(t.Select<int,string>("dict",2).LinkToValue)} {nested.SequenceEqual(t.SelectTable<byte>("nested",19,0).Select<int,string>(2).LinkToValue)}");
        }
        Read(t);
        CheckRows(t);
    }
}
