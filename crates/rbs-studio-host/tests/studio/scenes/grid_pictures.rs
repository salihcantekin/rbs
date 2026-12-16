//! The Scenes grid's remembered pictures (ADR-0251 decision 6) are the scene itself at
//! its own layout: a program change glides (ADR-0100, the default Move), and a picture
//! taken during the glide showed the boxes on their way, so a scene's tile looked like
//! another scene (owner's Mac test, 2026-12-15). The grab now waits for the glide to
//! end. The engine runs on a `TestClock` the test moves on while no update comes; the
//! wait ends on the awaited picture, with a bound only as a hang guard (ADR-0032).

use rbs_core::media::{FramePayload, Size, VideoFrame};
use rbs_core::timing::FrameRate;
use rbs_studio_host::studio_host::Command;

use super::*;

const W: u32 = 640;
const H: u32 = 360;

/// A started host, its updates, the API and a client, and the engine's clock.
type Started = (
    StudioHost,
    Receiver<Update>,
    ApiServer,
    Client,
    Arc<TestClock>,
);

/// A started host on a `W x H` canvas, with its engine clock.
fn started() -> Option<Started> {
    started_with(false)
}

/// [`started`], with the platform's preview pictures (studio mode's preview scene
/// runs only with one) when `preview`.
fn started_with(preview: bool) -> Option<Started> {
    let gpu = gpu()?;
    let clock = Arc::new(TestClock::new());
    let engine_clock = Arc::clone(&clock);
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::canvas(Size::new(W, H), FrameRate::FPS_30);
    if !preview {
        config.preview = None;
    }
    let host = StudioHost::spawn(
        config,
        || {
            let mut a = RecordAdapters::new();
            a.sources
                .register_capture(Arc::new(TestCaptureFactory::new()))
                .unwrap();
            a.sources
                .register_audio(Arc::new(TestAudioBackend::new()))
                .unwrap();
            (a, Vec::new())
        },
        move || Ok(gpu),
        move || {
            Engine::with_clock(
                engine_clock.clone(),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    next(&updates, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let server = ServerConfig::new(ClientInfo::new("rbs", "test")).unwrap();
    let (api, endpoint) =
        ApiServer::start(server, TokenStore::new(), ApiOptions::new(host.api_waker())).unwrap();
    host.attach_api(endpoint, None);
    let (out_tx, out_rx) = mpsc::channel();
    let handle = api
        .inbox()
        .connect(
            PeerInfo::same_user_ipc(),
            Box::new(ChannelSender(out_tx)),
            Box::new(|| {}),
        )
        .unwrap();
    let mut c = Client {
        handle,
        rx: out_rx,
        next: 1,
        events: Vec::new(),
    };
    ok(&c.call(
        "session.hello",
        json!({"protocols": ["1.6"], "client": {"name": "test", "version": "1"}}),
    ));
    Some((host, updates, api, c, clock))
}

/// The next picture of `scene`; the clock moves on 2 ms while no update comes for
/// 5 ms, so the engine renders and the glide runs, slower than real time: a grab taken
/// before the glide ends sees the boxes on their way however slow the GPU's readback
/// is (a software adapter on CI).
fn picture_of(rx: &Receiver<Update>, clock: &TestClock, scene: u64) -> Arc<VideoFrame> {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "no picture of scene {scene}"
        );
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(Update::ScenePicture { scene: s, frame }) if u64::from(s.get()) == scene => {
                return frame;
            }
            Ok(Update::Failed(e)) => panic!("the studio failed: {e}"),
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => clock.advance(Duration::from_millis(2)),
            Err(e) => panic!("the host answered: {e}"),
        }
    }
}

/// The RGBA pixel at (`fx`, `fy`), fractions of the picture.
fn pixel(frame: &VideoFrame, fx: f32, fy: f32) -> [u8; 4] {
    let FramePayload::System(sys) = frame.payload() else {
        panic!("not a system frame");
    };
    let size = frame.format().size;
    let (bytes, stride) = sys.plane(0).unwrap();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (x, y) = (
        (size.width as f32 * fx) as usize,
        (size.height as f32 * fy) as usize,
    );
    let at = y * stride + x * 4;
    bytes[at..at + 4].try_into().unwrap()
}

fn set_box(c: &mut Client, source: u64, position: [f32; 2], size: [f32; 2]) {
    ok(&c.call(
        "item.set_box",
        json!({"source": source, "position": position, "size": size}),
    ));
}

fn switch(c: &mut Client, scene: u64, kind: &str) {
    ok(&c.call("scene.switch", json!({"scene": scene, "kind": kind})));
}

#[test]
fn a_scene_picture_is_the_scene_at_its_own_layout_not_the_glide_to_it() {
    let Some((host, rx, _api, mut c, clock)) = started() else {
        return;
    };
    let (w, h) = (W as f32, H as f32);
    // The first scene shows the screen over the whole canvas; the second places the
    // same screen in its top-left quarter, so the change glides the box.
    let full = scenes(&mut c)["program"].as_u64().unwrap();
    let screen = add(&mut c, "screen", "Screen");
    set_box(&mut c, screen, [0.0, 0.0], [w, h]);
    let small = ok(&c.call("scene.add", json!({"name": "Small"})))["scene"]
        .as_u64()
        .unwrap();
    ok(&c.call("item.add", json!({"source": screen, "scene": small})));
    switch(&mut c, small, "cut");
    set_box(&mut c, screen, [0.0, 0.0], [w / 4.0, h / 4.0]);
    switch(&mut c, full, "cut");

    // The Grid opens on the full scene: its picture is taken at once.
    host.send(Command::SetPictures {
        main: true,
        vertical: false,
        grid: true,
    });
    let whole = picture_of(&rx, &clock, full);
    let screen_colour = pixel(&whole, 0.75, 0.75);
    assert_eq!(pixel(&whole, 0.1, 0.1), screen_colour, "a flat test screen");

    // The default Move glides the screen from the whole canvas to its quarter.
    switch(&mut c, small, "move");
    let quarter = picture_of(&rx, &clock, small);
    assert_eq!(
        pixel(&quarter, 0.1, 0.1),
        screen_colour,
        "the screen in its quarter"
    );
    assert_ne!(
        pixel(&quarter, 0.75, 0.75),
        screen_colour,
        "the picture shows the screen still on its way from the whole canvas"
    );
    drop(c);
    drop(host);
}

/// In studio mode the grid follows the preview scene, grabbed from its own picture,
/// so a scene has its picture before it goes on air, and once more from the program
/// when it goes on air (owner, 2026-12-16).
#[test]
fn in_studio_mode_the_preview_scene_gets_its_picture() {
    if !cfg!(any(target_os = "macos", windows)) {
        return; // No preview pictures elsewhere, so no preview scene picture.
    }
    let Some((host, rx, _api, mut c, clock)) = started_with(true) else {
        return;
    };
    let (w, h) = (W as f32, H as f32);
    let full = scenes(&mut c)["program"].as_u64().unwrap();
    let screen = add(&mut c, "screen", "Screen");
    set_box(&mut c, screen, [0.0, 0.0], [w, h]);
    let small = ok(&c.call("scene.add", json!({"name": "Small"})))["scene"]
        .as_u64()
        .unwrap();
    ok(&c.call("item.add", json!({"source": screen, "scene": small})));
    switch(&mut c, small, "cut");
    set_box(&mut c, screen, [0.0, 0.0], [w / 4.0, h / 4.0]);
    switch(&mut c, full, "cut");
    host.send(Command::SetPictures {
        main: true,
        vertical: false,
        grid: true,
    });
    let whole = picture_of(&rx, &clock, full);
    let screen_colour = pixel(&whole, 0.75, 0.75);

    // Studio mode with the small scene in Preview: its picture comes, the program
    // stays the full scene.
    ok(&c.call("canvas.set_preview", json!({"scene": small})));
    let quarter = picture_of(&rx, &clock, small);
    assert_eq!(pixel(&quarter, 0.1, 0.1), screen_colour);
    assert_ne!(pixel(&quarter, 0.75, 0.75), screen_colour);
    assert_eq!(scenes(&mut c)["program"], full);

    // On air by the transition: its tile is taken once more, from the program.
    ok(&c.call("canvas.transition", json!({"kind": "cut"})));
    let aired = picture_of(&rx, &clock, small);
    assert_eq!(pixel(&aired, 0.1, 0.1), screen_colour);
    assert_ne!(pixel(&aired, 0.75, 0.75), screen_colour);
    drop(c);
    drop(host);
}
