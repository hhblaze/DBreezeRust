using DBreeze;
using System.Reflection;

// Run separately from the benchmark. A Release build with test hooks
// counts flushes during a batch, excluding both commit and rollback.
static class WriterFlushes
{
    public static void Run(string root)
    {
        if (Directory.Exists(root)) throw new IOException("Fresh directory required");
        var handler = typeof(DBreezeEngine).Assembly
            .GetType("DBreeze.Storage.DurabilityTestHooks", true)!
            .GetField("Handler", BindingFlags.Static | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("Run the hook-enabled build");
        foreach (int count in new[] { 100, 498, 499, 500, 501, 997, 998, 999, 1000, 1001, 1002, 10000 })
        {
            string path = Path.Combine(root, count.ToString());
            int undo = 0, marker = 0, writes = 0;
            void Observe(string checkpoint)
            {
                switch (checkpoint)
                {
                    case "storage.rollback.flushed": undo++; break;
                    case "storage.active-marker.flushed": marker++; break;
                    case "storage.data.written": writes++; break;
                }
            }
            using (var engine = new DBreezeEngine(path))
            using (var tx = engine.GetTransaction())
            {
                tx.SynchronizeTables("left", "right");
                for (int k = 0; k < count; k++)
                {
                    tx.Insert("left", k, k);
                    tx.Insert("right", k, ~k);
                }
                tx.Commit();
                handler.SetValue(null, (Action<string>)Observe);
                try
                {
                    for (int k = 0; k < count; k++)
                    {
                        tx.Insert("left", k, ~k);
                        tx.Insert("right", k, k);
                    }
                }
                finally { handler.SetValue(null, null); }
                tx.Rollback();
            }
            using var reopened = new DBreezeEngine(path);
            using var read = reopened.GetTransaction();
            if (read.Count("left") != (ulong)count || read.Count("right") != (ulong)count)
                throw new InvalidDataException("Unexpected row count after rollback");
            for (int k = 0; k < count; k++)
            {
                var a = read.Select<int, int>("left", k);
                var b = read.Select<int, int>("right", k);
                if (!a.Exists || !b.Exists || a.Value != k || b.Value != ~k)
                    throw new InvalidDataException($"Rollback mismatch at {k}");
            }
            Console.WriteLine($"{count},{undo},{marker},{writes}");
        }
    }
}
