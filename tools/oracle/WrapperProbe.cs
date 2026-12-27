using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;
using DBreeze.Utils;
using System.Text;
using System.Buffers.Binary;

[System.Xml.Serialization.XmlRoot("Order")]
public sealed class WireOrder {
    [System.Xml.Serialization.XmlAttribute("id")]
    public int Id {get;set;}
    public string CustomerName {get;set;}
    public DateTime OrderDate {get;set;}
    [System.Xml.Serialization.XmlArrayItem("Item")]
    public List<WireItem> Items {get;set;}=new();
}
public sealed class WireItem {
    [System.Xml.Serialization.XmlAttribute("sku")]
    public string Sku {get;set;}
    public string ProductName {get;set;}
    public int Quantity {get;set;}
    public decimal Price {get;set;}
}

static class WrapperProbe {
    record Stamp(int Id);
    static string Hex(byte[] data)=>data==null?"null":Convert.ToHexString(data);
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Wrapper round trip failed");
    }
    static void Pair<T>(Transaction tx, int id,T input){
        tx.Insert<int,DbMJSON<T>>("wrapped",id,input);
        tx.Insert<int,DbXML<T>>("wrapped",id+100,input);
    }
    static void Verify<T>(Transaction tx,int id){
        var json=tx.Select<int,DbMJSON<T>>("wrapped",id).Value;
        var xml=tx.Select<int,DbXML<T>>("wrapped",id+100).Value;
        Check(new DbMJSON<T>(json.Get).SerializedObject==json.SerializedObject);
        Check(new DbXML<T>(xml.Get).SerializedObject==xml.SerializedObject);
    }
    static void Observations(Transaction t,bool create){
        const int space=74, day=75, clock=76, jsonDay=77, jsonClock=78, words=79;
        var date=new DateOnly(2020,2,29);
        var time=TimeOnly.MaxValue;
        if(create){
            t.Insert("wrapped",space,new DbXML<string>(" \t\r\n"));
            t.Insert("wrapped",day,new DbXML<DateOnly>(date));
            t.Insert("wrapped",clock,new DbXML<TimeOnly>(time));
            t.Insert("wrapped",jsonDay,new DbMJSON<DateOnly>(date));
            t.Insert("wrapped",jsonClock,new DbMJSON<TimeOnly>(time));
            t.Insert("wrapped",words,new DbXML<string[]>([" "," \tx \t","\u00A0",null]));
        }else{
            Check(t.Select<int,DbXML<string>>("wrapped",space).Value.Get==" \t\r\n");
            Check(t.Select<int,DbXML<DateOnly>>("wrapped",day).Value.Get==date);
            Check(t.Select<int,DbXML<TimeOnly>>("wrapped",clock).Value.Get==time);
            Check(t.Select<int,DbMJSON<DateOnly>>("wrapped",jsonDay).Value.Get==date);
            Check(t.Select<int,DbMJSON<TimeOnly>>("wrapped",jsonClock).Value.Get==time);
            Check(t.Select<int,DbXML<string[]>>("wrapped",words).Value.Get.SequenceEqual(new string[]{" "," \tx \t","\u00A0",null}));
        }
    }
    static void Special<T>(Transaction t,int id){
        var x=t.Select<int,DbXML<T>>("wrapped",id).Value;
        Check(new DbXML<T>(x.Get).SerializedObject==x.SerializedObject);
    }
    static void NonFinite(){
        foreach(var value in new object[]{
            new{Items=new List<float?>{null,float.NaN}},
            new Dictionary<string,double[]>{{"x",[double.PositiveInfinity]}},
            new double?[][]{null,[1,null,double.NegativeInfinity]}}){
            try{
                JsonSerializator.SerializeMJSON(value);
                throw new InvalidDataException("MJSON accepted a non-finite number");
            }catch(DBreeze.Exceptions.DBreezeException e){Check(e.InnerException is ArgumentException);}
        }
    }
    static void Direct(){
        NonFinite();
        // Writing and reading differ at the last allowed array.
        foreach(object leaf in new object[]{1,"x",null,Array.Empty<object>()}){
            object nested=leaf;
            var raw=JsonSerializator.SerializeMJSON(leaf);
            for(int i=1;i<=65;i++){
                nested=new object[]{nested};
                raw="["+raw+"]";
                if(i<63)continue;
                bool wrote=false,read=false;
                try{wrote=JsonSerializator.SerializeMJSON(nested)==raw;}
                catch(DBreeze.Exceptions.DBreezeException e){Check(e.InnerException is System.Text.Json.JsonException);}
                try{read=JsonSerializator.DeserializeMJSON<object>(raw)!=null;}
                catch(DBreeze.Exceptions.DBreezeException e){Check(e.InnerException is System.Text.Json.JsonException);}
                Check(wrote==(i<64));
                Check(read==(i+(leaf is object[]?1:0)<=64));
            }
        }
        foreach(byte[] b in new byte[][]{null,[],[0],[255],[0,216,1],[0,216,0,220],
                   [0xf0,0x9f,0x90,0x9d],[0xf0,0x9f,0x90],[0xed,0xa0,0x80],[0xc1,0x81]}){
            var a=new DbAscii(b);
            var u=new DbUTF8(b);
            var w=new DbUnicode(b);
            Check(a.Get==StringProcessing.Ascii_GetString(b) && a.ToString()==a.Get);
            Check(u.Get==StringProcessing.UTF8_GetString(b) && u.ToString()==u.Get);
            Check(DataTypesConvertor.ConvertBack<string>(b)==u.Get);
            Check(w.Get==StringProcessing.Unicode_GetString(b) && w.ToString()==w.Get);
            Console.WriteLine($"text {Hex(a.GetBytes())} {Hex(u.GetBytes())} {Hex(w.GetBytes())}");
            a.Get=u.Get=w.Get="Å🐝";
            Check(a.ToString()==u.ToString() && w.ToString()==u.Get && Hex(a.GetBytes())=="3F3F3F");
        }
        foreach(var id in new[]{int.MinValue,0,int.MaxValue}){
            var stamp=new Stamp(id);
            var wrapper=new DbCustomSerializer<Stamp>(stamp);
            var text=CustomSerializator.SerializeCustom(stamp);
            Check(wrapper.SerializedObject==text && CustomSerializator.DeserializeCustom<Stamp>(text)==stamp);
            Console.WriteLine($"custom {text}");
        }
        foreach(string value in new[]{null,"","Ж🐝","<+\\\r\n"}){
            var wire=JsonSerializator.SerializeMJSON(value);
            Check(JsonSerializator.DeserializeMJSON<string>(wire)==value);
            Console.WriteLine($"json {wire}");
        }
        foreach(var invalid in new[]{"","[]","[1,2,3]","null true","\"%%%\"","1"}){
            try{
                JsonSerializator.DeserializeMJSON<byte[]>(invalid);
                throw new InvalidDataException("Invalid MJSON byte array accepted");
            }catch(DBreeze.Exceptions.DBreezeException e){Check(e.Message=="Microsoft JSON deserialization error!");}
        }
        try{
            CustomSerializator.DeserializeCustom<Stamp>("id=bad");
            throw new InvalidDataException("Invalid custom value accepted");
        }catch(DBreeze.Exceptions.DBreezeException e){Check(e.InnerException is FormatException);}
    }
    // C# emits callvirt System.Object.ToString for the three wrappers.
    // Confirm the override identity and invoke both paths on the same value.
    static void Dispatch<T>(Func<byte[],T> make,Func<T,string> read,Action<T,string> set) where T:class {
        var method=typeof(T).GetMethod(nameof(ToString),Type.EmptyTypes);
        Check(method!=null && method.DeclaringType==typeof(T) && method.IsVirtual &&
              method.GetBaseDefinition().DeclaringType==typeof(object) && method.ReturnType==typeof(string));
        var lines=new StringBuilder();
        void Emit(T value){
            object instance=value;
            var text=instance.ToString();
            Check(text==read(value) && text==(string)method.Invoke(value,null));
            lines.Append(text==null?"null":Convert.ToHexString(Encoding.UTF8.GetBytes(text))).Append('\n');
        }
        Emit(make(null));
        Emit(make([]));
        for(int i=0;i<256;i++)Emit(make([(byte)i]));
        for(int i=0;i<65536;i++)Emit(make([(byte)(i>>8),(byte)i]));
        var mutable=make([]);
        foreach(string value in new[]{null,"","\0","Å🐝","Ж<>+\r\n"}){
            set(mutable,value);
            Emit(mutable);
        }
        Console.Write("@"+typeof(T).FullName+"\n");
        Console.Write(lines.ToString());
    }
    static void ClrRows(DBreezeEngine db,string mode){
        const string values="clr-values";
        string[] input={null,"","\0","AЖ🐝","\ud800","\udc00","\ufffd","\ud801\udfff","a\ud800b",
            "\udfff\udc00\ud800","\ufeff\0Z","abcd"};
        char[] units={'\0','A','Ж','\u0080','\u07ff','\u0800','\ud800','\udbff','\udc00','\udfff','\ufffd','\uffff'};
        if(mode!="clr-read"){
            using var tx=db.GetTransaction();
            tx.SynchronizeTables(values,"chars","ascii","utf8","utf16","string");
            bool edit=mode=="clr-edit";
            for(int i=0;i<input.Length;i++){
                if(edit && i%3==2)continue;
                string s=input[edit?input.Length-1-i:i];
                tx.Insert(values,10*i,new DbAscii(s));
                tx.Insert(values,10*i+1,new DbUTF8(s));
                tx.Insert(values,10*i+2,new DbUnicode(s));
                tx.Insert(values,10*i+3,s);
                char unit=units[edit?input.Length-1-i:i];
                tx.Insert(values,10*i+4,unit);
                tx.Insert<int,char?>(values,10*i+5,s==null?null:unit);
                tx.Insert("chars",unit,i);
                if(!string.IsNullOrEmpty(s)){
                    tx.Insert("ascii",new DbAscii(s),i);
                    tx.Insert("utf8",new DbUTF8(s),i);
                    tx.Insert("utf16",new DbUnicode(s),i);
                    tx.Insert("string",s,i);
                }
            }
            tx.Commit();
        }
        using var r=db.GetTransaction();
        static string Units(string s)=>s==null?"null":"["+string.Concat(s.Select(c=>((int)c).ToString("X4")))+"]";
        foreach(var row in r.SelectForward<int,byte[]>(values)){
            int key=row.Key;
            string text=(key%10) switch{
                0=>r.Select<int,DbAscii>(values,key).Value?.Get,
                1=>r.Select<int,DbUTF8>(values,key).Value?.Get,
                2=>r.Select<int,DbUnicode>(values,key).Value?.Get,
                3=>r.Select<int,string>(values,key).Value,
                4=>r.Select<int,char>(values,key).Value.ToString(),
                _=>r.Select<int,char?>(values,key).Value?.ToString(),
            };
            Console.WriteLine($"record {key} {Hex(row.Value)} {Units(text)}");
        }
        void Keys<T>(string table,Func<T,string> read){
            foreach(var row in r.SelectForward<T,int>(table)){
                var typed=r.Select<T,int>(table,row.Key);
                Check(typed.Exists && typed.Value==row.Value);
                Console.WriteLine($"key {table} {Units(read(row.Key))} {row.Value}");
            }
        }
        Keys<char>("chars",u=>u.ToString());
        Keys<DbAscii>("ascii",x=>x.Get);
        Keys<DbUTF8>("utf8",x=>x.Get);
        Keys<DbUnicode>("utf16",x=>x.Get);
        Keys<string>("string",x=>x);
    }
