//! Command titles and tooltips (ADR-0273 decision 7): the registry's `Entry` points
//! at these. The id is `command.<command id>`; a tooltip adds `.tooltip`.

messages! {
    /// Title of the command `profile.select`.
    command_profile_select = "command.profile.select": "Output profile";
    /// Tooltip of the command `profile.select`.
    command_profile_select_tooltip = "command.profile.select.tooltip": "Use another output profile: its recording and stream settings";
    /// Title of the command `collection.select`.
    command_collection_select = "command.collection.select": "Scene collection";
    /// Tooltip of the command `collection.select`.
    command_collection_select_tooltip = "command.collection.select.tooltip": "Run another scene collection: its canvases, scenes and sources";
    /// Title of the command `ui.profile.new`.
    command_ui_profile_new = "command.ui.profile.new": "New output profile...";
    /// Tooltip of the command `ui.profile.new`.
    command_ui_profile_new_tooltip = "command.ui.profile.new.tooltip": "Make a output profile with default settings and use it";
    /// Title of the command `ui.profile.duplicate`.
    command_ui_profile_duplicate = "command.ui.profile.duplicate": "Duplicate output profile...";
    /// Tooltip of the command `ui.profile.duplicate`.
    command_ui_profile_duplicate_tooltip = "command.ui.profile.duplicate.tooltip": "Make a copy of the output profile in use and use the copy";
    /// Title of the command `ui.profile.rename`.
    command_ui_profile_rename = "command.ui.profile.rename": "Rename output profile...";
    /// Tooltip of the command `ui.profile.rename`.
    command_ui_profile_rename_tooltip = "command.ui.profile.rename.tooltip": "Rename the output profile in use";
    /// Title of the command `ui.profile.import`.
    command_ui_profile_import = "command.ui.profile.import": "Import output profile...";
    /// Tooltip of the command `ui.profile.import`.
    command_ui_profile_import_tooltip = "command.ui.profile.import.tooltip": "Read a output profile from a file";
    /// Title of the command `ui.profile.export`.
    command_ui_profile_export = "command.ui.profile.export": "Export output profile...";
    /// Tooltip of the command `ui.profile.export`.
    command_ui_profile_export_tooltip = "command.ui.profile.export.tooltip": "Write the output profile in use to a file";
    /// Title of the command `ui.profile.delete`.
    command_ui_profile_delete = "command.ui.profile.delete": "Delete output profile...";
    /// Tooltip of the command `ui.profile.delete`.
    command_ui_profile_delete_tooltip = "command.ui.profile.delete.tooltip": "Delete the output profile in use; it cannot be undone";
    /// Title of the command `ui.collection.new`.
    command_ui_collection_new = "command.ui.collection.new": "New scene collection...";
    /// Tooltip of the command `ui.collection.new`.
    command_ui_collection_new_tooltip = "command.ui.collection.new.tooltip": "Make a scene collection with default settings and use it";
    /// Title of the command `ui.collection.duplicate`.
    command_ui_collection_duplicate = "command.ui.collection.duplicate": "Duplicate scene collection...";
    /// Tooltip of the command `ui.collection.duplicate`.
    command_ui_collection_duplicate_tooltip = "command.ui.collection.duplicate.tooltip": "Make a copy of the scene collection in use and use the copy";
    /// Title of the command `ui.collection.rename`.
    command_ui_collection_rename = "command.ui.collection.rename": "Rename scene collection...";
    /// Tooltip of the command `ui.collection.rename`.
    command_ui_collection_rename_tooltip = "command.ui.collection.rename.tooltip": "Rename the scene collection in use";
    /// Title of the command `ui.collection.import`.
    command_ui_collection_import = "command.ui.collection.import": "Import scene collection...";
    /// Tooltip of the command `ui.collection.import`.
    command_ui_collection_import_tooltip = "command.ui.collection.import.tooltip": "Read a scene collection from a file";
    /// Title of the command `ui.collection.import_obs`.
    command_ui_collection_import_obs = "command.ui.collection.import_obs": "Import from OBS...";
    /// Tooltip of the command `ui.collection.import_obs`.
    command_ui_collection_import_obs_tooltip = "command.ui.collection.import_obs.tooltip": "Bring an OBS scene collection and profile in as new ones (ADR-0131)";
    /// Title of the command `ui.collection.add_samples`.
    command_ui_collection_add_samples = "command.ui.collection.add_samples": "Add sample scenes...";
    /// Tooltip of the command `ui.collection.add_samples`.
    command_ui_collection_add_samples_tooltip = "command.ui.collection.add_samples.tooltip": "Add the sample scene collections and output profiles that came with RBS (ADR-0227)";
    /// Title of the command `ui.collection.export`.
    command_ui_collection_export = "command.ui.collection.export": "Export scene collection...";
    /// Tooltip of the command `ui.collection.export`.
    command_ui_collection_export_tooltip = "command.ui.collection.export.tooltip": "Write the scene collection in use to a file";
    /// Title of the command `ui.collection.delete`.
    command_ui_collection_delete = "command.ui.collection.delete": "Delete scene collection...";
    /// Tooltip of the command `ui.collection.delete`.
    command_ui_collection_delete_tooltip = "command.ui.collection.delete.tooltip": "Delete the scene collection in use; it cannot be undone";
    /// Title of the command `filter.add`.
    command_filter_add = "command.filter.add": "Add filter";
    /// Tooltip of the command `filter.add`.
    command_filter_add_tooltip = "command.filter.add.tooltip": "Add a filter to a source: a picture filter, or for a source with only sound an audio filter";
    /// Title of the command `filter.flip_live`.
    command_filter_flip_live = "command.filter.flip_live": "Live filter";
    /// Tooltip of the command `filter.flip_live`.
    command_filter_flip_live_tooltip = "command.filter.flip_live.tooltip": "Turn a live setting of a filter on or off, such as the zoom of Pointer zoom";
    /// Title of the command `ui.settings.open`.
    command_ui_settings_open = "command.ui.settings.open": "Settings";
    /// Tooltip of the command `ui.settings.open`.
    command_ui_settings_open_tooltip = "command.ui.settings.open.tooltip": "Open the Settings window";
    /// Title of the command `edit.undo`.
    command_edit_undo = "command.edit.undo": "Undo";
    /// Tooltip of the command `edit.undo`.
    command_edit_undo_tooltip = "command.edit.undo.tooltip": "Undo the last change to the scenes";
    /// Title of the command `edit.redo`.
    command_edit_redo = "command.edit.redo": "Redo";
    /// Tooltip of the command `edit.redo`.
    command_edit_redo_tooltip = "command.edit.redo.tooltip": "Redo the last undone change to the scenes";
    /// Title of the command `ui.workspace.select`.
    command_ui_workspace_select = "command.ui.workspace.select": "Workspace";
    /// Tooltip of the command `ui.workspace.select`.
    command_ui_workspace_select_tooltip = "command.ui.workspace.select.tooltip": "Switch to another workspace";
    /// Title of the command `ui.area.toggle`.
    command_ui_area_toggle = "command.ui.area.toggle": "Area";
    /// Tooltip of the command `ui.area.toggle`.
    command_ui_area_toggle_tooltip = "command.ui.area.toggle.tooltip": "Show or hide an area of the window";
    /// Title of the command `ui.area.hide_all`.
    command_ui_area_hide_all = "command.ui.area.hide_all": "Hide side panels";
    /// Tooltip of the command `ui.area.hide_all`.
    command_ui_area_hide_all_tooltip = "command.ui.area.hide_all.tooltip": "Hide the left, right and bottom areas";
    /// Title of the command `ui.area.show_all`.
    command_ui_area_show_all = "command.ui.area.show_all": "Show side panels";
    /// Tooltip of the command `ui.area.show_all`.
    command_ui_area_show_all_tooltip = "command.ui.area.show_all.tooltip": "Show the left, right and bottom areas";
    /// Title of the command `ui.layout.reset_sizes`.
    command_ui_layout_reset_sizes = "command.ui.layout.reset_sizes": "Reset panel sizes";
    /// Tooltip of the command `ui.layout.reset_sizes`.
    command_ui_layout_reset_sizes_tooltip = "command.ui.layout.reset_sizes.tooltip": "Give every area and panel its default size";
    /// Title of the command `ui.workspace.save`.
    command_ui_workspace_save = "command.ui.workspace.save": "Save changes";
    /// Tooltip of the command `ui.workspace.save`.
    command_ui_workspace_save_tooltip = "command.ui.workspace.save.tooltip": "Write this workspace's layout and toolbar to its file now";
    /// Title of the command `ui.workspace.save_as`.
    command_ui_workspace_save_as = "command.ui.workspace.save_as": "Save as new...";
    /// Tooltip of the command `ui.workspace.save_as`.
    command_ui_workspace_save_as_tooltip = "command.ui.workspace.save_as.tooltip": "Save this layout and toolbar as a new workspace and switch to it";
    /// Title of the command `ui.layout.lock`.
    command_ui_layout_lock = "command.ui.layout.lock": "Lock layout";
    /// Tooltip of the command `ui.layout.lock`.
    command_ui_layout_lock_tooltip = "command.ui.layout.lock.tooltip": "Refuse layout changes made with the pointer until it is unlocked";
    /// Title of the command `ui.layout.undo`.
    command_ui_layout_undo = "command.ui.layout.undo": "Undo layout change";
    /// Tooltip of the command `ui.layout.undo`.
    command_ui_layout_undo_tooltip = "command.ui.layout.undo.tooltip": "Undo the last change to the layout";
    /// Title of the command `ui.layout.redo`.
    command_ui_layout_redo = "command.ui.layout.redo": "Redo layout change";
    /// Tooltip of the command `ui.layout.redo`.
    command_ui_layout_redo_tooltip = "command.ui.layout.redo.tooltip": "Redo the layout change that was undone";
    /// Title of the command `ui.workspace.reset`.
    command_ui_workspace_reset = "command.ui.workspace.reset": "Reset workspace";
    /// Tooltip of the command `ui.workspace.reset`.
    command_ui_workspace_reset_tooltip = "command.ui.workspace.reset.tooltip": "Put this workspace's default layout and toolbar back";
    /// Title of the command `ui.layout.rail_size`.
    command_ui_layout_rail_size = "command.ui.layout.rail_size": "Transition rail width";
    /// Tooltip of the command `ui.layout.rail_size`.
    command_ui_layout_rail_size_tooltip = "command.ui.layout.rail_size.tooltip": "Set the width in pixels of the Transition rail between Preview and Program";
    /// Title of the command `ui.layout.studio_rail`.
    command_ui_layout_studio_rail = "command.ui.layout.studio_rail": "Transition rail";
    /// Tooltip of the command `ui.layout.studio_rail`.
    command_ui_layout_studio_rail_tooltip = "command.ui.layout.studio_rail.tooltip": "Put the Transition rail between or below Preview and Program";
    /// Title of the command `ui.projector.open`.
    command_ui_projector_open = "command.ui.projector.open": "Open projector";
    /// Tooltip of the command `ui.projector.open`.
    command_ui_projector_open_tooltip = "command.ui.projector.open.tooltip": "Show the program in a window of its own, to share in a video call or put on another display";
    /// Title of the command `ui.projector.shared`.
    command_ui_projector_shared = "command.ui.projector.shared": "Shared size";
    /// Tooltip of the command `ui.projector.shared`.
    command_ui_projector_shared_tooltip = "command.ui.projector.shared.tooltip": "The size a video call or screen recorder receives from the projector";
    /// Title of the command `ui.projector.close`.
    command_ui_projector_close = "command.ui.projector.close": "Close projector";
    /// Tooltip of the command `ui.projector.close`.
    command_ui_projector_close_tooltip = "command.ui.projector.close.tooltip": "Close the projector window";
    /// Title of the command `ui.toolbar.reset`.
    command_ui_toolbar_reset = "command.ui.toolbar.reset": "Reset toolbar";
    /// Tooltip of the command `ui.toolbar.reset`.
    command_ui_toolbar_reset_tooltip = "command.ui.toolbar.reset.tooltip": "Put the workspace's default toolbar back";
    /// Title of the command `ui.theme.select`.
    command_ui_theme_select = "command.ui.theme.select": "Theme";
    /// Tooltip of the command `ui.theme.select`.
    command_ui_theme_select_tooltip = "command.ui.theme.select.tooltip": "Switch to another theme";
    /// Title of the command `ui.experience.select`.
    command_ui_experience_select = "command.ui.experience.select": "Settings shown";
    /// Tooltip of the command `ui.experience.select`.
    command_ui_experience_select_tooltip = "command.ui.experience.select.tooltip": "Show the settings of Simple, Standard or Pro";
    /// Title of the command `ui.theme.reload`.
    command_ui_theme_reload = "command.ui.theme.reload": "Reload themes";
    /// Tooltip of the command `ui.theme.reload`.
    command_ui_theme_reload_tooltip = "command.ui.theme.reload.tooltip": "Read the theme files again and apply them";
    /// Title of the command `canvas.vertical_preview.toggle`.
    command_canvas_vertical_preview_toggle = "command.canvas.vertical_preview.toggle": "Vertical preview";
    /// Tooltip of the command `canvas.vertical_preview.toggle`.
    command_canvas_vertical_preview_toggle_tooltip = "command.canvas.vertical_preview.toggle.tooltip": "Show or hide the vertical canvas's picture";
    /// Title of the command `ui.panel.select`.
    command_ui_panel_select = "command.ui.panel.select": "Panels";
    /// Tooltip of the command `ui.panel.select`.
    command_ui_panel_select_tooltip = "command.ui.panel.select.tooltip": "Open a panel, or close it if it is open";
    /// Title of the command `ui.panel.maximize`.
    command_ui_panel_maximize = "command.ui.panel.maximize": "Maximize";
    /// Tooltip of the command `ui.panel.maximize`.
    command_ui_panel_maximize_tooltip = "command.ui.panel.maximize.tooltip": "Show a panel over the whole window, or restore the layout";
    /// Title of the command `ui.panel.collapse`.
    command_ui_panel_collapse = "command.ui.panel.collapse": "Collapse";
    /// Tooltip of the command `ui.panel.collapse`.
    command_ui_panel_collapse_tooltip = "command.ui.panel.collapse.tooltip": "Fold the tab stack that holds a panel to its tab row, or unfold it";
    /// Title of the command `ui.panel.auto_hide`.
    command_ui_panel_auto_hide = "command.ui.panel.auto_hide": "Auto-hide to the edge";
    /// Tooltip of the command `ui.panel.auto_hide`.
    command_ui_panel_auto_hide_tooltip = "command.ui.panel.auto_hide.tooltip": "Hide the tab stack that holds a panel at the edge until it is needed";
    /// Title of the command `ui.panel.full_height`.
    command_ui_panel_full_height = "command.ui.panel.full_height": "Full window height";
    /// Tooltip of the command `ui.panel.full_height`.
    command_ui_panel_full_height_tooltip = "command.ui.panel.full_height.tooltip": "Let the side area that holds a panel run the whole height of the window, down beside the bottom area";
    /// Title of the command `ui.panel.move`.
    command_ui_panel_move = "command.ui.panel.move": "Move to";
    /// Tooltip of the command `ui.panel.move`.
    command_ui_panel_move_tooltip = "command.ui.panel.move.tooltip": "Move a panel to an edge of its window or to the next tab stack";
    /// Title of the command `ui.panel.float`.
    command_ui_panel_float = "command.ui.panel.float": "Float in its own window";
    /// Tooltip of the command `ui.panel.float`.
    command_ui_panel_float_tooltip = "command.ui.panel.float.tooltip": "Show a panel in its own window, or dock its window back";
    /// Title of the command `ui.panel.close`.
    command_ui_panel_close = "command.ui.panel.close": "Close";
    /// Tooltip of the command `ui.panel.close`.
    command_ui_panel_close_tooltip = "command.ui.panel.close.tooltip": "Close a panel";
    /// Title of the command `ui.browser_panel.select` (ADR-0278 decision 4).
    command_ui_browser_panel_select = "command.ui.browser_panel.select": "Browser panels";
    /// Tooltip of the command `ui.browser_panel.select`.
    command_ui_browser_panel_select_tooltip = "command.ui.browser_panel.select.tooltip": "Open a browser panel, or close it if it is open";
    /// Title of the command `ui.browser_panel.reload`.
    command_ui_browser_panel_reload = "command.ui.browser_panel.reload": "Reload";
    /// Tooltip of the command `ui.browser_panel.reload`.
    command_ui_browser_panel_reload_tooltip = "command.ui.browser_panel.reload.tooltip": "Load the panel's saved address again";
    /// Title of the command `ui.browser_panel.edit`.
    command_ui_browser_panel_edit = "command.ui.browser_panel.edit": "Edit browser panel…";
    /// Tooltip of the command `ui.browser_panel.edit`.
    command_ui_browser_panel_edit_tooltip = "command.ui.browser_panel.edit.tooltip": "Change the panel's name, address or sign-in";
    /// Title of the command `ui.browser_panel.forget_sign_in`.
    command_ui_browser_panel_forget_sign_in = "command.ui.browser_panel.forget_sign_in": "Forget sign-in";
    /// Tooltip of the command `ui.browser_panel.forget_sign_in`.
    command_ui_browser_panel_forget_sign_in_tooltip = "command.ui.browser_panel.forget_sign_in.tooltip": "Sign the panel out of every site and start its page again";
    /// Title of the command `ui.browser_panel.remove`.
    command_ui_browser_panel_remove = "command.ui.browser_panel.remove": "Remove browser panel";
    /// Tooltip of the command `ui.browser_panel.remove`.
    command_ui_browser_panel_remove_tooltip = "command.ui.browser_panel.remove.tooltip": "Delete this browser panel and the sign-in it keeps";
    /// Title of the command `scene.select`.
    command_scene_select = "command.scene.select": "Scene";
    /// Tooltip of the command `scene.select`.
    command_scene_select_tooltip = "command.scene.select.tooltip": "Put a scene on air";
    /// Title of the command `scene.position`.
    command_scene_position = "command.scene.position": "Scene at position";
    /// Tooltip of the command `scene.position`.
    command_scene_position_tooltip = "command.scene.position.tooltip": "Put the scene at this position in the Scenes panel on air";
    /// Title of the command `scene.next`.
    command_scene_next = "command.scene.next": "Next scene";
    /// Tooltip of the command `scene.next`.
    command_scene_next_tooltip = "command.scene.next.tooltip": "Put the scene after the one on air on air";
    /// Title of the command `scene.previous`.
    command_scene_previous = "command.scene.previous": "Previous scene";
    /// Tooltip of the command `scene.previous`.
    command_scene_previous_tooltip = "command.scene.previous.tooltip": "Put the scene before the one on air on air";
    /// Title of the command `scene.add`.
    command_scene_add = "command.scene.add": "Add scene";
    /// Tooltip of the command `scene.add`.
    command_scene_add_tooltip = "command.scene.add.tooltip": "Add an empty scene after the others";
    /// Title of the command `scene.duplicate`.
    command_scene_duplicate = "command.scene.duplicate": "Duplicate scene";
    /// Tooltip of the command `scene.duplicate`.
    command_scene_duplicate_tooltip = "command.scene.duplicate.tooltip": "Copy the scene with the same sources and layouts";
    /// Title of the command `scene.rename`.
    command_scene_rename = "command.scene.rename": "Rename scene";
    /// Tooltip of the command `scene.rename`.
    command_scene_rename_tooltip = "command.scene.rename.tooltip": "Give the scene another name";
    /// Title of the command `ui.scene.transition`.
    command_ui_scene_transition = "command.ui.scene.transition": "Transition into this scene…";
    /// Tooltip of the command `ui.scene.transition`.
    command_ui_scene_transition_tooltip = "command.ui.scene.transition.tooltip": "Choose how the program changes to this scene; Default uses the scene collection's transition";
    /// Title of the command `scene.move`.
    command_scene_move = "command.scene.move": "Move";
    /// Tooltip of the command `scene.move`.
    command_scene_move_tooltip = "command.scene.move.tooltip": "Move the scene up or down in the scene list";
    /// Title of the command `scene.remove`.
    command_scene_remove = "command.scene.remove": "Delete scene";
    /// Tooltip of the command `scene.remove`.
    command_scene_remove_tooltip = "command.scene.remove.tooltip": "Remove the scene; its sources stay in the scene collection";
    /// Title of the command `scene.active.toggle`.
    command_scene_active_toggle = "command.scene.active.toggle": "Active";
    /// Tooltip of the command `scene.active.toggle`.
    command_scene_active_toggle_tooltip = "command.scene.active.toggle.tooltip": "An inactive scene is skipped by Next, Previous and the number keys; it can still be chosen";
    /// Title of the command `scene.audio.own_levels.toggle`.
    command_scene_audio_own_levels_toggle = "command.scene.audio.own_levels.toggle": "Own levels";
    /// Tooltip of the command `scene.audio.own_levels.toggle`.
    command_scene_audio_own_levels_toggle_tooltip = "command.scene.audio.own_levels.toggle.tooltip": "Let the scene keep its own volumes and mutes; off goes back to the sources' own";
    /// Title of the command `scene.audio.reset_source`.
    command_scene_audio_reset_source = "command.scene.audio.reset_source": "Use the source's level";
    /// Tooltip of the command `scene.audio.reset_source`.
    command_scene_audio_reset_source_tooltip = "command.scene.audio.reset_source.tooltip": "Remove the scene's own level for the source; the source's own level is heard";
    /// Title of the command `source.add`.
    command_source_add = "command.source.add": "Add source";
    /// Tooltip of the command `source.add`.
    command_source_add_tooltip = "command.source.add.tooltip": "Add a screen, window, camera or audio source to the scene";
    /// Title of the command `source.active.toggle`.
    command_source_active_toggle = "command.source.active.toggle": "Active";
    /// Tooltip of the command `source.active.toggle`.
    command_source_active_toggle_tooltip = "command.source.active.toggle.tooltip": "Deactivate releases the device. Hide only takes the picture off the scene, and showing it again is immediate";
    /// Title of the command `item.visible.toggle`.
    command_item_visible_toggle = "command.item.visible.toggle": "Visible";
    /// Tooltip of the command `item.visible.toggle`.
    command_item_visible_toggle_tooltip = "command.item.visible.toggle.tooltip": "Show or hide the source in the scene";
    /// Title of the command `item.show`.
    command_item_show = "command.item.show": "Show now";
    /// Tooltip of the command `item.show`.
    command_item_show_tooltip = "command.item.show.tooltip": "Draw a hidden source for its show duration, without changing the eye or undo";
    /// Title of the command `item.set_show_for`.
    command_item_set_show_for = "command.item.set_show_for": "Show duration";
    /// Tooltip of the command `item.set_show_for`.
    command_item_set_show_for_tooltip = "command.item.set_show_for.tooltip": "How long Show draws this source while it is hidden, from 1 ms to 10 minutes";
    /// Title of the command `item.locked.toggle`.
    command_item_locked_toggle = "command.item.locked.toggle": "Locked";
    /// Tooltip of the command `item.locked.toggle`.
    command_item_locked_toggle_tooltip = "command.item.locked.toggle.tooltip": "Lock the source's picture so the preview does not select, move or resize it";
    /// Title of the command `item.flip`.
    command_item_flip = "command.item.flip": "Flip";
    /// Tooltip of the command `item.flip`.
    command_item_flip_tooltip = "command.item.flip.tooltip": "Mirror the source's picture on the canvas, as you see it";
    /// Title of the command `item.rotate`.
    command_item_rotate = "command.item.rotate": "Rotate";
    /// Tooltip of the command `item.rotate`.
    command_item_rotate_tooltip = "command.item.rotate.tooltip": "Turn the source's picture by a quarter or half circle";
    /// Title of the command `item.fit`.
    command_item_fit = "command.item.fit": "Fit to canvas";
    /// Tooltip of the command `item.fit`.
    command_item_fit_tooltip = "command.item.fit.tooltip": "Fit, fill or stretch the source's picture to the canvas";
    /// Title of the command `item.align`.
    command_item_align = "command.item.align": "Center";
    /// Tooltip of the command `item.align`.
    command_item_align_tooltip = "command.item.align.tooltip": "Center the source's picture on the canvas";
    /// Title of the command `item.reset_transform`.
    command_item_reset_transform = "command.item.reset_transform": "Reset transform";
    /// Tooltip of the command `item.reset_transform`.
    command_item_reset_transform_tooltip = "command.item.reset_transform.tooltip": "Undo flips and rotation and show the picture at its own size";
    /// Title of the command `source.muted.toggle`.
    command_source_muted_toggle = "command.source.muted.toggle": "Muted";
    /// Tooltip of the command `source.muted.toggle`.
    command_source_muted_toggle_tooltip = "command.source.muted.toggle.tooltip": "Mute or unmute the source's sound";
    /// Title of the command `source.mixer_hidden.toggle`.
    command_source_mixer_hidden_toggle = "command.source.mixer_hidden.toggle": "Hidden from Mixer";
    /// Tooltip of the command `source.mixer_hidden.toggle`.
    command_source_mixer_hidden_toggle_tooltip = "command.source.mixer_hidden.toggle.tooltip": "Keep the source out of the Mixer; it is still heard";
    /// Title of the command `source.monitor`.
    command_source_monitor = "command.source.monitor": "Monitor";
    /// Tooltip of the command `source.monitor`.
    command_source_monitor_tooltip = "command.source.monitor.tooltip": "Hear the source on the monitor: off, with the outputs, or on the monitor only";
    /// Title of the command `source.monitor_solo.toggle`.
    command_source_monitor_solo_toggle = "command.source.monitor_solo.toggle": "Solo in monitor";
    /// Tooltip of the command `source.monitor_solo.toggle`.
    command_source_monitor_solo_toggle_tooltip = "command.source.monitor_solo.toggle.tooltip": "While any source is soloed, the monitor plays only soloed sources; the outputs are unchanged";
    /// Title of the command `ui.mixer.orientation`.
    command_ui_mixer_orientation = "command.ui.mixer.orientation": "Mixer layout";
    /// Tooltip of the command `ui.mixer.orientation`.
    command_ui_mixer_orientation_tooltip = "command.ui.mixer.orientation.tooltip": "Arrange the Mixer in rows, in columns, or by the panel's shape";
    /// Title of the command `ui.scenes.view`.
    command_ui_scenes_view = "command.ui.scenes.view": "Scenes view";
    /// Tooltip of the command `ui.scenes.view`.
    command_ui_scenes_view_tooltip = "command.ui.scenes.view.tooltip": "Show the scenes as a list, or as a grid of large pictures";
    /// Title of the command `ui.scenes.tile_size`.
    command_ui_scenes_tile_size = "command.ui.scenes.tile_size": "Tile size…";
    /// Tooltip of the command `ui.scenes.tile_size`.
    command_ui_scenes_tile_size_tooltip = "command.ui.scenes.tile_size.tooltip": "How large the scenes grid draws each scene";
    /// Title of the command `ui.scenes.double_click_air`.
    command_ui_scenes_double_click_air = "command.ui.scenes.double_click_air": "Double-click puts on air";
    /// Tooltip of the command `ui.scenes.double_click_air`.
    command_ui_scenes_double_click_air_tooltip = "command.ui.scenes.double_click_air.tooltip": "In the Scenes panel, a double-click on a scene puts it on air at once (in studio mode it runs the transition); off, a double-click renames it";
    /// Title of the command `mixer.track.add`.
    command_mixer_track_add = "command.mixer.track.add": "Add track";
    /// Tooltip of the command `mixer.track.add`.
    command_mixer_track_add_tooltip = "command.mixer.track.add.tooltip": "Add a mix beside Master that sources can send to, for a recording's extra audio tracks or the stream";
    /// Title of the command `mixer.track.rename`.
    command_mixer_track_rename = "command.mixer.track.rename": "Rename track";
    /// Tooltip of the command `mixer.track.rename`.
    command_mixer_track_rename_tooltip = "command.mixer.track.rename.tooltip": "Give the track another name; the recording and stream settings follow";
    /// Title of the command `ui.mixer.bus_filters`.
    command_ui_mixer_bus_filters = "command.ui.mixer.bus_filters": "Filters…";
    /// Tooltip of the command `ui.mixer.bus_filters`.
    command_ui_mixer_bus_filters_tooltip = "command.ui.mixer.bus_filters.tooltip": "Compressor, limiter, EQ and other audio filters on this mix; Master's change everything that hears the main mix";
    /// Title of the command `mixer.track.remove`.
    command_mixer_track_remove = "command.mixer.track.remove": "Remove track";
    /// Tooltip of the command `mixer.track.remove`.
    command_mixer_track_remove_tooltip = "command.mixer.track.remove.tooltip": "Remove the track and the sends to it; refused while a recording or stream setting uses it";
    /// Title of the command `source.sends`.
    command_source_sends = "command.source.sends": "Send to tracks";
    /// Tooltip of the command `source.sends`.
    command_source_sends_tooltip = "command.source.sends.tooltip": "Which mixes the source is heard in: Master and each track";
    /// Title of the command `ui.mixer.send_levels`.
    command_ui_mixer_send_levels = "command.ui.mixer.send_levels": "Send levels…";
    /// Tooltip of the command `ui.mixer.send_levels`.
    command_ui_mixer_send_levels_tooltip = "command.ui.mixer.send_levels.tooltip": "How loud the source is in Master and in each track";
    /// Title of the command `mixer.hide_all`.
    command_mixer_hide_all = "command.mixer.hide_all": "Hide all in Mixer";
    /// Tooltip of the command `mixer.hide_all`.
    command_mixer_hide_all_tooltip = "command.mixer.hide_all.tooltip": "Keep every source out of the Mixer; they are still heard";
    /// Title of the command `mixer.hide_muted`.
    command_mixer_hide_muted = "command.mixer.hide_muted": "Hide muted in Mixer";
    /// Tooltip of the command `mixer.hide_muted`.
    command_mixer_hide_muted_tooltip = "command.mixer.hide_muted.tooltip": "Keep the muted sources out of the Mixer";
    /// Title of the command `mixer.unhide_all`.
    command_mixer_unhide_all = "command.mixer.unhide_all": "Show all in Mixer";
    /// Tooltip of the command `mixer.unhide_all`.
    command_mixer_unhide_all_tooltip = "command.mixer.unhide_all.tooltip": "Bring every hidden source back into the Mixer";
    /// Title of the command `loudness.shown.toggle`.
    command_loudness_shown_toggle = "command.loudness.shown.toggle": "Show loudness";
    /// Tooltip of the command `loudness.shown.toggle`.
    command_loudness_shown_toggle_tooltip = "command.loudness.shown.toggle.tooltip": "Measure the master mix in LUFS and show it on the Master strip";
    /// Title of the command `loudness.reset`.
    command_loudness_reset = "command.loudness.reset": "Reset loudness";
    /// Tooltip of the command `loudness.reset`.
    command_loudness_reset_tooltip = "command.loudness.reset.tooltip": "Start the integrated loudness, range and true peak again from now";
    /// Title of the command `source.duplicate`.
    command_source_duplicate = "command.source.duplicate": "Duplicate source";
    /// Tooltip of the command `source.duplicate`.
    command_source_duplicate_tooltip = "command.source.duplicate.tooltip": "Make an independent copy of the source above it, with its own settings";
    /// Title of the command `source.copy_attributes`.
    command_source_copy_attributes = "command.source.copy_attributes": "Copy attributes";
    /// Tooltip of the command `source.copy_attributes`.
    command_source_copy_attributes_tooltip = "command.source.copy_attributes.tooltip": "Remember the source's settings to paste chosen parts onto other sources";
    /// Title of the command `ui.source.paste_attributes`.
    command_ui_source_paste_attributes = "command.ui.source.paste_attributes": "Paste attributes…";
    /// Tooltip of the command `ui.source.paste_attributes`.
    command_ui_source_paste_attributes_tooltip = "command.ui.source.paste_attributes.tooltip": "Choose which copied settings to paste onto which sources";
    /// Title of the command `ui.source.reset`.
    command_ui_source_reset = "command.ui.source.reset": "Reset source…";
    /// Tooltip of the command `ui.source.reset`.
    command_ui_source_reset_tooltip = "command.ui.source.reset.tooltip": "Choose which of the source's settings go back to their defaults";
    /// Title of the command `source.rename`.
    command_source_rename = "command.source.rename": "Rename source";
    /// Tooltip of the command `source.rename`.
    command_source_rename_tooltip = "command.source.rename.tooltip": "Give the source another name";
    /// Title of the command `source.reload`.
    command_source_reload = "command.source.reload": "Reload source";
    /// Tooltip of the command `source.reload`.
    command_source_reload_tooltip = "command.source.reload.tooltip": "Open the source again, for a window that was closed and opened again or a device that came back";
    /// Title of the command `media.next`.
    command_media_next = "command.media.next": "Next picture";
    /// Tooltip of the command `media.next`.
    command_media_next_tooltip = "command.media.next.tooltip": "Show the slide show's next picture with its transition";
    /// Title of the command `media.previous`.
    command_media_previous = "command.media.previous": "Previous picture";
    /// Tooltip of the command `media.previous`.
    command_media_previous_tooltip = "command.media.previous.tooltip": "Show the slide show's previous picture with its transition";
    /// Title of the command `item.move`.
    command_item_move = "command.item.move": "Move";
    /// Tooltip of the command `item.move`.
    command_item_move_tooltip = "command.item.move.tooltip": "Move the source among the layers: forward, back, to the front or to the back";
    /// Title of the command `item.group`.
    command_item_group = "command.item.group": "Group";
    /// Tooltip of the command `item.group`.
    command_item_group_tooltip = "command.item.group.tooltip": "Group the selected sources so they move, resize, hide and lock together";
    /// Title of the command `ui.group.visible.toggle`.
    command_ui_group_visible_toggle = "command.ui.group.visible.toggle": "Visible";
    /// Tooltip of the command `ui.group.visible.toggle`.
    command_ui_group_visible_toggle_tooltip = "command.ui.group.visible.toggle.tooltip": "Show or hide every source of the group in the scene";
    /// Title of the command `ui.group.locked.toggle`.
    command_ui_group_locked_toggle = "command.ui.group.locked.toggle": "Locked";
    /// Tooltip of the command `ui.group.locked.toggle`.
    command_ui_group_locked_toggle_tooltip = "command.ui.group.locked.toggle.tooltip": "Lock the pictures of the whole group so the preview does not select, move or resize them";
    /// Title of the command `ui.group.rename`.
    command_ui_group_rename = "command.ui.group.rename": "Rename group";
    /// Tooltip of the command `ui.group.rename`.
    command_ui_group_rename_tooltip = "command.ui.group.rename.tooltip": "Give the group another name";
    /// Title of the command `ui.group.remove`.
    command_ui_group_remove = "command.ui.group.remove": "Remove from scene";
    /// Tooltip of the command `ui.group.remove`.
    command_ui_group_remove_tooltip = "command.ui.group.remove.tooltip": "Remove every source of the group from this scene; a source is deleted only when no other scene has it";
    /// Title of the command `item.ungroup`.
    command_item_ungroup = "command.item.ungroup": "Ungroup";
    /// Tooltip of the command `item.ungroup`.
    command_item_ungroup_tooltip = "command.item.ungroup.tooltip": "Dissolve the group of the selected source; its sources stay where they are";
    /// Title of the command `item.align_items`.
    command_item_align_items = "command.item.align_items": "Align";
    /// Tooltip of the command `item.align_items`.
    command_item_align_items_tooltip = "command.item.align_items.tooltip": "Line the selected sources up on their left, right, top or bottom edge or on a centre line";
    /// Title of the command `item.distribute`.
    command_item_distribute = "command.item.distribute": "Distribute";
    /// Tooltip of the command `item.distribute`.
    command_item_distribute_tooltip = "command.item.distribute.tooltip": "Spread three or more selected sources so the gaps between them are equal";
    /// Title of the command `source.settings`.
    command_source_settings = "command.source.settings": "Source settings…";
    /// Tooltip of the command `source.settings`.
    command_source_settings_tooltip = "command.source.settings.tooltip": "Open the Source settings window for this source (mode, frame rate, cursor)";
    /// Title of the command `ui.properties.show`.
    command_ui_properties_show = "command.ui.properties.show": "Properties";
    /// Tooltip of the command `ui.properties.show`.
    command_ui_properties_show_tooltip = "command.ui.properties.show.tooltip": "Open the Properties panel on a tab of the selected source";
    /// Title of the command `item.remove`.
    command_item_remove = "command.item.remove": "Remove from scene";
    /// Tooltip of the command `item.remove`.
    command_item_remove_tooltip = "command.item.remove.tooltip": "Remove the source from this scene; it is deleted only when no other scene has it";
    /// Title of the command `source.delete`.
    command_source_delete = "command.source.delete": "Delete source";
    /// Tooltip of the command `source.delete`.
    command_source_delete_tooltip = "command.source.delete.tooltip": "Delete the source from the scene collection";
    /// Title of the command `canvas.studio_mode.toggle`.
    command_canvas_studio_mode_toggle = "command.canvas.studio_mode.toggle": "Studio mode";
    /// Tooltip of the command `canvas.studio_mode.toggle`.
    command_canvas_studio_mode_toggle_tooltip = "command.canvas.studio_mode.toggle.tooltip": "Prepare the next scene in Preview while Program stays on air";
    /// Title of the command `collection.direct_transition`.
    command_collection_direct_transition = "command.collection.direct_transition": "Transition outside studio mode";
    /// Tooltip of the command `collection.direct_transition`.
    command_collection_direct_transition_tooltip = "command.collection.direct_transition.tooltip": "How the picture changes when you switch scenes while studio mode is off";
    /// Title of the command `canvas.transition`.
    command_canvas_transition = "command.canvas.transition": "Transition";
    /// Tooltip of the command `canvas.transition`.
    command_canvas_transition_tooltip = "command.canvas.transition.tooltip": "Put the preview scene on air (studio mode)";
    /// Title of the command `ui.transition.rehearse`.
    command_ui_transition_rehearse = "command.ui.transition.rehearse": "Rehearse on Preview";
    /// Tooltip of the command `ui.transition.rehearse`.
    command_ui_transition_rehearse_tooltip = "command.ui.transition.rehearse.tooltip": "Play the transition on the Preview picture only; nothing goes on air";
    /// Title of the command `ui.projector.size`.
    command_ui_projector_size = "command.ui.projector.size": "Window size";
    /// Tooltip of the command `ui.projector.size`.
    command_ui_projector_size_tooltip = "command.ui.projector.size.tooltip": "Size the projector freely, to a fixed size, to the canvas or the screen, or full screen on a display";
    /// Title of the command `ui.density.select`.
    command_ui_density_select = "command.ui.density.select": "Spacing";
    /// Tooltip of the command `ui.density.select`.
    command_ui_density_select_tooltip = "command.ui.density.select.tooltip": "Use regular, compact or roomy spacing";
    /// Title of the command `stream.toggle`.
    command_stream_toggle = "command.stream.toggle": "Go live";
    /// Tooltip of the command `stream.toggle`.
    command_stream_toggle_tooltip = "command.stream.toggle.tooltip": "Start or end the stream; with \"Main + vertical\" also the vertical stream";
    /// Title of the command `record.toggle`.
    command_record_toggle = "command.record.toggle": "Record";
    /// Tooltip of the command `record.toggle`.
    command_record_toggle_tooltip = "command.record.toggle.tooltip": "Start or stop recording; with \"Main + vertical\" also the vertical recording";
    /// Title of the command `record.pause_toggle`.
    command_record_pause_toggle = "command.record.pause_toggle": "Pause recording";
    /// Tooltip of the command `record.pause_toggle`.
    command_record_pause_toggle_tooltip = "command.record.pause_toggle.tooltip": "Pause the running recordings, or resume them; the files go on without a gap";
    /// Title of the command `stream.hold_toggle`.
    command_stream_hold_toggle = "command.stream.hold_toggle": "Hold stream";
    /// Tooltip of the command `stream.hold_toggle`.
    command_stream_hold_toggle_tooltip = "command.stream.hold_toggle.tooltip": "Keep the stream connected while viewers see the last frame with no sound, or resume it";
    /// Title of the command `stream.safe_cut`.
    command_stream_safe_cut = "command.stream.safe_cut": "Cut to safe";
    /// Tooltip of the command `stream.safe_cut`.
    command_stream_safe_cut_tooltip = "command.stream.safe_cut.tooltip": "Viewers never see what the delay still holds: they see the safe scene or picture";
    /// Title of the command `stream.safe_return`.
    command_stream_safe_return = "command.stream.safe_return": "Back to program";
    /// Tooltip of the command `stream.safe_return`.
    command_stream_safe_return_tooltip = "command.stream.safe_return.tooltip": "After Cut to safe with a still picture, viewers see the program again, one delay late";
    /// Title of the command `stream.restore_delay`.
    command_stream_restore_delay = "command.stream.restore_delay": "Restore delay";
    /// Tooltip of the command `stream.restore_delay`.
    command_stream_restore_delay_tooltip = "command.stream.restore_delay.tooltip": "After Cut to safe with the safe scene, viewers see a still while the delay is rebuilt";
    /// Title of the command `stream.end_now`.
    command_stream_end_now = "command.stream.end_now": "End stream now";
    /// Tooltip of the command `stream.end_now`.
    command_stream_end_now_tooltip = "command.stream.end_now.tooltip": "End a delayed stream at once: viewers never see what the delay still holds";
    /// Title of the command `output.break_toggle`.
    command_output_break_toggle = "command.output.break_toggle": "Break";
    /// Tooltip of the command `output.break_toggle`.
    command_output_break_toggle_tooltip = "command.output.break_toggle.tooltip": "Hold every live stream and pause every recording, or resume them all";
    /// Title of the command `stream.vertical.toggle`.
    command_stream_vertical_toggle = "command.stream.vertical.toggle": "Go live vertical";
    /// Tooltip of the command `stream.vertical.toggle`.
    command_stream_vertical_toggle_tooltip = "command.stream.vertical.toggle.tooltip": "Start or end the vertical canvas's stream";
    /// Title of the command `record.vertical.toggle`.
    command_record_vertical_toggle = "command.record.vertical.toggle": "Record vertical";
    /// Tooltip of the command `record.vertical.toggle`.
    command_record_vertical_toggle_tooltip = "command.record.vertical.toggle.tooltip": "Start or stop recording the vertical canvas";
    /// Title of the command `stream.main.toggle`.
    command_stream_main_toggle = "command.stream.main.toggle": "Go live main only";
    /// Tooltip of the command `stream.main.toggle`.
    command_stream_main_toggle_tooltip = "command.stream.main.toggle.tooltip": "Start or end the main canvas's stream alone";
    /// Title of the command `record.main.toggle`.
    command_record_main_toggle = "command.record.main.toggle": "Record main only";
    /// Tooltip of the command `record.main.toggle`.
    command_record_main_toggle_tooltip = "command.record.main.toggle.tooltip": "Start or stop recording the main canvas alone";
    /// Title of the command `output.with_vertical`.
    command_output_with_vertical = "command.output.with_vertical": "With the vertical output";
    /// Tooltip of the command `output.with_vertical`.
    command_output_with_vertical_tooltip = "command.output.with_vertical.tooltip": "Whether Record or Go live also starts and stops the vertical output";
    /// Title of the command `vcam.toggle`.
    command_vcam_toggle = "command.vcam.toggle": "Start virtual camera";
    /// Tooltip of the command `vcam.toggle`.
    command_vcam_toggle_tooltip = "command.vcam.toggle.tooltip": "Start or stop sending the program to the virtual camera";
    /// Title of the command `replay.toggle`.
    command_replay_toggle = "command.replay.toggle": "Arm replay buffer";
    /// Tooltip of the command `replay.toggle`.
    command_replay_toggle_tooltip = "command.replay.toggle.tooltip": "Start or stop keeping the last minutes of the program, ready to save as a clip";
    /// Title of the command `canvas.add_vertical`.
    command_canvas_add_vertical = "command.canvas.add_vertical": "Add vertical output...";
    /// Tooltip of the command `canvas.add_vertical`.
    command_canvas_add_vertical_tooltip = "command.canvas.add_vertical.tooltip": "Add a vertical canvas for short-form video, from the same sources";
    /// Title of the command `canvas.remove_vertical`.
    command_canvas_remove_vertical = "command.canvas.remove_vertical": "Remove vertical output";
    /// Tooltip of the command `canvas.remove_vertical`.
    command_canvas_remove_vertical_tooltip = "command.canvas.remove_vertical.tooltip": "Remove the vertical canvas; its outputs must be stopped first";
    /// Title of the command `canvas.auto_layout`.
    command_canvas_auto_layout = "command.canvas.auto_layout": "Auto layout";
    /// Tooltip of the command `canvas.auto_layout`.
    command_canvas_auto_layout_tooltip = "command.canvas.auto_layout.tooltip": "Arrange the vertical canvas's sources again: fit, fill or stack them";
    /// Title of the command `canvas.vertical_size`.
    command_canvas_vertical_size = "command.canvas.vertical_size": "Vertical size";
    /// Tooltip of the command `canvas.vertical_size`.
    command_canvas_vertical_size_tooltip = "command.canvas.vertical_size.tooltip": "Change the vertical canvas's size; its outputs must be stopped first";
    /// Title of the command `replay.save`.
    command_replay_save = "command.replay.save": "Save replay clip";
    /// Tooltip of the command `replay.save`.
    command_replay_save_tooltip = "command.replay.save.tooltip": "Save the last minutes the replay buffer holds as a clip file";
    /// Title of the command `screenshot.take`.
    command_screenshot_take = "command.screenshot.take": "Take screenshot";
    /// Tooltip of the command `screenshot.take`.
    command_screenshot_take_tooltip = "command.screenshot.take.tooltip": "Save the Program picture as a PNG in the recording folder";
    /// Title of the command `ui.guest.share`.
    command_ui_guest_share = "command.ui.guest.share": "Share program...";
    /// Tooltip of the command `ui.guest.share`.
    command_ui_guest_share_tooltip = "command.ui.guest.share.tooltip": "Send the program to another RBS over a direct connection (ADR-0139)";
    /// Title of the command `ui.guest.add`.
    command_ui_guest_add = "command.ui.guest.add": "Add guest...";
    /// Tooltip of the command `ui.guest.add`.
    command_ui_guest_add_tooltip = "command.ui.guest.add.tooltip": "Receive another RBS's program as a source, from its invite code (ADR-0139)";
    /// Title of the command `automation.run`.
    command_automation_run = "command.automation.run": "Run now";
    /// Tooltip of the command `automation.run`.
    command_automation_run_tooltip = "command.automation.run.tooltip": "Run the rule's actions now, without its trigger and conditions";
    /// Title of the command `ui.automation.edit`.
    command_ui_automation_edit = "command.ui.automation.edit": "Edit rule";
    /// Tooltip of the command `ui.automation.edit`.
    command_ui_automation_edit_tooltip = "command.ui.automation.edit.tooltip": "Change the rule's trigger, conditions and actions";
    /// Title of the command `ui.automation.duplicate`.
    command_ui_automation_duplicate = "command.ui.automation.duplicate": "Duplicate rule";
    /// Tooltip of the command `ui.automation.duplicate`.
    command_ui_automation_duplicate_tooltip = "command.ui.automation.duplicate.tooltip": "Start a new rule from a copy of this one";
    /// Title of the command `automation.enabled.toggle`.
    command_automation_enabled_toggle = "command.automation.enabled.toggle": "Rule on";
    /// Tooltip of the command `automation.enabled.toggle`.
    command_automation_enabled_toggle_tooltip = "command.automation.enabled.toggle.tooltip": "A rule that is off is kept and never runs";
    /// Title of the command `automation.remove`.
    command_automation_remove = "command.automation.remove": "Delete rule";
    /// Tooltip of the command `automation.remove`.
    command_automation_remove_tooltip = "command.automation.remove.tooltip": "Remove the rule from this scene collection";
    /// Title of the command `automation.paused.toggle`.
    command_automation_paused_toggle = "command.automation.paused.toggle": "Pause automation";
    /// Tooltip of the command `automation.paused.toggle`.
    command_automation_paused_toggle_tooltip = "command.automation.paused.toggle.tooltip": "No rule runs while automation is paused; pending actions are dropped";
    /// Title of the command `marker.add`.
    command_marker_add = "command.marker.add": "Add marker";
    /// Tooltip of the command `marker.add`.
    command_marker_add_tooltip = "command.marker.add.tooltip": "Mark this moment in every running recording, for the editor project";
    /// Title of the command `ui.window.minimize`.
    command_ui_window_minimize = "command.ui.window.minimize": "Minimize";
    /// Tooltip of the command `ui.window.minimize`.
    command_ui_window_minimize_tooltip = "command.ui.window.minimize.tooltip": "Minimize the main window";
    /// Title of the command `ui.window.zoom`.
    command_ui_window_zoom = "command.ui.window.zoom": "Maximize";
    /// Tooltip of the command `ui.window.zoom`.
    command_ui_window_zoom_tooltip = "command.ui.window.zoom.tooltip": "Maximize the main window, or restore it";
    /// Title of the command `ui.window.full_screen`.
    command_ui_window_full_screen = "command.ui.window.full_screen": "Full screen";
    /// Tooltip of the command `ui.window.full_screen`.
    command_ui_window_full_screen_tooltip = "command.ui.window.full_screen.tooltip": "Show the main window full screen, or leave full screen";
    /// Title of the command `ui.help.whats_new`.
    command_ui_help_whats_new = "command.ui.help.whats_new": "What's new in this version";
    /// Tooltip of the command `ui.help.whats_new`.
    command_ui_help_whats_new_tooltip = "command.ui.help.whats_new.tooltip": "Open the release notes of this RBS version on GitHub";
    /// Title of the command `ui.app_menu.open`.
    command_ui_app_menu_open = "command.ui.app_menu.open": "Search commands";
    /// Tooltip of the command `ui.app_menu.open`.
    command_ui_app_menu_open_tooltip = "command.ui.app_menu.open.tooltip": "Open the RBS menu with its search field: every command, setting and panel";
    /// Title of the command `ui.preview.guide`.
    command_ui_preview_guide = "command.ui.preview.guide": "Guides";
    /// Tooltip of the command `ui.preview.guide`.
    command_ui_preview_guide_tooltip = "command.ui.preview.guide.tooltip": "Draw safe areas, a 3 x 3 grid or centre lines over the preview; they are never in the output";
    /// Title of the command `ui.preview.zoom`.
    command_ui_preview_zoom = "command.ui.preview.zoom": "Zoom";
    /// Tooltip of the command `ui.preview.zoom`.
    command_ui_preview_zoom_tooltip = "command.ui.preview.zoom.tooltip": "Show the picture larger than the panel: 50 %, 100 % or 200 % of the canvas, or fit it whole; Ctrl or Cmd with the wheel zooms, the wheel moves";
    /// The File menu's title.
    command_menu_file = "command.menu.file": "File";
    /// The Edit menu's title.
    command_menu_edit = "command.menu.edit": "Edit";
    /// The View menu's title.
    command_menu_view = "command.menu.view": "View";
    /// The Scene menu's title.
    command_menu_scene = "command.menu.scene": "Scene";
    /// The Source menu's title.
    command_menu_source = "command.menu.source": "Source";
    /// The Output menu's title.
    command_menu_output = "command.menu.output": "Output";
    /// The Tools menu's title.
    command_menu_tools = "command.menu.tools": "Tools";
    /// The Window menu's title.
    command_menu_window = "command.menu.window": "Window";
    /// The Help menu's title.
    command_menu_help = "command.menu.help": "Help";
    /// The Scene category's title.
    command_category_scene = "command.category.scene": "Scene";
    /// The Source category's title.
    command_category_source = "command.category.source": "Source";
    /// The Audio category's title.
    command_category_audio = "command.category.audio": "Audio";
    /// The Output category's title.
    command_category_output = "command.category.output": "Output";
    /// The Profiles category's title.
    command_category_profiles = "command.category.profiles": "Profiles";
    /// The Layout category's title.
    command_category_layout = "command.category.layout": "Layout";
    /// The App category's title.
    command_category_app = "command.category.app": "App";
    /// `item.move` toward front.
    command_item_move_front = "command.item.move.front": "Bring to front";
    /// `item.move` toward up.
    command_item_move_up = "command.item.move.up": "Bring forward";
    /// `item.move` toward down.
    command_item_move_down = "command.item.move.down": "Send backward";
    /// `item.move` toward back.
    command_item_move_back = "command.item.move.back": "Send to back";
    /// `scene.move` toward front.
    command_scene_move_front = "command.scene.move.front": "Move to top";
    /// `scene.move` toward up.
    command_scene_move_up = "command.scene.move.up": "Move up";
    /// `scene.move` toward down.
    command_scene_move_down = "command.scene.move.down": "Move down";
    /// `scene.move` toward back.
    command_scene_move_back = "command.scene.move.back": "Move to bottom";
    /// `scene.duplicate` with copied sources.
    command_scene_duplicate_copied = "command.scene.duplicate.copied": "Duplicate scene with new sources";
    /// `ui.properties.show` for the filters tab.
    command_properties_show_filters = "command.ui.properties.show.filters": "Filters…";
    /// `ui.properties.show` for the source tab.
    command_properties_show_source = "command.ui.properties.show.source": "Choose another target…";
    /// `ui.properties.show` for the audio tab.
    command_properties_show_audio = "command.ui.properties.show.audio": "Audio…";
    /// `ui.properties.show` for the transform tab.
    command_properties_show_transform = "command.ui.properties.show.transform": "Transform…";
    /// `ui.settings.open` at the loudness setting.
    command_settings_open_loudness = "command.ui.settings.open.loudness": "Loudness settings…";
    /// Closing the vertical picture's panel.
    command_panel_close_vertical = "command.ui.panel.close.vertical": "Hide vertical preview";
    /// The scene at a position.
    command_scene_position_at = "command.scene.position.at": "Scene at position {n}", n: Name;
    /// `output.with_vertical` for recording.
    command_output_with_vertical_record = "command.output.with_vertical.record": "When recording";
    /// `output.with_vertical` for streaming.
    command_output_with_vertical_stream = "command.output.with_vertical.stream": "When going live";
    /// `output.with_vertical` for recording, as a flattened row.
    command_output_with_vertical_flat_record = "command.output.with_vertical.flat.record": "Recording";
    /// `output.with_vertical` for streaming, as a flattened row.
    command_output_with_vertical_flat_stream = "command.output.with_vertical.flat.stream": "Going live";
    /// The studio rail between the pictures.
    command_studio_rail_between = "command.ui.layout.studio-rail.between": "Transition between the pictures";
    /// The studio rail below the pictures.
    command_studio_rail_below = "command.ui.layout.studio-rail.below": "Transition below the pictures";
    /// The left area's toggle.
    command_area_toggle_left = "command.ui.area.toggle.left": "Left area";
    /// The right area's toggle.
    command_area_toggle_right = "command.ui.area.toggle.right": "Right area";
    /// The bottom area's toggle.
    command_area_toggle_bottom = "command.ui.area.toggle.bottom": "Bottom area";
    /// Maximizing a named panel.
    command_panel_maximize = "command.ui.panel.maximize.named": "Maximize {name}", name: Name;
    /// A group of choices with none to run.
    command_nothing_to_do = "command.nothing-to-do": "Nothing to do.";
    /// The Settings section `general`.
    command_section_general = "command.section.general": "General";
    /// The Settings section `audio`.
    command_section_audio = "command.section.audio": "Audio";
    /// The Settings section `appearance`.
    command_section_appearance = "command.section.appearance": "Appearance";
    /// The Settings section `shortcuts`.
    command_section_shortcuts = "command.section.shortcuts": "Shortcuts";
    /// The Settings section `permissions`.
    command_section_permissions = "command.section.permissions": "Permissions";
    /// The Settings section `add_ons`.
    command_section_add_ons = "command.section.add_ons": "Add ons";
    /// The Settings section `advanced`.
    command_section_advanced = "command.section.advanced": "Advanced";
    /// The Settings section `video`.
    command_section_video = "command.section.video": "Video";
    /// The Settings section `global_sources`.
    command_section_global_sources = "command.section.global_sources": "Global sources";
    /// The Settings section `recording`.
    command_section_recording = "command.section.recording": "Recording";
    /// The Settings section `stream`.
    command_section_stream = "command.section.stream": "Stream";
    /// The Settings section `virtual_camera`.
    command_section_virtual_camera = "command.section.virtual_camera": "Virtual camera";
    /// The Settings section `remote_control`.
    command_section_remote_control = "command.section.remote_control": "Remote control";
    /// The Settings section `ai_tools`.
    command_section_ai_tools = "command.section.ai_tools": "AI tools";
    /// The Settings section `automation`.
    command_section_automation = "command.section.automation": "Automation";
    /// The Settings section `guests`.
    command_section_guests = "command.section.guests": "Guests";
}
