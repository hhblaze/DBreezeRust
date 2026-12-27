using DBreeze;
using DBreeze.Storage.RemoteInstance;
using DBreeze.Transactions;
using System.Collections.Concurrent;

static class JournalCases {
    sealed class Participant(string name, Action finish):ITransactable{
        public string TableName{get;set;}=name;
        public void ITRCommitFinished()=>finish();
        public void SingleCommit()=>throw new InvalidOperationException();
        public void SingleRollback()=>throw new InvalidOperationException();
        public void ITRCommit()=>throw new InvalidOperationException();
        public void ITRRollBack()=>throw new InvalidOperationException();
        public void ModificationThreadId(int threadId)=>throw new InvalidOperationException();
        public void TransactionIsFinished(int threadId)=>throw new InvalidOperationException();
    }

    static string Result(Action f){
        try{f();return "ok";}
        catch(Exception ex){return ex.GetType().Name;}
    }

    public static void Overlap(){
        // Force concurrent snapshots of a single group, with no disk and no
        // live tables involved. Never hold the callback gate on both paths.
        using var db=new DBreezeEngine(MemoryIsolation.Configuration());
        using var journal=new TransactionsJournal(db);
        using var entered=new ManualResetEventSlim();
        using var resume=new ManualResetEventSlim();
        int calls=0;
        journal.AddTableForTransaction(1,new Participant("first",()=>{
            if(Interlocked.Increment(ref calls)==1){
                entered.Set();
                if(!resume.Wait(TimeSpan.FromSeconds(30)))throw new TimeoutException();
            }
        }));
        var first=Task.Run(()=>Result(()=>journal.FinishTransaction(1)));
        if(!entered.Wait(TimeSpan.FromSeconds(20)))throw new TimeoutException();
        string second;
        try{second=Result(()=>journal.FinishTransaction(1));}
        finally{resume.Set();}
        Console.WriteLine($"overlap {first.Result} {second} {calls}");
    }

    // Reproduce the effect of a second remote journal on a later
    // two-table commit in separate, disposable databases.
    public static void RemoteAfter(){
        for(int which=0;which<3;which++){
            string path="remote="+Path.Combine(MemoryIsolation.Folder,$"standalone-r{which}");
            using(var remote=new ScanStore(path)){
                using(var t=remote.Engine.GetTransaction()){}
                int events=0;
                var connected=which==0?"skipped":Result(()=>{
                    using var another=new TransactionsJournal(remote.Engine);
                    if(which==1)return;
                    var number=another.GetTransactionNumber();
                    another.AddTableForTransaction(number,new Participant("a",()=>events++));
                    another.FinishTransaction(number);
                });
                var after=Result(()=>{
                    using var t=remote.Engine.GetTransaction();
                    t.SynchronizeTables("a","b");
                    t.Insert("a",1,2);
                    t.Insert("b",1,3);
                    t.Commit();
                });
                Console.WriteLine($"open connected {which} {connected} {events} {after} {remote.Engine.DBisOperable}");
            }
            try{
                using var next=new ScanStore(path);
                using var read=next.Engine.GetTransaction();
                var a=read.Select<int,int>("a",1);
                var b=read.Select<int,int>("b",1);
                Console.WriteLine($"again {which} {a.Exists} {a.Value} {b.Exists} {b.Value}");
            }catch(Exception e){Console.WriteLine($"again {which} {e.GetType().Name}");}
        }
    }

    sealed class GuardLink : IRemoteInstanceCommunicator {
        public int Calls;
        public byte[] Send(byte[] packet){
            Interlocked.Increment(ref Calls);
            throw new InvalidOperationException("Foreign transport reached");
        }
    }

