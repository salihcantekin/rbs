//! The guest share state machine against a fake pairing adapter and fake slots.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::{Arc, Mutex};

use rbs_peer::{
    AcceptSettings, CheckPhrase, CodeError, CodeKind, Envelope, FailureReason, InviteSettings,
    InviteState, MediaHandle, PairingCode, PeerError, PeerEvent, PeerFactory, PeerRole,
    PeerSession, PeerState, PendingInvite, SessionId, ShareNumber, TransportKind,
};

use rbs_core::time::Timestamp;

use super::guest_return::{PictureInfo, PictureLimit};
use super::guest_share::*;
use rbs_core::timing::FrameRate;

const T0: Timestamp = Timestamp::ZERO;

/// What the fake adapter's invite and session show; the test moves it along.
#[derive(Default)]
struct Script {
    invite: Option<InviteState>,
    session: Option<PeerState>,
    events: Vec<PeerEvent>,
    confirmed: bool,
    closed: u32,
    settings: Option<InviteSettings>,
    fail_invite: bool,
    /// Same network: the number shown, and whether a host's check succeeded.
    number: Option<u32>,
    local_paired: bool,
    local: bool,
}

type Shared = Arc<Mutex<Script>>;

fn id() -> SessionId {
    SessionId::new([7; 16]).unwrap()
}

struct FakeFactory(Shared);

impl PeerFactory for FakeFactory {
    fn type_id(&self) -> &'static str {
        "test.peer"
    }
    fn transport(&self) -> TransportKind {
        TransportKind::WebRtc
    }
    fn create_invite(
        &self,
        settings: &InviteSettings,
    ) -> Result<Box<dyn PendingInvite>, PeerError> {
        let mut s = self.0.lock().unwrap();
        if s.fail_invite {
            return Err(PeerError::Io("no socket".into()));
        }
        s.invite = Some(InviteState::Gathering);
        s.settings = Some(settings.clone());
        let code = Envelope::new(
            CodeKind::Invite,
            TransportKind::WebRtc,
            id(),
            1_000,
            vec![1],
        )
        .encode()
        .unwrap();
        Ok(Box::new(FakeInvite(Arc::clone(&self.0), code)))
    }
    fn accept_invite(
        &self,
        _: &str,
        _: &AcceptSettings,
    ) -> Result<Box<dyn PeerSession>, PeerError> {
        Err(PeerError::AlreadyUsed)
    }
    fn create_local_share(
        &self,
        settings: &InviteSettings,
    ) -> Result<Box<dyn PendingInvite>, PeerError> {
        let invite = self.create_invite(settings)?;
        self.0.lock().unwrap().local = true;
        Ok(invite)
    }
}

struct FakeInvite(Shared, PairingCode);

impl PendingInvite for FakeInvite {
    fn session_id(&self) -> SessionId {
        id()
    }
    fn state(&self) -> InviteState {
        self.0.lock().unwrap().invite.unwrap()
    }
    fn code(&self) -> Option<&PairingCode> {
        (self.state() != InviteState::Gathering).then_some(&self.1)
    }
    fn expires_at_unix(&self) -> u64 {
        1_000
    }
    fn accept_answer(&mut self, answer: &str) -> Result<Box<dyn PeerSession>, PeerError> {
        if answer != "good" {
            return Err(PeerError::Code(CodeError::WrongSession));
        }
        let mut s = self.0.lock().unwrap();
        s.invite = Some(InviteState::Used);
        s.session = Some(PeerState::Connecting);
        Ok(Box::new(FakeSession(Arc::clone(&self.0))))
    }
    fn share_number(&self) -> Option<ShareNumber> {
        self.0.lock().unwrap().number.and_then(ShareNumber::new)
    }
    fn take_session(&mut self) -> Option<Box<dyn PeerSession>> {
        let mut s = self.0.lock().unwrap();
        if !std::mem::take(&mut s.local_paired) {
            return None;
        }
        s.invite = Some(InviteState::Used);
        Some(Box::new(FakeSession(Arc::clone(&self.0))))
    }
    fn close(&mut self) {
        self.0.lock().unwrap().closed += 1;
    }
}

struct FakeSession(Shared);

