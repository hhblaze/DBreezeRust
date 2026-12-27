using DBreeze.Exceptions;
using DBreeze.SchemeInternal;
using System.Text;
using Code = DBreeze.Exceptions.DBreezeException.eDBreezeExceptions;

static class TablePatterns
{
    static readonly Dictionary<string, byte> ErrorTags = Enumerable.Range(9,4)
        .ToDictionary(i => DBreezeException.Throw((Code)i).Message, i => (byte)i);
    static List<string> Samples()
    {
        var all = new List<string> {
            null, "\ud800", "\ud801", "\ud800*", "\ud800#/x", "\udc00", "😀",
            "😀/я", "😀/#/x", "я/$", "a#/b#/c", "a1/b22/c", "*/#", "\0"
        };
        var layer = new List<string> { "" };
        for (int i = 0; i <= 4; i++)
        {
            all.AddRange(layer);
            layer = (from prefix in layer from c in "ab/#*$" select prefix+c).ToList();
        }
        return all;
    }

    sealed class Block
    {
        readonly MemoryStream data = new();
        int count;
        public void Add(Func<bool> call)
        {
            try { Write((byte)(call() ? 1 : 0)); }
            catch (NullReferenceException) { Write(2); }
            catch (IndexOutOfRangeException) { Write(3); }
            catch (ArgumentNullException) { Write(4); }
        }
        public void Validate(string input, bool pattern)
        {
            try
            {
                if (pattern) Write(1, DbUserTables.UserTablePatternIsOk(input));
                else { DbUserTables.UserTableNameIsOk(input); Write(1); }
            }
            catch (NullReferenceException) { Write(2); }
            catch (EncoderFallbackException) { Write(5); }
            catch (DBreezeException ex) { Write(ErrorTags[ex.Message]); }
        }
        void Write(byte tag, string value = "")
        {
            int length = checked((short)(1 + 2 * value.Length));
            data.WriteByte((byte)length);
            data.WriteByte((byte)(length >> 8));
            data.WriteByte(tag);
            foreach (char c in value) {
                data.WriteByte((byte)c);
                data.WriteByte((byte)(c >> 8));
            }
            count++;
        }
        public void Send(string label, Stream output)
        {
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{data.Length}\n"));
            data.WriteTo(output);
            data.SetLength(0);
            data.Position = 0;
            count = 0;
        }
    }

    public static void Run()
    {
        using var output = Console.OpenStandardOutput();
        var samples = Samples();
        var block = new Block();
        foreach (bool pattern in new[] { false, true })
        {
            for (int i = 0; i <= char.MaxValue; i++) block.Validate(((char)i).ToString(), pattern);
            foreach (string value in samples) block.Validate(value, pattern);
            block.Send(pattern ? "pattern" : "name", output);
        }
        foreach (string a in samples)
        foreach (string b in samples)
            block.Add(() => DbUserTables.PatternsIntersect(a, b));
        block.Send("pair",output);
        var lists = new List<List<string>> { null, new(), new() { null }, new() { "*", null }, new() { null, "*" } };
        for (int i = 0; i < samples.Count; i += 4)
            lists.Add(Enumerable.Range(0, i % 5 + 1).Select(j => samples[(i + 17*j) % samples.Count]).ToList());
        foreach (var list in lists)
        foreach (string value in samples)
            block.Add(() => DbUserTables.TableNamesContains(list, value));
        block.Send("contains", output);
        foreach (var a in lists)
        foreach (var b in lists)
            block.Add(() => DbUserTables.TableNamesIntersect(a, b));
        block.Send("lists",output);
    }
}
