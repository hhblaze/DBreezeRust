using B = DBreeze.Utils.BytesProcessing;
using System.Text;

// A null array, an empty array and a zero presence flag are three
// different inputs. Compare exact exception types as well as payloads.
static class ScalarArrays {
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        void Test<T>(Func<byte[],T> method, Func<T,ulong?> bits,Func<T,ulong> upperBits=null){
            var info=method.Method;
            if(info.DeclaringType!=typeof(B))throw new InvalidOperationException(info.Name);
            output.Write(Encoding.ASCII.GetBytes($"{info}\n"));
            void Observe(byte[] input){
                byte tag=0;
                ulong value=0,upper=0;
                try {
                    var field=method(input);
                    var n=bits(field);
                    if(n.HasValue){
                        value=n.Value;
                        if(upperBits!=null)upper=upperBits(field);
                    }
                    else tag=1;
                }catch(IndexOutOfRangeException){tag=2;}
                 catch(NullReferenceException){tag=3;}
                 catch(ArgumentNullException){tag=4;}
                 catch(ArgumentOutOfRangeException){tag=5;}
                 catch(OverflowException){tag=6;}
                 catch(ArgumentException){tag=7;}
                output.WriteByte(tag);
                Span<byte> bytes=stackalloc byte[8];
                System.Buffers.Binary.BinaryPrimitives.WriteUInt64LittleEndian(bytes,value);
                output.Write(bytes);
                if(upperBits!=null){
                    System.Buffers.Binary.BinaryPrimitives.WriteUInt64LittleEndian(bytes,upper);
                    output.Write(bytes);
                }
            }
            Observe(null);
            for(int len=0;len<=17;len++){
                var input=new byte[len];
                for(int seed=0;seed<256;seed++){
                    for(int i=0;i<len;i++)input[i]=(byte)(seed+i*173);
                    Observe(input);
                }
            }
            foreach(int len in new[]{31,256,4095,4096,65535,65536,1048577}){
                byte[] input=new byte[len];
                foreach(byte b in new byte[]{0,1,128,255}){
                    Array.Fill(input,b);
                    Observe(input);
                }
            }
            if(upperBits!=null){
                // Enumerate the service bytes for both signs and three coefficients.
                foreach(byte sign in new byte[]{0,128})
                foreach(byte fill in new byte[]{0,0x33,255}){
                    var data=new byte[typeof(T)==typeof(decimal)?15:16];
                    Array.Fill(data,fill);
                    data[0]=1;
                    data[^15]=sign;
                    for(int i=0;i<65536;i++){
                        data[^2]=(byte)(i>>8);
                        data[^1]=(byte)i;
                        Observe(data);
                    }
                }
            }
            if(info.Name==nameof(B.To_Char)){
                var input=new byte[4];
                // Every pair and every possible fourth byte with a high surrogate.
                for(int high=0xd800;high<0xdc00;high++){
                    input[0]=(byte)high;
                    input[1]=(byte)(high>>8);
                    for(int low=0xdc00;low<=0xdfff;low++){
                        input[2]=(byte)low;
                        input[3]=(byte)(low>>8);
                        Observe(input);
                    }
                    input[2]=0x55;
                    for(int i=0;i<256;i++){
                        input[3]=(byte)i;
                        Observe(input);
                    }
                }
            }
        }
        Test<bool>(B.To_Bool,x=>x?1UL:0UL);
        Test<bool?>(B.To_Bool_NULL,x=>x.HasValue?(x.Value?1UL:0UL):null);
        Test<char>(B.To_Char,x=>x);
        Test<char?>(B.To_Char_NULL,x=>x);
        Test<byte>(B.To_Byte,x=>x);
        Test<byte?>(B.To_Byte_NULL,x=>x);
        Test<sbyte>(B.To_SByte,x=>(byte)x);
        Test<sbyte?>(B.To_SByte_NULL,x=>(byte?)x);
        Test<short>(B.To_Int16_BigEndian,x=>(ushort)x);
        Test<short?>(B.To_Int16_BigEndian_NULL,x=>(ushort?)x);
        Test<ushort>(B.To_UInt16_BigEndian,x=>(ushort)x);
        Test<ushort?>(B.To_UInt16_BigEndian_NULL,x=>(ushort?)x);
        Test<short>(B.To_Int16_LittleEndian,x=>(ushort)x);
        Test<short?>(B.To_Int16_LittleEndian_NULL,x=>(ushort?)x);
        Test<ushort>(B.To_UInt16_LittleEndian,x=>(ushort)x);
        Test<ushort?>(B.To_UInt16_LittleEndian_NULL,x=>(ushort?)x);
        Test<int>(B.To_Int32_BigEndian,x=>(uint)x);
        Test<int?>(B.To_Int32_BigEndian_NULL,x=>(uint?)x);
        Test<uint>(B.To_UInt32_BigEndian,x=>(uint)x);
        Test<uint?>(B.To_UInt32_BigEndian_NULL,x=>(uint?)x);
        Test<int>(B.To_Int32_LittleEndian,x=>(uint)x);
        Test<int?>(B.To_Int32_LittleEndian_NULL,x=>(uint?)x);
        Test<uint>(B.To_UInt32_LittleEndian,x=>(uint)x);
        Test<uint?>(B.To_UInt32_LittleEndian_NULL,x=>(uint?)x);
        Test<long>(B.To_Int64_BigEndian,x=>(ulong)x);
        Test<long?>(B.To_Int64_BigEndian_NULL,x=>(ulong?)x);
        Test<ulong>(B.To_UInt64_BigEndian,x=>(ulong)x);
        Test<ulong?>(B.To_UInt64_BigEndian_NULL,x=>(ulong?)x);
        Test<long>(B.To_Int64_LittleEndian,x=>(ulong)x);
        Test<long?>(B.To_Int64_LittleEndian_NULL,x=>(ulong?)x);
        Test<ulong>(B.To_UInt64_LittleEndian,x=>(ulong)x);
        Test<ulong?>(B.To_UInt64_LittleEndian_NULL,x=>(ulong?)x);
        Test<float>(B.To_Float_BigEndian,x=>BitConverter.SingleToUInt32Bits(x));
        Test<float?>(B.To_Float_BigEndian_NULL,x=>x.HasValue?BitConverter.SingleToUInt32Bits(x.Value):null);
        Test<double>(B.To_Double_BigEndian,x=>BitConverter.DoubleToUInt64Bits(x));
        Test<double?>(B.To_Double_BigEndian_NULL,x=>x.HasValue?BitConverter.DoubleToUInt64Bits(x.Value):null);
        Test<DateTime>(B.To_DateTime,x=>(ulong)x.Ticks);
        Test<DateTime?>(B.To_DateTime_NULL,x=>(ulong?)x?.Ticks);
        Test<DateTime>(B.To_DateTime_zCompatibility,x=>(ulong)x.Ticks);
        Test<ulong>(B.DynamicLength_To_UInt64_BigEndian,x=>x);
        static ulong Word(decimal v,int i){
            Span<int> b=stackalloc int[4];
            decimal.GetBits(v,b);
            return ((ulong)(uint)b[i+1]<<32)|(uint)b[i];
        }
        Test<decimal>(B.To_Decimal_BigEndian,x=>Word(x,0),x=>Word(x,2));
        Test<decimal?>(B.To_Decimal_BigEndian_NULL,x=>x.HasValue?Word(x.Value,0):null,x=>Word(x.Value,2));
    }
}
