using B = DBreeze.Utils.BytesProcessing;
using System.Text;
using System.Buffers.Binary;

// Byte records use length 0..247, codes 248..254 are exception classes
// and 255 is a missing array. After each CopyInside record the destination
// independently, even when the reference threw.
static class ByteActions
{
    static readonly byte[][] Data = {
        null, Array.Empty<byte>(), new byte[]{0}, new byte[]{255},
        new byte[]{0,0,1}, new byte[]{1,2,3,4,5,6,7,8}, new byte[]{255,255,255,0,0}
    };
    static readonly int[] Offsets = {int.MinValue,-1,0,1,2,4,7,8,9,int.MaxValue};

    // Opt in from double-limits.ps1. Each sample has its own process.
    public static void DoubleLimit(int count){
        if(!Environment.Is64BitProcess || count is not (268435449 or 268435455 or 268435456 or 536870911 or 536870912 or 536870915))
            throw new ArgumentOutOfRangeException(nameof(count));
        var input=GC.AllocateUninitializedArray<double>(count);
        input[0]=1.25;
        input[1]=-0.0;
        input[2]=BitConverter.Int64BitsToDouble(0x7ff8000000000035L);
        input[^1]=89.125;
        try{
            var b=B.DoubleArrayToByteArray(input);
            if(b.Length>24)throw new InvalidDataException("Review Int32 lengths");
            Console.WriteLine($"{count} bytes {b.Length} [{Convert.ToHexString(b)}]");
        }
        catch(ArgumentOutOfRangeException e) when (e.ParamName == "doubleArray"){Console.WriteLine($"{count} ArgumentOutOfRangeException");}
        catch(OutOfMemoryException){Console.WriteLine($"{count} OutOfMemoryException");}
        GC.KeepAlive(input);
    }

