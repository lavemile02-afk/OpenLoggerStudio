# Working offline

## What enforces it

| Layer | Control | Checked by |
|---|---|---|
| Rust dependencies | network crates are banned | `deny.toml`, in `cargo verify` |
| Rust code | `std::net` sockets are refused | `clippy.toml`, in `cargo verify` |
| Window policy | everything from the application only, no inline style or script | `xtask` offline check and its tests |
| Window permissions | none: only the commands of the application | same |
| Interface sources | no remote address, no request function | same |
| Web engine (Windows) | background services off, every name unresolved, proxy to a closed port | same (presence of the switches) |

The interface never sends a file path to the program: files are chosen in system dialogs
opened by the Rust side.

## Known gap on Windows: the web engine itself

Measured on 2026-12-03 (Windows 11, WebView2 158) by listing the connections of the
application and of every process it started.

- The application process opens no connection.
- The engine's own network log holds only local addresses (`tauri.localhost`,
  `ipc.localhost`).
- One HTTPS connection to a Microsoft 365 address is still opened by the WebView2 browser
  process. It comes from the Windows account sign-in library (`oneauth.dll`), outside the
  engine's network stack, so the switches above do not reach it. Disabling the related
  engine features did not remove it.

What this connection carries was not examined.
"No network access at all" is therefore **not met on Windows**. Possible ways, none applied:
a Windows firewall rule (it would affect every program using WebView2), or a native
interface instead of a web engine.

Not measured: Linux (WebKitGTK) and macOS.

## Repeat

Start the application, then list `Get-NetTCPConnection` for its process and all its
descendants for about a minute.
