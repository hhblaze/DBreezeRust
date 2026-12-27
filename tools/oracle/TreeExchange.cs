using DBreeze;
using DBreeze.DataStructures;
using DBreeze.Transactions;

static class TreeExchange {
    static string Print(DataAsTree n) {
        byte[] content=n.GetContent();
        return $"{n.ParentNodeId}/{n.NodeId}/{n.NodeName}/"+(content==null?"-":Convert.ToHexString(content));
    }
    static void Dump(Transaction tx,string tag){
        var r=new DataAsTree("tree",tx);
        Console.WriteLine($"{tag} max {tx.Select<byte,long>("tree",1).Value}");
        void List(string label,IEnumerable<DataAsTree> rows){
            Console.WriteLine($"{tag} {label} {string.Join(";",rows.Select(Print))}");
        }
        List("top",r.GetChildren());
        List("all",r.ReadOutAllChildrenNodesFromCurrentRecursively());
        foreach(var prefix in new[]{"a","A","b","д","item","missing","é"}){
            List("name-"+prefix,r.GetNodesByName(prefix));
        }
        var a=r.GetNodeByParentIdAndNodeId(0,1);
        var b=r.GetNodeByParentIdAndNodeId(0,2);
        List("children-a",a.GetChildren());
        List("children-b",b.GetChildren());
        if(r.GetNodeByParentIdAndNodeId(0,999)!=null)throw new InvalidDataException("missing key");
    }
    static void Names(Transaction tx,string action,bool fast){
        int split=action.IndexOf('-');
        System.Globalization.CultureInfo.CurrentCulture=
            System.Globalization.CultureInfo.GetCultureInfo(action[(split+1)..]);
        var root=new DataAsTree("tree",tx,fast);
        switch(action[..split]){
            case "seed":
                root.AddNodes([new DataAsTree("Istanbul"),new DataAsTree("istanbul"),new DataAsTree("Izmir")]);
                tx.Commit();
                break;
            case "edit":
                var item=root.GetNodeByParentIdAndNodeId(0,1);
                item.NodeName="istanbul";
                root.AddNode(item);
                root.RemoveNode(0,3);
                tx.Commit();
                break;
            case "check":
                if(root.GetNodesByName("ı").Any()||root.GetNodesByName("iz").Any())
                    throw new InvalidDataException("stale culture key");
                var rows=root.GetNodesByName("istanbul").ToArray();
                using(var index=tx.SelectTable("tree",(byte)3,0)){
                    if(index.Count()!=1||rows.Length!=2)throw new InvalidDataException("name index");
                    byte[] data=index.Select<string,byte[]>("istanbul").Value;
                    Console.WriteLine($"{rows[0].NodeId} {rows[1].NodeId} {Convert.ToHexString(data)}");
                }
                break;
            default: throw new InvalidDataException(action);
        }
    }
    public static void Run(string mode,string path,bool fast){
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        using var tx=e.GetTransaction();
        if(mode.StartsWith("names-",StringComparison.Ordinal)){Names(tx,mode[6..],fast);return;}
        if(mode=="create"){
            var r=new DataAsTree("tree",tx,fast);
            var a=r.AddNode(new DataAsTree("Alpha",[1,2,3]));
            var b=r.AddNode(new DataAsTree("Beta"));
            var d=new DataAsTree("Дом",[255,1]);
            a.AddNodes([new DataAsTree("Item",[3]),d,new DataAsTree("item",[4,5])]);
            b.AddNodes([new DataAsTree("Étoile",[6]),new DataAsTree("Item",[7])]);
            d.AddNodes([new DataAsTree("Aβ",[42,9])]);
            tx.Commit();
        }
        if(mode is "create" or "extend" or "rollback")Dump(tx,"base");
        if(mode is "extend" or "rollback"){
            var r=new DataAsTree("tree",tx,fast);
            var x=r.GetNodeByParentIdAndNodeId(1,3);
            x.NodeName="Archive";
            x.NodeContent=[1,2,3,4,5,6];
            r.AddNode(x);
            var y=r.GetNodeByParentIdAndNodeId(1,5);
            y.NodeName="ITEM";
            y.NodeContent=[42];
            r.AddNode(y);
            var old=r.GetNodeByParentIdAndNodeId(2,6);
            old.NodeName="Unstored";
            r.RemoveNode(old);
            r.RemoveNode(2,7);
            r.GetNodeByParentIdAndNodeId(0,1).AddNodes([new DataAsTree("Item",[9,10])]);
            if(mode=="rollback"){tx.Rollback();return;}
            tx.Commit();
        }
        if(mode is "verify" or "extend")Dump(tx,"after");
    }
}
