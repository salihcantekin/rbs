//! This computer's browser panels (ADR-0278 decision 2; spec
//! `docs/specs/ui-design-system/panel-model.md`, "Browser panel").
//!
//! - [`BrowserPanels`]: the panels, in `browser-panels.toml` in the config folder.
//!   They belong to the computer, not to a scene collection or an output profile, so
//!   they stay through collection and profile switches.
//! - A panel's `url` can hold a private token: it is never logged, and nothing here
//!   formats it into an error.
//!
//! The schema of a panel's settings is [`rbs_sources::browser_panel`]. Nothing here
//! runs while no panel is defined (P13): the file is read once at start.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use rbs_sources::browser_panel::{MAX_NAME_CHARS, MAX_URL_BYTES};

const FORMAT: u32 = 1;

/// How many panels there can be (ADR-0278 decision 2).
pub const MAX_PANELS: u8 = 8;

/// How many characters a panel id has.
pub const ID_LEN: usize = 12;

/// The panel id base of a browser panel in a workspace (ADR-0278 decision 3).
pub const PANEL_BASE: &str = "rbs.browser";

/// One panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserPanel {
    /// 12 lowercase letters and digits, given by RBS.
    pub id: String,
    /// The panel's title.
    pub name: String,
    /// The page's address.
    pub url: String,
    /// Keep the page's sign-in between runs.
    #[serde(default = "yes")]
    pub keep_signed_in: bool,
    /// The kept profile's id (`browser-profiles/<profile_id>`), given by RBS; empty
    /// while the panel keeps no sign-in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile_id: String,
    /// Keys a newer build wrote, kept as they are.
    #[serde(flatten)]
    pub other: toml::Table,
}

fn yes() -> bool {
    true
}

impl BrowserPanel {
    /// Whether the values are in range.
    pub fn valid(&self) -> bool {
        is_panel_id(&self.id)
            && check_name(&self.name).is_ok()
            && check_url(&self.url).is_ok()
            && (self.profile_id.is_empty() || rbs_sources::is_profile_id(&self.profile_id))
    }

    /// The panel id that places it in a workspace: `rbs.browser?id=<id>`.
    pub fn panel_id(&self) -> String {
        format!("{PANEL_BASE}?id={}", self.id)
    }

    /// The host of its address, for lists and the title row; never the whole address.
    pub fn host(&self) -> &str {
        host_of(&self.url)
    }
}

/// Whether `id` is a browser panel id: [`ID_LEN`] lowercase ASCII letters and digits.
pub fn is_panel_id(id: &str) -> bool {
    id.len() == ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Why a name or an address is refused, in a few words that never repeat the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The name is empty after trimming.
    EmptyName,
    /// The name is longer than [`MAX_NAME_CHARS`] characters.
    LongName,
    /// The name holds a control character.
    ControlInName,
    /// The address is longer than [`MAX_URL_BYTES`] bytes.
    LongUrl,
    /// The address is not `http://` or `https://` with a host.
    Scheme,
}

impl Refused {
    /// The reason in English, for `invalid_params` (the address is never repeated).
    pub fn text(self) -> String {
        match self {
            Refused::EmptyName => "name must not be empty".into(),
            Refused::LongName => format!("name must be at most {MAX_NAME_CHARS} characters"),
            Refused::ControlInName => "name must not hold control characters".into(),
            Refused::LongUrl => format!("url must be at most {MAX_URL_BYTES} bytes"),
            Refused::Scheme => "url must start with http:// or https:// and name a host".into(),
        }
    }
}

/// A panel name: 1 to [`MAX_NAME_CHARS`] characters after trimming, no control
/// characters. Answers the trimmed name.
pub fn check_name(name: &str) -> Result<&str, Refused> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Refused::EmptyName);
    }
    if name.chars().count() > MAX_NAME_CHARS as usize {
        return Err(Refused::LongName);
    }
    if name.chars().any(char::is_control) {
        return Err(Refused::ControlInName);
    }
    Ok(name)
}

/// A panel address: `http` or `https` with a host, at most [`MAX_URL_BYTES`] bytes,
/// no white space or control characters. Answers the trimmed address.
pub fn check_url(url: &str) -> Result<&str, Refused> {
    let url = url.trim();
    if url.len() > MAX_URL_BYTES as usize {
        return Err(Refused::LongUrl);
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Refused::Scheme);
    }
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return Err(Refused::Scheme);
    };
    if host_part(rest).is_empty() {
        return Err(Refused::Scheme);
    }
    Ok(url)
}

