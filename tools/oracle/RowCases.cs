using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.Storage;
using DBreeze.Storage.RemoteInstance;

static class RowCases {
    static int Bit(bool flag)=>flag?1:0;
    static string Hex(byte[] value)=>value==null?"-":value.Length>32?
        $"#{value.Length}:{value[0]}:{value[^1]}":"x"+Convert.ToHexString(value);
    static string Show(LTrieRow r)=>
        $"{Bit(r.Exists)}:{Hex(r.Key)}:{Hex(r.LinkToValue)}:{Bit(r.ValueIsReadOut)}:{Hex(r.Value)}:{r.ValueStartPointer}:{r.ValueFullLength}";
    static string Read(Func<byte[]> operation){
        try{return Hex(operation());}
        catch(Exception e) when (e is NullReferenceException or OverflowException or InvalidOperationException or ArgumentOutOfRangeException){
            return e.GetType().Name;
        }
    }

    static void Slots(string medium,DBreezeEngine engine) {
        const uint wrap=1u<<26;
        const string name="slots";
        void Write(uint slot,string value){
            using var tx=engine.GetTransaction();
            using(var t=tx.InsertTable<int>(name,1,slot)){
                t.Insert<int,string>(3,value);
                using var deep=t.GetTable<int>(7,slot);
                deep.Insert<int,string>(4,value+"-deep");
            }
            tx.Commit();
        }
        Write(0,"original");
        Write(2,"other");
        foreach(bool edit in new[]{false,true}){
            if(edit){
#if DBREEZE_144
                foreach (uint index in new[]{wrap, 2*wrap+2}) {
                    try { Write(index,"invalid"); throw new InvalidDataException("Accepted oversized slot"); }
                    catch (ArgumentOutOfRangeException e) when (e.ParamName == "tableIndex") {}
                }
                Write(0,"edited");
                Write(2,"third");
#else
                Write(wrap,"edited");
                Write(2*wrap+2,"third");
#endif
            }
            foreach(bool lazy in new[]{false,true}){
                using var tx=engine.GetTransaction();
                tx.ValuesLazyLoadingIsOn=lazy;
                foreach(uint index in new uint[]{0,1,2,3,wrap-1,wrap,wrap+2,wrap*2,wrap*3+2,wrap*63,wrap*63+2,uint.MaxValue}){
                    var row=tx.Select<int,byte[]>(name,1);
                    row.PrintOut();
                    row.PrintOut(null);
                    using var viaRow=row.GetTable(index);
                    using var first=tx.SelectTable<int>(name,1,index);
                    using var deep=first.GetTable<int>(7,index);
                    var item=first.Select<int,byte[]>(7);
                    using var last=item.GetTable(index);
                    string ShowChild(DBreeze.DataTypes.NestedTable t,int k)=>$"{t.Count()}/{t.Select<int,string>(k).Value??"-"}";
                    Console.WriteLine($"slots {medium}{Bit(edit)}{Bit(lazy)} {index} {ShowChild(viaRow,3)} {ShowChild(first,3)} {ShowChild(deep,4)} {ShowChild(last,4)}");
                }
            }
        }
    }

    static void Children(string id,LTrie tree) {
        tree.Add([1],new byte[192]);
        tree.Add([2],null);
        tree.Add([3],[0,0,0]);
        foreach(uint slot in new uint[]{0,2}){
            byte[] key=[1];
            using var child=tree.GetTable(tree.GetKey(key,false,true),ref key,slot,tree,true,false);
            child.Insert<int,string>(3,slot==0?"one":"three");
        }
        tree.Commit();
        foreach(bool cache in new[]{false,true})foreach(bool lazy in new[]{false,true})for(byte key=0;key<=3;key++){
            foreach(uint slot in new uint[]{0,1,2,3,1u<<26,(1u<<26)+2,uint.MaxValue}){
                var raw=tree.GetKey([key],cache,lazy);
                var row=new DBreeze.DataTypes.Row<byte,byte[]>(raw,tree,cache);
                string Get(){
                    using var child=row.GetTable(slot);
                    return $"{child.Count()}/{child.Select<int,string>(3).Value??"-"}";
                }
                string State()=>$"{Bit(raw.ValueIsReadOut)}/{Math.Sign(raw.ValueStartPointer)}/{raw.ValueFullLength}";
                var first=Get();
                string state=State();
                var loaded=row.Value;
                var next=Get();
                Console.WriteLine($"typed-child {id}{Bit(cache)}{Bit(lazy)}{key} {slot} {first} {state} {loaded?.Length??-1} {next} {State()}");
            }
        }
    }

