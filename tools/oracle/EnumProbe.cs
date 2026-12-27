using DBreeze;
using DBreeze.Exceptions;
using DBreeze.DataTypes;
using DBreeze.Utils;
using System.Buffers.Binary;
using System.Text;
using C=DBreeze.DataTypes.DataTypesConvertor;

static class EnumProbe {
    [Flags] enum Ei8:sbyte { One=1,Two=2 }
    [Flags] enum Eu8:byte { One=1,Two=2 }
    [Flags] enum Ei16:short { One=1,Two=2 }
    [Flags] enum Eu16:ushort { One=1,Two=2 }
    [Flags] enum Ei32:int { One=1,Two=2 }
    [Flags] enum Eu32:uint { One=1,Two=2 }
    [Flags] enum Ei64:long { One=1,Two=2 }
    [Flags] enum Eu64:ulong { One=1,Two=2 }
    static void Check(bool ok){
        if(!ok)throw new InvalidDataException("Enum representation differs");
    }
    public static void Fields(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var body=new MemoryStream();
        int count=0;
        void Record<T>(T value,string suffix="") where T:struct,Enum {
            var key=C.ConvertKey(value);
            var data=C.ConvertValue(value);
            Check(key.AsSpan().SequenceEqual(data));
            Check(value.Equals(C.ConvertBack<T>(data)));
            Check(value.Equals(C.ConvertBack<T>([..key,0x55])));
            var json=new DbMJSON<T>(value);
            Check(json.Get.Equals(value));
            var text=Encoding.ASCII.GetBytes(json.SerializedObject+suffix);
            Span<byte> length=stackalloc byte[2];
            BinaryPrimitives.WriteInt16LittleEndian(length,checked((short)(key.Length+text.Length)));
            body.Write(length);
            body.Write(key);
            body.Write(text);
            count++;
        }
        void Flush(string label){
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{body.Length}\n"));
            body.WriteTo(output);
            body.SetLength(0);
            count=0;
        }
        void Builtin<T>(string label) where T:struct,Enum {
            Check(Enum.GetUnderlyingType(typeof(T))==typeof(int));
            foreach(T item in Enum.GetValues<T>()){
                var xml=new DbXML<T>(item);
                var map=new DbMJSON<Dictionary<T,int>>(new(){[item]=1});
                Check(xml.Get.Equals(item)&&map.Get[item]==1);
                Record(item,"|"+xml.SerializedObject+"|"+map.SerializedObject);
            }
            var invalid=(T)Enum.ToObject(typeof(T),-1);
            try{_ = new DbXML<T>(invalid); throw new InvalidDataException("Undefined XML member");}
            catch(InvalidOperationException){}
            Check("-0".DeserializeMJSON<T>().Equals(default(T)));
            foreach(string bad in new[]{"-0.0","-0e0","-00","\"0\"","null","2147483648"}){
                try{_ = bad.DeserializeMJSON<T>();throw new InvalidDataException("Invalid MJSON enum");}
                catch(DBreezeException){}
            }
            Flush(label);
        }
        Builtin<DBreezeConfiguration.eStorage>("StorageMode");
        Builtin<eTransactionTablesLockTypes>("LockMode");
        Builtin<DBreezeException.eDBreezeExceptions>("DBreezeErrorCode");
        Builtin<Compression.eCompressionMethod>("Compression");
        Builtin<Biser.JsonSettings.DateTimeStyle>("DateTimeStyle");
        Builtin<Biser.JsonSettings.JsonStringStyle>("JsonStringStyle");
        Builtin<DBreeze.HNSW.eTurboQuantMode>("TurboQuantMode");
        Builtin<DBreeze.Transactions.Transaction.VectorTableParameters<float>.eNeighbourSelectionHeuristic>("NeighbourSelection");
        void Block<T>(string name,int width) where T:struct,Enum {
            T Make(ulong bits)=>(T)Enum.ToObject(typeof(T),bits);
            Check(C.ConvertBack<T>(null).Equals(default(T)));
            Check(C.ConvertBack<T?>(null)==null&&C.ConvertKey<T?>(null)==null&&C.ConvertValue<T?>(null)==null);
            foreach(var value in new[]{Make(0),Make(1),Make(3),Make(ulong.MaxValue)}){
                Check(C.ConvertKey<T?>(value).SequenceEqual(C.ConvertKey(value)));
                Check(C.ConvertValue<T?>(value).SequenceEqual(C.ConvertValue(value)));
                Check(value.Equals(C.ConvertBack<T?>(C.ConvertValue(value))));
                Check(BytesProcessing.ToBytes(new object[]{(T?)value}).AsSpan().SequenceEqual(C.ConvertKey(value)));
            }
            if(width<=2){
                for(ulong n=0;n<(1UL<<(8*width));n++)Record(Make(n));
            }else{
                ulong mask=1UL<<(8*width-1),state=17;
                for(ulong i=0;i<8;i++){
                    Record(Make(i));
                    Record(Make(~i));
                    Record(Make(mask+i));
                    Record(Make(mask-1-i));
                }
                for(int i=0;i<8192;i++){
                    state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
                    Record(Make(state));
                }
            }
            Flush(name);
        }
        Block<Ei8>("i8",1);
        Block<Eu8>("u8",1);
        Block<Ei16>("i16",2);
        Block<Eu16>("u16",2);
        Block<Ei32>("i32",4);
        Block<Eu32>("u32",4);
        Block<Ei64>("i64",8);
        Block<Eu64>("u64",8);
    }

