using DBreeze;
using DBreeze.Utils;
using System.Buffers.Binary;
using System.Text;

// Find the actual coefficient thresholds using only public operations.
// An integer digit count or a platform log10 differs near powers of ten.
static class DecimalFields {
    static readonly UInt128 Mask=((UInt128)1<<96)-1;
    static decimal Make(UInt128 n,bool negative=false,byte scale=0)=>
        new decimal((int)n,(int)(n>>32),(int)(n>>64),negative,scale);

    static IEnumerable<UInt128> Thresholds(){
        UInt128 power=1;
        for(int digits=1;digits<=29;digits++){
            UInt128 lo=0, hi=power+power/2;
            while(lo<hi){
                UInt128 mid=(hi+lo)>>1;
                if((Make(mid).To_15_bytes_array_BigEndian()[14]&31)<digits)lo=mid+1;
                else hi=mid;
            }
            yield return lo;
            power*=10;
        }
    }

    public static void Edges(){
        foreach(var n in Thresholds())Console.WriteLine($"{n} {Convert.ToHexString(Make(n).To_15_bytes_array_BigEndian())}");
        using var db=new DBreezeEngine(MemoryIsolation.Configuration());
        using var tx=db.GetTransaction();
        decimal small=999999999999993.9m,large=999999999999994m;
        tx.Insert("d",small,1);
        tx.Insert("d",large,2);
        tx.Commit();
        Console.WriteLine("forward "+string.Join(",",tx.SelectForward<decimal,int>("d").Select(r=>r.Key)));
        Console.WriteLine("inclusive "+string.Join(",",tx.SelectForwardFromTo<decimal,int>("d",small,true,large,true).Select(r=>r.Key)));
    }

    public static void Disk(string mode,string path){
        using var engine=new DBreezeEngine(path);
        using var tx=engine.GetTransaction();
        tx.SynchronizeTables("amounts","range","previous");
        decimal small=999999999999993.9m,large=999999999999994m;
        // A 0.40.0 Windows key from a different coefficient threshold.
        var previous=Convert.FromHexString("F1033B2E3C9FD07C9B18D9E1000014");
        var amounts=new List<decimal>();
        foreach(var n in Thresholds()){
            foreach(var value in new[]{n-1,n,n+1})
                foreach(byte scale in new byte[]{0,7,28})
                    foreach(bool negative in new[]{false,true})
                        amounts.Add(Make(value,negative,scale));
        }
        if(mode=="create"){
            tx.Insert("previous",previous,71);
            tx.Insert("range",small,1);
            tx.Insert("range",large,2);
            for(int i=0;i<amounts.Count;i++)tx.Insert("amounts",amounts[i],i);
            tx.Commit();
        }else if(mode=="edit"){
            for(int i=0;i<amounts.Count;i++){
                if(i%3==0)tx.RemoveKey<decimal>("amounts",amounts[i]);
                if(i%3==1)tx.Insert("amounts",amounts[i],-i);
            }
            tx.Commit();
        }else if(mode!="read")throw new ArgumentException(mode);
        var prior=tx.SelectForward<decimal,int>("previous").Single();
        if(prior.Key!=9999999999999960065m || prior.Value!=71 ||
            !tx.Select<byte[],int>("previous",previous).Exists ||
            tx.Select<decimal,int>("previous",prior.Key).Exists)
            throw new InvalidDataException("unexpected previous decimal");
        Console.WriteLine($"prior {prior.Key} raw=71 typed=missing");
        Console.WriteLine("forward "+string.Join(",",tx.SelectForward<decimal,int>("range").Select(r=>r.Value)));
        Console.WriteLine("inclusive "+tx.SelectForwardFromTo<decimal,int>("range",small,true,large,true).Count());
        foreach(var row in tx.SelectForward<byte[],int>("amounts"))
            Console.WriteLine($"raw {Convert.ToHexString(row.Key)} {row.Value}");
        foreach(var row in tx.SelectForward<decimal,int>("amounts")){
            var typed=tx.Select<decimal,int>("amounts",row.Key);
            if(!typed.Exists||typed.Value!=row.Value)throw new InvalidDataException("decimal lookup");
            var bits=string.Concat(decimal.GetBits(row.Key).Select(v=>v.ToString("X8")));
            Console.WriteLine($"typed {bits} {row.Value}");
        }
        for(int i=0;i<amounts.Count;i++){
            var hit=tx.Select<decimal,int>("amounts",amounts[i]);
            Console.WriteLine($"find {i} {(hit.Exists?hit.Value.ToString():"none")}");
        }
    }

    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var body=new MemoryStream();
        int count=0;
        void Length(short n){
            count++;
            Span<byte> pair=stackalloc byte[2];
            BinaryPrimitives.WriteInt16LittleEndian(pair,n);
            body.Write(pair);
        }
        void Bytes(byte[] data){
            Length(checked((short)data.Length));
            body.Write(data);
        }
        void Bits(decimal? value){
            if(!value.HasValue){Length(-1);return;}
            Length(16);
            Span<byte> bytes=stackalloc byte[16];
            int i=0;
            foreach(int part in decimal.GetBits(value.Value)){
                BinaryPrimitives.WriteInt32LittleEndian(bytes.Slice(i),part);
                i+=4;
            }
            body.Write(bytes);
        }
        void Flush(string name){
            output.Write(Encoding.ASCII.GetBytes($"{name}\t{count}\t{body.Length}\n"));
            body.WriteTo(output);
            body.SetLength(0);
            count=0;
        }
        var edges=Thresholds().ToArray();
        foreach(var n in edges)Bits(Make(n));
        Flush("thresholds");

