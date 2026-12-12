//! Deterministic fake NDI runner speaking `rbs-ndi-ipc` and `rbs-ndi-shm` for
//! end-to-end tests without a real NDI runtime or network (ADR-0229 Consequences).

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rbs_ndi_ipc::{
    FoundSource, HEARTBEAT_PERIOD, HelperToStudio, PROTOCOL_VERSION, StudioToHelper, decode_studio,
    encode_helper, read_frame, write_frame,
};
use rbs_ndi_shm::{ColorMatrix, ColorRange, NdiSection, PixelLayout, RawPictureMeta, RawSoundMeta};

/// Fault injection options for supervisor tests (`--fake` mode).
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeOptions {
    /// Exit abnormally after `n` published video frames (`--crash-after=N`).
    pub crash_after: Option<u32>,
    /// Stop beating heartbeats after `n` frames (`--hang`).
    pub hang: bool,
}

struct FakeReceiver {
    stop: Arc<AtomicBool>,
    video_enabled: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

/// Runs the fake helper loop on `input` (stdin) and `output` (stdout).
pub fn run_fake(
    input: &mut impl Read,
    output: &mut impl Write,
    opts: FakeOptions,
) -> io::Result<()> {
    send(
        output,
        &HelperToStudio::Hello {
            version: PROTOCOL_VERSION,
            runtime_version: "fake-6.0.0".into(),
        },
    )?;

    let mut receivers: HashMap<u64, FakeReceiver> = HashMap::new();
    while let Some(raw) = read_frame(input)? {
        let Ok(msg) = decode_studio(&raw) else {
            continue;
        };
        match msg {
            StudioToHelper::Find { active } => {
                if active {
                    send(
                        output,
                        &HelperToStudio::Found {
                            sources: vec![FoundSource {
                                name: "TEST-HOST (Fake Camera)".into(),
                                url: "127.0.0.1:5961".into(),
                            }],
                        },
                    )?;
                }
            }
            StudioToHelper::Open {
                receiver,
                sound,
                alpha,
                section,
                ..
            } => {
                let width = 320_u32;
                let height = 180_u32;
                let cap = if alpha {
                    (width * height * 4) as usize
                } else {
                    (width * height * 3 / 2) as usize
                };
                if let Ok(sec) = NdiSection::open(&section, cap) {
                    send(
                        output,
                        &HelperToStudio::Opened {
                            receiver,
                            width,
                            height,
                        },
                    )?;
                    let stop = Arc::new(AtomicBool::new(false));
                    let video_enabled = Arc::new(AtomicBool::new(true));
                    let stop_c = Arc::clone(&stop);
                    let vid_c = Arc::clone(&video_enabled);
                    let join = thread::spawn(move || {
                        pump_fake(sec, width, height, alpha, sound, stop_c, vid_c, opts);
                    });
                    receivers.insert(
                        receiver,
                        FakeReceiver {
                            stop,
                            video_enabled,
                            join: Some(join),
                        },
                    );
                }
            }
            StudioToHelper::Bandwidth { receiver, video } => {
                if let Some(r) = receivers.get(&receiver) {
                    r.video_enabled.store(video, Ordering::Release);
                }
            }
            StudioToHelper::Close { receiver } => {
                if let Some(mut r) = receivers.remove(&receiver) {
                    r.stop.store(true, Ordering::Release);
                    if let Some(j) = r.join.take() {
                        let _ = j.join();
                    }
                }
            }
            StudioToHelper::Shutdown => break,
        }
    }
    for (_, mut r) in receivers {
        r.stop.store(true, Ordering::Release);
        if let Some(j) = r.join.take() {
            let _ = j.join();
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn pump_fake(
    sec: NdiSection,
    width: u32,
    height: u32,
    alpha: bool,
    sound: bool,
    stop: Arc<AtomicBool>,
    video_enabled: Arc<AtomicBool>,
    opts: FakeOptions,
) {
    let start = Instant::now();
    let mut last_beat = Instant::now();
    let mut frame_seq = 0_u64;
    let mut sound_seq = 0_u64;
    let payload = if alpha {
        vec![0x80_u8; (width * height * 4) as usize]
    } else {
        vec![0x80_u8; (width * height * 3 / 2) as usize]
    };
    let samples = vec![0.1_f32; 960]; // 10 ms stereo @ 48 kHz

    while !stop.load(Ordering::Acquire) {
        if !opts.hang && last_beat.elapsed() >= HEARTBEAT_PERIOD {
            sec.beat_heartbeat();
            last_beat = Instant::now();
        }
        let ts = start.elapsed().as_nanos() as i64;
        if video_enabled.load(Ordering::Acquire) {
            frame_seq += 1;
            let meta = RawPictureMeta {
                seq: frame_seq,
                timestamp_ns: ts,
                timecode_ns: ts,
                width,
                height,
                stride: if alpha { width * 4 } else { width },
                format: if alpha {
                    PixelLayout::Rgba8 as u32
                } else {
                    PixelLayout::Nv12 as u32
                },
                matrix: ColorMatrix::Bt601 as u32,
                range: ColorRange::Limited as u32,
                aspect_num: 16,
                aspect_den: 9,
                len: payload.len() as u32,
            };
            let _ = sec.write_picture(meta, &payload);
            if opts.crash_after.is_some_and(|n| frame_seq >= u64::from(n)) {
                std::process::exit(99);
            }
        }
        if sound {
            sound_seq += 1;
            let smeta = RawSoundMeta {
                seq: sound_seq,
                timestamp_ns: ts,
                sample_rate: 48_000,
                channels: 2,
                frames: 480,
                len: (samples.len() * 4) as u32,
            };
            let _ = sec.write_sound(smeta, &samples);
        }
        thread::sleep(Duration::from_millis(16));
    }
}

fn send(out: &mut impl Write, msg: &HelperToStudio) -> io::Result<()> {
    let payload = encode_helper(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    write_frame(out, &payload)
}
