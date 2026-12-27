using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;

static class NestedMembers {
    static int Bit(bool v)=>v?1:0;
    static string Describe(Func<NestedTable> open){
        try{
            using var t=open();
            var before=Bit(t.ValuesLazyLoadingIsOn);
            t.ValuesLazyLoadingIsOn=!t.ValuesLazyLoadingIsOn;
            return $"{before}{Bit(t.ValuesLazyLoadingIsOn)}:{t.Count()}";
        }catch(Exception ex){return ex.GetType().Name;}
    }
    static void Slots(DBreezeEngine db,string m){
        string table="slots";
        foreach(bool lazy in new[]{false,true}){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=lazy;
            foreach(string k in new[]{null,"","p"}){
                int n=k==null?0:k==""?1:2;
                Console.WriteLine($"absent {m} {Bit(lazy)} {n} {Describe(()=>tx.SelectTable("missing",k,0))}");
            }
            Console.WriteLine($"absent {m} {Bit(lazy)} 3 {Describe(()=>tx.SelectTable<object>("missing",new object(),0))}");
        }
        foreach(bool lazy in new[]{false,true}){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=lazy;
            using var top=tx.InsertTable(table,"p",0);
            using var second=top.GetTable("q",1);
            using var third=second.GetTable("r",2);
            third.Insert(1,111);
            Console.WriteLine($"open {m} {Bit(lazy)} {Bit(top.ValuesLazyLoadingIsOn)}{Bit(second.ValuesLazyLoadingIsOn)}{Bit(third.ValuesLazyLoadingIsOn)} {top.Count()} {second.Count()} {third.Count()}");
            tx.Commit();
        }
        foreach(bool lazy in new[]{false,true})foreach(bool active in new[]{false,true}){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=lazy;
            if(active)tx.Insert(table,"active",1);
            int k=0;
            foreach(uint slot in new uint[]{0,1,2,7,0x4000000,0x4000001,0x4000002,uint.MaxValue}){
                using var first=tx.SelectTable(table,"p",slot);
                using var child=first.GetTable("q",1);
                string a=Describe(()=>tx.SelectTable(table,"p",slot));
                string b=Describe(()=>tx.Select<byte[],byte[]>(table,[(byte)'p']).GetTable(slot));
                string c=Describe(()=>first.GetTable("q",slot));
                string d=Describe(()=>child.GetTable("r",slot));
                string e=Describe(()=>first.GetTable("absent",slot));
                string f=Describe(()=>tx.SelectTable(table,"absent",slot));
                Console.WriteLine($"slot {m} {Bit(lazy)} {Bit(active)} {k++} {a} {b} {c} {d} {e} {f}");
            }
            using var row=tx.SelectTable(table,"p",0);
            using var empty=tx.SelectTable(table,"none",0);
            var results=new Func<NestedTable>[]{
                ()=>tx.SelectTable<string>(table,null,0),()=>tx.SelectTable<object>(table,new object(),0),
                ()=>row.GetTable<string>(null,0),()=>row.GetTable<object>(new object(),0),
                ()=>empty.GetTable<string>(null,0),()=>empty.GetTable<object>(new object(),0)
            };
            for(int i=0;i<results.Length;i++)Console.WriteLine($"invalid {m} {Bit(lazy)} {Bit(active)} {i} {Describe(results[i])}");
            tx.Rollback();
        }
    }

