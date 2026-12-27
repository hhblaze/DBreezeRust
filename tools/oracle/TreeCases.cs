using DBreeze;
using DBreeze.Transactions;
using Node=DBreeze.DataStructures.DataAsTree;
using System.Text;
using System.Buffers.Binary;

static class TreeCases {
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);
    static string Text(string name)=>Hex(Encoding.UTF8.GetBytes(name));
    static string Observe(Func<string> read){
        try{return read();}
        catch(Exception ex){return ex.GetType().Name;}
    }
    static string Fields(Node n)=>n==null?"_":$"{n.ParentNodeId}/{n.NodeId}/{Text(n.NodeName)}/{Hex(n.NodeContent)}";
    static string Read(Node n)=>n==null?"_":Fields(n)+"/"+Observe(()=>Hex(n.GetContent()));
    static string List(IEnumerable<Node> nodes)=>"L"+string.Join(",",nodes.Select(Read));
    static string Numbers(Transaction tx,string table){
        var a=tx.Select<byte,long>(table,1);
        return (a.Exists?a.Value.ToString():"_")+"/"+tx.SelectTable(table,(byte)2,0).Count()+"/"+tx.SelectTable(table,(byte)3,0).Count();
    }
    static string Query(Node root){
        string Get(string name)=>Observe(()=>List(root.GetNodesByName(name)));
        var p=root.GetNodeByParentIdAndNodeId(0,1);
        return $"{List(root.GetChildren())} {List(root.ReadOutAllChildrenNodesFromCurrentRecursively())} {Read(p)} {(p==null?"_":List(p.GetChildren()))} {Get("a")} {Get("A")} {Get("b")} {Get("я")} {Get("old")} {Get("")}";
    }
    static void Metadata(DBreezeEngine db){
        using var tx=db.GetTransaction();
        foreach(var name in new[]{null,"","A","A\0B","🌱",new string('a',255),new string('я',128),new string('a',257)}){
            foreach(var value in new byte[][]{null,[],[1,2,3]}){
                Console.WriteLine("ctor "+Observe(()=>Fields(new Node(name,value))));
            }
        }
        foreach(bool fast in new[]{false,true}){
            var root=new Node("root",tx,fast);
            Console.WriteLine($"root {fast} {Read(root)} {Observe(()=>Fields(new Node("root",(Transaction)null,fast)))}");
        }
    }

    static void Cases(DBreezeEngine db,string m,bool fast){
        for(int i=0;i<16;i++){
            string label=$"{m} {(fast?1:0)} {i}";
            string table=$"case-{(fast?1:0)}-{i}";
            using(var tx=db.GetTransaction()){
                var root=new Node(table,tx,fast);
                if(i==1)Console.WriteLine($"empty {label} {Query(root)}");
                var a=new Node("Alpha",[1,2,3]);
                if(i==2)a.NodeId=1;
                if(i==3)a.NodeId=long.MinValue;
                if(i==4)tx.Insert(table,(byte)1,long.MaxValue);
                if(i==5)root.NodeId=99;
                if(i==4){
                    string status=Observe(()=>{root.AddNode(a);return "ok";});
                    if(status!="OverflowException"||a.NodeId!=0)throw new InvalidDataException("counter overflow");
                    Console.WriteLine($"overflow {label} {status} {Fields(a)} {Numbers(tx,table)}");
                }else root.AddNode(a);
                var b=new Node("Beta",[]);
                var c=new Node("Яр",[255]);
                if(i==6)c.ParentNodeId=c.NodeId=3;
                if(i==7)c.NodeName="";
                if(i==8)c.NodeName=new string('x',257);
                if(i==9)b.NodeName=new string('x',256);
                if(i==10){b.NodeId=8;b.ParentNodeId=42;}
                if(i==11){b.NodeId=8;b.ParentNodeId=0;}
                if(i==12){b.NodeId=9;b.ParentNodeId=42;}
                var s=Observe(()=>{
                    switch(i){
                        case 0:a.AddNode(b);break;
                        case 2:root.AddNode(b);break;
                        case 3:case 4:case 5:root.AddNodes([b,c]);break;
                        case 11:root.AddNodes([b,c]);b.NodeName="bETA";root.AddNode(b);break;
                        case 12:root.AddNode(b);b.NodeName="old";root.AddNode(b);break;
                        case 13:root.AddNodes([]);break;
                        case 14:root.AddNodes([b,null]);break;
                        case 15:root.AddNode(null);break;
                        default:a.AddNodes([b,c]);break;
                    }
                    return "ok";
                });
                Console.WriteLine($"write {label} {s} {Read(a)} {Read(b)} {Read(c)} {Numbers(tx,table)}");
                Console.WriteLine($"draft {label} {Query(root)}");
                tx.Commit();
            }
            using(var tx=db.GetTransaction()){
                var root=new Node(table,tx,fast);
                Console.WriteLine($"reopen {label} {Numbers(tx,table)} {Query(root)}");
            }
        }
    }
    static void First(DBreezeEngine db,string m,bool fast){
        string table="range-"+fast;
        using var tx=db.GetTransaction();
        var root=new Node(table,tx,fast);
        var parent=root.AddNode(new Node("Root"));
        parent.AddNodes([new Node("abcdefghijklmnop"),new Node("zzzzzzzzzzzzzzzz"),new Node("shortkey9"),new Node("ab")]);
        tx.Commit();
        root=new Node(table,tx,fast);
        foreach(long id in new[]{0L,1L,long.MinValue,long.MaxValue,
            BinaryPrimitives.ReadInt64BigEndian("abcdefgh"u8)^long.MinValue,
            BinaryPrimitives.ReadInt64BigEndian("zzzzzzzz"u8)^long.MinValue,
            BinaryPrimitives.ReadInt64BigEndian("shortkey"u8)^long.MinValue}){
            Console.WriteLine($"range {m} {(fast?1:0)} {id} {Observe(()=>List(root.GetFirstLevelChildrenNodesByParentId(id)))}");
        }
    }
    static void Updates(DBreezeEngine db,string m,bool fast){
        for(int i=0;i<12;i++){
            string label=$"{m} {(fast?1:0)} {i}";
            string table=$"edits-{(fast?1:0)}-{i}";
            using(var tx=db.GetTransaction()){
                var root=new Node(table,tx,fast);
                var a=root.AddNode(new Node("Alpha",[10,20,30]));
                a.AddNodes([new Node("Beta",[1]),new Node("beta",[2,3]),new Node("Beta",null)]);
                tx.Commit();
            }
            using(var tx=db.GetTransaction()){
                var root=new Node(table,tx,fast);
                var a=root.GetNodeByParentIdAndNodeId(0,1);
                var b=root.GetNodeByParentIdAndNodeId(1,2);
                var old=root.GetNodeByParentIdAndNodeId(0,1);
                Console.WriteLine($"before {label} {Read(a)} {Read(b)} {Read(root.GetNodeByParentIdAndNodeId(0,555))} {Query(root)}");
                var change=Observe(()=>{
                    switch(i){
                        case 0:root.RemoveNode(a);break;
                        case 1:b.NodeName="wrong";root.RemoveNode(b);break;
                        case 2:root.RemoveNode(1,3);root.RemoveNode(1,3);break;
                        case 3:root.RemoveNode(17,99);break;
                        case 4:a.NodeName="old";root.AddNode(a);break;
                        case 5:a.NodeName="old";a.NodeContent=[50,60];root.AddNode(a);break;
                        case 6:a.NodeName="ALPHA";a.NodeContent=[50,60,70];root.AddNode(a);break;
                        case 7:a.NodeContent=[50,60,70,80,90];root.AddNode(a);break;
                        case 8:b.NodeName="old";a.AddNode(b);break;
                        case 9:b.NodeName="BETA";a.AddNode(b);break;
                        case 10:a.AddNodes([new Node("beta",[4]),new Node("Яр")]);break;
                        case 11:root.RemoveNode(0,1);root.RemoveNode(1,2);break;
                    }
                    return "ok";
                });
                Console.WriteLine($"edit {label} {change} {Read(a)} {Read(b)} {Read(old)} {Numbers(tx,table)} {Query(root)}");
                if(i==11)tx.Rollback();else tx.Commit();
            }
            using(var tx=db.GetTransaction()){
                var root=new Node(table,tx,fast);
                Console.WriteLine($"after {label} {Numbers(tx,table)} {Query(root)}");
            }
        }
    }
    // A caller may catch an exception and still commit. Compare both
    // indexes and the next automatic identifier in a different process.
    public static void Exchange(string mode,string path,bool fast){
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        foreach(string variant in new[]{"single","batch","collision"}){
            using var tx=e.GetTransaction();
            string table="ex-"+variant;
            var root=new Node(table,tx,fast);
            if(mode=="write"){
                var a=new Node("Alpha",[10,20,30]);
                if(variant=="collision")a.NodeId=1;
                root.AddNode(a);
                var b=new Node("Beta",[1,2]);
                string result=Observe(()=>{
                    if(variant=="single")a.AddNode(b);
                    else if(variant=="batch")a.AddNodes([b,null]);
                    else root.AddNode(b);
                    return "ok";
                });
                Console.WriteLine($"write {variant} {result} {Fields(a)} {Fields(b)}");
                tx.Commit();
            }
            if(mode=="change"){
                var n=root.GetNodeByParentIdAndNodeId(0,1);
                var b=new Node("Яр",[99]);
                n.AddNodes([b]);
                Console.WriteLine($"change {variant} {Fields(b)}");
                tx.Commit();
            }
            root=new Node(table,tx,fast);
            Console.WriteLine($"{mode} {variant} {Numbers(tx,table)} {Query(root)}");
        }
    }

    public static void Enumerate(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var tx=e.GetTransaction();
        var root=new Node("repeat",tx);
        int passes=0;
        IEnumerable<Node> Items(){
            passes++;
            for(int i=1;i<=3;i++)yield return new Node("a"+passes+i);
        }
        root.AddNodes(Items());
        tx.Commit();
        Console.WriteLine($"passes {passes} "+string.Join(",",new Node("repeat",tx).GetChildren().Select(n=>n.NodeName)));
    }

    public static void Run(){
        Enumerate();
        string folder=Path.Combine(MemoryIsolation.Folder,"tree-members");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            var db=store.Engine;
            if(m=="m")Metadata(db);
            foreach(bool fast in new[]{false,true}){
                Cases(db,m,fast);
                First(db,m,fast);
                Updates(db,m,fast);
            }
        }
    }
}
