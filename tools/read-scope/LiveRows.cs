using DBreeze;
using DBreeze.Exceptions;
using DBreeze.Objects;
using DBreeze.Transactions;

// Equal-size overwrites, relocation and a nested update in one publication.
// The reader keeps individual rows, never a writer or a synchronized table.
internal static class LiveRows
{
    const string Name = "row";
    static byte[] Data(byte revision, int size = 32) => Enumerable.Repeat(revision, size).ToArray();

    static string Value(byte[] data)
    {
        if (data == null || data.Length == 0 || data.Any(b => b != data[0]))
            throw new InvalidDataException("Mixed or missing value");
        return $"{data[0]}/{data.Length}";
    }

    static void Set(Transaction tx, byte value, bool seed)
    {
        tx.Insert(Name, 1, Data(value));
        if (!seed) tx.RemoveKey(Name, 2);
        tx.Insert(Name, 2, Data(value));
        foreach (int k in new[] { 3, 4, 5 })
        {
            byte[] old = seed ? null : tx.Select<int, byte[]>(Name, k).Value;
            byte[] data = Data(value, seed || k == 3 ? 32 : 4096);
            byte[] next = k == 4 ? tx.InsertDataBlockWithFixedAddress(Name, old, data)
                                 : tx.InsertDataBlock(Name, old, data);
            if (!seed && (old.AsSpan(0, 8).SequenceEqual(next.AsSpan(0, 8)) != (k != 5)))
                throw new InvalidDataException($"Unexpected block placement at {k}");
            tx.Insert(Name, k, next);
        }
        var child = tx.InsertTable(Name, 6, 0);
        child.Insert(1, (int)value);
        byte[] address = seed ? null : child.Select<int, byte[]>(2).Value;
        child.Insert(2, child.InsertDataBlock(address, Data(value)));
        tx.ObjectInsert(Name, new DBreezeObject<byte[]> {
            Entity = Data(value, seed ? 32 : 4096),
            Indexes = [new DBreezeIndex(1, (byte)8) { PrimaryIndex = true }]
        }, false);
    }

    static void Verify(Transaction tx)
    {
        for (int k = 1; k <= 5; k++)
        {
            var row = tx.Select<int, byte[]>(Name, k);
            var data = k <= 2 ? row.Value :
                k == 4 ? row.GetDataBlockWithFixedAddress<byte[]>() : row.GetDataBlock();
            if (Value(data) != (k < 4 ? "2/32" : "2/4096"))
                throw new InvalidDataException($"Unexpected live value at {k}");
        }
        if (tx.SelectTable(Name, 6, 0).Select<int, int>(1).Value != 2)
            throw new InvalidDataException("Unexpected nested value");
        if (Value(tx.SelectTable(Name, 6, 0).Select<int, byte[]>(2).GetDataBlock()) != "2/32" ||
            Value(tx.Select<byte[], byte[]>(Name, [1,8]).ObjectGet<byte[]>().Entity) != "2/4096")
            throw new InvalidDataException("Unexpected nested block or object");
    }

    static void CheckDisposed(DBreezeEngine db)
    {
        var tx = db.GetTransaction();
        tx.ValuesLazyLoadingIsOn = true;
        var lazy = tx.Select<int, byte[]>(Name, 1);
        var loaded = tx.Select<int, byte[]>(Name, 1);
        var block = tx.Select<int, byte[]>(Name, 3);
        var parent = tx.Select<int, byte[]>(Name, 6);
        _ = loaded.Value;
        _ = block.Value;
        tx.Dispose();
        if (!lazy.Exists || lazy.Key != 1 || Value(loaded.Value) != "1/32" ||
            Value(loaded.GetValuePart(2, 8)) != "1/8")
            throw new InvalidDataException("Lost materialized data");
        var inactive = DBreezeException.Throw(DBreezeException.eDBreezeExceptions.ROW_TRANSACTION_IS_NOT_ACTIVE);
        void MustReject(Func<object> read)
        {
            try { read(); }
            catch (Exception e) when (e.GetType() == inactive.GetType() && e.Message == inactive.Message)
            {
                return;
            }
            throw new InvalidDataException("Read accepted after transaction disposal");
        }
        MustReject(() => lazy.Value);
        MustReject(() => lazy.GetValuePart(0, 8));
        MustReject(() => loaded.LinkToValue);
        MustReject(() => block.GetDataBlock());
        MustReject(() => parent.GetTable(0));
        Console.WriteLine("PASS disposed row, loaded bytes and 5 rejected storage reads");
    }

