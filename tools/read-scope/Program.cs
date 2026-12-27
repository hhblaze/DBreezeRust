using System.Buffers.Binary;
using System.Security.Cryptography;
using DBreeze;

// Only run on disposable databases under .artifacts.
var reference = typeof(DBreezeEngine).Assembly;
var version = reference.GetName().Version!.ToString();
var hash = Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(reference.Location)));
if (version != "1.149.2026.1227" || hash != args[1])
    throw new InvalidDataException($"Unexpected reference {version} {hash}");
Console.WriteLine($"DLL {version} {hash}");
if (args.Length == 4 && args[2] == "--row-contract")
{
    LiveRows.Run(args[0], args[3]);
    return;
}
if (args.Length == 4 && args[2] == "--lifetime")
{
    RowLifetime.Run(args[0], args[3], (data, key, revision) => Fill(data, key, revision), Check);
    return;
}
if (args.Length == 3 && args[2] == "--costs")
{
    ReadCosts.Run(args[0]);
    return;
}

static void Fill(Span<byte> data, uint key, uint revision)
{
    for (int i = 0; i < 32; ++i)
    {
        BinaryPrimitives.WriteUInt32LittleEndian(data[(8 * i)..], revision);
        BinaryPrimitives.WriteUInt32LittleEndian(data[(8 * i + 4)..], key ^ (uint)i);
    }
}

static void Check(byte[] value, uint key, uint revision)
{
    Span<byte> expected = stackalloc byte[256];
    Fill(expected, key, revision);
    if (!expected.SequenceEqual(value))
        throw new InvalidDataException($"Key {key}, expected revision {revision}");
}

using var db = new DBreezeEngine(args[0]);
using var reader = db.GetTransaction();
uint count = 0;
foreach (var row in reader.SelectForward<uint, byte[]>("t"))
{
    if (row.Key != count)
        throw new InvalidDataException($"Out of order at {count}");
    // The final lap of 200 groups overwrites all 100 keys in each group.
    Check(row.Value, count, count < 20_000 ? 401 + count / 100 : 0);
    count++;
}
if (count != 1_000_000)
    throw new InvalidDataException($"Unexpected count {count}");

const uint last = 999_999;
foreach (bool commit in new[] { false, true })
{
    reader.ReadVisibilityScopeModifier_GenerateNewTableForRead = false;
    reader.ReadVisibilityScopeModifier_DirtyRead = false;
    reader.ValuesLazyLoadingIsOn = true;
    var loaded = reader.Select<uint, byte[]>("t", last);
    Check(loaded.Value, last, 0);
    var live = reader.Select<uint, byte[]>("t", last);
    if (!live.GetValuePart(0, 4).SequenceEqual(new byte[4]))
        throw new InvalidDataException("Stale partial read");
    using var ready = new ManualResetEventSlim();
    using var resume = new ManualResetEventSlim();
    uint revision = commit ? 601u : 0x80000001u;
    var writer = Task.Run(() =>
    {
        using var tx = db.GetTransaction();
        var data = new byte[256];
        Fill(data, last, revision);
        tx.Insert("t", last, data);
        ready.Set();
        if (!resume.Wait(TimeSpan.FromSeconds(30))) throw new TimeoutException();
        if (commit) tx.Commit(); else tx.Rollback();
    });
    try
    {
        if (!ready.Wait(TimeSpan.FromSeconds(30))) throw new TimeoutException();
        for (int mode = 0; mode < 8; ++mode)
        {
            reader.ReadVisibilityScopeModifier_GenerateNewTableForRead = (mode & 1) != 0;
            reader.ReadVisibilityScopeModifier_DirtyRead = (mode & 2) != 0;
            reader.ValuesLazyLoadingIsOn = (mode & 4) != 0;
            Check(reader.Select<uint, byte[]>("t", last).Value, last, 0);
            Check(reader.Select<uint, byte[]>("t", last, true).Value, last,
                  (mode & 3) == 3 ? revision : 0);
        }
    }
    finally
    {
        resume.Set();
        writer.GetAwaiter().GetResult();
    }
    Check(loaded.Value, last, 0);
    Check(live.Value, last, commit ? 601u : 0);
    Check(reader.Select<uint, byte[]>("t", last).Value, last, commit ? 601u : 0);
}
Console.WriteLine("PASS 1000000 rows, committed and dirty Select, lazy and loaded rows, Rollback and Commit");
