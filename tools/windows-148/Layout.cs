using DBreeze;
using System.Diagnostics;

ReferenceIdentity.Check(typeof(DBreezeEngine).Assembly);
using var input = new BinaryReader(File.OpenRead(args[1]));
int size = input.ReadInt32();
var order = Enumerable.Range(0, size).Select(_ => input.ReadInt32()).ToArray();
using var million = new BinaryReader(File.OpenRead(args[3]));
var sample = Enumerable.Range(0, size).Select(_ => checked((int)million.ReadInt64())).ToArray();
var pool = Enumerable.Range(0,4096).Select(i => Enumerable.Range(0,256)
    .Select(j => (byte)(i*31+j*17+(i>>8))).ToArray()).ToArray();
foreach (int n in new[]{4000, size}) {
    string dir = Path.Combine(args[0],n.ToString());
    foreach (string table in args[2].Split(',').Append("large")) {
        int[] keys = table == "shuffled" ? order.Where(x=>x<n).ToArray()
                                         : Enumerable.Range(0, table=="large" ? n*10 : n).ToArray();
        using var db = new DBreezeEngine(Path.Combine(dir,table));
        using var tx = db.GetTransaction();
        foreach (int k in keys) tx.Insert("kv",(long)k,pool[k&4095]);
        tx.Commit();
    }
    foreach (string table in args[2].Split(',')) {
        using var db = new DBreezeEngine(Path.Combine(dir,table));
        using var tx = db.GetTransaction();
        tx.ValuesLazyLoadingIsOn = false;
        int count=0;
        long sum=0;
        var timer=Stopwatch.StartNew();
        foreach (var row in tx.SelectForward<long,byte[]>("kv")) {
            if(row.Key!=count++)throw new InvalidDataException();
            var v=row.Value;
            sum+=1L+v[0]*257L+v[255];
        }
        timer.Stop();
        if(count!=n)throw new InvalidDataException();
        if(n==size)Console.WriteLine($"{table},{n},{timer.Elapsed.Ticks*100},{sum}");
    }
    foreach (string table in new[]{"ordered","large"}) {
        int[] keys = table=="large" && n==size ? sample : order.Where(x=>x<n).ToArray();
        long expected=keys.Sum(k=>1L+pool[k&4095][0]*257L+pool[k&4095][255]);
        foreach (int workers in args[2].StartsWith("ordered") ? new[]{1,4} : new[]{4,1}) {
            using var db = new DBreezeEngine(Path.Combine(dir,table));
            var totals=new long[workers];
            var threads=Enumerable.Range(0,workers).Select(i=>new Thread(()=>{
                using var tx=db.GetTransaction();
                long total=0;
                for(int j=i*n/workers;j<(i+1)*n/workers;j++){
                    var row=tx.Select<long,byte[]>("kv",keys[j]);
                    if(!row.Exists)throw new InvalidDataException();
                    var v=row.Value;
                    total+=1L+v[0]*257L+v[255];
                }
                totals[i]=total;
            })).ToArray();
            var timer=Stopwatch.StartNew();
            foreach(var t in threads)t.Start();
            foreach(var t in threads)t.Join();
            timer.Stop();
            if(totals.Sum()!=expected)throw new InvalidDataException();
            if(n==size)Console.WriteLine($"{table}{workers},{n},{timer.Elapsed.Ticks*100},{expected}");
        }
    }
}