/// The host of an `http` or `https` address (no user, port or path); empty for any
/// other text.
pub fn host_of(url: &str) -> &str {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return "";
    };
    host_part(rest)
}

fn host_part(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if let Some(v6) = host_port.strip_prefix('[') {
        return v6.split(']').next().unwrap_or("");
    }
    host_port.split(':').next().unwrap_or("")
}

/// The saved panels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserPanels {
    /// The file's format; 1.
    pub format_version: u32,
    /// The panels, in the order they were added.
    #[serde(default, rename = "panel", skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<BrowserPanel>,
}

impl Default for BrowserPanels {
    fn default() -> Self {
        Self {
            format_version: FORMAT,
            panels: Vec::new(),
        }
    }
}

impl BrowserPanels {
    /// Panel `id`.
    pub fn get(&self, id: &str) -> Option<&BrowserPanel> {
        self.panels.iter().find(|p| p.id == id)
    }

    /// Panel `id`, to change.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut BrowserPanel> {
        self.panels.iter_mut().find(|p| p.id == id)
    }

    /// Removes panel `id`; the removed panel, or `None` when there was none.
    pub fn remove(&mut self, id: &str) -> Option<BrowserPanel> {
        let at = self.panels.iter().position(|p| p.id == id)?;
        Some(self.panels.remove(at))
    }

    /// Every kept profile id, for the start-up sweep (ADR-0278 decision 12).
    pub fn profile_ids(&self) -> impl Iterator<Item = &str> {
        self.panels
            .iter()
            .filter(|p| !p.profile_id.is_empty())
            .map(|p| p.profile_id.as_str())
    }

    fn valid(&self) -> bool {
        self.panels.len() <= usize::from(MAX_PANELS)
            && self.panels.iter().all(BrowserPanel::valid)
            && self
                .panels
                .iter()
                .enumerate()
                .all(|(i, p)| self.panels[..i].iter().all(|q| q.id != p.id))
    }
}

/// A new panel id: [`ID_LEN`] lowercase hex digits from the system's random source.
pub fn new_id(taken: &BrowserPanels) -> Result<String, crate::browser_profiles::NoRandomId> {
    loop {
        let id: String = crate::browser_profiles::new_id()?
            .chars()
            .take(ID_LEN)
            .collect();
        if taken.get(&id).is_none() {
            return Ok(id);
        }
    }
}

/// Every kept profile id a saved collection or a browser panel names (ADR-0278
/// decision 12), or `None` when any collection or the panels file in `config` cannot
/// be read: the start-up sweep then deletes nothing.
pub fn kept_profile_ids(
    data: &rbs_user_data::UserData,
    config: &Path,
) -> Option<std::collections::BTreeSet<String>> {
    let panels = load(config);
    if !panels.readable {
        return None;
    }
    let mut ids = crate::user_session::saved_profile_ids(data)?;
    ids.extend(panels.panels.profile_ids().map(str::to_owned));
    Some(ids)
}

fn file(config: &Path) -> PathBuf {
    config.join("browser-panels.toml")
}

/// What reading the file gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// The panels; none when the file is missing or refused.
    pub panels: BrowserPanels,
    /// The file could be read (missing counts as read): only then may the profile
    /// sweep delete anything (ADR-0278 decision 12).
    pub readable: bool,
    /// Why the file was refused; never holds an address.
    pub problem: Option<String>,
}

/// The saved panels. A missing file gives none. A file that cannot be read, a newer
/// format or a value out of range gives none, the reason and `readable` false; the
/// file is left as it is until the user changes a panel.
pub fn load(config: &Path) -> Loaded {
    let path = file(config);
    let refused = |problem: String| Loaded {
        panels: BrowserPanels::default(),
        readable: false,
        problem: Some(problem),
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                panels: BrowserPanels::default(),
                readable: true,
                problem: None,
            };
        }
        Err(e) => return refused(format!("{}: {e}", path.display())),
    };
    match toml::from_str::<BrowserPanels>(&text) {
        Ok(s) if s.format_version != FORMAT => refused(format!(
            "{}: format version {} is not supported",
            path.display(),
            s.format_version
        )),
        Ok(s) if !s.valid() => refused(format!("{}: a panel is out of range", path.display())),
        Ok(s) => Loaded {
            panels: s,
            readable: true,
            problem: None,
        },
        // The parser's message can quote the file, and so an address: say only where.
        Err(_) => refused(format!("{}: not a valid panels file", path.display())),
    }
}

