using DBreeze.Storage.RemoteInstance;

static class CommanderCases
{
    sealed class Script : IRemoteInstanceCommunicator
    {
        public string Reply = "01EFCDAB89674523F10B0000000000000016000000000000002100000000000000";
        public List<string> Sent = new();
        public byte[] Send(byte[] packet)
        {
            Sent.Add(Convert.ToHexString(packet));
            return Reply switch {
                "io" => throw new IOException("lost reply"),
                "null" => null,
                "-" => [],
                _ => Convert.FromHexString(Reply)
            };
        }
    }

    static string Call(Func<string> action)
    {
        try { return action(); }
        catch (ArgumentException e) { return e.GetType().Name + "/" + e.ParamName; }
        catch (Exception e) when (e is IOException or InvalidOperationException or InvalidDataException)
        { return e.GetType().Name; }
    }

    public static void Run()
    {
        string path=Path.Combine(MemoryIsolation.Folder,"frames");
        using var handler=new RemoteTablesHandler(path);
        while (Console.ReadLine() is string line) {
            var v = line.Split(' ');
            if(v[0].StartsWith("server-")){
                byte[] reply;
                if(v[1]=="dispose"){handler.Dispose();reply=[];}
                else if(v[1]=="exists"){
                    reply=[(byte)(Directory.Exists(path)?1:0)];
                }
                else if(v[1]=="files"){
                    var files=Directory.GetFiles(path,"*",SearchOption.AllDirectories)
                        .OrderBy(f=>Path.GetRelativePath(path,f).Replace('\\','/'),StringComparer.Ordinal)
                        .Select(f=>Path.GetRelativePath(path,f).Replace('\\','/')+"="+Convert.ToHexString(File.ReadAllBytes(f)));
                    reply=System.Text.Encoding.UTF8.GetBytes(string.Join("\n",files));
                }
                else if(v[1]=="defaults"){
                    using var a=new RemoteTablesHandler(null);
                    using var b=new RemoteTablesHandler("");
                    reply=[..a.ParseProtocol(null),..b.ParseProtocol([])];
                }
                else {
                    byte[] packet=v[1] switch {"null"=>null,"-"=>[],_=>Convert.FromHexString(v[1])};
                    reply=handler.ParseProtocol(packet);
                }
                Console.WriteLine("server "+Convert.ToHexString(reply));
                continue;
            }
            var peer = new Script();
            IRemoteInstanceCommander c = CommanderProbe.Bridge.New(peer);
            if (v[1] == "1") c.OpenRemoteTable("same");
            if (v[1] == "2") c.OpenRemoteTable("\uD800");
            peer.Sent.Clear();
            peer.Reply = v[2];
            long position = long.Parse(v[3]);
            c.DataFilePosition = position;
            c.RollbackFilePosition = v[0].EndsWith('1') ? position : -23;
            c.RollbackHelperFilePosition = v[0].EndsWith('2') ? position : 51;
            byte[] buf = v[4] switch { "null" => null, "-" => [], _ => Convert.FromHexString(v[4]) };
            int off = int.Parse(v[5]), count = int.Parse(v[6]);
            bool flush = v[7] == "1";
            string name = v[8] switch {
                "high" => "\uD800", "low" => "\uDFFF", "replacement" => "\uFFFD", "pair" => "\uD800\uD800\uDC00\uDFFF",
                "null" => null, "empty" => "", "utf8" => "Ёж\\🌍\0/ß", _ => v[8] };
            string result = Call(() => {
                switch (v[0]) {
                    case "open": c.OpenRemoteTable(name); break;
                    case "close": c.CloseRemoteTable(); break;
                    case "delete": c.DeleteRemoteTable(); break;
                    case "flush0": c.DataFileFlush(); break;
                    case "flush1": c.RollbackFileFlush(); break;
                    case "recreate": c.RollbackFileRecreate(); break;
                    case "write0": c.DataFileWrite(buf,off,count,flush); break;
                    case "write1": c.RollbackFileWrite(buf,off,count,flush); break;
                    case "write2": c.RollbackHelperFileWrite(buf,off,count,flush); break;
                    case "read0": return c.DataFileRead(buf,off,count).ToString();
                    case "read1": return c.RollbackFileRead(buf,off,count).ToString();
                    case "read2": return c.RollbackHelperFileRead(buf,off,count).ToString();
                    default: throw new FormatException(v[0]);
                }
                return "ok";
            });
            peer.Reply = "01";
            var status = Call(() => { c.DataFileFlush(); return "ok"; });
            var data = buf == null ? "null" : Convert.ToHexString(buf);
            Console.WriteLine($"{result} {data} {c.DataFileLength} {c.RollbackFileLength} {c.RollbackHelperFileLength} "+
                $"{c.DataFilePosition} {c.RollbackFilePosition} {c.RollbackHelperFilePosition} {status} {string.Join(',',peer.Sent)}");
        }
    }
}
