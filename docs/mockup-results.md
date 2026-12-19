# Interface mock-up (step 0.7)

Historical. The mock-up commands are gone with phase 2: the Svelte side is now the application,
and `ui/solid`, `ui/shared` and `crates/app/src/data.rs` are no longer used.

One Tauri shell, the same interface written twice. The Rust side reduces the visible range to
the minimum and maximum of each pixel bucket and sends binary `f64` arrays; uPlot draws them.

Measured on Windows 11 with WebView2, release build, 1100 x 700 window, series of 500,000
synthetic points, 120 zoom and pan steps. One run each: indicative only.

| | Svelte 5 | Solid 1.9 |
|---|---|---|
| First drawing ready | 227 ms | 154 ms |
| Median step (request, draw, next frame) | 16.8 ms | 16.7 ms |
| 95th percentile | 17.5 ms | 16.8 ms |
| Worst step | 100 ms | 17 ms |
| Script size, compressed | 36 kB | 28 kB |

Both stay at the display refresh rate, so the chart criterion is met on WebView2. The gaps in
start-up and worst step come from single runs and are not treated as significant.

**Choice: Svelte** (provisional). The drawing cost is in uPlot and Rust, not in the framework.
Solid 2.0 has just been released and the stable Vite plugin only supports Solid 1.x.

Not measured: WebKitGTK (Linux) and WKWebView (macOS).

    cd ui && npm run build:solid      # or build:svelte
    cargo run --release -p openloggerstudio -- [exported.csv]

`OLS_BENCH_OUTPUT=<file>` runs the measurement and closes the window.