    public static void Run()
    {
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var block=new MemoryStream();
        int count=0;
        void Value(byte[] data){
            if(data?.Length>=248)throw new InvalidDataException();
            count++;
            block.WriteByte((byte)(data?.Length??255));
            if(data!=null)block.Write(data);
        }
        void Try(Func<byte[]> operation){
            try {Value(operation());}
            catch(Exception e){
                byte tag=e.GetType().Name switch {
                    "ArgumentNullException"=>248,"ArgumentOutOfRangeException"=>249,
                    "NullReferenceException"=>250,"IndexOutOfRangeException"=>251,
                    "OverflowException"=>252,"ArgumentException"=>253,
                    _=>throw new InvalidDataException(e.ToString())
                };
                block.WriteByte(tag);
                count++;
            }
        }
        void Group(string name){
            output.Write(Encoding.ASCII.GetBytes($"{name}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }
        foreach(var x in Data){
            foreach(int n in Offsets){
                Try(()=>B.Substring(x,n));
                foreach(int len in Offsets)Try(()=>B.Substring(x,n,len));
                if(n==int.MaxValue)continue; // limit allocations
                Try(()=>B.EnlargeByteArray_BigEndian(x,n));
                Try(()=>B.EnlargeByteArray_LittleEndian(x,n));
            }
        }
        Group("slice");

        void Move(byte[] initial,int offset,byte[] source,int? start,int length,bool same){
            byte[] dst=initial?.ToArray();
            if(same)source=dst;
            Try(()=>{
                if(start.HasValue)B.CopyInside(dst,offset,source,start.Value,length);
                else B.CopyInside(dst,offset,source);
                return Array.Empty<byte>();
            });
            Value(dst);
        }
        foreach(var dest in Data)
            foreach(int offset in Offsets){
                foreach(var src in Data){
                    Move(dest,offset,src,null,0,false);
                    foreach(int start in Offsets)
                        foreach(int length in Offsets)
                            Move(dest,offset,src,start,length,false);
                }
                Move(dest,offset,null,null,0,true);
                foreach(int start in Offsets)
                    foreach(int length in Offsets)
                        Move(dest,offset,null,start,length,true);
            }
        Group("move");
        foreach(var dest in Data)
            foreach(int offset in Offsets)
                foreach(var src in Data)
                    if(offset!=int.MaxValue || src?.Length>0)
                        Try(()=>B.CopyInsideArrayCanGrow(dest,offset,src));
        Group("grow");

        for(int i=0;i<65536;i++)Value(B.Concat((byte)i,(byte)(i>>8)));
        foreach(var x in Data){
            for(int i=0;i<256;i++){
                Value(B.Concat(x,(byte)i));
                Value(B.Concat((byte)i,x));
            }
            foreach(var y in Data)Value(B.Concat(x,y));
        }
        Group("join");
        void Join(byte[][] parts){
            var list=parts?.ToList();
            Try(()=>B.Concat(list));
            foreach(var first in Data){
                Try(()=>B.ConcatMany(first,parts));
                Try(()=>B.ConcatMany(first,list));
            }
        }
        Join(null);
        Join(Array.Empty<byte[]>());
        foreach(var x in Data)
            foreach(var y in Data)
                foreach(var z in Data)
                    Join(new[]{x,y,z});
        Group("many");

        // A shared 64 KiB buffer gives logical sizes of 2^31 and 2^32.
        foreach(int length in new[]{32768,65536}){
            var parts=Enumerable.Repeat(new byte[65536],length).ToArray();
            var list=parts.ToList();
            Try(()=>B.Concat(list));
            Try(()=>B.ConcatMany(Array.Empty<byte>(),parts));
            Try(()=>B.ConcatMany(Array.Empty<byte>(),list));
        }
        Group("oversize");

        void Number(byte[] data){
            Value(B.CloneArray(data));
            Value(B.Reverse(data));
            Value(B.RemoveLeadingElement(data,0));
            Value(B.RemoveLeadingElement(data,255));
            Value(B.Get_CRC16_AsByteArray(data));
            Value(B.BytesAction_GoOneBitUp_NoArrayGrow_BigEndian(data));
            Value(B.BytesAction_GoOneBitUp_ArrayGrows_BigEndian(data));
            Value(B.BytesAction_GoOneBitDown_NoArrayGrow_BigEndian(data));
            Value(B.BytesAction_GoUpNextByteStart_NoArrayGrow_BigEndian(data,1));
            Value(B.BytesAction_GoDownNextByteStart_NoArrayGrow_BigEndian(data,1));
        }
        foreach(var x in Data)Number(x);
        for(int i=0;i<256;i++){
            Number(new[]{(byte)i});
            Value(B.ToBitArray((byte)i));
            Value(B.RemoveLeadingElement(new byte[]{(byte)i,(byte)i,(byte)~i},(byte)i));
        }
        for(int i=0;i<65536;i++)Number(new[]{(byte)i,(byte)(i>>8)});
        for(int n=0;n<=32;n++)
            foreach(byte fill in new byte[]{0,255})
                for(int pos=0;pos<=n;pos++){
                    var x=Enumerable.Repeat(fill,n).ToArray();
                    if(pos<n)x[pos]=127;
                    Number(x);
                    foreach(int offset in Offsets){
                        Value(B.BytesAction_GoUpNextByteStart_NoArrayGrow_BigEndian(x,offset));
                        Value(B.BytesAction_GoDownNextByteStart_NoArrayGrow_BigEndian(x,offset));
                    }
                }
        Group("number");

        static byte[] Raw(double[] numbers){
            var data=new byte[numbers.Length*8];
            for(int i=0;i<numbers.Length;i++)BinaryPrimitives.WriteDoubleLittleEndian(data.AsSpan(i*8),numbers[i]);
            return data;
        }
        Try(()=>B.DoubleArrayToByteArray(null));
        Try(()=>Raw(B.ByteArrayToDoubleArray(null)));
        for(int n=0;n<=129;n++){
            var bytes=Enumerable.Range(0,n).Select(i=>(byte)(i*17+n)).ToArray();
            Try(()=>Raw(B.ByteArrayToDoubleArray(bytes)));
            var values=new double[n/8];
            for(int i=0;i<values.Length;i++)
                values[i]=BinaryPrimitives.ReadDoubleLittleEndian(bytes.AsSpan(8*i));
            Value(B.DoubleArrayToByteArray(values));
        }
        for(ulong e=0;e<4096;e++)
            foreach(ulong m in new ulong[]{0,1,1UL<<51,(1UL<<52)-1}){
                ulong bits=(e<<52)|m;
                Value(B.DoubleArrayToByteArray(new[]{BitConverter.UInt64BitsToDouble(bits)}));
                Value(Raw(B.ByteArrayToDoubleArray(BitConverter.GetBytes(bits))));
            }
        Group("double");

        // Length model for 1.144. Actual large arrays are a separate opt-in
        // comparison in double-limits.ps1.
        void Length(long n){
            if(n<0 || n>Array.MaxLength)return;
            if(n>Array.MaxLength/sizeof(double)){
                count++;
                block.WriteByte(249);
            }else Value(BitConverter.GetBytes((int)n*sizeof(double)));
        }
        for(long i=0;i<=8;i++)
            for(int d=-64;d<=64;d++)Length((i<<28)+d);
        uint state=17;
        for(int i=0;i<8192;i++){
            state=unchecked(state*1664525u+1013904223u);
            Length(state%((uint)Array.MaxLength+1));
        }
        Group("double-length");
    }
}
