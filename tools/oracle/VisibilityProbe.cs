using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;

static class VisibilityProbe {
    static void Rows(string tag,string method,IEnumerable<Row<string,int>> rows){
        var items=rows.Select(r=>$"{r.TableName??"-"}:{r.Key}={r.Value}");
        Console.WriteLine($"{tag} {method} {string.Join(",",items)}");
    }
    static void Plain(Transaction t,string tag,bool scoped){
        void Emit(string method,IEnumerable<Row<string,int>> rows)=>Rows(tag,method,rows);
        Emit("allF",t.SelectForward<string,int>("a",scoped));
        Emit("StartFromF",t.SelectForwardStartFrom<string,int>("a","ab",false,scoped));
        Emit("FromToF",t.SelectForwardFromTo<string,int>("a","ab",true,"cc",false,scoped));
        Emit("FromToLeadingF",t.SelectForwardFromTo<string,int>("a","ab",true,"cc",false,2,scoped));
        Emit("mergeF",t.Multi_SelectForwardFromTo<string,int>(new HashSet<string>{"a","b"},"ab",true,"cc",false,scoped));
        Emit("SkipF",t.SelectForwardSkip<string,int>("a",2,scoped));
        Emit("SkipFromF",t.SelectForwardSkipFrom<string,int>("a","ab",1,scoped));
        Emit("StartsWithF",t.SelectForwardStartsWith<string,int>("a","b",scoped));
        Emit("StartsWithClosestToPrefixF",t.SelectForwardStartsWithClosestToPrefix<string,int>("a","bzz",scoped));
        Emit("allB",t.SelectBackward<string,int>("a",scoped));
        Emit("StartFromB",t.SelectBackwardStartFrom<string,int>("a","cc",false,scoped));
        Emit("FromToB",t.SelectBackwardFromTo<string,int>("a","cc",true,"ab",false,scoped));
        Emit("FromToLeadingB",t.SelectBackwardFromTo<string,int>("a","cc",true,"ab",false,2,scoped));
        Emit("mergeB",t.Multi_SelectBackwardFromTo<string,int>(new HashSet<string>{"a","b"},"cc",true,"ab",false,scoped));
        Emit("SkipB",t.SelectBackwardSkip<string,int>("a",2,scoped));
        Emit("SkipFromB",t.SelectBackwardSkipFrom<string,int>("a","cc",1,scoped));
        Emit("StartsWithB",t.SelectBackwardStartsWith<string,int>("a","b",scoped));
        Emit("StartsWithClosestToPrefixB",t.SelectBackwardStartsWithClosestToPrefix<string,int>("a","bzz",scoped));
    }
    static void Child(NestedTable t,string tag,int scope){
        void Emit(string method,IEnumerable<Row<string,int>> rows)=>Rows(tag,method,rows);
        Emit("allF",scope!=0?t.SelectForward<string,int>(scope==1):t.SelectForward<string,int>());
        Emit("StartFromF",scope!=0?t.SelectForwardStartFrom<string,int>("ab",false,scope==1):t.SelectForwardStartFrom<string,int>("ab",false));
        Emit("FromToF",scope!=0?t.SelectForwardFromTo<string,int>("ab",true,"cc",false,scope==1,2):t.SelectForwardFromTo<string,int>("ab",true,"cc",false,2));
        Emit("SkipF",scope!=0?t.SelectForwardSkip<string,int>(2,scope==1):t.SelectForwardSkip<string,int>(2));
        Emit("SkipFromF",scope!=0?t.SelectForwardSkipFrom<string,int>("ab",1,scope==1):t.SelectForwardSkipFrom<string,int>("ab",1));
        Emit("StartsWithF",scope!=0?t.SelectForwardStartsWith<string,int>("b",scope==1):t.SelectForwardStartsWith<string,int>("b"));
        Emit("StartsWithClosestToPrefixF",scope!=0?t.SelectForwardStartsWithClosestToPrefix<string,int>("bzz",scope==1):t.SelectForwardStartsWithClosestToPrefix<string,int>("bzz"));
        Emit("allB",scope!=0?t.SelectBackward<string,int>(scope==1):t.SelectBackward<string,int>());
        Emit("StartFromB",scope!=0?t.SelectBackwardStartFrom<string,int>("cc",false,scope==1):t.SelectBackwardStartFrom<string,int>("cc",false));
        Emit("FromToB",scope!=0?t.SelectBackwardFromTo<string,int>("cc",true,"ab",false,scope==1,2):t.SelectBackwardFromTo<string,int>("cc",true,"ab",false,2));
        Emit("SkipB",scope!=0?t.SelectBackwardSkip<string,int>(2,scope==1):t.SelectBackwardSkip<string,int>(2));
        Emit("SkipFromB",scope!=0?t.SelectBackwardSkipFrom<string,int>("cc",1,scope==1):t.SelectBackwardSkipFrom<string,int>("cc",1));
        Emit("StartsWithB",scope!=0?t.SelectBackwardStartsWith<string,int>("b",scope==1):t.SelectBackwardStartsWith<string,int>("b"));
        Emit("StartsWithClosestToPrefixB",scope!=0?t.SelectBackwardStartsWithClosestToPrefix<string,int>("bzz",scope==1):t.SelectBackwardStartsWithClosestToPrefix<string,int>("bzz"));
    }

