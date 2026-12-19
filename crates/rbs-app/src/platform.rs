//! The platform's adapters for the app: the shared list in `rbs-platform` (ADR-0160),
//! which `rbs-cli` uses too. Order is preference: a registry tries hardware adapters
//! first, then registration order.

use rbs_record::RecordAdapters;

pub use rbs_platform::VirtualCamera;

/// The `Studio.platform` code of the windows: 0 macOS, 1 Windows, 2 elsewhere.
pub const fn ui_code() -> i32 {
    if cfg!(target_os = "macos") {
        0
    } else if cfg!(windows) {
        1
    } else {
        2
    }
}

/// Every adapter this build has for the platform, not probed yet. Registration errors
/// (a duplicate id) are returned as messages; they mean a bug in the list.
/// `RBS_DEMO_SOURCES=1` adds the reference adapters in builds with `demo-sources`.
pub fn adapters() -> (RecordAdapters, Vec<String>) {
    registered(rbs_platform::Options::default())
}

/// [`adapters`] plus the platform's input monitor stamping on `clock`, which must be
/// the clock the engine runs on (`rbs_engine::Engine::with_clock`), so pointer and
/// frame times share one clock (ADR-0165).
pub fn adapters_on(
    clock: std::sync::Arc<dyn rbs_core::time::Clock>,
) -> (RecordAdapters, Vec<String>) {
    registered(rbs_platform::Options::default().with_master_clock(clock))
}

/// Tells the settings the system's user folders before profiles load: on Windows the
/// Videos known folder, the default recording folder even when the user moved it.
pub fn note_user_folders() {
    if let Some(videos) = crate::shell::current().videos_folder() {
        crate::record_profile::set_videos_folder(videos);
    }
}

/// The thread class policy of this process: the engine's workers and the guest
/// threads (pairing, guest worker, return playback) use the same one (ADR-0030,
/// ADR-0243 decision 2).
pub fn thread_policy() -> std::sync::Arc<dyn rbs_core::thread::ThreadPolicy> {
    static POLICY: std::sync::OnceLock<std::sync::Arc<rbs_thread_os::OsThreadPolicy>> =
        std::sync::OnceLock::new();
    POLICY
        .get_or_init(|| std::sync::Arc::new(rbs_thread_os::OsThreadPolicy::new()))
        .clone()
}

fn registered(options: rbs_platform::Options) -> (RecordAdapters, Vec<String>) {
    let demo = std::env::var_os("RBS_DEMO_SOURCES").is_some_and(|v| v == "1");
    let mut registered = rbs_platform::adapters(&options.with_demo_sources(demo));
    registered
        .adapters
        .sources
        .guest_decoding()
        .set_thread_policy(thread_policy());
    registered
        .adapters
        .sources
        .register_ndi(std::sync::Arc::new(crate::ndi_tree::RunnerNdiTree::new(
            crate::ndi_tree::resolve_runner(),
        )));
    // A person mask backend this computer can run (ADR-0179 decision 7): served to
    // filters, so Add filter and `filter.types` both offer Background removal. The
    // backends are installed first (`segment::install`); before that none is served.
    if rbs_filters_segment::available() {
        registered
            .adapters
            .sources
            .add_serves(rbs_filters::Needs::PERSON_MASK);
    }
    (registered.adapters, registered.errors)
}

/// Fills the studio host's adapter seams (ADR-0159 decision 4): what the host would
/// otherwise name an adapter or an OS binding for.
pub fn host_seams(config: &mut crate::studio_host::HostConfig) {
    config.system_probe = Some(crate::system_probe::factory());
    // `app-focus` automation rules (ADR-0200 decision 7); started only while one runs.
    config.foreground = rbs_platform::foreground_watch();
    config.os_version = crate::system_probe::os_version();
    config.system = crate::system_probe::system_facts();
    config.chapters = Some(std::sync::Arc::new(crate::chapters::MatroskaChapters));
    // The cursor layer's worker in the background class (ADR-0247 decision 9).
    config.thread_policy = Some(crate::studio_host::ThreadPolicyHandle(thread_policy()));
    config.main_display = Some(main_display);
    config.browser = Some(std::sync::Arc::new(
        crate::browser_tree::RunnerTrees::resolved(),
    ));
    config.guests = crate::guest_feature::enabled();
    if config.guests {
        rbs_platform::install_echo_canceller();
    }
    let peers = rbs_platform::peer_factory();
    // Pairing threads in the Responsive class (ADR-0243 decision 2); set once.
    peers.set_thread_policy(thread_policy());
    config.peers = Some(crate::studio_host::PeerFactoryHandle(peers));
    config.return_link = Some(std::sync::Arc::new(ReturnSwitches(
        rbs_platform::ReturnSwitches,
    )));
}

/// The guest return feed's switches (ADR-0206), from the platform's adapter to the
/// host's seam.
#[derive(Debug)]
struct ReturnSwitches(rbs_platform::ReturnSwitches);

impl crate::studio_host::guest_return::ReturnLink for ReturnSwitches {
    fn register(
        &self,
        id: crate::studio_host::guest_return::SessionId,
        media: &crate::studio_host::guest_return::MediaHandle,
    ) -> bool {
        self.0.register(id, media)
    }

