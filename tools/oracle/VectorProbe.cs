using DBreeze;
using DBreeze.Transactions;
using DBreeze.Utils;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static class VectorProbe {
    // Isolate the Composer's entry-point reference from Rollback. Only
    // the lifetime of the transaction and the flush trigger vary.
    static void EntryCycles(DBreezeEngine db) {
        foreach (bool single in new[]{true,false})
        foreach (string op in new[]{"batch","reuse","restart","search","remove"})
        foreach (int n in new[]{2,3,7}) {
            string name=$"{(single?'f':'d')}-{op}-{n}";
            var f=new F{QuantityOfLogicalProcessorToCompute=1};
            var d=new D{QuantityOfLogicalProcessorToCompute=1};
            void Add(Transaction t,int start,int length){
                var ids=Enumerable.Range(start,length);
                if(single)t.VectorsInsert(name,ids.Select(id=>((long)id,id==1?new float[]{1,0}:new float[]{0,1})).ToList(),f);
                else t.VectorsInsert(name,ids.Select(id=>((long)id,id==1?new double[]{1,0}:new double[]{0,1})).ToList(),d);
            }
            void Search(Transaction t,string phase) {
                var hits=single
                    ?t.VectorsSearchSimilar(name,new float[]{0,1},10,f).Select(x=>x.externalId)
                    :t.VectorsSearchSimilar(name,new double[]{0,1},10,d).Select(x=>x.externalId);
                Console.WriteLine($"{name} {phase} [{string.Join(",",hits)}]");
            }
            if(op=="restart"){
                using var first=db.GetTransaction();
                Add(first,1,1);
                first.Commit();
            }
            using (var t=db.GetTransaction()){
                if(op=="batch")Add(t,1,n);
                else {
                    if(op!="restart"){
                        Add(t,1,1);
                        if(op=="reuse")t.Commit();
                        if(op=="search")Search(t,"trigger");
                        if(op=="remove"){
                            if(single)t.VectorsRemove<float[]>(name,[99],f);
                            else t.VectorsRemove<double[]>(name,[99],d);
                        }
                    }
                    Add(t,2,n-1);
                }
                t.Commit();
                Search(t,"same");
            }
            using var read=db.GetTransaction();
            Search(read,"fresh");
            var fields=read.SelectForward<byte[],byte[]>(name).Select(r=>Convert.ToHexString(r.Key)+"="+Convert.ToHexString(r.Value));
            Console.WriteLine($"{name} raw [{string.Join(",",fields)}]");
        }
    }

    // The address and the cached coordinates do not necessarily belong
    // to the same revision of the external ID after Rollback.
    static void CoordinateCycles(DBreezeEngine db, bool readOnly) {
        foreach (bool single in new[]{true,false})
        foreach (bool warm in new[]{false,true})
        foreach (bool flush in new[]{false,true}) {
            string name=$"{(single?'f':'d')}-{(warm?"warm":"cold")}-{(flush?"flush":"pending")}";
            var f=new F{QuantityOfLogicalProcessorToCompute=1};
            var d=new D{QuantityOfLogicalProcessorToCompute=1};
            void Set(Transaction t,bool initial) {
                if(single)t.VectorsInsert(name,[(1L,initial?new float[]{1,0}:new float[]{0,1})],f);
                else t.VectorsInsert(name,[(1L,initial?new double[]{1,0}:new double[]{0,1})],d);
            }
            string Axis(double x,double y) => (x,y) switch {
                (1,0) => "x", (0,1) => "y", _ => throw new InvalidDataException(name)
            };
            string Read(Transaction t,bool ids,bool live) {
                var axes=single
                    ? (ids?t.VectorsGetByExternalId(name,[1],f,live):t.VectorsGetAll(name,f,live)).Select(r=>Axis(r.Item2[0],r.Item2[1]))
                    : (ids?t.VectorsGetByExternalId(name,[1],d,live):t.VectorsGetAll(name,d,live)).Select(r=>Axis(r.Item2[0],r.Item2[1]));
                return string.Concat(axes.DefaultIfEmpty("-"));
            }
            void Rows(Transaction t,string phase) =>
                Console.WriteLine($"{name} {phase} {Read(t,true,true)}/{Read(t,false,true)}/{Read(t,true,false)}/{Read(t,false,false)}");
            void Search(Transaction t,string phase) {
                var distances=single
                    ?t.VectorsSearchSimilar(name,new float[]{0,1},10,f,false).Select(h=>(double)h.distance)
                    :t.VectorsSearchSimilar(name,new double[]{0,1},10,d,false).Select(h=>h.distance);
                try {
                    var axes=distances.Select(v=>v switch {0=>"y",1=>"x",_=>throw new InvalidDataException(name)});
                    Console.WriteLine($"{name} {phase} [{string.Join(",",axes)}]");
                } catch(AggregateException e) when(e.InnerException is NullReferenceException) {
                    Console.WriteLine($"{name} {phase} AggregateException/NullReferenceException");
                }
            }
            if(readOnly){
                using var reader=db.GetTransaction();
                Rows(reader,"fresh");
                Search(reader,"reopen");
                var stored=reader.SelectForward<byte[],byte[]>(name).Select(r=>Convert.ToHexString(r.Key)+"="+Convert.ToHexString(r.Value));
                Console.WriteLine($"{name} raw [{string.Join(",",stored)}]");
                continue;
            }
            using (var seed=db.GetTransaction()){ Set(seed,true); seed.Commit(); }
            using (var t=db.GetTransaction()){
                if(warm)Rows(t,"seed");
                Set(t,false);
                Rows(t,"draft");
                if(flush)Search(t,"trigger");
                t.Rollback();
                Rows(t,"rollback");
                Search(t,"first");
                Rows(t,"after");
                Search(t,"second");
                t.Commit();
                Rows(t,"commit");
            }
            using var fresh=db.GetTransaction();
            Rows(fresh,"fresh");
            Search(fresh,"reopen");
        }
    }

    public static void Cycles(string path,string mode){
        if(mode is not (null or "read" or "search" or "ids" or "raw" or "entry" or "coords" or "coords-read" or "replace" or "insert" or "remove"))throw new ArgumentException(mode);
        using var db=path is null?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
        if(mode=="entry"){EntryCycles(db);return;}
        if(mode is "coords" or "coords-read"){CoordinateCycles(db,mode=="coords-read");return;}
        foreach(bool single in new[]{true,false})
        foreach(int initial in new[]{0,1,2})
        foreach(int draft in new[]{1,2,3})
        foreach(int next in new[]{0,1,2,3}){
            var f=new F{QuantityOfLogicalProcessorToCompute=1};
            var d=new D{QuantityOfLogicalProcessorToCompute=1};
            string table=$"{(single?'f':'d')}{initial}{draft}{next}";
            void Edit(Transaction tx,int op){
                if(op==3){
                    if(single)tx.VectorsRemove<float[]>(table,[1],f);
                    else tx.VectorsRemove<double[]>(table,[1],d);
                }else if(op!=0){
                    if(single)tx.VectorsInsert(table,[(op,new float[]{1,0})],f);
                    else tx.VectorsInsert(table,[(op,new double[]{1,0})],d);
                }
            }
            string State(Transaction t){
                long Count(bool deleted)=>single?t.VectorsCount(table,f,deleted):t.VectorsCount(table,d,deleted);
                var ids=single?t.VectorsGetAll(table,f).Select(r=>r.Item1):t.VectorsGetAll(table,d).Select(r=>r.Item1);
                return $"{Count(false)}/{Count(true)}:[{string.Join(",",ids.Order())}]";
            }
            string phase="seed";
            try{
                if(mode=="raw"){
                    using var reader=db.GetTransaction();
                    var fields=reader.SelectForward<byte[],byte[]>(table)
                        .Select(r=>Convert.ToHexString(r.Key)+"="+Convert.ToHexString(r.Value));
                    Console.WriteLine($"{table} raw [{string.Join(",",fields)}]");
                    continue;
                }
                if(mode is "replace" or "insert" or "remove"){
                    if(initial==0 || draft!=3)continue;
                    phase=mode;
                    using var writer=db.GetTransaction();
                    Edit(writer,mode=="replace"?1:mode=="insert"?2:3);
                    writer.Commit();
                    Console.WriteLine($"{table} {phase} {State(writer)}");
                    continue;
                }
                if(mode=="ids"){
                    foreach(bool ignore in new[]{true,false})
                    foreach(bool byId in new[]{true,false}){
                        using var query=db.GetTransaction();
                        List<long> ids=[2,-1,1,2,1];
                        string Coordinates<T>(T[] values,Func<T,string> bits)=>values is null?"null":string.Join(".",values.Select(bits));
                        var rows=single
                            ?(byId?query.VectorsGetByExternalId(table,ids,f,ignore):query.VectorsGetAll(table,f,ignore))
                                .Select(x=>x.Item1+"/"+Coordinates(x.Item2,v=>BitConverter.SingleToUInt32Bits(v).ToString("X8")))
                            :(byId?query.VectorsGetByExternalId(table,ids,d,ignore):query.VectorsGetAll(table,d,ignore))
                                .Select(x=>x.Item1+"/"+Coordinates(x.Item2,v=>BitConverter.DoubleToUInt64Bits(v).ToString("X16")));
                        Console.WriteLine($"{table} {(byId?"ids":"scan")}-{(ignore?"live":"all")} [{string.Join(",",rows)}]");
                    }
                    continue;
                }
                if(mode=="search"){
                    foreach(bool ignore in new[]{true,false}){
                        using var query=db.GetTransaction();
                        string result;
                        try{
                            var hits=single
                                ?query.VectorsSearchSimilar(table,new float[]{1,0},10,f,ignore).Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}")
                                :query.VectorsSearchSimilar(table,new double[]{1,0},10,d,ignore).Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}");
                            result="["+string.Join(",",hits)+"]";
                        }catch(AggregateException e){
                            result="AggregateException/"+string.Join(",",e.Flatten().InnerExceptions.Select(x=>x.GetType().Name));
                        }
                        Console.WriteLine($"{table} {(ignore?"live":"all")} {result}");
                    }
                    continue;
                }
                if(mode=="read"){
                    phase="fresh";
                    using var reopened=db.GetTransaction();
                    Console.WriteLine($"{table} {phase} {State(reopened)}");
                    continue;
                }
                if(initial>0){
                    using var seed=db.GetTransaction();
                    Edit(seed,1);
                    seed.Commit();
                    if(initial==2){Edit(seed,2);seed.Commit();}
                }
                using(var tx=db.GetTransaction()){
                    phase="draft";Edit(tx,draft);
                    tx.Rollback();
                    phase="rollback";Console.WriteLine($"{table} {phase} {State(tx)}");
                    phase="next";Edit(tx,next);
                    phase="commit";tx.Commit();
                    Console.WriteLine($"{table} {phase} {State(tx)}");
                }
                phase="fresh";
                using var read=db.GetTransaction();
                Console.WriteLine($"{table} {phase} {State(read)}");
            }catch(Exception e){Console.WriteLine($"{table} {phase} error {e.GetType().Name}");}
        }
    }
    public static void Repeated(){
        using var db = new DBreezeEngine(MemoryIsolation.Configuration());
        foreach (bool single in new[]{true,false})
        foreach (int n in new[]{2,3,1000,1001}){
            string table=$"r{single}-{n}";
            var f=new F{QuantityOfLogicalProcessorToCompute=1};
            var d=new D{QuantityOfLogicalProcessorToCompute=1};
            using (var tx=db.GetTransaction()){
                var ids=Enumerable.Range(1,n);
                if(single)tx.VectorsInsert(table,ids.Select(i=>i==n?(1L,new float[]{0,4}):((long)i,new float[]{3,0})).ToList(),f);
                else tx.VectorsInsert(table,ids.Select(i=>i==n?(1L,new double[]{0,4}):((long)i,new double[]{3,0})).ToList(),d);
                tx.Commit();
            }
            using var read=db.GetTransaction();
            long Count(bool deleted)=>single?read.VectorsCount(table,f,deleted):read.VectorsCount(table,d,deleted);
            int rows=single?read.VectorsGetAll(table,f).Count():read.VectorsGetAll(table,d).Count();
            if(rows!=n-1 || Count(false)!=n-1 || Count(true)!=0)throw new InvalidDataException(table);
            bool last=single
                ? read.VectorsGetByExternalId(table,[1],f).Single().Item2.SequenceEqual(new float[]{0,1})
                : read.VectorsGetByExternalId(table,[1],d).Single().Item2.SequenceEqual(new double[]{0,1});
            if(!last)
                throw new InvalidDataException(table);
            if(n<4){
                var hits=single?read.VectorsSearchSimilar(table,new float[]{0,1},10,f).Select(x=>x.externalId):
                    read.VectorsSearchSimilar(table,new double[]{0,1},10,d).Select(x=>x.externalId);
                if(!hits.SequenceEqual(n==2?new long[]{1}:new long[]{1,2}))throw new InvalidDataException(table);
            }
            Console.WriteLine($"{table} active={Count(false)} deleted={Count(true)} rows={rows}");
        }
    }
    static int[] Data(int n,int width) {
        uint s=(uint)n+11;
        return Enumerable.Range(0,width).Select(i=>{
            s=unchecked(s*1664525u+1013904223);
            return (int)(s>>16)-32768;
        }).ToArray();
    }
    static void RepeatDisk(string mode,string path){
        using var db=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        for(int quant=0;quant<=2;quant++)
        for(int bits=1;bits<=8;bits++){
            if(quant==0 && bits!=4)continue;
            string single=$"f{quant}{bits}", dual=$"d{quant}{bits}";
            DBreeze.HNSW.TurboQuantParams Settings()=>new(){
                Mode=(DBreeze.HNSW.eTurboQuantMode)quant,BitWidth=bits,RandomSeed=42};
            var f=new F{QuantityOfLogicalProcessorToCompute=1,TurboQuant=Settings()};
            var d=new D{QuantityOfLogicalProcessorToCompute=1,TurboQuant=Settings()};
            if(mode!="repeat-read"){
                using var tx=db.GetTransaction();
                tx.SynchronizeTables(single,dual);
                var ids=mode=="repeat-create"?new long[]{1,2,1}:new long[]{2,3,3};
                var input=ids.Select((id,i)=>(id,new float[]{i+1,2-i})).ToList();
                tx.VectorsInsert(single,input,f);
                tx.VectorsInsert(dual,ids.Select((id,i)=>(id,new double[]{i+1,2-i})).ToList(),d);
                foreach(var (_,v) in input)
                    Console.WriteLine($"{single} input {BitConverter.SingleToUInt32Bits(v[0]):X8} {BitConverter.SingleToUInt32Bits(v[1]):X8}");
                tx.Commit();
            }
            using var read=db.GetTransaction();
            foreach(var name in new[]{single,dual}){
                foreach(var row in read.SelectForward<byte[],byte[]>(name))
                    Console.WriteLine($"{name} {Convert.ToHexString(row.Key)} {Convert.ToHexString(row.Value)}");
                if(name==single){
                    foreach(var (id,dist) in read.VectorsSearchSimilar(name,new float[]{0,1},10,f))
                        Console.WriteLine($"{name} {id} {BitConverter.SingleToUInt32Bits(dist):X8}");
                }else{
                    foreach(var (id,dist) in read.VectorsSearchSimilar(name,new double[]{0,1},10,d))
                        Console.WriteLine($"{name} {id} {BitConverter.DoubleToUInt64Bits(dist):X16}");
                }
            }
        }
    }
    static void ParallelRepeats(string mode,string path){
        bool distinct=mode.StartsWith("parallel-distinct-");
        mode=mode.Replace("parallel-distinct-","parallel-");
        float[][] axes=[[1,0],[0,1],[-1,0],[0,-1]];
        using var db=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        foreach (int workers in new[]{2,3,4})
        foreach (bool replace in new[]{false,true}){
            var p=new F{QuantityOfLogicalProcessorToCompute=workers,BucketSize=4};
            string name=$"w{workers}{(replace?1:0)}";
            if(mode!="parallel-read"){
                using var tx=db.GetTransaction();
                if(mode=="parallel-create"){
                    var input=Enumerable.Range(0,workers*4).Select(i=>
                        i%4==0?(7L,axes[distinct?i/4:0].ToArray()):((long)i+100,new float[]{0,1})).ToList();
                    tx.VectorsInsert(name,input,p);
                }else if(replace)tx.VectorsInsert(name,[(7L,new float[]{-1,0})],p);
                else tx.VectorsRemove<float[]>(name,[7],p);
                tx.Commit();
            }
            using var read=db.GetTransaction();
            long live=read.VectorsCount(name,p), deleted=read.VectorsCount(name,p,true);
            var rows=read.VectorsGetAll(name,p).Select(row=>row.Item1).OrderBy(id=>id);
            var hits=read.VectorsSearchSimilar(name,new float[]{1,0},128,p)
                .Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}").OrderBy(x=>x,StringComparer.Ordinal);
            if(distinct){
                var payload=read.Select<byte[],byte[]>(name,5.ToIndex(7L)).Value;
                using var gzip=new System.IO.Compression.GZipStream(new MemoryStream(payload),System.IO.Compression.CompressionMode.Decompress);
                using var data=new MemoryStream();
                gzip.CopyTo(data);
                Console.WriteLine($"{name} coords {Convert.ToHexString(data.ToArray())}");
            }
            Console.WriteLine($"{name} {live} {deleted} {string.Join(',',rows)} {string.Join(',',hits)}");
        }
    }
    public static void Run(string mode,string path,bool heuristic){
        if(mode.StartsWith("parallel-")){ParallelRepeats(mode,path);return;}
        if(mode.StartsWith("repeat-")){RepeatDisk(mode,path);return;}
        if(mode=="loader-bench"){VectorLoaderBench.Run(path);return;}
        if(mode.StartsWith("modes-")){VectorModes.Run(mode[6..],path);return;}
        if(mode.StartsWith("ext-")){VectorExternal.Run(mode[4..],path,heuristic);return;}
        bool wide=mode=="wide", initial=mode=="initial";
        if(initial || wide)mode="create";
        float[] Single(int n)=>Array.ConvertAll(Data(n,wide?16:7),x=>(float)x);
        double[] Double(int n)=>Array.ConvertAll(Data(n,wide?8:3),x=>(double)x);
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        F f=new(){QuantityOfLogicalProcessorToCompute=1};
        D d=new(){QuantityOfLogicalProcessorToCompute=1};
        if(heuristic){
            f.BucketSize=d.BucketSize=1;
            f.NeighbourSelection=F.eNeighbourSelectionHeuristic.NeighbourSelectionHeuristic;
            d.NeighbourSelection=D.eNeighbourSelectionHeuristic.NeighbourSelectionHeuristic;
        }
        if(mode is "create" or "extend" or "rollback"){
            using var tx=e.GetTransaction();
            tx.SynchronizeTables("single","double");
            if(!initial && mode=="create" && heuristic){
                tx.VectorsInsert("single",new List<(long,float[])>{(-150,Single(800))},f);
                tx.VectorsInsert("double",new List<(long,double[])>{(-150,Double(800))},d);
            }
            var list=mode=="create"?Enumerable.Range(0,257):Enumerable.Range(257,39);
            tx.VectorsInsert("single",list.Select(i=>((long)i-10,Single(i))).ToList(),f);
            tx.VectorsInsert("double",list.Select(i=>((long)i-10,Double(i))).ToList(),d);
            if(mode!="create"){
                tx.VectorsRemove<float[]>("single",[-9,7,100,150,99999],f);
                tx.VectorsRemove<double[]>("double",[-9,7,100,150,99999],d);
            }
            if(mode=="rollback")tx.Rollback();
            else tx.Commit();
        }
        using var reader=e.GetTransaction();
        foreach(string table in new[]{"single","double"}){
            foreach(var row in reader.SelectForward<byte[],byte[]>(table)){
                var val=row.Value;
                if(row.Key[0]==5){
                    using var z=new System.IO.Compression.GZipStream(new MemoryStream(val),System.IO.Compression.CompressionMode.Decompress);
                    using var data=new MemoryStream();
                    z.CopyTo(data);
                    val=data.ToArray();
                }
                Console.WriteLine($"{table} {Convert.ToHexString(row.Key)} {Convert.ToHexString(val)}");
            }
            long Count(bool deleted)=>table=="single"?reader.VectorsCount<float[]>(table,f,deleted):reader.VectorsCount<double[]>(table,d,deleted);
            Console.WriteLine($"count {Count(false)} {Count(true)}");
            foreach(int n in new[]{1,17,88,110,160,287,1000,1234})
            foreach(int k in new[]{0,1,7,20})
            foreach(bool ignore in new[]{false,true}){
                var hits=table=="single"
                    ?reader.VectorsSearchSimilar(table,Single(n),k,f,ignore).Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}")
                    :reader.VectorsSearchSimilar(table,Double(n),k,d,ignore).Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}");
                Console.WriteLine($"hit {n} {k} {(ignore?1:0)} {string.Join(",",hits)}");
            }
        }
    }

    public static void Observations(){
        var p=new Transaction.VectorTableParameters<double[]>{QuantityOfLogicalProcessorToCompute=1};
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using(var t=e.GetTransaction()){
            double[] a=[1,1];
            double[] b=[0,1];
            t.VectorsInsert("v",new List<(long,double[])>{(1,a),(2,b)},p);
            Console.WriteLine($"input after insertion {a[0]:R} expected={1/Math.Sqrt(2):R}");
            t.Commit();
        }
        using(var t=e.GetTransaction()){
            var v = t.VectorsGetByExternalId<double[]>("v",[1],p).Single().Item2;
            Console.WriteLine($"value={v[0]:R} norm={Math.Sqrt(v.Sum(x=>x*x)):R}");
            double[] query = [1,1];
            var hit=t.VectorsSearchSimilar("v",query,0,p).ToList();
            Console.WriteLine($"requested=0 hits={hit.Count} {hit[0].externalId} distance={hit[0].distance:R} query[0]={query[0]:R}");
            t.VectorsRemove<double[]>("v",[1],p);
            t.Commit();
        }
        using(var t=e.GetTransaction()){
            foreach(int k in new[]{1,2})foreach(bool ignore in new[]{true,false}){
                var r=t.VectorsSearchSimilar("v",[1d,1d],k,p,ignore).ToList();
                Console.WriteLine($"k={k} ignore={ignore} count={r.Count} ids={string.Join(",",r.Select(x=>x.externalId))}");
            }
        }
        using(var t=e.GetTransaction()){
            t.VectorsInsert("v",new List<(long,double[])>{(1,[-1,0])},p);
            t.Commit();
        }
        using(var t=e.GetTransaction()){
            var r=t.VectorsSearchSimilar("v",[-1d,0d],10,p,false).ToList();
            Console.WriteLine($"reinsert: {string.Join(",",r)} total={t.VectorsCount<double[]>("v",p)} deleted={t.VectorsCount<double[]>("v",p,true)}");
        }
        using(var t=e.GetTransaction()){
            var f = new Transaction.VectorTableParameters<float[]>{QuantityOfLogicalProcessorToCompute=1};
            float[] zero=[0f,0f];
            t.VectorsInsert("z",new List<(long,float[])>{(1,zero)},f);
            t.Commit();
            Console.WriteLine($"zero={string.Join(",",zero)}");
        }
    }
}
