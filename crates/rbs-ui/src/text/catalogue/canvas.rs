//! The canvas.

messages! {
    #[doc = "Canvas {width} x {height} is not supported: sides must be even, 2 to {max_side} pixels."]
    canvas_canvas_x_supported_sides_must = "canvas.canvas-x-supported-sides-must": "Canvas {width} x {height} is not supported: sides must be even, 2 to {max_side} pixels.", width: Int, height: Int, max_side: Detail;
    #[doc = "End the stream before changing the canvas."]
    canvas_end_stream_before_changing_canvas = "canvas.end-stream-before-changing-canvas": "End the stream before changing the canvas.";
    #[doc = "An internal error stopped the studio while it restarted."]
    canvas_internal_error_stopped_studio_while = "canvas.internal-error-stopped-studio-while": "An internal error stopped the studio while it restarted.";
    #[doc = "No offset is remembered for this device."]
    canvas_offset_remembered_device = "canvas.offset-remembered-device": "No offset is remembered for this device.";
    #[doc = "RBS stopped the studio after repeated internal errors (reports were saved)."]
    canvas_rbs_stopped_studio_after_repeated = "canvas.rbs-stopped-studio-after-repeated": "RBS stopped the studio after repeated internal errors (reports were saved).";
    #[doc = "Remove the connected guests before changing the canvas."]
    canvas_remove_connected_guests_before_changing = "canvas.remove-connected-guests-before-changing": "Remove the connected guests before changing the canvas.";
    #[doc = "Stop the recording before changing the canvas."]
    canvas_stop_recording_before_changing_canvas = "canvas.stop-recording-before-changing-canvas": "Stop the recording before changing the canvas.";
    #[doc = "Stop sharing before changing the canvas."]
    canvas_stop_sharing_before_changing_canvas = "canvas.stop-sharing-before-changing-canvas": "Stop sharing before changing the canvas.";
    /// A recording or stream size that changes the canvas's shape.
    canvas_output_size_keeps_shape = "canvas.output-size-keeps-shape": "Output size {width} x {height} does not keep this canvas's shape.", width: Int, height: Int;
    /// Why a canvas's recording or stream stopped after a caught panic.
    canvas_internal_error_ended_it = "canvas.internal-error-ended-it": "An internal error ended it (a report was saved).";
    #[doc = "the canvas is gone"]
    canvas_canvas_gone = "canvas.canvas-gone": "the canvas is gone";
    #[doc = "The canvas {width} x {height} cannot be used: {why}"]
    canvas_canvas_x_used = "canvas.canvas-x-used": "The canvas {width} x {height} cannot be used: {why}", width: Int, height: Int, why: Detail;
    #[doc = "injected fault: RestartFails"]
    canvas_injected_fault_restartfails = "canvas.injected-fault-restartfails": "injected fault: RestartFails";
    #[doc = "{fps} frames per second is not supported; use 24, 25, 30, 50 or 60."]
    canvas_rate_unsupported = "canvas.rate-unsupported": "{fps} frames per second is not supported; use 24, 25, 30, 50 or 60.", fps: Int;
    #[doc = "The vertical canvas did not start. {why}"]
    canvas_vertical_not_started = "canvas.vertical-not-started": "The vertical canvas did not start. {why}", why: Message;
}
