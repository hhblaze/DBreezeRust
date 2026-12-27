using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;

static class BlockCases {
    static readonly byte[] Seed=[10,20,30,40,50,60];
    static readonly byte[][] Values=[null,[],[1,2],[9,8,7,6,5,4],[33,11,99,77,2,4,255]];
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);
    static string Result(Func<string> read){
        try{return read();}
        catch(Exception ex){return ex.GetType().Name;}
    }
    static string Addr(byte[] ptr,byte[] old){
        if(ptr==null||ptr.Length!=16)return Hex(ptr);
        bool zero=ptr.AsSpan(0,8).IndexOfAnyExcept((byte)0)<0;
        bool same=old?.Length==16&&ptr.AsSpan(3,5).SequenceEqual(old.AsSpan(3,5));
        return $"{(zero?"z":same?"s":"n")}{Hex(ptr[..3])}{Hex(ptr[8..])}";
    }
    static byte[][] Shapes(byte[] original){
        byte[] Change(int at,byte value){
            var v=(byte[])original.Clone();v[at]=value;return v;
        }
        byte[] Null(){var v=(byte[])original.Clone();v[12]=128;v[15]=0;return v;}
        return [null,[],[1],original[..8],original[..15],original.Concat(new byte[]{1}).ToArray(),
            new byte[16],original,Change(0,1),Change(1,255),Change(2,128),Null(),
            Change(12,128),Change(15,0),Change(15,2),Change(11,0),Change(11,2),Change(8,128)];
    }
    static void Dynamic(DBreezeEngine db,string m,bool nested,bool append){
        string group=nested?"child":"main";
        string name=$"blocks-{group}-{append}";
        byte[] first;
        using(var tx=db.GetTransaction()){
            using(var t=nested?tx.InsertTable(name,0,0):null){
                first=nested?t.InsertDataBlock(null,Seed):tx.InsertDataBlock(name,null,Seed);
                if(nested)t.Insert(1,first);else tx.Insert(name,1,first);
            }
            tx.Commit();
        }
        var shapes=Shapes(first);
        using(var tx=db.GetTransaction()){
            using var t=nested?tx.SelectTable(name,0,0):null;
            for(int i=0;i<shapes.Length;i++){
                var input=shapes[i];
                Console.WriteLine($"{group} {m} {append} read {i} "+Result(()=>Hex(nested?t.SelectDataBlock(input):tx.SelectDataBlock(name,input))));
            }
        }
        using(var tx=db.GetTransaction()){
            for(int i=0;i<shapes.Length;i++) for(int v=0;v<Values.Length;v++){
                using(var t=nested?tx.InsertTable(name,0,0):null){
                    if(append){
                        if(nested)t.Technical_SetTable_OverwriteIsNotAllowed();
                        else tx.Technical_SetTable_OverwriteIsNotAllowed(name);
                    }
                    var input=shapes[i];var data=Values[v];
                    byte[] Read(byte[] p)=>nested?t.SelectDataBlock(p):tx.SelectDataBlock(name,p);
                    string after=Result(()=>{
                        var p=nested?t.InsertDataBlock(input,data):tx.InsertDataBlock(name,input,data);
                        return $"{Addr(p,first)} {Hex(Read(p))} {Hex(Read(first))}";
                    });
                    Console.WriteLine($"{group} {m} {append} edit {i} {v} {after}");
                }
                tx.Rollback();
            }
        }
        using(var tx=db.GetTransaction()){
            using(var t=nested?tx.InsertTable(name,0,0):null){
                byte[] Put(byte[] p,byte[] v)=>nested?t.InsertDataBlock(p,v):tx.InsertDataBlock(name,p,v);
                byte[] Read(byte[] p)=>nested?t.SelectDataBlock(p):tx.SelectDataBlock(name,p);
                var p=Put(first,Values[3]);
                var q=Put(p,Values[2]);
                Console.WriteLine($"{group} {m} {append} repeated {Hex(Read(first))} {Hex(Read(p))} {Hex(Read(q))}");
            }
            tx.Commit();
        }
        using(var tx=db.GetTransaction()){
            using var t=nested?tx.SelectTable(name,0,0):null;
            Console.WriteLine($"{group} {m} {append} final {Hex(nested?t.SelectDataBlock(first):tx.SelectDataBlock(name,first))}");
        }
    }

    static void Fixed(DBreezeEngine db,string m,bool append){
        string name=$"blocks-fixed-{append}";
        byte[] first;
        using(var tx=db.GetTransaction()){
            first=tx.InsertDataBlockWithFixedAddress(name,null,Seed);
            tx.Insert(name,1,first);
            tx.Commit();
        }
        using(var tx=db.GetTransaction()){
            var shapes=Shapes(first);
            for(int i=0;i<shapes.Length;i++){
                var input=shapes[i];
                string Read()=>Hex(tx.SelectDataBlockWithFixedAddress<byte[]>(name,input));
                Console.WriteLine($"fixed {m} {append} read {i} {Result(Read)}");
                for(int v=0;v<Values.Length;v++){
                    if(append)tx.Technical_SetTable_OverwriteIsNotAllowed(name);
                    string after=Result(()=>{
                        var p=tx.InsertDataBlockWithFixedAddress(name,input,Values[v]);
                        var current=tx.SelectDataBlockWithFixedAddress<byte[]>(name,p);
                        var stored=tx.SelectDataBlockWithFixedAddress<byte[]>(name,first);
                        return $"{Addr(p,first)} {Hex(current)} {Hex(stored)}";
                    });
                    Console.WriteLine($"fixed {m} {append} edit {i} {v} {after}");
                    tx.Rollback();
                }
            }
        }
    }

    // Record allocation between two sentinels. Both sentinels and the
    // inferred link belong to an otherwise empty, disposable table.
    static void LostLink(DBreezeEngine db,string m){
        byte[][] inputs=[null,[],new byte[16],new byte[15]];
        for(int i=0;i<inputs.Length;i++){
            string table="fixed-sentinel-"+i;
            byte[] first,last,returned;
            using(var tx=db.GetTransaction()){
                first=tx.InsertDataBlock(table,null,new byte[]{77});
#if DBREEZE_144
                if(inputs[i]?.Length==15) {
                    try {
                        tx.InsertDataBlockWithFixedAddress(table,inputs[i],Seed);
                        throw new InvalidDataException("Accepted a short fixed descriptor");
                    } catch(ArgumentException e) when (e.ParamName=="initialPointer") {}
                    inputs[i]=tx.InsertDataBlock(table,null,null);
                }
#endif
                returned=tx.InsertDataBlockWithFixedAddress(table,inputs[i],Seed);
                last=tx.InsertDataBlock(table,null,new byte[]{78});
                tx.Commit();
            }
            ulong start=System.Buffers.Binary.BinaryPrimitives.ReadUInt64BigEndian(first);
            ulong end=System.Buffers.Binary.BinaryPrimitives.ReadUInt64BigEndian(last);
            var expected=new byte[16];
            System.Buffers.Binary.BinaryPrimitives.WriteUInt64BigEndian(expected,start+1+(ulong)Seed.Length);
            expected[11]=expected[15]=16;
            using var read=db.GetTransaction();
            var value=read.SelectDataBlockWithFixedAddress<byte[]>(table,returned);
            var actual=read.SelectDataBlockWithFixedAddress<byte[]>(table,expected);
            Console.WriteLine($"sentinel {m} {i} {end-start} {returned.SequenceEqual(expected)} {Hex(value)} {Hex(actual)}");
        }
    }

    static void Typed(DBreezeEngine db,string m,bool append){
        string table="fixed-typed-"+append;
        void Series<T>(string kind,T[] values,Func<T,string> render){
            for(int i=0;i<values.Length;i++){
                string prefix=$"typed {m} {append} {kind} {i}";
                byte[] p;
                void Check(Transaction tx,string stage){
                    string value=render(tx.SelectDataBlockWithFixedAddress<T>(table,p));
                    var inner=tx.SelectDataBlock(table,p);
                    Console.WriteLine($"{prefix} {stage} {value} {Hex(tx.SelectDataBlock(table,inner))}");
                }
                using(var tx=db.GetTransaction()){
                    if(append)tx.Technical_SetTable_OverwriteIsNotAllowed(table);
                    p=tx.InsertDataBlockWithFixedAddress<T>(table,null,values[i]);
                    Check(tx,"first");
                    tx.Commit();
                    var next=tx.InsertDataBlockWithFixedAddress<T>(table,p,values[^1]);
                    if(!next.SequenceEqual(p))throw new InvalidDataException("moved fixed address");
                    Check(tx,"pending");
                    tx.Rollback();
                    Check(tx,"rollback");
                    tx.InsertDataBlockWithFixedAddress<T>(table,p,values[^1]);
                    tx.Commit();
                }
                using var read=db.GetTransaction();
                Check(read,"final");
            }
        }
        Series<int?>("nullable",[null,int.MinValue,-1,0,1,int.MaxValue],x=>x?.ToString()??"-");
        Series<long>("long",[long.MinValue,-1,0,1,long.MaxValue],x=>x.ToString());
        Series<bool?>("bool",[true,false,null],x=>x?.ToString()??"-");
        Series<string>("text",[null,"","Я","🧊","a\\b\0C","0123456789"],x=>x==null?"-":Hex(System.Text.Encoding.UTF8.GetBytes(x)));
        Series<double>("double",[-123.5,-0.0,0.0,0.25,1.0,65535.75],x=>BitConverter.DoubleToUInt64Bits(x).ToString("X16"));
    }

    public static void Run(){
        string basePath=Path.Combine(MemoryIsolation.Folder,"blocks");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(basePath,m));
            var db=store.Engine;
            LostLink(db,m);
            foreach(bool append in new[]{false,true}){
                Dynamic(db,m,false,append);
                Dynamic(db,m,true,append);
                Fixed(db,m,append);
                Typed(db,m,append);
            }
            using var tx=db.GetTransaction();
            using var sub=tx.SelectTable("missing",1,0);
            foreach(var input in Shapes(new byte[16])){
                Console.WriteLine($"missing {m} "+Result(()=>Hex(tx.SelectDataBlock("missing",input)))+" "
                    +Result(()=>Hex(sub.SelectDataBlock(input)))+" "
                    +Result(()=>tx.SelectDataBlockWithFixedAddress<int>("missing",input).ToString()));
            }
        }
    }
}
