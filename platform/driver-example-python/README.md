# Example driver in Python

The same simulated logger and line protocol as `../crates/driver-example`.

Build with [componentize-py](https://github.com/bytecodealliance/componentize-py)
(tried with 0.26.0), from this folder:

```sh
componentize-py -d ../wit -w logger-driver componentize --stub-wasi app -o driver.wasm
```

`--stub-wasi` is required: OLS gives a component no files, network, clock or
random source. Use the `host` interface for the time.

Consequences for a Python driver:

- Python's `random` returns the same sequence at every run.
- `open`, sockets and `time.time()` stop the driver.
- The component is large (tens of megabytes), because it carries Python.
- Only pure-Python packages, or packages built for WASI, can be bundled.

Test it in the real host, with `componentize-py` installed:

```sh
cargo test -p driver-wasm -- --ignored
```

`OLS_COMPONENTIZE_PY` gives the path of the tool when it is not on `PATH`.
