using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.LianaTrie.Iterations;
using DBreeze.Storage;
using System.Text;

static class IterationCases {
    static int Bit(bool flag)=>flag?1:0;
    static string Hex(byte[] value)=>value==null?"-":"x"+Convert.ToHexString(value);
    static string Show(LTrieRow row,bool cache){
        string Before()=>$"{Math.Sign(row.ValueStartPointer)}:{row.ValueFullLength}";
        string initial=$"{Hex(row.Key)}:{Bit(row.Exists)}:{Bit(row.ValueIsReadOut)}:{Hex(row.Value)}:{Before()}";
        return $"{initial}:{Hex(row.GetPartialValue(0,0,cache))}:{Before()}:{Hex(row.GetFullValue(cache))}:{Before()}";
    }
    static string Collect(Func<IEnumerable<LTrieRow>> create,bool cache){
        var output=new StringBuilder();
        try{
            var rows=create();
            output.Append('C');
            using var iterator=rows.GetEnumerator();
            output.Append('I');
            while(iterator.MoveNext())output.Append('/').Append(Show(iterator.Current,cache));
            output.Append('.');
        }catch(Exception e) when (e is IndexOutOfRangeException or NullReferenceException){
            output.Append('!').Append(e.GetType().Name);
        }
        return output.ToString();
    }

    public static void Run(){
        foreach(bool disk in new[]{false,true}){
            foreach(ushort width in new ushort[]{1,2,3,4,5,6,7,8}){
                string id=(disk?"d":"m")+width;
                var cfg=MemoryIsolation.Configuration();
                if(disk)cfg.Storage=DBreezeConfiguration.eStorage.DISK;
                string path=Path.Combine(MemoryIsolation.Folder,$"{10000000+(disk?100:0)+width}");
                using var tree=new LTrie(new StorageLayer(path,new TrieSettings {POINTER_LENGTH=width},cfg)){TableName="raw"};
                Exercise(tree,id+"e",false);
                if(width==5){
                    tree.Add([1,0,1],[30]);tree.Add([2,4,7],[40,41]);
                    tree.Commit();
                    Exercise(tree,id+"s",false);
                }
                tree.Add([], [10]);tree.Add([0],[20,21]);tree.Add([0,255],null);
                tree.Add([1,0,1],[30]);tree.Add([1,0,2],[]);
                tree.Add([2,4,7],[40,41]);tree.Add([255],[50]);tree.Add([255,255],[60]);
                tree.Commit();
                Exercise(tree,id+"f",width==5);
            }
        }
    }

