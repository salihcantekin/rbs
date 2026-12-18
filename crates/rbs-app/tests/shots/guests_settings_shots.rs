//! Screenshots of Settings › Guests in Dark and Light for the owner's approval
//! (CLAUDE.md rule 16). Raw RGBA files go to `RBS_SHOTS_DIR` with Skia's real pixels; this
//! is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test guests_settings_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, GuestReturnSourceData, GuestRowData, MainWindow, SettingsWindow, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn guests_settings_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().unwrap();
    for (base, b) in [(Base::Dark, "dark")] {
        for (name, sharing, on) in [
            ("idle", false, false),
            ("sharing", true, false),
            ("return", true, true),
        ] {
            // The return rows with Chosen sources and Send my picture (ADR-0206).
            let w = SettingsWindow::new().expect("the settings window");
            let resolved = file.resolve(&ThemeBody::new(base)).expect("resolves");
            let s = slot(&resolved, "").expect("a slot");
            apply_tokens(
                &w.global::<Theme>(),
                &w.global::<Tokens>(),
                &file,
                [s.clone(), s],
            )
            .expect("the tokens apply");
            let labels: Vec<SharedString> = rbs_app::guest_settings::lifetime_labels()
                .into_iter()
                .map(Into::into)
                .collect();
            w.set_guest_lifetimes(ModelRc::new(VecModel::from(labels)));
            w.set_guest_sharing(sharing);
            w.set_guest_share_text(if sharing {
                "Sharing the program with one guest.".into()
            } else {
                "Not sharing.".into()
            });
            w.set_guest_share_state(if sharing { "Live".into() } else { "".into() });
            w.set_guest_host_picture(sharing);
            w.set_guest_host_air(if sharing {
                "The host is recording.".into()
            } else {
                "".into()
            });
            w.set_guest_headphones(if on { 1 } else { -1 });
            w.set_guest_feed_text(if on {
                "Echo cancellation was added to 2 microphones. Remove it from a microphone's Filters if you do not want it.".into()
            } else {
                "".into()
            });
            w.set_guest_feed_devices(ModelRc::new(VecModel::from(vec![
                SharedString::from("System default"),
                SharedString::from("MacBook Pro Speakers"),
            ])));
            w.set_guest_feed_delays(ModelRc::new(VecModel::from(vec![
                SharedString::from("40 ms"),
                SharedString::from("60 ms"),
                SharedString::from("100 ms"),
                SharedString::from("200 ms"),
            ])));
            let live = GuestRowData {
                source: 4,
                name: "Guest 1".into(),
                detail: "1280×720".into(),
                state: "Live".into(),
                tone: 1,
                can_pair: false,
                can_return: true,
                return_on: on,
                return_what: 1,
                return_help: if on {
                    "".into()
                } else {
                    "This guest has not said whether they use headphones.".into()
                },
                return_picture: on,
                return_sources: ModelRc::new(VecModel::from(vec![
                    GuestReturnSourceData {
                        source: 1,
                        name: "Microphone".into(),
                        on: true,
                    },
                    GuestReturnSourceData {
                        source: 2,
                        name: "Desktop audio".into(),
                        on: false,
                    },
                    GuestReturnSourceData {
                        source: 3,
                        name: "Music".into(),
                        on: true,
                    },
                ])),
            };
            w.set_guest_return_guests(ModelRc::new(VecModel::from(vec![live])));
            w.set_guests(ModelRc::new(VecModel::from(vec![
                GuestRowData {
                    source: 4,
                    name: "Guest 1".into(),
                    detail: "1280×720".into(),
                    state: "Live".into(),
                    tone: 1,
                    can_pair: false,
                    can_return: true,
                    return_on: false,
                    return_what: 0,
                    return_help: "".into(),
                    return_picture: false,
                    return_sources: ModelRc::default(),
                },
                GuestRowData {
                    source: 5,
                    name: "Guest 2".into(),
                    detail: "The connection was lost. Start again to get new codes.".into(),
                    state: "Not connected".into(),
                    tone: 0,
                    can_pair: true,
                    can_return: false,
                    return_on: false,
                    return_what: 0,
                    return_help: "".into(),
                    return_picture: false,
                    return_sources: ModelRc::default(),
                },
            ])));
            w.set_guest_can_add(true);
            w.global::<Experience>().set_guests(true);
            w.set_section(14);
            w.window().set_size(slint::LogicalSize::new(960.0, 1700.0));
            w.show().expect("show");
            let px = w.window().take_snapshot().expect("a snapshot");
            let path = dir.join(format!(
                "guests-{name}-{b}-{}x{}.rgba",
                px.width(),
                px.height()
            ));
            std::fs::write(path, px.as_bytes()).expect("written");
            w.hide().expect("hide");
        }
        // The status bar with the guest chip.
        let w = MainWindow::new().expect("the main window");
        let resolved = file.resolve(&ThemeBody::new(base)).expect("resolves");
        let slot = slot(&resolved, "").expect("a slot");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [slot.clone(), slot],
        )
        .expect("the tokens apply");
        let bar = rbs_app::status_bar_view::BarView::install(&w);
        let chip = rbs_ui::status_bar::StatusItem::new(
            "guests",
            rbs_ui::status_bar::Class::Control,
            "Sharing to 1 guest · 720p · 2.5 Mbit/s",
        )
        .icon("link")
        .actionable(true);
        bar.set("guests", Some(chip));
        bar.flush();
        w.window().set_size(slint::LogicalSize::new(1280.0, 720.0));
        w.show().expect("show");
        let _ = w.window().take_snapshot(); // a first frame lays the bar out
        slint::platform::update_timers_and_animations(); // the chip is placed
        let px = w.window().take_snapshot().expect("a snapshot");
        let path = dir.join(format!(
            "guests-statusbar-{b}-{}x{}.rgba",
            px.width(),
            px.height()
        ));
        std::fs::write(path, px.as_bytes()).expect("written");
        w.hide().expect("hide");
    }
}

