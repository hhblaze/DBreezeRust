using System.Diagnostics;
using System.Text;
using DBreeze;
using DBreeze.Storage.RemoteInstance;

internal sealed class LocalRemote(RemoteTablesHandler handler) : IRemoteInstanceCommunicator {
    public byte[] Send(byte[] request)=>handler.ParseProtocol(request);
}

internal sealed class RemoteProbe : IRemoteInstanceCommunicator, IDisposable {
    readonly RemoteTablesHandler reference;
    readonly Process process;
    readonly BinaryWriter input;
    readonly BinaryReader output;
    readonly object gate=new();
    int commands;
    int requests;

    RemoteProbe(string folder,string[] server){
        reference=new RemoteTablesHandler(Path.Combine(folder,"reference"));
        var start=new ProcessStartInfo(server[0]){
            UseShellExecute=false,CreateNoWindow=true,
            RedirectStandardInput=true,RedirectStandardOutput=true
        };
        foreach(string arg in server.Skip(1))start.ArgumentList.Add(arg);
        start.ArgumentList.Add(folder+"/rust");
        process=Process.Start(start)??throw new Exception("Remote handler start failed");
        input=new BinaryWriter(process.StandardInput.BaseStream);
        output=new BinaryReader(process.StandardOutput.BaseStream);
    }
    public byte[] Send(byte[] request){
        lock(gate){
            var expected=reference.ParseProtocol(request);
            input.Write(request.Length);
            input.Write(request);
            input.Flush();
            int len=output.ReadInt32();
            if(len<1||len>64*1024*1024+1)throw new Exception("Remote response length");
            var actual=output.ReadBytes(len);
            if(actual.Length!=len || !expected.AsSpan().SequenceEqual(actual))
                throw new Exception($"Remote difference after {requests} packets, command {request[1]}, lengths {expected.Length}/{actual.Length}");
            if(actual[0]==1)commands|=1<<request[1];
            requests++;
            return actual;
        }
    }
    public void Dispose(){
        reference.Dispose();
        if(!process.HasExited){
            input.Write(0);
            input.Flush();
        }
        input.Dispose();
        output.Dispose();
        if(!process.WaitForExit(30000)){
            process.Kill(true);
            throw new Exception("Remote handler did not exit");
        }
        int code=process.ExitCode;
        process.Dispose();
        if(code!=0)throw new Exception($"Remote handler exit {code}");
    }

    void Protocol(){
        byte[] Call(byte code,params byte[][] fields){
            var response=Send(new byte[]{1,code}.Concat(fields.SelectMany(b=>b)).ToArray());
            if(response[0]!=1)throw new Exception($"Command {code} failed");
            return response[1..];
        }
        byte[] Open(string name){
            byte[] data=Encoding.UTF8.GetBytes(name);
            return Call(1,BitConverter.GetBytes(data.Length),data);
        }
        string name="wire/слова.01";
        byte[] first=Open(name),id=first[..8];
        if(!first.SequenceEqual(Open(name)))throw new Exception("Open count");
        byte[] zz=BitConverter.GetBytes(0L);
        for(byte i=0;i<3;i++){
            Call((byte)(4+i),id,BitConverter.GetBytes(5L),new byte[]{0,0xCC,i,0xDD});
            Call((byte)(4+i),id,zz,new byte[]{1,0xFF,0x00});
            Call((byte)(4+i),id,BitConverter.GetBytes(8L),new byte[]{1});
            foreach(long offset in new long[]{0,2,7,8,9})
                foreach(int n in new[]{0,1,17})
                    Call((byte)(7+i),id,BitConverter.GetBytes(offset),BitConverter.GetBytes(n));
        }
        Call(10,id);Call(11,id);
        Call(2,id);
        Call(12,id);
        if(Call(8,id,zz,BitConverter.GetBytes(32)).Length!=0)throw new Exception("Reset rollback");
        Call(2,id);
        byte[] reopened=Open(name);
        if(reopened[..8].SequenceEqual(id))throw new Exception("Stale id");
        Open(name);
        Call(3,reopened[..8]);
        var empty=Open(name);
        if(empty[8..].Any(b=>b!=0))throw new Exception("Delete failed");
        Call(2,empty[..8]);
        if(commands!=0x1ffe)throw new Exception("Missing RemoteInstance command");
        if(typeof(DBreezeEngine).Assembly.GetName().Version!.Minor>=144){
            var data=Encoding.UTF8.GetBytes("recover/таблица");
            var size=BitConverter.GetBytes(data.Length);
            byte[] Named(byte cmd)=>Send(new byte[]{1,cmd}.Concat(size).Concat(data).ToArray());
            if(!Call(13).SequenceEqual(new byte[]{13}) || BitConverter.ToInt64(Call(13,size,data))!=-1
                || !Named(14).SequenceEqual(new byte[]{255}))throw new Exception("Missing recovery participant");
            var key=Call(1,size,data)[..8];
            Call(4,key,zz,new byte[64]); // flush flag followed by a short root
            if(BitConverter.ToInt64(Call(13,size,data))!=63 || !Named(14).SequenceEqual(new byte[]{255}))
                throw new Exception("Short recovery participant");
            Call(4,key,BitConverter.GetBytes(63L),new byte[]{1,0});
            if(!Call(14,size,data)[..8].SequenceEqual(key))throw new Exception("Shared recovery participant");
            Call(2,key);Call(2,key);
            if(BitConverter.ToInt64(Call(13,size,data))!=64)throw new Exception("Closed recovery participant");
            Call(2,Call(14,size,data)[..8]);
            if(commands!=0x7ffe)throw new Exception("Missing recovery command");
        }
    }

