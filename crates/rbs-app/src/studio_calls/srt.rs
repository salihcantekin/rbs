//! An SRT source's card on the Source tab of Properties (ADR-0275): its field edits,
//! Paste URL and the secrets' Save, Clear and Show (`studio_ui::source_look::srt_lines`).

use rbs_app::setting_fields::Edit;
use slint::SharedString;

use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(
        sources.on_srt_choose,
        |app, id: i32, key: SharedString, option: i32| {
            app.studio.srt_edit(id, key.as_str(), Edit::Choose(option));
        }
    );
    on!(
        sources.on_srt_number,
        |app, id: i32, key: SharedString, value: f32| {
            app.studio
                .srt_edit(id, key.as_str(), Edit::Number(f64::from(value)));
        }
    );
    on!(
        sources.on_srt_toggle,
        |app, id: i32, key: SharedString, on: bool| {
            app.studio.srt_edit(id, key.as_str(), Edit::Toggle(on));
        }
    );
    on!(
        sources.on_srt_text,
        |app, id: i32, key: SharedString, text: SharedString| {
            app.studio
                .srt_edit(id, key.as_str(), Edit::Text(text.to_string()));
        }
    );
    on!(
        sources.on_srt_secret_save,
        |app, id: i32, key: SharedString, text: SharedString| {
            app.studio
                .srt_edit(id, key.as_str(), Edit::Text(text.to_string()));
        }
    );
    on!(
        sources.on_srt_secret_clear,
        |app, id: i32, key: SharedString| {
            app.studio.srt_edit(id, key.as_str(), Edit::Clear);
        }
    );
    on!(
        sources.on_srt_secret_show,
        |app, id: i32, key: SharedString, show: bool| {
            app.studio.srt_secret_show(id, key.as_str(), show);
        }
    );
    on!(
        sources.on_srt_paste_url,
        |app, id: i32, url: SharedString| {
            app.studio.srt_paste_url(id, url.as_str());
        }
    );
}
