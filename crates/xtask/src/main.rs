//! Repository maintenance tasks. `cargo verify` runs every local check.

mod offline;

use std::env;
use std::path::Path;
use std::process::{Command, ExitCode};

/// Checks run by `verify`, in order: label, then arguments passed to cargo.
const CHECKS: &[(&str, &[&str])] = &[
    ("format", &["fmt", "--all", "--check"]),
    (
        // Also rejects `std::net` sockets (see clippy.toml).
        "lints",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ],
    ),
    ("tests", &["test", "--workspace", "--locked"]),
    (
        "dependency audit",
        &[
            "deny",
            "--locked",
            "check",
            "advisories",
            "licenses",
            "sources",
        ],
    ),
    // Network crates are banned in deny.toml.
    ("no network crates", &["deny", "--locked", "check", "bans"]),
];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["verify"] => verify(),
        ["example"] => example(),
        _ => {
            eprintln!("usage: cargo verify, or cargo run -p xtask -- example");
            ExitCode::from(2)
        }
    }
}

/// Builds the Rust example driver into `target/example-extension`, ready to
/// install from the application.
fn example() -> ExitCode {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let platform = root.join("platform");
    let built = Command::new(cargo)
        .args(["build", "--release", "--locked"])
        .args(["--package", "driver-example", "--target", "wasm32-wasip2"])
        .current_dir(&platform)
        .status()
        .is_ok_and(|status| status.success());
    let output = root.join("target/example-extension");
    let component = platform.join("target/wasm32-wasip2/release/driver_example.wasm");
    let manifest = platform.join("crates/driver-example/driver.toml");
    let copied = built
        && std::fs::create_dir_all(&output).is_ok()
        && std::fs::copy(component, output.join("driver.wasm")).is_ok()
        && std::fs::copy(manifest, output.join("driver.toml")).is_ok();
    if !copied {
        eprintln!("the example was not built");
        return ExitCode::FAILURE;
    }
    println!("example extension: {}", output.display());
    ExitCode::SUCCESS
}

/// Runs all checks, even after a failure, so that one run reports everything.
fn verify() -> ExitCode {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut failed = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");

    // First, because compiling the application embeds the built interface.
    println!("\n== interface build: npm ci (if needed), check, build");
    if !build_interface(&root.join("ui")) {
        failed.push("interface build");
    }

    println!("\n== offline configuration");
    let problems = offline::problems(&root);
    for problem in &problems {
        eprintln!("{problem}");
    }
    if !problems.is_empty() {
        failed.push("offline configuration");
    }
    for (label, args) in CHECKS {
        println!("\n== {label}: cargo {}", args.join(" "));
        match Command::new(&cargo).args(*args).status() {
            Ok(status) if status.success() => {}
            Ok(_) => failed.push(*label),
            Err(error) => {
                eprintln!("could not start cargo: {error}");
                failed.push(*label);
            }
        }
    }

    if failed.is_empty() {
        println!("\nverify: all {} checks passed", CHECKS.len() + 2);
        ExitCode::SUCCESS
    } else {
        eprintln!("\nverify: FAILED: {}", failed.join(", "));
        ExitCode::FAILURE
    }
}

/// Builds the interface. Installing packages is the only step that needs a connection.
fn build_interface(folder: &Path) -> bool {
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let run = |args: &[&str]| match Command::new(npm).args(args).current_dir(folder).status() {
        Ok(status) => status.success(),
        Err(error) => {
            eprintln!("could not start npm: {error}");
            false
        }
    };
    (folder.join("node_modules").is_dir() || run(&["ci"]))
        && run(&["run", "check"])
        && run(&["run", "build"])
}
