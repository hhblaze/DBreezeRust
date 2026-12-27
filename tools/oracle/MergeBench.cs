using DBreeze;
using DBreeze.Transactions;
using System.Diagnostics;

static class MergeBench {
    static long Ns(long ticks)=>(long)(ticks*(1e9/Stopwatch.Frequency));
    public static void Run(string mode,string path,int n,int count){
        if(mode!="read"||count<=0||n<count||n%count!=0)throw new ArgumentException();
        var names=Enumerable.Range(0,count).Select(i=>$"source/{i:D3}").ToArray();
        var tables=new HashSet<string>(names);
        using var e=new DBreezeEngine(path);
        using var t=e.GetTransaction();
        int last=n/count-1;
        var samples=new long[(n+96)/97];
        for(int trial=-1;trial<5;trial++){
            foreach(bool backward in new[]{false,true}){
                long allocated=GC.GetTotalAllocatedBytes(true);
                long start=Stopwatch.GetTimestamp();
                var rows=backward?
                    t.Multi_SelectBackwardFromTo<int,int>(tables,last,true,0,true):
                    t.Multi_SelectForwardFromTo<int,int>(tables,0,true,last,true);
                using var it=rows.GetEnumerator();
                for(int i=0;i<n;i++){
                    long sample=i%97==0?Stopwatch.GetTimestamp():0;
                    if(!it.MoveNext())throw new InvalidDataException("Short merge");
                    var r=it.Current;
                    int source=i%count;
                    int key=backward?last-i/count:i/count;
                    if(r.Key!=key||r.TableName!=names[source]||r.Value!=key*count+source)
                        throw new InvalidDataException($"Merge order {i}");
                    if(i%97==0)samples[i/97]=Ns(Stopwatch.GetTimestamp()-sample);
                }
                if(it.MoveNext())throw new InvalidDataException("Extra row");
                long elapsed=Ns(Stopwatch.GetTimestamp()-start);
                allocated=GC.GetTotalAllocatedBytes(true)-allocated;
                if(trial<0)continue;
                Array.Sort(samples);
                long Q(int p)=>samples[(samples.Length-1)*p/100];
                var op=backward?"backward":"forward";
                Console.WriteLine($"{trial},{n},{op},{n},{elapsed},{Q(50)},{Q(95)},{Q(99)},{allocated}");
            }
        }
    }
}
