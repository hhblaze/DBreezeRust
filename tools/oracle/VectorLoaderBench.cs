using DBreeze;
using System.Diagnostics;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;

static class VectorLoaderBench {
    const int N=10000;
    const string Table="external";
    static int Code(long id)=>((int)(id+30)*40503+27)&65535;
    static float[] Point(long id,bool query=false){
        float[] v=new float[16];
        int mask=Code(id);
        for(int i=0;i<16;i++){
            int sign=(mask&(1<<i))==0?-1:1;
            v[i]=query?sign*(1<<i):sign*0.25f;
        }
        return v;
    }
    static void Check(long id,float[] v){
        int mask=0;
        if(v.Length!=16)throw new Exception("dimension");
        for(int i=0;i<16;i++){
            if(Math.Abs(v[i])!=0.25f)throw new Exception("component");
            if(v[i]>0)mask|=1<<i;
        }
        if(mask!=Code(id))throw new Exception("incorrect external vector");
    }
    static long Now()=>Stopwatch.GetTimestamp();
    static long Nanos(long ticks)=>(long)(ticks*(1e9/Stopwatch.Frequency));
    public static void Run(string path){
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        using var t=e.GetTransaction();
        long calls=0;
        F f=new(){QuantityOfLogicalProcessorToCompute=1,GetItem=id=>{
            Interlocked.Increment(ref calls);
            return Point(id);
        }};
        if(t.VectorsCount<float[]>(Table,f)!=N)throw new Exception("count");
        for(int trial=-1;trial<5;trial++){
            // Each search can normalize the input array in place.
            var queries=Enumerable.Range(0,100).Select(i=>Point(i*7919%N,true)).ToArray();
            foreach(string op in new[]{"scan","point","query"}){
                int count=op=="query"?queries.Length:N;
                long[] samples=new long[op=="scan"?0:count];
                ulong digest=0;
                void Add(ulong v)=>digest=unchecked(digest*16777619UL)^v;
                calls=0;
                long bytes=GC.GetTotalAllocatedBytes(true);
                long start=Now();
                if(op=="scan"){
                    int n=0;
                    foreach(var (id,v) in t.VectorsGetAll<float[]>(Table,f)){
                        if(id!=n++)throw new Exception("ID order");
                        Check(id,v);
                        Add((ulong)id);
                    }
                    if(n!=N)throw new Exception("incomplete scan");
                }else if(op=="point"){
                    for(int i=0;i<count;i++){
                        long id=i*7919%N;
                        long since=Now();
                        var found=t.VectorsGetByExternalId<float[]>(Table,[id],f).ToList();
                        samples[i]=Nanos(Now()-since);
                        if(found.Count!=1||found[0].Item1!=id)throw new Exception("incorrect ID");
                        Check(id,found[0].Item2);
                        Add((ulong)id);
                    }
                }else{
                    for(int i=0;i<count;i++){
                        long since=Now();
                        var rows=t.VectorsSearchSimilar(Table,queries[i],10,f).ToList();
                        samples[i]=Nanos(Now()-since);
                        if(rows.Count!=10)throw new Exception("incomplete search");
                        foreach(var (id,distance) in rows){
                            Add((ulong)id);
                            Add(BitConverter.SingleToUInt32Bits(distance));
                        }
                    }
                }
                long ns=Nanos(Now()-start);
                bytes=GC.GetTotalAllocatedBytes(true)-bytes;
                if(trial>=0){
                    Array.Sort(samples);
                    long P(int p)=>samples.Length==0?0:samples[(count-1)*p/100];
                    Console.WriteLine($"{trial},{op},{count},{ns},{P(50)},{P(95)},{P(99)},{calls},{digest:X16},{bytes}");
                }
            }
        }
    }
}
