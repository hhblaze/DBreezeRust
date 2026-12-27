#if DBREEZE_144
using DBreeze;
using DBreeze.Transactions;
using DBreeze.Utils;
using System.Numerics;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static partial class VectorMembers {
    // V2-001. Each case checks both precision bindings and an unrelated graph.
    static void DraftClear(DBreezeEngine db, string action) {
        var f = Codec(0, size:32);
        var d = new D { QuantityOfLogicalProcessorToCompute = 1, BucketSize = 32 };
        foreach (bool recreate in new[]{ false, true })
        foreach (bool single in new[]{true, false})
        foreach (string step in new[]{ "pending", "searched", "committed", "fresh", "again", "rollback", "iterator" }) {
            string name = $"v{Bit(recreate)}{Bit(single)}{step}", keep = "keep"+name;
            long[] expected = step=="again" ? [3] : step=="rollback" && !recreate ? [1] : [];
            void Add(Transaction tx, long id) {
                if (single) tx.VectorsInsert(name, [(id, [1,0])], f);
                else tx.VectorsInsert(name, [(id, [1,0])], d);
            }
            IEnumerable<long> Search(Transaction tx) => single
                ? tx.VectorsSearchSimilar(name,[1,0],10,f).Select(r=>r.Item1)
                : tx.VectorsSearchSimilar(name,[1,0],10,d).Select(r=>r.Item1);
            void Check(Transaction tx) {
                var raw = tx.SelectForward<byte[],byte[]>(name).Select(r=>Convert.ToHexString(r.Key)).ToArray();
                var all = single ? tx.VectorsGetAll(name,f).Select(r=>r.Item1) : tx.VectorsGetAll(name,d).Select(r=>r.Item1);
                if (tx.Count(name)!=(ulong)raw.Length || (raw.Length==0)!=(expected.Length==0)
                    || tx.VectorsCount(name,f)!=expected.Length || tx.VectorsCount(name,d)!=expected.Length
                    || tx.VectorsCount(name,d,true)!=0 || !all.SequenceEqual(expected)
                    || !Search(tx).SequenceEqual(expected)
                    || (step!="rollback" && tx.VectorsSearchSimilar(keep,[0,1],10,f).Single().Item1!=9))
                    throw new InvalidDataException(name);
                Console.WriteLine($"{name} [{string.Join(",",raw)}] [{string.Join(",",expected)}]");
            }
            if (action == "draft-clear-write") {
                if (step=="fresh") {
                    using var seed = db.GetTransaction();
                    Add(seed,1);
                    seed.Commit();
                }
                using var tx = db.GetTransaction();
                tx.SynchronizeTables(name,keep);
                if (step!="fresh") Add(tx,1);
                if (step is "committed" or "rollback") tx.Commit();
                if (step=="rollback") Add(tx,2);
                if (step=="searched" && Search(tx).Single()!=1) throw new InvalidDataException(name);
                var iterator = step=="iterator" ? Search(tx).GetEnumerator() : null;
                if (iterator!=null && (!iterator.MoveNext() || iterator.Current!=1)) throw new InvalidDataException(name);
                tx.VectorsInsert(keep,[(9L,[0,1])],f);
                tx.RemoveAllKeys(name,recreate);
                if (tx.Count(name)!=0) throw new InvalidDataException(name);
                if (step=="again") Add(tx,3);
                iterator?.Dispose();
                if (step=="rollback") tx.Rollback();
                tx.Commit();
                tx.Commit();
                Check(tx);
            } else if (action=="draft-clear-read") {
                using var tx = db.GetTransaction();
                Check(tx);
            } else throw new ArgumentException(action);
        }
    }

    static void CheckDrafts(DBreezeEngine db) {
        foreach (int size in new[] { 1, 32 }) {
            foreach (int mode in new[] { 0, 1, 2 }) {
                var f = Codec(mode, size:size);
                Drafts<float>(db, $"draftF{mode}b{size}", f,
                    (t, name, rows) => t.VectorsInsert(name, rows, f),
                    (t, name, q) => t.VectorsSearchSimilar(name, q, 10, f));
            }
            var d = new D { QuantityOfLogicalProcessorToCompute = 1, BucketSize = size };
            Drafts<double>(db, $"draftDb{size}", d,
                (t, name, rows) => t.VectorsInsert(name, rows, d),
                (t, name, q) => t.VectorsSearchSimilar(name, q, 10, d));
        }
    }

    static void Drafts<T>(DBreezeEngine db, string name, Transaction.VectorTableParameters<T[]> p,
        Action<Transaction,string,List<(long,T[])>> insert,
        Func<Transaction,string,T[],IEnumerable<(long id,T distance)>> search)
        where T: unmanaged, IFloatingPointIeee754<T> {
        using var tx = db.GetTransaction();
        T[] Point(int x,int y) => [T.CreateChecked(x),T.CreateChecked(y)];
        void State(string step) {
            var n = tx.VectorsCount(name,p);
            var d = tx.VectorsCount(name,p,true);
            var all = Entries(tx.VectorsGetAll(name,p,false));
            var selected = Entries(tx.VectorsGetByExternalId(name,[1,2,3,4],p,true));
            var rows = tx.SelectForward<byte[],byte[]>(name).Select(r =>
                Convert.ToHexString(r.Key) + (r.Key[0] == 5 ? "" : "/" + Convert.ToHexString(r.Value)));
            var first = tx.Select<byte[],byte[]>(name,2.ToIndex(0,0)).Exists;
            var header = tx.Select<byte[],byte[]>(name,3.ToIndex(0)).Exists;
            Console.WriteLine($"{name} {step} {n}/{d} [{all}] [{selected}] {tx.Count(name)} {Bit(first)}{Bit(header)} {string.Join(",",rows)}");
        }
        insert(tx,name,[(1,Point(1,0)),(2,Point(0,1))]);
        State("insert");
        tx.RandomKeySorter.Flush();
        State("sorter");
        insert(tx,name,[(1,Point(-1,0))]);
        State("replace");
        try {
            search(tx,name,[]).ToArray();
            throw new Exception("empty query accepted");
        } catch (ArgumentException) {}
        State("empty");
        var query = search(tx,name,Point(1,0));
        State("created");
        if (!query.Take(1).Any()) throw new Exception("missing hit");
        State("first");
        if (query.Take(2).Count()!=2) throw new Exception("missing second hit");
        State("last");
        insert(tx,name,[(1,Point(2,1))]);
        State("before-error");
        try {
            search(tx,name,[T.One]).ToArray();
            throw new Exception("width accepted");
        } catch (AggregateException e) when (e.Flatten().InnerExceptions.All(x=>x is ArgumentException)) {
        } catch (ArgumentException) {}
        State("failed");
        insert(tx,name,[(1,Point(-1,0))]);
        State("before-full");
        if (query.ToArray().Length != 2) throw new Exception("missing hits");
        State("exhausted");
        insert(tx,name,[(3,Point(3,4))]);
        State("append");
        tx.VectorsRemove(name,[],p);
        State("empty-remove");
        insert(tx,name,[(4,Point(4,3))]);
        tx.VectorsRemove(name,[2],p);
        State("remove");
        tx.Commit();
        State("commit");
        insert(tx,name,[(3,Point(-3,4))]);
        State("again");
        tx.Rollback();
        State("rollback");
        insert(tx,name,[(4,Point(-4,3))]);
        State("retry");
        tx.Commit();
        State("committed");
    }
}
#endif