    static void BlockRows(string id,LTrie tree) {
        byte[] New(byte[] bytes){
            byte[] key=null;
            return tree.InsertDataBlock(ref key,ref bytes);
        }
        byte[] first=New([0,4,128,0,0,7,2,1,1]), inner=New(first);
        byte[] empty=New(New([0,0]));
        byte[] block=New([8,9,10]);
        tree.Add([1],inner);
        tree.Add([2],[8,9,10,..inner]);
        tree.Add([3],null);
        tree.Add([4],[]);
        tree.Add([5],empty);
        tree.Add([6],new byte[16]);
        tree.Add([7],block);
        tree.Add([8],New(null));
        tree.Add([9],[1,2]);
        tree.Commit();
        foreach(bool cache in new[]{false,true})foreach(bool lazy in new[]{false,true})for(byte key=0;key<=9;key++){
            uint offset=key==2?3u:0u;
            string tag=$"{id}{Bit(cache)}{Bit(lazy)}{key}";
            foreach(uint start in new uint[]{offset,offset+1,offset+15,offset+16,offset+17,int.MaxValue,uint.MaxValue}){
                var raw=tree.GetKey([key],cache,lazy);
                var row=new DBreeze.DataTypes.Row<byte,byte[]>(raw,tree,cache);
                var dynamic=Read(()=>row.GetDataBlock(start));
                var fixedBytes=Read(()=>row.GetDataBlockWithFixedAddress<byte[]>(start));
                string after=Show(raw);
                var loaded=Read(()=>row.Value);
                var next=Read(()=>row.GetDataBlock(start));
                var nextFixed=Read(()=>row.GetDataBlockWithFixedAddress<byte[]>(start));
                Console.WriteLine($"typed-block {tag} {start} {dynamic} {fixedBytes} {after} {loaded} {next} {nextFixed} {Show(raw)}");
            }
            if(key is 0 or 1 or 3 or 4 or 5 or 6 or 8 or 9){
                var raw=tree.GetKey([key],cache,lazy);
                var row=new DBreeze.DataTypes.Row<byte,byte[]>(raw,tree,cache);
                string Get(){
                    var v=row.ObjectGet<byte[]>();
                    return v==null?"null":Hex(v.Entity);
                }
                string result=Get();
                string state=Show(raw);
                var loaded=Read(()=>row.Value);
                Console.WriteLine($"typed-object {tag} {result} {state} {loaded} {Get()} {Show(raw)}");
            }
        }
    }

