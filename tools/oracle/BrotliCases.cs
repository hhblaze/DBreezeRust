using DBreeze.Utils;
using System.IO.Compression;

// A byte group contains four equivalent operations. Bits select the
// direction, async overload, caller-supplied streams or filesystem.
static class BrotliCases {
    // A non-seekable input uses Stream.CopyToAsync rather than the
    // MemoryStream optimization that writes all remaining bytes in one call.
    sealed class Pieces(byte[] input,int max) : Stream {
        int position;
        bool disposed;
        public override bool CanRead=>!disposed;
        public override bool CanSeek=>false;
        public override bool CanWrite=>false;
        public override long Length=>throw new NotSupportedException();
        public override long Position{get=>position;set=>throw new NotSupportedException();}
        public override void Flush(){}
        public override long Seek(long n,SeekOrigin origin)=>throw new NotSupportedException();
        public override void SetLength(long n)=>throw new NotSupportedException();
        public override void Write(byte[] data,int at,int n)=>throw new NotSupportedException();
        public override int Read(byte[] data,int at,int n)=>Read(data.AsSpan(at,n));
        public override int Read(Span<byte> data){
            int n=Math.Min(input.Length-position,Math.Min(max,data.Length));
            input.AsSpan(position,n).CopyTo(data);
            position+=n;
            return n;
        }
        public override ValueTask<int> ReadAsync(Memory<byte> data,CancellationToken cancel=default){
            cancel.ThrowIfCancellationRequested();
            return ValueTask.FromResult(Read(data.Span));
        }
        protected override void Dispose(bool disposing){disposed=true;base.Dispose(disposing);}
    }
    // The test chooses fixture names locally. No client path is accepted.
    // Always report the error class and bytes left behind, including on failure.
    static byte[] FileCase(int mode, byte[] request, CompressionLevel level, CancellationToken cancel, string folder) {
        string dir=Directory.CreateDirectory(Path.Combine(folder,Guid.NewGuid().ToString("N"))).FullName;
        string original=Path.Combine(dir,"Вход-東京.dat");
        string result=Path.Combine(dir,"Выход-β.dat");
        File.WriteAllBytes(original,request[2..]);
        if(request[1]!=4)File.WriteAllBytes(result,[1,2,3,4,5]);
        string Pick(byte n, string path) => n switch {
            0 or 4 => path, 1 => null, 2 => "", 3 => path+"\0invalid",
            5 => Path.Combine(dir,"absent","entry"), 6 => dir, 7 => original,
            _ => throw new InvalidDataException()
        };
        string source=request[0]==4?Path.Combine(dir,"missing"):Pick(request[0],original);
        string dest=Pick(request[1],result);
        int code=0;
        try {
            switch(mode) {
                case 16: CompressionBrotli.CompressFileBrotliDBreeze(source,dest,level);break;
                case 17: CompressionBrotli.DecompressFileBrotliDBreeze(source,dest);break;
                case 18: CompressionBrotli.CompressFileAsyncBrotliDBreeze(source,dest,cancel,level).GetAwaiter().GetResult();break;
                case 19: CompressionBrotli.DecompressFileAsyncBrotliDBreeze(source,dest,cancel).GetAwaiter().GetResult();break;
                default: throw new InvalidDataException();
            }
        } catch(ArgumentNullException){code=-3;}
          catch(InvalidDataException){code=-4;}
          catch(InvalidOperationException){code=-5;}
          catch(ArgumentException){code=-7;}
          catch(OperationCanceledException){code=-8;}
          catch(FileNotFoundException){code=-9;}
          catch(DirectoryNotFoundException){code=-9;}
          catch(UnauthorizedAccessException){code=-10;}
          catch(IOException){code=-11;}
        using var buffer=new MemoryStream();
        using var output=new BinaryWriter(buffer);
        output.Write(code);
        foreach (var name in new[]{original,result}) {
            if (!File.Exists(name)){output.Write(-1);continue;}
            var data=File.ReadAllBytes(name);
            output.Write(data.Length);
            output.Write(data);
        }
        return buffer.ToArray();
    }

