#if DBREEZE_144
using DBreeze;
using DBreeze.Transactions;
using DBreeze.Utils;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static partial class VectorMembers {
    public static void SharedCounts(string action, string path) {
        using var store = new ScanStore(path);
        if (action.StartsWith("draft-clear-")) { DraftClear(store.Engine, action); return; }
        if (action == "drafts") { CheckDrafts(store.Engine); return; }
        if (action == "settings") { CheckSettings(store.Engine); return; }
        if (action.StartsWith("source-")) { CheckSources(store.Engine, action); return; }
        if (action.StartsWith("input-")) { CheckInputs(store.Engine, action); return; }
        foreach (int size in new[] { 1, 2, 32 }) {
            if (action == "life") {
                Lifetimes<float[], double[]>(store.Engine, "shared", "f", size);
                Lifetimes<double[], float[]>(store.Engine, "shared", "d", size);
                continue;
            }
            SharedCounts<float[], double[]>(store.Engine, action, "f" + size, size);
            SharedCounts<double[], float[]>(store.Engine, action, "d" + size, size);
        }
    }

    static void SharedCounts<T,U>(DBreezeEngine db, string action, string name, int size) {
        var p = new Transaction.VectorTableParameters<T> { QuantityOfLogicalProcessorToCompute = 1, BucketSize = size };
        var other = new Transaction.VectorTableParameters<U> { QuantityOfLogicalProcessorToCompute = 1, BucketSize = size };
        using var t = db.GetTransaction();
        void Add(long id) {
            if (p is F f) t.VectorsInsert(name, [(id, [1, id])], f);
            else t.VectorsInsert(name, [(id, [1, id])], (D)(object)p);
        }
        void Report(string step) {
            var n = t.VectorsCount(name, p);
            var d = t.VectorsCount(name, p, true);
            var b = t.VectorsCount(name, other);
            var e = t.VectorsCount(name, other, true);
            var ids = t.VectorsGetAll(name, p).Select(x => x.Item1).ToArray();
            if (n != b || d != e || n != ids.Length) throw new Exception(name + step);
            Console.WriteLine($"shared {name} {step} {n}/{d} {string.Join(",", ids)}");
        }
        if (action == "seed") {
            for (int id = 1; id <= 4; id++) Add(id);
            t.Commit();
            Report("seed");
        } else if (action == "edit") {
            t.VectorsCount(name, other);
            Report("before");
            for (int i = 0; i < 2; i++) {
                t.VectorsRemove(name, [1, 1], p);
                Report("first");
                t.VectorsRemove(name, [3, 3], other);
                Report("second");
                if (i == 0) {
                    t.Rollback();
                    t.Rollback();
                    Report("rollback");
                } else {
                    t.Commit();
                    t.Commit();
                    Report("commit");
                }
            }
            Add(1);
            Add(5);
            Report("replaced");
            t.VectorsRemove(name, [5], other);
            for (int i = 0; i < 2; i++) {
                try {
                    if (other is F f) t.VectorsInsert(name, [(6, [1, 6])], f);
                    else t.VectorsInsert(name, [(6, [1, 6])], (D)(object)other);
                    throw new Exception("Mixed precision accepted");
                } catch (InvalidOperationException) {}
                Report("rejected" + i);
                t.Commit();
            }
        } else if (action == "read") {
            Report("reopen");
        } else if (action == "invalid") {
            t.SynchronizeTables(name, "side");
            byte[] owner = t.Select<byte[],byte[]>(name, 4.ToIndex(2L)).Value;
            foreach (byte[] bad in new byte[][] {
                owner, null, owner[..7], [..owner, 0], 2.ToIndex(-1, 0)[1..],
                2.ToIndex(99, 0)[1..], 2.ToIndex(0, -1)[1..], 2.ToIndex(0, 99)[1..]
            }) {
                t.Insert(name, 4.ToIndex(6L), bad);
                t.Insert("side", 1, 1);
                try { t.VectorsGetByExternalId(name, [6], p, false).ToList(); throw new Exception("ID"); }
                catch (InvalidDataException) {}
                try { t.VectorsGetAll(name, p).ToList(); throw new Exception("scan"); }
                catch (InvalidDataException) {}
                try { t.VectorsRemove(name, [1, 6, 2], other); throw new Exception("remove"); }
                catch (InvalidDataException) {}
                try { t.Commit(); throw new Exception("commit"); }
                catch (InvalidOperationException) {}
                try { t.VectorsCount(name, p); throw new Exception("count"); }
                catch (InvalidOperationException) {}
                t.Rollback();
                if (t.Select<int,int>("side", 1).Exists) throw new Exception("side");
                Report("restored");
            }

            // A dangling address may coincide with the very next insertion.
            // Resolve it against the original graph, before allocating nodes.
            var next = 2.ToIndex(4 / size, 4 % size)[1..];
            foreach (var address in new[] { owner, next }) {
                t.Insert(name, 4.ToIndex(6L), address);
                try { Add(6); throw new Exception("Stale replacement accepted"); }
                catch (InvalidDataException) {}
                try { t.Commit(); throw new Exception("Stale replacement committed"); }
                catch (InvalidOperationException) {}
                t.Rollback();
                Report("replacement-rollback");
            }
        } else throw new ArgumentException(action);
    }
}
#endif
