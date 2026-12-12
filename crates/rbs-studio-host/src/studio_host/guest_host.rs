//! Guest shares on the host's studio (ADR-0139 decisions 9, 10 and 13): the real
//! slots, outputs and program check behind [`guest_share::ShareStudio`], and the
//! timer in the control loop (none while no share runs, P13).

use rbs_ui::text::Message;
use std::sync::Arc;
use std::time::Duration;

use rbs_codec::RateControl;
use rbs_core::media::{CodecId, Size};
use rbs_core::time::Timestamp;
use rbs_peer::PeerFactory;
use rbs_record::{
    AudioSettings, OutputId, OutputSettings, OwnChain, RecordError, SlotReservation, Studio,
    VideoSettings,
};
use rbs_scene::SceneCollection;
use rbs_scene::model::{CanvasId, SceneId};

use super::Host;
use super::guest_share::{
    FLOOR_BPS, GuestShares, ShareCanvas, ShareRefusal, ShareRequest, ShareStatus, ShareStudio,
    ShareVideo, StartError, default_video, rate_divisor,
};

/// A share's sound: Opus at 128 kbit/s (ADR-0139 decision 9).
const SHARE_AUDIO_BPS: u64 = 128_000;

/// The pairing adapter a composition root hands the host ([`HostConfig::peers`]).
///
/// [`HostConfig::peers`]: super::HostConfig::peers
#[derive(Clone)]
pub struct PeerFactoryHandle(pub Arc<dyn PeerFactory>);

impl std::fmt::Debug for PeerFactoryHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PeerFactoryHandle")
            .field(&self.0.type_id())
            .finish()
    }
}

/// The host's guest shares and the studio ids behind their numbers.
pub(super) struct GuestHost {
    pub(super) shares: GuestShares,
    /// The feature is on (ADR-0209); off: every `guest.*` method is refused.
    pub(super) enabled: bool,
    /// The guest sources' pairings (spec `guest-source.md`).
    pub(super) sources: super::guest_sources::GuestSources,
    /// The running return sounds (ADR-0206), by pairing.
    pub(super) returns: super::guest_return::Returns,
    /// The guest side of the return: what this RBS says and plays (ADR-0206).
    pub(super) feed: super::guest_return::HostFeed,
    reservations: Vec<(u64, SlotReservation)>,
    outputs: Vec<(u64, OutputId)>,
    next: u64,
    /// When the shares are looked at next; `None` while none runs.
    pub(super) due: Option<Timestamp>,
    /// What each live share's host said and sent, as last looked.
    pub(super) heard: Vec<Heard>,
    /// The share outputs' minute lines in the log.
    lines: super::guest_share_line::ShareLines<OutputId>,
    /// The receiving side's late-tick line while a guest source is live.
    late_line: super::guest_share_line::LateLine,
    /// The status last published, for `guest.changed`.
    pub(super) published: (Vec<ShareStatus>, Vec<super::guest_source_host::SourceRow>),
    /// The relay the window set (ADR-0243 decision 1).
    relay: Option<super::guest_relay::GuestRelay>,
    /// The live guest sources' received byte samples (ADR-0244 decision 8).
    pub(super) received:
        std::collections::BTreeMap<rbs_scene::model::SourceId, super::guest_share_fit::RateRing>,
}

impl GuestHost {
    /// The relay a pairing over the internet uses (ADR-0243 decision 1).
    pub(super) fn with_relay(mut self, relay: super::guest_relay::RelaySource) -> Self {
        self.shares.set_relay(relay.clone());
        self.sources.set_relay(relay.clone());
        self.relay = Some(relay.relay);
        self
    }

    /// A relay address is set.
    pub(super) fn relay_set(&self) -> bool {
        self.relay.as_ref().is_some_and(|r| r.get().is_some())
    }

    /// The guest host of a new studio, with the window's relay.
    pub(super) fn of(config: &super::HostConfig) -> Self {
        Self::new(
            config.peers.as_ref().map(|p| Arc::clone(&p.0)),
            config.return_link.clone(),
            config.guests,
        )
        .with_relay(super::guest_relay::RelaySource::new(
            &config.guest_relay,
            &config.keys,
        ))
    }

