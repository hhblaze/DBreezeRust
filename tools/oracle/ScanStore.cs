using DBreeze;
using DBreeze.Storage;
using DBreeze.Storage.RemoteInstance;

sealed class ScanStore : IDisposable {
    readonly RemoteTablesHandler handler;
    public DBreezeEngine Engine { get; }

    public ScanStore(string path) {
        if(path=="memory"){
            Engine=new DBreezeEngine(MemoryIsolation.Configuration());
        }else if(path.StartsWith("remote=",StringComparison.Ordinal)){
            string root=Directory.CreateDirectory(path[7..]).FullName;
            handler=new RemoteTablesHandler(root);
            Engine=new DBreezeRemoteEngine(new DBreezeConfiguration{
                DBreezeDataFolderName="scan",
                Storage=DBreezeConfiguration.eStorage.RemoteInstance,
                RICommunicator=new LocalRemote(handler)
            });
        }else if(path.StartsWith("mixed=",StringComparison.Ordinal)){
            var cfg=new DBreezeConfiguration{DBreezeDataFolderName=Path.GetFullPath(path[6..])};
            // Place one merge participant and the nested owner in memory.
            foreach(string name in new[]{"b","parent","owner","m2","m11","m13","m15","m17","m19","m21"})
                cfg.AlternativeTablesLocations.Add(name,"");
            for(int i=0;i<8;i++){
                cfg.AlternativeTablesLocations.Add($"s{i}b","");
                cfg.AlternativeTablesLocations.Add($"s{i}p","");
            }
            Engine=new DBreezeEngine(cfg);
        }else{
            Engine=new DBreezeEngine(path);
        }
    }

    public void CheckMixed(string path,string disk,string memory){
        if(!path.StartsWith("mixed=",StringComparison.Ordinal))return;
        if(!File.Exists(Engine.Scheme.GetTablePathFromTableName(disk))||
            Engine.Scheme.GetTablePathFromTableName(memory)!="MEMORY")
            throw new InvalidDataException($"Expected disk {disk}, memory {memory}");
    }

    public void Dispose(){
        try{Engine.Dispose();}
        finally{handler?.Dispose();}
    }
}
