using DBreeze;
using DBreeze.Exceptions;

// Run against disposable local disk tables only. A successful transfer consumes the donor.
internal static class RestoreGuard
{
    // An absent or empty file must fail before publication. Retry with a
    // valid internal table or an external copy in the same transaction.
    private static int Retry(string phase, string path)
    {
        bool read = phase == "retry-read", clean = phase == "retry-clean";
        string template = null;
        if (!read)
        {
            using var seed = new DBreezeEngine(Path.Combine(path, "template"));
            using var writer = seed.GetTransaction();
            writer.Insert("t", (byte)88, 42);
            writer.Commit();
            template = seed.Scheme.GetTablePathFromTableName("t");
        }
        using var db = new DBreezeEngine(Path.Combine(path, "db"));
        for (int i = 0; i < 16; ++i)
        {
            string target = $"a{i}", donor = $"b{i}", other = $"c{i}";
            string file = Path.GetFullPath(Path.Combine(path, $"source{i}"));
            bool external = (i & 1) != 0, empty = (i & 2) != 0;
            if (read)
            {
                using var reader = db.GetTransaction();
                int Get(string name)
                {
                    var r = reader.Select<byte, int>(name, 88);
                    return r.Exists ? r.Value : -1;
                }
                Console.WriteLine($"{i} {Get(target)} {Get(donor)} {Get(other)}");
                continue;
            }

            using (var seed = db.GetTransaction())
            {
                seed.SynchronizeTables(target, donor, other);
                seed.Insert(target, (byte)88, 8);
                seed.Insert(donor, (byte)88, 42);
                seed.Insert(other, (byte)88, 70);
                seed.Commit();
            }
            using var tx = db.GetTransaction();
            tx.SynchronizeTables(target, donor, other);
            tx.Insert(other, (byte)88, 71);
            if (clean)
            {
                tx.RemoveKey(target, (byte)99);
                tx.Insert(donor, (byte)88, 77, out _, out _, true);
            }
            if (empty) File.WriteAllBytes(file, []);
            try
            {
                tx.RestoreTableFromTheOtherFile(target, file);
                throw new InvalidOperationException($"Unexpected success at {i}");
            }
            catch (FileNotFoundException) { }
            if (File.Exists(file) != empty || (empty && new FileInfo(file).Length != 0)
                || tx.Select<byte, int>(target, 88).Value != 8
                || tx.Select<byte, int>(donor, 88).Value != 42
                || tx.Select<byte, int>(other, 88).Value != 71)
                throw new InvalidDataException($"Changed state after rejection at {i}");

            if (external) File.Copy(template, file, empty);
            tx.RestoreTableFromTheOtherFile(target, external ? file : donor, !external);
            if (File.Exists(file) != (!external && empty) ||
                tx.Select<byte, int>(target, 88).Value != 42)
                throw new InvalidDataException($"Stale root or wrong source at {i}");
            if ((i & 8) != 0)
            {
                tx.Insert(target, (byte)88, 43);
                tx.Insert(donor, (byte)88, 77);
            }
            if ((i & 4) == 0) tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"{i} ok");
        }
        return 0;
    }

    // Only the block changes. The row storing its fixed pointer stays intact.
    private static int Blocks(string phase, string path)
    {
        using var db = new DBreezeEngine(path);
        for (int i = 0; i < 16; ++i)
        {
            string target = $"a{i}", donor = $"b{i}", name = (i & 1) == 0 ? target : donor;
            if (phase == "block-read")
            {
                using var reader = db.GetTransaction();
                int Get(string table) => reader.Select<int, int>(table, 1).Value;
                byte[] link = reader.Select<int, byte[]>(name, 5).Value;
                string value = reader.SelectDataBlockWithFixedAddress<string>(name, link);
                Console.WriteLine($"{i} {Get(target)} {Get(donor)} {Convert.ToHexString(link)} {value}");
                continue;
            }

            byte[] pointer;
            using (var seed = db.GetTransaction())
            {
                seed.SynchronizeTables(target, donor);
                seed.Insert(target, 1, 11);
                seed.Insert(donor, 1, 22);
                pointer = seed.InsertDataBlockWithFixedAddress(name, null, "before");
                seed.Insert(name, 5, pointer);
                seed.Commit();
            }

            using var tx = db.GetTransaction();
            tx.SynchronizeTables(target, donor);
            if ((i & 2) != 0) tx.Technical_SetTable_OverwriteIsNotAllowed(name);
            string next = (i & 8) == 0 ? "changed-payload" : "before";
            byte[] returned = tx.InsertDataBlockWithFixedAddress(name, pointer, next);
            if (!returned.SequenceEqual(pointer)) throw new InvalidDataException($"Moved fixed link {i}");
            tx.RemoveKey(name, 99);
            tx.RemoveKey(name, 99, out bool removed, out _);
            tx.ChangeKey(name, 99, 98);
            tx.Insert(name, 5, 0, out _, out _, true);
            if (removed) throw new InvalidDataException($"Unexpected row at {i}");
            try
            {
                tx.RestoreTableFromTheOtherFile(target, donor, true);
                throw new InvalidDataException($"Lost a modified block at {i}");
            }
            catch (InvalidOperationException) { }
            if (tx.SelectDataBlockWithFixedAddress<string>(name, pointer) != next)
                throw new InvalidDataException($"Lost a pending value at {i}");
            if ((i & 4) == 0) tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"{i} busy {Convert.ToHexString(pointer)}");
        }
        return 0;
    }

    // Bits 0 and 1 restrict target and donor. Bit 2 rolls back the final write,
    // bit 3 adds a real edit. Bit 4 rolls back the policy cycle for internal
    // transfers (0..31). External transfers (32..47) use bit 1 for that cycle.
    private static int Policy(string phase, string path)
    {
        bool immediate = phase is "policy-clean" or "policy-clean-read";
        string template = null;
        if (phase == "policy-write")
        {
            using var seed = new DBreezeEngine(Path.Combine(path, "template"));
            using var writer = seed.GetTransaction();
            writer.Insert("t", 1, 22);
            writer.Commit();
            template = seed.Scheme.GetTablePathFromTableName("t");
        }
        using var db = new DBreezeEngine(Path.Combine(path, "db"));
        for (int i = 0; i < (immediate ? 16 : 48); ++i)
        {
            string target = $"a{i}", donor = $"b{i}";
            bool external = i >= 32;
            string source = external ? Path.GetFullPath(Path.Combine(path, $"source{i}")) : donor;
            using var tx = db.GetTransaction();
            if (phase is "policy-read" or "policy-clean-read")
            {
                var value = tx.Select<int, int>(target, 1);
                var other = tx.Select<int, int>(donor, 1);
                Console.WriteLine($"{i} {value.Value} {(other.Exists ? other.Value : -1)}");
                continue;
            }

            tx.SynchronizeTables(target, donor);
            tx.Insert(target, 1, 11);
            tx.Insert(donor, 1, 22);
            tx.Commit();
            if ((i & 1) != 0) tx.Technical_SetTable_OverwriteIsNotAllowed(target);
            if (external) File.Copy(template, source);
            else if ((i & 2) != 0) tx.Technical_SetTable_OverwriteIsNotAllowed(donor);
            if (!immediate)
            {
                if ((i & (external ? 2 : 16)) == 0) tx.Commit();
                else tx.Rollback();
            }
            if ((i & 8) != 0)
            {
                tx.Insert(target, 1, 33);
                tx.RemoveKey(target, 99);
            }
            string result;
            try
            {
                tx.RestoreTableFromTheOtherFile(target, source, !external);
                result = "ok";
            }
            catch (InvalidOperationException) { result = "busy"; }
            if (external && (File.Exists(source) != (result == "busy") ||
                (result == "busy" && !File.ReadAllBytes(template).SequenceEqual(File.ReadAllBytes(source)))))
                throw new InvalidDataException($"Wrong external source state at {i}");
            var row = tx.Select<int, int>(target, 1);
            int before = row.Value;
            byte[] link = row.LinkToValue;
            tx.Insert(target, 1, 44, out byte[] after);
            int original = tx.SelectDirect<int, int>(target, link).Value;
            if ((i & 4) == 0) tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"{i} {result} {before} {(link.SequenceEqual(after) ? 1 : 0)} {original}");
        }
        return 0;
    }

    private static void WriterAction(DBreeze.Transactions.Transaction tx, int action, byte[] oversized)
    {
        switch (action)
        {
            case 0: tx.RemoveKey("records", 99); break;
            case 1: tx.RemoveKey("records", 99, out bool _, out _); break;
            case 2: tx.ChangeKey("records", 99, 98); break;
            case 3: tx.Insert("records", 1, 44, out _, out _, true); break;
            case 4: tx.Technical_SetTable_OverwriteIsNotAllowed("records"); break;
            case 5: break;
            case >= 12:
                var bad = new byte[16];
                bad[7] = 64;
                // Reach address validation through a correctly sized fixed link.
                // The last case intentionally has the wrong link length.
                if (action >= 15) bad[11] = bad[15] = 16;
                switch (action % 3)
                {
                    case 0: bad[0] = 1; break;
                    case 1: bad[7] = 1; break;
                    case 2: bad[15] = 1; break;
                }
                try
                {
                    if (action < 15) tx.InsertDataBlock("records", bad, new byte[] { 3 });
                    else tx.InsertDataBlockWithFixedAddress("records", bad, new byte[] { 3 });
                    throw new Exception($"Missing block rejection for action {action}");
                }
                catch (ArgumentException e) when (e.ParamName == (action == 17 ? "initialPointer" : "descriptor")) { }
                break;
            default:
                try
                {
                    switch (action)
                    {
                        case 6: tx.InsertPart("records", 1, (int?)null, 1); break;
                        case 7: tx.InsertPart("records", 1, 2, uint.MaxValue); break;
                        case 8: tx.InsertPart("records", oversized, 1, 0); break;
                        case 9: tx.Insert("records", oversized, 4); break;
                        case 10: tx.RemoveKey("records", oversized); break;
                        case 11: tx.ChangeKey("records", new byte[] { 128, 0, 0, 1 }, oversized); break;
                    }
                    throw new Exception($"Missing argument rejection for action {action}");
                }
                catch (ArgumentOutOfRangeException e) when (action == 7 && e.ParamName == "startIndex") { }
                catch (DBreezeException e) when (action != 7)
                {
                    var reason = action == 6 ? DBreezeException.eDBreezeExceptions.PARTIAL_VALUE_CANT_BE_NULL
                                             : DBreezeException.eDBreezeExceptions.KEY_IS_TOO_LONG;
                    if (e.Message != DBreezeException.Throw(reason).Message) throw;
                }
                break;
        }
    }

    private static int AfterRejection(string phase, string path)
    {
        var oversized = new byte[65536];
        for (int i = 0; i < 48; ++i)
        {
            using var db = new DBreezeEngine(Path.Combine(path, i.ToString()));
            if (phase == "rejected-read")
            {
                using var reader = db.GetTransaction();
                var a = reader.Select<int, int>("records", 1);
                var b = reader.Select<int, int>("records", 3);
                var c = reader.Select<int, int>("other", 3);
                Console.WriteLine($"{i} {(a.Exists ? a.Value : -1)} {(b.Exists ? b.Value : -1)} {(c.Exists ? c.Value : -1)}");
                continue;
            }
            using (var seed = db.GetTransaction())
            {
                seed.SynchronizeTables("records", "other");
                seed.Insert("records", 1, 11);
                seed.Insert("other", 3, 33);
                seed.Commit();
            }
            using var tx = db.GetTransaction();
            tx.SynchronizeTables("records", "other");
            if ((i / 12) % 2 == 1) tx.Insert("records", 1, 55);
            WriterAction(tx, 6 + i % 12, oversized);
            string result = "ok";
            try { tx.RestoreTableFromTheOtherFile("records", "other", true); }
            catch (InvalidOperationException) { result = "busy"; }
            if (i < 24) tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"{i} {result}");
        }
        return 0;
    }

    // Use an old timestamp so a rewrite of identical bytes is observable
    // even on filesystems with coarse timestamp resolution.
    private static int CommitFiles(string phase, string path)
    {
        const int width = 18;
        var oversized = new byte[65536];
        for (int i = 0; i < 6 * width; ++i)
        {
            string home = Path.Combine(path, i.ToString());
            if (phase == "commit-read")
            {
                using var reader = new DBreezeEngine(home);
                using var tx = reader.GetTransaction();
                int value = tx.Select<int, int>("records", 1).Value;
                int other = tx.Select<int, int>("other", 3).Value;
                Console.WriteLine($"{i} {value} {other}");
                continue;
            }

            string file;
            using (var seed = new DBreezeEngine(home))
            {
                using var tx = seed.GetTransaction();
                tx.SynchronizeTables("records", "other");
                tx.Insert("records", 1, 11);
                tx.Insert("other", 3, 33);
                tx.Commit();
                file = seed.Scheme.GetTablePathFromTableName("records");
            }
            string[] files = [file, file + ".rol", file + ".rhp"];
            var stamp = new DateTime(2001, 1, 1, 0, 0, 0, DateTimeKind.Utc);
            foreach (string name in files) File.SetLastWriteTimeUtc(name, stamp);
            var original = files.Select(File.ReadAllBytes).ToArray();
            using (var writer = new DBreezeEngine(home))
            {
                using var tx = writer.GetTransaction();
                tx.SynchronizeTables("records", "other");
                int group = i / width;
                if (group % 3 == 2) tx.Insert("records", 1, 55);
                WriterAction(tx, i % width, oversized);
                if (group % 3 != 0) tx.Insert("other", 3, 72);
                if (group < 3) tx.Commit();
                else tx.Rollback();
            }
            string changes = string.Concat(files.Select((name, j) =>
                !original[j].SequenceEqual(File.ReadAllBytes(name)) ? "W" :
                File.GetLastWriteTimeUtc(name) != stamp ? "T" : "-"));
            Console.WriteLine($"{i} {changes}");
        }
        return 0;
    }

    // After A <- B, try all six directed transfers, optionally touching
    // either participant first. Writing to the consumed name re-creates B.
    private static int Chain(string phase, string path)
    {
        bool all = phase is "chain-clean" or "chain-clean-read";
        using var db = new DBreezeEngine(path);
        for (int i = 0; i < 96; ++i)
        {
            if (!all && (i & 6) != 0) continue;
            string a = $"a{i}", b = $"b{i}", c = $"c{i}";
            using var tx = db.GetTransaction();
            int Read(string name)
            {
                var row = tx.Select<int, int>(name, 1);
                return row.Exists ? row.Value : -1;
            }
            string Rows() => $"{Read(a)} {Read(b)} {Read(c)}";
            if (phase is "chain-read" or "chain-clean-read")
            {
                Console.WriteLine($"{i} {Rows()}");
                continue;
            }
            var (target, source) = (i / 16) switch {
                0 => (a, c), 1 => (b, c), 2 => (c, a),
                3 => (b, a), 4 => (c, b), _ => (a, b)
            };
            tx.SynchronizeTables(a, b, c);
            tx.Insert(a, 1, 11);
            tx.Insert(b, 1, 22);
            tx.Insert(c, 1, 33);
            tx.Commit();
            tx.RestoreTableFromTheOtherFile(a, b, true);
            if ((i & 1) != 0 && Rows() != "22 -1 33")
                throw new InvalidDataException($"First transfer failed at {i}");
            if ((i & 2) != 0) tx.RemoveKey(target, 99);
            if ((i & 4) != 0) tx.RemoveKey(source, 99);
            string outcome;
            try
            {
                tx.RestoreTableFromTheOtherFile(target, source, true);
                outcome = "ok";
            }
            catch (InvalidOperationException) { outcome = "busy"; }
            catch (FileNotFoundException) { outcome = "missing"; }
            string before = Rows();
            if ((i & 8) == 0) tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"{i} {outcome} {before} {Rows()}");
        }
        return 0;
    }

    internal static int Run(string phase, string path)
    {
        if (phase is "chain-write" or "chain-read" or "chain-clean" or "chain-clean-read")
            return Chain(phase, path);
        if (phase is "rejected-write" or "rejected-read") return AfterRejection(phase, path);
        if (phase is "commit-write" or "commit-read") return CommitFiles(phase, path);
        if (phase is "policy-write" or "policy-read" or "policy-clean" or "policy-clean-read")
            return Policy(phase, path);
        if (phase is "block-write" or "block-read") return Blocks(phase, path);
        if (phase is "retry-write" or "retry-clean" or "retry-read") return Retry(phase, path);
        if (phase is not ("write" or "read")) throw new ArgumentException(nameof(phase));
        using var db = new DBreezeEngine(path);
        for (int i = 0; i < 160; i++)
        {
            string target = $"a{i}", donor = $"b{i}", name = (i & 1) == 0 ? target : donor;
            if (phase == "read")
            {
                bool source = db.Scheme.IfUserTableExists(donor);
                using var reader = db.GetTransaction();
                var current = reader.Select<byte, int>(target, 88);
                int value = current.Exists ? current.Value : -1;
                var old = reader.Select<byte, int>(donor, 88);
                int original = old.Exists ? old.Value : -1;
                Console.WriteLine($"{i} {value} {original} {(source ? 1 : 0)}");
                continue;
            }
            using (var seed = db.GetTransaction())
            {
                seed.SynchronizeTables(target, donor);
                seed.Insert(target, (byte)88, 8);
                seed.Insert(donor, (byte)88, 42);
                if ((i & 2) != 0) seed.TextInsert(name, [1], "", "red");
                if (i / 8 == 13)
                    using (var child = seed.InsertTable(name, (byte)66, 0)) child.Insert(1, 2);
                seed.Commit();
            }

            using var tx = db.GetTransaction();
            tx.SynchronizeTables(target, donor);
            switch (i / 8)
            {
                case 0: break;
                case 1: tx.RemoveKey(name, (byte)99); break;
                case 2:
                    tx.Insert(name, (byte)88, 55);
                    tx.RemoveKey(name, (byte)99);
                    break;
                case 3: tx.TextInsert(name, [1], "", "red"); break;
                case 4: tx.TextRemoveAll(name, [3]); break;
                case 5: tx.TextRemove(name, [1], ""); break;
                case 6:
                    tx.RemoveKey(name, (byte)99, out bool removed, out _);
                    if (removed) throw new InvalidDataException("missing key removed");
                    break;
                case 7: tx.ChangeKey(name, (byte)99, (byte)98); break;
                case 8:
                    tx.Insert(name, (byte)88, 55, out _, out _, true);
                    break;
                case 9:
                    tx.Insert(name, (byte)88, (i & 1) == 0 ? 8 : 42);
                    break;
                case 10:
                    tx.Insert(name, (byte)99, 55);
                    tx.RemoveKey(name, (byte)99);
                    break;
                case 11:
                    tx.InsertPart(name, (byte)88, new byte[] { 55 }, 3);
                    tx.ChangeKey(name, (byte)99, (byte)98);
                    break;
                case 12:
                    tx.InsertRandomKeySorter(name, (byte)88, 55);
                    tx.RemoveKey(name, (byte)99);
                    break;
                case 13:
                    using (tx.InsertTable(name, (byte)66, 0)) { }
                    break;
                case 14:
                    using (var child = tx.InsertTable(name, (byte)66, 0)) child.Insert(1, 2);
                    tx.RemoveKey(name, (byte)99);
                    break;
                case 15:
                    tx.RemoveKey(name, (byte)99);
                    tx.ChangeKey(name, (byte)96, (byte)98);
                    tx.Insert(name, (byte)88, 55, out _, out _, true);
                    break;
                case 16:
                    tx.Insert(name, (byte)88, 55);
                    tx.Insert(name, (byte)88, 66, out _, out _, true);
                    break;
                case 17:
                    tx.ChangeKey(name, (byte)88, (byte)88);
                    break;
                case 18:
                case 19:
                    tx.RemoveAllKeys(name, i / 8 == 19);
                    tx.Insert(name, (byte)88, 55);
                    if (i / 8 == 18) tx.ChangeKey(name, (byte)99, (byte)98);
                    break;
                default: throw new InvalidDataException("unknown guard case");
            }
            string result;
            try
            {
                tx.RestoreTableFromTheOtherFile(target, donor, true);
                result = "ok";
            }
            catch (InvalidOperationException) { result = "busy"; }
            if (result == "ok" && tx.Select<byte, int>(target, 88).Value != 42)
                throw new InvalidDataException($"Stale root for case {i}");
            if ((i & 4) == 0) tx.Commit();
            else tx.Rollback();
            Console.WriteLine($"{i} {result}");
        }
        return 0;
    }
}