    pub(super) fn new(
        peers: Option<Arc<dyn PeerFactory>>,
        link: Option<Arc<dyn super::guest_return::ReturnLink>>,
        enabled: bool,
    ) -> Self {
        // Off: no adapter is kept either, so nothing of the feature can start.
        let peers = peers.filter(|_| enabled);
        Self {
            enabled,
            shares: GuestShares::new(peers.clone()),
            sources: super::guest_sources::GuestSources::new(peers),
            returns: super::guest_return::Returns::new(link.filter(|_| enabled)),
            feed: super::guest_return::HostFeed::default(),
            reservations: Vec::new(),
            outputs: Vec::new(),
            next: 1,
            due: None,
            heard: Vec::new(),
            lines: super::guest_share_line::ShareLines::default(),
            late_line: super::guest_share_line::LateLine::default(),
            published: (Vec::new(), Vec::new()),
            relay: None,
            received: std::collections::BTreeMap::new(),
        }
    }
}

/// One canvas a share can send: its id and the scene it shows now (for a following
/// vertical canvas, its leader's program, ADR-0205 decision 7).
#[derive(Clone, Copy)]
struct Shown {
    canvas: CanvasId,
    scene: Option<SceneId>,
}

/// The studio as a share sees it: the main canvas and the vertical one, if any.
struct Slots<'a> {
    studio: &'a mut Studio,
    adapters: &'a rbs_record::RecordAdapters,
    collection: &'a SceneCollection,
    main: Shown,
    vertical: Option<Shown>,
    reservations: &'a mut Vec<(u64, SlotReservation)>,
    outputs: &'a mut Vec<(u64, OutputId)>,
    next: &'a mut u64,
    /// The return switches: the host's limit and this share's info (ADR-0244).
    link: Option<Arc<dyn super::guest_return::ReturnLink>>,
}

impl Slots<'_> {
    fn number(&mut self) -> u64 {
        let n = *self.next;
        *self.next += 1;
        n
    }

    fn shown(&self, canvas: ShareCanvas) -> Option<Shown> {
        match canvas {
            ShareCanvas::Main => Some(self.main),
            ShareCanvas::Vertical => self.vertical,
        }
    }

    fn canvas_id(&self, canvas: ShareCanvas) -> Result<CanvasId, ShareRefusal> {
        self.shown(canvas)
            .map(|s| s.canvas)
            .ok_or(ShareRefusal::NoCanvas)
    }
}

/// Refusal of a size no encoder takes (ADR-0205 decision 5).
fn size_refusal(text: String) -> ShareRefusal {
    ShareRefusal::Invalid {
        text,
        reason: Some("guest_size_unsupported"),
    }
}

/// The share's output settings: its own low-latency H.264 chain at `video`'s size,
/// CBR, no B-frames, a keyframe every 2 s, and Opus sound (ADR-0139 decision 9).
/// `step`: one canvas frame in `step` is encoded (ADR-0205 decision 2).
pub(super) fn share_output(url: &str, video: ShareVideo, step: u32) -> OutputSettings {
    let mut out = OutputSettings::packets(url);
    let mut v = VideoSettings::default();
    v.codec = CodecId::H264;
    v.rate_control = RateControl::Cbr {
        bitrate_bps: video.bitrate_bps,
    };
    v.max_b_frames = 0;
    out.video = Some(v);
    let mut a = AudioSettings::default();
    a.codec = CodecId::Opus;
    a.bitrate_bps = SHARE_AUDIO_BPS;
    out.audio = Some(a);
    out.size = Some((video.width, video.height));
    // The adapter's bandwidth estimate starts from and probes up to this (ADR-0205
    // decision 6); the transport reads it, the engine never does (P3).
    out.transport_options
        .push(("start_bps".to_owned(), video.bitrate_bps.to_string()));
    out.own_chain = Some(OwnChain::new(FLOOR_BPS, video.bitrate_bps).every_nth(step));
    out
}

