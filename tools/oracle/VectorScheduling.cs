using DBreeze;
using DBreeze.Transactions;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;

static class VectorScheduling {
    // The default scheduler can execute a single-item Parallel.ForEach
    // on a non-owner thread. Keep same-transaction comparisons on the
    // owner. This process runs only vector-members, never the stress probe.
    public static void OnOwner(){
        ThreadPool.GetMinThreads(out _,out var minIo);
        ThreadPool.GetMaxThreads(out _,out var maxIo);
        if(!ThreadPool.SetMinThreads(1,minIo)||!ThreadPool.SetMaxThreads(1,maxIo))
            throw new InvalidOperationException("Cannot isolate CLR vector probe");
        Task.Run(VectorMembers.Run).GetAwaiter().GetResult();
    }

    public static void Run(bool dirty=false){
        string folder=Path.Combine(MemoryIsolation.Folder,"vector-schedule");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            static float[] Point(long id)=>id%2==1?[1,0]:[0,1];
            using(var t=store.Engine.GetTransaction()){
                t.VectorsInsert("vectors",new List<(long,float[])>{(1,[1,0]),(2,[0,1]),(3,[1,0]),(4,[0,1])},new F{QuantityOfLogicalProcessorToCompute=2});
                t.Commit();
            }
            long[] hits,ids;
            {
                using var t=store.Engine.GetTransaction();
                int owner=Environment.CurrentManagedThreadId;
                using var both=new CountdownEvent(2);
                int[] threads=new int[2];
                float[] Load(long id){
                    int slot=(int)((id-1)/2);
                    if(Interlocked.CompareExchange(ref threads[slot],Environment.CurrentManagedThreadId,0)==0){
                        both.Signal();
                        if(!both.Wait(30000))throw new TimeoutException();
                    }
                    return Point(id);
                }
                var cfg=new F{QuantityOfLogicalProcessorToCompute=2,GetItem=Load};
                t.ReadVisibilityScopeModifier_DirtyRead=dirty;
                t.VectorsRemove("vectors",new List<long>{2,4},cfg);
                hits=t.VectorsSearchSimilar("vectors",new float[]{0,1},10,cfg,true).Select(x=>x.externalId).Order().ToArray();
                ids=t.VectorsGetAll("vectors",cfg,true).Select(x=>x.Item1).Order().ToArray();
                var expected=new List<long>{1,3};
                if(ReferenceIdentity.Baseline=="1.143")
                    for(int i=0;i<2;i++)if(threads[i]!=owner&&!dirty)expected.Add(2*(i+1));
                Console.WriteLine($"{m} dirty={dirty} owner={owner} workers={threads[0]}/{threads[1]} hits={string.Join(",",hits)} ids={string.Join(",",ids)}");
                if(threads.Contains(0)||threads[0]==threads[1]||!hits.SequenceEqual(expected.Order())||!ids.SequenceEqual(new long[]{1,3}))
                    throw new InvalidDataException("Review uncommitted vector deletion visibility");
                t.Rollback();
            }
            if(ReferenceIdentity.HasV1Fixes){
                using var reader=store.Engine.GetTransaction();
                var cfg=new F{QuantityOfLogicalProcessorToCompute=2,GetItem=Point};
                var restored=reader.VectorsSearchSimilar("vectors",new float[]{0,1},10,cfg,true)
                    .Select(x=>x.externalId).Order().ToArray();
                static string Print(long[] values)=>"["+string.Join(", ",values)+"]";
                Console.WriteLine($"schedule {m} {dirty.ToString().ToLowerInvariant()} {Print(hits)} {Print(ids)} {Print(restored)}");
            }
        }
    }
}
