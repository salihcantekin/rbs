//! Turns the rbs-ui model into the plain data the Slint views draw.

use rbs_ui::frame::{HandleTarget, WindowFlat};
use rbs_ui::layout::{Axis, Node, RailAt, Rect};
use rbs_ui::panel::{BUILT_IN_PANELS, PanelId, built_in};
use rbs_ui::workspace::{Side, Window};
use rbs_ui::{LiveState, LiveStatus, Workspace};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{
    EdgeTabData, HandleData, PanelEntry, RailData, StackData, TabData, WorkspaceEntry,
};

/// Title of a panel in the language shown; unknown panels show their id.
pub fn title(id: &PanelId) -> String {
    use rbs_ui::text::{Message, show, show_entry};
    let Some(info) = built_in(id) else {
        return id.as_str().to_owned();
    };
    // A browser panel is titled by its definition (ADR-0278 decision 3).
    if id.base() == crate::browser_panel_ui::BASE {
        return crate::browser_panel_ui::name(id).unwrap_or_else(|| info.title_text());
    }
    match id.param("canvas") {
        // The vertical canvas's picture is named by its canvas (ADR-0093 decision 7).
        Some("vertical") if id.base() == "rbs.program" => {
            show_entry(&rbs_ui::text::catalogue::panel::entry::panel_vertical)
        }
        Some(c) => show(&Message::panel_of_canvas(info.title_text(), c)),
        None => info.title_text(),
    }
}

/// The icon of a panel in edge tabs and collapsed strips (design system icon set).
pub fn panel_icon(id: &PanelId) -> &'static str {
    if id.param("canvas") == Some("vertical") {
        return "canvas-vertical";
    }
    match id.base() {
        "rbs.stats" => "grid",
        "rbs.outputs" => "copy",
        "rbs.library" => "image",
        "rbs.guests" => "user",
        "rbs.automation" => "bolt",
        "rbs.browser" => "globe",
        _ => "window",
    }
}

/// The main window's edge tabs on the left, right and bottom edges, in file order.
pub fn edge_tabs(win: &Window) -> [Vec<EdgeTabData>; 3] {
    let mut out: [Vec<EdgeTabData>; 3] = Default::default();
    if let Some(m) = win.main() {
        for g in &m.auto_hide {
            let edge = match g.edge {
                Side::Left => 0,
                Side::Right => 1,
                Side::Bottom => 2,
            };
            out[edge].extend(g.tabs.iter().map(|id| EdgeTabData {
                id: id.as_str().into(),
                title: title(id).into(),
                icon: panel_icon(id).into(),
                size: g.size as f32,
            }));
        }
    }
    out
}

/// Tab stacks, dividers and the Transition rail (ADR-0064) of one window, for its
/// view, with the canvas in studio mode or not.
pub fn window_view(
    window: usize,
    win: &Window,
    area: Rect,
    maximized: Option<&PanelId>,
    studio_mode: bool,
) -> (Vec<StackData>, Vec<HandleData>, RailData) {
    let WindowFlat {
        stacks,
        handles,
        rail,
        bottom: _,
    } = shown_flat(win, area, maximized, studio_mode);
    let rail = rail.map_or_else(RailData::default, |(r, at)| RailData {
        shown: true,
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
        below: at == RailAt::Below,
    });
    let trees = win.trees();
    // The main window's centre keeps one expanded stack and a panel (ADR-0049): its
    // last expanded stack offers no Collapse, and a centre of one stack no Auto-hide.
    let centre = win.main().map(|m| &m.centre);
    let centre_stacks = centre.map_or(0, Node::stack_count);
    let centre_expanded = centre.map_or(0, |c| {
        (0..centre_stacks)
            .filter(|&i| c.stack(i).is_some_and(|t| !t.collapsed))
            .count()
    });
    let lone_centre = centre.is_some_and(|c| matches!(c, Node::Tabs(_)));
    // Preview and Program in the studio split are not collapsed or auto-hidden
    // (ADR-0064 decision 4).
    let in_studio =
        |s: &rbs_ui::layout::StackRect| s.stack >= rbs_ui::layout::PICTURES_PREVIEW_STACK;
    let stacks = stacks
        .into_iter()
        .map(|s| StackData {
            can_collapse: !in_studio(&s)
                && (s.collapsed || s.stack >= centre_stacks || centre_expanded > 1),
            can_hide: win.is_main() && !in_studio(&s) && !(s.stack < centre_stacks && lone_centre),
            takes_drop: s.stack < rbs_ui::layout::PICTURES_PREVIEW_STACK,
            window: window as i32,
            stack: s.stack as i32,
            x: s.rect.x,
            y: s.rect.y,
            w: s.rect.w,
            h: s.rect.h,
            tabs: ModelRc::new(VecModel::from(
                s.tabs
                    .iter()
                    .map(|id| TabData {
                        id: id.as_str().into(),
                        title: title(id).into(),
                        known: built_in(id).is_some(),
                        icon: panel_icon(id).into(),
                    })
                    .collect::<Vec<_>>(),
            )),
            active: s.active as i32,
            collapsed: s.collapsed,
        })
        .collect();
    let handles = handles
        .into_iter()
        .enumerate()
        .map(|(i, h)| {
            let percent = match h.target {
                HandleTarget::Tree(t) => trees.get(t).map_or(0, |l| percent_before(l, &h.handle)),
                // An area's edge: its size as a share of the window's content.
                HandleTarget::Area(side) => win.main().map_or(0, |m| {
                    let size = m.area(side).size as f32;
                    (100.0 * size / h.handle.extent.max(1.0))
                        .round()
                        .clamp(0.0, 100.0) as i32
                }),
            };
            HandleData {
                window: window as i32,
                index: i as i32,
                x: h.handle.rect.x,
                y: h.handle.rect.y,
                w: h.handle.rect.w,
                h: h.handle.rect.h,
                horizontal: h.handle.axis == Axis::Horizontal,
                percent,
            }
        })
        .collect();
    (stacks, handles, rail)
}

