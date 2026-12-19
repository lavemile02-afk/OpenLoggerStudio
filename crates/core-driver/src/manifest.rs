//! The extension manifest (`driver.toml`) and its validation.
//!
//! The manifest is read before anything runs; OLS refuses every access it
//! does not declare (`CONTRAT-PILOTES.md` section 3). Validation here covers
//! the contract version, the normalised source link as identifier, and the
//! minimum scope of at least one read capability (decision 2026-12-15).

use serde::Deserialize;

use crate::contract::Capability;

/// The contract versions OLS accepts. An added version does not break older
/// extensions; a removal asks for a new major version.
pub const SUPPORTED_CONTRACTS: &[&str] = &["0.1"];

/// One `[[access.usb-hid]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct HidAccess {
    pub vendor_id: u16,
    pub product_ids: Vec<u16>,
}

/// One `[[access.serial]]` entry. The user chooses the port; the speeds say
/// how to open it and limit nothing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SerialAccess {
    pub baud_rates: Vec<u32>,
}

/// The devices an extension asks to reach. OLS refuses everything else.
/// Bluetooth, files and volumes are read when their services exist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Access {
    #[serde(default)]
    pub usb_hid: Vec<HidAccess>,
    #[serde(default)]
    pub serial: Vec<SerialAccess>,
}

impl Access {
    pub fn allows_hid(&self, vendor_id: u16, product_id: u16) -> bool {
        self.usb_hid
            .iter()
            .any(|entry| entry.vendor_id == vendor_id && entry.product_ids.contains(&product_id))
    }

    pub fn allows_serial(&self) -> bool {
        !self.serial.is_empty()
    }
}

/// A screen an extension brings: one self-contained HTML file beside the
/// manifest (`CONTRAT-PILOTES.md` section 1 bis).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Screen {
    pub id: String,
    pub title: String,
    pub entry: String,
}

/// A command of the screens that needs more than a name (`CONTRAT-PILOTES.md`
/// section 3).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Command {
    pub id: String,
    /// Writes to the device: OLS asks for a confirmation before each call.
    #[serde(default)]
    pub writes: bool,
}

/// Most screens one extension may declare.
const MAX_SCREENS: usize = 8;

/// A file name only: no folder, nothing hidden.
fn is_screen_file(name: &str) -> bool {
    name.ends_with(".html")
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// The content of `driver.toml`. Unknown sections are kept aside: they are checked
/// when the matching service is used.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Manifest {
    pub contract: String,
    /// The source link, normalised by [`normalize_id`] for comparison.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub license: String,
    pub capabilities: Vec<Capability>,
    /// Declarative only; OLS cannot verify it (`CONTRAT-PILOTES.md` section 2).
    #[serde(default)]
    pub writes_to_device: bool,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub access: Access,
    /// Extensions of the logger files it reads, without the dot; a folder
    /// stands for those.
    #[serde(default)]
    pub file_types: Vec<String>,
    /// Extensions of the other files it reads, named one by one: a folder
    /// usually holds exports next to its logger files.
    #[serde(default)]
    pub text_file_types: Vec<String>,
    #[serde(default)]
    pub screens: Vec<Screen>,
    #[serde(default)]
    pub commands: Vec<Command>,
}

/// Why a manifest is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// OLS does not accept this contract version.
    UnsupportedContract(String),
    /// The source link normalises to nothing.
    EmptyId,
    /// Below the minimum scope: no read capability declared.
    NoReadCapability,
    /// Too many screens, or one whose file is not a plain HTML file name.
    BadScreen,
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedContract(version) => {
                write!(formatter, "contract version {version} is not supported")
            }
            Self::EmptyId => write!(formatter, "the source link is empty"),
            Self::BadScreen => write!(formatter, "a screen is not declared as expected"),
            Self::NoReadCapability => {
                write!(
                    formatter,
                    "an extension must declare at least one read capability"
                )
            }
        }
    }
}

impl std::error::Error for ManifestError {}

/// Normalises a source link so that comparisons are stable: lowercase,
/// without the `https://` prefix, without the fragment and without the final
/// `.git` (`CONTRAT-PILOTES.md` section 9). The platform is free: any
/// repository works, and OLS follows the redirect when a repository moves.
pub fn normalize_id(link: &str) -> String {
    let lowered = link.trim().to_lowercase();
    let without_fragment: &str = lowered
        .split_once('#')
        .map_or(lowered.as_str(), |(head, _)| head);
    let without_scheme = without_fragment
        .strip_prefix("https://")
        .unwrap_or(without_fragment);
    without_scheme
        .strip_suffix(".git")
        .unwrap_or(without_scheme)
        .to_owned()
}

