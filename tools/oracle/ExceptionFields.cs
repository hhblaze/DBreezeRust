using DBreeze.Exceptions;
using Code=DBreeze.Exceptions.DBreezeException.eDBreezeExceptions;
using Db=DBreeze.Exceptions.DBreezeException;
using Table=DBreeze.Exceptions.TableNotOperableException;

// The CLR message and cause.ToString() can contain lone UTF-16 units.
// Encoding.Unicode.GetBytes would replace them before comparison.
static class ExceptionFields {
    sealed class Rendered(string text) : Exception {
        public override string ToString()=>text;
    }

    static IEnumerable<string> Messages(){
        yield return null;
        yield return "";
        yield return "name {0} {{1}}";
        yield return "a\0b\n\r\t";
        yield return "\uD800X\uDC00";
        yield return "стол Ж 𐐷";
        for(int i=0;i<65536;i++)yield return new string((char)i,1);
    }
    static IEnumerable<Exception> Sources(){
        yield return null;
        yield return new InvalidOperationException("test");
        yield return new Rendered("Ж😀\uD800");
        yield return new Rendered("JSON {\"k\":2}");
        yield return new Rendered("T{1}Ж");
        yield return new Rendered("{{{0}}}");
        yield return new Rendered("{0,3}");
        yield return new Rendered("a\0b\r\n");
        for(int len=0,n=1;len<=8;len++,n*=3){
            for(int i=0;i<n;i++){
                var text=new char[len];
                for(int j=0,k=i;j<len;j++,k/=3)text[j]="x{}"[k%3];
                yield return new Rendered(new string(text));
            }
        }
    }
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<19);
        using var body=new MemoryStream();
        using var writer=new BinaryWriter(body);
        int count=0;
        void Record(Exception cause,Func<Exception> create){
            count++;
            Exception e;
            try{e=create();}
            catch(NullReferenceException){writer.Write((short)-1);return;}
            catch(FormatException){writer.Write((short)-2);return;}
            if(e.InnerException!=null&&!ReferenceEquals(e.InnerException,cause))throw new InvalidDataException("cause identity");
            string message=e.Message;
            writer.Write(checked((short)(2+2*message.Length)));
            writer.Write(e is Db?(byte)1:e is Table?(byte)2:throw new InvalidDataException("error class"));
            writer.Write((byte)(e.InnerException==null?0:1));
            foreach(char unit in message)writer.Write((ushort)unit);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(System.Text.Encoding.ASCII.GetBytes($"{label}\t{count}\t{body.Length}\n"));
            body.WriteTo(output);
            body.SetLength(0);
            count=0;
        }

        Record(null,()=>new Db());Flush("db");
        Record(null,()=>new Table());Flush("table");
        foreach(string value in Messages())Record(null,()=>new Db(value));
        Flush("db-message");
        foreach(string value in Messages())Record(null,()=>new Table(value));
        Flush("table-message");
        var inner=new Rendered("cause");
        foreach(string value in Messages()){
            Record(null,()=>new Db(value,null));
            Record(inner,()=>new Db(value,inner));
        }
        Flush("db-inner");
        foreach(string value in Messages()){
            Record(null,()=>new Table(value,null));
            Record(inner,()=>new Table(value,inner));
        }
        Flush("table-inner");
        var codes=Enum.GetValues<Code>().Concat(new[]{(Code)int.MinValue,(Code)(-1),(Code)50,(Code)int.MaxValue}).ToArray();
        foreach(var ex in Sources())Record(ex,()=>Db.Throw(ex));
        Flush("cause");
        foreach(var code in codes)Record(null,()=>Db.Throw(code));
        Flush("code");
        foreach(var code in codes)
            foreach(var ex in Sources().Take(code==Code.TRANSACTION_TABLE_WRITE_REGISTRATION_FAILED?int.MaxValue:8))
                Record(ex,()=>Db.Throw(code,ex));
        Flush("code-inner");
        foreach(var code in codes)
            foreach(var detail in Messages().Take(6))
                foreach(var ex in Sources().Take(8))
                    Record(ex,()=>Db.Throw(code,detail,ex));
        foreach(var ex in Sources())Record(ex,()=>Db.Throw(Code.TRANSACTION_TABLE_WRITE_REGISTRATION_FAILED,"ignored",ex));
        foreach(string value in Messages())Record(inner,()=>Db.Throw(Code.COMMIT_FAILED,value,inner));
        Flush("code-message");
    }
}
