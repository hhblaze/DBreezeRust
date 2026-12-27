using DBreeze;
using DBreeze.Transactions;

static class IdentityCases {
    static readonly byte[][] Prior=[null,[],[1],[0,255],[128,1,37],[128,0,0,1],[255,255,255,255],[0,1,2,3,4,5,6],
        [128,0,0,0,0,0,0,1],[255,255,255,255,255,255,255,255],[1,2,3,4,5,6,7,8,9]];
    static readonly uint[] Seeds=[0,1,2,32767,32768,65535,65536,2147483647,2147483648,uint.MaxValue];
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);
    static string Read(Transaction tx,string table,byte[] address){
        var r=tx.Select<byte[],byte[]>(table,address??[0]);
        return r.Exists?Hex(r.Value):"_";
    }
    static string Take<T>(Transaction tx,string table,byte[] address,uint seed){
        try{return tx.ObjectGetNewIdentity<T>(table,address,seed).ToString();}
        catch(Exception ex){return ex.GetType().Name;}
    }

    static void Check<T>(DBreezeEngine db,string m,string kind){
        string table="ids-"+kind;
        using var tx=db.GetTransaction();
        for(int i=0;i<Seeds.Length;i++){
            byte[] key=i switch{0=>null,1=>[0],2=>[],_=>[0,(byte)i,0,255]};
            uint seed=Seeds[i];
            string a=Take<T>(tx,table,key,seed);
            string b=Take<T>(tx,table,key,0);
            string before=Read(tx,table,key);
            tx.RandomKeySorter.Flush(table);
            string flush=Read(tx,table,key);
            string c=Take<T>(tx,table,key,seed);
            tx.Commit();
            string committed=Read(tx,table,key);
            string d=Take<T>(tx,table,key,seed);
            tx.Rollback();
            Console.WriteLine($"seed {m} {kind} {i} {a} {b} {before} {flush} {c} {committed} {d} {Read(tx,table,key)}");
        }
        byte[] address=[91,0,8];
        for(int i=0;i<Prior.Length;i++){
            for(int mode=0;mode<5;mode++){
                if(mode!=0)tx.Insert(table,address,new byte[]{128,0,0,1,2,3,4,5});
                if(mode==0)tx.Insert(table,address,Prior[i]);
                if(mode==1)tx.InsertRandomKeySorter(table,address,Prior[i]);
                if(mode==2){tx.Insert(table,address,Prior[i]);tx.RemoveRandomKeySorter(table,address);}
                if(mode==3){tx.Insert(table,address,Prior[i]);tx.InsertRandomKeySorter<byte[],byte[]>(table,address,null);}
                if(mode==4){
                    var data=Prior[i]?.ToArray();
                    tx.InsertRandomKeySorter(table,address,data);
                    if(data?.Length>0)data[^1]^=1;
                }
                string a=Take<T>(tx,table,address,0);
                string b=Take<T>(tx,table,address,uint.MaxValue);
                string prior=Read(tx,table,address);
                tx.RandomKeySorter.Flush();
                string final=Read(tx,table,address);
                Console.WriteLine($"source {m} {kind} {i} {mode} {a} {b} {prior} {final}");
                tx.Rollback();
            }
        }
        byte[] keyArray=[61,62,63];
        string first=Take<T>(tx,table,keyArray,5);
        keyArray[1]++;
        string second=Take<T>(tx,table,keyArray,7);
        tx.Commit();
        Console.WriteLine($"alias {m} {kind} {first} {second} {Read(tx,table,[61,62,63])} {Read(tx,table,keyArray)}");
    }

    public static void Run(){
        string folder=Path.Combine(MemoryIsolation.Folder,"ids");
        foreach(var m in new[]{"m","d","r"}){
            using var store=new ScanStore(m=="m"?"memory":(m=="d"?"":"remote=")+Path.Combine(folder,m));
            var db=store.Engine;
            Check<short>(db,m,"i16"); Check<ushort>(db,m,"u16");
            Check<int>(db,m,"i32"); Check<uint>(db,m,"u32");
            Check<long>(db,m,"i64"); Check<ulong>(db,m,"u64");
            using var tx=db.GetTransaction();
            Console.WriteLine($"reject {m} {Take<byte>(tx,"bad",null,1)} {Take<float>(tx,"bad",null,2)} {Take<int?>(tx,"bad",null,3)}");
            tx.Commit();
            Console.WriteLine($"after {m} {db.Scheme.IfUserTableExists("bad")} {Read(tx,"bad",null)}");
        }
    }
}
