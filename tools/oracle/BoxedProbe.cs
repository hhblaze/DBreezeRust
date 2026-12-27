using DBreeze;
using DBreeze.DataTypes;
using DBreeze.Exceptions;
using DBreeze.Objects;
using DBreeze.Utils;
using System.Buffers.Binary;
using System.Text;
using B=DBreeze.Utils.BytesProcessing;

static class BoxedProbe {
    sealed record Token(byte Id);
    enum E0:sbyte { A=3 }
    enum E1:byte { A=4 }
    enum E2:short { A=5 }
    enum E3:ushort { A=6 }
    enum E4:int { A=7 }
    enum E5:uint { A=8 }
    enum E6:long { A=9 }
    enum E7:ulong { A=10 }
    static object[] Parts()=>[
        null,
        new DbAscii((string)null),
        new DbUTF8((string)null),
        new DbUnicode((string)null),
        "",
        Array.Empty<byte>(),
        new byte[]{0,128,255},
        false,
        (bool?)true,
        '\ud800',
        (char?)'水',
        "Ж🐝\udfff",
        new DbAscii("Ж🐝"),
        new DbUTF8("Ж🐝"),
        new DbUnicode("Ж🐝"),
        "ab",
        "c",
        "a",
        "bc",
        sbyte.MaxValue,
        (sbyte?)1,
        E0.A,
        byte.MaxValue,
        (byte?)2,
        E1.A,
        short.MaxValue,
        (short?)3,
        E2.A,
        ushort.MaxValue,
        (ushort?)4,
        E3.A,
        int.MaxValue,
        (int?)5,
        E4.A,
        uint.MaxValue,
        (uint?)6,
        E5.A,
        long.MaxValue,
        (long?)7,
        E6.A,
        ulong.MaxValue,
        (ulong?)8,
        E7.A,
        DateTime.MaxValue,
        (DateTime?)new DateTime(123),
        new Guid("00112233-4455-6677-8899-aabbccddeeff"),
        new decimal(0,0,0,true,9),
        (decimal?)decimal.MinValue,
        float.MinValue,
        (float?)1.25f,
        double.MaxValue,
        (double?)1.25,
        float.NaN,
        double.PositiveInfinity,
        new object(),
        (object)1,
    ];

    public static void Run(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var body=new MemoryStream();
        int count=0;
        void Length(short n){
            count++;
            Span<byte> pair=stackalloc byte[2];
            BinaryPrimitives.WriteInt16LittleEndian(pair,n);
            body.Write(pair);
        }
        void Call(Func<byte[]> read){
            byte[] result;
            try {result=read();}
            catch(OverflowException){Length(-7);return;}
            catch(OutOfMemoryException){Length(-8);return;}
            catch(NullReferenceException){Length(-2);return;}
            catch(ArgumentOutOfRangeException){Length(-3);return;}
            catch(ArgumentException ex) when(ex.GetType()==typeof(ArgumentException)){Length(-4);return;}
            catch(DBreezeException){Length(-5);return;}
            catch(Exception ex) when(ex.GetType()==typeof(Exception)&&ex.Message=="DBreezeIndex: 1-255 is an allowed index region!"){Length(-6);return;}
            if(result==null){Length(-1);return;}
            Length(checked((short)result.Length));
            body.Write(result);
        }
        void Flush(string label){
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{body.Length}\n"));
            body.WriteTo(output);
            body.SetLength(0);
            count=0;
        }
        // Record the result and the exact callback sequence, even on failure.
        void Additional(int operation){
            var calls=new List<byte>();
            var saved=CustomSerializator.ByteArraySerializator;
            try{
                CustomSerializator.ByteArraySerializator=o=>{
                    byte id=((Token)o).Id;
                    calls.Add(id);
                    return id switch{
                        0=>null,
                        1=>Array.Empty<byte>(),
                        2=>new byte[]{0xa5,id},
                        3=>throw new ArgumentOutOfRangeException(nameof(o)),
                        4=>throw new ArgumentException(),
                        _=>throw new InvalidDataException()
                    };
                };
                void Check(object[] parts, int index=19){
                    calls.Clear();
                    switch(operation){
                        case 0: Call(()=>B.ToBytes(parts));break;
                        case 1: Call(()=>B.ToBytes(parts[0],parts[1..]));break;
                        case 2: Call(()=>B.ToIndex((byte)index,parts));break;
                        case 3: Call(()=>B.ToIndex(index,parts));break;
                    }
                    Call(calls.ToArray);
                }
                object[] values=[
                    new Token(0),new Token(1),new Token(2),new Token(3),new Token(4),
                    null,new object(),(object)1,(long?)42,"a",new byte[]{5,6},
                    new DbAscii((string)null),E5.A, (Guid?)Guid.Empty
                ];
                foreach(var a in values){
                    Check([a]);
                    if(operation>=2)Check([a],0);
                    foreach(var b in values)
                        foreach(var c in values)
                            Check([a,b,c]);
                }
                for(int n=1;n<=33;n++){
                    var sequence=new object[n];
                    for(int i=0;i<n;i++)sequence[i]=new Token((byte)(i%3));
                    Check(sequence);
                }
                var buffer=new byte[65536];
                foreach(int n in new[]{32767,32768,65536,65537,98304,131072}){
                    var large=new object[n+2];
                    Array.Fill(large,buffer,0,n);
                    large[n]=n==32767 ? new byte[65480] : Array.Empty<byte>();
                    foreach(var last in new object[]{new Token(0),new Token(2),new Token(4),null,new object()}){
                        large[^1]=last;
                        Check(large);
                    }
                }
            }finally{CustomSerializator.ByteArraySerializator=saved;}
        }
        var values=Parts();
        Call(()=>B.ToBytes((object[])null));
        Call(()=>B.ToBytes(Array.Empty<object>()));
        foreach(object first in values){
            Call(()=>B.ToBytes(new object[]{first}));
            foreach(object second in values){
                Call(()=>B.ToBytes(new object[]{first,second}));
                Call(()=>B.ToBytes(new object[]{(byte)7,first,second,(short?)8}));
            }
        }
        Additional(0);
        Flush("parts");
        foreach(object first in values){
            Call(()=>B.ToBytes(first,(object[])null));
            Call(()=>B.ToBytes(first,Array.Empty<object>()));
            foreach(object second in values){
                Call(()=>B.ToBytes(first,new object[]{second}));
                Call(()=>B.ToBytes(first,new object[]{(byte)7,second,(short?)8}));
            }
        }
        Additional(1);
        Flush("receiver");
        foreach(bool wide in new[]{false,true}){
            void Index(int number,object[] parts){
                if(wide)Call(()=>B.ToIndex(number,parts));
                else Call(()=>B.ToIndex((byte)number,parts));
            }
            for(int i=0;i<256;i++){
                Index(i,null);
                Index(i,[]);
                Index(i,[null]);
                Index(i,[(byte)i,"x",(uint?)i]);
            }
            if(wide)foreach(int i in new[]{int.MinValue,-1,256,int.MaxValue}){
                Index(i,null);
                Index(i,[null]);
            }
            foreach(object first in values){
                Index(1,[first]);
                foreach(object second in values){
                    Index(2,[first,second]);
                    Index(255,[(byte)7,first,second,(short?)8]);
                }
            }
            Additional(wide?3:2);
            Flush(wide?"int":"byte");
        }
    }

