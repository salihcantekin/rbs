//! Renders layers through a recording fake muxer: which samples are written, when,
//! what they show, the file the chunks make, and a stopped render.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbs_core::capability::CapabilitySet;
use rbs_core::media::{
    Bytes, ChunkKind, CodecId, ContainerId, EncodedPacket, MuxChunk, StreamIndex, StreamParams,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::timing::FrameRate;
use rbs_cursor_render::{
    Control, FileClock, Image, Layer, LayerSize, RenderError, Style, Timeline, render_to_file,
};
use rbs_mux::{CreateError, MuxError, Muxer, MuxerConfig, MuxerFactory};

const MS: u64 = 1_000_000;

#[derive(Default)]
struct Seen {
    config: Option<MuxerConfig>,
    packets: Vec<(u64, Bytes)>,
}

/// Writes `HDR`, each packet's bytes, then patches the first byte to `P`.
struct FakeMov(Arc<Mutex<Seen>>);

impl AdapterFactory for FakeMov {
    fn id(&self) -> AdapterId {
        AdapterId::new("org.rbs.test.fake-mov")
    }
    fn display_name(&self) -> &str {
        "fake mov"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new())
    }
}

impl MuxerFactory for FakeMov {
    fn create(&self, config: &MuxerConfig) -> Result<Box<dyn Muxer>, CreateError> {
        self.0.lock().unwrap().config = Some(config.clone());
        Ok(Box::new(FakeSession(Arc::clone(&self.0))))
    }
}

struct FakeSession(Arc<Mutex<Seen>>);

impl Muxer for FakeSession {
    fn begin(&mut self, out: &mut Vec<MuxChunk>) -> Result<(), MuxError> {
        out.push(MuxChunk::new(ChunkKind::Header, Bytes::from_static(b"HDR")));
        Ok(())
    }
    fn write(
        &mut self,
        stream: StreamIndex,
        packet: &EncodedPacket,
        out: &mut Vec<MuxChunk>,
    ) -> Result<(), MuxError> {
        assert_eq!(stream, StreamIndex(0));
        assert_eq!(packet.codec(), CodecId::Png);
        assert!(packet.keyframe());
        self.0
            .lock()
            .unwrap()
            .packets
            .push((packet.pts().as_nanos(), packet.data().clone()));
        out.push(MuxChunk::new(
            ChunkKind::Media {
                keyframe: true,
                timestamp: packet.dts(),
            },
            Bytes::from_static(b"m"),
        ));
        Ok(())
    }
    fn finish(&mut self, out: &mut Vec<MuxChunk>) -> Result<(), MuxError> {
        out.push(MuxChunk::new(
            ChunkKind::Patch { offset: 0 },
            Bytes::from_static(b"P"),
        ));
        Ok(())
    }
}

struct Go;
impl Control for Go {
    fn keep_going(&self) -> bool {
        true
    }
}

/// Stops at its second check.
struct StopSoon(Cell<u32>);
impl Control for StopSoon {
    fn keep_going(&self) -> bool {
        self.0.set(self.0.get() + 1);
        self.0.get() < 2
    }
}

fn layer(lines: &str, seconds: u64) -> Layer {
    let file = format!(
        "{{\"kind\":\"rbs-cursor\",\"format\":1,\"canvas\":\"main\",\"size\":[640,1080],\"frame_duration\":\"1/50\"}}\n{lines}"
    );
    let timeline = Timeline::read(file.as_bytes()).unwrap();
    let shapes = vec![None; timeline.shapes().len()];
    let size = LayerSize::for_duration(640, 1080, FrameRate::FPS_50, seconds * 1_000 * MS);
    Layer::new(
        timeline,
        shapes,
        Style::default(),
        FileClock::default(),
        size,
    )
}