impl PeerSession for FakeSession {
    fn session_id(&self) -> SessionId {
        id()
    }
    fn role(&self) -> PeerRole {
        PeerRole::Offerer
    }
    fn state(&self) -> PeerState {
        self.0.lock().unwrap().session.unwrap()
    }
    fn answer_code(&self) -> Option<&PairingCode> {
        None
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
        if !matches!(s.session, Some(PeerState::Connected { .. })) {
            return Err(PeerError::NotConnected);
        }
        s.confirmed = true;
        s.session = Some(PeerState::Connected { confirmed: true });
        s.events.push(PeerEvent::Confirmed);
        Ok(())
    }
    fn media(&self) -> MediaHandle {
        MediaHandle::new(Arc::new(()))
    }
    fn close(&mut self) {
        self.0.lock().unwrap().closed += 1;
    }
}

/// Slots and outputs, counted.
#[derive(Default)]
struct Slots {
    free: u32,
    reserved: Vec<u64>,
    next: u64,
    started: Vec<(String, u64)>,
    stopped: Vec<u64>,
    fail_start: bool,
    busy_start: u32,
    failed_output: bool,
    guest_drawn: bool,
    /// No vertical canvas exists.
    no_vertical: bool,
    /// The canvases the calls named, in order.
    canvases: Vec<ShareCanvas>,
    /// The host sent no picture limit (ADR-0244 decision 4).
    no_limit: bool,
    /// The host's limit; `None` with `no_limit` off: 1080p at 60.
    limit: Option<PictureLimit>,
    /// The canvas rate; `None`: the share's picture is not fitted.
    canvas_rate: Option<FrameRate>,
    /// The pictures the outputs started with.
    started_videos: Vec<ShareVideo>,
    /// What the host was told.
    told: std::sync::Mutex<Vec<PictureInfo>>,
    /// Sent bytes the session reports.
    sent: Option<u64>,
}

impl ShareStudio for Slots {
    fn picture(
        &self,
        canvas: ShareCanvas,
        requested: Option<ShareVideo>,
    ) -> Result<ShareVideo, ShareRefusal> {
        if canvas == ShareCanvas::Vertical && self.no_vertical {
            return Err(ShareRefusal::NoCanvas);
        }
        // A 1080p canvas, as the host checks it.
        if let Some(text) =
            requested.and_then(|v| v.problem(rbs_core::media::Size::new(1920, 1080)))
        {
            return Err(ShareRefusal::Invalid {
                text: text.english(),
                reason: None,
            });
        }
        Ok(requested.unwrap_or_default())
    }
    fn reserve(&mut self, canvas: ShareCanvas) -> Result<u64, ShareRefusal> {
        self.canvases.push(canvas);
        if self.free == 0 {
            return Err(ShareRefusal::Slot {
                text: "no slot".into(),
                reason: "no_encoder_slot",
            });
        }
        self.free -= 1;
        self.next += 1;
        self.reserved.push(self.next);
        Ok(self.next)
    }
    fn release(&mut self, reservation: u64) {
        self.reserved.retain(|r| *r != reservation);
        self.free += 1;
    }
    fn start(
        &mut self,
        url: &str,
        reservation: u64,
        canvas: ShareCanvas,
        video: ShareVideo,
    ) -> Result<u64, StartError> {
        self.canvases.push(canvas);
        self.started_videos.push(video);
        if self.fail_start {
            return Err(StartError::Failed("no encoder".into()));
        }
        if self.busy_start > 0 {
            self.busy_start -= 1;
            return Err(StartError::Busy);
        }
        self.reserved.retain(|r| *r != reservation);
        self.started.push((url.to_owned(), reservation));
        Ok(100 + reservation)
    }
    fn stop(&mut self, output: u64) {
        self.stopped.push(output);
        self.free += 1;
    }
    fn failed(&self, _: u64) -> bool {
        self.failed_output
    }
    fn draws_guest(&self, _: ShareCanvas) -> bool {
        self.guest_drawn
    }
    fn rate(&self, _: ShareCanvas) -> Option<FrameRate> {
        self.canvas_rate
    }
    fn host_limit(&self, _: &MediaHandle) -> Option<PictureLimit> {
        if self.no_limit {
            return None;
        }
        Some(self.limit.unwrap_or(PictureLimit {
            width: 1920,
            height: 1080,
            fps: 60,
        }))
    }
    fn tell_picture(&self, _: &MediaHandle, info: PictureInfo) {
        self.told.lock().unwrap().push(info);
    }
    fn bytes_sent(&self, _: &MediaHandle) -> Option<u64> {
        self.sent
    }
}

