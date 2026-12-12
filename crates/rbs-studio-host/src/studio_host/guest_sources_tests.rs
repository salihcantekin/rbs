//! The guest source pairing state machine against a fake pairing adapter and a fake
//! studio (spec `guest-source.md`). The worker is real; its receiver and decoders are
//! fakes, so no socket or GPU is used.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_codec::{
    AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, CreateError, DecodeError, VideoDecoder,
    VideoDecoderConfig, VideoDecoderFactory,
};
use rbs_core::capability::CapabilitySet;
use rbs_core::media::{AudioFormat, EncodedPacket};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::{TestClock, Timestamp};
use rbs_peer::{
    AcceptSettings, CheckPhrase, CodeError, CodeKind, Dropped, Envelope, FailureReason,
    InviteSettings, MediaHandle, PairingCode, PeerError, PeerEvent, PeerFactory, PeerReceiver,
    PeerRole, PeerSession, PeerState, PendingInvite, ReceivedFrame, SessionId, TransportKind,
};
use rbs_scene::model::SourceId;
use rbs_sources::guest::{GuestControl, GuestDecoding, GuestSettings, guest_source};

use super::guest_share::ShareRefusal;
use super::guest_sources::*;

const T0: Timestamp = Timestamp::ZERO;

#[derive(Default)]
struct Script {
    state: Option<PeerState>,
    events: Vec<PeerEvent>,
    closed: u32,
    accepted: Vec<AcceptSettings>,
    receiver_ended: Arc<AtomicBool>,
}

type Shared = Arc<Mutex<Script>>;

fn id() -> SessionId {
    SessionId::new([9; 16]).unwrap()
}

fn code() -> PairingCode {
    Envelope::new(
        CodeKind::Answer,
        TransportKind::WebRtc,
        id(),
        1_000,
        vec![1],
    )
    .encode()
    .unwrap()
}

struct FakeFactory(Shared);

impl PeerFactory for FakeFactory {
    fn type_id(&self) -> &'static str {
        "test.peer"
    }
    fn transport(&self) -> TransportKind {
        TransportKind::WebRtc
    }
    fn create_invite(&self, _: &InviteSettings) -> Result<Box<dyn PendingInvite>, PeerError> {
        Err(PeerError::AlreadyUsed)
    }
    fn accept_invite(
        &self,
        invite: &str,
        settings: &AcceptSettings,
    ) -> Result<Box<dyn PeerSession>, PeerError> {
        if invite != "good" {
            return Err(PeerError::Code(CodeError::Expired));
        }
        let mut s = self.0.lock().unwrap();
        s.state = Some(PeerState::Gathering);
        s.accepted.push(settings.clone());
        Ok(Box::new(FakeSession(Arc::clone(&self.0), code(), true)))
    }
}

struct FakeSession(Shared, PairingCode, bool);

impl PeerSession for FakeSession {
    fn session_id(&self) -> SessionId {
        id()
    }
    fn role(&self) -> PeerRole {
        PeerRole::Answerer
    }
    fn state(&self) -> PeerState {
        self.0.lock().unwrap().state.unwrap()
    }
    fn answer_code(&self) -> Option<&PairingCode> {
        (self.state() != PeerState::Gathering).then_some(&self.1)
    }
    fn poll_event(&mut self) -> Option<PeerEvent> {
        let mut s = self.0.lock().unwrap();
        (!s.events.is_empty()).then(|| s.events.remove(0))
    }
    fn check_phrase(&self) -> Option<CheckPhrase> {
        None
    }
    fn confirm_phrase(&mut self) -> Result<(), PeerError> {
        let mut s = self.0.lock().unwrap();
        if !matches!(s.state, Some(PeerState::Connected { .. })) {
            return Err(PeerError::NotConnected);
        }
        s.state = Some(PeerState::Connected { confirmed: true });
        Ok(())
    }
    fn media(&self) -> MediaHandle {
        MediaHandle::new(Arc::new(()))
    }
    fn take_receiver(&mut self) -> Option<Box<dyn PeerReceiver>> {
        let ended = Arc::clone(&self.0.lock().unwrap().receiver_ended);
        std::mem::take(&mut self.2).then(|| Box::new(FakeRx(ended)) as Box<dyn PeerReceiver>)
    }
    fn close(&mut self) {
        self.0.lock().unwrap().closed += 1;
    }
}

