using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Utils;
using DBreeze.Exceptions;
using C=DBreeze.DataTypes.DataTypesConvertor;

static class NullKeyProbe
{
    static readonly string[] Old={"","x","foo","other"};
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Null key expectation failed");
    }
    static string Hex(byte[] value)=>value==null?"null":Convert.ToHexString(value);
    internal static string RejectNull(Action operation){
        try { operation(); }
        catch(DBreezeException e) {
            Check(e.Message==DBreezeException.Throw(DBreezeException.eDBreezeExceptions.KEY_CANT_BE_NULL).Message);
            return e.Message;
        }
        throw new InvalidDataException("Null rename key accepted");
    }
    static string Outcome(Func<byte[]> operation){
        try{return Hex(operation());}
        catch(DBreezeException e){return e.Message;}
    }

    static void ConvertKeys(){
        void Scalar<T>(T value) where T:struct {
            Check(C.ConvertKey<T?>(null)==null);
            Check(C.ConvertValue<T?>(null)==null);
            string key=Outcome(()=>C.ConvertKey<T?>(value));
            Check(key==$"Unsupported data type \"{typeof(T?)}\"!");
            string data=Outcome(()=>C.ConvertValue<T?>(value));
            var boxed=BytesProcessing.ToBytes(new object[]{(T?)value});
            Console.WriteLine($"field {key} {data} {Hex(boxed)}");
        }
        Scalar(sbyte.MinValue);Scalar(byte.MaxValue);Scalar(short.MinValue);Scalar(ushort.MaxValue);
        Scalar(int.MinValue);Scalar(uint.MaxValue);Scalar(long.MinValue);Scalar(ulong.MaxValue);
        Scalar(1.25f);Scalar(-3.75);Scalar(false);Scalar('A');Scalar(new DateTime(123));
        Scalar(-1.25m);Scalar(Guid.Empty);
        Check(C.ConvertBack<Guid?>(null)==null);
        try{_ = C.ConvertBack<Guid?>(new byte[16]);throw new InvalidDataException("Expected Guid? rejection");}
        catch(DBreezeException e) when (e.Message.Contains("System.Guid")){}
    }

    static void Create(DBreezeEngine db){
        using var tx=db.GetTransaction();
        tx.SynchronizeTables("t0","t1","t2","t3","main","other");
        for(int i=0;i<4;i++){
            string table="t"+i;
            tx.Insert(table,"",15);
            tx.Insert(table,"x",16);
            tx.Insert(table,"foo",17);
            tx.Insert(table,"foo.other",18);
        }
        tx.Insert("main","",21);
        tx.Insert("main","draft",22);
        tx.InsertTable("main","nested",0).Insert("",23);
        tx.Insert("other",1,24);
        tx.Commit();
    }

    static void Trials(DBreezeEngine db){
        using var tx=db.GetTransaction();
        tx.SynchronizeTables("main","other");
        void Miss<T>(T key){
            Check(!tx.Select<T,int>("main",key).Exists);
            tx.RemoveKey<T>("main",key,out var removed,out var data);
            Check(!removed&&data==null&&tx.Select<string,int>("main","").Value==21);
            var nested=tx.InsertTable("main","nested",0);
            Check(!nested.Select<T,int>(key).Exists);
            nested.RemoveKey<T>(key);
            Check(nested.Select<string,int>("").Value==23);
        }
        Miss<int?>(null); Miss<Guid?>(null); Miss<byte[]>(null); Miss<string>(null);
        Miss(new DbUTF8((string)null)); Miss(new DbUnicode((string)null)); Miss(new DbAscii((string)null));
        Check(!tx.Select<int?,int>("absent",1).Exists);
        RejectNull(()=>tx.ChangeKey<string>("main",null,"other",out _,out _));
        tx.Rollback();
        for(int n=0;n<6;n++){
            tx.Insert("main","draft",30);
            tx.Insert("other",1,31);
            string status;
            try{
                switch(n){
                    case 0:tx.Insert<string,int>("main",null,1);break;
                    case 1:tx.InsertPart<string,int>("main",null,1,0);break;
                    case 2:tx.Insert<string,int>("main",null,1,out var _,out var _,true);break;
                    case 3:tx.Insert<int?,int>("main",1,1);break;
                    case 4:tx.InsertTable("main","nested",0).Insert<string,int>(null,123);break;
                    default:tx.InsertTable("main","nested",0).InsertPart<string,int>(null,123,0);break;
                }
                throw new InvalidDataException("Expected null key error");
            }catch(Exception e) when (e is ArgumentNullException or NullReferenceException or DBreezeException){
                status=e is DBreezeException?e.Message:e.GetType().Name;
            }
            int draft=tx.Select<string,int>("main","draft").Value;
            int side=tx.Select<int,int>("other",1).Value;
            Console.WriteLine($"draft {n} {status} {draft} {side}");
            tx.Rollback();
        }
    }

    static void Edit(DBreezeEngine db){
        using var tx=db.GetTransaction();
        tx.SynchronizeTables("t0","t1","t2","t3");
        for(int i=0;i<4;i++){
            string status=RejectNull(()=>tx.ChangeKey<string>("t"+i,Old[i],null,out _,out _));
            Console.WriteLine($"change {i} {status}");
        }
        tx.Commit();
    }
    static void Read(DBreezeEngine db){
        using var tx=db.GetTransaction();
        for(int i=0;i<4;i++){
            string table="t"+i;
            var rows=tx.SelectForward<byte[],int>(table).Select(row=>$"{Hex(row.Key)}={row.Value}");
            Console.WriteLine($"rows {i} {tx.Count(table)} {string.Join(",",rows)}");
        }
        Check(tx.Select<string,int>("main","").Value==21&&tx.Select<string,int>("main","draft").Value==22);
        Check(tx.SelectTable("main","nested",0).Select<string,int>("").Value==23);
        Check(tx.Select<int,int>("other",1).Value==24);
    }
    public static void Run(string mode,string path){
        using var db=mode=="memory"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
        if(mode is "create" or "memory")Create(db);
        if(mode=="memory"){ConvertKeys();Read(db);}
        if(mode is "edit" or "memory"){Trials(db);Edit(db);}
        Read(db);
    }
}
