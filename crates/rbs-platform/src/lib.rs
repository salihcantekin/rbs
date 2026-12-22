//! The one list of RBS's built-in adapters per platform (ADR-0160). The composition
//! roots `rbs-app` and `rbs-cli` call it; no other crate may (P1, `check-layers`).
//!
//! Order is preference: a registry tries hardware adapters first, then registration
//! order. Building the list constructs factories only: nothing is probed, loaded or
//! opened until a registry probes or a source asks (P13).

#![forbid(unsafe_code)]

use std::sync::Arc;

use rbs_codec::VideoEncoderFactory;
use rbs_core::registry::DuplicateAdapter;
use rbs_core::time::Clock;
use rbs_media_decode::MediaDecoderFactory;
use rbs_record::RecordAdapters;

mod text_clock;
mod vcam;

pub use text_clock::LocalTextClock;
pub use vcam::{
    VcamUnavailable, VirtualCamera, vcam_link_file, vcam_writer_lock_file, virtual_camera,
};

/// What a root asks for beyond the shared list.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct Options {
    /// Registers the deterministic reference adapters (synthetic displays, cameras and
    /// audio). Only with the crate's feature `demo-sources`; without it this field is
    /// ignored.
    pub demo_sources: bool,
    /// The engine's master clock. With it, the platform's input adapter is set as the
    /// sources' input monitor, stamping events on this clock so pointer times and
    /// capture frame times share one clock (ADR-0165, "Time"). Without it no input
    /// monitor is set, and pointer filters pass their input through.
    pub master_clock: Option<Arc<dyn Clock>>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("demo_sources", &self.demo_sources)
            .field("master_clock", &self.master_clock.is_some())
            .finish()
    }
}

impl Options {
    /// The default options with `demo_sources` set.
    pub fn with_demo_sources(mut self, on: bool) -> Self {
        self.demo_sources = on;
        self
    }

    /// These options with `master_clock` set: the clock the engine runs on.
    pub fn with_master_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.master_clock = Some(clock);
        self
    }
}

/// Adapters this build registers, not probed yet.
pub struct PlatformAdapters {
    /// Every port.
    pub adapters: RecordAdapters,
    /// The same video-encoder `Arc`s `adapters` holds, in registration order.
    /// Installing one of them alone (`rbs-cli --encoder`) does not probe it.
    pub video_encoders: Vec<Arc<dyn VideoEncoderFactory>>,
    /// Duplicate-id registrations: a bug in this list.
    pub errors: Vec<String>,
}

/// Every adapter this build has for the platform, not probed yet.
pub fn adapters(options: &Options) -> PlatformAdapters {
    let mut a = RecordAdapters::new();
    let mut errors = Vec::new();
    let mut note = |r: Result<(), DuplicateAdapter>| {
        if let Err(e) = r {
            errors.push(e.to_string());
        }
    };
    register_common(&mut a, &mut note);
    register_platform_io(&mut a, &mut note);
    register_guest_decoders(&mut a);
    register_srt_input(&mut a);
    let video_encoders = video_encoder_factories();
    for factory in &video_encoders {
        note(a.video_encoders.register(Arc::clone(factory)));
    }
    register_demo(&mut a, &mut note, options);
    register_input(&mut a, options);
    for factory in media_factories(options.demo_sources) {
        note(a.sources.register_media(factory));
    }
    PlatformAdapters {
        adapters: a,
        video_encoders,
        errors,
    }
}

