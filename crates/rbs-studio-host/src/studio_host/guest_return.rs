//! The return feed's sound on the host (ADR-0206 decisions 1 to 6, ADR-0208 rules 4
//! and 4b): per guest pairing one mixer return tap (the guest's own sources left
//! out by an exclusion mask), one Opus audio-only output reading it, and the
//! gates that decide whether the sound may be sent.
//!
//! Nothing exists while no return is on (P13): no tap, output or encoder.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rbs_core::media::CodecId;
use rbs_graph::node::NodeTypeId;
pub use rbs_peer::{MediaHandle, PeerReceiver, SessionId};
use rbs_record::{
    AudioSettings, OutputId, OutputSettings, OwnChain, RecordError, ReturnSound, ReturnTap,
    return_bus_name,
};
use rbs_scene::model::SourceId;
use rbs_sources::types;

use super::Host;
use super::guest_share::ShareRefusal;

/// The most returns at once: one tap per pairing (ADR-0208 rule 2).
pub const MAX_RETURNS: usize = rbs_audio::MAX_RETURN_TAPS;
/// A return's sound: Opus at 64 kbit/s per guest (ADR-0206 decision 6).
const RETURN_AUDIO_BPS: u64 = 64_000;
/// The return picture (ADR-0206 decision 7, ADR-0233 decision 1): at most 960x540,
/// CBR 1.2 Mbit/s, since it is on by default for every guest. Every return with a
/// picture asks for the same settings, so they share one encoder (ADR-0047): one
/// encode for all guests (ADR-0208 rule 5).
const RETURN_PICTURE_BPS: u64 = 1_200_000;
const RETURN_PICTURE_LONG: u32 = 960;
const RETURN_PICTURE_SHORT: u32 = 540;

/// The return picture's size for a canvas of `w` x `h`: scaled down, aspect kept,
/// until the long side is at most 960 and the short side at most 540, even numbers.
pub(super) fn return_picture_size(w: u32, h: u32) -> (u32, u32) {
    let (long, short) = (w.max(h).max(2), w.min(h).max(2));
    let scale = (f64::from(RETURN_PICTURE_LONG) / f64::from(long))
        .min(f64::from(RETURN_PICTURE_SHORT) / f64::from(short))
        .min(1.0);
    let even = |v: u32| ((f64::from(v) * scale) as u32 / 2 * 2).max(2);
    (even(w), even(h))
}

/// The filter types the studio rests (ADR-0207 decision 2): the echo cancellation
/// filter while it has nothing to do. Its filters stay saved on the microphones (owner,
/// 2026-12-01) but get no node, so no canceller runs on silence between calls.
pub(super) fn resting_filter_types(echo_wanted: bool) -> BTreeSet<NodeTypeId> {
    if echo_wanted {
        return BTreeSet::new();
    }
    BTreeSet::from([NodeTypeId::new(rbs_audio_filters::echo::ECHO_CANCEL)])
}

/// What the guest's RBS said it can do with a return (the check channel message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReturnPeer {
    /// The guest is on headphones.
    pub headphones: bool,
    /// The guest's RBS cancels the return's echo from its microphone (ADR-0207).
    pub echo_cancel: bool,
    /// The guest's RBS keeps the return out of its own capture.
    pub exclude_capture: bool,
}

/// Whether the host records or streams, as it tells its guests (ADR-0208 rule 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOnAir {
    /// Neither.
    None,
    /// The host records.
    Recording,
    /// The host streams (it may record too).
    Live,
}

/// The host's picture limit as the guest hears it (ADR-0244 decision 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureLimit {
    /// Width of the box that holds every canvas of the host.
    pub width: u32,
    /// Height of that box.
    pub height: u32,
    /// The highest canvas rate, whole frames per second.
    pub fps: u32,
}

/// What a guest sends, as it tells the host once (ADR-0244 decision 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureInfo {
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Frame rate after the divisor, as a fraction.
    pub fps_num: u32,
    /// Its denominator.
    pub fps_den: u32,
    /// Start bitrate, kbit/s.
    pub kbps: u32,
}

