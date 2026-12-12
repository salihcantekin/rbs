//! Scenes.

messages! {
    #[doc = "The canvas cannot show the scene {name}."]
    scene_canvas_show_scene = "scene.canvas-show-scene": "The canvas cannot show the scene {name}.", name: Detail;
    #[doc = "The cut point {cut} ms is past the end of the stinger's file."]
    scene_cut_point_ms_past_end = "scene.cut-point-ms-past-end": "The cut point {cut} ms is past the end of the stinger's file.", cut: Detail;
    #[doc = "End the stream before switching scene collections."]
    scene_end_stream_before_switching_scene = "scene.end-stream-before-switching-scene": "End the stream before switching scene collections.";
    #[doc = "Give a volume, a mute or both."]
    scene_give_volume_mute_both = "scene.give-volume-mute-both": "Give a volume, a mute or both.";
    #[doc = "The last scene cannot be removed."]
    scene_last_scene_removed = "scene.last-scene-removed": "The last scene cannot be removed.";
    #[doc = "Only the main canvas has a T-bar."]
    scene_only_main_canvas_has_t = "scene.only-main-canvas-has-t": "Only the main canvas has a T-bar.";
    #[doc = "The scene {name} is on air or about to be, so it cannot be made inactive."]
    scene_scene_air_about_so_made = "scene.scene-air-about-so-made": "The scene {name} is on air or about to be, so it cannot be made inactive.", name: Detail;
    #[doc = "A scene needs a name."]
    scene_scene_needs_name = "scene.scene-needs-name": "A scene needs a name.";
    #[doc = "Source {id} is not a media file, so it cannot be the stinger."]
    scene_source_media_file_so_stinger = "scene.source-media-file-so-stinger": "Source {id} is not a media file, so it cannot be the stinger.", id: Detail;
    #[doc = "Stop the recording before switching scene collections."]
    scene_stop_recording_before_switching_scene = "scene.stop-recording-before-switching-scene": "Stop the recording before switching scene collections.";
    #[doc = "There is no scene {id}."]
    scene_there_scene = "scene.there-scene": "There is no scene {id}.", id: Detail;
    #[doc = "There is no scene in slot {slot}."]
    scene_there_scene_slot = "scene.there-scene-slot": "There is no scene in slot {slot}.", slot: Detail;
    #[doc = "t must be a number from 0 to 1."]
    scene_t_must_number_from_0 = "scene.t-must-number-from-0": "t must be a number from 0 to 1.";
    #[doc = "The scene collection cannot be used: {why}"]
    scene_scene_collection_used = "scene.scene-collection-used": "The scene collection cannot be used: {why}", why: Detail;
    #[doc = "The scene collection cannot run: {why}"]
    scene_scene_collection_run = "scene.scene-collection-run": "The scene collection cannot run: {why}", why: Detail;
    #[doc = "{c} is not a colour like #1a2b3c."]
    scene_colour_like_1a2b3c = "scene.colour-like-1a2b3c": "{c} is not a colour like #1a2b3c.", c: Detail;
    #[doc = "{name} is a global source: it is already in every scene."]
    scene_global_source_already_every_scene = "scene.global-source-already-every-scene": "{name} is a global source: it is already in every scene.", name: Name;
    #[doc = "step must be 1 or -1."]
    scene_step_must_1_1 = "scene.step-must-1-1": "step must be 1 or -1.";
    #[doc = "The T-bar could not move: {e}"]
    scene_t_bar_move = "scene.t-bar-move": "The T-bar could not move: {e}", e: Detail;
}
