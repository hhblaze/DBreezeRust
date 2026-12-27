using DBreeze;

// Addresses are persisted by the producer. Never derive them from the reader's index.
internal static class StoredLinks
{
    static readonly int[] Widths = [0, 1, 104, 105, 4096, 65535];
    static readonly int[] Lengths = [-1, 0, 1, 104, 8193, 65537];
    static readonly byte[] Parent = [254], Old = [255], Appended = [253];

    static byte[] Key(int id) => Enumerable.Repeat((byte)(id + 1), Widths[id % 6]).ToArray();
    static byte[] Value(int id) => Lengths[id % 6] < 0 ? null
        : Enumerable.Repeat((byte)(id + 32), Lengths[id % 6]).ToArray();

    public static int Run(string action, string path)
    {
        if (ReferenceIdentity.Baseline is not ("1.148" or "1.149") || Directory.Exists(path) == (action == "create"))
            throw new InvalidOperationException($"Unexpected database or reference for {action}");
        using var db = new DBreezeEngine(path);
        using var tx = db.GetTransaction();
        if (action == "create") {
            tx.SynchronizeTables("t", "donor", "addresses");
            tx.Insert("t", Old, Old);
            var links = new byte[12][];
            for (int id = 0; id < 6; id++)
                tx.Insert("donor", Key(id), Value(id), out links[id]);
            using (var child = tx.InsertTable("donor", Parent, 3)) {
                for (int id = 6; id < 12; id++)
                    child.Insert(Key(id), Value(id), out links[id]);
            }
            for (int id = 0; id < 12; id++)
                tx.Insert("addresses", id, links[id]);
            tx.Commit();
            var donor = db.Scheme.GetTablePathFromTableName("donor");
            File.WriteAllText(path + ".donor", Path.GetFileName(donor));
        } else if (action is "commit" or "rollback" or "file-commit" or "file-rollback") {
            bool internalTable = !action.StartsWith("file-", StringComparison.Ordinal);
            tx.SynchronizeTables("t", "donor");
            tx.RestoreTableFromTheOtherFile("t", internalTable ? "donor" : Path.GetFullPath(path + ".source"), internalTable);
            tx.Insert("t", Appended, Appended);
            if (action is "commit" or "file-commit") tx.Commit();
            else tx.Rollback();
        } else {
            bool before = action == "verify-base";
            if (!before && action is not ("verify-commit" or "verify-rollback"))
                throw new ArgumentException(action);
            string name = before ? "donor" : "t";
            var old = tx.Select<byte[],byte[]>("t", Old);
            var extra = tx.Select<byte[],byte[]>("t", Appended);
            if (old.Exists != before || (old.Exists && !old.Value.SequenceEqual(Old)) ||
                extra.Exists != (action == "verify-commit") || (extra.Exists && !extra.Value.SequenceEqual(Appended)) ||
                tx.Count(name) != (extra.Exists ? 8UL : 7UL) || tx.Count("addresses") != 12)
                throw new InvalidDataException($"Unexpected table after {action}");
            using var child = tx.SelectTable(name, Parent, 3);
            if (child.Count() != 6) throw new InvalidDataException("Missing nested rows");
            foreach (bool lazy in new[]{false,true}) {
                tx.ValuesLazyLoadingIsOn = child.ValuesLazyLoadingIsOn = lazy;
                for (int id = 0; id < 12; id++) {
                    var addr = tx.Select<int,byte[]>("addresses", id).Value;
                    if (addr.Length != 8 || addr.Take(3).Any(b => b != 0))
                        throw new InvalidDataException($"Invalid stored link {id}");
                    var key = Key(id);
                    var value = Value(id);
                    var indexed = id < 6 ? tx.Select<byte[],byte[]>(name, key) : child.Select<byte[],byte[]>(key);
                    if (!indexed.Exists || !indexed.LinkToValue.SequenceEqual(addr))
                        throw new InvalidDataException($"Moved row {id}");
                    foreach (byte[] input in new byte[][] {
                        addr.ToArray(), addr[3..], addr.SkipWhile(b => b == 0).ToArray(), [0,0,0,..addr]
                    }) {
                        var hit = id < 6 ? tx.SelectDirect<byte[],byte[]>(name, input) : child.SelectDirect<byte[],byte[]>(input);
                        Array.Clear(input);
                        if (!hit.Exists || !hit.LinkToValue.SequenceEqual(addr) || !hit.Key.SequenceEqual(key) ||
                            (value == null ? hit.Value != null : hit.Value == null || !value.SequenceEqual(hit.Value)))
                            throw new InvalidDataException($"Incorrect direct row {action}/{lazy}/{id}");
                    }
                }
            }
        }
        Console.WriteLine($"PASS .NET stored links {action}");
        return 0;
    }
}