struct FakeRx(Arc<AtomicBool>);

impl PeerReceiver for FakeRx {
    fn poll(&mut self) -> Option<ReceivedFrame> {
        None
    }
    fn request_keyframe(&self) {}
    fn confirmed(&self) -> bool {
        true
    }
    fn ended(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    fn dropped(&self) -> Dropped {
        Dropped::new(0, 0)
    }
}

struct NoVideo;

impl AdapterFactory for NoVideo {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.video-decode")
    }
    fn display_name(&self) -> &str {
        "Test video decoder"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new())
    }
}

impl VideoDecoderFactory for NoVideo {
    fn create(&self, _: &VideoDecoderConfig) -> Result<Box<dyn VideoDecoder>, CreateError> {
        Err(CreateError::ResourceExhausted)
    }
}

struct Silence;

impl AudioDecoder for Silence {
    fn format(&self) -> AudioFormat {
        AudioFormat::STEREO_48K
    }
    fn max_frames(&self) -> usize {
        5760
    }
    fn decode(&mut self, _: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        Ok(0)
    }
    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        out.resize(frames * 2, 0.0);
        Ok(frames)
    }
    fn reset(&mut self) {}
}

impl AdapterFactory for Silence {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.opus-decode")
    }
    fn display_name(&self) -> &str {
        "Test Opus decoder"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new())
    }
}

impl AudioDecoderFactory for Silence {
    fn create(&self, _: &AudioDecoderConfig) -> Result<Box<dyn AudioDecoder>, CreateError> {
        Ok(Box::new(Silence))
    }
}

/// The studio: which sources exist and their control handles.
#[derive(Default)]
struct Studio {
    exists: BTreeSet<SourceId>,
    controls: Vec<(SourceId, Arc<GuestControl>)>,
}

impl Studio {
    fn with_instance(&mut self, source: SourceId) {
        let mut decoding = GuestDecoding::default();
        decoding.add_video(Arc::new(NoVideo));
        decoding.set_audio(Arc::new(Silence));
        let settings = GuestSettings {
            name: None,
            jitter: Some(Duration::from_millis(150)),
            check_phrase: true,
            local_only: false,
        };
        let g = guest_source(
            99,
            Arc::new(TestClock::new()),
            AudioGraphConfig::default(),
            decoding,
            settings,
        );
        self.exists.insert(source);
        self.controls.push((source, g.control));
    }
}

impl SourceStudio for Studio {
    fn control(&self, source: SourceId) -> Option<Arc<GuestControl>> {
        self.controls
            .iter()
            .find(|(s, _)| *s == source)
            .map(|(_, c)| Arc::clone(c))
    }
    fn exists(&self, source: SourceId) -> bool {
        self.exists.contains(&source)
    }
}

fn rig() -> (GuestSources, Shared) {
    let script = Shared::default();
    let peers: Arc<dyn PeerFactory> = Arc::new(FakeFactory(Arc::clone(&script)));
    (GuestSources::new(Some(peers)), script)
}

const REQ: PairRequest = PairRequest {
    check_phrase: true,
    local_only: true,
};

fn set(script: &Shared, state: PeerState) {
    script.lock().unwrap().state = Some(state);
}

