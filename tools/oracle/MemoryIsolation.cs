using DBreeze;

// DBreeze.Net8 1.143.2026.1203 also tries to clean up numeric files for
// memory tables. Never let a regular probe use the process working directory.
static class MemoryIsolation
{
    static string FreshFolder()
    {
        string path = Path.Combine(AppContext.BaseDirectory, "memory", Guid.NewGuid().ToString("N"));
        if (Directory.Exists(path)) throw new IOException("Fresh directory required");
        return Directory.CreateDirectory(path).FullName;
    }

    static readonly Lazy<string> Root = new(FreshFolder);
    public static string Folder => Root.Value;

    public static DBreezeConfiguration Configuration() => new()
    {
        Storage = DBreezeConfiguration.eStorage.MEMORY,
        DBreezeDataFolderName = Folder
    };

    // Run only in a dedicated process. Both candidate paths are freshly
    // created by this probe. Never use a caller-supplied path for this test.
    public static void CheckReference()
    {
        string saved = Environment.CurrentDirectory;
#if DBREEZE_144
        // N138. The accepted reference leaves unrelated numeric files
        // alone. The upstream child creates its own private working folder.
        try
        {
            Environment.CurrentDirectory = Folder;
            TablePlacementTests.RunChild();
            Console.WriteLine("PASS " + ReferenceIdentity.Baseline + " TablePlacementTests");
        }
        finally { Environment.CurrentDirectory = saved; }
#else
        string[] names = ["10000001", "10000001.rol", "10000001.rhp"];
        void Seed(string path)
        {
            foreach (string name in names)
            {
                using var stream = new FileStream(Path.Combine(path, name), FileMode.CreateNew);
                stream.WriteByte(42);
            }
        }
        void Check(string path, bool retained)
        {
            foreach (string name in names)
            {
                var file = Path.Combine(path, name);
                if (File.Exists(file) != retained || (retained && !File.ReadAllBytes(file).SequenceEqual(new byte[] { 42 })))
                    throw new InvalidDataException("Review memory storage cleanup in the reference");
            }
        }

        try
        {
            foreach (bool named in new[] { false, true })
            {
                string cwd = FreshFolder(), other = FreshFolder();
                string target = named ? other : cwd;
                string control = named ? cwd : other;
                Environment.CurrentDirectory = cwd;
                var config = new DBreezeConfiguration { Storage = DBreezeConfiguration.eStorage.MEMORY };
                if (named) config.DBreezeDataFolderName = other;
                using var db = new DBreezeEngine(config);
                Seed(target);
                Seed(control);
                using (var tx = db.GetTransaction())
                {
                    tx.Insert("first", 1, 123);
                    tx.Commit();
                }
                Check(target, false);
                Check(control, true);
                if (db.Scheme.GetTablePathFromTableName("first") != Path.Combine(config.DBreezeDataFolderName, names[0]))
                    throw new InvalidDataException("Unexpected path of first memory table");
                Seed(target);
                db.Scheme.DeleteTable("first");
                Check(target, false);
                Check(control, true);
                Console.WriteLine($"KNOWN .NET MEMORY cleanup named={named} create=3 delete=3 control=3");
            }
        }
        finally
        {
            Environment.CurrentDirectory = saved;
        }
#endif
    }
}
