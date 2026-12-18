//! A hovered status bar chip keeps its whole hover ring inside the bar (owner,
//! 2026-12-17: the "Automation paused" chip's ring was cut at the top, bottom and left).
//! The main window is rendered with Skia at rest and with the pointer at chosen places
//! on the bar. A chip's edges are found by where the pointer starts to hover it; its
//! ring is what changes in the bands just outside those edges, as far as the ring
//! reaches (`size.ring.gap` and `size.border`). Every band must change, and nothing
//! above the bar's top line may.

#![allow(clippy::expect_used, clippy::unwrap_used)] // Tests fail by panicking.

use rbs_app::status_bar_view::BarView;
use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Studio, Theme, Tokens};
use rbs_ui::status_bar::{Class, StatusItem};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition};

use crate::effects_render::on_the_platform_thread;

const W: f32 = 1280.0;
const H: f32 = 720.0;

/// A snapshot as RGBA pixels at scale factor 1.
struct Shot {
    width: usize,
    px: Vec<[u8; 4]>,
}

impl Shot {
    /// Whether any pixel in columns `xs` and rows `ys` differs from `other`'s.
    fn differs(&self, other: &Shot, xs: std::ops::Range<i32>, ys: std::ops::Range<i32>) -> bool {
        ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
            .filter(|(x, y)| *x >= 0 && *y >= 0 && (*x as usize) < self.width)
            .map(|(x, y)| y as usize * self.width + x as usize)
            .filter(|i| *i < self.px.len())
            .any(|i| self.px[i] != other.px[i])
    }
}

/// The main window in Dark with the chip of the report, at `scale` times the pixels.
fn window(scale: f32, saved: bool) -> MainWindow {
    let w = MainWindow::new().expect("the main window");
    let file = TokenFile::built_in().unwrap();
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("theme");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    // The chip of the report, alone, so it starts at the left edge of the chips' box.
    let bar = BarView::install(&w);
    let chip = |id: &str, class, words: &str, icon| {
        StatusItem::new(id, class, words)
            .icon(icon)
            .actionable(true)
    };
    bar.set(
        "automation",
        Some(chip(
            "automation",
            Class::Control,
            "Automation paused",
            "pause",
        )),
    );
    if saved {
        // A long saved-file note, as on Windows (the owner's report).
        let note = chip(
            "rec-note",
            Class::Info,
            "Saved RBS 2026-12-17 14-30-06 with a long name.mkv",
            "folder",
        )
        .tip(r"C:\Users\SC-PC\Videos\RBS 2026-12-17 14-30-06\RBS 2026-12-17 14-30-06 with a long name.mkv");
        bar.set("rec-note", Some(note));
    }
    bar.flush();
    w.global::<Studio>().set_profile_name("Default".into());
    w.global::<Studio>().set_collection_name("Show".into());
    w.window().dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    w.window().set_size(slint::PhysicalSize::new(
        (W * scale) as u32,
        (H * scale) as u32,
    ));
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    slint::platform::update_timers_and_animations(); // the items are placed
    let _ = w.window().take_snapshot();
    w
}

struct Bar {
    w: MainWindow,
    rest: Shot,
    /// The bar's top edge and its height.
    top: f32,
    height: f32,
    reach: f32,
}

impl Bar {
    fn new(saved: bool) -> Bar {
        let w = window(1.0, saved);
        let t = w.global::<Tokens>();
        let height = t.get_size_control_sm() + t.get_space_1() + 2.0 * t.get_size_border();
        let reach = t.get_size_ring_gap() + t.get_size_border();
        let mut bar = Bar {
            w,
            rest: Shot {
                width: 0,
                px: Vec::new(),
            },
            top: H - height,
            height,
            reach,
        };
        bar.rest = bar.at(1.0, 1.0);
        bar
    }

    /// The window with the pointer at `(x, y)`.
    fn at(&self, x: f32, y: f32) -> Shot {
        self.w.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        let s = self.w.window().take_snapshot().expect("a snapshot");
        Shot {
            width: s.width() as usize,
            px: s
                .as_bytes()
                .chunks(4)
                .map(|c| [c[0], c[1], c[2], c[3]])
                .collect(),
        }
    }

    /// Whether the pointer at `(x, y)` hovers something in the bar.
    fn hovers(&self, x: f32, y: f32) -> bool {
        self.at(x, y)
            .differs(&self.rest, 0..W as i32, self.top as i32..H as i32)
    }

