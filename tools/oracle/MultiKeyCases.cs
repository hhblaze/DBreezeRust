using DBreeze.Utils;
using Key = (int A, int B, int C);
using Pair = ((int A,int B,int C) Key,string Value);

static partial class MultiKeyProbe
{
    static string Status(Func<string> action) {
        try {return action();}
        catch(Exception e) {return e.GetType().Name;}
    }
    static string Values(IEnumerable<Pair> rows)=>string.Join("|", rows.Select(x=>
        $"{x.Key.A},{x.Key.B},{x.Key.C}={x.Value??"~"}"));

    static void CheckArity<K>(K key) where K: System.Runtime.CompilerServices.ITuple {
        Console.WriteLine($"plain-arity {key.Length} "+Status(()=>{
            var m=new MultiKeyDictionary<K,int>();m[key]=42;
            return m.GetAll().Single().Item1.Equals(key)?m[key].ToString():"wrong";
        }));
        Console.WriteLine($"sorted-arity {key.Length} "+Status(()=>{
            var m=new MultiKeySortedDictionary<K,int>();m[key]=42;
            return m.GetAll().Single().Item1.Equals(key)?m[key].ToString():"wrong";
        }));
        Console.WriteLine($"concurrent-arity {key.Length} "+Status(()=>{
            using var m=new MultiKeyConcurrentSortedDictionary<K,int>();m[key]=42;
            return m.GetAll().Single().Item1.Equals(key)?m[key].ToString():"wrong";
        }));
    }

    static void Trace(string label,Operations d) {
        uint state=0x9e3779b9;
        for(int i=0;i<4096;i++) {
            state=unchecked(state*1664525u+1013904223u);
            int a=(int)(state>>24)%4, b=(int)(state>>16)%5, c=(int)(state>>8)%6;
            Key k=(a,b,c);
            string value=i%7==0?null:i.ToString();
            if(i%53==0)d.Clear();
            switch((state>>12)%9) {
                case 0:d.Remove(k);break;
                case 1:d.RemovePrefix([a,b]);break;
                case 2:d.RemovePrefix([a]);break;
                case 3:d.RemovePrefix([a,b,c]);break;
                case 4:d.Set(k,value);break;
                default:d.Add(k,value);break;
            }
            bool found=d.TryGetValue(k,out string current);
            Console.WriteLine($"{label}-rows {i} {d.Count()} {d.Contains(k)} {found} {current??"~"} {d.Get(k)??"~"} {d.Item(k)??"~"} {Values(d.GetAll())}");
            object[] prefix=(i%5) switch {0=>[],1=>[a],2=>[a,b],3=>[a,b,c],_=>[a,b,c,0]};
            Console.WriteLine($"{label}-prefix {i} {Values(d.GetByKeyStart(prefix))}");
        }
        object[][] parts=[null,[],[1],[1,2],[1,2,3],[1,2,-99,0],[1,2,null,null],
            [1L],[1,2L],[7,2L],[1,2,3L],[null],[1,null],[7,null],[1,2,null]];
        for(int mode=0;mode<4;mode++) {
            for(int i=0;i<parts.Length;i++) {
                d.Clear();
                if(mode!=0) {
                    d.Add((1,2,3),"a");d.Add((1,2,4),"b");d.Add((1,3,5),"c");
                    if(mode==2)d.RemovePrefix([1]);
                    if(mode==3){d.Remove((1,2,3));d.Remove((1,2,4));d.Remove((1,3,5));}
                }
                string phase="call";
                var read=Status(()=>{
                    var sequence=d.GetByKeyStart(parts[i]);
                    phase="iterate";
                    string rows=Values(sequence);
                    phase="done";
                    return rows;
                });
                Console.WriteLine($"{label}-timing {mode} {i} {phase}");
                var remove=Status(()=>{d.RemovePrefix(parts[i]);return "ok";});
                Console.WriteLine($"{label}-part {mode} {i} {read} {remove} {d.Count()} {Values(d.GetAll())}");
            }
        }
        static IEnumerable<Pair> Partial(){
            yield return ((3,4,5),"abc");
            throw new InvalidDataException();
        }
        try {
            foreach(string op in new[]{"throw","after","null","none","normal"}) {
                d.Clear();d.Add((1,2,3),"a");d.Add((1,2,4),"b");
                MultiKeyDictionary.ByteArrayDeSerializator=op switch {
                    "throw"=>(_,_)=>throw new InvalidDataException(),
                    "after"=>(_,_)=>Partial(),"null"=>(_,_)=>null,
                    "normal"=>(_,_)=>new Pair[]{((3,4,5),"abc"),((3,4,5),"again")},_=>null
                };
                string status=Status(()=>{d.Deserialize([1]);return "ok";});
                Console.WriteLine($"{label}-decode {op} {status} {d.Count()} {Values(d.GetAll())}");
            }
        }finally{MultiKeyDictionary.ByteArrayDeSerializator=null;}
    }

