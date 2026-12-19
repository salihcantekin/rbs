//! The look of every window: the themes in use, resolved and copied into each window's
//! `Theme` and `Tokens` globals (themes spec, "Applying"; ADR-0057).
//!
//! Two slots: slot 0 is used while the OS scheme is dark, slot 1 while it is light. In
//! `system` mode they hold the appearance's `dark` and `light` themes, in `fixed` mode
//! both hold its `theme`. A user theme that cannot be used falls back to the built-in
//! theme of its base, so a light user keeps light. `RBS_TOKENS=<file>`
//! (another complete token file), `RBS_THEME=<dark|light>` and
//! `RBS_EFFECTS=<calm|glow|glass|tactile>` (both slots' effects, for the UI measure mode,
//! ADR-0120 decision 13) are development aids that win over the appearance choice.

use std::path::Path;

use rbs_ui::text::Message as Msg;
use rbs_ui::tokens::{Base, ResolvedTheme, Tokens as TokenFile};
use rbs_user_data::theme::read_base;
use rbs_user_data::{Appearance, ThemeId, UserData};

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use crate::ui::{Theme, Tokens};

// `slot`, `apply_tokens` and `SLOT_TOKENS`, generated from the token file.
pub use rbs_app_ui::tokens_apply::*;

/// Text a font must draw for the UI language (English until Fluent strings exist):
/// a family without these glyphs is skipped (rule U8).
pub const SAMPLE_TEXT: &str = "AaBbCcGgQqXxYyZz0123456789";

/// Which font families are installed and draw a text.
pub trait FontCatalog {
    /// True when `family` is installed and its default face maps every character of
    /// `sample`.
    fn has_family(&mut self, family: &str, sample: &str) -> bool;

    /// Every installed family a user can name, sorted by name without regard to case
    /// (the theme editor's font menu). Families whose names start with a dot are the
    /// OS's own and are left out.
    fn families(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// The fonts of this computer, read only when a theme names a family (P13).
#[derive(Default)]
pub struct SystemFonts(Option<fontique::Collection>);

impl FontCatalog for SystemFonts {
    fn has_family(&mut self, family: &str, sample: &str) -> bool {
        let fonts = self.0.get_or_insert_with(|| {
            fontique::Collection::new(fontique::CollectionOptions::default())
        });
        let Some(info) = fonts.family_by_name(family) else {
            return false;
        };
        let Some(face) = info.default_font() else {
            return false;
        };
        let Some(data) = face.load(None) else {
            return false;
        };
        let Some(map) = face.charmap_index().charmap(data.as_ref()) else {
            return false;
        };
        sample.chars().all(|c| map.map(c).is_some_and(|g| g != 0))
    }

    fn families(&mut self) -> Vec<String> {
        let fonts = self.0.get_or_insert_with(|| {
            fontique::Collection::new(fontique::CollectionOptions::default())
        });
        sorted_families(fonts.family_names())
    }
}

/// The names a user can pick, sorted without regard to case, each once.
fn sorted_families<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = names
        .filter(|n| !n.is_empty() && !n.starts_with('.'))
        .map(str::to_owned)
        .collect();
    out.sort_by_cached_key(|n| n.to_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// The families of `all` whose names contain `filter`, without regard to case.
pub fn matching_families<'a>(all: &'a [String], filter: &str) -> Vec<&'a str> {
    let filter = filter.trim().to_lowercase();
    all.iter()
        .filter(|n| filter.is_empty() || n.to_lowercase().contains(&filter))
        .map(String::as_str)
        .collect()
}

/// Most suggestions the font field shows while typing.
pub const FONT_SUGGESTIONS: usize = 8;

/// Suggestions for the family being typed: the last comma-separated part of `text`.
/// Names that start with it come first, then names that contain it, both without
/// regard to case and in `all`'s order; at most [`FONT_SUGGESTIONS`]. None while that
/// part is empty or already names a family exactly.
pub fn suggest_families<'a>(all: &'a [String], text: &str) -> Vec<&'a str> {
    let typed = text.rsplit(',').next().unwrap_or("").trim().to_lowercase();
    if typed.is_empty() || all.iter().any(|n| n.to_lowercase() == typed) {
        return Vec::new();
    }
    let lower: Vec<(usize, String)> = all
        .iter()
        .enumerate()
        .map(|(i, n)| (i, n.to_lowercase()))
        .collect();
    let starts = lower.iter().filter(|(_, n)| n.starts_with(&typed));
    let inside = lower
        .iter()
        .filter(|(_, n)| !n.starts_with(&typed) && n.contains(&typed));
    starts
        .chain(inside)
        .take(FONT_SUGGESTIONS)
        .map(|(i, _)| all[*i].as_str())
        .collect()
}