/// The adapter's return switches, as the composition root gives them to the host
/// (rule 3: the host never names an adapter).
pub trait ReturnLink: Send + Sync + std::fmt::Debug {
    /// Makes the pairing's return media openable by [`ReturnLink::url`]. False when
    /// the media is not this adapter's.
    fn register(&self, id: SessionId, media: &MediaHandle) -> bool;
    /// The output URL of the pairing `id`'s return.
    fn url(&self, id: SessionId) -> String;
    /// What the guest said, `None` before that or from an older RBS.
    fn peer(&self, media: &MediaHandle) -> Option<ReturnPeer>;
    /// The pairing's check was done, or the number's PAKE authenticated it.
    fn authenticated(&self, media: &MediaHandle) -> bool;
    /// Turns the return media on or off.
    fn set_enabled(&self, media: &MediaHandle, on: bool);
    /// The guest side: the receiver of the return of the sharing session `media`, once.
    fn receiver(&self, media: &MediaHandle) -> Option<Box<dyn PeerReceiver>>;
    /// The guest side: tells the host what this side can do with a return.
    fn set_caps(&self, media: &MediaHandle, caps: ReturnPeer);
    /// The host side: tells the guest of the pairing `media` whether this RBS records
    /// or streams (ADR-0208 rule 9). Cheap when unchanged: called on every look.
    fn set_on_air(&self, media: &MediaHandle, on_air: HostOnAir);
    /// The guest side: what the host of the sharing session `media` said, `None`
    /// before that or from an older host.
    fn host_on_air(&self, media: &MediaHandle) -> Option<HostOnAir>;
    /// The host side: the picture limit told to the guest of `media` once its check
    /// exchange has a result (ADR-0244 decision 2).
    fn set_picture_limit(&self, _media: &MediaHandle, _limit: PictureLimit) {}
    /// The guest side: the host's limit, `None` before it came or from an older host.
    fn picture_limit(&self, _media: &MediaHandle) -> Option<PictureLimit> {
        None
    }
    /// The guest side: what this share sends, told to the host once (decision 6).
    fn set_picture_info(&self, _media: &MediaHandle, _info: PictureInfo) {}
    /// The host side: what the guest said it sends, `None` before that.
    fn peer_picture(&self, _media: &MediaHandle) -> Option<PictureInfo> {
        None
    }
    /// The guest side: media payload bytes the sharing session sent so far (the send
    /// rate, decision 8), `None` when unknown.
    fn bytes_sent(&self, _media: &MediaHandle) -> Option<u64> {
        None
    }
}

/// What the host sends back (`guest.return.set` `sound`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReturnRequest {
    /// The host's microphones (every audio input source). The default.
    HostMic,
    /// These sources.
    Sources(Vec<SourceId>),
    /// The whole mix: every source on `main`, the other guests included, minus this
    /// pairing's own.
    WholeMix,
}

/// Why a return was refused; `id` is the API's `data.reason`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReturnRefusal {
    /// The source has no live pairing.
    NotLive,
    /// The guest's RBS never sent the capability message.
    Unsupported,
    /// The pairing's check was skipped.
    CheckSkipped,
    /// The guest is not on headphones and no echo canceller runs yet (ADR-0206
    /// decision 8).
    NoHeadphones,
    /// Four returns run already.
    TooMany,
    /// A chosen source does not exist.
    NoSuchSource,
    /// The output could not start.
    Slot(String),
    /// The adapter is not there (the feature or the link is off).
    Unavailable,
}

impl ReturnRefusal {
    /// The `data.reason` id.
    pub fn id(&self) -> &'static str {
        match self {
            Self::NotLive => "guest_not_live",
            Self::Unsupported => "guest_return_unsupported",
            Self::CheckSkipped => "check_skipped",
            Self::NoHeadphones => "guest_no_headphones",
            Self::TooMany => "too_many_returns",
            Self::NoSuchSource => "no_such_source",
            Self::Slot(_) => "no_encoder_slot",
            Self::Unavailable => "unavailable",
        }
    }
}

/// The fastest frame rate a picture limit names (ADR-0244 decision 2).
const LIMIT_MAX_FPS: u32 = 60;

/// The box of `canvases` (width, height, rate) and their highest rate rounded up to
/// whole frames per second, at most [`LIMIT_MAX_FPS`]; `None` without a canvas.
pub(super) fn picture_limit_of(
    canvases: impl Iterator<Item = (u32, u32, rbs_core::timing::Rational)>,
) -> Option<PictureLimit> {
    canvases
        .map(|(w, h, rate)| {
            let fps = u64::from(rate.num()).div_ceil(u64::from(rate.den().max(1)));
            (w, h, u32::try_from(fps).unwrap_or(u32::MAX))
        })
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1), a.2.max(b.2)))
        .map(|(width, height, fps)| PictureLimit {
            width,
            height,
            fps: fps.clamp(1, LIMIT_MAX_FPS),
        })
}

