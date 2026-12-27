using DBreeze;
using DBreeze.Utils;
using DBreeze.Exceptions;
using Settings=DBreeze.DBreezeResources.Settings;

static class ResourceCases
{
    static Settings Options(int bits) => new() {
        HoldInMemory=(bits & 1)!=0, HoldOnDisk=(bits & 2)!=0, FastUpdates=(bits & 4)!=0,
        InsertWithVerification=(bits & 8)!=0, SortingAscending=(bits & 16)!=0
    };
    static int Bits(Settings s) => (s.HoldInMemory?1:0) + (s.HoldOnDisk?2:0)
        + (s.FastUpdates?4:0) + (s.InsertWithVerification?8:0) + (s.SortingAscending?16:0);
    static string Bytes(byte[] data)=>data==null?"-":Convert.ToHexString(data);
    static string Error(Action action) {
        try { action(); return "ok"; }
        catch (DBreezeException e) {return e.Message+" "+e.InnerException?.GetType().Name;}
        catch (IndexOutOfRangeException) {return "IndexOutOfRangeException";}
        catch (ObjectDisposedException) {return "ObjectDisposedException";}
    }
    static string Pairs(IEnumerable<KeyValuePair<string,int>> rows) =>
        string.Join(",",rows.Select(row=>$"{Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(row.Key))}={row.Value}"));

    sealed record Token(byte Value,int Call=0);
    static void Conversion(DBreezeResources r)
    {
        var before=CustomSerializator.ByteArrayDeSerializator;
        var writer=CustomSerializator.ByteArraySerializator;
        var log=new List<byte>();
        int fail=0;
        try {
            CustomSerializator.ByteArrayDeSerializator=(b,t)=>{
                if(t!=typeof(Token)) throw new InvalidDataException(t.Name);
                byte value=b[0];
                log.Add(value);
                if(fail==log.Count)throw new IndexOutOfRangeException();
                b[0]=255;
                return new Token(value,log.Count);
            };
            CustomSerializator.ByteArraySerializator=o=>{
                byte value=((Token)o).Value;
                log.Add(value);
                if(fail==log.Count)throw new IndexOutOfRangeException();
                return new byte[]{value};
            };
            for(int i=0;i<32;i++){
                var s=Options(i);
                for(int trial=0;trial<=6;trial++){
                    var p=$"converter/{i}/{trial}/";
                    string a=p+"a",b=p+"b",c=p+"c";
                    byte[] data=[2];
                    r.Insert(new Dictionary<string,byte[]>{{a,[1]},{b,data}},Options(2));
                    r.Insert(c,new Token(3),Options(3));
                    data[0]=255;
                    if((i&4)!=0)r.Select<byte[]>(b);
                    if((i&8)!=0)r.Select<byte[]>(a);
                    string[] keys=[b,c,"",a,b,p+"?",c,null,a];
                    fail=trial;
                    log.Clear();
                    string result=null;
                    var error=Error(()=>result=string.Join(",",r.Select<Token>(keys,s).Select(kv=>
                        kv.Key[^1]+"="+(kv.Value==null?"-":$"{kv.Value.Value}.{kv.Value.Call}"))));
                    Console.WriteLine($"repeat {i} {trial} {error} {result} {string.Join(",",log)}");
                    fail=0;
                }
                for(int trial=0;trial<4;trial++){
                    var p=$"write/{i}/{trial}/";
                    string a=p+"a",b=p+"b",c=p+"c";
                    log.Clear();
                    fail=trial;
                    var error=Error(()=>r.Insert<Token>(new Dictionary<string,Token>{
                        {c,new(3)},{"",new(9)},{b,new(2)},{a,new(1)}},s));
                    fail=0;
                    Console.WriteLine($"encode {i} {trial} {error} {string.Join(",",log)} {Bytes(r.Select<byte[]>(a))} {Bytes(r.Select<byte[]>(b))} {Bytes(r.Select<byte[]>(c))}");
                }
                log.Clear();
                fail=1;
                string name=$"null/{i}";
                var blank=Error(()=>r.Insert<Token>(null,new(9),s));
                var failed=Error(()=>r.Insert<Token>(name,new(7),s));
                fail=0;
                Console.WriteLine($"encode {i} single {blank} {failed} {string.Join(",",log)} {Bytes(r.Select<byte[]>(name))}");
            }
        }finally{
            CustomSerializator.ByteArrayDeSerializator=before;
            CustomSerializator.ByteArraySerializator=writer;
        }
    }

