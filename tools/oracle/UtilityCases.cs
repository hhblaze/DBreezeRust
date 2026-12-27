using DBreeze;
using DBreeze.Utils;
using DBreeze.Utils.Hash;
using Filter=DBreeze.Utils.BloomFilter.Filter<int>;

internal static class UtilityCases
{
    static string Error(Action action) {
        try {action(); return "ok";}
        catch(Exception e) {return e.GetType().Name;}
    }

    sealed class Link{
        public int Value;
        public Link Next;
        public Action Notify;
    }
    // The DLL starts its loop at zero even for nonzero lower bounds.
    // A second call then reuses a partly populated dictionary. Keep
    // these outcomes separate from the successful scalar comparisons.
    static void CheckReferenceBounds(){
        foreach (bool clone in new[]{false,true})
        foreach (Type t in new[]{typeof(int[]),typeof(object)})
        foreach (int low in new[]{-1,0,1})
        foreach (int rows in new[]{0,2}) {
            var a=Array.CreateInstance(t,[rows,2],[low,0]);
            var copies=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            for(int i=low;i<low+rows;i++) for(int j=0;j<2;j++)
                a.SetValue(new int[]{i*2+j},i,j);
            Array Copy()=>clone?a.CloneByExpressionTree(copies):a.DeepCopyByExpressionTree(copies);
            string status=Error(()=>Copy());
            var b=Copy();
            int shared=0;
            for(int i=low;i<low+rows;i++) for(int j=0;j<2;j++)
                if(ReferenceEquals(a.GetValue(i,j),b.GetValue(i,j)))shared++;
            var expected=rows==0?("ok",1,0):low==0?("ok",5,0):
                low<0?("IndexOutOfRangeException",2,3):("IndexOutOfRangeException",1,4);
            if((status,copies.Count,shared)!=expected || a==b || b.GetLowerBound(0)!=low)
                throw new InvalidDataException($"Changed reference copy {clone} {t} {low} {rows}");
        }
    }

    // Capture the first attempt, the partial dictionary, and retries
    // through both entry points after mutating the source.
    public static void ReferenceArrays(){
        var grids = new (int[] shape,int[] lower)[]{
            ([0],[-1]),
            ([3],[0]),
            ([3],[-1]),
            ([3],[-3]),
            ([3],[1]),
            ([2,2],[0,0]),
            ([2,2],[-1,0]),
            ([2,2],[1,0]),
            ([2,2],[0,-1]),
            ([2,2],[0,1]),
            ([2,2],[-1,-1]),
            ([2,2],[1,-1]),
            ([3,4],[-2,0]),
            ([3,4],[0,-2]),
            ([3,4],[-1,-1]),
            ([3,4],[0,0]),
            ([0,2],[1,0]),
            ([2,0],[-1,1]),
            ([2,3,2],[0,0,0]),
            ([2,3,2],[0,0,-1]),
            ([2,3,2],[0,-1,0]),
            ([2,3,2],[-1,0,0]),
            ([2,0,2],[0,1,1]),
            ([2,2],[-2147483648,0]),
            ([2,2],[0,2147483646]),
            ([2,2,2,2],[0,0,-1,0]),
            ([2,2,2,2],[0,0,0,-1]),
            ([2,2,2,2],[0,1,0,0]),
        };
        for(int index=0;index<grids.Length;index++)
        foreach(int clone in new[]{0,1})
        foreach(int boxed in new[]{0,1})
        foreach(int seed in new[]{0,1,2})
        foreach(int layout in new[]{0,1,2}){
            var (shape,lower)=grids[index];
            var source=Array.CreateInstance(boxed==0?typeof(int[]):typeof(object),shape,lower);
            int[] Coordinates(int flat){
                var pos=(int[])lower.Clone();
                for(int d=pos.Length-1;d>=0;--d){
                    pos[d]+=flat%shape[d];flat/=shape[d];
                }
                return pos;
            }
            var cells=Enumerable.Range(0,source.Length).Select(i=>new[]{10+i}).ToArray();
            for(int i=0;i<source.Length;i++){
                int[] cell=layout==2 && i%4==0?null:cells[layout==0?i:i%3];
                source.SetValue(cell,Coordinates(i));
            }
            var dict=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            int[] replacement=[777];
            if(seed==1 && cells.Length!=0)dict[cells[0]]=replacement;
            if(seed==2)dict[source]=source.Clone();
            Array Copy(int mode)=>mode==0?source.DeepCopyByExpressionTree(dict):source.CloneByExpressionTree(dict);
            Array first=null;
            string error=Error(()=>first=Copy(clone));
            int registered=dict.Count;
            foreach(var cell in cells)cell[0]+=100;
            var again=Copy(1-clone);
            var third=Copy(clone);
            if(!ReferenceEquals(again,third) || ReferenceEquals(source,again) ||
                first!=null && !ReferenceEquals(first,again) || registered!=dict.Count ||
                !Enumerable.Range(0,shape.Length).All(d=>again.GetLowerBound(d)==lower[d] && again.GetLength(d)==shape[d]))
                throw new InvalidDataException($"Retry alias {index} {clone} {boxed} {layout}");
            var seen=new List<int[]>();
            string Cell(int i){
                var pos=Coordinates(i);
                var b=(int[])again.GetValue(pos);
                if(b==null)return "_";
                int id=seen.IndexOf(b);
                if(id<0){id=seen.Count;seen.Add(b);}
                string kind=ReferenceEquals(b,replacement)?"p":ReferenceEquals(source.GetValue(pos),b)?"s":"d";
                return $"{kind}{id}={b[0]}";
            }
            string values=string.Join(",",Enumerable.Range(0,source.Length).Select(Cell));
            Console.WriteLine($"reference-bounds {index} {clone} {boxed} {seed} {layout} {error} {registered} [{values}]");
        }
        ReferenceParents();
        PlainObjects();
    }

