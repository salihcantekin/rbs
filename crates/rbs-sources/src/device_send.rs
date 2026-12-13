//! A device send's settings as an `rbs-params` document schema (ADR-0246 decision 9):
//! the form the host lists in `device_send.list` and the Settings card draws with the
//! shared field renderer. Kept here, beside the source schemas, so the English of its
//! labels and help is not built in the studio host.

use rbs_params::doc::{DocField, DocKind};

/// The type id of a device send, for the output registry once there is one
/// (ADR-0162 decision 4).
pub const DEVICE_SEND_TYPE: &str = "org.rbs.output.device-send";

/// The host list of playback devices: `(endpoint id, name)`.
pub const DEVICES_LIST: &str = "playback_devices";

/// The host list of buses of the main canvas: `(name, name)`, `main` first.
pub const BUSES_LIST: &str = "buses";

/// Settings keys of the schema.
pub mod keys {
    /// Toggle.
    pub const ENABLED: &str = "enabled";
    /// Host choice: a playback endpoint id.
    pub const DEVICE: &str = "device";
    /// Host choice: a bus name.
    pub const BUS: &str = "bus";
    /// Number, linear 0 to 1.
    pub const VOLUME: &str = "volume";
    /// Toggle.
    pub const MONO: &str = "mono";
}

/// A send's settings, in display order.
pub static FIELDS: [DocField; 5] = [
    DocField::new(keys::ENABLED, "Send", DocKind::toggle(true)).with_help(
        "Plays whenever RBS is open, so the sources of the program scene stay open \
         (on a Mac the microphone indicator stays on).",
    ),
    DocField::new(keys::DEVICE, "Device", DocKind::host_choice(DEVICES_LIST))
        .required()
        .with_help(
            "For a virtual cable, pick its playback side (such as CABLE Input or BlackHole); \
             the other app listens on its recording side.",
        ),
    DocField::new(keys::BUS, "Sound", DocKind::host_choice(BUSES_LIST))
        .with_help("The mix, or a bus of it, that the send plays."),
    DocField::new(
        keys::VOLUME,
        "Volume",
        DocKind::number(0.0, 1.0, 1.0, 0.01, ""),
    ),
    DocField::new(keys::MONO, "Mono", DocKind::toggle(false))
        .with_help("Both channels mixed into one, heard on every speaker."),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_passes_the_document_check() {
        rbs_params::doc::check_doc_fields(&FIELDS).unwrap();
        let keys: Vec<_> = FIELDS.iter().map(|f| f.key).collect();
        assert_eq!(keys, ["enabled", "device", "bus", "volume", "mono"]);
    }
}
