//! One source for the option lists the window shows (ADR-0213 decision 7).
//!
//! A list here stands for a scene-model enum. Its order is the order the window shows,
//! so the index a control reports and the value it stands for come from the same
//! table: the window gets its labels from [`OptionList::labels`], and the host turns an
//! index back into a value with [`OptionList::at`]. Labels are English text; a later
//! translation catalogue keys on them (decision 9, [`all_labels`]).

use crate::diag_log::LogDetail;
use rbs_scene::activity::{OnReturn, Run};
use rbs_scene::{
    GlideEasing, ScrollDirection, ScrollRepeat, ScrollStart, SwipeDirection, TransitionKind,
};

/// Values of one kind with their labels, in display order.
#[derive(Debug, Clone, Copy)]
pub struct OptionList<T: 'static> {
    /// The list's id in the translation contexts (`option.<id>.<label key>`).
    id: &'static str,
    items: &'static [(T, &'static str)],
}

impl<T: Copy + PartialEq> OptionList<T> {
    /// The list `id` of `items`, in display order. Must not be empty.
    pub const fn new(id: &'static str, items: &'static [(T, &'static str)]) -> Self {
        Self { id, items }
    }

    /// The index of `value`; 0 (the first) for a value the list does not hold.
    pub fn index(&self, value: T) -> i32 {
        self.items
            .iter()
            .position(|(v, _)| *v == value)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0)
    }

    /// The value at `index`, or `None` outside the list.
    pub fn at(&self, index: i32) -> Option<T> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.items.get(i))
            .map(|(v, _)| *v)
    }

    /// The value at `index`, or `fallback` outside the list.
    pub fn at_or(&self, index: i32, fallback: T) -> T {
        self.at(index).unwrap_or(fallback)
    }

    /// The labels, in display order.
    pub fn labels(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.items.iter().map(|(_, l)| *l)
    }

    /// The labels as the window shows them, in the language shown (ADR-0273
    /// decision 7), in display order.
    pub fn shown_labels(&self) -> impl Iterator<Item = String> + '_ {
        self.labels().map(|l| shown(self.id, l))
    }

    /// The label of `value` as the window shows it; the first label for a value the
    /// list does not hold.
    pub fn shown_label(&self, value: T) -> String {
        let i = usize::try_from(self.index(value)).unwrap_or(0);
        self.items
            .get(i)
            .map(|(_, l)| shown(self.id, l))
            .unwrap_or_default()
    }

    /// The values with their labels, in display order.
    pub fn items(&self) -> &'static [(T, &'static str)] {
        self.items
    }
}

/// The vertical canvas sizes offered by name (ADR-0093), tallest first; the window
/// adds [`CUSTOM_SIZE`] after them for a size typed in.
pub const VERTICAL_SIZES: OptionList<(u32, u32)> = OptionList::new(
    "vertical-sizes",
    &[((1080, 1920), "1080x1920"), ((720, 1280), "720x1280")],
);

/// The last entry of the vertical size list: a size typed in.
pub const CUSTOM_SIZE: &str = "Custom";

/// How a glide or a transition moves (ADR-0100, ADR-0128).
pub const EASING: OptionList<GlideEasing> = OptionList::new(
    "easing",
    &[
        (GlideEasing::Linear, "Linear"),
        (GlideEasing::EaseInOut, "Ease in-out"),
    ],
);

/// The transition kinds, in the rail's order (ADR-0128, ADR-0140, ADR-0153).
pub const TRANSITION_KINDS: OptionList<TransitionKind> = OptionList::new(
    "transition-kinds",
    &[
        (TransitionKind::Cut, "Cut"),
        (TransitionKind::Fade, "Fade"),
        (TransitionKind::Move, "Move"),
        (TransitionKind::Swipe, "Swipe"),
        (TransitionKind::Slide, "Slide"),
        (TransitionKind::Stinger, "Stinger"),
    ],
);

/// The edge a Swipe or Slide moves towards (ADR-0128).
pub const SWIPE_DIRECTIONS: OptionList<SwipeDirection> = OptionList::new(
    "swipe-directions",
    &[
        (SwipeDirection::Left, "Left"),
        (SwipeDirection::Right, "Right"),
        (SwipeDirection::Up, "Up"),
        (SwipeDirection::Down, "Down"),
    ],
);

/// How an item appears or disappears (ADR-0252), by the motion's type id. A type
/// id the list does not hold shows as the first (Cut).
pub const SHOW_MOTIONS: OptionList<&'static str> = OptionList::new(
    "show-motions",
    &[
        (rbs_scene::SHOW_MOTION_CUT, "Cut"),
        (rbs_scene::SHOW_MOTION_FADE, "Fade"),
        (rbs_scene::SHOW_MOTION_SLIDE, "Slide"),
        (rbs_scene::SHOW_MOTION_ZOOM, "Zoom"),
    ],
);

