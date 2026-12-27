using DBreeze;
using DBreeze.Storage;
using DBreeze.Storage.RemoteInstance;

static class PartialCases {
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);

    public static void Samples(){
        using(var db=new DBreezeEngine(MemoryIsolation.Configuration()))Series("m",db);
        string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,"partial")).FullName;
        using(var disk=new DBreezeEngine(folder))Series("d",disk);
        using var remoteHandler=new RemoteTablesHandler(Path.Combine(folder,"remote"));
        using(var remote=new DBreezeRemoteEngine(new DBreezeConfiguration{
            Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=new LocalRemote(remoteHandler),
            DBreezeDataFolderName="partialdb"}))Series("r",remote);
    }
    static void CheckCommitted(string medium,DBreezeEngine db,bool child,bool append){
        string table="ctrl"+(child?"child":"main")+(append?"1":"0");
        byte[][] before=new byte[3][],after=new byte[3][];
        using(var tx=db.GetTransaction()){
            using(var t=child?tx.InsertTable(table,0,0):null){
                for(int i=0;i<3;i++){
                    if(i==2){if(child)t.Insert(i,new byte[24]);else tx.Insert(table,i,new byte[24]);}
                    byte[] data=[0,1,2,3];
                    if(child)t.Insert(i,data,out before[i]);else tx.Insert(table,i,data,out before[i]);
                }
            }
            tx.Commit();
        }
        using(var tx=db.GetTransaction()){
            using(var t=child?tx.InsertTable(table,0,0):null){
                if(append){
                    if(child)t.Technical_SetTable_OverwriteIsNotAllowed();
                    else tx.Technical_SetTable_OverwriteIsNotAllowed(table);
                }
                byte[] part=[83],full=[0,83,2,3];
                if(child){
                    t.InsertPart(0,part,1,out after[0]);
                    t.Insert(1,full,out after[1]);
                    t.InsertPart(2,part,9,out after[2]);
                }else{
                    tx.InsertPart(table,0,part,1,out after[0]);
                    tx.Insert(table,1,full,out after[1]);
                    tx.InsertPart(table,2,part,9,out after[2]);
                }
            }
            tx.Commit();
        }
        using var r=db.GetTransaction();
        using var sub=child?r.SelectTable(table,0,0):null;
        for(int i=0;i<3;i++){
            var row=child?sub.Select<int,byte[]>(i):r.Select<int,byte[]>(table,i);
            var prior=child?sub.SelectDirect<int,byte[]>(before[i]):r.SelectDirect<int,byte[]>(table,before[i]);
            if(!row.LinkToValue.SequenceEqual(after[i]))throw new InvalidDataException("Stale returned link");
            Console.WriteLine($"commit-{(child?"child":"main")} {medium} {(append?1:0)} {i} {(after[i].SequenceEqual(before[i])?1:0)} {Hex(row.Value)} {Hex(prior.Value)}");
        }
    }
    static void Series(string medium,DBreezeEngine db){
        foreach(bool child in new[]{false,true})foreach(bool append in new[]{false,true}){
            CheckCommitted(medium,db,child,append);
            string table=(child?"child":"main")+(append?"1":"0");
            using(var seed=db.GetTransaction()){
                using(var sub=child?seed.InsertTable(table,0,0):null){
                    void Put(int key,byte[] value){
                        if(child)sub.Insert(key,value);else seed.Insert(table,key,value);
                    }
                    Put(1,null);Put(2,[]);Put(3,[0,1,2,3,4,5,6,7]);Put(4,new byte[24]);Put(4,[8,7,6,5]);
                    if(append){
                        if(child)sub.Technical_SetTable_OverwriteIsNotAllowed();
                        else seed.Technical_SetTable_OverwriteIsNotAllowed(table);
                    }
                }
                seed.Commit();
            }
            foreach(int key in new[]{1,2,3,4,5})foreach(byte[] data in new byte[][]{[],[83],[97,98,99,100,101],null})
            foreach(uint pos in new uint[]{0,2,4,8,13,uint.MaxValue})for(int api=0;api<3;api++){
                using var tx=db.GetTransaction();
                using var sub=child?tx.InsertTable(table,0,0):null;
#if DBREEZE_144
                // The seed's write policy expired on Dispose. Exercise the
                // option on the actual writer of each patch.
                if(append){
                    if(child)sub.Technical_SetTable_OverwriteIsNotAllowed();
                    else tx.Technical_SetTable_OverwriteIsNotAllowed(table);
                }
#endif
                var before=child?sub.Select<int,byte[]>(key):tx.Select<int,byte[]>(table,key);
                byte[] original=before.Exists?before.LinkToValue:null;
                string result;
                try{
                    byte[] pointer=null;
                    bool updated=false;
                    if(child){
                        var t=api switch{
                            0=>sub.InsertPart(key,data,pos),
                            1=>sub.InsertPart(key,data,pos,out pointer),
                            _=>sub.InsertPart(key,data,pos,out pointer,out updated)
                        };
                        if(t!=sub)throw new InvalidDataException("Expected same child");
                    }else{
                        switch(api){
                            case 0:tx.InsertPart(table,key,data,pos);break;
                            case 1:tx.InsertPart(table,key,data,pos,out pointer);break;
                            default:tx.InsertPart(table,key,data,pos,out pointer,out updated);break;
                        }
                    }
                    var row=child?sub.Select<int,byte[]>(key):tx.Select<int,byte[]>(table,key);
                    if(!row.Exists||row.LinkToValue.Length!=8||!row.LinkToValue.Any(x=>x!=0)||
                       (api>0&&!row.LinkToValue.SequenceEqual(pointer)))throw new InvalidDataException("Link mismatch");
                    result=$"{(updated?1:0)}:{(original!=null&&original.SequenceEqual(row.LinkToValue)?1:0)}:{Hex(row.Value)}";
                }catch(ArgumentOutOfRangeException){result="!range";}
                 catch(DBreeze.Exceptions.DBreezeException e){result="!"+e.Message;}
                Console.WriteLine($"{(child?"child":"main")}{api} {medium} {(append?1:0)} {key} {Hex(data)} {pos} {result}");
            }
        }
    }

    const int Size=131072;

    public static void Run(string mode,string path){
        if(mode is not ("pair-create" or "pair-base" or "pair-edit" or "pair-verify"))
            throw new ArgumentException(mode);
        bool edit=mode=="pair-edit", changed=edit||mode=="pair-verify";
        byte[] main=Enumerable.Repeat((byte)7,Size).ToArray();
        byte[] child=Enumerable.Repeat((byte)55,Size).ToArray();
        using var db=new DBreezeEngine(Path.GetFullPath(path));
        if(mode=="pair-create"){
            using var seed=db.GetTransaction();
            seed.SynchronizeTables("t","n");
            seed.Insert("t",3,main);
            seed.Insert("t",4,123);
            using(var sub=seed.InsertTable("n",5,0)){
                sub.Insert(6,child);
                sub.Insert(7,456);
            }
            seed.Commit();
        }
        if(changed){
            using var tx=db.GetTransaction();
            if(edit)tx.SynchronizeTables("t","n");
            int i=0;
            foreach(var (pos,count) in new (int,int)[]{(4090,12),(4108,9),(4080,60),(4094,4),
                    (4103,20),(65529,8200),(70201,4300),(0,1),(Size-1,1)}){
                var data=Enumerable.Repeat((byte)(90+i++),count).ToArray();
                data.CopyTo(main,pos);
                data.CopyTo(child,pos);
                if(!edit)continue;
                tx.InsertPart("t",3,data,(uint)pos);
                using var sub=tx.InsertTable("n",5,0);
                sub.InsertPart(6,data,(uint)pos);
            }
            if(edit){
                if(Environment.GetEnvironmentVariable("DBREEZE_NET_CRASH_AT") is string checkpoint){
                    var target=typeof(DBreezeEngine).Assembly.GetType("DBreeze.Storage.DurabilityTestHooks",true)!
                        .GetField("Handler",System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.NonPublic)!;
                    target.SetValue(null,(Action<string>)(phase=>{if(phase==checkpoint)Environment.Exit(86);}));
                }
                tx.Commit();
            }
        }
        using var reader=db.GetTransaction();
        using var nested=reader.SelectTable("n",5,0);
        if(!reader.Select<int,byte[]>("t",3).Value.SequenceEqual(main)||
           !nested.Select<int,byte[]>(6).Value.SequenceEqual(child)||
           reader.Select<int,int>("t",4).Value!=123||nested.Select<int,int>(7).Value!=456)
            throw new InvalidDataException(mode);
        Console.WriteLine($"partial {Size} {(changed?"edited":"base")}");
    }
}
