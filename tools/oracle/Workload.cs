using System.Diagnostics;
using DBreeze;
internal static class Workload {
    internal static void Run(int n,string folder,int changes,string order,bool allocations){
        if(n<4 || changes<1 || changes>n) throw new ArgumentOutOfRangeException();
        if(order!="random" && order!="sequential") throw new ArgumentException(nameof(order));
        int[] keys=Enumerable.Range(0,n).ToArray();
        uint seed=11;
        for(int i=n-1;order=="random" && i>0;i--){
            seed=unchecked(seed*1664525u+1013904223u);
            int j=(int)(seed%(uint)(i+1));
            (keys[i],keys[j])=(keys[j],keys[i]);
        }
        static void Validate(bool ok){if(!ok)throw new Exception("Workload invariant failed");}
        for(int run=-1;run<5;run++){
            string path=Path.Combine(folder,run.ToString());
            bool disk=folder!="memory";
            using(var e=disk?new DBreezeEngine(path):new DBreezeEngine(MemoryIsolation.Configuration()))
            using(var t=e.GetTransaction()){
                long[] samples=new long[n];
                long Ns(long start)=>(long)((Stopwatch.GetTimestamp()-start)*(1e9/Stopwatch.Frequency));
                long Start()=>allocations?GC.GetTotalAllocatedBytes(true):Stopwatch.GetTimestamp();
                void Report(string op,long start,int count,bool timed=false){
                    long elapsed=allocations?GC.GetTotalAllocatedBytes(true)-start:Ns(start);
                    timed&=!allocations;
                    if(run<0)return;
                    if(timed)Array.Sort(samples,0,count);
                    long Q(int x)=>timed?samples[(count-1)*x/100]:0;
                    Console.WriteLine($"net8,{n},{run},{op},{count},{elapsed},{Q(50)},{Q(95)},{Q(99)}");
                }
                long start=Start();
                for(int i=0;i<n;i++){
                    int k=keys[i];
                    long before=Stopwatch.GetTimestamp();
                    t.Insert("t",k,k);
                    samples[i]=Ns(before);
                }
                Report("insert",start,n,true);
                start=Start();
                t.Commit();
                Report("commit",start,1);
                start=Start();
                long sum=0;
                for(int i=0;i<n;i++){
                    int k=keys[i];
                    long before=Stopwatch.GetTimestamp();
                    sum+=t.Select<int,int>("t",k).Value;
                    samples[i]=Ns(before);
                }
                Report("select",start,n,true);
                Validate(sum==(long)n*(n-1)/2);
                start=Start();
                var sums=new long[4];
                var threads=Enumerable.Range(0,4).Select(j=>new Thread(()=>{
                    using var tx=e.GetTransaction();
                    long local=0;
                    int length=(n+3)/4;
                    for(int i=j*length;i<Math.Min(n,(j+1)*length);i++)
                        local+=tx.Select<int,int>("t",keys[i]).Value;
                    sums[j]=local;
                })).ToList();
                threads.ForEach(x=>x.Start());
                threads.ForEach(x=>x.Join());
                Report("parallel4",start,n);
                Validate(sums.Sum()==sum);
                long ReadAll(DBreeze.Transactions.Transaction tx){
                    long total=0;
                    foreach(var k in keys) total+=tx.Select<int,int>("t",k).Value;
                    return total;
                }
                long other=0;
                start=Start();
                var reader=new Thread(()=>{
                    using var tx=e.GetTransaction();
                    other=ReadAll(tx);
                });
                reader.Start();
                reader.Join();
                Report("reader1",start,n);
                Validate(other==sum);
                start=Start();
                long owner=ReadAll(t);
                Report("writer1",start,n);
                Validate(owner==sum);
                start=Start();
                long range=t.SelectForwardFromTo<int,int>("t",n/4,true,n/2,false).Sum(x=>(long)x.Value);
                Report("range",start,n/2-n/4);
                Validate(range==(long)(n/2-n/4)*(n/2+n/4-1)/2);
                start=Start();
                long prefix=t.SelectForwardStartsWith<byte[],int>("t",new byte[]{128,0}).Sum(x=>(long)x.Value);
                int p=Math.Min(n,65536);
                Report("prefix",start,p);
                Validate(prefix==(long)p*(p-1)/2);
                start=Start();
                long full=t.SelectForward<int,int>("t").Sum(x=>(long)x.Value);
                Report("full",start,n);
                Validate(full==sum);
                start=Start();
                for(int i=0;i<changes;i++){
                    int k=keys[i];
                    long before=Stopwatch.GetTimestamp();
                    t.Insert("t",k,k+1);
                    samples[i]=Ns(before);
                }
                Report("update",start,changes,true);
                start=Start();
                t.Rollback();
                Report("rollback",start,1);
                Validate(t.Select<int,int>("t",keys[0]).Value==keys[0]);
                start=Start();
                for(int i=0;i<changes;i++){
                    int k=keys[i];
                    long before=Stopwatch.GetTimestamp();
                    t.RemoveKey("t",k,out var removed);
                    Validate(removed);
                    samples[i]=Ns(before);
                }
                Report("remove",start,changes,true);
                t.Commit();
                Validate(t.Count("t")==(ulong)(n-changes));
            }
            if(disk&&run>=0&&!allocations){
                long size=Directory.EnumerateFiles(path).Sum(x=>new FileInfo(x).Length);
                Console.WriteLine($"net8,{n},{run},files,1,{size},0,0,0");
            }
        }
    }
}
