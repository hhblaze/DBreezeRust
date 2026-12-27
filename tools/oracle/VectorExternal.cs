using DBreeze;
using DBreeze.Transactions;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;
static class VectorExternal{
    public static void Run(string mode,string path,bool multi){
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        if(mode=="edge"){
            Mutable(e);
            return;
        }
        if(mode is "bounds-write" or "bounds-read")Boundary(e,mode=="bounds-write");
        else Graph(e,mode,multi);
    }
    // Each signed pattern gives a unit vector. Unequal powers of two
    // in the query keep scores distinct across unrelated points.
    static int Code(long id,bool changed){
        int shift=changed && (id==7||id==46)?500:0;
        return (((int)id+30+shift)*40503+27)&65535;
    }
    static int Mask<T>(T[] data) where T:struct,IConvertible{
        if(data.Length!=16)throw new Exception("external vector length");
        int result=0;
        for(int i=0;i<16;i++){
            double x=Convert.ToDouble(data[i]);
            if(Math.Abs(x)!=0.25)throw new Exception("unexpected component");
            if(x>0)result|=1<<i;
        }
        return result;
    }
    static void Graph(DBreezeEngine db,string mode,bool multi){
        bool switching=mode.StartsWith("switch-",StringComparison.Ordinal);
        if(switching)mode=mode.Substring(7);
        int initial=multi?3:1;
        int workers=switching&&(mode is "before" or "edit" or "undo")?4-initial:initial;
        if(Environment.ProcessorCount<workers)throw new Exception("not enough logical processors");
        bool alternate=mode=="alternate";
        if(alternate)mode="seed";
        bool changed=mode is "edit" or "undo" or "after";
        float[] Load(long id)=>Enumerable.Range(0,16).Select(i=>(Code(id,changed)&(1<<i))!=0?0.25f:-0.25f).ToArray();
        double[] Wide(long id)=>Array.ConvertAll(Load(id),x=>(double)x);
        F f=new(){QuantityOfLogicalProcessorToCompute=workers,BucketSize=(multi||switching)?20:100000,
            TurboQuant=new DBreeze.HNSW.TurboQuantParams{Mode=DBreeze.HNSW.eTurboQuantMode.MSE,BitWidth=3,RandomSeed=42},GetItem=Load};
        D d=new(){QuantityOfLogicalProcessorToCompute=workers,BucketSize=(multi||switching)?20:100000,GetItem=Wide};
        if(mode is "seed" or "edit" or "undo"){
            using var t=db.GetTransaction();
            t.SynchronizeTables("ef","ed");
            var ids=mode=="seed"?Enumerable.Range(-15,66).Select(i=>(long)i).ToArray():
                Enumerable.Range(51,16).Select(i=>(long)i).Concat(new long[]{7,46}).ToArray();
            t.VectorsInsert("ef",ids.Select(id=>(id,Load(alternate?0:id))).ToList(),f);
            t.VectorsInsert("ed",ids.Select(id=>(id,Wide(alternate?0:id))).ToList(),d);
            if(mode!="seed"){
                t.VectorsRemove<float[]>("ef",[-7,39,66,1000],f);
                t.VectorsRemove<double[]>("ed",[-7,39,66,1000],d);
            }
            if(mode=="edit" && Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string checkpoint){
                var handler=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!
                    .GetField("Handler",System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.NonPublic)!;
                handler.SetValue(null,(Action<string>)(phase=>{if(phase==checkpoint)Environment.Exit(86);}));
            }
            if(mode=="undo")t.Rollback();else t.Commit();
            return;
        }
        using var r=db.GetTransaction();
        foreach(string table in new[]{"ef","ed"}){
            bool single=table=="ef";
            int[] counts=new int[8];
            foreach(var row in r.SelectForward<byte[],byte[]>(table)){
                counts[row.Key[0]]++;
                if(mode=="raw")Console.WriteLine($"{table} {Convert.ToHexString(row.Key)} {Convert.ToHexString(row.Value)}");
            }
            if(mode=="raw")continue;
            int total=changed?84:66;
            if(counts[2]!=total||counts[3]!=(switching&&changed?4:multi?(changed?6:3):1)||counts[4]!=(changed?82:66)||counts.Sum()!=counts[2]+counts[3]+counts[4])throw new Exception("external graph "+string.Join(",",counts));
            long Count(bool deleted)=>single?r.VectorsCount<float[]>(table,f,deleted):r.VectorsCount<double[]>(table,d,deleted);
            Console.WriteLine($"{table} {Count(false)} {Count(true)}");
            foreach(bool skip in new[]{false,true}){
                List<long> ids=[7,-7,7,-15,66,46,99,1];
                var pick=single?r.VectorsGetByExternalId<float[]>(table,ids,f,skip).Select(x=>$"{x.Item1}/{Mask(x.Item2)}"):
                    r.VectorsGetByExternalId<double[]>(table,ids,d,skip).Select(x=>$"{x.Item1}/{Mask(x.Item2)}");
                Console.WriteLine("pick "+string.Join(",",pick));
                var all=single?r.VectorsGetAll<float[]>(table,f,skip).Select(x=>$"{x.Item1}/{Mask(x.Item2)}"):
                    r.VectorsGetAll<double[]>(table,d,skip).Select(x=>$"{x.Item1}/{Mask(x.Item2)}");
                Console.WriteLine("all "+string.Join(",",all));
                foreach(int n in new[]{1,17,26,93})
                foreach(int k in new[]{1,7,128}){
                    var q=Enumerable.Range(0,16).Select(i=>(float)((1<<i)*((Code(n,false)&(1<<i))!=0?1:-1))).ToArray();
                    var hits=single?r.VectorsSearchSimilar(table,q,k,f,skip).Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}"):
                        r.VectorsSearchSimilar(table,Array.ConvertAll(q,v=>(double)v),k,d,skip).Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}");
                    Console.WriteLine($"hit {n} {k} {string.Join(",",hits)}");
                }
            }
        }
    }
    static void Boundary(DBreezeEngine db,bool write){
        foreach(long id in new long[]{long.MinValue,-1,0,uint.MaxValue-1,uint.MaxValue,uint.MaxValue+1L,long.MaxValue})
        foreach(bool single in new[]{true,false})
        foreach(int position in new[]{0,1}){
            string table=$"x{(single?"f":"d")}{id}p{position}";
            F f=new(){QuantityOfLogicalProcessorToCompute=1};
            D d=new(){QuantityOfLogicalProcessorToCompute=1};
            using var t=db.GetTransaction();
            if(write){
                if(single){
                    var pair=new List<(long,float[])>{(id,[1,0]),(17,[0,1])};
                    if(position==1)pair.Reverse();
                    t.VectorsInsert(table,pair,f);
                }else{
                    var pair=new List<(long,double[])>{(id,[1,0]),(17,[0,1])};
                    if(position==1)pair.Reverse();
                    t.VectorsInsert(table,pair,d);
                }
                t.Commit();
                continue;
            }
            int[] types=new int[6];
            foreach(var row in t.SelectForward<byte[],byte[]>(table))types[row.Key[0]]++;
            if(types[3]!=1||types[4]!=2||types[5]!=2)throw new Exception("incomplete HNSW records");
            if(types[2]!=2)throw new Exception("incomplete HNSW nodes");
            long count=single?t.VectorsCount<float[]>(table,f):t.VectorsCount<double[]>(table,d);
            if(count!=2)throw new Exception("wrong count");
            var ids=single?t.VectorsGetAll<float[]>(table,f).Select(x=>x.Item1).ToList()
                :t.VectorsGetAll<double[]>(table,d).Select(x=>x.Item1).ToList();
            if(!ids.SequenceEqual(new long[]{id,17}.Order()))throw new Exception("wrong IDs");
            long hit=single?t.VectorsSearchSimilar(table,new float[]{1,0},1,f).Single().externalId
                :t.VectorsSearchSimilar(table,new double[]{1,0},1,d).Single().externalId;
            if(hit!=id)throw new Exception("wrong hit");
            Console.WriteLine($"{table} {types[2]} ok");
        }
    }
    static void Mutable(DBreezeEngine db){
        int isolatedLoads=0;
        bool available=false;
        var isolated=new F{QuantityOfLogicalProcessorToCompute=1,BucketSize=1,GetItem=_=>{
            Interlocked.Increment(ref isolatedLoads);
            return available?[1f,0f]:null;
        }};
        foreach(int id in new[]{7,8}){
            using var t=db.GetTransaction();
            if(id==8){
                try{
                    t.VectorsInsert("separate",[(id,[1,0])],isolated);
                    throw new Exception("missing entry point accepted");
                }catch(InvalidDataException){
                    Console.WriteLine($"unavailable {t.VectorsCount("separate",isolated)} {isolatedLoads}");
                }
                available=true;
            }
            t.VectorsInsert("separate",[(id,[1,0])],isolated);
            t.Commit();
        }
        using(var t=db.GetTransaction()){
            Console.WriteLine($"separate {t.VectorsCount<float[]>("separate",isolated)} {isolatedLoads}");
        }
        int flip=0;
        int reads=0;
        float[] Load(long id){
            Interlocked.Increment(ref reads);
            if(flip==2 && id==7)return null;
            return ((flip==1) ^ (id==7))?[1f,0f]:[0f,1f];
        }
        F config=new(){GetItem=Load,QuantityOfLogicalProcessorToCompute=1};
        D other=new(){GetItem=id=>Array.ConvertAll(Load(id),x=>(double)x),QuantityOfLogicalProcessorToCompute=1};
        using(var t=db.GetTransaction()){
            t.SynchronizeTables("moving","also");
            t.VectorsInsert("moving",new List<(long,float[])>{(7,[1,0]),(8,[0,1])},config);
            t.VectorsInsert("also",new List<(long,double[])>{(7,[1,0]),(8,[0,1])},other);
            t.Commit();
        }
        using(var t=db.GetTransaction()){
            foreach(int i in new[]{0,1,2,0}){
                flip=i;
                reads=0;
                foreach(var row in t.VectorsGetByExternalId<float[]>("moving",[7,0,8,7],config))
                    Console.WriteLine($"point {i} {row.Item1} {(row.Item2==null?"null":row.Item2[0].ToString())}");
                if(reads!=3)throw new Exception("missing point loads");
                reads=0;
                foreach(var row in t.VectorsGetAll<float[]>("moving",config))
                    Console.WriteLine($"list {i} {row.Item1} {(row.Item2==null?"null":row.Item2[0].ToString())}");
                if(reads!=2)throw new Exception("missing list loads");
                reads=0;
                try{Console.WriteLine($"hit {i} {t.VectorsSearchSimilar("moving",new float[]{1,0},1,config).First().externalId}");}
                catch(Exception ex) when(i==2 && ex.GetBaseException() is InvalidDataException){Console.WriteLine($"hit {ex.GetBaseException().GetType().Name}");}
            }
        }
        using(var t=db.GetTransaction()){
            if(t.VectorsGetAll<float[]>("moving").First().Item2!=null)throw new Exception("expected null payload");
            Console.WriteLine("absent float null");
            if(t.VectorsGetAll<double[]>("also").First().Item2!=null)throw new Exception("expected null payload");
            Console.WriteLine("absent double null");
        }
    }
}
