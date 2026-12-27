using DBreeze;
internal static class NumericProbe {
    internal static void Run(string action, string path) {
        using var e=action=="memory"?new DBreezeEngine(MemoryIsolation.Configuration()):new DBreezeEngine(path);
        using var t=e.GetTransaction();
        t.SynchronizeTables("single","double","decimal");
        var fs=new float[]{-1f,-0.5f,-float.Epsilon,0f,float.Epsilon,0.5f,1f,MathF.BitIncrement(1f),float.MaxValue};
        var ds=new double[]{-1,-0.5,-double.Epsilon,0d,double.Epsilon,0.5,1d,Math.BitIncrement(1d),double.MaxValue};
        var ms=new decimal[]{-1m,-0.5m,-0.0000000000000000000000000001m,0m,0.0000000000000000000000000001m,0.5m,1m,1.0m,decimal.MaxValue};
        void Seed(){
            for(int i=0;i<fs.Length;i++){
                t.Insert("single",fs[i],i);
                t.Insert("double",ds[i],i);
                t.Insert("decimal",ms[i],i);
            }
            t.Commit();
        }
        void Edit(){
            t.RemoveKey<float>("single",0.5f);
            t.RemoveKey<double>("double",0.5);
            t.RemoveKey<decimal>("decimal",0.5m);
            t.Insert("single",1f,106);
            t.Insert("double",1d,106);
            t.Insert("decimal",1m,106);
            t.Insert("single",-0.0f,103);
            t.Insert("double",-0.0d,103);
            t.Insert("decimal",0.00m,103);
            t.Commit();
        }
        if(action is "seed" or "memory") Seed();
        if(action=="memory") Report();
        if(action is "edit" or "memory") Edit();
        Report();

        void Report(){
            foreach(var name in new[]{"single","double","decimal"}){
                Console.WriteLine($"{name} count {t.Count(name)}");
                foreach(var r in t.SelectForward<byte[],int>(name))
                    Console.WriteLine($"{name} raw {Convert.ToHexString(r.Key)} {r.Value}");
            }
            foreach(var r in t.SelectForward<float,int>("single"))
                Console.WriteLine($"single typed {BitConverter.SingleToUInt32Bits(r.Key):X8} {r.Value}");
            foreach(var r in t.SelectForward<double,int>("double"))
                Console.WriteLine($"double typed {BitConverter.DoubleToUInt64Bits(r.Key):X16} {r.Value}");
            foreach(var r in t.SelectForward<decimal,int>("decimal"))
                Console.WriteLine($"decimal typed {string.Join("",decimal.GetBits(r.Key).Select(x=>x.ToString("X8")))} {r.Value}");
            Console.WriteLine($"single at one {t.Select<float,int>("single",1f).Value}");
            Console.WriteLine($"double at one {t.Select<double,int>("double",1d).Value}");
            Console.WriteLine($"decimal at one {t.Select<decimal,int>("decimal",1m).Value}");
            Console.WriteLine($"decimal at scaled one {t.Select<decimal,int>("decimal",1.0m).Value}");
            Console.WriteLine("single range "+string.Join(",",t.SelectForwardFromTo<float,int>("single",0f,true,1f,true).Select(r=>r.Value)));
            Console.WriteLine("double range "+string.Join(",",t.SelectForwardFromTo<double,int>("double",0d,true,1d,true).Select(r=>r.Value)));
            Console.WriteLine("decimal range "+string.Join(",",t.SelectForwardFromTo<decimal,int>("decimal",0m,true,1m,true).Select(r=>r.Value)));
            var last=t.SelectBackward<double,int>("double").First();
            bool canRead;
            try {canRead=t.Select<double,int>("double",last.Key).Exists;}
            catch(ArgumentException){canRead=false;}
            Console.WriteLine("double last lookup "+canRead);
        }
    }
}
