#if DBREEZE_144
using DBreeze;
using DBreeze.HNSW;
using DBreeze.Transactions;
using DBreeze.Utils;
using System.Diagnostics;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;

static class TurboCacheProbe {
    public static void Run() {
        foreach (var scenario in new[] { "stable", "modes", "pair", "churn" }) {
            for (int pass = 0; pass <= 5; pass++) RunPass(scenario, pass);
        }
    }

    static void RunPass(string scenario, int pass) {
        const int count = 36;
        using var db = new DBreezeEngine(new DBreezeConfiguration { Storage = DBreezeConfiguration.eStorage.MEMORY });
        var tables = Enumerable.Range(0,count).Select(i => "turbo" + i).ToArray();
        var point = Enumerable.Range(0,128).Select(i => (float)(i % 23 - 11)).ToArray();
        var rows = new List<(long,float[])> { (1,point) };
        var settings = Enumerable.Range(0,count).Select(i => new F {
            QuantityOfLogicalProcessorToCompute = 1,
            TurboQuant = new TurboQuantParams {
                Mode = scenario == "modes" && i % 2 == 0 ? eTurboQuantMode.MSE : eTurboQuantMode.InnerProduct,
                BitWidth = scenario == "modes" ? 1 + i % 8 : 4,
                RandomSeed = -561 + (scenario == "churn" ? i : scenario == "pair" ? i % 2 : 0)
            }
        }).ToArray();
        var times = new long[count];
        long bytes = GC.GetTotalAllocatedBytes(true);
        var started = Stopwatch.GetTimestamp();
        for (int i = 0; i < count; i++) {
            var start = Stopwatch.GetTimestamp();
            using (var tx = db.GetTransaction()) {
                tx.VectorsInsert(tables[i], rows, settings[i]);
                tx.Commit();
            }
            times[i] = Stopwatch.GetElapsedTime(start).Ticks * 100;
        }
        long total = Stopwatch.GetElapsedTime(started).Ticks * 100;
        bytes = GC.GetTotalAllocatedBytes(true) - bytes;
        Array.Sort(times);
        using var read = db.GetTransaction();
        ulong checksum = 0;
        for (int i = 0; i < count; i++) {
            int prefix = settings[i].TurboQuant.Mode == eTurboQuantMode.MSE ? 6 : 7;
            var raw = read.Select<byte[],byte[]>(tables[i], prefix.ToIndex(1L)).Value;
            foreach (var b in raw) checksum = unchecked(checksum * 31 + b);
        }
        Console.WriteLine($"{scenario},{pass},{count},{total},{times[17]},{times[34]},{times[35]},{bytes},{checksum}");
    }
}
#endif
