using DBreeze;

static class MemoryAllocations
{
    public static void CheckDeleteLinks()
    {
        foreach (string mode in new[] { "clear", "delete", "replace" })
        foreach (int count in new[] { 1, 32, 256, 257, 4096, 5000 })
        {
            using var db = new DBreezeEngine(MemoryIsolation.Configuration());
            using (var tx = db.GetTransaction())
            {
                for (ushort i = 0; i < count; ++i) tx.Insert("t", i, i + 1);
                tx.Commit();
                if (mode == "clear") tx.RemoveAllKeys("t", false);
                else for (ushort i = 0; i < count; ++i)
                {
                    tx.RemoveKey("t", i);
                    if (mode == "replace") tx.Insert("t", i, -i - 1);
                }
                tx.Commit();
                Console.Write($"{mode} {count} {Read(tx)} ");
            }
            using var reader = db.GetTransaction();
            Console.WriteLine(Read(reader));
        }

        static string Read(DBreeze.Transactions.Transaction tx)
        {
            try { return tx.SelectDirect<byte[], byte[]>("t", new byte[] { 1 })?.Exists == true ? "row" : "missing"; }
            catch (ArgumentOutOfRangeException) { return "range"; }
        }
    }

    public static void Run()
    {
        foreach (int count in new[] { 10_000, 100_000, 1_000_000 })
        {
            using var db = new DBreezeEngine(MemoryIsolation.Configuration());
            using var tx = db.GetTransaction();
            byte[] seed = Enumerable.Repeat((byte)7, 32).ToArray();
            for (int i = 0; i < count; ++i) tx.Insert<int, byte[]>("t", i, seed);
            tx.Commit();
            int key = count / 2;
            foreach (string op in new[] { "full", "part", "growth" })
            {
                var link = tx.Select<int, byte[]>("t", key).LinkToValue;
                var expected = seed.ToArray();
                for (int run = 0; run < 6; ++run)
                {
                    int size = op switch { "part" => 1, "growth" => 33 + run, _ => 32 };
                    byte[] data = Enumerable.Repeat((byte)run, size).ToArray();
                    byte[] next;
                    long before = GC.GetAllocatedBytesForCurrentThread();
                    if (op == "part") tx.InsertPart<int, byte[]>("t", key, data, 15, out next);
                    else tx.Insert<int, byte[]>("t", key, data, out next);
                    tx.Commit();
                    long bytes = GC.GetAllocatedBytesForCurrentThread() - before;
                    if (op == "part") expected[15] = data[0];
                    else expected = data;
                    var row = tx.Select<int, byte[]>("t", key);
                    if (link.SequenceEqual(next) != (op != "growth") || !row.LinkToValue.SequenceEqual(next)
                        || !expected.SequenceEqual(row.Value) || tx.Count("t") != (ulong)count)
                        throw new InvalidDataException($"Invalid update {count} {op} {run}");
                    link = next;
                    if (run > 0) Console.WriteLine($"{count},{op},{run - 1},{bytes}");
                }
                ++key;
            }
            if (!seed.SequenceEqual(tx.Select<int, byte[]>("t", key).Value))
                throw new InvalidDataException("Adjacent record changed");
        }
    }

    public static void RunBatches()
    {
        foreach (int count in new[] { 1,16,64,128,257,512,10_000 })
        foreach (int step in new[] { 1,16,count }.Distinct().Where(s => s<=count))
        for (int trial=0; trial<6; ++trial)
        {
            using var db = new DBreezeEngine(MemoryIsolation.Configuration());
            using var tx = db.GetTransaction();
            byte[] value = Enumerable.Repeat((byte)7,32).ToArray();
            tx.Insert<int,byte[]>("t",-1,value);
            tx.Commit();
            long before = GC.GetAllocatedBytesForCurrentThread();
            for (int i=0; i<count; ++i)
            {
                tx.Insert<int,byte[]>("t",i,value);
                if ((i+1)%step==0 || i+1==count) tx.Commit();
            }
            long bytes=GC.GetAllocatedBytesForCurrentThread()-before;
            if (tx.Count("t") != (ulong)count+1) throw new InvalidDataException("Unexpected row count");
            for (int i=-1; i<count; ++i)
                if (!value.SequenceEqual(tx.Select<int,byte[]>("t",i).Value))
                    throw new InvalidDataException("Missing or incorrect value");
            if (trial>0) Console.WriteLine($"{count},{step},{trial-1},{bytes}");
        }
    }
}
