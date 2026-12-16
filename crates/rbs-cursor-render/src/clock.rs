//! Layer time to master time (ADR-0247 decision 6, ADR-0124 decision 10).

use rbs_manifest::Pause;

/// Maps a layer picture's time to the master time of the cursor file.
///
/// The master's media time 0 is `start_offset_ns` in file time from `t0`, and file
/// time leaves out every pause before it. So a layer time `l` is file time
/// `l + start_offset_ns`, and the master time adds the length of every pause whose
/// join lies at or before that file time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileClock {
    start_offset_ns: u64,
    /// Join in file time and length of each pause, in order.
    joins: Vec<(u64, u64)>,
}

impl FileClock {
    /// The clock of a master file with this offset and the recording's pauses.
    pub fn new(start_offset_ns: u64, pauses: &[Pause]) -> Self {
        let mut joins: Vec<(u64, u64)> = pauses
            .iter()
            .map(|p| (p.at_file_ns, p.length_ns()))
            .collect();
        joins.sort_unstable();
        Self {
            start_offset_ns,
            joins,
        }
    }

    /// The master time from `t0` shown at layer time `layer_ns`.
    pub fn master_ns(&self, layer_ns: u64) -> u64 {
        let file = layer_ns.saturating_add(self.start_offset_ns);
        self.joins
            .iter()
            .take_while(|(at, _)| *at <= file)
            .fold(file, |m, (_, len)| m.saturating_add(*len))
    }
}
