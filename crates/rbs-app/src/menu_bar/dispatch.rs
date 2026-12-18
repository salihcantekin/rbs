//! Command dispatch helpers for [`super::run`], split by command domain.

use rbs_api::types::OutputKind;
use rbs_scene::model::SourceMonitor;
use rbs_ui::LayoutCommand as L;
use rbs_ui::command::CommandId;
use rbs_ui::panel::PanelId;
use rbs_ui::workspace::MixerOrientation;

use crate::studio_ui::stream_delay::DelayStep;
use crate::title_bar::WindowCommand;

use super::{
    AddWhat, EXISTING, MixerBulk, Run, Shown, TrackOp, arrange, density_from_id, entry_op,
    heard_source, open_settings, output_kind, panel_of, panel_ops, rail_at, scene_position,
    scenes_view, side, size_of, view_menu,
};

pub(super) fn run_picker(id: &CommandId, param: &str, state: &Shown<'_>) -> Option<Run> {
    // `source.add?kind=K` opens the device picker of that kind; a bare one does
    // nothing (the menu is opened by the buttons).
    if id.base() == "source.add" {
        let what = match id.param(param)? {
            EXISTING => AddWhat::Existing,
            k => AddWhat::Kind(state.studio.kind_code_for_api(k)?),
        };
        return Some(Run::AddSource(what));
    }
    let value = id.param(param)?.to_owned();
    Some(match id.base() {
        "ui.workspace.select" => Run::Workspace(value),
        "ui.panel.select" => Run::Panel(value),
        "ui.panel.move" => Run::MovePanel(panel_of(id)?, value),
        "filter.add" if id.param("bus").is_some() => {
            Run::Track(TrackOp::AddFilter(id.param("bus")?.to_owned(), value))
        }
        "filter.add" => Run::AddFilter(state.source(id).ok()?.id, value),
        "filter.flip_live" => {
            let (filter, key) = value.split_once(':')?;
            Run::FlipFilterLive(filter.parse().ok()?, key.to_owned())
        }
        "source.monitor" => {
            Run::SourceMonitor(state.source(id).ok()?.id, SourceMonitor::from_name(&value)?)
        }
        "ui.mixer.orientation" => Run::MixerOrientation(MixerOrientation::parse(&value)?),
        "ui.scenes.view" => scenes_view::picked(&value)?,
        "profile.select" => Run::Profile(value),
        "collection.select" => Run::Collection(value),
        "collection.direct_transition" => {
            Run::DirectTransition(rbs_scene::TransitionKind::parse(&value)?)
        }
        "ui.theme.select" => Run::SelectTheme(value),
        "ui.experience.select" => {
            Run::SelectExperience(crate::background::Experience::from_id(&value)?)
        }
        "ui.density.select" => Run::SelectDensity(density_from_id(&value)?),
        "output.with_vertical" => Run::WithVertical(
            output_kind(id)?,
            match value.as_str() {
                "on" => true,
                "off" => false,
                _ => return None,
            },
        ),
        "scene.select" => Run::Scene(value.parse().ok()?),
        b if view_menu::owns(b) => view_menu::picked(id, &value)?,
        "canvas.auto_layout" => {
            use rbs_api::request::VerticalLayout as V;
            Run::AutoLayoutVertical(match value.as_str() {
                "fit" => V::Fit,
                "fill" => V::Fill,
                "stack" => V::Stack,
                _ => return None,
            })
        }
        base if arrange::picks(base) => return arrange::picked(id, &value, state),
        _ => return None,
    })
}