fn phrase() -> CheckPhrase {
    CheckPhrase::from_digest(&[9; 32]).unwrap()
}

fn rig() -> (GuestShares, Shared, Slots) {
    let script = Shared::default();
    let shares = GuestShares::new(Some(Arc::new(FakeFactory(Arc::clone(&script)))));
    let slots = Slots {
        free: 4,
        ..Slots::default()
    };
    (shares, script, slots)
}

fn state(shares: &GuestShares) -> ShareState {
    shares.status()[0].state
}

/// Up to the check phrase.
fn connect(shares: &mut GuestShares, script: &Shared, slots: &mut Slots) -> u32 {
    let share = shares.share(slots, &ShareRequest::default()).unwrap();
    script.lock().unwrap().invite = Some(InviteState::Waiting);
    shares.drive(slots, T0);
    shares.accept_answer(share, "good").unwrap();
    {
        let mut s = script.lock().unwrap();
        s.session = Some(PeerState::Connected { confirmed: false });
        s.events.push(PeerEvent::Connected { phrase: phrase() });
    }
    shares.drive(slots, T0);
    share
}

#[test]
fn a_share_goes_live_only_after_this_side_confirms_and_stop_frees_everything() {
    let (mut shares, script, mut slots) = rig();
    let share = shares.share(&mut slots, &ShareRequest::default()).unwrap();
    assert_eq!(state(&shares), ShareState::Gathering);
    assert_eq!(slots.reserved.len(), 1, "the slot is held from Share on");
    assert_eq!(
        shares.reserved_videos(),
        [(ShareCanvas::Main, ShareVideo::default())],
        "a reserved share is a planned output for the estimate"
    );
    assert!(matches!(shares.code(share), Err(ShareRefusal::Conflict(_))));
    let stun = &script
        .lock()
        .unwrap()
        .settings
        .clone()
        .unwrap()
        .side
        .stun_servers;
    assert!(!stun.is_empty(), "the default STUN list");

    script.lock().unwrap().invite = Some(InviteState::Waiting);
    let (changed, next) = shares.drive(&mut slots, T0);
    assert!(changed);
    assert_eq!(
        next,
        Some(WAITING_POLL),
        "a waiting invite is looked at once a second"
    );
    assert_eq!(state(&shares), ShareState::WaitingForAnswer);
    let code = shares.code(share).unwrap();
    assert!(code.code.unwrap().starts_with("rbs-guest:1:"));
    assert_eq!(code.number, None);
    assert_eq!(code.expires_at, 1_000);
    assert_eq!(shares.status()[0].expires_at, Some(1_000));

    // A bad answer leaves the share waiting.
    assert!(matches!(
        shares.accept_answer(share, "bad"),
        Err(ShareRefusal::Invalid {
            reason: Some("guest_code_wrong_session"),
            ..
        })
    ));
    assert_eq!(state(&shares), ShareState::WaitingForAnswer);
    assert_eq!(
        shares.accept_answer(share, "good").unwrap(),
        ShareState::Connecting
    );
    {
        let mut s = script.lock().unwrap();
        s.session = Some(PeerState::Connected { confirmed: false });
        s.events.push(PeerEvent::Connected { phrase: phrase() });
    }
    shares.drive(&mut slots, T0);
    let status = &shares.status()[0];
    assert_eq!(status.state, ShareState::CheckPhrase);
    assert_eq!(
        status.phrase.as_deref(),
        Some(phrase().to_string().as_str())
    );
    assert!(slots.started.is_empty(), "no output before confirmation");

    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Live);
    assert_eq!(
        slots.started,
        [(format!("rbs-guest://{}", id()), 1)],
        "started on its reservation"
    );
    assert_eq!(shares.drive(&mut slots, T0).1, Some(LIVE_POLL));
    assert!(
        shares.reserved_videos().is_empty(),
        "a live share counts as a running output"
    );

    shares.stop(&mut slots, share).unwrap();
    assert_eq!(state(&shares), ShareState::Closed);
    assert_eq!(slots.stopped, [101]);
    assert_eq!(slots.free, 4, "every slot is back");
    assert_eq!(script.lock().unwrap().closed, 1);
    assert_eq!(
        shares.drive(&mut slots, T0).1,
        None,
        "nothing runs, no timer"
    );
}

