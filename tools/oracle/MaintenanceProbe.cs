using DBreeze;
using DBreeze.Exceptions;

static class MaintenanceProbe
{
#if DBREEZE_144
    public static void Run(string root)
    {
        ActiveTableTests.ProtectDestination(root);
        ActiveTableTests.ProtectSource(root);
        ActiveTableTests.ReleaseAbortedTransaction(root);
        Console.WriteLine("PASS " + ReferenceIdentity.Baseline + " busy delete, destination, source and aborted writer");
    }

    public static void Run() => Run(MemoryIsolation.Folder);
#else
    // Historical 1.143 fixture. This reference can close a live writer.
    public static void Run()
    {
        foreach (bool disk in new[] { false, true })
        foreach (bool replace in new[] { false, true })
        {
            string folder = Path.Combine(MemoryIsolation.Folder, Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(folder);
            using var db = new DBreezeEngine(new DBreezeConfiguration {
                Storage = disk ? DBreezeConfiguration.eStorage.DISK : DBreezeConfiguration.eStorage.MEMORY,
                DBreezeDataFolderName = folder
            });
            using (var seed = db.GetTransaction())
            {
                seed.SynchronizeTables("from", "to");
                seed.Insert("from", 1, 100);
                seed.Insert("to", 1, 200);
                seed.Commit();
            }
            using (var writer = db.GetTransaction())
            {
                writer.Insert("to", 2, 203);
                var operation = Task.Run(() =>
                {
                    if (replace) db.Scheme.RenameTable("from", "to");
                    else db.Scheme.DeleteTable("to");
                });
                if (!operation.Wait(TimeSpan.FromSeconds(10)))
                {
                    writer.Dispose();
                    operation.Wait(TimeSpan.FromSeconds(10));
                    throw new InvalidDataException("Review reference table maintenance waiting");
                }
                try
                {
                    writer.Commit();
                    throw new InvalidDataException("Review reference table maintenance commit");
                }
                catch (TableNotOperableException) { }
            }
            const string reason = "TransactionsCoordinator.Commit tablesForTransaction.Count = 1";
            if (db.DBisOperable || db.Disposed || db.DBisOperableReason != reason)
                throw new InvalidDataException("Review reference status after maintenance");
            foreach (bool exclusive in new[] { false, true })
            {
                try
                {
                    using var tx = exclusive ? db.GetTransaction(eTransactionTablesLockTypes.EXCLUSIVE, "to") : db.GetTransaction();
                    throw new InvalidDataException("Review reference transaction after maintenance");
                }
                catch (DBreezeException e) when (e.Message.EndsWith(reason, StringComparison.Ordinal)
                    && e.InnerException?.GetType() == typeof(Exception)) { }
            }
            Console.WriteLine($"KNOWN .NET maintenance disk={disk} replace={replace} TableNotOperableException, engine unavailable");
        }
    }
#endif
}
