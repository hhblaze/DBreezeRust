using DBreeze;
using Settings = DBreeze.DBreezeResources.Settings;

static class ResourceProbe
{
    static Settings Options(int bits) => new() {
        HoldInMemory = (bits & 1) != 0,
        HoldOnDisk = (bits & 2) != 0,
        FastUpdates = (bits & 4) != 0,
        InsertWithVerification = (bits & 8) != 0,
        SortingAscending = (bits & 16) != 0
    };

    static string Value(byte[] b) => b == null ? "-" : Convert.ToHexString(b);

    static void Dump(DBreezeResources r, string p, Settings settings)
    {
        string[] names = ["",p+"a",p+"b",p+"a",p+"c",p+"x",p+"ю",p+"z",p+"i",p+"j"];
        var batch = r.Select<byte[]>(names, settings);
        var rows = r.SelectStartsWith<byte[]>(p, settings);
        Console.WriteLine($"{p} {Value(r.Select<byte[]>(p+"a",settings))} {batch.Count} " +
            string.Join(",",batch.OrderBy(kv=>kv.Key,StringComparer.Ordinal).Select(kv=>kv.Key+"="+Value(kv.Value))) +
            " " + string.Join(",",rows.Select(kv=>kv.Key+"="+Value(kv.Value))));
    }

    public static void Run(string path)
    {
        using (var engine = new DBreezeEngine(path)) {
            var r = engine.Resources;
            for (int i=0;i<32;i++) {
                string p = i+"/";
                var settings = Options(i);
                r.Insert(new Dictionary<string,byte[]> { [p+"b"]=[], [p+"a"]=[1], [p+"c"]=null, [p+"ю"]=[2] });
                r.Insert<byte[]>(p+"a",[3],settings);
                r.Insert(new Dictionary<string,byte[]> { [""]=[0], [p+"x"]=[4], [p+"c"]=[], [p+"b"]=null, [p+"ю"]=[2] },settings);
                Dump(r,p,settings);
                r.Insert<byte[]>(p+"a",[1],Options(10));
                r.Insert<byte[]>(p+"z",null,settings);
                Dump(r,p,settings);
                r.Insert<int>(new Dictionary<string,int>{[""]=1,[p+"i"]=-i-1,[p+"j"]=int.MaxValue-i},settings);
                Dump(r,p,settings);
                r.Remove(p+"i");
                r.Remove(new List<string>{"",p+"a",p+"x",p+"a"});
                Dump(r,p,settings);
            }
        }
        using var reopened = new DBreezeEngine(path);
        for (int i=0;i<32;i++) Dump(reopened.Resources,i+"/",Options(i));
        reopened.Resources.Dispose();
        reopened.Resources.Dispose();
        try {reopened.Resources.Remove("after-close");throw new InvalidDataException("disposed resources");}
        catch(ObjectDisposedException) {}
    }
}
