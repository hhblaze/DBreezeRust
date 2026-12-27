using DBreeze;
using DBreeze.DataTypes;
using System.Diagnostics;

static class NestedBench
{
    const string Table="nested-perf";
    static int Value(int k)=>k^0x55aa55aa;
    static long Ns(long ticks)=>(long)(ticks*(1e9/Stopwatch.Frequency));
    static void Check(bool ok){
        if(!ok)throw new InvalidDataException("Nested benchmark mismatch");
    }
    readonly struct Timer{
        readonly long start,allocated;
        public Timer(){
            allocated=GC.GetTotalAllocatedBytes(true);
            start=Stopwatch.GetTimestamp();
        }
        public (long time,long delta) Stop(){
            long elapsed=Stopwatch.GetTimestamp()-start;
            return (Ns(elapsed),GC.GetTotalAllocatedBytes(true)-allocated);
        }
    }
    static void Report(int trial,int n,string op,int count,(long time,long delta) result,long[] samples=null){
        if(trial<0)return;
        if(samples!=null)Array.Sort(samples);
        long Q(int percent)=>samples==null?0:samples[(samples.Length-1)*percent/100];
        Console.WriteLine($"{trial},{n},{op},{count},{result.time},{Q(50)},{Q(95)},{Q(99)},{result.delta}");
    }
    static void Scan(NestedTable child,int n){
        int k=0;
        foreach(var row in child.SelectForward<int,int>()){
            Check(row.Key==k&&row.Value==Value(k));
            k++;
        }
        Check(k==n);
    }
    static void Trial(string folder,int n,int trial,bool verify){
        if(verify){
            using var db=new DBreezeEngine(folder);
            using var tx=db.GetTransaction();
            var view=tx.SelectTable<byte>(Table,42,0).GetTable(12,3);
            Check(view.Count()==(ulong)n);
            Scan(view,n);
            return;
        }
        var samples=new long[n];
        using(var db=new DBreezeEngine(folder)){
            using var tx=db.GetTransaction();
            Check(tx.Count(Table)==0);
            var timer=new Timer();
            var child=tx.InsertTable<byte>(Table,42,0).GetTable(12,3);
            for(int i=0;i<n;++i){
                int k=(int)((long)i*7919%n);
                long start=Stopwatch.GetTimestamp();
                child.Insert(k,Value(k));
                samples[i]=Ns(Stopwatch.GetTimestamp()-start);
            }
            var written=timer.Stop();
            timer=new Timer();
            tx.Commit();
            Report(trial,n,"commit",1,timer.Stop());
            Report(trial,n,"insert",n,written,samples);
        }
        Read(folder,n,trial,samples,false);
    }
    static void Read(string folder,int n,int trial,long[] samples,bool repeat){
        var timer=new Timer();
        using var db=new DBreezeEngine(folder);
        using var tx=db.GetTransaction();
        var child=tx.SelectTable<byte>(Table,42,0).GetTable(12,3);
        Check(child.Count()==(ulong)n);
        Report(trial,n,"open",1,timer.Stop());
        foreach(string op in repeat?new[]{"point","repeat"}:new[]{"point"}){
            timer=new Timer();
            for(int i=0;i<n;++i){
                int k=(int)((long)i*7907%n);
                long start=Stopwatch.GetTimestamp();
                int actual=child.Select<int,int>(k).Value;
                samples[i]=Ns(Stopwatch.GetTimestamp()-start);
                Check(actual==Value(k));
            }
            Report(trial,n,op,n,timer.Stop(),samples);
        }
        timer=new Timer();
        Scan(child,n);
        Report(trial,n,"scan",n,timer.Stop());
    }
    public static void Run(string mode,string folder){
        bool verify=mode.StartsWith("check-");
        int n=int.Parse(mode.Split('-')[1]);
        Check(n is 1000 or 10000 or 100000 or 1000000);
        if(mode.StartsWith("seed-")){
            Trial(folder,n,-1,false);
            return;
        }
        if(mode.StartsWith("read-")){
            for(int i=-1;i<5;++i)Read(folder,n,i,new long[n],true);
            return;
        }
        for(int i=-1;i<5;++i)Trial(Path.Combine(folder,i.ToString()),n,i,verify);
        if(verify)Console.WriteLine($"PASS {n} x 6");
    }
}