fn out_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rbs-cursor-render-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn a_still_cursor_writes_every_frame_with_one_picture() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let path = out_path("still.cursor.mov");
    let mut l = layer("{\"t\":0,\"x\":40.0,\"y\":30.0,\"v\":true}\n", 2);
    let done = render_to_file(&mut l, &FakeMov(Arc::clone(&seen)), &path, &Go).unwrap();
    assert_eq!((done.frames, done.samples, done.pictures), (100, 100, 1));
    let seen = seen.lock().unwrap();
    let times: Vec<u64> = seen.packets.iter().map(|p| p.0).collect();
    let every_frame: Vec<u64> = (0..100).map(|i| i * 20 * MS).collect();
    assert_eq!(times, every_frame, "constant rate: one sample per frame");
    for (_, png) in &seen.packets[1..] {
        assert_eq!(png, &seen.packets[0].1, "a repeat is the same picture");
        assert_eq!(
            png.as_ptr(),
            seen.packets[0].1.as_ptr(),
            "not encoded again"
        );
    }

    let config = seen.config.as_ref().unwrap();
    assert_eq!(config.container, ContainerId::Mov);
    assert_eq!(config.streams[0].codec, CodecId::Png);
    assert!(
        config.max_buffered() < Duration::from_millis(1),
        "a bound shorter than a picture keeps the first picture at media time 0"
    );
    let StreamParams::Video {
        format, frame_rate, ..
    } = config.streams[0].params
    else {
        panic!("not a picture stream");
    };
    assert_eq!((format.size.width, format.size.height), (640, 1080));
    assert_eq!(frame_rate, FrameRate::FPS_50);

    // The picture: the arrow's tip at (40, 30), transparent elsewhere.
    let image = Image::decode_png(&seen.packets[0].1).unwrap();
    assert_eq!((image.width, image.height), (640, 1080));
    let alpha = |x: usize, y: usize| image.rgba[(y * 640 + x) * 4 + 3];
    assert!(alpha(41, 35) > 0, "the arrow below its tip");
    assert_eq!(alpha(10, 10), 0);
    assert_eq!(alpha(39, 29), 0, "nothing above or left of the hot spot");

    let bytes = std::fs::read(&path).unwrap();
    let mut expected = b"PDR".to_vec();
    expected.extend([b'm'; 100]);
    assert_eq!(
        bytes, expected,
        "header, a hundred samples, the patch applied in place"
    );
    assert_eq!(done.bytes, 103);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn motion_encodes_a_picture_per_change_only() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let path = out_path("moving.cursor.mov");
    // Moves at 100 ms and 200 ms, still otherwise, 1 s long.
    let mut l = layer(
        "{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n{\"t\":100000000,\"x\":20.0,\"y\":10.0,\"v\":true}\n{\"t\":200000000,\"x\":30.0,\"y\":10.0,\"v\":true}\n",
        1,
    );
    let done = render_to_file(&mut l, &FakeMov(Arc::clone(&seen)), &path, &Go).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!((done.samples, done.pictures), (50, 3));
    let changes: Vec<u64> = seen
        .packets
        .windows(2)
        .filter(|w| w[0].1.as_ptr() != w[1].1.as_ptr())
        .map(|w| w[1].0)
        .collect();
    assert_eq!(changes, [100 * MS, 200 * MS], "a new picture at each move");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_stopped_render_removes_its_file() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let path = out_path("stopped.cursor.mov");
    let mut l = layer("{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n", 10);
    match render_to_file(&mut l, &FakeMov(seen), &path, &StopSoon(Cell::new(0))) {
        Err(RenderError::Stopped) => {}
        other => panic!("expected Stopped, got {other:?}"),
    }
    assert!(!path.exists());
}

#[test]
fn a_refused_stream_is_a_create_error() {
    struct Refuses;
    impl AdapterFactory for Refuses {
        fn id(&self) -> AdapterId {
            AdapterId::new("org.rbs.test.refuses")
        }
        fn display_name(&self) -> &str {
            "refuses"
        }
        fn probe(&self) -> Result<CapabilitySet, ProbeError> {
            Ok(CapabilitySet::new())
        }
    }
    impl MuxerFactory for Refuses {
        fn create(&self, _: &MuxerConfig) -> Result<Box<dyn Muxer>, CreateError> {
            Err(CreateError::Unsupported { what: "png".into() })
        }
    }
    let path = out_path("refused.cursor.mov");
    let mut l = layer("{\"t\":0,\"x\":10.0,\"y\":10.0,\"v\":true}\n", 1);
    assert!(matches!(
        render_to_file(&mut l, &Refuses, &path, &Go),
        Err(RenderError::Create(_))
    ));
    assert!(!path.exists());
}
