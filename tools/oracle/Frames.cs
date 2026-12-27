using DBreeze.Utils;
using System.Text;

static class Frames
{
    // Fail on a 65th callback before it can consume either trailing byte.
    public static void Guard(){
        var e=new Biser.Encoder();
        e.Add(Enumerable.Range(0,64),i=>e.Add((byte)(i+33)).Add((uint)i)).Add((byte)165);
        var d=new Biser.Decoder(e.Encode());
        int count=0;
        var mixed=new List<(byte,uint)>();
        d.GetCollection(()=>{
            if(++count>64)throw new InvalidDataException("mixed progress");
            return (d.GetByte(),d.GetUInt());
        },mixed);
        if(mixed.Count!=64||mixed[0]!=(33,0)||mixed[1]!=(34,1)||d.GetByte()!=165)
            throw new InvalidDataException("mixed bytes");
        Console.WriteLine($"PASS mixed bytes first {mixed[0]}, second {mixed[1]}, count {mixed.Count}");
        e=new Biser.Encoder();
        e.Add(Enumerable.Range(0,64),i=>e.Add((byte)i).Add((byte)(i+1))).Add((byte)165).Add((byte)90);
        byte[] stream=e.Encode();
        foreach(bool iterator in new[]{true,false}){
            d=new Biser.Decoder(stream);
            int pairs=0;
            (byte,byte) ReadPair(){
                if(pairs==64)throw new Limit();
                ++pairs;
                return (d.GetByte(),d.GetByte());
            }
            if(iterator){foreach(var item in d.GetCollection())ReadPair();}
            else d.GetCollection(ReadPair,new List<(byte,byte)>());
            if(pairs!=64||d.GetByte()!=165||d.GetByte()!=90)throw new InvalidDataException("guard position");
            Console.WriteLine($"PASS {(iterator?"iterator":"list")} {pairs} pairs, next bytes 165 90");
        }
    }
    sealed class Limit:Exception {}

    sealed class Message(int id):Biser.IEncoder,Biser.IJSEncoder
    {
        public Biser.Encoder BiserEncoder(Biser.Encoder existingEncoder=null)
            =>new Biser.Encoder(existingEncoder).Add(id).Add((byte)(id>>8));
        public Biser.Encoder BiserJSEncoder(Biser.Encoder existingEncoder=null)
            =>new Biser.Encoder(existingEncoder).JSAdd(id).JSAdd((id&1)!=0);
    }
    static IEnumerable<int> Inputs(){
        for(int i=0;i<4096;i++)yield return unchecked((int)((uint)i*2654435761U));
    }
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var block=new MemoryStream();
        using var writer=new BinaryWriter(block);
        int count=0;
        void Record(byte[] value){
            count++;
            writer.Write(checked((short)value.Length));
            writer.Write(value);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }
        void Samples(string label,Func<int,byte[]> write){
            foreach(int i in Inputs())Record(write(i));
            Flush(label);
        }
        Samples("encoder-ctor",i=>{
            var root=new Biser.Encoder();
            root.Add((byte)165);
            var child=new Biser.Encoder(root).Add(i);
            if(child.Encode()!=null)throw new InvalidDataException("nested encode");
            new Biser.Encoder(child).Add((byte)90);
            child.Add((byte)7);
            return root.Encode();
        });
        Record(new Biser.Encoder((Biser.IEncoder)null).Encode());
        Samples("object-ctor",i=>new Biser.Encoder(new Message(i)).Encode());
        Samples("add-object",i=>new Biser.Encoder().Add((Biser.IEncoder)null).Add(new Message(i)).Add((byte)90).Encode());
        Samples("binary-interface",i=>((Biser.IEncoder)new Message(i)).BiserEncoder().Encode());
        Samples("js-interface",i=>((Biser.IJSEncoder)new Message(i)).BiserJSEncoder().Encode());
        Samples("encode",i=>{
            var e=new Biser.Encoder().Add(i);
            var copy=e.Encode();
            copy[0]^=255;
            try{e.Add((byte)7);throw new InvalidDataException("write after encode");}
            catch(ObjectDisposedException){return e.Encode();}
        });
        void Decoder(byte[] input){
            var d=new Biser.Decoder(input);
            try{Record([(byte)(d.CheckNull()?1:0),d.GetByte(),d.GetByte()]);}
            catch(FormatException){Record([3,d.GetByte(),d.GetByte()]);}
        }
        Decoder(null);
        Decoder([]);
        for(int i=0;i<256;i++)Decoder([(byte)i]);
        foreach(int i in Inputs())Decoder([..BitConverter.GetBytes(i),165,90]);
        Flush("decoder-ctor");