#[test]
fn a_program_with_a_guest_is_refused_and_a_live_share_stops_when_one_is_drawn() {
    let (mut shares, script, mut slots) = rig();
    slots.guest_drawn = true;
    assert_eq!(
        shares.share(&mut slots, &ShareRequest::default()),
        Err(ShareRefusal::Reason(ShareReason::ReturnFeed))
    );
    assert_eq!(slots.free, 4);
    slots.guest_drawn = false;
    let share = connect(&mut shares, &script, &mut slots);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Live);
    slots.guest_drawn = true;
    shares.drive(&mut slots, T0);
    let status = &shares.status()[0];
    assert_eq!(status.state, ShareState::Failed);
    assert_eq!(
        status.reason.map(ShareReason::id),
        Some("guest_return_feed")
    );
    assert_eq!(slots.free, 4);
}

#[test]
fn failures_end_the_share_and_give_the_slots_back() {
    // The invite expires.
    let (mut shares, script, mut slots) = rig();
    shares.share(&mut slots, &ShareRequest::default()).unwrap();
    script.lock().unwrap().invite = Some(InviteState::Failed(FailureReason::Expired));
    shares.drive(&mut slots, T0);
    assert_eq!(
        shares.status()[0].reason.map(ShareReason::id),
        Some("guest_expired")
    );
    assert_eq!(slots.free, 4);

    // The output does not start.
    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    slots.fail_start = true;
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Failed);
    assert_eq!(slots.free, 4);

    // Consent is lost while live.
    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    script.lock().unwrap().session = Some(PeerState::Failed(FailureReason::Disconnected));
    shares.drive(&mut slots, T0);
    assert_eq!(
        shares.status()[0].reason.map(ShareReason::id),
        Some("guest_disconnected")
    );
    assert_eq!(slots.stopped.len(), 1);
    assert_eq!(slots.free, 4);
}

#[test]
fn limits_and_bounds_are_checked_before_anything_opens() {
    let (mut shares, _script, mut slots) = rig();
    let wide = ShareRequest {
        video: Some(ShareVideo {
            width: 2560,
            ..ShareVideo::default()
        }),
        ..ShareRequest::default()
    };
    assert!(matches!(
        shares.share(&mut slots, &wide),
        Err(ShareRefusal::Invalid { .. })
    ));
    shares.share(&mut slots, &ShareRequest::default()).unwrap();
    shares.share(&mut slots, &ShareRequest::default()).unwrap();
    assert!(matches!(
        shares.share(&mut slots, &ShareRequest::default()),
        Err(ShareRefusal::Conflict(_))
    ));
    assert_eq!(slots.free, 2);

    let mut none = Slots::default();
    let (mut fresh, _s, _) = rig();
    assert!(matches!(
        fresh.share(&mut none, &ShareRequest::default()),
        Err(ShareRefusal::Slot {
            reason: "no_encoder_slot",
            ..
        })
    ));
    assert_eq!(
        GuestShares::new(None).share(&mut none, &ShareRequest::default()),
        Err(ShareRefusal::Unavailable)
    );

    let local = ShareRequest {
        local_only: true,
        check_phrase: false,
        ..ShareRequest::default()
    };
    let (mut shares, script, mut slots) = rig();
    shares.share(&mut slots, &local).unwrap();
    let settings = script.lock().unwrap().settings.clone().unwrap();
    assert!(settings.side.stun_servers.is_empty());
    assert!(!settings.side.check_phrase);
}

