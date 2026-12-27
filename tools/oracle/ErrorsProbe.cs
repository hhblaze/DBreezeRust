using DBreeze.Exceptions;
using Code=DBreeze.Exceptions.DBreezeException.eDBreezeExceptions;

static class ErrorsProbe {
    public static void Run(){
        var inner=new InvalidOperationException("test");
        void Report(string key,Func<Exception> factory){
            Exception e;
            try{e=factory();}
            catch(Exception x){Console.WriteLine($"{key} THROW {x.GetType().FullName}");return;}
            Console.WriteLine($"{key} {e.GetType().Name} {(ReferenceEquals(e.InnerException,inner)?1:0)} [{e.Message}]");
        }
        Report("empty",()=>new DBreezeException());
        Report("table",()=>new TableNotOperableException());
        Report("db-msg",()=>new DBreezeException("T{1}Ж"));
        Report("db-cause",()=>new DBreezeException("T{1}Ж",inner));
        Report("table-msg",()=>new TableNotOperableException("T{1}Ж"));
        Report("table-cause",()=>new TableNotOperableException("T{1}Ж",inner));
        Report("inner",()=>DBreezeException.Throw(inner));
        foreach(Code code in Enum.GetValues<Code>()){
            string key=$"{(int)code} {code}";
            Report(key+" default",()=>DBreezeException.Throw(code));
            Report(key+" cause",()=>DBreezeException.Throw(code,inner));
            Report(key+" message",()=>DBreezeException.Throw(code,"T{1}Ж",inner));
        }
    }
}