/// `text` with its last comma-separated part replaced by `family`, the families
/// before it kept as typed (each trimmed, joined by ", ").
pub fn complete_family(text: &str, family: &str) -> String {
    let mut parts: Vec<&str> = text.split(',').map(str::trim).collect();
    parts.pop();
    parts.retain(|p| !p.is_empty());
    parts.push(family);
    parts.join(", ")
}

/// The first family of `families` the catalogue has with `sample`; empty (the OS UI
/// font) if none.
pub fn choose_font(families: &[String], fonts: &mut dyn FontCatalog, sample: &str) -> String {
    families
        .iter()
        .find(|f| fonts.has_family(f, sample))
        .cloned()
        .unwrap_or_default()
}

/// The look in use: the token file the themes resolve on and the two slots.
pub struct Look {
    /// The built-in token file, or the `RBS_TOKENS` one.
    pub file: TokenFile,
    /// The resolved themes of the two slots (OS dark, OS light).
    pub themes: [ResolvedTheme; 2],
    /// The window font of each slot (empty: the OS UI font).
    pub fonts: [String; 2],
}

/// Reads the look: the token file, the appearance choice and the themes it names.
/// `None` keeps the values compiled into `tokens.slint` (only if the built-in file
/// stopped parsing after the build). The `String` says what could not be used.
/// Reads `appearance.toml`. Start passes the value [`load_with_appearance`] already
/// holds, so the file is not read twice.
pub fn load(data: &UserData, fonts: &mut dyn FontCatalog) -> (Option<Look>, Option<String>) {
    resolve_look(data, fonts, None)
}

/// [`load`] using an appearance that was already read. `appearance.toml` is not
/// read again. `error` is the reason that read failed.
pub fn load_with_appearance(
    data: &UserData,
    fonts: &mut dyn FontCatalog,
    appearance: Appearance,
    error: Option<rbs_user_data::DataError>,
) -> (Option<Look>, Option<String>) {
    resolve_look(data, fonts, Some((appearance, error)))
}

fn resolve_look(
    data: &UserData,
    fonts: &mut dyn FontCatalog,
    read: Option<(Appearance, Option<rbs_user_data::DataError>)>,
) -> (Option<Look>, Option<String>) {
    let mut notes = Vec::new();
    let Some(file) = token_file(&mut notes) else {
        return (None, join(notes));
    };
    let appearance = match dev_theme() {
        Some(base) => Appearance::new(
            rbs_user_data::AppearanceMode::Fixed,
            ThemeId::BuiltIn(Base::Dark),
            ThemeId::BuiltIn(Base::Light),
            ThemeId::BuiltIn(base),
        ),
        None => {
            let (a, err) = read.unwrap_or_else(|| data.appearance());
            if let Some(e) = err {
                notes.push(t(&Msg::app_lk_appearance_unread(e.to_string())));
            }
            a
        }
    };
    let [dark, light] = appearance.slots();
    let mut themes = [
        resolve(&file, data, dark, Base::Dark, &mut notes),
        resolve(&file, data, light, Base::Light, &mut notes),
    ];
    if let Some(setting) = dev_effects() {
        for t in &mut themes {
            force_effects(&file, t, setting);
        }
    }
    pack(&mut themes, &appearance);
    let fonts = [
        choose_font(&themes[0].font_family, fonts, SAMPLE_TEXT),
        choose_font(&themes[1].font_family, fonts, SAMPLE_TEXT),
    ];
    (
        Some(Look {
            file,
            themes,
            fonts,
        }),
        join(notes),
    )
}

/// The token file: `RBS_TOKENS` when set and usable, else the built-in one. Why a set
/// file is not used goes to `notes`.
pub fn token_file(notes: &mut Vec<String>) -> Option<TokenFile> {
    match std::env::var_os("RBS_TOKENS") {
        Some(path) if !path.is_empty() => match read(Path::new(&path)) {
            Ok(file) => Some(file),
            Err(why) => {
                notes.push(why);
                TokenFile::built_in().ok()
            }
        },
        _ => TokenFile::built_in().ok(),
    }
}

