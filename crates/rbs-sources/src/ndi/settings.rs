//! NDI source settings, validation and private-address consent rule (ADR-0229 decisions 4
//! and 5; spec `ndi-source.md`).

use std::net::IpAddr;
use std::time::Duration;

use rbs_ndi_ipc::NdiQuality;
use rbs_scene::model::{SettingValue, Settings};

use crate::types::keys;

/// Latency preset: Low (100 ms).
pub const LATENCY_LOW_MS: u32 = 100;
/// Latency preset: Balanced (250 ms, default).
pub const LATENCY_BALANCED_MS: u32 = 250;
/// Latency preset: Smooth (500 ms).
pub const LATENCY_SMOOTH_MS: u32 = 500;
/// Smallest custom latency allowed (ms).
pub const LATENCY_MIN_MS: u32 = 40;
/// Largest custom latency allowed (ms).
pub const LATENCY_MAX_MS: u32 = 2000;

/// Settings keys that apply in place on a running NDI source (ADR-0229 decision 4).
pub const NDI_LIVE_KEYS: [&str; 2] = [keys::LATENCY, keys::SOUND];

/// Quality choices for the `rbs-params` schema.
pub const NDI_QUALITIES: &[(&str, &str)] = &[("full", "Full"), ("low_bandwidth", "Low bandwidth")];

/// Latency presets for the `rbs-params` schema.
pub const NDI_LATENCY_PRESETS: &[(&str, &str)] = &[
    ("low", "Low (100 ms)"),
    ("balanced", "Balanced (250 ms)"),
    ("smooth", "Smooth (500 ms)"),
];

/// Resolved runtime settings of one NDI source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NdiSettings {
    /// Full NDI sender name (`MACHINE (Source)`).
    pub ndi_name: String,
    /// Optional last-known local/private sender address (`ip` or `ip:port`).
    pub url_address: Option<String>,
    /// Requested NDI bandwidth quality.
    pub quality: NdiQuality,
    /// Jitter buffer target delay.
    pub latency: Duration,
    /// Whether to receive and play audio.
    pub sound: bool,
    /// Whether to request straight-alpha RGBA8 instead of NV12.
    pub alpha: bool,
}

impl Default for NdiSettings {
    fn default() -> Self {
        Self {
            ndi_name: String::new(),
            url_address: None,
            quality: NdiQuality::Full,
            latency: Duration::from_millis(u64::from(LATENCY_BALANCED_MS)),
            sound: true,
            alpha: false,
        }
    }
}

/// Returns `true` if `addr` is empty or names a loopback, link-local, or private-range
/// IP address (IPv4 RFC 1918, IPv6 unique local `fc00::/7`), with an optional port.
/// Public addresses and arbitrary hostnames are refused in phase 1 (ADR-0229 decision 5).
pub fn is_allowed_url_address(addr: &str) -> bool {
    let trimmed = addr.trim();
    if trimmed.is_empty() {
        return true;
    }
    let ip: IpAddr = if let Ok(sock) = trimmed.parse::<std::net::SocketAddr>() {
        sock.ip()
    } else if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let Ok(ip) = inner.parse::<IpAddr>() else {
            return false;
        };
        ip
    } else if let Ok(ip) = trimmed.parse::<IpAddr>() {
        ip
    } else {
        return false;
    };
    is_local_or_private_ip(ip)
}

fn is_local_or_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local() || v4.is_private(),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            let seg0 = v6.segments()[0];
            // Link-local fe80::/10 or Unique Local fc00::/7.
            (seg0 & 0xffc0) == 0xfe80 || (seg0 & 0xfe00) == 0xfc00
        }
    }
}

/// Parses a `latency` setting value (`"low"`, `"balanced"`, `"smooth"`, or integer 40..=2000).
pub fn parse_latency_ms(v: &SettingValue) -> Option<u32> {
    match v {
        SettingValue::Text(s) => match s.as_str() {
            "low" => Some(LATENCY_LOW_MS),
            "balanced" => Some(LATENCY_BALANCED_MS),
            "smooth" => Some(LATENCY_SMOOTH_MS),
            other => other
                .parse::<u32>()
                .ok()
                .filter(|&ms| (LATENCY_MIN_MS..=LATENCY_MAX_MS).contains(&ms)),
        },
        SettingValue::Int(n) => u32::try_from(*n)
            .ok()
            .filter(|&ms| (LATENCY_MIN_MS..=LATENCY_MAX_MS).contains(&ms)),
        _ => None,
    }
}

