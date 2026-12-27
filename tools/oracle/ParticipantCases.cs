using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.SchemeInternal;
using DBreeze.Storage;
using DBreeze.Transactions;
using DBreeze.Tries;
using System.Reflection;

static class ParticipantCases {
    sealed class OtherRoot:ITrieRootNode {}

    static void CheckRoots(LTrie tree,string id,string op){
        string Test(Func<string> read){
            try{return read();}
            catch(InvalidCastException e){return e.GetType().Name;}
        }
        var actual=tree.GetTrieReadNode(out _);
        var editable=(LTrieRootNode)tree.GetTrieReadNode(out _);
        editable.RecordsCount=47;
        ITrieRootNode[] roots=[null,actual,editable,new OtherRoot()];
        for(int i=0;i<roots.Length;i++){
            var root=roots[i];
            byte[] key=[1];
            string count=Test(()=>tree.Count(root).ToString());
            string hit=Test(()=>Bit(tree.GetKey(ref key,root,true).Exists).ToString());
            string rows=Test(()=>string.Join(",",tree.IterateForward(root,true).Select(r=>Convert.ToHexString(r.Key))));
            Console.WriteLine($"interface {id} {op} {i} {count} {hit} [{rows}]");
        }
    }

    const BindingFlags Internal=BindingFlags.Instance|BindingFlags.NonPublic;
    static readonly PropertyInfo session=typeof(LTrie).GetProperty("ModificationSessionId",Internal);
    static readonly PropertyInfo usage=typeof(OpenTable).GetProperty("UsageCount",Internal);
    static int Bit(bool flag)=>flag?1:0;
    static string Name(string name)=>name==null?"-":"x"+Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(name));

    static string Read(LTrie tree,bool cache){
        var r=tree.GetKey([1],cache,true);
        return r.Exists?Convert.ToHexString(r.GetFullValue(cache)):"-";
    }

    public static void Run(){
        string folder=MemoryIsolation.Folder;
        long number=10000000;
        foreach(bool disk in new[]{false,true}){
            var cfg=MemoryIsolation.Configuration();
            if(disk)cfg.Storage=DBreezeConfiguration.eStorage.DISK;
            foreach(ushort width in new ushort[]{1,2,3,4,5,6,7,8}){
                foreach(int route in new[]{0,1,2}){
                    bool direct=route!=0;
                    var settings=new TrieSettings{POINTER_LENGTH=width};
                    string id=(disk?"d":"m")+width+route;
                    LTrie Open(string path)=>new LTrie(new StorageLayer(path,settings,cfg));
                    if(route!=2)using(var tree=Open(Path.Combine(folder,(++number).ToString()))){
                        ITransactable p=tree;
                        ITrie trie=tree;
                        Console.WriteLine($"name {id} init {Name(tree.TableName)} {Name(p.TableName)}");
                        foreach(string name in new string[]{"","row","ключ😀",null}){
                            if(direct)tree.TableName=name;else p.TableName=name;
                            Console.WriteLine($"name {id} set {Name(tree.TableName)} {Name(p.TableName)}");
                        }
                        foreach(long stamp in new long[]{0,1,-1,long.MinValue,long.MaxValue}){
                            if(direct)tree.DtTableFixed=stamp;else trie.DtTableFixed=stamp;
                            var root=direct?tree.GetTrieReadNode(out long at):trie.GetTrieReadNode(out at);
                            Console.WriteLine($"root {id} {tree.DtTableFixed} {trie.DtTableFixed} {at} {tree.Count(root)} {tree.Count((ITrieRootNode)null)}");
                        }
                        foreach(int thread in new[]{-1,0,0,1,int.MaxValue,int.MinValue,-1,88,88}){
                            if(direct)tree.ModificationThreadId(thread);else p.ModificationThreadId(thread);
                            Console.WriteLine($"session {id} {thread} {session.GetValue(tree)}");
                        }
                        foreach(int thread in new[]{88,81,-1,0}){
                            if(direct)tree.TransactionIsFinished(thread);else p.TransactionIsFinished(thread);
                            Console.WriteLine($"session {id} end {thread} {session.GetValue(tree)}");
                        }
                    }
                    if(route!=2)using(var tree=Open(Path.Combine(folder,(++number).ToString()))){
                        void Count(string op){
                            var root=tree.GetTrieReadNode(out _);
                            CheckRoots(tree,id,op);
                            Console.WriteLine($"count {id} {op} {tree.Count(true)} {tree.Count(root)} {tree.Count(false)} {tree.Count((ITrieRootNode)null)}");
                        }
                        Count("start");
                        tree.Add([1],[50]);Count("pending");
                        tree.Commit();Count("saved");
                        tree.Add([2],null);Count("two");
                        tree.ITRCommit();Count("prepared");
                        tree.ITRRollBack();Count("undo");
                        tree.Add([3],[]);tree.ITRCommit();tree.ITRCommitFinished();Count("finish");
                    }
                    foreach(string operations in new[]{
                        "F","P","R","C","B","T","PF","PR","WP","WF","WFC","WPPC","WPF",
                        "WPR","WPT","WPW","WPWF","WPWC","WPWR","WCF","WRWFC","WCPT","WFPF",
                        "WBC","WPC","WPB","WPWWPF","WPWPF","WPFWPT","WPFWPR","WCWPF","WCWPC",
                        "WBWC","WFWPF","WFWB","WFWC"
                    }){
                        string path=Path.Combine(folder,(++number).ToString());
                        using(var tree=Open(path)){
                            ITransactable p=tree;
                            p.TableName=id;
                            tree.Add([1],[99]);tree.Commit();
                            int step=0;
                            foreach(char op in operations){
                                long v=tree.DtTableFixed;
                                step++;
                                string result = op.ToString();
                                try {
                                    switch(op){
                                        case 'W':tree.Add([1],[(byte)step]);break;
                                        case 'P':if(direct)tree.ITRCommit();else p.ITRCommit();break;
                                        case 'F':if(direct)tree.ITRCommitFinished();else p.ITRCommitFinished();break;
                                        case 'R':if(direct)tree.ITRRollBack();else p.ITRRollBack();break;
                                        case 'C':if(route==2)tree.Commit();else if(direct)tree.SingleCommit();else p.SingleCommit();break;
                                        case 'B':if(route==2)tree.RollBack();else if(direct)tree.SingleRollback();else p.SingleRollback();break;
                                        case 'T':if(direct)tree.TransactionIsFinished(42);else p.TransactionIsFinished(42);break;
                                    }
                                }
                                catch(InvalidOperationException) { result += "-InvalidOperationException"; }
                                var root=tree.GetTrieReadNode(out long at);
                                if(at!=tree.DtTableFixed)throw new InvalidDataException("Stale stamp");
                                Console.WriteLine($"phase{route} {id} {operations} {step} {result} {Bit(v!=at)} {Read(tree,false)} {Read(tree,true)} {tree.Count(root)} {session.GetValue(tree)}");
                            }
                        }
                        if(disk){
                            using var reopened=Open(path);
                            Console.WriteLine($"reopen{route} {id} {operations} {Read(reopened,true)}");
                        }
                    }
                }
            }
        }
        using(var first=new LTrie(new StorageLayer(Path.Combine(folder,"21000001"),new TrieSettings(),MemoryIsolation.Configuration())))
        using(var second=new LTrie(new StorageLayer(Path.Combine(folder,"21000002"),new TrieSettings(),MemoryIsolation.Configuration()))){
            var open=new OpenTable(first);
            void Stamp()=>Console.WriteLine($"swap {Bit(ReferenceEquals(open.Trie,first))} {Bit(first.GetTrieReadNode(out _)!=null)} {Bit(second.GetTrieReadNode(out _)!=null)}");
            open.Trie=second;Stamp();
            open.Dispose();Stamp();
            open.Trie=first;open.Dispose();Stamp();
        }
        foreach(bool detached in new[]{false,true}){
            LTrie tree=detached?null:new LTrie(new StorageLayer(Path.Combine(folder,"20000000"),new TrieSettings(),MemoryIsolation.Configuration()));
            var table=new OpenTable(tree);
            Console.WriteLine($"open {Bit(detached)} {Bit(ReferenceEquals(tree,table.Trie))} {usage.GetValue(table)}");
            for(int i=0;i<2;i++){
                for(int j=0;j<20;j++){
                    table.Add();
                    foreach(ulong n in new[]{ulong.MaxValue,1UL+(ulong)long.MaxValue,(ulong)long.MaxValue,3UL,2UL,1UL,0UL}){
                        string result;
                        try{result=Bit(table.Remove(n)).ToString();}catch(InvalidOperationException e){result=e.GetType().Name;}
                        Console.WriteLine($"usage {Bit(detached)} {i} {j} {n} {result} {usage.GetValue(table)}");
                    }
                }
                table.Dispose();
                Console.WriteLine($"closed {Bit(detached)} {i} {Bit(ReferenceEquals(tree,table.Trie))} {Bit(tree!=null&&tree.GetTrieReadNode(out _)!=null)} {usage.GetValue(table)}");
            }
        }
    }
}
