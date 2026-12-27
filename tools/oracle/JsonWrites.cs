using DBreeze.Utils;
using System.Text;
using Style=DBreeze.Utils.Biser.JsonSettings.DateTimeStyle;
using Format=DBreeze.Utils.Biser.JsonSettings.JsonStringStyle;
using Writer=DBreeze.Utils.Biser.JsonEncoder;

static class JsonWrites
{
    public static void CheckEncoder(){
        var settings=new Biser.JsonSettings();
        var e=new Biser.JsonEncoder(settings);
        var other=new Biser.JsonEncoder(settings);
        e.Add("a",1);
        string first=e.GetJSON();
        e.Add("b",2);
        if(first!="{\"a\":1}"||e.GetJSON()!="{\"a\":1,\"b\":2}")throw new InvalidDataException("snapshot");
        if(!e.GetJSON(Format.Prettify).Contains('\n')||settings.JsonStringFormat!=Format.Default||other.Add("c",3).GetJSON().Contains('\n'))throw new InvalidDataException("shared");
        Console.WriteLine("PASS GetJSON retains previous result and respects per-call formatting");
        int iterations=0;
        IEnumerable<int> SingleUse(){
            if(++iterations!=1)yield break;
            yield return 7;
            yield return 8;
        }
        var values=new Biser.JsonEncoder();
        values.Add("ids",SingleUse(),id=>values.Add(id));
        if(iterations!=1||values.GetJSON()!="{\"ids\":[7,8]}")throw new InvalidDataException("collection");
        Console.WriteLine($"PASS JSON single-use sequence, {iterations} enumerations and {values.GetJSON()}");
        string noKey=new Biser.JsonEncoder().Add("",7).GetJSON();
        string special=new Biser.JsonEncoder().Add("x",double.NaN).Add("y",float.PositiveInfinity).GetJSON();
        if(noKey!="{7}"||special!="{\"x\":NaN,\"y\":Infinity}")throw new InvalidDataException("literal");
        Console.WriteLine("PASS JSON empty property name "+noKey+" and non-finite "+special);
    }

    internal static IEnumerable<ulong> Values(){
        foreach(ulong n in new ulong[]{
            0,1,2,63,64,127,128,255,256,0xd800,0xfffd,0x7f800000,
            0xff800000,0x7fc00000,0x80000000,0x7ff0000000000000,0xfff0000000000000,
            0x7ff8000000000000,0x8000000000000000,ulong.MaxValue,
            3155378975999999999,621355967999999999,621355968000000000,621355968000000001
        })yield return n;
        for(int i=0;i<64;i++){
            ulong x=1UL<<i;
            yield return x-1;yield return x;yield return x+1;yield return ~x;yield return ulong.MaxValue-x+1;
        }
        ulong state=17;
        for(int i=0;i<4096;i++){
            state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
            yield return state;
        }
    }


    internal static Biser.JsonSettings Settings(int i)=>new Biser.JsonSettings{
        DateFormat=(Style)(i%4),JsonStringFormat=(Format)((i/4)%2)
    };
    static string Name(int i,ulong n)=>(i%11) switch{
        0=>null,1=>string.Empty,2=>"a\\",3=>"重\"👁",4=>"\t\n",
        5=>new string(new char[]{(char)n,(char)(n>>16)}),
        _=>"x"
    };

    sealed class Message(int id):Biser.IJsonEncoder{
        public void BiserJsonEncode(Writer writer)=>writer.Add("id",id).Add("k\\","a b").Add("skip",(int?)null);
    }

