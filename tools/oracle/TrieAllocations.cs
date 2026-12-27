using DBreeze;
using DBreeze.Storage;
using DBreeze.LianaTrie;
using System.Buffers.Binary;

// Count allocations on this thread. Never use instrumented runs for timings.
static class TrieAllocations {
    static byte[] Key(int index){
        byte[] key=new byte[4];
        BinaryPrimitives.WriteInt32BigEndian(key,index);
        return key;
    }

    public static void Run(){
        foreach(int count in new[]{10_000,100_000,1_000_000}){
            string path=Path.Combine(MemoryIsolation.Folder,(20000000+count).ToString());
            var store=new StorageLayer(path,new TrieSettings(),MemoryIsolation.Configuration());
            using var tree=new LTrie(store){TableName="measure"};
            byte[] seed=Enumerable.Repeat((byte)7,32).ToArray();
            for(int i=0;i<count;i++)tree.Add(Key(i),seed);
            tree.Commit();
            int index=count/2;
            foreach(string op in new[]{"full","part","growth"}){
                byte[] key=Key(index++);
                for(int run=0;run<6;run++){
                    int size=op=="growth"?33+run:32;
                    byte[] data=Enumerable.Repeat((byte)run,size).ToArray();
                    long end=store.Length;
                    long before=GC.GetAllocatedBytesForCurrentThread();
                    bool updated;
                    byte[] link=op=="part"
                        ?tree.AddPartially(ref key,ref data,0,out _,out updated)
                        :tree.Add(ref key,ref data,out updated,false);
                    tree.Commit();
                    long bytes=GC.GetAllocatedBytesForCurrentThread()-before;
                    long growth=store.Length-end;
                    var row=tree.GetKey(key,true,false);
                    if(!updated||tree.Count(true)!=(ulong)count||!row.LinkToValue.SequenceEqual(link)||!row.Value.SequenceEqual(data))
                        throw new InvalidDataException($"Invalid replacement {count} {op} {run}");
                    if(run>0)Console.WriteLine($"{count},{op},{run-1},{bytes},{growth}");
                }
            }
            if(!tree.GetKey(Key(index),true,false).Value.SequenceEqual(seed))throw new InvalidDataException("Adjacent key changed");
        }
    }
}
