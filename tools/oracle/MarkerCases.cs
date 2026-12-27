using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Exceptions;
using DBreeze.Utils;
using C=DBreeze.DataTypes.DataTypesConvertor;

// One process per scenario to isolate the public marker and delegate fields.
static class MarkerCases {
    enum Code : int { Seven=7 }

    static string Read(Func<byte[]> read){
        try {
            var bytes=read();
            return bytes==null?"-":Convert.ToHexString(bytes);
        }
        catch(DBreezeException e){return e.GetBaseException().GetType().Name;}
        catch(Exception e) when (e.GetType()==typeof(Exception) &&
            e.Message.StartsWith("DBreeze.Transaction.ObjectGetNewIdentity:",StringComparison.Ordinal)){
            return e.GetType().Name;
        }
        catch(Exception e) when (e is IndexOutOfRangeException or InvalidCastException or
            ArgumentException or NullReferenceException or OverflowException){
            return e.GetType().Name;
        }
    }

    static void Inspect(string mode, string stage){
        void Sample<T>(string name,Type marker,T value){
            string state=marker==null?"null":marker==typeof(T)?"native":"other";
            string Back(byte[] bytes)=>Read(()=>ConvertBackProbe.Raw(C.ConvertBack<T>(bytes)));
            Console.WriteLine($"{mode} {stage} {name} {state} {Read(()=>C.ConvertKey(value))} {Read(()=>C.ConvertValue(value))} {Back(null)} {Back([])} {Back([1,128,0,0,7])} {Back(new byte[16])}");
        }
        Sample<sbyte>("TYPE_SBYTE",C.TYPE_SBYTE,7);
        Sample<sbyte?>("TYPE_SBYTE_NULL",C.TYPE_SBYTE_NULL,7);
        Sample<byte>("TYPE_BYTE",C.TYPE_BYTE,7);
        Sample<byte?>("TYPE_BYTE_NULL",C.TYPE_BYTE_NULL,7);
        Sample<short>("TYPE_SHORT",C.TYPE_SHORT,7);
        Sample<short?>("TYPE_SHORT_NULL",C.TYPE_SHORT_NULL,7);
        Sample<ushort>("TYPE_USHORT",C.TYPE_USHORT,7);
        Sample<ushort?>("TYPE_USHORT_NULL",C.TYPE_USHORT_NULL,7);
        Sample<int>("TYPE_INT",C.TYPE_INT,7);
        Sample<int?>("TYPE_INT_NULL",C.TYPE_INT_NULL,7);
        Sample<uint>("TYPE_UINT",C.TYPE_UINT,7);
        Sample<uint?>("TYPE_UINT_NULL",C.TYPE_UINT_NULL,7);
        Sample<long>("TYPE_LONG",C.TYPE_LONG,7);
        Sample<long?>("TYPE_LONG_NULL",C.TYPE_LONG_NULL,7);
        Sample<ulong>("TYPE_ULONG",C.TYPE_ULONG,7);
        Sample<ulong?>("TYPE_ULONG_NULL",C.TYPE_ULONG_NULL,7);
        Sample<bool>("TYPE_BOOL",C.TYPE_BOOL,true);
        Sample<bool?>("TYPE_BOOL_NULL",C.TYPE_BOOL_NULL,true);
        Sample<char>("TYPE_CHAR",C.TYPE_CHAR,'A');
        Sample<char?>("TYPE_CHAR_NULL",C.TYPE_CHAR_NULL,'A');
        Sample<DateTime>("TYPE_DATETIME",C.TYPE_DATETIME,new DateTime(7));
        Sample<DateTime?>("TYPE_DATETIME_NULL",C.TYPE_DATETIME_NULL,new DateTime(7));
        Sample<decimal>("TYPE_DECIMAL",C.TYPE_DECIMAL,7m);
        Sample<decimal?>("TYPE_DECIMAL_NULL",C.TYPE_DECIMAL_NULL,7m);
        Sample<float>("TYPE_FLOAT",C.TYPE_FLOAT,7);
        Sample<float?>("TYPE_FLOAT_NULL",C.TYPE_FLOAT_NULL,7);
        Sample<double>("TYPE_DOUBLE",C.TYPE_DOUBLE,7);
        Sample<double?>("TYPE_DOUBLE_NULL",C.TYPE_DOUBLE_NULL,7);
        Sample<Guid>("TYPE_GUID",C.TYPE_GUID,Guid.Empty);
        Sample<string>("TYPE_STRING",C.TYPE_STRING,"A");
        Sample<byte[]>("TYPE_BYTE_ARRAY",C.TYPE_BYTE_ARRAY,[7]);
        Sample<DbAscii>("TYPE_DB_ASCII",C.TYPE_DB_ASCII,new DbAscii("A"));
        Sample<DbUnicode>("TYPE_DB_UNICODE",C.TYPE_DB_UNICODE,new DbUnicode("A"));
        Sample<DbUTF8>("TYPE_DB_UTF8",C.TYPE_DB_UTF8,new DbUTF8("A"));
        Sample<object>("TYPE_OBJECT",C.TYPE_OBJECT,7);
        Console.WriteLine($"{mode} {stage} enum {Read(()=>C.ConvertKey(Code.Seven))} {Read(()=>C.ConvertValue(Code.Seven))} {Read(()=>BitConverter.GetBytes((int)C.ConvertBack<Code>([128,0,0,7])))}");
        Console.WriteLine($"{mode} {stage} null {Read(()=>C.ConvertKey<int?>(null))} {Read(()=>C.ConvertValue<int?>(null))} {Read(()=>C.ConvertValue<object>(null))}");
        CustomSerializator.ByteArraySerializator=_=>[42];
        CustomSerializator.ByteArrayDeSerializator=(b,t)=>7;
        try{
            Console.WriteLine($"{mode} {stage} delegates {Read(()=>C.ConvertValue<object>(7))} {Read(()=>ConvertBackProbe.Raw(C.ConvertBack<object>([1])))} {Read(()=>C.ConvertValue(7))} {Read(()=>ConvertBackProbe.Raw(C.ConvertBack<int>([128,0,0,7])))}");
        }finally{
            CustomSerializator.ByteArraySerializator=null;
            CustomSerializator.ByteArrayDeSerializator=null;
        }
    }