#[test]
fn a_pairing_reaches_live_after_the_phrase_and_ends_with_the_guest() {
    let (mut sources, script) = rig();
    let mut studio = Studio::default();
    let s = SourceId::from_raw(4);
    studio.with_instance(s);
    let session = sources.answer("good", REQ).unwrap();
    assert!(
        script.lock().unwrap().accepted[0]
            .side
            .stun_servers
            .is_empty(),
        "local only asks no STUN server"
    );
    assert_eq!(sources.adopt(s, session, 100), 100 + 180);
    assert_eq!(sources.status(s).state, SourceState::Gathering);
    assert!(sources.answer_code(s).is_err(), "no answer while gathering");

    set(&script, PeerState::Connecting);
    let (changed, next) = sources.drive(&studio, T0);
    assert!(changed && next.is_some());
    assert_eq!(sources.status(s).state, SourceState::WaitingForGuest);
    assert_eq!(sources.status(s).expires_at, Some(280));
    assert!(sources.answer_code(s).is_ok());

    set(&script, PeerState::Connected { confirmed: false });
    sources.drive(&studio, T0);
    assert_eq!(sources.status(s).state, SourceState::CheckPhrase);
    sources.confirm(s).unwrap();
    sources.drive(&studio, T0);
    assert_eq!(sources.status(s).state, SourceState::Live);
    assert!(
        sources.answer_code(s).is_err(),
        "the answer is gone once live"
    );

    // The guest leaves: the worker ends and the source goes back to Standby.
    script
        .lock()
        .unwrap()
        .receiver_ended
        .store(true, Ordering::Relaxed);
    let control = studio.control(s).unwrap();
    // Hang guard only: the worker sees the end within one turn.
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while control.running() && std::time::Instant::now() < until {
        std::thread::yield_now();
    }
    sources.drive(&studio, T0);
    let status = sources.status(s);
    assert_eq!(status.state, SourceState::Closed);
    assert_eq!(status.reason, Some("guest_disconnected"));
    assert!(script.lock().unwrap().closed >= 1, "the session is closed");
    assert_eq!(
        sources.drive(&studio, T0).1,
        None,
        "nothing left to look at"
    );
}

#[test]
fn a_bad_invite_and_a_full_cap_are_refused() {
    let (mut sources, script) = rig();
    assert!(matches!(
        sources.answer("bad", REQ),
        Err(ShareRefusal::Invalid {
            reason: Some("guest_expired"),
            ..
        })
    ));
    for n in 1..=MAX_GUEST_SOURCES as u32 {
        assert!(sources.check_room(None).is_ok());
        let session = sources.answer("good", REQ).unwrap();
        sources.adopt(SourceId::from_raw(n), session, 0);
    }
    assert!(matches!(
        sources.check_room(None),
        Err(ShareRefusal::Slot {
            reason: "guest_cap",
            ..
        })
    ));
    assert!(
        sources.check_room(Some(SourceId::from_raw(1))).is_ok(),
        "pairing a source again replaces its own pairing"
    );
    // A failed pairing frees its place.
    let studio = Studio {
        exists: (1..=4).map(SourceId::from_raw).collect(),
        ..Studio::default()
    };
    set(&script, PeerState::Failed(FailureReason::Expired));
    sources.drive(&studio, T0);
    assert_eq!(
        sources.status(SourceId::from_raw(1)).state,
        SourceState::Failed
    );
    assert!(sources.check_room(None).is_ok());
}

#[test]
fn a_removed_source_closes_its_pairing_and_an_unknown_one_is_unpaired() {
    let (mut sources, script) = rig();
    let s = SourceId::from_raw(7);
    let session = sources.answer("good", REQ).unwrap();
    sources.adopt(s, session, 0);
    let studio = Studio::default();
    sources.drive(&studio, T0);
    assert_eq!(script.lock().unwrap().closed, 1);
    assert_eq!(sources.status(s).state, SourceState::Unpaired, "forgotten");
    assert_eq!(
        sources.status(SourceId::from_raw(8)).state,
        SourceState::Unpaired
    );
}

#[test]
fn a_pairing_counts_until_it_ends() {
    let (mut sources, script) = rig();
    let mut studio = Studio::default();
    let s = SourceId::from_raw(4);
    studio.with_instance(s);
    assert!(!sources.any_pairing());
    let session = sources.answer("good", REQ).unwrap();
    sources.adopt(s, session, 100);
    assert!(sources.any_pairing(), "gathering holds a session");
    set(&script, PeerState::Closed);
    sources.drive(&studio, T0);
    assert!(!sources.any_pairing(), "a closed pairing holds nothing");
}