#[test]
fn a_live_output_failing_or_the_peer_closing_ends_the_share() {
    // The output fails while live.
    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    slots.failed_output = true;
    shares.drive(&mut slots, T0);
    assert_eq!(
        shares.status()[0].reason.map(ShareReason::id),
        Some("guest_output_failed")
    );
    assert_eq!(slots.free, 4);

    // The peer closes after a failure event: the reason is kept.
    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    {
        let mut s = script.lock().unwrap();
        s.events.push(PeerEvent::Failed(FailureReason::Limits));
        s.session = Some(PeerState::Closed);
    }
    shares.drive(&mut slots, T0);
    let status = &shares.status()[0];
    assert_eq!(status.state, ShareState::Closed);
    assert_eq!(status.reason.map(ShareReason::id), Some("guest_limits"));
    assert_eq!(slots.free, 4);
}

#[test]
fn a_failed_invite_gives_the_slot_back_and_stop_all_ends_every_share() {
    let (mut shares, script, mut slots) = rig();
    script.lock().unwrap().fail_invite = true;
    assert!(matches!(
        shares.share(&mut slots, &ShareRequest::default()),
        Err(ShareRefusal::Failed(_))
    ));
    assert_eq!(slots.free, 4);
    assert!(shares.status().is_empty());

    script.lock().unwrap().fail_invite = false;
    let live = connect(&mut shares, &script, &mut slots);
    shares.confirm(live).unwrap();
    shares.drive(&mut slots, T0);
    shares.share(&mut slots, &ShareRequest::default()).unwrap();
    assert_eq!(slots.free, 2);
    shares.stop_all(&mut slots);
    assert!(
        shares
            .status()
            .iter()
            .all(|s| s.state == ShareState::Closed)
    );
    assert_eq!(slots.free, 4);
    assert_eq!(shares.drive(&mut slots, T0).1, None);
}

#[test]
fn an_unconfirmed_share_gives_its_slots_back_at_the_confirm_limit() {
    let (mut shares, script, mut slots) = rig();
    connect(&mut shares, &script, &mut slots);
    assert_eq!(state(&shares), ShareState::CheckPhrase);
    let almost = T0 + CONFIRM_LIMIT - std::time::Duration::from_millis(1);
    shares.drive(&mut slots, almost);
    assert_eq!(state(&shares), ShareState::CheckPhrase);
    shares.drive(&mut slots, T0 + CONFIRM_LIMIT);
    let status = &shares.status()[0];
    assert_eq!(status.state, ShareState::Failed);
    assert_eq!(status.reason.map(ShareReason::id), Some("guest_expired"));
    assert_eq!(slots.free, 4);
}

#[test]
fn a_busy_start_is_tried_again_and_fails_after_its_tries() {
    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    slots.busy_start = 2;
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::CheckPhrase);
    assert_eq!(slots.reserved.len(), 1, "the slot stays held");
    shares.drive(&mut slots, T0);
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Live);

    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    slots.busy_start = u32::MAX;
    shares.confirm(share).unwrap();
    for _ in 0..=START_TRIES {
        shares.drive(&mut slots, T0);
    }
    assert_eq!(
        shares.status()[0].reason.map(ShareReason::id),
        Some("guest_output_failed")
    );
    assert_eq!(slots.free, 4);
}

#[test]
fn a_same_network_share_shows_its_number_notices_a_new_one_and_goes_live_paired() {
    let (mut shares, script, mut slots) = rig();
    let request = ShareRequest {
        mode: ShareMode::SameNetwork,
        ..ShareRequest::default()
    };
    let share = shares.share(&mut slots, &request).unwrap();
    assert!(script.lock().unwrap().local, "a local share, not an invite");
    {
        let mut s = script.lock().unwrap();
        s.invite = Some(InviteState::Waiting);
        s.number = Some(48_291);
    }
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::WaitingForAnswer);
    assert_eq!(shares.status()[0].mode, ShareMode::SameNetwork);
    let code = shares.code(share).unwrap();
    assert_eq!(code.number.as_deref(), Some("048291"));
    assert_eq!(code.code, None, "no invite code in this mode");
    assert!(!format!("{code:?}").contains("048291"));

    // Three failed tries: the adapter shows a new number.
    script.lock().unwrap().invite = Some(InviteState::Pairing);
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Pairing);
    {
        let mut s = script.lock().unwrap();
        s.invite = Some(InviteState::Waiting);
        s.number = Some(777_001);
    }
    shares.drive(&mut slots, T0);
    assert_eq!(
        shares.status()[0].reason,
        Some(ShareReason::Pairing(FailureReason::NumberRetired))
    );
    assert_eq!(
        shares.code(share).unwrap().number.as_deref(),
        Some("777001")
    );

    // A host's check succeeds: the session is confirmed (no check in this mode).
    {
        let mut s = script.lock().unwrap();
        s.local_paired = true;
        s.session = Some(PeerState::Connected { confirmed: true });
    }
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Live);
    assert_eq!(shares.status()[0].reason, None);
    assert!(shares.code(share).is_err(), "past its number");
}

