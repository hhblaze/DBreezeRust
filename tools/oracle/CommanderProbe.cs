using System.Reflection;
using System.Text.Json.Serialization;
using DBreeze.Utils;
using System.Runtime.ExceptionServices;
using DBreeze.Storage.RemoteInstance;

static class CommanderProbe
{
    // RemoteInstanceCommander in the DLL has the public members but does
    // not declare IRemoteInstanceCommander. Forward to the actual DLL
    // implementation by exact signature. No local protocol implementation.
    public class Bridge : DispatchProxy
    {
        object instance;
        public static IRemoteInstanceCommander New(IRemoteInstanceCommunicator transport) {
            var type=typeof(IRemoteInstanceCommander).Assembly.GetType(
                "DBreeze.Storage.RemoteInstance.RemoteInstanceCommander",true);
            var view=Create<IRemoteInstanceCommander,Bridge>();
            ((Bridge)view).instance=Activator.CreateInstance(type,transport);
            return view;
        }
        protected override object Invoke(MethodInfo method,object[] args){
            var parameters=method.GetParameters().Select(p=>p.ParameterType).ToArray();
            var target=instance.GetType().GetMethod(method.Name,parameters);
            if(target==null || target.ReturnType!=method.ReturnType)throw new MissingMethodException(method.Name);
            try{return target.Invoke(instance,args);}
            catch(TargetInvocationException ex) when (ex.InnerException!=null){
                ExceptionDispatchInfo.Capture(ex.InnerException).Throw();
                throw;
            }
        }
    }

    sealed class Trace(IRemoteInstanceCommunicator peer) : IRemoteInstanceCommunicator {
        public byte[] Send(byte[] packet){
            var response=peer.Send(packet);
            Console.WriteLine($"wire {Convert.ToHexString(packet)} {Convert.ToHexString(response)}");
            return response;
        }
    }

    static void Dump(string state, IRemoteInstanceCommander c){
        Console.WriteLine($"{state} {c.DataFileLength} {c.RollbackFileLength} {c.RollbackHelperFileLength} "+
            $"{c.DataFilePosition} {c.RollbackFilePosition} {c.RollbackHelperFilePosition}");
    }

    public static void Run(string path){
        Directory.CreateDirectory(path);
        using var handler=new RemoteTablesHandler(Path.GetFullPath(path));
        var transport=new Trace(new LocalRemote(handler));
        var a=Bridge.New(transport);
        var b=Bridge.New(transport);
        const string name=@"черновик\список.v1";
        a.OpenRemoteTable(name);
        a.DataFilePosition=2;
        a.RollbackFilePosition=3;
        a.RollbackHelperFilePosition=4;
        a.OpenRemoteTable(name);
        try {a.OpenRemoteTable("other");throw new InvalidDataException("two names");}
        catch(InvalidOperationException) {}
        byte[] source=[0,255,1,2,3,4,0];
        a.DataFileWrite(source,1,4,false);
        a.RollbackFileWrite(source,2,3,false);
        a.RollbackHelperFileWrite(source,3,2,true);
        a.DataFileFlush();
        a.RollbackFileFlush();
        Dump("written",a);
        b.OpenRemoteTable(name);
        Dump("shared",b);
        var buffer=Enumerable.Repeat((byte)0xab,11).ToArray();
        void Read(int count)=>Console.WriteLine($"read {count} {Convert.ToHexString(buffer)}");
        Read(b.DataFileRead(buffer,1,9));
        Read(b.RollbackFileRead(buffer,2,7));
        Read(b.RollbackHelperFileRead(buffer,3,6));
        Read(b.DataFileRead(buffer,0,1));
        Read(b.RollbackFileRead(buffer,0,0));
        Dump("read",b);
        b.CloseRemoteTable();
        b.CloseRemoteTable();
        a.RollbackFileRecreate();
        Dump("recreated",a);
        a.CloseRemoteTable();
        a.OpenRemoteTable(name);
        Dump("reopened",a);
        a.DataFilePosition=3;
        a.DeleteRemoteTable();
        Dump("deleted",a);
        a.DeleteRemoteTable();
        a.OpenRemoteTable(name);
        Dump("empty",a);
        a.CloseRemoteTable();
    }

    sealed class Loss(RemoteTablesHandler handler,byte command) : IRemoteInstanceCommunicator {
        public int Attempts;
        public ulong First;
        public byte[] Send(byte[] packet){
            var response=handler.ParseProtocol(packet);
            if(packet[1]==command && ++Attempts==1){
                if(response[0]!=1)throw new InvalidDataException("operation was not applied");
                First=BitConverter.ToUInt64(command==1?response:packet,command==1?1:2);
                throw new IOException("lost reply");
            }
            return response;
        }
    }

