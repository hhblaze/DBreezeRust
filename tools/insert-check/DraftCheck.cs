using DBreeze;
using System.Buffers.Binary;

// Each pair shares a long prefix. Exercise both spill paths on a small
// database, including a previously committed row modified in place.
static class DraftCheck {
    static byte[] Key(int i) {
        var k = new byte[84];
        BinaryPrimitives.WriteInt32BigEndian(k, i / 2);
        k[^1] = (byte)(i % 2);
        return k;
    }

    public static void Run(string path, string mode) {
        using var db = new DBreezeEngine(path);
        using var tx = db.GetTransaction();
        var sentinel = new byte[] { 255 };
        if (mode.StartsWith("draft-history-", StringComparison.Ordinal)) {
            const int size = 2 * 1024 * 1024 + 19;
            if (mode == "draft-history-seed") {
                tx.Insert("draft", sentinel, Enumerable.Repeat((byte)7, size).ToArray());
            } else {
                byte expected = mode switch {
                    "draft-history-before" => 7,
                    "draft-history-after" => 9,
                    _ => throw new ArgumentException(mode)
                };
                var data = tx.Select<byte[],byte[]>("draft", sentinel).Value;
                if (tx.Count("draft") != 1 || data.Length != size || data.Any(b => b != expected))
                    throw new Exception("Recovered the wrong snapshot");
                Array.Fill(data, (byte)11);
                tx.Insert("draft", sentinel, data);
            }
            tx.Commit();
            return;
        }
        if (mode == "draft-seed") {
            tx.Insert("draft", sentinel, new byte[] { 9 });
            tx.Commit();
            return;
        }
        bool old = mode == "draft-before";
        if (!old && mode != "draft-edit") throw new ArgumentException(mode);
        if (tx.Count("draft") != (old ? 1UL : 6145UL) ||
            !tx.Select<byte[],byte[]>("draft", sentinel).Value.AsSpan()
                .SequenceEqual(new byte[] { old ? (byte)9 : (byte)10 }))
            throw new Exception("Wrong recovered root or sentinel");
        if (old) return;
        int i = 0;
        tx.ValuesLazyLoadingIsOn = false;
        foreach (var row in tx.SelectForward<byte[],byte[]>("draft")) {
            if (i == 6144) {
                if (!row.Key.AsSpan().SequenceEqual(sentinel)) throw new Exception("Wrong last key");
            } else if (!row.Key.AsSpan().SequenceEqual(Key(i)) ||
                !row.Value.AsSpan().SequenceEqual(Enumerable.Repeat((byte)i, 400).ToArray())) {
                throw new Exception($"Invalid draft record {i}");
            }
            i++;
        }
        if (i != 6145) throw new Exception("Short scan");
        tx.Insert("draft", Key(0), new byte[] { 7, 42 });
        tx.Commit();
    }
}