fn join(notes: Vec<String>) -> Option<String> {
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// The theme `id` resolved on `file`; when it cannot be used, the built-in theme of
/// its base if the base can be read, else `fallback` (ADR-0057 decision 5).
pub fn resolve(
    file: &TokenFile,
    data: &UserData,
    id: &ThemeId,
    fallback: Base,
    notes: &mut Vec<String>,
) -> ResolvedTheme {
    let user = match id {
        ThemeId::BuiltIn(base) => return file.built_in_theme(*base),
        ThemeId::User(user) => user,
    };
    let themes = data.themes();
    let (base, why) = match themes.load(user) {
        Ok(entry) => match file.resolve(&entry.document) {
            Ok(theme) => return theme,
            Err(problems) => (
                entry.document.base,
                t(&Msg::app_lk_theme_unused(
                    entry.name.as_str(),
                    problems.to_string(),
                )),
            ),
        },
        Err(e) => (
            read_base(&themes.path(user)).unwrap_or(fallback),
            t(&Msg::app_lk_theme_unread(user.to_string(), e.to_string())),
        ),
    };
    notes.push(t(&Msg::app_lk_built_in_instead(why, base_label(base))));
    file.built_in_theme(base)
}

/// The name a built-in theme shows in the UI.
pub fn base_label(base: Base) -> String {
    match base {
        Base::Dark => rbs_ui::text::show(&rbs_ui::text::Message::app_w_dark()),
        Base::Light => rbs_ui::text::show(&rbs_ui::text::Message::app_w_light()),
    }
}

fn read(path: &Path) -> Result<TokenFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        rbs_ui::text::show(&rbs_ui::text::Message::app_w_token_file_unreadable(
            path.display().to_string(),
            e.to_string(),
        ))
    })?;
    TokenFile::parse(&text).map_err(|e| {
        rbs_ui::text::show(&rbs_ui::text::Message::app_w_token_file_unused(
            path.display().to_string(),
            e.to_string(),
        ))
    })
}

/// The effects `RBS_EFFECTS` asks for.
pub fn dev_effects() -> Option<rbs_ui::tokens::Effects> {
    std::env::var("RBS_EFFECTS")
        .ok()
        .and_then(|n| rbs_ui::tokens::Effects::from_name(&n))
}

/// Gives `theme` the effects `setting` (a development aid): a token file without effect
/// tables gives calm.
fn force_effects(file: &TokenFile, theme: &mut ResolvedTheme, setting: rbs_ui::tokens::Effects) {
    let values = match &file.effects {
        Some(t) => t.values(setting),
        _ => rbs_ui::tokens::EffectValues::default(),
    };
    theme.effects = if values.is_calm() {
        rbs_ui::tokens::Effects::Calm
    } else {
        setting
    };
    theme.effect_values = values;
}

/// The theme `RBS_THEME` asks for.
pub fn dev_theme() -> Option<Base> {
    std::env::var("RBS_THEME")
        .ok()
        .and_then(|n| Base::from_name(&n))
}

/// Steps spacing on a freshly resolved pair. Compact reads those lengths and steps
/// them; a second call on the result would step again, so resolve first.
pub fn pack(themes: &mut [ResolvedTheme; 2], appearance: &Appearance) {
    for theme in themes {
        rbs_ui::tokens::apply_density(
            &mut theme.length,
            appearance.density,
            appearance.compact_steps,
        );
    }
}

/// Gives a window the look in use.
pub fn apply(theme: &Theme<'_>, tokens: &Tokens<'_>, look: Option<&Look>) {
    let Some(look) = look else {
        return;
    };
    let result = slot(&look.themes[0], &look.fonts[0])
        .and_then(|dark| Ok([dark, slot(&look.themes[1], &look.fonts[1])?]))
        .and_then(|slots| apply_tokens(theme, tokens, &look.file, slots));
    // The slot follows the real OS setting. A menu request below changes what
    // Palette reports, so it must not be what picks the slot.
    #[cfg(windows)]
    set_os_scheme(theme);
    if let Err(why) = result {
        rbs_core::warn!(rbs_core::log::Area::Ui, "token file not applied: {why}");
    }
    #[cfg(windows)]
    menus_follow(theme);
}

/// Points one window at the real OS scheme (0 dark, 1 light).
#[cfg(windows)]
pub fn set_os_scheme(theme: &Theme<'_>) {
    if let Some(slot) = rbs_app::shell::current().os_scheme_slot() {
        theme.set_os_scheme(slot);
    }
}

/// Asks Windows for the menu that matches the theme this window shows.
#[cfg(windows)]
pub fn menus_follow(theme: &Theme<'_>) {
    let base = theme.get_surface_base();
    let y = 0.2126 * f32::from(base.red())
        + 0.7152 * f32::from(base.green())
        + 0.0722 * f32::from(base.blue());
    let _ = rbs_app::shell::current().native_menu(y < 140.0);
}

#[cfg(test)]
mod drawn;

#[cfg(test)]
mod literals;

