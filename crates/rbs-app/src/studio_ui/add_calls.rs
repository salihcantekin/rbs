//! Add source's shape, image, media file and browser page, sent as `source.add`
//! (ADR-0164 step 3): the new source is selected once it is there.

use rbs_api::Command as C;
use rbs_api::request as rq;
use rbs_api::types::SourceKind as K;
use rbs_api::{ApiError, Response};

use rbs_app::studio_host::ApiReply;

use super::{Applied, StudioUi};

/// The ticket of Add source › Browser's call: one at a time, and far from the
/// counter's tickets (`api_call.rs`).
pub(super) const BROWSER_TICKET: u64 = u64::MAX - 1;
/// The ticket of Settings › Add-ons' `addon.list` (ADR-0168): one list at a time.
pub(super) const ADD_ONS_TICKET: u64 = u64::MAX - 2;

/// The add-on list before Settings › Add-ons was first shown: empty, not checked.
pub(super) fn no_add_ons() -> rbs_api::types::AddOnList {
    rbs_api::types::AddOnList {
        add_ons: Vec::new(),
        language_list: rbs_api::types::LanguageListState::NotFetched,
    }
}

/// `source.add` of `kind` with no target: the shape, file or address says what.
fn made(kind: K) -> rq::AddSource {
    rq::AddSource {
        type_id: Default::default(),
        kind: Some(kind),
        adapter: String::new(),
        target: String::new(),
        name: None,
        scene: None,
        global: false,
        with_audio: false,
        text: None,
        stamp: None,
        path: None,
        url: None,
    }
}

impl StudioUi {
    fn adding_source(&mut self, reveal_shape: bool) {
        self.deleted.clear();
        self.adding = true;
        self.reveal_shape = reveal_shape;
    }

    /// Adds a colour shape (0 circle … 6 arrow) and opens Shape and border.
    pub fn add_stamp(&mut self, kind: i32) {
        use rq::Stamp as S;
        let stamp = match kind {
            0 => S::Circle,
            1 => S::Square,
            2 => S::Rectangle,
            3 => S::RoundedRectangle,
            4 => S::Ellipse,
            5 => S::Triangle,
            6 => S::Arrow,
            _ => return,
        };
        self.adding_source(true);
        self.call(C::SourceAdd(rq::AddSource {
            stamp: Some(stamp),
            ..made(K::Color)
        }));
    }

    /// Adds a PNG the user picked. The new source is selected.
    pub fn add_image_file(&mut self, path: &std::path::Path) {
        self.add_file(K::Image, path);
    }

    /// Adds a media file the user picked (ADR-0108). The scripted demo decoder
    /// ignores file bytes; any regular file path is enough for a Program test.
    pub fn add_media_file(&mut self, path: &std::path::Path) {
        self.add_file(K::Media, path);
    }

    /// Adds a sound file the user picked (ADR-0277), by its type id: the type has no
    /// control API short name (decision 2).
    pub fn add_audio_file(&mut self, path: &std::path::Path) {
        self.adding_source(false);
        self.call(C::SourceAdd(rq::AddSource {
            type_id: Some(rbs_sources::types::AUDIO_FILE_SOURCE.to_owned()),
            kind: None,
            path: Some(path.display().to_string()),
            ..made(K::Media)
        }));
    }

    /// Whether `id` is a sound file source: its Change… opens the sound file dialog.
    pub fn is_audio_file(&self, id: i32) -> bool {
        let id = rbs_scene::model::SourceId::from_raw(id as u32);
        self.rows
            .iter()
            .any(|r| r.id == id && r.kind == Some(rbs_app::studio_host::SourceKind::AudioFile))
    }

    /// Adds a slide show of the folder the user picked (ADR-0171). The new source is
    /// selected.
    pub fn add_slideshow_folder(&mut self, folder: &std::path::Path) {
        self.add_file(K::Slideshow, folder);
    }

