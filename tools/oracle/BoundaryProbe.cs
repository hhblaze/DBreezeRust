using DBreeze;
using DBreeze.DataTypes;
using System.Text;

static class BoundaryProbe {
    public static void Run(string path){
        using var store=new ScanStore(path);
        var e=store.Engine;
        var keys=new[]{"00","0000","000000","0001","00FF","00FFFF","01","0102","010203","01020301","01020302","7F00","8000","FF","FF00","FFFF","FFFFFF"}.Select(Convert.FromHexString).ToArray();
        var bounds=new[]{"","00","0000","000001","00FF","01","0102","010203","01020303","02","80","FF","FF01","FFFF","FFFFFFFF"}.Select(Convert.FromHexString).ToArray();
        using(var tx=e.GetTransaction()){
            tx.SynchronizeTables("keys","owner","empty");
            tx.Insert("empty",0,0);
            tx.RemoveKey<int>("empty",0);
            var child=tx.InsertTable<int>("owner",1,0);
            for(int i=0;i<keys.Length;i++){
                tx.Insert("keys",keys[i],i);
                child.Insert(keys[i],i);
            }
            tx.Commit();
        }
        store.CheckMixed(path,"keys","owner");
        using var t=e.GetTransaction();
        var sub=t.SelectTable<int>("owner",1,0);
        var log=new StringBuilder();
        void Emit(string tag,IEnumerable<Row<byte[],int>> rows){
            log.Append(tag).Append(' ');
            try{
                foreach(var r in rows){
                    var id=r.Value;
                    if(!r.Key.AsSpan().SequenceEqual(keys[id]))throw new InvalidDataException("key mismatch");
                    log.Append((char)('a'+id));
                }
            }catch(IndexOutOfRangeException){
                log.Append("!empty-start");
            }
            log.Append('\n');
        }
        foreach(bool back in new[]{false,true}){
            var dir=back?"B":"F";
            foreach(var a in bounds){
                string prefix=dir+Convert.ToHexString(a)+"-";
                Emit(prefix+"prefix",back?t.SelectBackwardStartsWith<byte[],int>("keys",a):t.SelectForwardStartsWith<byte[],int>("keys",a));
                Emit(prefix+"child-prefix",back?sub.SelectBackwardStartsWith<byte[],int>(a):sub.SelectForwardStartsWith<byte[],int>(a));
                Emit(prefix+"closest",back?t.SelectBackwardStartsWithClosestToPrefix<byte[],int>("keys",a):t.SelectForwardStartsWithClosestToPrefix<byte[],int>("keys",a));
                Emit(prefix+"child-closest",back?sub.SelectBackwardStartsWithClosestToPrefix<byte[],int>(a):sub.SelectForwardStartsWithClosestToPrefix<byte[],int>(a));
                foreach(var include in new[]{false,true}){
                    var name=prefix+(include?"included":"excluded");
                    Emit(name,back?t.SelectBackwardStartFrom<byte[],int>("keys",a,include):t.SelectForwardStartFrom<byte[],int>("keys",a,include));
                    Emit(name+"-child",back?sub.SelectBackwardStartFrom<byte[],int>(a,include):sub.SelectForwardStartFrom<byte[],int>(a,include));
                }
                foreach(var n in new ulong[]{0,1,3,ulong.MaxValue}){
                    Emit(prefix+"skip"+n,back?t.SelectBackwardSkipFrom<byte[],int>("keys",a,n):t.SelectForwardSkipFrom<byte[],int>("keys",a,n));
                    Emit(prefix+"child-skip"+n,back?sub.SelectBackwardSkipFrom<byte[],int>(a,n):sub.SelectForwardSkipFrom<byte[],int>(a,n));
                }
                foreach(var b in bounds){
                    for(int bits=0;bits<4;bits++){
                        bool ia=(bits&1)!=0,ib=(bits&2)!=0;
                        var name=prefix+Convert.ToHexString(b)+"-"+bits;
                        Emit(name,back?t.SelectBackwardFromTo<byte[],int>("keys",a,ia,b,ib):t.SelectForwardFromTo<byte[],int>("keys",a,ia,b,ib));
                        Emit(name+"-lead",back?t.SelectBackwardFromTo<byte[],int>("keys",a,ia,b,ib,2):t.SelectForwardFromTo<byte[],int>("keys",a,ia,b,ib,2));
                        Emit(name+"-child",back?sub.SelectBackwardFromTo<byte[],int>(a,ia,b,ib):sub.SelectForwardFromTo<byte[],int>(a,ia,b,ib));
                        Emit(name+"-child-lead",back?sub.SelectBackwardFromTo<byte[],int>(a,ia,b,ib,2):sub.SelectForwardFromTo<byte[],int>(a,ia,b,ib,2));
                    }
                }
            }
        }
        foreach(var name in new[]{"empty","missing","keys"}){
            Emit(name+"-s",t.SelectForwardStartFrom<byte[],int>(name,[],true));
            Emit(name+"-f",t.SelectForwardSkipFrom<byte[],int>(name,[],1));
            Emit(name+"-b",t.SelectBackwardSkipFrom<byte[],int>(name,[],1));
            Emit(name+"-l",t.SelectForwardFromTo<byte[],int>(name,[],true,[255],true,2));
        }
        Console.Write(log.ToString());
    }
}
