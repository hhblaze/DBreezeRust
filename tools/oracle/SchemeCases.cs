using DBreeze;
using DBreeze.Storage.RemoteInstance;
using DBreeze.Exceptions;
using System.Text;

static class SchemeCases {
    static readonly string[] Initial=["a","ab","a/z","A","á","á","Å","Б","Я","e","é","ê","中","文","☔","🌫","🎼","𐐀","𐐀/Ⅰ","𐐀/Ⅱ","a/🌎","x/y/z","mem/a","mem/b","mem/Я","Зима/декабрь","a b","a.b","a🦊","ghost/1","/","//"];
    static readonly string[] Extra=[null,"","*","a/*","a$","#","\\","^","@","@ut","~","´","𐐀/","mem/","Ж","missing","?"," ","é/","a/","a\u0001","😀","冬","a/b","a\u0000","/a","\ud800","\udfff","�"];
    static readonly (string Old,string Next)[] Moves=[
        ("a","ab"),
        ("unknown","ab"),
        ("unknown","mem/a"),
        ("mem/a","mem/b"),
        ("ab","mem/other"),
        ("ab","a"),
        ("a","a\u0001"),
        ("a\u0001","a"),
        ("a","a\u0000"),
        ("a\u0000","a"),
        ("e","🌲"),
        ("🌲","🌲/e"),
        ("🌲/e","𐐀/Ⅲ"),
        ("x/y/z","x"),
        ("𐐀/Ⅰ","𐐀/Ⅱ"),
        ("mem/Я","mem/я"),
        ("ghost/1","ghost/2")
    ];

    static string Outcome(Func<string> get){
        try{return "="+get();}
        catch(NullReferenceException){return "!null";}
        catch(EncoderFallbackException){return "!EncoderFallbackException";}
        catch(DBreezeException e) when(e.Message.Contains("FSR INIT FAILED: ")&&e.Message.EndsWith("_DBreezeSchema")&&e.InnerException is IOException){return "!locked";}
        catch(DBreezeException e){return "!"+e.Message;}
    }

    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput());
        using var block=new MemoryStream();
        using var writer=new BinaryWriter(block);
        int count=0;
        void Record(Func<string> get){
            var bytes=Encoding.UTF8.GetBytes(Outcome(get));
            writer.Write(checked((short)bytes.Length));
            writer.Write(bytes);
            count++;
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }

        string Folder()=>Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder, Guid.NewGuid().ToString("N"))).FullName;
        Record(()=>{using var invalid=new Scheme(null);return "";});
        Flush("null");
        foreach(var mode in new[]{"memory","disk","remote"}){
            using var server=mode=="remote"?new RemoteTablesHandler(Folder()):null;
            var cfg=mode switch{
                "memory"=>MemoryIsolation.Configuration(),
                "disk"=>new DBreezeConfiguration {DBreezeDataFolderName=Folder()},
                _=>new DBreezeConfiguration{Storage=DBreezeConfiguration.eStorage.RemoteInstance,
                    DBreezeDataFolderName="test",RICommunicator=new LocalRemote(server)}
            };
            if(mode!="remote")cfg.AlternativeTablesLocations.Add("mem/*","");
            using DBreezeEngine e=mode=="remote"?new DBreezeRemoteEngine(cfg):new DBreezeEngine(cfg);
            for(int i=0;i<Initial.Length;i++){
                using var tx=e is DBreezeRemoteEngine lazy?lazy.GetTransaction():e.GetTransaction();
                tx.Insert(Initial[i],i,100+i);
                tx.Commit();
            }
            var scheme=e.Scheme;
            void Observe(Scheme s,string name){
                Record(()=>s.IfUserTableExists(name)?"1":"0");
                Record(()=>string.Join("|",s.GetUserTableNamesStartingWith(name)));
                Record(()=>Path.GetFileName(s.GetTablePathFromTableName(name)));
            }
            var all=Initial.Concat(Extra).ToArray();
            Scheme second=null;
            Record(()=>{second=new Scheme(e);return "";});
            if(second!=null){
                Observe(second,"a");
                Observe(second,null);
                second.Dispose();
                second.Dispose();
                Observe(second,"a");
                Record(()=>{second.RenameTable("a","b");return "";});
                Record(()=>{second.DeleteTable("a");return "";});
                Record(()=>{second.RenameTable("#","b");return "";});
            }
            Observe(scheme,"a");
            Flush(mode+"-constructor");
            foreach(var name in all)Observe(scheme,name);
            Flush(mode+"-lookup");

            foreach(string name in all){
                Record(()=>{scheme.RenameTable(name,name);return "";});
                Record(()=>{scheme.RenameTable("never-created",name);return "";});
                Record(()=>{scheme.RenameTable(name,"@");return "";});
            }
            Flush(mode+"-validation");
            foreach(var (old,next) in Moves){
                Record(()=>{scheme.RenameTable(old,next);return "";});
                Observe(scheme,old);
                Observe(scheme,next);
                Observe(scheme,null);
            }
            Flush(mode+"-rename");
            foreach(var name in all.Concat(Moves.Select(t=>t.Next))){
                Record(()=>{scheme.DeleteTable(name);return "";});
                Observe(scheme,name);
                Observe(scheme,null);
                Record(()=>{scheme.DeleteTable(name);return "";});
            }
            Flush(mode+"-delete");

            // A lossy UTF-16 conversion could redirect either edit to the
            // existing table whose name contains a literal replacement char.
            string[] protectedNames = ["guard/\uFFFD", "guard/\U00010400", "guard/other"];
            foreach (var name in protectedNames) {
                using var tx=e is DBreezeRemoteEngine remote?remote.GetTransaction():e.GetTransaction();
                tx.Insert(name,1,71+Array.IndexOf(protectedNames,name));
                tx.Commit();
            }
            var paths=protectedNames.Select(scheme.GetTablePathFromTableName).ToArray();
            foreach (var broken in new[]{"guard/\uD801","guard/\uDC00"}) {
                Observe(scheme,broken);
                Record(()=>{scheme.RenameTable(broken,protectedNames[2]);return "";});
                Record(()=>{scheme.RenameTable(protectedNames[2],broken);return "";});
                Record(()=>{scheme.DeleteTable(broken);return "";});
                using var tx=e is DBreezeRemoteEngine remote?remote.GetTransaction():e.GetTransaction();
                for(int i=0;i<protectedNames.Length;i++){
                    var name=protectedNames[i];
                    Observe(scheme,name);
                    if(scheme.GetTablePathFromTableName(name)!=paths[i] || tx.Count(name)!=1 ||
                       tx.Select<int,int>(name,1).Value!=71+i)
                        throw new InvalidDataException("Malformed table name changed " + name);
                }
            }
            Flush(mode+"-utf16");
        }
    }
}
