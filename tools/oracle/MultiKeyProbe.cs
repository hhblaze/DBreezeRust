using DBreeze.Utils;
using Key = (int A, int B, int C);
using Pair = ((int A,int B,int C) Key,string Value);

static partial class MultiKeyProbe
{
    static byte[] Encode(object value){
        var e=new Biser.Encoder();
        var snapshot=((IEnumerable<Pair>)value).ToList();
        e.Add(snapshot.Count);
        foreach(var (k,v) in snapshot)
            e.Add(k.A).Add(k.B).Add(k.C).Add(v);
        return e.Encode();
    }
    static object Decode(byte[] data,Type type){
        if(type!=typeof(IEnumerable<Pair>))throw new InvalidDataException(type.ToString());
        var d=new Biser.Decoder(data);
        var rows=new List<Pair>();
        for(int n=d.GetInt();n>0;n--){
            rows.Add(((d.GetInt(),d.GetInt(),d.GetInt()),d.GetString()));
        }
        return rows;
    }
    static string Format(IEnumerable<Pair> values)=>string.Join("|",values.Select(row=>$"{row.Key.A},{row.Key.B},{row.Key.C}={row.Value}"));
    static void Check(bool success,string label){
        if(!success)throw new InvalidDataException(label);
    }
    // Each DBreeze type exposes the same operations without a shared interface.
    // Bind exact overloads at compile time so changes in the DLL fail the build.
    delegate bool Lookup(Key key,out string value);
    sealed record Operations(Func<long> Count,Action<Key,string> Add,Action<Key,string> Set,
        Func<Key,string> Item,Func<Key,string> Get,Func<Key,bool> Contains,Lookup TryGetValue,
        Func<IEnumerable<Pair>> GetAll, Func<object[],IEnumerable<Pair>> GetByKeyStart,
        Action<Key> Remove, Action<object[]> RemovePrefix,Action Clear,
        Func<byte[]> Serialize, Action<byte[]> Deserialize);