    static void Identities(DBreezeEngine db) {
        void Test<T>(string name, ref Type marker){
            Type saved=marker;
            using(var t=db.GetTransaction()){
                string value=Read(()=>ConvertBackProbe.Raw(t.ObjectGetNewIdentity<T>(name, [0], 0)));
                marker=typeof(byte);
                string failed=Read(()=>ConvertBackProbe.Raw(t.ObjectGetNewIdentity<byte>(name,[1],7)));
                marker=saved;
                Console.WriteLine($"identities {name} results {value} {failed}");
                t.Commit();
            }
            using(var t=db.GetTransaction()){
                string Data(byte key)=>Read(()=>t.Select<byte[],byte[]>(name,[key]).Value);
                Console.WriteLine($"identities {name} stored {Data(0)} {Data(1)}");
            }
        }
        Test<long>("TYPE_LONG",ref C.TYPE_LONG);
        Test<int>("TYPE_INT",ref C.TYPE_INT);
        Test<ulong>("TYPE_ULONG",ref C.TYPE_ULONG);
        Test<uint>("TYPE_UINT",ref C.TYPE_UINT);
        Test<short>("TYPE_SHORT",ref C.TYPE_SHORT);
        Test<ushort>("TYPE_USHORT",ref C.TYPE_USHORT);
        using(var t=db.GetTransaction()){
            C.TYPE_LONG=typeof(int);
            string failed=Read(()=>ConvertBackProbe.Raw(t.ObjectGetNewIdentity<int>("redirect")));
            C.TYPE_LONG=typeof(long);
            t.Commit();
            Console.WriteLine($"identities TYPE_LONG priority {failed} {Read(()=>t.Select<byte[],byte[]>("redirect",[0]).Value)}");
        }
    }