#[cfg(test)]
mod tests {

    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use rbs_ui::tokens::{BUILT_IN, Base, Color, ThemeBody, Tokens as TokenFile, TypeStyle};
    use rbs_user_data::{Appearance, AppearanceMode, EntryId, ThemeId, UserData};
    use slint::{ComponentHandle, Model};

    use super::{
        FontCatalog, Look, SLOT_EFFECTS, SLOT_TOKENS, apply_tokens, choose_font, complete_family,
        matching_families, resolve, slot, sorted_families, suggest_families,
    };
    use crate::ui::{MainWindow, Theme, Tokens};

    #[test]
    fn the_font_menu_lists_families_sorted_once_without_hidden_ones() {
        let names = ["menlo", ".SF NS", "Inter", "Arial", "inter", ""];
        let all = sorted_families(names.into_iter());
        assert_eq!(all, ["Arial", "Inter", "menlo"]);
        assert_eq!(matching_families(&all, " IN "), ["Inter"]);
        assert_eq!(matching_families(&all, ""), ["Arial", "Inter", "menlo"]);
        assert!(matching_families(&all, "zz").is_empty());
    }

    #[test]
    fn typing_suggests_names_that_start_with_the_last_part_first() {
        let all: Vec<String> = [
            "Arial",
            "Helvetica",
            "Helvetica Neue",
            "Inter",
            "Noto Sans Hebrew",
            "Shell",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            suggest_families(&all, "Inter, hel"),
            ["Helvetica", "Helvetica Neue", "Shell"]
        );
        assert_eq!(
            suggest_families(&all, "Hel"),
            ["Helvetica", "Helvetica Neue", "Shell"]
        );
        // Nothing typed after the last comma, or a full name: nothing to suggest.
        assert!(suggest_families(&all, "Inter, ").is_empty());
        assert!(suggest_families(&all, "").is_empty());
        assert!(suggest_families(&all, "arial").is_empty());
        assert!(suggest_families(&all, "zz").is_empty());
        let many: Vec<String> = (0..20).map(|i| format!("Font {i}")).collect();
        assert_eq!(
            suggest_families(&many, "font").len(),
            super::FONT_SUGGESTIONS
        );
    }

    #[test]
    fn completing_replaces_only_the_part_being_typed() {
        assert_eq!(
            complete_family("Inter, hel", "Helvetica"),
            "Inter, Helvetica"
        );
        assert_eq!(complete_family("hel", "Helvetica"), "Helvetica");
        assert_eq!(complete_family("", "Helvetica"), "Helvetica");
        assert_eq!(complete_family(" Inter ,, Me", "Menlo"), "Inter, Menlo");
    }

    fn window() -> MainWindow {
        i_slint_backend_testing::init_no_event_loop();
        MainWindow::new().expect("a headless window")
    }

