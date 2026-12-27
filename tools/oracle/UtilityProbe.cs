using DBreeze;
using DBreeze.Utils;
using DBreeze.Utils.Hash;

internal static class UtilityProbe {
    public static void Observations(){
        void Show(string name, Func<string> action){
            try { Console.WriteLine($"{name} {action()}"); }
            catch(Exception e){Console.WriteLine($"{name} {e.GetType().Name}");}
        }
        Show("MixedMurMurHash3_128_Stream prior to opening",()=>Convert.ToHexString(MurMurHash.MixedMurMurHash3_128_Stream(new MemoryStream())));
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        Show("MixedMurMurHash3_128_Stream after opening",()=>Convert.ToHexString(MurMurHash.MixedMurMurHash3_128_Stream(new MemoryStream())));
        Show("BloomFilter<int> default",()=>{
            var f=new BloomFilter.Filter<int>(100);
            f.Add(19);
            return f.Contains(19).ToString();
        });
        Show("BloomFilter<int> integer rate 0",()=>new BloomFilter.Filter<int>(100,0).Truthiness.ToString());
        Show("BloomFilter<int> integer rate 1",()=>new BloomFilter.Filter<int>(100,1).Truthiness.ToString());
        Show("BloomFilter<int> k=0",()=>new BloomFilter.Filter<int>(100,0.5f,i=>i,128,0).Contains(123).ToString());
        static string Bits(FastRandom g)=>string.Concat(Enumerable.Range(0,32).Select(_=>g.NextBool()?'1':'0'));
        var before=new FastRandom(12);
        before.NextBool();
        before.Reinitialise(42);
        Console.WriteLine($"FastRandom reset={Bits(before)} fresh={Bits(new FastRandom(42))}");
        var wide=new FastRandom(42);
        Console.WriteLine("FastRandom wide "+string.Join(",",Enumerable.Range(0,12).Select(_=>wide.Next(int.MinValue,int.MaxValue))));
    }

    public static void Run(string path){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        if(typeof(BloomFilter.Filter<int>).DeclaringType!=new BloomFilter().GetType())
            throw new InvalidDataException("Bloom filter container");
        var reset=new FastRandom();
        reset.Reinitialise(1729);
        if(reset.Next()!=new FastRandom(1729).Next())throw new InvalidDataException("Random reset");
        string Hex(byte[] value)=>Convert.ToHexString(value);
        foreach(int n in Enumerable.Range(0,68).Concat(new[]{4095,4096,4097,1048575,1048576,1048577,1048578,1048579})){
            byte[] data=new byte[n];
            for(int i=0;i<n;i++)data[i]=unchecked((byte)(i*127+13+(i>>6)));
            var both=MurMurHash.MixedMurMurHash3_128(data);
            using var stream=new MemoryStream(data);
            if(!both.SequenceEqual(MurMurHash.MixedMurMurHash3_128_Stream(stream)))throw new Exception("Murmur stream mismatch");
            Console.WriteLine($"hash {n} {MurMurHash.MurmurHash3(data):X8} {MurMurHash.MurmurHash3(data,0):X8} {MurMurHash.MurmurHash3(data,uint.MaxValue):X8} {MurMurHash.MixedMurMurHash3_64(data):X16} {Hex(both)}");
        }
        foreach(int seed in new[]{0,1,-1,42,int.MaxValue,int.MinValue,1337}){
            var r=new FastRandom(seed);
            for(int i=0;i<64;i++){
                var bytes=new byte[i%17];
                r.NextBytes(bytes);
                string bits=string.Concat(Enumerable.Range(0,7).Select(_=>r.NextBool()?'1':'0'));
                if(i==17)r.Reinitialise(-42);
                Console.WriteLine($"rng {seed} {i} {Hex(bytes)} {bits} {r.NextUInt()} {r.NextInt()} {r.Next()} {r.Next(0)} {r.Next(int.MaxValue)} {r.Next(-512,173)} {r.Next(int.MinValue,int.MaxValue)} {BitConverter.SingleToUInt32Bits(r.NextFloat()):X8} {BitConverter.DoubleToUInt64Bits(r.NextDouble()):X16}");
            }
        }
        static int Hash(int v)=>unchecked(v*196613+1);
        var filters=new[]{
            new BloomFilter.Filter<int>(64,Hash),
            new BloomFilter.Filter<int>(64,0.013f,Hash),
            new BloomFilter.Filter<int>(64,0.025f,Hash,191,9),
        };
        for(int i=0;i<filters.Length;i++){
            var f=filters[i];
            foreach(int k in new[]{int.MinValue,int.MaxValue,-1,0,1,1,1234567,-7654321}.Concat(Enumerable.Range(-24,50))){
                f.Add(k);
                string flags=string.Concat(Enumerable.Range(-40,80).Select(x=>f.Contains(x)?'1':'0'));
                Console.WriteLine($"bloom {i} {k} {BitConverter.DoubleToUInt64Bits(f.Truthiness):X16} {flags}");
            }
        }
        var strings=Enumerable.Range(0,100).Select(i=>$"test-Привет-🌊-{i}").ToArray();
        File.WriteAllLines(path,strings.Select(s=>s.GetHashCode().ToString()));
        var text=new BloomFilter.Filter<string>(29,0.07f,null);
        foreach(var word in strings.Take(40)){
            text.Add(word);
            string flags=string.Concat(strings.Select(x=>text.Contains(x)?'1':'0'));
            Console.WriteLine($"text {BitConverter.DoubleToUInt64Bits(text.Truthiness):X16} {flags}");
        }
    }
}
