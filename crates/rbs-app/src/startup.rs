//! Main-window startup helpers split out of `main.rs::run`: Slint backend selection,
//! `App`/`Ctx` construction, and main-window callback wiring.

use super::*;

pub(crate) fn select_slint_backend() -> Result<(), Box<dyn std::error::Error>> {
    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia".into())
        .with_winit_window_attributes_hook(projector::attributes);
    // Skia on Direct3D 12 (ADR-0022 decision 1). Left to choose, wgpu takes the Vulkan
    // adapter it lists first, which Skia is not built for on Windows, and Slint falls
    // back to its CPU surface: the whole window drawn on the CPU and no rendering
    // notifier, so the preview layer stops following popups (ADR-0054).
    #[cfg(windows)]
    let selector = selector.require_d3d();
    selector.select()?;
    Ok(())
}

pub(crate) struct StartupParts {
    pub(crate) config: PathBuf,
    pub(crate) studio_config: PathBuf,
    pub(crate) second_copy: bool,
    pub(crate) browser_profiles_dir: Option<PathBuf>,
    pub(crate) session: LayoutSession,
    pub(crate) store: WorkspaceStore,
    pub(crate) look: Option<look::Look>,
    pub(crate) density: rbs_ui::tokens::Density,
    pub(crate) error: Option<UiError>,
    pub(crate) bg: background::AppSettings,
    pub(crate) vcam: vcam_page::Camera,
    pub(crate) replay: replay_page::Replay,
    pub(crate) demo_live: bool,
    pub(crate) user: rbs_app::user_session::UserSession,
    pub(crate) first_canvas: (rbs_core::media::Size, rbs_core::timing::FrameRate),
}

pub(crate) fn build_ctx(
    main: &MainWindow,
    main_models: DockModels,
    keys: &std::sync::Arc<dyn rbs_app::stream_key::KeyStore>,
    parts: StartupParts,
) -> Ctx {
    let error_generation = i32::from(parts.error.is_some());
    let mut studio = studio_ui::StudioUi::new(
        &parts.studio_config,
        keys.as_ref(),
        parts.user,
        parts.first_canvas,
    );
    studio.warn_silent = parts.bg.warn_silent;
    studio.problems.shown = parts.bg.show_problems;
    crate::automation_page::set(parts.bg.automation);
    studio.set_token_keys(keys.clone());
    let app = App {
        theme_choices: RefCell::new(None),
        session: parts.session,
        store: parts.store,
        config: parts.config,
        second_copy: parts.second_copy,
        browser_profiles_dir: parts.browser_profiles_dir,
        workspaces: Vec::new(),
        main: main.clone_strong(),
        main_models,
        panels_model: Rc::new(VecModel::default()),
        workspaces_model: Rc::new(VecModel::default()),
        floats: Vec::new(),
        areas: Vec::new(),
        main_origin: (0.0, 0.0),
        drag_group: None,
        drop_guide: None,
        maximized: None,
        reveal: None,
        dismiss_flyout: false,
        next_group: 0,
        toast: None,
        toast_serial: 0,
        error: parts.error,
        error_generation,
        reload_themes: false,
        select_theme: None,
        select_density: None,
        density: parts.density,
        open_settings: None,
        encoders_asked: false,
        settings_section: SECTION_GENERAL,
        settings_found: Vec::new(),
        first_run_access: None,
        open_source_settings: None,
        open_attributes: None,
        open_app_menu: false,
        open_obs_import: false,
        open_guest: None,
        open_vertical: false,
        ask_name: None,
        name_for: None,
        run_origin: None,
        picker_host: None,
        save_due: false,
        host_projectors: Vec::new(),
        host_view_size: [1280, 720],
        sections_shown: Vec::new(),
        sections_rev: 0,
        sections_windows: 0,
        exiting: false,
        hidden: false,
        meters_ui: meters_ui::Readers::default(),
        bg: parts.bg,
        capture_applied: (false, usize::MAX),
        capture_retry: None,
        preview_endpoint: None,
        scene_preview_endpoint: None,
        vertical_preview_endpoint: None,
        vertical_picture_sent: pictures_ui::Sent::default(),
        bg_state: background::LiveState::default(),
        #[cfg(windows)]
        tray: None,
        settings: None,
        source_settings: None,
        source_settings_fit: SourceSettingsFit::default(),
        sync_measure: None,
        obs_import: None,
        guest: None,
        attributes: None,
        menus: MenuModels::default(),
        toolbar_model: Rc::new(VecModel::default()),
        edge_tab_models: Default::default(),
        live_dests_model: Rc::new(VecModel::default()),
        toolbar_end_model: Rc::new(VecModel::default()),
        toolbar_fixed_model: Rc::new(VecModel::default()),
        confirm_end: false,
        confirm_end_all: false,
        confirm_end_vertical: false,
        confirm_silent: None,
        vertical_left: None,
        vcam: parts.vcam,
        replay: parts.replay,
        demo_since: parts.demo_live.then(Instant::now),
        studio,
    };
    app.attach_shell_models(main.global::<Shell>());
    Ctx {
        look: Rc::new(RefCell::new(parts.look)),
        page: Rc::default(),
        keys: Rc::default(),
        app: Rc::new(RefCell::new(app)),
        queue: Rc::new(RefCell::new(Vec::new())),
        pending: Rc::new(Cell::new(false)),
        save_timer: Rc::new(slint::Timer::default()),
        meter_timer: Rc::new(slint::Timer::default()),
        live_timer: Rc::new(slint::Timer::default()),
        held_stats: Rc::new(Cell::new(None)),
    }
}

