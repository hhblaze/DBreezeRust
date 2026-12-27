using DBreeze;
using DBreeze.DataStructures;

static class TreeProbe {
    public static void Observations(){
        static void Test(string name, Action<DataAsTree,DBreeze.Transactions.Transaction> operation) {
            using var e=new DBreezeEngine(MemoryIsolation.Configuration());
            using var tx=e.GetTransaction();
            var root=new DataAsTree("tree",tx);
            try{operation(root,tx);}
            catch(Exception ex){Console.WriteLine($"{name} {ex.GetType().Name} {ex.Message} at {ex.StackTrace.Split('\n')[0]}");}
        }
        Test("parent",(root,tx)=>{
            var a=root.AddNode(new DataAsTree("a"));
            var b=a.AddNode(new DataAsTree("b"));
            tx.Commit();
            Console.WriteLine($"parent {a.NodeId}, {b.NodeId}");
        });
        Test("first",(root,tx)=>{
            var a=root.AddNode(new DataAsTree("a"));
            a.AddNodes([new DataAsTree("b"),new DataAsTree("c")]);
            tx.Commit();
            var r=new DataAsTree("tree",tx);
            var parent=r.GetNodeByParentIdAndNodeId(0,a.NodeId);
            Console.WriteLine($"parent={a.NodeId} children={parent.GetChildren().Count()} byParent={r.GetFirstLevelChildrenNodesByParentId(a.NodeId).Count()}");
        });
        foreach(int length in new[]{255,256,257})Test("length"+length,(root,tx)=>{
            var a=root.AddNode(new DataAsTree(new string('x',length)));
            tx.Commit();
            var r=new DataAsTree("tree",tx);
            Console.WriteLine($"length {length} read={r.GetNodeByParentIdAndNodeId(0,a.NodeId).NodeName.Length}");
        });
        Test("manual",(root,tx)=>{
            root.AddNode(new DataAsTree("manual"){NodeId=1,ParentNodeId=0});
            var b=root.AddNode(new DataAsTree("auto"));
            tx.Commit();
            var r=new DataAsTree("tree",tx);
            Console.WriteLine($"auto ID {b.NodeId}, count={r.GetChildren().Count()}, old index -> {string.Join(',',r.GetNodesByName("manual").Select(n=>n.NodeName))}");
        });
    }
}