/// Muxers, audio encoders, transports and text on every platform (pure Rust).
fn register_common(a: &mut RecordAdapters, note: &mut impl FnMut(Result<(), DuplicateAdapter>)) {
    note(
        a.muxers
            .register(Arc::new(rbs_mux_matroska::MatroskaMuxerFactory)),
    );
    note(a.muxers.register(Arc::new(rbs_mux_fmp4::Fmp4MuxerFactory)));
    note(a.muxers.register(Arc::new(rbs_mux_wav::WavMuxerFactory)));
    note(a.muxers.register(Arc::new(rbs_mux_flac::FlacMuxerFactory)));
    note(
        a.audio_encoders
            .register(Arc::new(rbs_codec_pcm::PcmEncoderFactory)),
    );
    note(
        a.audio_encoders
            .register(Arc::new(rbs_codec_flac::FlacEncoderFactory)),
    );
    note(
        a.transports
            .register(Arc::new(rbs_transport_file::FileTransportFactory)),
    );
    // Go live: RTMP takes packets; SRT takes MPEG-TS (pure Rust, every platform).
    note(
        a.muxers
            .register(Arc::new(rbs_mux_mpegts::MpegTsMuxerFactory)),
    );
    note(
        a.transports
            .register(Arc::new(rbs_transport_rtmp::RtmpTransportFactory)),
    );
    note(
        a.transports
            .register(Arc::new(rbs_srt::SrtTransportFactory)),
    );
    // Guest shares (ADR-0139): Opus sound, and the transport that opens a share's
    // media path by its `rbs-guest://` URL. Neither opens anything until a share.
    note(
        a.audio_encoders
            .register(Arc::new(rbs_codec_opus::OpusEncoderFactory)),
    );
    note(
        a.transports
            .register(Arc::new(peer_factory().share_transports())),
    );
    // The return feed (ADR-0206): the host's own pairings, opened by their
    // `rbs-guest-return://` URL once the host registers a connected pairing.
    note(
        a.transports
            .register(Arc::new(return_transports().as_ref().clone())),
    );
    // Text sources (ADR-0129): parley on the system's fonts, loaded on first use.
    a.sources
        .register_text(Arc::new(rbs_text_parley::ParleyRenderer::system()));
    a.sources.set_text_clock(Arc::new(LocalTextClock));
    // Pressed shortcuts are written the way this OS writes them (ADR-0266 decision 5).
    #[cfg(target_os = "macos")]
    a.sources
        .set_shortcut_style(rbs_sources::text_live::ShortcutStyle::Symbols);
}

/// Capture, audio input and output, and the platform's audio encoder.
fn register_platform_io(
    a: &mut RecordAdapters,
    note: &mut impl FnMut(Result<(), DuplicateAdapter>),
) {
    #[cfg(windows)]
    {
        note(
            a.sources
                .register_capture(Arc::new(rbs_capture_wgc::WgcCaptureFactory::new())),
        );
        note(
            a.sources
                .register_capture(Arc::new(rbs_capture_mf::MfCaptureFactory::new())),
        );
        note(
            a.sources
                .register_audio(Arc::new(rbs_audio_io_wasapi::WasapiAudioBackend::new())),
        );
        note(
            a.audio_encoders
                .register(Arc::new(rbs_codec_mf::MfAacFactory::new())),
        );
    }
    #[cfg(target_os = "linux")]
    {
        // Cameras (PipeWire video nodes) and, through the screen-cast portal's
        // picker, displays and windows. System memory only until DMA-BUF import is
        // checked on hardware (rbs_nodes::capture::import_preferences).
        note(
            a.sources
                .register_capture(Arc::new(rbs_capture_pipewire::PipeWireCaptureFactory::new())),
        );
        note(
            a.sources
                .register_audio(Arc::new(rbs_audio_io_pipewire::PipeWireAudioBackend::new())),
        );
        // The system's FFmpeg (libavcodec), loaded at run time (ADR-0007).
        note(
            a.audio_encoders
                .register(Arc::new(rbs_codec_ffmpeg::FfmpegAacFactory::new())),
        );
    }
    #[cfg(target_os = "macos")]
    {
        note(
            a.sources
                .register_capture(Arc::new(rbs_capture_sck::SckCaptureFactory::new())),
        );
        note(
            a.sources
                .register_capture(Arc::new(rbs_capture_avf::AvfCaptureFactory::new())),
        );
        note(
            a.sources
                .register_audio(Arc::new(rbs_audio_io_coreaudio::CoreAudioBackend::new())),
        );
        note(
            a.audio_encoders
                .register(Arc::new(rbs_codec_audiotoolbox::AacFactory::new())),
        );
    }
    let _ = (a, note);
}

