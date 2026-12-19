//! The application works offline: checks of the Tauri configuration and of the
//! interface sources. Rust crates are checked by `deny.toml` and `clippy.toml`.

use std::fs;
use std::path::Path;

/// The only URL allowed: Tauri's internal bridge, which does not leave the process.
const INTERNAL: &str = "http://ipc.localhost";
/// The address of the frame of an extension screen, answered by the application itself.
const SCREENS: &str = "http://olsscreen.localhost";

/// Ways for the interface to reach the network.
const FORBIDDEN: &[&str] = &[
    "http://",
    "https://",
    "ws://",
    "wss://",
    "fetch(",
    "XMLHttpRequest",
    "WebSocket",
    "EventSource",
    "sendBeacon",
];

/// Returns the forbidden items found in `text`.
fn offences(text: &str) -> Vec<&'static str> {
    let text = text.replace(INTERNAL, "").replace(SCREENS, "");
    FORBIDDEN
        .iter()
        .copied()
        .filter(|item| text.contains(item))
        .collect()
}

/// What the content security policy of the window must hold.
const POLICY: &[&str] = &[
    "\"csp\": \"default-src 'self';",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
    // Frames only show the screens of extensions.
    "frame-src olsscreen: http://olsscreen.localhost\"",
    // The installer must not download the web engine.
    "\"webviewInstallMode\": { \"type\": \"skip\" }",
];

/// Switches of the web engine (Windows) that keep its network stack from leaving the
/// computer.
const ENGINE_SWITCHES: &[&str] = &[
    "--disable-background-networking",
    "--disable-component-update",
    "--proxy-server=127.0.0.1:9",
    "--host-resolver-rules=\\\"MAP * ~NOTFOUND, EXCLUDE localhost\\\"",
    "msSmartScreenProtection",
];

fn configuration_problems(text: &str) -> Vec<String> {
    let mut found: Vec<String> = POLICY
        .iter()
        .chain(ENGINE_SWITCHES)
        .filter(|needed| !text.contains(**needed))
        .map(|needed| format!("tauri.conf.json: {needed} is missing"))
        .collect();
    for weak in ["'unsafe-inline'", "'unsafe-eval'", " * ", "devUrl"] {
        // `MAP * ` belongs to a switch that blocks names.
        if text.replace("MAP * ", "").contains(weak) {
            found.push(format!("tauri.conf.json: {weak}"));
        }
    }
    // The schema address is read by editors, never by the application; the proxy is an
    // address of this computer where nothing answers.
    let text: String = text
        .lines()
        .filter(|line| !line.contains("\"$schema\""))
        .collect();
    found.extend(
        offences(&text)
            .into_iter()
            .map(|item| format!("tauri.conf.json: {item}")),
    );
    found
}

/// Checks the workspace at `root`. Returns one line per problem.
pub fn problems(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    match fs::read_to_string(root.join("crates/app/tauri.conf.json")) {
        Ok(text) => found.extend(configuration_problems(&text)),
        Err(error) => found.push(format!("tauri.conf.json: {error}")),
    }
    // The window gets no permission: it only calls the commands of the application.
    match fs::read_to_string(root.join("crates/app/capabilities/default.json")) {
        Ok(text) if text.contains("\"permissions\": []") => {}
        Ok(_) => found.push("capabilities: the permission list must stay empty".to_owned()),
        Err(error) => found.push(format!("capabilities: {error}")),
    }
    for folder in [
        "ui/shared",
        "ui/svelte",
        "ui/solid",
        "crates/app/capabilities",
    ] {
        scan(&root.join(folder), &mut found);
    }
    found
}

fn scan(folder: &Path, found: &mut Vec<String>) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => {
            found.push(format!("{}: {error}", folder.display()));
            return;
        }
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            scan(&path, found);
            continue;
        }
        match fs::read_to_string(&path) {
            Ok(text) => report(&path, &text, found),
            Err(error) => found.push(format!("{}: {error}", path.display())),
        }
    }
}

fn report(path: &Path, text: &str, found: &mut Vec<String>) {
    for item in offences(text) {
        found.push(format!("{}: {item}", path.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_is_offline_and_a_weakened_configuration_is_not() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(problems(&root), Vec::<String>::new());
        let text = fs::read_to_string(root.join("crates/app/tauri.conf.json")).unwrap();
        for (from, to) in [
            ("object-src 'none'", "object-src *"),
            (
                "default-src 'self';",
                "default-src 'self' https://example.org;",
            ),
            ("--proxy-server=127.0.0.1:9", ""),
        ] {
            let weakened = text.replace(from, to);
            assert_ne!(weakened, text, "{from}");
            assert!(!configuration_problems(&weakened).is_empty(), "{to}");
        }
    }

    #[test]
    fn remote_access_is_reported() {
        assert_eq!(offences("fetch('x')"), vec!["fetch("]);
        assert_eq!(offences("src=\"https://example.org\""), vec!["https://"]);
        assert!(offences("connect-src ipc: http://ipc.localhost").is_empty());
    }
}
