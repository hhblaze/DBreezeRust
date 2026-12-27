using DBreeze.Utils;
using Format = DBreeze.Utils.Biser.JsonSettings.JsonStringStyle;
using Mode = DBreeze.Utils.Compression.eCompressionMethod;

static class BiserProbe
{
    sealed class Message : Biser.IJSEncoder, Biser.IEncoder
    {
        public Biser.Encoder BiserJSEncoder(Biser.Encoder existingEncoder = null)
            => new Biser.Encoder(existingEncoder).JSAdd(42L).JSAdd("hi");
        public Biser.Encoder BiserEncoder(Biser.Encoder existingEncoder = null)
            => new Biser.Encoder(existingEncoder).Add(42L).Add("hi");
    }
    static void Check(bool success, string label)
    {
        if (!success) throw new InvalidDataException(label);
    }

    static void CheckSmallFields(Func<string,byte[],byte[]> sample)
    {
        void Domain<T>(string name, int count, Func<int,T> value,
            Action<Biser.Encoder,T> writeBinary, Func<Biser.Decoder,T> readBinary, Func<Biser.Decoder,T?> readOptional,
            Action<Biser.JsonEncoder,T> writeNamed, Func<Biser.JsonEncoder,T,List<Action>> writeList,
            Func<Biser.JsonDecoder,T> readJson, Func<Biser.JsonDecoder,T?> readJsonOptional) where T:struct,IEquatable<T>
        {
            var binary=new Biser.Encoder();
            using var frames=new MemoryStream();
            using var writer=new BinaryWriter(frames);
            for(int i=0;i<count;++i){
                T x=value(i);
                writeBinary(binary,x);
                var e=new Biser.JsonEncoder();
                writeNamed(e,x);
                e.Add("items",writeList(e,x));
                var json=System.Text.Encoding.UTF8.GetBytes(e.GetJSON());
                writer.Write(json.Length);
                writer.Write(json);
            }
            writer.Flush();
            binary.Add(4321);
            var d=new Biser.Decoder(sample($"small-{name}.bin",binary.Encode()));
            using var input=new BinaryReader(new MemoryStream(sample($"small-{name}-json.bin",frames.ToArray())));
            for(int i=0;i<count;++i){
                T x=value(i);
                T actual=readBinary(d);
                Check(actual.Equals(x) &&
                    actual.Equals(readOptional(d)) && !readOptional(d).HasValue,"small binary");
                var json=new Biser.JsonDecoder(System.Text.Encoding.UTF8.GetString(input.ReadBytes(input.ReadInt32())));
                int prop=0;
                foreach(string key in json.GetDictionary<string>()){
                    switch(prop++){
                        case 0: Check(key=="a" && x.Equals(readJson(json)),"small named"); break;
                        case 1: Check(key=="b" && x.Equals(readJsonOptional(json)),"small nullable"); break;
                        case 2:
                            int item=0;
                            foreach(var _ in json.GetList()){
                                Check(item++ switch {
                                    0=>x.Equals(readJson(json)),
                                    1=>x.Equals(readJsonOptional(json)),
                                    2=>!readJsonOptional(json).HasValue,
                                    _=>false
                                },"small list item");
                            }
                            Check(key=="items" && item==3,"small list");
                            break;
                        default: throw new InvalidDataException(key);
                    }
                }
                Check(prop==3,"small properties");
            }
            Check(d.GetInt()==4321 && input.BaseStream.Position==input.BaseStream.Length,"small tail");
        }
        Domain<bool>("bool",2,x=>x!=0,
            (e,x)=>e.Add(x).Add((bool?)x).Add((bool?)null),d=>d.GetBool(),d=>d.GetBool_NULL(),
            (e,x)=>e.Add("a",x).Add("b",(bool?)x).Add("omit",(bool?)null),
            (e,x)=>new(){()=>e.Add(x),()=>e.Add((bool?)x),()=>e.Add((bool?)null)},d=>d.GetBool(),d=>d.GetBool_NULL());
        Domain<sbyte>("i8",256,x=>(sbyte)x,
            (e,x)=>e.Add(x).Add((sbyte?)x).Add((sbyte?)null),d=>d.GetSByte(),d=>d.GetSByte_NULL(),
            (e,x)=>e.Add("a",x).Add("b",(sbyte?)x).Add("omit",(sbyte?)null),
            (e,x)=>new(){()=>e.Add(x),()=>e.Add((sbyte?)x),()=>e.Add((sbyte?)null)},d=>d.GetSByte(),d=>d.GetSByte_NULL());
        Domain<byte>("u8",256,x=>(byte)x,
            (e,x)=>e.Add(x).Add((byte?)x).Add((byte?)null),d=>d.GetByte(),d=>d.GetByte_NULL(),
            (e,x)=>e.Add("a",x).Add("b",(byte?)x).Add("omit",(byte?)null),
            (e,x)=>new(){()=>e.Add(x),()=>e.Add((byte?)x),()=>e.Add((byte?)null)},d=>d.GetByte(),d=>d.GetByte_NULL());
        Domain<short>("i16",65536,x=>(short)x,
            (e,x)=>e.Add(x).Add((short?)x).Add((short?)null),d=>d.GetShort(),d=>d.GetShort_NULL(),
            (e,x)=>e.Add("a",x).Add("b",(short?)x).Add("omit",(short?)null),
            (e,x)=>new(){()=>e.Add(x),()=>e.Add((short?)x),()=>e.Add((short?)null)},d=>d.GetShort(),d=>d.GetShort_NULL());
        Domain<ushort>("u16",65536,x=>(ushort)x,
            (e,x)=>e.Add(x).Add((ushort?)x).Add((ushort?)null),d=>d.GetUShort(),d=>d.GetUShort_NULL(),
            (e,x)=>e.Add("a",x).Add("b",(ushort?)x).Add("omit",(ushort?)null),
            (e,x)=>new(){()=>e.Add(x),()=>e.Add((ushort?)x),()=>e.Add((ushort?)null)},d=>d.GetUShort(),d=>d.GetUShort_NULL());
        Console.WriteLine("PASS .NET Biser binary and JSON over 131586 bool, byte, sbyte, short and ushort inputs");
    }