    static void Fields(string label, Operations d, Action<long> assign, Func<ReaderWriterLockSlim> readLock, Action<ReaderWriterLockSlim> assignLock) {
        using var shared=new ReaderWriterLockSlim();
        bool missing=readLock()==null;
        assignLock(shared);
        // A caller-managed write lock cannot be reacquired by this thread.
        shared.EnterWriteLock();
        try {
            foreach(long count in new[]{long.MinValue,-1,0,1,long.MaxValue}) {
                d.Add((1,2,3),"first");
                assign(count);
                d.Set((1,2,3),"replace");
                long replaced=d.Count();
                d.Add((1,2,4),"second");
                long added=d.Count();
                string rows=Values(d.GetAll());
                d.RemovePrefix([1,2]);
                long removed=d.Count();
                d.Clear();
                Console.WriteLine($"{label}-fields {count} {missing} {ReferenceEquals(shared,readLock())} {replaced} {added} {rows} {removed} {d.Count()}");
            }
        }finally{shared.ExitWriteLock();assignLock(null);}
    }
    static void NullableKeys(string label, Action<(int?,int?,int?),int> insert,
        Func<IEnumerable<((int?,int?,int?),int)>> all, Func<object[],IEnumerable<((int?,int?,int?),int)>> prefix,
        Func<long> count, Action clear) {
        string Text(IEnumerable<((int?,int?,int?),int)> rows) => string.Join("|", rows.Select(r=>
            $"{r.Item1.Item1},{r.Item1.Item2},{r.Item1.Item3}={r.Item2}"));
        for(int mask=0;mask<=7;mask++)
        for(int mode=0;mode<4;mode++){
            clear();
            if(mode==1 || mode==3)insert((2,7,5),55);
            if(mode==2 || mode==3)insert((2,2,4),66);
            void Step(int n,(int?,int?,int?) k,int v){
                var status=Status(()=>{insert(k,v);return "ok";});
                var data=Status(()=>Text(all()));
                var branch=Status(()=>Text(prefix([2])));
                var leaf=Status(()=>Text(prefix([2,2,4])));
                var error=Status(()=>Text(prefix([2,null])));
                Console.WriteLine($"{label}-insert {mask} {mode} {n} {status} {count()} [{data}] [{branch}] [{leaf}] [{error}]");
            }
            Step(0,((mask&1)==0?2:null,(mask&2)==0?2:null,(mask&4)==0?4:null),1);
            Step(1,(1,1,1),2);
            Step(2,(2,1,1),3);
            Step(3,(2,2,3),4);
            Step(4,(2,2,4),5);
            Step(5,(2,2,4),6);
        }
    }

