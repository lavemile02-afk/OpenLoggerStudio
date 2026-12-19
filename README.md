# Open Logger Studio

Desktop application for reading, configuring and processing data loggers (Rust and Tauri).

Status: opens files and reads loggers through extensions installed by the user, draws the data
and exports it, in a window or from the command line. OLS reads no format of its own. Nothing
has been tried on a real device yet.

## Repository rules

- No personal data, hard-coded user paths, device serial numbers or site names.
- No real logger files or captures. Tests read them from a local folder outside the repository.
- No binaries or source code copied from third-party software, no keys or credentials.
- The application works offline.

## Prerequisites

- Rust through rustup (the version is pinned in `rust-toolchain.toml`).
- Node 24 and npm.
- `cargo install cargo-deny --version 0.22.3 --locked`
- Windows: Visual Studio Build Tools with the C++ workload, and WebView2.
- Arch-based Linux (not verified yet): `base-devel curl wget file openssl webkit2gtk-4.1 libappindicator-gtk3 librsvg xdotool`

## Build

    cargo build

The window needs the built interface (`cd ui && npm ci && npm run build`).

## Run

    cargo run --release -p openloggerstudio -- [file]
    cargo run --release -p openloggerstudio-cli -- --help

## Package (Windows)

    cd crates/app && ../../ui/node_modules/.bin/tauri build

The installer is written to `target/release/bundle/nsis/`. The first build downloads the
NSIS tool. The installer does not download WebView2.

## Verify

    cargo verify

Checks and builds the interface, then runs formatting, Clippy, tests, the dependency audit and the offline
checks. The first run downloads the npm packages.
The dependency audit downloads the RustSec advisory database, so it needs a connection.
The offline checks cover Rust crates, `std::net` sockets, the Tauri configuration and the
interface sources. The code of npm packages is not inspected.

## Documentation

See [archive format](docs/archive-format.md), [working offline](docs/offline.md),
[performance](docs/performance.md), [mock-up results](docs/mockup-results.md),
[conventions](docs/conventions.md), [decisions](docs/decisions.md) and
[dependencies](docs/dependencies.md). The extension contract is `platform/wit/driver.wit`.

## License

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT license](LICENSE-MIT), at your option.