    static void PlainObjects(){
        for(int clone=0;clone<2;clone++)
        for(int seed=0;seed<4;seed++)
        for(int mask=0;mask<16;mask++){
            object x=new(), y=new(), replacement=new();
            var dict=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            if((seed&1)!=0)dict.Add(x,replacement);
            object Copy(object value)=>clone==0?value.DeepCopyByExpressionTree(dict):value.CloneByExpressionTree(dict);
            object[] source=Enumerable.Range(0,4).Select(i=>(mask&(1<<i))==0?x:y).ToArray();
            var first=(object[])Copy(source);
            var seen=new List<object>{x,y,replacement};
            string Id(object value){
                int id=seen.IndexOf(value);
                if(id<0){id=seen.Count;seen.Add(value);}
                return id.ToString();
            }
            string before=string.Join(",",first.Select(Id));
            int registered=dict.Count;
            if((seed&2)!=0)dict.Add(y,replacement);
            var again=(object[])(clone==0?source.CloneByExpressionTree(dict):source.DeepCopyByExpressionTree(dict));
            if(first!=again || first==source)throw new InvalidDataException("plain object container");
            string direct=string.Join(",",new[]{Id(Copy(x)),Id(Copy(y)),Id(Copy(x)),Id(Copy(y))});
            string after=string.Join(",",((object[])Copy(source.Clone())).Select(Id));
            Console.WriteLine($"plain-object {clone} {seed} {mask} {registered} {dict.Count} {before} {direct} {after}");
        }
    }

    static void ReferenceParents(){
        // A failed assignment to the parent leaves the ORIGINAL child
        // in that slot, while the dictionary already has the partial child.
        foreach(int rank in new[]{1,2})
        foreach(int clone in new[]{0,1})
        foreach(int low in new[]{-1,0,1})
        foreach(int target in new[]{0,1,2,3})
        foreach(int seed in new[]{0,1,2}){
            object[] parent=rank==1?new object[4]:null;
            object[,] matrix=rank==2?new object[2,2]:null;
            Array outer=(Array)parent??matrix;
            object Slot(Array a,int i)=>rank==1?a.GetValue(i):a.GetValue(i/2,i%2);
            var child=Array.CreateInstance(typeof(object),[2,2],[low,0]);
            int[] first=[7],next=[8],prior=[777];
            for(int i=0;i<4;i++){
                child.SetValue(i%2==0?first:next,low+i/2,i%2);
                object item=i==target?child:i%2==0?first:next;
                if(rank==1)parent[i]=item;
                else matrix[i/2,i%2]=item;
            }
            var dict=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            if(seed==1)dict[first]=prior;
            if(seed==2)dict[child]=child.Clone();
            string error=Error(()=>{if(clone==1)outer.CloneByExpressionTree(dict);else outer.DeepCopyByExpressionTree(dict);});
            first[0]+=100; next[0]+=100;
            var again=clone==1?outer.DeepCopyByExpressionTree(dict):outer.CloneByExpressionTree(dict);
            var partial=child.DeepCopyByExpressionTree(dict);
            if(outer==again||child==partial||!ReferenceEquals(again,dict[outer])||!ReferenceEquals(partial,dict[child]))
                throw new InvalidDataException("parent replay");
            var seen=new List<int[]>();
            string Cell(object item){
                if(ReferenceEquals(item,child))return "original";
                if(ReferenceEquals(item,partial))return "partial";
                var a=(int[])item;
                int id=seen.IndexOf(a);
                if(id<0){id=seen.Count;seen.Add(a);}
                return $"{id}={a[0]}";
            }
            string entries=string.Join(",",Enumerable.Range(0,4).Select(i=>Cell(Slot(again,i))));
            string elements=string.Join(",",Enumerable.Range(0,4).Select(i=>Cell(partial.GetValue(low+i/2,i%2))));
            Console.WriteLine($"reference-parents {rank} {clone} {low} {target} {seed} {error} {dict.Count} [{entries}] [{elements}]");
        }
    }

