using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.DataTypes;
using DBreeze.Storage;
static class RawNestedProbe {
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Raw nested mismatch");
    }
    static string Hex(byte[] value)=>value==null?"-":Convert.ToHexString(value);
    static readonly byte[] Key=[4];
    static NestedTable Table(LTrie t,uint slot,bool insert,bool committed){
        var k=Key;
        return t.GetTable(t.GetKey(k,committed,true),ref k,slot,t,insert,committed);
    }
    public static void Run(string mode,string folder,ushort width){
        // DBreeze registers typed key and value codecs during engine startup.
        using var codecs=new DBreezeEngine(MemoryIsolation.Configuration());
        folder=Path.GetFullPath(folder);
        Directory.CreateDirectory(folder);
        var cfg=new DBreezeConfiguration {DBreezeDataFolderName=folder};
        using var tree=new LTrie(new StorageLayer(Path.Combine(folder,"10000001"),new TrieSettings{POINTER_LENGTH=width},cfg)){TableName="raw"};
        if(mode is "child-empty" or "child-write" or "child-change"){
            using(var t=Table(tree,1u<<26,true,false)){
                if(mode!="child-empty")t.Insert<int,string>(7,mode=="child-change"?"two":"one");
            }
            tree.Commit();return;
        }
        if(mode=="child-read"){
            using var t=Table(tree,0,false,true);
            Console.WriteLine($"child {t.Count()} {t.Select<int,string>(7).Value??"-"}");
            return;
        }
        if(mode=="stage"){
            tree.Add([1,2,3,4],[4]);
            tree.Add([1,2,3,5],[5]);
            var root=tree.GetKey([1,2,3,4],false,true).Root;
            foreach(int depth in new[]{500,3,3,2,0,-1})root.Save_GM_nodes_Starting_From(depth);
            tree.Add([1,2],[6]);
            tree.Commit();
            return;
        }
        if(mode=="staged"){
            Check(tree.Count(true)==3);
            Console.WriteLine("staged "+string.Join(",",tree.IterateForward(true,true).Select(r=>Hex(r.Key)+"="+Hex(r.GetFullValue(true)))));
            return;
        }
        if(mode=="create"){
            using(var t=Table(tree,0,true,false)){
                t.Insert<int,string>(1,"one").Insert<int,string>(2,"два");
                using var deep=t.GetTable<int>(3,1);
                deep.Insert<int,string>(-4,"nested");
            }
            using(var t=Table(tree,2,true,false)){t.Insert<int,string>(9,"other");}
            tree.Commit();
            return;
        }
        if(mode=="extend"||mode=="rollback"){
            using(var t=Table(tree,0,true,false)){
                t.Insert<int,string>(1,"replacement");
                t.RemoveKey<int>(2);
                using var deep=t.GetTable<int>(3,1);
                deep.Insert<int,string>(-4,"edited");
                deep.Insert<int,string>(8,"added");
            }
            if(mode=="rollback"){tree.RollBack();return;}
            using(var t=Table(tree,3,true,false)){t.Insert<int,string>(-1,"grown");}
            tree.Commit();
            return;
        }
        if(mode is "base" or "check"){
            var raw=tree.GetKey(Key,true,true);
            var row=new Row<byte[],byte[]>(raw,tree,true);
            Check(row.Exists&&row.Key.SequenceEqual(Key)&&row.LinkToValue.Length==8);
            using var t=row.GetTable(0);
            using var deep=t.GetTable<int>(3,1);
            using var other=Table(tree,2,false,true);
            using var grown=Table(tree,3,false,true);
            var first=t.Select<int,string>(1);
            var direct=t.SelectDirect<int,string>(first.LinkToValue);
            Check(direct.Value==first.Value);
            Console.WriteLine($"parent {Hex(row.Key)} {row.Value.Length} {Hex(row.GetValuePart(64,3))}");
            Console.WriteLine($"outer {t.Count()} {first.Value} {t.Select<int,string>(2).Value??"-"} {other.Select<int,string>(9).Value} {grown.Count()}");
            Console.WriteLine("deep "+string.Join(",",deep.SelectForward<int,string>().Select(r=>r.Key+"="+r.Value)));
            return;
        }
        throw new ArgumentException(mode);
    }
}