    static Operations Bind(MultiKeyDictionary<Key,string> d) =>
        new(()=>d.Count,d.Add,(k,v)=>d[k]=v,k=>d[k],d.Get,d.Contains,d.TryGetValue,
            d.GetAll,d.GetByKeyStart,d.Remove,d.Remove,d.Clear,d.Serialize,d.Deserialize);
    static Operations Bind(MultiKeySortedDictionary<Key,string> d) =>
        new(()=>d.Count,d.Add,(k,v)=>d[k]=v,k=>d[k],d.Get,d.Contains,d.TryGetValue,
            d.GetAll,d.GetByKeyStart,d.Remove,d.Remove,d.Clear,d.Serialize,d.Deserialize);
    static Operations Bind(MultiKeyConcurrentSortedDictionary<Key,string> d) =>
        new(()=>d.Count,d.Add,(k,v)=>d[k]=v,k=>d[k],d.Get,d.Contains,d.TryGetValue,
            d.GetAll,d.GetByKeyStart,d.Remove,d.Remove,d.Clear,d.Serialize,d.Deserialize);
    public static void Exchange(string action,string path){
        Directory.CreateDirectory(path);
        string Sample(string label,byte[] bytes){
            string file=Path.Combine(path,label+".bin");
            if(action=="write")File.WriteAllBytes(file,bytes);
            else if(action!="read")throw new ArgumentException(action);
            var wire=File.ReadAllBytes(file);
            Check(wire.SequenceEqual(bytes),label+" payload");
            return file;
        }
        void Exercise(string name,Operations d){
            MultiKeyDictionary.ByteArraySerializator=null;
            MultiKeyDictionary.ByteArrayDeSerializator=null;
            Check(d.Serialize()==null,"unconfigured serializer");
            d.Add((7,8,9),"temp");
            d.Deserialize([1]);
#if DBREEZE_144
            Check(d.Count()==1,"unconfigured deserializer");
#else
            Check(d.Count()==(name=="concurrent"?1:0),"unconfigured deserializer");
#endif
            d.Clear();
            MultiKeyDictionary.ByteArraySerializator=Encode;
            MultiKeyDictionary.ByteArrayDeSerializator=Decode;
            var log=new List<string>();
            void Dump(string stage){
                IEnumerable<Pair> rows=d.GetAll();
                var pairs=rows.ToList();
                Check(pairs.Count==d.Count(),stage);
                log.Add($"{stage} {pairs.Count} {Format(pairs)}");
            }
            d.Add((2,3,1),"first");
            d.Add((1,1,1),"one");
            d.Add((2,1,1),"old");
            d.Add((2,3,-7),"negative");
            d.Add((2,3,0),"zero");
            d.Add((-1,7,9),"last");
            d.Set((2,1,1),"two");
            Check(d.Item((2,1,1))=="two" && d.Item((9,9,9))==null,"indexer");
            Dump("seed");
            Check(d.Contains((2,1,1)) && !d.Contains((2,1,2)),"contains");
            Check(d.Get((2,1,1))=="two" && d.Get((1,1,2))==null,"get");
            string v;
            Check(d.TryGetValue((2,3,-7),out v) && v=="negative","lookup");
            foreach(object[] prefix in new object[][]{[],[2],[2,3],[2,3,1],[9],[2,-1]}){
                IEnumerable<Pair> r=d.GetByKeyStart(prefix);
                log.Add($"prefix {prefix.Length} {Format(r)}");
            }
            d.Remove((2,3,-7));
            d.RemovePrefix(new object[]{1});
            d.RemovePrefix(new object[]{9,9});
            d.Add((3,4,0),"new");
            d.Add((2,3,4),"日本");
            Dump("reuse");
            d.RemovePrefix(new object[]{2,1});
            Dump("cut");
            var file=Sample(name,d.Serialize());
            d.Clear();
            Check(d.Count()==0,"clear");
            d.Deserialize(File.ReadAllBytes(file));
            Dump("restored");
            d.Add((7,8,9),null);
            Check(d.Contains((7,8,9)) && d.TryGetValue((7,8,9),out v) && v==null,"stored null");
            Check(!d.TryGetValue((7,8,10),out v) && v==null,"absent value");
            Dump("null");
            d.RemovePrefix([]);
            Dump("empty-prefix");
            d.RemovePrefix([7,8,9]);
            Dump("full-prefix");
            Sample(name+"-log",System.Text.Encoding.UTF8.GetBytes(string.Join("\n",log)));
        }
        try{
            var plain=new MultiKeyDictionary<Key,string>();
            var sorted=new MultiKeySortedDictionary<Key,string>();
            var concurrent=new MultiKeyConcurrentSortedDictionary<Key,string>();
            try{
                Check(plain.Sync==null && sorted.Sync==null,"initial lock");
                Exercise("plain",Bind(plain));
                Exercise("sorted",Bind(sorted));
                Exercise("concurrent",Bind(concurrent));
            }finally{concurrent.Dispose();}
            var copy=plain.CloneMultiKeyDictionary();
            var ordered=sorted.CloneMultiKeySortedDictionary();
            Check(copy.Count==plain.Count && ordered.Count==sorted.Count,"clone count");
            Check(Format(copy.GetAll())==Format(plain.GetAll()) &&
                  ordered.Get((2,3,1))=="first","clone rows");
            var single=new MultiKeySortedDictionary<Key,string>();
            single.Add((1,2,3),"three");
            var clone=single.CloneMultiKeySortedDictionary();
            Check(clone.Count==1 && clone.Get((1,2,3))=="three" &&
                  Format(single.GetAll())=="1,2,3=three","clone lookup");
#if DBREEZE_144
            Check(clone.Serialize().SequenceEqual(single.Serialize()) &&
                  Format(clone.GetAll())=="1,2,3=three" && Format(clone.GetByKeyStart(1))=="1,2,3=three","clone enumeration");
#else
            static void ExpectBrokenEnumerator(Func<IEnumerable<Pair>> read){
                try { read().ToArray(); }
                catch(NullReferenceException) { return; }
                throw new InvalidDataException("Review sorted dictionary clone observation for this DLL");
            }
            ExpectBrokenEnumerator(clone.GetAll);
            ExpectBrokenEnumerator(()=>clone.GetByKeyStart(1));
            Console.WriteLine("KNOWN FAILURE .NET sorted clone cannot enumerate a single key");
#endif
            copy.Clear();
            ordered.Clear();
            Check(plain.Count>0 && sorted.Count>0,"independent snapshots");
        }finally{
            MultiKeyDictionary.ByteArraySerializator=null;
            MultiKeyDictionary.ByteArrayDeSerializator=null;
        }
        Console.WriteLine($"PASS .NET MultiKeyDictionary {action}");
    }
}