pub(super) fn run_ui(id: &CommandId, state: &Shown<'_>, on: bool) -> Option<Run> {
    Some(match id.base() {
        "ui.area.toggle" => Run::Layout(L::SetAreaVisible {
            side: side(id)?,
            visible: !on,
        }),
        "ui.area.hide_all" => Run::Layout(L::SetAllAreasVisible(false)),
        "ui.area.show_all" => Run::Layout(L::SetAllAreasVisible(true)),
        "ui.layout.reset_sizes" => Run::Layout(L::ResetSizes),
        "ui.layout.studio_rail" => Run::Layout(L::SetStudioRail(rail_at(id)?)),
        "ui.layout.rail_size" => Run::Layout(L::SetRailSize(id.param("px")?.parse().ok()?)),
        "ui.toolbar.reset" => Run::Layout(L::ResetToolbar),
        "ui.workspace.reset" => Run::Layout(L::ResetWorkspace),
        "ui.theme.reload" => Run::ReloadThemes,
        "ui.settings.open" => open_settings(id)?,
        "ui.app_menu.open" => Run::OpenAppMenu,
        "ui.help.whats_new" => Run::OpenWhatsNew,
        base if base.starts_with("ui.window.") => Run::Window(WindowCommand::from_id(base)?),
        "ui.collection.import_obs" => Run::OpenObsImport,
        "ui.guest.share" => Run::OpenGuest(true),
        "ui.guest.add" => Run::OpenGuest(false),
        "ui.panel.maximize" => Run::Maximize(panel_of(id)?, !on),
        "ui.panel.auto_hide" => Run::AutoHide(panel_of(id)?),
        "ui.workspace.save" => Run::SaveWorkspace,
        base if entry_op(base).is_some() => {
            let (kind, op) = entry_op(base)?;
            Run::Entry(kind, op, id.param("name").map(str::to_owned))
        }
        "ui.workspace.save_as" => Run::SaveWorkspaceAs(id.param("name").map(str::to_owned)),
        "ui.layout.lock" => Run::Layout(L::SetLocked(!on)),
        "ui.layout.undo" => Run::LayoutHistory(true),
        "ui.layout.redo" => Run::LayoutHistory(false),
        "ui.panel.collapse" | "ui.panel.float" | "ui.panel.full_height" => {
            panel_ops::run(state, id, on)?
        }
        "ui.panel.close" => Run::Layout(L::ClosePanel(panel_of(id)?)),
        "ui.projector.open" => Run::Projector(Shown::projector_canvas(id)?, true),
        "ui.projector.close" => Run::Projector(Shown::projector_canvas(id)?, false),
        base if scenes_view::owns(base) => scenes_view::run(id, on)?,
        _ => return None,
    })
}

pub(super) fn run_scene_source(id: &CommandId, state: &Shown<'_>, on: bool) -> Option<Run> {
    Some(match id.base() {
        "edit.undo" => Run::UndoEdit(true),
        "edit.redo" => Run::UndoEdit(false),
        "canvas.studio_mode.toggle" => Run::StudioMode(!on),
        "canvas.vertical_preview.toggle" => {
            let panel = PanelId::parse(crate::studio_ui::VERTICAL_PANEL).ok()?;
            Run::Layout(if on {
                L::ClosePanel(panel)
            } else {
                L::OpenPanel(panel)
            })
        }
        "canvas.transition" => Run::Transition,
        "ui.transition.rehearse" => Run::Rehearse,
        "scene.position" => Run::ScenePosition(u32::try_from(scene_position(id)?).ok()?),
        "scene.next" => Run::SceneStep(1),
        "scene.previous" => Run::SceneStep(-1),
        "scene.add" => Run::AddScene,
        "scene.duplicate" if id.param("sources") == Some("copied") => {
            Run::DuplicateSceneWithCopies(state.scene(id).ok()?)
        }
        "scene.duplicate" => Run::DuplicateScene(state.scene(id).ok()?),
        "source.duplicate" => Run::DuplicateSource(state.source(id).ok()?.id),
        "source.copy_attributes" => Run::CopyAttributes(state.source(id).ok()?.id),
        "ui.source.paste_attributes" => Run::OpenAttributes(state.source(id).ok()?.id, true),
        "ui.source.reset" => Run::OpenAttributes(state.source(id).ok()?.id, false),
        "scene.rename" => {
            Run::RenameScene(state.scene(id).ok()?, id.param("name").map(str::to_owned))
        }
        "scene.remove" => Run::RemoveScene(state.scene(id).ok()?),
        "ui.scene.transition" => Run::SceneTransition(state.scene(id).ok()?),
        "source.rename" => Run::RenameSource(
            state.source(id).ok()?.id,
            id.param("name").map(str::to_owned),
        ),
        "source.reload" => Run::ReloadSource(state.source(id).ok()?.id),
        "source.settings" => Run::OpenSourceSettings(state.source(id).ok()?.id),
        "ui.properties.show" => {
            let tab = match id.param("tab")? {
                "transform" => 0,
                "filters" => 1,
                "audio" => 2,
                "source" => 3,
                _ => return None,
            };
            Run::ShowProperties {
                source: state.source(id).ok()?.id,
                tab,
            }
        }
        "source.delete" => Run::DeleteSource(state.source(id).ok()?.id),
        "item.remove" => Run::RemoveFromScene(state.source(id).ok()?.id),
        "item.move" => Run::MoveSource(state.source(id).ok()?.id, layer_direction(id)?),
        "scene.move" => Run::MoveScene(state.scene(id).ok()?, layer_direction(id)?),
        "source.active.toggle" => Run::SetSourceActive(state.source(id).ok()?.id, !on),
        "item.visible.toggle" => Run::SourceVisible(state.source(id).ok()?.id, !on),
        "item.locked.toggle" => Run::SourceLocked(state.source(id).ok()?.id, !on),
        base if arrange::runs(base) => return arrange::run(id, state, on),
        "source.muted.toggle" => Run::SourceMuted(state.source(id).ok()?.id, !on),
        "source.mixer_hidden.toggle" => Run::SourceMixerHidden(state.source(id).ok()?.id, !on),
        "source.monitor_solo.toggle" => Run::SourceSolo(state.source(id).ok()?.id, !on),
        "loudness.shown.toggle" => Run::LoudnessShown(!on),
        "scene.audio.own_levels.toggle" => Run::SceneOwnLevels(state.scene(id).ok()?, !on),
        "scene.active.toggle" => Run::SceneActive(state.scene(id).ok()?, !on),
        "scene.audio.reset_source" => {
            Run::ResetSceneLevel(state.scene(id).ok()?, heard_source(id)?)
        }
        "loudness.reset" => Run::ResetLoudness,
        "mixer.hide_all" => Run::MixerBulk(MixerBulk::HideAll),
        "mixer.hide_muted" => Run::MixerBulk(MixerBulk::HideMuted),
        "mixer.unhide_all" => Run::MixerBulk(MixerBulk::ShowAll),
        _ => return None,
    })
}