    static void CopyArrays(){
        CheckReferenceBounds();
        ReferenceArrays();
        void Arrays<T>(string label,T[] values,Func<T,string> format){
            foreach(int n in new[]{0,1,2,7,17})
            for(int clone=0;clone<2;clone++)
            for(int seed=0;seed<2;seed++){
                T[] Fill(int offset){
                    var data=new T[n];
                    for(int i=0;i<n;i++)data[i]=values[(i+offset)%values.Length];
                    return data;
                }
                var source=Fill(0);
                var equal=Fill(0);
                var prior=Fill(1);
                var copies=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
                if(seed==1)copies.Add(source,prior);
                object boxed=new object[]{source,source,equal,null};
                var target=(object[])(clone==0?boxed.DeepCopyByExpressionTree(copies):boxed.CloneByExpressionTree(copies));
                if(n>0)source[0]=equal[0]=values[^1];
                var again=clone==0?source.CloneByExpressionTree(copies):source.DeepCopyByExpressionTree(copies);
                var first=(T[])target[0];
                var other=(T[])target[2];
                int flags=(first==source?1:0)|(first==prior?2:0)|(first==again?4:0)
                    |(first==target[1]?8:0)|(first==other?16:0)|(other==equal?32:0)|(target[3]==null?64:0);
                string Show(T[] row)=>"["+string.Join(",",row.Select(format))+"]";
                Console.WriteLine($"array-graph {label} {n} {clone} {seed} {flags} {copies.Count} {Show(first)} {Show(other)}");

                var fresh=Fill(1);
                var empty=new T[0];
                var matrix=new T[][]{source,fresh,fresh,null,equal,empty};
                object nested=matrix;
                var copied=(T[][])(clone==0?nested.DeepCopyByExpressionTree(copies):nested.CloneByExpressionTree(copies));
                var another=clone==0?matrix.CloneByExpressionTree(copies):matrix.DeepCopyByExpressionTree(copies);
                matrix[0]=null;
                if(n>0)fresh[0]=values[^1];
                int links=(copied==matrix?1:0)|(copied==another?2:0)|(copied[0]==first?4:0)
                    |(copied[1]==copied[2]?8:0)|(copied[1]==fresh?16:0)|(copied[3]==null?32:0)
                    |(copied[4]==other?64:0)|(copied[5]==empty?128:0);
                Console.WriteLine($"jagged {label} {n} {clone} {seed} {links} {copies.Count} {Show(copied[0])} {Show(copied[1])} {Show(copied[4])} {Show(copied[5])}");

                foreach(var shape in new[]{new[]{n,3},new[]{2,n,3}})
                foreach(var lower in shape.Length==2
                    ? new[]{new int[2],new[]{-2,5},new[]{int.MinValue+1,int.MaxValue-2}}
                    : new[]{new int[3],new[]{4,-9,2},new[]{int.MaxValue-1,int.MinValue+1,-2}}){
                    Array Build(int delta){
                        Array a=Array.CreateInstance(typeof(T),shape,lower);
                        for(int j=0;j<a.Length;j++){
                            var point=shape.Length==2?new[]{j/3,j%3}:new[]{j/(3*n),j/3%n,j%3};
                            for(int d=0;d<point.Length;d++)point[d]+=lower[d];
                            a.SetValue(values[(j+delta)%values.Length],point);
                        }
                        return a;
                    }
                    var src=Build(0);
                    var ready=Build(1);
                    var registry=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
                    if(seed==1)registry.Add(src,ready);
                    object graph=new object[,]{{src,null},{src,Build(0)}};
                    var result=(object[,])(clone==0?graph.DeepCopyByExpressionTree(registry):graph.CloneByExpressionTree(registry));
                    if(n!=0)src.SetValue(values[^1],lower);
                    var repeated=clone==0?src.CloneByExpressionTree(registry):src.DeepCopyByExpressionTree(registry);
                    var matrixCopy=(Array)result[0,0];
                    int mask=(matrixCopy==src?1:0)|(matrixCopy==ready?2:0)|(matrixCopy==repeated?4:0)
                        |(matrixCopy==result[1,0]?8:0)|(matrixCopy==result[1,1]?16:0)|(result[0,1]==null?32:0);
                    string entries=string.Join(",",matrixCopy.Cast<T>().Select(format));
                    string sizes=string.Join("x",Enumerable.Range(0,matrixCopy.Rank).Select(matrixCopy.GetLength));
                    string start=string.Join(",",Enumerable.Range(0,matrixCopy.Rank).Select(matrixCopy.GetLowerBound));
                    string group=lower[0]==0?"rectangular":"rectangular-bounds "+start;
                    Console.WriteLine($"{group} {label} {sizes} {clone} {seed} {mask} {registry.Count} [{entries}]");
                }
            }
        }
        void Scalar<T>(string label,T[] v,Func<T,string> show=null) where T:struct{
            show??=x=>x.ToString();
            Arrays(label,v,show);
            Arrays<T?>(label+"?",[null,..v.Select(x=>(T?)x)],x=>x.HasValue?show(x.Value):"_");
        }
        Scalar<bool>("bool",[false,true],x=>x?"1":"0");
        Scalar<sbyte>("i8",[sbyte.MinValue,0,sbyte.MaxValue]);
        Scalar<byte>("u8",[0,1,byte.MaxValue]);
        Scalar<short>("i16",[short.MinValue,0,short.MaxValue]);
        Scalar<ushort>("u16",[0,1,ushort.MaxValue]);
        Scalar<int>("i32",[int.MinValue,0,int.MaxValue]);
        Scalar<uint>("u32",[0,1,uint.MaxValue]);
        Scalar<long>("i64",[long.MinValue,0,long.MaxValue]);
        Scalar<ulong>("u64",[0,1,ulong.MaxValue]);
        Scalar<char>("char",['\0','\ud800','\udead','\uffff'],x=>((ushort)x).ToString());
        Scalar<float>("f32",[-0f,BitConverter.UInt32BitsToSingle(0xffc12345),float.PositiveInfinity,float.Epsilon],
            x=>BitConverter.SingleToUInt32Bits(x).ToString("X8"));
        Scalar<double>("f64",[-0d,BitConverter.UInt64BitsToDouble(0xfff8000012345678),double.NegativeInfinity,double.Epsilon],
            x=>BitConverter.DoubleToUInt64Bits(x).ToString("X16"));
        Scalar<DateTime>("time",[DateTime.MinValue,new DateTime(42),DateTime.MaxValue],x=>x.Ticks.ToString());
        Scalar<Guid>("guid",[Guid.Empty,new Guid(Enumerable.Range(0,16).Select(i=>(byte)i).ToArray())],
            x=>Convert.ToHexString(x.ToByteArray()));
        Scalar<decimal>("dec",[decimal.MaxValue,new decimal(0,0,0,true,28),new decimal(1,2,3,true,4)],
            x=>string.Join(".",decimal.GetBits(x).Select(i=>unchecked((uint)i))));
        Arrays<string>("text",[null,"","A\0\ud800","🐝"],x=>x==null?"_":string.Join(".",x.Select(c=>(ushort)c)));
    }

