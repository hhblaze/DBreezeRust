using DBreeze;
using DBreeze.Storage;
using DBreeze.LianaTrie;

static class TrieProbe {
    static string H(byte[] bytes) => bytes == null ? "-" : Convert.ToHexString(bytes);
    static string Rows(IEnumerable<LTrieRow> rows, bool committed) =>
        string.Join(",",rows.Select(r=>H(r.Key)+"="+H(r.GetFullValue(committed))));
    static void Dump(LTrie tree,string tag,bool committed) {
        Console.WriteLine($"{tag} {tree.Count(committed)} {Rows(tree.IterateForward(committed,true),committed)}");
        Console.WriteLine($"{tag} {Rows(tree.IterateBackward(committed,false),committed)}");
    }
    static void AssertRow(LTrie tree,byte[] k,byte[] v){
        foreach(bool lazy in new[]{true,false}){
            var row=tree.GetKey(k,true,lazy);
            if(!row.Exists || H(row.GetFullValue(true))!=H(v) || row.LinkToValue.All(b=>b==0))
                throw new InvalidDataException($"Invalid row {H(k)}");
        }
    }

    static void Ranges(LTrie tree){
        var root=tree.GetTrieReadNode(out var epoch);
        if(tree.DtTableFixed!=epoch||tree.Count(root)!=3)throw new InvalidDataException("Stale read node");
        void Show(IEnumerable<LTrieRow> rows)=>Console.WriteLine("range "+Rows(rows,true));
        Console.WriteLine($"edges {H(tree.IterateForwardForMinimal(root,true).Key)} {H(tree.IterateBackwardForMaximal(root,false).Key)}");
        Show(tree.IterateForward(root,false));Show(tree.IterateBackward(root,true));
        Show(tree.IterateForwardSkip(1,root,true));Show(tree.IterateBackwardSkip(2,root,false));
        Show(tree.IterateForwardSkipFrom([1],1,root,true));Show(tree.IterateBackwardSkipFrom([3],1,root,true));
        Show(tree.IterateForwardStartFrom([1,2],true,root,false));Show(tree.IterateBackwardStartFrom([1,2],false,root,true));
        Show(tree.IterateForwardFromTo([1],[3],false,true,root,true));Show(tree.IterateBackwardFromTo([3],[1],true,false,root,false));
        Show(tree.IterateForwardStartsWith([1],root,true));Show(tree.IterateBackwardStartsWith([1],root,false));
        Show(tree.IterateForwardStartsWithClosestToPrefix([1,7],root,false));Show(tree.IterateBackwardStartsWithClosestToPrefix([1,7],root,true));
    }
    static void Blocks(LTrie tree,bool create){
        byte[] key=[4];
        if(create){
            byte[] data=[1,2,3,4],shorter=[7,8],nil=null,larger=[1,2,3,4,5];
            var ptr=tree.InsertDataBlock(ref nil,ref data);
            tree.Commit();
            var update=tree.InsertDataBlock(ref ptr,ref shorter);
            Console.WriteLine($"update {H(ptr)} {H(update)} {H(tree.SelectDataBlock(ref ptr,true))} {H(tree.SelectDataBlock(ref update,false))}");
            var empty=tree.InsertDataBlock(ref update,ref nil);
            var zero=tree.InsertDataBlock(ref nil,ref nil);
            Console.WriteLine($"null {H(empty)} {H(zero)} {H(tree.SelectDataBlock(ref empty,false))}");
            var next=tree.InsertDataBlock(ref empty,ref larger);
            Console.WriteLine($"move {H(next)} {H(tree.SelectDataBlock(ref next,false))}");
            tree.Add(key,next);
            tree.Commit();
        }
        byte[] link=tree.GetKey(key,true,true).GetFullValue(true);
        var value=tree.SelectDataBlock(ref link,true);
        if(H(value)!="0102030405")throw new InvalidDataException("Invalid block");
        Console.WriteLine($"block {H(link)} {H(value)}");
    }
    static void Iterations(LTrie tree){
        DBreeze.Transactions.ITransactable p=tree;
        p.TableName="probe";
        p.ModificationThreadId(7);
        byte[] left=[1,2,3], middle=[1,2,4], right=[252,250,6];
        tree.Add(left,[3]);tree.Add(middle,[4]);tree.Add(right,[6]);
        p.SingleCommit();
        var root=new LTrieRootNode(tree);
        var row=new LTrieRow(root);
        var kid=new LTrieSetupKidResult();
        Console.WriteLine($"init {p.TableName} {root.RecordsCount} {row.Exists} {row.ValueIsReadOut} {row.ValueStartPointer} {row.ValueFullLength} {kid.IterateFurther} {H(kid.KeyOldKid)} {H(kid.ValPtrOldKid)} {H(kid.ValueLink)}");
        void Show(IEnumerable<LTrieRow> rows)=>Console.WriteLine("iter "+Rows(rows,true));
        foreach(bool lazy in new[]{true,false}){
            var f=new DBreeze.LianaTrie.Iterations.Forward(root,lazy);
            var b=new DBreeze.LianaTrie.Iterations.Backward(root,lazy);
            Console.WriteLine($"flags {f.ReturnKeyValuePair} {f.PrefixDeep} {H(f.IterateForwardForMinimal(true).Key)} {H(b.IterateBackwardForMaximal(true).Key)}");
            Show(f.IterateForward(true));Show(b.IterateBackward(true));
            Show(f.IterateForwardSkip(1,true));Show(b.IterateBackwardSkip(2,true));
            Show(f.IterateForwardSkipFrom(left,1,true));Show(b.IterateBackwardSkipFrom(right,1,true));
            Show(f.IterateForwardStartFrom(middle,true,true));Show(b.IterateBackwardStartFrom(middle,false,true));
            Show(f.IterateForwardFromTo(left,right,false,true,true));Show(b.IterateBackwardFromTo(right,left,true,false,true));
            Show(f.IterateForwardStartsWith([1],true));Show(b.IterateBackwardStartsWith([1],true));
            foreach(byte[] k in new byte[][]{[252,250,99],[1,2,8],[9],left,[1],[]}){
                Show(f.IterateForwardStartsWithClosestToPrefix(k,true));
                Show(b.IterateBackwardStartsWithClosestToPrefix(k,true));
                Console.WriteLine($"depth {H(k)} {f.PrefixDeep}");
            }
            f.IterateForwardStartsWith_Prefix_Helper(left,true);
            f.IterateForwardStartsWith_Prefix_Helper(right,true);
            Console.WriteLine($"helper {f.PrefixDeep}");
        }
        tree.Add(left,[7]);p.SingleRollback();
        tree.Add(middle,[8]);p.TransactionIsFinished(42);
        Dump(tree,"ended",false);
        p.ModificationThreadId(9);
        tree.Add(left,[9]);p.ITRCommit();p.ITRRollBack();
        Dump(tree,"rolled",true);
        tree.Add(right,[7]);p.ITRCommit();p.ITRCommitFinished();
        Dump(tree,"finished",true);
        var open=new DBreeze.SchemeInternal.OpenTable(tree);
        try{
            open.Add();
            Console.WriteLine($"uses {open.Trie.TableName} {open.Remove(0)} {open.Remove(2)} {open.Remove(0)}");
            foreach(ulong n in new[]{1UL,ulong.MaxValue}){
                try{open.Remove(n);throw new Exception("Invalid usage count");}
                catch(InvalidOperationException){Console.WriteLine("refused "+n);}
            }
        }finally{open.Dispose();}
    }

