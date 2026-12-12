//! Edits in general.

messages! {
    #[doc = "The encoder {id} is not available on this system."]
    edit_encoder_available_system = "edit.encoder-available-system": "The encoder {id} is not available on this system.", id: Detail;
    #[doc = "This filter is not there any more."]
    edit_filter_there_any_more = "edit.filter-there-any-more": "This filter is not there any more.";
    #[doc = "A group needs at least two sources."]
    edit_group_needs_least_two_sources = "edit.group-needs-least-two-sources": "A group needs at least two sources.";
    #[doc = "This group is not there any more."]
    edit_group_there_any_more = "edit.group-there-any-more": "This group is not there any more.";
    #[doc = "Recording is not available on {os_name} yet: this system has no video encoder RBS can use."]
    edit_recording_available_yet_system_has = "edit.recording-available-yet-system-has": "Recording is not available on {os_name} yet: this system has no video encoder RBS can use.", os_name: Name;
    #[doc = "The scene {name} is on air, so it cannot be made inactive."]
    edit_scene_air_so_made_inactive = "edit.scene-air-so-made-inactive": "The scene {name} is on air, so it cannot be made inactive.", name: Detail;
    #[doc = "The scene could not be changed ({other}). Try again."]
    edit_scene_changed_try_again = "edit.scene-changed-try-again": "The scene could not be changed ({other}). Try again.", other: Detail;
    #[doc = "The scene changed in a way this step cannot be applied to. {e}"]
    edit_scene_changed_way_step_applied = "edit.scene-changed-way-step-applied": "The scene changed in a way this step cannot be applied to. {e}", e: Message;
    #[doc = "The scene changed in a way this step cannot be applied to, and part of it may have been applied; the undo history was cleared. {e}"]
    edit_scene_changed_way_step_applied_2 = "edit.scene-changed-way-step-applied-2": "The scene changed in a way this step cannot be applied to, and part of it may have been applied; the undo history was cleared. {e}", e: Message;
    #[doc = "Scroll is for sources, not for scenes placed in a scene."]
    edit_scroll_sources_scenes_placed_scene = "edit.scroll-sources-scenes-placed-scene": "Scroll is for sources, not for scenes placed in a scene.";
    #[doc = "Shape and border are for sources, not for scenes placed in a scene."]
    edit_shape_border_sources_scenes_placed = "edit.shape-border-sources-scenes-placed": "Shape and border are for sources, not for scenes placed in a scene.";
    #[doc = "A source of a group cannot be moved away from the group. Ungroup it first."]
    edit_source_group_moved_away_from = "edit.source-group-moved-away-from": "A source of a group cannot be moved away from the group. Ungroup it first.";
    #[doc = "This source is the stinger, so it cannot be in a scene."]
    edit_source_stinger_so_scene = "edit.source-stinger-so-scene": "This source is the stinger, so it cannot be in a scene.";
    #[doc = "Sources of two scenes cannot be in one group."]
    edit_sources_two_scenes_one_group = "edit.sources-two-scenes-one-group": "Sources of two scenes cannot be in one group.";
    #[doc = "Nothing to undo."]
    edit_nothing_to_undo = "edit.nothing-to-undo": "Nothing to undo.";
    #[doc = "Nothing to redo."]
    edit_nothing_to_redo = "edit.nothing-to-redo": "Nothing to redo.";
}
