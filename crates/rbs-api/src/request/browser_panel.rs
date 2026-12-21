//! `browser_panel.*`: a web page the user chose, such as a live chat, shown in a
//! dockable panel of the desktop app and never on air (protocol 1.174, ADR-0278).

use serde::{Deserialize, Serialize};

use super::{BrowserInputEvent, SettingField};

/// A call of the `browser_panel` namespace.
#[derive(Debug, Clone, PartialEq)]
pub enum BrowserPanelCommand {
    /// `browser_panel.list`.
    List,
    /// `browser_panel.add`.
    Add(BrowserPanelAdd),
    /// `browser_panel.edit`.
    Edit(BrowserPanelEdit),
    /// `browser_panel.remove`.
    Remove(BrowserPanelRef),
    /// `browser_panel.forget_sign_in`.
    ForgetSignIn(BrowserPanelRef),
    /// `browser_panel.reload`.
    Reload(BrowserPanelRef),
    /// `browser_panel.view`.
    View(BrowserPanelView),
    /// `browser_panel.input`.
    Input(BrowserPanelInput),
}

impl BrowserPanelCommand {
    /// The method's wire name.
    pub fn method(&self) -> &'static str {
        match self {
            Self::List => "browser_panel.list",
            Self::Add(_) => "browser_panel.add",
            Self::Edit(_) => "browser_panel.edit",
            Self::Remove(_) => "browser_panel.remove",
            Self::ForgetSignIn(_) => "browser_panel.forget_sign_in",
            Self::Reload(_) => "browser_panel.reload",
            Self::View(_) => "browser_panel.view",
            Self::Input(_) => "browser_panel.input",
        }
    }

    /// True for the calls only the local user may send (ADR-0278 decision 13): they
    /// start a page, which may be signed in, or type into it.
    pub fn local_only(&self) -> bool {
        matches!(self, Self::View(_) | Self::Input(_))
    }

    /// True for the calls that could make RBS open a connection (ADR-0052 decision 4):
    /// they set an address, start a page or act in one.
    pub fn reaches_network(&self) -> bool {
        match self {
            Self::Add(_) | Self::View(_) | Self::Input(_) => true,
            Self::Edit(p) => p.url.is_some(),
            Self::List | Self::Remove(_) | Self::ForgetSignIn(_) | Self::Reload(_) => false,
        }
    }
}

/// `browser_panel.add` (protocol 1.174): a new browser panel; answers its id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BrowserPanelAdd {
    /// The panel's title, 1 to 64 characters.
    pub name: String,
    /// The page's address, `http` or `https`, at most 2048 bytes.
    pub url: String,
    /// Keep the sign-in between runs. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_signed_in: Option<bool>,
}

/// `browser_panel.edit` (protocol 1.174): changes the fields given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BrowserPanelEdit {
    /// The panel's id.
    pub id: String,
    /// A new title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A new address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Keep the sign-in between runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_signed_in: Option<bool>,
}

/// The panel a call acts on (protocol 1.174).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BrowserPanelRef {
    /// The panel's id.
    pub id: String,
}

/// `browser_panel.view` (protocol 1.174, local only): the one signal that starts and
/// stops a panel's page, and the size and scale it is laid out at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BrowserPanelView {
    /// The panel's id.
    pub id: String,
    /// The panel is open in the shown workspace: true starts its page when a slot is
    /// free, false stops it.
    pub open: bool,
    /// The panel can be seen now; false paints one frame per second.
    #[serde(default)]
    pub shown: bool,
    /// The page's width in logical pixels, 1 to 3840.
    #[serde(default = "default_width")]
    pub width: u32,
    /// The page's height in logical pixels, 1 to 2160.
    #[serde(default = "default_height")]
    pub height: u32,
    /// The display's scale factor, 1 to 4.
    #[serde(default = "one")]
    pub scale: f32,
}

fn default_width() -> u32 {
    400
}

fn default_height() -> u32 {
    600
}

fn one() -> f32 {
    1.0
}

impl BrowserPanelView {
    /// The widest page, logical pixels.
    pub const MAX_WIDTH: u32 = 3840;
    /// The tallest page, logical pixels.
    pub const MAX_HEIGHT: u32 = 2160;
    /// The largest scale factor.
    pub const MAX_SCALE: f32 = 4.0;
}

/// `browser_panel.input` (protocol 1.174, local only): events for a running panel
/// page, in page pixels, as `browser.input`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BrowserPanelInput {
    /// The panel's id.
    pub id: String,
    /// The events, in order; at most `BrowserInput::MAX_EVENTS`.
    pub events: Vec<BrowserInputEvent>,
}

/// `browser_panel.add`'s answer (protocol 1.174).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BrowserPanelAdded {
    /// The new panel's id; its panel id is `rbs.browser?id=<id>`.
    pub id: String,
}

/// Whether a panel's page runs (protocol 1.174).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BrowserPanelState {
    /// No page: the panel is not open.
    Stopped,
    /// Open, but every panel slot is taken.
    NoSlot,
    /// The browser engine is not installed.
    EngineMissing,
    /// The page runs.
    Running,
    /// The page stopped and starts again after a pause.
    Restarting,
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// One panel as `browser_panel.list` shows it (protocol 1.174). The address itself
/// is never answered: it can hold a private token (ADR-0278 decision 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BrowserPanelStatus {
    /// The panel's id.
    pub id: String,
    /// Its title.
    pub name: String,
    /// The host of its address.
    pub host: String,
    /// It keeps the sign-in between runs.
    pub keep_signed_in: bool,
    /// Whether its page runs.
    pub state: BrowserPanelState,
}

/// `browser_panel.list`'s answer (protocol 1.174).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BrowserPanelList {
    /// How many panels there can be.
    pub max: u8,
    /// How many panel pages can run at a time.
    pub running_max: u8,
    /// The panels, in the order they were added.
    pub panels: Vec<BrowserPanelStatus>,
    /// A panel's settings, in display order (the `org.rbs.panel.browser` schema).
    pub fields: Vec<SettingField>,
}