/// The lowest tap number not in `used`, `None` when all [`MAX_RETURNS`] are.
fn lowest_free(used: impl Iterator<Item = usize> + Clone) -> Option<usize> {
    (0..MAX_RETURNS).find(|t| !used.clone().any(|u| u == *t))
}

/// A running return.
pub(super) struct ActiveReturn {
    tap: usize,
    output: OutputId,
    media: MediaHandle,
    request: ReturnRequest,
    /// The program picture is sent with the sound (ADR-0206 decision 7).
    picture: bool,
}

/// What this RBS, as a guest, tells the host and plays of its return
/// (`guest.host_feed.set`, ADR-0206 decisions 3 and 9).
pub(super) struct HostFeed {
    /// The guest is on headphones.
    pub(super) headphones: Option<bool>,
    /// The playback device; `None`: the system default.
    pub(super) device: Option<String>,
    /// The playout target.
    pub(super) playout: std::time::Duration,
    /// The playback of each live share, by share number.
    playing: BTreeMap<u32, super::guest_return_play::Playback>,
    /// Shares whose playback did not start: not tried again.
    failed: std::collections::BTreeSet<u32>,
    /// The Host view window (ADR-0206 decision 9).
    pub(super) view: super::guest_return_view::HostView,
    /// Whether the studio was last told to run echo cancellation
    /// ([`Host::sync_echo_rest`]).
    echo_applied: bool,
}

#[cfg(test)]
impl HostFeed {
    /// Host tests: a return of share `id` plays here (or stops, with `false`).
    pub(super) fn set_playing_for_test(&mut self, id: u32, on: bool) {
        if on {
            self.playing
                .insert(id, super::guest_return_play::Playback::idle_for_test());
        } else {
            self.playing.remove(&id);
        }
    }
}

impl HostFeed {
    /// Whether echo cancellation has anything to do (ADR-0207 decision 2): a return
    /// plays here and nobody said it plays on headphones. No return, no echo.
    pub(super) fn echo_wanted(&self) -> bool {
        !self.playing.is_empty() && self.headphones != Some(true)
    }

    /// The first share whose return plays, and where its picture frames go.
    pub(super) fn playing_pictures(
        &self,
    ) -> Option<(u32, Arc<super::guest_return_tee::PictureTee>)> {
        self.playing
            .iter()
            .next()
            .map(|(id, p)| (*id, Arc::clone(p.pictures())))
    }
}

impl Default for HostFeed {
    fn default() -> Self {
        Self {
            headphones: None,
            device: None,
            playout: super::guest_return_play::DEFAULT_PLAYOUT,
            playing: BTreeMap::new(),
            failed: std::collections::BTreeSet::new(),
            view: Default::default(),
            echo_applied: false,
        }
    }
}

impl HostFeed {
    /// What this RBS tells the host: on headphones, or (said explicitly: not on
    /// headphones) cancelling echo with the filter the host added to its microphones.
    fn caps(&self) -> ReturnPeer {
        ReturnPeer {
            headphones: self.headphones == Some(true),
            echo_cancel: self.headphones == Some(false),
            exclude_capture: false,
        }
    }
}

/// The host's running returns, by the guest source of the pairing they serve.
#[derive(Default)]
pub(super) struct Returns {
    pub(super) link: Option<Arc<dyn ReturnLink>>,
    active: BTreeMap<SourceId, ActiveReturn>,
    /// Guests whose return the host turned off: the default does not turn it on again.
    opted_out: std::collections::BTreeSet<SourceId>,
    /// What the host chose for each guest (other than off), kept until the studio
    /// restarts: a reconnect through Pair again gets it back (ADR-0206 decision 10).
    chosen: BTreeMap<SourceId, (ReturnRequest, bool)>,
    /// Counts the looks at the live guests, so the default is tried every few.
    look: u32,
}

/// The host's microphone sound goes to a live guest by default (owner, 2026-12-02);
/// it is tried on every this-many looks until the guest can receive it. 20 took about
/// 6 s on the SC-PC (device test 2026-12-09); a refusal before the guest is ready is a
/// few lookups, so it is tried more often.
const AUTO_EVERY: u32 = 4;

