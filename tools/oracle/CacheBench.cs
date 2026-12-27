using DBreeze;
using System.Diagnostics;

internal static class CacheBench {
    internal static void Run(string path,int n,int count){
        using var e=new DBreezeEngine(path);
        string[] tables=Enumerable.Range(0,count).Select(i=>$"t{i}").ToArray();
        int[] keys=Enumerable.Range(0,n).ToArray();
        uint seed=6347;
        for(int i=n-1;i>0;i--){
            seed=unchecked(seed*1664525u+1013904223u);
            int j=(int)(seed%(uint)(i+1));
            (keys[i],keys[j])=(keys[j],keys[i]);
        }
        int sample=count==1?n:Math.Min(25000,n);
        long expected=keys.Take(sample).Sum(k=>(long)k)*count+(long)sample*count*(count-1)/2;
        long Ns(long start)=>(long)((Stopwatch.GetTimestamp()-start)*(1e9/Stopwatch.Frequency));
        for(int round=-1;round<5;round++){
            foreach(var op in new[]{"random","parallel4","scan"}){
                long[] timings=new long[sample*count];
                int timed=0;
                long total=0;
                long beforeBytes=GC.GetTotalAllocatedBytes(true);
                long start=Stopwatch.GetTimestamp();
                if(op=="random"){
                    using var tx=e.GetTransaction();
                    for(int i=0;i<sample;i++){
                        int key=keys[i];
                        foreach(var name in tables){
                            long before=Stopwatch.GetTimestamp();
                            var r=tx.Select<int,int>(name,key);
                            if(!r.Exists)throw new Exception("Missing key");
                            total+=r.Value;
                            timings[timed++]=Ns(before);
                        }
                    }
                }else if(op=="parallel4"){
                    int chunk=(sample+3)/4;
                    var workers=Enumerable.Range(0,4).Select(j=>new Thread(()=>{
                        using var tx=e.GetTransaction();
                        long sum=0;
                        for(int i=j*chunk;i<Math.Min(sample,(j+1)*chunk);i++){
                            int key=keys[i];
                            foreach(var name in tables){
                                var r=tx.Select<int,int>(name,key);
                                if(!r.Exists)throw new Exception("Missing key");
                                sum+=r.Value;
                            }
                        }
                        Interlocked.Add(ref total,sum);
                    })).ToArray();
                    foreach(var w in workers)w.Start();
                    foreach(var w in workers)w.Join();
                }else{
                    using var tx=e.GetTransaction();
                    foreach(var name in tables){
                        foreach(var r in tx.SelectForward<int,int>(name))total+=r.Value;
                    }
                }
                long elapsed=Ns(start);
                long allocated=GC.GetTotalAllocatedBytes(true)-beforeBytes;
                if(total!=(op=="scan"?(long)n*count*(n+count-2)/2:expected))
                    throw new Exception("Read checksum failed");
                if(round<0)continue;
                Array.Sort(timings,0,timed);
                long Q(int p)=>timed==0?0:timings[(timed-1)*p/100];
                int ops=(op=="scan"?n:sample)*count;
                Console.WriteLine($"net8,{n},{count},{round},{op},{ops},{elapsed},{Q(50)},{Q(95)},{Q(99)},{allocated}");
            }
        }
    }
}