#[test]
fn a_share_counts_as_running_from_share_until_it_ends() {
    let (mut shares, script, mut slots) = rig();
    assert!(!shares.any_running(), "no share");
    let share = connect(&mut shares, &script, &mut slots);
    assert!(shares.any_running(), "a share waiting for its check");
    shares.stop(&mut slots, share).unwrap();
    assert!(!shares.any_running(), "a stopped share holds nothing");

    let _ = shares.share(&mut slots, &ShareRequest::default()).unwrap();
    assert!(shares.any_running(), "gathering counts");
    script.lock().unwrap().invite = Some(InviteState::Failed(FailureReason::Expired));
    shares.drive(&mut slots, T0);
    assert!(!shares.any_running(), "a failed share holds nothing");
}

#[test]
fn a_vertical_share_uses_its_canvas_throughout_and_blocks_only_that_canvas() {
    let (mut shares, script, mut slots) = rig();
    let request = ShareRequest {
        canvas: ShareCanvas::Vertical,
        ..ShareRequest::default()
    };
    let share = shares.share(&mut slots, &request).unwrap();
    assert!(shares.any_running_on(ShareCanvas::Vertical));
    assert!(!shares.any_running_on(ShareCanvas::Main));
    assert_eq!(shares.status()[0].canvas, ShareCanvas::Vertical);
    assert_eq!(
        shares.reserved_videos(),
        [(ShareCanvas::Vertical, ShareVideo::default())]
    );
    script.lock().unwrap().invite = Some(InviteState::Waiting);
    shares.drive(&mut slots, T0);
    shares.accept_answer(share, "good").unwrap();
    {
        let mut s = script.lock().unwrap();
        s.session = Some(PeerState::Connected { confirmed: false });
        s.events.push(PeerEvent::Connected { phrase: phrase() });
    }
    shares.drive(&mut slots, T0);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(state(&shares), ShareState::Live);
    assert_eq!(
        slots.canvases,
        [ShareCanvas::Vertical, ShareCanvas::Vertical]
    );
    shares.stop(&mut slots, share).unwrap();
    assert!(!shares.any_running_on(ShareCanvas::Vertical));
}

#[test]
fn a_vertical_share_without_a_vertical_canvas_is_refused_before_any_slot() {
    let (mut shares, _script, mut slots) = rig();
    slots.no_vertical = true;
    let request = ShareRequest {
        canvas: ShareCanvas::Vertical,
        ..ShareRequest::default()
    };
    assert_eq!(
        shares.share(&mut slots, &request),
        Err(ShareRefusal::NoCanvas)
    );
    assert!(slots.reserved.is_empty());
}