/// Live decoders of guest sources (ADR-0139): the platform's H.264 decoder and Opus.
/// Nothing opens before a guest pairing connects. Each picture node names its render
/// device's adapter and import kinds at prepare, so pictures stay on the GPU where the
/// decoder can hand them out there.
fn register_guest_decoders(a: &mut RecordAdapters) {
    let guest = a.sources.guest_decoding();
    #[cfg(windows)]
    guest.add_video(Arc::new(rbs_codec_mf::MfH264DecoderFactory::new()));
    #[cfg(target_os = "macos")]
    guest.add_video(Arc::new(
        rbs_codec_videotoolbox::VideoToolboxDecoderFactory::new(),
    ));
    guest.set_audio(Arc::new(rbs_codec_opus::OpusDecoderFactory));
}

/// The SRT source's network and sound adapters (ADR-0275): the SRT ingest adapter and
/// the platform's AAC decoder. Its live video decoders are the guest's. Without an AAC
/// decoder (Linux) the type is not installed. The ingest adapter's probe opens nothing
/// (ingest-port invariant 2); no socket or thread exists before a source is Active.
fn register_srt_input(a: &mut RecordAdapters) {
    let srt = a.sources.srt_decoding();
    srt.add_ingest(Arc::new(rbs_srt::SrtIngestFactory));
    #[cfg(windows)]
    srt.set_aac(Arc::new(rbs_codec_mf::MfAacDecoderFactory::new()));
    #[cfg(target_os = "macos")]
    srt.set_aac(Arc::new(rbs_codec_audiotoolbox::AacDecoderFactory::new()));
}

/// Video encoders in preference order. Hardware adapters come first; a software
/// adapter is the last resort. The first that probes and opens wins.
fn video_encoder_factories() -> Vec<Arc<dyn VideoEncoderFactory>> {
    let mut factories: Vec<Arc<dyn VideoEncoderFactory>> = Vec::new();
    #[cfg(windows)]
    {
        factories.push(Arc::new(rbs_codec_nvenc::NvencFactory::new()));
        factories.push(Arc::new(rbs_codec_amf::AmfFactory::new()));
        factories.push(Arc::new(rbs_codec_qsv::QsvFactory::new()));
    }
    #[cfg(target_os = "linux")]
    {
        factories.push(Arc::new(rbs_codec_nvenc::NvencFactory::new()));
        factories.push(Arc::new(rbs_codec_amf::AmfFactory::new()));
        factories.push(Arc::new(rbs_codec_qsv::QsvFactory::new()));
        factories.push(Arc::new(rbs_codec_vaapi::VaapiFactory::new()));
    }
    #[cfg(target_os = "macos")]
    {
        factories.push(Arc::new(rbs_codec_videotoolbox::VideoToolboxFactory::new()));
        // Apple's software encoders: a last resort after the hardware adapter.
        factories.push(Arc::new(
            rbs_codec_videotoolbox::VideoToolboxFactory::with_software(),
        ));
    }
    factories
}

/// The reference capture and audio adapters, when asked for and built in.
fn register_demo(
    a: &mut RecordAdapters,
    note: &mut impl FnMut(Result<(), DuplicateAdapter>),
    options: &Options,
) {
    #[cfg(feature = "demo-sources")]
    if options.demo_sources {
        note(
            a.sources
                .register_capture(Arc::new(rbs_capture_test::TestCaptureFactory::new())),
        );
        note(
            a.sources
                .register_audio(Arc::new(rbs_audio_io_test::TestAudioBackend::new())),
        );
    }
    let _ = (a, note, options);
}

/// The platform's input monitor on the engine's clock (ADR-0165 phase 1: macOS and
/// Windows). Constructing it starts nothing; the first pointer filter's subscription
/// does.
fn register_input(a: &mut RecordAdapters, options: &Options) {
    #[cfg(target_os = "macos")]
    if let Some(clock) = &options.master_clock {
        a.sources.set_input(rbs_input::InputMonitor::new(Box::new(
            rbs_input_mac::MacInput::new(Arc::clone(clock)),
        )));
    }
    #[cfg(windows)]
    if let Some(clock) = &options.master_clock {
        a.sources.set_input(rbs_input::InputMonitor::new(Box::new(
            rbs_input_win::WinInput::new(Arc::clone(clock)),
        )));
    }
    let _ = (a, options);
}

/// Whether this platform's input adapter sees shortcut keys (`input.keys`, ADR-0266):
/// Windows and macOS. Lets a window say why a `keys` text shows nothing before any
/// monitor runs.
pub const SEES_KEYS: bool = cfg!(any(windows, target_os = "macos"));

