using System.Text;
using DBreeze.Utils;
using B = DBreeze.Utils.BytesProcessing;
using S = DBreeze.Utils.StringProcessing;

static class ByteProbe
{
    static string Hex(byte[] b) => b == null ? "-" : Convert.ToHexString(b);
    static string Text(string s) => s == null ? "-" : Hex(Encoding.UTF8.GetBytes(s));
    static string Flag(bool v) => v ? "1" : "0";
    static void Check<T>(T value, byte[] bytes, T decoded)
    {
        if (!EqualityComparer<T>.Default.Equals(value,decoded)) throw new InvalidDataException("roundtrip");
        Console.WriteLine("I "+Hex(bytes));
    }

    public static void Run()
    {
        ByteFields.Run();
        foreach (ulong seed in new ulong[]{0,1,127,128,255,256,32767,32768,65535,65536,2147483647,2147483648,4294967295,0x7654321089abcdef,1UL<<63,ulong.MaxValue}) {
            {
                short v = unchecked((short)seed);
                var b = v.To_2_bytes_array_LittleEndian();
                Check(v,b,b.To_Int16_LittleEndian());
                foreach (short? item in new short?[]{null,v}) {
                    b = item.To_3_bytes_array_LittleEndian();
                    Check(item,b,b.To_Int16_LittleEndian_NULL());
                }
            }
            {
                ushort v = unchecked((ushort)seed);
                var b = v.To_2_bytes_array_LittleEndian();
                Check(v,b,b.To_UInt16_LittleEndian());
                foreach (ushort? item in new ushort?[]{null,v}) {
                    b = item.To_3_bytes_array_LittleEndian();
                    Check(item,b,b.To_UInt16_LittleEndian_NULL());
                }
            }
            {
                int v = unchecked((int)seed);
                var b = v.To_4_bytes_array_LittleEndian();
                Check(v,b,b.To_Int32_LittleEndian());
                foreach (int? item in new int?[]{null,v}) {
                    b = item.To_5_bytes_array_LittleEndian();
                    Check(item,b,b.To_Int32_LittleEndian_NULL());
                }
            }
            {
                uint v = unchecked((uint)seed);
                var b = v.To_4_bytes_array_LittleEndian();
                Check(v,b,b.To_UInt32_LittleEndian());
                foreach (uint? item in new uint?[]{null,v}) {
                    b = item.To_5_bytes_array_LittleEndian();
                    Check(item,b,b.To_UInt32_LittleEndian_NULL());
                }
            }
            {
                long v = unchecked((long)seed);
                var b = v.To_8_bytes_array_LittleEndian();
                Check(v,b,b.To_Int64_LittleEndian());
                foreach (long? item in new long?[]{null,v}) {
                    b = item.To_9_bytes_array_LittleEndian();
                    Check(item,b,b.To_Int64_LittleEndian_NULL());
                }
            }
            {
                ulong v = unchecked((ulong)seed);
                var b = v.To_8_bytes_array_LittleEndian();
                Check(v,b,b.To_UInt64_LittleEndian());
                foreach (ulong? item in new ulong?[]{null,v}) {
                    b = item.To_9_bytes_array_LittleEndian();
                    Check(item,b,b.To_UInt64_LittleEndian_NULL());
                }
            }
        }
        foreach(long ticks in new long[]{0,1,630822816000000000,DateTime.MaxValue.Ticks}) {
            DateTime d=new(ticks);
            var b=d.To_8_bytes_array_zCompatibility();
            Check(d,b,b.To_DateTime_zCompatibility());
        }
        byte[][] data = [[],[0],[1],[255],[0,2],[0,0],[1,0],[255,255],[0,255,1,0],[0,0,0,0,0,3],[1,0,0,0,4,5,6,7],[0,0,0,0,0,0,0,0,3,2,1,0,255,0,4,0],
                         [0,0,0,0,0,0,0,1,3,2,1,0,255,0,4,0],Encoding.UTF8.GetBytes("Ж-周"),Enumerable.Range(0,256).Select(i=>(byte)i).ToArray()];
        foreach(var b in data) {
            Console.WriteLine($"A {Hex(b.CloneArray())} {Hex(B.Reverse(b))} {Hex(b.RemoveLeadingElement(0))} {Hex(b.Get_CRC16_AsByteArray())} {b.DynamicLength_To_UInt64_BigEndian()} {Flag(b._IfDynamicDataPointerIsEmpty())}");
            Console.WriteLine($"H {b.ToBytesString()} {b.ToBase64String()} {b.ToBytesString("")} {b.ToBytesString(":")} {b.ToBytesStringDec("_")} {Hex(b.ToHexFromByteArray().ToByteArrayFromHex())}");
            Console.WriteLine($"S {Text(b.ToAsciiString())} {Text(b.ToUTF8String())} {Text(b.ToUnicodeString())} {b.IndexOfStringInByteArray("周",Encoding.UTF8)}");
            Console.WriteLine($"D {Hex(b.BytesAction_GoOneBitDown_NoArrayGrow_BigEndian())} {Hex(b.BytesAction_GoOneBitUp_NoArrayGrow_BigEndian())} {Hex(b.BytesAction_GoOneBitUp_ArrayGrows_BigEndian())}");
            foreach(int i in new[]{0,1,2,3,4,5,6,7,8,9,16}) {
                Console.WriteLine($"P {Hex(b.BytesAction_GoUpNextByteStart_NoArrayGrow_BigEndian(i))} {Hex(b.BytesAction_GoDownNextByteStart_NoArrayGrow_BigEndian(i))} {Flag(b._IfPointerIsEmpty((ushort)i))}");
                Console.WriteLine($"L {Hex(b.EnlargeByteArray_BigEndian(i))} {Hex(b.EnlargeByteArray_LittleEndian(i))} {Hex(b.Substring(i))} {Hex(b.Substring(i,3))} {Hex(b.CopyInsideArrayCanGrow(i,[3,2]))}");
            }
            foreach(var d in data) {
                Console.WriteLine($"C {Hex(B.Concat(b,d))} {b.IndexOfByteArray(d)} {b._ByteArrayEquals_EqualityBrokenIndex(d)} {Flag(b._Equals(d))} {Flag(b.IfStringArrayStartsWith(d))} {Flag(b.IfStringArrayBiggerThen(d))} {Flag(b.IfStringArraySmallerOrEqualThen(d))} {Math.Sign(new ByteListComparer().Compare(b,d))}");
            }
        }
        foreach(var s in new string[]{null,"","abcd","汉字0123","éüßЖö","🐝ab🐝","D🐝ṳe","123456789xyz","\0abc\0"}) {
            if(s!=null){
                Console.WriteLine($"T {Hex(s.To_AsciiBytes())} {Hex(s.To_UnicodeBytes())} {Hex(s.To_UTF8Bytes())} {string.Concat(s.ReverseString().Select(c=>((ushort)c).ToString("X4")))}");
            }
            foreach(short n in new short[]{1,2,3,4,5,6,7,8,9,10,12,16}){
                foreach(bool ascii in new[]{false,true}){
                    byte[] col;
                    try{col=s.To_FixedSizeColumn(n,ascii);}
                    catch(Exception) when (n<4){Console.WriteLine("F error");continue;}
                    Console.WriteLine($"F {Hex(col)} {Text(col.From_FixedSizeColumn(ascii))}");
                }
            }
        }
        foreach (byte value in Enumerable.Range(0,256).Select(i=>(byte)i)) {
            Console.WriteLine($"B {value.ToHex()} {Hex(value.ToBitArray())}");
        }
        var values=new double[]{0.0,-0.0,-123.5,double.PositiveInfinity,double.NegativeInfinity,double.Epsilon,BitConverter.Int64BitsToDouble(0x7ff8000000000042)};
        var raw=values.DoubleArrayToByteArray();
        Console.WriteLine($"V {Hex(raw)} {Hex(raw.ByteArrayToDoubleArray().DoubleArrayToByteArray())}");
        foreach(var input in new[]{"","abc","abcd.abc","ababa.abcabc","🐝abcd"}) {
            string output=input.ReplaceMultiple(new(){["a"]="abc",["abc"]="!",["ab"]="?",["."]="...",["🐝"]="Ж"});
            Console.WriteLine($"R {Text(output)}");
        }
    }
}
