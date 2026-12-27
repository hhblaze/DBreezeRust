using System.IO.Compression;
using DBreeze.Utils;
static class BrotliProbe {
    static readonly byte[][] Data=[
        [],[0],[255,1,1,2,255],System.Text.Encoding.UTF8.GetBytes("Москва Straße 東京 🐝\0\n"),
        Enumerable.Repeat((byte)42,131073).ToArray(),
        Enumerable.Range(0,200003).Select(n=>(byte)((n*n>>3)^n^(n>>8))).ToArray()
    ];
    static void Gzip(string mode,string path){
        if(Compression.GZip_Decompress([])!=null)throw new InvalidDataException("GZip empty input");
        for(int i=0;i<=Data.Length;i++){
            var file=Path.Combine(path,$"{i}.gz");
            if(mode=="write"){
                var encoded=i<Data.Length ? Compression.GZip_Compress(Data[i])
                    : Data.SelectMany(b=>Compression.GZip_Compress(b)).ToArray();
                File.WriteAllBytes(file,encoded);
            } else {
                var decoded=Compression.GZip_Decompress(File.ReadAllBytes(file));
                var expected=i<Data.Length ? Data[i] : Data.SelectMany(b=>b).ToArray();
                if(expected.Length==0 ? decoded!=null : decoded==null || !decoded.SequenceEqual(expected))
                    throw new InvalidDataException($"GZip mismatch {file}");
            }
        }
    }
    public static void Observations(string folder){
        Directory.CreateDirectory(folder);
        var data=Data[5];
        var packed=data.CompressBytesBrotliDBreeze();
        foreach(var n in new[]{0,packed.Length/2,packed.Length-1}){
            try{Console.WriteLine($"truncated {n}/{packed.Length} decoded {packed[..n].DecompressBytesBrotliDBreeze().Length}");}
            catch(Exception e){Console.WriteLine($"truncated {n}/{packed.Length} {e.GetType().Name}");}
        }
        using var a=new MemoryStream(data);
        using var b=new MemoryStream();
        CompressionBrotli.CompressStreamBrotliDBreeze(a,b);
        using var c=new MemoryStream(b.ToArray());
        using var d=new MemoryStream();
        CompressionBrotli.DecompressStreamBrotliDBreeze(c,d);
        Console.WriteLine($"open {a.CanRead} {b.CanWrite} {c.CanRead} {d.CanWrite}");
        var input=Path.Combine(folder,"readonly");
        var output=Path.Combine(folder,"out");
        File.WriteAllBytes(input,data);
        var attr=File.GetAttributes(input);
        File.SetAttributes(input,attr|FileAttributes.ReadOnly);
        try{
            try{CompressionBrotli.CompressFileBrotliDBreeze(input,output); Console.WriteLine("read-only ok");}
            catch(Exception e){Console.WriteLine($"read-only {e.GetType().Name}");}
        }finally{File.SetAttributes(input,attr);}
    }
    // Exercise position rollover with bounded memory. Change the symbol
    // every 64 KiB so duplicating or dropping a block is observable.
    sealed class LargePattern : Stream {
        const int Block = 1 << 16;
        public const long LengthBytes = (1L << 32) + 1_234_567;
        public long Seen { get; private set; }
        public override bool CanSeek => false;
        public override bool CanRead => true;
        public override bool CanWrite => true;
        public override long Length => throw new NotSupportedException();
        public override long Position {
            get => throw new NotSupportedException();
            set => throw new NotSupportedException();
        }
        public override void Flush() {}
        public override long Seek(long x, SeekOrigin y) => throw new NotSupportedException();
        public override void SetLength(long x) => throw new NotSupportedException();
        int Part(int count) => Math.Min(count, Block - (int)(Seen % Block));
        byte Symbol => (byte)((Seen / Block) % 251);
        public override int Read(byte[] data, int pos, int len) {
            int count = (int)Math.Min(len, LengthBytes - Seen);
            for (int p = 0; p < count;) {
                int part = Part(count - p);
                data.AsSpan(pos + p, part).Fill(Symbol);
                Seen += part;
                p += part;
            }
            return count;
        }
        public override void Write(byte[] data, int pos, int count) {
            if (count > LengthBytes - Seen) throw new InvalidDataException("Excess output");
            for (int p = 0; p < count;) {
                int part = Part(count - p);
                if (data.AsSpan(pos + p, part).ContainsAnyExcept(Symbol))
                    throw new InvalidDataException($"Invalid pattern near {Seen}");
                Seen += part;
                p += part;
            }
        }
    }

