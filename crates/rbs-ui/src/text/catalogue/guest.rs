//! Remote guests.

messages! {
    #[doc = "All encoders on this canvas are in use. Stop a recording or stream destination to share."]
    guest_all_encoders_canvas_use_stop = "guest.all-encoders-canvas-use-stop": "All encoders on this canvas are in use. Stop a recording or stream destination to share.";
    #[doc = "All outputs on this canvas are in use. Stop a recording or stream to share."]
    guest_all_outputs_canvas_use_stop = "guest.all-outputs-canvas-use-stop": "All outputs on this canvas are in use. Stop a recording or stream to share.";
    #[doc = "No H.264 encoder on this computer takes {width}x{height}."]
    guest_h_264_encoder_computer_takes = "guest.h-264-encoder-computer-takes": "No H.264 encoder on this computer takes {width}x{height}.", width: Int, height: Int;
    #[doc = "No H.264 encoder on this computer takes this canvas."]
    guest_h_264_encoder_computer_takes_2 = "guest.h-264-encoder-computer-takes-2": "No H.264 encoder on this computer takes this canvas.";
    #[doc = "At most {max_guest_sources} guests pair or run at once."]
    guest_most_guests_pair_run_once = "guest.most-guests-pair-run-once": "At most {max_guest_sources} guests pair or run at once.", max_guest_sources: Detail;
    #[doc = "The share's encoder or output stopped."]
    guest_share_s_encoder_output_stopped = "guest.share-s-encoder-output-stopped": "The share's encoder or output stopped.";
    #[doc = "There is no vertical canvas."]
    guest_there_vertical_canvas = "guest.there-vertical-canvas": "There is no vertical canvas.";
    /// A share of a program that contains a guest (ADR-0139 decision 13).
    guest_return_mix_comes_later = "guest.return-mix-comes-later": "Sharing a program that contains a guest needs a return mix, which comes later.";
    #[doc = "A share's picture has even sides, the long one 320 to 3840 and the short one 180 to 2160, not {width} x {height}."]
    guest_share_size_range = "guest.share-size-range": "A share's picture has even sides, the long one 320 to 3840 and the short one 180 to 2160, not {width} x {height}.", width: Int, height: Int;
    #[doc = "Send at most takes a shorter side of 360, 540, 720 or 1080, not {value}."]
    guest_share_max_short_side = "guest.share-max-short-side": "Send at most takes a shorter side of 360, 540, 720 or 1080, not {value}.", value: Int;
    #[doc = "A share's picture cannot be larger than its canvas ({canvas_width} x {canvas_height}), not {width} x {height}."]
    guest_share_larger_than_canvas = "guest.share-larger-than-canvas": "A share's picture cannot be larger than its canvas ({canvas_width} x {canvas_height}), not {width} x {height}.", canvas_width: Int, canvas_height: Int, width: Int, height: Int;
    #[doc = "A share's bitrate is {min} to {max} bit/s, not {bitrate}."]
    guest_share_bitrate_range = "guest.share-bitrate-range": "A share's bitrate is {min} to {max} bit/s, not {bitrate}.", min: Int, max: Int, bitrate: Int;
}
