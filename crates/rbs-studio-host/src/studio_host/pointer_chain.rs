//! Pointer filters in a source's chain (ADR-0165 decision 3, ADR-0202 decision 4c; spec
//! `video-filters.md`, "Pointer types"): the chain has three parts, in this order:
//! pointer filters that draw, at most one pointer filter that moves pixels (Pointer
//! zoom), then every other filter. So effects are drawn in source pixels before
//! anything moves them, and a zoom enlarges them with the picture. A pointer filter is
//! added only to a source that publishes a picture mapping. All of it comes from
//! declared properties (`needs()`, `moves_pixels()`, `capture.mapping`), never from a
//! type id (rule 19).

use rbs_filters::Needs;
use rbs_graph::node::NodeTypeId;
use rbs_scene::Undo;
use rbs_scene::model::{FilterId, SourceId};
use rbs_ui::text::Message;

use super::{Host, Refusal};

/// Whether filters of `type_id` need the pointer.
pub(super) fn is_pointer(type_id: &NodeTypeId) -> bool {
    is_pointer_str(type_id.as_str())
}

/// The part of the chain a filter belongs to (ADR-0202 decision 4c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    /// A pointer filter that draws on the picture.
    Draw,
    /// A pointer filter that moves or scales the picture's pixels.
    Move,
    /// Any other filter.
    Other,
}

/// The part of the chain a filter of `type_id` goes in.
pub(super) fn part_of(type_id: &NodeTypeId) -> Part {
    match rbs_filters::registry().find(type_id.as_str()) {
        Some(t) if t.needs().contains(Needs::POINTER) => {
            if t.moves_pixels() {
                Part::Move
            } else {
                Part::Draw
            }
        }
        _ => Part::Other,
    }
}

/// [`is_pointer`] for a type id as text.
pub(super) fn is_pointer_str(type_id: &str) -> bool {
    rbs_filters::registry()
        .find(type_id)
        .is_some_and(|t| t.needs().contains(Needs::POINTER))
}

impl Host {
    /// Whether the window's `call` adds a pointer filter, or turns Cursor as a
    /// separate track on, while Input monitoring was not asked yet in this run and
    /// can show the system's prompt.
    pub(super) fn pointer_prompt_first(&self, call: &rbs_api::Command) -> bool {
        use rbs_sources::permissions::{PermissionKind, PermissionStatus};
        let wants_input = match call {
            rbs_api::Command::FilterAdd(add) => is_pointer_str(&add.type_id),
            // Turning Cursor as a separate track on asks just in time too (ADR-0247
            // decision 4, ADR-0249 decision 6).
            rbs_api::Command::SettingsSet(p) => p
                .cursor_track
                .as_ref()
                .is_some_and(|t| t.enabled && !self.recording.cursor_track),
            _ => false,
        };
        let kind = PermissionKind::InputMonitoring;
        if !wants_input || self.pickers.permission_asked.contains(&kind) {
            return false;
        }
        let info = self.adapters.sources.permission(kind);
        info.status == PermissionStatus::NotAsked && info.can_prompt
    }

    /// Refuses a pointer filter on a source that publishes no picture mapping: it
    /// could never draw there.
    pub(super) fn check_pointer_source(
        &self,
        source: SourceId,
        type_id: &NodeTypeId,
        name: &str,
    ) -> Result<(), Refusal> {
        if !is_pointer(type_id) {
            return Ok(());
        }
        let mapped = self
            .collection
            .source(source)
            .is_some_and(|s| self.adapters.sources.publishes_mapping(&s.type_id));
        if mapped {
            Ok(())
        } else {
            Err(Refusal::Invalid(
                Message::filter_needs_screen_capture_window_capture(name),
            ))
        }
    }

