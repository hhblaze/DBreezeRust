using DBreeze;
using System.Diagnostics;

const int Batches=100;
int keys=int.Parse(args[1]),writers=int.Parse(args[2]);
if(keys<=0||keys%Batches!=0||writers is not (1 or 4))throw new ArgumentException();
for(int round=-1;round<5;round++)Run(Path.Combine(args[0],round.ToString()),round);

static long Ns(long start) => (long)((Stopwatch.GetTimestamp()-start)*(1e9/Stopwatch.Frequency));
static string Quantiles(long[] times){
    Array.Sort(times);
    return $"{times[49]},{times[94]},{times[98]}";
}

void Run(string path,int run){
    if(Directory.Exists(path))throw new IOException("Fresh directory required");
    long[] puts=new long[Batches],updates=new long[Batches];
    long[] commits=new long[Batches],rollbacks=new long[Batches];
    int perBatch=keys/Batches,perWorker=Batches/writers;
    long elapsed,bytes;
    using(var engine=new DBreezeEngine(path)){
        using var ready=new Barrier(writers+1);
        using var go=new Barrier(writers+1);
        var threads=Enumerable.Range(0,writers).Select(worker=>new Thread(()=>{
            string a=$"left{worker}", b=$"right{worker}";
            ready.SignalAndWait();
            go.SignalAndWait();
            using var tx=engine.GetTransaction();
            tx.SynchronizeTables(a,b);
            for(int batch=0;batch<perWorker;batch++){
                long put=Stopwatch.GetTimestamp();
                int start=batch*perBatch,end=start+perBatch;
                for(int k=start;k<end;k++){
                    tx.Insert(a,k,k);
                    tx.Insert(b,k,~k);
                }
                puts[worker*perWorker+batch]=Ns(put);
                long commit=Stopwatch.GetTimestamp();
                tx.Commit();
                commits[worker*perWorker+batch]=Ns(commit);
                long update=Stopwatch.GetTimestamp();
                for(int k=start;k<end;k++){
                    tx.Insert(a,k,~k);
                    tx.Insert(b,k,k);
                }
                updates[worker*perWorker+batch]=Ns(update);
                long rollback=Stopwatch.GetTimestamp();
                tx.Rollback();
                rollbacks[worker*perWorker+batch]=Ns(rollback);
            }
        })).ToArray();
        foreach(var thread in threads)thread.Start();
        ready.SignalAndWait();
        long before=GC.GetTotalAllocatedBytes(true);
        long timer=Stopwatch.GetTimestamp();
        go.SignalAndWait();
        foreach(var thread in threads)thread.Join();
        elapsed=Ns(timer);
        bytes=GC.GetTotalAllocatedBytes(true)-before;
    }
    long disk=new DirectoryInfo(path).EnumerateFiles().Sum(f=>f.Length);
    using var reopened=new DBreezeEngine(path);
    using var tx=reopened.GetTransaction();
    for(int worker=0;worker<writers;worker++){
        string a=$"left{worker}",b=$"right{worker}";
        int count=keys/writers;
        if(tx.Count(a)!=(ulong)count||tx.Count(b)!=(ulong)count)throw new InvalidDataException("Count");
        for(int k=0;k<count;k++){
            var left=tx.Select<int,int>(a,k);
            var right=tx.Select<int,int>(b,k);
            if(!left.Exists||left.Value!=k||!right.Exists||right.Value!=~k)
                throw new InvalidDataException($"Rollback mismatch at {worker}:{k}");
        }
    }
    if(run>=0)Console.WriteLine($"net8,{keys},{writers},{run},{elapsed},{Quantiles(commits)},{Quantiles(rollbacks)},{Quantiles(puts)},{Quantiles(updates)},{bytes},{disk}");
}