/// The way a scrolling source moves (ADR-0150).
pub const SCROLL_DIRECTIONS: OptionList<ScrollDirection> = OptionList::new(
    "scroll-directions",
    &[
        (ScrollDirection::Left, "Left"),
        (ScrollDirection::Right, "Right"),
        (ScrollDirection::Up, "Up"),
        (ScrollDirection::Down, "Down"),
    ],
);

/// Whether a scroll repeats (ADR-0150).
pub const SCROLL_REPEATS: OptionList<ScrollRepeat> = OptionList::new(
    "scroll-repeats",
    &[(ScrollRepeat::Loop, "Loop"), (ScrollRepeat::Once, "Once")],
);

/// Where a scroll starts (ADR-0150).
pub const SCROLL_STARTS: OptionList<ScrollStart> = OptionList::new(
    "scroll-starts",
    &[
        (ScrollStart::Inside, "Inside"),
        (ScrollStart::Outside, "Outside"),
    ],
);

/// What a scroll does when its source comes back (ADR-0152 phase 5).
pub const SCROLL_RETURNS: OptionList<OnReturn> = OptionList::new(
    "scroll-returns",
    &[
        (OnReturn::Restart, "Start over"),
        (OnReturn::Continue, "Continue"),
    ],
);

/// "Runs" of a web page, a display, window, application or camera (ADR-0152).
pub const PLACED_RUNS: OptionList<Run> = OptionList::new(
    "placed-runs",
    &[
        (Run::Placed, "While in a scene"),
        (Run::Shown, "While shown"),
        (Run::OnAir, "Only on air"),
    ],
);

/// "Runs" of a media file (ADR-0152). `placed` is left out until a film that no shown
/// scene draws is really kept open (the engine prepares only scheduled nodes); a film
/// saved with it shows no choice.
pub const MEDIA_RUNS: OptionList<Run> = OptionList::new(
    "media-runs",
    &[(Run::Shown, "While shown"), (Run::OnAir, "Only on air")],
);

/// "When it comes back" of a media file (ADR-0152).
pub const MEDIA_RETURNS: OptionList<OnReturn> = OptionList::new(
    "media-returns",
    &[
        (OnReturn::Restart, "Start over"),
        (OnReturn::Resume, "Resume where it stopped"),
        (OnReturn::Continue, "Continue as if it kept playing"),
    ],
);

/// "When it comes back" of a web page (ADR-0152).
pub const BROWSER_RETURNS: OptionList<OnReturn> = OptionList::new(
    "browser-returns",
    &[
        (OnReturn::Continue, "Continue"),
        (OnReturn::Restart, "Reload"),
    ],
);

/// "Keep running for", in seconds (ADR-0152 decision 3).
pub const LINGERS: OptionList<u16> = OptionList::new(
    "lingers",
    &[
        (0, "Off"),
        (5, "5 s"),
        (10, "10 s"),
        (30, "30 s"),
        (60, "1 min"),
        (300, "5 min"),
    ],
);

/// Settings › Advanced › Log detail (ADR-0158 decision 7), in [`LogDetail::ALL`] order.
pub const LOG_DETAILS: OptionList<LogDetail> = OptionList::new(
    "log-details",
    &[
        (LogDetail::Errors, "Errors only"),
        (LogDetail::Warnings, "Warnings"),
        (LogDetail::Normal, "Normal"),
        (LogDetail::Detailed, "Detailed"),
        (LogDetail::Everything, "Everything"),
    ],
);

/// Settings › Recording › Cursor size (ADR-0247 decision 9), in percent; every
/// entry lies in `record_profile::CURSOR_LAYER_SIZE_RANGE`.
pub const CURSOR_SIZES: OptionList<u32> = OptionList::new(
    "cursor-sizes",
    &[
        (50, "50 %"),
        (75, "75 %"),
        (100, "100 %"),
        (150, "150 %"),
        (200, "200 %"),
        (300, "300 %"),
    ],
);

/// The first entry of an area's own log detail list: no level of its own.
pub const LOG_AREA_SAME: &str = "Same as Log detail";

/// `label` of list `id` in the language shown.
fn shown(id: &str, label: &str) -> String {
    rbs_ui::text::label(&format!("option.{id}.{}", label_key(label)), label)
}

/// [`CUSTOM_SIZE`] in the language shown.
pub fn custom_size_label() -> String {
    shown("vertical-sizes", CUSTOM_SIZE)
}

/// [`LOG_AREA_SAME`] in the language shown.
pub fn log_area_same_label() -> String {
    shown("log-areas", LOG_AREA_SAME)
}