    /// Puts `source`'s chain in its three parts, each part in its own order (a stable
    /// sort); one undo record per move. Nothing when it is in order already.
    pub(super) fn pointer_filters_first(
        &mut self,
        source: SourceId,
        records: &mut Vec<Undo>,
    ) -> Result<(), Refusal> {
        let mut wanted: Vec<(Part, FilterId)> = self
            .collection
            .source(source)
            .map(|s| {
                s.filters
                    .iter()
                    .map(|f| (part_of(&f.type_id), f.id))
                    .collect()
            })
            .unwrap_or_default();
        wanted.sort_by_key(|(part, _)| *part);
        for (target, (_, id)) in wanted.into_iter().enumerate() {
            let at = self
                .collection
                .source(source)
                .and_then(|s| s.filters.iter().position(|f| f.id == id));
            if at != Some(target) {
                let undo = self
                    .collection
                    .move_filter(source, id, target)
                    .map_err(|e| Refusal::of(&e))?;
                records.push(undo);
            }
        }
        Ok(())
    }

    /// Refuses a second filter that moves pixels on a source (ADR-0202 decision 4c).
    pub(super) fn check_one_mover(
        &self,
        source: SourceId,
        type_id: &NodeTypeId,
    ) -> Result<(), Refusal> {
        if part_of(type_id) != Part::Move {
            return Ok(());
        }
        let has = self
            .collection
            .source(source)
            .is_some_and(|s| s.filters.iter().any(|f| part_of(&f.type_id) == Part::Move));
        if !has {
            return Ok(());
        }
        let name = rbs_filters::registry()
            .find(type_id.as_str())
            .map_or("This filter", |t| t.name()); // tr: none (fallback for an unregistered type, never shown)
        Err(Refusal::Invalid(Message::filter_source_have_one(name)))
    }
}

/// The position `index` asked for a filter of `part`, kept inside its part of the
/// chain. `draws` and `moves` count the chain's pointer filters of those parts other
/// than the one moved, `len` the chain's length.
pub(super) fn clamp_move(
    part: Part,
    index: usize,
    draws: usize,
    moves: usize,
    len: usize,
) -> usize {
    match part {
        Part::Draw => index.min(draws),
        Part::Move => draws,
        Part::Other => index.max(draws + moves).min(len.saturating_sub(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_stays_in_its_part_of_the_chain() {
        // Chain of 5: one other drawing pointer filter, the zoom, two ordinary filters.
        assert_eq!(clamp_move(Part::Draw, 4, 1, 1, 5), 1, "draws stay up front");
        assert_eq!(clamp_move(Part::Draw, 0, 1, 1, 5), 0);
        assert_eq!(
            clamp_move(Part::Move, 4, 2, 0, 5),
            2,
            "the zoom follows the draws"
        );
        assert_eq!(clamp_move(Part::Move, 0, 2, 0, 5), 2);
        assert_eq!(clamp_move(Part::Other, 0, 2, 1, 5), 3, "others stay behind");
        assert_eq!(clamp_move(Part::Other, 4, 2, 1, 5), 4);
        // A chain of one, and no pointer filters at all.
        assert_eq!(clamp_move(Part::Draw, 0, 0, 0, 1), 0);
        assert_eq!(clamp_move(Part::Other, 0, 0, 0, 1), 0);
        assert_eq!(clamp_move(Part::Other, 1, 0, 0, 3), 1, "none: unchanged");
    }

    #[test]
    fn the_parts_come_from_declared_properties() {
        let part = |id: &'static str| part_of(&NodeTypeId::new_static(id));
        assert_eq!(part(rbs_filters::CLICK_RINGS), Part::Draw);
        assert_eq!(part(rbs_filters::POINTER_HALO), Part::Draw);
        assert_eq!(part(rbs_filters::POINTER_ZOOM), Part::Move);
        assert_eq!(part(rbs_filters::catalogue::BLUR), Part::Other);
        assert!(Part::Draw < Part::Move && Part::Move < Part::Other);
        assert!(is_pointer(&NodeTypeId::new_static(
            rbs_filters::POINTER_ZOOM
        )));
        assert!(!is_pointer(&NodeTypeId::new_static(
            rbs_filters::catalogue::BLUR
        )));
    }
}