pub(crate) fn install_main_window_handlers(main: &MainWindow, ctx: &Ctx) {
    install(&main.global::<Shell>(), ctx);
    replay_page::install(&main.global::<ReplayBuffer>(), ctx);
    install_menus(&main.global::<Menus>(), ctx);
    install_context_menus(main, ctx, None);
    {
        let c = ctx.clone();
        projector::install(move |e| c.update(move |app| app.projector_event(e)));
    }
    {
        let c = ctx.clone();
        interact::install(move |e| {
            c.update(move |app| match e {
                interact::Event::Close(source) => {
                    interact::close(source);
                    app.studio.send(studio_host::Command::CloseInteract(source));
                }
                interact::Event::Input(source, event) => app.studio.call_as(
                    interact::api_input::call(source, event),
                    studio_host::ApiReply::Quiet,
                ),
                interact::Event::OpenEngine => {
                    app.studio.open_add_on = Some(rbs_app::add_ons::BROWSER_ENGINE.to_owned());
                }
            });
        });
    }
    install_picker(&main.global::<Overlays>(), ctx);
    install_name_prompt(&main.global::<Overlays>(), ctx);
    install_vertical_prompt(&main.global::<Overlays>(), ctx);
    first_run::install(&main.global::<Overlays>(), ctx);
    permissions_page::install_first_run(&main.global::<Overlays>(), ctx);
    // A new install asks once how to start (ADR-0113 decision 5).
    if ctx.app.borrow().bg.first_run_done == Some(false) {
        main.global::<Overlays>().set_first_run_open(true);
    }
    install_app_menu(&main.global::<AppMenus>(), ctx);
    shortcuts_page::install_press(&main.global::<Shortcuts>(), ctx);
    install_studio(&main.globals(), ctx);
    studio_start::install(&main.globals(), ctx);
    crate::problem_ui::install(&main.globals(), ctx);
    meters_ui::install(main, ctx);
    install_sections(&main.global::<Sections>(), ctx);
    crate::browser_panel_ui::install(&main.global::<BrowserPanels>(), ctx);
    {
        let c = ctx.clone();
        crate::browser_panel_ui::set_input(move |id, event| {
            let call = crate::interact::api_input::panel_call(id, event);
            // Input is not worth a full sync: sent at once when the app is free.
            match c.app.try_borrow() {
                Ok(app) => app.studio.call_as(call, studio_host::ApiReply::Quiet),
                Err(_) => c.update(move |app| {
                    app.studio.call_as(call, studio_host::ApiReply::Quiet);
                }),
            }
        });
    }
    install_experience(&main.global::<Experience>());
    // The stored language, now that the UI toolkit runs (ADR-0273 decision 6).
    crate::language_page::start(&mut ctx.app.borrow_mut());

    // Closing the main window quits, or hides every window and keeps running
    // (ADR-0056 decision 3). Floating windows close or hide with it; neither is a
    // layout change.
    {
        let ctx = ctx.clone();
        entry::on_close_requested(main.window(), move || ctx.request(Request::Close));
    }
    {
        let ctx = ctx.clone();
        main.global::<Shell>().on_close_main(move || {
            entry::guard(|| {
                let _ = ctx.request(Request::Close);
            });
        });
    }
    {
        let ctx = ctx.clone();
        main.global::<Shell>().on_background_notice_ok(move || {
            entry::guard(|| {
                if let Ok(mut app) = ctx.app.try_borrow_mut() {
                    app.bg.background_notice_shown = true;
                    if let Err(e) = background::save(&app.config, &app.bg) {
                        rbs_core::info!(Area::App, "app.toml: {e}");
                    }
                    ctx.hide_all(&mut app);
                }
            });
        });
    }
    let c = ctx.clone(); // Full screen changes sync the menus (ADR-0180 decision 5).
    title_bar::install_handlers(main, move || c.update(|_| {}));
    {
        let ctx = ctx.clone();
        main.global::<Shell>().on_quit_keep(move || {
            entry::guard(|| {
                if let Ok(app) = ctx.app.try_borrow() {
                    let shell = app.main.global::<Shell>();
                    // Wait on the cursor layer's question: quit once it is done.
                    if shell.get_quit_ending() == crate::quit::LAYER_ENDING {
                        crate::quit::wait_for_layer();
                    }
                    shell.set_quit_confirm(false);
                }
            });
        });
    }
    {
        // Quitting ends what runs: the studio host's shutdown ends the stream and closes
        // the recording cleanly (ADR-0156).
        let ctx = ctx.clone();
        main.global::<Shell>().on_quit_end_live(move || {
            entry::guard(|| {
                if !quitting()
                    && let Ok(mut app) = ctx.app.try_borrow_mut()
                {
                    ctx.begin_quit(&mut app);
                }
            });
        });
    }
}

/// Logs the graphics API Slint renders with.
#[cfg(any(target_os = "macos", windows))]
pub(crate) fn log_graphics_api(api: &slint::GraphicsAPI<'_>) {
    let name = match api {
        slint::GraphicsAPI::NativeOpenGL { .. } => "OpenGL",
        // Windows asks for Direct3D only (see `run`).
        slint::GraphicsAPI::WGPU30 { .. } if cfg!(windows) => "wgpu on Direct3D 12",
        slint::GraphicsAPI::WGPU30 { .. } => "wgpu",
        _ => "another graphics API",
    };
    rbs_core::debug!(rbs_core::log::Area::Ui, "ui: Slint renders with {name}");
}
