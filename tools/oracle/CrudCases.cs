using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.Storage;
using DBreeze.Exceptions;

static class CrudCases {
    static int Bit(bool b)=>b?1:0;
    static string Hex(byte[] value)=>value==null?"-":value.Length>32?$"#{value.Length}":"x"+Convert.ToHexString(value);
    static string Size(byte[] p)=>p==null?"-":$"{p.Length}.{Bit(p.Any(x=>x!=0))}";
    static string Describe(Exception e)=>e switch{
        DBreezeException db=>db.Message,
        _=>e.GetType().Name
    };

    static void Seed(LTrie tree){
        tree.Add([], [10]);tree.Add([1],[20,21,22]);tree.Add([1,2],[30,31]);
        tree.Add([2],null);tree.Add([3],[]);
        tree.Commit();
    }
    static string Rows(LTrie tree,bool cache){
        return string.Join(",",tree.IterateForward(cache,true).Select(r=>Hex(r.Key)+"="+Hex(r.GetFullValue(cache))));
    }
    static string State(LTrieRow r,bool cache){
        string initial=$"{Hex(r.Key)}/{Bit(r.Exists)}/{Bit(r.ValueIsReadOut)}/{Hex(r.Value)}/{Math.Sign(r.ValueStartPointer)}/{r.ValueFullLength}";
        return $"{initial}/{Hex(r.GetFullValue(cache))}/{Math.Sign(r.ValueStartPointer)}/{r.ValueFullLength}";
    }

    // Standalone blocks avoid depending on the placement of trie nodes.
    static void Blocks(string id,ushort width,DBreezeConfiguration cfg,ref long number){
        var storage=new StorageLayer(Path.Combine(MemoryIsolation.Folder,(++number).ToString()),
            new TrieSettings {POINTER_LENGTH=width},cfg);
        using var tree=new LTrie(storage){TableName="blocks"};
        byte[] nil=null, six=[1,2,3,4,5,6];
        byte[] original=tree.InsertDataBlock(ref nil,ref six);
        tree.Commit();
        Console.WriteLine($"block-header {id} {Convert.ToHexString(storage.Table_Read(true,0L,64))}");
        string Value(byte[] address,bool cache){
            try{return Hex(tree.SelectDataBlock(ref address,cache));}
            catch(ArgumentOutOfRangeException){return "!range";}
            catch(ArgumentException){return "!argument";}
        }
        void Read(string tag,byte[] addr){
            Console.WriteLine($"select-block {id} {tag} {Hex(addr)} {Value(addr,false)} {Value(addr,true)}");
        }
        static byte[] With(byte[] addr,int index,byte value){
            byte[] copy=addr.ToArray();copy[index]=value;return copy;
        }
        var shapes=new List<byte[]>{nil,new byte[16],With(new byte[16],11,6),original,With(original,11,0),With(original,12,128)};
        for(int i=0;i<25;i++)if(i!=16)shapes.Add(Enumerable.Repeat((byte)7,i).ToArray());
        if(width<8)shapes.Add(With(original,7-width,1));
        foreach(byte[] addr in shapes)Read("shape",addr);
        for(int k=0;k<16;k++)foreach(byte b in new byte[]{0,1,7,128,255}){
            // Bound requested lengths even for readers that allocate before EOF.
            if(k==12 && b!=0 && b<128 || k==13 && b>0 || k==14 && b>1)continue;
            Read("field",With(original,k,b));
        }
        foreach(var addr in shapes)foreach(byte[] data in new byte[][]{null,[],[10,11],[7,8,9,10,11,12],[0,9,8,7,6,5,4]}){
            // The one-byte address space is tested below without exhaustion.
            if(width==1 && addr!=null && addr.Length>2 && addr.Length!=16)continue;
            byte[] key=addr,bytes=data,p=null;
            string result;
            long version=tree.DtTableFixed;
            try{p=tree.InsertDataBlock(ref key,ref bytes);result=Hex(p);}
            catch(ArgumentException){result="!argument";}
            Console.WriteLine($"insert-block {id} {Hex(key)} {Hex(bytes)} {result} {Value(original,false)} {Value(original,true)}");
            Read("write",p);
            tree.RollBack();
            Console.WriteLine($"select-block {id} rollback {Bit(tree.DtTableFixed!=version)} {Value(original,false)} {Value(original,true)}");
        }
        byte[] previous=original;
        foreach(byte[] data in new byte[][]{[7,8],null,[9],[10,11,12,13,14,15,16],null}){
            byte[] bytes=data;
            byte[] p=tree.InsertDataBlock(ref previous,ref bytes);
            Console.WriteLine($"insert-block {id} prepare {Hex(previous)} {Hex(data)} {Hex(p)}");
            tree.ITRCommit();
            Read("prepared",p);
            tree.ITRCommitFinished();
            Read("fixed",p);
            previous=p;
        }
    }

