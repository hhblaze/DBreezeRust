#if DBREEZE_144
using DBreeze;
using DBreeze.Transactions;
using System.Numerics;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static class NeighborProbe {
    public static void Run(string action, string path) {
        using var db = new DBreezeEngine(path);
        foreach (int heuristic in new[] {0, 1})
        foreach (string kind in new[] {"cluster", "equal", "first", "later"}) {
            int size = kind == "later" ? 1 : 1000;
            var f = new F { QuantityOfLogicalProcessorToCompute = 1, BucketSize = size,
                NeighbourSelection = (F.eNeighbourSelectionHeuristic)heuristic };
            var d = new D { QuantityOfLogicalProcessorToCompute = 1, BucketSize = size,
                NeighbourSelection = (D.eNeighbourSelectionHeuristic)heuristic };
            Graph<float>(db, action, $"{kind}{heuristic}F", kind == "cluster" ? 2 : 7, kind, f,
                (tx, name, rows) => tx.VectorsInsert(name, rows, f),
                (tx, name, q) => tx.VectorsSearchSimilar(name, q, 10, f, true));
            Graph<double>(db, action, $"{kind}{heuristic}D", kind == "cluster" ? 2 : 3, kind, d,
                (tx, name, rows) => tx.VectorsInsert(name, rows, d),
                (tx, name, q) => tx.VectorsSearchSimilar(name, q, 10, d, true));
        }
    }

    static void Graph<T>(DBreezeEngine db, string action, string name, int width, string kind,
        Transaction.VectorTableParameters<T[]> p,
        Action<Transaction,string,List<(long,T[])>> insert,
        Func<Transaction,string,T[],IEnumerable<(long id,T distance)>> search)
        where T: unmanaged, IFloatingPointIeee754<T> {
        T[] Axis() {
            var a = new T[width];
            a[0] = T.One;
            return a;
        }
        T[] Point(int i) {
            uint state = (uint)i + 11;
            return Enumerable.Range(0,width).Select(_ => {
                state = unchecked(state * 1664525u + 1013904223);
                return T.CreateChecked((int)(state >> 16) - 32768);
            }).ToArray();
        }
        using var tx = db.GetTransaction();
        long count = tx.VectorsCount(name,p);
        if (action == "seed") {
            if (count != 0) throw new Exception(name);
            if (kind == "later") insert(tx,name,[(-150,Axis())]);
            var rows = new List<(long,T[])>();
            if (kind == "cluster") {
                for (int i=1; i<=31; i++) rows.Add((i,[T.One,T.CreateChecked(i * .01f)]));
                rows.Add((32,[T.Zero,-T.One]));
            } else if (kind == "equal") {
                for (int i=0; i<72; i++) rows.Add((i,Axis()));
            } else {
                for (int i=0; i<257; i++) rows.Add((i-10,Point(i)));
            }
            insert(tx,name,rows);
            tx.Commit();
        } else if (action == "append") {
            if (count < 32) throw new Exception(name);
            if (kind == "cluster") insert(tx,name,[(33,Axis())]);
            else insert(tx,name,Enumerable.Range(301,8).Select(i=>((long)i,Point(i))).ToList());
            tx.Commit();
        } else if (action != "read") throw new ArgumentException(action);
        foreach (var r in tx.SelectForward<byte[],byte[]>(name)) {
            if (r.Key[0] > 4) break;
            Console.WriteLine($"{name} {Convert.ToHexString(r.Key)}/{Convert.ToHexString(r.Value)}");
        }
        foreach (var q in new[] {Axis(), Point(33), Point(193)}) {
            var hits = search(tx,name,q).Select(r =>
                $"{r.id}/{BitConverter.DoubleToUInt64Bits(double.CreateChecked(r.distance)):X16}");
            Console.WriteLine($"{name} hits {string.Join(",",hits)}");
        }
    }
}
#endif
