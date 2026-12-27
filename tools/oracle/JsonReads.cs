using DBreeze.Utils;
using System.Text;
using Format=DBreeze.Utils.Biser.JsonSettings.JsonStringStyle;
using Writer=DBreeze.Utils.Biser.JsonEncoder;
using Reader=DBreeze.Utils.Biser.JsonDecoder;

static class JsonReads
{
    public static void CheckDecoder(){
        var d=new Reader("nope,123");
        if(!d.CheckNull()||d.GetInt()!=123)throw new InvalidDataException("null");
        Console.WriteLine("PASS CheckNull on nope");
        d=new Reader("1 2, t r U e, xyz");
        if(d.GetInt()!=12||!d.GetBool()||d.GetBool())throw new InvalidDataException("token");
        Console.WriteLine("PASS whitespace and bool");
        d=new Reader("[\"x]y\",7],42");
        d.SkipValue();
        if(d.GetInt()!=42)throw new InvalidDataException("skip quoted bracket");
        Console.WriteLine("PASS SkipValue ignores quoted closing brackets");
        d=new Reader("[7,8,9]");
        var list=new List<int>();
        foreach(int i in d.GetList()){
            if(list.Count>=3||i!=1)throw new InvalidDataException("list");
            list.Add(d.GetInt());
        }
        if(!list.SequenceEqual(new[]{7,8,9}))throw new InvalidDataException("items");
        Console.WriteLine("PASS GetList signals 1 for every element");
        var tz=TimeZoneInfo.Local;
        var today=DateTime.Today;
        Console.WriteLine($"calendar {today.Ticks} {(int)tz.GetUtcOffset(DateTime.MinValue).TotalMinutes} {(int)tz.GetUtcOffset(DateTime.MaxValue).TotalMinutes}");
        void Calendar(string text){
            foreach(bool nullable in new[]{false,true}){
                var input=new Reader("\""+text+"\",true",JsonWrites.Settings(nullable?3:1));
                string result;
                try{
                    DateTime? value=nullable ? input.GetDateTime_NULL() : input.GetDateTime();
                    result=Convert.ToHexString(Bytes(value));
                }catch(FormatException){result="format";}
                Console.WriteLine($"{text}\t{result}\t{(input.GetBool()?1:0)}");
            }
        }
        foreach(var day in new[]{"0001-01-01","9999-12-31"})
            foreach(var time in new string[]{"00:00:00","00:00:01","00:30:00","00:59:59","11:59:59","12:00:00","22:59:59","23:00:00","23:59:59"})
                foreach(var zone in new string[]{"-14:00","-01:00","-00:01","+00:00","+00:01","+00:30","+01:00","+01:01","+02:00","+14:00","Z"})
                    Calendar(day+"T"+time+zone);
        foreach(var clock in new string[]{"00:00","0:01:2","23:59:59","23:59:59.99999995","12:15:30.1245","8:2:1 PM","13:00 PM","13:00 AM","00:30 AM","00:45 PM","01:30 pm","1 PM","1am","12 PM","2:00 Z","12:00+01:00","3:06-01:30","01:01:01.2Z","23:59:60","24:00","12","1","1234","12:30:","12:30.345"})Calendar(clock);
        foreach(var date in new string[]{"1/1","2/1","2/28","1/31","01-12","31/12","12-31","12.31","2 28","13/1","January 11","Feb 02","23 Jan","1 February","March","August 32","Dec 31","Jan-01","1/2/3","1/2/03","1/2/003","1/2/0003","11-29","1 2","7.4","0 1","2 Apr","2-Apr","Jan 15","Jan 17","Jan 32","Jan 45","Jan 2024","Apr 27","28 March","March 28","Mar 30","March 31","Jan 0","Feb 29","Feb 28","Aug 00","2024 Jan","2024-02","12/2024","1 Feb 23"})
            foreach(var suffix in new string[]{""," 00:01"," 1:02:03.4"," 8 PM","Z"," 03:47"," 06:12:34"," 06:12:34.123"," 6:8"," 12:34 pm"," 4 AM"," 2 PM"," 12 AM"," 12 PM"," 48 PM"," 01:04Z"," 1:11+03:00"," 4:6:2"," 5 6"," AM"," PM"})
                Calendar(date+suffix);
        if(today!=DateTime.Today)throw new InvalidOperationException("Midnight during calendar check. Repeat the test.");
    }
    static readonly string[] Raw=[
        null,
        "",
        " ",
        ",",
        "]",
        "}",
        "null,true",
        "nope,true",
        "Null,true",
        "1 2,true",
        "t r u e,true",
        "xyz,true",
        "08,true",
        "-0,true",
        "+001,true",
        "-1,true",
        "2147483648,true",
        "-9223372036854775809,true",
        "18446744073709551616,true",
        "0.1,true",
        "-0.00,true",
        "(1.5),true",
        "1.5-,true",
        "1e999,true",
        "3e-999,true",
        "NaN,true",
        "Infinity,true",
        "-Infinity,true",
        "\"\",true",
        "\"null\",true",
        "\"🐝\",true",
        "\"Zh==\",true",
        "\"x\\",
        "\"x\\n\",true",
        "\"QQ==\",true",
        "\"Zg==\",true",
        "\"!\",true",
        "\"01:02:03.4\",true",
        "\"27\",true",
        "\"00112233-4455-6677-8899-aabbccddeeff\",true",
        "\"(00112233-4455-6677-8899-aabbccddeeff)\",true",
        "\"\\/Date(0)\\/\",true",
        "\"\\/Date(-10000)\\/\",true",
        "\"bad\",true",
        "79228162514264337593543950335.4,true",
        "79228162514264337593543950335.5,true",
        "5e-29,true",
        "15e-29,true",
        "25e-29,true",
        "(123),true",
        "1.,true",
        ".5,true"
    ];
    static string[] Extra(string key)=>key switch{
        "DateTime"=>[
            "2024-02-29",
            "2023-02-29",
            "0001-01-01",
            "9999-12-31",
            "2024-01-01T12:34:56Z",
            "2024-01-01t12:34:56z",
            "2024-01-01T12:34",
            "2024-01-01 12:34:56",
            "2024-01-01T12:34:56.12345675Z",
            "2024-01-01T12:34:56.12345665Z",
            "2024-01-01T12:34:56.123456789Z",
            "2024-01-01T12:34:56.99999999Z",
            "2024-01-01T12:34:56+01:00",
            "2024-01-01T12:34:56.01-03:30",
            "2024-01-01T12:34:56+00:00",
            "2024-01-01T12:34:56+14:30",
            "2024-01-01T12:34:56-15:00",
            "2024-01-01T24:00:00",
            "2024-01-01T12:34:56Z ",
            " 2024-01-01T12:34:56 ",
            "02/29/2024",
            "2024/02/29",
            "01/02/2024 03:04:05",
            "12/31/9999 23:59:59",
            "2024-02-29T04:05:06.1Z",
            "2024-02-29T04:05:06.0000001Z",
            "not-a-date"
        ],
        "TimeSpan"=>[
            "0",
            "0:0",
            "1:2",
            "01:02",
            "1:2:3",
            "1:2:3.4",
            "01:02:03.1234567",
            "01:02:03.12345678",
            "1.02:03:04.05",
            "1:02:03:04.05",
            "1:02:03:04",
            "1:2:3:4",
            "1.2:3",
            "1.2:3:4",
            "24:00",
            "24:00:00",
            "24:00:00.1",
            "23:59:59",
            "1:60",
            "3:0:60",
            " -1:2:3 ",
            "01:02:.5",
            "0:0:0.00000001",
            "0:0:0.00000005",
            "0:0:0.99999999",
            "-0:0:0.1",
            "-10675199.02:48:05.4775808",
            "10675199.02:48:05.4775807",
            "10675199.02:48:05.4775808",
            "10675200",
            "2147483648",
            "-1",
            "12::34",
            "2:3.5",
            "+1",
            "1.5",
            "00:00:01.",
            "01:02:03 extra"
        ],
        "Guid"=>[
            "00112233445566778899aabbccddeeff",
            "{00112233445566778899aabbccddeeff}",
            "(00112233445566778899aabbccddeeff)",
            "{00112233-4455-6677-8899-aabbccddeeff}",
            " 00112233-4455-6677-8899-AABBCCDDEEFF ",
            "{0x00112233,0x4455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{ 0x1, 0x2 , 0x3 , {0x4,0x5,0x6,0x7,0x8,0x9,0xa,0xb} }",
            "{0x00112233,0x4455,0x6677,{0x888,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{0x100000000,0x4455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{0x1,0x14455,0x6677,{0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff}}",
            "{0x0,0x0,0x0,{0x0,0x0,0x0,0x0,0x0,0x0,0x0,0x0}}"
        ],
        "Decimal" or "Double" or "Single"=>[
            "1.23456789012345678901234567895",
            "-0",
            "-000",
            "-0.0",
            "-5e-29",
            "-1e-99",
            "1e-2147483649",
            "2e30",
            "7.92281625142643375935439503354e28",
            "7.92281625142643375935439503355e28",
            "0.792281625142643375935439503355",
            "-0e-15",
            "+Infinity",
            "-Infinity",
            "(Infinity)",
            "Infinity-",
            "infinity",
            "-NaN",
            "+NaN",
            "(NaN)",
            "(1.0)",
            "1.5+",
            "¤15.00",
            "¤-32",
            "(-7.3)",
            "+1e+90",
            "1.2.3",
            "1e2+",
            "1-e3",
            "e2",
            "-",
            "-0.5",
            "+-1",
            "+.5",
            "1.e3",
            "1E-04",
            "0.00000000000000000000000000004",
            "0.00000000000000000000000000005",
            "0.00000000000000000000000000006",
            "1.23456789012345678901234567885"
        ],
        _=>[]
    };
    static byte[] Bytes(object v)=>v switch{
        null=>null,
        bool b=>[(byte)(b?1:0)],
        byte b=>[b],
        sbyte b=>[(byte)b],
        short x=>BitConverter.GetBytes(x),
        ushort x=>BitConverter.GetBytes(x),
        int x=>BitConverter.GetBytes(x),
        uint x=>BitConverter.GetBytes(x),
        long x=>BitConverter.GetBytes(x),
        ulong x=>BitConverter.GetBytes(x),
        float x=>BitConverter.GetBytes(x),
        double x=>BitConverter.GetBytes(x),
        char x=>BitConverter.GetBytes((ushort)x),
        string x=>x.SelectMany(c=>BitConverter.GetBytes((ushort)c)).ToArray(),
        byte[] b=>b,
        Guid x=>x.ToByteArray(),
        DateTime x=>BitConverter.GetBytes(x.Kind==DateTimeKind.Local?x.ToUniversalTime().Ticks:x.Ticks),
        TimeSpan x=>BitConverter.GetBytes(x.Ticks),
        decimal x=>decimal.GetBits(x).SelectMany(a=>BitConverter.GetBytes(a)).ToArray(),
        _=>throw new InvalidDataException(v.GetType().ToString())
    };
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var block=new MemoryStream();
        using var writer=new BinaryWriter(block);
        int count=0;
        void Record(byte[] value){
            count++;
            writer.Write(checked((short)value.Length));
            writer.Write(value);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }

