using System.Text;
using DBreeze.Utils;

// Keep malformed byte-array lengths small. Read the next two bytes even
// after an exception to catch cursor position changes.
static class BinaryFields
{
    static IEnumerable<ulong> Values(){
        for(ulong n=0;n<256;n++){yield return n;yield return ~n;}
        for(int i=0;i<64;i++){
            ulong x=1UL<<i;
            yield return x-1;yield return x;yield return x+1;yield return ~x;yield return ulong.MaxValue-x+1;
        }
        ulong state=17;
        for(int i=0;i<16384;i++){
            state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
            yield return state;
        }
    }
    static readonly byte[][] Extras=[
        [0,0,9,10],
        [0,2,7],
        [0,3,7,8],
        [0,2,7,8,90,91],
        [2,9,10],
        [3,9,10],
        [128,0,42,99,4],
        [129,0,42,99],
        [130,0,3,4,5],
        [0,0,1,2,3],
        [0,1,255,1,2],
        [0,2,195,169,80,81],
        [0,3,237,160,128,80],
        [0,4,240,159,144,157,83],
        [0,4,97,98,99,100],
        [0,0,2,195,169,80],
        [0,0,4,240,159,144,157,83],
        [0,0,0,3,4,5],
        [0,0,0,0,3,4,5],
        [0,0,0,0,0,0],
        [2,129,130],
        [2,128,128,1,2,3],
        [1,128,128,128,128,128,128,128,128,128,1],
        [0,255,255,255,255,15,7,9],
        [0,255,255,255,255,31,9],
        [0,0,255,255,255,255,15,7,9],
        [255,255,255,255,255,255,255,255,255,255,1,7,8],
        [128,128,128,128,128,128,128,128,128,2,7,8],
        [128,128,128,128,128,128,128,128,128,128,128,128,1,99,66],
        [128,128,128,128,128,128,128,128,128,128,128,128,128,128,128],
        [0,128,128,128,128,128,128,128,128,128,2,7,8],
        [0,128,128,128,128,128,128,128,128,128,128,1,7,8],
    ];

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
        void Probe(string label,Func<ulong,byte[]> write,Func<Biser.Decoder,byte[]> read,bool nullable=false){
            var fields=new List<byte[]>();
            if(nullable)fields.Add([1]);
            if(write!=null){
                foreach(var n in Values())fields.Add(write(n));
                foreach(var field in fields)Record(field);
                Flush(label+"-write");
            }
            void Raw(byte[] bytes){
                var decoder=new Biser.Decoder(bytes);
                byte status;
                byte[] result=null;
                try{result=read(decoder);status=(byte)(result==null?0:1);}
                catch(NullReferenceException){status=2;}
                catch(IndexOutOfRangeException){status=3;}
                catch(ArgumentNullException){status=5;}
                catch(ArgumentOutOfRangeException){status=6;}
                catch(ArgumentException e) when(e.GetType()==typeof(ArgumentException)){status=4;}
                catch(OverflowException){status=7;}
                catch(FormatException){status=8;}
                byte a=0,b=0;
                if(bytes!=null){a=decoder.GetByte();b=decoder.GetByte();}
                Record([status,a,b,..(result??[])]);
            }
            foreach(var field in fields)Raw([..field,165,90]);
            Raw(null);
            Raw([]);
            for(int i=0;i<256;i++)Raw([(byte)i]);
            // Two bytes can never leave a payload after a tag and length.
            for(int i=0;i<65536;i++)Raw([(byte)i,(byte)(i>>8)]);
            foreach(var sample in Extras)Raw(sample);
            Flush(label+"-read");
        }
        void Pair<T>(string label,Func<ulong,T> value,Func<T,byte[]> write,Func<T?,byte[]> writeOptional,
            Func<Biser.Decoder,T> read,Func<Biser.Decoder,T?> readOptional,Func<T,byte[]> bytes) where T:struct{
            Probe(label,n=>write(value(n)),d=>bytes(read(d)));
            if(!writeOptional(null).SequenceEqual(new byte[]{1}))throw new InvalidDataException(label);
            Probe(label+"-nullable",n=>writeOptional(value(n)),d=>readOptional(d) is T v?bytes(v):null,true);
        }
        Pair<bool>("Bool",n=>(n&1)!=0,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetBool(),d=>d.GetBool_NULL(),b=>[b?(byte)1:(byte)0]);
        Pair<byte>("Byte",n=>(byte)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetByte(),d=>d.GetByte_NULL(),b=>[b]);
        Pair<sbyte>("SByte",n=>(sbyte)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetSByte(),d=>d.GetSByte_NULL(),b=>[(byte)b]);
        Pair<short>("Short",n=>(short)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetShort(),d=>d.GetShort_NULL(),BitConverter.GetBytes);
        Pair<ushort>("UShort",n=>(ushort)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetUShort(),d=>d.GetUShort_NULL(),BitConverter.GetBytes);
        Pair<int>("Int",n=>(int)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetInt(),d=>d.GetInt_NULL(),BitConverter.GetBytes);
        Pair<uint>("UInt",n=>(uint)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetUInt(),d=>d.GetUInt_NULL(),BitConverter.GetBytes);
        Pair<long>("Long",n=>(long)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetLong(),d=>d.GetLong_NULL(),BitConverter.GetBytes);
        Pair<ulong>("ULong",n=>(ulong)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetULong(),d=>d.GetULong_NULL(),BitConverter.GetBytes);
        Pair<float>("Float",n=>BitConverter.UInt32BitsToSingle((uint)n),
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetFloat(),d=>d.GetFloat_NULL(),BitConverter.GetBytes);
        Pair<double>("Double",n=>BitConverter.UInt64BitsToDouble(n),
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetDouble(),d=>d.GetDouble_NULL(),BitConverter.GetBytes);
        Pair<DateTime>("DateTime",n=>new DateTime((long)(n%3155378976000000000UL)),
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetDateTime(),d=>d.GetDateTime_NULL(),v=>BitConverter.GetBytes(v.Ticks));
        Pair<decimal>("Decimal",n=>new decimal((int)n,(int)(n>>32),(int)~n,(n&1)!=0,(byte)(n%29)),
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetDecimal(),d=>d.GetDecimal_NULL(),v=>decimal.GetBits(v).SelectMany(BitConverter.GetBytes).ToArray());
        Pair<Guid>("Guid",n=>new Guid([..BitConverter.GetBytes(n),..BitConverter.GetBytes(~n)]),
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetGuid(),d=>d.GetGuid_NULL(),v=>v.ToByteArray());
        Pair<char>("Char",n=>(char)n,
            v=>new Biser.Encoder().Add(v).Encode(),v=>new Biser.Encoder().Add(v).Encode(),
            d=>d.GetChar(),d=>d.GetChar_NULL(),v=>BitConverter.GetBytes((ushort)v));
        if(new Biser.Encoder().Add((string)null).Add((byte[])null).Encode() is not [1,1])
            throw new InvalidDataException("Null reference encoding");
        Probe("String",n=>new Biser.Encoder().Add(n==0?"":new string(new char[]{(char)n,(char)(n>>16),(char)(n>>32),(char)(n>>48)})).Encode(),
            d=>d.GetString() is string s?Encoding.Unicode.GetBytes(s):null,true);
        Probe("ByteArray",n=>new Biser.Encoder().Add(n==0?Array.Empty<byte>():BitConverter.GetBytes(n)).Encode(),d=>d.GetByteArray(),true);
        Probe("CheckNull",null,d=>[d.CheckNull()?(byte)1:(byte)0]);
    }
}