    static void CopyObjects(){
        for(int clone=0;clone<2;clone++)
        for(int seed=0;seed<2;seed++)
        for(int mask=0;mask<64;mask++){
            var items=Enumerable.Range(0,6).Select(_=>new object[6]).ToArray();
            byte[] data=[(byte)mask,77];
            byte[] prior=[88,99];
            string text=new string(new char[]{'X',(char)(0xd800+mask)});
            for(int i=0;i<6;i++){
                var node=items[i];
                node[0]=items[(i+1+((mask>>i)&1))%6];
                node[1]=data;
                node[2]=text;
                node[3]=i+mask;
                node[4]=((mask>>i)&1)==0?null:(object)false;
                node[5]=items[i];
            }
            var copies=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            if(seed!=0)copies.Add(data,prior);
            object boxed=items;
            var target=(object[][])(clone==0?boxed.DeepCopyByExpressionTree(copies):boxed.CloneByExpressionTree(copies));
            data[0]=250;
            for(int i=0;i<6;i++){
                items[i][3]=999;
                var node=target[i];
                var again=clone==0?items[i].CloneByExpressionTree(copies):items[i].DeepCopyByExpressionTree(copies);
                int flags=(items.Contains(node)?1:0)|(again==node?2:0)|(node[1]==prior?4:0)
                    |(ReferenceEquals(node[2],text)?8:0)|(node[4]==null?16:0)|(node[5]==node?32:0)
                    |(node[1]==target[0][1]?64:0)|(node[4] is false?128:0);
                Console.WriteLine($"object-graph {clone} {seed} {mask} {i} {node[3]} {Array.IndexOf(target,(object[])node[0])} {flags} {((byte[])node[1])[0]}");
            }
        }
    }

