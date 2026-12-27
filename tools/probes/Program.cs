using DBreeze.Net8.Benchmarks;
using DBreeze;

var assembly=typeof(DBreezeEngine).Assembly;
var identity=ReferenceIdentity.Check(assembly);
if (args is ["--reference"]) {
    Console.WriteLine($"{identity.version} {identity.sha} {(identity.hooks ? "hooks" : "release")}");
    return 0;
}

if (args is ["--wabi-queue", var mode, var operation, var timing, var encryption, var home])
    return QueuedTables.Run(mode, operation, timing, encryption, home);

if (args is ["--restore-guard", var phase, var guardDirectory])
    return RestoreGuard.Run(phase, guardDirectory);

if (args is ["--vector-transfer", var transferAction, var transferDirectory])
    return VectorTransfer.Run(transferAction, transferDirectory);

if (args is ["--vector-ownership", var step, var location, var repetitions])
    return VectorOwnership.Run(step, location, int.Parse(repetitions));

if (args is ["--links-compat", var action, "--database", var folder, "--output", _])
    return StoredLinks.Run(action, folder);

if (args is ["--verify-recovered", var database]) {
    var configuration = new DBreezeConfiguration { DBreezeDataFolderName = database };
    configuration.AlternativeTablesLocations["journal-b"] = Path.Combine(database, "alternative");
    using var engine = new DBreezeEngine(configuration);
    using var tx = engine.GetTransaction();
    if (tx.Select<int, string>("journal-a", 1).Value != "a" ||
        tx.Select<int, string>("journal-b", 2).Value != "b")
        throw new InvalidDataException("Incorrect values after recovery");
    return 0;
}

if (args is ["--check-journal" or "--check-routed-journal", var path]) {
    // Read through the original probe's table reader before either engine recovers the database.
    var method = typeof(DiskCompatibilityProbe).GetMethod("ReadJournalPayloads",
        System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static)
        ?? throw new MissingMethodException("ReadJournalPayloads");
    var configuration = new DBreezeConfiguration { DBreezeDataFolderName = path };
    var rows = (byte[][])method.Invoke(null, new object[] { path, configuration });
    string attributes = "";
    if (args[0] == "--check-routed-journal") {
        string token = Path.Combine("alternative", "10000002");
        if (OperatingSystem.IsWindows()) token = token.ToUpperInvariant();
        var digest = System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(token));
        attributes = $" dbreezeStores=\"DD\" dbreezeFiles=\"10000001 ~{Convert.ToBase64String(digest)}\"";
    }
    string expected = $"<ArrayOfString{attributes}>\n<string>journal-a</string>\n<string>journal-b</string>\n</ArrayOfString>";
    if (rows.Length != 1 || !rows[0].SequenceEqual(System.Text.Encoding.UTF8.GetBytes(expected)))
        throw new InvalidDataException("Unexpected journal marker");
    Console.WriteLine($"PASS canonical journal payload {rows[0].Length} bytes");
    return 0;
}

return args.FirstOrDefault() switch {
    "--disk-compat"=>DiskCompatibilityProbe.Run(args),
    "--liana-compat"=>LianaTrieCompatibilityProbe.Run(args),
    "--nested-lifecycle-compat"=>NestedTableLifecycleCompatibilityProbe.Run(args),
    _=>throw new ArgumentException("Expected a compatibility probe option")
};
