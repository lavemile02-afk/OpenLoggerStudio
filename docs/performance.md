# Performance reference

First measurements, to compare later ones with. No target is enforced yet.

Date 2026-12-03. Windows 11, AMD Ryzen 9 5900X, 32 GiB, Rust 1.99.1, release build.
Times are the median of 11 runs; memory is the peak working set of the whole process, which
holds the input, the recording, the dataset and the CSV at once. The reader measured is now an
extension, so the decode and export figures predate the move to WebAssembly.

| Case | Samples | Input | CSV | Decode | To dataset | CSV export | Peak memory |
|---|---|---|---|---|---|---|---|
| Made-up file | 5 000 | 15 kB | 0.21 MB | 0.28 ms | 0.05 ms | 5.9 ms | 6 MiB |
| Made-up file | 500 000 | 1.5 MB | 21.9 MB | 26 ms | 2.0 ms | 647 ms | 118 MiB |

Reading: decoding is far inside the targets. The CSV export takes most of the time (one small
string per cell); it is the first place to look if it ever matters. Column arrays are enough
for series of this size.

## Application (phase 2)

Date 2026-12-03, same computer, WebView2 158, window of 1100 x 700, release build.
The 500,000 sample file is the made-up one (two channels, 1.5 MB).

| Measure | Target | Result |
|---|---|---|
| Launch to usable window | under 1 s | 360 to 590 ms (5 runs, development build output); 325 and 519 ms (installed package) |
| File of 500,000 samples drawn | a few seconds | 441 to 625 ms after the program starts |
| Zoom or move step (120 steps), median | fluid | 16.6 to 16.7 ms (display refresh) |
| Same, 95th percentile / worst | | 17.6 ms / 25.6 ms |
| Peak memory of the application process, 500,000 samples | | 106 MiB (web engine processes not counted) |
| Interface during a batch of 20 such files | responsive | two frames in 14 ms; cancel stops between files |

Not measured: the very first launch after a restart of the computer, Linux and macOS.

Repeat: run the application on a large file with `OLS_BENCH_OUTPUT=<report file>`: it zooms and moves,
writes the report and closes.