    public static void Disk(string op,string path){
        using var e=new DBreezeEngine(path);
        using var tx=e.GetTransaction();
        if(op=="create"||op=="edit"){
            object ascii=new DbAscii((string)null),utf8=new DbUTF8((string)null),unicode=new DbUnicode((string)null);
            var change=op=="edit";
            var saved=CustomSerializator.ByteArraySerializator;
            try{
                CustomSerializator.ByteArraySerializator=o=>((Token)o).Id switch{
                    0=>null,1=>Array.Empty<byte>(),2=>new byte[]{0xa5,2},
                    _=>throw new InvalidDataException()
                };
                tx.ObjectInsert("objects",new DBreezeObject<string>{NewEntity=!change,Entity=op,
                    Indexes=new List<DBreezeIndex>{
                        new(1,42){PrimaryIndex=true},
                        new(2,ascii),
                        new(3,utf8){AddPrimaryToTheEnd=false},
                        new(4,(byte)7,unicode,(short?)8),
                        new(5,change?null:ascii,"x"),
                        new(6,change?utf8:null,"y"),
                        new(7,change?unicode:"old"){AddPrimaryToTheEnd=false},
                        new(8,new Token((byte)(change?0:2)),(object)1),
                        new(9,new Token((byte)(change?1:0))){AddPrimaryToTheEnd=false},
                        new(10,(object)(long?)(change?3:-3),new Token(2)){AddPrimaryToTheEnd=false},
                    }});
                tx.Commit();
            }finally{CustomSerializator.ByteArraySerializator=saved;}
        }else if(op!="read")throw new ArgumentException(op);
        foreach(var row in tx.SelectForward<byte[],byte[]>("objects"))
            Console.WriteLine($"{Convert.ToHexString(row.Key)} {row.ObjectGet<string>().Entity}");
    }
    public static void Allocations(){
        using var e=new DBreezeEngine(MemoryIsolation.Configuration());
        void Sample(string label,object[] parts){
            object first=parts[0];
            object[] rest=parts[1..];
            var expected=B.ToBytes(parts);
            if(!expected.SequenceEqual(B.ToBytes(first,rest)) || !B.ToIndex(7,parts).SequenceEqual(Enumerable.Concat(new byte[]{7},expected)))
                throw new InvalidDataException(label);
            void Measure(string name,Func<byte[]> call){
                for(int trial=-1;trial<5;trial++){
                    long before=GC.GetAllocatedBytesForCurrentThread();
                    for(int i=0;i<10000;i++)GC.KeepAlive(call());
                    long delta=GC.GetAllocatedBytesForCurrentThread()-before;
                    if(trial>=0)Console.WriteLine($"{label},{name},{trial},10000,{expected.Length},{delta}");
                }
            }
            Measure("array",()=>B.ToBytes(parts));
            Measure("receiver",()=>B.ToBytes(first,rest));
            Measure("index",()=>B.ToIndex(7,parts));
        }
        Sample("tiny",[(byte)1]);
        Sample("id",[42]);
        Sample("tuple",[42,(long?)-9,true,"abcdef"]);
        Sample("scalar",[0.5,2f,new DateTime(20),7m,(byte?)88]);
        Sample("bytes",[45,Enumerable.Repeat((byte)0x5a,4096).ToArray(),"owner",999u]);
    }
}
