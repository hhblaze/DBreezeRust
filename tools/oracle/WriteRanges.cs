#if DBREEZE_144
using DBreeze;
using DBreeze.Storage;
using System.Diagnostics;

static class WriteRanges {
    static long Nanoseconds(long tick) =>
        (long)((Stopwatch.GetTimestamp() - tick) * (1e9 / Stopwatch.Frequency));

    public static void Run(string root, string mode) {
        for (int pass = 0; pass <= 5; pass++) {
            var path = Directory.CreateDirectory(Path.Combine(root,pass.ToString())).FullName;
            using var config = new DBreezeConfiguration {
                DBreezeDataFolderName = path,
                Storage = mode.StartsWith("disk") ? DBreezeConfiguration.eStorage.DISK : DBreezeConfiguration.eStorage.MEMORY
            };
            var store = new StorageLayer(Path.Combine(path,"10000001"),new TrieSettings(),config);
            try { Sample(store,mode.EndsWith("one"),pass); }
            finally { store.Table_Dispose(); }
        }
    }

    static void Check(StorageLayer store, byte[] draft, byte[] original) {
        if (!store.Table_Read(false,64,draft.Length).SequenceEqual(draft) ||
            !store.Table_Read(true,64,original.Length).SequenceEqual(original))
            throw new InvalidDataException("Incorrect storage view");
    }

    static void Sample(StorageLayer store, bool repeated, int pass) {
        byte[] current = new byte[4096];
        store.Table_WriteToTheEnd(current);
        store.Commit();
        int Offset(int i) => repeated ? 0 : i * 197 % 501 * 5;
        for (int turn = 0; turn < 16; turn++) {
            byte[] edit = [(byte)(turn+1),41,52];
            byte[] next = current.ToArray();
            for (int i = 0; i < 501; i++) edit.CopyTo(next, Offset(i));
            long before = GC.GetAllocatedBytesForCurrentThread();
            long start = Stopwatch.GetTimestamp();
            for (int i = 0; i < 500; i++) store.Table_WriteByOffset(64+Offset(i),edit);
            long staged = Nanoseconds(start);
            start = Stopwatch.GetTimestamp();
            store.Table_WriteByOffset(64+Offset(500),edit);
            long flushed = Nanoseconds(start);
            start = Stopwatch.GetTimestamp();
            store.TransactionalCommit();
            long prepared = Nanoseconds(start);
            long used = GC.GetAllocatedBytesForCurrentThread()-before;
            Check(store,next,current);
            before = GC.GetAllocatedBytesForCurrentThread();
            start = Stopwatch.GetTimestamp();
            if (turn%2 == 0) store.TransactionalRollback();
            else store.TransactionalCommitIsFinished();
            long finish = Nanoseconds(start);
            used += GC.GetAllocatedBytesForCurrentThread()-before;
            if (turn%2 != 0) current = next;
            Check(store,current,current);
            long sum = current.Sum(b => (long)b);
            Console.WriteLine($"{pass},{turn},{staged},{flushed},{prepared},{finish},{used},{sum}");
        }
    }
}
#endif
