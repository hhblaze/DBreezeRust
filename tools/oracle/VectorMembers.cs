using DBreeze;
using DBreeze.HNSW;
using DBreeze.Transactions;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;
using D = DBreeze.Transactions.Transaction.VectorTableParameters<double[]>;

static partial class VectorMembers {
    static int Bit(bool enable)=>enable?1:0;
    static string Print(TurboQuantParams p)=>p==null?"null":$"{(int)p.Mode},{p.BitWidth},{p.RandomSeed},{Bit(p.IsEnabled)}";
    static string Try(Func<string> call){
        try{return call();}
        catch(Exception ex){return ex.GetBaseException().GetType().Name;}
    }
    static void Objects(){
        var f=new F();
        var d=new D();
        Console.WriteLine($"defaults f {f.QuantityOfLogicalProcessorToCompute} {f.BucketSize} {(int)f.NeighbourSelection} {Bit(f.GetItem==null)} {Print(f.TurboQuant)}");
        Console.WriteLine($"defaults d {d.QuantityOfLogicalProcessorToCompute} {d.BucketSize} {(int)d.NeighbourSelection} {Bit(d.GetItem==null)} {Print(d.TurboQuant)}");
        foreach(int mode in new[]{int.MinValue,-1,0,1,2,3,int.MaxValue})
        foreach(int width in new[]{int.MinValue,-1,0,1,2,3,4,5,6,7,8,9,256,int.MaxValue})
        foreach(int seed in new[]{int.MinValue,-42,0,42,int.MaxValue}){
            f.TurboQuant.Mode=(eTurboQuantMode)mode;
            f.TurboQuant.BitWidth=width;
            f.TurboQuant.RandomSeed=seed;
            var copy=f.TurboQuant.Clone();
            f.TurboQuant.Mode=eTurboQuantMode.None;
            f.TurboQuant.BitWidth=-7;
            f.TurboQuant.RandomSeed=16;
            Console.WriteLine($"clone {Print(copy)} {Print(f.TurboQuant)} {Print(d.TurboQuant)}");
        }
        foreach(int cpu in new[]{int.MinValue,-1,0,1,2,int.MaxValue})
        foreach(int size in new[]{int.MinValue,-1,0,1,17,100000,int.MaxValue})
        foreach(int selection in new[]{-1,0,1,2})
        foreach(long id in new[]{long.MinValue,-1,0,1,long.MaxValue}){
            f.GetItem=k=>k<0?null:new float[]{k,size};
            d.GetItem=k=>k==0?null:new double[]{k,cpu};
            f.QuantityOfLogicalProcessorToCompute=d.QuantityOfLogicalProcessorToCompute=cpu;
            f.BucketSize=d.BucketSize=size;
            f.NeighbourSelection=(F.eNeighbourSelectionHeuristic)selection;
            d.NeighbourSelection=(D.eNeighbourSelectionHeuristic)selection;
            var x=f.GetItem(id);
            var y=d.GetItem(id);
            string a=x==null?"null":string.Join("",x.Select(v=>BitConverter.SingleToUInt32Bits(v).ToString("X8")));
            string b=y==null?"null":string.Join("",y.Select(v=>BitConverter.DoubleToUInt64Bits(v).ToString("X16")));
            Console.WriteLine($"params {f.QuantityOfLogicalProcessorToCompute} {f.BucketSize} {(int)f.NeighbourSelection} {a} {d.QuantityOfLogicalProcessorToCompute} {d.BucketSize} {(int)d.NeighbourSelection} {b}");
        }
    }
    static string Stored(Transaction t,string table)=>string.Join(",",t.SelectForward<byte[],byte[]>(table).Select(r=>r.Key[0] switch{
        3=>"3/"+Convert.ToHexString(r.Key),4=>"4/"+Convert.ToHexString(r.Value),6 or 7=>r.Key[0]+"/"+Convert.ToHexString(r.Value),_=>r.Key[0].ToString()
    }));
    // A created sequence must not claim the first loader or normalize
    // the caller's coordinates before the first MoveNext.
    static void Lazy(DBreezeEngine db,string m){
        foreach(bool single in new[]{true,false}){
            string kind=single?"f":"d";
            string table="deferred"+kind;
            using(var seed=db.GetTransaction()){
                if(single)seed.VectorsInsert(table,new List<(long,float[])>{(3,[3,4])},new F{QuantityOfLogicalProcessorToCompute=1});
                else seed.VectorsInsert(table,new List<(long,double[])>{(3,[3,4])},new D{QuantityOfLogicalProcessorToCompute=1});
                seed.Commit();
            }
            foreach(int op in Enumerable.Range(0,6))
            foreach(int owner in new[]{0,1})
            foreach(int take in new[]{0,1,2}){
                if(op>=3 && (owner==1||take!=1))continue;
                using var tx=db.GetTransaction();
                int original=tx.ManagedThreadId;
                if(owner==0)tx.ManagedThreadId=-1;
                F a=new(){GetItem=id=>[1,0]},b=new(){GetItem=id=>[0,1]};
                D c=new(){GetItem=id=>[1,0]},d=new(){GetItem=id=>[0,1]};
                float[] f=[3,4]; double[] g=[3,4];
                var ids=new List<long>{3,3};
                string stage="call";
                string Read<T>(IEnumerable<T> rows){
                    stage="iter";
                    using var it=rows.GetEnumerator();
                    stage="next";
                    int count=0;
                    while(count<take && it.MoveNext())count++;
                    return count.ToString();
                }
                string result=Try(()=>{
                    switch(op){
                        case 0: return single?Read(tx.VectorsGetAll(table,a)):Read(tx.VectorsGetAll(table,c));
                        case 1: return single?Read(tx.VectorsGetByExternalId(table,ids,a)):Read(tx.VectorsGetByExternalId(table,ids,c));
                        case 2: return single?Read(tx.VectorsSearchSimilar(table,f,10,a)):Read(tx.VectorsSearchSimilar(table,g,10,c));
                        case 3: return (single?tx.VectorsCount(table,a):tx.VectorsCount(table,c)).ToString();
                        case 4:
                            if(single)tx.VectorsInsert(table,new List<(long,float[])>{(4,f)},a);
                            else tx.VectorsInsert(table,new List<(long,double[])>{(4,g)},c);
                            break;
                        case 5:
                            if(single)tx.VectorsRemove(table,ids,a);
                            else tx.VectorsRemove(table,ids,c);
                            break;
                    }
                    return "ok";
                });
                tx.ManagedThreadId=original;
                string point=single?Entries(tx.VectorsGetAll(table,b)):Entries(tx.VectorsGetAll(table,d));
                Console.WriteLine($"defer{op} {m} {kind} {owner} {take} {stage} {result} {(single?Hex(f):Hex(g))} {point}");
            }
        }
    }

