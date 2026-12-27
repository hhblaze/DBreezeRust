using DBreeze.Utils;
using DBreeze.Diagnostic;
using Counter=DBreeze.Diagnostic.SpeedStatistic.Counter;
using Stats=DBreeze.Diagnostic.SpeedStatistic;

static class SyncCases {
    static char Attempt(Action action) {
        try {action();return '.';}
        catch(LockRecursionException){return 'R';}
        catch(SynchronizationLockException){return 'S';}
        catch(ObjectDisposedException){return 'O';}
        catch(ArgumentNullException){return 'N';}
    }
    static void Locks(bool spin) {
        string alphabet=spin?"rRwW":"rRwWuUd";
        int length=spin?6:5;
        int n=(int)Math.Pow(alphabet.Length,length);
        for(int i=0;i<n;i++) {
            var l=new DbReaderWriterLock();
            var s=new DbReaderWriterSpinLock();
            int code=i;
            bool r=false,w=false,u=false;
            string steps="",result="";
            for(int j=0;j<length;j++) {
                char c=alphabet[code%alphabet.Length];code/=alphabet.Length;
                steps+=c;
                result+=Attempt(()=>{
                    switch(c) {
                        case 'r':if(spin)s.EnterReadLock();else l.EnterReadLock();r=true;break;
                        case 'R':if(spin)s.ExitReadLock();else l.ExitReadLock();r=false;break;
                        case 'w':if(spin)s.EnterWriteLock();else l.EnterWriteLock();w=true;break;
                        case 'W':if(spin)s.ExitWriteLock();else l.ExitWriteLock();w=false;break;
                        case 'u':l.EnterUpgradeableReadLock();u=true;break;
                        case 'U':l.ExitUpgradeableReadLock();u=false;break;
                        case 'd':l.Dispose();break;
                    }
                });
            }
            if(r){if(spin)s.ExitReadLock();else l.ExitReadLock();}
            if(w){if(spin)s.ExitWriteLock();else l.ExitWriteLock();}
            if(u)l.ExitUpgradeableReadLock();
            l.Dispose();
            Console.WriteLine($"{(spin?"spin":"lock")} {steps} {result}");
        }
    }

    static void Foreign() {
        foreach(string modes in new[]{"r","w","u","ur","uw"}) {
            var l=new DbReaderWriterLock();
            if(modes.Contains('u'))l.EnterUpgradeableReadLock();
            if(modes.Contains('r'))l.EnterReadLock();
            if(modes.Contains('w'))l.EnterWriteLock();
            string statuses="";
            var peer=new Thread(()=>{
                statuses+=Attempt(l.ExitReadLock);
                statuses+=Attempt(l.ExitWriteLock);
                statuses+=Attempt(l.ExitUpgradeableReadLock);
                statuses+=Attempt(l.Dispose);
            });
            peer.Start();peer.Join();
            if(modes.Contains('r'))l.ExitReadLock();
            if(modes.Contains('w'))l.ExitWriteLock();
            if(modes.Contains('u'))l.ExitUpgradeableReadLock();
            statuses+=Attempt(l.Dispose);
            statuses+=Attempt(l.EnterReadLock);
            statuses+=Attempt(l.ExitReadLock);
            Console.WriteLine($"foreign {modes} {statuses}");
        }
    }

    static string Snapshot(Counter c) {
        if(c==null)return "-";
        if(c.QuantityRuns==0 && (c.ElapsedTicks!=0 || c.ElapsedMs!=0))throw new InvalidDataException("counter not reset");
        return c.QuantityRuns.ToString();
    }
#if DBREEZE_144
    // Measure the actual Release output after clearing the timer. Remove
    // exactly one newline, keeping embedded controls and trailing spaces.
    static string Capture(Action print) {
        var saved = Console.Out;
        using var buffer = new StringWriter();
        try {
            Console.SetOut(buffer);
            print();
        } finally { Console.SetOut(saved); }
        string line = buffer.ToString();
        if (!Stats.ToConsole) {
            if (line.Length != 0) throw new InvalidDataException("Unexpected counter output");
            return "-";
        }
        if (!line.EndsWith(buffer.NewLine, StringComparison.Ordinal))
            throw new InvalidDataException("Missing counter output");
        return Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(line[..^buffer.NewLine.Length]));
    }

    static void Formats() {
        foreach (bool flag in new[] {true, false}) {
            Stats.ToConsole = flag;
            foreach (string name in new string[] {null, "", "a\0b", "{x}", "😀", "z\n\rя"}) {
                Stats.ClearAll();
                var c = new Counter(name);
                Console.WriteLine($"format standalone {Capture(c.PrintOut)}");
                if (name == null) continue;
                Stats.StartCounter(name);
                Stats.GetCounter(name).Clear();
                Console.WriteLine($"format named {Capture(() => Stats.PrintOut(name))}");
                Console.WriteLine($"format all {Capture(() => Stats.PrintOut(false))}");
            }
        }
        Stats.ClearAll();
    }
