//! The Appear and Disappear rows of Properties › Timed show (ADR-0252): the row
//! fields from an item's show style, and the style from the rows' indexes.

use rbs_app::option_lists::{EASING, SHOW_MOTIONS, SWIPE_DIRECTIONS};
use rbs_scene::{DEFAULT_SHOW_FADE_MS, GlideEasing, ShowMotion, ShowStyle, SwipeDirection};

/// One motion as the rows show it: kind, ms, direction and easing indexes.
fn motion_fields(m: Option<&ShowMotion>) -> [i32; 4] {
    let Some(m) = m else {
        return [
            0,
            0,
            SWIPE_DIRECTIONS.index(SwipeDirection::Left),
            EASING.index(GlideEasing::EaseInOut),
        ];
    };
    [
        SHOW_MOTIONS
            .items()
            .iter()
            .position(|(id, _)| *id == m.kind)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0),
        i32::try_from(m.duration_ms).unwrap_or(i32::MAX),
        SWIPE_DIRECTIONS.index(m.direction),
        EASING.index(m.easing),
    ]
}

/// The Appear and Disappear fields of `style`: kind, ms, direction and easing each.
pub(in crate::studio_ui) fn style_fields(style: Option<&ShowStyle>) -> ([i32; 4], [i32; 4]) {
    (
        motion_fields(style.map(|s| &s.enter)),
        motion_fields(style.map(|s| &s.exit)),
    )
}

/// Fills the Appear and Disappear fields of a source row.
pub(in crate::studio_ui) fn with_show_style(
    mut d: crate::ui::SourceData,
    style: Option<&ShowStyle>,
) -> crate::ui::SourceData {
    let [k, ms, dir, ease] = motion_fields(style.map(|s| &s.enter));
    (d.show_in_kind, d.show_in_ms, d.show_in_dir, d.show_in_ease) = (k, ms, dir, ease);
    let [k, ms, dir, ease] = motion_fields(style.map(|s| &s.exit));
    (
        d.show_out_kind,
        d.show_out_ms,
        d.show_out_dir,
        d.show_out_ease,
    ) = (k, ms, dir, ease);
    d
}

/// One motion from the rows' indexes. A kind other than Cut with no duration gets the
/// default, so choosing Fade shows a fade at once.
fn motion_of([kind, ms, dir, ease]: [i32; 4]) -> ShowMotion {
    let kind = SHOW_MOTIONS.at_or(kind, rbs_scene::SHOW_MOTION_CUT);
    let cut = kind == rbs_scene::SHOW_MOTION_CUT;
    let ms = u32::try_from(ms).unwrap_or(0).min(rbs_scene::MAX_GLIDE_MS);
    ShowMotion {
        kind: kind.to_owned(),
        duration_ms: match (cut, ms) {
            (true, _) => 0,
            (false, 0) => DEFAULT_SHOW_FADE_MS,
            (false, ms) => ms,
        },
        easing: EASING.at_or(ease, GlideEasing::EaseInOut),
        direction: SWIPE_DIRECTIONS.at_or(dir, SwipeDirection::Left),
    }
}

/// The style the rows describe; `None` when both motions are Cut (no style stored).
pub(in crate::studio_ui) fn style_of(enter: [i32; 4], exit: [i32; 4]) -> Option<ShowStyle> {
    let style = ShowStyle {
        enter: motion_of(enter),
        exit: motion_of(exit),
    };
    (!(style.enter.is_cut() && style.exit.is_cut())).then_some(style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip_a_style_and_two_cuts_store_none() {
        let style = ShowStyle {
            enter: ShowMotion::new(rbs_scene::SHOW_MOTION_FADE, 300),
            exit: ShowMotion {
                direction: SwipeDirection::Down,
                easing: GlideEasing::Linear,
                ..ShowMotion::new(rbs_scene::SHOW_MOTION_SLIDE, 500)
            },
        };
        let d = with_show_style(crate::ui::SourceData::default(), Some(&style));
        let enter = [d.show_in_kind, d.show_in_ms, d.show_in_dir, d.show_in_ease];
        let exit = [
            d.show_out_kind,
            d.show_out_ms,
            d.show_out_dir,
            d.show_out_ease,
        ];
        assert_eq!(style_of(enter, exit), Some(style));
        let d = with_show_style(crate::ui::SourceData::default(), None);
        let cut = [d.show_in_kind, d.show_in_ms, d.show_in_dir, d.show_in_ease];
        assert_eq!(style_of(cut, cut), None);
    }

    #[test]
    fn choosing_a_kind_with_no_duration_gives_the_default() {
        let fade = SHOW_MOTIONS
            .items()
            .iter()
            .position(|(id, _)| *id == rbs_scene::SHOW_MOTION_FADE)
            .unwrap() as i32;
        let style = style_of([fade, 0, 0, 1], [0, 0, 0, 1]).unwrap();
        assert_eq!(style.enter.duration_ms, DEFAULT_SHOW_FADE_MS);
        assert!(style.exit.is_cut());
    }
}
