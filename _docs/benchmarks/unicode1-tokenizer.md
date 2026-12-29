# Unicode1 tokenization in DBreeze

29 December 2026, Windows x64. These measurements cover calls to the public tokenizer on strings already in memory. They exclude indexing, I/O, commits, ranking and vector operations. The two profiles produce different terms. A faster tokenizer that drops input can produce fewer searchable documents.

On the Russian and English sample Unicode1 doubled throughput in Rust, increased it by 5.83× in .NET 8 and by 1.65× through CPython. On mixed scripts the new tokenizer emitted five times as many tokens. The Rust rate was within 1% of the original. Python took longer to return the larger list of Unicode strings. These are end-to-end Python API measurements, without attribution to individual conversion steps.

## Returned tokens per call

| Input | Previous profile | Unicode1 |
|---|---:|---:|
| ASCII technical | 50,960 | 50,960 |
| Russian and English | 32,424 | 32,424 |
| Western European | 57,330 | 40,950 |
| Decomposed accents | 38,962 | 28,336 |
| Mixed scripts | 3,882 | 19,410 |

The previous implementation split München into two fragments and discarded 東京. Unicode1 preserves each as a single term. Full default case folding maps Straße and STRASSE to strasse, while diacritics distinguish café from cafe. The inputs in each comparison are identical.

## Throughput

MiB of original UTF-8 input per second. Each value divides the total size of 12 inputs by the median elapsed time of six timed runs. The ratio is Unicode1 divided by the previous rate.

| Input | API | Previous MiB/s | Unicode1 MiB/s | Ratio |
|---|---|---:|---:|---:|
| ASCII technical | .NET 8 | 7.74 | 61.45 | 7.94× |
| ASCII technical | Rust | 27.24 | 51.69 | 1.90× |
| ASCII technical | CPython 3.13 | 23.54 | 40.27 | 1.71× |
| Russian and English | .NET 8 | 12.20 | 71.12 | 5.83× |
| Russian and English | Rust | 34.67 | 69.78 | 2.01× |
| Russian and English | CPython 3.13 | 26.29 | 43.44 | 1.65× |
| Western European | .NET 8 | 6.66 | 41.00 | 6.16× |
| Western European | Rust | 27.86 | 42.18 | 1.51× |
| Western European | CPython 3.13 | 24.38 | 28.24 | 1.16× |
| Decomposed accents | .NET 8 | 9.67 | 26.67 | 2.76× |
| Decomposed accents | Rust | 35.78 | 39.99 | 1.12× |
| Decomposed accents | CPython 3.13 | 27.39 | 28.69 | 1.05× |
| Mixed scripts | .NET 8 | 88.58 | 103.89 | 1.17× |
| Mixed scripts | Rust | 86.76 | 86.56 | 1.00× |
| Mixed scripts | CPython 3.13 | 79.00 | 45.32 | 0.57× |

## Memory

The first pair of columns uses different metrics by runtime and should be compared **within one API only**. Rust counts requested bytes for alloc, alloc_zeroed and realloc through the global allocator. .NET counts managed bytes allocated on the calling thread. Python reports the peak traced Python heap above the starting point for one call. It does not count the native Rust heap. Separate, single-call measurement processes keep instrumentation outside the throughput loop.

The last two columns show the median Windows peak working set of the six timing processes. These include startup, input, returned strings, runtime and allocator overhead. The Python probe reads its own process counters to avoid measuring the virtual environment launcher. The embedded Unicode1 data occupies 146,277 bytes in each engine binary before compression.

