//! The add-on catalog and its state (protocol 1.90, ADR-0145).

use serde::{Deserialize, Serialize};

/// `addon.list` (protocol 1.90, ADR-0145): every add-on of the built-in catalog, in
/// catalog order, then (protocol 1.170, ADR-0273 decision 10) every language pack that
/// is installed, shipped or in the language list fetched in this run, sorted by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AddOnList {
    /// The add-ons.
    pub add_ons: Vec<AddOnInfo>,
    /// Where the language list is in this run (protocol 1.170). `addon.list` never
    /// fetches it: `addon.check` does.
    #[serde(default)]
    pub language_list: LanguageListState,
}

/// The repository's language list as this run knows it (protocol 1.170, ADR-0273
/// decision 10; `addon.list`, `addon.checked`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LanguageListState {
    /// Not fetched in this run.
    #[default]
    NotFetched,
    /// `addon.check` is fetching it.
    Fetching,
    /// Fetched; its languages are in `addon.list`.
    Fetched {
        /// How many languages it lists.
        languages: u32,
    },
    /// The last fetch failed; a list fetched before it in this run is kept.
    Failed {
        /// Why.
        reason: AddOnFailReason,
    },
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// The topic `addon.checked` (protocol 1.170): the language list's state changed. One
/// state key with no object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddOnChecked {
    /// Where the list is now.
    pub language_list: LanguageListState,
}

/// One add-on of `addon.list`. Carries no path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AddOnInfo {
    /// Its id (`org.rbs.browser-engine`).
    pub id: String,
    /// What it is: `runtime` (a native library a built-in feature loads) or, from
    /// protocol 1.170, `language` (a UI language pack, ADR-0273).
    pub kind: String,
    /// Its name as Settings shows it.
    pub name: String,
    /// One sentence on what it adds.
    pub summary: String,
    /// The catalog's version; for a language, the listed version, else the installed
    /// one.
    pub version: String,
    /// The download size in bytes; `null` when there is none for this computer.
    pub size: Option<u64>,
    /// The size on disk after install in bytes; `null` when there is none for this
    /// computer.
    pub unpacked_size: Option<u64>,
    /// The catalog has a download for this computer.
    pub available: bool,
    /// Where it is.
    pub status: AddOnStatus,
}

/// Where an add-on is (`addon.list`, `addon.changed`; add-ons spec, "Status").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AddOnStatus {
    /// Not on disk (a version newer than this build's counts as not installed).
    NotInstalled,
    /// Downloading.
    Downloading {
        /// Bytes received.
        bytes: u64,
        /// Bytes expected.
        total: u64,
    },
    /// Checking the archive's hash.
    Verifying,
    /// Unpacking and moving into place.
    Installing,
    /// The catalog's version is installed.
    Installed {
        /// That version.
        version: String,
    },
    /// Only a lower version is on disk.
    UpdateAvailable {
        /// The highest lower version on disk.
        installed: String,
        /// The catalog's version.
        available: String,
    },
    /// The last install failed; Retry starts it again.
    Failed {
        /// Why.
        reason: AddOnFailReason,
    },
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// Why an add-on install failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AddOnFailReason {
    /// The download failed or stalled.
    Network,
    /// A URL or redirect was not `https` or went to a host outside the catalog's list.
    HostNotAllowed,
    /// More bytes arrived than the catalog allows.
    TooLarge,
    /// The archive's SHA-256 differs from the catalog's.
    HashMismatch,
    /// The archive broke a name, link, size or content rule.
    UnsafeArchive,
    /// Not enough free space.
    NoSpace,
    /// A file system error.
    Io,
    /// A reason this client does not know.
    #[serde(other)]
    Other,
}

/// The topic `addon.changed` (protocol 1.90): one add-on's status. The state key's
/// object is the add-on's place in the catalog; a language pack's is a number after the
/// catalog's places, given when it first appears in the run and never reused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddOnChanged {
    /// The add-on's id.
    pub id: String,
    /// Where it is now.
    pub status: AddOnStatus,
}
