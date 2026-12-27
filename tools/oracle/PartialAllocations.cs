using DBreeze;

static class PartialAllocations {
    public static void Run(string root){
        if(Directory.Exists(root))throw new IOException("Fresh directory required");
        Directory.CreateDirectory(root);
        foreach(int size in new[]{4096,65536,2097152,8388608})foreach(string name in new[]{"main","child"}){
            var expected=Enumerable.Repeat((byte)7,size).ToArray();
            using var db=new DBreezeEngine(Path.GetFullPath(Path.Combine(root,$"{size}-{name}")));
            using var tx=db.GetTransaction();
            byte[] link;
            if(name=="main")tx.Insert<int,byte[]>("t",3,expected,out link);
            else{
                using var table=tx.InsertTable<int>("t",1,0);
                table.Insert<int,byte[]>(3,expected,out link);
            }
            tx.Commit();
            for(int run=0;run<6;run++){
                int pos=size/2+run;
                byte[] data=[(byte)run],p;
                long before=GC.GetAllocatedBytesForCurrentThread();
                if(name=="main")tx.InsertPart<int,byte[]>("t",3,data,(uint)pos,out p);
                else{
                    using var table=tx.InsertTable<int>("t",1,0);
                    table.InsertPart<int,byte[]>(3,data,(uint)pos,out p);
                }
                data[0]=0xff;
                long patch=GC.GetAllocatedBytesForCurrentThread()-before;
                tx.Commit();
                long bytes=GC.GetAllocatedBytesForCurrentThread()-before;
                expected[pos]=(byte)run;
                using var child=name=="child"?tx.SelectTable<int>("t",1,0):null;
                var row=child==null?tx.Select<int,byte[]>("t",3):child.Select<int,byte[]>(3);
                if(!link.SequenceEqual(p)||!link.SequenceEqual(row.LinkToValue)||!expected.SequenceEqual(row.Value))
                    throw new InvalidDataException($"Partial update failed {size} {name} {run}");
                if(run>0)Console.WriteLine($"{size},{name},{run-1},{bytes},{patch},{bytes-patch}");
            }
        }
    }
}