impl Returns {
    pub(super) fn new(link: Option<Arc<dyn ReturnLink>>) -> Self {
        Self {
            link,
            active: BTreeMap::new(),
            opted_out: std::collections::BTreeSet::new(),
            chosen: BTreeMap::new(),
            look: 0,
        }
    }

    /// The lowest tap no return uses.
    fn free_tap(&self) -> Option<usize> {
        lowest_free(self.active.values().map(|r| r.tap))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}

impl Host {
    /// Turns the return sound of `source`'s pairing on with `request`, or changes it.
    pub(super) fn guest_return_set(
        &mut self,
        source: SourceId,
        request: ReturnRequest,
        picture: bool,
    ) -> Result<(), ReturnRefusal> {
        let link = self
            .guests
            .returns
            .link
            .clone()
            .filter(|_| self.guests.enabled)
            .ok_or(ReturnRefusal::Unavailable)?;
        let (id, media) = self
            .guests
            .sources
            .live_session(source)
            .ok_or(ReturnRefusal::NotLive)?;
        if !link.register(id, &media) {
            return Err(ReturnRefusal::Unavailable);
        }
        let peer = link.peer(&media).ok_or(ReturnRefusal::Unsupported)?;
        if !link.authenticated(&media) {
            return Err(ReturnRefusal::CheckSkipped);
        }
        // Headphones, or echo cancellation on the guest's microphone (ADR-0207).
        if !peer.headphones && !peer.echo_cancel {
            return Err(ReturnRefusal::NoHeadphones);
        }
        let sound = match &request {
            ReturnRequest::HostMic => ReturnSound::Sources(
                self.collection
                    .sources()
                    .filter(|s| s.type_id.as_str() == types::AUDIO_INPUT_SOURCE)
                    .map(|s| s.id)
                    .collect(),
            ),
            ReturnRequest::Sources(ids) => {
                if ids.iter().any(|i| self.collection.source(*i).is_none()) {
                    return Err(ReturnRefusal::NoSuchSource);
                }
                ReturnSound::Sources(ids.iter().copied().collect())
            }
            ReturnRequest::WholeMix => ReturnSound::WholeMix,
        };
        let gain = match sound {
            ReturnSound::WholeMix => self
                .collection
                .canvas(self.canvas)
                .map_or(1.0, |c| c.master.gain()),
            ReturnSound::Sources(_) => 1.0,
        };
        let tap_value = ReturnTap {
            sound,
            excluded: [source].into(),
            gain,
        };
        // Already on: only what is sent changes; the output keeps running. A picture
        // turned on or off needs another output: the return starts again.
        if let Some(active) = self.guests.returns.active.get_mut(&source) {
            if active.picture == picture {
                active.request = request;
                let tap = active.tap;
                self.studio.set_return_tap(tap, Some(tap_value));
                return Ok(());
            }
            self.end_return(source);
        }
        let tap = self
            .guests
            .returns
            .free_tap()
            .ok_or(ReturnRefusal::TooMany)?;
        self.studio.set_return_tap(tap, Some(tap_value));
        let mut out = OutputSettings::packets(link.url(id));
        out.video = None;
        if picture {
            let mut v = rbs_record::VideoSettings::default();
            v.codec = CodecId::H264;
            v.rate_control = rbs_codec::RateControl::Cbr {
                bitrate_bps: RETURN_PICTURE_BPS,
            };
            v.max_b_frames = 0;
            out.video = Some(v);
            out.size = self
                .collection
                .canvas(self.canvas)
                .map(|c| return_picture_size(c.size.width, c.size.height));
        }
        let mut audio = AudioSettings::default();
        audio.codec = CodecId::Opus;
        audio.bitrate_bps = RETURN_AUDIO_BPS;
        out.audio = Some(audio);
        out.canvas = Some(self.canvas);
        out.audio_bus = Some(return_bus_name(tap));
        // The Opus encoder may not be probed yet when nothing was recorded or streamed
        // in this run (found by the two-studio test, 2026-12-08).
        self.ensure_encoders();
        // The picture gets its own low-latency chain, so the guest's keyframe requests
        // and the congestion estimate reach its encoder (robustness audit 2026-12-11).
        // With no chain slot left for that (recording, stream and other returns run),
        // it shares a chain as before: one encoder for every guest's return, a fixed
        // bitrate and keyframes every 2 s.
        let mut own = out.clone();
        if picture {
            own.own_chain = Some(OwnChain::new(
                super::guest_share::FLOOR_BPS,
                RETURN_PICTURE_BPS,
            ));
        }
        let started = match self.studio.start_output(&self.adapters, &own) {
            Err(RecordError::NoEncoderSlot) if picture => {
                rbs_core::info!(
                    rbs_core::log::Area::Remote,
                    "guest return {source:?}: no chain slot of its own, shares one"
                );
                self.studio.start_output(&self.adapters, &out)
            }
            other => other,
        };
        let output = match started {
            Ok(output) => output,
            Err(e) => {
                self.studio.set_return_tap(tap, None);
                return Err(ReturnRefusal::Slot(match e {
                    RecordError::OutputFinishing => "the encoder is still finishing".to_owned(),
                    other => other.to_string(),
                }));
            }
        };
        link.set_enabled(&media, true);
        rbs_core::info!(
            rbs_core::log::Area::Remote,
            "guest return {source:?}: started, picture {}",
            if picture { "on" } else { "off" }
        );
        self.guests.returns.active.insert(
            source,
            ActiveReturn {
                tap,
                output,
                media,
                request,
                picture,
            },
        );
        Ok(())
    }

