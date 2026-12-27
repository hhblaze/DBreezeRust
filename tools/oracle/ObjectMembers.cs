using DBreeze;
using DBreeze.Objects;
using DBreeze.DataTypes;
using DBreeze.Transactions;
using Index=DBreeze.Objects.DBreezeIndex;
using Item=DBreeze.Objects.DBreezeObject<byte[]>;
using Outcome=DBreeze.Objects.DBreezeObjectInsertResult<byte[]>;

static class ObjectMembers {
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);
    static string Flags(Index x)=>$"{(x.PrimaryIndex?1:0)}{(x.AddPrimaryToTheEnd?1:0)}";
    static string Status(Item item){
        if(item==null)return "_";
        string indexes=item.Indexes==null?"-":"x"+string.Join(",",item.Indexes.Select(Flags));
        return $"{(item.NewEntity?1:0)}{(item.IncludeOldEntityIntoResult?1:0)} {Hex(item.Entity)} {indexes}";
    }
    static string Result(Outcome r, bool bytes){
        string link=bytes?Hex(r.PtrToObject):r.PtrToObject==null?"-":"p"+r.PtrToObject.Length;
        return $"{(r.EntityWasInserted?1:0)}{(r.OldEntityWasFound?1:0)} {Hex(r.OldEntity)} {link}";
    }
    static string Observe(Func<string> read){
        try{return read();}
        catch(Exception ex){return ex.GetType().Name;}
    }

    static void Members(){
        for(int i=0;i<16;i++){
            var item=new Item();
            var outcome=new Outcome();
            Console.WriteLine($"default {i} {Status(item)} {Result(outcome,true)}");
            item.Entity=outcome.OldEntity=(i&1)==0?null:[(byte)i,0,9];
            item.NewEntity=outcome.OldEntityWasFound=(i&2)!=0;
            item.IncludeOldEntityIntoResult=outcome.EntityWasInserted=(i&4)!=0;
            item.Indexes=(i&8)==0?null:new List<Index>();
            outcome.PtrToObject=(i%4) switch{0=>null,1=>[],2=>[(byte)i],_=>new byte[16]};
            if(item.Indexes!=null&&i%2>0)item.Indexes.Add(new Index(1,1){PrimaryIndex=true});
            Console.WriteLine($"fields {i} {Status(item)} {Result(outcome,true)}");
        }
        foreach(byte n in new byte[]{0,1,2,127,254,255}){
            object[][] variants=[null,[],[null],[Array.Empty<byte>()],[""],[1],[1,null,"x"],[new DbUTF8((string)null)],["a",2,(short)3]];
            for(int i=0;i<variants.Length;i++){
                string result=Observe(()=>{
                    var idx=new Index(n,variants[i]);
                    string before=Flags(idx);
                    idx.AddPrimaryToTheEnd=!idx.AddPrimaryToTheEnd;
                    idx.PrimaryIndex=true;
                    return before+" "+Flags(idx);
                });
                Console.WriteLine($"index {n} {i} {result}");
            }
        }
    }

    static void Zero(DBreezeEngine db,string m){
        for(int mode=0;mode<4;mode++){
            string table="zero-"+mode;
            string result=Observe(()=>{
                var index=new Index(0,(byte)88){PrimaryIndex=mode<2,AddPrimaryToTheEnd=mode%2==0};
                return Flags(index);
            });
            Console.WriteLine($"zero {m} {mode} {result} {db.Scheme.IfUserTableExists(table)}");
        }
    }

    static readonly byte[][] Data=[null,[],[1,2,3],[7,8,9],[1],[90,91,92,93,94,95,96,97,98]];
    static List<Index> Keys(int suffix)=>[new(1,(byte)8){PrimaryIndex=true},new(2,(byte)suffix),new(3,(byte)255){AddPrimaryToTheEnd=false}];
    static Item Record(int i,int suffix)=>new Item{Entity=Data[i],Indexes=Keys(suffix),IncludeOldEntityIntoResult=true};
    static string Print(Transaction tx,string table,byte[] old){
        string At(byte[] key){
            var row=tx.Select<byte[],byte[]>(table,key);
            return row.Exists?Observe(()=>Status(row.ObjectGet<byte[]>())):"_";
        }
        var original=Observe(()=>Status(tx.ObjectGetByFixedAddress<byte[]>(table,old)));
        return $"{tx.Count(table)} {At([1,8])} {At([2,10,8])} {At([2,20,8])} {At([3,255])} {original}";
    }

    static void Changes(DBreezeEngine db,string m){
        for(int variant=0;variant<2;variant++)for(int i=0;i<Data.Length;i++)for(int op=0;op<8;op++){
            bool fast=variant!=0;
            string table=$"object-{variant}-{i}-{op}";
            string label=$"{m} {variant} {i} {op}";
            byte[] p;
            using(var t=db.GetTransaction()){
                var result=t.ObjectInsert(table,Record(i,10),fast);
                p=result.PtrToObject;
                Console.WriteLine($"create {label} {Result(result,false)} {Print(t,table,p)}");
                t.Commit();
            }
            using(var tx=db.GetTransaction()){
                tx.ValuesLazyLoadingIsOn=i%2==0;
                Console.WriteLine($"before {label} {Print(tx,table,p)}");
                Item input=op switch{
                    1=>tx.Select<byte[],byte[]>(table,[1,8]).ObjectGet<byte[]>(),
                    2=>tx.ObjectGetByFixedAddress<byte[]>(table,p),
                    _=>Record(i,10)
                };
                if(op!=0){
                    input.Entity=Data[(i+1)%Data.Length];
                    input.Indexes=Keys(20);
                    input.IncludeOldEntityIntoResult=op!=6;
                    input.NewEntity=op==3;
                }
                var changed=tx.ObjectInsert(table,input,fast);
                Console.WriteLine($"change {label} {Result(changed,false)} {Print(tx,table,p)}");
                if(op==4)tx.ObjectRemove(table,[1,8],fast);
                if(op==5)tx.ObjectRemove(table,[2,20,8],fast);
                if(op==6)tx.ObjectRemove(table,null,fast);
                tx.RandomKeySorter.Flush(table);
                Console.WriteLine($"flushed {label} {Print(tx,table,p)}");
                if(op==7)tx.Rollback();else tx.Commit();
            }
            using(var read=db.GetTransaction()){
                Console.WriteLine($"final {label} {Print(read,table,p)}");
                read.ObjectRemove(table,[3,255],fast);
                read.Commit();
                Console.WriteLine($"removed {label} {Print(read,table,p)}");
            }
        }
    }

    static void Lookup(DBreezeEngine db,string m){
        string table="raw-object";
        using var tx=db.GetTransaction();
        var result=tx.ObjectInsert(table,Record(2,10));
        var p=result.PtrToObject;
        byte[] high=p.ToArray();high[0]=255;
        byte[] nil=p.ToArray();nil[12]=128;
        byte[][] addresses=[null,[],[1],p[..15],new byte[16],p,high,nil,p.Concat(new byte[]{1,2}).ToArray()];
        for(int i=0;i<addresses.Length;i++)tx.Insert(table,new byte[]{9,(byte)i},addresses[i]);
        tx.Commit();
        foreach(bool lazy in new[]{true,false}){
            tx.ValuesLazyLoadingIsOn=lazy;
            for(int i=0;i<=addresses.Length;i++){
                var a=i==addresses.Length?null:addresses[i];
                var row=tx.Select<byte[],byte[]>(table,[9,(byte)i]);
                var first=Observe(()=>Status(row.ObjectGet<byte[]>()));
                var second=Observe(()=>Status(tx.ObjectGetByFixedAddress<byte[]>(table,a)));
                var last=Observe(()=>Status(tx.ObjectGetByFixedAddress<byte[]>("absent",a)));
                Console.WriteLine($"lookup {m} {lazy} {i} {first} {second} {last}");
            }
        }
    }

    static string Snapshot(Transaction tx,string table){
        tx.RandomKeySorter.Flush(table);
        return "K"+string.Join(",",tx.SelectForward<byte[],byte[]>(table).Select(r=>Hex(r.Key)));
    }
    static void CheckInput(DBreezeEngine db,string m){
        for(int variant=0;variant<2;variant++)for(int i=0;i<16;i++){
            string table=$"input-{variant}-{i}";
            using var tx=db.GetTransaction();
            Index pk=new(1,(byte)10){PrimaryIndex=true};
            Index empty=new(2,(object)null){PrimaryIndex=true};
            Index second=new(3,(byte)30);
            Index unique=new(4,(byte)40){AddPrimaryToTheEnd=false};
            List<Index> list=i switch{
                0 or 1=>null,2=>[],3=>[pk,empty],4=>[empty],5=>[second],
                6=>[unique],7=>[empty,second,unique],8=>[pk,second,new(3,(byte)31)],
                9=>[pk,second,unique,new(4,(byte)41)],10=>[new(6)],11=>[new(6,(object)null)],
                12=>[new(6,Array.Empty<byte>()){PrimaryIndex=true},second],
                13=>[pk,new(6)],14=>[unique,new(2,(object)null)],_=>[empty,unique]
            };
            var input=i==0?null:new Item{Entity=[1,2],Indexes=list,NewEntity=variant!=0};
            string result=Observe(()=>Result(tx.ObjectInsert(table,input),false));
            string first=Snapshot(tx,table);
            string next=Observe(()=>Result(tx.ObjectInsert(table,new Item{Entity=[3],Indexes=[pk,second]}),false));
            Console.WriteLine($"input {m} {variant} {i} {result} {first} {next} {Snapshot(tx,table)}");
            tx.Rollback();
        }
    }

    static void Aliases(DBreezeEngine db,string m){
        for(int i=0;i<4;i++){
            string table=$"alias-{i}";
            byte[] pk=[10,20],part=[30,40],end=[50];
            var primary=new Index(1,(i&1)==0?[pk]:[pk,end]){PrimaryIndex=true};
            var second=new Index(2,(i&2)==0?[part]:[part,end]);
            var unique=new Index(3,part,end){AddPrimaryToTheEnd=false};
            var item=new Item{Entity=[9],Indexes=[primary,second,unique]};
            using var tx=db.GetTransaction();
            for(int j=0;j<3;j++){
                pk[0]++;part[1]++;end[0]++;
                var result=tx.ObjectInsert(table,item);
                pk[0]++;part[1]++;end[0]++;
                Console.WriteLine($"alias {m} {i} {j} {Result(result,false)} {Snapshot(tx,table)}");
                tx.Commit();
            }
        }
    }

    public static void Run(){
        string folder=Path.Combine(MemoryIsolation.Folder,"members");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            var db=store.Engine;
            if(m=="m")Members();
            CheckInput(db,m);
            Aliases(db,m);
            Zero(db,m);
            Lookup(db,m);
            Changes(db,m);
        }
    }
}
