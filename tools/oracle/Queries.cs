using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Utils;
internal static class Queries {
    internal static void Run(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var t=e.GetTransaction();
        t.SynchronizeTables("a","b");
        foreach(int k in new[]{-2,-1,0,1,3,4,5,8,16,256,257})t.Insert("a",k,k+20);
        foreach(int k in new[]{2,6,7,9})t.Insert("b",k,k+40);
        t.Commit();
        void Emit<T>(string name,IEnumerable<Row<T,int>> rows){
            var output=rows.Select(r=> $"{r.TableName??"-"}:{(r.Key is byte[] key ? key.To_Int32_BigEndian() : (int)(object)r.Key)}={r.Value}");
            Console.WriteLine(name+" "+string.Join(",",output));
        }
        var names=new HashSet<string>{"a","b"};
        var prefix=new byte[]{128,0,0};
        var close=new byte[]{128,0,0,19};
        Emit("forward-all",t.SelectForward<int,int>("a"));
        Emit("forward-from",t.SelectForwardStartFrom<int,int>("a",1,false));
        Emit("forward-range",t.SelectForwardFromTo<int,int>("a",1,true,8,false));
        Emit("forward-leading",t.SelectForwardFromTo<int,int>("a",1,true,8,false,2));
        Emit("forward-skip",t.SelectForwardSkip<int,int>("a",2));
        Emit("forward-skip-from",t.SelectForwardSkipFrom<int,int>("a",1,2));
        Emit("forward-prefix",t.SelectForwardStartsWith<byte[],int>("a",prefix));
        Emit("forward-closest",t.SelectForwardStartsWithClosestToPrefix<byte[],int>("a",close));
        Emit("forward-merge",t.Multi_SelectForwardFromTo<int,int>(names,1,true,8,false));
        Emit("backward-all",t.SelectBackward<int,int>("a"));
        Emit("backward-from",t.SelectBackwardStartFrom<int,int>("a",8,false));
        Emit("backward-range",t.SelectBackwardFromTo<int,int>("a",8,true,1,false));
        Emit("backward-leading",t.SelectBackwardFromTo<int,int>("a",8,true,1,false,2));
        Emit("backward-skip",t.SelectBackwardSkip<int,int>("a",2));
        Emit("backward-skip-from",t.SelectBackwardSkipFrom<int,int>("a",8,2));
        Emit("backward-prefix",t.SelectBackwardStartsWith<byte[],int>("a",prefix));
        Emit("backward-closest",t.SelectBackwardStartsWithClosestToPrefix<byte[],int>("a",close));
        Emit("backward-merge",t.Multi_SelectBackwardFromTo<int,int>(names,8,true,1,false));
    }
}