    static void Check(bool success,string what){
        if(!success)throw new InvalidDataException(what);
    }
    static void RowInfo(LTrieRow row,bool cache,string source) {
        string State(){
            var sign=Math.Sign(row.ValueStartPointer);
            return $"{row.Exists}/{row.ValueIsReadOut}/{H(row.Value)}/{sign}/{row.ValueFullLength}";
        }
        var initial=State();
        var part=row.GetPartialValue(1,2,cache);
        var partial=State();
        var full=row.GetFullValue(cache);
        Console.WriteLine($"{source} {H(row.Key)} {initial} {H(part)} {partial} {H(full)} {State()}");
    }
    static void CachedRanges(LTrie tree,bool cache,bool lazy) {
        void Show(IEnumerable<LTrieRow> rows)=>Console.WriteLine("cache "+Rows(rows,cache));
        byte[] left=[1],middle=[1,2],right=[4];
        Console.WriteLine($"edges {cache} {lazy} {H(tree.IterateForwardForMinimal(cache,lazy).Key)} {H(tree.IterateBackwardForMaximal(cache,lazy).Key)}");
        Show(tree.IterateForward(cache,lazy));Show(tree.IterateBackward(cache,lazy));
        Show(tree.IterateForwardSkip(1,cache,lazy));Show(tree.IterateBackwardSkip(2,cache,lazy));
        Show(tree.IterateForwardSkipFrom(left,1,cache,lazy));Show(tree.IterateBackwardSkipFrom(right,1,cache,lazy));
        Show(tree.IterateForwardStartFrom(middle,true,cache,lazy));Show(tree.IterateBackwardStartFrom(middle,false,cache,lazy));
        Show(tree.IterateForwardFromTo(left,right,false,true,cache,lazy));Show(tree.IterateBackwardFromTo(right,left,true,false,cache,lazy));
        Show(tree.IterateForwardStartsWith([1],cache,lazy));Show(tree.IterateBackwardStartsWith([1],cache,lazy));
        Show(tree.IterateForwardStartsWithClosestToPrefix([1,7],cache,lazy));Show(tree.IterateBackwardStartsWithClosestToPrefix([1,7],cache,lazy));
        foreach(byte[] k in new byte[][]{left,middle,[3],right,[5],[9]}){
            RowInfo(tree.GetKey(k,cache,lazy),cache,"tree");
        }
    }
    static void Root(LTrie tree,ushort width){
        byte[] k=[1,2],v=[3,4,5,6],p=[8,9],from=[3],to=[5];
        tree.ModificationThreadId(45);
        tree.Add(ref k,ref v);
        tree.Add([1],[2,3]);tree.Add(from,null);tree.Add([4],[]);
        tree.SingleCommit();
        DBreeze.Tries.ITrie handle=tree;
        var view=handle.GetTrieReadNode(out var epoch);
        Check(epoch==handle.DtTableFixed,"root version");
        foreach(bool lazy in new[]{true,false}){
            RowInfo(tree.GetKey(ref k,view,lazy),true,"view");
            var terminal=new byte[]{1};
            RowInfo(tree.GetKey(ref terminal,view,lazy),true,"view");
        }
        var ptr=tree.AddPartially(ref k,ref p,1,out long offset);
        var ptr2=tree.AddPartially(k,new byte[]{7},0,out long offset2);
        Check(ptr.SequenceEqual(ptr2)&&offset==offset2&&offset>64,"stable partial link");
        tree.ChangeKey(ref from,ref to);
        foreach(bool cache in new[]{true,false})
            foreach(bool lazy in new[]{true,false})
                CachedRanges(tree,cache,lazy);
        tree.SingleRollback();
        tree.Remove(ref from);
        tree.TransactionIsFinished(45);
        Dump(tree,"ended",false);
        tree.RemoveAll(false);
        Dump(tree,"cleared",false);
        tree.SingleRollback();
        Dump(tree,"restored",true);
        tree.RemoveAll(true);
        tree.SingleRollback();
        Dump(tree,"recreated",true);

        var root=new LTrieRootNode(tree);
        Check(root.Tree==tree&&root.EmptyPointer.Length==width&&root.EmptyPointer.All(x=>x==0),"root structure");
        Check(root.LinkToZeroNode.SequenceEqual(root.EmptyPointer)&&root.RecordsCount==0,"empty root");
        var link=root.AddKey(ref k,ref v,out bool existed,false);
        Check(!existed && link.Length==width,"root add");
        var skipped=root.AddKey(ref k,ref p,out existed,true);
        Check(existed && skipped.SequenceEqual(link),"root skip");
        root.AddKeyPartially(ref k,ref p,1,out offset,out existed);
        Check(existed && offset>64,"root update");
        RowInfo(root.GetKey(k,false,false),false,"root");
        root.Save_GM_nodes_Starting_From(0);
        Check(root.LinkToZeroNode.Length==width && !root.LinkToZeroNode.SequenceEqual(root.EmptyPointer),"root link");
        root.Commit();
        Check(root.ChangeKey(ref k,ref from),"root change");
        root.RemoveKey(ref from,out bool removed,true,out var previous);
        Check(removed && H(previous)=="03080906","root delete");
        root.RollBack();
        Check(!root.ChangeKey(ref to,ref from),"root absent");
        Check(root.ChangeKey(ref k,ref to,out var moved)&&moved.Length==8,"renamed link");
        root.TransactionalCommit();
        root.TransactionalRollBack();
        RowInfo(root.GetKey(k,false,true),false,"root");
        root.RemoveAll(false);
        Console.WriteLine($"removed {root.RecordsCount} {root.GetKey(k,false,true).Exists}");
        root.RollBack();
        Check(root.RecordsCount==1 && root.GetKey(k,false,true).Exists,"root rollback");
        tree.Dispose();
    }
    // No insertions or removals between seed and verification. Every
    // existing payload moves, including internal and empty terminals.
    static void Relocate(LTrie tree,string mode){
        byte[][] keys=[[],[1],[1,2],[2]];
        byte[] initial=[7],next=[8,9,10,11,12];
        if(mode=="relocate-seed"){
            foreach(var k in keys)tree.Add(k,initial);
            tree.Commit();
        }
        if(mode is "relocate-change" or "relocate-crash"){
            foreach(var key in keys){
                byte[] k=key;
                var before=tree.GetKey(k,true,true).LinkToValue;
                var link=tree.Add(ref k,ref next,out bool updated);
                if(!updated||before.SequenceEqual(link))throw new InvalidDataException("Replacement did not move");
            }
            tree.ITRCommit();
            if(mode=="relocate-crash")Environment.Exit(86);
            foreach(var k in keys)AssertRow(tree,k,initial);
            tree.ITRCommitFinished();
        }
        bool changed=mode is "relocate-change" or "relocate-check";
        if(tree.Count(true)!=(ulong)keys.Length)throw new InvalidDataException("Row count after replacement");
        foreach(var k in keys)AssertRow(tree,k,changed?next:initial);
        Dump(tree,"relocated",true);
    }

