using B = DBreeze.Utils.BytesProcessing;
using System.Buffers.Binary;

// Cover every exponent, both signs and the same set of significand
// patterns. The stream includes the field and the decoded IEEE bits.
static class FloatFields {
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        if(!B.To_5_bytes_array_BigEndian((float?)null).AsSpan().SequenceEqual(new byte[5]) ||
           !B.To_10_bytes_array_BigEndian((double?)null).AsSpan().SequenceEqual(new byte[10]))
            throw new InvalidDataException("Nullable floating point defaults");
        for(int width=4;width<=9;width+=5){
            int bits=width==4?23:52;
            int services=width==4?512:4096;
            ulong mask=(1UL<<bits)-1;
            ulong state=0xABC123;
            for(int service=0;service<services;service++){
                for(int sample=0;sample<128;sample++){
                    state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
                    ulong fraction=sample switch{
                        <8=>(ulong)sample,
                        <16=>mask-(ulong)(sample-8),
                        <24=>(1UL<<(bits-1))+(ulong)(sample-16)-4,
                        _=>(state>>(64-bits)),
                    };
                    ulong raw=((ulong)service<<bits)|fraction;
                    Emit(width,raw);
                }
            }
        }
        // Exercise decimal ties with exactly representable binary numbers,
        // along with adjacent bit patterns and every decimal exponent.
        void Near(int width,ulong bits){
            ulong sign=1UL<<(width==4?31:63);
            var pair=new byte[width==4?4:8];
            for(int offset=-2;offset<=2;offset++){
                ulong n=(ulong)Math.Max(0,(long)bits+offset);
                foreach(var raw in new[]{n,n|sign}){
                    if(width==4)BinaryPrimitives.WriteUInt32LittleEndian(pair,(uint)raw);
                    else BinaryPrimitives.WriteUInt64LittleEndian(pair,raw);
                    output.Write(pair);
                    Emit(width,raw);
                }
            }
        }
        foreach(int width in new[]{4,9}){
            bool single=width==4;
            int lo=single?-45:-324,hi=single?38:308;
            for(int p=lo;p<=hi;p++){
                string value="1E"+p.ToString(System.Globalization.CultureInfo.InvariantCulture);
                Near(width,single?BitConverter.SingleToUInt32Bits(float.Parse(value,System.Globalization.CultureInfo.InvariantCulture)):
                    BitConverter.DoubleToUInt64Bits(double.Parse(value,System.Globalization.CultureInfo.InvariantCulture)));
            }
            ulong power=single?10000000UL:1000000000000000UL;
            ulong cap=single?(1UL<<24)-1:(1UL<<53)-1;
            ulong five=5;
            for(int k=1;five<10*power;k++,five*=5){
                ulong first=((power+five-1)/five)|1,upper=Math.Min(cap,(power*10-1)/five);
                ulong last=upper-1+(upper&1);
                // Odd q makes q*5^k end in 5, just beyond the precision.
                for(ulong q=first;q<=last;q+=2){
                    if(q==first+16&&last>q+16)q=last-14;
                    double n=(double)q/(1UL<<k);
                    Near(width,single?BitConverter.SingleToUInt32Bits((float)n):BitConverter.DoubleToUInt64Bits(n));
                }
            }
        }
        foreach(int width in new[]{4,9}){
            bool single=width==4;
            int header=single?1:2,limit=single?256:65536,tag=0;
            ulong mask=single?0xffffffUL:0xffffffffffffffUL;
            byte[] direct=new byte[width],nullable=new byte[width+1],result=new byte[single?4:8];
            void Read(int service,ulong m){
                if(single)direct[0]=(byte)service;
                else BinaryPrimitives.WriteUInt16BigEndian(direct,(ushort)service);
                if(service<limit/2)m^=mask;
                for(int j=header;j<width;j++)direct[j]=(byte)(m>>((width-j-1)*8));
                direct.CopyTo(nullable,1);
                nullable[0]=(byte)(tag++%256);
                output.Write(direct);
                if(single){
                    uint bits=BitConverter.SingleToUInt32Bits(B.To_Float_BigEndian(direct));
                    float? optional=B.To_Float_BigEndian_NULL(nullable);
                    if(nullable[0]==0?optional.HasValue:BitConverter.SingleToUInt32Bits(optional.Value)!=bits)throw new InvalidDataException();
                    BinaryPrimitives.WriteUInt32LittleEndian(result,bits);
                }else{
                    ulong bits=BitConverter.DoubleToUInt64Bits(B.To_Double_BigEndian(direct));
                    double? optional=B.To_Double_BigEndian_NULL(nullable);
                    if(nullable[0]==0?optional.HasValue:BitConverter.DoubleToUInt64Bits(optional.Value)!=bits)throw new InvalidDataException();
                    BinaryPrimitives.WriteUInt64LittleEndian(result,bits);
                }
                output.Write(result);
            }
            ulong leading=single?1000000UL:1000000000000000UL,state=17;
            for(int s=0;s<limit;s++){
                Read(s,0);
                Read(s,1);
                Read(s,leading-1);
                Read(s,leading);
                Read(s,leading*10-1);
                Read(s,mask);
                for(int i=0;i<2;i++){
                    state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
                    Read(s,state&mask);
                }
            }
            int bias=single?45:324,upper=single?38:308;
            for(int exp=-bias;exp<=upper;exp++){
                for(ulong m=1;m<=mask;m*=10){
                    for(int delta=-1;delta<=1;delta++){
                        var value=(ulong)((long)m+delta);
                        Read(limit/2+bias+exp,value);
                        Read(upper-exp,value);
                    }
                }
            }
        }
        void Emit(int width,ulong raw){
            Span<byte> data=stackalloc byte[width==4?9:18];
            data.Clear();
            if(width==4){
                float value=BitConverter.UInt32BitsToSingle((uint)raw);
                try {
                    byte[] field=B.To_4_bytes_array_BigEndian(value);
                    if(!float.IsFinite(value)||field.Length!=4)throw new InvalidDataException();
                    field.CopyTo(data[1..]);
                    BinaryPrimitives.WriteUInt32LittleEndian(data[5..],BitConverter.SingleToUInt32Bits(B.To_Float_BigEndian(field)));
                    byte[] opt=B.To_5_bytes_array_BigEndian(value);
                    if(opt.Length!=5||opt[0]!=1||!field.AsSpan().SequenceEqual(opt.AsSpan(1)))throw new InvalidDataException();
                }catch(ArgumentOutOfRangeException) when(!float.IsFinite(value)){
                    data[0]=1;
                    try{B.To_5_bytes_array_BigEndian(value);throw new InvalidDataException();}
                    catch(ArgumentOutOfRangeException){}
                }
            }else{
                double value=BitConverter.UInt64BitsToDouble(raw);
                try {
                    byte[] field=B.To_9_bytes_array_BigEndian(value);
                    if(!double.IsFinite(value)||field.Length!=9)throw new InvalidDataException();
                    field.CopyTo(data[1..]);
                    BinaryPrimitives.WriteUInt64LittleEndian(data[10..],BitConverter.DoubleToUInt64Bits(B.To_Double_BigEndian(field)));
                    byte[] opt=B.To_10_bytes_array_BigEndian(value);
                    if(opt.Length!=10||opt[0]!=1||!field.AsSpan().SequenceEqual(opt.AsSpan(1)))throw new InvalidDataException();
                }catch(ArgumentException ex) when(!double.IsFinite(value)&&ex.GetType()==typeof(ArgumentException)){
                    data[0]=2;
                    try{B.To_10_bytes_array_BigEndian(value);throw new InvalidDataException();}
                    catch(ArgumentException opt) when(opt.GetType()==typeof(ArgumentException)){}
                }
            }
            output.Write(data);
        }
    }
}
