using System.Buffers.Binary;
using System.Text;
using B=DBreeze.Utils.BytesProcessing;

// Vary one disjoint 16-bit word at a time, then each byte with different
// backgrounds. Readers see raw little-endian input, independent of writers.
static class WideFields
{
    static IEnumerable<ulong> Words(int width)
    {
        for(int shift=0;shift<width*8;shift+=16)
            for(ulong word=0;word<65536;word++)
                yield return word<<shift;
        foreach(ulong background in new ulong[]{ulong.MaxValue,0x55AA55AA55AA55AA})
            for(int shift=0;shift<width*8;shift+=8)
                for(ulong value=0;value<256;value++)
                    yield return (background & ~(255UL<<shift)) | (value<<shift);
    }

    public static void Run()
    {
        using var output=new BinaryWriter(new BufferedStream(Console.OpenStandardOutput(),1<<20));
        void Signatures(params Delegate[] ops)
        {
            foreach(var op in ops)
            {
                if(op.Method.DeclaringType!=typeof(B))throw new InvalidDataException();
                output.Write(Encoding.ASCII.GetBytes(op.Method.ToString()+"\n"));
            }
        }
        void Check<T>(int width,Func<ulong,T> from,Func<T,ulong> bits,
                Func<T,byte[]> write,Func<T?,byte[]> writeOpt,Func<byte[],T> read,
                Func<byte[],T?> readOpt) where T:struct
        {
            Signatures(write,writeOpt,read,readOpt);
            var input=new byte[width];
            var marked=new byte[width+1];
            var word=new byte[8];
            output.Write(writeOpt(null));
            int i=0;
            foreach(ulong raw in Words(width))
            {
                var value=from(raw);
                output.Write(write(value));
                output.Write(writeOpt(value));
                BinaryPrimitives.WriteUInt64LittleEndian(word,raw);
                Array.Copy(word,input,width);
                input.CopyTo(marked,1);
                marked[0]=(byte)(1+i++%255);
                output.Write(bits(read(input)));
                output.Write(bits(readOpt(marked).Value));
            }
        }
        Check<int>(4,x=>(int)x,v=>(uint)v,B.To_4_bytes_array_BigEndian,B.To_5_bytes_array_BigEndian,B.To_Int32_BigEndian,B.To_Int32_BigEndian_NULL);
        Check<uint>(4,x=>(uint)x,v=>v,B.To_4_bytes_array_BigEndian,B.To_5_bytes_array_BigEndian,B.To_UInt32_BigEndian,B.To_UInt32_BigEndian_NULL);
        Check<int>(4,x=>(int)x,v=>(uint)v,B.To_4_bytes_array_LittleEndian,B.To_5_bytes_array_LittleEndian,B.To_Int32_LittleEndian,B.To_Int32_LittleEndian_NULL);
        Check<uint>(4,x=>(uint)x,v=>v,B.To_4_bytes_array_LittleEndian,B.To_5_bytes_array_LittleEndian,B.To_UInt32_LittleEndian,B.To_UInt32_LittleEndian_NULL);
        Check<long>(8,x=>(long)x,v=>(ulong)v,B.To_8_bytes_array_BigEndian,B.To_9_bytes_array_BigEndian,B.To_Int64_BigEndian,B.To_Int64_BigEndian_NULL);
        Check<ulong>(8,x=>x,v=>v,B.To_8_bytes_array_BigEndian,B.To_9_bytes_array_BigEndian,B.To_UInt64_BigEndian,B.To_UInt64_BigEndian_NULL);
        Check<long>(8,x=>(long)x,v=>(ulong)v,B.To_8_bytes_array_LittleEndian,B.To_9_bytes_array_LittleEndian,B.To_Int64_LittleEndian,B.To_Int64_LittleEndian_NULL);
        Check<ulong>(8,x=>x,v=>v,B.To_8_bytes_array_LittleEndian,B.To_9_bytes_array_LittleEndian,B.To_UInt64_LittleEndian,B.To_UInt64_LittleEndian_NULL);
        Signatures((Func<DateTime,byte[]>)B.To_8_bytes_array,(Func<DateTime?,byte[]>)B.To_9_bytes_array,
            (Func<byte[],DateTime>)B.To_DateTime,(Func<byte[],DateTime?>)B.To_DateTime_NULL,
            (Func<DateTime,byte[]>)B.To_8_bytes_array_zCompatibility,(Func<byte[],DateTime>)B.To_DateTime_zCompatibility);
        output.Write(B.To_9_bytes_array((DateTime?)null));
        const ulong limit=3155378976000000000;
        int j=0;
        foreach(ulong n in Words(8).Concat(new ulong[]{0UL,1,limit-2,limit-1,limit,limit+1,1UL<<63,ulong.MaxValue}))
        {
            var date=new DateTime((long)(n%limit),(DateTimeKind)(j%3));
            output.Write(B.To_8_bytes_array(date));
            output.Write(B.To_9_bytes_array(date));
            output.Write(B.To_8_bytes_array_zCompatibility(date));
            var plain=new byte[8];
            var legacy=new byte[8];
            var marked=new byte[9];
            BinaryPrimitives.WriteUInt64BigEndian(plain,n);
            BinaryPrimitives.WriteUInt64BigEndian(legacy,n^(1UL<<63));
            marked[0]=(byte)(1+j++%255);
            plain.CopyTo(marked,1);
            void Stamp(Func<DateTime> op)
            {
                try{
                    var value=op();
                    if(value.Kind!=DateTimeKind.Unspecified)throw new InvalidDataException();
                    output.Write(value.Ticks);
                }
                catch(ArgumentOutOfRangeException){output.Write(-1L);}
            }
            Stamp(()=>B.To_DateTime(plain));
            Stamp(()=>B.To_DateTime_NULL(marked).Value);
            Stamp(()=>B.To_DateTime_zCompatibility(legacy));
        }

        Signatures((Func<byte[],ulong>)B.DynamicLength_To_UInt64_BigEndian);
        for(int len=0;len<=256;len++)
        {
            byte[] data=new byte[len];
            output.Write(B.DynamicLength_To_UInt64_BigEndian(data));
            Array.Fill(data,(byte)255);
            output.Write(B.DynamicLength_To_UInt64_BigEndian(data));
            for(int k=0;k<len;k++)data[k]=(byte)k;
            output.Write(B.DynamicLength_To_UInt64_BigEndian(data));
            for(int k=0;k<len;k++){
                Array.Clear(data);
                data[k]=255;
                output.Write(B.DynamicLength_To_UInt64_BigEndian(data));
            }
        }
    }
}