    static void RootEdits(string id,ushort width,DBreezeConfiguration cfg,ref long number){
        using var tree=new LTrie(new StorageLayer(Path.Combine(MemoryIsolation.Folder,(++number).ToString()),
            new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="edit"};
        tree.Add([1],[10,11,12]);tree.Add([2],null);tree.Commit();
        long version=tree.DtTableFixed;
        var root=new LTrieRootNode(tree);
        byte[] source=[1], missing=[4], child=[1,2], target=[3], nil=null, value=[13,14], other=[30], empty=[];
        byte[] longKey=new byte[65536];
        void Emit(string group,string operation,string result="ok"){
            string Show(byte[] key){
                var row=root.GetKey(key,false,true);
                try{return row.Exists?Hex(row.GetFullValue(false)):"?";}
                catch(DBreezeException e) when (e.Message.StartsWith("Table was changed")){return "!stale";}
            }
            Console.WriteLine($"{group} {id} {operation} {result} {Bit(tree.DtTableFixed!=version)} {root.RecordsCount} {Show(source)} {Show(child)} {Show(target)} {Show(empty)}");
        }
        void Error(string op,Action f){
            try{f();Emit("root-error",op);}
            catch(Exception e){Emit("root-error",op,"!"+Describe(e));}
        }
        void Reset(string op){
            root.RollBack();Emit("root-rollback",op);
        }
        void Save(int n,string tag){
            root.Save_GM_nodes_Starting_From(n);
            Emit("root-save",tag,Size(root.LinkToZeroNode));
        }
        void Add(string tag,byte[] k,byte[] v,bool skip){
            byte[] p=root.AddKey(ref k,ref v,out bool updated,skip);
            Emit("root-add",tag,$"{Size(p)}.{Bit(updated)}");
        }
        void Part(string tag,byte[] k,byte[] v,uint at){
            byte[] p=root.AddKeyPartially(ref k,ref v,at,out long offset,out bool updated);
            Emit("root-part",tag,$"{Size(p)}.{Math.Sign(offset)}.{Bit(updated)}");
        }
        void Delete(string tag,byte[] k,bool get){
            root.RemoveKey(ref k,out bool removed,get,out var v);
            Emit("root-remove",tag,$"{Bit(removed)}.{Hex(v)}");
        }
        void Move(string tag,byte[] from,byte[] to){
            try{
                bool ok=root.ChangeKey(ref from,ref to,out byte[] p);
                Emit("root-move",tag,$"{Bit(ok)}.{Size(p)}");
            }catch(DBreeze.Exceptions.DBreezeException e){Emit("root-move",tag,"!"+e.Message);}
        }
        Emit("root-edit","init",$"{Bit(ReferenceEquals(root.Tree,tree))}.{Size(root.EmptyPointer)}.{Size(root.LinkToZeroNode)}");
        Add("null",nil,value,false);
        Part("null",nil,nil,0);
        Add("prior",target,other,false);
        Error("add",()=>root.AddKey(ref longKey,ref nil,out _,false));
        Error("part",()=>root.AddKeyPartially(ref source,ref nil,0,out _,out _));
        Error("size",()=>root.AddKeyPartially(ref longKey,ref nil,0,out _,out _));
        Error("remove",()=>root.RemoveKey(ref longKey,out _,true,out _));
        Error("change",()=>root.ChangeKey(ref source,ref longKey));
        Reset("errors");
        Add("skip",source,other,true);
        Add("update",source,value,false);
        Add("empty",empty,empty,false);
        Part("new",target,other,2);
        Part("patch",source,other,1);
        Delete("null",nil,true);Delete("absent",missing,true);
        Delete("existing",target,true);
        Delete("empty",empty,false);
        Reset("edits");
        Move("absent",missing,target);Move("null",nil,target);
        Move("self",source,source);Move("present",source,target);
        Move("delete",target,nil);
        Reset("rename");
        Emit("root-rename","absent",Bit(root.ChangeKey(ref missing,ref target)).ToString());
        Emit("root-rename","existing",Bit(root.ChangeKey(ref source,ref target)).ToString());
        root.TransactionalCommit();Emit("root-prepare","moved");
        root.TransactionalRollBack();Emit("root-abort","moved");
        Add("branch",child,other,false);
        Save(int.MaxValue,"past");Save(1,"child");Save(0,"parent");Save(-1,"negative");
        root.Commit();Emit("root-commit","branch");
        Part("branch",child,value,0);
        root.Commit();Emit("root-commit","patch");
        Delete("terminal",source,true);Reset("terminal");
        root.RemoveAll(false);Emit("root-clear","logical");Reset("clear");
        root.RemoveAll(true);Emit("root-clear","recreate");
        root=new LTrieRootNode(tree);
        Save(0,"empty");
        Add("fresh",source,value,false);
        root.Commit();Emit("root-commit","fresh");
    }

    public static void Run(bool blocksOnly=false){
        byte[] tooLong=new byte[65536];
        byte[][] keys=[null,[],[1],[1,2],[2],[3],[4],[9],tooLong];
        byte[][] values=[null,[],[5,6],[9,8,7,6,5]];
        long number=11000000;
        foreach(bool disk in new[]{false,true}){
            var cfg=MemoryIsolation.Configuration();
            if(disk)cfg.Storage=DBreezeConfiguration.eStorage.DISK;
            foreach(ushort width in new ushort[]{1,2,3,4,5,6,7,8}){
                string id=(disk?"d":"m")+width;
                if(!blocksOnly)RootEdits(id,width,cfg,ref number);
                Blocks(id,width,cfg,ref number);
                if(blocksOnly)continue;
                var settings=new TrieSettings{POINTER_LENGTH=width};
                LTrie Open()=>new LTrie(new StorageLayer(Path.Combine(MemoryIsolation.Folder,(++number).ToString()),settings,cfg)){TableName="crud"};
                using(var tree=Open()){
                    Seed(tree);
                    foreach(var raw in keys)foreach(bool cache in new[]{false,true})foreach(bool lazy in new[]{false,true}){
                        var key=raw;
                        var root=(LTrieRootNode)tree.GetTrieReadNode(out _);
                        string tag=$"{id} {Hex(key)} {Bit(cache)}{Bit(lazy)}";
                        Console.WriteLine($"get {tag} {State(tree.GetKey(key,cache,lazy),cache)}");
                        Console.WriteLine($"view {tag} {State(tree.GetKey(ref key,cache?root:null,lazy),cache)}");
                        Console.WriteLine($"core {tag} {State(root.GetKey(key,cache,lazy),cache)}");
                    }
                }
                if(width==5)foreach(int initial in new[]{-1,0,1,2})foreach(byte[] v in new byte[][]{null,[],[5]})foreach(bool tail in new[]{false,true}){
                    string path=Path.Combine(MemoryIsolation.Folder,(++number).ToString());
                    LTrie Create()=>new LTrie(new StorageLayer(path,settings,cfg)){TableName="crud"};
                    void Observe(LTrie t,string phase,bool cache){
                        var desc=new List<string>();
                        foreach(bool lazy in new[]{false,true}){
                            desc.Add(Hex(t.GetKey([],cache,lazy).Key));
                            desc.Add(Hex(t.IterateForward(cache,lazy).First().Key));
                            desc.Add(Hex(t.IterateBackward(cache,lazy).Last().Key));
                        }
                        Console.WriteLine($"tiny {id} {initial} {Hex(v)} {Bit(tail)} {phase} {string.Join(" ",desc)}");
                    }
                    using(var t=Create()){
                        if(initial>=0){t.Add([],new byte[initial]);t.Add([1],[10]);t.Commit();}
                        t.Add([],v);
                        if(tail)t.Add([4],[40]);
                        Observe(t,"before",false);
                        t.Commit();
                        Observe(t,"after",true);
                        Observe(t,"draft",false);
                    }
                    if(disk){using var t=Create();Observe(t,"open",true);}
                }
                bool detailed=!disk && width==5;
                void Run(string op,byte[] raw=null,byte[] bytes=null,uint start=0,bool flag=false){
                    using var tree=Open();
                    Seed(tree);
                    tree.Add([8],[80]);
                    byte[] key=raw,value=bytes;
                    string result;
                    long version=tree.DtTableFixed;
                    try{
                        bool updated;
                        byte[] p;
                        long offset;
                        switch(op){
                            case "add0":result=Size(tree.Add(key,value));break;
                            case "add1":result=Size(tree.Add(ref key,ref value));break;
                            case "add2":
                                p=tree.Add(ref key,ref value,out updated);
                                result=$"{Size(p)}.{Bit(updated)}";break;
                            case "add3":
                                p=tree.Add(ref key,ref value,out updated,flag);
                                result=$"{Size(p)}.{Bit(updated)}";break;
                            case "part0":
                                p=tree.AddPartially(key,value,start,out offset);
                                result=$"{Size(p)}.{Math.Sign(offset)}";break;
                            case "part1":
                                p=tree.AddPartially(ref key,ref value,start,out offset);
                                result=$"{Size(p)}.{Math.Sign(offset)}";break;
                            case "part2":
                                p=tree.AddPartially(ref key,ref value,start,out offset,out updated);
                                result=$"{Size(p)}.{Math.Sign(offset)}.{Bit(updated)}";break;
                            case "remove0":tree.Remove(ref key);result="ok";break;
                            case "remove1":
                                tree.Remove(ref key,out updated,flag,out p);
                                result=$"{Bit(updated)}.{Hex(p)}";break;
                            case "rename0":tree.ChangeKey(ref key,ref value);result="ok";break;
                            case "rename1":
                                tree.ChangeKey(ref key,ref value,out p,out updated);
                                result=$"{Size(p)}.{Bit(updated)}";break;
                            case "clear":tree.RemoveAll(flag);result="ok";break;
                            default:throw new ArgumentException(op);
                        }
                    }catch(Exception e){result="!"+Describe(e);}
                    string before=$"{Bit(tree.DtTableFixed!=version)} {tree.Count(false)} {Rows(tree,false)} {Rows(tree,true)}";
                    tree.Commit();
                    string after=$"{Bit(tree.DtTableFixed!=version)} {tree.Count(true)} {Rows(tree,true)}";
                    Console.WriteLine($"{op} {id} {Hex(raw)} {Hex(bytes)} {start} {Bit(flag)} {result} {before} {after}");
                }
                foreach(bool flag in new[]{false,true})Run("clear",flag:flag);
                foreach(var k in detailed?keys:new byte[][]{[1],[4]}){
                    Run("remove0",k);
                    Run("remove1",k);Run("remove1",k,flag:true);
                    foreach(var v in detailed?keys:new byte[][]{[1],[7]}){
                        Run("rename0",k,v);Run("rename1",k,v);
                    }
                    foreach(var v in detailed?values:new byte[][]{[5,6]}){
                        foreach(string op in new[]{"add0","add1","add2","add3"})Run(op,k,v);
                        Run("add3",k,v,flag:true);
                        foreach(uint n in detailed?new uint[]{0,1,3,5,uint.MaxValue}:new uint[]{1})
                            foreach(string op in new[]{"part0","part1","part2"})Run(op,k,v,n);
                    }
                }
                if(detailed){
                    var limit=new byte[65535];limit[0]=255;
                    Run("add3",limit,[7,8]);
                    Run("part2",limit,[7,8],2);
                    Run("rename1",[1],limit);
                    Run("part2",[1],[2,3],int.MaxValue);
                }
            }
        }
    }
}
