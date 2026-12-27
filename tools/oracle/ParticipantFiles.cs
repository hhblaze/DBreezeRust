#if DBREEZE_144
using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.Storage;

// The disk files come from TransactionalCommitOrderTests or the Rust probe.
internal static class ParticipantFiles
{
    internal static void Run(string path, string action)
    {
        using var config = new DBreezeConfiguration
        {
            Storage = DBreezeConfiguration.eStorage.DISK,
            DBreezeDataFolderName = path
        };
        LTrie Open(string name) => new(new StorageLayer(Path.Combine(path, name),
            new TrieSettings(), config)) { TableName = name };
        using var direct = Open("10000001");
        using var master = Open("10000002");
        bool changed = action == "changed";
        bool edit = action is "finish" or "stop";
        if (!edit && !changed && action != "initial")
            throw new ArgumentException(action);
        static void Check(LTrie table, byte key, byte expected)
        {
            var row = table.GetKey([key], true, false);
            if (!row.Exists || row.GetFullValue(true).Single() != expected)
                throw new Exception($"Invalid {table.TableName} row {key}, expected {expected}");
        }
        Check(direct, 1, (byte)(changed ? 71 : 11));
        Check(direct, 2, 22);
        Check(direct, 3, 33);
        Check(master, 10, 61);
        if (direct.Count(true) != 3 || master.Count(true) != 2)
            throw new Exception("Invalid parent counts");
        byte[] key = { 9 };
        using var child = master.GetTable(master.GetKey(key, !edit, true), ref key, 0, master, edit, !edit);
        if (child.Select<int, int>(1).Value != (changed ? 81 : 41) ||
            child.Select<int, int>(2).Value != 42 ||
            child.Select<int, int>(3).Exists != changed ||
            (changed && child.Select<int, int>(3).Value != 83))
            throw new Exception("Invalid child records");
        if (!edit) return;
        direct.Add([1], [71]);
        child.Insert(1, 81);
        child.Insert(3, 83);
        direct.ITRCommit();
        master.ITRCommit();
        direct.ITRCommit();
        master.ITRCommit();
        Check(direct, 1, 11);
        if (action == "stop") Environment.Exit(86);
        direct.ITRCommitFinished();
        master.ITRCommitFinished();
        direct.ITRCommitFinished();
        master.ITRCommitFinished();
    }
}
#endif
