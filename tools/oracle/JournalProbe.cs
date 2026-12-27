using DBreeze;
using DBreeze.LianaTrie;
using DBreeze.Storage;
using DBreeze.Transactions;
using System.Reflection;

static class JournalProbe {
    internal static readonly string[] Names=["b<&>Я\tdoc","b&lt;&amp;&gt;Я\tdoc"];
    static readonly byte[] Key=[11];
    static void Check(bool success){
        if(!success)throw new InvalidDataException("Journal mismatch");
    }
    sealed class Participant(string name, Action finish):ITransactable{
        public string TableName{get;set;}=name;
        public void ITRCommitFinished()=>finish();
        public void SingleCommit()=>throw new InvalidOperationException();
        public void SingleRollback()=>throw new InvalidOperationException();
        public void ITRCommit()=>throw new InvalidOperationException();
        public void ITRRollBack()=>throw new InvalidOperationException();
        public void ModificationThreadId(int threadId)=>throw new InvalidOperationException();
        public void TransactionIsFinished(int threadId)=>throw new InvalidOperationException();
    }
    static void Events(){
        using var engine=new DBreezeEngine(MemoryIsolation.Configuration());
        var journal=new TransactionsJournal(engine);
        try{
            var first=journal.GetTransactionNumber();
            var second=journal.GetTransactionNumber();
            var third=journal.GetTransactionNumber();
            Console.WriteLine($"ids {first} {second} {third}");
            void Register(ulong id,string name,string text)=>journal.AddTableForTransaction(id,
                new Participant(name,()=>Console.WriteLine("finish "+text)));
            Register(first,"b","b");Register(first,"a","a");Register(first,"b","duplicate");
            Register(first,"A","A"); Register(second,"c","removed");
            Register(third,"b","other");
            journal.RemoveTransactionFromDictionary(second);
            journal.FinishTransaction(second);
            journal.FinishTransaction(third);
            journal.FinishTransaction(first);
            journal.FinishTransaction(first);
            journal.RemoveTransactionFromDictionary(99);
            journal.FinishTransaction(99);
            Console.WriteLine($"next {journal.GetTransactionNumber()}");
        }finally{journal.Dispose();}
    }
    public static void Run(string mode,string folder){
        if(mode=="events"){Events();return;}
        var cfg=new DBreezeConfiguration {DBreezeDataFolderName=Path.GetFullPath(folder)};
        if(mode is "seed-legacy" or "seed-xml" or "seed-invalid" or "seed-both" || mode.StartsWith("seed-order-")){
            var path=Path.Combine(cfg.DBreezeDataFolderName,"_DBreezeTranJrnl");
            using var raw=new LTrie(new StorageLayer(path,new TrieSettings(),cfg));
            string item="<string>"+Names[1]+"</string>";
            string xml=mode=="seed-legacy"?item:"<ArrayOfString>\n"+item+"\n</ArrayOfString>";
            if(mode.StartsWith("seed-order-")){
                const string bad="<ArrayOfString><string>unfinished";
                string literal="<string>"+Names[0]+"</string>";
                string[] records=mode switch{
                    "seed-order-start"=>[bad,xml],
                    "seed-order-end"=>[xml,bad],
                    "seed-order-legacy"=>[item,bad],
                    "seed-order-after"=>[xml,item,bad],
                    "seed-order-item"=>["<ArrayOfString>"+item+"<x/></ArrayOfString>"],
                    "seed-order-repeat"=>[xml,item+literal+item,xml],
                    "seed-order-reverse"=>[item+literal],
                    "seed-order-utf8"=>[item,"<string>!</string>"+literal],
                    "seed-order-null"=>[xml,null],
                    _=>throw new ArgumentOutOfRangeException(nameof(mode))
                };
                // Insert in reverse physical order. Recovery follows the
                // transaction keys, preserving the order within each row.
                for(int i=records.Length-1;i>=0;i--){
                    byte[] data=records[i] is string text?System.Text.Encoding.UTF8.GetBytes(text):null;
                    if(mode=="seed-order-utf8" && i==1)data[8]=255;
                    raw.Add([0,0,0,0,0,0,0,(byte)(9+i)],data);
                }
                raw.Commit();
                return;
            }
            if(mode=="seed-invalid")xml="<ArrayOfString><string>unfinished";
            raw.Add([0,0,0,0,0,0,0,9],System.Text.Encoding.UTF8.GetBytes(xml));
            if(mode=="seed-both")raw.Add([0,0,0,0,0,0,0,10],System.Text.Encoding.UTF8.GetBytes(item));
            raw.Commit();
            return;
        }
        using var engine=new DBreezeEngine(cfg);
        if(mode is "overlap-old" or "overlap-new"){
            using var tx=engine.GetTransaction();
            int i=0;
            foreach(var name in new[]{"a","b","c","d"}){
                ++i;
                var row=tx.Select<int,int>(name,1);
                int expected=i+((i>2 && mode=="overlap-new")?100:0);
                Check(tx.Count(name)==1 && row.Exists && row.Value==expected);
            }
            Console.WriteLine($"verified {mode}");
            return;
        }
        if(mode=="create"){
            using var tx=engine.GetTransaction();
            tx.SynchronizeTables(Names);
            foreach(string name in Names)tx.Insert<byte[],byte[]>(name,Key,[3]);
            tx.Commit();
            return;
        }
        if(mode is "old" or "new" or "legacy" or "xml"){
            using var tx=engine.GetTransaction();
            foreach(string name in Names){
                var row=tx.Select<byte[],byte[]>(name,Key);
                bool committed=mode=="new" || (mode=="legacy" && name==Names[1]) || (mode=="xml" && name==Names[0]);
                Check(row.Exists && row.Value.SequenceEqual(new byte[]{(byte)(committed?7:3)}));
            }
            Console.WriteLine($"verified {mode}");
            return;
        }
        var journal=(TransactionsJournal)typeof(DBreezeEngine).GetField("_transactionsJournal",BindingFlags.Instance|BindingFlags.NonPublic).GetValue(engine);
        ulong number=journal.GetTransactionNumber();
        LTrie Open(string name){
            var path=engine.Scheme.GetTablePathFromTableName(name);
            var trie=new LTrie(new StorageLayer(path,new TrieSettings(),cfg)){TableName=name};
            trie.Add(Key,[7]);
            trie.ITRCommit();
            return trie;
        }
        using var first=Open(Names[0]);
        using var second=Open(Names[1]);
        void Add(LTrie t,int i){
            journal.AddTableForTransaction(number,new Participant(t.TableName,()=>{
                if(mode=="marked" && i==0)Environment.Exit(86);
                t.ITRCommitFinished();
                if(mode=="partial" && i==0)Environment.Exit(86);
            }));
        }
        Add(first,0);Add(second,1);
        if(mode=="prepared")Environment.Exit(86);
        journal.FinishTransaction(number);
        Check(mode=="commit");
    }
}