    static void CopyGraphs(){
        for(int clone=0;clone<2;clone++)
        for(int seed=0;seed<2;seed++)
        for(int mask=0;mask<64;mask++){
            var items=Enumerable.Range(0,6).Select(i=>new Link{Value=i,Notify=()=>{}}).ToArray();
            for(int i=0;i<6;i++)items[i].Next=items[(i+1+((mask>>i)&1))%6];
            var copies=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            var prior=new Link{Value=100};
            if(seed!=0)copies.Add(items[0],prior);
            var target=clone==0?items.DeepCopyByExpressionTree(copies):items.CloneByExpressionTree(copies);
            for(int i=0;i<6;i++)items[i].Value=200+i;
            for(int i=0;i<6;i++){
                var node=target[i];
                var again=clone==0?items[i].CloneByExpressionTree(copies):items[i].DeepCopyByExpressionTree(copies);
                int flags=(items.Contains(node)?1:0)|(again==node?2:0)|(node==prior?4:0)|(node.Notify==null?8:0);
                Console.WriteLine($"graph {clone} {seed} {mask} {i} {node.Value} {Array.IndexOf(target,node.Next)} {flags} {copies.Count}");
            }
            copies.Clear();
            if(items[0].DeepCopyByExpressionTree(copies).Value!=200)throw new InvalidDataException("Stale reference");
        }
    }

    static void Generators() {
        int[] edge=[-1473712547,212627165,57513698,481193629,877957597,873765340,-1865412259,int.MinValue,int.MaxValue];
        foreach(int seed in edge.Concat(Enumerable.Range(-32768,65536))) {
            var r=new FastRandom(seed);
            uint word=r.NextUInt();
            r.Reinitialise(seed);
            int next=r.Next();
            uint after=r.NextUInt();
            r.Reinitialise(seed);
            uint single=BitConverter.SingleToUInt32Bits(r.NextFloat());
            r.Reinitialise(seed);
            ulong real=BitConverter.DoubleToUInt64Bits(r.NextDouble());
            r.Reinitialise(seed);
            Console.WriteLine($"random {seed} {word} {next} {after} {single:X8} {real:X16} {r.NextInt()} {r.Next(0)} {r.Next(int.MaxValue)} {r.Next(int.MinValue,int.MaxValue)} {r.Next(-20,-20)} {r.Next(-2000000000,500000000)}");
        }
        foreach(int seed in edge) {
            var r=new FastRandom(seed);
            Console.WriteLine($"invalid {seed} {Error(()=>r.NextBytes(null))} {Error(()=>r.Next(int.MinValue))} {Error(()=>r.Next(1,0))} {r.NextUInt()}");
            for(int len=0;len<=128;len++) {
                byte[] bytes=new byte[len];
                r.NextBytes(bytes);
                string bits=string.Concat(Enumerable.Range(0,len%34).Select(_=>r.NextBool()?'1':'0'));
                r.Reinitialise(len);
                Console.WriteLine($"bits {seed} {len} {Convert.ToHexString(bytes)} {bits} {r.NextBool()} {r.NextUInt()}");
            }
        }
        // The inverse of the first xorshift step recovers the signed
        // seed without reflection. Compare within this CLR's own interval.
        for(int i=0;i<4096;i++){
            uint before=unchecked((uint)Environment.TickCount);
            var generator=new FastRandom();
            uint after=unchecked((uint)Environment.TickCount);
            uint word=generator.NextUInt(),d=273326509;
            uint seed=word^d^(d>>19);
            seed^=seed>>8;seed^=seed>>16;
            seed^=seed<<11;seed^=seed<<22;
            if(unchecked(seed-before)>unchecked(after-before))throw new InvalidDataException("FastRandom tick");
            Console.WriteLine($"clock {i} {word} {generator.NextUInt()}");
        }
        var fresh=new FastRandom();
        fresh.Reinitialise(1729);
        Console.WriteLine($"default {fresh.NextUInt()}");
    }