    static void Read(Transaction tx,string phase,string role){
        for(int bits=0;bits<8;bits++){
            tx.ReadVisibilityScopeModifier_GenerateNewTableForRead=(bits&1)!=0;
            tx.ReadVisibilityScopeModifier_DirtyRead=(bits&2)!=0;
            tx.ValuesLazyLoadingIsOn=(bits&4)!=0;
            // 0 is the shorter overload, 1 passes true and 2 passes false.
            foreach(int scope in new[]{0,1,2}){
                var tag=$"{phase} {role} {bits} {scope}";
                if(scope!=2)Plain(tx,tag+" main",scope==1);
                Child(tx.SelectTable<int>("parent",7,0),tag+" child",scope);
            }
        }
    }

    public static void Widths(string path){
        using var store=new ScanStore(path);
        var e=store.Engine;
        using var t=e.GetTransaction();
        t.SynchronizeTables("m*");
        t.Insert("m1","a",11);
        t.Insert("m1","bb",12);
        t.Insert("m2","c",21);
        t.Insert("m3","y",31);
        t.Insert("m3","z",32);
        t.Insert("m4",new byte[]{0xC2},41);
        t.Insert("m5","€",51);
        t.Insert("m6","�",61);
        t.Insert("m7","a",71);
        t.Insert("m7","z",72);
        t.Insert("m8",new byte[]{65,128},81);
        t.Insert("m9","A?",91);
        t.Insert("m10",new byte[]{0,216},101);
        t.Insert("m11",new DbUnicode("�"),111);
        t.Insert("m12",new byte[]{0xad,0x98,0x96,0x80},121);
        t.Insert("m13",1f,131);
        t.Insert("m14",new byte[]{0x81,0x44,0,0,0,0,0,0,1},141);
        t.Insert("m15",1d,151);
        t.Insert("m16",1.20m,161);
        t.Insert("m17",1.2m,171);
        t.Insert("m18",Convert.FromHexString("DE033B2E3C9FD0803CE80000010001"),181);
        t.Insert("m19",1m,191);
        t.Insert("m20",new decimal(0,0,0,true,0),201);
        t.Insert("m21",0m,211);
        t.Commit();
        store.CheckMixed(path,"m1","m2");
        void Sample(string label,params string[] names){
            var tables=new HashSet<string>(names);
            foreach(var backward in new[]{false,true}){
                var sequence=backward?
                    t.Multi_SelectBackwardFromTo<string,int>(tables,"\U0010ffff",true,"a",true):
                    t.Multi_SelectForwardFromTo<string,int>(tables,"a",true,"\U0010ffff",true);
                using var it=sequence.GetEnumerator();
                var result=new List<string>();
                try{
                    while(it.MoveNext()){
                        var r=it.Current;
                        result.Add($"{r.TableName}:{r.Key}={r.Value}");
                    }
                }catch(DBreeze.Exceptions.DBreezeException ex){
                    result.Add("error="+ex.Message);
                }
                if(it.MoveNext())throw new InvalidDataException("Enumerator continued after the end");
                Console.WriteLine($"{label} {(backward?"B":"F")} {string.Join(",",result)}");
            }
        }
        Sample("empty");
        Sample("missing","missing","missing2");
        Sample("single","m1");
        Sample("mixed","m1","m2");
        Sample("mixed2","m2","m1");
        Sample("alias","m4","m6");
        Sample("alias2","m6","m4");
        Sample("order","m4","m5");
        Sample("width","m2","m4");
        Sample("dup","m3","m7","m7","m3");
        void Typed<K>(string name,string left,string right,K low,K high){
            var tables=new HashSet<string>{left,right};
            foreach(bool back in new[]{false,true}){
                var rows=back?t.Multi_SelectBackwardFromTo<K,int>(tables,high,true,low,true):
                    t.Multi_SelectForwardFromTo<K,int>(tables,low,true,high,true);
                var output=rows.Select(r=>$"{r.TableName}={r.Value}").ToArray();
                if(output.Length!=2)throw new InvalidDataException(name);
                Console.WriteLine($"{name} {(back?"B":"F")} {string.Join(",",output)}");
            }
        }
        Typed("utf8","m6","m4",new DbUTF8("a"),new DbUTF8("\U0010ffff"));
        Typed("ascii","m8","m9",new DbAscii("A"),new DbAscii("B"));
        Typed("utf16","m11","m10",new DbUnicode("\0"),new DbUnicode("\uffff"));
        Typed("single1","m12","m13",0f,10f);
        Typed("single2","m13","m12",0f,10f);
        Typed("double1","m14","m15",0d,10d);
        Typed("double2","m15","m14",0d,10d);
        Typed("decimal","m16","m17",0m,2m);
        Typed("decimal1","m18","m19",0m,2m);
        Typed("decimal2","m19","m18",0m,2m);
        Typed("zero1","m20","m21",-1m,1m);
        Typed("zero2","m21","m20",-1m,1m);
    }
    static void Flags(Transaction t,string phase,string role){
        int Flags()=>(t.ReadVisibilityScopeModifier_GenerateNewTableForRead?1:0)|
            (t.ReadVisibilityScopeModifier_DirtyRead?2:0)|(t.ValuesLazyLoadingIsOn?4:0);
        void Set(int state){
            t.ReadVisibilityScopeModifier_GenerateNewTableForRead=(state&1)!=0;
            t.ReadVisibilityScopeModifier_DirtyRead=(state&2)!=0;
            t.ValuesLazyLoadingIsOn=(state&4)!=0;
        }
        Console.WriteLine($"flags {phase} {role} initial {Flags()}");
        string Observe(){
            var result=new List<string>();
            foreach(string name in new[]{"a","b"}){
                foreach(bool scope in new[]{false,true}){
                    foreach(int k in new[]{1,2,3}){
                        var r=t.Select<int,int>(name,k,scope);
                        result.Add(r.Exists?r.Value.ToString():"-");
                    }
                    var rows=t.SelectForward<int,int>(name,scope);
                    result.Add(string.Join(",",rows.Select(r=>$"{r.Key}={r.Value}")));
                }
            }
            return string.Join(";",result);
        }
        for(int start=0;start<8;start++){
            for(int next=0;next<8;next++){
                Set(start);
                string before=Observe();
                Set(next);
                Console.WriteLine($"flags {phase} {role} {start} {next} {Flags()} {before} {Observe()}");
            }
        }
    }