    /// Turns the return of `source`'s pairing off. Nothing when it is off.
    pub(super) fn guest_return_off(&mut self, source: SourceId) {
        self.guests.returns.opted_out.insert(source);
        self.end_return(source);
    }

    /// Ends `source`'s return without remembering a choice.
    pub(super) fn end_return(&mut self, source: SourceId) {
        let Some(active) = self.guests.returns.active.remove(&source) else {
            return;
        };
        if let Some(link) = &self.guests.returns.link {
            link.set_enabled(&active.media, false);
        }
        self.studio.stop_output(active.output);
        self.studio.set_return_tap(active.tap, None);
    }

    /// `guest.return.set` (protocol 1.127).
    pub(super) fn guest_return_api(
        &mut self,
        p: &rbs_api::request::GuestReturnSet,
    ) -> Result<(), ReturnRefusal> {
        use rbs_api::request::GuestReturnSound as S;
        let source = SourceId::from_raw(p.source);
        if self.collection.source(source).is_none() {
            return Err(ReturnRefusal::NoSuchSource);
        }
        let picture = match p.picture {
            Some(pic) => !pic.is_off(),
            None => self
                .guests
                .returns
                .active
                .get(&source)
                .map(|a| a.picture)
                .or_else(|| self.guests.returns.chosen.get(&source).map(|c| c.1))
                .unwrap_or(false),
        };
        let request = match p.sound {
            S::Off => {
                self.guests.returns.chosen.remove(&source);
                self.guest_return_off(source);
                return Ok(());
            }
            S::HostMic => ReturnRequest::HostMic,
            S::Main => ReturnRequest::WholeMix,
            S::Sources => {
                ReturnRequest::Sources(p.sources.iter().map(|n| SourceId::from_raw(*n)).collect())
            }
        };
        if let ReturnRequest::Sources(ids) = &request
            && ids.iter().any(|i| self.collection.source(*i).is_none())
        {
            return Err(ReturnRefusal::NoSuchSource);
        }
        self.guests.returns.opted_out.remove(&source);
        // Kept even when refused now (the guest may not be live yet): the default
        // applies it once the pairing can take a return.
        self.guests
            .returns
            .chosen
            .insert(source, (request.clone(), picture));
        self.guest_return_set(source, request, picture)
    }

    /// What the default starts for `source`: the host's last choice for it, without
    /// sources removed since, else the host's microphones.
    fn remembered_request(&self, source: SourceId) -> (ReturnRequest, bool) {
        // A call is two-way by default: the host's microphone and the program
        // (ADR-0233 decision 1).
        let Some((request, picture)) = self.guests.returns.chosen.get(&source) else {
            return (ReturnRequest::HostMic, true);
        };
        let request = match request {
            ReturnRequest::Sources(ids) => {
                let left: Vec<SourceId> = ids
                    .iter()
                    .copied()
                    .filter(|i| self.collection.source(*i).is_some())
                    .collect();
                if left.is_empty() {
                    ReturnRequest::HostMic
                } else {
                    ReturnRequest::Sources(left)
                }
            }
            other => other.clone(),
        };
        (request, *picture)
    }

