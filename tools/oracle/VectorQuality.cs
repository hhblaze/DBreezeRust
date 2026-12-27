using DBreeze;
using DBreeze.HNSW;
using DBreeze.Transactions;
using System.IO.Compression;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static class VectorQuality {
    const string Table = "quality";
    const int Dim = 16;

    // Generate independent arrays for the reference queries.
    static int[][] Samples(int count) {
        uint state=11;
        return Enumerable.Range(0,2*count+100).Select(_ => {
            var v=new int[Dim];
            for(int j=0;j<Dim;++j) {
                state=unchecked(state*1664525u+1013904223u);
                v[j]=(int)(state>>16)-32768;
            }
            return v;
        }).ToArray();
    }
    // Exercise scalar tails and every SIMD reduction boundary in TurboQuantMath.
    public static void Cases(){
        using var engine=new DBreezeEngine(MemoryIsolation.Configuration());
        foreach(int prefix in new[]{6,7})
        foreach(int dim in new[]{7,8,9,15,16,17,31,32,33,64,127,128,255,256}){
            int bits=1+(dim+dim/8)%8;
            int seed=dim%3==0?0:dim%3==1?-17:42;
            var parameters=new F{
                QuantityOfLogicalProcessorToCompute=1,
                TurboQuant=new TurboQuantParams{
                    Mode=prefix==6?eTurboQuantMode.MSE:eTurboQuantMode.InnerProduct,
                    BitWidth=bits,RandomSeed=seed
                }
            };
            string table=$"case{prefix}_{dim}";
            var v=Enumerable.Range(0,dim).Select(i=>(float)((i*47+11)%107-53)).ToArray();
            var batch=new List<(long,float[])>{(17,v)};
#if DBREEZE_144
            var original=v.ToArray();
            void VerifySource(){
                if(batch.Count!=1 || batch[0].Item1!=17 || !ReferenceEquals(batch[0].Item2,v) ||
                    !v.AsSpan().SequenceEqual(original))
                    throw new InvalidDataException($"caller buffer changed in {table}");
            }
#endif
            using(var t=engine.GetTransaction()){
                t.VectorsInsert(table,batch,parameters);
#if DBREEZE_144
                VerifySource();
#endif
                t.Commit();
            }
            using var r=engine.GetTransaction();
            var bytes=r.SelectForward<byte[],byte[]>(table).Single(x=>x.Key[0]==prefix).Value;
            var restored=r.VectorsGetByExternalId<float[]>(table,[17],parameters).Single().Item2;
#if DBREEZE_144
            VerifySource();
#else
            // Older versions modified the caller's coordinates in place.
            if(v.SequenceEqual(restored)!=(prefix==6))throw new InvalidDataException($"caller buffer changed in {table}");
#endif
            Console.WriteLine($"{prefix} {dim} {bits} {seed} {Convert.ToHexString(bytes)} {Convert.ToHexString(System.Runtime.InteropServices.MemoryMarshal.AsBytes(restored.AsSpan()))}");
        }
        var options=new F{QuantityOfLogicalProcessorToCompute=1};
        using(var t=engine.GetTransaction()){
            t.VectorsInsert("tie",Enumerable.Range(1,42).Select(i=>((long)i,new[]{1f,0f})).ToList(),options);
            t.Commit();
        }
        using var reader=engine.GetTransaction();
        foreach(var k in new[]{1,2,4,10,19,32,42})
            Console.WriteLine($"tie {k} {string.Join(",",reader.VectorsSearchSimilar("tie",[1f,0f],k,options).Select(h=>h.externalId))}");
    }

    public static void Run(string[] args) {
        if(args[1]=="cases"){Cases();return;}
        string action=args[1], folder=args[2], mode=args[3];
        int n=int.Parse(args[4]);
        var data=Samples(n);
        float[] Single(int i)=>Array.ConvertAll(data[i],x=>(float)x);
        double[] Double(int i)=>Array.ConvertAll(data[i],x=>(double)x);
        bool wide=mode=="f64";
        var f=new F{QuantityOfLogicalProcessorToCompute=1};
        var d=new D{QuantityOfLogicalProcessorToCompute=1};
        if(mode.StartsWith('m') || mode.StartsWith('p')){
            f.TurboQuant=new TurboQuantParams{
                Mode=mode.StartsWith('m')?eTurboQuantMode.MSE:eTurboQuantMode.InnerProduct,
                BitWidth=int.Parse(mode.Substring(1)),
                RandomSeed=42
            };
        }
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=folder});
        void Delete(Transaction owner){
            var remove=Enumerable.Range(0,n).Where(id=>id%37==0).Select(id=>(long)id).ToList();
            if(wide)owner.VectorsRemove<double[]>(Table,remove,d);
            else owner.VectorsRemove<float[]>(Table,remove,f);
            owner.Commit();
        }
        if(action=="edit"){
            using var previous=e.GetTransaction();
            Delete(previous);
        }
        using var tx=e.GetTransaction();
        if(action is "create" or "edit" or "edit-same"){
            bool edit=action!="create";
            if(action=="edit-same") Delete(tx);
            var ids=Enumerable.Range(0,n).Where(i=>!edit || i%74==0);
            int Index(int i)=>edit?n+100+i:i;
            if(wide)tx.VectorsInsert(Table,ids.Select(i=>((long)i,Double(Index(i)))).ToList(),d);
            else tx.VectorsInsert(Table,ids.Select(i=>((long)i,Single(Index(i)))).ToList(),f);
            tx.Commit();
            return;
        }
        if(action is not ("read" or "reread"))throw new ArgumentException(action);
        string dest=args[5];
        using(var rows=new BinaryWriter(File.Create(dest+".rows"))){
            foreach(var row in tx.SelectForward<byte[],byte[]>(Table)){
                byte[] value=row.Value;
                if(row.Key[0]==5){
                    using var stream=new GZipStream(new MemoryStream(value),CompressionMode.Decompress);
                    using var raw=new MemoryStream();
                    stream.CopyTo(raw);
                    value=raw.ToArray();
                }
                rows.Write((byte)row.Key.Length);
                rows.Write(row.Key);
                rows.Write(value.Length);
                rows.Write(value);
            }
        }
        using(var vectors=new BinaryWriter(File.Create(dest+".vectors"))){
            foreach(bool deleted in new[]{false,true}){
                long count=wide?tx.VectorsCount<double[]>(Table,d,deleted):tx.VectorsCount<float[]>(Table,f,deleted);
                vectors.Write(count);
            }
            if(wide) {
                foreach(var (id,v) in tx.VectorsGetAll<double[]>(Table,d,true)){
                    vectors.Write(id);
                    foreach(var x in v)vectors.Write(x);
                }
            }else{
                foreach(var (id,v) in tx.VectorsGetAll<float[]>(Table,f,true)){
                    vectors.Write(id);
                    foreach(var x in v)vectors.Write(x);
                }
            }
        }
        using var hits=new StreamWriter(dest+".hits");
        void Query(int i,int k,bool live){
            var results=wide
                ?tx.VectorsSearchSimilar(Table,Double(i),k,d,live).Select(h=>$"{h.externalId}/{BitConverter.DoubleToUInt64Bits(h.distance):X16}")
                :tx.VectorsSearchSimilar(Table,Single(i),k,f,live).Select(h=>$"{h.externalId}/{BitConverter.SingleToUInt32Bits(h.distance):X8}");
            hits.WriteLine($"{i} {k} {(live?1:0)} {string.Join(" ",results)}");
        }
        for(int i=0;i<100;i++){
            int id=i*97%n;
            if(action=="reread" && id%37==0)id=id%74==0?n+100+id:id+1;
            Query(id,1,true);
            Query(n+i,1,true);
            Query(n+i,10,true);
        }
        for(int i=0;i<16;++i)Query(37*i%n,10,false);
    }
}
