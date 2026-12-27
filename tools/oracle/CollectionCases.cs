using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;
using System.Text;

// Compare collection replacement through all four public table targets.
// We report whether each live record kept its address, never the offset.
static class CollectionCases {
    static readonly string[] Names=["","a","A","ab","b","é","🧊","lost"];
    static readonly int[][] Inputs=[[],[6,1,0,3,7,5],[2,4,0],[4,2,6,0],[2,4,0,5],[1,3],[],[],[1,2,3,5,0],[4,0,6,5],[0,2,5,6],[],[3,5,0],[],[2,4,0],[1,2]];
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);

    public static void Run(){
        string root=Path.Combine(MemoryIsolation.Folder,"collections");
        foreach(var (mode,path) in new[]{("m","memory"),("d",root),("r","remote="+Path.Combine(root,"remote"))}){
            using var store=new ScanStore(path);
            for(int level=0;level<4;level++)foreach(bool set in new[]{false,true}){
                Series(store.Engine,mode,level,set,"txt",s=>s,null);
                Series(store.Engine,mode,level,set,"utf",s=>new DbUTF8(s),null);
                Series(store.Engine,mode,level,set,"fold",s=>s,StringComparer.OrdinalIgnoreCase);
                Series(store.Engine,mode,level,set,"bin",Encoding.UTF8.GetBytes,null);
                Series(store.Engine,mode,level,set,"new",s=>s.Length==0?new byte[0]:Encoding.UTF8.GetBytes(s),null);
            }
        }
    }

    static void Series<K>(DBreezeEngine db,string mode,int level,bool set,string kind,Func<string,K> convert,IEqualityComparer<K> comparer){
        string group=(set?"set":"map")+level;
        string name=group+kind;
        byte[][] previous=new byte[Names.Length][];
        int Id(K k)=>Array.IndexOf(Names,k is byte[] data?Encoding.UTF8.GetString(data):k?.ToString());

        void Snapshot(Transaction tx,int n,string stage){
            using var outer=level==0?null:tx.SelectTable(name,(byte)13,2);
            using var inner=level==3?outer.GetTable((byte)19,1):null;
            var target=inner??outer;
            string payload;
            if(set){
                var data=level switch {
                    0=>tx.SelectHashSet<K>(name),
                    1=>tx.SelectHashSet<byte,K>(name,13,2),
                    2=>outer.SelectHashSet<K>(),
                    _=>outer.SelectHashSet<byte,K>(19,1)
                };
                payload=string.Join(",",data.Select(Id).Order());
            }else try{
                var data=level switch {
                    0=>tx.SelectDictionary<K,byte[]>(name),
                    1=>tx.SelectDictionary<byte,K,byte[]>(name,13,2),
                    2=>outer.SelectDictionary<K,byte[]>(),
                    _=>outer.SelectDictionary<byte,K,byte[]>(19,1)
                };
                payload=string.Join(",",data.OrderBy(kv=>Id(kv.Key)).Select(kv=>$"{Id(kv.Key)}={Hex(kv.Value)}"));
            }catch(ArgumentNullException){
                payload="!ArgumentNullException";
            }
            List<string> state=[];
            for(int i=0;i<Names.Length;i++){
                var key=convert(Names[i]);
                var row=level==0?tx.Select<K,byte[]>(name,key):target.Select<K,byte[]>(key);
                if(row.Exists){
                    byte[] ptr=row.LinkToValue;
                    state.Add($"{i}{(previous[i]!=null&&ptr.SequenceEqual(previous[i])?'=':'+')}{Hex(row.Value)}");
                    if(stage=="final")previous[i]=ptr;
                }else if(stage=="final")previous[i]=null;
            }
            Console.WriteLine($"{group} {mode} {kind} {n} {stage} [{payload}] [{string.Join(",",state)}]");
        }

        for(int n=0;n<Inputs.Length;n++){
            using var tx=db.GetTransaction();
            tx.ValuesLazyLoadingIsOn=n%2==0 || n>=12;
            bool replace=n!=1&&n!=2&&n!=6&&n!=8;
            var map=new Dictionary<K,byte[]>(comparer);
            var keys=new HashSet<K>(comparer);
            foreach(int i in Inputs[n]){
                if(kind=="fold"&&keys.Contains(convert(Names[i])))continue;
                keys.Add(convert(Names[i]));
                map.Add(convert(Names[i]),i==5||i==0&&n>=12?null:i==3?[]:[(byte)i,(byte)n]);
            }
            if(kind=="bin"&&n==9){
                keys.Add(convert("b"));
                map.Add(convert("b"),[98,99]);
            }
            string draft="draft";
            try{
            using(var t=level<2?null:tx.InsertTable(name,(byte)13,2)){
                if(set){
                    switch(level){
                        case 0:tx.InsertHashSet(name,keys,replace);break;
                        case 1:tx.InsertHashSet(name,(byte)13,keys,2,replace);break;
                        case 2:t.InsertHashSet(keys,replace);break;
                        default:t.InsertHashSet((byte)19,keys,1,replace);break;
                    }
                }else{
                    switch(level){
                        case 0:tx.InsertDictionary(name,map,replace);break;
                        case 1:tx.InsertDictionary(name,(byte)13,map,2,replace);break;
                        case 2:t.InsertDictionary(map,replace);break;
                        default:t.InsertDictionary((byte)19,map,1,replace);break;
                    }
                }
            }
            }catch(ArgumentNullException ex) when(ex.ParamName=="key"){
                draft="!ArgumentNullException";
            }
            Snapshot(tx,n,draft);
            if(n==3||n==5)tx.Rollback();else tx.Commit();
            Snapshot(tx,n,"final");
        }
    }
}