    /// `guest.return.status` (protocol 1.127).
    pub(super) fn guest_return_rows(&self) -> rbs_api::request::GuestReturnStatus {
        use rbs_api::request::{GuestReturnRow, GuestReturnSound as S};
        rbs_api::request::GuestReturnStatus {
            returns: self
                .guests
                .returns
                .active
                .iter()
                .map(|(source, r)| {
                    let (sound, sources) = match &r.request {
                        ReturnRequest::HostMic => (S::HostMic, Vec::new()),
                        ReturnRequest::WholeMix => (S::Main, Vec::new()),
                        ReturnRequest::Sources(ids) => {
                            (S::Sources, ids.iter().map(|i| i.get()).collect())
                        }
                    };
                    GuestReturnRow {
                        source: source.get(),
                        sound,
                        sources,
                        picture: if r.picture {
                            rbs_api::request::GuestReturnPicture::Program
                        } else {
                            rbs_api::request::GuestReturnPicture::Off
                        },
                    }
                })
                .collect(),
        }
    }

    /// Whether this RBS records or streams now, as its guests are told.
    pub(super) fn host_on_air(&self) -> HostOnAir {
        if self.outs.iter().any(|o| o.streaming.is_some()) {
            HostOnAir::Live
        } else if self.outs.iter().any(|o| o.recording.is_some()) {
            HostOnAir::Recording
        } else {
            HostOnAir::None
        }
    }

    /// The box that holds every canvas of this RBS and their highest rate in whole
    /// frames per second, at most 60 (ADR-0244 decision 2).
    pub(super) fn picture_limit(&self) -> Option<PictureLimit> {
        picture_limit_of(
            self.collection
                .canvases()
                .map(|c| (c.size.width, c.size.height, c.frame_rate.per_second())),
        )
    }

    /// Tells every live guest whether this RBS records or streams (ADR-0208 rule 9)
    /// and this RBS's picture limit (ADR-0244 decision 2); the adapter sends only a
    /// change of the first and the limit once per pairing.
    fn tell_guests_on_air(&self) {
        let Some(link) = &self.guests.returns.link else {
            return;
        };
        let on_air = self.host_on_air();
        let limit = self.picture_limit();
        for source in self.guests.sources.live_sources() {
            if let Some((_, media)) = self.guests.sources.live_session(source) {
                link.set_on_air(&media, on_air);
                if let Some(limit) = limit {
                    link.set_picture_limit(&media, limit);
                }
            }
        }
    }

    /// What the host of each live share said about recording or streaming, and how
    /// many return picture frames arrived from it, by share.
    pub(super) fn heard_from_hosts(&self) -> Vec<(u32, Option<HostOnAir>, u64)> {
        let Some(link) = &self.guests.returns.link else {
            return Vec::new();
        };
        self.guests
            .shares
            .live_sessions()
            .into_iter()
            .map(|(id, _, media)| {
                let frames = self.guests.feed.playing.get(&id).map_or(0, |p| {
                    p.stats()
                        .video_frames
                        .load(std::sync::atomic::Ordering::Relaxed)
                });
                (id, link.host_on_air(&media), frames)
            })
            .collect()
    }

    /// Ends the returns whose pairing is no longer live or whose output failed.
    pub(super) fn drive_returns(&mut self) {
        self.tell_guests_on_air();
        self.start_default_returns();
        if self.guests.returns.is_empty() {
            return;
        }
        let gone: Vec<SourceId> = self
            .guests
            .returns
            .active
            .iter()
            .filter(|(source, r)| {
                self.guests.sources.live_session(**source).is_none()
                    || self.studio.output_failure(r.output).is_some()
            })
            .map(|(s, _)| *s)
            .collect();
        for source in gone {
            self.end_return(source);
        }
    }

    /// The default: every live guest gets the host's microphones, or what the host
    /// last chose for that guest source (a reconnect), until the host turns it off. A guest that cannot take it yet (no headphones answer) is tried again.
    fn start_default_returns(&mut self) {
        if self.guests.returns.link.is_none() || !self.guests.enabled {
            return;
        }
        let returns = &mut self.guests.returns;
        returns.look = returns.look.wrapping_add(1);
        if !returns.look.is_multiple_of(AUTO_EVERY) {
            return;
        }
        for source in self.guests.sources.live_sources() {
            if self.guests.returns.active.contains_key(&source)
                || self.guests.returns.opted_out.contains(&source)
            {
                continue;
            }
            // A refusal is not an error here: the guest may not be ready yet. A picture
            // that finds no encoder slot (user outputs win, ADR-0206 decision 6) still
            // leaves the sound on.
            let (request, picture) = self.remembered_request(source);
            let sent = self.guest_return_set(source, request.clone(), picture);
            if picture && matches!(sent, Err(ReturnRefusal::Slot(_))) {
                if let Err(ReturnRefusal::Slot(why)) = &sent {
                    rbs_core::warn!(
                        rbs_core::log::Area::Remote,
                        "guest return {source:?}: no picture, sound only ({why})"
                    );
                }
                let _ = self.guest_return_set(source, request, false);
            }
        }
    }