        void Encode(decimal value){
            byte[] direct=value.To_15_bytes_array_BigEndian();
            byte[] maybe=((decimal?)value).To_16_bytes_array_BigEndian();
            if(maybe[0]!=1 || !direct.AsSpan().SequenceEqual(maybe.AsSpan(1)))throw new InvalidDataException("marker");
            if(!decimal.GetBits(value).SequenceEqual(decimal.GetBits(direct.To_Decimal_BigEndian())) ||
               !decimal.GetBits(value).SequenceEqual(decimal.GetBits(maybe.To_Decimal_BigEndian_NULL().Value)))
                throw new InvalidDataException("decimal roundtrip");
            Bytes(direct);
            Bytes(maybe);
        }
        void Scales(UInt128 n){
            for(byte scale=0;scale<29;scale++){
                Encode(Make(n,false,scale));
                Encode(Make(n,true,scale));
            }
        }
        Bytes(((decimal?)null).To_16_bytes_array_BigEndian());
        UInt128 power=1;
        for(int j=0;j<edges.Length;j++){
            for(int offset=0;offset<=64;offset++){
                Scales((edges[j]+Mask+1+(uint)offset-32)&Mask);
                if(j>=15)Scales((power+Mask+1+(uint)offset-32)&Mask);
            }
            power*=10;
        }
        for(int i=0;i<96;i++){
            UInt128 bit=(UInt128)1<<i;
            Scales(bit-1);
            Scales(bit);
            Scales(bit+1);
        }
        uint seed=17;
        uint Next(){seed=unchecked(seed*1664525u+1013904223u);return seed;}
        for(int i=0;i<32768;i++){
            UInt128 n=Next()|((UInt128)Next()<<32)|((UInt128)Next()<<64);
            Encode(Make(n,(i&1)==1,(byte)(i%29)));
        }
        Flush("decimal-write");

        for(int nullable=0;nullable<2;nullable++){
            void Read(byte[] data){
                try{
                    if(nullable==0)Bits(data.To_Decimal_BigEndian());
                    else Bits(data.To_Decimal_BigEndian_NULL());
                }catch(OverflowException){Length(-2);}
                catch(ArgumentException){Length(-3);}
                catch(NullReferenceException){Length(-4);}
                catch(IndexOutOfRangeException){Length(-5);}
            }
            void Field(byte[] field)=>Read(nullable==0?field:[1,..field]);
            Read(null);
            for(int size=0;size<=32;size++)Read(Enumerable.Repeat((byte)0xab,size).ToArray());
            for(int m=0;m<256;m++){
                var field=1.5m.To_15_bytes_array_BigEndian();
                if(nullable==0){field[0]=(byte)m; Read(field);}
                else Read([(byte)m,..field]);
            }
            foreach(UInt128 n in new UInt128[]{1,Mask/10,Mask}){
                foreach(bool negative in new[]{false,true}){
                    var field=new byte[15];
                    field[0]=negative?(byte)0:(byte)128;
                    for(int i=0;i<12;i++)
                        field[12-i]=(byte)((n>>(i*8))^(negative?255u:0u));
                    for(int i=0;i<65536;i++){
                        field[13]=(byte)(i>>8);
                        field[14]=(byte)i;
                        Field(field);
                    }
                }
            }
            Flush(nullable==0?"decimal-read":"decimal-null");
        }
    }
}