#[test]
fn the_default_picture_fits_the_canvas_in_4k_either_way() {
    let all = |_: u32, _: u32| true;
    let video = |w, h, fps| default_video(rbs_core::media::Size::new(w, h), fps, &all).unwrap();
    let fps30 = rbs_core::timing::FrameRate::FPS_30;
    let fps60 = rbs_core::timing::FrameRate::FPS_60;
    let v = video(1920, 1080, fps30);
    assert_eq!((v.width, v.height, v.bitrate_bps), (1920, 1080, 5_000_000));
    let v = video(1280, 720, fps30);
    assert_eq!((v.width, v.height, v.bitrate_bps), (1280, 720, 2_500_000));
    let v = video(3840, 2160, fps30);
    assert_eq!((v.width, v.height, v.bitrate_bps), (3840, 2160, 16_000_000));
    let v = video(3840, 2160, fps60);
    assert_eq!(v.bitrate_bps, 24_000_000, "times 1.5 above 30 fps");
    let v = video(1920, 1080, rbs_core::timing::FrameRate::FPS_29_97);
    assert_eq!(v.bitrate_bps, 5_000_000, "29.97 counts as 30");
    // Portrait and larger than 4K: the long side to 3840, the short to 2160.
    let v = video(1080, 1920, fps30);
    assert_eq!((v.width, v.height), (1080, 1920));
    let v = video(4320, 7680, fps30);
    assert_eq!((v.width, v.height), (2160, 3840));
    let v = video(7680, 4320, fps30);
    assert_eq!((v.width, v.height), (3840, 2160));
    // Square: the short side limit, 2160.
    let v = video(4000, 4000, fps30);
    assert_eq!((v.width, v.height), (2160, 2160));
    // Odd sizes round down to even.
    let v = video(1921, 1081, fps30);
    assert_eq!((v.width, v.height), (1920, 1080));
    // An encoder that takes at most 1920 x 1080 steps a 4K canvas down.
    let hd = |w: u32, h: u32| w <= 1920 && h <= 1080;
    let v = default_video(rbs_core::media::Size::new(3840, 2160), fps30, &hd).unwrap();
    assert_eq!((v.width, v.height, v.bitrate_bps), (1920, 1080, 5_000_000));
    let none = |_: u32, _: u32| false;
    assert!(default_video(rbs_core::media::Size::new(1920, 1080), fps30, &none).is_none());
}

#[test]
fn explicit_pictures_are_checked_either_way_and_against_the_canvas() {
    let uhd = rbs_core::media::Size::new(3840, 2160);
    let tall = rbs_core::media::Size::new(2160, 3840);
    let v = |width, height, bitrate_bps| ShareVideo {
        width,
        height,
        bitrate_bps,
        step: 1,
    };
    assert!(v(3840, 2160, 25_000_000).problem(uhd).is_none());
    assert!(v(2160, 3840, 25_000_000).problem(tall).is_none());
    assert!(v(1080, 1920, 5_000_000).problem(tall).is_none());
    assert!(
        v(3840, 2160, 25_000_001).problem(uhd).is_some(),
        "bitrate cap"
    );
    assert!(v(3842, 2160, 5_000_000).problem(uhd).is_some(), "long side");
    assert!(v(1281, 720, 5_000_000).problem(uhd).is_some(), "odd");
    assert!(
        v(2160, 3840, 5_000_000).problem(uhd).is_some(),
        "larger than the canvas"
    );
    assert!(v(318, 180, 5_000_000).problem(uhd).is_some(), "too small");
}

#[test]
fn faster_canvases_send_every_nth_frame() {
    use rbs_core::timing::FrameRate;
    assert_eq!(rate_divisor(FrameRate::FPS_60), 1);
    assert_eq!(rate_divisor(FrameRate::FPS_59_94), 1);
    assert_eq!(rate_divisor(FrameRate::FPS_30), 1);
    assert_eq!(rate_divisor(FrameRate::new(120, 1).unwrap()), 2);
    assert_eq!(rate_divisor(FrameRate::new(144, 1).unwrap()), 3);
    assert_eq!(rate_divisor(FrameRate::new(120_000, 1_001).unwrap()), 2);
    assert_eq!(rate_divisor(FrameRate::new(1000, 1).unwrap()), 17);
}

/// ADR-0244 decision 4: a confirmed share waits for the host's limit, at most
/// [`LIMIT_WAIT`] after the check's result, then starts without it.
#[test]
fn a_confirmed_share_waits_for_the_hosts_limit_at_most_two_seconds() {
    let (mut shares, script, mut slots) = rig();
    slots.no_limit = true;
    let share = connect(&mut shares, &script, &mut slots);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(
        state(&shares),
        ShareState::Connecting,
        "waits for the limit"
    );
    assert!(slots.started.is_empty());
    shares.drive(
        &mut slots,
        T0 + LIMIT_WAIT - std::time::Duration::from_millis(1),
    );
    assert!(slots.started.is_empty(), "still inside the wait");
    shares.drive(&mut slots, T0 + LIMIT_WAIT);
    assert_eq!(state(&shares), ShareState::Live, "starts without a limit");
    assert_eq!(shares.status()[0].host_limit, None);
    // A limit that comes now is not applied.
    slots.no_limit = false;
    shares.drive(&mut slots, T0 + LIMIT_WAIT);
    assert_eq!(slots.started_videos, [ShareVideo::default()]);
    assert_eq!(shares.status()[0].host_limit, None);
}