    /// The edge between a place that does not hover (`out`) and one that does (`inn`),
    /// to half a pixel.
    fn edge(&self, mut out: f32, mut inn: f32, hover: impl Fn(&Bar, f32) -> bool) -> f32 {
        while (inn - out).abs() > 0.5 {
            let mid = (inn + out) / 2.0;
            if hover(self, mid) {
                inn = mid;
            } else {
                out = mid;
            }
        }
        inn
    }

    /// The first chip met from `from` going `step` along the bar's middle: its box.
    fn chip(&self, from: f32, step: f32) -> (f32, f32, f32, f32) {
        let mid = self.top + self.height / 2.0;
        let mut x = from;
        while !self.hovers(x, mid) {
            x += step;
            assert!((0.0..W).contains(&x), "no chip found from {from}");
        }
        let (a, b) = (
            self.edge(x - step, x, |s, v| s.hovers(v, mid)),
            self.edge(x + 4.0 * step, x, |s, v| s.hovers(v, mid)),
        );
        let (left, right) = (a.min(b), a.max(b));
        let cx = (left + right) / 2.0;
        let top = self.edge(self.top, mid, |s, v| s.hovers(cx, v));
        let bottom = self.edge(H, mid, |s, v| s.hovers(cx, v));
        (left, top, right, bottom)
    }

    /// The ring of the chip in `(left, top, right, bottom)` lies whole inside the bar.
    fn ring_is_whole(&self, name: &str, (left, top, right, bottom): (f32, f32, f32, f32)) {
        let hover = self.at((left + right) / 2.0, (top + bottom) / 2.0);
        let r = self.reach;
        let (l, rt) = (left.floor() as i32, right.ceil() as i32);
        let (tp, bt) = (top.floor() as i32, bottom.ceil() as i32);
        let bands = [
            ("above", l..rt, (top - r).floor() as i32..tp),
            ("below", l..rt, bt..(bottom + r).ceil() as i32),
            ("left of", (left - r).floor() as i32..l, tp..bt),
            ("right of", rt..(right + r).ceil() as i32, tp..bt),
        ];
        for (side, xs, ys) in bands {
            assert!(
                hover.differs(&self.rest, xs, ys),
                "the hover ring {side} the {name} chip is cut off"
            );
        }
        let line = (self.top + self.w.global::<Tokens>().get_size_border()).ceil() as i32;
        assert!(
            !hover.differs(&self.rest, 0..W as i32, 0..line),
            "the hover ring of the {name} chip reaches over the status bar's top line"
        );
    }
}

#[test]
#[ignore = "slow: about 60 Skia renders of the main window to find the chips' edges, some 50 ms each in a debug build"]
fn slow_every_status_chip_keeps_its_whole_hover_ring() {
    on_the_platform_thread(|| {
        const SAVED: bool = false;
        let bar = Bar::new(SAVED);
        let step = bar.w.global::<Tokens>().get_size_control_sm() / 2.0;
        // From the left: past the state words, the first chip is Automation paused.
        let automation = bar.chip(step, step);
        bar.ring_is_whole("Automation paused", automation);
        bar.w.hide().expect("hide");
        // With a saved-file note, that note is the first chip.
        let bar = Bar::new(true);
        let saved = bar.chip(step, step);
        bar.ring_is_whole("Saved", saved);
        // From the right: the Scene collection picker.
        let collection = bar.chip(W - step, -step);
        bar.ring_is_whole("Scene collection", collection);
        bar.w.hide().expect("hide");
    });
}

/// Not a check: the bar with the Automation paused chip hovered, in Dark at twice the
/// pixels, as a raw RGBA file in `RBS_SHOTS_DIR`, for the owner (CLAUDE.md rule 16).
#[test]
#[ignore = "a tool: writes a screenshot for the owner"]
fn status_chip_hover_screenshot() {
    on_the_platform_thread(|| {
        const SAVED: bool = true;
        let bar = Bar::new(SAVED);
        let step = bar.w.global::<Tokens>().get_size_control_sm() / 2.0;
        let (l, t, r, b) = bar.chip(step, step);
        bar.w.hide().expect("hide");
        let w = window(2.0, SAVED);
        w.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new((l + r) / 2.0, (t + b) / 2.0),
        });
        let s = w.window().take_snapshot().expect("a snapshot");
        let dir =
            std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!(
            "status-saved-hover-dark-{}x{}.rgba",
            s.width(),
            s.height()
        ));
        std::fs::write(path, s.as_bytes()).unwrap();
        w.hide().expect("hide");
    });
}