impl ShareStudio for Slots<'_> {
    fn picture(
        &self,
        canvas: ShareCanvas,
        requested: Option<ShareVideo>,
    ) -> Result<ShareVideo, ShareRefusal> {
        let id = self.canvas_id(canvas)?;
        let c = self.collection.canvas(id).ok_or(ShareRefusal::NoCanvas)?;
        let encoders = &self.adapters.video_encoders;
        let takes = |w: u32, h: u32| {
            rbs_record::video_encoder_takes(encoders, CodecId::H264, Size::new(w, h))
        };
        match requested {
            Some(video) => {
                if let Some(text) = video.problem(c.size) {
                    return Err(ShareRefusal::Invalid {
                        text: text.english(),
                        reason: None,
                    });
                }
                if !takes(video.width, video.height) {
                    return Err(size_refusal(
                        Message::guest_h_264_encoder_computer_takes(video.width, video.height)
                            .english(),
                    ));
                }
                Ok(ShareVideo {
                    step: rate_divisor(c.frame_rate),
                    ..video
                })
            }
            None => default_video(c.size, c.frame_rate, &takes).ok_or_else(|| {
                size_refusal(Message::guest_h_264_encoder_computer_takes_2().english())
            }),
        }
    }

    fn reserve(&mut self, canvas: ShareCanvas) -> Result<u64, ShareRefusal> {
        let id = self.canvas_id(canvas)?;
        let reservation = self.studio.reserve_slot(Some(id)).map_err(slot_refusal)?;
        let n = self.number();
        self.reservations.push((n, reservation));
        Ok(n)
    }

    fn release(&mut self, reservation: u64) {
        if let Some(at) = self
            .reservations
            .iter()
            .position(|(n, _)| *n == reservation)
        {
            let (_, r) = self.reservations.remove(at);
            self.studio.release_slot(r);
        }
    }

    fn start(
        &mut self,
        url: &str,
        reservation: u64,
        canvas: ShareCanvas,
        video: ShareVideo,
    ) -> Result<u64, StartError> {
        let id = self
            .canvas_id(canvas)
            .map_err(|_| StartError::Failed("the share's canvas is gone".to_owned()))?;
        let at = self
            .reservations
            .iter()
            .position(|(n, _)| *n == reservation)
            .ok_or_else(|| StartError::Failed("the share's slot is gone".to_owned()))?;
        let mut out = share_output(url, video, video.step);
        out.canvas = Some(id);
        out.reserved = Some(self.reservations[at].1);
        let id = self
            .studio
            .start_output(self.adapters, &out)
            .map_err(|e| match e {
                RecordError::OutputFinishing => StartError::Busy,
                other => StartError::Failed(other.to_string()),
            })?;
        self.reservations.remove(at);
        let n = self.number();
        self.outputs.push((n, id));
        Ok(n)
    }

    fn stop(&mut self, output: u64) {
        if let Some(at) = self.outputs.iter().position(|(n, _)| *n == output) {
            let (_, id) = self.outputs.remove(at);
            self.studio.stop_output(id);
        }
    }

    fn failed(&self, output: u64) -> bool {
        self.outputs
            .iter()
            .find(|(n, _)| *n == output)
            .is_none_or(|(_, id)| self.studio.output_failure(*id).is_some())
    }

    fn draws_guest(&self, canvas: ShareCanvas) -> bool {
        self.shown(canvas).is_some_and(|s| {
            draws_guest(
                self.collection,
                s.canvas,
                s.scene,
                self.studio.held_scene(s.canvas),
            )
        })
    }

    fn rate(&self, canvas: ShareCanvas) -> Option<rbs_core::timing::FrameRate> {
        let id = self.canvas_id(canvas).ok()?;
        self.collection.canvas(id).map(|c| c.frame_rate)
    }

    fn takes(&self, width: u32, height: u32) -> bool {
        rbs_record::video_encoder_takes(
            &self.adapters.video_encoders,
            CodecId::H264,
            Size::new(width, height),
        )
    }

    fn host_limit(
        &self,
        media: &rbs_peer::MediaHandle,
    ) -> Option<super::guest_return::PictureLimit> {
        self.link.as_ref()?.picture_limit(media)
    }

    fn tell_picture(&self, media: &rbs_peer::MediaHandle, info: super::guest_return::PictureInfo) {
        if let Some(link) = &self.link {
            link.set_picture_info(media, info);
        }
    }

    fn bytes_sent(&self, media: &rbs_peer::MediaHandle) -> Option<u64> {
        self.link.as_ref()?.bytes_sent(media)
    }
}