| Input | API | Previous KiB | Unicode1 KiB | Previous peak MiB | Unicode1 peak MiB |
|---|---|---:|---:|---:|---:|
| ASCII technical | .NET 8 | 14,390.2 | 3,015.0 | 78.76 | 38.05 |
| ASCII technical | Rust | 3,470.0 | 3,267.4 | 7.03 | 7.02 |
| ASCII technical | CPython 3.13 | 2,484.8 | 2,484.8 | 20.95 | 21.06 |
| Russian and English | .NET 8 | 9,146.3 | 1,821.1 | 65.23 | 38.36 |
| Russian and English | Rust | 1,958.1 | 1,752.3 | 5.75 | 5.77 |
| Russian and English | CPython 3.13 | 1,992.3 | 1,992.3 | 21.06 | 20.85 |
| Western European | .NET 8 | 15,623.6 | 2,666.9 | 78.17 | 38.61 |
| Western European | Rust | 3,519.8 | 3,311.8 | 7.28 | 7.01 |
| Western European | CPython 3.13 | 1,975.6 | 2,244.9 | 20.73 | 21.03 |
| Decomposed accents | .NET 8 | 11,325.4 | 1,674.9 | 73.85 | 35.56 |
| Decomposed accents | Rust | 3,431.6 | 1,746.9 | 6.59 | 5.68 |
| Decomposed accents | CPython 3.13 | 1,594.7 | 1,909.5 | 20.75 | 20.84 |
| Mixed scripts | .NET 8 | 1,452.0 | 1,331.4 | 38.49 | 33.46 |
| Mixed scripts | Rust | 222.2 | 1,770.9 | 4.58 | 5.59 |
| Mixed scripts | CPython 3.13 | 261.7 | 1,444.5 | 20.92 | 20.94 |

## Reproduce

Use adjacent DBreeze and DBreezeRust checkouts, .NET SDKs and runtimes for net8.0 and net11.0, rustc 1.101.0, standard CPython 3.13 x64 with maturin, and cached Cargo dependencies. Download UnicodeData.txt, CaseFolding.txt, DerivedNormalizationProps.txt and NormalizationTest.txt from the [Unicode 17.0 database](https://www.unicode.org/Public/17.0.0/ucd/). The [generator](../../tools/unicode1/generate.py) checks their hashes and verifies the checked-in table copies. Normal builds do not need the generator or the Unicode source files.

Run [the test and measurement script](../../tools/unicode1/run.ps1) from DBreezeRust. Pass the previous net8.0 DLL, the directory of the extracted Windows Rust ZIP and the previous CPython wheel to compare the same builds. Omit those three parameters to run only correctness checks. Keep release archives apart from temporary benchmark outputs.

```powershell
./tools/unicode1/run.ps1 -Ucd ./ucd -Python python `
    -PreviousDll ./baseline/net8.0/DBreeze.dll `
    -PreviousRust ./baseline/windows `
    -PreviousWheel ./baseline/dbreeze-0.1.0-cp313-cp313-win_amd64.whl
```

[Raw observations](unicode1-tokenizer-samples.csv) contain all 180 timings with counts, input lengths and peak working sets. Each process warms four calls before measuring. Runs alternate the order of the previous and current Release builds. The [input corpus](../../tools/unicode1/measure.py) repeats each sample to approximately 256 KiB. .NET tiered compilation was disabled. The comparison used the earlier local release preparation and working builds with the same version numbers. The previous archives remain separate.

| Measured file | SHA-256 before | SHA-256 after |
|---|---|---|
| Rust rlib | 967056A96C231F6BC642DFA39A37743AC65BFFE7C63A0428E2BB3D7F149F04E5 | 88967FA6EB68B138A6B64914B23DDE62DE16EF5D5EDE67F455E020BA407C6482 |
| .NET 8 DLL | BBBEF70CEF58A911D8C430EC7C482B8185ABBA13F54A11C23FDED09AF33286E6 | 3349049E9EEAD7E71EDD94BF58F97B9A5D19862E46B291C22763F0F114531A4D |
| CPython wheel | 4F15A16792EF310F8CD1925B2A5DCF03AFBDF0963E2F0E08189D2C5087458EA9 | 7AF0506BB378DC9696EA50986CA933A318E02D6543C5FC5A527165C139649E3C |
