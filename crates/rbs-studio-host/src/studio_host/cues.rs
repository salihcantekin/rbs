//! The time left on running Show cues (ADR-0105), sent apart from the rows so a
//! running cue does not rebuild the source list (F-10).

use rbs_record::CuePhase;

use super::*;

impl Host {
    /// Sends the time left on each running Show cue, or that it is leaving, when it
    /// changed. Without a running cue this walks the shown scenes' items and allocates
    /// nothing.
    pub(super) fn publish_cues(&mut self, notify: &dyn Fn(Update)) {
        let now = self.clock.now();
        let mut cues: Vec<(ItemId, CueTime)> = Vec::new();
        for scene_id in [
            self.globals(),
            Some(self.scene),
            self.preview(),
            Some(self.edited()),
        ]
        .into_iter()
        .flatten()
        {
            let Some(scene) = self.collection.scene(scene_id) else {
                continue;
            };
            for item in &scene.items {
                let time = match self.studio.cue_remaining_ms(item.id, now) {
                    Some(left) if left > 0 => CueTime::Left(left),
                    Some(_) => continue,
                    None => match self.studio.cue_phase(item.id) {
                        Some(CuePhase::Leaving { .. }) => CueTime::Leaving,
                        _ => continue,
                    },
                };
                if !cues.iter().any(|(id, _)| *id == item.id) {
                    cues.push((item.id, time));
                }
            }
        }
        if cues != self.cues_sent {
            self.cues_sent = cues.clone();
            notify(Update::Cues(cues));
        }
    }
}
