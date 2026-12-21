//! Command categories (ADR-0050): what a command is about, for filtering long command
//! lists.

/// What a command is about, for filtering long command lists (Settings › Shortcuts).
/// Unlike `Menu`, it follows the thing a command acts on: output profiles and scene
/// collections are under File in the menu bar, but have a category of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    /// Scenes, studio mode and transitions.
    Scene,
    /// Sources, their items on the canvas and their filters.
    Source,
    /// Sound: mute, monitoring, the mixer and loudness.
    Audio,
    /// Stream, recording, replay buffer, virtual camera, markers and canvases.
    Output,
    /// Output profiles and scene collections.
    Profiles,
    /// Workspaces, areas, panels, projectors, the toolbar and the look.
    Layout,
    /// The rest: edit history, Settings, the RBS menu, automation rules and commands of
    /// plugins.
    App,
}

/// Command id prefixes (ending in `.`) or whole base ids, first match wins, so the
/// sound commands of sources and scenes come before `source.` and `scene.`.
const CATEGORY_RULES: &[(&str, Category)] = &[
    ("source.muted.toggle", Category::Audio),
    ("source.mixer_hidden.toggle", Category::Audio),
    ("source.monitor", Category::Audio),
    ("source.monitor_solo.toggle", Category::Audio),
    ("source.sends", Category::Audio),
    ("scene.audio.", Category::Audio),
    ("mixer.", Category::Audio),
    ("ui.mixer.", Category::Audio),
    ("loudness.", Category::Audio),
    ("profile.", Category::Profiles),
    ("collection.direct_transition", Category::Scene),
    ("collection.", Category::Profiles),
    ("ui.profile.", Category::Profiles),
    ("ui.collection.", Category::Profiles),
    ("scene.", Category::Scene),
    ("ui.scene.", Category::Scene),
    ("canvas.studio_mode.toggle", Category::Scene),
    ("canvas.transition", Category::Scene),
    ("ui.transition.", Category::Scene),
    ("source.", Category::Source),
    ("media.", Category::Source),
    ("item.", Category::Source),
    ("filter.", Category::Source),
    ("ui.source.", Category::Source),
    ("ui.group.", Category::Source),
    ("ui.properties.", Category::Source),
    ("stream.", Category::Output),
    ("record.", Category::Output),
    ("output.", Category::Output),
    ("replay.", Category::Output),
    ("vcam.", Category::Output),
    ("marker.", Category::Output),
    ("screenshot.", Category::Output),
    ("canvas.", Category::Output),
    ("ui.guest.", Category::Output),
    ("ui.workspace.", Category::Layout),
    ("ui.area.", Category::Layout),
    ("ui.layout.", Category::Layout),
    ("ui.panel.", Category::Layout),
    ("ui.browser_panel.", Category::Layout),
    ("ui.projector.", Category::Layout),
    ("ui.preview.", Category::Layout),
    // The Scenes panel's view options (ADR-0251).
    ("ui.scenes.", Category::Layout),
    ("ui.toolbar.", Category::Layout),
    ("ui.theme.", Category::Layout),
    ("ui.experience.", Category::Layout),
    ("ui.density.", Category::Layout),
    ("edit.", Category::App),
    ("ui.settings.", Category::App),
    ("ui.app_menu.", Category::App),
    ("ui.help.", Category::App),
    ("ui.window.", Category::App),
    ("automation.", Category::App),
    ("ui.automation.", Category::App),
];

impl Category {
    /// Every category, in the order a filter row shows them.
    pub const ALL: [Category; 7] = [
        Category::Scene,
        Category::Source,
        Category::Audio,
        Category::Output,
        Category::Profiles,
        Category::Layout,
        Category::App,
    ];

    /// The category's title.
    pub fn title(self) -> String {
        use crate::text::catalogue::command::entry as t;
        crate::text::show_entry(match self {
            Category::Scene => &t::command_category_scene,
            Category::Source => &t::command_category_source,
            Category::Audio => &t::command_category_audio,
            Category::Output => &t::command_category_output,
            Category::Profiles => &t::command_category_profiles,
            Category::Layout => &t::command_category_layout,
            Category::App => &t::command_category_app,
        })
    }

    /// The category of a command id, with or without parameters. Ids of plugins and
    /// ids this version does not know are [`Category::App`].
    pub fn of(id: &str) -> Category {
        Self::rule(id).unwrap_or(Category::App)
    }

    /// The rule that matches `id`'s base, if any.
    pub(super) fn rule(id: &str) -> Option<Category> {
        let base = id.split('?').next().unwrap_or(id);
        CATEGORY_RULES
            .iter()
            .find(|(p, _)| {
                if p.ends_with('.') {
                    base.starts_with(p)
                } else {
                    base == *p
                }
            })
            .map(|(_, c)| *c)
    }
}
