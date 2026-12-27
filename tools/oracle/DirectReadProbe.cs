#if DBREEZE_144
using DBreeze;
using System.Buffers.Binary;

// A direct link inside a data block can point at a complete key followed
// by an incomplete value. Exercise partial and full reads on the same row.
internal static class DirectReadProbe
{
    internal static void Run(string root)
    {
        foreach (var storage in new[] { DBreezeConfiguration.eStorage.MEMORY, DBreezeConfiguration.eStorage.DISK })
        using (var engine = new DBreezeEngine(new DBreezeConfiguration {
            Storage = storage, DBreezeDataFolderName = Path.Combine(root, "direct-part-" + storage)
        }))
        foreach (byte protocol in new byte[] { 0, 1 }) {
            string name = "partial" + protocol;
            using (var seed = engine.GetTransaction()) {
                seed.InsertTable(name, 0, 0).Insert(1, 2);
                seed.Commit();
            }
            byte[] link = new byte[8];
            foreach (bool writing in new[] { true, false }) {
                using var tx = engine.GetTransaction();
                using var child = writing ? tx.InsertTable(name, 0, 0) : tx.SelectTable(name, 0, 0);
                if (writing) {
                    var payload = Convert.FromHexString(protocol == 0
                        ? "0000000200000002CCDDEE" : "000100020000000200000002CCDDEE");
                    byte[] block = child.InsertDataBlock(null, payload);
                    BinaryPrimitives.WriteUInt64BigEndian(link, BinaryPrimitives.ReadUInt64BigEndian(block) + 1);
                }
                child.ValuesLazyLoadingIsOn = true;
                var row = child.SelectDirect<byte[], byte[]>(link);
                if (!row.Exists || !row.Key.SequenceEqual(new byte[] { 0xCC, 0xDD }))
                    throw new InvalidOperationException("Wrong direct key");
                var part = row.GetValuePart(0, 1);
                var longer = row.GetValuePart(0, 2);
                string ReadFull() {
                    try { return Convert.ToHexString(row.Value); }
                    catch (InvalidOperationException e) when (e.Message == "Truncated direct record value.") {
                        return "short";
                    }
                }
                Console.WriteLine($"{storage} {protocol} {(writing ? "draft" : "committed")} {Convert.ToHexString(part)} {Convert.ToHexString(longer)} {ReadFull()} {ReadFull()}");
                if (writing) tx.Commit();
            }
        }
    }
}
#endif
