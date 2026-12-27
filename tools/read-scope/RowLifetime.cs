using DBreeze;
using DBreeze.DataTypes;

// Each writer transaction belongs to a different thread from the retained row.
// Snapshot counters are sampled by the external process at writer boundaries.
internal static class RowLifetime
{
    const uint Count = 262_144;
    const uint Batch = 4096;
    const string Name = "t";

    static void Sample(string stage, uint commits)
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        long managed = GC.GetTotalMemory(true);
        Console.WriteLine($"SAMPLE {stage} {commits} {managed}");
        if (Console.ReadLine() != "ok") throw new IOException("Missing sample acknowledgement");
    }

    public static void Run(string path, string mode, Action<byte[], uint, uint> fill,
                           Action<byte[], uint, uint> check)
    {
        using var db = new DBreezeEngine(path);
        void Write(uint revision)
        {
            for (uint start = 0; start < Count; start += Batch)
            {
                using (var writer = db.GetTransaction())
                {
                    for (uint k = start; k < start + Batch; k++)
                    {
                        var data = new byte[256];
                        fill(data, k, revision);
                        writer.Insert(Name, k, data);
                    }
                    writer.Commit();
                }
                uint commits = start / Batch + 1;
                if (revision != 0 && commits is 1 or 16 or 32 or 64) Sample("write", commits);
            }
        }
        if (mode == "seed")
        {
            Write(0);
            return;
        }
        if (mode == "verify")
        {
            using var tx = db.GetTransaction();
            uint key = 0;
            foreach (var r in tx.SelectForward<uint, byte[]>(Name))
            {
                if (r.Key != key) throw new InvalidDataException("Unexpected order");
                check(r.Value, key++, 1);
            }
            if (key != Count) throw new InvalidDataException("Unexpected count");
            return;
        }
        const uint middle = Count / 2;
        using (var tx = db.GetTransaction())
        {
            tx.ValuesLazyLoadingIsOn = true;
            Row<uint, byte[]> row = null;
            byte[] copy = null;
            using var cursor = mode == "cursor" ? tx.SelectForward<uint, byte[]>(Name).GetEnumerator() : null;
            switch (mode)
            {
                case "idle": break;
                case "owned": copy = tx.Select<uint, byte[]>(Name, middle).Value; break;
                case "missing": row = tx.Select<uint, byte[]>(Name, Count + 1); break;
                case "lazy": row = tx.Select<uint, byte[]>(Name, middle); break;
                case "scoped": row = tx.Select<uint, byte[]>(Name, middle, true); break;
                case "loaded":
                    row = tx.Select<uint, byte[]>(Name, middle);
                    check(row.Value, middle, 0);
                    break;
                case "cursor":
                    if (!cursor.MoveNext() || cursor.Current.Key != 0) throw new InvalidDataException();
                    break;
                default: throw new ArgumentException(mode);
            }
            Sample("held", 0);
            Task.Factory.StartNew(() => Write(1), CancellationToken.None,
                TaskCreationOptions.LongRunning, TaskScheduler.Default).GetAwaiter().GetResult();
            if (mode == "missing")
            {
                if (row.Exists) throw new InvalidDataException("Spurious key");
            }
            else if (row != null) check(row.Value, middle, mode == "loaded" ? 0u : 1u);
            if (copy != null) check(copy, middle, 0);
            if (cursor != null)
            {
                if (!cursor.MoveNext() || cursor.Current.Key != 1) throw new InvalidDataException();
                Console.WriteLine($"CURSOR {BitConverter.ToUInt32(cursor.Current.Value)}");
            }
            check(tx.Select<uint, byte[]>(Name, middle).Value, middle, 1);
            GC.KeepAlive(row);
            GC.KeepAlive(copy);
        }
        Sample("released", 64);
    }
}