/// The scene `canvas` shows (`shown`), or its bound hold scene `held`, draws a guest
/// source (ADR-0139 decision 13, ADR-0205 decision 7).
pub(super) fn draws_guest(
    collection: &SceneCollection,
    canvas: CanvasId,
    shown: Option<SceneId>,
    held: Option<SceneId>,
) -> bool {
    shown.into_iter().chain(held).any(|scene| {
        collection
            .visible_sources(canvas, scene)
            .is_ok_and(|drawn| {
                drawn.iter().any(|id| {
                    collection.source(*id).is_some_and(|s| {
                        rbs_sources::type_registry::source_type(&s.type_id)
                            .is_some_and(|t| t.carries_peer_program)
                    })
                })
            })
    })
}

fn slot_refusal(e: RecordError) -> ShareRefusal {
    let reason = match e {
        RecordError::TooManyOutputs => "too_many_outputs",
        RecordError::NoEncoderSlot => "no_encoder_slot",
        other => return ShareRefusal::Failed(other.to_string()),
    };
    let text = match reason {
        "no_encoder_slot" => Message::guest_all_encoders_canvas_use_stop().english(),
        _ => Message::guest_all_outputs_canvas_use_stop().english(),
    };
    ShareRefusal::Slot {
        text: text.to_owned(),
        reason,
    }
}

impl Host {
    /// The outputs of the shares that hold a reservation but are not live yet, for the
    /// ADR-0087 estimate of a start: a reserved share counts as a planned output (a
    /// live one counts as a running output).
    pub(super) fn guest_planned(&self) -> Vec<OutputSettings> {
        self.guests
            .shares
            .reserved_videos()
            .into_iter()
            .filter_map(|(canvas, video)| {
                let id = match canvas {
                    ShareCanvas::Main => Some(self.canvas),
                    ShareCanvas::Vertical => self.verticals.vertical.map(|v| v.canvas),
                }?;
                let mut out = share_output("rbs-guest://planned", video, video.step);
                out.canvas = Some(id);
                Some(out)
            })
            .collect()
    }
}

impl Host {
    /// Runs `f` on the shares with the studio's slots.
    fn with_shares<T>(&mut self, f: impl FnOnce(&mut GuestShares, &mut dyn ShareStudio) -> T) -> T {
        let main = Shown {
            canvas: self.canvas,
            scene: self.collection.canvas(self.canvas).and_then(|c| c.program),
        };
        let vertical = self.verticals.vertical.map(|v| Shown {
            canvas: v.canvas,
            scene: self.vertical_shown(),
        });
        let guests = &mut self.guests;
        let mut slots = Slots {
            studio: &mut self.studio,
            adapters: &self.adapters,
            collection: &self.collection,
            main,
            vertical,
            reservations: &mut guests.reservations,
            outputs: &mut guests.outputs,
            next: &mut guests.next,
            link: guests.returns.link.clone(),
        };
        f(&mut guests.shares, &mut slots)
    }

    /// *Share*: an invite of a canvas's program.
    pub(super) fn guest_share(&mut self, request: &ShareRequest) -> Result<u32, ShareRefusal> {
        // The desktop studio probes encoders on first use, as a recording or stream
        // start does; the share's output starts later, after the check phrase, and
        // would find no encoder probed.
        self.ensure_encoders();
        let id = self.with_shares(|shares, slots| shares.share(slots, request))?;
        self.guests.due = Some(self.clock.now());
        Ok(id)
    }

