using DBreeze;
using DBreeze.DataTypes;

internal static class ScalarProbe {
    // Exercise the converters used by public operations, including the distinction
    // between a null record and a non-null payload with a nullable marker.
    static void CheckTypes(){
        static void Expect<T>(Type stored){
            if (stored!=typeof(T))throw new InvalidDataException($"Marker {stored} != {typeof(T)}");
        }
        static void Pair<T>(Type actual, Type nullable) where T:struct {
            Expect<T>(actual);
            Expect<T?>(nullable);
        }
        Pair<sbyte>(DataTypesConvertor.TYPE_SBYTE,DataTypesConvertor.TYPE_SBYTE_NULL);
        Pair<byte>(DataTypesConvertor.TYPE_BYTE,DataTypesConvertor.TYPE_BYTE_NULL);
        Pair<short>(DataTypesConvertor.TYPE_SHORT,DataTypesConvertor.TYPE_SHORT_NULL);
        Pair<ushort>(DataTypesConvertor.TYPE_USHORT,DataTypesConvertor.TYPE_USHORT_NULL);
        Pair<int>(DataTypesConvertor.TYPE_INT,DataTypesConvertor.TYPE_INT_NULL);
        Pair<uint>(DataTypesConvertor.TYPE_UINT,DataTypesConvertor.TYPE_UINT_NULL);
        Pair<long>(DataTypesConvertor.TYPE_LONG,DataTypesConvertor.TYPE_LONG_NULL);
        Pair<ulong>(DataTypesConvertor.TYPE_ULONG,DataTypesConvertor.TYPE_ULONG_NULL);
        Pair<bool>(DataTypesConvertor.TYPE_BOOL,DataTypesConvertor.TYPE_BOOL_NULL);
        Pair<char>(DataTypesConvertor.TYPE_CHAR,DataTypesConvertor.TYPE_CHAR_NULL);
        Pair<DateTime>(DataTypesConvertor.TYPE_DATETIME,DataTypesConvertor.TYPE_DATETIME_NULL);
        Pair<float>(DataTypesConvertor.TYPE_FLOAT,DataTypesConvertor.TYPE_FLOAT_NULL);
        Pair<double>(DataTypesConvertor.TYPE_DOUBLE,DataTypesConvertor.TYPE_DOUBLE_NULL);
        Pair<decimal>(DataTypesConvertor.TYPE_DECIMAL,DataTypesConvertor.TYPE_DECIMAL_NULL);
        Expect<Guid>(DataTypesConvertor.TYPE_GUID);
        Expect<string>(DataTypesConvertor.TYPE_STRING);
        Expect<byte[]>(DataTypesConvertor.TYPE_BYTE_ARRAY);
        Expect<DbUTF8>(DataTypesConvertor.TYPE_DB_UTF8);
        Expect<DbAscii>(DataTypesConvertor.TYPE_DB_ASCII);
        Expect<DbUnicode>(DataTypesConvertor.TYPE_DB_UNICODE);
        Expect<object>(DataTypesConvertor.TYPE_OBJECT);
    }
    internal static void Run() {
        CheckTypes();
        using var e = new DBreezeEngine(MemoryIsolation.Configuration());
        static string Hex(byte[] value) => value is null ? "null" : value.Length==0 ? "empty" : Convert.ToHexString(value);
        static void Emit<T>(string name, T value, bool key=true) {
            var bytes=DataTypesConvertor.ConvertValue(value);
            string keyBytes=key ? Hex(DataTypesConvertor.ConvertKey(value)) : "-";
            var restored=DataTypesConvertor.ConvertBack<T>(bytes);
            Console.WriteLine($"{name} {keyBytes} {Hex(bytes)} {Hex(DataTypesConvertor.ConvertValue(restored))}");
        }
        static void Numbers<T>(string name, params T[] values) where T:struct {
            for(int i=0;i<values.Length;i++){
                Emit($"{name}-{i}",values[i],typeof(T)!=typeof(bool));
                Emit<T?>($"{name}?-{i}",values[i],false);
            }
            Emit<T?>($"{name}?-null",null,false);
        }
        Numbers<sbyte>("i8",sbyte.MinValue,-1,0,1,sbyte.MaxValue);
        Numbers<byte>("u8",0,1,128,255);
        Numbers<short>("i16",short.MinValue,-1,0,1,short.MaxValue);
        Numbers<ushort>("u16",0,1,0xF123,ushort.MaxValue);
        Numbers("i32",int.MinValue,-1,0,1,int.MaxValue);
        Numbers<uint>("u32",0,1,0xFF123456,uint.MaxValue);
        Numbers<long>("i64",long.MinValue,-1,0,1,long.MaxValue);
        Numbers<ulong>("u64",0,1,0xFA123456789ABCDE,ulong.MaxValue);
        Numbers("bool",false,true);
        Numbers("char",'\0','A','Ж','水','\uffff');
        Numbers("date",DateTime.MinValue,new DateTime(638712864000000000L, DateTimeKind.Utc),DateTime.MaxValue);
        Numbers("f32",0f,1f,-1f,123.456f,1e-32f);
        Numbers("f64",0d,1d,-1d,123.456d,1e-300);
        Numbers("decimal",0m,-1m,123.450m,0.001m,decimal.MaxValue,decimal.MinValue);
        Emit("guid",new Guid("00112233-4455-6677-8899-aabbccddeeff"));
        const string text="ABC\0東京 Ж 🚀";
        Emit("string",text);
        Emit("utf8",new DbUTF8(text));
        Emit("ascii",new DbAscii(text));
        Emit("unicode",new DbUnicode(text));
        Emit("binary",new byte[]{0,128,255});
        Emit("empty",Array.Empty<byte>());
    }
}
