using System.Text;
using DBreeze.Utils;
using B = DBreeze.Utils.BytesProcessing;

// Keep each operation's result. Sign-only comparison misses a difference
// between IList<byte> and array inputs when one is a strict prefix.
static class ByteRelations
{
    static int Read(Func<int> operation)
    {
        try { return operation(); }
        catch (NullReferenceException) { return int.MinValue; }
    }

    public static void Allocations()
    {
        foreach(ushort w in new ushort[]{0,1,2,5,8,9,16,128,4096,ushort.MaxValue})
        {
            int count=w>4096?64:4096;
            var exact=new byte[w];
            var longer=new byte[w+1];
            for(int trial=-1;trial<5;trial++)
            {
                int hits=0;
                long begin=GC.GetAllocatedBytesForCurrentThread();
                for(int i=0;i<count;i++)
                {
                    if(B._IfPointerIsEmpty(exact,w))hits++;
                    if(B._IfPointerIsEmpty(longer,w))hits++;
                }
                long bytes=GC.GetAllocatedBytesForCurrentThread()-begin;
                if(trial>=0)Console.WriteLine($"{w},{trial},{count*2},{hits},{bytes}");
            }
        }
    }

    public static void Run()
    {
        using var output = new BinaryWriter(new BufferedStream(Console.OpenStandardOutput(),1<<20));
        var comparer = new ByteListComparer();
        void Pair(byte[] a, byte[] b)
        {
            output.Write(B._Equals(a,b));
            output.Write(B._ByteArrayEquals(a,b));
            output.Write(B.IfStringArrayStartsWith(a,b));
            output.Write(B.IfStringArraySmallerThen(a,b));
            output.Write(B.IfStringArraySmallerOrEqualThen(a,b));
            output.Write(B.IfStringArrayBiggerThen(a,b));
            output.Write(B.IfStringArrayBiggerOrEqualThen(a,b));
            output.Write(B._ByteArrayEquals_EqualityBrokenIndex(a,b));
            output.Write(B.IndexOfByteArray(a,b));
            output.Write(B.IndexOfByteArray(a.AsSpan(),b.AsSpan()));
            var x=a?.ToList();
            var y=b?.ToList();
            output.Write(Read(()=>comparer.Compare(a,b)));
            output.Write(Read(()=>comparer.Compare(x,b)));
            output.Write(Read(()=>comparer.Compare(a,y)));
            output.Write(Read(()=>comparer.Compare(x,y)));
        }

        var samples = new List<byte[]> { null };
        for(int n=0,size=1; n<=4; n++,size*=3)
        {
            for(int i=0; i<size; i++)
            {
                var value=new byte[n];
                for(int j=0,k=i; j<n; j++,k/=3)
                    value[j]=(byte)((k%3) switch {0=>0,1=>127,_=>255});
                samples.Add(value);
            }
        }
        foreach(var x in samples)
            foreach(var y in samples)
                Pair(x,y);
        foreach(int n in new[]{0,15,32,63})
        {
            var a=new byte[n+1];
            var b=new byte[n+1];
            for(int x=0; x<256; x++)
                for(int y=0; y<256; y++)
                {
                    a[n]=(byte)x;
                    b[n]=(byte)y;
                    Pair(a,b);
                }
        }
        foreach(int n in new[]{0,1,7,8,15,16,31,32,63,64,127,128,255,256,4095,4096})
        {
            var a=Enumerable.Repeat((byte)42,n).ToArray();
            var b=Enumerable.Repeat((byte)42,n+7).ToArray();
            Pair(a,b);
            Pair(b,a);
            Pair(b,b);
            b[n]=99;
            Pair(a,b);
            Pair(b,a);
        }

        void Pointer(byte[] p,ushort width)
        {
            output.Write(B._IfPointerIsEmpty(p,width));
            output.Write(B._IfDynamicDataPointerIsEmpty(p));
        }
        for(int i=0;i<65536;i++)
        {
            var width=(ushort)i;
            Pointer(null,width);
            Pointer(Array.Empty<byte>(),width);
            if(i>256 && i!=512 && i!=4096 && i!=65535)continue;
            var exact=new byte[i];
            var longer=new byte[i+1];
            Pointer(exact,width);
            Pointer(longer,width);
            longer[i]=1;
            Pointer(longer,width);
            if(i>0){
                Pointer(new byte[i-1],width);
                exact[i-1]=1;
                Pointer(exact,width);
            }
            if(i<=16)
                for(int k=0;k<16;k++)
                    for(int bit=0;bit<8;bit++){
                        var p=new byte[16];
                        p[k]=(byte)(1<<bit);
                        Pointer(p,width);
                    }
        }

        var encodings = new Encoding[]{null,Encoding.UTF8,Encoding.Unicode,Encoding.ASCII,
            Encoding.GetEncoding("us-ascii",new EncoderReplacementFallback(""),DecoderFallback.ReplacementFallback)};
        foreach(var encoding in encodings)
            foreach(var text in new[]{null,"","a","aa","?","ф","🚀","\uD800","\uDC00","a\uD800?","a\0b"})
                foreach(var a in new byte[][]{null,Array.Empty<byte>(),"aba?aa??"u8.ToArray(),"zzzф🚀"u8.ToArray(),
                       Encoding.Unicode.GetBytes("aф🚀"),"??a�?�"u8.ToArray(),"xxa\0b"u8.ToArray()})
                {
                    output.Write(Read(()=>B.IndexOfStringInByteArray(a,text,encoding)));
#pragma warning disable CS0618
                    output.Write(Read(()=>B.indexOfStringInByteArray(a,text,encoding)));
#pragma warning restore CS0618
                }
    }
}
