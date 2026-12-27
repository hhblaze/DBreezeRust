using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Exceptions;
using System.Buffers.Binary;
using System.Text;
using C=DBreeze.DataTypes.DataTypesConvertor;

static class ConvertBackProbe {
    // Observe the returned value itself, without sending it back through
    // the lossy key codec. All targets for this comparison are little-endian.
    internal static byte[] Raw(object v)=>v switch {
        null=>null,
        sbyte n=>[(byte)n],byte n=>[n],
        short n=>BitConverter.GetBytes(n),ushort n=>BitConverter.GetBytes(n),
        int n=>BitConverter.GetBytes(n),uint n=>BitConverter.GetBytes(n),
        long n=>BitConverter.GetBytes(n),ulong n=>BitConverter.GetBytes(n),
        float n=>BitConverter.GetBytes(n),double n=>BitConverter.GetBytes(n),
        char n=>BitConverter.GetBytes(n),bool n=>BitConverter.GetBytes(n),
        decimal n=>decimal.GetBits(n).SelectMany(BitConverter.GetBytes).ToArray(),
        DateTime n=>BitConverter.GetBytes(n.Ticks), Guid n=>n.ToByteArray(),
        byte[] n=>n,string n=>Encoding.Unicode.GetBytes(n),
        DbAscii n=>Raw(n.Get), DbUTF8 n=>Raw(n.Get),DbUnicode n=>Raw(n.Get),
        _=>throw new NotSupportedException()
    };
    public static void Run(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var body=new MemoryStream();
        int count=0;
        var seen=new HashSet<Type>();
        void Length(short n){
            count++;
            Span<byte> pair=stackalloc byte[2];
            BinaryPrimitives.WriteInt16LittleEndian(pair,n);
            body.Write(pair);
        }
        void Block<T>(string label,Type marker){
            if(marker!=typeof(T)||!seen.Add(marker))throw new InvalidDataException(label);
            void Read(byte[] data){
                byte[] result;
                try {result=Raw(C.ConvertBack<T>(data));}
                catch(IndexOutOfRangeException){Length(-2);return;}
                catch(ArgumentOutOfRangeException){Length(-3);return;}
                catch(ArgumentException ex) when(ex.GetType()==typeof(ArgumentException)){Length(-4);return;}
                catch(OverflowException){Length(-5);return;}
                catch(DBreezeException) when(marker==typeof(object)){Length(-6);return;}
                if(result==null){Length(-1);return;}
                Length(checked((short)result.Length));
                body.Write(result);
            }
            Read(null);
            Read([]);
            for(int len=1;len<=20;len++){
                var field=new byte[len];
                for(int first=0;first<256;first++){
                    for(int i=0;i<len;i++)field[i]=(byte)(first+173*i);
                    Read(field);
                    Array.Fill(field,(byte)first);
                    Read(field);
                }
            }
            Read([0,216,0,220]);
            Read([1,0,216,0,220]);
            Read([0xC0,0x80,0xF0,0x9F,0x90]);
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{body.Length}\n"));
            body.WriteTo(output);
            body.SetLength(0);
            count=0;
        }
        Block<sbyte>("TYPE_SBYTE",C.TYPE_SBYTE);
        Block<sbyte?>("TYPE_SBYTE_NULL",C.TYPE_SBYTE_NULL);
        Block<byte>("TYPE_BYTE",C.TYPE_BYTE);
        Block<byte?>("TYPE_BYTE_NULL",C.TYPE_BYTE_NULL);
        Block<short>("TYPE_SHORT",C.TYPE_SHORT);
        Block<short?>("TYPE_SHORT_NULL",C.TYPE_SHORT_NULL);
        Block<ushort>("TYPE_USHORT",C.TYPE_USHORT);
        Block<ushort?>("TYPE_USHORT_NULL",C.TYPE_USHORT_NULL);
        Block<int>("TYPE_INT",C.TYPE_INT);
        Block<int?>("TYPE_INT_NULL",C.TYPE_INT_NULL);
        Block<uint>("TYPE_UINT",C.TYPE_UINT);
        Block<uint?>("TYPE_UINT_NULL",C.TYPE_UINT_NULL);
        Block<long>("TYPE_LONG",C.TYPE_LONG);
        Block<long?>("TYPE_LONG_NULL",C.TYPE_LONG_NULL);
        Block<ulong>("TYPE_ULONG",C.TYPE_ULONG);
        Block<ulong?>("TYPE_ULONG_NULL",C.TYPE_ULONG_NULL);
        Block<bool>("TYPE_BOOL",C.TYPE_BOOL);
        Block<bool?>("TYPE_BOOL_NULL",C.TYPE_BOOL_NULL);
        Block<char>("TYPE_CHAR",C.TYPE_CHAR);
        Block<char?>("TYPE_CHAR_NULL",C.TYPE_CHAR_NULL);
        Block<DateTime>("TYPE_DATETIME",C.TYPE_DATETIME);
        Block<DateTime?>("TYPE_DATETIME_NULL",C.TYPE_DATETIME_NULL);
        Block<decimal>("TYPE_DECIMAL",C.TYPE_DECIMAL);
        Block<decimal?>("TYPE_DECIMAL_NULL",C.TYPE_DECIMAL_NULL);
        Block<float>("TYPE_FLOAT",C.TYPE_FLOAT);
        Block<float?>("TYPE_FLOAT_NULL",C.TYPE_FLOAT_NULL);
        Block<double>("TYPE_DOUBLE",C.TYPE_DOUBLE);
        Block<double?>("TYPE_DOUBLE_NULL",C.TYPE_DOUBLE_NULL);
        Block<Guid>("TYPE_GUID",C.TYPE_GUID);
        Block<string>("TYPE_STRING",C.TYPE_STRING);
        Block<byte[]>("TYPE_BYTE_ARRAY",C.TYPE_BYTE_ARRAY);
        Block<DbAscii>("TYPE_DB_ASCII",C.TYPE_DB_ASCII);
        Block<DbUnicode>("TYPE_DB_UNICODE",C.TYPE_DB_UNICODE);
        Block<DbUTF8>("TYPE_DB_UTF8",C.TYPE_DB_UTF8);
        Block<object>("TYPE_OBJECT",C.TYPE_OBJECT);
    }
    static string Observe(Func<object> read){
        byte[] raw;
        try{raw=Raw(read());}
        catch(IndexOutOfRangeException){return "-2";}
        catch(ArgumentOutOfRangeException){return "-3";}
        catch(ArgumentException ex) when(ex.GetType()==typeof(ArgumentException)){return "-4";}
        catch(OverflowException){return "-5";}
        catch(DBreezeException){return "-6";}
        return raw is null?"-1":Convert.ToHexString(raw);
    }
    public static void Disk(string op,string path){
        using var e=new DBreezeEngine(path);
        using var tx=e.GetTransaction();
        byte[][] data=[null,[],[0],[1],[2],[255],[0x80,0,0,23],[0x81,0,0,0,7],
            [0,216,0,220],[0,216],[0xF0,0x9F,0x90],[0xff,0xff,0xff,0xff,0xff,0xff,0xff,0xff],
            new byte[9],new byte[15],new byte[16],Enumerable.Range(1,17).Select(i=>(byte)i).ToArray()];
        if(op=="create"||op=="edit"){
            tx.SynchronizeTables("data","parent","single","double","ascii");
            using(var t=tx.InsertTable("parent",10,0)){
                for(int id=1;id<=data.Length;id++){
                    if(op=="edit"&&id%3==0){
                        tx.RemoveKey<int>("data",id);
                        t.RemoveKey<int>(id);
                        continue;
                    }
                    var bytes=data[op=="edit"?data.Length-id:id-1];
                    tx.Insert<int,byte[]>("data",id,bytes);
                    t.Insert<int,byte[]>(id,bytes);
                }
            }
            tx.Insert("single",1.0000001f,5);
            tx.Insert("double",double.MaxValue,6);
            tx.Insert("ascii",new DbAscii("東京"),7);
            tx.Commit();
        }else if(op!="read")throw new ArgumentException(op);
        void Row<K,V>(string name,Row<K,V> row){
            var value=Observe(()=>row.Value);
            if(value!=Observe(()=>row.Value))throw new InvalidDataException("repeated value");
            Console.WriteLine($"{name} {(row.Exists?1:0)} {Observe(()=>row.Key)} {value}");
        }
        foreach(bool lazy in new[]{true,false}){
            tx.ValuesLazyLoadingIsOn=lazy;
            using var nested=tx.SelectTable("parent",10,0);
            nested.ValuesLazyLoadingIsOn=lazy;
            void Probe<T>(string label){
                for(int id=1;id<=data.Length+1;id++){
                    Row(label,tx.Select<int,T>("data",id));
                    Row(label,nested.Select<int,T>(id));
                }
            }
            Probe<sbyte>("TYPE_SBYTE");
            Probe<sbyte?>("TYPE_SBYTE_NULL");
            Probe<byte>("TYPE_BYTE");
            Probe<byte?>("TYPE_BYTE_NULL");
            Probe<short>("TYPE_SHORT");
            Probe<short?>("TYPE_SHORT_NULL");
            Probe<ushort>("TYPE_USHORT");
            Probe<ushort?>("TYPE_USHORT_NULL");
            Probe<int>("TYPE_INT");
            Probe<int?>("TYPE_INT_NULL");
            Probe<uint>("TYPE_UINT");
            Probe<uint?>("TYPE_UINT_NULL");
            Probe<long>("TYPE_LONG");
            Probe<long?>("TYPE_LONG_NULL");
            Probe<ulong>("TYPE_ULONG");
            Probe<ulong?>("TYPE_ULONG_NULL");
            Probe<bool>("TYPE_BOOL");
            Probe<bool?>("TYPE_BOOL_NULL");
            Probe<char>("TYPE_CHAR");
            Probe<char?>("TYPE_CHAR_NULL");
            Probe<DateTime>("TYPE_DATETIME");
            Probe<DateTime?>("TYPE_DATETIME_NULL");
            Probe<decimal>("TYPE_DECIMAL");
            Probe<decimal?>("TYPE_DECIMAL_NULL");
            Probe<float>("TYPE_FLOAT");
            Probe<float?>("TYPE_FLOAT_NULL");
            Probe<double>("TYPE_DOUBLE");
            Probe<double?>("TYPE_DOUBLE_NULL");
            Probe<Guid>("TYPE_GUID");
            Probe<string>("TYPE_STRING");
            Probe<byte[]>("TYPE_BYTE_ARRAY");
            Probe<DbAscii>("TYPE_DB_ASCII");
            Probe<DbUnicode>("TYPE_DB_UNICODE");
            Probe<DbUTF8>("TYPE_DB_UTF8");
            Probe<object>("TYPE_OBJECT");
            Row("single",tx.Select<float,int>("single",1.0000001f));
            Row("double",tx.Select<double,int>("double",double.MaxValue));
            Row("ascii",tx.Select<DbAscii,int>("ascii",new DbAscii("東京")));
            Row("absent",tx.Select<string,string>("data","absent"));
        }
    }
}