pub(super) fn run_outputs(id: &CommandId, state: &Shown<'_>, on: bool) -> Option<Run> {
    Some(match id.base() {
        "stream.toggle" if state.studio.go_live_is_vertical() => {
            if on {
                Run::AskEndVerticalStream
            } else {
                Run::GoLiveVertical
            }
        }
        "stream.toggle" | "stream.main.toggle" => {
            let all =
                id.base() == "stream.toggle" && state.studio.with_vertical(OutputKind::Stream);
            if on {
                Run::AskEndStream(all)
            } else {
                Run::GoLive(all)
            }
        }
        "record.toggle" | "record.main.toggle" => {
            let all =
                id.base() == "record.toggle" && state.studio.with_vertical(OutputKind::Record);
            if on {
                Run::StopRecording(all)
            } else {
                Run::Record(all)
            }
        }
        "canvas.remove_vertical" => Run::RemoveVertical,
        "stream.vertical.toggle" if on => Run::AskEndVerticalStream,
        "stream.vertical.toggle" => Run::GoLiveVertical,
        "record.vertical.toggle" if on => Run::StopVerticalRecording,
        "record.vertical.toggle" => Run::RecordVertical,
        "vcam.toggle" => Run::VirtualCamera(!on),
        "replay.toggle" => Run::Replay(!on),
        "replay.save" => Run::SaveReplay,
        "marker.add" => Run::AddMarker,
        "screenshot.take" => Run::TakeScreenshot,
        "record.pause_toggle" => Run::PauseRecording,
        "stream.hold_toggle" => Run::HoldStream,
        "stream.safe_cut" => Run::StreamDelay(DelayStep::Cut),
        "stream.safe_return" => Run::StreamDelay(DelayStep::Return),
        "stream.restore_delay" => Run::StreamDelay(DelayStep::Restore),
        "stream.end_now" => Run::StreamDelay(DelayStep::EndNow),
        "output.break_toggle" => Run::Break,
        "canvas.add_vertical" => Run::AddVertical,
        "canvas.vertical_size" => {
            let (w, h) = size_of(id)?;
            Run::VerticalSize(w, h)
        }
        _ => return None,
    })
}

fn layer_direction(id: &CommandId) -> Option<rbs_api::request::LayerDirection> {
    use rbs_api::request::LayerDirection::*;
    Some(match id.param("direction")? {
        "up" => Up,
        "down" => Down,
        "front" => Front,
        "back" => Back,
        _ => return None,
    })
}
