using DBreeze;
using DBreeze.Transactions;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

internal static class VectorTransfer
{
    // A transfer can replace the cached graph with a different precision.
    // The donor name remains registered even after its files have moved.
    internal static int Run(string action, string path)
    {
        if (action is not ("transfer-write" or "transfer-init" or "transfer-change" or "transfer-read"))
            throw new ArgumentException(nameof(action));
        using var db = new DBreezeEngine(path);
        var f = new F { QuantityOfLogicalProcessorToCompute = 1, BucketSize = 32 };
        var d = new D { QuantityOfLogicalProcessorToCompute = 1, BucketSize = 32 };
        void Add(Transaction t, string table, bool single, long id) {
            if (single) t.VectorsInsert(table, [(id, [1,id])], f);
            else t.VectorsInsert(table, [(id, [1,id])], d);
        }
        void Check(Transaction t, string table, bool single, params long[] expected) {
            var all = single ? t.VectorsGetAll(table,f).Select(r=>r.Item1) : t.VectorsGetAll(table,d).Select(r=>r.Item1);
            var hits = single ? t.VectorsSearchSimilar(table,[1,0],10,f).Select(r=>r.Item1)
                              : t.VectorsSearchSimilar(table,[1,0],10,d).Select(r=>r.Item1);
            if (!all.Order().SequenceEqual(expected) || !hits.Order().SequenceEqual(expected)
                || t.VectorsCount(table,f)!=expected.Length || t.VectorsCount(table,d)!=expected.Length
                || t.VectorsCount(table,d,true)!=0)
                throw new InvalidDataException($"Graph mismatch {table}, expected {string.Join(",",expected)}");
        }
        foreach (bool original in new[]{true, false})
        foreach (bool incoming in new[]{true, false})
        foreach (string step in new[]{"cold","count","search","commit"})
        foreach (string end in new[]{"none","commit","rollback"}) {
            string target = $"v{(original ? 1 : 0)}{(incoming ? 1 : 0)}{step}{end}", donor = "b"+target, keep = "c"+target;
            void Seed(Transaction t) {
                t.SynchronizeTables(target, donor, keep);
                Add(t,target,original,11);
                Add(t,donor,incoming,22);
                if (action!="transfer-init" || step!="commit") Add(t,donor,incoming,23);
                Add(t,keep,true,33);
                t.Commit();
            }
            if (action=="transfer-init" || (action=="transfer-write" && step!="commit")) {
                using var seed = db.GetTransaction();
                Seed(seed);
                if (action=="transfer-init") {
                    Console.WriteLine(target);
                    continue;
                }
            }
            using var tx = db.GetTransaction();
            if (action is "transfer-write" or "transfer-change") {
                if (step=="commit" && action=="transfer-write") Seed(tx);
                else {
                    tx.SynchronizeTables(target,donor,keep);
                    if (step=="commit") {
                        Add(tx,donor,incoming,23);
                        tx.Commit();
                    }
                }
                if (step=="count") {
                    if (tx.VectorsCount(target,d)!=1 || tx.VectorsCount(donor,f)!=2)
                        throw new InvalidDataException(target);
                }
                if (step=="search") {
                    Check(tx,target,original,11);
                    Check(tx,donor,incoming,22,23);
                }
                Add(tx,keep,true,34);
                tx.RestoreTableFromTheOtherFile(target,donor,true);
                Check(tx,target,incoming,22,23);
                Check(tx,donor,original);
                Check(tx,keep,true,33,34);
                if (end!="none") {
                    Add(tx,target,incoming,44);
                    Add(tx,donor,original,55);
                }
                if (end=="rollback") tx.Rollback();
                else tx.Commit();
            }
            Check(tx,target,incoming,end=="commit" ? [22,23,44] : [22,23]);
            Check(tx,donor,original,end=="commit" ? [55] : []);
            Check(tx,keep,true,end=="rollback" ? [33] : [33,34]);
            string Rows(string name) => string.Join(",",tx.SelectForward<byte[],byte[]>(name)
                .Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value)));
            Console.WriteLine($"{target} [{Rows(target)}] [{Rows(donor)}] [{Rows(keep)}]");
        }
        return 0;
    }
}
