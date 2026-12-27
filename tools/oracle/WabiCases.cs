using DBreeze.TextSearch;
using Crypto = DBreeze.TextSearch.WabiStreamCrypto;
using Info = DBreeze.TextSearch.WabiStreamCrypto.AesKeyInfo;

static class WabiCases {
    static string Try(Func<string> run){
        try{return run();}catch(Exception e){return e.GetType().Name;}
    }
    static string Units(string value)=>value==null?"null":string.Join("",value.Select(ch=>((int)ch).ToString("X4")));
    static string Bytes(byte[] data)=>data==null?"null":Convert.ToHexString(data);
    static byte[] Pattern(int length)=>length<0?null:Enumerable.Range(0,length).Select(i=>(byte)(i*151+19)).ToArray();
    static void Parameters(){
        var values=new string[]{null,"","0","ab","X0",new string('F',30),new string('a',32),new string('c',48),new string('d',64),
            " \t","\uD800C","\uFF11\uFF11",new string('F',34)};
        var info=new Info();
        Console.WriteLine($"blank [{Units(info.Key)}] [{Units(info.IV)}]");
        foreach(var key in values)foreach(var iv in values){
            info.Key=key;
            info.IV=iv;
            var result=Try(()=>Bytes(new Crypto(info.Key,info.IV).TextEncrypt("constant")));
            Console.WriteLine($"hex [{Units(info.Key)}] [{Units(info.IV)}] [{result}]");
        }
        foreach(int n in new[]{-1,0,1,15,16,17,23,24,25,31,32,33,64}){
            foreach(int m in new[]{-1,0,1,15,16,17,24,32}){
                byte[] key=Pattern(n);
                byte[] iv=Pattern(m);
                var result=Try(()=>{
                    var cipher=new Crypto(key,iv);
                    Array.Clear(key);
                    Array.Clear(iv);
                    return Bytes(cipher.TextEncrypt("constant"));
                });
                Console.WriteLine($"raw {n} {m} [{result}]");
            }
        }
        var a=Crypto.GenerateKey();
        var b=Crypto.GenerateKey();
        if(a.Key==b.Key||a.IV==b.IV)throw new Exception("Repeated generated material");
        foreach(var item in new[]{a,b}){
            var c=new Crypto(item.Key,item.IV);
            if(c.TextDecrypt(c.TextEncrypt("check"))!="check")throw new Exception("Round trip");
            Console.WriteLine($"random {item.Key.Length} {item.IV.Length} {item.Key==item.Key.ToUpperInvariant()} {item.IV==item.IV.ToUpperInvariant()}");
        }
    }
    static IEnumerable<string> Samples(){
        yield return null;
        yield return "";
        yield return "\u0000";
        yield return "a\uD800b";
        yield return "\uDC00\uD800";
        yield return "z\uD83D\uDE00\uDC00\uD800";
        yield return "\t\u00a0\u3000\u0085";
        yield return "0f";
        yield return "0";
        yield return "GhF7";
        yield return "abcdE1";
        yield return "Жéß𐐷😀";
        foreach(int length in new[]{15,16,17,31,32,33,127,128,129})yield return new string('a',length);
        for(int i=0;i<=65535;i++)yield return new string((char)i,1);
    }
    public static void Run(){
        Parameters();
        var c=new Crypto(Pattern(32),Enumerable.Repeat((byte)255,16).ToArray());
        ITextStreamCrypto service=c;
        foreach(string value in Samples()){
            string a=Try(()=>Bytes(c.TextEncrypt(value)));
            if(a!=Try(()=>Bytes(service.TextEncrypt(value))))throw new Exception("encryption");
            string b=Try(()=>Units(c.Helper_TextEncryptor_HEX(value)));
            string d=Try(()=>Units(c.Helper_TextEncryptor_HEX(value,false)));
            Console.WriteLine($"encode [{Units(value)}] [{a}] [{b}] [{d}]");
        }
        for(int i=-1;i<=128;i++){
            byte[] data=Pattern(i);
            var original=Bytes(data);
            string plain=Units(service.TextDecrypt(data));
            if(plain!=Units(c.TextDecrypt(data))||Bytes(data)!=original)throw new Exception("decryption");
            Console.WriteLine($"decode {i} [{plain}]");
        }
        for(int i=0;i<=255;i++){
            byte[] data=new byte[]{(byte)i};
            Console.WriteLine($"octet {i} [{Units(service.TextDecrypt(data))}]");
        }
    }
}