        int[] lengths=[..Enumerable.Range(0,256),256,257,4096,16383,16384,16385];
        byte[] Sequence(int n,bool octets=false){
            var e=new Biser.Encoder();
            e.Add(n<0?null:Enumerable.Range(0,n),i=>{
                if(octets)e.Add((byte)(i+11));
                else e.Add((uint)(i%111));
            });
            return e.Add((byte)165).Add((byte)90).Encode();
        }
        Record(Sequence(-1));
        foreach(int n in lengths)Record(Sequence(n));
        foreach(int n in Enumerable.Range(0,256)){
            var e=new Biser.Encoder();
            int calls=0;
            e.Add(Enumerable.Range(0,n).Select(i=>i%3==0?null:i%3==1?"":"🐝"),
                text=>{calls++;e.Add(text);});
            Record([(byte)calls,..e.Encode()]);
        }
        {
            var e=new Biser.Encoder();
            try{e.Add(new byte[]{8,9},x=>{if(x==9)throw new Limit();e.Add(x);});}
            catch(Limit){}
            Record(e.Encode());
        }
        Flush("collection-write");

        foreach(string label in new[]{"collection-iter","collection-list","collection-set","collection-map"}){
            foreach(bool precheck in new[]{false,true}){
                foreach(int n in lengths.Prepend(-1)){
                    var src=Sequence(n,label=="collection-iter");
                    if(label=="collection-map"){
                        var w=new Biser.Encoder();
                        w.Add(n<0?null:Enumerable.Range(0,n),i=>w.Add((uint)(i%64)).Add((uint)((i+15)%128)));
                        src=w.Add((byte)165).Add((byte)90).Encode();
                    }
                    var d=new Biser.Decoder(src);
                    var items=new List<byte>{250};
                    bool skip=precheck&&d.CheckNull();
                    int calls=0;
                    void Step(){if(++calls>n)throw new InvalidDataException(label+" bound");}
                    byte status=0;
                    if(!skip)switch(label){
                        case "collection-iter":
                            foreach(var cursor in d.GetCollection(precheck)){
                                Step();
                                items.Add(cursor.GetByte());
                            }
                            break;
                        case "collection-list":
                            d.GetCollection(()=>{Step();return (byte)d.GetUInt();},items,precheck);
                            break;
                        case "collection-set":{
                            var set=new SortedSet<byte>(items);
                            d.GetCollection(()=>{Step();return (byte)d.GetUInt();},set,precheck);
                            items=set.ToList();
                            break;
                        }
                        case "collection-map":{
                            var dict=new SortedDictionary<uint,uint>();
                            try{d.GetCollection(()=>{Step();return d.GetUInt();},()=>d.GetUInt(),dict,precheck);}
                            catch(ArgumentException ex) when(ex.GetType()==typeof(ArgumentException)){status=1;}
                            foreach(var kv in dict){items.Add((byte)kv.Key);items.Add((byte)kv.Value);}
                            break;
                        }
                    }
                    Record([status,d.GetByte(),d.GetByte(),..BitConverter.GetBytes(calls),..items]);
                }
            }
            if(label=="collection-list"){
                foreach(int n in Enumerable.Range(0,256)){
                    var w=new Biser.Encoder();
                    w.Add(Enumerable.Range(0,n),i=>w.Add((byte)(i+33)).Add((uint)(i%128))).Add((byte)165);
                    var d=new Biser.Decoder(w.Encode());
                    var items=new List<(byte,uint)>();
                    d.GetCollection(()=>{
                        if(items.Count>=n)throw new InvalidDataException("mixed progress");
                        return (d.GetByte(),d.GetUInt());
                    },items);
                    Record([d.GetByte(),..items.SelectMany(pair=>new byte[]{pair.Item1,(byte)pair.Item2})]);
                }
                foreach(int n in lengths){
                    var w=new Biser.Encoder();
                    w.Add(new[]{n,1},k=>w.Add(Enumerable.Range(0,k),i=>w.Add((uint)(i%128)))).Add((byte)165);
                    var d=new Biser.Decoder(w.Encode());
                    var lists=new List<List<byte>>();
                    d.GetCollection(()=>{
                        if(lists.Count>=2)throw new InvalidDataException("nested progress");
                        var values=new List<byte>();
                        d.GetCollection(()=>{
                            if(values.Count>n)throw new InvalidDataException("inner progress");
                            return (byte)d.GetUInt();
                        },values);
                        return values;
                    },lists);
                    if(lists.Count!=2||lists[0].Count!=n||lists[1].Count!=1)throw new InvalidDataException("nested state");
                    Record([d.GetByte(),..lists[0],..lists[1]]);
                }
            }
            if(label=="collection-iter"){
                foreach(int n in lengths){
                    var d=new Biser.Decoder(Sequence(n,true));
                    byte status=0;
                    foreach(var item in d.GetCollection()){
                        status=item.GetByte();
                        break;
                    }
                    // Leaving an enumerator early does not restore its prefix.
                    Record([status,d.GetByte(),..BitConverter.GetBytes(d.GetUInt()),d.GetByte()]);
                }
            }
            Flush(label);
        }
    }
}