    fn url(&self, id: crate::studio_host::guest_return::SessionId) -> String {
        self.0.url(id)
    }

    fn peer(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
    ) -> Option<crate::studio_host::guest_return::ReturnPeer> {
        self.0
            .peer(media)
            .map(|(headphones, exclude_capture, echo_cancel)| {
                crate::studio_host::guest_return::ReturnPeer {
                    headphones,
                    echo_cancel,
                    exclude_capture,
                }
            })
    }

    fn authenticated(&self, media: &crate::studio_host::guest_return::MediaHandle) -> bool {
        self.0.authenticated(media)
    }

    fn set_enabled(&self, media: &crate::studio_host::guest_return::MediaHandle, on: bool) {
        self.0.set_enabled(media, on);
    }

    fn receiver(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
    ) -> Option<Box<dyn crate::studio_host::guest_return::PeerReceiver>> {
        self.0.receiver(media)
    }

    fn set_caps(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
        caps: crate::studio_host::guest_return::ReturnPeer,
    ) {
        self.0.set_caps(
            media,
            caps.headphones,
            caps.exclude_capture,
            caps.echo_cancel,
        );
    }

    fn set_on_air(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
        on_air: crate::studio_host::guest_return::HostOnAir,
    ) {
        use crate::studio_host::guest_return::HostOnAir;
        self.0.set_on_air(
            media,
            match on_air {
                HostOnAir::None => rbs_platform::OnAir::None,
                HostOnAir::Recording => rbs_platform::OnAir::Recording,
                HostOnAir::Live => rbs_platform::OnAir::Live,
            },
        );
    }

    fn host_on_air(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
    ) -> Option<crate::studio_host::guest_return::HostOnAir> {
        use crate::studio_host::guest_return::HostOnAir;
        self.0.host_on_air(media).map(|o| match o {
            rbs_platform::OnAir::None => HostOnAir::None,
            rbs_platform::OnAir::Recording => HostOnAir::Recording,
            rbs_platform::OnAir::Live => HostOnAir::Live,
        })
    }

    fn set_picture_limit(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
        limit: crate::studio_host::guest_return::PictureLimit,
    ) {
        let side = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        let limit = rbs_platform::PictureLimit {
            width: side(limit.width),
            height: side(limit.height),
            fps: u8::try_from(limit.fps).unwrap_or(u8::MAX),
        };
        // Out-of-range values are never sent (the guest would read them as none).
        if limit.valid() {
            self.0.set_picture_limit(media, limit);
        }
    }

    fn picture_limit(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
    ) -> Option<crate::studio_host::guest_return::PictureLimit> {
        self.0
            .picture_limit(media)
            .map(|l| crate::studio_host::guest_return::PictureLimit {
                width: u32::from(l.width),
                height: u32::from(l.height),
                fps: u32::from(l.fps),
            })
    }

    fn set_picture_info(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
        info: crate::studio_host::guest_return::PictureInfo,
    ) {
        let v = |x: u32| u16::try_from(x).unwrap_or(u16::MAX);
        let info = rbs_platform::PictureInfo {
            width: v(info.width),
            height: v(info.height),
            fps_num: v(info.fps_num),
            fps_den: v(info.fps_den),
            kbps: v(info.kbps.max(1)),
        };
        if info.valid() {
            self.0.set_picture_info(media, info);
        }
    }

    fn peer_picture(
        &self,
        media: &crate::studio_host::guest_return::MediaHandle,
    ) -> Option<crate::studio_host::guest_return::PictureInfo> {
        self.0
            .peer_picture(media)
            .map(|i| crate::studio_host::guest_return::PictureInfo {
                width: u32::from(i.width),
                height: u32::from(i.height),
                fps_num: u32::from(i.fps_num),
                fps_den: u32::from(i.fps_den),
                kbps: u32::from(i.kbps),
            })
    }

    fn bytes_sent(&self, media: &crate::studio_host::guest_return::MediaHandle) -> Option<u64> {
        self.0.bytes_sent(media)
    }
}

/// The Core Graphics framebuffer and point width; it does not list screen targets.
#[cfg(target_os = "macos")]
fn main_display(_: &rbs_sources::SourceTypes) -> Option<crate::studio_host::MainDisplay> {
    rbs_capture_sck::main_display().map(|(width, height, scale)| crate::studio_host::MainDisplay {
        size: (width, height),
        scale,
    })
}

#[cfg(not(target_os = "macos"))]
use crate::studio_host::display_from_default_screen as main_display;

/// The virtual camera adapter of this platform, or why there is none, in the words
/// Settings › Virtual camera shows. `config` is the RBS settings folder, where the
/// camera's symbolic link is kept in the file `rbs-cli vcam` uses too.
pub fn virtual_camera(config: &std::path::Path) -> Result<VirtualCamera, String> {
    rbs_platform::virtual_camera(config).map_err(|why| match why {
        rbs_platform::VcamUnavailable::NotOnThisPlatform if cfg!(target_os = "macos") => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_available_on_macos_yet())
        }
        _ => rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_available_on_linux_yet()),
    })
}