impl Manifest {
    /// Whether this command is declared as writing to the device.
    pub fn command_writes(&self, name: &str) -> bool {
        self.commands.iter().any(|it| it.writes && it.id == name)
    }

    /// Reads `driver.toml` content.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Checks the rules every installed extension must meet, at install time
    /// and at load time. OLS validates the declaration, not the delivered
    /// code (`CONTRAT-PILOTES.md` sections 2 and 9).
    pub fn validate(&self) -> Result<(), ManifestError> {
        if !SUPPORTED_CONTRACTS.contains(&self.contract.as_str()) {
            return Err(ManifestError::UnsupportedContract(self.contract.clone()));
        }
        if normalize_id(&self.id).is_empty() {
            return Err(ManifestError::EmptyId);
        }
        if !self.capabilities.iter().any(Capability::is_read) {
            return Err(ManifestError::NoReadCapability);
        }
        if self.screens.len() > MAX_SCREENS
            || self.screens.iter().any(|it| !is_screen_file(&it.entry))
        {
            return Err(ManifestError::BadScreen);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
contract = "0.1"
id = "https://github.com/mon-auteur/pilote-acme"
name = "Acme logger"
version = "1.2.0"
license = "MIT"
capabilities = ["status", "download", "launch", "stop", "decode"]
writes-to-device = true
models = ["Acme T1", "Acme T2"]

[[access.usb-hid]]
vendor-id = 4660
product-ids = [1]
"#;

    fn example() -> Manifest {
        Manifest::from_toml(EXAMPLE).unwrap()
    }

    #[test]
    fn the_contract_example_is_accepted() {
        let manifest = example();
        assert_eq!(manifest.validate(), Ok(()));
        assert!(manifest.writes_to_device);
        assert_eq!(manifest.models, ["Acme T1", "Acme T2"]);
        assert!(manifest.access.allows_hid(0x1234, 1));
        assert!(!manifest.access.allows_hid(0x1234, 2));
        assert!(!manifest.access.allows_serial());
    }

    #[test]
    fn links_normalise_to_one_identifier() {
        assert_eq!(
            normalize_id("https://github.com/Mon-Auteur/Pilote"),
            normalize_id("github.com/mon-auteur/pilote.git")
        );
        assert_eq!(
            normalize_id("https://github.com/mon-auteur/pilote#readme"),
            "github.com/mon-auteur/pilote"
        );
        assert_eq!(
            normalize_id("  HTTPS://GitLab.COM/a/b.git "),
            "gitlab.com/a/b"
        );
    }

    #[test]
    fn an_unknown_contract_version_is_refused() {
        let mut manifest = example();
        manifest.contract = String::from("0.9");
        assert_eq!(
            manifest.validate(),
            Err(ManifestError::UnsupportedContract(String::from("0.9")))
        );
    }

    #[test]
    fn an_empty_link_is_refused() {
        let mut manifest = example();
        manifest.id = String::from("https://");
        assert_eq!(manifest.validate(), Err(ManifestError::EmptyId));
    }

    #[test]
    fn a_screen_is_a_plain_html_file_name() {
        let mut manifest = example();
        for (entry, accepted) in [
            ("main.html", true),
            ("../main.html", false),
            ("ui/main.html", false),
            (".main.html", false),
            ("main.js", false),
        ] {
            manifest.screens = vec![Screen {
                id: "main".to_owned(),
                title: "Main".to_owned(),
                entry: entry.to_owned(),
            }];
            assert_eq!(manifest.validate().is_ok(), accepted, "{entry}");
        }
    }

    #[test]
    fn only_a_declared_writing_command_is_said_to_write() {
        let text = format!(
            "{EXAMPLE}\n[[commands]]\nid = \"set\"\nwrites = true\n[[commands]]\nid = \"get\"\n"
        );
        let manifest = Manifest::from_toml(&text).unwrap();
        assert!(manifest.command_writes("set"));
        assert!(!manifest.command_writes("get"));
        assert!(!manifest.command_writes("other"));
    }

    #[test]
    fn no_read_capability_is_refused() {
        let mut manifest = example();
        manifest.capabilities = vec![Capability::Identify, Capability::Launch];
        assert_eq!(manifest.validate(), Err(ManifestError::NoReadCapability));
    }

    #[test]
    fn status_alone_carries_the_minimum_scope() {
        let mut manifest = example();
        manifest.capabilities = vec![Capability::Status];
        assert_eq!(manifest.validate(), Ok(()));
    }
}
