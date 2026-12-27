using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Utils;
using DBreeze.Objects;

static class KeyTypes {
    static string Hex(byte[] x)=>x==null?"null":Convert.ToHexString(x);
    public static void Run(string mode, string path){
        using var e=mode=="memory"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
        if(mode=="read"){
            using var tx=e.GetTransaction();
            foreach(int key in new[]{1,2,9,10})Console.WriteLine($"part {key} {Hex(tx.Select<int,byte[]>("part",key).Value)}");
            Console.WriteLine($"max {Hex(tx.Select<byte[],byte[]>("part",new byte[65535]).Value)}");
            Console.WriteLine($"side {Hex(tx.Select<int,byte[]>("side",1).Value)}");
            using(var t=tx.SelectTable("part",3,0))Console.WriteLine($"nested {Hex(t.Select<int,byte[]>(1).Value)}");
            foreach(var row in tx.SelectForward<byte[],byte[]>("boxed"))
                Console.WriteLine($"object {Hex(row.Key)} {row.ObjectGet<string>().Entity}");
            return;
        }
        if(mode!="memory" && mode!="write")throw new ArgumentException(mode);
        void Observe(string op,Func<byte[]> call){
            try {Console.WriteLine($"{op} {Hex(call())}");}
            catch(NullReferenceException) when(op=="index missing"){Console.WriteLine($"{op} null element");}
            catch(Exception ex){Console.WriteLine($"{op} {ex.GetType().Name} {ex.Message}");}
        }
        foreach(bool value in new[]{false,true}){
            Observe("key",()=>DataTypesConvertor.ConvertKey(value));
            Observe("value",()=>DataTypesConvertor.ConvertValue(value));
            Observe("index",()=>BytesProcessing.ToIndex(1,value,(short?)7));
            using var tx=e.GetTransaction();
            Observe("select missing",()=>new[]{(byte)(tx.Select<bool,int>("absent",value).Exists?1:0)});
            Observe("sort",()=>{tx.InsertRandomKeySorter("bool",value,17);return null;});
            Observe("remove",()=>{tx.RemoveRandomKeySorter("bool",value);return null;});
            Observe("insert",()=>{tx.Insert("bool",value,17);tx.Commit();return new byte[]{(byte)tx.Count("bool")};});
            Observe("created",()=>new[]{(byte)(e.Scheme.IfUserTableExists("bool")?1:0)});
            Observe("select",()=>new byte[]{(byte)tx.Select<bool,int>("bool",value).Value});
        }
        using(var tx=e.GetTransaction()){
            tx.SynchronizeTables("part","side");
            tx.Insert("part",1,"abc");
            tx.Insert("side",1,"123");
            using(var t=tx.InsertTable("part",3,0)) t.Insert(1,"abc");
            tx.Commit();
            var large=new byte[65536];
            tx.Insert("part",1,"a1");
            Observe("long insert",()=>{tx.Insert("part",large,0);return null;});
            Observe("long after",()=>tx.Select<int,byte[]>("part",1).Value);
            tx.Insert("part",1,"a2");
            Observe("long partial",()=>{tx.InsertPart("part",large,0,0);return null;});
            Observe("long after",()=>tx.Select<int,byte[]>("part",1).Value);
            tx.Insert("part",1,"a3");
            Observe("long remove",()=>{tx.RemoveKey("part",large);return null;});
            Observe("long after",()=>tx.Select<int,byte[]>("part",1).Value);
            tx.Insert("part",1,"a4");
            Observe("long select",()=>tx.Select<byte[],byte[]>("part",large).Value);
            Observe("long after",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("long change old",()=>{tx.ChangeKey("part",large,1.To_4_bytes_array_BigEndian(),out var p,out var changed);return new[]{(byte)(changed?1:0)};});
            Observe("long after",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("long change new",()=>{tx.ChangeKey("part",1.To_4_bytes_array_BigEndian(),large,out var p,out var changed);return new[]{(byte)(changed?1:0)};});
            Observe("long after",()=>tx.Select<int,byte[]>("part",1).Value);
            tx.Insert("part",1,"a5");
            Observe("type fail",()=>{tx.Insert("part",false,1);return null;});
            Observe("type after",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("part range",()=>{
                try {tx.InsertPart("part",1,(bool?)null,uint.MaxValue);return null;}
                catch(ArgumentOutOfRangeException){return new byte[]{1};}
            });
            Observe("part after range",()=>tx.Select<int,byte[]>("part",1).Value);
            tx.Insert("side",1,"456");
            tx.Insert("part",1,"def");
            tx.Insert("part",9,"new");
            Observe("part before",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("part",()=>{tx.InsertPart("part",1,(int?)null,1);return null;});
            Observe("part immediate",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("part sibling",()=>tx.Select<int,byte[]>("side",1).Value);
            Observe("part new",()=>{tx.InsertPart("part",2,(bool?)null,0);return null;});
            Observe("part after",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("part count",()=>new[]{(byte)tx.Count("part")});
            using(var t=tx.InsertTable("part",3,0)){
                t.Insert(1,"ghi");
                Observe("nested before",()=>t.Select<int,byte[]>(1).Value);
                Observe("nested part",()=>{t.InsertPart(1,(int?)null,1);return null;});
                Observe("nested after",()=>t.Select<int,byte[]>(1).Value);
                Observe("nested key",()=>{t.Insert(true,1);return null;});
                Observe("nested select",()=>t.Select<bool,byte[]>(true).Value);
            }
            tx.Insert("part",10,"later");
            tx.Insert("part",new byte[65535],"max");
            Observe("max key",()=>tx.Select<byte[],byte[]>("part",new byte[65535]).Value);
            tx.Commit();
            Observe("part committed",()=>tx.Select<int,byte[]>("part",1).Value);
            Observe("part retained",()=>tx.Select<int,byte[]>("part",9).Value);
            Observe("part final",()=>tx.Select<int,byte[]>("part",10).Value);
            Observe("part side",()=>tx.Select<int,byte[]>("side",1).Value);
        }
        using(var tx=e.GetTransaction()){
            tx.ObjectInsert("boxed",new DBreezeObject<string>{NewEntity=true, Entity="OK",
                Indexes=new List<DBreezeIndex>{
                    new(1,(short?)7){ PrimaryIndex=true },
                    new(2,false,(int?)-1,"ё"),
                    new(3,true,(ushort?)65535){ AddPrimaryToTheEnd=false },
                    new(4,null,"abc")}});
            tx.Commit();
            foreach(var row in tx.SelectForward<byte[],byte[]>("boxed"))
                Console.WriteLine($"object {Hex(row.Key)}");
        }
        foreach(int i in new[]{int.MinValue,-1,0,1,2,254,255,256,int.MaxValue}){
            Observe($"int {i}",()=>i.ToIndex((byte?)255,(int?)-1,false,"ё"));
            if(i>=0 && i<256)Observe($"byte {i}",()=>((byte)i).ToIndex((byte?)255,(int?)-1,false,"ё"));
        }
        Observe("index empty",()=>1.ToIndex());
        Observe("index null",()=>1.ToIndex(null));
        Observe("index missing",()=>1.ToIndex(new object[]{null}));
    }
}