    void Exercise(){
        DBreezeRemoteEngine Create()=>new(new DBreezeConfiguration{
            Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=this,
            DBreezeDataFolderName="tenant/db"
        });
        int before=requests;
        using(var db=Create()){
            if(requests!=before)throw new Exception("Unexpected eager initialization");
            using var tx=db.GetTransaction();
            tx.SynchronizeTables("users","слова");
            tx.Insert("users",1,"Alice");
            tx.Insert("users",-2,"☃");
            tx.Insert("users",int.MaxValue,"max");
            tx.Insert("users",int.MinValue,"min");
            foreach(var k in new[]{"a","ab","abc","b","я"})tx.Insert("слова",k,k);
            tx.Insert("слова","empty",Array.Empty<byte>());
            tx.Insert<string,byte[]>("слова","null",null);
            tx.Insert("слова","block",tx.InsertDataBlockWithFixedAddress("слова",null,"hello"));
            tx.Commit();
            tx.Insert("users",1,"rolled back");
            tx.Rollback();
        }
        using(var db=Create()){
            if(!db.Scheme.IfUserTableExists("users"))throw new Exception("Remote scheme");
            using var tx=db.GetTransaction();
            tx.SynchronizeTables("users","слова");
            if(tx.Select<int,string>("users",1).Value!="Alice")throw new Exception("Remote rollback");
            tx.Insert("users",1,"Боб");
            tx.Insert("users",int.MaxValue,"MAX");
            tx.RemoveKey("users",-2);
            tx.Insert("users",256,"☃");
            tx.InsertDataBlockWithFixedAddress("слова",tx.Select<string,byte[]>("слова","block").Value,"updated");
            tx.Commit();
        }
        using(var db=Create())
        using(var tx=db.GetTransaction(eTransactionTablesLockTypes.SHARED,new[]{"users"})){
            if(tx.Count("users")!=4||tx.Select<int,string>("users",1).Value!="Боб")throw new Exception("Remote reopen");
        }
    }
    public static void Run(string root,string[] server){
        if(Directory.Exists(root))throw new Exception("Expected a fresh remote probe directory");
        using(var probe=new RemoteProbe(root,server)){
            probe.Protocol();
            probe.Exercise();
            Console.WriteLine($"PASS .NET client, {System.Numerics.BitOperations.PopCount((uint)probe.commands)} commands, {probe.requests} equal remote replies");
        }
        string a=Path.Combine(root,"reference"),b=Path.Combine(root,"rust");
        static string[] Names(string p)=>Directory.GetFiles(p,"*",SearchOption.AllDirectories)
            .Select(f=>Path.GetRelativePath(p,f)).Order(StringComparer.Ordinal).ToArray();
        string[] names=Names(a);
        if(names.Length<15||!names.SequenceEqual(Names(b)))throw new Exception("Remote file set");
        foreach(string name in names){
            if(!File.ReadAllBytes(Path.Combine(a,name)).SequenceEqual(File.ReadAllBytes(Path.Combine(b,name))))
                throw new Exception($"Remote file mismatch {name}");
        }
        Console.WriteLine($"PASS {names.Length} equal remote files");
    }
}
