using DBreeze.Utils;
using System.Text;

static class JsFields
{
    const long MaxTicks=3155378975999999999L;
    static readonly long[] Bounds=[
        long.MinValue,-1000000000000000L,-999999999999999L,-62135596800001L,
        -62135596800000L,-1,0,1,253402300799999L,253402300800000L,
        999999999999999L,1000000000000000L,long.MaxValue
    ];
    static readonly long[] EpochTicks=[0,1,4999,5000,5001,14999,15000,15001,
        621355967999985000L,621355967999995000L,621355968000005000L,621355968000015000L,
        MaxTicks-10000,MaxTicks-5001,MaxTicks-5000,MaxTicks-4999,MaxTicks-1,MaxTicks];

    sealed class Message(uint id):Biser.IJSEncoder
    {
        public Biser.Encoder BiserJSEncoder(Biser.Encoder existingEncoder=null)
            =>new Biser.Encoder(existingEncoder).JSAdd(id).JSAdd((id&1)==1);
    }
    static IEnumerable<ulong> Values(){
        foreach(var n in Bounds)yield return unchecked((ulong)n);
        for(int i=0;i<64;i++){
            ulong x=1UL<<i;
            yield return x-1;yield return x;yield return x+1;yield return ~x;yield return ulong.MaxValue-x+1;
        }
        ulong state=17;
        for(int i=0;i<8192;i++){
            state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
            yield return state;
        }
    }

    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var block=new MemoryStream();
        using var writer=new BinaryWriter(block);
        int count=0;
        void Record(byte status,byte[] value){
            count++;
            writer.Write(checked((short)(value.Length+1)));
            writer.Write(status);
            writer.Write(value);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }
        void Write(Action<Biser.Encoder> action){
            var e=new Biser.Encoder();
            byte status=0;
            try{action(e);}
            catch(NullReferenceException){status=1;}
            catch(Exception ex) when(ex.GetType()==typeof(Exception)&&ex.Message.StartsWith("Biser.Encoder.JSAdd(long) value is out of range")){status=2;}
            Record(status,e.Encode());
        }
        void Serialize(string name,Action<Biser.Encoder,ulong> action){
            foreach(var n in Values())Write(e=>action(e,n));
            Flush(name+"-write");
        }
        Serialize("Int32",(e,n)=>e.JSAdd((int)n));
        Serialize("UInt32",(e,n)=>e.JSAdd((uint)n));
        Serialize("Int64",(e,n)=>e.JSAdd((long)n));
        Serialize("UInt64",(e,n)=>e.JSAdd(n));
        Serialize("Boolean",(e,n)=>e.JSAdd((n&1)!=0));
        Serialize("Single",(e,n)=>e.JSAdd(BitConverter.UInt32BitsToSingle((uint)n)));
        Serialize("Double",(e,n)=>e.JSAdd(BitConverter.UInt64BitsToDouble(n)));
        Serialize("Decimal",(e,n)=>e.JSAdd(new decimal((int)n,(int)(n>>32),(int)~n,(n&1)!=0,(byte)(n%29))));
        Write(e=>e.JSAdd((Biser.IJSEncoder)null));
        Serialize("Object",(e,n)=>e.JSAdd(new Message((uint)n)));
        Write(e=>e.JSAdd((byte[])null));
        Write(e=>e.JSAdd(Array.Empty<byte>()));
        Serialize("ByteArray",(e,n)=>e.JSAdd(BitConverter.GetBytes(n)));

        static string Text(ulong n)=>new string(new char[]{(char)n,(char)(n>>16),(char)(n>>32),(char)(n>>48)});
        static string LongText(int n)=>new string(Enumerable.Range(0,n).Select(i=>(char)(i*13)).ToArray());
        int[] sizes=[0,1,2,63,64,127,128,255,8192];
        Write(e=>e.JSAdd((string)null));
        foreach(int n in sizes)Write(e=>e.JSAdd(LongText(n)));
        Serialize("String",(e,n)=>e.JSAdd(Text(n)));
        static DateTime Date(ulong n)=>new DateTime((long)(n%3155378976000000000UL),DateTimeKind.Utc);
        foreach(long t in EpochTicks)Write(e=>e.JSAdd(new DateTime(t,DateTimeKind.Utc)));
        foreach(int offset in new[]{-840,-90,0,60,345,840}){
            var local=new DateTime(621355968000005000L,DateTimeKind.Unspecified);
            var utc=new DateTimeOffset(local,TimeSpan.FromMinutes(offset)).UtcDateTime;
            Write(e=>e.JSAdd(utc));
        }
        Serialize("DateTime",(e,n)=>e.JSAdd(Date(n)));

        void Read(byte[] data,Func<Biser.Decoder,byte[]> get){
            var d=new Biser.Decoder(data);
            byte status;
            byte[] result=null;
            try{result=get(d);status=(byte)(result==null?0:1);}
            catch(NullReferenceException){status=2;}
            catch(ArgumentOutOfRangeException){status=3;}
            catch(ArgumentException e) when(e.GetType()==typeof(ArgumentException)){status=4;}
            catch(OverflowException){status=5;}
            catch(FormatException){status=6;}
            byte a=0,b=0;
            if(data!=null){a=d.GetByte();b=d.GetByte();}
            Record(status,[a,b,..(result??[])]);
        }
        void Raw(string name,Func<Biser.Decoder,byte[]> get,Func<ulong,byte[]> data){
            Read(null,get);
            Read([],get);
            for(int i=0;i<=255;i++)Read([(byte)i],get);
            foreach(var n in Values())Read(data(n),get);
            Flush(name+"-read");
        }
        Raw("Long",d=>BitConverter.GetBytes(d.JSGetLong()),n=>[..Biser.GetVarintBytes((long)n),165,90]);
        Raw("Bool",d=>[d.JSGetBool()?(byte)1:(byte)0],n=>[(byte)n,165,90]);
        for(int n=2;n<9;n++)Read(new byte[n],d=>BitConverter.GetBytes(d.JSGetDouble()));
        Raw("Double",d=>BitConverter.GetBytes(d.JSGetDouble()),n=>[(byte)n,..BitConverter.GetBytes(n),165,90]);
        foreach(var n in new long[]{-1,0,1,2,3,2147483648,4294967296,4294967297})
            Read([..Biser.GetVarintBytes(n),7,8],d=>d.JSGetByteArray());
        Raw("ByteArray",d=>d.JSGetByteArray(),n=>[16,..BitConverter.GetBytes(n),165,90]);
        static byte[] Time(Biser.Decoder d)=>BitConverter.GetBytes(d.JSGetDate().Ticks);
        foreach(long t in EpochTicks)Read(new Biser.Encoder().JSAdd(new DateTime(t,DateTimeKind.Utc)).Encode(),Time);
        foreach(long v in Bounds)Read(Biser.GetVarintBytes(v),Time);
        Raw("Date",Time,n=>[..new Biser.Encoder().JSAdd(Date(n)).Encode(),165,90]);
        static byte[] Units(Biser.Decoder d)=>d.JSGetString()?.SelectMany(c=>BitConverter.GetBytes((ushort)c)).ToArray();
        foreach(int n in sizes)Read(new Biser.Encoder().JSAdd(LongText(n)).Encode(),Units);
        Raw("String",Units,n=>[..new Biser.Encoder().JSAdd(Text(n)).Encode(),165,90]);
    }
}
