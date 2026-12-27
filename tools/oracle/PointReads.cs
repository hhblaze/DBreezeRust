#if DBREEZE_144
using DBreeze;
using DBreeze.Transactions;
using System.Diagnostics;

static class PointReads {
    const string MainTable = "read-main", Child = "read-child";
    const int Count = 65536, Slots = 128;

    static DBreezeEngine Open(string path, string mode) {
        var config = mode == "memory"
            ? MemoryIsolation.Configuration()
            : new DBreezeConfiguration { DBreezeDataFolderName = path };
        if (mode == "mask") config.AlternativeTablesLocations["read-*"] = "";
        return new DBreezeEngine(config);
    }

    static void Publish(DBreezeEngine db, int revision) {
        using (var tx = db.GetTransaction()) {
            if (revision == 0) {
                for (int i = 0; i < Count; i++) tx.Insert(MainTable, i, i);
            } else tx.Insert(MainTable, 0, Count);
            tx.Commit();
        }
        using (var tx = db.GetTransaction()) {
            for (int i = 0; i < Slots; i++)
                tx.InsertTable<int>(Child, i, 0).Insert(1, i + revision);
            tx.Commit();
        }
    }

    static int Read(Transaction t, bool nested, int key) {
        var row = nested ? t.SelectTable<int>(Child, key, 0).Select<int,int>(1)
                         : t.Select<int,int>(MainTable, key);
        if (!row.Exists) throw new InvalidDataException("Missing point");
        return row.Value;
    }

    static void Verify(string path, string mode) {
        using var db = Open(path, mode);
        using var tx = db.GetTransaction();
        if (mode is "mask" or "memory") {
            if (tx.Count(MainTable) != 0 || tx.Count(Child) != 0)
                throw new InvalidDataException("Unexpected persistent table");
            return;
        }
        if (tx.Count(MainTable) != Count || tx.Count(Child) != Slots)
            throw new InvalidDataException("Missing disk data");
        for (int i = 0; i < Count; i++)
            if (Read(tx, false, i) != (i == 0 ? Count : i)) throw new InvalidDataException("Wrong primary value");
        for (int i = 0; i < Slots; i++)
            if (Read(tx, true, i) != i+1) throw new InvalidDataException("Wrong nested value");
    }

    static long Nanoseconds(long tick) =>
        (long)((Stopwatch.GetTimestamp() - tick) * (1e9 / Stopwatch.Frequency));

    static void Pass(string path, string mode, int pass) {
        if (mode == "disk") {
            using var seed = Open(path, mode);
            Publish(seed, 0);
        }
        using (var db = Open(path, mode)) {
            if (mode != "disk") Publish(db, 0);
            foreach (string phase in new[] {"first", "repeat", "same", "updated"}) {
                if (phase == "updated") Publish(db, 1);
                using var tx = db.GetTransaction();
                foreach (bool nested in new[] {false,true}) {
                    int count = nested ? Slots : Count;
                    string kind = nested ? "nested" : "main";
                    long[] times = new long[count];
                    long sum = 0;
                    long before = GC.GetTotalAllocatedBytes(true);
                    long start = Stopwatch.GetTimestamp();
                    for (int i = 0; i < count; i++) {
                        int key = phase == "same" ? 0 : i * 7919 % count;
                        long tick = Stopwatch.GetTimestamp();
                        int result = Read(tx, nested, key);
                        times[i] = Nanoseconds(tick);
                        sum += result;
                    }
                    long ns = Nanoseconds(start);
                    long bytes = GC.GetTotalAllocatedBytes(true) - before;
                    long expected = phase == "same" ? 0 : (long)count * (count + (phase == "updated" ? 1 : -1)) / 2;
                    if (sum != expected) throw new InvalidDataException("Incorrect point checksum");
                    Array.Sort(times);
                    long Q(int p) => times[(count-1)*p/100];
                    Console.WriteLine($"{pass},{phase},{kind},{count},{ns},{Q(50)},{Q(95)},{Q(99)},{bytes},{sum},-1,-1");
                }
            }
        }
        if (mode is "mask" or "memory") Verify(path, mode);
    }

    public static void Run(string root, string mode) {
        for (int pass = 0; pass <= 5; pass++) {
            string path = Path.Combine(root, pass.ToString());
            if (mode == "verify") Verify(path, "disk");
            else Pass(path, mode, pass);
        }
    }
}
#endif