    static void Pressure(DBreezeResources r)
    {
        r.Insert("x/a",1,Options(2));
        r.Insert("x/z",2);
        r.Insert<byte[]>("x/error",[1]);
        r.Select<int>("x/hole");
        var many=Enumerable.Range(0,4112).ToDictionary(i=>$"x/{i:D5}",i=>i);
        r.Insert<int>(many);
        var keys=new[]{"x/hole","x/z","x/a","x/00001","x/04111","x/00000"};
        void Observe(int step){
            var pairs=Pairs(r.Select<int>(keys,Options(2)));
            var first=Error(()=>r.Select<int>("x/error"));
            var second=Error(()=>r.Select<int>(new[]{"x/error"}));
            Console.WriteLine($"pressure {step} {pairs} {first} {second}");
        }
        Observe(0);
        r.Insert("x/z",3,Options(2));
        r.Remove("x/hole");
        Observe(1);
        r.Insert("x/00001",77,Options(1));
        r.Insert("x/hole",88,Options(1));
        Observe(2);
        r.Remove("x/z");
        r.Insert("x/z",65,Options(2));
        r.Insert("x/00000",0,Options(10));
        Observe(3);
        byte[] giant=new byte[4*1024*1024+1];
        giant[0]=4;
        giant[^1]=9;
        r.Insert("giant",giant);
        giant[0]=99;
        r.Insert<byte[]>("cold",[7],Options(2));
        var result=r.Select<byte[]>(new[]{"cold","giant"},Options(2));
        Console.WriteLine($"pressure 4 {string.Join(",",result.Select(kv=>$"{kv.Key}={kv.Value.Length}/{kv.Value[0]}/{kv.Value[^1]}"))}");
        Observe(5);
        for(int i=0;i<4;i++){
            int length=65533+i;
            string name=new((char)('j'+i),length);
            string prior=$"batch-{i}";
            r.Insert(prior,1);
            string report(Action action) {
                try {action();return "ok";}
                catch(DBreezeException e){return e.Message;}
            }
            var batch=report(()=>r.Insert<int>(new Dictionary<string,int>{{prior,2},{name,3}}));
            var single=report(()=>r.Insert(name,4));
            var bytes=report(()=>r.Insert(new Dictionary<string,byte[]>{{name,[7]}}));
            var data=r.Select<byte[]>(name);
            Console.WriteLine($"boundary {length} {batch} {single} {bytes} {r.Select<int>(prior)} {Bytes(data)}");
        }
    }