/// The platform's foreground watch for `app-focus` automation rules (ADR-0200
/// decision 7), `None` where there is none. Constructing it starts nothing. The macOS
/// watch reports through AppKit's main loop, so only a root that runs one (the app,
/// not `rbs-cli`) should take it.
pub fn foreground_watch() -> Option<Arc<dyn rbs_input::ForegroundWatch>> {
    #[cfg(target_os = "macos")]
    return Some(Arc::new(rbs_input_mac::MacForeground::new()));
    #[cfg(windows)]
    return Some(Arc::new(rbs_input_win::WinForeground::new()));
    #[allow(unreachable_code)]
    None
}

/// Media decoders in registration order (ADR-0108).
fn media_factories(demo_sources: bool) -> Vec<Arc<dyn MediaDecoderFactory>> {
    // Animated and still images (GIF, APNG, WebP) in pure Rust. First, so it opens the
    // files it recognizes; it refuses the rest.
    let mut factories: Vec<Arc<dyn MediaDecoderFactory>> =
        vec![Arc::new(rbs_media_anim::AnimFactory::new())];
    // Video files through the platform, after the image decoder so an animated image
    // keeps its pure-Rust path.
    #[cfg(windows)]
    factories.push(Arc::new(rbs_media_mf::MfMediaFactory::new()));
    #[cfg(target_os = "macos")]
    factories.push(Arc::new(rbs_media_avf::AvfMediaFactory::new()));
    // Transparent MOV files (QuickTime Animation, PNG) on every platform, after the
    // platform decoders: it opens only what they refuse (ADR-0280 decision 1).
    factories.push(Arc::new(rbs_media_mov::MovFactory::new()));
    // Synthetic demo pattern only when `demo-sources` is built in and requested, so
    // shipping builds return a real decode error for unsupported files.
    #[cfg(feature = "demo-sources")]
    if demo_sources {
        factories.push(Arc::new(rbs_media_decode_test::ScriptFactory::new(
            rbs_media_decode_test::ScriptClip::demo_pattern(),
        )));
    }
    let _ = demo_sources;
    factories
}

#[cfg(test)]
mod tests;

/// The WebRTC pairing factory of this process (ADR-0139). One instance, so the guest
/// share transport registered by [`adapters`] finds the sessions this factory made.
/// Making it opens nothing: no socket or thread exists before a share.
pub fn peer_factory() -> Arc<rbs_peer_str0m::WebRtcPeerFactory> {
    static FACTORY: std::sync::OnceLock<Arc<rbs_peer_str0m::WebRtcPeerFactory>> =
        std::sync::OnceLock::new();
    Arc::clone(FACTORY.get_or_init(|| Arc::new(rbs_peer_str0m::WebRtcPeerFactory::new())))
}

/// The host's pairings whose return media an output may open (ADR-0206). One registry
/// per process: the transport [`adapters`] registers and the host that registers its
/// connected pairings share it. Making it opens nothing.
pub fn return_transports() -> Arc<rbs_peer_str0m::ReturnTransports> {
    static RETURNS: std::sync::OnceLock<Arc<rbs_peer_str0m::ReturnTransports>> =
        std::sync::OnceLock::new();
    Arc::clone(RETURNS.get_or_init(|| Arc::new(rbs_peer_str0m::ReturnTransports::new())))
}

/// The adapter's return switches for the composition root, which wraps them in the
/// host's `ReturnLink` (ADR-0206): the host never names the adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReturnSwitches;

impl ReturnSwitches {
    /// Makes a pairing's return media openable by [`ReturnSwitches::url`].
    pub fn register(&self, id: rbs_peer::SessionId, media: &rbs_peer::MediaHandle) -> bool {
        return_transports().register(id, media)
    }

    /// The URL of the output that sends the return of pairing `id`.
    pub fn url(&self, id: rbs_peer::SessionId) -> String {
        rbs_peer_str0m::return_url(id)
    }

    /// What the guest said it can do: `(headphones, excludes_capture, echo_cancels)`, `None` before
    /// it said anything.
    pub fn peer(&self, media: &rbs_peer::MediaHandle) -> Option<(bool, bool, bool)> {
        rbs_peer_str0m::WebRtcMedia::peer_return_caps(media)
            .map(|c| (c.headphones(), c.excludes_capture(), c.echo_cancels()))
    }

