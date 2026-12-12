//! Outputs.

messages! {
    #[doc = "Enter the server in Settings, Stream."]
    output_enter_server_settings_stream = "output.enter-server-settings-stream": "Enter the server in Settings, Stream.";
    #[doc = "This scene cannot be shown on the vertical canvas."]
    output_scene_shown_vertical_canvas = "output.scene-shown-vertical-canvas": "This scene cannot be shown on the vertical canvas.";
    #[doc = "No scene can be shown on a vertical canvas: the scenes belong to the main canvas."]
    output_scene_shown_vertical_canvas_scenes = "output.scene-shown-vertical-canvas-scenes": "No scene can be shown on a vertical canvas: the scenes belong to the main canvas.";
    #[doc = "Stop the recording or stream of the vertical canvas first."]
    output_stop_recording_stream_vertical_canvas = "output.stop-recording-stream-vertical-canvas": "Stop the recording or stream of the vertical canvas first.";
    #[doc = "Stop sharing the vertical canvas first."]
    output_stop_sharing_vertical_canvas_first = "output.stop-sharing-vertical-canvas-first": "Stop sharing the vertical canvas first.";
    #[doc = "There is no canvas."]
    output_there_canvas = "output.there-canvas": "There is no canvas.";
    #[doc = "There is a vertical canvas already."]
    output_there_vertical_canvas_already = "output.there-vertical-canvas-already": "There is a vertical canvas already.";
    #[doc = "The vertical canvas shows another scene: its boxes are edited while it shows the scene on air outside studio mode."]
    output_vertical_canvas_shows_another_scene = "output.vertical-canvas-shows-another-scene": "The vertical canvas shows another scene: its boxes are edited while it shows the scene on air outside studio mode.";
    #[doc = "The vertical canvas shows no scene."]
    output_vertical_canvas_shows_scene = "output.vertical-canvas-shows-scene": "The vertical canvas shows no scene.";
    #[doc = "The virtual camera is not available on this computer."]
    output_virtual_camera_available_computer = "output.virtual-camera-available-computer": "The virtual camera is not available on this computer.";
    #[doc = "The virtual camera stopped: it could not start again with the new canvas."]
    output_virtual_camera_stopped_start_again = "output.virtual-camera-stopped-start-again": "The virtual camera stopped: it could not start again with the new canvas.";
    #[doc = "The virtual camera did not start: {e}"]
    output_virtual_camera_did_start = "output.virtual-camera-did-start": "The virtual camera did not start: {e}", e: Detail;
    #[doc = "The vertical canvas did not start: {e}"]
    output_vertical_canvas_did_start = "output.vertical-canvas-did-start": "The vertical canvas did not start: {e}", e: Detail;
    #[doc = "The vertical preview did not start: {e}"]
    output_vertical_preview_did_start = "output.vertical-preview-did-start": "The vertical preview did not start: {e}", e: Detail;
    #[doc = "The vertical canvas could not stop: {e}"]
    output_vertical_canvas_stop = "output.vertical-canvas-stop": "The vertical canvas could not stop: {e}", e: Detail;
    #[doc = "The vertical canvas could not change size: {e}"]
    output_vertical_canvas_change_size = "output.vertical-canvas-change-size": "The vertical canvas could not change size: {e}", e: Detail;
    #[doc = "The vertical canvas did not start at that size: {e}"]
    output_vertical_canvas_did_start_size = "output.vertical-canvas-did-start-size": "The vertical canvas did not start at that size: {e}", e: Detail;
}