    public static void Transitions(string path){
        using var store=new ScanStore(path);
        var e=store.Engine;
        using var t=e.GetTransaction();
        t.SynchronizeTables("a","b");
        void Check(string phase){
            Flags(t,phase,"owner");
            Task.Run(()=>{
                using var r=e.GetTransaction();
                Flags(r,phase,"reader");
            }).GetAwaiter().GetResult();
        }
        void Edit(int n){
            foreach(var name in new[]{"a","b"}){
                t.Insert(name,1,n);
                t.RemoveKey<int>(name,2);
                t.Insert(name,3,n+1);
                n+=10;
            }
        }
        Check("empty");
        foreach(var name in new[]{"a","b"}){
            t.Insert(name,1,1);
            t.Insert(name,2,2);
        }
        t.Commit();
        store.CheckMixed(path,"a","b");
        Check("base");
        Edit(30);
        Check("pending");
        t.Rollback();
        Check("rolled");
        Edit(50);
        Check("pending2");
        t.Commit();
        Check("committed");
    }

    public static void Run(string path){
        using var store=new ScanStore(path);
        var e=store.Engine;
        using var w=e.GetTransaction();
        w.SynchronizeTables("a","b","parent");
        int counter=0;
        var sub=w.InsertTable<int>("parent",7,0);
        foreach(var k in new[]{"aa","ab","ac","ba","bb","bc","bd","ca","cb","cc","da"}){
            w.Insert("a",k,++counter);
            sub.Insert(k,100+counter);
        }
        w.Insert("b","ab",201);
        w.Insert("b","bb",202);
        w.Insert("b","be",203);
        w.Insert("b","cb",204);
        w.Commit();
        store.CheckMixed(path,"a","b");
        store.CheckMixed(path,"a","parent");
        void Check(string phase){
            Read(w,phase,"owner");
            Task.Run(()=>{
                using var r=e.GetTransaction();
                Read(r,phase,"reader");
            }).GetAwaiter().GetResult();
        }
        Check("base");
        void Edit(int delta){
            w.Insert("a","bb",delta);
            w.Insert("a","be",delta+1);
            w.RemoveKey<string>("a","bc");
            w.Insert("b","aa",delta+2);
            w.Insert("b","bb",delta+3);
            w.RemoveKey<string>("b","ab");
            var child=w.InsertTable<int>("parent",7,0);
            child.Insert("bb",delta+100);
            child.Insert("be",delta+101);
            child.RemoveKey("bc");
        }
        Edit(300);
        Check("pending");
        w.Rollback();
        Check("rolled");
        Edit(500);
        Check("pending2");
        w.Commit();
        Check("committed");
    }
}
