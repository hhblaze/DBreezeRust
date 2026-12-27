using System.Diagnostics;
using DBreeze;
internal static class Incremental {
    internal static void Run(string root,int n){
        int key=n/2;
        for(int run=-1;run<5;run++){
            string dir=Path.Combine(root,run.ToString());
            using(var e=new DBreezeEngine(dir))
            using(var t=e.GetTransaction()){
                for(int i=0;i<n;i++)t.Insert("t",i,Enumerable.Repeat((byte)i,32).ToArray());
                t.Commit();
            }
            long Bytes()=>Directory.EnumerateFiles(dir).Where(f=>ulong.TryParse(Path.GetFileName(f),out _)).Sum(f=>new FileInfo(f).Length);
            long before=Bytes();
            long open,rollback,commits;
            var sw=Stopwatch.StartNew();
            using(var e=new DBreezeEngine(dir))
            using(var t=e.GetTransaction()){
                if(!t.Select<int,byte[]>("t",key).Value.SequenceEqual(Enumerable.Repeat((byte)key,32)))throw new Exception("Open");
                open=sw.Elapsed.Ticks/10;
                sw.Restart();
                t.Insert("t",key,Enumerable.Repeat((byte)12,32).ToArray());
                t.Rollback();
                rollback=sw.Elapsed.Ticks/10;
                if(!t.Select<int,byte[]>("t",key).Value.SequenceEqual(Enumerable.Repeat((byte)key,32)))throw new Exception("Rollback");
                sw.Restart();
                for(int i=0;i<10;i++){
                    t.Insert("t",key,Enumerable.Repeat((byte)i,32).ToArray());
                    t.Commit();
                }
                commits=sw.Elapsed.Ticks/10;
            }
            long growth=Bytes()-before;
            using(var e=new DBreezeEngine(dir))
            using(var t=e.GetTransaction()){
                if(t.Count("t")!=(ulong)n||!t.Select<int,byte[]>("t",key).Value.SequenceEqual(Enumerable.Repeat((byte)9,32)))throw new Exception("Reopen");
            }
            if(run>=0)Console.WriteLine($"{run},{open},{rollback},{commits},{before},{growth}");
        }
    }
}
