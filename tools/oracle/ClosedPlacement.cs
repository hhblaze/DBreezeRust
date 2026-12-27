#if DBREEZE_144
using DBreeze.Deployment;
using DBreeze.Storage;

// Only run on disposable roots provided by tools/audit_144.py.
internal static class ClosedPlacement
{
    internal static void Run(string root, string operation, string source)
    {
        bool log = operation.StartsWith("ibp-");
        string op = log ? operation[4..] : operation;
        string home = Path.Combine(root, "db");
        string alt = Path.Combine(root, "зал-ƛ-ᾀ");
        string original = Path.Combine(source, "зал-ƛ-ᾀ");
        KeyValuePair<string,string>[] rules = [new("cold",alt), new("cache","")];
        if (op.StartsWith("flat-")) {
            rules[0] = new("cold",home);
            op = op[5..];
        }
        var old = new VerifiedDiskPlacement(Path.Combine(source,"db"),
            [new("cold",original), new("cache","")]);
        if (op == "to-memory") rules[0] = new("cold","");
        if (op == "to-disk") rules[1] = new("cache",home);
        if (op == "shared") rules[0] = new("cold",original);
        var next = new VerifiedDiskPlacement(home, rules);
        using var backup = log ? new Backup(Path.Combine(root,"archive")) : null;
        if (log) backup.IncrementalBackupFileIntervalMin = 1440;
        try {
            switch (op) {
            case "create": next.CreateRegistered(); break;
            case "register":
                if (log) next.Register(backup); else next.Register();
                break;
            case "unregister":
                if (log) next.Unregister(backup); else next.Unregister();
                break;
            case "replace": case "to-memory": case "to-disk":
                if (log) next.ReplaceRegistration(old,backup); else next.ReplaceRegistration(old);
                break;
            case "copy": case "shared":
                if (log) next.RegisterCopyOf(old,backup); else next.RegisterCopyOf(old);
                break;
            case "capture":
                Console.WriteLine(Convert.ToHexString(next.CaptureClosedFileSet()));
                return;
            case "move":
                next.RegisterMovedFileSet(old, File.ReadAllBytes(Path.Combine(root,"snapshot")),backup);
                break;
            case "wrong":
                using (next.Open(home, rules.Reverse())) {}
                break;
            case "seed": case "edit": case "read": case "legacy":
                if (op == "seed") Directory.CreateDirectory(alt);
                using (var engine = op is "seed" or "legacy"
                    ? next.Open(home,rules,Configure)
                    : next.OpenRegistered(home,rules,Configure))
                using (var tx = engine.GetTransaction()) {
                    if (op == "seed") {
                        tx.SynchronizeTables("orders", "cold", "cache", "заказ𐐀");
                        tx.Insert("orders",1,71);
                        tx.Insert("cold",1,91);
                        tx.Insert("cache",1,66);
                        tx.Insert("заказ𐐀",1,new byte[150000]);
                        tx.Commit();
                    } else if (op == "edit") {
                        tx.Insert("orders",1,92);
                        tx.Commit();
                    } else {
                        if (tx.Select<int,int>("cache",1).Exists) throw new Exception("Retained MEMORY");
                        Console.WriteLine($"{tx.Select<int,int>("orders",1).Value} {tx.Select<int,int>("cold",1).Value} {tx.Select<int,byte[]>("заказ𐐀",1).Value.Length}");
                        return;
                    }
                }
                break;
            default: throw new Exception(op);
            }
            Console.WriteLine("ok");
        } catch (Exception ex) when (ex.GetBaseException() is IOException or InvalidOperationException or InvalidDataException) {
            Console.WriteLine("rejected");
        }

        void Configure(DBreeze.DBreezeConfiguration cfg) {
            if (log) cfg.Backup = backup;
        }
    }
}
#endif