#if DBREEZE_144
    // XmlAppointment is the original 1.144 test model, including its initializer,
    // ignored fields, ShouldSerialize, Specified and custom XML element names.
    static void Calendar(string phase,string path) {
        if (phase == "inputs") {
            foreach (string value in new[] {"", " \t", "0001-01-01", "2020-02-29", "1900-02-29", " 2020-02-29 ",
                "23:59:59", "23:59:59.1", "23:59:59.9999999", "24:00:00.0000000", "00:00:00.0000001", "00:00:00.00000000"}) {
                void Read<T>(string name) {
                    try {
                        var xml = Encoding.UTF8.GetBytes($"<{name}>{value}</{name}>");
                        var parsed = DataTypesConvertor.ConvertBack<DbXML<T>>(xml).Get;
                        Console.WriteLine(new DbXML<T>(parsed).SerializedObject);
                    }
                    catch (InvalidOperationException) { Console.WriteLine("invalid"); }
                }
                Read<DateOnly>("DateOnly");
                Read<TimeOnly>("TimeOnly");
            }
            return;
        }
        using var db = new DBreezeEngine(path);
        using var t = db.GetTransaction();
        const string table = "appointments";
        var leap = new DateOnly(2020,2,29);
        if (phase == "seed") {
            t.Insert(table, 1, new DbXML<XmlAppointment>(new XmlAppointment {
                Id = 71, Day = leap, Clock = new TimeOnly(1), Title = " \t\r\n",
                Days = [leap, null, DateOnly.MaxValue], Skip = leap, Other = 42
            }));
            t.Insert(table, 2, "<appointment id=\"2\" />");
            t.Insert(table, 3, "<appointment id=\"3\"><day /><Clock /></appointment>");
            t.Insert(table, 4, new DbXML<List<TimeOnly?>>(new() { TimeOnly.MinValue, null, TimeOnly.MaxValue }));
            t.Insert(table, 5, new DbXML<DateOnly?[]>([null, leap, DateOnly.MinValue]));
            t.Commit();
        }
        var item = t.Select<int,DbXML<XmlAppointment>>(table, 1).Value.Get;
        bool done = phase == "check";
        Check(item.Id == 71 && item.Day == leap && item.Other == 41 && item.Title == " \t\r\n");
        Check(item.Clock == (done ? null : new TimeOnly(1)) && item.SkipSpecified == done);
        Check(item.Skip == (done ? leap : XmlAppointment.Initial));
        Check(item.Days.SequenceEqual(new DateOnly?[] { leap, null, DateOnly.MaxValue }));
        Check(t.Select<int,DbXML<XmlAppointment>>(table, 2).Value.Get.Day == XmlAppointment.Initial);
        var old = t.Select<int,DbXML<XmlAppointment>>(table, 3).Value.Get;
        Check(old.Day == DateOnly.MinValue && old.Clock == TimeOnly.MinValue);
        Check(t.Select<int,DbXML<TimeOnly?[]>>(table, 4).Value.Get.SequenceEqual(new TimeOnly?[] { TimeOnly.MinValue, null, TimeOnly.MaxValue }));
        Check(t.Select<int,DbXML<List<DateOnly?>>>(table, 5).Value.Get.SequenceEqual(new DateOnly?[] { null, leap, DateOnly.MinValue }));
        if (phase == "edit") {
            item.Clock = null;
            item.Skip = leap;
            item.SkipSpecified = true;
            t.Insert(table, 1, new DbXML<XmlAppointment>(item));
            t.Commit();
        }
        for (int id = 1; id <= 5; id++)
            Console.WriteLine(Hex(t.Select<int,byte[]>(table, id).Value));
    }