    /// `guest.host_feed.set` (protocol 1.127): what this RBS says about its headphones
    /// and which device and playout it plays the host's return on.
    pub(super) fn guest_feed_set(&mut self, p: &rbs_api::request::GuestHostFeedSet) -> u32 {
        let feed = &mut self.guests.feed;
        let before = feed.headphones;
        if p.headphones.is_some() {
            feed.headphones = p.headphones;
        }
        if let Some(d) = &p.device {
            feed.device = Some(d.clone()).filter(|d| !d.is_empty());
        }
        if let Some(open) = p.window {
            feed.view.wanted = open;
        }
        if let Some(ms) = p.playout_ms {
            feed.playout = std::time::Duration::from_millis(u64::from(ms)).clamp(
                super::guest_return_play::PLAYOUT_RANGE.0,
                super::guest_return_play::PLAYOUT_RANGE.1,
            );
        }
        if before != feed.headphones
            && let Some(link) = self.guests.returns.link.clone()
        {
            let caps = feed.caps();
            for (_, _, media) in self.guests.shares.live_sessions() {
                link.set_caps(&media, caps);
            }
        }
        // "I am not on headphones": the echo cancellation filter goes on every
        // microphone, one undo step (ADR-0207, owner 2026-12-01).
        if p.headphones == Some(false) && self.guests.enabled {
            return self.add_echo_cancellation();
        }
        0
    }

    /// Adds the echo cancellation filter, listening to the return playback, to each
    /// audio input source that has none. Returns how many got it.
    fn add_echo_cancellation(&mut self) -> u32 {
        use rbs_audio_filters::echo::ECHO_CANCEL;
        let mics: Vec<SourceId> = self
            .collection
            .sources()
            .filter(|s| s.type_id.as_str() == types::AUDIO_INPUT_SOURCE)
            .filter(|s| !s.filters.iter().any(|f| f.type_id.as_str() == ECHO_CANCEL))
            .map(|s| s.id)
            .collect();
        let settings = std::collections::BTreeMap::from([(
            "reference".to_owned(),
            serde_json::json!(super::guest_return_play::RETURN_REFERENCE_ID),
        )]);
        let mut added = 0;
        for mic in mics {
            if self.add_filter(mic, ECHO_CANCEL, &settings).is_ok() {
                added += 1;
            }
        }
        added
    }

    /// Starts the playback of each live share that has none, and ends those of shares
    /// that are no longer live. Nothing runs without a live share (P13).
    pub(super) fn drive_return_playback(&mut self) {
        let Some(link) = self.guests.returns.link.clone() else {
            return;
        };
        let live = self.guests.shares.live_sessions();
        let feed = &mut self.guests.feed;
        feed.playing
            .retain(|id, _| live.iter().any(|(l, _, _)| l == id));
        feed.failed
            .retain(|id| live.iter().any(|(l, _, _)| l == id));
        for (id, _, media) in live {
            if feed.playing.contains_key(&id) || feed.failed.contains(&id) {
                continue;
            }
            link.set_caps(&media, feed.caps());
            let started = (|| {
                let receiver = link.receiver(&media)?;
                let decoder = self.adapters.sources.guest_audio_decoder().ok()?;
                let opener = self.adapters.sources.monitor_opener();
                let device = feed.device.clone();
                let open: super::guest_return_play::OpenOutput = Box::new(move || {
                    opener
                        .open(device.as_deref())
                        .ok()
                        .map(|(output, _, _)| output)
                });
                let policy = self.adapters.sources.guest_thread_policy();
                super::guest_return_play::spawn(receiver, decoder, open, feed.playout, policy)
            })();
            match started {
                Some(p) => {
                    feed.playing.insert(id, p);
                }
                None => {
                    feed.failed.insert(id);
                }
            }
        }
    }

