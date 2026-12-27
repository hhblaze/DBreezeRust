using DBreeze;
using DBreeze.Storage.RemoteInstance;
using System.Text;

// A single .NET handler survives every injected request or reply loss.
// A zero prefix selects a test action on the private pipe. DBreeze v1
// packets are passed to ParseProtocol without changes.
static class RemoteFailureProbe {
    sealed class Channel(RemoteTablesHandler handler) : IRemoteInstanceCommunicator {
        readonly HashSet<ulong> journals=new();
        public readonly List<byte> Log=new();
        public bool Active,After,Failed,Down;
        public int Target;
        public int WritesAfterMarkerLoss;
        public byte[] Send(byte[] packet){
            if(Failed && packet[1] is 3 or 4 or 5 or 6 or 10 or 11 or 12 && (Log[Target-1]&64)!=0)
                WritesAfterMarkerLoss++;
            if(Failed && Down)throw new IOException("disconnected");
            byte cmd=packet[1];
            bool fault=false;
            if(Active && cmd is 3 or 4 or 5 or 6 or 10 or 11 or 12){
                int tag=cmd;
                if(journals.Contains(BitConverter.ToUInt64(packet,2)))tag|=128;
                if(cmd==6 && packet.AsSpan(19).SequenceEqual(new byte[]{128,0,0,0,0,0,0,0}))tag|=64;
                Log.Add((byte)tag);
                fault=Log.Count==Target;
            }
            if(fault && !After)Fail();
            var response=handler.ParseProtocol(packet);
            if(cmd==1 && response.Length==33 &&
                Encoding.UTF8.GetString(packet,6,packet.Length-6).EndsWith("_DBreezeTranJrnl",StringComparison.Ordinal))
                journals.Add(BitConverter.ToUInt64(response,1));
            if(fault){
                if(response[0]!=1)throw new InvalidDataException("rejected remote command");
                Fail();
            }
            return response;
        }
        void Fail(){Failed=true;throw new IOException("injected loss");}
    }
    static byte[] Action(RemoteTablesHandler handler,byte[] request) {
        byte action=request[1];
        var folder=Encoding.UTF8.GetString(request,4,request.Length-4);
        var channel=new Channel(handler){Target=request[2],After=(request[3]&1)!=0,Down=(request[3]&2)!=0};
        if(action==3){
            channel.Active=true;
            byte[] state;
            try {state=Execute(channel,folder,1,false);}
            catch(Exception) when(channel.Failed){return new byte[]{2}.Concat(channel.Log).ToArray();}
            if(channel.Failed)throw new InvalidDataException("recovery fault ignored");
            return state.Concat(channel.Log).ToArray();
        }
        var result=Execute(channel,folder,action,(request[3]&4)!=0);
        if(channel.WritesAfterMarkerLoss!=0)throw new InvalidDataException("write after uncertain marker "+folder);
        return result;
    }
    static byte[] Execute(Channel channel,string folder,byte action,bool single){
        using var e=new DBreezeRemoteEngine(new DBreezeConfiguration{
            Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=channel,
            DBreezeDataFolderName=folder
        });
        using var t=e.GetTransaction();
        string[] names=single?["alpha"]:["alpha","beta"];
        if(action==1){
            var state=t.Select<int,int>("alpha",1);
            if(!state.Exists || state.Value is not (100 or 101))throw new InvalidDataException("unexpected first row");
            int epoch=state.Value-100;
            foreach(string name in names){
                if((long)t.Count(name)!=2+epoch || t.Select<int,int>(name,1).Value!=100+epoch ||
                    t.Select<int,string>(name,2).Value!=(epoch==0?"до":"после") ||
                    t.Select<int,int>(name,3).Exists!=(epoch==1) ||
                    (epoch==1 && t.Select<int,int>(name,3).Value!=313))
                    throw new InvalidDataException("partial .NET recovery "+folder+" "+name);
            }
            return [(byte)epoch];
        }
        t.SynchronizeTables(names);
        foreach(string name in names){
            t.Insert(name,1,action==0?100:101);
            t.Insert(name,2,action==0?"до":"после");
            if(action==2)t.Insert(name,3,313);
        }
        channel.Active=action==2;
        bool error=false;
        try { t.Commit(); }
        catch(Exception) when (channel.Failed){error=true;}
        finally {channel.Active=false;}
        if(channel.Failed!=(channel.Target!=0))throw new InvalidDataException("fault not reached "+folder);
        return new byte[]{(byte)(error?1:0)}.Concat(channel.Log).ToArray();
    }
    public static void Run(string root) {
        using var handler=new RemoteTablesHandler(Path.GetFullPath(root));
        using var reader=new BinaryReader(Console.OpenStandardInput());
        using var writer=new BinaryWriter(Console.OpenStandardOutput());
        for(;;){
            int n=reader.ReadInt32();
            if(n==0)break;
            if(n<2 || n>2097152)throw new InvalidDataException("bad probe frame");
            byte[] request=reader.ReadBytes(n);
            if(request.Length!=n)throw new EndOfStreamException();
            byte[] response=request[0]==0?Action(handler,request):handler.ParseProtocol(request);
            writer.Write(response.Length);
            writer.Write(response);
            writer.Flush();
        }
    }
}
