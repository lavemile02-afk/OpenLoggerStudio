# Direct dependencies

| Crate or package | Used by | Why | License |
|---|---|---|---|
| `wasmtime` | `driver-wasm` | Component-model runtime for driver extensions; default features off (no cache, no WASI, no async). | Apache-2.0 WITH LLVM-exception |
| `hidapi` | `transport-hid` | USB HID access on each system; Rust backends on Windows and Linux. | MIT |
| `nusb` | `transport-usb` | Plain USB access on macOS, for HID devices the system does not present as such; pure Rust. | Apache-2.0 OR MIT |
| `serialport` | `transport-serial` | Serial port access on each system; default features off (no system library on Linux). | MPL-2.0 |
| `sha2` | `driver-wasm`, `core-archive`, `engine` | SHA-256 for archive entries, source files; a hash function should not be rewritten here. | MIT OR Apache-2.0 |
| `serde`, `serde_json` | `core-archive`, `core-driver`, `core-export`, application | Archive header, calls with the interface (JSON) and the extension manifest; already part of Tauri. | MIT OR Apache-2.0 |
| `toml` | `core-driver` | Reads the extension manifest (`driver.toml`); the format the contract fixes. | MIT OR Apache-2.0 |
| `tauri`, `tauri-build` | `openloggerstudio` | Desktop shell (decided 2026-12-03). | Apache-2.0 OR MIT |
| `@tauri-apps/api` | interface | Calls from the interface to the Rust commands. | Apache-2.0 OR MIT |
| `@tauri-apps/cli` | development | Icon generation and packaging. | Apache-2.0 OR MIT |
| `rfd` | `openloggerstudio` | System file dialogs, opened from Rust so that the window needs no file permission. | MIT |
| `ts-rs` | `openloggerstudio` | Generates the TypeScript types of the interface from the Rust types. | MIT |
| `typescript`, `svelte-check` | development | Type check of the interface. | Apache-2.0, MIT |
| `uplot` | interface | Draws large time series quickly; writing a chart library is out of scope. | MIT |
| `svelte`, `@sveltejs/vite-plugin-svelte` | interface | Chosen interface framework. | MIT |
| `solid-js`, `vite-plugin-solid` | mock-up | Kept for comparison until the choice is confirmed. | MIT |
| `vite` | development | Builds the interface. | MIT |

## Platform sub-workspace (`platform/`)

The platform trial (step 4 of the change of cap): a wasmtime host and an
example driver component, self-contained in `platform/`. Its audit uses
`platform/deny.toml`, which mirrors the acceptance list below plus
BSD-2-Clause (zstd-sys, via wasmtime's cache). `socket2` stays unbanned:
it comes with tokio's `net` feature, an unconditional dependency of
wasmtime-wasi, and the host opens no sockets itself.

| Crate | Used by | Why | License |
|---|---|---|---|
| `wit-bindgen` | `driver-example` | Generates the guest bindings of the WIT contract. | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `wasmtime` | `platform-host` | Component-model runtime: loads and calls the driver component. | Apache-2.0 WITH LLVM-exception |
| `wasmtime-wasi` | `platform-host` | WASI for the guest component: its `no_std` build imports `wasi:cli` and `wasi:io`. | Apache-2.0 WITH LLVM-exception |
| `time` | `platform-host` | Host clock service: the local UTC offset; `std` has no local time. | MIT OR Apache-2.0 |

## Licenses accepted by the audit

MIT, Apache-2.0 (also with the LLVM exception), BSD-3-Clause, Unicode-3.0, Zlib and MPL-2.0.
MPL-2.0 arrives through Tauri; it is copyleft per file, so those library files must not be
modified without publishing the changes. JavaScript licenses are not audited automatically.
