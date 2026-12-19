//! The asynchronous file pickers of the studio's panels (ADR-0055): each shows the
//! system file dialog and hands the chosen file to the studio.

use crate::{CTX, UiError, entry, file_dialog};

/// Shows why a file dialog could not be started.
fn show_spawn_error(why: &dyn std::fmt::Display) {
    let text = why.to_string();
    CTX.with(|c| {
        if let Some(ctx) = c.borrow().clone() {
            ctx.update(move |app| app.show_error(UiError::Other(text)));
        }
    });
}

/// The Library's "Choose a PNG file". The dialog is asynchronous (ADR-0055).
pub(crate) fn pick_png() {
    let task = entry::spawn_local(async move {
        let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
            return;
        };
        let picked = file_dialog::open_png(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_choose_a_png_image(),
        ))
        .await;
        ctx.update(move |app| match picked {
            Ok(None) => {}
            Err(why) => app.show_error(UiError::Other(why)),
            Ok(Some(path)) => app.studio.add_image_file(&path),
        });
    });
    if let Err(e) = task {
        show_spawn_error(&e);
    }
}

/// The stinger's file (ADR-0140 decision 10). The dialog is asynchronous.
pub(crate) fn pick_stinger() {
    let task = entry::spawn_local(async move {
        let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
            return;
        };
        let picked = file_dialog::open_media(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_choose_the_stinger_video(),
        ))
        .await;
        ctx.update(move |app| match picked {
            Ok(None) => {}
            Err(why) => app.show_error(UiError::Other(why)),
            Ok(Some(path)) => app.studio.set_stinger_file(&path),
        });
    });
    if let Err(e) = task {
        show_spawn_error(&e);
    }
}

/// Asks for the page file of a browser source (ADR-0109 decision 4).
pub(crate) fn pick_page_file(id: i32) {
    let task = entry::spawn_local(async move {
        let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
            return;
        };
        let picked = file_dialog::open_page(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_choose_a_page_file(),
        ))
        .await;
        ctx.update(move |app| match picked {
            Ok(None) => {}
            Err(why) => app.show_error(UiError::Other(why)),
            Ok(Some(path)) => app.studio.set_browser_file(id, &path),
        });
    });
    if let Err(e) = task {
        show_spawn_error(&e);
    }
}

/// Asks for the file a text source reads (ADR-0129 decision 13).
pub(crate) fn pick_text_file(id: i32) {
    let task = entry::spawn_local(async move {
        let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
            return;
        };
        let picked = file_dialog::open_text(&rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_choose_a_text_file(),
        ))
        .await;
        ctx.update(move |app| match picked {
            Ok(None) => {}
            Err(why) => app.show_error(UiError::Other(why)),
            Ok(Some(path)) => app
                .studio
                .set_text_value(id, "file", &path.to_string_lossy()),
        });
    });
    if let Err(e) = task {
        show_spawn_error(&e);
    }
}