/// Every label of every list here, for a translation catalogue (ADR-0213 decision 9).
pub fn all_labels() -> Vec<&'static str> {
    let mut all: Vec<&'static str> = EASING
        .labels()
        .chain(TRANSITION_KINDS.labels())
        .chain(SWIPE_DIRECTIONS.labels())
        .chain(SHOW_MOTIONS.labels())
        .chain(SCROLL_DIRECTIONS.labels())
        .chain(SCROLL_REPEATS.labels())
        .chain(SCROLL_STARTS.labels())
        .chain(SCROLL_RETURNS.labels())
        .chain(PLACED_RUNS.labels())
        .chain(MEDIA_RUNS.labels())
        .chain(MEDIA_RETURNS.labels())
        .chain(BROWSER_RETURNS.labels())
        .chain(LINGERS.labels())
        .chain(LOG_DETAILS.labels())
        .chain(CURSOR_SIZES.labels())
        .chain([LOG_AREA_SAME, CUSTOM_SIZE])
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// The key a label has in its list's context: lower case, every run of other
/// characters one `-` ("Ease in-out" is `ease-in-out`, "5 s" is `5-s`).
fn label_key(label: &str) -> String {
    let mut key = String::with_capacity(label.len());
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            key.push(c.to_ascii_lowercase());
        } else if !key.ends_with('-') && !key.is_empty() {
            key.push('-');
        }
    }
    key.trim_end_matches('-').to_owned()
}