    static void Clr(DBreezeResources r)
    {
        Console.WriteLine($"flags default {Bits(new Settings())}");
        for(int bits=0;bits<32;bits++) {
            var s=Options(bits);
            Console.WriteLine($"flags {bits} {Bits(s)}");
            string p="v"+bits+"/";
            r.Insert<int>(new Dictionary<string,int>{{p+"0",10},{p+"1",20},{p+"2",30}},Options(2));
            r.Insert(p+"1",bits,s);
            r.Insert(p+"m",bits+77,s);
            r.Insert<int?>(p+"n",null,s);
            r.Insert<int?>(p+"i",bits-40,s);
            r.Insert(new Dictionary<string,byte[]>{{p+"a",null},{p+"b",[]},{p+"c",[1,2,3]}},s);
            int? v=r.Select<int?>(p+"i",s);
            Console.WriteLine($"point {bits} {r.Select<int>(p+"1",s)} {r.Select<int>(p+"m",s)} {r.Select<int>(p+"n",s)} {v?.ToString()??"-"} {r.Select<int>((string)null,s)}");
            Console.WriteLine($"bytes {bits} {Bytes(r.Select<byte[]>(p+"a",s))} {Bytes(r.Select<byte[]>(p+"b",s))} {Bytes(r.Select<byte[]>(p+"c",s))}");
            r.Insert<int>(new Dictionary<string,int>{{p+"z",8},{p+"\ue000",9},{p+"😀",12}},Options(2));
            string[] names=[p+"z",p+"0",null,p+"1","",p+"\ue000",p+"😀",p+"m",p+"1",p+"absent",p+"0"];
            Console.WriteLine($"batch {bits} {Pairs(r.Select<int>(names,s))}");
            Console.WriteLine($"batch {bits} {Pairs(r.Select<int>(names,s))}");
            r.Remove(p+"1");
            r.Remove(new List<string>{null,p+"0",p+"0","",p+"m"});
            Console.WriteLine($"remove {bits} {Pairs(r.Select<int>(names,s))}");
            foreach(string mode in new[]{"single","batch","prefix"}) {
                string key=p+"corrupt/"+mode;
                r.Insert<byte[]>(key,[1],s);
                Action a=mode switch {
                    "single"=>()=>r.Select<int>(key),
                    "batch"=>()=>r.Select<int>(new List<string>{key}),
                    _=>()=>r.SelectStartsWith<int>(key).ToList()
                };
                Console.WriteLine($"errors {bits} {mode} {Error(a)} {Error(a)}");
            }
        }
        foreach(bool ascending in new[]{true,false})
        for(int op=0; op<10; op++) {
            var s=new Settings{SortingAscending=ascending};
            var memory=Options(9);
            var disk=Options(10);
            r.Remove(new List<string>{"p1","p2","p3","p21"});
            using var rows=r.SelectStartsWith<int>("p",s).GetEnumerator();
            r.Insert<int>(new Dictionary<string,int>{{"p1",1},{"p2",2},{"p3",3}},disk);
            r.Insert("p2",202,memory);
            if(!rows.MoveNext())throw new InvalidDataException("missing first");
            var result=new List<KeyValuePair<string,int>>{rows.Current};
            switch(op) {
                case 1:r.Insert("p2",203,disk);break;
                case 2:r.Insert("p2",203,Options(14));break;
                case 3:r.Remove("p2");break;
                case 4:r.Insert("p21",99,disk);break;
                case 5:r.Insert("p2",202,memory);break;
                case 6:r.Insert<int>(new Dictionary<string,int>{{"p2",202}},memory);break;
                case 7:r.Remove("absent");break;
                case 8:r.Insert("unrelated",7,disk);break;
                case 9:r.Insert<int>(new Dictionary<string,int>{{"p2",99}},disk);break;
            }
            while(rows.MoveNext())result.Add(rows.Current);
            Console.WriteLine($"prefix {(ascending?1:0)} {op} {Pairs(result)} {r.Select<int>("p2")}");
        }
        foreach(bool asc in new[]{true,false})
        foreach(bool split in new[]{true,false})
        foreach(string op in new[]{"p29","p21","p19","p01","delete","fast"}) {
            string p=$"h{(asc?1:0)}{(split?1:0)}{op}/";
            var s=new Settings{SortingAscending=asc};
            r.Insert<int>(new Dictionary<string,int>{{p+"1",1},{p+"2",2},{p+"3",3}},Options(2));
            r.Insert(p+"2",202,Options(9));
            if(split){r.Insert(p+"21",88);r.Remove(p+"21");}
            using var scan=r.SelectStartsWith<int>(p,s).GetEnumerator();
            if(!scan.MoveNext())throw new InvalidDataException("missing first");
            var result=new List<KeyValuePair<string,int>>{scan.Current};
            if(op=="delete")r.Remove(p+"2");
            else if(op=="fast")r.Insert(p+"2",203,Options(14));
            else r.Insert(p+op[1..],99);
            while(scan.MoveNext())result.Add(scan.Current);
            Console.WriteLine($"history {p} {Pairs(result)}");
        }
        Conversion(r);
        Pressure(r);
        r.Dispose();
        r.Dispose();
        Console.WriteLine($"dispose {Error(()=>r.Insert<int>(null,123))} {Error(()=>r.Insert<int>(null,Options(3)))} {Error(()=>r.Insert((Dictionary<string,byte[]>)null,Options(3)))}");
        Console.WriteLine($"dispose {Error(()=>r.Remove(Array.Empty<string>()))} {Error(()=>r.Insert<int>(new Dictionary<string,int>()))} {Error(()=>r.Select<int>(Array.Empty<string>()))}");
        Console.WriteLine($"dispose {Error(()=>r.Remove(new[]{""}))} {Error(()=>r.Select<int>(new string[]{null}))} {Error(()=>r.Insert<int>(new Dictionary<string,int>{{"",1}}))} {Error(()=>r.Insert(new Dictionary<string,byte[]>{{"",null}}))}");
        Console.WriteLine($"dispose {Error(()=>r.Insert("a",1))} {Error(()=>r.Remove("a"))} {Error(()=>r.Select<int>("a"))}");
        Console.WriteLine($"dispose {Error(()=>r.Remove(""))} {Error(()=>r.SelectStartsWith<int>("a").ToList())} {Error(()=>r.SelectStartsWith<int>("").ToList())}");
    }