    /// The resting filter types for the next studio update or start, noted as given
    /// (ADR-0207 decision 2).
    pub(super) fn studio_resting_types(&mut self) -> BTreeSet<NodeTypeId> {
        let wanted = self.guests.feed.echo_wanted();
        self.guests.feed.echo_applied = wanted;
        resting_filter_types(wanted)
    }

    /// Wakes or rests echo cancellation when a return starts or stops playing here, or
    /// headphones are said: the control thread decides, once per change, never the audio
    /// path (ADR-0207 decision 2, rule 10). A bool compare while nothing changes.
    pub(super) fn sync_echo_rest(&mut self, notify: &dyn Fn(super::Update)) {
        if self.guests.feed.echo_wanted() != self.guests.feed.echo_applied {
            self.apply(notify);
        }
    }

    /// Ends every return (the studio restarts or ends).
    pub(super) fn end_returns(&mut self) {
        self.stop_host_view();
        self.guests.feed.playing.clear();
        self.guests.feed.failed.clear();
        let all: Vec<SourceId> = self.guests.returns.active.keys().copied().collect();
        for source in all {
            self.end_return(source);
        }
    }
}

impl From<ReturnRefusal> for ShareRefusal {
    fn from(r: ReturnRefusal) -> Self {
        match r {
            ReturnRefusal::Slot(text) => ShareRefusal::Slot {
                text,
                reason: "no_encoder_slot",
            },
            ReturnRefusal::Unavailable => ShareRefusal::Unavailable,
            other => ShareRefusal::Failed(format!("return refused: {}", other.id())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_return_takes_the_lowest_free_tap_and_four_fill_them() {
        assert_eq!(lowest_free([].into_iter()), Some(0));
        assert_eq!(lowest_free([0, 2].into_iter()), Some(1));
        assert_eq!(lowest_free([0, 1, 3].into_iter()), Some(2));
        assert_eq!(lowest_free([3, 1, 0, 2].into_iter()), None);
        assert!(Returns::new(None).is_empty());
    }

    #[test]
    fn the_feed_tells_the_host_headphones_or_echo_cancellation() {
        let mut f = HostFeed::default();
        let c = f.caps();
        assert!(!c.headphones && !c.echo_cancel, "nothing said yet");
        f.headphones = Some(true);
        let c = f.caps();
        assert!(c.headphones && !c.echo_cancel);
        f.headphones = Some(false);
        let c = f.caps();
        assert!(!c.headphones && c.echo_cancel);
    }

    #[test]
    fn echo_cancellation_rests_unless_a_return_plays_on_speakers() {
        let mut f = HostFeed::default();
        let echo = NodeTypeId::new(rbs_audio_filters::echo::ECHO_CANCEL);
        assert!(!f.echo_wanted(), "no return, no echo");
        assert_eq!(
            resting_filter_types(f.echo_wanted()),
            BTreeSet::from([echo.clone()])
        );
        f.set_playing_for_test(1, true);
        assert!(f.echo_wanted(), "a return plays, headphones not said");
        assert!(resting_filter_types(f.echo_wanted()).is_empty());
        f.headphones = Some(true);
        assert!(!f.echo_wanted(), "on headphones nothing echoes");
        f.headphones = Some(false);
        assert!(f.echo_wanted());
        f.set_playing_for_test(1, false);
        assert!(!f.echo_wanted(), "the call ended");
    }

    #[test]
    fn the_return_picture_keeps_the_canvas_aspect_within_540p() {
        assert_eq!(return_picture_size(1920, 1080), (960, 540));
        assert_eq!(return_picture_size(3840, 2160), (960, 540));
        assert_eq!(return_picture_size(1080, 1920), (540, 960));
        assert_eq!(return_picture_size(1280, 720), (960, 540));
        assert_eq!(return_picture_size(640, 360), (640, 360));
        assert_eq!(return_picture_size(2560, 1080), (960, 404));
    }

    #[test]
    fn refusals_have_the_api_reasons() {
        assert_eq!(ReturnRefusal::CheckSkipped.id(), "check_skipped");
        assert_eq!(ReturnRefusal::NoHeadphones.id(), "guest_no_headphones");
        assert_eq!(ReturnRefusal::Unsupported.id(), "guest_return_unsupported");
        assert_eq!(ReturnRefusal::TooMany.id(), "too_many_returns");
        assert_eq!(ReturnRefusal::Slot(String::new()).id(), "no_encoder_slot");
        assert_eq!(MAX_RETURNS, 4);
    }
}