    static void Redirect(){
        foreach(int start in new[]{0,1,2})
        foreach(int deep in new[]{0,1}){
            string root=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,$"redirect-{start}-{deep}")).FullName;
            string folder=deep==0?"one":"nest/путь";
            using var server=new RemoteTablesHandler(Path.Combine(root,"original"));
            var transport=new LocalRemote(server);
            var config=new DBreezeConfiguration{
                DBreezeDataFolderName=start==2?folder:Path.Combine(root,folder),
                Storage=(DBreezeConfiguration.eStorage)start, RICommunicator=transport
            };
            using DBreezeEngine db=start==2?new DBreezeRemoteEngine(config):new DBreezeEngine(config);
            using(db.GetTransaction()){}
            foreach(int missing in new[]{0,1}){
                var guard=new GuardLink();
                var result=Result(()=>{
                    config.RICommunicator=missing==1?null:guard;
                    config.Storage=DBreezeConfiguration.eStorage.RemoteInstance;
                    using var journal=new TransactionsJournal(db);
                });
                config.RICommunicator=transport;
                using var tx=db.GetTransaction();
                tx.SynchronizeTables("a","b");
                tx.Insert("a",1,2+missing);
                tx.Insert("b",1,3+missing);
                tx.Commit();
                Console.WriteLine($"redirect {start} {deep} {missing} {result} {guard.Calls} {db.DBisOperable} {tx.Select<int,int>("a",1).Value} {tx.Select<int,int>("b",1).Value}");
            }
        }
    }

    public static void Ownership(){
        LiveConfig(true);
        LiveFailures(true);
    }

    static void LiveConfig(bool bound=false){
        foreach(int start in new[]{0,1})
        foreach(int storage in new[]{0,1,2,-1,3,int.MinValue,int.MaxValue})
        foreach(int moved in new[]{0,1}){
            string key=$"journal-config-{start}-{storage}-{moved}";
            var root=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,key)).FullName;
            var alternate=Directory.CreateDirectory(Path.Combine(root,"other")).FullName;
            var config=new DBreezeConfiguration{
                DBreezeDataFolderName=root,Storage=(DBreezeConfiguration.eStorage)start
            };
            using var db=new DBreezeEngine(config);
            if(moved==1){
                string changed=Result(()=>config.DBreezeDataFolderName=alternate);
                if(bound && (changed!="InvalidOperationException" || config.DBreezeDataFolderName!=root))
                    throw new InvalidDataException("Active journal folder changed");
                if(!bound && changed!="ok")throw new InvalidDataException(changed);
            }
            TransactionsJournal Open(){
                config.Storage=(DBreezeConfiguration.eStorage)storage;
                return new TransactionsJournal(db);
            }
            int calls=0;
            string pair="none";
            string first=Result(()=>{
                using var j=Open();
                pair=Result(()=>Open().Dispose());
                var id=j.GetTransactionNumber();
                j.AddTableForTransaction(id,new Participant("part",()=>calls++));
                j.FinishTransaction(id);
            });
            string next=Result(()=>Open().Dispose());
            if(bound && (int)config.Storage!=start)throw new InvalidDataException("Active journal storage changed");
            bool Exists(string dir)=>File.Exists(Path.Combine(dir,"_DBreezeTranJrnl"));
            Console.WriteLine($"shared {start} {storage} {moved} {first} {pair} {next} {calls} {Exists(root)} {Exists(alternate)}");
        }
    }

    // The configuration still points at the active engine transport.
    // Fail before dispatch so the server keeps its original table ID.
    sealed class LiveLink(RemoteTablesHandler server): IRemoteInstanceCommunicator {
        public int Failure;
        public int Opens;
        public string Name="";
        public byte[] Send(byte[] packet){
            if(Failure!=0 && packet[1]==1){
                Opens++;
                Name=System.Text.Encoding.UTF8.GetString(packet,6,packet.Length-6).Replace('\\','/');
                return Failure switch {
                    1=>throw new IOException("unavailable"),
                    2=>[255],
                    3=>[1],
                    _=>[]
                };
            }
            return server.ParseProtocol(packet);
        }
    }

    static void LiveFailures(bool bound=false){
        foreach(string folder in new[]{"","one","nest/путь"})
        foreach(int failure in new[]{1,2,3,4}){
            var root=Path.Combine(MemoryIsolation.Folder,"live-"+Guid.NewGuid().ToString("N"));
            using var server=new RemoteTablesHandler(root);
            var link=new LiveLink(server);
            var config=new DBreezeConfiguration{
                DBreezeDataFolderName=folder,Storage=DBreezeConfiguration.eStorage.RemoteInstance,
                RICommunicator=link
            };
            using var db=new DBreezeRemoteEngine(config);
            using(db.GetTransaction()){}
            string changed=Result(()=>config.DBreezeDataFolderName="moved");
            if(bound && (changed!="InvalidOperationException" || config.DBreezeDataFolderName!=folder))
                throw new InvalidDataException("Active remote folder changed");
            if(!bound && changed!="ok")throw new InvalidDataException(changed);
            link.Failure=failure;
            string attempt=Result(()=>new TransactionsJournal(db).Dispose());
            link.Failure=0;
            string saved=Result(()=>{
                using var t=db.GetTransaction();
                t.SynchronizeTables("a","b");
                t.Insert("a",1,2);
                t.Insert("b",1,3);
                t.Commit();
            });
            string values=Result(()=>{
                using var t=db.GetTransaction();
                if(t.Select<int,int>("a",1).Value!=2 || t.Select<int,int>("b",1).Value!=3)
                    throw new InvalidDataException("missing commit");
            });
            Console.WriteLine($"live-failure {folder.Length} {failure} {attempt} {link.Opens} {link.Name} {db.DBisOperable} {saved} {values}");
        }
    }

    // Disposing a public journal must leave the engine’s live journal usable.
    static void RemoteReset(){
        foreach(string folder in new[]{"","one","nest/путь"})
        foreach(bool seeded in new[]{false,true})
        foreach(bool pair in new[]{false,true})
        for(int which=0;which<3;which++){
            string tag=$"{folder.Length} {(seeded?1:0)} {(pair?2:1)} {which}";
            var root=Path.Combine(MemoryIsolation.Folder,"reset-"+Guid.NewGuid().ToString("N"));
            using var server=new RemoteTablesHandler(root);
            DBreezeRemoteEngine Connect()=>new DBreezeRemoteEngine(new DBreezeConfiguration{
                DBreezeDataFolderName=folder,Storage=DBreezeConfiguration.eStorage.RemoteInstance,
                RICommunicator=new LocalRemote(server)
            });
            using(var db=Connect()){
                using(var t=db.GetTransaction()){
                    if(seeded){
                        t.SynchronizeTables("a","b");
                        t.Insert("a",1,12);
                        t.Insert("b",1,13);
                        t.Commit();
                    }
                }
                int events=0;
                var opened=which==0?"skipped":Result(()=>{
                    using var journal=new TransactionsJournal(db);
                    if(which!=2)return;
                    var number=journal.GetTransactionNumber();
                    journal.AddTableForTransaction(number,new Participant("a",()=>events++));
                    journal.FinishTransaction(number);
                });
                string after;
                try{
                    using var t=db.GetTransaction();
                    if(pair)t.SynchronizeTables("a","b");
                    t.Insert("a",1,2);
                    if(pair)t.Insert("b",1,3);
                    t.Commit();
                    after="ok";
                }catch(Exception e){after=e.GetType().Name+"="+e.Message;}
                string reason=db.DBisOperable?"-":db.DBisOperableReason;
                Console.WriteLine($"remote-reset {tag} {opened} {events} {after} {db.DBisOperable} {reason}");
            }
            using var next=Connect();
            using var read=next.GetTransaction();
            var a=read.Select<int,int>("a",1);
            var b=read.Select<int,int>("b",1);
            Console.WriteLine($"remote-reopen {tag} {a.Exists} {a.Value} {b.Exists} {b.Value}");
        }
    }

    sealed class ResetLink(RemoteTablesHandler server): IRemoteInstanceCommunicator {
        public readonly List<string> Requests=new();
        public bool Active;
        public int Command, Skip, Fault;
        public byte[] Send(byte[] packet){
            int command=packet[1];
            if(!Active)return server.ParseProtocol(packet);
            Requests.Add(command switch {
                7 or 9=>$"{command}.{BitConverter.ToInt64(packet,10)}.{BitConverter.ToInt32(packet,18)}",
                4=>$"4.{BitConverter.ToInt64(packet,10)}.{packet.Length-19}.{packet[18]}",
                _=>command.ToString()
            });
            if(command!=Command || Skip--!=0)return server.ParseProtocol(packet);
            if(Fault==2)server.ParseProtocol(packet);
            if(Fault==3)return [255];
            throw new IOException("reset transport");
        }
    }

    public static void ResetFailures(){
        ResetFailures(false);
        ResetFailures(true);
    }

    static void ResetFailures(bool redirected){
        string group=redirected?"reset-redirect":"reset-error";
        foreach(var (cmd,skip) in new[]{(0,0),(1,0),(9,0),(7,0),(3,0),(1,1),(4,0),(7,1),(7,2),(2,0)})
        foreach(int fault in cmd==0?new[]{0}:new[]{1,2,3}){
            var root=Path.Combine(MemoryIsolation.Folder,"reset-errors-"+Guid.NewGuid().ToString("N"));
            using var server=new RemoteTablesHandler(root);
            var link=new ResetLink(server){Command=cmd,Skip=skip,Fault=fault};
            DBreezeRemoteEngine Connect()=>new DBreezeRemoteEngine(new DBreezeConfiguration{
                DBreezeDataFolderName="db",Storage=DBreezeConfiguration.eStorage.RemoteInstance,RICommunicator=link
            });
            void Exercise(DBreezeEngine db){
                string result;
                link.Active=true;
                try{
                    using var journal=new TransactionsJournal(db);
                    result="ok";
                }catch(InvalidOperationException e){
                    result=e.GetType().Name;
                }
                finally{link.Active=false;}
                string reason=db.DBisOperable?"-":db.DBisOperableReason;
                Console.WriteLine($"{group} {cmd} {skip} {fault} {string.Join(",",link.Requests)} {db.DBisOperable} {reason} {result}");
            }
            using(var db=Connect()){
                using(var tx=db.GetTransaction()){
                    tx.SynchronizeTables("a","b");
                    tx.Insert("a",1,12);
                    tx.Insert("b",1,13);
                    tx.Commit();
                }
                if(!redirected)Exercise(db);
            }
            if(redirected){
                // The normal constructor must reject a replacement transport.
                using var owner=new RemoteTablesHandler(root+"-owner");
                var replacement=new DBreezeConfiguration{
                    DBreezeDataFolderName="db",Storage=DBreezeConfiguration.eStorage.RemoteInstance,
                    RICommunicator=new LocalRemote(owner)
                };
                using var connected=new DBreezeRemoteEngine(replacement);
                using(connected.GetTransaction()){}
                replacement.RICommunicator=link;
                Exercise(connected);
            }
            using var next=Connect();
            using var read=next.GetTransaction();
            if(read.Select<int,int>("a",1).Value!=12 || read.Select<int,int>("b",1).Value!=13)
                throw new InvalidDataException("Lost committed values after journal reset failure");
        }
    }

    static IEnumerable<(bool FromRemote,bool ToRemote,string Seed,string Name)> Routes(){
        foreach(var (from,to) in new[]{(false,true),(true,false),(true,true)})
        foreach(string seed in new[]{"all","order-reverse","partial","order-end","empty"})
            yield return (from,to,seed,$"route-{(from?1:0)}{(to?1:0)}-{seed}");
    }

    static void CopyFiles(string source,string target){
        Directory.CreateDirectory(target);
        foreach(var file in Directory.GetFiles(source))
            File.Copy(file,Path.Combine(target,Path.GetFileName(file)));
    }

    // A changed storage or transport must leave every remote decision untouched.
    static void RoutedRecovery(string source){
        foreach(var (from,to,seed,name) in Routes()){
            string root=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,Guid.NewGuid().ToString("N"))).FullName;
            Environment.CurrentDirectory=root;
            string local=Path.Combine(root,"test");
            string a=Path.Combine(root,"a"), b=Path.Combine(root,"b");
            string original=from?Path.Combine(a,"test"):local;
            string target=to?Path.Combine(b,"test"):local;
            CopyFiles(Path.Combine(source,"empty"),original);
            CopyFiles(Path.Combine(source,seed),target);
            string state;
            var link=new GuardLink();
            using(var owner=new RemoteTablesHandler(a)){
                var config=new DBreezeConfiguration{
                    DBreezeDataFolderName="test",
                    Storage=from?DBreezeConfiguration.eStorage.RemoteInstance:DBreezeConfiguration.eStorage.DISK,
                    RICommunicator=new LocalRemote(owner)
                };
                using DBreezeEngine db=from?new DBreezeRemoteEngine(config):new DBreezeEngine(config);
                using(db.GetTransaction()){}
                state=Result(()=>{
                    config.Storage=to?DBreezeConfiguration.eStorage.RemoteInstance:DBreezeConfiguration.eStorage.DISK;
                    config.RICommunicator=link;
                    using var journal=new TransactionsJournal(db);
                });
                state+=$" {db.DBisOperable} {link.Calls}";
            }
            var expected=Path.Combine(source,seed);
            if(Directory.GetFiles(expected).Length!=Directory.GetFiles(target).Length ||
               Directory.GetFiles(expected).Any(f=>!File.ReadAllBytes(f).SequenceEqual(File.ReadAllBytes(Path.Combine(target,Path.GetFileName(f))))))
                throw new InvalidDataException($"Changed foreign journal files in {name}");
            Console.WriteLine($"route {name} {state} {ReadPair(original)}");
        }
    }
    static string ReadPair(string folder){
        using var next=new DBreezeEngine(folder);
        using var tx=next.GetTransaction();
        return string.Join(",",JournalProbe.Names.Select(n=>{
            var row=tx.Select<byte,byte>(n,11);
            return row.Exists?row.Value.ToString():"missing";
        }));
    }

    public static void CheckRecovered(string folder){
        foreach(var path in Directory.GetDirectories(folder).Order(StringComparer.Ordinal))
            Console.WriteLine($"{Path.GetFileName(path)} {ReadPair(path)}");
    }

    public static void Recover(string source){
        var saved=Environment.CurrentDirectory;
        try{
            string folder=Path.Combine(source,"net");
            foreach(string path in Directory.GetDirectories(folder).Order(StringComparer.Ordinal)){
                string name=Path.GetFileName(path);
                using var server=new RemoteTablesHandler(folder);
                var config=new DBreezeConfiguration{
                    DBreezeDataFolderName=name, Storage=DBreezeConfiguration.eStorage.RemoteInstance,
                    RICommunicator=new LocalRemote(server)
                };
                var state=Result(()=>{
                    using DBreezeEngine engine=name.StartsWith("r-",StringComparison.Ordinal)
                        ?new DBreezeRemoteEngine(config):new DBreezeEngine(path);
                    using var tx=engine.GetTransaction();
                });
                Console.WriteLine($"{name} {state}");
            }
            RoutedRecovery(source);
        }finally{Environment.CurrentDirectory=saved;}
    }


    // Register the second number inside the first callback. There is a
    // registration but no second on-disk marker at the first size check.
    public static void Compact(){
        const int limit=10*1024*1024;
        var saved=Environment.CurrentDirectory;
        try{
            foreach(bool remote in new[]{false,true})
            foreach(bool queued in new[]{false,true}){
                string root=Directory.CreateDirectory(Path.Combine(MemoryIsolation.Folder,"compact-"+Guid.NewGuid().ToString("N"))).FullName;
                Environment.CurrentDirectory=root;
                Directory.CreateDirectory("test");
                var serverRoot=Path.Combine(root,"server");
                using var server=new RemoteTablesHandler(serverRoot);
                var config=new DBreezeConfiguration{
                    DBreezeDataFolderName="test",Storage=remote?DBreezeConfiguration.eStorage.RemoteInstance:DBreezeConfiguration.eStorage.DISK,
                    RICommunicator=new LocalRemote(server)
                };
                using DBreezeEngine db=remote?new DBreezeRemoteEngine(config):new DBreezeEngine(config);
                using(db.GetTransaction()){}
                if(!remote){
                    string status=Result(()=>new TransactionsJournal(db).Dispose());
                    Console.WriteLine($"compact {remote} {queued} {status} {db.DBisOperable}");
                    continue;
                }
                using var journal=new TransactionsJournal(db);
                var path=Path.Combine(remote?serverRoot:root,"test","_DBreezeTranJrnl");
                string Size(){
                    long bytes=new FileInfo(path).Length;
                    return bytes>limit?"large":bytes==64?"root":"small";
                }
                int calls=0;
                string inside="";
                journal.AddTableForTransaction(1,new Participant(new string('x',limit),()=>{
                    calls++;
                    inside=Size();
                    if(queued)journal.AddTableForTransaction(2,new Participant("next",()=>calls++));
                }));
                journal.FinishTransaction(1);
                string first=Size();
                journal.FinishTransaction(2);
                string last=Size();
                journal.AddTableForTransaction(3,new Participant("after",()=>calls++));
                journal.FinishTransaction(3);
                Console.WriteLine($"compact {remote} {queued} {inside} {first} {last} {Size()} {calls}");
            }
        }finally{Environment.CurrentDirectory=saved;}
    }

    public static void Run(){
        Ownership();
        Redirect();
        RemoteReset();
        string folder=Path.Combine(MemoryIsolation.Folder,"standalone");
        using(var file=new DBreezeEngine(folder)){
            Console.WriteLine("open disk "+Result(()=>new TransactionsJournal(file).Dispose()));
        }
        using(var remote=new ScanStore("remote="+Path.Combine(MemoryIsolation.Folder,"standalone-r"))){
            Console.WriteLine("open remote "+Result(()=>new TransactionsJournal(remote.Engine).Dispose()));
            using(var t=remote.Engine.GetTransaction()){}
            int events=0;
            var connected=Result(()=>{
                using var another=new TransactionsJournal(remote.Engine);
                var number=another.GetTransactionNumber();
                another.AddTableForTransaction(number,new Participant("a",()=>events++));
                another.FinishTransaction(number);
            });
            Console.WriteLine($"open connected {connected} {events}");
        }
        Console.WriteLine("open null "+Result(()=>new TransactionsJournal(null).Dispose()));
        Groups();
    }

    public static void Groups(){
        using var db=new DBreezeEngine(MemoryIsolation.Configuration());
        var j=new TransactionsJournal(db);
        using(var other=new TransactionsJournal(db)){
            Console.WriteLine($"open memory {j.GetTransactionNumber()} {other.GetTransactionNumber()} {j.GetTransactionNumber()} {other.GetTransactionNumber()}");
        }
        for(int i=0;i<32;i++){
            int calls=0;
            void Register(ulong id,string name,int code)=>j.AddTableForTransaction(id,
                new Participant(name,()=>calls=calls*10+code));
            ulong num=i switch{0=>0,1=>ulong.MaxValue,_=>j.GetTransactionNumber()};
            Register(num,"b",1);
            Register(num,"A",2);
            Register(num,"b",3);
            Register(num,"a",4);
            var p=new Participant("é<&>\n",()=>calls=calls*10+5);
            j.AddTableForTransaction(num,p);
            p.TableName="moved";
            Register(num,"é<&>\n",6);
            Register(num,"moved",7);
            if(i%4==0)j.RemoveTransactionFromDictionary(num);
            if(i%4==1){j.RemoveTransactionFromDictionary(num);Register(num,"new",8);}
            if(i%4==2)j.FinishTransaction(num+1);
            j.FinishTransaction(num);
            int after=calls;
            j.FinishTransaction(num);
            Register(num,"again",9);
            j.FinishTransaction(num);
            Console.WriteLine($"group {i} {num} {after} {calls}");
        }
        var values=new ConcurrentBag<ulong>();
        Parallel.For(0,512,_=>values.Add(j.GetTransactionNumber()));
        Console.WriteLine($"numbers {values.Min()} {values.Max()} {values.Distinct().Count()}");
        int seen=0,index=0;
        foreach(string name in new[]{null,"","\u0000","\u001f","\ufffe","\uffff"," ","a\tb","\r\n","💡","&amp;"}){
            string add=Result(()=>j.AddTableForTransaction(3,new Participant(name,()=>seen++)));
            string finish=Result(()=>j.FinishTransaction(3));
            string repeat=Result(()=>j.FinishTransaction(3));
            j.RemoveTransactionFromDictionary(3);
            Console.WriteLine($"name {index++} {add} {finish} {repeat} {seen}");
        }
        Console.WriteLine("bad-target "+Result(()=>j.AddTableForTransaction(4,null)));
        j.AddTableForTransaction(4,new Participant("late",()=>{
            seen++;
            j.AddTableForTransaction(4,new Participant("extra",()=>seen+=100));
        }));
        var late=Result(()=>j.FinishTransaction(4));
        if(late!="ok"){
            Console.WriteLine($"late {late} {Result(()=>j.RemoveTransactionFromDictionary(4))} {seen}");
        }else{
            j.FinishTransaction(4);
            Console.WriteLine($"late {seen}");
        }
        int count=0;
        j.AddTableForTransaction(5,new Participant("ok",()=>count+=10));
        j.AddTableForTransaction(5,new Participant("retry",()=>{
            count++;if(count==11)throw new IOException();
        }));
        Console.WriteLine($"retry {Result(()=>j.FinishTransaction(5))} {count} {db.DBisOperable}");
        Console.WriteLine($"retry {Result(()=>j.FinishTransaction(5))} {count} {db.DBisOperable}");
        j.AddTableForTransaction(6,new Participant("x",()=>seen+=500));
        j.Dispose();
        j.Dispose();
        Console.WriteLine($"closed {Result(()=>j.FinishTransaction(6))} {seen} {j.GetTransactionNumber()}");
        Console.WriteLine("closed "+Result(()=>j.AddTableForTransaction(6,new Participant("new",()=>seen++))));
        Console.WriteLine($"closed {Result(()=>j.FinishTransaction(6))} {seen}");
        j.RemoveTransactionFromDictionary(6);
    }
}
