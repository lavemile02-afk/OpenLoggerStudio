//! What OLS and its drivers share. Every reader of files or devices is a
//! driver: OLS holds none of its own.
//!
//! The `contract` module mirrors the WIT driver contract, the `manifest` module
//! validates `driver.toml`, and the `registry` module holds the installed
//! extensions.

pub mod contract;
pub mod manifest;
pub mod registry;
pub mod store;
pub mod transport;

/// A file to read. The name is part of the input: some formats put information there.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
}
