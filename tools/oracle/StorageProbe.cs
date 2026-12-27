using DBreeze;
using DBreeze.Storage;

static class StorageProbe
{
    static string Hex(byte[] b) => b == null ? "-" : Convert.ToHexString(b);

    static void Check(bool success,string label) {
        if(!success)throw new InvalidDataException(label);
    }
    static void Replace(StorageLayer destination,DBreezeConfiguration config,TrieSettings settings) {
        string path=destination.Table_FileName;
        string source=path+".donor";
        IStorage current=destination;
        Check(current.Length==70 && current.Table_FileName==path && current.DbreezeConfiguration==config
              && current.TrieSettings.POINTER_LENGTH==settings.POINTER_LENGTH && current.StorageFixTime.Ticks>0,
              "existing table");
        Check(current.Table_Read(true,64,6).SequenceEqual(new byte[]{1,51,52,4,5,6}),"existing data");
        try { current.RestoreTableFromTheOtherTable(path); throw new InvalidDataException("same file"); }
        catch(ArgumentException) {}
        try { current.RestoreTableFromTheOtherTable(source); throw new InvalidDataException("missing file"); }
        catch(FileNotFoundException) {}
        foreach(byte seed in new byte[]{21,41}){
            IStorage donor=new StorageLayer(source,settings,config);
            try {
                donor.Table_WriteToTheEnd([0,0]);
                donor.Commit();
                donor.RecreateFiles();
                Check(donor.Length==64,"recreate");
                var ptr=donor.Table_WriteToTheEnd([seed,2,3,4,5]);
                donor.Table_WriteByOffset(0,[seed,0]);
                donor.Commit();
                donor.Table_WriteByOffset(ptr,[99,98]);
                donor.Rollback();
                Check(donor.Table_Read(false,ptr,1)[0]==seed,"single rollback");
                donor.Table_WriteByOffset(65,[101]);
                donor.TransactionalCommit();
                Check(donor.Table_Read(true,ptr,2)[1]==2 && donor.Table_Read(false,ptr,2)[1]==101,"prepared views");
                donor.TransactionalRollback();
                donor.Table_WriteByOffset(66,[12,13]);
                donor.TransactionalCommit();
                donor.TransactionalCommitIsFinished();
                Check(donor.Length==69 && Hex(donor.Table_Read(true,65,4))=="020C0D05","donor");
            }finally{ donor.Table_Dispose(); }
            if(seed==21)current.RestoreTableFromTheOtherTable(source);
            else destination.RestoreTableFromTheOtherTable(source);
            foreach(string suffix in new[]{"",".rol",".rhp"})
                Check(!File.Exists(source+suffix) && File.Exists(path+suffix),"consume donor "+suffix);
            Check(current.Length==69 && current.Table_Read(true,0,1)[0]==seed,"restored header");
            current.Table_WriteByOffset(64,[99]);
            current.Rollback();
            Console.WriteLine($"replace {seed} {current.Length} {Hex(current.Table_Read(false,64,5))}");
        }
    }

    public static void Run(string mode, string folder, ushort width)
    {
        bool memory = mode == "memory";
        var config = new DBreezeConfiguration {
            DBreezeDataFolderName = Path.GetFullPath(folder),
            Storage = memory ? DBreezeConfiguration.eStorage.MEMORY : DBreezeConfiguration.eStorage.DISK
        };
        var settings = new TrieSettings { POINTER_LENGTH = width };
        string path = Path.Combine(config.DBreezeDataFolderName,"10000001");
        Directory.CreateDirectory(config.DBreezeDataFolderName);
        if (mode is "create" or "disk" && File.Exists(path)) throw new IOException("Expected a fresh table");
        var s = new StorageLayer(path, settings, config);
        void Dump(string state) {
            Console.WriteLine($"{state} {s.Length} {Hex(s.Table_Read(false,60,32))} {Hex(s.Table_Read(true,60,32))} {Hex(s.Table_Read(false,0,4))} {Hex(s.Table_Read(true,0,4))}");
        }
        try {
            if(s.Table_FileName != path || s.TrieSettings.POINTER_LENGTH != width || s.DbreezeConfiguration != config || s.StorageFixTime.Ticks == 0)
                throw new InvalidDataException("Unexpected settings or fix time");
            if (mode is "disk" or "memory") {
                Dump("open");
                byte[] ptr = s.Table_WriteToTheEnd([1,2,3,4,5,6]);
                Console.WriteLine("ptr "+Hex(ptr));
                Dump("append");
                s.Table_WriteByOffset(ptr,[7,8]);
                s.Table_WriteByOffset(0,[10,20,30]);
                Dump("overwrite");
                s.Rollback();
                Dump("rollback");
                s.Commit();
                Dump("commit");
                s.Table_WriteByOffset(0,[40]);
                s.Table_WriteByOffset(65,[21,22]);
                s.Table_WriteToTheEnd([9,10,11]);
                Dump("tx-write");
                s.TransactionalCommit();
                Dump("tx-prepared");
                Console.WriteLine($"boundary {Hex(s.Table_Read(true,70,3))} {Hex(s.Table_Read(true,71,3))}");
                s.TransactionalRollback();
                Dump("tx-reset");
                s.Table_WriteByOffset(0,[88]);
                s.Table_WriteByOffset(65,[31,32]);
                s.Table_WriteToTheEnd([111,112,113]);
                s.TransactionalCommit();
                Dump("tx-prepared2");
                s.TransactionalCommitIsFinished();
                Dump("tx-done");
                s.Table_WriteByOffset(64,[1,2,3,4]);
                s.Table_WriteByOffset(65,[5,6]);
                s.Table_WriteByOffset(66,[7,8,9]);
                Console.WriteLine("overlay "+Hex(s.Table_Read(false,ptr,7)));
                s.Commit();
                Dump("overlay-done");
                s.RecreateFiles();
                Dump("recreated");
            } else if(mode=="replace"){
                Replace(s,config,settings);
            } else if(mode=="check-replace"){
                Check(s.Length==69 && Hex(s.Table_Read(true,64,5))=="29020C0D05"
                      && Hex(s.Table_Read(true,0,2))=="2900","reopened replacement");
                Dump(mode);
            } else if(mode=="create"){
                s.Table_WriteToTheEnd([1,2,3,4,5,6]);
                s.Table_WriteByOffset(0,[11,12,13]);
                s.Commit();
                Dump("base");
            } else if(mode=="extend" || mode=="crash"){
                Dump("base");
                s.Table_WriteByOffset(0,[41,42,43]);
                s.Table_WriteByOffset(65,[51,52]);
                s.TransactionalCommit();
                if(mode=="crash") Environment.Exit(86);
                s.TransactionalCommitIsFinished();
                Dump("extended");
            } else if(mode=="verify" || mode=="recovered"){
                Dump(mode);
                byte[] expected = mode=="verify" ? [1,51,52,4,5,6] : [1,2,3,4,5,6];
                byte[] header = mode=="verify" ? [41,42,43] : [11,12,13];
                if(s.Length!=70 || !s.Table_Read(true,64,6).SequenceEqual(expected) || !s.Table_Read(true,0,3).SequenceEqual(header))
                    throw new InvalidDataException("Incorrect storage contents");
            } else throw new ArgumentException(mode);
        } finally { s.Table_Dispose(); }
    }
}
