//! Domain-grouped enabled checks for [`super::Shown`].

use rbs_ui::command::{CommandId, CommandState, Disabled};
use rbs_ui::projector::ProjectorCanvas;

use crate::studio_host::OutputCanvas;
use crate::studio_ui::filters::{bus_filter_types, filter_types_for};
use crate::studio_ui::{VerticalOut, rec_state, st_state};
use rbs_app::host_text::streaming_off;

use super::{
    EXISTING, EntryKind, Shown, arrange, entry_op, heard_source, panel_of, scene_position, side,
    size_of,
};

impl Shown<'_> {
    /// Enabled checks for edit, scene, source, item, filter, loudness, and mixer
    /// commands. Returns `None` when `id` belongs to another domain.
    pub(super) fn enabled_scene_source(&self, id: &CommandId) -> Option<Result<(), Disabled>> {
        let s = self.studio;
        Some(match id.base() {
            "edit.undo" => {
                if let Err(e) = self.running() {
                    return Some(Err(e));
                }
                s.next_undo
                    .as_ref()
                    .map(|_| ())
                    .ok_or_else(|| "Nothing to undo.".into())
            }
            "edit.redo" => {
                if let Err(e) = self.running() {
                    return Some(Err(e));
                }
                s.next_redo
                    .as_ref()
                    .map(|_| ())
                    .ok_or_else(|| "Nothing to redo.".into())
            }
            "source.add" => {
                if let Err(e) = self.running() {
                    return Some(Err(e));
                }
                if id.param("kind") == Some(EXISTING) && !s.has_existing_sources() {
                    Err("No other scene has a source to add.".into())
                } else {
                    Ok(())
                }
            }
            "canvas.studio_mode.toggle"
            | "collection.direct_transition"
            | "scene.add"
            | "canvas.add_vertical"
            | "loudness.shown.toggle"
            | "scene.select"
            | "filter.flip_live"
            | "scene.next"
            | "scene.previous" => self.running(),
            // An open panel can always be closed.
            "canvas.vertical_preview.toggle" if self.vertical_panel_open() => Ok(()),
            "canvas.vertical_preview.toggle" => self.running().and_then(|()| self.has_vertical()),
            "scene.duplicate"
            | "scene.rename"
            | "scene.audio.own_levels.toggle"
            | "scene.active.toggle"
            | "ui.scene.transition" => self.running().and_then(|()| self.scene(id).map(|_| ())),
            "scene.audio.reset_source" => self.running().and_then(|()| {
                let scene = self.scene(id)?;
                let source = heard_source(id).ok_or("No source is named.")?;
                if s.has_scene_level(scene, source) {
                    Ok(())
                } else {
                    Err("The scene uses the source's own level.".into())
                }
            }),
            "scene.remove" => self.running().and_then(|()| {
                self.scene(id)?;
                if s.scene_count() > 1 {
                    Ok(())
                } else {
                    Err("The last scene cannot be removed.".into())
                }
            }),
            "scene.move" => self.running().and_then(|()| {
                let scene = self.scene(id)?;
                let (up, down) = s.scene_ends(scene).ok_or("The scene is gone.")?;
                match id.param("direction") {
                    Some("up") | Some("front") if up => Ok(()),
                    Some("down") | Some("back") if down => Ok(()),
                    Some("up") | Some("front") => Err("This scene is already the first.".into()),
                    Some("down") | Some("back") => Err("This scene is already the last.".into()),
                    _ => Err("Choose which way to move the scene.".into()),
                }
            }),
            "scene.position" => self.running().and_then(|()| {
                scene_position(id)
                    .map(|_| ())
                    .ok_or_else(|| "No scene is at this position.".into())
            }),
            "source.active.toggle"
            | "source.duplicate"
            | "source.copy_attributes"
            | "ui.source.reset"
            | "item.visible.toggle"
            | "source.rename"
            | "source.delete"
            | "item.remove" => self.running().and_then(|()| self.source(id).map(|_| ())),
            "ui.source.paste_attributes" => self.running().and_then(|()| {
                self.source(id)?;
                match s.attributes_clipboard {
                    Some(_) => Ok(()),
                    None => Err("Copy a source's attributes first.".into()),
                }
            }),
            "item.move" => self.enabled_item_move(id),
            "filter.add" if id.param("bus").is_some() => {
                self.running().and_then(|()| match id.param("type") {
                    Some(t) if !bus_filter_types().iter().any(|(_, i)| i == t) => {
                        Err("That filter type is not available for a track.".into())
                    }
                    _ => Ok(()),
                })
            }
            "filter.add" => self.running().and_then(|()| {
                id.param("source").ok_or("No source is selected.")?;
                let pointer = self.studio.takes_pointer_filters(self.source(id)?.id);
                match id.param("type") {
                    Some(t)
                        if !filter_types_for(id.param("audio") == Some("1"), pointer)
                            .iter()
                            .any(|(_, i)| i == t) =>
                    {
                        Err("That filter type is not available for this source.".into())
                    }
                    _ => Ok(()),
                }
            }),
            "source.reload" => self.running().and_then(|()| {
                if self.source(id)?.reloadable {
                    Ok(())
                } else {
                    Err("This source has nothing to open again.".into())
                }
            }),
            "source.settings" => self.running().and_then(|()| {
                if self.source(id)?.has_settings {
                    Ok(())
                } else {
                    Err("This source has no settings window.".into())
                }
            }),
            "ui.properties.show" => self.enabled_properties_tab(id),
            base if arrange::is_arrange(base) => self.arrange_enabled(id),
            "item.locked.toggle" => self.running().and_then(|()| {
                if self.source(id)?.picture {
                    Ok(())
                } else {
                    Err("The source has no picture.".into())
                }
            }),
            "source.muted.toggle"
            | "source.mixer_hidden.toggle"
            | "source.monitor"
            | "source.monitor_solo.toggle" => self.running().and_then(|()| {
                if self.source(id)?.audio {
                    Ok(())
                } else {
                    Err("The source has no sound in the Mixer.".into())
                }
            }),
            "loudness.reset" => self.running().and_then(|()| {
                if s.loudness_shown() {
                    Ok(())
                } else {
                    Err("Loudness is not shown.".into())
                }
            }),
            "mixer.hide_all" | "mixer.hide_muted" | "mixer.unhide_all" => {
                self.running().and_then(|()| {
                    let (shown, muted, hidden) = s.mixer_counts();
                    match id.base() {
                        "mixer.hide_all" if shown == 0 => Err("Every source is hidden.".into()),
                        "mixer.hide_muted" if muted == 0 => Err("No shown source is muted.".into()),
                        "mixer.unhide_all" if hidden == 0 => Err("No source is hidden.".into()),
                        _ => Ok(()),
                    }
                })
            }
            "canvas.transition" | "ui.transition.rehearse" => self.running().and_then(|()| {
                if s.studio_mode {
                    Ok(())
                } else {
                    Err("Studio mode is off.".into())
                }
            }),
            _ => return None,
        })
    }

    fn enabled_item_move(&self, id: &CommandId) -> Result<(), Disabled> {
        self.running()?;
        let f = self.source(id)?;
        if !f.picture {
            return Err("This source has no layer.".into());
        }
        if f.locked {
            return Err("Unlock the source to change its layer order.".into());
        }
        match id.param("direction") {
            Some("up") | Some("front") if f.can_up => Ok(()),
            Some("down") | Some("back") if f.can_down => Ok(()),
            Some("up") | Some("front") => Err("This source is already the top layer.".into()),
            Some("down") | Some("back") => Err("This source is already the bottom layer.".into()),
            _ => Err("Say whether to move the source forward or back.".into()),
        }
    }

    fn enabled_properties_tab(&self, id: &CommandId) -> Result<(), Disabled> {
        self.running()?;
        let f = self.source(id)?;
        match id.param("tab") {
            Some("filters") if f.picture => Ok(()),
            Some("filters") => Err("This source has no picture filters.".into()),
            Some("source") if f.reloadable => Ok(()),
            Some("source") => Err("This source has no target to change.".into()),
            Some("audio") if f.audio => Ok(()),
            Some("audio") => Err("This source has no sound.".into()),
            Some("transform") if f.picture => Ok(()),
            Some("transform") => Err("This source has no picture.".into()),
            _ => Err("Say which Properties tab to open.".into()),
        }
    }

    /// Enabled checks for workspace, area, panel, library entry, toolbar, and projector
    /// UI commands.
    pub(super) fn enabled_ui(&self, id: &CommandId) -> Option<Result<(), Disabled>> {
        Some(match id.base() {
            "ui.area.toggle" => match side(id) {
                Some(sd) if self.areas().any(|(a, has, _)| a == sd && has) => Ok(()),
                _ => Err("This area has no panels.".into()),
            },
            "ui.area.hide_all" | "ui.area.show_all" => {
                if self.areas().any(|(_, has, _)| has) {
                    Ok(())
                } else {
                    Err("No area beside the centre has panels.".into())
                }
            }
            "ui.preview.guide" | "ui.preview.zoom" => self.running(),
            "ui.panel.maximize" => match panel_of(id) {
                Some(p) if self.workspace.is_open(&p) => Ok(()),
                _ => Err("The panel is not open.".into()),
            },
            "ui.profile.new"
            | "ui.profile.duplicate"
            | "ui.profile.rename"
            | "ui.profile.delete"
            | "ui.profile.import"
            | "ui.profile.export"
            | "ui.collection.new"
            | "ui.collection.duplicate"
            | "ui.collection.rename"
            | "ui.collection.delete"
            | "ui.collection.import"
            | "ui.collection.export" => {
                let Some((kind, op)) = entry_op(id.base()) else {
                    return Some(Err("Unknown command.".into()));
                };
                self.studio
                    .entry_blocked(kind == EntryKind::Collection, op.name())
                    .map_err(Disabled::from)
            }
            "ui.layout.undo" if !self.can_undo => Err("There is no layout change to undo.".into()),
            "ui.layout.redo" if !self.can_redo => Err("There is no layout change to redo.".into()),
            "ui.panel.collapse"
            | "ui.panel.auto_hide"
            | "ui.panel.move"
            | "ui.panel.float"
            | "ui.panel.close"
            | "ui.panel.full_height" => self.panel_enabled(id),
            "ui.layout.rail_size" => match (self.workspace.studio_rail(), id.param("px")) {
                (None, _) => Err("This workspace has no Preview and Program side by side in \
                                  the centre."
                    .into()),
                (Some(_), Some(px)) if px.parse::<u32>().is_ok() => Ok(()),
                _ => Err("The width is a whole number of pixels.".into()),
            },
            "ui.layout.studio_rail" => match self.workspace.studio_rail() {
                Some(_) => Ok(()),
                None => Err("This workspace has no Preview and Program side by side in \
                             the centre."
                    .into()),
            },
            "ui.workspace.reset" => match rbs_ui::builtin::by_name(&self.workspace.name) {
                None => Err("Only a built-in workspace has a default layout.".into()),
                Some(mut d) => {
                    d.name.clone_from(&self.workspace.name);
                    if d == *self.workspace {
                        Err("The workspace already has its default layout.".into())
                    } else {
                        Ok(())
                    }
                }
            },
            "ui.toolbar.reset" => match self.workspace.toolbar {
                Some(_) => Ok(()),
                None => Err("The toolbar already has its default items.".into()),
            },
            "ui.projector.open" => {
                if !cfg!(any(target_os = "macos", windows)) {
                    return Some(Err("Projectors need macOS or Windows.".into()));
                }
                if self.projector_kept(id) {
                    return Some(Ok(()));
                }
                self.running()
                    .and_then(|()| match Self::projector_canvas(id) {
                        Some(ProjectorCanvas::Main) => Ok(()),
                        Some(ProjectorCanvas::Vertical) => self.has_vertical(),
                        Some(ProjectorCanvas::HostView) if rbs_app::guest_feature::enabled() => {
                            Ok(())
                        }
                        Some(ProjectorCanvas::HostView) => Err("Guests are turned off.".into()),
                        None => Err("Name a canvas.".into()),
                    })
            }
            "ui.projector.size" => self.projector_window(id).map(|_| ()),
            // Also one waiting for its canvas.
            "ui.projector.close" if self.projector_kept(id) => Ok(()),
            "ui.projector.close" => Err("The projector is not open.".into()),
            // A line that informs: never run.
            "ui.projector.shared" => self
                .projector_window(id)
                .and_then(|_| Err("The size a video call receives from this window.".into())),
            _ => return None,
        })
    }

    /// Enabled checks for streaming, recording, virtual camera, replay, marker, and
    /// vertical-canvas output commands.
    pub(super) fn enabled_outputs(&self, id: &CommandId) -> Option<Result<(), Disabled>> {
        let s = self.studio;
        Some(match id.base() {
            // Only Go live is refused while streaming is off, never End stream (ADR-0148 d. 8).
            "stream.toggle" if !s.streaming_shows() => Err(streaming_off().into()),
            "stream.main.toggle" if !s.stream_shows(OutputCanvas::Main) => {
                Err(streaming_off().into())
            }
            "stream.toggle" if s.go_live_is_vertical() => {
                CommandId::parse("stream.vertical.toggle")
                    .map_err(Disabled::from)
                    .and_then(|v| self.enabled(&v))
            }
            "stream.toggle" | "stream.main.toggle" => match s.st_state {
                st_state::LIVE | st_state::STARTING => Ok(()),
                st_state::ENDING => Err("The stream is ending.".into()),
                _ => self.running().and_then(|()| {
                    if s.rec_state != rec_state::OFF {
                        return Err("Stop the recording to go live.".into());
                    }
                    s.cannot_record.clone().map_or(Ok(()), |r| Err(r.into()))
                }),
            },
            "vcam.toggle" => {
                let c = self.camera;
                if c.sending {
                    Ok(())
                } else if !c.available {
                    Err("The virtual camera is not available on this computer.".into())
                } else {
                    self.running().and_then(|()| {
                        if !c.ready {
                            Err("Add the virtual camera in Settings, Virtual camera.".into())
                        } else {
                            Ok(())
                        }
                    })
                }
            }
            "replay.toggle" => self.running(),
            "stream.hold_toggle" => self.running().and_then(|()| {
                if s.st_state == st_state::LIVE || matches!(s.vertical_st, VerticalOut::On) {
                    Ok(())
                } else {
                    Err("Hold works while a stream is live.".into())
                }
            }),
            "stream.safe_cut"
            | "stream.safe_return"
            | "stream.restore_delay"
            | "stream.end_now" => self
                .running()
                .and_then(|()| delay_enabled(id.base(), s.delay_code())),
            "output.break_toggle" => self.running().and_then(|()| {
                let live = s.st_state == st_state::LIVE || matches!(s.vertical_st, VerticalOut::On);
                let recording = s.rec_state == rec_state::RECORDING
                    || matches!(s.vertical_rec, VerticalOut::On);
                if live || recording {
                    Ok(())
                } else {
                    Err("Break works while a stream is live or a recording runs.".into())
                }
            }),
            "record.pause_toggle" => self.running().and_then(|()| {
                let vertical = matches!(s.vertical_rec, VerticalOut::On);
                if s.rec_state == rec_state::RECORDING || vertical {
                    Ok(())
                } else {
                    Err("Pause works while a recording runs.".into())
                }
            }),
            "marker.add" => self.running().and_then(|()| {
                let vertical = matches!(s.vertical_rec, VerticalOut::On);
                if s.rec_state == rec_state::RECORDING || vertical {
                    Ok(())
                } else {
                    Err("Markers are added while a recording runs.".into())
                }
            }),
            "canvas.auto_layout" => self.running().and_then(|()| self.has_vertical()),
            "canvas.vertical_size" => self.running().and_then(|()| {
                self.has_vertical()?;
                if size_of(id).is_none() {
                    return Err("Say the width and height in pixels.".into());
                }
                if s.vertical_st.busy() || s.vertical_rec.busy() {
                    return Err("Stop the vertical outputs first.".into());
                }
                Ok(())
            }),
            "canvas.remove_vertical" => self.running().and_then(|()| {
                self.has_vertical()?;
                if s.vertical_st.busy() || s.vertical_rec.busy() {
                    return Err("Stop the vertical outputs first.".into());
                }
                Ok(())
            }),
            "replay.save" => self.running().and_then(|()| {
                if self.replay.can_save {
                    Ok(())
                } else if self.replay.armed {
                    Err("A clip is being saved.".into())
                } else {
                    Err("Arm the replay buffer first.".into())
                }
            }),
            "stream.vertical.toggle" => match s.vertical_st {
                VerticalOut::On | VerticalOut::Starting => Ok(()),
                VerticalOut::Ending => Err("The vertical stream is ending.".into()),
                VerticalOut::Off => self.running().and_then(|()| {
                    self.has_vertical()?;
                    if !s.stream_available(OutputCanvas::Vertical) {
                        return Err(streaming_off().into());
                    }
                    s.cannot_record.clone().map_or(Ok(()), |r| Err(r.into()))
                }),
            },
            "record.vertical.toggle" => match s.vertical_rec {
                VerticalOut::On => Ok(()),
                VerticalOut::Starting => Err("The vertical recording is starting.".into()),
                VerticalOut::Ending => Err("The vertical recording is stopping.".into()),
                VerticalOut::Off => self.running().and_then(|()| {
                    self.has_vertical()?;
                    s.recording_blocked(true).map_or(Ok(()), |r| Err(r.into()))
                }),
            },
            "record.toggle" | "record.main.toggle" => match s.rec_state {
                rec_state::RECORDING => Ok(()),
                rec_state::STARTING => Err("The recording is starting.".into()),
                rec_state::STOPPING => Err("The recording is stopping.".into()),
                _ => self.running().and_then(|()| {
                    if s.st_state != st_state::OFF {
                        return Err("End the stream to record.".into());
                    }
                    s.recording_blocked(false).map_or(Ok(()), |r| Err(r.into()))
                }),
            },
            _ => return None,
        })
    }
}

/// Whether a delayed stream's command can run in its state (ADR-0250): Cut to safe
/// while the delay runs or is rebuilt, Back to program on the still, Restore delay
/// after a cut to the safe scene, End stream now while any delayed stream runs.
fn delay_enabled(id: &str, code: i32) -> Result<(), Disabled> {
    use crate::studio_ui::stream_delay::{DelayStep, delay_code, safe_action};
    let step = match id {
        "stream.safe_cut" => DelayStep::Cut,
        "stream.safe_return" => DelayStep::Return,
        "stream.restore_delay" => DelayStep::Restore,
        _ => DelayStep::EndNow,
    };
    let ok = match step {
        DelayStep::EndNow => code != delay_code::NONE,
        step => safe_action(code) == Some(step),
    };
    if ok {
        return Ok(());
    }
    Err(match step {
        _ if code == delay_code::NONE => "This works while a delayed stream is live.".into(),
        DelayStep::Cut => "The stream is already cut to safe.".into(),
        DelayStep::Return => "Back to program follows Cut to safe with a still picture.".into(),
        DelayStep::Restore => "Restore delay follows Cut to safe with the safe scene.".into(),
        DelayStep::EndNow => "This works while a delayed stream is live.".into(),
    })
}
