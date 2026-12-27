using DBreeze.Utils;
using Mode=DBreeze.Utils.Compression.eCompressionMethod;
using System.Text;

static class ProtoFields
{
    const int Count=263;
    static readonly byte[][] Extras=[
        [10],[10,1],[10,3,7],[99,0,20,1,7],[10,128,128,128,128],
        [10,128,128,128,128,1],[128,128,128,128],[128,128,128,128,1],
        [1,0,1,0],[1,1,9,2,2,5],[1,1,9,1,1,8],
        [0,2,3,3],[0,2,0,0],[0,1,0],[0,1,2,7],
        [1,255,1,4,9],[1,65,1,1,9,1,65,0],[1,65,0,1,65,0],
        [1,65,1,128,128,128,128,1],[1,65,3,1,0],[1,65,2,1,9,0],
        [0,0,128,128,128,128,0],[1,128,128,128,128,1],
        [10,0,10,1,255,10,0],[1,0,0,0,0,0],[0,0,1,255,0]
    ];
    // Keep probes of malformed uint-map lengths small. Only use hand-checked
    // cases here. The .NET decoder allocates the declared value before reading.
    static byte[] Encode(int kind,int i,Mode mode){
        int n=i<0?0:i<256?i:new[]{256,257,511,1024,4096,16383,16384}[i-256];
        byte[] payload=new byte[n];
        for(int p=0;p<n;p++)payload[p]=(byte)(i+17*p);
        uint x=(i%7) switch {0=>127u,1=>128u,2=>16384u,3=>268435455u,4=>268435456u,5=>uint.MaxValue,_=>42u};
        List<byte[]> list=i<0?null:[null,[],payload,[]];
        return kind switch{
            0=>Biser.Encode_PROTO_ListByteArray(i==-1?[]:list),
            1=>Biser.Encode_DICT_PROTO_UINT_BYTEARRAY(i==-2?null:i==-1?new Dictionary<uint,byte[]>():
                new Dictionary<uint,byte[]>{{9,payload},{0,null},{x,[]}},mode),
            2=>Biser.Encode_DICT_PROTO_STRING_BYTEARRAYHASHSET(i==-2?null:i==-1?new Dictionary<string,List<byte[]>>():
                new Dictionary<string,List<byte[]>>{{"猫",null},{"",[]},{"A",list}},mode),
            _=>Biser.Encode_DICT_PROTO_STRING_UINTHASHSET(i==-2?null:i==-1?new Dictionary<string,HashSet<uint>>():
                new Dictionary<string,HashSet<uint>>{{"猫",null},{"",[]},{"A",[8,1,0,x]}},mode)
        };
    }

    static byte[] Decode(int kind,byte[] data,int destination,Mode mode=Mode.NoCompression){
        using var buffer=new MemoryStream();
        using var writer=new BinaryWriter(buffer);
        List<byte[]> list=null;
        Dictionary<uint,byte[]> ints=destination==1?null:new();
        Dictionary<string,List<byte[]>> blobs=destination==1?null:new();
        Dictionary<string,HashSet<uint>> sets=destination==1?null:new();
        if(destination==2){ints.Add(0,[42]);blobs.Add("A",[[42]]);sets.Add("A",[42]);}
        try{
            switch(kind){
                case 0:list=Biser.Decode_PROTO_ListByteArray(data);break;
                case 1:Biser.Decode_DICT_PROTO_UINT_BYTEARRAY(data,ints,mode);break;
                case 2:Biser.Decode_DICT_PROTO_STRING_BYTEARRAYHASHSET(data,blobs,mode);break;
                case 3:Biser.Decode_DICT_PROTO_STRING_UINTHASHSET(data,sets,mode);break;
            }
            writer.Write((byte)0);
        }
        catch(NullReferenceException){writer.Write((byte)1);}
        catch(ArgumentException e) when(e.GetType()==typeof(ArgumentException)){writer.Write((byte)2);}
        catch(IndexOutOfRangeException){writer.Write((byte)3);}
        catch(FormatException){writer.Write((byte)4);}
        void Bytes(byte[] b){
            writer.Write(b?.Length??-1);
            if(b!=null)writer.Write(b);
        }
        void Items(List<byte[]> items){
            writer.Write(items?.Count??-1);
            if(items!=null)foreach(var b in items)Bytes(b);
        }
        switch(kind){
            case 0:Items(list);break;
            case 1:
                writer.Write(ints?.Count??-1);
                if(ints!=null)foreach(var pair in ints.OrderBy(p=>p.Key)){
                    writer.Write(pair.Key);Bytes(pair.Value);
                }
                break;
            case 2:
                writer.Write(blobs?.Count??-1);
                if(blobs!=null)foreach(var pair in blobs.OrderBy(p=>p.Key,StringComparer.Ordinal)){
                    Bytes(Encoding.UTF8.GetBytes(pair.Key));Items(pair.Value);
                }
                break;
            case 3:
                writer.Write(sets?.Count??-1);
                if(sets!=null)foreach(var pair in sets.OrderBy(p=>p.Key,StringComparer.Ordinal)){
                    Bytes(Encoding.UTF8.GetBytes(pair.Key));
                    writer.Write(pair.Value.Count);
                    foreach(var value in pair.Value.Order())writer.Write(value);
                }
                break;
        }
        return buffer.ToArray();
    }

    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var stream=new MemoryStream();
        using var writer=new BinaryWriter(stream);
        int count=0;
        void Record(byte[] value){
            count++;
            writer.Write(checked((short)(value?.Length??-1)));
            if(value!=null)writer.Write(value);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{stream.Length}\n"));
            stream.WriteTo(output);
            stream.SetLength(0);
            count=0;
        }
        for(int kind=0;kind<4;kind++){
            string label=new[]{"list","uint","blobs","sets"}[kind];
            Mode[] modes=kind==0?[Mode.NoCompression]:[Mode.NoCompression,Mode.Gzip];
            foreach(var mode in modes)
                for(int i=-2;i<Count;i++){
                    var bytes=Encode(kind,i,mode);
                    Record(mode==Mode.Gzip && bytes!=null?Compression.GZip_Decompress(bytes):bytes);
                }
            Flush(label+"-write");
            Record(Decode(kind,null,0));
            Record(Decode(kind,[],0));
            for(int i=0;i<256;i++)Record(Decode(kind,[(byte)i],0));
            for(int i=0;i<65536;i++)Record(Decode(kind,[(byte)i,(byte)(i>>8)],0));
            for(int destination=0;destination<3;destination++){
                foreach(var data in Extras)Record(Decode(kind,data,destination));
                foreach(var mode in modes)
                    for(int i=-2;i<Count;i++)Record(Decode(kind,Encode(kind,i,mode),destination,mode));
            }
            Flush(label+"-read");
        }
    }
}
