using DBreeze;
using System.Diagnostics;
using System.Globalization;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
var (baseline, version, sha, hooks) = ReferenceIdentity.Check(typeof(DBreezeEngine).Assembly);
if (baseline != "1.149" || hooks) throw new Exception("Pinned 1.149 build required");
Console.WriteLine($"DLL {version} {sha}");
var mode = args[0];
var folder = args[1];
if (mode.StartsWith("draft-")) {
    DraftCheck.Run(folder, mode);
    return;
}
if (mode == "contracts") {
    Directory.CreateDirectory(folder);
    Counter.Check(Path.Combine(folder,"counter"));
    Model.Record(Path.Combine(folder,"random-148.tsv"));
    return;
}
using var input = new BinaryReader(File.OpenRead(args[2]));
const int N = 100000;
if (input.ReadInt32() != N) throw new Exception("Invalid count");
var random = Enumerable.Range(0, N).Select(_ => input.ReadInt32()).ToArray();
var sequential = Enumerable.Range(0, N).ToArray();
var local = random.OrderBy(k => k >> 8).ToArray();
var data = Enumerable.Range(0, 4096).Select(k =>
    Enumerable.Range(0, 256).Select(j => (byte)(k * 31 + j * 17 + (k >> 8))).ToArray()).ToArray();
byte[] Value(int k, bool edited) => data[(k + (edited && k % 100 == 0 ? 1 : 0)) & 4095];
var cases = new[] { ("seq", sequential, N), ("kv", random, N), ("local", local, N), ("batch", random, 1000) };

if (mode == "write") {
    Write(false);
    Write(true);
    throw new Exception("Expected termination");
}
if (mode is not ("edit" or "verify")) throw new Exception("Bad command");
using var engine = new DBreezeEngine(folder);
foreach (var (name, _, _) in cases) {
    using var tx = engine.GetTransaction();
    bool edited = mode == "verify";
    int count = 0;
    tx.ValuesLazyLoadingIsOn = false;
    foreach (var row in tx.SelectForward<long,byte[]>(name)) {
        if (row.Key != count || !row.Value.AsSpan().SequenceEqual(Value(count,edited)))
            throw new Exception($"Invalid {name} row {count} in {mode}");
        count++;
    }
    if (count != N || tx.Count(name) != N) throw new Exception($"Wrong size {name}");
    if (!edited) {
        for (int i = 0; i < N; i += 100)
            tx.Insert(name, (long)i, Value(i,true));
        tx.Commit();
        tx.Insert(name, 0L, new byte[] {1});
        tx.Insert(name, (long)N, new byte[] {2});
        tx.Rollback();
    }
}
Console.WriteLine($"PASS {mode}");

void Write(bool measured) {
    string path = measured ? folder : folder + "-warmup";
    Directory.CreateDirectory(path);
    using var db = new DBreezeEngine(path);
    foreach (var (name, keys, batch) in cases) {
        var order = measured ? keys : keys.Where(k => k < 4000).ToArray();
        using var tx = db.GetTransaction();
        if (measured) {
            Console.WriteLine($"READY {name}");
            if (Console.ReadLine() != "GO") throw new Exception("Missing start");
        }
        long insert = 0, commit = 0;
        for (int start = 0; start < order.Length; start += batch) {
            int end = Math.Min(start + batch, order.Length);
            var begin = Stopwatch.GetTimestamp();
            for (int i = start; i < end; i++) {
                int k = order[i];
                tx.Insert(name, (long)k, data[k & 4095]);
            }
            var boundary = Stopwatch.GetTimestamp();
            tx.Commit();
            var stop = Stopwatch.GetTimestamp();
            insert += boundary - begin;
            commit += stop - boundary;
        }
        if (!measured) continue;
        long Ns(long ticks) => (long)(ticks * (1e9 / Stopwatch.Frequency));
        Console.WriteLine($"{name} {Ns(insert)} {Ns(commit)}");
        if (name == "batch") {
            Console.Out.Flush();
            // The controller kills the child here, before either Dispose.
            Thread.Sleep(Timeout.Infinite);
        }
    }
}
