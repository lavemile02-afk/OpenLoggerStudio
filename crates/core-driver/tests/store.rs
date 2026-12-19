//! Install, list and remove, in a temporary folder.

// Helpers of a test: a failure is a failed test.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use core_driver::store::{ExtensionStore, StoreError, read_package};

const MANIFEST: &str = r#"
contract = "0.1"
id = "https://example.org/a/driver"
name = "Example"
version = "1.0.0"
capabilities = ["decode"]
"#;

fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("store-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn an_extension_is_installed_listed_and_removed() {
    let root = folder("cycle");
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("driver.toml"), MANIFEST).unwrap();
    fs::write(source.join("driver.wasm"), b"component").unwrap();

    let store = ExtensionStore::new(root.join("installed"));
    assert!(store.list().unwrap().is_empty());

    let package = read_package(&source.join("driver.toml")).unwrap();
    // Changing the source after it was shown changes nothing.
    fs::write(source.join("driver.wasm"), b"something else").unwrap();
    store.install(&package).unwrap();
    assert!(matches!(
        store.install(&package),
        Err(StoreError::AlreadyInstalled(_))
    ));

    let list = store.list().unwrap();
    let installed = list[0].as_ref().unwrap();
    assert_eq!(installed.sha256, package.sha256);
    assert_eq!(fs::read(&installed.component_path).unwrap(), b"component");

    store.remove("https://EXAMPLE.org/a/driver.git").unwrap();
    assert!(store.list().unwrap().is_empty());
    assert!(source.join("driver.wasm").exists());
}

#[test]
fn a_package_needs_its_component_and_a_valid_manifest() {
    let source = folder("refused");
    fs::write(source.join("driver.toml"), MANIFEST).unwrap();
    assert!(matches!(
        read_package(&source.join("driver.toml")),
        Err(StoreError::Io(_))
    ));
    fs::write(
        source.join("driver.toml"),
        MANIFEST.replace("decode", "stop"),
    )
    .unwrap();
    assert!(matches!(
        read_package(&source.join("driver.toml")),
        Err(StoreError::Manifest(_))
    ));
}