    /// *Stop* of one share.
    pub(super) fn guest_share_stop(&mut self, id: u32) -> Result<(), ShareRefusal> {
        self.with_shares(|shares, slots| shares.stop(slots, id))
    }

    /// Ends every share: the studio restarts or stopped (its outputs and reservations
    /// go with it). Publishes `guest.changed`.
    pub(super) fn end_guest_shares(&mut self) {
        self.end_returns();
        self.with_shares(|shares, slots| shares.stop_all(slots));
        self.guests.sources.end_all();
        self.guests.reservations.clear();
        self.guests.outputs.clear();
        self.guests.due = None;
        self.guest_changed();
    }

    /// Looks at the shares when due; the time left until the next look, `None` while
    /// none runs. True in the second value when a status changed.
    pub(super) fn drive_guest_shares(&mut self, now: Timestamp) -> (Option<Duration>, bool) {
        let Some(due) = self.guests.due else {
            return (None, false);
        };
        if now < due {
            return (Some(due.saturating_since(now)), false);
        }
        let (changed, next) = self.with_shares(|shares, slots| shares.drive(slots, now));
        let (sources_changed, sources_next) = self.drive_guest_sources(now);
        self.drive_return_playback();
        // A host that starts or stops recording or streaming, or its picture, changes
        // the share rows.
        let heard_changed = self.look_at_hosts(now);
        let lines_next = self.write_share_lines(now);
        let next = next.into_iter().chain(sources_next).chain(lines_next).min();
        self.guests.due = next.map(|d| now + d);
        (next, changed || sources_changed || heard_changed)
    }
}

impl Host {
    /// Writes each running share output's minute line when it is due; the wait until
    /// the next, or `None` while no share runs.
    fn write_share_lines(&mut self, now: Timestamp) -> Option<Duration> {
        let running: Vec<_> = self
            .guests
            .outputs
            .iter()
            .filter_map(|&(n, id)| {
                let p = self.studio.output_counters(id)?;
                let (keyframe_requests, keyframes_forwarded) =
                    self.studio.keyframe_counts(id).unwrap_or_default();
                let extra = super::guest_share_line::Extra {
                    late_render: p.late_render_ticks,
                    late_audio: p.late_audio_ticks,
                    keyframe_requests,
                    keyframes_forwarded,
                };
                Some((n, id, super::OutputStats::of(&p), extra))
            })
            .collect();
        let (lines, next) = self.guests.lines.due(now, &running);
        let live = self.guests.sources.live_sources().len();
        let studio = &self.studio;
        let (late, late_next) = self.guests.late_line.due(now, live, || studio.late_ticks());
        for line in lines.into_iter().chain(late) {
            rbs_core::info!(rbs_core::log::Area::Remote, "{line}");
        }
        next.into_iter().chain(late_next).min()
    }
}

/// A return picture counts as arriving while a frame came within this long.
const PICTURE_HOLD: Duration = Duration::from_secs(1);

/// What the host of one live share said and sent (the guest side).
#[derive(Debug, Clone, Copy)]
pub(super) struct Heard {
    share: u32,
    on_air: Option<super::guest_return::HostOnAir>,
    /// Return picture frames so far, and when the count last grew.
    frames: u64,
    frame_at: Option<Timestamp>,
    picture: bool,
}

impl Host {
    /// True while `share`'s host sends a return picture (a frame within the last
    /// second).
    pub(super) fn host_sends_picture(&self, share: u32) -> bool {
        self.guests
            .heard
            .iter()
            .any(|h| h.share == share && h.picture)
    }

    /// The shares' rows with what each live share's host said about recording or
    /// streaming (ADR-0208 rule 9).
    /// A relay address is set for guest pairings (ADR-0243 decision 1).
    pub(super) fn guest_relay_set(&self) -> bool {
        self.guests.relay_set()
    }

