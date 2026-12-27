using DBreeze.Utils;

// A request contains a flag and a nullable byte array. Negative response
// lengths distinguish null and the exception classes of the actual DLL.
static class GzipCases {
    internal static void Run(){
        using var input=new BinaryReader(Console.OpenStandardInput());
        using var output=new BinaryWriter(Console.OpenStandardOutput());
        int count=input.ReadInt32();
        for(int i=0;i<count;i++){
            bool inflate=input.ReadBoolean();
            int len=input.ReadInt32();
            byte[] data=len<0?null:input.ReadBytes(len);
            if(len>=0 && data.Length!=len)throw new EndOfStreamException();
            try{
                byte[] result=inflate?Compression.GZip_Decompress(data):Compression.GZip_Compress(data);
                output.Write(result?.Length??-1);
                if(result!=null)output.Write(result);
            }catch(NullReferenceException){output.Write(-2);}
             catch(ArgumentNullException){output.Write(-3);}
             catch(InvalidDataException){output.Write(-4);}
        }
    }
}
