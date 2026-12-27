using DBreeze;

// Same controlled interleaving as reserve_before_select_for_atomic_read_modify_write.
internal static class Counter {
    internal static void Check(string root) {
        foreach (bool disk in new[] {false,true}) {
            using var db = disk ? new DBreezeEngine(root)
                : new DBreezeEngine(new DBreezeConfiguration {Storage=DBreezeConfiguration.eStorage.MEMORY});
            foreach (bool reserve in new[] {false,true}) {
                string name = reserve ? "reserved" : "plain";
                using (var seed = db.GetTransaction()) {
                    seed.Insert(name,0L,0);
                    seed.Commit();
                }
                using var start = new Barrier(2);
                void Meet() {
                    if (!start.SignalAndWait(TimeSpan.FromSeconds(15))) throw new TimeoutException();
                }
                int Update() {
                    using var tx = db.GetTransaction();
                    Meet();
                    if (reserve) tx.SynchronizeTables(name);
                    int n = tx.Select<long,int>(name,0L).Value;
                    if (!reserve) Meet();
                    tx.Insert(name,0L,n+1,out _,out bool updated);
                    if (!updated) throw new Exception("Expected existing key");
                    tx.Commit();
                    return n;
                }
                var jobs = Enumerable.Range(0,2).Select(_ => Task.Factory.StartNew(Update,
                    CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default)).ToArray();
                if (!Task.WaitAll(jobs,TimeSpan.FromSeconds(30))) throw new TimeoutException();
                using var read = db.GetTransaction();
                int value = read.Select<long,int>(name,0L).Value;
                int[] seen = jobs.Select(j => j.Result).Order().ToArray();
                Console.WriteLine($"counter disk={disk} reserve={reserve} read={seen[0]},{seen[1]} value={value}");
                if (seen[0]!=0 || seen[1]!=(reserve ? 1:0) || value!=(reserve ? 2:1))
                    throw new Exception("Unexpected counter result");
            }
        }
    }
}
