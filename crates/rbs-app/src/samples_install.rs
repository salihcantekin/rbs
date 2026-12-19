//! Add sample scenes (ADR-0227): the first-run page's choice and the Scene collection
//! menu's command. Each missing sample file goes through the library's own import on
//! the writer thread, so nothing is ever overwritten and the user's files are only
//! added to.

use std::cell::Cell;
use std::rc::Rc;

use super::{App, CTX, UiError, entry};
use rbs_app::samples::{self, Kind};
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

impl App {
    /// Adds every sample the libraries lack. `quiet` (the first-run page) says nothing
    /// when there is nothing to add; the menu command always answers.
    pub(crate) fn add_samples(&mut self, quiet: bool) {
        let Some(dir) = samples::dir() else {
            if !quiet {
                self.show_error(UiError::Notice(
                    rbs_ui::text::show(
                        &rbs_ui::text::Message::app_w_this_copy_of_rbs_came_without_sample_scenes(),
                    )
                    .to_owned(),
                ));
            }
            return;
        };
        let names = |list: Vec<(rbs_user_data::EntryId, String)>| -> Vec<String> {
            list.into_iter().map(|(_, n)| n).collect()
        };
        let user = &self.studio.user;
        let all = samples::list(&dir);
        let found = all.len();
        let todo = samples::missing(all, &names(user.profiles()), &names(user.collections()));
        let there = found - todo.len();
        if todo.is_empty() {
            if !quiet {
                self.show_error(UiError::Notice(
                    rbs_ui::text::show(
                        &rbs_ui::text::Message::app_w_all_sample_scenes_and_profiles_are_already(),
                    )
                    .to_owned(),
                ));
            }
            return;
        }
        let total = todo.len();
        let there_note = match there {
            0 => String::new(),
            n => t(&Msg::app_si_there(n)),
        };
        let left = Rc::new(Cell::new(total));
        let failed = Rc::new(Cell::new(0_usize));
        for sample in todo {
            let user = &self.studio.user;
            let pending = match sample.kind {
                Kind::Profile => user.import_profile_later(&sample.path),
                // A collection that plays a shipped media file gets the user's own copy
                // of it; the copy and the read run on the writer thread (ADR-0238).
                Kind::Collection => {
                    let (dir, path) = (dir.clone(), sample.path.clone());
                    user.add_collection_later(move |root| {
                        samples::with_media(&dir, &path, &samples::media_home(root)).inspect_err(
                            |e| {
                                rbs_core::warn!(
                                    rbs_core::log::Area::UserData,
                                    "sample {} not added: {e}",
                                    path.display()
                                );
                            },
                        )
                    })
                }
            };
            let (left, failed, there_note) = (left.clone(), failed.clone(), there_note.clone());
            entry::when_done(pending, move |done| {
                if done.is_err() {
                    failed.set(failed.get() + 1);
                }
                left.set(left.get() - 1);
                if left.get() > 0 {
                    return;
                }
                let Some(ctx) = CTX.with(|c| c.borrow().clone()) else {
                    return;
                };
                let (ok, failed) = (total - failed.get(), failed.get());
                ctx.update(move |app| {
                    app.studio.refresh_library();
                    let text = if failed == 0 {
                        t(&Msg::app_si_added(ok, there_note.as_str()))
                    } else {
                        t(&Msg::app_si_added_failed(ok, failed))
                    };
                    app.show_error(UiError::Notice(text));
                });
            });
        }
    }
}
