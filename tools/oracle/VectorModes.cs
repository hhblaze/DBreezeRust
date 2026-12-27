using DBreeze;
using DBreeze.HNSW;
using F = DBreeze.Transactions.Transaction.VectorTableParameters<float[]>;

static class VectorModes {
    static F Options(int prefix,int width=4,int seed=42)=>new(){
        QuantityOfLogicalProcessorToCompute=1,
        TurboQuant=new TurboQuantParams{
            Mode=prefix==6?eTurboQuantMode.MSE:prefix==7?eTurboQuantMode.InnerProduct:eTurboQuantMode.None,
            BitWidth=width,RandomSeed=seed,
        },
    };
    static float[] Point(int i){
        var result=new float[8];
        result[i]=1;
        return result;
    }
    static string Hex(float[] data)=>data==null?"null":string.Join("",data.Select(v=>BitConverter.SingleToUInt32Bits(v).ToString("X8")));
    static void Set(DBreezeEngine db,string table,F settings,long id,int axis,bool rollback=false){
        using var tx=db.GetTransaction();
        tx.VectorsInsert(table,new List<(long,float[])>{(id,Point(axis))},settings);
        if(rollback)tx.Rollback();else tx.Commit();
    }
    public static void Run(string mode,string path){
        using var db=new DBreezeEngine(new DBreezeConfiguration {DBreezeDataFolderName=path});
        if(mode=="seed"){
            Set(db,"history",Options(5),7,0);
            Set(db,"mix7",Options(7,9),9,7);
            foreach(int prefix in new[]{6,7})
                for(int width=1;width<=4;width++)
                    Set(db,$"mix{prefix}",Options(prefix,width),width,width-1);
            return;
        }
        if(mode=="edit"){
            Set(db,"history",Options(6,5),7,1);
            Set(db,"mix7",Options(7,9),10,6);
            Set(db,"history",Options(7,6),7,2);
            foreach(int prefix in new[]{6,7})
                for(int width=5;width<=8;width++)
                    Set(db,$"mix{prefix}",Options(prefix,width),width,width-1);
            return;
        }
        if(mode=="undo"||mode=="reset"){
            Set(db,"history",Options(5),7,3,mode=="undo");
            return;
        }
        foreach(string table in new[]{"history","mix6","mix7"}){
            using(var t=db.GetTransaction()){
                foreach(var row in t.SelectForward<byte[],byte[]>(table)){
                    string body=Convert.ToHexString(row.Value);
                    Console.WriteLine($"{table} {Convert.ToHexString(row.Key)} {body}");
                }
            }
            foreach(var (prefix,width,seed) in new[]{(5,4,42),(6,2,42),(6,8,42),(6,8,-14),(7,1,42),(7,6,42),(7,6,-14)}){
                using var t=db.GetTransaction();
                F settings=Options(prefix,width,seed);
                var rows=t.VectorsGetAll<float[]>(table,settings).ToList();
                var direct=t.VectorsGetByExternalId<float[]>(table,rows.Select(x=>x.Item1).ToList(),settings).ToList();
                if(!rows.Select(x=>Hex(x.Item2)).SequenceEqual(direct.Select(x=>Hex(x.Item2))))throw new Exception("inconsistent point read");
                Console.WriteLine($"read {table} {prefix} {width} {seed} {t.VectorsCount<float[]>(table,settings)} {t.VectorsCount<float[]>(table,settings,true)} "+string.Join(",",rows.Select(x=>$"{x.Item1}/{Hex(x.Item2)}")));
                if(rows.Any(x=>x.Item2==null))continue;
                foreach(int axis in new[]{0,1,2,3}){
                    var hits=t.VectorsSearchSimilar(table,Point(axis),20,settings).ToList();
                    Console.WriteLine($"axis {axis} "+string.Join(",",hits.Select(x=>$"{x.externalId}/{BitConverter.SingleToUInt32Bits(x.distance):X8}")));
                }
            }
        }
    }
}
