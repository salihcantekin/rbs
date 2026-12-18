//! Recording protection's state and its wire form (split from `json.rs`, size limit).

use super::*;

/// A guarded take: a disk warning, a recording, an adapting stream and a vertical
/// stream that shares an encoder (protocol 1.159).
pub(super) fn protection_status() -> ProtectionStatus {
    ProtectionStatus {
        guarded: true,
        level: ProtectionLevel::Warning,
        disks: vec![ProtectionDisk {
            level: ProtectionLevel::Warning,
            free_bytes: Some(3 << 30),
            seconds_left: Some(120),
            recordings: vec![OutputCanvas::Main],
        }],
        outputs: vec![
            ProtectionOutput {
                canvas: OutputCanvas::Main,
                output: OutputKind::Record,
                level: ProtectionLevel::Ok,
                bitrate: None,
            },
            ProtectionOutput {
                canvas: OutputCanvas::Main,
                output: OutputKind::Stream,
                level: ProtectionLevel::Warning,
                bitrate: Some(AdaptiveBitrate {
                    configured_bps: Some(6_000_000),
                    current_bps: Some(4_800_000),
                    unavailable: None,
                }),
            },
            ProtectionOutput {
                canvas: OutputCanvas::Vertical,
                output: OutputKind::Stream,
                level: ProtectionLevel::Ok,
                bitrate: Some(AdaptiveBitrate {
                    configured_bps: None,
                    current_bps: None,
                    unavailable: Some(AdaptiveUnavailable::Shared),
                }),
            },
        ],
        render: ProtectionLevel::Ok,
        audio: ProtectionLevel::Ok,
        memory: ProtectionMemory {
            level: ProtectionLevel::Unavailable,
            available_bytes: None,
        },
        alerts: vec![ProtectionAlert {
            kind: ProtectionKind::Disk,
            level: ProtectionLevel::Warning,
            text: "Recording will stop in about 2 minutes: the disk is almost full.".into(),
            canvas: None,
            output: None,
        }],
    }
}

#[test]
fn protection_status_has_the_wire_shape_of_the_spec() {
    let v = serde_json::to_value(protection_status()).unwrap();
    assert_eq!(v["level"], "warning");
    assert_eq!(v["disks"][0]["recordings"][0], "main");
    assert_eq!(v["outputs"][0]["output"], "record");
    assert!(v["outputs"][0].get("bitrate").is_none());
    assert_eq!(v["outputs"][1]["bitrate"]["current_bps"], 4_800_000);
    assert!(v["outputs"][1]["bitrate"].get("unavailable").is_none());
    assert_eq!(v["outputs"][2]["bitrate"]["unavailable"], "shared");
    assert!(v["outputs"][2]["bitrate"].get("configured_bps").is_none());
    assert_eq!(v["memory"]["level"], "unavailable");
    assert!(v["memory"].get("available_bytes").is_none());
    assert!(v["alerts"][0].get("canvas").is_none());
    assert_eq!(v["alerts"][0]["kind"], "disk");
    let idle = serde_json::to_value(ProtectionStatus::idle()).unwrap();
    assert_eq!(idle["guarded"], false);
    assert_eq!(idle["level"], "ok");
}