    fn add_file(&mut self, kind: K, path: &std::path::Path) {
        self.adding_source(false);
        self.call(C::SourceAdd(rq::AddSource {
            path: Some(path.display().to_string()),
            ..made(kind)
        }));
    }

    /// Add source's kinds that are added at once, with no target or file: a text
    /// ("Text", centred; Properties opens on Text) or an SRT source.
    pub fn add_formless(&mut self, kind: rbs_app::studio_host::SourceKind) {
        use rbs_app::studio_host::SourceKind as W;
        match kind {
            W::Text => self.add_text(&rbs_app::shown_words::new_text()),
            W::Srt => self.add_srt_source(),
            _ => {}
        }
    }

    /// Adds an SRT source with the type's defaults (ADR-0275: a listener on every
    /// interface, port 9000) by its type id; it is selected and its card shows on the
    /// Source tab, where the address, port and secrets are set or a URL is pasted.
    pub fn add_srt_source(&mut self) {
        self.adding_source(false);
        self.call(C::SourceAdd(rq::AddSource {
            type_id: Some(rbs_sources::types::SRT_SOURCE.to_owned()),
            kind: None,
            ..made(K::Text)
        }));
    }

    /// Adds a browser page (ADR-0109); an empty `url` adds one that waits for its
    /// address, and Properties opens on its Page tab. Without the engine add-on,
    /// Settings › Add-ons opens on it instead (ADR-0145 decision 8).
    pub fn add_browser_page(&mut self, url: &str) {
        self.adding_source(false);
        let call = C::SourceAdd(rq::AddSource {
            url: Some(url.to_owned()),
            ..made(K::Browser)
        });
        self.call_as(call, ApiReply::QuietTicket(BROWSER_TICKET));
    }

    /// The answer to [`Self::add_browser_page`]: a refusal is shown, except the missing
    /// engine, which opens its add-on.
    pub(super) fn browser_answer(&mut self, result: Result<Response, ApiError>, out: &mut Applied) {
        let Err(e) = result else { return };
        self.adding = false;
        let field = |k: &str| {
            e.data
                .as_ref()
                .and_then(|d| d.get(k)?.as_str().map(str::to_owned))
        };
        match field("addon") {
            Some(addon) if field("reason").as_deref() == Some("needs_addon") => {
                self.open_add_on = Some(addon);
            }
            _ => out.error = Some(rbs_app::host_text::api_error_text(&e)),
        }
    }
}

impl StudioUi {
    /// Reads every add-on's status for Settings › Add-ons; the answer fills
    /// `add_ons` (ADR-0168 step 2).
    pub fn list_add_ons(&self) {
        self.call_as(
            rbs_api::Command::AddonList,
            rbs_app::studio_host::ApiReply::Ticket(ADD_ONS_TICKET),
        );
    }

    /// Asks for the language list (`addon.check`, ADR-0273 decision 10); the status
    /// line shows the check at once, and its end arrives as `Update::AddOnChecked`.
    pub fn check_languages(&mut self) {
        self.add_ons.language_list = rbs_api::types::LanguageListState::Fetching;
        self.call_as(C::AddonCheck, ApiReply::Shown);
    }

    /// An add-on's status changed. One the list does not have yet (a language pack
    /// installed by another client) reads the whole list again; during a check the
    /// check's end does that once.
    pub(super) fn add_on_changed(&mut self, changed: rbs_api::types::AddOnChanged) {
        use rbs_api::types::LanguageListState as L;
        if let Some(row) = self.add_ons.add_ons.iter_mut().find(|a| a.id == changed.id) {
            row.status = changed.status;
            return;
        }
        // Not read yet (the page was never shown), or a check runs.
        if !self.add_ons.add_ons.is_empty() && self.add_ons.language_list != L::Fetching {
            self.list_add_ons();
        }
    }

    /// A check of the language list ended: its state, and the list again, which now
    /// names the languages the check found.
    pub(super) fn add_on_checked(&mut self, checked: rbs_api::types::AddOnChecked) {
        self.add_ons.language_list = checked.language_list;
        self.list_add_ons();
    }
}