    /// The pairing's check was done or the number authenticated it.
    pub fn authenticated(&self, media: &rbs_peer::MediaHandle) -> bool {
        rbs_peer_str0m::WebRtcMedia::return_authenticated(media)
    }

    /// Turns the return media on or off.
    pub fn set_enabled(&self, media: &rbs_peer::MediaHandle, on: bool) {
        rbs_peer_str0m::WebRtcMedia::set_return_enabled(media, on);
    }

    /// The guest side: the return's receiver of a sharing session, once.
    pub fn receiver(
        &self,
        media: &rbs_peer::MediaHandle,
    ) -> Option<Box<dyn rbs_peer::PeerReceiver>> {
        rbs_peer_str0m::WebRtcMedia::receiver(media)
            .map(|r| Box::new(r) as Box<dyn rbs_peer::PeerReceiver>)
    }

    /// The guest side: what this side can do with a return.
    pub fn set_caps(
        &self,
        media: &rbs_peer::MediaHandle,
        headphones: bool,
        exclude_capture: bool,
        echo_cancel: bool,
    ) {
        let mut flags = 0;
        if headphones {
            flags |= rbs_peer_str0m::compact::CAP_HEADPHONES;
        }
        if exclude_capture {
            flags |= rbs_peer_str0m::compact::CAP_EXCLUDE_CAPTURE;
        }
        if echo_cancel {
            flags |= rbs_peer_str0m::compact::CAP_ECHO_CANCEL;
        }
        rbs_peer_str0m::WebRtcMedia::set_return_caps(media, flags);
    }

    /// The host side: tells the guest whether this RBS records or streams (ADR-0208
    /// rule 9); the adapter sends only a change.
    pub fn set_on_air(&self, media: &rbs_peer::MediaHandle, on_air: OnAir) {
        rbs_peer_str0m::WebRtcMedia::set_on_air(media, on_air);
    }

    /// The guest side: what the host said, `None` before that or from an older host.
    pub fn host_on_air(&self, media: &rbs_peer::MediaHandle) -> Option<OnAir> {
        rbs_peer_str0m::WebRtcMedia::peer_on_air(media)
    }

    /// The host side: the picture limit told to the guest (ADR-0244 decision 2).
    pub fn set_picture_limit(&self, media: &rbs_peer::MediaHandle, limit: PictureLimit) {
        rbs_peer_str0m::WebRtcMedia::set_picture_limit(media, limit);
    }

    /// The guest side: the host's picture limit.
    pub fn picture_limit(&self, media: &rbs_peer::MediaHandle) -> Option<PictureLimit> {
        rbs_peer_str0m::WebRtcMedia::peer_picture_limit(media)
    }

    /// The guest side: what this share sends (ADR-0244 decision 6).
    pub fn set_picture_info(&self, media: &rbs_peer::MediaHandle, info: PictureInfo) {
        rbs_peer_str0m::WebRtcMedia::set_picture_info(media, info);
    }

    /// The host side: what the guest said it sends.
    pub fn peer_picture(&self, media: &rbs_peer::MediaHandle) -> Option<PictureInfo> {
        rbs_peer_str0m::WebRtcMedia::peer_picture_info(media)
    }

    /// The guest side: media bytes the sharing session sent so far.
    pub fn bytes_sent(&self, media: &rbs_peer::MediaHandle) -> Option<u64> {
        rbs_peer_str0m::WebRtcMedia::bytes_sent(media)
    }
}

/// Whether a host records or streams, as it tells its guests (ADR-0208 rule 9).
pub use rbs_peer_str0m::compact::OnAir;

/// The host's picture limit and a guest's picture info on the check channel (ADR-0244).
pub use rbs_peer_str0m::compact::{PictureInfo, PictureLimit};

/// Installs the echo canceller (ADR-0207: sonora's AEC3) for the echo cancellation filter
/// of a guest's microphone. Makes nothing until a filter that uses it is made. The
/// composition root calls it only while the guest feature is on (ADR-0209).
pub fn install_echo_canceller() {
    rbs_audio_filters::echo::install_canceller_factory(Arc::new(rbs_aec_sonora::SonoraAecFactory));
}