    static void CheckOctets(Func<string,byte[],byte[]> sample)
    {
        foreach(int n in new[]{0,1,127,128,129,255,16383,16384,16385,2097152}){
            byte[] data=Enumerable.Range(0,n).Select(i=>(byte)(i+11)).ToArray();
            var e=new Biser.Encoder();
            e.Add(data,x=>e.Add(x)).Add(4321).Add(data);
            var wire=sample($"octets-{n}.bin",e.Encode());
            var d=new Biser.Decoder(wire);
            int i=0;
            foreach(var item in d.GetCollection()){
                Check(i<n && item.GetByte()==data[i++],"GetByte iterator");
            }
            Check(i==n && d.GetInt()==4321 && d.GetByteArray().SequenceEqual(data),"GetByte and blob");
            if(n>16385)continue;
            var list=new List<byte>();
            d=new Biser.Decoder(wire);
            d.GetCollection(d.GetByte,list);
            Check(list.SequenceEqual(data) && d.GetInt()==4321,"GetByte list");
            d=new Biser.Decoder(wire);
            Check(!d.CheckNull(),"sbyte marker");
            var signed=new List<sbyte>();
            d.GetCollection(d.GetSByte,signed,true);
            Check(signed.SequenceEqual(data.Select(x=>(sbyte)x)) && d.GetInt()==4321,"sbyte list");

            var flags=data.Select(x=>x%3==0).ToArray();
            e=new Biser.Encoder();
            e.Add(flags,x=>e.Add(x)).Add(4321);
            var bits=sample($"bits-{n}.bin",e.Encode());
            foreach(bool js in new[]{true,false}){
                d=new Biser.Decoder(bits);
                var result=new List<bool>();
                d.GetCollection(js?d.JSGetBool:d.GetBool,result);
                Check(result.SequenceEqual(flags) && d.GetInt()==4321,"bool list");
            }
        }
        for(int i=0;i<256;++i){
            byte b=(byte)i;
            var d=new Biser.Decoder(new byte[]{b,b,0,b,1,0});
            Check(d.GetBool()==(i==1) && d.JSGetBool()==(i==1) && d.GetBool_NULL()==(i==1) &&
                  d.GetBool_NULL()==null,"byte as bool");
            try { d.GetBool_NULL(); throw new InvalidDataException("missing nullable bool payload"); }
            catch (FormatException) { }
            Check(!d.GetBool() && d.JSGetBool() && d.GetBool_NULL()==null,"missing bool");
        }
        Console.WriteLine("PASS .NET Biser octets, shifted collection prefixes, raw byte arrays and boolean defaults");
    }

