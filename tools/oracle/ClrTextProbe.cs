using DBreeze;
using DBreeze.DataTypes;
using System.Text;
using System.Buffers.Binary;

// Preserve null, empty and unpaired units through the public wrappers.
// Compare with typed conversions after the dictionary is initialized.
static class ClrTextProbe {
    public static void Run() {
        using var engine=new DBreezeEngine(MemoryIsolation.Configuration());
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var body=new MemoryStream();
        int count=0;
        void Length(int n){
            count++;
            Span<byte> pair=stackalloc byte[2];
            BinaryPrimitives.WriteInt16LittleEndian(pair,checked((short)n));
            body.Write(pair);
        }
        void Text(string s){
            if(s==null){Length(-1);return;}
            Length(2*s.Length);
            foreach(char c in s){body.WriteByte((byte)c);body.WriteByte((byte)(c>>8));}
        }
        void Bytes(byte[] data){
            if(data==null){Length(-1);return;}
            Length(data.Length);
            body.Write(data);
        }
        void Flush(string name){
            output.Write(Encoding.ASCII.GetBytes($"{name}\t{count}\t{body.Length}\n"));
            body.WriteTo(output);
            body.SetLength(0);
            count=0;
        }
        static void Check(bool valid){
            if(!valid)throw new InvalidDataException("CLR text conversion mismatch");
        }
        static bool Equal(byte[] a,byte[] b)=>a==null?b==null:b!=null && a.AsSpan().SequenceEqual(b);
        void Wrapper<T>(Func<string,T> make,Func<string,T> cast,Func<byte[],T> decode,
            Func<T,string> get,Action<T,string> set,Func<T,byte[]> encode) where T:class {
            string tag=typeof(T).Name;
            T mutable=make("previous");
            void Observe(T value){
                var text=get(value);
                byte[] data=encode(value);
                Check(value.ToString()==text);
                Check(Equal(DataTypesConvertor.ConvertKey(value),data));
                Check(Equal(DataTypesConvertor.ConvertValue(value),data));
                var back=DataTypesConvertor.ConvertBack<T>(data);
                Check((back==null)==(data==null));
                Text(text);
                Bytes(data);
                Text(back==null?null:get(back));
            }
            void FromBytes(byte[] b){
                var value=decode(b);
                var back=DataTypesConvertor.ConvertBack<T>(b);
                Check(b==null?back==null:get(back)==get(value));
                Observe(value);
            }
            void FromString(string s){
                var value=make(s);
                var implicitValue=cast(s);
                set(mutable,s);
                Check(get(value)==s && get(implicitValue)==s && get(mutable)==s);
                Check(s==implicitValue.ToString() && s==mutable.ToString());
                Check(Equal(encode(value),encode(implicitValue)) && Equal(encode(value),encode(mutable)));
                Observe(value);
            }
            Check(DataTypesConvertor.ConvertKey<T>(null)==null);
            Check(DataTypesConvertor.ConvertValue<T>(null)==null);
            FromBytes(null);FromBytes([]);
            for(int i=0;i<256;i++)FromBytes([(byte)i]);
            for(int i=0;i<65536;i++)FromBytes([(byte)i,(byte)(i>>8)]);
            byte[] edge={0,65,127,128,159,160,191,192,194,216,220,223,224,237,239,240,244,245,255};
            foreach(byte a in edge)foreach(byte b in edge)foreach(byte c in edge){
                FromBytes([a,b,c]);
                FromBytes([a,b,c,220]);
            }
            Flush(tag+"Bytes");
            FromString(null);FromString("");
            for(int i=0;i<65536;i++)FromString(new string((char)i,1));
            char[] chars={'\0','A','Ж','\u0080','\u07ff','\u0800','\ud800','\udbff','\udc00','\udfff','\ufffd','\uffff'};
            foreach(char a in chars)foreach(char b in chars)foreach(char c in chars)
                FromString(new string(new[]{a,b,c}));
            Flush(tag+"Text");
        }
        Wrapper<DbAscii>(s=>new DbAscii(s),s=>s,b=>new DbAscii(b),v=>v.Get,(v,s)=>v.Get=s,v=>v.GetBytes());
        Wrapper<DbUTF8>(s=>new DbUTF8(s),s=>s,b=>new DbUTF8(b),v=>v.Get,(v,s)=>v.Get=s,v=>v.GetBytes());
        Wrapper<DbUnicode>(s=>new DbUnicode(s),s=>s,b=>new DbUnicode(b),v=>v.Get,(v,s)=>v.Get=s,v=>v.GetBytes());
        Bytes(DataTypesConvertor.ConvertValue<char?>(null));
        for(int i=0;i<65536;i++){
            char unit=(char)i;
            Bytes(DataTypesConvertor.ConvertKey(unit));
            Bytes(DataTypesConvertor.ConvertValue(unit));
            Bytes(DataTypesConvertor.ConvertValue<char?>(unit));
            var text=new string(unit,1);
            Bytes(DataTypesConvertor.ConvertKey(text));
            Bytes(DataTypesConvertor.ConvertValue(text));
            byte[] raw={(byte)i,(byte)(i>>8)};
            Text(DataTypesConvertor.ConvertBack<char>(raw).ToString());
            Text(DataTypesConvertor.ConvertBack<char?>([1,..raw])?.ToString());
            Text(DataTypesConvertor.ConvertBack<char>([..raw,0,220]).ToString());
        }
        Flush("Char");
    }
}
