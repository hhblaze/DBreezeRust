using B=DBreeze.Utils.BytesProcessing;
using S=DBreeze.Utils.StringProcessing;
using System.Text;
using System.Buffers.Binary;

// String results are observed as unmodified CLR code units. Converting
// through UTF-8 would silently replace the very inputs being tested.
static class TextFields
{
    static readonly byte[][] Buffers={
        null, Array.Empty<byte>(), new byte[]{0},new byte[]{255},
        new byte[]{0,0},new byte[]{255,255},new byte[]{0,1,65},
        new byte[]{1,2,3,99,100,127,128,255},"λ🚀"u8.ToArray(),
        new byte[]{0,216,1},new byte[]{0,216,0,220},new byte[]{255,254,0}
    };
    static readonly string[] Text={null,"","a","aa","?","A中🚀B","ф","🚀","\uD800","\uDC00",
        "a\uD800?","a\0b","\uD800\uD800\uDC00","\uDC00\uD800","\uFFFD","a.b$[a]?","a🚀a"};
    public static void Run()
    {
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var block=new MemoryStream();
        int count=0;
        void Length(short n){
            count++;
            Span<byte> pair=stackalloc byte[2];
            BinaryPrimitives.WriteInt16LittleEndian(pair,n);
            block.Write(pair);
        }
        void String(string text){
            if(text==null){Length(-1);return;}
            Length(checked((short)(text.Length*2)));
            foreach(char unit in text){
                block.WriteByte((byte)unit);
                block.WriteByte((byte)(unit>>8));
            }
        }
        void Bytes(byte[] data){
            if(data==null){Length(-1);return;}
            Length(checked((short)data.Length));
            block.Write(data);
        }
        void Call(Action f){
            try{f();}
            catch(NullReferenceException){Length(-2);}
            catch(ArgumentNullException){Length(-3);}
            catch(FormatException){Length(-4);}
            catch(Exception e) when(e.GetType()==typeof(Exception)&&e.Message=="Fixed Size must be minimum 1"){Length(-5);}
            catch(Exception e) when(e.GetType()==typeof(Exception)&&e.Message=="Fixed Size must be minimum 4 for UTF-8 text"){Length(-6);}
        }
        void Group(string name){
            output.Write(Encoding.ASCII.GetBytes($"{name}\t{count}\t{block.Length}\n"));
            block.WriteTo(output);
            block.SetLength(0);
            count=0;
        }
        void Encode(string s){
            Call(()=>Bytes(S.To_AsciiBytes(s)));
            Call(()=>Bytes(S.To_UTF8Bytes(s)));
            Call(()=>Bytes(S.To_UnicodeBytes(s)));
            Call(()=>String(S.ReverseString(s)));
        }
        foreach(string s in Text)Encode(s);
        for(int i=0;i<65536;i++)Encode(new string((char)i,1));
        foreach(char a in new[]{'\0','a','\uD7FF','\uD800','\uDBFF','\uDC00','\uDFFF','\uE000','\uFFFF'})
            for(int j=0;j<65536;j+=17)Encode(new string(new[]{a,(char)j}));
        Group("encode");

        void Decode(byte[] b){
            String(B.ToAsciiString(b));
            String(B.ToUTF8String(b));
            String(B.ToUnicodeString(b));
            String(S.Ascii_GetString(b));
            String(S.UTF8_GetString(b));
            String(S.Unicode_GetString(b));
        }
        foreach(byte[] b in Buffers)Decode(b);
        for(int i=0;i<256;i++)Decode(new[]{(byte)i});
        for(int i=0;i<65536;i++)Decode(new[]{(byte)i,(byte)(i>>8)});
        byte[] boundary={0,65,127,128,143,144,159,160,191,192,193,194,223,224,237,239,240,244,245,255};
        foreach(byte a in boundary)foreach(byte b in boundary)foreach(byte c in boundary){
            Decode(new[]{a,b,c});
            foreach(byte d in boundary)Decode(new[]{a,b,c,d});
        }
        Group("decode");

        void Format(byte[] b){
            String(B.ToBytesString(b));
            String(B.ToHexFromByteArray(b));
            Call(()=>String(B.ToBase64String(b)));
        }
        foreach(byte[] b in Buffers)Format(b);
        for(int i=0;i<256;i++){
            String(B.ToHex((byte)i));
            Format(new[]{(byte)i});
        }
        for(int i=0;i<65536;i++)Format(new[]{(byte)i,(byte)(i>>8)});
        for(int i=0;i<65536;i+=17)
            Format(new[]{(byte)i,(byte)(i>>8),(byte)~i});
        Group("format");

        foreach(string sep in Text.Concat(new[]{" "," - ","\t \u00A0","\uFEFF","\u2000\u2001!","\u0085-"}))
            foreach(byte[] b in Buffers){
                String(B.ToBytesString(b,sep));
                String(B.ToBytesStringDec(b,sep));
            }
        for(int i=0;i<65536;i++){
            byte[] data={(byte)i,(byte)(i>>8)};
            string sep=new string((char)i,1);
            String(B.ToBytesString(data,sep));
            String(B.ToBytesStringDec(data,sep));
        }
        Group("separator");
        foreach(string s in Text.Concat(new[]{"00","FF","010203","0aFf","aAa","0102 0","FZ","0x99","-\n"}))
            Call(()=>Bytes(B.ToByteArrayFromHex(s)));
        for(int i=0;i<128;i++)for(int j=0;j<128;j++)
            Call(()=>Bytes(B.ToByteArrayFromHex(new string(new[]{(char)i,(char)j}))));
        Group("parse");

        foreach(string text in Text)foreach(bool ascii in new[]{false,true}){
            foreach(short width in new short[]{short.MinValue,-1,0,1,2,3,4,5,6,7,8,11,15,32})
                Call(()=>Bytes(B.To_FixedSizeColumn(text,width,ascii)));
        }
        for(int i=0;i<65536;i++){
            var text=new string(new[]{'a','b','c',(char)i,'!'});
            Bytes(B.To_FixedSizeColumn(text,4,false));
            Bytes(B.To_FixedSizeColumn(text,5,false));
            Bytes(B.To_FixedSizeColumn(text,4,true));
        }
        Group("column");
        foreach(byte[] data in Buffers)
            foreach(bool ascii in new[]{false,true})
                Call(()=>String(B.From_FixedSizeColumn(data,ascii)));
        for(int i=0;i<65536;i++){
            var data=new byte[]{(byte)(i>>8),(byte)i,65,0,240,159,154,128,255};
            String(B.From_FixedSizeColumn(data,false));
            String(B.From_FixedSizeColumn(data,true));
        }
        Group("read");

        var rules=new Dictionary<string,string>[]{
            null,new(),new(){{"","!"}},new(){{"a","aab"},{"aa","A"},{"🚀","z"},{"","?"}},
            new(){{"\uD800","$1"},{"\uDC00","y"},{"\uD83D","x"},{"\uDE80","z"}},
            new(){{"🚀","b"},{"\uD83D","c"},{"?","?"},{"a","a"}},
            new(){{"?","aa"},{"a","?"},{"aa","a"},{"",""}},
            new(){{".","$&"},{"[a]","\\"},{"a",null},{"b","\uD800"},{"","."}},
        };
        foreach(var dictionary in rules){
            foreach(var text in Text)String(S.ReplaceMultiple(text,dictionary));
            var alphabet=new[]{'a','b','\uD83D','\uDE80','?','.'};
            for(int i=0;i<1296;i++){
                var value=new char[4];
                for(int j=0,k=i;j<4;j++,k/=6)value[j]=alphabet[k%6];
                String(S.ReplaceMultiple(new string(value),dictionary));
            }
        }
        Group("replace");
    }
}
