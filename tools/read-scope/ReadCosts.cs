using System.Reflection;
using System.Runtime.InteropServices;
using DBreeze;

// Separate process from both the throughput measurements and the visibility tests.
// The unmodified 1.149 binary already contains optional per-thread counters.
static class ReadCosts
{
    // The FSR shared window uses ReadExactlySequential, which bypasses
    // CommittedReadDiagnostics.RandomAccessRead. Measure the process too.
    [StructLayout(LayoutKind.Sequential)]
    struct IoCounts
    {
        public ulong Reads, Writes, Other, ReadBytes, WriteBytes, OtherBytes;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetProcessIoCounters(IntPtr process, out IoCounts counts);

    static IoCounts Io(IntPtr handle)
    {
        if (!GetProcessIoCounters(handle, out var counts))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return counts;
    }

    static readonly Type Diagnostics = typeof(DBreezeEngine).Assembly
        .GetType("DBreeze.Storage.CommittedReadDiagnostics", throwOnError: true);

    static T Method<T>(string name) where T : Delegate =>
        Diagnostics.GetMethod(name, BindingFlags.NonPublic | BindingFlags.Static).CreateDelegate<T>();

    static readonly Func<long[]> Snapshot = Method<Func<long[]>>("GetDiagnostics");
    static readonly Action<bool> Enable = Method<Action<bool>>("SetEnabled");

    public static void Run(string home)
    {
        using var input = new BinaryReader(File.OpenRead(Path.Combine(home, "input.bin")));
        int n = input.ReadInt32();
        if (n != 100_000) throw new InvalidDataException();
        var sorted = Enumerable.Range(0, n).ToArray();
        var order = sorted.Select(_ => input.ReadInt32()).ToArray();
        if (!order.Order().SequenceEqual(sorted)) throw new InvalidDataException();
        var pool = Enumerable.Range(0, 4096).Select(i => Enumerable.Range(0, 256)
            .Select(j => (byte)(i * 31 + j * 17 + (i >> 8))).ToArray()).ToArray();
        using var process = System.Diagnostics.Process.GetCurrentProcess();
        using var log = new StreamWriter(Path.Combine(home, "costs.csv"));
        log.WriteLine("layout,case,threads,rows,managed_bytes,fast_hit,fast_miss,reservation_bypass," +
            "shared,contended,window_hit,positioned_calls,positioned_bytes,mapped_calls,mapped_bytes," +
            "mapped_fallback,map_failed,virtual_bytes,process_reads,process_read_bytes");
        foreach (bool shuffle in new[] { false, true })
        {
            string layout = shuffle ? "shuffled" : "ordered";
            string dir = Path.Combine(home, layout);
            using (var db = new DBreezeEngine(dir))
            using (var tx = db.GetTransaction())
            {
                foreach (int k in shuffle ? order : sorted)
                    tx.Insert("kv", (long)k, pool[k & 4095]);
                tx.Commit();
            }
            foreach (string op in new[] { "exists", "lazy", "eager", "forward", "backward" })
            foreach (int threads in op == "lazy" ? new[] { 1, 4 } : new[] { 1 })
            {
                using var db = new DBreezeEngine(dir);
                using var start = new Barrier(threads);
                long[] before = Snapshot();
                var begin = Io(process.Handle);
                Enable(true);
                long total;
                try
                {
                    var jobs = Enumerable.Range(0, threads).Select(id => Task.Factory.StartNew(() =>
                    {
                        using var tx = db.GetTransaction();
                        tx.ValuesLazyLoadingIsOn = op is "lazy" or "exists";
                        if (!start.SignalAndWait(TimeSpan.FromSeconds(30))) throw new TimeoutException();
                        long allocated = GC.GetAllocatedBytesForCurrentThread();
                        if (op is "forward" or "backward")
                        {
                            int i = 0;
                            foreach (var row in op == "forward" ? tx.SelectForward<long,byte[]>("kv")
                                                                 : tx.SelectBackward<long,byte[]>("kv"))
                            {
                                int k = op == "forward" ? i : n - i - 1;
                                if (row.Key != k || !row.Value.AsSpan().SequenceEqual(pool[k & 4095]))
                                    throw new InvalidDataException($"Invalid row {k}");
                                i++;
                            }
                            if (i != n) throw new InvalidDataException("Short scan");
                        }
                        else
                        {
                            for (int i = id * n / threads; i < (id + 1) * n / threads; ++i)
                            {
                                int k = order[i];
                                var row = tx.Select<long,byte[]>("kv", k);
                                if (!row.Exists || (op != "exists" && !row.Value.AsSpan().SequenceEqual(pool[k & 4095])))
                                    throw new InvalidDataException($"Invalid key {k}");
                            }
                        }
                        return GC.GetAllocatedBytesForCurrentThread() - allocated;
                    }, TaskCreationOptions.LongRunning)).ToArray();
                    Task.WaitAll(jobs);
                    total = jobs.Sum(t => t.Result);
                }
                finally { Enable(false); }
                var end = Io(process.Handle);
                long[] after = Snapshot();
                var delta = after.Take(12).Select((v, i) => v - before[i]);
                log.WriteLine($"{layout},{op},{threads},{n},{total},{string.Join(",", delta)},{after[12]}," +
                              $"{end.Reads - begin.Reads},{end.ReadBytes - begin.ReadBytes}");
            }
        }
    }
}
