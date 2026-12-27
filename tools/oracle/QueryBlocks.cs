using DBreeze;
using DBreeze.TextSearch;
using DBreeze.Transactions;

static class QueryBlocks {
    static int Bit(bool b)=>b?1:0;
    static string Read(SBlock block)=>string.Join(",",block.GetDocumentIDs().Select(k=>k[0]));
    static string Try(Func<string> call){
        try{return "["+call()+"]";}catch(Exception e){return e.GetType().Name;}
    }
    static string Result(TextSearchTable s,Func<SBlock> call){
        var ids=Try(()=>Read(call()));
        return $"{ids} {Bit(s.SearchCriteriaIsNoisy)}";
    }
    static void Data(DBreezeEngine db){
        using var tx=db.GetTransaction();
        tx.TextInsert("s",[11],"","all alpha red");
        tx.TextInsert("s",[23],"","all alphabet green");
        tx.TextInsert("s",[35],"","all alpine blue");
        tx.TextInsert("s",[47],"","all alpha green red");
        tx.TextInsert("s",[59],"","all alphabet blue");
        tx.TextInsert("s",[71],"","all alps blue red");
        tx.TextInsert("s",[83],"","all betamax green");
        tx.TextInsert("s",[95],"","all beta red");
        tx.TextInsert("s",[107],"","all alp");
        tx.Commit();
    }
    static void Groups(Transaction tx,string m){
        string[] words={null,"","ab","alp","alpha","ALP   beta","blue alps","none","alp\t","two words"};
        foreach(bool and in new[]{true,false}){
            int n=0;
            foreach(string prefix in words)foreach(string exact in words){
                var s=tx.TextSearch("s");
                var a=s.Block(prefix,exact,and);
                var b=and?s.BlockAnd(prefix,exact):s.BlockOr(prefix,exact);
                var c=and?s.BlockAnd(new[]{prefix,null},new[]{exact,null}):s.BlockOr(new[]{prefix,null},new[]{exact,null});
                Console.WriteLine($"group {m} {Bit(and)} {n++} {Result(s,()=>a)} {Result(s,()=>b)} {Result(s,()=>c)}");
            }
        }
        foreach(int op in Enumerable.Range(0,4))
        foreach(int left in Enumerable.Range(0,3))
        foreach(int right in Enumerable.Range(0,7))
        foreach(bool skip in new[]{false,true})
        foreach(bool and in new[]{false,true}){
            var s=tx.TextSearch("s");
            var a=s.Block("",left==0?"red":"x",true,left==2);
            SBlock b=right switch{
                0=>s.Block("alp","green",and),
                1=>s.Block("x","",and,true),
                2=>s.Block("","blue").Or("","green"),
                3=>and?new BlockAnd("alp","green"):new BlockOr("alp","green"),
                4=>null,
                _=>null,
            };
            SBlock Call(){
                if(right>=5){
                    string text=right==5?"alp":"x";
                    string full=right==5?"green":"";
                    return op switch{0=>a.And(text,full,and,skip),1=>a.Or(text,full,and,skip),2=>a.Xor(text,full,and,skip),_=>a.Exclude(text,full,and,skip)};
                }
                return op switch{0=>a.And(b,skip),1=>a.Or(b,skip),2=>a.Xor(b,skip),_=>a.Exclude(b,skip)};
            }
            Console.WriteLine($"join {m} {op} {left} {right} {Bit(skip)} {Bit(and)} {Result(s,Call)}");
        }
    }
    static void State(Transaction tx,string m){
        foreach(bool direct in new[]{false,true})
        foreach(int limit in new[]{-1,0,1,2,3,4,99}){
            var s=direct?new TextSearchTable(tx,"s"):tx.TextSearch("s");
            string tag=$"{m} {Bit(direct)} {limit}";
            Console.WriteLine($"initial {tag} {Bit(s.Descending)} {Bit(s.SearchCriteriaIsNoisy)} {s.NoisyQuantity} {Bit(s.ExternalDocumentIdStart==null)} {Bit(s.ExternalDocumentIdStop==null)}");
            s.NoisyQuantity=limit;
            var exact=s.BlockAnd("","alp");
            var prefix=s.BlockOr("alp");
            var all=s.BlockAnd("","all");
            Console.WriteLine($"origin {tag} {Result(s,()=>all)} {Result(s,()=>exact)} {Result(s,()=>prefix)}");
            s.ExternalDocumentIdStart=[84];
            s.ExternalDocumentIdStop=[35];
            Console.WriteLine($"late {tag} {Result(s,()=>all)} {Result(s,()=>prefix)}");
            s.SearchCriteriaIsNoisy=false;
            s.NoisyQuantity=100;
            var repeated=s.BlockAnd("alp");
            Console.WriteLine($"repeat {tag} {Result(s,()=>all)} {Result(s,()=>prefix)} {Result(s,()=>repeated)}");
            s.ExternalDocumentIdStart=null;
            s.ExternalDocumentIdStop=null;
            s.Descending=false;
            Console.WriteLine($"ascending {tag} {Result(s,()=>all)} {Result(s,()=>prefix)} {Result(s,()=>repeated)}");
            var second=tx.TextSearch("s");
            second.NoisyQuantity=limit;
            var ex=second.BlockAnd("","alp");
            string before=Result(second,()=>ex);
            var pr=second.BlockOr("alp");
            Console.WriteLine($"promote {tag} {before} {Result(second,()=>pr)} {Result(second,()=>ex)}");
        }
        foreach(bool descending in new[]{false,true})
        foreach(int start in new[]{-1,1,11,22,47,83,107,115})
        foreach(int stop in new[]{-1,1,11,22,47,83,107,115}){
            var s=tx.TextSearch("s");
            s.Descending=descending;
            if(start>=0)s.ExternalDocumentIdStart=[(byte)start];
            if(stop>=0)s.ExternalDocumentIdStop=[(byte)stop];
            Console.WriteLine($"range {m} {Bit(descending)} {start} {stop} {Result(s,()=>s.BlockAnd("","all"))} {Result(s,()=>s.BlockOr("alp"))}");
        }
    }
    static void Invalid(Transaction t,string m){
        Console.WriteLine($"absent {m} {Try(()=>Read(t.TextSearch("missing").Block("alp")))} {Try(()=>Read(t.TextSearch("").Block("alp")))} {Try(()=>Read(new TextSearchTable(null,"s").Block("alp")))}");
        foreach(bool and in new[]{true,false}){
            var s=t.TextSearch("s");
            var a=s.Block("alp");
            var other=t.TextSearch("s").Block("alp");
            SBlock detached=and?new BlockAnd("","red"):new BlockOr("","red");
            SBlock invalid=and?new BlockAnd(null):new BlockOr(null);
            Console.WriteLine($"ownership {m} {Bit(and)} {Try(()=>Read(detached))} {Try(()=>Read(a.Or(other)))} {Try(()=>Read(a.And(detached)))} {Try(()=>Read(detached))} {Try(()=>Read(other.And(detached)))} {Try(()=>Read(a.Or(invalid)))}");
        }
    }
    public static void Run(){
        foreach(bool encrypted in new[]{false,true}){
            var cfg=MemoryIsolation.Configuration();
            cfg.TextSearchConfig=new DBreezeConfiguration.TextSearchConfiguration{
                MaximalWordSize=50,QuantityOfWordsInBlock=3,MinimalBlockReservInBytes=128,
                UseTextEncryptor=encrypted,TextEncryptor=new WabiStreamCrypto(new byte[16],new byte[16])
            };
            using var db=new DBreezeEngine(cfg);
            Data(db);
            using var t=db.GetTransaction();
            string m=encrypted?"e":"p";
            State(t,m);
            Invalid(t,m);
            Groups(t,m);
        }
    }
}