        void Read(string text,Biser.JsonSettings settings,Func<Reader,object> get){
            var d=new Reader(text,settings);
            byte[] data=null;
            byte code;
            try{
                data=Bytes(get(d));
                code=(byte)(data==null?0:1);
            }
            catch(NullReferenceException){code=2;}
            catch(IndexOutOfRangeException){code=3;}
            catch(InvalidCastException){code=8;}
            catch(FormatException){code=4;}
            catch(OverflowException){code=5;}
            catch(ArgumentOutOfRangeException){code=6;}
            catch(ArgumentException e) when(e.GetType()==typeof(ArgumentException)){code=7;}
            byte next;
            try{next=(byte)(d.GetBool()?1:0);}
            catch(NullReferenceException){next=2;}
            Record([code,next,..(data??[])]);
        }
        void Probe<T>(string label,Func<int,ulong,T> sample,Action<Writer,T> add,Func<Reader,object> get){
            foreach(var text in Raw)Read(text,null,get);
            string key=label.Split('-')[0];
            foreach(string extra in Extra(key)){
                string literal=key is "DateTime" or "Guid" or "TimeSpan"?"\""+extra+"\"":extra;
                Read(literal+",true",new Biser.JsonSettings{DateFormat=Biser.JsonSettings.DateTimeStyle.ISO},get);
            }
            int i=0;
            foreach(var n in JsonWrites.Values()){
                var s=JsonWrites.Settings(i);
                s.JsonStringFormat=Format.Default;
                var w=new Writer(s);
                add(w,sample(i,n));
                Read(w.GetJSON()[1..^1]+",true",s,get);
                i++;
            }
            Flush(label);
        }
        Probe<bool>("Boolean",(i,n)=>(n&1)!=0,(w,v)=>w.Add(v),d=>d.GetBool());
        Probe<bool?>("Boolean-nullable",(i,n)=>i%5==1?null:(n&1)!=0,(w,v)=>w.Add(v),d=>d.GetBool_NULL());
        Probe<byte>("Byte",(i,n)=>(byte)n,(w,v)=>w.Add(v),d=>d.GetByte());
        Probe<byte?>("Byte-nullable",(i,n)=>i%5==1?null:(byte)n,(w,v)=>w.Add(v),d=>d.GetByte_NULL());
        Probe<char>("Char",(i,n)=>(char)n,(w,v)=>w.Add(v),d=>d.GetChar());
        Probe<char?>("Char-nullable",(i,n)=>i%5==1?null:(char)n,(w,v)=>w.Add(v),d=>d.GetChar_NULL());
        Probe<DateTime>("DateTime",(i,n)=>new DateTime((long)(n%3155378976000000000UL),DateTimeKind.Utc),(w,v)=>w.Add(v),d=>d.GetDateTime());
        Probe<DateTime?>("DateTime-nullable",(i,n)=>i%5==1?null:new DateTime((long)(n%3155378976000000000UL),DateTimeKind.Utc),(w,v)=>w.Add(v),d=>d.GetDateTime_NULL());
        Probe<decimal>("Decimal",(i,n)=>new decimal((int)n,(int)(n>>32),(int)~n,(n&1)!=0,(byte)(n%29)),(w,v)=>w.Add(v),d=>d.GetDecimal());
        Probe<decimal?>("Decimal-nullable",(i,n)=>i%5==1?null:new decimal((int)n,(int)(n>>32),(int)~n,(n&1)!=0,(byte)(n%29)),(w,v)=>w.Add(v),d=>d.GetDecimal_NULL());
        Probe<double>("Double",(i,n)=>BitConverter.UInt64BitsToDouble(n),(w,v)=>w.Add(v),d=>d.GetDouble());
        Probe<double?>("Double-nullable",(i,n)=>i%5==1?null:BitConverter.UInt64BitsToDouble(n),(w,v)=>w.Add(v),d=>d.GetDouble_NULL());
        Probe<Guid>("Guid",(i,n)=>new Guid((byte[])[..BitConverter.GetBytes(n),..BitConverter.GetBytes(~n)]),(w,v)=>w.Add(v),d=>d.GetGuid());
        Probe<Guid?>("Guid-nullable",(i,n)=>i%5==1?null:new Guid((byte[])[..BitConverter.GetBytes(n),..BitConverter.GetBytes(~n)]),(w,v)=>w.Add(v),d=>d.GetGuid_NULL());
        Probe<short>("Int16",(i,n)=>(short)n,(w,v)=>w.Add(v),d=>d.GetShort());
        Probe<short?>("Int16-nullable",(i,n)=>i%5==1?null:(short)n,(w,v)=>w.Add(v),d=>d.GetShort_NULL());
        Probe<int>("Int32",(i,n)=>(int)n,(w,v)=>w.Add(v),d=>d.GetInt());
        Probe<int?>("Int32-nullable",(i,n)=>i%5==1?null:(int)n,(w,v)=>w.Add(v),d=>d.GetInt_NULL());
        Probe<long>("Int64",(i,n)=>(long)n,(w,v)=>w.Add(v),d=>d.GetLong());
        Probe<long?>("Int64-nullable",(i,n)=>i%5==1?null:(long)n,(w,v)=>w.Add(v),d=>d.GetLong_NULL());
        Probe<sbyte>("SByte",(i,n)=>(sbyte)n,(w,v)=>w.Add(v),d=>d.GetSByte());
        Probe<sbyte?>("SByte-nullable",(i,n)=>i%5==1?null:(sbyte)n,(w,v)=>w.Add(v),d=>d.GetSByte_NULL());
        Probe<float>("Single",(i,n)=>BitConverter.UInt32BitsToSingle((uint)n),(w,v)=>w.Add(v),d=>d.GetFloat());
        Probe<float?>("Single-nullable",(i,n)=>i%5==1?null:BitConverter.UInt32BitsToSingle((uint)n),(w,v)=>w.Add(v),d=>d.GetFloat_NULL());
        Probe<ushort>("UInt16",(i,n)=>(ushort)n,(w,v)=>w.Add(v),d=>d.GetUShort());
        Probe<ushort?>("UInt16-nullable",(i,n)=>i%5==1?null:(ushort)n,(w,v)=>w.Add(v),d=>d.GetUShort_NULL());
        Probe<uint>("UInt32",(i,n)=>(uint)n,(w,v)=>w.Add(v),d=>d.GetUInt());
        Probe<uint?>("UInt32-nullable",(i,n)=>i%5==1?null:(uint)n,(w,v)=>w.Add(v),d=>d.GetUInt_NULL());
        Probe<ulong>("UInt64",(i,n)=>n,(w,v)=>w.Add(v),d=>d.GetULong());
        Probe<ulong?>("UInt64-nullable",(i,n)=>i%5==1?null:n,(w,v)=>w.Add(v),d=>d.GetULong_NULL());
        Probe<TimeSpan>("TimeSpan",(i,n)=>TimeSpan.FromTicks((long)n),(w,v)=>w.Add(v),d=>d.GetTimeSpan());
        Probe<string>("String",(i,n)=>i%5==1?null:i%5==2?string.Empty:new string((char[])[(char)n,(char)(n>>16),(char)(n>>32),(char)(n>>48)]),(w,v)=>w.Add(v),d=>d.GetString());
        Probe<byte[]>("ByteArray",(i,n)=>i%5==1?null:BitConverter.GetBytes(n)[..(i%9)],(w,v)=>w.Add(v),d=>d.GetByteArray());
        foreach(string name in new[]{"constructor","check-null","skip-value"}){
            Func<Reader,object> get=name switch{
                "constructor"=>d=>d.GetString(),
                "check-null"=>d=>d.CheckNull(),
                _=>d=>{d.SkipValue();return true;}
            };
            foreach(string text in Raw)Read(text,null,get);
            int i=0;
            foreach(var n in JsonWrites.Values()){
                var w=new Writer();
                var text=new string(new char[]{(char)n,(char)(n>>16),(char)(n>>32),(char)(n>>48)});
                string token=(i%7) switch{
                    0=>w.Add(text).GetJSON()[1..^1],
                    1=>"null",
                    2=>"nope",
                    3=>w.Add("x",text).GetJSON(),
                    4=>"[1,2,"+w.Add(text).GetJSON()[1..^1]+"]",
                    5=>"[\"]\",false]",
                    _=>"123"
                };
                Read(token+",true",null,get);
                ++i;
            }
            Flush(name);
        }
        foreach(bool list in new[]{true,false}){
            int i=0;
            foreach(var n in JsonWrites.Values()){
                var w=new Writer();
                int size=i%12;
                string text;
                if(list)text=w.Add(Enumerable.Range(0,size),k=>w.Add((int)n+k)).GetJSON()[1..^1];
                else{
                    for(int k=0;k<size;k++)w.Add("x"+k,(int)n+k);
                    text=w.GetJSON();
                }
                bool check=i%3==0;
                Read((check&&i%2==0?"null":text)+",true",null,d=>{
                    var data=new List<byte>();
                    if(list){
                        foreach(int j in d.GetList(check)){
                            if(data.Count>128)throw new InvalidDataException("list progress");
                            data.Add((byte)j);
                            if(size>0)data.AddRange(BitConverter.GetBytes(d.GetInt()));
                        }
                    }else{
                        foreach(string key in d.GetDictionary<string>(check)){
                            if(data.Count>256)throw new InvalidDataException("dictionary progress");
                            data.AddRange(Bytes(key));
                            if(size>0)data.AddRange(BitConverter.GetBytes(d.GetInt()));
                        }
                    }
                    return data.ToArray();
                });
                i++;
            }
            Flush(list?"list":"dictionary");
        }
        void Keys<T>(string name, string[] samples){
            foreach(string value in samples){
                Read("{\""+value+"\":true},false",null,d=>{
                    object result=null;
                    int count=0;
                    foreach(var key in d.GetDictionary<T>()){
                        if(++count>1 || !d.GetBool())throw new InvalidDataException("dictionary key "+name);
                        result=key;
                    }
                    if(count!=1)throw new InvalidDataException("no dictionary key "+name);
                    return result;
                });
            }
        }
        var keys=new List<string>{
            ""," ","🌍","Ж","ß","я","A","true","false","FALSE"," True ","tRuE","1","0","-0","+0","-1","1 2","01"," 01","\t2\n","+ 1","1-","1 +","-","--2","-0.00","0.1",".5","-.5","1.","1.5e+03","1e-1","1e999","-1e999","1,5","1,0,2","1,,2","1,","1,.2","1,23.4","1.2,3",",1","2.3.4","1e1,2","123,000.01-","123  -","(13)","¤2","NaN","-NaN","INF","Infinity","+Infinity","-Infinity","infinity","9223372036854775808","18446744073709551616","-9223372036854775809","79228162514264337593543950335.5","-79228162514264337593543950336","0.00000000000000000000000000005","1.23456789012345678901234567895","1\0","\0","\0true\0"," true\0","1\0 "," 123 ","null","01:02:03.4","00112233-4455-6677-8899-aabbccddeeff","0001-01-01","2024-02-29","2023-02-29","2024-01-02T03:04:05.0070000Z","12/31/1999"
        };
        var dates=new string[]{""," ","0001-01-01","2024-02-29","2023-02-29","2024-01-02T03:04:05.0070000Z","12/31/1999","2024-01-01T00:00:00+02:00","2024/03/04","2050-06-07T08:09","9999-12-31","0000-01-01","2024-12-32","bad"};
        foreach(var n in JsonWrites.Values()){
            keys.Add(unchecked((long)n).ToString());
            keys.Add(n.ToString());
        }
        var cases=keys.ToArray();
        Keys<bool>("Boolean",cases);
        Keys<byte>("Byte",cases);
        Keys<sbyte>("SByte",cases);
        Keys<short>("Int16",cases);
        Keys<int>("Int32",cases);
        Keys<long>("Int64",cases);
        Keys<ushort>("UInt16",cases);
        Keys<uint>("UInt32",cases);
        Keys<ulong>("UInt64",cases);
        Keys<float>("Single",cases);
        Keys<double>("Double",cases);
        Keys<decimal>("Decimal",cases);
        Keys<char>("Char",cases);
        Keys<string>("String",cases);
        Keys<Guid>("Guid",cases);
        Keys<TimeSpan>("TimeSpan",cases);
        Keys<byte[]>("ByteArray",cases);
        Keys<int?>("Nullable",cases);
        Keys<DateTime>("DateTime",dates);
        Flush("dictionary-keys");
        void Duration(string value) {
            Read("\""+value+"\",true",null,d=>d.GetTimeSpan());
        }
        foreach(var prefix in new string[]{"","-","  ","+","- "," .","a"})
            foreach(var length in new string[]{"0","1","12","23","24","25","59","60","10675199","10675200","2147483648","0000000","00123456","268435456","999999999","1000000000","1999999999","2000000000","2147483647","0002147483648","268435455","268435454","134217728","134217727","214748364","214748365"})
                foreach(var suffix in new string[]{"",":00",":23:59",":59:59",":60",":0:0.1",":00:00:00",":23:59:59.9999999",":02:48:05.4775808",".00:00:00",".23:59:59.1",".24:00:00",".01:02",".00:00:.5",":4:.3",":..0","::","::00"," 00:01:02",": 5"," .4:5:6",":2:3:4:5",":1:1,42",":0:1.","d",".5",":21:30.3",":00:00:.5",":1:1:1:1:1",":00:00:00:00:2147483648",":1:1:1:1:1:2147483648",":0:","::0:0",":1.1:1",":1:1:1.12345678",":01:02.03:04",":5:7:8.00000005",":00:05.00000015",":00:05.00000025",".02:48:05.4775808",".02:48:05.4775809",":23:59:59.99999995",":12:14:0.11567890",":.",":1:.0987654321","-.","  ",":1:1:1:1:1.2147483648",":1:.0000001",":00:00:00.",".0:0:.5",":1:1:1:1:",".:1",":4:5:00000000000000000000000",":1.1:1.1"})
                    Duration(prefix+length+suffix);
        foreach(var start in new string[]{"0:0:0.","1:23:59:59.","-00:00:00.","1.02:03:04.","1.02:03:.","-0:0:.","23:59:59.","00:00:00,","00:00:00:"})
            foreach(var fraction in new string[]{"","0","1","1234","1234567","00000001","00000005","9999999","99999999","12345678","000000015","000000001","000000099","000001234567","0000000000000000001","010000000","10000000","2147483647","2147483648","987654321012345678901","00000025","00000035","09999999","099999999","0999999999","09999999999","000999999999","000000000999999999","00123456789","0000000002147483647","02147483647","000000009999999999","1000000000","000000000000000000000000000000000000000000001","0100000005","00001234565","0000001500","0000001505","00000005 ","0000000 5","100000000","05000000","000000005","0000000015","001000000000","001111111111","0000000000000000123456789023","02147483648","0268435455","0268435456","0134217727","0134217728","0214748364","0214748365","0250000000","00134217728"})
                Duration(start+fraction);
        Flush("duration");
        foreach(bool nullable in new[]{false,true}){
            Func<Reader,object> fetch=nullable ? d=>d.GetDateTime_NULL() : d=>d.GetDateTime();
            void DateRead(int style,string text) {
                Read(text+",true",JsonWrites.Settings(style),fetch);
            }
            foreach(var text in new[]{"","null","nope"})
                for(int style=0;style<4;style++)DateRead(style,text);
            foreach(var number in new string[]{""," ","+","-","-0","-00000000","-1","1","+1","+00"," -00001 "," 1 ","+ 1"," 1 0","1 0 ","123-","1.1","1e4","000010000","0000000000000000000000000000000000000","00123456789","9999","10000","10001","9223372036854775808","18446744073709551615","18446744073709551616","-18446744073709551616","2534023007999999999","2534023008000000000","2534023007999990000","2534023007999989999","2534023008000000001","2534023008000009999","2534023008000010000","18446744073709551616d","-a","null","true","nope","１"," 1 "}){
                DateRead(2,number);
                foreach(var wrapper in new string[]{"/Date(#)/","abcdef#xy","10#","x#x","123456#  ","/Date(#-0400)/","123456#00","01234🐝#xx"})
                    DateRead(0,"\""+wrapper.Replace("#",number)+"\"");
            }
            foreach(var date in new string[]{"2024-02-29","2023-02-29","12/31/1999","12/31/49","12/31/50","12/31/00","2024/01/02","2024.3.4","2024 05 06","2024-2-9","2024-02-9","1/1/2001","2001/1/3","2001-13-01","0000-01-01","0001-01-03","9999-12-29","2024-01","02/2024","2024/2","Feb 29 2024","12 JAN 2001","February 1, 2024","Thu, 29 Feb 2024","Fri, 29 Feb 2024","2024 Feb 29","20240131","0001-12-01"," 2024-02-09 "})
                foreach(var suffix in new string[]{"","Z"," z"," +01:00"," UTC","T12:34:56Z","T12:34","T12:34:56.91234565-03:30","T12:34:56.00123456789Z","T12:34:56.76543214999Z","T12:34:56.999999999999Z","T12:34:56,7Z","T12:34:56.Z","T12:34:56.1234567899876543210","T12:34:56+01","T12:34+0130","T12:34+1","T12:34:56+13:59","T12:34-14:00","T12:34+14:01","T12:34-00:60","T12:34.5Z","T24:00:00","T1:2:3","T00:00:00Z","T23:59:59.99999995Z","T12:34:56+00:00"," 1:2"," 01:02"," 1:2:03"," 1:2:3.789"," 1:02 AM"," 12:31 am"," 12:31 pm"," 1:30 PM"," 13:30 PM"," 12 PM"," 2:30:45 PM"," 21:00:00 GMT"," 4:3:2 -0300"," 12:34:56+0130"," 12:34:56 +1"," 12:34:56.123456789"," 12:34:56,123"," 24:00"," 00:01"," 23:59:60"," 12:60:00"," 13:00 Z","T","T00:00:00Z ","T00:00:00Z x"}){
                    DateRead(1,"\""+date+suffix+"\"");
                    DateRead(3,"\""+date+suffix+"\"");
                }
            Flush(nullable?"dates-nullable":"dates");
        }
    }
}
