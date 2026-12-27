using DBreeze;
using DBreeze.Net8.Benchmarks;
using System.Security.Cryptography;

const string version = "1.149.2026.1227";
const string sha = "1E5AF7B31F732C9E67D281B2075837670DE3CF20492FF54D75F5453E401ABD8A";
var assembly = typeof(DBreezeEngine).Assembly;
if (assembly.GetName().Version!.ToString() != version ||
    Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(assembly.Location))) != sha)
    throw new InvalidDataException("Unexpected DBreeze .NET release assembly");

if (args is ["--identity"])
{
    Console.WriteLine($"{version},{sha},{Environment.Version}");
    return;
}

if (args is not [string command, string output] || command is not ("export" or "smoke" or "full"))
    throw new ArgumentException("Expected export, smoke or full and an output path");

foreach (var count in command == "smoke" ? new[] { 10_000 } : new[] { 10_000, 1_000_000 })
{
    var suite = new SqliteComparisonSuite(count);
    if (command == "export")
        suite.Export(output);
    else
        suite.RunCommonDiskWorkloads(Path.Combine(output, count.ToString()));
}

namespace DBreeze.Net8.Benchmarks
{
    internal sealed partial class SqliteComparisonSuite
    {
        private record Config(int Records, int MultiTableRecords, int MultiTableCount = 20,
            int MultiTableBatchSize = 50, int PayloadBytes = 256, int Parallelism = 4,
            string SqliteSynchronous = "FULL");

        private readonly Config _options;
        private readonly InputSettings _report = new();

        private sealed class InputSettings
        {
            public readonly (int RandomSeed, int PayloadBytes) Configuration = (20260826, 256);
        }

        public SqliteComparisonSuite(int count)
        {
            _options = new(count, count / 5);
            PrepareInput();
        }

        public void Export(string folder)
        {
            using var output = new BinaryWriter(File.Create(Path.Combine(folder, _options.Records + ".bin")));
            foreach (var key in _randomKeys)
                output.Write(key);
            foreach (var value in _payloads.Concat(_updatedPayloads))
                output.Write(value);
        }

        public void RunCommonDiskWorkloads(string root)
        {
            Directory.CreateDirectory(root);
            var main = Path.Combine(root, "seq");
            void Record(string key, string dir, Func<string, SqliteMeasuredOutcome> action)
            {
                GC.Collect();
                GC.WaitForPendingFinalizers();
                GC.Collect();
                var result = action(dir);
                var ns = checked((long)Math.Round(result.ElapsedMilliseconds * 1_000_000));
                Console.WriteLine($"{key},{result.Operations},{ns},{result.Checksum},{result.ReturnedCount},{DirectoryBytes(dir)}");
            }

            void Fresh(string key, Func<string, SqliteMeasuredOutcome> action) =>
                Record(key, Path.Combine(root, key), action);

            void Edit(string key, Func<string, SqliteMeasuredOutcome> action)
            {
                CopyDirectory(main, Path.Combine(root, key));
                Fresh(key, action);
            }

            Fresh("seq", path => DbreezeInsert(path, _sequentialKeys, false, 0));
            Fresh("batch", path => DbreezeBatchedInsert(path, _sequentialKeys, 1_000, false));
            Fresh("parallel", DbreezeParallelTableInsert);
            Fresh("random", path => DbreezeInsert(path, _randomKeys, false, 0));
            Record("point", main, path => DbreezePointReads(path, _pointKeys));
            Record("mixed", main, path => DbreezePointReads(path, _mixedKeys));
            Record("forward", main, path => DbreezeFullTraversal(path, true));
            Record("backward", main, path => DbreezeFullTraversal(path, false));
            Record("ranges", main, DbreezeRanges);
            Record("read4", main, DbreezeParallelReads);
            BuildDbreezePrefixFixture(Path.Combine(root, "prefix"));
            Fresh("prefix", DbreezePrefixTraversal);
            Edit("update", path => DbreezeUpdate(path, DbreezeUpdateStrategy.Direct));
            Edit("delete", path => DbreezeDelete(path, DbreezeDeleteStrategy.Direct));
        }
    }
}
