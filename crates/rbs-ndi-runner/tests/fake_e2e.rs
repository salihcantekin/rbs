//! End-to-end tests of the `rbs-ndi-runner` helper binary in `--fake` mode:
//! verifies IPC handshake, discovery, SHM picture & sound delivery, audio-only
//! bandwidth drop, fault injection (`--crash-after`), and clean shutdown
//! (ADR-0229 Consequences).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rbs_ndi_ipc::{
    HelperToStudio, NdiQuality, PROTOCOL_VERSION, StudioToHelper, decode_helper, encode_studio,
    read_frame, write_frame,
};
use rbs_ndi_shm::{NdiSection, PixelLayout};

fn runner_bin() -> &'static str {
    env!("CARGO_BIN_EXE_rbs-ndi-runner")
}

fn send(stdin: &mut impl Write, msg: &StudioToHelper) {
    let payload = encode_studio(msg).expect("encode studio message");
    write_frame(stdin, &payload).expect("write IPC frame");
    stdin.flush().expect("flush IPC stdin");
}

fn recv(stdout: &mut impl std::io::Read) -> HelperToStudio {
    let raw = read_frame(stdout)
        .expect("read IPC frame")
        .expect("unexpected EOF from helper");
    decode_helper(&raw).expect("decode helper frame")
}

#[test]
fn fake_runner_discovers_streams_shm_and_drops_video_to_audio_only() {
    let mut child = Command::new(runner_bin())
        .arg("--fake")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn rbs-ndi-runner --fake");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();

    // 1. Handshake.
    match recv(&mut stdout) {
        HelperToStudio::Hello {
            version,
            runtime_version,
        } => {
            assert_eq!(version, PROTOCOL_VERSION);
            assert!(runtime_version.contains("fake"));
        }
        other => panic!("expected Hello, got {other:?}"),
    }

    // 2. Discovery.
    send(&mut stdin, &StudioToHelper::Find { active: true });
    let found = match recv(&mut stdout) {
        HelperToStudio::Found { sources } => sources,
        other => panic!("expected Found, got {other:?}"),
    };
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "TEST-HOST (Fake Camera)");

    // 3. Create user-only SHM section and open receiver.
    let receiver = 7_u64;
    let cap = 320 * 180 * 3 / 2;
    let mut section = NdiSection::create(cap).expect("create SHM section");
    let section_name = section.name().to_owned();

    send(
        &mut stdin,
        &StudioToHelper::Open {
            receiver,
            ndi_name: found[0].name.clone(),
            url_address: Some(found[0].url.clone()),
            quality: NdiQuality::Full,
            sound: true,
            alpha: false,
            section: section_name,
        },
    );

    match recv(&mut stdout) {
        HelperToStudio::Opened {
            receiver: r,
            width,
            height,
        } => {
            assert_eq!(r, receiver);
            assert_eq!((width, height), (320, 180));
        }
        other => panic!("expected Opened, got {other:?}"),
    }

    // 4. Verify picture and sound frames arrive in SHM.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got_picture = false;
    let mut got_sound = false;

    while Instant::now() < deadline && !(got_picture && got_sound) {
        if let Some(pic) = section.read_next_picture() {
            assert_eq!((pic.meta.width, pic.meta.height), (320, 180));
            assert_eq!(pic.meta.format, PixelLayout::Nv12);
            assert_eq!(pic.data.len(), 320 * 180 * 3 / 2);
            got_picture = true;
        }
        if let Some(snd) = section.read_next_sound() {
            assert_eq!(snd.meta.sample_rate, 48_000);
            assert_eq!(snd.meta.channels, 2);
            assert!(!snd.samples.is_empty());
            got_sound = true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(got_picture, "never received a picture frame from SHM");
    assert!(got_sound, "never received a sound block from SHM");

    // 5. Drop to audio-only (off-scene): sound keeps arriving, picture stops.
    send(
        &mut stdin,
        &StudioToHelper::Bandwidth {
            receiver,
            video: false,
        },
    );
    std::thread::sleep(Duration::from_millis(80));
    // Drain any in-flight picture frames.
    while section.read_next_picture().is_some() {}

    let audio_only_deadline = Instant::now() + Duration::from_millis(500);
    let mut pics_after_drop = 0_u32;
    let mut more_sound = 0_u32;
    while Instant::now() < audio_only_deadline {
        if section.read_next_picture().is_some() {
            pics_after_drop += 1;
        }
        if section.read_next_sound().is_some() {
            more_sound += 1;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(pics_after_drop, 0, "video should stop in audio-only mode");
    assert!(
        more_sound >= 2,
        "sound must stay continuous in audio-only mode"
    );

    // 6. Clean close and shutdown.
    send(&mut stdin, &StudioToHelper::Close { receiver });
    send(&mut stdin, &StudioToHelper::Shutdown);
    drop(stdin);

    let status = child.wait().expect("wait for helper exit");
    assert!(status.success(), "helper should exit cleanly: {status}");
}

#[test]
fn fake_runner_crash_after_exits_nonzero() {
    let mut child = Command::new(runner_bin())
        .args(["--fake", "--crash-after=2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn rbs-ndi-runner --fake --crash-after=2");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let _ = recv(&mut stdout); // Hello

    let receiver = 9_u64;
    let section = NdiSection::create(320 * 180 * 3 / 2).expect("create SHM");
    let section_name = section.name().to_owned();

    send(
        &mut stdin,
        &StudioToHelper::Open {
            receiver,
            ndi_name: "TEST-HOST (Fake Camera)".into(),
            url_address: None,
            quality: NdiQuality::Full,
            sound: false,
            alpha: false,
            section: section_name,
        },
    );
    let _ = recv(&mut stdout); // Opened

    let status = child.wait().expect("wait for crash");
    assert!(
        !status.success(),
        "expected non-zero exit from --crash-after=2"
    );
}