/// Every label of every list here as a labelled entry for the translation catalogue,
/// context `option.<list id>.<label key>` (ADR-0273 decisions 1 and 7), sorted by
/// context. The vertical sizes ("1080x1920") are not text and are left out.
pub fn label_entries() -> Vec<rbs_params::labels::LabelEntry> {
    fn list<T: Copy + PartialEq>(out: &mut Vec<rbs_params::labels::LabelEntry>, l: OptionList<T>) {
        for label in l.labels() {
            out.push(rbs_params::labels::LabelEntry::new(
                format!("option.{}.{}", l.id, label_key(label)),
                label,
            ));
        }
    }
    let mut out = Vec::new();
    list(&mut out, EASING);
    list(&mut out, TRANSITION_KINDS);
    list(&mut out, SWIPE_DIRECTIONS);
    list(&mut out, SHOW_MOTIONS);
    list(&mut out, SCROLL_DIRECTIONS);
    list(&mut out, SCROLL_REPEATS);
    list(&mut out, SCROLL_STARTS);
    list(&mut out, SCROLL_RETURNS);
    list(&mut out, PLACED_RUNS);
    list(&mut out, MEDIA_RUNS);
    list(&mut out, MEDIA_RETURNS);
    list(&mut out, BROWSER_RETURNS);
    list(&mut out, LINGERS);
    list(&mut out, LOG_DETAILS);
    list(&mut out, CURSOR_SIZES);
    out.push(rbs_params::labels::LabelEntry::new(
        "option.vertical-sizes.custom",
        CUSTOM_SIZE,
    ));
    out.push(rbs_params::labels::LabelEntry::new(
        "option.log-areas.same-as-log-detail",
        LOG_AREA_SAME,
    ));
    rbs_params::labels::tidy(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cursor_size_can_be_drawn_and_100_is_offered() {
        for (size, _) in CURSOR_SIZES.items() {
            assert!(crate::record_profile::CURSOR_LAYER_SIZE_RANGE.contains(size));
        }
        assert_eq!(
            CURSOR_SIZES.at(CURSOR_SIZES.index(crate::record_profile::CURSOR_LAYER_SIZE_DEFAULT)),
            Some(crate::record_profile::CURSOR_LAYER_SIZE_DEFAULT)
        );
    }

    fn distinct<T: Copy + PartialEq + std::fmt::Debug>(list: OptionList<T>) {
        for (i, (v, label)) in list.items().iter().enumerate() {
            assert!(!label.is_empty());
            assert_eq!(list.index(*v), i as i32, "{v:?}");
            assert_eq!(list.at(i as i32), Some(*v));
        }
        assert_eq!(list.at(-1), None);
        assert_eq!(list.at(list.items().len() as i32), None);
    }

    #[test]
    fn every_list_maps_indexes_both_ways() {
        distinct(EASING);
        distinct(TRANSITION_KINDS);
        distinct(SWIPE_DIRECTIONS);
        distinct(SCROLL_DIRECTIONS);
        distinct(SCROLL_REPEATS);
        distinct(SCROLL_STARTS);
        distinct(SCROLL_RETURNS);
        distinct(PLACED_RUNS);
        distinct(MEDIA_RUNS);
        distinct(MEDIA_RETURNS);
        distinct(BROWSER_RETURNS);
        distinct(LINGERS);
        distinct(LOG_DETAILS);
    }

    #[test]
    fn log_details_follow_the_settings_order() {
        for (i, d) in LogDetail::ALL.iter().enumerate() {
            assert_eq!(LOG_DETAILS.index(*d), d.index());
            assert_eq!(LOG_DETAILS.at(i as i32), Some(*d));
        }
    }

    #[test]
    fn transition_kinds_follow_the_scene_model_order() {
        let kinds: Vec<_> = TRANSITION_KINDS.items().iter().map(|(k, _)| *k).collect();
        assert_eq!(kinds, TransitionKind::ALL);
    }

    #[test]
    fn lists_hold_every_stored_name() {
        // A value the document format knows but a list leaves out could not be shown.
        for name in ["linear", "ease-in-out"] {
            let e = GlideEasing::parse(name).expect(name);
            assert!(EASING.items().iter().any(|(v, _)| *v == e), "{name}");
        }
        for name in ["left", "right", "up", "down"] {
            let d = SwipeDirection::parse(name).expect(name);
            assert!(
                SWIPE_DIRECTIONS.items().iter().any(|(v, _)| *v == d),
                "{name}"
            );
        }
    }

    #[test]
    fn indexes_the_window_used_before_stay() {
        // Saved UI state and the .slint index checks (`transition-kind == 2` is Move)
        // rely on these positions.
        assert_eq!(TRANSITION_KINDS.index(TransitionKind::Move), 2);
        assert_eq!(TRANSITION_KINDS.index(TransitionKind::Stinger), 5);
        assert_eq!(EASING.index(GlideEasing::EaseInOut), 1);
        assert_eq!(SCROLL_RETURNS.index(OnReturn::Continue), 1);
        assert_eq!(SCROLL_DIRECTIONS.index(ScrollDirection::Down), 3);
    }

    #[test]
    fn all_labels_are_collected() {
        let all = all_labels();
        assert!(all.contains(&"Ease in-out"));
        assert!(all.contains(&"Stinger"));
        assert!(all.contains(&"Start over"));
    }

    #[test]
    fn label_entries_have_one_text_per_context() {
        let entries = label_entries();
        assert_eq!(rbs_params::labels::conflict(&entries), None);
        assert!(
            entries
                .iter()
                .any(|e| { e.context == "option.easing.ease-in-out" && e.msgid == "Ease in-out" })
        );
        assert!(
            entries
                .iter()
                .any(|e| e.context == "option.lingers.5-s" && e.msgid == "5 s")
        );
        // Every label of `all_labels` is in the entries, and nothing else is.
        let mut texts: Vec<&str> = entries.iter().map(|e| e.msgid.as_str()).collect();
        texts.sort_unstable();
        texts.dedup();
        assert_eq!(texts, all_labels());
    }

    #[test]
    fn label_keys_are_well_formed_contexts() {
        for e in label_entries() {
            assert!(
                e.context
                    .split('.')
                    .all(|p| !p.is_empty() && !p.starts_with('-') && !p.ends_with('-')),
                "{}",
                e.context
            );
        }
    }

    #[test]
    fn window_files_take_the_lists_from_here() {
        // ADR-0213 decision 6: a list the window shows is not written in `.slint` again.
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let written = [
            r#"[@tr("Linear"), @tr("Ease in-out")]"#,
            r#"@tr("Cut"), @tr("Fade"), @tr("Move")"#,
            r#"[@tr("Left"), @tr("Right"), @tr("Up"), @tr("Down")]"#,
            r#"[@tr("Loop"), @tr("Once")]"#,
            r#"[@tr("Inside"), @tr("Outside")]"#,
            r#"[@tr("Start over"), @tr("Continue")]"#,
            r#"@tr("While shown"), @tr("Only on air")"#,
            r#"[@tr("Continue"), @tr("Reload")]"#,
            r#"@tr("Resume where it stopped")"#,
            r#"[@tr("Off"), @tr("5 s")"#,
            r#"@tr("Errors only"), @tr("Warnings")"#,
            r#"@tr("Rec. 709"), @tr("Rec. 601")"#,
            r#"[@tr("Automatic"), @tr("Limited"), @tr("Full")]"#,
            r#"@tr("Countdown"), @tr("Stopwatch")"#,
            r#"[@tr("Left"), @tr("Centre"), @tr("Right")]"#,
            r#"["1080x1920", "720x1280""#,
        ];
        let mut dirs = vec![ui];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("ui folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "slint") {
                    let text = std::fs::read_to_string(&path).expect("slint file");
                    for list in written {
                        assert!(!text.contains(list), "{} writes {list}", path.display());
                    }
                }
            }
        }
    }
}
