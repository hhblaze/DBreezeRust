using DBreeze;
using System.Text;
using B = DBreeze.Utils.BytesProcessing;

static class ByteFields
{
    static string Hex(byte[] value) => value==null ? "-" : Convert.ToHexString(value);

    // Check both the raw field and the value read back. The prefix readers
    // and the fixed-width nullable readers have different size rules.
    static void Scalar<T>(T value,Func<T,byte[]> write,Func<byte[],T> read,
        Func<T?,byte[]> writeNullable,Func<byte[],T?> readNullable) where T:struct
    {
        byte[] field=write(value);
        byte[] option=writeNullable(value);
        byte[] empty=writeNullable(null);
        T decoded=read(field);
        if(!decoded.Equals(read([..field,0x55])) || !decoded.Equals(readNullable(option))
            || readNullable(empty)!=null || readNullable(null)!=null
            || readNullable(option[..^1])!=null || readNullable([..option,0])!=null)
            throw new InvalidDataException("Field width "+typeof(T));
        byte[] alternate=(byte[])option.Clone();
        alternate[0]=0xff;
        T? marked=readNullable(alternate);
        if(typeof(T)==typeof(bool)?!false.Equals(marked):!decoded.Equals(marked))
            throw new InvalidDataException("Marker "+typeof(T));
        Console.WriteLine($"field {Hex(field)} {Hex(option)} {Hex(empty)} {Hex(write(decoded))}");
    }

    static void NumericFields()
    {
        static void Float(float v){
            var field=B.To_4_bytes_array_BigEndian(v);
            float result=B.To_Float_BigEndian(field);
            Console.WriteLine($"single {Hex(field)} {BitConverter.SingleToUInt32Bits(result):X8}");
        }
        static void Double(double v){
            var field=B.To_9_bytes_array_BigEndian(v);
            double result=B.To_Double_BigEndian(field);
            Console.WriteLine($"double {Hex(field)} {BitConverter.DoubleToUInt64Bits(result):X16}");
        }
        static void DecimalBits(decimal v){
            var field=B.To_15_bytes_array_BigEndian(v);
            var nullable=B.To_16_bytes_array_BigEndian((decimal?)v);
            decimal result=B.To_Decimal_BigEndian(field);
            int[] words=decimal.GetBits(result);
            if(!decimal.GetBits(v).SequenceEqual(words) ||
                !decimal.GetBits(B.To_Decimal_BigEndian_NULL(nullable).Value).SequenceEqual(words))
                throw new InvalidDataException($"Decimal normalization {v}");
            Console.WriteLine($"decimal {Hex(field)} {Hex(nullable)}");
        }
        foreach(float v in new[]{0f,-0f,float.Epsilon,-float.Epsilon,float.MaxValue,float.MinValue,0.1f,1.2345675f}) Float(v);
        foreach(double v in new[]{0d,-0d,double.Epsilon,-double.Epsilon,double.MaxValue,double.MinValue,0.1d,1.234567890123455d}) Double(v);
        foreach(byte scale in new byte[]{0,1,7,8,9,16,24,28})
        foreach(bool neg in new[]{false,true}){
            DecimalBits(new decimal(0,0,0,neg,scale));
            DecimalBits(new decimal(-1,-1,-1,neg,scale));
        }
        // Verify non-padded mantissas in previously encoded fields.
        foreach(ulong part in new ulong[]{0,1,10,1234,10000000,(1UL<<56)-1}){
            var bytes=B.To_8_bytes_array_BigEndian(part);
            var data=B.Concat(new byte[]{0x81,0x44},bytes[1..]);
            Console.WriteLine($"mantissa {BitConverter.DoubleToUInt64Bits(B.To_Double_BigEndian(data)):X16}");
        }
        foreach(uint part in new uint[]{0,1,10,1234,10000000,(1u<<24)-1}){
            var data=B.To_4_bytes_array_BigEndian(part);
            data[0]=0xad;
            Console.WriteLine($"mantissa {BitConverter.SingleToUInt32Bits(B.To_Float_BigEndian(data)):X8}");
        }

        ulong state=0x3333333312345678;
        ulong Next(){
            state^=state<<13;
            state^=state>>7;
            state^=state<<17;
            return state;
        }
        for(int i=0;i<512;i++){
            uint f=(uint)Next();
            ulong d=Next();
            if((f&0x7f800000)==0x7f800000) f^=1u<<23;
            if((d&0x7ff0000000000000)==0x7ff0000000000000) d^=1UL<<52;
            Float(BitConverter.UInt32BitsToSingle(f));
            Double(BitConverter.UInt64BitsToDouble(d));
            DecimalBits(new decimal((int)Next(),(int)Next(),(int)Next(),(i&1)==1,(byte)(i%29)));
        }
        decimal power=1m;
        for(int n=0;n<29;n++){
            DecimalBits(power-1);
            DecimalBits(power);
            DecimalBits(power+1);
            if(n!=28)power*=10;
        }
    }