    public static void Run(string path, string action)
    {
        using var db = new DBreezeEngine(path);
        if (action == "disposed") { CheckDisposed(db); return; }
        using var tx = db.GetTransaction();
        if (action == "seed")
        {
            Set(tx, 1, true);
            tx.Commit();
            return;
        }
        if (action == "verify") { Verify(tx); return; }
        if (action != "write") throw new ArgumentException(action);
        tx.ValuesLazyLoadingIsOn = true;
        var lazy = Enumerable.Range(1, 6).Select(k => tx.Select<int, byte[]>(Name, k)).ToArray();
        var loaded = Enumerable.Range(1, 5).Select(k => tx.Select<int, byte[]>(Name, k)).ToArray();
        foreach (var row in loaded) _ = row.Value;
        var scoped = tx.Select<int, byte[]>(Name, 1, true);
        var nested = lazy[5].GetTable(0);
        var childRow = nested.Select<int, byte[]>(2);
        var entity = tx.Select<byte[], byte[]>(Name, [1,8]);
        var loadedEntity = tx.Select<byte[], byte[]>(Name, [1,8]);
        _ = loadedEntity.Value;
        void Observe(string stage)
        {
            void Show(string key, string value) => Console.WriteLine($"ROW {stage} {key} {value}");
            Show("part", Value(lazy[0].GetValuePart(0, 8)));
            Show("nested", lazy[5].GetTable(0).Select<int, int>(1).Value.ToString());
            Show("opened", nested.Select<int, int>(1).Value.ToString());
            Show("nested-block", Value(childRow.GetDataBlock()));
            Show("object", Value(entity.ObjectGet<byte[]>().Entity));
            Show("loaded-object", Value(loadedEntity.ObjectGet<byte[]>().Entity));
            foreach (var (kind, rows) in new[] { ("lazy", lazy), ("loaded", loaded) })
            {
                Show(kind + "-inplace", Value(rows[2].GetDataBlock()));
                Show(kind + "-fixed", Value(rows[3].GetDataBlockWithFixedAddress<byte[]>()));
                Show(kind + "-moved", Value(rows[4].GetDataBlock()));
            }
        }
        foreach (bool commit in new[] { false, true })
        {
            using var ready = new ManualResetEventSlim();
            using var resume = new ManualResetEventSlim();
            var worker = Task.Run(() =>
            {
                using var writer = db.GetTransaction();
                Set(writer, commit ? (byte)2 : (byte)3, false);
                ready.Set();
                if (!resume.Wait(TimeSpan.FromSeconds(30))) throw new TimeoutException();
                if (commit) writer.Commit(); else writer.Rollback();
            });
            try
            {
                if (!ready.Wait(TimeSpan.FromSeconds(30))) throw new TimeoutException();
                Observe(commit ? "pending-commit" : "pending-rollback");
            }
            finally { resume.Set(); worker.GetAwaiter().GetResult(); }
            Observe(commit ? "committed" : "rolled-back");
        }
        Console.WriteLine($"ROW final lazy {Value(lazy[0].Value)}");
        Console.WriteLine($"ROW final loaded {Value(loaded[0].Value)}");
        Console.WriteLine($"ROW final scoped {Value(scoped.Value)}");
        Console.WriteLine($"ROW final removed {Value(lazy[1].Value)}");
        for (int k = 1; k <= 2; k++)
        {
            var current = tx.Select<int, byte[]>(Name, k);
            bool same = lazy[k-1].LinkToValue.SequenceEqual(current.LinkToValue);
            if (same != (k == 1)) throw new InvalidDataException("Unexpected record placement");
            Console.WriteLine($"ROW final current-{k} {Value(current.Value)}");
        }
        Verify(tx);
    }
}
