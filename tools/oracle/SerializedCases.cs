using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Exceptions;
using DBreeze.Utils;
using C=DBreeze.DataTypes.DataTypesConvertor;

static class SerializedCases {
    static string Bytes(byte[] data)=>data==null?"-":"+"+Convert.ToHexString(data);
    static string Wire(string s)=>Bytes(s==null?null:System.Text.Encoding.UTF8.GetBytes(s));
    static string Raw(object v)=>Bytes(ConvertBackProbe.Raw(v));
    static string Check(Func<string> read){
        try{return read();}
        catch(DBreezeException e){return "db/"+(e.InnerException is ArgumentNullException?"null":"error");}
        catch(Exception e) when (e is ArgumentException or InvalidOperationException){return e.GetType().Name;}
    }

    static void StringValue(string label,string value){
        string json=Check(()=>{
            var w=new DbMJSON<string>(value);
            DbMJSON<string> implicitValue=value;
            var text=JsonSerializator.SerializeMJSON(value);
            if(w.SerializedObject!=text || implicitValue.SerializedObject!=text)throw new InvalidDataException();
            return $"{Wire(text)} {Bytes(C.ConvertValue(w))} {Raw(w.Get)} {Raw(JsonSerializator.DeserializeMJSON<string>(text))}";
        });
        string xml=Check(()=>{
            var w=new DbXML<string>(value);
            DbXML<string> implicitValue=value;
            if(implicitValue.SerializedObject!=w.SerializedObject)throw new InvalidDataException();
            return $"{Wire(w.SerializedObject)} {Bytes(C.ConvertValue(w))} {Raw(w.Get)}";
        });
        Console.WriteLine($"json-string {label} {json}");
        Console.WriteLine($"xml-string {label} {xml}");
    }

    static void Value<T>(string label,T value){
        string json=Check(()=>{
            var w=new DbMJSON<T>(value);
            DbMJSON<T> implicitValue=value;
            string s=JsonSerializator.SerializeMJSON(value);
            if(w.SerializedObject!=s || implicitValue.SerializedObject!=s)throw new InvalidDataException();
            return $"{Wire(s)} {Bytes(C.ConvertValue(w))} {Raw(w.Get)} {Raw(JsonSerializator.DeserializeMJSON<T>(s))}";
        });
        string xml=Check(()=>{
            var w=new DbXML<T>(value);
            DbXML<T> implicitValue=value;
            if(implicitValue.SerializedObject!=w.SerializedObject)throw new InvalidDataException();
            return $"{Wire(w.SerializedObject)} {Bytes(C.ConvertValue(w))} {Raw(w.Get)}";
        });
        Console.WriteLine($"json-value {label} {json}");
        Console.WriteLine($"xml-value {label} {xml}");
    }

    static void Load<T>(string label,byte[] b){
        var j=b==null?new DbMJSON<T>():C.ConvertBack<DbMJSON<T>>(b);
        var x=b==null?new DbXML<T>():C.ConvertBack<DbXML<T>>(b);
        var json=Check(()=>Raw(j.Get));
        var xml=Check(()=>Raw(x.Get));
        var parse=Check(()=>Raw(JsonSerializator.DeserializeMJSON<T>(b==null?null:j.SerializedObject)));
        Console.WriteLine($"json-load {label} {Wire(j.SerializedObject)} {json} {parse}");
        Console.WriteLine($"xml-load {label} {Wire(x.SerializedObject)} {xml}");
    }

    public static void Run(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        for(int i=0;i<65536;i++)StringValue(i.ToString(),new string((char)i,1));
        foreach(string value in new string[]{null,"","  ","\t \n","\r\n ","a\nb","a\rb","a\r\nb","\"'<&>","Я🐝","\ud800\ud800\udc00","\udc00\ud800","\\uDFFF"}){
            StringValue("mixed",value);
        }
        foreach(var i in new[]{int.MinValue,-1,0,1,7,128,int.MaxValue}){
            Value("int",i);Value<int?>("optional",i);Value("uint",(uint)i);
            Value("long",(long)i);Value("ulong",(ulong)i);Value("bool",i!=0);
        }
        Value<int?>("optional",null);
        Value<byte[]>("bytes",null);
        for(int n=0;n<128;n++)Value("bytes",Enumerable.Range(0,n).Select(i=>(byte)(255-i)).ToArray());
        foreach(double d in new[]{double.MinValue,-1e20,-1.25,-0d,0d,double.Epsilon,1.1,1e-5,1e30,double.MaxValue,double.NaN,double.NegativeInfinity,double.PositiveInfinity}){
            Value("double",d);Value("float",(float)d);
        }
        string[] tests={""," ","\t \n","null","true","false","0","-0","1","1.5","3e2","-2147483648","2147483648","1 2","[]","{}","\"\"","\"=\"","\"AA==\"","\"A A==\"","\"\\uD800\"","\"\\uD83D\\uDC1D\"","\"Я\"","\"ab\\n\"","\"\\x00\"","\"1\"","\"1\"x","<string />","<string>élan</string>","<string>&#32;</string>","<string> <![CDATA[ ]]></string>","<string>&#xD;</string>","<string> <!--! -->a</string>","<string>1</string>","<string xml:space=\"preserve\">  </string>","<string xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:nil=\"true\" />","<int> +41 </int>","<int>-0</int>","<int/>","<int>1.5</int>","<boolean>1</boolean>","<base64Binary>AA==</base64Binary>","<base64Binary />","<x/>","<not-closed>"};
        void All(byte[] b){
            Load<int>("int",b);Load<int?>("optional",b);Load<string>("str",b);
            Load<byte[]>("bytes",b);Load<bool>("bool",b);Load<double>("double",b);
        }
        All(null);All([255]);All([34,255,34]);All([0,1]);All([0xEF,0xBB,0xBF,49]);
        foreach(string s in tests)All(System.Text.Encoding.UTF8.GetBytes(s));
        string[] tokens={""," ","  ","\t","\n","\r","\r\n","x","🌱","&#32;","&#x20;","&#9;","&#x9;","&#10;","&#xA;","&#13;","&#xD;","&#97;","&#x61;","&amp;","<![CDATA[]]>","<![CDATA[ ]]>","<![CDATA[y]]>","<!--note-->","<?p t?>","<t/>"};
        foreach(bool preserve in new[]{false,true}){
            for(int i=0;i<tokens.Length;i++)
                for(int j=0;j<tokens.Length;j++)
                    for(int k=0;k<4;k++){
                        string text=(preserve?"<string xml:space=\"preserve\">":"<string>")+tokens[i]+tokens[j]+new[]{""," ","z","<![CDATA[ ]]>"}[k]+"</string>";
                        var item=C.ConvertBack<DbXML<string>>(System.Text.Encoding.UTF8.GetBytes(text));
                        Console.WriteLine($"xml-content {(preserve?1:0)} {i} {j} {k} "+Check(()=>Raw(item.Get)));
                    }
        }
        foreach(var s in new string[]{null,"","\ud800","\"\ud800\"","\"\ud800\udc00\"","\"\udfff\""})
            Console.WriteLine("json-direct "+Check(()=>Raw(JsonSerializator.DeserializeMJSON<string>(s))));
    }
}
