using DBreeze.Utils;
using Style = DBreeze.Utils.Biser.JsonSettings.DateTimeStyle;
using Format = DBreeze.Utils.Biser.JsonSettings.JsonStringStyle;

// The reference assembly emits a non-standard JSON dialect. Use its own
// decoder for compatibility checks, including unescaped control characters.
static class JsonProbe
{
    static readonly Guid Id=new Guid("00112233-4455-6677-8899-aabbccddeeff");
    static readonly DateTime Stamp=new DateTime(638500000001230000L,DateTimeKind.Utc);
    static readonly TimeSpan Span=TimeSpan.FromTicks(-937840005006L);
    const string Text="Москва\t水\n\"α\"\\x🚀";
    sealed class Example:Biser.IJsonEncoder {
        public void BiserJsonEncode(Biser.JsonEncoder e) => e.Add("id",42).Add("name","子");
    }

    static void Check(bool success, string field) {
        if(!success)throw new InvalidDataException(field);
    }
    static Biser.JsonEncoder Write(Biser.JsonSettings settings) {
        var e=new Biser.JsonEncoder(settings);
        e.Add("SByte",sbyte.MinValue).Add("SByte?",(sbyte?)sbyte.MinValue).Add("omit",(sbyte?)null);
        e.Add("Byte",byte.MaxValue).Add("Byte?",(byte?)byte.MaxValue).Add("omit",(byte?)null);
        e.Add("Short",short.MinValue).Add("Short?",(short?)short.MinValue).Add("omit",(short?)null);
        e.Add("UShort",ushort.MaxValue).Add("UShort?",(ushort?)ushort.MaxValue).Add("omit",(ushort?)null);
        e.Add("Int",int.MinValue).Add("Int?",(int?)int.MinValue).Add("omit",(int?)null);
        e.Add("UInt",uint.MaxValue).Add("UInt?",(uint?)uint.MaxValue).Add("omit",(uint?)null);
        e.Add("Long",long.MinValue).Add("Long?",(long?)long.MinValue).Add("omit",(long?)null);
        e.Add("ULong",ulong.MaxValue).Add("ULong?",(ulong?)ulong.MaxValue).Add("omit",(ulong?)null);
        e.Add("Bool",false).Add("Bool?",(bool?)false).Add("omit",(bool?)null);
        e.Add("Char",'界').Add("Char?",(char?)'界').Add("omit",(char?)null);
        e.Add("Float",1.25e-6f).Add("Float?",(float?)1.25e-6f).Add("omit",(float?)null);
        e.Add("Double",-1.25e108).Add("Double?",(double?)-1.25e108).Add("omit",(double?)null);
        e.Add("Decimal",-123.450m).Add("Decimal?",(decimal?)-123.450m).Add("omit",(decimal?)null);
        e.Add("Guid",Id).Add("Guid?",(Guid?)Id).Add("omit",(Guid?)null);
        e.Add("DateTime",Stamp).Add("DateTime?",(DateTime?)Stamp).Add("omit",(DateTime?)null);
        e.Add("min",DateTime.MinValue).Add("omit",(string)null).Add("omit",(byte[])null);
        e.Add("name\"\\key",Text).Add("empty","").Add("span",Span).Add("max",decimal.MaxValue)
         .Add("bytes",new byte[]{0,128,255,1}).Add("emptyBytes",Array.Empty<byte>())
         .Add("skip",new Example()).Add("child",new Example());
        e.Add("list",new int?[]{1,null,-3},x=>e.Add(x));
        e.Add("map",new Dictionary<int,string>{{3,"first"},{-1,null}},x=>e.Add(x));
        e.Add("nested",new Dictionary<string,Action>{
            {"empty",()=>e.Add(new List<Action>())},
            {"child",()=>e.Add(new Example())},
            {"v",()=>e.Add(new List<Action>{()=>e.Add(true),()=>e.Add((string)null),()=>e.Add(" ")})}
        });
        e.Add("tail",new List<Action>{
            ()=>e.Add((byte[])null),()=>e.Add(new byte[]{1,2}),()=>e.Add(Span),
            ()=>e.Add(new Dictionary<string,Action>()),()=>e.Add((Biser.IJsonEncoder)null)
        });
        return e;
    }
    static void Verify(string json,Biser.JsonSettings settings){
        var d=new Biser.JsonDecoder(json,settings);
        void Child(){
            int count=0;
            foreach(string k in d.GetDictionary<string>()){
                if(k=="id")Check(d.GetInt()==42,k);
                else if(k=="name")Check(d.GetString()=="子",k);
                else throw new InvalidDataException(k);
                count++;
            }
            Check(count==2,"child count");
        }
        var seen=new HashSet<string>();
        foreach(string key in d.GetDictionary<string>()){
            Check(seen.Add(key),key);
            switch(key){
                case "SByte": Check(d.GetSByte()==sbyte.MinValue,key); break;
                case "SByte?": Check(d.GetSByte_NULL()==sbyte.MinValue,key); break;
                case "Byte": Check(d.GetByte()==byte.MaxValue,key); break;
                case "Byte?": Check(d.GetByte_NULL()==byte.MaxValue,key); break;
                case "Short": Check(d.GetShort()==short.MinValue,key); break;
                case "Short?": Check(d.GetShort_NULL()==short.MinValue,key); break;
                case "UShort": Check(d.GetUShort()==ushort.MaxValue,key); break;
                case "UShort?": Check(d.GetUShort_NULL()==ushort.MaxValue,key); break;
                case "Int": Check(d.GetInt()==int.MinValue,key); break;
                case "Int?": Check(d.GetInt_NULL()==int.MinValue,key); break;
                case "UInt": Check(d.GetUInt()==uint.MaxValue,key); break;
                case "UInt?": Check(d.GetUInt_NULL()==uint.MaxValue,key); break;
                case "Long": Check(d.GetLong()==long.MinValue,key); break;
                case "Long?": Check(d.GetLong_NULL()==long.MinValue,key); break;
                case "ULong": Check(d.GetULong()==ulong.MaxValue,key); break;
                case "ULong?": Check(d.GetULong_NULL()==ulong.MaxValue,key); break;
                case "Bool": Check(d.GetBool()==false,key); break;
                case "Bool?": Check(d.GetBool_NULL()==false,key); break;
                case "Char": Check(d.GetChar()=='界',key); break;
                case "Char?": Check(d.GetChar_NULL()=='界',key); break;
                case "Float": Check(d.GetFloat()==1.25e-6f,key); break;
                case "Float?": Check(d.GetFloat_NULL()==1.25e-6f,key); break;
                case "Double": Check(d.GetDouble()==-1.25e108,key); break;
                case "Double?": Check(d.GetDouble_NULL()==-1.25e108,key); break;
                case "Decimal": Check(d.GetDecimal()==-123.450m,key); break;
                case "Decimal?": Check(d.GetDecimal_NULL()==-123.450m,key); break;
                case "Guid": Check(d.GetGuid()==Id,key); break;
                case "Guid?": Check(d.GetGuid_NULL()==Id,key); break;
                case "DateTime": Check(d.GetDateTime()==Stamp,key); break;
                case "DateTime?": Check(d.GetDateTime_NULL()==Stamp,key); break;
                case "name\"\\key": Check(d.GetString()==Text,key);break;
                case "empty": Check(d.GetString()=="",key);break;
                case "span": Check(d.GetTimeSpan()==Span,key);break;
                case "max": Check(d.GetDecimal()==decimal.MaxValue,key);break;
                case "bytes": Check(d.GetByteArray().SequenceEqual(new byte[]{0,128,255,1}),key);break;
                case "emptyBytes": Check(d.GetByteArray().Length==0,key);break;
                case "skip": d.SkipValue();break;
                case "child": Child();break;
                case "list":
                    Check(d.GetList().Select(_=>d.GetInt_NULL()).SequenceEqual(new int?[]{1,null,-3}),key);
                    break;
                case "map":
                    Check(d.GetDictionary<int>().Select(k=>(k,d.GetString())).SequenceEqual(new[]{(3,"first"),(-1,(string)null)}),key);
                    break;
                case "nested":
                    foreach(var k in d.GetDictionary<string>()){
                        // The reference GetList yields a phantom item for [].
                        // Check empty containers separately and compare the full wire below.
                        if(k=="empty")d.SkipValue();
                        else if(k=="child")Child();
                        else if(k=="v"){
                            int j=0;
                            foreach(var _ in d.GetList()){
                                Check(j++ switch {0=>d.GetBool(),1=>d.CheckNull(),2=>d.GetString()==" ",_=>false},k);
                            }
                            Check(j==3,k);
                        }else throw new InvalidDataException(k);
                    }
                    break;
                case "tail":
                    int i=0;
                    foreach(var _ in d.GetList()){
                        if(i==3){d.SkipValue();i++;continue;}
                        Check(i++ switch {0=>d.GetByteArray()==null,1=>d.GetByteArray().SequenceEqual(new byte[]{1,2}),
                            2=>d.GetTimeSpan()==Span,4=>d.CheckNull(),_=>false},key);
                    }
                    Check(i==5,key);
                    break;
                default:throw new InvalidDataException(key);
            }
        }
        Check(seen.Count==42,"field count "+seen.Count);
    }
    static void CheckNumbers(string action,string path){
        var file=Path.Combine(path,"numbers.jsonl");
        using var output=action=="write" ? new StreamWriter(file) { NewLine="\n" } : null;
        using var input=action=="read" ? new StreamReader(file) : null;
        int singles=0,doubles=0;
        ulong state=17;
        for(int i=0;i<100000;i++){
            state=unchecked(state*6364136223846793005ul+1442695040888963407ul);
            uint high=(uint)(state>>32);
            float f=BitConverter.UInt32BitsToSingle(high);
            double d=BitConverter.UInt64BitsToDouble(state);
            if(float.IsFinite(f)){
                var text=new Biser.JsonEncoder().Add("x",f).GetJSON();
                if(output!=null)output.WriteLine(text);
                else {
                    var other=input.ReadLine();
                    Check(other==text,"float encoding");
                    var decoder=new Biser.JsonDecoder(other);
                    Check(decoder.GetDictionary<string>().Select(_=>BitConverter.SingleToUInt32Bits(decoder.GetFloat())).Single()==high,"float bits");
                }
                singles++;
            }
            if(double.IsFinite(d)){
                var text=new Biser.JsonEncoder().Add("x",d).GetJSON();
                if(output!=null)output.WriteLine(text);
                else {
                    var other=input.ReadLine();
                    Check(other==text,"double encoding");
                    var decoder=new Biser.JsonDecoder(other);
                    Check(decoder.GetDictionary<string>().Select(_=>BitConverter.DoubleToUInt64Bits(decoder.GetDouble())).Single()==state,"double bits");
                }
                doubles++;
            }
        }
        Check(input?.ReadLine()==null && singles==99559 && doubles==99941,"number counts");
        Console.WriteLine($"PASS .NET JSON numbers {action} ({singles} Single, {doubles} Double)");
    }
    static void CheckArray(string action,string path,Biser.JsonSettings settings){
        Biser.IJsonEncoder obj=new Example();
        var e=new Biser.JsonEncoder(obj,settings);
        var direct=new Biser.JsonEncoder(settings);
        obj.BiserJsonEncode(direct);
        Check(e.GetJSON()==direct.GetJSON(),"root object");
        e=new Biser.JsonEncoder(obj,settings);
        e.Add("items",new List<Action>{
            ()=>e.Add(sbyte.MinValue), ()=>e.Add((sbyte?)sbyte.MinValue), ()=>e.Add((sbyte?)null),
            ()=>e.Add(byte.MaxValue), ()=>e.Add((byte?)byte.MaxValue), ()=>e.Add((byte?)null),
            ()=>e.Add(short.MinValue), ()=>e.Add((short?)short.MinValue), ()=>e.Add((short?)null),
            ()=>e.Add(ushort.MaxValue), ()=>e.Add((ushort?)ushort.MaxValue), ()=>e.Add((ushort?)null),
            ()=>e.Add(int.MinValue), ()=>e.Add((int?)int.MinValue), ()=>e.Add((int?)null),
            ()=>e.Add(uint.MaxValue), ()=>e.Add((uint?)uint.MaxValue), ()=>e.Add((uint?)null),
            ()=>e.Add(long.MinValue), ()=>e.Add((long?)long.MinValue), ()=>e.Add((long?)null),
            ()=>e.Add(ulong.MaxValue), ()=>e.Add((ulong?)ulong.MaxValue), ()=>e.Add((ulong?)null),
            ()=>e.Add(false), ()=>e.Add((bool?)false), ()=>e.Add((bool?)null),
            ()=>e.Add('界'), ()=>e.Add((char?)'界'), ()=>e.Add((char?)null),
            ()=>e.Add(1.25e-6f), ()=>e.Add((float?)1.25e-6f), ()=>e.Add((float?)null),
            ()=>e.Add(-1.25e108), ()=>e.Add((double?)-1.25e108), ()=>e.Add((double?)null),
            ()=>e.Add(-123.450m), ()=>e.Add((decimal?)-123.450m), ()=>e.Add((decimal?)null),
            ()=>e.Add(Id), ()=>e.Add((Guid?)Id), ()=>e.Add((Guid?)null),
            ()=>e.Add(Stamp), ()=>e.Add((DateTime?)Stamp), ()=>e.Add((DateTime?)null),
            ()=>e.Add(new int?[]{1,null,-3},x=>e.Add(x)),
            ()=>e.Add(new Dictionary<int,int>{{3,11},{-9,17}},x=>e.Add(x))
        });
        var file=Path.Combine(path,$"items-{settings.DateFormat}-{settings.JsonStringFormat}.json");
        var expected=e.GetJSON();
        if(action=="write")File.WriteAllText(file,expected);
        var actual=File.ReadAllText(file);
        Check(actual==expected,file);
        var d=new Biser.JsonDecoder(actual,settings);
        int fields=0,i=0;
        foreach(var key in d.GetDictionary<string>()){
            fields++;
            if(key=="id"){Check(d.GetInt()==42,key);continue;}
            if(key=="name"){Check(d.GetString()=="子",key);continue;}
            Check(key=="items",key);
            foreach(var _ in d.GetList()){
                bool ok=i switch{
                    0=>d.GetSByte()==sbyte.MinValue, 1=>d.GetSByte_NULL()==sbyte.MinValue, 2=>d.GetSByte_NULL()==null,
                    3=>d.GetByte()==byte.MaxValue, 4=>d.GetByte_NULL()==byte.MaxValue, 5=>d.GetByte_NULL()==null,
                    6=>d.GetShort()==short.MinValue, 7=>d.GetShort_NULL()==short.MinValue, 8=>d.GetShort_NULL()==null,
                    9=>d.GetUShort()==ushort.MaxValue, 10=>d.GetUShort_NULL()==ushort.MaxValue, 11=>d.GetUShort_NULL()==null,
                    12=>d.GetInt()==int.MinValue, 13=>d.GetInt_NULL()==int.MinValue, 14=>d.GetInt_NULL()==null,
                    15=>d.GetUInt()==uint.MaxValue, 16=>d.GetUInt_NULL()==uint.MaxValue, 17=>d.GetUInt_NULL()==null,
                    18=>d.GetLong()==long.MinValue, 19=>d.GetLong_NULL()==long.MinValue, 20=>d.GetLong_NULL()==null,
                    21=>d.GetULong()==ulong.MaxValue, 22=>d.GetULong_NULL()==ulong.MaxValue, 23=>d.GetULong_NULL()==null,
                    24=>d.GetBool()==false, 25=>d.GetBool_NULL()==false, 26=>d.GetBool_NULL()==null,
                    27=>d.GetChar()=='界', 28=>d.GetChar_NULL()=='界', 29=>d.GetChar_NULL()==null,
                    30=>d.GetFloat()==1.25e-6f, 31=>d.GetFloat_NULL()==1.25e-6f, 32=>d.GetFloat_NULL()==null,
                    33=>d.GetDouble()==-1.25e108, 34=>d.GetDouble_NULL()==-1.25e108, 35=>d.GetDouble_NULL()==null,
                    36=>d.GetDecimal()==-123.450m, 37=>d.GetDecimal_NULL()==-123.450m, 38=>d.GetDecimal_NULL()==null,
                    39=>d.GetGuid()==Id, 40=>d.GetGuid_NULL()==Id, 41=>d.GetGuid_NULL()==null,
                    42=>d.GetDateTime()==Stamp, 43=>d.GetDateTime_NULL()==Stamp, 44=>d.GetDateTime_NULL()==null,
                    45=>d.GetList().Select(_=>d.GetInt_NULL()).SequenceEqual(new int?[]{1,null,-3}),
                    46=>d.GetDictionary<int>().Select(k=>(k,d.GetInt())).SequenceEqual(new[]{(3,11),(-9,17)}),
                    _=>false
                };
                Check(ok,$"items[{i}]");
                i++;
            }
        }
        Check(i==47 && fields==3,"array dimensions");
    }
    public static void Exchange(string action,string path){
        Directory.CreateDirectory(path);
        foreach(var style in Enum.GetValues<Style>()){
            var settings=new Biser.JsonSettings{DateFormat=style};
            var enc=Write(settings);
            foreach(var format in Enum.GetValues<Format>()){
                CheckArray(action,path,new Biser.JsonSettings {DateFormat=style,JsonStringFormat=format});
                string file=Path.Combine(path,$"{style}-{format}.json");
                string expected=enc.GetJSON(format);
                if(action=="write")File.WriteAllText(file,expected);
                else if(action!="read")throw new ArgumentException(action);
                var actual=File.ReadAllText(file);
                Verify(actual,settings);
                Check(actual==expected,file);
            }
        }
        CheckNumbers(action,path);
        Console.WriteLine($"PASS .NET Biser JSON {action} (four date formats, compact and prettified)");
    }
}