/// Settings › Guests in a window shorter than the page, with the rows arriving after
/// the page shows (as the app's refresh does) and scrolled to the end: the last card
/// must show whole.
#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn guests_settings_scrolled_screenshot() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    let _ = slint::platform::set_platform(Box::new(backend));
    let file = TokenFile::built_in().unwrap();
    let w = SettingsWindow::new().expect("the settings window");
    let resolved = file.resolve(&ThemeBody::new(Base::Dark)).expect("resolves");
    let s = slot(&resolved, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    w.global::<Experience>().set_guests(true);
    w.global::<Experience>().set_expert(true);
    w.set_section(14);
    w.set_guest_headphones(-1);
    w.window().set_size(slint::LogicalSize::new(928.0, 708.0));
    w.show().expect("show");
    let _ = w.window().take_snapshot();
    // The rows arrive after the page shows.
    w.set_guest_headphones(1);
    let lifetimes: Vec<SharedString> = rbs_app::guest_settings::lifetime_labels()
        .into_iter()
        .map(Into::into)
        .collect();
    w.set_guest_lifetimes(ModelRc::new(VecModel::from(lifetimes)));
    let row = |source: i32, name: &str, on: bool| GuestRowData {
        source,
        name: name.into(),
        detail: "1280×720".into(),
        state: "Live".into(),
        tone: 1,
        can_pair: false,
        can_return: true,
        return_on: on,
        return_what: 0,
        return_help: "".into(),
        return_picture: on,
        return_sources: ModelRc::default(),
    };
    let mut lost = row(15, "Guest 15", false);
    lost.detail = "".into();
    lost.state = "Not connected".into();
    lost.tone = 0;
    lost.can_pair = true;
    lost.can_return = false;
    w.set_guests(ModelRc::new(VecModel::from(vec![lost])));
    w.set_guest_can_add(true);
    let _ = w.window().take_snapshot();
    for _ in 0..60 {
        w.window()
            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(600.0, 400.0),
                delta_x: 0.0,
                delta_y: -200.0,
            });
    }
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!(
        "guests-scrolled-dark-{}x{}.rgba",
        px.width(),
        px.height()
    ));
    std::fs::write(path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}