    static void Depth(DBreezeEngine db,string m){
        string table="levels";
        for(int variant=0;variant<4;variant++){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=(variant&1)!=0;
            uint a=(variant&2)!=0?0x4000000U:0;
#if DBREEZE_144
            if (a != 0) {
                string first=Describe(()=>tx.InsertTable(table,"p",a));
                using var p0=tx.InsertTable(table,"p",0);
                string middle=Describe(()=>p0.GetTable("q",a+1));
                using var q1=p0.GetTable("q",1);
                string last=Describe(()=>q1.GetTable("r",a+2));
                using var r2=q1.GetTable("r",2);
                Console.WriteLine($"add {m} {variant} {first} {middle} {last} {p0.Count()}/{q1.Count()}/{r2.Count()}");
                tx.Commit();
                continue;
            }
#endif
            using var outer=tx.InsertTable(table,"p",a);
            using var q=outer.GetTable("q",a+1);
            using var r=q.GetTable("r",a+2);
            r.Insert(variant,variant+1);
            Console.WriteLine($"add {m} {variant} {Bit(tx.ValuesLazyLoadingIsOn)}{Bit(outer.ValuesLazyLoadingIsOn)}{Bit(q.ValuesLazyLoadingIsOn)}{Bit(r.ValuesLazyLoadingIsOn)} {outer.Count()}/{q.Count()}/{r.Count()}");
            tx.Commit();
        }
        foreach(bool lazy in new[]{false,true})foreach(bool active in new[]{false,true}){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=lazy;
            if(active)tx.Insert(table,"active",1);
            using var outer=tx.SelectTable(table,"p",0);
            using var second=outer.GetTable("q",1);
            int i=0;
            foreach(uint slot in new uint[]{0,1,2,7,0x4000000,0x4000001,0x4000002,uint.MaxValue}){
                string q=Describe(()=>outer.GetTable("q",slot));
                string r=Describe(()=>second.GetTable("r",slot));
                string s=Describe(()=>outer.Select<string,byte[]>("q").GetTable(slot));
                string t=Describe(()=>second.Select<string,byte[]>("r").GetTable(slot));
                Console.WriteLine($"depth {m} {Bit(lazy)} {Bit(active)} {i++} {q} {r} {s} {t}");
            }
            tx.Rollback();
        }
        foreach(bool child in new[]{false,true})foreach(bool lazy in new[]{false,true})for(int kind=0;kind<4;kind++){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=lazy;
            string name=$"input-{child}-{lazy}-{kind}";
            using var parent=child?tx.InsertTable(name,0,0):null;
            NestedTable Open(){
                if(child)return kind switch{
                    0=>parent.GetTable<string>(null,0),1=>parent.GetTable<object>(new object(),0),
                    2=>parent.GetTable("",0),_=>parent.GetTable("Z",0x4000000)
                };
                return kind switch{
                    0=>tx.InsertTable<string>(name,null,0),1=>tx.InsertTable<object>(name,new object(),0),
                    2=>tx.InsertTable(name,"",0),_=>tx.InsertTable(name,"Z",0x4000000)
                };
            }
            var value=Describe(Open);
            Console.WriteLine($"writekey {m} {Bit(child)} {Bit(lazy)} {kind} {value}");
            tx.Rollback();
        }
    }

    static void Failure(DBreezeEngine db,string m){
        for(int op=0;op<4;op++)foreach(bool child in new[]{false,true}){
            string table=$"fail-{op}-{child}";
            string label=$"{m} {op} {Bit(child)}";
            using(var tx=db.GetTransaction()){
                tx.Insert(table,"x",3);
                using var sub=tx.InsertTable(table,"p",0);
                sub.Insert(1,111);
                tx.Commit();
            }
            using(var tx=db.GetTransaction()){
                tx.Insert(table,"x",5);
                using var sub=tx.InsertTable(table,"p",0);
                sub.Insert(2,222);
                NestedTable Open(){
                    if(child)return op switch{
                        0=>sub.GetTable<string>(null,0),1=>sub.GetTable<object>(new object(),0),
                        2=>sub.GetTable("",0),_=>sub.GetTable(3,0)
                    };
                    return op switch{
                        0=>tx.InsertTable<string>(table,null,0),1=>tx.InsertTable<object>(table,new object(),0),
                        2=>tx.InsertTable(table,"",0),_=>tx.InsertTable(table,"z",0)
                    };
                }
                var result=Describe(Open);
                Console.WriteLine($"fail {label} {result} {tx.Select<string,int>(table,"x").Value} {sub.Count()}");
                tx.Commit();
            }
            using(var tx=db.GetTransaction()){
                using var sub=tx.SelectTable(table,"p",0);
                Console.WriteLine($"stored {label} {tx.Select<string,int>(table,"x").Value} {sub.Count()}");
            }
        }
    }

    static void Scope(DBreezeEngine db,string m){
        for(int op=0;op<4;op++)foreach(bool child in new[]{false,true}){
            string table=$"scope-{op}-{child}";
            string label=$"{m} {op} {Bit(child)}";
            using(var tx=db.GetTransaction()){
                tx.Insert(table,"x",3);
                using var sub=tx.InsertTable(table,"p",0);
                sub.Insert(1,111);sub.Insert(3,333);
                using var peer=tx.InsertTable(table,"p",1);
                peer.Insert(5,555);
                tx.Commit();
            }
            string Check(Transaction tx){
                using var sub=tx.SelectTable(table,"p",0);
                using var peer=tx.SelectTable(table,"p",1);
                return $"{tx.Select<string,int>(table,"x").Value} {sub.Count()} {sub.Select<int,int>(1).Value} {sub.Select<int,int>(2).Value} {sub.Select<int,int>(3).Value} {peer.Select<int,int>(5).Value}";
            }
            using(var tx=db.GetTransaction()){
                tx.Insert(table,"x",5);
                using var sub=tx.InsertTable(table,"p",0);
                using var peer=tx.InsertTable(table,"p",1);
                peer.Insert(5,556);
                if(op==3)sub.Technical_SetTable_OverwriteIsNotAllowed();
                sub.Insert(1,112);
                if(op>0)sub.Insert(2,222);
                if(op>1)sub.RemoveKey<int>(3);
                string err=Describe(()=>child?sub.GetTable<string>(null,0):tx.InsertTable<string>(table,null,0));
                Console.WriteLine($"scope {label} {err} {Check(tx)}");
                tx.Commit();
            }
            using(var tx=db.GetTransaction()){
                Console.WriteLine($"result {label} {Check(tx)}");
            }
        }
    }