    static void Branches(DBreezeResources r,string op){
        foreach(var reverse in new[]{false,true})
        foreach(var fast in new[]{false,true}){
            string p=$"branches/{(reverse?1:0)}/{(fast?1:0)}/";
            if(op=="create"){
                var keys=new[]{"","A","A0","A1","B","B0","B1","B2","C","C0","z"};
                var rows=keys.Select((key,i)=>(key,i)).ToDictionary(x=>p+x.key,x=>x.i);
                r.Insert<int>(rows,Options(fast?6:2));
                r.Remove(p+"C0");
            }
            var settings=Options(reverse?18:2);
            using var scan=r.SelectStartsWith<int>(p,settings).GetEnumerator();
            settings.SortingAscending=!reverse;
            if(!scan.MoveNext())throw new InvalidDataException("missing first");
            var result=new List<KeyValuePair<string,int>>{scan.Current};
            settings.SortingAscending=reverse;
            settings.HoldInMemory=true;
            if(op=="edit"){
                r.Insert(p+"A~",11);
                r.Insert(p+"B~",12);
                r.Insert(p+"C~",13);
            }
            while(scan.MoveNext())result.Add(scan.Current);
            Console.WriteLine($"branches {Pairs(result)}");
        }
    }

    static void Mutable(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        var r=e.Resources;
        foreach(bool reverse in new[]{true,false})
        for(int bits=0;bits<8;bits++){
            string p=$"mutable/{bits}/{(reverse?1:0)}/";
            r.Insert<int>(new Dictionary<string,int>{{p+"0",1},{p+"1",2},{p+"2",3},{p+"3",4}},Options(2));
            var opt=Options(reverse?18:2);
            var rows=r.SelectStartsWith<int>(p,opt);
            opt.SortingAscending=!reverse;
            var result=new List<KeyValuePair<string,int>>();
            using var scan=rows.GetEnumerator();
            for(int step=0;step<4;step++){
                opt.HoldInMemory=(bits&(1<<step))!=0;
                if(!scan.MoveNext())throw new InvalidDataException("missing");
                result.Add(scan.Current);
                opt.SortingAscending=!opt.SortingAscending;
            }
            var batch=r.Select<int>(new[]{p+"3",p+"2",p+"1",p+"0"},Options(2));
            Console.WriteLine($"mutable {Pairs(result)} {Pairs(batch)}");
        }
    }