    fn argb(c: Color) -> slint::Color {
        slint::Color::from_argb_u8(c.a, c.r, c.g, c.b)
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> TempDir {
            let d =
                std::env::temp_dir().join(format!("rbs-app-look-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            TempDir(d)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn slots(a: &ResolvedPair) -> [crate::ui::ThemeSlot; 2] {
        [slot(&a.0, "").unwrap(), slot(&a.1, "").unwrap()]
    }
    type ResolvedPair = (rbs_ui::tokens::ResolvedTheme, rbs_ui::tokens::ResolvedTheme);

    fn built_in_pair(file: &TokenFile) -> ResolvedPair {
        (
            file.built_in_theme(Base::Dark),
            file.built_in_theme(Base::Light),
        )
    }

    /// The built-in themes applied at run time give the values compiled into
    /// `tokens.slint`: the defaults and the generated setters agree.
    #[test]
    fn built_in_file_matches_the_compiled_defaults() {
        let w = window();
        let (theme, tokens) = (w.global::<Theme>(), w.global::<Tokens>());
        let before = (
            theme.get_slots().iter().collect::<Vec<_>>(),
            tokens.get_space_4(),
            tokens.get_motion_fast(),
            tokens.get_type_title_size(),
            tokens.get_type_title_weight(),
            tokens.get_size_window_min_w(),
        );
        let file = TokenFile::built_in().unwrap();
        apply_tokens(&theme, &tokens, &file, slots(&built_in_pair(&file))).unwrap();
        let after = (
            theme.get_slots().iter().collect::<Vec<_>>(),
            tokens.get_space_4(),
            tokens.get_motion_fast(),
            tokens.get_type_title_size(),
            tokens.get_type_title_weight(),
            tokens.get_size_window_min_w(),
        );
        assert_eq!(before, after);
        assert_eq!(after.0.len(), 2);
        assert_eq!(theme.get_font_family(), "");
    }

    /// Every themeable token is in the slot, and nothing else is (golden list).
    #[test]
    fn every_themeable_token_has_a_slot_field() {
        let file = TokenFile::built_in().unwrap();
        let mut expected: BTreeSet<&str> = rbs_ui::tokens::THEMEABLE
            .iter()
            .map(|t| t.name)
            .filter(|n| *n != rbs_ui::tokens::FONT_FAMILY)
            .collect();
        for n in file.themes[0].1.keys() {
            expected.insert(n);
        }
        let got: BTreeSet<&str> = SLOT_TOKENS.iter().copied().collect();
        assert_eq!(got, expected);
    }

    /// The effect fields of a slot (ADR-0120, ADR-0122), listed explicitly: they are not
    /// themeable one by one, so they are not in `SLOT_TOKENS`. Per kind: the key edge,
    /// whether the face is shaded, its gloss stop and its stops per state; a secondary
    /// and a danger button also have a rim and an inner glow. A SegmentedControl's chosen
    /// plate has its rest stops, and its own shadow and key edge, scaled into its track.
    #[test]
    fn the_slot_has_the_effect_fields() {
        let mut expected: Vec<String> = [
            "effects-on",
            "effects-shadow-blur",
            "effects-shadow-offset",
            "effects-shadow",
            "effects-halo-blur",
            "effects-halo",
            "effects-key-edge",
            "effects-press",
            "effects-rim-on",
            "effects-inner-blur",
            "effects-plate-shadow-blur",
            "effects-plate-shadow-offset",
            "effects-plate-key-edge",
            "effects-plate-glow-blur",
        ]
        .map(str::to_owned)
        .into();
        for (kind, states) in [
            ("primary", &["rest", "hover", "pressed"][..]),
            ("secondary", &["rest", "hover", "pressed"]),
            ("checked", &["rest", "hover"]),
            ("danger", &["rest", "hover"]),
            ("plate", &["rest"]),
        ] {
            for part in ["key", "shade", "stop"] {
                expected.push(format!("effects-{part}-{kind}"));
            }
            for state in states {
                expected.push(format!("effects-top-{kind}-{state}"));
                expected.push(format!("effects-bottom-{kind}-{state}"));
            }
            if kind == "secondary" || kind == "danger" {
                expected.push(format!("effects-rim-{kind}"));
                expected.push(format!("effects-inner-{kind}"));
            }
        }
        assert_eq!(SLOT_EFFECTS, expected);
    }

    /// Built-in themes are calm; a lively theme's slot carries what `effect_draw` gives,
    /// and compact density scales the effects into its smaller extent.
    #[test]
    fn a_theme_with_effects_fills_the_slot() {
        use rbs_ui::tokens::{KIND_DANGER, KIND_PRIMARY, KIND_SECONDARY};
        let file = TokenFile::built_in().unwrap();
        let calm = slot(&file.built_in_theme(Base::Dark), "").unwrap();
        assert!(!calm.effects_on);
        assert_eq!(calm.effects_press, 0.0);
        assert_eq!(calm.halo_clear, 0.0);
        assert!(!calm.effects_shade_primary && !calm.effects_rim_on);
        let mut body = ThemeBody::new(Base::Dark);
        body.effects = Some("tactile".into());
        let mut r = file.resolve(&body).unwrap();
        let s = slot(&r, "").unwrap();
        let fx = r.effect_draw();
        assert!(s.effects_on);
        assert_eq!(s.effects_key_edge, fx.key_edge);
        assert_eq!(s.effects_press, fx.press);
        assert_eq!(s.effects_shadow, argb(fx.shadow));
        assert_eq!(s.effects_key_primary, argb(fx.key[KIND_PRIMARY]));
        assert_eq!(s.effects_key_danger, argb(fx.key[KIND_DANGER]));
        assert_eq!(s.halo_clear, 0.0);
        rbs_ui::tokens::apply_density(&mut r.length, rbs_ui::tokens::Density::Compact, 1);
        let compact = slot(&r, "").unwrap();
        assert!(compact.effects_key_edge < s.effects_key_edge);
        assert!(compact.effects_press <= compact.effects_key_edge);
        // The chosen plate: its edge and shadow as `effect_draw` gives them, the shadow
        // within the track's room of one focus ring.
        assert_eq!(s.effects_plate_key_edge, fx.plate_key_edge);
        assert_eq!(
            s.effects_key_plate,
            argb(fx.key[rbs_ui::tokens::KIND_PLATE])
        );
        assert!(s.effects_plate_key_edge > 0.0);
        let ring = r.length["size.focus-ring"];
        assert!(compact.effects_plate_shadow_blur + compact.effects_plate_shadow_offset <= ring);
        // Glass: the finished stops of each kind and state, and its searched stop.
        body.effects = Some("glass".into());
        let r = file.resolve(&body).unwrap();
        let (s, fx) = (slot(&r, "").unwrap(), r.effect_draw());
        assert!(s.effects_shade_primary && s.effects_shade_secondary);
        assert_eq!(s.effects_stop_primary, fx.faces[KIND_PRIMARY].stop);
        assert_eq!(
            s.effects_top_primary_hover,
            argb(fx.faces[KIND_PRIMARY].top[1])
        );
        assert_eq!(
            s.effects_bottom_secondary_pressed,
            argb(fx.faces[KIND_SECONDARY].bottom[2])
        );
        assert_eq!(
            s.effects_bottom_danger_rest,
            argb(fx.faces[KIND_DANGER].bottom[0])
        );
        assert!(!s.effects_rim_on);
        assert_eq!(
            s.effects_stop_plate,
            fx.faces[rbs_ui::tokens::KIND_PLATE].stop
        );
        assert_eq!(
            s.effects_bottom_plate_rest,
            argb(fx.faces[rbs_ui::tokens::KIND_PLATE].bottom[0])
        );
        assert_eq!(s.effects_plate_shadow_blur, fx.plate_shadow_blur);
        // Glow: the halo, its clear zone, the rims and (in Light) the inner glow.
        for base in [Base::Dark, Base::Light] {
            let mut body = ThemeBody::new(base);
            body.effects = Some("glow".into());
            let mut r = file.resolve(&body).unwrap();
            let (s, fx) = (slot(&r, "").unwrap(), r.effect_draw());
            assert_eq!((s.halo_clear, s.effects_halo_blur), (13.0, 12.0));
            assert_eq!(s.effects_plate_glow_blur, fx.plate_glow_blur);
            assert!(s.effects_plate_glow_blur > 0.0);
            assert_eq!(s.effects_halo, argb(fx.halo));
            assert!(s.effects_rim_on && !s.effects_shade_primary);
            assert_eq!(s.effects_rim_secondary, argb(fx.rim[KIND_SECONDARY]));
            assert_eq!(s.effects_rim_danger, argb(fx.rim[KIND_DANGER]));
            assert_eq!(s.effects_inner_secondary, argb(fx.inner[KIND_SECONDARY]));
            assert!(
                s.effects_inner_secondary.alpha() > 0,
                "{base:?}: secondary inner glow should be active"
            );
            // The clear zone is the same in every density, because the halo is.
            rbs_ui::tokens::apply_density(&mut r.length, rbs_ui::tokens::Density::Compact, 3);
            assert_eq!(slot(&r, "").unwrap().halo_clear, 13.0);
        }
    }

    /// A user theme changes colours, lengths, durations, text styles and the font of
    /// an open window and of a window opened later; slot 1 holds the light theme.
    #[test]
    fn a_resolved_theme_changes_the_window_at_run_time() {
        let file = TokenFile::built_in().unwrap();
        let mut body = ThemeBody::new(Base::Dark);
        body.colors.insert(
            "color.surface.base".into(),
            Color::parse("#0b1020").unwrap(),
        );
        body.length.insert("radius.md".into(), 8.0);
        body.duration.insert("motion.fast".into(), 150);
        body.type_styles.insert(
            "type.title".into(),
            TypeStyle {
                size: 16,
                line: 22,
                weight: 700,
            },
        );
        let dark = file.resolve(&body).unwrap();
        let light = file.built_in_theme(Base::Light);
        let pair = [slot(&dark, "Inter").unwrap(), slot(&light, "").unwrap()];
        let first = window();
        for w in [first, MainWindow::new().expect("a window opened later")] {
            let (theme, tokens) = (w.global::<Theme>(), w.global::<Tokens>());
            apply_tokens(&theme, &tokens, &file, pair.clone()).unwrap();
            // The test backend reports no light scheme: slot 0 is active.
            assert_eq!(theme.get_active(), 0);
            assert_eq!(
                theme.get_surface_base(),
                slint::Color::from_rgb_u8(0x0b, 0x10, 0x20)
            );
            assert_eq!(tokens.get_radius_md(), 8.0);
            assert_eq!(tokens.get_motion_fast(), 150);
            assert_eq!(tokens.get_type_title_size(), 16.0);
            assert_eq!(tokens.get_type_title_weight(), 700);
            assert_eq!(theme.get_font_family(), "Inter");
            let slots: Vec<_> = theme.get_slots().iter().collect();
            assert_eq!(
                slots[1].surface_base,
                argb(light.colors["color.surface.base"])
            );
        }
    }

    /// A token file without a single value the app uses changes nothing.
    #[test]
    fn incomplete_file_changes_nothing() {
        let mut file =
            TokenFile::parse(&BUILT_IN.replace("\"step.nudge\" = 8", "\"step.nudge\" = 10"))
                .unwrap();
        let pair = slots(&built_in_pair(&file));
        file.length.remove("size.window.w");
        let w = window();
        let (theme, tokens) = (w.global::<Theme>(), w.global::<Tokens>());
        assert!(apply_tokens(&theme, &tokens, &file, pair).is_err());
        assert_eq!(tokens.get_step_nudge(), 8.0);
    }

    struct Fake(&'static [&'static str]);
    impl FontCatalog for Fake {
        fn has_family(&mut self, family: &str, sample: &str) -> bool {
            assert!(!sample.is_empty());
            self.0.contains(&family)
        }
    }

    #[test]
    fn the_first_installed_family_is_chosen() {
        let names = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let mut fonts = Fake(&["Segoe UI", "Helvetica Neue"]);
        assert_eq!(
            choose_font(
                &names(&["Inter", "Segoe UI", "Helvetica Neue"]),
                &mut fonts,
                "Aa"
            ),
            "Segoe UI"
        );
        assert_eq!(choose_font(&names(&["Inter"]), &mut fonts, "Aa"), "");
        assert_eq!(choose_font(&[], &mut fonts, "Aa"), "");
    }

    #[test]
    fn unusable_themes_fall_back_to_their_base() {
        let d = TempDir::new("fallback");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let file = TokenFile::built_in().unwrap();
        let mut notes = Vec::new();

        // A usable user theme resolves.
        let mut good = ThemeBody::new(Base::Light);
        good.length.insert("radius.md".into(), 8.0);
        let id = data.themes().create(&lock, "Soft", &good).unwrap();
        let r = resolve(&file, &data, &ThemeId::User(id), Base::Dark, &mut notes);
        assert_eq!(r.length["radius.md"], 8.0);
        assert!(notes.is_empty());

        // One that only breaks colour rules is used, with its warnings (ADR-0072).
        let mut loud = ThemeBody::new(Base::Light);
        let live = Color::parse("#c4262e").unwrap();
        loud.colors.insert("color.accent".into(), live);
        let id = data.themes().create(&lock, "Warned", &loud).unwrap();
        let r = resolve(&file, &data, &ThemeId::User(id), Base::Dark, &mut notes);
        assert_eq!(r.colors["color.accent"], live);
        assert!(!r.warnings.is_empty());
        assert!(notes.is_empty(), "{notes:?}");

        // One with an error: its base's built-in theme (light kept, not the slot's dark).
        let mut failing = ThemeBody::new(Base::Light);
        failing.length.insert("radius.md".into(), 500.0);
        let id = data.themes().create(&lock, "Loud", &failing).unwrap();
        let r = resolve(&file, &data, &ThemeId::User(id), Base::Dark, &mut notes);
        assert_eq!(r, file.built_in_theme(Base::Light));
        assert!(
            notes[0].contains("Loud") && notes[0].contains("Light"),
            "{notes:?}"
        );

        // One that does not load: the base read from its text.
        let broken = data.themes().path(&EntryId::parse("broken").unwrap());
        std::fs::write(
            &broken,
            "format = 1\nkind = \"theme\"\nbase = \"light\"\nbogus = 1\n",
        )
        .unwrap();
        let r = resolve(
            &file,
            &data,
            &ThemeId::User(EntryId::parse("broken").unwrap()),
            Base::Dark,
            &mut notes,
        );
        assert_eq!(r, file.built_in_theme(Base::Light));

        // A missing one, and a newer one: the slot's own default.
        let missing = ThemeId::User(EntryId::parse("gone").unwrap());
        assert_eq!(
            resolve(&file, &data, &missing, Base::Light, &mut notes),
            file.built_in_theme(Base::Light)
        );
        let newer = data.themes().path(&EntryId::parse("future").unwrap());
        std::fs::write(
            &newer,
            "format = 7\nkind = \"theme\"\nname = \"F\"\nx = <new>\n",
        )
        .unwrap();
        let future = ThemeId::User(EntryId::parse("future").unwrap());
        assert_eq!(
            resolve(&file, &data, &future, Base::Dark, &mut notes),
            file.built_in_theme(Base::Dark)
        );
        assert_eq!(notes.len(), 4);
    }

    #[test]
    fn appearance_modes_fill_the_slots() {
        let d = TempDir::new("modes");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let mut warm = ThemeBody::new(Base::Light);
        warm.length.insert("radius.md".into(), 9.0);
        let id = data.themes().create(&lock, "Warm", &warm).unwrap();
        let mut fonts = Fake(&[]);

        let system = Appearance::new(
            AppearanceMode::System,
            ThemeId::BuiltIn(Base::Light),
            ThemeId::User(id.clone()),
            ThemeId::BuiltIn(Base::Dark),
        );
        data.set_appearance(&lock, &system).unwrap();
        let (look, note) = super::load(&data, &mut fonts);
        let Look { themes, .. } = look.unwrap();
        assert!(note.is_none(), "{note:?}");
        // System mode is the built-in pair, even when the file names other themes.
        assert_eq!(themes[0].base, Base::Dark);
        assert_ne!(themes[1].length.get("radius.md").copied(), Some(9.0));

        let fixed = Appearance::new(
            AppearanceMode::Fixed,
            ThemeId::BuiltIn(Base::Dark),
            ThemeId::BuiltIn(Base::Light),
            ThemeId::User(id),
        );
        data.set_appearance(&lock, &fixed).unwrap();
        let themes = super::load(&data, &mut fonts).0.unwrap().themes;
        assert_eq!(themes[0], themes[1]);
        assert_eq!(themes[0].length["radius.md"], 9.0);
    }

    /// Compact spacing steps an open window, and loading the same choice again matches.
    #[test]
    fn compact_spacing_steps_an_open_window_and_a_second_load_matches() {
        let d = TempDir::new("compact");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let mut choice = Appearance::new(
            AppearanceMode::Fixed,
            ThemeId::BuiltIn(Base::Dark),
            ThemeId::BuiltIn(Base::Light),
            ThemeId::BuiltIn(Base::Dark),
        );
        choice.density = rbs_ui::tokens::Density::Compact;
        choice.compact_steps = 2;
        data.set_appearance(&lock, &choice).unwrap();
        let mut fonts = Fake(&[]);
        let look = super::load(&data, &mut fonts).0.expect("look");
        assert_eq!(look.themes[0].length["space.4"], 8.0);
        assert_eq!(look.themes[0].length["radius.md"], 6.0);
        let again = super::load(&data, &mut fonts).0.expect("look");
        assert_eq!(look.themes[0].length, again.themes[0].length);

        let w = window();
        let (theme, tokens) = (w.global::<Theme>(), w.global::<Tokens>());
        super::apply(&theme, &tokens, Some(&look));
        assert_eq!(tokens.get_space_4(), 8.0);
        assert_eq!(tokens.get_radius_md(), 6.0);
    }

    /// The appearance passed in is the one resolved. A later change to the file is
    /// not read.
    #[test]
    fn a_passed_appearance_is_used_without_reading_the_file_again() {
        let d = TempDir::new("passed");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let mut warm = ThemeBody::new(Base::Light);
        warm.length.insert("radius.md".into(), 9.0);
        let id = data.themes().create(&lock, "Warm", &warm).unwrap();
        let fixed = Appearance::new(
            AppearanceMode::Fixed,
            ThemeId::BuiltIn(Base::Dark),
            ThemeId::BuiltIn(Base::Light),
            ThemeId::User(id),
        );
        data.set_appearance(&lock, &fixed).unwrap();
        let mut fonts = Fake(&[]);

        let (from_file, file_note) = super::load(&data, &mut fonts);
        let (from_value, value_note) =
            super::load_with_appearance(&data, &mut fonts, fixed.clone(), None);
        assert_eq!(file_note, value_note);
        assert_eq!(from_file.unwrap().themes, from_value.unwrap().themes);

        // The file now says something else. The value already read still resolves.
        data.set_appearance(&lock, &Appearance::default()).unwrap();
        let (kept, kept_note) = super::load_with_appearance(&data, &mut fonts, fixed, None);
        assert!(kept_note.is_none(), "{kept_note:?}");
        assert_eq!(kept.unwrap().themes[0].length["radius.md"], 9.0);
        let reread = super::load(&data, &mut fonts).0.unwrap();
        assert_ne!(reread.themes[0].length.get("radius.md").copied(), Some(9.0));

        std::fs::write(d.0.join("appearance.toml"), "this is not toml\n").unwrap();
        let (broken, err) = data.appearance();
        let from_read = super::load(&data, &mut fonts).1;
        let from_passed = super::load_with_appearance(&data, &mut fonts, broken, err).1;
        assert_eq!(from_read, from_passed);
        assert!(
            from_passed
                .as_deref()
                .is_some_and(|n| n.contains("cannot be read")),
            "{from_passed:?}"
        );
    }
}
