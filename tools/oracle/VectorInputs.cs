#if DBREEZE_144
using DBreeze;
using DBreeze.Transactions;
using System.Numerics;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static partial class VectorMembers {
    static void CheckInputs(DBreezeEngine db, string action) {
        foreach (int workers in new[] { 1, 3 }) {
            foreach (int mode in new[] { 0, 1, 2 }) {
                var f = Codec(mode, size:32);
                f.QuantityOfLogicalProcessorToCompute = workers;
                Inputs<float>(db, action, $"inputF{mode}w{workers}", f,
                    (tx, name, rows) => tx.VectorsInsert(name, rows, f),
                    (tx, name, q, k, live) => tx.VectorsSearchSimilar(name, q, k, f, live));
            }
            var d = new D { QuantityOfLogicalProcessorToCompute = workers, BucketSize = 32 };
            Inputs<double>(db, action, $"inputDw{workers}", d,
                (tx, name, rows) => tx.VectorsInsert(name, rows, d),
                (tx, name, q, k, live) => tx.VectorsSearchSimilar(name, q, k, d, live));
        }
    }

    static void Inputs<T>(DBreezeEngine db, string action, string name,
        Transaction.VectorTableParameters<T[]> p,
        Action<Transaction,string,List<(long,T[])>> insert,
        Func<Transaction,string,T[],int,bool,IEnumerable<(long id,T distance)>> search)
        where T: unmanaged, IFloatingPointIeee754<T>, IMinMaxValue<T> {
        using var tx = db.GetTransaction();
        const long id = uint.MaxValue;
        T[] Point(params int[] components) => components.Select(x => T.CreateChecked(x)).ToArray();
        void Add(List<(long,T[])> items) {
            var before = Entries(items);
            insert(tx, name, items);
            if (before != Entries(items)) throw new Exception("Input changed");
        }
        string Hits(T[] q, int k, bool live = true) {
            var before = Hex(q);
            string result;
            try {
                result = string.Join(",", search(tx,name,q,k,live)
                    .Select(r => $"{r.id}/{Hex(new[] {r.distance})}"));
            } catch (AggregateException ex) {
                // A width mismatch can be detected by several workers at once.
                result = ex.Flatten().InnerExceptions.Select(e => e.GetType().Name).Distinct().Single();
            } catch (ArgumentException ex) {
                result = ex.GetType().Name;
            }
            if (before != Hex(q)) throw new Exception("Query changed");
            return result;
        }
        void Report(string step) {
            var live = tx.VectorsCount(name,p);
            var deleted = tx.VectorsCount(name,p,true);
            var data = Entries(tx.VectorsGetAll(name,p,false));
            var hits = Hits(Point(3,4), 10);
            var all = Hits(Point(3,4), 10, false);
            var first = Hits(Point(3,4), 1);
            Console.WriteLine($"{name} {step} {live}/{deleted} [{data}] [{hits}] [{all}] [{first}]");
        }
        void StoredGraph() {
            // Concurrent workers may claim different buckets on identical inputs.
            bool physical = p.QuantityOfLogicalProcessorToCompute == 1 || action == "input-physical";
            var rows = tx.SelectForward<byte[],byte[]>(name).ToList();
            var raw = rows.Where(r => r.Key[0] != 5 && (physical || r.Key[0] >= 4))
                .Select(r => Convert.ToHexString(r.Key) +
                    (physical || r.Key[0] != 4 ? "/" + Convert.ToHexString(r.Value) : ""));
            Console.WriteLine($"{name} graph {rows.Count(r => r.Key[0] == 2)} {string.Join(",", raw)}");
        }
        if (action == "input-physical") StoredGraph();
        else if (action == "input-seed") {
            Add([(id, Point(5, 6)), (long.MinValue, Point(3,1)), (id, Point(3,4)),
                 (long.MaxValue, Point(-3,4)), (long.MinValue, Point(4,-3))]);
            tx.Commit();
            tx.Commit();
            Report("seed");
            StoredGraph();
        } else if (action == "input-edit") {
            Report("initial");
            tx.VectorsRemove(name, [id], p);
            Report("deleted");
            tx.Rollback();
            Report("restored");
            Add([(id, Point(4,3)), (0, Point(0,-2))]);
            Report("draft");
            tx.Rollback();
            Report("retry");
            var failures = new List<string>();
            var batch = Enumerable.Range(1,1000).Select(i => ((long)i,Point(3,4))).ToList();
            foreach (var bad in new T[][] { null, [], Point(1), Point(1,2,3),
                                           [T.NaN, T.One], [T.PositiveInfinity,T.One] }) {
                batch.Add((id,bad));
                batch.Add((id,Point(4,3)));
                var before = Entries(batch);
                failures.Add(Try(() => { insert(tx,name,batch); return "accepted"; }));
                if (before != Entries(batch)) throw new Exception("Invalid input changed");
                batch.RemoveRange(1000,2);
                failures.Add(Hits(bad, 2));
            }
            failures.Add(Try(() => { Add([(id,Point(1))]); return "accepted"; }));
            Console.WriteLine($"{name} invalid {string.Join(",", failures)}");
            Report("valid");
            Add([(id,Point(1,2)), (id,Point(-4,-3))]);
            Add([(0,[T.MaxValue,-T.MaxValue])]);
            tx.Commit();
            tx.Commit();
            Report("updated");
            StoredGraph();
            // The replacement rewires neighbors after removing two other IDs.
            tx.VectorsRemove(name, [0, long.MaxValue], p);
            Add([(long.MinValue,Point(-1,4))]);
            tx.Commit();
            Add([(13,Point(1,0))]);
            tx.Commit();
            tx.Commit();
            Report("rewired");
            StoredGraph();
        } else if (action == "input-read") {
            Report("reopened");
            StoredGraph();
            Console.WriteLine($"{name} overflow {Hits([T.MaxValue,-T.MaxValue], 4)}");
        } else throw new ArgumentException(action);
    }
}
#endif