    pub(super) fn guest_share_status(&self) -> Vec<ShareStatus> {
        let mut rows = self.guests.shares.status();
        for h in &self.guests.heard {
            if let Some(row) = rows.iter_mut().find(|r| r.id == h.share) {
                row.host_on_air = h.on_air;
                row.host_picture = h.picture;
            }
        }
        rows
    }

    /// Looks at what the hosts of the live shares said and sent; true when a share
    /// row changes. A return picture counts as arriving while a frame came in the last
    /// [`PICTURE_HOLD`].
    fn look_at_hosts(&mut self, now: Timestamp) -> bool {
        let heard: Vec<Heard> = self
            .heard_from_hosts()
            .into_iter()
            .map(|(share, on_air, frames)| {
                let before = self.guests.heard.iter().find(|h| h.share == share);
                let frame_at = match before {
                    Some(b) if frames == b.frames => b.frame_at,
                    _ if frames > 0 => Some(now),
                    _ => None,
                };
                Heard {
                    share,
                    on_air,
                    frames,
                    frame_at,
                    picture: frame_at.is_some_and(|t| now.saturating_since(t) < PICTURE_HOLD),
                }
            })
            .collect();
        let changed = heard.len() != self.guests.heard.len()
            || heard
                .iter()
                .zip(&self.guests.heard)
                .any(|(a, b)| (a.share, a.on_air, a.picture) != (b.share, b.on_air, b.picture));
        self.guests.heard = heard;
        changed
    }

    /// Sends `guest.changed` when a share's or guest source's status changed (never a
    /// code).
    pub(super) fn guest_changed(&mut self) {
        let now = (self.guest_share_status(), self.guest_source_rows());
        if now == self.guests.published {
            return;
        }
        let payload =
            super::control_api::api_guest::api_guest_status(&now.0, &now.1, self.guest_relay_set());
        self.guests.published = now;
        self.events
            .changed(super::StateKey::topic(super::Topic::GuestChanged), || {
                super::EventPayload::GuestChanged(payload)
            });
    }
}

#[cfg(test)]
mod tests {

    use rbs_graph::node::NodeTypeId;
    use rbs_scene::model::{ItemContent, Layout, SceneScope, Settings};

    use super::*;
    use crate::studio_host::HostConfig;
    use crate::studio_host::support::shown_scene;

    #[test]
    fn the_feature_is_off_by_default_and_keeps_no_adapter() {
        // ADR-0209: the default config is off, and an off host drops the adapter.
        assert!(!HostConfig::desktop().guests);
        let host = GuestHost::new(None, None, false);
        assert!(!host.enabled);
        assert!(GuestHost::new(None, None, true).enabled);
    }

    #[test]
    fn the_return_feed_check_reads_the_program_and_the_bound_hold_scene() {
        let d = HostConfig::desktop();
        let mut col = SceneCollection::new();
        let (canvas, program) = shown_scene(&mut col, d.size, d.fps).unwrap();
        let (hold, _) = col.add_scene("Hold", SceneScope::Shared).unwrap();
        let (guest, _) = col
            .add_source(
                "Guest",
                NodeTypeId::new(rbs_sources::types::GUEST_SOURCE),
                Settings::new(),
            )
            .unwrap();
        let place = |col: &mut SceneCollection, scene| {
            col.add_item(
                scene,
                ItemContent::Source(guest),
                Layout::new([0.0, 0.0], [10.0, 10.0]),
                None,
            )
            .unwrap();
        };
        place(&mut col, hold);
        let shown = col.canvas(canvas).and_then(|c| c.program);
        assert!(!draws_guest(&col, canvas, shown, None));
        assert!(draws_guest(&col, canvas, shown, Some(hold)));
        place(&mut col, program);
        assert!(draws_guest(&col, canvas, shown, None));
        // A following canvas passes its leader's scene, not its own `program`.
        assert!(draws_guest(&col, canvas, Some(hold), None));
        assert!(!draws_guest(&col, canvas, None, None));
    }
}