    static void LargeExchange(string mode, string folder) {
        using var pattern = new LargePattern();
        if (mode == "large-write") {
            using var output = File.Create(Path.Combine(folder, "oracle.br"));
            CompressionBrotli.CompressStreamBrotliDBreeze(pattern, output, CompressionLevel.Optimal);
        } else {
            using var data = File.OpenRead(Path.Combine(folder, "rust.br"));
            CompressionBrotli.DecompressStreamBrotliDBreeze(data, pattern);
        }
        if (pattern.Seen != LargePattern.LengthBytes)
            throw new InvalidDataException($"Incomplete {mode} at {pattern.Seen}");
        Console.WriteLine($"PASS .NET {mode} {pattern.Seen} bytes");
    }

    public static void Run(string mode,string path){
        if(mode is "large-write" or "large-read"){LargeExchange(mode,path);return;}
        if(mode=="observe"){Observations(path);return;}
        Directory.CreateDirectory(path);
        Gzip(mode,path);
        foreach(var level in new[]{CompressionLevel.Optimal,CompressionLevel.Fastest,CompressionLevel.NoCompression,CompressionLevel.SmallestSize}){
            for(int i=0;i<Data.Length;i++){
                string file=Path.Combine(path,$"{(int)level}-{i}.br");
                var data=Data[i];
                if(mode=="write"){
                    var compressed=data.CompressBytesBrotliDBreeze(level);
                    if(!compressed.SequenceEqual(CompressionBrotli.CompressBytesAsyncBrotliDBreeze(data,level).GetAwaiter().GetResult()))
                        throw new InvalidDataException("Brotli sync and async mismatch");
                    File.WriteAllBytes(file,compressed);
                } else {
                    byte[] compressed=File.ReadAllBytes(file);
                    if(!data.SequenceEqual(compressed.DecompressBytesBrotliDBreeze())||
                       !data.SequenceEqual(CompressionBrotli.DecompressBytesAsyncBrotliDBreeze(compressed).GetAwaiter().GetResult()))
                        throw new InvalidDataException($"Brotli decode failed {file}");
                }
            }
        }
        var original=Path.Combine(path,"original");
        var packed=Path.Combine(path,"file.br");
        var other=Path.Combine(path,"fast.br");
        var expanded=Path.Combine(path,"expanded");
        var stream=Path.Combine(path,"stream.br");
        if(mode=="write"){
            File.WriteAllBytes(original,Data[^1]);
            CompressionBrotli.CompressFileBrotliDBreeze(original,packed);
            CompressionBrotli.CompressFileAsyncBrotliDBreeze(original,other,default,CompressionLevel.Fastest).GetAwaiter().GetResult();
            using var input=new MemoryStream(Data[4]);
            using var output=File.Create(stream);
            CompressionBrotli.CompressStreamAsyncBrotliDBreeze(input,output).GetAwaiter().GetResult();
        }else{
            CompressionBrotli.DecompressFileAsyncBrotliDBreeze(packed,expanded).GetAwaiter().GetResult();
            if(!Data[^1].SequenceEqual(File.ReadAllBytes(expanded)))throw new InvalidDataException("Brotli file mismatch");
            CompressionBrotli.DecompressFileBrotliDBreeze(other,expanded);
            if(!Data[^1].SequenceEqual(File.ReadAllBytes(expanded)))throw new InvalidDataException("Fast Brotli file mismatch");
            using(var src=File.OpenRead(other))
            using(var dst=new MemoryStream()){
                CompressionBrotli.DecompressStreamAsyncBrotliDBreeze(src,dst).GetAwaiter().GetResult();
                if(!Data[^1].SequenceEqual(dst.ToArray()))throw new InvalidDataException("Async Brotli stream mismatch");
            }
            using var input=File.OpenRead(stream);
            using var output=new MemoryStream();
            CompressionBrotli.DecompressStreamBrotliDBreeze(input,output);
            if(!Data[4].SequenceEqual(output.ToArray()))throw new InvalidDataException("Brotli stream mismatch");
        }
    }
}
