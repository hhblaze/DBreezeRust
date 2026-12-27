using DBreeze.Utils;
using System.Text;

// One block for each of the five public integer primitives.
static class VarintFields
{
    static IEnumerable<ulong> Edges(){
        for(int i=0;i<64;i++){
            ulong x=1UL<<i;
            yield return x-1;
            yield return x;
            yield return x+1;
            yield return ~x;
            yield return ulong.MaxValue-x+1;
        }
    }
    static IEnumerable<ulong> Inputs(){
        for(ulong n=0;n<65536;n++){
            yield return n;
            yield return ~n;
        }
        foreach(var n in Edges())yield return n;
        ulong state=17;
        for(int i=0;i<32768;i++){
            state=unchecked(state*6364136223846793005UL+1442695040888963407UL);
            yield return state;
        }
    }
    public static void Run(){
        using var output=new BufferedStream(Console.OpenStandardOutput(),1<<20);
        using var stream=new MemoryStream();
        using var writer=new BinaryWriter(stream);
        int count=0;
        void Length(short length){
            writer.Write(length);
            count++;
        }
        void Result(byte[] bytes){
            Length(checked((short)bytes.Length));
            writer.Write(bytes);
        }
        void Flush(string label){
            writer.Flush();
            output.Write(Encoding.ASCII.GetBytes($"{label}\t{count}\t{stream.Length}\n"));
            stream.WriteTo(output);
            stream.SetLength(0);
            count=0;
        }
        foreach(ulong n in Inputs())Result(Biser.GetVarintBytes(n));
        Flush("unsigned");
        foreach(ulong n in Inputs())Result(Biser.GetVarintBytes(unchecked((long)n)));
        Flush("signed");
        foreach(ulong n in Inputs())Result(BitConverter.GetBytes(Biser.DecodeZigZag(n)));
        Flush("unzig");
        foreach(ulong n in Inputs())Result(BitConverter.GetBytes(Biser.EncodeZigZag(unchecked((long)n),64)));
        foreach(ulong n in Edges()){
            void Write(int size)=>Result(BitConverter.GetBytes(Biser.EncodeZigZag(unchecked((long)n),size)));
            Write(int.MinValue);
            for(int width=-65;width<=65;width++)Write(width);
            Write(int.MaxValue);
        }
        Flush("zig");

        void Target(byte[] bytes,int limit){
            try{Result(BitConverter.GetBytes(Biser.ToTarget(bytes,limit)));}
            catch(NullReferenceException){Length(-1);}
            catch(ArgumentOutOfRangeException){Length(-2);}
            catch(ArgumentException e) when(e.GetType()==typeof(ArgumentException)){Length(-3);}
        }
        foreach(ulong n in Inputs())Target(Biser.GetVarintBytes(n),64);
        for(int i=0;i<256;i++)Target([(byte)i],64);
        for(int i=0;i<65536;i++)Target([(byte)i,(byte)(i>>8)],64);
        foreach(int limit in new[]{int.MinValue,-1,0,1,6,7,8,14,28,32,56,62,63,64,69,70,127,128,int.MaxValue}){
            Target(null,limit);
            Target([],limit);
            for(int n=0;n<=20;n++){
                foreach(byte fill in new byte[]{128,255}){
                    var data=Enumerable.Repeat(fill,n).ToArray();
                    Target(data,limit);
                    foreach(byte last in new byte[]{0,1,2,63,64,127})
                        Target([..data,last,254,13],limit);
                }
            }
        }
        Flush("target");
    }
}