    public static void Run()
    {
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        NumericFields();
        foreach(ulong seed in new ulong[]{0,1,2,127,128,255,256,32767,32768,65535,65536,2147483647,2147483648,
            4294967295,0x7654321089abcdef,1UL<<63,ulong.MaxValue}){
            unchecked {
                Scalar<byte>((byte)seed, B.To_1_byte_array, B.To_Byte, B.To_2_byte_array, B.To_Byte_NULL);
                Scalar<sbyte>((sbyte)seed, B.To_1_byte_array, B.To_SByte, B.To_2_byte_array, B.To_SByte_NULL);
                Scalar<ushort>((ushort)seed, B.To_2_bytes_array_BigEndian, B.To_UInt16_BigEndian, B.To_3_bytes_array_BigEndian, B.To_UInt16_BigEndian_NULL);
                Scalar<short>((short)seed, B.To_2_bytes_array_BigEndian, B.To_Int16_BigEndian, B.To_3_bytes_array_BigEndian, B.To_Int16_BigEndian_NULL);
                Scalar<uint>((uint)seed, B.To_4_bytes_array_BigEndian, B.To_UInt32_BigEndian, B.To_5_bytes_array_BigEndian, B.To_UInt32_BigEndian_NULL);
                Scalar<int>((int)seed, B.To_4_bytes_array_BigEndian, B.To_Int32_BigEndian, B.To_5_bytes_array_BigEndian, B.To_Int32_BigEndian_NULL);
                Scalar<ulong>(seed, B.To_8_bytes_array_BigEndian, B.To_UInt64_BigEndian, B.To_9_bytes_array_BigEndian, B.To_UInt64_BigEndian_NULL);
                Scalar<long>((long)seed, B.To_8_bytes_array_BigEndian, B.To_Int64_BigEndian, B.To_9_bytes_array_BigEndian, B.To_Int64_BigEndian_NULL);
                Scalar<bool>((seed&1)!=0, B.To_1_byte_array, B.To_Bool, B.To_1_byte_array, B.To_Bool_NULL);
                Scalar<char>((char)(seed%0xd800), B.To_2_byte_array, B.To_Char, B.To_3_byte_array, B.To_Char_NULL);
                Scalar<DateTime>(new DateTime((long)(seed%3155378976000000000UL)), B.To_8_bytes_array, B.To_DateTime, B.To_9_bytes_array, B.To_DateTime_NULL);
                Scalar<float>((long)seed/32f, B.To_4_bytes_array_BigEndian, B.To_Float_BigEndian, B.To_5_bytes_array_BigEndian, B.To_Float_BigEndian_NULL);
                Scalar<double>((long)seed/128d, B.To_9_bytes_array_BigEndian, B.To_Double_BigEndian, B.To_10_bytes_array_BigEndian, B.To_Double_BigEndian_NULL);
                Scalar<decimal>(new decimal((int)seed,(int)(seed>>32),0,(seed&1)!=0,(byte)(seed%29)), B.To_15_bytes_array_BigEndian, B.To_Decimal_BigEndian, B.To_16_bytes_array_BigEndian, B.To_Decimal_BigEndian_NULL);
            }
        }
        byte[] a=[1,2,3],b=[7,8],dest=new byte[9];
        B.CopyInside(dest,2,a);
        B.CopyInside(dest,5,a,1,2);
        B.CopyInside(dest,3,dest,2,4);
        Console.WriteLine("copy "+Hex(dest));
        byte[][] parts=[b,null,[],a];
        IList<byte[]> list=parts;
        Console.WriteLine($"concat {Hex(B.Concat((byte)2,(byte)3))} {Hex(B.Concat((byte)2,b))} {Hex(B.Concat(a,(byte)7))} {Hex(B.Concat(list))} {Hex(B.ConcatMany(a,list))} {Hex(B.ConcatMany(a,parts))}");
        object[] values=[-42,0x11223344u,"abc",b,true];
        Console.WriteLine($"to-bytes {Hex(B.ToBytes(Array.Empty<object>()))} {Hex(B.ToBytes(values))} {Hex(B.ToBytes(values[0],values[1..]))}");
        int? boxed=42;
        object[] mixed=[boxed,(decimal?)1.75m,(byte?)255,(bool?)false];
        bool rejected=false;
        try{B.ToBytes(new object[]{null});}catch(NullReferenceException){rejected=true;}
        if(!rejected)throw new InvalidDataException("Null item");
        Console.WriteLine($"boxed {Hex(B.ToBytes(mixed))} {Hex(B.ToBytes((object)null,mixed))}");
        foreach(byte[] x in new byte[][]{null,[],a,b,[1,2],[1,2,3]})
        foreach(byte[] y in new byte[][]{null,[],a,b,[1,2],[1,2,3]}){
            int index=B.IndexOfByteArray(x.AsSpan(),y.AsSpan());
            Console.WriteLine($"compare {(B._ByteArrayEquals(x,y)?1:0)} {(B.IfStringArraySmallerThen(x,y)?1:0)} {(B.IfStringArrayBiggerOrEqualThen(x,y)?1:0)} {index}");
        }
        foreach(string value in new[]{"","test","abc","я","🐝"}){
            byte[] data=Encoding.UTF8.GetBytes("abcя🐝test");
            Console.WriteLine($"index {B.indexOfStringInByteArray(data,value,Encoding.UTF8)}");
        }
        foreach(ushort unit in new ushort[]{0,1,255,0xd7ff,0xd800,0xdbff,0xdc00,0xdfff,0xe000,0xffff}){
            byte[] raw=[(byte)unit,(byte)(unit>>8)];
            Console.WriteLine($"unit {Hex(B.To_2_byte_array((char)unit))} {(int)B.To_Char(raw)} {(int)B.To_Char([..raw,0,0xdc])}");
        }
    }
}
