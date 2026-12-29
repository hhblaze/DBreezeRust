"""Time the public tokenize APIs in independent processes on Windows."""
import csv
from pathlib import Path
import os
import subprocess
import sys
import time

SAMPLES = {
    "ascii": "A brass pump seal for unit C-02. Open the inlet valve. Lot ref_A1 v1.2. ",
    "ru_en": "Насос C-02. Стальной корпус и ёмкость. Brass pump seal for unit GF-7. ",
    "western": "Straße und Größe in München. L'été à Paris. Élève, café, naïve, façade, São Paulo. ",
    "combining": "Cafe\u0301, Mu\u0308nchen, re\u0301sume\u0301, de\u0301ja\u0300 vu. Е\u0308лка и и\u0306огурт. ",
    "world": "北京大学 東京ポンプ 한글 العربية हिन्दी भाषाไทย Ελληνικά Київ ١٢٣ 𐐀𐐨. ",
}


def python_worker(path, repeats, profile):
    from dbreeze import tokenize
    text = Path(path).read_text(encoding="utf-8")
    n = len(tokenize(text))
    for _ in range(3):
        assert len(tokenize(text)) == n
    if profile:
        import tracemalloc
        tracemalloc.start()
    start = time.perf_counter_ns()
    for _ in range(repeats):
        count = len(tokenize(text))
        assert count == n
    elapsed = time.perf_counter_ns() - start
    peak = tracemalloc.get_traced_memory()[1] if profile else 0
    # A Windows venv launcher is a different process from the interpreter.
    # Ask Windows about the current interpreter after stopping the clock.
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "insert-check"))
    from draft_bench import memory
    from types import SimpleNamespace
    working_set = memory(SimpleNamespace(_handle=-1)).peakws
    print(n, elapsed, peak, working_set, sep=",")


def run(root, repeats=12, trials=6):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "insert-check"))
    from draft_bench import memory

    def trial(api, build, source, profile):
        if api == "python":
            app = [root / build / "venv/Scripts/python.exe", "-B", __file__, "worker"]
        elif api == "rust":
            app = [root / build / ("meter.exe" if profile else "probe.exe")]
        else:
            app = ["dotnet", root / build / "net/bin/Probe/release/Probe.dll"]
        cmd = [*app, source, str(1 if profile else repeats), str(int(profile))]
        with subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True,
                              env=dict(os.environ, DOTNET_TieredCompilation="0")) as p:
            line, _ = p.communicate(timeout=120)
            if p.returncode:
                raise RuntimeError(cmd)
            working_set = memory(p).peakws
        count, elapsed, allocated, *worker = map(int, line.strip().split(","))
        if api == "python":
            working_set, = worker
        return count, elapsed, allocated, working_set

    with (root / "tokens.csv").open("w", newline="", encoding="ascii") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["api", "profile", "sample", "trial", "input_bytes", "tokens",
                         "calls", "ns", "allocation_bytes", "peak_working_set_bytes"])
        for sample, piece in SAMPLES.items():
            source = root / (sample + ".txt")
            source.write_bytes(piece.encode() * (262144 // len(piece.encode())))
            for api in ("rust", "net8", "python"):
                meters = {b: trial(api, b, source, True) for b in ("before", "after")}
                for i in range(trials):
                    for build in (reversed(meters) if i % 2 else meters):
                        count, elapsed, _, peak = trial(api, build, source, False)
                        assert count == meters[build][0]
                        writer.writerow([api, build, sample, i+1, source.stat().st_size,
                                         count, repeats, elapsed, meters[build][2], peak])
                        f.flush()
                print("PASS", api, sample, flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "worker":
        python_worker(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))
    else:
        run(Path(sys.argv[1]).resolve())