    static void Typed(LTrie tree,string tag,bool cache){
        static string Num(Func<int> f){
            try{return f().ToString();}
            catch(Exception e) when(e is ArgumentException or IndexOutOfRangeException or NullReferenceException){return e.GetType().Name;}
        }
        foreach(bool lazy in new[]{false,true}){
            for(byte key=0;key<=5;key++){
                string id=tag+Bit(lazy)+key;
                LTrieRow Make()=>key==0?null:tree.GetKey([key],cache,lazy);
                string ShowRaw(LTrieRow raw)=>raw==null?"null":Show(raw);
                var raw=Make();
                var row=new DBreeze.DataTypes.Row<byte,byte[]>(raw,tree,cache);
                var original=ShowRaw(raw);
                string link=Hex(row.LinkToValue);
                var name=row.TableName==null?"-":row.TableName;
                row.TableName="A\0🌍";
                Console.WriteLine($"typed {id} {Bit(row.Exists)} {row.Key} {link} {name} {row.TableName.Length} {original}");
                row.TableName=null;
                foreach(uint start in new uint[]{0,1,2,3,4,0x80000000,uint.MaxValue}){
                    foreach(uint length in new uint[]{0,1,2,uint.MaxValue}){
                        var src=Make();
                        var r=new DBreeze.DataTypes.Row<byte,byte[]>(src,tree,cache);
                        var before=Read(()=>r.GetValuePart(start,length));
                        string initial=ShowRaw(src);
                        var full=Read(()=>r.Value);
                        string loaded=ShowRaw(src);
                        var after=Read(()=>r.GetValuePart(start,length));
                        Console.WriteLine($"typed-part {id} {start}/{length} {before} {initial} {full} {loaded} {after} {ShowRaw(src)}");
                    }
                    var source=Make();
                    var suffix=new DBreeze.DataTypes.Row<byte,byte[]>(source,tree,cache);
                    var first=Read(()=>suffix.GetValuePart(start));
                    string state=ShowRaw(source);
                    var value=Read(()=>suffix.Value);
                    var next=Read(()=>suffix.GetValuePart(start));
                    Console.WriteLine($"typed-suffix {id} {start} {first} {state} {value} {next} {ShowRaw(source)}");
                }
                var typed=new DBreeze.DataTypes.Row<byte,int>(raw,tree,cache);
                var beforePrint=ShowRaw(raw);
                typed.PrintOut();
                Console.WriteLine($"typed-print {id} - {beforePrint} {ShowRaw(raw)}");
                foreach(var text in new string[]{null,"","a\0🌍"}){
                    typed.PrintOut(text);
                    Console.WriteLine($"typed-print {id} {text?.Length??-1} {beforePrint} {ShowRaw(raw)}");
                }
                var asInt=Num(()=>typed.Value);
                var changed=ShowRaw(raw);
                if(raw!=null){raw.Key=[17];raw.Value=[128,0,0,3];raw.ValueIsReadOut=true;}
                string second=Num(()=>typed.Value);
                string third=Hex(row.Value);
                Console.WriteLine($"typed-convert {id} {asInt} {changed} {second} {third} {typed.Key} {row.Key} {Bit(row.TableName==null)}");
                if(raw==null)continue;
                var setter=Read(()=>{raw.LinkToValue=null;return [];});
                var nullLink=Read(()=>row.LinkToValue);
                Console.WriteLine($"typed-link {id} - {setter} {nullLink} {Bit(row.Exists)} {Bit(raw.Exists)}");
                foreach(int len in new[]{0,1,5,8,9,16}){
                    raw.LinkToValue=new byte[len];
                    var empty=Read(()=>row.LinkToValue);
                    if(len>0)raw.LinkToValue=Enumerable.Repeat((byte)77,len).ToArray();
                    var assigned=Read(()=>row.LinkToValue);
                    Console.WriteLine($"typed-link {id} {len} {empty} {assigned} {Bit(row.Exists)} {Bit(raw.Exists)}");
                }
            }
        }
        if(tag=="m50"){
            var original=tree.GetKey([2],false,true);
            var row=new DBreeze.DataTypes.Row<byte,int>(original,tree,false);
            row.PrintOut();
            row.PrintOut(null);
            Console.WriteLine($"typed-print {tag} {Show(original)}");
        }
    }

