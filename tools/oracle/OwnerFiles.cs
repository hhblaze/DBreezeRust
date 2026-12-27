#if DBREEZE_144
using DBreeze;
using DBreeze.Exceptions;
using DBreeze.Transactions;

internal static class OwnerFiles
{
    static void Write(Transaction tx, string table, int id)
    {
        tx.Insert(table, id, 11 * id);
        tx.InsertTable<byte>(table, 3, 0).Insert(id, 101 * id);
        tx.Insert("tail", id, -id);
    }

    static void Reject(Action action)
    {
        try { action(); }
        catch (DBreezeException) { return; }
        throw new Exception("Stale or conflicting operation succeeded");
    }

    internal static void Run(string path, string phase)
    {
        using var db = new DBreezeEngine(new DBreezeConfiguration {
            Storage = DBreezeConfiguration.eStorage.DISK,
            DBreezeDataFolderName = path,
            NotifyAhead_WhenWriteTablePossibleDeadlock = true
        });
        if (phase == "seed")
        {
            using var seed = db.GetTransaction();
            seed.SynchronizeTables("hand*", "tail");
            Write(seed, "handoff", 1);
            seed.Commit();
            Write(seed, "handoff", 4);
            return;
        }

        bool changed = phase == "changed";
        string name = changed ? "saved" : "handoff";
        using (var read = db.GetTransaction())
        {
            int rows = changed ? 2 : 1;
            if (db.Scheme.IfUserTableExists(changed ? "handoff" : "saved") ||
                db.Scheme.IfUserTableExists("unreserved") || read.Count(name) != (ulong)rows + 1 ||
                read.Count("tail") != (ulong)rows)
                throw new Exception("Unexpected schema or counts");
            using var child = read.SelectTable<byte>(name, 3, 0);
            for (int id = 1; id <= rows; ++id)
                if (read.Select<int, int>(name, id).Value != 11 * id ||
                    child.Select<int, int>(id).Value != 101 * id ||
                    read.Select<int, int>("tail", id).Value != -id)
                    throw new Exception("A committed value is missing");
            if (child.Select<int, int>(4).Exists || child.Select<int, int>(2).Exists != changed)
                throw new Exception("Unexpected child rows");
        }
        if (phase is "initial" or "changed") return;
        if (phase != "edit") throw new ArgumentException(phase);

        using var old = db.GetTransaction();
        old.SynchronizeTables("handoff", "tail");
        Write(old, "handoff", 4);
        Reject(() => old.Insert("unreserved", 1, 1));
        db.Scheme.RenameTable("handoff", "saved");
        using var next = db.GetTransaction();
        next.SynchronizeTables("saved", "tail");
        Write(next, "saved", 2);
        Reject(old.Commit);
        Reject(old.Rollback);
        old.Dispose();
        Reject(() => db.Scheme.DeleteTable("saved"));
        Reject(() => db.Scheme.RenameTable("tail", "saved"));
        next.Commit();
    }
}
#endif
