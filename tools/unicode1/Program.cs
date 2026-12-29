using DBreeze.TextBM25;
using System.Diagnostics;
using System.Runtime.CompilerServices;

var text = File.ReadAllText(args[0]);
int repeats = int.Parse(args[1]);
int count = Work(text);
for (int i = 0; i < 3; i++)
    if (Work(text) != count) throw new InvalidDataException();
var timer = new Stopwatch();
long start = GC.GetAllocatedBytesForCurrentThread();
timer.Start();
for (int i = 0; i < repeats; i++)
    if (Work(text) != count) throw new InvalidDataException();
timer.Stop();
long allocated = (GC.GetAllocatedBytesForCurrentThread() - start) / repeats;
Console.WriteLine($"{count},{timer.Elapsed.Ticks * 100},{allocated}");

[MethodImpl(MethodImplOptions.NoInlining)]
static int Work(string value) => BM25.Tokenize(value).Length;