    public static void LostReply(string path){
        using var handler=new RemoteTablesHandler(Path.GetFullPath(path));
        var drop=new Loss(handler,2);
        var a=Bridge.New(drop);
        var b=Bridge.New(drop);
        a.OpenRemoteTable("shared");
        b.OpenRemoteTable("shared");
        try {a.CloseRemoteTable();throw new InvalidDataException("missing close failure");}
        catch(IOException e) when (e.Message=="lost reply"){}
        b.DataFileFlush();
        a.CloseRemoteTable();
#if DBREEZE_144
        b.DataFileFlush();
        if (drop.Attempts != 1) throw new InvalidDataException("repeated close");
        b.CloseRemoteTable();
        Console.WriteLine("PASS " + ReferenceIdentity.Baseline + " lost close preserves the other owner");
#else
        try {b.DataFileFlush();throw new InvalidDataException("review the repeated close");}
        catch(InvalidOperationException ex) when (ex.Message.Contains("DataFileFlush") && drop.Attempts==2){}
        Console.WriteLine("KNOWN FAILURE .NET repeated close releases another owner");
#endif

        drop=new Loss(handler,1);
        a=Bridge.New(drop);
        try {a.OpenRemoteTable("lost");throw new InvalidDataException("missing open failure");}
        catch(IOException e) when(e.Message=="lost reply"){}
#if DBREEZE_144
        try {a.OpenRemoteTable("lost");throw new InvalidDataException("repeated open");}
        catch(InvalidOperationException) when(drop.Attempts==1){}
#else
        a.OpenRemoteTable("lost");
#endif
        a.CloseRemoteTable();
        byte[] Send(byte cmd)=>handler.ParseProtocol(new byte[]{1,cmd}.Concat(BitConverter.GetBytes(drop.First)).ToArray());
        if(Send(10)[0]!=1 || Send(2)[0]!=1 || Send(10)[0]!=255)
            throw new InvalidDataException("review the outstanding owner after a lost open reply");
        Console.WriteLine("KNOWN LIMIT .NET lost open leaves an outstanding reference");
    }

    public sealed class PropertyNames {
        [JsonPropertyName("Σ")] public int Sigma{get;set;}
        [JsonPropertyName("µ")] public int Micro{get;set;}
        [JsonPropertyName("K")] public int Kelvin{get;set;}
        [JsonPropertyName("Å")] public int Angstrom{get;set;}
        [JsonPropertyName("Ёж")] public int Name{get;set;}
        [JsonPropertyName("𐐀")] public int Deseret{get;set;}
        [JsonPropertyName("ß")] public int Sharp{get;set;}
        [JsonPropertyName("I")] public int Latin{get;set;}
        [JsonPropertyName("S")] public int S{get;set;}
    }
    // Assign one scalar to each OrdinalIgnoreCase equivalence class.
    // Prefer the invariant lowercase spelling so Rust can reuse TextCasing.
    public static void Ordinal(){
        var cmp=StringComparer.OrdinalIgnoreCase;
        var seen=new Dictionary<string,int>(1112064,cmp);
        ulong hash=14695981039346656037;
        for(int i=0;i<=0x10ffff;i++){
            if(!System.Text.Rune.IsValid(i))continue;
            string s=char.ConvertFromUtf32(i), lower=s.ToLowerInvariant();
            int inv=char.ConvertToUtf32(lower,0);
            if(!seen.TryGetValue(s,out int key)){
                key=cmp.Equals(s,lower)?inv:i;
                seen.Add(s,key);
            }
            if(!cmp.Equals(s,char.ConvertFromUtf32(key)))throw new InvalidDataException("ordinal key mismatch");
            if(key!=inv)Console.WriteLine($"{i:X} {key:X}");
            hash=unchecked((hash^(uint)key)*1099511628211);
        }
        foreach(string json in new[]{
            """{"ς":1,"Μ":2,"k":3,"å":4,"ёЖ":5,"𐐨":6,"ß":7,"i":8,"s":9}""",
            """{"σ":1,"μ":2,"K":3,"Å":4,"ёЖ":5,"𐐀":6,"ẞ":7,"ı":8,"ſ":9}""",
            """{"Σ":1,"µ":2,"K":3,"Å":4,"Ёж":5,"𐐀":6,"SS":7,"İ":8,"S":9}"""
        }){
            var v=JsonSerializator.DeserializeMJSON<PropertyNames>(json);
            var map=JsonSerializator.DeserializeMJSON<Dictionary<string,int>>(json);
            if(map.Count!=9 || map.Keys.Any(k=>!json.Contains(k,StringComparison.Ordinal)))
                throw new InvalidDataException("dictionary keys must be preserved");
            Console.WriteLine($"json {json} {v.Sigma}{v.Micro}{v.Kelvin}{v.Angstrom}{v.Name}{v.Deseret}{v.Sharp}{v.Latin}{v.S}");
        }
        Console.WriteLine($"classes {seen.Count} hash {hash:X16}");
    }
}