    static void Constructor(LTrie tree,string phase){
        int calls=0;
        var saved=DBreeze.Utils.CustomSerializator.ByteArrayDeSerializator;
        try{
            foreach(int mode in new[]{0,1,2,3}){
                object Convert(byte[] bytes,Type t){
                    calls++;
                    if(mode==2)return null;
                    if(mode==3)return new object();
                    if(t==typeof(byte))return (byte)42;
                    if(t==typeof(int)||t==typeof(int?))return 42;
                    if(t==typeof(string))return "ok";
                    if(t==typeof(long))return 42L;
                    return bytes;
                }
                foreach(bool cache in new[]{false,true})
                foreach(bool lazy in new[]{false,true})
                foreach(int i in new[]{0,1,2,3,4,5}){
                    void Test<T>(string name){
                        calls=0;
                        DBreeze.Utils.CustomSerializator.ByteArrayDeSerializator=mode==0?null:Convert;
                        string result;
                        LTrieRow raw=i==0?null:tree.GetKey([(byte)i],cache,lazy);
                        if(i==2)raw.Key=null;
                        if(i==3)raw.Key=[];
                        if(i==4)raw.Key=[128,0,0,12];
                        string Attempt(Func<string> read){
                            try{return read();}
                            catch(Exception e) when (e is DBreeze.Exceptions.DBreezeException or
                                InvalidCastException or NullReferenceException or IndexOutOfRangeException or ArgumentException){
                                return e.GetType().Name;
                            }
                        }
                        result=Attempt(()=>{
                            var row=new DBreeze.DataTypes.Row<T,T>(raw,cache?tree:null,cache);
                            string prefix=$"{Bit(row.Exists)} {Hex(ConvertBackProbe.Raw(row.Key))} {calls}";
                            string first=Attempt(()=>Hex(ConvertBackProbe.Raw(row.Value)));
                            DBreeze.Utils.CustomSerializator.ByteArrayDeSerializator=null;
                            string again=Attempt(()=>Hex(ConvertBackProbe.Raw(row.Value)));
                            return $"{prefix} {first} {again} {Bit(raw?.ValueIsReadOut==true)}";
                        });
                        Console.WriteLine($"typed-registry {phase} {mode} {Bit(cache)}{Bit(lazy)}{i} {name} {result} {calls}");
                    }
                    Test<int>("int");Test<byte>("byte");Test<string>("string");Test<int?>("nullable");Test<long>("long");Test<byte[]>("bytes");
                }
            }
        }finally{DBreeze.Utils.CustomSerializator.ByteArrayDeSerializator=saved;}
    }