/// Window `win` laid out in `area` as it is shown: with panel `maximized` alone over
/// the whole content when the window holds it (ADR-0049 decision 2).
pub fn shown_flat(
    win: &Window,
    area: Rect,
    maximized: Option<&PanelId>,
    studio_mode: bool,
) -> WindowFlat {
    let flat = win.flatten_in(area, studio_mode);
    maximized
        .and_then(|p| rbs_ui::frame::maximized(&flat, area, p))
        .unwrap_or(flat)
}

/// Share of the pane before a handle, in percent of the pair it divides.
fn percent_before(layout: &Node, h: &rbs_ui::layout::Handle) -> i32 {
    let mut node = layout;
    for &i in &h.path {
        match node {
            Node::Split(s) => match s.children.get(i) {
                Some(c) => node = c,
                None => return 0,
            },
            Node::Tabs(_) => return 0,
            // A rail edge: the rail's width within its limits.
            Node::Pictures(p) => {
                let (lo, hi) = rbs_ui::layout::RAIL_SIZE_RANGE;
                let share = (p.rail_size.clamp(lo, hi) - lo) as f32 / (hi - lo) as f32;
                return (100.0 * share).round() as i32;
            }
        }
    }
    match node {
        Node::Split(s) => {
            let a = s.ratios.get(h.index).copied().unwrap_or(0.0);
            let b = s.ratios.get(h.index + 1).copied().unwrap_or(0.0);
            if a + b > 0.0 {
                (100.0 * a / (a + b)).round() as i32
            } else {
                0
            }
        }
        Node::Tabs(_) | Node::Pictures(_) => 0,
    }
}

/// Whether the Guests panel is offered: the feature is on, or an older workspace still
/// holds it open (it then shows a notice, so it can be closed).
fn guests_listed(ws: &Workspace, feature: bool) -> bool {
    feature || PanelId::parse("rbs.guests").is_ok_and(|id| ws.is_open(&id))
}

/// The Panels menu: built-in panels, then any unknown panels that are open.
pub fn panel_entries(ws: &Workspace) -> Vec<PanelEntry> {
    panel_entries_with(ws, rbs_app::guest_feature::enabled())
}

/// [`panel_entries`] with the guest feature's state given, so tests do not read the
/// environment.
fn panel_entries_with(ws: &Workspace, guests: bool) -> Vec<PanelEntry> {
    let mut out: Vec<PanelEntry> = BUILT_IN_PANELS
        .iter()
        .filter_map(|p| PanelId::parse(p.id).ok())
        // Transition is the studio rail beside the pictures (ADR-0064), listed only
        // where an older workspace still has it as a panel.
        .filter(|id| id.as_str() != "rbs.transition" || ws.is_open(id))
        // Go live and Record live in the window frame (ADR-0073), so the Live controls
        // panel is listed only where an older workspace still has it open.
        .filter(|id| id.as_str() != "rbs.live-controls" || ws.is_open(id))
        // Guests is listed only while the guest feature is on (ADR-0209).
        .filter(|id| id.as_str() != "rbs.guests" || guests_listed(ws, guests))
        // Browser panels are listed by the Browser panels submenu (ADR-0278 decision 4).
        .filter(|id| id.base() != crate::browser_panel_ui::BASE)
        // Automation is listed only while it is turned on in Settings (owner,
        // 2026-12-17), or where the panel is still open.
        .filter(|id| {
            id.as_str() != "rbs.automation" || crate::automation_page::on() || ws.is_open(id)
        })
        .map(|id| PanelEntry {
            open: ws.is_open(&id),
            title: title(&id).into(),
            id: id.as_str().into(),
        })
        .collect();
    for id in ws.panels() {
        if built_in(id).is_none() || id.param("canvas").is_some() {
            out.push(PanelEntry {
                id: id.as_str().into(),
                title: title(id).into(),
                open: true,
            });
        }
    }
    out
}