    static void AddObject(Writer w,string name,string kind,int i,int value,bool named){
        bool absent=i%5==1,empty=i%5==2;
        switch(kind){
            case "Object":{
                Biser.IJsonEncoder message=absent?null:new Message(value);
                if(named)w.Add(name,message);else w.Add(message);
                break;
            }
            case "Actions":{
                List<Action> actions=absent?null:empty?[]:[()=>w.Add(value),()=>w.Add("x"),()=>w.Add((int?)null)];
                if(named)w.Add(name,actions);else w.Add(actions);
                break;
            }
            case "Members":{
                Dictionary<string,Action> actions=absent?null:empty?[]:new(){
                    [""]=()=>w.Add(value),["k\\"]=()=>w.Add("a b"),["end"]=()=>w.Add((int?)null)
                };
                if(named)w.Add(name,actions);else w.Add(actions);
                break;
            }
            case "List":{
                IEnumerable<int?> list=absent?null:empty?[]:[value,null,-1];
                if(named)w.Add(name,list,v=>w.Add(v));else w.Add(list,v=>w.Add(v));
                break;
            }
            case "Dictionary":{
                IDictionary<int,int?> dict=absent?null:empty?new Dictionary<int,int?>():new Dictionary<int,int?>{
                    [-7]=value,[8]=null,[9]=-1
                };
                if(named)w.Add(name,dict,v=>w.Add(v));else w.Add(dict,v=>w.Add(v));
                break;
            }
        }
    }

    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var block=new MemoryStream();
        using var writer=new BinaryWriter(block);
        int count=0;
        void Record(string text){
            count++;
            writer.Write(checked((short)(text.Length*2)));
            foreach(char c in text)writer.Write((ushort)c);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }
        void Pair<T>(string label,Func<int,ulong,T> data,Action<Writer,string,T> named,Action<Writer,T> push){
            foreach(bool isNamed in new[]{true,false}){
                int i=0;
                foreach(ulong n in Values()){
                    var e=new Writer(Settings(i));
                    var v=data(i,n);
                    if(isNamed){
                        e.Add("a",7);
                        named(e,Name(i,n),v);
                        e.Add("b",false);
                    }
                    else e.Add("a",new List<Action>{()=>e.Add(7),()=>push(e,v),()=>e.Add(false)});
                    Record(e.GetJSON());
                    i++;
                }
                Flush(label+(isNamed?"-property":"-item"));
            }
        }
        Pair<bool>("Boolean",(i,n)=>(n&1)!=0,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<bool?>("Boolean-nullable",(i,n)=>i%5==1?null:(n&1)!=0,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<byte>("Byte",(i,n)=>(byte)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<byte?>("Byte-nullable",(i,n)=>i%5==1?null:(byte)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<char>("Char",(i,n)=>(char)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<char?>("Char-nullable",(i,n)=>i%5==1?null:(char)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<DateTime>("DateTime",(i,n)=>new DateTime((long)(n%3155378976000000000UL),DateTimeKind.Utc),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<DateTime?>("DateTime-nullable",(i,n)=>i%5==1?null:new DateTime((long)(n%3155378976000000000UL),DateTimeKind.Utc),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<decimal>("Decimal",(i,n)=>new decimal((int)n,(int)(n>>32),(int)~n,(n&1)!=0,(byte)(n%29)),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<decimal?>("Decimal-nullable",(i,n)=>i%5==1?null:new decimal((int)n,(int)(n>>32),(int)~n,(n&1)!=0,(byte)(n%29)),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<double>("Double",(i,n)=>BitConverter.UInt64BitsToDouble(n),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<double?>("Double-nullable",(i,n)=>i%5==1?null:BitConverter.UInt64BitsToDouble(n),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<Guid>("Guid",(i,n)=>new Guid((byte[])[..BitConverter.GetBytes(n),..BitConverter.GetBytes(~n)]),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<Guid?>("Guid-nullable",(i,n)=>i%5==1?null:new Guid((byte[])[..BitConverter.GetBytes(n),..BitConverter.GetBytes(~n)]),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<short>("Int16",(i,n)=>(short)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<short?>("Int16-nullable",(i,n)=>i%5==1?null:(short)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<int>("Int32",(i,n)=>(int)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<int?>("Int32-nullable",(i,n)=>i%5==1?null:(int)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<long>("Int64",(i,n)=>(long)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<long?>("Int64-nullable",(i,n)=>i%5==1?null:(long)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<sbyte>("SByte",(i,n)=>(sbyte)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<sbyte?>("SByte-nullable",(i,n)=>i%5==1?null:(sbyte)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<float>("Single",(i,n)=>BitConverter.UInt32BitsToSingle((uint)n),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<float?>("Single-nullable",(i,n)=>i%5==1?null:BitConverter.UInt32BitsToSingle((uint)n),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<ushort>("UInt16",(i,n)=>(ushort)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<ushort?>("UInt16-nullable",(i,n)=>i%5==1?null:(ushort)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<uint>("UInt32",(i,n)=>(uint)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<uint?>("UInt32-nullable",(i,n)=>i%5==1?null:(uint)n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<ulong>("UInt64",(i,n)=>n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<ulong?>("UInt64-nullable",(i,n)=>i%5==1?null:n,(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<TimeSpan>("TimeSpan",(i,n)=>TimeSpan.FromTicks((long)n),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<string>("String",(i,n)=>i%5==1?null:i%5==2?string.Empty:new string((char[])[(char)n,(char)(n>>16),(char)(n>>32),(char)(n>>48)]),(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        Pair<byte[]>("ByteArray",(i,n)=>i%5==1?null:BitConverter.GetBytes(n)[..(i%9)],(w,k,v)=>w.Add(k,v),(w,v)=>w.Add(v));
        void Sample(string label,Func<int,int,string> sample){
            int i=0;
            foreach(var value in Values())Record(sample(i++,(int)value));
            Flush(label);
        }
        foreach(string kind in new[]{"Object","Actions","Members","List","Dictionary"}){
            foreach(bool named in new[]{true,false}){
                Sample(kind+(named?"-property":"-item"),(i,n)=>{
                    var w=new Writer(Settings(i));
                    string key=(i%7) switch{0=>null,1=>"",2=>"k\\",3=>"重\"👁",4=>"\t\n",_=>"x"};
                    if(named){
                        w.Add("a",7);
                        AddObject(w,key,kind,i,n,true);
                        w.Add("b",false);
                    }
                    else w.Add("a",new List<Action>{()=>w.Add(7),()=>AddObject(w,null,kind,i,n,false),()=>w.Add(false)});
                    return w.GetJSON();
                });
            }
        }
        Sample("settings-ctor",(i,n)=>{
            var s=new Biser.JsonSettings();
            return $"{(int)s.DateFormat},{(int)s.JsonStringFormat};"+new Writer(s).Add("value",n).GetJSON();
        });
        Sample("date-format",(i,n)=>{
            var s=Settings(i);
            var e=new Writer(s);
            var dt=new DateTime(621355968000000000L+n,DateTimeKind.Utc);
            e.Add("before",dt);
            s.DateFormat=(Style)((i+1)%4);
            e.Add("after",dt);
            return $"{(int)s.DateFormat};"+e.GetJSON();
        });
        Sample("json-style",(i,n)=>{
            var s=Settings(i);
            var e=new Writer(s);
            var other=new Writer(s);
            e.Add("a",n);
            other.Add("b",n);
            e.GetJSON((Format)(i%2));
            return $"{(int)s.JsonStringFormat};"+other.GetJSON();
        });
        Sample("writer-ctor",(i,n)=>new Writer(i%2==0?null:Settings(i)).Add("value",n).GetJSON());
        Sample("writer-object",(i,n)=>new Writer(i%5==1?null:new Message(n),Settings(i)).Add("end",false).GetJSON());
        Sample("json-interface",(i,n)=>{
            var w=new Writer(Settings(i));
            ((Biser.IJsonEncoder)new Message(n)).BiserJsonEncode(w);
            return w.GetJSON();
        });
        Sample("get-json",(i,n)=>{
            var w=new Writer(Settings(i));
            w.Add("a",n);
            var first=w.GetJSON();
            w.Add("later",-(long)n);
            return first+";"+w.GetJSON();
        });
        Sample("get-style",(i,n)=>{
            var w=new Writer(Settings(i)).Add("k\\","a b").Add("x",n);
            var first=w.GetJSON((Format)(i%2));
            return first+";"+w.GetJSON((Format)((i+1)%2))+";"+w.GetJSON();
        });
    }
}