    static void Inserts() {
        var p=new MultiKeyDictionary<(int?,int?,int?),int>();
        var s=new MultiKeySortedDictionary<(int?,int?,int?),int>();
        using var c=new MultiKeyConcurrentSortedDictionary<(int?,int?,int?),int>();
        NullableKeys("plain",p.Add,p.GetAll,p.GetByKeyStart,()=>p.Count,p.Clear);
        NullableKeys("sorted",s.Add,s.GetAll,s.GetByKeyStart,()=>s.Count,s.Clear);
        NullableKeys("concurrent",c.Add,c.GetAll,c.GetByKeyStart,()=>c.Count,c.Clear);
    }
    static void Codecs(string label, Operations d) {
        static string Hex(byte[] data)=>data==null?"null":"x"+Convert.ToHexString(data);
        try {
            for(int n=0;n<8;n++){
                d.Clear();
                for(int i=0;i<n;i++) d.Add((i%3,i%2,7-i),i%4==0?null:"v"+i);
                foreach(string op in new[]{"none","null","throw","one","all","twice","empty"}){
                    int calls=0;
                    string seen="-";
                    MultiKeyDictionary.ByteArraySerializator=op=="none"?null:value=>{
                        calls++;
                        var stream=(IEnumerable<Pair>)value;
                        if(op=="throw")throw new InvalidDataException();
                        if(op=="null")return null;
                        if(op=="empty")return [];
                        if(op=="one")stream=stream.Take(1);
                        seen=Values(stream);
                        if(op=="twice")seen+=";"+Values(stream);
                        return System.Text.Encoding.UTF8.GetBytes(seen);
                    };
                    string result=Status(()=>Hex(d.Serialize()));
                    Console.WriteLine($"{label}-encode {n} {op} {calls} [{seen}] {result} [{Values(d.GetAll())}]");
                }
            }
            foreach(byte[] bytes in new byte[][]{null,[],[1,2,3]})
            foreach(string op in new[]{"none","null","throw","zero","one","after","many"}){
                d.Clear();
                d.Add((1,2,3),"old");
                string seen="-";
                int calls=0;
                IEnumerable<Pair> Read(){
                    if(op=="zero")yield break;
                    yield return ((3,2,1),"one");
                    if(op=="after")throw new InvalidDataException();
                    if(op=="one")yield break;
                    yield return ((2,1,1),null);
                    yield return ((3,2,1),"new");
                }
                MultiKeyDictionary.ByteArrayDeSerializator=op=="none"?null:(data,type)=>{
                    if(type!=typeof(IEnumerable<Pair>))throw new Exception("decoder argument");
                    calls++;
                    seen=Hex(data);
                    if(op=="throw")throw new InvalidDataException();
                    return op=="null"?null:Read();
                };
                string outcome=Status(()=>{d.Deserialize(bytes);return "ok";});
                Console.WriteLine($"{label}-load {op} {Hex(bytes)} {calls} {seen} {outcome} {d.Count()} [{Values(d.GetAll())}]");
            }
        }finally{
            MultiKeyDictionary.ByteArraySerializator=null;
            MultiKeyDictionary.ByteArrayDeSerializator=null;
        }
    }

    static void Reentry() {
        using var c=new MultiKeyConcurrentSortedDictionary<Key,string>();
        try {
            c.Add((9,9,9),"old");
            MultiKeyDictionary.ByteArraySerializator=_=>{long n=c.Count;return [];};
            Console.WriteLine($"reentry read {Status(()=>{c.Serialize();return "ok";})} {c.Count}");
            IEnumerable<Pair> Load() {
                yield return ((7,8,9),"first");
                var n=c.Count;
                yield return ((8,9,0),n.ToString());
            }
            long before=-1;
            MultiKeyDictionary.ByteArrayDeSerializator=(data,type)=>{before=c.Count;return Load();};
            string result=Status(()=>{c.Deserialize(null);return "ok";});
            Console.WriteLine($"reentry write {before} {result} {c.Count} {Values(c.GetAll())}");
            c.Dispose();
            MultiKeyDictionary.ByteArrayDeSerializator=(_,_)=>throw new InvalidDataException();
            Console.WriteLine($"reentry disposed {Status(()=>{c.Deserialize([]);return "ok";})} {Status(()=>{c.Serialize();return "ok";})}");
        }finally{
            MultiKeyDictionary.ByteArraySerializator=null;
            MultiKeyDictionary.ByteArrayDeSerializator=null;
        }
    }
    sealed class SharedValue{
        public int Value;
        public SharedValue Peer;
    }