/// Workspace menu entries.
pub fn workspace_entries(names: &[(String, bool)], current: &str) -> Vec<WorkspaceEntry> {
    names
        .iter()
        .map(|(n, built_in)| WorkspaceEntry {
            name: rbs_ui::builtin::shown_name(n).into(),
            built_in: *built_in,
            current: rbs_ui::workspace::same_name(n, current),
        })
        .collect()
}

/// Live indicator state code used by the view (0 off, 1 live, 2 recording, 3 both).
pub fn live_code(live: &LiveStatus) -> i32 {
    match live.state() {
        LiveState::Off => 0,
        LiveState::Live => 1,
        LiveState::Recording => 2,
        LiveState::LiveAndRecording => 3,
    }
}

/// Names of a floating window's panels, for its title.
pub fn panel_names(layout: &Node) -> SharedString {
    let names: Vec<String> = layout.panels().into_iter().map(title).collect();
    names.join(", ").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_ui::builtin;
    use slint::Model;

    #[test]
    fn edit_workspace_view() {
        let ws = builtin::edit();
        let (stacks, handles, rail) =
            window_view(0, &ws.windows[0], Rect::sized(1440.0, 860.0), None, false);
        assert!(!rail.shown, "no rail outside studio mode");
        // Program is hidden outside studio mode; the Pictures leaf is no stack but
        // reports its pictures (ADR-0073).
        assert_eq!(stacks.len(), ws.windows[0].stack_count() + 1);
        assert!(
            !stacks
                .iter()
                .any(|s| s.tabs.iter().any(|t| t.id == "rbs.program"))
        );
        let (on, _, rail) = window_view(0, &ws.windows[0], Rect::sized(1440.0, 860.0), None, true);
        assert_eq!(on.len(), ws.windows[0].stack_count() + 2);
        assert!(rail.shown && !rail.below);
        assert!(!handles.is_empty());
        assert!(handles.iter().all(|h| (0..=100).contains(&h.percent)));
        let mixer = stacks
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == "rbs.mixer"))
            .unwrap();
        assert_eq!(mixer.tabs.row_count(), 1);
        let [left, right, bottom] = edge_tabs(&ws.windows[0]);
        assert!(bottom.is_empty());
        // The Library is the left edge tab (ADR-0075).
        assert_eq!(left.len(), 1);
        assert_eq!(right.len(), 2);
        assert!(
            !stacks
                .iter()
                .any(|s| s.tabs.iter().any(|t| t.id == "rbs.live-controls"))
        );
        let preview = stacks
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == "rbs.preview"))
            .unwrap();
        assert!(!preview.can_collapse && !preview.can_hide);
        assert!(mixer.can_collapse && mixer.can_hide);
        assert!(mixer.tabs.iter().all(|t| t.known));
    }

    #[test]
    fn titles_and_menu() {
        let p = PanelId::parse("rbs.program?canvas=vertical").unwrap();
        assert_eq!(title(&p), "Vertical");
        assert_eq!(panel_icon(&p), "canvas-vertical");
        let other = PanelId::parse("rbs.preview?canvas=vertical").unwrap();
        assert_eq!(title(&other), "Preview (vertical)");
        let plugin = PanelId::parse("com.example.chat").unwrap();
        assert_eq!(title(&plugin), "com.example.chat");
        let mut ws = builtin::minimal();
        ws.open(plugin).unwrap();
        let entries = panel_entries_with(&ws, false);
        // Every built-in panel but Transition, Live controls, Guests (the guest
        // feature is off unless a run turns it on), Automation (off until turned on
        // in Settings) and Browser panel (its own submenu), and the plugin's.
        assert_eq!(entries.len(), BUILT_IN_PANELS.len() - 4);
        assert!(!entries.iter().any(|e| e.id.starts_with("rbs.browser")));
        assert!(!entries.iter().any(|e| e.id == "rbs.automation"));
        assert!(!entries.iter().any(|e| e.id == "rbs.guests"));
        let with = panel_entries_with(&ws, true);
        assert!(with.iter().any(|e| e.id == "rbs.guests" && !e.open));
        assert!(!entries.iter().any(|e| e.id == "rbs.transition"));
        assert!(!entries.iter().any(|e| e.id == "rbs.live-controls"));
        assert!(entries.iter().any(|e| e.id == "rbs.program" && e.open));
        assert!(entries.iter().any(|e| e.id == "rbs.mixer" && !e.open));
    }

    #[test]
    fn live_codes() {
        let mut l = LiveStatus::default();
        assert_eq!(live_code(&l), 0);
        l.live = true;
        l.recording = true;
        assert_eq!(live_code(&l), 3);
    }
}
