using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Transactions;
using Sequence = System.Collections.Generic.IEnumerator<DBreeze.DataTypes.Row<int,int>>;

static class ScanTiming {
    public static void Run(string path){
        using var store=new ScanStore(path);
        var e=store.Engine;
        for(int bits=0;bits<8;bits++){
            string a=$"s{bits}a",b=$"s{bits}b",p=$"s{bits}p",m=$"s{bits}m",empty=$"s{bits}e";
            using(var t=e.GetTransaction()){
                t.SynchronizeTables("s*");
                var sub=t.InsertTable<int>(p,7,0);
                foreach(int i in new[]{1,3,5,7}){
                    t.Insert(a,i,i);
                    sub.Insert(i,i+10);
                    t.Insert(b,i,i+20);
                }
                t.Insert(empty,1,1);
                t.RemoveKey<int>(empty,1);
                t.Commit();
            }
            store.CheckMixed(path,a,b);
            store.CheckMixed(path,a,p);
            using var r=e.GetTransaction();
            r.ReadVisibilityScopeModifier_GenerateNewTableForRead=(bits&1)!=0;
            r.ReadVisibilityScopeModifier_DirtyRead=(bits&2)!=0;
            r.ValuesLazyLoadingIsOn=(bits&4)!=0;
            var child=r.SelectTable<int>(p,7,0);
            var active=new List<(string,Sequence)>();
            foreach(bool scoped in new[]{false,true}){
                void Add(string name,IEnumerable<Row<int,int>> rows){
                    for(int steps=0;steps<=1;steps++){
                        var it=rows.GetEnumerator();
                        if(steps>0)it.MoveNext();
                        active.Add(($"{bits} {(scoped?1:0)} {steps} {name}",it));
                    }
                }
                Add("allF",r.SelectForward<int,int>(a,scoped));
                Add("allB",r.SelectBackward<int,int>(a,scoped));
                Add("boundF",r.SelectForwardFromTo<int,int>(a,0,true,9,true,scoped));
                Add("boundB",r.SelectBackwardFromTo<int,int>(a,9,true,0,true,scoped));
                Add("mergeF",r.Multi_SelectForwardFromTo<int,int>(new HashSet<string>{a,b},0,true,9,true,scoped));
                Add("mergeB",r.Multi_SelectBackwardFromTo<int,int>(new HashSet<string>{a,b},9,true,0,true,scoped));
                Add("childF",child.SelectForward<int,int>(scoped));
                Add("childB",child.SelectBackward<int,int>(scoped));
                Add("empty",r.SelectForward<int,int>(empty,scoped));
                Add("missing",r.SelectForward<int,int>(m,scoped));
            }
            Task.Run(()=>{
                using var t=e.GetTransaction();
                t.SynchronizeTables("s*");
                var sub=t.InsertTable<int>(p,7,0);
                foreach(int i in new[]{2,3,6}){
                    t.Insert(a,i,i+100);
                    sub.Insert(i,i+110);
                    t.Insert(b,i,i+120);
                }
                t.RemoveKey<int>(a,5);
                t.RemoveKey<int>(b,5);
                sub.RemoveKey(5);
                t.Insert(empty,1,41);
                t.Insert(m,1,51);
                t.Commit();
            }).GetAwaiter().GetResult();
            foreach(var (tag,it) in active){
                var data=new List<string>();
                using(it)while(it.MoveNext()){
                    var row=it.Current;
                    data.Add($"{row.TableName??"-"}:{row.Key}={row.Value}");
                }
                Console.WriteLine($"{tag} [{string.Join(",",data)}]");
            }
        }
    }
}