    public static void Run(string mode,string folder,ushort width){
        string path=Path.Combine(Path.GetFullPath(folder),"10000001");
        if((mode is "create" or "relocate-seed" or "clear-seed") && File.Exists(path))throw new IOException("Expected a fresh table");
        var cfg=new DBreezeConfiguration {DBreezeDataFolderName=Path.GetFullPath(folder)};
        Directory.CreateDirectory(cfg.DBreezeDataFolderName);
        using var tree=new LTrie(new StorageLayer(path,new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="raw"};
        byte[] key=[1,2], value=[3,4,5];
        if(mode.StartsWith("clear-")){
            switch(mode){
                case "clear-seed":
                    tree.Add([1],[1]);tree.Commit();
                    tree.RemoveAll(false);tree.Commit();break;
                case "clear-refill":
                    if(tree.Count(true)!=0||new LTrieRootNode(tree).LinkToZeroNode.All(b=>b==0)||tree.GetKey([1],true,true).Exists)
                        throw new InvalidDataException("Empty root missing after logical clear");
                    tree.Add([2],[2]);tree.Commit();break;
                case "clear-check":
                    if(tree.Count(true)!=1||tree.GetKey([1],true,true).Exists)throw new InvalidDataException("Unexpected row");
                    AssertRow(tree,[2],[2]);break;
                default:throw new InvalidOperationException();
            }
            Dump(tree,mode,true);return;
        }
        if(mode.StartsWith("relocate-")){Relocate(tree,mode);return;}
        if(mode=="root"){ Root(tree,width);return; }
        if(mode=="check-root"){ AssertRow(tree,key,[3,8,9,6]);Dump(tree,"verified",true);return; }
        if(mode=="iterations"){Iterations(tree);return;}
        if(mode is "blocks" or "check-blocks"){Blocks(tree,mode=="blocks");return;}
        if(mode=="create"){
            var ptr=tree.Add(ref key,ref value,out bool updated);
            if(updated||ptr.Length!=width)throw new InvalidDataException("Incorrect insertion result");
            tree.Add([1],[]);tree.Add([3],null);
            Dump(tree,"dirty",false);
            Dump(tree,"before",true);
            tree.Commit();
            Dump(tree,"base",true);
            return;
        }
        if(mode is "base" or "extend" or "crash" or "rollback"){
            AssertRow(tree,[1],[]);AssertRow(tree,key,value);AssertRow(tree,[3],null);
            if(tree.Count(true)!=3)throw new InvalidDataException("Base count");
            Dump(tree,"base",true);
            Ranges(tree);
            if(mode=="base")return;
            byte[] replacement=[9,8,7];
            var p=tree.Add(ref key,ref replacement,out bool existed,true);
            if(!existed||!tree.GetKey(key,false,true).LinkToValue.SequenceEqual(p))throw new InvalidDataException("Incorrect skip");
            p=tree.AddPartially(ref key,ref replacement,1,out long start,out existed);
            if(!existed||p.Length!=width||start<=64)throw new InvalidDataException("Incorrect update");
            byte[] old=[3],next=[2,0];
            tree.ChangeKey(ref old,ref next,out var moved,out bool changed);
            if(!changed||moved.Length!=8)throw new InvalidDataException("ChangeKey");
            byte[] remove=[1];
            tree.Remove(ref remove,out bool removed,true,out var previous);
            if(!removed || previous==null || previous.Length!=0)throw new InvalidDataException("Remove");
            tree.Add([0],[0]);
            Dump(tree,"edited",false);
            Dump(tree,"prior",true);
            tree.ITRCommit();
            if(mode=="crash")Environment.Exit(86);
            Dump(tree,"prepared",false);
            Dump(tree,"prior",true);
            if(mode=="rollback"){
                tree.ITRRollBack();
                Dump(tree,"rolled",true);
                return;
            }
            tree.ITRCommitFinished();
        }
        if(mode is "verify" or "extend"){
            AssertRow(tree,[0],[0]);AssertRow(tree,[2,0],null);AssertRow(tree,key,[3,9,8,7]);
            if(tree.Count(true)!=3 || tree.GetKey([1],true,true).Exists || tree.GetKey([3],true,true).Exists)
                throw new InvalidDataException("Invalid extended tree");
            Dump(tree,"extended",true);
            var row=tree.GetKey(key,true,true);
            Console.WriteLine($"parts {H(row.GetPartialValue(1,2,true))} {H(row.GetPartialValue(4,1,true))} {H(row.GetPartialValue(5,1,true))}");
            return;
        }
        throw new ArgumentException(mode);
    }
}
