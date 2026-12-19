# Decisions

| Date | Decision |
|---|---|
| 2026-12-03 | Desktop shell: Tauri 2. The interface framework (Svelte or Solid) is chosen after a mock-up. |
| 2026-12-03 | Name: Open Logger Studio. Binary and package name: `openloggerstudio`. |
| 2026-12-03 | Neutral core with separate drivers. |
| 2026-12-03 | Code and base interface in English; translations later. |
| 2026-12-03 | License: `MIT OR Apache-2.0`. |
| 2026-12-03 | Real logger data and captures stay outside the repository. |
| 2026-12-03 | Rust 1.99.1 pinned, Node 24, npm. |
| 2026-12-03 | Interface framework: Svelte (provisional, see `mockup-results.md`). Chart: uPlot. |
| 2026-12-03 | Tauri application identifier: `org.openloggerstudio.app` (domain availability not checked). |
| 2026-12-03 | Audit accepts BSD-3-Clause, Unicode-3.0, Zlib and MPL-2.0 in addition to MIT and Apache-2.0. |
| 2026-12-03 | Linux checks are grouped and run later; development proceeds on Windows. |
| 2026-12-03 | Units are a closed list with a dimension (`core-units`); no unit algebra. |
| 2026-12-03 | `core-model` depends on `core-units`. |
| 2026-12-03 | `Quality` stays a single value for now. |
| 2026-12-03 | Series stay columns of `f64` (measured, see `performance.md`). |
| 2026-12-03 | What is not established is refused with an error rather than guessed. |
| 2026-12-03 | Robustness tests use a small seeded generator instead of a fuzzing dependency. |
| 2026-12-03 | The repository stays private. |
| 2026-12-03 | Archive entry: magic, version, JSON header, raw bytes, SHA-256; the folder is the index (`archive-format.md`). |
| 2026-12-03 | Files are created through a temporary file and a hard link, so that nothing is replaced. |
| 2026-12-03 | Command-line commands are `open`, `export` and `batch`. |
| 2026-12-03 | Chart reduction stays the minimum and maximum of each pixel bucket (not LTTB): it never hides an extreme. |
| 2026-12-03 | The interface never sends a path: files are chosen in dialogs opened from Rust. |
| 2026-12-03 | Interface in TypeScript; its types are generated from Rust and checked by a test. |
| 2026-12-03 | Windows package: NSIS installer, per user, without a WebView2 download. |
| 2026-12-03 | The web engine runs with its network stack disabled; one connection of its sign-in library remains (`offline.md`). |
| 2026-12-03 | The current interface look is temporary. A modern, high-end look (in the spirit of Obsidian, for example) replaces it later; its design is not settled. |
| 2026-12-14 | The platform becomes open: community drivers and extensions in WebAssembly. Licence stays `MIT OR Apache-2.0`. |
| 2026-12-15 | OLS does not process raw data; it extracts. There will be no processing-only extensions: raw-data processing happens outside OLS, in R scripts for example. |
| 2026-12-15 | No communication between extensions is needed, consequence of the point above. The open question about a processing extension receiving another's series is closed: that function will not be written. |
| 2026-12-15 | Screens: heterogeneity accepted. Each extension defines its own. OLS provides a minimal base; everything else goes through the free `command` channel. |
| 2026-12-15 | Large volumes: copy in memory and file designation, both. Designation becomes mandatory above a threshold declared in the manifest. Reason: OLS must work well on low-RAM machines, so the data flow is delegated to reduce the load on the hardware. |
| 2026-12-15 | Live values: an extension may produce them, OLS leaves it the permission. The `status` capability with live values and the `subscribe`/`next-notification` mechanism stay in the contract, declared by the extension. |
| 2026-12-15 | Versioning: an update of OLS must not make already published extensions unusable. The rule binds OLS, not extension authors. |
| 2026-12-15 | Installation from a file is kept: a field computer never connected can install a driver from a file. |
| 2026-12-15 | Extension identifier: `id` is the source link, normalised. Not necessarily GitHub: any repository platform works. OLS follows the redirect when a repository is renamed or transferred, so the identifier is not hardcoded. |
| 2026-12-15 | Theme: extension screens respect the OLS theme, which may be user-customisable. A theme change in OLS changes the colours in every extension. Uniformity is guaranteed at the theme level; layout stays per extension. |
| 2026-12-15 | Platform trial built and verified end to end (host + example driver against a simulated logger on serial). Two host-side choices: resources are keyed by their 32-bit representation in host maps instead of the bindgen `with:` mapping; `time` (not `chrono`, flagged unmaintained) provides the local UTC offset. Guest-side fix: after reading an answer line, the leftover bytes of the chunk are kept for the next read, because a device may send a header and a body together. |
| 2026-12-17 | Units in `core-model` become plain text resolved through `core_units::by_id`; unknown units are displayed as they are. The known/other hybrid was considered and dropped (recommendation accepted). |
| 2026-12-17 | `driver-wasm` enters the main workspace with the start of the code work, not at the contract freeze; `platform/` stays the contract test bench. |
| 2026-12-17 | Chunked reads and file designation come after the vendor adapter step; the 256 MiB limit keeps protecting the current file path meanwhile. |
| 2026-12-17 | `driver-wasm` gives a component no WASI: imports outside the contract are traps. It keeps the sandbox of the contract (no files, network or clock) and keeps `tokio` and `socket2` out of the application. |
| 2026-12-17 | Community drivers may be written in Python (a wish of the project). `componentize-py` with `--stub-wasi` gives a component that needs no WASI, so the host stays unchanged; verified end to end (`platform/driver-example-python`). Consequences: fixed `random` sequence, about 17 MB per component, about 1 s to load on a 24-thread machine (release, parallel compilation) and 10 s on one thread. A compilation cache is to be considered before many such drivers are installed. JavaScript is not tried. |
| 2026-12-17 | No restriction on serial speeds: the user chooses the port, so a speed gives access to nothing more. The speeds of the manifest only say how to open the port. The check on devices stays. |
| 2026-12-17 | An extension installed from a file is a `driver.toml` chosen by the user with its `driver.wasm` beside it. OLS keeps its own copy and the checksum, in its application data folder; installing an identifier already present asks to remove it first. |
| 2026-12-17 | A driver may preview the samples it already knows during a download (`preview` interface). The preview is only drawn; the data kept is what `decode` makes of the archived raw bytes. |
| 2026-12-17 | Every channel of an extension has a unit (required in the contract, checked at decode). A raw signal says `counts`, a value without dimension `1`. |
| 2026-12-17 | Interface direction: the sober, dense one (one chart per channel), with folding side panels and two indicators, adapter and logger. |
| 2026-12-17 | OLS reads no format itself: files and devices are all read by extensions. An extension names the file types it reads, gives the title and warnings of the data, and lists the formats it can write for a file. Each is independent of the OLS code; the contract is all they share. |
| 2026-12-19 | A public repository is opened, starting from a single commit without the earlier history. |
