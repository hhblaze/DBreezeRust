using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;
using System.Buffers.Binary;
using System.Diagnostics;
using System.Globalization;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
var (_, version, hash, hooks) = ReferenceIdentity.Check(typeof(DBreezeEngine).Assembly);
if (hooks) throw new Exception("Release DLL required");
Console.WriteLine($"DLL {version} {hash} {Environment.Version}");
Run(false);
Run(true);

void Run(bool measured)
{
    var home = Path.Combine(args[0], measured ? "measure" : "warmup");
    Directory.CreateDirectory(home);
    using var db = args[1] == "disk" ? new DBreezeEngine(home)
        : new DBreezeEngine(new DBreezeConfiguration {
            DBreezeDataFolderName = home, Storage = DBreezeConfiguration.eStorage.MEMORY });
    using var input = new BinaryReader(File.OpenRead(args[2]));
    int n = input.ReadInt32();
    var order = new int[n];
    for (int i = 0; i < n; ++i) order[i] = input.ReadInt32();
    if (!measured) {
        n = 4000;
        order = order.Where(k => k < n).ToArray();
    }
    void Report(string key, int count, long start, long sum = 0)
    {
        long ns = Stopwatch.GetElapsedTime(start).Ticks * 100;
        if (measured) Console.WriteLine($"{key},{count},{ns},{sum}");
    }
    long Start() => Stopwatch.GetTimestamp();
    static void Check(bool ok) { if (!ok) throw new Exception("Invalid result"); }

    if (args[3] == "rows")
    {
        byte[][] data = new byte[4096][];
        for (int k = 0; k < data.Length; k++) {
            var v = data[k] = new byte[256];
            for (int j = 0; j < v.Length; j++) v[j] = (byte)(k * 31 + j * 17 + (k >> 8));
        }
        static long Read(byte[] v) => 1L + v[0] * 257L + v[255];
        long expected = order.Sum(k => Read(data[k & 4095]));
        long start, sum;
        foreach (bool shuffled in new[] { false, true }) {
            string table = shuffled ? "kv" : "seq";
            using var tx = db.GetTransaction();
            start = Start();
            for (int i = 0; i < n; ++i) {
                int k = shuffled ? order[i] : i;
                tx.Insert(table, (long)k, data[k & 4095]);
            }
            tx.Commit();
            Report(shuffled ? "random" : "seq", n, start);
            Check(tx.Count(table) == (ulong)n);
        }
        long Points(Transaction tx, int lo, int hi, bool mixed)
        {
            long answer = 0;
            for (int i = lo; i < hi; i++) {
                long k = mixed && i % 10 == 0 ? n + i : order[i];
                var row = tx.Select<long, byte[]>("kv", k);
                if (row.Exists) answer += Read(row.Value);
            }
            return answer;
        }
        using (var tx = db.GetTransaction()) {
            Check(tx.SelectForward<long,byte[]>("kv").Sum(r => Read(r.Value)) == expected);
            foreach (bool mixed in new[] { false, true }) {
                start = Start();
                sum = Points(tx, 0, n, mixed);
                Report(mixed ? "mixed" : "point", n, start, sum);
                Check(sum == (mixed ? order.Where((_, i) => i % 10 != 0).Sum(k => Read(data[k & 4095])) : expected));
            }
            tx.ValuesLazyLoadingIsOn = false;
            foreach (bool reverse in new[] { false, true }) {
                start = Start();
                sum = 0;
                foreach (var row in reverse ? tx.SelectBackward<long,byte[]>("kv") : tx.SelectForward<long,byte[]>("kv"))
                    sum += Read(row.Value);
                Report(reverse ? "backward" : "forward", n, start, sum);
                Check(sum == expected);
            }
            foreach (int width in new[] { 32, 1000 }) {
                start = Start();
                sum = 0;
                for (int j = 0; j < n / width; j++) {
                    long first = ((long)j * 7919 % (n / width)) * width;
                    foreach (var row in tx.SelectForwardFromTo<long,byte[]>("kv", first, true, first + width, false))
                        sum += Read(row.Value);
                }
                Report("range" + width, n / width, start, sum);
                Check(sum == Enumerable.Range(0,n / width * width).Sum(k => Read(data[k & 4095])));
            }
            start = Start();
            sum = 0;
            for (int j = 0; j < n / 256; j++) {
                var prefix = new byte[] {128, 0, 0, 0, 0, (byte)(j >> 8), (byte)j};
                foreach (var row in tx.SelectForwardStartsWith<byte[],byte[]>("kv", prefix)) sum += Read(row.Value);
            }
            Report("prefix", n / 256, start, sum);
            Check(sum == Enumerable.Range(0,n / 256 * 256).Sum(k => Read(data[k & 4095])));
        }
        foreach (bool write in new[] { false, true }) {
            var totals = new long[4];
            var tables = new[] { "shard0", "shard1", "shard2", "shard3" };
            start = Start();
            var threads = Enumerable.Range(0, 4).Select(w => new Thread(() => {
                using var tx = db.GetTransaction();
                int lo = w*n/4, hi = (w+1)*n/4;
                if (!write) { totals[w] = Points(tx, lo, hi, false); return; }
                for (int i=lo; i<hi; i++) {
                    int k = order[i];
                    tx.Insert(tables[w], (long)k, data[k & 4095]);
                }
                tx.Commit();
            })).ToArray();
            foreach (var thread in threads) thread.Start();
            foreach (var thread in threads) thread.Join();
            Report(write ? "write4" : "read4", n, start, totals.Sum());
            if (!write) Check(totals.Sum() == expected);
            else {
                using var tx = db.GetTransaction();
                Check(tables.Sum(t => tx.SelectForward<long,byte[]>(t).Sum(r => Read(r.Value))) == expected);
            }
        }
        using (var tx = db.GetTransaction()) {
            start = Start();
            for (int i = 0; i < n/4; i++) {
                int k = order[i];
                tx.Insert("kv", (long)k, data[(k+1) & 4095]);
            }
            tx.Commit();
            Report("update", n/4, start);
            for (int i = 0; i < n/4; i++) {
                int k = order[i];
                Check(tx.Select<long,byte[]>("kv",k).Value.AsSpan().SequenceEqual(data[(k+1) & 4095]));
            }
            start = Start();
            for (int i = 0; i < n/10; i++) tx.RemoveKey("kv",(long)order[i]);
            tx.Commit();
            Report("delete", n/10, start);
            Check(tx.Count("kv") == (ulong)(n - n/10));
            for (int i = 0; i < n/10; i++) Check(!tx.Select<long,byte[]>("kv",order[i]).Exists);
        }
        int m = n/4;
        using (var tx = db.GetTransaction()) {
            start = Start();
            var child = tx.InsertTable<byte>("nested",42,0).GetTable(12,3);
            for (int i=0; i<m; i++) {
                int k = (int)((long)i * 7919 % m);
                child.Insert(k,k ^ 0x55aa55aa);
            }
            tx.Commit();
            Report("nested_insert",m,start);
        }
        using (var tx = db.GetTransaction()) {
            var child = tx.SelectTable<byte>("nested",42,0).GetTable(12,3);
            Check(child.Count() == (ulong)m);
            long goal = Enumerable.Range(0,m).Sum(k => (long)(k ^ 0x55aa55aa));
            start = Start();
            sum = 0;
            for (int i=0; i<m; i++) sum += child.Select<int,int>((int)((long)i*7907%m)).Value;
            Report("nested_select",m,start,sum);
            Check(sum == goal);
            child.ValuesLazyLoadingIsOn = false;
            start = Start();
            sum = 0;
            foreach (var row in child.SelectForward<int,int>()) sum += row.Value;
            Report("nested_scan",m,start,sum);
            Check(sum == goal);
        }
        return;
    }
    int size = measured ? 10000 : 1000;
    int queries = measured ? 200 : 20;
    var docs = Enumerable.Range(0,size).Select(i => {
        var id = new byte[4];
        BinaryPrimitives.WriteInt32BigEndian(id, i);
        return (id, word: $"code{i%100:D3}end", tag: $"tag{i%100:D3}");
    }).ToArray();
    var tokens = Enumerable.Range(0,100).Select(i => ($"de{i:D3}e", $"tag{i:D3}")).ToArray();
    using (var tx = db.GetTransaction()) {
        long t = Start();
        foreach (var doc in docs) tx.TextInsert("words",doc.id,doc.word,doc.tag);
        tx.Commit();
        Report("text_insert",size,t);
    }
    using (var tx = db.GetTransaction()) {
        foreach (bool sub in new[]{ false, true }) {
            long sum = 0;
            long t = Start();
            for (int j=0; j<queries; ++j) {
                var (part,tag) = tokens[j%100];
                var hits = tx.TextSearch("words").BlockAnd(sub ? part : "",sub ? "" : tag).GetDocumentIDs();
                int count = 0;
                foreach (var id in hits) { sum += BinaryPrimitives.ReadInt32BigEndian(id); count++; }
                Check(count == size/100);
            }
            Report(sub ? "substring" : "exact", queries,t,sum);
        }
    }
    float[] Vector() {
        var v = new float[32];
        for(int j=0;j<v.Length;j++) v[j]=input.ReadSingle();
        return v;
    }
    var items = Enumerable.Range(0,size).Select(i => ((long)i,Vector())).ToList();
    var query = Enumerable.Range(0,queries).Select(i => Vector()).ToArray();
    var settings = new Transaction.VectorTableParameters<float[]> { QuantityOfLogicalProcessorToCompute = 1 };
    using (var tx = db.GetTransaction()) {
        long t = Start();
        tx.VectorsInsert("vectors",items,settings);
        tx.Commit();
        Report("vector_insert",size,t);
    }
    using (var tx = db.GetTransaction()) {
        var ids = new long[queries*10];
        long t = Start();
        for (int j=0;j<queries;j++) {
            int k = 0;
            foreach (var row in tx.VectorsSearchSimilar("vectors",query[j],10,settings)) ids[j*10+k++]=row.externalId;
            Check(k==10);
        }
        Report("knn",queries,t);
        if(measured) Console.WriteLine("IDs "+string.Join(",",ids));
    }
}