/// Writes the panels (replacing the file in one step).
pub fn save(config: &Path, panels: &BrowserPanels) -> std::io::Result<()> {
    std::fs::create_dir_all(config)?;
    let text = toml::to_string(panels).map_err(std::io::Error::other)?;
    let path = file(config);
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(id: &str) -> BrowserPanel {
        BrowserPanel {
            id: id.into(),
            name: "Chat".into(),
            url: "https://www.twitch.tv/popout/me/chat?popout=".into(),
            keep_signed_in: true,
            profile_id: String::new(),
            other: toml::Table::new(),
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn names_and_addresses_are_checked() {
        assert_eq!(check_name("  Chat "), Ok("Chat"));
        assert_eq!(check_name(" "), Err(Refused::EmptyName));
        assert_eq!(check_name(&"x".repeat(65)), Err(Refused::LongName));
        assert_eq!(check_name("a\tb"), Err(Refused::ControlInName));
        assert!(check_url("https://example.com/chat").is_ok());
        assert!(check_url("HTTP://example.com").is_ok());
        assert_eq!(check_url("file:///etc/passwd"), Err(Refused::Scheme));
        assert_eq!(check_url("javascript:alert(1)"), Err(Refused::Scheme));
        assert_eq!(check_url("https://"), Err(Refused::Scheme));
        assert_eq!(check_url("https://a b.com"), Err(Refused::Scheme));
        let long = format!("https://example.com/{}", "a".repeat(2048));
        assert_eq!(check_url(&long), Err(Refused::LongUrl));
        // A refusal never repeats the address, which can hold a token.
        for r in [Refused::Scheme, Refused::LongUrl] {
            assert!(!r.text().contains("example"));
        }
    }

    #[test]
    fn the_host_leaves_out_user_port_and_path() {
        assert_eq!(
            host_of("https://user:pw@chat.example.com:8443/a?b#c"),
            "chat.example.com"
        );
        assert_eq!(host_of("http://[::1]:80/"), "::1");
        assert_eq!(host_of("ftp://example.com"), "");
    }

    #[test]
    fn ids_are_twelve_lowercase_letters_and_digits() {
        let id = new_id(&BrowserPanels::default()).unwrap();
        assert!(is_panel_id(&id), "{id}");
        assert!(!is_panel_id("ABCDEFGHIJKL"));
        assert!(!is_panel_id("abc"));
        assert_eq!(
            panel("abcdef012345").panel_id(),
            "rbs.browser?id=abcdef012345"
        );
    }

    #[test]
    fn panels_round_trip_and_keep_unknown_keys() {
        let d = dir("browser-panels");
        assert_eq!(load(&d).panels, BrowserPanels::default());
        assert!(load(&d).readable);
        let mut p = panel("abcdef012345");
        p.other.insert("later".into(), toml::Value::Integer(3));
        let panels = BrowserPanels {
            format_version: 1,
            panels: vec![p],
        };
        save(&d, &panels).unwrap();
        let back = load(&d);
        assert_eq!(back.panels, panels);
        assert!(back.readable && back.problem.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_bad_file_gives_no_panels_and_is_not_readable() {
        let d = dir("browser-panels-bad");
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("browser-panels.toml");
        std::fs::write(&path, "format_version = 1\n[[panel]]\nid = \"x\"\nname = \"Chat\"\nurl = \"https://secret.example/?token=abc\"\n").unwrap();
        let l = load(&d);
        assert!(l.panels.panels.is_empty() && !l.readable);
        assert!(!l.problem.unwrap().contains("token=abc"));
        std::fs::write(&path, "format_version = 2\n").unwrap();
        assert!(!load(&d).readable);
        std::fs::write(&path, "not toml https://secret.example/?token=abc [").unwrap();
        let l = load(&d);
        assert!(!l.readable);
        assert!(!l.problem.unwrap().contains("token=abc"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn more_than_eight_panels_or_a_repeated_id_is_refused() {
        let mut s = BrowserPanels::default();
        s.panels.push(panel("abcdef012345"));
        s.panels.push(panel("abcdef012345"));
        assert!(!s.valid());
        s.panels.clear();
        for i in 0..9 {
            s.panels.push(panel(&format!("abcdef01234{i}")));
        }
        assert!(!s.valid());
    }
}