    static void CheckChars(Func<string,byte[],byte[]> sample)
    {
        const int n=1<<16;
        var units=new char[n];
        var enc=new Biser.Encoder();
        for(int i=0;i<n;++i){
            char c=units[i]=(char)i;
            enc.Add(c).Add((char?)c);
        }
        enc.Add((char?)null).Add("🐝").Add("ab");
        var bad=new byte[][]{
            new byte[]{0xff},new byte[]{0xf0,0x9f,0x90},new byte[]{0xed,0xa0,0x80},
            new byte[]{0x80,0x80,0x41},new byte[]{0xc0,0x80},new byte[]{0xe2,0x28,0xa1}
        };
        foreach(var bytes in bad)enc.Add(bytes).Add(bytes);
        enc.Add((string)null!).Add("").Add("ok");
        var d=new Biser.Decoder(sample("chars.bin",enc.Encode()));
        for(int i=0;i<n;++i){
            char expected=char.IsSurrogate((char)i)?'\ufffd':(char)i;
            Check(d.GetChar()==expected && d.GetChar_NULL()==expected,"Biser char");
        }
        Check(d.GetChar_NULL()==null && d.GetChar()=='\ud83d' && d.GetChar()=='a',"first unit");
        foreach(var bytes in bad){
            Check(d.GetChar()=='\ufffd' && d.GetString()==System.Text.Encoding.UTF8.GetString(bytes),"UTF8_GetString");
        }
        Check(d.GetString()==null && d.GetString()=="" && d.GetString()=="ok","string tail");

        var js=new Biser.Encoder();
        string all=new string(units);
        js.JSAdd(all).JSAdd("").JSAdd("a\ud800b\udfff");
        js.Add(new long[]{-1,65536,65537,-65537},x=>js.JSAdd(x));
        js.JSAdd(99L);
        var reader=new Biser.Decoder(sample("chars-js.bin",js.Encode()));
        Check(reader.JSGetString()==all && reader.JSGetString()=="" &&
            reader.JSGetString()=="a\ud800b\udfff" && reader.JSGetString()=="\uffff\0\u0001\uffff" &&
            reader.JSGetLong()==99,"JS UTF-16");

        // Length prefixes keep literal NULs and line breaks unambiguous.
        // Write raw little-endian code units. Encoding.Unicode.GetBytes()
        // would already turn an unpaired surrogate into U+FFFD.
        using var raw=new MemoryStream();
        using var unitsWriter=new BinaryWriter(raw);
        void WriteRaw(string s){
            unitsWriter.Write(s.Length);
            foreach(char c in s)unitsWriter.Write((ushort)c);
        }
        using var buffer=new MemoryStream();
        using var writer=new BinaryWriter(buffer);
        for(int i=0;i<n;++i){
            char c=(char)i;
            var frame=new Biser.JsonEncoder();
            frame.Add("a",c).Add("b",(char?)c).Add("omit",(char?)null);
            frame.Add("items",new List<Action>{
                ()=>frame.Add(c),()=>frame.Add((char?)c),()=>frame.Add((char?)null)
            });
            string json=frame.GetJSON();
            if(char.IsSurrogate(c))Check(json[6]==c,"original UTF-16 JSON char");
            WriteRaw(json);
            WriteRaw(frame.GetJSON(Format.Prettify));
            byte[] data=System.Text.Encoding.UTF8.GetBytes(json);
            writer.Write(data.Length);
            writer.Write(data);
        }
        const string mixed="�\\\"\ud801�🐝\ud822a\udc00";
        var textFrame=new Biser.JsonEncoder().Add("x",mixed);
        WriteRaw(textFrame.GetJSON());
        WriteRaw(textFrame.GetJSON(Format.Prettify));
        unitsWriter.Flush();
        using var rawInput=new BinaryReader(new MemoryStream(sample("chars-utf16.bin",raw.ToArray())));
        string ReadRaw(){
            char[] chars=new char[rawInput.ReadInt32()];
            for(int i=0;i<chars.Length;i++)chars[i]=(char)rawInput.ReadUInt16();
            return new string(chars);
        }
        writer.Flush();
        using var input=new BinaryReader(new MemoryStream(sample("chars-json.bin",buffer.ToArray())));
        for(int i=0;i<n;++i){
            var text=System.Text.Encoding.UTF8.GetString(input.ReadBytes(input.ReadInt32()));
            for(int mode=0;mode<3;mode++){
                CheckFrame(mode==0?text:ReadRaw(),mode==0 && char.IsSurrogate((char)i)?'\ufffd':(char)i);
            }
        }
        for(int mode=0;mode<2;mode++){
            var readerText=new Biser.JsonDecoder(ReadRaw());
            int count=0;
            foreach(string k in readerText.GetDictionary<string>()){
                Check(k=="x" && readerText.GetString()==mixed,"mixed UTF-16");
                ++count;
            }
            Check(count==1,"mixed property");
        }
        Check(rawInput.BaseStream.Position==rawInput.BaseStream.Length,"trailing raw chars");
        static void CheckFrame(string text,char expected){
            var json=new Biser.JsonDecoder(text);
            int k=0;
            foreach(string name in json.GetDictionary<string>()){
                switch(k++){
                    case 0: Check(name=="a" && json.GetChar()==expected,"JSON char");break;
                    case 1: Check(name=="b" && json.GetChar_NULL()==expected,"JSON nullable char");break;
                    case 2:
                        int count=0;
                        foreach(var _ in json.GetList()){
                            if(count++==0)Check(json.GetChar()==expected,"array char");
                            else Check(json.GetChar_NULL()==(count==2?expected:(char?)null),"array nullable char");
                        }
                        Check(name=="items" && count==3,"array size");
                        break;
                    default: throw new InvalidDataException(name);
                }
            }
            Check(k==3,"JSON properties");
        }
        Check(input.BaseStream.Position==input.BaseStream.Length,"trailing JSON chars");
        var extra=new Biser.JsonDecoder("{\"a\":\"🐝\",\"b\":\"xy\",\"c\":null}");
        foreach(string name in extra.GetDictionary<string>()){
            switch(name){
                case "a": Check(extra.GetChar()=='\ud83d',"JSON pair");break;
                case "b": Check(extra.GetChar_NULL()=='x',"JSON prefix");break;
                case "c": Check(extra.GetChar_NULL()==null,"JSON null");break;
                default: throw new InvalidDataException(name);
            }
        }
        Console.WriteLine("PASS .NET Biser char, nullable char and UTF-8/UTF-16 JSON over 65536 units, JS UTF-16 and UTF-8 fallback");
    }

