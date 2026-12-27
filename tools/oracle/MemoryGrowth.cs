#if DBREEZE_144
using DBreeze;
using System.Diagnostics;

static class MemoryGrowth {
    const int Size = 512, Window = 128;
    const string Table = "work";
    static readonly byte[] Value = Enumerable.Repeat((byte)7, 8).ToArray();

    static long Nanoseconds(long tick) =>
        (long)((Stopwatch.GetTimestamp() - tick) * (1e9 / Stopwatch.Frequency));

    static void Write(DBreezeEngine db, int windows, int pass) {
        for (int w = 0; w < windows; w++) {
            var times = new long[Window];
            long commits = 0, inserts = 0;
            long before = GC.GetTotalAllocatedBytes(true);
            long start = Stopwatch.GetTimestamp();
            for (int i = 0; i < Window; i++) {
                int first = 1 + (w * Window + i) * Size;
                long tick = Stopwatch.GetTimestamp();
                using (var tx = db.GetTransaction()) {
                    long inserting = Stopwatch.GetTimestamp();
                    for (int key = first; key < first + Size; key++)
                        tx.Insert(Table, key, Value);
                    inserts += Nanoseconds(inserting);
                    long committing = Stopwatch.GetTimestamp();
                    tx.Commit();
                    commits += Nanoseconds(committing);
                }
                times[i] = Nanoseconds(tick);
            }
            long total = Nanoseconds(start);
            long bytes = GC.GetTotalAllocatedBytes(true) - before;
            Array.Sort(times);
            int rows = (w + 1) * Window * Size;
            Console.WriteLine($"{pass},{rows},{total},{inserts},{commits},{times[63]},{times[121]},{times[126]},{bytes}");
        }
        using var fresh = db.GetTransaction();
        int count = windows * Window * Size;
        if (fresh.Count(Table) != (ulong)count + 2) throw new InvalidDataException("Incorrect count");
        for (int last = Size; last <= count; last += Size)
            foreach (int key in new[] { last - Size + 1, last })
                if (!fresh.Select<int,byte[]>(Table, key).Value.SequenceEqual(Value))
                    throw new InvalidDataException("Missing batch boundary");
    }

    public static void Run(bool held, int windows) {
        for (int pass = 0; pass <= 5; pass++) {
            using var db = new DBreezeEngine(MemoryIsolation.Configuration());
            using (var seed = db.GetTransaction()) {
                seed.Insert(Table, -1, Value);
                seed.Insert(Table, 0, Value);
                seed.Commit();
            }
            using var reader = held ? db.GetTransaction() : null;
            using var scan = reader?.SelectForward<int,byte[]>(Table).GetEnumerator();
            if (held && (!scan.MoveNext() || scan.Current.Key != -1))
                throw new InvalidDataException("Missing first row");
            Exception failure = null;
            var thread = new Thread(() => {
                try { Write(db, windows, pass); }
                catch (Exception e) { failure = e; }
            });
            thread.Start();
            thread.Join();
            if (failure != null) throw new InvalidOperationException("Writer failed", failure);
            if (held && (!scan.MoveNext() || scan.Current.Key != 0 ||
                         !scan.Current.Value.SequenceEqual(Value) || scan.MoveNext()))
                throw new InvalidDataException("Changed reader view");
        }
    }
}
#endif
