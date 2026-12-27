using DBreeze;
using DBreeze.Transactions;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

// V2-003. Sequential public calls, a single application thread and a new database.
// Only the library schedules parallel insert workers.
internal static class VectorOwnership
{
    internal static int Run(string action, string path, int count)
    {
        if (ReferenceIdentity.Baseline is not ("1.148" or "1.149") || action is not ("write" or "read") ||
            (action == "write") == Directory.Exists(path) || count < 1)
            throw new ArgumentException("Expected DBreeze 1.148 or 1.149 and a fresh output or existing input");
        using var db = new DBreezeEngine(path);
        foreach (var precision in new[] {"f32", "f64"})
        foreach (var mode in new[] {"one", "direct", "split", "same"})
        for (int i = 0; i < count; i++) {
            var name = $"{precision}-{mode}-{i}";
            int workers = mode == "one" ? 1 : 2;
            var f = new F { BucketSize = 32, QuantityOfLogicalProcessorToCompute = workers };
            var d = new D { BucketSize = 32, QuantityOfLogicalProcessorToCompute = workers };
            void Search(Transaction tx) {
                var id = precision == "f32"
                    ? tx.VectorsSearchSimilar(name,new float[] {3,4},1,f,true).Single().Item1
                    : tx.VectorsSearchSimilar(name,new double[] {3,4},1,d,true).Single().Item1;
                if (id != 1) throw new InvalidDataException(name);
            }
            if (action == "write") {
                using (var seed = db.GetTransaction()) {
                    if (precision == "f32") seed.VectorsInsert(name, new List<(long,float[])> { (1,[3,4]) }, f);
                    else seed.VectorsInsert(name, new List<(long,double[])> { (1,[3,4]) }, d);
                    seed.Commit();
                }
                if (mode == "split") {
                    using var reader = db.GetTransaction();
                    Search(reader);
                }
                using var writer = db.GetTransaction();
                if (mode is "same" or "one") Search(writer);
                if (precision == "f32") writer.VectorsInsert(name, new List<(long,float[])> { (2,[4,3]), (3,[0,-2]) }, f);
                else writer.VectorsInsert(name, new List<(long,double[])> { (2,[4,3]), (3,[0,-2]) }, d);
                writer.Commit();
                continue;
            }

            using var tx = db.GetTransaction();
            var raw = tx.SelectForward<byte[],byte[]>(name).Where(r => r.Key[0] == 4)
                .Select(r => Convert.ToHexString(r.Key) + "=" + Convert.ToHexString(r.Value)).ToArray();
            if (raw.Length != 3) throw new InvalidDataException("missing index " + name);
            string result;
            try {
                var ids = precision == "f32" ? tx.VectorsGetAll(name, f, false).Select(e => e.Item1).ToArray()
                                            : tx.VectorsGetAll(name, d, false).Select(e => e.Item1).ToArray();
                if (!ids.SequenceEqual(new long[] {1,2,3})) throw new InvalidDataException("unexpected IDs " + name);
                result = "valid";
            } catch (InvalidDataException ex) when (ex.Message.Contains("owned by")) {
                result = "alias";
            }
            Console.WriteLine($"{name} {result} {string.Join(" ", raw)}");
        }
        return 0;
    }
}