    public static void Disk(string op,string path){
        using var db=new DBreezeEngine(path);
        using var tx=db.GetTransaction();
        string[] names=["i8","u8","i16","u16","i32","u32","i64","u64","serializers"];
        if(op!="read")tx.SynchronizeTables(names);
        void Table<T>(string name,int width) where T:struct,Enum{
            T Make(ulong bits)=>(T)Enum.ToObject(typeof(T),bits);
            ulong sign=1UL<<(width*8-1);
            ulong[] numbers=[0,1,2,3,4,42,sign-1,sign,sign+1,ulong.MaxValue-1,ulong.MaxValue];
            if(op=="create"||op=="edit"){
                for(int i=0;i<numbers.Length;i++){
                    T key=Make(numbers[i]);
                    if(op=="create"){
                        if((i&1)==0)tx.Insert(name,key,Make(~numbers[i]));
                        else tx.Insert<T?,T?>(name,key,Make(~numbers[i]));
                    }
                    else if(i%3==0)tx.RemoveKey<T?>(name,key);
                    else if(i%3==1)tx.Insert<T?,T?>(name,key,Make(numbers[i]+5));
                }
            }
        }
        void Wrap<T>(int key,Func<T> build,bool write){
            if(write){
                tx.Insert("serializers",key,build());
                return;
            }
            var row=tx.Select<int,T>("serializers",key);
            Check(row.Exists);
            T stored=row.Value;
            object decoded=typeof(T).GetProperty("Get").GetValue(stored);
            Check(decoded!=null);
            Console.WriteLine($"wrapper {key} {Convert.ToHexString(C.ConvertValue(stored))} {Convert.ToHexString(C.ConvertValue((T)Activator.CreateInstance(typeof(T),new[]{decoded})))}");
        }
        void Wrappers(bool write){
            bool edit=op=="edit";
            void For<T>(int id) where T:struct,Enum{
                T[] members=Enum.GetValues<T>();
                if(edit)Array.Reverse(members);
                T unknown=(T)Enum.ToObject(typeof(T),edit?123:-1);
                Wrap(id*10,()=>new DbXML<T[]>(members),write);
                Wrap(id*10+1,()=>new DbXML<T?[]>([members[0],null,members[^1]]),write);
                Wrap(id*10+2,()=>new DbMJSON<T?[]>([null,members[0],unknown,members[^1]]),write);
                Wrap(id*10+3,()=>new DbMJSON<Dictionary<T,T>>(new(){[unknown]=members[0]}),write);
                Wrap(id*10+4,()=>new DbMJSON<Dictionary<T,T>>(new(){[members[^1]]=unknown}),write);
            }
            For<DBreezeConfiguration.eStorage>(0);
            For<eTransactionTablesLockTypes>(1);
            For<DBreezeException.eDBreezeExceptions>(2);
            For<Compression.eCompressionMethod>(3);
            For<Biser.JsonSettings.DateTimeStyle>(4);
            For<Biser.JsonSettings.JsonStringStyle>(5);
            For<DBreeze.HNSW.eTurboQuantMode>(6);
            For<DBreeze.Transactions.Transaction.VectorTableParameters<float>.eNeighbourSelectionHeuristic>(7);
            For<DBreeze.Transactions.Transaction.VectorTableParameters<double>.eNeighbourSelectionHeuristic>(8);
        }
        if(op!="read"){
            Wrappers(true);
            Table<Ei8>("i8",1);
            Table<Eu8>("u8",1);
            Table<Ei16>("i16",2);
            Table<Eu16>("u16",2);
            Table<Ei32>("i32",4);
            Table<Eu32>("u32",4);
            Table<Ei64>("i64",8);
            Table<Eu64>("u64",8);
            tx.Commit();
        }
        void Read<T>(string name) where T:struct,Enum{
            foreach(var row in tx.SelectForward<T,T>(name)){
                T key=row.Key,value=row.Value;
                var point=tx.Select<T,T>(name,key);
                Check(point.Exists&&point.Key.Equals(key)&&point.Value.Equals(value));
                var optional=tx.Select<T?,T?>(name,key);
                Check(optional.Exists&&key.Equals(optional.Key)&&value.Equals(optional.Value));
                Console.WriteLine($"{name} {Convert.ToHexString(C.ConvertKey(key))} {Convert.ToHexString(C.ConvertValue(value))}");
            }
        }
        Read<Ei8>("i8");
        Read<Eu8>("u8");
        Read<Ei16>("i16");
        Read<Eu16>("u16");
        Read<Ei32>("i32");
        Read<Eu32>("u32");
        Read<Ei64>("i64");
        Read<Eu64>("u64");
        Wrappers(false);
    }
}
