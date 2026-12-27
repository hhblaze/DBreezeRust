using DBreeze.Utils;
using DBreeze.DataTypes;

static class CopyProbe{
    public static void Run(){
        foreach (bool useClone in new[] {false, true}) {
            object[] row = new object[3];
            object[][] grid = {row, null, Array.Empty<object>(), row};
            row[1] = 42;
            row[2] = grid;
            object boxed = grid;
            var context = new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
            var result = (object[][])(useClone ? boxed.CloneByExpressionTree(context)
                                               : boxed.DeepCopyByExpressionTree(context));
            row[1] = null;
            if (result == grid || result != grid.CloneByExpressionTree(context) ||
                result[0] == row || result[0] != result[3] || result[1] != null ||
                result[2].Length != 0 || result[0][0] != null ||
                !Equals(result[0][1], 42) || result[0][2] != result)
                throw new InvalidDataException("Jagged object copy lost a link or a value");
            byte[] original = {1}, replacement = {9};
            context.Add(original, replacement);
            object[][] rows = {null, Array.Empty<object>(), new object[]{original, null, original}};
            var seeded = useClone ? rows.CloneByExpressionTree(context)
                                  : rows.DeepCopyByExpressionTree(context);
            if (seeded[0] != null || seeded[1].Length != 0 || seeded[2][1] != null ||
                seeded[2][0] != replacement || seeded[2][2] != replacement)
                throw new InvalidDataException("Prebound object cells were not reused");
        }
        var shared = new Node {Name="a"};
        var parent = new Node {Name="b",Next=shared, Items=[shared,shared], Notify=()=>{}};
        shared.Next=parent;
        var copies=new Dictionary<object,object>(ReferenceEqualityComparer.Instance);
        var clone=parent.DeepCopyByExpressionTree(copies);
        Console.WriteLine($"graph {clone!=parent} {clone.Next!=shared} {clone.Next.Next==clone} {clone.Next==clone.Items[0]} {clone.Items[0]==clone.Items[1]} {clone.Notify==null}");
        Console.WriteLine($"reuse {shared.CloneByExpressionTree(copies)==clone.Next} {copies.Count}");
        var one=new object();
        object[] plain=[one,one];
        var objects=plain.DeepCopyByExpressionTree();
        Console.WriteLine($"plain {objects[0]==objects[1]} {objects[0]==one}");
        var data=new Dictionary<Node,int> {{shared,5}};
        var map=data.DeepCopyByExpressionTree();
        Console.WriteLine($"map {map.Count} {map.ContainsKey(map.Keys.First())} {map.Keys.First()!=shared}");
        Values();
    }

    public static void Values(){
        var invoke=(BloomFilter.Filter<int>.HashFunction)(x=>x+5);
        Console.WriteLine("hash "+invoke.Invoke(19));
        try {invoke.BeginInvoke(1,null,null);}catch(Exception e){Console.WriteLine("begin "+e.GetType().Name);}
        try {invoke.EndInvoke(null);}catch(Exception e){Console.WriteLine("end "+e.GetType().Name);}
        Console.WriteLine($"object {DataTypesConvertor.TYPE_OBJECT==typeof(object)} {DataTypesConvertor.ConvertValue<object>(null)==null} {DataTypesConvertor.ConvertBack<object>(null)==null}");
        foreach(Action call in new Action[]{()=>DataTypesConvertor.ConvertKey<object>(1),()=>DataTypesConvertor.ConvertValue<object>(1),()=>DataTypesConvertor.ConvertBack<object>([1])}){
            try{call();throw new InvalidDataException("Object conversion succeeded");}
            catch(DBreeze.Exceptions.DBreezeException e){Console.WriteLine(e.Message);}
        }
    }
    sealed class Node {
        public string Name;
        public Node Next;
        public Node[] Items;
        public Action Notify;
    }
}