    public static void Run(){
        // 1.144 registers built-in converters on first access, before an
        // engine exists. Keep the old initialization check for the archive.
        var cfg=MemoryIsolation.Configuration();
        using var cold=new LTrie(new StorageLayer(Path.Combine(MemoryIsolation.Folder,"cold"),new TrieSettings(),cfg));
        cold.Add([1],[10]);
        cold.Add([2],null);
        cold.Add([3],[]);
        cold.Add([4],[128,0,0,5]);
        cold.Commit();
        Constructor(cold,"cold");
        var probe=cold.GetKey([1],true,true);
#if DBREEZE_144
        if(new DBreeze.DataTypes.Row<byte,byte[]>(probe,cold,true).Key!=1)
            throw new InvalidDataException("Byte conversion before engine initialization");
#else
        try{
            _=new DBreeze.DataTypes.Row<byte,byte[]>(probe,cold,true);
            throw new InvalidDataException("Review direct constructor before engine initialization");
        }
        catch(DBreeze.Exceptions.DBreezeException ex) when (ex.Message.Contains("Unsupported data type \"System.Byte\"")) {}
#endif
        using var engine=new DBreezeEngine(MemoryIsolation.Configuration());
        if(new DBreeze.DataTypes.Row<byte,byte[]>(probe,cold,true).Key!=1)
            throw new InvalidDataException("Byte conversion after engine initialization");
        Constructor(cold,"open");
        Slots("m",engine);
        string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,"slots")).FullName;
        using(var disk=new DBreezeEngine(folder))Slots("d",disk);
        using var remoteHandler=new RemoteTablesHandler(Path.Combine(folder,"remote"));
        using(var remote=new DBreezeRemoteEngine(new DBreezeConfiguration{
            Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=new LocalRemote(remoteHandler),
            DBreezeDataFolderName="slotdb"}))Slots("r",remote);
        var kid=new LTrieSetupKidResult();
        void Dump()=>Console.WriteLine($"kid {Bit(kid.IterateFurther)} {Hex(kid.KeyOldKid)} {Hex(kid.ValPtrOldKid)} {Hex(kid.ValueLink)}");
        Dump();
        foreach(byte[] bytes in new byte[][]{[],[0],[1,2],null}){
            kid.IterateFurther=!kid.IterateFurther;
            kid.KeyOldKid=bytes;
            kid.ValPtrOldKid=bytes?.Reverse().ToArray();
            kid.ValueLink=bytes?.Append((byte)255).ToArray();
            Dump();
        }
        foreach(string medium in new[]{"m","d","r"})
            for(ushort width=1;width<=8;width++) Exercise(medium,width);
    }

    static void RootFields(string id,string phase,LTrie tree){
        string Value(Func<string> f){
            try{return f();}
            catch(NullReferenceException){return "null";}
        }
        string Link(byte[] bytes)=>bytes==null?"-":$"{bytes.Length}/{Bit(bytes.Any(b=>b!=0))}";
        string Fields(LTrieRootNode root)=>$"{Bit(root.Tree==tree)}/{root.RecordsCount}/{Hex(root.EmptyPointer)}/{Link(root.LinkToZeroNode)}";
        var first=new LTrieRootNode(tree);
        string missing=Value(()=>Fields(new LTrieRootNode(null)));
        Console.WriteLine($"root-fields {id} {phase} {missing} {Fields(first)}");
        foreach(ulong count in new ulong[]{0,1,1UL<<32,ulong.MaxValue}){
            foreach(byte[] slot in new byte[][]{null,[],[0],[1],[2,3,4],new byte[8]}){
                var root=new LTrieRootNode(tree);
                root.EmptyPointer=slot;
                root.LinkToZeroNode=slot;
                root.RecordsCount=count;
                var row=new LTrieRow(root);
#if DBREEZE_144
                // EmptyPointer normally belongs to the tree and is never null.
                // Check the deliberately damaged root separately, then give
                // the row a null link through the supported public setter.
                if (slot == null) {
                    if (Value(() => Hex(row.LinkToValue)) != "null")
                        throw new InvalidDataException("Review null EmptyPointer");
                    row.LinkToValue = null;
                }
#endif
                string echo=$"{Fields(root)} {Bit(row.Root==root)} {Bit(row.Exists)} {Hex(row.LinkToValue)}";
                root.Tree=null;
                string error=Value(()=>Bit(row.Root==root).ToString());
                root.Tree=tree;
                Console.WriteLine($"root-changes {id} {phase} {echo} {error} {tree.Count(root)} {Bit(row.Root==root)}");
            }
        }
        if(Fields(first)!=Fields(new LTrieRootNode(tree)))throw new InvalidDataException("Root fields escaped");
    }

    static void Lifetimes(string id,LTrie tree) {
        RootFields(id,"empty",tree);
        tree.Add([1],[10,11,12,13]);
        tree.Add([2],null);
        tree.Add([3],[]);
        tree.Add([4],[17]);
        tree.Commit();
        var rows=new List<(string name,LTrieRow row,LTrieRootNode root,bool cache)>();
        foreach(bool source in new[]{false,true})foreach(bool lazy in new[]{false,true})
        foreach(bool cache in new[]{false,true})foreach(byte key in new byte[]{1,2,3,4,5})
        foreach(bool redirect in new[]{false,true}){
            var row=tree.GetKey([key],source,lazy);
            if(redirect) row.LinkToValue=tree.GetKey([4],true,true).LinkToValue;
            rows.Add(($"{Bit(source)}{Bit(lazy)}{Bit(cache)}{key}{Bit(redirect)}",row,row.Root,cache));
        }
        void Report(string phase){
            RootFields(id,phase,tree);
            foreach(var (name,row,root,cache) in rows){
                string Show(Func<string> f){
                    try{return f();}
                    catch(DBreeze.Exceptions.DBreezeException e) when (e.Message.Contains("links are not actual")){return "stale";}
                }
                string State()=>$"{Bit(row.ValueIsReadOut)}/{row.ValueFullLength}/{Math.Sign(row.ValueStartPointer)}";
                string head=Show(()=>$"{Bit(row.Root==root && root.Tree==tree)}/{row.Root.RecordsCount}/{row.Root.EmptyPointer.Length}/{Bit(row.Root.LinkToZeroNode.Any(b=>b!=0))}");
                string exists=Show(()=>Bit(row.Exists).ToString());
                string link=Show(()=>Bit(row.LinkToValue.Any(b=>b!=0)).ToString());
                string before=State();
                string part=Show(()=>Hex(row.GetPartialValue(1,2,cache)));
                string mid=State();
                string full=Show(()=>Hex(row.GetFullValue(cache)));
                Console.WriteLine($"lifetime {id} {name} {phase} {head} {exists} {link} {before} {part} {mid} {full} {State()}");
            }
        }
        Report("seed");
        tree.Add([1],[20,21,22,23]);tree.Add([4],[27]);
        Report("draft");
        tree.ITRCommit();
        Report("prepare");
        tree.ITRRollBack();
        Report("rollback");
        tree.Add([1],[30,31,32,33]);tree.Add([4],[37]);
        tree.Commit();
        Report("commit");
        tree.Add([1],[40,41]);tree.Add([4],[47]);
        tree.Commit();
        Report("short");
        tree.RemoveAll(false);
        tree.Commit();
        Report("clear");
        tree.RemoveAll(true);
        Report("recreate");
        tree.Add([1],[50,51,52,53]);tree.Commit();
        Report("new");
    }
    static void DirectParents(string id,string path,DBreezeConfiguration cfg,ushort width){
        const uint wrap=1u<<26;
        string Result(Func<string> fn){
            try{return fn();}
            catch(Exception e) when (e.Message.StartsWith("LTrie init failed:")){return "init";}
            catch(Exception e){return e.GetType().Name;}
        }
        Console.WriteLine($"raw-init {id} null {Result(()=>{using var invalid=new LTrie(null);return "ok";})}");
        for(int pass=0;pass<2;pass++){
            IStorage store=new StorageLayer(path,new TrieSettings{POINTER_LENGTH=width},cfg);
            using var tree=new LTrie(store);
            var view=tree.GetTrieReadNode(out long version);
            Console.WriteLine($"raw-init {id} {pass} {Bit(tree.TableName==null)} {Bit(version==tree.DtTableFixed&&version>0)} {tree.Count(true)} {tree.Count(false)} {tree.Count(view)} {Bit(view is LTrieRootNode)}");
            if(pass==1)break;
            tree.Add([1],new byte[128]);tree.Add([2],null);tree.Add([3],[0,0]);tree.Commit();
            void Look(string phase){
                foreach(bool source in new[]{false,true})foreach(bool lazy in new[]{false,true})
                foreach(bool cache in new[]{false,true})foreach(bool master in new[]{false,true})
                foreach(byte k in new byte[]{1,2,3,4})
                foreach(uint slot in new uint[]{0,1,2,wrap-1,wrap,wrap+1,2*wrap,63*wrap+1,uint.MaxValue}){
                    byte[] key=[k];
                    var row=tree.GetKey(key,source,lazy);
                    string State()=>$"{Bit(row.ValueIsReadOut)}/{row.ValueFullLength}/{Math.Sign(row.ValueStartPointer)}";
                    string before=State();
                    string read=Result(()=>{
                        using var child=tree.GetTable(row,ref key,slot,master?tree:null,false,cache);
                        return $"{Bit(child.ValuesLazyLoadingIsOn)}/{child.Count()}/{child.Select<int,string>(3).Value??"-"}";
                    });
                    Console.WriteLine($"raw-get {id} {phase} {Bit(source)}{Bit(lazy)}{Bit(cache)}{Bit(master)} {k} {slot} {before} {read} {State()}");
                }
            }
            Look("empty");
            if(width==5){
                foreach((byte k,uint index) in new (byte,uint)[]{(1,wrap),(1,wrap+1),(2,2*wrap+1),(3,2),(4,63*wrap)}){
                    byte[] key=[k];
#if DBREEZE_144
                    if(index>=wrap){
                        try {
                            using var bad=tree.GetTable(tree.GetKey(key,false,true),ref key,index,null,true,false);
                            throw new InvalidDataException("Accepted oversized raw slot");
                        } catch(ArgumentOutOfRangeException e) when (e.ParamName=="tableIndex") {}
                    }
                    uint slot=index%wrap;
#else
                    uint slot=index;
#endif
                    using(var child=tree.GetTable(tree.GetKey(key,false,true),ref key,slot,null,true,false)){
                        child.Insert<int,string>(3,"t"+k+"-"+index);
                    }
                    Console.WriteLine($"raw-insert {id} {k} {index} {tree.GetKey(key,false,true).GetFullValue(false).Length}");
                }
                tree.Commit();
                Look("insert");
                foreach(uint slot in new uint[]{(1u<<25)-1,1u<<25,wrap-1,uint.MaxValue}){
                    byte[] key=[9];
                    tree.Add([8],[1]);
                    string read=Result(()=>{
                        using var child=tree.GetTable(tree.GetKey(key,false,true),ref key,slot,tree,true,false);
                        return child.Count().ToString();
                    });
                    Console.WriteLine($"raw-limit {id} {slot} {read} {Bit(tree.GetKey([8],false,true).Exists)} {Bit(tree.GetKey(key,false,true).Exists)}");
                    tree.RollBack();
                }
            }
        }
    }
    static void Exercise(string medium,ushort width){
        bool remote=medium=="r";
        string id=medium+width;
        string folder=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,id)).FullName;
        using var handler=remote?new RemoteTablesHandler(folder):null;
        string path=remote?"db/10000001":Path.Combine(folder,"10000001");
        var cfg=new DBreezeConfiguration{
            Storage=remote?DBreezeConfiguration.eStorage.RemoteInstance:
                medium=="m"?DBreezeConfiguration.eStorage.MEMORY:DBreezeConfiguration.eStorage.DISK,
            RICommunicator=remote?new LocalRemote(handler):null,
            DBreezeDataFolderName=folder,
        };
        DirectParents(id,path+"6",cfg,width);
        if(width>=2){
            using var saved=new LTrie(new StorageLayer(path+"7",new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="saved"};
            Lifetimes(id,saved);
        }
        if(width>=2){
            using var blocks=new LTrie(new StorageLayer(path+"8",new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="blocks"};
            BlockRows(id,blocks);
        }
        if(width==5){
            using var parent=new LTrie(new StorageLayer(path+"9",new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="parent"};
            Children(id,parent);
        }
        using var tree=new LTrie(new StorageLayer(path,new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="raw"};
        tree.Add([1],[10,11,12]);tree.Add([1,1],[20]);tree.Add([2],[30,31,32]);tree.Add([3],null);tree.Add([4],[]);
        if(width>=2){
            tree.Add([6],Enumerable.Range(0,5000).Select(n=>(byte)n).ToArray());
            tree.Add([7],new byte[611]);
        }
        tree.Commit();
        if(width>=2){
            tree.Add([7],Enumerable.Range(0,503).Select(n=>(byte)(n*7)).ToArray());
            tree.Commit();
        }
        var root=(LTrieRootNode)tree.GetTrieReadNode(out _);
        var link=tree.GetKey([2],true,true).LinkToValue;
        var empty=new LTrieRow(root);
        Console.WriteLine($"init {id} {Bit(ReferenceEquals(root,empty.Root))} {Show(empty)}");
        void Set(LTrieRow row,byte[] bytes){
            string result=Read(()=>{row.LinkToValue=bytes;return [];});
            Console.WriteLine($"links {id} {result} {Show(row)}");
        }
        foreach(var row in new[]{empty,tree.GetKey([2],true,true)}){
            Set(row,null);
            foreach(int n in Enumerable.Range(0,11).Concat(Enumerable.Range(65534,13)).Append(131074)){
                var tmp=new byte[n];Set(row,tmp);
                if(n==0)continue;
                tmp[^1]=1;Set(row,tmp);
                tmp[0]=1;Set(row,tmp);
                Array.Clear(tmp);
                Console.WriteLine($"alias {id} {Show(row)}");
            }
        }
        foreach(bool cache in new[]{false,true}){
            string tag=id+Bit(cache);
            Typed(tree,tag,cache);
            void Value(string group,string action,LTrieRow row){
                string initial=Show(row);
                string value=Read(()=>row.GetFullValue(cache));
                Console.WriteLine($"{group} {tag} {action} {initial} {value} {Show(row)}");
            }
            void Parts(string group,string action,Func<LTrieRow> make){
                Value(group,action,make());
                foreach(uint start in new uint[]{0,1,2,3,4,uint.MaxValue})
                    foreach(uint length in new uint[]{0,1,2,uint.MaxValue}){
                        var r=make();
                        string initial=Show(r);
                        string part=Read(()=>r.GetPartialValue(start,length,cache));
                        string next=Show(r);
                        string full=Read(()=>r.GetFullValue(cache));
                        Console.WriteLine($"{group} {tag} {action}/{start}/{length} {initial} {part} {next} {full} {Show(r)}");
                    }
            }
            foreach(byte key in new byte[]{1,2,3,4,5}){
                byte[] ptr=tree.GetKey([key],true,true).LinkToValue;
                Parts("fresh",$"{key}",()=>new LTrieRow(root){LinkToValue=ptr});
                foreach(bool lazy in new[]{false,true}){
                    Parts("point",$"{key}{Bit(lazy)}",()=>tree.GetKey([key],cache,lazy));
                    var original=tree.GetKey([key],cache,lazy);
                    original.LinkToValue=link;
                    Value("replace",$"{key}{Bit(lazy)}",original);
                    original.ValueIsReadOut=false;
                    Value("replace","unload",original);
                    original.ValueStartPointer=-1;
                    Value("replace","reset",original);
                }
            }
            if(width>=2)foreach(byte key in new byte[]{6,7}){
                byte[] ptr=tree.GetKey([key],true,true).LinkToValue;
                foreach(uint start in new uint[]{0,99,500,502,503,4078,4998,5000,5001})
                    foreach(uint length in new uint[]{0,1,7,32}){
                        var r=new LTrieRow(root){LinkToValue=ptr};
                        string part=Read(()=>r.GetPartialValue(start,length,cache));
                        string state=Show(r);
                        var value=r.GetFullValue(cache);
                        if(!value.SequenceEqual(Enumerable.Range(0,key==6?5000:503).Select(n=>(byte)(key==6?n:n*7))))
                            throw new InvalidDataException("Full payload differs from original");
                        Console.WriteLine($"large {tag} {key}/{start}/{length} {part} {state} {value.Length} {Show(r)}");
                    }
            }
            foreach(byte[] bytes in new byte[][]{null,[],[1,2,3]}){
                Parts("loaded",Hex(bytes),()=>new LTrieRow(root){
                    Key=bytes,Value=bytes,ValueIsReadOut=true,ValueStartPointer=99,ValueFullLength=5
                });
            }
            var other=tree.GetKey([2],cache,true);
            foreach(byte key in new byte[]{1,2,3,4}){
                Parts("redirect",$"{key}",()=>{
                    var row=tree.GetKey([key],cache,true);
                    row.Key=null;row.Value=[9];
                    row.ValueStartPointer=other.ValueStartPointer+1;
                    row.ValueFullLength=2;
                    return row;
                });
            }
            foreach(bool lookup in new[]{false,true}){
                var row=tree.GetKey([2],lookup,true);
                row.LinkToValue=tree.GetKey([1],lookup,true).LinkToValue;
                Value("epoch",$"{Bit(lookup)}",row);
                row.ValueStartPointer=-1;
                Value("epoch","reset",row);
                row.LinkToValue=link;
                Value("epoch","again",row);
            }
        }
    }
}
