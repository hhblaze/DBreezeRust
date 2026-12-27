using DBreeze;
using DBreeze.Exceptions;
using DBreeze.Storage;
using Progress = DBreeze.Storage.BackupRestorer.BackupRestorationProcess;

static class BackupCases
{
    static int Bit(bool v) => v ? 1 : 0;
    static string Name(string value) => value == null ? "null" : value == "" ? "empty" : Path.GetFileName(value);
    static string Call(Action fn)
    {
        try { fn(); return "ok"; }
        catch (ArgumentNullException ex) { return ex.ParamName; }
        catch (DBreezeException) { return "folder"; }
        catch (InvalidDataException) { return "invalid"; }
        catch (EndOfStreamException) { return "short"; }
        catch (OperationCanceledException) { return "stop"; }
    }

    static void Live(string root)
    {
        string PathOf(string name) => Path.Combine(root,name);
        File.WriteAllText(PathOf("file"),"keep");
        var paths = new string[]{null,"",PathOf("file"),PathOf("alpha"),PathOf("beta")};
        var backup = new Backup();
        Console.WriteLine($"init {Name(backup.BackupFolderName)} {backup.IncrementalBackupFileIntervalMin}");
        foreach (var path in paths) {
            var result = Call(() => {
                using var b = new Backup(path);
                if (b.BackupFolderName != path) throw new Exception("changed path");
                b.Flush();
                b.Dispose();
            });
            Console.WriteLine($"init {Name(path)} {result} {Bit(Directory.Exists(path))}");
        }
        foreach (uint value in new uint[]{0,1,4,5,6,1440,uint.MaxValue}) {
            backup.IncrementalBackupFileIntervalMin = value;
            foreach (var path in paths.Concat(paths.Reverse())) {
                string result = Call(() => backup.BackupFolderName = path);
                backup.Flush();
                backup.Dispose();
                backup.Dispose();
                Console.WriteLine($"folder {value} {Name(path)} {result} {Name(backup.BackupFolderName)} {backup.IncrementalBackupFileIntervalMin}");
            }
        }
        backup.BackupFolderName = PathOf("alpha");
        using var engine = new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=PathOf("db"),Backup=backup});
        string[] names = {"alpha","beta"};
        long Size(string name) => Directory.GetFiles(PathOf(name),"dbreeze_ibp_*").Sum(x=>new FileInfo(x).Length);
        for (int i=0;i<8;i++) {
            var before = names.Select(Size).ToArray();
            if(i%2==1) backup.Dispose();
            if(i==2 || i==4 || i==6) backup.BackupFolderName=PathOf(i==4 ? "alpha" : "beta");
            using (var tx=engine.GetTransaction()) {
                tx.Insert("t",i,"a"+i);
                tx.Commit();
            }
            backup.Flush();
            backup.Flush();
            backup.Dispose();
            Console.WriteLine($"active {i} {Bit(Size(names[0])>before[0])} {Bit(Size(names[1])>before[1])}");
        }
        backup.Dispose();
    }

    static void Events(BackupRestorer r)
    {
        string Text(Progress p) => $"{p.ReadinessInProcent} {Bit(p.Finished)}";
        var first = new Progress();
        Console.WriteLine($"state {Text(first)}");
        foreach (int i in new int[]{int.MinValue,-1,0,50,100,101,int.MaxValue})
            foreach (bool f in new bool[]{false,true}) {
                first.ReadinessInProcent=i;
                first.Finished=f;
                Console.WriteLine($"state {Text(first)}");
            }
        bool replace=true;
        Action<Progress> tail=p=>Console.WriteLine($"event 1 {Text(p)}");
        Action<Progress> other=p=>Console.WriteLine($"event 2 {Text(p)}");
        r.OnRestore+=p=>{
            Console.WriteLine($"event 0 {Text(p)}");
            if(replace) {
                replace=false;
                r.OnRestore-=tail;
                r.OnRestore+=other;
            }
            p.ReadinessInProcent=-7;
            p.Finished=!p.Finished;
        };
        r.OnRestore+=tail;
        r.OnRestore+=tail;
        for(int i=0;i<3;i++) {
            r.StartRestoration();
            r.OnRestore-=tail;
        }
        Action<Progress> stop=p=>{
            if(p.ReadinessInProcent==-7) throw new OperationCanceledException();
        };
        r.OnRestore+=stop;
        r.OnRestore+=tail;
        Console.WriteLine($"event {Call(r.StartRestoration)}");
        r.OnRestore-=stop;
        r.StartRestoration();
    }

    public static void Run(string root, string source, int count)
    {
        Directory.CreateDirectory(root);
        Live(root);
        var r = new BackupRestorer();
        Console.WriteLine($"paths {Name(r.DataBaseFolder)} {Name(r.BackupFolder)}");
        foreach (var db in new[]{null,"",Path.Combine(root,"dest")})
            foreach (var folder in new[]{null,"",Path.Combine(root,"empty")}) {
                r.DataBaseFolder=db;
                r.BackupFolder=folder;
                Console.WriteLine($"paths {Name(r.DataBaseFolder)} {Name(r.BackupFolder)} {Call(r.StartRestoration)} {Bit(Directory.Exists(db))} {Bit(Directory.Exists(folder))}");
            }
        r.BackupFolder=Path.Combine(source,"1");
        Events(r);
        r=new BackupRestorer();
        int n=0;
        r.OnRestore+=p=>Console.WriteLine($"progress {n} {p.ReadinessInProcent} {Bit(p.Finished)}");
        for (;n<count;n++) {
            r.BackupFolder=Path.Combine(source,n.ToString());
            r.DataBaseFolder=Path.Combine(root,n.ToString());
            Console.WriteLine($"replay {n} {Call(r.StartRestoration)}");
        }
    }
}
