using DBreeze;
using DBreeze.Storage;
using System.Reflection;

static class BackupProbe
{
    static void Check(bool ok,string detail)
    {
        if(!ok) throw new InvalidDataException(detail);
    }
    static void Verify(DBreezeEngine db,bool done)
    {
        using var tx=db.GetTransaction();
        Check(tx.Count("a")==2 && tx.Count("b")==1,"counts");
        Check(tx.Select<int,string>("a",1).Value==(done?"новое":"old"),"updated value");
        Check(tx.Select<int,string>("a",done?3:2).Value=="second","moved key");
        Check(!tx.Select<int,string>("a",done?2:3).Exists,"removed key");
        Check(tx.Select<int,byte[]>("b",1).Value.SequenceEqual(Enumerable.Repeat((byte)(done?3:1),70000)),"payload");
        Check(!tx.Select<int,string>("b",2).Exists,"rolled back insert");
        Check(db.Resources.Select<string>("revision")==(done?"two":"one"),"resource");
        Check(db.Scheme.IfUserTableExists("trash")!=done,"table deletion");
        Check(tx.Select<int,int>(done?"after":"before",7).Value==44,"table rename");
    }
    public static void Run(string mode,string path,string folder)
    {
        if(mode=="restore"){
            var initial=new BackupRestorer.BackupRestorationProcess();
            Check(initial.ReadinessInProcent==0 && !initial.Finished,"initial restore progress");
            var replay=new BackupRestorer{BackupFolder=folder,DataBaseFolder=path};
            replay.OnRestore+=p=>Console.WriteLine($"{p.ReadinessInProcent} {(p.Finished?1:0)}");
            replay.StartRestoration();
            return;
        }
        if(mode is "base" or "verify"){
            using var read=new DBreezeEngine(path);
            Verify(read,mode=="verify");
            return;
        }
        var backup=new Backup(folder);
        try{
            Check(backup.IncrementalBackupFileIntervalMin==1440,"default interval");
            backup.IncrementalBackupFileIntervalMin=0;
            Check(backup.IncrementalBackupFileIntervalMin==5,"clamp");
            backup.IncrementalBackupFileIntervalMin=1440;
            using var db=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path,Backup=backup});
            if(mode=="create"){
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("a","b","before","trash");
                    tx.Insert("a",1,"old");
                    tx.Insert("a",2,"second");
                    tx.Insert("before",7,44);
                    tx.Insert("trash",7,88);
                    tx.Insert("b",1,Enumerable.Repeat((byte)1,70000).ToArray());
                    tx.Commit();
                    tx.Insert("b",2,"uncommitted");
                    tx.Rollback();
                }
                db.Resources.Insert("revision","one");
            }else{
                Verify(db,false);
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("a","b");
                    tx.Insert("a",1,"новое");
                    tx.RemoveKey("a",2);
                    tx.Insert("a",3,"second");
                    tx.Insert("b",1,Enumerable.Repeat((byte)3,70000).ToArray());
                    if(Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string checkpoint) {
                        var target=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!
                            .GetField("Handler", BindingFlags.Static|BindingFlags.NonPublic)!;
                        target.SetValue(null,(Action<string>)(phase=>{if(phase==checkpoint)Environment.Exit(86);}));
                    }
                    tx.Commit();
                }
                db.Resources.Insert("revision","two");
                db.Scheme.RenameTable("before","after");
                db.Scheme.DeleteTable("trash");
            }
            backup.Flush();
            Verify(db,mode=="extend");
        }finally{backup.Dispose();}
    }
}
