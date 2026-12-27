using DBreeze;
using DBreeze.Net8.Benchmarks;
using Microsoft.Data.Sqlite;
using System.Runtime.InteropServices;
using System.Security.Cryptography;

var (_, version, sha, _) = ReferenceIdentity.Check(typeof(DBreezeEngine).Assembly);
var sqlite = Path.GetFullPath(args[2]);
if (Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(sqlite))) !=
    "1F6993A4EB45403B6BF7145A1F08193634AEA21B69B84EE8CE5CE2861E7AC94D")
    throw new InvalidDataException("SQLite DLL SHA-256");
var handle = NativeLibrary.Load(sqlite);
NativeLibrary.SetDllImportResolver(typeof(SQLitePCL.SQLite3Provider_e_sqlite3).Assembly,
    (name, _, _) => name == "e_sqlite3" ? handle : IntPtr.Zero);
SQLitePCL.raw.SetProvider(new SQLitePCL.SQLite3Provider_e_sqlite3());
using (var con = new SqliteConnection("Data Source=:memory:")) {
    con.Open();
    if (con.ServerVersion != "3.55.0") throw new InvalidDataException(con.ServerVersion);
    Console.WriteLine($"DLL {version} {sha} SQLite {con.ServerVersion} .NET {Environment.Version}");
}
if (args[0] == "export") {
    foreach (var n in new[] {10000, 1000000}) new SqliteComparisonSuite(n).Export(args[1]);
    return;
}
if (args[0] != "sqlite" && args[0] != "net") throw new ArgumentException();
foreach (var n in new[] {10000, 1000000}) {
    if (n == 1000000 && args.Length > 3) break;
    new SqliteComparisonSuite(n).Trial(Path.Combine(args[1], n.ToString()), args[0] == "sqlite");
}

namespace DBreeze.Net8.Benchmarks {
    internal sealed partial class SqliteComparisonSuite {
        private record Config(int Records, int MultiTableRecords, int MultiTableCount = 20,
            int MultiTableBatchSize = 50, int PayloadBytes = 256, int Parallelism = 4,
            string SqliteSynchronous = "FULL");
        private readonly Config _options;
        private readonly InputSettings _report = new();
        private sealed class InputSettings {
            public readonly (int RandomSeed, int PayloadBytes) Configuration = (20260826, 256);
        }

        public SqliteComparisonSuite(int n) {
            _options = new(n, n == 10000 ? 2000 : 200000);
            PrepareInput();
        }
        public void Export(string folder) {
            using var output = new BinaryWriter(File.Create(Path.Combine(folder, _options.Records+".bin")));
            foreach (var k in _randomKeys) output.Write(k);
            foreach (var v in _payloads.Concat(_updatedPayloads)) output.Write(v);
        }

        public void Trial(string root, bool sql) {
            Directory.CreateDirectory(root);
            string PathFor(string key) => Path.Combine(root, key);
            void Record(string key, string dir, Func<string,SqliteMeasuredOutcome> action) {
                GC.Collect();
                GC.WaitForPendingFinalizers();
                GC.Collect();
                var result = action(dir);
                long ns = checked((long)Math.Round(result.ElapsedMilliseconds * 1_000_000));
                Console.WriteLine($"{key},{result.Operations},{ns},{result.Checksum},{result.ReturnedCount},{DirectoryBytes(dir)}");
            }
            void Fresh(string key, Func<string,SqliteMeasuredOutcome> action) => Record(key, PathFor(key), action);
            var main = PathFor("seq");
            Fresh("seq", p => sql ? SqliteInsert(p, _sequentialKeys, 0) : DbreezeInsert(p, _sequentialKeys, false, 0));
            Fresh("batch", p => sql ? SqliteInsert(p, _sequentialKeys, 1000) : DbreezeBatchedInsert(p, _sequentialKeys, 1000, false));
            if (!sql) Fresh("batch_append", p => DbreezeBatchedInsert(p, _sequentialKeys, 1000, true));
            Fresh("parallel", p => sql ? SqliteParallelTableInsert(p) : DbreezeParallelTableInsert(p));
            Fresh("random", p => sql ? SqliteInsert(p, _randomKeys, 0) : DbreezeInsert(p, _randomKeys, false, 0));
            if (!sql) Fresh("random_rks", p => DbreezeInsert(p, _randomKeys, true, 0));
            Record("point", main, p => sql ? SqlitePointReads(p, _pointKeys) : DbreezePointReads(p, _pointKeys));
            Record("mixed", main, p => sql ? SqlitePointReads(p, _mixedKeys) : DbreezePointReads(p, _mixedKeys));
            Record("forward", main, p => sql ? SqliteFullTraversal(p,true) : DbreezeFullTraversal(p,true));
            Record("backward", main, p => sql ? SqliteFullTraversal(p,false) : DbreezeFullTraversal(p,false));
            Record("ranges", main, p => sql ? SqliteRanges(p) : DbreezeRanges(p));
            Record("read4", main, p => sql ? SqliteParallelReads(p) : DbreezeParallelReads(p));
            if (sql) BuildSqlitePrefixFixture(PathFor("prefix")); else BuildDbreezePrefixFixture(PathFor("prefix"));
            Fresh("prefix", p => sql ? SqlitePrefixTraversal(p) : DbreezePrefixTraversal(p));
            void Edit(string key, Func<string,SqliteMeasuredOutcome> action) {
                CopyDirectory(main, PathFor(key));
                Fresh(key,action);
            }
            Edit("update", p => sql ? SqliteUpdate(p) : DbreezeUpdate(p,DbreezeUpdateStrategy.Direct));
            if (!sql) {
                Edit("update_rks", p => DbreezeUpdate(p,DbreezeUpdateStrategy.Rks));
                Edit("update_append", p => DbreezeUpdate(p,DbreezeUpdateStrategy.RksNoOverwrite));
            }
            Edit("delete", p => sql ? SqliteDelete(p) : DbreezeDelete(p,DbreezeDeleteStrategy.Direct));
            if (!sql) Edit("delete_sorted", p => DbreezeDelete(p,DbreezeDeleteStrategy.Sorted));
        }
    }
}