    static void Files(DBreezeResources r, string op)
    {
        Branches(r,op);
        for(int i=0;i<32;i++){
            string p=$"files/{i}/";
            var settings=Options(i);
            if(op=="create"){
                r.Insert(new Dictionary<string,byte[]>{{p+"a",[1,2]},{p+"b",null},{p+"c",[]},{p+"Я",[0xff]}});
                r.Insert<int>(new Dictionary<string,int>{{p+"d",7},{p+"e",8}},settings);
                r.Insert(p+"a",i,settings);
            } else if(op=="edit"){
                r.Insert(new Dictionary<string,byte[]>{{p+"b",[]},{p+"c",null},{p+"Я",[0xfe]}},settings);
                r.Remove(new List<string>{p+"d",p+"d",p+"a"});
                r.Insert(p+"e",i*10,settings);
            } else if(op!="read") throw new ArgumentException(op);
            var rows=r.SelectStartsWith<byte[]>(p,settings);
            Console.WriteLine($"{i} "+string.Join(",",rows.Select(row=>$"{Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(row.Key))}={Bytes(row.Value)}")));
        }
    }
    static void Live(string folder){
        foreach(var ascending in new[]{true,false})
        foreach(int width in new int[]{1,2,3,4,5,7,8,9,15,16,17,31,32,33,63,64})
        for(int init=0;init<3;init++)
        foreach(string op in new string[]{"","A+","FA+","A-","B+","FB+","B-","Fa+","Fa+ A+","Fa+ A-","FA+ A-","FA+ B+","A+ FA-","A+ FB-","A- FA+","A+ A-","A- A+","A~","F~","F~ A-","F~ B+","F~ A~","A- F~","F~ B-","B+ F~","AB+","AB-","ABF","erase","cut"}){
            if(folder!=null && (width!=2&&width!=3 || init!=0 || !new[]{"A+","FA+ B+","erase","A- FA+","F~ A~"}.Contains(op)))continue;
            string path=folder==null?null:Path.Combine(folder,Guid.NewGuid().ToString("N"));
            var config=path==null?MemoryIsolation.Configuration():new DBreezeConfiguration {DBreezeDataFolderName=path};
            using var db=new DBreezeEngine(config);
            var r=db.Resources;
            var initial=new Dictionary<string,int>{{"p",1},{"pz",2},{"pA",3},{"pB",4}};
            for(int i=0;i<width;i++){
                initial.Add("pA"+(char)(48+i),100+i);
                initial.Add("pB"+(char)(48+i),200+i);
            }
            if(init==1){initial["pA~"]=8;initial["pB~"]=9;}
            r.Insert<int>(initial,Options(init==2?6:2));
            if(init==1)r.Remove(new[]{"pA~","pB~"});
            r.Insert("pA",203,Options(1));
            using var scan=r.SelectStartsWith<int>("p",new Settings{SortingAscending=ascending}).GetEnumerator();
            if(!scan.MoveNext())throw new InvalidDataException("missing first");
            var result=new List<KeyValuePair<string,int>>{scan.Current};
            foreach(var token in op.Split(' ',StringSplitOptions.RemoveEmptyEntries)){
                switch(token){
                    case "Fa+":r.Insert("unrelated",301,Options(6));break;
                    case "A+":case "FA+":r.Insert("pA~",302,Options(token.Length==3?6:2));break;
                    case "B+":case "FB+":r.Insert("pB~",303,Options(token.Length==3?6:2));break;
                    case "A-":r.Remove("pA0");break;
                    case "B-":r.Remove("pB0");break;
                    case "FA-":r.Insert("pA0",305,Options(6));break;
                    case "FB-":r.Insert("pB0",306,Options(6));break;
                    case "A~":case "F~":r.Insert("pA",307,Options(token[0]=='F'?6:2));break;
                    case "AB+":case "ABF":r.Insert<int>(new Dictionary<string,int>{{"pA~",308},{"pB~",309}},Options(token=="ABF"?6:2));break;
                    case "AB-":r.Remove(new[]{"pA0","pB0"});break;
                    case "erase":r.Remove(initial.Keys.ToList());break;
                    case "cut":r.Remove(new[]{"p","pz","pA","pB"});break;
                    default:throw new InvalidDataException(token);
                }
            }
            while(scan.MoveNext())result.Add(scan.Current);
            Console.WriteLine($"live {(ascending?1:0)} {width} {init} [{op}] {Pairs(result)}");
        }
    }
    public static void Run(string[] args)
    {
        if(args.Length>=2 && args[1]=="live"){
            Live(args.Length>2?args[2]:null);
            if(args.Length==2)Mutable();
        }else if(args.Length==1) {
            using var db = new DBreezeEngine(MemoryIsolation.Configuration());
            Clr(db.Resources);
        } else {
            using var db=new DBreezeEngine(args[2]);
            if(args[1]=="clr") Clr(db.Resources);
            else Files(db.Resources,args[1]);
        }
    }
}