    static void Clones(){
        foreach(bool sorted in new[]{false,true})
        foreach(bool sync in new[]{false,true})
        foreach(int state in Enumerable.Range(0,5))
        foreach(long count in new[]{0L,-7L,long.MaxValue,3L}){
            var kind=sorted?"sorted":"plain";
            string label=$"{kind}-clone {(sync?1:0)} {state} {count}";
            var p=new MultiKeyDictionary<Key,SharedValue>();
            var s=new MultiKeySortedDictionary<Key,SharedValue>();
            Key a=(1,2,3),b=(1,2,4),c=(2,2,3);
            var first=new SharedValue{Value=7};
            var second=new SharedValue{Value=9,Peer=first};
            first.Peer=second;
            void Insert(Key key,SharedValue value){if(sorted)s.Add(key,value);else p.Add(key,value);}
            if(state!=0){
                Insert(a,first);Insert(b,first);Insert(c,second);
                if(state==2){if(sorted)s.Remove(c);else p.Remove(c);}
                if(state==3){if(sorted)s.Clear();else p.Clear();}
                if(state==4)Insert(c,null);
            }
            using var gate=sync?new ReaderWriterLockSlim():null;
            if(sorted){s.Count=count;s.Sync=gate;}else{p.Count=count;p.Sync=gate;}
            var plain=sorted?null:p.CloneMultiKeyDictionary();
            var ordered=sorted?s.CloneMultiKeySortedDictionary():null;
            ReaderWriterLockSlim target=sorted?ordered.Sync:plain.Sync;
            SharedValue Fetch(Key key)=>sorted?ordered.Get(key):plain.Get(key);
            var left=Fetch(a);var right=Fetch(b);
            var item=Fetch(c);
            if(left!=null)left.Value++;
            long reported=sorted?ordered.Count:plain.Count;
            int bits=(target!=null?1:0)|(ReferenceEquals(target,gate)?2:0)|
                (left==first?4:0)|(left==right?8:0)|(left?.Peer==item?16:0)|(left?.Peer?.Peer==left?32:0)|
                ((sorted?ordered.Contains(c):plain.Contains(c))?64:0);
            Console.WriteLine($"{label} {reported} {bits} {first.Value} {left?.Value??-1} {right?.Value??-1} {item?.Value??-1}");
            if(target!=gate)target?.Dispose();
        }
    }

    static void CloneWalk(){
        try{
            foreach(bool sorted in new[]{false,true})
            for(int state=0;state<5;state++)
            for(int op=0;op<8;op++){
                string name=sorted?"sorted":"plain";
                var p=new MultiKeyDictionary<Key,string>();
                var s=new MultiKeySortedDictionary<Key,string>();
                var original=sorted?Bind(s):Bind(p);
                if(state>0){
                    original.Add((2,1,1),"a");
                    original.Add((1,1,1),"b");
                    original.Add((3,1,2),null);
                    original.Add((2,1,3),"c");
                    original.Add((2,1,4),"d");
                    if(state==2){original.Remove((2,1,3));original.Remove((1,1,1));original.RemovePrefix([3]);}
                    if(state==3)original.Clear();
                }
                var d=sorted?Bind(s.CloneMultiKeySortedDictionary()):Bind(p.CloneMultiKeyDictionary());
                if(state==2 || state==4){
                    d.Add((4,2,2),"x");d.Add((2,1,2),"y");d.Add((1,1,5),"z");
                }
                string Serialize(bool consume){
                    string seen="-";
                    MultiKeyDictionary.ByteArraySerializator=value=>{
                        if(consume)seen=Values((IEnumerable<Pair>)value);
                        return [1];
                    };
                    return Status(()=>{d.Serialize();return seen;});
                }
                string before=Serialize(false);
                string probe=Status(()=>op switch{
                    0=>Serialize(true),
                    1=>Values(d.GetAll()),
                    2=>Values(d.GetByKeyStart([2])),
                    3=>Values(d.GetByKeyStart([5])),
                    4=>Values(d.GetByKeyStart([2,1,1])),
                    5=>Values(d.GetByKeyStart([2,null])),
                    6=>d.Get((2,1,1))??"~",
                    _=>d.Contains((2,1,1)).ToString()
                });
                string after=Serialize(true);
                d.Clear();d.Add((5,2,1),"new");
                string again=Serialize(true);
                string rows=Status(()=>Values(d.GetAll()));
                Console.WriteLine($"{name}-clone-walk {state} {op} [{before}] [{probe}] [{after}] [{again}] [{rows}] {original.Count()}");
            }
        }finally{MultiKeyDictionary.ByteArraySerializator=null;}
    }

