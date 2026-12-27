#if DBREEZE_144
using DBreeze;
using DBreeze.HNSW;
using DBreeze.Transactions;
using DBreeze.Utils;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static partial class VectorMembers {
    private static F Codec(int mode, int bits = 6, int size = 1) => new() {
        QuantityOfLogicalProcessorToCompute = 1,
        BucketSize = size,
        TurboQuant = new TurboQuantParams { Mode = (eTurboQuantMode)mode, BitWidth = bits, RandomSeed = -14 }
    };

    static void CheckSettings(DBreezeEngine db) {
        foreach (bool bind in new[] { false, true })
        foreach (int size in new[] { -1, 0, 1 })
        foreach (int mode in new[] { -1, 0, 1, 2, 3 })
        foreach (int bits in new[] { -1, 0, 1, 8, 9, 10 }) {
            using var tx = db.GetTransaction();
            var table = $"test{Bit(bind)}_{size}_{mode}_{bits}";
            var p = Codec(mode, bits, size);
            if (bind) tx.VectorsCount(table, p);
            float[] point = [3, 4];
            var status = Try(() => {
                tx.VectorsInsert(table, [(1, point)], bind ? Codec(0) : p);
                return "ok";
            });
            var draft = Stored(tx, table);
            if (status == "ok") tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"settings {Bit(bind)} {size} {mode} {bits} {status} {Hex(point)} {draft} {Stored(tx,table)}");
        }
    }

    static void CheckSources(DBreezeEngine db, string action) {
        float[] Point(int axis) {
            var v = new float[8];
            v[axis] = 1;
            return v;
        }
        void Write(int mode, int axis, bool undo = false) {
            using var tx = db.GetTransaction();
            var p = Codec(mode, size:32);
            tx.VectorsInsert("history", [(7, Point(axis))], p);
            var draft = Stored(tx, "history");
            if (undo) tx.Rollback();
            else tx.Commit();
            Console.WriteLine($"write {mode} {axis} {draft} {Stored(tx,"history")}");
        }
        void Read(string step) {
            for (int mode = -1; mode < 3; mode++) {
                using var tx = db.GetTransaction();
                F p = mode == -1 ? null : Codec(mode);
                var value = tx.VectorsGetByExternalId("history", [7], p, false).Single().Item2;
                var all = tx.VectorsGetAll("history", p, false).Single().Item2;
                if (Hex(value) != Hex(all)) throw new Exception("inconsistent readers");
                Console.WriteLine($"read {step} {mode} {Hex(value)} {Stored(tx,"history")}");
            }
        }
        void Sparse() {
            using var tx = db.GetTransaction();
            var ids = tx.VectorsGetAll("legacy", Codec(0)).Select(x=>x.Item1).ToArray();
            Console.WriteLine($"sparse {string.Join(",",ids)} {Stored(tx,"legacy")}");
        }
        if (action == "source-seed") {
            Write(0,0);
            using var tx = db.GetTransaction();
            tx.SynchronizeTables("legacy","local","double");
            tx.VectorsInsert("local", [(1, Point(0))], Codec(1));
            tx.VectorsInsert("double", [(1, [1,0])], new D { QuantityOfLogicalProcessorToCompute=1 });
            tx.VectorsInsert("legacy", [(1, Point(0))], Codec(0));
            tx.Commit();
            var bucket = tx.Select<byte[],byte[]>("legacy", 3.ToIndex(0)).Value;
            var node = tx.Select<byte[],byte[]>("legacy", 2.ToIndex(0,0)).Value;
            bucket[0] = 2;
            tx.RemoveKey("legacy",3.ToIndex(0));
            tx.RemoveKey("legacy",2.ToIndex(0,0));
            tx.Insert("legacy",3.ToIndex(1),bucket);
            tx.Insert("legacy",2.ToIndex(1,0),node);
            tx.Insert("legacy",4.ToIndex(1L),2.ToIndex(1,0)[1..]);
            tx.Commit();
        } else if (action == "source-edit") {
            Sparse();
            Read("original");
            Write(1,1);
            Read("mse");
            Write(2,2);
            Read("product");
            Write(0,3,true);
            Read("rollback");
            using (var del = db.GetTransaction()) {
                del.VectorsRemove("history",[7],Codec(0));
                del.Commit();
            }
            Read("deleted");
            Write(0,3);
            Read("replaced");
            Write(2,4);
            using var tx = db.GetTransaction();
            tx.SynchronizeTables("legacy","local","double");
            foreach (int i in new[]{2,3}) tx.VectorsInsert("legacy", [(i,Point(i))], Codec(0));
            var loader = Codec(0);
            loader.TurboQuant = null;
            loader.GetItem = id => Point(1);
            tx.VectorsInsert("local",[(1,Point(1))],loader);
            tx.VectorsInsert("double",[(1,[0,1])],new D { GetItem=id=>[0,1], QuantityOfLogicalProcessorToCompute=1 });
            tx.Commit();
        } else if (action == "source-read") {
            Sparse();
            Read("reopened");
            using var tx = db.GetTransaction();
            var f = tx.VectorsGetAll<float[]>("local").Single().Item2;
            var d = tx.VectorsGetAll<double[]>("double").Single().Item2;
            Console.WriteLine($"external {Hex(f)} {Hex(d)} {Stored(tx,"local")} {Stored(tx,"double")}");
        } else throw new ArgumentException(action);
    }
}
#endif