    sealed class Pieces(byte[] data,int limit,int start,bool fail) : Stream
    {
        public int Offset=start;
        public int Requests;
        public int Largest;
        public int Smallest=int.MaxValue;
        public override int Read(byte[] buffer,int offset,int count) {
            if(offset!=0 || buffer.Length!=count)throw new InvalidDataException("CLR read shape");
            Requests++;
            Largest=Math.Max(Largest,count);
            Smallest=Math.Min(Smallest,count);
            int n=Math.Min(limit,Math.Min(count,data.Length-Offset));
            if(n==0 && fail)throw new IOException("test error");
            Array.Copy(data,Offset,buffer,offset,n);
            Offset+=n;
            return n;
        }
        public override bool CanRead=>true;
        public override bool CanSeek=>false;
        public override bool CanWrite=>false;
        public override long Length=>throw new NotSupportedException();
        public override long Position {get=>throw new NotSupportedException();set=>throw new NotSupportedException();}
        public override void Flush()=>throw new NotSupportedException();
        public override long Seek(long n,SeekOrigin o)=>throw new NotSupportedException();
        public override void SetLength(long n)=>throw new NotSupportedException();
        public override void Write(byte[] data,int offset,int n)=>throw new NotSupportedException();
    }

    static void Registry(bool initialized) {
        var original=CustomSerializator.ByteArraySerializator;
        try{
            byte[] pattern=new byte[1048583];
            for(int i=0;i<pattern.Length;i++)pattern[i]=(byte)(i*151+19);
            for(int mode=0;mode<6;mode++)
            foreach(int n in new[]{0,1,2,3,7,10,15,16,17,16383,16384,16385,1048575,1048576,1048577,1048583}){
                var calls=new List<string>();
                CustomSerializator.ByteArraySerializator=mode==0?null:value=>{
                    ulong number=(ulong)value;
                    calls.Add(number.ToString("X16"));
                    if(mode==2 || mode==3 && calls.Count==1)return null;
                    if(mode==4 || mode==5 && calls.Count==2)throw new FormatException("delegate failure");
                    return new byte[]{(byte)calls.Count,(byte)(number>>32),(byte)number};
                };
                using var stream=new Pieces(pattern[..n],int.MaxValue,Math.Min(2,n),false);
                string value="-";
                var result=Error(()=>value=Convert.ToHexString(MurMurHash.MixedMurMurHash3_128_Stream(stream)));
                Console.WriteLine($"registry {initialized} {mode} {n} {result} [{value}] {stream.Offset} {stream.Requests} {stream.Smallest} {stream.Largest} [{string.Join(",",calls)}]");
            }
        }finally{CustomSerializator.ByteArraySerializator=original;}
    }

