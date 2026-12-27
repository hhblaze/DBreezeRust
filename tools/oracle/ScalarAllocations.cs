using B = DBreeze.Utils.BytesProcessing;

// Keep the array and delegate outside the measured region. A checksum
// prevents the read from being discarded. Measurements are per thread.
static class ScalarAllocations {
    public static void Run(){
        void Measure(string name,byte[] array,Func<byte[],long> read,int count){
            long expected=read(array);
            for(int trial=-1;trial<5;trial++){
                long sum=0;
                long start=GC.GetAllocatedBytesForCurrentThread();
                for(int i=0;i<count;i++)sum=unchecked(sum+read(array));
                long bytes=GC.GetAllocatedBytesForCurrentThread()-start;
                if(sum!=unchecked(expected*count))throw new InvalidDataException(name);
                if(trial>=0)Console.WriteLine($"{name} {array.Length} {trial} {count} {bytes} {expected}");
            }
        }
        foreach(int n in new[]{2,256,4096,1048576}){
            byte[] data=new byte[n];
            data[0]=(byte)'A';
            Measure("char",data,b=>B.To_Char(b),n>4096?8:10000);
        }
        Measure("char?",new byte[]{1,65,0},b=>B.To_Char_NULL(b).Value,100000);
        Measure("i32?",new byte[]{1,128,0,0,1},b=>B.To_Int32_BigEndian_NULL(b).Value,100000);
        Measure("u32?",new byte[]{1,0,0,0,1},b=>B.To_UInt32_BigEndian_NULL(b).Value,100000);
        Measure("i64?",new byte[]{1,128,0,0,0,0,0,0,1},b=>B.To_Int64_BigEndian_NULL(b).Value,100000);
        Measure("u64?",new byte[]{1,0,0,0,0,0,0,0,1},b=>(long)B.To_UInt64_BigEndian_NULL(b).Value,100000);
        Measure("date?",new byte[]{1,0,0,0,0,0,0,0,1},b=>B.To_DateTime_NULL(b).Value.Ticks,100000);
    }
}