    internal static void Run(){
        using var input=new BinaryReader(Console.OpenStandardInput());
        using var output=new BinaryWriter(Console.OpenStandardOutput());
        int count=input.ReadInt32();
        string folder=null;
        for(int i=0;i<count;i++){
            int mode=input.ReadByte();
            var level=(CompressionLevel)input.ReadInt32();
            var cancel=new CancellationToken(input.ReadBoolean());
            int len=input.ReadInt32();
            byte[] data=len<0?null:input.ReadBytes(len);
            if(len>=0 && data.Length!=len)throw new EndOfStreamException();
            if(mode>=16){
                folder??=Directory.CreateDirectory(Path.Combine(".artifacts","brotli-cases",Guid.NewGuid().ToString("N"))).FullName;
                var observation=FileCase(mode,data,level,cancel,folder);
                output.Write((byte)0);
                output.Write(observation.Length);
                output.Write(observation);
                continue;
            }
            byte[] result=null;
            int code=0;
            byte opened=0;
            Stream source=null;
            MemoryStream target=null;
            try{
                if(mode<4){
                    result=mode switch{
                        0=>CompressionBrotli.CompressBytesBrotliDBreeze(data,level),
                        1=>CompressionBrotli.DecompressBytesBrotliDBreeze(data),
                        2=>CompressionBrotli.CompressBytesAsyncBrotliDBreeze(data,level,cancel).GetAwaiter().GetResult(),
                        _=>CompressionBrotli.DecompressBytesAsyncBrotliDBreeze(data,cancel).GetAwaiter().GetResult(),
                    };
                }else if(mode<8){
                    source=data==null?null:new MemoryStream(data);
                    target=new MemoryStream();
                    switch(mode){
                        case 4:CompressionBrotli.CompressStreamBrotliDBreeze(source,target,level);break;
                        case 5:CompressionBrotli.DecompressStreamBrotliDBreeze(source,target);break;
                        case 6:CompressionBrotli.CompressStreamAsyncBrotliDBreeze(source,target,cancel,level).GetAwaiter().GetResult();break;
                        case 7:CompressionBrotli.DecompressStreamAsyncBrotliDBreeze(source,target,cancel).GetAwaiter().GetResult();break;
                    }
                    result=target.ToArray();
                }else if(mode>=12){
                    int param=BitConverter.ToInt32(data);
                    var bytes=data[4..];
                    if(mode<14)source=new Pieces(bytes,param);
                    else source=new MemoryStream(bytes){Position=param};
                    target=new MemoryStream();
                    if((mode&1)==0)CompressionBrotli.CompressStreamBrotliDBreeze(source,target,level);
                    else CompressionBrotli.CompressStreamAsyncBrotliDBreeze(source,target,cancel,level).GetAwaiter().GetResult();
                    if(source.Position!=Math.Max(bytes.Length,mode>=14?param:0))throw new InvalidDataException();
                    result=target.ToArray();
                }else{
                    folder??=Directory.CreateDirectory(Path.Combine(".artifacts","brotli-cases",Guid.NewGuid().ToString("N"))).FullName;
                    string path=data==null?null:Path.Combine(folder,"src");
                    string dest=Path.Combine(folder,"dst");
                    if(data!=null)File.WriteAllBytes(path,data);
                    File.WriteAllBytes(dest,[1,2,3,4,5]);
                    switch(mode){
                        case 8:CompressionBrotli.CompressFileBrotliDBreeze(path,dest,level);break;
                        case 9:CompressionBrotli.DecompressFileBrotliDBreeze(path,dest);break;
                        case 10:CompressionBrotli.CompressFileAsyncBrotliDBreeze(path,dest,cancel,level).GetAwaiter().GetResult();break;
                        case 11:CompressionBrotli.DecompressFileAsyncBrotliDBreeze(path,dest,cancel).GetAwaiter().GetResult();break;
                    }
                    result=File.ReadAllBytes(dest);
                }
            }catch(NullReferenceException){code=-2;}
             catch(ArgumentNullException){code=-3;}
             catch(InvalidDataException){code=-4;}
             catch(InvalidOperationException){code=-5;}
             catch(ArgumentOutOfRangeException){code=-6;}
             catch(ArgumentException){code=-7;}
             catch(OperationCanceledException){code=-8;}
            finally{
                if(source?.CanRead==true)opened|=1;
                if(target?.CanWrite==true)opened|=2;
                source?.Dispose();
                target?.Dispose();
            }
            if(mode>=8 && mode<12 && code!=0 && !File.ReadAllBytes(Path.Combine(folder,"dst")).SequenceEqual(new byte[]{1,2,3,4,5}))opened|=4;
            output.Write(opened);
            output.Write(code<0?code:result.Length);
            if(code==0)output.Write(result);
        }
    }
}
