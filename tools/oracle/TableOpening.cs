#if DBREEZE_144
using DBreeze;

internal static class TableOpening
{
    internal static void Run(string root, string operation)
    {
        if (operation == "seed-empty") {
            using var seed = new DBreezeEngine(root);
            using var tx = seed.GetTransaction();
            tx.SynchronizeTables("items", "donor");
            tx.Insert("items", 7, 71);
            tx.Insert("donor", 9, 99);
            tx.Commit();
            tx.RemoveKey("donor", 9);
            tx.Commit();
            Console.WriteLine(Path.GetFileName(seed.Scheme.GetTablePathFromTableName("items")) + " " +
                Path.GetFileName(seed.Scheme.GetTablePathFromTableName("donor")));
            return;
        }
        if (operation == "seed") {
            using var seed = new DBreezeEngine(root);
            using var writer = seed.GetTransaction();
            writer.Insert("items", 7, 71);
            writer.Commit();
            Console.WriteLine(Path.GetFileName(seed.Scheme.GetTablePathFromTableName("items")));
            return;
        }

        foreach (var dir in Directory.GetDirectories(root).Order(StringComparer.Ordinal)) {
            using var db = new DBreezeEngine(dir);
            using var tx = db.GetTransaction();
            string name = Path.GetFileName(dir);
            string number = Path.GetFileName(db.Scheme.GetTablePathFromTableName("items"));
            if (string.IsNullOrEmpty(number)) throw new Exception("Missing registration.");
            if (operation == "replace") {
                tx.SynchronizeTables("items", "donor");
                bool missing = false;
                try { tx.RestoreTableFromTheOtherFile("items", "donor", true); }
                catch (FileNotFoundException) { missing = true; }
                tx.Rollback();
                if (missing) {
                    if ((name == "absent") == db.Scheme.IfUserTableExists("donor"))
                        throw new Exception("Donor registration changed.");
                    Console.Write("missing ");
                } else {
                    if (tx.Count("items") != 0 || tx.Select<int,int>("items",7).Exists)
                        throw new Exception("Old rows remained after an empty replacement.");
                    tx.Insert("items", 8, 82);
                    tx.Commit();
                    Console.Write("replaced ");
                }
            }
            if (operation == "append") {
                tx.Insert("items", 8, 82);
                tx.Commit();
            }
            ulong count;
            try { count = tx.Count("items"); }
            catch (Exception ex) when (operation == "open" &&
                (ex is DBreeze.Exceptions.DBreezeException || ex is IOException || ex is InvalidDataException)) {
                Console.WriteLine($"{name} {number} rejected");
                continue;
            }
            string Read(int key) {
                var row = tx.Select<int,int>("items", key);
                return row.Exists ? row.Value.ToString() : "-";
            }
            Console.WriteLine($"{name} {number} {count} {Read(7)} {Read(8)}");
        }
    }
}
#endif