#else
    // Debug.WriteLine is omitted in Release. Read the actual format literals
    // from the three PrintOut bodies which still format a stopwatch sample.
    static string Template(Type owner, params Type[] args) {
        var method = owner.GetMethod("PrintOut",args);
        var il = method.GetMethodBody().GetILAsByteArray();
        for(int i=0;i+4<il.Length;i++)
            if(il[i]==0x72 && il[i+4]==0x70)
                return method.Module.ResolveString(BitConverter.ToInt32(il,i+1));
        throw new InvalidDataException($"Missing PrintOut format in {method}");
    }
    static void Formats() {
        var direct=Template(typeof(Counter));
        var all=Template(typeof(Stats),typeof(bool));
        var named=Template(typeof(Stats),typeof(string),typeof(bool));
        foreach(bool flag in new[]{true,false}){
            Stats.ToConsole=flag;
            foreach(string name in new string[]{null,"","a\0b","{x}","😀","z\n\rя"}){
                Stats.ClearAll();
                var counter=new Counter(name);
                counter.PrintOut();
                string Format(string pattern)=>Convert.ToHexString(System.Text.Encoding.UTF8.GetBytes(
                    string.Format(pattern,name,counter.QuantityRuns,counter.ElapsedMs,counter.ElapsedTicks)));
                Console.WriteLine($"format standalone {Format(direct)}");
                if(name==null) continue;
                Stats.StartCounter(name);
                counter=Stats.GetCounter(name);
                counter.Clear();
                Stats.PrintOut(name);
                Console.WriteLine($"format named {Format(named)}");
                Stats.PrintOut(false);
                Console.WriteLine($"format all {Format(all)}");
            }
        }
        Stats.ClearAll();
    }
#endif
    static void Timers() {
        foreach(string name in new string[]{null,"","a","a\0b","🌞"}) {
            var c=new Counter(name);
            c.Start();c.Start();Thread.Sleep(5);c.Stop();
            long ticks=c.ElapsedTicks;
            c.Stop();
            c.PrintOut();
            if(ticks<=0 || c.ElapsedTicks!=ticks || c.ElapsedMs!=ticks/(System.Diagnostics.Stopwatch.Frequency/1000))
                throw new InvalidDataException("inconsistent time units");
            var frozen=Snapshot(c);
            c.Clear();
            Console.WriteLine($"counter {frozen} {Snapshot(c)}");
        }
        Stats.ClearAll();
        Console.WriteLine($"null {Attempt(()=>Stats.StartCounter(null))}{Attempt(()=>Stats.StopCounter(null))}{Attempt(()=>Stats.GetCounter(null))}{Attempt(()=>Stats.PrintOut(null))}{Attempt(()=>Stats.PrintOut(null,true))}");
        string[] names=["","n","N","n\0","😀"];
        foreach(bool flag in new[]{true,false}){
            Stats.ToConsole=flag;
            var old=Console.Out;
            using var output=new StringWriter();
            var lines=new List<string>();
            try {
                Console.SetOut(output);
                for(int i=0;i<4096;i++){
                    string name=names[(i*3+i/4)%names.Length];
                    var before=Stats.GetCounter(name);
                    switch((i+i/17)%13) {
                        case 0: Stats.StopCounter(name);break;
                        case 1: Stats.PrintOut(name);break;
                        case 2: Stats.PrintOut(name,true);break;
                        case 3: Stats.PrintOut(name,false);break;
                        case 4: Stats.PrintOut();break;
                        case 5: Stats.PrintOut(false);break;
                        case 6: Stats.PrintOut(true);break;
                        case 7: Stats.ClearAll();break;
                        case 8: before?.Clear(); break;
                        default: Stats.StartCounter(name);break;
                    }
                    var current=Stats.GetCounter(name);
                    lines.Add($"registry {i} {Stats.ToConsole} {ReferenceEquals(before,current)} {Snapshot(before)} "+string.Join(",",names.Select(n=>Snapshot(Stats.GetCounter(n)))));
                }
            }finally{Console.SetOut(old);Stats.ClearAll();}
#if DBREEZE_144
            if((output.ToString().Length!=0)!=flag)throw new InvalidDataException("console changed");
#else
            if(output.ToString().Length!=0)throw new InvalidDataException("console changed");
#endif
            foreach(string line in lines)Console.WriteLine(line);
        }
    }

    internal static void Run() {Locks(false);Locks(true);Foreign();Timers();Formats();}
    internal static void Race(){
        const int workers=4, loops=250000;
        foreach(bool sharedName in new[]{false,true}){
         for(int trial=0;trial<3;trial++){
            var c=new SpeedStatistic.Counter("timing");
            SpeedStatistic.ClearAll();
            using var barrier=new Barrier(workers);
            var threads=Enumerable.Range(0,workers).Select(i=>new Thread(()=>{
                barrier.SignalAndWait();
                if(sharedName)for(int j=0;j<loops;j++)SpeedStatistic.StartCounter("test");
                else for(int j=0;j<loops;j++)c.Start();
            })).ToArray();
            foreach(var t in threads)t.Start();
            foreach(var t in threads)t.Join();
            var value=sharedName?SpeedStatistic.GetCounter("test"):c;
            value.Stop();
            Console.WriteLine($"{sharedName} {trial} {value.QuantityRuns}/{workers*loops}");
         }
        }
    }
}