    static void Handles(DBreezeEngine db,string m){
        string table="leases";
        int next=0;
        for(int route=0;route<3;route++)for(int flag=0;flag<2;flag++)for(int close=0;close<5;close++)for(int finish=0;finish<4;finish++){
            int id=++next;
            byte[] p;
            using(var tx=db.GetTransaction()){
                using var seed=tx.InsertTable(table,id,0);
                var t=route==2?seed.GetTable(1,1):seed;
                t.Insert(1,12,out p);
                t.Dispose();
                tx.Commit();
            }
            NestedTable read;
            NestedTable parent=null;
            using(var tx=db.GetTransaction()){
                if(route==0)read=tx.SelectTable(table,id,0);
                else if(route==1)read=tx.Select<int,byte[]>(table,id).GetTable(0);
                else{
                    parent=tx.SelectTable(table,id,0);
                    read=parent.GetTable(1,1);
                }
                if(flag==0){
#if DBREEZE_144
                    try {
                        read.Technical_SetTable_OverwriteIsNotAllowed();
                        throw new InvalidDataException("A read handle changed the overwrite policy");
                    }
                    catch(DBreeze.Exceptions.DBreezeException ex) when
                        (ex.Message=="Changing data after SelectTable is not permitted, use InsertTable instead!") {}
#else
                    read.Technical_SetTable_OverwriteIsNotAllowed();
#endif
                }
                if(close==1)read.CloseTable();
                if(close==2){read.Dispose();read.CloseTable();}
            }
            bool first;
            using(var tx=db.GetTransaction()){
                var top=tx.InsertTable(table,id,0);
                var t=route==2?top.GetTable(1,1):top;
                if(flag==1)t.Technical_SetTable_OverwriteIsNotAllowed();
                if(close==3)read.Dispose();
                t.Insert(1,13,out var q);
                first=p.SequenceEqual(q);
                if(finish<2)t.CloseTable();
                if(finish%2==0)tx.Commit();else tx.Rollback();
            }
            if(close==4)read.CloseTable();
            using(var tx=db.GetTransaction()){
                var top=tx.InsertTable(table,id,0);
                var t=route==2?top.GetTable(1,1):top;
                var row=t.Select<int,int>(1);
                var value=row.Value;
                var addr=row.LinkToValue;
                t.Insert(1,14,out var last);
                Console.WriteLine($"lease {m} {route} {flag} {close} {finish} {Bit(first)} {value} {Bit(addr.SequenceEqual(last))}");
                tx.Rollback();
            }
            GC.KeepAlive(parent);GC.KeepAlive(read);
        }
    }
    public static void Persist(string operation,string folder){
        using var e=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=folder});
        foreach(bool child in new[]{false,true}){
            string table=child?"child":"root";
            if(operation=="write"){
                using(var tx=e.GetTransaction()){
                    tx.Insert(table,"x",3);
                    using var sub=tx.InsertTable(table,"p",0);
                    sub.Insert(1,111);
                    sub.Insert(3,333);
                    tx.Commit();
                }
                using(var tx=e.GetTransaction()){
                    tx.Insert(table,"x",5);
                    using var sub=tx.InsertTable(table,"p",0);
                    sub.Insert(1,112);
                    sub.Insert(2,222);
                    string err=Describe(()=>child?sub.GetTable<string>(null,0):tx.InsertTable<string>(table,null,0));
#if DBREEZE_144
                    if(err!="DBreezeException")throw new Exception(err);
#else
                    if(err!="NullReferenceException")throw new Exception(err);
#endif
                    tx.Commit();
                }
            }
            using(var tx=e.GetTransaction()){
                using var sub=tx.SelectTable(table,"p",0);
                var rows=string.Join(",",sub.SelectForward<int,int>().Select(r=>$"{r.Key}={r.Value}"));
                Console.WriteLine($"{table} {tx.Select<string,int>(table,"x").Value} {sub.Count()} {sub.Select<int,int>(2).Exists} {rows}");
            }
        }
    }

    public static void Run(){
        string folder=Path.Combine(MemoryIsolation.Folder,"nested-members");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            Slots(store.Engine,m);
            Depth(store.Engine,m);
            Failure(store.Engine,m);
            Scope(store.Engine,m);
            Handles(store.Engine,m);
        }
    }
}
