using B=DBreeze.Utils.BytesProcessing;
using System.Text;

// Emit direct DLL results in input order. For reads, enumerate every
// byte string of the exact field width, including noncanonical markers.
static class SmallFields {
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        void Header(Delegate operation,int count,int width) {
            var method=operation.Method;
            if(method.DeclaringType!=typeof(B))throw new InvalidOperationException(method.Name);
            output.Write(Encoding.ASCII.GetBytes($"{method}\t{count}\t{width}\n"));
        }
        void Fields<T>(int width,int count,Func<int,T> sample,Func<T,int> bits,
                Func<T,byte[]> write,Func<T?,byte[]> writeOpt,
                Func<byte[],T> read,Func<byte[],T?> readOpt) where T:struct {
            int nullableWidth=typeof(T)==typeof(bool)?width:width+1;
            void Emit(byte[] b,int required){
                if(b.Length!=required)throw new InvalidDataException(typeof(T).Name);
                output.Write(b);
            }
            Header(write,count,width);
            for(int i=0;i<count;i++)Emit(write(sample(i)),width);
            Header(writeOpt,count+1,nullableWidth);
            Emit(writeOpt(null),nullableWidth);
            for(int i=0;i<count;i++)Emit(writeOpt(sample(i)),nullableWidth);
            // Encode the decoded value independently as u16. Reserve
            // 0x10000 as the out-of-range value for a missing scalar.
            void Scan(int size,bool optional){
                byte[] arg=new byte[size];
                int limit=1<<(8*size);
                Header(optional?(Delegate)readOpt:read,limit,3);
                for(int i=0;i<limit;i++){
                    arg[0]=(byte)i;
                    if(size>1)arg[1]=(byte)(i>>8);
                    if(size>2)arg[2]=(byte)(i>>16);
                    T? value=optional?readOpt(arg):read(arg);
                    int n=value.HasValue?bits(value.Value):65536;
                    output.WriteByte((byte)n);
                    output.WriteByte((byte)(n>>8));
                    output.WriteByte((byte)(n>>16));
                }
                // Follow the exact domain with a separate width test. Report
                // a rejected input as 0x10001, distinct from null and false.
                void Edge(byte[] input){
                    int n;
                    try{
                        T? value=optional?readOpt(input):read(input);
                        n=value.HasValue?bits(value.Value):65536;
                    } catch(IndexOutOfRangeException){n=65537;}
                    output.WriteByte((byte)n);
                    output.WriteByte((byte)(n>>8));
                    output.WriteByte((byte)(n>>16));
                }
                Edge(Array.Empty<byte>());
                for(int len=1;len<=5;len++){
                    if(len==size)continue;
                    byte[] input=new byte[len];
                    int variants=len<=2?1:3;
                    for(int tail=0;tail<variants;tail++){
                        if(len>2)Array.Fill(input,(byte)(tail==0?0:tail==1?255:220),2,len-2);
                        for(int i=0;i<(len==1?256:65536);i++){
                            input[0]=(byte)i;
                            if(len>=2)input[1]=(byte)(i>>8);
                            Edge(input);
                        }
                    }
                }
            }
            Scan(width,false);
            Scan(nullableWidth,true);
        }
        Fields<bool>(1,2,i=>i==1,x=>x?1:0,B.To_1_byte_array,B.To_1_byte_array,B.To_Bool,B.To_Bool_NULL);
        Fields<byte>(1,256,i=>(byte)i,x=>x,B.To_1_byte_array,B.To_2_byte_array,B.To_Byte,B.To_Byte_NULL);
        Fields<sbyte>(1,256,i=>(sbyte)i,x=>(ushort)x,B.To_1_byte_array,B.To_2_byte_array,B.To_SByte,B.To_SByte_NULL);
        Fields<short>(2,65536,i=>(short)i,x=>(ushort)x,B.To_2_bytes_array_BigEndian,B.To_3_bytes_array_BigEndian,B.To_Int16_BigEndian,B.To_Int16_BigEndian_NULL);
        Fields<ushort>(2,65536,i=>(ushort)i,x=>x,B.To_2_bytes_array_BigEndian,B.To_3_bytes_array_BigEndian,B.To_UInt16_BigEndian,B.To_UInt16_BigEndian_NULL);
        Fields<short>(2,65536,i=>(short)i,x=>(ushort)x,B.To_2_bytes_array_LittleEndian,B.To_3_bytes_array_LittleEndian,B.To_Int16_LittleEndian,B.To_Int16_LittleEndian_NULL);
        Fields<ushort>(2,65536,i=>(ushort)i,x=>x,B.To_2_bytes_array_LittleEndian,B.To_3_bytes_array_LittleEndian,B.To_UInt16_LittleEndian,B.To_UInt16_LittleEndian_NULL);
        Fields<char>(2,65536,i=>(char)i,x=>x,B.To_2_byte_array,B.To_3_byte_array,B.To_Char,B.To_Char_NULL);
    }
}