    static void Hashes() {
        Console.WriteLine($"null {Error(()=>MurMurHash.MurmurHash3(null))} {Error(()=>MurMurHash.MixedMurMurHash3_64(null))} {Error(()=>MurMurHash.MixedMurMurHash3_128(null))} {Error(()=>MurMurHash.MixedMurMurHash3_128_Stream(null))}");
        byte[] data=new byte[1048583];
        for(int i=0;i<data.Length;i++)data[i]=unchecked((byte)((i*101)^(i>>3)));
        void Print(byte[] bytes,uint seed) {
            Console.WriteLine($"hash {bytes.Length} {seed} {MurMurHash.MurmurHash3(bytes,seed):X8} {MurMurHash.MixedMurMurHash3_64(bytes):X16} {Convert.ToHexString(MurMurHash.MixedMurMurHash3_128(bytes))}");
        }
        for(int i=0;i<65536;i++)Print([(byte)i,(byte)(i>>8)],unchecked((uint)i*0x9E3779B9));
        foreach(int n in Enumerable.Range(0,513).Concat(new[]{16383,16384,16385,1048575,1048576,1048577,1048583})) {
            Print(data[..n],42);
        }
        foreach(int size in new[]{1,2,3,4,5,7,17,16383,16384,16385,1048576}) {
            foreach(int offset in new[]{0,1,2,3,4}) {
                int n=size<100?263:data.Length;
                using var stream=new Pieces(data[..n],size,offset,false);
                var hash=MurMurHash.MixedMurMurHash3_128_Stream(stream);
                if(!hash.SequenceEqual(MurMurHash.MixedMurMurHash3_128(data[offset..n])))throw new InvalidDataException("Stream differs from array");
                Console.WriteLine($"stream {size} {offset} {Convert.ToHexString(hash)} {stream.Offset}");
            }
            using var broken=new Pieces(data[..263],size,2,true);
            Console.WriteLine($"stream {size} {Error(()=>MurMurHash.MixedMurMurHash3_128_Stream(broken))} {broken.Offset}");
        }
    }

    static void Owners(){
        for(int i=0;i<4;i++){
            var owner=new BloomFilter();
            var a=new BloomFilter.Filter<string>(64);
            var b=new BloomFilter.Filter<string>(64);
            if(a.GetType().DeclaringType!=owner.GetType())throw new InvalidDataException();
            string key=new[]{"","key","ключ","🧊"}[i];
            bool before=a.Contains(key);
            a.Add(key);
            Console.WriteLine($"bloom-owner {i} {(before?1:0)} {(a.Contains(key)?1:0)} {(b.Contains(key)?1:0)}");
        }
    }

    static void Filters() {
        int calls=0;
        Filter.HashFunction h=new Filter.HashFunction(i=>{calls++;return unchecked(i*196613+1);});
        Console.WriteLine($"delegate {h.Invoke(17)} {Error(()=>h.BeginInvoke(18,null,null))} {Error(()=>h.EndInvoke(null))} {calls}");
        foreach(int cap in new[]{int.MinValue,-1,0,1,2,3,5,17,31,64,200,1024,int.MaxValue}) {
            Console.WriteLine($"capacity {cap} {Error(()=>new Filter(cap))} {Error(()=>new Filter(cap,h))}");
            foreach(int rate in new[]{int.MinValue,-1,0,1,2,int.MaxValue}) {
                Console.WriteLine($"integer {cap} {rate} {Error(()=>new Filter(cap,rate))}");
            }
        }
        var empty=new Filter(100);
        Console.WriteLine($"capacity {Error(()=>empty.Add(19))} {Error(()=>empty.Contains(19))}");
        void Test(Func<Filter> make){
            Filter f=null;
            string result=Error(()=>f=make());
            if(f==null){Console.WriteLine($"shape {result}");return;}
            calls=0;
            string line=$"shape {result} {f.Contains(19)}";
            foreach(int value in new[]{int.MinValue,-1,0,1,2,19,19,int.MaxValue}) {
                f.Add(value);
                if(!f.Contains(value))throw new InvalidDataException();
                line+=$" {BitConverter.DoubleToUInt64Bits(f.Truthiness):X16} {f.Contains(value^12345)}";
            }
            Console.WriteLine(line+$" {calls}");
        }
        foreach(int cap in new[]{0,1,2,3,17,64,1000}) {
            Test(()=>new Filter(cap,h));
            foreach(float rate in new[]{float.NaN,float.NegativeInfinity,-1f,0f,float.Epsilon,1e-20f,0.001f,0.025f,0.5f,0.999f,1f,float.PositiveInfinity}) {
                Test(()=>new Filter(cap,rate,h));
                foreach(int m in new[]{-1,0,1,31,32,63,64,65,191})
                foreach(int k in new[]{-1,0,1,2,7,33})Test(()=>new Filter(cap,rate,h,m,k));
            }
        }
    }

    sealed class Key(int value,List<char> calls){
        public int Value=>value;
        public override int GetHashCode(){
            calls.Add('P');
            if(value==-2)throw new FormatException("primary");
            return unchecked(value*177013-192);
        }
    }