    enum E8 : sbyte { V=-3 }
    enum U8 : byte { V=253 }
    enum E16 : short { V=-3 }
    enum U16 : ushort { V=65533 }
    enum E32 : int { V=-3 }
    enum U32 : uint { V=uint.MaxValue-2 }
    enum E64 : long { V=-3 }
    enum U64 : ulong { V=ulong.MaxValue-2 }

    static void Boxing(){
        foreach(var value in new object[]{E8.V,U8.V,E16.V,U16.V,E32.V,U32.V,E64.V,U64.V}){
            CustomSerializator.Deserializator=(_,_)=>value;
            void Row<T>(string label) where T:struct{
                string Back<S>()=>Read(()=>ConvertBackProbe.Raw(CustomSerializator.DeserializeCustom<S>(null)));
                Console.WriteLine($"boxing {value.GetType().Name} {label} {Back<T>()} {Back<T?>()}");
            }
            Row<sbyte>("i8");Row<byte>("u8");Row<short>("i16");Row<ushort>("u16");
            Row<int>("i32");Row<uint>("u32");Row<long>("i64");Row<ulong>("u64");
            Console.WriteLine($"boxing {value.GetType().Name} enum {Read(()=>BitConverter.GetBytes((int)CustomSerializator.DeserializeCustom<Code>(null)))} {Read(()=>BitConverter.GetBytes((int)CustomSerializator.DeserializeCustom<Code?>(null)))}");
        }
    }

    static void Handlers(){
        static string Show(Func<object> read){
            try{
                var v=read();
                if(v==null)return "-";
                if(v is Code code)v=(int)code;
                var bytes=v is string s ? s.SelectMany(c=>BitConverter.GetBytes(c)).ToArray():ConvertBackProbe.Raw(v);
                return "+"+Convert.ToHexString(bytes);
            }catch(DBreezeException e){return "db/"+(e.InnerException?.GetType().Name??"-");}
            catch(Exception e){return e.GetType().Name;}
        }
        int writes=0,reads=0;
        string Kind(object v)=>v switch {
            null=>"-",int=>"i",Code=>"c",Guid=>"g",string=>"s",byte[]=>"b",_=>"o"
        };
        for(int phase=0;phase<3;phase++){
            if(phase==1){using var db=new DBreezeEngine(MemoryIsolation.Configuration());}
            if(phase==2)C.TYPE_OBJECT=typeof(Guid?);
            for(int mode=0;mode<8;mode++){
                writes=reads=0;
                string Encode(object v){
                    writes++;
                    return mode switch {1=>null,2=>"",3=>throw new FormatException(),4=>"\ud800\0🐝\udfff",_=>Kind(v)+mode};
                }
                object Decode(string s,Type t){
                    reads++;
                    return mode switch {1=>null,2=>s?.Length??-1,3=>throw new FormatException(),4=>"ꙮ"+s,
                        5=>Code.Seven,6=>Guid.Empty,
                        _=>t==typeof(string)?s:t==typeof(Code?)||t==typeof(Code)?Code.Seven:
                            t==typeof(Guid?)?Guid.Empty:t==typeof(byte[])?new byte[]{7}:42};
                }
                CustomSerializator.Serializator=mode==0?null:Encode;
                CustomSerializator.Deserializator=mode==0?null:Decode;
                CustomSerializator.ByteArraySerializator=mode==0?null:v=>{
                    string s=Encode(v);
                    return s==null?null:System.Text.Encoding.UTF8.GetBytes(s);
                };
                CustomSerializator.ByteArrayDeSerializator=mode==0?null:(b,t)=>Decode(Convert.ToHexString(b),t);
                string name=$"handlers {phase} {mode}";
                Console.WriteLine($"{name} fields {CustomSerializator.Serializator!=null} {CustomSerializator.Deserializator!=null} {CustomSerializator.ByteArraySerializator!=null} {CustomSerializator.ByteArrayDeSerializator!=null}");
                void Sample<T>(string label,T value){
                    Console.WriteLine($"{name} {label} encode {Show(()=>CustomSerializator.SerializeCustom(value))} {Show(()=>C.ConvertKey(value))} {Show(()=>C.ConvertValue(value))} {writes}");
                    foreach(var text in new string[]{null,"","Я🐝","\ud87f"})
                        Console.WriteLine($"{name} {label} decode {Show(()=>CustomSerializator.DeserializeCustom<T>(text))} {reads}");
                    foreach(var bytes in new byte[][]{null,[],[1,128,0,0,7],new byte[16]})
                        Console.WriteLine($"{name} {label} bytes {Show(()=>C.ConvertBack<T>(bytes))} {reads}");
                    DbCustomSerializer<T> Build(int kind){
                        if(kind==0)return new DbCustomSerializer<T>();
                        if(kind==1)return new DbCustomSerializer<T>(value);
                        DbCustomSerializer<T> converted=value;
                        return converted;
                    }
                    for(int kind=0;kind<3;kind++){
                        DbCustomSerializer<T> w=null;
                        var result=Show(()=>{w=Build(kind);return w.SerializedObject;});
                        if(w!=null){
                            result+=" "+Show(()=>C.ConvertKey(w))+" "+Show(()=>C.ConvertValue(w))+" "+Show(()=>w.Get);
                            var saved=CustomSerializator.Deserializator;
                            CustomSerializator.Deserializator=null;
                            result+=" "+Show(()=>w.Get);
                            CustomSerializator.Deserializator=saved;
                        }
                        Console.WriteLine($"{name} {label} wrap {kind} {result} {writes} {reads}");
                    }
                    foreach(var bytes in new byte[][]{null,[],[0,255,194,128],[237,160,128,65]}){
                        var w=C.ConvertBack<DbCustomSerializer<T>>(bytes);
                        var result=w==null?"null":Show(()=>w.SerializedObject)+" "+Show(()=>w.Get)+" "+Show(()=>C.ConvertValue(w));
                        Console.WriteLine($"{name} {label} load {result} {reads}");
                    }
                }
                Sample("i",7);
                Sample<int?>("nullable",7);
                Sample<int?>("absent",null);
                Sample("text","ab");
                Sample<string>("null",null);
                Sample<object>("object",7);
                Sample<byte[]>("array",[42,32]);
                Sample<Guid?>("guid",Guid.Empty);
                Sample("enum",Code.Seven);
                Sample<Code?>("optional",Code.Seven);
                Sample<Code?>("empty",null);
            }
        }
    }