#endif
    public static void Run(string mode,string path){
#if DBREEZE_144
        if (mode.StartsWith("calendar-")) {
            Calendar(mode[9..], path);
            return;
        }
#endif
        if(mode.StartsWith("clr-",StringComparison.Ordinal)){
            using var db=new DBreezeEngine(path);
            ClrRows(db,mode);
            return;
        }
        if(mode=="dispatch"){
            Dispatch(b=>new DbAscii(b),v=>v.Get,(v,s)=>v.Get=s);
            Dispatch(b=>new DbUTF8(b),v=>v.Get,(v,s)=>v.Get=s);
            Dispatch(b=>new DbUnicode(b),v=>v.Get,(v,s)=>v.Get=s);
            return;
        }
        // 1.144 registers built-in codecs on first type access, before opening a database.
        CustomSerializator.ByteArrayDeSerializator=(b,t)=>t==typeof(string)?"via-delegate":throw new InvalidDataException();
        Check(DataTypesConvertor.ConvertBack<string>([65])=="A");
        CustomSerializator.Serializator=o=>"id="+((Stamp)o).Id;
        CustomSerializator.Deserializator=(s,t)=>new Stamp(int.Parse(s.AsSpan(3)));
        CustomSerializator.ByteArraySerializator=o=>BitConverter.GetBytes(((Stamp)o).Id);
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        Check(DataTypesConvertor.ConvertBack<string>([65])=="A");
        CustomSerializator.ByteArrayDeSerializator=(b,t)=>new Stamp(BinaryPrimitives.ReadInt32LittleEndian(b));
        Direct();
        if(mode=="create" || mode=="extend"){
            using var t=e.GetTransaction();
            if(mode=="create"){
                Pair(t,1,"<> \r\n & +=' \" \u0060 / Ж 🐝\t");
                Pair(t,2,"");
                Pair(t,3,-42);
                Pair(t,4,1.25E21d);
                Pair(t,5,-1.02E-7f);
                Pair(t,6,true);
                Pair(t,7,new List<string>{"hello","","Привет<42>",null,"A\r\nx"});
                Pair(t,8,new List<int>{-1,2});
                Pair(t,9,new List<string>());
                Pair(t,10,new byte[]{251,252,253});
                Pair(t,11,new List<float>{1.2f,1e9f,-1e-8f,-0.0f});
                Pair(t,12,new List<double>{1.2,1e17,-1e-8,-0.0});
                t.Insert<int,DbMJSON<string>>("wrapped",13,new string(Enumerable.Range(0,128).Select(x=>(char)x).ToArray()));
                t.Insert<int,DbCustomSerializer<Stamp>>("wrapped",14,new Stamp(-23));
                t.Insert<int,Stamp>("wrapped",15,new Stamp(-250));
                t.Insert("wrapped",16,new DbMJSON<string>());
                t.Insert("wrapped",17,new DbXML<string>());
                t.Insert("wrapped",18,new DbCustomSerializer<Stamp>());
                t.Insert<int,DbAscii>("wrapped",19,"AЯ🐝");
                t.Insert<int,DbUTF8>("wrapped",20,"AЯ🐝");
                t.Insert<int,DbUnicode>("wrapped",21,"AЯ🐝");
                t.Insert("wrapped",43,new DbMJSON<byte[]>(null));
                t.Insert("wrapped",44,new DbMJSON<byte[]>([]));
                t.Insert("wrapped",45,new DbMJSON<byte[]>([251,252,253]));
                var guid=Guid.Parse("00010203-0405-0607-0809-0a0b0c0d0e0f");
                Pair(t,46,guid);
                Pair(t,47,-12.3400m);
                Pair(t,48,DateTime.MinValue);
                Pair(t,49,'Ж');
                Pair(t,50,TimeSpan.MinValue);
                Pair(t,51,new DateTimeOffset(1970,1,1,0,0,0,TimeSpan.Zero));
                Pair(t,52,DateTime.UnixEpoch);
                Pair(t,53,new Guid?[]{guid,null,Guid.Empty});
                Pair(t,54,new decimal?[]{decimal.MinValue,null,0.00000m,0.0000000000000000000000000001m,decimal.MaxValue});
                Pair(t,55,new DateTime?[]{DateTime.UnixEpoch.AddTicks(1),null,DateTime.MaxValue, DateTime.MinValue});
                Pair(t,56,new TimeSpan?[]{TimeSpan.MinValue,TimeSpan.Zero,null,TimeSpan.FromDays(-1),TimeSpan.FromMinutes(1),TimeSpan.FromTicks(1234000),TimeSpan.MaxValue});
                Pair(t,57,new DateTimeOffset?[]{new DateTimeOffset(1970,1,1,0,0,0,TimeSpan.FromMinutes(-210)),null,DateTimeOffset.MinValue,DateTimeOffset.MaxValue});
                Pair(t,58,new byte[][]{null,[],[251,252,253],[255]});
                Pair(t,59,new char?[]{'+',null,'A','Ж','\0','\uffff'});
                Pair(t,60,new bool?[]{true,null,false});
                Pair(t,61,(int?)42);
                Pair(t,62,new sbyte?[]{sbyte.MinValue,null,0,sbyte.MaxValue});
                Pair(t,63,new byte?[]{byte.MinValue,null,0,byte.MaxValue});
                Pair(t,64,new short?[]{short.MinValue,null,0,short.MaxValue});
                Pair(t,65,new ushort?[]{ushort.MinValue,null,0,ushort.MaxValue});
                Pair(t,66,new int?[]{int.MinValue,null,0,int.MaxValue});
                Pair(t,67,new uint?[]{uint.MinValue,null,0,uint.MaxValue});
                Pair(t,68,new long?[]{long.MinValue,null,0,long.MaxValue});
                Pair(t,69,new ulong?[]{ulong.MinValue,null,0,ulong.MaxValue});
                Pair(t,70,new float?[]{float.MinValue,null,0,float.MaxValue});
                Pair(t,71,new double?[]{double.MinValue,null,0,double.MaxValue});
                t.Insert("wrapped",172,new DbXML<double?[]>([double.NegativeInfinity,null,double.NaN,double.PositiveInfinity]));
                t.Insert("wrapped",173,new DbXML<float?[]>([float.NaN,null,float.NegativeInfinity,float.PositiveInfinity]));
                Observations(t,true);
                int key=22;
                foreach(var b in new byte[][]{[255],[0,216,1],[0,216],[0,220],[0,216,0,216],[255,254,1],[0,0]}){
                    t.Insert("wrapped",key++,new DbUTF8(b));
                    t.Insert("wrapped",key++,new DbAscii(b));
                    t.Insert("wrapped",key++,new DbUnicode(b));
                }
            }else{
                Pair(t,46,Guid.Empty);
                Pair(t,47,decimal.MaxValue);
                Pair(t,48,DateTime.MaxValue);
                Pair(t,49,'+');
                Pair(t,50,TimeSpan.MaxValue);
                Pair(t,51,new DateTimeOffset(1970,1,1,0,0,0,TimeSpan.FromMinutes(330)).AddTicks(123400));
                Pair(t,52,DateTime.UnixEpoch.AddTicks(100));
                Pair(t,54,new decimal?[]{null,1.000m});
                Pair(t,58,new byte[][]{[],[0],null});
                Pair(t,1,"updated\r\n🐝");
                Pair(t,8,new List<int>{int.MinValue,0,int.MaxValue});
                t.Insert("wrapped",43,new DbMJSON<byte[]>([0]));
                t.Insert("wrapped",45,new DbMJSON<byte[]>(null));
                t.Insert<int,DbCustomSerializer<Stamp>>("wrapped",14,new Stamp(55));
                t.Insert<int,Stamp>("wrapped",15,new Stamp(2147483647));
            }
            var order=new WireOrder{
                Id=mode=="create"?17:-42, CustomerName="Żółw <🐝>", OrderDate=DateTime.UnixEpoch.AddTicks(100)
            };
            if(mode=="create"){
                order.Items.Add(new WireItem{Sku="x\r\n\t\"'&<>Ж",ProductName="A&B",Quantity=1,Price=23.40m});
                order.Items.Add(new WireItem{Sku="",ProductName="",Quantity=5,Price=decimal.MaxValue});
            }
            t.Insert("wrapped",180,new DbXML<WireOrder>(order));
            t.Commit();
        }
        using var tx=e.GetTransaction();
        Verify<string>(tx,1);Verify<string>(tx,2);Verify<int>(tx,3);Verify<double>(tx,4);
        Verify<float>(tx,5);Verify<bool>(tx,6);Verify<List<string>>(tx,7);Verify<List<int>>(tx,8);
        Verify<List<string>>(tx,9);Verify<byte[]>(tx,10);Verify<List<float>>(tx,11);Verify<List<double>>(tx,12);
        Verify<Guid>(tx,46);
        Verify<decimal>(tx,47);
        Verify<DateTime>(tx,48);
        Verify<char>(tx,49);
        Verify<TimeSpan>(tx,50);
        Verify<DateTimeOffset>(tx,51);
        Verify<DateTime>(tx,52);
        Verify<Guid?[]>(tx,53);
        Verify<decimal?[]>(tx,54);
        Verify<DateTime?[]>(tx,55);
        Verify<TimeSpan?[]>(tx,56);
        Verify<DateTimeOffset?[]>(tx,57);
        Verify<byte[][]>(tx,58);
        Verify<char?[]>(tx,59);
        Verify<bool?[]>(tx,60);
        Verify<int?>(tx,61);
        Verify<sbyte?[]>(tx,62);
        Verify<byte?[]>(tx,63);
        Verify<short?[]>(tx,64);
        Verify<ushort?[]>(tx,65);
        Verify<int?[]>(tx,66);
        Verify<uint?[]>(tx,67);
        Verify<long?[]>(tx,68);
        Verify<ulong?[]>(tx,69);
        Verify<float?[]>(tx,70);
        Verify<double?[]>(tx,71);
        Special<double?[]>(tx,172);
        Special<float?[]>(tx,173);
        Observations(tx,false);
        Special<WireOrder>(tx,180);
        var custom=tx.Select<int,DbCustomSerializer<Stamp>>("wrapped",14).Value.Get;
        foreach(int id in new[]{43,44,45}){
            var m=tx.Select<int,DbMJSON<byte[]>>("wrapped",id).Value;
            Check(JsonSerializator.SerializeMJSON(m.Get)==m.SerializedObject);
        }
        var binary=tx.Select<int,Stamp>("wrapped",15).Value;
        Check(tx.Select<int,DbMJSON<string>>("wrapped",16).Value.Get==null);
        Check(tx.Select<int,DbXML<string>>("wrapped",17).Value.Get==null);
        Check(tx.Select<int,DbCustomSerializer<Stamp>>("wrapped",18).Value.Get==null);
        foreach(var row in tx.SelectForward<int,byte[]>("wrapped"))Console.WriteLine($"{row.Key} {Hex(row.Value)}");
        Console.WriteLine($"stamp {custom.Id} {binary.Id}");
    }
}
