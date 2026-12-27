using B=DBreeze.Utils.BytesProcessing;
using S=DBreeze.Utils.StringProcessing;

// Measure allocations with data prepared outside the loop. Each pair of
// calls must produce the same prefix before and after the timed series.
static class TextAllocations
{
    static void Check(string name,int size,int repeat,Func<int> read)
    {
        int reference=read();
        long total=0;
        for(int trial=-1;trial<5;trial++){
            long start=GC.GetAllocatedBytesForCurrentThread();
            for(int i=0;i<repeat;i++)total+=read();
            long bytes=GC.GetAllocatedBytesForCurrentThread()-start;
            if(total!=(long)reference*repeat)throw new InvalidDataException(name);
            if(trial>=0)Console.WriteLine($"{name},{size},{trial},{repeat},{bytes}");
            total=0;
        }
    }
    public static void Run()
    {
        foreach(int n in new[]{4,256,4096,1048576})
        {
            string s=new string('x',n);
            int repeat=n>=1048576?8:2048;
            foreach(bool ascii in new[]{false,true}){
                if(!B.To_FixedSizeColumn(s,4,ascii).SequenceEqual(new byte[]{0,4,120,120,120,120}))
                    throw new InvalidDataException();
                Check(ascii?"ASCII":"UTF8",n,repeat,()=>B.To_FixedSizeColumn(s,4,ascii)[5]);
            }
        }
        foreach(int n in new[]{8,256,4096})
        {
            var a=new byte[n];
            Check("HEX",n,1024,()=>B.ToBytesString(a," ").Length);
            Check("HEX0",n,1024,()=>B.ToBytesString(a).Length);
        }
        var words=new Dictionary<string,string>{{"a","b"},{"c","d"}};
        Check("REPLACE",4,1024,()=>S.ReplaceMultiple("acab",words).Length);
    }
}