    public static void Cases() {
        CloneWalk();
        Clones();
        Inserts();
        CheckArity(ValueTuple.Create(1));
        CheckArity((1,2));
        CheckArity((1,2,3));
        CheckArity((1,2,3,4));
        CheckArity((1,2,3,4,5));
        CheckArity((1,2,3,4,5,6));
        CheckArity((1,2,3,4,5,6,7));
        CheckArity((1,2,3,4,5,6,7,8));
        CheckArity((1,2,3,4,5,6,7,8,9));
        CheckArity((1,2,3,4,5,6,7,8,9,10));
        CheckArity((1,2,3,4,5,6,7,8,9,10,11));
        CheckArity((1,2,3,4,5,6,7,8,9,10,11,12));
        CheckArity((1,2,3,4,5,6,7,8,9,10,11,12,13));
        CheckArity((1,2,3,4,5,6,7,8,9,10,11,12,13,14));
        CheckArity((1,2,3,4,5,6,7,8,9,10,11,12,13,14,15));
        CheckArity((1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16));
        var plain=new MultiKeyDictionary<Key,string>();
        var sorted=new MultiKeySortedDictionary<Key,string>();
        Fields("plain",Bind(plain),v=>plain.Count=v,()=>plain.Sync,v=>plain.Sync=v);
        Fields("sorted",Bind(sorted),v=>sorted.Count=v,()=>sorted.Sync,v=>sorted.Sync=v);
        Trace("plain",Bind(plain));
        Trace("sorted",Bind(sorted));
        using var c=new MultiKeyConcurrentSortedDictionary<Key,string>();
        Trace("concurrent",Bind(c));
        Codecs("plain",Bind(new MultiKeyDictionary<Key,string>()));
        Codecs("sorted",Bind(new MultiKeySortedDictionary<Key,string>()));
        using(var fresh=new MultiKeyConcurrentSortedDictionary<Key,string>())Codecs("concurrent",Bind(fresh));
        Reentry();
        var old=c.GetAll();
        MultiKeyDictionary.ByteArraySerializator=_=>{var n=c.Count;return [];};
        try {
            string reentry=Status(()=>{c.Serialize();return "ok";});
#if DBREEZE_144
            if(reentry!="ok")throw new InvalidDataException("Concurrent serializer cannot read its own map");
#else
            if(reentry!="LockRecursionException")throw new InvalidDataException("Review concurrent serializer reentry");
#endif
        }finally{MultiKeyDictionary.ByteArraySerializator=null;}
        c.Dispose();c.Dispose();
        Console.WriteLine($"dispose {Values(old)} {Status(()=>c.Count.ToString())} {Status(()=>Values(c.GetAll()))} {Status(()=>{c.Add((1,2,3),"v");return "ok";})} {Status(()=>{c.Clear();return "ok";})}");
        Console.WriteLine($"dispose {Status(()=>{c.Deserialize([]);return "ok";})} {c.Serialize()==null}");
    }
}
