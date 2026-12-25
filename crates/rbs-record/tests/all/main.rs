//! Integration tests of rbs-record in one binary, so the crate links once instead of
//! once per file (docs/specs/testing-strategy.md, "Test binaries"). One module per
//! test file; `support` holds the reference adapters and the clock driver they share.
//! Run one file's tests with `cargo test -p rbs-record --test all <module>::`.

mod support;

mod adaptive_bitrate;
mod background_removal;
mod bus_chains;
mod buses;
mod calibration;
mod calibration_export;
mod cursor_track;
mod destinations;
mod device_send;
mod disk_full;
mod estimate;
mod estimate_probe;
mod glide;
mod group_scroll;
mod hold;
mod iso_audio;
mod iso_video;
mod keys_source;
mod loudness;
mod media_audio_file;
mod media_hold;
mod media_open;
mod meters;
mod monitor;
mod node_pictures;
mod outputs;
mod own_chain;
mod pause;
mod pictures;
mod pointer_filters;
mod record;
mod replay;
mod return_tap;
mod scroll;
mod scroll_live;
mod show_motion;
mod slideshow_source;
mod source_retry;
mod stream_delay;
mod studio;
mod sync_measure;
mod text_source;
mod transition_cues;
mod vcam;
mod voice_check;