/// ADR-0244 decisions 3 and 6: the limit shrinks the encoded picture and rate, the
/// host is told once what is sent, and the status shows the encoded values.
#[test]
fn the_hosts_limit_shrinks_the_share_and_the_host_is_told_what_is_sent() {
    let (mut shares, script, mut slots) = rig();
    slots.canvas_rate = Some(FrameRate::FPS_60);
    slots.limit = Some(PictureLimit {
        width: 1280,
        height: 720,
        fps: 30,
    });
    let request = ShareRequest::default();
    let share = shares.share(&mut slots, &request).unwrap();
    script.lock().unwrap().invite = Some(InviteState::Waiting);
    shares.drive(&mut slots, T0);
    shares.accept_answer(share, "good").unwrap();
    script.lock().unwrap().session = Some(PeerState::Connected { confirmed: false });
    shares.drive(&mut slots, T0);
    shares.confirm(share).unwrap();
    shares.drive(&mut slots, T0);
    assert_eq!(
        state(&shares),
        ShareState::Live,
        "the limit is there: no wait"
    );
    let sent = slots.started_videos[0];
    assert_eq!((sent.width, sent.height, sent.step), (1280, 720, 2));
    let status = &shares.status()[0];
    assert_eq!(status.video, sent);
    assert_eq!(status.fps, FrameRate::new(30, 1));
    assert_eq!(status.host_limit, slots.limit);
    let told = slots.told.lock().unwrap().clone();
    assert_eq!(
        told,
        [PictureInfo {
            width: 1280,
            height: 720,
            fps_num: 30,
            fps_den: 1,
            kbps: 2_500,
        }],
        "told once"
    );
}

/// ADR-0244 decision 8: the send rate comes from the session's byte counter over the
/// live looks.
#[test]
fn a_live_share_reports_its_send_rate_from_the_byte_counter() {
    let (mut shares, script, mut slots) = rig();
    let share = connect(&mut shares, &script, &mut slots);
    shares.confirm(share).unwrap();
    slots.sent = Some(0);
    shares.drive(&mut slots, T0);
    assert_eq!(shares.status()[0].send_kbps, None, "one sample is no rate");
    slots.sent = Some(250_000);
    shares.drive(&mut slots, T0 + std::time::Duration::from_secs(1));
    assert_eq!(shares.status()[0].send_kbps, Some(2_000));
}

#[test]
fn send_at_most_takes_only_the_listed_short_sides() {
    let (mut shares, _script, mut slots) = rig();
    let bad = ShareRequest {
        max_short_side: Some(800),
        ..ShareRequest::default()
    };
    assert!(matches!(
        shares.share(&mut slots, &bad),
        Err(ShareRefusal::Invalid { .. })
    ));
    assert!(slots.reserved.is_empty());
    let good = ShareRequest {
        max_short_side: Some(540),
        ..ShareRequest::default()
    };
    assert!(shares.share(&mut slots, &good).is_ok());
}

/// ADR-0244 decision 2: the box holds every canvas; the rate is rounded up, at most 60.
#[test]
fn the_hosts_limit_is_the_box_of_its_canvases() {
    use super::guest_return::picture_limit_of;
    let r = |n, d| rbs_core::timing::Rational::new(n, d).unwrap();
    let limit =
        picture_limit_of([(1920, 1080, r(30_000, 1_001)), (1080, 1920, r(30, 1))].into_iter());
    assert_eq!(
        limit,
        Some(PictureLimit {
            width: 1920,
            height: 1920,
            fps: 30
        })
    );
    let fast = picture_limit_of([(1280, 720, r(120, 1))].into_iter()).unwrap();
    assert_eq!(fast.fps, 60);
    assert_eq!(picture_limit_of(std::iter::empty()), None);
}
