//! This computer's device sends (ADR-0246 decisions 6 and 9; spec
//! `docs/specs/recording.md`, "Device sends").
//!
//! - [`DeviceSendSettings`]: the sends, in `device-sends.toml` beside `monitor.toml`.
//!   They belong to the computer that runs the engine, not to the scene collection or
//!   an output profile, so a collection moved to another computer never plays into a
//!   device that computer has not chosen.
//!
//! A send's settings schema (type id `org.rbs.output.device-send`) is
//! [`rbs_sources::device_send`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FORMAT: u32 = 1;

/// How many sends there can be (ADR-0246 decision 1).
pub const MAX_SENDS: u8 = 2;
const _: () = assert!(MAX_SENDS as usize == rbs_scene::model::MAX_DEVICE_SENDS);

/// The bus a send plays when none is chosen.
pub const DEFAULT_BUS: &str = rbs_scene::model::MAIN_BUS_NAME;

/// One send.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeviceSend {
    /// The send's number, 1 to [`MAX_SENDS`].
    pub send: u8,
    /// Whether it plays while RBS is open.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The playback endpoint id (`rbs_sources::MonitorDevice::target`).
    pub device: String,
    /// The bus it plays, by name.
    #[serde(default = "main_bus")]
    pub bus: String,
    /// Linear gain, `0.0..=1.0`.
    #[serde(default = "full")]
    pub volume: f32,
    /// Both channels averaged and played on every speaker.
    #[serde(default)]
    pub mono: bool,
}

fn yes() -> bool {
    true
}

fn main_bus() -> String {
    DEFAULT_BUS.to_owned()
}

fn full() -> f32 {
    1.0
}

impl DeviceSend {
    /// A new send on `device` with the defaults.
    pub fn new(send: u8, device: String) -> Self {
        Self {
            send,
            enabled: true,
            device,
            bus: main_bus(),
            volume: 1.0,
            mono: false,
        }
    }

    /// Whether the values are in range.
    pub fn valid(&self) -> bool {
        (1..=MAX_SENDS).contains(&self.send)
            && !self.device.trim().is_empty()
            && !self.bus.trim().is_empty()
            && volume_is_valid(self.volume)
    }
}

/// Whether `v` is a send volume (linear, 0 to 1).
pub fn volume_is_valid(v: f32) -> bool {
    v.is_finite() && (0.0..=1.0).contains(&v)
}

/// The saved sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeviceSendSettings {
    /// The file's format; 1.
    pub format_version: u32,
    /// The sends, by number, each number at most once.
    #[serde(default, rename = "send", skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<DeviceSend>,
}

impl Default for DeviceSendSettings {
    fn default() -> Self {
        Self {
            format_version: FORMAT,
            sends: Vec::new(),
        }
    }
}

impl DeviceSendSettings {
    /// Send `n` (1-based).
    pub fn get(&self, n: u8) -> Option<&DeviceSend> {
        self.sends.iter().find(|s| s.send == n)
    }

    /// Sets send `send.send`, replacing one with that number, kept in number order.
    pub fn put(&mut self, send: DeviceSend) {
        self.sends.retain(|s| s.send != send.send);
        self.sends.push(send);
        self.sends.sort_by_key(|s| s.send);
    }

    /// Removes send `n`; false when there was none.
    pub fn remove(&mut self, n: u8) -> bool {
        let before = self.sends.len();
        self.sends.retain(|s| s.send != n);
        self.sends.len() != before
    }

    fn valid(&self) -> bool {
        let mut seen = [false; MAX_SENDS as usize];
        self.sends.iter().all(|s| {
            let ok = s.valid() && !seen[usize::from(s.send - 1)];
            if ok {
                seen[usize::from(s.send - 1)] = true;
            }
            ok
        })
    }
}

fn file(config: &Path) -> PathBuf {
    config.join("device-sends.toml")
}

/// The saved sends; none when there is no file. A file that cannot be read, a newer
/// format or a value out of range gives no sends and the reason (the file is left as
/// it is until the user changes a send, ADR-0246 decision 6).
pub fn load(config: &Path) -> (DeviceSendSettings, Option<String>) {
    let path = file(config);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (DeviceSendSettings::default(), None);
        }
        Err(e) => {
            return (
                DeviceSendSettings::default(),
                Some(format!("{}: {e}", path.display())),
            );
        }
    };
    match toml::from_str::<DeviceSendSettings>(&text) {
        Ok(s) if s.format_version != FORMAT => (
            DeviceSendSettings::default(),
            Some(format!(
                "{}: format version {} is not supported",
                path.display(),
                s.format_version
            )),
        ),
        Ok(s) if !s.valid() => (
            DeviceSendSettings::default(),
            Some(format!("{}: a send is out of range", path.display())),
        ),
        Ok(s) => (s, None),
        Err(e) => (
            DeviceSendSettings::default(),
            Some(format!("{}: {e}", path.display())),
        ),
    }
}

/// Writes the sends (replacing the file in one step).
pub fn save(config: &Path, settings: &DeviceSendSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(config)?;
    let text = toml::to_string(settings).map_err(std::io::Error::other)?;
    let path = file(config);
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_round_trip_and_bad_files_give_none() {
        let dir = std::env::temp_dir().join(format!("rbs-device-sends-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), (DeviceSendSettings::default(), None));
        let mut s = DeviceSendSettings::default();
        s.put(DeviceSend {
            mono: true,
            volume: 0.5,
            ..DeviceSend::new(2, "play:cable".into())
        });
        s.put(DeviceSend::new(1, "play:blackhole".into()));
        assert_eq!(s.sends[0].send, 1, "kept in number order");
        save(&dir, &s).unwrap();
        assert_eq!(load(&dir), (s, None));
        // Defaults for the optional keys.
        std::fs::write(
            file(&dir),
            "format_version = 1\n[[send]]\nsend = 1\ndevice = \"x\"\n",
        )
        .unwrap();
        assert_eq!(load(&dir).0.sends, vec![DeviceSend::new(1, "x".into())]);
        for bad in [
            "format_version = 1\n[[send]]\nsend = 1\ndevice = \"x\"\nvolume = 3.0\n",
            "format_version = 1\n[[send]]\nsend = 3\ndevice = \"x\"\n",
            "format_version = 1\n[[send]]\nsend = 1\ndevice = \"x\"\n[[send]]\nsend = 1\ndevice = \"y\"\n",
            "format_version = 2\n",
        ] {
            std::fs::write(file(&dir), bad).unwrap();
            let (read, why) = load(&dir);
            assert_eq!(read, DeviceSendSettings::default(), "{bad}");
            assert!(why.is_some(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
