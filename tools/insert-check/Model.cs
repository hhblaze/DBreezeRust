using DBreeze;

// Reproduce the input stream in DBreeze.Net8.Tests/Program.cs,
// RandomizedOperationsMatchReferenceModel. Capture the reference outcomes
// and validate the committed contents independently against sorted keys.
internal static class Model {
    internal static void Record(string output) {
        using var db = new DBreezeEngine(new DBreezeConfiguration {Storage=DBreezeConfiguration.eStorage.MEMORY});
        var random = new Random(0x5EED);
        var saved = new SortedDictionary<string,byte[]>(StringComparer.Ordinal);
        using var trace = new StreamWriter(output) { NewLine = "\n" };
        byte[] Bytes(int length) {
            var bytes = new byte[length];
            random.NextBytes(bytes);
            return bytes;
        }
        for (int batch=0; batch<80; batch++) {
            var next = new SortedDictionary<string,byte[]>(saved,StringComparer.Ordinal);
            using (var tx = db.GetTransaction()) {
                for (int op=0; op<25; op++) {
                    byte[] key = Bytes(random.Next(0,13));
                    string hex = Convert.ToHexString(key);
                    if (random.Next(100)<65) {
                        byte[] value = Bytes(random.Next(0,129));
                        bool skip = random.Next(5)==0;
                        tx.Insert("random",key,value,out _,out bool existed,skip);
                        if (next.ContainsKey(hex)!=existed) throw new Exception("WasUpdated mismatch");
                        if (!skip || !existed) next[hex]=value;
                        trace.WriteLine($"{(skip ? 'S' : 'I')}\t{hex}\t{Convert.ToHexString(value)}\t{(existed ? 1 : 0)}");
                    } else {
                        tx.RemoveKey("random",key,out bool removed);
                        if (next.Remove(hex)!=removed) throw new Exception("WasRemoved mismatch");
                        trace.WriteLine($"D\t{hex}\t\t{(removed ? 1 : 0)}");
                    }
                }
                if (random.Next(5)==0) {
                    tx.Rollback();
                    trace.WriteLine("R");
                } else {
                    tx.Commit();
                    saved=next;
                    trace.WriteLine("C");
                }
            }
            using var read = db.GetTransaction();
            var actual = read.SelectForward<byte[],byte[]>("random").ToArray();
            if (actual.Length != saved.Count || read.Count("random")!=(ulong)saved.Count)
                throw new Exception("Count mismatch");
            int i=0;
            foreach (var pair in saved) {
                var row=actual[i++];
                if (pair.Key!=Convert.ToHexString(row.Key) || !pair.Value.AsSpan().SequenceEqual(row.Value))
                    throw new Exception("Row mismatch");
            }
        }
        Console.WriteLine($"PASS 80 model batches, final count {saved.Count}");
    }
}
