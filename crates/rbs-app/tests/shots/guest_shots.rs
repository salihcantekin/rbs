//! Screenshots of the guest window (ADR-0139 phase 1d), Dark, for the owner's
//! approval of the visual change (CLAUDE.md rule 16). It writes raw RGBA files to
//! `RBS_SHOTS_DIR` with Skia's real pixels; it is not a check, so it is ignored and run
//! by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test guest_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app::guest_view::{Flow, Session, State, Status};
use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{GuestWindow, ProjectorWindow, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

const CODE: &str = "rbs-guest:1:eJyVVNtu2zAMfZ98BUH0JUBQSL5E8h5aZEA3rFvRDtsDJFmODQiSDcmo87f9j3zRSGRb0CIdZlJH5CHhy8sXV3lmGm4BpR9dKwXrC8bZ0o1pQqy3AqxD";

fn strings(v: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter()
            .map(|s| SharedString::from(s.as_str()))
            .collect::<Vec<_>>(),
    ))
}

/// Pushes what `guest_view` computes for a flow and a status into the window.
fn fill(w: &GuestWindow, flow: Flow, state: State, problem: &str, lan: u8) {
    let words: Vec<String> = ["amber", "velvet", "harbor", "quartz", "meadow", "lantern"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let status = Status {
        state,
        phrase: words.clone(),
        reason: (state == State::Failed).then(|| "guest_unreachable".to_string()),
        expires_in_s: Some(462),
    };
    let v = if lan == 3 {
        Session::new(flow).choosing().view()
    } else if lan == 0 {
        rbs_app::guest_view::view(flow, &status)
    } else {
        rbs_app::guest_view::view_lan(flow, &status, lan == 2)
    };
    let _ = Session::new(flow);
    w.set_sharing(flow == Flow::Share);
    w.set_page(v.page.index());
    w.set_heading(v.title.as_str().into());
    w.set_hint(v.hint.as_str().into());
    let marks: Vec<i32> = v.steps.iter().map(|m| m.index()).collect();
    w.set_steps(ModelRc::new(VecModel::from(marks)));
    w.set_badge(v.badge.as_str().into());
    w.set_tone(v.tone);
    w.set_expires(v.expires.as_str().into());
    w.set_failure(v.failure.as_str().into());
    w.set_code(
        if lan == 1 && flow == Flow::Share {
            "482 913"
        } else {
            CODE
        }
        .into(),
    );
    w.set_code_ready(v.code_ready || (lan != 0 && flow == Flow::Share));
    w.set_paste_enabled(v.paste_enabled);
    w.set_words_top(strings(&words[..3]));
    w.set_words_bottom(strings(&words[3..]));
    w.set_problem(problem.into());
}

macro_rules! tokens {
    ($w:expr, $file:expr, $base:expr) => {{
        let theme = $file
            .resolve(&ThemeBody::new($base))
            .expect("the theme resolves");
        let s = slot(&theme, "").expect("a slot");
        apply_tokens(
            &$w.global::<Theme>(),
            &$w.global::<Tokens>(),
            $file,
            [s.clone(), s],
        )
        .expect("the tokens apply");
    }};
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn guest_screenshots() {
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
    let shots: [(&str, Flow, State, &str, u8); 13] = [
        ("share-invite", Flow::Share, State::WaitingForAnswer, "", 0),
        (
            "share-bad-answer",
            Flow::Share,
            State::WaitingForAnswer,
            "That code belongs to another invite.",
            0,
        ),
        ("share-compare", Flow::Share, State::CheckPhrase, "", 0),
        ("share-live", Flow::Share, State::Live, "", 0),
        ("share-failed", Flow::Share, State::Failed, "", 0),
        ("host-invite", Flow::Host, State::Gathering, "", 0),
        ("host-answer", Flow::Host, State::Connecting, "", 0),
        ("host-compare", Flow::Host, State::CheckPhrase, "", 0),
        ("host-live", Flow::Host, State::Live, "", 0),
        ("share-number", Flow::Share, State::WaitingForAnswer, "", 1),
        ("host-number-entry", Flow::Host, State::Gathering, "", 1),
        ("share-choose", Flow::Share, State::Gathering, "", 3),
        ("host-number-progress", Flow::Host, State::Pairing, "", 2),
    ];
    for (base, b) in [(Base::Dark, "dark")] {
        for (name, flow, state, problem, lan) in shots {
            let w = GuestWindow::new().expect("the window");
            tokens!(w, &file, base);
            fill(&w, flow, state, problem, lan);
            w.show().expect("show");
            let px = w.window().take_snapshot().expect("a snapshot");
            let path = dir.join(format!("{name}-{b}-{}x{}.rgba", px.width(), px.height()));
            std::fs::write(path, px.as_bytes()).expect("written");
            w.hide().expect("hide");
        }
        // What the user typed or pasted: six digits in the number's big type, a long
        // code over several lines.
        for (name, flow, pasted) in [
            ("host-number-typed", Flow::Host, "482913"),
            ("host-invite-pasted", Flow::Host, CODE),
            ("share-answer-pasted", Flow::Share, CODE),
        ] {
            let w = GuestWindow::new().expect("the window");
            tokens!(w, &file, base);
            let (state, lan) = match flow {
                Flow::Host => (State::Gathering, 1),
                Flow::Share => (State::WaitingForAnswer, 0),
            };
            fill(&w, flow, state, "", lan);
            w.set_pasted(pasted.into());
            w.show().expect("show");
            let px = w.window().take_snapshot().expect("a snapshot");
            let path = dir.join(format!("{name}-{b}-{}x{}.rgba", px.width(), px.height()));
            std::fs::write(path, px.as_bytes()).expect("written");
            w.hide().expect("hide");
        }
        // The Host view's control strip (ADR-0233 decision 2): the host's picture is a
        // native layer above it, black here.
        for (name, on, leave) in [
            ("call-window-waiting", false, false),
            ("call-window-self-view-on", true, false),
            ("call-window-leave-confirm", false, true),
        ] {
            let w = ProjectorWindow::new().expect("the window");
            tokens!(w, &file, base);
            w.set_call(true);
            w.set_self_view(on);
            w.set_waiting(!on && !leave);
            w.set_confirm_leave(leave);
            w.window().set_size(slint::LogicalSize::new(640.0, 416.0));
            w.show().expect("show");
            let px = w.window().take_snapshot().expect("a snapshot");
            let path = dir.join(format!("{name}-{b}-{}x{}.rgba", px.width(), px.height()));
            std::fs::write(path, px.as_bytes()).expect("written");
            w.hide().expect("hide");
        }
    }
}