    public static void Exchange(string action, string path)
    {
        Directory.CreateDirectory(path);
        byte[] Sample(string name, byte[] raw)
        {
            string file = Path.Combine(path, name);
            switch (action)
            {
                case "write":
                    File.WriteAllBytes(file, raw);
                    break;
                case "read":
                    var other = File.ReadAllBytes(file);
                    if (!name.EndsWith(".gz")) Check(raw.SequenceEqual(other), name);
                    return other;
                default: throw new ArgumentException(action);
            }
            return raw;
        }

        CheckSmallFields(Sample);
        CheckOctets(Sample);
        CheckChars(Sample);
        var guid = new Guid("00112233-4455-6677-8899-aabbccddeeff");
        var date = new DateTime(638500000000000000, DateTimeKind.Utc);
        var enc = new Biser.Encoder();
        enc.Add(long.MinValue).Add(ulong.MaxValue).Add(int.MinValue).Add(uint.MaxValue)
            .Add(short.MinValue).Add(ushort.MaxValue).Add((sbyte)-128).Add((byte)255)
            .Add(true).Add(false).Add('Я').Add(-12.5f).Add(1e-125).Add(-123.450m)
            .Add(decimal.MaxValue).Add(date).Add(guid)
            .Add((Guid?)guid).Add((Guid?)null).Add((int?)null).Add((int?)-1)
            .Add((char?)'€').Add((decimal?)null).Add((DateTime?)date)
            .Add((string)null!).Add("").Add("東京😀").Add((byte[])null!).Add(Array.Empty<byte>())
            .Add(new byte[]{1,2,255});
        enc.Add(Enumerable.Range(-100, 200), i => enc.Add(i));
        enc.Add(Array.Empty<int>(), i => enc.Add(i));
        enc.Add((int[])null!, i => enc.Add(i));
        enc.JSAdd(-12345L).JSAdd(date).JSAdd(-0.25).JSAdd(true).JSAdd("😀Я").JSAdd(new byte[]{0,128,255});
        enc.JSAdd(-123.450m).JSAdd(decimal.MaxValue).JSAdd(new Message()).JSAdd((Biser.IJSEncoder)null!);
        enc.Add(new Message()).Add((Biser.IEncoder)null!);
        var dec = new Biser.Decoder(Sample("stream", enc.Encode()));
        var integers = (dec.GetLong(),dec.GetULong(),dec.GetInt(),dec.GetUInt(),dec.GetShort(),dec.GetUShort(),dec.GetSByte(),dec.GetByte());
        Check(integers==(long.MinValue,ulong.MaxValue,int.MinValue,uint.MaxValue,short.MinValue,ushort.MaxValue,(sbyte)-128,(byte)255), $"integers {integers}");
        Check(dec.GetBool() && !dec.GetBool() && dec.GetChar()=='Я' && dec.GetFloat()==-12.5f &&
              dec.GetDouble()==1e-125 && dec.GetDecimal()==-123.450m && dec.GetDecimal()==decimal.MaxValue &&
              dec.GetDateTime()==date && dec.GetGuid()==guid, "values");
        Check(dec.GetGuid_NULL()==guid && dec.GetGuid_NULL()==null && dec.GetInt_NULL()==null &&
              dec.GetInt_NULL()==-1 && dec.GetChar_NULL()=='€' && dec.GetDecimal_NULL()==null &&
              dec.GetDateTime_NULL()==date, "nullable");
        Check(dec.GetString()==null && dec.GetString()=="" && dec.GetString()=="東京😀" &&
              dec.GetByteArray()==null && dec.GetByteArray().Length==0 &&
              dec.GetByteArray().SequenceEqual(new byte[]{1,2,255}), "blobs");
        List<int> sequence = new();
        dec.GetCollection(dec.GetInt, sequence);
        Check(sequence.SequenceEqual(Enumerable.Range(-100,200)), "long list");
        sequence.Clear();
        dec.GetCollection(dec.GetInt, sequence);
        Check(sequence.Count==0 && dec.CheckNull(), "empty and null");
        Check(dec.JSGetLong()==-12345 && dec.JSGetDate()==date && dec.JSGetDouble()==-0.25 &&
              dec.JSGetBool() && dec.JSGetString()=="😀Я" &&
              dec.JSGetByteArray().SequenceEqual(new byte[]{0,128,255}), "JS");

        Check(dec.JSGetDouble()==(double)(-123.450m) && dec.JSGetDouble()==(double)decimal.MaxValue,"JS decimal");
        Check(!dec.CheckNull() && dec.JSGetLong()==42 && dec.JSGetString()=="hi" && dec.CheckNull(),"JS object");
        Check(!dec.CheckNull() && dec.GetLong()==42 && dec.GetString()=="hi" && dec.CheckNull(),"object");
        var zero = new decimal(0,0,0,true,28);
        enc=new Biser.Encoder();
        enc.Add((bool?)null).Add((bool?)true).Add((byte?)null).Add((byte?)255)
            .Add((sbyte?)null).Add((sbyte?)-128).Add((short?)null).Add((short?)short.MinValue)
            .Add((long?)null).Add((long?)long.MinValue).Add((uint?)null).Add((uint?)uint.MaxValue)
            .Add((ulong?)null).Add((ulong?)ulong.MaxValue).Add((float?)null).Add((float?)-12.5f)
            .Add((double?)null).Add((double?)1e-125).Add(zero).Add((decimal?)zero);
        enc.JSAdd(zero).JSAdd(int.MinValue).JSAdd(uint.MaxValue).JSAdd(1.25f)
            .JSAdd(999999999999999UL);
#if DBREEZE_144
        try {enc.JSAdd(ulong.MaxValue);throw new InvalidDataException("JS ulong.MaxValue was accepted");}
        catch(Exception ex) when (ex.GetType()==typeof(Exception) && ex.Message.Contains("out of range")) {}
        enc.JSAdd(-1L);
#else
        enc.JSAdd(ulong.MaxValue);
#endif
        bool rejected=false;
        try {enc.JSAdd(1000000000000000UL);}
        catch(Exception ex) when (ex.Message.Contains("out of range")) { rejected=true; }
        Check(rejected, "JS ulong boundary");
        dec=new Biser.Decoder(Sample("scalars",enc.Encode()));
        Check(dec.GetBool_NULL()==null && dec.GetBool_NULL()==true &&
              dec.GetByte_NULL()==null && dec.GetByte_NULL()==255 &&
              dec.GetSByte_NULL()==null && dec.GetSByte_NULL()==-128 &&
              dec.GetShort_NULL()==null && dec.GetShort_NULL()==short.MinValue &&
              dec.GetLong_NULL()==null && dec.GetLong_NULL()==long.MinValue &&
              dec.GetUInt_NULL()==null && dec.GetUInt_NULL()==uint.MaxValue &&
              dec.GetULong_NULL()==null && dec.GetULong_NULL()==ulong.MaxValue &&
              dec.GetFloat_NULL()==null && dec.GetFloat_NULL()==-12.5f &&
              dec.GetDouble_NULL()==null && dec.GetDouble_NULL()==1e-125, "nullable numbers");
        Check(decimal.GetBits(dec.GetDecimal()).SequenceEqual(decimal.GetBits(zero)) &&
              decimal.GetBits(dec.GetDecimal_NULL().Value).SequenceEqual(decimal.GetBits(zero)), "decimal bits");
        Check(BitConverter.DoubleToInt64Bits(dec.JSGetDouble())==long.MinValue &&
              dec.JSGetLong()==int.MinValue && dec.JSGetLong()==uint.MaxValue &&
              dec.JSGetDouble()==1.25 && dec.JSGetLong()==999999999999999L &&
              dec.JSGetLong()==-1, "JS signed field after range check");

        enc=new Biser.Encoder();
        enc.Add(Enumerable.Range(-100,300),i=>enc.Add(i));
        enc.Add(new[]{4,1,1,9},i=>enc.Add(i));
        enc.Add(new[]{-9,3,111},i=>enc.Add(i).Add("猫"+i)).Add(123);
        dec=new Biser.Decoder(Sample("collections",enc.Encode()));
        int count=0;
        foreach(var element in dec.GetCollection())
            Check(count<300 && element.GetInt()==count++-100,"iterator");
        Check(count==300,"iterator count");
        HashSet<int> set=new();
        dec.GetCollection(dec.GetInt,set);
        Check(set.SetEquals(new[]{1,4,9}),"set");
        Dictionary<int,string> map=new();
        Check(!dec.CheckNull(),"dictionary marker");
        dec.GetCollection(dec.GetInt,dec.GetString,map,true);
        Check(map.Count==3 && map.All(kv=>kv.Value=="猫"+kv.Key) && dec.GetInt()==123,"dictionary");

        Biser.IEncoder obj=new Message();
        dec=new Biser.Decoder(Sample("object",new Biser.Encoder(obj).Encode()));
        Check(!dec.CheckNull() && dec.GetLong()==42 && dec.GetString()=="hi","constructor");
        dec=new Biser.Decoder(Sample("fields",obj.BiserEncoder().Encode()));
        Check(dec.GetLong()==42 && dec.GetString()=="hi","object fields");
        dec=new Biser.Decoder(Sample("js-fields",((Biser.IJSEncoder)obj).BiserJSEncoder().Encode()));
        Check(dec.JSGetLong()==42 && dec.JSGetString()=="hi","JS fields");

        using var buffer = new MemoryStream();
        foreach(long n in new long[]{long.MinValue, int.MinValue, -1, 0, 1, 127, 128, long.MaxValue})
        {
            foreach(int width in new[]{0,1,16,32,64,65})
                buffer.Write(BitConverter.GetBytes(Biser.EncodeZigZag(n,width)));
            var signed=Biser.GetVarintBytes(n);
            buffer.Write(signed);
            var unsigned=Biser.GetVarintBytes((ulong)n);
            buffer.Write(unsigned);
            Check(Biser.DecodeZigZag(Biser.ToTarget(signed,64))==n &&
                  Biser.ToTarget(unsigned,64)==(ulong)n,"ZigZag");
        }
        Check(Biser.ToTarget(new byte[]{255,127,99},7)==16383,"varint shift");
        try { Biser.ToTarget(new byte[]{128,1},6); throw new InvalidDataException("shift bound"); }
        catch(ArgumentOutOfRangeException) {}
        Sample("varints",buffer.ToArray());
        var payload = Enumerable.Range(0, 130).Select(i => (byte)i).ToArray();
        List<byte[]> list = new(){payload,Array.Empty<byte>(),new byte[]{0,255}};
        var result = Biser.Decode_PROTO_ListByteArray(Sample("list",Biser.Encode_PROTO_ListByteArray(list)));
        Check(result.Count==list.Count && list.Zip(result).All(p => p.First.SequenceEqual(p.Second)), "list");
        foreach (var mode in new[]{Mode.NoCompression, Mode.Gzip})
        {
            var ext = mode == Mode.Gzip ? ".gz" : "";
            Dictionary<string,List<byte[]>> blobs = new(){["empty"]=new(),["Дом"]=list};
            Dictionary<string,HashSet<uint>> sets = new(){["empty"]=new(),["猫"]=new(){0,127,128,268435455}};
            Dictionary<uint,byte[]> ints = new(){[0]=null!,[128]=payload};
            var b=Sample("blobs"+ext,blobs.Encode_DICT_PROTO_STRING_BYTEARRAYHASHSET(mode));
            var s=Sample("sets"+ext,sets.Encode_DICT_PROTO_STRING_UINTHASHSET(mode));
            var u=Sample("ints"+ext,ints.Encode_DICT_PROTO_UINT_BYTEARRAY(mode));
            Dictionary<string,List<byte[]>> rb=new();
            Dictionary<string,HashSet<uint>> rs=new();
            Dictionary<uint,byte[]> ru=new();
            b.Decode_DICT_PROTO_STRING_BYTEARRAYHASHSET(rb,mode);
            s.Decode_DICT_PROTO_STRING_UINTHASHSET(rs,mode);
            u.Decode_DICT_PROTO_UINT_BYTEARRAY(ru,mode);
            Check(rb.Count==2 && rb["empty"].Count==0 && rb["Дом"].Count==3 &&
                  rb["Дом"][0].SequenceEqual(payload) && (rb["Дом"][1]?.Length??0)==0 &&
                  rb["Дом"][2].SequenceEqual(list[2]), "blob dictionary");
            Check(rs.Count==2 && rs["empty"].Count==0 && rs["猫"].SetEquals(sets["猫"]), "set dictionary");
            Check(ru.Count==2 && ru[0]==null && ru[128].SequenceEqual(payload), "integer dictionary");
        }
        Console.WriteLine($"PASS .NET Biser {action}");
    }
}