    static void Bind(DBreezeEngine db,string m){
        for(int variant=0;variant<9;variant++){
            string table="load"+variant;
            using(var t=db.GetTransaction()){
                t.VectorsInsert(table,new List<(long,float[])>{(3,new float[]{3,4})},new F{QuantityOfLogicalProcessorToCompute=1});
                t.Commit();
            }
            using var tx=db.GetTransaction();
            var f=new F{GetItem=k=>new float[]{5,6}};
            var d=new D{GetItem=k=>new double[]{7,8}};
            var f2=new F{GetItem=k=>new float[]{9,10}};
            var d2=new D{GetItem=k=>new double[]{11,12}};
            var lazy=tx.VectorsGetAll(table,f);
            if(variant%3==0)tx.VectorsCount(table,f);
            if(variant%3==1)tx.VectorsCount(table,f2);
            if(variant%3==2)tx.VectorsCount<float[]>(table);
            tx.VectorsCount(table,d);
            d.GetItem=k=>null;
            f.GetItem=k=>null;
            if(variant/3==1)tx.Commit();
            if(variant/3==2)tx.Rollback();
            string One(float[] v)=>v==null?"null":string.Join("",v.Select(x=>BitConverter.SingleToUInt32Bits(x).ToString("X8")));
            string Two(double[] v)=>v==null?"null":string.Join("",v.Select(x=>BitConverter.DoubleToUInt64Bits(x).ToString("X16")));
            var a=Try(()=>One(lazy.Single().Item2));
            var b=Try(()=>Two(tx.VectorsGetAll(table,d2).Single().Item2));
            var c=Try(()=>One(tx.VectorsGetByExternalId(table,new List<long>{3},f2).Single().Item2));
            Console.WriteLine($"bind {m} {variant} {a} {b} {c}");
        }
    }
    static void BindQuant(DBreezeEngine db,string m){
        int n=0;
        foreach(int mode in new[]{0,1,2})
        foreach(int width in new[]{0,1,4,8})
        foreach(int change in new[]{0,1,2,3,4}){
            string table="quant"+n++;
            using(var t=db.GetTransaction()){
                var q=new TurboQuantParams {Mode=(eTurboQuantMode)mode,BitWidth=width,RandomSeed=-33};
                var p=new F{QuantityOfLogicalProcessorToCompute=1,TurboQuant=q};
                t.VectorsCount(table,p);
                if(change==1)q.BitWidth=6;
                if(change==2)q.Mode=mode==1?eTurboQuantMode.InnerProduct:eTurboQuantMode.MSE;
                if(change==3)q.RandomSeed=115;
                if(change==4)p.TurboQuant=new TurboQuantParams();
                t.VectorsInsert(table,new List<(long,float[])>{(12,new float[]{3,0,-4,0})},new F());
                t.Commit();
            }
            using var read=db.GetTransaction();
            Console.WriteLine($"quant {m} {mode} {width} {change} {Stored(read,table)}");
        }
    }
    public static void BoundsOnly(){
        string folder=Path.Combine(MemoryIsolation.Folder,"vector-bounds");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            Bounds(store.Engine,m);
        }
    }
    static void Bounds(DBreezeEngine db,string m,string action="bounds-write"){
        int n=0;
        foreach(int mode in new[]{-1,0,1,2,3})
        foreach(int size in new[]{0,-1,1,100000})
        foreach(int width in new[]{-1,0,1,4,8,9,10}){
            string table="inv"+n++;
            if(action=="bounds-write"){
                using var t=db.GetTransaction();
                var p=new F{QuantityOfLogicalProcessorToCompute=1,BucketSize=size,TurboQuant=new TurboQuantParams{Mode=(eTurboQuantMode)mode,BitWidth=width}};
                var before=t.VectorsCount(table,p);
                float[] point=[3,0,-4,0];
                var write=Try(()=>{t.VectorsInsert(table,new List<(long,float[])>{(1,point)},p);return "ok";});
                var rows=t.Count(table);
                t.Commit();
                Console.WriteLine($"boundary {m} {mode} {size} {width} {before} {write} {Hex(point)} {rows}");
            }else if(action=="bounds-add"){
                using var t=db.GetTransaction();
                t.VectorsInsert(table,new List<(long,float[])>{(2,[0,1,0,0])},new F{QuantityOfLogicalProcessorToCompute=1});
                t.Commit();
            }
            using var read=db.GetTransaction();
            var count=read.VectorsCount<float[]>(table);
            var points=Entries(read.VectorsGetAll<float[]>(table));
            var raw=string.Join(",",read.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value)));
            Console.WriteLine($"after {m} {mode} {size} {width} {count} [{points}] [{raw}]");
        }
    }
    static string Hex<T>(T point){
        if(point==null)return "null";
        if(point is float[] f)return string.Join("",f.Select(x=>BitConverter.SingleToUInt32Bits(x).ToString("X8")));
        if(point is double[] d)return string.Join("",d.Select(x=>BitConverter.DoubleToUInt64Bits(x).ToString("X16")));
        throw new NotSupportedException();
    }
    static string Entries<T>(IEnumerable<(long,T)> rows)=>string.Join(",",rows.Select(r=>$"{r.Item1}/{Hex(r.Item2)}"));
    static void Check<T>(Transaction t,string table,Transaction.VectorTableParameters<T> p,string tag){
        var ids=new List<long>{2,10,-7,11,2,11,12,99,-7};
        Console.WriteLine($"counts {tag} {t.VectorsCount(table,p)} {t.VectorsCount(table,p,true)}");
        foreach(bool ignore in new[]{true,false}){
            Console.WriteLine($"all {tag} {Bit(ignore)} [{Entries(t.VectorsGetAll(table,p,ignore))}]");
            Console.WriteLine($"ids {tag} {Bit(ignore)} [{Entries(t.VectorsGetByExternalId(table,ids,p,ignore))}]");
            foreach(int k in new[]{-1,0,1,2,10}){
                if(p is F f){
                    var q=new float[]{4,-2,3,7};
                    var hits=t.VectorsSearchSimilar(table,q,k,f,ignore).ToArray();
                    Console.WriteLine($"query {tag} {Bit(ignore)} {k} {Hex(q)} [{string.Join(",",hits.Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}"))}]");
                }else if(p is D d){
                    var q=new double[]{4,-2,3,7};
                    var hits=t.VectorsSearchSimilar(table,q,k,d,ignore).ToArray();
                    Console.WriteLine($"query {tag} {Bit(ignore)} {k} {Hex(q)} [{string.Join(",",hits.Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}"))}]");
                }
            }
        }
    }
    static void Insert<T>(Transaction t,string table,Transaction.VectorTableParameters<T> p,int step,string tag){
        List<(long,double[])> rows=step==0?
            new(){(-7,new double[]{0,0,0,0}),(2,new double[]{3,4,0,0}),(10,new double[]{2,1,-1,8}),(11,new double[]{1E-14,0,1E-14,0})}:
            new(){(2,new double[]{3,0,-1,-1}),(12,new double[]{1,3,-7,5})};
        if(p is F f){
            var points=rows.Select(x=>(x.Item1,x.Item2.Select(d=>(float)d).ToArray())).ToList();
            t.VectorsInsert(table,points,f);
            Console.WriteLine($"insert {tag} {Entries(points)}");
        }else if(p is D d){
            t.VectorsInsert(table,rows,d);
            Console.WriteLine($"insert {tag} {Entries(rows)}");
        }
    }
    static void Flow<T>(DBreezeEngine db,string m,string table,Transaction.VectorTableParameters<T> p){
        var tag=$"{m} {table}";
        using(var t=db.GetTransaction()){
            t.VectorsRemove(table,null,p);
            if(p is F f)t.VectorsInsert(table,null,f);
            if(p is D d)t.VectorsInsert(table,null,d);
            if(t.VectorsGetByExternalId(table,null,p).Any())throw new Exception("null ids");
            Check(t,table,p,tag+" empty");
            Insert(t,table,p,0,tag+" seed");
            t.Commit();
        }
        using(var t=db.GetTransaction()){
            Check(t,table,p,tag+" seed");
            t.VectorsRemove(table,new List<long>{-7,2,2,0},p);
            Check(t,table,p,tag+" undo");
            t.Rollback();
        }
        using(var t=db.GetTransaction()){
            Check(t,table,p,tag+" back");
            t.VectorsRemove(table,new List<long>{10,2,2,99},p);
            t.Commit();
        }
        using(var t=db.GetTransaction()){
            Check(t,table,p,tag+" remove");
            Insert(t,table,p,1,tag+" change");
            t.Commit();
        }
        using(var t=db.GetTransaction()){
            Check(t,table,p,tag+" change");
            t.VectorsRemove(table,new List<long>(),p);
            t.VectorsRemove(table,new List<long>{-7,2,10,11,12},p);
            t.Commit();
        }
        using(var t=db.GetTransaction())Check(t,table,p,tag+" final");
    }
    static void Flows(DBreezeEngine db,string m){
        Flow(db,m,"f",new F{QuantityOfLogicalProcessorToCompute=1});
        Flow(db,m,"d",new D{QuantityOfLogicalProcessorToCompute=1,TurboQuant=null});
        foreach(int mode in new[]{1,2}){
            foreach(int bits in new[]{1,4,8,9}){
                if(mode==1 && bits==9)continue;
                Flow(db,m,$"q{mode}{bits}",new F{QuantityOfLogicalProcessorToCompute=1,TurboQuant=new TurboQuantParams{
                    Mode=(eTurboQuantMode)mode,BitWidth=bits,RandomSeed=-555}});
            }
        }
    }
    static void Entry(DBreezeEngine db,string m){
        var settings=new F{QuantityOfLogicalProcessorToCompute=1};
        static string Hit(Transaction t,string table,F p)=>string.Join(",",t.VectorsSearchSimilar(table,new float[]{1,0},10,p,true).Select(v=>v.externalId));
        for(int variant=0;variant<7;variant++){
            foreach(long id in new long[]{1,2}){
                string table=$"entry{variant}x{id}";
                using(var t=db.GetTransaction()){
                    t.VectorsInsert(table,new List<(long,float[])>{(1,new float[]{1,0}),(2,new float[]{0,1})},settings);
                    t.Commit();
                }
                using(var t=db.GetTransaction()){
                    switch(variant){
                        case 1:t.VectorsCount(table,settings);break;
                        case 2:t.VectorsGetAll(table,settings).ToArray();break;
                        case 3:Hit(t,table,settings);break;
                        case 4:t.VectorsRemove(table,new List<long>{9},settings);break;
                        case 5:t.VectorsCount(table,settings);t.Commit();break;
                        case 6:t.VectorsCount(table,settings);t.Rollback();break;
                    }
                    t.VectorsRemove(table,new List<long>{id},settings);
                    var current=string.Join(",",t.VectorsGetAll(table,settings).Select(x=>x.Item1));
                    Console.WriteLine($"entry {m} {variant} {id} {t.VectorsCount(table,settings)} {current} {Hit(t,table,settings)} {Hit(t,table,settings)}");
                    t.Commit();
                }
                using var fresh=db.GetTransaction();
                Console.WriteLine($"fresh {m} {variant} {id} {Hit(fresh,table,settings)}");
            }
        }
    }
    // ArrayInputs covers rejected empty arrays. Use nonempty vectors for byte comparisons.
    static void Coordinates<T>(DBreezeEngine db,string m,string kind,int step) where T:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=8};
        foreach(int n in new[]{1,2,3,4,5,7,8,9,15,16,17,31,32,63,128,384,769,1024}){
            string table=$"coords{kind}{n}";
            if(step<2){
                using var t=db.GetTransaction();
                if(step==1)t.VectorsRemove(table,new List<long>{1},p);
                var rows=(step==0?new[]{1,2}:new[]{3}).Select(id=>{
                    var a=Enumerable.Range(0,n).Select(i=>(double)((i*17+id*13)%31-15)).ToArray();
                    return ((long)id,p is F?(T)(object)Array.ConvertAll(a,x=>(float)x):(T)(object)a);
                }).ToList();
                if(p is F f)t.VectorsInsert(table,(List<(long,float[])>)(object)rows,f);
                if(p is D d)t.VectorsInsert(table,(List<(long,double[])>)(object)rows,d);
                t.Commit();
            }
            using var read=db.GetTransaction();
            var bytes=read.SelectForward<byte[],byte[]>(table).Where(r=>r.Key[0]==5)
                .Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value)).ToList();
            var ids=read.VectorsGetByExternalId(table,new List<long>{1,2,3},p,true)
                .Select(r=>$"{r.Item1}/{((Array)(object)r.Item2).Length}");
            Console.WriteLine($"coordinate-bytes {m} {kind} {step} {n} [{string.Join(",",ids)}] [{string.Join(",",bytes)}]");
        }
    }

    static void Payload(DBreezeEngine db,string m,int step){
        Coordinates<float[]>(db,m,"f",step);
        Coordinates<double[]>(db,m,"d",step);
    }

    // Both engines create these graphs independently. Compare the caller's
    // arrays, stored rows, extension by a second writer and soft deletion.
    // Exercise the regular insert path. If validation rejects a batch,
    // retry it after changing only the non-finite components to zero.
    static string InsertFinite<T>(Transaction tx,string table,List<(long,T)> rows,Transaction.VectorTableParameters<T> p){
        void Insert(){
            if(p is F f)tx.VectorsInsert(table,(List<(long,float[])>)(object)rows,f);
            else tx.VectorsInsert(table,(List<(long,double[])>)(object)rows,(D)(object)p);
        }
        var original=Entries(rows);
        var count=tx.Count(table);
        string result=Try(()=>{Insert();return "ok";});
        if(original!=Entries(rows))throw new Exception("Input changed during validation");
        if(result!="ok"){
            if(tx.Count(table)!=count)throw new Exception("Partial vector write");
            foreach(var (_,point) in rows){
                if(point is float[] f){
                    for(int i=0;i<f.Length;i++)if(!float.IsFinite(f[i]))f[i]=0;
                }else if(point is double[] d){
                    for(int i=0;i<d.Length;i++)if(!double.IsFinite(d[i]))d[i]=0;
                }
            }
            Insert();
        }
        return $"{result} [{original}] [{Entries(rows)}]";
    }

    static void StoredSpecial<T>(DBreezeEngine db,string action,string kind,int count,int pos,int mode) where T:class {
        string name=$"ie{kind}-{count}-{pos}-{mode}";
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=8};
        T Point(int i) {
            double[] a=i!=pos?new double[]{i-2,3-i}:mode switch{
                0=>new double[]{double.NaN,1},
                1=>new double[]{double.PositiveInfinity,-2},
                2=>new double[]{double.NegativeInfinity,2},
                3=>new double[]{p is F?float.MaxValue:double.MaxValue,-3},
                _=>new double[]{double.Epsilon,double.Epsilon}};
            return p is F?(T)(object)Array.ConvertAll(a,x=>(float)x):(T)(object)a;
        }
        using var tx=db.GetTransaction();
        if(action=="special-seed" || action=="special-extend"){
            var rows=action=="special-seed"
                ?Enumerable.Range(0,count).Select(i=>((long)(i+1),Point(i))).ToList()
                :new List<(long,T)>{(count+1,Point(count))};
            string state=InsertFinite(tx,name,rows,p);
            tx.Commit();
            Console.WriteLine($"ieee-insert {action} {name} {state}");
            return;
        }
        if(action=="special-raw" || action=="special-added"){
            var rows=tx.SelectForward<byte[],byte[]>(name).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
            Console.WriteLine($"ieee-insert {action} {name} [{string.Join(",",rows)}]");
            return;
        }
        if(action=="special-delete"){
            tx.VectorsRemove(name,new List<long>{pos+1},p);
            tx.Commit();
            return;
        }
        foreach(bool filter in new[]{false,true}){
            string points=Entries(tx.VectorsGetAll(name,p,filter));
            foreach(int k in new[]{1,2,4,10}){
                string hits=p is F f?
                    string.Join(",",tx.VectorsSearchSimilar(name,new float[]{3,4},k,f,filter)
                        .Select(v=>$"{v.externalId}/{BitConverter.SingleToUInt32Bits(v.distance):X8}")):
                    string.Join(",",tx.VectorsSearchSimilar(name,new double[]{3,4},k,(D)(object)p,filter)
                        .Select(v=>$"{v.externalId}/{BitConverter.DoubleToUInt64Bits(v.distance):X16}"));
                string group=action=="special-extended"?"ieee-extend":"stored-special";
                Console.WriteLine($"{group} {action} {name} {Bit(filter)} {k} [{points}] [{hits}]");
            }
        }
    }

    static void IeeeEdges<T>(DBreezeEngine db,string kind) where T:class {
        foreach(int width in new[]{3,4,7,8,9,16,17})
        foreach(int selection in new[]{0,1}){
            string table=$"edges{kind}{width}{selection}";
            var p=new Transaction.VectorTableParameters<T>{
                QuantityOfLogicalProcessorToCompute=1,BucketSize=1,
                NeighbourSelection=(Transaction.VectorTableParameters<T>.eNeighbourSelectionHeuristic)selection
            };
            T Point(int id){
                var a=Enumerable.Range(0,width).Select(i=>(double)((id*19+i*11)%47-23)).ToArray();
                double payload=BitConverter.UInt64BitsToDouble(0x7ff8_4000_0000_0000);
                if(id%13==2)a[0]=payload;
                if(id%13==4)a[^1]=double.PositiveInfinity;
                if(id%13==5)a[width/2]=p is F?float.MaxValue:double.MaxValue;
                if(id%13==6)a[width/2]=double.NegativeInfinity;
                return p is F?(T)(object)Array.ConvertAll(a,x=>(float)x):(T)(object)a;
            }
            using(var tx=db.GetTransaction()){
                foreach(var (first,count) in new[]{(0,1),(1,45)}){
                    var rows=Enumerable.Range(first,count).Select(i=>((long)i,Point(i))).ToList();
                    Console.WriteLine($"ieee-edges {table} input{first} {InsertFinite(tx,table,rows,p)}");
                }
                tx.Commit();
            }
            using var read=db.GetTransaction();
            foreach(var r in read.SelectForward<byte[],byte[]>(table))
                Console.WriteLine($"ieee-edges {table} {Convert.ToHexString(r.Key)} {Convert.ToHexString(r.Value)}");
            foreach(int k in new[]{1,3,7,16,47}){
                string hits=p is F f?
                    string.Join(",",read.VectorsSearchSimilar(table,(float[])(object)Point(0),k,f,true)
                        .Select(v=>$"{v.externalId}/{BitConverter.SingleToUInt32Bits(v.distance):X8}")):
                    string.Join(",",read.VectorsSearchSimilar(table,(double[])(object)Point(0),k,(D)(object)p,true)
                        .Select(v=>$"{v.externalId}/{BitConverter.DoubleToUInt64Bits(v.distance):X16}"));
                Console.WriteLine($"ieee-edges {table} k{k} [{hits}]");
            }
        }
    }

    static void IeeeQuant(DBreezeEngine db,string action){
        foreach(int mode in new[]{1,2})
        foreach(int bits in Enumerable.Range(1,8))
        foreach(int width in new[]{3,8,17}){
            var q=new TurboQuantParams {Mode=(eTurboQuantMode)mode,BitWidth=bits,RandomSeed=-33};
            var p=new F{QuantityOfLogicalProcessorToCompute=1,TurboQuant=q};
            string table=$"quant{mode}_{bits}_{width}";
            float[] Point(int id){
                var a=Enumerable.Range(0,width).Select(i=>(float)((id*19+i*11)%47-23)).ToArray();
                if(id==1)a[0]=BitConverter.UInt32BitsToSingle(0x7fc2_0000);
                if(id==2)a[^1]=float.PositiveInfinity;
                if(id==3)a[width/2]=float.NegativeInfinity;
                if(id==4)a[0]=float.MaxValue;
                if(id==5)Array.Fill(a,float.Epsilon);
                return a;
            }
            using var tx=db.GetTransaction();
            string label=$"ieee-quant {action} {table}";
            if(action=="quant-seed"||action=="quant-add"){
                var rows=(action=="quant-seed"?Enumerable.Range(0,6):Enumerable.Range(6,2))
                    .Select(i=>((long)i,Point(i))).ToList();
                string state=InsertFinite(tx,table,rows,p);
                tx.Commit();
                Console.WriteLine($"{label} input {state}");
                continue;
            }
            foreach(var r in tx.SelectForward<byte[],byte[]>(table))
                Console.WriteLine($"{label} {Convert.ToHexString(r.Key)} {Convert.ToHexString(r.Value)}");
            Console.WriteLine($"{label} all [{Entries(tx.VectorsGetAll(table,p,true))}]");
            var ids=new List<long>{7,3,2,1,1,0};
            Console.WriteLine($"{label} ids [{Entries(tx.VectorsGetByExternalId(table,ids,p,true))}]");
            foreach(int k in new[]{1,3,9}){
                var hits=tx.VectorsSearchSimilar(table,Point(0),k,p,true)
                    .Select(v=>$"{v.externalId}/{BitConverter.SingleToUInt32Bits(v.distance):X8}");
                Console.WriteLine($"{label} k{k} [{string.Join(",",hits)}]");
            }
        }
    }

    static void Widths<T>(DBreezeEngine db,string action,string kind) where T:class {
        T Point(int id,int width){
            var a=Enumerable.Range(0,width).Select(i=>(double)((id*19+i*11)%47-23)).ToArray();
            return typeof(T)==typeof(float[])?(T)(object)Array.ConvertAll(a,x=>(float)x):(T)(object)a;
        }
        void Insert(Transaction tx,string name,List<(long,T)> rows,Transaction.VectorTableParameters<T> p){
            if(p is F f)tx.VectorsInsert(name,(List<(long,float[])>)(object)rows,f);
            else tx.VectorsInsert(name,(List<(long,double[])>)(object)rows,(D)(object)p);
        }
        if(action=="width-try"){
            int[] lengths=[0,1,2,3,4,5,7,8,9,15,16,17,31,32,33,65];
            var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
            foreach(int left in lengths)
            foreach(int right in lengths){
                string table=$"w{kind}_{left}_{right}";
                using var tx=db.GetTransaction();
                var rows=new List<(long,T)>{(1,Point(1,left)),(2,Point(2,right)),(3,Point(3,left==right?left:65))};
                var result=Try(()=>{Insert(tx,table,rows,p);return "ok";});
                Console.WriteLine($"width-try {kind} {left} {right} {result} [{Entries(rows)}]");
                tx.Rollback();
            }
            return;
        }
        int[] shapes=[1,3,7,8,16,33,65];
        for(int mode=0;mode<=(kind=="f"?2:0);mode++)
        for(int step=0;step<shapes.Length;step++)
        foreach(int bucket in new[]{1,32}){
            int dimension=shapes[step];
            string table=$"width{kind}_{mode}_{step}_{bucket}";
            var p=new Transaction.VectorTableParameters<T>{
                QuantityOfLogicalProcessorToCompute=1,BucketSize=bucket,
                TurboQuant=new TurboQuantParams {Mode=(eTurboQuantMode)mode,BitWidth=4,RandomSeed=-33}
            };
            string label=$"width-file {action} {table}";
            void Query(Transaction reader,string key,int width){
                var hits=Try(()=>p is F f?
                    string.Join(",",reader.VectorsSearchSimilar(table,(float[])(object)Point(10,width),9,f,true)
                        .Select(v=>$"{v.externalId}/{BitConverter.SingleToUInt32Bits(v.distance):X8}")):
                    string.Join(",",reader.VectorsSearchSimilar(table,(double[])(object)Point(10,width),9,(D)(object)p,true)
                        .Select(v=>$"{v.externalId}/{BitConverter.DoubleToUInt64Bits(v.distance):X16}")));
                Console.WriteLine($"{label} {key} [{hits}]");
            }
            using(var tx=db.GetTransaction()){
                if(action=="width-seed"||action=="width-add"){
                    bool seed=action=="width-seed";
                    string check=seed?"seed":Try(()=>{
                        Insert(tx,table,new(){(4,Point(4,dimension+1))},p);
                        return "ok";
                    });
                    var rows=Enumerable.Range(seed?1:4,seed?3:2).Select(id=>((long)id,Point(id,dimension))).ToList();
                    Insert(tx,table,rows,p);
                    tx.Commit();
                    Console.WriteLine($"{label} input {check} [{Entries(rows)}]");
                    continue;
                }
                var raw=tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
                Console.WriteLine($"{label} raw [{string.Join(",",raw)}]");
                Console.WriteLine($"{label} all [{Entries(tx.VectorsGetAll(table,p,true))}]");
                Query(tx,"short",dimension-1);
                Query(tx,"long",dimension+1);
                Query(tx,"exact",dimension);
                Query(tx,"repeat",dimension);
            }
            foreach(int width in new[]{dimension+1,dimension}){
                using var fresh=db.GetTransaction();
                Query(fresh,width==dimension?"fresh":"long-fresh",width);
            }
        }
    }

    // Schema effects of an empty RemoveItems, including a nonempty ID
    // list with no matching address. Do not initialize a missing table.
    static void EmptyRemoval<T>(DBreezeEngine db,string m,string kind) where T:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        List<long>[] sets=[null,[],[1],[long.MinValue,0,long.MaxValue,0]];
        for(int seed=0;seed<3;seed++)
        for(int test=0;test<sets.Length;test++)
        foreach(bool commit in new[]{false,true}){
            string table=$"empty{kind}{seed}{test}{Bit(commit)}";
            if(seed>0){
                using var first=db.GetTransaction();
                if(seed==1){
                    first.Insert(table,0,0);
                    first.RemoveKey(table,0);
                }else{
                    if(p is F f)first.VectorsInsert(table,[(1,[1,3])],f);
                    else first.VectorsInsert(table,[(1,[1,3])],(D)(object)p);
                }
                first.Commit();
            }
            int Exists()=>Bit(db.Scheme.IfUserTableExists(table));
            int start=Exists();
            string state;
            using(var t=db.GetTransaction()){
                t.VectorsRemove(table,sets[test],p);
                state=$"{Exists()} {t.VectorsCount(table,p)} {t.VectorsCount(table,p,true)}";
                if(commit)t.Commit();else t.Rollback();
            }
            using var fresh=db.GetTransaction();
            Console.WriteLine($"marks-empty {m} {table} {start} {state} {Exists()} {fresh.VectorsCount(table,p)} {fresh.VectorsCount(table,p,true)}");
        }
    }

    // Rewrite the address of ID 2 only for the first removal. No invalid
    // address remains in the table when the next call or Commit executes.
    static void RemovalAddresses<T>(DBreezeEngine db,string kind) where T:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        byte[] key=[4,128,0,0,0,0,0,0,2];
        byte[] address=[128,0,0,0,128,0,0,1];
        var cases=new List<byte[]> {null};
        for(int n=0;n<=8;n++)cases.Add(address.Take(n).ToArray());
        cases.Add([..address,99]);
        cases.Add([..address,..address]);
        cases.Add([128,0,0,0,128,0,0,8]);
        cases.Add([128,0,0,0,127,255,255,255]);
        cases.Add([128,0,0,1,128,0,0,1]);
        cases.Add([127,255,255,255,128,0,0,1]);
        for(int test=0;test<cases.Count;test++)
        for(int step=0;step<3;step++){
            string table=$"addr{kind}{test:D2}{step}";
            using(var t=db.GetTransaction()){
                if(p is F f)t.VectorsInsert(table,[(1,[1,3]),(2,[2,3]),(3,[3,3])],f);
                else t.VectorsInsert(table,[(1,[1,3]),(2,[2,3]),(3,[3,3])],(D)(object)p);
                t.Commit();
            }
            string first,deleted,visible,second="none",finish="none";
            using(var tx=db.GetTransaction()){
                tx.Insert(table,key,cases[test]);
                first=Try(()=>{tx.VectorsRemove(table,new List<long>{1,2,3},p);return "ok";});
                tx.Insert(table,key,address);
                deleted=Try(()=>tx.VectorsCount(table,p,true).ToString());
                visible=Try(()=>string.Join(",",tx.VectorsGetAll(table,p,true).Select(v=>v.Item1)));
                if(step==1)second=Try(()=>{tx.VectorsRemove(table,new List<long>{3},p);return "ok";});
                if(step==2)tx.Rollback();
                else finish=Try(()=>{tx.Commit();return "ok";});
            }
            using var read=db.GetTransaction();
            string all=string.Join(",",read.VectorsGetAll(table,p,true).Select(v=>v.Item1));
            string flags=string.Join(",",read.SelectForward<byte[],byte[]>(table).Where(r=>r.Key[0]<=3).Select(r=>Convert.ToHexString(r.Value)));
            Console.WriteLine($"marks-address {table} {first} {deleted} [{visible}] {second} {finish} {read.VectorsCount(table,p,true)} [{all}] [{flags}]");
        }
    }

    // Keep only the address of the missing node transient. A later
    // insertion or a second Composer can change the same graph.
    static void RemovalChain<T,U>(DBreezeEngine db,string action,string kind) where T:class where U:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        var other=new Transaction.VectorTableParameters<U>{QuantityOfLogicalProcessorToCompute=1};
        byte[] bad=[4,128,0,0,0,0,0,0,45];
        foreach(long id in new long[]{1,2})
        for(int op=0;op<7;op++)
        for(int undo=0;undo<3;undo++){
            string table=$"chain{kind}{id}{op}{undo}";
            if(action=="chain-write"){
                using var first=db.GetTransaction();
                if(p is F f)first.VectorsInsert(table,[(1,[1,3]),(2,[2,3]),(3,[3,3]),(4,[4,3])],f);
                else first.VectorsInsert(table,[(1,[1,3]),(2,[2,3]),(3,[3,3]),(4,[4,3])],(D)(object)p);
                first.Commit();
            }
            using var tx=db.GetTransaction();
            if(action=="chain-read"){
                var ids=tx.VectorsGetAll(table,p,true).Select(r=>r.Item1);
                var raw=tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
                Console.WriteLine($"{action} {table} {tx.VectorsCount(table,p)} {tx.VectorsCount(table,p,true)} [{string.Join(",",ids)}] [{string.Join(",",raw)}]");
                continue;
            }
            string Remove<V>(Transaction.VectorTableParameters<V> options,long target,bool fail) where V:class {
                if(fail)tx.Insert(table,bad,new byte[]{128,0,0,0,128,0,0,8});
                string result=Try(()=>{tx.VectorsRemove(table,fail?[target,45]:[target],options);return "ok";});
                if(fail)tx.RemoveKey(table,bad);
                return result;
            }
            string error=Remove(p,id,true);
            if(undo==1)tx.Rollback();
            long next=op switch {0 or 3 or 5=>id,2=>5,_=>3};
            string follow;
            if(op<3){
                follow=Try(()=>{
                    if(p is F f)tx.VectorsInsert(table,[(next,[5,12])],f);
                    else tx.VectorsInsert(table,[(next,[5,12])],(D)(object)p);
                    return "ok";
                });
            }else follow=Remove(other,next,op>=5);
            if(undo==2)tx.Rollback();
            string second=op<3?"-1":Try(()=>tx.VectorsCount(table,other,true).ToString());
            string live=Try(()=>tx.VectorsCount(table,p).ToString());
            string deleted=Try(()=>tx.VectorsCount(table,p,true).ToString());
            var state=$"{live} {deleted} {second}";
            var commit=Try(()=>{tx.Commit();return "ok";});
            Console.WriteLine($"{action} {table} {error} {follow} {state} {commit}");
        }
    }

    // Compare the unflushed NodeCache with the draft and the reopened table.
    static void InterruptedRemoval<T>(DBreezeEngine db,string action,string kind) where T:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        byte[] badKey=[4,128,0,0,0,0,0,0,45];
        long[][] prefixes=[[1],[2],[1,3]];
        foreach(bool warm in new[]{false,true})
        for(int batch=0;batch<prefixes.Length;batch++)
        for(int step=0;step<12;step++){
            string table=$"marks{kind}{Bit(warm)}{batch}{step:D2}";
            if(action=="marks-write"){
                using var first=db.GetTransaction();
                if(p is F f)first.VectorsInsert(table,[(1,[1,3]),(2,[2,3]),(3,[3,3]),(4,[4,3])],f);
                else first.VectorsInsert(table,[(1,[1,3]),(2,[2,3]),(3,[3,3]),(4,[4,3])],(D)(object)p);
                first.Commit();
            }
            using var tx=db.GetTransaction();
            string Search()=>Try(()=>p is F f?
                string.Join(",",tx.VectorsSearchSimilar(table,new float[]{1,0},10,f,true).Select(v=>v.externalId)):
                string.Join(",",tx.VectorsSearchSimilar(table,new double[]{1,0},10,(D)(object)p,true).Select(v=>v.externalId)));
            void Show(string phase,string result){
                string all=Try(()=>string.Join(",",tx.VectorsGetAll(table,p,true).Select(v=>v.Item1)));
                string some=Try(()=>string.Join(",",tx.VectorsGetByExternalId(table,new List<long>{4,3,2,1,2},p,true).Select(v=>v.Item1)));
                string raw=string.Join(",",tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value)));
                string live=Try(()=>tx.VectorsCount(table,p).ToString());
                string deleted=Try(()=>tx.VectorsCount(table,p,true).ToString());
                Console.WriteLine($"{action} {table} {phase} [{result}] {live} {deleted} [{all}] [{some}] [{raw}]");
            }
            if(action=="marks-read"){
                Show("fresh",Search());
                continue;
            }
            string Fail(long[] ids){
                // Introduce just the dangling address, then take it out so
                // the following enumerations can cover all four valid IDs.
                tx.Insert(table,badKey,new byte[]{128,0,0,0,128,0,0,8});
                string result=Try(()=>{tx.VectorsRemove(table,ids.Concat(new long[]{45,4}).ToList(),p);return "ok";});
                tx.RemoveKey(table,badKey);
                return result;
            }
            if(warm)tx.VectorsRemove(table,null,p);
            Show("first",Fail(prefixes[batch]));
            string follow="ok";
            if(step is 1 or 8 or 10)follow=Fail([2,3,2]);
            if(step is 2 or 10)follow=Try(()=>{tx.VectorsRemove(table,null,p);return "ok";});
            if(step is 3 or 7)follow=Try(()=>{tx.VectorsRemove(table,new List<long>{4},p);return "ok";});
            if(step==4)follow=Search();
            if(step is 5 or 6 or 7 or 8 or 9 or 11)tx.Rollback();
            if(step==6)tx.VectorsRemove(table,new List<long>{4},p);
            if(step==9)follow=Search();
            Show("next",follow);
            if(step!=11){
                var finish=Try(()=>{tx.Commit();return "ok";});
                Console.WriteLine($"marks-commit {table} {finish}");
            }
        }
    }

    // Retry on the same Composer, before Commit and optionally after Rollback.
    static void RetryInsert<T>(DBreezeEngine db,string action,string kind) where T:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        T Point(params double[] values)=>p is F?(T)(object)Array.ConvertAll(values,x=>(float)x):(T)(object)values;
        var ids=Enumerable.Range(1,9).Select(i=>(long)i).ToList();
        foreach(int seed in new[]{0,1,3})
        foreach(int good in new[]{0,1,2})
        foreach(bool nil in new[]{false,true})
        foreach(int retry in new[]{0,1,2})
        foreach(bool undo in new[]{false,true}){
            if(seed+good==0 && !nil)continue;
            string table=$"retry{kind}{seed}{good}{Bit(nil)}{retry}{Bit(undo)}";
            if(action is "retry-remove" or "retry-removed"){
                if(seed==0||nil||retry==2)continue;
                using var tx=db.GetTransaction();
                if(action=="retry-remove"){
                    tx.VectorsRemove(table,undo?new List<long>{6,7,6}:new List<long>{6},p);
                    tx.Commit();
                    Console.WriteLine($"{action} {table} {tx.VectorsCount(table,p)} {tx.VectorsCount(table,p,true)}");
                }else{
                    var raw=tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
                    string all=Entries(tx.VectorsGetAll(table,p,true));
                    string some=Entries(tx.VectorsGetByExternalId(table,new List<long>{6,7},p,true));
                    string both=Entries(tx.VectorsGetByExternalId(table,new List<long>{6,7},p,false));
                    Console.WriteLine($"{action} {table} {tx.VectorsCount(table,p)} {tx.VectorsCount(table,p,true)} [{string.Join(",",raw)}] [{all}] [{some}] [{both}]");
                }
                continue;
            }
            void Insert(Transaction tx,List<(long,T)> rows){
                if(p is F f)tx.VectorsInsert(table,(List<(long,float[])>)(object)rows,f);
                else tx.VectorsInsert(table,(List<(long,double[])>)(object)rows,(D)(object)p);
            }
            if(action=="retry-write"){
                if(seed>0){
                    using var first=db.GetTransaction();
                    Insert(first,Enumerable.Range(1,seed).Select(i=>((long)i,Point(i,3))).ToList());
                    first.Commit();
                }
                using var tx=db.GetTransaction();
                var rows=Enumerable.Range(4,good).Select(i=>((long)i,Point(i,4))).ToList();
                rows.Add((6,nil?null:Point(8)));
                string error=Try(()=>{Insert(tx,rows);return "ok";});
                long count=tx.VectorsCount(table,p);
                if(undo)tx.Rollback();
                var again=new List<(long,T)>{(7,Point(5,12)),(8,Point(-4,3)),(9,Point(3,-4))};
                if(retry==0)again.RemoveRange(1,2);
                if(retry==2)again[0]=(6,Point(5,12));
                string second=Try(()=>{Insert(tx,again);return "ok";});
                long live=tx.VectorsCount(table,p);
                string finish=Try(()=>{tx.Commit();return "ok";});
                Console.WriteLine($"retry-write {table} {error} {count} {second} {live} {finish} [{Entries(rows)}] [{Entries(again)}]");
            }else{
                using var tx=db.GetTransaction();
                var raw=tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
                string all=Try(()=>Entries(tx.VectorsGetAll(table,p,true)));
                string byId=Try(()=>Entries(tx.VectorsGetByExternalId(table,ids,p,true)));
                string hits=Try(()=>p is F f?
                    string.Join(",",tx.VectorsSearchSimilar(table,new float[]{1,0},10,f,true).Select(v=>v.externalId)):
                    string.Join(",",tx.VectorsSearchSimilar(table,new double[]{1,0},10,(D)(object)p,true).Select(v=>v.externalId)));
                Console.WriteLine($"retry-read {table} {tx.VectorsCount(table,p)} [{string.Join(",",raw)}] [{all}] [{byId}] [{hits}]");
            }
        }
    }

    static void FailedInsert<T>(DBreezeEngine db,string action,string kind) where T:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        T Point(params double[] values)=>p is F?(T)(object)Array.ConvertAll(values,x=>(float)x):(T)(object)values;
        foreach(int seed in new[]{0,1,2})
        foreach(int variant in Enumerable.Range(0,6))
        foreach(int end in new[]{0,1,2}){
            string table=$"fail{kind}{seed}{variant}{end}";
            void Insert(Transaction tx,List<(long,T)> rows){
                if(p is F f)tx.VectorsInsert(table,(List<(long,float[])>)(object)rows,f);
                else tx.VectorsInsert(table,(List<(long,double[])>)(object)rows,(D)(object)p);
            }
            if(action=="failed-write"){
                if(seed>0){
                    using var first=db.GetTransaction();
                    Insert(first,Enumerable.Range(1,seed).Select(i=>((long)i,Point(i,3))).ToList());
                    first.Commit();
                }
                using var tx=db.GetTransaction();
                var rows=new List<(long,T)>{(3,Point(3,4)),(4,Point(8)),(5,Point(4,3))};
                if(variant%3==1)rows[1]=(4,null);
                if(variant%3==2)rows[2]=(5,null);
                if(variant>=3)rows.RemoveAt(0);
                string error=Try(()=>{Insert(tx,rows);return "ok";});
                long count=tx.VectorsCount(table,p);
                string finish=Try(()=>{
                    if(end!=0)tx.Rollback();
                    if(end!=1)tx.Commit();
                    return "ok";
                });
                Console.WriteLine($"failed-write {table} {error} {count} {finish} [{Entries(rows)}]");
            }else{
                using var tx=db.GetTransaction();
                var raw=tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
                string all=Try(()=>Entries(tx.VectorsGetAll(table,p,true)));
                string hits=Try(()=>p is F f?
                    string.Join(",",tx.VectorsSearchSimilar(table,new float[]{1,0},10,f,true).Select(v=>v.externalId)):
                    string.Join(",",tx.VectorsSearchSimilar(table,new double[]{1,0},10,(D)(object)p,true).Select(v=>v.externalId)));
                Console.WriteLine($"failed-read {table} {tx.VectorsCount(table,p)} [{string.Join(",",raw)}] [{all}] [{hits}]");
            }
        }
    }

    // The DLL normalizes one graph partition at a time and flushes external
    // addresses and coordinates after each complete group of 1,000 items.
    static void InterruptedBatches<T>(DBreezeEngine db,string action,string kind) where T:class {
        var cases=new (int pos,bool nil,int capacity,bool undo,bool duplicate)[]{
            (999,false,2000,false,false),
            (1000,true,2000,false,false),
            (1000,false,2000,false,false),
            (1001,true,2000,false,false),
            (1001,false,2000,false,false),
            (1001,false,2000,true,false),
            (1001,false,1000,false,false),
            (1001,true,1000,false,false),
            (1002,false,2000,false,true),
            (1000,true,2000,false,true),
            (1000,false,1000,false,false),
            (-1,false,2000,false,false),
        };
        for(int variant=0;variant<cases.Length;variant++){
            var (pos,nil,capacity,undo,duplicate)=cases[variant];
            var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=capacity};
            string table=$"batch{kind}{variant:D2}";
            T Point(int i){
                if(i==pos && nil)return null;
                uint s=(uint)i+11;
                var v=new double[i==pos?1:3];
                for(int n=0;n<v.Length;n++){
                    s=unchecked(s*1664525+1013904223);
                    v[n]=(int)(s>>16)-32768;
                }
                return p is F?(T)(object)Array.ConvertAll(v,x=>(float)x):(T)(object)v;
            }
            using var tx=db.GetTransaction();
            if(action=="batches-write"){
                var rows=Enumerable.Range(0,1004).Select(i=>(duplicate&&i==1003?7L:i,Point(i))).ToList();
                string error=Try(()=>{
                    if(p is F f)tx.VectorsInsert(table,(List<(long,float[])>)(object)rows,f);
                    else tx.VectorsInsert(table,(List<(long,double[])>)(object)rows,(D)(object)p);
                    return "ok";
                });
                long live=tx.VectorsCount(table,p), deleted=tx.VectorsCount(table,p,true);
                string finish=Try(()=>{
                    if(undo)tx.Rollback();
                    tx.Commit();
                    return "ok";
                });
                Console.WriteLine($"batches-write {table} {error} {live} {deleted} {finish} [{Entries(rows)}]");
            }else{
                var raw=tx.SelectForward<byte[],byte[]>(table).Select(r=>Convert.ToHexString(r.Key)+"/"+Convert.ToHexString(r.Value));
                string all=Try(()=>Entries(tx.VectorsGetAll(table,p,true)));
                string hits=Try(()=>p is F f?
                    string.Join(",",tx.VectorsSearchSimilar(table,new float[]{1,0,0},10,f,true).Select(v=>v.externalId)):
                    string.Join(",",tx.VectorsSearchSimilar(table,new double[]{1,0,0},10,(D)(object)p,true).Select(v=>v.externalId)));
                Console.WriteLine($"batches-read {table} {tx.VectorsCount(table,p)} {tx.VectorsCount(table,p,true)} [{string.Join(",",raw)}] [{all}] [{hits}]");
            }
        }
    }

    public static void Persist(string action,string folder){
        if(action=="marks-empty"){
            foreach(var m in new[]{"m","d","r"}){
                using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
                EmptyRemoval<float[]>(store.Engine,m,"f");
                EmptyRemoval<double[]>(store.Engine,m,"d");
            }
            return;
        }
        if(action=="width-try"){
            using var memory=new DBreezeEngine(MemoryIsolation.Configuration());
            Widths<float[]>(memory,action,"f");
            Widths<double[]>(memory,action,"d");
            return;
        }
        using var db=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=folder});
        if(action is "bounds-write" or "bounds-add" or "bounds-read"){
            Bounds(db,"d",action);
            return;
        }
        if(action.StartsWith("chain-")){
            RemovalChain<float[],double[]>(db,action,"f");
            RemovalChain<double[],float[]>(db,action,"d");
            return;
        }
        if(action.StartsWith("batches-")){
            InterruptedBatches<float[]>(db,action,"f");
            InterruptedBatches<double[]>(db,action,"d");
            return;
        }
        if(action=="marks-address"){
            RemovalAddresses<float[]>(db,"f");
            RemovalAddresses<double[]>(db,"d");
            return;
        }
        if(action.StartsWith("marks-")){
            InterruptedRemoval<float[]>(db,action,"f");
            InterruptedRemoval<double[]>(db,action,"d");
            return;
        }
        if(action.StartsWith("retry-")){
            RetryInsert<float[]>(db,action,"f");
            RetryInsert<double[]>(db,action,"d");
            return;
        }
        if(action.StartsWith("failed-")){
            FailedInsert<float[]>(db,action,"f");
            FailedInsert<double[]>(db,action,"d");
            return;
        }
        if(action.StartsWith("width-")){
            Widths<float[]>(db,action,"f");
            Widths<double[]>(db,action,"d");
            return;
        }
        if(action.StartsWith("quant-")){
            IeeeQuant(db,action);
            return;
        }
        if(action=="edges"){
            IeeeEdges<float[]>(db,"f");
            IeeeEdges<double[]>(db,"d");
            return;
        }
        if(action.StartsWith("special-")){
            foreach(int count in new[]{1,3,7})
            foreach(int pos in new[]{0,count/2,count-1}.Distinct())
            foreach(int mode in Enumerable.Range(0,5)){
                StoredSpecial<float[]>(db,action,"f",count,pos,mode);
                StoredSpecial<double[]>(db,action,"d",count,pos,mode);
            }
            return;
        }
        if(action.StartsWith("payload-")){
            Payload(db,"file",int.Parse(action[8..]));
            return;
        }
        var p=new F{QuantityOfLogicalProcessorToCompute=1};
        for(int variant=0;variant<9;variant++){
            string table="reuse"+variant;
            if(action=="write"){
                if(variant>0){
                    using var first=db.GetTransaction();
                    first.VectorsInsert(table,new List<(long,float[])>{(1,new float[]{1,0}),(2,new float[]{0,1})},p);
                    first.Commit();
                }
                using var t=db.GetTransaction();
                if(variant<=1){
                    t.VectorsInsert(table,new List<(long,float[])>{(1,new float[]{-1,0}),(1,new float[]{0,-1})},p);
                }else if(variant<=4){
                    t.VectorsRemove(table,new List<long>{variant==2?1:2},p);
                    if(variant<4)t.Rollback();
                }else{
                    t.VectorsInsert(table,new List<(long,float[])>{(variant<7?3:2,new float[]{-1,0})},p);
                    if(variant%2!=0)t.Rollback();
                }
                t.Commit();
            }else if(action=="read"){
                using var t=db.GetTransaction();
                var count=t.VectorsCount(table,p);
                var deleted=t.VectorsCount(table,p,true);
                var ids=string.Join(",",t.VectorsGetAll(table,p).Select(row=>row.Item1));
                var hits=Try(()=>string.Join(",",t.VectorsSearchSimilar(table,new float[]{1,0},10,p).Select(row=>row.externalId)));
                if(hits=="NullReferenceException")hits="missing";
                Console.WriteLine($"{variant} {count}/{deleted} [{ids}] [{hits}]");
            }else throw new ArgumentException(action);
        }
    }
    // Each Composer owns its counts until the transaction is disposed.
    // Read the opposite precision too, without writing any mixed coordinates.
    static void Lifetimes<T,U>(DBreezeEngine db,string m,string kind,int size){
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=size};
        var other=new Transaction.VectorTableParameters<U>{QuantityOfLogicalProcessorToCompute=1,BucketSize=size};
        for(int variant=0;variant<8;variant++){
            string table=$"life{kind}{size}_{variant}";
            void Add(Transaction t,long id){
                if(p is F f)t.VectorsInsert(table,new List<(long,float[])>{(id,new float[]{3,4})},f);
                if(p is D d)t.VectorsInsert(table,new List<(long,double[])>{(id,new double[]{3,4})},d);
            }
            void Report(Transaction t,string step){
                long n=t.VectorsCount(table,p),d=t.VectorsCount(table,p,true);
                long b=t.VectorsCount(table,other),e=t.VectorsCount(table,other,true);
                Console.WriteLine($"life {m} {kind} {size} {variant} {step} {n}/{d} {b}/{e}");
            }
            using(var t=db.GetTransaction()){
                if(variant%2==0)t.VectorsRemove(table,null,other);
                Add(t,long.MinValue);
                Add(t,0);
                Add(t,long.MaxValue);
                t.VectorsRemove(table,new List<long>{0,0,9},p);
                t.Commit();
                Report(t,"base");
                Add(t,-1);
                Report(t,"again");
                t.Commit();
                Report(t,"saved");
            }
            using(var t=db.GetTransaction()){
                Report(t,"new");
                switch(variant/2){
                    case 0:t.VectorsRemove(table,new List<long>{-1,0,long.MaxValue,-1,42},p);break;
                    case 1:Add(t,0);break;
                    case 2:Add(t,long.MinValue);break;
                    case 3:Add(t,17);break;
                }
                Report(t,"edit");
                t.Rollback();
                Report(t,"undo");
                t.Rollback();
                Report(t,"twice");
            }
            using(var t=db.GetTransaction())Report(t,"fresh");
        }
    }
    // Counting and soft deletion access no coordinate payload.
    static void Metadata<T>(DBreezeEngine db,string m,string kind){
        var table="meta"+kind;
        using(var t=db.GetTransaction()){
            if(typeof(T)==typeof(float[]))t.VectorsInsert(table,new List<(long,float[])>{(1,new float[]{3,4}),(2,new float[]{4,-3})},new F{QuantityOfLogicalProcessorToCompute=1});
            else t.VectorsInsert(table,new List<(long,double[])>{(1,new double[]{3,4}),(2,new double[]{4,-3})},new D{QuantityOfLogicalProcessorToCompute=1});
            t.VectorsRemove(table,new List<long>{1},new Transaction.VectorTableParameters<T>());
            t.Commit();
        }
        foreach(var size in new[]{int.MinValue,-1,0,1,int.MaxValue})
        foreach(var (mode,width) in new[]{(0,0),(-1,4),(1,9),(2,10),(3,4),(1,int.MaxValue),(2,0),(1,4),(0,-1)})
        foreach(var external in new[]{false,true}){
            using var t=db.GetTransaction();
            int loaded=0;
            var p=new Transaction.VectorTableParameters<T>{
                QuantityOfLogicalProcessorToCompute=1,BucketSize=size,
                TurboQuant=width<0?null:new TurboQuantParams{Mode=(eTurboQuantMode)mode,BitWidth=width}
            };
            if(external)p.GetItem=id=>{loaded++;return default;};
            string Totals()=>$"{t.VectorsCount(table,p)}/{t.VectorsCount(table,p,true)}";
            string before=Try(Totals);
            string removal=Try(()=>{
                t.VectorsRemove(table,new List<long>{1,2,2,3},p);
                return Totals();
            });
            t.Rollback();
            Console.WriteLine($"meta {m} {kind} {size} {mode} {width} {Bit(external)} {before} {removal} {Try(Totals)} {loaded}");
        }
        // A nonpositive insertion capacity must not prevent access to
        // buckets that are already present, or a read of an empty graph.
        foreach(var name in new[]{table,table+"empty"})
        foreach(var size in new[]{int.MinValue,-1,0,1,int.MaxValue})
        foreach(bool bind in new[]{false,true})
        foreach(bool ignore in new[]{false,true}) {
            var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=size};
            string tag=$"{m} {kind} {name} {size} {Bit(bind)} {Bit(ignore)}";
            using var t=db.GetTransaction();
            if(bind) {
                t.VectorsCount(name,p);
                p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
            }
            Console.WriteLine($"read-all {tag} [{Entries(t.VectorsGetAll(name,p,ignore))}]");
            Console.WriteLine($"read-ids {tag} [{Entries(t.VectorsGetByExternalId(name,new List<long>{2,1,3,2},p,ignore))}]");
            if(p is F f) {
                float[] q=[3,4];
                var hits=t.VectorsSearchSimilar(name,q,2,f,ignore).ToArray();
                Console.WriteLine($"read-query {tag} {Hex(q)} [{string.Join(",",hits.Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}"))}]");
            } else if(p is D d) {
                double[] q=[3,4];
                var hits=t.VectorsSearchSimilar(name,q,2,d,ignore).ToArray();
                Console.WriteLine($"read-query {tag} {Hex(q)} [{string.Join(",",hits.Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}"))}]");
            }
        }
    }
    // FlushAddItems does not publish the bucket directory to the second
    // scalar type. Explicit flushes and Commit do, including an empty removal.
    static void Visibility<T,U>(DBreezeEngine db,string m,string kind){
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        var other=new Transaction.VectorTableParameters<U>{QuantityOfLogicalProcessorToCompute=1};
        foreach(bool seed in new[]{false,true})
        foreach(string action in new[]{"new","search","get","all","remove","gone","null","commit","rollback","partial","again","reset"}){
            string table=$"visibility{kind}{Bit(seed)}{action}";
            void Add(Transaction t,long id){
                if(p is F f)t.VectorsInsert(table,new List<(long,float[])>{(id,new float[]{3,4})},f);
                if(p is D d)t.VectorsInsert(table,new List<(long,double[])>{(id,new double[]{3,4})},d);
            }
            if(seed){
                using var first=db.GetTransaction();
                Add(first,1);Add(first,2);
                first.Commit();
            }
            using var t=db.GetTransaction();
            Add(t,seed?2:1);Add(t,3);
            switch(action){
                case "search":case "partial":
                    int n=action=="search"?2:1;
                    if(p is F f)t.VectorsSearchSimilar(table,new float[]{1,0},2,f).Take(n).ToList();
                    if(p is D d)t.VectorsSearchSimilar(table,new double[]{1,0},2,d).Take(n).ToList();
                    break;
                case "get": t.VectorsGetByExternalId(table,new List<long>{3},p).ToList();break;
                case "all": t.VectorsGetAll(table,p).ToList();break;
                case "remove": t.VectorsRemove(table,new List<long>{1},p);break;
                case "gone": t.VectorsRemove(table,new List<long>{42},p);break;
                case "null": t.VectorsRemove(table,null,p);break;
                case "commit": t.Commit();break;
                case "rollback": t.Rollback();break;
                case "again":case "reset":
                    t.VectorsRemove(table,null,p);
                    Add(t,4);
                    if(action=="reset")t.Rollback();
                    break;
            }
            Console.WriteLine($"visible {m} {kind} {Bit(seed)} {action} {t.VectorsCount(table,p)}/{t.VectorsCount(table,p,true)} {t.VectorsCount(table,other)}/{t.VectorsCount(table,other,true)}");
        }
    }
    static void DirectoryCounts<T>(DBreezeEngine db,string m,string kind){
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=1};
        var table="directory"+kind;
        using(var t=db.GetTransaction()){
            for(long id=1; id<=4; id++){
                if(p is F f)t.VectorsInsert(table,new List<(long,float[])>{(id,new float[]{3,4})},f);
                if(p is D d)t.VectorsInsert(table,new List<(long,double[])>{(id,new double[]{3,4})},d);
            }
            t.VectorsRemove(table,new List<long>{2,4},p);
            t.Commit();
        }
        foreach(bool deleted in new[]{false,true})
        for(int mask=0;mask<16;mask++){
            using var t=db.GetTransaction();
            for(int i=0;i<4;i++){
                if((mask&(1<<i))!=0)t.RemoveKey(table,new byte[]{3,128,0,0,(byte)i});
            }
            string count=Try(()=>t.VectorsCount(table,p,deleted).ToString());
            Console.WriteLine($"directory {m} {kind} {mask} {Bit(deleted)} {count}");
            t.Rollback();
        }
    }
    // Each query gets its own Composer. A failed search must not affect
    // the next observation through the CLR distance cache or lock state.
    static void Dimensions<T>(DBreezeEngine db,string m,string kind) {
        int[] lengths=[0,1,2,3,4,5,7,8,9,15,16,17,31,32,33,65];
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        static double[] Values(int n,int seed) =>
            Enumerable.Range(0,n).Select(i=>(double)((i*7+seed)%13-6)).ToArray();
        foreach(int stored in lengths) {
            var name=$"dim{kind}{stored}";
            if(stored!=0) {
                using var seed=db.GetTransaction();
                if(p is F f)seed.VectorsInsert(name,new List<(long,float[])>{
                    (1,Array.ConvertAll(Values(stored,2),x=>(float)x)),
                    (2,Array.ConvertAll(Values(stored,8),x=>(float)x))},f);
                else if(p is D d)seed.VectorsInsert(name,new List<(long,double[])>{
                    (1,Values(stored,2)),(2,Values(stored,8))},d);
                seed.Commit();
            }
            double limit=typeof(T)==typeof(float[])?float.MaxValue:double.MaxValue;
            double[] scales=[0d,-0d,1E-40,1E-11,-1E-10,1.1E-10,1d,1E18,-limit/2,limit];
            int extra=stored is 0 or 2 or 3 ? scales.Length : 0;
            for(int i=0;i<lengths.Length+extra;i++) {
                using var t=db.GetTransaction();
                int scale=i-lengths.Length;
                string tag=scale<0 ? $"dimensions {m} {kind} {stored} {lengths[i]}" :
                    $"query-norm {m} {kind} {stored} {scale}";
                double[] input=scale<0 ? Values(lengths[i],3) : [scales[scale],-0d];
                if(p is F f) {
                    var q=Array.ConvertAll(input,x=>(float)x);
                    var result=Try(()=>string.Join(",",t.VectorsSearchSimilar(name,q,2,f)
                        .Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}")));
                    Console.WriteLine($"{tag} [{Hex(q)}] [{result}]");
                } else if(p is D d) {
                    var q=input;
                    var result=Try(()=>string.Join(",",t.VectorsSearchSimilar(name,q,2,d)
                        .Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}")));
                    Console.WriteLine($"{tag} [{Hex(q)}] [{result}]");
                }
            }
        }
    }
    static void SpecialQueries<T>(DBreezeEngine db,string m,string kind) {
        double nan=double.NaN, inf=double.PositiveInfinity;
        double[][] inputs=[
            [nan,3], [3,nan], [inf,-3], [-3,-inf], [inf,-inf], [nan],
            [inf], [-0d,3,nan], [3,-4,inf], [-inf,0,1], [1,2,3,4,5,6,7,nan], [1,2,3,4,5,6,7,-inf]
        ];
        foreach(int count in new[]{0,1,2,6}) {
            var name=$"special{kind}{count}";
            var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=3};
            if(count>0) {
                using var seed=db.GetTransaction();
                var points=Enumerable.Range(1,count).Select(i=>((long)i,new double[]{i-3,4-i})).ToList();
                if(p is F f)seed.VectorsInsert(name,points.Select(x=>(x.Item1,Array.ConvertAll(x.Item2,v=>(float)v))).ToList(),f);
                else if(p is D d)seed.VectorsInsert(name,points,d);
                seed.Commit();
            }
            foreach(int k in new[]{1,3,7})
            for(int i=0;i<inputs.Length;i++) {
                using var t=db.GetTransaction();
                string tag=$"query-special {m} {kind} {count} {k} {i}";
                if(p is F f) {
                    var q=Array.ConvertAll(inputs[i],x=>(float)x);
                    var result=Try(()=>string.Join(",",t.VectorsSearchSimilar(name,q,k,f)
                        .Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}")));
                    Console.WriteLine($"{tag} [{Hex(q)}] [{result}]");
                } else if(p is D d) {
                    var q=inputs[i].ToArray();
                    var result=Try(()=>string.Join(",",t.VectorsSearchSimilar(name,q,k,d)
                        .Select(x=>$"{x.externalId}/{BitConverter.DoubleToUInt64Bits(x.distance):X16}")));
                    Console.WriteLine($"{tag} [{Hex(q)}] [{result}]");
                }
            }
        }
    }
    // A null list, a null coordinate array and a zero-dimensional point
    // are distinct. Read the latter from a fresh graph after each change.
    static void ArrayInputs<T,U>(DBreezeEngine db,string m,string kind) where T:class where U:class {
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
        T Point(int n)=>p is F?(T)(object)new float[]{3,n}:(T)(object)new double[]{3,n};
        T Empty()=>p is F?(T)(object)Array.Empty<float>():(T)(object)Array.Empty<double>();
        void Insert(Transaction t,string table,List<(long,T)> rows){
            if(p is F f)t.VectorsInsert(table,(List<(long,float[])>)(object)rows,f);
            if(p is D d)t.VectorsInsert(table,(List<(long,double[])>)(object)rows,d);
        }
        foreach(int size in new[]{1,3})
        foreach(int count in new[]{1,2,5}){
            p.BucketSize=size;
            string name=$"empty{kind}-{size}-{count}";
            for(int step=0;step<4;step++){
                string result;
                using(var tx=db.GetTransaction()){
                    result=Try(()=>{
                        if(step==0)Insert(tx,name,Enumerable.Range(1,count).Select(i=>((long)i,Empty())).ToList());
                        else Insert(tx,name,new(){(1,step==1?Point(4):Empty())});
                        return "ok";
                    });
                    if(step==2)tx.Rollback();else tx.Commit();
                }
                using var read=db.GetTransaction();
                string Query(T q,bool filter){
                    if(p is F f)return string.Join(",",read.VectorsSearchSimilar(name,(float[])(object)q,8,f,filter)
                        .Select(h=>$"{h.externalId}/{BitConverter.SingleToUInt32Bits(h.distance):X8}"));
                    return string.Join(",",read.VectorsSearchSimilar(name,(double[])(object)q,8,(D)(object)p,filter)
                        .Select(h=>$"{h.externalId}/{BitConverter.DoubleToUInt64Bits(h.distance):X16}"));
                }
                var coords=string.Join(",",read.SelectForward<byte[],byte[]>(name)
                    .Where(r=>r.Key[0]==5).Select(r=>Convert.ToHexString(r.Value)));
                var both=Entries(read.VectorsGetAll(name,p,false));
                var ids=Entries(read.VectorsGetByExternalId(name,new List<long>{1,2,1,9},p,true));
                Console.WriteLine($"empty-point {m} {kind} {size} {count} {step} {result} {read.VectorsCount(name,p)} {read.VectorsCount(name,p,true)} [{both}] [{ids}] [{Try(()=>Query(Empty(),true))}] [{Query(Point(4),false)}] [{coords}]");
            }
        }
        p.BucketSize=16;
        foreach(bool seeded in new[]{false,true}){
            string table=$"arrays{kind}{Bit(seeded)}";
            if(seeded){
                using var seed=db.GetTransaction();
                Insert(seed,table,new(){(10,Point(4))});
                seed.Commit();
            }
            for(int missing=-1;missing<=3;missing++){
                List<(long,T)> rows=missing<0?null:Enumerable.Range(0,3).Select(i=>((long)i,i==missing?null:Point(i+4))).ToList();
                string state;
                using(var t=db.GetTransaction()){
                    state=Try(()=>{Insert(t,table,rows);return "ok";});
                    t.Rollback();
                }
                using var read=db.GetTransaction();
                Console.WriteLine($"null-point {m} {kind} {Bit(seeded)} {missing} {state} [{(rows==null?"null":Entries(rows))}] [{Entries(read.VectorsGetAll(table,p))}]");
            }
            foreach(bool draft in new[]{false,true})
            foreach(bool invalid in new[]{false,true})
            for(int steps=0;steps<3;steps++){
                using var t=db.GetTransaction();
                if(draft)Insert(t,table,new(){(20,Point(5))});
                var probe=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1};
                if(invalid)probe.TurboQuant=null;
                int calls=0;
                probe.GetItem=id=>{calls++;return Point(6);};
                using var it=p is F
                    ? t.VectorsSearchSimilar(table,(float[])null,3,(F)(object)probe).Select(h=>h.externalId).GetEnumerator()
                    : t.VectorsSearchSimilar(table,(double[])null,3,(D)(object)probe).Select(h=>h.externalId).GetEnumerator();
                string Next()=>Try(()=>it.MoveNext()?"hit":"end");
                string first=steps>0?Next():"-",second=steps>1?Next():"-";
                it.Dispose();
                var other=new Transaction.VectorTableParameters<U>{QuantityOfLogicalProcessorToCompute=1};
                long visible=t.VectorsCount(table,other);
                string values=Try(()=>Entries(t.VectorsGetAll(table,p)));
                Console.WriteLine($"null-query {m} {kind} {Bit(seeded)} {Bit(draft)} {Bit(invalid)} {steps} {first} {second} {visible} {calls} [{values}]");
                t.Rollback();
            }
        }
    }
    // Two graphs with deterministic level-zero records. No coordinates are
    // required for deletion. Old writers omitted the protected edge map.
    static void RemovalBatches<T>(DBreezeEngine db,string m,string kind) {
        static byte[] Key(int b,int i)=>[2,128,0,0,(byte)b,128,0,0,(byte)i];
        static byte[] Index(int id)=>[4,128,0,0,0,0,0,0,(byte)id];
        static byte[] Bucket(int b)=>[3,128,0,0,(byte)b];
        int[][] batches=[[15,12,10,14,13,11],[11,12,11,45,13],[25,25],[10,10,10,14],[11,14,45,15]];
        for(int layout=0;layout<4;layout++)
        for(int batch=0;batch<batches.Length;batch++)
        foreach(bool append in new[]{false,true})
        foreach(bool commit in new[]{false,true}) {
            string table=$"removebatch{kind}{layout}{batch}{Bit(append)}{Bit(commit)}";
            using(var t=db.GetTransaction()){
                for(int b=0;b<2;b++){
                    t.Insert(table,Bucket(b),new byte[]{(byte)(2*b),0,6,0});
                    for(int i=0;i<3;i++){
                        int id=10+3*b+i;
                        byte[] suffix=layout switch {
                            0=>[0,0],1=>[],2=>[1],_=>[0,4,0,0,1,(byte)(i==0?2:0)]
                        };
                        byte[] node=[0,2,0,0,0,(byte)(2*i),(byte)(2*id),0,..suffix];
                        t.Insert(table,Key(b,i),node);
                        t.Insert(table,Index(id),new byte[]{128,0,0,(byte)b,128,0,0,(byte)i});
                    }
                }
                if(batch==4)t.Insert(table,Index(45),new byte[]{128,0,0,1,128,0,0,6});
                t.Commit();
            }
            int loads=0;
            var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,
                BucketSize=3,GetItem=_=>{loads++; throw new Exception("unexpected vector lookup");}};
            var before=new Dictionary<string,string>();
            string Read(Transaction t,bool first=false) {
                var values=new List<string>();
                var moved=new List<string>();
                foreach(var r in t.SelectForward<byte[],byte[]>(table)) {
                    string k=Convert.ToHexString(r.Key),ptr=Convert.ToHexString(r.LinkToValue);
                    values.Add(Convert.ToHexString(r.Value));
                    if(first)before.Add(k,ptr);
                    if(append && before[k]!=ptr)moved.Add(k);
                }
                return string.Join(',',values)+"/"+string.Join(',',moved);
            }
            string prefix=$"remove-batch {m} {kind} {layout} {batch} {Bit(append)} {Bit(commit)}";
            using(var t=db.GetTransaction()){
                Read(t,true);
                if(append)t.Technical_SetTable_OverwriteIsNotAllowed(table);
                string Remove(long[] ids)=>Try(()=>{t.VectorsRemove(table,ids.ToList(),p);return "ok";});
                var ids=batches[batch].Select(i=>(long)i).ToArray();
                var result=Remove(ids);
                Console.WriteLine($"{prefix} first {result} {loads} {Read(t)}");
                if(batch!=4){
                    result=Remove(ids.Reverse().ToArray());
                    Console.WriteLine($"{prefix} again {result} {loads} {Read(t)}");
                }
                if(batch==4 && commit){
                    var outcome=Try(()=>{t.Commit();return "ok";});
                    Console.WriteLine($"{prefix} commit {outcome} {loads} {Read(t)}");
                    t.Rollback();
                }else if(commit)t.Commit();else t.Rollback();
            }
            using(var t=db.GetTransaction()){
                Console.WriteLine($"{prefix} reopen {t.VectorsCount(table,p)} {t.VectorsCount(table,p,true)} {loads} {Read(t)}");
            }
        }
    }
    // Two nodes per bucket. Change entry points independently of the
    // external addresses, then omit each subset of the six node records.
    static void EntryChecks<T>(DBreezeEngine db,string m,string kind) {
        static byte[] Key(int b,int i)=>[2,128,0,0,(byte)b,128,0,0,(byte)i];
        var p=new Transaction.VectorTableParameters<T>{QuantityOfLogicalProcessorToCompute=1,BucketSize=2};
        int loads=0;
        p.GetItem=id=>{loads++;return default;};
        foreach(int slot in new[]{0,1}){
            string table=$"entrycheck{kind}{slot}";
            using(var t=db.GetTransaction()){
                for(int b=0;b<3;b++){
                    t.Insert(table,new byte[]{3,128,0,0,(byte)b},new byte[]{(byte)(2*b),(byte)(2*slot),4,0});
                    for(int i=0;i<2;i++){
                        byte id=(byte)(20+b*2+i);
                        t.Insert(table,Key(b,i),new byte[]{0,2,0,0,0,(byte)(2*i),(byte)(2*id),0,0,0});
                        t.Insert(table,new byte[]{4,128,0,0,0,0,0,0,id},new byte[]{128,0,0,(byte)b,128,0,0,(byte)i});
                    }
                }
                t.Commit();
            }
            foreach(bool warm in new[]{false,true})
            for(int mask=0;mask<64;mask++){
                using var t=db.GetTransaction();
                loads=0;
                if(warm && t.VectorsCount(table,p)!=6)throw new Exception("entry fixture");
                for(int i=0;i<6;i++)if((mask&(1<<i))!=0)t.RemoveKey(table,Key(i/2,i%2));
                string Count()=>Try(()=>$"{t.VectorsCount(table,p)}/{t.VectorsCount(table,p,true)}");
                var first=Count();
                var removed=Try(()=>{t.VectorsRemove(table,new List<long>{20,23,24,20},p);return "ok";});
                var last=Count();
                var buckets=string.Join(",",t.SelectForward<byte[],byte[]>(table)
                    .Where(r=>r.Key[0]==3).Select(r=>r.Value[3]));
                var nodes=string.Join(",",t.SelectForward<byte[],byte[]>(table)
                    .Where(r=>r.Key[0]==2).Select(r=>$"{r.Value[6]/2}-{r.Value[7]}"));
                Console.WriteLine($"entry-check {m} {kind} {slot} {Bit(warm)} {mask} {first} {removed} {last} {loads} {buckets} /{nodes}");
                t.Rollback();
            }
        }
    }
    public static void Run(){
        Objects();
        string folder=Path.Combine(MemoryIsolation.Folder,"vector-members");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            Lazy(store.Engine,m);
            Bind(store.Engine,m);
            BindQuant(store.Engine,m);
            Bounds(store.Engine,m);
            Flows(store.Engine,m);
            Entry(store.Engine,m);
            Metadata<float[]>(store.Engine,m,"f");
            Metadata<double[]>(store.Engine,m,"d");
            Visibility<float[],double[]>(store.Engine,m,"f");
            Visibility<double[],float[]>(store.Engine,m,"d");
            DirectoryCounts<float[]>(store.Engine,m,"f");
            DirectoryCounts<double[]>(store.Engine,m,"d");
            RemovalBatches<float[]>(store.Engine,m,"f");
            RemovalBatches<double[]>(store.Engine,m,"d");
            EntryChecks<float[]>(store.Engine,m,"f");
            EntryChecks<double[]>(store.Engine,m,"d");
            Dimensions<float[]>(store.Engine,m,"f");
            Dimensions<double[]>(store.Engine,m,"d");
            SpecialQueries<float[]>(store.Engine,m,"f");
            SpecialQueries<double[]>(store.Engine,m,"d");
            ArrayInputs<float[],double[]>(store.Engine,m,"f");
            ArrayInputs<double[],float[]>(store.Engine,m,"d");
            for(int step=0;step<2;step++)Payload(store.Engine,m,step);
            foreach(int size in new[]{1,100000}){
                Lifetimes<float[],double[]>(store.Engine,m,"f",size);
                Lifetimes<double[],float[]>(store.Engine,m,"d",size);
            }
        }
    }
}
