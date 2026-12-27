using DBreeze;

static class SchemeProbe
{
    static readonly string[] Tables = ["orders/Я","orders/z","orders/Я/п","trash","ext/a","mirror/b","orders/Б"];
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Unexpected Scheme result");
    }

    public static void Run(string mode, string folder)
    {
        bool memory=mode=="memory";
        string main=memory? MemoryIsolation.Folder : Path.GetFullPath(folder);
        string other=Path.Combine(main,"second");
        var cfg=memory? MemoryIsolation.Configuration(): new DBreezeConfiguration {DBreezeDataFolderName=main};
        cfg.AlternativeTablesLocations.Add("mem/*","");
        if(!memory){
            cfg.AlternativeTablesLocations.Add("ext/*",other);
            cfg.AlternativeTablesLocations.Add("mirror/*",Path.Combine(other,"."));
        }
        using var e=new DBreezeEngine(cfg);
        if(memory){
            // A manually constructed Scheme has its own lifecycle in .NET.
            var separate=new Scheme(e);
            Check(separate.GetUserTableNamesStartingWith("").Count==0);
            separate.Dispose();
            separate.Dispose();
            Check(e.Scheme.GetUserTableNamesStartingWith("").Count==0);
        }
        var scheme=e.Scheme;
        string PathOf(string name)=>scheme.GetTablePathFromTableName(name);
        string Metadata(string name){
            string path=PathOf(name);
            if(path=="MEMORY"||path=="")return path;
            string expected=memory||!(name.StartsWith("ext/")||name.StartsWith("mirror/"))?main:other;
            Check(Path.GetDirectoryName(Path.GetFullPath(path))==expected);
            Check(File.Exists(path)!=memory);
            return Path.GetFileName(path);
        }
        void Snapshot(bool changed){
            foreach(string prefix in new[]{"","orders/","orders/Я","orders/z","ext/","mirror/","ghost","orders/*"})
                Console.WriteLine($"names [{prefix}] [{string.Join("|",scheme.GetUserTableNamesStartingWith(prefix))}]");
            using var tx=e.GetTransaction();
            foreach(var name in Tables.Append("missing")){
                int index=Array.IndexOf(Tables,name);
                bool present=index>=0 && (!changed || index is not (0 or 3 or 4));
                Check(scheme.IfUserTableExists(name)==present);
                string info=Metadata(name);
                Check((info!="")==present);
                if(!present)continue;
                int key=changed && index==1?0:changed && index==5?4:index;
                var row=tx.Select<int,int>(name,key);
                Check(tx.Count(name)==1 && row.Exists && row.Value==key+100);
                Console.WriteLine($"row {name} {info} {key} {row.Value}");
            }
        }
        if(mode is "create" or "memory"){
            using(var tx=e.GetTransaction()){
                tx.SynchronizeTables(Tables);
                for(int i=0;i<Tables.Length;i++)tx.Insert(Tables[i],i,i+100);
                tx.Commit();
            }
            if(memory){
                using var tx=e.GetTransaction();
                tx.Insert("mem/item",1,77);
                tx.Commit();
                Check(PathOf("mem/item")=="MEMORY");
            }
            Snapshot(false);
            if(!memory)return;
        }
        if(mode=="verify"){Snapshot(true);return;}
        if(mode is not ("memory" or "edit"))throw new ArgumentException();
        foreach(var pair in new[]{("orders/z","orders/z"),("",""),("missing","orders/z"),("missing","mem/x")}){
            scheme.RenameTable(pair.Item1,pair.Item2);
        }
        scheme.DeleteTable("missing");
        if(!memory){
            bool rejected=false;
            try{scheme.RenameTable("orders/Я","mem/x");}
            catch(DBreeze.Exceptions.DBreezeException err){rejected=err.Message=="User table \"orders/Я\" rename failed!";}
            Check(rejected);
            Console.WriteLine("route change rejected");
        }
        // Open only the destinations before replacing them.
        using(var tx=e.GetTransaction()){
            Check(tx.Count("orders/z")==1 && tx.Count("mirror/b")==1);
        }
        string[] gone=[PathOf("orders/z"),PathOf("mirror/b"),PathOf("trash")];
        scheme.RenameTable("orders/Я","orders/z");
        scheme.RenameTable("ext/a","mirror/b");
        scheme.DeleteTable("trash");
        scheme.DeleteTable("trash");
        if(!memory)foreach(var path in gone)foreach(string suffix in new[]{"",".rol",".rhp"})Check(!File.Exists(path+suffix));
        Snapshot(true);
    }
}
