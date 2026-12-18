//! Domain-grouped enabled checks for [`super::Shown`].

use super::text::{m, txt};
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
                    .ok_or_else(|| txt(&m::menu_nothing_to_undo))
            }
            "edit.redo" => {
                if let Err(e) = self.running() {
                    return Some(Err(e));
                }
                s.next_redo
                    .as_ref()
                    .map(|_| ())
                    .ok_or_else(|| txt(&m::menu_nothing_to_redo))
            }
            "source.add" => {
                if let Err(e) = self.running() {
                    return Some(Err(e));
                }
                if id.param("kind") == Some(EXISTING) && !s.has_existing_sources() {
                    Err(txt(&m::menu_no_other_scene_has_a_source))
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
                let source =
                    heard_source(id).ok_or_else(|| txt::<Disabled>(&m::menu_no_source_is_named))?;
                if s.has_scene_level(scene, source) {
                    Ok(())
                } else {
                    Err(txt(&m::menu_the_scene_uses_the_source_s))
                }
            }),
            "scene.remove" => self.running().and_then(|()| {
                self.scene(id)?;
                if s.scene_count() > 1 {
                    Ok(())
                } else {
                    Err(txt(&m::menu_the_last_scene_cannot_be_removed))
                }
            }),
            "scene.move" => self.running().and_then(|()| {
                let scene = self.scene(id)?;
                let (up, down) = s
                    .scene_ends(scene)
                    .ok_or_else(|| txt::<Disabled>(&m::menu_the_scene_is_gone))?;
                match id.param("direction") {
                    Some("up") | Some("front") if up => Ok(()),
                    Some("down") | Some("back") if down => Ok(()),
                    Some("up") | Some("front") => {
                        Err(txt(&m::menu_this_scene_is_already_the_first))
                    }
                    Some("down") | Some("back") => {
                        Err(txt(&m::menu_this_scene_is_already_the_last))
                    }
                    _ => Err(txt(&m::menu_choose_which_way_to_move_the)),
                }
            }),
            "scene.position" => self.running().and_then(|()| {
                scene_position(id)
                    .map(|_| ())
                    .ok_or_else(|| txt(&m::menu_no_scene_is_at_this_position))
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
                    None => Err(txt(&m::menu_copy_a_source_s_attributes_first)),
                }
            }),
            "item.move" => self.enabled_item_move(id),
            "filter.add" if id.param("bus").is_some() => {
                self.running().and_then(|()| match id.param("type") {
                    Some(t) if !bus_filter_types().iter().any(|(_, i)| i == t) => {
                        Err(txt(&m::menu_that_filter_type_is_not_available))
                    }
                    _ => Ok(()),
                })
            }
            "filter.add" => self.running().and_then(|()| {
                id.param("source")
                    .ok_or_else(|| txt::<Disabled>(&m::menu_no_source_is_selected))?;
                let pointer = self.studio.takes_pointer_filters(self.source(id)?.id);
                match id.param("type") {
                    Some(t)
                        if !filter_types_for(id.param("audio") == Some("1"), pointer)
                            .iter()
                            .any(|(_, i)| i == t) =>
                    {
                        Err(txt(&m::menu_that_filter_type_is_not_available_2))
                    }
                    _ => Ok(()),
                }
            }),
            "source.reload" => self.running().and_then(|()| {
                if self.source(id)?.reloadable {
                    Ok(())
                } else {
                    Err(txt(&m::menu_this_source_has_nothing_to_open))
                }
            }),
            "source.settings" => self.running().and_then(|()| {
                if self.source(id)?.has_settings {
                    Ok(())
                } else {
                    Err(txt(&m::menu_this_source_has_no_settings_window))
                }
            }),
            "ui.properties.show" => self.enabled_properties_tab(id),
            base if arrange::is_arrange(base) => self.arrange_enabled(id),
            "item.locked.toggle" => self.running().and_then(|()| {
                if self.source(id)?.picture {
                    Ok(())
                } else {
                    Err(txt(&m::menu_the_source_has_no_picture))
                }
            }),
            "source.muted.toggle"
            | "source.mixer_hidden.toggle"
            | "source.monitor"
            | "source.monitor_solo.toggle" => self.running().and_then(|()| {
                if self.source(id)?.audio {
                    Ok(())
                } else {
                    Err(txt(&m::menu_the_source_has_no_sound_in))
                }
            }),
            "loudness.reset" => self.running().and_then(|()| {
                if s.loudness_shown() {
                    Ok(())
                } else {
                    Err(txt(&m::menu_loudness_is_not_shown))
                }
            }),
            "mixer.hide_all" | "mixer.hide_muted" | "mixer.unhide_all" => {
                self.running().and_then(|()| {
                    let (shown, muted, hidden) = s.mixer_counts();
                    match id.base() {
                        "mixer.hide_all" if shown == 0 => Err(txt(&m::menu_every_source_is_hidden)),
                        "mixer.hide_muted" if muted == 0 => {
                            Err(txt(&m::menu_no_shown_source_is_muted))
                        }
                        "mixer.unhide_all" if hidden == 0 => Err(txt(&m::menu_no_source_is_hidden)),
                        _ => Ok(()),
                    }
                })
            }
            "canvas.transition" | "ui.transition.rehearse" => self.running().and_then(|()| {
                if s.studio_mode {
                    Ok(())
                } else {
                    Err(txt(&m::menu_studio_mode_is_off))
                }
            }),
            _ => return None,
        })
    }

    fn enabled_item_move(&self, id: &CommandId) -> Result<(), Disabled> {
        self.running()?;
        let f = self.source(id)?;
        if !f.picture {
            return Err(txt(&m::menu_this_source_has_no_layer));
        }
        if f.locked {
            return Err(txt(&m::menu_unlock_the_source_to_change_its_2));
        }
        match id.param("direction") {
            Some("up") | Some("front") if f.can_up => Ok(()),
            Some("down") | Some("back") if f.can_down => Ok(()),
            Some("up") | Some("front") => Err(txt(&m::menu_this_source_is_already_the_top)),
            Some("down") | Some("back") => Err(txt(&m::menu_this_source_is_already_the_bottom)),
            _ => Err(txt(&m::menu_say_whether_to_move_the_source)),
        }
    }

    fn enabled_properties_tab(&self, id: &CommandId) -> Result<(), Disabled> {
        self.running()?;
        let f = self.source(id)?;
        match id.param("tab") {
            Some("filters") if f.picture => Ok(()),
            Some("filters") => Err(txt(&m::menu_this_source_has_no_picture_filters)),
            Some("source") if f.reloadable => Ok(()),
            Some("source") => Err(txt(&m::menu_this_source_has_no_target_to)),
            Some("audio") if f.audio => Ok(()),
            Some("audio") => Err(txt(&m::menu_this_source_has_no_sound)),
            Some("transform") if f.picture => Ok(()),
            Some("transform") => Err(txt(&m::menu_this_source_has_no_picture)),
            _ => Err(txt(&m::menu_say_which_properties_tab_to_open)),
        }
    }

    /// Enabled checks for workspace, area, panel, library entry, toolbar, and projector
    /// UI commands.
    pub(super) fn enabled_ui(&self, id: &CommandId) -> Option<Result<(), Disabled>> {
        Some(match id.base() {
            "ui.area.toggle" => match side(id) {
                Some(sd) if self.areas().any(|(a, has, _)| a == sd && has) => Ok(()),
                _ => Err(txt(&m::menu_this_area_has_no_panels)),
            },
            "ui.area.hide_all" | "ui.area.show_all" => {
                if self.areas().any(|(_, has, _)| has) {
                    Ok(())
                } else {
                    Err(txt(&m::menu_no_area_beside_the_centre_has))
                }
            }
            "ui.preview.guide" | "ui.preview.zoom" => self.running(),
            "ui.panel.maximize" => match panel_of(id) {
                Some(p) if self.workspace.is_open(&p) => Ok(()),
                _ => Err(txt(&m::menu_the_panel_is_not_open)),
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
                    return Some(Err(txt(&m::menu_unknown_command)));
                };
                self.studio
                    .entry_blocked(kind == EntryKind::Collection, op.name())
                    .map_err(Disabled::from)
            }
            "ui.layout.undo" if !self.can_undo => Err(txt(&m::menu_there_is_no_layout_change_to)),
            "ui.layout.redo" if !self.can_redo => Err(txt(&m::menu_there_is_no_layout_change_to_2)),
            "ui.panel.collapse"
            | "ui.panel.auto_hide"
            | "ui.panel.move"
            | "ui.panel.float"
            | "ui.panel.close"
            | "ui.panel.full_height" => self.panel_enabled(id),
            "ui.layout.rail_size" => match (self.workspace.studio_rail(), id.param("px")) {
                (None, _) => Err(txt(&m::menu_no_studio_rail)),
                (Some(_), Some(px)) if px.parse::<u32>().is_ok() => Ok(()),
                _ => Err(txt(&m::menu_the_width_is_a_whole_number)),
            },
            "ui.layout.studio_rail" => match self.workspace.studio_rail() {
                Some(_) => Ok(()),
                None => Err(txt(&m::menu_no_studio_rail)),
            },
            "ui.workspace.reset" => match rbs_ui::builtin::by_name(&self.workspace.name) {
                None => Err(txt(&m::menu_only_a_built_in_workspace_has)),
                Some(mut d) => {
                    d.name.clone_from(&self.workspace.name);
                    if d == *self.workspace {
                        Err(txt(&m::menu_the_workspace_already_has_its_default))
                    } else {
                        Ok(())
                    }
                }
            },
            "ui.toolbar.reset" => match self.workspace.toolbar {
                Some(_) => Ok(()),
                None => Err(txt(&m::menu_the_toolbar_already_has_its_default)),
            },
            "ui.projector.open" => {
                if !cfg!(any(target_os = "macos", windows)) {
                    return Some(Err(txt(&m::menu_projectors_need_macos_or_windows)));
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
                        Some(ProjectorCanvas::HostView) => Err(txt(&m::menu_guests_are_turned_off)),
                        None => Err(txt(&m::menu_name_a_canvas)),
                    })
            }
            "ui.projector.size" => self.projector_window(id).map(|_| ()),
            // Also one waiting for its canvas.
            "ui.projector.close" if self.projector_kept(id) => Ok(()),
            "ui.projector.close" => Err(txt(&m::menu_the_projector_is_not_open)),
            // A line that informs: never run.
            "ui.projector.shared" => self
                .projector_window(id)
                .and_then(|_| Err(txt(&m::menu_the_size_a_video_call_receives))),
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
                st_state::ENDING => Err(txt(&m::menu_the_stream_is_ending)),
                _ => self.running().and_then(|()| {
                    if s.rec_state != rec_state::OFF {
                        return Err(txt(&m::menu_stop_the_recording_to_go_live));
                    }
                    s.cannot_record.clone().map_or(Ok(()), |r| Err(r.into()))
                }),
            },
            "vcam.toggle" => {
                let c = self.camera;
                if c.sending {
                    Ok(())
                } else if !c.available {
                    Err(txt(&m::menu_the_virtual_camera_is_not_available))
                } else {
                    self.running().and_then(|()| {
                        if !c.ready {
                            Err(txt(&m::menu_add_the_virtual_camera_in_settings))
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
                    Err(txt(&m::menu_hold_works_while_a_stream_is))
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
                    Err(txt(&m::menu_break_works_while_a_stream_is))
                }
            }),
            "record.pause_toggle" => self.running().and_then(|()| {
                let vertical = matches!(s.vertical_rec, VerticalOut::On);
                if s.rec_state == rec_state::RECORDING || vertical {
                    Ok(())
                } else {
                    Err(txt(&m::menu_pause_works_while_a_recording_runs))
                }
            }),
            "marker.add" => self.running().and_then(|()| {
                let vertical = matches!(s.vertical_rec, VerticalOut::On);
                if s.rec_state == rec_state::RECORDING || vertical {
                    Ok(())
                } else {
                    Err(txt(&m::menu_markers_are_added_while_a_recording))
                }
            }),
            "canvas.auto_layout" => self.running().and_then(|()| self.has_vertical()),
            "canvas.vertical_size" => self.running().and_then(|()| {
                self.has_vertical()?;
                if size_of(id).is_none() {
                    return Err(txt(&m::menu_say_the_width_and_height_in));
                }
                if s.vertical_st.busy() || s.vertical_rec.busy() {
                    return Err(txt(&m::menu_stop_the_vertical_outputs_first));
                }
                Ok(())
            }),
            "canvas.remove_vertical" => self.running().and_then(|()| {
                self.has_vertical()?;
                if s.vertical_st.busy() || s.vertical_rec.busy() {
                    return Err(txt(&m::menu_stop_the_vertical_outputs_first));
                }
                Ok(())
            }),
            "replay.save" => self.running().and_then(|()| {
                if self.replay.can_save {
                    Ok(())
                } else if self.replay.armed {
                    Err(txt(&m::menu_a_clip_is_being_saved))
                } else {
                    Err(txt(&m::menu_arm_the_replay_buffer_first))
                }
            }),
            "stream.vertical.toggle" => match s.vertical_st {
                VerticalOut::On | VerticalOut::Starting => Ok(()),
                VerticalOut::Ending => Err(txt(&m::menu_the_vertical_stream_is_ending)),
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
                VerticalOut::Starting => Err(txt(&m::menu_the_vertical_recording_is_starting)),
                VerticalOut::Ending => Err(txt(&m::menu_the_vertical_recording_is_stopping)),
                VerticalOut::Off => self.running().and_then(|()| {
                    self.has_vertical()?;
                    s.recording_blocked(true).map_or(Ok(()), |r| Err(r.into()))
                }),
            },
            "record.toggle" | "record.main.toggle" => match s.rec_state {
                rec_state::RECORDING => Ok(()),
                rec_state::STARTING => Err(txt(&m::menu_the_recording_is_starting)),
                rec_state::STOPPING => Err(txt(&m::menu_the_recording_is_stopping)),
                _ => self.running().and_then(|()| {
                    if s.st_state != st_state::OFF {
                        return Err(txt(&m::menu_end_the_stream_to_record));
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
        _ if code == delay_code::NONE => txt(&m::menu_this_works_while_a_delayed_stream),
        DelayStep::Cut => txt(&m::menu_the_stream_is_already_cut_to),
        DelayStep::Return => txt(&m::menu_back_to_program_follows_cut_to),
        DelayStep::Restore => txt(&m::menu_restore_delay_follows_cut_to_safe),
        DelayStep::EndNow => txt(&m::menu_this_works_while_a_delayed_stream),
    })
}