    public static void Run(string mode){
        if(mode=="boxing"){Boxing();return;}
        if(mode=="handlers"){Handlers();return;}
        DBreezeEngine Open()=>new DBreezeEngine(MemoryIsolation.Configuration());
        if(mode=="identities"){
            using var db=Open();
            Identities(db);
            return;
        }
        var markers=typeof(C).GetFields().Where(f=>f.Name.StartsWith("TYPE_",StringComparison.Ordinal)).ToDictionary(f=>f,f=>f.GetValue(null));
        if(markers.Count!=35)throw new InvalidDataException();
        Inspect(mode,"cold");
        switch(mode){
            case "normal":break;
            case "duplicate":C.TYPE_INT=typeof(uint);break;
            case "swap":(C.TYPE_INT,C.TYPE_UINT)=(C.TYPE_UINT,C.TYPE_INT);break;
            case "nullable":(C.TYPE_INT,C.TYPE_INT_NULL)=(C.TYPE_INT_NULL,C.TYPE_INT);break;
            case "custom":C.TYPE_INT=typeof(TimeSpan);C.TYPE_OBJECT=typeof(int);break;
            default:typeof(C).GetField(mode)!.SetValue(null,null);break;
        }
        string Init()=>Read(()=>{using var db=Open();return new byte[]{1};});
        Console.WriteLine($"{mode} init {Init()}");
        Inspect(mode,"opened");
        foreach(var (f,value) in markers)f.SetValue(null,value);
        Console.WriteLine($"{mode} retry {Init()}");
        Inspect(mode,"restored");
        foreach(var f in markers.Keys)f.SetValue(null,null);
        Inspect(mode,"live");
    }
}