    static void Custom(){
        var calls=new List<char>();
        int Secondary(Key item){
            calls.Add('S');
            if(item.Value==-3)throw new OverflowException("secondary");
            return unchecked(item.Value*39997+11);
        }
        foreach(int cap in new[]{-1,0,1,2,17,100,int.MaxValue})
        foreach(int mode in Enumerable.Range(0,6))
        foreach(bool custom in new[]{false,true}){
            BloomFilter.Filter<Key>.HashFunction step=custom?Secondary:null;
            BloomFilter.Filter<Key> filter=null;
            string result=Error(()=>filter=mode switch{
                0=>new BloomFilter.Filter<Key>(cap),
                1=>new BloomFilter.Filter<Key>(cap,step),
                2=>new BloomFilter.Filter<Key>(cap,0.07f,step),
                3=>new BloomFilter.Filter<Key>(cap,0.5f,step,67,0),
                4=>new BloomFilter.Filter<Key>(cap,float.NaN,step,67,5),
                _=>new BloomFilter.Filter<Key>(cap,0.25f,step,0,1),
            });
            Console.WriteLine($"custom {cap} {mode} {custom} {result}");
            if(filter==null)continue;
            foreach(int? v in new int?[]{null,-2,-3,19,-2,0,1,19,int.MinValue,int.MaxValue,-3,null}){
                Key key=v is int i?new Key(i,calls):null;
                calls.Clear();
                string read(){
                    bool present=false;
                    var error=Error(()=>present=filter.Contains(key));
                    return error=="ok"?present.ToString():error;
                }
                var before=read();
                var add=Error(()=>filter.Add(key));
                var after=read();
                Console.WriteLine($"callback {cap} {mode} {v?.ToString()??"null"} {before} {add} {after} {BitConverter.DoubleToUInt64Bits(filter.Truthiness):X16} [{string.Concat(calls)}]");
            }
        }
        var ints=new Filter(100);
        foreach(int n in new[]{int.MinValue,-1,0,1,19,int.MaxValue}){
            Console.WriteLine($"callback int {n} {Error(()=>ints.Add(n))} {Error(()=>ints.Contains(n))}");
        }
        var strings=new BloomFilter.Filter<string>(29);
        Console.WriteLine($"callback string {Error(()=>strings.Add(null))} {Error(()=>strings.Contains(null))}");
        const System.Reflection.BindingFlags f=System.Reflection.BindingFlags.Instance|System.Reflection.BindingFlags.NonPublic;
        var secondary=(BloomFilter.Filter<string>.HashFunction)strings.GetType().GetField("getHashSecondary",f)!.GetValue(strings)!;
        for(int i=0;i<=65535;i++){
            string key=new string(new[]{(char)i,'X',(char)(65535-i),'\\'});
            Console.WriteLine($"utf16 {i} {secondary(key)}");
        }
    }

    internal static void Allocations() {
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        foreach(int n in new[]{0,1,16,1024,1048576}) {
            byte[] data=new byte[n];
            using var stream=new MemoryStream(data);
            long allocation=0;
            for(int j=0;j<10;j++) {
                stream.Position=0;
                long start=GC.GetAllocatedBytesForCurrentThread();
                var h=MurMurHash.MixedMurMurHash3_128_Stream(stream);
                allocation=GC.GetAllocatedBytesForCurrentThread()-start;
                if(!h.SequenceEqual(MurMurHash.MixedMurMurHash3_128(data)))throw new InvalidDataException("Stream differs from array");
            }
            Console.WriteLine($"stream n={n} allocated={allocation}");
        }
    }

    internal static void HnswLevels() {
        var graph = typeof(FastRandom).Assembly.GetType("DBreeze.HNSW.SmallWorld`2+Graph", true)!
            .MakeGenericType(typeof(float[]), typeof(float));
        var level = graph.GetMethod("RandomLevel",
            System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static)!
            .CreateDelegate<Func<FastRandom,double,int>>();
        var samples = new FastRandom(42);
        var levels = new FastRandom(42);
        double lambda = 1.0 / Math.Log(15);
        for (int i = 0; i < 4096; ++i)
            Console.WriteLine($"hnsw {i} {BitConverter.DoubleToUInt64Bits(samples.NextDouble()):X16} {level(levels, lambda)}");
    }

    internal static void Run() {
        Registry(false);
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        Registry(true);
        Generators();
#if !DBREEZE_144
        CopyGraphs();
        CopyObjects();
        CopyArrays();
#endif
        Hashes();
        Owners();
        Filters();
        Custom();
    }
}
