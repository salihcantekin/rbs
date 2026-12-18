//! Screenshots of a group's Properties with ADR-0272's rows (eye, lock and Remove
//! beside the name, Flip and rotate, Opacity, Show and hide), a member selected alone
//! whose group has its own Show and hide, and a scrolling group, in Dark, for the
//! owner's approval (CLAUDE.md rule 16). Raw RGBA files go to `RBS_SHOTS_DIR`; this is
//! not a check, so it is ignored.

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, GroupPropsData, PropertiesProbe, Sections, SourceData, Sources, Studio, Theme,
    Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

fn member(styled: bool) -> SourceData {
    SourceData {
        id: 7,
        item_id: 7,
        name: "Lower third name".into(),
        kind: "Text".into(),
        icon: "text".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        w: 900.0,
        h: 120.0,
        pic_w: 900,
        pic_h: 120,
        grouped: true,
        group_id: 3,
        group_name: "Lower third".into(),
        group_styled: styled,
        show_in_kind: 1,
        show_in_ms: 300,
        ..Default::default()
    }
}

fn group(scrolls: bool) -> GroupPropsData {
    GroupPropsData {
        anchor: 7,
        rev: 1,
        group: 3,
        name: "Lower third".into(),
        opacity: 0.85,
        style_why: i32::from(scrolls),
        show_in_kind: if scrolls { 0 } else { 2 },
        show_in_ms: if scrolls { 0 } else { 400 },
        show_in_dir: 2,
        show_in_ease: 3,
        show_out_kind: if scrolls { 0 } else { 2 },
        show_out_ms: if scrolls { 0 } else { 400 },
        show_out_dir: 3,
        show_out_ease: 3,
        x: 80.0,
        y: 860.0,
        w: 1100.0,
        h: 160.0,
        show_for_ms: 8000,
        show_why: 1,
        scroll_on: scrolls,
        scroll_speed: 120.0,
        scroll_why: if scrolls { 0 } else { 3 },
        ..Default::default()
    }
}

fn shot(
    file: &TokenFile,
    name: &str,
    open: &'static [&'static str],
    groups: Vec<GroupPropsData>,
    styled: bool,
    dir: &std::path::Path,
) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = PropertiesProbe::new().expect("the probe window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    w.global::<Sections>()
        .on_closed(move |id, _| !open.contains(&id.as_str()));
    w.global::<Experience>().set_expert(false);
    let st = w.global::<Studio>();
    st.set_show_motion_options(strings(&["Cut", "Fade", "Slide", "Zoom"]));
    st.set_show_motion_slide(2);
    st.set_swipe_direction_options(strings(&["Left", "Right", "Up", "Down"]));
    st.set_easing_options(strings(&["Linear", "Ease in", "Ease out", "Ease in-out"]));
    st.set_scroll_direction_options(strings(&["Left", "Right", "Up", "Down"]));
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![member(styled)])));
    g.set_selected_source(7);
    g.set_properties_source(7);
    g.set_properties_tab(0);
    g.set_group_props(ModelRc::new(VecModel::from(groups)));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(680, 2000));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn group_look_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).expect("the shots folder");
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().expect("the built-in tokens");
    let sections: &'static [&'static str] = &[
        "properties.position",
        "properties.show-hide",
        "properties.scroll",
    ];
    shot(
        &file,
        "group-props",
        sections,
        vec![group(false)],
        false,
        &dir,
    );
    shot(
        &file,
        "group-scrolls",
        sections,
        vec![group(true)],
        false,
        &dir,
    );
    shot(
        &file,
        "member-alone",
        &["properties.show-hide"],
        Vec::new(),
        true,
        &dir,
    );
}