    static void Exercise(LTrie tree,string id,bool deep){
        bool[] both=[false,true];
        byte[][] keys=deep?[[],[0],[0,255],[1],[1,0],[1,0,1],[1,0,3],[2,4,9],[3],[255],[255,255]]:
            [[],[0],[1,0,1],[2,4,9],[255]];
        var root=(LTrieRootNode)tree.GetTrieReadNode(out _);
        foreach(bool cache in both)
        foreach(bool lazy in both)
        foreach(int route in new[]{0,1,2})
        foreach(bool reverse in both){
            string tag=$"{id}{Bit(cache)}{Bit(lazy)}{route}{(reverse?"b":"f")}";
            var f=new Forward(root,lazy);
            var b=new Backward(root,lazy);
            if(!reverse && route==0){
                Console.WriteLine($"flags {tag} {Bit(f.ReturnKeyValuePair)} {f.PrefixDeep}");
                foreach(int seed in new[]{-1,12,int.MaxValue}){
                    f.PrefixDeep=seed;
                    foreach(var key in keys){
                        f.IterateForwardStartsWith_Prefix_Helper(key,cache);
                        Console.WriteLine($"helper {tag} {seed} {Hex(key)} {f.PrefixDeep}");
                    }
                }
                try{
                    f.IterateForwardStartsWith_Prefix_Helper(null,cache);
                    throw new InvalidDataException("A null prefix must fail");
                }catch(NullReferenceException e){
                    Console.WriteLine($"helper {tag} null {e.GetType().Name} {f.PrefixDeep}");
                }
                f.ReturnKeyValuePair=lazy;
                Console.WriteLine($"toggle {tag} {Bit(f.ReturnKeyValuePair)} {Collect(()=>f.IterateForward(cache),cache)}");
                f.ReturnKeyValuePair=!lazy;
            }
            var extreme=reverse switch{
                    false=>route switch {
                        0=>f.IterateForwardForMinimal(cache),
                        1=>tree.IterateForwardForMinimal(cache,lazy),
                        _=>tree.IterateForwardForMinimal(cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardForMaximal(cache),
                        1=>tree.IterateBackwardForMaximal(cache,lazy),
                        _=>tree.IterateBackwardForMaximal(cache?root:null,lazy)
                    }
            };
            Console.WriteLine($"edge {tag} {Show(extreme,cache)}");
            void Run(string op,byte[] k=null,byte[] j=null,bool a=false,bool z=false,ulong n=0){
                IEnumerable<LTrieRow> Rows()=>op switch{
                "all"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForward(cache),
                        1=>tree.IterateForward(cache,lazy),
                        _=>tree.IterateForward(cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackward(cache),
                        1=>tree.IterateBackward(cache,lazy),
                        _=>tree.IterateBackward(cache?root:null,lazy)
                    }
                },
                "skip"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForwardSkip(n,cache),
                        1=>tree.IterateForwardSkip(n,cache,lazy),
                        _=>tree.IterateForwardSkip(n,cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardSkip(n,cache),
                        1=>tree.IterateBackwardSkip(n,cache,lazy),
                        _=>tree.IterateBackwardSkip(n,cache?root:null,lazy)
                    }
                },
                "after"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForwardSkipFrom(k,n,cache),
                        1=>tree.IterateForwardSkipFrom(k,n,cache,lazy),
                        _=>tree.IterateForwardSkipFrom(k,n,cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardSkipFrom(k,n,cache),
                        1=>tree.IterateBackwardSkipFrom(k,n,cache,lazy),
                        _=>tree.IterateBackwardSkipFrom(k,n,cache?root:null,lazy)
                    }
                },
                "start"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForwardStartFrom(k,a,cache),
                        1=>tree.IterateForwardStartFrom(k,a,cache,lazy),
                        _=>tree.IterateForwardStartFrom(k,a,cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardStartFrom(k,a,cache),
                        1=>tree.IterateBackwardStartFrom(k,a,cache,lazy),
                        _=>tree.IterateBackwardStartFrom(k,a,cache?root:null,lazy)
                    }
                },
                "range"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForwardFromTo(k,j,a,z,cache),
                        1=>tree.IterateForwardFromTo(k,j,a,z,cache,lazy),
                        _=>tree.IterateForwardFromTo(k,j,a,z,cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardFromTo(k,j,a,z,cache),
                        1=>tree.IterateBackwardFromTo(k,j,a,z,cache,lazy),
                        _=>tree.IterateBackwardFromTo(k,j,a,z,cache?root:null,lazy)
                    }
                },
                "prefix"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForwardStartsWith(k,cache),
                        1=>tree.IterateForwardStartsWith(k,cache,lazy),
                        _=>tree.IterateForwardStartsWith(k,cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardStartsWith(k,cache),
                        1=>tree.IterateBackwardStartsWith(k,cache,lazy),
                        _=>tree.IterateBackwardStartsWith(k,cache?root:null,lazy)
                    }
                },
                "closest"=>reverse switch {
                    false=>route switch {
                        0=>f.IterateForwardStartsWithClosestToPrefix(k,cache),
                        1=>tree.IterateForwardStartsWithClosestToPrefix(k,cache,lazy),
                        _=>tree.IterateForwardStartsWithClosestToPrefix(k,cache?root:null,lazy)
                    },
                    true=>route switch {
                        0=>b.IterateBackwardStartsWithClosestToPrefix(k,cache),
                        1=>tree.IterateBackwardStartsWithClosestToPrefix(k,cache,lazy),
                        _=>tree.IterateBackwardStartsWithClosestToPrefix(k,cache?root:null,lazy)
                    }
                },
                _=>throw new ArgumentException(op)
                };
                var result=Collect(Rows,cache);
                var depth=op=="closest" && !reverse && route==0?f.PrefixDeep:0;
                Console.WriteLine($"{op} {tag} {Hex(k)} {Hex(j)} {Bit(a)}{Bit(z)} {n} {depth} {result}");
            }
            Run("all");
            Run("start");Run("after");Run("prefix");Run("closest");
            Run("range");
            foreach(var key in keys){
                Run("range",null,key,true,true);
                Run("range",key,null,true,true);
            }
            foreach(ulong n in new ulong[]{0,1,7,8,ulong.MaxValue}){
                Run("skip",n:n);
                foreach(var k in keys)Run("after",k,n:n);
            }
            foreach(var k in keys){
                Run("prefix",k);
                Run("closest",k);
                foreach(bool a in both){
                    Run("start",k,a:a);
                    foreach(var j in keys)foreach(bool z in both)Run("range",k,j,a,z);
                }
            }
        }
    }
}
