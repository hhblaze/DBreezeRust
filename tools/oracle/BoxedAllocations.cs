#if DBREEZE_144
using DBreeze.Objects;
using DBreeze.Utils;
using B = DBreeze.Utils.BytesProcessing;

static class BoxedAllocations {
    static void Measure<T>(string name, int count, Func<T> get, T expected) {
        var actual = get();
        if (actual is byte[] b ? !b.SequenceEqual((byte[])(object)expected) : !EqualityComparer<T>.Default.Equals(actual,expected))
            throw new InvalidDataException(name);
        for (int pass = 0; pass <= 5; pass++) {
            long start = GC.GetAllocatedBytesForCurrentThread();
            for (int i = 0; i < count; i++) actual = get();
            long bytes = GC.GetAllocatedBytesForCurrentThread()-start;
            GC.KeepAlive(actual);
            if (pass != 0) Console.WriteLine($"{name},{pass},{count},{bytes}");
        }
    }

    public static void Buffers(string dir) {
        string text = string.Concat(Enumerable.Repeat("ab🌳水",8192));
        foreach (bool ascii in new[] {true,false}) {
            string name = ascii ? "ascii" : "utf8";
            var expected = text.To_FixedSizeColumn(13,ascii);
            File.WriteAllBytes(Path.Combine(dir,name), expected);
            Measure(name,10000,()=>text.To_FixedSizeColumn(13,ascii),expected);
        }
        byte[] pair=[0,216,0,220], number=[1,128,0,0,1], hex=[1,208,171];
        Measure("char",10000,()=>pair.To_Char(),(char)0xd800);
        Measure("i32",10000,()=>number.To_Int32_BigEndian_NULL(),(int?)1);
        Measure("hex",10000,()=>hex.ToBytesString(" "),"01 D0 AB");
        foreach (int n in new[] {1,4096,65535,65536,65537,1048576}) {
            string name = $"gzip{n}";
            var raw = Enumerable.Repeat((byte)55,n).ToArray();
            var compressed = Compression.GZip_Compress(raw);
            File.WriteAllBytes(Path.Combine(dir,name),compressed);
            Measure(name,Math.Clamp(1048576/n,4,256),()=>Compression.GZip_Decompress(compressed),raw);
        }
    }

    public static void Run(string dir) {
        Sample(dir, "tiny", [(byte)1]);
        Sample(dir, "id", [42]);
        Sample(dir, "tuple", [42, (long?)-9, true, "abcdef"]);
        Sample(dir, "scalar", [0.5d, 2f, new DateTime(20), 7m, (byte?)88]);
        Sample(dir, "bytes", [45, Enumerable.Repeat((byte)0x5a,4096).ToArray(), "owner", 999u]);
    }

    static void Sample(string dir, string label, object[] fields) {
        var rest = fields[1..];
        byte[] array = B.ToBytes(fields);
        byte[] key = B.ToIndex(7,fields);
        if (!array.SequenceEqual(B.ToBytes(fields[0],rest)) || key[0]!=7 || !key.AsSpan(1).SequenceEqual(array))
            throw new InvalidDataException(label);
        File.WriteAllBytes(Path.Combine(dir,label+".bin"),key);
        foreach (string op in new[] {"array","receiver","index","object"}) {
            for (int pass = -1; pass < 5; pass++) {
                long before = GC.GetAllocatedBytesForCurrentThread();
                for (int i = 0; i < 10000; i++) {
                    object value = op switch {
                        "array" => B.ToBytes(fields),
                        "receiver" => B.ToBytes(fields[0],rest),
                        "index" => B.ToIndex(7,fields),
                        "object" => new DBreezeIndex(7,fields),
                        _ => throw new ArgumentOutOfRangeException()
                    };
                    GC.KeepAlive(value);
                }
                long bytes = GC.GetAllocatedBytesForCurrentThread() - before;
                if (pass >= 0) Console.WriteLine($"{label},{op},{pass},10000,{array.Length},{bytes}");
            }
        }
    }
}
#endif