/// Extra schema rules for NDI settings (`url_address` private-range check, `latency`
/// preset or 40..=2000 ms check).
pub fn ndi_rules(
    settings: &Settings,
    touched: &dyn Fn(&str) -> bool,
) -> Result<(), (&'static str, &'static str)> {
    if touched(keys::URL_ADDRESS)
        && let Some(v) = settings.get(keys::URL_ADDRESS)
    {
        match v {
            SettingValue::Text(s) if is_allowed_url_address(s) => {}
            _ => {
                return Err((
                    keys::URL_ADDRESS,
                    "a loopback, link-local or private-range address",
                ));
            }
        }
    }
    if touched(keys::LATENCY)
        && let Some(v) = settings.get(keys::LATENCY)
        && parse_latency_ms(v).is_none()
    {
        return Err((
            keys::LATENCY,
            "low, balanced, smooth, or an integer from 40 to 2000",
        ));
    }
    Ok(())
}

/// Reads NDI settings leniently from a stored scene document.
pub fn read_settings(settings: &Settings) -> NdiSettings {
    let ndi_name = match settings.get(keys::NDI_NAME) {
        Some(SettingValue::Text(s)) => s.clone(),
        _ => String::new(),
    };
    let url_address = match settings.get(keys::URL_ADDRESS) {
        Some(SettingValue::Text(s)) if !s.trim().is_empty() && is_allowed_url_address(s) => {
            Some(s.trim().to_owned())
        }
        _ => None,
    };
    let quality = match settings.get(keys::QUALITY) {
        Some(SettingValue::Text(s)) if s == "low_bandwidth" => NdiQuality::LowBandwidth,
        _ => NdiQuality::Full,
    };
    let latency_ms = settings
        .get(keys::LATENCY)
        .and_then(parse_latency_ms)
        .unwrap_or(LATENCY_BALANCED_MS);
    let sound = match settings.get(keys::SOUND) {
        Some(SettingValue::Bool(b)) => *b,
        _ => true,
    };
    let alpha = match settings.get(keys::ALPHA) {
        Some(SettingValue::Bool(b)) => *b,
        _ => false,
    };
    NdiSettings {
        ndi_name,
        url_address,
        quality,
        latency: Duration::from_millis(u64::from(latency_ms)),
        sound,
        alpha,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_address_accepts_only_loopback_link_local_and_private_ranges() {
        for ok in [
            "",
            "127.0.0.1",
            "127.0.0.1:5961",
            "10.0.0.5:5961",
            "172.16.10.2:5961",
            "192.168.1.42:5961",
            "169.254.1.2:5961",
            "::1",
            "[::1]:5961",
            "[fe80::1]:5961",
            "[fd12:3456:789a::1]:5961",
        ] {
            assert!(is_allowed_url_address(ok), "should allow {ok}");
        }
        for bad in [
            "8.8.8.8",
            "8.8.8.8:5961",
            "1.1.1.1:5961",
            "172.32.0.1:5961",
            "example.com:5961",
            "https://192.168.1.1",
            "[2606:4700:4700::1111]:5961",
        ] {
            assert!(!is_allowed_url_address(bad), "should refuse {bad}");
        }
    }

    #[test]
    fn latency_parses_presets_and_bounded_milliseconds() {
        assert_eq!(
            parse_latency_ms(&SettingValue::Text("low".into())),
            Some(100)
        );
        assert_eq!(
            parse_latency_ms(&SettingValue::Text("balanced".into())),
            Some(250)
        );
        assert_eq!(
            parse_latency_ms(&SettingValue::Text("smooth".into())),
            Some(500)
        );
        assert_eq!(parse_latency_ms(&SettingValue::Int(40)), Some(40));
        assert_eq!(parse_latency_ms(&SettingValue::Int(2000)), Some(2000));
        assert_eq!(parse_latency_ms(&SettingValue::Int(39)), None);
        assert_eq!(parse_latency_ms(&SettingValue::Int(2001)), None);
        assert_eq!(parse_latency_ms(&SettingValue::Text("fast".into())), None);
    }
}
