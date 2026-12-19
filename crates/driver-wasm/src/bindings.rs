//! Host bindings generated from the contract. The WIT file of the platform test
//! bench is the single source.

wasmtime::component::bindgen!({
    path: "../../platform/wit",
    world: "logger-driver",
});
