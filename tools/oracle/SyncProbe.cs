using DBreeze.Utils;
using DBreeze.Diagnostic;
using System.Threading;

static class SyncProbe {
    static void Locks(bool spin){
        string alphabet=spin?"rRwW":"rRwWuU";
        int n=alphabet.Length;
        for(int i=0;i<n*n*n*n;i++){
            int id=i;
            var l=new DbReaderWriterLock();
            var s=new DbReaderWriterSpinLock();
            int mask=0;
            string name="";
            bool read=false,write=false,upgrade=false;
            for(int j=0;j<4;j++) {
                char c=alphabet[id%n];id/=n;
                name+=c;
                try {
                    switch(c){
                        case 'r':if(spin)s.EnterReadLock();else l.EnterReadLock();read=true;break;
                        case 'R':if(spin)s.ExitReadLock();else l.ExitReadLock();read=false;break;
                        case 'w':if(spin)s.EnterWriteLock();else l.EnterWriteLock();write=true;break;
                        case 'W':if(spin)s.ExitWriteLock();else l.ExitWriteLock();write=false;break;
                        case 'u':l.EnterUpgradeableReadLock();upgrade=true;break;
                        case 'U':l.ExitUpgradeableReadLock();upgrade=false;break;
                    }
                    mask|=1<<j;
                }catch(LockRecursionException){}catch(SynchronizationLockException){}
            }
            if(write){if(spin)s.ExitWriteLock();else l.ExitWriteLock();}
            if(read){if(spin)s.ExitReadLock();else l.ExitReadLock();}
            if(upgrade)l.ExitUpgradeableReadLock();
            l.Dispose();
            Console.WriteLine($"{name} {mask}");
        }
    }
    static void Statistics(){
        var counter=new SpeedStatistic.Counter("ticks");
        counter.Stop();
        Console.WriteLine($"{counter.QuantityRuns} {counter.ElapsedTicks} {counter.ElapsedMs}");
        counter.Start();counter.Start();
        Thread.Sleep(12);
        counter.Stop();
        Console.WriteLine($"{counter.QuantityRuns} {(counter.ElapsedTicks>0 && counter.ElapsedMs>0?1:0)}");
        counter.Start();counter.Stop();
        Console.WriteLine(counter.QuantityRuns);
        counter.Clear();
        Console.WriteLine($"{counter.QuantityRuns} {counter.ElapsedTicks} {counter.ElapsedMs}");
        SpeedStatistic.ClearAll();
        SpeedStatistic.StopCounter("x");
        Console.WriteLine(SpeedStatistic.GetCounter("x")==null?1:0);
        foreach(bool flag in new[]{false,true}){
            SpeedStatistic.ToConsole=flag;
            SpeedStatistic.StartCounter("test");
            SpeedStatistic.StartCounter("test");
            var first=SpeedStatistic.GetCounter("test");
            var prev=Console.Out;
            using var writer=new StringWriter();
            try {
                Console.SetOut(writer);
                counter.PrintOut();
                SpeedStatistic.PrintOut();
                SpeedStatistic.PrintOut("test");
                SpeedStatistic.PrintOut("test",true);
            }finally{Console.SetOut(prev);}
#if DBREEZE_144
            if((writer.ToString().Length!=0)!=flag) throw new InvalidDataException("Wrong ToConsole behavior");
            SpeedStatistic.ToConsole=false;
#else
            if(writer.ToString().Length!=0) throw new InvalidDataException("Release ToConsole behavior changed");
#endif
            Console.WriteLine($"{(flag?1:0)} {first.QuantityRuns} {(ReferenceEquals(first,SpeedStatistic.GetCounter("test"))?1:0)}");
            SpeedStatistic.StartCounter("test");
            SpeedStatistic.StopCounter("test");
            SpeedStatistic.PrintOut(true);
            Console.WriteLine($"{first.QuantityRuns} {(SpeedStatistic.GetCounter("test")==null?1:0)}");
#if DBREEZE_144
            SpeedStatistic.ToConsole=flag;
            SpeedStatistic.StartCounter("zero");
            SpeedStatistic.GetCounter("zero").Clear();
            SpeedStatistic.PrintOut("zero",true);
            SpeedStatistic.PrintOut(true);
#endif
        }
    }
    public static void Run(){
        Locks(false);Locks(true);Statistics();
        var l=new DbReaderWriterLock();
        l.EnterReadLock();
        try { l.Dispose(); throw new InvalidDataException("dispose expected to fail"); }
        catch(SynchronizationLockException){}
        l.ExitReadLock();
        l.Dispose();
#if DBREEZE_144
        try { l.EnterReadLock(); throw new InvalidDataException("disposed lock accepted a reader"); }
        catch(ObjectDisposedException) { }
#else
        l.EnterReadLock();
        l.ExitReadLock();
        Console.WriteLine("KNOWN FAILURE DbReaderWriterLock still usable after retrying Dispose");
#endif
    }
}
